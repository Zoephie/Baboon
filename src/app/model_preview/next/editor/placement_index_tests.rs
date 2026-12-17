//! Kit gates of the engine's placement index
//! (`blam_render::render::render_picking_placements`): they load levels through
//! Baboon's test kits, so they stay here.

/// A gate level per game: an object instance picked by a ray resolves to
/// a subject whose placement position lies at the instance's box, and
/// every root object's pick names its own placement (no two share one);
/// a structure hit resolves to none (the control). Halo 3: the replayed
/// rule equals the rig's own list.
mod kits {
    use std::collections::HashMap;

    use blam_render::render::render_picking::PickHit;
    use blam_render::render::render_picking_placements::{NOT_THE_OBJECT, PlacementIndex, halo3_list_placements, object_pick_placements};
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_picking::Picked as PickKind;
    use blam_tags::math::real_math::Aabb;
    use blam_sim::scenario::scenario_subjects::SubjectRef;
    use blam_render::main::main_game::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::render_picking::pick;
    use blam_render::render::render_structure::InstanceOrigin;
    use blam_tags::game::GameId;

    fn load(game: GameId, var: &str, scenario: &str) -> Option<std::sync::Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(var, &file);
            return None;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}")))
    }

    /// Rays at `target` from six sides, against `visible` only.
    fn pick_at(loaded: &LoadedLevel, visible: &[u32], target: [f32; 3], reach: f32) -> Option<PickHit> {
        let sides = [[0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]];
        sides.into_iter().find_map(|d: [f32; 3]| {
            let origin = std::array::from_fn(|k| target[k] - d[k] * reach);
            pick(&loaded.scene, visible, origin, d)
        })
    }

    fn distance_to_box(b: &Aabb, p: [f32; 3]) -> f32 {
        (0..3).map(|k| (b.min[k] - p[k]).max(p[k] - b.max[k]).max(0.0).powi(2)).sum::<f32>().sqrt()
    }

    fn gate(game: GameId, var: &str, scenario: &str) {
        let Some(loaded) = load(game, var, scenario) else { return };
        let index = PlacementIndex::build(&loaded.level, &loaded.scene);
        let scene = &loaded.scene.scene;
        let placements = &loaded.level.scenario.placements;
        let drawn: Vec<SubjectRef> = index.subjects().copied().filter(|s| !index.instances_of(s).is_empty()).collect();
        println!("{scenario}: {} created placements, {} with drawn instances, {} scene instances", index.len(), drawn.len(), scene.instances.len());
        assert!(!drawn.is_empty(), "{scenario}: no object drawn");

        // Picks of objects a placement made are one-to-one with
        // placements: no two share a subject (a variant child, past them,
        // names its root's on purpose).
        let direct = object_pick_placements(loaded.level.scenario.family, &loaded.level.objects, placements);
        let mut owners: HashMap<SubjectRef, u32> = HashMap::new();
        for instance in &scene.instances {
            if let PickKind::Object(i) = instance.pick.decode()
                && (i as usize) < direct.len()
                && let Some(subject) = index.subject_of_pick(instance.pick)
            {
                let owner = *owners.entry(subject).or_insert(i);
                assert_eq!(owner, i, "{scenario}: picks {owner} and {i} both name {}", subject.label());
            }
        }
        println!("{scenario}: {} subjects named by picks", owners.len());

        // Picking: a ray at each tested object's drawn box resolves to it,
        // and its placement sits at the box.
        let mut tested = 0;
        for subject in drawn.iter().take(40) {
            let p = &placements[index.placement_of(subject).expect("a placement") as usize];
            if p.parent.is_some() {
                continue; // placed at its parent's marker, not its stored position
            }
            let world = index.world_box(scene, subject).expect("a box");
            let visible: Vec<u32> = index
                .instances_of(subject)
                .iter()
                .copied()
                .filter(|&i| scene.instances[i as usize].tags.intersects(DrawableTags::OBJECT) && !scene.instances[i as usize].tags.intersects(NOT_THE_OBJECT))
                .collect();
            let Some(hit) = pick_at(&loaded, &visible, world.center(), world.radius() + 5.0) else { continue };
            assert_eq!(index.subject_of_hit(&loaded.scene, &hit), Some(*subject), "{scenario}: the hit names its own subject");
            let off = distance_to_box(&world, p.position.to_array());
            let slack = 1.0 + 0.5 * world.radius();
            assert!(off <= slack, "{scenario}: {} sits {off} from its drawn box {world:?}", subject.label());
            tested += 1;
        }
        println!("{scenario}: {tested} objects picked and resolved");
        assert!(tested > 0, "{scenario}: no object could be picked");

        // The control: structure hits (a cluster's own mesh or a placed
        // instance of the BSP's) name no subject. Halo 4's clusters can
        // hold no mesh of their own (warhouse is all instances): the
        // first twenty with geometry are tried.
        let mut structure_hits = 0;
        let has_geometry = |i: usize| !scene.meshes[scene.instances[i].mesh.0 as usize].desc.bounds.is_empty();
        for (i, origin) in loaded
            .scene
            .origins
            .iter()
            .enumerate()
            .filter(|&(i, o)| matches!(o, InstanceOrigin::Cluster { .. } | InstanceOrigin::Instance { .. }) && has_geometry(i))
            .take(20)
        {
            let instance = &scene.instances[i];
            let world = scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform);
            if let Some(hit) = pick_at(&loaded, &[i as u32], world.center(), world.radius() + 5.0) {
                assert_eq!(index.subject_of_hit(&loaded.scene, &hit), None, "{scenario}: structure {origin:?} names a subject");
                structure_hits += 1;
            }
        }
        println!("{scenario}: {structure_hits} structure hits name nothing");
        assert!(structure_hits > 0, "{scenario}: no structure hit to check");

        // Halo 3: the replayed rule agrees with the rig's own list for
        // every object a placement made.
        if let Some(rig) = loaded.scene.halo3.as_ref().and_then(|h| h.rig.as_ref()) {
            let replay = object_pick_placements(loaded.level.scenario.family, &loaded.level.objects, placements);
            let list = halo3_list_placements(&rig.objects, &loaded.level.objects);
            let placed = rig.objects.objects.iter().filter(|o| o.created != u32::MAX).count();
            assert_eq!(replay.len(), placed, "{scenario}: the replay counts the placed objects");
            assert_eq!(&list[..placed], &replay[..], "{scenario}: the replay is the rig's list");
            println!("{scenario}: replay == rig list over {placed} placed objects ({} in the list)", list.len());
        }
    }

    #[test]
    fn a10_picks_resolve_to_placements() {
        gate(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a10\\a10");
    }

    #[test]
    fn high_charity_picks_resolve_to_placements() {
        gate(GameId::Halo2, "BLAM_TEST_H2EK", "scenarios\\solo\\07a_highcharity\\07a_highcharity");
    }

    #[test]
    fn guardian_picks_resolve_to_placements() {
        gate(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\guardian\\guardian");
    }

    #[test]
    fn voi_picks_resolve_to_placements() {
        gate(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\solo\\040_voi\\040_voi");
    }

    #[test]
    fn sc100_picks_resolve_to_placements() {
        gate(GameId::Halo3Odst, "BLAM_TEST_ODSTEK", "levels\\atlas\\sc100\\sc100");
    }

    #[test]
    fn m60_picks_resolve_to_placements() {
        gate(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\solo\\m60\\m60");
    }

    #[test]
    fn warhouse_picks_resolve_to_placements() {
        gate(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\ca_warhouse\\ca_warhouse");
    }
}
