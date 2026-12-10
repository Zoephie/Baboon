//! Reach's decorators on the wgpu renderer: R-E's build
//! (`structure_bsp_build_decorators_from_scenario` M `0x140125FD0`: per
//! cluster blocks, one 16-byte instance buffer per set, the light baked in)
//! drawn with the set's explicit shader from `shaders\decorators\`
//! (`render shader` → `get_decorator_explicit_shader`), in the single-pass
//! lighting stage (digest section 2, stage 4), stencil mode 9.
//!
//! # The instance
//!
//! | Bytes | Input (`s_decorator_instance_input`, DX11) | Fed as |
//! |---|---|---|
//! | 0–3 | `uint position : POSITION1`, UHenD3N against the block's bounds | `Uint32`, an integer input |
//! | 4–7 | `uint4 auxilary_info : COLOR2`, read `.wzyx` (type, motion, –, sun) | four floats of the bytes |
//! | 8–11 | `float4 quaternion : NORMAL1` (snorm bytes, `√(scale/2)` folded in), read `.wzyx` | four floats, `byte / 127` |
//! | 12–15 | `float4 color : COLOR1` (RGBk light) | `Unorm8x4` |
//!
//! as the GL preview feeds them (`decorators::gpu::REACH_INPUTS`). The
//! renderer has one vertex stream, so each block is expanded on the CPU:
//! every instance repeats its type's subpart triangles (the model's mesh 0,
//! `extract_decorator_subparts`), each vertex with the mesh's position,
//! texcoord and normal (`s_decorator_vertex_input`) and the instance's
//! inputs, B-8's way for Halo 3. The model's vertices are decompressed, so
//! the vertex compression is `(×2, +0)` (the quaternion carries `√(scale/2)`)
//! and the texture compression the identity.
//!
//! # Constants
//!
//! Per block `instance_compression_offset/scale` = its bounds' min and
//! size; per set `translucency`, `wave_flow`, `contrast`; the view's
//! `View_Projection`, `Camera_Position`, exposure; `k_ps_wetness_coefficients`
//! 1 (`setup_wetness_constants_special_objects(view, 1)` before the
//! decorators, as the GL preview sets it); the sun (`v_analytical_light_*`)
//! the sky's. `instance_data` stays 0, so the per-vertex fade the 360 path
//! computes from the vertex index is whole (the CPU expansion has no
//! per-instance vertex index). The wind is held still (no wind tag read):
//! the wind texture binds black.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::decorators::decorator_bake_reach::{ReachDecoratorBlock, ReachDecoratorSetDefinition, ReachDecorators};
use blam_sim::tag_files::TagProvider;
use blam_tags::render_model::{DecoratorSubpartGeometry, extract_decorator_subparts};

use super::shaders::{ReachExplicit, ReachShaders};
use crate::app::model_preview::gen3::pipeline::stops_exposure;
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, constant_texture};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, camera_matrices, patch_stage, write_member};
use crate::app::model_preview::next::gpu::{CullKey, Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{
    Aabb, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart,
    PartKind, PassRef, PickId, Scene, VertexKind,
};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, TargetSet};
use crate::core::hlsl::emit::Stage;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The decorator stage's entry.
pub const DECORATOR: EntryName = EntryName("reach_decorator");

/// Stencil mode 9's reference: decorators stamp bits 7 and 5.
pub const DECORATOR_STENCIL_REFERENCE: u32 = 0xA0;

/// The pick kind of a decorator block.
pub const DECORATOR_PICK_KIND: u8 = 15;

/// Expanded bytes past which blocks are left out (and counted).
pub const DECORATOR_BYTES_LIMIT: u64 = 768 << 20;

/// Bytes of one expanded vertex.
pub const DECORATOR_STRIDE: u32 = 88;

/// The explicit shader file of a set's `render shader` index, in Reach's
/// option order (`decorator_set_render_shader_enum_definition`), as the GL
/// preview names them (`decorators::shader::DecoratorShader::source_file`).
pub fn decorator_shader_file(render_shader: u8) -> Option<&'static str> {
    Some(match render_shader {
        0 => "decorator_wind_billboard",
        1 => "decorator_static_billboard",
        2 => "decorator_mesh",
        3 => "decorator_far_object",
        4 => "decorator_underwater",
        5 => "decorator_volume",
        6 => "decorator_wind_volume",
        _ => return None,
    })
}

/// The expanded vertex's attributes by DX11 semantic (the kit's
/// `decorators.hlsl` declaration: `float4 position : POSITION0`, `float2
/// texcoord : TEXCOORD0`, `float3 normal : NORMAL0`, `uint position :
/// POSITION1`, `uint4 auxilary_info : COLOR2`, `float4 quaternion :
/// NORMAL1`, `float4 color : COLOR1`), as fed.
const DECORATOR_ATTRIBUTES: [(&str, VertexFormat, u32); 7] = [
    ("POSITION0", VertexFormat::Float32x4, 0),
    ("TEXCOORD0", VertexFormat::Float32x2, 16),
    ("NORMAL0", VertexFormat::Float32x3, 24),
    ("POSITION1", VertexFormat::Uint32, 36),
    ("COLOR2", VertexFormat::Float32x4, 40),
    ("NORMAL1", VertexFormat::Float32x4, 56),
    ("COLOR1", VertexFormat::Unorm8x4, 72),
];

/// The expanded vertex (module doc), or the semantics the translator's
/// fixed attribute table (`core::hlsl::wgpu::attribute_location`) does not
/// place: an error the compose reports, never a panic.
pub fn try_decorator_layout() -> Result<VertexLayout, String> {
    let missing: Vec<&str> = DECORATOR_ATTRIBUTES.iter().filter(|(semantic, _, _)| crate::core::hlsl::wgpu::attribute_location(semantic).is_none()).map(|(semantic, _, _)| *semantic).collect();
    if missing.is_empty() {
        Ok(decorator_layout())
    } else {
        Err(format!("the decorator vertex's {} not in the translator's attribute table", missing.join(", ")))
    }
}

/// The expanded vertex (module doc); a semantic the attribute table lacks is
/// left out (see [`try_decorator_layout`], which reports it).
pub fn decorator_layout() -> VertexLayout {
    VertexLayout {
        stride: DECORATOR_STRIDE,
        attributes: DECORATOR_ATTRIBUTES
            .iter()
            .filter_map(|&(semantic, format, offset)| crate::core::hlsl::wgpu::attribute_location(semantic).map(|location| VertexAttribute { location, format, offset }))
            .collect(),
    }
}

/// One instance's inputs after the mesh vertex: 52 bytes.
pub fn instance_inputs(instance: &[u8; 16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(52);
    out.extend_from_slice(&instance[0..4]);
    for &b in &instance[4..8] {
        out.extend_from_slice(&f32::from(b).to_le_bytes());
    }
    for &b in &instance[8..12] {
        out.extend_from_slice(&(f32::from(b as i8) / 127.0).max(-1.0).to_le_bytes());
    }
    out.extend_from_slice(&instance[12..16]);
    // Padding to the stride.
    out.extend_from_slice(&[0u8; 12]);
    out
}

/// A block's vertices: every instance's subpart triangles. `None` when an
/// instance names a subpart the model lacks or reads past the buffer.
pub fn expand_block(block: &ReachDecoratorBlock, buffer: &[u8], geometry: &DecoratorSubpartGeometry) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for i in 0..usize::from(block.count) {
        let at = block.byte_offset as usize + 16 * i;
        let instance: [u8; 16] = buffer.get(at..at + 16)?.try_into().ok()?;
        let inputs = instance_inputs(&instance);
        let triangles = geometry.subpart_indices.get(usize::from(instance[7]))?;
        for &index in triangles {
            let v = geometry.vertices.get(index as usize)?;
            for x in [v.position.x, v.position.y, v.position.z, 1.0, v.texcoord.x, v.texcoord.y, v.normal.i, v.normal.j, v.normal.k] {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            bytes.extend_from_slice(&inputs);
        }
    }
    Some(bytes)
}

/// The state decorators draw in: depth written, stencil mode 9, back faces
/// culled unless the set renders two sided (`render flags` bit 0), opaque
/// (the shader clips at the alpha test).
pub fn decorator_state(two_sided: bool) -> PassState {
    PassState {
        depth_write: true,
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        stencil: super::level_frame::reach_stencil_mode(9),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, 0, 0, 0],
        ..PassState::default()
    }
}

/// The decorator stage: onto the accumulation with the depth, in the
/// single-pass slot, at mode 9's reference.
pub fn decorator_stage() -> StageDesc {
    StageDesc {
        name: "decorators",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::DECORATOR, pass: PassFilter::All },
        entry: DECORATOR,
        stencil_reference: DECORATOR_STENCIL_REFERENCE,
        ..StageDesc::default()
    }
}

/// One block's material: the set's pass and texture, the block's
/// compression, the set's constants, the sun.
pub struct ReachDecoratorMaterial {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    /// Constants by member name.
    values: Vec<(String, [f32; 4])>,
    /// The view's exposure in stops (`f32` bits), shared by every block
    /// ([`ReachDecoratorsBuilt::stops`]).
    stops: Arc<AtomicU32>,
}

impl ReachDecoratorMaterial {
    fn value(&self, name: &str, draw: &DrawContext<'_>) -> Option<MemberValue> {
        let view = draw.view;
        match name {
            "View_Projection" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "View" | "Camera_To_World" => {
                let row = |r: usize| [view.view[0][r], view.view[1][r], view.view[2][r]];
                let (view_matrix, camera_to_world) = camera_matrices(view.forward, row(1), view.position);
                return Some(MemberValue::Matrix(if name == "View" { view_matrix } else { camera_to_world }));
            }
            "Camera_Position" | "Camera_Position_PS" => {
                let [x, y, z] = view.position;
                return Some(MemberValue::Value(Gen3Value::Floats([x, y, z, 0.0])));
            }
            "g_exposure" => return Some(MemberValue::Value(Gen3Value::Floats(stops_exposure(f32::from_bits(self.stops.load(Ordering::Relaxed)))))),
            _ => {}
        }
        self.values.iter().find(|(known, _)| known == name).map(|(_, v)| MemberValue::Value(Gen3Value::Floats(*v)))
    }
}

impl MaterialPasses for ReachDecoratorMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == DECORATOR).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The set's texture at `diffuse_texture`; black for the wind; white for
    /// anything else (the cloud gel: no clouds).
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        bindings
            .iter()
            .map(|binding| {
                if binding.name.contains("diffuse_texture") {
                    self.texture.clone().unwrap_or_else(|| constant_texture(binding.kind, [255; 4]))
                } else if binding.name.contains("wind") {
                    constant_texture(binding.kind, [0, 0, 0, 255])
                } else {
                    constant_texture(binding.kind, [255; 4])
                }
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A set's model, texture, pass and constants, made once.
struct SetDraw {
    geometry: DecoratorSubpartGeometry,
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    texture: Option<MaterialTexture>,
    values: Vec<(String, [f32; 4])>,
}

/// What [`reach_decorators_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct ReachDecoratorsBuilt {
    pub blocks: usize,
    pub instances: usize,
    pub bytes: u64,
    pub left_out: usize,
    pub notes: Vec<String>,
    /// Stages the materials name.
    pub stages: Vec<ShaderStage>,
    /// The exposure every block reads, in stops (`f32` bits): the level sets
    /// it per view ([`Self::set_exposure_stops`]).
    pub stops: Arc<AtomicU32>,
}

impl ReachDecoratorsBuilt {
    /// The exposure every block's `g_exposure` takes from the next draw on.
    pub fn set_exposure_stops(&self, stops: f32) {
        self.stops.store(stops.to_bits(), Ordering::Relaxed);
    }
}

/// The set `definition`'s draw: its model's subparts, its shader translated
/// (header first; vertex y turned as every object pass), its texture.
fn set_draw(p: &mut dyn TagProvider, source: &TagSource, shaders: &mut ReachShaders, definition: &ReachDecoratorSetDefinition, sun: ([f32; 3], [f32; 3])) -> Result<SetDraw, String> {
    let model = definition.render_model.as_ref().ok_or("no render model")?;
    let tag = p.read_tag(&model.group, &model.path).map_err(|e| format!("{}: {e:?}", model.path))?;
    let geometry = extract_decorator_subparts(&tag).ok_or_else(|| format!("{}: no decorator geometry", model.path))?;
    let file = decorator_shader_file(definition.render_shader).ok_or_else(|| format!("render shader {} is no Reach option", definition.render_shader))?;
    let made = shaders.explicit(ReachExplicit::Decorator(file), &[])?;
    let interface = made.interface.clone().ok_or("a decorator pass without an interface")?;
    let mut stages = Vec::new();
    let mut keep = |id: ShaderId, kind: Stage| -> Result<ShaderId, String> {
        let kept = shaders.stage(id).ok_or("a decorator stage not kept")?;
        let text = patch_stage(&kept.source, kind, DepthConvention::Direct)?;
        let stage = ShaderStage { label: "reach decorator", source: StageSource::Glsl { source: Arc::from(text), fragment: kind == Stage::Pixel }, entry: "main".to_owned() };
        let id = stage.id();
        stages.push(stage);
        Ok(id)
    };
    let vertex = keep(made.vertex, Stage::Vertex)?;
    let fragment = made.fragment.map(|id| keep(id, Stage::Pixel)).transpose()?;
    let pass = PassRef { vertex, fragment, layout: decorator_layout().id(), interface: Some(interface.clone()), state: decorator_state(definition.render_flags & 1 != 0) };
    let sampler = SamplerState { filter: Filter::Trilinear, ..SamplerState::wrap() };
    let texture = definition.texture.as_ref().map(|t| BitmapSource { source: source.clone(), path: t.path.clone(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    let (direction, colour) = sun;
    let values = vec![
        ("Position_Compression_Scale".to_owned(), [2.0, 2.0, 2.0, 1.0]),
        ("Position_Compression_Offset".to_owned(), [0.0; 4]),
        ("UV_Compression_Scale_Offset".to_owned(), [1.0, 1.0, 0.0, 0.0]),
        ("k_ps_wetness_coefficients".to_owned(), [1.0; 4]),
        ("v_analytical_light_direction".to_owned(), [direction[0], direction[1], direction[2], 0.0]),
        ("v_analytical_light_intensity".to_owned(), [colour[0], colour[1], colour[2], 0.0]),
    ];
    Ok(SetDraw { geometry, pass, interface, stages: Arc::from(stages), texture, values })
}

/// Every active BSP's decorator blocks into `scene`: a mesh and material per
/// block, placed in its cluster, tagged `DECORATOR`, culled by the block's
/// sphere and faded out past the set's last LOD end (`lods[max valid].end`).
#[allow(clippy::too_many_arguments)]
pub fn reach_decorators_layer(
    scene: &mut Scene,
    decorators: &ReachDecorators,
    p: &mut dyn TagProvider,
    source: &TagSource,
    shaders: &mut ReachShaders,
    sun: ([f32; 3], [f32; 3]),
    stops: f32,
) -> ReachDecoratorsBuilt {
    let mut out = ReachDecoratorsBuilt { stops: Arc::new(AtomicU32::new(stops.to_bits())), ..ReachDecoratorsBuilt::default() };
    let mut sets: Vec<Option<Option<SetDraw>>> = (0..decorators.definitions.len()).map(|_| None).collect();
    let layout = match try_decorator_layout() {
        Ok(layout) => layout,
        Err(why) => {
            out.notes.push(format!("decorators left out: {why}"));
            return out;
        }
    };
    for bsp in &decorators.bsps {
        for (cluster, blocks) in bsp.clusters.iter().enumerate() {
            for block in blocks {
                let Some(&scenario_set) = bsp.sets.get(usize::from(block.set)) else { continue };
                let Some(Some(definition)) = decorators.definitions.get(scenario_set) else { continue };
                let slot = &mut sets[scenario_set];
                if slot.is_none() {
                    *slot = Some(match set_draw(p, source, shaders, definition, sun) {
                        Ok(made) => {
                            out.stages.extend(made.stages.iter().cloned());
                            Some(made)
                        }
                        Err(why) => {
                            out.notes.push(format!("decorator set {scenario_set}: {why}"));
                            None
                        }
                    });
                }
                let Some(Some(draw)) = slot.as_ref() else { continue };
                let Some(buffer) = bsp.buffers.get(usize::from(block.buffer)) else { continue };
                let Some(vertices) = expand_block(block, buffer, &draw.geometry) else {
                    out.notes.push(format!("BSP {} cluster {cluster}: a block names a subpart its model lacks", bsp.bsp));
                    continue;
                };
                if vertices.is_empty() {
                    continue;
                }
                if out.bytes + vertices.len() as u64 > DECORATOR_BYTES_LIMIT {
                    out.left_out += 1;
                    continue;
                }
                out.bytes += vertices.len() as u64;
                let count = vertices.len() as u32 / DECORATOR_STRIDE;
                let mut values = draw.values.clone();
                let [x, y, z] = block.bounds_min;
                let [sx, sy, sz] = block.bounds_size;
                values.push(("instance_compression_offset".to_owned(), [x, y, z, 1.0]));
                values.push(("instance_compression_scale".to_owned(), [sx, sy, sz, 1.0]));
                let material = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry {
                    passes: Arc::new(ReachDecoratorMaterial {
                        pass: draw.pass.clone(),
                        interface: Arc::clone(&draw.interface),
                        stages: Arc::clone(&draw.stages),
                        texture: draw.texture.clone(),
                        values,
                        stops: Arc::clone(&out.stops),
                    }),
                });
                let lo = [x, y, z];
                let hi = [x + sx, y + sy, z + sz];
                let bounds = Aabb { min: [lo[0] - 2.0, lo[1] - 2.0, lo[2] - 2.0], max: [hi[0] + 2.0, hi[1] + 2.0, hi[2] + 2.0] };
                scene.meshes.push(MeshEntry {
                    desc: MeshDesc {
                        layout: layout.clone(),
                        vertices: Arc::from(vertices),
                        indices: Arc::from((0..count).collect::<Vec<u32>>()),
                        parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                        streams: Vec::new(),
                        bounds,
                    },
                });
                let last = usize::try_from(definition.max_valid_lod.max(0)).unwrap_or(0).min(3);
                let end = definition.lods[last].end;
                // `render_decorators` drops a block past its last level's end
                // plus its radius (early cull 0 in the preview); within it
                // the shader's own fade applies.
                let fade = if end > 0.0 {
                    let disappear = end + block.radius;
                    FadeRange { distance: Some(crate::app::model_preview::next::scene::instance::DistanceFade::Linear { begin: disappear - 1e-3, disappear }), ..FadeRange::default() }
                } else {
                    FadeRange::default()
                };
                scene.instances.push(Instance {
                    mesh: MeshId(scene.meshes.len() as u32 - 1),
                    transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade,
                    cluster: Some((bsp.bsp, cluster as u16)),
                    tags: DrawableTags::DECORATOR,
                    pick: PickId::new(DECORATOR_PICK_KIND, out.blocks as u32),
                });
                out.blocks += 1;
                out.instances += usize::from(block.count);
            }
        }
    }
    if out.left_out > 0 {
        out.notes.push(format!("{} decorator blocks past {} MiB left out", out.left_out, DECORATOR_BYTES_LIMIT >> 20));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
    use blam_tags::render_model::RenderVertex;

    /// The instance's inputs as the GL preview feeds them: the packed
    /// position as its bits, the aux bytes as floats, the quaternion's snorm
    /// bytes over 127, the light bytes as they are; the layout covers the
    /// stride with POSITION1 the one integer input.
    #[test]
    fn instance_inputs_follow_the_dx11_declaration() {
        let instance: [u8; 16] = [1, 2, 3, 4, 200, 0, 64, 1, 127, 0x81, 0, 64, 10, 20, 30, 140];
        let inputs = instance_inputs(&instance);
        assert_eq!(inputs.len() + 36, DECORATOR_STRIDE as usize);
        assert_eq!(&inputs[0..4], &[1, 2, 3, 4]);
        let float = |at: usize| f32::from_le_bytes(inputs[at..at + 4].try_into().unwrap());
        assert_eq!((float(4), float(12), float(16)), (200.0, 64.0, 1.0));
        assert_eq!(float(20), 1.0, "127 / 127");
        assert_eq!(float(24), -1.0, "-127 / 127");
        assert_eq!(&inputs[36..40], &[10, 20, 30, 140]);
        let layout = try_decorator_layout().expect("every decorator semantic has a location");
        assert_eq!(layout.attributes.len(), 7);
        let position1 = layout.attributes.iter().find(|a| a.offset == 36).unwrap();
        assert_eq!(position1.format, VertexFormat::Uint32);
        assert_eq!(decorator_shader_file(0), Some("decorator_wind_billboard"));
        assert_eq!(decorator_shader_file(7), None);
    }

    /// A block of two instances of types 0 and 1 repeats each type's
    /// triangle once; an instance naming a missing subpart refuses the
    /// block (the control: a one-subpart model).
    #[test]
    fn blocks_expand_each_instance_by_its_type() {
        let zero = RealVector3d { i: 0.0, j: 0.0, k: 0.0 };
        let uv = RealPoint2d { x: 0.0, y: 0.0 };
        let v = |x: f32| RenderVertex {
            position: RealPoint3d { x, y: 0.0, z: 0.0 },
            texcoord: uv,
            normal: RealVector3d { i: 0.0, j: 0.0, k: 1.0 },
            tangent: zero,
            binormal: zero,
            node_indices: [0; 4],
            node_weights: [0.0; 4],
            lightmap_texcoord: uv,
            vert_color: zero,
        };
        let geometry = DecoratorSubpartGeometry { vertices: vec![v(0.0), v(1.0), v(2.0), v(3.0)], subpart_indices: vec![vec![0, 1, 2], vec![1, 2, 3]] };
        let mut buffer = vec![0u8; 32];
        buffer[7] = 0;
        buffer[16 + 7] = 1;
        let block = ReachDecoratorBlock { count: 2, byte_offset: 0, ..Default::default() };
        let bytes = expand_block(&block, &buffer, &geometry).unwrap();
        assert_eq!(bytes.len(), 6 * DECORATOR_STRIDE as usize);
        let x_of = |vertex: usize| f32::from_le_bytes(bytes[vertex * 88..vertex * 88 + 4].try_into().unwrap());
        assert_eq!((x_of(0), x_of(3)), (0.0, 1.0), "the second instance starts its own type's triangle");
        let one = DecoratorSubpartGeometry { subpart_indices: vec![vec![0, 1, 2]], ..geometry };
        assert!(expand_block(&block, &buffer, &one).is_none());
    }

    /// Mode 9 stamps 0xA0 and the decal system's mode 10 then stays off the
    /// decorator (bit 5); the stage carries the reference.
    #[test]
    fn decorators_stamp_bits_seven_and_five() {
        let state = decorator_state(false);
        assert_eq!(state.stencil, super::super::level_frame::reach_stencil_mode(9));
        assert_eq!(state.cull, CullKey::BACK);
        assert_eq!(decorator_state(true).cull, CullKey::NONE);
        let s = state.stencil.state();
        let stamped = DECORATOR_STENCIL_REFERENCE & s.write_mask;
        assert_eq!(stamped, 0xA0);
        let decals = super::super::level_frame::reach_stencil_mode(10).state();
        assert_eq!(stamped & decals.read_mask, 0x20, "mode 10 fails here");
        assert_eq!(decorator_stage().stencil_reference, DECORATOR_STENCIL_REFERENCE);
    }
}
