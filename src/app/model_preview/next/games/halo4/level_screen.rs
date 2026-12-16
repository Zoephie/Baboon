//! Halo 4's area screen effects are the engine's
//! (`blam_sim::effects::screen_effect_halo4`); the kit test that reads them
//! through Baboon's kit harness stays here.

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    use blam_sim::effects::screen_effect_halo4::{H4LevelScreen, H4PlacedScreen, h4_level_screen};
    use blam_sim::render::render_view::View;
    use blam_tags::math::RealPoint3d;

    fn camera_at(place: [f32; 3]) -> View {
        FlyingCamera { position: RealPoint3d { x: place[0], y: place[1], z: place[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([64, 64])
    }

    /// With `BLAM_TEST_H4EK`: z05_cliffside's grav lift effect (`levels\
    /// multi\z05_cliffside\fx\energy\gravlift`, at a `structure_meta` flag)
    /// makes `gravlift_glow`'s datum, whose `blowout` definition boosts 3
    /// stops within 3 units (its `screenshake` one is the update thread's,
    /// so it does not render). From the datum the view's sample carries the
    /// boost; controls: 10 units away, and with no screen effects, the
    /// sample is the default.
    #[test]
    fn kit_cliffside_grav_lift_boosts_the_view_inside_it() {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_halo4::{Halo4AssemblyOptions, halo4_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_render::render::render_objects::halo3_level_objects;
        use blam_sim::objects::object_placement::Halo3ObjectInputs;
        use crate::core::game::GameId;
        let scenario = "levels\\multi\\z05_cliffside\\z05_cliffside";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo4);
        let file = tags.join("levels/multi/z05_cliffside/z05_cliffside.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H4EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo4, &definitions);
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).expect("z05_cliffside loads");
        let assembly = halo4_level_assembly_with(&level, &provider, &Halo4AssemblyOptions { object_lighting: false, decorators: false, light_decorators: false });
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &provider);
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo4);
        let flags = blam_sim::scenario::structure_meta_halo4::spawned_flag_effects(&assembly.effects);
        let time = blam_sim::game::game_time::STILL_TIME;
        let screen = h4_level_screen(&objects, &flags, &crate::app::model_preview::load::TagReader::new(&source), &definitions, scenario, time).expect("z05_cliffside places screen effects");
        println!("z05_cliffside: {} screen effect datums: {:?}", screen.len(), screen.placed().iter().map(|p| (p.path().to_owned(), p.position)).collect::<Vec<_>>());
        let lift = screen.placed().iter().find(|p| p.path().ends_with("gravlift_glow")).expect("the grav lift's glow");
        assert_eq!(lift.effect().definition_count(), 1, "only `blowout` renders");
        assert!((lift.reach() - 3.0).abs() < 1e-5);
        let inside = screen.sample(&camera_at(lift.position));
        println!("inside: {inside:?}");
        assert!((inside.stops() - 3.0).abs() < 1e-3, "the full boost at the datum: {}", inside.stops());
        let away = [lift.position[0], lift.position[1], lift.position[2] + 10.0];
        let nearest = screen.placed().iter().map(|p| (0..3).map(|a| (p.position[a] - away[a]).powi(2)).sum::<f32>().sqrt() - p.reach()).fold(f32::MAX, f32::min);
        assert!(nearest > 0.0, "control: 10 units up is past every datum's reach");
        assert_eq!(screen.sample(&camera_at(away)), Gen3ScreenSettings::default(), "control: outside every effect");
        let none = H4LevelScreen::new(Vec::new(), None, time);
        assert!(none.is_none(), "control: no screen effects, no layer");
        // A datum made at rest of the same effect: the same boost (the
        // clock's control: an always-running datum).
        let rest = H4LevelScreen::new(vec![H4PlacedScreen::at_rest(Arc::clone(lift.effect()), lift.position)], None, time).expect("one datum");
        assert!((rest.sample(&camera_at(lift.position)).stops() - 3.0).abs() < 1e-3);
    }
}
