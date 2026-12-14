//! Halo 3's water: cluster parts flagged `is water surface`, drawn after the
//! opaque world with their `shader_water`'s entry 4 `static_per_vertex`
//! (`water_shading_non_tessellation`) reading a copy of the lit scene and
//! the depth buffer. Package B-8. Source: 1-h3 §8 (part B).
//!
//! # What the GPU gets (1-h3 B.1.4)
//!
//! MCC draws each water triangle as one instance of a fixed 15-level
//! barycentric patch (`c_water_renderer::initialize`, MCC `0x180281034`; 136
//! vertices, 675 indices), the triangle's three corners passed as instance
//! data: stream 0 (156 bytes: per corner position, texcoord, tangent,
//! binormal, lightmap uv, packed across `POSITION0..7`, `TEXCOORD0..1`) and
//! stream 2 (72 bytes: per corner `local info` and `base texcoord`, across
//! `NORMAL0..4`), and the patch's barycentric `bc` (`TEXCOORD2`). The kit's
//! water source keeps that PC vertex (`water_fx` defines
//! `PC_WATER_TESSELLATION` under `pc`), so S-2 translates it as is.
//!
//! The renderer draws it the same way: one shared patch mesh (`bc` per
//! vertex, [`water_patch_layout`]) with the part's triangles beside it as a
//! per-instance stream (228 bytes a triangle, [`water_instance_layout`],
//! [`pack_water_part_instances`]), each part `675` indices × its triangles
//! as GPU instances ([`WaterPatchMesh`]). With the tessellation switch off
//! (`render_water_tessllation_on` false, 1-h3 B.6.2) every patch vertex is a
//! barycentric blend of the corners, so the base triangle is the same
//! surface (B.6.1): the patch is then the base triangle's three corners
//! ([`WaterPatchMesh::flat`]). `get_vertex` interpolates `v1·bc.z + v2·bc.y +
//! v3·bc.x` (`water_shading_fx:33-44`), so corner 1 takes `bc = (0, 0, 1)`.
//! The CPU expansion ([`pack_water_part_patch`]: each patch vertex carrying
//! its triangle's 57 floats and its `bc`, 240 bytes, [`water_layout`]) cost
//! 32,640 bytes a triangle (riverworld's 2,607: about 85 MB); it stays as
//! the reference the instanced draw is checked against
//! ([`WaterSetup::expanded`]).
//!
//! # Where the data is (1-h3 B.1.1-B.1.2)
//!
//! Corner `k` of water part `p` of mesh `m`: the mesh vertex
//! `raw indices[part.index_start + k]` (the level mesh's own vertices, the
//! lightmap's copy where valid: same parts and indices), and the water
//! vertex `raw water indices[water indices start[p] + k]` from the
//! structure's `render geometry/per mesh temporary[m]/raw water data[0]`
//! (`water indices start` is indexed by part index, 360 `0x8248f940`; water
//! parts come first in their mesh, so it is also their order among water
//! parts). Instanced geometry never carries water (B.1.1).
//!
//! # State and constants (1-h3 B.2 row 7, B.4; Ares `render_water.cpp`)
//!
//! Depth tested, not written (the read-only alias), opaque, every channel;
//! cull `cw` above water and `ccw` with the camera under water
//! (`render_shading`): [`WaterMaterial`]'s pass flips the cull by the level
//! view's camera each frame. The frame must skip water parts in its opaque
//! stages (MCC `render_cluster_mesh_part` `0x18028025C` tests the flag
//! first): water's definition lists `static_per_pixel`, so a structure
//! stage would draw it.
//!
//! [`WaterMaterial`] writes what `render_shading`, `render_cluster_parts`
//! and `render_water_part` set over the method's own block:
//! `k_is_water_tessellated` (the switch, on by default, and only for a pass
//! that can displace), `k_is_water_interaction`
//! (`render_water_interaction_on && is_active_ripple_exist()`: a ripple
//! added within 300 ticks; only an effect's ripple part adds one in a level
//! at rest, `super::ripples`), `k_is_camera_underwater`
//! (`scenario_position_underwater`, [`WaterVolumes`]), `k_is_lightmap_exist`
//! (the BSP has a per-pixel lightmap, whose `lightprobe_texture_array` it
//! then binds), `k_water_view_xform_inverse`, `k_water_player_view_constant`
//! (`(0, 0, 1, 1)`, `g_player_window_constants`), `k_ps_camera_position`,
//! the underwater murkiness and fog colour (defaults 0.8 and (0.1, 0.2,
//! 0.12), or the skya `underwater settings` element named like the water
//! group), `k_ripple_buffer_radius` (10) and `k_ripple_buffer_center`.
//!
//! # Under water (`render_underwater_fog`, MCC in `0x18028443C`)
//!
//! With the camera inside a `structure_design` water volume the frame draws
//! `water_ripple`'s `shadow_apply` entry as one full-screen strip between
//! the scene copy and the water ([`underwater_fog`]): z off, cull off, the
//! copy (bilinear) and the depth (point) as its two textures.
//!
//! # Interaction (`ripple_add`, `ripple_update`, `is_active_ripple_exist`)
//!
//! [`RippleState`] ports the CPU side: game events become 116-byte
//! particles in a 2,048 ring, `ripple_update_cs`'s step, and the 300-tick
//! activity window that gates `k_is_water_interaction`. The two GPU passes
//! (`animate_water`: `ripple_apply`, 8,192 instances of a strip reading the
//! ring, into the 800² height surface; `ripple_slope` into the slope surface
//! the water samples) are [`ripple_passes`] and [`ripple_stages`], drawn
//! where the frame names both surfaces ([`WaterSetup::ripple_height`],
//! [`WaterSetup::ripple_slope`], [`ripple_target_descs`]). A level's ripples
//! come from its effects' `rwrd` parts (`super::ripples`: 010's and 020's
//! `cascading_stream_splash`); a level without any never adds one, so its
//! water never reads them (interaction stays off, as the engine's is for
//! calm water).

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::geometry::geometry_definitions::{LevelMesh, MeshOwner};
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;

use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::{CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer};
use crate::app::model_preview::next::scene::mesh::{StreamStep, VertexFormat, layout_id_with};
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc,
    MeshEntry, MeshId, MeshPart, PartKind, PassRef, PickId, Scene, StorageData, StreamDesc, VertexKind, VertexLayout,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageDesc, StageKind, TargetDesc, TargetRef};
use crate::core::shader_interface::{UniformMember, ValueType, WgpuInterface};
use crate::core::source::TagSource;

use super::level_frame::{BitmapSource, BlockValue, Halo3LevelState, halo3_view_projection, write_block};
use super::shaders::{Halo3Explicit, Halo3Shaders, Halo3Vertex, WaterRippleEntry};
use super::shadows::invert4;
use super::transparents::{
    ExplicitMaterial, FrameSlot, Layer, LayerMaterial, LayerMaterials, LayerOutput, LayerStage, LayerTargets, MethodRef, attribute,
    missing_texture, pick_kind, push_f32s,
};

/// The entry water draws with (1-h3 B.2 row 7).
pub const WATER_ENTRY: EntryName = EntryName("static_per_vertex");

/// One `raw water vertices` element (`s_raw_water_append`, 36 bytes); its
/// `water velocity` has no reader in MCC (B.7 Q8).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RawWaterVertex {
    /// `.x` the wave displacement scale, `.y` the water depth.
    pub local_info: [f32; 3],
    pub base_texcoord: [f32; 3],
}

/// One mesh's water data.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshWater {
    /// `water indices start`, by part index.
    pub starts: Vec<u32>,
    /// `raw water indices`.
    pub indices: Vec<u32>,
    /// `raw water vertices`.
    pub vertices: Vec<RawWaterVertex>,
}

fn words(block: Option<blam_tags::TagBlock<'_>>) -> Vec<u32> {
    block
        .map(|b| b.iter().map(|e| e.read_int_any("word").unwrap_or(0) as u16 as u32).collect())
        .unwrap_or_default()
}

fn point(s: &TagStruct<'_>, name: &str) -> [f32; 3] {
    let p = s.read_point3d(name);
    [p.x, p.y, p.z]
}

/// Each mesh's water data under `geometry` (`render geometry`) of a
/// structure root, by mesh index; `None` for a mesh without any.
pub fn read_mesh_water(root: &TagStruct<'_>, geometry: &str) -> Vec<Option<MeshWater>> {
    let meshes = root.field_path(&format!("{geometry}/meshes")).and_then(|f| f.as_block());
    let temporary = root.field_path(&format!("{geometry}/per mesh temporary")).and_then(|f| f.as_block());
    let count = meshes.as_ref().map_or(0, |b| b.len());
    (0..count)
        .map(|m| {
            let starts = words(meshes.as_ref()?.element(m)?.field("water indices start").and_then(|f| f.as_block()));
            let data = temporary.as_ref()?.element(m)?.field("raw water data")?.as_block()?.element(0)?;
            let indices = words(data.field("raw water indices").and_then(|f| f.as_block()));
            let vertices: Vec<RawWaterVertex> = data
                .field("raw water vertices")
                .and_then(|f| f.as_block())
                .map(|b| b.iter().map(|v| RawWaterVertex { local_info: point(&v, "local info"), base_texcoord: point(&v, "base texcoord") }).collect())
                .unwrap_or_default();
            (!indices.is_empty() && !vertices.is_empty()).then_some(MeshWater { starts, indices, vertices })
        })
        .collect()
}

/// Every active BSP's water data.
#[derive(Debug, Clone, Default)]
pub struct WaterInputs {
    pub bsps: Vec<(BspIndex, Vec<Option<MeshWater>>)>,
    pub warnings: Vec<String>,
}

impl WaterInputs {
    pub fn mesh(&self, bsp: BspIndex, mesh: u16) -> Option<&MeshWater> {
        self.bsps.iter().find(|(b, _)| *b == bsp)?.1.get(usize::from(mesh))?.as_ref()
    }
}

/// Read each active BSP's water data from its structure tag (only BSPs with
/// water parts are read).
pub fn water_inputs_load(p: &mut dyn TagProvider, level: &Level) -> WaterInputs {
    let mut out = WaterInputs::default();
    for bsp in level.bsps.iter().filter(|b| !b.structure.water.is_empty()) {
        let Some(path) = level.scenario.bsps.get(usize::from(bsp.index)).and_then(|b| b.structure.as_ref()) else {
            continue;
        };
        match p.read_tag(&path.group, &path.path) {
            Ok(tag) => out.bsps.push((bsp.index, read_mesh_water(&tag.root(), "render geometry"))),
            Err(error) => out.warnings.push(format!("water: {} did not read: {error:?}", path.path)),
        }
    }
    out
}

/// Bytes per water vertex: the triangle's 39 + 18 floats, then `bc`.
pub const WATER_VERTEX_BYTES: u32 = 240;

/// The water shading vertex (`s_vertex_type_water_shading` under
/// `PC_WATER_TESSELLATION`, `water_fx:188-208`), every attribute float, at
/// its semantic's fixed location.
pub fn water_layout() -> VertexLayout {
    use VertexFormat::{Float32x2, Float32x3, Float32x4};
    let mut attributes = Vec::new();
    for (i, semantic) in ["POSITION0", "POSITION1", "POSITION2", "POSITION3", "POSITION4", "POSITION5", "POSITION6", "POSITION7", "TEXCOORD0"]
        .into_iter()
        .enumerate()
    {
        attributes.push(attribute(semantic, Float32x4, 16 * i as u32));
    }
    attributes.push(attribute("TEXCOORD1", Float32x3, 144));
    for (i, semantic) in ["NORMAL0", "NORMAL1", "NORMAL2", "NORMAL3"].into_iter().enumerate() {
        attributes.push(attribute(semantic, Float32x4, 156 + 16 * i as u32));
    }
    attributes.push(attribute("NORMAL4", Float32x2, 220));
    attributes.push(attribute("TEXCOORD2", Float32x3, 228));
    VertexLayout { stride: WATER_VERTEX_BYTES, attributes }
}

/// Corner `k`'s barycentric weights: `get_vertex` gives corner 1 `bc.z`,
/// corner 2 `bc.y`, corner 3 `bc.x`.
pub const CORNER_BC: [[f32; 3]; 3] = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];

/// Bytes of one triangle of the per-instance stream: its 39 + 18 floats
/// (`render_water_part`'s streams 0 and 2, 156 + 72 bytes).
pub const WATER_TRIANGLE_BYTES: u32 = 228;

/// The per-instance stream: [`water_layout`]'s triangle attributes
/// (`POSITION0..7`, `TEXCOORD0..1`, `NORMAL0..4`) at their offsets, one
/// element a triangle.
pub fn water_instance_layout() -> VertexLayout {
    let mut layout = water_layout();
    layout.attributes.retain(|a| a.offset < WATER_TRIANGLE_BYTES);
    layout.stride = WATER_TRIANGLE_BYTES;
    layout
}

/// The patch's own stream (`render_water_part`'s stream 1): `bc` at
/// `TEXCOORD2`, per vertex.
pub fn water_patch_layout() -> VertexLayout {
    VertexLayout { stride: 12, attributes: vec![attribute("TEXCOORD2", VertexFormat::Float32x3, 0)] }
}

/// The layout id water's passes name: the patch with the triangles beside
/// it, per instance ([`layout_id_with`]).
pub fn water_instanced_layout_id() -> VertexLayoutId {
    let stream = StreamDesc { layout: water_instance_layout(), step: Some(StreamStep::Instance), ..StreamDesc::default() };
    layout_id_with(&water_patch_layout(), [&stream])
}

/// A water part's per-instance stream: per triangle, its three corners
/// packed (stream 0: position, texcoord, tangent, binormal, lightmap uv;
/// then stream 2: `local info`, `base texcoord`). `part` is the part's
/// index in `mesh` (and in `water.starts`).
pub fn pack_water_part_instances(mesh: &LevelMesh, part: usize, water: &MeshWater) -> Result<Vec<u8>, String> {
    let record = mesh.parts.get(part).ok_or_else(|| format!("part {part} is not in the mesh"))?;
    let start = *water.starts.get(part).ok_or_else(|| format!("part {part} has no water indices start"))? as usize;
    let corners = record.index_count as usize;
    let mut bytes = Vec::with_capacity(corners / 3 * WATER_TRIANGLE_BYTES as usize);
    for triangle in 0..corners / 3 {
        let mut stream0: Vec<f32> = Vec::with_capacity(39);
        let mut stream2: Vec<f32> = Vec::with_capacity(18);
        for k in 0..3 {
            let corner = triangle * 3 + k;
            let index = *mesh.indices.get(record.index_start as usize + corner).ok_or("a corner past the mesh's indices")?;
            let v = mesh.vertices.get(index as usize).ok_or("a corner naming no mesh vertex")?;
            let w = *water.indices.get(start + corner).ok_or("a corner past the raw water indices")?;
            let water_vertex = water.vertices.get(w as usize).ok_or("a corner naming no water vertex")?;
            stream0.extend_from_slice(&[
                v.position.x,
                v.position.y,
                v.position.z,
                v.texcoord.x,
                v.texcoord.y,
                v.tangent.i,
                v.tangent.j,
                v.tangent.k,
                v.binormal.i,
                v.binormal.j,
                v.binormal.k,
                v.lightmap_texcoord.x,
                v.lightmap_texcoord.y,
            ]);
            stream2.extend_from_slice(&water_vertex.local_info);
            stream2.extend_from_slice(&water_vertex.base_texcoord);
        }
        push_f32s(&mut bytes, &stream0);
        push_f32s(&mut bytes, &stream2);
    }
    Ok(bytes)
}

/// A per-instance element's three corner positions (floats 0, 13, 26).
pub fn triangle_corners(record: &[u8]) -> [[f32; 3]; 3] {
    let f = |k: usize| f32::from_le_bytes(record[4 * k..4 * k + 4].try_into().expect("four bytes"));
    std::array::from_fn(|c| [f(13 * c), f(13 * c + 1), f(13 * c + 2)])
}

/// A water part's vertices, expanded on the CPU: per triangle, three
/// vertices each carrying the triangle's packed corners
/// ([`pack_water_part_instances`]) and its own `bc`.
pub fn pack_water_part(mesh: &LevelMesh, part: usize, water: &MeshWater) -> Result<Vec<u8>, String> {
    let triangles = pack_water_part_instances(mesh, part, water)?;
    let mut bytes = Vec::with_capacity(triangles.len() / WATER_TRIANGLE_BYTES as usize * 3 * WATER_VERTEX_BYTES as usize);
    for record in triangles.as_chunks::<{ WATER_TRIANGLE_BYTES as usize }>().0 {
        for bc in CORNER_BC {
            bytes.extend_from_slice(record);
            push_f32s(&mut bytes, &bc);
        }
    }
    Ok(bytes)
}

/// The engine's patch (`initialize`, 1-h3 B.1.4): rows `i = 0..15`,
/// `v = 0..i`, `bc = (1 − i/15, i/15 − v/15, v/15)`; for level `L`, `hi` the
/// first vertex of row `L`, `lo = hi + L + 1`: `(hi, lo+1, lo)`, then
/// `(hi+t, hi+t+1, lo+t+1)` and `(hi+t+1, lo+t+2, lo+t+1)` for `t < L`.
pub fn water_patch() -> (Vec<[f32; 3]>, Vec<u16>) {
    let mut vertices = Vec::with_capacity(136);
    for i in 0..=15u16 {
        for v in 0..=i {
            let (x, y) = (f32::from(i) / 15.0, f32::from(v) / 15.0);
            vertices.push([1.0 - x, x - y, y]);
        }
    }
    let mut indices = Vec::with_capacity(675);
    for level in 0..15u16 {
        let hi = level * (level + 1) / 2;
        let lo = hi + level + 1;
        indices.extend_from_slice(&[hi, lo + 1, lo]);
        for t in 0..level {
            indices.extend_from_slice(&[hi + t, hi + t + 1, lo + t + 1, hi + t + 1, lo + t + 2, lo + t + 1]);
        }
    }
    (vertices, indices)
}

/// A packed vertex's interpolated position, as `get_vertex` computes it.
pub fn interpolated_position(vertex: &[u8]) -> [f32; 3] {
    let f = |k: usize| f32::from_le_bytes(vertex[4 * k..4 * k + 4].try_into().expect("four bytes"));
    let bc = [f(57), f(58), f(59)];
    let corner = |c: usize| [f(13 * c), f(13 * c + 1), f(13 * c + 2)];
    let (a, b, c) = (corner(0), corner(1), corner(2));
    std::array::from_fn(|k| a[k] * bc[2] + b[k] * bc[1] + c[k] * bc[0])
}

/// The engine patch's rows, vertices and indices
/// (`g_water_tessellation_level`, `_vertex_count`, `_index_count`).
#[cfg(test)]
pub const PATCH_LEVEL: u16 = 15;
#[cfg(test)]
pub const PATCH_VERTICES: usize = 136;
#[cfg(test)]
pub const PATCH_INDICES: usize = 675;

/// A water part as the engine's patches (`render_water_part`'s
/// `DrawIndexedInstanced(675, index_count / 3)`): per triangle the 136
/// [`water_patch`] vertices, each the triangle's packed corners (as
/// [`pack_water_part`] packs them) and its own `bc`, and the patch's 675
/// indices moved to the triangle's first vertex.
pub fn pack_water_part_patch(mesh: &LevelMesh, part: usize, water: &MeshWater) -> Result<(Vec<u8>, Vec<u32>), String> {
    let base = pack_water_part(mesh, part, water)?;
    let (patch, patch_indices) = water_patch();
    let stride = WATER_VERTEX_BYTES as usize;
    // The 57 corner floats; the last three of a vertex are its `bc`.
    let corners = stride - 12;
    let triangles = base.len() / stride / 3;
    let mut bytes = Vec::with_capacity(triangles * patch.len() * stride);
    let mut indices = Vec::with_capacity(triangles * patch_indices.len());
    for triangle in 0..triangles {
        let at = triangle * 3 * stride;
        let packed = &base[at..at + corners];
        let first = u32::try_from(triangle * patch.len()).map_err(|_| "too many water triangles for 32-bit indices")?;
        for bc in &patch {
            bytes.extend_from_slice(packed);
            push_f32s(&mut bytes, bc);
        }
        indices.extend(patch_indices.iter().map(|&i| first + u32::from(i)));
    }
    Ok((bytes, indices))
}

/// How far the wave displacement may move a vertex of `water`'s mesh: the
/// shader scales its texture-space displacement (at most half a
/// `displacement_range`, times the wave heights and choppiness, over the
/// wave scale) by `local_info.x` (`water_shading_fx:351-447`). The ranges
/// live in the render method, so this takes twice the largest
/// `local_info.x`, a culling bound only (the engine culls water by its
/// cluster).
pub fn displacement_reach(water: &MeshWater) -> f32 {
    2.0 * water.vertices.iter().map(|v| v.local_info[0].abs()).fold(0.0, f32::max)
}

/// The patch every triangle of a water part is drawn as, shared by every
/// part's mesh (one upload of its arrays per part's mesh, 1.6 KB + 2.7 KB):
/// the engine's (`c_water_renderer::initialize`) where the part displaces,
/// else the base triangle.
#[derive(Debug, Clone)]
pub struct WaterPatchMesh {
    /// `bc` per vertex ([`water_patch_layout`]).
    pub vertices: Arc<[u8]>,
    pub indices: Arc<[u32]>,
}

impl WaterPatchMesh {
    /// A patch of these `bc` and indices.
    pub fn of(patch: &[[f32; 3]], indices: &[u16]) -> Self {
        let mut vertices = Vec::with_capacity(patch.len() * 12);
        for bc in patch {
            push_f32s(&mut vertices, bc);
        }
        Self { vertices: Arc::from(vertices), indices: indices.iter().map(|&i| u32::from(i)).collect() }
    }

    /// The engine's patch: [`water_patch`], 136 vertices and 675 indices.
    pub fn engine() -> Self {
        let (patch, indices) = water_patch();
        Self::of(&patch, &indices)
    }

    /// The base triangle: its corners' `bc` ([`CORNER_BC`]), one triangle
    /// wound as the part's.
    pub fn flat() -> Self {
        Self::of(&CORNER_BC, &[0, 1, 2])
    }

    /// The bytes its arrays hold.
    pub fn bytes(&self) -> u64 {
        self.vertices.len() as u64 + self.indices.len() as u64 * 4
    }

    /// A part's mesh: this patch, `triangles` ([`pack_water_part_instances`])
    /// as its per-instance stream, one part of `material`; its bounds the
    /// triangles' corners padded by `pad` (the displacement's reach).
    pub fn mesh(&self, triangles: Vec<u8>, material: MaterialId, pad: f32) -> MeshDesc {
        let bounds = Aabb::from_points(triangles.as_chunks::<{ WATER_TRIANGLE_BYTES as usize }>().0.iter().flat_map(|record| {
            triangle_corners(record).into_iter().flat_map(move |p| [p.map(|x| x - pad), p.map(|x| x + pad)])
        }));
        MeshDesc {
            layout: water_patch_layout(),
            vertices: Arc::clone(&self.vertices),
            indices: Arc::clone(&self.indices),
            parts: vec![MeshPart { index_start: 0, index_count: self.indices.len() as u32, material, kind: PartKind::Opaque, sort: None }],
            streams: vec![StreamDesc::per_instance(water_instance_layout(), Arc::from(triangles))],
            bounds,
        }
    }
}

/// The state water draws in (1-h3 B.4 "State for pass 7"), above water.
pub fn water_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::BACK, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// The entry the underwater fog quad answers.
pub const UNDERWATER_FOG_ENTRY: EntryName = EntryName("halo3_underwater_fog");

/// `render_underwater_fog`'s state: z off, cull off, every channel.
pub fn underwater_fog_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The scene copy and water stages: the lit colour copied to
/// [`LayerTargets::scene_copy`] (`render_water`'s head, 1-h3 B.2 row 4),
/// then the water parts into the lit targets.
#[cfg(test)]
pub fn water_stages(targets: &LayerTargets) -> Vec<LayerStage> {
    water_stages_with(targets, false)
}

/// [`water_stages`], with the underwater fog between the copy and the
/// water when `fog` (`render_water`: copy, `render_underwater_fog`,
/// `render_tessellation`, which draws nothing, then `render_shading`).
pub fn water_stages_with(targets: &LayerTargets, fog: bool) -> Vec<LayerStage> {
    let lit = targets.lit.first().copied().unwrap_or(targets.depth);
    let mut stages = vec![LayerStage {
        slot: FrameSlot::Water,
        stage: StageDesc {
            name: "halo3 water scene copy",
            kind: StageKind::Copy { from: lit.index(), to: targets.scene_copy.index() },
            targets: Default::default(),
            clear: None,
            select: Select { tags: DrawableTags(0), pass: PassFilter::All },
            entry: WATER_ENTRY,
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
            blend_constant: None,
            scissor: None,
        },
    }];
    if fog {
        stages.push(LayerStage {
            slot: FrameSlot::Water,
            stage: StageDesc {
                name: "halo3 underwater fog",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit),
                select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
                entry: UNDERWATER_FOG_ENTRY,
                order: DrawOrder::StateSorted,
                // The fog `Load`s the depth (sampler 1, point).
                depth_read_only: true,
                ..StageDesc::default()
            },
        });
    }
    stages.push(LayerStage {
        slot: FrameSlot::Water,
        stage: StageDesc {
            name: "halo3 water",
            kind: StageKind::Draw,
            targets: targets.set(&targets.lit),
            clear: None,
            select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
            entry: WATER_ENTRY,
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            // Water `Load`s the depth it is tested against (the read-only
            // alias, 1-h3 B.2 row 4).
            depth_read_only: true,
            view: None,
            blend_constant: None,
            scissor: None,
        },
    });
    stages
}

/// Clamped, bilinear: `submit_extern_texture` (MCC `0x180288510`).
fn bilinear_clamp() -> SamplerState {
    SamplerState { filter: Filter::Bilinear, ..SamplerState::point_clamp() }
}

/// The frame targets water's externs name (1-h3 B.2.1): `scene_ldr_texture`
/// the scene copy (clamp, bilinear: `submit_extern_texture`, MCC
/// `0x180288510`), `depth_buffer` the depth (`Load`, point).
pub fn water_frame_textures(targets: &LayerTargets) -> Vec<(String, MaterialTexture)> {
    vec![
        ("scene_ldr_texture".to_owned(), MaterialTexture::frame(targets.scene_copy, bilinear_clamp())),
        ("depth_buffer".to_owned(), MaterialTexture::frame(targets.depth, SamplerState::point_clamp())),
    ]
}

/// The underwater fog's textures by name (`render_underwater_fog`): sampler
/// 0 `tex_ldr_buffer` the scene copy (`_surface_post_LDR`, clamp,
/// bilinear), sampler 1 `tex_depth_buffer` the depth (point). The
/// translator names globals `GlobalTexture_<name>`; the match is on the
/// bare name.
pub fn underwater_fog_textures(names: &[String], targets: &LayerTargets) -> Vec<MaterialTexture> {
    names
        .iter()
        .map(|name| match name.strip_prefix("GlobalTexture_").or_else(|| name.strip_prefix("LocalTexture_")).unwrap_or(name.as_str()) {
            "tex_ldr_buffer" => MaterialTexture::frame(targets.scene_copy, bilinear_clamp()),
            "tex_depth_buffer" => MaterialTexture::frame(targets.depth, SamplerState::point_clamp()),
            other => missing_texture(other),
        })
        .collect()
}

// ---------------------------------------------------------------- switches, volumes and the per-view state

/// The water renderer's debug switches as `update_water_part_list` latches
/// them (Ares `render_water.cpp:563-564`): `render_water_tessellation_enabled`
/// and `render_water_interaction_enabled`, both on, each ANDed with a
/// throttle that is on at the PC's water LOD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaterSwitches {
    pub tessellation: bool,
    pub interaction: bool,
}

impl Default for WaterSwitches {
    fn default() -> Self {
        Self { tessellation: true, interaction: true }
    }
}

impl WaterSwitches {
    /// The switches `game`'s MCC build runs with: Halo 3 and ODST as the
    /// default; Reach never tessellates (its part function issues no
    /// tessellated draw and its shading entries are the flat bodies,
    /// 3-reach §4.5), so its water draws as base triangles.
    #[cfg(test)]
    pub fn for_game(game: blam_tags::game::GameId) -> Self {
        Self { tessellation: game != blam_tags::game::GameId::HaloReach, ..Self::default() }
    }
}

/// `k_default_underwater_murkiness`, `k_default_underwater_fog_color`.
pub const DEFAULT_UNDERWATER_MURKINESS: f32 = 0.8;
pub const DEFAULT_UNDERWATER_FOG_COLOR: [f32; 3] = [0.1, 0.2, 0.12];
/// `k_ripple_buffer_radius`, world units.
pub const RIPPLE_BUFFER_RADIUS: f32 = 10.0;
/// `g_player_window_constants`: one player, the whole viewport.
pub const PLAYER_WINDOW: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// `k_real_epsilon`.
const REAL_EPSILON: f32 = 0.0001;

/// One `structure_design` water instance: its group's name and its planes
/// (`physics/water instances block[]`), and its debug triangles' corners.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaterVolume {
    pub bsp: BspIndex,
    /// `water groups block[group]/name`.
    pub group: Option<String>,
    /// `water planes block[]/plane`: `(i, j, k, d)`, outward.
    pub planes: Vec<[f32; 4]>,
    pub debug_points: Vec<[f32; 3]>,
    /// `water_velocity_from_instance` (Ares `water_physics.cpp:1223`):
    /// `direction · (angle · 2/π · 3 + 0.5)`
    /// (`water_physics_velocity_maximum`, `_minimum`).
    pub velocity: [f32; 3],
    /// Reach: the instance's own `fog color` and `fog murkiness`, which
    /// `scenario_position_underwater` (the 360's 0x82D195D8) returns for a
    /// point in it (REACH-FX-AUDIT); Halo 3 takes the skya's by group name.
    pub fog: Option<([f32; 3], f32)>,
}

/// `water_physics_velocity_minimum`, `water_physics_velocity_maximum`.
const WATER_VELOCITY_MINIMUM: f32 = 0.5;
const WATER_VELOCITY_MAXIMUM: f32 = 3.0;
/// `k_maximum_surface_distance`.
const MAXIMUM_SURFACE_DISTANCE: f32 = 2.0;

/// `water_velocity_from_instance` for an instance's `angle` and `direction`.
pub fn water_velocity(angle: f32, direction: [f32; 3]) -> [f32; 3] {
    let magnitude = angle * (2.0 / std::f32::consts::PI) * WATER_VELOCITY_MAXIMUM + WATER_VELOCITY_MINIMUM;
    direction.map(|d| magnitude * d)
}

/// What `water_physics_test_vector` found ([`WaterVolumes::test_vector`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterVectorHit {
    /// The [`WaterVolumes::instances`] index.
    pub volume: usize,
    /// How far along the vector the surface is.
    pub t: f32,
    /// The plane crossed (its outward normal).
    pub normal: [f32; 3],
    pub point: [f32; 3],
}

/// What `water_physics_test_sphere` found: how far up the surface is, and
/// the instance's flow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterSphereHit {
    /// The [`WaterVolumes::instances`] index.
    pub volume: usize,
    /// `surface_distance`: from the sphere's centre straight up to the
    /// surface, less the radius.
    pub surface_distance: f32,
    pub water_velocity: [f32; 3],
}

/// One skya `underwater settings` element.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UnderwaterSetting {
    pub name: String,
    pub murkiness: f32,
    pub fog_color: [f32; 3],
}

/// What `update_water_part_list` found for a camera under water.
#[derive(Debug, Clone, PartialEq)]
pub struct Underwater {
    /// The [`WaterVolumes::instances`] index.
    pub volume: usize,
    pub group: Option<String>,
    pub murkiness: f32,
    pub fog_color: [f32; 3],
}

/// The active BSPs' water volumes and the scenario skya's underwater
/// settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaterVolumes {
    /// Every active BSP's instances, BSP by BSP.
    pub instances: Vec<WaterVolume>,
    pub settings: Vec<UnderwaterSetting>,
    pub warnings: Vec<String>,
    /// Reach: what `c_water_renderer::setup_for_frame` (the 360's 0x8277E4B8)
    /// multiplies the frame's murkiness by, under water or not (1.442695,
    /// log2 e); none for Halo 3 (REACH-FX-AUDIT).
    pub murkiness_scale: Option<f32>,
}

impl WaterVolumes {
    /// The instance `p` is in: `water_physics_test_sphere(true, p, 0)`
    /// (Ares `physics/water_physics.cpp:973-1074`). A point is in an
    /// instance when no plane has it in front (`distance > radius`) and the
    /// instance has an upward plane (`n.k > 0.001`); a point's `t` is 1, so
    /// the first instance found wins. The engine finds candidates through
    /// the water MOPP; this tests every instance, BSP by BSP, in block
    /// order, which differs only where instances overlap.
    pub fn test_point(&self, p: [f32; 3]) -> Option<usize> {
        self.instances.iter().position(|volume| {
            // `hit_this_instance`: set by an upward plane, cleared (and the
            // walk ended) by a plane with the point in front.
            let mut hit = false;
            for plane in &volume.planes {
                let distance = plane[0] * p[0] + plane[1] * p[1] + plane[2] * p[2] - plane[3];
                if distance > 0.0 {
                    hit = false;
                    break;
                }
                if plane[2] > 0.001 {
                    hit = true;
                }
            }
            hit
        })
    }

    /// `water_physics_test_sphere(true, origin, radius)` (Ares
    /// `physics/water_physics.cpp:973-1114`, halo3.dll 0x18016B038) with a
    /// radius, the test `event_generate_part`'s ripples make: an instance
    /// holds the sphere when no plane has its centre further in front than
    /// `radius` and one faces up; each upward plane's `t` (`0.5 · (1 +
    /// up-distance / radius)`, clamped, 1 under a radius of 0.001) and the
    /// nearest surface straight up within 2 units (`k_maximum_surface_distance`;
    /// none found: 0) decide, and the instance with the deepest `t` wins
    /// (the first on a tie). Candidates are every instance, BSP by BSP, in
    /// block order, where the engine walks the water MOPP's.
    pub fn test_sphere(&self, origin: [f32; 3], radius: f32) -> Option<WaterSphereHit> {
        let mut best: Option<(f32, WaterSphereHit)> = None;
        for (index, volume) in self.instances.iter().enumerate() {
            let mut hit = false;
            let mut best_t = 1.0f32;
            let mut found_plane = false;
            let mut surface = MAXIMUM_SURFACE_DISTANCE;
            let mut found_surface = false;
            for plane in &volume.planes {
                let distance = plane[0] * origin[0] + plane[1] * origin[1] + plane[2] * origin[2] - plane[3];
                if distance > radius {
                    hit = false;
                    break;
                }
                if plane[2] > 0.001 {
                    // `vector_intersect_plane3d(origin, up, plane)`.
                    let surface_t = -distance / plane[2];
                    let t = if radius <= 0.001 { 1.0 } else { (0.5 * (1.0 + surface_t / radius)).clamp(0.0, 1.0) };
                    if t <= best_t {
                        best_t = t;
                        found_plane = true;
                    }
                    hit = true;
                    if surface_t >= 0.0 && surface_t < surface {
                        surface = surface_t;
                        found_surface = true;
                    }
                }
            }
            if !found_surface {
                surface = 0.0;
            }
            if hit && found_plane && best.as_ref().is_none_or(|(t, _)| best_t > *t) {
                best = Some((best_t, WaterSphereHit { volume: index, surface_distance: surface - radius, water_velocity: volume.velocity }));
            }
        }
        best.map(|(_, hit)| hit)
    }

    /// `water_physics_test_vector` (Ares `physics/water_physics.cpp:407`,
    /// halo3.dll `sub_18016B608`): the first water surface the segment from
    /// `position` along `vector` (whole) crosses into an instance. Per
    /// instance, each plane the start is in front of (`distance > −0.001`)
    /// moves the entry to its crossing (`t`) when later, and one met only
    /// backwards (`t ≤ 0`) leaves the instance; each plane it is behind
    /// keeps the earliest crossing out. A start behind every plane is
    /// inside the water: the test stops with no hit. An entry within the
    /// segment (`t ≤ 1`), before the best so far, and before the first way
    /// out wins. Candidates are every instance, BSP by BSP, in block order,
    /// where the engine walks the water MOPP's hits along the ray.
    pub fn test_vector(&self, position: [f32; 3], vector: [f32; 3]) -> Option<WaterVectorHit> {
        let mut best: Option<WaterVectorHit> = None;
        for (index, volume) in self.instances.iter().enumerate() {
            let mut behind = 0;
            let mut hit_instance = false;
            let mut entry = 0.0f32;
            let mut leave = 1.0f32;
            let mut normal = [0.0; 3];
            for plane in &volume.planes {
                let n = [plane[0], plane[1], plane[2]];
                let distance = n[0] * position[0] + n[1] * position[1] + n[2] * position[2] - plane[3];
                let along = n[0] * vector[0] + n[1] * vector[1] + n[2] * vector[2];
                // `vector_intersect_plane3d`: 0 for a ray along the plane.
                let t = if along != 0.0 { -distance / along } else { 0.0 };
                if distance > -0.001 {
                    if t > entry {
                        entry = t;
                        normal = n;
                        hit_instance = true;
                    } else if t <= 0.0 {
                        hit_instance = false;
                        break;
                    }
                } else {
                    if t > 0.0 && t < leave {
                        leave = t;
                    }
                    behind += 1;
                }
            }
            if behind == volume.planes.len() {
                return None;
            }
            if hit_instance && entry <= 1.0 && best.is_none_or(|b| entry < b.t) && leave >= entry {
                let point = std::array::from_fn(|k| position[k] + vector[k] * entry);
                best = Some(WaterVectorHit { volume: index, t: entry, normal, point });
            }
        }
        best
    }

    /// `scenario_position_underwater(p)` and the settings
    /// `update_water_part_list` takes for it (Ares `render_water.cpp:615-639`):
    /// the skya element whose `Name` is the instance's group name, else the
    /// defaults.
    pub fn underwater(&self, p: [f32; 3]) -> Option<Underwater> {
        let volume = self.test_point(p)?;
        let group = self.instances[volume].group.clone();
        let setting = group.as_deref().and_then(|name| self.settings.iter().find(|s| s.name == name));
        let (fog_color, murkiness) = match self.instances[volume].fog {
            Some(fog) => fog,
            None => (setting.map_or(DEFAULT_UNDERWATER_FOG_COLOR, |s| s.fog_color), setting.map_or(DEFAULT_UNDERWATER_MURKINESS, |s| s.murkiness)),
        };
        Some(Underwater { volume, group, murkiness: murkiness * self.murkiness_scale.unwrap_or(1.0), fog_color })
    }
}

fn read_design(root: &TagStruct<'_>, bsp: BspIndex, out: &mut Vec<WaterVolume>) {
    let groups: Vec<Option<String>> = root
        .field_path("physics/water groups block")
        .and_then(|f| f.as_block())
        .map(|b| b.iter().map(|g| g.read_string_id("name")).collect())
        .unwrap_or_default();
    let Some(instances) = root.field_path("physics/water instances block").and_then(|f| f.as_block()) else { return };
    for instance in instances.iter() {
        let group = usize::try_from(instance.read_block_index("group")).ok().and_then(|g| groups.get(g).cloned().flatten());
        let planes = instance
            .field("water planes block")
            .and_then(|f| f.as_block())
            .map(|b| {
                b.iter()
                    .map(|e| {
                        let p = e.read_plane3d("plane");
                        [p.i, p.j, p.k, p.d]
                    })
                    .collect()
            })
            .unwrap_or_default();
        let debug_points = instance
            .field("water debug triangles block")
            .and_then(|f| f.as_block())
            .map(|b| b.iter().flat_map(|t| ["point0", "point1", "point2"].map(|n| point(&t, n))).collect())
            .unwrap_or_default();
        let direction = instance.read_vec3("direction");
        let velocity = water_velocity(instance.read_real("angle").unwrap_or(0.0), [direction.i, direction.j, direction.k]);
        out.push(WaterVolume { bsp, group, planes, debug_points, velocity, fog: None });
    }
}

fn read_underwater_settings(root: &TagStruct<'_>) -> Vec<UnderwaterSetting> {
    root.field("underwater settings")
        .and_then(|f| f.as_block())
        .map(|b| {
            b.iter()
                .filter_map(|e| {
                    let name = e.read_string_id("Name")?;
                    let c = e.read_rgb("Fog Color");
                    Some(UnderwaterSetting {
                        name,
                        murkiness: e.read_real("Murkiness").unwrap_or(DEFAULT_UNDERWATER_MURKINESS),
                        fog_color: [c.red, c.green, c.blue],
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The water volumes of `scenario`'s BSPs (`bsps`, or every one): each
/// `structure bsps[]/structure design`'s `physics` water groups and
/// instances, and the `atmospheric` skya's `underwater settings`.
pub fn water_volumes_read(p: &mut dyn TagProvider, scenario: &str, bsps: Option<&[BspIndex]>) -> WaterVolumes {
    let mut out = WaterVolumes::default();
    let tag = match p.read_tag("scenario", scenario) {
        Ok(tag) => tag,
        Err(error) => {
            out.warnings.push(format!("water volumes: {scenario} did not read: {error:?}"));
            return out;
        }
    };
    let root = tag.root();
    let designs: Vec<(BspIndex, String)> = root
        .field("structure bsps")
        .and_then(|f| f.as_block())
        .map(|b| {
            b.iter()
                .enumerate()
                .filter_map(|(i, e)| {
                    let index = BspIndex::try_from(i).ok()?;
                    if bsps.is_some_and(|active| !active.contains(&index)) {
                        return None;
                    }
                    Some((index, e.read_tag_ref_path("structure design")?))
                })
                .collect()
        })
        .unwrap_or_default();
    let atmosphere = root.read_tag_ref_path("atmospheric");
    for (bsp, path) in designs {
        match p.read_tag("structure_design", &path) {
            Ok(design) => read_design(&design.root(), bsp, &mut out.instances),
            Err(error) => out.warnings.push(format!("water volumes: {path} did not read: {error:?}")),
        }
    }
    if let Some(path) = atmosphere {
        match p.read_tag("sky_atm_parameters", &path) {
            Ok(skya) => out.settings = read_underwater_settings(&skya.root()),
            Err(error) => out.warnings.push(format!("water volumes: {path} did not read: {error:?}")),
        }
    }
    out
}

/// [`water_volumes_read`] for `level`'s active BSPs.
pub fn water_volumes_load(p: &mut dyn TagProvider, level: &Level) -> WaterVolumes {
    let active: Vec<BspIndex> = level.bsps.iter().map(|b| b.index).collect();
    water_volumes_read(p, &level.scenario.path, Some(active.as_slice()))
}

/// `g_interaction_buffer_center` (Ares `render_water.cpp:584-612`): the
/// ripple window pushed ahead of the camera, `−forward.xy / sin θ` scaled
/// to at most 0.95, with θ the angle between the forward axis and the
/// frustum's corner ray (the engine unprojects `(1, 1, −0.5)`; the corner
/// ray's direction is the projection's `(1/p00, 1/p11, 1)` in eye space).
pub fn ripple_buffer_center(view: &View) -> [f32; 2] {
    let (tx, ty) = (1.0 / view.projection[0][0], 1.0 / view.projection[1][1]);
    let cos = 1.0 / (1.0 + tx * tx + ty * ty).sqrt();
    let sin = (1.0 - cos * cos).sqrt();
    let f = view.forward;
    let mut center = [-f[0] / sin, -f[1] / sin];
    let mut distance = (center[0] * center[0] + center[1] * center[1]).sqrt();
    if distance.abs() >= REAL_EPSILON {
        center = [center[0] / distance, center[1] / distance];
    } else {
        distance = 0.0;
    }
    let distance = (distance * 0.95).min(0.95);
    [center[0] * distance, center[1] * distance]
}

/// `game_tick_rate()` of MCC's Halo 3, ODST and Reach: game options take
/// `(int)(get_vblank_rate() + 0.5) / 1`, and `get_vblank_rate` returns
/// 60.0 (halo3_sapien `0x1404251F0` / `0x1403BEDB0` / `0x1407DE430`; ODST
/// sapien `0x14040BE40` / `0x140867630`; Reach Sapien `0x1404BFAA0` /
/// `0x14040BA70` / `0x140B042E0`); `game_time_initialize` makes
/// `tick_length = 1 / rate`.
pub const GAME_TICK_RATE: f32 = 60.0;

/// Game ticks ([`GAME_TICK_RATE`] a second) at scene time `seconds`: what
/// `game_time_get()` counts, which `is_active_ripple_exist` measures its
/// 300 ticks in (halo3.dll `0x1802818CC`: `ticks − last add < 300`;
/// Reach Sapien `0x140B559D0`: `≤ 300`), so the window is 5 s. It was
/// counted at 30 a second, which held the water interacting 10 s.
pub(super) fn game_ticks(seconds: f32) -> i64 {
    (seconds * GAME_TICK_RATE).floor() as i64
}

/// What water's materials share: the switches, the volumes, the level view
/// (whose last camera decides the cull and the fog), the ripples and the
/// slope target they would be drawn into.
#[derive(Clone, Default)]
pub struct WaterSetup {
    pub switches: WaterSwitches,
    pub volumes: WaterVolumes,
    /// The level state whose `frame_view` is the level view's camera (B-6
    /// sets it every frame). `None`: the camera is never under water.
    pub state: Option<Arc<Halo3LevelState>>,
    pub ripples: Option<Arc<Mutex<RippleState>>>,
    /// `_surface_aux_water_interaction_slope`, once the frame has it
    /// ([`ripple_target_descs`]).
    pub ripple_slope: Option<TargetRef>,
    /// `_surface_aux_water_interaction_height`, which `ripple_apply` draws
    /// and `ripple_slope` reads. With both surfaces, `ripples` and the
    /// shaders, the layer adds the ripple passes ([`ripple_passes`]).
    pub ripple_height: Option<TargetRef>,
    /// The ripple pattern ([`ripple_pattern`]): its source, path and array
    /// size.
    pub ripple_pattern: Option<(TagSource, String, f32)>,
    /// Draw each part expanded on the CPU (every patch vertex carrying its
    /// triangle, [`water_layout`]) instead of instanced: the reference the
    /// instanced draw is checked against. Off in every frame.
    pub expanded: bool,
}

/// [`WaterSetup`] and the last underwater test, shared by a layer's
/// materials.
pub struct WaterFrame {
    pub setup: WaterSetup,
    seen: Mutex<Option<([f32; 3], Option<Underwater>)>>,
}

impl WaterFrame {
    pub fn new(setup: WaterSetup) -> Self {
        Self { setup, seen: Mutex::new(None) }
    }

    /// [`WaterVolumes::underwater`] at `eye`, remembered for the next ask.
    pub fn underwater_at(&self, eye: [f32; 3]) -> Option<Underwater> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, found)) = &*seen
            && *at == eye
        {
            return found.clone();
        }
        let found = self.setup.volumes.underwater(eye);
        *seen = Some((eye, found.clone()));
        found
    }

    /// `g_is_underwater` for the level view's camera.
    pub fn camera_underwater(&self) -> Option<Underwater> {
        let view = self.setup.state.as_ref()?.frame_view()?;
        self.underwater_at(view.position)
    }

    /// `render_water_interaction_on && is_active_ripple_exist()`, with the
    /// slope target to read.
    pub fn interacting(&self, seconds: f32) -> bool {
        self.setup.switches.interaction
            && self.setup.ripple_slope.is_some()
            && self.setup.ripples.as_ref().is_some_and(|r| r.lock().unwrap_or_else(PoisonError::into_inner).is_active(game_ticks(seconds)))
    }

    /// The per-view constants `render_shading` and `render_underwater_fog`
    /// set, by name, for a draw seen from `view` at scene time `seconds`.
    pub fn constants(&self, view: &View, seconds: f32) -> Vec<(&'static str, BlockValue)> {
        let underwater = self.underwater_at(view.position);
        let scale = self.setup.volumes.murkiness_scale.unwrap_or(1.0);
        let (murkiness, fog) = underwater.as_ref().map_or((DEFAULT_UNDERWATER_MURKINESS * scale, DEFAULT_UNDERWATER_FOG_COLOR), |u| (u.murkiness, u.fog_color));
        let p = view.position;
        let center = ripple_buffer_center(view);
        let mut out = vec![
            ("k_is_camera_underwater", BlockValue::Int(i32::from(underwater.is_some()))),
            ("k_is_water_interaction", BlockValue::Int(i32::from(self.interacting(seconds)))),
            ("k_water_player_view_constant", BlockValue::vec4(PLAYER_WINDOW)),
            ("k_ps_camera_position", BlockValue::vec4([p[0], p[1], p[2], 0.0])),
            ("k_ps_underwater_murkiness", BlockValue::vec4([murkiness, 0.0, 0.0, 0.0])),
            ("k_ps_underwater_fog_color", BlockValue::vec4([fog[0], fog[1], fog[2], 0.0])),
            ("k_ripple_buffer_radius", BlockValue::vec4([RIPPLE_BUFFER_RADIUS, 0.0, 0.0, 0.0])),
            ("k_ripple_buffer_center", BlockValue::vec4([center[0], center[1], 0.0, 0.0])),
        ];
        // The inverse of the matrix the shaders' clip position comes from
        // (`View_Projection`, y turned), so `position_ss` and the depth
        // unproject to the world.
        if let Some(inverse) = invert4(&halo3_view_projection(view)) {
            out.push(("k_water_view_xform_inverse", BlockValue::mat4(&inverse)));
        }
        out
    }
}

/// The bytes a block member spans (std140, as the interface lays it out).
fn member_span(member: &UniformMember) -> (usize, usize) {
    let (columns, components) = match member.ty {
        ValueType::Float | ValueType::Int | ValueType::UInt => (1, 1),
        ValueType::Vec2 | ValueType::IVec2 | ValueType::UVec2 => (1, 2),
        ValueType::Vec3 | ValueType::IVec3 | ValueType::UVec3 => (1, 3),
        ValueType::Vec4 | ValueType::IVec4 | ValueType::UVec4 => (1, 4),
        ValueType::Mat3 => (3, 3),
        ValueType::Mat4 => (4, 4),
        ValueType::Mat4x3 => (4, 3),
    };
    let element = (columns - 1) * 16 + components * 4;
    let start = member.offset as usize;
    (start, start + (member.count.max(1) as usize - 1) * member.stride as usize + element)
}

/// Write `values` over `bytes` (a block `interface` lays out): each named
/// member is replaced, every other byte kept.
pub fn overlay_block(bytes: &mut Vec<u8>, interface: &WgpuInterface, values: &[(&str, BlockValue)]) {
    let Some(block) = &interface.block else { return };
    let ours = write_block(interface, |name| values.iter().find(|(known, _)| *known == name).map(|(_, v)| v.clone()));
    if bytes.len() < ours.len() {
        bytes.resize(ours.len(), 0);
    }
    for member in &block.members {
        if !values.iter().any(|(known, _)| *known == member.name) {
            continue;
        }
        let (start, end) = member_span(member);
        let end = end.min(ours.len());
        if start < end {
            bytes[start..end].copy_from_slice(&ours[start..end]);
        }
    }
}

/// Whether `material`'s water pass can displace: its block has the
/// engine's switch (`k_is_water_tessellated`, `WaterPS`).
pub fn can_displace(material: &dyn MaterialPasses) -> bool {
    material
        .pass(WATER_ENTRY, VertexKind::World)
        .and_then(|pass| pass.interface)
        .is_some_and(|interface| interface.block.as_ref().is_some_and(|b| b.members.iter().any(|m| m.name == "k_is_water_tessellated")))
}

// ---------------------------------------------------------------- materials

/// A water part's material: B-8's [`LayerMaterial`] over the render
/// method's pass, with the water renderer's constants written over its
/// block, the cull flipped under water, and the BSP's lightprobe and the
/// ripple slope bound by name (module doc).
pub struct WaterMaterial {
    inner: Arc<dyn MaterialPasses>,
    tessellated: bool,
    /// The BSP's per-pixel lightmap's `lightprobe_texture_array`.
    lightprobe: Option<(TagSource, String)>,
    frame: Arc<WaterFrame>,
    /// The water pixel stage with its depth test's early return made
    /// uniform ([`uniform_depth_test`]): the method's stage id and the
    /// patched stage drawn in its place.
    uniform_ps: Option<(ShaderId, ShaderStage)>,
}

/// `water_shading` tests the depth itself first (`if (depth_water >
/// position.z) return scene colour`) and only then samples the wave slope,
/// colour, foam and environment textures with implicit derivatives. The
/// game's compiled pixel shader keeps every pixel of a 2×2 quad running
/// through those samples (the HLSL `if` has no `[branch]`, and a gradient
/// after divergent flow is what FXC refuses to leave in flow control), so
/// the result is a select. Translated as written, a lane that returns
/// leaves its quad neighbours' derivatives undefined (GLSL/Metal), and
/// along every shore, where the water passes under the bank inside one
/// quad, the visible lanes sample at a wrong mip: a 1 px seam of wrong
/// slope and reflection (zanzibar's beach). The patch computes both and
/// selects at the end; a pixel's value is unchanged. `None` when the
/// source does not have the shape it rewrites.
pub fn uniform_depth_test(glsl: &str) -> Option<String> {
    const TEST: &str = "if ((l_depth_water > l_INTERPOLATORS.position.z))\n{";
    const EARLY: &str = "return f80_convert_to_render_target(l_scene_ldr_texture_color, true, true);";
    const LAST: &str = "return f80_convert_to_render_target(vec4(l_output_color, 1.0), true, true);";
    if [TEST, EARLY, LAST].iter().any(|s| glsl.matches(s).count() != 1) {
        return None;
    }
    let at = |s: &str| glsl.find(s).unwrap_or(0);
    if !(at(TEST) < at(EARLY) && at(EARLY) < at(LAST)) {
        return None;
    }
    Some(
        glsl.replace(TEST, "bool l_water_behind = (l_depth_water > l_INTERPOLATORS.position.z);\nvec4 l_water_behind_colour = vec4(0.0);\n{")
            .replace(EARLY, "l_water_behind_colour = l_scene_ldr_texture_color;")
            .replace(LAST, "return f80_convert_to_render_target(l_water_behind ? l_water_behind_colour : vec4(l_output_color, 1.0), true, true);"),
    )
}

impl WaterMaterial {
    /// `inner` drawing BSP `bsp`'s water, as patches when `tessellated`.
    pub fn new(inner: Arc<dyn MaterialPasses>, bsp: BspIndex, tessellated: bool, frame: Arc<WaterFrame>) -> Self {
        let lightprobe = frame.setup.state.as_ref().and_then(|state| {
            let source = state.source.as_ref()?.tag_source();
            let (_, lightmap) = state.lightmaps.iter().find(|(b, _)| *b == bsp)?;
            Some((source, lightmap.lightprobe.clone()))
        });
        let uniform_ps = inner.pass(WATER_ENTRY, VertexKind::World).and_then(|pass| {
            let id = pass.fragment?;
            let stage = inner.stage(id)?;
            let StageSource::Glsl { source, fragment } = &stage.source else { return None };
            let patched = uniform_depth_test(source)?;
            Some((id, ShaderStage { source: StageSource::Glsl { source: patched.into(), fragment: *fragment }, ..stage }))
        });
        Self { inner, tessellated, lightprobe, frame, uniform_ps }
    }

    /// Every constant it writes for a draw seen from `view`.
    pub fn values(&self, view: &View, seconds: f32) -> Vec<(&'static str, BlockValue)> {
        // A test's overrides come first (the first value named wins).
        #[cfg(test)]
        let mut values = {
            let mut first = level_tests::OVERRIDES.lock().unwrap_or_else(PoisonError::into_inner).clone();
            first.extend(self.frame.constants(view, seconds));
            first
        };
        #[cfg(not(test))]
        let mut values = self.frame.constants(view, seconds);
        values.push(("k_is_water_tessellated", BlockValue::Int(i32::from(self.tessellated))));
        values.push(("k_is_lightmap_exist", BlockValue::Int(i32::from(self.lightprobe.is_some()))));
        values
    }
}

impl MaterialPasses for WaterMaterial {
    fn lod_biases(&self) -> Vec<(String, crate::app::model_preview::common::image::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let mut pass = self.inner.pass(entry, vertex)?;
        #[cfg(test)]
        let raw = level_tests::RAW_PIXEL_STAGE.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(test))]
        let raw = false;
        if let Some((original, patched)) = &self.uniform_ps
            && pass.fragment == Some(*original)
            && !raw
        {
            pass.fragment = Some(patched.id());
        }
        if entry == WATER_ENTRY && self.frame.camera_underwater().is_some() {
            // `render_shading`: `_cull_mode_ccw` under water.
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

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(entry)
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let mut bytes = self.inner.draw_block(entry, draw)?;
        if entry == WATER_ENTRY
            && let Some(interface) = draw.pass.interface.as_deref()
        {
            overlay_block(&mut bytes, interface, &self.values(draw.view, draw.scene.constants.view.time));
        }
        Some(bytes)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        match &self.uniform_ps {
            Some((_, patched)) if patched.id() == id => Some(patched.clone()),
            _ => self.inner.stage(id),
        }
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let mut textures = self.inner.draw_textures(entry, draw);
        if entry != WATER_ENTRY {
            return textures;
        }
        let Some(interface) = draw.pass.interface.as_deref() else { return textures };
        let interacting = self.frame.interacting(draw.scene.constants.view.time);
        for (i, binding) in interface.textures.iter().enumerate() {
            let name = binding.name.strip_prefix("GlobalTexture_").or_else(|| binding.name.strip_prefix("LocalTexture_")).unwrap_or(&binding.name);
            let replacement = match name {
                // `render_method_submit`'s lightmap externs, clamped and
                // bilinear as the structure's (B-6).
                "lightprobe_texture_array" => self.lightprobe.as_ref().map(|(source, path)| {
                    BitmapSource { source: source.clone(), path: path.clone(), image: 0, kind: binding.kind }.texture(bilinear_clamp())
                }),
                // `render_water_part`: the slope surface, bilinear, while
                // interacting.
                "tex_ripple_buffer_slope_height" | "vs_tex_ripple_buffer_slope_height" if interacting => {
                    self.frame.setup.ripple_slope.map(|target| MaterialTexture::frame(target, bilinear_clamp()))
                }
                _ => None,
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

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.inner.draw_uniforms(entry, draw)
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.inner.draw_storage(entry, draw)
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(entry)
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(entry)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// The underwater fog's material: `water_ripple`'s `shadow_apply` pass,
/// drawn only while the level view's camera is under water, its block the
/// water constants, then the explicit material's globals.
pub struct UnderwaterFogMaterial {
    inner: ExplicitMaterial,
    frame: Arc<WaterFrame>,
}

impl UnderwaterFogMaterial {
    /// `inner` (an underwater pass answering [`UNDERWATER_FOG_ENTRY`], its
    /// textures set) drawn while `frame`'s camera is under water.
    pub fn new(inner: ExplicitMaterial, frame: Arc<WaterFrame>) -> Self {
        Self { inner, frame }
    }
}

impl MaterialPasses for UnderwaterFogMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.frame.camera_underwater()?;
        self.inner.pass(entry, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry != UNDERWATER_FOG_ENTRY {
            return None;
        }
        let interface = draw.pass.interface.as_deref()?;
        let globals = self.frame.setup.state.as_ref().map(|state| state.view()).unwrap_or_default();
        let seconds = draw.scene.constants.view.time;
        let values = self.frame.constants(draw.view, seconds);
        Some(write_block(interface, |name| {
            values.iter().find(|(known, _)| *known == name).map(|(_, v)| v.clone()).or_else(|| self.inner.member(name, draw.view, seconds, &globals))
        }))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }
}

/// Add the underwater fog's quad to `scene`: one strip of four corners
/// from `SV_VertexID` (`draw_vertices(strip, 0, 4)`, two triangles here),
/// tagged water and sky so every frame's visible set holds it; its
/// material draws only with the camera under water. Returns the stages its
/// pass names.
pub fn underwater_fog(scene: &mut Scene, shaders: &mut Halo3Shaders, frame: &Arc<WaterFrame>, targets: &LayerTargets) -> Result<Vec<ShaderStage>, String> {
    let shader = Halo3Explicit::WaterRipple(WaterRippleEntry::Underwater);
    let mut fog = ExplicitMaterial::explicit(shaders, shader, screen_strip_layout().id(), underwater_fog_state(), UNDERWATER_FOG_ENTRY, SortLayer::NORMAL)?;
    fog.textures = underwater_fog_textures(&fog.texture_names(), targets);
    let stages = fog.stages.clone();
    push_underwater_fog(scene, fog, frame);
    Ok(stages)
}

/// The layout of a strip whose corners come from `SV_VertexID`: no
/// attributes (the underwater fog, the ripple slope and apply).
pub fn screen_strip_layout() -> VertexLayout {
    VertexLayout { stride: 16, attributes: Vec::new() }
}

/// One four-corner strip (`draw_vertices(strip, 0, 4)`) as two triangles
/// of `material`, its vertices only counted (`SV_VertexID` 0..3).
pub fn screen_strip(material: MaterialId) -> MeshDesc {
    MeshDesc {
        layout: screen_strip_layout(),
        vertices: Arc::from(vec![0u8; 64]),
        indices: Arc::from(vec![0u32, 1, 2, 2, 1, 3]),
        parts: vec![MeshPart { index_start: 0, index_count: 6, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb::from_points([[-1.0; 3], [1.0; 3]]),
    }
}

/// Push a drawable the frame always holds (tagged water and sky: every
/// visible set keeps it) of `desc` with `material`'s passes.
pub fn push_screen_drawable(scene: &mut Scene, passes: Arc<dyn MaterialPasses>, desc: impl FnOnce(MaterialId) -> MeshDesc) {
    let material = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes });
    let mesh = MeshId(scene.meshes.len() as u32);
    scene.meshes.push(MeshEntry { desc: desc(material) });
    let pick = PickId::new(pick_kind::WATER, scene.instances.len() as u32);
    scene.instances.push(Instance {
        mesh,
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: DrawableTags::WATER.union(DrawableTags::SKY),
        pick,
    });
}

/// Add an underwater fog quad drawing `fog` (its pass answering
/// [`UNDERWATER_FOG_ENTRY`] on [`screen_strip_layout`], its textures set) to
/// `scene`: one strip of four corners from `SV_VertexID`, tagged water and
/// sky; its material draws only with `frame`'s camera under water. Halo 3's
/// [`underwater_fog`] and Reach's (explicit 58 `shadow_apply`) share it.
pub fn push_underwater_fog(scene: &mut Scene, fog: ExplicitMaterial, frame: &Arc<WaterFrame>) {
    push_screen_drawable(scene, Arc::new(UnderwaterFogMaterial::new(fog, Arc::clone(frame))), screen_strip);
}

// ---------------------------------------------------------------- ripple passes

/// The frame entries the ripple passes answer.
pub const RIPPLE_APPLY_ENTRY: EntryName = EntryName("halo3_ripple_apply");
pub const RIPPLE_SLOPE_ENTRY: EntryName = EntryName("halo3_ripple_slope");
/// The interaction surfaces' side (Ares `rasterizer_render_targets.cpp:170-171`).
pub const RIPPLE_BUFFER_SIZE: u32 = 800;
/// `ripple_apply`'s `draw_instanced_vertices(strip, 4, 8192)`: four
/// instances a particle (each a quarter of its 16 corners).
pub const RIPPLE_APPLY_INSTANCES: u32 = 8192;
/// `default bitmaps` element `_default_2d_texture_ripple_pattern` (Ares
/// `rasterizer_global_definitions.h`).
pub const DEFAULT_RIPPLE_PATTERN: usize = 11;
/// Bytes of one particle in the translated pass's storage buffer: the
/// translator reads a `StructuredBuffer` as D3D packs one, a `uint[]` of
/// 4-byte words with no padding (`core::hlsl::emit` `storage_loader`:
/// `int w = i * <words>`, a `bool` one word read `bool(word)`), so each
/// particle is `s_ripple`'s 29 words, 116 bytes, back to back.
pub const RIPPLE_STORAGE_STRIDE: usize = RIPPLE_PARTICLE_BYTES;

/// The two surfaces the ripple passes draw into, as frame targets:
/// `_surface_aux_water_interaction_height` (800², `R16G16_FLOAT`) and
/// `_surface_aux_water_interaction_slope` (800², `R8G8B8A8_UNORM`). The
/// level frame lists them and names them in [`WaterSetup::ripple_height`]
/// and [`WaterSetup::ripple_slope`].
pub fn ripple_target_descs() -> [TargetDesc; 2] {
    [
        TargetDesc { name: "aux water interaction height", format: wgpu::TextureFormat::Rg16Float, size: Some([RIPPLE_BUFFER_SIZE; 2]) },
        TargetDesc { name: "aux water interaction slope", format: wgpu::TextureFormat::Rgba8Unorm, size: Some([RIPPLE_BUFFER_SIZE; 2]) },
    ]
}

/// `ripple_apply`'s state: z off, cull off, every channel, additive.
pub fn ripple_apply_state() -> PassState {
    let mut state = PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    };
    state.blend[0] = super::level_frame::blend_key(crate::app::model_preview::gen3::shaders::Gen3Blend::Additive);
    state
}

/// `ripple_slope`'s state: z off, cull off, every channel, opaque.
pub fn ripple_slope_state() -> PassState {
    PassState { blend: PassState::default().blend, ..ripple_apply_state() }
}

/// The ripple passes (`c_player_view::animate_water`: `ripple_apply` then
/// `ripple_slope`), ahead of the scene copy: the particles into `height`
/// (cleared to 0 first, no depth), then its slope into `slope`.
pub fn ripple_stages(height: TargetRef, slope: TargetRef) -> Vec<LayerStage> {
    use crate::app::model_preview::next::stages::desc::{ClearValues, TargetSet};
    let stage = |name, target, entry, clear| LayerStage {
        slot: FrameSlot::Water,
        stage: StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![target], depth: None, inputs: Vec::new() },
            clear,
            select: Select { tags: DrawableTags::WATER, pass: PassFilter::All },
            entry,
            order: DrawOrder::StateSorted,
            ..StageDesc::default()
        },
    };
    vec![
        stage("halo3 ripple apply", height, RIPPLE_APPLY_ENTRY, Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None })),
        stage("halo3 ripple slope", slope, RIPPLE_SLOPE_ENTRY, None),
    ]
}

/// The ring as the translated `vs_ripple_buffer` reads it: each particle's
/// 116 bytes at a [`RIPPLE_STORAGE_STRIDE`] step (the same 116: no gaps).
pub fn ripple_storage_bytes(state: &RippleState) -> Vec<u8> {
    // Reach's `s_ripple` is its own 32 words, pads included.
    if state.rules == RippleRules::Reach {
        return state.bytes();
    }
    let mut bytes = vec![0u8; state.particles.len() * RIPPLE_STORAGE_STRIDE];
    for (particle, slot) in state.particles.iter().zip(bytes.as_chunks_mut::<RIPPLE_STORAGE_STRIDE>().0) {
        slot[..RIPPLE_PARTICLE_BYTES].copy_from_slice(&particle.bytes());
    }
    bytes
}

/// A ripple pass's material: `water_ripple`'s `albedo` (apply) or
/// `dynamic_light` (slope) entry, its block the water constants
/// (`k_vs_camera_position`, `k_vs_ripple_pattern_count`,
/// `k_ripple_buffer_radius`, `k_ripple_buffer_center`), then the explicit
/// material's globals; apply reads the ripple ring as its storage buffer.
/// Both draw every frame they are in (MCC skips them while no ripple is
/// active, `render_player_view.cpp:1407`; the water reads their output only
/// while interacting, so the picture is the same).
pub struct RippleMaterial {
    inner: ExplicitMaterial,
    frame: Arc<WaterFrame>,
    /// The pattern's array size (`ripple_tex_def.get_array_size()`).
    pattern_count: f32,
}

impl RippleMaterial {
    pub fn new(inner: ExplicitMaterial, frame: Arc<WaterFrame>, pattern_count: f32) -> Self {
        Self { inner, frame, pattern_count }
    }

    /// The values it writes over the explicit material's, seen from `view`.
    pub fn values(&self, view: &View, seconds: f32) -> Vec<(&'static str, BlockValue)> {
        let mut values = self.frame.constants(view, seconds);
        let p = view.position;
        values.push(("k_vs_camera_position", BlockValue::vec4([p[0], p[1], p[2], 0.0])));
        values.push(("k_vs_ripple_pattern_count", BlockValue::vec4([self.pattern_count, 0.0, 0.0, 0.0])));
        // Reach names the window's centre `k_view_dependent_buffer_center_shifting`
        // (`ripple_apply` sets it from the same `setup_for_frame` value).
        let center = ripple_buffer_center(view);
        values.push(("k_view_dependent_buffer_center_shifting", BlockValue::vec4([center[0], center[1], 0.0, 0.0])));
        values
    }
}

impl MaterialPasses for RippleMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(entry, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        if entry != self.inner.entry {
            return None;
        }
        let interface = draw.pass.interface.as_deref()?;
        let globals = self.frame.setup.state.as_ref().map(|state| state.view()).unwrap_or_default();
        let seconds = draw.scene.constants.view.time;
        let values = self.values(draw.view, seconds);
        let mut block = write_block(interface, |name| {
            values.iter().find(|(known, _)| *known == name).map(|(_, v)| v.clone()).or_else(|| self.inner.member(name, draw.view, seconds, &globals))
        });
        // `ripple_slope` reads no constant, so its block is empty; the
        // executor still binds group 0 at the frame's uniform ring, which it
        // makes only from pushed bytes, and a frame that pushed none records
        // no draw at all (while counting it). One zero row keeps the draw.
        if block.is_empty() {
            block.resize(16, 0);
        }
        Some(block)
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let wants = draw.pass.interface.as_deref().is_some_and(|i| !i.buffers.is_empty());
        if entry != RIPPLE_APPLY_ENTRY || !wants {
            return Vec::new();
        }
        let ring = self.frame.setup.ripples.as_ref().map_or_else(RippleState::default, |r| r.lock().unwrap_or_else(PoisonError::into_inner).clone());
        vec![StorageData::new(Arc::from(ripple_storage_bytes(&ring)))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }
}

/// `ripple_apply`'s mesh: the four-corner strip drawn as
/// [`RIPPLE_APPLY_INSTANCES`] GPU instances (a per-instance stream of no
/// attributes, so `SV_InstanceID` runs 0..8191 whatever the draw's record).
pub fn ripple_apply_mesh(material: MaterialId) -> MeshDesc {
    MeshDesc { streams: vec![ripple_instance_stream()], ..screen_strip(material) }
}

fn ripple_instance_stream() -> StreamDesc {
    StreamDesc::per_instance(VertexLayout { stride: 4, attributes: Vec::new() }, Arc::from(vec![0u8; 4 * RIPPLE_APPLY_INSTANCES as usize]))
}

/// The layout id `ripple_apply`'s pass names: the strip and its instance
/// count stream.
pub fn ripple_apply_layout_id() -> VertexLayoutId {
    layout_id_with(&screen_strip_layout(), [&ripple_instance_stream()])
}

/// The ripple slope's textures by name: `tex_ripple_buffer_height` the
/// height target (clamp, bilinear: `ripple_slope`).
pub fn ripple_slope_textures(names: &[String], height: TargetRef) -> Vec<MaterialTexture> {
    names
        .iter()
        .map(|name| match name.strip_prefix("GlobalTexture_").or_else(|| name.strip_prefix("LocalTexture_")).unwrap_or(name.as_str()) {
            "tex_ripple_buffer_height" => MaterialTexture::frame(height, bilinear_clamp()),
            other => missing_texture(other),
        })
        .collect()
}

/// `ripple_apply`'s textures by name: `tex_ripple_pattern` the pattern
/// ([`ripple_pattern`]'s; clamp, bilinear, a 2D array).
pub fn ripple_apply_textures(names: &[String], pattern: Option<&(TagSource, String, f32)>) -> Vec<MaterialTexture> {
    names
        .iter()
        .map(|name| match (name.strip_prefix("GlobalTexture_").or_else(|| name.strip_prefix("LocalTexture_")).unwrap_or(name.as_str()), pattern) {
            ("tex_ripple_pattern", Some((source, path, _))) => {
                BitmapSource { source: source.clone(), path: path.clone(), image: 0, kind: crate::core::shader_interface::TextureKind::D2Array }.texture(bilinear_clamp())
            }
            (other, _) => missing_texture(other),
        })
        .collect()
}

/// The ripple pattern (`rasterizer_globals` `default bitmaps[11]`) and its
/// array size (its first image's depth; 1 where unread).
pub fn ripple_pattern(p: &mut dyn TagProvider) -> Option<(String, f32)> {
    let globals = p.read_tag("rasterizer_globals", "globals\\rasterizer_globals").ok()?;
    let root = globals.root();
    let element = root.field_path("default bitmaps").and_then(|f| f.as_block())?.element(DEFAULT_RIPPLE_PATTERN)?;
    let path = element.read_tag_ref_path("default bitmaps").filter(|path| !path.is_empty())?;
    let depth = p
        .read_tag("bitmap", &path)
        .ok()
        .and_then(|bitmap| {
            // Halo 3's block is `images`, Reach's `bitmaps`.
            let root = bitmap.root();
            let images = root.field_path("images").or_else(|| root.field_path("bitmaps")).and_then(|f| f.as_block());
            images.and_then(|b| b.element(0)).and_then(|e| e.read_int_any("depth"))
        })
        .map_or(1.0, |d| d.max(1) as f32);
    Some((path, depth))
}

/// Add the two ripple passes' drawables to `scene` (the ripple slope always;
/// the apply where its pass translates), reading `frame`'s ripples and
/// writing `height` and `slope`; `pattern` is [`ripple_pattern`]'s. Returns
/// the stages their passes name and what could not be made.
pub fn ripple_passes(
    scene: &mut Scene,
    shaders: &mut Halo3Shaders,
    frame: &Arc<WaterFrame>,
    height: TargetRef,
    pattern: Option<&(TagSource, String, f32)>,
) -> (Vec<ShaderStage>, Vec<String>) {
    let (mut stages, mut notes) = (Vec::new(), Vec::new());
    let apply = Halo3Explicit::WaterRipple(WaterRippleEntry::Apply);
    match ExplicitMaterial::explicit(shaders, apply, ripple_apply_layout_id(), ripple_apply_state(), RIPPLE_APPLY_ENTRY, SortLayer::NORMAL) {
        Ok(mut material) => {
            let count = pattern.as_ref().map_or(1.0, |(_, _, count)| *count);
            material.textures = ripple_apply_textures(&material.texture_names(), pattern);
            stages.extend(material.stages.iter().cloned());
            push_screen_drawable(scene, Arc::new(RippleMaterial::new(material, Arc::clone(frame), count)), ripple_apply_mesh);
        }
        Err(error) => notes.push(format!("ripple apply: {error}")),
    }
    let slope = Halo3Explicit::WaterRipple(WaterRippleEntry::Slope);
    match ExplicitMaterial::explicit(shaders, slope, screen_strip_layout().id(), ripple_slope_state(), RIPPLE_SLOPE_ENTRY, SortLayer::NORMAL) {
        Ok(mut material) => {
            material.textures = ripple_slope_textures(&material.texture_names(), height);
            stages.extend(material.stages.iter().cloned());
            push_screen_drawable(scene, Arc::new(RippleMaterial::new(material, Arc::clone(frame), 1.0)), screen_strip);
        }
        Err(error) => notes.push(format!("ripple slope: {error}")),
    }
    (stages, notes)
}

// ---------------------------------------------------------------- the layer

/// The water layer with `setup`: the water parts ([`halo3_water_with`]),
/// and with `shaders` and any water volume, the underwater fog
/// ([`underwater_fog`]); the stages draw when either is there (the engine
/// copies the scene when water is visible or the camera is under water).
pub fn halo3_water_layer_with(
    level: &Level,
    inputs: &WaterInputs,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    setup: WaterSetup,
    shaders: Option<&mut Halo3Shaders>,
) -> Layer {
    let frame = Arc::new(WaterFrame::new(setup));
    let mut scene = Scene::default();
    let mut output = halo3_water_with(&mut scene, level, inputs, materials, targets, &frame);
    let parts = output.instances;
    let mut stages = Vec::new();
    let mut shaders = shaders;
    let fog = match shaders.as_deref_mut() {
        Some(shaders) if !frame.setup.volumes.instances.is_empty() => match underwater_fog(&mut scene, shaders, &frame, targets) {
            Ok(made) => {
                stages = made;
                output.instances += 1;
                output.meshes += 1;
                true
            }
            Err(error) => {
                output.notes.push(format!("underwater fog: {error}"));
                false
            }
        },
        _ => false,
    };
    // The ripple passes, where the frame has the two surfaces, water and a
    // ripple source (MCC runs them only while a ripple is active; with no
    // source none ever is).
    let mut ripples = Vec::new();
    let source = frame.setup.ripples.is_some() && parts > 0;
    if let (Some(shaders), Some(height), Some(slope), true) = (shaders, frame.setup.ripple_height, frame.setup.ripple_slope, source) {
        let before = scene.instances.len();
        let (made, notes) = ripple_passes(&mut scene, shaders, &frame, height, frame.setup.ripple_pattern.as_ref());
        stages.extend(made);
        output.notes.extend(notes);
        let added = scene.instances.len() - before;
        output.instances += added;
        output.meshes += added;
        if added > 0 {
            ripples = ripple_stages(height, slope);
        }
    }
    output.notes.extend(frame.setup.volumes.warnings.iter().cloned());
    if output.instances > 0 {
        ripples.extend(water_stages_with(targets, fog));
        output.stages = ripples;
    }
    Layer::from_output("halo3 water", scene, output, stages)
}

/// Add every active BSP's water parts to `scene`, one mesh per part placed
/// in its cluster: the engine's patches where the switch is on and the
/// method's pass can displace, else the base triangles, each the shared
/// [`WaterPatchMesh`] instanced by the part's triangles (or expanded on the
/// CPU with [`WaterSetup::expanded`]). No stages.
pub fn halo3_water_with(
    scene: &mut Scene,
    level: &Level,
    inputs: &WaterInputs,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    frame: &Arc<WaterFrame>,
) -> LayerOutput {
    let mut out = LayerOutput::default();
    let expanded = frame.setup.expanded;
    let layout = water_layout();
    let layout_id = if expanded { layout.id() } else { water_instanced_layout_id() };
    let stride = WATER_VERTEX_BYTES as usize;
    let patches = [WaterPatchMesh::flat(), WaterPatchMesh::engine()];
    let mut patch_used = [false; 2];
    let mut made: std::collections::HashMap<(BspIndex, u16), Option<(MaterialId, bool)>> = std::collections::HashMap::new();
    for bsp in &level.bsps {
        for water_part in &bsp.structure.water {
            let Some(mesh) = bsp.geometry.meshes.get(usize::from(water_part.mesh)) else { continue };
            let MeshOwner::Cluster(cluster) = mesh.owner else {
                out.notes.push(format!("water: bsp {} mesh {} is not a cluster's", bsp.index, water_part.mesh));
                continue;
            };
            let Some(water) = inputs.mesh(bsp.index, water_part.mesh) else {
                out.notes.push(format!("water: bsp {} mesh {} has no raw water data", bsp.index, water_part.mesh));
                continue;
            };
            let part = usize::from(water_part.part);
            let Some(record) = mesh.parts.get(part) else { continue };
            let made_material = *made.entry((bsp.index, record.material)).or_insert_with(|| {
                let method = bsp.structure.materials.get(usize::from(record.material))?;
                // Water's definition has one vertex type, `water`; S-2 ignores
                // the one asked for.
                let (inner, inner_entry) =
                    materials.method(&MethodRef::Tag { group: &method.group, path: &method.path }, Halo3Vertex::World, WATER_ENTRY.0)?;
                let layer = LayerMaterial {
                    frame_textures: water_frame_textures(targets),
                    ..LayerMaterial::new(inner, layout_id, WATER_ENTRY, water_state(), inner_entry)
                };
                let tessellated = frame.setup.switches.tessellation && can_displace(&layer);
                let id = MaterialId(scene.materials.len() as u32);
                let water_material = WaterMaterial::new(Arc::new(layer), bsp.index, tessellated, Arc::clone(frame));
                scene.materials.push(MaterialEntry { passes: Arc::new(water_material) });
                Some((id, tessellated))
            });
            let Some((material, tessellated)) = made_material else {
                out.notes.push(format!("water: bsp {} material {} gave no material", bsp.index, record.material));
                continue;
            };
            let pad = if tessellated { displacement_reach(water) } else { 0.0 };
            let desc = if expanded {
                let packed = if tessellated {
                    pack_water_part_patch(mesh, part, water)
                } else {
                    pack_water_part(mesh, part, water).map(|bytes| {
                        let count = (bytes.len() / stride) as u32;
                        (bytes, (0..count).collect())
                    })
                };
                packed.map(|(bytes, indices)| {
                    let bounds = Aabb::from_points(bytes.chunks_exact(stride).flat_map(|vertex| {
                        let p = interpolated_position(vertex);
                        [p.map(|x| x - pad), p.map(|x| x + pad)]
                    }));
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
                })
            } else {
                pack_water_part_instances(mesh, part, water).map(|triangles| {
                    out.bytes += triangles.len() as u64;
                    patch_used[usize::from(tessellated)] = true;
                    patches[usize::from(tessellated)].mesh(triangles, material, pad)
                })
            };
            let desc = match desc {
                Ok(desc) => desc,
                Err(error) => {
                    out.notes.push(format!("water: bsp {} mesh {} part {part}: {error}", bsp.index, water_part.mesh));
                    continue;
                }
            };
            if desc.stream_instances() == Some(0) {
                continue;
            }
            let mesh_id = MeshId(scene.meshes.len() as u32);
            scene.meshes.push(MeshEntry { desc });
            scene.instances.push(Instance {
                mesh: mesh_id,
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: Some((bsp.index, cluster)),
                tags: DrawableTags::WATER,
                pick: PickId::new(pick_kind::WATER, out.instances as u32),
            });
            out.meshes += 1;
            out.instances += 1;
        }
    }
    // Each patch's arrays, once per part's mesh on the GPU but counted once.
    out.bytes += patches.iter().zip(patch_used).filter(|(_, used)| *used).map(|(patch, _)| patch.bytes()).sum::<u64>();
    out
}

// ---------------------------------------------------------------- ripples

/// `k_maximum_ripple_particle_count`.
pub const MAXIMUM_RIPPLE_PARTICLES: usize = 2048;
/// `k_maximum_new_interaction_event_number_for_one_frame`.
pub const MAXIMUM_NEW_INTERACTION_EVENTS: usize = 128;
/// `k_maximum_ripple_life_count`, game ticks.
pub const MAXIMUM_RIPPLE_LIFE_TICKS: i64 = 300;
/// `sizeof(s_ripple_particle)`.
pub const RIPPLE_PARTICLE_BYTES: usize = 116;
/// Reach's `s_ripple`: 32 words, `ripple_add`'s 128-byte step.
pub const REACH_RIPPLE_PARTICLE_BYTES: usize = 128;
/// `k_ripple_time_per_frame` on the CPU (`render_water.cpp`) and in the
/// shader (`water_ripple_hlsl`): the two differ in the source.
const RIPPLE_TIME_PER_FRAME: f32 = 0.033;
const SHADER_RIPPLE_TIME_PER_FRAME: f32 = 0.03;

/// A `render_water_ripple` tag (`s_render_water_ripple_definition`, 76
/// bytes; Ares `render_water_definitions.h`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RippleDefinition {
    /// `ripple_behavior_flags`: drift, pendulum, foam, foam in game units.
    pub flags: u32,
    pub radius: f32,
    pub amplitude: f32,
    pub spread: f32,
    pub speed_bias: f32,
    pub position_random_range: f32,
    /// Reach's `max visibility distance` (the 80-byte definition's word 6;
    /// Halo 3's 76 bytes have none, so 0 there): how near a player's camera
    /// must be for a part to add the ripple ([`Self::interaction_max_distance`]).
    pub interaction_distance: f32,
    pub duration_max: f32,
    pub duration_min: f32,
    pub rise_period_ratio: f32,
    pub rise_function: i16,
    pub descend_function: i16,
    pub phase_revolution_speed: f32,
    pub phase_repeat_along_radius: f32,
    pub pattern_start: f32,
    pub pattern_end: f32,
    pub pattern_transition: i16,
    pub foam_out_radius: f32,
    pub foam_fade_distance: f32,
    pub foam_duration: f32,
    pub foam_fade_function: i16,
}

impl RippleDefinition {
    /// Read from a `render_water_ripple` tag's root.
    pub fn read(root: &TagStruct<'_>) -> Self {
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let short = |name: &str| root.read_int_any(name).unwrap_or(0) as i16;
        Self {
            flags: root.read_int_any("flags").unwrap_or(0) as u32,
            radius: real("initial radius"),
            amplitude: real("initial amplitude"),
            spread: real("spread speed"),
            speed_bias: real("speed bias"),
            position_random_range: real("position random range"),
            interaction_distance: real("max visibility distance"),
            duration_max: real("duration max"),
            duration_min: real("duration min"),
            rise_period_ratio: real("rise period ratio"),
            rise_function: short("rise function"),
            descend_function: short("descend function"),
            phase_revolution_speed: real("phase revolution speed"),
            phase_repeat_along_radius: real("phase repeat along radius"),
            pattern_start: real("pattern start idx"),
            pattern_end: real("pattern end idx"),
            pattern_transition: short("pattern transition"),
            foam_out_radius: real("foam out radius"),
            foam_fade_distance: real("foam fade distance"),
            foam_duration: real("foam duration"),
            foam_fade_function: short("foam fade function"),
        }
    }

    /// The tag at `path`.
    pub fn load(p: &mut dyn TagProvider, path: &str) -> Result<Self, String> {
        let tag = p.read_tag("render_water_ripple", path).map_err(|error| format!("{path}: {error:?}"))?;
        Ok(Self::read(&tag.root()))
    }

    /// How near a player's camera must be for a ripple part to add an
    /// event: Reach's `water_physics_get_water_ripple_interaction_max_distance`
    /// (360 `0x83014D28`) is the tag's distance when above 0, else 40;
    /// Halo 3's `event_generate_part` passes
    /// `k_water_ripple_interaction_distance_maximum` (40) and its tags have
    /// no distance, so the rule gives 40 there too.
    pub fn interaction_max_distance(&self) -> f32 {
        if self.interaction_distance > 0.0 { self.interaction_distance } else { 40.0 }
    }
}

/// Where Reach's ripple code differs from Halo 3's (Ares `render_water.cpp`),
/// read from the 360 build (`render_water.cpp` of Reach, module
/// `next::games::reach::ripples`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RippleRules {
    #[default]
    Halo3,
    /// `game_interation_event_add` (`0x8277E068`) writes `20·|flow|²` over
    /// the event's flow z when `|flow|² > 1e-4`; `ripple_check_new`
    /// (`0x8277F118`) wants `game_dt > 1e-5`; `ripple_add` (`0x8277F260`)
    /// advances the ring's count by the events twice, once after the copy
    /// into the staging buffer and once after the export into the ring
    /// (which lands at the once-advanced count); `ripple_update_main`
    /// (kit `water_ripple.hlsl`) ages a particle while `life > −0.1`;
    /// `is_active_ripple_exist` (`0x8277F1E8`) is `now − last ≤ 300`; the
    /// structured buffer holds `s_ripple` (kit `ripple.hlsl`) with its three
    /// pads, 32 words.
    Reach,
}

impl RippleRules {
    /// `game_interation_event_add`'s event for a part's surface point and
    /// flows.
    pub fn interaction_event(self, position: [f32; 3], object_velocity: [f32; 3], water_velocity: [f32; 3]) -> InteractionEvent {
        let mut water_velocity = water_velocity;
        if self == Self::Reach {
            let squared: f32 = water_velocity.iter().map(|v| v * v).sum();
            if squared > 0.0001 {
                water_velocity[2] = 20.0 * squared;
            }
        }
        InteractionEvent { position, object_velocity, water_velocity }
    }
}

/// `s_new_interaction_event`, as `game_interation_event_add` takes it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InteractionEvent {
    pub position: [f32; 3],
    pub object_velocity: [f32; 3],
    pub water_velocity: [f32; 3],
}

/// `s_ripple_particle` (116 bytes, in the structured buffer the GPU passes
/// read).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RippleParticle {
    pub position: [f32; 2],
    pub flow: [f32; 2],
    pub life: f32,
    pub duration: f32,
    pub rise_period: f32,
    pub height: f32,
    pub shock: [f32; 2],
    pub size: f32,
    pub spread: f32,
    pub pendulum_phase: f32,
    pub pendulum_phase_revolution: f32,
    pub pendulum_phase_repeat: f32,
    pub pattern_start_index: f32,
    pub pattern_end_index: f32,
    pub foam_out_radius: f32,
    pub foam_fade_distance: f32,
    pub foam_life: f32,
    pub foam_duration: f32,
    pub flag_drift: bool,
    pub flag_pendulum: bool,
    pub flag_foam: bool,
    pub flag_foam_unit: bool,
    pub func_rise: i32,
    pub func_descend: i32,
    pub func_pattern: i32,
    pub func_foam: i32,
}

fn magnitude(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

impl RippleParticle {
    /// `initialize`'s empty slot: `life = −1`.
    pub const DEAD: RippleParticle = RippleParticle {
        position: [0.0; 2],
        flow: [0.0; 2],
        life: -1.0,
        duration: 0.0,
        rise_period: 0.0,
        height: 0.0,
        shock: [0.0; 2],
        size: 0.0,
        spread: 0.0,
        pendulum_phase: 0.0,
        pendulum_phase_revolution: 0.0,
        pendulum_phase_repeat: 0.0,
        pattern_start_index: 0.0,
        pattern_end_index: 0.0,
        foam_out_radius: 0.0,
        foam_fade_distance: 0.0,
        foam_life: 0.0,
        foam_duration: 0.0,
        flag_drift: false,
        flag_pendulum: false,
        flag_foam: false,
        flag_foam_unit: false,
        func_rise: 0,
        func_descend: 0,
        func_pattern: 0,
        func_foam: 0,
    };

    /// `ripple_add`'s particle for `event` (Ares `render_water.cpp:715-781`).
    /// `random(lo, hi)` stands for `_real_random_range`, called for the
    /// position's x and y, the life, then the pendulum phase.
    pub fn new(definition: &RippleDefinition, event: &InteractionEvent, random: &mut dyn FnMut(f32, f32) -> f32) -> Self {
        let water = event.water_velocity.map(|x| x * 0.03);
        let object = event.object_velocity.map(|x| x * 0.03);
        let mut shock = [object[0] - water[0], object[1] - water[1], object[2] - water[2]];
        let impact = (magnitude(object) + magnitude(shock)) * 25.0;
        let impact = ((impact - 1.0) * definition.speed_bias + 1.0).sqrt();
        let amplitude = definition.amplitude * 10.0;
        let spread = definition.spread * RIPPLE_TIME_PER_FRAME;
        let range = definition.position_random_range;
        let x = event.position[0] + random(-range, range);
        let y = event.position[1] + random(-range, range);
        let life_random = random(0.0, 1.0);
        let duration = (definition.duration_max - definition.duration_min) * (life_random * life_random) + definition.duration_min;
        // `normalize3d`: a vector shorter than `k_real_epsilon` is kept.
        let length = magnitude(shock);
        if length.abs() >= REAL_EPSILON {
            shock = shock.map(|v| v / length);
        }
        let tau = std::f32::consts::TAU;
        Self {
            position: [x, y],
            flow: [water[0], water[1]],
            life: duration,
            duration,
            rise_period: definition.rise_period_ratio,
            height: if amplitude * impact < 2.0 { amplitude * impact } else { 2.0 },
            shock: [shock[0], shock[1]],
            size: definition.radius,
            spread: (impact * spread).clamp(0.0, 0.03),
            pendulum_phase: random(0.0, tau),
            pendulum_phase_revolution: tau * definition.phase_revolution_speed * RIPPLE_TIME_PER_FRAME,
            pendulum_phase_repeat: tau * definition.phase_repeat_along_radius,
            pattern_start_index: definition.pattern_start,
            pattern_end_index: definition.pattern_end,
            foam_out_radius: definition.foam_out_radius,
            foam_fade_distance: definition.foam_fade_distance,
            foam_life: definition.foam_duration,
            foam_duration: definition.foam_duration,
            flag_drift: definition.flags & 1 != 0,
            flag_pendulum: definition.flags & 2 != 0,
            flag_foam: definition.flags & 4 != 0,
            flag_foam_unit: definition.flags & 8 != 0,
            func_rise: i32::from(definition.rise_function),
            func_descend: i32::from(definition.descend_function),
            func_pattern: i32::from(definition.pattern_transition),
            func_foam: i32::from(definition.foam_fade_function),
        }
    }

    /// `ripple_update_main` (`water_ripple_hlsl`) for one step of `ratio`
    /// frames.
    #[cfg(test)]
    pub fn update(&mut self, ratio: f32) {
        self.update_alive_above(ratio, 0.0);
    }

    /// [`Self::update`] for a particle that ages while `life > floor`:
    /// Halo 3's shader takes 0, Reach's −0.1 ([`RippleRules::Reach`]).
    pub fn update_alive_above(&mut self, ratio: f32, floor: f32) {
        if self.life > floor {
            self.size += self.spread * ratio;
            self.pendulum_phase += self.pendulum_phase_revolution * ratio;
            if self.flag_drift {
                self.position[0] += self.flow[0] * ratio;
                self.position[1] += self.flow[1] * ratio;
            }
            self.life -= SHADER_RIPPLE_TIME_PER_FRAME * ratio;
            self.foam_life -= SHADER_RIPPLE_TIME_PER_FRAME * ratio;
        }
    }

    /// Its 128 bytes as Reach's `s_ripple` lays them out (kit
    /// `water\ripple.hlsl`, and `ripple_add`'s writes at `0x8277F260`):
    /// [`Self::bytes`]' words with a pad after `pendulum_repeat` (word 15)
    /// and two after `pattern_end_index` (18, 19), so the foam starts at
    /// word 20, the flags at 24 and the functions at 28.
    pub fn reach_bytes(&self) -> [u8; REACH_RIPPLE_PARTICLE_BYTES] {
        let halo3 = self.bytes();
        let mut out = [0u8; REACH_RIPPLE_PARTICLE_BYTES];
        // Words 0..15 as Halo 3's, then pattern (2), then foam, flags and
        // functions (16) after the pads.
        out[..60].copy_from_slice(&halo3[..60]);
        out[64..72].copy_from_slice(&halo3[60..68]);
        out[80..].copy_from_slice(&halo3[68..]);
        out
    }

    /// Its 116 bytes, as `s_ripple_particle` lays them out.
    pub fn bytes(&self) -> [u8; RIPPLE_PARTICLE_BYTES] {
        let floats = [
            self.position[0],
            self.position[1],
            self.flow[0],
            self.flow[1],
            self.life,
            self.duration,
            self.rise_period,
            self.height,
            self.shock[0],
            self.shock[1],
            self.size,
            self.spread,
            self.pendulum_phase,
            self.pendulum_phase_revolution,
            self.pendulum_phase_repeat,
            self.pattern_start_index,
            self.pattern_end_index,
            self.foam_out_radius,
            self.foam_fade_distance,
            self.foam_life,
            self.foam_duration,
        ];
        let ints = [
            i32::from(self.flag_drift),
            i32::from(self.flag_pendulum),
            i32::from(self.flag_foam),
            i32::from(self.flag_foam_unit),
            self.func_rise,
            self.func_descend,
            self.func_pattern,
            self.func_foam,
        ];
        let mut out = [0u8; RIPPLE_PARTICLE_BYTES];
        for (k, value) in floats.iter().map(|f| f.to_le_bytes()).chain(ints.iter().map(|i| i.to_le_bytes())).enumerate() {
            out[4 * k..4 * k + 4].copy_from_slice(&value);
        }
        out
    }
}

/// The ripple ring (`g_ripple_buffer`) and the last time a ripple was
/// added (`g_last_ripple_add_time`).
#[derive(Debug, Clone)]
pub struct RippleState {
    pub particles: Vec<RippleParticle>,
    /// `g_ripple_particle_count`: where the next particle goes.
    cursor: usize,
    last_add: Option<i64>,
    /// Halo 3's or Reach's ([`RippleRules`]).
    pub rules: RippleRules,
}

impl Default for RippleState {
    fn default() -> Self {
        Self::with_rules(RippleRules::Halo3)
    }
}

impl RippleState {
    /// An empty ring run by `rules`'s code. Reach's ring starts as Halo 3's,
    /// every particle dead (`life = −1`) [inferred: Reach's `initialize` is
    /// not read; a zeroed ring would draw nothing either, its sizes 0].
    pub fn with_rules(rules: RippleRules) -> Self {
        Self { particles: vec![RippleParticle::DEAD; MAXIMUM_RIPPLE_PARTICLES], cursor: 0, last_add: None, rules }
    }

    /// One frame's events at game tick `tick` (`ripple_check_new` then
    /// `ripple_add`): nothing when `game_dt` is under 1e-5; at most 128
    /// events; each becomes a particle written round the ring; any event
    /// stamps the add time. Returns the particles added.
    pub fn add(&mut self, tick: i64, game_dt: f32, events: &[(RippleDefinition, InteractionEvent)], random: &mut dyn FnMut(f32, f32) -> f32) -> usize {
        let reach = self.rules == RippleRules::Reach;
        if game_dt < 0.00001 || (reach && game_dt <= 0.00001) {
            return 0;
        }
        let events = &events[..events.len().min(MAXIMUM_NEW_INTERACTION_EVENTS)];
        if events.is_empty() {
            return 0;
        }
        self.last_add = Some(tick);
        // Reach: the count moves past the batch before the export writes
        // it, and again after ([`RippleRules::Reach`]).
        if reach {
            self.cursor = (self.cursor + events.len()) % MAXIMUM_RIPPLE_PARTICLES;
        }
        for (definition, event) in events {
            self.particles[self.cursor] = RippleParticle::new(definition, event, random);
            self.cursor = (self.cursor + 1) % MAXIMUM_RIPPLE_PARTICLES;
        }
        events.len()
    }

    /// `ripple_update`: every particle one step of `game_dt · 30.30303`
    /// frames, skipped under 1e-5.
    pub fn update(&mut self, game_dt: f32) {
        if game_dt < 0.00001 {
            return;
        }
        let ratio = game_dt * 30.30303;
        let floor = if self.rules == RippleRules::Reach { -0.1 } else { 0.0 };
        for particle in &mut self.particles {
            particle.update_alive_above(ratio, floor);
        }
    }

    /// `is_active_ripple_exist` at game tick `tick`: a ripple added within
    /// the last 300 ticks.
    pub fn is_active(&self, tick: i64) -> bool {
        match self.rules {
            RippleRules::Halo3 => self.last_add.is_some_and(|last| tick - last < MAXIMUM_RIPPLE_LIFE_TICKS),
            RippleRules::Reach => self.last_add.is_some_and(|last| tick - last <= MAXIMUM_RIPPLE_LIFE_TICKS),
        }
    }

    /// The ring as the structured buffer holds it: Halo 3's
    /// `s_ripple_particle`s, or Reach's padded `s_ripple`s.
    pub fn bytes(&self) -> Vec<u8> {
        match self.rules {
            RippleRules::Halo3 => self.particles.iter().flat_map(|p| p.bytes()).collect(),
            RippleRules::Reach => self.particles.iter().flat_map(|p| p.reach_bytes()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FX-AUDIT G.2 (`collide with media`): `water_physics_test_vector`
    /// meets a box of water (top at z = 0) where a step from above crosses
    /// its top, half way, the top's normal up; a step from inside it finds
    /// nothing (the test stops inside water), nor one going up from above
    /// (control: the same step reversed), nor one stopping short.
    #[test]
    fn a_step_into_the_water_meets_its_surface() {
        let pool = WaterVolumes {
            instances: vec![WaterVolume {
                planes: vec![[1.0, 0.0, 0.0, 10.0], [-1.0, 0.0, 0.0, 10.0], [0.0, 1.0, 0.0, 10.0], [0.0, -1.0, 0.0, 10.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, -1.0, 5.0]],
                ..WaterVolume::default()
            }],
            ..WaterVolumes::default()
        };
        let hit = pool.test_vector([1.0, 2.0, 1.0], [0.0, 0.0, -2.0]).expect("the step crosses the top");
        assert_eq!((hit.t, hit.normal, hit.point), (0.5, [0.0, 0.0, 1.0], [1.0, 2.0, 0.0]));
        assert_eq!(pool.test_vector([1.0, 2.0, -1.0], [0.0, 0.0, -2.0]), None, "inside the water");
        assert_eq!(pool.test_vector([1.0, 2.0, 1.0], [0.0, 0.0, 2.0]), None, "control: going up");
        assert_eq!(pool.test_vector([1.0, 2.0, 1.0], [0.0, 0.0, -0.5]), None, "control: stopping short");
        assert_eq!(pool.test_vector([20.0, 2.0, 1.0], [0.0, 0.0, -2.0]), None, "control: beside the pool");
    }
    use blam_sim::geometry::geometry_definitions::{LevelPart, LevelVertex};
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};

    fn vertex(x: f32, y: f32, z: f32) -> LevelVertex {
        LevelVertex {
            position: RealPoint3d { x, y, z },
            texcoord: RealPoint2d { x: x * 0.1, y: y * 0.1 },
            tangent: RealVector3d { i: 1.0, j: 0.0, k: 0.0 },
            binormal: RealVector3d { i: 0.0, j: 1.0, k: 0.0 },
            lightmap_texcoord: RealPoint2d { x: 0.5, y: 0.25 },
            ..Default::default()
        }
    }

    fn part(material: u16, index_start: u32, index_count: u32) -> LevelPart {
        LevelPart {
            material,
            index_start,
            index_count,
            part_type: blam_tags::render_model::GeometryPartType::OpaqueNonShadowing,
            part_flags: Default::default(),
            sort: None,
        }
    }

    /// A mesh whose first part is water (two triangles at indices 3..9) and
    /// whose second is opaque (0..3).
    fn mesh() -> (LevelMesh, MeshWater) {
        let mesh = LevelMesh {
            vertices: vec![vertex(0.0, 0.0, 0.0), vertex(1.0, 0.0, 0.0), vertex(0.0, 1.0, 0.0), vertex(1.0, 1.0, 0.5)],
            indices: vec![0, 1, 2, 0, 1, 2, 1, 3, 2],
            parts: vec![part(0, 3, 6), part(1, 0, 3)],
            ..Default::default()
        };
        let water = MeshWater {
            starts: vec![0],
            indices: vec![0, 1, 2, 1, 3, 2],
            vertices: (0..4).map(|i| RawWaterVertex { local_info: [3.0, i as f32, 0.0], base_texcoord: [i as f32 * 0.25, 0.0, 0.0] }).collect(),
        };
        (mesh, water)
    }

    fn f32_at(bytes: &[u8], k: usize) -> f32 {
        f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap())
    }

    #[test]
    fn the_layout_packs_three_corners_and_bc_in_240_bytes() {
        let layout = water_layout();
        assert_eq!(layout.attributes.len(), 16, "POSITION0..7, TEXCOORD0..2, NORMAL0..4");
        let end = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, WATER_VERTEX_BYTES);
        let mut sorted: Vec<_> = layout.attributes.iter().map(|a| (a.offset, a.format.size())).collect();
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0), "packed with no gaps: {sorted:?}");
        let locations: std::collections::HashSet<u32> = layout.attributes.iter().map(|a| a.location).collect();
        assert_eq!(locations.len(), 16, "each attribute at its own location");
    }

    /// Each packed vertex interpolates to its own corner (mesh position by
    /// the mesh's indices, water data by the water indices), and the water
    /// stream carries the corner's `local info`. A wrong corner-to-`bc`
    /// assignment (corner 1 as `bc.x`) moves two of the three.
    #[test]
    fn packed_vertices_interpolate_to_their_corners() {
        let (mesh, water) = mesh();
        let bytes = pack_water_part(&mesh, 0, &water).unwrap();
        let stride = WATER_VERTEX_BYTES as usize;
        assert_eq!(bytes.len(), 6 * stride);
        let expected = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.5], [0.0, 1.0, 0.0]];
        let mut wrong_matches = 0;
        for (i, want) in expected.iter().enumerate() {
            let v = &bytes[i * stride..(i + 1) * stride];
            assert_eq!(interpolated_position(v), *want, "vertex {i}");
            // Water stream: corner (i % 3)'s local info `.y` is its water index.
            let water_index = [0.0, 1.0, 2.0, 1.0, 3.0, 2.0][i];
            let k = i % 3;
            assert_eq!(f32_at(v, 39 + 6 * k + 1), water_index);
            assert_eq!([f32_at(v, 11), f32_at(v, 12)], [0.5, 0.25], "lightmap uv of corner 1");
            // The reversed assignment.
            let f = |k: usize| f32_at(v, k);
            let corner = |c: usize| [f(13 * c), f(13 * c + 1), f(13 * c + 2)];
            let bc = [f(57), f(58), f(59)];
            let reversed: [f32; 3] = std::array::from_fn(|n| corner(0)[n] * bc[0] + corner(1)[n] * bc[1] + corner(2)[n] * bc[2]);
            wrong_matches += usize::from(reversed == *want);
        }
        assert!(wrong_matches <= 2, "the check must tell corner 1 from corner 3");
        assert!(pack_water_part(&mesh, 1, &water).is_err(), "the opaque part has no water start");
    }

    /// The engine's patch: 136 vertices, 675 indices, every `bc` summing to
    /// 1; its triangles keep the base triangle's winding, so drawing the
    /// base triangle (displacement off) is the same oriented surface; and
    /// each patch vertex's blend of the packed corners lies on the base
    /// triangle's plane.
    #[test]
    fn the_engine_patch_is_the_base_triangle_subdivided() {
        let (vertices, indices) = water_patch();
        assert_eq!((vertices.len(), indices.len()), (136, 675));
        assert!(vertices.iter().all(|bc| (bc.iter().sum::<f32>() - 1.0).abs() < 1e-5 && bc.iter().all(|&w| w >= -1e-6)));
        assert!(indices.iter().all(|&i| usize::from(i) < 136));
        let (mesh, water) = mesh();
        let bytes = pack_water_part(&mesh, 0, &water).unwrap();
        let v = &bytes[..WATER_VERTEX_BYTES as usize];
        let at = |bc: [f32; 3]| {
            let mut copy = v.to_vec();
            for (k, w) in bc.iter().enumerate() {
                copy[4 * (57 + k)..4 * (58 + k)].copy_from_slice(&w.to_le_bytes());
            }
            interpolated_position(&copy)
        };
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let base = cross(sub(at(CORNER_BC[1]), at(CORNER_BC[0])), sub(at(CORNER_BC[2]), at(CORNER_BC[0])));
        for triangle in indices.chunks(3) {
            let p: Vec<[f32; 3]> = triangle.iter().map(|&i| at(vertices[usize::from(i)])).collect();
            let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            assert!(dot(n, base) > 0.0, "a patch triangle flipped: {triangle:?}");
            assert!(dot(sub(p[0], at(CORNER_BC[0])), base).abs() < 1e-5, "off the base plane");
        }
    }

    /// Riverworld's water (1-h3 B.1.2: 11 water parts, 2,607 triangles) reads
    /// and packs: corners that share a mesh vertex share a water vertex (the
    /// bijection the report checked), and reading the water indices one part
    /// off breaks it. Every part also packs as the engine's patches, 136
    /// vertices and 675 indices a triangle.
    #[test]
    fn riverworld_water_reads_and_packs() {
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: "levels\\multi\\riverworld\\riverworld".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let inputs = water_inputs_load(&mut provider, &loaded.level);
        let (mut parts, mut triangles, mut conflicts, mut shifted_conflicts) = (0usize, 0usize, 0usize, 0usize);
        let (mut patch_bytes, mut instance_bytes) = (0usize, 0usize);
        for bsp in &loaded.level.bsps {
            for water_part in &bsp.structure.water {
                let mesh = &bsp.geometry.meshes[usize::from(water_part.mesh)];
                let water = inputs.mesh(bsp.index, water_part.mesh).expect("a water mesh has raw water data");
                let part = usize::from(water_part.part);
                let bytes = pack_water_part(mesh, part, water).expect("packs");
                parts += 1;
                let part_triangles = bytes.len() / WATER_VERTEX_BYTES as usize / 3;
                triangles += part_triangles;
                let (patch, patch_indices) = pack_water_part_patch(mesh, part, water).expect("packs as patches");
                assert_eq!(patch.len(), part_triangles * PATCH_VERTICES * WATER_VERTEX_BYTES as usize);
                assert_eq!(patch_indices.len(), part_triangles * PATCH_INDICES);
                patch_bytes += patch.len() + patch_indices.len() * 4;
                let instances = pack_water_part_instances(mesh, part, water).expect("packs as instances");
                assert_eq!(instances.len(), part_triangles * WATER_TRIANGLE_BYTES as usize);
                instance_bytes += instances.len();
                let record = &mesh.parts[part];
                let pairs = |offset: usize| {
                    let mut seen: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
                    let mut bad = 0;
                    for k in 0..record.index_count as usize {
                        let m = mesh.indices[record.index_start as usize + k];
                        let at = water.starts[part] as usize + k + offset;
                        let Some(&w) = water.indices.get(at) else {
                            bad += 1;
                            continue;
                        };
                        if *seen.entry(m).or_insert(w) != w {
                            bad += 1;
                        }
                    }
                    bad
                };
                conflicts += pairs(0);
                shifted_conflicts += pairs(3);
            }
        }
        println!(
            "riverworld water: {parts} parts, {triangles} triangles, {conflicts} conflicts, {shifted_conflicts} one triangle off; {patch_bytes} bytes as expanded patches, {instance_bytes} as per-instance streams (+ {} for the shared patch)",
            WaterPatchMesh::engine().bytes()
        );
        assert!(parts > 0, "riverworld has water parts");
        assert_eq!(conflicts, 0, "a mesh vertex maps to one water vertex");
        assert!(shifted_conflicts > 0, "indices read one triangle off must disagree");
    }

    /// A plain white material whose pass names its one texture
    /// `scene_ldr_texture`, as water's interface does.
    struct NamedTexture;

    impl MaterialPasses for NamedTexture {
        fn pass(&self, entry: EntryName, vertex: crate::app::model_preview::next::scene::VertexKind) -> Option<crate::app::model_preview::next::scene::PassRef> {
            use crate::core::shader_interface::{TextureBinding, TextureKind, WgpuInterface};
            let pass = crate::app::model_preview::next::stages::plain::PlainMaterial::new([1.0; 4]).pass(entry, vertex)?;
            let interface = WgpuInterface {
                block: None,
                textures: vec![TextureBinding { name: "scene_ldr_texture".into(), kind: TextureKind::D2, binding: 0, sampler_slot: 0 }],
                samplers: Vec::new(),
                buffers: Vec::new(),
                attributes: Vec::new(),
                varyings: Vec::new(),
            };
            Some(crate::app::model_preview::next::scene::PassRef { interface: Some(Arc::new(interface)), ..pass })
        }

        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            crate::app::model_preview::next::stages::plain::PlainMaterial::new([1.0; 4]).textures(entry)
        }

        fn uniforms(&self, entry: EntryName) -> Vec<u8> {
            crate::app::model_preview::next::stages::plain::PlainMaterial::new([1.0; 4]).uniforms(entry)
        }
    }

    /// Water's stages (scene copy, then a depth-read-only draw) and its
    /// layer material binding `scene_ldr_texture` to the copy: the water box
    /// shows the copied scene (a green box on black), never the white its
    /// own material would bind. The control, the same material without the
    /// frame textures, draws white over its whole footprint.
    #[test]
    fn water_samples_the_scene_copy_through_its_frame_texture() {
        use super::super::transparents::gpu_test::{boxed, clear_stage, draw, encode_stage, gpu, placed, setup, white_at};
        use crate::app::model_preview::next::stages::desc::{FrameDesc, TargetDesc, TargetRef};
        use crate::app::model_preview::next::stages::plain::{self, PlainMaterial};
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(1)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(0) };
        let mut run = |frame_textures: bool| {
            let water = LayerMaterial {
                frame_textures: if frame_textures { water_frame_textures(&targets) } else { Vec::new() },
                ..LayerMaterial::new(Arc::new(NamedTexture), VertexLayout::plain().id(), WATER_ENTRY, water_state(), plain::MATERIAL)
            };
            let mut scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])) }, MaterialEntry { passes: Arc::new(water) }],
                meshes: vec![boxed(MaterialId(0), 1.0), boxed(MaterialId(1), 1.0)],
                ..Scene::default()
            };
            scene.instances.push(placed(0, [7.0, 1.0, 0.0], DrawableTags::STRUCTURE));
            scene.instances.push(placed(1, [4.0, -0.6, 0.0], DrawableTags::WATER));
            let lit = StageDesc {
                name: "opaque world",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit),
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: plain::MATERIAL,
                ..StageDesc::default()
            };
            let mut stages = vec![clear_stage(vec![TargetRef::Hdr]), lit];
            stages.extend(water_stages(&targets).into_iter().map(|s| s.stage));
            stages.push(encode_stage());
            let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
            let frame = FrameDesc { targets: vec![target("b8 scene copy"), target("b8 unused")], stages, ..FrameDesc::default() };
            draw(&gpu, &mut caches, &scene, &frame, &out)
        };
        let (white, control) = run(false);
        let footprint: Vec<usize> = (0..white.len() / 4).filter(|&i| white[i * 4..i * 4 + 3].iter().all(|&c| c > 200)).collect();
        let (copied, stats) = run(true);
        let green = copied.chunks(4).filter(|p| p[1] > 150 && p[0] < 100 && p[2] < 100).count();
        println!(
            "water footprint {} pixels; white there with the copy bound: {}; green {green}; frame textures {} (control {})",
            footprint.len(),
            white_at(&copied, &footprint),
            stats.frame_textures,
            control.frame_textures
        );
        assert!(footprint.len() > 200, "the control draws its white texture ({})", footprint.len());
        assert_eq!(control.frame_textures, 0);
        assert!(stats.frame_textures >= 1, "{:?}", stats.errors);
        assert_eq!(white_at(&copied, &footprint), 0, "the water shows the scene copy, not white");
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
    }

    /// Each triangle becomes the engine's patch: 136 vertices carrying the
    /// triangle's packed corners and the patch's `bc` in order, and 675
    /// indices moved to the triangle's first vertex. The patch's three
    /// corner vertices interpolate to the base triangle's corners. The
    /// control: the second triangle's indices name only its own vertices
    /// (indices left unmoved would draw the first triangle twice).
    #[test]
    fn the_patch_packs_each_triangle_as_the_engine_patch() {
        let (mesh, water) = mesh();
        let stride = WATER_VERTEX_BYTES as usize;
        let (bytes, indices) = pack_water_part_patch(&mesh, 0, &water).unwrap();
        assert_eq!(bytes.len(), 2 * PATCH_VERTICES * stride);
        assert_eq!(indices.len(), 2 * PATCH_INDICES);
        let base = pack_water_part(&mesh, 0, &water).unwrap();
        let (patch, patch_indices) = water_patch();
        assert_eq!((patch.len(), patch_indices.len(), usize::from(PATCH_LEVEL) + 1), (PATCH_VERTICES, PATCH_INDICES, 16));
        for t in 0..2 {
            for (k, bc) in patch.iter().enumerate() {
                let v = &bytes[(t * PATCH_VERTICES + k) * stride..][..stride];
                assert_eq!(&v[..stride - 12], &base[t * 3 * stride..t * 3 * stride + stride - 12], "triangle {t} vertex {k}");
                assert_eq!([f32_at(v, 57), f32_at(v, 58), f32_at(v, 59)], *bc);
            }
            for (k, &i) in patch_indices.iter().enumerate() {
                assert_eq!(indices[t * PATCH_INDICES + k], (t * PATCH_VERTICES) as u32 + u32::from(i));
            }
            for (corner, bc) in CORNER_BC.iter().enumerate() {
                let k = patch.iter().position(|p| p == bc).expect("the patch has the corner");
                let v = &bytes[(t * PATCH_VERTICES + k) * stride..][..stride];
                let b = &base[(t * 3 + corner) * stride..][..stride];
                assert_eq!(interpolated_position(v), interpolated_position(b), "triangle {t} corner {corner}");
            }
        }
        assert!(indices[PATCH_INDICES..].iter().all(|&i| i as usize >= PATCH_VERTICES && (i as usize) < 2 * PATCH_VERTICES));
        assert!(indices[..PATCH_INDICES].iter().all(|&i| (i as usize) < PATCH_VERTICES));
        // The culling bound: twice the largest `local_info.x` (3 here).
        assert_eq!(displacement_reach(&water), 6.0);
        assert_eq!(displacement_reach(&MeshWater::default()), 0.0);
    }

    fn interface_with(members: Vec<UniformMember>, size: u32) -> WgpuInterface {
        WgpuInterface {
            block: Some(crate::core::shader_interface::UniformBlock { size, members }),
            textures: Vec::new(),
            samplers: Vec::new(),
            buffers: Vec::new(),
            attributes: Vec::new(),
            varyings: Vec::new(),
        }
    }

    fn member(name: &str, ty: ValueType, offset: u32) -> UniformMember {
        UniformMember { name: name.to_owned(), ty, offset, stride: 0, count: 1 }
    }

    fn floats_at(bytes: &[u8], at: usize, n: usize) -> Vec<f32> {
        (0..n).map(|k| f32::from_le_bytes(bytes[at + 4 * k..at + 4 * k + 4].try_into().unwrap())).collect()
    }

    /// The water constants land on their members only: a member water does
    /// not set, and the padding, keep the method's bytes; the switch,
    /// `(0, 0, 1, 1)`, the default fog colour and the inverse of the
    /// shaders' `View_Projection` (their product is the identity) are
    /// written. The control: the same block with the switch off reads 0.
    #[test]
    fn water_constants_overlay_only_their_members() {
        use super::super::transparents::gpu_test::ahead;
        use crate::app::model_preview::next::camera::projection::{Mat4, mat_mul};
        let interface = interface_with(
            vec![
                member("k_is_water_tessellated", ValueType::Int, 0),
                member("k_kept", ValueType::Vec4, 16),
                member("k_water_player_view_constant", ValueType::Vec4, 32),
                member("k_water_view_xform_inverse", ValueType::Mat4, 48),
                member("k_ripple_buffer_center", ValueType::Vec2, 112),
                member("k_ps_underwater_fog_color", ValueType::Vec3, 128),
                member("k_is_camera_underwater", ValueType::Int, 144),
            ],
            160,
        );
        let view = ahead();
        let frame = WaterFrame::new(WaterSetup::default());
        let write = |tessellated: bool| {
            let mut values = frame.constants(&view, 0.0);
            values.push(("k_is_water_tessellated", BlockValue::Int(i32::from(tessellated))));
            let mut bytes = vec![0xAB; 160];
            overlay_block(&mut bytes, &interface, &values);
            bytes
        };
        let bytes = write(true);
        assert_eq!(&bytes[16..32], &[0xAB; 16], "a member water does not set keeps the method's value");
        assert_eq!(&bytes[4..16], &[0xAB; 12], "padding is kept");
        assert_eq!(i32::from_le_bytes(bytes[0..4].try_into().unwrap()), 1);
        assert_eq!(floats_at(&bytes, 32, 4), PLAYER_WINDOW.to_vec());
        assert_eq!(floats_at(&bytes, 128, 3), DEFAULT_UNDERWATER_FOG_COLOR.to_vec());
        assert_eq!(i32::from_le_bytes(bytes[144..148].try_into().unwrap()), 0, "no volumes: not under water");
        let center = floats_at(&bytes, 112, 2);
        assert!((center[0] + 0.95).abs() < 1e-4 && center[1].abs() < 1e-4, "looking down +x the window leads to −x: {center:?}");
        let inverse: Mat4 = std::array::from_fn(|c| std::array::from_fn(|r| floats_at(&bytes, 48 + 16 * c + 4 * r, 1)[0]));
        let product = mat_mul(&inverse, &halo3_view_projection(&view));
        for (c, column) in product.iter().enumerate() {
            for (r, value) in column.iter().enumerate() {
                let want = if c == r { 1.0 } else { 0.0 };
                assert!((value - want).abs() < 1e-3, "inverse · view-projection [{c}][{r}] = {value}");
            }
        }
        assert_eq!(i32::from_le_bytes(write(false)[0..4].try_into().unwrap()), 0);
    }

    /// An axis-aligned box of half-side `half` about `center`, its top an
    /// upward plane, as a water instance of group `group`.
    fn box_volume(center: [f32; 3], half: f32, group: Option<&str>) -> WaterVolume {
        let [x, y, z] = center;
        WaterVolume {
            bsp: 0,
            group: group.map(str::to_owned),
            planes: vec![
                [1.0, 0.0, 0.0, x + half],
                [-1.0, 0.0, 0.0, -(x - half)],
                [0.0, 1.0, 0.0, y + half],
                [0.0, -1.0, 0.0, -(y - half)],
                [0.0, 0.0, 1.0, z + half],
                [0.0, 0.0, -1.0, -(z - half)],
            ],
            debug_points: Vec::new(),
            velocity: [0.0; 3],
            fog: None,
        }
    }

    /// `water_physics_test_sphere` for a point: inside every plane of an
    /// instance with an upward plane; the first instance wins where two
    /// overlap; an instance without an upward plane never holds a point;
    /// the settings follow the group's name, else the defaults. The
    /// controls: points above, beside and below disagree.
    #[test]
    fn water_volumes_test_points_as_water_physics_does() {
        let mut sides_only = box_volume([0.0, 0.0, 0.0], 50.0, None);
        sides_only.planes.retain(|p| p[2] <= 0.001);
        let volumes = WaterVolumes {
            instances: vec![sides_only, box_volume([0.0, 0.0, 0.0], 5.0, Some("pool")), box_volume([2.0, 0.0, 0.0], 5.0, Some("other"))],
            settings: vec![UnderwaterSetting { name: "pool".to_owned(), murkiness: 1.0, fog_color: [0.5, 0.25, 0.125] }],
            warnings: Vec::new(),
            murkiness_scale: None,
        };
        assert_eq!(volumes.test_point([0.0, 0.0, 0.0]), Some(1), "the first holding instance wins; the open one holds nothing");
        assert_eq!(volumes.test_point([6.0, 0.0, 0.0]), Some(2));
        assert_eq!(volumes.test_point([0.0, 0.0, 5.5]), None, "above the surface");
        assert_eq!(volumes.test_point([0.0, 6.0, 0.0]), None, "beside");
        assert_eq!(volumes.test_point([0.0, 0.0, -5.5]), None, "below");
        assert_eq!(volumes.test_point([0.0, 0.0, 5.0]), Some(1), "on the surface (distance 0 is not in front)");
        let pool = volumes.underwater([0.0, 0.0, 0.0]).unwrap();
        assert_eq!((pool.group.as_deref(), pool.murkiness, pool.fog_color), (Some("pool"), 1.0, [0.5, 0.25, 0.125]));
        let other = volumes.underwater([6.0, 0.0, 0.0]).unwrap();
        assert_eq!((other.murkiness, other.fog_color), (DEFAULT_UNDERWATER_MURKINESS, DEFAULT_UNDERWATER_FOG_COLOR));
    }

    /// The level view's camera under water flips water's cull to front
    /// faces (`_cull_mode_ccw`) and writes `k_is_camera_underwater`; out of
    /// the water both go back. Without a level view nothing is ever under
    /// water.
    #[test]
    fn the_camera_under_water_flips_the_cull_and_the_switch() {
        use super::super::transparents::gpu_test::ahead;
        use crate::app::model_preview::next::stages::plain;
        let inner: Arc<dyn MaterialPasses> =
            Arc::new(LayerMaterial::new(Arc::new(NamedTexture), VertexLayout::plain().id(), WATER_ENTRY, water_state(), plain::MATERIAL));
        let cull_and_switch = |center: [f32; 3], with_state: bool| {
            let state = Arc::new(Halo3LevelState::default());
            state.set_frame_view(ahead());
            let setup = WaterSetup {
                volumes: WaterVolumes { instances: vec![box_volume(center, 5.0, None)], ..WaterVolumes::default() },
                state: with_state.then_some(state),
                ..WaterSetup::default()
            };
            let material = WaterMaterial::new(Arc::clone(&inner), 0, false, Arc::new(WaterFrame::new(setup)));
            let cull = material.pass(WATER_ENTRY, VertexKind::World).unwrap().state.cull;
            let values = material.values(&ahead(), 0.0);
            let switch = values.iter().find(|(name, _)| *name == "k_is_camera_underwater").map(|(_, v)| v.clone());
            (cull, switch)
        };
        assert_eq!(cull_and_switch([0.0; 3], true), (CullKey::FRONT, Some(BlockValue::Int(1))));
        assert_eq!(cull_and_switch([0.0, 0.0, 100.0], true), (CullKey::BACK, Some(BlockValue::Int(0))));
        assert_eq!(cull_and_switch([0.0; 3], false).0, CullKey::BACK, "no level view: the cull stays");
    }

    /// The ripple window leads the camera: level and looking down +y it
    /// sits at 0.95 toward −y; looking straight down it is centred.
    #[test]
    fn the_ripple_window_leads_the_camera() {
        use super::super::transparents::gpu_test::ahead;
        let mut view = ahead();
        view.forward = [0.0, 1.0, 0.0];
        let c = ripple_buffer_center(&view);
        assert!(c[0].abs() < 1e-5 && (c[1] + 0.95).abs() < 1e-5, "{c:?}");
        view.forward = [0.0, 0.0, -1.0];
        assert_eq!(ripple_buffer_center(&view), [0.0, 0.0]);
    }

    /// Ripples: an event becomes a particle (`ripple_add`'s formulas), the
    /// window stays active for 299 ticks after the add and not at 300, a
    /// frame without events or with no game time adds nothing, the update
    /// ages by 0.03 a frame and drifts only with the drift flag, and the
    /// ring wraps after 2,048. The controls: the inactive cases.
    #[test]
    fn ripples_age_drift_and_gate_interaction_like_the_engine() {
        let definition = RippleDefinition {
            flags: 1,
            radius: 0.5,
            amplitude: 0.1,
            spread: 0.2,
            speed_bias: 1.0,
            duration_max: 2.0,
            duration_min: 1.0,
            ..RippleDefinition::default()
        };
        let event = InteractionEvent { position: [1.0, 2.0, 3.0], object_velocity: [0.0, 0.0, -2.0], water_velocity: [1.0, 0.0, 0.0] };
        let mut half = |lo: f32, hi: f32| (lo + hi) * 0.5;
        let mut state = RippleState::default();
        assert!(!state.is_active(0), "no ripple yet");
        assert_eq!(state.add(100, 0.0, &[(definition, event)], &mut half), 0, "no game time, no add");
        assert_eq!(state.add(100, 1.0 / 30.0, &[], &mut half), 0);
        assert!(!state.is_active(100));
        assert_eq!(state.add(100, 1.0 / 30.0, &[(definition, event)], &mut half), 1);
        assert!(state.is_active(100) && state.is_active(399));
        assert!(!state.is_active(400), "300 ticks later the water is calm");
        let p = state.particles[0];
        // Mid-range randoms: no offset, life_random 0.5, phase π.
        assert_eq!(p.position, [1.0, 2.0]);
        assert!((p.life - 1.25).abs() < 1e-6 && p.duration == p.life);
        assert_eq!(p.flow, [0.03, 0.0]);
        assert!(p.flag_drift && !p.flag_foam);
        // shock = (−0.03, 0, −0.06) normalized; impact = √((0.06 + |shock|)·25)
        let shock = (0.03f32 * 0.03 + 0.06 * 0.06).sqrt();
        let impact = ((0.06 + shock) * 25.0f32).sqrt();
        assert!((p.height - (1.0 * impact).min(2.0)).abs() < 1e-5, "{} vs {}", p.height, impact);
        assert!((p.shock[0] + 0.03 / shock).abs() < 1e-5);
        assert!((p.spread - (impact * 0.2 * 0.033).clamp(0.0, 0.03)).abs() < 1e-6);
        state.update(1.0 / 30.30303);
        let q = state.particles[0];
        assert!((q.life - (1.25 - 0.03)).abs() < 1e-5, "{}", q.life);
        assert!((q.position[0] - 1.03).abs() < 1e-5, "drifted by the flow");
        let mut still = RippleParticle { flag_drift: false, ..p };
        still.update(1.0);
        assert_eq!(still.position, p.position, "no drift flag, no drift");
        assert_eq!(state.particles[1], RippleParticle::DEAD, "the rest stay dead");
        let dead_before = state.particles[1];
        state.update(1.0 / 30.0);
        assert_eq!(state.particles[1], dead_before, "a dead particle does not age");
        // 2,048 more wrap round to slot 1.
        let batch = vec![(definition, event); MAXIMUM_NEW_INTERACTION_EVENTS + 10];
        let mut added = 0;
        while added < MAXIMUM_RIPPLE_PARTICLES {
            added += state.add(200, 1.0 / 30.0, &batch, &mut half);
        }
        assert_eq!(added, MAXIMUM_RIPPLE_PARTICLES, "128 a frame");
        assert!(state.particles.iter().all(|p| p.life > 0.0), "the ring is full");
        assert_eq!(state.bytes().len(), MAXIMUM_RIPPLE_PARTICLES * RIPPLE_PARTICLE_BYTES);
        assert_eq!(&p.bytes()[16..20], &p.life.to_le_bytes(), "life at 0x10");
        assert_eq!(&p.bytes()[84..88], &1i32.to_le_bytes(), "flag_drift at 0x54");
    }

    /// The setup's interaction needs a slope target and an active ripple:
    /// without either it is off (the engine's calm water).
    #[test]
    fn interaction_needs_an_active_ripple_and_a_slope_target() {
        let ripples = Arc::new(Mutex::new(RippleState::default()));
        let with = |slope: Option<TargetRef>| {
            WaterFrame::new(WaterSetup { ripples: Some(Arc::clone(&ripples)), ripple_slope: slope, ..WaterSetup::default() })
        };
        assert!(!with(Some(TargetRef::Frame(2))).interacting(1.0), "no ripple added");
        let definition = RippleDefinition { duration_max: 1.0, duration_min: 1.0, ..RippleDefinition::default() };
        ripples.lock().unwrap().add(30, 1.0 / 30.0, &[(definition, InteractionEvent::default())], &mut |lo, _| lo);
        assert!(with(Some(TargetRef::Frame(2))).interacting(1.0), "tick 30, just added");
        assert!(!with(None).interacting(1.0), "no slope target to read");
        assert!(!with(Some(TargetRef::Frame(2))).interacting(11.0), "11 s on: calm again");
    }

    /// The activity window counts MCC's 60 ticks a second (`game_ticks`):
    /// a ripple added at 1 s keeps the water interacting through 5.98 s and
    /// not at 6 s (300 ticks). Control: at the old 30 a second it would
    /// still interact at 8 s.
    #[test]
    fn the_ripple_window_is_300_ticks_at_60_a_second() {
        assert_eq!(GAME_TICK_RATE, 60.0);
        assert_eq!(game_ticks(1.0), 60);
        assert_eq!(game_ticks(0.999), 59);
        let ripples = Arc::new(Mutex::new(RippleState::default()));
        let frame = WaterFrame::new(WaterSetup { ripples: Some(Arc::clone(&ripples)), ripple_slope: Some(TargetRef::Frame(2)), ..WaterSetup::default() });
        let definition = RippleDefinition { duration_max: 1.0, duration_min: 1.0, ..RippleDefinition::default() };
        ripples.lock().unwrap().add(game_ticks(1.0), 1.0 / 60.0, &[(definition, InteractionEvent::default())], &mut |lo, _| lo);
        assert!(frame.interacting(1.0) && frame.interacting(5.98), "within 300 ticks");
        assert!(!frame.interacting(6.0), "300 ticks (5 s) on: calm");
        assert!(!frame.interacting(8.0));
        // Control: counted at 30 a second, tick 30 → 240 is inside the window.
        let old = |seconds: f32| (seconds * 30.0).floor() as i64;
        assert!(ripples.lock().unwrap().is_active(old(8.0)) , "the old count held it 10 s");
    }

    /// Jungle's designs read: water instances with planes and group names,
    /// and the skya's underwater settings, which name groups. A point just
    /// under each instance's debug triangles' centroid is in that instance
    /// (or an earlier overlapping one); the control lifts it 200 units and
    /// it is not in that instance.
    #[test]
    fn jungle_water_volumes_hold_their_surfaces() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/010_jungle/010_jungle.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let volumes = water_volumes_read(&mut provider, "levels\\solo\\010_jungle\\010_jungle", None);
        let named = volumes.instances.iter().filter(|v| v.group.is_some()).count();
        let (mut probed, mut inside, mut own, mut matched) = (0usize, 0usize, 0usize, 0usize);
        for (index, volume) in volumes.instances.iter().enumerate() {
            if volume.debug_points.is_empty() {
                continue;
            }
            probed += 1;
            let n = volume.debug_points.len() as f32;
            let c: [f32; 3] = std::array::from_fn(|k| volume.debug_points.iter().map(|p| p[k]).sum::<f32>() / n);
            let probe = [c[0], c[1], c[2] - 0.05];
            let Some(found) = volumes.underwater(probe) else { continue };
            inside += 1;
            own += usize::from(found.volume == index);
            matched += usize::from(volumes.settings.iter().any(|s| Some(&s.name) == found.group.as_ref() && s.murkiness == found.murkiness));
            assert_ne!(volumes.test_point([c[0], c[1], c[2] + 200.0]), Some(index), "instance {index} holds a point 200 units up");
        }
        println!(
            "010_jungle water: {} instances ({named} named), {} settings, {probed} probed, {inside} inside, {own} in their own, {matched} with their setting; warnings {:?}",
            volumes.instances.len(),
            volumes.settings.len(),
            volumes.warnings
        );
        assert!(volumes.warnings.is_empty(), "{:?}", volumes.warnings);
        assert!(named > 0 && !volumes.settings.is_empty(), "jungle has named water groups and underwater settings");
        assert!(probed > 0 && inside > 0 && own > 0, "a surface's own centroid is under water");
        assert!(matched > 0, "a group finds its skya setting");
    }

    /// A kit `render_water_ripple` reads: a radius, an amplitude and an
    /// ordered duration range.
    #[test]
    fn a_kit_ripple_definition_reads() {
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::core::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("fx/water/default_small.render_water_ripple");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let definition = RippleDefinition::load(&mut provider, "fx\\water\\default_small").unwrap();
        println!("default_small ripple: {definition:?}");
        assert!(definition.radius > 0.0 && definition.amplitude > 0.0, "{definition:?}");
        assert!(definition.duration_max >= definition.duration_min && definition.duration_max > 0.0, "{definition:?}");
        assert!(RippleDefinition::load(&mut provider, "fx\\water\\no_such_ripple").is_err());
    }

    /// With the camera inside a water volume the underwater fog (the kit's
    /// `water_ripple` `shadow_apply`, translated) turns the picture to the
    /// setting's fog colour: a green box 7 units off under murkiness 0.8
    /// keeps 0.3 % of itself. The control, the volume 100 units up: the
    /// fog's pass is withheld and the box stays green.
    #[test]
    fn the_camera_under_water_fogs_the_picture() {
        use super::super::transparents::gpu_test::{ahead, boxed, clear_stage, dominant, draw, encode_stage, gpu, placed, setup};
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::next::stages::desc::{FrameDesc, TargetDesc};
        use crate::app::model_preview::next::stages::plain::{self, PlainMaterial};
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let Some(gpu) = gpu() else { return };
        let source = kit_source_at(&root, GameId::Halo3);
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets {
            albedo: vec![TargetRef::Frame(1)],
            lit: vec![TargetRef::Hdr, TargetRef::Frame(1)],
            depth: TargetRef::Depth,
            scene_copy: TargetRef::Frame(0),
        };
        let mut run = |center: [f32; 3]| {
            let state = Arc::new(Halo3LevelState::default());
            state.set_frame_view(ahead());
            let volumes = WaterVolumes {
                instances: vec![box_volume(center, 5.0, Some("pool"))],
                settings: vec![UnderwaterSetting { name: "pool".to_owned(), murkiness: 0.8, fog_color: [1.0, 0.0, 0.0] }],
                warnings: Vec::new(),
                murkiness_scale: None,
            };
            let frame = Arc::new(WaterFrame::new(WaterSetup { volumes, state: Some(state), ..WaterSetup::default() }));
            let mut shaders = Halo3Shaders::new(&source);
            let mut scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])) }],
                meshes: vec![boxed(MaterialId(0), 1.0)],
                ..Scene::default()
            };
            scene.instances.push(placed(0, [7.0, 0.0, 0.0], DrawableTags::STRUCTURE));
            underwater_fog(&mut scene, &mut shaders, &frame, &targets).expect("the fog translates");
            let lit = StageDesc {
                name: "opaque world",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit[..1]),
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: plain::MATERIAL,
                ..StageDesc::default()
            };
            let mut stages = vec![clear_stage(vec![TargetRef::Hdr]), lit];
            stages.extend(water_stages_with(&targets, true).into_iter().map(|s| s.stage));
            stages.push(encode_stage());
            let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
            let desc = FrameDesc { targets: vec![target("w5 scene copy"), target("w5 dark")], stages, ..FrameDesc::default() };
            draw(&gpu, &mut caches, &scene, &desc, &out)
        };
        let (fogged, stats) = run([0.0; 3]);
        let (clear, control) = run([0.0, 0.0, 100.0]);
        let pixels = fogged.len() / 4;
        println!(
            "underwater: red {} green {} of {pixels}; out of the water: red {} green {}; draws {} vs {}; errors {:?}",
            dominant(&fogged, 0),
            dominant(&fogged, 1),
            dominant(&clear, 0),
            dominant(&clear, 1),
            stats.draws,
            control.draws,
            stats.errors
        );
        assert!(stats.errors.is_empty() && control.errors.is_empty(), "{:?} {:?}", stats.errors, control.errors);
        assert!(dominant(&clear, 1) > 200 && dominant(&clear, 0) == 0, "out of the water the box is green");
        assert!(dominant(&fogged, 1) == 0, "under water no green survives");
        assert!(dominant(&fogged, 0) > pixels / 2, "under water the picture is the fog's red");
        assert!(stats.draws > control.draws, "the fog draws only under water");
    }

    /// Reach's underwater fog as `reach_compose` wires it: the kit's explicit
    /// 58 (`water\water_ripple` `shadow_apply`, translated by `ReachShaders`)
    /// through `reach_underwater_fog` and Reach's water stages, the lit
    /// targets Reach's one (`reach_layer_targets`). With the camera in the
    /// volume a green box 7 units off under murkiness 0.8 keeps 0.27 % of
    /// itself (Reach halves the transparence: `0.5 · saturate(1 − fog)`), the
    /// rest the fog colour times `g_exposure.r`, so no green survives and
    /// red leads. The must-fail control: the volume 100 units up, the fog's
    /// pass withheld, the box stays green and the fog draws nothing. (Here,
    /// not in `reach::water`, for Halo 3's GPU test helpers.)
    #[test]
    fn the_reach_camera_under_water_fogs_the_picture() {
        use super::super::transparents::gpu_test::{ahead, boxed, clear_stage, dominant, draw, encode_stage, gpu, placed, setup};
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::next::games::reach::shaders::{ReachExplicit, ReachShaders};
        use crate::app::model_preview::next::games::reach::water::{reach_underwater_fog, reach_water_stages_with};
        use crate::app::model_preview::next::stages::desc::{FrameDesc, TargetDesc};
        use crate::app::model_preview::next::stages::plain::{self, PlainMaterial};
        use crate::core::game::GameId;
        use crate::core::hlsl::emit::Stage;
        let Some(root) = kit_root(GameId::HaloReach) else { return };
        let Some(gpu) = gpu() else { return };
        let source = kit_source_at(&root, GameId::HaloReach);
        let mut shaders = ReachShaders::new(&source);
        let pass = shaders.explicit(ReachExplicit::WaterRipple("shadow_apply"), &[]).unwrap_or_else(|error| panic!("Reach's underwater fog translates: {error}"));
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(1)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(0) };
        let mut run = |center: [f32; 3]| {
            let state = Arc::new(Halo3LevelState::default());
            state.set_frame_view(ahead());
            let volumes = WaterVolumes {
                instances: vec![box_volume(center, 5.0, Some("pool"))],
                settings: vec![UnderwaterSetting { name: "pool".to_owned(), murkiness: 0.8, fog_color: [1.0, 0.0, 0.0] }],
                warnings: Vec::new(),
                murkiness_scale: None,
            };
            let frame = Arc::new(WaterFrame::new(WaterSetup { volumes, state: Some(Arc::clone(&state)), ..WaterSetup::default() }));
            let stage = |id| shaders.stage(id).map(|s| (Arc::clone(&s.source), s.stage == Stage::Pixel));
            let fog = reach_underwater_fog(&pass, stage, Some(state), &targets).expect("the fog's material");
            let mut scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])) }],
                meshes: vec![boxed(MaterialId(0), 1.0)],
                ..Scene::default()
            };
            scene.instances.push(placed(0, [7.0, 0.0, 0.0], DrawableTags::STRUCTURE));
            push_underwater_fog(&mut scene, fog, &frame);
            let lit = StageDesc {
                name: "opaque world",
                kind: StageKind::Draw,
                targets: targets.set(&targets.lit),
                select: Select { tags: DrawableTags::STRUCTURE, pass: PassFilter::All },
                entry: plain::MATERIAL,
                ..StageDesc::default()
            };
            let mut stages = vec![clear_stage(vec![TargetRef::Hdr]), lit];
            stages.extend(reach_water_stages_with(&targets, true).into_iter().map(|s| s.stage));
            stages.push(encode_stage());
            let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
            let desc = FrameDesc { targets: vec![target("reach scene copy"), target("reach unused")], stages, ..FrameDesc::default() };
            draw(&gpu, &mut caches, &scene, &desc, &out)
        };
        let (fogged, stats) = run([0.0; 3]);
        let (clear, control) = run([0.0, 0.0, 100.0]);
        let pixels = fogged.len() / 4;
        let red_leads = fogged.chunks(4).filter(|p| p[0] > p[1].saturating_add(16) && p[0] > p[2].saturating_add(16)).count();
        println!(
            "reach underwater: red leads in {red_leads}, green {} of {pixels}; out of the water: green {}; draws {} vs {}; errors {:?}",
            dominant(&fogged, 1),
            dominant(&clear, 1),
            stats.draws,
            control.draws,
            stats.errors
        );
        assert!(stats.errors.is_empty() && control.errors.is_empty(), "{:?} {:?}", stats.errors, control.errors);
        assert!(dominant(&clear, 1) > 200 && dominant(&clear, 0) == 0, "out of the water the box is green");
        assert!(dominant(&fogged, 1) == 0, "under water no green survives");
        assert!(red_leads > pixels / 2, "under water the picture is the fog's red");
        assert!(stats.draws > control.draws, "the fog draws only under water");
    }

    /// A [`NamedTexture`] pass whose interface carries a block of these members.
    struct WithBlock(Vec<UniformMember>);

    impl MaterialPasses for WithBlock {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            let pass = NamedTexture.pass(entry, vertex)?;
            Some(PassRef { interface: Some(Arc::new(interface_with(self.0.clone(), 16))), ..pass })
        }
    }

    /// The patch is drawn where the pass carries the switch, and the
    /// switches follow the game: Reach never tessellates. The controls: a
    /// block without the switch, and no block, read as flat.
    #[test]
    fn tessellation_follows_the_pass_and_the_game() {
        use crate::app::model_preview::next::stages::plain;
        let layer = |inner: Arc<dyn MaterialPasses>| LayerMaterial::new(inner, water_layout().id(), WATER_ENTRY, water_state(), plain::MATERIAL);
        assert!(can_displace(&layer(Arc::new(WithBlock(vec![member("k_is_water_tessellated", ValueType::Int, 0)])))));
        assert!(!can_displace(&layer(Arc::new(WithBlock(vec![member("k_is_lightmap_exist", ValueType::Int, 0)])))));
        assert!(!can_displace(&layer(Arc::new(NamedTexture))));
        use blam_tags::game::GameId;
        assert!(WaterSwitches::for_game(GameId::Halo3).tessellation && WaterSwitches::for_game(GameId::Halo3Odst).tessellation);
        assert!(!WaterSwitches::for_game(GameId::HaloReach).tessellation);
        assert!(WaterSwitches::for_game(GameId::HaloReach).interaction);
    }

    /// The per-instance stream is the expansion's triangle data: each
    /// 228-byte element is the first 228 bytes of each of its triangle's
    /// expanded vertices (whose last 12 are `bc`), and its layout is the
    /// expansion's without `bc` at the same locations and offsets; the
    /// patch layout carries `bc` alone, at the expansion's location. A part's
    /// mesh shares the patch's arrays, draws its triangles as GPU instances
    /// and names the instanced layout id. The controls: the bare patch
    /// layout's id is not the instanced one (a pass naming it draws nothing),
    /// and the flat patch's corners interpolate to the triangle's corners in
    /// order (a reversed `bc` would not).
    #[test]
    fn instances_carry_the_expanded_triangles_beside_a_shared_patch() {
        let (mesh, water) = mesh();
        let instances = pack_water_part_instances(&mesh, 0, &water).unwrap();
        let expanded = pack_water_part(&mesh, 0, &water).unwrap();
        let (triangle, vertex) = (WATER_TRIANGLE_BYTES as usize, WATER_VERTEX_BYTES as usize);
        assert_eq!(instances.len(), 2 * triangle);
        for t in 0..2 {
            for k in 0..3 {
                assert_eq!(&expanded[(3 * t + k) * vertex..][..triangle], &instances[t * triangle..][..triangle], "triangle {t} vertex {k}");
            }
        }
        let full = water_layout();
        let instance = water_instance_layout();
        let patch = water_patch_layout();
        assert_eq!(instance.attributes.len() + patch.attributes.len(), full.attributes.len());
        assert!(instance.attributes.iter().all(|a| full.attributes.contains(a)));
        assert_eq!(patch.attributes[0].location, full.attributes.iter().find(|a| a.offset == WATER_TRIANGLE_BYTES).unwrap().location, "bc at TEXCOORD2");
        let shared = WaterPatchMesh::engine();
        let a = shared.mesh(instances.clone(), MaterialId(0), 0.0);
        let b = shared.mesh(instances, MaterialId(0), 6.0);
        assert!(Arc::ptr_eq(&a.vertices, &b.vertices) && Arc::ptr_eq(&a.indices, &b.indices), "one patch for every part");
        assert_eq!((a.vertices.len(), a.indices.len(), a.parts[0].index_count), (PATCH_VERTICES * 12, PATCH_INDICES, PATCH_INDICES as u32));
        assert_eq!(a.stream_instances(), Some(2));
        assert_eq!(a.layout_id(), water_instanced_layout_id());
        assert_ne!(patch.id(), water_instanced_layout_id(), "control: the bare patch layout");
        assert_eq!((a.bounds.min, a.bounds.max), ([0.0, 0.0, 0.0], [1.0, 1.0, 0.5]));
        assert_eq!((b.bounds.min[2], b.bounds.max[2]), (-6.0, 6.5), "padded by the displacement's reach");
        let flat = WaterPatchMesh::flat();
        let floats: Vec<f32> = flat.vertices.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let corners = triangle_corners(&expanded[..triangle]);
        for k in 0..3 {
            let bc = &floats[3 * k..3 * k + 3];
            let p: [f32; 3] = std::array::from_fn(|n| corners[0][n] * bc[2] + corners[1][n] * bc[1] + corners[2][n] * bc[0]);
            assert_eq!(p, corners[k], "flat corner {k}");
            let reversed: [f32; 3] = std::array::from_fn(|n| corners[0][n] * bc[0] + corners[1][n] * bc[1] + corners[2][n] * bc[2]);
            if k != 1 {
                assert_ne!(reversed, corners[k], "control: reversed bc moves corner {k}");
            }
        }
        assert_eq!(&*flat.indices, &[0, 1, 2]);
    }

    /// Riverworld's water drawn with its translated passes: instanced (the
    /// shared patch and a per-instance stream per part, what every frame
    /// draws) and expanded on the CPU ([`WaterSetup::expanded`]) give the
    /// same picture from a camera framing the first part, from above or
    /// below (whichever shows it). Prints both layers' bytes. The must-fail
    /// control: the frame without the water draw differs (the water is in
    /// view, so agreement is not two empty pictures).
    #[test]
    fn riverworld_water_draws_the_same_instanced_and_expanded() {
        use super::super::level_frame::Halo3LayerMaterials;
        use super::super::transparents::gpu_test::{SIZE, clear_stage, encode_stage, gpu, setup};
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::gpu::{read_back_rgba8, with_error_scope};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::scene::cull::cull;
        use crate::app::model_preview::next::stages::desc::{ClearValues, FrameDesc, TargetDesc};
        use crate::app::model_preview::next::stages::executor::run_frame;
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = gpu() else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: "levels\\multi\\riverworld\\riverworld".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let mut provider = SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let inputs = water_inputs_load(&mut provider, &loaded.level);
        let source = kit_source_at(&root, GameId::Halo3);
        let state = Arc::new(Halo3LevelState::default());
        // The level frame's own places: the layer materials bind a pass's
        // frame textures by name at the level frame's targets
        // (`level_frame::frame_texture_named`: `scene_ldr_texture` at
        // `SCENE_COPY`, Frame(6)), so the copy must land there.
        use super::super::level_frame::{ALBEDO_TARGET, NORMAL_TARGET, SCENE_COPY};
        let targets = LayerTargets { albedo: vec![ALBEDO_TARGET, NORMAL_TARGET], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: SCENE_COPY };
        let build = |expanded: bool| {
            let mut materials = Halo3LayerMaterials::new(&source, &definitions, Arc::clone(&state));
            let setup = WaterSetup { switches: WaterSwitches::for_game(GameId::Halo3), expanded, ..WaterSetup::default() };
            let mut scene = Scene::default();
            let out = halo3_water_with(&mut scene, &loaded.level, &inputs, &mut materials, &targets, &Arc::new(WaterFrame::new(setup)));
            (scene, out)
        };
        let (instanced, instanced_out) = build(false);
        let (expanded, expanded_out) = build(true);
        let materials = instanced.materials.len();
        println!(
            "riverworld water: {} parts; instanced {} bytes, expanded {} bytes; {materials} materials; notes {:?}",
            instanced_out.instances,
            instanced_out.bytes,
            expanded_out.bytes,
            instanced_out.notes.iter().take(3).collect::<Vec<_>>()
        );
        assert!(instanced_out.instances > 0 && instanced_out.instances == expanded_out.instances, "the same parts either way");
        // Flat parts expand to 720 bytes a triangle, patched ones to 32,640;
        // instanced, either is 228.
        assert!(instanced_out.bytes * 3 < expanded_out.bytes, "instancing must cut the bytes");
        let (out, mut caches) = setup(&gpu);
        // The level frame's seven targets in its formats (`level_frame`'s
        // `frame_targets`): the scene copy the HDR target's `Rgba16Float`,
        // seventh.
        let frame_targets = || {
            use wgpu::TextureFormat as F;
            let target = |name, format| TargetDesc { name, format, size: None };
            vec![
                target("water albedo", F::Rgba8Unorm),
                target("water normal", F::Rgb10a2Unorm),
                target("water dark", F::Bgra8Unorm),
                target("water bloom source", F::Rgba32Float),
                target("water bloom a", F::Rgba8UnormSrgb),
                target("water bloom b", F::Bgra8UnormSrgb),
                target("water scene copy", F::Rgba16Float),
            ]
        };
        let frame = |water: bool| {
            // A grey-blue scene (not black), so the copy the water refracts
            // and tints has something to change.
            let mut clear = clear_stage(vec![TargetRef::Hdr]);
            clear.clear = clear.clear.map(|c| ClearValues { color: Some([0.2, 0.3, 0.4, 1.0]), ..c });
            let mut stages = vec![clear];
            stages.extend(water_stages(&targets).into_iter().map(|s| s.stage).filter(|s| water || !matches!(s.kind, StageKind::Draw)));
            stages.push(encode_stage());
            let descs = frame_targets();
            assert_eq!(descs.len() as u32, SCENE_COPY.index() - TargetRef::Frame(0).index() + 1, "the scene copy is the last target");
            FrameDesc { targets: descs, stages, ..FrameDesc::default() }
        };
        let mut draw = |scene: &Scene, frame: &FrameDesc, view: &View| {
            let vis = cull(scene, view, None);
            for _ in 0..200 {
                let stats = with_error_scope(&gpu, || {
                    let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                    let stats = run_frame(&gpu, frame, scene, &vis, &mut caches, view, &mut enc, &out);
                    gpu.queue.submit([enc.finish()]);
                    stats
                })
                .unwrap_or_else(|error| panic!("wgpu refused the frame: {error}"));
                if stats.draws_waiting == 0 {
                    gpu.wait_idle();
                    assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
                    return (read_back_rgba8(&gpu, &out.ldr), stats);
                }
                caches.pipelines.wait_idle();
            }
            panic!("pipelines never finished");
        };
        let differing = |a: &[u8], b: &[u8], tol: u8| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > tol)).count();
        let bounds = instanced.meshes[0].desc.bounds;
        let centre = bounds.center();
        let reach = bounds.radius().max(1.0) * 1.5;
        let mut shown = None;
        for pitch in [-0.9f32, 0.9] {
            let (sp, cp) = pitch.sin_cos();
            let look = [cp, 0.0, sp];
            let position: [f32; 3] = std::array::from_fn(|k| centre[k] - look[k] * reach);
            let camera = FreeCamera { position: blam_tags::math::RealPoint3d { x: position[0], y: position[1], z: position[2] }, yaw: 0.0, pitch, fov_y: 1.2, speed: 1.0 };
            let view = camera.view(SIZE);
            let (with_water, stats) = draw(&instanced, &frame(true), &view);
            let (without, _) = draw(&instanced, &frame(false), &view);
            let water = differing(&with_water, &without, 2);
            println!("  pitch {pitch}: {} draws, {} triangles, {water} px of water; errors {:?}", stats.draws, stats.triangles, stats.errors);
            if water > 100 {
                shown = Some((view, with_water, stats));
                break;
            }
        }
        let (view, with_instanced, stats) = shown.expect("the control: the first part's water shows from above or below");
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        let (with_expanded, expanded_stats) = draw(&expanded, &frame(true), &view);
        let apart = differing(&with_instanced, &with_expanded, 2);
        println!("  instanced vs expanded: {apart} px differ; triangles {} vs {}", stats.triangles, expanded_stats.triangles);
        assert_eq!(stats.triangles, expanded_stats.triangles, "the same triangles drawn");
        assert_eq!(apart, 0, "instanced water draws the expanded picture");
    }

    /// The ripple passes as `animate_water` runs them: apply into the height
    /// surface (cleared first, no depth, additive, z and cull off), then
    /// slope into the slope surface (opaque), both selecting the water's
    /// screen drawables; the surfaces are 800², `R16G16_FLOAT` and RGBA8.
    /// The apply mesh draws 8,192 GPU instances of the strip through a
    /// stream of no attributes, and names that layout (the control: the
    /// bare strip's id is another). The storage ring puts each particle's
    /// 116 bytes at a 120-byte step, the gaps zero.
    #[test]
    fn ripple_passes_follow_animate_water() {
        let stages = ripple_stages(TargetRef::Frame(4), TargetRef::Frame(5));
        assert_eq!(stages.iter().map(|s| s.stage.entry).collect::<Vec<_>>(), vec![RIPPLE_APPLY_ENTRY, RIPPLE_SLOPE_ENTRY]);
        assert_eq!((stages[0].stage.targets.color.clone(), stages[0].stage.targets.depth), (vec![TargetRef::Frame(4)], None));
        assert_eq!(stages[0].stage.clear.and_then(|c| c.color), Some([0.0; 4]), "ripple_apply clears the height first");
        assert_eq!((stages[1].stage.targets.color.clone(), stages[1].stage.clear), (vec![TargetRef::Frame(5)], None));
        let (apply, slope) = (ripple_apply_state(), ripple_slope_state());
        assert_eq!((apply.cull, apply.depth_write, apply.depth_compare), (CullKey::NONE, false, CompareKey::new(wgpu::CompareFunction::Always)));
        assert_ne!(apply.blend[0], slope.blend[0], "apply adds, slope replaces");
        assert_eq!(slope.blend[0], PassState::default().blend[0]);
        let [height, slope_target] = ripple_target_descs();
        assert_eq!((height.format, height.size, slope_target.format, slope_target.size), (wgpu::TextureFormat::Rg16Float, Some([800, 800]), wgpu::TextureFormat::Rgba8Unorm, Some([800, 800])));
        let mesh = ripple_apply_mesh(MaterialId(0));
        assert_eq!(mesh.stream_instances(), Some(RIPPLE_APPLY_INSTANCES));
        assert_eq!(mesh.layout_id(), ripple_apply_layout_id());
        assert_ne!(screen_strip_layout().id(), ripple_apply_layout_id(), "control: the strip alone");
        assert_eq!(screen_strip(MaterialId(0)).stream_instances(), None, "the slope draws one instance per record");
        let mut ring = RippleState::default();
        ring.particles[1].life = 7.0;
        ring.particles[1].func_foam = 3;
        ring.particles[2].flag_foam = true;
        let bytes = ripple_storage_bytes(&ring);
        assert_eq!(RIPPLE_STORAGE_STRIDE, 116, "29 words, packed as the translator's loader reads them");
        assert_eq!(bytes.len(), MAXIMUM_RIPPLE_PARTICLES * RIPPLE_STORAGE_STRIDE);
        assert_eq!(&bytes[RIPPLE_STORAGE_STRIDE..RIPPLE_STORAGE_STRIDE + RIPPLE_PARTICLE_BYTES], &ring.particles[1].bytes()[..]);
        assert_eq!(f32_at(&bytes[RIPPLE_STORAGE_STRIDE..], 4), 7.0, "life at byte 16");
        // `flag_foam` is word 23 (21 floats, then drift, pendulum, foam), a
        // whole word holding 1.
        assert_eq!(&bytes[2 * RIPPLE_STORAGE_STRIDE + 4 * 23..][..4], &1u32.to_le_bytes(), "flag_foam's word, straight after particle 1");
        assert_ne!(&bytes[..RIPPLE_PARTICLE_BYTES], &bytes[RIPPLE_STORAGE_STRIDE..RIPPLE_STORAGE_STRIDE + RIPPLE_PARTICLE_BYTES], "control: particles differ");
    }

    /// The kit's `ripple_slope` (`water_ripple` `dynamic_light`) drawn by
    /// its translated pass reads the height surface and writes the slope
    /// surface as the source says: a flat height `h` (red) with foam `f`
    /// (green) gives `((h + 1) / 2, 0.5, 0.5, f)` at the centre. The control:
    /// another height gives another red. Prints whether `ripple_apply`
    /// translated (its pass is added only then).
    #[test]
    fn the_kit_ripple_slope_reads_the_height_surface() {
        use super::super::transparents::gpu_test::{draw, gpu, setup};
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::next::gpu::read_back_rgba8;
        use crate::app::model_preview::next::stages::desc::{ClearValues, FrameDesc, TargetSet};
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::Halo3) else { return };
        let Some(gpu) = gpu() else { return };
        let source = kit_source_at(&root, GameId::Halo3);
        let (out, mut caches) = setup(&gpu);
        let frame = Arc::new(WaterFrame::new(WaterSetup::default()));
        let mut shaders = Halo3Shaders::new(&source);
        let mut scene = Scene::default();
        let (stages, notes) = ripple_passes(&mut scene, &mut shaders, &frame, TargetRef::Frame(0), None);
        println!("ripple passes: {} drawables; notes {notes:?}", scene.instances.len());
        assert!(!notes.iter().any(|n| n.starts_with("ripple slope")), "the slope translates: {notes:?}");
        use crate::app::model_preview::next::cache::shaders::StageSource;
        let glsl = |stage: &ShaderStage| match &stage.source {
            StageSource::Glsl { source, fragment } => Some((Arc::clone(source), *fragment)),
            _ => None,
        };
        // `ripple_apply`, where it translates, reads the ring at the stride
        // `ripple_storage_bytes` writes: its loader steps 29 words a
        // particle. The control: not the 30 words a std430 struct of 116
        // bytes aligned to 8 would take.
        if !notes.iter().any(|n| n.starts_with("ripple apply")) {
            let apply = stages.iter().filter_map(glsl).find(|(_, fragment)| !fragment).map(|(source, _)| source).expect("the apply's vertex stage");
            let words = RIPPLE_STORAGE_STRIDE / 4;
            assert!(apply.contains(&format!("int w = i * {words};")), "ripple_apply's loader steps another stride than {words} words");
            assert!(!apply.contains(&format!("int w = i * {};", words + 1)), "control: not std430's 30");
        }
        // The slope's stages are the last two `ripple_passes` returns.
        let slope_pixel = stages.iter().rev().filter_map(glsl).find(|(_, fragment)| *fragment).map(|(source, _)| source).expect("the slope's pixel stage");
        let mut run = |h: f32, foam: f32| {
            let clear = StageDesc {
                name: "height",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![TargetRef::Frame(0)], depth: None, inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([f64::from(h), f64::from(foam), 0.0, 0.0]), depth: None, stencil: None }),
                ..StageDesc::default()
            };
            let slope = ripple_stages(TargetRef::Frame(0), TargetRef::Frame(1)).remove(1).stage;
            let desc = FrameDesc { targets: ripple_target_descs().to_vec(), stages: vec![clear, slope], ..FrameDesc::default() };
            let (_, stats) = draw(&gpu, &mut caches, &scene, &desc, &out);
            let target = caches.meshes.frame.target_nth(&gpu, wgpu::TextureFormat::Rgba8Unorm, [RIPPLE_BUFFER_SIZE; 2], 0);
            let picture = read_back_rgba8(&gpu, &target);
            let at = ((400 * RIPPLE_BUFFER_SIZE + 400) * 4) as usize;
            // Diagnostics: how much of the surface the strip wrote, and the
            // height surface the clear made (half floats, red and green).
            let written = picture.as_chunks::<4>().0.iter().filter(|p| p.iter().any(|&b| b != 0)).count();
            let height = caches.meshes.frame.target_nth(&gpu, wgpu::TextureFormat::Rg16Float, [RIPPLE_BUFFER_SIZE; 2], 0);
            let height = crate::app::model_preview::next::gpu::readback::read_back(&gpu, &height.texture, wgpu::TextureAspect::All, 0, 0);
            let half = |k: usize| crate::app::model_preview::next::gpu::readback::half_to_f32(u16::from_le_bytes([height[k], height[k + 1]]));
            let centre = ((400 * RIPPLE_BUFFER_SIZE + 400) * 4) as usize;
            println!("  h {h}: {written} of {} slope pixels written; height at the centre {:?}", picture.len() / 4, [half(centre), half(centre + 2)]);
            (<[u8; 4]>::try_from(&picture[at..at + 4]).unwrap(), stats)
        };
        let (high, stats) = run(0.6, 0.25);
        let (flat, _) = run(0.0, 0.25);
        println!("slope at the centre: h 0.6 -> {high:?}, h 0 -> {flat:?}; {} draws, errors {:?}", stats.draws, stats.errors);
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
        let near = |a: u8, b: u8| a.abs_diff(b) <= 3;
        assert!(
            near(high[0], 204) && near(high[1], 128) && near(high[2], 128) && near(high[3], 64),
            "(h + 1) / 2, flat slope, foam: {high:?}; the slope's translated pixel stage:\n{slope_pixel}"
        );
        assert!(near(flat[0], 128), "control: another height, another red: {flat:?}");
    }
}

/// Whole-level water checks (kit H3, GPU).
#[cfg(test)]
pub(crate) mod level_tests {
    use super::*;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, engine_point, scene_at, visible_level};
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::app::model_preview::next::scene::{MaterialId, PartKind};
    use crate::app::model_preview::next::stages::{FrameDesc, run_frame};
    use crate::core::game::GameId;
    use blam_sim::visibility::visibility_collection::CameraClusterState;

    /// Values a test writes over every water draw's block, before the
    /// renderer's own (the first named wins).
    pub(crate) static OVERRIDES: Mutex<Vec<(&'static str, BlockValue)>> = Mutex::new(Vec::new());

    /// Draw the method's pixel stage as translated (the control for
    /// [`uniform_depth_test`]).
    pub(crate) static RAW_PIXEL_STAGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    const SIZE: [u32; 2] = [1280, 720];

    fn load(scenario: &str, file: &str) -> Option<std::sync::Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let path = tags.join(file);
        if !path.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &path);
            return None;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("the level loads"))
    }

    fn camera(loaded: &LoadedLevel, p: [f32; 3], yaw: f32, pitch: f32) -> FreeCamera {
        FreeCamera { position: engine_point(p), yaw, pitch, ..loaded.start_camera() }
    }

    /// `scene` drawn by `frame` from `camera` as the level view culls (the
    /// camera's PVS), upright RGBA rows.
    fn shoot(loaded: &LoadedLevel, frame: &FrameDesc, scene: &Scene, gpu: &Gpu, caches: &mut ResourceCaches, camera: &FreeCamera, time: f32) -> Vec<[u8; 4]> {
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, camera, SIZE, false, &mut walk);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(time));
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let row = SIZE[0] as usize * 4;
        let upright: Vec<u8> = last.chunks_exact(row).rev().flatten().copied().collect();
        upright.as_chunks::<4>().0.to_vec()
    }

    fn save(pixels: &[[u8; 4]], name: &str) {
        if let Ok(dir) = std::env::var("BABOON_WATER_SHOTS") {
            let bytes: Vec<u8> = pixels.iter().flatten().copied().collect();
            let path = std::path::Path::new(&dir).join(name);
            image::RgbaImage::from_raw(SIZE[0], SIZE[1], bytes).expect("a whole picture").save(&path).expect("the PNG saves");
            println!("  wrote {}", path.display());
        }
    }

    fn differing(a: &[[u8; 4]], b: &[[u8; 4]], threshold: u8) -> usize {
        a.iter().zip(b).filter(|(x, y)| (0..3).any(|c| x[c].abs_diff(y[c]) > threshold)).count()
    }

    /// s3d_edge's stream is no water part: it is instanced geometry
    /// (`edge_canyon_lake`, mesh 14 part 2) drawn with an alpha-blended
    /// `shader` (`edge_water`, blend mode 3). The game sends it to the
    /// transparents by its method (`get_is_transparent`), so the level has
    /// no water layer, and the surface shows from the user's camera.
    #[test]
    fn s3d_edge_stream_draws_as_a_transparent() {
        let Some(loaded) = load("levels\\multi\\s3d_edge\\s3d_edge", "levels/multi/s3d_edge/s3d_edge.scenario") else { return };
        let scene = &loaded.scene.scene;
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level dresses");
        let stream: Vec<MaterialId> = halo3
            .material_origin
            .iter()
            .enumerate()
            .filter(|(_, (bsp, local))| {
                let b = loaded.level.bsps.iter().find(|b| b.index == *bsp);
                b.and_then(|b| b.structure.materials.get(usize::from(*local))).is_some_and(|m| m.path.eq_ignore_ascii_case("levels\\multi\\s3d_edge\\shaders\\edge_water"))
            })
            .map(|(m, _)| MaterialId(m as u32))
            .collect();
        assert!(!stream.is_empty(), "s3d_edge's structure names edge_water");
        assert!(loaded.level.bsps.iter().all(|b| b.structure.water.is_empty()), "s3d_edge has no water parts (no water layer)");
        assert_eq!(scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::WATER)).count(), 0);
        let mut parts = 0;
        for instance in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::INSTANCE)) {
            for part in scene.meshes[instance.mesh.0 as usize].desc.parts.iter().filter(|p| stream.contains(&p.material)) {
                assert_eq!(part.kind, PartKind::Transparent, "edge_water is alpha-blended: a transparent part");
                parts += 1;
            }
        }
        println!("s3d_edge: {parts} edge_water parts, materials {stream:?}");
        assert!(parts > 0, "an instance draws edge_water");
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("s3d_edge_stream_draws_as_a_transparent") else { return };
        let with = scene_at(scene, 0.0);
        let mut without = scene_at(scene, 0.0);
        for mesh in &mut without.meshes {
            mesh.desc.parts.retain(|p| !stream.contains(&p.material));
        }
        let frame = loaded.scene.frame(DebugColour::Game);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The user's camera, over the bridge looking down at the stream.
        let eye = camera(&loaded, [-4.25, -24.90, 4.34], -1.57, -1.0);
        let a = shoot(&loaded, &frame, &with, gpu, &mut caches, &eye, 0.0);
        let again = shoot(&loaded, &frame, &with, gpu, &mut caches, &eye, 0.0);
        let bare = shoot(&loaded, &frame, &without, gpu, &mut caches, &eye, 0.0);
        save(&a, "s3d_edge-stream.png");
        save(&bare, "s3d_edge-no-stream.png");
        let control = differing(&a, &again, 0);
        let water = differing(&a, &bare, 4);
        println!("  the stream changes {water} px of {}; the same picture twice {control} px", a.len());
        assert!(control <= 4, "one picture drawn twice must agree ({control} px)");
        assert!(water >= 20_000, "the stream's surface must show from the user's camera ({water} px)");
    }

    /// zanzibar's beach, from the user's camera at the foot of the sea wall:
    /// along the shoreline edge (sand triangles meeting at the water level,
    /// z = -3) the water's quads straddle the bank. Drawn with the depth
    /// test's early return as translated, the visible lanes sample with
    /// undefined derivatives and a dashed 1 px seam shows (the control);
    /// with the return made uniform ([`uniform_depth_test`]) the shore
    /// matches the dry sand there, as the rest of the shallows do.
    #[test]
    fn zanzibar_shore_has_no_seam() {
        let Some(loaded) = load("levels\\multi\\zanzibar\\zanzibar", "levels/multi/zanzibar/zanzibar.scenario") else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("zanzibar_shore_has_no_seam") else { return };
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = loaded.scene.frame(DebugColour::Game);
        let mut dry = frame.clone();
        dry.stages.retain(|s| s.name != "halo3 water");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let eye = camera(&loaded, [-2.13, 27.49, -2.00], std::f32::consts::PI, -0.15);
        // The shore under the wall: the sand both sides of the edge.
        let seam = |p: &[[u8; 4]], bare: &[[u8; 4]]| -> usize {
            (390..520).map(|y| (600..680).filter(|&x| (0..3).any(|c| p[y * 1280 + x][c].abs_diff(bare[y * 1280 + x][c]) > 8)).count()).sum()
        };
        let mut counts = Vec::new();
        for time in [0.0, 1.3, 2.7] {
            let bare = shoot(&loaded, &dry, &scene, gpu, &mut caches, &eye, time);
            RAW_PIXEL_STAGE.store(true, std::sync::atomic::Ordering::Relaxed);
            let raw = shoot(&loaded, &frame, &scene, gpu, &mut caches, &eye, time);
            RAW_PIXEL_STAGE.store(false, std::sync::atomic::Ordering::Relaxed);
            let fixed = shoot(&loaded, &frame, &scene, gpu, &mut caches, &eye, time);
            let water = differing(&fixed, &bare, 8);
            println!("  {time} s: seam px {} as translated, {} uniform; the water changes {water} px of the picture", seam(&raw, &bare), seam(&fixed, &bare));
            if time == 0.0 {
                save(&fixed, "zanzibar-shore-fixed.png");
                save(&raw, "zanzibar-shore-raw.png");
            }
            assert!(water >= 50_000, "the sea still draws ({water} px)");
            counts.push((seam(&raw, &bare), seam(&fixed, &bare)));
        }
        assert!(counts.iter().any(|&(raw, _)| raw >= 30), "control: the translated stage shows the seam: {counts:?}");
        assert!(counts.iter().all(|&(_, fixed)| fixed <= 4), "the shore shows a seam: {counts:?}");
    }

    /// F15 diagnostic: zanzibar's shore line, by variant.
    #[test]
    #[ignore = "diagnostic"]
    fn zanzibar_shore_variants() {
        let Some(loaded) = load("levels\\multi\\zanzibar\\zanzibar", "levels/multi/zanzibar/zanzibar.scenario") else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("zanzibar_shore_variants") else { return };
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = loaded.scene.frame(DebugColour::Game);
        let mut dry = frame.clone();
        dry.stages.retain(|s| s.name != "halo3 water");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let eye = camera(&loaded, [-2.13, 27.49, -2.00], std::f32::consts::PI, -0.15);
        let bare = shoot(&loaded, &dry, &scene, gpu, &mut caches, &eye, 0.0);
        if let Ok(dir) = std::env::var("BABOON_WATER_SHOTS") {
            let water = scene.instances.iter().find(|i| i.tags.intersects(DrawableTags::WATER) && !i.tags.intersects(DrawableTags::SKY)).expect("a water instance");
            let material = scene.meshes[water.mesh.0 as usize].desc.parts[0].material;
            let passes = &scene.materials[material.0 as usize].passes;
            let pass = passes.pass(WATER_ENTRY, VertexKind::World).expect("a water pass");
            for (name, id) in [("vs", Some(pass.vertex)), ("ps", pass.fragment)] {
                let Some(stage) = id.and_then(|id| passes.stage(id)) else { continue };
                let text = match &stage.source {
                    crate::app::model_preview::next::cache::shaders::StageSource::Wgsl(s) => s.to_string(),
                    crate::app::model_preview::next::cache::shaders::StageSource::Glsl { source, .. } => source.to_string(),
                };
                std::fs::write(std::path::Path::new(&dir).join(format!("water-{name}.txt")), text).expect("writes");
            }
        }
        let window = |p: &[[u8; 4]]| -> usize {
            (390..520).map(|y| (600..680).filter(|&x| (0..3).any(|c| p[y * 1280 + x][c].abs_diff(bare[y * 1280 + x][c]) > 8)).count()).sum()
        };
        // `BABOON_WATER_VARIANTS=name:member=i1,member=f0.5;name2:...`
        let spec = std::env::var("BABOON_WATER_VARIANTS").unwrap_or_default();
        let mut variants: Vec<(String, Vec<(&'static str, BlockValue)>)> = vec![("as-is".to_owned(), vec![])];
        for variant in spec.split(';').filter(|v| !v.is_empty()) {
            let (name, list) = variant.split_once(':').expect("name:values");
            let values = list
                .split(',')
                .filter(|v| !v.is_empty())
                .map(|kv| {
                    let (k, v) = kv.split_once('=').expect("member=value");
                    let k: &'static str = Box::leak(k.to_owned().into_boxed_str());
                    let value = match v.split_at(1) {
                        ("i", n) => BlockValue::Int(n.parse().expect("an int")),
                        (_, n) => {
                            let f: f32 = n.parse().expect("a float");
                            BlockValue::vec4([f; 4])
                        }
                    };
                    (k, value)
                })
                .collect();
            variants.push((name.to_owned(), values));
        }
        for (name, values) in variants {
            *OVERRIDES.lock().unwrap() = values;
            let p = shoot(&loaded, &frame, &scene, gpu, &mut caches, &eye, 0.0);
            println!("  {name}: {} line px in the window, {} px differ from the dry picture", window(&p), differing(&p, &bare, 8));
            for (x, y) in [(631, 418), (637, 406), (631, 430), (629, 442), (633, 418), (629, 418)] {
                print!(" ({x},{y}) {:?}/{:?}", p[y * 1280 + x], bare[y * 1280 + x]);
            }
            println!();
            save(&p, &format!("zan-{name}.png"));
        }
        OVERRIDES.lock().unwrap().clear();
    }
}
