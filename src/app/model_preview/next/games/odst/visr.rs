//! VISR (vision mode) over an ODST level: the `vision_mode` tag's settings,
//! the constants the engine gives the composite, and the composite itself
//! as a full-screen stage after the post chain. ODST only (Halo 3 has no
//! vision mode; nothing in Ares corresponds), read in ODST's
//! `atlas_tag_test.exe`:
//!
//! - When: in the HUD stage, after the scene's postprocess, while the
//!   screen effect's `vision mode` is above 0 (`vision_mode_render`,
//!   `0x14059BF10`; explicit shader 91, `hud_camera_nightvision`).
//! - Settings: the scenario's `vision mode override`, else
//!   `rasterizer_globals` `Vision Mode Settings` (`vision_mode_get_globals`,
//!   `0x14059B7F0`); the ping block by camera (`vision_mode_get_ping_settings`,
//!   `0x14059B8A0`: 0 on foot, 1 in a vehicle seat, 2 a flying camera).
//! - Constants (`vision_mode_set_shader_constants`, `0x14059C370`):
//!   `falloff = (8^(1/8) / radius)`; with the ping cycle
//!   `C = speed·delay + width + radius` and the phase `p` (cycles, kept in
//!   `[1, 2)` once the first ping has gone out), `ping = (C·frac(p),
//!   min(C·p, radius), −1/width, falloff power)`; per class `i`, with the
//!   colour functions evaluated at `frac(p)` and `s` the vision intensity:
//!   `colors[i][0] = (default·intensity·s, alpha·s)`, `colors[i][1] =
//!   (ping·ping intensity·s, overlapping dimming factor)`.
//! - Composite (`hud_camera_nightvision.hlsl`, DX11 path): the Laplacian of
//!   scene depth over the four neighbours, divided by the centre (discard
//!   at or below 1/255); the class index from stencil `(s + 32) >> 6`;
//!   dimmed by the class's factor where the Laplacian is positive; the
//!   distance falloff `exp2(−(d·falloff.x)^8)`, the clip at `ping.y`, the
//!   pulse `saturate(1 + ping.z·(ping.x − d))^4` behind the wavefront; out
//!   `rgb = g·(default + ping colour·pulse)·mask`, `a = default.a·mask`
//!   (`LDR_ALPHA_ADJUST` is `g_exposure.w`, 1 here).
//!
//! The world (structure and instanced geometry) is not redrawn: it keeps
//! the stencil the view clears to, 254, which reads as class 4, the tag's
//! "EVERYTHING ELSE" (1-odst section 5.1). Here every pixel reads as class
//! 4: objects are not redrawn into a class (see `objects::visr_class` for
//! the classes they would take). Also left out: the mask bitmap (taken as 1
//! over the screen), the ping sound, the HUD fade. Depth is read as the
//! renderer stores it, reversed (near 1): MCC Halo 3's depth target is
//! reversed too (1-h3-level.md C table: D32 reversed-Z), and the
//! Laplacian over the centre is then independent of the near plane
//! [inferred: ODST MCC's depth convention taken to be Halo 3 MCC's]. The
//! blend is `ONE, INV_SRC_ALPHA`: `c_hud_camera_view::render` (`0x14093D7D0`)
//! calls `c_rasterizer::set_alpha_blend_mode(7)` (`0x14090C8E0`, Ares
//! `_alpha_blend_multiply_add`) around the composite, and that function
//! packs mode 7 as mode 5's state `0x3C9844C2` (colour source 2 = ONE,
//! destination 6 = INV_SRC_ALPHA; mode 3, alpha blend, is 5/6). So a class
//! of alpha 0 (every class of `default_vision_mode`) adds its colour.

use std::sync::Arc;

use blam_tags::TagStruct;
use blam_tags::tag_function::TagFunction;

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::{BlendKey, PassState};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName};
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetRef, TargetSet};

/// The ping block a camera reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisrCamera {
    OnFoot,
    InVehicle,
    /// A flying camera: the preview's free camera.
    Flying,
}

impl VisrCamera {
    fn prefix(self) -> &'static str {
        match self {
            Self::OnFoot => "on_foot",
            Self::InVehicle => "in_vehicle",
            Self::Flying => "flying_camera",
        }
    }
}

/// One ping block.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PingSettings {
    pub radius: f32,
    pub speed: f32,
    pub width: f32,
    pub falloff: f32,
    pub delay: f32,
}

impl PingSettings {
    /// `C = speed·delay + width + radius`: the distance one cycle covers.
    pub fn cycle(&self) -> f32 {
        self.speed * self.delay + self.width + self.radius
    }

    /// The phase a still view holds: past the first ping (`[1, 2)`), the
    /// second's wavefront just beyond the radius and its width, so no pulse
    /// lights the world and the clip is the whole radius [inferred: a still
    /// view's choice; the engine advances the phase every frame].
    pub fn settled_phase(&self) -> f32 {
        let c = self.cycle();
        if c <= 0.0 {
            return 1.0;
        }
        (1.0 + (self.radius + self.width) / c).min(1.999)
    }
}

/// One class's colours, as the tag states them.
#[derive(Clone, Default)]
pub struct VisrClass {
    pub default_color: Option<Arc<TagFunction>>,
    pub ping_color: Option<Arc<TagFunction>>,
    pub alpha: f32,
    pub intensity: f32,
    pub ping_intensity: f32,
    pub dimming: f32,
}

impl std::fmt::Debug for VisrClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisrClass")
            .field("alpha", &self.alpha)
            .field("intensity", &self.intensity)
            .field("ping_intensity", &self.ping_intensity)
            .field("dimming", &self.dimming)
            .finish()
    }
}

/// A `vision_mode` tag's settings.
#[derive(Debug, Clone, Default)]
pub struct VisionMode {
    /// On foot, in a vehicle, flying camera.
    pub pings: [PingSettings; 3],
    /// Weapons/equipment/vehicles/devices, friendly bipeds, enemy bipeds,
    /// terminals, everything else.
    pub classes: [VisrClass; 5],
    pub mask_bitmap: Option<String>,
    pub camera_fx_overlay: Option<String>,
}

/// A real by its clean name, or the same name with the `!` the layout may
/// keep on it.
fn real(root: TagStruct<'_>, name: &str) -> f32 {
    root.read_real(name).or_else(|| root.read_real(&format!("{name}!"))).unwrap_or(0.0)
}

fn color_function(root: TagStruct<'_>, name: &str) -> Option<Arc<TagFunction>> {
    let holder = root.field(name)?.as_struct()?;
    let mapping = holder.field("Mapping")?.as_struct()?;
    let data = mapping.field("data")?.as_data()?;
    TagFunction::parse(data).ok().map(Arc::new)
}

impl VisionMode {
    /// The settings from a `vision_mode` tag's root.
    pub fn from_root(root: TagStruct<'_>) -> Self {
        let ping = |camera: VisrCamera| {
            let p = camera.prefix();
            PingSettings {
                radius: real(root, &format!("{p}_radius")),
                speed: real(root, &format!("{p} ping speed")),
                width: real(root, &format!("{p} ping width")),
                falloff: real(root, &format!("{p} ping falloff")),
                delay: real(root, &format!("{p} ping delay")),
            }
        };
        let class = |i: usize| VisrClass {
            default_color: color_function(root, &format!("default color {i}")),
            ping_color: color_function(root, &format!("ping color {i}")),
            alpha: real(root, &format!("alpha {i}")),
            intensity: real(root, &format!("intensity {i}")),
            ping_intensity: real(root, &format!("ping intensity {i}")),
            dimming: real(root, &format!("overlapping dimming factor {i}")),
        };
        Self {
            pings: [ping(VisrCamera::OnFoot), ping(VisrCamera::InVehicle), ping(VisrCamera::Flying)],
            classes: std::array::from_fn(class),
            mask_bitmap: root.read_tag_ref_path("mask bitmap").filter(|p| !p.is_empty()),
            camera_fx_overlay: root.read_tag_ref_path("camera fx overlay").filter(|p| !p.is_empty()),
        }
    }

    pub fn ping(&self, camera: VisrCamera) -> PingSettings {
        self.pings[camera as usize]
    }
}

/// The `vision_mode` tag a scenario draws with: its `vision mode override`,
/// else `rasterizer_globals`' `Vision Mode Settings`.
pub fn vision_mode_path(scenario: TagStruct<'_>, rasterizer_globals: Option<TagStruct<'_>>) -> Option<String> {
    scenario
        .read_tag_ref_path("vision mode override")
        .filter(|p| !p.is_empty())
        .or_else(|| rasterizer_globals?.read_tag_ref_path("Vision Mode Settings").filter(|p| !p.is_empty()))
}

/// What the composite reads (`vision_mode_set_shader_constants`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisrConstants {
    pub falloff: [f32; 4],
    pub ping: [f32; 4],
    /// `colors[5][2]`.
    pub colors: [[[f32; 4]; 2]; 5],
}

/// The constants for `settings` on `camera` at phase `phase` (cycles) and
/// vision intensity `intensity`.
pub fn visr_constants(settings: &VisionMode, camera: VisrCamera, phase: f32, intensity: f32) -> VisrConstants {
    let ping = settings.ping(camera);
    let cycle = ping.cycle();
    let at = cycle * phase;
    let distance = if cycle > 0.0 { at - (at / cycle).floor() * cycle } else { 0.0 };
    let width = if ping.width != 0.0 { ping.width } else { f32::MIN_POSITIVE };
    let t = phase - phase.trunc();
    let rgb = |function: &Option<Arc<TagFunction>>| {
        function.as_ref().map_or([0.0; 3], |f| {
            let c = f.evaluate_color(t, 0.0);
            [c.red, c.green, c.blue]
        })
    };
    let colors = std::array::from_fn(|i| {
        let class = &settings.classes[i];
        let (d, p) = (rgb(&class.default_color), rgb(&class.ping_color));
        let (a, b) = (intensity * class.intensity, intensity * class.ping_intensity);
        [[d[0] * a, d[1] * a, d[2] * a, intensity * class.alpha], [p[0] * b, p[1] * b, p[2] * b, class.dimming]]
    });
    let radius = if ping.radius > 0.0 { ping.radius } else { f32::MAX };
    VisrConstants {
        falloff: [8f32.powf(0.125) / radius, 0.0, 0.0, 0.0],
        ping: [distance, at.min(ping.radius), -1.0 / width, ping.falloff],
        colors,
    }
}

/// The CPU twin of the composite's distance terms: `(mask, pulse)` at
/// distance `d`.
pub fn visr_mask_and_pulse(constants: &VisrConstants, d: f32) -> (f32, f32) {
    let q = d * constants.falloff[0];
    let mut mask = (-(q.powi(8))).exp2();
    let after = constants.ping[0] - d;
    let pulse = (1.0 + constants.ping[2] * after).clamp(0.0, 1.0).powi(4) * f32::from(u8::from(constants.ping[0] >= d));
    mask *= f32::from(u8::from(constants.ping[1] >= d));
    (mask, pulse)
}

/// The world's class (stencil 254 → index 4).
pub const WORLD_CLASS: usize = 4;

fn lit(x: f32) -> String {
    let x = if x.is_finite() { x } else { 0.0 };
    format!("{x:?}")
}

fn vec4(v: [f32; 4]) -> String {
    format!("vec4<f32>({}, {}, {}, {})", lit(v[0]), lit(v[1]), lit(v[2]), lit(v[3]))
}

/// The composite for `view` (its projection must be the level camera's
/// reversed infinite one, [`DepthConvention::Direct`]) as WGSL, constants
/// written in. `None` for another projection.
pub fn visr_shader(constants: &VisrConstants, view: &View) -> Option<ShaderStage> {
    let p = &view.projection;
    let reversed_infinite = view.depth == DepthConvention::Direct && p[2][2] == 0.0 && p[2][3] == -1.0 && p[3][2] > 0.0;
    if !reversed_infinite || p[0][0] == 0.0 || p[1][1] == 0.0 {
        return None;
    }
    let [c0, c1] = constants.colors[WORLD_CLASS];
    let source = format!(
        r#"
@group(0) @binding(0) var depth: texture_2d<f32>;
fn z(p: vec2<i32>) -> f32 {{
    let size = vec2<i32>(textureDimensions(depth));
    return textureLoad(depth, clamp(p, vec2<i32>(0), size - vec2<i32>(1)), 0).r;
}}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let p = vec2<i32>(frag.xy);
    let o = z(p);
    if (o <= 0.0) {{
        discard;
    }}
    let lx = (z(p + vec2<i32>(1, 0)) + z(p - vec2<i32>(1, 0))) - 2.0 * o;
    let ly = (z(p + vec2<i32>(0, 1)) + z(p - vec2<i32>(0, 1))) - 2.0 * o;
    var g = clamp(sqrt(lx * lx + ly * ly) / o, 0.0, 1.0);
    if (g <= 1.0 / 255.0) {{
        discard;
    }}
    let c0 = {c0};
    let c1 = {c1};
    if (lx + ly > 0.0) {{
        g = g * c1.a;
    }}
    let d_view = {near} / o;
    let ndc = vec2<f32>(frag.x / {w} * 2.0 - 1.0, 1.0 - frag.y / {h} * 2.0);
    let v = vec3<f32>(ndc.x * d_view / {fx}, ndc.y * d_view / {fy}, d_view);
    let d = length(v);
    let q = d * {falloff};
    let q2 = q * q;
    let q4 = q2 * q2;
    var mask = exp2(-(q4 * q4));
    let pulse = pow(clamp(1.0 + {ping_z} * ({ping_x} - d), 0.0, 1.0), 4.0) * step(d, {ping_x});
    mask = mask * step(d, {ping_y});
    let rgb = g * (c0.rgb + c1.rgb * pulse) * mask;
    return vec4<f32>(rgb, c0.a * mask);
}}
"#,
        c0 = vec4(c0),
        c1 = vec4(c1),
        near = lit(p[3][2]),
        w = lit(view.size[0].max(1) as f32),
        h = lit(view.size[1].max(1) as f32),
        fx = lit(p[0][0]),
        fy = lit(p[1][1]),
        falloff = lit(constants.falloff[0]),
        ping_x = lit(constants.ping[0]),
        ping_y = lit(constants.ping[1]),
        ping_z = lit(constants.ping[2]),
    );
    Some(ShaderStage { label: "odst visr", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() })
}

/// VISR over a level: the settings, the camera's ping block, the phase and
/// the intensity a still view holds.
#[derive(Debug, Clone)]
pub struct VisrOverlay {
    pub settings: VisionMode,
    pub camera: VisrCamera,
    pub phase: f32,
    /// The screen effect's vision value (1: fully on).
    pub intensity: f32,
}

impl VisrOverlay {
    /// The preview's: a flying camera, settled, fully on.
    pub fn still(settings: VisionMode) -> Self {
        let phase = settings.ping(VisrCamera::Flying).settled_phase();
        Self { settings, camera: VisrCamera::Flying, phase, intensity: 1.0 }
    }

    pub fn constants(&self) -> VisrConstants {
        visr_constants(&self.settings, self.camera, self.phase, self.intensity)
    }

    /// Whether the camera fx overlay applies (`setup_camera_fx_parameters`
    /// passes it when vision mode is above 0.9, 1-odst section 4.6).
    pub fn overlays_camera_fx(&self) -> bool {
        self.intensity > 0.9
    }
}

/// `ONE, ONE_MINUS_SRC_ALPHA`: the game's blend mode 7 around the VISR
/// composite (`set_alpha_blend_mode` `0x14090C8E0`, colour factors of its
/// packed state `0x3C9844C2`). The alpha channel takes the same factors
/// here; the LDR picture's alpha is not shown.
pub fn visr_blend() -> BlendKey {
    let component = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component }))
}

impl VisrConstants {
    /// One line for a gate: the ping and falloff, and the world class's
    /// colours (what every pixel draws with).
    pub fn describe(&self) -> String {
        format!("falloff {:?}, ping {:?}, world colours {:?}", self.falloff, self.ping, self.colors[WORLD_CLASS])
    }
}

/// The composite's stage: full screen over the LDR picture, reading scene
/// depth, blended as the game blends it ([`visr_blend`]).
pub fn visr_stage(shader: &ShaderStage) -> StageDesc {
    StageDesc {
        name: "odst visr",
        kind: StageKind::FullScreen(shader.id()),
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Depth] },
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        entry: EntryName("odst_visr"),
        order: DrawOrder::StateSorted,
        state_override: Some(PassState::blended(visr_blend())),
        ..StageDesc::default()
    }
}

/// `frame` with VISR drawn last, over the picture the post chain wrote.
/// False (the frame unchanged) when the view's projection is not the
/// level camera's.
pub fn insert_visr(frame: &mut FrameDesc, view: &View, overlay: &VisrOverlay) -> bool {
    let Some(shader) = visr_shader(&overlay.constants(), view) else { return false };
    frame.stages.push(visr_stage(&shader));
    frame.shaders.push(shader);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::app::model_preview::load::TagReader;
    use crate::app::model_preview::next::camera::projection::{look_along, reversed_infinite_projection};
    use crate::core::game::GameId;

    fn settings(radius: f32, width: f32, speed: f32, delay: f32) -> VisionMode {
        let mut s = VisionMode::default();
        s.pings[2] = PingSettings { radius, speed, width, falloff: 2.0, delay };
        for (i, class) in s.classes.iter_mut().enumerate() {
            class.alpha = 0.5;
            class.intensity = 1.0 + i as f32;
            class.ping_intensity = 2.0;
            class.dimming = 0.25;
        }
        s
    }

    /// The engine's numbers: falloff `8^(1/8)/radius` (1/256 at the
    /// radius), the ping cycle, the clip at the radius once past the first
    /// ping; the settled phase lights no pulse inside the radius (the
    /// control: the wavefront at 20 does).
    #[test]
    fn constants_follow_set_shader_constants() {
        let s = settings(40.0, 5.0, 10.0, 2.0);
        let ping = s.ping(VisrCamera::Flying);
        assert_eq!(ping.cycle(), 65.0);
        let still = VisrOverlay::still(s.clone());
        let c = still.constants();
        assert!((c.falloff[0] - 8f32.powf(0.125) / 40.0).abs() < 1e-7);
        assert_eq!(c.ping[1], 40.0, "the clip is the radius");
        assert!((c.ping[0] - 45.0).abs() < 1e-3, "the wavefront just past radius + width: {}", c.ping[0]);
        assert_eq!(c.ping[2], -0.2);
        let (mask, pulse) = visr_mask_and_pulse(&c, 40.0);
        assert!((mask - 1.0 / 256.0).abs() < 1e-6, "1/256 at the radius: {mask}");
        for d in [0.0, 10.0, 39.0] {
            assert_eq!(visr_mask_and_pulse(&c, d).1, 0.0, "no pulse at {d}");
        }
        assert_eq!(pulse, 0.0);
        assert_eq!(visr_mask_and_pulse(&c, 41.0).0, 0.0, "clipped past the radius");
        // A wavefront at 20 (phase 1 + 20/65) pulses just behind it.
        let moving = visr_constants(&s, VisrCamera::Flying, 1.0 + 20.0 / 65.0, 1.0);
        assert!((moving.ping[0] - 20.0).abs() < 1e-3);
        assert!(visr_mask_and_pulse(&moving, 19.5).1 > 0.5, "0.9^4 just behind the wavefront");
        assert_eq!(visr_mask_and_pulse(&moving, 21.0).1, 0.0, "nothing ahead of the wavefront");
        // Before the first ping reaches the radius the clip is the wavefront.
        let first = visr_constants(&s, VisrCamera::Flying, 0.25, 1.0);
        assert!((first.ping[1] - 16.25).abs() < 1e-3);
        // Colours: intensity × s, alpha × s, the dimming as is.
        let half = visr_constants(&s, VisrCamera::Flying, 1.5, 0.5);
        assert_eq!(half.colors[4][0][3], 0.25);
        assert_eq!(half.colors[4][1][3], 0.25);
    }

    fn level_view() -> View {
        let position = [0.0, 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 16.0 / 9.0, 0.05),
            size: [320, 180],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// The composite is valid WGSL, bakes its constants (other settings,
    /// another shader) and goes last over the LDR target; a GL-form view
    /// is refused (the control).
    #[test]
    fn the_composite_is_valid_wgsl_and_goes_last() {
        let overlay = VisrOverlay::still(settings(40.0, 5.0, 10.0, 2.0));
        let view = level_view();
        let shader = visr_shader(&overlay.constants(), &view).expect("the level camera's projection");
        let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        let other = VisrOverlay::still(settings(80.0, 5.0, 10.0, 2.0));
        assert_ne!(visr_shader(&other.constants(), &view).unwrap().id(), shader.id());
        let mut frame = FrameDesc { stages: vec![StageDesc { name: "halo3 composite", ..StageDesc::default() }], ..FrameDesc::default() };
        assert!(insert_visr(&mut frame, &view, &overlay));
        let last = frame.stages.last().unwrap();
        assert_eq!(last.name, "odst visr");
        // Alpha 0 (every class of the kit's default vision mode) must still
        // add its colour; the control: a source-alpha blend would add none.
        let blend = last.state_override.as_ref().unwrap().blend[0].state().unwrap();
        assert_eq!(blend.color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(blend.color.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
        assert_ne!(BlendKey::alpha().state().unwrap().color.src_factor, wgpu::BlendFactor::One);
        assert_eq!(last.targets.inputs, vec![TargetRef::Depth]);
        assert_eq!(frame.shaders.len(), 1);
        let gl = View { depth: DepthConvention::GlFixup, ..view };
        assert!(visr_shader(&overlay.constants(), &gl).is_none());
    }

    /// The kit's default vision mode (h100 and sc100 have no override,
    /// 1-odst section 5.1) reads: a flying-camera radius, the world class's
    /// colours, a camera fx overlay. Prints what it read.
    #[test]
    fn the_kit_vision_mode_reads() {
        let Some(root) = kit_root(GameId::Halo3Odst) else { return };
        let source = kit_source_at(&root, GameId::Halo3Odst);
        let reader = TagReader::new(&source);
        let globals = reader.load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg").ok();
        let mut paths = Vec::new();
        for scenario in ["levels\\atlas\\h100\\h100", "levels\\atlas\\sc100\\sc100", "levels\\atlas\\l200\\l200"] {
            let tag = reader.load(scenario, "scenario", *b"scnr").expect("the ODST scenario reads");
            let path = vision_mode_path(tag.root(), globals.as_ref().map(|g| g.root())).expect("a vision mode");
            eprintln!("NOTE {scenario}: vision mode {path}");
            paths.push(path);
        }
        assert_eq!(paths[0], paths[1], "h100 and sc100 take the globals' vision mode");
        assert_ne!(paths[0], paths[2], "the control: l200 overrides it");
        let tag = reader.load(&paths[0], "vision_mode", *b"vmdx").expect("the vision mode reads");
        let mode = VisionMode::from_root(tag.root());
        let ping = mode.ping(VisrCamera::Flying);
        eprintln!("NOTE vision mode: pings {:?}, classes {:?}, overlay {:?}, mask {:?}", mode.pings, mode.classes, mode.camera_fx_overlay, mode.mask_bitmap);
        assert!(ping.radius > 0.0, "a flying-camera radius");
        assert!(mode.classes[WORLD_CLASS].default_color.is_some(), "the world's colour function reads");
        let c = VisrOverlay::still(mode.clone()).constants();
        eprintln!("NOTE world colours {:?}, falloff {:?}, ping {:?}", c.colors[WORLD_CLASS], c.falloff, c.ping);
        assert!(c.colors[WORLD_CLASS][0][..3].iter().any(|x| *x > 0.0), "the world class draws a colour");
    }
}
