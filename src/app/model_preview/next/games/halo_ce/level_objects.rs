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
//!   cluster's sky when it has a model; default node orientations (the
//!   animated sky's overlay is not applied); placed at `camera + (p −
//!   camera) / 1024`; drawn immediately in part order with the depth test
//!   off (geometry flag bit 3) and each pass's own blend, white lighting.
//!
//! Not here (noted): each region at its first permutation (CE's `desired
//! permutation` choice was not read), the bind pose (no animation), no
//! function values (`A`–`D` out 0), the per-object fog constants
//! (`model_fogged`, 3-ce §A.2.5: the object stages carry the no-fog
//! values), `modifier shader` overlays, attached lights and effects.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1LevelAssembly, halo1_camera_cluster};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider as _;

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
    pub notes: Vec<String>,
}

/// Loads, resolves and meshes the level's models once each.
pub(in crate::app::model_preview) struct CeObjectBuilder<'a> {
    source: &'a TagSource,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    reader: TagReader,
    caches: ResolveCaches,
    models: HashMap<String, Option<Rc<LoadedModel>>>,
    /// (model, sky) → its mesh, or nothing when no part built.
    meshes: HashMap<(String, bool), Option<MeshId>>,
    pub materials: Vec<Arc<CePassMaterial>>,
    /// The level's view fog: object passes built with it take their fog
    /// constants per draw.
    pub fog: Option<Arc<CeLevelView>>,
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
            materials: Vec::new(),
            fog: None,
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
    fn build_materials(&mut self, scene: &mut Scene, preview: &RenderModelPreview, wanted: &[usize], sky: bool) -> BuiltMaterials {
        let indices: Vec<usize> = wanted.iter().copied().filter(|&index| index < preview.materials.len()).collect();
        let subset: Vec<_> = indices.iter().map(|&index| preview.materials[index].clone()).collect();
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
            let mut made = Vec::new();
            let mut failed = None;
            for (pass, entry, kind) in opaque.chain(transparent) {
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
        let key = (path.to_owned(), sky);
        if let Some(known) = self.meshes.get(&key) {
            return *known;
        }
        let made = self.make_mesh(scene, path, sky);
        self.meshes.insert(key, made);
        made
    }

    fn make_mesh(&mut self, scene: &mut Scene, path: &str, sky: bool) -> Option<MeshId> {
        let loaded = self.model(path)?;
        let preview = &*loaded.preview;
        let drawn = |region: &str, permutation: &str| match preview.regions.iter().find(|r| r.name.eq_ignore_ascii_case(region)) {
            Some(r) => r.permutations.first().is_some_and(|first| first.eq_ignore_ascii_case(permutation)),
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
        let built = self.build_materials(scene, preview, &wanted, sky);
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

/// An object's change colours: the placement's (`active change colors`
/// bits set, white where clear), else white.
fn change_colors(placement: &blam_sim::scenario::scenario::Placement) -> [[f32; 3]; 4] {
    placement.change_colors.map_or([[1.0; 3]; 4], |colors| colors.map(|c| [c.red, c.green, c.blue]))
}

/// `level`'s objects and skies into `scene` (module doc): objects as
/// [`DrawableTags::OBJECT`] instances of the cluster their origin lies in,
/// picked as `PickId::object(index)`, their values in the returned table
/// (which every built material reads); each sky with a model as
/// [`DrawableTags::SKY`] instances in no cluster, drawn by the view's sky
/// stage.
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
    let mut model_of: HashMap<String, Option<String>> = HashMap::new();
    for (index, object) in level.objects.iter().enumerate() {
        let placement = level.scenario.placements.get(object.placement as usize);
        let lighting = assembly.object_lights.get(index).map(|light| CeLighting::of(&light.lighting));
        let change = placement.map_or([[1.0; 3]; 4], change_colors);
        values.push(Arc::new(CeObjectValues { lighting, change_colors: change, ..CeObjectValues::default() }));
        let Some(placement) = placement else { continue };
        let Some(definition) = &placement.definition else { continue };
        let model = model_of
            .entry(format!("{}.{}", definition.path, definition.group))
            .or_insert_with(|| match provider.read_tag(&definition.group, &definition.path) {
                Ok(tag) => crate::app::editor::object_reference(&tag, "model").filter(|path| !path.is_empty()),
                Err(error) => {
                    out.notes.push(format!("{}: {error:?}", definition.path));
                    None
                }
            })
            .clone();
        let Some(model) = model else { continue };
        let Some(mesh) = builder.mesh(scene, &model, false) else { continue };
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
    }
    out.instances = first..scene.instances.len() as u32;
    let values = Arc::new(values);
    for material in &builder.materials {
        material.set_objects(Arc::clone(&values));
    }
    out.values = values;

    // Skies, after the objects' materials took the table (a sky's values
    // are its own).
    let first_sky_material = builder.materials.len();
    for (sky_index, sky) in assembly.skies.iter().enumerate() {
        let Some(model) = sky.as_ref().and_then(|sky| sky.model.as_ref()) else { continue };
        let Some(mesh) = builder.mesh(scene, &model.path, true) else { continue };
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
    for material in &builder.materials[first_sky_material..] {
        material.set_object(CeObjectValues { sky: true, ..CeObjectValues::default() });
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
