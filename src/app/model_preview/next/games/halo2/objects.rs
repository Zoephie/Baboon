//! Halo 2 objects at rest in a level (G-H2d): their markers in the rest pose
//! (`objects::object_rest_pose_halo2::posed_markers`), the lens flares they
//! submit (`render::render_lens_flares_halo2::{object_flares,
//! object_flare_submit}`) and their lighting one object at a time
//! (`render::render_objects_static_lighting_halo2::H2ObjectLighting`) are
//! the engine's; this keeps the kit test that draws the flares.

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use blam_tags::math::real_math::unit_or_unchanged as normalize;

    /// Object flares in kit levels (G-H2d): of levels whose scenery palette
    /// names fire scenery (each attaching a `lens_flare`), each prints its
    /// objects' flares; on each that composes one, from 2, 4 or 8 wu off the
    /// flare (along its forward, then four level directions a little above,
    /// straight up, then the four steeply above; inside a cluster of the
    /// active BSPs, the line back clear of the structure), looking back at
    /// it, that flare's reflections alone change the picture against the
    /// frame without flares (each try printed), with no failed pipeline.
    /// The control (must agree on 0): the same view turned away.
    ///
    /// A level where views were drawn and none sees a flare fails. A level
    /// where no eye passes the camera checks (each rejection counted and
    /// printed: outside every active cluster, the line back blocked, no
    /// starting cluster) has nothing to judge and is reported, not passed
    /// (G-H2f: 06b drew none of 14 flares from 15 eyes each; its palette
    /// names no fire scenery, its flares are weapons' and units'
    /// attachments `[inferred: tag strings]`). One level must compose an
    /// object flare AND one must be seen.
    #[cfg(target_os = "macos")]
    #[test]
    fn object_flares_draw() {
        use std::sync::Arc;

        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::physics::collisions::LeafLocator as _;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;

        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
        use blam_render::render::render_lens_flares_halo2::LENS_FLARE_STAGE;
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::views::render_player_view_halo2::H2FrameToggles;
        use blam_render::render::views::render_player_view_halo2::build_halo2_level_scene;
        use blam_render::render::render_structure::point3d;
        use blam_render::render::views::render_player_view::LevelSource;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::FrameDesc;
        use blam_render::render::render::FrameStats;
        use blam_render::render::render_stages::StageView;
        use blam_render::render::render::run_frame;

        const SIZE: [u32; 2] = [640, 360];
        fn draw(gpu: &blam_render::rasterizer::rasterizer::Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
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

        let scenarios = [
            "scenarios\\multi\\turf\\turf",
            "scenarios\\multi\\elongation\\elongation",
            "scenarios\\solo\\06b_floodzone\\06b_floodzone",
            "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa",
        ];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let mut composed_levels = 0usize;
        let mut seen_levels = 0usize;
        let mut levels = 0usize;
        for scenario in scenarios {
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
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
            let attachments = part.object_flare_sources.iter().filter(|f| f.submitter == blam_sim::objects::lights_halo2::H2FlareSubmitter::Object).count();
            println!(
                "{scenario}: {} objects, {} object flares ({attachments} attachments), {} reflections",
                level.objects.len(),
                part.object_flare_sources.len(),
                part.object_flares.len()
            );
            for note in part.notes.iter().filter(|note| note.contains("object flare")).take(8) {
                println!("  note: {note}");
            }
            if part.object_flares.is_empty() {
                continue;
            }
            composed_levels += 1;
            // A frame whose flare stage holds source `source`'s reflections alone.
            let only = |source: usize, view: View| {
                let mut desc = part.frame_toggled(H2FrameToggles::default());
                let instances: Vec<(u32, f32)> = part.object_flares.iter().filter(|(s, _)| *s == source).map(|&(_, i)| (i, 1.0)).collect();
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                    stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                }
                desc
            };
            let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FlyingCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
            let mut chosen = None;
            let mut tried = 0usize;
            // Eyes rejected before drawing: outside the active clusters, the
            // line back to the flare blocked, no starting cluster.
            let (mut outside, mut blocked, mut unstarted) = (0usize, 0usize, 0usize);
            'sources: for (index, source) in part.object_flare_sources.iter().enumerate() {
                if !part.object_flares.iter().any(|(s, _)| *s == index) {
                    continue;
                }
                let (p, f) = (source.submit.position, source.submit.forward);
                let directions = [
                    f,
                    normalize([1.0, 0.0, 0.25]),
                    normalize([-1.0, 0.0, 0.25]),
                    normalize([0.0, 1.0, 0.25]),
                    normalize([0.0, -1.0, 0.25]),
                    [0.0, 0.0, 1.0],
                    normalize([1.0, 0.0, 1.0]),
                    normalize([-1.0, 0.0, 1.0]),
                    normalize([0.0, 1.0, 1.0]),
                    normalize([0.0, -1.0, 1.0]),
                ];
                for direction in directions {
                    for distance in [2.0f32, 4.0, 8.0] {
                        let eye = point3d(std::array::from_fn(|k| p[k] + direction[k] * distance));
                        if level.collision.cluster_at(level.active, eye).is_none() {
                            outside += 1;
                            continue;
                        }
                        let back = blam_tags::math::RealVector3d { i: -direction[0] * distance * 0.9, j: -direction[1] * distance * 0.9, k: -direction[2] * distance * 0.9 };
                        if level.collision.test_vector(level.active, eye, back, blam_sim::physics::collision_bsp::CollisionTestFlags::front_facing()).is_some() {
                            blocked += 1;
                            continue;
                        }
                        let camera = look(eye, direction.map(|v| -v));
                        let view = camera.view(SIZE);
                        let mut state = CameraClusterState::default();
                        let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                        if visible.start.is_none() {
                            unstarted += 1;
                            continue;
                        }
                        part.set_frame_view(view, visible.start, false);
                        let (with, stats) = draw(gpu, &mut caches, &only(index, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried object {} flare {} ({}) from {distance} wu: {changed} pixels change with it", source.object, source.flare, source.submit.flare.path);
                        if changed > 0 {
                            chosen = Some((index, camera, direction, stats));
                            break 'sources;
                        }
                        if tried >= 48 {
                            break 'sources;
                        }
                    }
                }
            }
            println!("  eyes rejected before drawing: {outside} outside the active clusters, {blocked} with the line back blocked, {unstarted} without a starting cluster");
            if tried == 0 {
                // Nothing drawn: no view to judge the flares by (reported).
                println!("  {scenario}: no eye near any object flare passes the camera checks; not judged");
                continue;
            }
            let Some((index, camera, direction, stats)) = chosen else { panic!("{scenario}: of {tried} views of an object flare, none sees it") };
            seen_levels += 1;
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: object flare pipelines failed: {:?}", stats.errors);
            // Turned away: the flare behind the eye.
            let away = look(camera.position, direction);
            let away_view = away.view(SIZE);
            let mut state = CameraClusterState::default();
            let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away_view, away_visible.start, false);
            let (away_with, _) = draw(gpu, &mut caches, &only(index, away_view), &scene.scene, &away_visible.visible, &away_view);
            let (away_off, _) = draw(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
            let away_changed = differing(&away_with, &away_off);
            println!("  object flare {index} turned away: {away_changed} pixels change with it");
            assert_eq!(away_changed, 0, "{scenario}: an object flare behind the eye changed the picture");
        }
        println!("{composed_levels} of {levels} levels compose an object flare, {seen_levels} see one");
        if levels > 0 {
            assert!(composed_levels > 0, "no level of {scenarios:?} composes an object flare");
            assert!(seen_levels > 0, "no level of {scenarios:?} has a view that sees an object flare");
        }
    }
}
