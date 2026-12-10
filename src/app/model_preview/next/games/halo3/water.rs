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
//! The renderer has one vertex stream and no per-instance attributes, so
//! each triangle is drawn as its own three vertices, each carrying the
//! triangle's 39 + 18 floats and its corner's `bc` (240 bytes). With
//! displacement off (`k_is_water_tessellated` false, 1-h3 B.6.2) every
//! patch vertex is a barycentric blend of the corners, so the base triangle
//! is the same surface (B.6.1): [`water_patch`] and the tests show it.
//! `get_vertex` interpolates `v1·bc.z + v2·bc.y + v3·bc.x`
//! (`water_shading_fx:33-44`), so corner 1 takes `bc = (0, 0, 1)`.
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
//! # State (1-h3 B.2 row 7, B.4)
//!
//! Depth tested, not written (the read-only alias), cull `cw` above water
//! (the camera is not underwater in the preview), opaque, every channel.
//! `k_is_water_tessellated`, `k_is_water_interaction` and
//! `k_is_camera_underwater` are false; `k_is_lightmap_exist` is the BSP's.
//! The frame must skip water parts in its opaque stages (MCC
//! `render_cluster_mesh_part` `0x18028025C` tests the flag first): water's
//! definition lists `static_per_pixel`, so a structure stage would draw it.

use std::sync::Arc;

use blam_sim::geometry::geometry_definitions::{LevelMesh, MeshOwner};
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;

use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::gpu::pipeline::CullKey;
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::mesh::VertexFormat;
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry,
    MeshId, MeshPart, PartKind, PickId, Scene, VertexLayout,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageDesc, StageKind};

use super::shaders::Halo3Vertex;
use super::transparents::{FrameSlot, Layer, LayerMaterial, LayerMaterials, LayerOutput, LayerStage, LayerTargets, MethodRef, attribute, pick_kind, push_f32s};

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

/// A water part's vertices: per triangle, three vertices each carrying
/// the triangle's packed corners and its own `bc`. `part` is the part's
/// index in `mesh` (and in `water.starts`).
pub fn pack_water_part(mesh: &LevelMesh, part: usize, water: &MeshWater) -> Result<Vec<u8>, String> {
    let record = mesh.parts.get(part).ok_or_else(|| format!("part {part} is not in the mesh"))?;
    let start = *water.starts.get(part).ok_or_else(|| format!("part {part} has no water indices start"))? as usize;
    let corners = record.index_count as usize;
    let mut bytes = Vec::with_capacity(corners * WATER_VERTEX_BYTES as usize);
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
        for bc in CORNER_BC {
            push_f32s(&mut bytes, &stream0);
            push_f32s(&mut bytes, &stream2);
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

/// The state water draws in (1-h3 B.4 "State for pass 7").
pub fn water_state() -> PassState {
    PassState { depth_write: false, cull: CullKey::BACK, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// The scene copy and water stages: the lit colour copied to
/// [`LayerTargets::scene_copy`] (`render_water`'s head, 1-h3 B.2 row 4),
/// then the water parts into the lit targets.
pub fn water_stages(targets: &LayerTargets) -> Vec<LayerStage> {
    let lit = targets.lit.first().copied().unwrap_or(targets.depth);
    vec![
        LayerStage {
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
            },
        },
        LayerStage {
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
            },
        },
    ]
}

/// The frame targets water's externs name (1-h3 B.2.1): `scene_ldr_texture`
/// the scene copy (clamp, bilinear: `submit_extern_texture`, MCC
/// `0x180288510`), `depth_buffer` the depth (`Load`, point).
pub fn water_frame_textures(targets: &LayerTargets) -> Vec<(String, MaterialTexture)> {
    let bilinear_clamp = SamplerState { filter: Filter::Bilinear, ..SamplerState::point_clamp() };
    vec![
        ("scene_ldr_texture".to_owned(), MaterialTexture::frame(targets.scene_copy, bilinear_clamp)),
        ("depth_buffer".to_owned(), MaterialTexture::frame(targets.depth, SamplerState::point_clamp())),
    ]
}

/// [`halo3_water`] as a layer for the level frame.
pub fn halo3_water_layer(level: &Level, inputs: &WaterInputs, materials: &mut dyn LayerMaterials, targets: &LayerTargets) -> Layer {
    let mut scene = Scene::default();
    let output = halo3_water(&mut scene, level, inputs, materials, targets);
    Layer::from_output("halo3 water", scene, output, Vec::new())
}

/// Add every active BSP's water parts to `scene`, one mesh per part placed
/// in its cluster, and return the stages that draw them.
pub fn halo3_water(scene: &mut Scene, level: &Level, inputs: &WaterInputs, materials: &mut dyn LayerMaterials, targets: &LayerTargets) -> LayerOutput {
    let mut out = LayerOutput::default();
    let layout = water_layout();
    let layout_id = layout.id();
    let mut made: std::collections::HashMap<(BspIndex, u16), Option<MaterialId>> = std::collections::HashMap::new();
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
            let bytes = match pack_water_part(mesh, part, water) {
                Ok(bytes) => bytes,
                Err(error) => {
                    out.notes.push(format!("water: bsp {} mesh {} part {part}: {error}", bsp.index, water_part.mesh));
                    continue;
                }
            };
            let material = *made.entry((bsp.index, record.material)).or_insert_with(|| {
                let method = bsp.structure.materials.get(usize::from(record.material))?;
                // Water's definition has one vertex type, `water`; S-2 ignores
                // the one asked for.
                let (inner, inner_entry) =
                    materials.method(&MethodRef::Tag { group: &method.group, path: &method.path }, Halo3Vertex::World, WATER_ENTRY.0)?;
                let id = MaterialId(scene.materials.len() as u32);
                let passes = LayerMaterial {
                    frame_textures: water_frame_textures(targets),
                    ..LayerMaterial::new(inner, layout_id, WATER_ENTRY, water_state(), inner_entry)
                };
                scene.materials.push(MaterialEntry { passes: Arc::new(passes) });
                Some(id)
            });
            let Some(material) = material else {
                out.notes.push(format!("water: bsp {} material {} gave no material", bsp.index, record.material));
                continue;
            };
            let count = (bytes.len() / WATER_VERTEX_BYTES as usize) as u32;
            let bounds = Aabb::from_points((0..count as usize).map(|i| {
                let at = i * WATER_VERTEX_BYTES as usize;
                interpolated_position(&bytes[at..at + WATER_VERTEX_BYTES as usize])
            }));
            out.bytes += u64::from(count) * (u64::from(WATER_VERTEX_BYTES) + 4);
            let mesh_id = MeshId(scene.meshes.len() as u32);
            scene.meshes.push(MeshEntry {
                desc: MeshDesc {
                    layout: layout.clone(),
                    vertices: Arc::from(bytes),
                    indices: Arc::from((0..count).collect::<Vec<u32>>()),
                    parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                    streams: Vec::new(),
                    bounds,
                },
            });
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
    if out.instances > 0 {
        out.stages = water_stages(targets);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::MaterialPasses;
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
    /// off breaks it.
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
        for bsp in &loaded.level.bsps {
            for water_part in &bsp.structure.water {
                let mesh = &bsp.geometry.meshes[usize::from(water_part.mesh)];
                let water = inputs.mesh(bsp.index, water_part.mesh).expect("a water mesh has raw water data");
                let part = usize::from(water_part.part);
                let bytes = pack_water_part(mesh, part, water).expect("packs");
                parts += 1;
                triangles += bytes.len() / WATER_VERTEX_BYTES as usize / 3;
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
        println!("riverworld water: {parts} parts, {triangles} triangles, {conflicts} conflicts, {shifted_conflicts} one triangle off");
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
}
