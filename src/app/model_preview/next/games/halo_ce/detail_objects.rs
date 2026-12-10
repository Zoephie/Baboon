//! Halo CE's baked detail objects on the wgpu renderer: CE-E's decode of
//! `sbsp.detail objects` (`structures::structure_detail_objects_halo1`)
//! drawn as the game draws them (2-ce §4.3, `structure_render_detail_objects`
//! MCC `0x891C10`, pass 20).
//!
//! - Cells of 8 units; the camera's cell is `int(camera / 8 − 0.5)` per
//!   axis (truncation); drawn: the cells within one of it on every axis
//!   (at most 27 per layer). The window is chosen per view
//!   ([`CeDetailObjects::visible`]).
//! - Each instance is six vertices (corners 0, 1, 2, 0, 2, 3): position,
//!   colour (the instance's r5g6b5), data `(frame, type, corner, 1)` as the
//!   shader reads the D3DCOLOR bytes.
//! - `vsh/detail_object_type0.vsh` (screen-facing) or `type1` (viewer-
//!   facing) by the collection's `collection type`; pixel
//!   `fx/eff_normal_tint_alpha_blend.psh`, whose `eff_common.h` with
//!   `_shader_framebuffer_blend_function_alpha_blend` is `rgb = t0.rgb ×
//!   D0.rgb, a = t0.a × D0.a` ([`EFF_ALPHA_BLEND`], the source transcribed:
//!   the CE translator does not take its `void main(…, out float4 oColor)`
//!   form); texture 0 the collection's sprite plate, clamped, linear.
//! - Constants: c13 = (255.01, 0, 1, 1); c14 = (8, 8, 8, 0.4); c15–c18 the
//!   corners (1, 1, 0.5, 0), (0, 1, −0.5, 0), (0, 0, −0.5, 1), (1, 0, 0.5,
//!   1); c19 + type = (far/(far − near), −1/(far − near), bitmap width ×
//!   size, bitmap height × size); c27/c28 the eye's right and up; c29 + n
//!   sprite n's (left, top, right − left, bottom − top), every sequence's
//!   sprites in order.
//! - State: cull none; RGB written; blend SRCALPHA, INVSRCALPHA; no alpha
//!   test; depth GE, not written.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1DetailCollection, Halo1LevelAssembly};

use super::materials::{clamp_bilinear, image_texture, put, solid, view_axes};
use super::stages::{LinkedStages, PIXEL_VARYINGS, link};
use super::structure::{CeStructureBuilder, put_view};
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey};
use crate::app::model_preview::next::gpu::{PassState, ShaderId};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId,
    MeshPart, PartKind, PassRef, PickId, Scene, VertexKind,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageKind, StageView, TargetRef, TargetSet};
use crate::app::model_preview::next::stages::StageDesc;
use crate::app::model_preview::next::scene::VisibleSet;
use crate::core::hlsl::wgpu::attribute_location;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, UniformBlock};
use crate::core::shader_translate::{SamplerKind, wgpu_pixel_stage};

/// The detail objects' pass.
pub const DETAIL_OBJECTS: EntryName = EntryName("ce detail objects");
/// Their instances' tag: drawn only by their own stage (bit 18 is free of
/// every named tag and of FX's particles, bit 16).
pub const DETAIL_TAG: DrawableTags = DrawableTags(1 << 18);
/// The pick kind of a detail-object cell's instances.
pub const DETAIL_PICK_KIND: u8 = 9;

/// Bytes of a detail-object vertex: position, colour, data (as floats).
pub const DETAIL_STRIDE: u32 = 44;

const DETAILOBJ_OFFSET: u32 = 13;
const CORNER_DATA: u32 = DETAILOBJ_OFFSET + 2;
const TYPE_DATA: u32 = 19;
const EYE_XFORM: u32 = 27;
const FRAME_DATA: u32 = 29;
/// The register array's size (`k_max_vertex_shader_constants`).
const REGISTERS: u32 = 218;
/// Types fit between c19 and the eye rows at c27.
const MAXIMUM_TYPES: usize = (EYE_XFORM - TYPE_DATA) as usize;

/// `eff_normal_tint_alpha_blend.psh` (`eff_common.h` with
/// `_shader_framebuffer_blend_function_alpha_blend`, no second map, no
/// z-sprite, no nonlinear tint) in the CE translator's GL form.
pub const EFF_ALPHA_BLEND: &str = "#version 330
in vec4 v_color0;
in vec4 v_tc0;
out vec4 out_color;
uniform sampler2D s0;
void main() {
    vec4 t0 = texture(s0, v_tc0.xy);
    out_color = vec4(t0.rgb * v_color0.rgb, t0.a * v_color0.a);
}
";

/// c15–c18 (2-ce §4.3).
const CORNERS: [[f32; 4]; 4] = [[1.0, 1.0, 0.5, 0.0], [0.0, 1.0, -0.5, 0.0], [0.0, 0.0, -0.5, 1.0], [1.0, 0.0, 0.5, 1.0]];

/// The detail-object vertex at the fixed locations the translated stages
/// read: `POSITION0`, `COLOR0`, `COLOR1`.
pub fn detail_layout() -> VertexLayout {
    let at = |semantic: &str| attribute_location(semantic).expect("a semantic of the fixed table");
    VertexLayout {
        stride: DETAIL_STRIDE,
        attributes: vec![
            VertexAttribute { location: at("POSITION0"), format: VertexFormat::Float32x3, offset: 0 },
            VertexAttribute { location: at("COLOR0"), format: VertexFormat::Float32x4, offset: 12 },
            VertexAttribute { location: at("COLOR1"), format: VertexFormat::Float32x4, offset: 28 },
        ],
    }
}

/// The camera's cell (`int(camera / 8 − 0.5)`, truncated).
pub fn camera_cell(camera: [f32; 3]) -> [i32; 3] {
    camera.map(|axis| (axis / 8.0 - 0.5) as i32)
}

/// Whether `cell` is drawn from a camera in `camera` (within one on every
/// axis).
pub fn cell_drawn(cell: [i16; 3], camera: [i32; 3]) -> bool {
    (0..3).all(|k| (i32::from(cell[k]) - camera[k]).abs() <= 1)
}

/// The six vertices of one instance at `position`, colour `rgb`, sprite
/// `frame` of type `type_index`.
pub fn detail_vertices(position: [f32; 3], rgb: [u8; 3], frame: usize, type_index: usize, out: &mut Vec<u8>) {
    let color = [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0];
    for corner in [0u8, 1, 2, 0, 2, 3] {
        let data = [frame as f32 / 255.0, type_index as f32 / 255.0, f32::from(corner) / 255.0, 1.0];
        for value in position.iter().chain(&color).chain(&data) {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
}

/// The pass state (module doc).
pub fn detail_state() -> PassState {
    let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
    let rgb = (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8;
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual),
        cull: CullKey::NONE,
        write_mask: [rgb; 4],
        ..PassState::opaque()
    }
}

/// A collection's sprite plate: each sprite's rectangle in sequence order,
/// each sequence's page, and each page's size.
struct SpritePlate {
    sprites: Vec<[f32; 4]>,
    sequence_pages: Vec<usize>,
    page_sizes: Vec<[f32; 2]>,
}

fn read_plate(builder: &CeStructureBuilder, path: &str) -> Result<SpritePlate, String> {
    let tag = builder.reader.load(path, "bitmap", *b"bitm").map_err(|error| error.to_string())?;
    let root = tag.root();
    let mut plate = SpritePlate { sprites: Vec::new(), sequence_pages: Vec::new(), page_sizes: Vec::new() };
    for sequence in elements(root, "sequences") {
        let sprites = elements(sequence, "sprites");
        plate.sequence_pages.push(sprites.first().and_then(|s| s.read_int_any("bitmap index")).map_or(0, |i| usize::try_from(i).unwrap_or(0)));
        for sprite in sprites {
            let r = |name: &str| sprite.read_real(name).unwrap_or(0.0);
            plate.sprites.push([r("left"), r("top"), r("right") - r("left"), r("bottom") - r("top")]);
        }
    }
    for bitmap in elements(root, "bitmaps") {
        let size = |name: &str| bitmap.read_int_any(name).unwrap_or(0) as f32;
        plate.page_sizes.push([size("width"), size("height")]);
    }
    Ok(plate)
}

/// One collection's material on one page of its sprite plate.
pub struct CeDetailMaterial {
    vertex: ShaderStage,
    pixel: ShaderStage,
    pass: PassRef,
    block: UniformBlock,
    bytes: Vec<u8>,
    textures: Vec<MaterialTexture>,
}

impl std::fmt::Debug for CeDetailMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CeDetailMaterial").finish_non_exhaustive()
    }
}

impl CeDetailMaterial {
    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.vertex.clone());
        cache.register(self.pixel.clone());
    }

    fn block_for(&self, draw: &DrawContext<'_>) -> Vec<u8> {
        let mut bytes = self.bytes.clone();
        put_view(&mut bytes, &self.block, draw.view);
        let [right, up, _] = view_axes(draw.view);
        put(&mut bytes, &self.block, "c", EYE_XFORM, &[right[0], right[1], right[2], 0.0]);
        put(&mut bytes, &self.block, "c", EYE_XFORM + 1, &[up[0], up[1], up[2], 0.0]);
        bytes
    }
}

impl MaterialPasses for CeDetailMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        (entry == DETAIL_OBJECTS).then(|| self.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == DETAIL_OBJECTS { self.textures.clone() } else { Vec::new() }
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        (entry == DETAIL_OBJECTS).then(|| self.block_for(draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.pixel].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The level's detail objects, placed.
#[derive(Debug, Default)]
pub struct CeDetailObjects {
    pub instances: std::ops::Range<u32>,
    /// Per instance (from `instances.start`): its cell.
    pub cells: Vec<[i16; 3]>,
    pub materials: Vec<Arc<CeDetailMaterial>>,
    /// Detail objects placed.
    pub placed: usize,
    pub notes: Vec<String>,
}

impl CeDetailObjects {
    /// The instances drawn from a camera at `camera` (the cell window).
    pub fn visible(&self, camera: [f32; 3]) -> Vec<(u32, f32)> {
        let cell = camera_cell(camera);
        self.cells.iter().enumerate().filter(|(_, c)| cell_drawn(**c, cell)).map(|(k, _)| (self.instances.start + k as u32, 1.0)).collect()
    }
}

/// The detail-object stage of a view: `instances` (the cell window) from
/// `view`, blended over the frame, testing the depth.
pub fn ce_detail_stage(view: crate::app::model_preview::next::camera::View, instances: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: "detail objects",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DETAIL_TAG, pass: PassFilter::All },
        entry: DETAIL_OBJECTS,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

impl CeStructureBuilder {
    /// Collection `collection`'s material on page `page`.
    fn detail_material(&mut self, collection: &Halo1DetailCollection, plate: &SpritePlate, page: usize) -> Result<CeDetailMaterial, String> {
        let file = if collection.screen_facing { "detail_object_type0.vsh" } else { "detail_object_type1.vsh" };
        let vertex = self.shaders.vertex_text(file)?;
        let (pixel, pixel_interface) = wgpu_pixel_stage(EFF_ALPHA_BLEND, &PIXEL_VARYINGS)?;
        let LinkedStages { vertex, pixel, block, interface } = link(&vertex, &pixel, &pixel_interface).map_err(|why| format!("{file} + eff_normal_tint_alpha_blend: {why}"))?;
        let mut bytes = vec![0u8; block.size as usize];
        put(&mut bytes, &block, "c", DETAILOBJ_OFFSET, &[255.01, 0.0, 1.0, 1.0]);
        put(&mut bytes, &block, "c", DETAILOBJ_OFFSET + 1, &[8.0, 8.0, 8.0, 0.4]);
        for (k, corner) in CORNERS.iter().enumerate() {
            put(&mut bytes, &block, "c", CORNER_DATA + k as u32, corner);
        }
        for (t, kind) in collection.types.iter().enumerate().take(MAXIMUM_TYPES) {
            let span = kind.far_fade_distance - kind.near_fade_distance;
            let (a, b) = if span != 0.0 { (kind.far_fade_distance / span, -1.0 / span) } else { (1.0, 0.0) };
            let sequence_page = usize::try_from(kind.sequence_index).ok().and_then(|s| plate.sequence_pages.get(s)).copied().unwrap_or(0);
            let [w, h] = plate.page_sizes.get(sequence_page).copied().unwrap_or([0.0; 2]);
            put(&mut bytes, &block, "c", TYPE_DATA + t as u32, &[a, b, w * kind.size, h * kind.size]);
        }
        for (n, sprite) in plate.sprites.iter().enumerate().take((REGISTERS - FRAME_DATA) as usize) {
            put(&mut bytes, &block, "c", FRAME_DATA + n as u32, sprite);
        }
        let image = collection.sprite_plate.as_ref().and_then(|plate| self.image(&plate.path, SamplerKind::Texture2D, page));
        let texture = match &image {
            Some(image) => MaterialTexture { sampler: clamp_bilinear(), ..image_texture(image) },
            None => solid(InterfaceTextureKind::D2, None),
        };
        let textures = interface.textures.iter().map(|binding| if binding.name == "s0" { texture.clone() } else { solid(binding.kind, None) }).collect();
        let vertex = ShaderStage { label: "ce detail object vertex", source: StageSource::Glsl { source: Arc::from(vertex), fragment: false }, entry: "main".to_owned() };
        let pixel = ShaderStage { label: "ce detail object pixel", source: StageSource::Glsl { source: Arc::from(pixel), fragment: true }, entry: "main".to_owned() };
        let pass = PassRef { vertex: vertex.id(), fragment: Some(pixel.id()), layout: detail_layout().id(), interface: Some(Arc::new(interface)), state: detail_state() };
        Ok(CeDetailMaterial { vertex, pixel, pass, block, bytes, textures })
    }
}

/// Every BSP's detail objects into `scene`: per layer (palette collection),
/// sprite page and cell, one mesh placed once, tagged [`DETAIL_TAG`].
pub(in crate::app::model_preview) fn ce_place_detail_objects(builder: &mut CeStructureBuilder, assembly: &Halo1LevelAssembly, scene: &mut Scene) -> CeDetailObjects {
    let mut out = CeDetailObjects { instances: scene.instances.len() as u32..scene.instances.len() as u32, ..CeDetailObjects::default() };
    let first = scene.instances.len() as u32;
    let mut plates: HashMap<u8, Option<SpritePlate>> = HashMap::new();
    let mut materials: HashMap<(u8, usize), Option<MaterialId>> = HashMap::new();
    // (layer, page, cell) → vertices, bounds.
    let mut groups: Vec<((u8, usize, [i16; 3]), Vec<u8>, Aabb)> = Vec::new();
    let mut index_of: HashMap<(u8, usize, [i16; 3]), usize> = HashMap::new();
    for bsp in &assembly.bsps {
        for instance in &bsp.detail_objects.instances {
            let Some(collection) = assembly.detail_collections.get(usize::from(instance.layer)).and_then(Option::as_ref) else { continue };
            if collection.types.len() > MAXIMUM_TYPES {
                out.notes.push(format!("{}: {} types, past the {MAXIMUM_TYPES} the constants hold", collection.tag.path, collection.types.len()));
                continue;
            }
            let Some(type_index) = instance.type_index(collection.types.len()) else { continue };
            let kind = &collection.types[type_index];
            let plate = plates.entry(instance.layer).or_insert_with(|| {
                let path = collection.sprite_plate.as_ref()?;
                match read_plate(builder, &path.path) {
                    Ok(plate) => Some(plate),
                    Err(why) => {
                        out.notes.push(format!("{}: {why}", path.path));
                        None
                    }
                }
            });
            let Some(plate) = plate.as_ref() else { continue };
            let page = usize::try_from(kind.sequence_index).ok().and_then(|s| plate.sequence_pages.get(s)).copied().unwrap_or(0);
            let material = *materials.entry((instance.layer, page)).or_insert_with(|| match builder.detail_material(collection, plate, page) {
                Ok(material) => {
                    let id = MaterialId(scene.materials.len() as u32);
                    let material = Arc::new(material);
                    scene.materials.push(MaterialEntry { passes: material.clone() });
                    out.materials.push(material);
                    Some(id)
                }
                Err(why) => {
                    out.notes.push(format!("{}: {why}", collection.tag.path));
                    None
                }
            });
            if material.is_none() {
                continue;
            }
            let key = (instance.layer, page, instance.cell);
            let at = *index_of.entry(key).or_insert_with(|| {
                groups.push((key, Vec::new(), Aabb::EMPTY));
                groups.len() - 1
            });
            let (_, vertices, bounds) = &mut groups[at];
            let frame = instance.frame(kind.first_frame, kind.frame_count);
            detail_vertices(instance.position, instance.color, frame, type_index, vertices);
            let reach = kind.size.max(0.0) * 64.0 + 1.0;
            let p = instance.position;
            *bounds = bounds.union(Aabb { min: [p[0] - reach, p[1] - reach, p[2] - reach], max: [p[0] + reach, p[1] + reach, p[2] + reach] });
            out.placed += 1;
        }
    }
    for ((layer, page, cell), vertices, bounds) in groups {
        let Some(Some(material)) = materials.get(&(layer, page)).copied() else { continue };
        let count = (vertices.len() / DETAIL_STRIDE as usize) as u32;
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: detail_layout(),
                vertices: Arc::from(vertices),
                indices: Arc::from((0..count).collect::<Vec<u32>>()),
                parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Transparent, sort: None }],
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
            cluster: None,
            tags: DETAIL_TAG,
            pick: PickId::new(DETAIL_PICK_KIND, index - first),
        });
        out.cells.push(cell);
    }
    out.instances = first..scene.instances.len() as u32;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The camera's cell truncates `camera / 8 − 0.5`, and the window is
    /// one cell each way; a cell two away is not drawn.
    #[test]
    fn the_cell_window_follows_the_camera() {
        assert_eq!(camera_cell([20.0, -3.0, 4.1]), [2, 0, 0]);
        assert!(cell_drawn([3, 1, 0], [2, 0, 0]));
        assert!(!cell_drawn([4, 0, 0], [2, 0, 0]), "two cells off");
        assert!(!cell_drawn([2, 0, 2], [2, 0, 0]), "two cells up");
    }

    /// Six vertices an instance, the data's x frame, y type, z corner in
    /// 0, 1, 2, 0, 2, 3 order (×255.01 in the shader gives back the
    /// integers by truncation).
    #[test]
    fn instances_are_six_corners() {
        let mut bytes = Vec::new();
        detail_vertices([1.0, 2.0, 3.0], [255, 0, 51], 7, 2, &mut bytes);
        assert_eq!(bytes.len(), 6 * DETAIL_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let corner = |v: usize| (float(v * DETAIL_STRIDE as usize + 36) * 255.01) as u32;
        assert_eq!((0..6).map(corner).collect::<Vec<_>>(), [0, 1, 2, 0, 2, 3]);
        assert_eq!((float(28) * 255.01) as u32, 7);
        assert_eq!((float(32) * 255.01) as u32, 2);
        assert!((float(20) - 0.2).abs() < 1e-6);
        let state = detail_state();
        assert_eq!(state.cull, CullKey::NONE);
        assert!(!state.depth_write);
    }

    /// With the CE kit: both detail-object vertex stages translate and link
    /// with the alpha-blend pixel stage and validate in naga.
    #[test]
    fn the_detail_stages_validate_in_naga() {
        use crate::core::hlsl::emit::Stage;
        use crate::core::hlsl::wgpu_tests::naga_check;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe) else {
            eprintln!("the_detail_stages_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let (pixel, interface) = wgpu_pixel_stage(EFF_ALPHA_BLEND, &PIXEL_VARYINGS).expect("the pixel stage");
        for file in ["detail_object_type0.vsh", "detail_object_type1.vsh"] {
            let vertex = builder.shaders.vertex_text(file).unwrap_or_else(|why| panic!("{file}: {why}"));
            let linked = link(&vertex, &pixel, &interface).unwrap_or_else(|why| panic!("{file}: {why}"));
            for (text, kind) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
                if let Err(why) = naga_check(text, kind) {
                    panic!("{file}: {why}\n{text}");
                }
            }
            assert!(linked.block.members.iter().any(|m| m.name == "c" && m.count >= REGISTERS), "{file}: the register array");
        }
    }
}
