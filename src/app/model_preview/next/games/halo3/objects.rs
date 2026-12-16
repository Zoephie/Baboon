//! Halo 3's placed objects in a level as the renderer draws them. Owned by
//! B-7.
//!
//! The split: the engine's object list
//! (`blam_sim::objects::object_placement::{LevelObjects, LevelObject}`) is
//! what the game knows of every object Sapien creates (`Level::objects`,
//! E-A; 2-h3-placed §1.5, `object_placement_create`'s field application, H3
//! G `0x18037867C`): its definition and model, placement and parent
//! attachment, variant and the permutation each region draws, change
//! colours, device rest, lighting, lightmap shadow, cubemap, its fade as
//! numbers (`render::render_objects::ObjectFade`), stored pose, and the
//! model variants' children. This file is the renderer's half: the instance
//! table built from that list ([`Halo3LevelObjects`]: an [`ObjectInstance`]
//! per object with a model, its [`RegionMask`] and [`FadeRange`] made from
//! the list's numbers, attachments by instance), the meshes placed into the
//! scene, the editor's single-object patch over the table, and the dead
//! rest poses sampled through the object preview's player.
//!
//! Not done (named): corpse poses, device animations other than a turning
//! gear's (`device_animation`; the rest values are kept in
//! [`DeviceRest`]), the change-colour random pick, a weapon's `initially at
//! rest` lift.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::math::bounds::compose;
use blam_sim::objects::object_definitions::Halo3ObjectModel;
use blam_sim::objects::object_placement::{Halo3ObjectInputs, LevelObject, LevelObjects, ObjectsLevel, SingleObjectRefusal, level_objects, single_object};
use blam_sim::objects::object_rest_pose::{halo3_dead_rest_clip, takes_dead_rest_pose};
use blam_sim::scenario::scenario::ScenarioModel;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{BackendTags, TagRef};

use blam_sim::models::models::RenderModelVertex;
use blam_sim::math::bounds::normalize;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_objects::FunctionSlot;
use blam_render::render::render_objects::ModelId;
use blam_render::render::render_objects::ObjectId;
use blam_render::render::render_objects::ObjectInstance;
use blam_render::render::render_objects::ObjectLighting;
use blam_render::render::render_objects::RegionMask;
use blam_render::render::render_scene::Scene;
#[cfg(test)]
use blam_sim::geometry::geometry_sampling::Sh9Light;
#[allow(unused_imports)]
use blam_sim::devices::devices::DeviceRest;

/// The permutation each region of `object`'s model draws, as the scene's
/// mask.
pub fn region_mask(object: &LevelObject) -> RegionMask {
    RegionMask { permutations: object.permutations.clone() }
}

/// The level's objects as the renderer holds them: the engine's object list
/// (which it derefs to) and the instance table built from it.
#[derive(Clone, Default)]
pub struct Halo3LevelObjects {
    pub list: LevelObjects,
    /// Per object of `list`, its index in [`Self::instances`] (the objects
    /// with a model).
    pub instance_of: Vec<Option<u32>>,
    /// The drawn objects, as the scene holds them; `ObjectId`s in
    /// `attachments` and `ModelId`s index this table.
    pub instances: Vec<ObjectInstance>,
}

impl std::ops::Deref for Halo3LevelObjects {
    type Target = LevelObjects;
    fn deref(&self) -> &LevelObjects {
        &self.list
    }
}

impl std::ops::DerefMut for Halo3LevelObjects {
    fn deref_mut(&mut self) -> &mut LevelObjects {
        &mut self.list
    }
}

/// Object `index`'s drawn record: its model under its region mask, at its
/// transform, lit by its light, picked as itself, faded by its fade.
fn object_instance(index: u32, object: &LevelObject, model: u32) -> ObjectInstance {
    ObjectInstance {
        model: ModelId(model),
        transform: object.transform,
        pose: None,
        regions: region_mask(object),
        change_colors: object.change_colors,
        functions: FunctionSlot::default(),
        lighting: ObjectLighting::Probe(object.light),
        attachments: Vec::new(),
        pick: PickId::object(index),
        sphere: object.sphere,
        fade: FadeRange::of_object(object.fade),
    }
}

impl Halo3LevelObjects {
    /// The instance table of `list`: an [`ObjectInstance`] per object with a
    /// model, in object order, each drawn child listed among its drawn
    /// parent's attachments (in object order).
    pub fn from_list(list: LevelObjects) -> Self {
        let mut instance_of = Vec::with_capacity(list.objects.len());
        let mut instances: Vec<ObjectInstance> = Vec::new();
        for (index, object) in list.objects.iter().enumerate() {
            instance_of.push(object.model.map(|model| {
                instances.push(object_instance(index as u32, object, model));
                (instances.len() - 1) as u32
            }));
        }
        for (index, object) in list.objects.iter().enumerate() {
            if let (Some(parent), Some(child)) = (object.parent, instance_of[index])
                && let Some(parent_instance) = instance_of[parent as usize]
            {
                instances[parent_instance as usize].attachments.push(ObjectId(child));
            }
        }
        Self { list, instance_of, instances }
    }

    /// Object `index`'s slot in [`Self::instances`], if it is drawn.
    pub fn instance(&self, index: usize) -> Option<u32> {
        self.instance_of.get(index).copied().flatten()
    }

    /// Append `object` (attached to nothing) with its instance when it has a
    /// model; its index.
    pub fn push_object(&mut self, object: LevelObject) -> u32 {
        let index = self.list.objects.len() as u32;
        self.instance_of.resize(index as usize, None);
        self.instance_of.push(object.model.map(|model| {
            self.instances.push(object_instance(index, &object, model));
            (self.instances.len() - 1) as u32
        }));
        self.list.objects.push(object);
        index
    }
}

/// Every object Sapien creates in `level`, as the renderer draws it.
pub fn halo3_level_objects(level: &Level, inputs: &Halo3ObjectInputs<'_>, p: &BackendTags) -> Halo3LevelObjects {
    Halo3LevelObjects::from_list(level_objects(level, inputs, p))
}

// ---------------------------------------------------------------------------
// One placement's objects alone (P3-F2: the edit's live patch)

/// One placement's objects, built alone ([`halo3_single_object`]): the
/// engine's [`single_object`] list with its instance table, which holds the
/// family's drawn objects only (local indices; [`Self::instance_slots`] maps
/// them).
#[derive(Clone)]
pub struct Halo3SingleObject {
    pub objects: Halo3LevelObjects,
    /// The placement's own object, `None` when it is not created (then the
    /// family is empty).
    // Read by the tests (the editor's builder takes the family).
    #[allow(dead_code)]
    pub object: Option<u32>,
    /// The rebuilt objects, ascending (`SingleObject::family`).
    pub family: Vec<u32>,
}

impl Halo3SingleObject {
    /// For each of `self.objects.instances`: the slot of `full.instances`
    /// its object already holds (`u32::MAX` where it holds none).
    pub fn instance_slots(&self, full: &Halo3LevelObjects) -> Vec<u32> {
        let mut slots = vec![u32::MAX; self.objects.instances.len()];
        for &index in &self.family {
            if let Some(local) = self.objects.instance(index as usize)
                && let Some(slot) = full.instance(index as usize)
                && let Some(to) = slots.get_mut(local as usize)
            {
                *to = slot;
            }
        }
        slots
    }

    /// Write the family into `full`, the table this was built against: the
    /// list's records, lights, variant children and new tags
    /// (`LevelObjects::splice`), each drawn object's [`ObjectInstance`]
    /// into its slot (attachments in `full`'s slots), a parent outside the
    /// family attaching its family children as the edit left them (in
    /// object order, as the full build attaches). `full` then holds what
    /// [`halo3_level_objects`] gives for the edited level (warnings aside).
    pub fn splice_into(&self, full: &mut Halo3LevelObjects) {
        let slots = self.instance_slots(full);
        let family_slots: std::collections::HashSet<u32> = slots.iter().copied().filter(|&s| s != u32::MAX).collect();
        full.list.splice(&self.objects.list, &self.family);
        for (local, instance) in self.objects.instances.iter().enumerate() {
            let Some(to) = slots.get(local).and_then(|&slot| full.instances.get_mut(slot as usize)) else { continue };
            let mut instance = instance.clone();
            for attachment in &mut instance.attachments {
                attachment.0 = slots.get(attachment.0 as usize).copied().unwrap_or(attachment.0);
            }
            *to = instance;
        }
        for (slot, instance) in full.instances.iter_mut().enumerate() {
            if !family_slots.contains(&(slot as u32)) {
                instance.attachments.retain(|a| !family_slots.contains(&a.0));
            }
        }
        for &index in &self.family {
            let Some(object) = full.objects.get(index as usize) else { continue };
            let (Some(parent), Some(child)) = (object.parent, full.instance(index as usize)) else { continue };
            if self.family.binary_search(&parent).is_ok() {
                continue;
            }
            let Some(parent_instance) = full.instance(parent as usize) else { continue };
            if let Some(instance) = full.instances.get_mut(parent_instance as usize) {
                let at = instance.attachments.partition_point(|a| a.0 < child);
                instance.attachments.insert(at, ObjectId(child));
            }
        }
    }
}

/// Object `index` and every object whose `parent` chain reaches it (placed
/// children and model variant children), ascending: what moves with it.
#[cfg(test)]
pub fn halo3_object_family(objects: &Halo3LevelObjects, index: u32) -> Vec<u32> {
    blam_sim::objects::object_placement::object_family(objects, index)
}

/// [`halo3_level_objects`] reading definitions and models from `cache`
/// first (the loaded table): the objects-layer rebuild.
#[cfg(test)]
pub fn halo3_level_objects_cached(level: &Level, inputs: &Halo3ObjectInputs<'_>, cache: &Halo3LevelObjects, p: &BackendTags) -> Halo3LevelObjects {
    Halo3LevelObjects::from_list(blam_sim::objects::object_placement::level_objects_cached(level, inputs, cache, p))
}

/// Placement `placement`'s objects built alone against `seed` (the
/// engine's [`single_object`]), with the family's instance table.
pub fn halo3_single_object(
    edited: ObjectsLevel<'_>,
    inputs: &Halo3ObjectInputs<'_>,
    placement: u32,
    seed: &Halo3LevelObjects,
    p: &BackendTags,
) -> Result<Halo3SingleObject, SingleObjectRefusal> {
    let single = single_object(edited, inputs, placement, seed, p)?;
    Ok(Halo3SingleObject { objects: Halo3LevelObjects::from_list(single.objects), object: single.object, family: single.family })
}


/// Each placed-dead biped without a stored pose posed in
/// [`halo3_dead_rest_clip`], sampled through the object preview's player
/// (`games::halo2::rest_pose::rest_skinning`: the graph's search, the
/// decode, the clip's solvers) from the biped's definition, once per
/// definition. What cannot be posed keeps the default pose, noted.
pub fn halo3_dead_rest_poses(source: &crate::core::source::TagSource, game: blam_tags::game::GameId, m: &ScenarioModel, objects: &mut Halo3LevelObjects, notes: &mut Vec<String>) {
    use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
    let placed_dead = |object: &LevelObject| m.placements.get(object.placement as usize).is_some_and(|p| p.flags.dead && p.parent.is_none());
    let wanted: Vec<usize> = (0..objects.objects.len()).filter(|&i| takes_dead_rest_pose(game, placed_dead(&objects.objects[i]), &objects.objects[i])).collect();
    if wanted.is_empty() {
        return;
    }
    let Some(definitions) = source.definitions_root() else { return };
    let names = match TagNameIndex::load_game(definitions, crate::core::game::GameId::Halo3) {
        Ok(names) => names,
        Err(error) => {
            notes.push(format!("dead rest poses: tag names: {error}"));
            return;
        }
    };
    let rest = halo3_dead_rest_clip();
    let mut by_definition: HashMap<String, Option<Arc<[[f32; 4]]>>> = HashMap::new();
    for index in wanted {
        let Some(definition) = objects.objects[index].definition.and_then(|d| objects.definitions.get(d as usize)) else { continue };
        let tag_ref = definition.tag.clone();
        let rows = by_definition
            .entry(tag_ref.path.to_ascii_lowercase())
            .or_insert_with(|| {
                let made = dead_rest_rows(source, &names, &tag_ref, &rest);
                match made {
                    Ok(rows) => Some(Arc::from(rows)),
                    Err(why) => {
                        notes.push(format!("dead rest pose: {}: {why}", tag_ref.path));
                        None
                    }
                }
            })
            .clone();
        objects.objects[index].pose = rows;
    }
}

/// The object preview's entry for the definition `definition` (group tag
/// `group_tag`) in `source`'s loose kit.
pub(crate) fn loose_definition_entry(source: &crate::core::source::TagSource, definition: &TagRef, group_tag: [u8; 4]) -> Result<crate::core::source::TagEntry, String> {
    use crate::core::source::{TagEntry, TagEntryLocation, intern_group_name};
    let root = source.loose_root().ok_or("not a loose kit")?;
    let key = format!("{}.{}", definition.path, definition.group);
    Ok(TagEntry {
        display_path: key.clone(),
        group_tag: u32::from_be_bytes(group_tag),
        group_name: Some(intern_group_name(&definition.group)),
        location: TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
        key,
    })
}

/// The skinning rows (object space, three a render-model node) of the biped
/// `definition` in `rest`, through the object preview's player.
pub(crate) fn dead_rest_rows(
    source: &crate::core::source::TagSource,
    names: &crate::core::format::TagNameIndex,
    definition: &TagRef,
    rest: &blam_sim::objects::object_rest_pose_halo2::Halo2RestPose,
) -> Result<Vec<[f32; 4]>, String> {
    use crate::app::model_preview::load::{PreviewLoadSettings, load_model_preview};
    use crate::app::model_preview::selection::{default_variant_index, reset_model_preview_selection};
    use crate::app::model_preview::state::ModelPreviewState;
    let tag = crate::app::export::load_referenced_tag_from_source(source, &definition.path, &definition.group, *b"bipd").map_err(|e| format!("{e:#}"))?;
    let entry = loose_definition_entry(source, definition, *b"bipd")?;
    let data = load_model_preview(&tag, &entry, names, Some(source), &PreviewLoadSettings::default())?;
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, default_variant_index(&data));
    Ok(crate::app::model_preview::next::games::halo2::rest_pose::rest_skinning(source, &entry, &tag, &data, &mut state, rest)?.rows)
}


/// The region of a cloth's own model (`cloth::cloth_only_preview`).
const CLOTH_REGION: &str = blam_sim::objects::cloth::CLOTH_ONLY_REGION;

/// What [`halo3_place_object_meshes`] added to a scene.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlacedObjects {
    /// `Scene::objects` index of [`Halo3LevelObjects::instances`]`[0]`.
    pub first_object: u32,
    /// `Scene::instances` added, in order.
    pub instances: std::ops::Range<u32>,
    /// Distinct (model, regions) pairs built.
    pub builds: usize,
    /// Objects whose builder gave no mesh.
    pub empty: usize,
    /// Each placed cloth's mesh of its own ([`PlacedCloth`]).
    pub cloth: Vec<PlacedCloth>,
}

/// A placed object's cloth, meshed for it alone (each placement steps its
/// own sheet: `effects::cloth::LevelCloth`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedCloth {
    /// Its object's index in [`Halo3LevelObjects::objects`].
    pub object: u32,
    pub mesh: MeshId,
    /// The object tag whose cloth it is.
    pub tag: TagRef,
    /// The placement's stored pose, which the pins follow.
    pub pose: Option<Arc<[[f32; 4]]>>,
}

impl Eq for PlacedCloth {}

/// Meshes built, by model and region mask.
type BuiltMeshes = HashMap<(u32, Vec<Option<u16>>), Vec<(MeshId, [f32; 12])>>;

/// `vertices` (the preview's, naming the skeleton's nodes) skinned on the
/// CPU by `rows` (three a node, object space), as the games' skinned vertex
/// shaders blend them: the position by `Σ wᵢ Mᵢ`, the normal, tangent and
/// binormal by its rotation part, renormalised. The posed vertices carry no
/// weights, so every game's skinned layout puts them on its spare node
/// (identity): the pose is in the vertices, for every reader of them (the
/// draw, the shadow mirror, picking). An unweighted vertex, or a node past
/// `rows`, takes the identity.
pub(crate) fn pose_preview_vertices(vertices: &[RenderModelVertex], rows: &[[f32; 4]]) -> Vec<RenderModelVertex> {
    vertices
        .iter()
        .map(|vertex| {
            let mut m = [[0.0f32; 4]; 3];
            let mut total = 0.0;
            for (index, weight) in vertex.node_indices.iter().zip(vertex.node_weights) {
                if weight <= 0.0 {
                    continue;
                }
                let node = index.max(0.0) as usize;
                let block: [[f32; 4]; 3] = if node * 3 + 2 < rows.len() {
                    [rows[node * 3], rows[node * 3 + 1], rows[node * 3 + 2]]
                } else {
                    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
                };
                for r in 0..3 {
                    for c in 0..4 {
                        m[r][c] += weight * block[r][c];
                    }
                }
                total += weight;
            }
            if total <= 0.0 {
                return *vertex;
            }
            let p = vertex.position;
            let turn = |v: [f32; 3]| normalize(std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2]));
            RenderModelVertex {
                position: std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]),
                normal: turn(vertex.normal),
                tangent: turn(vertex.tangent),
                binormal: turn(vertex.binormal),
                node_indices: [0.0; 4],
                node_weights: [0.0; 4],
                ..*vertex
            }
        })
        .collect()
}

/// The bounds of `vertices`' positions; `fallback` when there are none.
pub(crate) fn preview_vertex_bounds(vertices: &[RenderModelVertex], fallback: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    if vertices.is_empty() {
        return fallback;
    }
    let mut bounds = ([f32::MAX; 3], [f32::MIN; 3]);
    for vertex in vertices {
        for k in 0..3 {
            bounds.0[k] = bounds.0[k].min(vertex.position[k]);
            bounds.1[k] = bounds.1[k].max(vertex.position[k]);
        }
    }
    bounds
}

/// B-5's builder: push the meshes (and their materials) of a render model
/// under a region mask into the scene, returning each mesh with its
/// default-pose node frame (object space).
pub type ObjectMeshes<'a> = dyn FnMut(&mut Scene, &Halo3ObjectModel, &RegionMask, Option<&[[f32; 4]]>) -> Vec<(MeshId, [f32; 12])> + 'a;

/// Put the objects into `scene`: their [`ObjectInstance`]s into
/// `scene.objects`, and an `OBJECT`-tagged [`Instance`] per mesh the
/// builder gives (once per distinct model and region mask), placed at
/// `object ∘ node`, lit by the object's light (`InstanceLighting::Probe`),
/// with its cubemap, cluster and fade.
pub fn halo3_place_object_meshes(scene: &mut Scene, objects: &Halo3LevelObjects, meshes: &mut ObjectMeshes<'_>) -> PlacedObjects {
    halo3_place_object_meshes_except(scene, objects, &[], meshes)
}

/// [`halo3_place_object_meshes`] without meshing the objects `left_out`
/// names (indices into [`Halo3LevelObjects::objects`]): Halo 3's sky
/// children, which `sky::place_sky_objects` meshes with their sky. Every
/// [`ObjectInstance`] is still listed, so `Scene::objects` keeps its order.
pub fn halo3_place_object_meshes_except(scene: &mut Scene, objects: &Halo3LevelObjects, left_out: &[u32], meshes: &mut ObjectMeshes<'_>) -> PlacedObjects {
    let first_object = scene.objects.len() as u32;
    let first_instance = scene.instances.len() as u32;
    let mut built: BuiltMeshes = HashMap::new();
    let mut empty = 0;
    let mut cloth = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        if left_out.contains(&(index as u32)) {
            continue;
        }
        let (Some(instance), Some(model)) = (objects.instance(index), object.model) else { continue };
        let regions = region_mask(object);
        let Some(model_data) = objects.models.get(model as usize) else { continue };
        // A stored pose is built into a mesh of the object's own
        // ([`pose_preview_vertices`]); the rest share one per model and mask.
        let pieces = match &object.pose {
            Some(rows) => meshes(scene, model_data, &regions, Some(rows)),
            None => {
                let key = (model, object.permutations.clone());
                built.entry(key).or_insert_with(|| meshes(scene, model_data, &regions, None)).clone()
            }
        };
        if pieces.is_empty() {
            empty += 1;
        }
        // Its cloth, in a mesh of its own (a pose, even none, builds one).
        let definition = object.definition.and_then(|d| objects.definitions.get(d as usize)).filter(|d| d.cloth);
        let cloth_pieces = match definition {
            Some(definition) => {
                let model = Halo3ObjectModel {
                    render_model: crate::app::model_preview::next::effects::cloth::cloth_model_path(&definition.tag.group, &definition.tag.path),
                    regions: vec![(CLOTH_REGION.to_owned(), vec![CLOTH_REGION.to_owned()])],
                    ..Halo3ObjectModel::default()
                };
                let pieces = meshes(scene, &model, &RegionMask::default(), Some(object.pose.as_deref().unwrap_or(&[])));
                cloth.extend(pieces.iter().map(|&(mesh, _)| PlacedCloth { object: index as u32, mesh, tag: definition.tag.clone(), pose: object.pose.clone() }));
                pieces
            }
            None => Vec::new(),
        };
        for (mesh, node) in pieces.into_iter().chain(cloth_pieces) {
            scene.instances.push(Instance {
                mesh,
                transform: compose(&object.transform, &node),
                lighting: InstanceLighting::Probe(object.light),
                cubemap: object.cubemap.map(|c| c.bitmap_index),
                fade: FadeRange::of_object(object.fade),
                cluster: object.cluster,
                tags: DrawableTags::OBJECT,
                pick: objects.instances[instance as usize].pick,
            });
        }
    }
    scene.objects.extend(objects.instances.iter().cloned().map(|mut o| {
        for a in &mut o.attachments {
            a.0 += first_object;
        }
        o
    }));
    PlacedObjects { first_object, instances: first_instance..scene.instances.len() as u32, builds: built.len(), empty, cloth }
}

// ---------------------------------------------------------------------------
// One object's lighting (P3-F2)

/// What Halo 3's and ODST's object lighting reads, loaded once, so one
/// moved object can be sampled again: the assembly's sampler and inputs
/// (`halo3_level_assembly_with` / `odst_level_assembly_with` load and drop
/// them), and the same per-object rule it maps over `Level::objects`
/// (`object_lighting_traced`, Ares `object_lights.cpp:178`; ODST's
/// `odst_object_lighting_traced`).
#[cfg(test)]
pub struct Halo3ObjectLightingContext {
    sampling: blam_sim::geometry::geometry_sampling::LevelSampling,
    inputs: blam_sim::render::render_objects_static_lighting::ObjectLightingInputs,
    odst: bool,
    /// What did not load.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub warnings: Vec<String>,
}

#[cfg(test)]
impl Halo3ObjectLightingContext {
    /// The sampler (the assembly's default options) and the inputs of `level`.
    #[cfg(test)]
    pub fn load(level: &Level, p: &BackendTags) -> Self {
        use blam_sim::geometry::geometry_sampling::{SamplingOptions, level_sampling_load};
        let sampling = level_sampling_load(p, level, SamplingOptions::default());
        let inputs = blam_sim::render::render_objects_static_lighting::object_lighting_inputs_load(p, level);
        let mut warnings = sampling.warnings.clone();
        warnings.extend_from_slice(&inputs.warnings);
        Self { sampling, inputs, odst: level.scenario.game == blam_tags::game::GameId::Halo3Odst, warnings }
    }

    /// Created object `created`'s sample, as the assembly gives it.
    #[cfg(test)]
    pub fn sample(&self, level: &Level, created: u32) -> Option<Sh9Light> {
        let object = level.objects.get(created as usize)?;
        let (light, _) = if self.odst {
            blam_sim::render::render_objects_static_lighting_odst::odst_object_lighting_traced(level, &self.sampling, &self.inputs, object)
        } else {
            blam_sim::render::render_objects_static_lighting::object_lighting_traced(level, &self.sampling, &self.inputs, object)
        };
        Some(light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    use blam_sim::math::bounds::*;
    use blam_sim::objects::object_definitions::*;
    use blam_sim::objects::object_placement::*;
    
    
    
    use blam_sim::render::render_objects_static_lighting::*;
    
    
    
    

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    /// Where a lens flare part of an effect attached at marker `fx` lands
    /// (`EffectFlarePart::world_place`), on an object turned to (−y, −x, −z)
    /// at (10, 20, 30), the part pitched 65° on its location:
    /// - at `up` in Halo 3: the frame `effect_marker_list_get_marker`
    ///   (halo3.dll 0x18014FE30) builds in the object's space, up its −y,
    ///   which the placement makes the world's +x: forward (0.91, 0, 0.42),
    ///   at the object's origin;
    /// - at `up` in Halo 4: the world's frame (MCC sapien 0x140645570), up
    ///   +y: forward (0, 0.91, 0.42);
    /// - world-oriented at `fx`: the marker's place, the world's axes:
    ///   forward (0.42, 0, 0.91);
    /// - `replace` is the attachment's marker.
    ///
    /// Control: at `fx` it turns with the object: forward (−0.42, 0, −0.91),
    /// at the marker's world place (8, 19, 27).
    #[test]
    fn effect_flare_parts_land_where_the_game_makes_them() {
        use blam_sim::render::render_lens_flares::EffectFlarePart;
        use blam_tags::game::GameId;
        let to_world = [0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 10.0, 20.0, 30.0];
        // Forward along the object's +y, up its +z, at (1, 2, 3).
        let marker = ModelMarker { group: "fx".into(), region: None, permutation: None, frame: [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0] };
        let objects = Halo3LevelObjects::from_list(LevelObjects {
            objects: vec![test_placed_object(0, "", to_world)],
            models: vec![Halo3ObjectModel { markers: vec![marker], ..Default::default() }],
            ..Default::default()
        });
        let pitch = 65f32.to_radians();
        let (s, c) = pitch.sin_cos();
        let part = |marker: &str, world_oriented: bool| EffectFlarePart {
            flare: blam_sim::tag_files::TagRef { group: "lens_flare".into(), path: "f".into() },
            marker: marker.into(),
            lasts: false,
            scales: [false; 2],
            placement: ([0.0; 3], 0.0, pitch),
            world_oriented,
        };
        let sim = |game| crate::app::model_preview::load::rules(Some(game)).sim;
        let place = |marker: &str, world_oriented: bool, game| part(marker, world_oriented).world_place(&objects, 0, "fx", &sim(game)).expect("placed");
        let (at, forward) = place("up", false, GameId::Halo3);
        assert!(close(at, [10.0, 20.0, 30.0]) && close(forward, [s, 0.0, c]), "{at:?} {forward:?}");
        let (at, forward) = place("up", false, GameId::Halo4);
        assert!(close(at, [10.0, 20.0, 30.0]) && close(forward, [0.0, s, c]), "{at:?} {forward:?}");
        let (at, forward) = place("fx", true, GameId::Halo3);
        assert!(close(at, [8.0, 19.0, 27.0]) && close(forward, [c, 0.0, s]), "{at:?} {forward:?}");
        let (at, forward) = place("fx", false, GameId::Halo3);
        assert!(close(at, [8.0, 19.0, 27.0]) && close(forward, [-c, 0.0, -s]), "the control: {at:?} {forward:?}");
        assert_eq!(place("replace", false, GameId::Halo3), (at, forward), "replace is the attachment's marker");
    }


    /// The placement's matrix sends the definition's bounding offset where
    /// the engine's `bounding_sphere` puts the centre.
    /// H3-TOWERSHADOW: a crate storing no radius whose Havok component holds
    /// more than one rigid body takes the physics bounding sphere
    /// ([`crate_physics_spheres`]). 010_jungle's `plant_tree_palm` placed
    /// `create at rest` (nine bodies on nine nodes, ragdoll joints, so nine
    /// Havok bodies): its sphere is no longer the model's `model object data`
    /// sphere, it holds the palm's origin, and its radius stays within the
    /// tree's size. Control: riverworld's antennae mast (one body, node −1)
    /// keeps the model's sphere (radius 2.042).
    #[test]
    fn a_multi_body_crate_takes_the_physics_bounding_sphere() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::physics::havok_broadphase_halo3::havok_bodies;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let jungle = tags.join("levels/solo/010_jungle/010_jungle.scenario");
        if !jungle.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &jungle);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        // 010_jungle's palms stand in BSPs its first zone set (`set_null`)
        // leaves out: zone set 24, `all`.
        let load = |scenario: &str, selection: Option<blam_sim::scenario::scenario_zone_sets::BspSelection>| {
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
            let level = level_load(&provider, scenario, selection, &CreationOptions::default()).expect("the level loads");
            let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
            (level, objects)
        };
        let (level, objects) = load("levels\\solo\\010_jungle\\010_jungle", Some(blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(24)));
        for w in objects.warnings.iter().filter(|w| w.starts_with("crate ")) {
            println!("  warning: {w}");
        }
        // Placements of the palm in the scenario, created or not.
        let placed: Vec<(usize, bool)> = level
            .scenario
            .placements
            .iter()
            .enumerate()
            .filter(|(_, p)| p.definition.as_ref().is_some_and(|d| d.path.to_ascii_lowercase().ends_with("plant_tree_palm")))
            .map(|(k, p)| (k, p.flags.create_at_rest))
            .collect();
        println!("010_jungle plant_tree_palm placements (index, create at rest): {placed:?}");
        // Created crates storing no radius whose Havok component holds more
        // than one body, placed `create at rest`.
        let multi: Vec<usize> = (0..objects.objects.len())
            .filter(|&i| {
                let o = &objects.objects[i];
                o.parent.is_none()
                    && o.kind == ObjectType::Crate
                    && objects.definition_of(i).and_then(|d| d.crate_physics.as_deref()).is_some_and(|physics| havok_bodies(&physics.model, |_| true).len() > 1)
                    && level.scenario.placements.get(o.placement as usize).is_some_and(|p| p.flags.create_at_rest)
            })
            .collect();
        for &i in &multi {
            println!("  multi-body crate {i}: {}", objects.definition_of(i).map_or("", |d| d.tag.path.as_str()));
        }
        let palms: Vec<usize> = multi.iter().copied().filter(|&i| objects.definition_of(i).is_some_and(|d| d.tag.path.to_ascii_lowercase().ends_with("plant_tree_palm"))).collect();
        for &i in &palms {
            let o = &objects.objects[i];
            let definition = objects.definition_of(i).expect("checked");
            let physics = &definition.crate_physics.as_deref().expect("a crate storing no radius reads its physics model").model;
            let bodies = havok_bodies(physics, |_| true);
            let model_sphere = world_sphere(&o.transform, Some(definition));
            let origin = [o.transform[9], o.transform[10], o.transform[11]];
            let to_origin = length(std::array::from_fn(|k| origin[k] - o.sphere.center[k]));
            println!(
                "palm {i} at {origin:?}: {} Havok bodies; physics sphere {:?} r {:.4}; model sphere {:?} r {:.4}",
                bodies.len(),
                o.sphere.center,
                o.sphere.radius,
                model_sphere.center,
                model_sphere.radius
            );
            assert_eq!(bodies.len(), 9, "nine nodes joined by ragdoll constraints make nine Havok bodies");
            assert!((o.sphere.radius - model_sphere.radius).abs() > 1e-3 || length(std::array::from_fn(|k| o.sphere.center[k] - model_sphere.center[k])) > 1e-3, "the physics sphere replaced the model's");
            assert!(to_origin < o.sphere.radius, "the sphere holds the palm's origin");
            assert!(o.sphere.radius > 0.5 && o.sphere.radius < 4.0 * model_sphere.radius.max(1.0), "radius {} within the tree's size", o.sphere.radius);
        }
        // Control: the mast's one Havok body leaves the model's sphere.
        let (_, river) = load("levels\\multi\\riverworld\\riverworld", None);
        let mast = (0..river.objects.len())
            .find(|&i| river.definition_of(i).is_some_and(|d| d.tag.path.ends_with("antennae_mast")) && river.objects[i].parent.is_none())
            .expect("riverworld places the antennae mast");
        let o = &river.objects[mast];
        let definition = river.definition_of(mast).expect("checked");
        let physics = &definition.crate_physics.as_deref().expect("the mast stores no radius").model;
        assert_eq!(havok_bodies(physics, |_| true).len(), 1, "one object-space body");
        let model_sphere = world_sphere(&o.transform, Some(definition));
        println!("mast: sphere {:?} r {:.4}", o.sphere.center, o.sphere.radius);
        assert_eq!(o.sphere, model_sphere);
        assert!((o.sphere.radius - 2.0424).abs() < 1e-3);
    }

    /// Guardian's objects: every created object but sound scenery gets a
    /// record; roots sit at their placement; drawn objects have a model and
    /// a region drawn; with stored probes as the lighting, the constants are
    /// the probes' (and differ from the default sample's somewhere).
    #[test]
    fn guardian_objects_take_their_placements_models_and_probes() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::render::render_objects_static_lighting::stored_object_probe;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let level = level_load(&provider, "levels\\multi\\guardian\\guardian", None, &CreationOptions::default()).expect("guardian loads");
        let lighting: Vec<Sh9Light> = level.objects.iter().map(|o| stored_object_probe(&level, o).unwrap_or_else(Sh9Light::default_sample)).collect();
        let inputs = Halo3ObjectInputs { lighting: &lighting, cubemaps: &[] };
        let objects = halo3_level_objects(&level, &inputs, &provider);
        let sound = level.objects.iter().filter(|o| level.scenario.placements[o.placement as usize].kind == ObjectType::SoundScenery).count();
        let devices = objects.objects.iter().filter(|o| o.device.is_some()).count();
        let clustered = objects.objects.iter().filter(|o| o.cluster.is_some()).count();
        let casters = objects.objects.iter().filter(|o| o.casts_shadow).count();
        println!(
            "guardian: {} created ({sound} sound scenery), {} objects, {} drawn, {} definitions, {} models, {devices} devices, {clustered} in a cluster, {casters} casters, {} warnings",
            level.objects.len(),
            objects.objects.len(),
            objects.instances.len(),
            objects.definitions.len(),
            objects.models.len(),
            objects.warnings.len()
        );
        for w in objects.warnings.iter().take(5) {
            println!("  warning: {w}");
        }
        assert_eq!(objects.objects.len() - objects.variant_children.len(), level.objects.len() - sound, "each placed object, then its variant children");
        assert!(objects.variant_children.iter().all(|c| objects.objects[c.object as usize].placement == u32::MAX));
        assert!(!objects.instances.is_empty(), "guardian draws objects");
        for (i, o) in objects.objects.iter().enumerate() {
            assert!(o.transform.iter().all(|v| v.is_finite()), "object {i}");
            if o.placement == u32::MAX {
                continue;
            }
            let p = &level.scenario.placements[o.placement as usize];
            if p.parent.is_none() {
                assert!(close([o.transform[9], o.transform[10], o.transform[11]], p.position.to_array()), "a root sits at its placement");
            }
        }
        let drawn_regions = objects.instances.iter().filter(|i| i.regions.permutations.iter().any(Option::is_some)).count();
        assert!(drawn_regions * 10 >= objects.instances.len() * 9, "{drawn_regions} of {} draw a region", objects.instances.len());
        assert!(clustered * 10 >= objects.objects.len() * 8, "{clustered} of {} found a cluster", objects.objects.len());
        let mut from_probes = 0;
        for o in &objects.objects {
            let light = &objects.lights[o.light as usize];
            let root = &objects.objects[o.root as usize];
            assert_eq!(light.constants, ravi_constants(&lighting[root.created as usize], 1.0));
            if light.sample != Sh9Light::default_sample() {
                from_probes += 1;
            }
        }
        println!("guardian: {from_probes} objects lit by a stored probe");
        assert!(from_probes > 0, "the lighting must come from the inputs, not the default");
    }

    /// Riverworld (F11-OBJECTS, the user's app test): each warthog makes
    /// the turret its variant names, a vehicle at its `turret` marker, drawn
    /// as its child and lit by it; the banshee's attachments all name a
    /// scale (its antigrav light on `driver_seat_power`), so no light comes
    /// from a parked banshee, nor from any attachment naming a scale
    /// (`light_update`); the man cannon's effect attachment is on (control).
    #[test]
    fn riverworld_warthogs_carry_their_turrets_and_banshees_rest_dark() {
        use blam_sim::objects::lights::{LightSource, OBJECT_FUNCTION_TIME, halo3_level_lights};
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let level = level_load(&provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let path_of = |i: usize| objects.definition_of(i).map(|d| d.tag.path.to_ascii_lowercase()).unwrap_or_default();
        let hogs: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\warthog\\warthog").collect();
        println!(
            "riverworld: {} objects, {} warthogs, {} variant children: {:?}",
            objects.objects.len(),
            hogs.len(),
            objects.variant_children.len(),
            objects.variant_children.iter().map(|c| path_of(c.object as usize)).collect::<Vec<_>>()
        );
        assert!(!hogs.is_empty(), "riverworld places warthogs");
        let mut turrets = 0;
        for &hog in &hogs {
            let parent = &objects.objects[hog];
            let wants = objects.definition_of(hog).map_or(0, |d| d.variant_children(&parent.variant).len());
            let made: Vec<&VariantChild> = objects.variant_children.iter().filter(|c| c.parent as usize == hog).collect();
            assert_eq!(made.len(), wants, "warthog {hog} (variant {:?})", parent.variant);
            for c in made {
                turrets += 1;
                let child = &objects.objects[c.object as usize];
                assert!(path_of(c.object as usize).starts_with("objects\\vehicles\\warthog\\turrets\\"), "{}", path_of(c.object as usize));
                assert_eq!(child.kind, ObjectType::Vehicle);
                assert_eq!((child.parent, child.root), (Some(hog as u32), hog as u32));
                let at = objects.marker_frame(hog, "turret").expect("the warthog has its turret marker");
                assert!((0..12).all(|k| (child.transform[k] - at[k]).abs() < 1e-4), "no child marker: the turret's origin is the marker");
                assert!(length(std::array::from_fn(|k| child.transform[9 + k] - parent.transform[9 + k])) > 0.1, "the turret sits off the warthog's origin");
                let (Some(own), Some(theirs)) = (objects.instance(c.object as usize), objects.instance(hog)) else { panic!("both draw") };
                assert!(objects.instances[theirs as usize].attachments.contains(&ObjectId(own)), "drawn as the warthog's child");
                assert_eq!(objects.lights[child.light as usize].sample, objects.lights[parent.light as usize].sample, "lit by its ultimate parent");
            }
        }
        assert!(turrets > 0, "some warthog makes its turret");

        let banshee = objects.definitions.iter().find(|d| d.tag.path.eq_ignore_ascii_case("objects\\vehicles\\banshee\\banshee")).expect("riverworld places a banshee");
        let antigrav = banshee.attachments.iter().find(|a| a.kind.group == "light").expect("the banshee attaches its antigrav light");
        assert_eq!(antigrav.primary_scale, "driver_seat_power");
        assert!(banshee.attachments.iter().all(|a| !a.primary_scale.is_empty()), "every banshee attachment names a scale");
        let banshees: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i) == "objects\\vehicles\\banshee\\banshee").collect();
        assert!(!banshees.is_empty());
        for &b in &banshees {
            assert_eq!(objects.function_at_rest(b, "driver_seat_power", OBJECT_FUNCTION_TIME), (0.0, false), "a parked banshee's antigrav reads 0");
            assert_eq!(objects.function_at_rest(b, "alive", OBJECT_FUNCTION_TIME), (1.0, true), "control: it is alive");
        }
        let cannons: Vec<usize> = (0..objects.objects.len()).filter(|&i| path_of(i).ends_with("fx\\man_cannon\\man_cannon")).collect();
        assert!(!cannons.is_empty(), "riverworld places man cannons");
        let cannon = objects.definition_of(cannons[0]).expect("a definition");
        let effect = cannon.attachments.iter().find(|a| a.kind.group == "effect").expect("the man cannon attaches its effect");
        assert_eq!(objects.function_at_rest(cannons[0], &effect.primary_scale, OBJECT_FUNCTION_TIME), (1.0, true), "control: the man cannon's effect is on");

        let lights = halo3_level_lights(&level, &[], Some(&objects), &provider);
        let scaled = lights
            .lights
            .iter()
            .filter(|l| match l.source {
                LightSource::Object { object, attachment } => objects
                    .definition_of(object as usize)
                    .and_then(|d| d.attachments.get(attachment as usize))
                    .is_some_and(|a| objects.function_at_rest(object as usize, &a.primary_scale, OBJECT_FUNCTION_TIME).0 <= 0.0),
                _ => false,
            })
            .count();
        let attached = lights.lights.iter().filter(|l| matches!(l.source, LightSource::Object { .. })).count();
        println!("riverworld: {} lights, {attached} from object attachments, {scaled} of them scaled off", lights.lights.len());
        assert_eq!(scaled, 0, "a light whose primary scale reads 0 at rest gives no light");
        let banshee_lights = lights.lights.iter().filter(|l| matches!(l.source, LightSource::Object { object, .. } if banshees.contains(&(object as usize)))).count();
        assert_eq!(banshee_lights, 0, "no parked banshee lights its antigrav");
    }
}

/// P3-F2: one placement's objects built alone agree with the full build.
#[cfg(test)]
mod single_object_tests {
    use super::*;
    
    
    
    use blam_sim::objects::object_placement::*;
    
    
    
    
    use blam_tags::game::GameId;

    /// A kit level and its provider; `None` (skipped) without the kit.
    fn kit_level(game: GameId, scenario: &str) -> Option<(Level, blam_sim::tag_files::BackendTags)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        Some((level, provider))
    }

    /// Standoff (`bunkerworld`) parents its three satellite dishes to the
    /// sky by name, each at its own marker (`dish_00`, `dish_01`,
    /// `dish_03`; the game attaches each object at its own `parent
    /// marker`, Ares `object_placement.cpp:798`): three places in the
    /// distance. The disagreeing case: the sky's marker frames differ, so
    /// one frame per sky would have stacked them.
    #[test]
    fn standoffs_dishes_stand_at_their_own_sky_markers() {
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\dlc\\bunkerworld\\bunkerworld") else { return };
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let dishes: Vec<&LevelObject> = objects
            .objects
            .iter()
            .filter(|o| {
                level.scenario.placements.get(o.placement as usize).and_then(|p| p.definition.as_ref()).is_some_and(|d| d.path.contains("bunkerworld\\sky\\dish\\"))
            })
            .collect();
        assert_eq!(dishes.len(), 3, "three dishes");
        let at: Vec<[f32; 3]> = dishes.iter().map(|o| [o.transform[9], o.transform[10], o.transform[11]]).collect();
        for i in 0..3 {
            for j in i + 1..3 {
                let d = ((at[i][0] - at[j][0]).powi(2) + (at[i][1] - at[j][1]).powi(2)).sqrt();
                assert!(d > 100.0, "dishes {i} and {j} stand apart: {at:?}");
            }
        }
    }

    /// A record without its instance slot (local in a single build).
    fn record(o: &LevelObject) -> String {
        format!("{o:?}")
    }

    /// Every family object of `single` equals `full`'s (record, light, and
    /// drawn instance with its attachments in `full`'s slots); every other
    /// object is inert; the instances are the family's drawn ones. The
    /// family's size.
    fn check_family(single: &Halo3SingleObject, full: &Halo3LevelObjects) -> usize {
        assert_eq!(single.objects.objects.len(), full.objects.len(), "shaped as the loaded table");
        let slots = single.instance_slots(full);
        for &f in &single.family {
            let (ours, theirs) = (&single.objects.objects[f as usize], &full.objects[f as usize]);
            assert_eq!(record(ours), record(theirs), "object {f}");
            assert_eq!(single.objects.lights[ours.light as usize], full.lights[theirs.light as usize], "object {f}'s light");
            assert_eq!(ours.model.is_some(), theirs.model.is_some(), "object {f} draws in both or neither");
            if let (Some(k), Some(slot)) = (single.objects.instance(f as usize), full.instance(f as usize)) {
                assert_eq!(slots[k as usize], slot);
                let mut instance = single.objects.instances[k as usize].clone();
                for a in &mut instance.attachments {
                    a.0 = slots[a.0 as usize];
                }
                assert_eq!(format!("{instance:?}"), format!("{:?}", full.instances[slot as usize]), "object {f}'s instance");
            }
        }
        for (i, o) in single.objects.objects.iter().enumerate() {
            if single.family.binary_search(&(i as u32)).is_err() {
                assert!(o.definition.is_none() && o.model.is_none() && single.objects.instance(i).is_none(), "object {i} is inert");
            }
        }
        let drawn = single.family.iter().filter(|&&f| single.objects.objects[f as usize].model.is_some()).count();
        assert_eq!(single.objects.instances.len(), drawn, "only the family's drawn objects");
        single.family.len()
    }

    /// Up to 96 placements of `scenario` (those with children first), each
    /// built alone, agree with the full build; another placement's build
    /// leaves this one inert and draws elsewhere (must disagree).
    fn single_builds_agree(game: GameId, scenario: &str) {
        let Some((level, provider)) = kit_level(game, scenario) else { return };
        let inputs = Halo3ObjectInputs::default();
        let full = halo3_level_objects(&level, &inputs, &provider);
        let placed: Vec<usize> = (0..full.objects.len()).filter(|&i| full.objects[i].created != u32::MAX).collect();
        let mut chosen: Vec<usize> = placed.iter().copied().filter(|&i| halo3_object_family(&full, i as u32).len() > 1).take(32).collect();
        chosen.extend(placed.iter().copied().step_by((placed.len() / 64).max(1)).take(64));
        chosen.sort_unstable();
        chosen.dedup();
        let (mut families, mut members) = (0, 0);
        for &i in &chosen {
            let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, full.objects[i].placement, &full, &provider).unwrap_or_else(|e| panic!("{scenario} object {i}: {e}"));
            assert_eq!(single.object, Some(i as u32));
            assert_eq!(single.family, halo3_object_family(&full, i as u32), "object {i}: the family is what moves with it");
            members += check_family(&single, &full);
            families += usize::from(single.family.len() > 1);
        }
        println!("{scenario}: {} objects, {} placed, {} built alone ({members} family objects, {families} with children)", full.objects.len(), placed.len(), chosen.len());
        assert!(!chosen.is_empty(), "{scenario} places objects");

        let drawn: Vec<usize> = placed.iter().copied().filter(|&i| full.objects[i].model.is_some()).collect();
        let a = drawn[0];
        let a_transform = full.instances[full.instance(a).expect("draws") as usize].transform;
        let b = drawn
            .iter()
            .copied()
            .find(|&b| !halo3_object_family(&full, b as u32).contains(&(a as u32)) && full.objects[b].transform != full.objects[a].transform)
            .expect("two drawn objects apart");
        let theirs = halo3_single_object(ObjectsLevel::of(&level), &inputs, full.objects[b].placement, &full, &provider).expect("builds");
        assert!(theirs.objects.objects[a].model.is_none() && theirs.objects.objects[a].definition.is_none(), "another placement's build leaves this one inert");
        let k = theirs.objects.instance(b).expect("b draws");
        assert_ne!(theirs.objects.instances[k as usize].transform, a_transform, "another placement's build draws elsewhere");
    }

    #[test]
    fn halo3_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo3, "levels\\multi\\riverworld\\riverworld");
    }

    #[test]
    fn odst_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100");
    }

    #[test]
    fn reach_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::HaloReach, "levels\\multi\\35_island\\35_island");
    }

    #[test]
    fn halo4_single_builds_agree_with_the_level_build() {
        single_builds_agree(GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse");
    }

    /// Riverworld's first warthog with a turret.
    fn warthog(full: &Halo3LevelObjects) -> usize {
        (0..full.objects.len())
            .find(|&i| {
                full.objects[i].created != u32::MAX
                    && full.definition_of(i).is_some_and(|d| d.tag.path.eq_ignore_ascii_case("objects\\vehicles\\warthog\\warthog"))
                    && full.variant_children.iter().any(|c| c.parent as usize == i)
            })
            .expect("riverworld places a warthog with its turret")
    }

    /// A warthog moved 2 wu built alone is the edited level's full build
    /// (its turret moved with it); the loaded table, spliced, is the edited
    /// level's whole table; the build is not the loaded record (must
    /// disagree).
    #[test]
    fn a_moved_warthog_builds_alone_with_its_turret_and_splices() {
        let Some((mut level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let seed = halo3_level_objects(&level, &inputs, &provider);
        let hog = warthog(&seed);
        let placement = seed.objects[hog].placement;
        level.scenario.placements[placement as usize].position.x += 2.0;
        let edited = halo3_level_objects(&level, &inputs, &provider);
        let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &provider).expect("builds");
        let turret = seed.variant_children.iter().find(|c| c.parent as usize == hog).expect("a turret").object;
        assert!(single.family.contains(&turret), "the turret is in the warthog's family");
        check_family(&single, &edited);
        let moved = single.objects.objects[turret as usize].transform[9] - seed.objects[turret as usize].transform[9];
        assert!((moved - 2.0).abs() < 1e-3, "the turret moved with its warthog: {moved}");
        assert_ne!(record(&single.objects.objects[hog]), record(&seed.objects[hog]), "the build is not the loaded record");

        let mut spliced = seed;
        single.splice_into(&mut spliced);
        assert_eq!(spliced.objects.len(), edited.objects.len());
        for (i, (ours, theirs)) in spliced.objects.iter().zip(&edited.objects).enumerate() {
            assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "object {i} after the splice");
        }
        assert_eq!(spliced.lights, edited.lights, "the lights after the splice");
        for (k, instance) in edited.instances.iter().enumerate() {
            assert_eq!(format!("{:?}", spliced.instances[k]), format!("{instance:?}"), "instance {k} after the splice");
        }
        assert_eq!(spliced.variant_children, edited.variant_children);
    }

    /// A child given a parent joins the parent's family and sits at its
    /// origin; built alone, the child takes the parent as an ancestor; the
    /// link undone, the parent's build (against the linked table) takes the
    /// former child back to its own placement, and the splice drops it from
    /// the parent's attachments.
    #[test]
    fn a_new_parent_link_brings_the_child_into_the_family() {
        let Some((mut level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let original = halo3_level_objects(&level, &inputs, &provider);
        // Two drawn roots without children and apart.
        let roots: Vec<usize> = (0..original.objects.len())
            .filter(|&i| {
                let o = &original.objects[i];
                o.created != u32::MAX && o.parent.is_none() && o.model.is_some() && halo3_object_family(&original, i as u32).len() == 1
            })
            .collect();
        let (a, b) = (roots[0], *roots.iter().find(|&&b| original.objects[b].transform[9..] != original.objects[roots[0]].transform[9..]).expect("two roots apart"));
        let (pa, pb) = (original.objects[a].placement as usize, original.objects[b].placement as usize);
        let name = u16::MAX - 7;
        let (old_name, old_parent) = (level.scenario.placements[pa].name, level.scenario.placements[pb].parent.clone());
        level.scenario.placements[pa].name = Some(name);
        level.scenario.placements[pb].parent = Some(blam_sim::scenario::scenario::ParentRef { name, parent_marker: String::new(), connection_marker: String::new() });
        let linked = halo3_level_objects(&level, &inputs, &provider);
        assert_eq!(linked.objects[b].parent, Some(a as u32), "the full build links them");

        let single = halo3_single_object(ObjectsLevel::of(&level), &inputs, pa as u32, &original, &provider).expect("builds");
        assert_eq!(single.family, vec![a.min(b) as u32, a.max(b) as u32], "the new child joins the family");
        check_family(&single, &linked);
        assert_ne!(single.objects.objects[b].transform, original.objects[b].transform, "the child moved onto its parent");
        let child = halo3_single_object(ObjectsLevel::of(&level), &inputs, pb as u32, &original, &provider).expect("builds");
        assert_eq!(child.family, vec![b as u32], "the parent is an ancestor, not family");
        check_family(&child, &linked);

        level.scenario.placements[pa].name = old_name;
        level.scenario.placements[pb].parent = old_parent;
        let back = halo3_single_object(ObjectsLevel::of(&level), &inputs, pa as u32, &linked, &provider).expect("builds");
        assert!(back.family.contains(&(b as u32)), "the former child rebuilds with its former parent");
        check_family(&back, &original);
        let mut spliced = linked;
        back.splice_into(&mut spliced);
        for (i, (ours, theirs)) in spliced.objects.iter().zip(&original.objects).enumerate() {
            assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "object {i} after the splice");
        }
        for (k, instance) in original.instances.iter().enumerate() {
            assert_eq!(format!("{:?}", spliced.instances[k]), format!("{instance:?}"), "instance {k} after the splice");
        }
    }

    /// A created object removed, or a warthog's variant that makes no
    /// turret, is refused by name; the objects-layer rebuild with the
    /// loaded table as its cache is the full build.
    #[test]
    fn index_moving_edits_are_refused_and_rebuild_through_the_cache() {
        let Some((mut level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let inputs = Halo3ObjectInputs::default();
        let seed = halo3_level_objects(&level, &inputs, &provider);
        let hog = warthog(&seed);
        let placement = seed.objects[hog].placement;
        assert!(halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &provider).is_ok(), "control: unedited, it builds");

        let seed_variant = level.scenario.placements[placement as usize].variant.clone();
        level.scenario.placements[placement as usize].variant = Some("no such variant".into());
        assert_eq!(
            halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &provider).err(),
            Some(SingleObjectRefusal::VariantChildrenChanged { object: hog as u32 })
        );
        let fresh = halo3_level_objects(&level, &inputs, &provider);
        let cached = halo3_level_objects_cached(&level, &inputs, &seed, &provider);
        assert_eq!(cached.objects.len(), fresh.objects.len());
        assert!(cached.objects.len() < seed.objects.len(), "the turret is gone");
        // By tag, not by table index: the cache keeps the turret's definition
        // the fresh build may never read.
        let by_tag = |t: &Halo3LevelObjects, i: usize| {
            let o = &t.objects[i];
            let definition = t.definition_of(i).map(|d| d.tag.path.clone());
            let model = o.model.and_then(|m| t.models.get(m as usize)).map(|m| m.render_model.clone());
            format!("{:?} {definition:?} {model:?}", LevelObject { definition: None, model: None, ..o.clone() })
        };
        for i in 0..fresh.objects.len() {
            assert_eq!(by_tag(&cached, i), by_tag(&fresh, i), "object {i}");
        }

        let at = level
            .objects
            .iter()
            .rposition(|o| level.scenario.placements[o.placement as usize].kind != ObjectType::SoundScenery)
            .expect("riverworld creates objects");
        let removed = level.objects.remove(at);
        let other = seed.objects.iter().find(|o| o.created != u32::MAX && o.created as usize != at).expect("another object").placement;
        assert_eq!(halo3_single_object(ObjectsLevel::of(&level), &inputs, other, &seed, &provider).err(), Some(SingleObjectRefusal::CreatedSetChanged));
        level.objects.insert(at, removed);
        level.scenario.placements[placement as usize].variant = seed_variant;
        assert!(halo3_single_object(ObjectsLevel::of(&level), &inputs, placement, &seed, &provider).is_ok(), "control: restored, it builds");
    }

    /// zanzibar's territory marker on the grating platform (crate,
    /// `territory_static` at (0.002, −8.03, 6.85), on instance 303 of
    /// `platform_a_10x10`, definition 88): the game's light ray tests the
    /// instance's `render bsp` (95 surfaces, parallel to the definition's
    /// `surfaces` and triangle mapping), so the hit lands inside its mapped
    /// triangle and takes that triangle's lighting. Control: the old rule
    /// (the 6-surface `collision info` shell) indexes the mapping with a shell
    /// surface, misses every triangle and reads a darker sample.
    #[test]
    fn a_light_ray_tests_an_instance_through_its_render_bsp() {
        use blam_sim::geometry::geometry_sampling::{SampleOutcome, SamplingOptions, level_sampling_load, sample};
        use blam_sim::render::render_objects_static_lighting::{object_light_rays, object_lighting_inputs_load};
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\zanzibar\\zanzibar") else { return };
        let mut sampling = level_sampling_load(&provider, &level, SamplingOptions::default());
        let inputs = object_lighting_inputs_load(&provider, &level);
        assert!(sampling.render_only_bsps, "zanzibar does not set `use eldo-like objects lighting sampling`");
        let object = level
            .objects
            .iter()
            .find(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path.ends_with("territory_static"))
                    && (p.position.x - 0.002).abs() < 0.05
                    && (p.position.y + 8.026).abs() < 0.05
                    && (p.position.z - 6.85).abs() < 0.05
            })
            .expect("the territory marker on the grating");
        let rays = object_light_rays(&level, &inputs, object);
        assert_eq!(rays.len(), 1, "a crate casts one ray down");
        let (start, v) = rays[0];
        let (outcome, game) = sample(&level, &sampling, start, v, true, true);
        let test = game.test.expect("a hit");
        println!("render bsp: {outcome:?} instance {:?} surface {} epsilon {} luminance {}", test.instance, test.surface, test.epsilon, game.light.luminance0());
        assert_eq!(outcome, SampleOutcome::Success);
        assert_eq!(test.instance, Some(303), "the grating platform");
        assert!(test.epsilon > -1e-4, "the hit lies in its mapped triangle");
        assert!(test.per_vertex.is_some(), "the per-vertex platform's probes");

        sampling.render_only_bsps = false;
        let (_, old) = sample(&level, &sampling, start, v, true, true);
        let old_test = old.test.expect("a hit");
        println!("collision info: instance {:?} surface {} epsilon {} luminance {}", old_test.instance, old_test.surface, old_test.epsilon, old.light.luminance0());
        assert_eq!(old_test.instance, Some(303), "control: the same instance");
        assert!(old_test.surface < 6, "control: a surface of the 6-surface shell");
        assert!(old_test.epsilon <= -1e-4, "control: the shell's surface index misses every mapped triangle");
        assert!(old.light.luminance0() < game.light.luminance0(), "control: the old rule is darker");
    }

    /// s3d_avalanche sets MCC Halo 3's `use eldo-like objects lighting
    /// sampling`, and its instance definitions leave their surface to
    /// triangle mappings empty: the teleporter by the north base (crates[7],
    /// `teleporter_2way` at (23.11, −36.45, −2.21)) casts its
    /// one ray down onto floor instance 435, whose triangle the game finds by
    /// searching the instance mesh (`geometry_sampling::eldo_instance_triangle`,
    /// halo3.dll `0x18022910B`), so it takes the floor's lightmap. Control:
    /// without the search the hit finds no triangle, the ray fails and the
    /// object falls back to the sky's probe, far brighter in that corridor.
    #[test]
    fn an_eldo_level_lights_an_object_from_the_instance_under_it() {
        use blam_sim::geometry::geometry_sampling::{SampleOutcome, SamplingOptions, level_sampling_load, sample};
        use blam_sim::render::render_objects_static_lighting::{LightingSource, object_light_rays, object_lighting_inputs_load, object_lighting_sampled};
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\s3d_avalanche\\s3d_avalanche") else { return };
        let mut sampling = level_sampling_load(&provider, &level, SamplingOptions::default());
        let inputs = object_lighting_inputs_load(&provider, &level);
        assert!(sampling.eldo_instance_triangles, "avalanche sets `use eldo-like objects lighting sampling`");
        let object = level
            .objects
            .iter()
            .find(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.definition.as_ref().is_some_and(|d| d.path.ends_with("teleporter_2way"))
                    && (p.position.x - 23.109).abs() < 0.05
                    && (p.position.y + 36.451).abs() < 0.05
            })
            .expect("the teleporter by the north base");
        let rays = object_light_rays(&level, &inputs, object);
        assert_eq!(rays.len(), 1, "a crate casts one ray down");
        let (start, v) = rays[0];
        let (outcome, game) = sample(&level, &sampling, start, v, true, true);
        let test = game.test.expect("a hit");
        assert_eq!(outcome, SampleOutcome::Success);
        assert_eq!(test.instance, Some(435), "the corridor floor");
        let (light, source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(source, LightingSource::Ray);

        sampling.eldo_instance_triangles = false;
        let (old_outcome, _) = sample(&level, &sampling, start, v, true, true);
        assert_eq!(old_outcome, SampleOutcome::HitButFailure, "control: the empty mapping finds no triangle");
        let (old, old_source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(old_source, LightingSource::Sky, "control: the object falls back to the sky");
        assert!(light.luminance0() * 2.0 < old.luminance0(), "control: the sky is far brighter than the corridor floor");
    }

    /// riverworld's warthog (vehicles[3]) stands on its spawn pad
    /// (scenery[119], same position). Halo 3's light rays meet objects:
    /// `lights_distant_lighting_at_point_new` (halo3.dll 0x1803AEC3C) samples
    /// with `ignore_all_objects` false and `geometry_test_vector`
    /// (0x1802289E4) then tests scenery, machines and giants (`| 0x2181`), so
    /// the warthog's one ray down meets the pad, which was lit first (the
    /// game lights in reverse creation order), and takes the pad's stored
    /// scenery probe: warm and sunlit. Controls: given no lit objects the
    /// met pad fails the ray and the warthog falls to the sky; without the
    /// objects the ray reaches the ground under the pad, in its baked shadow,
    /// the old dark sample.
    #[test]
    fn a_light_ray_meets_the_scenery_under_a_vehicle() {
        use crate::app::model_preview::next::effects::object_collision::ObjectCollision;
        use blam_sim::geometry::geometry_sampling::{SamplingOptions, level_sampling_load};
        use blam_sim::render::render_objects_static_lighting::{
            LightingSource, object_lighting_inputs_load, object_lighting_sampled, object_lighting_sampled_after, objects_lighting_sampled, stored_object_probe,
        };
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let sampling = level_sampling_load(&provider, &level, SamplingOptions::default());
        let mut inputs = object_lighting_inputs_load(&provider, &level);
        let near = |kind: &str, x: f32, y: f32| {
            level
                .objects
                .iter()
                .position(|o| {
                    let p = &level.scenario.placements[o.placement as usize];
                    p.definition.as_ref().is_some_and(|d| d.path.ends_with(kind)) && (p.position.x - x).abs() < 0.05 && (p.position.y - y).abs() < 0.05
                })
                .unwrap_or_else(|| panic!("riverworld's {kind} at ({x}, {y})"))
        };
        let warthog = near("warthog", 85.704, -153.858);
        let pad = level
            .objects
            .iter()
            .position(|o| {
                let p = &level.scenario.placements[o.placement as usize];
                p.kind == blam_sim::objects::object_placement::ObjectType::Scenery && (p.position.x - 85.704).abs() < 0.01 && (p.position.y + 153.858).abs() < 0.01
            })
            .expect("the warthog's spawn pad");
        assert!(pad > warthog, "scenery is created after the vehicles");
        let object = &level.objects[warthog];

        // Control: the structure alone (the old rule).
        let (old, old_source, _) = object_lighting_sampled(&level, &sampling, &inputs, object);
        assert_eq!(old_source, LightingSource::Ray);

        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        inputs.objects = Some(std::sync::Arc::new(ObjectCollision::build(&level, &source, GameId::Halo3)));
        let all = objects_lighting_sampled(&level, &sampling, &inputs);
        let pad_light = stored_object_probe(&level, &level.objects[pad]).expect("the pad's stored scenery probe");
        assert_eq!(all[pad].1, LightingSource::SceneryProbe);
        let (light, source, _) = all[warthog];
        println!("warthog: {source:?} {:?} (old {:?}); pad {:?}", light.sh.0.map(|c| c[0]), old.sh.0.map(|c| c[0]), pad_light.sh.0.map(|c| c[0]));
        assert_eq!(source, LightingSource::Ray);
        assert_eq!(light, pad_light, "the warthog takes the pad's lighting");
        assert!(light.luminance0() > 2.0 * old.luminance0(), "the pad is sunlit, the ground under it is not");

        // Control: the pad not lit yet fails the ray; the sky follows.
        let (unlit, unlit_source, _) = object_lighting_sampled_after(&level, &sampling, &inputs, object, &|_| None);
        assert_eq!(unlit_source, LightingSource::Sky, "a met object without lighting fails the ray");
        assert_ne!(unlit, light);
    }

    /// The lighting context samples a created object as the assembly does
    /// (the same rule over the same sampler); some sample is not the
    /// default (must disagree: the sampler read the level).
    #[test]
    fn the_lighting_context_samples_as_the_assembly_does() {
        use blam_sim::scenario::scenario_level_assembly::{AssemblyOptions, halo3_level_assembly_with};
        let Some((level, provider)) = kit_level(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let options = AssemblyOptions { decals: false, decorators: false, light_decorators: false, ..AssemblyOptions::default() };
        let assembly = halo3_level_assembly_with(&level, &provider, &options);
        let context = Halo3ObjectLightingContext::load(&level, &provider);
        let count = level.objects.len().min(40);
        let mut lit = 0;
        for (created, expected) in assembly.object_lights.iter().enumerate().take(count) {
            let sample = context.sample(&level, created as u32).expect("a created object");
            assert_eq!(sample, expected.light, "object {created}");
            lit += usize::from(sample != Sh9Light::default_sample());
        }
        println!("riverworld: {count} objects sampled, {lit} not the default");
        assert!(lit > 0, "some object takes a sample of the level");
        assert!(context.sample(&level, level.objects.len() as u32).is_none(), "no such object");
    }
}

/// MCC's object fade modifier on Halo 3 objects.
#[cfg(test)]
mod mcc_fade_tests {
    use super::*;
    
    use blam_sim::math::bounds::*;
    
    
    
    use blam_sim::render::render_objects::*;
    use blam_sim::render::render_objects_reach::*;
    
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_tags::math::RealPoint3d;

    /// The default video setting makes the tag's 1 a 3, and a warthog's
    /// 120/130 fade 360/390: whole at 200, half at 375, gone at 390. The
    /// control: the tag's fade alone (modifier 1) has it gone at 200. A
    /// model with no fade distances keeps the size rule whatever the
    /// modifier.
    #[test]
    fn mcc_triples_the_object_fade_distances() {
        assert_eq!(mcc_object_fade_modifier(1.0, 2), OBJECT_FADE_MODIFIER);
        assert_eq!((mcc_object_fade_modifier(1.0, 0), mcc_object_fade_modifier(1.0, 1), mcc_object_fade_modifier(4.0, 2)), (0.5, 1.0, 3.0));
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([1280, 720]);
        let at = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 1.0 };
        let warthog = FadeRange::of_object(mcc_object_fade(120.0, 130.0, OBJECT_FADE_MODIFIER));
        assert_eq!(warthog.alpha(&view, &at(200.0)), 1.0);
        assert!((warthog.alpha(&view, &at(375.0)) - 0.5).abs() < 1e-3);
        assert_eq!(warthog.alpha(&view, &at(390.0)), 0.0);
        assert_eq!(FadeRange::of_object(mcc_object_fade(120.0, 130.0, 1.0)).alpha(&view, &at(200.0)), 0.0, "control: the tag's fade alone");
        assert_eq!(FadeRange::of_object(mcc_object_fade(0.0, 0.0, OBJECT_FADE_MODIFIER)).distance, None);
        assert_eq!(object_fade_modifier(blam_tags::game::GameId::Halo3Odst), 1.0, "ODST: the tag's");
        assert_eq!(object_fade_modifier(blam_tags::game::GameId::Halo3), 3.0, "control: Halo 3 MCC's");
    }

    /// Reach: a model with neither distance set takes 100 × its radius (at
    /// least 25) and 0.8 of that, so a radius-1 crate disappears at 100 and
    /// with MCC's ×3 at 300, fading from 240. The controls: the Halo 3 rule
    /// on the same tag values (0/0) fades by size, not by distance; and the
    /// tag's 1 alone gone at 100.
    #[test]
    fn reach_objects_fade_by_their_postprocessed_model_distances() {
        // f32 products, as the game's (`1.2f · 50` is 60.000004).
        let near = |got: (f32, f32), want: (f32, f32)| assert!((got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4, "{got:?} against {want:?}");
        near(reach_model_lod_postprocess(0.0, 0.0, 1.0), (80.0, 100.0));
        near(reach_model_lod_postprocess(0.0, 0.0, 0.1), (20.0, 25.0));
        near(reach_model_lod_postprocess(0.0, 0.0, 0.0), (2.0, 2.5));
        near(reach_model_lod_postprocess(50.0, 0.0, 1.0), (50.0, 60.0));
        near(reach_model_lod_postprocess(0.0, 50.0, 1.0), (40.0, 50.0));
        near(reach_model_lod_postprocess(60.0, 50.0, 1.0), (60.0, 60.0));
        assert_eq!(reach_object_fade_modifier(1.0, 2), REACH_OBJECT_FADE_MODIFIER);
        assert_eq!(reach_object_fade_modifier(4.0, 2), 8.0, "Reach clamps to 8, not 3");
        let camera = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([1280, 720]);
        // The object at the eye's +x, radius 1: its LOD distance is
        // (x − 1)·s, s the collection's LOD of a 90° view, (π/2)/0.86.
        let s = blam_sim::visibility::visibility_collection::collection_lod_scale(&view);
        assert!((s - std::f32::consts::FRAC_PI_2 / 0.86).abs() < 1e-4);
        let sphere = |x: f32| BoundingSphere { center: [x, 0.0, 0.0], radius: 1.0 };
        let x_at = |lod: f32| 1.0 + lod / s;
        // The fade reads the object's sphere it was made with, not the one
        // handed to `alpha` (a part's): the probe sphere only places nothing.
        let probe = BoundingSphere { center: [0.0; 3], radius: 0.0 };
        let fade_at = |begin: f32, disappear: f32, m: f32, lod: f32| FadeRange::of_object(reach_object_fade(begin, disappear, m, &sphere(x_at(lod)))).alpha(&view, &probe);
        let (b, d) = reach_model_lod_postprocess(0.0, 0.0, 1.0);
        assert_eq!(fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 239.0), 1.0);
        assert!((fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 270.0) - 0.5).abs() < 1e-3);
        assert_eq!(fade_at(b, d, REACH_OBJECT_FADE_MODIFIER, 300.5), 0.0);
        // A cut where begin meets disappear.
        assert_eq!((fade_at(60.0, 60.0, 1.0, 59.9), fade_at(60.0, 60.0, 1.0, 60.1)), (1.0, 0.0));
        // Controls.
        assert_eq!(FadeRange::of_object(mcc_object_fade(0.0, 0.0, OBJECT_FADE_MODIFIER)).distance, None, "Halo 3's rule fades a 0/0 model by size");
        assert_eq!(fade_at(b, d, 1.0, 200.0), 0.0, "the tag's modifier alone");
        // The centre distance alone (no radius, no LOD scale) would keep the
        // object at x = 200 whole; the game's LOD distance, 199·s ≈ 363, is past 300.
        assert_eq!(FadeRange::of_object(reach_object_fade(b, d, REACH_OBJECT_FADE_MODIFIER, &sphere(200.0))).alpha(&view, &probe), 0.0, "control: the LOD distance");
    }
}

/// Stored placement poses (`stored_poses`).
#[cfg(test)]
mod stored_pose_tests {
    use super::*;
    
    
    
    use blam_sim::objects::object_placement::*;
    use blam_sim::objects::object_rest_pose::*;
    
    
    
    use blam_tags::game::GameId;
    use blam_tags::math::{RealQuaternion, RealVector3d};
    use blam_sim::models::render_model_markers::RenderModelPreviewNode;

    /// A node of a two-node skeleton: the root at the origin, the head a
    /// unit above it (a standing figure), bind rotations identity.
    fn skeleton() -> Vec<RenderModelPreviewNode> {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        vec![
            RenderModelPreviewNode { name: "root".into(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity },
            RenderModelPreviewNode {
                name: "head".into(),
                parent: 0,
                bind_rotation: [0.0, 0.0, 0.0, 1.0],
                bind_translation: [0.0, 0.0, 1.0],
                inverse_bind: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, -1.0]],
            },
        ]
    }

    /// A bind-space point skinned by node `node`'s rows.
    fn skin(rows: &[[f32; 4]], node: usize, p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|r| {
            let row = rows[node * 3 + r];
            row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3]
        })
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    /// The game's walk: node by node, a set rotation bit takes four numbers
    /// and a set translation bit three, rotations over 32767, translations
    /// times 15 over it. The control: a clear bit takes nothing (node 0's
    /// rotation, node 1's translation), and numbers that run short decode
    /// nothing.
    #[test]
    fn stored_orientations_decode_as_the_game_walks_them() {
        // Bits: node 1's rotation (bit 1), node 0's translation (bit 2).
        let numbers = [32767, 0, -32767, 0, 0, 23170, 23170];
        let stored = StoredNodeOrientations::decode(2, &[0b0110], &numbers).expect("decodes");
        assert_eq!(stored.rotations[0], None, "node 0 keeps its default rotation");
        assert_eq!(stored.translations[1], None, "node 1 keeps its default translation");
        let t = stored.translations[0].expect("node 0's translation");
        assert!(near([t.i, t.j, t.k], [15.0, 0.0, -15.0]), "{t:?}");
        let q = stored.rotations[1].expect("node 1's rotation");
        assert!(near([q.i, q.j, q.k], [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2]) && (q.w - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{q:?}");
        assert_eq!(StoredNodeOrientations::decode(2, &[0b0110], &numbers[..6]), None, "the numbers run short");
        assert_eq!(StoredNodeOrientations::decode(0, &[], &[]), None, "no nodes");
    }

    /// A stored root rotated a quarter turn about x lays the figure down
    /// (its head, a unit up, goes a unit along −y); a stored head
    /// translation moves only the head. The control: nothing stored keeps
    /// the default pose, so a standing figure stays upright (identity
    /// rows); a skeleton of another node count takes no pose.
    #[test]
    fn a_stored_pose_skins_from_the_defaults_and_a_bare_one_stays_upright() {
        let nodes = skeleton();
        let head = [0.0, 0.0, 1.0];
        let bare = StoredNodeOrientations { node_count: 2, rotations: vec![None; 2], translations: vec![None; 2] };
        let still = stored_pose_rows(&nodes, &bare).expect("same node count");
        assert!(near(skin(&still, 1, head), head), "upright: {still:?}");
        assert!(near(skin(&still, 0, [0.0, 0.0, 0.5]), [0.0, 0.0, 0.5]));

        let s = std::f32::consts::FRAC_1_SQRT_2;
        let laid = StoredNodeOrientations { rotations: vec![Some(RealQuaternion { i: s, j: 0.0, k: 0.0, w: s }), None], ..bare.clone() };
        let rows = stored_pose_rows(&nodes, &laid).expect("same node count");
        assert!(near(skin(&rows, 1, head), [0.0, -1.0, 0.0]), "the head lies along -y: {:?}", skin(&rows, 1, head));
        assert!(near(skin(&rows, 0, [0.0; 3]), [0.0; 3]), "the root stays at the origin");

        let stretched = StoredNodeOrientations { translations: vec![None, Some(RealVector3d { i: 0.0, j: 0.0, k: 2.0 })], ..bare.clone() };
        let rows = stored_pose_rows(&nodes, &stretched).expect("same node count");
        assert!(near(skin(&rows, 1, head), [0.0, 0.0, 2.0]) && near(skin(&rows, 0, head), head));

        assert_eq!(stored_pose_rows(&nodes[..1], &bare), None, "another node count: no pose");
    }

    /// With `BLAM_TEST_H3EK`: Halo 3's Citadel (`100_citadel`, the user's
    /// corpse on the beach, biped 33) poses each placed-dead biped that
    /// stores its orientations, its state carrying the pose to the draw;
    /// the controls: a live biped and a dead one that stores nothing keep
    /// the default pose. Prints the counts.
    #[test]
    fn citadels_placed_dead_bipeds_take_their_stored_poses() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/100_citadel/100_citadel.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        // The beach (`bsp_010`, BSP 0), where the user's corpse lies.
        let level = level_load(&provider, "levels\\solo\\100_citadel\\100_citadel", Some(BspSelection::SingleBsp(0)), &CreationOptions::default()).expect("citadel loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let m = &level.scenario;
        let (mut posed, mut alive, mut bare_dead, mut users) = (0, 0, 0, false);
        for object in &objects.objects {
            let Some(placement) = m.placements.get(object.placement as usize).filter(|p| p.kind == ObjectType::Biped) else { continue };
            if object.model.is_none() {
                continue;
            }
            let expect = placement.flags.dead && placement.flags.store_orientations;
            assert_eq!(object.pose.is_some(), expect, "biped {} (dead {}, stored {})", placement.block_index, placement.flags.dead, placement.flags.store_orientations);
            if placement.block_index == 33 {
                users = object.pose.is_some();
            }
            if let Some(rows) = &object.pose {
                posed += 1;
                let moved = rows.iter().enumerate().any(|(i, row)| (0..4).any(|c| (row[c] - if c == i % 3 { 1.0 } else { 0.0 }).abs() > 0.05));
                assert!(moved, "biped {}'s stored pose is not the default", placement.block_index);
            } else if placement.flags.dead {
                bare_dead += 1;
            } else {
                alive += 1;
            }
        }
        println!("citadel bipeds: {posed} posed, {alive} alive, {bare_dead} dead without a stored pose");
        assert!(posed > 0, "the loaded zone set creates some placed corpses");
        assert!(users, "the user's corpse (biped 33) is created and posed");
    }

    /// With `BLAM_TEST_H3EK`: The Ark (`040_voi`, its first selection)
    /// stores poses on hundreds of crates; each created one keeps it, and
    /// only the kept kinds are posed. The control: a live biped or a vehicle
    /// is never posed. Prints the counts by type.
    #[test]
    fn the_arks_crates_keep_their_stored_poses() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/solo/040_voi/040_voi.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, "levels\\solo\\040_voi\\040_voi", None, &CreationOptions::default()).expect("the ark loads");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let mut counts: HashMap<String, usize> = HashMap::new();
        for object in &objects.objects {
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if object.pose.is_some() {
                assert!(stored_pose_block(GameId::Halo3, object.kind, placement.flags.dead).is_some(), "a {:?} is posed", object.kind);
                *counts.entry(format!("{:?}", object.kind)).or_default() += 1;
            }
            if matches!(object.kind, ObjectType::Vehicle) || (object.kind == ObjectType::Biped && !placement.flags.dead) {
                assert!(object.pose.is_none(), "a live unit keeps no stored pose");
            }
        }
        println!("the ark's posed objects: {counts:?}");
        assert!(counts.get("Crate").copied().unwrap_or(0) > 0, "its crates keep their stored poses");
    }

    /// A preview vertex at `p` on `node` with weight 1 (the normal +z, the
    /// tangent +x, the binormal +y).
    fn vertex(p: [f32; 3], node: f32) -> RenderModelVertex {
        RenderModelVertex {
            position: p,
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.5],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: [node, 0.0, 0.0, 0.0],
            node_weights: [1.0, 0.0, 0.0, 0.0],
        }
    }

    /// The skinning rows of node 0 still and node 1 turned a quarter about
    /// x around the origin (its +z goes to −y).
    fn turned_rows() -> Vec<[f32; 4]> {
        vec![
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ]
    }

    /// The CPU skin moves a vertex as the skinned shaders would (`Σ wᵢ
    /// Mᵢ`), turns its normal and tangent frame with it and drops its
    /// weights (every game's layout then puts it on the spare node). The
    /// control: a vertex on the still node and an unweighted one stay.
    #[test]
    fn a_pose_skins_the_vertices_on_the_cpu() {
        let mut unweighted = vertex([0.0, 0.0, 1.0], 1.0);
        unweighted.node_weights = [0.0; 4];
        let posed = pose_preview_vertices(&[vertex([0.0, 0.0, 1.0], 1.0), vertex([0.0, 0.0, 1.0], 0.0), unweighted], &turned_rows());
        assert!(near(posed[0].position, [0.0, -1.0, 0.0]), "{:?}", posed[0].position);
        assert!(near(posed[0].normal, [0.0, -1.0, 0.0]), "the normal turns: {:?}", posed[0].normal);
        assert!(near(posed[0].binormal, [0.0, 0.0, 1.0]) && near(posed[0].tangent, [1.0, 0.0, 0.0]));
        assert_eq!(posed[0].node_weights, [0.0; 4], "the pose is in the vertex");
        assert!(near(posed[1].position, [0.0, 0.0, 1.0]), "a vertex on the still node stays");
        assert!(near(posed[2].position, [0.0, 0.0, 1.0]), "an unweighted vertex stays");
        let (min, max) = preview_vertex_bounds(&posed, ([0.0; 3], [0.0; 3]));
        assert!(near(min, [0.0, -1.0, 0.0]) && near(max, [0.0, 0.0, 1.0]), "{min:?} {max:?}");
    }

    /// A posed object asks the builder for a build of its own with its pose
    /// (the builder poses the vertices, so the draw, the shadow mirror,
    /// which copies `scene.meshes[instance.mesh]`, and picking all meet the
    /// posed shape); the control: an unposed object of the same model asks
    /// with none and shares one build with any other.
    #[test]
    fn a_posed_object_builds_its_own_posed_mesh_and_unposed_ones_share_one() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let mut list = LevelObjects { models: vec![Halo3ObjectModel::default()], ..Default::default() };
        for pose in [None, Some(Arc::from(turned_rows())), None] {
            let mut object = test_placed_object(0, "", identity);
            object.pose = pose;
            list.objects.push(object);
        }
        let objects = Halo3LevelObjects::from_list(list);
        let mut scene = Scene::default();
        let mut asked: Vec<Option<Vec<[f32; 4]>>> = Vec::new();
        let mut build = |scene: &mut Scene, _: &Halo3ObjectModel, _: &RegionMask, pose: Option<&[[f32; 4]]>| -> Vec<(MeshId, [f32; 12])> {
            asked.push(pose.map(<[_]>::to_vec));
            let made = scene.meshes.len() as u32;
            scene.meshes.push(blam_render::render::render_mesh::MeshEntry {
                desc: blam_render::render::render_mesh::MeshDesc {
                    layout: crate::app::model_preview::next::games::halo3::materials::skinned_layout(),
                    vertices: Arc::from(Vec::<u8>::new()),
                    indices: Arc::from(Vec::<u32>::new()),
                    parts: Vec::new(),
                    streams: Vec::new(),
                    bounds: Default::default(),
                },
            });
            vec![(MeshId(made), identity)]
        };
        halo3_place_object_meshes(&mut scene, &objects, &mut build);
        assert_eq!(asked.len(), 2, "one shared build and one posed: {asked:?}");
        assert_eq!(asked.iter().filter(|a| a.is_none()).count(), 1, "the unposed share a build");
        assert_eq!(asked.iter().flatten().next().map(Vec::as_slice), Some(turned_rows().as_slice()), "the posed build has the pose");
        let meshes: Vec<MeshId> = scene.instances.iter().map(|i| i.mesh).collect();
        assert_eq!(meshes[0], meshes[2], "the unposed objects share a mesh");
        assert_ne!(meshes[0], meshes[1], "the posed object draws its own");
    }

    /// Only a placed-dead, unparented H3/ODST biped the stored pose left
    /// unposed takes the idle rest pose. The controls: a live one, one with
    /// a stored pose, and a Reach one do not.
    #[test]
    fn only_an_unposed_placed_dead_biped_takes_the_idle_rest_pose() {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let mut object = test_placed_object(0, "", identity);
        object.kind = ObjectType::Biped;
        assert!(takes_dead_rest_pose(GameId::Halo3, true, &object));
        assert!(takes_dead_rest_pose(GameId::Halo3Odst, true, &object));
        assert!(!takes_dead_rest_pose(GameId::HaloReach, true, &object), "Reach's creation pose is not traced");
        assert!(!takes_dead_rest_pose(GameId::Halo3, false, &object), "a live biped");
        let stored = LevelObject { pose: Some(Arc::from(turned_rows())), ..object.clone() };
        assert!(!takes_dead_rest_pose(GameId::Halo3, true, &stored), "a stored pose stands");
        let crate_object = LevelObject { kind: ObjectType::Crate, ..object };
        assert!(!takes_dead_rest_pose(GameId::Halo3, true, &crate_object), "not a biped");
        let clip = halo3_dead_rest_clip();
        assert_eq!(clip.key(), halo3_dead_rest_clip().key());
        assert!(clip.key().starts_with("combat:unarmed:any:idle"), "{}", clip.key());
    }

    /// With `BLAM_TEST_H3EK`: the marine's `combat:unarmed:any:idle` frame 0
    /// poses every node (rows for each, not the default pose); the control:
    /// an action the graph lacks finds no clip.
    #[test]
    fn the_marine_rests_dead_in_its_idle_first_frame() {
        use crate::core::format::{TagNameIndex, TagNameIndexExt as _};
        use crate::core::source::TagSource;
        use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestFrame, Halo2RestPose};
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("objects/characters/marine/marine.biped");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags, game: Some(GameId::Halo3), definitions_root: definitions.clone() };
        let names = TagNameIndex::load_game(&definitions, GameId::Halo3).expect("tag names");
        let marine = TagRef { group: "biped".into(), path: "objects\\characters\\marine\\marine".into() };
        let rows = dead_rest_rows(&source, &names, &marine, &halo3_dead_rest_clip()).unwrap_or_else(|why| panic!("the marine keeps its default pose: {why}"));
        assert!(rows.len() >= 3 && rows.len().is_multiple_of(3), "{} rows", rows.len());
        let moved = rows.iter().enumerate().any(|(i, row)| (0..4).any(|c| (row[c] - if c == i % 3 { 1.0 } else { 0.0 }).abs() > 0.05));
        assert!(moved, "the idle frame is not the default pose");
        let nothing = Halo2RestPose {
            clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "no_such_action" },
            frame: Halo2RestFrame::First,
        };
        assert!(dead_rest_rows(&source, &names, &marine, &nothing).is_err(), "an action the graph lacks");
        println!("marine: {} nodes posed in its idle frame 0", rows.len() / 3);
    }

    /// Which games keep which types' stored poses: every one of the four
    /// keeps a dead biped's, a crate's, a weapon's and graphless scenery's
    /// and equipment's; Halo 4's scenery keeps it even with a graph, the
    /// others' unless their idle plays; equipment with a graph only where
    /// traced (none). The controls: a live biped and a vehicle keep none
    /// anywhere, and Halo 2 keeps none.
    #[test]
    fn each_game_keeps_the_stored_poses_it_does() {
        for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            assert!(stored_pose_block(game, ObjectType::Biped, true).is_some(), "{game:?} dead biped");
            assert!(stored_pose_block(game, ObjectType::Crate, false).is_some());
            assert!(stored_pose_block(game, ObjectType::Weapon, false).is_some());
            assert!(stored_pose_block(game, ObjectType::Biped, false).is_none(), "{game:?} live biped");
            assert!(stored_pose_block(game, ObjectType::Vehicle, true).is_none(), "{game:?} vehicle");
            assert!(keeps_stored_pose_with_graph(game, ObjectType::Scenery, None), "{game:?} scenery without a graph");
        }
        assert!(stored_pose_block(GameId::Halo2, ObjectType::Biped, true).is_none());
        assert!(stored_pose_block(GameId::HaloReach, ObjectType::Equipment, false).is_some());
        assert!(keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Equipment, None), "graphless equipment");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo4, ObjectType::Equipment, Some(false)), "H4 equipment with a graph: not traced");
        assert!(keeps_stored_pose_with_graph(GameId::Halo4, ObjectType::Scenery, Some(true)), "Halo 4's scenery plays no idle");
        assert!(keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Scenery, Some(false)), "Reach: a still idle");
        assert!(!keeps_stored_pose_with_graph(GameId::HaloReach, ObjectType::Scenery, Some(true)), "Reach: a playing idle moves it");
        assert!(keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Scenery, Some(false)), "a still idle");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Scenery, Some(true)), "a playing idle moves it");
        assert!(!keeps_stored_pose_with_graph(GameId::Halo3, ObjectType::Equipment, Some(false)), "animated equipment");
    }

    /// With `BLAM_TEST_H3EK`: the `idle` `find_animation` reaches and its
    /// frames: the texture camera's plays (100 frames), the Forerunner
    /// ship's holds (1 frame); the control: the ghost's graph has none.
    #[test]
    fn the_idle_lookup_finds_each_graphs_idle() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("objects/cinematics/texture_camera/texture_camera.model_animation_graph");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let p = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &crate::core::bundled::locate_definitions_root());
        let frames = |path: &str| {
            let graph = p.read_tag("model_animation_graph", path).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            idle_frame_count(&p, graph)
        };
        assert_eq!(frames("objects\\cinematics\\texture_camera\\texture_camera"), Some(100));
        assert_eq!(frames("objects\\cinematics\\forerunner\\forerunner_ship\\forerunner_ship"), Some(1));
        assert_eq!(frames("objects\\vehicles\\ghost\\ghost"), None, "no idle on the ghost's chain");
    }
}
