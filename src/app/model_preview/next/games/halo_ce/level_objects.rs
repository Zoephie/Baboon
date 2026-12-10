//! A Halo CE level's placed objects and skies on the wgpu renderer: each
//! object's gbxmodel loaded as the object preview loads it, its shaders
//! resolved by the GL preview's CE resolve into dx9 passes
//! ([`CePassMaterial`]), one mesh per model shared by every object of it,
//! placed by the placement's matrix and lit by CE-E's object lighting
//! (`Halo1LevelAssembly::object_lights`, `lights_prepare_for_object_static`
//! MCC `0x7FAEE0`); and each sky's model, drawn first, at the camera.
//!
//! The game:
//! - Objects (pass 3, `render_objects` MCC `0x830B60`) draw their opaque
//!   parts with depth written; their transparent parts queue into the
//!   shared transparent sort (1-ce §1.2, §8.2). A lit model stage takes the
//!   object's `render_lighting`: ambient, two distant lights (c21–c25 of
//!   `model.vsh`, the GL preview's rows 4–7; [`CeLighting`]).
//! - The sky (pass 1, `render_sky` MCC `0x831FC0`, 1-ce §4.3): the camera
//!   cluster's sky when it has a model; its node orientations the default
//!   ones with the sky's `animations` overlays applied on the scene clock
//!   (`sky_animation`, G-CE2); placed at `camera + (p −
//!   camera) / 1024`; drawn immediately in part order with the depth test
//!   off (geometry flag bit 3) and each pass's own blend, white lighting.
//!
//! Region permutations follow the placement's `desired permutation`
//! ([`ce_region_permutation`], `object_choose_random_region_permutations`
//! MCC `0x8068A0`, 2-ce §1.4): a region takes its permutation named
//! `-<variant>`, else one with no number; where the game draws at random
//! (no variant, or several candidates, on the global seed) the first
//! candidate is taken. The objects' fog constants come from the level view
//! per draw (3-ce §A.2.5).
//!
//! W10b: each object's functions run on the scene clock
//! (`object_compute_function_values`, the GL preview's `CeObjectFunctions`,
//! inputs at rest with a device's power and position as the scenario places
//! it, 57 ticks a datum apart); its `modifier shader` draws over every part
//! as the GL preview's hologram layer does (`render_object_list`); its
//! dynamic `light` attachments are placed at their markers
//! (`dynamic_lights`) and the two that reach it light it (c15–c20); a
//! shadow caster gets a mirror mesh for its shadow map (`shadows`). G-CE3:
//! its lights with a `lens flare` (dynamic or not) submit a flare at every
//! instance of their marker (`flares::ce_object_light_flares`).
//!
//! Not here (noted): the bind pose for objects (no animation), a pass's
//! `numeric` show test at the object's outputs (taken at
//! rest, outputs 0, when the shared mesh is built).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::objects::object_attachments_halo1::{Halo1Attachment, Halo1ShadowMatrix, halo1_attachments_read, halo1_device_power};
use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1LevelAssembly, halo1_camera_cluster};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider as _;

use super::dynamic_lights::{CeDynamicLight, CeLightLooks, ce_object_lights, ce_object_point_lights};
use super::flares::{CeLightFlare, ce_object_light_flares};
use super::materials::CeObjectFunctionState;
use super::sky_animation::{CeSkyAnimation, SkyAnimationRead};
use super::shadows::{CasterInput, CeShadowMapMaterial, shadow_map_source};
use crate::app::model_preview::ce::functions::{CeObjectFunctions, read_ce_modifier_shader, read_ce_object_functions};
use crate::app::model_preview::ce::markers::{CeMarker, CeObjectMarkers};
use crate::app::model_preview::data::RenderModelPreviewMaterial;

use super::level_view::CeLevelView;
use super::materials::{CeLighting, CeObjectValues, CePassMaterial, DECAL, OPAQUE, TRANSPARENT, complex_fog};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use super::object_frame::object_vertices;
use crate::app::model_preview::data::{ModelPreviewLayer, RenderModelPreview};
use crate::app::model_preview::dx9::draw::sort_points;
use crate::app::model_preview::dx9::passes::{Dx9DrawPass, Dx9Fragment, Dx9Layer};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::ResolveCaches;
use crate::app::model_preview::next::games::halo3::materials::skinned_layout;
use crate::app::model_preview::next::games::halo3::objects::placement_transform;
use crate::app::model_preview::next::gpu::pipeline::CompareKey;
use crate::app::model_preview::next::level::provider::SourceProvider;
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::{
    DrawableTags, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId, Scene,
    SortPoint,
};
use crate::core::source::TagSource;

/// The pick kind of a sky's instances (objects are `PickId::object`).
pub const SKY_PICK_KIND: u8 = 7;

/// What a model's materials became: its preview material index → the
/// scene materials of its passes, in pass order, each with its part kind.
type BuiltMaterials = HashMap<usize, Vec<(MaterialId, PartKind)>>;

/// A gbxmodel as the object preview loads it, and its records.
struct LoadedModel {
    preview: Arc<RenderModelPreview>,
    vertices: Arc<[u8]>,
    indices: Arc<[u32]>,
}

/// (model, sky, variant, modifier shader): what one object mesh is built from.
type MeshKey = (String, bool, Option<i32>, Option<String>);

/// The objects and skies of a level, built.
#[derive(Default)]
pub struct CeLevelObjects {
    /// Scene instances of the objects, in order.
    pub instances: std::ops::Range<u32>,
    /// Objects placed (with at least one part drawn).
    pub placed: usize,
    /// Distinct models meshed.
    pub models: usize,
    pub materials: Vec<Arc<CePassMaterial>>,
    /// Per level object (`Level::objects` order): what its draws read.
    pub(in crate::app::model_preview) values: Arc<Vec<Arc<CeObjectValues>>>,
    /// Per scenario sky with a model that built: its index and its scene
    /// instances.
    pub skies: Vec<(u16, Vec<u32>)>,
    /// The skies whose `animations` the game applies: index and overlays.
    pub sky_animations: Vec<(u16, Arc<CeSkyAnimation>)>,
    /// The placed objects' dynamic lights, in the world.
    pub(in crate::app::model_preview) lights: Vec<Arc<CeDynamicLight>>,
    /// The lens flares the placed objects' lights submit, one per marker
    /// instance (`flares::ce_object_light_flares`; G-CE3), which
    /// `flares::ce_place_flares` takes.
    pub(in crate::app::model_preview) light_flares: Vec<CeLightFlare>,
    /// The shadow casters' inputs (`shadows::ce_place_shadows` places them).
    pub casters: Vec<CasterInput>,
    /// Objects drawn with a `modifier shader` over them.
    pub modified: usize,
    /// Per level object: its bounding sphere `(centre, radius)`
    /// (`halo1_object_sphere`), which the lights and the shadows read.
    pub spheres: Vec<([f32; 3], f32)>,
    pub notes: Vec<String>,
}

/// Loads, resolves and meshes the level's models once each.
pub(in crate::app::model_preview) struct CeObjectBuilder<'a> {
    source: &'a TagSource,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    reader: TagReader,
    caches: ResolveCaches,
    models: HashMap<String, Option<Rc<LoadedModel>>>,
    /// (model, sky, variant, modifier shader) → its mesh, or nothing when no
    /// part built.
    meshes: HashMap<MeshKey, Option<MeshId>>,
    /// (model, variant) → its shadow mirror (`shader_model` parts' map pass).
    shadow_meshes: HashMap<(String, Option<i32>), Option<MeshId>>,
    shadow_source: Option<Arc<str>>,
    pub materials: Vec<Arc<CePassMaterial>>,
    /// The level's view fog: object passes built with it take their fog
    /// constants per draw.
    pub fog: Option<Arc<CeLevelView>>,
    /// Units' integrated lights switched on (the function inputs
    /// `integrated light toggle` and `integrated light power` 1, a light
    /// turned on with a full charge); off by default (their resting
    /// inputs, at which the kit's flashlights and headlights are black), as
    /// a level starts.
    pub integrated_lights_on: bool,
    pub notes: Vec<String>,
}

impl<'a> CeObjectBuilder<'a> {
    pub fn new(source: &'a TagSource) -> Self {
        Self {
            source,
            names: None,
            reader: TagReader::with_game_shaders(source, true),
            caches: crate::app::model_preview::materials::resolve_caches(source),
            models: HashMap::new(),
            meshes: HashMap::new(),
            shadow_meshes: HashMap::new(),
            shadow_source: None,
            materials: Vec::new(),
            fog: None,
            integrated_lights_on: false,
            notes: Vec::new(),
        }
    }

    fn model(&mut self, path: &str) -> Option<Rc<LoadedModel>> {
        if let Some(known) = self.models.get(path) {
            return known.clone();
        }
        let loaded = match self.load_model(path) {
            Ok(loaded) => Some(Rc::new(loaded)),
            Err(why) => {
                self.notes.push(format!("{path}: {why}"));
                None
            }
        };
        self.models.insert(path.to_owned(), loaded.clone());
        loaded
    }

    fn load_model(&mut self, path: &str) -> Result<LoadedModel, String> {
        use crate::core::format::TagNameIndexExt as _;
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, crate::core::game::GameId::HaloCe).map_err(|error| error.to_string())?;
            self.names = Some(Rc::new(names));
        }
        let names = self.names.clone().expect("loaded above");
        let tag = crate::app::export::load_referenced_tag_from_source(self.source, path, "gbxmodel", *b"mod2").map_err(|error| error.to_string())?;
        let key = format!("{path}.gbxmodel");
        let entry = crate::core::source::TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(*b"mod2"),
            group_name: Some(crate::core::source::intern_group_name("gbxmodel")),
            location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
            key,
        };
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        let vertices = object_vertices(&data.preview.vertices)?;
        Ok(LoadedModel { vertices: Arc::from(vertices), indices: Arc::from(data.preview.indices.as_slice()), preview: data.preview })
    }

    /// The scene materials of `preview`'s materials the drawn batches name:
    /// each pass of the opaque layer (`Dx9Layer::Lightmap`: the object path
    /// with the engine's lighting; blended passes as decals) and of the
    /// transparent layer. A sky's every pass draws in the sky stage, its
    /// depth test off.
    fn build_materials(&mut self, scene: &mut Scene, preview: &RenderModelPreview, wanted: &[usize], sky: bool, modifier: Option<&RenderModelPreviewMaterial>) -> BuiltMaterials {
        let indices: Vec<usize> = wanted.iter().copied().filter(|&index| index < preview.materials.len()).collect();
        let mut subset: Vec<_> = indices.iter().map(|&index| preview.materials[index].clone()).collect();
        // The object's `modifier shader`, last: the resolve's finish hands its
        // transparent passes to every material's hologram layer
        // (`share_object_layers`), drawn over each part.
        subset.extend(modifier.cloned());
        let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&self.reader, &mut self.caches, &subset);
        let layout = skinned_layout().id();
        let outputs = [0.0f32; 4];
        let shows = |pass: &&Dx9DrawPass| pass.numeric.as_ref().is_none_or(|numeric| numeric.shows(&outputs));
        let mut built = BuiltMaterials::new();
        for ((&index, material), textures) in indices.iter().zip(&subset).zip(&resolved) {
            if material.overlays_object() {
                self.notes.push(format!("{}: a modifier shader, not drawn", material.shader_path));
                continue;
            }
            let opaque = textures.dx9_layers[Dx9Layer::Lightmap as usize].iter().filter(shows).map(|pass| {
                let entry = if sky { TRANSPARENT } else if pass.blend.is_some() { DECAL } else { OPAQUE };
                (pass, entry, PartKind::Opaque)
            });
            let transparent = textures.dx9_layers[Dx9Layer::Transparent as usize].iter().filter(shows).map(|pass| (pass, TRANSPARENT, PartKind::Transparent));
            let overlay = textures.dx9_layers[Dx9Layer::Hologram as usize].iter().filter(|_| !sky).filter(shows).map(|pass| (pass, TRANSPARENT, PartKind::Transparent));
            let mut made = Vec::new();
            let mut failed = None;
            for (pass, entry, kind) in opaque.chain(transparent).chain(overlay) {
                let mut pass = pass.clone();
                if !sky
                    && self.fog.is_some()
                    && pass.stage == Dx9VertexStage::CeModel
                    && let Some(text) = complex_fog(&pass.fragment)
                {
                    pass.fragment = Dx9Fragment::from(text);
                }
                match CePassMaterial::new(pass, entry, layout, false) {
                    Ok(material) => {
                        if let Some(fog) = self.fog.as_ref().filter(|_| !sky) {
                            material.set_fog(Arc::clone(fog));
                        }
                        let material = if sky {
                            // Geometry flag bit 3: no depth test, no write.
                            material.with_state(|state| {
                                state.depth_compare = CompareKey::new(wgpu::CompareFunction::Always);
                                state.depth_write = false;
                            })
                        } else {
                            material
                        };
                        made.push((material, kind));
                    }
                    Err(why) => {
                        failed = Some(why);
                        break;
                    }
                }
            }
            if let Some(why) = failed {
                self.notes.push(format!("{}: {why}", material.shader_path));
                continue;
            }
            if made.is_empty() {
                continue;
            }
            let ids = made
                .into_iter()
                .map(|(material, kind)| {
                    let id = MaterialId(scene.materials.len() as u32);
                    let material = Arc::new(material);
                    scene.materials.push(MaterialEntry { passes: material.clone() });
                    self.materials.push(material);
                    (id, kind)
                })
                .collect();
            built.insert(index, ids);
        }
        built
    }

    /// `path`'s mesh (once per model and sky flag): the batches of each
    /// region's first permutation, a part per pass, transparent parts
    /// sorting from their batch's point.
    pub fn mesh(&mut self, scene: &mut Scene, path: &str, sky: bool) -> Option<MeshId> {
        self.mesh_of_variant(scene, path, sky, None, None)
    }

    /// [`Self::mesh`] with each region at the permutation `variant` (the
    /// placement's `desired permutation`) picks, and the object's `modifier
    /// shader` (group, path) drawn over every part.
    pub fn mesh_of_variant(&mut self, scene: &mut Scene, path: &str, sky: bool, variant: Option<i32>, modifier: Option<&(u32, String)>) -> Option<MeshId> {
        let key = (path.to_owned(), sky, variant.filter(|v| *v > 0), modifier.map(|(_, path)| path.to_ascii_lowercase()));
        if let Some(known) = self.meshes.get(&key) {
            return *known;
        }
        let overlay = modifier.map(|(group, shader)| RenderModelPreviewMaterial {
            shader_path: shader.clone(),
            shader_group: *group,
            ce: crate::app::model_preview::ce::CeMaterialLook { overlay: true, permutation: 0 },
            ..RenderModelPreviewMaterial::default()
        });
        let made = self.make_mesh(scene, path, sky, key.2, overlay.as_ref());
        self.meshes.insert(key, made);
        made
    }

    /// The reader every model and shader is read through.
    pub fn reader(&self) -> &TagReader {
        &self.reader
    }

    /// `path`'s model's nodes as the object preview loads them (the order
    /// its vertices' node indices name).
    pub fn nodes(&mut self, path: &str) -> Option<Vec<crate::app::model_preview::data::RenderModelPreviewNode>> {
        Some(self.model(path)?.preview.nodes.clone())
    }

    /// The markers of `path`'s model under its first permutations
    /// (`object_get_marker_by_name`), its origin where a name finds none.
    pub fn markers(&mut self, path: &str) -> Option<CeObjectMarkers> {
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let picks = crate::app::model_preview::selection::base_selection(preview);
        Some(CeObjectMarkers::of_markers(&preview.markers, &preview.regions, &picks, CeMarker::ORIGIN))
    }

    /// `path`'s shadow mirror (once per model and variant): its drawn
    /// batches' `shader_model` parts, each through its shader's map pass
    /// (`rasterizer_environment_shadow_model_draw` MCC `0x85D370`: base map
    /// alpha-tested at 127 unless `not alpha-tested`, culled unless
    /// `two-sided`, the maps' `map u-scale`/`v-scale`, 0 → 1).
    pub fn shadow_mesh(&mut self, scene: &mut Scene, path: &str, variant: Option<i32>) -> Option<MeshId> {
        let key = (path.to_owned(), variant.filter(|v| *v > 0));
        if let Some(known) = self.shadow_meshes.get(&key) {
            return *known;
        }
        let made = self.make_shadow_mesh(scene, path, key.1);
        self.shadow_meshes.insert(key, made);
        made
    }

    fn make_shadow_mesh(&mut self, scene: &mut Scene, path: &str, variant: Option<i32>) -> Option<MeshId> {
        use crate::app::model_preview::common::fields::has_flag_in_any;
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let source = Arc::clone(self.shadow_source.get_or_insert_with(|| Arc::from(shadow_map_source())));
        let mut by_material: HashMap<usize, Option<MaterialId>> = HashMap::new();
        let mut parts = Vec::new();
        for batch in preview.batches.iter().filter(|batch| batch.layer == ModelPreviewLayer::Render) {
            let drawn = match preview.regions.iter().find(|r| r.name.eq_ignore_ascii_case(&batch.region_name)) {
                Some(r) => ce_region_permutation(&r.permutations, variant).is_some_and(|chosen| chosen.eq_ignore_ascii_case(&batch.permutation_name)),
                None => true,
            };
            if !drawn {
                continue;
            }
            let index = usize::from(batch.material_index);
            let material = *by_material.entry(index).or_insert_with(|| {
                let shader = preview.materials.get(index)?;
                if shader.shader_group != u32::from_be_bytes(*b"soso") || shader.shader_path.is_empty() {
                    return None;
                }
                let tag = self.reader.load(&shader.shader_path, "shader_model", *b"soso").ok()?;
                let root = tag.root();
                let scale = |name: &str| root.read_real(name).filter(|v| *v != 0.0).unwrap_or(1.0);
                let base = root
                    .read_tag_ref_path("base map")
                    .filter(|p| !p.is_empty())
                    .and_then(|p| crate::app::model_preview::materials::decode_image(&self.reader, &p, crate::core::shader_translate::SamplerKind::Texture2D, 0))
                    .map(Arc::new);
                let made = Arc::new(CeShadowMapMaterial::new(
                    &source,
                    base,
                    [scale("map u-scale"), scale("map v-scale")],
                    !has_flag_in_any(root, "flags", "not alpha-tested"),
                    has_flag_in_any(root, "flags", "two-sided"),
                ));
                let id = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry { passes: made });
                Some(id)
            });
            if let Some(material) = material {
                parts.push(MeshPart { index_start: batch.index_start, index_count: batch.index_count, material, kind: PartKind::Opaque, sort: None });
            }
        }
        if parts.is_empty() {
            return None;
        }
        let id = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: skinned_layout(),
                vertices: Arc::clone(&loaded.vertices),
                indices: Arc::clone(&loaded.indices),
                parts,
                streams: Vec::new(),
                bounds: Aabb { min: preview.bounds_min, max: preview.bounds_max },
            },
        });
        Some(id)
    }

    fn make_mesh(&mut self, scene: &mut Scene, path: &str, sky: bool, variant: Option<i32>, modifier: Option<&RenderModelPreviewMaterial>) -> Option<MeshId> {
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let drawn = |region: &str, permutation: &str| match preview.regions.iter().find(|r| r.name.eq_ignore_ascii_case(region)) {
            Some(r) => ce_region_permutation(&r.permutations, variant).is_some_and(|chosen| chosen.eq_ignore_ascii_case(permutation)),
            None => true,
        };
        let batches: Vec<(usize, &crate::app::model_preview::data::RenderModelPreviewBatch)> = preview
            .batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| batch.layer == ModelPreviewLayer::Render && drawn(&batch.region_name, &batch.permutation_name))
            .collect();
        let mut wanted: Vec<usize> = batches.iter().map(|(_, batch)| usize::from(batch.material_index)).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let built = self.build_materials(scene, preview, &wanted, sky, modifier);
        let points = sort_points(preview);
        let mut parts = Vec::new();
        for (batch_index, batch) in batches {
            let Some(materials) = built.get(&usize::from(batch.material_index)) else { continue };
            let point = match batch.sort_position {
                Some(sort) => sort.point,
                None => points.get(batch_index).map_or([0.0; 3], |(point, _)| *point),
            };
            for &(material, kind) in materials {
                parts.push(MeshPart {
                    index_start: batch.index_start,
                    index_count: batch.index_count,
                    material,
                    kind,
                    sort: (kind == PartKind::Transparent && !sky).then_some(SortPoint { position: point }),
                });
            }
        }
        if parts.is_empty() {
            return None;
        }
        let id = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: skinned_layout(),
                vertices: Arc::clone(&loaded.vertices),
                indices: Arc::clone(&loaded.indices),
                parts,
                streams: Vec::new(),
                bounds: Aabb { min: preview.bounds_min, max: preview.bounds_max },
            },
        });
        Some(id)
    }
}

/// The number a permutation name ends in (`-<n>`), if any.
fn permutation_number(name: &str) -> Option<i32> {
    let (_, digits) = name.rsplit_once('-')?;
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) { digits.parse().ok() } else { None }
}

/// The permutation a region draws for an object of `variant`
/// (`object_choose_random_region_permutations` MCC `0x8068A0`, 2-ce §1.4):
/// with a variant above 0, the permutations named `-<variant>`, else those
/// with no number; without one, every permutation. The game draws among
/// several on the global random seed; this takes the first.
pub fn ce_region_permutation<S: AsRef<str>>(permutations: &[S], variant: Option<i32>) -> Option<&str> {
    let names = || permutations.iter().map(<S as AsRef<str>>::as_ref);
    match variant.filter(|v| *v > 0) {
        Some(v) => names().find(|name| permutation_number(name) == Some(v)).or_else(|| names().find(|name| permutation_number(name).is_none())).or_else(|| names().next()),
        None => names().next(),
    }
}

/// An object's change colours: the placement's (`active change colors`
/// bits set, white where clear), else white.
fn change_colors(placement: &blam_sim::scenario::scenario::Placement) -> [[f32; 3]; 4] {
    placement.change_colors.map_or([[1.0; 3]; 4], |colors| colors.map(|c| [c.red, c.green, c.blue]))
}

/// What a level reads of an object definition, once.
#[derive(Default)]
struct DefinitionFacts {
    model: Option<String>,
    functions: Option<CeObjectFunctions>,
    input_names: [Option<String>; 4],
    modifier: Option<(u32, String)>,
    attachments: Vec<Halo1Attachment>,
}

/// The `A in`…`D in` names of an object definition, its parent structs'
/// replaced by the type's (as `read_ce_object_functions` reads its inputs).
pub(in crate::app::model_preview) fn input_names(tag: &blam_tags::TagFile) -> [Option<String>; 4] {
    let mut chain = vec![tag.root()];
    while chain.len() < 6 {
        let last = chain[chain.len() - 1];
        if last.field("functions").is_some() {
            break;
        }
        match last.fields_all().find_map(|field| field.as_struct()) {
            Some(inner) => chain.push(inner),
            None => break,
        }
    }
    let mut names: [Option<String>; 4] = Default::default();
    for level in chain.iter().rev() {
        for (slot, field) in ["A in", "B in", "C in", "D in"].iter().enumerate() {
            if let Some(option) = level.read_enum_name(field).filter(|option| option != "none") {
                names[slot] = Some(option);
            }
        }
    }
    names
}

fn definition_facts(tag: &blam_tags::TagFile) -> DefinitionFacts {
    DefinitionFacts {
        model: crate::app::editor::object_reference(tag, "model").filter(|path| !path.is_empty()),
        functions: read_ce_object_functions(tag),
        input_names: input_names(tag),
        modifier: read_ce_modifier_shader(tag),
        attachments: blam_sim::geometry::geometry_sampling::object_struct(tag.root(), 0).map(|o| halo1_attachments_read(&o)).unwrap_or_default(),
    }
}

/// An object's functions at rest (`CeObjectFunctionState`): the type's
/// resting inputs, a device's `power` and `position` as the scenario places
/// it (`device_add_scenario_information` MCC `0x51C6E0`), its clock 57 ticks
/// a datum on (`object_compute_function_values`; the level object's index
/// stands in for its datum).
fn function_state(facts: &DefinitionFacts, level: &Level, index: usize, integrated_lights_on: bool) -> Option<Arc<CeObjectFunctionState>> {
    let functions = facts.functions.clone()?;
    let object = &level.objects[index];
    let placement = level.scenario.placements.get(object.placement as usize)?;
    let mut inputs = functions.inputs_for(&HashMap::new(), (0, 0));
    let power = halo1_device_power(&level.scenario, placement);
    for (slot, name) in facts.input_names.iter().enumerate() {
        match name.as_deref() {
            Some("power") => inputs[slot] = power.unwrap_or(inputs[slot]),
            Some("position") => inputs[slot] = object.device_position.unwrap_or(inputs[slot]),
            Some("integrated light power" | "integrated light toggle") if integrated_lights_on => inputs[slot] = 1.0,
            _ => {}
        }
    }
    let clock_offset = 57.0 * index as f32 / crate::app::model_preview::common::time::TICKS_PER_SECOND;
    Some(Arc::new(CeObjectFunctionState { functions, inputs, clock_offset }))
}

/// `level`'s objects and skies into `scene` (module doc): objects as
/// [`DrawableTags::OBJECT`] instances of the cluster their origin lies in,
/// picked as `PickId::object(index)`, their values in the returned table
/// (which every built material reads: lighting, change colours, functions,
/// the two dynamic lights that reach them); their dynamic lights and shadow
/// casters gathered; each sky with a model as [`DrawableTags::SKY`]
/// instances in no cluster, drawn by the view's sky stage.
pub(in crate::app::model_preview) fn ce_place_level_objects(
    level: &Level,
    assembly: &Halo1LevelAssembly,
    builder: &mut CeObjectBuilder<'_>,
    provider: &mut SourceProvider,
    scene: &mut Scene,
) -> CeLevelObjects {
    let mut out = CeLevelObjects::default();
    let first = scene.instances.len() as u32;
    let mut values = Vec::with_capacity(level.objects.len());
    let mut facts_of: HashMap<String, Option<Rc<DefinitionFacts>>> = HashMap::new();
    let mut looks = CeLightLooks::default();
    let mut lights: Vec<CeDynamicLight> = Vec::new();
    let mut spheres: Vec<([f32; 3], f32)> = Vec::with_capacity(level.objects.len());
    for (index, object) in level.objects.iter().enumerate() {
        let placement = level.scenario.placements.get(object.placement as usize);
        let lighting = assembly.object_lights.get(index).map(|light| CeLighting::of(&light.lighting));
        let change = placement.map_or([[1.0; 3]; 4], change_colors);
        // The object's sphere as CE-E read it (the definition's bounding
        // offset and radius: the placement carries none in Halo CE).
        let sphere = assembly.object_lights.get(index).map_or(([0.0; 3], 0.0), |light| light.sphere);
        spheres.push(sphere);
        let facts = placement.and_then(|p| p.definition.as_ref()).and_then(|definition| {
            facts_of
                .entry(format!("{}.{}", definition.path.to_ascii_lowercase(), definition.group))
                .or_insert_with(|| match provider.read_tag(&definition.group, &definition.path) {
                    Ok(tag) => Some(Rc::new(definition_facts(&tag))),
                    Err(error) => {
                        out.notes.push(format!("{}: {error:?}", definition.path));
                        None
                    }
                })
                .clone()
        });
        let functions = facts.as_ref().and_then(|facts| function_state(facts, level, index, builder.integrated_lights_on));
        values.push(CeObjectValues { lighting, change_colors: change, object_functions: functions.clone(), ..CeObjectValues::default() });
        let (Some(placement), Some(facts)) = (placement, facts) else { continue };
        let Some(model) = facts.model.clone() else { continue };
        let variant = placement.variant.as_deref().and_then(|v| v.trim().parse::<i32>().ok());
        let Some(mesh) = builder.mesh_of_variant(scene, &model, false, variant, facts.modifier.as_ref()) else { continue };
        if facts.modifier.is_some() {
            out.modified += 1;
        }
        let transform = placement_transform(placement);
        let origin = [transform[9], transform[10], transform[11]];
        let cluster = halo1_camera_cluster(level, origin).map(|c| (c.bsp, c.cluster));
        let bounds = scene.meshes[mesh.0 as usize].desc.bounds;
        scene.bounds = scene.bounds.union(bounds.transformed(&transform));
        scene.instances.push(Instance {
            mesh,
            transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(index as u32),
        });
        out.placed += 1;
        // Its dynamic lights, at its markers, and its lights' lens flares.
        if facts.attachments.iter().any(|a| a.tag.group == "light")
            && let Some(markers) = builder.markers(&model)
        {
            lights.extend(ce_object_lights(index, &facts.attachments, assembly, &markers, &transform, change, functions.as_ref(), &builder.reader, &mut looks));
            out.light_flares.extend(ce_object_light_flares(index, &facts.attachments, assembly, &markers, &transform, change, functions.as_ref(), &builder.reader, &mut looks));
        }
        // A shadow caster's mirror for its map.
        if let Some(light) = assembly.object_lights.get(index).filter(|l| l.casts_shadow)
            && sphere.1 > 0.0
            && let Some(mirror_mesh) = builder.shadow_mesh(scene, &model, variant)
        {
            out.casters.push(CasterInput {
                object: index,
                matrix: Halo1ShadowMatrix::new(sphere.0, sphere.1, light.lighting.shadow_vector),
                shadow_color: light.lighting.shadow_color,
                mirror_mesh,
                placement: transform,
            });
        }
    }
    out.instances = first..scene.instances.len() as u32;
    // The two dynamic lights reaching each object, at rest (time 0): the
    // objects stand still, so the game's choice holds.
    for (index, value) in values.iter_mut().enumerate() {
        let (center, reach) = spheres[index];
        value.points = ce_object_point_lights(&lights, index, center, reach, 0.0);
    }
    out.lights = lights.into_iter().map(Arc::new).collect();
    out.spheres = spheres;
    let values = Arc::new(values.into_iter().map(Arc::new).collect::<Vec<_>>());
    for material in &builder.materials {
        material.set_objects(Arc::clone(&values));
    }
    out.values = values;

    // Skies, after the objects' materials took the table (a sky's values
    // are its own).
    for (sky_index, sky) in assembly.skies.iter().enumerate() {
        let Some(sky) = sky.as_ref() else { continue };
        let Some(model) = sky.model.as_ref() else { continue };
        let first_material = builder.materials.len();
        let Some(mesh) = builder.mesh(scene, &model.path, true) else { continue };
        // Its animations (`render_sky`): the overlays the game applies, on
        // this sky's own materials (a model another sky built first keeps
        // that sky's).
        let animation = match (&sky.animation_graph, sky.animations.is_empty()) {
            (Some(graph), false) => match builder.nodes(&model.path).map(|nodes| CeSkyAnimation::read(&builder.reader, &model.path, &graph.path, &sky.animations, &nodes)) {
                Some(Ok(SkyAnimationRead::Animated(animation))) => Some(Arc::from(animation)),
                Some(Ok(SkyAnimationRead::Still(why))) => {
                    out.notes.push(format!("{}: its animations apply nothing ({why})", sky.tag.path));
                    None
                }
                Some(Err(why)) => {
                    out.notes.push(format!("{}: animation graph {}: {why}", sky.tag.path, graph.path));
                    None
                }
                None => None,
            },
            _ => None,
        };
        for material in &builder.materials[first_material..] {
            material.set_object(CeObjectValues { sky: true, sky_animation: animation.clone(), ..CeObjectValues::default() });
        }
        if let Some(animation) = animation {
            if builder.materials.len() == first_material {
                out.notes.push(format!("{}: its model's materials were built for another sky first: drawn with that sky's pose", sky.tag.path));
            }
            out.sky_animations.push((sky_index as u16, animation));
        }
        let instance = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::SKY,
            pick: PickId::new(SKY_PICK_KIND, sky_index as u32),
        });
        out.skies.push((sky_index as u16, vec![instance]));
    }
    out.models = builder.meshes.values().filter(|mesh| mesh.is_some()).count();
    out.materials.clone_from(&builder.materials);
    out.notes.append(&mut builder.notes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo_ce::materials::sky_transform;
    use crate::app::model_preview::next::scene::bounds::transform_point;

    /// A placement's `desired permutation` picks each region's `-<n>`
    /// permutation, else one with no number.
    #[test]
    fn a_variant_picks_the_permutation_named_by_its_number() {
        let names = ["base", "base-1", "base-7", "damaged-12"];
        assert_eq!(ce_region_permutation(&names, Some(7)), Some("base-7"));
        assert_eq!(ce_region_permutation(&names, Some(12)), Some("damaged-12"));
        assert_eq!(ce_region_permutation(&names, Some(3)), Some("base"), "no -3: one with no number");
        assert_eq!(ce_region_permutation(&names, Some(0)), Some("base"), "no variant: the first");
        assert_eq!(ce_region_permutation(&names, None), Some("base"));
        // The control: a number in the middle of a name is no number.
        assert_eq!(permutation_number("arm-2b"), None);
        assert_eq!(permutation_number("head-07"), Some(7));
        assert_eq!(ce_region_permutation(&["x-1", "x-2"], Some(5)), Some("x-1"), "nothing fits: the first");
        let empty: [&str; 0] = [];
        assert_eq!(ce_region_permutation(&empty, Some(1)), None);
    }

    /// The sky's placement: a point 1024 units out lands one unit from the
    /// eye, and the eye stays where it is (`p' = eye + (p − eye) / 1024`).
    #[test]
    fn the_sky_sits_at_the_camera_scaled_down() {
        let eye = [100.0, -50.0, 20.0];
        let t = sky_transform(eye);
        let far = transform_point(&t, [eye[0] + 1024.0, eye[1], eye[2]]);
        assert!((far[0] - (eye[0] + 1.0)).abs() < 1e-3 && (far[1] - eye[1]).abs() < 1e-3, "{far:?}");
        let at = transform_point(&t, eye);
        assert!((0..3).all(|k| (at[k] - eye[k]).abs() < 1e-3));
        // Must disagree: the instance's identity would leave it 1024 out.
        assert!((transform_point(&IDENTITY_TRANSFORM, [eye[0] + 1024.0, eye[1], eye[2]])[0] - far[0]).abs() > 1000.0);
    }

    /// The engine's lighting lands in rows 4–7 and the direct light; a
    /// light past the count is black.
    #[test]
    fn render_lighting_fills_the_model_rows() {
        use blam_sim::render::render_objects_static_lighting_halo1::{DEFAULT_OBJECT_LIGHTING, RenderLighting};
        let light = CeLighting::of(&DEFAULT_OBJECT_LIGHTING);
        let mut rows = [[9.0; 4]; 9];
        light.apply(&mut rows);
        assert_eq!(rows[4], [0.2, 0.2, 0.2, 0.0]);
        assert_eq!(rows[5], [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(rows[6], [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(rows[7], [0.4, 0.4, 0.5, 0.0]);
        assert_eq!(rows[3], [9.0; 4], "other rows are the pass's");
        assert_eq!(light.first_direction, [-0.577, -0.577, -0.577]);
        let one = CeLighting::of(&RenderLighting { distant_light_count: 1, ..DEFAULT_OBJECT_LIGHTING });
        assert_eq!(one.second_color, [0.0; 3]);
        assert_eq!(one.first_color, [1.0; 3]);
    }
}
