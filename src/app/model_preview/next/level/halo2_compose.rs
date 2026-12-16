//! Halo 2's level compose is blam-render's (render::views::render_player_view_halo2); its kit and GPU tests stay here, on Baboon's kit harness.

#[cfg(test)]
mod tests {
    use blam_render::render::views::render_player_view_halo2::*;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::{Arc, Mutex, OnceLock};
    #[allow(unused_imports)]
    use blam_sim::objects::object_placement::{CreatedObject, ObjectType};
    #[allow(unused_imports)]
    use blam_sim::physics::collisions::LeafLocator as _;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_constants::BspIndex;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_fog_halo2::{FogMode, Halo2FogLevel, Halo2RenderFog, gamma as fog_gamma};
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_level_assembly_halo2::Halo2LevelAssembly;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_state::Level;
    #[allow(unused_imports)]
    use blam_render::render::render_structure::InstanceOrigin;
    #[allow(unused_imports)]
    use blam_render::render::render_structure::LevelScene;
    #[allow(unused_imports)]
    use blam_render::render::render_structure::point3d;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::render::render_lights_halo2::LIGHT_RECEIVER;
    #[allow(unused_imports)]
    use blam_render::render::render_lights_halo2::receivers_in_view;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo2::H2Bloom;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo2::entries;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_fog_halo2::{PlanarFlags, RASTERIZER_FOG_PLANAR_SEPARATE_ENABLED, cluster_in_planar_fog, planar_split_instances};
    #[allow(unused_imports)]
    use blam_sim::decorators::decorators_halo2::gather_decorators;
    #[allow(unused_imports)]
    use blam_sim::objects::object_placement_halo2::{object_group_tag, placement_transform};
    #[allow(unused_imports)]
    use blam_sim::structures::structures_halo2::{H2Probe, h2_probe_sample, h2_probes_of};
    #[allow(unused_imports)]
    use blam_sim::geometry::geometry_definitions_halo2::h2_prt_lighting;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::LevelSource;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::EntryName;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::Instance;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageView;

    /// H2-HOLO: a placed object draws the variant the game makes it as,
    /// the one whose children it gets: with no name and no object default,
    /// the model's first variant even when another is called `default`; the
    /// object's default when it names one; none for a name the model lacks.
    /// The control: the preview's own pick (`default_variant_index`, which
    /// a sky still uses) takes `default` over the first.
    #[test]
    fn a_placed_object_draws_the_variant_the_game_makes() {
        use crate::app::model_preview::data::model_preview_data; // TODO(h2): unresolved home
        use blam_sim::models::models::LoadedRenderModel;
        use blam_sim::models::models::ModelVariant;
        let variant = |name: &str| ModelVariant { name: name.to_owned(), regions: Default::default(), hidden_regions: Default::default(), muted_nodes: Vec::new() };
        let mut data = model_preview_data(String::new(), String::new(), LoadedRenderModel::default(), vec![variant("first"), variant("default"), variant("chosen")]);
        assert_eq!(level_variant_index(&data, None, true), Some(0), "no name: the first variant, not `default`");
        assert_eq!(level_variant_index(&data, Some(""), true), Some(0));
        assert_eq!(level_variant_index(&data, None, false), Some(1), "the control: the preview's pick takes `default`");
        assert_eq!(level_variant_index(&data, Some("CHOSEN"), true), Some(2));
        assert_eq!(level_variant_index(&data, Some("missing"), true), None, "an unknown name is none in Halo 2");
        data.default_variant = Some("chosen".to_owned());
        assert_eq!(level_variant_index(&data, None, true), Some(2), "the object's default");
        assert_eq!(level_variant_index(&data, Some("first"), true), Some(0), "the placement's name over the object's default");
    }

    /// With `BLAM_TEST_H2EK`: zanzibar's gear machines (`big_wheel`,
    /// `flywheel`, `blades`) move their instances on the level's clock
    /// (`h2_turn_gears`): each standing where it was placed at 0 s and
    /// turned a moment on. The control: an instance no motion moves (the
    /// house gate, a door) keeps its placement.
    #[test]
    fn zanzibar_gears_turn_their_instances() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_render::render::render_picking::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\multi\\zanzibar\\zanzibar";
        let file = tags.join("scenarios/multi/zanzibar/zanzibar.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("zanzibar loads");
        let assembly = halo2_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let path_of = |instance: u32| -> String {
            let Some(Picked::Object(object)) = scene.scene.instances.get(instance as usize).map(|i| i.pick.decode()) else { return String::new() };
            let placement = &level.scenario.placements[level.objects[object as usize].placement as usize];
            placement.definition.as_ref().map_or(String::new(), |d| d.path.clone())
        };
        let turning: Vec<String> = scene.scene.moving.keys().map(|&i| path_of(i)).collect();
        assert!(turning.iter().any(|p| p.ends_with("big_wheel")), "the big wheel turns: {turning:?}");
        for (&instance, motion) in &scene.scene.moving {
            let placed = scene.scene.instances[instance as usize].transform;
            let at_rest = motion.transform_at(0.0).expect("placed");
            assert!(at_rest.iter().zip(&placed).all(|(a, b)| (a - b).abs() < 1e-3), "{} at 0 s: {at_rest:?} vs {placed:?}", path_of(instance));
            assert_ne!(motion.transform_at(1.0), Some(placed), "{} turns", path_of(instance));
        }
        let gate = (0..scene.scene.instances.len() as u32).find(|&i| path_of(i).ends_with("house_gate")).expect("the house gate is drawn");
        assert!(!scene.scene.moving.contains_key(&gate), "control: the gate does not turn");
    }

    /// H2-HOLO, the user's case: 05a BSP 0's courtyard hologram. The
    /// throne (`court_throne`, `gravity_throne_holo`, control `one`) draws
    /// only in its hologram group: its own passes under the group's entries
    /// (none under the world's, so the opaque world stages leave it out)
    /// and its model's hologram shader (`regret_holo`) on the group's last
    /// layer. The control: the projector under it (`court_gen`,
    /// `holo_gen_static`, no hologram shader) draws in the world's stages
    /// and has no group pass. The projector is also the black base: lit per
    /// vertex, its vertices carry its bucket's colours (its variant's child
    /// follows them in the preview); the control, the dynamic throne, none.
    #[test]
    fn kit_hologram_objects_draw_in_their_group() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_render::render_methods::render_method_submit::VertexKind;
        use blam_render::render::render_picking::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\solo\\05a_deltaapproach\\05a_deltaapproach";
        let file = tags.join("scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, Some(BspSelection::SingleBsp(0)), &CreationOptions::default()).expect("05a loads");
        let assembly = halo2_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let group = |name: &str| entries::HOLOGRAM_GROUP.iter().find(|(_, entry)| entry.0 == name).expect("a group entry").1;
        let colour_of = |instance: &blam_render::render::render_instance::Instance| -> f32 {
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            let stride = blam_render::render::render_structure_halo2::H2_LEVEL_STRIDE as usize;
            mesh.vertices.chunks_exact(stride).map(|v| (0..3).map(|k| f32::from_le_bytes(v[108 + 4 * k..112 + 4 * k].try_into().unwrap())).sum::<f32>()).sum()
        };
        let (mut thrones, mut projectors) = (0, 0);
        for instance in &scene.scene.instances {
            let Picked::Object(i) = instance.pick.decode() else { continue };
            // The object's own model; its dynamic lights' receiver copies
            // (`dynamic_lights`, `LIGHT_VOLUME`, the object's pick) draw
            // only the light stages and are not what is drawn in the group.
            if !instance.tags.intersects(DrawableTags::OBJECT) {
                continue;
            }
            let placement = &level.scenario.placements[level.objects[i as usize].placement as usize];
            let path = placement.definition.as_ref().map(|d| d.path.to_ascii_lowercase()).unwrap_or_default();
            let parts = &scene.scene.meshes[instance.mesh.0 as usize].desc.parts;
            let answers = |entry: EntryName| parts.iter().any(|p| scene.scene.materials[p.material.0 as usize].passes.pass(entry, VertexKind::Rigid).is_some());
            if path.ends_with("gravity_throne_holo") {
                // Which instance, and what its parts answer, for a failure
                // to name it: object, tags, mesh, each part's material passes.
                let describe = || {
                    let entries: Vec<Vec<&str>> = parts
                        .iter()
                        .map(|p| {
                            let passes = &scene.scene.materials[p.material.0 as usize].passes;
                            ["h2 hologram group hologram", "h2 hologram group texaccum", "h2 hologram group lightmap", "h2 texaccum", "h2 object lightmap", "h2 environment", "h2 hologram"]
                                .into_iter()
                                .filter(|name| {
                                    let entry = entries::HOLOGRAM_GROUP.iter().find(|(_, e)| e.0 == *name).map_or(EntryName(name), |(_, e)| *e);
                                    passes.pass(entry, VertexKind::Rigid).is_some()
                                })
                                .collect()
                        })
                        .collect();
                    format!("object {i} (placement {}), tags {:?}, mesh {:?}, {} parts answering {entries:?}", level.objects[i as usize].placement, instance.tags, instance.mesh, parts.len())
                };
                for name in ["h2 hologram group hologram", "h2 hologram group texaccum", "h2 hologram group lightmap"] {
                    assert!(answers(group(name)), "{path}: no {name} pass: {}", describe());
                }
                for world in ["h2 texaccum", "h2 object lightmap", "h2 environment", "h2 hologram"] {
                    assert!(!answers(EntryName(world)), "{path}: drawn by the world's {world}");
                }
                assert_eq!(colour_of(instance), 0.0, "{path}: a dynamic object has no bucket colour (the control)");
                thrones += 1;
            } else if path.ends_with("holo_gen_static") {
                assert!(answers(EntryName("h2 texaccum")) && answers(EntryName("h2 object lightmap")), "{path}: the control draws in the world");
                assert!(entries::HOLOGRAM_GROUP.iter().all(|(_, entry)| !answers(*entry)), "{path}: the control has a group pass");
                // The base the user saw black: lit per vertex, its bucket's
                // colours reach its vertices although its preview carries
                // its `texture_camera` variant's `holo_cam` after them.
                assert!(colour_of(instance) > 0.0, "{path}: its vertices carry no bucket colour");
                projectors += 1;
            }
        }
        assert!(thrones >= 1 && projectors >= 1, "thrones {thrones}, projectors {projectors}");
        assert!(part.counts.hologram_parts > 0);
        assert!(part.settings(&part.frame_inputs()).options.holograms, "the frame draws the groups");
        // No dynamic light lights an object in a hologram group (a light's
        // collection submits only sections of no model group,
        // `ModelLightData::in_hologram_group`): the throne's own engine
        // lights redraw no receiver of it. The control: those lights do
        // reach other objects' receivers.
        let throne = |instance: &blam_render::render::render_instance::Instance| match instance.pick.decode() {
            Picked::Object(i) => level.scenario.placements[level.objects[i as usize].placement as usize]
                .definition
                .as_ref()
                .is_some_and(|d| d.path.to_ascii_lowercase().ends_with("gravity_throne_holo")),
            _ => false,
        };
        let receivers = || scene.scene.instances.iter().filter(|instance| instance.tags.intersects(DrawableTags::LIGHT_VOLUME));
        assert_eq!(receivers().filter(|instance| throne(instance)).count(), 0, "a hologram throne lit as a receiver");
        assert!(receivers().any(|instance| matches!(instance.pick.decode(), Picked::Object(_))), "the control: some object is a light receiver");
    }

    /// F16 H2-MAT: 03a BSP 1's garage doors, scenery the lightmap lights
    /// per vertex (`scenery object info`), draw with their bucket's colours
    /// in their vertices (not the black dynamic record they sampled); the
    /// control: a dynamic object keeps its lighting record and no colours.
    #[test]
    fn kit_per_vertex_scenery_take_their_bucket() {
        use blam_sim::render::render_objects_static_lighting_halo2::Halo2ObjectLightmapMode;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo2::halo2_level_assembly;
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_render::render::render_picking::Picked;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
        if !tags.join("scenarios/solo/03a_oldmombasa/03a_oldmombasa.scenario").exists() {
            eprintln!("kit_per_vertex_scenery_take_their_bucket: kit skipped");
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, Some(BspSelection::SingleBsp(1)), &CreationOptions::default()).expect("03a loads");
        let assembly = halo2_level_assembly(&level, &provider);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: blam_tags::game::GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let data = part.instances.read().unwrap().clone();
        let colour_of = |instance: usize| -> f32 {
            let mesh = &scene.scene.meshes[scene.scene.instances[instance].mesh.0 as usize].desc;
            let stride = blam_render::render::render_structure_halo2::H2_LEVEL_STRIDE as usize;
            mesh.vertices.chunks_exact(stride).map(|v| (0..3).map(|k| f32::from_le_bytes(v[108 + 4 * k..112 + 4 * k].try_into().unwrap())).sum::<f32>()).sum()
        };
        let (mut doors, mut dynamic) = (0, 0);
        for (at, instance) in scene.scene.instances.iter().enumerate() {
            let Picked::Object(i) = instance.pick.decode() else { continue };
            let i = i as usize;
            let path = level.scenario.placements[level.objects[i].placement as usize].definition.as_ref().map(|d| d.path.to_ascii_lowercase()).unwrap_or_default();
            let mode = assembly.object_lights.get(i).map(|l| l.mode);
            if path.ends_with("garage_door") {
                assert!(matches!(mode, Some(Halo2ObjectLightmapMode::PerVertex(_))), "{path}: {mode:?}");
                assert!(colour_of(at) > 0.0, "{path} (object {i}): its vertices carry no bucket colour");
                doors += 1;
            } else if matches!(mode, Some(Halo2ObjectLightmapMode::Dynamic)) && dynamic == 0 {
                assert_eq!(colour_of(at), 0.0, "{path}: a dynamic object has no bucket colour");
                assert!(data.get(&(at as u32)).is_some_and(|d| d.lighting.is_some()), "{path}: a dynamic object keeps its record");
                dynamic += 1;
            }
        }
        assert!(doors >= 2 && dynamic == 1, "doors {doors}, dynamic {dynamic}");
    }

    /// F16 H2-MAT, the kit: 05b's lightmaps hold lighting environments
    /// with coefficients and sample points (read by `h2_probes_of`), and a
    /// PRT model lit there gets one cluster constant set per cluster; the
    /// control: an empty probe list lights nothing.
    #[test]
    fn kit_deltatowers_probes_light_the_gondola() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_deltatowers_probes_light_the_gondola: kit skipped (no Halo 2 kit)");
            return;
        };
        let tag = crate::app::export::geometry::load_referenced_tag_from_source(&source, "scenarios\\solo\\05b_deltatowers\\05b_deltatowers_bsp_01_lightmap", "scenario_structure_lightmap", *b"ltmp").expect("the lightmap reads");
        let probes = h2_probes_of(&tag.root());
        assert!(!probes.is_empty(), "no lighting environments");
        assert!(probes.iter().any(|p| p.point != [0.0; 3]), "sample points read");
        assert!(probes.iter().any(|p| p.sh[0][0] > 0.0), "coefficients read");
        let model = "scenarios\\objects\\solo\\deltatemple\\gondola\\gondola\\gondola";
        let render = crate::app::export::geometry::load_referenced_tag_from_source(&source, model, "render_model", *b"mode").expect("the render model reads");
        let parsed = blam_tags::RenderModel::from_tag(&render).expect("a render model");
        let meshes = blam_tags::RenderModel::derive_render_meshes(&render).expect("meshes");
        let prt = blam_sim::geometry::geometry_definitions_halo2::read_model_prt(&render, &parsed, &meshes).expect("the gondola has PRT data");
        let transform = placement_transform([-9.17, -188.03, 22.76], blam_tags::math::RealEulerAngles3d::default(), 1.0);
        let lit = h2_prt_lighting(&prt, &probes, &transform).expect("lit at a probe");
        assert_eq!(lit.clusters.len(), prt.clusters.len());
        assert!(lit.clusters.iter().any(|c| c[0] != 0.0 || c[1] != 0.0 || c[2] != 0.0));
        assert!(h2_prt_lighting(&prt, &[], &transform).is_none());
    }

    /// The gate's control drops exactly the structure copies.
    #[test]
    fn without_drops_the_structure_copies() {
        let visible = blam_render::render::render_visibility::VisibleSet { instances: vec![(1, 1.0), (5, 1.0), (9, 0.5)], objects: Vec::new() };
        assert_eq!(without(&visible, &(4..8)).instances, [(1, 1.0), (9, 0.5)]);
    }

    #[cfg(target_os = "macos")]
    mod gate {
        use super::*;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_constants::BspMask;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render::FrameStats;
        use blam_render::render::render::run_frame;

        const SIZE: [u32; 2] = [640, 360];

        fn draw(gpu: &blam_render::rasterizer::rasterizer::Gpu, caches: &mut ResourceCaches, part: &Halo2Part, scene: &Scene, visible: &VisibleSet, view: &View, fog: bool) -> (Vec<u8>, FrameStats) {
            draw_desc(gpu, caches, &part.frame_with(fog), scene, visible, view)
        }

        fn draw_desc(gpu: &blam_render::rasterizer::rasterizer::Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = None;
            for _ in 0..24 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        }

        fn differing(a: &[u8], b: &[u8]) -> usize {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count()
        }

        fn distinct(pixels: &[u8]) -> usize {
            pixels.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len()
        }

        /// A camera inside the level: of the first 32 structure clusters
        /// whose bounds' centre the collision puts in a cluster, the one
        /// whose portal walk (level, looking along +x) sees the most
        /// instances (a cluster centre can sit in a closet).
        fn inside(level: &Level, scene: &LevelScene) -> Option<FlyingCamera> {
            let mut best: Option<(usize, FlyingCamera)> = None;
            let mut tried = 0;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let centre = scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center();
                let point = point3d(centre);
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none() {
                    continue;
                }
                // Not inside or against an object (F16 H2-MAT): since the
                // portal walk draws the clusters' instances, 07a's best
                // count came from a centre 1.2 wu inside a scenery's box,
                // where nothing past the fog's 16 wu start is in view.
                let boxed = scene.scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::OBJECT)).any(|i| {
                    let b = scene.scene.meshes[i.mesh.0 as usize].desc.bounds.transformed(&i.transform);
                    (0..3).all(|k| centre[k] >= b.min[k] - 2.0 && centre[k] <= b.max[k] + 2.0)
                });
                if boxed {
                    continue;
                }
                let camera = FlyingCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                // The structure's and objects' instances: decorators are the
                // gather's, not the walk's.
                let decorators = scene.halo2.as_ref().map(|part| part.decorators.clone()).unwrap_or(0..0);
                let seen = visible_level(level, scene, &camera, SIZE, false, &mut state).visible.instances.iter().filter(|(i, _)| !decorators.contains(i)).count();
                if best.as_ref().is_none_or(|(most, _)| seen > *most) {
                    best = Some((seen, camera));
                }
                tried += 1;
                if tried == 32 {
                    break;
                }
            }
            best.map(|(_, camera)| camera)
        }

        /// Winding (the decal table's `cull CCW` needs the decal fans wound
        /// as the structure is): over up to 4,000 structure triangles, how
        /// many have their right-hand normal along their vertices' normals;
        /// over up to 400 decals, how many have their first triangle's
        /// right-hand normal along the front of the collision surface under
        /// it (a front-facing ray from either side). `(agree, total)` each.
        fn winding(level: &Level, assembly: &Halo2LevelAssembly) -> ((usize, usize), (usize, usize)) {
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            use blam_render::effects::decals_halo2::decal_normal;
            use blam_render::effects::decals_halo2::right_hand_normal;
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let (mut structure, mut structure_total) = (0, 0);
            'meshes: for bsp in &level.bsps {
                for mesh in &bsp.geometry.meshes {
                    for t in mesh.indices.as_chunks::<3>().0.iter().step_by(7) {
                        let v = |i: u32| mesh.vertices.get(i as usize);
                        let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) else { continue };
                        let p = |x: &blam_sim::geometry::geometry_definitions::LevelVertex| [x.position.x, x.position.y, x.position.z];
                        let Some(n) = right_hand_normal(p(a), p(b), p(c)) else { continue };
                        let average = [a.normal.i + b.normal.i + c.normal.i, a.normal.j + b.normal.j + c.normal.j, a.normal.k + b.normal.k + c.normal.k];
                        structure_total += 1;
                        structure += usize::from(dot(n, average) > 0.0);
                        if structure_total >= 4000 {
                            break 'meshes;
                        }
                    }
                }
            }
            let (mut decals, mut decal_total) = (0, 0);
            for decal in assembly.decals.iter().take(400) {
                let Some(n) = decal_normal(decal) else { continue };
                let from = |side: f32| point3d(std::array::from_fn(|k| decal.center[k] + n[k] * 0.25 * side));
                let along = |side: f32| blam_tags::math::RealVector3d { i: -n[0] * 0.5 * side, j: -n[1] * 0.5 * side, k: -n[2] * 0.5 * side };
                let mask = BspMask::single(decal.bsp);
                let hit = [1.0, -1.0].into_iter().find_map(|side| level.collision.test_vector(mask, from(side), along(side), CollisionTestFlags::front_facing()));
                let Some(hit) = hit else { continue };
                decal_total += 1;
                decals += usize::from(dot(n, [hit.normal.i, hit.normal.j, hit.normal.k]) > 0.0);
            }
            ((structure, structure_total), (decals, decal_total))
        }

        /// The gate: the level loads, assembles and composes (per-pixel
        /// lightmapped parts where `expect_per_pixel`); from a camera inside
        /// a cluster the game frame draws with no failed pipeline and no
        /// layout mismatch, a picture of many colours; the control, the same
        /// frame without Halo 2's structure copies, must change at least a
        /// twentieth of the pixels.
        fn gate_level(scenario: &str, expect_per_pixel: bool) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let built = std::time::Instant::now();
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario}: built in {:?}: {:?}", built.elapsed(), part.counts);
            for (step, time) in &part.timings {
                println!("  {step}: {time:?}");
            }
            for note in part.notes.iter().take(24) {
                println!("  note: {note}");
            }
            let counts = part.counts;
            assert!(counts.structure_instances > 0 && counts.materials > 0, "{scenario}: no structure composed");
            if expect_per_pixel {
                assert!(counts.parts_by_mode[0] > 0 && counts.lightmap_parts > 0, "{scenario}: no per-pixel lightmapped part");
            }
            let Some(camera) = inside(&level, &scene) else { panic!("{scenario}: no cluster centre inside the level") };
            println!("  camera: {:?} yaw {} pitch {}", camera.position, camera.yaw, camera.pitch);
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, visible.start, false);
            assert!(visible.start.is_some(), "{scenario}: the camera is in no cluster");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            // The structure on its own (no atmospheric or sky fog pass), then
            // the whole frame.
            let (picture, stats) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, false);
            let (fogged, _) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            let settings = part.last.lock().ok().and_then(|last| last.clone());
            println!(
                "  frame: {} visible, {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, {} frame textures, settings {settings:?}",
                visible.visible.instances.len(),
                stats.draws,
                stats.draws_waiting,
                stats.pipelines_failed,
                stats.layout_mismatches,
                stats.missing_textures,
                stats.frame_textures
            );
            for error in stats.errors.iter().take(8) {
                println!("  error: {error}");
            }
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                let path = std::path::Path::new(&dir).join(format!("level_h2_{name}.png"));
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture.clone()) {
                    let _ = image.save(&path);
                }
            }
            assert!(stats.draws > 0, "{scenario}: nothing drew");
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}");
            let colours = distinct(&picture);
            let fogged_colours = distinct(&fogged);
            println!("  {colours} colours without fog, {fogged_colours} with");
            assert!(colours > 64, "{scenario}: {colours} colours");
            // The fog pass draws when the view's fog says so (the control:
            // it changes nothing when it does not run).
            let fog_changed = differing(&picture, &fogged);
            let planar = part.view_fog(&part.frame_inputs()).mode == FogMode::Planar;
            // Patchy fog rides the fog toggle too (its view is the last
            // frame's, the fogged one).
            let patchy_on = part.patchy.view().is_some();
            let fog_on = planar || patchy_on || part.last.lock().ok().and_then(|last| last.as_ref().map(|(settings, _)| settings.options.atmospheric_fog || settings.options.sky_fog)).unwrap_or(false);
            println!("  planar fog: mode planar {planar}, {} fog parts", counts.fog_parts);
            println!("  fog: {fog_changed} pixels change, fog passes on: {fog_on} (patchy {patchy_on})");
            if fog_on && part.screens.is_some() {
                assert!(fog_changed > 0, "{scenario}: the fog passes changed nothing");
            } else {
                assert_eq!(fog_changed, 0, "{scenario}: no fog pass ran, yet the picture changed");
            }
            // The control: without Halo 2's structure the picture must change.
            let (bare, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&visible.visible, &part.structure), &view, false);
            let changed = differing(&picture, &bare);
            println!("  control: {changed} of {} pixels change without the structure", SIZE[0] * SIZE[1]);
            assert!(changed > (SIZE[0] * SIZE[1]) as usize / 20, "{scenario}: the structure barely shows ({changed} pixels)");
            gate_bloom(scenario, part, gpu, &mut caches, &scene.scene, &visible.visible, &view);
            // Objects: how many the view keeps, and what leaving them out
            // changes (printed: the camera need not face one).
            let seen_objects = visible.visible.instances.iter().filter(|(i, _)| part.objects.contains(i)).count();
            let (no_objects, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&visible.visible, &part.objects), &view, false);
            println!("  objects: {} placed, {seen_objects} in view, {} pixels change without them", counts.objects, differing(&picture, &no_objects));
            assert!(counts.objects > 0 && counts.object_models > 0, "{scenario}: no object composed");
            // Decals: a camera facing the first decal (along its normal, a
            // few radii off, every cluster drawn); the control, the frame
            // without the decals, must differ.
            println!("  decals: {} meshes from the assembly, {} composed", assembly.decals.len(), counts.decals);
            let ((structure_agree, structure_total), (decal_agree, decal_total)) = winding(&level, &assembly);
            println!("  winding: structure {structure_agree} of {structure_total} right-hand along the vertex normal; decals {decal_agree} of {decal_total} right-hand along the surface front");
            if structure_total > 0 && decal_total > 0 {
                let structure_front = structure_agree * 2 > structure_total;
                let decal_front = decal_agree * 2 > decal_total;
                assert_eq!(
                    structure_front, decal_front,
                    "{scenario}: H2-E's decal fans are wound against the structure (halo2_runtime_decals' fan, structure_runtime_decals_halo2.rs): the table's cull CCW would drop them"
                );
            }
            let facing = part.decal_sources.iter().zip(part.decals.clone()).find_map(|(&index, instance)| {
                let decal = assembly.decals.get(index)?;
                let normal = blam_render::effects::decals_halo2::decal_normal(decal)?;
                Some((decal, instance, normal))
            });
            if let Some((decal, instance, normal)) = facing {
                // The front of the decal: its right-hand normal where the
                // structure's triangles face along theirs, else against it.
                let side = if structure_agree * 2 >= structure_total { 1.0 } else { -1.0 };
                let back = decal.radius.max(0.25) * 4.0 * side;
                let position = point3d(std::array::from_fn(|k| decal.center[k] + normal[k] * back));
                let look = normal.map(|c| -c * side);
                let camera = FlyingCamera { position, yaw: look[1].atan2(look[0]), pitch: look[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let seen = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
                let view = camera.view(SIZE);
                part.set_frame_view(view, seen.start, true);
                let in_view = seen.visible.instances.iter().any(|(i, _)| *i == instance);
                let (with, stats) = draw(gpu, &mut caches, part, &scene.scene, &seen.visible, &view, false);
                let (bare, _) = draw(gpu, &mut caches, part, &scene.scene, &without(&seen.visible, &part.decals), &view, false);
                let changed = differing(&with, &bare);
                println!("  decal view: decal {instance} in view {in_view}, {} draws, {} failed, errors {:?}; {changed} pixels change without the decals", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
                assert_eq!(stats.pipelines_failed, 0, "{scenario}: decal pipelines failed");
                assert!(in_view && changed > 0, "{scenario}: the decal facing the camera changed nothing");
            }
            gate_decorators(scenario, &level, &scene, part, gpu, &mut caches);
        }

        /// Bloom (the kit's own chain, W9's picture gate): with every pixel
        /// above a threshold of 0 and a brightness of 1 the chain must
        /// brighten at least a hundredth of the picture against the frame
        /// without bloom; the control, a brightness of 0 (`F` 0), must give
        /// that frame back exactly (the composite adds `2·(blur·b)`, and
        /// `dst + 0·(1 − dst)` is `dst`). The view's own bloom's change is
        /// printed (a dark view need not bloom).
        fn gate_bloom(scenario: &str, part: &Halo2Part, gpu: &blam_render::rasterizer::rasterizer::Gpu, caches: &mut ResourceCaches, scene: &Scene, visible: &VisibleSet, view: &View) {
            if part.screens.as_ref().is_none_or(|screens| screens.materials.iter().all(|m| m.role() != blam_shade::dxbc::Role::BloomComposite)) {
                println!("  bloom: skipped (no kit bloom passes)");
                return;
            }
            let toggles = |bloom: bool, bloom_override: Option<H2Bloom>| H2FrameToggles { fog: false, patchy: false, bloom, bloom_override, ..H2FrameToggles::default() };
            let (off, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(false, None)), scene, visible, view);
            let (own, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, None)), scene, visible, view);
            let strong = H2Bloom { threshold: 0.0, brightness: 1.0, selfibloomination: false };
            let (bright, stats) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, Some(strong))), scene, visible, view);
            let zero = H2Bloom { threshold: 0.0, brightness: 0.0, selfibloomination: false };
            let (none, _) = draw_desc(gpu, caches, &part.frame_toggled(toggles(true, Some(zero))), scene, visible, view);
            let (own_changed, bright_changed, none_changed) = (differing(&off, &own), differing(&off, &bright), differing(&off, &none));
            println!("  bloom: the view's own bloom changes {own_changed} pixels, threshold 0 / brightness 1 {bright_changed}, brightness 0 {none_changed}; {} failed", stats.pipelines_failed);
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: bloom pipelines failed: {:?}", stats.errors);
            assert!(bright_changed > (SIZE[0] * SIZE[1]) as usize / 100, "{scenario}: the bloom chain brightened nothing ({bright_changed} pixels)");
            assert_eq!(none_changed, 0, "{scenario}: a bloom of brightness 0 changed the picture");
        }

        /// Patchy fog (W9): the level's patchy fog tags load and the kit's
        /// four patchy passes build; from the first structure cluster centre
        /// whose fog draws patchy fog, the frame stages the layer pass and
        /// the composite on the transparents' side the tag names, draws with
        /// no failed pipeline, and changes the picture against the frame
        /// without patchy fog; the control, the same view with the patchy
        /// density bounds 0, gives that frame back.
        fn gate_patchy(scenario: &str, bsp: Option<u8>) {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, bsp.map(BspSelection::SingleBsp), &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            // The clusters' palette indices come from the cluster data
            // (Sapien's copy): count the clusters whose entry names patchy fog.
            let patchy_clusters: usize = assembly
                .fog
                .bsps
                .iter()
                .map(|b| b.clusters.iter().filter(|c| c.atmospheric_fog >= 0 && assembly.fog.palette.get(c.atmospheric_fog as usize).is_some_and(|e| e.patchy.tag.is_some() && e.patchy.density.1 > 0.0)).count())
                .sum();
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario} (bsp {bsp:?}): {} patchy fog tags, {} patchy passes, {patchy_clusters} clusters name patchy fog", part.counts.patchy_definitions, part.counts.patchy_passes);
            for (path, definition) in &part.patchy_definitions {
                println!("  patchy {path}: {} noise images, separate {}, behind transparents {}, period {}", definition.noise_images, definition.separate_layer_depths, definition.sort_behind_transparents, definition.animation_period);
            }
            for note in part.notes.iter().filter(|note| note.contains("patchy")) {
                println!("  note: {note}");
            }
            assert!(part.counts.patchy_definitions > 0, "{scenario}: no patchy fog tag read");
            assert_eq!(part.counts.patchy_passes, 4, "{scenario}: the kit's patchy passes did not all build");
            assert!(patchy_clusters > 0, "{scenario}: no cluster's fog entry names patchy fog");
            let mut chosen = None;
            let mut tried = 0;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none() {
                    continue;
                }
                tried += 1;
                let camera = FlyingCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                part.set_frame_view(camera.view(SIZE), visible.start, false);
                if let Some(patchy) = part.view_patchy(&part.view_fog(&part.frame_inputs())) {
                    chosen = Some((camera, visible, patchy));
                    break;
                }
            }
            let Some((camera, visible, patchy)) = chosen else { panic!("{scenario}: no cluster centre of {tried} sees patchy fog") };
            let view = camera.view(SIZE);
            println!("  patchy view at {:?}: {} colour {:?} density {:?} distance {:?}", camera.position, patchy.definition.tag.path, patchy.fog.color, patchy.fog.density, patchy.fog.distance);
            let desc = part.frame_toggled(H2FrameToggles::default());
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (layers, composite, transparent) = (at("h2 patchy fog layers"), at("h2 patchy fog"), at("h2 transparent"));
            println!("  stages: layers {layers:?}, composite {composite:?}, transparent {transparent:?}");
            let (Some(layers), Some(composite), Some(transparent)) = (layers, composite, transparent) else { panic!("{scenario}: the patchy stages are not in the frame") };
            assert_eq!(composite, layers + 1);
            assert_eq!(composite < transparent, patchy.definition.sort_behind_transparents, "{scenario}: the patchy stages are on the wrong side of the transparents");
            let mut caches = caches_for(gpu);
            let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { patchy: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
            let (zero, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { patchy_density: Some((0.0, 0.0)), ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
            let (changed, zero_changed) = (differing(&with, &off), differing(&zero, &off));
            println!("  patchy: {} draws, {} failed, errors {:?}; {changed} pixels change with it, {zero_changed} with density 0", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_patchy.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: patchy pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: patchy layouts");
            assert!(changed > 0, "{scenario}: the patchy fog changed nothing");
            assert_eq!(zero_changed, 0, "{scenario}: patchy fog of density 0 changed the picture");
        }

        fn caches_for(gpu: &blam_render::rasterizer::rasterizer::Gpu) -> ResourceCaches {
            ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX })
        }

        /// 06a's `sentinelhq_1b`: 200 clusters take `interior_atmos_fog_med`
        /// or `_short` (patchy `research_indoor_fog`, density 0..1) from the
        /// cluster data resource. (03a's first BSP names no fog entry in any
        /// cluster, and its `bridge_fog`, the patchy one, is named by none of
        /// 03a's clusters.)
        #[test]
        fn sentinelwalls_06a_draws_its_patchy_fog() {
            gate_patchy("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", Some(1));
        }

        /// The user's case (06b `sentinelhq_4`, camera in cluster 22, planar
        /// fog mode): the crates down the corridor stayed dark while the
        /// structure around them fogged. The objects' parts carry the planar
        /// fog pass and an object is in the view's split exactly when a
        /// cluster listing it is in the fog, as the structure is.
        ///
        /// F16 H2-FOG: the camera is below `fog_of_fire`'s plane in a cluster
        /// the fog does not name, so `scenario_fog_compute_planar` (M
        /// `0x582AC0`) puts it on the plane (eye density 0), and with
        /// `render only submerged geometry` the view is in separate mode:
        /// only in-fog sections and objects draw the pass (implementation 2).
        /// Cluster 22's structure and the objects near the camera agree,
        /// neither fogged (the old eye density 1 fogged both through
        /// implementation 0). The control: emptying the object lists leaves
        /// every object out of the split.
        #[test]
        fn floodzone_06b_objects_take_the_planar_fog() {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            let scenario = "scenarios\\solo\\06b_floodzone\\06b_floodzone";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, Some(BspSelection::SingleBsp(2)), &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let mut scene = build_halo2_level_scene(&level, &source, &assembly);
            let camera = FlyingCamera { position: point3d([413.66, -3.63, -189.63]), yaw: -1.527, pitch: -0.05, fov_y: 70f32.to_radians(), speed: 1.0 };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            assert_eq!(visible.start.map(|c| c.cluster), Some(22), "the user's camera cluster");
            let objects = scene.halo2.as_ref().expect("a Halo 2 part").objects.clone();
            let near: Vec<u32> = objects
                .filter(|&i| {
                    blam_render::render::render_visibility::instance_sphere(&scene.scene, i).is_some_and(|sphere| {
                        let p = [413.66f32, -3.63, -189.63];
                        (0..3).map(|k| (sphere.center[k] - p[k]).powi(2)).sum::<f32>().sqrt() < 30.0
                    })
                })
                .collect();
            let part = scene.halo2.as_mut().expect("a Halo 2 part");
            println!("{} object fog parts, {} objects listed in clusters, {} objects within 30 wu", part.counts.object_fog_parts, part.object_clusters.len(), near.len());
            assert!(part.counts.object_fog_parts > 0, "no object part got the planar fog pass");
            assert!(!near.is_empty(), "no object near the user's camera");
            part.set_frame_view(view, visible.start, true);
            let fog = part.view_fog(&part.frame_inputs());
            assert_eq!(fog.mode, FogMode::Planar, "cluster 22's fog");
            assert_eq!(fog.planar.eye_density, 0.0, "below the plane in a cluster out of the fog: on the plane");
            let split = part.planar_split(&fog);
            println!("split: {:?}", split.iter().map(Vec::len).collect::<Vec<_>>());
            assert!(split[0].is_empty() && split[1].is_empty() && !split[2].is_empty(), "separate mode: implementation 2 alone");
            let drawn: std::collections::HashSet<u32> = split.concat().into_iter().collect();
            let tag = fog.planar.tag.as_ref().map(|t| t.path.clone()).expect("a planar fog");
            let fog_level = &part.fog;
            let in_fog = |bsp: BspIndex, cluster: u16| cluster_in_planar_fog(fog_level, bsp, cluster, &tag);
            for &(instance, bsp, cluster) in &part.structure_clusters {
                assert_eq!(drawn.contains(&instance), in_fog(bsp, cluster), "structure copy {instance} in cluster {cluster}");
            }
            assert!(part.structure_clusters.iter().any(|&(i, _, c)| c == 22 && !drawn.contains(&i)), "cluster 22's structure is out of the split");
            for (instance, clusters) in &part.object_clusters {
                assert_eq!(drawn.contains(instance), clusters.iter().any(|&(b, c)| in_fog(b, c)), "object {instance} by its clusters {clusters:?}");
            }
            let objects_drawn = part.object_clusters.iter().filter(|(i, _)| drawn.contains(i)).count();
            println!("{objects_drawn} objects in the split");
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (fixed, stats) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0);
            // The control: the old split, the objects left out.
            let lists = std::mem::take(&mut scene.halo2.as_mut().expect("a Halo 2 part").object_clusters);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let control = part.planar_split(&fog).concat();
            assert!(near.iter().all(|i| !control.contains(i)), "the control still splits objects");
            let (old, _) = draw(gpu, &mut caches, part, &scene.scene, &visible.visible, &view, true);
            let changed = differing(&fixed, &old);
            println!("{changed} pixels change when the objects take the planar fog ({} object lists, {objects_drawn} in the split)", lists.len());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                for (name, picture) in [("fixed", &fixed), ("control", &old)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], picture.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("h2-ofog-06b-{name}.png")));
                    }
                }
            }
        }

        /// Weather (W9b): the level's clusters name weather and its systems
        /// build; from a cluster centre whose cluster names weather the
        /// `h2 weather` stage sits before the transparents, draws with no
        /// failed pipeline and changes the picture against the frame
        /// without weather. The control: the same stage with its instance
        /// list emptied changes nothing.
        /// With `plates` (G-H2) the same gate for the background plates: the
        /// level's plates build, the `h2 weather plates` stage sits right
        /// before the particles, draws with no failed pipeline and changes
        /// the picture against the frame without plates; the control: the
        /// plates' stage with its list emptied changes nothing. The particle
        /// gate draws without plates, so each looks at its own stage.
        fn gate_weather(scenario: &str, plates: bool) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!("{scenario}: {} weather entries, {} systems, {} clusters with weather", part.counts.weather_entries, part.counts.weather_systems, part.cluster_weather.len());
            for note in part.notes.iter().filter(|note| note.contains("weather")) {
                println!("  note: {note}");
            }
            assert!(part.counts.weather_entries > 0, "{scenario}: no cluster names weather");
            assert!(part.counts.weather_systems > 0, "{scenario}: no weather system built");
            println!("  {} background plates built", part.counts.weather_plates);
            if plates {
                assert!(part.counts.weather_plates > 0, "{scenario}: no background plate built");
            }
            let (on, off_toggles, stage_name) = if plates {
                (H2FrameToggles::default(), H2FrameToggles { weather_plates: false, ..H2FrameToggles::default() }, "h2 weather plates")
            } else {
                let on = H2FrameToggles { weather_plates: false, ..H2FrameToggles::default() };
                (on, H2FrameToggles { weather: false, ..on }, "h2 weather")
            };
            let mut chosen = None;
            for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, cluster } = origin else { continue };
                if !part.cluster_weather.contains_key(&(*bsp, *cluster)) {
                    continue;
                }
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none_or(|c| (c.bsp, c.cluster) != (*bsp, *cluster)) {
                    continue;
                }
                let camera = FlyingCamera { position: point, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                part.set_frame_view(camera.view(SIZE), visible.start, false);
                chosen = Some((camera, visible));
                break;
            }
            let Some((camera, visible)) = chosen else { panic!("{scenario}: no cluster centre in a cluster that names weather") };
            let view = camera.view(SIZE);
            let desc = part.frame_toggled(on);
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (weather, transparent) = (at(stage_name), at("h2 transparent"));
            println!("  weather view at {:?}: stage {stage_name} {weather:?}, transparent {transparent:?}", camera.position);
            let (Some(weather), Some(transparent)) = (weather, transparent) else { panic!("{scenario}: no {stage_name} stage") };
            if plates {
                let next = desc.stages[weather + 1].name;
                assert!(next == "h2 weather" || weather + 1 == transparent, "{scenario}: the plates draw right before the particles (then {next})");
                assert_eq!(at("h2 weather").is_some(), next == "h2 weather");
            } else {
                assert_eq!(weather + 1, transparent, "{scenario}: the weather draws right before the transparents");
            }
            let mut caches = caches_for(gpu);
            let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(off_toggles), &scene.scene, &visible.visible, &view);
            let mut emptied = part.frame_toggled(on);
            if let Some(stage) = emptied.stages.iter_mut().find(|stage| stage.name == stage_name) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            let (changed, empty_changed) = (differing(&with, &off), differing(&empty, &off));
            println!("  weather: {} draws, {} failed, errors {:?}; {changed} pixels change with it, {empty_changed} with the stage emptied", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let suffix = if plates { "weather_plates" } else { "weather" };
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: weather pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: weather layouts");
            assert!(changed > 0, "{scenario}: {stage_name} changed nothing");
            assert_eq!(empty_changed, 0, "{scenario}: an empty {stage_name} stage changed the picture");
        }

        #[test]
        fn sentinelwalls_06a_draws_its_snow() {
            gate_weather("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", false);
        }

        #[test]
        fn deltacliffs_08a_draws_its_rain() {
            gate_weather("scenarios\\solo\\08a_deltacliffs\\08a_deltacliffs", false);
        }

        /// G-H2: 06a's `snow_heavy`/`snow_light` plates (snow sheets, the
        /// depth blend from 10 wu).
        #[test]
        fn sentinelwalls_06a_draws_its_weather_plates() {
            gate_weather("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls", true);
        }

        /// G-H2: 08a's `dcr_rain_heavy` plates (rain cloud sheets).
        #[test]
        fn deltacliffs_08a_draws_its_weather_plates() {
            gate_weather("scenarios\\solo\\08a_deltacliffs\\08a_deltacliffs", true);
        }

        /// Lens flares (W9c): the level's sky lights with a flare build their
        /// reflections; from a cluster centre whose fog draws that sky, the
        /// camera turned to the light, the `h2 lens flares` stage sits after
        /// the transparents and before the postprocess, draws with no failed
        /// pipeline and changes the picture against the frame without
        /// flares. Since G-FL the sun is hidden by anything drawn in front of
        /// it, so the view is the first centre (each tried is printed) whose
        /// sky flare changes pixels; one must. The controls: the stage with
        /// its instance list emptied changes nothing; with the camera turned
        /// away from the light (the sprites behind the eye) the flares change
        /// nothing; and from a centre whose fog draws the sky but where the
        /// sun sits behind a wall (a fan of collision rays past the flare's
        /// occlusion square all hit a visible front face within 30 wu) the
        /// flare changes ≤ 2 pixels (a flare that takes no occlusion test
        /// must draw there instead). The draws hold the sky's reflections
        /// alone: the scenario lights' flares (G-FL2) have their own gate.
        fn gate_lens_flares(scenario: &str) {
            use blam_sim::render::render_lens_flares_halo2::{flare_flags, halo2_lens_flare_load, read_sky_lens_flares};
            use blam_render::render::render_lens_flares_halo2::LENS_FLARE_STAGE;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            println!(
                "{scenario}: {} lights with a flare ({} of them scenario lights), {} reflections built ({} of the scenario lights)",
                part.counts.lens_flare_lights, part.counts.lens_flare_scenario_lights, part.counts.lens_flare_reflections, part.counts.lens_flare_light_reflections
            );
            for note in part.notes.iter().filter(|note| note.contains("lens flare")).take(8) {
                println!("  note: {note}");
            }
            assert!(part.counts.lens_flare_reflections > part.counts.lens_flare_light_reflections, "{scenario}: no sky lens flare reflection built");
            // Each flare sky's first light direction, turned by the sky; its
            // flare's occlusion radius (None: no occlusion test); and how
            // many of the sky's lights carry a flare.
            let mut light_of: HashMap<u16, ([f32; 3], Option<f32>, usize)> = HashMap::new();
            for &(sky, _) in &part.lens_flares {
                if sky == LIGHT_FLARE || light_of.contains_key(&sky) {
                    continue;
                }
                let Some(Some(definition)) = assembly.fog.skies.get(usize::from(sky)) else { continue };
                let tag = provider.read_tag("sky", &definition.tag.path).expect("the sky");
                let flares = read_sky_lens_flares(&tag.root());
                let Some(first) = flares.first() else { continue };
                let flare = halo2_lens_flare_load(&provider, &first.flare).expect("the sky's lens flare");
                let tested = (flare.flags & flare_flags::NO_OCCLUSION_TEST == 0).then_some(flare.occlusion_radius);
                let (sin, cos) = definition.global_sky_rotation.sin_cos();
                let d = first.direction;
                println!("  sky {sky}: {} lights with a flare; the first's {} occlusion radius {tested:?}", flares.len(), first.flare.path);
                light_of.insert(sky, ([cos * d[0] - sin * d[1], sin * d[0] + cos * d[1], d[2]], tested, flares.len()));
            }
            // A frame whose flare stage holds `sky`'s reflections alone.
            let sky_only = |sky: u16, view: View| {
                let mut desc = part.frame_toggled(H2FrameToggles::default());
                let instances: Vec<(u32, f32)> = part.lens_flares.iter().filter(|(s, _)| *s == sky).map(|&(_, i)| (i, 1.0)).collect();
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                    stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                }
                desc
            };
            let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
            let mut caches = caches_for(gpu);
            let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FlyingCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
            let mut chosen = None;
            let mut wall = None;
            let mut tried = 0usize;
            'centres: for (i, origin) in scene.origins.iter().enumerate() {
                let InstanceOrigin::Cluster { bsp, cluster } = origin else { continue };
                let instance = &scene.scene.instances[i];
                let point = point3d(scene.scene.meshes[instance.mesh.0 as usize].desc.bounds.center());
                if level.collision.cluster_at(BspMask::single(*bsp), point).is_none_or(|c| (c.bsp, c.cluster) != (*bsp, *cluster)) {
                    continue;
                }
                for (&sky, &(direction, tested, lights)) in &light_of {
                    let camera = look(point, direction);
                    let view = camera.view(SIZE);
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    part.set_frame_view(view, visible.start, false);
                    let fog = part.view_fog(&part.frame_inputs());
                    if !(visible.start.is_some() && fog.draw_sky && fog.sky == Some(sky)) {
                        continue;
                    }
                    // The wall control's view: the sky's only flare light,
                    // its occlusion square behind a wall.
                    if wall.is_none()
                        && lights == 1
                        && let Some(distances) = walled(&level, BspMask::single(*bsp), point, direction, tested.unwrap_or(0.0))
                    {
                        wall = Some((camera, sky, tested, distances));
                    }
                    if chosen.is_none() {
                        let (with, _) = draw_desc(gpu, &mut caches, &sky_only(sky, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried centre {:?} (bsp {bsp:?} cluster {cluster:?}) sky {sky}: {changed} pixels change with its flare", camera.position);
                        if changed > 0 {
                            chosen = Some((camera, visible, direction, sky));
                        }
                    }
                    if chosen.is_some() && wall.is_some() {
                        break 'centres;
                    }
                }
            }
            let Some((camera, visible, direction, sky)) = chosen else { panic!("{scenario}: of {tried} cluster centres whose fog draws a sky with a flare, none sees the flare") };
            let view = camera.view(SIZE);
            part.set_frame_view(view, visible.start, false);
            let full = part.frame_toggled(H2FrameToggles::default());
            let at = |name: &str| full.stages.iter().position(|stage| stage.name == name);
            let (flares, transparent, resolve) = (at(LENS_FLARE_STAGE), at("h2 transparent"), at("resolve"));
            println!("  flare view at {:?} looking {direction:?} (centre {tried} tried): stage {flares:?}, transparent {transparent:?}, resolve {resolve:?}", camera.position);
            let (Some(flares), Some(transparent), Some(resolve)) = (flares, transparent, resolve) else { panic!("{scenario}: no lens flare stage") };
            assert!(transparent < flares && flares + 1 == resolve, "{scenario}: the flares draw after the transparents, right before the postprocess");
            let (with, stats) = draw_desc(gpu, &mut caches, &sky_only(sky, view), &scene.scene, &visible.visible, &view);
            let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
            let mut emptied = part.frame_toggled(H2FrameToggles::default());
            if let Some(stage) = emptied.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            // The emptied stage's control is the same frame without it: the
            // `lens_flares` toggle also takes the sun glow (`suns_draw`, H2-SUN),
            // which `flares_off` leaves out and this frame keeps.
            let mut removed = emptied.clone();
            removed.stages.retain(|stage| stage.name != LENS_FLARE_STAGE);
            let (without, _) = draw_desc(gpu, &mut caches, &removed, &scene.scene, &visible.visible, &view);
            let (changed, empty_changed) = (differing(&with, &off), differing(&empty, &without));
            println!("  flares: {} draws, {} failed, errors {:?}; {changed} pixels change with them, {empty_changed} with the stage emptied", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_lens_flares.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: flare pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: flare layouts");
            assert!(changed > 0, "{scenario}: the lens flares changed nothing");
            assert_eq!(empty_changed, 0, "{scenario}: an empty lens flare stage changed the picture");
            // Turned away: the flare sits behind the eye, its axis is 0, every
            // sprite is clipped.
            let away = look(camera.position, direction.map(|v| -v));
            let away_view = away.view(SIZE);
            let mut state = CameraClusterState::default();
            let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away_view, away_visible.start, false);
            let (away_with, _) = draw_desc(gpu, &mut caches, &sky_only(sky, away_view), &scene.scene, &away_visible.visible, &away_view);
            let (away_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
            let away_changed = differing(&away_with, &away_off);
            println!("  turned away: {away_changed} pixels change with the flares");
            assert_eq!(away_changed, 0, "{scenario}: a flare behind the eye changed the picture");
            // The sun behind a wall: hidden (≤ 2 pixels: the square's rim).
            let Some((wall_camera, wall_sky, tested, distances)) = wall else { panic!("{scenario}: no cluster centre whose fog draws a one-flare sky with its sun behind a wall") };
            let wall_view = wall_camera.view(SIZE);
            let mut state = CameraClusterState::default();
            let wall_visible = visible_level(&level, &scene, &wall_camera, SIZE, false, &mut state);
            part.set_frame_view(wall_view, wall_visible.start, false);
            let (wall_with, _) = draw_desc(gpu, &mut caches, &sky_only(wall_sky, wall_view), &scene.scene, &wall_visible.visible, &wall_view);
            let (wall_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &wall_visible.visible, &wall_view);
            let wall_changed = differing(&wall_with, &wall_off);
            println!("  sun behind a wall from {:?} (sky {wall_sky}, rays hit at {distances:?} wu): {wall_changed} pixels change with the flare", wall_camera.position);
            match tested {
                Some(_) => assert!(wall_changed <= 2, "{scenario}: the sun's flare shows through a wall ({wall_changed} pixels)"),
                None => assert!(wall_changed > 0, "{scenario}: a flare with no occlusion test is hidden by a wall"),
            }
        }

        /// Whether the sun along `direction` sits behind a wall seen from
        /// `from`: a 3 × 3 fan of rays around it, spread to 1.5 × the half
        /// angle of a sky flare's occlusion square (`radius` at
        /// `SKY_FLARE_DISTANCE`), each hits a visible front face between
        /// 0.5 and 30 wu. The hit distances.
        fn walled(level: &Level, mask: BspMask, from: blam_tags::math::RealPoint3d, direction: [f32; 3], radius: f32) -> Option<Vec<f32>> {
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            use blam_sim::render::render_lens_flares_halo2::SKY_FLARE_DISTANCE;
            const REACH: f32 = 30.0;
            let normalize = |v: [f32; 3]| {
                let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                v.map(|x| x / length)
            };
            let d = normalize(direction);
            let right = if d[2].abs() > 0.99 { [1.0, 0.0, 0.0] } else { normalize([d[1], -d[0], 0.0]) };
            let up = [right[1] * d[2] - right[2] * d[1], right[2] * d[0] - right[0] * d[2], right[0] * d[1] - right[1] * d[0]];
            let spread = 1.5 * radius / SKY_FLARE_DISTANCE;
            let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
            let mut distances = Vec::with_capacity(9);
            for a in [-1.0f32, 0.0, 1.0] {
                for b in [-1.0f32, 0.0, 1.0] {
                    let ray = normalize(std::array::from_fn(|k| d[k] + spread * (a * right[k] + b * up[k])));
                    let along = blam_tags::math::RealVector3d { i: ray[0] * REACH, j: ray[1] * REACH, k: ray[2] * REACH };
                    let hit = level.collision.test_vector(mask, from, along, flags)?;
                    let distance = hit.t * REACH;
                    if distance < 0.5 {
                        return None;
                    }
                    distances.push(distance);
                }
            }
            Some(distances)
        }

        /// Scenario light flares (G-FL2, `light_submit_lens_flares`
        /// M 0x8EC8C0): of the kit levels whose light palette names a light
        /// with a `lens flare` (a scan of the tags' strings), each prints its
        /// scenario lights with a flare and their reflections; on each that
        /// places one, from in front of a light (1, 2, 4 or 8 wu along its
        /// forward, inside a cluster, the line back to it clear), looking
        /// back at it, that light's reflections alone change the picture
        /// against the frame without flares (the first such view, each tried
        /// printed), with no failed pipeline. The control: the same light
        /// with the camera turned away (behind the eye) changes nothing. When
        /// no level places a light with a flare (the palettes name some), a
        /// NOTE says the draw checks did not run.
        fn gate_light_flares(scenarios: &[&str]) {
            use blam_sim::render::render_lens_flares_halo2::scenario_light_lens_flares;
            use blam_render::render::render_lens_flares_halo2::LENS_FLARE_STAGE;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let mut placed = 0usize;
            let mut levels = 0usize;
            for &scenario in scenarios {
                let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
                if !file.exists() {
                    blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                    continue;
                }
                let Some(gpu) = device::gpu_for(scenario) else { return };
                levels += 1;
                let definitions = crate::core::bundled::locate_definitions_root();
                let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
                let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
                let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
                let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags.clone(), game: GameId::Halo2, definitions_root: definitions, kit_root: None };
                let scene = build_halo2_level_scene(&level, &source, &assembly);
                let part = scene.halo2.as_ref().expect("a Halo 2 part");
                let mut warnings = Vec::new();
                let lights = scenario_light_lens_flares(&level, &provider, &mut warnings);
                println!(
                    "{scenario}: {} light volumes, {} scenario lights with a flare, {} of their reflections built ({} reflections in all)",
                    level.scenario.light_volumes.len(),
                    part.counts.lens_flare_scenario_lights,
                    part.counts.lens_flare_light_reflections,
                    part.counts.lens_flare_reflections
                );
                for note in part.notes.iter().filter(|note| note.contains("lens flare")).take(8) {
                    println!("  note: {note}");
                }
                // The lights the level places, each with whether its
                // definition names a flare: shows a palette hit that no
                // placement uses apart from a flare the reader missed.
                let mut placed_lights: Vec<(String, bool)> = Vec::new();
                for light in blam_sim::objects::object_attachments_halo2::halo2_scenario_lights(&level) {
                    let flared = blam_sim::objects::object_attachments_halo2::halo2_light_load(&provider, &light.tag, &mut warnings).is_some_and(|d| d.has_lens_flare);
                    if !placed_lights.iter().any(|(path, _)| *path == light.tag.path) {
                        placed_lights.push((light.tag.path.clone(), flared));
                    }
                }
                println!("  placed light definitions (path, names a flare): {placed_lights:?}");
                assert_eq!(lights.len(), part.counts.lens_flare_scenario_lights, "{scenario}: the composed scenario light flares");
                if part.light_flares.is_empty() {
                    continue;
                }
                placed += 1;
                // A frame whose flare stage holds light `light`'s reflections alone.
                let light_only = |light: usize, view: View| {
                    let mut desc = part.frame_toggled(H2FrameToggles::default());
                    let instances: Vec<(u32, f32)> = part.light_flares.iter().filter(|(l, _)| *l == light).map(|&(_, i)| (i, 1.0)).collect();
                    if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                        stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                    }
                    desc
                };
                let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
                let mut caches = caches_for(gpu);
                let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FlyingCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
                let mut chosen = None;
                let mut tried = 0usize;
                'lights: for light in &lights {
                    if !part.light_flares.iter().any(|(l, _)| *l == light.light) {
                        continue;
                    }
                    let (p, f) = (light.submit.position, light.submit.forward);
                    for distance in [1.0f32, 2.0, 4.0, 8.0] {
                        let eye = point3d(std::array::from_fn(|k| p[k] + f[k] * distance));
                        if level.collision.cluster_at(level.active, eye).is_none() {
                            continue;
                        }
                        let back = blam_tags::math::RealVector3d { i: -f[0] * distance * 0.9, j: -f[1] * distance * 0.9, k: -f[2] * distance * 0.9 };
                        if level.collision.test_vector(level.active, eye, back, blam_sim::physics::collision_bsp::CollisionTestFlags::front_facing()).is_some() {
                            continue;
                        }
                        let camera = look(eye, f.map(|v| -v));
                        let view = camera.view(SIZE);
                        let mut state = CameraClusterState::default();
                        let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                        if visible.start.is_none() {
                            continue;
                        }
                        part.set_frame_view(view, visible.start, false);
                        let (with, stats) = draw_desc(gpu, &mut caches, &light_only(light.light, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried light {} ({}) from {distance} wu in front: {changed} pixels change with its flare", light.light, light.submit.flare.path);
                        if changed > 0 {
                            chosen = Some((light.light, camera, f, stats));
                            break 'lights;
                        }
                    }
                }
                let Some((light, camera, forward, stats)) = chosen else { panic!("{scenario}: of {tried} views in front of a scenario light with a flare, none sees it") };
                assert_eq!(stats.pipelines_failed, 0, "{scenario}: light flare pipelines failed: {:?}", stats.errors);
                assert_eq!(stats.layout_mismatches, 0, "{scenario}: light flare layouts");
                // Turned away: the light behind the eye.
                let away = look(camera.position, forward);
                let away_view = away.view(SIZE);
                let mut state = CameraClusterState::default();
                let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
                part.set_frame_view(away_view, away_visible.start, false);
                let (away_with, _) = draw_desc(gpu, &mut caches, &light_only(light, away_view), &scene.scene, &away_visible.visible, &away_view);
                let (away_off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
                let away_changed = differing(&away_with, &away_off);
                println!("  light {light} turned away: {away_changed} pixels change with its flare");
                assert_eq!(away_changed, 0, "{scenario}: a light's flare behind the eye changed the picture");
            }
            println!("{placed} of {levels} levels place a scenario light with a flare");
            if levels > 0 && placed == 0 {
                // The levels were picked by their light palettes (a scan of
                // the tags' strings); none places a palette light with a
                // flare, so the seen/turned-away checks had nothing to draw.
                // The engine count still matched the composed one per level.
                println!("NOTE: no level of {scenarios:?} places a scenario light with a flare: the flare draw checks did not run");
            }
        }

        /// Dynamic lights (W9d): the level's light volumes place sphere
        /// lights that reach receivers; from a light's own position, looking
        /// out four ways and down, the `h2 light diffuse` stage sits right
        /// after self-illumination, draws with no failed pipeline and changes
        /// the picture against the frame without lights. The controls: the
        /// stage with its instance list emptied changes nothing, and the
        /// frame toggled off has no light stage.
        fn gate_lights(scenario: &str) {
            use blam_render::render::render_lights_halo2::LIGHT_ALBEDO_STAGE;
            use blam_render::render::render_lights_halo2::LIGHT_STAGE;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let c = part.counts;
            println!(
                "{scenario}: {} light volumes; {} dynamic lights ({} reaching), {} receivers; {} frustum left out, {} outside, {} out at rest",
                level.scenario.light_volumes.len(),
                c.dynamic_lights,
                c.lights_reaching,
                c.light_receivers,
                c.frustum_lights,
                c.lights_outside,
                c.lights_out
            );
            for note in part.notes.iter().filter(|note| note.contains("light") || note.contains("Light")).take(8) {
                println!("  note: {note}");
            }
            assert!(c.dynamic_lights > 0, "{scenario}: no dynamic light placed");
            assert!(c.light_receivers > 0, "{scenario}: no light reaches a receiver");
            assert!(part.light_receivers.clone().all(|i| scene.scene.instances[i as usize].tags == LIGHT_RECEIVER), "receivers are tagged for the light stage alone");
            assert_eq!(part.receivers.len(), c.light_receivers, "each receiver is listed for the light stage");
            let mut caches = caches_for(gpu);
            let mut chosen = None;
            'lights: for light in part.lights.iter().take(12) {
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let camera = FlyingCamera { position: point3d(light.position), yaw, pitch: -0.5, fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    let view = camera.view(SIZE);
                    // The cull never keeps a receiver (rig-tagged): the
                    // light stage names those of this view itself.
                    assert!(!visible.visible.instances.iter().any(|(i, _)| part.light_receivers.contains(i)), "a receiver reached the culled set");
                    let staged = part.receivers_in_view(&view).unwrap_or_default();
                    if visible.start.is_none() || staged.is_empty() {
                        println!("  light at {:?} yaw {yaw}: start {:?}, {} receivers in view", light.position, visible.start, staged.len());
                        continue;
                    }
                    part.set_frame_view(view, visible.start, false);
                    let desc = part.frame_toggled(H2FrameToggles::default());
                    let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
                    let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { lights: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
                    let changed = differing(&with, &off);
                    println!(
                        "  light at {:?} (radius {}, colour {:?}) yaw {yaw}: {} receivers in view, {changed} pixels change, {} draws, {} failed",
                        light.position,
                        light.shine.radius,
                        light.shine.diffuse,
                        staged.len(),
                        stats.draws,
                        stats.pipelines_failed
                    );
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: light pipelines failed: {:?}", stats.errors);
                    assert_eq!(stats.layout_mismatches, 0, "{scenario}: light layouts");
                    if changed > 0 {
                        chosen = Some((camera, visible, desc, with, off, changed));
                        break 'lights;
                    }
                }
            }
            let Some((camera, visible, desc, with, off, changed)) = chosen else { panic!("{scenario}: no light changed the picture from its own position") };
            let view = camera.view(SIZE);
            let at = |name: &str| desc.stages.iter().position(|stage| stage.name == name);
            let (albedo_at, lights_at, selfillum) = (at(LIGHT_ALBEDO_STAGE), at(LIGHT_STAGE), at("h2 self-illumination"));
            assert!(
                selfillum.is_some() && albedo_at == selfillum.map(|s| s + 1) && lights_at == selfillum.map(|s| s + 2),
                "{scenario}: the albedo then the diffuse stage follow self-illumination ({albedo_at:?}, {lights_at:?}, {selfillum:?})"
            );
            assert!(changed > 0);
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("lights", &with), ("lights_off", &off)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            // The controls: an emptied light stage changes nothing; toggled
            // off, no light stage.
            let mut emptied = desc.clone();
            for stage in emptied.stages.iter_mut().filter(|stage| stage.name == LIGHT_STAGE || stage.name == LIGHT_ALBEDO_STAGE) {
                stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
            }
            let (empty, _) = draw_desc(gpu, &mut caches, &emptied, &scene.scene, &visible.visible, &view);
            let empty_changed = differing(&empty, &off);
            println!("  control: {empty_changed} pixels change with the light stage emptied");
            assert_eq!(empty_changed, 0, "{scenario}: an empty light stage changed the picture");
            assert!(!part.frame_toggled(H2FrameToggles { lights: false, ..H2FrameToggles::default() }).stages.iter().any(|stage| stage.name == LIGHT_STAGE));
        }

        /// Lockout's one light volume is placed `dynamic only` (a sphere in
        /// cluster 11). Midship, the gate before, places its 13 `lightmaps
        /// only`: the game makes none of them (`light_new_from_scenario`).
        #[test]
        fn lockout_draws_its_dynamic_lights() {
            gate_lights("scenarios\\multi\\lockout\\lockout");
        }

        /// Coagulation (the user's blown-out bases and caves): 20 of its 21
        /// light volumes are placed `lightmaps only`, so no dynamic light
        /// comes from them (`light_new_from_scenario` M `0x8EB8E0` skips a
        /// placement whose `lightmap type` is 3 outside game modes 4 and
        /// 5); their light is in the lightmap already. The control: each
        /// of those placements' definitions would make a light were the
        /// placement not `lightmaps only`, so the placement alone drops it.
        #[test]
        fn coagulation_lightmaps_only_volumes_make_no_dynamic_light() {
            use blam_sim::objects::object_attachments_halo2::{Halo2LightSource, halo2_light_load, halo2_scenario_lights};
            let scenario = "scenarios\\multi\\halo\\coagulation\\coagulation";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let placed = halo2_scenario_lights(&level);
            let baked: Vec<usize> = placed.iter().filter(|l| l.lightmaps_only).map(|l| l.index).collect();
            assert_eq!(baked.len(), 20, "{baked:?}");
            let mut warnings = Vec::new();
            for light in placed.iter().filter(|l| l.lightmaps_only) {
                let definition = halo2_light_load(&provider, &light.tag, &mut warnings).expect("the light tag reads");
                assert!(definition.scenario_light_created(false), "control: volume {} would make a light but for its placement", light.index);
            }
            let from_baked: Vec<usize> = part
                .lights
                .iter()
                .filter_map(|l| match l.source {
                    Halo2LightSource::Scenario(i) if baked.contains(&i) => Some(i),
                    _ => None,
                })
                .collect();
            println!("{scenario}: {} dynamic lights composed, {} frustum left out", part.lights.len(), part.counts.frustum_lights);
            assert!(from_baked.is_empty(), "lightmaps-only volumes made dynamic lights: {from_baked:?}");
        }

        /// Lightmap shadows (G-H2b): the level's units cast; from 5 wu off a
        /// caster and 3 up, looking at it four ways, the frame stages its
        /// silhouette, the two blurs and the apply right before
        /// self-illumination, draws them with no failed pipeline, and the
        /// picture darkens against the frame without shadows. The
        /// controls: the generate stage emptied (a white map) changes
        /// nothing, the apply stage emptied changes nothing, and the frame
        /// toggled off stages no shadow.
        fn gate_shadows(scenario: &str) {
            use blam_render::render::render_lightmap_shadows_halo2::APPLY_STAGE;
            use blam_render::render::render_lightmap_shadows_halo2::BLUR_STAGE;
            use blam_render::render::render_lightmap_shadows_halo2::GENERATE_STAGE;
            use blam_render::render::render_lightmap_shadows_halo2::SHADOW_MIRROR;
            use blam_render::render::render_lightmap_shadows_halo2::SHADOW_RECEIVER;
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let c = part.counts;
            println!("{scenario}: {} objects; {} lightmap shadow casters, {} receivers; blur quad {:?}", c.objects, c.shadow_casters, c.shadow_receivers, part.shadow_blur);
            for note in part.notes.iter().filter(|note| note.contains("shadow")).take(8) {
                println!("  note: {note}");
            }
            assert!(c.shadow_casters > 0, "{scenario}: no object casts a lightmap shadow");
            assert!(part.shadow_blur.is_some(), "{scenario}: the blur blob did not build");
            for caster in part.shadows.casters() {
                assert_eq!(scene.scene.instances[caster.mirror as usize].tags, SHADOW_MIRROR);
                assert!(caster.receivers.iter().all(|&i| scene.scene.instances[i as usize].tags == SHADOW_RECEIVER));
            }
            let mut caches = caches_for(gpu);
            let mut chosen = None;
            'casters: for caster in part.shadows.casters().iter().take(16) {
                let c = caster.light.center;
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let position = [c[0] - 5.0 * yaw.cos(), c[1] - 5.0 * yaw.sin(), c[2] + 3.0];
                    let camera = FlyingCamera { position: point3d(position), yaw, pitch: -(3.5f32 / 5.0).atan(), fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                    let view = camera.view(SIZE);
                    assert!(!visible.visible.instances.iter().any(|(i, _)| *i == caster.mirror || caster.receivers.contains(i)), "a shadow copy reached the culled set");
                    if visible.start.is_none() {
                        continue;
                    }
                    part.set_frame_view(view, visible.start, false);
                    let desc = part.frame_toggled(H2FrameToggles::default());
                    if !desc.stages.iter().any(|stage| stage.name == APPLY_STAGE) {
                        println!("  caster {} yaw {yaw}: no shadow staged", caster.object);
                        continue;
                    }
                    let (with, stats) = draw_desc(gpu, &mut caches, &desc, &scene.scene, &visible.visible, &view);
                    let (off, _) = draw_desc(gpu, &mut caches, &part.frame_toggled(H2FrameToggles { shadows: false, ..H2FrameToggles::default() }), &scene.scene, &visible.visible, &view);
                    let changed = differing(&with, &off);
                    println!("  caster {} at {c:?} yaw {yaw}: {changed} pixels change, {} draws, {} failed", caster.object, stats.draws, stats.pipelines_failed);
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: shadow pipelines failed: {:?}", stats.errors);
                    assert_eq!(stats.layout_mismatches, 0, "{scenario}: shadow layouts");
                    if changed > 0 {
                        // Shadows only darken.
                        let brighter = with.as_chunks::<4>().0.iter().zip(off.as_chunks::<4>().0.iter()).filter(|(w, o)| w[..3].iter().zip(&o[..3]).any(|(p, q)| *p > q.saturating_add(2))).count();
                        assert_eq!(brighter, 0, "{scenario}: a shadow brightened {brighter} pixels");
                        chosen = Some((camera, visible, desc, with, off, changed));
                        break 'casters;
                    }
                }
            }
            let Some((camera, visible, desc, with, off, changed)) = chosen else { panic!("{scenario}: no caster's shadow changed the picture") };
            let view = camera.view(SIZE);
            let names: Vec<&str> = desc.stages.iter().map(|stage| stage.name).collect();
            let selfillum = names.iter().position(|n| *n == "h2 self-illumination").expect("self-illumination");
            let first = names.iter().position(|n| *n == GENERATE_STAGE).expect("a generate stage");
            assert_eq!(&names[first..first + 4], [GENERATE_STAGE, BLUR_STAGE, BLUR_STAGE, APPLY_STAGE]);
            assert!(first < selfillum && names[first..selfillum].iter().all(|n| [GENERATE_STAGE, BLUR_STAGE, APPLY_STAGE].contains(n)), "{scenario}: the shadow stages sit right before self-illumination");
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("shadows", &with), ("shadows_off", &off)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            assert!(changed > 0);
            // The controls: no silhouette (a white map) and no receiver each
            // leave the picture as it was.
            let emptied = |name: &str| {
                let mut copy = desc.clone();
                for stage in copy.stages.iter_mut().filter(|stage| stage.name == name) {
                    let own = stage.view.as_ref().map_or(view, |v| v.view);
                    stage.view = Some(Arc::new(StageView { view: own, visible: Some(VisibleSet { instances: Vec::new(), objects: Vec::new() }), viewport: None }));
                }
                copy
            };
            for name in [GENERATE_STAGE, APPLY_STAGE] {
                let (empty, _) = draw_desc(gpu, &mut caches, &emptied(name), &scene.scene, &visible.visible, &view);
                let empty_changed = differing(&empty, &off);
                println!("  control: {empty_changed} pixels change with {name} emptied");
                assert_eq!(empty_changed, 0, "{scenario}: an emptied {name} stage changed the picture");
            }
            assert!(!part.frame_toggled(H2FrameToggles { shadows: false, ..H2FrameToggles::default() }).stages.iter().any(|stage| stage.name == APPLY_STAGE));
        }

        /// 06a's first BSP: its placed Marines, Elites and vehicles cast.
        #[test]
        fn sentinelwalls_06a_draws_its_lightmap_shadows() {
            gate_shadows("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls");
        }

        /// The rest poses gate (G-H2c): the level composed with rest poses
        /// and without. Posed, some objects take a pose (a placed biped
        /// among them) and the notes say why the rest keep their default;
        /// unposed, none does, and both place the same objects at the same
        /// instances. A posed biped's mesh differs from its default-pose
        /// mesh, and drawn (no failed pipeline) the picture differs where
        /// it stands: the must-fail control, a pose that changes nothing.
        /// The controls that must agree: an object left unposed has the
        /// same vertices in both scenes, and the unposed scene drawn twice
        /// changes no pixel.
        fn gate_rest_poses(scenario: &str) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let posed_scene = build_halo2_level_scene_posed(&level, &source, &assembly, true);
            let bind_scene = build_halo2_level_scene_posed(&level, &source, &assembly, false);
            let posed = posed_scene.halo2.as_ref().expect("a Halo 2 part");
            let bind = bind_scene.halo2.as_ref().expect("a Halo 2 part");
            let kind_of = |object: usize| level.objects.get(object).and_then(|o| level.scenario.placements.get(o.placement as usize)).map(|p| p.kind);
            let mut by_kind: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
            for &(_, object) in &posed.posed_objects {
                *by_kind.entry(format!("{:?}", kind_of(object))).or_default() += 1;
            }
            println!("{scenario}: {} objects, {} posed ({} posed models) {by_kind:?}; unposed scene: {} posed", posed.counts.objects, posed.counts.objects_posed, posed.counts.posed_models, bind.counts.objects_posed);
            for note in posed.notes.iter().filter(|note| note.contains("pose")).take(12) {
                println!("  note: {note}");
            }
            assert!(posed.counts.objects_posed > 0, "{scenario}: no object took a rest pose");
            assert_eq!(posed.counts.objects_posed, posed.posed_objects.len());
            assert_eq!(bind.counts.objects_posed, 0, "{scenario}: the unposed scene posed an object");
            assert!(bind.posed_objects.is_empty());
            assert_eq!(posed.counts.objects, bind.counts.objects);
            assert_eq!(posed.objects, bind.objects, "{scenario}: the objects sit at the same instances");
            let vertices = |scene: &LevelScene, instance: u32| Arc::clone(&scene.scene.meshes[scene.scene.instances[instance as usize].mesh.0 as usize].desc.vertices);
            let bipeds: Vec<(u32, usize)> = posed.posed_objects.iter().copied().filter(|&(_, object)| kind_of(object) == Some(ObjectType::Biped)).collect();
            assert!(!bipeds.is_empty(), "{scenario}: no placed biped took a rest pose");
            for &(instance, object) in &bipeds {
                assert_ne!(vertices(&posed_scene, instance), vertices(&bind_scene, instance), "{scenario}: biped {object}'s posed mesh is its default pose");
            }
            // The control that must agree: an object left unposed.
            let unposed = posed.objects.clone().find(|instance| !posed.posed_objects.iter().any(|(i, _)| i == instance));
            if let Some(instance) = unposed {
                assert_eq!(vertices(&posed_scene, instance), vertices(&bind_scene, instance), "{scenario}: an unposed object's mesh changed");
            }
            let mut posed_caches = caches_for(gpu);
            let mut bind_caches = caches_for(gpu);
            let mut chosen = None;
            'bipeds: for &(instance, object) in bipeds.iter().take(24) {
                let t = posed_scene.scene.instances[instance as usize].transform;
                let at = [t[9], t[10], t[11] + 0.6];
                for yaw in [0.0f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_2] {
                    let position = [at[0] - 2.5 * yaw.cos(), at[1] - 2.5 * yaw.sin(), at[2] + 0.3];
                    let camera = FlyingCamera { position: point3d(position), yaw, pitch: -(0.3f32 / 2.5).atan(), fov_y: 0.0, speed: 1.0 };
                    let mut state = CameraClusterState::default();
                    let visible = visible_level(&level, &posed_scene, &camera, SIZE, false, &mut state);
                    if visible.start.is_none() || !visible.visible.instances.iter().any(|(i, _)| *i == instance) {
                        continue;
                    }
                    let view = camera.view(SIZE);
                    posed.set_frame_view(view, visible.start, false);
                    let (with, stats) = draw_desc(gpu, &mut posed_caches, &posed.frame_toggled(H2FrameToggles::default()), &posed_scene.scene, &visible.visible, &view);
                    bind.set_frame_view(view, visible.start, false);
                    let bind_desc = bind.frame_toggled(H2FrameToggles::default());
                    let (without, bind_stats) = draw_desc(gpu, &mut bind_caches, &bind_desc, &bind_scene.scene, &visible.visible, &view);
                    assert_eq!(stats.pipelines_failed, 0, "{scenario}: posed pipelines failed: {:?}", stats.errors);
                    assert_eq!(bind_stats.pipelines_failed, 0, "{scenario}: default-pose pipelines failed: {:?}", bind_stats.errors);
                    let changed = differing(&with, &without);
                    println!("  biped {object} yaw {yaw}: {changed} pixels change, {} draws", stats.draws);
                    if changed > 0 {
                        // The control that must agree: the same frame drawn again.
                        let (again, _) = draw_desc(gpu, &mut bind_caches, &bind_desc, &bind_scene.scene, &visible.visible, &view);
                        assert_eq!(differing(&without, &again), 0, "{scenario}: the default-pose frame does not repeat");
                        chosen = Some((with, without, changed));
                        break 'bipeds;
                    }
                }
            }
            let Some((with, without, changed)) = chosen else { panic!("{scenario}: no posed biped changed the picture") };
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                for (suffix, pixels) in [("rest_pose", &with), ("rest_pose_off", &without)] {
                    if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                        let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_{suffix}.png")));
                    }
                }
            }
            assert!(changed > 0);
        }

        /// 06a's placed Marines and Elites stand in their idle.
        #[test]
        fn sentinelwalls_06a_draws_its_rest_poses() {
            gate_rest_poses("scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls");
        }

        #[test]
        fn headlong_draws_its_sun_flare() {
            gate_lens_flares("scenarios\\multi\\headlong\\headlong");
        }

        #[test]
        fn waterworks_draws_its_sun_flare() {
            gate_lens_flares("scenarios\\multi\\waterworks\\waterworks");
        }

        /// The sun glow (H2-SUN, `suns_draw`) on 03a's BSP 1 from the
        /// user's rooftop (-514.99, -485.50, 56.09): `bsp2.sky`'s light
        /// carries `sun_earthcity`, a `sun` flare, so one sun is placed; its
        /// chain sits after the bloom, right before the gamma's resolve, and
        /// draws without a failed pipeline. Looking at the sun the picture
        /// is brighter with it than without (the disk and halo add), and
        /// with the sun 16° off the axis (the user's view) it still adds.
        /// The controls: the mask's draw left out (the sky not seen, as
        /// behind a wall) changes nothing; turned away there is no chain.
        #[test]
        fn oldmombasa_03a_draws_its_sun_glow() {
            use blam_sim::scenario::scenario_zone_sets::BspSelection;
            use blam_render::render::render_lens_flares_halo2::flare_camera;
            use blam_render::render::render_sun_glow_halo2::SUN_GLOW_STAGE_NAMES;
            let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, Some(BspSelection::SingleBsp(1)), &CreationOptions::default()).expect("03a loads");
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let table = part.sun_glow.table.as_ref().expect("03a's skies carry a sun flare");
            println!("03a: {} sun lights (skies {:?})", table.sources.len(), table.sources.iter().map(|s| s.sky).collect::<Vec<_>>());
            let is_glow = |name: &str| SUN_GLOW_STAGE_NAMES.contains(&name);
            let position = blam_tags::math::RealPoint3d { x: -514.99, y: -485.50, z: 56.09 };
            let mut caches = caches_for(gpu);
            let sum = |pixels: &[u8]| pixels.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
            // Find the sun of the sky the rooftop's fog draws.
            let probe = FlyingCamera { position, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &probe, SIZE, false, &mut state);
            part.set_frame_view(probe.view(SIZE), visible.start, false);
            let fog = part.view_fog(&part.frame_inputs());
            let sky = fog.sky.filter(|_| fog.draw_sky).expect("the rooftop draws a sky");
            let sun = table.sources.iter().find(|s| s.sky == sky).expect("the rooftop's sky has a sun");
            let d = sun.direction(&flare_camera(&probe.view(SIZE)));
            let flat = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let (yaw, pitch) = (d[1].atan2(d[0]), d[2].atan2(flat));
            let shoot = |camera: &FlyingCamera, caches: &mut ResourceCaches| {
                let view = camera.view(SIZE);
                let mut state = CameraClusterState::default();
                let visible = visible_level(&level, &scene, camera, SIZE, false, &mut state);
                part.set_frame_view(view, visible.start, false);
                let frame = part.frame_toggled(H2FrameToggles::default());
                let mut bare = frame.clone();
                bare.stages.retain(|s| !is_glow(s.name));
                let (with, stats) = draw_desc(gpu, caches, &frame, &scene.scene, &visible.visible, &view);
                let (without, _) = draw_desc(gpu, caches, &bare, &scene.scene, &visible.visible, &view);
                (frame, with, without, stats, visible, view)
            };
            for (label, camera) in [("at the sun", FlyingCamera { yaw, pitch, ..probe }), ("16° off", FlyingCamera { yaw: yaw + 0.288, pitch: pitch - 0.155, ..probe })] {
                let (frame, with, without, stats, visible, view) = shoot(&camera, &mut caches);
                let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
                let first = names.iter().position(|n| is_glow(n)).unwrap_or_else(|| panic!("{label}: no sun glow stages: {names:?}"));
                let last = names.iter().rposition(|n| is_glow(n)).expect("the halo");
                let composite = names.iter().position(|n| *n == "h2 bloom composite").expect("the bloom");
                assert!(composite < first && names[last + 1] == "resolve" && names[last + 2] == "h2 gamma", "{label}: the glow follows the bloom, before the gamma: {names:?}");
                assert_eq!(stats.pipelines_failed, 0, "{label}: {:?}", stats.errors);
                assert_eq!(stats.layout_mismatches, 0, "{label}");
                let changed = differing(&with, &without);
                println!("  {label}: {changed} pixels change with the glow, sum {} → {}", sum(&without), sum(&with));
                if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                    let slug = label.replace([' ', '°'], "_");
                    for (suffix, pixels) in [("with", &with), ("without", &without)] {
                        if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], pixels.clone()) {
                            let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_03a_sun_glow_{slug}_{suffix}.png")));
                        }
                    }
                }
                assert!(changed > 50, "{label}: the sun glow changed {changed} pixels");
                assert!(sum(&with) > sum(&without), "{label}: the glow adds");
                // The control: the mask's draw left out, the chain adds
                // nothing.
                let mut unmasked = frame.clone();
                for stage in &mut unmasked.stages {
                    if stage.name == SUN_GLOW_STAGE_NAMES[0]
                        && let Some(own) = stage.view.as_mut()
                    {
                        *own = Arc::new(StageView { view: own.view, visible: Some(VisibleSet::default()), viewport: None });
                    }
                }
                let mut bare = frame.clone();
                bare.stages.retain(|s| !is_glow(s.name));
                let (hidden, _) = draw_desc(gpu, &mut caches, &unmasked, &scene.scene, &visible.visible, &view);
                let (without, _) = draw_desc(gpu, &mut caches, &bare, &scene.scene, &visible.visible, &view);
                assert_eq!(differing(&hidden, &without), 0, "{label}: a sun nothing shows draws no glow");
            }
            // Turned away: no chain.
            let away = FlyingCamera { yaw: yaw + std::f32::consts::PI, pitch: -pitch, ..probe };
            let mut state = CameraClusterState::default();
            let visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away.view(SIZE), visible.start, false);
            assert!(!part.frame_toggled(H2FrameToggles::default()).stages.iter().any(|s| is_glow(s.name)), "a sun behind the eye draws no glow");
        }

        /// The levels whose light palette names a light with a `lens flare`
        /// (`frustum_red` → `emerg_flare`, turf's fire and hinge light,
        /// street_sweeper's hanging light, 01a's spot), by a scan of the kit's
        /// tag strings; whether a placement uses one is what the gate prints.
        #[test]
        fn scenario_lights_draw_their_flares() {
            gate_light_flares(&[
                "scenarios\\multi\\waterworks\\waterworks",
                "scenarios\\multi\\midship\\midship",
                "scenarios\\multi\\halo\\warlock\\warlock",
                "scenarios\\multi\\turf\\turf",
                "scenarios\\multi\\street_sweeper\\street_sweeper",
                "scenarios\\solo\\01a_tutorial\\01a_tutorial",
            ]);
        }

        /// Decorators (H2-D): a camera framing the first decorator instance
        /// (3 wu back and 1.5 up from its bounds' centre, looking at it)
        /// gathers its leaf and draws it with no failed pipeline; the
        /// control, the same frame with the gather emptied, must differ.
        fn gate_decorators(scenario: &str, level: &Level, scene: &LevelScene, part: &Halo2Part, gpu: &blam_render::rasterizer::rasterizer::Gpu, caches: &mut ResourceCaches) {
            let counts = part.counts;
            println!(
                "  decorators: {} placements, {} drawn, {} instances, {} materials",
                counts.decorator_placements, counts.decorators_drawn, counts.decorator_instances, counts.decorator_materials
            );
            if part.decorators.is_empty() {
                println!("  decorators: none in {scenario}");
                return;
            }
            let octree = part.decorator_octree.as_ref().expect("the decorators' octree");
            let framing = |instance: u32| {
                let placed = &scene.scene.instances[instance as usize];
                let bounds = scene.scene.meshes[placed.mesh.0 as usize].desc.bounds;
                let centre = blam_sim::math::bounds::transform_point(&placed.transform, bounds.center());
                let look = [3.0f32, 0.0, -1.5];
                let length = (look[0] * look[0] + look[2] * look[2]).sqrt();
                (centre, FlyingCamera { position: point3d([centre[0] - 3.0, centre[1], centre[2] + 1.5]), yaw: 0.0, pitch: (look[2] / length).asin(), fov_y: 0.0, speed: 1.0 })
            };
            // The first of up to 256 decorator instances whose leaf the
            // gather keeps from its framing camera; each miss's numbers
            // printed for the first.
            let mut chosen = None;
            for instance in part.decorators.clone().take(256) {
                let (centre, camera) = framing(instance);
                let gathered = gather_decorators(octree, &part.decorator_cells, &camera.view(SIZE));
                if gathered.contains(&instance) {
                    chosen = Some((instance, camera));
                    break;
                }
                if instance == part.decorators.start {
                    let leaf = part.decorator_cells.iter().find(|(_, list)| list.contains(&instance)).map(|(cell, _)| *cell);
                    let planes: Vec<[f32; 4]> = camera.view(SIZE).frustum().iter().map(|p| [-p[0], -p[1], -p[2], -p[3]]).collect();
                    let leaves = octree.visible_cells(camera.view(SIZE).position, &planes);
                    let box_only = octree.visible_cells(camera.view(SIZE).position, &[]);
                    println!(
                        "  decorator gather miss: instance {instance} centre {centre:?} leaf {leaf:?}, {} leaves in view ({} in the box alone), leaf corner {:?}, {} gathered",
                        leaves.len(),
                        box_only.len(),
                        box_only.iter().find(|(cell, _)| Some(*cell) == leaf).map(|(_, corner)| *corner),
                        gathered.len()
                    );
                }
            }
            let Some((instance, camera)) = chosen else { panic!("{scenario}: no decorator's leaf is gathered from its framing camera") };
            let mut state = CameraClusterState::default();
            let seen = visible_level(level, scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, seen.start, true);
            // Gathered (the game's leaves, not the walk): the instance is in
            // a decorator stage's own list.
            let desc = part.frame_options(false, true, true);
            let in_view = desc.stages.iter().filter(|stage| stage.name == "h2 decorators").any(|stage| stage.view.as_ref().and_then(|v| v.visible.as_ref()).is_some_and(|v| v.instances.iter().any(|(i, _)| *i == instance)));
            let (with, stats) = draw_desc(gpu, caches, &desc, &scene.scene, &seen.visible, &view);
            let (bare, _) = draw_desc(gpu, caches, &part.frame_options(false, true, false), &scene.scene, &seen.visible, &view);
            let changed = differing(&with, &bare);
            println!("  decorator view: instance {instance} in view {in_view}, {} draws, {} failed, errors {:?}; {changed} pixels change without the decorators", stats.draws, stats.pipelines_failed, stats.errors.iter().take(4).collect::<Vec<_>>());
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_decorators.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: decorator pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: decorator layouts");
            assert!(in_view && changed > 0, "{scenario}: the decorator framed changed nothing");
        }

        /// Water (H2-D): a camera 3 wu above the water's plane over the
        /// first structure cluster, looking down a little, every cluster
        /// drawn: the frame draws the grid with no failed pipeline; the
        /// control, the frame with the water stage empty, must differ.
        fn gate_water(scenario: &str) {
            let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                return;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            let definitions = crate::core::bundled::locate_definitions_root();
            let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
            let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let water = level.bsps.iter().find_map(|b| assembly.bsp(b.index).and_then(|a| a.water.clone())).expect("a drawn water definition");
            println!("{scenario}: water {:?} at height {}, fov {}, composed {}", water.shader.as_ref().map(|s| &s.path), water.height, water.fov, part.counts.water);
            for note in part.notes.iter().filter(|n| n.starts_with("water")) {
                println!("  note: {note}");
            }
            let instance = part.water.expect("the water grid composed");
            // Over open water: of a 5 × 5 grid over each cluster's bounds, the
            // first point 3 wu above the plane that is in a cluster with
            // nothing of the collision down to just above the plane (the
            // seabed under it does not count).
            use blam_sim::physics::collision_bsp::CollisionTestFlags;
            let mut tried = 0;
            let open = scene.origins.iter().enumerate().find_map(|(i, origin)| {
                let InstanceOrigin::Cluster { bsp, .. } = origin else { return None };
                let bounds = scene.scene.meshes[scene.scene.instances[i].mesh.0 as usize].desc.bounds;
                let mask = BspMask::single(*bsp);
                (0..25).find_map(|k| {
                    let along = |axis: usize, step: usize| bounds.min[axis] + (bounds.max[axis] - bounds.min[axis]) * (step as f32 + 0.5) / 5.0;
                    let point = point3d([along(0, k % 5), along(1, k / 5), water.height + 3.0]);
                    tried += 1;
                    level.collision.cluster_at(mask, point)?;
                    let down = blam_tags::math::RealVector3d { i: 0.0, j: 0.0, k: -2.95 };
                    level.collision.test_vector(mask, point, down, CollisionTestFlags::front_facing()).is_none().then_some(point)
                })
            });
            println!("  water camera: {tried} points tried, found {open:?}");
            let Some(position) = open else { panic!("{scenario}: no cluster column over open water") };
            let camera = FlyingCamera { position, yaw: 0.0, pitch: -0.3, fov_y: 0.0, speed: 1.0 };
            let mut state = CameraClusterState::default();
            let seen = visible_level(&level, &scene, &camera, SIZE, true, &mut state);
            let view = camera.view(SIZE);
            part.set_frame_view(view, seen.start, true);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (with, stats) = draw_desc(gpu, &mut caches, &part.frame_options(false, true, true), &scene.scene, &seen.visible, &view);
            let (bare, _) = draw_desc(gpu, &mut caches, &part.frame_options(false, false, true), &scene.scene, &seen.visible, &view);
            let changed = differing(&with, &bare);
            println!("  water view: instance {instance}, {} draws, {} failed, {} layout mismatches, errors {:?}; {changed} pixels change without the water", stats.draws, stats.pipelines_failed, stats.layout_mismatches, stats.errors.iter().take(4).collect::<Vec<_>>());
            // Where it fails: the water stage's own draws and triangles (with
            // less without), any pixel it moves at all, and two probes with
            // the stage's state replaced: (a) no cull, depth always, no
            // blend — whether the grid reaches the screen; (b) the same with
            // the reversed depth test — whether the scene hides it. (a) > 0
            // with the real frame 0 says the pass's own cull, depth or blend
            // (or its colour matching the frame it refracts) is why.
            let (_, bare_stats) = draw_desc(gpu, &mut caches, &part.frame_options(false, false, true), &scene.scene, &seen.visible, &view);
            let any = with.as_chunks::<4>().0.iter().zip(bare.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
            println!(
                "  water stage: {} draws, {} triangles more than without; {any} pixels differ at all; reflection stages in frame: {:?}",
                stats.draws.saturating_sub(bare_stats.draws),
                stats.triangles.saturating_sub(bare_stats.triangles),
                part.frame_options(false, true, true).stages.iter().map(|stage| stage.name).filter(|name| name.contains("water")).collect::<Vec<_>>()
            );
            let probe = |compare: wgpu::CompareFunction, caches: &mut ResourceCaches| {
                use blam_render::rasterizer::rasterizer_states::CompareKey;
                use blam_render::rasterizer::rasterizer_states::CullKey;
                use blam_render::rasterizer::rasterizer_states::PassState;
                let mut desc = part.frame_options(false, true, true);
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.entry == entries::WATER) {
                    stage.state_override = Some(PassState { depth_compare: CompareKey::new(compare), cull: CullKey::NONE, depth_write: false, ..PassState::opaque() });
                }
                let (pixels, _) = draw_desc(gpu, caches, &desc, &scene.scene, &seen.visible, &view);
                differing(&pixels, &bare)
            };
            // The target's alpha right before the water draws (after layer 6
            // or the alpha clear), and what the water changes: the frame cut
            // just before and just after the `h2 water` stage.
            {
                let full = part.frame_options(false, true, true);
                if let Some(at) = full.stages.iter().position(|stage| stage.entry == entries::WATER) {
                    let cut = |end: usize| FrameDesc { stages: full.stages[..end].to_vec(), ..full.clone() };
                    let (before, _) = draw_desc(gpu, &mut caches, &cut(at), &scene.scene, &seen.visible, &view);
                    let (after, _) = draw_desc(gpu, &mut caches, &cut(at + 1), &scene.scene, &seen.visible, &view);
                    let alphas: Vec<u8> = before.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
                    let zero = alphas.iter().filter(|a| **a == 0).count();
                    let mean = alphas.iter().map(|a| f64::from(*a)).sum::<f64>() / alphas.len().max(1) as f64;
                    let moved = before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count();
                    println!(
                        "  water alpha before the draw: mean {mean:.1}, {zero} pixels at 0; the draw moves {moved} pixels; stages before it: {:?}",
                        full.stages[..at].iter().rev().take(4).map(|stage| stage.name).collect::<Vec<_>>()
                    );
                }
            }
            let reaches = probe(wgpu::CompareFunction::Always, &mut caches);
            let tested = probe(blam_render::rasterizer::rasterizer_render_targets::DEPTH_COMPARE, &mut caches);
            println!("  water probes: (a) no cull, depth always, no blend: {reaches} pixels; (b) depth tested: {tested} pixels");
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let name = scenario.rsplit('\\').next().unwrap_or("halo2");
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], with) {
                    let _ = image.save(std::path::Path::new(&dir).join(format!("level_h2_{name}_water.png")));
                }
            }
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: water pipelines failed: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{scenario}: water layout");
            assert!(changed > 0, "{scenario}: the water changed nothing");
        }

        #[test]
        fn zanzibar_draws_its_water() {
            gate_water("scenarios\\multi\\zanzibar\\zanzibar");
        }

        #[test]
        fn ascension_draws_its_lightmapped_structure() {
            gate_level("scenarios\\multi\\ascension\\ascension", true);
        }

        #[test]
        fn oldmombasa_03a_draws_its_lightmapped_structure() {
            gate_level("scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa", true);
        }

        #[test]
        fn highcharity_07a_draws_its_lightmapped_structure() {
            gate_level("scenarios\\solo\\07a_highcharity\\07a_highcharity", true);
        }
    }
}

/// P3-F1: one Halo 2 object built alone against the level build (07a).
#[cfg(test)]
mod object_builder_tests {
    use blam_render::render::views::render_player_view_halo2::*;
    use blam_sim::render::render_objects_static_lighting_halo2::H2ObjectLighting;
    use blam_render::render::render_picking::Picked;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use std::collections::HashMap;
    #[allow(unused_imports)]
    use std::sync::{Arc, Mutex, OnceLock};
    #[allow(unused_imports)]
    use blam_sim::physics::collisions::LeafLocator as _;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_level_assembly_halo2::Halo2LevelAssembly;
    #[allow(unused_imports)]
    use blam_sim::scenario::scenario_zone_state::Level;
    #[allow(unused_imports)]
    use blam_render::render::render_structure::LevelScene;
    #[allow(unused_imports)]
    use blam_render::render::render_structure_halo2::H2InstanceData;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::LevelSource;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::Instance;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshPart;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::PickId;

    const SCENARIO: &str = "scenarios\\solo\\07a_highcharity\\07a_highcharity";

    /// 07a loaded, assembled and composed as the app does; `None` (and a
    /// skip line) without the kit.
    fn highcharity() -> Option<(Level, LevelSource, Halo2LevelAssembly, LevelScene)> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", SCENARIO.replace('\\', "/")));
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        let level = level_load(&provider, SCENARIO, None, &CreationOptions::default()).expect("07a loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        Some((level, source, assembly, scene))
    }

    /// An instance as a comparable string, its mesh id and pick left out,
    /// with its mesh's content (layout, vertex and index bytes, bounds, each
    /// part's range, kind and sort; material ids are the builder's own).
    fn instance_key(scene: &Scene, instance: &Instance) -> String {
        let desc = &scene.meshes[instance.mesh.0 as usize].desc;
        let parts: Vec<String> = desc.parts.iter().map(|p| format!("{:?}", MeshPart { material: MaterialId(0), ..p.clone() })).collect();
        let plain = Instance { mesh: MeshId(0), pick: PickId::object(0), ..instance.clone() };
        format!("{plain:?} | {:?} | {:?} | {:?} | {:?} | {parts:?}", desc.layout, desc.vertices, desc.indices, desc.bounds)
    }

    /// What an object's instance data carries, comparable.
    fn data_key(data: &H2InstanceData) -> String {
        // Not `geometry_id`: a per-load handle (`NEXT_MODEL_GEOMETRY_ID`) that keys
        // the panel's inputs, different for every builder by construction.
        let state = data.object.as_ref().map(|s| (s.change.as_ref().map(|c| c.1), s.functions.is_some()));
        format!("{:?} | {state:?} | {} {}", data.lighting, data.lightmap.is_some(), data.light.is_some())
    }

    /// Every 07a object built alone (a fresh patch builder, its own
    /// caches and materials) gives the instance and instance data the level
    /// build gave it; the control, another placement's build, differs.
    #[test]
    fn one_object_built_alone_matches_the_level_build() {
        let Some((level, source, assembly, mut scene)) = highcharity() else { return };
        let (objects, instances, posed) = {
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            (part.objects.clone(), Arc::clone(&part.instances), part.posed_objects.clone())
        };
        let mut placed: HashMap<usize, u32> = HashMap::new();
        for at in objects {
            if let Picked::Object(i) = scene.scene.instances[at as usize].pick.decode() {
                placed.insert(i as usize, at);
            }
        }
        let tag_source = source.tag_source();
        let mut builder = H2ObjectBuilder::for_patch(&tag_source, &source, Arc::clone(&instances), &scene, true);
        let table = Arc::clone(&instances.read().unwrap_or_else(std::sync::PoisonError::into_inner));
        let (mut drawn, mut posed_alone) = (0usize, 0usize);
        let mut keys: Vec<(usize, String)> = Vec::new();
        for index in 0..level.objects.len() {
            let object = &level.objects[index];
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            let alone = h2_build_level_object(&mut builder, &level, index, placement, object, assembly.object_lights.get(index), &mut scene);
            assert_eq!(alone.index, index);
            match (&alone.instance, placed.get(&index)) {
                (Some(a), Some(&at)) => {
                    drawn += 1;
                    assert_eq!(a.pick, PickId::object(index as u32), "object {index}: its pick");
                    let key = instance_key(&scene.scene, a);
                    assert_eq!(key, instance_key(&scene.scene, &scene.scene.instances[at as usize]), "object {index}: built alone differs from the level build");
                    let full = table.get(&at).expect("the level build's data");
                    assert_eq!(data_key(&alone.data), data_key(full), "object {index}: its instance data");
                    assert_eq!(alone.posed, posed.iter().any(|(i, o)| *i == at && *o == index), "object {index}: its rest pose");
                    posed_alone += usize::from(alone.posed);
                    let record = alone.record.as_ref().expect("a drawn object's record");
                    assert_eq!((record.object, record.transform), (index, a.transform));
                    keys.push((index, key));
                }
                (None, None) => {}
                (a, f) => panic!("object {index}: alone drew {}, the level build drew {}", a.is_some(), f.is_some()),
            }
        }
        println!("07a: {} objects, {drawn} drawn alone and matched, {posed_alone} in their rest pose; builder notes: {:?}", level.objects.len(), builder.notes().iter().take(6).collect::<Vec<_>>());
        assert!(drawn > 20, "07a draws its objects: {drawn}");
        // The control: another placement's build is not this one's.
        let position = |i: usize| level.scenario.placements[level.objects[i].placement as usize].position;
        let pair = keys.windows(2).find(|w| position(w[0].0) != position(w[1].0)).expect("two objects at different positions");
        assert_ne!(pair[0].1, pair[1].1, "objects {} and {}: different placements build differently", pair[0].0, pair[1].0);
    }

    /// The lighting context's sample is the assembly's record for every
    /// 07a object; the controls: two objects' records differ, and an object
    /// moved 2 units samples another point (and builds moved by exactly 2).
    #[test]
    fn one_object_lighting_sample_matches_the_assembly() {
        let Some((level, source, assembly, mut scene)) = highcharity() else { return };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let mut lighting = H2ObjectLighting::new(&level, &provider);
        assert_eq!(assembly.object_lights.len(), level.objects.len());
        for (index, expected) in assembly.object_lights.iter().enumerate() {
            let sample = lighting.sample_level_object(&level, &provider, index).expect("an object");
            assert_eq!(&sample, expected, "object {index}: its sample");
        }
        assert!(
            (1..level.objects.len()).any(|j| assembly.object_lights[j].lighting != assembly.object_lights[0].lighting),
            "07a's objects are not all lit alike"
        );
        let hits = assembly.object_lights.iter().filter(|l| l.hit.is_some()).count();
        println!("07a: {} samples equal the assembly's ({hits} lightmap hits); warnings {:?}", level.objects.len(), lighting.warnings().iter().take(4).collect::<Vec<_>>());
        // The document's placement of a drawn object with a lightmap hit,
        // moved 2 units along x (the level itself is left as loaded).
        let instances = Arc::clone(&scene.halo2.as_ref().expect("a Halo 2 part").instances);
        let tag_source = source.tag_source();
        let mut builder = H2ObjectBuilder::for_patch(&tag_source, &source, instances, &scene, true);
        let own = |i: usize| (&level.scenario.placements[level.objects[i].placement as usize], &level.objects[i]);
        let index = (0..level.objects.len())
            .filter(|&i| assembly.object_lights[i].hit.is_some())
            .find(|&i| h2_build_level_object(&mut builder, &level, i, own(i).0, own(i).1, assembly.object_lights.get(i), &mut scene).instance.is_some())
            .expect("a drawn object with a lightmap hit");
        let (placement, object) = own(index);
        let before = h2_build_level_object(&mut builder, &level, index, placement, object, assembly.object_lights.get(index), &mut scene).instance.expect("drawn");
        let mut moved_placement = placement.clone();
        moved_placement.position.x += 2.0;
        let moved = lighting.sample(&level, &provider, &moved_placement, object);
        assert_ne!(moved.hit.map(|h| h.point), assembly.object_lights[index].hit.map(|h| h.point), "the moved object samples another point");
        let after = h2_build_level_object(&mut builder, &level, index, &moved_placement, object, Some(&moved), &mut scene);
        let after_instance = after.instance.expect("drawn");
        assert!((after_instance.transform[9] - before.transform[9] - 2.0).abs() < 1e-4, "moved 2 along x: {} → {}", before.transform[9], after_instance.transform[9]);
        assert_eq!(after_instance.transform[..9], before.transform[..9], "the axes stay");
        assert_eq!((after_instance.transform[10], after_instance.transform[11]), (before.transform[10], before.transform[11]));
        assert_eq!(after.data.lighting, Some(moved.lighting), "the moved object takes the new sample");
    }
}

#[cfg(test)]
mod shadow_selection_tests {
    use blam_render::render::views::render_player_view_halo2::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::render::render_lightmap_shadows_halo2::caster_alphas;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::render::render_lightmap_shadows_halo2::{halo2_casts_at_rest, halo2_shadow_castings_load};
    use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::game::GameId;
    use blam_tags::math::RealPoint3d;
    #[allow(unused_imports)]
    use blam_sim::physics::collisions::LeafLocator as _;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::LevelSource;

    /// F15 H2-SHADOW-POP (build f15-2129): 06a's dead grunt by the crates
    /// (≈ −458.5, 26.7, 55.0) lost and regained its shadow when the camera
    /// moved 0.13 units (−462.54, 25.79, 56.02 ↔ −462.41, 25.80, 56.04): the
    /// four-caster budget's cut fell between it and another caster. The game
    /// (`render_object_get_lightmap_shadow_alpha` M `0x6B66A0`) gives a
    /// killed biped no shadow three seconds after it last moved, so a body
    /// placed `dead` casts at neither camera, and the two cameras cast the
    /// same set. The controls: the same placement read alive is admitted by
    /// the rule, and 06a still has live casters, one of which casts from a
    /// camera 4 units behind it.
    #[test]
    fn kit_sentinelwalls_dead_grunt_casts_at_neither_camera() {
        let scenario = "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo2, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("06a loads");
        let assembly = halo2_level_assembly_with(&level, &provider, &Halo2AssemblyOptions::default());
        let mut warnings = Vec::new();
        let castings = halo2_shadow_castings_load(&provider, &level, &mut warnings);
        let source = LevelSource { host: crate::app::model_preview::load::render_host::render_host(), tags_root: tags, game: GameId::Halo2, definitions_root: definitions, kit_root: None };
        let scene = build_halo2_level_scene(&level, &source, &assembly);
        let part = scene.halo2.as_ref().expect("a Halo 2 part");
        let casters = part.shadows.casters();
        let placement_of = |object: usize| &level.scenario.placements[level.objects[object].placement as usize];
        // The grunt: the biped placed nearest the user's pointer.
        let grunt_at = [-458.5f32, 26.7, 55.04];
        let near = |object: usize| {
            let p = placement_of(object).position;
            ((p.x - grunt_at[0]).powi(2) + (p.y - grunt_at[1]).powi(2) + (p.z - grunt_at[2]).powi(2)).sqrt()
        };
        let grunt = (0..level.objects.len())
            .filter(|&o| placement_of(o).definition.as_ref().is_some_and(|d| d.group.eq_ignore_ascii_case("biped")))
            .min_by(|&a, &b| near(a).total_cmp(&near(b)))
            .expect("a biped");
        let placement = placement_of(grunt);
        let definition = placement.definition.as_ref().expect("a definition");
        println!("grunt: object {grunt}, {} at {:?}, {:.2} from the pointer, dead {}", definition.path, placement.position, near(grunt), placement.flags.dead);
        assert!(near(grunt) < 1.5, "the grunt stands by the pointer");
        assert!(definition.path.contains("grunt"), "{}", definition.path);
        assert!(placement.flags.dead, "the grunt is placed dead");
        let casting = castings[grunt].as_ref().expect("the grunt's shadow values");
        // The control: alive, the same placement would cast.
        assert!(halo2_casts_at_rest(casting.mode, &definition.group, placement.parent.is_some(), false), "the control: the grunt alive casts");
        assert!(!casters.iter().any(|c| c.object == grunt), "the dead grunt is no caster");
        let at = |x: f32, y: f32, z: f32, yaw: f32, pitch: f32| FlyingCamera { position: RealPoint3d { x, y, z }, yaw, pitch, ..FlyingCamera::default() }.view([1230, 784]);
        let on = |alphas: &[f32]| -> Vec<usize> { alphas.iter().enumerate().filter(|(_, a)| **a > 0.0).map(|(k, _)| k).collect() };
        for (yaw, pitch) in [(0.0f32, -0.12f32), (0.2, -0.24), (-0.1, -0.05)] {
            let first = caster_alphas(casters, &at(-462.54, 25.79, 56.02, yaw, pitch));
            let second = caster_alphas(casters, &at(-462.41, 25.80, 56.04, yaw, pitch));
            println!("yaw {yaw} pitch {pitch}: casting {:?} / {:?}", on(&first), on(&second));
        }
        // The control: live casters remain, and one casts from 4 units
        // behind it, looking at it.
        assert!(!casters.is_empty(), "06a's live units still cast");
        assert!(casters.iter().all(|c| !(placement_of(c.object).flags.dead && placement_of(c.object).definition.as_ref().is_some_and(|d| d.group.eq_ignore_ascii_case("biped")))), "no dead biped casts");
        let live = &casters[0];
        let c = live.light.center;
        let view = at(c[0] - 4.0, c[1], c[2] + 1.0, 0.0, -0.24);
        let alphas = caster_alphas(casters, &view);
        assert!(alphas[0] > 0.0, "the control: a live caster in front of the camera casts ({:?})", placement_of(live.object).definition.as_ref().map(|d| &d.path));
    }
}

/// POP-IN: a Halo 2 level reads each object definition's preview once. On
/// 05a_deltaapproach (BSP 0) its per-vertex lit sceneries and vehicles at
/// rest each build their own mesh, and each read the whole preview again.
/// The scene is the same either way (every mesh's vertices, indices and
/// parts; every instance's mesh and transform). Control: with the memo off,
/// every ask is a read. With `BLAM_TEST_H2EK`.
#[cfg(test)]
mod preview_memo {
    use blam_render::render::views::render_player_view_halo2::*;
    use blam_render::main::main_game::LevelRequest;
    use blam_render::main::main_game::load_level;
    #[allow(unused_imports)]
    use blam_sim::physics::collisions::LeafLocator as _;

    fn scene_print(scene: &blam_render::render::render_scene::Scene) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        for mesh in &scene.meshes {
            mesh.desc.vertices.hash(&mut h);
            mesh.desc.indices.hash(&mut h);
            mesh.desc.parts.len().hash(&mut h);
        }
        for instance in &scene.instances {
            instance.mesh.0.hash(&mut h);
            instance.transform.map(f32::to_bits).hash(&mut h);
        }
        h.finish()
    }

    #[test]
    fn each_object_preview_is_read_once_per_load() {
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo2);
        let file = tags.join("scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let run = |memo: bool| {
            PREVIEW_MEMO.set(memo);
            PREVIEW_ASKS.set(0);
            PREVIEW_READS.set(0);
            let started = std::time::Instant::now();
            let loaded = load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game: blam_tags::game::GameId::Halo2,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scenarios\\solo\\05a_deltaapproach\\05a_deltaapproach".to_owned(),
                document: None,
                selection: Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(0)),
            })
            .expect("05a loads");
            PREVIEW_MEMO.set(true);
            (scene_print(&loaded.scene.scene), PREVIEW_ASKS.get(), PREVIEW_READS.get(), started.elapsed(), loaded.scene.scene.meshes.len())
        };
        let (with, asks, reads, took, warned) = run(true);
        let (without, asks_off, reads_off, took_off, _) = run(false);
        println!("05a: memo {asks} asks, {reads} reads, {took:?}; without {asks_off} asks, {reads_off} reads, {took_off:?}");
        // TAG-LOAD: the tag store changes no preview: the same scene and
        // the same warnings with it off.
        crate::core::source::store::set_enabled(false);
        let (store_off, asks_store_off, reads_store_off, _, warned_off) = run(true);
        crate::core::source::store::set_enabled(true);
        assert_eq!(with, store_off, "the scene is the same without the tag store");
        assert_eq!((asks, reads, warned), (asks_store_off, reads_store_off, warned_off), "the same previews without the tag store");
        assert_eq!(with, without, "the scene is the same with the memo");
        assert_eq!(asks, asks_off);
        assert!(reads < asks, "a definition asked for again is not read again");
        assert_eq!(reads_off, asks_off, "control: without the memo every ask reads");
    }
}