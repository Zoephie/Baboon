//! Halo 4's materials on the wgpu renderer: a `material`'s techniques
//! translated through [`H4Shaders`] with the wgpu back end, and everything
//! they read resolved as the GL preview resolves it (`h4::materials::resolve`,
//! `h4::pass_hooks::H4PassHooks`, `h4::lighting::h4_frame_values`), so the GL
//! preview stays the pixel oracle.
//!
//! - **Entries** (`resolve_h4_material`): an opaque material with `albedo`
//!   and `static_probe` draws `albedo` into the G-buffer, then `static_probe`
//!   into the light (`select_mesh_entry_point_for_pass`, MCC 0x1408CE100);
//!   an opaque one without draws `single_pass_single_probe`; a blended one
//!   `single_pass_single_probe`, else `albedo`. `opaque_alpha_blend` adds its
//!   fringe: `single_pass_single_probe` again, under `alpha_blend`
//!   (`material_submit_volatile_per_shader`, X360 0x83B08008). A level part
//!   takes the entry its lightmap gives it (`level_frame::structure_entry`).
//!   Decals are refused here (they draw into the albedo target, which these
//!   frames do not run). A hologram is refused by [`h4_entries`]; the object
//!   frame draws it through `RenderHolograms`' three passes instead
//!   ([`H4Material::hologram`], [`h4_hologram_entries`], S4-H4).
//! - **Values** (`draw_pass`'s order for a Halo 4 material): the matrices
//!   `H4PassHooks::set_matrix` sets (`vs_view_view_projection_matrix`,
//!   `vs_view_camera_to_world_matrix`, `ps_camera_to_world_matrix`,
//!   `ps_worldspace_normal_axis`), the nodes (`vs_model_skinning_matrices`),
//!   then the engine's globals (`h4_frame_values`), the draw's values
//!   (`H4Submit::draw_values` with `ps_material_object_parameters`), and the
//!   bake's.
//! - **The vertex.** Halo 4's DX11 vertices carry the binormal's handedness
//!   in the tangent's w (`generate_binormal(normal, tangent, tangent.w)`).
//!   The GL preview's three-component tangent leaves w at 1, so it patches
//!   the text to take the sign from the authored binormal
//!   (`gen3/shaders/pass.rs`, `TANGENT_WITHOUT_HANDEDNESS`). Here the tangent
//!   stream is four floats and w is that sign, so the text is not touched.
//!   `BLENDINDICES` (`uint4` under DX11) arrives as floats, as the emitter
//!   feeds every input not named an integer. `TEXCOORD5` (the second UV,
//!   which the GL preview leaves unbound: GL's default attribute, 0) is fed
//!   as zero. A weightless vertex rides the spare node (the GL preview's
//!   `NODE_WEIGHTS` patch), done in the vertex data.
//! - **The shadow mask.** The lit passes `Load` `ps_view_shadow_mask` at
//!   their pixel; with no level it is the white stand-in, which the GL
//!   preview's `SHADOW_MASK_FETCH` patch keeps the read inside of. The same
//!   patch is applied to the wgpu text.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::shaders::{H4Shaders, H4Vertex};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::shaders::{Gen3Blend, Gen3Material, Gen3Value, Gen3Values};
use crate::app::model_preview::h4::materials::submit::{DrawnObject, H4Draw, blend_constant_in_view, object_parameters};
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::materials::{BoundTexture, MemberValue, camera_matrices, material_texture, node_rows, pass_state, patch_stage, sampler_groups, write_member};
use crate::app::model_preview::next::gpu::{SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, Instance, InstanceLighting, MaterialPasses, PassRef, VertexKind};
use crate::core::hlsl::emit::Stage;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, UniformBlock, UniformMember, ValueType, WgpuInterface};

pub use crate::app::model_preview::next::games::halo3::materials::{ALBEDO, ALBEDO_TARGET, NORMAL_TARGET};

/// The material's lit pass: opaque parts into the light after the albedo
/// pass, blended parts among the transparents.
pub const LIT: EntryName = EntryName("halo4_lit");
/// `opaque_alpha_blend`'s fringe: its opaque parts again among the
/// transparents, under `alpha_blend`.
pub const FRINGE: EntryName = EntryName("halo4_fringe");
/// A forward spot's re-draw (`RenderSpotlightInternal`, pass 5: the
/// `midnight_spotlight` technique; `super::forward_lights`).
pub const SPOTLIGHT: EntryName = EntryName("halo4_spotlight");
/// The object view's full camo (`c_render_active_camo::render_object_callback`,
/// MCC 0x140914160): the `active_camo` technique over the finished picture,
/// `alpha_blend` (SW-H4b, `super::object_camo`).
pub const CAMO: EntryName = EntryName("halo4_camo");
/// The camo's depth-only draw when nothing of the object is under it (the GL
/// preview's `draw_camo` with no lit base: colour masked, depth written).
pub const CAMO_DEPTH: EntryName = EntryName("halo4_camo_depth");
/// `RenderHolograms`' pass 0, "hologram opaque" (`handle_object_part`, X360
/// 0x83B2EB80): every hologram not on layer 3, blending off, depth written,
/// into the hologram surface (S4-H4, `super::object_holograms`).
pub const HOLOGRAM_OPAQUE: EntryName = EntryName("halo4_hologram_opaque");
/// Its pass 2, "hologram blend": blended holograms whose own blend is not
/// opaque, through `alpha_blend_max`, depth tested and not written.
pub const HOLOGRAM_BLEND: EntryName = EntryName("halo4_hologram_blend");
/// Its pass 3, "hologram postbloom": layer-3 holograms under their own baked
/// blend, after the hologram bloom.
pub const HOLOGRAM_POST_BLOOM: EntryName = EntryName("halo4_hologram_post_bloom");

/// The technique every hologram pass draws (`resolve`'s `lit` for a
/// hologram: `single_pass_single_probe`).
const HOLOGRAM_TECHNIQUE: &str = "single_pass_single_probe";

/// The state a hologram pass draws under (`RenderHolograms`, X360
/// 0x829B63C8, as the GL preview's `generate_holograms` sets GL): pass 0
/// opaque, depth tested `LEQUAL` (reversed here) and written; pass 2
/// `alpha_blend_max` (22): colour `SRC_ALPHA, ONE_MINUS_SRC_ALPHA`, alpha
/// the larger (`MAX`, factors one, which wgpu requires), every channel
/// written, depth tested and not written; pass 3 the material's own baked
/// blend (`blend`, `gen3_set_blend`: alpha masked where it only adds),
/// depth tested and not written. Back faces are culled unless `two_sided`
/// (`gen3_set_cull`) in every pass.
pub fn hologram_state(entry: EntryName, blend: Option<Gen3Blend>, two_sided: bool) -> crate::app::model_preview::next::gpu::PassState {
    use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
    if entry == HOLOGRAM_BLEND {
        let color = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        let alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Max };
        return crate::app::model_preview::next::gpu::PassState {
            cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
            ..crate::app::model_preview::next::gpu::PassState::blended(BlendKey::new(Some(wgpu::BlendState { color, alpha })))
        };
    }
    if entry == HOLOGRAM_POST_BLOOM {
        return pass_state(LIT, blend.unwrap_or(Gen3Blend::AlphaBlend), two_sided);
    }
    pass_state(LIT, Gen3Blend::Opaque, two_sided)
}

/// A hologram's entries (S4-H4), as `RenderHolograms` sorts its parts
/// (`handle_object_part`): layer 3 (`PostPass`) draws only in pass 3, and
/// only under a blend of its own; any other draws pass 0, and pass 2 too
/// when it is a blended hologram whose own blend is not opaque. Refused for
/// a material the GL preview does not draw through `RenderHolograms`
/// (`draws_as_hologram`: a hologram whose screen materials were read), or a
/// layer-3 hologram whose own blend is opaque (it draws nothing).
pub fn h4_hologram_entries(gen3: &Gen3Material) -> Result<Vec<(EntryName, &'static str)>, String> {
    let submit = gen3.h4().ok_or("not a Halo 4 material")?;
    if !crate::app::model_preview::h4::holograms::draws_as_hologram(gen3) {
        return Err("not a hologram drawn through `RenderHolograms`".to_owned());
    }
    let blend = submit.hologram_blend();
    let mut entries = Vec::new();
    if gen3.sort_layer == crate::app::model_preview::common::sprites::GlobalSortLayer::PostPass {
        if blend.is_some() {
            entries.push((HOLOGRAM_POST_BLOOM, HOLOGRAM_TECHNIQUE));
        }
    } else {
        entries.push((HOLOGRAM_OPAQUE, HOLOGRAM_TECHNIQUE));
        if submit.is_blended_hologram() && blend.is_some() {
            entries.push((HOLOGRAM_BLEND, HOLOGRAM_TECHNIQUE));
        }
    }
    if entries.is_empty() {
        return Err("a layer-3 hologram whose own blend is opaque draws nothing (`handle_object_part`)".to_owned());
    }
    Ok(entries)
}

/// `camo depth bias function`'s constant in the GL preview's 24-bit units
/// (`h4::camo_pass`, `-2e-5 · 2^24`), the pull toward the eye turned for the
/// reversed depth (positive). A float depth's unit shrinks with the depth it
/// is at, so this pulls less than GL's wherever the depth is under 0.5
/// `[deviation, named in notes-sw-h4b.md: drawn only where the camo leaves a
/// lit base, which the kit's full camo does not]`.
pub const CAMO_DEPTH_BIAS: i32 = 335;

/// The camo pass's state (`draw_camo`): `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` on
/// colour and alpha alike (`glBlendFunc`), depth tested and not written,
/// culled as the model is; over a lit base, pulled toward the eye by
/// [`CAMO_DEPTH_BIAS`].
pub fn camo_state(two_sided: bool, has_base: bool) -> crate::app::model_preview::next::gpu::PassState {
    use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey, DepthBiasKey};
    let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    crate::app::model_preview::next::gpu::PassState {
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        bias: if has_base { DepthBiasKey::new(CAMO_DEPTH_BIAS, 0.0) } else { DepthBiasKey::NONE },
        ..crate::app::model_preview::next::gpu::PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })))
    }
}

/// The camo's depth-only draw (`draw_camo` with no lit base): depth tested
/// and written, no blend, every colour channel masked, culled as the model
/// is.
pub fn camo_depth_state(two_sided: bool) -> crate::app::model_preview::next::gpu::PassState {
    use crate::app::model_preview::next::gpu::pipeline::CullKey;
    crate::app::model_preview::next::gpu::PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        write_mask: [0; 4],
        ..crate::app::model_preview::next::gpu::PassState::default()
    }
}

/// The camo's read of what lies behind, as the emitter writes it, and the
/// GL preview's patch of it (`gen3/shaders/pass.rs`, `TRUE_SCENE_COLOR`):
/// the game reads its light ahead of the tone curve, the preview's copy has
/// been through it, so the curve `1.5x − 0.5x³` is undone.
const TRUE_SCENE_COLOR: &str = "vec3 l_true_scene_color = l_ldr_color.xyz;";
const TRUE_SCENE_COLOR_UNDONE: &str = "vec3 l_true_scene_color = 2.0 * sin(asin(clamp(l_ldr_color.xyz, 0.0, 1.0)) / 3.0);";

/// The forward spot's state (`RenderSpotlightInternal` X `0x83AE0488`): z
/// tested, not written (z mode 5), colour added (`SetBlendReturnColor` for a
/// light of positive colour), RGB written, back faces culled unless
/// `two_sided`.
pub fn spotlight_state(two_sided: bool) -> crate::app::model_preview::next::gpu::PassState {
    use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey};
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    crate::app::model_preview::next::gpu::PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
        depth_write: false,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..crate::app::model_preview::next::gpu::PassState::opaque()
    }
}

/// Bytes of one [`h4_skinned_layout`] vertex.
pub const H4_SKINNED_STRIDE: u32 = 96;
/// Bytes of one [`h4_level_layout`] vertex.
pub const H4_LEVEL_STRIDE: u32 = 72;

fn location(semantic: &str) -> u32 {
    crate::core::hlsl::wgpu::attribute_location(semantic).expect("a semantic of the fixed table")
}

fn attribute(semantic: &str, format: VertexFormat, offset: u32) -> VertexAttribute {
    VertexAttribute { location: location(semantic), format, offset }
}

/// The skinned vertex every Halo 4 object part is drawn from:
/// `s_skinned_vertex` (`core_vertex_types.fxh`: `float4 position`,
/// `float2 texcoord`, `float2 texcoord1` at `TEXCOORD5`, `float4 normal`,
/// `float4 tangent`, `uint4 node_indices`, `float4 node_weights`), all
/// floats, the position's and normal's w 1 (as GL fills a three-component
/// stream), the tangent's w the handedness. 96 bytes.
pub fn h4_skinned_layout() -> VertexLayout {
    VertexLayout {
        stride: H4_SKINNED_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x4, 0),
            attribute("NORMAL0", VertexFormat::Float32x4, 16),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 32),
            attribute("TEXCOORD5", VertexFormat::Float32x2, 40),
            attribute("TANGENT0", VertexFormat::Float32x4, 48),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 64),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 80),
        ],
    }
}

/// The vertex structure parts and instances are drawn from: `s_world_vertex`
/// and `s_rigid_vertex` (position, texcoord, `TEXCOORD5`, normal, tangent;
/// world reads the normal's three floats, rigid its four) and
/// `s_lightmap_per_pixel`'s `TEXCOORD1` beside them. 72 bytes.
pub fn h4_level_layout() -> VertexLayout {
    VertexLayout {
        stride: H4_LEVEL_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x4, 0),
            attribute("NORMAL0", VertexFormat::Float32x4, 16),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 32),
            attribute("TEXCOORD5", VertexFormat::Float32x2, 40),
            attribute("TANGENT0", VertexFormat::Float32x4, 48),
            attribute("TEXCOORD1", VertexFormat::Float32x2, 64),
        ],
    }
}

/// The semantics a layout feeds, with the types a stage may read them as.
type Fed = &'static [(&'static str, &'static [ValueType])];

const SKINNED_SEMANTICS: Fed = &[
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD5", &[ValueType::Vec2]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BLENDINDICES0", &[ValueType::Vec4]),
    ("BLENDWEIGHT0", &[ValueType::Vec4]),
];

const LEVEL_SEMANTICS: Fed = &[
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD5", &[ValueType::Vec2]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD1", &[ValueType::Vec2]),
];

/// Why a pass's attributes cannot be fed from [`h4_skinned_layout`] (an
/// explicit pass drawn on the object's vertices: the shield).
pub fn skinned_attributes_fed(interface: &WgpuInterface) -> Result<(), String> {
    attributes_fed(interface, SKINNED_SEMANTICS)
}

/// Why a pass's attributes cannot be fed from a layout feeding `fed`.
fn attributes_fed(interface: &WgpuInterface, fed: Fed) -> Result<(), String> {
    for attribute in &interface.attributes {
        let Some((_, types)) = fed.iter().find(|(semantic, _)| *semantic == attribute.semantic) else {
            return Err(format!("it reads {}, which the vertex has not", attribute.semantic));
        };
        if !types.contains(&attribute.ty) {
            return Err(format!("it reads {} as {:?}", attribute.semantic, attribute.ty));
        }
    }
    Ok(())
}

/// The tangent's w for a vertex of `normal`, `tangent` and authored
/// `binormal`: the GL preview's patch, `(dot(cross(N, T), B) < 0) ? -1 : 1`.
pub fn tangent_sign(normal: [f32; 3], tangent: [f32; 3], binormal: [f32; 3]) -> f32 {
    let [n, t] = [normal, tangent];
    let cross = [n[1] * t[2] - n[2] * t[1], n[2] * t[0] - n[0] * t[2], n[0] * t[1] - n[1] * t[0]];
    let side = cross[0] * binormal[0] + cross[1] * binormal[1] + cross[2] * binormal[2];
    if side < 0.0 { -1.0 } else { 1.0 }
}

/// The GL preview's read of the shadow mask (`gen3/shaders/pass.rs`,
/// `SHADOW_MASK_FETCH`) and the read it is patched to.
const SHADOW_MASK_FETCH: &str = "texelFetch(l_shadowMask, l_screen_texcoord.xy, l_screen_texcoord.z)";
const SHADOW_MASK_CLAMPED: &str = "texelFetch(l_shadowMask, min(l_screen_texcoord.xy, textureSize(l_shadowMask, 0) - 1), 0)";

/// The engine's textures a pass may read, by the sampler state they are
/// bound with: the G-buffer and shadow mask, the point-sampled lightmap
/// textures and every map a material lacks (point, clamped: `Load`s,
/// `ps_bsp_point_sampler`, the per-vertex fetch, B-5's fallbacks), and the
/// filtered lightmap textures (`ps_bsp_bilinear_sampler`).
const ENGINE_POINT: [&str; 7] = [
    "ps_view_albedo",
    "ps_view_normal",
    "ps_view_shadow_mask",
    "ps_bsp_lightprobe_hybrid_overlay_micro",
    "ps_bsp_lightprobe_hybrid_overlay_macro",
    "vs_bsp_lightprobe_data",
    "vs_bsp_lightprobe_ao_data",
];
const ENGINE_BILINEAR: [&str; 5] = [
    "ps_bsp_lightprobe_hdr_color",
    "ps_bsp_lightprobe_dir_and_bandwidth",
    "ps_bsp_lightprobe_analytic",
    "ps_bsp_lightprobe_hybrid_refinement",
    "ps_lightmap_sharpen_falloff",
];

/// Sampler-state ids for the engine's textures (see [`ENGINE_POINT`]), past
/// the material's own (`base`): textures of one state share a sampler slot,
/// as the game binds the lightmaps through two shared samplers, so a lit
/// pass stays within Metal's 16 samplers a stage.
pub fn engine_sampler_groups(base: u32) -> Vec<(String, u32)> {
    let point = ENGINE_POINT.iter().map(|name| ((*name).to_owned(), base));
    let bilinear = ENGINE_BILINEAR.iter().map(|name| ((*name).to_owned(), base + 1));
    point.chain(bilinear).collect()
}

/// The sampler states a material's passes share slots by: its own maps',
/// then the engine's two ([`engine_sampler_groups`]).
fn material_sampler_groups(gen3: &Gen3Material) -> Vec<(String, u32)> {
    let mut groups = sampler_groups(gen3);
    let base = groups.iter().map(|(_, id)| id + 1).max().unwrap_or(0);
    groups.extend(engine_sampler_groups(base));
    groups
}

/// `technique`'s pass of `shader` on `vertex` (fed from `layout`, which
/// feeds `fed`), each stage patched for `depth` (the pixel stage's shadow
/// mask and camo reads as the GL preview patches them) and kept in `stages`
/// once: its vertex and fragment stage ids and its interface.
#[allow(clippy::too_many_arguments)]
fn translate_entry(
    shaders: &mut H4Shaders,
    shader: &str,
    technique: &str,
    vertex: H4Vertex,
    layout: &VertexLayout,
    fed: Fed,
    states: &[(&str, u32)],
    depth: DepthConvention,
    stages: &mut Vec<ShaderStage>,
) -> Result<(ShaderId, Option<ShaderId>, Arc<WgpuInterface>), String> {
    let translated = shaders.technique_pass(shader, technique, vertex, layout.id(), states)?;
    let interface = translated.interface.clone().ok_or_else(|| format!("{technique}: a pass without an interface"))?;
    attributes_fed(&interface, fed).map_err(|why| format!("{shader} {technique}: {why}"))?;
    let mut stage_of = |id, kind: Stage| -> Result<ShaderId, String> {
        let kept = shaders.stage(id).ok_or_else(|| format!("{technique}: a stage the translator did not keep"))?;
        let text = patch_stage(&kept.source, kind, depth).map_err(|why| format!("{shader} {technique}: {why}"))?;
        let text = if kind == Stage::Pixel { text.replace(SHADOW_MASK_FETCH, SHADOW_MASK_CLAMPED).replace(TRUE_SCENE_COLOR, TRUE_SCENE_COLOR_UNDONE) } else { text };
        let stage = ShaderStage { label: "halo4 material", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
        let id = stage.id();
        if !stages.iter().any(|known| known.id() == id) {
            stages.push(stage);
        }
        Ok(id)
    };
    let vertex_id = stage_of(translated.vertex, Stage::Vertex)?;
    let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
    Ok((vertex_id, fragment, interface))
}

/// A Halo 4 material's entries, from what the GL preview's resolve made of it
/// (see the module doc): `(entry, technique)` in drawing order, or why the
/// material is not drawn here.
pub fn h4_entries(gen3: &Gen3Material, has: &mut dyn FnMut(&str) -> bool) -> Result<Vec<(EntryName, &'static str)>, String> {
    let submit = gen3.h4().ok_or("not a Halo 4 material")?;
    if submit.is_hologram() {
        return Err("a hologram draws through `RenderHolograms`, which this frame does not".to_owned());
    }
    if gen3.decal {
        return Err("a decal draws into the albedo target, which this frame does not yet".to_owned());
    }
    let opaque = gen3.blend == Gen3Blend::Opaque;
    let mut entries = Vec::new();
    if gen3.albedo.is_some() && opaque {
        entries.push((ALBEDO, "albedo"));
        entries.push((LIT, "static_probe"));
    } else if opaque || has("single_pass_single_probe") {
        entries.push((LIT, "single_pass_single_probe"));
    } else {
        entries.push((LIT, "albedo"));
    }
    if gen3.fringe.is_some() {
        entries.push((FRINGE, "single_pass_single_probe"));
    }
    Ok(entries)
}

/// What one Halo 4 object's passes read this frame (the object view's).
#[derive(Debug, Clone, Default)]
pub struct H4ObjectValues {
    /// `vs_view_view_projection_matrix`: the GL preview's `view_projection`.
    pub view_projection: [f32; 16],
    /// `camera_to_world` (right, up, backward, eye in its columns).
    pub camera_to_world: [f32; 16],
    /// The pose, three rows a node; empty for the bind pose.
    pub pose: Vec<[f32; 4]>,
    /// The object's placement (4×3, column major); `None` at the origin.
    pub transform: Option<[f32; 12]>,
    /// The engine's globals by uniform name (`h4_frame_values`).
    pub globals: HashMap<String, Gen3Value>,
    pub change_colors: [[f32; 3]; 4],
    /// How many change colours the object has (`H4Features::change_color_count`).
    pub change_color_count: u8,
    pub time: f32,
    pub owner: u8,
    pub functions: Option<FunctionValues>,
    /// The hologram rig's node (`h4_hologram_node`).
    pub hologram_node: [[f32; 4]; 3],
}

/// A level's answers to what a Halo 4 material draw reads beyond the
/// material: the engine's globals for the draw's instance (its lightmap
/// constants, its probe, the sun, the exposure) and the textures that are
/// the level's (lightmaps, the shadow mask), by uniform name.
pub trait H4LevelGlobals: Send + Sync {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value>;

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        let _ = (name, instance);
        None
    }
}

#[derive(Debug, Clone)]
struct EntryPass {
    entry: EntryName,
    vertex: VertexKind,
    /// The submit draw whose functions and blend constant it reads.
    draw: H4Draw,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
}

/// A Halo 4 material drawn by the wgpu renderer, with the GL preview's
/// resolved material (bake, maps, per-draw functions).
pub struct H4Material {
    gen3: Arc<Gen3Material>,
    passes: Vec<EntryPass>,
    stages: Vec<ShaderStage>,
    object: Mutex<Option<Arc<H4ObjectValues>>>,
    level: Mutex<Option<Arc<dyn H4LevelGlobals>>>,
    /// Each part's node map, by (mesh, part) (R-B's `NodeMaps`).
    node_maps: Mutex<Option<Arc<crate::app::model_preview::next::games::reach::materials::NodeMaps>>>,
    entries: Vec<(EntryName, String)>,
    /// Drawn through `RenderHolograms` ([`Self::hologram`]): it casts no
    /// self shadow (`H4Game::split` takes holograms out before the shadow).
    hologram: bool,
    /// FRAME-PERF: [`bound_texture`]'s answers by (binding, kind, frame):
    /// of the material's own maps and the stored blocks registered for
    /// them, so kept while the stored blocks' generation holds.
    bound: GenerationMemo<(String, InterfaceTextureKind, Option<usize>), BoundTexture>,
}

/// Values kept by key while a generation holds: a lookup at another
/// generation drops them all first (what they were made from may have
/// changed).
pub(super) struct GenerationMemo<K, V> {
    held: Mutex<(u64, HashMap<K, V>)>,
}

impl<K, V> Default for GenerationMemo<K, V> {
    fn default() -> Self {
        Self { held: Mutex::new((0, HashMap::new())) }
    }
}

impl<K: std::hash::Hash + Eq, V: Clone> GenerationMemo<K, V> {
    /// `key`'s value at `generation`: the one kept, else `make`'s, kept.
    pub(super) fn get_or_make(&self, key: K, generation: u64, make: impl FnOnce() -> V) -> V {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.0 != generation {
            held.1.clear();
            held.0 = generation;
        }
        if let Some(found) = held.1.get(&key) {
            return found.clone();
        }
        let made = make();
        held.1.insert(key, made.clone());
        made
    }
}

impl std::fmt::Debug for H4Material {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H4Material").field("entries", &self.entries).field("blend", &self.gen3.blend).finish()
    }
}

/// The submit draw an entry reads (`H4PassHooks::draw_values`).
fn submit_draw(entry: EntryName) -> H4Draw {
    if entry == ALBEDO {
        H4Draw::Albedo
    } else if entry == FRINGE {
        H4Draw::Fringe
    } else if entry == HOLOGRAM_OPAQUE {
        H4Draw::HologramOpaque
    } else if entry == HOLOGRAM_BLEND {
        H4Draw::HologramBlend
    } else if entry == HOLOGRAM_POST_BLOOM {
        H4Draw::HologramPostBloom
    } else {
        H4Draw::Lit
    }
}

/// The scene's vertex kind a Halo 4 vertex type answers.
fn vertex_kind(vertex: H4Vertex) -> VertexKind {
    match vertex {
        H4Vertex::World => VertexKind::World,
        H4Vertex::Rigid => VertexKind::Rigid,
        H4Vertex::Skinned => VertexKind::Skinned,
    }
}

impl H4Material {
    /// The object view's material: `shader` (the `material_shader` path the
    /// material names) with `gen3`, the GL preview's resolve of it, its
    /// entries ([`h4_entries`]) on the skinned vertex, patched for `depth`.
    pub fn object(shaders: &mut H4Shaders, shader: &str, gen3: Arc<Gen3Material>, depth: DepthConvention, two_sided: bool) -> Result<Self, String> {
        let wanted = h4_entries(&gen3, &mut |technique| shaders.has_technique(shader, technique))?;
        Self::with_entries(shaders, shader, gen3, &wanted, &[H4Vertex::Skinned], depth, two_sided)
    }

    /// A level's material: `wanted` entries (the structure entry choice) on
    /// each of `vertices` (world for clusters, rigid for instances), on
    /// [`h4_level_layout`].
    pub fn with_entries(
        shaders: &mut H4Shaders,
        shader: &str,
        gen3: Arc<Gen3Material>,
        wanted: &[(EntryName, &'static str)],
        vertices: &[H4Vertex],
        depth: DepthConvention,
        two_sided: bool,
    ) -> Result<Self, String> {
        let groups = material_sampler_groups(&gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let (mut passes, mut stages, mut entries) = (Vec::new(), Vec::new(), Vec::new());
        for &vertex in vertices {
            let (layout, fed) = if vertex == H4Vertex::Skinned { (h4_skinned_layout(), SKINNED_SEMANTICS) } else { (h4_level_layout(), LEVEL_SEMANTICS) };
            for &(entry, technique) in wanted {
                let (vertex_id, fragment, interface) = translate_entry(shaders, shader, technique, vertex, &layout, fed, &states, depth, &mut stages)?;
                let blend = if entry == FRINGE { Gen3Blend::AlphaBlend } else { gen3.blend };
                let mut state = if entry == SPOTLIGHT { spotlight_state(two_sided) } else { pass_state(if entry == ALBEDO { ALBEDO } else { LIT }, blend, two_sided) };
                // Structure and objects laid over decorator-stamped albedo
                // clear the decorator bit, so stage 12 composites only
                // decorators still in view (H4-C, notes-h4-b-halo4.md).
                if entry == ALBEDO && !gen3.decorator {
                    state.stencil = super::decorators::albedo_stencil();
                }
                let pass = PassRef { vertex: vertex_id, fragment, layout: layout.id(), interface: Some(interface.clone()), state };
                passes.push(EntryPass { entry, vertex: vertex_kind(vertex), draw: submit_draw(entry), pass, interface });
                if !entries.iter().any(|(known, _): &(EntryName, String)| *known == entry) {
                    entries.push((entry, technique.to_owned()));
                }
            }
        }
        Ok(Self { gen3, passes, stages, object: Mutex::new(None), level: Mutex::new(None), node_maps: Mutex::new(None), entries, hologram: false, bound: GenerationMemo::default() })
    }

    /// The object view's hologram (S4-H4): `shader`'s
    /// `single_pass_single_probe` on the skinned vertex as each of
    /// [`h4_hologram_entries`], in [`hologram_state`], reading the submit's
    /// hologram draws (the clip and the rig, `H4Submit::draw_values`).
    pub fn hologram(shaders: &mut H4Shaders, shader: &str, gen3: Arc<Gen3Material>, depth: DepthConvention, two_sided: bool) -> Result<Self, String> {
        let wanted = h4_hologram_entries(&gen3)?;
        let blend = gen3.h4().and_then(|submit| submit.hologram_blend());
        let mut material = Self::with_entries(shaders, shader, gen3, &wanted, &[H4Vertex::Skinned], depth, two_sided)?;
        for pass in &mut material.passes {
            pass.pass.state = hologram_state(pass.entry, blend, two_sided);
        }
        material.hologram = true;
        Ok(material)
    }

    /// Whether it draws through `RenderHolograms` ([`Self::hologram`]).
    pub fn is_hologram(&self) -> bool {
        self.hologram
    }

    /// An object material with its full camo (SW-H4b): the shader's
    /// `active_camo` technique on the skinned vertex as [`CAMO`] (in
    /// [`camo_state`]) and [`CAMO_DEPTH`] (in [`camo_depth_state`]), as the
    /// GL preview's `material.camo` (`resolve`: `shader.pass("active_camo")`).
    /// A shader without the technique, or whose pass does not translate,
    /// keeps the material as it was and says why: the GL preview draws no
    /// camo for such a part either.
    pub fn with_camo(mut self, shaders: &mut H4Shaders, shader: &str, depth: DepthConvention, two_sided: bool, has_base: bool) -> (Self, Option<String>) {
        const TECHNIQUE: &str = "active_camo";
        if !shaders.has_technique(shader, TECHNIQUE) {
            return (self, Some(format!("{shader}: no {TECHNIQUE} technique")));
        }
        let groups = material_sampler_groups(&self.gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let layout = h4_skinned_layout();
        let mut stages = std::mem::take(&mut self.stages);
        let made = translate_entry(shaders, shader, TECHNIQUE, H4Vertex::Skinned, &layout, SKINNED_SEMANTICS, &states, depth, &mut stages);
        self.stages = stages;
        match made {
            Ok((vertex, fragment, interface)) => {
                for (entry, state) in [(CAMO, camo_state(two_sided, has_base)), (CAMO_DEPTH, camo_depth_state(two_sided))] {
                    let pass = PassRef { vertex, fragment, layout: layout.id(), interface: Some(interface.clone()), state };
                    self.passes.push(EntryPass { entry, vertex: VertexKind::Skinned, draw: H4Draw::Lit, pass, interface: interface.clone() });
                    self.entries.push((entry, TECHNIQUE.to_owned()));
                }
                (self, None)
            }
            Err(why) => (self, Some(why)),
        }
    }

    /// Whether its parts cast the object's self shadow: opaque, not a decal,
    /// with a `shadow_generate` pass (the GL preview's `shadow_casters`).
    pub fn casts_shadow(&self) -> bool {
        !self.hologram && self.gen3.blend == Gen3Blend::Opaque && !self.gen3.decal && self.gen3.shadow_generate.is_some()
    }

    /// Whether it has a camo pass ([`Self::with_camo`]).
    pub fn has_camo(&self) -> bool {
        self.passes.iter().any(|pass| pass.entry == CAMO)
    }

    /// `entry`'s passes with `state` in place of [`Self::with_entries`]'
    /// (the volume fog's passes 14 and 15 draw in fixed engine states).
    #[must_use]
    pub fn with_entry_state(mut self, entry: EntryName, state: &crate::app::model_preview::next::gpu::PassState) -> Self {
        for pass in self.passes.iter_mut().filter(|pass| pass.entry == entry) {
            pass.pass.state.clone_from(state);
        }
        self
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// Whether its lit parts draw among the transparents.
    pub fn blended(&self) -> bool {
        self.gen3.blend != Gen3Blend::Opaque
    }

    pub fn entries(&self) -> &[(EntryName, String)] {
        &self.entries
    }

    /// Every uniform its passes read, by name.
    pub fn uniform_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter().map(|member| member.name.as_str()))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The node slots its passes' `vs_model_skinning_matrices` hold, if any
    /// reads them (`float4 [70][3]`: the last is the spare).
    pub fn node_slots(&self) -> Option<usize> {
        self.passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter())
            .find(|member| member.name == "vs_model_skinning_matrices")
            .map(|member| member.count as usize / 3)
    }

    /// The object view's values for this frame: every draw takes them.
    pub fn set_object(&self, values: H4ObjectValues) {
        *self.object.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(values));
    }

    /// A level's globals and textures, which its draws read with no object
    /// values set.
    pub fn set_level(&self, level: Arc<dyn H4LevelGlobals>) {
        *self.level.lock().unwrap_or_else(PoisonError::into_inner) = Some(level);
    }

    /// The parts' node maps (R-B's `split_by_node_maps`); `None` where every
    /// part names the model's nodes directly.
    pub fn set_node_maps(&self, maps: Option<Arc<crate::app::model_preview::next::games::reach::materials::NodeMaps>>) {
        *self.node_maps.lock().unwrap_or_else(PoisonError::into_inner) = maps;
    }

    /// What one draw reads: the object view's values if set, else the
    /// level's from the draw's view and instance (white change colours, no
    /// functions, the bind pose: a level object's own are not yet carried).
    /// The level's globals are looked up for `names` alone, the members the
    /// caller reads (FRAME-PERF: every pass's names were looked up and
    /// sorted per draw, twice, for the one block read).
    fn draw_values(&self, draw: &DrawContext<'_>, names: &[&str]) -> Arc<H4ObjectValues> {
        if let Some(object) = self.object.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return object;
        }
        let level = self.level.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let instance = draw.scene.instances.get(draw.instance as usize);
        let view = draw.view;
        let vp = view.view_projection();
        let view_projection: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (_, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let mut globals: HashMap<String, Gen3Value> = match &level {
            Some(level) if crate::app::model_preview::next::stages::executor::frame_caches_off("globals") => {
                self.uniform_names().into_iter().filter_map(|name| level.global(name, view, instance).map(|value| (name.to_owned(), value))).collect()
            }
            Some(level) => names.iter().filter_map(|&name| level.global(name, view, instance).map(|value| (name.to_owned(), value))).collect(),
            None => HashMap::new(),
        };
        // `ComputeDepthFade` (`depth_fade.fxh`) decodes the frame's depth
        // through `psDepthConstants` (`k_ps_depth_fade_depth_constants`),
        // which the engine sets per view and no level global answers.
        if level.is_some()
            && !globals.contains_key(H4_DEPTH_CONSTANTS)
            && (names.contains(&H4_DEPTH_CONSTANTS) || crate::app::model_preview::next::stages::executor::frame_caches_off("globals") && self.uniform_names().contains(&H4_DEPTH_CONSTANTS))
            && let Some(constants) = h4_depth_constants(view)
        {
            globals.insert(H4_DEPTH_CONSTANTS.to_owned(), Gen3Value::Floats(constants));
        }
        // The view's atmosphere is what `render_transparents` submits
        // (`submit_default_atmosphere(…, 0)`) and its fog table is drawn just
        // before that stage: a level draw elsewhere reads none. The fog
        // flag is kept whether or not the block reads it: the blend
        // constant follows it (`submit_values`).
        if let Some(level) = &level {
            let fogged = draw.stage == H4_DEPTH_READ_STAGE && matches!(level.global(ATMOSPHERE_ON, view, instance), Some(Gen3Value::Integer(1)));
            if !fogged {
                for (name, value) in globals.iter_mut() {
                    if let Some(off) = super::level_frame::H4ViewAtmosphere::off_value(name) {
                        *value = off;
                    }
                }
            }
            globals.insert(ATMOSPHERE_ON.to_owned(), Gen3Value::Integer(i32::from(fogged)));
        }
        Arc::new(H4ObjectValues {
            view_projection,
            camera_to_world,
            pose: Vec::new(),
            transform: instance.map(|instance| instance.transform),
            globals,
            change_colors: [[1.0; 3]; 4],
            change_color_count: 0,
            time: draw.scene.constants.view.time,
            owner: 0,
            functions: None,
            hologram_node: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        })
    }

    /// The draw's own values (`H4PassHooks::draw_values`): the submit's
    /// functions and blend constant for `draw`, and the object's change
    /// colours as `ps_material_object_parameters`.
    fn submit_values(&self, draw: H4Draw, values: &H4ObjectValues) -> Gen3Values {
        let Some(submit) = self.gen3.h4() else { return Gen3Values::new() };
        let object = DrawnObject { values: values.functions.as_ref(), time: values.time, owner: values.owner };
        let mut drawn = submit.draw_values(draw, &object, values.hologram_node);
        // With the view's fog on, `set_alpha_blend_mode` sets the fogged
        // blend constant (y 0 under the additive states: no inscatter).
        if matches!(values.globals.get(ATMOSPHERE_ON), Some(Gen3Value::Integer(1))) {
            let constant = Gen3Value::Floats(blend_constant_in_view(submit.blend_state(draw), true));
            for name in ["ps_material_blend_constant", "vs_material_blend_constant"] {
                drawn.insert(name.to_owned(), constant.clone());
            }
        }
        let count = if values.owner == 0 { values.change_color_count } else { 0 };
        drawn.insert("ps_material_object_parameters".to_owned(), Gen3Value::FloatArray(object_parameters(values.change_colors, count)));
        drawn
    }

    /// `block` as this material fills it for `values` (see the module doc).
    /// `lazy`: a level draw's globals asked for member by member
    /// ([`LazyGlobals`]) after `values.globals`.
    fn block_bytes(&self, block: &UniformBlock, draw: H4Draw, values: &H4ObjectValues, map: Option<&[usize]>, lazy: Option<&LazyGlobals<'_>>) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        let drawn = self.submit_values(draw, values);
        for member in &block.members {
            match member.name.as_str() {
                "vs_view_view_projection_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(values.view_projection)),
                "vs_view_camera_to_world_matrix" | "ps_camera_to_world_matrix" => write_member(&mut bytes, member, &MemberValue::Matrix(values.camera_to_world)),
                "ps_worldspace_normal_axis" => write_mat3(&mut bytes, member, &normal_axis(&values.camera_to_world)),
                "vs_model_skinning_matrices" => {
                    let local;
                    let pose = match map {
                        Some(map) => {
                            local = crate::app::model_preview::next::games::reach::materials::mapped_pose(&values.pose, map);
                            &local
                        }
                        None => &values.pose,
                    };
                    let rows = node_rows(member.count as usize, pose, values.transform.as_ref());
                    write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                }
                name => {
                    let asked;
                    let global = match values.globals.get(name) {
                        Some(found) => Some(found),
                        None => {
                            asked = lazy.and_then(|lazy| lazy.get(name));
                            asked.as_ref()
                        }
                    };
                    let value = global.or_else(|| drawn.get(name)).or_else(|| self.gen3.values.get(name));
                    match value {
                        Some(Gen3Value::FloatArray(rows)) if member.ty == ValueType::Mat4x3 => write_mat4x3(&mut bytes, member, rows),
                        Some(value) => write_member(&mut bytes, member, &MemberValue::Value(value.clone())),
                        None => {}
                    }
                }
            }
        }
        bytes
    }

    /// `interface`'s textures in binding order, the level's own maps first,
    /// each with its slot's state ([`slot_states`]): the executor binds one
    /// sampler a slot, its first member's.
    fn pass_textures(&self, interface: &WgpuInterface, values: &H4ObjectValues, level: Option<&dyn H4LevelGlobals>, instance: Option<&Instance>) -> Vec<MaterialTexture> {
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let object = DrawnObject { values: values.functions.as_ref(), time: values.time, owner: values.owner };
        let resolved: Vec<(BoundTexture, bool)> = bindings
            .iter()
            .map(|binding| match level.and_then(|level| level.texture(&binding.name, instance)) {
                Some(texture) => ((texture.key, texture.source, texture.sampler), true),
                None => {
                    let frame = self.gen3.h4().and_then(|submit| submit.frame(&binding.name, &object));
                    let real = self.gen3.textures.iter().any(|texture| texture.uniform == binding.name) || matches!(binding.name.as_str(), "albedo_texture" | "ps_view_albedo" | "normal_texture" | "ps_view_normal");
                    (self.bound_texture(&binding.name, binding.kind, frame), real)
                }
            })
            .collect();
        let slots: Vec<u32> = bindings.iter().map(|binding| binding.sampler_slot).collect();
        let owned: Vec<(SamplerState, bool)> = resolved.iter().map(|((_, _, state), real)| (*state, *real)).collect();
        let states = slot_states(&slots, &owned);
        resolved
            .into_iter()
            .zip(states)
            .map(|(((key, source, _), _), sampler)| MaterialTexture { key, sampler, source })
            .collect()
    }

    /// [`bound_texture`] of this material, kept once made.
    fn bound_texture(&self, name: &str, kind: InterfaceTextureKind, frame: Option<usize>) -> BoundTexture {
        if crate::app::model_preview::next::stages::executor::frame_caches_off("bound") {
            return bound_texture(&self.gen3, name, kind, frame);
        }
        let generation = crate::app::model_preview::gen3::materials::stored_blocks_generation();
        self.bound.get_or_make((name.to_owned(), kind, frame), generation, || bound_texture(&self.gen3, name, kind, frame))
    }

    fn entry_pass(&self, entry: EntryName, vertex: Option<VertexKind>) -> Option<&EntryPass> {
        let exact = vertex.and_then(|vertex| self.passes.iter().find(|pass| pass.entry == entry && pass.vertex == vertex));
        exact.or_else(|| self.passes.iter().find(|pass| pass.entry == entry))
    }

    /// The pass a draw drew with: by its vertex stage, the entry's first
    /// otherwise.
    fn drawn_pass(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<&EntryPass> {
        self.passes.iter().find(|pass| pass.entry == entry && pass.pass.vertex == draw.pass.vertex).or_else(|| self.entry_pass(entry, None))
    }
}

/// A level draw's globals, asked for one member at a time: what
/// [`H4Material::draw_values`] gathers for the names it is given, the same
/// value for each (the level's, `psDepthConstants` from the view where the
/// level has none, an atmosphere value switched off outside the fogged
/// stage).
pub(super) struct LazyGlobals<'a> {
    level: &'a dyn H4LevelGlobals,
    view: &'a View,
    instance: Option<&'a Instance>,
    fogged: bool,
}

impl LazyGlobals<'_> {
    fn get(&self, name: &str) -> Option<Gen3Value> {
        if name == ATMOSPHERE_ON {
            // In the values themselves.
            return None;
        }
        let mut value = self.level.global(name, self.view, self.instance);
        if value.is_none() && name == H4_DEPTH_CONSTANTS {
            value = h4_depth_constants(self.view).map(Gen3Value::Floats);
        }
        if !self.fogged
            && value.is_some()
            && let Some(off) = super::level_frame::H4ViewAtmosphere::off_value(name)
        {
            value = Some(off);
        }
        value
    }
}

/// Each texture's sampler, from `own` (its state, and whether it is a real
/// map rather than a constant fallback) and `slots` (its sampler slot): the
/// state of the first real member of its slot, else of the slot's first
/// member. Members of a slot share one state (`sampler_groups`,
/// `engine_sampler_groups` group equal states only), so a real map keeps the
/// state the GL preview gives it; a constant fallback reads alike through
/// any sampler, so it may take its slot's.
pub fn slot_states(slots: &[u32], own: &[(SamplerState, bool)]) -> Vec<SamplerState> {
    slots
        .iter()
        .zip(own)
        .map(|(slot, (state, _))| {
            let mut members = slots.iter().zip(own).filter(|(known, _)| *known == slot).map(|(_, member)| member);
            let first_real = members.clone().find(|(_, real)| *real);
            first_real.or_else(|| members.next()).map_or(*state, |(found, _)| *found)
        })
        .collect()
}

/// `ps_worldspace_normal_axis` (`h4_normal_axis`): `camera_to_world`'s three
/// axes, column after column as GL takes a `mat3`.
pub fn normal_axis(camera_to_world: &[f32; 16]) -> [f32; 9] {
    let c = camera_to_world;
    [c[0], c[1], c[2], c[4], c[5], c[6], c[8], c[9], c[10]]
}

/// A `float4x3` member (GLSL `mat4x3`, std140: four columns of a vec3 in
/// 16 bytes each, a column per HLSL row) from its HLSL rows (`rows[i]`'s
/// first three).
pub fn write_mat4x3(bytes: &mut [u8], member: &UniformMember, rows: &[[f32; 4]]) {
    if member.ty != ValueType::Mat4x3 {
        return;
    }
    for (row, values) in rows.iter().take(4).enumerate() {
        for (column, value) in values.iter().take(3).enumerate() {
            let at = member.offset as usize + row * 16 + column * 4;
            if let Some(slot) = bytes.get_mut(at..at + 4) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
    }
}

/// A `mat3` member, columns 16 bytes apart (std140), from GL's nine floats.
pub fn write_mat3(bytes: &mut [u8], member: &UniformMember, columns: &[f32; 9]) {
    if member.ty != ValueType::Mat3 {
        return;
    }
    for column in 0..3 {
        for row in 0..3 {
            let at = member.offset as usize + column * 16 + row * 4;
            if let Some(slot) = bytes.get_mut(at..at + 4) {
                slot.copy_from_slice(&columns[column * 3 + row].to_le_bytes());
            }
        }
    }
}

/// `depth_fade.fxh`'s constants (`k_ps_depth_fade_depth_constants`).
pub const H4_DEPTH_CONSTANTS: &str = "psDepthConstants";

/// The level stage whose draws may sample the scene depth for
/// `ComputeDepthFade`: the transparents, which hold it read-only
/// (`level_frame`'s frame); the depth-fading surfaces (`srf_*_depth_fade`,
/// `srf_plasma`, `srf_env_distancefade*`) are blended.
pub const H4_DEPTH_READ_STAGE: &str = "transparents";

/// The engine's fog flag for single-pass and particle draws
/// (`s_atmosphere_fog_enable`): 1 where the view's atmosphere is on.
const ATMOSPHERE_ON: &str = "s_atmosphere_fog_enable";

/// `psDepthConstants` for `view`: `ComputeDepthFade` reads the scene's
/// distance as `1 / ((x + y) − y·d)` from the depth `d` at pixel `vPos ·
/// z`, so `y = −b`, `x = a + b` of [`direct_depth_decode`] and `z` 1 (whole
/// pixels); `w` is read by nothing. The light cones' `depth_constants` in
/// the same form. `None` where the view's depth is not decodable.
///
/// [`direct_depth_decode`]: crate::app::model_preview::next::games::halo3::materials::direct_depth_decode
pub fn h4_depth_constants(view: &View) -> Option<[f32; 4]> {
    crate::app::model_preview::next::games::halo3::materials::direct_depth_decode(view).map(|(a, b)| [a + b, -b, 1.0, 0.0])
}

/// `textures` (a pass's, in binding order) with `psDepthSampler`
/// (`PIXEL_TEXTURE_AND_SAMPLER(_2D, psDepthSampler, …, 14)`) on the frame's
/// depth. Left on the placeholder with the constants unset, the fade read
/// an infinite scene distance: never fading, and a `Depth Fade Invert`
/// surface gone whole.
pub fn bind_depth_sampler(interface: &WgpuInterface, textures: &mut [MaterialTexture]) {
    let mut bindings: Vec<_> = interface.textures.iter().collect();
    bindings.sort_by_key(|binding| binding.binding);
    for (binding, texture) in bindings.iter().zip(textures.iter_mut()) {
        if binding.name.starts_with("psDepthSampler") && binding.kind == InterfaceTextureKind::D2 {
            *texture = MaterialTexture::frame(crate::app::model_preview::next::stages::desc::TargetRef::Depth, SamplerState::point_clamp());
        }
    }
}

/// The texture binding `name` of `kind` reads, the GL preview's way
/// (`draw_pass`'s texture loop): a 2D-array binding the material has no map
/// for reads the black array (`TextureKind::FlatArray => black_array`), a map
/// whose image is of another kind than the binding reads that kind's
/// fallback, and anything else is B-5's `material_texture`.
fn bound_texture(gen3: &Gen3Material, name: &str, kind: InterfaceTextureKind, frame: Option<usize>) -> BoundTexture {
    let image_kind = gen3.textures.iter().find(|texture| texture.uniform == name).map(|texture| match &*texture.image {
        Image::Flat(_) => InterfaceTextureKind::D2,
        Image::Cube { .. } => InterfaceTextureKind::Cube,
        Image::Volume { .. } => InterfaceTextureKind::D3,
    });
    let fallback = kind == InterfaceTextureKind::D2Array || image_kind.is_some_and(|image| image != kind);
    material_texture(gen3, if fallback { "" } else { name }, kind, frame)
}

impl MaterialPasses for H4Material {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.entry_pass(entry, Some(vertex)).map(|pass| pass.pass.clone())
    }

    /// Never: every draw's block holds its own instance's nodes and light.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let Some(pass) = self.drawn_pass(entry, draw) else { return Vec::new() };
        let level = self.level.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let instance = draw.scene.instances.get(draw.instance as usize);
        // The textures read no global (`pass_textures`): none looked up.
        let mut textures = self.pass_textures(&pass.interface, &self.draw_values(draw, &[]), level.as_deref(), instance);
        let level_draw = level.is_some() && self.object.lock().unwrap_or_else(PoisonError::into_inner).is_none();
        if level_draw && draw.stage == H4_DEPTH_READ_STAGE && h4_depth_constants(draw.view).is_some() {
            bind_depth_sampler(&pass.interface, &mut textures);
        }
        textures
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(pass) = self.drawn_pass(entry, draw) else { return Vec::new() };
        let Some(block) = pass.interface.block.as_ref() else { return Vec::new() };
        let maps = self.node_maps.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let map = maps.as_deref().and_then(|maps| maps.get(&(draw.mesh.0, draw.part)));
        let level = self.level.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let level_draw = level.is_some() && self.object.lock().unwrap_or_else(PoisonError::into_inner).is_none();
        if level_draw && !crate::app::model_preview::next::stages::executor::frame_caches_off("globals") {
            // FRAME-PERF: the level's globals asked for each member as it is
            // written, not gathered into a map first; the values carry the
            // fog flag alone (`submit_values` reads it).
            let values = self.draw_values(draw, &[]);
            let fogged = matches!(values.globals.get(ATMOSPHERE_ON), Some(Gen3Value::Integer(1)));
            let lazy = level.as_deref().map(|level| LazyGlobals { level, view: draw.view, instance: draw.scene.instances.get(draw.instance as usize), fogged });
            return self.block_bytes(block, pass.draw, &values, map.map(|map| &map[..]), lazy.as_ref());
        }
        let names: Vec<&str> = block.members.iter().map(|member| member.name.as_str()).collect();
        self.block_bytes(block, pass.draw, &self.draw_values(draw, &names), map.map(|map| &map[..]), None)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.gen3.sort_layer as u8)
    }
}

/// What a level draw's instance is lit by, for [`H4LevelGlobals`]
/// implementations: the BSP of a lightmapped instance.
pub fn lit_bsp(instance: Option<&Instance>) -> Option<u8> {
    match instance.map(|instance| instance.lighting) {
        Some(InstanceLighting::PerPixel { bsp } | InstanceLighting::PerVertex { bsp, .. }) => Some(bsp),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bound texture kept by `H4Material`'s memo follows the stored
    /// blocks registered for its image: bound before the image's blocks
    /// are registered, it is the decode; the next frame, after they are,
    /// it is the blocks. The control: the same memo held at its first
    /// generation (not validated) keeps the decode.
    #[test]
    fn a_kept_binding_follows_the_stored_blocks_registered_for_its_image() {
        use crate::app::model_preview::common::image::{Image, ImageTexels};
        use crate::app::model_preview::gen3::materials::{BlocksView, StoredBlocks, register_stored_blocks, stored_blocks_generation};
        use crate::app::model_preview::next::games::halo3::materials::stored_blocks_texture;
        let image = Arc::new(Image::volume_of(1, 1, 1, vec![0; 4]));
        let bind = || stored_blocks_texture(&image, ImageTexels::Linear, true).map(|(key, _)| key);
        let memo: GenerationMemo<&str, Option<crate::app::model_preview::next::cache::textures::TextureKey>> = GenerationMemo::default();
        let unvalidated: GenerationMemo<&str, Option<crate::app::model_preview::next::cache::textures::TextureKey>> = GenerationMemo::default();
        let first = stored_blocks_generation();
        assert_eq!(memo.get_or_make("map", first, bind), None, "frame 1: no blocks, the decode");
        assert_eq!(unvalidated.get_or_make("map", first, bind), None);
        let blocks = StoredBlocks {
            source: crate::core::source::TagSource::SingleFile { path: std::path::PathBuf::from("t") },
            path: "t".to_owned(),
            index: 0,
            format: blam_tags::bitmap::BitmapFormat::A8r8g8b8,
            cube: false,
            depth: Some(1),
            array: None,
            width: 1,
            height: 1,
            mips: 1,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            view: BlocksView::Native { srgb: false },
        };
        register_stored_blocks(&image, Arc::new(blocks));
        let second = stored_blocks_generation();
        assert_ne!(first, second, "registering moves the generation");
        let now = memo.get_or_make("map", second, bind);
        assert!(now.as_ref().is_some_and(|key| key.tag.starts_with("<blocks")), "frame 2: the blocks ({now:?})");
        assert_eq!(unvalidated.get_or_make("map", first, bind), None, "control: held at its first generation, the decode stays");
    }

    /// A binormal on `N × T`'s side keeps +1, a mirrored one −1: the GL
    /// patch's sign.
    #[test]
    fn the_tangent_w_is_the_gl_patch_sign() {
        let (n, t) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        assert_eq!(tangent_sign(n, t, [0.0, 1.0, 0.0]), 1.0);
        assert_eq!(tangent_sign(n, t, [0.0, -1.0, 0.0]), -1.0);
    }

    /// The layouts' attributes fill their strides exactly, and a pass reading
    /// what a layout lacks (the skinned one's indices from the level one, an
    /// integer stream) is refused.
    #[test]
    fn the_halo4_layouts_feed_what_their_vertices_read() {
        for layout in [h4_skinned_layout(), h4_level_layout()] {
            let sum: u32 = layout.attributes.iter().map(|a| a.format.size()).sum();
            assert_eq!(sum, layout.stride);
        }
        assert_ne!(h4_skinned_layout().id(), h4_level_layout().id());
        let attribute = |semantic: &str, ty| crate::core::shader_interface::Attribute { semantic: semantic.to_owned(), location: 0, ty };
        let skinned = WgpuInterface { attributes: vec![attribute("POSITION0", ValueType::Vec4), attribute("BLENDINDICES0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&skinned, SKINNED_SEMANTICS).is_ok());
        assert!(attributes_fed(&skinned, LEVEL_SEMANTICS).is_err(), "the level vertex has no node indices");
        let lightmapped = WgpuInterface { attributes: vec![attribute("TEXCOORD1", ValueType::Vec2)], ..Default::default() };
        assert!(attributes_fed(&lightmapped, LEVEL_SEMANTICS).is_ok());
        assert!(attributes_fed(&lightmapped, SKINNED_SEMANTICS).is_err());
        let integer = WgpuInterface { attributes: vec![attribute("BLENDINDICES0", ValueType::UVec4)], ..Default::default() };
        assert!(attributes_fed(&integer, SKINNED_SEMANTICS).is_err());
    }

    /// The normal axis is `camera_to_world`'s first three columns' first
    /// three rows, written column by column 16 bytes apart; a member of
    /// another type is left alone.
    #[test]
    fn the_normal_axis_writes_as_a_std140_mat3() {
        let c2w: [f32; 16] = std::array::from_fn(|i| i as f32 + 1.0);
        let axis = normal_axis(&c2w);
        assert_eq!(axis, [1.0, 2.0, 3.0, 5.0, 6.0, 7.0, 9.0, 10.0, 11.0]);
        let member = UniformMember { name: "ps_worldspace_normal_axis".to_owned(), ty: ValueType::Mat3, offset: 16, stride: 0, count: 1 };
        let mut bytes = vec![0u8; 64];
        write_mat3(&mut bytes, &member, &axis);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(16), float(24), float(28)), (1.0, 3.0, 0.0), "column 0, its pad untouched");
        assert_eq!((float(32), float(48), float(56)), (5.0, 9.0, 11.0));
        let mut other = vec![0u8; 64];
        write_mat3(&mut other, &UniformMember { ty: ValueType::Mat4, ..member }, &axis);
        assert!(other.iter().all(|byte| *byte == 0));
    }

    /// The shadow mask's read is patched as the GL preview patches it.
    #[test]
    fn the_shadow_mask_read_stays_inside_its_texture() {
        let text = format!("x = {SHADOW_MASK_FETCH};");
        let patched = text.replace(SHADOW_MASK_FETCH, SHADOW_MASK_CLAMPED);
        assert!(patched.contains("textureSize(l_shadowMask, 0) - 1"));
        assert_ne!(patched, text);
    }

    /// A lit pass of 18 textures (six material maps over two states, the
    /// twelve engine textures) groups into 4 sampler slots through
    /// `engine_sampler_groups`; the control, the same textures with no
    /// states, wants a slot each, 18, past the 16 a stage binds.
    #[test]
    fn a_lit_pass_of_18_textures_groups_within_16_samplers() {
        use crate::core::hlsl::wgpu::assign_sampler_slots;
        use crate::core::shader_interface::MAX_SAMPLERS;
        let maps = ["base_map", "detail_map", "bump_map", "bump_detail_map", "specular_map", "color_mask_map"];
        let mut names: Vec<String> = maps.iter().map(|name| (*name).to_owned()).collect();
        names.extend(ENGINE_POINT.iter().chain(&ENGINE_BILINEAR).map(|name| (*name).to_owned()));
        assert_eq!(names.len(), 18);
        let mut groups: Vec<(String, u32)> = maps.iter().enumerate().map(|(at, name)| ((*name).to_owned(), (at % 2) as u32)).collect();
        let base = groups.iter().map(|(_, id)| id + 1).max().unwrap_or(0);
        groups.extend(engine_sampler_groups(base));
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let slots = assign_sampler_slots(&names, &states).unwrap();
        let count = slots.iter().max().map_or(0, |max| max + 1);
        assert_eq!(count, 4);
        assert!(count <= MAX_SAMPLERS);
        let why = assign_sampler_slots(&names, &[]).unwrap_err();
        assert!(why.contains("18 sampler states"), "{why}");
    }

    /// Each texture keeps its own state when its slot's members agree; a
    /// constant fallback takes its slot's real map's state, even listed
    /// first. Control: the old rule (texture `p` given slot `p`'s first
    /// member's state) hands texture 1 the state of texture 2, another slot's.
    #[test]
    fn a_slot_binds_its_real_members_state() {
        use crate::app::model_preview::next::gpu::Filter;
        let trilinear = SamplerState { filter: Filter::Trilinear, ..SamplerState::wrap() };
        let anisotropic = SamplerState { filter: Filter::Anisotropic, anisotropy: 2, ..SamplerState::wrap() };
        let point = SamplerState::point_clamp();
        // Textures 0, 1 share slot 0 (trilinear); 2 is slot 1 (anisotropic);
        // 3 is a fallback (point) in slot 1.
        let slots = [0, 0, 1, 1];
        let own = [(trilinear, true), (trilinear, true), (anisotropic, true), (point, false)];
        assert_eq!(slot_states(&slots, &own), vec![trilinear, trilinear, anisotropic, anisotropic]);
        let fallback_first = [(point, false), (trilinear, true)];
        assert_eq!(slot_states(&[0, 0], &fallback_first), vec![trilinear, trilinear]);
        let old: Vec<SamplerState> = (0..slots.len()).map(|p| slots.iter().position(|s| *s as usize == p).map_or(own[p].0, |at| own[at].0)).collect();
        assert_eq!(old[1], anisotropic, "the old rule mixes slots");
    }

    /// Entries per kind: the albedo's by draw, the fringe's under its own;
    /// the camo reads the lit draw's (the GL preview's hooks: neither albedo
    /// nor fringe).
    #[test]
    fn each_entry_reads_its_own_submit_draw() {
        assert_eq!(submit_draw(ALBEDO), H4Draw::Albedo);
        assert_eq!(submit_draw(LIT), H4Draw::Lit);
        assert_eq!(submit_draw(FRINGE), H4Draw::Fringe);
        assert_eq!(submit_draw(CAMO), H4Draw::Lit);
        assert_eq!(submit_draw(HOLOGRAM_OPAQUE), H4Draw::HologramOpaque);
        assert_eq!(submit_draw(HOLOGRAM_BLEND), H4Draw::HologramBlend);
        assert_eq!(submit_draw(HOLOGRAM_POST_BLOOM), H4Draw::HologramPostBloom);
    }

    /// The hologram passes' states (`generate_holograms`): pass 0 opaque and
    /// depth-writing; pass 2 `alpha_blend_max`, its alpha the larger with
    /// both factors one (wgpu refuses `MAX` with any other) and its colour
    /// an alpha blend, depth not written; pass 3 the material's own blend
    /// (the control: an additive one masks alpha, an alpha blend does not).
    /// All cull back faces unless two-sided.
    #[test]
    fn the_hologram_states_follow_generate_holograms() {
        use crate::app::model_preview::next::gpu::pipeline::CullKey;
        let opaque = hologram_state(HOLOGRAM_OPAQUE, Some(Gen3Blend::Additive), false);
        assert!(opaque.depth_write && opaque.blend[0].state().is_none());
        assert_eq!(opaque.cull, CullKey::BACK);
        let max = hologram_state(HOLOGRAM_BLEND, None, false);
        let blend = max.blend[0].state().expect("alpha_blend_max blends");
        assert_eq!(blend.alpha.operation, wgpu::BlendOperation::Max);
        assert_eq!((blend.alpha.src_factor, blend.alpha.dst_factor), (wgpu::BlendFactor::One, wgpu::BlendFactor::One));
        assert_eq!((blend.color.src_factor, blend.color.dst_factor, blend.color.operation), (wgpu::BlendFactor::SrcAlpha, wgpu::BlendFactor::OneMinusSrcAlpha, wgpu::BlendOperation::Add));
        assert!(!max.depth_write);
        assert_eq!(max.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_eq!(hologram_state(HOLOGRAM_BLEND, None, true).cull, CullKey::NONE);
        let additive = hologram_state(HOLOGRAM_POST_BLOOM, Some(Gen3Blend::Additive), false);
        let alpha = hologram_state(HOLOGRAM_POST_BLOOM, Some(Gen3Blend::AlphaBlend), false);
        assert!(!additive.depth_write && additive.blend[0].state().is_some());
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(alpha.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_ne!(additive.blend, alpha.blend);
    }

    /// The camo's blend is `glBlendFunc(SRC_ALPHA, ONE_MINUS_SRC_ALPHA)` on
    /// alpha too (the control: wgpu's `ALPHA_BLENDING` keeps `One` on alpha,
    /// another state), it writes no depth, and only over a lit base is it
    /// pulled toward the eye; its depth draw writes depth and no colour.
    #[test]
    fn the_camo_states_follow_draw_camo() {
        let over = camo_state(false, false);
        let blend = over.blend[0].state().expect("a blend");
        assert_eq!(blend.color, blend.alpha);
        assert_eq!(blend.alpha.src_factor, wgpu::BlendFactor::SrcAlpha);
        assert_ne!(Some(blend), Some(wgpu::BlendState::ALPHA_BLENDING));
        assert!(!over.depth_write);
        assert_eq!(over.bias, crate::app::model_preview::next::gpu::pipeline::DepthBiasKey::NONE);
        let based = camo_state(false, true);
        assert_eq!(based.bias.state().constant, CAMO_DEPTH_BIAS);
        const { assert!(CAMO_DEPTH_BIAS > 0, "toward the eye in reversed depth") };
        assert_ne!(camo_state(true, false).cull, over.cull);
        let depth = camo_depth_state(false);
        assert!(depth.depth_write && depth.write_mask == [0; 4]);
    }

    /// The camo's read of the picture behind is patched as the GL preview
    /// patches it (the curve undone), and the patch finds what it replaces.
    #[test]
    fn the_camo_read_undoes_the_tone_curve() {
        let text = format!("void main() {{\n    {TRUE_SCENE_COLOR}\n}}\n");
        let patched = text.replace(TRUE_SCENE_COLOR, TRUE_SCENE_COLOR_UNDONE);
        assert!(patched.contains("asin(") && !patched.contains(TRUE_SCENE_COLOR));
        // 1.5x − 0.5x³ at the undone value gives the stored byte back.
        let stored: f32 = 0.6;
        let undone = 2.0 * (stored.asin() / 3.0).sin();
        assert!((1.5 * undone - 0.5 * undone.powi(3) - stored).abs() < 1e-5);
    }

    /// `ComputeDepthFade`'s decode reads the free camera's depth back as the
    /// distance along the view, and matches the light cones' constants;
    /// controls: unset constants read an infinite distance (so `Depth Fade
    /// Invert` gives 0, the surface gone), and an orbit view gets none.
    #[test]
    fn the_depth_fade_constants_decode_the_levels_depth() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::camera::projection::DepthConvention;
        let view = FreeCamera { yaw: 1.1, pitch: -0.3, ..FreeCamera::default() }.view([64, 32]);
        let k = h4_depth_constants(&view).expect("the free camera's depth decodes");
        assert_eq!(k, super::super::light_cones::depth_constants(&view));
        for distance in [0.5f32, 30.0, 900.0] {
            let p = std::array::from_fn(|i| view.position[i] + view.forward[i] * distance);
            let clip = view.clip(p);
            let d = clip[2] / clip[3];
            let decoded = 1.0 / ((k[0] + k[1]) - k[1] * d);
            assert!((decoded - distance).abs() <= distance * 1e-3, "{distance}: {decoded}");
            let unset = 1.0f32 / ((0.0 + 0.0) - 0.0 * d);
            assert_eq!((1.0 - (unset - distance) / 0.5).clamp(0.0, 1.0), 0.0, "control: the inverted fade with no constants");
        }
        let orbit = View { depth: DepthConvention::GlFixup, ..view };
        assert!(h4_depth_constants(&orbit).is_none());
    }

    /// Only `psDepthSampler` moves onto the frame's depth, in the stage that
    /// holds it read-only; control: another map keeps its own.
    #[test]
    fn only_the_depth_sampler_binds_the_depth() {
        use crate::app::model_preview::next::stages::desc::TargetRef;
        use crate::core::shader_interface::TextureBinding;
        let frame = super::super::level_frame::h4_level_frame(7, super::super::level_frame::DEFAULT_LIT_CLEAR, Vec::new());
        assert!(frame.stages.iter().any(|s| s.name == H4_DEPTH_READ_STAGE && s.depth_read_only));
        let binding = |name: &str, binding: u32| TextureBinding { name: name.to_owned(), kind: InterfaceTextureKind::D2, binding, sampler_slot: binding };
        let interface = WgpuInterface { textures: vec![binding("psDepthSampler_texture", 1), binding("color_map_texture", 0)], ..Default::default() };
        let solid = || crate::app::model_preview::next::games::halo3::level_frame::constant_texture(InterfaceTextureKind::D2, [255; 4]);
        let mut textures = vec![solid(), solid()];
        bind_depth_sampler(&interface, &mut textures);
        assert_eq!(textures.iter().map(|t| t.frame_target()).collect::<Vec<_>>(), [None, Some(TargetRef::Depth)]);
    }
}
