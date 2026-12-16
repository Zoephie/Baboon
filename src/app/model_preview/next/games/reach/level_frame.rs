//! Reach's level frame as data: the stage table of 4-reach-digest.md
//! section 2 (1-reach-level.md section 1.2, read in the Xbox 360 build and
//! MCC; Ares's `c_player_view::render`, `render/views/render_player_view.cpp`,
//! is the Halo 3 map it descends from), with its targets (section 6) and the
//! entries its stages ask materials for.
//!
//! | # | Stage | Here |
//! |---|---|---|
//! | 1 | clear depth, albedo, normal | the albedo stage's clear, and the single-pass stage's (which runs first) |
//! | 2 | z prepass (`shadow_generate`, opaque) | [`Z_PREPASS`], depth only |
//! | 4 | single-pass lighting: decorators, imposters, objects, sky 0, far instances | [`SINGLE_PASS`] into the accumulation and normal, laying depth |
//! | 5 | albedo: structure, objects, sky 1, decals | [`ALBEDO`] into albedo and normal |
//! | 7 | shadow mask | the mask target cleared white; per-caster stages at [`ReachSlot::ShadowMask`] |
//! | 8 | mask onto single-pass output | [`ReachSlot::MaskApply`] (explicit 144) |
//! | 9 | static lighting: objects, structure, sky 2, decals | [`STATIC_LIGHTING`], depth tested, not written |
//! | 10 | dynamic lights | [`ReachSlot::Lights`] |
//! | 11 | water | [`ReachSlot::Water`] |
//! | 12 | fog table, screen fog, planar fog | [`ReachSlot::Fog`] (explicit 128, 142) |
//! | 13 | transparents, effects, patchy fog | [`TRANSPARENT`] ([`TRANSPARENTS_SELECT`]), far to near |
//! | 14 | rain | [`ReachSlot::Particles`] |
//! | 16 | lens flares | [`ReachSlot::Flares`] |
//! | 17 | bloom, exposure, composite | [`reach_bloom_chain`] into the bloom levels, then Reach's composite ([`super::object_frame::reach_bloomed_composite_stage`]) |
//!
//! Stage 4 before 5 is the game's order. The single-pass stage draws what a
//! material answers [`SINGLE_PASS`] for: parts flagged `cannot render two
//! pass` and, in MCC, instances beyond 12 wu plus their radius with no decal
//! on them (digest section 1a); the distance rule is the scene builder's
//! (which entry it hands an instance), not this table's.
//!
//! Formats: albedo `RGBA8`, normal `R10G10B10A2` (3-reach-carryover.md
//! section 5.1), the shadow mask `RGBA8`, the scene copy `RGBA16F`, the fog
//! table `RGBA16F` at 256². The accumulation is the executor's HDR target
//! (`RGBA16F`), where the game's is `R11G11B10F`: wider, and nothing reads
//! its alpha in the game (the composite reads it only where nothing drew).

use std::sync::Arc;

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::StencilKey;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;

/// Stage 2: opaque parts' `shadow_generate`, depth only.
pub const Z_PREPASS: EntryName = EntryName("reach_z_prepass");
/// Stage 4: a material's single-pass entry, where it draws single-pass.
pub const SINGLE_PASS: EntryName = EntryName("reach_single_pass");
/// Stage 4: an instance part's single-pass twin, drawn when its visible
/// instance is beyond the single-pass distance (MCC Reach's visible entry
/// bit 4: `blam_sim::structures::structure_instance_group_visibility_reach::instance_draws_single_pass`).
/// Its stage selects nothing until the view's far set is handed it
/// (`games::reach::instance_order`).
pub const SINGLE_PASS_FAR: EntryName = EntryName("reach_single_pass_far");
/// Stage 5: `albedo`.
pub const ALBEDO: EntryName = EntryName("albedo");
/// Stage 9: the part's static entry (`lighting_interface_reach::static_entry`).
pub const STATIC_LIGHTING: EntryName = EntryName("reach_static_lighting");
/// Stage 13: blended parts' static entry, as pass 2 (digest section 1a:
/// "Transparent structure parts draw `static_*` as pass 2").
pub const TRANSPARENT: EntryName = EntryName("reach_transparent");

/// The albedo target (frame target 0, as Halo 3's level frame keeps it).
pub const ALBEDO_TARGET: TargetRef = TargetRef::Frame(0);
/// The normal target (1).
pub const NORMAL_TARGET: TargetRef = TargetRef::Frame(1);
/// The screen shadow mask (2).
pub const SHADOW_MASK_TARGET: TargetRef = TargetRef::Frame(2);
/// The scene copy water and refraction read (`accum_resolve_camo`) (3).
pub const SCENE_COPY_TARGET: TargetRef = TargetRef::Frame(3);
/// The fog table (4).
pub const FOG_TABLE_TARGET: TargetRef = TargetRef::Frame(4);

/// The fog table's side (explicit 128's `albedo` entry, 1-reach-level.md
/// section 5.3).
pub const FOG_TABLE_SIDE: u32 = 256;

/// `_surface_aux_small` and its second (5, 6): the bloom curve's level and
/// the level the composite adds.
pub const BLOOM_SMALL: TargetRef = TargetRef::Frame(5);
pub const BLOOM_SMALL2: TargetRef = TargetRef::Frame(6);
/// `_surface_aux_tiny` and its second (7, 8).
pub const BLOOM_TINY: TargetRef = TargetRef::Frame(7);
pub const BLOOM_TINY2: TargetRef = TargetRef::Frame(8);
/// `_surface_aux_mini` and its second (9, 10).
pub const BLOOM_MINI: TargetRef = TargetRef::Frame(9);
pub const BLOOM_MINI2: TargetRef = TargetRef::Frame(10);

/// `_surface_distortion` (11): W3's distortion target, where distortion
/// particles accumulate before `apply_distortions` bends the picture.
pub const DISTORTION_TARGET: TargetRef = TargetRef::Frame(11);

/// The depth copy the water samples (12): `render_water` copies the depth
/// surface before the parts, which write the depth (z mode 0).
pub const WATER_DEPTH_TARGET: TargetRef = TargetRef::Frame(12);

/// The exposure surface (13): `downsample_generate`'s 1 × 1 `R16G16B16A16F`
/// that `exposure_downsample` writes and the auto exposure reads back
/// (named as Halo 3's, so `halo3::exposure`'s readback finds it).
pub const EXPOSURE_TARGET: TargetRef = TargetRef::Frame(13);

/// The bloom levels' fixed sizes: `sub_140848A60` fixes `aux_small`,
/// `aux_tiny` and `aux_mini` at 288×180, 72×45 and 18×11 when the frame is
/// high resolution (`sub_1407C4D90 || sub_1407C4E10`: more than 720 lines,
/// or a portrait frame wider than 1152), as the GL preview's
/// `reach::bloom::surface_sizes`. Here they are always fixed: a frame
/// target's size is the scene's or fixed, never a fraction of the scene's
/// (B-2's `TargetDesc`), so a frame of 720 lines or fewer takes the high
/// resolution sizes too [deviation].
pub const BLOOM_SMALL_SIZE: [u32; 2] = [288, 180];
pub const BLOOM_TINY_SIZE: [u32; 2] = [72, 45];
pub const BLOOM_MINI_SIZE: [u32; 2] = [18, 11];

/// The frame's own targets, in [`TargetRef::Frame`] order. The bloom
/// levels are `RGBA16F` (MCC's format 10, 1-reach-level.md section 1.1).
pub fn frame_targets() -> Vec<TargetDesc> {
    let bloom = |name, size| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: Some(size) };
    vec![
        TargetDesc { name: "albedo", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "normal", format: wgpu::TextureFormat::Rgb10a2Unorm, size: None },
        TargetDesc { name: "shadow_mask", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "scene_copy", format: wgpu::TextureFormat::Rgba16Float, size: None },
        TargetDesc { name: "fog_table", format: wgpu::TextureFormat::Rgba16Float, size: Some([FOG_TABLE_SIDE; 2]) },
        bloom("aux_small", BLOOM_SMALL_SIZE),
        bloom("aux_small2", BLOOM_SMALL_SIZE),
        bloom("aux_tiny", BLOOM_TINY_SIZE),
        bloom("aux_tiny2", BLOOM_TINY_SIZE),
        bloom("aux_mini", BLOOM_MINI_SIZE),
        bloom("aux_mini2", BLOOM_MINI_SIZE),
        crate::app::model_preview::next::effects::distortion::distortion_target(),
        TargetDesc { name: "water_depth", format: wgpu::TextureFormat::Depth32Float, size: None },
        TargetDesc { name: crate::app::model_preview::next::games::halo3::level_frame::EXPOSURE_TARGET_NAME, format: wgpu::TextureFormat::Rgba16Float, size: Some([1, 1]) },
    ]
}

/// Where a layer's own stages go in the table, after the stage of the same
/// number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReachSlot {
    /// After single-pass lighting (4): decorators, imposters.
    SinglePass,
    /// After albedo (5): decals into albedo and normal.
    Albedo,
    /// Stage 7: per casting root object into the mask, SSAO.
    ShadowMask,
    /// Stage 8: the mask onto the single-pass output.
    MaskApply,
    /// After static lighting (9): lit decals.
    StaticLighting,
    /// Stage 10.
    Lights,
    /// Stage 11.
    Water,
    /// Stage 12.
    Fog,
    /// Before the sorted transparents (13): sky 3.
    Transparents,
    /// Stage 14.
    Particles,
    /// Stage 16.
    Flares,
}

/// The stencil modes Reach's frame draws with, as MCC's
/// `g_stencil_mode_settings` (M `0x142030680`, 3-reach-carryover appendix A)
/// holds them, both faces alike; the reference is the stage's
/// (`StageDesc::stencil_reference`, `set_stencil_mode_with_value`'s value).
/// Mode 0 and any mode not listed: no stencil.
///
/// - 9 (decorators, instance imposters): always, pass replace, write 0xA0.
/// - 10 (`c_decal_system` render, `sub_14019A950`): not equal, read 0x20:
///   decals stay off what set bit 5 (objects).
/// - 16 (an object's render model, `sub_14089C690` from
///   `c_object_renderer::setup_per_object_render_state` M `0x140885320`):
///   greater on the fade bits (read 0x07), pass replace, write 0xF8.
/// - 20 (the inverted stipple, `rasterizer_stipple_set_fade_byte` X
///   `0x827634C8` with `inverted`: instance imposters, a decorator LOD's
///   next level): less-or-equal on the fade bits (read 0x07), pass
///   replace, write 0xF8 (X `g_stencil_mode_settings` `0x851B6220` row 20).
/// - 31 (object albedo decals, `sub_140881EA0`): not equal, read 0x80.
pub fn reach_stencil_mode(mode: u8) -> StencilKey {
    let face = |compare, pass_op| wgpu::StencilFaceState { compare, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op };
    let state = |compare, pass_op, read_mask, write_mask| {
        let f = face(compare, pass_op);
        StencilKey::new(&wgpu::StencilState { front: f, back: f, read_mask, write_mask })
    };
    use wgpu::{CompareFunction as C, StencilOperation as O};
    match mode {
        9 => state(C::Always, O::Replace, 0x00, 0xA0),
        10 => state(C::NotEqual, O::Keep, 0x20, 0x00),
        16 => state(C::Greater, O::Replace, 0x07, 0xF8),
        20 => state(C::LessEqual, O::Replace, 0x07, 0xF8),
        31 => state(C::NotEqual, O::Keep, 0x80, 0x00),
        _ => StencilKey::NONE,
    }
}

/// The value an object's albedo draws stencil mode 16 with: the object bit
/// 0x20 (`setup_per_object_render_state` passes 32; 0xA0 only in pass 6)
/// and the fade bits of a whole object, `(255·3 + 253) / 254 & 7` = 4
/// (`sub_14089C690`).
pub const OBJECT_STENCIL_REFERENCE: u32 = 0x20 | 4;

/// The reference object albedo decals test mode 31 against.
pub const OBJECT_DECAL_STENCIL_REFERENCE: u32 = 0x80;

/// What the frame's own draw stages select.
pub const LEVEL_TAGS: DrawableTags = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT).union(DrawableTags::SKY);

/// What the sorted transparents (stage 13) draw: the level's transparent
/// parts, the effects (particle emitters, beams, contrails, light volumes)
/// and patchy fog's apply. `render_transparents` (X `0x8272E838`) queues
/// them all on one `c_transparency_renderer` before `sort` and `render`:
/// `c_transparency_renderer::add_element`'s callers in
/// `haloreach_tag_debug.xex` include `c_particle_emitter::submit`,
/// `c_beam::submit`, `c_contrail::submit`, `c_light_volume::submit` and
/// `c_player_view::queue_patchy_fog` (the render camera's position +
/// forward × the atmosphere globals' `Transparent sort distance`, layer
/// `Transparent sort layer`, invalid taken as normal). Stage 14 is the
/// cheap particles and rain alone. Their materials answer [`TRANSPARENT`]
/// through `effects::sorted`.
///
/// The level objects' started effects' shields (`level_shield`) join them,
/// as `add_effect_object_to_transparency_list` adds them to the game's list.
pub const TRANSPARENTS_SELECT: DrawableTags = LEVEL_TAGS.union(DrawableTags::PARTICLES).union(DrawableTags::PATCHY_FOG).union(DrawableTags::SHIELD);

fn draw(name: &'static str, targets: TargetSet, pass: PassFilter, entry: EntryName) -> StageDesc {
    StageDesc { name, kind: StageKind::Draw, targets, select: Select { tags: LEVEL_TAGS, pass }, entry, ..StageDesc::default() }
}

/// Reach's level frame (see the module doc), compositing with `composite`
/// (a [`super::object_frame::reach_composite_stage`] id) over black, with
/// `layers` (each at its slot, in the order given) in place.
#[cfg(test)]
pub fn reach_level_frame(composite: ShaderId, layers: Vec<(ReachSlot, StageDesc)>) -> FrameDesc {
    level_frame(composite, layers, None)
}

/// [`reach_level_frame`] with `bloom`'s chain after the flares (stage 17,
/// `postprocess_player_view`), the composite reading its last level as a
/// third input ([`super::object_frame::reach_bloomed_composite_stage`]);
/// the chain's shaders registered with the frame.
pub fn reach_level_frame_with_bloom(composite: ShaderId, layers: Vec<(ReachSlot, StageDesc)>, bloom: &ReachBloomChain) -> FrameDesc {
    let mut frame = level_frame(composite, layers, Some(bloom));
    frame.shaders.extend(bloom.shaders.iter().cloned());
    frame
}

fn level_frame(composite: ShaderId, mut layers: Vec<(ReachSlot, StageDesc)>, bloom: Option<&ReachBloomChain>) -> FrameDesc {
    let depth = Some(TargetRef::Depth);
    let set = |color: Vec<TargetRef>, inputs: Vec<TargetRef>| TargetSet { color, depth, inputs };
    let mut take = |slot: ReachSlot| -> Vec<StageDesc> {
        let (here, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut layers).into_iter().partition(|(at, _)| *at == slot);
        layers = rest;
        here.into_iter().map(|(_, stage)| stage).collect()
    };
    let mut stages = vec![
        StageDesc {
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
            order: DrawOrder::FrontToBack,
            ..draw("z prepass", set(Vec::new(), Vec::new()), PassFilter::Opaque, Z_PREPASS)
        },
        StageDesc {
            clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
            ..draw("single pass", set(vec![TargetRef::Hdr, NORMAL_TARGET], Vec::new()), PassFilter::Opaque, SINGLE_PASS)
        },
        // The far instances' parts (the single-pass iterator draws them
        // with the structure, reach_tag_test 0x140809DC0); nothing selected
        // until a view hands it its set.
        StageDesc {
            select: Select { tags: DrawableTags(0), pass: PassFilter::Opaque },
            ..draw("single pass far", set(vec![TargetRef::Hdr, NORMAL_TARGET], Vec::new()), PassFilter::Opaque, SINGLE_PASS_FAR)
        },
    ];
    stages.extend(take(ReachSlot::SinglePass));
    stages.push(StageDesc {
        name: "clear albedo first",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![ALBEDO_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
        ..StageDesc::default()
    });
    // No clear: the normal target keeps what the single-pass stage wrote.
    // Objects stamp their stencil bit here (mode 16 at the object value).
    stages.push(StageDesc { stencil_reference: OBJECT_STENCIL_REFERENCE, ..draw("albedo", set(vec![ALBEDO_TARGET, NORMAL_TARGET], Vec::new()), PassFilter::Opaque, ALBEDO) });
    stages.extend(take(ReachSlot::Albedo));
    stages.push(StageDesc {
        name: "shadow mask",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![SHADOW_MASK_TARGET], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
        ..StageDesc::default()
    });
    stages.extend(take(ReachSlot::ShadowMask));
    stages.extend(take(ReachSlot::MaskApply));
    // The game's order (`DrawOrder::ClusterTwoPass`): an alpha-tested card's
    // lit pass shades its whole quad, and the surface behind, drawn after it,
    // takes those pixels back.
    stages.push(StageDesc {
        depth_read_only: true,
        order: DrawOrder::ClusterTwoPass,
        ..draw("static lighting", set(vec![TargetRef::Hdr], Vec::new()), PassFilter::Opaque, STATIC_LIGHTING)
    });
    stages.extend(take(ReachSlot::StaticLighting));
    stages.extend(take(ReachSlot::Lights));
    stages.extend(take(ReachSlot::Water));
    stages.extend(take(ReachSlot::Fog));
    stages.extend(take(ReachSlot::Transparents));
    let mut transparents = draw("transparents", set(vec![TargetRef::Hdr], Vec::new()), PassFilter::Transparent, TRANSPARENT);
    transparents.select.tags = TRANSPARENTS_SELECT;
    stages.push(StageDesc { depth_read_only: true, order: DrawOrder::BackToFront, ..transparents });
    stages.extend(take(ReachSlot::Particles));
    stages.extend(take(ReachSlot::Flares));
    let mut inputs = vec![TargetRef::Hdr, TargetRef::Depth];
    if let Some(bloom) = bloom {
        stages.extend(bloom.stages.iter().cloned());
        inputs.push(BLOOM_RESULT);
    }
    stages.push(StageDesc {
        name: "composite",
        kind: StageKind::FullScreen(composite),
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs },
        clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        state_override: Some(crate::app::model_preview::next::games::halo3::object_frame::composite_state()),
        ..StageDesc::default()
    });
    FrameDesc { targets: frame_targets(), stages, shaders: Vec::new() }
}

// ---------------------------------------------------------------------------
// Bloom (stage 17)

/// The level the composite adds: `aux_small2`.
pub const BLOOM_RESULT: TargetRef = BLOOM_SMALL2;

/// What Reach's bloom reads of the camera effects (`sub_140841B00` hands
/// its passes the curve's two scales and each level's colour × the
/// intensity): Reach's `highlight bloom{bloom point}` is the curve's
/// `scale.x`, `inherent bloom` its `scale.y` (1-reach-level.md section 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachBloomSettings {
    pub highlight: f32,
    pub inherent: f32,
    pub intensity: f32,
    /// Large, medium, small.
    pub colors: [[f32; 3]; 3],
    /// `m_auto_exposure_sensitivity`, the exposure surface's
    /// `ps_postprocess_scale.x` ([`exposure_shader`]).
    pub exposure_sensitivity: f32,
}

impl ReachBloomSettings {
    /// From the camera effects a view holds (Reach's chain, its palette
    /// bloom override by Reach's rule).
    pub fn from_camera_fx(values: &blam_sim::render::camera_fx_settings::CameraFxValues) -> Self {
        Self { highlight: values.bloom_point, inherent: values.bloom_inherent, intensity: values.bloom_intensity, colors: values.bloom_colors, exposure_sensitivity: values.exposure_sensitivity }
    }

    /// A level's colour × the intensity, as the passes take it.
    pub fn scaled(&self, level: usize) -> [f32; 4] {
        let c = self.colors[level.min(2)];
        [c[0] * self.intensity, c[1] * self.intensity, c[2] * self.intensity, 1.0]
    }
}

impl Default for ReachBloomSettings {
    /// `globals\defaults\default.camera_fx_settings`, as the GL preview's
    /// `reach::bloom` holds it: highlight 0.1, inherent 0, intensity 0.3,
    /// large black, medium 0.2406, small white.
    fn default() -> Self {
        Self { highlight: 0.1, inherent: 0.0, intensity: 0.3, colors: [[0.0; 3], [0.240_627_5; 3], [1.0; 3]], exposure_sensitivity: 0.4 }
    }
}

/// The bloom chain as full-screen stages and the shaders they name.
#[derive(Debug, Clone)]
pub struct ReachBloomChain {
    pub stages: Vec<StageDesc>,
    pub shaders: Vec<ShaderStage>,
}

/// The CPU twin of the curve pass (159 `downsample_2x2_block_bloom`, M
/// `0x14184DBB0`, the GL preview's pass 1): the averaged lit sample
/// saturated, × 8 (the target holds light three stops down), its luma `I`,
/// `c · (highlight · I + inherent)` with `I` in alpha, a quarter, at most 8.
#[cfg(test)]
pub fn bloom_curve(sample: [f32; 4], highlight: f32, inherent: f32) -> [f32; 4] {
    let c = [0, 1, 2].map(|i| sample[i].clamp(0.0, 1.0) * 8.0);
    let intensity = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
    let k = highlight * intensity + inherent;
    [(c[0] * k * 0.25).min(8.0), (c[1] * k * 0.25).min(8.0), (c[2] * k * 0.25).min(8.0), (intensity * 0.25).min(8.0)]
}

/// The passes' shared WGSL: input 0 (and 1) read by texel with clamping, a
/// bilinear sample at a D3D texture coordinate (origin top left, as wgpu's
/// pixels; the game samples every level linear and clamped).
const BLOOM_HEADER: &str = r#"
@group(0) @binding(0) var input0: texture_2d<f32>;

fn bilinear0(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input0));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(input0, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(input0, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(input0, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(input0, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

fn texel0() -> vec2<f32> {
    return vec2<f32>(1.0) / vec2<f32>(textureDimensions(input0));
}
"#;

const BLOOM_SECOND_INPUT: &str = r#"
@group(0) @binding(1) var input1: texture_2d<f32>;

fn bilinear1(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input1));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(input1, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(input1, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(input1, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(input1, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
"#;

/// `x` as a WGSL float literal that reads back the same `f32`.
fn wgsl_float(x: f32) -> String {
    if x.is_finite() { format!("{x:?}") } else { "0.0".to_owned() }
}

fn wgsl_vec4(v: [f32; 4]) -> String {
    format!("vec4<f32>({}, {}, {}, {})", wgsl_float(v[0]), wgsl_float(v[1]), wgsl_float(v[2]), wgsl_float(v[3]))
}

/// One pass of the chain into a target of `size`: its fragment body after
/// the header (`uv` is the pixel's texture coordinate in the target).
fn bloom_shader(label: &'static str, size: [u32; 2], second: bool, body: &str) -> ShaderStage {
    let source = format!(
        "{BLOOM_HEADER}{second}\n@fragment\nfn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{\n    let uv = frag.xy / vec2<f32>({w}, {h});\n{body}\n}}\n",
        second = if second { BLOOM_SECOND_INPUT } else { "" },
        w = wgsl_float(size[0] as f32),
        h = wgsl_float(size[1] as f32),
    );
    ShaderStage { label, source: StageSource::Wgsl(Arc::from(source)), entry: "fs_main".to_owned() }
}

/// 29 `downsample_2x2` into `accum_LDR_temp`, 159's curve into
/// `aux_bloom_tmp` (¼) and 51 `copy` into `aux_small`, folded into one
/// pass: the quarter-size level's texel `q` is the curve of the 4×4 block
/// of the lit target its two bilinear halvings average, and `aux_small`
/// samples that level bilinearly at its own texture coordinate.
fn curve_shader(settings: &ReachBloomSettings) -> ShaderStage {
    let body = format!(
        r#"    let size = vec2<i32>(textureDimensions(input0));
    let quarter = max(size / vec2<i32>(4), vec2<i32>(1));
    let p = uv * vec2<f32>(quarter) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let q = vec2<i32>(base);
    let a = curve_at(q, quarter, size);
    let b = curve_at(q + vec2<i32>(1, 0), quarter, size);
    let c = curve_at(q + vec2<i32>(0, 1), quarter, size);
    let d = curve_at(q + vec2<i32>(1, 1), quarter, size);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}}

fn curve_at(q: vec2<i32>, quarter: vec2<i32>, size: vec2<i32>) -> vec4<f32> {{
    let at = clamp(q, vec2<i32>(0), quarter - vec2<i32>(1)) * 4;
    var sum = vec4<f32>(0.0);
    for (var y = 0; y < 4; y++) {{
        for (var x = 0; x < 4; x++) {{
            sum += textureLoad(input0, clamp(at + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1)), 0);
        }}
    }}
    let s = clamp(sum / 16.0, vec4<f32>(0.0), vec4<f32>(1.0));
    let c = s.rgb * 8.0;
    let intensity = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    let bloom = c * ({highlight} * intensity + {inherent});
    return min(vec4<f32>(bloom, intensity) * 0.25, vec4<f32>(8.0));"#,
        highlight = wgsl_float(settings.highlight),
        inherent = wgsl_float(settings.inherent),
    );
    bloom_shader("reach bloom curve", BLOOM_SMALL_SIZE, false, &body)
}

/// 49 `downsample_4x4_gaussian`: sixteen bilinear taps at ±1 and ±3
/// source texels (an 8×8 box), × 8, `min(a/4, 8)/32`.
fn gaussian_shader(size: [u32; 2]) -> ShaderStage {
    let body = r#"    let t = texel0();
    var a = vec4<f32>(1e-8);
    for (var y = -3; y <= 3; y += 2) {
        for (var x = -3; x <= 3; x += 2) {
            a += bilinear0(uv + vec2<f32>(f32(x), f32(y)) * t) * 8.0;
        }
    }
    return min(a * 0.25, vec4<f32>(8.0)) * 0.03125;"#;
    bloom_shader("reach bloom gaussian", size, false, body)
}

/// 11 `blur_11_horizontal` (`gaussian_blur_fixed`'s first pass): five
/// bilinear taps across at −4.1, −2.3, −0.5, 1.3, 3.1 texels and half a
/// texel down (the kit's `offset[5]`, D3D's y), weights 10, 120, 252, 120,
/// 10 over 512, × 8, `min(4c, 8)/32`.
fn horizontal_shader(size: [u32; 2]) -> ShaderStage {
    let body = r#"    let t = texel0();
    let a = 80.0 * bilinear0(uv + vec2<f32>(-4.1, 0.5) * t) + 960.0 * bilinear0(uv + vec2<f32>(-2.3, 0.5) * t)
        + 2016.0 * bilinear0(uv + vec2<f32>(-0.5, 0.5) * t) + 960.0 * bilinear0(uv + vec2<f32>(1.3, 0.5) * t)
        + 80.0 * bilinear0(uv + vec2<f32>(3.1, 0.5) * t);
    return min(a * 0.0078125, vec4<f32>(8.0)) * 0.03125;"#;
    bloom_shader("reach bloom across", size, false, body)
}

/// 34 `kernel_5` (the second pass): five bilinear taps down at −4.1, −2.3,
/// −0.5, 1.3, 3.1 texels and half a texel right, the same weights, × 8,
/// × `scale`, `min(4c, 8)/32`.
fn kernel5_shader(size: [u32; 2], scale: [f32; 4]) -> ShaderStage {
    let body = format!(
        r#"    let t = texel0();
    let a = 8.0 * (0.01953125 * bilinear0(uv + vec2<f32>(0.5, -4.1) * t) + 0.234375 * bilinear0(uv + vec2<f32>(0.5, -2.3) * t)
        + 0.4921875 * bilinear0(uv + vec2<f32>(0.5, -0.5) * t) + 0.234375 * bilinear0(uv + vec2<f32>(0.5, 1.3) * t)
        + 0.01953125 * bilinear0(uv + vec2<f32>(0.5, 3.1) * t));
    return min(a * {scale} * 4.0, vec4<f32>(8.0)) * 0.03125;"#,
        scale = wgsl_vec4(scale),
    );
    bloom_shader("reach bloom down", size, false, &body)
}

/// 66 `bloom_add_alpha1`: `scale · 8·original + 8·added`, alpha 1,
/// `min(4c, 8)/32`.
fn add_alpha1_shader(size: [u32; 2], scale: [f32; 4]) -> ShaderStage {
    let body = format!(
        r#"    let rgb = {scale}.rgb * 8.0 * bilinear0(uv).rgb + 8.0 * bilinear1(uv).rgb;
    return min(vec4<f32>(rgb, 1.0) * 4.0, vec4<f32>(8.0)) / 32.0;"#,
        scale = wgsl_vec4(scale),
    );
    bloom_shader("reach bloom add alpha1", size, true, &body)
}

/// 10 `add` as MCC runs it (the GL preview's pass 7): `scale · 8·original
/// · 8·added.a + 8·added`, alpha `32·added.a`, `min(·, 8)/32`.
fn add_shader(size: [u32; 2], scale: [f32; 4]) -> ShaderStage {
    let body = format!(
        r#"    let b = bilinear1(uv);
    let rgb = {scale}.rgb * 8.0 * bilinear0(uv).rgb * (8.0 * b.a) + 8.0 * b.rgb;
    return min(vec4<f32>(rgb * 4.0, b.a * 32.0), vec4<f32>(8.0)) * 0.03125;"#,
        scale = wgsl_vec4(scale),
    );
    bloom_shader("reach bloom add", size, true, &body)
}

/// Reach's `shaders\default_bitmaps\bitmaps\auto_exposure_weight` (18 × 10,
/// green, rows top down): rasterizer_globals default bitmap 7, which MCC
/// Reach binds as the exposure surface's weights (Sapien `sub_140B4FE10`).
/// Halo 3's bitmap of the same name differs by a few levels, most in its
/// outer columns.
#[rustfmt::skip]
pub const REACH_EXPOSURE_WEIGHTS: [u8; 180] = [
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

/// 35 `exposure_downsample` (`c_screen_postprocess::downsample_generate`,
/// X360 0x82696240: right after the two 49 downsamples into `aux_tiny` and
/// `aux_mini`, before the mini is blurred), into the 1 × 1 exposure
/// surface at the mini's centre: the kit's `exposure_downsample.hlsl`, 4 × 8
/// bilinear taps at odd texel offsets x −3…3, y −7…7, each weighted by the
/// `auto_exposure_weight` bitmap's green at the same coordinate
/// ([`REACH_EXPOSURE_WEIGHTS`]: MCC Reach Sapien `sub_140B4FE10` binds
/// rasterizer_globals default bitmap 7, Reach's own, on sampler 1, clamped,
/// bilinear; it is not Halo 3's); each
/// tap's intensity is its alpha × 32/4 ("to match Xenon tex2D data", the
/// one difference from Halo 3's); the weighted mean of `log2(0.00001 + i)`
/// and `log2(0.00001 +` the weighted mean of `i)` mixed by `sensitivity`
/// (`ps_postprocess_scale.x`, `c_camera_fx_values` +268). The meter reads
/// red back ([`super::super::halo3::camera_fx::ExposureMeter`], the same
/// `calculate_new_value`: X360 0x82732F20).
///
/// The scene's targets hold the picture bottom row first (the renderer's
/// y = −y), so the mini's row 0 is the screen's bottom, where D3D's
/// texture coordinate 0 (and the weight bitmap's row 0) is the top: the
/// weights are read at `1 − v`, pairing each bitmap row with the screen
/// row MCC pairs it with.
pub fn exposure_shader(sensitivity: f32) -> ShaderStage {
    use std::fmt::Write as _;
    let mut weights = String::new();
    for (i, w) in REACH_EXPOSURE_WEIGHTS.iter().enumerate() {
        if i > 0 {
            weights.push(',');
        }
        let _ = write!(weights, "{w}.0");
    }
    let body = format!(
        r#"    let n = vec2<f32>({w}, {h});
    var average = vec3<f32>(0.0);
    for (var x = -3; x <= 3; x += 2) {{
        for (var y = -7; y <= 7; y += 2) {{
            let at = vec2<f32>(0.5) + vec2<f32>(f32(x), f32(y)) / n;
            // The bitmap's rows run top down, the mini's bottom up.
            let weight = weight_at(vec2<f32>(at.x, 1.0 - at.y));
            let intensity = bilinear0(at).a * (32.0 / 4.0);
            average += weight * vec3<f32>(log2(0.00001 + intensity), intensity, 1.0);
        }}
    }}
    let mean = average.xy / average.z;
    let log_of_mean = log2(0.00001 + mean.y);
    let s = {sensitivity};
    return vec4<f32>(log_of_mean * s + mean.x * (1.0 - s), 0.0, 0.0, 1.0);
}}

var<private> weights: array<f32, 180> = array<f32, 180>({weights});
fn weight_texel(i: vec2<i32>) -> f32 {{
    let c = clamp(i, vec2<i32>(0), vec2<i32>(17, 9));
    return weights[c.x + c.y * 18] / 255.0;
}}
// The 18 x 10 weight texture read bilinearly at `uv`, clamped.
fn weight_at(uv: vec2<f32>) -> f32 {{
    let b = uv * vec2<f32>(18.0, 10.0) - vec2<f32>(0.5);
    let i = vec2<i32>(floor(b));
    let f = b - floor(b);
    let top = mix(weight_texel(i), weight_texel(i + vec2<i32>(1, 0)), f.x);
    let bottom = mix(weight_texel(i + vec2<i32>(0, 1)), weight_texel(i + vec2<i32>(1, 1)), f.x);
    return mix(top, bottom, f.y);"#,
        w = wgsl_float(BLOOM_MINI_SIZE[0] as f32),
        h = wgsl_float(BLOOM_MINI_SIZE[1] as f32),
        sensitivity = wgsl_float(sensitivity),
    );
    bloom_shader("reach exposure", [1, 1], false, &body)
}

/// Reach's bloom (`postprocess_player_view` M `0x1408428C0`, `sub_140841B00`,
/// as the GL preview's `reach::bloom::ReachBloom::build` orders it, on the
/// high resolution path): the curve into `aux_small`; two 4×4 gaussians
/// down to `aux_tiny` and `aux_mini`; `mini` blurred (`gaussian_blur_fixed`
/// through `mini2`) scaled by the large colour; `tiny2` = `tiny` × the
/// medium colour + `mini` (66); `tiny2` blurred through `tiny`; `small2` =
/// `small` × the small colour × `tiny2` + `tiny2` (10); `small2` blurred
/// through `small`. The composite adds `small2` ([`BLOOM_RESULT`]).
pub fn reach_bloom_chain(settings: &ReachBloomSettings) -> ReachBloomChain {
    let ones = [1.0; 4];
    let passes: Vec<(&'static str, ShaderStage, TargetRef, Vec<TargetRef>)> = vec![
        ("reach bloom curve", curve_shader(settings), BLOOM_SMALL, vec![TargetRef::Hdr]),
        ("reach bloom tiny", gaussian_shader(BLOOM_TINY_SIZE), BLOOM_TINY, vec![BLOOM_SMALL]),
        ("reach bloom mini", gaussian_shader(BLOOM_MINI_SIZE), BLOOM_MINI, vec![BLOOM_TINY]),
        ("reach exposure", exposure_shader(settings.exposure_sensitivity), EXPOSURE_TARGET, vec![BLOOM_MINI]),
        ("reach bloom large across", horizontal_shader(BLOOM_MINI_SIZE), BLOOM_MINI2, vec![BLOOM_MINI]),
        ("reach bloom large down", kernel5_shader(BLOOM_MINI_SIZE, settings.scaled(0)), BLOOM_MINI, vec![BLOOM_MINI2]),
        ("reach bloom medium add", add_alpha1_shader(BLOOM_TINY_SIZE, settings.scaled(1)), BLOOM_TINY2, vec![BLOOM_TINY, BLOOM_MINI]),
        ("reach bloom medium across", horizontal_shader(BLOOM_TINY_SIZE), BLOOM_TINY, vec![BLOOM_TINY2]),
        ("reach bloom medium down", kernel5_shader(BLOOM_TINY_SIZE, ones), BLOOM_TINY2, vec![BLOOM_TINY]),
        ("reach bloom small add", add_shader(BLOOM_SMALL_SIZE, settings.scaled(2)), BLOOM_SMALL2, vec![BLOOM_SMALL, BLOOM_TINY2]),
        ("reach bloom small across", horizontal_shader(BLOOM_SMALL_SIZE), BLOOM_SMALL, vec![BLOOM_SMALL2]),
        ("reach bloom small down", kernel5_shader(BLOOM_SMALL_SIZE, ones), BLOOM_SMALL2, vec![BLOOM_SMALL]),
    ];
    let mut chain = ReachBloomChain { stages: Vec::with_capacity(passes.len()), shaders: Vec::new() };
    for (name, shader, color, inputs) in passes {
        chain.stages.push(StageDesc {
            name,
            kind: StageKind::FullScreen(shader.id()),
            targets: TargetSet { color: vec![color], depth: None, inputs },
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        });
        if !chain.shaders.iter().any(|known| known.id() == shader.id()) {
            chain.shaders.push(shader);
        }
    }
    chain
}

/// `sub_1407C4D90 || sub_1407C4E10` (the GL preview's
/// `reach::bloom::high_resolution`): a frame large enough that the small
/// surfaces take their fixed sizes — above 720 lines in landscape, above
/// 1152 columns in portrait.
pub fn bloom_high_resolution([width, height]: [u32; 2]) -> bool {
    if width > height { height > 720 } else { width > 1152 }
}

/// The GL preview's `divided`: `floor(side / divisor + 0.5)`, at least 1 (as
/// [`TargetDesc::divided`] rounds).
fn bloom_divided(frame: [u32; 2], divisor: f32) -> [u32; 2] {
    frame.map(|side| ((side as f32 / divisor + 0.5).floor() as u32).max(1))
}

/// `sub_140848A60`'s sizes at `frame` (`reach::bloom::surface_sizes`):
/// `accum_LDR_temp` (½), then `aux_small`, `aux_tiny` and `aux_mini` — fixed
/// on the high resolution path, else ¼, 1/16 and 1/64 of the frame.
pub fn bloom_surface_sizes(frame: [u32; 2]) -> [[u32; 2]; 4] {
    let temp = bloom_divided(frame, 2.0);
    if bloom_high_resolution(frame) {
        [temp, BLOOM_SMALL_SIZE, BLOOM_TINY_SIZE, BLOOM_MINI_SIZE]
    } else {
        [temp, bloom_divided(frame, 4.0), bloom_divided(frame, 16.0), bloom_divided(frame, 64.0)]
    }
}

/// 29 `downsample_2x2` into `accum_LDR_temp` (the GL preview's pass 0): the
/// lit target sampled bilinearly at the temp texel's centre, alpha 1.
fn downsample_shader(size: [u32; 2]) -> ShaderStage {
    bloom_shader("reach bloom downsample", size, false, "    return vec4<f32>(bilinear0(uv).rgb, 1.0);")
}

/// 159 `downsample_2x2_block_bloom` straight into `aux_small` (the low
/// resolution path, the GL preview's pass 1 over `accum_LDR_temp`): the temp
/// sampled bilinearly at the small texel's centre, saturated, then
/// [`bloom_curve`].
fn low_curve_shader(size: [u32; 2], settings: &ReachBloomSettings) -> ShaderStage {
    let body = format!(
        r#"    let s = clamp(bilinear0(uv), vec4<f32>(0.0), vec4<f32>(1.0));
    let c = s.rgb * 8.0;
    let intensity = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    let bloom = c * ({highlight} * intensity + {inherent});
    return min(vec4<f32>(bloom, intensity) * 0.25, vec4<f32>(8.0));"#,
        highlight = wgsl_float(settings.highlight),
        inherent = wgsl_float(settings.inherent),
    );
    bloom_shader("reach bloom low curve", size, false, &body)
}

/// The bloom levels' targets for a frame of `frame` ([`bloom_surface_sizes`]),
/// in [`BLOOM_SMALL`]..=[`BLOOM_MINI2`] order, then `accum_LDR_temp` (which
/// only the low resolution path draws into; a 1×1 stand-in on the high).
pub fn bloom_targets_at(frame: [u32; 2]) -> Vec<TargetDesc> {
    let bloom = |name, size| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: Some(size) };
    let [temp, small, tiny, mini] = bloom_surface_sizes(frame);
    let temp = if bloom_high_resolution(frame) { [1, 1] } else { temp };
    vec![
        bloom("aux_small", small),
        bloom("aux_small2", small),
        bloom("aux_tiny", tiny),
        bloom("aux_tiny2", tiny),
        bloom("aux_mini", mini),
        bloom("aux_mini2", mini),
        bloom("accum_LDR_temp", temp),
    ]
}

/// [`reach_bloom_chain`] for a frame of `frame`: on the high resolution path
/// that chain itself; below it, the GL preview's low path
/// (`ReachBloom::build`'s `else`): the lit target halved into `temp`
/// (`accum_LDR_temp`), the curve from there straight into `aux_small` (no
/// `aux_bloom_tmp`, no copy), then the same gaussians, blurs and adds at the
/// levels' divided sizes.
pub fn reach_bloom_chain_at(settings: &ReachBloomSettings, frame: [u32; 2], temp: TargetRef) -> ReachBloomChain {
    if bloom_high_resolution(frame) {
        return reach_bloom_chain(settings);
    }
    let ones = [1.0; 4];
    let [temp_size, small, tiny, mini] = bloom_surface_sizes(frame);
    let passes: Vec<(&'static str, ShaderStage, TargetRef, Vec<TargetRef>)> = vec![
        ("reach bloom downsample", downsample_shader(temp_size), temp, vec![TargetRef::Hdr]),
        ("reach bloom curve", low_curve_shader(small, settings), BLOOM_SMALL, vec![temp]),
        ("reach bloom tiny", gaussian_shader(tiny), BLOOM_TINY, vec![BLOOM_SMALL]),
        ("reach bloom mini", gaussian_shader(mini), BLOOM_MINI, vec![BLOOM_TINY]),
        ("reach bloom large across", horizontal_shader(mini), BLOOM_MINI2, vec![BLOOM_MINI]),
        ("reach bloom large down", kernel5_shader(mini, settings.scaled(0)), BLOOM_MINI, vec![BLOOM_MINI2]),
        ("reach bloom medium add", add_alpha1_shader(tiny, settings.scaled(1)), BLOOM_TINY2, vec![BLOOM_TINY, BLOOM_MINI]),
        ("reach bloom medium across", horizontal_shader(tiny), BLOOM_TINY, vec![BLOOM_TINY2]),
        ("reach bloom medium down", kernel5_shader(tiny, ones), BLOOM_TINY2, vec![BLOOM_TINY]),
        ("reach bloom small add", add_shader(small, settings.scaled(2)), BLOOM_SMALL2, vec![BLOOM_SMALL, BLOOM_TINY2]),
        ("reach bloom small across", horizontal_shader(small), BLOOM_SMALL, vec![BLOOM_SMALL2]),
        ("reach bloom small down", kernel5_shader(small, ones), BLOOM_SMALL2, vec![BLOOM_SMALL]),
    ];
    let mut chain = ReachBloomChain { stages: Vec::with_capacity(passes.len()), shaders: Vec::new() };
    for (name, shader, color, inputs) in passes {
        chain.stages.push(StageDesc {
            name,
            kind: StageKind::FullScreen(shader.id()),
            targets: TargetSet { color: vec![color], depth: None, inputs },
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            ..StageDesc::default()
        });
        if !chain.shaders.iter().any(|known| known.id() == shader.id()) {
            chain.shaders.push(shader);
        }
    }
    chain
}

/// The names of the bloom chain's stages (a gate's probe removes them).
pub fn is_bloom_stage(name: &str) -> bool {
    name.starts_with("reach bloom ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_stages::TargetFormats;

    fn names(frame: &FrameDesc) -> Vec<&'static str> {
        frame.stages.iter().map(|stage| stage.name).collect()
    }

    /// CAVE-SUN: Reach's exposure surface weights the lower screen as MCC's
    /// does (its bitmap's heavy rows 5–8 are the lower screen in D3D, and
    /// the scene's targets hold the bottom row first): a mini bright in its
    /// bottom half meters brighter than one bright in its top half. With
    /// the weights read at `v`, as before, the order flipped, and the cave
    /// of Sapien 458 (bright sunlit floor at the bottom) settled 0.15 stop
    /// higher. The control: the bitmap's lower rows outweigh its upper.
    #[test]
    fn reach_exposure_surface_weights_the_lower_screen() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        let lower: u32 = REACH_EXPOSURE_WEIGHTS[90..].iter().map(|&w| u32::from(w)).sum();
        let upper: u32 = REACH_EXPOSURE_WEIGHTS[..90].iter().map(|&w| u32::from(w)).sum();
        assert!(lower > upper, "control: the bitmap's lower rows weigh more ({lower} against {upper})");
        let Some(gpu) = blam_render::harness::device::gpu_for("reach_exposure_surface_weights_the_lower_screen") else { return };
        let stage = exposure_shader(0.4);
        let StageSource::Wgsl(fs) = &stage.source else { panic!("wgsl") };
        let meter = |alpha: &dyn Fn(u32) -> f32| crate::app::model_preview::next::games::halo3::camera_fx::meter_mini(gpu, fs, None, BLOOM_MINI_SIZE, alpha);
        let bottom = meter(&|row| if row < 6 { 1.0 } else { 0.01 });
        let top = meter(&|row| if row >= 5 { 1.0 } else { 0.01 });
        println!("bottom bright {bottom}, top bright {top}");
        assert!(bottom > top + 0.1, "the lower screen weighs more: bottom-bright {bottom} against top-bright {top}");
    }

    /// CAVE-SUN: Reach's exposure weights are Reach's own
    /// `auto_exposure_weight` bitmap (green), rasterizer_globals default
    /// bitmap 7, the one MCC Reach Sapien `sub_140B4FE10` binds. The
    /// control: Halo 3's bitmap, which the stage used before, differs.
    #[test]
    fn reach_exposure_weights_are_reachs_own_bitmap() {
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let globals = tags.join("globals/rasterizer_globals.rasterizer_globals");
        let file = tags.join("shaders/default_bitmaps/bitmaps/auto_exposure_weight.bitmap");
        if !file.exists() || !globals.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let globals = blam_tags::TagFile::read(&globals).expect("rasterizer_globals reads");
        let bound = globals.root().field_path("default bitmaps[7]/default bitmaps").and_then(|f| f.value()).map(|v| format!("{v:?}")).unwrap_or_default();
        assert!(bound.contains("auto_exposure_weight"), "default bitmap 7 is the weight bitmap: {bound}");
        let tag = blam_tags::TagFile::read(&file).expect("the bitmap reads");
        let bitmap = blam_tags::bitmap::Bitmap::new(&tag).expect("a bitmap");
        let image = bitmap.image(0).expect("one image");
        assert_eq!((image.width(), image.height()), (18, 10));
        let rgba = blam_tags::bitmap::decode::decode_to_rgba8(image.format().expect("a format"), 18, 10, image.pixel_bytes().expect("pixels"), bitmap.p8_palette())
            .expect("decodes");
        let green: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[1]).collect();
        assert_eq!(green, REACH_EXPOSURE_WEIGHTS.to_vec());
        assert_ne!(green, crate::app::model_preview::next::games::halo3::camera_fx::EXPOSURE_WEIGHTS.to_vec(), "control: Halo 3's weights differ");
    }

    /// The game's order: prepass, single pass before albedo (4 before 5),
    /// the mask cleared before static lighting, transparents far to near,
    /// the composite last reading the accumulation and depth.
    #[test]
    fn the_table_follows_the_games_order() {
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        assert_eq!(
            names(&frame),
            ["z prepass", "single pass", "single pass far", "clear albedo first", "albedo", "shadow mask", "static lighting", "transparents", "composite"]
        );
        let stage = |name: &str| frame.stages.iter().find(|stage| stage.name == name).unwrap();
        assert_eq!(stage("single pass").entry, SINGLE_PASS);
        assert_eq!(stage("albedo").targets.color, [ALBEDO_TARGET, NORMAL_TARGET]);
        assert!(stage("albedo").clear.is_none(), "the normal target keeps the single-pass stage's");
        assert!(stage("static lighting").depth_read_only && stage("transparents").depth_read_only);
        assert!(!stage("albedo").depth_read_only, "albedo lays depth");
        assert_eq!(stage("transparents").order, DrawOrder::BackToFront);
        assert_eq!(stage("composite").targets.inputs, [TargetRef::Hdr, TargetRef::Depth]);
    }

    /// A layer lands after its stage and before the next; layers of one slot
    /// keep their order; the control, a layer at another slot, lands
    /// elsewhere.
    #[test]
    fn layers_land_at_their_slots() {
        let layer = |name| StageDesc { name, ..StageDesc::default() };
        let frame = reach_level_frame(
            ShaderId(3),
            vec![(ReachSlot::Water, layer("water")), (ReachSlot::Albedo, layer("decals")), (ReachSlot::Albedo, layer("decals 2")), (ReachSlot::SinglePass, layer("decorators"))],
        );
        let at = |name| names(&frame).iter().position(|known| *known == name).unwrap();
        assert!(at("single pass") < at("decorators") && at("decorators") < at("albedo"));
        assert!(at("albedo") < at("decals") && at("decals") < at("decals 2") && at("decals 2") < at("shadow mask"));
        assert!(at("static lighting") < at("water") && at("water") < at("transparents"));
    }

    /// The targets' formats are the game's (albedo RGBA8, normal
    /// R10G10B10A2), each its own texture, the fog table its own size.
    #[test]
    fn targets_are_the_games_formats() {
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        let formats = TargetFormats::scene(&frame);
        assert_eq!(formats.of(ALBEDO_TARGET), Some(wgpu::TextureFormat::Rgba8Unorm));
        assert_eq!(formats.of(NORMAL_TARGET), Some(wgpu::TextureFormat::Rgb10a2Unorm));
        assert_eq!(frame.target_size(4, [800, 600]), Some([FOG_TABLE_SIDE; 2]));
        assert_eq!(frame.target_size(0, [800, 600]), Some([800, 600]));
        let ordinals = frame.target_ordinals([800, 600]);
        assert_ne!(ordinals[0], ordinals[2], "albedo and the mask share a format but not a texture");
    }

    /// The stencil as Reach runs it, simulated with the modes' states: an
    /// object's albedo (mode 16 at the object value) sets bit 5, and the
    /// decal system's test (mode 10, and Halo 3's decal stencil B-8's layer
    /// draws with: equal on bit 5 at reference 0) then fails on the object
    /// and passes on the structure. The control: with no object stamp, the
    /// decal passes on the object's pixel too.
    #[test]
    fn objects_keep_decals_off_by_their_stencil_bit() {
        fn passes(key: StencilKey, reference: u32, stored: u32) -> bool {
            let s = key.state();
            let (r, v) = (reference & s.read_mask, stored & s.read_mask);
            match s.front.compare {
                wgpu::CompareFunction::Always => true,
                wgpu::CompareFunction::Equal => r == v,
                wgpu::CompareFunction::NotEqual => r != v,
                wgpu::CompareFunction::Greater => r > v,
                other => panic!("{other:?}"),
            }
        }
        fn write(key: StencilKey, reference: u32, stored: u32) -> u32 {
            let s = key.state();
            match s.front.pass_op {
                wgpu::StencilOperation::Replace => (stored & !s.write_mask) | (reference & s.write_mask),
                _ => stored,
            }
        }
        let object = reach_stencil_mode(16);
        assert!(passes(object, OBJECT_STENCIL_REFERENCE, 0));
        let stamped = write(object, OBJECT_STENCIL_REFERENCE, 0);
        assert_eq!(stamped, 0x20);
        let decals = reach_stencil_mode(10);
        assert!(!passes(decals, 0x20, stamped), "a decal on the object");
        assert!(passes(decals, 0x20, 0), "a decal on the structure");
        // B-8's Halo 3 decal stencil: equal, read 0x20, reference 0.
        let face = wgpu::StencilFaceState { compare: wgpu::CompareFunction::Equal, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op: wgpu::StencilOperation::Keep };
        let halo3 = StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 32, write_mask: 0 });
        assert!(!passes(halo3, 0, stamped) && passes(halo3, 0, 0), "Halo 3's decal test agrees with mode 10");
        assert!(passes(decals, 0x20, write(StencilKey::NONE, OBJECT_STENCIL_REFERENCE, 0)), "control: no stamp, the decal lands");
        assert!(passes(reach_stencil_mode(31), OBJECT_DECAL_STENCIL_REFERENCE, stamped), "object decals land on the object");
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        assert_eq!(frame.stages.iter().find(|s| s.name == "albedo").map(|s| s.stencil_reference), Some(OBJECT_STENCIL_REFERENCE));
    }

    /// The chain in the game's order (`ReachBloom::build`): each pass's
    /// target and inputs, every level its own texture of its fixed size, the
    /// composite reading the last level; every shader parses and validates
    /// as WGSL. Controls: other curve scales make another curve shader, an
    /// intensity of 0 other level shaders, and the frame without bloom has
    /// no bloom stage and a two-input composite.
    #[test]
    fn the_bloom_chain_follows_the_games_order() {
        let settings = ReachBloomSettings::default();
        let chain = reach_bloom_chain(&settings);
        let frame = reach_level_frame_with_bloom(ShaderId(3), Vec::new(), &chain);
        let at = |name: &str| frame.stages.iter().position(|s| s.name == name).unwrap_or_else(|| panic!("{name}"));
        let order = [
            "reach bloom curve",
            "reach bloom tiny",
            "reach bloom mini",
            "reach bloom large across",
            "reach bloom large down",
            "reach bloom medium add",
            "reach bloom medium across",
            "reach bloom medium down",
            "reach bloom small add",
            "reach bloom small across",
            "reach bloom small down",
        ];
        for pair in order.windows(2) {
            assert!(at(pair[0]) < at(pair[1]), "{pair:?}");
        }
        assert!(at("transparents") < at("reach bloom curve") && at("reach bloom small down") < at("composite"));
        let stage = |name: &str| &frame.stages[at(name)];
        assert_eq!(stage("reach bloom curve").targets.inputs, [TargetRef::Hdr]);
        assert_eq!(stage("reach bloom medium add").targets.inputs, [BLOOM_TINY, BLOOM_MINI]);
        assert_eq!(stage("reach bloom small add").targets.inputs, [BLOOM_SMALL, BLOOM_TINY2]);
        assert_eq!(stage("reach bloom small down").targets.color, [BLOOM_RESULT]);
        assert_eq!(stage("composite").targets.inputs, [TargetRef::Hdr, TargetRef::Depth, BLOOM_RESULT]);
        for stage in &chain.stages {
            assert!(!stage.targets.inputs.contains(&stage.targets.color[0]), "{} reads what it writes", stage.name);
        }
        let index = |t: TargetRef| match t {
            TargetRef::Frame(i) => i,
            _ => unreachable!(),
        };
        assert_eq!(frame.target_size(index(BLOOM_SMALL2), [1920, 1080]), Some(BLOOM_SMALL_SIZE));
        assert_eq!(frame.target_size(index(BLOOM_MINI), [640, 360]), Some(BLOOM_MINI_SIZE));
        let ordinals = frame.target_ordinals([1920, 1080]);
        assert_ne!(ordinals[index(BLOOM_SMALL) as usize], ordinals[index(BLOOM_SMALL2) as usize], "a level and its second are two textures");
        for shader in &chain.shaders {
            let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {e}\n{source}", shader.label));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", shader.label));
        }
        let shader_of = |s: &StageDesc| match s.kind {
            StageKind::FullScreen(id) => id,
            _ => panic!("{} is not full screen", s.name),
        };
        let other = reach_bloom_chain(&ReachBloomSettings { highlight: 0.5, ..settings });
        assert_ne!(shader_of(&other.stages[0]), shader_of(&chain.stages[0]), "another curve is another shader");
        let dark = reach_bloom_chain(&ReachBloomSettings { intensity: 0.0, ..settings });
        // By name: the exposure pass moved the levels along the chain.
        let small_add = |chain: &ReachBloomChain| shader_of(chain.stages.iter().find(|stage| stage.name == "reach bloom small add").expect("the small add"));
        assert_ne!(small_add(&dark), small_add(&chain), "the intensity reaches the small level");
        let bare = reach_level_frame(ShaderId(3), Vec::new());
        assert!(bare.stages.iter().all(|s| !is_bloom_stage(s.name)));
        assert_eq!(bare.stages.last().map(|s| s.targets.inputs.len()), Some(2));
    }

    /// Below 720 lines the chain takes the GL preview's low path: the frame
    /// halved into the temp, the curve from there into `aux_small`, every
    /// level the frame divided (GL `surface_sizes([1000, 700])`: ½ 500×350,
    /// ¼ 250×175, 1/16 63×44, 1/64 16×11), every shader valid WGSL. The
    /// control: a frame above 720 lines is the fixed chain, unchanged.
    #[test]
    fn a_small_frame_takes_the_low_resolution_bloom() {
        let temp = TargetRef::Frame(11);
        let settings = ReachBloomSettings::default();
        assert_eq!(bloom_surface_sizes([1000, 700]), [[500, 350], [250, 175], [63, 44], [16, 11]]);
        assert_eq!(bloom_surface_sizes([1920, 1080]), [[960, 540], BLOOM_SMALL_SIZE, BLOOM_TINY_SIZE, BLOOM_MINI_SIZE]);
        assert!(!bloom_high_resolution([1280, 720]) && bloom_high_resolution([1000, 760]) && bloom_high_resolution([1200, 1300]));
        let low = reach_bloom_chain_at(&settings, [1000, 700], temp);
        let names: Vec<_> = low.stages.iter().map(|s| s.name).collect();
        assert_eq!(names[..3], ["reach bloom downsample", "reach bloom curve", "reach bloom tiny"]);
        assert_eq!(low.stages.len(), 12);
        assert_eq!(low.stages[0].targets.inputs, [TargetRef::Hdr]);
        assert_eq!(low.stages[0].targets.color, [temp]);
        assert_eq!(low.stages[1].targets.inputs, [temp]);
        assert_eq!(low.stages[11].targets.color, [BLOOM_RESULT]);
        assert!(low.stages.iter().all(|s| is_bloom_stage(s.name)));
        for shader in &low.shaders {
            let StageSource::Wgsl(source) = &shader.source else { panic!("wgsl") };
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}: {e}\n{source}", shader.label));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", shader.label));
        }
        let targets = bloom_targets_at([1000, 700]);
        assert_eq!(targets.iter().map(|t| t.size).collect::<Vec<_>>(), [Some([250, 175]), Some([250, 175]), Some([63, 44]), Some([63, 44]), Some([16, 11]), Some([16, 11]), Some([500, 350])]);
        let high = reach_bloom_chain_at(&settings, [1000, 760], temp);
        let fixed = reach_bloom_chain(&settings);
        assert_eq!(high.stages.iter().map(|s| s.name).collect::<Vec<_>>(), fixed.stages.iter().map(|s| s.name).collect::<Vec<_>>());
        assert_eq!(bloom_targets_at([1000, 760])[6].size, Some([1, 1]), "the high path draws no temp");
    }

    /// The curve's CPU twin at the default tag (highlight 0.1, inherent 0):
    /// white is 8 at the target's scale, `I` = 8, `8 · 0.8 / 4` = 1.6, alpha
    /// 2; a dim grey keeps the inherent share only. The must-disagree case:
    /// without the saturate, a sample of 3 would bloom far more.
    #[test]
    fn the_bloom_curve_keeps_the_games_numbers() {
        let white = bloom_curve([1.0; 4], 0.1, 0.0);
        assert!((white[0] - 1.6).abs() < 1e-5 && (white[3] - 2.0).abs() < 1e-5, "{white:?}");
        let over = bloom_curve([3.0, 3.0, 3.0, 1.0], 0.1, 0.0);
        assert_eq!(over, white, "the lit sample is saturated first");
        let dim = bloom_curve([0.05, 0.05, 0.05, 1.0], 0.0, 0.5);
        assert!((dim[0] - 0.05 * 8.0 * 0.5 * 0.25).abs() < 1e-6, "{dim:?}");
        let s = ReachBloomSettings::default();
        assert_eq!(s.scaled(0), [0.0, 0.0, 0.0, 1.0]);
        assert!((s.scaled(1)[0] - 0.072_188_25).abs() < 1e-7);
        assert_eq!(s.scaled(2), [0.3, 0.3, 0.3, 1.0]);
    }

    /// On the GPU: a bright square in the lit target, the chain, then the
    /// composite. With the default bloom the black around the square takes
    /// light (the blur reaches past it); the control, intensity 0, leaves
    /// that black; and the square itself is drawn either way.
    #[test]
    fn a_bright_square_blooms_past_itself() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::render::render_view::View;
        use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::run_frame;
        use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, reach_bloomed_composite_stage};
        let Ok(gpu) = Gpu::windowless() else {
            eprintln!("skip: no wgpu adapter");
            return;
        };
        let size = [640u32, 360];
        let square = ShaderStage {
            label: "probe square",
            source: StageSource::Wgsl(Arc::from(
                "@fragment\nfn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {\n    let d = abs(frag.xy - vec2<f32>(320.0, 180.0));\n    if (max(d.x, d.y) < 12.0) {\n        return vec4<f32>(1.0, 1.0, 1.0, 1.0);\n    }\n    return vec4<f32>(0.0, 0.0, 0.0, 1.0);\n}\n",
            )),
            entry: "fs_main".to_owned(),
        };
        let view = View {
            position: [0.0; 3],
            view: look_along([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 640.0 / 360.0, 0.05),
            size,
            forward: [1.0, 0.0, 0.0],
            depth: DepthConvention::Direct,
        };
        let composite = reach_bloomed_composite_stage(&ReachCompositeSettings::default());
        let shoot = |settings: ReachBloomSettings| -> Vec<u8> {
            let chain = reach_bloom_chain(&settings);
            let mut frame = reach_level_frame_with_bloom(composite.id(), Vec::new(), &chain);
            let at = frame.stages.iter().position(|s| s.name == "reach bloom curve").expect("the chain");
            frame.stages.insert(
                at,
                StageDesc {
                    name: "probe square",
                    kind: StageKind::FullScreen(square.id()),
                    targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: Vec::new() },
                    ..StageDesc::default()
                },
            );
            frame.shaders.push(square.clone());
            frame.shaders.push(composite.clone());
            let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
            let targets = SceneTargets::new(&gpu, size);
            let mut last = Vec::new();
            for _ in 0..40 {
                let shot = shoot_into(&gpu, &targets, |encoder| run_frame(&gpu, &frame, &Scene::default(), &VisibleSet::default(), &mut caches, &view, encoder, &targets));
                assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
                last = shot.ldr;
                if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last
        };
        let pixel = |picture: &[u8], x: usize, y: usize| picture[(y * size[0] as usize + x) * 4];
        let bloomed = shoot(ReachBloomSettings::default());
        let control = shoot(ReachBloomSettings { intensity: 0.0, ..ReachBloomSettings::default() });
        println!("centre {} / {}; 24 px out {} / {}; 60 px out {} / {}", pixel(&bloomed, 320, 180), pixel(&control, 320, 180), pixel(&bloomed, 344, 180), pixel(&control, 344, 180), pixel(&bloomed, 380, 180), pixel(&control, 380, 180));
        assert!(pixel(&bloomed, 320, 180) > 200 && pixel(&control, 320, 180) > 200, "the square is drawn");
        assert_eq!(pixel(&control, 344, 180), 0, "control: no bloom, the black stays");
        assert!(pixel(&bloomed, 344, 180) > 0, "the bloom reaches past the square");
    }

    /// One pixel of an alpha-tested card in front of the ground, through the
    /// game's two passes (kit `foliage.hlsl` `albedo_ps` and
    /// `static_common_ps`, whose compiled static entries read only
    /// `albedo_texture` and discard on its alpha): the albedo pass writes
    /// depth and albedo where the card's own alpha passes 0.5 and leaves the
    /// ground's (alpha 1) where it clips; the lit pass tests greater-equal
    /// (reversed z) without writing depth and clips on the albedo target's
    /// alpha. `order` lists the lit draws: `true` the card, `false` the
    /// ground. Returns what the pixel's light is: `Some(true)` the card's.
    fn lit_pixel(card_alpha: f32, order: &[bool]) -> Option<bool> {
        let (ground_depth, card_depth) = (0.2_f32, 0.5_f32);
        // Albedo pass: the ground, then the card.
        let (mut depth, mut albedo_alpha) = (ground_depth, 1.0_f32);
        if card_alpha >= 0.5 && card_depth >= depth {
            depth = card_depth;
            albedo_alpha = card_alpha;
        }
        let mut lit = None;
        for &card in order {
            let z = if card { card_depth } else { ground_depth };
            if z >= depth && albedo_alpha >= 0.5 {
                lit = Some(card);
            }
        }
        lit
    }

    /// Static lighting draws in the game's order (`DrawOrder::ClusterTwoPass`):
    /// objects, then per cluster in the order first reached its instanced
    /// geometry before its structure, the sky last; so where a card's albedo
    /// pass clipped, the ground behind it lights the pixel again, and the
    /// ground is unchanged. Control: the state-sorted order the stage had
    /// (the ground's pipeline first reached) leaves the card's light on the
    /// ground across its whole quad; where the card's own alpha passes, the
    /// card lights the pixel either way.
    #[test]
    fn a_card_over_the_ground_leaves_the_ground_where_its_alpha_clips() {
        use blam_render::rasterizer::PassState;
        use blam_sim::math::bounds::scale_translation;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render_methods::render_method_submit::MaterialPasses;
        use blam_render::render::render_mesh::PartKind;
        use blam_render::render_methods::render_method_submit::PassRef;
        use blam_render::render::render_scene::Scene;
        use blam_render::render_methods::render_method_submit::VertexKind;
        use blam_render::render::render_mesh::VertexLayout;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render::plan_frame;
        use blam_render::render::render::tests::cube;
        use blam_render::render::render::tests::place;

        struct Lit(u64);
        impl MaterialPasses for Lit {
            fn pass(&self, entry: EntryName, _: VertexKind) -> Option<PassRef> {
                (entry == STATIC_LIGHTING).then(|| PassRef {
                    vertex: ShaderId(1),
                    fragment: Some(ShaderId(self.0)),
                    layout: VertexLayout::plain().id(),
                    interface: None,
                    state: PassState::opaque(),
                })
            }
        }
        let mut scene = Scene { materials: (0..6u64).map(|m| MaterialEntry { passes: Arc::new(Lit(10 + m)) }).collect(), ..Scene::default() };
        scene.meshes = (0..6).map(|m| cube(MaterialId(m), PartKind::Opaque, 1.0)).collect();
        let with = |mesh: u32, tags: DrawableTags, cluster: Option<(u8, u16)>| {
            let mut instance = place(mesh, scale_translation(1.0, [10.0 + mesh as f32, 0.0, 0.0]), mesh);
            instance.tags = tags;
            instance.cluster = cluster;
            instance
        };
        // The visible set's order: cluster 3's ground, a sky, cluster 3's
        // card, cluster 1's ground and instance, an object.
        let (ground, card) = (0u32, 2u32);
        scene.instances = vec![
            with(0, DrawableTags::STRUCTURE, Some((0, 3))),
            with(1, DrawableTags::SKY, None),
            with(2, DrawableTags::INSTANCE, Some((0, 3))),
            with(3, DrawableTags::STRUCTURE, Some((0, 1))),
            with(4, DrawableTags::INSTANCE, Some((0, 1))),
            with(5, DrawableTags::OBJECT, None),
        ];
        // As the walk lists it for Reach (`ReachInstanceOrder::arrange`): each
        // cluster's instances, then its structure, then the rest; the
        // control's set is the cull's own order (structure first).
        let arranged = VisibleSet { instances: [2u32, 0, 4, 3, 1, 5].iter().map(|&i| (i, 1.0)).collect(), objects: Vec::new() };
        let vis = VisibleSet { instances: (0..6).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let frame = reach_level_frame(ShaderId(3), Vec::new());
        let formats = TargetFormats::scene(&frame);
        let view = blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64]);
        let lit = frame.stages.iter().find(|stage| stage.name == "static lighting").unwrap().clone();
        let drawn = |stage: StageDesc, vis: &VisibleSet| -> Vec<u32> {
            let plan = plan_frame(&FrameDesc { stages: vec![stage], ..FrameDesc::default() }, &scene, vis, &view, &formats);
            plan.stages[0].batches.iter().map(|batch| batch.instance).collect()
        };
        let game = drawn(lit.clone(), &arranged);
        assert_eq!(game, [5, 2, 0, 4, 3, 1], "objects; cluster 3's card, then its ground; cluster 1's; the sky");
        let control = drawn(StageDesc { order: DrawOrder::StateSorted, ..lit }, &vis);
        assert_eq!(control, [0, 1, 2, 3, 4, 5], "control: pipelines in the order first reached");
        let lit_order = |order: &[u32]| -> Vec<bool> { order.iter().filter(|&&i| i == ground || i == card).map(|&i| i == card).collect() };
        // Where the card's alpha clips, the ground keeps its own light.
        assert_eq!(lit_pixel(0.2, &lit_order(&game)), Some(false));
        assert_eq!(lit_pixel(0.2, &lit_order(&control)), Some(true), "control: the card's quad over the ground");
        // Where it passes, the card's needles draw in both orders.
        assert_eq!(lit_pixel(0.9, &lit_order(&game)), Some(true));
        assert_eq!(lit_pixel(0.9, &lit_order(&control)), Some(true));
    }
}
