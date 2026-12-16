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
//! P3-F1: each object is built by [`ce_build_level_object`], alone or in
//! the level's loop (the same call), from a placement and its creation
//! passed in, so an edit rebuilds one object from the document's
//! placement; [`CeObjectLighting`] resamples one object's lighting with
//! the engine's per-object rule, and [`ce_apply_object_build`] patches the
//! level's object tables.
//!
//! Not here (noted): the bind pose for objects (no animation), a pass's
//! `numeric` show test at the object's outputs (taken at
//! rest, outputs 0, when the shared mesh is built).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::objects::object_placement::CreatedObject;
use blam_sim::scenario::scenario::Placement;
use blam_sim::objects::object_attachments_halo1::{Halo1Attachment, Halo1ShadowMatrix, halo1_attachments_read, halo1_device_power};
use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1LevelAssembly, halo1_camera_cluster};
use blam_sim::render::render_objects_static_lighting_halo1::{
    Halo1DefinitionFlags, Halo1LightingBsp, Halo1ObjectLight, halo1_definition_flags_load, halo1_definition_flags_read, halo1_object_light_at,
};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::BackendTags;

use super::dynamic_lights::{CeDynamicLight, CeLightLooks, ce_object_lights, ce_object_point_lights};
use super::flares::{CeLightFlare, ce_object_light_flares};
use super::materials::CeObjectFunctionState;
use super::sky_animation::{CeSkyAnimation, SkyAnimationRead, animation_weights, scenery_draw, scenery_permutation};
use crate::app::model_preview::next::level::picking::skinned_vertex_position;
use blam_tags::math::RealPoint3d;
use super::shadows::{CasterInput, CeShadowMapMaterial, object_may_cast_shadow, shadow_map_source};
use blam_sim::objects::object_functions::object_functions_halo1::CeObjectFunctions;
use blam_sim::objects::object_functions::object_functions_halo1::read_ce_modifier_shader;
use blam_sim::objects::object_functions::object_functions_halo1::read_ce_object_functions;
use blam_sim::objects::object_markers_halo1::CeMarker;
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
use blam_sim::models::models::RenderModelMaterial;

use super::level_view::CeLevelView;
use super::materials::{CeLighting, CeObjectValues, CePassMaterial, DECAL, OPAQUE, TRANSPARENT, complex_fog};
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use super::object_frame::object_vertices;
use super::plain_fallback::{CePlainFallback, DRAWN_PLAINLY, fallback_map};
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::materials::TextureSlot;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::models::RenderModelLayer;
use blam_sim::render::render_transparents_dx9::sort_points;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_render::render_methods::render_method_submit_dx9::Dx9Fragment;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::ResolveCaches;
use blam_render::render_methods::render_method_submit::skinned_layout;
use blam_sim::objects::object_placement::placement_transform;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use crate::core::source::TagSource;

/// The pick kind of a sky's instances (objects are `PickId::object`).
pub const SKY_PICK_KIND: u8 = 7;

/// What a model's materials became: its preview material index → the
/// scene materials of its passes, in pass order, each with its part kind.
type BuiltMaterials = HashMap<usize, Vec<(MaterialId, PartKind)>>;

/// A gbxmodel as the object preview loads it, and its records.
struct LoadedModel {
    preview: Arc<LoadedRenderModel>,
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
    /// The mirrors' map passes by material, for an animated caster's posed
    /// copies ([`Self::posed_shadow_mesh`]).
    shadow_materials: HashMap<MaterialId, Arc<CeShadowMapMaterial>>,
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
    /// [`Self::in_kit`] for a kit laid out by default.
    #[cfg(test)]
    pub fn new(source: &'a TagSource) -> Self {
        Self::in_kit(source, None)
    }

    /// A builder reading `source`, for a kit whose root folder is `kit_root`
    /// (`None`: the tags folder's parent), where Game Shaders find Halo CE's
    /// shader source.
    pub fn in_kit(source: &'a TagSource, kit_root: Option<std::path::PathBuf>) -> Self {
        Self {
            source,
            names: None,
            reader: TagReader::with_game_shaders(source, true).with_kit_root(kit_root),
            caches: crate::app::model_preview::materials::resolve_caches(source),
            models: HashMap::new(),
            meshes: HashMap::new(),
            shadow_meshes: HashMap::new(),
            shadow_materials: HashMap::new(),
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
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, kit_root: self.reader.kit_root(), ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        let vertices = object_vertices(&data.model.vertices)?;
        Ok(LoadedModel { vertices: Arc::from(vertices), indices: Arc::from(data.model.indices.as_slice()), preview: data.object.model })
    }

    /// The scene materials of `preview`'s materials the drawn batches name:
    /// each pass of the opaque layer (`Dx9Layer::Lightmap`: the object path
    /// with the engine's lighting; blended passes as decals) and of the
    /// transparent layer. A sky's every pass draws in the sky stage, its
    /// depth test off.
    fn build_materials(&mut self, scene: &mut Scene, preview: &LoadedRenderModel, wanted: &[usize], sky: bool, modifier: Option<&RenderModelMaterial>) -> BuiltMaterials {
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
            // A material whose passes could not be made (one failed, or Game
            // Shaders could not translate its shader at all) is drawn
            // plainly rather than not at all (issue 18).
            let untranslated = textures.dx9_layers.iter().all(Vec::is_empty).then(|| textures.game_shaders_error.clone()).flatten();
            if let Some(why) = failed.or(untranslated) {
                self.notes.push(format!("{}: {why}{DRAWN_PLAINLY}", material.shader_path));
                // Its resolved base map, else the shader's first map (a sky's
                // generic shader has no base slot).
                let base = textures.slots[TextureSlot::Base as usize].as_ref().map(|image| Arc::new(Image::Flat(image.clone()))).or_else(|| {
                    let path = fallback_map(&self.reader, material.shader_group.to_be_bytes(), &material.shader_path)?;
                    crate::app::model_preview::materials::decode_game_image(&self.reader, &path, blam_tags::bitmap::SamplerKind::Texture2D, 0)
                });
                let entry = if sky { TRANSPARENT } else { OPAQUE };
                let mut fallback = CePlainFallback::new(entry, layout, base.as_ref());
                if sky {
                    // As the sky's own passes: no depth test, no write.
                    fallback = fallback.with_state(|state| {
                        state.depth_compare = CompareKey::new(wgpu::CompareFunction::Always);
                        state.depth_write = false;
                    });
                }
                let id = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry { passes: Arc::new(fallback) });
                built.insert(index, vec![(id, PartKind::Opaque)]);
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
        let overlay = modifier.map(|(group, shader)| RenderModelMaterial {
            shader_path: shader.clone(),
            shader_group: *group,
            ce: blam_sim::render::render_method_resolve_halo1::CeMaterialLook { overlay: true, permutation: 0 },
            ..RenderModelMaterial::default()
        });
        let made = self.make_mesh(scene, path, sky, key.2, overlay.as_ref());
        self.meshes.insert(key, made);
        made
    }

    /// The reader every model and shader is read through.
    #[cfg(test)]
    pub fn reader(&self) -> &TagReader {
        &self.reader
    }

    /// `path`'s model's nodes as the object preview loads them (the order
    /// its vertices' node indices name).
    pub fn nodes(&mut self, path: &str) -> Option<Vec<blam_sim::models::render_model_markers::RenderModelPreviewNode>> {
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
    /// `two-sided`, the maps' `map u-scale`/`v-scale` as the shader's
    /// postprocess leaves them, `ce::shaders::map_scale`).
    pub fn shadow_mesh(&mut self, scene: &mut Scene, path: &str, variant: Option<i32>) -> Option<MeshId> {
        let key = (path.to_owned(), variant.filter(|v| *v > 0));
        if let Some(known) = self.shadow_meshes.get(&key) {
            return *known;
        }
        let made = self.make_shadow_mesh(scene, path, key.1);
        self.shadow_meshes.insert(key, made);
        made
    }

    /// [`Self::shadow_mesh`] for one animated caster: the same vertices and
    /// parts (no new GPU buffers: the mesh cache keys on the data), each part
    /// on its own copy of the map pass skinned by `animation`.
    pub fn posed_shadow_mesh(&mut self, scene: &mut Scene, path: &str, variant: Option<i32>, animation: &Arc<CeSkyAnimation>) -> Option<MeshId> {
        let still = self.shadow_mesh(scene, path, variant)?;
        let mut desc = scene.meshes[still.0 as usize].desc.clone();
        for part in &mut desc.parts {
            let plain = self.shadow_materials.get(&part.material)?;
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(plain.posed(Arc::clone(animation))) });
            part.material = id;
        }
        let id = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry { desc });
        Some(id)
    }

    fn make_shadow_mesh(&mut self, scene: &mut Scene, path: &str, variant: Option<i32>) -> Option<MeshId> {
        use blam_sim::tag_files::tag_fields::has_flag_in_any;
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let source = Arc::clone(self.shadow_source.get_or_insert_with(|| Arc::from(shadow_map_source())));
        let mut by_material: HashMap<usize, Option<MaterialId>> = HashMap::new();
        let mut parts = Vec::new();
        for batch in preview.batches.iter().filter(|batch| batch.layer == RenderModelLayer::Render) {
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
                let raw = |name: &str| root.read_real(name).unwrap_or(0.0);
                let base = root
                    .read_tag_ref_path("base map")
                    .filter(|p| !p.is_empty())
                    .and_then(|p| crate::app::model_preview::materials::decode_image(&self.reader, &p, blam_tags::bitmap::SamplerKind::Texture2D, 0))
                    .map(Arc::new);
                let made = Arc::new(CeShadowMapMaterial::new(
                    &source,
                    base,
                    crate::app::model_preview::ce::shaders::map_scale(raw("map u-scale"), raw("map v-scale")),
                    !has_flag_in_any(root, "flags", "not alpha-tested"),
                    has_flag_in_any(root, "flags", "two-sided"),
                ));
                let id = MaterialId(scene.materials.len() as u32);
                scene.materials.push(MaterialEntry { passes: made.clone() });
                self.shadow_materials.insert(id, made);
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

    fn make_mesh(&mut self, scene: &mut Scene, path: &str, sky: bool, variant: Option<i32>, modifier: Option<&RenderModelMaterial>) -> Option<MeshId> {
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let drawn = |region: &str, permutation: &str| match preview.regions.iter().find(|r| r.name.eq_ignore_ascii_case(region)) {
            Some(r) => ce_region_permutation(&r.permutations, variant).is_some_and(|chosen| chosen.eq_ignore_ascii_case(permutation)),
            None => true,
        };
        let batches: Vec<(usize, &blam_sim::models::models::RenderModelBatch)> = preview
            .batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| batch.layer == RenderModelLayer::Render && drawn(&batch.region_name, &batch.permutation_name))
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
                    sort: (kind == PartKind::Transparent && !sky).then_some(SortPoint { position: point, farther: 0.0, plane: None }),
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
    /// Its `animation graph` (model_animations path).
    animation_graph: Option<String>,
    /// Its `bounding offset` (a point in node 0).
    bounding_offset: [f32; 3],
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
        animation_graph: crate::app::editor::object_reference(tag, "animation graph").filter(|path| !path.is_empty()),
        bounding_offset: blam_sim::geometry::geometry_sampling::object_struct(tag.root(), 0)
            .map(|o| o.read_point3d("bounding offset"))
            .map_or([0.0; 3], |p| [p.x, p.y, p.z]),
    }
}

/// An object's functions at rest (`CeObjectFunctionState`): the type's
/// resting inputs, a device's `power` and `position` as the scenario places
/// it (`device_add_scenario_information` MCC `0x51C6E0`), its clock 57 ticks
/// a datum on (`object_compute_function_values`; the level object's index
/// stands in for its datum).
fn function_state(facts: &DefinitionFacts, level: &Level, placement: &Placement, object: &CreatedObject, index: usize, integrated_lights_on: bool) -> Option<Arc<CeObjectFunctionState>> {
    let functions = facts.functions.clone()?;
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
    let clock_offset = 57.0 * index as f32 / blam_sim::game::game_time::TICKS_PER_SECOND;
    Some(Arc::new(CeObjectFunctionState { functions, inputs, clock_offset }))
}

/// Definition facts and light looks read once each: shared by every
/// object of one build (a patch's fresh caches read the same tags again,
/// with the same result).
#[derive(Default)]
pub(in crate::app::model_preview) struct CeObjectCaches {
    facts_of: HashMap<String, Option<Rc<DefinitionFacts>>>,
    looks: CeLightLooks,
    /// Per (model, animation graph): the scenery loop, decoded once
    /// ([`CeSkyAnimation::read_scenery`] at offset 0), `None` when it applies
    /// nothing.
    scenery_animations: HashMap<(String, String, usize), Option<Arc<CeSkyAnimation>>>,
    /// Per graph: each animation's (`weight`, `next animation`).
    animation_weights: HashMap<String, Vec<(f32, i16)>>,
    /// Per (mesh, graph, animation): the mesh with its bounds over every
    /// frame of the loop ([`posed_mesh`]).
    posed_meshes: HashMap<(MeshId, String, usize), MeshId>,
}

/// Object `index`'s looping animation, a scenery of `model` whose definition
/// names `graph`: the permutation of animation 0 it runs
/// ([`scenery_permutation`] at the stand-in draw [`scenery_draw`]), decoded
/// once per (model, graph, animation), at the object's clock offset.
fn scenery_animation(builder: &mut CeObjectBuilder<'_>, caches: &mut CeObjectCaches, model: &str, graph: &str, index: usize, notes: &mut Vec<String>) -> Option<Arc<CeSkyAnimation>> {
    let key = graph.to_ascii_lowercase();
    if !caches.animation_weights.contains_key(&key) {
        let weights = builder.reader.load(graph, "model_animations", *b"antr").map(|antr| animation_weights(&antr)).unwrap_or_default();
        caches.animation_weights.insert(key.clone(), weights);
    }
    let Some(chosen) = scenery_permutation(&caches.animation_weights[&key], scenery_draw(index as u64)) else {
        notes.push(format!("{model}: animation graph {graph}: no permutation of animation 0 chosen"));
        return None;
    };
    let shared = caches
        .scenery_animations
        .entry((model.to_ascii_lowercase(), key, chosen))
        .or_insert_with(|| {
            let nodes = builder.nodes(model)?;
            match CeSkyAnimation::read_scenery(&builder.reader, model, graph, &nodes, 0, chosen) {
                Ok(SkyAnimationRead::Animated(animation)) => Some(Arc::from(animation)),
                Ok(SkyAnimationRead::Still(why)) => {
                    notes.push(format!("{model}: its animation graph {graph} loops nothing ({why})"));
                    None
                }
                Err(why) => {
                    notes.push(format!("{model}: animation graph {graph}: {why}"));
                    None
                }
            }
        })
        .clone()?;
    shared.with_offset(index as u64).map(Arc::new)
}

/// `mesh` for an object posed by `animation`: a copy (the same vertex and
/// index data, so no new GPU buffers) whose bounds hold every frame of the
/// loop, so the partition and the cull, which read the mesh's sphere, keep
/// the object wherever the loop takes it. Made once per (mesh, graph,
/// animation).
fn posed_mesh(scene: &mut Scene, caches: &mut CeObjectCaches, mesh: MeshId, graph: &str, animation: &CeSkyAnimation) -> MeshId {
    let key = (mesh, graph.to_ascii_lowercase(), animation.animation_index());
    if let Some(&known) = caches.posed_meshes.get(&key) {
        return known;
    }
    let mut desc = scene.meshes[mesh.0 as usize].desc.clone();
    let used: std::collections::BTreeSet<usize> = desc
        .parts
        .iter()
        .flat_map(|part| {
            let start = part.index_start as usize;
            desc.indices.get(start..(start + part.index_count as usize).min(desc.indices.len())).unwrap_or(&[]).iter().map(|&i| i as usize)
        })
        .collect();
    let frames = animation.every_frame_bones();
    let mut bounds = desc.bounds;
    for bones in &frames {
        bounds = bounds.union(Aabb::from_points(used.iter().map(|&i| skinned_vertex_position(&desc, i, bones))));
    }
    desc.bounds = bounds;
    let id = MeshId(scene.meshes.len() as u32);
    scene.meshes.push(MeshEntry { desc });
    caches.posed_meshes.insert(key, id);
    id
}

/// What the level build makes for one level object
/// ([`ce_build_level_object`]): its instance (not yet in the scene), its
/// values, sphere, dynamic lights, light flares and shadow caster.
pub(in crate::app::model_preview) struct CeObjectBuild {
    /// Its `Level::objects` index (`PickId::object(index)`).
    pub index: usize,
    /// Its instance; `None` when nothing draws (no definition, no model,
    /// or no part built). Its value counts either way.
    pub instance: Option<Instance>,
    /// What its draws read. `points` (the two dynamic lights reaching it)
    /// are left empty: they depend on every object's lights
    /// ([`ce_object_point_lights`] over the level's).
    pub value: CeObjectValues,
    /// Its bounding sphere as CE-E read it (`halo1_object_sphere`).
    pub sphere: ([f32; 3], f32),
    /// Its dynamic lights, at its markers.
    pub lights: Vec<CeDynamicLight>,
    /// Its lights' lens flares, one per marker instance.
    pub light_flares: Vec<CeLightFlare>,
    /// Its shadow caster (its mirror mesh already in the scene).
    pub caster: Option<CasterInput>,
    /// Drawn under a `modifier shader`.
    pub modified: bool,
}

/// One level object, `level.objects[index]`, built alone exactly as
/// [`ce_place_level_objects`] builds it in the level (that loop calls
/// this): its model's mesh and materials appended to `scene` through
/// `builder` (one mesh per model, variant and modifier shader, shared
/// with every object of it this builder built), its instance returned,
/// not pushed: a [`DrawableTags::OBJECT`] instance of the cluster its
/// origin lies in, picked as `PickId::object(index)`. `placement` and
/// `object` are what it is built from: the level's own
/// (`level.scenario.placements[object.placement]`, `level.objects[index]`)
/// in a level build, the document's placement and its creation after an
/// edit (nothing else of them is read from `level`). `light` is its
/// object-lighting record: the assembly's (`object_lights[index]`) in a
/// level build, a fresh [`CeObjectLighting::sample`] after an edit.
/// `scene.bounds` is left to the caller.
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn ce_build_level_object(
    level: &Level,
    assembly: &Halo1LevelAssembly,
    index: usize,
    placement: Option<&Placement>,
    object: &CreatedObject,
    light: Option<&Halo1ObjectLight>,
    builder: &mut CeObjectBuilder<'_>,
    provider: &mut blam_sim::tag_files::BackendTags,
    caches: &mut CeObjectCaches,
    scene: &mut Scene,
    notes: &mut Vec<String>,
) -> CeObjectBuild {
    let lighting = light.map(|light| CeLighting::of(&light.lighting));
    let change = placement.map_or([[1.0; 3]; 4], change_colors);
    // The object's sphere as CE-E read it (the definition's bounding
    // offset and radius: the placement carries none in Halo CE).
    let sphere = light.map_or(([0.0; 3], 0.0), |light| light.sphere);
    let facts = placement.and_then(|p| p.definition.as_ref()).and_then(|definition| {
        caches
            .facts_of
            .entry(format!("{}.{}", definition.path.to_ascii_lowercase(), definition.group))
            .or_insert_with(|| match provider.read_tag(&definition.group, &definition.path) {
                Ok(tag) => Some(Rc::new(definition_facts(&tag))),
                Err(error) => {
                    notes.push(format!("{}: {error:?}", definition.path));
                    None
                }
            })
            .clone()
    });
    let functions = facts.as_ref().zip(placement).and_then(|(facts, placement)| function_state(facts, level, placement, object, index, builder.integrated_lights_on));
    let mut out = CeObjectBuild {
        index,
        instance: None,
        value: CeObjectValues { lighting, change_colors: change, object_functions: functions.clone(), ..CeObjectValues::default() },
        sphere,
        lights: Vec::new(),
        light_flares: Vec::new(),
        caster: None,
        modified: false,
    };
    let (Some(placement), Some(facts)) = (placement, facts) else { return out };
    let Some(model) = facts.model.clone() else { return out };
    let variant = placement.variant.as_deref().and_then(|v| v.trim().parse::<i32>().ok());
    let Some(mesh) = builder.mesh_of_variant(scene, &model, false, variant, facts.modifier.as_ref()) else { return out };
    out.modified = facts.modifier.is_some();
    // Scenery with an animation graph loops a permutation of its animation
    // 0 on the level clock (`scenery_new`, `sky_animation` module doc),
    // offset by the object's index as its functions' clock is.
    let mut mesh = mesh;
    let mut posed_light = None;
    if placement.kind == blam_sim::objects::object_placement::ObjectType::Scenery
        && let Some(graph) = facts.animation_graph.as_ref()
        && let Some(animation) = scenery_animation(builder, caches, &model, graph, index, notes)
    {
        mesh = posed_mesh(scene, caches, mesh, graph, &animation);
        // The bounding centre follows node 0 (`object_compute_node_matrices`);
        // the static lighting is sampled once, when the object first takes a
        // render-state slot (`object_render_state_refresh` MCC `0x82F860`):
        // here at the level's start.
        let shift = animation.root_shift(facts.bounding_offset, 0.0);
        if shift.iter().any(|v| v.abs() > 1e-4)
            && let Some(definition) = placement.definition.as_ref()
        {
            let mut warnings = Vec::new();
            let mut flags = halo1_definition_flags_read(provider, definition, &mut warnings);
            notes.extend(warnings);
            flags.bounds = flags.bounds.map(|(p, r)| (RealPoint3d { x: p.x + shift[0], y: p.y + shift[1], z: p.z + shift[2] }, r));
            let samplers: Vec<&Halo1LightingBsp> = assembly.bsps.iter().map(|b| &b.lighting).collect();
            let posed = halo1_object_light_at(level, &samplers, &HashMap::from([(definition.path.to_ascii_lowercase(), flags)]), placement, object);
            out.value.lighting = Some(CeLighting::of(&posed.lighting));
            out.sphere = posed.sphere;
            posed_light = Some(posed);
        }
        out.value.animation = Some(animation);
    }
    let light = posed_light.as_ref().or(light);
    let sphere = out.sphere;
    let transform = placement_transform(placement);
    let origin = [transform[9], transform[10], transform[11]];
    let cluster = halo1_camera_cluster(level, origin).map(|c| (c.bsp, c.cluster));
    out.instance = Some(Instance {
        mesh,
        transform,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster,
        tags: DrawableTags::OBJECT,
        pick: PickId::object(index as u32),
    });
    // Its dynamic lights, at its markers, and its lights' lens flares; none
    // for a placement the game creates only by script (`runs_at_rest`:
    // its attachments start when `object_create` makes it).
    if facts.attachments.iter().any(|a| a.tag.group == "light")
        && blam_sim::effects::effect_scenery::runs_at_rest(crate::core::game::GameId::HaloCe, placement)
        && let Some(markers) = builder.markers(&model)
    {
        out.lights = ce_object_lights(index, &facts.attachments, assembly, &markers, &transform, change, functions.as_ref(), &builder.reader, &mut caches.looks);
        out.light_flares = ce_object_light_flares(index, &facts.attachments, assembly, &markers, &transform, change, functions.as_ref(), &builder.reader, &mut caches.looks);
    }
    // A shadow caster's mirror for its map. A placed object has no parent,
    // and is hidden only when its definition has no model (`object_new`).
    if let Some(light) = light.filter(|l| object_may_cast_shadow(l.casts_shadow, facts.model.is_none(), false))
        && sphere.1 > 0.0
        && let Some(mirror_mesh) = match out.value.animation.as_ref() {
            Some(animation) => builder.posed_shadow_mesh(scene, &model, variant, animation),
            None => builder.shadow_mesh(scene, &model, variant),
        }
    {
        out.caster = Some(CasterInput {
            object: index,
            matrix: Halo1ShadowMatrix::new(sphere.0, sphere.1, light.lighting.shadow_vector),
            shadow_color: light.lighting.shadow_color,
            mirror_mesh,
            placement: transform,
        });
    }
    out
}

/// A Halo CE level's object-lighting context (`Send`): each placed
/// definition's flags, read once (a definition an edit brings in is read
/// on demand). [`Self::sample`] is the engine's own per-object rule, so it
/// equals the assembly's `object_lights[index]` for the level it built.
pub(in crate::app::model_preview) struct CeObjectLighting {
    flags: HashMap<String, Halo1DefinitionFlags>,
    pub warnings: Vec<String>,
}

impl CeObjectLighting {
    /// The flags of every created object's definition in `level`.
    pub fn new(level: &Level, provider: &BackendTags) -> Self {
        let mut warnings = Vec::new();
        let flags = halo1_definition_flags_load(provider, level, &mut warnings);
        Self { flags, warnings }
    }

    /// The lighting of the object `object` creates from `placement`
    /// (`halo1_object_light_at`, as `halo1_object_lighting` runs it over the
    /// assembly's BSP samplers): its record from the first loaded BSP it
    /// belongs to. For the level's own (`level.scenario.placements[o.placement]`,
    /// `level.objects[i]`) it is the assembly's `object_lights[i]`.
    pub fn sample(&mut self, level: &Level, assembly: &Halo1LevelAssembly, provider: &BackendTags, placement: &Placement, object: &CreatedObject) -> Halo1ObjectLight {
        if let Some(definition) = placement.definition.as_ref() {
            let key = definition.path.to_ascii_lowercase();
            if !self.flags.contains_key(&key) {
                let read = halo1_definition_flags_read(provider, definition, &mut self.warnings);
                self.flags.insert(key, read);
            }
        }
        let samplers: Vec<&Halo1LightingBsp> = assembly.bsps.iter().map(|b| &b.lighting).collect();
        halo1_object_light_at(level, &samplers, &self.flags, placement, object)
    }

    /// [`Self::sample`] for the level's own object `index`; `None` past the
    /// level's objects or for an object whose placement is missing.
    #[cfg(test)]
    pub fn sample_level_object(&mut self, level: &Level, assembly: &Halo1LevelAssembly, provider: &BackendTags, index: usize) -> Option<Halo1ObjectLight> {
        let object = level.objects.get(index)?;
        let placement = level.scenario.placements.get(object.placement as usize)?;
        Some(self.sample(level, assembly, provider, placement, object))
    }
}

/// What a patch of one object hands back beyond its own instance
/// ([`ce_apply_object_build`]). The level build moves its casters and
/// light flares out of [`CeLevelObjects`] into the shadow and flare layers
/// (`ce_compose`), so the rebuilt object's are returned here for the
/// caller to swap into those layers (by `object` / `light.object` ==
/// the index).
pub(in crate::app::model_preview) struct CeObjectChanges {
    /// Its dynamic lights changed (position, axes or definition, or their
    /// count): every object's `points` were re-worked, and the light and
    /// specular receivers need re-placing.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub lights: bool,
    /// Its shadow caster now (its mirror mesh in the scene); `None` when it
    /// casts none.
    #[allow(dead_code)]
    pub caster: Option<CasterInput>,
    /// Its lights' lens flares now.
    #[allow(dead_code)]
    pub light_flares: Vec<CeLightFlare>,
}

/// The level's object tables after one object was rebuilt alone
/// (`build`, from [`ce_build_level_object`]): its value and sphere
/// replaced, its dynamic lights swapped in [`CeLevelObjects::lights`];
/// its own `points` worked over the level's lights, and every other
/// object's re-worked when its lights changed; `new_materials` (the patch
/// builder's) added; the new value table handed to every object material.
/// The caller replaces the instance and re-places what the returned
/// changes name. The old materials see the new table only once it is
/// swappable (notes-p3-f1.md, lead line 3).
pub(in crate::app::model_preview) fn ce_apply_object_build(objects: &mut CeLevelObjects, build: CeObjectBuild, new_materials: &[Arc<CePassMaterial>]) -> CeObjectChanges {
    let index = build.index;
    let old: Vec<&Arc<CeDynamicLight>> = objects.lights.iter().filter(|l| l.object == index).collect();
    let same = old.len() == build.lights.len()
        && old.iter().zip(&build.lights).all(|(a, b)| a.position == b.position && a.forward == b.forward && a.up == b.up && a.definition == b.definition);
    if !same {
        objects.lights.retain(|l| l.object != index);
        objects.lights.extend(build.lights.into_iter().map(Arc::new));
    }
    if let Some(sphere) = objects.spheres.get_mut(index) {
        *sphere = build.sphere;
    }
    let lights: Vec<CeDynamicLight> = objects.lights.iter().map(|l| (**l).clone()).collect();
    let mut values: Vec<Arc<CeObjectValues>> = objects.values.iter().cloned().collect();
    for (other, slot) in values.iter_mut().enumerate() {
        if other != index && same {
            continue;
        }
        let (center, reach) = objects.spheres.get(other).copied().unwrap_or(([0.0; 3], 0.0));
        let points = ce_object_point_lights(&lights, other, center, reach, 0.0);
        if other == index {
            let mut value = build.value.clone();
            value.points = points;
            *slot = Arc::new(value);
        } else if points != slot.points {
            let mut value = (**slot).clone();
            value.points = points;
            *slot = Arc::new(value);
        }
    }
    objects.materials.extend(new_materials.iter().cloned());
    let values = Arc::new(values);
    for material in &objects.materials {
        material.set_objects(Arc::clone(&values));
    }
    objects.values = values;
    CeObjectChanges { lights: !same, caster: build.caster, light_flares: build.light_flares }
}

/// `level`'s objects and skies into `scene` (module doc): each object
/// through [`ce_build_level_object`] with its assembly lighting, its
/// instance pushed, its values in the returned table (which every built
/// material reads: lighting, change colours, functions, the two dynamic
/// lights that reach them); their dynamic lights and shadow casters
/// gathered; each sky with a model as [`DrawableTags::SKY`] instances in
/// no cluster, drawn by the view's sky stage.
pub(in crate::app::model_preview) fn ce_place_level_objects(
    level: &Level,
    assembly: &Halo1LevelAssembly,
    builder: &mut CeObjectBuilder<'_>,
    provider: &mut blam_sim::tag_files::BackendTags,
    scene: &mut Scene,
) -> CeLevelObjects {
    let mut out = CeLevelObjects::default();
    let first = scene.instances.len() as u32;
    let mut values = Vec::with_capacity(level.objects.len());
    let mut caches = CeObjectCaches::default();
    let mut lights: Vec<CeDynamicLight> = Vec::new();
    let mut spheres: Vec<([f32; 3], f32)> = Vec::with_capacity(level.objects.len());
    for (index, object) in level.objects.iter().enumerate() {
        let placement = level.scenario.placements.get(object.placement as usize);
        let built = ce_build_level_object(level, assembly, index, placement, object, assembly.object_lights.get(index), builder, provider, &mut caches, scene, &mut out.notes);
        spheres.push(built.sphere);
        values.push(built.value);
        let Some(instance) = built.instance else { continue };
        out.modified += usize::from(built.modified);
        let bounds = scene.meshes[instance.mesh.0 as usize].desc.bounds;
        scene.bounds = scene.bounds.union(bounds.transformed(&instance.transform));
        scene.instances.push(instance);
        out.placed += 1;
        lights.extend(built.lights);
        out.light_flares.extend(built.light_flares);
        out.casters.extend(built.caster);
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
            material.set_object(CeObjectValues { sky: true, animation: animation.clone(), ..CeObjectValues::default() });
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
    use blam_sim::math::bounds::transform_point;
    use blam_render::render::views::render_player_view::LevelSource;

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

    /// An instance as a comparable string, its mesh id and pick left out
    /// (a fresh builder appends its own mesh), with its mesh's content:
    /// layout, vertex and index bytes, bounds, each part's range, kind and
    /// sort (the material ids are the builder's own).
    fn instance_key(scene: &Scene, instance: &Instance) -> String {
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let parts: Vec<String> = desc.parts.iter().map(|p| format!("{:?}", MeshPart { material: MaterialId(0), ..p.clone() })).collect();
        let plain = Instance { mesh: MeshId(0), pick: PickId::object(0), ..instance.clone() };
        format!("{plain:?} | {:?} | {:?} | {:?} | {:?} | {parts:?}", desc.layout, desc.vertices, desc.indices, desc.bounds)
    }

    /// a10 from the CE kit, composed as the app composes it; `None` (and a
    /// skip line) without the kit.
    fn a10() -> Option<(Level, LevelSource, blam_render::render::render_structure::LevelScene)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let scenario = "levels\\a10\\a10";
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return None;
        }
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("a10 loads");
        let assembly = halo1_level_assembly(&level, &provider);
        let scene = crate::app::model_preview::next::level::ce_compose::build_halo1_level_scene(&level, &source, assembly);
        Some((level, source, scene))
    }

    /// a10's alert lights (`alert_light` machines, each attaching a dynamic
    /// `light` and a lens-flare light): `cryo_explosion_light_2` is flagged
    /// `not placed / automatically` (a script creates it when the cryo bay
    /// blows), so built at rest it has no lights or flares, though its model
    /// draws. Control: `cryo_explosion_light_1`, the same definition placed
    /// at load, has both.
    #[test]
    fn script_created_objects_have_no_lights_at_rest() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo1::halo1_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let scenario = "levels\\a10\\a10";
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::HaloCe);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return;
        }
        let source = LevelSource { tags_root: tags, game: blam_tags::game::GameId::HaloCe, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("a10 loads");
        let assembly = halo1_level_assembly(&level, &provider);
        let tag_source = source.tag_source();
        let mut builder = CeObjectBuilder::new(&tag_source);
        let mut caches = CeObjectCaches::default();
        let mut scene = Scene::default();
        let mut notes = Vec::new();
        let mut build = |name: &str| {
            let placement = level.scenario.object_names.iter().find(|n| n.name == name).and_then(|n| n.placement).expect("a10 names it");
            let index = level.objects.iter().position(|o| o.placement == placement).expect("Sapien creates every placement");
            let p = &level.scenario.placements[placement as usize];
            let built = ce_build_level_object(&level, &assembly, index, Some(p), &level.objects[index], assembly.object_lights.get(index), &mut builder, &mut provider, &mut caches, &mut scene, &mut notes);
            (p.flags.not_automatically, p.definition.as_ref().map(|d| d.path.clone()), built)
        };
        let (waits, waiting_definition, waiting) = build("cryo_explosion_light_2");
        let (placed_waits, placed_definition, placed) = build("cryo_explosion_light_1");
        assert!(waits && !placed_waits, "light_2 waits for its script, light_1 is placed at load");
        assert_eq!(waiting_definition, placed_definition, "the same alert light");
        assert!(waiting.instance.is_some(), "its model still draws (Sapien creates it)");
        assert!(waiting.lights.is_empty() && waiting.light_flares.is_empty(), "no light at rest: {} lights, {} flares", waiting.lights.len(), waiting.light_flares.len());
        assert!(!placed.lights.is_empty() && !placed.light_flares.is_empty(), "control: placed at load, it is lit ({} lights, {} flares)", placed.lights.len(), placed.light_flares.len());
    }

    /// P3-F1: every a10 object built alone (a fresh builder and caches, a
    /// scratch scene) gives the instance and values the level build gave
    /// it; the control, another placement's build, differs.
    #[test]
    fn one_object_built_alone_matches_the_level_build() {
        let Some((level, source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = &ce.view.assembly;
        let full = &built.scene;
        // The level build's object instances, by object index.
        let mut placed: HashMap<usize, &Instance> = HashMap::new();
        for instance in &full.instances[ce.objects.instances.start as usize..ce.objects.instances.end as usize] {
            if let blam_render::render::render_picking::Picked::Object(i) = instance.pick.decode() {
                placed.insert(i as usize, instance);
            }
        }
        let full_lights: Vec<CeDynamicLight> = ce.objects.lights.iter().map(|l| (**l).clone()).collect();
        let tag_source = source.tag_source();
        let mut provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut builder = CeObjectBuilder::new(&tag_source);
        builder.fog = Some(Arc::clone(&ce.view));
        let mut caches = CeObjectCaches::default();
        let mut scratch = Scene::default();
        let mut notes = Vec::new();
        let (mut drawn, mut lit) = (0usize, 0usize);
        let mut keys: Vec<(usize, String)> = Vec::new();
        for index in 0..level.objects.len() {
            let object = &level.objects[index];
            let placement = level.scenario.placements.get(object.placement as usize);
            let alone = ce_build_level_object(&level, assembly, index, placement, object, assembly.object_lights.get(index), &mut builder, &mut provider, &mut caches, &mut scratch, &mut notes);
            assert_eq!(alone.index, index);
            match (&alone.instance, placed.get(&index)) {
                (Some(a), Some(f)) => {
                    drawn += 1;
                    assert_eq!(a.pick, PickId::object(index as u32), "object {index}: its pick");
                    let key = instance_key(&scratch, a);
                    assert_eq!(key, instance_key(full, f), "object {index}: built alone differs from the level build");
                    keys.push((index, key));
                }
                (None, None) => {}
                (a, f) => panic!("object {index}: alone drew {}, the level build drew {}", a.is_some(), f.is_some()),
            }
            let mut value = alone.value.clone();
            value.points = ce_object_point_lights(&full_lights, index, alone.sphere.0, alone.sphere.1, 0.0);
            assert_eq!(format!("{value:?}"), format!("{:?}", ce.objects.values[index]), "object {index}: its values");
            assert_eq!(alone.sphere, ce.objects.spheres[index], "object {index}: its sphere");
            let full_own: Vec<String> = ce.objects.lights.iter().filter(|l| l.object == index).map(|l| format!("{:?} {:?} {:?}", l.position, l.forward, l.definition.tag)).collect();
            let own: Vec<String> = alone.lights.iter().map(|l| format!("{:?} {:?} {:?}", l.position, l.forward, l.definition.tag)).collect();
            assert_eq!(own, full_own, "object {index}: its dynamic lights");
            lit += usize::from(!own.is_empty());
        }
        let casters = ce.shadows.casters.len();
        println!("a10: {} objects, {drawn} drawn and matched, {lit} with dynamic lights, {casters} shadow casters in the level", level.objects.len());
        assert!(drawn > 20, "a10 draws its objects: {drawn}");
        // The control: another placement's build is not this one's.
        let distinct = keys.windows(2).filter(|w| level.objects[w[0].0].placement != level.objects[w[1].0].placement).find(|w| {
            let (a, b) = (&level.scenario.placements[level.objects[w[0].0].placement as usize], &level.scenario.placements[level.objects[w[1].0].placement as usize]);
            a.position != b.position
        });
        let pair = distinct.expect("two objects at different positions");
        assert_ne!(pair[0].1, pair[1].1, "objects {} and {}: different placements build differently", pair[0].0, pair[1].0);
    }

    /// CRYO (f16): a10's two cryotubes side by side (`vehicles[0]` and
    /// `[1]`, the same `cryotube.vehicle`) are lit alike. The game puts an
    /// object's bounding centre at node 0's matrix × `bounding offset`
    /// (`halo1_root_node_point`); the cryotube's root node turns −90° about
    /// x, so its offset (−0.1, 0.45, 0) lands 0.45 up, inside the pod, and
    /// both samples hit the lit ramp under their pods. Control: the offset
    /// through the placement alone lands 0.45 sideways at the pod's foot, 14
    /// mm under the floor, where one pod's ray finds nothing (BSP default,
    /// grey) and the other's a black lightmap 0.4 below: they differ.
    #[test]
    fn side_by_side_cryotubes_are_lit_alike() {
        use blam_sim::render::render_objects_static_lighting::bounding_sphere;
        use blam_sim::render::render_objects_static_lighting_halo1::{Halo1LightingSource, Halo1LightingSubject, lights_prepare_for_object_static};
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = &ce.view.assembly;
        let pods: Vec<usize> = (0..level.objects.len())
            .filter(|&i| {
                let p = &level.scenario.placements[level.objects[i].placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path == "levels\\a10\\devices\\cryotube\\cryotube" && d.group == "vehicle")
                    && (p.position.x + 56.32).abs() < 0.1
            })
            .collect();
        assert_eq!(pods.len(), 2, "the two cryotube vehicles by the cryo bay's console");
        let (a, b) = (&assembly.object_lights[pods[0]], &assembly.object_lights[pods[1]]);
        for (i, light) in [(pods[0], a), (pods[1], b)] {
            let p = &level.scenario.placements[level.objects[i].placement as usize];
            let c = light.sphere.0;
            assert!((c[0] - (p.position.x - 0.1)).abs() < 1e-3 && (c[1] - p.position.y).abs() < 1e-3, "object {i}: centre {c:?}");
            assert!((c[2] - (p.position.z + 0.45)).abs() < 1e-3, "object {i}: 0.45 up, inside the pod: {c:?}");
        }
        // Each samples the lit ramp under its own pod (texels a few apart),
        // so they agree closely, not exactly.
        for light in [a, b] {
            assert!(matches!(light.source, Halo1LightingSource::Sampled(1)), "a lightmap sample: {light:?}");
            assert!(light.lighting.distant[0].color.iter().all(|&c| c > 0.4), "lit like the room: {light:?}");
        }
        let near = |x: [f32; 3], y: [f32; 3]| x.iter().zip(y).all(|(p, q)| (p - q).abs() < 0.15);
        assert!(near(a.lighting.ambient, b.lighting.ambient) && near(a.lighting.distant[0].color, b.lighting.distant[0].color), "alike: {a:?} {b:?}");
        // The control: the offset through the placement alone.
        let bsp = assembly.bsps.iter().find(|x| level.objects[pods[0]].bsps.contains(x.lighting.bsp)).expect("a BSP");
        let collision = level.collision.bsp(bsp.lighting.bsp).expect("its collision");
        let old: Vec<_> = pods
            .iter()
            .map(|&i| {
                let p = &level.scenario.placements[level.objects[i].placement as usize];
                let offset = blam_tags::math::RealPoint3d { x: -0.1, y: 0.45, z: 0.0 };
                let (c, r) = bounding_sphere(p.position, p.rotation, 1.0, Some((offset, 0.9)));
                let subject = Halo1LightingSubject { center: [c.x, c.y, c.z], radius: r, centre_only: true, elevator: false, brighter: false, halo_closeup: false };
                lights_prepare_for_object_static(&bsp.lighting, collision, &subject)
            })
            .collect();
        let (l0, l1) = (old[0].0.distant[1].color, old[1].0.distant[1].color);
        assert!(!near(old[0].0.ambient, old[1].0.ambient) || !near(l0, l1), "through the placement alone the two pods differ: {old:?}");
    }

    /// a10's `tubewire` scenery (its graph's animation 0, `whip`, 75 frames)
    /// loops on the level clock as `scenery_new` starts it: its bones move
    /// between 0 s and 1 s, come back one loop (2.5 s) on, and two
    /// tubewires sit at different frames (their clock offsets). Control:
    /// scenery whose definition names no animation graph
    /// (`h_barricade_large`) draws no animation.
    #[test]
    fn animated_scenery_loops_on_the_level_clock() {
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let of = |path: &str| -> Vec<usize> {
            (0..level.objects.len())
                .filter(|&i| level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().is_some_and(|d| d.path == path))
                .collect()
        };
        let wires = of("scenery\\tubewire\\tubewire");
        assert!(wires.len() >= 2, "a10 places tubewires: {wires:?}");
        let animation = |i: usize| ce.objects.values[i].animation.clone().unwrap_or_else(|| panic!("tubewire {i} animates"));
        let first = animation(wires[0]);
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        let (a, b, again) = (first.bones_at(0.0), first.bones_at(1.0), first.bones_at(2.5));
        assert!(largest(&a, &b) > 1e-3, "a second on, the wire has moved");
        assert!(largest(&a, &again) < 1e-5, "one loop of 75 ticks on is the same frame");
        assert!(largest(&a, &animation(wires[1]).bones_at(0.0)) > 1e-3, "another tubewire is at another frame");
        let barricades = of("scenery\\h_barricade_large\\h_barricade_large");
        assert!(!barricades.is_empty(), "a10 places large barricades");
        assert!(barricades.iter().all(|&i| ce.objects.values[i].animation.is_none()), "no graph: no animation");
    }

    /// What reads an animated scenery's shape follows its pose, not the
    /// bind pose (`object_update` recomputes the nodes each tick, and the
    /// render, the shadow and the picking all read them): a10's tubewires'
    /// meshes are bounded over every frame of the loop (the partition and the
    /// cull read that sphere), their materials hand picking the bones of now,
    /// a pick at a posed triangle hits the wire there, and a caster's mirror
    /// pass carries the pose. Controls: some posed vertex lies outside the
    /// bind-pose bounds (the old sphere missed it), the pick's triangle in
    /// the bind pose lies elsewhere, a barricade has no pose, and the still
    /// mirror pass carries none. Tubewires themselves cast no shadow
    /// (`scenery_new` MCC `0x80A790` sets object flag `0x40000`; the tag sets
    /// no `cast shadow by default`).
    #[test]
    fn animated_scenery_is_bounded_picked_and_shadowed_posed() {
        use crate::app::model_preview::next::level::picking::{pick, skinned_vertex_position};
        use blam_render::render::render_structure::mesh_vertex_position;
        use blam_sim::math::bounds::transform_point;
        let Some((level, _source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let scene = &built.scene;
        let instance_of = |object: usize| scene.instances.iter().position(|i| i.pick == PickId::object(object as u32) && i.tags.intersects(DrawableTags::OBJECT)).map(|i| i as u32);
        let of = |path: &str| -> Vec<usize> {
            (0..level.objects.len())
                .filter(|&i| level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().is_some_and(|d| d.path == path))
                .collect()
        };
        let wire = of("scenery\\tubewire\\tubewire")[0];
        let at = instance_of(wire).expect("the wire's instance");
        let instance = &scene.instances[at as usize];
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let animation = ce.objects.values[wire].animation.clone().expect("the wire animates");
        // Bounds over the loop.
        let used: Vec<usize> = desc.indices.iter().map(|&i| i as usize).collect();
        let bind = Aabb::from_points(used.iter().map(|&i| mesh_vertex_position(desc, i)));
        let inside = |b: &Aabb, p: [f32; 3]| (0..3).all(|k| p[k] >= b.min[k] - 1e-4 && p[k] <= b.max[k] + 1e-4);
        let frames = animation.every_frame_bones();
        let posed: Vec<[f32; 3]> = frames.iter().flat_map(|bones| used.iter().map(|&i| skinned_vertex_position(desc, i, bones))).collect();
        assert!(posed.iter().all(|&p| inside(&desc.bounds, p)), "the mesh's bounds hold every frame");
        assert!(posed.iter().any(|&p| !inside(&bind, p)), "the control: the bind pose's bounds miss some frame");
        // The pose picking reads.
        let material = |i: u32| &scene.materials[scene.meshes[scene.instances[i as usize].mesh.0 as usize].desc.parts[0].material.0 as usize].passes;
        let bones = material(at).pose(scene, at).expect("the wire's material hands out its pose");
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        assert!(largest(&bones, &animation.bones_at(scene.constants.view.time)) < 1e-6, "the pose is the draw's");
        let barricade = instance_of(of("scenery\\h_barricade_large\\h_barricade_large")[0]).expect("a barricade instance");
        assert!(material(barricade).pose(scene, barricade).is_none(), "the control: a still object has no pose");
        // A pick at the posed centre of the triangle that moved the most.
        let placed = instance.transform;
        let tri = desc.indices.as_chunks::<3>().0.iter().max_by(|a, b| {
            let moved = |t: &[u32; 3]| (0..3).map(|k| {
                let (p, q) = (skinned_vertex_position(desc, t[k] as usize, &bones), mesh_vertex_position(desc, t[k] as usize));
                (0..3).map(|n| (p[n] - q[n]).powi(2)).sum::<f32>()
            }).sum::<f32>();
            moved(a).total_cmp(&moved(b))
        }).expect("a triangle");
        let centre = |f: &dyn Fn(usize) -> [f32; 3]| {
            let c: Vec<[f32; 3]> = tri.iter().map(|&i| transform_point(&placed, f(i as usize))).collect();
            std::array::from_fn::<f32, 3, _>(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0)
        };
        let now = centre(&|i| skinned_vertex_position(desc, i, &bones));
        let rest = centre(&|i| mesh_vertex_position(desc, i));
        let gap = (0..3).map(|k| (now[k] - rest[k]).powi(2)).sum::<f32>().sqrt();
        assert!(gap > 0.01, "the control: the triangle's bind-pose centre is elsewhere ({gap})");
        // Along the posed triangle's normal, from 2 units off.
        let corners: Vec<[f32; 3]> = tri.iter().map(|&i| transform_point(&placed, skinned_vertex_position(desc, i as usize, &bones))).collect();
        let (e1, e2) = (std::array::from_fn::<f32, 3, _>(|k| corners[1][k] - corners[0][k]), std::array::from_fn::<f32, 3, _>(|k| corners[2][k] - corners[0][k]));
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = n.map(|v| v / length);
        let origin = std::array::from_fn(|k| now[k] + 2.0 * n[k]);
        let hit = pick(&built, &[at], origin, n.map(|v| -v)).expect("a pick at the posed triangle hits the wire");
        assert_eq!(hit.instance, at);
        assert!(hit.distance <= 2.0 + 1e-3, "it hits at (or before) the posed triangle: {}", hit.distance);
        // A caster's mirror pass carries the pose; a still one does not.
        let still = CeShadowMapMaterial::new(&Arc::from(shadow_map_source()), None, [1.0, 1.0], false, false);
        let posed_pass = still.posed(Arc::clone(&animation));
        let flag = |block: &[u8]| f32::from_le_bytes(block[16..20].try_into().expect("4 bytes"));
        let (a, b) = (posed_pass.block_at(0.0), posed_pass.block_at(1.0));
        assert_eq!(flag(&a), 1.0);
        assert_ne!(a, b, "a second on, the mirror's pose has moved");
        assert_eq!(flag(&still.block_at(0.0)), 0.0, "the control: a still mirror is the bind pose");
        assert_eq!(still.block_at(0.0), still.block_at(1.0));
    }

    /// P3-F1: the lighting context's sample is the assembly's record for
    /// every a10 object; the controls: two objects' records differ, and a
    /// placement moved 2 units samples (and builds) differently, its
    /// instance moved by exactly that.
    #[test]
    fn one_object_lighting_sample_matches_the_assembly() {
        let Some((level, source, built)) = a10() else { return };
        let ce = built.ce.as_ref().expect("a CE part");
        let assembly = Arc::clone(&ce.view.assembly);
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut lighting = CeObjectLighting::new(&level, &provider);
        assert_eq!(assembly.object_lights.len(), level.objects.len());
        for index in 0..level.objects.len() {
            let sample = lighting.sample_level_object(&level, &assembly, &provider, index).expect("an object");
            assert_eq!(sample, assembly.object_lights[index], "object {index}: its sample");
        }
        let differ = (1..level.objects.len()).any(|j| assembly.object_lights[j].lighting != assembly.object_lights[0].lighting);
        assert!(differ, "a10's objects are not all lit alike");
        println!("a10: {} samples equal the assembly's", level.objects.len());
        // The document's placement of the first drawn object, moved 2 units
        // along x (the level itself is left as loaded).
        let tag_source = source.tag_source();
        let mut builder = CeObjectBuilder::new(&tag_source);
        let mut caches = CeObjectCaches::default();
        let mut scratch = Scene::default();
        let mut notes = Vec::new();
        let mut build_provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut build = |placement: &Placement, object: &CreatedObject, index: usize, light: &Halo1ObjectLight| {
            ce_build_level_object(&level, &assembly, index, Some(placement), object, Some(light), &mut builder, &mut build_provider, &mut caches, &mut scratch, &mut notes).instance
        };
        let own = |i: usize| (&level.scenario.placements[level.objects[i].placement as usize], &level.objects[i]);
        let index = (0..level.objects.len()).find(|&i| build(own(i).0, own(i).1, i, &assembly.object_lights[i]).is_some()).expect("a drawn object");
        let (placement, object) = own(index);
        let before = build(placement, object, index, &assembly.object_lights[index]).expect("drawn");
        let mut moved = placement.clone();
        moved.position.x += 2.0;
        let moved_light = lighting.sample(&level, &assembly, &provider, &moved, object);
        assert_ne!(moved_light.sphere, assembly.object_lights[index].sphere, "the moved object's sphere moved");
        let after = build(&moved, object, index, &moved_light).expect("drawn");
        assert!((after.transform[9] - before.transform[9] - 2.0).abs() < 1e-4, "moved 2 along x: {} → {}", before.transform[9], after.transform[9]);
        assert_eq!(after.transform[..9], before.transform[..9], "the axes stay");
        assert_eq!((after.transform[10], after.transform[11]), (before.transform[10], before.transform[11]));
        assert_eq!(after.mesh, before.mesh, "the same builder shares the model's mesh");
    }
}

