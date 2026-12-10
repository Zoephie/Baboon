//! Halo CE's structure on the wgpu renderer: the opaque environment's
//! lightmap and diffuse-texture passes from the kit's own `shaders\vsh`
//! and `shaders\fx` source, the transparent structure shaders through the
//! GL preview's CE resolve (the object passes, [`CePassMaterial`]), and the
//! level frame that draws them in the game's order.
//!
//! The game (MCC `halo1.dll`, 1-ce-level §1.2, §2.5–§2.6, §3):
//!
//! - **Lightmap** (pass 5, `_rasterizer_environment_lightmaps_begin`
//!   0x84C0D0, `_lightmap_draw` 0x84B7E0): `vsh/environment_lightmap.vsh`
//!   on both streams; `fx/env_lm_<variant>.psh`, variant = (no lightmap
//!   page ? 1 : 0) + (no self-illumination map ? 2 : 0); textures bump map
//!   (none under `bump map is specular mask`: the default vector texture, a
//!   flat normal), self-illumination `map` (point under `unfiltered`), the
//!   lightmap page (clamped), the vector-normalization cube. c10 = (bump
//!   scale, bump scale, self-illumination `map scale`, 1), c11/c12 the base
//!   map rows with the animated offset; pixel constants `material color`,
//!   the plasma and primary/secondary colours (variant 0), the alpha
//!   reference (127/255 + 0.001 when `alpha-tested`), the variant-2 flag,
//!   incident radiosity on, no debug ambient. Depth GE and written, no
//!   blend, back faces culled.
//! - **Diffuse texture** (pass 10, `_rasterizer_environment_diffuse_textures_begin`
//!   0x8489C0, `_draw_pp` 0x848BC0): `vsh/environment_texture.vsh`;
//!   `fx/env_tex_<type>_<detail>_<micro>.psh`; base (anisotropic 8),
//!   primary, secondary and micro detail maps; c10 = (primary u, v,
//!   secondary u, v), c11 = (1, 0, micro u, u offset), c12 = (0, 1, micro
//!   v, v offset), each scale times base size ÷ its map's size under
//!   `rescale detail maps`. Blend DESTCOLOR, ZERO (alpha too: what the
//!   reflection passes read as their mask), depth EQUAL, no write.
//! - Zero defaults as `shader_environment_postprocess` (0x874AD0, 1-ce
//!   §11): scales, periods and animation scales 0 → 1, `material color`
//!   black → white.
//!
//! EQUAL depth across the two pipelines holds because both translated
//! vertex stages compute the position the same way (`dot(V_POSITION,
//! C_VIEWPROJ_*)`) under `invariant gl_Position`; the GPU test checks the
//! diffuse pass lands on what the lightmap pass laid.
//!
//! Not done here (next round): the specular-lightmap pass (inert in MCC,
//! 3-ce §C.2.2: omitted on purpose), the reflection mask, mirror and cube
//! reflections (pass 13), the fog pass (15) and fog screen (22), the sky,
//! decals, detail objects, weather, lens flares, dynamic lights and
//! shadows, the colour-correction blit. Transparent structure draws its
//! passes with no fog fade (`F = 1`, the engine's no-fog state).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blam_sim::geometry::geometry_definitions::{LevelGeometry, LevelVertex, MeshOwner};
use blam_sim::scenario::scenario_lightmap::{LightmapBsp, LightmapKind};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structures::StructureBspModel;

use super::materials::{CePassMaterial, TRANSPARENT, clamp_bilinear, image_texture, put, put_register, solid};
use super::object_frame::object_vertices;
use super::stages::{LinkedStages, kit_vertex_stage, link, read_source};
use crate::app::model_preview::ce::options::{CeOption, PeriodicFunction};
use crate::app::model_preview::ce::shaders::ShaderFlags;
use crate::app::model_preview::ce::shaders::periodic_evaluate;
use crate::app::model_preview::ce::shaders::resolve::resolve_ce_shader;
use crate::app::model_preview::common::fields::{ref_path, rgb, scale_or_one};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::{ResolveCaches, decode_image};
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage, StageSource};
use crate::app::model_preview::next::camera::projection::mat_row;
use crate::app::model_preview::next::games::halo3::materials::skinned_layout;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat, VertexLayout};
use crate::app::model_preview::next::scene::{
    DrawContext, DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId,
    MeshPart, PartKind, PassRef, PickId, Scene, SortPoint, VertexKind,
};
use crate::app::model_preview::next::stages::desc::{ClearValues, DrawOrder, PassFilter, Select, StageKind, TargetDesc, TargetRef, TargetSet};
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};
use crate::core::hlsl::wgpu::attribute_location;
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, UniformBlock, WgpuInterface};
use crate::core::shader_translate::SamplerKind;
use crate::core::shader_translate::Target;
use crate::core::shader_translate::ce::{TranslatedFxShader, translate_fx_for};
use crate::core::source::TagSource;

/// Opaque structure's lightmap pass (pass 5).
pub const LIGHTMAP: EntryName = EntryName("ce structure lightmap");
/// Opaque structure's diffuse-texture pass (pass 10).
pub const DIFFUSE: EntryName = EntryName("ce structure diffuse");

const LIGHTMAP_VERTEX: &str = "environment_lightmap.vsh";
const DIFFUSE_VERTEX: &str = "environment_texture.vsh";

/// `c_alpha_ref` of an `alpha-tested` environment: 127/255 + 0.001
/// (`_rasterizer_environment_lightmap_draw`, 1-ce §2.5).
const ALPHA_REFERENCE: f32 = 127.0 / 255.0 + 0.001;

/// The register map of `vsh/rasterizer_dx9_vsh_constants.h`.
const VIEWPROJ: u32 = 0;
const EYE_POSITION: u32 = 4;
const EYE_FORWARD: u32 = 5;
const TEXSCALE: u32 = 10;

/// Bytes of a structure vertex: the rendered vertex (56) and the lightmap
/// vertex (20) interleaved into one record.
pub const STRUCTURE_STRIDE: u32 = 76;

/// The structure vertex: position, normal, binormal, tangent and texcoord
/// (stream 0 of declaration 2), incident radiosity (`NORMAL1`) and the
/// lightmap texcoord (`TEXCOORD1`) (stream 1), at the fixed locations the
/// translated stages read them by semantic.
pub fn structure_layout() -> VertexLayout {
    let at = |semantic: &str| attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: STRUCTURE_STRIDE,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x3, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 12),
            attribute("BINORMAL0", VertexFormat::Float32x3, 24),
            attribute("TANGENT0", VertexFormat::Float32x3, 36),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 48),
            attribute("NORMAL1", VertexFormat::Float32x3, 56),
            attribute("TEXCOORD1", VertexFormat::Float32x2, 68),
        ],
    }
}

/// `vertices` as [`structure_layout`] records (texcoords as stored: V down,
/// as the game samples them).
pub fn structure_vertices(vertices: &[LevelVertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * STRUCTURE_STRIDE as usize);
    for v in vertices {
        for value in [
            v.position.x,
            v.position.y,
            v.position.z,
            v.normal.i,
            v.normal.j,
            v.normal.k,
            v.binormal.i,
            v.binormal.j,
            v.binormal.k,
            v.tangent.i,
            v.tangent.j,
            v.tangent.k,
            v.texcoord.x,
            v.texcoord.y,
            v.color.i,
            v.color.j,
            v.color.k,
            v.lightmap_texcoord.x,
            v.lightmap_texcoord.y,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// A pass's two stages from the kit, linked, and the pixel stage's
/// translation (its `cbuffer` registers).
pub struct CeLinkedPass {
    pub vertex: ShaderStage,
    pub pixel: ShaderStage,
    pub block: UniformBlock,
    pub interface: Arc<WgpuInterface>,
    pub pixel_shader: Arc<TranslatedFxShader>,
}

/// The kit's structure shaders, each file translated and each pair linked
/// once.
pub struct CeStructureShaders {
    fx: PathBuf,
    vsh: PathBuf,
    vertex: HashMap<&'static str, Result<String, String>>,
    pixel: HashMap<String, Result<Arc<TranslatedFxShader>, String>>,
    linked: HashMap<(&'static str, String), Result<Arc<CeLinkedPass>, String>>,
}

impl CeStructureShaders {
    /// The shaders of the kit whose root is `root` (its `shaders\fx` and
    /// `shaders\vsh` folders).
    pub fn new(root: &Path) -> Self {
        let shaders = root.join("shaders");
        Self { fx: shaders.join("fx"), vsh: shaders.join("vsh"), vertex: HashMap::new(), pixel: HashMap::new(), linked: HashMap::new() }
    }

    /// `vertex` (a `vsh` file) and `pixel` (an `fx` file, entry `main`) as
    /// one pass.
    pub fn pass(&mut self, vertex: &'static str, pixel: &str) -> Result<Arc<CeLinkedPass>, String> {
        let key = (vertex, pixel.to_owned());
        if let Some(found) = self.linked.get(&key) {
            return found.clone();
        }
        let made = self.make(vertex, pixel);
        self.linked.insert(key, made.clone());
        made
    }

    fn make(&mut self, vertex: &'static str, pixel: &str) -> Result<Arc<CeLinkedPass>, String> {
        let vsh = &self.vsh;
        let vertex_text = self.vertex.entry(vertex).or_insert_with(|| kit_vertex_stage(vsh, vertex)).clone()?;
        let fx = &self.fx;
        let shader = self
            .pixel
            .entry(pixel.to_owned())
            .or_insert_with(|| {
                let read = |name: &str| read_source(fx, name);
                translate_fx_for(Target::Wgpu450, pixel, "#version 330\n", &[], read).map(Arc::new)
            })
            .clone()?;
        let interface = shader.interface.clone().ok_or("the CE translator gave no wgpu interface")?;
        let LinkedStages { vertex: vertex_text, pixel: pixel_text, block, interface } =
            link(&vertex_text, &shader.entry("pixel_main(i)"), &interface).map_err(|why| format!("{vertex} + {pixel}: {why}"))?;
        Ok(Arc::new(CeLinkedPass {
            vertex: ShaderStage { label: "ce structure vertex", source: StageSource::Glsl { source: Arc::from(vertex_text), fragment: false }, entry: "main".to_owned() },
            pixel: ShaderStage { label: "ce structure pixel", source: StageSource::Glsl { source: Arc::from(pixel_text), fragment: true }, entry: "main".to_owned() },
            block,
            interface: Arc::new(interface),
            pixel_shader: shader,
        }))
    }
}

/// A base-map u or v animation: `periodic(function, time / period) ×
/// scale` (`shader_environment_get_base_map_animation` 0x8753A0).
#[derive(Debug, Clone, Copy)]
struct UvAnimation {
    function: PeriodicFunction,
    period: f32,
    scale: f32,
}

impl UvAnimation {
    fn offset(&self, time: f32) -> f32 {
        periodic_evaluate(self.function, time / self.period) * self.scale
    }
}

/// A self-illumination colour: `lerp(off, on, periodic(function, (phase +
/// time) / period))`.
#[derive(Debug, Clone, Copy)]
struct Glow {
    on: [f32; 3],
    off: [f32; 3],
    function: PeriodicFunction,
    period: f32,
    phase: f32,
}

impl Glow {
    fn value(&self, time: f32) -> f32 {
        periodic_evaluate(self.function, (self.phase + time) / self.period)
    }

    fn color(&self, time: f32) -> [f32; 4] {
        let t = self.value(time);
        let [r, g, b] = [0, 1, 2].map(|c| self.off[c] + (self.on[c] - self.off[c]) * t);
        [r, g, b, 1.0]
    }
}

/// What the lightmap pass's self-illumination animates (variant 0).
#[derive(Debug, Clone, Copy)]
struct SelfIllumination {
    primary: Glow,
    secondary: Glow,
    plasma: Glow,
}

/// One structure pass of a material: its pass, textures, and its block
/// with everything but what changes per draw.
struct StructurePass {
    entry: EntryName,
    linked: Arc<CeLinkedPass>,
    pass: PassRef,
    textures: Vec<MaterialTexture>,
    block: Vec<u8>,
    animation: [UvAnimation; 2],
    glow: Option<SelfIllumination>,
}

impl StructurePass {
    fn block_for(&self, draw: &DrawContext<'_>) -> Vec<u8> {
        let mut bytes = self.block.clone();
        let block = &self.linked.block;
        let view = draw.view;
        let vp = view.view_projection();
        for row in 0..4 {
            put(&mut bytes, block, "c", VIEWPROJ + row as u32, &mat_row(&vp, row));
        }
        let [x, y, z] = view.position;
        put(&mut bytes, block, "c", EYE_POSITION, &[x, y, z, 1.0]);
        let [x, y, z] = view.forward;
        put(&mut bytes, block, "c", EYE_FORWARD, &[x, y, z, 0.0]);
        let time = draw.scene.constants.view.time;
        let [u, v] = self.animation.map(|animation| animation.offset(time));
        // c11.w and c12.w: the base map rows' offsets.
        put_component(&mut bytes, block, TEXSCALE + 1, 3, u);
        put_component(&mut bytes, block, TEXSCALE + 2, 3, v);
        if let Some(glow) = &self.glow {
            let shader = &self.linked.pixel_shader;
            let p = glow.plasma.value(time);
            let mut constant = |name: &str, value: [f32; 4]| {
                if let Some(register) = shader.register(name) {
                    put_register(&mut bytes, block, register, value);
                }
            };
            constant("c_plasma_animation", [p, p, p, 0.5 - p]);
            constant("c_primary_color", glow.primary.color(time));
            constant("c_secondary_color", glow.secondary.color(time));
        }
        bytes
    }
}

/// Component `component` of `c[register]`.
fn put_component(bytes: &mut [u8], block: &UniformBlock, register: u32, component: u32, value: f32) {
    if let Some(member) = block.members.iter().find(|member| member.name == "c")
        && register < member.count
    {
        let at = (member.offset + register * member.stride + 4 * component) as usize;
        if let Some(slot) = bytes.get_mut(at..at + 4) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }
}

/// An opaque `shader_environment` on structure: its lightmap and diffuse
/// passes.
pub struct CeStructureMaterial {
    passes: Vec<StructurePass>,
    pub shader: String,
}

impl CeStructureMaterial {
    pub fn register(&self, cache: &mut ShaderCache) {
        for pass in &self.passes {
            cache.register(pass.linked.vertex.clone());
            cache.register(pass.linked.pixel.clone());
        }
    }

    fn of(&self, entry: EntryName) -> Option<&StructurePass> {
        self.passes.iter().find(|pass| pass.entry == entry)
    }
}

impl MaterialPasses for CeStructureMaterial {
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        self.of(entry).map(|pass| pass.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.of(entry).map(|pass| pass.textures.clone()).unwrap_or_default()
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.of(entry).map(|pass| pass.block_for(draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.passes.iter().flat_map(|pass| [&pass.linked.vertex, &pass.linked.pixel]).find(|stage| stage.id() == id).cloned()
    }
}

/// A texture of a pass: `image` with `sampler` (keyed by the image), or a
/// solid `fallback`.
fn texture_or(image: Option<&Arc<Image>>, sampler: SamplerState, fallback: [u8; 4]) -> MaterialTexture {
    match image {
        Some(image) => MaterialTexture { sampler, ..image_texture(image) },
        None => solid(InterfaceTextureKind::D2, Some(fallback)),
    }
}

/// The textures a pass binds, in its interface's order: unit `sN` takes
/// `units[N]`, a unit past them the placeholder of its kind.
fn by_slot(interface: &WgpuInterface, units: &[MaterialTexture]) -> Vec<MaterialTexture> {
    interface
        .textures
        .iter()
        .map(|binding| {
            let slot = binding.name.strip_prefix('s').and_then(|n| n.parse::<usize>().ok());
            slot.and_then(|slot| units.get(slot).cloned()).unwrap_or_else(|| solid(binding.kind, None))
        })
        .collect()
}

fn wrap(filter: Filter, anisotropy: u16) -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::Repeat; 3], filter, anisotropy, border: None }
}

/// The normalization cube a lightmap pass's stage 3 binds.
fn normalization() -> MaterialTexture {
    let unit = crate::app::model_preview::dx9::passes::Dx9DrawTexture {
        slot: 3,
        kind: SamplerKind::Cube,
        source: crate::app::model_preview::dx9::passes::Dx9TextureSource::Normalization,
    };
    super::materials::unit_texture(Some(&unit), InterfaceTextureKind::Cube)
}

/// The engine's detail-function file part: 0 `bias_mul` (double/biased
/// multiply), 1 `mul`, 2 `bias_add`.
fn function_name(option: Option<String>) -> &'static str {
    match option.as_deref() {
        Some("multiply") => "mul",
        Some("double/biased add") => "bias_add",
        _ => "bias_mul",
    }
}

/// A missing detail map's stand-in: neutral for its function (white under
/// a multiply, grey under the biased ones). The game binds `rasterizer
/// data`'s default 2D bitmap by the stage's usage; which colour that is was
/// inferred, not read (1-ce §2.5).
fn neutral(function: &str) -> [u8; 4] {
    if function == "mul" { [255; 4] } else { [128, 128, 128, 255] }
}

/// Every structure material of one BSP, built.
pub struct CeStructureBuilder {
    reader: TagReader,
    shaders: CeStructureShaders,
    images: HashMap<(String, SamplerKind, usize), Option<Arc<Image>>>,
    resolve: ResolveCaches,
    pub notes: Vec<String>,
}

impl CeStructureBuilder {
    /// A builder reading `source`'s tags and its kit's shader source; `None`
    /// for a source with no kit root (a packed map).
    pub(in crate::app::model_preview) fn new(source: &TagSource) -> Option<Self> {
        let reader = TagReader::new(source);
        let root = reader.kit_root()?;
        Some(Self { reader, shaders: CeStructureShaders::new(&root), images: HashMap::new(), resolve: ResolveCaches::default(), notes: Vec::new() })
    }

    fn image(&mut self, path: &str, kind: SamplerKind, index: usize) -> Option<Arc<Image>> {
        let reader = &self.reader;
        self.images.entry((path.to_owned(), kind, index)).or_insert_with(|| decode_image(reader, path, kind, index).map(Arc::new)).clone()
    }

    /// The opaque environment `shader` (a `shader_environment` path) lit by
    /// `lightmap` (the lightmap bitmap and the page), as the game's two
    /// passes.
    pub fn environment(&mut self, shader: &str, lightmap: Option<(&str, usize)>) -> Result<CeStructureMaterial, String> {
        let tag = self.reader.load(shader, "shader_environment", *b"senv").map_err(|error| error.to_string())?;
        let root = tag.root();
        let flags = ShaderFlags::of(root);
        let one = |name: &str| scale_or_one(root.read_real(name));
        let animation = |prefix: &str| UvAnimation {
            function: PeriodicFunction::read(root, &format!("{prefix}-animation function")).unwrap_or(PeriodicFunction::One),
            period: one(&format!("{prefix}-animation period")),
            scale: one(&format!("{prefix}-animation scale")),
        };
        let animation = [animation("u"), animation("v")];
        let glow = |prefix: &str| Glow {
            on: rgb(root, &format!("{prefix} on color")),
            off: rgb(root, &format!("{prefix} off color")),
            function: PeriodicFunction::read(root, &format!("{prefix} animation function")).unwrap_or(PeriodicFunction::One),
            period: one(&format!("{prefix} animation period")),
            phase: root.read_real(&format!("{prefix} animation phase")).unwrap_or(0.0),
        };
        let glows = SelfIllumination { primary: glow("primary"), secondary: glow("secondary"), plasma: glow("plasma") };
        let mut material_color = rgb(root, "material color");
        if material_color == [0.0; 3] {
            material_color = [1.0; 3];
        }

        // The lightmap pass.
        let bump = if flags.has("bump map is specular mask") { None } else { ref_path(root, "bump map").and_then(|path| self.image(&path, SamplerKind::Texture2D, 0)) };
        let illumination_path = ref_path(root, "map").filter(|path| !path.is_empty());
        let illumination = illumination_path.as_ref().and_then(|path| self.image(path, SamplerKind::Texture2D, 0));
        let page = lightmap.and_then(|(path, page)| self.image(path, SamplerKind::Texture2D, page));
        let variant = match (page.is_some(), illumination_path.is_some()) {
            (true, true) => "env_lm_normal.psh",
            (false, true) => "env_lm_no_lightmap.psh",
            (true, false) => "env_lm_no_illumination.psh",
            (false, false) => "env_lm_no_illumination_no_lightmap.psh",
        };
        let linked = self.shaders.pass(LIGHTMAP_VERTEX, variant)?;
        let illumination_filter = if flags.has("unfiltered") { Filter::Point } else { Filter::Trilinear };
        let lightmap_textures = vec![
            texture_or(bump.as_ref(), wrap(Filter::Trilinear, 1), [128, 128, 255, 255]),
            texture_or(illumination.as_ref(), wrap(illumination_filter, 1), [255; 4]),
            texture_or(page.as_ref(), clamp_bilinear(), [255; 4]),
            normalization(),
        ];
        let mut block = vec![0u8; linked.block.size as usize];
        put(&mut block, &linked.block, "c", TEXSCALE, &[one("bump map scale"), one("bump map scale"), one("map scale"), 1.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 1, &[1.0, 0.0, 0.0, 0.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 2, &[0.0, 1.0, 0.0, 0.0]);
        let shader_text = &linked.pixel_shader;
        let mut constant = |name: &str, value: [f32; 4]| {
            if let Some(register) = shader_text.register(name) {
                put_register(&mut block, &linked.block, register, value);
            }
        };
        let [r, g, b] = material_color;
        constant("c_material_color", [r, g, b, 1.0]);
        let [r, g, b] = glows.plasma.on;
        constant("c_plasma_on_color", [r, g, b, 1.0]);
        let [r, g, b] = glows.plasma.off;
        constant("c_plasma_off_color", [r, g, b, 1.0]);
        constant("c_alpha_ref", [if flags.has("alpha-tested") { ALPHA_REFERENCE } else { 0.0 }; 4]);
        constant("c_bump_attenuation_blending_v2", [if flags.has("use variant 2 for calculation bump attention") { 1.0 } else { 0.0 }; 4]);
        constant("c_lightmap_incident_radiosity_enabled", [1.0; 4]);
        constant("c_debug_lightmap_ambient", [0.0; 4]);
        let textures = by_slot(&linked.interface, &lightmap_textures);
        let lightmap_pass = StructurePass {
            entry: LIGHTMAP,
            pass: PassRef {
                vertex: linked.vertex.id(),
                fragment: Some(linked.pixel.id()),
                layout: structure_layout().id(),
                interface: Some(linked.interface.clone()),
                state: PassState::opaque(),
            },
            linked,
            textures,
            block,
            animation,
            glow: (variant == "env_lm_normal.psh").then_some(glows),
        };

        // The diffuse-texture pass.
        let kind = match root.read_enum_option("type").as_deref() {
            Some("blended") => "blended",
            Some("blended base specular") => "spec_mask",
            _ => "normal",
        };
        let detail = function_name(root.read_enum_option("detail map function"));
        let micro = function_name(root.read_enum_option("micro detail map function"));
        let file = format!("env_tex_{kind}_{detail}_{micro}.psh");
        let linked = self.shaders.pass(DIFFUSE_VERTEX, &file)?;
        let mut map = |name: &str| ref_path(root, name).and_then(|path| self.image(&path, SamplerKind::Texture2D, 0));
        let (base, primary, secondary, micro_map) = (map("base map"), map("primary detail map"), map("secondary detail map"), map("micro detail map"));
        let size = |image: &Option<Arc<Image>>| match image.as_deref() {
            Some(Image::Flat(flat)) => Some([flat.width as f32, flat.height as f32]),
            _ => None,
        };
        let rescale = flags.has("rescale detail maps");
        let scaled = |scale: f32, detail: &Option<Arc<Image>>| -> [f32; 2] {
            match (rescale, size(&base), size(detail)) {
                (true, Some([bw, bh]), Some([dw, dh])) if dw > 0.0 && dh > 0.0 => [scale * bw / dw, scale * bh / dh],
                _ => [scale, scale],
            }
        };
        let [pu, pv] = scaled(one("primary detail map scale"), &primary);
        let [su, sv] = scaled(one("secondary detail map scale"), &secondary);
        let [mu, mv] = scaled(one("micro detail map scale"), &micro_map);
        let diffuse_textures = vec![
            texture_or(base.as_ref(), wrap(Filter::Anisotropic, 8), [255; 4]),
            texture_or(primary.as_ref(), wrap(Filter::Trilinear, 1), neutral(detail)),
            texture_or(secondary.as_ref(), wrap(Filter::Trilinear, 1), neutral(detail)),
            texture_or(micro_map.as_ref(), wrap(Filter::Trilinear, 1), neutral(micro)),
        ];
        let mut block = vec![0u8; linked.block.size as usize];
        put(&mut block, &linked.block, "c", TEXSCALE, &[pu, pv, su, sv]);
        put(&mut block, &linked.block, "c", TEXSCALE + 1, &[1.0, 0.0, mu, 0.0]);
        put(&mut block, &linked.block, "c", TEXSCALE + 2, &[0.0, 1.0, mv, 0.0]);
        let multiply = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add };
        let state = PassState {
            blend: [BlendKey::new(Some(wgpu::BlendState { color: multiply, alpha: multiply })); 4],
            depth_write: false,
            depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
            ..PassState::opaque()
        };
        let textures = by_slot(&linked.interface, &diffuse_textures);
        let diffuse_pass = StructurePass {
            entry: DIFFUSE,
            pass: PassRef {
                vertex: linked.vertex.id(),
                fragment: Some(linked.pixel.id()),
                layout: structure_layout().id(),
                interface: Some(linked.interface.clone()),
                state,
            },
            linked,
            textures,
            block,
            animation,
            glow: None,
        };
        Ok(CeStructureMaterial { passes: vec![lightmap_pass, diffuse_pass], shader: shader.to_owned() })
    }

    /// A transparent structure shader (`group` its group name) as the GL
    /// preview's CE resolve draws it: each pass of its transparent layer.
    pub fn transparent(&mut self, group: &str, shader: &str) -> Result<Vec<CePassMaterial>, String> {
        let tag_group: [u8; 4] = match group {
            "shader_transparent_generic" => *b"sotr",
            "shader_transparent_chicago" => *b"schi",
            "shader_transparent_chicago_extended" => *b"scex",
            "shader_transparent_glass" => *b"sgla",
            "shader_transparent_water" => *b"swat",
            "shader_transparent_meter" => *b"smet",
            "shader_transparent_plasma" => *b"spla",
            other => return Err(format!("a structure shader of group {other}")),
        };
        let tag = self.reader.load(shader, group, tag_group).map_err(|error| error.to_string())?;
        let resolved = resolve_ce_shader(&self.reader, &tag, tag_group, 0, &mut self.resolve);
        let passes = &resolved.dx9_layers[Dx9Layer::Transparent as usize];
        if passes.is_empty() {
            return Err(resolved.game_shaders_error.clone().unwrap_or_else(|| "no transparent passes".to_owned()));
        }
        let layout = skinned_layout().id();
        passes.iter().map(|pass| CePassMaterial::new(pass.clone(), TRANSPARENT, layout, false)).collect()
    }
}

/// What a structure material became in the scene.
enum Built {
    Opaque(MaterialId),
    Transparent(Vec<MaterialId>),
    Nothing,
}

/// A CE level's part of the wgpu renderer: its scene, frame and what each
/// instance is.
pub struct CeLevelPart {
    pub scene: Scene,
    pub frame: FrameDesc,
    /// Per scene instance: its BSP and cluster.
    pub clusters: Vec<(u8, u16)>,
    pub structure: Vec<Arc<CeStructureMaterial>>,
    pub transparent: Vec<Arc<CePassMaterial>>,
    pub notes: Vec<String>,
}

impl CeLevelPart {
    pub fn register(&self, cache: &mut ShaderCache) {
        for material in &self.structure {
            material.register(cache);
        }
        for material in &self.transparent {
            material.register(cache);
        }
    }
}

/// The level frame: cleared to `fog` (the atmospheric fog colour, the
/// game's clear), opaque objects, the structure's lightmap then diffuse
/// passes, the objects' decal passes, the frame copied for what reads it,
/// then every transparent (structure and objects) far to near. In the
/// game's order (1-ce §1.2: passes 0, 3, 5, 10, 14/18/21); the passes not
/// ported are left out of the order, not stubbed.
pub fn ce_level_frame(fog: [f32; 3]) -> FrameDesc {
    let [r, g, b] = fog.map(f64::from);
    let scene = TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
    let draw = |name, tags, pass, entry, order| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: scene.clone(),
        select: Select { tags, pass },
        entry,
        order,
        ..StageDesc::default()
    };
    FrameDesc {
        targets: vec![TargetDesc { name: "frame copy", format: wgpu::TextureFormat::Rgba8Unorm, size: None }],
        stages: vec![
            StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: scene.clone(),
                clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                ..StageDesc::default()
            },
            draw("objects", DrawableTags::OBJECT, PassFilter::Opaque, super::materials::OPAQUE, DrawOrder::StateSorted),
            draw("structure lightmaps", DrawableTags::STRUCTURE, PassFilter::Opaque, LIGHTMAP, DrawOrder::StateSorted),
            draw("structure diffuse texture", DrawableTags::STRUCTURE, PassFilter::Opaque, DIFFUSE, DrawOrder::StateSorted),
            draw("object decals", DrawableTags::OBJECT, PassFilter::Opaque, super::materials::DECAL, DrawOrder::StateSorted),
            StageDesc {
                name: "frame copy",
                kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: super::materials::FRAME_COPY.index() },
                ..StageDesc::default()
            },
            draw(
                "transparents",
                DrawableTags::STRUCTURE.union(DrawableTags::OBJECT),
                PassFilter::Transparent,
                TRANSPARENT,
                DrawOrder::BackToFront,
            ),
        ],
        shaders: Vec::new(),
    }
}

/// `vertices` in the object stages' records: the structure's own vertex as
/// the preview's (no skin, no weights), for the transparent passes.
fn transparent_vertices(vertices: &[LevelVertex]) -> Result<Vec<u8>, String> {
    let preview: Vec<RenderModelPreviewVertex> = vertices
        .iter()
        .map(|v| RenderModelPreviewVertex {
            position: [v.position.x, v.position.y, v.position.z],
            normal: [v.normal.i, v.normal.j, v.normal.k],
            texcoord: [v.texcoord.x, v.texcoord.y],
            tangent: [v.tangent.i, v.tangent.j, v.tangent.k],
            binormal: [v.binormal.i, v.binormal.j, v.binormal.k],
            node_indices: [0.0; 4],
            node_weights: [0.0; 4],
        })
        .collect();
    object_vertices(&preview)
}

/// The mean of the vertices a part's triangles name: where a transparent
/// structure part sorts from. The game sorts by the material's `centroid`
/// (1-ce §8.2), which the reader does not carry.
fn part_centroid(vertices: &[LevelVertex], indices: &[u32]) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    for &index in indices {
        if let Some(v) = vertices.get(index as usize) {
            sum[0] += f64::from(v.position.x);
            sum[1] += f64::from(v.position.y);
            sum[2] += f64::from(v.position.z);
        }
    }
    let count = indices.len().max(1) as f64;
    sum.map(|axis| (axis / count) as f32)
}

/// One BSP's structure into `part`: each material built once (opaque
/// environments as [`CeStructureMaterial`], transparent shaders as their
/// passes), each cluster's mesh as an opaque mesh (structure records) and a
/// transparent one (object records, a part per pass in pass order), each
/// placed once as a structure instance of its cluster.
pub(in crate::app::model_preview) fn ce_bsp_structure(
    builder: &mut CeStructureBuilder,
    bsp: u8,
    structure: &StructureBspModel,
    geometry: &LevelGeometry,
    lightmap: Option<&LightmapBsp>,
    part: &mut CeLevelPart,
) {
    let lightmap_bitmap = lightmap.and_then(|lightmap| match &lightmap.kind {
        LightmapKind::Halo1Pages { bitmap } if !bitmap.path.is_empty() => Some(bitmap.path.clone()),
        _ => None,
    });
    let mut built = Vec::with_capacity(structure.materials.len());
    for (index, shader) in structure.materials.iter().enumerate() {
        if shader.path.is_empty() {
            built.push(Built::Nothing);
            continue;
        }
        let page = lightmap.and_then(|lightmap| lightmap.material_bitmaps.get(index).copied()).filter(|page| *page >= 0);
        let lit = lightmap_bitmap.as_deref().zip(page).map(|(path, page)| (path, page as usize));
        if shader.group == "shader_environment" {
            match builder.environment(&shader.path, lit) {
                Ok(material) => {
                    let id = MaterialId(part.scene.materials.len() as u32);
                    let material = Arc::new(material);
                    part.scene.materials.push(MaterialEntry { passes: material.clone() });
                    part.structure.push(material);
                    built.push(Built::Opaque(id));
                }
                Err(why) => {
                    builder.notes.push(format!("{}: {why}", shader.path));
                    built.push(Built::Nothing);
                }
            }
            continue;
        }
        match builder.transparent(&shader.group, &shader.path) {
            Ok(passes) => {
                let ids = passes
                    .into_iter()
                    .map(|pass| {
                        let id = MaterialId(part.scene.materials.len() as u32);
                        let pass = Arc::new(pass);
                        part.scene.materials.push(MaterialEntry { passes: pass.clone() });
                        part.transparent.push(pass);
                        id
                    })
                    .collect();
                built.push(Built::Transparent(ids));
            }
            Err(why) => {
                builder.notes.push(format!("{}: {why}", shader.path));
                built.push(Built::Nothing);
            }
        }
    }
    for mesh in &geometry.meshes {
        let MeshOwner::Cluster(cluster) = mesh.owner else { continue };
        let mut opaque = Vec::new();
        let mut transparent = Vec::new();
        for level_part in &mesh.parts {
            let range = level_part.index_start..level_part.index_start + level_part.index_count;
            match built.get(usize::from(level_part.material)) {
                Some(Built::Opaque(material)) => opaque.push(MeshPart {
                    index_start: range.start,
                    index_count: level_part.index_count,
                    material: *material,
                    kind: PartKind::Opaque,
                    sort: None,
                }),
                Some(Built::Transparent(materials)) => {
                    let indices = mesh.indices.get(range.start as usize..range.end as usize).unwrap_or(&[]);
                    let sort = Some(SortPoint { position: part_centroid(&mesh.vertices, indices) });
                    transparent.extend(materials.iter().map(|&material| MeshPart {
                        index_start: range.start,
                        index_count: level_part.index_count,
                        material,
                        kind: PartKind::Transparent,
                        sort,
                    }));
                }
                _ => {}
            }
        }
        let bounds = Aabb::from_points(mesh.vertices.iter().map(|v| [v.position.x, v.position.y, v.position.z]));
        let place = |part: &mut CeLevelPart, desc: MeshDesc| {
            let mesh_id = MeshId(part.scene.meshes.len() as u32);
            part.scene.meshes.push(MeshEntry { desc });
            let pick = PickId::instance(part.scene.instances.len() as u32);
            part.scene.instances.push(Instance {
                mesh: mesh_id,
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: Some((bsp, cluster)),
                tags: DrawableTags::STRUCTURE,
                pick,
            });
            part.clusters.push((bsp, cluster));
            part.scene.bounds = part.scene.bounds.union(bounds);
        };
        if !opaque.is_empty() {
            let desc = MeshDesc {
                layout: structure_layout(),
                vertices: Arc::from(structure_vertices(&mesh.vertices)),
                indices: Arc::from(mesh.indices.as_slice()),
                parts: opaque,
                streams: Vec::new(),
                bounds,
            };
            place(part, desc);
        }
        if !transparent.is_empty() {
            match transparent_vertices(&mesh.vertices) {
                Ok(vertices) => {
                    let desc = MeshDesc {
                        layout: skinned_layout(),
                        vertices: Arc::from(vertices),
                        indices: Arc::from(mesh.indices.as_slice()),
                        parts: transparent,
                        streams: Vec::new(),
                        bounds,
                    };
                    place(part, desc);
                }
                Err(why) => builder.notes.push(format!("cluster {cluster}'s transparents: {why}")),
            }
        }
    }
}

/// A CE level's structure as the wgpu renderer draws it: every active BSP
/// (Halo CE has one at a time) through [`ce_bsp_structure`], the frame
/// cleared to black (the fog colour is CE-E's assembly's, not read yet).
pub(in crate::app::model_preview) fn ce_level_part(level: &Level, source: &TagSource) -> CeLevelPart {
    let mut part = CeLevelPart {
        scene: Scene { bounds: Aabb::EMPTY, ..Scene::default() },
        frame: ce_level_frame([0.0; 3]),
        clusters: Vec::new(),
        structure: Vec::new(),
        transparent: Vec::new(),
        notes: Vec::new(),
    };
    let Some(mut builder) = CeStructureBuilder::new(source) else {
        part.notes.push("the structure's passes read the kit's shader source, and this source has no kit".to_owned());
        return part;
    };
    for bsp in &level.bsps {
        ce_bsp_structure(&mut builder, bsp.index, &bsp.structure, &bsp.geometry, bsp.lightmap.as_ref(), &mut part);
    }
    part.notes.append(&mut builder.notes);
    part
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 76-byte records: the rendered vertex then the lightmap vertex; the
    /// layout feeds both streams' semantics at their fixed locations.
    #[test]
    fn structure_records_interleave_both_streams() {
        use blam_tags::math::{RealPoint2d, RealPoint3d, RealVector3d};
        let v = LevelVertex {
            position: RealPoint3d { x: 1.0, y: 0.0, z: 0.0 },
            texcoord: RealPoint2d { x: 0.0, y: 0.25 },
            color: RealVector3d { i: 0.0, j: 0.0, k: 0.5 },
            lightmap_texcoord: RealPoint2d { x: 0.75, y: 0.0 },
            ..LevelVertex::default()
        };
        let bytes = structure_vertices(&[v]);
        assert_eq!(bytes.len(), STRUCTURE_STRIDE as usize);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(52), float(64), float(68)), (1.0, 0.25, 0.5, 0.75));
        let layout = structure_layout();
        assert_eq!(layout.attributes.len(), 7);
        let end: u32 = layout.attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap();
        assert_eq!(end, layout.stride, "the layout is packed");
        assert_ne!(layout.id(), skinned_layout().id());
    }

    /// The level frame's stages in the game's order.
    #[test]
    fn the_level_frame_follows_render_window() {
        let frame = ce_level_frame([0.0; 3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["clear", "objects", "structure lightmaps", "structure diffuse texture", "object decals", "frame copy", "transparents"]);
        assert_eq!(frame.stages[2].entry, LIGHTMAP);
        assert_eq!(frame.stages[3].entry, DIFFUSE);
        assert_eq!(frame.stages[6].order, DrawOrder::BackToFront);
    }

    #[test]
    fn detail_functions_name_their_files() {
        assert_eq!(function_name(Some("double/biased multiply".to_owned())), "bias_mul");
        assert_eq!(function_name(Some("multiply".to_owned())), "mul");
        assert_eq!(function_name(Some("double/biased add".to_owned())), "bias_add");
        assert_eq!(neutral("mul"), [255; 4]);
        assert_ne!(neutral("bias_mul"), [255; 4]);
    }

    fn a10a() -> Option<(TagSource, StructureBspModel, LevelGeometry, LightmapBsp)> {
        let source = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloCe)?;
        let reader = TagReader::new(&source);
        let tag = reader.load("levels\\a10\\a10a", "scenario_structure_bsp", *b"sbsp").ok()?;
        let (structure, geometry, lightmap) = blam_sim::structures::structures_halo1::structure_bsp_read_halo1(&tag).ok()?;
        Some((source, structure, geometry, lightmap))
    }

    /// With the CE kit: every material of a10a's first BSP builds; every
    /// distinct stage of every pass validates in naga, each pair's inputs
    /// written by its vertex stage; the translated vertex stages' register
    /// array is the block's `c` (the per-draw writes land there). The
    /// control: the OpenGL text of the same lightmap pixel stage is what
    /// naga refuses.
    #[test]
    fn a10a_structure_passes_validate_in_naga() {
        use crate::core::hlsl::emit::Stage;
        use crate::core::hlsl::wgpu_tests::naga_check;
        let Some((source, structure, geometry, lightmap)) = a10a() else {
            eprintln!("a10a_structure_passes_validate_in_naga: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let mut part = CeLevelPart {
            scene: Scene { bounds: Aabb::EMPTY, ..Scene::default() },
            frame: ce_level_frame([0.0; 3]),
            clusters: Vec::new(),
            structure: Vec::new(),
            transparent: Vec::new(),
            notes: Vec::new(),
        };
        ce_bsp_structure(&mut builder, 0, &structure, &geometry, Some(&lightmap), &mut part);
        let environments = structure.materials.iter().filter(|m| m.group == "shader_environment").count();
        eprintln!(
            "NOTE a10a: {} materials ({environments} environment): {} built opaque, {} transparent passes, {} meshes, {} instances",
            structure.materials.len(),
            part.structure.len(),
            part.transparent.len(),
            part.scene.meshes.len(),
            part.scene.instances.len()
        );
        for note in &builder.notes {
            eprintln!("NOTE a10a: {note}");
        }
        let mut failures: Vec<String> = builder.notes.clone();
        let mut seen = std::collections::HashSet::new();
        let mut checked = 0;
        for material in &part.structure {
            for pass in &material.passes {
                let c = pass.linked.block.members.iter().find(|member| member.name == "c");
                if !c.is_some_and(|c| c.count > TEXSCALE + 2) {
                    failures.push(format!("{}: no register array `c` past c12 in the block", material.shader));
                }
                for (stage, kind) in [(&pass.linked.vertex, Stage::Vertex), (&pass.linked.pixel, Stage::Pixel)] {
                    if !seen.insert(stage.id()) {
                        continue;
                    }
                    let StageSource::Glsl { source, .. } = &stage.source else { continue };
                    checked += 1;
                    if let Err(why) = naga_check(source, kind) {
                        failures.push(format!("{}: {why}\n{source}", material.shader));
                    }
                }
            }
        }
        eprintln!("NOTE a10a: {checked} distinct structure stages checked in naga");
        assert!(part.structure.len() * 10 >= environments * 9, "at least 90% of the environment materials build");
        let fx = TagReader::new(&source).kit_root().unwrap().join("shaders").join("fx");
        let gl = translate_fx_for(Target::Gl330, "env_lm_normal.psh", "#version 330\n", &[], |name| read_source(&fx, name)).unwrap();
        assert!(naga_check(&gl.entry("pixel_main(i)"), Stage::Pixel).is_err(), "the OpenGL text must be what naga refuses");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// With the CE kit and a GPU: a10a drawn from outside its bounds lays
    /// structure, and the diffuse pass (depth EQUAL against the lightmap
    /// pass's depth, a different vertex stage) changes most of what was
    /// drawn: were the two positions to differ, EQUAL would reject it and
    /// the picture would be the lightmap pass's alone (the control frame,
    /// which leaves the diffuse stage out).
    #[test]
    fn a10a_diffuse_lands_on_the_lightmap_depth() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::scene::VisibleSet;
        use crate::app::model_preview::next::stages::run_frame;
        let Some((source, structure, geometry, lightmap)) = a10a() else {
            eprintln!("a10a_diffuse_lands_on_the_lightmap_depth: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("a10a_diffuse_lands_on_the_lightmap_depth") else {
            return;
        };
        let mut builder = CeStructureBuilder::new(&source).expect("a loose kit");
        let mut part = CeLevelPart {
            scene: Scene { bounds: Aabb::EMPTY, ..Scene::default() },
            frame: ce_level_frame([0.0; 3]),
            clusters: Vec::new(),
            structure: Vec::new(),
            transparent: Vec::new(),
            notes: Vec::new(),
        };
        ce_bsp_structure(&mut builder, 0, &structure, &geometry, Some(&lightmap), &mut part);
        let size = [640, 480];
        let view = crate::app::model_preview::next::level::scene_build::aim_at_bounds(&part.scene.bounds).view(size);
        let visible = VisibleSet { instances: (0..part.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        part.register(&mut caches.shaders);
        let targets = SceneTargets::new(gpu, size);
        let mut draw = |frame: &FrameDesc| {
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, frame, &part.scene, &visible, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let (full, stats) = draw(&part.frame);
        let mut lightmaps_only = part.frame.clone();
        lightmaps_only.stages.retain(|stage| stage.name != "structure diffuse texture");
        let (control, _) = draw(&lightmaps_only);
        eprintln!(
            "NOTE a10a: {} draws, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
            stats.draws, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
        );
        let drawn = control.chunks_exact(4).filter(|pixel| pixel[..3].iter().any(|&c| c > 2)).count();
        let changed = full.chunks_exact(4).zip(control.chunks_exact(4)).filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 2)).count();
        eprintln!("NOTE a10a: {drawn} pixels drawn by the lightmap pass, {changed} changed by the diffuse pass");
        assert!(stats.pipelines_failed == 0 && stats.errors.is_empty(), "{:?}", stats.errors);
        assert!(drawn > 10_000, "the lightmap pass drew {drawn} pixels");
        assert!(changed * 2 > drawn, "the diffuse pass changed only {changed} of {drawn} drawn pixels: EQUAL depth missed");
    }
}
