//! Halo CE's structure decals on the wgpu renderer: CE-E's decal meshes
//! (`Halo1Decals::meshes`, the runtime decals the sbsp postprocess rebuilds,
//! clipped to the structure as `decal_new` does) drawn as the game's decal
//! batches.
//!
//! The game (3-ce §E.5, `_rasterizer_decals_begin` MCC `0x842880`,
//! `rasterizer_decals_batch_flush` `0x843760`, `set_decal_shader`
//! `0x85B750`): per rendered cluster, by layer, in the frame's order
//! (layers light and alpha-tested before the diffuse multiply, primary and
//! secondary after it, water after the water groups: 1-ce §1.2).
//! `vsh/decal.vsh` + `fx/decal_shader.psh`; texture 0 the `map`'s image,
//! clamped, linear with linear mips; colour write RGBA for blend functions
//! 1 and 2, RGB otherwise; the blend of the framebuffer blend function;
//! depth GE, not written; depth bias 922 (0.000055 × (2²⁴ − 1)), toward the
//! camera under reversed depth; back faces culled (CCW). Pixel c0 selects
//! the shader's branch by function; c1.x is the alpha reference: 127/255 +
//! 0.001 for layer alpha-tested, 0.001 for the others while the view's
//! atmospheric maximum density is 1 (`filthy_decal_fog_hack_enabled`),
//! else 0.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalMesh;

use super::level_view::CeLevelView;
use super::materials::{image_texture, put_register, solid};
use super::structure::{CeLinkedPass, CeStructureBuilder, put_view};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
#[cfg(test)]
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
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
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_shade::hlsl::wgpu_layout::attribute_location;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use blam_tags::bitmap::SamplerKind;

/// Decal layers light (2) and alpha-tested (3): before the diffuse texture
/// pass (pass 9).
pub const DECAL_EARLY: EntryName = EntryName("ce decals light, alpha-tested");
/// Decal layers primary (0) and secondary (1): after it (pass 11).
pub const DECAL_LATE: EntryName = EntryName("ce decals primary, secondary");
/// Decal layer water (4): after the water groups (pass 19).
pub const DECAL_WATER: EntryName = EntryName("ce decals water");

const DECAL_VERTEX: &str = "decal.vsh";
const DECAL_PIXEL: &str = "decal_shader.psh";

/// The decal layer `alpha-tested`.
const ALPHA_TESTED_LAYER: u8 = 3;

/// `rasterizer_dx9_set_decal_zbias`'s 0.000055 as MCC's D3D11 state layer
/// hands it over: `trunc(value × (2²⁴ − 1))` (3-ce §E.5).
pub const DECAL_DEPTH_BIAS: i32 = 922;

/// Bytes of a decal vertex: position, colour (as floats), texcoord.
pub const DECAL_STRIDE: u32 = 36;

/// The stage a layer draws in.
pub fn decal_entry(layer: u8) -> EntryName {
    match layer {
        2 | ALPHA_TESTED_LAYER => DECAL_EARLY,
        4 => DECAL_WATER,
        _ => DECAL_LATE,
    }
}

/// The decal vertex at the fixed locations the translated `decal.vsh`
/// reads by semantic: `POSITION0`, `COLOR0`, `TEXCOORD0`. The game's
/// 20-byte `d3dve_decal` packs colour and uv into bytes; these are their
/// values as the shader receives them.
pub fn decal_layout() -> VertexLayout {
    let at = |semantic: &str| attribute_location(semantic).expect("a semantic of the fixed table");
    VertexLayout {
        stride: DECAL_STRIDE,
        attributes: vec![
            VertexAttribute { location: at("POSITION0"), format: VertexFormat::Float32x3, offset: 0 },
            VertexAttribute { location: at("COLOR0"), format: VertexFormat::Float32x4, offset: 12 },
            VertexAttribute { location: at("TEXCOORD0"), format: VertexFormat::Float32x2, offset: 28 },
        ],
    }
}

/// `mesh`'s colour as the shader's `va_color`: the `(a, r, g, b)` bytes
/// as RGBA in 0..1.
pub fn decal_color(mesh: &Halo1DecalMesh) -> [f32; 4] {
    let [a, r, g, b] = mesh.color.map(|byte| f32::from(byte) / 255.0);
    [r, g, b, a]
}

/// `mesh`'s vertices as [`decal_layout`] records.
pub fn decal_vertices(mesh: &Halo1DecalMesh) -> Vec<u8> {
    let color = decal_color(mesh);
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * DECAL_STRIDE as usize);
    for v in &mesh.vertices {
        for value in v.position.iter().chain(&color).chain(&v.texcoord) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// The blend of framebuffer blend function `function`
/// (`rasterizer_set_framebuffer_blend_function` MCC `0x840350`, tables
/// `0xB32168`/`0xB3218C`/`0xB321B0`), and the colour channels a decal batch
/// writes (RGBA for multiply and double multiply).
pub fn decal_blend(function: u8) -> (wgpu::BlendState, u8) {
    use wgpu::{BlendFactor as F, BlendOperation as O};
    let (src_factor, dst_factor, operation) = match function {
        0 => (F::SrcAlpha, F::OneMinusSrcAlpha, O::Add),
        1 => (F::Dst, F::Zero, O::Add),
        2 => (F::Dst, F::Src, O::Add),
        3 => (F::One, F::One, O::Add),
        4 => (F::One, F::One, O::ReverseSubtract),
        5 => (F::One, F::One, O::Min),
        6 => (F::One, F::One, O::Max),
        _ => (F::One, F::OneMinusSrcAlpha, O::Add),
    };
    let component = wgpu::BlendComponent { src_factor, dst_factor, operation };
    let rgb = wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE;
    let mask = if matches!(function, 1 | 2) { wgpu::ColorWrites::ALL } else { rgb };
    (wgpu::BlendState { color: component, alpha: component }, mask.bits() as u8)
}

/// Pixel c0, the branch selector (`set_decal_shader`): alpha blend → w;
/// multiply and component min → y; double multiply → z; add, subtract and
/// component max → x; alpha-multiply add → none.
pub fn decal_branch(function: u8) -> [f32; 4] {
    match function {
        0 => [0.0, 0.0, 0.0, 1.0],
        1 | 5 => [0.0, 1.0, 0.0, 0.0],
        2 => [0.0, 0.0, 1.0, 0.0],
        3 | 4 | 6 => [1.0, 0.0, 0.0, 0.0],
        _ => [0.0; 4],
    }
}

/// Pixel c1.x for a decal of `layer` when the view's atmospheric maximum
/// density is `atmospheric_density` (3-ce §E.5).
pub fn decal_alpha_reference(layer: u8, atmospheric_density: f32) -> f32 {
    if layer == ALPHA_TESTED_LAYER {
        127.0 / 255.0 + 0.001
    } else if atmospheric_density == 1.0 {
        0.001
    } else {
        0.0
    }
}

/// The state of a decal batch of `function`.
pub fn decal_state(function: u8) -> PassState {
    let (blend, mask) = decal_blend(function);
    PassState {
        blend: [BlendKey::new(Some(blend)); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual),
        bias: DepthBiasKey::new(DECAL_DEPTH_BIAS, 0.0),
        write_mask: [mask; 4],
        // `_rasterizer_decals_begin`: cull CCW, as the structure's passes
        // (the decal fan is CW from the front, as structure triangles are).
        cull: crate::app::model_preview::next::games::halo_ce::structure::STRUCTURE_CULL,
        ..PassState::opaque()
    }
}

/// One decal batch's material: the blend function, layer and image every
/// decal of the batch shares.
pub struct CeDecalMaterial {
    entry: EntryName,
    layer: u8,
    pass: PassRef,
    linked: Arc<CeLinkedPass>,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    view: Option<Arc<CeLevelView>>,
}

impl CeDecalMaterial {

    fn block_for(&self, draw: &DrawContext<'_>) -> Vec<u8> {
        let mut bytes = self.block.clone();
        let block = &self.linked.block;
        put_view(&mut bytes, block, draw.view);
        let density = self.view.as_ref().map_or(0.0, |view| view.fog(draw.view).atmospheric_density);
        put_register(&mut bytes, block, 1, [decal_alpha_reference(self.layer, density), 0.0, 0.0, 0.0]);
        bytes
    }
}

impl MaterialPasses for CeDecalMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == self.entry).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == self.entry { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == self.entry).then(|| self.block_for(draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.linked.vertex, &self.linked.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// What a decal batch is keyed by (`rasterizer_decals_batch_add_decal`:
/// blend function, map and image; the layer picks the stage).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BatchKey {
    layer: u8,
    blend_function: u8,
    map: Option<String>,
    bitmap_index: usize,
}

impl CeStructureBuilder {
    /// The material of decals like `mesh`.
    pub fn decal(&mut self, mesh: &Halo1DecalMesh) -> Result<CeDecalMaterial, String> {
        let linked = self.shaders.pass(DECAL_VERTEX, DECAL_PIXEL)?;
        let image = mesh.map.as_ref().and_then(|map| self.image(&map.path, SamplerKind::Texture2D, mesh.bitmap_index));
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let texture = match &image {
            Some(image) => MaterialTexture { sampler, ..image_texture(image) },
            None => solid(InterfaceTextureKind::D2, None),
        };
        let textures = linked
            .interface
            .textures
            .iter()
            .map(|binding| if binding.name == "s0" { texture.clone() } else { solid(binding.kind, None) })
            .collect();
        let mut block = vec![0u8; linked.block.size as usize];
        put_register(&mut block, &linked.block, 0, decal_branch(mesh.blend_function));
        Ok(CeDecalMaterial {
            entry: decal_entry(mesh.layer),
            layer: mesh.layer,
            pass: PassRef {
                vertex: linked.vertex.id(),
                fragment: Some(linked.pixel.id()),
                layout: decal_layout().id(),
                interface: Some(linked.interface.clone()),
                state: decal_state(mesh.blend_function),
            },
            linked,
            textures,
            block,
            view: self.fog.clone(),
        })
    }
}

/// What [`ce_place_decals`] added.
#[derive(Debug, Clone, Default)]
pub struct PlacedDecals {
    /// Scene instances added, in order: one per (cluster, batch).
    pub instances: std::ops::Range<u32>,
    pub materials: Vec<Arc<CeDecalMaterial>>,
    /// Decal meshes drawn.
    pub decals: usize,
    pub notes: Vec<String>,
}

impl std::fmt::Debug for CeDecalMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CeDecalMaterial").field("entry", &self.entry).field("layer", &self.layer).finish()
    }
}

/// `decals` into `scene`: a material per batch key, and per cluster and
/// batch one mesh holding its decals in list order, placed once as a
/// [`DrawableTags::DECAL`] instance of the cluster (the game draws a
/// cluster's decals when the cluster is rendered). `pick` names each
/// instance.
pub(in crate::app::model_preview) fn ce_place_decals(
    builder: &mut CeStructureBuilder,
    decals: &[Halo1DecalMesh],
    scene: &mut Scene,
    mut pick: impl FnMut(u32) -> PickId,
) -> PlacedDecals {
    let first = scene.instances.len() as u32;
    let mut out = PlacedDecals::default();
    let mut materials: HashMap<BatchKey, Option<MaterialId>> = HashMap::new();
    // (bsp, cluster, material) → vertices, indices, bounds, in list order.
    type DecalGroup = ((u8, u16, MaterialId), Vec<u8>, Vec<u32>, Aabb);
    let mut groups: Vec<DecalGroup> = Vec::new();
    for mesh in decals {
        if mesh.vertices.is_empty() || mesh.indices.is_empty() {
            continue;
        }
        let key = BatchKey { layer: mesh.layer, blend_function: mesh.blend_function, map: mesh.map.as_ref().map(|m| m.path.clone()), bitmap_index: mesh.bitmap_index };
        let material = *materials.entry(key).or_insert_with(|| match builder.decal(mesh) {
            Ok(material) => {
                let id = MaterialId(scene.materials.len() as u32);
                let material = Arc::new(material);
                scene.materials.push(MaterialEntry { passes: material.clone() });
                out.materials.push(material);
                Some(id)
            }
            Err(why) => {
                out.notes.push(format!("decal {}: {why}", mesh.definition.path));
                None
            }
        });
        let Some(material) = material else { continue };
        let group_key = (mesh.bsp, mesh.cluster, material);
        let at = match groups.iter().position(|(known, ..)| *known == group_key) {
            Some(at) => at,
            None => {
                groups.push((group_key, Vec::new(), Vec::new(), Aabb::EMPTY));
                groups.len() - 1
            }
        };
        let (_, vertices, indices, bounds) = &mut groups[at];
        let base = (vertices.len() / DECAL_STRIDE as usize) as u32;
        vertices.extend(decal_vertices(mesh));
        indices.extend(mesh.indices.iter().map(|&i| base + i));
        *bounds = bounds.union(Aabb::from_points(mesh.vertices.iter().map(|v| v.position)));
        out.decals += 1;
    }
    for ((bsp, cluster, material), vertices, indices, bounds) in groups {
        let mesh = MeshId(scene.meshes.len() as u32);
        let count = indices.len() as u32;
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: decal_layout(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds,
            },
        });
        let index = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: Some((bsp, cluster)),
            tags: DrawableTags::DECAL,
            pick: pick(index - first),
        });
        scene.bounds = scene.bounds.union(bounds);
    }
    out.instances = first..scene.instances.len() as u32;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blend table, read from the image: each function's factors and
    /// operation, RGBA written for the two multiplies only.
    #[test]
    fn blends_follow_the_framebuffer_table() {
        let (multiply, mask) = decal_blend(1);
        assert_eq!((multiply.color.src_factor, multiply.color.dst_factor), (wgpu::BlendFactor::Dst, wgpu::BlendFactor::Zero));
        assert_eq!(mask, wgpu::ColorWrites::ALL.bits() as u8);
        let (double, _) = decal_blend(2);
        assert_eq!(double.color.dst_factor, wgpu::BlendFactor::Src);
        let (subtract, mask) = decal_blend(4);
        assert_eq!(subtract.color.operation, wgpu::BlendOperation::ReverseSubtract);
        assert_eq!(mask & wgpu::ColorWrites::ALPHA.bits() as u8, 0, "RGB only");
        assert_eq!(decal_blend(6).0.color.operation, wgpu::BlendOperation::Max);
        assert_eq!(decal_blend(7).0.color.dst_factor, wgpu::BlendFactor::OneMinusSrcAlpha);
        // Must disagree: alpha blend is not add.
        assert_ne!(decal_blend(0).0, decal_blend(3).0);
    }

    /// The branch selector and alpha reference of `set_decal_shader`.
    #[test]
    fn constants_follow_set_decal_shader() {
        assert_eq!(decal_branch(0), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(decal_branch(5), decal_branch(1));
        assert_eq!(decal_branch(6), decal_branch(3));
        assert_eq!(decal_branch(7), [0.0; 4]);
        assert!((decal_alpha_reference(3, 0.0) - (127.0 / 255.0 + 0.001)).abs() < 1e-6);
        assert_eq!(decal_alpha_reference(0, 1.0), 0.001);
        assert_eq!(decal_alpha_reference(0, 0.5), 0.0);
        assert_eq!((decal_entry(2), decal_entry(3), decal_entry(0), decal_entry(1), decal_entry(4)), (DECAL_EARLY, DECAL_EARLY, DECAL_LATE, DECAL_LATE, DECAL_WATER));
        let state = decal_state(3);
        assert!(!state.depth_write && state.bias != DepthBiasKey::NONE);
        assert_eq!(state.cull, CullKey::FRONT, "culled CCW as the game does: wgpu's front under the y turn");
        assert_eq!(state.cull, crate::app::model_preview::next::games::halo_ce::structure::fog_pass_state().cull, "decals cull as the structure's passes");
    }

    /// 36-byte records: position, the `(a, r, g, b)` colour as RGBA, uv.
    #[test]
    fn decal_records_carry_rgba() {
        use blam_sim::structures::structure_runtime_decals_halo1::Halo1DecalVertex;
        use blam_sim::tag_files::TagRef;
        let mesh = Halo1DecalMesh {
            runtime_decal: 0,
            scenario_decal: 0,
            definition: TagRef { group: "decal".to_owned(), path: "d".to_owned() },
            bsp: 0,
            cluster: 2,
            layer: 0,
            blend_function: 1,
            map: None,
            sequence: 0,
            bitmap_index: 0,
            color: [255, 51, 102, 0],
            vertices: vec![Halo1DecalVertex { position: [1.0, 2.0, 3.0], texcoord: [0.5, 0.25] }],
            indices: vec![0, 0, 0],
            triangle_planes: vec![[0.0, 0.0, 1.0, 0.0]],
            against_polygon: 0,
            wrapped_polygons: 0,
            radius: 1.0,
            intensity: 255,
            lifetime: 0.0,
            decay: 0.0,
            pages: 0,
            cache_id: None,
            locked: true,
        };
        let bytes = decal_vertices(&mesh);
        assert_eq!(bytes.len(), DECAL_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(12), float(16), float(24), float(28)), (1.0, 0.2, 0.4, 1.0, 0.5));
        let layout = decal_layout();
        let end: u32 = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, layout.stride);
    }

    /// With the CE kit: the decal pair translates, links and validates in
    /// naga, and its block holds the pixel registers the constants go to.
    #[test]
    fn the_decal_stages_validate_in_naga() {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe) else {
            eprintln!("the_decal_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let linked = builder.shaders.pass(DECAL_VERTEX, DECAL_PIXEL).expect("the decal pair links");
        for (stage, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { panic!("GLSL stages") };
            if let Err(why) = naga_check(source, kind) {
                panic!("{why}\n{source}");
            }
        }
        let mut block = vec![0u8; linked.block.size as usize];
        put_register(&mut block, &linked.block, 0, [1.0, 2.0, 3.0, 4.0]);
        assert!(block.iter().any(|&b| b != 0), "c0 lands in the block");
        eprintln!("NOTE decal block: {:?}", linked.block.members.iter().map(|m| &m.name).collect::<Vec<_>>());
    }
}
