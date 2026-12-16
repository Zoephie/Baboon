//! A Reach level's structure on the wgpu renderer: each cluster's and
//! instance's parts lit as R-E's draw bindings say (`reach_bsp_lighting`,
//! `update_cluster_instance_stream_and_determine_lighting_attributes` M
//! `0x14080CF80`), shaded with [`ReachMaterial`]s on Reach's `world` and
//! `rigid` vertices.
//!
//! - **The vertex.** Reach's `s_world_vertex` / `s_rigid_vertex` (kit
//!   `hlsl_vertex_types.fx`) carry a four-float position whose w is the
//!   binormal's handedness (`always_local_to_view`: `binormal = cross(N, T) ×
//!   (w·2 − 1)`), texcoord, normal and tangent; the lightmap texcoord is the
//!   second stream (`TEXCOORD1`), a per-pixel instance's own UV set where it
//!   has one. [`reach_level_layout`], 56 bytes.
//! - **Lighting** ([`ReachPartLighting`]): a cluster part flagged `per vertex
//!   lightmap part` with a per-vertex binding draws `static_per_vertex`
//!   (its block a storage buffer, its probes from the record's offset);
//!   else per pixel where the BSP's Lbsp has the dual-vMF maps; else the
//!   default (`static_sh` with the sky's `default dual vmf`). An instance
//!   takes its record's path (per vertex, its probe, its own per-pixel UVs,
//!   or the default).
//! - **Entries** ([`part_entries`]): an opaque part draws `albedo` then its
//!   static entry; a part that `cannot render two pass` draws its
//!   single-pass twin in the single-pass stage; a transparent part draws its
//!   static entry among the transparents (digest section 1a). A decal
//!   family draws at the albedo decals' stage.
//!
//! Materials are resolved as the object preview resolves them (the GL
//! preview's `resolve_model_textures_with`: maps, values, animations), so a
//! structure part reads its method exactly as an object part does.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use blam_sim::geometry::geometry_definitions::{LevelMesh, LevelPart};
use blam_sim::scenario::scenario_lightmap_reach::{ReachBspLighting, ReachInstanceLighting};
use blam_sim::tag_files::TagRef;
use blam_tags::bitmap::BitmapFormat;
use blam_tags::math::RealPoint2d;
use blam_tags::render_method::RenderMethod;

use super::level_frame::{ALBEDO, SINGLE_PASS, SINGLE_PASS_FAR};
use blam_sim::render::lighting_interface_reach::{LightingPolicy, ReachLighting, per_pixel_compress_constant, single_pass_entry, static_entry};
use super::materials::{FedSemantics, LIT, ReachLevelBindings, ReachMaterial, ReachVertexSpec, decal_entries, handedness_w};
use super::shaders::ReachShaders;
use blam_sim::models::models::RenderModelMaterial;
use crate::app::model_preview::load::TagReader;
use blam_render::cache::texture_cache::OwnedTexture;
use blam_render::cache::texture_cache::TextureKey;
use blam_render::cache::texture_cache::TextureSource;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_plain::PlainMaterial;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, ValueType};
use crate::core::source::TagSource;

/// Bytes of a [`reach_level_layout`] vertex.
pub const LEVEL_STRIDE: usize = 56;

/// The semantics [`reach_level_layout`] feeds.
const LEVEL_SEMANTICS: [(&str, &[ValueType]); 5] = [
    ("POSITION0", &[ValueType::Vec3, ValueType::Vec4]),
    ("NORMAL0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD0", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
    ("TANGENT0", &[ValueType::Vec3, ValueType::Vec4]),
    ("TEXCOORD1", &[ValueType::Vec2, ValueType::Vec3, ValueType::Vec4]),
];

/// Reach's structure vertex (see the module doc): position (w the
/// handedness), normal, texcoord, tangent, lightmap texcoord; all floats.
pub fn reach_level_layout() -> VertexLayout {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let attribute = |semantic: &str, format, offset| VertexAttribute { location: at(semantic), format, offset };
    VertexLayout {
        stride: LEVEL_STRIDE as u32,
        attributes: vec![
            attribute("POSITION0", VertexFormat::Float32x4, 0),
            attribute("NORMAL0", VertexFormat::Float32x3, 16),
            attribute("TEXCOORD0", VertexFormat::Float32x2, 28),
            attribute("TANGENT0", VertexFormat::Float32x3, 36),
            attribute("TEXCOORD1", VertexFormat::Float32x2, 48),
        ],
    }
}

/// The vertex a structure pass is translated on: `world` for clusters,
/// `rigid` for instances, both fed by [`reach_level_layout`].
pub fn level_spec(vertex: Halo3Vertex) -> ReachVertexSpec {
    let semantics: FedSemantics = &LEVEL_SEMANTICS;
    ReachVertexSpec { vertex, layout: reach_level_layout(), semantics }
}

/// `mesh`'s vertices as [`reach_level_layout`] records, the lightmap
/// texcoords from `uvs` where given (a per-pixel instance's own set).
pub fn reach_level_vertices(mesh: &LevelMesh, uvs: Option<&[RealPoint2d]>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * LEVEL_STRIDE);
    for (i, v) in mesh.vertices.iter().enumerate() {
        let uv = uvs.and_then(|u| u.get(i)).copied().unwrap_or(v.lightmap_texcoord);
        let (n, t, b) = ([v.normal.i, v.normal.j, v.normal.k], [v.tangent.i, v.tangent.j, v.tangent.k], [v.binormal.i, v.binormal.j, v.binormal.k]);
        for x in [v.position.x, v.position.y, v.position.z, handedness_w(n, t, b), n[0], n[1], n[2], v.texcoord.x, v.texcoord.y, t[0], t[1], t[2], uv.x, uv.y] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
    }
    bytes
}

/// How a structure part draws (see the module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReachPartLighting {
    PerPixel,
    /// The BSP's per-vertex block `block`.
    PerVertex { block: u16 },
    /// Its own probe (an instance's record).
    Probe,
    /// No lightmap path: `static_sh` with the sky's light.
    Default,
}

impl ReachPartLighting {
    /// The lightmap rule's kind, for the entry.
    pub fn kind(self) -> ReachLighting {
        match self {
            Self::PerPixel => ReachLighting::PerPixel,
            Self::PerVertex { .. } => ReachLighting::PerVertex,
            Self::Probe => ReachLighting::Probe,
            Self::Default => ReachLighting::Unlit(LightingPolicy::SingleProbe),
        }
    }
}

/// A cluster part's path: per vertex when flagged and its cluster has a
/// per-vertex binding (X `0x826edd20`: "only parts flagged `per vertex
/// lightmap part` read it"), else per pixel when the BSP has the maps, else
/// the default. A `foliage` part (a `shader_foliage` material) is never
/// lightmapped on a cluster: MCC's cluster-part gate (reach_tag_test
/// `sub_140807890`) answers 0 for a part whose render method is `rmfl`, and
/// `select_mesh_entry_point_for_pass` (`0x14084C910`) then takes the mesh's
/// unlit entry. Instances have no such gate
/// (`update_cluster_instance_stream_and_determine_lighting_attributes`,
/// `0x14080CF80`).
pub fn cluster_part_lighting(part: &LevelPart, lighting: &ReachBspLighting, cluster: usize, foliage: bool) -> ReachPartLighting {
    if foliage {
        return ReachPartLighting::Default;
    }
    let per_vertex = lighting.clusters.get(cluster).copied().flatten();
    match per_vertex {
        Some(binding) if part.part_flags.per_vertex_lightmap_part => ReachPartLighting::PerVertex { block: binding.block },
        _ if lighting.per_pixel.is_some() => ReachPartLighting::PerPixel,
        _ => ReachPartLighting::Default,
    }
}

/// An instance's path from its record; per pixel only with its own UV set
/// of the mesh's size and the BSP's maps (else the default).
pub fn instance_part_lighting(record: Option<&ReachInstanceLighting>, has_uvs: bool, per_pixel_maps: bool) -> ReachPartLighting {
    match record {
        Some(ReachInstanceLighting::PerVertex { block, .. }) => ReachPartLighting::PerVertex { block: *block },
        Some(ReachInstanceLighting::Probe { .. }) => ReachPartLighting::Probe,
        Some(ReachInstanceLighting::PerPixel) if has_uvs && per_pixel_maps => ReachPartLighting::PerPixel,
        _ => ReachPartLighting::Default,
    }
}

/// The entries a structure part draws (see the module doc), those its
/// definition has: `(frame entry, rmdf entry)`. An opaque two-pass
/// `instance` part also answers [`SINGLE_PASS_FAR`] with its single-pass
/// twin, which the far stage draws when its instance is beyond the
/// single-pass distance (MCC Reach's visible entry bit 4).
pub fn part_entries(entry_points: &[String], transparent: bool, cannot_two_pass: bool, instance: bool, lighting: ReachPartLighting) -> Vec<(EntryName, &'static str)> {
    let has = |entry: &str| entry_points.iter().any(|known| known == entry);
    let kind = lighting.kind();
    let lit = static_entry(kind);
    let mut out = Vec::new();
    if transparent {
        out.push((LIT, lit));
    } else if cannot_two_pass {
        if let Some(single) = single_pass_entry(kind) {
            out.push((SINGLE_PASS, single));
        }
    } else {
        out.push((ALBEDO, "albedo"));
        out.push((LIT, lit));
        if instance && let Some(single) = single_pass_entry(kind) {
            out.push((SINGLE_PASS_FAR, single));
        }
    }
    out.retain(|(_, entry)| has(entry));
    out
}

/// A structure part's material: its Reach material (`None` where its method
/// did not build: the game frame draws nothing for it), and the debug
/// colourings' flat colour on the structure's vertices (as
/// `Halo3LevelMaterial` answers them).
pub struct StructureMaterial {
    pub game: Option<Arc<ReachMaterial>>,
    plain: PlainMaterial,
}

impl StructureMaterial {
    fn is_plain(entry: EntryName) -> bool {
        entry.0.starts_with("plain_")
    }

    fn game(&self, entry: EntryName) -> Option<&ReachMaterial> {
        if Self::is_plain(entry) { None } else { self.game.as_deref() }
    }
}

/// A faded instance's entries (`super::stipple::FADED_PASSES`) draw the
/// pass's own entry in mode 16; every other method answers for the pass's
/// own entry.
impl MaterialPasses for StructureMaterial {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.game.as_ref().map_or_else(Vec::new, |game| game.lod_biases())
    }

    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        if Self::is_plain(entry) {
            let layout = reach_level_layout().id();
            return self.plain.pass(entry, vertex).map(|pass| PassRef { layout, ..pass });
        }
        let (entry, faded) = super::stipple::unfade(entry);
        let pass = self.game.as_ref()?.pass(entry, vertex)?;
        Some(if faded { super::stipple::with_fade_stencil(pass) } else { pass })
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let entry = super::stipple::unfade(entry).0;
        if Self::is_plain(entry) { self.plain.textures(entry) } else { Vec::new() }
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        let entry = super::stipple::unfade(entry).0;
        if Self::is_plain(entry) { self.plain.uniforms(entry) } else { Vec::new() }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let entry = super::stipple::unfade(entry).0;
        self.game(entry).is_none_or(|game| game.merges_instances(entry))
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let entry = super::stipple::unfade(entry).0;
        match self.game(entry) {
            Some(game) => game.draw_textures(entry, draw),
            None => self.textures(entry),
        }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let entry = super::stipple::unfade(entry).0;
        match self.game(entry) {
            Some(game) => game.draw_uniforms(entry, draw),
            None => self.uniforms(entry),
        }
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let entry = super::stipple::unfade(entry).0;
        self.game(entry).map_or_else(Vec::new, |game| game.draw_storage(entry, draw))
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.game.as_ref().and_then(|game| game.stage(id)).or_else(|| self.plain.stage(id))
    }

    fn sort_layer(&self) -> SortLayer {
        self.game.as_ref().map_or(SortLayer::NORMAL, |game| game.sort_layer())
    }
}

/// A Reach bitmap as MCC Reach's DirectX 11 rasterizer creates it
/// (`rasterizer_bitmap_format_to_dxgi_format`, Reach Sapien `0x140B70010`,
/// table `0x141B3E9B0`): `dxn_mono_alpha` (format 44) is
/// `DXGI_FORMAT_BC5_UNORM` (83), sampled as (luminance, alpha, 0, 1) with no
/// swizzle. `blam_tags` decodes it the Xbox 360's way, (L, L, L, A); the
/// per-pixel lightmap's direction map is `dxn_mono_alpha`, and the DX11
/// path of `normalvmfTextureFetch` (kit `lightmap_sampling.fx`) reads it
/// `.xyxy`: the bandwidth in x, the visibility mask (the sun's shadow) in
/// y. Read (L, L, L, A), `.xyxy` put the bandwidth in the mask too, and
/// every per-pixel surface took the same partial sun, shadowed or not
/// (REACH-LM, forge_halo's flat rocks and sunlit cave floor). Its blocks are
/// BC5's (luminance the first half), so it goes up as `dxn`.
pub struct ReachBitmap(pub BitmapSource);

impl ReachBitmap {
    pub fn texture(self, sampler: SamplerState) -> MaterialTexture {
        let key = TextureKey::in_source(self.0.source.root_path(), &format!("{}:{:?}:reach", self.0.path, self.0.kind), self.0.image.max(0) as u32);
        MaterialTexture { key, sampler, source: Arc::new(self) }
    }
}

/// The format MCC Reach uploads a stored `format` as (see [`ReachBitmap`]).
pub fn reach_upload_format(format: BitmapFormat) -> BitmapFormat {
    if format == BitmapFormat::DxnMonoAlpha { BitmapFormat::Dxn } else { format }
}

impl TextureSource for ReachBitmap {
    fn load(&self) -> Result<OwnedTexture, String> {
        let mut texture = self.0.load()?;
        if let OwnedTexture::Bitmap { format, .. } = &mut texture {
            *format = reach_upload_format(*format);
        }
        Ok(texture)
    }
}

/// What a structure part lit by `part` binds of its BSP's `lighting` (the
/// per-pixel maps and scalar, or the per-vertex block; the direction LUT
/// is a method parameter, bound with the material's others), with the light table index `sky_light` a draw lit by no probe
/// reads. Water's parts bind the same (`reach::water`).
pub fn reach_level_bindings(source: &TagSource, lighting: Option<&ReachBspLighting>, part: ReachPartLighting, sky_light: Option<u32>) -> ReachLevelBindings {
    let clamp = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
    let bitmap = |reference: &TagRef, kind: InterfaceTextureKind, sampler: SamplerState| -> MaterialTexture {
        BitmapSource { source: source.clone(), path: reference.path.clone(), image: 0, kind }.texture(sampler)
    };
    let mut out = ReachLevelBindings { sky_light, ..Default::default() };
    match part {
        ReachPartLighting::PerPixel => {
            if let Some((direction, intensity, scalar)) = lighting.and_then(|l| l.per_pixel.as_ref()) {
                let direction = BitmapSource { source: source.clone(), path: direction.path.clone(), image: 0, kind: InterfaceTextureKind::D2 };
                out.direction = Some(ReachBitmap(direction).texture(clamp));
                out.intensity = Some(bitmap(intensity, InterfaceTextureKind::D2Array, clamp));
                out.compress = per_pixel_compress_constant(*scalar);
            }
        }
        ReachPartLighting::PerVertex { block } => {
            if let Some(buffer) = lighting.and_then(|l| l.per_vertex.get(usize::from(block))).and_then(Option::as_ref) {
                out.per_vertex = Some((StorageData::new(Arc::from(buffer.bytes.as_slice())), buffer.hdr_scale));
            }
        }
        ReachPartLighting::Probe | ReachPartLighting::Default => {}
    }
    out
}

/// A structure material a part asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StructureKey {
    bsp: u8,
    material: u16,
    lighting: ReachPartLighting,
    vertex: Halo3Vertex,
    cannot_two_pass: bool,
}

/// A render method read and resolved once.
struct Method {
    method: RenderMethod,
    /// Its dynamic environment map uniforms.
    dynamic: Vec<String>,
    gen3: Arc<crate::app::model_preview::gen3::shaders::Gen3Material>,
}

/// What [`ReachStructureBuilder::finish`] made.
#[derive(Debug, Clone, Default)]
pub struct StructureBuildStats {
    pub materials: usize,
    pub built: usize,
    /// Each refusal, once.
    pub failures: Vec<String>,
}

impl StructureBuildStats {
    fn fail(&mut self, why: String) {
        if !self.failures.contains(&why) {
            self.failures.push(why);
        }
    }
}

/// Per BSP, what its structure passes bind (the lightmap maps, blocks and
/// scalar, and the sky light's index), by [`blam_sim::scenario::scenario_constants::BspIndex`].
pub struct BspBindings {
    pub bsp: u8,
    pub lighting: ReachBspLighting,
}

/// Builds a level's structure materials: requests first (as the scene walks
/// parts), then every requested material resolved and translated at once.
pub struct ReachStructureBuilder {
    source: TagSource,
    names: blam_tags::text::TagNameIndex,
    /// Each request with its method and its debug colour.
    requests: Vec<(StructureKey, Option<TagRef>, [f32; 4])>,
    index: HashMap<StructureKey, u32>,
    pub stats: StructureBuildStats,
    /// Whether materials also translate their re-render light pass
    /// ([`Self::with_dynamic_lights`]).
    dynamic_lights: bool,
}

impl ReachStructureBuilder {
    pub fn new(source: &TagSource, definitions_root: &Path) -> Self {
        let game = source.game().map_or("haloreach", |g| g.as_str());
        Self {
            source: source.clone(),
            names: blam_tags::text::TagNameIndex::load_game_folder(definitions_root, game).unwrap_or_default(),
            requests: Vec::new(),
            index: HashMap::new(),
            stats: StructureBuildStats::default(),
            dynamic_lights: false,
        }
    }

    /// Translate each material's re-render light pass too (the level has
    /// re-render `stli` lights: `materials::DYNAMIC_LIGHT`). A method whose
    /// pass does not translate keeps its other passes (the reason in the
    /// stats).
    #[must_use]
    pub fn with_dynamic_lights(mut self, on: bool) -> Self {
        self.dynamic_lights = on;
        self
    }

    /// The material `bsp`'s `material` (method `method`) drawn with
    /// `lighting` on `vertex`: its index among the builder's materials.
    /// `colour` is what the debug colourings draw it in.
    #[allow(clippy::too_many_arguments)]
    pub fn request(&mut self, bsp: u8, material: u16, method: Option<&TagRef>, lighting: ReachPartLighting, vertex: Halo3Vertex, cannot_two_pass: bool, colour: [f32; 4]) -> u32 {
        let key = StructureKey { bsp, material, lighting, vertex, cannot_two_pass };
        if let Some(&found) = self.index.get(&key) {
            return found;
        }
        let at = self.requests.len() as u32;
        self.requests.push((key.clone(), method.cloned(), colour));
        self.index.insert(key, at);
        at
    }

    /// Every requested material, in request order; `None` where its method
    /// did not resolve or translate (the reason is in the stats returned).
    /// `bindings` are per BSP; `sky_lights` per BSP the light table index a
    /// draw lit by no probe reads (its BSP's sky, `scenario_sky::structure_sky_index`);
    /// `shaders` translate.
    pub fn finish(mut self, shaders: &mut ReachShaders, bindings: &[BspBindings], sky_lights: &[(u8, u32)]) -> (Vec<StructureMaterial>, StructureBuildStats) {
        let requests = std::mem::take(&mut self.requests);
        let reader = TagReader::with_game_shaders(&self.source, true);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&self.source);
        let mut methods: HashMap<String, Option<Arc<Method>>> = HashMap::new();
        let mut level_bindings: HashMap<(u8, ReachPartLighting), Arc<ReachLevelBindings>> = HashMap::new();
        let mut out = Vec::with_capacity(requests.len());
        // Every method resolved first, then the passes the loop below asks
        // for translated ahead on several threads (LOAD-PERF F). A method's
        // failure is noted where the loop first meets it, as before.
        let mut resolved = self.resolve_methods(&reader, &mut caches, &requests);
        self.prewarm(shaders, &requests, &resolved);
        for (key, reference, colour) in &requests {
            let method = match reference {
                Some(reference) => {
                    let id = format!("{}.{}", reference.path, reference.group).to_ascii_lowercase();
                    if let Some(known) = methods.get(&id) {
                        known.clone()
                    } else {
                        let made = match resolved.remove(&id).unwrap_or_else(|| self.method(&reader, &mut caches, reference).map(Arc::new)) {
                            Ok(method) => Some(method),
                            Err(why) => {
                                self.stats.fail(why);
                                None
                            }
                        };
                        methods.insert(id, made.clone());
                        made
                    }
                }
                None => None,
            };
            let level = match level_bindings.get(&(key.bsp, key.lighting)) {
                Some(known) => Arc::clone(known),
                None => {
                    let sky_light = sky_lights.iter().find(|(bsp, _)| *bsp == key.bsp).map(|&(_, light)| light);
                    let made = Arc::new(self.bindings(bindings.iter().find(|b| b.bsp == key.bsp).map(|b| &b.lighting), key.lighting, sky_light));
                    level_bindings.insert((key.bsp, key.lighting), Arc::clone(&made));
                    made
                }
            };
            let made = match &method {
                Some(method) => self.material(shaders, method, key, level),
                None => Err(format!("BSP {} material {}: no render method", key.bsp, key.material)),
            };
            let game = match made {
                Ok(material) => {
                    self.stats.built += 1;
                    Some(Arc::new(material))
                }
                Err(why) => {
                    self.stats.fail(why);
                    None
                }
            };
            out.push(StructureMaterial { game, plain: PlainMaterial::new(*colour) });
        }
        self.stats.materials = out.len();
        (out, self.stats)
    }

    /// The finished materials as scene entries.
    pub fn entries(materials: Vec<StructureMaterial>) -> Vec<MaterialEntry> {
        materials.into_iter().map(|material| MaterialEntry { passes: Arc::new(material) }).collect()
    }

    /// Each distinct method `requests` names, resolved in their order, by
    /// the key [`Self::finish`] keeps them under.
    fn resolve_methods(
        &self,
        reader: &TagReader,
        caches: &mut crate::app::model_preview::materials::ResolveCaches,
        requests: &[(StructureKey, Option<TagRef>, [f32; 4])],
    ) -> HashMap<String, Result<Arc<Method>, String>> {
        let mut resolved = HashMap::new();
        for (_, reference, _) in requests {
            let Some(reference) = reference else { continue };
            let id = format!("{}.{}", reference.path, reference.group).to_ascii_lowercase();
            resolved.entry(id).or_insert_with(|| {
                
                self.method(reader, caches, reference).map(Arc::new)
            });
        }
        resolved
    }

    /// The passes [`Self::material`] will ask for, translated ahead into
    /// the load's memo (LOAD-PERF F): its entries, vertex and sampler
    /// states. Changes nothing it gets; outside a load's memo, nothing runs.
    fn prewarm(&self, shaders: &mut ReachShaders, requests: &[(StructureKey, Option<TagRef>, [f32; 4])], resolved: &HashMap<String, Result<Arc<Method>, String>>) {
        use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
        if blam_shade::hlsl::program_memo::current().is_none() {
            return;
        }
        let mut passes = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (key, reference, _) in requests {
            let Some(reference) = reference else { continue };
            let id = format!("{}.{}", reference.path, reference.group).to_ascii_lowercase();
            let Some(Ok(method)) = resolved.get(&id) else { continue };
            let Some(definition) = shaders.definition(&method.method.definition_path) else { continue };
            if definition.name == "water" {
                continue;
            }
            let transparent = method.gen3.blend != blam_sim::render::render_blend::Gen3Blend::Opaque;
            let wanted = if definition.is_decal() {
                decal_entries(&definition.entry_points, method.gen3.after_lighting).unwrap_or_default()
            } else {
                part_entries(&definition.entry_points, transparent, key.cannot_two_pass, key.vertex == Halo3Vertex::Rigid, key.lighting)
            };
            let options: Vec<usize> = method.method.options.iter().map(|option| (*option).max(0) as usize).collect();
            let groups = crate::app::model_preview::next::games::halo3::materials::sampler_groups(&method.gen3);
            let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
            let vertex = level_spec(key.vertex).vertex;
            for (_, entry) in wanted {
                if seen.insert((id.clone(), entry, vertex)) {
                    passes.extend(Halo3Shaders::prewarm_pass(&definition, &options, entry, vertex, &states));
                }
            }
        }
        crate::app::model_preview::gen3::shaders::prewarm_passes(&self.source, &passes);
    }

    fn method(&self, reader: &TagReader, caches: &mut crate::app::model_preview::materials::ResolveCaches, reference: &TagRef) -> Result<Method, String> {
        let group = self.names.group_tag_for(&reference.group).ok_or_else(|| format!("{}: unknown group {}", reference.path, reference.group))?;
        let preview = RenderModelMaterial { shader_path: reference.path.clone(), shader_group: group, ..Default::default() };
        let resolved = crate::app::model_preview::materials::resolve_model_textures_with(reader, caches, std::slice::from_ref(&preview));
        let gen3 = resolved.first().and_then(|r| r.gen3.clone()).ok_or_else(|| format!("{}: no gen3 material", reference.path))?;
        let method = blam_sim::tag_files::tag_loader::reach_read_method(reader, &reference.path, &reference.group, group)?;
        let dynamic = blam_sim::tag_files::tag_loader::reach_dynamic_cubemaps(reader, &method);
        Ok(Method { method, dynamic, gen3 })
    }

    fn bindings(&self, lighting: Option<&ReachBspLighting>, part: ReachPartLighting, sky_light: Option<u32>) -> ReachLevelBindings {
        reach_level_bindings(&self.source, lighting, part, sky_light)
    }

    fn material(&mut self, shaders: &mut ReachShaders, method: &Method, key: &StructureKey, level: Arc<ReachLevelBindings>) -> Result<ReachMaterial, String> {
        let definition = shaders.definition(&method.method.definition_path).ok_or_else(|| format!("{} did not read", method.method.definition_path))?;
        if definition.name == "water" {
            return Err(format!("{}: water draws on its own vertex (stage 11), not ported", definition.path));
        }
        let transparent = method.gen3.blend != blam_sim::render::render_blend::Gen3Blend::Opaque;
        let wanted = if definition.is_decal() {
            decal_entries(&definition.entry_points, method.gen3.after_lighting).unwrap_or_default()
        } else {
            part_entries(&definition.entry_points, transparent, key.cannot_two_pass, key.vertex == Halo3Vertex::Rigid, key.lighting)
        };
        if wanted.is_empty() {
            return Err(format!("{}: no entry for {:?}", definition.path, key.lighting));
        }
        // Faces culled as MCC Reach culls them in every pass:
        // `render_mesh_part_default` (reach_tag_test 0x14084BAB0) sets the
        // method's mode, `sub_1407F1090`: none for `rmfl` (foliage), else
        // 2, D3D11 CULL_FRONT with clockwise fronts (the state word's
        // initial 0x2F, `sub_140895D00`): the counter-clockwise faces stay,
        // as our one-sided objects' `CullKey::BACK` keeps them. Decals stay
        // two-sided [deviation: coplanar sheets, kept as before].
        let two_sided = method.method.group_tag == super::materials::FOLIAGE_GROUP || definition.is_decal();
        let spec = level_spec(key.vertex);
        let mut made = ReachMaterial::with_entries(shaders, &method.method, Arc::clone(&method.gen3), &wanted, &spec, DepthConvention::Direct, two_sided, Some(level))?
            .with_dynamic_cubemaps(method.dynamic.clone());
        if self.dynamic_lights
            && !transparent
            && let Err(why) = made.add_dynamic_light(shaders, &method.method, &spec, DepthConvention::Direct, two_sided)
        {
            self.stats.fail(format!("re-render light pass: {why}"));
        }
        // What a re-render light's map draws the part with: entry 10
        // (`generate_shadow` reach_tag_test 0x14082DD80 draws the structure
        // through `c_structure_renderer::render_shadows_generate` 0x14080B9B0,
        // pass 3).
        if self.dynamic_lights && !transparent {
            made.add_shadow_generate(shaders, &definition, &method.method, &spec, DepthConvention::Direct);
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::geometry::geometry_definitions::{LevelVertex, MeshOwner};
    use blam_sim::scenario::scenario_lightmap_reach::ClusterPerVertex;
    use blam_tags::math::{RealPoint3d, RealVector3d};
    use blam_tags::render_model::GeometryPartType;

    fn part(per_vertex: bool) -> LevelPart {
        let mut part = LevelPart { material: 0, index_start: 0, index_count: 3, part_type: GeometryPartType::OpaqueNonShadowing, part_flags: Default::default(), sort: None };
        part.part_flags.per_vertex_lightmap_part = per_vertex;
        part
    }

    /// A flagged part of a cluster with a per-vertex binding reads its
    /// block; an unflagged part of the same cluster reads the maps; with no
    /// maps, the default. The control: the flag alone, without a binding,
    /// is not per vertex.
    #[test]
    fn cluster_parts_take_the_lightmap_path_their_flags_and_bindings_say() {
        let tag = |path: &str| TagRef { group: "bitmap".to_owned(), path: path.to_owned() };
        let mut lighting = ReachBspLighting {
            per_pixel: Some((tag("a"), tag("b"), 2.0)),
            clusters: vec![Some(ClusterPerVertex { block: 3, offset: 10, hdr_scale: 1.0 }), None],
            ..Default::default()
        };
        assert_eq!(cluster_part_lighting(&part(true), &lighting, 0, false), ReachPartLighting::PerVertex { block: 3 });
        assert_eq!(cluster_part_lighting(&part(false), &lighting, 0, false), ReachPartLighting::PerPixel);
        assert_eq!(cluster_part_lighting(&part(true), &lighting, 1, false), ReachPartLighting::PerPixel, "flagged, but no binding");
        lighting.per_pixel = None;
        assert_eq!(cluster_part_lighting(&part(false), &lighting, 0, false), ReachPartLighting::Default);
    }

    /// A foliage part of a cluster takes the default whatever its flags and
    /// the cluster's binding (MCC's cluster-part gate answers 0 for `rmfl`,
    /// reach_tag_test `sub_140807890`). The control: the same flagged part of
    /// the same cluster, not foliage, reads its per-vertex block, and an
    /// unflagged one the maps.
    #[test]
    fn foliage_cluster_parts_are_never_lightmapped() {
        let tag = |path: &str| TagRef { group: "bitmap".to_owned(), path: path.to_owned() };
        let lighting = ReachBspLighting {
            per_pixel: Some((tag("a"), tag("b"), 2.0)),
            clusters: vec![Some(ClusterPerVertex { block: 3, offset: 10, hdr_scale: 1.0 })],
            ..Default::default()
        };
        assert_eq!(cluster_part_lighting(&part(true), &lighting, 0, true), ReachPartLighting::Default);
        assert_eq!(cluster_part_lighting(&part(false), &lighting, 0, true), ReachPartLighting::Default);
        assert_eq!(cluster_part_lighting(&part(true), &lighting, 0, false), ReachPartLighting::PerVertex { block: 3 }, "control");
        assert_eq!(cluster_part_lighting(&part(false), &lighting, 0, false), ReachPartLighting::PerPixel, "control");
    }

    /// An instance follows its record; a per-pixel record needs its own UVs
    /// and the maps.
    #[test]
    fn instances_follow_their_record() {
        let probe = ReachInstanceLighting::Probe { probe: 2, terms: [[0.0; 4]; 4] };
        assert_eq!(instance_part_lighting(Some(&probe), false, true), ReachPartLighting::Probe);
        assert_eq!(instance_part_lighting(Some(&ReachInstanceLighting::PerVertex { block: 4, hdr_scale: 1.0 }), false, false), ReachPartLighting::PerVertex { block: 4 });
        assert_eq!(instance_part_lighting(Some(&ReachInstanceLighting::PerPixel), true, true), ReachPartLighting::PerPixel);
        assert_eq!(instance_part_lighting(Some(&ReachInstanceLighting::PerPixel), false, true), ReachPartLighting::Default);
        assert_eq!(instance_part_lighting(None, true, true), ReachPartLighting::Default);
    }

    /// Opaque: albedo then the static entry; transparent: the static entry
    /// alone; single-pass: the twin alone; an entry the definition lacks is
    /// dropped (the control: the full list differs from a short one).
    #[test]
    fn part_entries_follow_the_digest() {
        let full: Vec<String> = ["albedo", "static_per_pixel", "static_sh", "single_pass_per_pixel", "static_per_vertex"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(part_entries(&full, false, false, false, ReachPartLighting::PerPixel), [(ALBEDO, "albedo"), (LIT, "static_per_pixel")]);
        assert_eq!(part_entries(&full, true, false, false, ReachPartLighting::Default), [(LIT, "static_sh")]);
        assert_eq!(part_entries(&full, false, true, false, ReachPartLighting::PerPixel), [(SINGLE_PASS, "single_pass_per_pixel")]);
        assert_eq!(part_entries(&full, false, false, false, ReachPartLighting::PerVertex { block: 0 }), [(ALBEDO, "albedo"), (LIT, "static_per_vertex")]);
        // An instance part also answers the far stage with its twin; a
        // cluster part (above) does not.
        assert_eq!(
            part_entries(&full, false, false, true, ReachPartLighting::PerPixel),
            [(ALBEDO, "albedo"), (LIT, "static_per_pixel"), (SINGLE_PASS_FAR, "single_pass_per_pixel")]
        );
        let short: Vec<String> = vec!["albedo".to_owned()];
        assert_eq!(part_entries(&short, false, false, true, ReachPartLighting::PerPixel), [(ALBEDO, "albedo")]);
    }

    /// F17: a per-vertex structure part's lit pass (forge_halo's rocks,
    /// `shader_terrain`, `static_per_vertex`) reads the direction LUT as the
    /// DX11 compile names it, `UserParameterTexture_g_direction_lut`, a
    /// method parameter the GL preview's material never binds (none of its
    /// entries reads it). It binds the parameter's default bitmap,
    /// `rasterizer\direction_lut_1002`, not the white stand-in (which
    /// pointed every probe's lobe along (1, 1, 1) and left sideways-facing
    /// rocks near black): its texel 16 decodes, `.wzyx`, to the LUT's
    /// direction 16 as blam-sim reads it. The control: the same method on
    /// the default path reads no LUT.
    #[test]
    fn a_per_vertex_part_binds_the_direction_lut() {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::HaloReach) else { return };
        let source = kit_source_at(&root, GameId::HaloReach);
        let mut shaders = super::super::shaders::ReachShaders::new(&source);
        let mut builder = ReachStructureBuilder::new(&source, &crate::core::bundled::locate_definitions_root());
        let rocks = TagRef { group: "shader_terrain".to_owned(), path: "levels\\multi\\forge_halo\\shaders\\forge_halo_rocks".to_owned() };
        let per_vertex = builder.request(0, 0, Some(&rocks), ReachPartLighting::PerVertex { block: 0 }, Halo3Vertex::Rigid, false, [1.0; 4]);
        let default = builder.request(0, 0, Some(&rocks), ReachPartLighting::Default, Halo3Vertex::Rigid, false, [1.0; 4]);
        let (built, stats) = builder.finish(&mut shaders, &[], &[]);
        let game = |at: u32| built[at as usize].game.clone().unwrap_or_else(|| panic!("material {at} did not build: {stats:?}"));
        let material = game(per_vertex);
        let keys = material.bound_texture_keys(LIT);
        let bound: Vec<_> = keys.iter().filter(|(name, _)| name.ends_with("g_direction_lut")).collect();
        assert_eq!(bound.len(), 1, "the per-vertex pass reads the LUT once: {keys:?}");
        assert_eq!(bound[0].0, "UserParameterTexture_g_direction_lut");
        assert!(!super::super::materials::is_stand_in(&bound[0].1), "a stand-in: {keys:?}");
        let lut = material.parameter_texture("UserParameterTexture_g_direction_lut").expect("the LUT is a parameter texture");
        let blam_sim::bitmaps::bitmap_images::Image::Flat(image) = &*lut.image else { panic!("a flat LUT") };
        assert_eq!((image.width, image.height), (92, 1));
        let tag = crate::app::export::load_referenced_tag_from_source(&source, "rasterizer\\direction_lut_1002", "bitmap", *b"bitm").unwrap();
        let expected = blam_sim::scenario::scenario_lightmap_reach::direction_lut_read(&tag).unwrap()[16];
        // The decode biases each signed word's high byte by 128.
        let channel = |c: usize| (f32::from(image.rgba[16 * 4 + c]) - 128.0) / 127.0;
        let got = [channel(3), channel(2), channel(1)];
        for (g, e) in got.iter().zip(expected) {
            assert!((g - e).abs() < 0.02, "texel 16 {got:?}, the LUT's {expected:?}");
        }
        let control = game(default).bound_texture_keys(LIT);
        assert!(control.iter().all(|(name, _)| !name.ends_with("g_direction_lut")), "{control:?}");
    }

    /// Why a parameter texture that binds the stand-in is what the game
    /// does too, if it is (`render_method_submit`'s bitmap loop, Ares
    /// `render_methods/render_method_submit.cpp` 1917-1945: an extern is
    /// filled at draw time by `set_dynamic_extern_texture`; a `NONE`
    /// reference with no extern binds nothing).
    fn game_leaves_unbound(reader: &crate::app::model_preview::load::TagReader, method: &blam_tags::render_method::RenderMethod, uniform: &str) -> Option<&'static str> {
        use crate::app::model_preview::gen3::materials::{ParameterBinding, parameter_binding};
        // `shadow_generate.fx`: a dynamic light entry declares it
        // `PARAM_SAMPLER_2D_FIXED(shadow_depth_map_1, 5)`, the sampler the
        // re-render light binds its shadow map to; no method value names it
        // (`pass_textures`' `dynamic_light` branch binds the light's map).
        if uniform == "UserParameterTexture_shadow_depth_map_1" {
            return Some("the re-render light's shadow map, a fixed sampler the light binds");
        }
        match parameter_binding(reader, method, uniform)? {
            ParameterBinding::Extern(_) => Some("an extern, filled at draw time"),
            ParameterBinding::Nothing => Some("no value and no default: the game binds nothing"),
            ParameterBinding::Bitmap { path, .. } => reader.load(&path, "bitmap", *b"bitm").is_err().then_some("its bitmap is missing from the kit: a NONE reference, nothing bound"),
        }
    }

    /// Each method parameter texture (`UserParameterTexture_<name>`) a
    /// structure part's or a placed object's pass reads in `level` that
    /// binds the stand-in: `(failures, allowed)`, a failure being one the
    /// game binds a bitmap for, by material and entry.
    fn parameter_texture_fallthroughs(level: &str) -> Option<(Vec<String>, Vec<String>)> {
        use blam_sim::tag_files::tag_fields::elements;
        use blam_sim::tag_files::tag_fields::object_block;
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::load::TagReader;
        use crate::core::game::GameId;
        use blam_shade::interface::{TextureOrigin, texture_binding_name};
        let root = kit_root(GameId::HaloReach)?;
        let source = kit_source_at(&root, GameId::HaloReach);
        let reader = TagReader::new(&source);
        let Ok(scenario) = reader.load(level, "scenario", *b"scnr") else {
            eprintln!("kit skipped: no {level}.scenario");
            return None;
        };
        // (group tag, extension, path) of each render method.
        type Method = (u32, String, String);
        let reference = |element: &blam_tags::TagStruct<'_>, field: &str| -> Option<Method> {
            let (group, path) = element.read_tag_ref_with_group(field)?;
            Some((group, blam_tags::paths::group_tag_to_extension(group)?.to_owned(), path))
        };
        let unique = |list: &mut Vec<Method>| {
            list.sort_by_key(|a| a.2.to_ascii_lowercase());
            list.dedup_by(|a, b| a.2.eq_ignore_ascii_case(&b.2));
        };
        // Structure: every BSP material on every lightmap path and vertex.
        let mut structure: Vec<Method> = Vec::new();
        for bsp in elements(scenario.root(), "structure bsps") {
            let Some(path) = bsp.read_tag_ref_path("structure bsp") else { continue };
            let Ok(sbsp) = reader.load(&path, "scenario_structure_bsp", *b"sbsp") else { continue };
            structure.extend(elements(sbsp.root(), "materials").iter().filter_map(|m| reference(m, "render method")));
        }
        unique(&mut structure);
        // Objects: each palette's object, its model's render model's materials.
        let mut objects: Vec<Method> = Vec::new();
        for palette in ["scenery palette", "crate palette", "machine palette", "control palette", "biped palette", "vehicle palette", "weapon palette", "equipment palette"] {
            for entry in elements(scenario.root(), palette) {
                let Some((group, path)) = entry.read_tag_ref_with_group("name") else { continue };
                let Some(extension) = blam_tags::paths::group_tag_to_extension(group) else { continue };
                let Ok(tag) = reader.load(&path, extension, group.to_be_bytes()) else { continue };
                let Some(model) = object_block(&tag, "model").and_then(|holder| holder.read_tag_ref_path("model")).filter(|p| !p.is_empty()) else { continue };
                let Ok(model) = reader.load(&model, "model", *b"hlmt") else { continue };
                let Some(render) = model.root().read_tag_ref_path("render model").filter(|p| !p.is_empty()) else { continue };
                let Ok(render) = reader.load(&render, "render_model", *b"mode") else { continue };
                objects.extend(elements(render.root(), "materials").iter().filter_map(|m| reference(m, "render method")));
            }
        }
        unique(&mut objects);

        let mut shaders = super::super::shaders::ReachShaders::new(&source);
        let mut materials: Vec<(String, Arc<super::super::materials::ReachMaterial>, Arc<blam_tags::render_method::RenderMethod>)> = Vec::new();
        let mut builder = ReachStructureBuilder::new(&source, &crate::core::bundled::locate_definitions_root()).with_dynamic_lights(true);
        let lightings = [ReachPartLighting::PerVertex { block: 0 }, ReachPartLighting::PerPixel, ReachPartLighting::Probe, ReachPartLighting::Default];
        let mut asked = Vec::new();
        for (i, (group, extension, path)) in structure.iter().enumerate() {
            let Ok(method) = blam_sim::tag_files::tag_loader::reach_read_method(&reader, path, extension, *group) else { continue };
            let method = Arc::new(method);
            let request = TagRef { group: extension.clone(), path: path.clone() };
            for lighting in lightings {
                for vertex in [Halo3Vertex::World, Halo3Vertex::Rigid] {
                    for single in [false, true] {
                        let at = builder.request(0, i as u16, Some(&request), lighting, vertex, single, [1.0; 4]);
                        asked.push((at, format!("{path} {lighting:?} {vertex:?}{}", if single { " single-pass" } else { "" }), Arc::clone(&method)));
                    }
                }
            }
        }
        let (built, _) = builder.finish(&mut shaders, &[], &[]);
        for (at, label, method) in asked {
            if let Some(game) = built[at as usize].game.clone() {
                materials.push((label, game, method));
            }
        }
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        for (group, extension, path) in &objects {
            let preview = blam_sim::models::models::RenderModelMaterial { shader_path: path.clone(), shader_group: *group, ..Default::default() };
            let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, std::slice::from_ref(&preview));
            let Some(gen3) = resolved.first().and_then(|r| r.gen3.clone()) else { continue };
            let Ok(read) = blam_sim::tag_files::tag_loader::reach_read_method(&reader, path, extension, *group) else { continue };
            let Ok(made) = super::super::materials::ReachMaterial::new(&mut shaders, &read, gen3, blam_sim::render::render_view::DepthConvention::Direct, false) else { continue };
            materials.push((format!("{path} (object)"), Arc::new(made), Arc::new(read)));
        }
        println!("{level}: {} structure methods, {} object methods, {} materials", structure.len(), objects.len(), materials.len());
        let (mut failures, mut allowed) = (Vec::new(), Vec::new());
        for (label, material, method) in &materials {
            for (entry, keys) in material.all_bound_texture_keys() {
                for (name, key) in keys {
                    if texture_binding_name(&name).0 != TextureOrigin::UserParameter || !super::super::materials::is_stand_in(&key) || material.binds_at_draw(&name) {
                        continue;
                    }
                    match game_leaves_unbound(&reader, method, &name) {
                        Some(why) => allowed.push(format!("{name}: {why} ({label} {})", entry.0)),
                        None => failures.push(format!("{label} {}: {name}", entry.0)),
                    }
                }
            }
        }
        // The control: a name no method declares does fall through.
        let Some((_, material, _)) = materials.first() else { panic!("{level}: no material built") };
        assert!(super::super::materials::is_stand_in(&material.key_for_binding("UserParameterTexture_no_such_parameter", InterfaceTextureKind::D2)), "an unknown name resolved");
        for list in [&mut failures, &mut allowed] {
            list.sort();
            list.dedup();
        }
        Some((failures, allowed))
    }

    /// F17 guard: on forge_halo and m10, every method parameter texture a
    /// structure part's pass (each lightmap path, world and rigid, two-pass
    /// and single-pass, with the re-render light pass) or a placed object's
    /// pass reads binds the bitmap the game binds (the method's own, its
    /// option's or `global_shader_options`' default), never the stand-in.
    /// The stand-in is allowed only where the game binds no bitmap either
    /// (`game_leaves_unbound`: an extern filled at draw time, a parameter
    /// with no value and no default, a bitmap missing from the kit) and for
    /// the dynamic environment maps (the instance's cubemap at draw time).
    /// The control (inside): an unknown name does fall through.
    #[test]
    fn every_parameter_texture_a_level_pass_reads_binds_a_bitmap() {
        let mut failures = Vec::new();
        for level in ["levels\\multi\\forge_halo\\forge_halo", "levels\\solo\\m10\\m10"] {
            let Some((found, allowed)) = parameter_texture_fallthroughs(level) else { continue };
            let mut reasons: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for line in &allowed {
                *reasons.entry(line.split(" (").next().unwrap_or(line).to_owned()).or_default() += 1;
            }
            for (reason, count) in &reasons {
                println!("{level}: allowed {count}× {reason}");
            }
            for line in &found {
                println!("falls through: {line}");
            }
            failures.extend(found);
        }
        assert!(failures.is_empty(), "{} parameter textures fall through to the stand-in where the game binds a bitmap (listed above)", failures.len());
    }

    /// F17: a Reach halogram's lit pass no longer binds `opacity_texture`.
    /// `halogram.fx` includes `entry_points.fx`, whose
    /// `calc_alpha_blend_opacity` samples `opacity_texture` in blend.fx's
    /// `#else` branch; a halogram's definition has no `alpha_blend_source`
    /// category, so every `ALPHA_BLEND_SOURCE(..)` test is false and nothing
    /// reads the sample. fxc removes it (no `halogram_templates` template
    /// names `opacity_texture`); the wgpu emitter now does too (dead
    /// locals). The control: `for_forge_glass` (`shader`, template
    /// `_0_1_0_1_1_1_0_3_0_0_0_3`, `alpha_blend_source` 3: opacity map
    /// alpha) still reads it, bound to its own bitmap.
    #[test]
    fn a_halogram_reads_no_opacity_texture_and_glass_still_does() {
        use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
        use crate::app::model_preview::load::TagReader;
        use crate::core::game::GameId;
        let Some(root) = kit_root(GameId::HaloReach) else { return };
        let source = kit_source_at(&root, GameId::HaloReach);
        let reader = TagReader::new(&source);
        let mut shaders = super::super::shaders::ReachShaders::new(&source);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        let mut build = |path: &str, group: &[u8; 4]| {
            let group = u32::from_be_bytes(*group);
            let extension = blam_tags::paths::group_tag_to_extension(group).expect("a render method group");
            let preview = blam_sim::models::models::RenderModelMaterial { shader_path: path.to_owned(), shader_group: group, ..Default::default() };
            let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, std::slice::from_ref(&preview));
            let gen3 = resolved.first().and_then(|r| r.gen3.clone()).unwrap_or_else(|| panic!("{path}: no gen3 material"));
            let method = blam_sim::tag_files::tag_loader::reach_read_method(&reader, path, extension, group).unwrap();
            super::super::materials::ReachMaterial::new(&mut shaders, &method, gen3, blam_sim::render::render_view::DepthConvention::Direct, false).unwrap()
        };
        let opacity = "UserParameterTexture_opacity_texture";
        for halogram in ["levels\\shared\\shaders\\lights\\fx_lightvolume_comb_dusty_red", "levels\\solo\\m10\\shaders\\m10_computer_screen_holo"] {
            let material = build(halogram, b"rmhg");
            let passes = material.all_bound_texture_keys();
            assert!(!passes.is_empty(), "{halogram}: no pass");
            for (entry, keys) in &passes {
                assert!(keys.iter().all(|(name, _)| name != opacity), "{halogram} {}: {keys:?}", entry.0);
            }
        }
        let glass = build("objects\\levels\\forge\\shaders\\for_forge_glass", b"rmsh");
        let bound: Vec<_> = glass.all_bound_texture_keys().into_iter().flat_map(|(_, keys)| keys).filter(|(name, _)| name == opacity).collect();
        assert!(!bound.is_empty(), "the glass reads its opacity map");
        assert!(bound.iter().all(|(_, key)| !super::super::materials::is_stand_in(key)), "{bound:?}");
    }

    /// 56-byte records: the position's w the handedness, the lightmap
    /// texcoord last, an instance's own UVs in place of the mesh's.
    #[test]
    fn level_vertices_carry_handedness_and_the_lightmap_texcoord() {
        let v = LevelVertex {
            position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 },
            normal: RealVector3d { i: 0.0, j: 0.0, k: 1.0 },
            tangent: RealVector3d { i: 1.0, j: 0.0, k: 0.0 },
            binormal: RealVector3d { i: 0.0, j: -1.0, k: 0.0 },
            lightmap_texcoord: RealPoint2d { x: 0.25, y: 0.75 },
            ..Default::default()
        };
        let mesh = LevelMesh { vertices: vec![v], indices: vec![0], owner: MeshOwner::Cluster(0), ..Default::default() };
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let bytes = reach_level_vertices(&mesh, None);
        assert_eq!(bytes.len(), LEVEL_STRIDE);
        assert_eq!(float(&bytes, 12), 0.0, "a mirrored binormal: w = 0");
        assert_eq!((float(&bytes, 48), float(&bytes, 52)), (0.25, 0.75));
        let own = reach_level_vertices(&mesh, Some(&[RealPoint2d { x: 0.5, y: 0.5 }]));
        assert_eq!(float(&own, 48), 0.5);
        let layout = reach_level_layout();
        assert_eq!(layout.attributes.iter().map(|a| a.format.size()).sum::<u32>(), layout.stride);
    }
}
