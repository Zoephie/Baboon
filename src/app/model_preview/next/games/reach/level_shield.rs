//! Reach level objects' started effects' `shit` (shield impact) parts and
//! their own `render always` shields in the scene (REACH-SHIELDCAMO): which
//! parts started, their ages and points, and the camo amounts the `cmoe`
//! parts leave are the engine's (`blam_sim::effects::cheap_attachments_reach`).
//! Each shield is a mesh of the object's parts that take a shield
//! (`ReachObjectMeshes::shield_source`) drawn by the object view's shield
//! material on its level source (`object_shield::ReachShieldMaterial::
//! level_effect`), in the transparents stage (the frame's far-to-near
//! list), placed as the object is.

use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use super::object_shield::{EffectShieldSource, ReachShieldMaterial, shield_mesh};
use super::objects::ReachObjectMeshes;
use blam_sim::effects::cheap_attachments_reach::{EffectShieldPart, always_shield, effect_shield_parts};
use blam_sim::objects::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::effects::effect_scenery::object_group_tag;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, region_mask};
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
use crate::core::source::TagSource;

/// The level shields' instances: the central [`DrawableTags::SHIELD`],
/// which the level's transparents stage selects (`level_frame::TRANSPARENTS_SELECT`).
pub const LEVEL_SHIELD_TAGS: DrawableTags = DrawableTags::SHIELD;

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
    entry: blam_render::render_methods::render_method_submit::EntryName,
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
            match blam_sim::render::render_shield_reach::read_reach_shield_at(&reader, &part.path) {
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
            let shape = match builder.shield_source(scene, model, &region_mask(object), object.pose.as_deref()) {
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
                fade: FadeRange::of_object(object.fade),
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
        use crate::app::model_preview::next::games::halo3::objects::halo3_level_objects;
        use blam_sim::objects::object_placement::Halo3ObjectInputs;
        use blam_sim::objects::object_placement::{CreationOptions, ObjectType, objects_create_from_scenario};
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let options = CreationOptions::default();
        let mut level = level_load(&provider, scenario, None, &options).expect("the level loads");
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
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &provider);
        let added: Vec<usize> = (0..objects.objects.len())
            .filter(|&index| objects.definition_of(index).is_some_and(|definition| placed.iter().any(|(_, _, path)| definition.tag.path.eq_ignore_ascii_case(path))))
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
        use blam_sim::render::render_view::DepthConvention;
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
        use blam_sim::render::render_view::DepthConvention;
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
        let drawn = builder.build(&mut scene, model, &region_mask(object));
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
        let overshield = blam_sim::render::render_shield_reach::read_reach_shield_at(&reader, "fx\\shield_impacts\\generator_x_large").expect("the generator's overshield");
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
        use blam_sim::effects::cheap_attachments_reach::CamoEffect;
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
