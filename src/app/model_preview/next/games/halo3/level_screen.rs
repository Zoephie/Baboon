//! Moved to `blam_sim::effects::screen_effect`; its kit tests stay here.

mod tests {
    #[allow(unused_imports)]
    use std::sync::{Arc, Mutex, PoisonError};
    #[allow(unused_imports)]
    use blam_sim::render::camera_fx_settings::{CameraFxValues, ScreenFx};
    #[allow(unused_imports)]
    use blam_sim::effects::effects::EffectOnsets;
    #[allow(unused_imports)]
    use blam_sim::objects::object_functions::FunctionValues;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenEffectAt;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::gen3_screen_settings;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::view_frame_of;

    use blam_sim::effects::screen_effect::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::effects::effect_scenery::EffectSceneryLoader;
    use blam_sim::game::game_time::STILL_TIME;
    use blam_tags::game::GameId;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::math::RealPoint3d;

    fn camera_at(place: [f32; 3]) -> View {
        FlyingCamera { position: RealPoint3d { x: place[0], y: place[1], z: place[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([64, 64])
    }

    /// Descent's gravlifts (effect scenery attaching `fx\gravlift\gravlift`,
    /// whose one definition boosts 3 stops, desaturates 0.35, takes 0.75 off
    /// the gamma and filters blue within 2 units): from inside a lift the
    /// view's camera fx carry the boost (8× the render exposure, the illum
    /// scale untouched) and the colouring; the controls: from 500 units above
    /// and with no screen effects the values are the level's own.
    #[test]
    fn kit_halo3_descent_gravlift_boosts_and_tints_the_view_inside_it() {
        let game = GameId::Halo3;
        let tags = crate::core::test_kits::kit_tags(game);
        let scenario = r"levels\dlc\descent\descent";
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            blam_tags::test_kits::skip_missing(blam_tags::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, game, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("the level loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        let mut loader = EffectSceneryLoader::new(&crate::app::model_preview::load::render_host::render_host(), &source, game);
        let placements = loader.screen_effects(&level, STILL_TIME);
        let screen = Halo3LevelScreen::new(placements, None).expect("descent's gravlifts place screen effects");
        println!("descent: {} screen effects; notes {:?}", screen.len(), loader.notes);
        let lift = screen.placements.iter().flat_map(|p| p.effects.iter()).find(|e| (e.reach() - 2.0).abs() < 1e-4).expect("a 2-unit gravlift effect");
        let at = lift.place();
        let base = CameraFxValues::default();
        let inside = screen.apply(base, &camera_at(at), STILL_TIME);
        println!("inside at {at:?}: {:?}", inside.screen);
        assert!((inside.screen.exposure_boost - 3.0).abs() < 1e-3, "the full boost at the lift's centre: {}", inside.screen.exposure_boost);
        assert!((inside.render_exposure() / base.render_exposure() - 8.0).abs() < 1e-3);
        assert_eq!(inside.illum_scale(), base.illum_scale(), "get_illum_render_scale reads no boost");
        assert!((inside.screen.contrast - 0.25).abs() < 1e-3, "1 − 0.75 gamma reduce");
        assert!(inside.screen.colours());
        // Grey goes blue-ish and darker in red (the filter's 0.18 red).
        let grey = blam_sim::render::camera_fx_settings::screen_colour(&inside.screen, [0.5; 3]);
        assert!(grey[2] > grey[0], "the blue filter: {grey:?}");
        // Controls: 500 units above the lift, past every effect's reach,
        // and the level's values with nothing sampled.
        let most = screen.placements.iter().flat_map(|p| p.effects.iter()).map(|e| e.reach()).fold(0.0, f32::max);
        assert!(most < 500.0, "no effect reaches 500 units: {most}");
        let outside = screen.apply(base, &camera_at([at[0], at[1], at[2] + 500.0]), STILL_TIME);
        assert_eq!(outside.screen, ScreenFx::default(), "outside every effect, no screen effect");
        assert_eq!(outside, base);
        assert_eq!(base.screen, ScreenFx::default());

        // The scenario's global screen effect (`levels\dlc\descent\sky\descent`:
        // boost 0.15, desaturation 0.28, a lilac filter) holds everywhere,
        // past every placement; inside the lift the stronger of each wins.
        let placements = loader.screen_effects(&level, STILL_TIME);
        let global = Halo3LevelScreen::read(placements, &crate::app::model_preview::load::reader::TagReader::new(&source), scenario).expect("descent's screen");
        assert!(global.global.is_some(), "descent names a global screen effect");
        let far = global.apply(base, &camera_at([at[0], at[1], at[2] + 500.0]), STILL_TIME);
        println!("descent's global: {:?}", far.screen);
        assert!((far.screen.exposure_boost - 0.15).abs() < 1e-4, "the global boost everywhere: {}", far.screen.exposure_boost);
        assert!(far.screen.colours(), "the global desaturation and filter colour every view");
        let lift = global.apply(base, &camera_at(at), STILL_TIME);
        assert!((lift.screen.exposure_boost - 3.0).abs() < 1e-3, "the lift's boost is the stronger");
    }
}
