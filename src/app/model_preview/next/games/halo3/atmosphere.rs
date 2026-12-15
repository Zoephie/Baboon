//! Moved to `blam_sim::sky_atm::atmosphere`; its kit tests stay here.

mod tests {
    #[allow(unused_imports)]
    use blam_sim::render::camera_fx_settings::parameter_flag;
    #[allow(unused_imports)]
    use blam_sim::sky_atm::atmosphere::{AtmosphereSetting, SkyAtmParameters};
    #[allow(unused_imports)]
    use blam_sim::structures::cluster_partitions::structure_clusters_in_sphere;
    #[allow(unused_imports)]
    use blam_sim::structures::structure_bsp_constants::ClusterReference;
    #[allow(unused_imports)]
    use blam_sim::visibility::visibility_collection::{Portal, PortalGraph};
    #[allow(unused_imports)]
    use blam_tags::math::RealPoint3d;

    use blam_sim::sky_atm::atmosphere::*;

    /// F10-SKYATM: riverworld's sky dome (`skydome.shader`, `use custom
    /// setting` 1, `haze_skydome`) fogs with that setting alone. At sky
    /// distance (the dome reaches 7400 units up and out) its inscatter is
    /// the bright blue the game shows, from the spawn's eye: straight up
    /// about (0.104, 0.174, 0.499), at the horizon about (0.85, 0.88,
    /// 1.35) with the dome's own colour extinguished. The values are a
    /// double-precision Python port of `compute_scattering` over Ares'
    /// curves × the setting's multipliers (scratch `f10/scat.py`). The
    /// controls: the disabled set scatters nothing, and the level's view
    /// setting (0, `haze_level`) is a different, thinner blue.
    #[test]
    fn riverworld_skydome_setting_scatters_blue_at_sky_distance() {
        use blam_sim::sky_atm::atmosphere::sky_atm_parameters_postprocess;
        use blam_tags::game::GameId;
        use blam_tags_definitions::runtime::TagStructDecode;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/sky/riverworld.sky_atm_parameters");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let provider = crate::core::source::store::loose_tags(&tags, GameId::Halo3, &definitions);
        let tag = provider.read_tag("sky_atm_parameters", "levels\\multi\\riverworld\\sky\\riverworld").expect("riverworld's skya reads");
        let (mut skya, _) = SkyAtmParameters::decode_root(tag.root(), GameId::Halo3);
        sky_atm_parameters_postprocess(&mut skya);
        let level = LevelAtmosphere::from_tag(&skya);
        let dome = custom_constants(&level, 1, None);
        let eye = [78.09, -56.76, 2.8];
        let (up_extinction, up) = compute_scattering(&dome, eye, [78.09, -56.76, 7396.0]);
        let (horizon_extinction, horizon) = compute_scattering(&dome, eye, [7500.0, -56.76, 2.8]);
        let view = custom_constants(&level, 0, None);
        let (_, thin) = compute_scattering(&view, eye, [78.09, -56.76, 7396.0]);
        println!(
            "riverworld skya: {} settings; haze_skydome up {up:?} (extinction {up_extinction:?}), horizon {horizon:?} (extinction {horizon_extinction:?}); haze_level up {thin:?}",
            level.settings.len()
        );
        let close = |got: [f32; 3], want: [f32; 3], what: &str| {
            for (g, w) in got.iter().zip(want) {
                assert!(((g - w) / w).abs() < 0.01, "{what}: {got:?} against {want:?}");
            }
        };
        close(up, [0.104_104, 0.173_992, 0.498_808], "straight up");
        close(up_extinction, [0.881_276, 0.807_789, 0.640_569], "straight up, extinction");
        close(horizon, [0.853_794, 0.880_059, 1.345_657], "the horizon");
        assert!(horizon_extinction.iter().all(|e| *e < 1e-5), "the horizon's own colour is gone: {horizon_extinction:?}");
        assert!(up[2] > 2.5 * up[0] && horizon[2] > horizon[0], "blue: {up:?} {horizon:?}");
        assert_eq!(compute_scattering(&DISABLED, eye, [78.09, -56.76, 7396.0]), ([1.0; 3], [0.0; 3]), "the control: unfogged");
        assert!((thin[2] - up[2]).abs() > 0.01, "the control: the view's setting is another blue ({thin:?})");
    }
}
