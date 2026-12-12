//! Reach level objects' started effects' `shit` (shield impact) and `cmoe`
//! (camo effect) parts (REACH-SHIELDCAMO), as `effects_submit_cheap_attachments`
//! (the 360's 0x82EA9570) submits them each frame: for each live effect on
//! an object, each running event (event flags bit 0 set, bit 1 clear), each
//! part with a type and a location:
//!
//! - **`shit`**: at the part's location's first instance,
//!   `c_render_shield::add_effect_object_to_transparency_list` (0x82790A40)
//!   with the object, the shield tag and the event's age over its
//!   duration. It refuses a shield flagged `dont render third person`
//!   (`s_shield_parameters::get`, flag 8), keeps the effect object
//!   (`add_effect_object`, 0x827839C0: visibility, object, tag, age and
//!   point) and adds it to the transparency list at the object's bounding
//!   sphere. `render_effect_object_callback` (0x82790CC8) then draws the
//!   object's shield parts as the object's own shield draws them
//!   (`render_object_internal`, 0x82790E30), with recent and current damage
//!   1, vitality 1, `event_time` the age, and a hit at the point
//!   (`ShieldSettings::effect_state`, `effect_impact`). Here each is a mesh
//!   of the object's parts that take a shield
//!   (`ReachObjectMeshes::shield_source`) drawn by the object view's shield
//!   material on its level source (`object_shield::ReachShieldMaterial::
//!   level_effect`), in the transparents stage (the frame's far-to-near
//!   list), placed as the object is.
//! - **`cmoe`**: `s_camo_effect_definition::evaluate` (0x833B1170) reads
//!   the camo's two functions (`Active Camo Amount` at +4, `Shadow Amount`
//!   at +32) at the event's age, each `(int)(v · 255 + 0.5)`, and the walk
//!   adds them to the object's render visibility bytes +80 (the camo amount
//!   `c_render_active_camo::render_object_callback` draws by) and +124,
//!   clamped to 0..255; with the camo's flag 0 (`also apply to object
//!   children`) the object's children take them too ([`level_camo`]).
//!
//! An effect starts while its attachment's primary scale is unset or on,
//! and an event effect waits on its event, which a level at rest never
//! sends (`attached_lights::effect_cheap_lights`' rules); the event's age
//! is read at the level's still moment (`OBJECT_FUNCTION_TIME`).

use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use super::object_shield::{EffectShieldSource, ReachShieldMaterial, shield_mesh};
use super::objects::ReachObjectMeshes;
use crate::app::model_preview::common::named_function::NamedFunction;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::effects::scenery::object_group_tag;
use crate::app::model_preview::next::games::halo3::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects;
use crate::app::model_preview::next::scene::{DrawableTags, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId, Scene};
use crate::core::source::TagSource;

/// The `shit` part group.
const SHIELD_GROUP: u32 = u32::from_be_bytes(*b"shit");
/// The `cmoe` part group.
const CAMO_GROUP: u32 = u32::from_be_bytes(*b"cmoe");

/// The level shields' instances: the central [`DrawableTags::SHIELD`],
/// which the level's transparents stage selects (`level_frame::TRANSPARENTS_SELECT`).
pub const LEVEL_SHIELD_TAGS: DrawableTags = DrawableTags::SHIELD;

/// One started effect's `shit` part on a level object.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectShieldPart {
    /// The object's index in [`Halo3LevelObjects::objects`].
    pub object: usize,
    /// The `shield_impact` tag.
    pub path: String,
    /// The event's age over its duration.
    pub age: f32,
    /// The part's location's first instance, in the world.
    pub point: [f32; 3],
}

/// The `shit` parts object `index`'s started effects submit at rest
/// (module doc): each with its event's age and the first instance of its
/// location (`effect_location_get_next_instance` once), placed as the
/// part places it.
pub(in crate::app::model_preview) fn effect_shield_parts(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile, reader: &TagReader) -> Vec<EffectShieldPart> {
    use crate::app::model_preview::effects::{part_frame, read_part_placement};
    use crate::app::model_preview::functions::object_value;
    use super::attached_lights::{effect_markers, world_frame};
    let markers = effect_markers(objects, index, tag, reader);
    let mut out = Vec::new();
    crate::app::model_preview::effects::for_each_attached_part(reader, tag, |part| {
        if part.group != SHIELD_GROUP || part.effect.once || !started(objects, index, &part.effect.scale_by, object_value) {
            return;
        }
        let Some(age) = part.times.age(part.event, OBJECT_FUNCTION_TIME) else { return };
        let Some(marker) = part.effect.locations(&markers, &part.marker, &world_frame).into_iter().next() else { return };
        let (place, node) = world_frame(&marker);
        let (place, _, _) = part.placed(place, node);
        let (offset, yaw, pitch) = read_part_placement(part.part);
        let place = part_frame(&place, offset, yaw, pitch);
        out.push(EffectShieldPart { object: index, path: part.path.clone(), age, point: place.position });
    });
    out
}

/// The object's own third-person shield (`gen3::shield::shield_impact_path`
/// of its model) where it is flagged `render always`:
/// `object_get_active_shield_render_parameters` (MCC `haloreach.dll`
/// 0x18049DFE4, called by `get_object_values` 0x18024B2F4 when the model's
/// runtime flag 0x400 `model can have shield impact effect` is set; the
/// 360's 0x82B96818 and 0x830701B8 for names) returns it with no shield
/// damage taken only then. Its walk stops at the last section that is live
/// (vitality, a `rendering` element, a shield material, not disabled and
/// health above 0: a `starts inactive` section is disabled by
/// `object_initialize_damage_sections`): that section's third-person
/// parameters or nothing, never an earlier section's.
fn always_shield(reader: &TagReader, tag: &blam_tags::TagFile) -> Option<(Arc<crate::app::model_preview::reach::shield::ReachShield>, String)> {
    let model = crate::app::model_preview::common::fields::object_block(tag, "model")?.read_tag_ref_path("model").filter(|path| !path.is_empty())?;
    let model = reader.load(&model, "model", *b"hlmt").ok()?;
    let path = crate::app::model_preview::gen3::shield::shield_impact_path(&model)?;
    let shield = crate::app::model_preview::reach::shield::read_reach_shield_at(reader, &path)?;
    shield.settings.showing(0.0).then_some((shield, path))
}

/// Whether an attachment's effect scaled by `scale` has started on object
/// `index` at rest: unset, or on.
fn started(objects: &Halo3LevelObjects, index: usize, scale: &str, value: impl Fn(Option<&FunctionValues>, &str) -> f32) -> bool {
    if scale.is_empty() {
        return true;
    }
    let values = objects.function_values_at_rest(index, &[scale.to_owned()], OBJECT_FUNCTION_TIME);
    value(Some(&values), scale) > 0.0
}

/// The level's effect shields: their materials, the exposure they read,
/// their instances and what was left out.
pub struct ReachLevelShields {
    pub materials: Vec<Arc<ReachShieldMaterial>>,
    /// The exposure every shield reads (stops, `f32` bits), which the view
    /// sets.
    pub stops: Arc<AtomicU32>,
    pub instances: std::ops::Range<u32>,
    /// The shields' passes, for the frame to register.
    pub shaders: Vec<ShaderStage>,
    pub notes: Vec<String>,
}

/// Every level object's started effects' shields into `scene` (module doc):
/// a mesh of the object's shield parts, the shield's material at the
/// part's age and point, an instance at the object's placement. `entry` is
/// the stage entry the shields answer (the transparents').
pub(in crate::app::model_preview) fn place_level_shields(
    scene: &mut Scene,
    objects: &Halo3LevelObjects,
    builder: &mut ReachObjectMeshes<'_>,
    source: &TagSource,
    entry: crate::app::model_preview::next::scene::EntryName,
) -> ReachLevelShields {
    let reader = TagReader::new(source);
    let stops = Arc::new(AtomicU32::new(0.0f32.to_bits()));
    let first = scene.instances.len() as u32;
    let mut out = ReachLevelShields { materials: Vec::new(), stops: Arc::clone(&stops), instances: first..first, shaders: Vec::new(), notes: Vec::new() };
    let mut jobs = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        // Its started effects' shields, then its own where it renders
        // always (`EffectShieldSource::own`).
        let mut shields = Vec::new();
        for part in effect_shield_parts(objects, index, &tag, &reader) {
            match crate::app::model_preview::reach::shield::read_reach_shield_at(&reader, &part.path) {
                Some(shield) => shields.push((shield, part.path, part.age, part.point, false)),
                None => out.notes.push(format!("{}: did not read", part.path)),
            }
        }
        if let Some((shield, path)) = always_shield(&reader, &tag) {
            shields.push((shield, path, 0.0, object.sphere.center, true));
        }
        jobs.extend(shields.into_iter().map(|(shield, path, age, point, own)| (index, shield, path, age, point, own)));
    }
    // The effects' shields first, the objects' own after them.
    jobs.sort_by_key(|job| job.5);
    for (index, shield, path, age, point, own) in jobs {
        let object = &objects.objects[index];
        let Some(model) = object.model.and_then(|model| objects.models.get(model as usize)) else {
            out.notes.push(format!("object {index}: a shield on an object with no model"));
            continue;
        };
        {
            let part = EffectShieldPart { object: index, path, age, point };
            // `add_effect_object_to_transparency_list`: flag 8 submits
            // nothing; an object's own reads its third-person shield, which
            // the same flag cannot refuse there.
            if !own && !shield.settings.shows_third_person() {
                out.notes.push(format!("{}: dont render third person", part.path));
                continue;
            }
            let shape = match builder.shield_source(scene, model, &object.regions, object.pose.as_deref()) {
                Ok(shape) if !shape.parts.is_empty() => shape,
                Ok(_) => {
                    out.notes.push(format!("{}: no part of {} takes a shield", part.path, model.render_model));
                    continue;
                }
                Err(why) => {
                    out.notes.push(format!("{}: {why}", model.render_model));
                    continue;
                }
            };
            let values = objects.function_values_at_rest(index, &[], OBJECT_FUNCTION_TIME);
            let effect = EffectShieldSource { age: part.age, point: part.point, values, stops: Arc::clone(&stops), own };
            let (shaders, depth) = builder.shaders();
            let material = match ReachShieldMaterial::level_effect(shield, shaders, depth, entry, effect) {
                Ok(material) => material,
                Err(why) => {
                    out.notes.push(format!("{}: the shield pass does not translate: {why}", part.path));
                    continue;
                }
            };
            let id = MaterialId(scene.materials.len() as u32);
            let mesh_parts = shape.parts.iter().map(|&(index_start, index_count)| MeshPart { index_start, index_count, material: id, kind: PartKind::Transparent, sort: None }).collect();
            let (vertices, indices, mesh_parts, maps) = match shield_mesh(&shape.vertices, &shape.indices, mesh_parts, material.node_slots()) {
                Ok(made) => made,
                Err(why) => {
                    out.notes.push(format!("{}: the shield's vertices: {why}", part.path));
                    continue;
                }
            };
            let material = Arc::new(material.with_maps(maps));
            for stage in material.shader_stages() {
                if !out.shaders.iter().any(|known| known.id() == stage.id()) {
                    out.shaders.push(stage);
                }
            }
            scene.materials.push(MaterialEntry { passes: material.clone() });
            scene.meshes.push(MeshEntry {
                desc: MeshDesc {
                    layout: super::materials::reach_skinned_layout(),
                    vertices: Arc::from(vertices),
                    indices: Arc::from(indices),
                    parts: mesh_parts,
                    streams: Vec::new(),
                    bounds: shape.bounds,
                },
            });
            scene.instances.push(Instance {
                mesh: MeshId(scene.meshes.len() as u32 - 1),
                transform: object.transform,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: object.fade,
                cluster: object.cluster,
                tags: LEVEL_SHIELD_TAGS,
                pick: PickId::NONE,
            });
            let what = if own { "own, render always" } else { "effect" };
            out.notes.push(format!("{} ({what}) on object {index} ({}): age {:.3}, at {:?}", part.path, model.render_model, part.age, part.point));
            out.materials.push(material);
        }
    }
    out.instances = first..scene.instances.len() as u32;
    out
}

/// A `camo` tag (`s_camo_effect_definition`): its flags' `also apply to
/// object children` and its two functions.
#[derive(Debug, Clone)]
pub struct CamoEffect {
    pub children: bool,
    active: Option<NamedFunction>,
    shadow: Option<NamedFunction>,
}

/// What an unnamed camo function input reads (`eval_string_id`'s default,
/// `flt_854B0430`): 0 in the 360 build (REACH-FX-AUDIT's read). Every kit
/// camo names `event_time`.
const CAMO_UNNAMED_INPUT: f32 = 0.0;

impl CamoEffect {
    pub(in crate::app::model_preview) fn read(reader: &TagReader, path: &str) -> Option<Self> {
        let tag = reader.load(path, "camo", *b"cmoe").ok()?;
        let root = tag.root();
        Some(Self {
            children: crate::app::model_preview::common::fields::has_flag(root, "Flags", "also apply to object children"),
            active: NamedFunction::read(root, "Active Camo Amount"),
            shadow: NamedFunction::read(root, "Shadow Amount"),
        })
    }

    /// `s_camo_effect_definition::evaluate` at the event's `age` (and the
    /// render `time`), the object's functions `values`: the camo and shadow
    /// amounts, each `(int)(v · 255 + 0.5)`. `s_camo_function_state::
    /// eval_string_id` (0x833B12D8) reads its state's `time` and `age` for
    /// two names (string ids 438 and 1194), else the object's function
    /// (`object_get_function_value_simple`), the caller's value for none;
    /// the range unnamed is a fresh random number.
    pub fn evaluate(&self, age: f32, time: f32, values: Option<&FunctionValues>) -> (i32, i32) {
        let lookup = |name: &str, default: f32| -> f32 {
            match name {
                "" => default,
                // [inferred] string id 1194 is `event_time` (state +8, the
                // age), as every kit camo reads it; 438 the render time.
                "event_time" => age,
                "render_time" => time,
                other => crate::app::model_preview::functions::object_value(values, other),
            }
        };
        let scalar = |function: &Option<NamedFunction>, salt: u32| -> f32 {
            function.as_ref().map_or(0.0, |function| {
                let input = lookup(&function.input, CAMO_UNNAMED_INPUT);
                let range = lookup(&function.range, crate::app::model_preview::common::random::hashed_real(time, salt));
                function.function.evaluate(input, range)
            })
        };
        let byte = |value: f32| (value * 255.0 + 0.5) as i32;
        (byte(scalar(&self.active, 0)), byte(scalar(&self.shadow, 1)))
    }
}

/// What the camo parts leave in each object's render visibility: the camo
/// amount (+80) and the shadow byte (+124), by object index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LevelCamo {
    pub by_object: std::collections::BTreeMap<usize, (u8, u8)>,
}

impl LevelCamo {
    /// The walk's accumulation for one `cmoe` part on object `index`
    /// (`effects_submit_cheap_attachments`' `cmoe` case): nothing when both
    /// amounts are 0; else the object (and, with `children`, every object
    /// under it) adds them to its bytes, clamped to 0..255.
    pub fn add(&mut self, objects: &[Option<u32>], index: usize, amounts: (i32, i32), children: bool) {
        if amounts == (0, 0) {
            return;
        }
        let mut stack = vec![index];
        while let Some(at) = stack.pop() {
            let (camo, shadow) = self.by_object.entry(at).or_default();
            *camo = (i32::from(*camo) + amounts.0).clamp(0, 255) as u8;
            *shadow = (i32::from(*shadow) + amounts.1).clamp(0, 255) as u8;
            if children {
                stack.extend(objects.iter().enumerate().filter(|(_, parent)| **parent == Some(at as u32)).map(|(child, _)| child));
            }
        }
    }
}

/// The camo amounts the level objects' started effects' `cmoe` parts leave
/// at rest (module doc). [`LevelCamo`] only: Reach's level frame draws no
/// active camo pass yet (no kit level starts one at rest).
pub(in crate::app::model_preview) fn level_camo(objects: &Halo3LevelObjects, source: &TagSource) -> LevelCamo {
    use crate::app::model_preview::functions::object_value;
    let reader = TagReader::new(source);
    let parents: Vec<Option<u32>> = objects.objects.iter().map(|object| object.parent).collect();
    let mut out = LevelCamo::default();
    for index in 0..objects.objects.len() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        let mut found = Vec::new();
        crate::app::model_preview::effects::for_each_attached_part(&reader, &tag, |part| {
            if part.group != CAMO_GROUP || part.effect.once || !started(objects, index, &part.effect.scale_by, object_value) {
                return;
            }
            if let Some(age) = part.times.age(part.event, OBJECT_FUNCTION_TIME) {
                found.push((part.path.clone(), age));
            }
        });
        for (path, age) in found {
            let Some(camo) = CamoEffect::read(&reader, &path) else { continue };
            let values = objects.function_values_at_rest(index, &[], OBJECT_FUNCTION_TIME);
            out.add(&parents, index, camo.evaluate(age, OBJECT_FUNCTION_TIME, Some(&values)), camo.children);
        }
    }
    out
}

#[cfg(test)]
pub(in crate::app::model_preview) mod tests {
    use super::*;

    /// A kit level's objects with `placed` (group, tag path) added as the
    /// scenario view adds an element: a new placement in the document (here
    /// a copy of the level's first created scenery placement, unnamed and
    /// unparented, at its spot, retyped), then the reload's
    /// `objects_create_from_scenario` over it and the level's objects
    /// (`attached_lights::tests::kit_objects_with`'s path). Also the
    /// objects' indices of the added definitions.
    pub(in crate::app::model_preview) fn kit_objects_placing(
        game: blam_tags::game::GameId,
        scenario: &str,
        placed: &[(blam_sim::objects::object_placement::ObjectType, &str, &str)],
    ) -> Option<(Halo3LevelObjects, TagSource, Vec<usize>)> {
        use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, halo3_level_objects};
        use blam_sim::objects::object_placement::{CreationOptions, ObjectType, objects_create_from_scenario};
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let options = CreationOptions::default();
        let mut level = level_load(&mut provider, scenario, None, &options).expect("the level loads");
        let template = level
            .objects
            .iter()
            .map(|created| &level.scenario.placements[created.placement as usize])
            .find(|placement| placement.kind == ObjectType::Scenery && placement.parent.is_none())
            .cloned()
            .expect("a created scenery placement");
        for &(kind, group, path) in placed {
            let mut placement = template.clone();
            placement.kind = kind;
            placement.definition = Some(blam_sim::tag_files::TagRef { group: group.to_owned(), path: path.to_owned() });
            placement.name = None;
            placement.variant = None;
            placement.change_colors = None;
            placement.device = None;
            placement.bounds = None;
            level.scenario.placements.push(placement);
        }
        level.objects = objects_create_from_scenario(&level.scenario, level.active, &options, &level.collision);
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let added: Vec<usize> = (0..objects.objects.len())
            .filter(|&index| objects.definition_of(index).is_some_and(|definition| placed.iter().any(|(_, _, path)| definition.tag.path.eq_ignore_ascii_case(*path))))
            .collect();
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        Some((objects, source, added))
    }

    /// With the Reach kit, through the scenario view's add path
    /// ([`kit_objects_placing`]): a placed drop shield bubble
    /// (`drop_shield_shield`, its own shield `render always`) draws its
    /// shield, a mesh of its parts that take one at the object's placement,
    /// in the transparents. Control: the same level without it draws no
    /// own shield (its objects have none at rest).
    #[test]
    fn a_placed_drop_shield_draws_its_shield() {
        use crate::app::model_preview::next::camera::projection::DepthConvention;
        use blam_sim::objects::object_placement::ObjectType;
        let bubble = "objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield";
        let Some((objects, source, added)) = kit_objects_placing(blam_tags::game::GameId::HaloReach, "levels\\multi\\35_island\\35_island", &[(ObjectType::Equipment, "equipment", bubble)]) else { return };
        assert_eq!(added.len(), 1, "the placed bubble is created");
        let place = |objects: &Halo3LevelObjects| {
            let mut shaders = super::super::shaders::ReachShaders::new(&source);
            let mut scene = Scene::default();
            let mut builder = ReachObjectMeshes::new(&source, &mut shaders, DepthConvention::Direct);
            let shields = place_level_shields(&mut scene, objects, &mut builder, &source, super::super::level_frame::TRANSPARENT);
            (scene, shields)
        };
        let (scene, shields) = place(&objects);
        eprintln!("NOTE placed bubble: {:?}", shields.notes);
        let own: Vec<_> = shields.notes.iter().filter(|note| note.contains("(own, render always)")).collect();
        assert_eq!(own.len(), 1, "{:?}", shields.notes);
        assert!(own[0].contains(&format!("on object {} ", added[0])), "{own:?}");
        let instance = &scene.instances[shields.instances.start as usize];
        assert_eq!((instance.tags, instance.transform), (LEVEL_SHIELD_TAGS, objects.objects[added[0]].transform));
        assert!(!scene.meshes[instance.mesh.0 as usize].desc.parts.is_empty());
        let Some((plain, _)) = super::super::attached_lights::tests::kit_objects(blam_tags::game::GameId::HaloReach, "levels\\multi\\35_island\\35_island") else { return };
        let (_, none) = place(&plain);
        assert!(!none.notes.iter().any(|note| note.contains("(own, render always)")), "control: {:?}", none.notes);
    }

    /// The walk adds each amount to the bytes and clamps at 255 (and 0 for a
    /// negative one); a part whose amounts are both 0 changes nothing;
    /// `children` reaches every object under the effect's, and without it
    /// only the effect's own (the control).
    #[test]
    fn camo_amounts_accumulate_clamped_down_the_children() {
        // 0 ← 1 ← 2, and 3 alone.
        let parents = [None, Some(0), Some(1), None];
        let mut camo = LevelCamo::default();
        camo.add(&parents, 0, (200, 10), true);
        camo.add(&parents, 0, (100, -20), true);
        assert_eq!(camo.by_object.get(&2), Some(&(255, 0)), "clamped at both ends, down to the grandchild");
        assert_eq!(camo.by_object.get(&3), None, "not a child");
        let mut own = LevelCamo::default();
        own.add(&parents, 0, (200, 10), false);
        assert_eq!(own.by_object.keys().copied().collect::<Vec<_>>(), vec![0], "control: no children without the flag");
        own.add(&parents, 3, (0, 0), true);
        assert_eq!(own.by_object.get(&3), None, "both 0: nothing");
    }

    /// With `BLAM_TEST_HREK`, Sapien's `not automatically` option on: m52
    /// starts its club hologram's
    /// `m52_club_holo_shield1` at rest (the kit's only `shit` part at rest),
    /// at the hologram's `root` (its origin, the location's first
    /// instance), its event running; the shield draws on the hologram's
    /// parts that take a shield, a mesh of its own at the object's
    /// placement, in the transparents (the shield tag). Control: the
    /// hologram's other materials are `never render for shields`, so the
    /// shield's parts are fewer than the parts the object draws.
    #[test]
    fn kit_m52_club_hologram_starts_its_effect_shield() {
        use crate::app::model_preview::next::camera::projection::DepthConvention;
        // The hologram (scenery[5]) is `not automatically` created: m52's
        // script makes it with its folder (`object_create_folder
        // building_b_scenery`), so it stands only under Sapien's option.
        let options = blam_sim::objects::object_placement::CreationOptions { not_automatically: true, ..Default::default() };
        let Some((objects, source)) = super::super::attached_lights::tests::kit_objects_with(blam_tags::game::GameId::HaloReach, "levels\\solo\\m52\\m52", None, &options) else { return };
        // Control: at load (the option off) the game makes no hologram.
        let Some((at_load, _)) = super::super::attached_lights::tests::kit_objects(blam_tags::game::GameId::HaloReach, "levels\\solo\\m52\\m52") else { return };
        let holograms = |o: &crate::app::model_preview::next::games::halo3::objects::Halo3LevelObjects| (0..o.objects.len()).filter(|&i| o.definition_of(i).is_some_and(|d| d.tag.path.ends_with("m52_club_hologram"))).count();
        assert_eq!(holograms(&at_load), 0, "control: the hologram is not created at load");
        assert!(holograms(&objects) > 0, "the option creates the scripted hologram");
        let reader = TagReader::new(&source);
        let mut found = Vec::new();
        for index in 0..objects.objects.len() {
            let Some(definition) = objects.definition_of(index) else { continue };
            let Some(group) = object_group_tag(&definition.tag.group) else { continue };
            let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
            found.extend(effect_shield_parts(&objects, index, &tag, &reader));
        }
        eprintln!("NOTE m52 effect shields: {found:?}");
        assert!(!found.is_empty(), "the club hologram starts its shield");
        for part in &found {
            let definition = objects.definition_of(part.object).expect("a definition");
            assert!(definition.tag.path.ends_with("m52_club_hologram"), "{}", definition.tag.path);
            assert!(part.path.ends_with("m52_club_holo_shield1"), "{}", part.path);
            assert!((0.0..=1.0).contains(&part.age), "{}", part.age);
            let object = &objects.objects[part.object];
            let origin = [object.transform[9], object.transform[10], object.transform[11]];
            let away = (0..3).map(|k| (part.point[k] - origin[k]).powi(2)).sum::<f32>().sqrt();
            assert!(away <= object.sphere.radius.max(1.0), "at its root: {away} from the origin");
        }
        let mut shaders = super::super::shaders::ReachShaders::new(&source);
        let mut scene = Scene::default();
        let mut builder = ReachObjectMeshes::new(&source, &mut shaders, DepthConvention::Direct);
        let shields = place_level_shields(&mut scene, &objects, &mut builder, &source, super::super::level_frame::TRANSPARENT);
        eprintln!("NOTE m52 shields: {:?}", shields.notes);
        // The effects' shields come first; any object's own (render
        // always) after them.
        let effects = shields.notes.iter().filter(|note| note.contains("(effect) on object")).count();
        assert_eq!(effects, found.len(), "{:?}", shields.notes);
        assert_eq!(shields.instances.len(), shields.materials.len());
        let object = &objects.objects[found[0].object];
        let model = &objects.models[object.model.expect("a model") as usize];
        let shield = &scene.instances[shields.instances.start as usize];
        assert_eq!((shield.tags, shield.transform), (LEVEL_SHIELD_TAGS, object.transform));
        assert!(super::super::level_frame::TRANSPARENTS_SELECT.intersects(LEVEL_SHIELD_TAGS));
        let shield_parts = scene.meshes[shield.mesh.0 as usize].desc.parts.len();
        let drawn = builder.build(&mut scene, model, &object.regions);
        let all_parts: usize = drawn.iter().map(|(mesh, _)| scene.meshes[mesh.0 as usize].desc.parts.len()).sum();
        eprintln!("NOTE the club hologram: {shield_parts} shield parts of {all_parts}; glows at rest {}", shields.materials[0].level_effect_glows(OBJECT_FUNCTION_TIME));
        assert!(shield_parts > 0 && shield_parts < all_parts, "control: {shield_parts} of {all_parts}");
    }

    /// With the Reach kit: the drop shield's bubble (`drop_shield_shield`,
    /// its live `base_shield` section's `fx\shield_impacts\drop_shield`,
    /// `render always`) shows its own third-person shield with no damage
    /// taken. Controls, as MCC's `object_get_active_shield_render_parameters`
    /// (0x18049DFE4) walks: `generator_x_large`'s render-always shield
    /// (`fx\shield_impacts\generator_x_large`) sits on its `overshield`
    /// section, which `starts inactive`, and the walk stops at the live
    /// `shield` section before it, whose rendering names no third-person
    /// parameters: no shield at rest. The spartan's (`spartan_3p`) shows only
    /// from damage.
    #[test]
    fn a_render_always_shield_shows_on_its_object_at_rest() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else {
            eprintln!("a_render_always_shield_shows_on_its_object_at_rest: kit skipped (no Reach kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let bubble = reader.load("objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield", "equipment", *b"eqip").expect("the drop shield's bubble");
        let (shield, path) = always_shield(&reader, &bubble).expect("the bubble's shield renders always");
        assert_eq!(path, "fx\\shield_impacts\\drop_shield");
        assert!(shield.settings.showing(0.0));
        let generator = reader.load("objects\\props\\human\\unsc\\generator_x_large\\generator_x_large", "device_machine", *b"mach").expect("the generator");
        let overshield = crate::app::model_preview::reach::shield::read_reach_shield_at(&reader, "fx\\shield_impacts\\generator_x_large").expect("the generator's overshield");
        assert!(overshield.settings.showing(0.0), "control: the overshield's tag renders always");
        assert!(always_shield(&reader, &generator).is_none(), "control: its section starts inactive; the live one has no third-person shield");
        let spartan = reader.load("objects\\characters\\spartans\\spartans", "biped", *b"bipd").expect("the spartan");
        assert!(always_shield(&reader, &spartan).is_none(), "control: the spartan's shield shows only from damage");
    }

    /// With the Reach kit: every kit camo reads `event_time`, so the amount
    /// follows the event's age: `object_spawn_bipeds` reads differently at
    /// the event's start and end (the control: were `event_time` not the
    /// age, every age would read the same). The flag reads `also apply to
    /// object children` (bipeds 1, weapons 0).
    #[test]
    fn the_kits_spawn_camo_follows_the_events_age() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else {
            eprintln!("the_kits_spawn_camo_follows_the_events_age: kit skipped (no Reach kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let bipeds = CamoEffect::read(&reader, "fx\\fx_library\\object_spawn\\object_spawn_bipeds").expect("the bipeds' camo");
        let weapons = CamoEffect::read(&reader, "fx\\fx_library\\object_spawn\\object_spawn_weapons").expect("the weapons' camo");
        assert!(bipeds.children && !weapons.children, "Flags 1 and 0");
        assert_eq!(bipeds.active.as_ref().map(|function| function.input.as_str()), Some("event_time"));
        let seen: Vec<(i32, i32)> = [0.0f32, 0.5, 1.0].iter().map(|&age| bipeds.evaluate(age, 7.0, None)).collect();
        eprintln!("NOTE object_spawn_bipeds (camo, shadow) at ages 0, 0.5, 1: {seen:?}");
        // An amount is `(int)(v·255 + 0.5)` of the function's value, signed:
        // the byte it adds to clamps (`LevelCamo::add`), not the amount.
        assert!(seen.iter().all(|&(camo, shadow)| (-255..=255).contains(&camo) && (-255..=255).contains(&shadow)), "{seen:?}");
        assert_ne!(seen[0].0, seen[2].0, "the age moves the camo amount: {seen:?}");
    }
}
