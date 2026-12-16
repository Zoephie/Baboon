//! Kit tests of `blam_render::render::render_objects` that read through Baboon's preview (its harness, load and state); the code moved
//! to blam-render and these stay here.

/// Stored placement poses (`stored_poses`).
#[cfg(test)]
mod stored_pose_tests {
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_sim::models::models::RenderModelVertex;
    #[allow(unused_imports)]
    use blam_sim::objects::object_definitions::Halo3ObjectModel;
    #[allow(unused_imports)]
    use blam_tags_definitions::runtime::TagReference;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::Arc;
    use blam_render::render::render_objects::*;
    
    
    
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
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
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
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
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
                    layout: blam_render::rasterizer::rasterizer_vertex_definitions::skinned_layout(),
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
        use blam_tags::text::TagNameIndex;
        use crate::core::format::TagNameIndexExt as _;
        use blam_tags::tag_file_backends::TagSource;
        use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestFrame, Halo2RestPose};
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("objects/characters/marine/marine.biped");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let source = TagSource::LooseFolder { root: tags, game: Some(GameId::Halo3), definitions_root: definitions.clone() };
        let names = TagNameIndex::load_game(&definitions, GameId::Halo3).expect("tag names");
        let marine = TagReference { group: Some(u32::from_be_bytes(*b"bipd")), path: "objects\\characters\\marine\\marine".into() };
        let rows = dead_rest_rows(&crate::app::model_preview::load::render_host::render_host(), &source, &names, &marine, &halo3_dead_rest_clip()).unwrap_or_else(|why| panic!("the marine keeps its default pose: {why}"));
        assert!(rows.len() >= 3 && rows.len().is_multiple_of(3), "{} rows", rows.len());
        let moved = rows.iter().enumerate().any(|(i, row)| (0..4).any(|c| (row[c] - if c == i % 3 { 1.0 } else { 0.0 }).abs() > 0.05));
        assert!(moved, "the idle frame is not the default pose");
        let nothing = Halo2RestPose {
            clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "no_such_action" },
            frame: Halo2RestFrame::First,
        };
        assert!(dead_rest_rows(&crate::app::model_preview::load::render_host::render_host(), &source, &names, &marine, &nothing).is_err(), "an action the graph lacks");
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
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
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
