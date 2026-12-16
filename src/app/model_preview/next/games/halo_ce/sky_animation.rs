//! Kit tests of Halo CE's sky and scenery animation, which is the engine's
//! (`render::render_sky_halo1`), read through the preview's kits and drawn
//! through its renderer.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_sim::render::render_sky_halo1::*;
    #[allow(unused_imports)]
    use blam_sim::models::render_model_markers::RenderModelPreviewNode;
    #[allow(unused_imports)]
    use std::sync::Arc;

    /// With `BLAM_TEST_HCEEK`: the kit's one animated sky
    /// (`sky\sky_x10\space_x10`: entry 0, a 200 s period) reads as an
    /// overlay on its model's nodes; its bones move between two moments of
    /// the period and are the same one whole period on. Prints the counts.
    #[test]
    fn the_x10_sky_turns_over_its_period() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("the_x10_sky_turns_over_its_period: kit skipped (no Halo CE kit)");
            return;
        };
        let mut builder = blam_render::render::render_objects_halo1::CeObjectBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let model = "sky\\sky_x10\\sky_x10";
        let nodes = builder.nodes(model).expect("the x10 sky model loads");
        let read = CeSkyAnimation::read(builder.reader(), model, model, &[(0, 200.0)], &nodes).expect("the graph reads");
        let animation = match read {
            SkyAnimationRead::Animated(animation) => animation,
            SkyAnimationRead::Still(why) => panic!("the x10 sky applies nothing: {why}"),
        };
        let (a, b, again) = (animation.bones_at(0.0), animation.bones_at(50.0), animation.bones_at(250.0));
        let largest = |x: &[[f32; 4]], y: &[[f32; 4]]| x.iter().zip(y).flat_map(|(p, q)| p.iter().zip(q).map(|(u, v)| (u - v).abs())).fold(0.0f32, f32::max);
        eprintln!("NOTE x10 sky: {} nodes, {} tracks; bones 0 s vs 50 s differ by {}, 50 s vs 250 s by {}", nodes.len(), animation.tracks(), largest(&a, &b), largest(&b, &again));
        assert_eq!(a.len(), nodes.len() * 3);
        assert!(largest(&a, &b) > 1e-3, "a quarter period on, the sky has turned");
        assert!(largest(&b, &again) < 1e-4, "one period on is the same moment");
        // The control: a period of 0 is skipped, and the sky stands still.
        let still = CeSkyAnimation::read(builder.reader(), model, model, &[(0, 0.0)], &nodes).expect("the graph reads");
        assert!(matches!(still, SkyAnimationRead::Still(_)), "a period of 0 applies nothing");
    }

    /// The animated sky gate (CE kit and a GPU): the x10 sky alone in a
    /// scene, drawn by the level's sky stage from the eye in six directions,
    /// at scene times 0 s and 50 s (a quarter period): the pictures differ;
    /// at 50 s and 250 s (one period on) they are the same, and the same
    /// time drawn twice is the same picture (a still view holds one moment).
    /// The control, which must agree where the animated pictures differ: the
    /// sky's materials without the animation draw 0 s and 50 s alike.
    #[test]
    fn the_x10_sky_moves_on_the_gpu() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::rasterizer::DEPTH_CLEAR;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;
        use blam_render::render::render_instance::DrawableTags;
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::ClearValues;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetRef;
        use blam_render::render::render_stages::TargetSet;
        use blam_render::render::FrameDesc;
        use blam_render::render::StageDesc;
        use blam_render::render::run_frame;
        use crate::core::game::GameId;
        use blam_render::render_methods::render_method_submit_halo1::materials::CeObjectValues;
        use blam_render::render::render_structure_halo1::ce_frame_targets;
        use blam_render::render::render_structure_halo1::ce_sky_stage;
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("the_x10_sky_moves_on_the_gpu: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("the_x10_sky_moves_on_the_gpu") else { return };
        let mut builder = blam_render::render::render_objects_halo1::CeObjectBuilder::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let model = "sky\\sky_x10\\sky_x10";
        let mut scene = Scene::default();
        let mesh = builder.mesh(&mut scene, model, true).expect("the x10 sky meshes");
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::SKY,
            pick: PickId::new(blam_render::render::render_objects_halo1::SKY_PICK_KIND, 0),
        });
        let nodes = builder.nodes(model).expect("the x10 sky model loads");
        let animation: Arc<CeSkyAnimation> = match CeSkyAnimation::read(builder.reader(), model, model, &[(0, 200.0)], &nodes).expect("the graph reads") {
            SkyAnimationRead::Animated(animation) => Arc::from(animation),
            SkyAnimationRead::Still(why) => panic!("the x10 sky applies nothing: {why}"),
        };
        let set = |animated: bool| {
            for material in &builder.materials {
                material.set_object(CeObjectValues { sky: true, animation: animated.then(|| Arc::clone(&animation)), ..CeObjectValues::default() });
            }
        };
        const SIZE: [u32; 2] = [320, 240];
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let targets = SceneTargets::new(gpu, SIZE);
        let all = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
        let mut draw = |scene: &mut Scene, time: f32, yaw: f32, pitch: f32| {
            scene.constants.view.time = time;
            let scene: &Scene = scene;
            let camera = FlyingCamera { position: blam_tags::math::RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw, pitch, fov_y: 1.4, speed: 1.0 };
            let view = camera.view(SIZE);
            let clear = StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                clear: Some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                ..StageDesc::default()
            };
            let frame = FrameDesc { targets: ce_frame_targets(), stages: vec![clear, ce_sky_stage(view, &[0])], shaders: Vec::new() };
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, scene, &all, &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            let (pixels, stats) = last.expect("a round");
            assert!(stats.pipelines_failed == 0 && stats.errors.is_empty() && stats.layout_mismatches == 0, "{:?}", stats.errors);
            pixels
        };
        let differ = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count();
        let directions = [(0.0f32, 0.0f32), (std::f32::consts::FRAC_PI_2, 0.0), (std::f32::consts::PI, 0.0), (3.0 * std::f32::consts::FRAC_PI_2, 0.0), (0.0, 1.4), (0.0, -1.4)];
        let (mut moved, mut period, mut held, mut still) = (0, 0, 0, 0);
        for (yaw, pitch) in directions {
            set(true);
            let start = draw(&mut scene, 0.0, yaw, pitch);
            let quarter = draw(&mut scene, 50.0, yaw, pitch);
            let again = draw(&mut scene, 50.0, yaw, pitch);
            let later = draw(&mut scene, 250.0, yaw, pitch);
            moved += differ(&start, &quarter);
            held += differ(&quarter, &again);
            period += differ(&quarter, &later);
            set(false);
            let a = draw(&mut scene, 0.0, yaw, pitch);
            let b = draw(&mut scene, 50.0, yaw, pitch);
            still += differ(&a, &b);
        }
        eprintln!("NOTE x10 sky on the GPU: 0 s vs 50 s {moved} pixels; 50 s twice {held}; 50 s vs 250 s {period}; unanimated 0 s vs 50 s {still}");
        assert!(moved > 50, "a quarter period on, the sky's picture moved ({moved} pixels)");
        assert_eq!(held, 0, "one time drawn twice is one picture");
        assert_eq!(period, 0, "one period on is the same moment (fract(250 / 200) = fract(50 / 200))");
        assert_eq!(still, 0, "without the animation the sky stands still (the control)");
    }
}
