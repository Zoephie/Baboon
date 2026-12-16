//! Halo 3's object materials on the wgpu renderer (B-5,
//! docs/scenario-preview-build.md section 5): a render method's passes
//! translated by S-2's [`Halo3Shaders`] with the emitter's wgpu back end, and
//! everything they read, resolved as the GL preview resolves it for the same
//! material, so the GL preview stays the pixel oracle.
//!
//! What a material draws is the GL preview's rule (`gen3::materials::prepare`,
//! `compile_passes`): an opaque method with an `albedo` entry draws it into the
//! albedo targets, then its lit entry (the first of `static_sh`,
//! `static_per_vertex`, `default`, else `albedo`; `default` for a decal) into
//! the accumulation; a blended one draws only its lit entry, with its own
//! albedo (`maybe_calc_albedo`, S-2). Objects draw on the skinned vertex type,
//! as the GL preview draws every object part (`Gen3Sources::pass`,
//! `VERTEX_SKINNED`); the pose and the object's placement reach the vertex
//! stage through `Nodes`, never through the renderer's instance records.
//!
//! Three things the executor does not do for a translated pass are done here,
//! in the pass's own text and data, so nothing shared changes:
//!
//! - **The per-draw header.** The executor puts its 96-byte header
//!   ([`HEADER_BYTES`]) before a material's uniforms in one block. The
//!   translated block (`hlsl_Params`) is re-declared with three header
//!   members first ([`patch_stage`]); 96 is a multiple of 16, so every std140
//!   member moves by exactly 96 and [`Halo3Material::uniforms`] writes the
//!   block at the offsets the interface reports.
//! - **Clip space.** The translated stage writes Direct3D clip space from
//!   `View_Projection`. Every stage of the renderer turns y over (FrontFace
//!   `Cw`, finding 7), and depth is reversed; the fix-ups follow each write
//!   of `gl_Position`, so varyings computed from the clip position stay as
//!   the GL preview's (whose matrix the object view uploads unchanged).
//!
//! The lit passes read the albedo pass's targets (`albedo_texture`,
//! `normal_texture`) as the frame's targets 0 and 1
//! ([`MaterialTexture::frame`]). Every answer is per draw
//! ([`MaterialPasses::draw_uniforms`], [`MaterialPasses::draw_textures`]),
//! so one material serves every object drawing its render method: the
//! object view sets the GL preview's exact values once a frame
//! ([`Halo3Material::set_object`]); a level draw takes the view, the
//! instance's placement and its probe ([`Halo3Material::set_lights`]).

use crate::app::model_preview::gen3::materials::StoredBlocksTexture as _;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere::AtmosphereConstants;
use super::level_frame::{Fog, Halo3LevelState, Halo3ViewGlobals};
use blam_sim::render::render_objects_static_lighting::Halo3ObjectLight;

use blam_tags::bitmap::SubresourceOrder;
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode, RenderMethod};

use super::shaders::{Halo3Shaders, Halo3Vertex};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::render::parameter_animation_gen3::Gen3Animated;
use blam_sim::render::render_blend::Gen3Blend;
use blam_tags::render_method::RenderMethodDefinition;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use blam_sim::render_methods::render_method_types::Gen3Texture;
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::render_methods::render_method_types::SCENE_LDR_TEXTURE;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::DepthConvention;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::StencilKey;
use blam_render::rasterizer::TextureKind;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render::render_mesh::StreamKind;
use blam_render::render::render_mesh::layout_id_with;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_mesh::StreamDesc;
use blam_render::render::render_mesh::StreamStep;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render::HEADER_BYTES;
use blam_shade::hlsl::emit::Stage;
use blam_shade::interface::{TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, UniformMember, ValueType, WgpuInterface};
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::camera_fx::PostChainOf as _;

/// The albedo pass: into the albedo and normal targets, laying depth.
pub const ALBEDO: EntryName = EntryName("albedo");
/// The material's lit pass, whichever entry lights it (see the module doc):
/// opaque parts into the accumulation after the albedo pass, blended parts
/// among the transparents.
pub const LIT: EntryName = EntryName("halo3_object_lit");

/// The frame target the lit passes read as `albedo_texture` (the object
/// frame's and the level frame's target 0).
pub const ALBEDO_TARGET: TargetRef = TargetRef::Frame(0);
/// The frame target they read as `normal_texture` (target 1).
pub const NORMAL_TARGET: TargetRef = TargetRef::Frame(1);

/// A pre-lighting decal's pass (`render_albedo_decals`): its `default`
/// entry over the albedo target, after the albedo pass, before the lights.
pub const DECAL: EntryName = EntryName("halo3_albedo_decal");

/// Where the `dynamic_light` pass is kept; a frame draws it through
/// [`DYNAMIC_LIGHTS`], one entry per light.
const DYNAMIC_LIGHT: EntryName = EntryName("halo3_dynamic_light");

/// The most object lights a frame draws one at a time.
pub const MAX_DYNAMIC_LIGHTS: usize = 16;

/// The `dynamic_light` pass lit by the frame's light `i`
/// ([`Halo3ObjectValues::lights`]): `submit_visibility_and_render`'s
/// additive pass per light (the GL preview's `h3::light_pass`). One entry
/// per light, so one material answers each light's stage with its own rows.
pub const DYNAMIC_LIGHTS: [EntryName; MAX_DYNAMIC_LIGHTS] = [
    EntryName("halo3_dynamic_light_0"),
    EntryName("halo3_dynamic_light_1"),
    EntryName("halo3_dynamic_light_2"),
    EntryName("halo3_dynamic_light_3"),
    EntryName("halo3_dynamic_light_4"),
    EntryName("halo3_dynamic_light_5"),
    EntryName("halo3_dynamic_light_6"),
    EntryName("halo3_dynamic_light_7"),
    EntryName("halo3_dynamic_light_8"),
    EntryName("halo3_dynamic_light_9"),
    EntryName("halo3_dynamic_light_10"),
    EntryName("halo3_dynamic_light_11"),
    EntryName("halo3_dynamic_light_12"),
    EntryName("halo3_dynamic_light_13"),
    EntryName("halo3_dynamic_light_14"),
    EntryName("halo3_dynamic_light_15"),
];

/// The sampler the `dynamic_light` pass reads the light's gel through
/// (`draw_pass`: `state.light.gel`).
const GEL_TEXTURE: &str = "UserParameterTexture_dynamic_light_gel_texture";

/// An opaque method's PRT lit passes (`compile_passes`' `prt` slots:
/// `static_prt_ambient`, `_linear`, `_quadratic`), which a part draws in
/// place of its lit pass where its mesh's `PRT vertex type` names one
/// (`gen3_lit_pass`, `render_mesh_part_default`). A part reaches them
/// through [`Halo3PrtPart`], which answers [`LIT`] with its slot's pass.
pub const PRT_ENTRIES: [EntryName; 3] =
    [EntryName("halo3_static_prt_ambient"), EntryName("halo3_static_prt_linear"), EntryName("halo3_static_prt_quadratic")];

/// The render-method entry each of [`PRT_ENTRIES`] translates.
const PRT_SOURCES: [&str; 3] = ["static_prt_ambient", "static_prt_linear", "static_prt_quadratic"];

/// The `active_camo` pass (`render_active_camo_object_context`): every part
/// of a material with the entry, over what the object hides.
pub const ACTIVE_CAMO: EntryName = EntryName("halo3_active_camo");

/// A blended part's lit pass when the GL preview's blended sort puts it
/// ahead of the camo (`blended_transparents`: the camo is one element of
/// the far-to-near sort, at the object's origin): drawn before the camo,
/// which then lays what the object hides over it ([`Halo3CamoSortedPart`]).
pub const LIT_BEHIND_CAMO: EntryName = EntryName("halo3_lit_behind_camo");

/// The shield impact (`render_object_shield_impact`, `shield_impact.hlsl`):
/// every part of a material that takes it, extruded along its normals and
/// added over the scene, while its object's shield shows
/// ([`Halo3ShieldDraw`]). The material answers it with its procedural-UV
/// pass where the winning settings ask for that (ODST).
pub const SHIELD_IMPACT: EntryName = EntryName("halo3_shield_impact");

/// The shield's procedural-UV pass, kept under its own name; drawn through
/// [`SHIELD_IMPACT`].
const SHIELD_IMPACT_PROCEDURAL: EntryName = EntryName("halo3_shield_impact_procedural_uv");

/// What a material builds beyond the plain look's albedo and lit passes
/// (SW-H3; the level and the plain object frame build neither).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Halo3MaterialExtras {
    /// Decal methods: a pre-lighting decal's [`DECAL`] pass, a post-lighting
    /// one's lit pass among the others (`static_lighting`'s partition),
    /// biased as `_z_buffer_mode_decals`. Without, a decal is refused.
    pub decals: bool,
    /// An opaque method's `dynamic_light` pass ([`DYNAMIC_LIGHTS`]), as
    /// `compile_passes` builds it.
    pub dynamic_light: bool,
    /// The self shadow's caster and apply passes
    /// ([`super::self_shadow::SELF_SHADOW_GENERATE`] and `_APPLY`), which
    /// every gen3 material takes (`finish_dx9_layers`' shadow passes).
    pub self_shadow: bool,
    /// The PRT passes ([`PRT_ENTRIES`], SW-H3c). Every pass of the material
    /// then reads the mesh with the PRT stream beside it
    /// ([`prt_layout_id`]), so set it only for a mesh that carries one
    /// ([`super::object_frame::halo3_object_scene_with`] sets it from the
    /// frame).
    pub prt: bool,
    /// The `active_camo` pass ([`ACTIVE_CAMO`], SW-H3c).
    pub camo: bool,
    /// The shield impact's passes ([`SHIELD_IMPACT`], S2-H3), for a
    /// material the GL preview gives the shield (`takes_shield_impact`:
    /// Halo 3's every part but a decal's).
    pub shield: bool,
    /// The parts draw from a mesh flagged `mesh has vertex color`: the lit
    /// pass is `static_per_vertex_color` (`vert_color · albedo`, no
    /// probe), every pass reading the vertex colour stream beside the
    /// vertex ([`vertex_color_layout_id`]). Both object static-lighting
    /// draws (`render_static_lighting` and
    /// `render_transparent_object_mesh_part`) ask for
    /// `_entry_point_static_lighting_prt_quadratic`, which
    /// `render_mesh_part` turns into `_entry_point_vertex_color_lighting`
    /// for such a mesh (Ares `render/render_objects.cpp:1045, 1247`,
    /// `render/render_mesh.cpp:534-538`).
    pub vertex_color: bool,
}

impl Halo3MaterialExtras {
    /// Everything the featured object frame draws (the object view's
    /// materials; the scene turns `prt` off where the frame shows none).
    pub const FEATURED: Self = Self { decals: true, dynamic_light: true, self_shadow: true, prt: true, camo: true, shield: true, vertex_color: false };
}

/// The vertex colour stream beside the skinned vertex: `float3 vert_color :
/// TEXCOORD3` of `static_per_vertex_color_vs` (Halo 3 `entry_points.fx`),
/// three floats a vertex.
pub fn vertex_color_stream_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    VertexLayout { stride: VERTEX_COLOR_STRIDE, attributes: vec![VertexAttribute { location: at("TEXCOORD3"), format: VertexFormat::Float32x3, offset: 0 }] }
}

/// Bytes of one vertex colour stream vertex.
pub const VERTEX_COLOR_STRIDE: u32 = 12;

/// The vertex colour stream as a mesh binds it (`bytes`:
/// [`VERTEX_COLOR_STRIDE`] a vertex, parallel to the mesh's vertices).
pub fn vertex_color_stream(bytes: Option<Arc<[u8]>>) -> StreamDesc {
    StreamDesc { kind: Some(StreamKind::VertexColor), layout: vertex_color_stream_layout(), bytes, step: Some(StreamStep::Vertex) }
}

/// The layout id of the skinned vertex with the vertex colour stream
/// beside it: every pass of a material built with
/// [`Halo3MaterialExtras::vertex_color`].
pub fn vertex_color_layout_id() -> VertexLayoutId {
    layout_id_with(&skinned_layout(), [&vertex_color_stream(None)])
}

/// The PRT stream beside the skinned vertex, as `Gen3PrtStream` uploads it:
/// nine floats a vertex (`[f32; COEFFICIENTS]`, 36 bytes), read as
/// `BLENDWEIGHT1` (four from the first, for the linear shader's
/// `prt_c0_c3`), `BLENDWEIGHT2` and `BLENDWEIGHT3` (three each, 12 and 24
/// bytes in), the GL preview's `PRT_ATTRIBUTES` at the wgpu back end's
/// fixed locations.
pub fn prt_stream_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    VertexLayout {
        stride: PRT_STRIDE,
        attributes: vec![
            VertexAttribute { location: at("BLENDWEIGHT1"), format: VertexFormat::Float32x4, offset: 0 },
            VertexAttribute { location: at("BLENDWEIGHT2"), format: VertexFormat::Float32x3, offset: 12 },
            VertexAttribute { location: at("BLENDWEIGHT3"), format: VertexFormat::Float32x3, offset: 24 },
        ],
    }
}

/// Bytes of one PRT stream vertex: nine floats.
pub const PRT_STRIDE: u32 = 36;

/// The PRT stream as a mesh binds it, per vertex beside the skinned vertex
/// (`bytes`: [`PRT_STRIDE`] a vertex, parallel to the mesh's vertices).
pub fn prt_stream(bytes: Option<Arc<[u8]>>) -> StreamDesc {
    StreamDesc { kind: Some(StreamKind::Prt), layout: prt_stream_layout(), bytes, step: Some(StreamStep::Vertex) }
}

/// The layout id of the skinned vertex with the PRT stream bound beside it:
/// what every pass of a material built with [`Halo3MaterialExtras::prt`]
/// names (the executor skips a pass whose layout is not its mesh's).
pub fn prt_layout_id() -> VertexLayoutId {
    layout_id_with(&skinned_layout(), [&prt_stream(None)])
}

/// One object light as a `dynamic_light` pass reads it (the GL preview's
/// `PassLight`): `simple_lights`' first light, `Shadow_Projection` (a plain
/// column matrix into the gel's 0 to 1), and the gel.
#[derive(Debug, Clone)]
pub struct Halo3PassLight {
    pub rows: [[f32; 4]; 5],
    pub projection: [f32; 16],
    pub gel: Option<Arc<Image>>,
}

/// The header members put first in a translated block: the executor's
/// view-projection, eye and params (`stages/executor.rs`, `header`).
const HEADER_MEMBERS: &str = "    mat4 baboon_draw_view_projection;\n    vec4 baboon_draw_eye;\n    vec4 baboon_draw_params;\n";
const _: () = assert!(HEADER_BYTES == 64 + 16 + 16, "HEADER_MEMBERS must cover the executor's header exactly");

/// The line that opens a translated block (`core::hlsl::wgpu`, `declare`).
const BLOCK_OPENING: &str = "layout(std140, set = 0, binding = 0) uniform hlsl_Params {";

/// `stage` (a linked wgpu stage's GLSL) as the renderer draws it: the header
/// members first in its block, and in a vertex stage each write of
/// `gl_Position` followed by the y turn and, under `GlFixup`, the reversed
/// depth fix-up (`z = (w - z) / 2`: the GL preview's matrix puts near at
/// `-w`). A vertex stage with no `gl_Position` write is refused.
pub fn patch_stage(stage: &str, kind: Stage, depth: DepthConvention) -> Result<String, String> {
    let mut out = String::with_capacity(stage.len() + 256);
    let mut positions = 0;
    let mut blocks = 0;
    for line in stage.split_inclusive('\n') {
        out.push_str(line);
        let trimmed = line.trim();
        if trimmed == BLOCK_OPENING {
            out.push_str(HEADER_MEMBERS);
            blocks += 1;
        } else if kind == Stage::Vertex && trimmed.starts_with("gl_Position = ") && trimmed.ends_with(';') {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("    gl_Position.y = -gl_Position.y;\n");
            if depth == DepthConvention::GlFixup {
                out.push_str("    gl_Position.z = (gl_Position.w - gl_Position.z) * 0.5;\n");
            }
            positions += 1;
        }
    }
    if blocks > 1 {
        return Err(format!("{blocks} uniform blocks in one stage"));
    }
    if kind == Stage::Vertex && positions == 0 {
        return Err("a vertex stage that never writes gl_Position".to_owned());
    }
    Ok(if kind == Stage::Pixel && !blam_shade::interface::f17_off("ddy") { screen_y_derivatives_as_dx11(&out) } else { out })
}

/// `text` (a pixel stage) with its `dFdy` turned to DirectX 11's `ddy`.
/// [`patch_stage`] turns `gl_Position.y`, so the picture is drawn
/// upside down (the blit turns it upright) and a pixel's window y runs the
/// other way from the game's: `dFdy` is `−ddy`. Where the sign matters the
/// sources take a cross product of the two: `foliage.fx`'s
/// `calc_normal_from_position` (`−normalize(cross(ddx, ddy))`), whose
/// geometric normal picks a card's front or back lighting; turned, every
/// lit foliage face took its back face's light (Reach's pines near black,
/// F17). Every gen3+ wgpu stage goes through [`patch_stage`], so Halo 3,
/// ODST, Reach and Halo 4 all take it; the GL preview draws upright and
/// keeps its own.
pub fn screen_y_derivatives_as_dx11(text: &str) -> String {
    if !text.contains("dFdy(") {
        return text.to_owned();
    }
    let turned = text.replace("dFdy(", "hlsl_ddy(");
    let helpers = "float hlsl_ddy(float v) { return -dFdy(v); }\nvec2 hlsl_ddy(vec2 v) { return -dFdy(v); }\nvec3 hlsl_ddy(vec3 v) { return -dFdy(v); }\nvec4 hlsl_ddy(vec4 v) { return -dFdy(v); }\n";
    // After the leading directives (`#version`, `#extension`), before any
    // declaration that could call it.
    let mut at = 0;
    for line in turned.split_inclusive('\n') {
        if !line.trim_start().starts_with('#') {
            break;
        }
        at += line.len();
    }
    let mut out = String::with_capacity(turned.len() + helpers.len());
    out.push_str(&turned[..at]);
    out.push_str(helpers);
    out.push_str(&turned[at..]);
    out
}


/// The skinned vertex every object part is drawn from, at the attribute
/// locations of `core::hlsl::wgpu` (by semantic): position, texcoord,
/// normal, tangent, binormal, node indices and weights, all floats: the
/// preview's own vertex. `s_skinned_vertex` declares `float4 node_indices`
/// unless `DX_VERSION == 11`, and the translated stages read it as `vec4`
/// (round 1's gate: every pass refused a `uint4` stream). 88 bytes.
pub fn skinned_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: SKINNED_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 12),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 24),
            attribute("TANGENT0", VertexFormat::Float32x3, 32),
            attribute("BINORMAL0", VertexFormat::Float32x3, 44),
            attribute("BLENDINDICES0", VertexFormat::Float32x4, 56),
            attribute("BLENDWEIGHT0", VertexFormat::Float32x4, 72),
        ],
    }
}

/// Bytes of one [`skinned_layout`] vertex.
pub const SKINNED_STRIDE: u32 = 88;

/// The semantics [`skinned_layout`] feeds, with the types a stage may read
/// them as.
const SKINNED_SEMANTICS: [(&str, &[ValueType]); 7] = [
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BINORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("BLENDINDICES0", &[ValueType::Vec4]),
    ("BLENDWEIGHT0", &[ValueType::Vec4]),
];

/// The semantics [`prt_stream_layout`] adds, with the types a stage may read
/// them as (`static_prt_ambient_vs` reads its one coefficient as a `float`,
/// the linear one four, the quadratic three of each: the stream's first
/// attribute is four wide, a narrower input takes its first).
const PRT_SEMANTICS: [(&str, &[ValueType]); 3] = [
    ("BLENDWEIGHT1", &[ValueType::Float, ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("BLENDWEIGHT2", &[ValueType::Float, ValueType::Vec2, ValueType::Vec3]),
    ("BLENDWEIGHT3", &[ValueType::Float, ValueType::Vec2, ValueType::Vec3]),
];

/// Why a pass's attributes cannot be fed from [`skinned_layout`] (with the
/// PRT stream beside it when `prt`), if they cannot.
#[cfg(test)]
fn attributes_fed(interface: &WgpuInterface, prt: bool) -> Result<(), String> {
    attributes_fed_with(interface, prt, false)
}

/// The semantic [`vertex_color_stream_layout`] adds.
const VERTEX_COLOR_SEMANTICS: [(&str, &[ValueType]); 1] = [("TEXCOORD3", &[ValueType::Vec3])];

/// [`attributes_fed`], with the vertex colour stream beside the vertex when
/// `vertex_color`.
fn attributes_fed_with(interface: &WgpuInterface, prt: bool, vertex_color: bool) -> Result<(), String> {
    let prt_semantics: &[(&str, &[ValueType])] = if prt { &PRT_SEMANTICS } else { &[] };
    let color_semantics: &[(&str, &[ValueType])] = if vertex_color { &VERTEX_COLOR_SEMANTICS } else { &[] };
    for attribute in &interface.attributes {
        let Some((_, types)) = SKINNED_SEMANTICS.iter().chain(prt_semantics).chain(color_semantics).find(|(semantic, _)| *semantic == attribute.semantic) else {
            return Err(format!("it reads {}, which the skinned vertex has not", attribute.semantic));
        };
        if !types.contains(&attribute.ty) {
            return Err(format!("it reads {} as {:?}", attribute.semantic, attribute.ty));
        }
    }
    Ok(())
}

/// `gen3_blend_state` (`gen3/pipeline/blend.rs`), as `set_alpha_blend_mode_no_cache`
/// sets it: colour and alpha components.
fn blend_state(blend: Gen3Blend) -> Option<wgpu::BlendState> {
    use wgpu::BlendFactor as F;
    let component = |src, dst| wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add };
    let pair = |color: wgpu::BlendComponent, alpha: wgpu::BlendComponent| Some(wgpu::BlendState { color, alpha });
    match blend {
        Gen3Blend::Opaque | Gen3Blend::MotionBlurStatic | Gen3Blend::MotionBlurInhibit => None,
        Gen3Blend::Additive => pair(component(F::One, F::One), component(F::One, F::One)),
        Gen3Blend::Multiply => pair(component(F::Dst, F::Zero), component(F::DstAlpha, F::Zero)),
        Gen3Blend::AlphaBlend => pair(component(F::SrcAlpha, F::OneMinusSrcAlpha), component(F::SrcAlpha, F::OneMinusSrcAlpha)),
        Gen3Blend::InvAlphaBlend => pair(component(F::OneMinusSrcAlpha, F::SrcAlpha), component(F::OneMinusSrcAlpha, F::SrcAlpha)),
        Gen3Blend::DoubleMultiply => pair(component(F::Dst, F::Src), component(F::DstAlpha, F::SrcAlpha)),
        Gen3Blend::PreMultiplied | Gen3Blend::MultiplyAdd => {
            pair(component(F::One, F::OneMinusSrcAlpha), component(F::One, F::OneMinusSrcAlpha))
        }
        Gen3Blend::Maximum => {
            let max = wgpu::BlendComponent { src_factor: F::One, dst_factor: F::One, operation: wgpu::BlendOperation::Max };
            pair(max, max)
        }
        Gen3Blend::AddSrcTimesDstAlpha => pair(component(F::DstAlpha, F::One), component(F::DstAlpha, F::One)),
        Gen3Blend::AddSrcTimesSrcAlpha | Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha => {
            pair(component(F::SrcAlpha, F::One), component(F::SrcAlpha, F::One))
        }
    }
}

/// `gen3_adds_light`: modes that only add keep the target's alpha
/// (`gen3_set_blend` masks it).
fn adds_light(blend: Gen3Blend) -> bool {
    matches!(
        blend,
        Gen3Blend::Additive
            | Gen3Blend::Maximum
            | Gen3Blend::AddSrcTimesDstAlpha
            | Gen3Blend::AddSrcTimesSrcAlpha
            | Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha
    )
}

/// The state a material's pass draws under: the albedo and the opaque lit
/// pass as `albedo_pass` and `static_lighting` set GL (no blend, depth
/// tested `LEQUAL`, reversed here, and written, every channel); a blended lit
/// pass as `blended_material_state` with its mode (depth tested, not
/// written). Back faces are culled unless `two_sided` (`gen3_set_cull`).
pub fn pass_state(entry: EntryName, blend: Gen3Blend, two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    let all = wgpu::ColorWrites::ALL.bits() as u8;
    if entry == ALBEDO || blend == Gen3Blend::Opaque {
        return PassState { cull, ..PassState::opaque() };
    }
    let mask = if adds_light(blend) { wgpu::ColorWrites::COLOR.bits() as u8 } else { all };
    PassState { cull, write_mask: [mask; 4], ..PassState::blended(BlendKey::new(blend_state(blend))) }
}

/// The stencil reference an object's albedo pass writes:
/// `render_object_context` (MCC halo3.dll `0x1802B4BB8`, `0x1802B4C3D`) calls
/// `set_stencil_mode_with_value` (`0x1802782FC`) with mode 16
/// `_stencil_mode_object_rendering` and the value `0x20 + (alpha >> 3)`. The
/// 0x20 keeps decals off the object (the decals' mode 10 is `NOT_EQUAL 32`
/// over bit 32), and an unfaded object's alpha is 255, which gives 31.
/// The game adds 0x80 for a first-person object and 0x40 for one site's
/// flag. A level object has neither, so neither is modelled.
pub const OBJECT_ALBEDO_STENCIL_VALUE: u32 = 0x20 + (255 >> 3);

/// Mode 16 (`0x38188B81888FF040`), the stencil the objects' albedo pass draws
/// under, with [`OBJECT_ALBEDO_STENCIL_VALUE`] as its reference
/// ([`Halo3Material`]'s `stencil_reference`). The test is `GREATER_EQUAL`
/// over read mask `0x1F`: the fade against the stipple dither, which
/// Halo 3 here has none of, so 31 always passes. On pass it replaces over
/// write mask `0xE0`; on fail and on depth fail it keeps. So where the
/// object passes depth, bits 5–7 become 001. The structure writes 000
/// there (`level_frame::structure_albedo_stencil`).
pub fn object_albedo_stencil() -> StencilKey {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::GreaterEqual,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0x1F, write_mask: 0xE0 })
}

/// `_z_buffer_mode_decals`' pull toward the eye on the renderer's reversed
/// float depth (the level decals' constant, `decals::DECAL_FLOAT_BIAS`;
/// the GL preview's `polygon_offset(-0.5, -0.000005 · 2^24)` has no float
/// equivalent), slope 0.5 toward the eye.
pub fn decal_bias() -> DepthBiasKey {
    DepthBiasKey::new(super::decals::DECAL_FLOAT_BIAS, 0.5)
}

/// A pre-lighting decal's state, as `albedo_decals` sets GL for Halo 3:
/// the method's blend (`gen3_set_blend`) into the albedo target with every
/// channel written (`keeps_mask` is Reach's alone), the normal target masked
/// whole (`color_mask_draw_buffer(1, false, ..)`: only Halo 4's normal decals
/// write it), depth tested and not written, biased, culled as the model is.
pub fn decal_pass_state(blend: Gen3Blend, two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    PassState {
        blend: [BlendKey::new(blend_state(blend)), BlendKey::NONE, BlendKey::NONE, BlendKey::NONE],
        depth_write: false,
        cull,
        bias: decal_bias(),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, 0, 0, 0],
        ..PassState::default()
    }
}

/// A light's `dynamic_light` pass, as `dynamic_lights` sets GL: `ONE, ONE`
/// on colour and alpha, every channel written, depth tested and not written.
pub fn dynamic_light_state(two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        cull,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })))
    }
}

/// The shield impact's state (`shield_impact`: `gen3_set_blend(Additive)`
/// over the blended parts' state): `ONE, ONE` with the target's alpha kept,
/// depth tested and not written, culled as the frame culls.
pub fn shield_pass_state(two_sided: bool) -> PassState {
    pass_state(LIT, Gen3Blend::Additive, two_sided)
}

/// The camo pass, as `camo_state(false, ..)` sets GL for Halo 3 (whose
/// `Gen3Game::camo` is `active_camo.then_some(false)`: never the opaque
/// kind): `blended_material_state` with `SRC_ALPHA, ONE_MINUS_SRC_ALPHA`
/// on colour and alpha (`blend_func` sets both), every channel written,
/// depth tested (`LEQUAL`, reversed here) and not written, culled as the
/// model is (`render_active_camo_object_context`, halo3.dll 0x1806E4150).
pub fn camo_pass_state(two_sided: bool) -> PassState {
    let cull = if two_sided { CullKey::NONE } else { CullKey::BACK };
    PassState { cull, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::blended(BlendKey::new(blend_state(Gen3Blend::AlphaBlend))) }
}

/// `gen3_lit_pass`'s slot for a part whose mesh baked `kind`: ambient,
/// linear and quadratic are [`PRT_ENTRIES`] 0, 1 and 2; none draws the lit
/// pass.
pub fn prt_slot(kind: blam_sim::geometry::geometry_definitions::Gen3PrtKind) -> Option<usize> {
    use blam_sim::geometry::geometry_definitions::Gen3PrtKind;
    match kind {
        Gen3PrtKind::Ambient => Some(0),
        Gen3PrtKind::Linear => Some(1),
        Gen3PrtKind::Quadratic => Some(2),
        Gen3PrtKind::None => None,
    }
}

/// The text the GL preview's `pass_of` clamps after (`PRT_RAVI`): a
/// vertex's occlusion ratio, which only dims.
const PRT_RAVI: &str = "v_TEXCOORD7 = hlsl_result.prt_ravi_diff;";

/// `pass_of`'s `PRT_RAVI` patch on a translated vertex stage: the ratio
/// clamped to 1 right after it is written (the GL preview's own: the default
/// probe is lit nearly from one side, so on knobbly geometry a ratio of 100
/// would interpolate across pixels that are properly lit).
pub fn clamp_prt_ravi(stage: &str) -> String {
    stage.replace(PRT_RAVI, "v_TEXCOORD7 = hlsl_result.prt_ravi_diff;\n    v_TEXCOORD7.x = min(v_TEXCOORD7.x, 1.0);")
}

/// The camo pixel stage's read of what it hides, as the emitter writes
/// `active_camo_fx`'s `float3 true_scene_color= ldr_color;` (both back ends
/// alike: `Emitter::convert` truncates the same way).
const TRUE_SCENE_COLOR: &str = "vec3 l_true_scene_color = l_ldr_color.xyz;";

/// The camo pixel stage as the GL preview draws it (`gen3::shaders::pass`'s
/// `pass_of`, its `TRUE_SCENE_COLOR` patch): the game's camo reads the frame
/// ahead of its tone curve, the preview's copy of what lies behind has been
/// through it, so the read is the curve undone, the root of `1.5x - 0.5x³`.
/// A stage without the read is refused (a miss would draw the camo a curve
/// brighter than the oracle, silently).
pub fn undo_camo_tone_curve(stage: &str) -> Result<String, String> {
    if !stage.contains(TRUE_SCENE_COLOR) {
        return Err(format!("the camo stage has no `{TRUE_SCENE_COLOR}` to undo the tone curve on"));
    }
    Ok(stage.replace(TRUE_SCENE_COLOR, "vec3 l_true_scene_color = 2.0 * sin(asin(clamp(l_ldr_color.xyz, 0.0, 1.0)) / 3.0);"))
}

/// `k_ps_active_camo_factor` as `render_object_context` sets it (Ares
/// `render/render_objects.cpp` 1481-1486: the camo's strength, then
/// `g_screenspace_scale_x` and `_y`), fully on at unit scale. The GL
/// preview turns the third over (`[1, 1, -1, 0]`) because its screen runs
/// up; a wgpu pixel stage's screen runs down, as the game's does (the
/// emitter reads `gl_FragCoord`, top-left in wgpu, and `behind` is stored
/// top row first), so the game's own value stands.
pub const ACTIVE_CAMO_FACTOR: [f32; 4] = [1.0, 1.0, 1.0, 0.0];

/// The pass `entry` keeps its translation under, and the frame light it
/// draws (a [`DYNAMIC_LIGHTS`] entry), if any.
fn kept_entry(entry: EntryName) -> (EntryName, Option<usize>) {
    match DYNAMIC_LIGHTS.iter().position(|known| *known == entry) {
        Some(light) => (DYNAMIC_LIGHT, Some(light)),
        None => (entry, None),
    }
}

/// The GL preview's sampler for a texture (`gen3_apply_sampler`, and
/// `upload_image_linear` where the bake names none: a flat map wraps as its
/// image says, a cube clamps, a volume repeats, all trilinear).
pub fn sampler_state(texture: &Gen3Texture) -> SamplerState {
    match texture.sampler {
        Some(sampler) => baked_sampler(sampler),
        None => {
            let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
            let address = match &*texture.image {
                Image::Flat(image) => [wrap(image.repeat_x), wrap(image.repeat_y), wgpu::AddressMode::Repeat],
                Image::Cube { .. } => [wgpu::AddressMode::ClampToEdge; 3],
                Image::Volume { .. } => [wgpu::AddressMode::Repeat; 3],
            };
            SamplerState { address, filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] }
        }
    }
}

/// `gen3_apply_sampler`: the border is transparent black; anisotropic
/// filters are trilinear with a limit; the third axis takes the first's
/// address.
pub(in crate::app::model_preview) fn baked_sampler(sampler: Sampler) -> SamplerState {
    let address = |mode| match mode {
        BitmapAddressMode::Clamp => wgpu::AddressMode::ClampToEdge,
        BitmapAddressMode::Mirror => wgpu::AddressMode::MirrorRepeat,
        BitmapAddressMode::BlackBorder => wgpu::AddressMode::ClampToBorder,
        _ => wgpu::AddressMode::Repeat,
    };
    let (filter, anisotropy) = match sampler.filter {
        BitmapFilterMode::Point => (Filter::Point, 1),
        BitmapFilterMode::Bilinear | BitmapFilterMode::LightprobeTextureArray => (Filter::Bilinear, 1),
        BitmapFilterMode::Anisotropic2Expensive => (Filter::Anisotropic, 2),
        BitmapFilterMode::Anisotropic3Expensive => (Filter::Anisotropic, 3),
        BitmapFilterMode::Anisotropic4Expensive => (Filter::Anisotropic, 4),
        _ => (Filter::Trilinear, 1),
    };
    let [u, v] = sampler.address.map(address);
    let border = [u, v].contains(&wgpu::AddressMode::ClampToBorder).then_some([0.0; 4]);
    SamplerState { address: [u, v, u], filter, anisotropy, border, lod: sampler.mips }
}

/// sRGB-encoded byte to linear light.
pub(super) fn srgb_to_linear(byte: u8) -> f32 {
    let c = f32::from(byte) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Linear light to an sRGB-encoded byte.
fn linear_to_srgb(value: f32) -> u8 {
    let c = value.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (encoded * 255.0).round() as u8
}

/// The next level of an RGBA8 image, `width` by `height`: each texel the
/// mean of the up to four it covers, as `glGenerateMipmap` box-filters,
/// sRGB texels in linear light and signed ones (already as two's complement
/// bytes) as signed values.
pub fn next_level(rgba: &[u8], width: usize, height: usize, texels: ImageTexels) -> (Vec<u8>, usize, usize) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
            for channel in 0..4 {
                let samples = ys.iter().flat_map(|&sy| xs.iter().map(move |&sx| rgba[(sy * width + sx) * 4 + channel]));
                let value = match texels {
                    ImageTexels::Srgb if channel < 3 => linear_to_srgb(samples.map(srgb_to_linear).sum::<f32>() / 4.0),
                    ImageTexels::Signed => {
                        let sum: f32 = samples.map(|byte| f32::from(byte as i8)).sum();
                        ((sum / 4.0).round().clamp(-128.0, 127.0) as i8) as u8
                    }
                    _ => {
                        let sum: u32 = samples.map(u32::from).sum();
                        ((sum + 2) / 4) as u8
                    }
                };
                out[(y * w + x) * 4 + channel] = value;
            }
        }
    }
    (out, w, h)
}

/// The engine's signed texels, biased by 128 in the decode, back as two's
/// complement bytes (`gl/texture.rs`, `signed_bytes`).
fn texel_bytes(rgba: &[u8], texels: ImageTexels) -> Vec<u8> {
    match texels {
        ImageTexels::Signed => rgba.iter().map(|byte| byte.wrapping_sub(128)).collect(),
        _ => rgba.to_vec(),
    }
}

/// `image` and its levels as one chain of RGBA8 bytes: the stored levels
/// (MIP-RULE: already cut to the whole ones), else, for an image no bitmap
/// stores, a generated chain to 1×1.
fn chain(rgba: &[u8], width: usize, height: usize, stored: Option<Vec<&[u8]>>, texels: ImageTexels) -> (Vec<u8>, u32) {
    let mut bytes = texel_bytes(rgba, texels);
    let mut mips = 1;
    match stored {
        Some(levels) => {
            for level in levels {
                bytes.extend(texel_bytes(level, texels));
                mips += 1;
            }
        }
        None => {
            let (mut level, mut w, mut h) = (texel_bytes(rgba, texels), width, height);
            while w > 1 || h > 1 {
                let (next, nw, nh) = next_level(&level, w, h, texels);
                bytes.extend_from_slice(&next);
                (level, w, h) = (next, nw, nh);
                mips += 1;
            }
        }
    }
    (bytes, mips)
}

/// The wgpu format a decoded image's texels upload as (`gl_format`).
fn texel_format(texels: ImageTexels) -> wgpu::TextureFormat {
    match texels {
        ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
        ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
        ImageTexels::Signed => wgpu::TextureFormat::Rgba8Snorm,
    }
}

/// Where upload storage puts DirectX cube face `f`: the game's slots
/// (`gpu/texture.rs`, `CUBE_FACE_SLOTS`), so storage holds +X +Y -X -Y +Z -Z.
const CUBE_STORAGE_ORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// A decoded map, uploaded as the GL preview uploads it (`upload_image_linear`).
struct ImageSource {
    image: Arc<Image>,
    texels: ImageTexels,
    mips: Option<Arc<[Image]>>,
}

impl TextureSource for ImageSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        if !self.image.whole() {
            return Err("an image short of its size".to_owned());
        }
        // MIP-RULE: the levels the bitmap stores (the loader's, else its
        // decode's), up to one cut short, as `upload_image_linear` takes
        // them; a generated chain only for an image no bitmap stores.
        let levels = blam_render::rasterizer::rasterizer_textures::upload_levels(&self.image, self.mips.as_deref());
        let stored = levels.as_deref();
        let format = texel_format(self.texels);
        match &*self.image {
            Image::Flat(image) => {
                let levels = stored.map(|mips| {
                    mips.iter().filter_map(|mip| if let Image::Flat(mip) = mip { Some(mip.rgba.as_slice()) } else { None }).collect()
                });
                let (bytes, mips) = chain(&image.rgba, image.width, image.height, levels, self.texels);
                Ok(OwnedTexture::Raw {
                    format,
                    kind: TextureKind::D2,
                    width: image.width as u32,
                    height: image.height as u32,
                    mips,
                    order: SubresourceOrder::ChainMajor,
                    bytes,
                })
            }
            Image::Cube { size, faces } => {
                let mut bytes = Vec::new();
                let mut mips = 1;
                for face in CUBE_STORAGE_ORDER {
                    let levels = stored.map(|levels| {
                        levels
                            .iter()
                            .filter_map(|mip| if let Image::Cube { faces, .. } = mip { Some(faces[face].as_slice()) } else { None })
                            .collect()
                    });
                    let (face_bytes, face_mips) = chain(&faces[face], *size, *size, levels, self.texels);
                    bytes.extend(face_bytes);
                    mips = face_mips;
                }
                let side = *size as u32;
                Ok(OwnedTexture::Raw { format, kind: TextureKind::Cube, width: side, height: side, mips, order: SubresourceOrder::ChainMajor, bytes })
            }
            // A volume's stored levels (MIP-RULE), as GL uploads them; one
            // level for a volume no bitmap stores (its generated chain is not
            // ported: noise maps drawn near their own size).
            Image::Volume { width, height, depth, rgba } => {
                let mut bytes = texel_bytes(&rgba[..width * height * depth * 4], self.texels);
                let mut mips = 1;
                for level in stored.unwrap_or_default() {
                    if let Image::Volume { width, height, depth, rgba } = level {
                        bytes.extend(texel_bytes(&rgba[..width * height * depth * 4], self.texels));
                        mips += 1;
                    }
                }
                Ok(OwnedTexture::Raw {
                    format,
                    kind: TextureKind::D3(*depth as u32),
                    width: *width as u32,
                    height: *height as u32,
                    mips,
                    order: SubresourceOrder::ChainMajor,
                    bytes,
                })
            }
        }
    }
}

/// A game bitmap's stored blocks
/// ([`crate::app::model_preview::gen3::materials::StoredBlocks`]) as a
/// binding views them, uploaded as stored: `upload_texture` takes them
/// natively, or decodes them where the device cannot sample the format.
/// Holds the registered blocks its key names by address.
pub(in crate::app::model_preview) struct StoredBlocksSource {
    blocks: crate::app::model_preview::gen3::materials::StoredBlocks,
    _keyed: Arc<crate::app::model_preview::gen3::materials::StoredBlocks>,
}

/// `image`'s stored blocks as a texture read as `texels` mean it: its key
/// and source, where its decode came from a game bitmap (a flat, or a cube
/// or volume where `cube` allows), the image's texels never decoded on the
/// CPU.
pub(in crate::app::model_preview) fn stored_blocks_texture(image: &Image, texels: ImageTexels, cube: bool) -> Option<(TextureKey, Arc<dyn TextureSource>)> {
    let registered = crate::app::model_preview::gen3::materials::stored_blocks(image).filter(|blocks| cube || (!blocks.cube && blocks.depth.is_none()))?;
    let key = TextureKey::new(&format!("<blocks {:x}>\\{texels:?}", Arc::as_ptr(&registered) as usize), 0);
    let source = StoredBlocksSource { blocks: registered.viewed_as(texels), _keyed: registered };
    Some((key, Arc::new(source)))
}

impl TextureSource for StoredBlocksSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        self.blocks.load()
    }
}

/// One texel of `rgba` in every layer of `kind`: what a sampler reads where
/// its map is not drawn (`SamplerFallbacks`: white flat, black cube, volume
/// and array).
struct SolidSource {
    kind: InterfaceTextureKind,
}

impl SolidSource {
    fn rgba(kind: InterfaceTextureKind) -> [u8; 4] {
        match kind {
            InterfaceTextureKind::D2 => [255; 4],
            _ => [0, 0, 0, 255],
        }
    }
}

impl TextureSource for SolidSource {
    fn load(&self) -> Result<OwnedTexture, String> {
        let kind = match self.kind {
            InterfaceTextureKind::D2 => TextureKind::D2,
            InterfaceTextureKind::D2Array => TextureKind::D2Array(1),
            InterfaceTextureKind::Cube => TextureKind::Cube,
            InterfaceTextureKind::D3 => TextureKind::D3(1),
        };
        let bytes = Self::rgba(self.kind).repeat(kind.layers() as usize);
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind,
            width: 1,
            height: 1,
            mips: 1,
            order: SubresourceOrder::ChainMajor,
            bytes,
        })
    }
}

/// A texture as a pass binds it: its key, where its pixels come from, and
/// the sampler state it asks for.
pub type BoundTexture = (TextureKey, Arc<dyn TextureSource>, SamplerState);

/// The texture a pass's sampler `name` reads, the GL preview's way
/// (`draw_pass`'s texture loop): the albedo pass's targets, the material's
/// own map (the image an animation picks, as `uploaded_key` does), or the
/// fallback for its kind.
pub fn material_texture(gen3: &Gen3Material, name: &str, kind: InterfaceTextureKind, frame: Option<usize>) -> BoundTexture {
    let target = match name {
        "albedo_texture" | "ps_view_albedo" => Some(ALBEDO_TARGET),
        "normal_texture" | "ps_view_normal" => Some(NORMAL_TARGET),
        _ => None,
    };
    if let Some(target) = target {
        let texture = MaterialTexture::frame(target, SamplerState::point_clamp());
        return (texture.key, texture.source, texture.sampler);
    }
    if let Some(texture) = gen3.textures.iter().find(|texture| texture.uniform == name) {
        return gen3_texture(texture, frame);
    }
    let key = TextureKey::new(&format!("<halo3 solid {kind:?}>"), 0);
    let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] };
    (key, Arc::new(SolidSource { kind }), sampler)
}

/// The level stages whose draws may sample the scene depth: the two
/// transparent sorts, which hold it read-only (`level_frame::halo3_frame`).
const DEPTH_READ_ONLY_STAGES: [&str; 2] = [super::level_frame::SKY_TRANSPARENTS_STAGE, "halo3 transparents"];

/// Whether a draw in `stage` from `view` binds the scene depth for the soft
/// fade: a transparent sort of the level, drawn by the free camera, whose
/// depth (`near / distance`, no far plane, near [`FLYING_CAMERA_NEAR`]) is the
/// form `common.fx`'s patched `z_to_w` reads ([`INCLUDE_PATCHES`]).
///
/// [`FLYING_CAMERA_NEAR`]: blam_sim::camera::flying_camera::FLYING_CAMERA_NEAR
/// [`INCLUDE_PATCHES`]: blam_shade::shader_compiler::shader_include_gen3::INCLUDE_PATCHES
pub fn soft_fade_reads_depth(stage: &str, view: &View) -> bool {
    use blam_sim::camera::flying_camera::FLYING_CAMERA_NEAR;
    let p = &view.projection;
    DEPTH_READ_ONLY_STAGES.contains(&stage)
        && direct_depth_decode(view).is_some()
        && p[2][2] == 0.0
        && (p[3][2] - FLYING_CAMERA_NEAR).abs() <= FLYING_CAMERA_NEAR * 1e-5
}

/// How the frame's depth `d` turns back into the distance along the view
/// for `view`, when its matrix writes depth itself ([`DepthConvention::Direct`])
/// with a perspective w (`w = −z_view`): `(a, b)` with `1 / distance = a +
/// b·d`. The matrix writes `d = −A + B / distance` (`A` = `[2][2]`, `B` =
/// `[3][2]`), so `a = A / B`, `b = 1 / B`; the free camera's reversed
/// projection with no far plane gives `(0, 1 / near)`. `None` for the GL
/// form or a matrix of another shape. Reach's `depth constants` extern and
/// Halo 4's `psDepthConstants` are written from it.
pub fn direct_depth_decode(view: &View) -> Option<(f32, f32)> {
    let p = &view.projection;
    let perspective = p[2][3] == -1.0 && p[3][3] == 0.0 && p[0][3] == 0.0 && p[1][3] == 0.0;
    let b = p[3][2];
    (view.depth == DepthConvention::Direct && perspective && b.abs() > 1e-12).then(|| (p[2][2] / b, 1.0 / b))
}

/// `textures` (a pass's, one per `bindings`, in that order) with the soft fade's `depth_map`
/// on the scene depth, as the game binds it while it draws transparents
/// (`apply_soft_fade_on` samples it at the pixel: `use_soft_z` fades a
/// surface by how far in front of the depth it lies). Left unbound it was
/// the white placeholder, depth 1, the near plane, so every `use_soft_z`
/// surface faded out whole: s3d_lockout's lightning, storm clouds and
/// smoke. A material with a bitmap of its own by that name keeps it.
pub fn bind_soft_fade_depth<'a>(bindings: impl IntoIterator<Item = &'a TextureBinding>, own: &[Gen3Texture], textures: &mut [MaterialTexture]) {
    use blam_shade::shader_compiler::shader_include_gen3::SOFT_FADE_DEPTH;
    if own.iter().any(|texture| texture.uniform == SOFT_FADE_DEPTH) {
        return;
    }
    for (binding, texture) in bindings.into_iter().zip(textures.iter_mut()) {
        if binding.name == SOFT_FADE_DEPTH && binding.kind == InterfaceTextureKind::D2 {
            *texture = MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp());
        }
    }
}

/// `texture` as a pass binds it, at image `frame` of its frames (an
/// animation's pick; `None` the image itself, with its stored levels).
pub fn gen3_texture(texture: &Gen3Texture, frame: Option<usize>) -> BoundTexture {
    let index = frame.filter(|at| *at < texture.frames.len());
    let image = index.map_or_else(|| texture.image.clone(), |at| texture.frames[at].clone());
    // A chosen image has no stored levels of its own here.
    let mips = if index.is_some() { None } else { texture.mips.clone() };
    // A game bitmap goes up as its stored blocks, at full size with every
    // level, as the engines upload it (H4-WARTHOG); the decode is for what
    // has none.
    if let Some((key, source)) = stored_blocks_texture(&image, texture.texels, true) {
        return (key, source, sampler_state(texture));
    }
    let key = TextureKey::new(
        &format!("<halo3 image {:x}>\\{:?}{}", Arc::as_ptr(&image) as usize, texture.texels, if mips.is_some() { " stored" } else { "" }),
        index.unwrap_or(0) as u32,
    );
    let source: Arc<dyn TextureSource> = Arc::new(ImageSource { image, texels: texture.texels, mips });
    (key, source, sampler_state(texture))
}

/// The shield noise `settings` binds at sampler `binding`, as `draw_pass`
/// finds it: by the source name, a `LocalTexture_` prefix stripped
/// (`LOCAL_SAMPLER_2D(shield_impact_noise_texture1, 0)` translates as
/// `LocalTexture_shield_impact_noise_texture1`).
pub(in crate::app::model_preview) fn shield_noise<'a>(settings: &'a blam_sim::render_methods::render_method_types::Gen3ShieldSettings, binding: &str) -> Option<&'a Gen3Texture> {
    let bare = super::transparents::explicit_sampler_name(binding);
    settings.textures.iter().find(|texture| texture.uniform == bare)
}

/// A light's gel as the GL preview uploads it (`upload_image_linear` of
/// the gel, sRGB, no stored levels, no bake sampler: wrapped as the image
/// says, trilinear over a generated chain).
fn gel_texture(gel: &Arc<Image>) -> BoundTexture {
    let key = TextureKey::new(&format!("<halo3 gel {:x}>", Arc::as_ptr(gel) as usize), 0);
    let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
    let address = match &**gel {
        Image::Flat(image) => [wrap(image.repeat_x), wrap(image.repeat_y), wgpu::AddressMode::Repeat],
        Image::Cube { .. } => [wgpu::AddressMode::ClampToEdge; 3],
        Image::Volume { .. } => [wgpu::AddressMode::Repeat; 3],
    };
    let sampler = SamplerState { address, filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
    // A gel from a game bitmap goes up as its stored levels, as the game
    // creates every bitmap texture (MIP-RULE; H4-WARTHOG).
    if let Some((key, source)) = stored_blocks_texture(gel, ImageTexels::Srgb, true) {
        return (key, source, sampler);
    }
    (key, Arc::new(ImageSource { image: Arc::clone(gel), texels: ImageTexels::Srgb, mips: None }), sampler)
}

/// The sampler states a material's textures share slots by (S-2's
/// `states`): each texture of the material named with the id of its state,
/// the same id for equal states. Textures the material has not (the frame's
/// targets, fallbacks) are left out and get slots of their own.
pub fn sampler_groups(gen3: &Gen3Material) -> Vec<(String, u32)> {
    let mut states: Vec<SamplerState> = Vec::new();
    gen3.textures
        .iter()
        .map(|texture| {
            let state = sampler_state(texture);
            let id = states.iter().position(|known| *known == state).unwrap_or_else(|| {
                states.push(state);
                states.len() - 1
            });
            (texture.uniform.clone(), id as u32)
        })
        .collect()
}

/// A value one member of a block takes.
#[derive(Debug, Clone, PartialEq)]
pub enum MemberValue {
    Value(Gen3Value),
    /// A 4×4 matrix in the GL preview's upload order (`uniform_matrix_4_f32_slice`
    /// with no transpose): column-major, as std140 keeps a `mat4`.
    Matrix([f32; 16]),
}

fn put(bytes: &mut [u8], at: usize, word: [u8; 4]) {
    if let Some(slot) = bytes.get_mut(at..at + 4) {
        slot.copy_from_slice(&word);
    }
}

/// `value` written into `bytes` at `member`'s place, as the GL preview's
/// `set_value` would set it: floats into float members, an integer into a
/// float (converted), int or uint scalar, a float into an int scalar
/// (truncated), rows into an array of `vec4` (or into the `.x` of a widened
/// scalar array). A pairing `set_value` ignores is left zero.
pub fn write_member(bytes: &mut [u8], member: &UniformMember, value: &MemberValue) {
    let at = member.offset as usize;
    let float = |bytes: &mut [u8], at: usize, value: f32| put(bytes, at, value.to_le_bytes());
    match (member.ty, value) {
        (ValueType::Mat4, MemberValue::Matrix(m)) => {
            for (i, v) in m.iter().enumerate() {
                float(bytes, at + i * 4, *v);
            }
        }
        (ty, MemberValue::Value(Gen3Value::FloatArray(rows))) if member.count > 1 || matches!(ty, ValueType::Vec4) => {
            let width = match ty {
                ValueType::Float => 1,
                ValueType::Vec2 => 2,
                ValueType::Vec3 => 3,
                ValueType::Vec4 => 4,
                _ => return,
            };
            let stride = member.stride.max(16) as usize;
            for (i, row) in rows.iter().take(member.count as usize).enumerate() {
                for (c, v) in row.iter().take(width).enumerate() {
                    float(bytes, at + i * stride + c * 4, *v);
                }
            }
        }
        (ValueType::Float, MemberValue::Value(Gen3Value::Floats(v))) => float(bytes, at, v[0]),
        (ValueType::Vec2, MemberValue::Value(Gen3Value::Floats(v))) => (0..2).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Vec3, MemberValue::Value(Gen3Value::Floats(v))) => (0..3).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Vec4, MemberValue::Value(Gen3Value::Floats(v))) => (0..4).for_each(|c| float(bytes, at + c * 4, v[c])),
        (ValueType::Float, MemberValue::Value(Gen3Value::Integer(v))) => float(bytes, at, *v as f32),
        (ValueType::UInt, MemberValue::Value(Gen3Value::Integer(v))) => put(bytes, at, (*v as u32).to_le_bytes()),
        (ValueType::Int, MemberValue::Value(Gen3Value::Integer(v))) => put(bytes, at, v.to_le_bytes()),
        (ValueType::UInt, MemberValue::Value(Gen3Value::Floats(v))) => put(bytes, at, (v[0] as i32 as u32).to_le_bytes()),
        (ValueType::Int, MemberValue::Value(Gen3Value::Floats(v))) => put(bytes, at, (v[0] as i32).to_le_bytes()),
        _ => {}
    }
}

/// The node rows a block's `Nodes` (`count` rows, three a node) holds: the
/// pose's rows, each node placed by `transform` (the object's, a 4×3
/// column-major matrix; `None` where it stands at the origin), up to the
/// spare node, which stays at `transform` for geometry on no node (the GL
/// preview's `nodes`, and its `STILL_NODE_SLOT` patch).
pub fn node_rows(count: usize, pose: &[[f32; 4]], transform: Option<&[f32; 12]>) -> Vec<[f32; 4]> {
    let nodes = count / 3;
    let mut rows = vec![[0.0f32; 4]; nodes * 3];
    for node in 0..nodes {
        for row in 0..3 {
            rows[node * 3 + row][row] = 1.0;
        }
    }
    let spare = nodes.saturating_sub(1) * 3;
    let length = pose.len().min(spare);
    rows[..length].copy_from_slice(&pose[..length]);
    if let Some(t) = transform {
        // A row of the node's 3×4 matrix maps local to its parent; world =
        // T · node, rows of T from its columns.
        for node in rows.chunks_mut(3) {
            let original = [node[0], node[1], node[2]];
            for (r, out) in node.iter_mut().enumerate() {
                let tr = [t[r], t[3 + r], t[6 + r], t[9 + r]];
                for (c, value) in out.iter_mut().enumerate() {
                    let translation = if c == 3 { tr[3] } else { 0.0 };
                    *value = tr[0] * original[0][c] + tr[1] * original[1][c] + tr[2] * original[2][c] + translation;
                }
            }
        }
    }
    rows
}

/// What one object's passes read this frame: the engine's globals by
/// uniform name, the camera's matrices as the GL preview uploads them, and
/// the object's own state.
#[derive(Debug, Clone, Default)]
pub struct Halo3ObjectValues {
    /// `View_Projection`: the GL preview's `view_projection(camera)`, or a
    /// level view's matrix (whose depth convention the material was built
    /// for).
    pub view_projection: [f32; 16],
    /// `View`: forward, left, up and the eye in its columns (`view_matrix`).
    pub view: [f32; 16],
    pub camera_to_world: [f32; 16],
    /// The pose, three rows a node; empty for the bind pose.
    pub pose: Vec<[f32; 4]>,
    /// The object's placement (4×3, column major); `None` at the origin.
    pub transform: Option<[f32; 12]>,
    pub change_colors: [[f32; 3]; 4],
    /// The engine's globals (`plain_frame_values`) by uniform name, for the
    /// names [`Halo3Material::uniform_names`] gives.
    pub globals: HashMap<String, Gen3Value>,
    /// `bound_sphere`: centre and radius.
    pub bound_sphere: [f32; 4],
    pub time: f32,
    /// The object owning the material (0 the opened one), for animations.
    pub owner: u8,
    /// The owner's function values, which animations read.
    pub functions: Option<FunctionValues>,
    /// The frame's object lights, lit this frame, in the order the
    /// [`DYNAMIC_LIGHTS`] entries draw them (empty: none).
    pub lights: Arc<[Halo3PassLight]>,
    /// The frame's self shadow, which the self shadow passes read (`None`:
    /// off).
    pub self_shadow: Option<super::self_shadow::Halo3SelfShadow>,
    /// The frame target holding what the object hides (`Gen3Targets::behind`,
    /// copied before the object drew), which `scene_ldr_texture` and a
    /// material's screen maps read (`draw_pass`'s texture loop): the camo
    /// frame's (SW-H3c); `None` binds the plain fallback.
    pub behind: Option<TargetRef>,
    /// The shield impact this material's object draws this frame, if its
    /// shield shows (`shield_impact`'s per-object rule); `None`: no shield.
    pub shield: Option<Halo3ShieldDraw>,
}

/// What a material's shield impact pass reads beyond the frame's values
/// (`ShieldImpactDraw`, `draw_pass`'s shield values): the settings that win
/// (the object's model's own, else the global ones the material carries),
/// `shield_dynamic_quantities` (`gen3_shield_quantities`) and the object's
/// posed `bound_sphere` (`gen3_bound_sphere`; `None` keeps the preview's).
#[derive(Debug, Clone)]
pub struct Halo3ShieldDraw {
    pub settings: Arc<blam_sim::render_methods::render_method_types::Gen3ShieldSettings>,
    pub quantities: [f32; 4],
    pub bound: Option<[f32; 4]>,
}

/// What a level object's draws read beyond the view and the probe (B-7's
/// `LevelObject`): its change colours (the permutation it was given),
/// its world bounding sphere (`bound_sphere`), and its function values at
/// rest, which the render method's animations read by name: every name its
/// definition's functions make or read, evaluated as the game does
/// (`Halo3LevelObjects::function_values_at_rest`, Halo 3's exporters), and
/// a device's `position` and `power`. A name its functions never reach
/// (one a shader alone reads straight from the type) reads 0
/// `[not followed: the type's exporters are not listed into the map]`.
#[derive(Debug, Clone)]
pub struct Halo3LevelObjectState {
    pub change_colors: [[f32; 3]; 4],
    pub bound_sphere: [f32; 4],
    pub functions: Option<FunctionValues>,
    /// A turning gear machine's pose on the scene clock
    /// (`device_animation`); none draws the default pose.
    pub animation: Option<Arc<blam_sim::devices::devices::DeviceAnimation>>,
    /// A turning gear's function makings, for its values at its position
    /// on the scene clock ([`Self::functions_at`]).
    pub device: Option<Arc<blam_sim::devices::devices::DeviceFunctions>>,
}

impl Halo3LevelObjectState {
    /// Each of `objects`' values, by object index.
    pub fn of(objects: &super::objects::Halo3LevelObjects) -> Arc<[Self]> {
        Self::of_animated(objects, &[])
    }

    /// [`Self::of`], each object posed by its entry of `animations` (by
    /// object index; past its end, none).
    pub fn of_animated(objects: &super::objects::Halo3LevelObjects, animations: &[Option<Arc<blam_sim::devices::devices::DeviceAnimation>>]) -> Arc<[Self]> {
        objects
            .objects
            .iter()
            .enumerate()
            .map(|(index, o)| {
                let c = o.sphere.center;
                let own = objects.definition_of(index).is_some_and(|d| d.functions.is_some());
                let device = blam_sim::devices::devices::DeviceFunctions::of(objects, index);
                let functions = match (&device, o.device) {
                    (Some(device), Some(d)) => Some(device.values_at(d.position, blam_sim::objects::lights::OBJECT_FUNCTION_TIME)),
                    _ => own.then(|| objects.function_values_at_rest(index, &[], blam_sim::objects::lights::OBJECT_FUNCTION_TIME)),
                };
                let animation = animations.get(index).cloned().flatten();
                Self {
                    change_colors: o.change_colors,
                    bound_sphere: [c[0], c[1], c[2], o.sphere.radius],
                    functions,
                    device: device.filter(|_| animation.is_some()).map(Arc::new),
                    animation,
                }
            })
            .collect()
    }
}

impl Halo3LevelObjectState {
    /// The object's function values at scene time `time`: a turning gear's
    /// at its position then ([`blam_sim::devices::devices::DeviceFunctions`]),
    /// else the rest values.
    pub fn functions_at(&self, time: f32) -> Option<FunctionValues> {
        match (&self.device, &self.animation) {
            (Some(device), Some(animation)) => Some(device.values_at(animation.position_at(time), blam_sim::objects::lights::OBJECT_FUNCTION_TIME)),
            _ => self.functions.clone(),
        }
    }

    /// The function values a draw of `pick` reads at scene time `time` from
    /// the level's `objects` ([`Self::functions_at`] of the object it names);
    /// none without a table, for a draw that is no object's, or for an
    /// object with no functions (Reach's and Halo 4's level materials).
    pub fn functions_for(objects: Option<&[Self]>, pick: Option<blam_render::render::render_instance::PickId>, time: f32) -> Option<FunctionValues> {
        objects.and_then(|objects| Self::for_pick(objects, pick).functions_at(time))
    }

    /// The values of the object `pick` names, else the default (a draw
    /// that is no object's, or past the table).
    pub fn for_pick(objects: &[Self], pick: Option<blam_render::render::render_instance::PickId>) -> Self {
        match pick.map(|p| p.decode()) {
            Some(blam_render::render::render_picking::Picked::Object(index)) => objects.get(index as usize).cloned().unwrap_or_default(),
            _ => Self::default(),
        }
    }
}

impl Default for Halo3LevelObjectState {
    /// White change colours, a unit sphere at the origin, no functions
    /// (what a draw with no object takes).
    fn default() -> Self {
        Self { change_colors: [[1.0; 3]; 4], bound_sphere: [0.0, 0.0, 0.0, 1.0], functions: None, animation: None, device: None }
    }
}

/// `View`: forward, left, up and the eye in its columns, rowed for HLSL
/// (`gen3::pipeline::uniforms::view_matrix`); and `Camera_To_World`: right,
/// up, backward and the eye (`camera_to_world`), from `forward`, `up` and
/// `eye`.
pub fn camera_matrices(forward: [f32; 3], up: [f32; 3], eye: [f32; 3]) -> ([f32; 16], [f32; 16]) {
    // forward × up is right (y × z = x in the preview's frame).
    let right = [forward[1] * up[2] - forward[2] * up[1], forward[2] * up[0] - forward[0] * up[2], forward[0] * up[1] - forward[1] * up[0]];
    let columns = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
        let mut matrix = [0.0; 16];
        for row in 0..3 {
            matrix[row * 4] = a[row];
            matrix[row * 4 + 1] = b[row];
            matrix[row * 4 + 2] = c[row];
            matrix[row * 4 + 3] = eye[row];
        }
        matrix[15] = 1.0;
        matrix
    };
    let left = right.map(|x| -x);
    let backward = forward.map(|x| -x);
    (columns(forward, left, up), columns(right, up, backward))
}

/// What the engine's globals hold for an object in a level drawn from
/// `view`, by uniform name: `frame_value`'s constants (`gen3/pipeline/
/// uniforms.rs`, Halo 3's), the eye and target size from the view, and the
/// probe's lighting constants and dominant light (`light`; the GL preview's
/// defaults without one).
pub fn level_global(name: &str, view: &View, light: Option<&Halo3ObjectLight>) -> Option<Gen3Value> {
    let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
    if let Some(index) = name
        .strip_prefix("p_lighting_constant_")
        .or_else(|| name.strip_prefix("v_lighting_constant_"))
        .and_then(|index| index.parse::<usize>().ok())
    {
        return light.and_then(|light| light.constants.get(index).copied()).and_then(floats);
    }
    let [width, height] = view.size.map(|side| side.max(1) as f32);
    let eye = view.position;
    match name {
        "v_always_true" | "p_shader_pc_specular_enabled" | "actually_calc_albedo" | "pixel_kill_enabled" => Some(Gen3Value::Integer(1)),
        "Position_Compression_Scale" | "fade" => floats([1.0; 4]),
        "screenspace_xform" | "UV_Compression_Scale_Offset" | "ps_global_viewport_res_multipliers" => floats([1.0, 1.0, 0.0, 0.0]),
        // `DOMINANT_DIRECTION` and `DOMINANT_INTENSITY` where no probe lights it.
        "k_ps_dominant_light_direction" => {
            floats(light.map_or([0.0, 0.0, -1.0, 1.0], |l| [l.sample.dominant_direction[0], l.sample.dominant_direction[1], l.sample.dominant_direction[2], 1.0]))
        }
        "k_ps_dominant_light_intensity" => {
            floats(light.map_or([1.0; 4], |l| [l.sample.dominant_intensity[0], l.sample.dominant_intensity[1], l.sample.dominant_intensity[2], 1.0]))
        }
        "Camera_Position_PS" => floats([eye[0], eye[1], eye[2], 0.0]),
        "g_exposure" => floats([blam_sim::render::render_exposure::H3_RENDER_EXPOSURE, 128.0, 1.0, 1.0]),
        "g_alt_exposure" => floats([1.0, blam_sim::render::render_exposure::H3_RENDER_EXPOSURE, 0.0, 0.0]),
        "v_atmosphere_constant_1" => floats([0.0, 0.0, 0.0, -1.0]),
        "dynamic_environment_blend" => floats([1.0, 0.0, 0.0, 0.0]),
        "sprite" => floats([0.0, 0.0, 1.0, 1.0]),
        "simple_light_count" | "dynamic_light_shadowing" => Some(Gen3Value::Integer(0)),
        "ps_global_viewport_res" | "ps_global_render_resolution" | "texture_size" => floats([width, height, 0.0, 0.0]),
        "ps_global_render_pixel_size" => floats([1.0 / width, 1.0 / height, 0.0, 0.0]),
        "ps_global_viewport_bounds_uv" => floats([0.0, 0.0, 1.0, 1.0]),
        "k_ps_active_camo_factor" => floats(ACTIVE_CAMO_FACTOR),
        _ => None,
    }
}

/// What a level view gives an object draw over [`level_global`], by
/// uniform name: the seven `v_atmosphere_constant_*` (`atmosphere`, the
/// constants its render method fogs with: `Halo3LevelState::fog_constants`)
/// and the view's camera fx exposure (`g_exposure`, `g_alt_exposure` and
/// their `v_` twins, which the structure's draws read too:
/// `level_frame::halo3_global`). The game keeps one set of these per view
/// for every render method; without them an object (and the sky object)
/// drew unfogged at the fixed exposure.
pub fn level_view_value(name: &str, globals: &Halo3ViewGlobals, atmosphere: &AtmosphereConstants) -> Option<Gen3Value> {
    if let Some(n) = name.strip_prefix("v_atmosphere_constant_") {
        let index = if n == "extra" { 6 } else { n.parse::<usize>().ok()? };
        return atmosphere.get(index).copied().map(Gen3Value::Floats);
    }
    match name {
        "g_exposure" | "v_exposure" => Some(Gen3Value::Floats(globals.camera_fx.g_exposure())),
        "g_alt_exposure" | "v_alt_exposure" => Some(Gen3Value::Floats(globals.camera_fx.g_alt_exposure())),
        // `simple_lights.fx`: the view's simple lights, over `level_global`'s none.
        "simple_light_count" => Some(Gen3Value::Integer(globals.simple_lights.count as i32)),
        "simple_lights" => Some(Gen3Value::FloatArray(globals.simple_lights.rows.to_vec())),
        _ => None,
    }
}

/// One entry's pass and what it reads.
#[derive(Debug, Clone)]
struct EntryPass {
    entry: EntryName,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
}


/// A Halo 3 render method drawn on an object, with the GL preview's
/// resolved material (values, maps, change colours, animations).
pub struct Halo3Material {
    gen3: Arc<Gen3Material>,
    passes: Vec<EntryPass>,
    stages: Vec<ShaderStage>,
    /// The object view's values for this frame ([`Self::set_object`]);
    /// `None` in a level, whose draws take their own.
    object: Mutex<Option<Arc<Halo3ObjectValues>>>,
    /// The level's object probes, by `InstanceLighting::Probe` index.
    lights: Mutex<Option<Arc<[Halo3ObjectLight]>>>,
    /// The level's per-object values, by the object index a draw's
    /// instance names (`PickId::object`).
    objects: Mutex<Option<Arc<[Halo3LevelObjectState]>>>,
    /// Translated entries by name, for reports.
    entries: Vec<(EntryName, String)>,
    /// The self shadow's passes, if built ([`Halo3MaterialExtras::self_shadow`]).
    self_shadow: Option<super::self_shadow::SelfShadowPasses>,
    /// The self shadow's caster through the method's own alpha-tested
    /// `shadow_generate` ([`super::self_shadow::patch_self_shadow_generate`]),
    /// in place of the self shadow's depth-only caster.
    self_shadow_own: Option<EntryPass>,
    /// Why each PRT or camo pass asked for was left out.
    skipped: Vec<String>,
    /// The parts' node maps, by (mesh, part), where the object's skeleton
    /// passes what `Nodes` holds (`object_frame`'s split): a part's vertices
    /// index its map's slots, and its draw takes those nodes' rows.
    node_maps: Mutex<Option<Arc<Halo3NodeMaps>>>,
    /// How its render method fogs (`shader flags`; [`Fog::of`]).
    fog: Fog,
    /// The level whose view's per-view values (atmosphere, exposure) its
    /// draws take ([`Self::set_level`]); `None` outside a level.
    level: Mutex<Option<Arc<Halo3LevelState>>>,
}

/// Each part's node map, by (mesh, part): slot `k` is model node `map[k]`.
pub type Halo3NodeMaps = HashMap<(u32, u32), Arc<[usize]>>;

/// `pose` (three rows a model node) as a part's map lays its slots out:
/// slot `k` takes model node `map[k]`'s rows, identity where the pose has
/// none (as `node_rows` leaves a node past the pose).
pub fn mapped_pose(pose: &[[f32; 4]], map: &[usize]) -> Vec<[f32; 4]> {
    const STILL: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    map.iter().flat_map(|&node| pose.get(node * 3..node * 3 + 3).map_or(STILL, |rows| [rows[0], rows[1], rows[2]])).collect()
}

impl std::fmt::Debug for Halo3Material {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Halo3Material").field("entries", &self.entries).field("blend", &self.gen3.blend).finish()
    }
}

/// Tests' before/after shots: set, materials built after it cast their self
/// shadow through the depth-only caster, as before the own pass.
#[cfg(test)]
pub static SELF_SHADOW_OWN_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The entry the GL preview lights a method with (`compile_passes`): the
/// first of `static_sh`, `static_per_vertex` and `default` the definition
/// has, else `albedo`; `default` for a decal.
/// The render-method entry a vertex-coloured mesh's lit pass translates
/// (`_entry_point_vertex_color_lighting`'s name, Ares
/// `render/render_mesh.cpp:141`).
pub const VERTEX_COLOR_ENTRY_SOURCE: &str = "static_per_vertex_color";

pub fn lit_entry(definition: &RenderMethodDefinition) -> Option<&'static str> {
    if definition.is_decal() {
        return Some("default");
    }
    ["static_sh", "static_per_vertex", "default", "albedo"]
        .into_iter()
        .find(|entry| definition.entry_points.iter().any(|known| known == entry))
}

impl Halo3Material {

    /// [`Self::new`], with the passes `extras` asks for as `compile_passes`
    /// builds them: a decal's `default` entry (as [`DECAL`] before the
    /// lights, or as its lit pass after them: `render_pass`), and an opaque
    /// method's `dynamic_light` entry ([`DYNAMIC_LIGHTS`]).
    pub fn new_with(
        shaders: &mut Halo3Shaders,
        method: &RenderMethod,
        gen3: Arc<Gen3Material>,
        depth: DepthConvention,
        two_sided: bool,
        extras: Halo3MaterialExtras,
    ) -> Result<Self, String> {
        let definition = shaders
            .definition(&method.definition_path)
            .ok_or_else(|| format!("{} did not read", method.definition_path))?;
        let options: Vec<usize> = method.options.iter().map(|option| (*option).max(0) as usize).collect();
        if definition.name == "screen" {
            return Err("a screen shader draws over the picture, which the object frame does not".to_owned());
        }
        let decal = definition.is_decal();
        if decal && !extras.decals {
            return Err("a decal draws into the albedo target (`render_albedo_decals`), which this frame does not".to_owned());
        }
        let lit = if extras.vertex_color {
            // `_entry_point_vertex_color_lighting` (`render_mesh_part`'s remap).
            VERTEX_COLOR_ENTRY_SOURCE
        } else {
            lit_entry(&definition).ok_or_else(|| format!("{} has no lit entry", definition.path))?
        };
        if extras.vertex_color && !definition.entry_points.iter().any(|known| known == lit) {
            return Err(format!("{} has no {lit} entry, which a vertex-coloured mesh draws", definition.path));
        }
        let opaque = gen3.blend == Gen3Blend::Opaque;
        let has = |entry: &str| definition.entry_points.iter().any(|known| known == entry);
        let mut wanted: Vec<(EntryName, &str, PassState)> = Vec::new();
        if opaque && has("albedo") {
            let state = PassState { stencil: object_albedo_stencil(), ..pass_state(ALBEDO, gen3.blend, two_sided) };
            wanted.push((ALBEDO, "albedo", state));
        }
        if decal && !definition.after_lighting(&options) {
            // `render_albedo_decals` draws the lit pass over the albedo.
            wanted.push((DECAL, lit, decal_pass_state(gen3.blend, two_sided)));
        } else {
            let mut state = pass_state(LIT, gen3.blend, two_sided);
            // A post-lighting decal that blends draws among the
            // transparents with the decals' offset (`blended_transparents`);
            // an opaque one with the opaque parts, unbiased.
            if decal && !opaque {
                state.bias = decal_bias();
            }
            wanted.push((LIT, lit, state));
        }
        if extras.dynamic_light && opaque && has("dynamic_light") {
            wanted.push((DYNAMIC_LIGHT, "dynamic_light", dynamic_light_state(two_sided)));
        }
        if extras.prt && opaque {
            // `compile_passes`' `prt` slots: an opaque method's entries, lit
            // as its lit pass is (`static_lighting` draws them in its place).
            for (entry, source) in PRT_ENTRIES.into_iter().zip(PRT_SOURCES) {
                if has(source) {
                    wanted.push((entry, source, pass_state(LIT, gen3.blend, two_sided)));
                }
            }
        }
        if extras.camo && has("active_camo") {
            // `compile_passes` builds it for any method with the entry,
            // blended ones too (`draw_camo_batches` draws every part).
            wanted.push((ACTIVE_CAMO, "active_camo", camo_pass_state(two_sided)));
        }
        // The method's own `shadow_generate` (entry 10), which
        // `c_object_renderer::render_shadows_generate` (halo3.dll
        // 0x1802B485C; ODST atlas_tag_test 0x140978700) draws every caster
        // part with: built where it alpha-tests (its pixel stage clips), the
        // rest drawing the same depth through the shared caster
        // (`shadows::ShadowGenerateMaterial`).
        if opaque && !decal && has("shadow_generate") && super::shadows::alpha_tested(&definition, &options) {
            wanted.push((super::shadows::SHADOW_GENERATE, "shadow_generate", super::shadows::shadow_generate_state()));
        }
        let groups = sampler_groups(&gen3);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let layout = if extras.vertex_color {
            vertex_color_layout_id()
        } else if extras.prt {
            prt_layout_id()
        } else {
            skinned_layout().id()
        };
        let mut passes = Vec::new();
        let mut stages = Vec::new();
        let mut entries = Vec::new();
        let mut skipped = Vec::new();
        for (entry, name, state) in wanted {
            let prt = PRT_ENTRIES.contains(&entry);
            let mut own_stages = Vec::new();
            let build = || -> Result<EntryPass, String> {
                let translated = shaders.method_pass(&definition, &options, name, Halo3Vertex::Skinned, &states)?;
                let interface = translated.interface.clone().ok_or_else(|| format!("{name}: a pass without an interface"))?;
                attributes_fed_with(&interface, extras.prt, extras.vertex_color).map_err(|why| format!("{} {name}: {why}", definition.path))?;
                let mut stage_of = |id, kind: Stage| -> Result<_, String> {
                    let kept = shaders.stage(id).ok_or_else(|| format!("{name}: a stage S-2 did not keep"))?;
                    let mut text = patch_stage(&kept.source, kind, depth).map_err(|why| format!("{} {name}: {why}", definition.path))?;
                    if prt && kind == Stage::Vertex {
                        text = clamp_prt_ravi(&text);
                    }
                    if entry == ACTIVE_CAMO && kind == Stage::Pixel {
                        text = undo_camo_tone_curve(&text).map_err(|why| format!("{} {name}: {why}", definition.path))?;
                    }
                    let stage = ShaderStage {
                        label: "halo3 object",
                        source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel },
                        entry: "main".to_owned(),
                    };
                    let id = stage.id();
                    own_stages.push(stage);
                    Ok(id)
                };
                let vertex = stage_of(translated.vertex, Stage::Vertex)?;
                let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
                let pass = PassRef { vertex, fragment, layout, interface: Some(interface.clone()), state };
                Ok(EntryPass { entry, pass, interface })
            };
            match build() {
                Ok(pass) => {
                    passes.push(pass);
                    stages.append(&mut own_stages);
                    entries.push((entry, name.to_owned()));
                }
                // The PRT and camo passes are SW-H3c's additions: one that
                // does not translate leaves the part to its lit pass (and the
                // camo undrawn), noted, rather than the whole material out.
                Err(why) if prt || entry == ACTIVE_CAMO || entry == super::shadows::SHADOW_GENERATE => skipped.push(why),
                Err(why) => return Err(why),
            }
        }
        // `render_object_shield_impact`'s passes, for a material the GL
        // preview gave the shield (`gen3_shield`): `shield_impact`, and
        // `shield_impact_procedural_uv` where the kit has it (ODST).
        if extras.shield && gen3.shield.is_some() {
            for (entry, file) in [(SHIELD_IMPACT, "shield_impact"), (SHIELD_IMPACT_PROCEDURAL, "shield_impact_procedural_uv")] {
                let mut own_stages = Vec::new();
                let mut build = || -> Result<EntryPass, String> {
                    let translated = shaders.object_explicit(file, &[])?;
                    let interface = translated.interface.clone().ok_or_else(|| format!("{file}: a pass without an interface"))?;
                    attributes_fed_with(&interface, extras.prt, extras.vertex_color).map_err(|why| format!("{file}: {why}"))?;
                    let mut stage_of = |id, kind: Stage| -> Result<_, String> {
                        let kept = shaders.stage(id).ok_or_else(|| format!("{file}: a stage S-2 did not keep"))?;
                        let text = patch_stage(&kept.source, kind, depth).map_err(|why| format!("{file}: {why}"))?;
                        let stage = ShaderStage {
                            label: "halo3 shield impact",
                            source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel },
                            entry: "main".to_owned(),
                        };
                        let id = stage.id();
                        own_stages.push(stage);
                        Ok(id)
                    };
                    let vertex = stage_of(translated.vertex, Stage::Vertex)?;
                    let fragment = translated.fragment.map(|id| stage_of(id, Stage::Pixel)).transpose()?;
                    let pass = PassRef { vertex, fragment, layout, interface: Some(interface.clone()), state: shield_pass_state(two_sided) };
                    Ok(EntryPass { entry, pass, interface })
                };
                match build() {
                    Ok(pass) => {
                        passes.push(pass);
                        stages.append(&mut own_stages);
                        entries.push((entry, file.to_owned()));
                    }
                    // Halo 3's kit has no procedural pass: only ODST's settings ask for it.
                    Err(_) if entry == SHIELD_IMPACT_PROCEDURAL => {}
                    Err(why) => skipped.push(why),
                }
            }
        }
        let self_shadow = extras.self_shadow.then(|| super::self_shadow::SelfShadowPasses::new(depth, two_sided).with_layout(layout));
        if let Some(own) = &self_shadow {
            stages.extend(own.stages().into_iter().cloned());
        }
        // The self shadow's caster is the object's shadow generate (entry
        // 10, the method's own `shadow_generate`): where the method built
        // its alpha-tested pass, the self shadow casts through it too.
        let mut self_shadow_own = None;
        #[cfg(test)]
        let own_off = SELF_SHADOW_OWN_OFF.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        let own_off = false;
        if self_shadow.is_some() && !own_off && passes.iter().any(|pass: &EntryPass| pass.entry == super::shadows::SHADOW_GENERATE) {
            let mut build = || -> Result<(EntryPass, Vec<ShaderStage>), String> {
                let translated = shaders.method_pass(&definition, &options, "shadow_generate", Halo3Vertex::Skinned, &states)?;
                let interface = translated.interface.clone().ok_or("shadow_generate: a pass without an interface")?;
                let kept = shaders.stage(translated.vertex).ok_or("shadow_generate: a stage S-2 did not keep")?;
                let vertex_text = super::self_shadow::patch_self_shadow_generate(&kept.source)?;
                let fragment_id = translated.fragment.ok_or("shadow_generate: no pixel stage")?;
                let kept = shaders.stage(fragment_id).ok_or("shadow_generate: a stage S-2 did not keep")?;
                let fragment_text = patch_stage(&kept.source, Stage::Pixel, depth)?;
                let stage = |text: String, fragment: bool| ShaderStage { label: "halo3 self shadow own", source: StageSource::Glsl { source: Arc::from(text), fragment }, entry: "main".to_owned() };
                let (vertex, fragment) = (stage(vertex_text, false), stage(fragment_text, true));
                let pass = PassRef {
                    vertex: vertex.id(),
                    fragment: Some(fragment.id()),
                    layout,
                    interface: Some(interface.clone()),
                    state: super::self_shadow::self_shadow_generate_state(two_sided),
                };
                Ok((EntryPass { entry: super::self_shadow::SELF_SHADOW_GENERATE, pass, interface }, vec![vertex, fragment]))
            };
            match build() {
                Ok((pass, own_stages)) => {
                    stages.extend(own_stages);
                    self_shadow_own = Some(pass);
                }
                Err(why) => skipped.push(format!("{} self shadow shadow_generate: {why}", definition.path)),
            }
        }
        Ok(Self {
            gen3,
            passes,
            stages,
            object: Mutex::new(None),
            lights: Mutex::new(None),
            objects: Mutex::new(None),
            entries,
            self_shadow,
            self_shadow_own,
            skipped,
            node_maps: Mutex::new(None),
            fog: Fog::of(method),
            level: Mutex::new(None),
        })
    }

    /// Whether it draws as a pre-lighting decal ([`DECAL`]).
    pub fn decal(&self) -> bool {
        self.entry_pass(DECAL).is_some()
    }

    /// Whether it draws the object's lights ([`DYNAMIC_LIGHTS`]).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn lights_dynamically(&self) -> bool {
        self.entry_pass(DYNAMIC_LIGHT).is_some()
    }

    /// Whether its self shadow casts through its own `shadow_generate`.
    #[cfg(test)]
    pub fn casts_own_self_shadow(&self) -> bool {
        self.self_shadow_own.is_some()
    }

    /// Whether it draws the self shadow's passes.
    pub fn casts_self_shadow(&self) -> bool {
        self.self_shadow.is_some()
    }

    /// Whether it draws the camo pass ([`ACTIVE_CAMO`]).
    pub fn draws_camo(&self) -> bool {
        self.entry_pass(ACTIVE_CAMO).is_some()
    }

    /// Whether it draws the shield impact ([`SHIELD_IMPACT`]).
    pub fn draws_shield(&self) -> bool {
        self.entry_pass(SHIELD_IMPACT).is_some()
    }

    /// The global shield settings the GL preview gave it (`gen3_shield`),
    /// which an object's own model's override replaces.
    pub fn shield_settings(&self) -> Option<&Arc<blam_sim::render_methods::render_method_types::Gen3ShieldSettings>> {
        self.gen3.shield.as_ref().map(|shield| &shield.settings)
    }

    /// The pass [`SHIELD_IMPACT`] draws with `values`: none unless the
    /// object's shield shows; the procedural-UV pass where its settings
    /// ask for it and the material has one (`shield_impact`'s choice).
    fn shield_entry(&self, values: Option<&Halo3ObjectValues>) -> Option<EntryName> {
        let shield = values?.shield.as_ref()?;
        let procedural = shield.settings.procedural && self.entry_pass(SHIELD_IMPACT_PROCEDURAL).is_some();
        let entry = if procedural { SHIELD_IMPACT_PROCEDURAL } else { SHIELD_IMPACT };
        self.entry_pass(entry).map(|_| entry)
    }

    /// The object view's values for this frame, if set.
    fn object_values(&self) -> Option<Arc<Halo3ObjectValues>> {
        self.object.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The PRT entry its parts of PRT slot `slot` draw in place of [`LIT`]
    /// (`gen3_lit_pass`: the slot's pass where the method built one).
    pub fn prt_entry(&self, slot: usize) -> Option<EntryName> {
        let entry = *PRT_ENTRIES.get(slot)?;
        self.entry_pass(entry).map(|_| entry)
    }

    /// Why each PRT or camo pass asked for was left out (the part then
    /// draws its lit pass; the camo, nothing).
    pub fn skipped(&self) -> &[String] {
        &self.skipped
    }

    /// The material's stages into `cache`, which must hold them before a
    /// frame draws the material.
    pub fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.stages {
            cache.register(stage.clone());
        }
    }

    /// Whether its parts draw among the transparents.
    pub fn blended(&self) -> bool {
        self.gen3.blend != Gen3Blend::Opaque
    }

    /// Its sort layer as the GL preview's blended sort reads it
    /// (`layered_distance(material.sort_layer, ..)`).
    pub fn gl_sort_layer(&self) -> blam_sim::render::render_quads::GlobalSortLayer {
        self.gen3.sort_layer
    }

    /// The entries it draws, with the render-method entry each translates.
    #[cfg(test)]
    pub fn entries(&self) -> &[(EntryName, String)] {
        &self.entries
    }

    /// Every uniform its passes read, by name: what
    /// [`Halo3ObjectValues::globals`] should answer.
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

    /// The node slots its passes' `Nodes` hold, if any reads them: the last
    /// is the spare node, for vertices with no weight.
    pub fn node_slots(&self) -> Option<usize> {
        self.passes
            .iter()
            .filter_map(|pass| pass.interface.block.as_ref())
            .flat_map(|block| block.members.iter())
            .find(|member| member.name == "Nodes")
            .map(|member| member.count as usize / 3)
    }

    /// `name`'s value, in `draw_pass`'s order: the camera's matrices and the
    /// nodes first, the light a `dynamic_light` pass draws (`light`), then the
    /// object's change colour, the engine's globals, the material's own
    /// value, and its animations over whichever won.
    fn value(&self, name: &str, values: &Halo3ObjectValues, light: Option<&Halo3PassLight>, shield: Option<&Halo3ShieldDraw>) -> Option<MemberValue> {
        // The shield impact's draw: its settings' values, its quantities and
        // the object's sphere over whatever else would answer (`draw_pass`
        // sets them after the others).
        if let Some(shield) = shield {
            if let Some(value) = shield.settings.values.get(name) {
                return Some(MemberValue::Value(value.clone()));
            }
            match name {
                "shield_dynamic_quantities" => return Some(MemberValue::Value(Gen3Value::Floats(shield.quantities))),
                "bound_sphere" => return Some(MemberValue::Value(Gen3Value::Floats(shield.bound.unwrap_or(values.bound_sphere)))),
                _ => {}
            }
        }
        match (name, light) {
            // `draw_pass`: the light's rows, else nothing (Halo 3 has no
            // inline lights in the object view).
            ("simple_lights", Some(light)) => return Some(MemberValue::Value(Gen3Value::FloatArray(light.rows.to_vec()))),
            ("simple_lights", None) => return None,
            ("Shadow_Projection", Some(light)) => return Some(MemberValue::Matrix(light.projection)),
            ("Shadow_Projection", None) => return None,
            // The dynamic pass borrows this constant for its gel's xform.
            ("p_lighting_constant_4", Some(_)) => return Some(MemberValue::Value(Gen3Value::Floats([1.0, 1.0, 0.0, 0.0]))),
            _ => {}
        }
        match name {
            "View_Projection" => return Some(MemberValue::Matrix(values.view_projection)),
            "View" => return Some(MemberValue::Matrix(values.view)),
            "Camera_To_World" => return Some(MemberValue::Matrix(values.camera_to_world)),
            "bound_sphere" => return Some(MemberValue::Value(Gen3Value::Floats(values.bound_sphere))),
            _ => {}
        }
        let change_color = self.gen3.change_colors.iter().find(|(uniform, _)| uniform == name).map(|(_, channel)| {
            let [r, g, b] = values.change_colors.get(*channel).copied().unwrap_or([1.0; 3]);
            Gen3Value::Floats([r, g, b, 1.0])
        });
        // The `tree animation timer` extern, from the draw's time.
        let tree = (name == crate::app::model_preview::next::games::reach::materials::TREE_ANIMATION_COEFF)
            .then(|| Gen3Value::Floats([blam_sim::render::parameter_animation_gen3::halo3_tree_animation_timer(values.time), 0.0, 0.0, 0.0]));
        let mut value = change_color
            .or(tree)
            .or_else(|| values.globals.get(name).cloned())
            .or_else(|| self.gen3.values.get(name).cloned())
            .or_else(|| crate::app::model_preview::gen3::materials::unbound_xform(name));
        for animation in self.gen3.animations.iter().filter(|animation| animation.uniform == name) {
            let mut slot = match value {
                Some(Gen3Value::Floats(slot)) => slot,
                _ => [0.0; 4],
            };
            animation.apply(&mut slot, values.time, u16::from(values.owner), values.functions.as_ref());
            value = Some(Gen3Value::Floats(slot));
        }
        value.map(MemberValue::Value)
    }

    /// `block` as this material fills it for `values`, lit by `light`.
    fn block_bytes(&self, block: &UniformBlock, values: &Halo3ObjectValues, light: Option<&Halo3PassLight>, shield: Option<&Halo3ShieldDraw>) -> Vec<u8> {
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if member.name == "Nodes" {
                let rows = node_rows(member.count as usize, &values.pose, values.transform.as_ref());
                write_member(&mut bytes, member, &MemberValue::Value(Gen3Value::FloatArray(rows)));
                continue;
            }
            if let Some(value) = self.value(&member.name, values, light, shield) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    /// The object view's values for this frame: every draw of the material
    /// takes them as they are (the GL preview's matrices, pose, globals and
    /// functions), whatever its view or instance.
    pub fn set_object(&self, values: Halo3ObjectValues) {
        *self.object.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(values));
    }

    /// The parts' node maps (`object_frame`'s split); `None`: the
    /// vertices name the skeleton's nodes themselves.
    pub fn set_node_maps(&self, maps: Option<Arc<Halo3NodeMaps>>) {
        *self.node_maps.lock().unwrap_or_else(PoisonError::into_inner) = maps;
    }

    /// [`Self::draw_values`] with the pose laid out by the drawn part's
    /// node map, if it has one.
    fn mapped_values(&self, draw: &DrawContext<'_>) -> Arc<Halo3ObjectValues> {
        let values = self.draw_values(draw);
        let maps = self.node_maps.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match maps.as_deref().and_then(|maps| maps.get(&(draw.mesh.0, draw.part))) {
            Some(map) => Arc::new(Halo3ObjectValues { pose: mapped_pose(&values.pose, map), ..(*values).clone() }),
            None => values,
        }
    }

    /// A level's object probes (B-7's `Halo3LevelObjects::lights`): a draw
    /// whose instance is lit by `InstanceLighting::Probe(i)` reads light `i`.
    pub fn set_lights(&self, lights: Arc<[Halo3ObjectLight]>) {
        *self.lights.lock().unwrap_or_else(PoisonError::into_inner) = Some(lights);
    }

    /// The level whose per-view values its draws take: the view's
    /// atmosphere constants as its render method fogs ([`Fog`]; the game
    /// sets them for every render method alike,
    /// `render_method_submit_volatile_per_shader`) and the view's camera fx
    /// exposure ([`level_view_value`]), over [`level_global`]'s stand-ins.
    pub fn set_level(&self, state: Arc<Halo3LevelState>) {
        *self.level.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
    }

    /// A level's per-object values (by object index, as the draws'
    /// instances name their object through `PickId::object`): each draw of
    /// an object takes its change colours, bounding sphere and function
    /// values.
    pub fn set_objects(&self, objects: Arc<[Halo3LevelObjectState]>) {
        *self.objects.lock().unwrap_or_else(PoisonError::into_inner) = Some(objects);
    }

    /// What one draw reads: the object view's values if set, else the
    /// level's from the draw's view, its instance's placement and probe,
    /// and its object's own values.
    fn draw_values(&self, draw: &DrawContext<'_>) -> Arc<Halo3ObjectValues> {
        if let Some(object) = self.object.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            return object;
        }
        let lights = self.lights.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let instance = draw.scene.instances.get(draw.instance as usize);
        let light = match instance.map(|instance| instance.lighting) {
            Some(InstanceLighting::Probe(index)) => lights.as_deref().and_then(|lights| lights.get(index as usize)),
            _ => None,
        };
        let view = draw.view;
        let vp = view.view_projection();
        let view_projection: [f32; 16] = std::array::from_fn(|i| vp[i / 4][i % 4]);
        // World to camera, OpenGL's way: its rows are right, up and backward.
        let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
        let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
        let level = self.level.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let fogged = level.as_deref().map(|state| {
            let globals = state.view();
            let atmosphere = state.fog_constants(self.fog, &globals);
            (globals, atmosphere)
        });
        // The chocolate mountain's scale follows the view's render exposure
        // (`m_render_exposure`); a light without a minimum is unchanged.
        let mountain_light = match (light, fogged.as_ref()) {
            (Some(l), Some((globals, _))) if l.mountain_min_luminance > 0.0 => Some(Halo3ObjectLight { constants: l.constants_at(globals.camera_fx.render_exposure()), ..*l }),
            _ => None,
        };
        let light = mountain_light.as_ref().or(light);
        let globals = self
            .uniform_names()
            .into_iter()
            .filter_map(|name| {
                let value = fogged.as_ref().and_then(|(globals, atmosphere)| level_view_value(name, globals, atmosphere));
                value.or_else(|| level_global(name, view, light)).map(|value| (name.to_owned(), value))
            })
            .collect();
        let objects = self.objects.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let own = Halo3LevelObjectState::for_pick(objects.as_deref().unwrap_or(&[]), instance.map(|i| i.pick));
        // A turning gear's pose at the view's time; else the default pose.
        let pose = own.animation.as_ref().map(|a| a.rows_at(draw.scene.constants.view.time).to_vec()).unwrap_or_default();
        Arc::new(Halo3ObjectValues {
            view_projection,
            view: view_matrix,
            camera_to_world,
            pose,
            transform: instance.and_then(|_| draw.scene.placed(draw.instance)),
            change_colors: own.change_colors,
            globals,
            bound_sphere: own.bound_sphere,
            time: draw.scene.constants.view.time,
            owner: 0,
            functions: own.functions_at(draw.scene.constants.view.time),
            lights: Arc::from([]),
            self_shadow: None,
            behind: None,
            shield: None,
        })
    }

    /// `interface`'s textures in binding order, each with the sampler of the
    /// slot its position names (the executor binds texture `i`'s sampler at
    /// sampler binding `i`, which the shader reads as slot `i`).
    fn pass_textures(&self, interface: &WgpuInterface, values: &Halo3ObjectValues, light: Option<&Halo3PassLight>, shield: Option<&Halo3ShieldDraw>) -> Vec<MaterialTexture> {
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let resolved: Vec<(BoundTexture, u32)> = bindings
            .iter()
            .map(|binding| {
                if binding.name == GEL_TEXTURE
                    && let Some(gel) = light.and_then(|light| light.gel.as_ref())
                {
                    return (gel_texture(gel), binding.sampler_slot);
                }
                // The shield's noise, from the settings that win (`draw_pass`:
                // an object's own override binds its own noise). The shader
                // declares it `LOCAL_SAMPLER_2D(shield_impact_noise_texture1, 0)`,
                // which the translator names `LocalTexture_shield_impact_noise_texture1`;
                // `draw_pass` strips that prefix to find the settings' map
                // (switch-failures-3: matched unstripped, both noises bound the
                // solid placeholder, and the plasma came out flat).
                if let Some(noise) = shield.and_then(|shield| shield_noise(&shield.settings, &binding.name)) {
                    return (gen3_texture(noise, None), binding.sampler_slot);
                }
                // `draw_pass`: `scene_ldr_texture` and the material's screen
                // maps read `behind`. A screen map samples with its own
                // parameter's sampler, as the game sets it before binding the
                // extern; `scene_ldr_texture` clamped and bilinear (Ares
                // `submit_extern_texture`).
                if let Some(behind) = values.behind
                    && (binding.name == SCENE_LDR_TEXTURE || self.gen3.screen_maps.iter().any(|map| binding.name.ends_with(map.as_str())))
                {
                    let sampler = super::object_screen_shaders::picture_sampler(&self.gen3.textures, &binding.name);
                    let texture = MaterialTexture::frame(behind, sampler);
                    return ((texture.key, texture.source, texture.sampler), binding.sampler_slot);
                }
                let frame = self.animated_frame(&binding.name, values);
                (material_texture(&self.gen3, &binding.name, binding.kind, frame), binding.sampler_slot)
            })
            .collect();
        resolved
            .iter()
            
            .map(|((key, source, own), _)| {
                // Each texture its own state: the executor binds a slot with
                // its first member's, and a slot groups only equal states.
                MaterialTexture { key: key.clone(), sampler: *own, source: source.clone() }
            })
            .collect()
    }

    /// The image a `FrameIndex` animation picks for `uniform` (`uploaded_key`).
    fn animated_frame(&self, uniform: &str, values: &Halo3ObjectValues) -> Option<usize> {
        let count = self.gen3.textures.iter().find(|texture| texture.uniform == uniform).map_or(0, |texture| texture.frames.len());
        if count == 0 {
            return None;
        }
        self.gen3
            .animations
            .iter()
            .find(|animation| animation.writes == Gen3Animated::Frame && animation.uniform == uniform)
            .map(|animation| animation.frame(count, values.time, u16::from(values.owner), values.functions.as_ref()))
    }

    /// The pass `entry` draws (a [`DYNAMIC_LIGHTS`] entry: the
    /// `dynamic_light` pass).
    fn entry_pass(&self, entry: EntryName) -> Option<&EntryPass> {
        let (kept, _) = kept_entry(entry);
        self.passes.iter().find(|pass| pass.entry == kept)
    }

    /// The frame light `entry` draws, among `values`' lights.
    fn entry_light(entry: EntryName, values: &Halo3ObjectValues) -> Option<Halo3PassLight> {
        kept_entry(entry).1.and_then(|light| values.lights.get(light).cloned())
    }
}

impl MaterialPasses for Halo3Material {
    /// The entry's pass on the skinned vertex, whatever `vertex` the
    /// executor names: an object's mesh is the skinned vertex.
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        if entry == super::self_shadow::SELF_SHADOW_GENERATE
            && let Some(own) = &self.self_shadow_own
        {
            return Some(own.pass.clone());
        }
        if super::self_shadow::SelfShadowPasses::answers(entry) {
            return self.self_shadow.as_ref().and_then(|own| own.pass(entry));
        }
        if entry == SHIELD_IMPACT {
            let entry = self.shield_entry(self.object_values().as_deref())?;
            return self.entry_pass(entry).map(|pass| pass.pass.clone());
        }
        self.entry_pass(entry).map(|pass| pass.pass.clone())
    }

    /// Never: every draw's block holds its own instance's nodes and probe.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry == super::self_shadow::SELF_SHADOW_GENERATE
            && let Some(own) = &self.self_shadow_own
        {
            return self.pass_textures(&own.interface, &self.draw_values(draw), None, None);
        }
        if super::self_shadow::SelfShadowPasses::answers(entry) {
            return super::self_shadow::SelfShadowPasses::textures(entry);
        }
        let values = self.draw_values(draw);
        let (entry, shield) = if entry == SHIELD_IMPACT {
            let Some(own) = self.shield_entry(Some(&*values)) else { return Vec::new() };
            (own, values.shield.as_ref())
        } else {
            (entry, None)
        };
        let Some(pass) = self.entry_pass(entry) else { return Vec::new() };
        let light = Self::entry_light(entry, &values);
        let mut textures = self.pass_textures(&pass.interface, &values, light.as_ref(), shield);
        let level = self.object.lock().unwrap_or_else(PoisonError::into_inner).is_none();
        if level && soft_fade_reads_depth(draw.stage, draw.view) {
            // In binding order, as `pass_textures` lists them.
            let mut bindings: Vec<_> = pass.interface.textures.iter().collect();
            bindings.sort_by_key(|binding| binding.binding);
            bind_soft_fade_depth(bindings, &self.gen3.textures, &mut textures);
        }
        textures
    }

    /// The pass's block after the executor's header (which the patched
    /// block declares first).
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry == super::self_shadow::SELF_SHADOW_GENERATE
            && let Some(own) = &self.self_shadow_own
        {
            // Drawn from the light: the shadow matrix in the camera's place.
            let values = self.mapped_values(draw);
            let Some(block) = own.interface.block.as_ref() else { return Vec::new() };
            let Some(matrix) = values.self_shadow.as_ref().map(|shadow| shadow.matrix) else { return Vec::new() };
            let values = Halo3ObjectValues { view_projection: matrix, ..(*values).clone() };
            return self.block_bytes(block, &values, None, None);
        }
        if super::self_shadow::SelfShadowPasses::answers(entry) {
            return super::self_shadow::SelfShadowPasses::uniforms(&self.mapped_values(draw));
        }
        let values = self.mapped_values(draw);
        let (entry, shield) = if entry == SHIELD_IMPACT {
            let Some(own) = self.shield_entry(Some(&*values)) else { return Vec::new() };
            (own, values.shield.as_ref())
        } else {
            (entry, None)
        };
        let Some(block) = self.entry_pass(entry).and_then(|pass| pass.interface.block.as_ref()) else { return Vec::new() };
        let light = Self::entry_light(entry, &values);
        self.block_bytes(block, &values, light.as_ref(), shield)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }

    /// The albedo pass writes [`OBJECT_ALBEDO_STENCIL_VALUE`]
    /// ([`object_albedo_stencil`]).
    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        (entry == ALBEDO).then_some(OBJECT_ALBEDO_STENCIL_VALUE)
    }

    fn sort_layer(&self) -> SortLayer {
        SortLayer(self.gen3.sort_layer as u8)
    }
}

/// A material as the parts of one PRT slot draw it (`gen3_lit_pass`): the
/// lit entry answered with the slot's PRT pass, every other entry as the
/// material answers it. The scene gives such parts their own material entry
/// over the same [`Halo3Material`], so one bake reaches both.
pub struct Halo3PrtPart {
    pub material: Arc<Halo3Material>,
    /// The slot's entry ([`PRT_ENTRIES`]), which the material has.
    pub entry: EntryName,
}

impl Halo3PrtPart {
    /// What a part of PRT slot `slot` draws for `entry`.
    #[cfg(test)]
    pub fn answers(entry: EntryName, slot: usize) -> EntryName {
        if entry == LIT { PRT_ENTRIES.get(slot).copied().unwrap_or(LIT) } else { entry }
    }

    fn mapped(&self, entry: EntryName) -> EntryName {
        if entry == LIT { self.entry } else { entry }
    }
}

impl MaterialPasses for Halo3PrtPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.material.pass(self.mapped(entry), vertex)
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.material.merges_instances(self.mapped(entry))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.material.draw_textures(self.mapped(entry), draw)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.material.draw_uniforms(self.mapped(entry), draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.material.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.material.sort_layer()
    }
}

/// A blended part of an object that draws camo, as the GL preview's blended
/// sort places it against the camo element (`blended_transparents`,
/// `camo_sort_distance`): a part the sort draws ahead of the camo answers
/// [`LIT_BEHIND_CAMO`] with its lit pass and [`LIT`] with nothing; a part
/// drawn after answers [`LIT`] alone. Every other entry is the material's.
/// The object view sets which each frame ([`Self::set_behind`]), as the
/// view turns.
pub struct Halo3CamoSortedPart {
    pub material: Arc<Halo3Material>,
    behind: std::sync::atomic::AtomicBool,
}

impl Halo3CamoSortedPart {
    /// The part of `material`, drawn after the camo until set otherwise.
    pub fn new(material: Arc<Halo3Material>) -> Self {
        Self { material, behind: std::sync::atomic::AtomicBool::new(false) }
    }

    /// Whether the part draws ahead of the camo this frame.
    pub fn set_behind(&self, behind: bool) {
        self.behind.store(behind, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn behind(&self) -> bool {
        self.behind.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The material's entry `entry` draws, if this part draws it this frame.
    pub fn mapped(&self, entry: EntryName) -> Option<EntryName> {
        camo_sorted_entry(entry, self.behind())
    }
}

/// What a camo-sorted part draws for `entry`: its lit pass under [`LIT`]
/// when drawn after the camo, under [`LIT_BEHIND_CAMO`] when `behind` (ahead
/// of it), never both; any other entry as it is.
pub fn camo_sorted_entry(entry: EntryName, behind: bool) -> Option<EntryName> {
    if entry == LIT {
        (!behind).then_some(LIT)
    } else if entry == LIT_BEHIND_CAMO {
        behind.then_some(LIT)
    } else {
        Some(entry)
    }
}

impl MaterialPasses for Halo3CamoSortedPart {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.mapped(entry).and_then(|entry| self.material.pass(entry, vertex))
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.material.merges_instances(self.mapped(entry).unwrap_or(entry))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.mapped(entry).map_or_else(Vec::new, |entry| self.material.draw_textures(entry, draw))
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.mapped(entry).map_or_else(Vec::new, |entry| self.material.draw_uniforms(entry, draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.material.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.material.sort_layer()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: &str = "#version 450 core\ninvariant gl_Position;\n// wgpu bindings\nlayout(std140, set = 0, binding = 0) uniform hlsl_Params {\n    mat4 View_Projection;\n};\n// end of wgpu bindings\nvoid main() {\n    gl_Position = hlsl_result.p;\n}\n";

    /// The header goes first in the block, and every `gl_Position` write is
    /// followed by the y turn, and the depth fix-up only under `GlFixup`; a
    /// pixel stage keeps its position writes (it has none) and a vertex stage
    /// without one is refused.
    #[test]
    fn a_stage_gains_the_header_and_its_clip_fixups() {
        let object = patch_stage(STAGE, Stage::Vertex, DepthConvention::GlFixup).unwrap();
        let block = object.find(BLOCK_OPENING).unwrap();
        let header = object.find("mat4 baboon_draw_view_projection;").unwrap();
        let first = object.find("mat4 View_Projection;").unwrap();
        assert!(block < header && header < first, "{object}");
        let write = object.find("gl_Position = hlsl_result.p;").unwrap();
        let flip = object.find("gl_Position.y = -gl_Position.y;").unwrap();
        let depth = object.find("gl_Position.z = (gl_Position.w - gl_Position.z) * 0.5;").unwrap();
        assert!(write < flip && flip < depth);
        let level = patch_stage(STAGE, Stage::Vertex, DepthConvention::Direct).unwrap();
        assert!(level.contains("gl_Position.y = -gl_Position.y;") && !level.contains("gl_Position.z ="));
        let pixel = patch_stage(STAGE, Stage::Pixel, DepthConvention::GlFixup).unwrap();
        assert!(pixel.contains(HEADER_MEMBERS) && !pixel.contains("gl_Position.y"));
        let without = STAGE.replace("gl_Position = hlsl_result.p;", "hlsl_result.p = vec4(0.0);");
        assert!(patch_stage(&without, Stage::Vertex, DepthConvention::GlFixup).is_err(), "no position write, no stage");
    }

    /// A reversed GL-form point maps into wgpu's 0..1 with near at 1, as the
    /// fix-up the patch appends computes it.
    #[test]
    fn the_fixup_reverses_gl_depth() {
        let fix = |z: f32, w: f32| (w - z) * 0.5 / w;
        assert_eq!(fix(-2.0, 2.0), 1.0, "near (z = -w) is 1");
        assert_eq!(fix(2.0, 2.0), 0.0, "far (z = w) is 0");
        assert!(fix(0.0, 2.0) > fix(1.0, 2.0), "nearer is greater");
    }

    /// Each level object's values come from its own entry: a device's
    /// position and power by name, its change colours and world sphere; a
    /// draw naming another kind (a structure instance) or an object past
    /// the table takes the default.
    #[test]
    fn a_level_draw_takes_its_own_objects_values() {
        use super::super::objects::Halo3LevelObjects;
        use blam_sim::objects::object_placement::LevelObject;
        use blam_sim::devices::devices::DeviceRest;
        use blam_render::render::render_instance::PickId;
        use blam_sim::math::bounds::BoundingSphere;
        let object = |colour: f32, device: Option<DeviceRest>| LevelObject {
            created: 0,
            placement: 0,
            kind: blam_sim::objects::object_placement::ObjectType::Machine,
            definition: None,
            model: None,
            name: None,
            variant: String::new(),
            permutations: Vec::new(),
            change_colors: [[colour, 0.0, 0.0], [1.0; 3], [1.0; 3], [1.0; 3]],
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            sphere: BoundingSphere { center: [colour, 2.0, 3.0], radius: 4.0 },
            parent: None,
            root: 0,
            bsps: blam_sim::scenario::scenario_constants::BspMask::EMPTY,
            cluster: None,
            device,
            light: 0,
            casts_shadow: false,
            cubemap: None,
            fade: Default::default(),
            pose: None,
        };
        let objects = Halo3LevelObjects::from_list(blam_sim::objects::object_placement::LevelObjects {
            objects: vec![object(0.25, None), object(0.5, Some(DeviceRest { position: 0.75, power: 1.0, reversed: false }))],
            ..Default::default()
        });
        let states = Halo3LevelObjectState::of(&objects);
        let second = Halo3LevelObjectState::for_pick(&states, Some(PickId::object(1)));
        assert_eq!(second.change_colors[0], [0.5, 0.0, 0.0]);
        assert_eq!(second.bound_sphere, [0.5, 2.0, 3.0, 4.0]);
        let functions = second.functions.expect("a device's values");
        assert_eq!((functions["position"], functions["power"]), (0.75, 1.0));
        assert!(Halo3LevelObjectState::for_pick(&states, Some(PickId::object(0))).functions.is_none(), "no device, no functions");
        let structure = Halo3LevelObjectState::for_pick(&states, Some(PickId::instance(1)));
        assert_eq!(structure.change_colors, [[1.0; 3]; 4], "a structure instance 1 is not object 1");
        assert_eq!(Halo3LevelObjectState::for_pick(&states, Some(PickId::object(7))).bound_sphere, [0.0, 0.0, 0.0, 1.0]);
    }

    fn member(name: &str, ty: ValueType, offset: u32, count: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride: if count > 1 { 16 } else { 0 }, count }
    }

    fn word(bytes: &[u8], at: usize) -> [u8; 4] {
        bytes[at..at + 4].try_into().unwrap()
    }

    /// Members land at their offsets in their types, as `set_value` sets
    /// them; a pairing it ignores stays zero.
    #[test]
    fn members_are_written_as_set_value_sets_them() {
        let mut bytes = vec![0u8; 256];
        write_member(&mut bytes, &member("a", ValueType::Vec3, 16, 1), &MemberValue::Value(Gen3Value::Floats([1.0, 2.0, 3.0, 4.0])));
        assert_eq!(f32::from_le_bytes(word(&bytes, 24)), 3.0);
        assert_eq!(word(&bytes, 28), [0; 4], "a vec3 writes three floats");
        write_member(&mut bytes, &member("b", ValueType::UInt, 0, 1), &MemberValue::Value(Gen3Value::Integer(1)));
        assert_eq!(u32::from_le_bytes(word(&bytes, 0)), 1);
        write_member(&mut bytes, &member("c", ValueType::Float, 4, 1), &MemberValue::Value(Gen3Value::Integer(3)));
        assert_eq!(f32::from_le_bytes(word(&bytes, 4)), 3.0);
        let matrix: [f32; 16] = std::array::from_fn(|i| i as f32);
        write_member(&mut bytes, &member("m", ValueType::Mat4, 64, 1), &MemberValue::Matrix(matrix));
        assert_eq!(f32::from_le_bytes(word(&bytes, 64 + 4 * 13)), 13.0, "column-major, in upload order");
        let rows = vec![[1.0; 4], [2.0; 4], [3.0; 4]];
        write_member(&mut bytes, &member("r", ValueType::Float, 128, 2), &MemberValue::Value(Gen3Value::FloatArray(rows)));
        assert_eq!(f32::from_le_bytes(word(&bytes, 144)), 2.0, "a widened scalar array: each element's x at stride 16");
        assert_eq!(word(&bytes, 148), [0; 4]);
        assert_eq!(word(&bytes, 160), [0; 4], "only `count` elements");
        let before = bytes.clone();
        write_member(&mut bytes, &member("v", ValueType::Vec4, 192, 1), &MemberValue::Value(Gen3Value::Integer(7)));
        assert_eq!(bytes, before, "an integer into a vec4 is ignored, as set_value ignores it");
    }

    /// A part's node map lays the pose out by slot: slot `k` takes model
    /// node `map[k]`'s three rows, identity for a node past the pose, and
    /// `node_rows` then keeps the spare still. The control: the unmapped
    /// pose puts node 0 first.
    #[test]
    fn a_node_map_lays_the_pose_out_by_slot() {
        let pose: Vec<[f32; 4]> = (0..6).map(|row| [row as f32; 4]).collect();
        let mapped = mapped_pose(&pose, &[1, 0, 7]);
        assert_eq!(mapped.len(), 9);
        assert_eq!((mapped[0], mapped[2]), ([3.0; 4], [5.0; 4]), "slot 0 is node 1");
        assert_eq!(mapped[3], [0.0; 4], "slot 1 is node 0");
        assert_eq!((mapped[6], mapped[8]), ([1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]), "a node past the pose stands still");
        let rows = node_rows(12, &mapped, None);
        assert_eq!(rows[0], [3.0; 4]);
        assert_eq!(rows[9], [1.0, 0.0, 0.0, 0.0], "the spare is still");
        assert_ne!(node_rows(12, &pose, None)[0], rows[0], "the control: unmapped, slot 0 is node 0");
    }

    /// Node rows: identity everywhere, the pose up to the spare, the spare
    /// kept identity; a placement moves every node and the spare with it.
    #[test]
    fn node_rows_keep_a_still_spare_and_take_the_placement() {
        let pose = vec![[2.0, 0.0, 0.0, 5.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]];
        let rows = node_rows(9, &pose, None);
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[0], [2.0, 0.0, 0.0, 5.0]);
        assert_eq!(rows[6], [1.0, 0.0, 0.0, 0.0], "the spare node is still");
        let long: Vec<[f32; 4]> = vec![[9.0; 4]; 30];
        assert_eq!(node_rows(9, &long, None)[6], [1.0, 0.0, 0.0, 0.0], "a pose past the spare does not reach it");
        let mut moved = [0.0f32; 12];
        moved[0] = 1.0;
        moved[4] = 1.0;
        moved[8] = 1.0;
        moved[9] = 10.0;
        let placed = node_rows(9, &pose, Some(&moved));
        assert_eq!(placed[0], [2.0, 0.0, 0.0, 15.0], "translated by the placement");
        assert_eq!(placed[6], [1.0, 0.0, 0.0, 10.0], "the spare goes with the object");
    }

    /// MIP-RULE: a gen3 map loads exactly the levels its bitmap stores, as
    /// `upload_image_linear` takes them: none for a bitmap built without
    /// mips (one level at any distance, the elite's eyes), a volume's stored
    /// levels too (before, one level whatever it stored), and a flat's
    /// registered ones where the loader gave none. The control: an image no
    /// bitmap stores generates its chain.
    #[test]
    fn a_gen3_map_loads_its_stored_levels_only() {
        use blam_sim::bitmaps::bitmap_texels::TextureImage;
        use blam_sim::bitmaps::bitmap_stored::register_flat_levels;
        let flat = |rgba: Arc<blam_sim::bitmaps::bitmap_texels::Texels>, side: usize| Image::Flat(TextureImage { rgba, width: side, height: side, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] });
        let load = |image: Image, mips: Option<Arc<[Image]>>| match (ImageSource { image: Arc::new(image), texels: ImageTexels::Linear, mips }).load().unwrap() {
            OwnedTexture::Raw { mips, bytes, .. } => (mips, bytes),
            OwnedTexture::Bitmap { .. } => panic!("raw"),
        };
        assert_eq!(load(flat(Arc::new(vec![7u8; 64].into()), 4), Some(Arc::from(Vec::new()))).0, 1, "built without mips");
        let volume = Image::volume_of(2, 2, 2, vec![100u8; 32]);
        let stored: Arc<[Image]> = Arc::from(vec![Image::volume_of(1, 1, 1, vec![3u8; 4])]);
        let (mips, bytes) = load(volume, Some(stored));
        assert_eq!((mips, &bytes[32..]), (2, &[3u8; 4][..]), "a volume's stored level");
        let registered = Arc::new(vec![7u8; 64].into());
        register_flat_levels(&registered, Arc::from(vec![flat(Arc::new(vec![1u8; 16].into()), 2), flat(Arc::new(vec![2u8; 4].into()), 1)]));
        let (mips, bytes) = load(flat(Arc::clone(&registered), 4), None);
        assert_eq!((mips, &bytes[64..80]), (3, &[1u8; 16][..]), "the decode's registered levels");
        // The control.
        assert_eq!(load(flat(Arc::new(vec![7u8; 64].into()), 4), None).0, 3, "no bitmap stores it: generated");
    }

    /// A level averages its four texels; sRGB texels in linear light (two
    /// texels of 0 and 255 average to 188, not 128) and signed texels as
    /// signed values.
    #[test]
    fn levels_average_in_the_texels_space() {
        let rgba = [0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255];
        let (linear, w, h) = next_level(&rgba, 2, 2, ImageTexels::Linear);
        assert_eq!((w, h), (1, 1));
        assert_eq!(linear[0], 128);
        let (srgb, ..) = next_level(&rgba, 2, 2, ImageTexels::Srgb);
        assert_eq!(srgb[0], 188);
        assert_eq!(srgb[3], 255, "alpha is linear");
        let signed = [0x80, 0x7f, 0, 0, 0x80, 0x7f, 0, 0, 0x7f, 0x7f, 0, 0, 0x7f, 0x7f, 0, 0];
        let (out, ..) = next_level(&signed, 2, 2, ImageTexels::Signed);
        // -128, -128, 127, 127: -0.5, rounded half away from zero as
        // `f32::round` does (GL leaves a signed level's rounding to the driver).
        assert_eq!(out[0] as i8, -1);
        assert_eq!(out[1] as i8, 127);
        let (odd, w, h) = next_level(&[10; 12], 3, 1, ImageTexels::Linear);
        assert_eq!((w, h, odd.len()), (1, 1, 4));
    }

    /// A pixel stage's `dFdy` reads DirectX's `ddy` (negated: the picture is
    /// drawn turned), declared after the directives and before its first
    /// use; a stage with no `dFdy` is left alone (the control).
    #[test]
    fn screen_y_derivatives_turn_to_dx11() {
        let stage = "#version 450 core\n#extension GL_EXT_x : enable\nlayout(location = 0) in vec3 p;\nvec3 n() { return cross(dFdx(p), dFdy(p)); }\nvoid main() { float y = dFdy(p.x); }\n";
        let turned = screen_y_derivatives_as_dx11(stage);
        assert!(turned.starts_with("#version 450 core\n#extension GL_EXT_x : enable\nfloat hlsl_ddy(float v) { return -dFdy(v); }\n"), "{turned}");
        assert!(turned.contains("cross(dFdx(p), hlsl_ddy(p))") && turned.contains("float y = hlsl_ddy(p.x);"), "{turned}");
        assert_eq!(turned.matches("dFdy(").count(), 4, "only the helpers call it");
        assert!(turned.find("vec4 hlsl_ddy").unwrap() < turned.find("layout(location").unwrap());
        let plain = "#version 450 core\nvoid main() { float x = dFdx(1.0); }\n";
        assert_eq!(screen_y_derivatives_as_dx11(plain), plain);
        // `patch_stage` turns a pixel stage's and leaves a vertex stage's.
        let pixel = patch_stage(stage, Stage::Pixel, DepthConvention::Direct).unwrap();
        assert!(pixel.contains("hlsl_ddy(p)"), "{pixel}");
        let vertex_stage = "#version 450 core\nvoid main() {\n    gl_Position = vec4(dFdy(1.0));\n}\n";
        assert!(patch_stage(vertex_stage, Stage::Vertex, DepthConvention::Direct).unwrap().contains("vec4(dFdy(1.0))"));
    }

    /// The bake's sampler, as `gen3_apply_sampler` sets GL.
    #[test]
    fn baked_samplers_follow_gen3_apply_sampler() {
        let state = baked_sampler(Sampler { address: [BitmapAddressMode::BlackBorder, BitmapAddressMode::Mirror], filter: BitmapFilterMode::Anisotropic4Expensive, mips: [None; 2] });
        assert_eq!(state.address, [wgpu::AddressMode::ClampToBorder, wgpu::AddressMode::MirrorRepeat, wgpu::AddressMode::ClampToBorder]);
        assert_eq!((state.filter, state.anisotropy, state.border), (Filter::Anisotropic, 4, Some([0.0; 4])));
        let point = baked_sampler(Sampler { address: [BitmapAddressMode::Clamp; 2], filter: BitmapFilterMode::Point, mips: [None; 2] });
        assert_eq!((point.filter, point.border), (Filter::Point, None));
    }

    /// Storage order of a cube's faces is the game's slots: face f at slot
    /// `CUBE_FACE_SLOTS[f]`.
    #[test]
    fn cube_faces_are_stored_in_the_games_slots() {
        let slots = [0usize, 2, 1, 3, 4, 5];
        for (slot, face) in CUBE_STORAGE_ORDER.iter().enumerate() {
            assert_eq!(slots[*face], slot);
        }
    }

    /// A mode that only adds keeps the target's alpha, an alpha blend writes
    /// it; opaque and albedo passes blend nothing and write depth.
    #[test]
    fn pass_states_follow_the_gl_blend() {
        let additive = pass_state(LIT, Gen3Blend::Additive, false);
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert!(!additive.depth_write && additive.blend[0] != BlendKey::NONE);
        let alpha = pass_state(LIT, Gen3Blend::AlphaBlend, true);
        assert_eq!((alpha.write_mask[0], alpha.cull), (wgpu::ColorWrites::ALL.bits() as u8, CullKey::NONE));
        let opaque = pass_state(LIT, Gen3Blend::Opaque, false);
        assert!(opaque.depth_write && opaque.blend[0] == BlendKey::NONE && opaque.cull == CullKey::BACK);
        assert_eq!(pass_state(ALBEDO, Gen3Blend::Opaque, false), opaque);
    }

    fn pass_light(x: f32) -> Halo3PassLight {
        Halo3PassLight { rows: [[x, 0.0, 0.0, 0.0]; 5], projection: [0.0; 16], gel: None }
    }

    /// Every light entry draws the one `dynamic_light` pass with its own
    /// light of the frame; a light past the frame's, or any other entry,
    /// draws none.
    #[test]
    fn light_entries_share_the_dynamic_pass() {
        assert_eq!(kept_entry(DYNAMIC_LIGHTS[3]), (DYNAMIC_LIGHT, Some(3)));
        assert_eq!(kept_entry(LIT), (LIT, None));
        assert_eq!(kept_entry(DECAL), (DECAL, None));
        let values = Halo3ObjectValues { lights: Arc::from(vec![pass_light(1.0), pass_light(2.0)]), ..Default::default() };
        assert_eq!(Halo3Material::entry_light(DYNAMIC_LIGHTS[1], &values).map(|light| light.rows[0][0]), Some(2.0));
        assert!(Halo3Material::entry_light(DYNAMIC_LIGHTS[2], &values).is_none(), "past the frame's lights");
        assert!(Halo3Material::entry_light(LIT, &values).is_none());
        let names: std::collections::HashSet<_> = DYNAMIC_LIGHTS.iter().map(|entry| entry.0).collect();
        assert_eq!(names.len(), MAX_DYNAMIC_LIGHTS, "one name a light");
    }

    /// A pre-lighting decal blends into the albedo target alone (every
    /// channel), writes no depth and is pulled toward the eye; an opaque one
    /// overwrites; a light's pass adds on colour and alpha without depth.
    #[test]
    fn decal_and_light_states_follow_the_gl_preview() {
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        let decal = decal_pass_state(Gen3Blend::AlphaBlend, false);
        assert_eq!(decal.write_mask, [all, 0, 0, 0]);
        assert!(!decal.depth_write && decal.bias == decal_bias() && decal.bias != DepthBiasKey::NONE);
        assert!(decal.blend[0] != BlendKey::NONE && decal.blend[1] == BlendKey::NONE && decal.cull == CullKey::BACK);
        let opaque = decal_pass_state(Gen3Blend::Opaque, true);
        assert!(opaque.blend[0] == BlendKey::NONE && opaque.cull == CullKey::NONE);
        let light = dynamic_light_state(false);
        let add = light.blend[0].state().expect("a blend");
        assert_eq!((add.color.src_factor, add.color.dst_factor, add.alpha.dst_factor), (wgpu::BlendFactor::One, wgpu::BlendFactor::One, wgpu::BlendFactor::One));
        assert!(!light.depth_write && light.write_mask == [all; 4]);
        assert_eq!(light.bias, DepthBiasKey::NONE, "the control: only decals are biased");
    }

    /// `View` and `Camera_To_World` from a camera looking down +y with +z up:
    /// left is -x (as `view_matrix` unrotates it), right +x, backward -y.
    #[test]
    fn camera_matrices_follow_the_gl_preview() {
        let (view, to_world) = camera_matrices([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 2.0, 3.0]);
        let column = |m: &[f32; 16], c: usize| [m[c], m[4 + c], m[8 + c]];
        assert_eq!(column(&view, 1), [-1.0, 0.0, 0.0], "left");
        assert_eq!(column(&view, 3), [1.0, 2.0, 3.0], "the eye");
        assert_eq!(column(&to_world, 0), [1.0, 0.0, 0.0], "right");
        assert_eq!(column(&to_world, 2), [0.0, -1.0, 0.0], "backward");
    }

    /// A level draw's globals: a probe's lighting constants and dominant
    /// light where the instance has one; the GL preview's default dominant
    /// light and no constants where it has none; the frame's constants either way.
    #[test]
    fn level_globals_take_the_probe() {
        let light = Halo3ObjectLight::new(blam_sim::geometry::geometry_sampling::Sh9Light::default_sample());
        let view = View { size: [800, 600], position: [1.0, 2.0, 3.0], ..View::default() };
        assert_eq!(level_global("p_lighting_constant_3", &view, Some(&light)), Some(Gen3Value::Floats(light.constants[3])));
        assert_eq!(level_global("p_lighting_constant_3", &view, None), None);
        let d = light.sample.dominant_direction;
        assert_eq!(level_global("k_ps_dominant_light_direction", &view, Some(&light)), Some(Gen3Value::Floats([d[0], d[1], d[2], 1.0])));
        assert_eq!(level_global("k_ps_dominant_light_direction", &view, None), Some(Gen3Value::Floats([0.0, 0.0, -1.0, 1.0])));
        assert_eq!(level_global("v_always_true", &view, None), Some(Gen3Value::Integer(1)));
        assert_eq!(level_global("ps_global_viewport_res", &view, None), Some(Gen3Value::Floats([800.0, 600.0, 0.0, 0.0])));
        assert_eq!(level_global("Camera_Position_PS", &view, None), Some(Gen3Value::Floats([1.0, 2.0, 3.0, 0.0])));
    }

    /// F10-SKYATM: in a level an object draw takes the view's atmosphere
    /// constants (as its method fogs) and the camera fx exposure, where
    /// `level_global` alone answers "disabled" and the fixed exposure; any
    /// other name is left to `level_global`.
    #[test]
    fn a_level_view_fogs_and_exposes_object_draws() {
        use blam_sim::render::camera_fx_settings::CameraFxValues;
        let mut atmosphere = blam_sim::sky_atm::atmosphere::DISABLED;
        for (i, c) in atmosphere.iter_mut().enumerate() {
            *c = [i as f32 + 0.5; 4];
        }
        let globals = Halo3ViewGlobals::default();
        for (name, index) in [("v_atmosphere_constant_0", 0), ("v_atmosphere_constant_1", 1), ("v_atmosphere_constant_5", 5), ("v_atmosphere_constant_extra", 6)] {
            assert_eq!(level_view_value(name, &globals, &atmosphere), Some(Gen3Value::Floats(atmosphere[index])), "{name}");
        }
        assert_eq!(level_global("v_atmosphere_constant_1", &View::default(), None), Some(Gen3Value::Floats([0.0, 0.0, 0.0, -1.0])), "the control: unfogged alone");
        assert_eq!(level_view_value("g_exposure", &globals, &atmosphere), Some(Gen3Value::Floats(CameraFxValues::default().g_exposure())));
        assert_eq!(level_view_value("v_alt_exposure", &globals, &atmosphere), Some(Gen3Value::Floats(CameraFxValues::default().g_alt_exposure())));
        assert_eq!(level_view_value("v_atmosphere_constant_9", &globals, &atmosphere), None);
        assert_eq!(level_view_value("Camera_Position_PS", &globals, &atmosphere), None);
    }

    /// The skinned layout packs its seven attributes in 88 bytes at the fixed
    /// locations, and a pass reading an attribute it lacks is refused.
    #[test]
    fn the_skinned_layout_feeds_the_skinned_vertex_only() {
        let layout = skinned_layout();
        let sum: u32 = layout.attributes.iter().map(|a| a.format.size()).sum();
        assert_eq!(sum, layout.stride);
        assert_eq!(layout.attributes[0].location, 0, "POSITION0 is location 0");
        let attribute = |semantic: &str, ty| blam_shade::interface::Attribute { semantic: semantic.to_owned(), location: 0, ty };
        let fed = WgpuInterface { attributes: vec![attribute("POSITION0", ValueType::Vec3), attribute("BLENDINDICES0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&fed, false).is_ok());
        let colour = WgpuInterface { attributes: vec![attribute("COLOR0", ValueType::Vec4)], ..Default::default() };
        assert!(attributes_fed(&colour, false).is_err());
        let uint_indices = WgpuInterface { attributes: vec![attribute("BLENDINDICES0", ValueType::UVec4)], ..Default::default() };
        assert!(attributes_fed(&uint_indices, false).is_err(), "integer indices would need an integer stream");
        // The PRT coefficients only with the stream beside the vertex.
        let prt = WgpuInterface { attributes: vec![attribute("POSITION0", ValueType::Vec3), attribute("BLENDWEIGHT1", ValueType::Float)], ..Default::default() };
        assert!(attributes_fed(&prt, true).is_ok());
        assert!(attributes_fed(&prt, false).is_err(), "the control: no stream, no coefficients");
    }

    /// The PRT stream follows `Gen3PrtStream`: nine floats a vertex, the
    /// first attribute four wide at 0, the others three wide 12 and 24 bytes
    /// in, at the back end's `BLENDWEIGHT1..3` locations, none of them the
    /// skinned vertex's; with it bound the layout id differs from the bare
    /// vertex's (the executor would skip a pass naming the wrong one).
    #[test]
    fn the_prt_stream_follows_gen3_prt_stream() {
        let layout = prt_stream_layout();
        assert_eq!(layout.stride as usize, std::mem::size_of::<[f32; blam_sim::geometry::geometry_definitions::COEFFICIENTS]>());
        let offsets: Vec<u32> = layout.attributes.iter().map(|a| a.offset).collect();
        assert_eq!(offsets, [0, 12, 24]);
        assert_eq!(layout.attributes[0].format, VertexFormat::Float32x4);
        let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).unwrap();
        assert_eq!(layout.attributes.iter().map(|a| a.location).collect::<Vec<_>>(), [at("BLENDWEIGHT1"), at("BLENDWEIGHT2"), at("BLENDWEIGHT3")]);
        let skinned: Vec<u32> = skinned_layout().attributes.iter().map(|a| a.location).collect();
        assert!(layout.attributes.iter().all(|a| !skinned.contains(&a.location)));
        assert!(layout.attributes.iter().all(|a| a.offset + a.format.size() <= layout.stride));
        assert_ne!(prt_layout_id(), skinned_layout().id());
        assert_eq!(prt_layout_id(), layout_id_with(&skinned_layout(), [&prt_stream(Some(Arc::from(vec![0u8; 36])))]));
    }

    /// The camo stage undoes the tone curve on what it hides, as the GL
    /// preview's `pass_of` does: the root of `1.5x - 0.5x³` (0.5 reads back
    /// from 0.6875), and a stage without the read is refused. The control:
    /// the unpatched read would take 0.6875 as is. The level's globals hand
    /// the camo the game's factor ([`ACTIVE_CAMO_FACTOR`]).
    #[test]
    fn camo_reads_behind_ahead_of_the_tone_curve() {
        let stage = "#version 450 core\nvoid main() {\n    vec3 l_true_scene_color = l_ldr_color.xyz;\n}\n";
        let patched = undo_camo_tone_curve(stage).unwrap();
        assert!(patched.contains("2.0 * sin(asin(clamp(l_ldr_color.xyz, 0.0, 1.0)) / 3.0)"), "{patched}");
        assert!(!patched.contains(TRUE_SCENE_COLOR));
        for light in [0.25f64, 0.5, 0.9] {
            let curved = 1.5 * light - 0.5 * light.powi(3);
            let undone = 2.0 * (curved.asin() / 3.0).sin();
            assert!((undone - light).abs() < 1e-9, "{light}: {undone}");
            assert!((curved - light).abs() > 0.05, "the control: the curve moves {light}");
        }
        assert!(undo_camo_tone_curve("#version 450 core\nvoid main() {}\n").is_err());
        assert_eq!(level_global("k_ps_active_camo_factor", &View::default(), None), Some(Gen3Value::Floats(ACTIVE_CAMO_FACTOR)));
    }

    /// The camo pass blends `SRC_ALPHA, ONE_MINUS_SRC_ALPHA` on colour and
    /// alpha, tests depth without writing it and culls as the model does
    /// (`camo_state(false, ..)`); the PRT passes take the lit pass's state.
    #[test]
    fn camo_and_prt_states_follow_the_gl_preview() {
        let camo = camo_pass_state(false);
        assert!(!camo.depth_write);
        assert_eq!(camo.cull, CullKey::BACK);
        assert_eq!(camo.blend[0], BlendKey::new(blend_state(Gen3Blend::AlphaBlend)));
        assert_eq!(camo.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_eq!(camo_pass_state(true).cull, CullKey::NONE);
        assert_ne!(camo.blend[0], pass_state(LIT, Gen3Blend::Opaque, false).blend[0], "the control: the lit pass does not blend");
    }

    /// The shield impact adds (`gen3_set_blend(Additive)`: `ONE, ONE`, the
    /// target's alpha kept), depth tested and not written, culled as the
    /// frame culls. The control: the camo's alpha blend is another state.
    #[test]
    fn the_shield_adds_over_the_scene() {
        let shield = shield_pass_state(false);
        assert!(!shield.depth_write);
        assert_eq!(shield.blend[0], BlendKey::new(blend_state(Gen3Blend::Additive)));
        assert_eq!(shield.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(shield.cull, CullKey::BACK);
        assert_eq!(shield_pass_state(true).cull, CullKey::NONE);
        assert_ne!(shield.blend[0], camo_pass_state(false).blend[0]);
    }

    /// The shield's noise binds by its source name: the translator's
    /// `LocalTexture_shield_impact_noise_texture1` finds the settings'
    /// `shield_impact_noise_texture1`, as `draw_pass` strips the prefix
    /// (switch-failures-3: unstripped, both noises bound the solid
    /// placeholder). The control: another sampler finds nothing, and each
    /// noise finds its own map.
    #[test]
    fn the_shield_noise_binds_by_its_source_name() {
        use blam_sim::render_methods::render_method_types::Gen3ShieldSettings;
        use blam_sim::bitmaps::bitmap_texels::TextureImage;
        let image = |width| {
            Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![0; 4 * width].into()), width, height: 1, repeat_x: true, repeat_y: true, scale: [1.0, 1.0] }))
        };
        let settings = Gen3ShieldSettings {
            procedural: false,
            values: Default::default(),
            textures: vec![Gen3Texture::plain("shield_impact_noise_texture1", image(1)), Gen3Texture::plain("shield_impact_noise_texture2", image(2))],
        };
        let found = |binding: &str| shield_noise(&settings, binding).map(|texture| texture.uniform.as_str());
        assert_eq!(found("LocalTexture_shield_impact_noise_texture1"), Some("shield_impact_noise_texture1"));
        assert_eq!(found("LocalTexture_shield_impact_noise_texture2"), Some("shield_impact_noise_texture2"));
        assert_eq!(found("shield_impact_noise_texture2"), Some("shield_impact_noise_texture2"));
        assert_eq!(found("LocalTexture_albedo_texture"), None, "the control: a map the settings do not hold");
    }

    /// A blended part split against the camo answers its lit pass under
    /// one entry only: [`LIT`] after the camo, [`LIT_BEHIND_CAMO`] ahead of
    /// it, every other entry as it is (the material decides those). The
    /// control: two distinct entries, so the stages cannot both draw it.
    #[test]
    fn a_camo_sorted_part_draws_its_lit_pass_once() {
        let mapped = |behind: bool, entry| camo_sorted_entry(entry, behind);
        assert_eq!(mapped(false, LIT), Some(LIT));
        assert_eq!(mapped(false, LIT_BEHIND_CAMO), None);
        assert_eq!(mapped(true, LIT), None);
        assert_eq!(mapped(true, LIT_BEHIND_CAMO), Some(LIT));
        assert_eq!(mapped(true, ACTIVE_CAMO), Some(ACTIVE_CAMO));
        assert_ne!(LIT, LIT_BEHIND_CAMO, "the control: two entries");
    }

    /// `pass_of`'s clamp follows the occlusion ratio's write and leaves a
    /// stage without one as it was.
    #[test]
    fn the_prt_ratio_is_clamped_as_the_gl_preview_clamps_it() {
        let stage = "void main() {\n    v_TEXCOORD7 = hlsl_result.prt_ravi_diff;\n}\n";
        let clamped = clamp_prt_ravi(stage);
        assert!(clamped.contains("v_TEXCOORD7 = hlsl_result.prt_ravi_diff;\n    v_TEXCOORD7.x = min(v_TEXCOORD7.x, 1.0);"), "{clamped}");
        assert_eq!(clamp_prt_ravi("void main() {}\n"), "void main() {}\n");
    }

    /// A PRT part answers the lit entry with its slot's pass and every other
    /// entry as its material does; its slot follows `gen3_lit_pass`.
    #[test]
    fn prt_slots_follow_gen3_lit_pass() {
        use blam_sim::geometry::geometry_definitions::Gen3PrtKind;
        assert_eq!(prt_slot(Gen3PrtKind::Ambient), Some(0));
        assert_eq!(prt_slot(Gen3PrtKind::Linear), Some(1));
        assert_eq!(prt_slot(Gen3PrtKind::Quadratic), Some(2));
        assert_eq!(prt_slot(Gen3PrtKind::None), None);
        assert_eq!(Halo3PrtPart::answers(LIT, 1), PRT_ENTRIES[1]);
        assert_eq!(Halo3PrtPart::answers(ALBEDO, 1), ALBEDO);
        assert_eq!(Halo3PrtPart::answers(ACTIVE_CAMO, 2), ACTIVE_CAMO);
    }

    /// The soft fade reads the scene depth only where the level holds it
    /// read-only and the free camera drew it: both transparent sorts of the
    /// level frame, which `halo3_frame` makes depth read-only. Controls: the
    /// lit opaque stage (it writes depth) and an orbit view (GL form) bind
    /// nothing.
    #[test]
    fn the_soft_fade_reads_depth_in_the_level_transparents_only() {
        use super::super::level_frame::halo3_frame;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::render::camera_fx_settings::CameraFxValues;
        let frame = halo3_frame(&CameraFxValues::default().post_chain(), &[], &[]);
        for name in DEPTH_READ_ONLY_STAGES {
            let stage = frame.stages.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name}"));
            assert!(stage.depth_read_only, "{name} must hold the depth read-only to sample it");
        }
        let free = FlyingCamera::default().view([64, 32]);
        assert!(soft_fade_reads_depth(DEPTH_READ_ONLY_STAGES[0], &free));
        assert!(soft_fade_reads_depth(DEPTH_READ_ONLY_STAGES[1], &free));
        assert!(!soft_fade_reads_depth("halo3 static lighting", &free), "control: a depth-writing stage");
        let orbit = View { depth: DepthConvention::GlFixup, ..free };
        assert!(!soft_fade_reads_depth(DEPTH_READ_ONLY_STAGES[0], &orbit), "control: another depth form");
    }

    /// Only `depth_map` moves onto the depth target; the pass's other
    /// textures (the control) stay as they were.
    #[test]
    fn only_the_soft_fade_map_binds_the_depth() {
        use blam_shade::shader_compiler::shader_include_gen3::SOFT_FADE_DEPTH;
        let binding = |name: &str, binding: u32| TextureBinding { name: name.to_owned(), kind: InterfaceTextureKind::D2, binding, sampler_slot: binding };
        // Listed out of binding order: textures follow the binding order.
        let interface = WgpuInterface { textures: vec![binding(SOFT_FADE_DEPTH, 1), binding("UserParameterTexture_base_map", 0)], ..Default::default() };
        let placeholder = |name: &str| material_texture_placeholder(name);
        let mut textures = vec![placeholder("base"), placeholder("depth")];
        let mut bindings: Vec<_> = interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bind_soft_fade_depth(bindings, &[], &mut textures);
        assert_eq!(textures[0].frame_target(), None, "control: base_map keeps its texture");
        assert_eq!(textures[1].frame_target(), Some(TargetRef::Depth));
    }

    /// A level method lists its textures in its interface's order, not by
    /// binding: the depth lands on `depth_map`'s place in the list given.
    /// Control: the same list read in binding order would put it on
    /// `base_map`.
    #[test]
    fn the_depth_follows_the_order_the_textures_are_listed_in() {
        use blam_shade::shader_compiler::shader_include_gen3::SOFT_FADE_DEPTH;
        let binding = |name: &str, binding: u32| TextureBinding { name: name.to_owned(), kind: InterfaceTextureKind::D2, binding, sampler_slot: binding };
        let listed = [binding(SOFT_FADE_DEPTH, 1), binding("UserParameterTexture_base_map", 0)];
        let mut textures = vec![material_texture_placeholder("depth"), material_texture_placeholder("base")];
        bind_soft_fade_depth(&listed, &[], &mut textures);
        assert_eq!(textures[0].frame_target(), Some(TargetRef::Depth));
        assert_eq!(textures[1].frame_target(), None, "control: base_map keeps its texture");
    }

    fn material_texture_placeholder(name: &str) -> MaterialTexture {
        let (key, source, sampler) = (TextureKey::new(name, 0), Arc::new(SolidSource { kind: InterfaceTextureKind::D2 }) as Arc<dyn TextureSource>, SamplerState::point_clamp());
        MaterialTexture { key, source, sampler }
    }
}
