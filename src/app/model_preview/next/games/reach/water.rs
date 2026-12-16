//! Reach's water as MCC draws it (package R-W): every water triangle one
//! instance of the renderer's 15-row barycentric patch, shaded by the
//! water render method's flat entries over a copy of the lit scene.
//!
//! # What MCC does (reach_tag_test, read through the bridge)
//!
//! - `water_renderer_setup_for_frame` M `0x140812670` latches the switches:
//!   tessellation = `render_water_tessellation_enabled` (`.data` 1) and a
//!   throttle on at water LOD ≥ 0.33 (M `0x14080E4F0`); interaction the
//!   same above 0.66. So MCC Reach **does** displace its water: the
//!   `WaterSwitches::for_game` rule (off for Reach, from 3-reach §4.5's "no
//!   draw for entry 15") reads the dead tessellation pass, not the shading
//!   pass, which takes the switch as `k_is_water_tessellated`.
//! - `c_water_renderer::render_water` M `0x140810560`: the scene copy when a
//!   part is visible (`render_water_refraction`, `.data` 1: "refraction
//!   available"), the per-view constants (`k_water_view_xform_inverse`
//!   0x740000, `k_water_player_view_constant` 0x740004,
//!   `k_ps_camera_position` 0x740005, the underwater murkiness and fog
//!   colour 0x740006/7, `k_ps_texcoord_to_world_matrix` 0x740008,
//!   `k_view_dependent_buffer_center_shifting` 0x730001,
//!   `k_is_camera_underwater`), then pass 2: z mode 0, cull `cw` (`ccw`
//!   under water), RGB writes.
//! - The part function M `0x140811200`: the entry by the cluster's
//!   lighting and the copy (`water_reach::water_entry`: 18/19 opaque, 1/2
//!   blend mode 5); per pixel binds the lightmap and sets
//!   `k_is_lightmap_exist` (0x6F0001), per vertex binds the block at vertex
//!   buffer 17 and `per_vertex_lighting_offset` (0x520005) = (the cluster's
//!   `pervertex block offset`, its hdr scale); `k_ripple_buffer_radius` 10;
//!   interaction = the switch and an active ripple; `k_is_water_tessellated`
//!   = the switch, the copy, the method's first option (`waveshape`) 0
//!   (`default`) and per pixel; streams 0 (168 bytes a triangle, per
//!   instance), 1 (the patch's barycentrics, per vertex), 2 (24 bytes a
//!   triangle, per instance); `DrawIndexedInstanced(675, index count / 3)`.
//!
//! # What the renderer gets
//!
//! The kit's `water.hlsl` keeps the PC vertex (`PC_WATER_TESSELLATION`):
//! `POSITION0..7`, `TEXCOORD0..2` (three corners of 14 floats: position,
//! texcoord, tangent, binormal, lightmap uv, raw vertex index),
//! `NORMAL0..1` (three base texcoords), `TEXCOORD3` (`bc`). The renderer
//! draws it as MCC does: one shared patch (`bc` per vertex,
//! [`reach_water_patch_layout`]) and the part's triangles beside it as a
//! per-instance stream (192 bytes a triangle: streams 0 and 2,
//! [`reach_water_instance_layout`], [`pack_reach_water_instances`]), each
//! part 675 indices × its triangles as GPU instances:
//!
//! - a tessellated part instances the engine's patch
//!   (`water_patch_barycentrics`: 136 vertices, 675 indices), the vertex
//!   shader displacing it;
//! - any other part instances the base triangle ([`WaterPatchMesh::flat`]):
//!   undisplaced, every patch vertex is a barycentric blend of the corners,
//!   the same surface.
//!
//! The CPU expansion (each vertex carrying its triangle's 48 floats and its
//! `bc`, 204 bytes, [`reach_water_layout`]: [`pack_reach_water_patches`],
//! [`pack_reach_water_triangles`]) cost 30,444 bytes a patched triangle
//! (forge_halo's 5,716: about 174 MB); it stays as the reference the
//! instanced draw is checked against (`WaterSetup::expanded`). Above
//! [`PATCH_BUDGET_BYTES`] of the mode's bytes a level's tessellated parts
//! draw flat instead, and say so (instanced, forge_halo's water is about
//! 1.1 MB).
//!
//! The materials are B-8's layer materials over the water render methods
//! (the Halo 3 layer path, whose passes take `View_Projection` with y
//! turned and no y patch, so the shader's `position_ss` lands on the pixel
//! the frame draws), wrapped by [`ReachWaterMaterial`]: the constants
//! above over the method's block, the lightmap bindings of the part's
//! cluster (`level::reach_level_bindings`), the cluster's cubemap at
//! `dynamic_environment_map_0`, the scene copy and the depth.
//!
//! Under water (the camera inside a water volume) the frame draws the
//! underwater fog quad between the copy and the water (explicit 58,
//! `water_ripple`'s `shadow_apply`, renamed from `underwater_vs/ps`;
//! [`reach_underwater_fog`], through Halo 3's
//! [`push_underwater_fog`](crate::app::model_preview::next::games::halo3::water::push_underwater_fog)).
//! The effects' ripples (`next::games::reach::ripples`): where the frame
//! names the two interaction surfaces and the setup holds the ripple
//! passes ([`ReachWaterSetup::ripples`]), the layer draws `ripple_apply`
//! and `ripple_slope` ahead of the copy, and while a ripple is active the
//! parts read the slope at `tex_ripple_buffer_slope_height`.
//! Left out: the inline `simple_lights` (water reads 0). MCC writes
//! depth (z mode 0); here the depth is attached read-only, since the water
//! samples it.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::geometry::water_reach::{WATER_PATCH_INDEX_COUNT, WATER_VERTEX_FLOATS, WaterEntry, WaterPart, water_entry, water_patch_barycentrics};
#[cfg(test)]
use blam_sim::geometry::water_reach::barycentric_interpolate;
use blam_sim::scenario::scenario_level_assembly_reach::ReachLevelAssembly;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{BackendTags, TagRef};

use super::level::{ReachPartLighting, cluster_part_lighting, reach_level_bindings};
use super::materials::{ReachCubemapTable, ReachLevelBindings, level_texture};
use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{Mat4, mat_mul};
use crate::app::model_preview::next::games::halo3::level_frame::{BlockValue, blend_key, halo3_view_projection};
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use crate::app::model_preview::next::games::halo3::shadows::invert4;
use crate::app::model_preview::next::games::halo3::transparents::{
    ExplicitMaterial, FrameSlot, Layer, LayerMaterial, LayerMaterials, LayerOutput, LayerStage, LayerTargets, MethodRef, attribute, missing_texture, pick_kind,
    push_f32s,
};
use crate::app::model_preview::next::games::halo3::water::{
    CORNER_BC, UNDERWATER_FOG_ENTRY, WaterFrame, WaterPatchMesh, overlay_block, push_underwater_fog, ripple_buffer_center, ripple_stages, screen_strip_layout,
    underwater_fog_state, underwater_fog_textures,
};
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::StreamStep;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::layout_id_with;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render::render_mesh::StreamDesc;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageDesc;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;
use crate::core::source::TagSource;

/// The frame entry Reach's water draws at (its stage selects it).
pub const REACH_WATER_ENTRY: EntryName = EntryName("reach_water");

/// The pick kind of a water part: Halo 3's water kind. A kind is four bits
/// (`PickId::new` takes 1..=15); 3 is free in a Reach scene (1 instance, 2
/// object, 4 decal, 6 patchy fog, 7 planar fog, 10 flares, 11 shadow
/// prisms, 12 `stli` lights, 13 sky, 14 screen fog, 15 decorators and the
/// SSAO quad).
pub const REACH_WATER_PICK_KIND: u8 = pick_kind::WATER;
const _: () = assert!(REACH_WATER_PICK_KIND != 0 && REACH_WATER_PICK_KIND < 16);

/// Floats a water vertex carries: the triangle's three corners, its three
/// base texcoords, then the vertex's `bc`.
pub const REACH_WATER_VERTEX_FLOATS: usize = 3 * WATER_VERTEX_FLOATS + 6 + 3;
/// Bytes of a [`reach_water_layout`] vertex.
pub const REACH_WATER_VERTEX_BYTES: u32 = 4 * REACH_WATER_VERTEX_FLOATS as u32;
/// Vertices of the engine's patch.
pub const PATCH_VERTICES: usize = 136;
/// Above this many vertex and index bytes of patches, a level's tessellated
/// parts draw flat (module doc).
pub const PATCH_BUDGET_BYTES: u64 = 256 << 20;
/// `k_ripple_buffer_radius` (M `0x141845918`, 10.0).
pub const RIPPLE_BUFFER_RADIUS: f32 = 10.0;

/// Bytes of one triangle of the per-instance stream: its record (42
/// floats, stream 0's 168 bytes) and base texcoords (6, stream 2's 24).
pub const REACH_WATER_TRIANGLE_BYTES: u32 = 4 * (3 * WATER_VERTEX_FLOATS as u32 + 6);

/// Bytes one triangle drawn as a patch costs, expanded on the CPU.
pub const fn patch_bytes_per_triangle() -> u64 {
    PATCH_VERTICES as u64 * REACH_WATER_VERTEX_BYTES as u64 + WATER_PATCH_INDEX_COUNT as u64 * 4
}

/// Bytes one triangle drawn as a patch costs, instanced: its stream element
/// (the patch is shared).
pub const fn instanced_bytes_per_triangle() -> u64 {
    REACH_WATER_TRIANGLE_BYTES as u64
}

/// `s_vertex_type_water_shading` under `PC_WATER_TESSELLATION` (kit
/// `shaders\water\water.hlsl`), every attribute at its semantic's fixed
/// location: the 42 corner floats over `POSITION0..7`, `TEXCOORD0..1`
/// (vec4) and `TEXCOORD2` (vec2); the base texcoords over `NORMAL0` (vec4)
/// and `NORMAL1` (vec2); `bc` at `TEXCOORD3`.
pub fn reach_water_layout() -> VertexLayout {
    use VertexFormat::{Float32x2, Float32x3, Float32x4};
    let mut attributes = Vec::new();
    for (i, semantic) in ["POSITION0", "POSITION1", "POSITION2", "POSITION3", "POSITION4", "POSITION5", "POSITION6", "POSITION7", "TEXCOORD0", "TEXCOORD1"].into_iter().enumerate() {
        attributes.push(attribute(semantic, Float32x4, 16 * i as u32));
    }
    attributes.push(attribute("TEXCOORD2", Float32x2, 160));
    attributes.push(attribute("NORMAL0", Float32x4, 168));
    attributes.push(attribute("NORMAL1", Float32x2, 184));
    attributes.push(attribute("TEXCOORD3", Float32x3, 192));
    VertexLayout { stride: REACH_WATER_VERTEX_BYTES, attributes }
}

/// The per-instance stream: [`reach_water_layout`]'s triangle attributes
/// (`POSITION0..7`, `TEXCOORD0..2`, `NORMAL0..1`) at their offsets, one
/// element a triangle.
pub fn reach_water_instance_layout() -> VertexLayout {
    let mut layout = reach_water_layout();
    layout.attributes.retain(|a| a.offset < REACH_WATER_TRIANGLE_BYTES);
    layout.stride = REACH_WATER_TRIANGLE_BYTES;
    layout
}

/// The patch's stream (MCC's stream 1): `bc` at `TEXCOORD3`, per vertex.
pub fn reach_water_patch_layout() -> VertexLayout {
    VertexLayout { stride: 12, attributes: vec![attribute("TEXCOORD3", VertexFormat::Float32x3, 0)] }
}

/// The layout id Reach water's passes name: the patch with the triangles
/// beside it, per instance.
pub fn reach_water_instanced_layout_id() -> VertexLayoutId {
    let stream = StreamDesc { layout: reach_water_instance_layout(), step: Some(StreamStep::Instance), ..StreamDesc::default() };
    layout_id_with(&reach_water_patch_layout(), [&stream])
}

/// `part`'s per-instance stream: per triangle its record and base
/// texcoords.
pub fn pack_reach_water_instances(part: &WaterPart) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(part.triangles.len() * REACH_WATER_TRIANGLE_BYTES as usize);
    for (record, base) in part.triangles.iter().zip(&part.base_texcoords) {
        push_f32s(&mut bytes, record);
        push_f32s(&mut bytes, base);
    }
    bytes
}

/// The engine's patch as a shared [`WaterPatchMesh`]
/// (`water_patch_barycentrics`).
pub fn reach_engine_patch() -> WaterPatchMesh {
    let (patch, indices) = water_patch_barycentrics();
    WaterPatchMesh::of(&patch, &indices)
}

/// A part's mesh: `patch`, `triangles` ([`pack_reach_water_instances`]) as
/// its per-instance stream, one part of `material`, bounded by `bounds`.
pub fn reach_water_mesh(patch: &WaterPatchMesh, triangles: Vec<u8>, material: MaterialId, bounds: Aabb) -> MeshDesc {
    MeshDesc {
        layout: reach_water_patch_layout(),
        vertices: Arc::clone(&patch.vertices),
        indices: Arc::clone(&patch.indices),
        parts: vec![MeshPart { index_start: 0, index_count: patch.indices.len() as u32, material, kind: PartKind::Opaque, sort: None }],
        streams: vec![StreamDesc::per_instance(reach_water_instance_layout(), Arc::from(triangles))],
        bounds,
    }
}

/// Vertex `index` of a water mesh's first triangle (instance 0) as the
/// vertex shader places it before displacement: an instanced mesh's patch
/// `bc` over its first stream element, an expanded mesh's own vertex. `None`
/// for a mesh of neither water layout.
#[cfg(test)]
pub fn reach_water_vertex_position(desc: &MeshDesc, index: usize) -> Option<[f32; 3]> {
    let f = |bytes: &[u8], k: usize| bytes.get(4 * k..4 * k + 4).map(|b| f32::from_le_bytes(b.try_into().expect("four bytes")));
    if desc.layout_id() == reach_water_instanced_layout_id() {
        let record = desc.streams.first()?.bytes.as_deref()?;
        let corner = |c: usize| -> Option<[f32; 3]> { Some([f(record, WATER_VERTEX_FLOATS * c)?, f(record, WATER_VERTEX_FLOATS * c + 1)?, f(record, WATER_VERTEX_FLOATS * c + 2)?]) };
        let vertices = &desc.vertices[..];
        let bc = [f(vertices, 3 * index)?, f(vertices, 3 * index + 1)?, f(vertices, 3 * index + 2)?];
        return Some(barycentric_interpolate([corner(0)?, corner(1)?, corner(2)?], bc));
    }
    if desc.layout_id() == reach_water_layout().id() {
        let stride = REACH_WATER_VERTEX_BYTES as usize;
        return desc.vertices.get(index * stride..(index + 1) * stride).map(reach_water_position);
    }
    None
}

fn push_vertex(bytes: &mut Vec<u8>, record: &[f32], base: &[f32; 6], bc: &[f32; 3]) {
    push_f32s(bytes, record);
    push_f32s(bytes, base);
    push_f32s(bytes, bc);
}

/// `part`'s triangles as three vertices each, corner `k` with
/// [`CORNER_BC`]`[k]` (corner 1 takes `bc.z`, as `barycentric_interpolate`
/// reads it).
pub fn pack_reach_water_triangles(part: &WaterPart) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(part.triangles.len() * 3 * REACH_WATER_VERTEX_BYTES as usize);
    for (record, base) in part.triangles.iter().zip(&part.base_texcoords) {
        for bc in &CORNER_BC {
            push_vertex(&mut bytes, record, base, bc);
        }
    }
    bytes
}

/// `part`'s triangles as the engine's patches: per triangle the 136 patch
/// vertices (`water_patch_barycentrics`), each carrying the triangle's
/// record, and the patch's 675 indices moved to the triangle's first
/// vertex (`DrawIndexedInstanced(675, triangles)` unrolled).
pub fn pack_reach_water_patches(part: &WaterPart) -> Result<(Vec<u8>, Vec<u32>), String> {
    let (patch, patch_indices) = water_patch_barycentrics();
    let triangles = part.triangles.len().min(part.base_texcoords.len());
    let mut bytes = Vec::with_capacity(triangles * patch.len() * REACH_WATER_VERTEX_BYTES as usize);
    let mut indices = Vec::with_capacity(triangles * patch_indices.len());
    for (t, (record, base)) in part.triangles.iter().zip(&part.base_texcoords).enumerate() {
        let first = u32::try_from(t * patch.len()).map_err(|_| "too many water triangles for 32-bit indices")?;
        for bc in &patch {
            push_vertex(&mut bytes, record, base, bc);
        }
        indices.extend(patch_indices.iter().map(|&i| first + u32::from(i)));
    }
    Ok((bytes, indices))
}

/// A packed vertex's position as the vertex shader interpolates it (before
/// any displacement).
#[cfg(test)]
pub fn reach_water_position(vertex: &[u8]) -> [f32; 3] {
    let f = |k: usize| f32::from_le_bytes(vertex[4 * k..4 * k + 4].try_into().expect("four bytes"));
    let corner = |c: usize| [f(WATER_VERTEX_FLOATS * c), f(WATER_VERTEX_FLOATS * c + 1), f(WATER_VERTEX_FLOATS * c + 2)];
    let at = REACH_WATER_VERTEX_FLOATS - 3;
    barycentric_interpolate([corner(0), corner(1), corner(2)], [f(at), f(at + 1), f(at + 2)])
}

/// `k_ps_texcoord_to_world_matrix` for `view`: `(u, v, depth, 1)` to the
/// world point, homogeneous, where `(u, v)` is the shader's `position_ss`
/// (`clip · (0.5, −0.5, 1, 1) + (0.5, 0.5, 0, 0) · w` over w, from the clip
/// position the layer pass computes with [`halo3_view_projection`]) and the
/// depth is what the frame's depth target holds there (the view's own
/// convention: reversed). Written like `View_Projection` ([`BlockValue::mat4`]),
/// so `mul(p, M)` in the shader is `M · p`.
pub fn texcoord_to_world(view: &View) -> Option<Mat4> {
    let inverse = invert4(&halo3_view_projection(view))?;
    // (u, v, d, 1) to the clip position over w: x = 2u − 1, y = 1 − 2v.
    let screen: Mat4 = [[2.0, 0.0, 0.0, 0.0], [0.0, -2.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-1.0, 1.0, 0.0, 1.0]];
    Some(mat_mul(&inverse, &screen))
}

/// The state pass 2 draws a part in (`render_water`, the part function):
/// depth tested (attached read-only: module doc), cull `cw` (the renderer's
/// back, as Halo 3's water) or `ccw` under water, RGB writes only; opaque,
/// or blend mode 5 (one, inverse source alpha) for the entries drawn
/// without a scene copy.
pub fn reach_water_state(blend_mode: u8, underwater: bool) -> PassState {
    let mut state = PassState {
        depth_write: false,
        cull: if underwater { CullKey::FRONT } else { CullKey::BACK },
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    };
    if blend_mode == 5 {
        state.blend[0] = blend_key(Gen3Blend::PreMultiplied);
    }
    state
}

/// The scene copy (the lit colour into [`LayerTargets::scene_copy`]) and the
/// water parts into the lit target, depth read-only.
#[cfg(test)]
pub fn reach_water_stages(targets: &LayerTargets) -> Vec<LayerStage> {
    reach_water_stages_with(targets, false)
}

/// [`reach_water_stages`], with the underwater fog between the copy and the
/// water when `fog` (`render_water`: the copy, `render_underwater_fog`, then
/// the parts).
#[cfg(test)]
pub fn reach_water_stages_with(targets: &LayerTargets, fog: bool) -> Vec<LayerStage> {
    reach_water_stages_copying(targets, fog, None)
}

/// [`reach_water_stages_with`], with the depth copied into `depth_copy`
/// before the parts where given (`render_water`: the depth surface copied,
/// then the parts drawn at z mode 0, writing the depth the fog after them
/// reads), the parts then writing the depth instead of reading it only.
pub fn reach_water_stages_copying(targets: &LayerTargets, fog: bool, depth_copy: Option<TargetRef>) -> Vec<LayerStage> {
    let lit = targets.lit.first().copied().unwrap_or(targets.depth);
    let fog = fog.then(|| LayerStage {
        slot: FrameSlot::Water,
        stage: StageDesc {
            name: "reach underwater fog",
            kind: StageKind::Draw,
            targets: targets.set(&targets.lit),
            select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
            entry: UNDERWATER_FOG_ENTRY,
            order: DrawOrder::StateSorted,
            // The fog `Load`s the depth.
            depth_read_only: true,
            ..StageDesc::default()
        },
    });
    let mut stages = vec![
        LayerStage {
            slot: FrameSlot::Water,
            stage: StageDesc {
                name: "reach water scene copy",
                kind: StageKind::Copy { from: lit.index(), to: targets.scene_copy.index() },
                select: Select { tags: DrawableTags(0), pass: PassFilter::All },
                entry: REACH_WATER_ENTRY,
                ..StageDesc::default()
            },
        },
        LayerStage {
            slot: FrameSlot::Water,
            stage: StageDesc {
                name: "reach water",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit),
                select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
                entry: REACH_WATER_ENTRY,
                order: DrawOrder::StateSorted,
                depth_read_only: depth_copy.is_none(),
                ..StageDesc::default()
            },
        },
    ];
    if let Some(copy) = depth_copy {
        stages.insert(
            1,
            LayerStage {
                slot: FrameSlot::Water,
                stage: StageDesc {
                    name: "reach water depth copy",
                    kind: StageKind::Copy { from: targets.depth.index(), to: copy.index() },
                    select: Select { tags: DrawableTags(0), pass: PassFilter::All },
                    entry: REACH_WATER_ENTRY,
                    ..StageDesc::default()
                },
            },
        );
    }
    if let Some(fog) = fog {
        stages.insert(1, fog);
    }
    stages
}

/// Reach's underwater fog from explicit 58's `shadow_apply` pass
/// (`underwater_vs/ps`: the strip's corners from `SV_VertexID`, the scene
/// copy at `tex_ldr_buffer` and the depth at `tex_depth_buffer`, the water
/// constants, `g_exposure`), with `stage` the kept text of a stage the pass
/// names: an [`ExplicitMaterial`] for [`reach_water_layer_with`].
pub fn reach_underwater_fog(
    pass: &PassRef,
    stage: impl Fn(ShaderId) -> Option<(Arc<str>, bool)>,
    globals: Option<Arc<crate::app::model_preview::next::games::halo3::level_frame::Halo3LevelState>>,
    targets: &LayerTargets,
) -> Result<ExplicitMaterial, String> {
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    let mut stages = Vec::new();
    let mut keep = |id: ShaderId| -> Result<ShaderId, String> {
        let (source, fragment) = stage(id).ok_or("reach underwater fog: a stage the shaders did not keep")?;
        let kept = ShaderStage { label: "reach underwater fog", source: StageSource::Glsl { source, fragment }, entry: "main".to_owned() };
        let id = kept.id();
        stages.push(kept);
        Ok(id)
    };
    let vertex = keep(pass.vertex)?;
    let fragment = pass.fragment.map(&mut keep).transpose()?;
    let pass = PassRef { vertex, fragment, layout: screen_strip_layout().id(), interface: pass.interface.clone(), state: underwater_fog_state() };
    let mut fog = ExplicitMaterial::new(pass, UNDERWATER_FOG_ENTRY, Vec::new(), SortLayer::NORMAL);
    fog.textures = underwater_fog_textures(&fog.texture_names(), targets);
    fog.stages = stages;
    fog.globals = globals;
    Ok(fog)
}

/// The exposure a Reach water draw reads at the view's `stops`: Reach's
/// `restore_render_target_globals_with_exposure` values
/// ([`stops_exposure`], `2^S / 8` in `.r`: the lit target holds light three
/// stops down), the same every Reach level material takes
/// (`ReachMaterial::set_exposure_stops`). The water layer's materials sit on
/// Halo 3's layer path, whose `halo3_global` answers Halo 3's
/// `2^S / 1.4938` (5.36 times Reach's): the water's colour, reflection and
/// diffuse all scale by it (`water_shading`: `output_color.rgb *=
/// g_exposure.r`; the refraction divides it back out), so the lake and the
/// puddles drew that much over the level around them.
pub fn reach_water_exposure(stops: f32) -> [(&'static str, BlockValue); 2] {
    use blam_sim::render::render_exposure::stops_alt_exposure;
    use blam_sim::render::render_exposure::stops_exposure;
    [("g_exposure", BlockValue::vec4(stops_exposure(stops))), ("g_alt_exposure", BlockValue::vec4(stops_alt_exposure(stops)))]
}

/// Clamped, bilinear (`submit_extern_texture`).
fn bilinear_clamp() -> SamplerState {
    SamplerState { filter: Filter::Bilinear, ..SamplerState::point_clamp() }
}

/// An engine texture's name ([`blam_shade::interface::texture_binding_name`]);
/// a method parameter keeps its whole name, so it is never taken for one.
fn engine_name(name: &str) -> &str {
    use blam_shade::interface::{TextureOrigin, texture_binding_name};
    match texture_binding_name(name) {
        (TextureOrigin::UserParameter, _) => name,
        (_, bare) => bare,
    }
}

/// Whether a part is drawn as displaced patches (the part function's
/// `k_is_water_tessellated`): the switch, the scene copy, the method's
/// `waveshape` option `default` (its first option, 0) and per-pixel
/// lighting.
pub fn tessellates(switch: bool, refraction: bool, waveshape: i64, lighting: ReachPartLighting) -> bool {
    switch && refraction && waveshape == 0 && !matches!(lighting, ReachPartLighting::PerVertex { .. })
}

/// A water part's material: B-8's [`LayerMaterial`] over the method's flat
/// entry, the water renderer's constants written over its block, its
/// cluster's lightmap and cubemap, the scene copy and the depth bound by
/// name, the cull flipped under water (module doc).
pub struct ReachWaterMaterial {
    inner: Arc<dyn MaterialPasses>,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub entry: WaterEntry,
    pub lighting: ReachPartLighting,
    pub tessellated: bool,
    level: Arc<ReachLevelBindings>,
    frame: Arc<WaterFrame>,
    cubemaps: Option<Arc<ReachCubemapTable>>,
    scene_copy: TargetRef,
    depth: TargetRef,
}

impl ReachWaterMaterial {
    /// Whether the part binds a per-pixel lightmap (`k_is_lightmap_exist`).
    pub fn lightmap_exists(&self) -> bool {
        matches!(self.lighting, ReachPartLighting::PerPixel) && self.level.direction.is_some() && self.level.intensity.is_some()
    }

    /// Every constant it writes for a draw seen from `view` at `seconds`,
    /// of an instance lit by `lighting` (its per-vertex offset).
    pub fn values(&self, view: &View, seconds: f32, lighting: InstanceLighting) -> Vec<(&'static str, BlockValue)> {
        let mut values = self.frame.constants(view, seconds);
        let interacting = self.frame.interacting(seconds);
        let center = ripple_buffer_center(view);
        values.retain(|(name, _)| *name != "k_ripple_buffer_radius");
        values.extend([
            ("k_is_water_interaction_ps", BlockValue::Int(i32::from(interacting))),
            ("k_is_water_tessellated", BlockValue::Int(i32::from(self.tessellated))),
            ("k_is_lightmap_exist", BlockValue::Int(i32::from(self.lightmap_exists()))),
            ("k_ripple_buffer_radius", BlockValue::vec4([RIPPLE_BUFFER_RADIUS, 0.0, 0.0, 0.0])),
            ("k_view_dependent_buffer_center_shifting", BlockValue::vec4([center[0], center[1], 0.0, 0.0])),
            ("p_lightmap_compress_constant_0", BlockValue::vec4(self.level.compress)),
        ]);
        // The layer state's globals are Halo 3's (`2^S / 1.4938`); Reach's
        // water ends `output_color.rgb *= g_exposure.r` like every Reach
        // pass, at Reach's exposure ([`reach_water_exposure`]).
        let stops = self.frame.setup.state.as_ref().map_or(0.0, |state| state.view().camera_fx.stops());
        values.extend(reach_water_exposure(stops));
        if let Some(m) = texcoord_to_world(view) {
            values.push(("k_ps_texcoord_to_world_matrix", BlockValue::mat4(&m)));
        }
        // The control of `forge_halo_water_reads_the_camera`: the block's
        // `Camera_To_World` left zero, as before the layer globals named it.
        #[cfg(test)]
        if tests::CAMERA_TO_WORLD_UNSET.load(std::sync::atomic::Ordering::Relaxed) {
            values.push(("Camera_To_World", BlockValue::Floats(vec![[0.0; 4]; 4])));
        }
        // The part function writes the cluster's offset as it is (x) and the
        // block's hdr scale (y), M `0x140811200`.
        if let (InstanceLighting::PerVertex { offset, .. }, Some((_, hdr))) = (lighting, self.level.per_vertex.as_ref()) {
            values.push(("per_vertex_lighting_offset", BlockValue::vec4([offset as i32 as f32, *hdr, 0.0, 0.0])));
        }
        values
    }
}

impl MaterialPasses for ReachWaterMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }

    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let mut pass = self.inner.pass(entry, vertex)?;
        if self.frame.camera_underwater().is_some() {
            // `render_water`: cull mode 3 (`ccw`) under water.
            pass.state.cull = CullKey::FRONT;
        }
        Some(pass)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.inner.uniforms(entry)
    }

    /// Never: a per-vertex draw's block holds its cluster's offset, and the
    /// cubemap is its cluster's.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let mut bytes = self.inner.draw_block(entry, draw)?;
        if let Some(interface) = draw.pass.interface.as_deref() {
            let lighting = draw.scene.instances.get(draw.instance as usize).map_or(InstanceLighting::None, |i| i.lighting);
            overlay_block(&mut bytes, interface, &self.values(draw.view, draw.scene.constants.view.time, lighting));
        }
        Some(bytes)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let mut textures = self.inner.draw_textures(entry, draw);
        let Some(interface) = draw.pass.interface.as_deref() else { return textures };
        let instance = draw.scene.instances.get(draw.instance as usize);
        for (i, binding) in interface.textures.iter().enumerate() {
            let replacement = match engine_name(&binding.name) {
                "scene_ldr_texture" => Some(MaterialTexture::frame(self.scene_copy, bilinear_clamp())),
                "depth_buffer" => Some(MaterialTexture::frame(self.depth, SamplerState::point_clamp())),
                // The ripple slope (`ripple_slope`'s surface 63), where the
                // frame has it; read only while interacting.
                "tex_ripple_buffer_slope_height" | "ps_tex_ripple_buffer_slope_height" | "vs_tex_ripple_buffer_slope_height" => {
                    self.frame.setup.ripple_slope.map(|slope| MaterialTexture::frame(slope, bilinear_clamp()))
                }
                // `render_method_submit_dynamic_cubemap`: the cluster's.
                "dynamic_environment_map_0" | "dynamic_environment_map_1" => self.cubemaps.as_ref().map(|table| table.texture(instance.and_then(|i| i.cluster), instance.and_then(|i| i.cubemap))),
                _ => level_texture(&binding.name, &self.level),
            };
            if let Some(texture) = replacement {
                if textures.len() <= i {
                    textures.resize_with(i + 1, || missing_texture(&binding.name));
                }
                textures[i] = texture;
            }
        }
        textures
    }

    /// A per-vertex part's pass reads its cluster's block
    /// (`per_vertex_lightprobe_buffer`, vertex buffer 17).
    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let Some(pass) = self.inner.pass(entry, VertexKind::World) else { return Vec::new() };
        let _ = draw;
        match (&self.level.per_vertex, pass.interface.as_deref().is_some_and(|i| !i.buffers.is_empty())) {
            (Some((data, _)), true) => vec![data.clone()],
            // The water method declares the buffer in every entry; a level
            // with no per-vertex lighting has none to give, and only a
            // per-vertex part (which such a level has none of) reads it.
            (None, true) => vec![StorageData::new(Arc::from(vec![0u8; 16]))],
            _ => Vec::new(),
        }
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }
}

/// The control of `forge_halo_water_writes_the_depth`: the level composed
/// without the depth copy (the water's depth read-only, as before).
#[cfg(test)]
pub static WATER_DEPTH_UNCOPIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where a level's water copies the depth before its parts
/// ([`ReachWaterSetup::depth_copy`]): Reach's frame target 12.
pub fn reach_water_depth_copy() -> Option<TargetRef> {
    #[cfg(test)]
    if WATER_DEPTH_UNCOPIED.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    Some(super::level_frame::WATER_DEPTH_TARGET)
}

/// What the water layer shares across its materials.
pub struct ReachWaterSetup {
    pub source: TagSource,
    /// The switches, the water volumes and the level view's state.
    pub frame: Arc<WaterFrame>,
    pub cubemaps: Option<Arc<ReachCubemapTable>>,
    /// The light table index a draw lit by no probe reads.
    pub sky_light: Option<u32>,
    /// The ripple passes over [`Self::frame`]'s ring (REACH-RIPPLE), drawn
    /// where the frame names both interaction surfaces.
    pub ripples: Option<super::ripples::ReachRipplePasses>,
    /// Where `render_water` copies the depth before the parts: the parts
    /// sample the copy and write the frame's depth (z mode 0) for the fog
    /// after them. `None`: the depth is read-only and sampled as it is.
    pub depth_copy: Option<TargetRef>,
}

/// What the layer built, for notes and gates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReachWaterStats {
    pub parts: usize,
    pub triangles: usize,
    /// Parts drawn as patches, and flat.
    pub patched: usize,
    pub flat: usize,
    /// Parts by lighting: per pixel, per vertex, none.
    pub lighting: [usize; 3],
    /// Tessellated parts drawn flat for the budget.
    pub over_budget: usize,
}

/// The `waveshape` option (the method's first) of the render method `method`.
fn waveshape_option(p: &BackendTags, method: &TagRef) -> i64 {
    let Ok(tag) = p.read_tag(&method.group, &method.path) else { return 0 };
    let root = tag.root();
    let options = root.field_path("render_method/options").and_then(|f| f.as_block());
    let first = options.and_then(|b| b.element(0)).and_then(|e| e.read_int_any("short")).map(|v| v as i64);
    first.unwrap_or(0)
}

/// [`reach_water_layer`], and with `fog` ([`reach_underwater_fog`]) and any
/// water volume, the underwater fog quad and its stage.
pub fn reach_water_layer_with(
    level: &Level,
    assembly: &ReachLevelAssembly,
    p: &BackendTags,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    setup: &ReachWaterSetup,
    fog: Option<ExplicitMaterial>,
) -> (Layer, ReachWaterStats) {
    let mut scene = Scene::default();
    let mut out = LayerOutput::default();
    let mut stats = ReachWaterStats::default();
    let expanded = setup.frame.setup.expanded;
    let layout = reach_water_layout();
    let layout_id = if expanded { layout.id() } else { reach_water_instanced_layout_id() };
    let stride = REACH_WATER_VERTEX_BYTES as usize;
    let patches = [WaterPatchMesh::flat(), reach_engine_patch()];
    let mut patch_used = [false; 2];
    let switch = setup.frame.setup.switches.tessellation;
    // `render_water_refraction` is on and a visible part makes the copy.
    let refraction = true;
    let mut waveshapes: HashMap<String, i64> = HashMap::new();
    // Patches only within the budget, over the parts that would take them.
    let mut tessellated_triangles = 0u64;
    let mut plan = Vec::new();
    for bsp in &assembly.bsps {
        let Some(loaded) = level.bsps.iter().find(|b| b.index == bsp.index) else { continue };
        for water in &bsp.water {
            let Some(part) = loaded.geometry.meshes.get(water.mesh).and_then(|m| m.parts.get(water.part)) else {
                out.notes.push(format!("water: bsp {} mesh {} part {} is not in the geometry", bsp.index, water.mesh, water.part));
                continue;
            };
            let lighting = match water.cluster {
                // Water is never `shader_foliage`.
                Some(cluster) => cluster_part_lighting(part, &bsp.lighting, usize::from(cluster), false),
                None => ReachPartLighting::Default,
            };
            let Some(method) = loaded.structure.materials.get(usize::from(part.material)) else {
                out.notes.push(format!("water: bsp {} material {} has no render method", bsp.index, part.material));
                continue;
            };
            let key = format!("{}.{}", method.path, method.group).to_ascii_lowercase();
            let waveshape = *waveshapes.entry(key).or_insert_with(|| waveshape_option(p, method));
            let tessellated = tessellates(switch, refraction, waveshape, lighting);
            if tessellated {
                tessellated_triangles += water.triangles.len() as u64;
            }
            plan.push((bsp, water, part.material, method, lighting, tessellated));
        }
    }
    let per_triangle = if expanded { patch_bytes_per_triangle() } else { instanced_bytes_per_triangle() };
    let patches_fit = tessellated_triangles * per_triangle <= PATCH_BUDGET_BYTES;
    let mut made: HashMap<(u8, u16, ReachPartLighting, bool), Option<MaterialId>> = HashMap::new();
    for (bsp, water, material_index, method, lighting, wants_patches) in plan {
        if water.triangles.is_empty() {
            continue;
        }
        let tessellated = wants_patches && patches_fit;
        if wants_patches && !patches_fit {
            stats.over_budget += 1;
        }
        let key = (bsp.index, material_index, lighting, tessellated);
        let material = match made.get(&key) {
            Some(known) => *known,
            None => {
                let per_pixel = !matches!(lighting, ReachPartLighting::PerVertex { .. });
                let (entry, blend_mode) = water_entry(per_pixel, refraction);
                let built = materials.method(&MethodRef::Tag { group: &method.group, path: &method.path }, Halo3Vertex::World, entry.name()).map(|(inner, inner_entry)| {
                    let mut state = reach_water_state(blend_mode, false);
                    // z mode 0 where the depth is copied (`render_water`).
                    state.depth_write = setup.depth_copy.is_some();
                    let layer = LayerMaterial::new(inner, layout_id, REACH_WATER_ENTRY, state, inner_entry);
                    let level_bindings = Arc::new(reach_level_bindings(&setup.source, Some(&bsp.lighting), lighting, setup.sky_light));
                    let id = MaterialId(scene.materials.len() as u32);
                    let material = ReachWaterMaterial {
                        inner: Arc::new(layer),
                        entry,
                        lighting,
                        tessellated,
                        level: level_bindings,
                        frame: Arc::clone(&setup.frame),
                        cubemaps: setup.cubemaps.clone(),
                        scene_copy: targets.scene_copy,
                        depth: setup.depth_copy.unwrap_or(targets.depth),
                    };
                    scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                    id
                });
                if built.is_none() {
                    out.notes.push(format!("water: {} {} gave no material", method.path, entry.name()));
                }
                made.insert(key, built);
                built
            }
        };
        let Some(material) = material else { continue };
        let bounds = Aabb::from_points(water.triangles.iter().flat_map(|t| [0, 1, 2].map(|c| [t[WATER_VERTEX_FLOATS * c], t[WATER_VERTEX_FLOATS * c + 1], t[WATER_VERTEX_FLOATS * c + 2]])));
        let desc = if expanded {
            let packed = if tessellated {
                pack_reach_water_patches(water)
            } else {
                let bytes = pack_reach_water_triangles(water);
                let count = (bytes.len() / stride) as u32;
                Ok((bytes, (0..count).collect()))
            };
            let (bytes, indices) = match packed {
                Ok(packed) => packed,
                Err(error) => {
                    out.notes.push(format!("water: bsp {} mesh {} part {}: {error}", bsp.index, water.mesh, water.part));
                    continue;
                }
            };
            out.bytes += bytes.len() as u64 + indices.len() as u64 * 4;
            let index_count = indices.len() as u32;
            MeshDesc {
                layout: layout.clone(),
                vertices: Arc::from(bytes),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count, material, kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds,
            }
        } else {
            let triangles = pack_reach_water_instances(water);
            if triangles.is_empty() {
                continue;
            }
            out.bytes += triangles.len() as u64;
            patch_used[usize::from(tessellated)] = true;
            reach_water_mesh(&patches[usize::from(tessellated)], triangles, material, bounds)
        };
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry { desc });
        let per_vertex = water.cluster.and_then(|c| bsp.lighting.clusters.get(usize::from(c)).copied().flatten());
        let instance_lighting = match (lighting, per_vertex) {
            (ReachPartLighting::PerVertex { .. }, Some(binding)) => InstanceLighting::PerVertex { bsp: bsp.index, offset: binding.offset as u32 },
            _ => InstanceLighting::None,
        };
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: instance_lighting,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: water.cluster.map(|c| (bsp.index, c)),
            tags: DrawableTags::WATER,
            pick: PickId::new(REACH_WATER_PICK_KIND, out.instances as u32),
        });
        stats.parts += 1;
        stats.triangles += water.triangles.len();
        if tessellated {
            stats.patched += 1;
        } else {
            stats.flat += 1;
        }
        stats.lighting[match lighting {
            ReachPartLighting::PerPixel => 0,
            ReachPartLighting::PerVertex { .. } => 1,
            _ => 2,
        }] += 1;
        out.meshes += 1;
        out.instances += 1;
    }
    // Each shared patch's arrays, counted once.
    out.bytes += patches.iter().zip(patch_used).filter(|(_, used)| *used).map(|(patch, _)| patch.bytes()).sum::<u64>();
    if stats.over_budget > 0 {
        out.notes.push(format!(
            "water: {} tessellated parts drawn flat: {tessellated_triangles} triangles of patches pass the {} MiB budget",
            stats.over_budget,
            PATCH_BUDGET_BYTES >> 20
        ));
    }
    out.notes.extend(setup.frame.setup.volumes.warnings.iter().cloned());
    let mut shaders = Vec::new();
    let fog = match fog {
        Some(fog) if !setup.frame.setup.volumes.instances.is_empty() => {
            shaders.clone_from(&fog.stages);
            push_underwater_fog(&mut scene, fog, &setup.frame);
            out.instances += 1;
            out.meshes += 1;
            true
        }
        _ => false,
    };
    // The ripple passes ahead of the copy (`animate_water_ripples`), where
    // the frame has the two surfaces and water to read them.
    let mut ripple_stage_list = Vec::new();
    if let (Some(passes), Some(height), Some(slope), true) = (&setup.ripples, setup.frame.setup.ripple_height, setup.frame.setup.ripple_slope, stats.parts > 0) {
        let added = passes.push(&mut scene);
        out.notes.extend(passes.notes.iter().cloned());
        if added > 0 {
            out.instances += added;
            out.meshes += added;
            shaders.extend(passes.stages.iter().cloned());
            ripple_stage_list = ripple_stages(height, slope);
        }
    }
    if out.instances > 0 {
        ripple_stage_list.extend(reach_water_stages_copying(targets, fog, setup.depth_copy));
        out.stages = ripple_stage_list;
    }
    (Layer::from_output("reach water", scene, out, shaders), stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{DepthConvention, look_along, mat_vec, reversed_infinite_projection};

    /// A triangle record with corners `a`, `b`, `c` (the rest zero but the
    /// vertex indices 1, 2, 3) and base texcoords 0.1…0.6.
    fn part(corners: [[f32; 3]; 3]) -> WaterPart {
        let mut record = [0.0f32; 3 * WATER_VERTEX_FLOATS];
        for (k, c) in corners.iter().enumerate() {
            record[WATER_VERTEX_FLOATS * k..WATER_VERTEX_FLOATS * k + 3].copy_from_slice(c);
            record[WATER_VERTEX_FLOATS * k + 13] = (k + 1) as f32;
        }
        WaterPart { triangles: vec![record], base_texcoords: vec![[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]], ..WaterPart::default() }
    }

    fn float(bytes: &[u8], k: usize) -> f32 {
        f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap())
    }

    /// 51 floats in 204 bytes, every attribute inside the stride and none
    /// overlapping; the corner floats land where the source's names put
    /// them: `lm1y_mi1_pos2xy` (`POSITION3`) holds corner 1's vertex index
    /// in .y and corner 2's x, y in .zw; `lm3y_mi3` (`TEXCOORD2`) corner 3's
    /// vertex index in .y; `bc` last.
    #[test]
    fn the_layout_follows_the_pc_water_vertex() {
        let layout = reach_water_layout();
        assert_eq!(layout.stride, 204);
        let mut spans: Vec<(u32, u32)> = layout.attributes.iter().map(|a| (a.offset, a.offset + a.format.size())).collect();
        spans.sort_unstable();
        assert!(spans.windows(2).all(|w| w[0].1 == w[1].0), "attributes tile the vertex: {spans:?}");
        assert_eq!(spans.last().map(|s| s.1), Some(204));
        let corners = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];
        let bytes = pack_reach_water_triangles(&part(corners));
        assert_eq!(bytes.len(), 3 * 204);
        let at = |semantic: &str| layout.attributes.iter().find(|a| a.location == crate::app::model_preview::next::games::halo3::transparents::location(semantic)).unwrap().offset as usize / 4;
        let p3 = at("POSITION3");
        assert_eq!([float(&bytes, p3 + 1), float(&bytes, p3 + 2), float(&bytes, p3 + 3)], [1.0, 4.0, 5.0], "mi1, pos2.xy");
        assert_eq!(float(&bytes, at("TEXCOORD2") + 1), 3.0, "mi3");
        assert_eq!(float(&bytes, at("NORMAL1")), 0.5, "bt3.x");
        assert_eq!([float(&bytes, at("TEXCOORD3")), float(&bytes, at("TEXCOORD3") + 2)], [0.0, 1.0], "corner 1's bc is (0, 0, 1)");
    }

    /// Flat: each vertex interpolates to its own corner. Patches: 136
    /// vertices and 675 indices a triangle, every vertex on the triangle,
    /// its corners among them, and every patch triangle wound as the
    /// triangle is (the cull sees one surface). The control: a vertex read
    /// with its `bc` reversed lands elsewhere.
    #[test]
    fn triangles_and_patches_lie_on_the_triangle() {
        let corners = [[0.0, 0.0, 1.0], [6.0, 0.0, 1.0], [0.0, 3.0, 1.0]];
        let water = part(corners);
        let flat = pack_reach_water_triangles(&water);
        for (k, vertex) in flat.as_chunks::<204>().0.iter().enumerate() {
            assert_eq!(reach_water_position(vertex), corners[k]);
        }
        let mut reversed = flat[..204].to_vec();
        let at = 4 * (REACH_WATER_VERTEX_FLOATS - 3);
        reversed[at..at + 12].copy_from_slice(&[1.0f32, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        assert_ne!(reach_water_position(&reversed), corners[0], "the control");
        let (bytes, indices) = pack_reach_water_patches(&water).unwrap();
        assert_eq!((bytes.len() / 204, indices.len()), (PATCH_VERTICES, WATER_PATCH_INDEX_COUNT));
        let positions: Vec<[f32; 3]> = bytes.as_chunks::<204>().0.iter().map(|vertex| reach_water_position(vertex)).collect();
        assert!(positions.iter().all(|p| (p[2] - 1.0).abs() < 1e-6 && p[0] >= -1e-5 && p[1] >= -1e-5 && p[0] / 6.0 + p[1] / 3.0 <= 1.0 + 1e-5));
        for c in corners {
            assert!(positions.iter().any(|p| p.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-5)));
        }
        let wind = |t: &[u32]| {
            let [a, b, c] = [0, 1, 2].map(|k| positions[t[k] as usize]);
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let base = (corners[1][0] - corners[0][0]) * (corners[2][1] - corners[0][1]) - (corners[1][1] - corners[0][1]) * (corners[2][0] - corners[0][0]);
        assert!(indices.chunks(3).all(|t| wind(t) * base > 0.0));
        assert!(patch_bytes_per_triangle() > 3 * u64::from(REACH_WATER_VERTEX_BYTES));
    }

    fn view() -> View {
        let position = [1.0, -2.0, 3.0];
        let forward = {
            let f: [f32; 3] = [0.8, 0.3, -0.2];
            let l = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
            f.map(|x| x / l)
        };
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, 16.0 / 9.0, 0.05),
            size: [640, 360],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// The shader's screen texcoord of a point and the depth stored there go
    /// back to the point through `k_ps_texcoord_to_world_matrix`, and that
    /// texcoord is the pixel the frame draws the point at (the screen fog's
    /// convention: clip y / w = 2·row/h − 1, `screen_fog::view_xform_inverse`).
    /// The control: the texcoord read the other way up misses.
    #[test]
    fn the_texcoord_matrix_returns_the_point_under_the_pixel() {
        let view = view();
        let m = texcoord_to_world(&view).unwrap();
        let point = [9.0, 1.0, 1.5];
        let clip = mat_vec(&halo3_view_projection(&view), [point[0], point[1], point[2], 1.0]);
        let (u, v, d) = (0.5 * clip[0] / clip[3] + 0.5, -0.5 * clip[1] / clip[3] + 0.5, clip[2] / clip[3]);
        let back = |u: f32, v: f32| {
            let h = mat_vec(&m, [u, v, d, 1.0]);
            [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
        };
        let found = back(u, v);
        for axis in 0..3 {
            assert!((found[axis] - point[axis]).abs() < 1e-2, "{found:?} vs {point:?}");
        }
        let view_clip = view.clip(point);
        let row = 0.5 + 0.5 * view_clip[1] / view_clip[3];
        assert!((v - row).abs() < 1e-5, "the texcoord's v {v} is the frame's row {row}");
        assert!((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v), "the point is in view");
        let flipped = back(u, 1.0 - v);
        assert!(flipped.iter().zip(point).any(|(a, b)| (a - b).abs() > 0.1), "the other way up must miss: {flipped:?}");
    }

    /// The part function's rules: patches only with the switch, the copy,
    /// waveshape `default` and per-pixel lighting; the entries and blend as
    /// `water_entry`; the state's cull flips under water and the blended
    /// entries take mode 5. Each case has its control.
    #[test]
    fn tessellation_entries_and_state_follow_the_part_function() {
        assert!(tessellates(true, true, 0, ReachPartLighting::PerPixel));
        assert!(tessellates(true, true, 0, ReachPartLighting::Default));
        assert!(!tessellates(false, true, 0, ReachPartLighting::PerPixel));
        assert!(!tessellates(true, false, 0, ReachPartLighting::PerPixel));
        assert!(!tessellates(true, true, 1, ReachPartLighting::PerPixel));
        assert!(!tessellates(true, true, 0, ReachPartLighting::PerVertex { block: 0 }));
        let opaque = reach_water_state(0, false);
        assert_eq!((opaque.cull, opaque.depth_write, opaque.write_mask[0]), (CullKey::BACK, false, wgpu::ColorWrites::COLOR.bits() as u8));
        assert_eq!(reach_water_state(0, true).cull, CullKey::FRONT);
        assert_ne!(reach_water_state(5, false).blend[0], opaque.blend[0], "mode 5 blends");
        assert_eq!(reach_water_state(5, false).blend[0], blend_key(Gen3Blend::PreMultiplied));
        let stages = reach_water_stages(&LayerTargets { albedo: Vec::new(), lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(3) });
        assert_eq!(stages.len(), 2);
        assert!(matches!(stages[0].stage.kind, StageKind::Copy { from: 0, to: 6 }), "the lit colour into the copy first");
        assert!(stages[1].stage.depth_read_only && stages[1].stage.select.tags == DrawableTags::WATER && stages[1].stage.entry == REACH_WATER_ENTRY);
        // Under water: copy, fog, water (`render_water`'s order); the control
        // without the fog keeps two.
        let targets = LayerTargets { albedo: Vec::new(), lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(3) };
        let fogged = reach_water_stages_with(&targets, true);
        let entries: Vec<EntryName> = fogged.iter().map(|s| s.stage.entry).collect();
        assert_eq!(entries, vec![REACH_WATER_ENTRY, UNDERWATER_FOG_ENTRY, REACH_WATER_ENTRY]);
        assert!(matches!(fogged[0].stage.kind, StageKind::Copy { .. }) && fogged[1].stage.depth_read_only);
        assert_eq!(reach_water_stages_with(&targets, false).len(), 2);
        // With the depth copy (`render_water`): copy, depth copy, water
        // writing the depth; the control without it keeps the depth read-only.
        let copied = reach_water_stages_copying(&targets, false, Some(TargetRef::Frame(12)));
        assert_eq!(copied.len(), 3);
        assert!(matches!(copied[1].stage.kind, StageKind::Copy { from, to } if from == TargetRef::Depth.index() && to == TargetRef::Frame(12).index()));
        assert!(!copied[2].stage.depth_read_only && copied[2].stage.select.tags == DrawableTags::WATER);
    }

    /// The per-instance stream is the expansion's triangle data: each
    /// 192-byte element is the first 192 bytes of each expanded vertex of its
    /// triangle (the last 12 are `bc`), its layout the expansion's without
    /// `bc` at the same locations, and the patch's layout `bc` alone at
    /// `TEXCOORD3`. A part's mesh shares the engine patch's arrays, draws
    /// its triangles as GPU instances, names the instanced layout id, and its
    /// patch vertices land on the triangle as the expanded vertices do
    /// (`reach_water_vertex_position`). Controls: the bare patch layout's id
    /// is another; a mesh of neither water layout has no water position.
    #[test]
    fn instances_carry_the_expanded_triangles_beside_a_shared_patch() {
        let corners = [[0.0, 0.0, 1.0], [6.0, 0.0, 1.0], [0.0, 3.0, 1.0]];
        let mut water = part(corners);
        water.triangles.push(water.triangles[0]);
        water.base_texcoords.push([0.7; 6]);
        let instances = pack_reach_water_instances(&water);
        let expanded = pack_reach_water_triangles(&water);
        let (triangle, vertex) = (REACH_WATER_TRIANGLE_BYTES as usize, REACH_WATER_VERTEX_BYTES as usize);
        assert_eq!((triangle, instances.len()), (192, 2 * 192));
        for t in 0..2 {
            for k in 0..3 {
                assert_eq!(&expanded[(3 * t + k) * vertex..][..triangle], &instances[t * triangle..][..triangle], "triangle {t} vertex {k}");
            }
        }
        let full = reach_water_layout();
        let (instance, patch) = (reach_water_instance_layout(), reach_water_patch_layout());
        assert_eq!(instance.attributes.len() + patch.attributes.len(), full.attributes.len());
        assert!(instance.attributes.iter().all(|a| full.attributes.contains(a)));
        assert_eq!(patch.attributes[0].location, full.attributes.iter().find(|a| a.offset == REACH_WATER_TRIANGLE_BYTES).unwrap().location);
        let engine = reach_engine_patch();
        let bounds = Aabb::from_points(corners);
        let a = reach_water_mesh(&engine, instances.clone(), MaterialId(0), bounds);
        let b = reach_water_mesh(&engine, instances, MaterialId(0), bounds);
        assert!(Arc::ptr_eq(&a.vertices, &b.vertices) && Arc::ptr_eq(&a.indices, &b.indices), "one patch for every part");
        assert_eq!((a.vertices.len(), a.indices.len()), (PATCH_VERTICES * 12, WATER_PATCH_INDEX_COUNT));
        assert_eq!(a.stream_instances(), Some(2));
        assert_eq!(a.layout_id(), reach_water_instanced_layout_id());
        assert_ne!(patch.id(), reach_water_instanced_layout_id(), "control: the bare patch layout");
        // Patch vertex k lies where the expanded patch's vertex k does.
        let (patched, _) = pack_reach_water_patches(&water).unwrap();
        for k in 0..PATCH_VERTICES {
            let want = reach_water_position(&patched[k * vertex..][..vertex]);
            let got = reach_water_vertex_position(&a, k).unwrap();
            assert!(want.iter().zip(got).all(|(w, g)| (w - g).abs() < 1e-5), "vertex {k}: {got:?} vs {want:?}");
        }
        let flat = MeshDesc { layout: full, vertices: Arc::from(expanded), indices: Arc::from(vec![0u32, 1, 2]), parts: Vec::new(), streams: Vec::new(), bounds };
        assert_eq!(reach_water_vertex_position(&flat, 1), Some(corners[1]));
        let other = MeshDesc { layout: VertexLayout::plain(), ..flat };
        assert_eq!(reach_water_vertex_position(&other, 1), None, "control: not a water mesh");
        assert!(instanced_bytes_per_triangle() * 100 < patch_bytes_per_triangle());
    }

    /// F17 (the "nuclear" lake and the tan puddles): every forge_halo water
    /// draw's block holds Reach's exposure (`g_exposure.r = 2^S / 8`, what
    /// every Reach level material takes), not the layer path's Halo 3 value
    /// (`2^S / 1.4938`). Control: Halo 3's `halo3_global` for the same view
    /// (what the block held before) differs, so a block left on it fails.
    #[test]
    fn forge_halo_water_draws_at_reachs_exposure() {
        use blam_sim::render::render_exposure::stops_exposure;
        use crate::app::model_preview::next::games::halo3::level_frame::{LevelSource, halo3_global};
        use crate::app::model_preview::next::level::reach_compose::build_reach_level_scene;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let scenario = "levels\\multi\\forge_halo\\forge_halo";
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let source = LevelSource { tags_root: tags, game: GameId::HaloReach, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("forge_halo loads");
        let assembly = reach_level_assembly(&level, &provider);
        let scene = build_reach_level_scene(&level, &source, &assembly);
        let part = scene.reach.as_ref().expect("a Reach part");
        let globals = part.layer_state.as_ref().expect("the layer state").view();
        let stops = globals.camera_fx.stops();
        let reach = stops_exposure(stops)[0];
        let v = view();
        // The layer state answers Reach's rule now (`reach_exposure`); the
        // control asks Halo 3's.
        let halo3_rule = crate::app::model_preview::next::games::halo3::level_frame::Halo3ViewGlobals { reach_exposure: false, ..globals };
        let BlockValue::Floats(halo3) = halo3_global("g_exposure", &v, &halo3_rule).expect("Halo 3's g_exposure") else { panic!("a vec4") };
        assert!((halo3[0][0] - reach).abs() > reach * 0.5, "control: Halo 3's exposure {} is Reach's {reach}", halo3[0][0]);
        let mut checked = 0;
        for (i, instance) in scene.scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(DrawableTags::WATER) && !i.tags.intersects(DrawableTags::SKY)) {
            let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            let passes = &scene.scene.materials[desc.parts[0].material.0 as usize].passes;
            let pass = passes.pass(REACH_WATER_ENTRY, VertexKind::World).expect("a Reach water pass");
            let draw = DrawContext { stage: "water", view: &v, scene: &scene.scene, instance: i as u32, instances: &[i as u32], mesh: instance.mesh, part: 0, pass: &pass };
            let bytes = passes.draw_block(REACH_WATER_ENTRY, &draw).expect("a block");
            let member = pass.interface.as_ref().and_then(|f| f.block.as_ref()).and_then(|b| b.members.iter().find(|m| m.name == "g_exposure")).expect("the water reads g_exposure");
            let at = member.offset as usize;
            let r = f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            assert_eq!(r, reach, "instance {i}: g_exposure.r {r}, Reach's {reach}, Halo 3's {}", halo3[0][0]);
            checked += 1;
        }
        assert!(checked > 0, "forge_halo has water");
    }

    /// Set by the control of [`forge_halo_water_reads_the_camera`].
    pub(super) static CAMERA_TO_WORLD_UNSET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// The user's view of forge_halo's waterfall pool (F15): the size and
    /// the game's field of view of the user's window.
    const USER_SIZE: [u32; 2] = [1476, 946];

    /// forge_halo loaded and the user's camera, or `None` without the kit.
    fn forge_halo_at_the_pool() -> Option<(std::sync::Arc<crate::app::model_preview::next::level::load::LoadedLevel>, blam_sim::camera::flying_camera::FlyingCamera)> {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join("levels/multi/forge_halo/forge_halo.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return None;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::HaloReach,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\forge_halo\\forge_halo".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("forge_halo loads");
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = (-0.90, 62.62, 11.15, 1.75, -0.2);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::HaloReach), None, USER_SIZE);
        Some((loaded, camera))
    }

    /// `loaded` from `camera` with `layers`, upright RGBA rows.
    fn shoot_pool(
        loaded: &crate::app::model_preview::next::level::load::LoadedLevel,
        camera: &blam_sim::camera::flying_camera::FlyingCamera,
        layers: crate::app::model_preview::next::host::layers::LevelLayers,
        gpu: &blam_render::rasterizer::Gpu,
        caches: &mut blam_render::cache::ResourceCaches,
    ) -> Vec<[u8; 4]> {
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::shot::shoot_into;
        use crate::app::model_preview::next::host::layers::{layered_frame, visible_level_layered};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, scene_at};
        use blam_render::render::run_frame;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, USER_SIZE, false, &mut walk, layers);
        advance_level(&loaded.scene, camera, USER_SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let view = camera.view(USER_SIZE);
        let targets = SceneTargets::new(gpu, USER_SIZE);
        let mut last = Vec::new();
        for _ in 0..60 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let row = USER_SIZE[0] as usize * 4;
        let upright: Vec<u8> = last.chunks_exact(row).rev().flatten().copied().collect();
        upright.as_chunks::<4>().0.to_vec()
    }

    /// Writes `pixels` as `name` under `BABOON_WATER_SHOTS`, where set.
    fn save_pool(pixels: &[[u8; 4]], name: &str) {
        if let Ok(dir) = std::env::var("BABOON_WATER_SHOTS") {
            let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            image::RgbaImage::from_raw(USER_SIZE[0], USER_SIZE[1], bytes).expect("a whole picture").save(std::path::Path::new(&dir).join(name)).expect("the PNG saves");
        }
    }

    /// F15 (forge_halo's checkered lake), from the user's camera above the
    /// waterfall pool: the water's vertex stage takes `Camera_Position` out
    /// of Reach's `Camera_To_World` (`hlsl_constant_global_list`), which the
    /// layer path's globals never wrote, so the incident vector ran from the
    /// world origin: level with the water, at about 90 units. Fresnel sat at
    /// its maximum and the reflection read the cube's horizon, in hard pale
    /// patches over the lake. With the camera's own matrix the lake is the
    /// game's deep blue with fine ripples. Control: the block's
    /// `Camera_To_World` left zero shows the patches. The metric: the share
    /// of the open water below the rocks whose green passes 130.
    #[test]
    fn forge_halo_water_reads_the_camera() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::host::layers::LevelLayers;
        let Some((loaded, camera)) = forge_halo_at_the_pool() else { return };
        let Some(gpu) = blam_render::harness::device::gpu_for("forge_halo_water_reads_the_camera") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The open water below the rocks, right of the sand.
        let pale = |p: &[[u8; 4]]| -> f32 {
            let window: Vec<[u8; 4]> = (600..940).step_by(2).flat_map(|y| (600..1400).step_by(2).map(move |x| (x, y))).map(|(x, y)| p[y * USER_SIZE[0] as usize + x]).collect();
            window.iter().filter(|px| px[1] > 130).count() as f32 / window.len() as f32
        };
        CAMERA_TO_WORLD_UNSET.store(true, std::sync::atomic::Ordering::Relaxed);
        let unset = shoot_pool(&loaded, &camera, LevelLayers::ALL_ON, gpu, &mut caches);
        CAMERA_TO_WORLD_UNSET.store(false, std::sync::atomic::Ordering::Relaxed);
        let fixed = shoot_pool(&loaded, &camera, LevelLayers::ALL_ON, gpu, &mut caches);
        save_pool(&fixed, "forge_halo-water-camera.png");
        save_pool(&unset, "forge_halo-water-no-camera.png");
        let (control, after) = (pale(&unset), pale(&fixed));
        println!("  pale share of the open water: {after:.4} with the camera, {control:.4} without");
        // Calibrated on the 17:25 build (REACH-LM's sun mask and sky sun):
        // 0.063 with the camera, 0.299 without.
        assert!(control > 0.2, "control: without the camera the lake shows its pale patches ({control:.4})");
        assert!(after < 0.12, "the lake shows pale patches ({after:.4})");
    }

    /// F15 (the pale wedge below forge_halo's waterfall), from the user's
    /// camera: MCC's `render_water` copies the depth surface before the
    /// parts and draws them at z mode 0, writing the depth, so the fog after
    /// them (stage 12) fogs the water surface's distance. With the depth
    /// read-only (the control) the fog read the lake bed's, deep under the
    /// rocks, and thickened over the bed's triangles in a pale wedge. The
    /// metric: what the fog adds to the pool near the rocks (the frame with
    /// the fog layer against it without), its mean and its spread.
    #[test]
    fn forge_halo_water_writes_the_depth() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::host::layers::LevelLayers;
        let Some(gpu) = blam_render::harness::device::gpu_for("forge_halo_water_writes_the_depth") else { return };
        let fog_added = |uncopied: bool| -> Option<(f32, f32)> {
            super::WATER_DEPTH_UNCOPIED.store(uncopied, std::sync::atomic::Ordering::Relaxed);
            let loaded = forge_halo_at_the_pool();
            super::WATER_DEPTH_UNCOPIED.store(false, std::sync::atomic::Ordering::Relaxed);
            let (loaded, camera) = loaded?;
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let fogged = shoot_pool(&loaded, &camera, LevelLayers::ALL_ON, gpu, &mut caches);
            let clear = shoot_pool(&loaded, &camera, LevelLayers::parse_off("fog").expect("the fog layer"), gpu, &mut caches);
            save_pool(&fogged, if uncopied { "forge_halo-water-depth-read-only.png" } else { "forge_halo-water-depth-written.png" });
            // The pool from the rocks to the near shallows.
            let added: Vec<f32> = (340..560)
                .step_by(2)
                .flat_map(|y| (500..1100).step_by(2).map(move |x| y * USER_SIZE[0] as usize + x))
                .map(|i| (0..3).map(|c| f32::from(fogged[i][c]) - f32::from(clear[i][c])).sum::<f32>() / 3.0)
                .collect();
            let mean = added.iter().sum::<f32>() / added.len() as f32;
            let spread = (added.iter().map(|a| (a - mean).powi(2)).sum::<f32>() / added.len() as f32).sqrt();
            Some((mean, spread))
        };
        let Some(control) = fog_added(true) else { return };
        let after = fog_added(false).expect("forge_halo loads");
        println!("  the fog over the pool adds {:.2} (spread {:.2}) with the depth written, {:.2} (spread {:.2}) read-only", after.0, after.1, control.0, control.1);
        // Calibrated on the 17:09 and 17:25 builds: 3.80 written, 12.5 read-only.
        assert!(control.0 > 8.0, "control: with the depth read-only the fog thickens over the bed ({:.2})", control.0);
        assert!(after.0 < control.0 * 0.5, "the fog over the pool adds {:.2}, the control {:.2}", after.0, control.0);
    }
}
