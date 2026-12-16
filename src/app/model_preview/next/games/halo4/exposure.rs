//! Halo 4's and Halo 2 Anniversary multiplayer's auto exposure
//! (H4-EXPOSURE, `todo/scenario-preview/briefs/notes-f15-h4exposure.md`).
//! The two MCC Sapiens run the same instructions (H2AMP addresses first,
//! then Halo 4's):
//!
//! - **The surface** (`c_screen_postprocess::downsample_generate`, H2AMP
//!   Sapien `0x140C490F0`, H4 `0x140C4AB40`): after the bloom curve fills
//!   `aux_small` (21), two 49 `downsample_4x4_gaussian` into `aux_tiny`
//!   (22) and `aux_mini` (23, a sixty-fourth of the frame, RGBA16F), then 35
//!   `exposure_downsample` from the mini into a 1 × 1 RGBA16F exposure
//!   surface (25–40, a ring of 16), its scale the camera fx's
//!   `sensitivity` (values +520); sampler 1 the rasterizer globals' default
//!   bitmap 7, `auto_exposure_weight`, clamped and bilinear. The game's
//!   source (H2AMP `explicit_shaders/postprocess/exposure_downsample.fx`):
//!   12 × 8 taps at `(x/24, y/16)`, x −11…11 and y −7…7 in odd steps, each
//!   weighted by the weight bitmap's green at the same coordinate; of each
//!   tap the linear intensity of its **colour** (`GetLinearColorIntensity`,
//!   `dot(rgb, (0.3086, 0.6094, 0.0820))`: the bloom curve's output, not its
//!   alpha); the weighted mean of `log2(1e-5 + i)` and `log2(1e-5 +` the
//!   weighted mean of `i)`, mixed by the sensitivity. Halo 4's and H2AMP's
//!   weight bitmap is their own ([`H4_EXPOSURE_WEIGHTS`], not Halo 3's).
//!   The surface joins a queue of three (`sub_140C025B0`); the update reads
//!   the oldest once three are in.
//! - **The update** (`s_real_exposure_parameter::calculate_new_value`,
//!   H2AMP `0x140C009B0`, H4 `0x140C01F10`, from `c_camera_fx_values::
//!   update` `0x140C01E80` once a frame before the view draws): an auto
//!   target is `prev + brightness − measured` (no measurement yet: no
//!   offset), clamped into `[min, max]`, pushed into a 120-entry history;
//!   the exposure moves only when it is below the target and below the
//!   history's least over the delay (`(int)(delay · tick rate)` entries,
//!   1…120), or above both and above its greatest; then by `t − e`, scaled
//!   by `clamp(blend speed / (tick rate / 30), 0, 1)` when `maximum change
//!   is relative`, and limited to ± `maximum change` ([`H4ExposureMeter::
//!   update`]). Not Halo 3's or Reach's blend (`min(blend, |e − t|·0.05)`).
//! - **The view** (`sub_140C01E80` +600): the exposure plus the screen
//!   effects' boost, unclamped (`halo4::level_screen::h4_view_exposure`).
//!
//! The game tick rate is 60 (`game_time_globals` +6 from the game options
//! +12, which `game_options_new` sets to `(int)(get_vblank_rate() + 0.5)`
//! (/ the debug divider, 1 in `.data`), and `get_vblank_rate` returns 60.0:
//! H2AMP Sapien `0x14052CC30` → `0x14044D5A0` → `0x140BD19F0`; H4 Sapien
//! `0x14052E600` → `0x14044F180` → `0x140BD2530`, divider `0x1424C3358`),
//! as Halo 3's, ODST's and Reach's (REACH-WIND). So the delay counts 60
//! entries a second, and the relative scale divides the blend speed by
//! `game_tick_rate_scalar_get` (`0x140458ED0`: tick rate / 30 = 2).
//!
//! A still view converges where `m(e) = brightness` (or a bound). The
//! measured log intensity is not one stop per stop here: the bloom curve
//! scales the colour by its own highlight term, so `m` can rise two stops
//! a stop, and setting the exposure to each target in turn (Halo 3's snap)
//! would swing between two values. [`H4ExposureMeter::snap`] and
//! [`H4ExposureMeter::settle`] instead bracket the fixed point and close
//! in on it by secant steps.

use std::collections::VecDeque;
use std::sync::Arc;

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::camera_fx_settings::{EXPOSURE_QUEUE, Exposure, exposure_target};
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetSet;

/// Halo 4's and H2AMP's `shaders\default_bitmaps\bitmaps\auto_exposure_
/// weight` (rasterizer globals default bitmap 7 in both kits), 18 × 10,
/// its green channel (grey: r = g = b), rows top first. The two kits' are
/// identical; Halo 3's differs.
pub const H4_EXPOSURE_WEIGHTS: [u8; 180] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 2, 8, 22, 38, 58, 75, 84, 84, 75, 58, 38, 22, 8, 2, 0, 0,
    0, 0, 5, 16, 35, 61, 88, 111, 126, 126, 111, 88, 61, 35, 16, 4, 0, 0,
    0, 2, 10, 25, 51, 85, 125, 157, 176, 176, 157, 125, 85, 51, 25, 8, 2, 0,
    0, 3, 13, 35, 67, 111, 158, 199, 221, 221, 199, 158, 111, 67, 35, 13, 2, 0,
    1, 4, 17, 41, 80, 130, 186, 229, 255, 255, 229, 186, 130, 80, 41, 17, 3, 0,
    1, 5, 17, 43, 83, 135, 192, 239, 255, 255, 239, 192, 135, 83, 43, 17, 4, 0,
    1, 3, 15, 36, 71, 117, 164, 206, 229, 229, 206, 164, 117, 71, 36, 15, 3, 0,
    0, 2, 8, 25, 50, 84, 120, 152, 169, 169, 152, 120, 84, 50, 25, 8, 2, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// `MAX_EXPOSURE_BUFFER`: 120 (`calculate_new_value`'s wrap).
pub const H4_EXPOSURE_HISTORY: usize = 120;

/// The game tick rate the delay and the relative scale count in (module
/// doc).
const TICK_RATE: f32 = 60.0;

/// The exposure stage's name; the frame holds one, swapped per view for
/// the camera cluster's sensitivity ([`h4_exposure_stage`]).
pub const H4_EXPOSURE_STAGE: &str = "halo4 exposure";

/// The chosen exposure parameter's movement: `maximum change` and its
/// `maximum change is relative` flag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H4ExposureRule {
    pub max_change: f32,
    pub relative: bool,
}

impl Default for H4ExposureRule {
    /// The engine's own exposure parameter (`set(0, 0.05, 0.05, …)`,
    /// absolute), for a level with no default tag.
    fn default() -> Self {
        Self { max_change: 0.05, relative: false }
    }
}

/// Snaps the first-frame settle takes at most.
const MAX_SNAPS: u8 = 16;

/// Read-backs of frames drawn before a snap that may still arrive
/// (`halo3::exposure::ExposureReadback` keeps up to four).
const SNAP_WAIT: usize = 4;

/// A still view's search for `m(e) = brightness` ([`H4ExposureMeter::snap`]):
/// the exposures drawn so far whose clamped target lay above (`below`) and
/// below (`above`) them, with how far.
#[derive(Debug, Clone, Copy, Default)]
struct Bracket {
    /// `(e, g)` with `g = target − e > 0`: the fixed point is above `e`.
    below: Option<(f32, f32)>,
    /// `(e, g)` with `g < 0`.
    above: Option<(f32, f32)>,
}

impl Bracket {
    /// The next exposure to draw at after drawing at `e` with target `t`,
    /// or `Err(settled)` once within a hundredth of a stop.
    fn next(&mut self, e: f32, t: f32) -> Result<f32, f32> {
        let g = t - e;
        if g.abs() < 0.01 {
            return Err(t);
        }
        if g > 0.0 {
            self.below = Some((e, g));
        } else {
            self.above = Some((e, g));
        }
        match (self.below, self.above) {
            (Some((lo, glo)), Some((hi, ghi))) => {
                if (hi - lo).abs() < 0.01 {
                    return Err(0.5 * (lo + hi));
                }
                // The secant between the two sides, kept inside them.
                let x = lo - glo * (hi - lo) / (ghi - glo);
                let (a, b) = (lo.min(hi), lo.max(hi));
                Ok(if x > a && x < b { x } else { 0.5 * (lo + hi) })
            }
            // One side known: the game's own target.
            _ => Ok(t),
        }
    }
}

/// An auto level's exposure state (`c_exposure` over `calculate_new_value`,
/// module doc).
#[derive(Debug, Clone)]
pub struct H4ExposureMeter {
    /// The exposure the last frame drew at (`*(a2 + 0)`).
    pub prev: f32,
    /// The exposure, stops (`*(a2 + 4)`).
    pub exposure: f32,
    history: [f32; H4_EXPOSURE_HISTORY],
    index: usize,
    /// Measurements drawn and not yet read, oldest first.
    queue: VecDeque<f32>,
    bracket: Bracket,
    snap_wait: usize,
    snaps: u8,
    /// Whether the first-frame settle has converged ([`Self::snap`]).
    pub settled: bool,
}

impl Default for H4ExposureMeter {
    /// 0 stops, an empty history and queue.
    fn default() -> Self {
        Self { prev: 0.0, exposure: 0.0, history: [0.0; H4_EXPOSURE_HISTORY], index: 0, queue: VecDeque::new(), bracket: Bracket::default(), snap_wait: 0, snaps: 0, settled: false }
    }
}

impl H4ExposureMeter {
    /// A meter holding `e` (a still view drawn at `e` while settling).
    #[cfg(test)]
    pub fn at(e: f32) -> Self {
        let mut meter = Self::default();
        meter.hold(e);
        meter
    }

    /// One frame's `calculate_new_value` for an auto `exposure` moving by
    /// `rule` (module doc).
    pub fn update(&mut self, exposure: &Exposure, rule: H4ExposureRule) {
        let measured = if self.queue.len() == EXPOSURE_QUEUE { self.queue.front().copied() } else { None };
        let target = exposure_target(exposure, self.prev, measured);
        self.prev = self.exposure;
        self.history[self.index] = target;
        self.index = (self.index + 1) % H4_EXPOSURE_HISTORY;
        let search = ((exposure.delay * TICK_RATE) as i32).clamp(1, H4_EXPOSURE_HISTORY as i32) as usize;
        let recent = (0..search).map(|k| self.history[(self.index + H4_EXPOSURE_HISTORY - 1 - k) % H4_EXPOSURE_HISTORY]);
        let (least, most) = recent.fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
        let e = self.exposure;
        if (e < target && e < least) || (e > target && e > most) {
            let mut delta = target - e;
            if rule.relative {
                // `game_tick_rate_scalar_get` is an integer (tick rate / 30).
                let scalar = ((TICK_RATE as i32) / 30).max(1) as f32;
                delta *= (exposure.blend_speed / scalar).clamp(0.0, 1.0);
            }
            let step = if delta <= 0.0 { delta.max(-rule.max_change) } else { delta.min(rule.max_change) };
            self.exposure = e + step;
        }
    }

    /// The surfaces read back since the last frame, oldest first: each
    /// joins the queue (`sub_140C025B0`) and the meter takes one update.
    pub fn step(&mut self, exposure: &Exposure, rule: H4ExposureRule, measured: &[f32]) {
        for &m in measured {
            self.queue.push_back(m);
            if self.queue.len() > EXPOSURE_QUEUE {
                self.queue.pop_front();
            }
            self.update(exposure, rule);
        }
    }

    /// Hold `e`: the exposure, its history and no queued surface.
    fn hold(&mut self, e: f32) {
        self.prev = e;
        self.exposure = e;
        self.history = [e; H4_EXPOSURE_HISTORY];
        self.queue.clear();
    }

    /// A view not yet shown (FIRST-FRAME): each surface of a frame drawn
    /// at the meter's exposure brackets the fixed point (module doc); the
    /// meter moves to the next exposure to try and waits out the frames
    /// still in flight. Settled once within a hundredth of a stop, or after
    /// [`MAX_SNAPS`]; the history holds it, so the game's adaptation goes on
    /// from there once the view shows.
    pub fn snap(&mut self, exposure: &Exposure, measured: &[f32]) {
        for &m in measured {
            if self.settled {
                break;
            }
            if self.snap_wait > 0 {
                self.snap_wait -= 1;
                continue;
            }
            let e = self.exposure;
            let t = exposure_target(exposure, e, Some(m));
            self.snaps += 1;
            match self.bracket.next(e, t) {
                Ok(next) => {
                    self.hold(next);
                    self.snap_wait = SNAP_WAIT;
                    self.settled = self.snaps >= MAX_SNAPS;
                }
                Err(settled) => {
                    self.hold(settled);
                    self.settled = true;
                }
            }
        }
    }

    /// The exposure a still view settles at: `measure(e)` is the exposure
    /// surface of the view drawn at `e`; the same search as [`Self::snap`],
    /// drawn at once. The meter holds the result.
    #[cfg(test)]
    pub fn settle(&mut self, exposure: &Exposure, mut measure: impl FnMut(f32) -> Option<f32>) -> f32 {
        let mut bracket = Bracket::default();
        let mut e = self.exposure;
        for _ in 0..MAX_SNAPS {
            let Some(m) = measure(e) else { break };
            match bracket.next(e, exposure_target(exposure, e, Some(m))) {
                Ok(next) => e = next,
                Err(settled) => {
                    e = settled;
                    break;
                }
            }
        }
        self.hold(e);
        self.settled = true;
        e
    }
}

/// The exposure stage (35 `exposure_downsample`, module doc): from the
/// bloom's mini surface `mini` into the 1 × 1 `exposure` target, at the
/// camera fx's `sensitivity`. Our targets hold the picture bottom row
/// first (the renderer's y = −y), so the weight bitmap, whose row 0 is the
/// top of the screen in the game's texture coordinate, is read at
/// `(u, 1 − v)` against the mini's `(u, v)`.
pub fn h4_exposure_stage(sensitivity: f32, mini: TargetRef, exposure: TargetRef) -> (StageDesc, ShaderStage) {
    let shader = exposure_shader(sensitivity);
    let stage = StageDesc {
        name: H4_EXPOSURE_STAGE,
        kind: StageKind::FullScreen(shader.id()),
        targets: TargetSet { color: vec![exposure], depth: None, inputs: vec![mini] },
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    };
    (stage, shader)
}

fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

/// [`h4_exposure_stage`]'s shader.
fn exposure_shader(sensitivity: f32) -> ShaderStage {
    use std::fmt::Write as _;
    let mut weights = String::new();
    for (i, w) in H4_EXPOSURE_WEIGHTS.iter().enumerate() {
        if i > 0 {
            weights.push(',');
        }
        let _ = write!(weights, "{w}.0");
    }
    let source = format!(
        r#"@group(0) @binding(0) var input0: texture_2d<f32>;

// A clamped bilinear read at a D3D texture coordinate.
fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<i32>(textureDimensions(t));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(t, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(t, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(t, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(t, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}}

var<private> weights: array<f32, 180> = array<f32, 180>({weights});
fn weight_texel(i: vec2<i32>) -> f32 {{
    let c = clamp(i, vec2<i32>(0), vec2<i32>(17, 9));
    return weights[c.x + c.y * 18] / 255.0;
}}
// The 18 x 10 weight bitmap read bilinearly at `uv`, clamped.
fn weight_at(uv: vec2<f32>) -> f32 {{
    let b = uv * vec2<f32>(18.0, 10.0) - vec2<f32>(0.5);
    let i = vec2<i32>(floor(b));
    let f = b - floor(b);
    let top = mix(weight_texel(i), weight_texel(i + vec2<i32>(1, 0)), f.x);
    let bottom = mix(weight_texel(i + vec2<i32>(0, 1)), weight_texel(i + vec2<i32>(1, 1)), f.x);
    return mix(top, bottom, f.y);
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    var average = vec3<f32>(0.0);
    for (var x = -11; x <= 11; x += 2) {{
        for (var y = -7; y <= 7; y += 2) {{
            let at = vec2<f32>(0.5) + vec2<f32>(f32(x) / 24.0, f32(y) / 16.0);
            let weight = weight_at(vec2<f32>(at.x, 1.0 - at.y));
            let intensity = dot(bilinear(input0, at).rgb, vec3<f32>(0.3086, 0.6094, 0.0820));
            average += weight * vec3<f32>(log2(0.00001 + intensity), intensity, 1.0);
        }}
    }}
    let mean = average.xy / average.z;
    let log_of_mean = log2(0.00001 + mean.y);
    let s = {sensitivity};
    let v = log_of_mean * s + mean.x * (1.0 - s);
    return vec4<f32>(v);
}}
"#,
        sensitivity = wgsl_float(sensitivity),
    );
    ShaderStage { label: "halo4 exposure", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(min: f32, max: f32, brightness: f32) -> Exposure {
        Exposure { auto: true, stops: 0.0, min, max, brightness, blend_speed: 0.6, delay: 0.1 }
    }

    /// The shader parses and validates; another sensitivity is another
    /// shader.
    #[test]
    fn the_exposure_shader_validates() {
        let (stage, shader) = h4_exposure_stage(0.0, TargetRef::Frame(5), TargetRef::Frame(9));
        let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("valid");
        assert_eq!(stage.name, H4_EXPOSURE_STAGE);
        assert_eq!(stage.targets.inputs, vec![TargetRef::Frame(5)]);
        assert_ne!(exposure_shader(0.3).id(), shader.id());
        assert_eq!(H4_EXPOSURE_WEIGHTS[5 * 18 + 8], 255);
    }

    /// `calculate_new_value`'s movement: relative, the step is `(t − e) ·
    /// blend`, never past `maximum change`; absolute, the whole way up to
    /// it. The must-disagree case: Halo 3's rule (`min(blend, |e − t|·0.05)`
    /// of the way) moves far less.
    #[test]
    fn the_meter_moves_by_maximum_change() {
        let exposure = auto(-0.5, 1.25, 0.0);
        let rule = H4ExposureRule { max_change: 0.5, relative: true };
        let mut meter = H4ExposureMeter::default();
        // Surfaces reading 1 stop under the brightness: the third update
        // reads the first (target 0 + 0 − (−1) = 1), and the delay's six
        // entries (0.1 s at 60 ticks) hold the two earlier targets of 0
        // until the eighth.
        meter.step(&exposure, rule, &[-1.0; 7]);
        assert_eq!(meter.exposure, 0.0, "held while the delay's history is below the exposure");
        meter.step(&exposure, rule, &[-1.0]);
        // Relative: 1 · 0.6 / (60 / 30).
        assert!((meter.exposure - 0.3).abs() < 1e-6, "{}", meter.exposure);
        let mut absolute = H4ExposureMeter::default();
        absolute.step(&exposure, H4ExposureRule { max_change: 0.5, relative: false }, &[-1.0; 8]);
        assert!((absolute.exposure - 0.5).abs() < 1e-6, "absolute: at most maximum change");
        let halo3_blend = 0.6f32.min(1.0 * 0.05);
        assert!((meter.exposure - halo3_blend).abs() > 0.2, "control: Halo 3's rule would move {halo3_blend}");
    }

    /// The snap finds `m(e) = brightness` where `m` rises two stops a stop
    /// (the bloom curve's highlight term), and holds a bound when the
    /// target lies past it. The control: Halo 3's snap (the target each
    /// time) swings between two exposures.
    #[test]
    fn the_snap_brackets_the_fixed_point() {
        let m = |e: f32| -9.0 + 2.0 * e;
        let exposure = auto(-0.5, 1.25, -8.0);
        let mut meter = H4ExposureMeter::default();
        let settled = meter.settle(&exposure, |e| Some(m(e)));
        assert!((settled - 0.5).abs() < 0.02, "m(e) = −8 at 0.5: {settled}");
        let mut live = H4ExposureMeter::default();
        let mut frames = 0;
        while !live.settled && frames < 200 {
            let e = live.exposure;
            live.snap(&exposure, &[m(e)]);
            frames += 1;
        }
        assert!(live.settled && (live.exposure - 0.5).abs() < 0.02, "live: {} after {frames}", live.exposure);
        let mut e = 0.0f32;
        let mut seen = Vec::new();
        for _ in 0..6 {
            e = exposure_target(&exposure, e, Some(m(e)));
            seen.push(e);
        }
        assert!((seen[4] - seen[2]).abs() < 1e-6 && (seen[3] - seen[2]).abs() > 0.5, "control: the naive snap swings {seen:?}");
        // Bright everywhere: the minimum.
        let bright = H4ExposureMeter::default().settle(&exposure, |e| Some(m(e) + 6.0));
        assert_eq!(bright, -0.5);
        let dark = H4ExposureMeter::default().settle(&exposure, |e| Some(m(e) - 6.0));
        assert_eq!(dark, 1.25);
    }
}
