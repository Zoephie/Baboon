//! Halo 3's (and ODST's) object frame with the GL preview's features beyond
//! the plain look (SW-H3): B-5's [`halo3_object_frame`] stages with, in
//! `Gen3State::draw`'s order,
//!
//! 1. **albedo decals** (`albedo_decals`, `render_albedo_decals`): each
//!    pre-lighting decal's `default` entry over the albedo target after the
//!    albedo pass, under its own blend, the normal target masked, depth
//!    tested not written, pulled toward the eye
//!    ([`super::materials::decal_pass_state`]). A post-lighting decal draws its lit
//!    pass with the others (`static_lighting`'s partition): opaque among the
//!    opaque parts, blended among the transparents with the decal bias.
//! 2. **self shadow** (`H3Game::self_shadow` and `after_opaque`, SW-H3b,
//!    [`super::self_shadow`]): the posed object into a 512² map from the
//!    dominant light after the albedo decals, and after the opaque lit pass,
//!    before the object's lights, every part darkening the accumulation by
//!    `shadow_apply.glsl`'s alpha.
//! 3. **object lights** (`dynamic_lights`, `h3::light_pass::draw_dynamic_lights`,
//!    `submit_visibility_and_render`): after the static lighting, each lit
//!    light of the object on its own, every opaque part's `dynamic_light`
//!    pass added (`ONE, ONE`), reading the light's `simple_lights` rows, its
//!    `Shadow_Projection` and its gel ([`halo3_frame_lights`]: `H3Light::lit`,
//!    the GL preview's own CPU code).
//! 4. **particles** (the effects layer's [`particle_stage`], as
//!    `next::effects::gate` places it): after the transparents, before the
//!    bloom (`c_player_view::render`).
//! 5. **bloom** (`H3Game::bloom`, `h3::bloom::H3Bloom::build`,
//!    `postprocess_bloom_buffer`): the accumulation's bright part at a
//!    quarter, a sixteenth and a sixty-fourth of the frame, each blurred and
//!    added to the level above ([`halo3_bloom_chain`]); the composite adds the
//!    top level ahead of its exposure ([`composite_stage_bloomed`]).
//!
//! The bloom's passes are `bloom.frag` written in GL's own coordinates (a
//! fragment's place measured from the bottom, a texture read at a
//! bottom-origin coordinate) and turned to wgpu's on every read, so each tap
//! lands where the GL preview's does: the game's D3D taps
//! (`blur_11_horizontal`'s +0.5 row, `kernel_5`'s −4.1..3.1) are mirrored by
//! the GL port, and the oracle is matched [the two passes' half-texel leans
//! cancel either way, so the mirrored blur is the game's blur moved by
//! nothing]. Its levels are `side / 4^n` rounded down, as `level_sizes`
//! (not [`TargetDesc::divided`]'s rounding), so the frame is built for one
//! size.
//!
//! Screen lights: Halo 3's game draws none (`H3Game` keeps
//! `Gen3Game::screen_lights`' empty default; its object lights are the
//! `dynamic_light` passes above), so there is nothing to port.
//!
//! SW-H3c adds two more:
//!
//! - **PRT** (`gen3_lit_pass`, `render_mesh_part_default`): a part whose
//!   mesh bakes PRT draws its material's `static_prt_*` pass in place of
//!   its lit pass, reading the coefficients from a stream beside the
//!   vertex. No stage: the scene's parts carry it
//!   ([`super::object_frame::halo3_object_scene_with`],
//!   [`super::materials::Halo3PrtPart`]).
//! - **Active camo** (`begin_frame`'s copy, `draw_camo`,
//!   `camo_bloom_source`): what the object hides into its own target (the
//!   background, as the GL preview's 8-bit copy decodes it), the camo pass
//!   of every part over the accumulation after the object's lights, and
//!   with bloom the camo's light drawn again over nothing and taken out of
//!   the bloom's source. The GL preview sorts the camo among the blended
//!   parts at the object's origin (`blended_transparents`); S2-H3 splits
//!   them the same way: each frame the object view marks the blended parts
//!   the sort draws ahead of the camo
//!   ([`super::materials::Halo3CamoSortedPart`]), which draw in their own
//!   stage before it, the rest after it. Without the split the parts
//!   behind the origin (the Warthog's glass) drew over the camo, which GL
//!   lays over them (switch-failures-2: 12.61%).
//!
//! S2-H3 adds the **shield impact** (`shield_impact`, after the blended
//! parts, before the sprites and the bloom): every part of a material the
//! GL preview gives the shield draws `shield_impact.hlsl` (ODST's
//! `shield_impact_procedural_uv` where the winning settings ask), added
//! over the accumulation, while its object's shield shows
//! ([`super::object_frame::shield_draw`]).
//!
//! Not ported here (SW-H3b's, SW-H3c's and S2-H3's notes say why and
//! how): the frame-end screen shaders, distortion, flares, light volumes,
//! strips and leaves. An effect's light (one an
//! attached effect makes) is lit at onset 0 (the GL preview's
//! `effect_onsets` live in its render slot); an attachment's light, which
//! runs on the preview's clock, is exact.

use std::sync::Arc;

use super::materials::{ACTIVE_CAMO, DECAL, DYNAMIC_LIGHTS, Halo3PassLight, LIT_BEHIND_CAMO, MAX_DYNAMIC_LIGHTS, SHIELD_IMPACT};
use super::object_frame::{CompositeSettings, Halo3ObjectScene, composite_stage_bloomed, halo3_object_frame};
use super::self_shadow::{SELF_SHADOW_MAP, self_shadow_apply_stage, self_shadow_generate_stage, self_shadow_map_target};
use blam_sim::models::model_features::paths::H3_LIGHTS;
use blam_sim::render::render_view::camera_view_frame;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use crate::app::model_preview::next::effects::layer::particle_stage;
use crate::app::model_preview::next::effects::systems::ParticleSet;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_stages::TargetRef;
use blam_render::rasterizer::ShaderId;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;

/// What a frame draws beyond the plain look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo3ObjectFeatures {
    /// The albedo decals stage.
    pub decals: bool,
    /// The self shadow's map and apply stages, and the map's target.
    pub self_shadow: bool,
    /// Object lights drawn, one stage each (at most [`MAX_DYNAMIC_LIGHTS`]).
    pub lights: usize,
    /// The particle stage (the caller attaches the effects layer).
    pub particles: bool,
    /// The bloom chain, and the composite that adds it.
    pub bloom: bool,
    /// Active camo (SW-H3c): what the object hides kept in its own target,
    /// the camo pass over the object before the transparents, and with
    /// bloom its light taken out of the bloom's source.
    pub camo: bool,
    /// Whether parts draw a PRT pass in place of their lit pass (SW-H3c).
    /// No stage of its own: the scene's PRT parts carry it
    /// ([`Halo3ObjectScene::prt_parts`]).
    pub prt: bool,
    /// The shield impact stage (S2-H3): the object's shield shows this
    /// frame ([`Halo3ObjectScene::shield_showing`]).
    pub shield: bool,
}

impl Halo3ObjectFeatures {
    /// What `built` and `frame` draw: decals where a material is one, the
    /// self shadow as the frame asks (`ModelGpuFrame::self_shadow`) where
    /// the materials were built with its passes, as many light stages as
    /// `lights` (capped), bloom as the frame asks (`ModelGpuFrame::bloom`),
    /// particles where the preview has systems.
    pub(in crate::app::model_preview) fn of(built: &Halo3ObjectScene, frame: &ModelGpuFrame, lights: usize) -> Self {
        Self {
            decals: built.materials.iter().any(|(_, material)| material.decal()),
            self_shadow: frame.self_shadow && built.materials.iter().any(|(_, material)| material.casts_self_shadow()),
            lights: lights.min(MAX_DYNAMIC_LIGHTS),
            particles: !frame.preview.particles.is_empty(),
            bloom: frame.bloom,
            camo: frame.active_camo && built.materials.iter().any(|(_, material)| material.draws_camo()),
            prt: built.prt_parts > 0,
            shield: built.shield_showing(frame),
        }
    }
}

/// Where the camo frame keeps what the object hides (`Gen3Targets::behind`):
/// the first target after the albedo, the normals and, when drawn, the self
/// shadow's map. What [`Halo3ObjectScene::bake_lit`] hands the materials as
/// `behind`, so both must agree.
pub fn camo_behind_target(self_shadow: bool) -> TargetRef {
    TargetRef::Frame(2 + u32::from(self_shadow))
}

/// `behind`'s clear: the scene target as the GL preview copies it before
/// any of the object lands (`begin_frame`, `frame.active_camo`): the
/// background cleared into the 8-bit scene target (`clear_color` of
/// `frame.background`, stored to the nearest byte), copied into an
/// `SRGB8_ALPHA8` texture whose reads decode it to linear light.
pub fn camo_behind_clear(background: [f32; 3]) -> [f64; 4] {
    let [r, g, b] = background.map(|channel| f64::from(super::materials::srgb_to_linear((channel.clamp(0.0, 1.0) * 255.0).round() as u8)));
    [r, g, b, 1.0]
}

/// `camo_bloom.frag`: the bloom's source in a frame whose camo drew with
/// bloom on, the lit scene less the light the camo let through, texel by
/// texel (both targets the scene's size, the same way up).
pub fn camo_bloom_stage() -> ShaderStage {
    let source = r#"@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var camo: texture_2d<f32>;

@fragment
fn fs_halo3_camo_bloom(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let at = vec2<i32>(frag.xy);
    return max(textureLoad(scene, at, 0) - textureLoad(camo, at, 0), vec4<f32>(0.0));
}
"#;
    ShaderStage { label: "halo3 camo bloom source", source: StageSource::Wgsl(Arc::from(source)), entry: "fs_halo3_camo_bloom".to_owned() }
}

/// The camo's stages for a frame whose camo targets start at `behind`
/// (`bloomed`: the camo light at `behind + 1`): the blended parts the sort
/// puts ahead of the camo; `behind` cleared to
/// `background` ([`camo_behind_clear`]); the camo pass of every part over
/// the accumulation, depth tested (`draw_camo`); with bloom, the same again
/// over nothing into the camo light (`camo_light`, sharing the scene's
/// depth).
fn camo_stages(behind: TargetRef, background: [f32; 3], bloomed: bool) -> Vec<StageDesc> {
    let mut stages = vec![
        // The blended parts the sort draws ahead of the camo element (the
        // object's origin): far to near, before the camo lays what the
        // object hides over them (`Halo3CamoSortedPart`).
        StageDesc {
            name: "transparents behind camo",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Transparent },
            entry: LIT_BEHIND_CAMO,
            order: DrawOrder::BackToFront,
            ..StageDesc::default()
        },
        StageDesc {
            name: "camo behind",
            kind: StageKind::Clear,
            targets: TargetSet { color: vec![behind], depth: None, inputs: Vec::new() },
            clear: Some(ClearValues { color: Some(camo_behind_clear(background)), depth: None, stencil: None }),
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        },
        StageDesc {
            name: "active camo",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
            entry: ACTIVE_CAMO,
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        },
    ];
    if bloomed {
        stages.push(StageDesc {
            name: "active camo light",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![camo_light_target(behind)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
            clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
            select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
            entry: ACTIVE_CAMO,
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        });
    }
    stages
}

/// The camo light's target, after `behind`.
fn camo_light_target(behind: TargetRef) -> TargetRef {
    TargetRef::Frame(frame_index(behind) + 1)
}

/// The bloom source's target, after the camo light.
fn camo_bloom_target(behind: TargetRef) -> TargetRef {
    TargetRef::Frame(frame_index(behind) + 2)
}

/// A frame target's place among the frame's targets.
fn frame_index(target: TargetRef) -> u32 {
    target.index() - TargetRef::Frame(0).index()
}

/// The camo's targets: `behind` (`SRGB8_ALPHA8` in GL, holding decoded
/// light here, so a float target), and with bloom the camo light and the
/// bloom's source (`RGBA16F`, as `Gen3Targets` makes them).
fn camo_targets(bloomed: bool) -> Vec<TargetDesc> {
    let float = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
    let mut targets = vec![float("camo behind")];
    if bloomed {
        targets.extend([float("camo light"), float("camo bloom source")]);
    }
    targets
}

/// The stage writing the bloom's source in a frame whose camo drew with
/// bloom on ([`camo_bloom_stage`]).
fn camo_bloom_source_stage(behind: TargetRef, shader: ShaderId) -> StageDesc {
    StageDesc {
        name: "camo bloom source",
        kind: StageKind::FullScreen(shader),
        targets: TargetSet { color: vec![camo_bloom_target(behind)], depth: None, inputs: vec![TargetRef::Hdr, camo_light_target(behind)] },
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    }
}

/// `globals\default.camera_fx_settings`, as `h3::bloom` holds them.
const BLOOM_POINT: f32 = 1.2;
const BLOOM_INHERENT: f32 = 0.2;
const BLOOM_INTENSITY: f32 = 0.2;
/// `bloom_point_exposure` at no exposure (`h3::bloom`).
const BLOOM_POINT_EXPOSURE: f32 = 0.669_432_94;

/// The bloom's six surfaces, in [`bloom_level_sizes`] order: `aux_small`,
/// `aux_tiny` and `aux_mini`, each followed by its second.
const BLOOM_NAMES: [&str; 6] = ["aux_small", "aux_small_second", "aux_tiny", "aux_tiny_second", "aux_mini", "aux_mini_second"];
const SMALL: u32 = 0;
const SMALL_SUM: u32 = 1;
const TINY: u32 = 2;
const TINY_SUM: u32 = 3;
const MINI: u32 = 4;
const MINI_SUM: u32 = 5;

/// The surfaces' sizes at `frame`: a quarter, a sixteenth and a
/// sixty-fourth, each twice, rounded down, at least 1 (`level_sizes`).
pub fn bloom_level_sizes(frame: [u32; 2]) -> [[u32; 2]; 6] {
    let of = |level: u32| frame.map(|side| (side / 4u32.pow(level)).max(1));
    [of(1), of(1), of(2), of(2), of(3), of(3)]
}

/// The bloom's targets for a frame of `size`, appended after the frame's
/// others.
pub fn bloom_targets(size: [u32; 2]) -> Vec<TargetDesc> {
    BLOOM_NAMES
        .into_iter()
        .zip(bloom_level_sizes(size))
        .map(|(name, size)| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: Some(size) })
        .collect()
}

fn wgsl_float(value: f32) -> String {
    if value.is_finite() { format!("{value:?}") } else { "0.0".to_owned() }
}

/// One of `bloom.frag`'s modes as its own full-screen stage into a target
/// of `target` pixels: `source` (and `added`, mode 4) read filtered at GL's
/// coordinates (module doc).
fn bloom_pass(label: &'static str, mode: u32, target: [u32; 2], scale: f32) -> ShaderStage {
    let body = match mode {
        // `downsample_4x4_block_bloom`.
        0 => {
            "    let mean = (at(p, vec2<f32>(-1.0, -1.0)) + at(p, vec2<f32>(1.0, -1.0)) + at(p, vec2<f32>(-1.0, 1.0)) + at(p, vec2<f32>(1.0, 1.0))) / 4.0 + 0.00000001;
    let intensity = dot(mean, vec3<f32>(0.299, 0.587, 0.114));
    let result = mean * max(intensity * CURVE.y, intensity - CURVE.x) / intensity;"
        }
        // `downsample_4x4_gaussian`.
        1 => {
            "    let result = 0.0625 * (at(p, vec2<f32>(-2.0, -2.0)) + at(p, vec2<f32>(2.0, -2.0)) + at(p, vec2<f32>(-2.0, 2.0)) + at(p, vec2<f32>(2.0, 2.0)))
        + 0.125 * (at(p, vec2<f32>(0.0, -2.0)) + at(p, vec2<f32>(-2.0, 0.0)) + at(p, vec2<f32>(2.0, 0.0)) + at(p, vec2<f32>(0.0, 2.0)))
        + 0.25 * at(p, vec2<f32>(0.0));"
        }
        // `blur_11_horizontal`.
        2 => {
            "    let result = (10.0 * at(p, vec2<f32>(-4.1, 0.5)) + 120.0 * at(p, vec2<f32>(-2.3, 0.5)) + 252.0 * at(p, vec2<f32>(-0.5, 0.5))
        + 120.0 * at(p, vec2<f32>(1.3, 0.5)) + 10.0 * at(p, vec2<f32>(3.1, 0.5))) / 512.0;"
        }
        // `kernel_5`, with `gaussian_blur_fixed`'s kernel.
        3 => {
            "    let result = (at(p, vec2<f32>(0.5, -4.1)) * 0.01953125 + at(p, vec2<f32>(0.5, -2.3)) * 0.234375 + at(p, vec2<f32>(0.5, -0.5)) * 0.4921875
        + at(p, vec2<f32>(0.5, 1.3)) * 0.234375 + at(p, vec2<f32>(0.5, 3.1)) * 0.01953125) * SCALE;"
        }
        // `bloom_add_alpha1` and `add`, whose alpha is 1 here.
        _ => "    let result = SCALE * at(p, vec2<f32>(0.0)) + gl_read(added, p).rgb;",
    };
    let added = if mode == 4 { "@group(0) @binding(1) var added: texture_2d<f32>;\n" } else { "" };
    let source = format!(
        r#"@group(0) @binding(0) var source: texture_2d<f32>;
{added}
const TARGET: vec2<f32> = vec2<f32>({width}, {height});
const CURVE: vec2<f32> = vec2<f32>({point}, {inherent});
const SCALE: f32 = {scale};

// GL's LINEAR filter with CLAMP_TO_EDGE at a wgpu (top-origin) coordinate.
fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {{
    let size = vec2<i32>(textureDimensions(t));
    let q = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(q);
    let f = q - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(t, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(t, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(t, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(t, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}}

// GL's `texture(t, place)`: a bottom-origin coordinate of the same picture.
fn gl_read(t: texture_2d<f32>, place: vec2<f32>) -> vec4<f32> {{
    return bilinear(t, vec2<f32>(place.x, 1.0 - place.y));
}}

// `at(offset)`: the source `offset` of its texels from `place`, in GL's axes.
fn at(place: vec2<f32>, offset: vec2<f32>) -> vec3<f32> {{
    let texel = vec2<f32>(1.0) / vec2<f32>(textureDimensions(source));
    return gl_read(source, place + offset * texel).rgb;
}}

@fragment
fn fs_halo3_bloom(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    // `gl_FragCoord.xy * target_texel`: GL counts rows from the bottom.
    let p = vec2<f32>(frag.x, TARGET.y - frag.y) / TARGET;
{body}
    return vec4<f32>(result, 1.0);
}}
"#,
        width = wgsl_float(target[0] as f32),
        height = wgsl_float(target[1] as f32),
        point = wgsl_float(BLOOM_POINT_EXPOSURE * BLOOM_POINT),
        inherent = wgsl_float(BLOOM_INHERENT),
        scale = wgsl_float(scale),
    );
    ShaderStage { label, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_halo3_bloom".to_owned() }
}

/// The bloom chain's stages and the shaders they name.
#[derive(Debug, Clone)]
pub struct Halo3BloomChain {
    pub stages: Vec<StageDesc>,
    pub shaders: Vec<ShaderStage>,
    /// The surface the composite adds (`aux_small`'s second).
    pub result: TargetRef,
}

/// `H3Bloom::build` for a frame of `size`, its six surfaces from frame
/// target `base` ([`bloom_targets`]), from the accumulation.
#[cfg(test)]
pub fn halo3_bloom_chain(size: [u32; 2], base: u32) -> Halo3BloomChain {
    halo3_bloom_chain_from(size, base, TargetRef::Hdr)
}

/// (name, mode, target, source, added, scale) of one bloom pass.
type BloomPassRow = (&'static str, u32, u32, TargetRef, Option<u32>, f32);

/// [`halo3_bloom_chain`] from `source` (the camo bloom source in a frame
/// whose camo drew with bloom on: `c_player_view::render` blooms what
/// `camo_bloom_source` left).
pub fn halo3_bloom_chain_from(size: [u32; 2], base: u32, source: TargetRef) -> Halo3BloomChain {
    let accumulation = source;
    let at = |k: u32| TargetRef::Frame(base + k);
    let sizes = bloom_level_sizes(size);
    let one = 1.0;
    // (name, mode, target, source, added, scale), in `build`'s order.
    let passes: [BloomPassRow; 11] = [
        ("halo3 bloom small", 0, SMALL, accumulation, None, one),
        ("halo3 bloom tiny", 1, TINY, at(SMALL), None, one),
        ("halo3 bloom mini", 1, MINI, at(TINY), None, one),
        // `blur(mini, mini_sum, intensity)`.
        ("halo3 bloom mini across", 2, MINI_SUM, at(MINI), None, one),
        ("halo3 bloom mini down", 3, MINI, at(MINI_SUM), None, BLOOM_INTENSITY),
        // Into the scratch of each: the level below still reads its own.
        ("halo3 bloom tiny add", 4, TINY_SUM, at(TINY), Some(MINI), BLOOM_INTENSITY),
        ("halo3 bloom tiny across", 2, TINY, at(TINY_SUM), None, one),
        ("halo3 bloom tiny down", 3, TINY_SUM, at(TINY), None, one),
        ("halo3 bloom small add", 4, SMALL_SUM, at(SMALL), Some(TINY_SUM), BLOOM_INTENSITY),
        ("halo3 bloom small across", 2, SMALL, at(SMALL_SUM), None, one),
        ("halo3 bloom small down", 3, SMALL_SUM, at(SMALL), None, one),
    ];
    let mut chain = Halo3BloomChain { stages: Vec::with_capacity(passes.len()), shaders: Vec::new(), result: at(SMALL_SUM) };
    for (name, mode, target, source, added, scale) in passes {
        let shader = bloom_pass(name, mode, sizes[target as usize], scale);
        let mut inputs = vec![source];
        inputs.extend(added.map(at));
        chain.stages.push(StageDesc {
            name,
            kind: StageKind::FullScreen(shader.id()),
            targets: TargetSet { color: vec![at(target)], depth: None, inputs },
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        });
        if !chain.shaders.iter().any(|known| known.id() == shader.id()) {
            chain.shaders.push(shader);
        }
    }
    chain
}

/// Whether `name` is one of the bloom chain's stages.
pub fn is_bloom_stage(name: &str) -> bool {
    name.starts_with("halo3 bloom ")
}

/// The stage drawing frame light `light`'s `dynamic_light` passes over the
/// accumulation.
fn light_stage(light: usize) -> StageDesc {
    const NAMES: [&str; MAX_DYNAMIC_LIGHTS] = [
        "object light 0",
        "object light 1",
        "object light 2",
        "object light 3",
        "object light 4",
        "object light 5",
        "object light 6",
        "object light 7",
        "object light 8",
        "object light 9",
        "object light 10",
        "object light 11",
        "object light 12",
        "object light 13",
        "object light 14",
        "object light 15",
    ];
    StageDesc {
        name: NAMES[light],
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Opaque },
        entry: DYNAMIC_LIGHTS[light],
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// The shield impact stage (`shield_impact`, after the blended parts and
/// before the sprites and the bloom): every part's [`SHIELD_IMPACT`] pass
/// added over the accumulation, depth tested, not written.
fn shield_stage() -> StageDesc {
    StageDesc {
        name: "shield impact",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: SHIELD_IMPACT,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// The albedo decals stage: over the albedo and normal targets (the normal
/// masked by the decals' state), on the albedo pass's depth.
fn decal_stage() -> StageDesc {
    StageDesc {
        name: "albedo decals",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Frame(0), TargetRef::Frame(1)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: DECAL,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// Halo 3's object frame with `features` (module doc), drawn at `size`
/// (the bloom's surfaces are sized for it), composited with `settings`
/// over `background`. The frame names its own full-screen shaders
/// (`FrameDesc::shaders`); the scene's materials are still the caller's to
/// register.
pub fn halo3_featured_object_frame(features: &Halo3ObjectFeatures, settings: &CompositeSettings, background: [f32; 3], size: [u32; 2]) -> FrameDesc {
    let composite = composite_stage_bloomed(settings, features.bloom);
    let mut frame = halo3_object_frame(composite.id(), background);
    let place = |frame: &FrameDesc, name: &str| frame.stages.iter().position(|stage| stage.name == name).unwrap_or(frame.stages.len());
    if features.decals {
        let at = place(&frame, "static lighting");
        frame.stages.insert(at, decal_stage());
    }
    if features.self_shadow {
        // The frame's third target, ahead of any other appended.
        debug_assert_eq!(frame.targets.len() as u32, SELF_SHADOW_MAP.index() - TargetRef::Frame(0).index());
        frame.targets.push(self_shadow_map_target());
        let at = place(&frame, "static lighting");
        frame.stages.insert(at, self_shadow_generate_stage());
        let at = place(&frame, "static lighting") + 1;
        frame.stages.insert(at, self_shadow_apply_stage());
    }
    let after_lighting = place(&frame, "static lighting") + 1 + usize::from(features.self_shadow);
    for light in (0..features.lights.min(MAX_DYNAMIC_LIGHTS)).rev() {
        frame.stages.insert(after_lighting, light_stage(light));
    }
    // `begin_frame`'s copy of what the object hides; the camo one element
    // of the blended sort (here ahead of every blended part: module doc).
    let behind = camo_behind_target(features.self_shadow);
    if features.camo {
        debug_assert_eq!(TargetRef::Frame(frame.targets.len() as u32), behind);
        frame.targets.extend(camo_targets(features.bloom));
        let at = place(&frame, "transparents");
        for (offset, stage) in camo_stages(behind, background, features.bloom).into_iter().enumerate() {
            frame.stages.insert(at + offset, stage);
        }
    }
    if features.shield {
        let at = place(&frame, "transparents") + 1;
        frame.stages.insert(at, shield_stage());
    }
    if features.particles {
        let at = place(&frame, "composite");
        frame.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
    }
    if features.bloom {
        let mut source = TargetRef::Hdr;
        if features.camo {
            let shader = camo_bloom_stage();
            let at = place(&frame, "composite");
            frame.stages.insert(at, camo_bloom_source_stage(behind, shader.id()));
            frame.shaders.push(shader);
            source = camo_bloom_target(behind);
        }
        let base = frame.targets.len() as u32;
        frame.targets.extend(bloom_targets(size));
        let chain = halo3_bloom_chain_from(size, base, source);
        let at = place(&frame, "composite");
        for (offset, stage) in chain.stages.into_iter().enumerate() {
            frame.stages.insert(at + offset, stage);
        }
        frame.shaders.extend(chain.shaders);
        if let Some(composite) = frame.stages.iter_mut().find(|stage| stage.name == "composite") {
            composite.targets.inputs.push(chain.result);
        }
    }
    frame.shaders.push(composite);
    frame
}

/// The object's lights this frame, as `draw_dynamic_lights` lights them:
/// each light the panel shows (`H3_LIGHTS`), lit by its object's function
/// values and change colours where the pose puts it (`H3Light::lit`); a
/// light that is out is left out. In stage order.
pub(in crate::app::model_preview) fn halo3_frame_lights(frame: &ModelGpuFrame) -> Arc<[Halo3PassLight]> {
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    frame
        .preview
        .h3
        .lights
        .iter()
        .enumerate()
        .filter(|(index, _)| frame.shown.is(H3_LIGHTS, *index))
        .filter_map(|(_, light)| {
            let values = frame.function_values_of_object(light.object);
            let colors = frame.change_colors_of_object(light.object);
            let lit = light.lit(values, &colors, bones, frame.time, 0.0)?;
            Some(Halo3PassLight { rows: lit.rows, projection: lit.projection, gel: light.gel.clone() })
        })
        .collect()
}

/// The object's particle systems as one set at the identity, run as the
/// GL preview runs them for `frame` (`next::effects::gate`'s `frame_set`):
/// its owners' function values, pose, ground, lighting constants and load,
/// advanced to its time from its eye. `None` without systems. Attach it with
/// `EffectsLayer::attach(vec![set], &mut scene, &view, Some(TargetRef::Depth))`.
pub(in crate::app::model_preview) fn halo3_object_particles(frame: &ModelGpuFrame) -> Option<ParticleSet> {
    if frame.preview.particles.is_empty() {
        return None;
    }
    let values = frame
        .preview
        .particles
        .iter()
        .filter_map(|system| frame.function_values_of_object(system.object).map(|values| (system.object, values.clone())))
        .collect();
    let mut set = ParticleSet::new("object".to_owned(), frame.preview.particles.clone(), IDENTITY_TRANSFORM);
    set.values = values;
    set.ground = blam_sim::effects::particles::particle_ground(&frame.preview);
    set.lighting = gen3_lighting_constants(frame);
    set.bones.clone_from(&frame.bones);
    set.load = frame.geometry_id;
    set.advance_to(frame.time, camera_view_frame(&frame.camera).eye);
    Some(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [u32; 2] = [1000, 760];

    fn validate(shader: &ShaderStage) {
        let StageSource::Wgsl(source) = &shader.source else { panic!("{}: a WGSL stage", shader.label) };
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {}", shader.label, e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}: {e:?}", shader.label));
    }

    /// Every feature on: decals between the albedo and the static lighting,
    /// the self shadow's map after them and its apply right after the
    /// static lighting, the lights after that in order, particles after the
    /// transparents, the bloom chain before the composite, which reads its
    /// result second; the map is the third target, the bloom's after it.
    /// With nothing on, the frame is B-5's plain one (the control: the plain
    /// frame has no feature's stage).
    #[test]
    fn features_take_the_gl_pipelines_places() {
        let all = Halo3ObjectFeatures { decals: true, self_shadow: true, lights: 2, particles: true, bloom: true, camo: false, prt: false, shield: false };
        let frame = halo3_featured_object_frame(&all, &CompositeSettings::default(), [0.1, 0.2, 0.3], SIZE);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).filter(|name| !is_bloom_stage(name)).collect();
        assert_eq!(
            names,
            [
                "albedo",
                "albedo decals",
                "self shadow generate",
                "static lighting",
                "self shadow apply",
                "object light 0",
                "object light 1",
                "transparents",
                "particles",
                "composite"
            ]
        );
        assert_eq!(frame.stages.iter().filter(|stage| is_bloom_stage(stage.name)).count(), 11);
        let first_bloom = frame.stages.iter().position(|stage| is_bloom_stage(stage.name)).unwrap();
        let particles = frame.stages.iter().position(|stage| stage.name == "particles").unwrap();
        assert!(particles < first_bloom, "the sprites light the scene before the bloom takes it");
        assert_eq!(frame.stages[1].entry, DECAL);
        assert_eq!(frame.stages[2].entry, super::super::self_shadow::SELF_SHADOW_GENERATE);
        assert_eq!(frame.stages[2].targets.depth, Some(SELF_SHADOW_MAP));
        assert_eq!(frame.stages[4].entry, super::super::self_shadow::SELF_SHADOW_APPLY);
        assert_eq!(frame.stages[5].entry, DYNAMIC_LIGHTS[0]);
        assert_eq!(frame.stages[6].entry, DYNAMIC_LIGHTS[1]);
        assert_eq!((frame.targets[2].format, frame.targets[2].size), (wgpu::TextureFormat::Depth32Float, Some([512, 512])));
        let composite = frame.stages.last().unwrap();
        assert_eq!(composite.targets.inputs, [TargetRef::Hdr, TargetRef::Frame(3 + SMALL_SUM)]);
        assert_eq!(frame.targets.len(), 3 + 6);
        let unshadowed = halo3_featured_object_frame(&Halo3ObjectFeatures { self_shadow: false, ..all }, &CompositeSettings::default(), [0.1, 0.2, 0.3], SIZE);
        assert_eq!(unshadowed.targets.len(), 2 + 6);
        assert!(!unshadowed.stages.iter().any(|stage| stage.name.starts_with("self shadow")));
        let StageKind::FullScreen(id) = composite.kind else { panic!("full screen") };
        assert!(frame.shaders.iter().any(|shader| shader.id() == id), "the frame registers its composite");
        let plain = halo3_featured_object_frame(&Halo3ObjectFeatures::default(), &CompositeSettings::default(), [0.1, 0.2, 0.3], SIZE);
        let plain_names: Vec<_> = plain.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(plain_names, ["albedo", "static lighting", "transparents", "composite"]);
        assert_eq!(plain.stages[3].targets.inputs, [TargetRef::Hdr]);
        // The shield impact after the blended parts, before the sprites
        // (`Gen3State::draw`: `shield_impact` follows `blended_transparents`).
        let shielded = halo3_featured_object_frame(&Halo3ObjectFeatures { shield: true, ..all }, &CompositeSettings::default(), [0.1, 0.2, 0.3], SIZE);
        let at = |name: &str| shielded.stages.iter().position(|stage| stage.name == name).unwrap();
        assert_eq!(at("shield impact"), at("transparents") + 1);
        assert!(at("shield impact") < at("particles"));
        let shield = &shielded.stages[at("shield impact")];
        assert_eq!((shield.entry, shield.select.pass, shield.targets.color.clone()), (SHIELD_IMPACT, PassFilter::All, vec![TargetRef::Hdr]));
        assert!(!frame.stages.iter().any(|stage| stage.name == "shield impact"), "the control: no shield, no stage");
        let capped = halo3_featured_object_frame(&Halo3ObjectFeatures { lights: 40, ..Default::default() }, &CompositeSettings::default(), [0.0; 3], SIZE);
        assert_eq!(capped.stages.iter().filter(|stage| stage.name.starts_with("object light")).count(), MAX_DYNAMIC_LIGHTS);
    }

    /// Camo as `Gen3State::draw` places it: `behind` cleared and the camo
    /// pass after the object's lights, before the transparents; with bloom
    /// its light drawn again into its own target and the bloom fed the
    /// scene less it. The targets follow the self shadow's map (third
    /// without it), as `camo_behind_target` says to the materials. The
    /// control: camo off leaves no camo stage or target, and the bloom reads
    /// the accumulation.
    #[test]
    fn camo_takes_the_gl_pipelines_places() {
        let camo = Halo3ObjectFeatures { decals: false, self_shadow: true, lights: 1, particles: true, bloom: true, camo: true, prt: false, shield: false };
        let frame = halo3_featured_object_frame(&camo, &CompositeSettings::default(), [0.1, 0.2, 0.3], SIZE);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).filter(|name| !is_bloom_stage(name)).collect();
        assert_eq!(
            names,
            [
                "albedo",
                "self shadow generate",
                "static lighting",
                "self shadow apply",
                "object light 0",
                "transparents behind camo",
                "camo behind",
                "active camo",
                "active camo light",
                "transparents",
                "particles",
                "camo bloom source",
                "composite"
            ]
        );
        let behind = camo_behind_target(true);
        assert_eq!(behind, TargetRef::Frame(3));
        assert_eq!(frame.target_named("camo behind"), Some(behind));
        assert_eq!(frame.target_named("camo light"), Some(TargetRef::Frame(4)));
        assert_eq!(frame.target_named("camo bloom source"), Some(TargetRef::Frame(5)));
        assert_eq!(frame.targets.len(), 3 + 3 + 6);
        let stage = |name: &str| frame.stages.iter().find(|stage| stage.name == name).unwrap();
        assert!(matches!(stage("camo behind").kind, StageKind::Clear));
        let ahead = stage("transparents behind camo");
        assert_eq!((ahead.entry, ahead.select.pass, ahead.order), (LIT_BEHIND_CAMO, PassFilter::Transparent, DrawOrder::BackToFront));
        assert_eq!(ahead.targets.color, [TargetRef::Hdr]);
        assert_eq!(stage("camo behind").targets.color, [behind]);
        assert_eq!(stage("active camo").entry, ACTIVE_CAMO);
        assert_eq!(stage("active camo").targets.color, [TargetRef::Hdr]);
        assert_eq!(stage("active camo light").targets.color, [TargetRef::Frame(4)]);
        assert_eq!(stage("active camo light").clear.and_then(|clear| clear.color), Some([0.0; 4]));
        assert_eq!(stage("camo bloom source").targets.inputs, [TargetRef::Hdr, TargetRef::Frame(4)]);
        let first_bloom = frame.stages.iter().find(|stage| is_bloom_stage(stage.name)).unwrap();
        assert_eq!(first_bloom.targets.inputs, [TargetRef::Frame(5)], "the bloom takes the scene less the camo's light");
        let StageKind::FullScreen(id) = stage("camo bloom source").kind else { panic!("full screen") };
        assert!(frame.shaders.iter().any(|shader| shader.id() == id));
        validate(&camo_bloom_stage());
        // Without the self shadow, `behind` is the third target; without
        // bloom, the camo light and the source are not made.
        let plain_camo = halo3_featured_object_frame(&Halo3ObjectFeatures { self_shadow: false, bloom: false, ..camo }, &CompositeSettings::default(), [0.0; 3], SIZE);
        assert_eq!(plain_camo.target_named("camo behind"), Some(camo_behind_target(false)));
        assert_eq!(camo_behind_target(false), TargetRef::Frame(2));
        assert_eq!(plain_camo.targets.len(), 3);
        assert!(!plain_camo.stages.iter().any(|stage| stage.name == "active camo light" || stage.name == "camo bloom source"));
        // The control.
        let off = halo3_featured_object_frame(&Halo3ObjectFeatures { camo: false, ..camo }, &CompositeSettings::default(), [0.0; 3], SIZE);
        assert!(!off.stages.iter().any(|stage| stage.name.contains("camo")));
        assert!(off.target_named("camo behind").is_none());
        assert_eq!(off.stages.iter().find(|stage| is_bloom_stage(stage.name)).unwrap().targets.inputs, [TargetRef::Hdr]);
    }

    /// `behind` holds the background as the 8-bit scene target stored it
    /// and the sRGB copy reads it back: the nearest byte, decoded. The
    /// control: the float background itself is not what it holds.
    #[test]
    fn behind_holds_the_background_decoded() {
        let clear = camo_behind_clear([0.5, 0.0, 1.0]);
        // 0.5 stores as byte 128, which decodes to 0.2158605.
        assert!((clear[0] - 0.215_860_5).abs() < 1e-6, "{clear:?}");
        assert_eq!((clear[1], clear[2], clear[3]), (0.0, 1.0, 1.0));
        assert!((clear[0] - 0.5).abs() > 0.1);
    }

    /// The levels round down as `level_sizes` does (1000 / 16 is 62, where
    /// `TargetDesc::divided` would make 63), never under one pixel.
    #[test]
    fn bloom_levels_round_down() {
        let sizes = bloom_level_sizes(SIZE);
        assert_eq!(sizes[SMALL as usize], [250, 190]);
        assert_eq!(sizes[TINY as usize], [62, 47]);
        assert_eq!(sizes[MINI_SUM as usize], [15, 11]);
        assert_ne!(TargetDesc::divided("x", wgpu::TextureFormat::Rgba16Float, 16).size_at(SIZE), sizes[TINY as usize]);
        assert_eq!(bloom_level_sizes([3, 100])[MINI as usize], [1, 1]);
    }

    /// `build`'s order: eleven passes from the accumulation to `aux_small`'s
    /// second; each add reads its level and the one below; no pass reads
    /// the target it writes; every shader and the bloomed composite parse
    /// and validate.
    #[test]
    fn the_chain_follows_h3_bloom() {
        let chain = halo3_bloom_chain(SIZE, 2);
        assert_eq!(chain.stages.len(), 11);
        assert_eq!(chain.stages[0].targets.inputs, [TargetRef::Hdr]);
        assert_eq!(chain.stages[5].targets.inputs, [TargetRef::Frame(2 + TINY), TargetRef::Frame(2 + MINI)]);
        assert_eq!(chain.stages[10].targets.color, [chain.result]);
        for stage in &chain.stages {
            assert!(!stage.targets.inputs.contains(&stage.targets.color[0]), "{} reads what it writes", stage.name);
        }
        for shader in &chain.shaders {
            validate(shader);
        }
        validate(&composite_stage_bloomed(&CompositeSettings::default(), true));
        validate(&composite_stage_bloomed(&CompositeSettings::default(), false));
        assert_ne!(composite_stage_bloomed(&CompositeSettings::default(), true).id(), composite_stage_bloomed(&CompositeSettings::default(), false).id());
    }
}

/// The feature gates: each GL feature of the object view drawn by the GL
/// preview and by [`halo3_featured_object_frame`], from the same loaded
/// frame and camera, PRT off, the sprite features dropped on both sides
/// (the light's flares would draw only in GL), compared as B-5's gate
/// compares (≥ [`gate::DRAWN_MATCH`] of drawn pixels within
/// [`gate::TOLERANCE`]). Two controls must fail the same threshold: the
/// camera turned 0.3 radians, and the frame with the feature off.
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod gate {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_sim::render::render_view::DepthConvention;
    use crate::app::model_preview::next::games::halo3::materials::Halo3MaterialExtras;
    use crate::app::model_preview::next::games::halo3::object_frame::halo3_object_scene_with;
    use crate::app::model_preview::next::games::halo3::self_shadow::Halo3SelfShadow;
    use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// The shots' yaw, unless a case asks for another.
    pub(in crate::app::model_preview) const SHOT_YAW: f32 = 0.6;

    /// The share of drawn pixels that must match.
    pub(in crate::app::model_preview) const DRAWN_MATCH: f64 = 0.98;
    /// Per channel, in 0..1: one byte step with room for rounding.
    pub(in crate::app::model_preview) const TOLERANCE: f32 = 1.5 / 255.0;

    /// The features drawn as sprites, which neither frame here draws.
    const SPRITES: [&str; 7] = ["particles", "antennas", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// What a case proves; its second control turns it off.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::app::model_preview) enum Proves {
        /// The plain look through the featured frame (ODST); no off control.
        Plain,
        Decals,
        /// The self shadow and its apply (SW-H3b).
        SelfShadow,
        Lights,
        Bloom,
        /// Active camo (SW-H3c).
        Camo,
        /// The parts' PRT passes (SW-H3c); the off control is the scene
        /// built without them.
        Prt,
        /// The shield impact (S2-H3), at half damage.
        Shield,
    }

    impl Proves {
        /// `features` with this one off.
        fn off(self, features: Halo3ObjectFeatures) -> Option<Halo3ObjectFeatures> {
            match self {
                Self::Plain => None,
                Self::Decals => Some(Halo3ObjectFeatures { decals: false, ..features }),
                Self::SelfShadow => Some(Halo3ObjectFeatures { self_shadow: false, ..features }),
                Self::Lights => Some(Halo3ObjectFeatures { lights: 0, ..features }),
                Self::Bloom => Some(Halo3ObjectFeatures { bloom: false, ..features }),
                Self::Camo => Some(Halo3ObjectFeatures { camo: false, ..features }),
                // Not a stage: the scene's parts (`compare_object`).
                Self::Prt => None,
                Self::Shield => Some(Halo3ObjectFeatures { shield: false, ..features }),
            }
        }

        /// Whether `features` has this one on at all.
        fn on(self, features: &Halo3ObjectFeatures) -> bool {
            match self {
                Self::Plain => true,
                Self::Decals => features.decals,
                Self::SelfShadow => features.self_shadow,
                Self::Lights => features.lights > 0,
                Self::Bloom => features.bloom,
                Self::Camo => features.camo,
                Self::Prt => features.prt,
                Self::Shield => features.shield,
            }
        }
    }

    /// What one comparison found.
    pub(in crate::app::model_preview) struct Outcome {
        pub(in crate::app::model_preview) union: usize,
        pub(in crate::app::model_preview) drawn: f64,
        pub(in crate::app::model_preview) turned: f64,
        /// The frame with the feature off (none for `Plain`).
        pub(in crate::app::model_preview) off: Option<f64>,
        pub(in crate::app::model_preview) features: Halo3ObjectFeatures,
        pub(in crate::app::model_preview) stats: FrameStats,
        pub(in crate::app::model_preview) notes: Vec<String>,
    }

    impl Outcome {
        /// Why the case fails, if it does.
        pub(in crate::app::model_preview) fn failures(&self, model: &str, proves: Proves) -> Vec<String> {
            let mut failures = Vec::new();
            if self.stats.draws == 0 {
                failures.push(format!("{model}: the wgpu picture drew nothing"));
            }
            if self.stats.pipelines_failed > 0 || !self.stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", self.stats.pipelines_failed, self.stats.errors));
            }
            if self.union < 1000 {
                failures.push(format!("{model}: only {} pixels drawn", self.union));
            }
            if !proves.on(&self.features) {
                failures.push(format!("{model}: the object has no {proves:?} to prove ({:?})", self.features));
            }
            if self.drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * self.drawn, 100.0 * DRAWN_MATCH));
            }
            if self.turned >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * self.turned));
            }
            if let Some(off) = self.off
                && off >= DRAWN_MATCH
            {
                failures.push(format!("{model}: with {proves:?} off it still matched {:.2}%: the feature is not seen", 100.0 * off));
            }
            failures
        }
    }

    /// `scene` drawn by `desc` from `view`, redrawn until a frame draws with
    /// nothing waiting and nothing pending.
    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = blam_render::render::render_visibility::VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// How many pixels either picture draws, and the share of those that match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, f64) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let mut union = 0;
        let mut matched = 0;
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched as f64 / union.max(1) as f64)
    }

    /// Where a self shadow case's pictures part: the pixels each side's
    /// shadow changes (against its own unshadowed picture), where the two
    /// unshadowed pictures already differ, and which side is darker where
    /// the shadowed pictures differ.
    fn shadow_breakdown(gl: &[u8], gl_off: &[u8], ours: &[u8], ours_off: &[u8]) -> String {
        let differs = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).take(3).any(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 > TOLERANCE);
        let brightness = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        let [mut gl_only, mut ours_only, mut both, mut base, mut gl_darker, mut ours_darker] = [0usize; 6];
        let pixels = gl.as_chunks::<4>().0.iter().zip(gl_off.as_chunks::<4>().0).zip(ours.as_chunks::<4>().0).zip(ours_off.as_chunks::<4>().0);
        for (((g, g_off), o), o_off) in pixels {
            match (differs(g, g_off), differs(o, o_off)) {
                (true, false) => gl_only += 1,
                (false, true) => ours_only += 1,
                (true, true) => both += 1,
                (false, false) => {}
            }
            if differs(g_off, o_off) {
                base += 1;
            }
            if differs(g, o) {
                if brightness(g) < brightness(o) {
                    gl_darker += 1;
                } else {
                    ours_darker += 1;
                }
            }
        }
        format!(
            "shadow footprints: GL only {gl_only}, wgpu only {ours_only}, both {both}; the unshadowed pictures differ at {base} pixels; where the shadowed ones differ, GL is darker at {gl_darker}, wgpu at {ours_darker}"
        )
    }

    /// `model` (an object tag of `kind`) of `game`'s kit drawn by the GL
    /// preview and by the featured frame, with what `proves` needs on.
    /// The camera at `yaw` ([`SHOT_YAW`] unless a case asks for another).
    pub(in crate::app::model_preview) fn compare_object(gpu: &Gpu, source: &TagSource, game: GameId, model: &str, kind: &str, proves: Proves, yaw: f32) -> Result<Outcome, String> {
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(game);
        options.no_prt = proves != Proves::Prt;
        options.camo = proves == Proves::Camo;
        options.bloom = proves == Proves::Bloom;
        options.shadow = proves == Proves::SelfShadow;
        if proves == Proves::Shield {
            // `current_shield_damage` at half: the impact shows on a unit
            // whose model has the effect (`gen3_shield_showing`).
            options.forced.push((crate::app::model_preview::gen3::shield_quantities::SHIELD_DAMAGE.to_owned(), 0.5));
        }
        options.dropped = SPRITES.iter().map(|feature| (*feature).to_owned()).collect();
        if proves != Proves::Lights {
            options.dropped.push(H3_LIGHTS.to_owned());
        }
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let mut shaders = Halo3Shaders::new(source);
        let extras = Halo3MaterialExtras::FEATURED;
        let built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, extras).map_err(|why| format!("{model}: the scene did not build: {why}"))?;
        let lights = halo3_frame_lights(frame);
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, frame, lights.len()) };
        let mut notes = built.notes.clone();
        notes.push(format!(
            "{} materials ({} decals, {} lit by the object's lights, {} with camo, {} with the shield impact), {} of {} object lights lit, {} PRT parts",
            built.materials.len(),
            built.materials.iter().filter(|(_, material)| material.decal()).count(),
            built.materials.iter().filter(|(_, material)| material.lights_dynamically()).count(),
            built.materials.iter().filter(|(_, material)| material.draws_camo()).count(),
            built.materials.iter().filter(|(_, material)| material.draws_shield()).count(),
            lights.len(),
            frame.preview.h3.lights.len(),
            built.prt_parts
        ));
        built.bake_lit(frame, SHOT_SIZE, &lights);
        if built.camo_sorted_parts() > 0 {
            notes.push(format!("{} blended parts in the camo sort, {} drawn ahead of the camo", built.camo_sorted_parts(), built.parts_behind_camo()));
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let background = frame.background;
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let settings = CompositeSettings::default();
        let desc = halo3_featured_object_frame(&features, &settings, background, SHOT_SIZE);
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
        let gl = golden_pixels("halo3_object_features", &shot, &options, &ours);
        let (union, drawn) = drawn_match(&gl, &ours, background_bytes);
        let mut off = proves.off(features).map(|off| {
            let desc = halo3_featured_object_frame(&off, &settings, background, SHOT_SIZE);
            drawn_match(&gl, &draw_scene(gpu, &mut caches, &desc, &built.scene, &view).0, background_bytes).1
        });
        if proves == Proves::Prt {
            // The same frame and camera, the parts on their lit pass.
            let unlit = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras { prt: false, ..extras })
                .map_err(|why| format!("{model}: the scene without PRT did not build: {why}"))?;
            unlit.register(&mut caches.shaders);
            unlit.bake_lit(frame, SHOT_SIZE, &lights);
            let desc = halo3_featured_object_frame(&Halo3ObjectFeatures { prt: false, ..features }, &settings, background, SHOT_SIZE);
            off = Some(drawn_match(&gl, &draw_scene(gpu, &mut caches, &desc, &unlit.scene, &view).0, background_bytes).1);
        }
        if proves == Proves::SelfShadow {
            // Where the mismatch lies: each side's shadow footprint against
            // its own unshadowed picture, and the caster's bias measured.
            let mut unshadowed = options.clone();
            unshadowed.shadow = false;
            let off_desc = halo3_featured_object_frame(&Halo3ObjectFeatures { self_shadow: false, ..features }, &settings, background, SHOT_SIZE);
            let (ours_off, _) = draw_scene(gpu, &mut caches, &off_desc, &built.scene, &view);
            let gl_off = golden_pixels("halo3_object_unshadowed", &shot, &unshadowed, &ours_off);
            notes.push(shadow_breakdown(&gl, &gl_off, &ours, &ours_off));
            let scaled = Halo3SelfShadow::of_frame(frame, built.node_slots).map(|shadow| Halo3SelfShadow { bias_by_exponent: true, ..shadow });
            built.bake_shadowed(frame, SHOT_SIZE, &lights, scaled);
            let (exponent, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
            built.bake_lit(frame, SHOT_SIZE, &lights);
            notes.push(format!(
                "with the caster's constant bias scaled by the depth's exponent (a float map's polygon offset): {:.2}% of drawn pixels match",
                100.0 * drawn_match(&gl, &exponent, background_bytes).1
            ));
        }
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        built.bake_lit(&turned, SHOT_SIZE, &halo3_frame_lights(&turned));
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::of_orbit(&turned.camera, SHOT_SIZE));
        built.bake_lit(frame, SHOT_SIZE, &lights);
        let (_, turned) = drawn_match(&gl, &control, background_bytes);
        Ok(Outcome { union, drawn, turned, off, features, stats, notes })
    }

    /// Every case of `cases` on `game`'s kit, failing with each case's
    /// reasons; the counts and controls are printed.
    pub(in crate::app::model_preview) fn run_cases(test: &str, game: GameId, cases: &[(&str, &str, Proves)]) {
        let at: Vec<_> = cases.iter().map(|&(model, kind, proves)| (model, kind, proves, SHOT_YAW)).collect();
        run_cases_at(test, game, &at);
    }

    /// [`run_cases`], each case with the camera at its own yaw.
    pub(in crate::app::model_preview) fn run_cases_at(test: &str, game: GameId, cases: &[(&str, &str, Proves, f32)]) {
        let Some(source) = kit_source(game) else {
            eprintln!("{test}: kit skipped (no {game:?} kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(test) else {
            return;
        };
        let mut failures = Vec::new();
        for &(model, kind, proves, yaw) in cases {
            match compare_object(gpu, &source, game, model, kind, proves, yaw) {
                Ok(outcome) => {
                    for note in &outcome.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    let stats = &outcome.stats;
                    eprintln!(
                        "NOTE {model} ({proves:?}): {:?}; {} draws, {} waiting, {} failed, {} without pass, errors {:?}",
                        outcome.features, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.errors
                    );
                    eprintln!(
                        "NOTE {model} ({proves:?}): drawn {} pixels, {:.2}% match; turned {:.2}%; off {:?}",
                        outcome.union,
                        100.0 * outcome.drawn,
                        100.0 * outcome.turned,
                        outcome.off.map(|off| format!("{:.2}%", 100.0 * off))
                    );
                    failures.extend(outcome.failures(model, proves));
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Albedo decals (pre-lighting, alpha-blended `shader_decal`s), on the
    /// two kit objects whose decals cover the most of them. The large ammo
    /// crate (round 1's case) matched 100% with its decals, but they cover
    /// only 5.4% of its surface and 1.48% of its drawn pixels from the shot's
    /// camera, so the off control matched 98.52%: it could not tell the
    /// stage was there. Picked by a sweep of the 128 object render models
    /// that name a `shader_decal` (blam_tags bindings: each part's triangle
    /// area by its material's group): `blitzcan` (`human_military_decals`,
    /// 42.7% of its area) and `h_barrel_rusty` (`human_industrial_decals`,
    /// 17.8%), both `pre_lighting`.
    #[test]
    fn halo3_object_decals_match_the_gl_preview() {
        run_cases(
            "halo3_object_decals_match_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\gear\\human\\military\\blitzcan\\blitzcan", "crate", Proves::Decals),
                ("objects\\gear\\human\\industrial\\h_barrel_rusty\\h_barrel_rusty", "crate", Proves::Decals),
            ],
        );
    }

    /// Object lights: the flood generator's attached light.
    #[test]
    fn halo3_object_lights_match_the_gl_preview() {
        run_cases(
            "halo3_object_lights_match_the_gl_preview",
            GameId::Halo3,
            &[("objects\\gear\\human\\military\\generator_light\\generator_flood", "crate", Proves::Lights)],
        );
    }

    /// The self shadow and its apply (`H2_SHOT_SHADOW`: the dx9 shadow
    /// passes in the GL preview), on the Master Chief (arms and
    /// armour over the body) and the Warthog (wheels under the fenders).
    #[test]
    fn halo3_object_self_shadow_matches_the_gl_preview() {
        run_cases(
            "halo3_object_self_shadow_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::SelfShadow), ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::SelfShadow)],
        );
    }

    /// The PRT passes (on by default in the panel; 96% of the kit's object
    /// render models bake PRT: 1346 ambient, 131 quadratic, 24 linear of
    /// 1614 read), one object of each kind: the large ammo crate (ambient),
    /// the Warthog (linear) and the Master Chief (quadratic).
    #[test]
    fn halo3_object_prt_matches_the_gl_preview() {
        run_cases(
            "halo3_object_prt_matches_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\gear\\human\\military\\h_ammo_crate_lg\\h_ammo_crate_lg", "crate", Proves::Prt),
                ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::Prt),
                ("objects\\characters\\masterchief\\masterchief", "biped", Proves::Prt),
            ],
        );
    }

    /// Active camo, on the Warthog and the Phantom: objects with blended
    /// parts both sides of their origin, which the camo sort splits. Over
    /// the preview's flat background a fully camouflaged object shows
    /// nothing but what the camo does not cover, so an object of opaque
    /// parts alone cannot prove it (switch-failures-2: the Master Chief drew
    /// 16 pixels in both pictures). Here the blended parts behind the
    /// origin vanish under the camo and the near ones draw over it; the off
    /// control draws the whole object.
    ///
    /// The Warthog is shot from the front (the yaw turned half round): from
    /// the usual yaw its windshield and glass (the `f_hull` base
    /// permutation's `windshield`, 199 indices, and `glass`, its largest
    /// blended parts) lie behind the origin and vanish under the camo, which
    /// left 203 drawn pixels (switch-failures-3: all matched, too few to
    /// prove anything). From the front they sort ahead of the origin and
    /// draw over the camo.
    #[test]
    fn halo3_object_camo_matches_the_gl_preview() {
        run_cases_at(
            "halo3_object_camo_matches_the_gl_preview",
            GameId::Halo3,
            &[
                ("objects\\vehicles\\warthog\\warthog", "vehicle", Proves::Camo, SHOT_YAW + std::f32::consts::PI),
                ("objects\\vehicles\\phantom\\phantom", "vehicle", Proves::Camo, SHOT_YAW),
            ],
        );
    }

    /// The shield impact (`shield_impact`, S2-H3) at half damage, on the
    /// Master Chief and an Elite: units whose models carry the impact
    /// effect. The plasma scrolls with the frame's time, which both
    /// pictures share.
    #[test]
    fn halo3_object_shield_matches_the_gl_preview() {
        run_cases(
            "halo3_object_shield_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::Shield), ("objects\\characters\\elite\\elite", "biped", Proves::Shield)],
        );
    }

    /// The bloom, on B-5's two objects.
    #[test]
    fn halo3_object_bloom_matches_the_gl_preview() {
        run_cases(
            "halo3_object_bloom_matches_the_gl_preview",
            GameId::Halo3,
            &[("objects\\characters\\masterchief\\masterchief", "biped", Proves::Bloom), ("objects\\vehicles\\phantom\\phantom", "vehicle", Proves::Bloom)],
        );
    }
}
