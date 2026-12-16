//! Halo 2's level frame on the wgpu renderer (H2-B): `render_scene`'s passes
//! for scene type 1 (`M 0x69EEB0`, 1-h2-level §1.3) as a stage table, the
//! depth-as-colour target the fog reads, and the full-screen passes that
//! ship no source (atmospheric and sky fog, the bloom chain, gamma) through
//! H2-X's translator ([`screen`](super::screen)), each with the engine's
//! constants (3-h2-carryover §1.7, §3).
//!
//! The stages, in `render_scene`'s order (step numbers are 1-h2-level's):
//!
//! | Step | Stage | What draws |
//! |---|---|---|
//! | 0 | clear | `render_fog`'s clear colour in bytes, alpha 0; depth, stencil ([`h2_clear_color`]) |
//! | 1 | `h2 texaccum`, `h2 light albedo` | into `target_t` ([`TEXACCUM_TARGET`]) |
//! | 2 | `h2 lightmap`, `h2 object lightmap` | structure by its lightmap implementation; objects by the object path's |
//! | 3–4 | `h2 prt`, `h2 environment` | |
//! | 5, 6 | `h2 decal layer`, `h2 decals 0` | the shader-system decal layer; decal layer 0 (lit alpha blend, pre-light) |
//! | 8 | `h2 self-illumination` | |
//! | 10–12 | `h2 decals 1`, `h2 overlay`, `h2 decals 2-6` | |
//! | 13 | `h2 sky` | the sky, at the far plane |
//! | 14 | `h2 fog layer` | planar fog's sections |
//! | 14b | `z as target` | depth as three colour digits ([`z_target_stage`]) |
//! | 15 | `h2 atmospheric fog`, `h2 sky fog` | full-screen, premultiplied over |
//! | 16 | frame copy, `h2 water` | the refraction copy, then water |
//! | 20–22 | `h2 transparent`, `fx frame copy`, `particles` | far to near; effect scenery's particles when [`H2LevelOptions::particles`] |
//! | 17 / 24 | `h2 patchy fog layers`, `h2 patchy fog` | added by `halo2_compose` ([`super::patchy_fog`]) |
//! | 19 | `h2 weather plates`, `h2 weather` | added by `halo2_compose` ([`super::weather_plates`], [`super::weather`]), before the transparents |
//! | 7 | `h2 shadow generate`, `h2 shadow blur` ×2, `h2 shadow apply` | per caster, added by `halo2_compose` ([`super::shadows`]), before self-illumination |
//! | 9 | `h2 light albedo (lights)`, `h2 light diffuse` | added by `halo2_compose` ([`super::dynamic_lights`]), after self-illumination |
//! | 25 | `h2 selfibloomination clear`, `h2 selfibloomination` | added by `halo2_compose`: alpha cleared to 0, render layer 17 |
//! | 26 | `h2 lens flares` | added by `halo2_compose` ([`super::lens_flares`]), before the postprocess |
//! | 29 | bloom, gamma | `rasterizer_postprocess_scene` (`M 0x90CCA0`) |
//!
//! Weather (step 19, `h2 weather`) is added by `halo2_compose`
//! ([`super::weather`]). First-person models are not in the table. The step-1 `h2 light albedo` stage
//! is the GL preview's single fill (`[deviation]`: the game draws layer 14
//! per light only; one kit template, `tex_bump_one_change_color`, has the
//! layer, and it has no texaccum layer whose output the fill could replace;
//! that its lightmap pass reads no texaccum is `[inferred]`). Halo 2 draws nothing of the world while
//! the camera is outside every cluster ([`h2_world_visible`]); the level
//! view's all-clusters toggle draws it anyway.

use std::sync::Arc;

use super::materials::{FRAME_COPY_TARGET, H2_TARGET_FORMAT, TEXACCUM_TARGET};
use super::screen::{H2_SCREEN, H2ScreenMaterial, LINEAR_CLAMP, ScreenCoord, ScreenVertex, gradient_texture, screen_state, screen_stage};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::SamplerState;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::dxbc::{Library, Role};

/// The full-screen roles the level frame draws.
#[cfg(test)]
pub const SCREEN_ROLES: [Role; 7] =
    [Role::FogAtmospheric, Role::FogSky, Role::BloomThreshold, Role::ScreenCopy, Role::BloomBlur4, Role::BloomComposite, Role::ScreenGamma];

/// `target_z` (rasterizer target 3): depth as colour digits.
pub const Z_TARGET: TargetRef = TargetRef::Frame(2);
/// Target 39, `resolved`: the scene copied for the bloom and gamma to read.
pub const RESOLVED_TARGET: TargetRef = TargetRef::Frame(3);
/// Targets 5, 6, 7 and 8: `bloom_downsampled`, `bloom_downsampled2`,
/// `bloom_primary`, `bloom_secondary`.
pub const BLOOM_DOWNSAMPLED: TargetRef = TargetRef::Frame(4);
pub const BLOOM_DOWNSAMPLED2: TargetRef = TargetRef::Frame(5);
pub const BLOOM_PRIMARY: TargetRef = TargetRef::Frame(6);
pub const BLOOM_SECONDARY: TargetRef = TargetRef::Frame(7);

/// What the world stages select.
pub const WORLD: DrawableTags =
    DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::DECORATOR);

/// Whether the frame draws the world: Halo 2 draws nothing while the camera
/// is in no cluster (`CameraClusterState` is `None` before any leaf); the
/// level view's all-clusters toggle draws it anyway.
pub fn h2_world_visible(camera_cluster: Option<u16>, all_clusters: bool) -> bool {
    camera_cluster.is_some() || all_clusters
}

/// A bloom target's size for a `scene`-sized frame: `side·A × side`, A the
/// back buffer's width over its height (`rasterizer_targets_allocate`
/// `M 0x9464F0`), the width truncated.
pub fn bloom_size(scene: [u32; 2], side: u32) -> [u32; 2] {
    let width = u64::from(side) * u64::from(scene[0]) / u64::from(scene[1].max(1));
    [(width as u32).max(1), side]
}

/// The frame's own targets for a `scene`-sized frame, in [`TargetRef::Frame`]
/// order: texaccum, frame copy, `target_z`, resolved, the four bloom targets.
pub fn h2_level_targets(scene: [u32; 2]) -> Vec<TargetDesc> {
    let target = |name, size| TargetDesc { name, format: H2_TARGET_FORMAT, size };
    vec![
        target("texaccum", None),
        target("frame copy", None),
        target("z as target", None),
        target("resolved", None),
        target("bloom downsampled", Some(bloom_size(scene, 480))),
        target("bloom downsampled2", Some(bloom_size(scene, 240))),
        target("bloom primary", Some(bloom_size(scene, 120))),
        target("bloom secondary", Some(bloom_size(scene, 120))),
    ]
}

/// The bloom's two numbers, `rasterizer_postprocess_scene`'s defaults
/// (3-h2-carryover §3.1) and a fog or sky override.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2Bloom {
    pub threshold: f32,
    /// `b`, the composite's brightness.
    pub brightness: f32,
    /// Whether the self-illumination bloom layer (17) began this scene: the
    /// frame's alpha then blooms grey (`F`).
    pub selfibloomination: bool,
}

/// `rasterizer_bloom_default_threshold`.
pub const BLOOM_THRESHOLD: f32 = 0.9;
/// `clamp01((0.5 + 1) × 0.5 × 0.5)`: the two-point table's constant 0.5s.
pub const BLOOM_BRIGHTNESS: f32 = 0.375;

impl Default for H2Bloom {
    fn default() -> Self {
        Self { threshold: BLOOM_THRESHOLD, brightness: BLOOM_BRIGHTNESS, selfibloomination: false }
    }
}

impl H2Bloom {
    /// With an override of `amount` (above 0 applies), its threshold and
    /// brightness: `lerp(default, override, amount)`.
    pub fn overridden(amount: f32, threshold: f32, brightness: f32) -> Self {
        let mut bloom = Self::default();
        if amount > 0.0 {
            bloom.threshold = BLOOM_THRESHOLD + (threshold - BLOOM_THRESHOLD) * amount;
            bloom.brightness = BLOOM_BRIGHTNESS + (brightness - BLOOM_BRIGHTNESS) * amount;
        }
        bloom
    }

    fn f(self) -> f32 {
        if self.selfibloomination { 1.0 } else { 0.0 }
    }

    /// Step 1's `constants` = `(F, 0, 0.125, threshold)` and `tex_size` =
    /// the tap offset `(⌊W/w₇⌋·0.25/W, ⌊H/h₇⌋·0.25/H)`.
    pub fn threshold_constants(self, scene: [u32; 2]) -> ([f32; 4], [f32; 2]) {
        let primary = bloom_size(scene, 120);
        let offset = |side: u32, small: u32| (side / small.max(1)) as f32 * 0.25 / side.max(1) as f32;
        ([self.f(), 0.0, 0.125, self.threshold], [offset(scene[0], primary[0]), offset(scene[1], primary[1])])
    }

    /// Step 5's `brightness` = `(b, b, b, 1)` and `bloom_alpha_flag.x` = F.
    pub fn composite_constants(self) -> ([f32; 4], f32) {
        let b = self.brightness;
        ([b, b, b, 1.0], self.f())
    }
}

/// The vertex side of the bloom pass `role` for a `scene`-sized frame
/// (S4-H2, read in `halo2_tag_test`): the threshold and the composite are
/// drawn by `rasterizer_fullscreen_pass_to_target` (`M 0x944F70`) with its
/// last argument set, so its bounds are the scene's `(0, W, 0, H)`
/// (`sub_90C700(0)`) and its texture coordinate is `sub_944A00`'s stage 1,
/// the half-texel UV of the scene (`sub_9457A0`), in both passes, whatever
/// the target's size; the copies (`rasterizer_copy_to_target` `M 0x90C150`,
/// `sub_945B20` over the full window) and the blurs (`sub_945140` →
/// `sub_9386D0`) take the corner itself. As this renderer's rows hold it:
/// [`ScreenCoord::half_texel_turned`].
pub fn bloom_vertex(role: Role, scene: [u32; 2]) -> ScreenVertex {
    let mut vertex = ScreenVertex::default();
    if matches!(role, Role::BloomThreshold | Role::BloomComposite) {
        vertex.coords[0] = ScreenCoord::half_texel_turned(scene[0], scene[1]);
    }
    vertex
}

/// The four blur passes' kernels (`rasterizer_blur_target` `M 0x938F30`,
/// mode 1, 4 taps) over a `size`d bloom target: taps at `(±0.5·s/w,
/// ±0.5·s/h)` with `s` 1 and × 1.25 a pass (`1 + box`, box 0.25), colour
/// weight 0.25 (the mean) and alpha weight 0.7 (`0.5 × 0.7` a tap: 1.4 ×
/// the mean alpha).
pub fn blur_kernels(size: [u32; 2]) -> [[[f32; 4]; 4]; 4] {
    let mut kernels = [[[0.0; 4]; 4]; 4];
    let mut scale = 1.0f32;
    for kernel in &mut kernels {
        let (dx, dy) = (0.5 * scale / size[0].max(1) as f32, 0.5 * scale / size[1].max(1) as f32);
        for (tap, (sx, sy)) in kernel.iter_mut().zip([(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]) {
            *tap = [sx * dx, sy * dy, 0.25, 0.7];
        }
        scale *= 1.25;
    }
    kernels
}

/// The gamma pass's `gamma_bright`: `(display_gamma + (gamma − 1),
/// display_brightness)` (`rasterizer_gamma_brightness_pass` `M 0x944AC0`);
/// a gamma below 0.1 is 1. A preview's display settings are (1, 0).
pub fn gamma_constants(gamma: f32, display_gamma: f32, display_brightness: f32) -> [f32; 2] {
    let gamma = if gamma < 0.1 { 1.0 } else { gamma };
    [display_gamma + (gamma - 1.0), display_brightness]
}

/// What the atmospheric pass reads of `render_fog` (3-h2-carryover §1.7):
/// each layer's colour, density and distance bounds, the sky fog's
/// premultiplied colour and alpha, and the far and near clip.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct H2AtmosphericFog {
    pub color: [f32; 3],
    pub density: f32,
    pub distance: [f32; 2],
    pub secondary_color: [f32; 3],
    pub secondary_density: f32,
    pub secondary_distance: [f32; 2],
    pub sky_color: [f32; 3],
    pub sky_alpha: f32,
    pub z_near: f32,
    pub z_far: f32,
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

impl H2AtmosphericFog {
    /// `c0` = (clamp01(colour·density), clamp01(density)), `c1` the same for
    /// the secondary layer, `c2` = clamp01(sky colour, alpha).
    pub fn constants(&self) -> [[f32; 4]; 3] {
        let layer = |color: [f32; 3], density: f32| {
            let c = color.map(|channel| clamp01(channel * density));
            [c[0], c[1], c[2], clamp01(density)]
        };
        let sky = self.sky_color.map(clamp01);
        [layer(self.color, self.density), layer(self.secondary_color, self.secondary_density), [sky[0], sky[1], sky[2], clamp01(self.sky_alpha)]]
    }

    /// The pass's coordinates for a `size`d viewport: TEXCOORD0 the screen
    /// UV, TEXCOORD1 and 2 `(z_far/(max−min), 0, −min/(max−min))` for each
    /// layer (denominators floored at 1e-4), TEXCOORD3 the half-texel UV.
    pub fn vertex(&self, size: [u32; 2]) -> ScreenVertex {
        let depth = |[min, max]: [f32; 2]| {
            let range = (max - min).max(1e-4);
            ScreenCoord::constant([self.z_far / range, 0.0, -min / range])
        };
        let mut vertex = ScreenVertex::default();
        vertex.coords[1] = depth(self.distance);
        vertex.coords[2] = depth(self.secondary_distance);
        vertex.coords[3] = ScreenCoord::half_texel(size[0], size[1]);
        vertex
    }
}

/// The depth-as-colour pass: each pixel's view depth over `z_far − z_near`
/// as three base-256 digits (`r = ⌊d·256⌋/256`, `g = frac(⌊d·65536⌋/256)`,
/// `b = frac(⌊d·16777216⌋/256)`), what every shader-system `.psh` writes as
/// its second output under `MRT` (3-h2-carryover §1.5); where nothing was
/// drawn, the clear value, white. Depth is the renderer's reversed infinite
/// projection with near plane `near`: view depth = `near / depth`.
pub fn z_target_stage(near: f32, z_far: f32, z_near: f32) -> ShaderStage {
    let literal = |value: f32| if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() };
    let source = format!(
        r#"
@group(0) @binding(0) var scene_depth: texture_2d<f32>;

@fragment
fn fs_h2_z_target(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let depth = textureLoad(scene_depth, vec2<i32>(frag.xy), 0).r;
    if (depth <= 0.0) {{
        return vec4<f32>(1.0);
    }}
    let d = ({near} / depth) / {range};
    let r = floor(d * 256.0) / 256.0;
    let g = fract(floor(d * 65536.0) / 256.0);
    let b = fract(floor(d * 16777216.0) / 256.0);
    return vec4<f32>(r, g, b, 1.0);
}}
"#,
        near = literal(near),
        range = literal((z_far - z_near).max(1e-4)),
    );
    ShaderStage { label: "halo 2 z as target", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_h2_z_target".to_owned() }
}

/// Every stage's entry, beside the object frame's shared ones.
pub mod entries {
    use super::EntryName;

    pub const DECAL_LAYER: EntryName = EntryName("h2 decal layer");
    pub const DECALS_PRELIGHT: EntryName = EntryName("h2 decals 0");
    pub const DECALS_ALPHA_BLEND: EntryName = EntryName("h2 decals 1");
    pub const DECALS_LATE: EntryName = EntryName("h2 decals 2-6");
    pub const SKY: EntryName = EntryName("h2 sky");
    pub const FOG_LAYER: EntryName = EntryName("h2 fog layer");
    pub const WATER: EntryName = EntryName("h2 water");
    pub const ATMOSPHERIC_FOG: EntryName = EntryName("h2 atmospheric fog");
    pub const SKY_FOG: EntryName = EntryName("h2 sky fog");
    pub const BLOOM_THRESHOLD: EntryName = EntryName("h2 bloom threshold");
    pub const BLOOM_COPY: [EntryName; 2] = [EntryName("h2 bloom copy 1"), EntryName("h2 bloom copy 2")];
    pub const BLOOM_BLUR: [EntryName; 4] = [EntryName("h2 bloom blur 0"), EntryName("h2 bloom blur 1"), EntryName("h2 bloom blur 2"), EntryName("h2 bloom blur 3")];
    pub const BLOOM_COMPOSITE: EntryName = EntryName("h2 bloom composite");
    pub const GAMMA: EntryName = EntryName("h2 gamma");
    /// Render layer 17, `selfibloomination` (template layer `bloom`): the
    /// passes that write the frame's alpha the bloom blooms (`F`).
    pub const SELFIBLOOMINATION: EntryName = EntryName("h2 selfibloomination");

    /// A hologram group's layers (H2-HOLO): `render_hologram_group` (MCC
    /// tool `0x8E0040`, the `hologram group #%d` node's draw) draws render
    /// layers 1, 3, 8, 7, 2, 16, 15 and 21 of its objects alone, each
    /// world entry's pass under its group twin, in that order.
    pub const HOLOGRAM_GROUP: [(EntryName, EntryName); 7] = [
        (EntryName("h2 texaccum"), EntryName("h2 hologram group texaccum")),
        (EntryName("h2 object lightmap"), EntryName("h2 hologram group lightmap")),
        (EntryName("h2 environment"), EntryName("h2 hologram group environment")),
        (EntryName("h2 self-illumination"), EntryName("h2 hologram group self-illumination")),
        (EntryName("h2 overlay"), EntryName("h2 hologram group overlay")),
        (EntryName("h2 transparent"), EntryName("h2 hologram group transparent")),
        (EntryName("h2 hologram"), EntryName("h2 hologram group hologram")),
    ];

    /// The entry an object in a hologram group draws `entry`'s pass under:
    /// its group twin; render layer 17 (`selfibloomination`) as the world's,
    /// which `render_scene` draws for every group after the transparents;
    /// `None` for a layer the group does not draw (light albedo, `sh prt`).
    pub fn hologram_group_entry(entry: EntryName) -> Option<EntryName> {
        if entry == SELFIBLOOMINATION {
            return Some(entry);
        }
        HOLOGRAM_GROUP.iter().find(|(world, _)| *world == entry).map(|(_, group)| *group)
    }
}

/// What the level frame draws beyond its fixed passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2LevelOptions {
    /// The world stages draw ([`h2_world_visible`]).
    pub world: bool,
    pub sky: bool,
    /// `render_fog`'s atmospheric pass runs (fog mode 1, 4, 5 or planar
    /// separate).
    pub atmospheric_fog: bool,
    /// The sky fog pass runs (mode 2 or 3, sky fog alpha above 0).
    pub sky_fog: bool,
    pub bloom: bool,
    /// The sky's instance (`structure_get_sky`'s choice, LV-2): the sky
    /// stage draws it alone, whatever the frame's cull kept (the sky model
    /// is placed per draw around the camera, so its own bounds mean
    /// nothing to the cull). `None` draws the frame's `SKY` instances.
    pub sky_instance: Option<u32>,
    /// Effect scenery's particles draw (W11): a frame copy for frame
    /// distortion (W3) and the particle stage right after `h2 transparent`
    /// (`[inferred]`: with the transparents, steps 20–22; their order inside
    /// them is not traced).
    pub particles: bool,
    /// Some object is in a hologram group (H2-HOLO): the frame copy and
    /// [`entries::HOLOGRAM_GROUP`]'s stages draw before `h2 transparent`.
    pub holograms: bool,
}

impl Default for H2LevelOptions {
    fn default() -> Self {
        Self { world: true, sky: true, atmospheric_fog: false, sky_fog: false, bloom: true, sky_instance: None, particles: false, holograms: false }
    }
}

/// The colour Halo 2 clears a view's picture to, from `render_fog`'s clear
/// colour `rgb` (`render_player_window` M `0x69EAD0`: the fog's result at +4,
/// or the sky's clear colour when `structure_get_sky` reports one). The one
/// clear of the picture is the window begin's (`sub_910670` M `0x910670`,
/// `sub_90B630(0x61, ..)` at `0x9107E0`: colour, depth 1, stencil 0), with
/// the colour packed by `sub_4B7E50` (M `0x4B7E50`: `(int)(c * 255.0)` per
/// channel, truncated, alpha byte 0) and cleared by `ClearRenderTargetView`
/// as `(r, g, b, 0) / 255`. `rasterizer_scene_begin` (M `0x90E280`) clears
/// only in scene mode 2, which the level frame never is
/// (`rasterizer_render_scene` M `0x90E110` passes 0); the render layers'
/// clears (`render_layer_begin` table M `0xCC8F34`) go to other targets.
pub fn h2_clear_color(rgb: [f32; 3]) -> [f64; 4] {
    let [r, g, b] = rgb.map(|channel| f64::from((f64::from(channel.clamp(0.0, 1.0)) * 255.0) as u8) / 255.0);
    [r, g, b, 0.0]
}

/// The level frame's stage table (see the module doc) for a `scene`-sized
/// frame from `view`, `screen` being the screen quad's instance, cleared to
/// `clear` (`render_fog`'s clear colour, through [`h2_clear_color`]).
/// `z_target` is the depth-as-colour stage's registered shader.
pub fn h2_level_frame(view: &View, screen: u32, clear: [f32; 3], options: H2LevelOptions, z_target: ShaderStage) -> FrameDesc {
    let depth = Some(TargetRef::Depth);
    let on_picture = TargetSet { color: vec![TargetRef::Ldr], depth, inputs: Vec::new() };
    let world = |name: &'static str, entry: EntryName, color: TargetRef, pass: PassFilter, order: DrawOrder| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth, inputs: Vec::new() },
        select: Select { tags: WORLD, pass },
        entry,
        order,
        ..StageDesc::default()
    };
    let screen_view = Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(screen, 1.0)], objects: Vec::new() }), viewport: None });
    let screen_pass = |entry: EntryName, color: TargetRef, with_depth: bool| StageDesc {
        name: entry.0,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: if with_depth { depth } else { None }, inputs: Vec::new() },
        select: Select { tags: H2_SCREEN, pass: PassFilter::All },
        entry,
        order: DrawOrder::StateSorted,
        view: Some(screen_view.clone()),
        ..StageDesc::default()
    };
    let mut stages = vec![StageDesc {
        name: "clear",
        kind: StageKind::Clear,
        targets: on_picture,
        // The window begin's clear (`sub_910670` at `0x9107E0`), alpha 0:
        // the water's blend (inverse dst alpha / dst alpha) keeps the frame
        // only where earlier passes wrote alpha.
        clear: Some(ClearValues { color: Some(h2_clear_color(clear)), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        ..StageDesc::default()
    }];
    let shared = |name: &'static str| super::object_frame::layer_entry(layer_named(name), None).expect("an object frame layer");
    if options.world {
        let opaque = |name: &'static str, entry: EntryName| world(name, entry, TargetRef::Ldr, PassFilter::Opaque, DrawOrder::BackToFront);
        stages.push(StageDesc {
            clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
            ..world("h2 texaccum", shared("texaccum"), TEXACCUM_TARGET, PassFilter::Opaque, DrawOrder::BackToFront)
        });
        stages.push(world("h2 light albedo", shared("light albedo"), TEXACCUM_TARGET, PassFilter::Opaque, DrawOrder::BackToFront));
        stages.push(opaque("h2 lightmap", shared("lightmap")));
        stages.push(opaque("h2 object lightmap", shared("object lightmap")));
        stages.push(opaque("h2 prt", shared("prt")));
        stages.push(opaque("h2 environment", shared("environment")));
        stages.push(opaque("h2 decal layer", entries::DECAL_LAYER));
        stages.push(StageDesc { select: Select { tags: DrawableTags::DECAL, pass: PassFilter::All }, ..opaque("h2 decals 0", entries::DECALS_PRELIGHT) });
        stages.push(opaque("h2 self-illumination", shared("self-illumination")));
        stages.push(StageDesc { select: Select { tags: DrawableTags::DECAL, pass: PassFilter::All }, ..opaque("h2 decals 1", entries::DECALS_ALPHA_BLEND) });
        stages.push(opaque("h2 overlay", shared("overlay")));
        stages.push(StageDesc { select: Select { tags: DrawableTags::DECAL, pass: PassFilter::All }, ..opaque("h2 decals 2-6", entries::DECALS_LATE) });
    }
    if options.sky {
        let own = options.sky_instance.map(|sky| {
            Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(sky, 1.0)], objects: Vec::new() }), viewport: None })
        });
        stages.push(StageDesc {
            select: Select { tags: DrawableTags::SKY, pass: PassFilter::All },
            view: own,
            ..world("h2 sky", entries::SKY, TargetRef::Ldr, PassFilter::All, DrawOrder::StateSorted)
        });
    }
    if options.world {
        stages.push(world("h2 fog layer", entries::FOG_LAYER, TargetRef::Ldr, PassFilter::All, DrawOrder::BackToFront));
    }
    stages.push(StageDesc {
        name: "z as target",
        kind: StageKind::FullScreen(z_target.id()),
        targets: TargetSet { color: vec![Z_TARGET], depth: None, inputs: vec![TargetRef::Depth] },
        ..StageDesc::default()
    });
    if options.atmospheric_fog {
        stages.push(screen_pass(entries::ATMOSPHERIC_FOG, TargetRef::Ldr, true));
    }
    if options.sky_fog {
        stages.push(screen_pass(entries::SKY_FOG, TargetRef::Ldr, true));
    }
    stages.push(StageDesc { name: "frame copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: FRAME_COPY_TARGET.index() }, ..StageDesc::default() });
    if options.world {
        stages.push(StageDesc {
            select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
            ..world("h2 water", entries::WATER, TargetRef::Ldr, PassFilter::All, DrawOrder::BackToFront)
        });
        if options.holograms {
            stages.extend(hologram_group_stages(&world));
        }
        if options.particles {
            // H2-FX-AUDIT: the particles are nodes of the one transparent
            // list (`sub_815E80` → `sub_B2DBA0`, type 3, sorted with the rest
            // by `sub_8E0190`), so they draw in the transparent stage (their
            // materials answer its entry, `halo2_compose`). They read the
            // frame copy for frame distortion (W3; the game copies before
            // each such system, `sub_915630`: one copy before the list is the
            // deviation).
            stages.push(crate::app::model_preview::next::effects::distortion::frame_copy_stage(TargetRef::Ldr, FRAME_COPY_TARGET));
            stages.push(StageDesc {
                select: Select { tags: WORLD.union(DrawableTags::PARTICLES), pass: PassFilter::Transparent },
                ..world("h2 transparent", shared("transparent"), TargetRef::Ldr, PassFilter::Transparent, DrawOrder::BackToFront)
            });
        } else {
            stages.push(world("h2 transparent", shared("transparent"), TargetRef::Ldr, PassFilter::Transparent, DrawOrder::BackToFront));
        }
    }
    let resolve = || StageDesc { name: "resolve", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: RESOLVED_TARGET.index() }, ..StageDesc::default() };
    if options.bloom {
        stages.push(resolve());
        stages.push(screen_pass(entries::BLOOM_THRESHOLD, BLOOM_DOWNSAMPLED, false));
        stages.push(screen_pass(entries::BLOOM_COPY[0], BLOOM_DOWNSAMPLED2, false));
        stages.push(screen_pass(entries::BLOOM_COPY[1], BLOOM_PRIMARY, false));
        for (pass, entry) in entries::BLOOM_BLUR.into_iter().enumerate() {
            stages.push(screen_pass(entry, if pass % 2 == 0 { BLOOM_SECONDARY } else { BLOOM_PRIMARY }, false));
        }
        stages.push(screen_pass(entries::BLOOM_COMPOSITE, TargetRef::Ldr, false));
    }
    stages.push(resolve());
    stages.push(screen_pass(entries::GAMMA, TargetRef::Ldr, false));
    FrameDesc { targets: h2_level_targets(view.size), stages, shaders: vec![z_target] }
}

/// The hologram groups' stages (H2-HOLO), given the frame's world stage
/// maker. `render_hologram_group` (MCC tool `0x8E0040`) first copies the
/// frame (`sub_B0A820`: the `GLOBAL active camo` texture its layer-21 pass
/// reads, the background behind the object), then draws its objects' render
/// layers 1, 3, 8, 7, 2, 16, 15 and 21 (`sub_8D9B20`). An object in a group
/// draws in no other layer, so its own shaders draw here, over the copy that
/// holds what is behind it, and its hologram shader's pass blends that
/// copy back over them. `[deviation]`: the game sorts each group among the
/// transparents by its distance (a node of type 3 in the transparent list,
/// `sub_8E0AE0`); every group draws here before them, together; and the
/// planar fog layer (16) is not drawn in the group.
fn hologram_group_stages(world: &dyn Fn(&'static str, EntryName, TargetRef, PassFilter, DrawOrder) -> StageDesc) -> Vec<StageDesc> {
    let mut stages = vec![StageDesc { name: "hologram frame copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: FRAME_COPY_TARGET.index() }, ..StageDesc::default() }];
    for (world_entry, entry) in entries::HOLOGRAM_GROUP {
        let (target, filter) = match world_entry.0 {
            "h2 texaccum" => (TEXACCUM_TARGET, PassFilter::Opaque),
            "h2 transparent" => (TargetRef::Ldr, PassFilter::Transparent),
            _ => (TargetRef::Ldr, PassFilter::Opaque),
        };
        stages.push(world(entry.0, entry, target, filter, DrawOrder::BackToFront));
    }
    stages
}

/// The object frame's layer called `name` (its entry minus `h2 `).
fn layer_named(name: &str) -> blam_sim::render::render_layers_dx9::Dx9Layer {
    use blam_sim::render::render_layers_dx9::Dx9Layer;
    match name {
        "texaccum" => Dx9Layer::Texaccum,
        "light albedo" => Dx9Layer::LightAlbedo,
        "lightmap" => Dx9Layer::Lightmap,
        "object lightmap" => Dx9Layer::ObjectLightmap,
        "prt" => Dx9Layer::Prt,
        "environment" => Dx9Layer::Environment,
        "self-illumination" => Dx9Layer::SelfIllumination,
        "overlay" => Dx9Layer::Overlay,
        "hologram" => Dx9Layer::Hologram,
        _ => Dx9Layer::Transparent,
    }
}

/// The full-screen passes' materials, in [`H2LevelScreens::entries`] order:
/// what the screen quad's parts draw.
pub struct H2LevelScreens {
    pub materials: Vec<Arc<H2ScreenMaterial>>,
    /// Roles the kit did not supply, with why: their stages draw nothing.
    pub missing: Vec<String>,
}

/// Premultiplied over with the blend factor (`SRCBLEND = BLENDFACTOR`,
/// `DESTBLEND = INVSRCALPHA`, factor `0x00FFFFFF`): the fog passes' blend.
pub fn fog_blend() -> (BlendKey, [f64; 4]) {
    let component = |src| wgpu::BlendComponent { src_factor: src, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    let blend = wgpu::BlendState { color: component(wgpu::BlendFactor::Constant), alpha: component(wgpu::BlendFactor::Constant) };
    (BlendKey::new(Some(blend)), [1.0, 1.0, 1.0, 0.0])
}

/// The composite's `dst + src·(1 − dst)` (`SRCBLEND = INVDESTCOLOR`,
/// `DESTBLEND = ONE`).
fn screen_blend() -> BlendKey {
    let component = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusDst, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component }))
}

impl H2LevelScreens {
    /// Each pass's entry and role, in stage order.
    pub fn entries() -> Vec<(EntryName, Role)> {
        let mut list = vec![
            (entries::ATMOSPHERIC_FOG, Role::FogAtmospheric),
            (entries::SKY_FOG, Role::FogSky),
            (entries::BLOOM_THRESHOLD, Role::BloomThreshold),
            (entries::BLOOM_COPY[0], Role::ScreenCopy),
            (entries::BLOOM_COPY[1], Role::ScreenCopy),
        ];
        list.extend(entries::BLOOM_BLUR.map(|entry| (entry, Role::BloomBlur4)));
        list.extend([(entries::BLOOM_COMPOSITE, Role::BloomComposite), (entries::GAMMA, Role::ScreenGamma)]);
        list
    }

    /// Every pass from `library` (a role the kit lacks is noted and its
    /// stage draws nothing).
    pub fn new(library: &Library) -> Self {
        let (mut materials, mut missing) = (Vec::new(), Vec::new());
        let point = SamplerState::point_clamp();
        let frame = |target: TargetRef, sampler: SamplerState| MaterialTexture::frame(target, sampler);
        for (entry, role) in Self::entries() {
            let built = screen_stage(library, role).and_then(|stage| {
                let (state, constant, textures) = match role {
                    Role::FogAtmospheric => {
                        let (blend, constant) = fog_blend();
                        // Stage 0 = target 3, point; stage 2 = the gradient.
                        let textures = stage.texture_slots.iter().map(|slot| if *slot == 0 { frame(Z_TARGET, point) } else { gradient_texture() }).collect();
                        (screen_state(blend, wgpu::CompareFunction::Always), Some(constant), textures)
                    }
                    Role::FogSky => {
                        let (blend, constant) = fog_blend();
                        // `LESSEQUAL` at the far plane: where nothing drew.
                        (screen_state(blend, wgpu::CompareFunction::GreaterEqual), Some(constant), Vec::new())
                    }
                    _ => {
                        let source = match entry {
                            entries::BLOOM_THRESHOLD | entries::GAMMA => RESOLVED_TARGET,
                            e if e == entries::BLOOM_COPY[0] => BLOOM_DOWNSAMPLED,
                            e if e == entries::BLOOM_COPY[1] => BLOOM_DOWNSAMPLED2,
                            e if e == entries::BLOOM_BLUR[1] || e == entries::BLOOM_BLUR[3] => BLOOM_SECONDARY,
                            _ => BLOOM_PRIMARY,
                        };
                        let sampler = if role == Role::ScreenGamma { point } else { LINEAR_CLAMP };
                        let blend = if role == Role::BloomComposite { screen_blend() } else { BlendKey::NONE };
                        (screen_state(blend, wgpu::CompareFunction::Always), None, stage.texture_slots.iter().map(|_| frame(source, sampler)).collect())
                    }
                };
                H2ScreenMaterial::new(stage, entry, state, textures, constant)
            });
            match built {
                Ok(material) => materials.push(Arc::new(material)),
                Err(why) => missing.push(why),
            }
        }
        Self { materials, missing }
    }

    /// Every pass's values for a `scene`-sized frame (see the module doc's
    /// sources): the fog's, the bloom's, the gamma's.
    pub fn update(&self, scene: [u32; 2], fog: &H2AtmosphericFog, bloom: H2Bloom, gamma: [f32; 2]) -> Result<(), String> {
        let primary = bloom_size(scene, 120);
        let kernels = blur_kernels(primary);
        let screen = ScreenVertex::default();
        for material in &self.materials {
            match material.role() {
                Role::FogAtmospheric => {
                    let [c0, c1, c2] = fog.constants();
                    material.set(
                        &[("fog_atmospheric_color", &c0), ("fog_atmospheric_secondary_color", &c1), ("fog_sky_color", &c2)],
                        &fog.vertex(scene),
                    )?;
                }
                Role::FogSky => {
                    let c0 = [fog.sky_color[0], fog.sky_color[1], fog.sky_color[2], fog.sky_alpha];
                    material.set(&[("fog_sky_color", &c0)], &screen)?;
                }
                Role::BloomThreshold => {
                    let (constants, offset) = bloom.threshold_constants(scene);
                    material.set(&[("constants", &constants), ("tex_size", &offset)], &bloom_vertex(Role::BloomThreshold, scene))?;
                }
                Role::BloomBlur4 => {
                    let pass = material.blur_pass().unwrap_or(0);
                    let kernel = kernels[pass].as_flattened().to_vec();
                    material.set(&[("filter_kernel", &kernel)], &screen)?;
                }
                Role::BloomComposite => {
                    let (brightness, flag) = bloom.composite_constants();
                    material.set(&[("brightness", &brightness), ("bloom_alpha_flag", &[flag])], &bloom_vertex(Role::BloomComposite, scene))?;
                }
                Role::ScreenGamma => material.set(&[("gamma_bright", &gamma)], &screen)?,
                _ => material.set(&[], &screen)?,
            }
        }
        Ok(())
    }
}

impl H2ScreenMaterial {
    /// Which blur pass this material is, by its entry.
    fn blur_pass(&self) -> Option<usize> {
        use blam_render::render_methods::render_method_submit::MaterialPasses;
        use blam_render::render_methods::render_method_submit::VertexKind;
        entries::BLOOM_BLUR.iter().position(|entry| self.pass(*entry, VertexKind::World).is_some())
    }
}


/// The transparent stage's entry (the object frame's `transparent` layer),
/// which the level's particles answer (H2-FX-AUDIT).
pub fn transparent_entry() -> EntryName {
    super::object_frame::layer_entry(layer_named("transparent"), None).expect("an object frame layer")
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;

    fn frame(options: H2LevelOptions) -> FrameDesc {
        let view = FlyingCamera::default().view([1280, 720]);
        h2_level_frame(&view, 7, [0.1, 0.2, 0.3], options, z_target_stage(0.01, 1024.0, 0.01))
    }

    /// `render_scene`'s order: texaccum before the lightmap, decal layer 0
    /// before self-illumination, the sky after the overlay, the depth digits
    /// before the fog that reads them, transparents after water, then the
    /// bloom and gamma last; every screen pass draws only the quad.
    #[test]
    fn the_stages_follow_render_scene() {
        let desc = frame(H2LevelOptions { atmospheric_fog: true, sky_fog: true, ..H2LevelOptions::default() });
        let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name).unwrap_or_else(|| panic!("no stage {name}"));
        assert!(at("h2 texaccum") < at("h2 lightmap") && at("h2 lightmap") < at("h2 object lightmap"));
        assert!(at("h2 decals 0") < at("h2 self-illumination") && at("h2 self-illumination") < at("h2 decals 1"));
        assert!(at("h2 overlay") < at("h2 sky") && at("h2 sky") < at("z as target"));
        assert!(at("z as target") < at("h2 atmospheric fog") && at("h2 atmospheric fog") < at("h2 sky fog"));
        assert!(at("h2 water") < at("h2 transparent") && at("h2 transparent") < at("h2 bloom threshold"));
        assert_eq!(desc.stages.last().unwrap().name, "h2 gamma");
        for stage in desc.stages.iter().filter(|stage| stage.select.tags == H2_SCREEN) {
            let visible = stage.view.as_ref().and_then(|own| own.visible.as_ref()).expect("a screen pass names its quad");
            assert_eq!(visible.instances, [(7, 1.0)]);
        }
        let z = &desc.stages[at("z as target")];
        assert_eq!((z.targets.color.as_slice(), z.targets.inputs.as_slice()), (&[Z_TARGET][..], &[TargetRef::Depth][..]));
        assert_eq!(desc.shaders.len(), 1);
        // The blur ping-pongs and ends in the primary target, which the
        // composite reads.
        let blur: Vec<TargetRef> = entries::BLOOM_BLUR.iter().map(|entry| desc.stages[at(entry.0)].targets.color[0]).collect();
        assert_eq!(blur, [BLOOM_SECONDARY, BLOOM_PRIMARY, BLOOM_SECONDARY, BLOOM_PRIMARY]);
    }

    /// The picture is cleared once, by the first stage, to `render_fog`'s
    /// colour in truncated bytes with alpha 0 (`sub_910670` at `0x9107E0`);
    /// no later stage clears its colour. The colour is the frame's input
    /// (another input clears to another colour), and truncation is the
    /// game's: 0.1, 0.2, 0.3 clear to 25, 51, 76 where rounding gives 26, 51,
    /// 77, and 0.999 to 254 where rounding gives 255.
    #[test]
    fn the_picture_clears_once_to_the_fog_colour_in_bytes_with_alpha_0() {
        let desc = frame(H2LevelOptions { atmospheric_fog: true, sky_fog: true, sky_instance: Some(3), ..H2LevelOptions::default() });
        let clears: Vec<(usize, ClearValues)> = desc
            .stages
            .iter()
            .enumerate()
            .filter(|(_, stage)| stage.targets.color.contains(&TargetRef::Ldr))
            .filter_map(|(at, stage)| stage.clear.filter(|clear| clear.color.is_some()).map(|clear| (at, clear)))
            .collect();
        assert_eq!(clears.len(), 1, "{clears:?}");
        let (at, clear) = clears[0];
        assert!(at == 0 && matches!(desc.stages[at].kind, StageKind::Clear), "{at}");
        assert_eq!(clear, ClearValues { color: Some([25.0 / 255.0, 51.0 / 255.0, 76.0 / 255.0, 0.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) });
        let view = FlyingCamera::default().view([1280, 720]);
        let other = h2_level_frame(&view, 7, [0.6, 0.0, 1.0], H2LevelOptions::default(), z_target_stage(0.01, 1024.0, 0.01));
        assert_eq!(other.stages[0].clear.and_then(|clear| clear.color), Some([153.0 / 255.0, 0.0, 1.0, 0.0]));
        assert_eq!(h2_clear_color([0.999; 3]), [254.0 / 255.0, 254.0 / 255.0, 254.0 / 255.0, 0.0]);
    }

    /// With the sky's instance named, the sky stage draws it alone from the
    /// frame's view; without, it draws the frame's culled set (the control).
    /// H2-FX-AUDIT: effect scenery's particles draw in the one transparent
    /// stage, sorted with the level's transparents, reading a copy of the
    /// frame made just before it; no stage of their own. The control: off by
    /// default, the stage selects no particles and there is no copy.
    #[test]
    fn the_particles_sort_with_the_transparents() {
        let desc = frame(H2LevelOptions { particles: true, ..H2LevelOptions::default() });
        let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
        let transparent = at("h2 transparent").expect("transparent stage");
        assert_eq!(at("fx frame copy"), Some(transparent - 1));
        assert!(at("particles").is_none(), "no stage of their own");
        assert!(desc.stages[transparent].select.tags.intersects(DrawableTags::PARTICLES));
        let plain = frame(H2LevelOptions::default());
        assert!(!plain.stages.iter().any(|stage| stage.name == "particles" || stage.name == "fx frame copy"));
        let plain_transparent = plain.stages.iter().find(|stage| stage.name == "h2 transparent").expect("transparent stage");
        assert!(!plain_transparent.select.tags.intersects(DrawableTags::PARTICLES), "control: no particles selected");
    }

    /// H2-HOLO: a hologram group copies the frame, then draws its layers in
    /// `render_hologram_group`'s order (texaccum into its target, the
    /// hologram layer last), all before the transparents; the control: with
    /// no hologram object, no group stage and no extra copy.
    #[test]
    fn hologram_groups_copy_the_frame_then_draw_their_layers() {
        let desc = frame(H2LevelOptions { holograms: true, ..H2LevelOptions::default() });
        let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
        let copy = at("hologram frame copy").expect("the group's frame copy");
        let order: Vec<usize> = entries::HOLOGRAM_GROUP.iter().map(|(_, entry)| at(entry.0).unwrap_or_else(|| panic!("no stage {}", entry.0))).collect();
        assert_eq!(order, (copy + 1..copy + 1 + entries::HOLOGRAM_GROUP.len()).collect::<Vec<_>>(), "in the group's order, right after its copy");
        assert!(at("h2 water").unwrap() < copy && *order.last().unwrap() < at("h2 transparent").unwrap());
        let texaccum = &desc.stages[order[0]];
        assert_eq!(texaccum.targets.color, vec![TEXACCUM_TARGET]);
        assert!(matches!(desc.stages[copy].kind, StageKind::Copy { to, .. } if to == FRAME_COPY_TARGET.index()));
        // Each world layer's pass draws under its twin; light albedo and
        // PRT are not group layers; layer 17 stays the world's.
        assert_eq!(entries::hologram_group_entry(EntryName("h2 object lightmap")), Some(EntryName("h2 hologram group lightmap")));
        assert_eq!(entries::hologram_group_entry(EntryName("h2 prt")), None);
        assert_eq!(entries::hologram_group_entry(EntryName("h2 light albedo")), None);
        assert_eq!(entries::hologram_group_entry(entries::SELFIBLOOMINATION), Some(entries::SELFIBLOOMINATION));
        let plain = frame(H2LevelOptions::default());
        assert!(!plain.stages.iter().any(|stage| stage.name == "hologram frame copy" || stage.name.starts_with("h2 hologram group")));
    }

    #[test]
    fn the_sky_stage_draws_the_chosen_sky() {
        let desc = frame(H2LevelOptions { sky_instance: Some(42), ..H2LevelOptions::default() });
        let sky = desc.stages.iter().find(|stage| stage.name == "h2 sky").expect("a sky stage");
        let own = sky.view.as_ref().and_then(|own| own.visible.as_ref()).expect("the sky's own set");
        assert_eq!(own.instances, [(42, 1.0)]);
        let plain = frame(H2LevelOptions::default());
        assert!(plain.stages.iter().find(|stage| stage.name == "h2 sky").is_some_and(|stage| stage.view.is_none()));
    }

    /// Outside every cluster the world stages go (the control: inside, or
    /// with the toggle, they draw); the clear, sky and post passes stay.
    #[test]
    fn outside_every_cluster_the_world_draws_nothing() {
        assert!(!h2_world_visible(None, false));
        assert!(h2_world_visible(Some(3), false) && h2_world_visible(None, true));
        let outside = frame(H2LevelOptions { world: h2_world_visible(None, false), ..H2LevelOptions::default() });
        assert!(outside.stages.iter().all(|stage| stage.select.tags != WORLD), "no world stage outside");
        assert!(outside.stages.iter().any(|stage| stage.name == "h2 sky"));
        let inside = frame(H2LevelOptions::default());
        assert!(inside.stages.iter().any(|stage| stage.select.tags == WORLD));
    }

    /// The bloom targets keep the back buffer's aspect at 480, 240 and 120
    /// lines; the threshold's tap offset is a quarter of the downsample in
    /// scene texels; the blur's taps widen by 1.25 a pass.
    #[test]
    fn bloom_constants_follow_rasterizer_bloom_postprocess() {
        assert_eq!(bloom_size([1280, 720], 480), [853, 480]);
        assert_eq!(bloom_size([1280, 720], 120), [213, 120]);
        let bloom = H2Bloom::default();
        let (constants, offset) = bloom.threshold_constants([1280, 720]);
        assert_eq!(constants, [0.0, 0.0, 0.125, 0.9]);
        assert_eq!(offset, [6.0 * 0.25 / 1280.0, 6.0 * 0.25 / 720.0], "⌊1280/213⌋ = 6, ⌊720/120⌋ = 6");
        let kernels = blur_kernels([213, 120]);
        assert_eq!(kernels[0][3], [0.5 / 213.0, 0.5 / 120.0, 0.25, 0.7]);
        assert!((kernels[1][3][0] / kernels[0][3][0] - 1.25).abs() < 1e-6);
        assert_eq!(bloom.composite_constants(), ([0.375, 0.375, 0.375, 1.0], 0.0));
        let lit = H2Bloom { selfibloomination: true, ..bloom };
        assert_eq!(lit.composite_constants().1, 1.0);
        // An override halfway between.
        let half = H2Bloom::overridden(0.5, 0.3, 0.2);
        assert!((half.threshold - 0.6).abs() < 1e-6 && (half.brightness - 0.2875).abs() < 1e-6);
        assert_eq!(H2Bloom::overridden(0.0, 0.3, 0.2), H2Bloom::default(), "no amount, no override");
    }

    /// S4-H2: the threshold and the composite read the scene's half-texel
    /// UV (half a scene pixel right and toward the picture's bottom, which
    /// is −v in these rows), even into the 480-line target; the copies and
    /// the blurs read the corner. The control: a blur's coordinate is the
    /// screen UV.
    #[test]
    fn bloom_passes_take_the_games_texture_coordinates() {
        let scene = [1000, 760];
        for role in [Role::BloomThreshold, Role::BloomComposite] {
            let at = bloom_vertex(role, scene).coords[0].at([0.0, 0.0]);
            assert!((at[0] - 0.5 / 1000.0).abs() < 1e-9 && (at[1] + 0.5 / 760.0).abs() < 1e-9, "{role:?}: {at:?}");
        }
        for role in [Role::ScreenCopy, Role::BloomBlur4] {
            assert_eq!(bloom_vertex(role, scene).coords[0], ScreenCoord::screen(), "{role:?}");
        }
    }

    /// Gamma at the preview's settings is the identity exponent; a gamma
    /// under 0.1 reads 1.
    #[test]
    fn gamma_constants_follow_the_brightness_pass() {
        assert_eq!(gamma_constants(1.0, 1.0, 0.0), [1.0, 0.0]);
        assert_eq!(gamma_constants(0.05, 0.833, 0.1), [0.833, 0.1]);
        assert_eq!(gamma_constants(1.5, 1.0, 0.0), [1.5, 0.0]);
    }

    /// The atmospheric pass's constants clamp the premultiplied colours, and
    /// its depth coordinate maps the layer's bounds to 0..1 of `z_far`.
    #[test]
    fn atmospheric_fog_reads_render_fog() {
        let fog = H2AtmosphericFog {
            color: [0.5, 2.0, 1.0],
            density: 0.8,
            distance: [10.0, 110.0],
            secondary_distance: [5.0, 5.0],
            sky_color: [0.2, 0.3, 1.5],
            sky_alpha: 0.4,
            z_far: 1000.0,
            ..H2AtmosphericFog::default()
        };
        let [c0, _, c2] = fog.constants();
        assert_eq!(c0, [0.4, 1.0, 0.8, 0.8]);
        assert_eq!(c2, [0.2, 0.3, 1.0, 0.4]);
        let vertex = fog.vertex([1280, 720]);
        let depth = vertex.coords[1].at([0.3, 0.7]);
        assert_eq!(depth, [10.0, 0.0, -0.1]);
        // At 60 units (d·z_far = 60) the factor is halfway.
        assert!(((60.0 / 1000.0) * depth[0] + depth[2] - 0.5).abs() < 1e-6);
        assert_eq!(vertex.coords[2].k[0], 1000.0 / 1e-4, "an empty range floors at 1e-4");
    }

    /// The depth digits decode back to the depth, and nothing drawn is
    /// white.
    #[test]
    fn the_depth_digits_decode() {
        let digits = |d: f64| {
            let r = (d * 256.0).floor() / 256.0;
            let g = ((d * 65536.0).floor() / 256.0).fract();
            let b = ((d * 16_777_216.0).floor() / 256.0).fract();
            r + g / 256.0 + b / 65536.0
        };
        for d in [0.0123, 0.5, 0.987_654] {
            assert!((digits(d) - d).abs() < 1.0 / 16_777_216.0, "{d}");
        }
        let StageSource::Wgsl(text) = z_target_stage(0.01, 1024.0, 0.01).source else { panic!("WGSL") };
        assert!(text.contains("return vec4<f32>(1.0);") && text.contains("16777216.0"));
        let module = naga::front::wgsl::parse_str(&text).unwrap();
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap();
    }

    /// On the GPU, with the kit's own gamma blob: at the preview's settings
    /// the pass gives back the picture it read (within a step: `exp2(log2)`);
    /// the control, a gamma of 2, darkens a mid grey to about its square, so
    /// the pass draws and its constant reaches it.
    #[test]
    fn the_kit_gamma_pass_keeps_the_picture_at_rest() {
        use super::super::screen::{screen_instance, screen_quad};
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::run_frame;
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("the_kit_gamma_pass_keeps_the_picture_at_rest: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let Some(gpu) = device::gpu_for("the_kit_gamma_pass_keeps_the_picture_at_rest") else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let screens = H2LevelScreens::new(&library);
        let gamma = screens.materials.iter().find(|material| material.role() == Role::ScreenGamma).expect("the kit's gamma pass").clone();
        let size = [64, 48];
        let scene = Scene {
            meshes: vec![MeshEntry { desc: screen_quad(&[MaterialId(0)]) }],
            instances: vec![screen_instance(MeshId(0))],
            materials: vec![MaterialEntry { passes: gamma.clone() }],
            ..Scene::default()
        };
        let view = FlyingCamera::default().view(size);
        let options = H2LevelOptions { world: false, sky: false, atmospheric_fog: false, sky_fog: false, bloom: false, sky_instance: None, particles: false, holograms: false };
        let grey = 0.5f32;
        let desc = h2_level_frame(&view, 0, [grey; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let targets = SceneTargets::new(gpu, size);
        let mut draw = |constants: [f32; 2]| {
            gamma.set(&[("gamma_bright", &constants)], &ScreenVertex::default()).unwrap();
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &scene, &VisibleSet::default(), &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some(shot);
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let rest = draw(gamma_constants(1.0, 1.0, 0.0));
        eprintln!("NOTE gamma: {} draws, errors {:?}", rest.stats.draws, rest.stats.errors);
        assert!(rest.stats.draws >= 1 && rest.stats.errors.is_empty(), "{:?}", rest.stats.errors);
        // `sub_4B7E50` truncates: 0.5 clears to 127.
        let clear = (h2_clear_color([grey; 3])[0] * 255.0).round() as u8;
        assert_eq!(clear, 127);
        assert!(rest.ldr.as_chunks::<4>().0.iter().all(|pixel| pixel[..3].iter().all(|channel| channel.abs_diff(clear) <= 1)), "{:?}", &rest.ldr[..4]);
        let control = draw(gamma_constants(2.0, 1.0, 0.0));
        let dark = control.ldr[0];
        assert!(dark.abs_diff(64) <= 2, "a gamma of 2 squares 0.5: {dark}");
    }
}
