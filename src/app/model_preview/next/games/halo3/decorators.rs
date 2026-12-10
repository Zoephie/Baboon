//! Halo 3's decorators: E-G's bake (groups per cluster, 16-byte instances,
//! lit RGBE colours; `decorator_bake.rs`) drawn as the albedo stage's first
//! draw with the decorator explicit shaders. Package B-8. Source: 2-h3 §5.4
//! (`c_structure_renderer::render_decorators`, MCC `0x18027F8B4`).
//!
//! # The draw
//!
//! | Item | Rule |
//! |---|---|
//! | Shader | `render shader` 0..5 → explicit 47 `decorator_default`, 70 `no_wind`, 71 `static`, 72 `sun`, 73 `wavy`, 82 `shaded` (G table `0x180802F68`) |
//! | State | depth written; stencil mode `decorators`: always, replace, reference 32, write mask 32; no culling if two sided, else back faces; opaque; the PS clips `alpha·fade − 0.3` |
//! | Streams | the render model's decorator vertices with compression × 2 (the quaternion carries `√(scale/2)`); the group's instances |
//! | Group constants | `instance_compression_offset/scale` = the group's bounds min and scale; `instance_data.x` = subpart 0's index count |
//! | Set constants | `LOD_constants = (0.7/(start − end), 1 − start·x)` with `start, end = f·fade`, `f = res = max(w/1280, h/720)` (MCC's `decorator_res_scaled`); `wave_flow`; PS `contrast` |
//! | Cull | a group past `(1 − early cull)(end + radius)` from the eye, or outside the visible region |
//! | Sun | per cluster, its sky's sun (`sun_direction`, `sun_color`) |
//!
//! # Drawn here as
//!
//! The renderer has one vertex stream, so each group is expanded on the CPU:
//! every instance repeats its mesh's triangles (the subpart's strip as a
//! list, `extract_decorator_subparts`), each vertex carrying the instance's
//! 16 bytes as the PC shader reads them (`TEXCOORD1` the position words as
//! `uint4`, the mesh byte and motion byte in `w`; `TEXCOORD2` the
//! quaternion, `TEXCOORD3` the colour, both bytes normalised). The model's
//! vertices are already decompressed, so the vertex compression is
//! `(×2, +0)` and the texture compression the identity. One mesh and one
//! material per group (its constants differ), placed in its cluster; the
//! cull distance is the group's fade. Groups past [`DECORATOR_BYTES_LIMIT`]
//! are left out and counted.
//!
//! The decorator stencil write needs the stage's stencil reference 32,
//! which the executor does not set yet (notes-b8-h3-layers.md); decals test
//! "bit 32 clear" against reference 0, so with reference 0 decorators only
//! fail to mask decals.

use std::sync::Arc;

use blam_sim::decorators::decorator_bake::{BspDecorators, DecoratorBakeInputs, DecoratorGroup, DecoratorGroups, DecoratorSetInput};
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::{CullKey, StencilKey};
use crate::app::model_preview::next::gpu::{Filter, PassState, SamplerState};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::instance::DistanceFade;
use crate::app::model_preview::next::scene::material::SortLayer;
use crate::app::model_preview::next::scene::mesh::VertexFormat;
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId,
    MeshPart, PartKind, PickId, Scene, VertexLayout,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageDesc, StageKind};

use super::shaders::{Halo3Decorator, Halo3Explicit, Halo3Shaders};
use super::transparents::{ExplicitMaterial, FrameSlot, Layer, LayerMaterials, LayerOutput, LayerStage, LayerTargets, attribute, pick_kind, push_f32s};

/// The decorators' stage entry.
pub const DECORATOR_ENTRY: EntryName = EntryName("halo3_decorator");

/// The most vertex bytes the expanded groups may take.
pub const DECORATOR_BYTES_LIMIT: u64 = 768 << 20;

/// Bytes per expanded decorator vertex.
pub const DECORATOR_VERTEX_BYTES: u32 = 48;

/// The PC decorator vertex (`decorators_hlsl` `default_vs`): `POSITION`
/// (read as `float4`), `TEXCOORD0`, `NORMAL`, then the instance's
/// `uint4 instance_position_int : TEXCOORD1`, quaternion `TEXCOORD2` and
/// colour `TEXCOORD3`.
pub fn decorator_layout() -> VertexLayout {
    VertexLayout {
        stride: DECORATOR_VERTEX_BYTES,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 12),
            attribute("NORMAL0", VertexFormat::Float32x3, 20),
            attribute("TEXCOORD1", VertexFormat::Uint16x4, 32),
            attribute("TEXCOORD2", VertexFormat::Unorm8x4, 40),
            attribute("TEXCOORD3", VertexFormat::Unorm8x4, 44),
        ],
    }
}

/// The explicit shader of a set's `render shader`.
pub fn decorator_shader(render_shader: u8) -> Halo3Decorator {
    match render_shader {
        1 => Halo3Decorator::NoWind,
        2 => Halo3Decorator::Static,
        3 => Halo3Decorator::Sun,
        4 => Halo3Decorator::Wavy,
        5 => Halo3Decorator::Shaded,
        _ => Halo3Decorator::Default,
    }
}

/// What the draw reads of a set beyond E-G's definition: its model's
/// geometry, its texture, and the wave and contrast fields.
#[derive(Debug, Clone)]
pub struct DecoratorSetModel {
    pub geometry: DecoratorSubpartGeometry,
    pub texture: Option<String>,
    /// `wavelength X`, `wavelength Y`, `wave speed`, `wave frequency`.
    pub wave: [f32; 4],
    /// `shaded dark`, `shaded bright`.
    pub contrast: [f32; 2],
    /// `translucency A, B, C`, `translucency` (unused by the shipped HLSL).
    pub translucency: [f32; 4],
}

/// Each scenario decorator set's model, by its index in
/// [`DecoratorBakeInputs::sets`].
#[derive(Debug, Clone, Default)]
pub struct DecoratorModels {
    pub sets: Vec<Option<DecoratorSetModel>>,
    pub warnings: Vec<String>,
}

/// Read each set's tag and render model.
pub fn decorator_models_load(p: &mut dyn TagProvider, inputs: &DecoratorBakeInputs) -> DecoratorModels {
    let mut out = DecoratorModels::default();
    for set in &inputs.sets {
        let model = set_model(p, set, &mut out.warnings);
        out.sets.push(model);
    }
    out
}

fn set_model(p: &mut dyn TagProvider, set: &DecoratorSetInput, warnings: &mut Vec<String>) -> Option<DecoratorSetModel> {
    let reference = set.set.as_ref()?;
    let tag = p.read_tag(&reference.group, &reference.path).map_err(|e| warnings.push(format!("{}: {e:?}", reference.path))).ok()?;
    let root = tag.root();
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let texture = root.read_tag_ref_path("texture").filter(|p| !p.is_empty());
    let wave = [real("wavelength X"), real("wavelength Y"), real("wave speed"), real("wave frequency")];
    let contrast = [real("shaded dark"), real("shaded bright")];
    let translucency = [real("translucency A"), real("translucency B"), real("translucency C"), real("translucency")];
    let model: &TagRef = set.definition.as_ref()?.render_model.as_ref()?;
    let model_tag = p.read_tag(&model.group, &model.path).map_err(|e| warnings.push(format!("{}: {e:?}", model.path))).ok()?;
    let Some(geometry) = extract_decorator_subparts(&model_tag) else {
        warnings.push(format!("{}: no decorator geometry", model.path));
        return None;
    };
    Some(DecoratorSetModel { geometry, texture, wave, contrast, translucency })
}

/// `LOD_constants` for fades `start`/`end` at `size` pixels (MCC scales
/// both by `max(w/1280, h/720)`).
pub fn lod_constants(start_fade: f32, end_fade: f32, size: [u32; 2]) -> [f32; 4] {
    let res = (size[0] as f32 / 1280.0).max(size[1] as f32 / 720.0);
    let (start, end) = (res * start_fade, res * end_fade);
    let x = 0.7 / (start - end).min(-1e-4);
    [x, 1.0 - start * x, 0.0, 0.0]
}

/// A group's vertices: every instance's mesh triangles, each vertex with the
/// instance's 16 bytes. `None` when an instance names a mesh the model lacks.
pub fn expand_group(group: &DecoratorGroup, buffer: &[u8], geometry: &DecoratorSubpartGeometry) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for i in 0..usize::from(group.count) {
        let at = usize::try_from(group.byte_offset).ok()? + 16 * i;
        let instance: [u8; 16] = buffer.get(at..at + 16)?.try_into().ok()?;
        let triangles = geometry.subpart_indices.get(usize::from(instance[7]))?;
        for &index in triangles {
            let v = geometry.vertices.get(index as usize)?;
            push_f32s(&mut bytes, &[v.position.x, v.position.y, v.position.z, v.texcoord.x, v.texcoord.y, v.normal.i, v.normal.j, v.normal.k]);
            bytes.extend_from_slice(&instance);
        }
    }
    Some(bytes)
}

/// The state decorators draw in (module table).
pub fn decorator_state(two_sided: bool) -> PassState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Replace,
    };
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 0xFF, write_mask: 32 }),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The albedo stage's first draw.
pub fn decorator_stage(targets: &LayerTargets) -> LayerStage {
    LayerStage {
        slot: FrameSlot::AlbedoFirst,
        stage: StageDesc {
            name: "halo3 decorators",
            kind: StageKind::Draw,
            targets: targets.set(&targets.albedo),
            clear: None,
            select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
            entry: DECORATOR_ENTRY,
            order: DrawOrder::StateSorted,
            state_override: None,
            stencil_reference: 0,
            depth_read_only: false,
            view: None,
        },
    }
}

/// The decorators in a scene: each group's material (to update per frame)
/// with its set's fades, and one material per set holding the stages.
pub struct DecoratorLayer {
    pub output: LayerOutput,
    pub groups: Vec<(Arc<ExplicitMaterial>, f32, f32)>,
    /// One per set drawn, for [`ExplicitMaterial::register`].
    pub templates: Vec<Arc<ExplicitMaterial>>,
}

impl DecoratorLayer {
    /// Each frame: the LOD constants at the view's size, and the frame's own
    /// values (`View_Projection`, `Camera_Position`, `g_exposure`, wind,
    /// atmosphere) on every group.
    pub fn frame(&self, view: &View, values: &[(&str, &[f32])]) {
        for (material, start, end) in &self.groups {
            let lod = lod_constants(*start, *end, view.size);
            material.set_values(&[("LOD_constants", &lod)]);
            material.set_values(values);
        }
    }
}

/// [`halo3_decorators`] as a layer for the level frame, with the handles
/// it updates each frame ([`DecoratorLayer::frame`]).
#[allow(clippy::too_many_arguments)]
pub fn halo3_decorators_layer(
    groups: &DecoratorGroups,
    inputs: &DecoratorBakeInputs,
    models: &DecoratorModels,
    shaders: &mut Halo3Shaders,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    sun: &dyn Fn(u8, u16) -> Option<([f32; 3], [f32; 3])>,
) -> (Layer, DecoratorLayer) {
    let mut scene = Scene::default();
    let mut decorators = halo3_decorators(&mut scene, groups, inputs, models, shaders, materials, targets, sun);
    let output = std::mem::take(&mut decorators.output);
    let stages = decorators.templates.iter().flat_map(|t| t.stages.iter().cloned()).collect();
    (Layer::from_output("halo3 decorators", scene, output, stages), decorators)
}

/// Add every active BSP's decorator groups to `scene`. `sun` gives a
/// cluster's sun direction and colour (its sky's), where it has one.
#[allow(clippy::too_many_arguments)]
pub fn halo3_decorators(
    scene: &mut Scene,
    groups: &DecoratorGroups,
    inputs: &DecoratorBakeInputs,
    models: &DecoratorModels,
    shaders: &mut Halo3Shaders,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
    sun: &dyn Fn(u8, u16) -> Option<([f32; 3], [f32; 3])>,
) -> DecoratorLayer {
    let mut layer = DecoratorLayer { output: LayerOutput::default(), groups: Vec::new(), templates: Vec::new() };
    let layout = decorator_layout();
    let layout_id = layout.id();
    // Per scenario set: its template material (or why there is none).
    let mut templates: Vec<Option<Option<Arc<ExplicitMaterial>>>> = vec![None; inputs.sets.len()];
    let (mut over_budget, mut bad_groups, mut no_model) = (0usize, 0usize, 0usize);
    for bsp in &groups.bsps {
        let BspDecorators { bsp: bsp_index, sets, buffers, clusters, .. } = bsp;
        for (cluster, cluster_groups) in clusters.iter().enumerate() {
            for group in cluster_groups {
                let Some(&scenario_set) = sets.get(usize::from(group.set)) else {
                    bad_groups += 1;
                    continue;
                };
                let (Some(definition), Some(Some(model))) = (inputs.sets.get(scenario_set).and_then(|s| s.definition.as_ref()), models.sets.get(scenario_set)) else {
                    no_model += 1;
                    continue;
                };
                let template = templates[scenario_set].get_or_insert_with(|| {
                    let shader = Halo3Explicit::Decorator(decorator_shader(definition.render_shader));
                    match ExplicitMaterial::explicit(shaders, shader, layout_id, decorator_state(definition.two_sided), DECORATOR_ENTRY, SortLayer::NORMAL) {
                        Ok(mut material) => {
                            let bilinear = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
                            material.textures = material
                                .texture_names()
                                .iter()
                                .map(|name| {
                                    let found = if name == "diffuse_texture" { model.texture.as_deref().and_then(|t| materials.bitmap(t, bilinear)) } else { materials.frame_texture(name) };
                                    found.unwrap_or_else(|| super::transparents::missing_texture(name))
                                })
                                .collect();
                            let material = Arc::new(material);
                            layer.templates.push(material.clone());
                            Some(material)
                        }
                        Err(error) => {
                            layer.output.notes.push(format!("decorators: set {scenario_set}: {error}"));
                            None
                        }
                    }
                });
                let Some(template) = template.clone() else { continue };
                let Some(bytes) = buffers.get(usize::from(group.buffer)).and_then(|buffer| expand_group(group, buffer, &model.geometry)) else {
                    bad_groups += 1;
                    continue;
                };
                if layer.output.bytes + bytes.len() as u64 > DECORATOR_BYTES_LIMIT {
                    over_budget += 1;
                    continue;
                }
                let material = Arc::new(ExplicitMaterial::new(template.pass.clone(), DECORATOR_ENTRY, template.textures.clone(), SortLayer::NORMAL));
                let n = model.geometry.subpart_indices.first().map_or(0, Vec::len) as f32;
                let [ox, oy, oz] = group.bounds_min;
                let [sx, sy, sz] = group.bounds_scale;
                let (sun_direction, sun_color) = sun(*bsp_index, cluster as u16).unwrap_or(([0.0, 0.0, 1.0], [0.0; 3]));
                material.set_values(&[
                    ("instance_compression_offset", &[ox, oy, oz, 0.0]),
                    ("instance_compression_scale", &[sx, sy, sz, 0.0]),
                    ("instance_data", &[n, 0.0, 0.0, 0.0]),
                    ("LOD_constants", &lod_constants(definition.start_fade, definition.end_fade, [1280, 720])),
                    ("translucency", &model.translucency),
                    ("wave_flow", &model.wave),
                    ("contrast", &[model.contrast[0], model.contrast[1], 0.0]),
                    ("sun_direction", &sun_direction),
                    ("sun_color", &sun_color),
                    ("vertex_compression_scale", &[2.0, 2.0, 2.0, 0.0]),
                    ("vertex_compression_offset", &[0.0; 4]),
                    ("texture_compression", &[1.0, 1.0, 0.0, 0.0]),
                    ("v_simple_light_count", &[0.0, 0.0, 5.0, 0.0]),
                ]);
                let material_id = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry { passes: material.clone() });
                layer.groups.push((material, definition.start_fade, definition.end_fade));
                let count = (bytes.len() / DECORATOR_VERTEX_BYTES as usize) as u32;
                layer.output.bytes += bytes.len() as u64 + u64::from(count) * 4;
                let c = group.center;
                let r = group.radius;
                let mesh = MeshId(scene.meshes.len() as u32);
                scene.meshes.push(MeshEntry {
                    desc: MeshDesc {
                        layout: layout.clone(),
                        vertices: Arc::from(bytes),
                        indices: Arc::from((0..count).collect::<Vec<u32>>()),
                        parts: vec![MeshPart { index_start: 0, index_count: count, material: material_id, kind: PartKind::Opaque, sort: None }],
                        streams: Vec::new(),
                        bounds: Aabb { min: [c[0] - r, c[1] - r, c[2] - r], max: [c[0] + r, c[1] + r, c[2] + r] },
                    },
                });
                // Culled past `(1 − early cull)(end + radius)` (at 1280×720).
                let cull = ((1.0 - definition.early_cull) * (definition.end_fade + r)).max(1e-3);
                scene.instances.push(Instance {
                    mesh,
                    transform: IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange { distance: Some(DistanceFade::Linear { begin: cull - 1e-3, disappear: cull }), ..FadeRange::default() },
                    cluster: Some((*bsp_index, cluster as u16)),
                    tags: DrawableTags::DECORATOR,
                    pick: PickId::new(pick_kind::DECORATOR, layer.output.instances as u32),
                });
                layer.output.meshes += 1;
                layer.output.instances += 1;
            }
        }
    }
    for (count, why) in [
        (over_budget, "groups past the byte limit"),
        (bad_groups, "groups naming a set, buffer or mesh that is not there"),
        (no_model, "groups of a set without a definition or model"),
    ] {
        if count > 0 {
            layer.output.notes.push(format!("decorators: {count} {why}"));
        }
    }
    if layer.output.instances > 0 {
        layer.output.stages.push(decorator_stage(targets));
    }
    layer
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::decorators::decorator_bake::{decode_position, decode_scale, encode_instance};
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealQuaternion, RealVector3d};
    use blam_tags::render_model::RenderVertex;

    fn geometry() -> DecoratorSubpartGeometry {
        let v = |x: f32, z: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z },
            texcoord: RealPoint2d { x, y: z },
            normal: RealVector3d { i: 0.0, j: -1.0, k: 0.0 },
            tangent: RealVector3d::default(),
            binormal: RealVector3d::default(),
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: RealPoint2d::default(),
            vert_color: RealVector3d::default(),
        };
        // Mesh 0: one triangle; mesh 1: two.
        DecoratorSubpartGeometry { vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0), v(1.0, 1.0)], subpart_indices: vec![vec![0, 1, 2], vec![0, 1, 2, 2, 1, 3]] }
    }

    /// Each instance repeats its own mesh's triangles, and every vertex
    /// carries the instance's 16 bytes; the shader's decode of them (E-G's
    /// `decode_position`, `decode_scale`, the mesh byte as `w / 256`) gives
    /// back the instance; an instance naming a mesh the model lacks spoils
    /// the group.
    #[test]
    fn a_group_expands_to_its_instances_meshes() {
        let group = DecoratorGroup { count: 2, byte_offset: 16, bounds_min: [10.0, 20.0, 30.0], bounds_scale: [0.01; 3], ..Default::default() };
        let q = RealQuaternion { i: 0.0, j: 0.0, k: 0.0, w: 1.0 };
        let a = encode_instance([11.0, 21.0, 31.0], group.bounds_min, group.bounds_scale, 40, 1, q, 1.5, [0.5; 3], 7);
        let b = encode_instance([12.0, 22.0, 32.0], group.bounds_min, group.bounds_scale, 0, 0, q, 0.5, [0.25; 3], 0);
        let mut buffer = vec![0xEE; 16];
        buffer.extend_from_slice(&a);
        buffer.extend_from_slice(&b);
        let bytes = expand_group(&group, &buffer, &geometry()).unwrap();
        let stride = DECORATOR_VERTEX_BYTES as usize;
        assert_eq!(bytes.len(), (6 + 3) * stride, "mesh 1's six corners, then mesh 0's three");
        let instance_of = |vertex: usize| -> [u8; 16] { bytes[vertex * stride + 32..vertex * stride + 48].try_into().unwrap() };
        assert_eq!(instance_of(0), a);
        assert_eq!(instance_of(5), a);
        assert_eq!(instance_of(6), b);
        let p = decode_position(&instance_of(0), &group);
        assert!((p[0] - 11.0).abs() < 0.011 && (p[2] - 31.0).abs() < 0.011, "{p:?}");
        assert!((decode_scale(&instance_of(0)) - 1.5).abs() < 0.03);
        let w = u16::from_le_bytes([instance_of(0)[6], instance_of(0)[7]]);
        assert_eq!((f32::from(w) / 256.0).floor(), 1.0, "the mesh byte is w's integer part");
        // The fourth corner of mesh 1 is vertex 3: (1, 0, 1).
        let x = f32::from_le_bytes(bytes[5 * stride..5 * stride + 4].try_into().unwrap());
        let z = f32::from_le_bytes(bytes[5 * stride + 8..5 * stride + 12].try_into().unwrap());
        assert_eq!((x, z), (1.0, 1.0));
        let mut broken = buffer.clone();
        broken[16 + 7] = 9;
        assert!(expand_group(&group, &broken, &geometry()).is_none(), "mesh 9 is not in the model");
        let short = DecoratorGroup { count: 3, ..group };
        assert!(expand_group(&short, &buffer, &geometry()).is_none(), "an instance past the buffer");
    }

    #[test]
    fn the_layout_reads_the_instance_as_the_pc_shader_does() {
        let layout = decorator_layout();
        let end = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, DECORATOR_VERTEX_BYTES);
        let position = layout.attributes.iter().find(|a| a.offset == 32).unwrap();
        assert_eq!(position.format, VertexFormat::Uint16x4, "uint4 instance_position_int");
    }

    #[test]
    fn lod_constants_fade_from_start_to_end() {
        let lod = lod_constants(12.0, 14.0, [1280, 720]);
        let alpha = |d: f32| (d * lod[0] + lod[1]).clamp(0.0, 1.0);
        assert!((alpha(12.0) - 1.0).abs() < 1e-5);
        assert!((alpha(14.0) - 0.3).abs() < 1e-5, "the alpha test threshold at the end fade");
        // At 1080p MCC scales the fades by 1.5.
        let hd = lod_constants(12.0, 14.0, [1920, 1080]);
        assert!(((18.0 * hd[0] + hd[1]) - 1.0).abs() < 1e-5);
        assert!(((21.0 * hd[0] + hd[1]) - 0.3).abs() < 1e-5);
        assert_eq!(decorator_shader(3), Halo3Decorator::Sun);
        assert_eq!(decorator_shader(9), Halo3Decorator::Default);
        let state = decorator_state(true);
        assert!(state.depth_write && state.cull == CullKey::NONE);
        assert_eq!(state.stencil.state().write_mask, 32);
        assert_eq!(decorator_state(false).cull, CullKey::BACK);
    }
}
