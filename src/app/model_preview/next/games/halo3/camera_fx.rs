//! Halo 3's camera effects for a still view: which `camera_fx_settings`
//! each parameter comes from, the exposure the lit passes multiply by, and
//! the post chain (bloom threshold, three bloom levels, composite, tone
//! curve) as full-screen stages. Owned by B-6.
//!
//! Sources (1-h3-level.md part C):
//! - Selection: `c_camera_fx_values::update` with `choose_valid_parameter`
//!   per parameter struct (MCC `sub_1802877EC`, `sub_180287798`; Ares
//!   `camera_fx_settings.cpp:585-614`): script → cluster palette entry →
//!   scenario `camera effects` → `globals\default`, each level skipped while
//!   the struct says `use default`; the last level reached wins. The script
//!   level never wins in the shipped game (C.2.1), so it is left out.
//! - Palette overrides (C.2.2): force exposure, force auto-exposure (whose
//!   brightness is the entry's `forced exposure`), exposure bounds, inherent
//!   bloom with bloom intensity.
//! - Exposure (C.2.6): `g_exposure.x = 2^stops / 1.4938016` (white point 1,
//!   so 0.66943 × 2^stops); `g_exposure.y = 2^g_HDR_target_stops = 128`;
//!   `g_alt_exposure = (illum, illum × exposure, 0, 0)` with
//!   `illum = 2^((S − preferred)·scale + preferred − S)`
//!   (`setup_render_target_globals_with_exposure`, MCC `sub_180278EE0`).
//! - Post chain (C.4, C.6): threshold `C × max(I·inherent, I − T)/I` with
//!   `T = max(2^(S·anti_bloom), 1) × bloom_point / 1.4938016`; bloom
//!   `G(I′·S·B0 + up(G(I′·M·B1 + up(G(I·L·B2)))))` with the 11-tap binomial
//!   blur; composite `c = min(LDR + bloom, 1)`, `1.5c − 0.5c³`, × 15/16 (the
//!   identity grading LUT), sRGB.
//!
//! A still view has no metering: an auto-exposure level is held at the
//! exposure the engine approaches from its initial 0 stops, the target
//! clamped into the tag's `[min, max]` (C.3.1: "the engine can only ever be
//! in that range") [inferred: the metered target is not computed].
//!
//! The frame's targets are all the scene's size (B-2's `TargetDesc`), so the
//! quarter-, sixteenth- and sixty-fourth-resolution bloom levels are the
//! same 11×11 blur at full resolution with taps 4, 16 and 64 pixels apart,
//! the level's 4×4 box read about each pixel [inferred: equal in extent, not
//! in sampling]. Each level is one 2D pass (no separable scratch target:
//! B-2's frame targets are shared by format, so a frame has one of each).

use std::sync::Arc;

use blam_sim::render::camera_fx_settings::{CameraFxSettings, parameter_flag};

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::gpu::ShaderId;

/// `tone_curve_white_point / 1.4938016` with the white point at 1: the
/// constant every exposure carries (C.2.6).
pub const WHITE_POINT_SCALE: f32 = 1.0 / 1.493_801_6;

/// `g_HDR_target_stops` (MCC `0x1808AC5C0`, 7.0): the dark target holds
/// light `2^7 = 128` times down.
pub const HDR_TARGET_STOPS: f32 = 7.0;

const USE_DEFAULT: &str = "use default (ignore these values)";
const AUTO: &str = "auto-adjust target";

/// One parameter struct as a level states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Param<T> {
    pub use_default: bool,
    pub value: T,
}

impl<T> Param<T> {
    pub fn new(use_default: bool, value: T) -> Self {
        Self { use_default, value }
    }
}

/// The `exposure` struct.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Exposure {
    /// `auto-adjust target`.
    pub auto: bool,
    /// The fixed target, in stops.
    pub stops: f32,
    pub min: f32,
    pub max: f32,
    /// `auto-exposure screen brightness`, as stops (the postprocess stores
    /// `log2` of the authored value, C.2.5).
    pub brightness: f32,
}

/// One level's `camera_fx_settings`, the parameters a still view reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFxLayer {
    pub exposure: Param<Exposure>,
    pub anti_bloom: Param<f32>,
    pub bloom_point: Param<f32>,
    pub bloom_inherent: Param<f32>,
    pub bloom_intensity: Param<f32>,
    /// Large, medium, small.
    pub bloom_colors: [Param<[f32; 3]>; 3],
    pub self_illum_preferred: Param<f32>,
    pub self_illum_scale: Param<f32>,
}

impl CameraFxLayer {
    /// The parameters of a tag already through E-F's
    /// `camera_fx_settings_postprocess` (so the absent structs hold their
    /// fills and the brightness is in stops).
    pub fn from_tag(cfxs: &CameraFxSettings) -> Self {
        let e = &cfxs.exposure;
        let color = |c: &blam_tags::math::RealRgbColor| [c.red, c.green, c.blue];
        Self {
            exposure: Param::new(
                parameter_flag(&e.flags, USE_DEFAULT),
                Exposure {
                    auto: parameter_flag(&e.flags, AUTO),
                    stops: e.exposure,
                    min: e.minimum,
                    max: e.maximum,
                    brightness: e.auto_exposure_screen_brightness,
                },
            ),
            anti_bloom: cfxs
                .auto_exposure_anti_bloom
                .as_ref()
                .map_or(Param::new(true, 0.0), |a| Param::new(parameter_flag(&a.flags, USE_DEFAULT), a.anti_bloom_0_1)),
            bloom_point: Param::new(parameter_flag(&cfxs.bloom_point.flags, USE_DEFAULT), cfxs.bloom_point.bloom_point),
            bloom_inherent: Param::new(
                parameter_flag(&cfxs.bloom_inherent.flags, USE_DEFAULT),
                cfxs.bloom_inherent.inherent_bloom,
            ),
            bloom_intensity: Param::new(
                parameter_flag(&cfxs.bloom_intensity.flags, USE_DEFAULT),
                cfxs.bloom_intensity.bloom_intensity,
            ),
            bloom_colors: [
                Param::new(parameter_flag(&cfxs.bloom_large_color.flags, USE_DEFAULT), color(&cfxs.bloom_large_color.large_color)),
                Param::new(parameter_flag(&cfxs.bloom_medium_color.flags, USE_DEFAULT), color(&cfxs.bloom_medium_color.medium_color)),
                Param::new(parameter_flag(&cfxs.bloom_small_color.flags, USE_DEFAULT), color(&cfxs.bloom_small_color.small_color)),
            ],
            self_illum_preferred: Param::new(
                parameter_flag(&cfxs.self_illum_preferred.flags, USE_DEFAULT),
                cfxs.self_illum_preferred.preferred_exposure,
            ),
            self_illum_scale: Param::new(
                parameter_flag(&cfxs.self_illum_scale.flags, USE_DEFAULT),
                cfxs.self_illum_scale.exposure_change,
            ),
        }
    }

    /// `c_camera_fx_values::set_defaults` (MCC `sub_180287088`): what the
    /// engine holds when even `globals\default` is missing (C.5.1's right
    /// column).
    pub fn engine_defaults() -> Self {
        fn p<T>(value: T) -> Param<T> {
            Param::new(true, value)
        }
        Self {
            exposure: p(Exposure { auto: true, stops: 0.0, min: -6.0, max: 6.0, brightness: 0.0 }),
            anti_bloom: p(1.0),
            bloom_point: p(1.5),
            bloom_inherent: p(0.06),
            bloom_intensity: p(1.0),
            bloom_colors: [p([1.0; 3]); 3],
            self_illum_preferred: p(0.0),
            self_illum_scale: p(1.0),
        }
    }
}

/// `choose_valid_parameter` over the levels in order (cluster, scenario,
/// default): the first whose struct does not say `use default`, else the
/// last level present (taken whatever its flag).
fn choose<T: Copy>(levels: &[Option<&CameraFxLayer>], get: impl Fn(&CameraFxLayer) -> Param<T>) -> Option<Param<T>> {
    let mut chosen = None;
    for layer in levels.iter().flatten() {
        let p = get(layer);
        chosen = Some(p);
        if !p.use_default {
            break;
        }
    }
    chosen
}

/// A cluster palette entry's overrides (`camera_fx_palette_flags`, C.2.2).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PaletteOverride {
    pub force_exposure: bool,
    pub force_auto_exposure: bool,
    pub override_exposure_bounds: bool,
    pub override_inherent_bloom: bool,
    pub forced_exposure: f32,
    pub exposure_min: f32,
    pub exposure_max: f32,
    pub inherent_bloom: f32,
    pub bloom_intensity: f32,
}

impl PaletteOverride {
    /// From the palette entry's flag bits (0 force exposure, 1 force
    /// auto-exposure, 2 override exposure bounds, 3 override inherent bloom;
    /// bit 4 is never tested) and fields.
    pub fn from_bits(bits: u32, forced_exposure: f32, bounds: (f32, f32), inherent_bloom: f32, bloom_intensity: f32) -> Self {
        Self {
            force_exposure: bits & 1 != 0,
            force_auto_exposure: bits & 2 != 0,
            override_exposure_bounds: bits & 4 != 0,
            override_inherent_bloom: bits & 8 != 0,
            forced_exposure,
            exposure_min: bounds.0,
            exposure_max: bounds.1,
            inherent_bloom,
            bloom_intensity,
        }
    }
}

/// The values a still frame uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFxValues {
    pub exposure: Exposure,
    pub anti_bloom: f32,
    pub bloom_point: f32,
    pub bloom_inherent: f32,
    pub bloom_intensity: f32,
    /// Large, medium, small.
    pub bloom_colors: [[f32; 3]; 3],
    pub self_illum_preferred: f32,
    pub self_illum_scale: f32,
}

impl Default for CameraFxValues {
    /// `globals\default.camera_fx_settings` as C.5.1 reads it: fixed 0
    /// stops in [−6, 6], bloom point 1.2, inherent 0.2, intensity 0.2,
    /// white tints, self-illum 0 / 0.3.
    fn default() -> Self {
        Self {
            exposure: Exposure { auto: false, stops: 0.0, min: -6.0, max: 6.0, brightness: 0.035f32.log2() },
            anti_bloom: 0.0,
            bloom_point: 1.2,
            bloom_inherent: 0.2,
            bloom_intensity: 0.2,
            bloom_colors: [[1.0; 3]; 3],
            self_illum_preferred: 0.0,
            self_illum_scale: 0.3,
        }
    }
}

/// `c_camera_fx_values::update` for a still view: each parameter chosen
/// over `cluster`, `scenario` and `default` (each `None` when the level has
/// no tag), then the cluster palette entry's overrides.
pub fn camera_fx_values(
    cluster: Option<&CameraFxLayer>,
    scenario: Option<&CameraFxLayer>,
    default: Option<&CameraFxLayer>,
    palette: Option<&PaletteOverride>,
) -> CameraFxValues {
    let engine = CameraFxLayer::engine_defaults();
    let levels = [cluster, scenario, default.or(Some(&engine))];
    let pick = |get: fn(&CameraFxLayer) -> Param<f32>| choose(&levels, get).map_or(0.0, |p| p.value);
    let mut exposure = choose(&levels, |l| l.exposure).map_or(engine.exposure.value, |p| p.value);
    let mut bloom_inherent = pick(|l| l.bloom_inherent);
    let mut bloom_intensity = pick(|l| l.bloom_intensity);
    if let Some(palette) = palette {
        if palette.force_exposure {
            exposure.stops = palette.forced_exposure;
            exposure.auto = false;
        }
        if palette.force_auto_exposure {
            exposure.auto = true;
            exposure.brightness = palette.forced_exposure;
        }
        if palette.override_exposure_bounds {
            exposure.min = palette.exposure_min;
            exposure.max = palette.exposure_max;
        }
        if palette.override_inherent_bloom {
            bloom_inherent = palette.inherent_bloom;
            bloom_intensity = palette.bloom_intensity;
        }
    }
    let color = |i: usize| choose(&levels, |l| l.bloom_colors[i]).map_or([1.0; 3], |p| p.value);
    CameraFxValues {
        exposure,
        anti_bloom: pick(|l| l.anti_bloom),
        bloom_point: pick(|l| l.bloom_point),
        bloom_inherent,
        bloom_intensity,
        bloom_colors: [color(0), color(1), color(2)],
        self_illum_preferred: pick(|l| l.self_illum_preferred),
        self_illum_scale: pick(|l| l.self_illum_scale),
    }
}

impl CameraFxValues {
    /// The exposure, in stops, a still view holds: the fixed target, or an
    /// auto level's starting target, clamped into `[min, max]`
    /// (`s_real_exposure_parameter::calculate_new_value`, MCC `sub_180287288`).
    pub fn stops(&self) -> f32 {
        let (lo, hi) = (self.exposure.min.min(self.exposure.max), self.exposure.max.max(self.exposure.min));
        self.exposure.stops.clamp(lo, hi)
    }

    /// `m_render_exposure`: `2^S / 1.4938016`.
    pub fn render_exposure(&self) -> f32 {
        2f32.powf(self.stops()) * WHITE_POINT_SCALE
    }

    /// `m_illum_render_scale`: `2^((S − p)·s + p − S)`.
    pub fn illum_scale(&self) -> f32 {
        let s = self.stops();
        let p = self.self_illum_preferred;
        2f32.powf((s - p) * self.self_illum_scale + p - s)
    }

    /// `g_exposure` (and `v_exposure`).
    pub fn g_exposure(&self) -> [f32; 4] {
        [self.render_exposure(), 2f32.powf(HDR_TARGET_STOPS), 1.0, 1.0]
    }

    /// `g_alt_exposure` (and `v_alt_exposure`).
    pub fn g_alt_exposure(&self) -> [f32; 4] {
        let illum = self.illum_scale();
        [illum, illum * self.render_exposure(), 0.0, 0.0]
    }

    /// The bloom threshold `T` (C.4 steps 3–4).
    pub fn bloom_threshold(&self) -> f32 {
        let a = 2f32.powf(self.stops() * self.anti_bloom).max(1.0);
        a * WHITE_POINT_SCALE * self.bloom_point
    }

    /// The post chain's shaders for these values: the threshold, the six
    /// blurs and the composite, constants written into the source.
    pub fn post_chain(&self) -> PostChain {
        PostChain::new(self)
    }
}

/// The CPU twin of the threshold (`downsample_4x4_block_bloom`): `C`'s
/// luminance `I`, and `C × max(I·inherent, I − T)/I`.
pub fn bloom_threshold(color: [f32; 3], threshold: f32, inherent: f32) -> [f32; 3] {
    let i = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
    if i <= 0.0 {
        return [0.0; 3];
    }
    let luma = (i * inherent).max(i - threshold);
    color.map(|c| c * luma / i)
}

/// The CPU twin of the composite (`final_composite_base`): `c = min(LDR +
/// bloom, 1)`, `1.5c − 0.5c³`, × 15/16. Linear in and out.
pub fn composite(ldr: [f32; 3], bloom: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| {
        let c = (ldr[i].clamp(0.0, 1.0) + bloom[i]).min(1.0);
        (1.5 * c - 0.5 * c * c * c) * (15.0 / 16.0)
    })
}

/// The 11-tap binomial both blurs apply per axis (`gaussian_blur_fixed`,
/// MCC `sub_180299CB4`): (1, 10, 45, 120, 210, 252, 210, 120, 45, 10, 1)/1024.
pub const BLUR_WEIGHTS: [f32; 11] = [1.0, 10.0, 45.0, 120.0, 210.0, 252.0, 210.0, 120.0, 45.0, 10.0, 1.0];

/// One post stage's fragment shader.
#[derive(Debug, Clone)]
pub struct PostShader {
    pub name: &'static str,
    pub stage: ShaderStage,
}

impl PostShader {
    pub fn id(&self) -> ShaderId {
        self.stage.id()
    }
}

/// The post chain's fragment shaders, in order: threshold, the three bloom
/// levels (small, medium, large: each the 11×11 binomial at once, taps 4,
/// 16 and 64 pixels apart, the coarser adding the finer below it), the
/// composite.
#[derive(Debug, Clone)]
pub struct PostChain {
    pub threshold: PostShader,
    pub blurs: [PostShader; 3],
    pub composite: PostShader,
}

/// `x` as a WGSL float literal.
fn lit(x: f32) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    format!("{x:?}")
}

fn post_stage(name: &'static str, body: &str) -> PostShader {
    let source = format!("{POST_HEADER}\n{body}");
    PostShader {
        name,
        stage: ShaderStage { label: name, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() },
    }
}

/// Inputs as the executor binds a full-screen stage's: group 0, bindings
/// 0.., read with `textureLoad`.
const POST_HEADER: &str = r#"
@group(0) @binding(0) var input0: texture_2d<f32>;
fn load0(p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input0));
    return textureLoad(input0, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}
"#;

const SECOND_INPUT: &str = r#"
@group(0) @binding(1) var input1: texture_2d<f32>;
fn load1(p: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input1));
    return textureLoad(input1, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0);
}
"#;

impl PostChain {
    fn new(values: &CameraFxValues) -> Self {
        let threshold = post_stage(
            "halo3 bloom threshold",
            &format!(
                r#"
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    // The 4x4 block the pixel's quarter-resolution texel covers.
    let base = (vec2<i32>(frag.xy) / vec2<i32>(4)) * vec2<i32>(4);
    var c = vec3<f32>(0.0);
    for (var y = 0; y < 4; y++) {{
        for (var x = 0; x < 4; x++) {{
            c += max(load0(base + vec2<i32>(x, y)).rgb, vec3<f32>(0.0));
        }}
    }}
    c = c / 16.0;
    let i = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    if (i <= 0.0) {{
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }}
    let luma = max(i * {inherent}, i - {threshold});
    return vec4<f32>(c * luma / i, i);
}}
"#,
                inherent = lit(values.bloom_inherent),
                threshold = lit(values.bloom_threshold()),
            ),
        );
        // C.4 steps 6–8: the large level × I·L, the medium × I′·M, the small
        // × I′·S (`hdr_bloom_intensity` scaling is off unless scripted, so
        // I′ = I).
        let intensity = values.bloom_intensity;
        let [large, medium, small] = values.bloom_colors;
        let tint = |c: [f32; 3]| format!("vec3<f32>({}, {}, {})", lit(c[0] * intensity), lit(c[1] * intensity), lit(c[2] * intensity));
        let weights = BLUR_WEIGHTS.map(|w| lit(w / 1024.0)).join(", ");
        let blur = |name: &'static str, step: i32, tint: String, add: bool| {
            let extra = if add { "sum = sum + load1(p).rgb;" } else { "" };
            let header = if add { SECOND_INPUT } else { "" };
            post_stage(
                name,
                &format!(
                    r#"{header}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    var weights = array<f32, 11>({weights});
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 11; y++) {{
        for (var x = 0; x < 11; x++) {{
            sum += load0(p + vec2<i32>(x - 5, y - 5) * {step}).rgb * (weights[x] * weights[y]);
        }}
    }}
    sum = sum * {tint};
    {extra}
    return vec4<f32>(sum, 1.0);
}}
"#
                ),
            )
        };
        let blurs = [
            blur("halo3 bloom small", 4, tint(small), false),
            blur("halo3 bloom medium", 16, tint(medium), true),
            blur("halo3 bloom large", 64, tint(large), true),
        ];
        let composite = post_stage(
            "halo3 composite",
            &format!(
                r#"{SECOND_INPUT}
@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let ldr = clamp(load0(p).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let c = min(ldr + max(load1(p).rgb, vec3<f32>(0.0)), vec3<f32>(1.0));
    let toned = (1.5 * c - 0.5 * c * c * c) * (15.0 / 16.0);
    let lo = toned * 12.92;
    let hi = 1.055 * pow(toned, vec3<f32>(1.0 / 2.4)) - 0.055;
    return vec4<f32>(select(hi, lo, toned <= vec3<f32>(0.0031308)), 1.0);
}}
"#
            ),
        );
        Self { threshold, blurs, composite }
    }

    /// Every stage, for the frame's shader list.
    pub fn stages(&self) -> Vec<ShaderStage> {
        let mut out = vec![self.threshold.stage.clone()];
        out.extend(self.blurs.iter().map(|b| b.stage.clone()));
        out.push(self.composite.stage.clone());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(stops: f32, auto: bool, min: f32, max: f32) -> CameraFxLayer {
        let mut l = CameraFxLayer::engine_defaults();
        l.exposure = Param::new(false, Exposure { auto, stops, min, max, brightness: 0.045f32.log2() });
        l
    }

    /// The default tag's numbers (C.5.1): fixed 0 stops gives
    /// `g_exposure.x` = 0.66943 and `T` = 0.803.
    #[test]
    fn the_default_tag_gives_the_documented_exposure_and_threshold() {
        let v = CameraFxValues::default();
        assert!((v.render_exposure() - 0.669_43).abs() < 1e-4, "{}", v.render_exposure());
        assert!((v.bloom_threshold() - 0.803).abs() < 1e-3, "{}", v.bloom_threshold());
        assert_eq!(v.g_exposure()[1], 128.0);
        // Self-illum 0 / 0.3 at 0 stops: no change.
        assert!((v.illum_scale() - 1.0).abs() < 1e-6);
    }

    /// Guardian (C.5.2): auto, 0 stops in [1.25, 2.5]: the still view holds
    /// 1.25 stops, exposure 1.59; self-illum at scale 0.3 follows less.
    #[test]
    fn an_auto_level_is_held_inside_its_bounds() {
        let guardian = layer(0.0, true, 1.25, 2.5);
        let v = camera_fx_values(None, Some(&guardian), Some(&layer(0.0, false, -6.0, 6.0)), None);
        assert!(v.exposure.auto);
        assert_eq!(v.stops(), 1.25);
        assert!((v.render_exposure() - 1.592).abs() < 2e-3, "{}", v.render_exposure());
        // illum = 2^(-0.7 S) when preferred is 0 and scale 0.3.
        let mut v3 = v;
        v3.self_illum_scale = 0.3;
        assert!((v3.illum_scale() - 2f32.powf(-0.7 * 1.25)).abs() < 1e-6);
        // The must-disagree case: unclamped, the exposure would be 0.669.
        assert!((v.render_exposure() - 0.669).abs() > 0.5);
    }

    /// `choose_valid_parameter`: a level saying `use default` passes to the
    /// next; the last level reached is used whatever its flag.
    #[test]
    fn each_parameter_falls_through_levels_that_say_use_default() {
        let mut cluster = layer(5.0, false, -6.0, 6.0);
        cluster.bloom_point = Param::new(true, 9.0);
        let mut scenario = layer(1.0, false, -6.0, 6.0);
        scenario.bloom_point = Param::new(false, 2.0);
        let mut default = layer(0.0, false, -6.0, 6.0);
        default.bloom_point = Param::new(true, 1.2);
        let v = camera_fx_values(Some(&cluster), Some(&scenario), Some(&default), None);
        assert_eq!(v.exposure.stops, 5.0, "the cluster's exposure does not say use default");
        assert_eq!(v.bloom_point, 2.0, "the cluster's bloom point does");
        // Everything saying use default: the default level's value stands.
        scenario.bloom_point.use_default = true;
        let v = camera_fx_values(Some(&cluster), Some(&scenario), Some(&default), None);
        assert_eq!(v.bloom_point, 1.2);
    }

    /// Palette bit 0 forces a fixed exposure; bit 1, applied after, turns
    /// auto back on with the forced value as brightness; bit 3 replaces
    /// inherent bloom and bloom intensity (jungle's `underwater`, C.5.2).
    #[test]
    fn palette_overrides_apply_in_the_engine_order() {
        let base = layer(0.0, true, 0.5, 3.3);
        let underwater = PaletteOverride::from_bits(0x09, -10.0, (0.0, 0.0), 1.5, 0.0);
        let v = camera_fx_values(None, Some(&base), None, Some(&underwater));
        assert!(!v.exposure.auto);
        assert_eq!(v.exposure.stops, -10.0);
        assert_eq!((v.bloom_inherent, v.bloom_intensity), (1.5, 0.0));
        // Bounds not overridden: the still view clamps the forced −10 to 0.5.
        assert_eq!(v.stops(), 0.5);
        let both = PaletteOverride::from_bits(0x03, -2.0, (0.0, 0.0), 0.0, 0.0);
        let v = camera_fx_values(None, Some(&base), None, Some(&both));
        assert!(v.exposure.auto, "bit 1 wins over bit 0");
        assert_eq!(v.exposure.brightness, -2.0);
    }

    #[test]
    fn the_threshold_keeps_hue_and_the_composite_follows_the_curve() {
        let c = bloom_threshold([2.0, 1.0, 0.5], 0.8, 0.2);
        let i = 0.299 * 2.0 + 0.587 + 0.114 * 0.5;
        let expect = (i - 0.8) / i;
        assert!((c[0] / 2.0 - expect).abs() < 1e-6 && (c[2] / 0.5 - expect).abs() < 1e-6);
        // Dim colour: the inherent share.
        let dim = bloom_threshold([0.1, 0.1, 0.1], 0.8, 0.2);
        assert!((dim[0] - 0.02).abs() < 1e-6);
        // White saturates at 15/16 (the identity LUT), half is 1.5·0.5 − 0.5·0.125.
        assert!((composite([1.0; 3], [0.0; 3])[0] - 15.0 / 16.0).abs() < 1e-6);
        assert!((composite([0.5; 3], [0.0; 3])[0] - (0.75 - 0.0625) * 15.0 / 16.0).abs() < 1e-6);
        assert!((BLUR_WEIGHTS.iter().sum::<f32>() - 1024.0).abs() < 1e-3);
    }

    /// Each set of values makes its own shaders, and they parse as WGSL.
    #[test]
    fn the_post_chain_is_valid_wgsl_and_bakes_its_values() {
        let a = CameraFxValues::default().post_chain();
        let other = CameraFxValues { bloom_point: 3.0, ..CameraFxValues::default() };
        let b = other.post_chain();
        assert_ne!(a.threshold.id(), b.threshold.id(), "another threshold is another shader");
        assert_eq!(a.composite.id(), b.composite.id(), "the composite reads no value");
        for stage in a.stages() {
            let StageSource::Wgsl(source) = &stage.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {e}", stage.label));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", stage.label));
        }
        assert_eq!(a.stages().len(), 5);
    }
}
