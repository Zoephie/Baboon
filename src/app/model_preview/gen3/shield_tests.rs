//! Tests of blam-sim's `render::render_shield_reach` that read through the preview (its kits and
//! reader); they move beside it with the load.

#[cfg(test)]
mod tests {
    use crate::app::model_preview::load::reader::TagReader;
    use blam_tags::TagFile;
    use blam_sim::render_methods::render_method_types::Gen3Texture;
    use blam_sim::render::render_shield_reach::*;
    use crate::app::export::geometry::load_referenced_tag_from_source;
    use blam_tags::tag_file_backends::TagSource;

    fn kit() -> Option<TagSource> {
        crate::app::model_preview::harness::kit::kit_source(blam_tags::game::GameId::HaloReach)
    }

    /// With `BLAM_TEST_HREK` (REACH-SHIELDCAMO): m52's club hologram's
    /// effect shield (`m52_club_holo_shield1`: recent 0.4, current 0.6, hit
    /// time 1) as `render_effect_object_callback` draws it: intensity 1
    /// (both damage intensities at damage 1), vitality 1, `event_time` the
    /// event's age; its hit at the effect's point, read at age / hit time;
    /// it shows third person. Controls: the object's own state reads
    /// `event_time` 0 and intensity 0 at no damage, and `hologram_spawn_1p`
    /// (`dont render third person`) submits none.
    #[test]
    fn an_effect_shield_draws_at_its_events_age() {
        let Some(source) = kit() else {
            return;
        };
        let reader = crate::app::model_preview::load::reader::TagReader::new(&source);
        let settings = ShieldSettings::read(&reader, "objects\\levels\\solo\\m52\\m52_club_hologram\\fx\\m52_club_holo_shield1").unwrap();
        assert!(settings.shows_third_person());
        assert!((settings.inverse_hit_time - 1.0).abs() < 1e-6);
        let state = settings.effect_state(0.25, 3.0, None);
        assert!((state.intensity - 1.0).abs() < 1e-6, "{}", state.intensity);
        assert_eq!(ShieldChannel::lookup("event_time", &state), Some(0.25));
        assert_eq!(ShieldChannel::lookup("shield_vitality", &state), Some(1.0));
        assert_eq!(ShieldChannel::lookup("current_shield_damage", &state), Some(1.0));
        let own = settings.state(0.0, 3.0, None);
        assert_eq!((ShieldChannel::lookup("event_time", &own), own.intensity), (Some(0.0), 0.0), "control: the object's own");
        let [(params_name, params), (color_name, color)] = settings.effect_impact(&state, 0.25, [1.0, 2.0, 3.0]);
        assert_eq!((params_name, color_name), ("impact0_params", "impact0_color"));
        assert_eq!(params[..3], [1.0, 2.0, 3.0]);
        assert_eq!(color[3], 1.0);
        eprintln!("NOTE m52_club_holo_shield1: hit radius {}, hit colour {:?}; values {:?}", params[3], &color[..3], settings.values(&state, [1.0, 2.0, 3.0]));
        let first_person = ShieldSettings::read(&reader, "fx\\shield_impacts\\hologram_spawn_1p").unwrap();
        assert!(!first_person.shows_third_person(), "control: dont render third person");
    }

    /// With `BLAM_TEST_HREK`: spartan_3p as the 360's postprocess leaves
    /// it, and hidden at rest.
    #[test]
    fn spartan_3p_postprocesses_as_the_game_does() {
        let Some(source) = kit() else {
            return;
        };
        let settings = ShieldSettings::read(
            &crate::app::model_preview::load::reader::TagReader::new(&source),
            "fx\\shield_impacts\\spartan_3p",
        )
        .unwrap();
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(
            close(settings.edge_scales, [2.5, -4.0, 4.0, -4.0]),
            "{:?}",
            settings.edge_scales
        );
        assert!(
            close(settings.edge_offsets, [-0.875, 4.0, 0.0, 2.0]),
            "{:?}",
            settings.edge_offsets
        );
        assert!(
            close(settings.plasma_scales, [1.75, 1.75, -55.0, 60.0]),
            "{:?}",
            settings.plasma_scales
        );
        assert!(
            close(settings.depth_fade_params, [2.0, 6.667, 0.0, 0.0]),
            "{:?}",
            settings.depth_fade_params
        );
        assert_eq!(settings.textures.len(), 4);
        assert!(!settings.showing(0.0));
        assert!(settings.showing(0.5));
        let state = settings.state(1.0, 2.0, None);
        assert!(
            (state.intensity - 1.5).abs() < 1e-6,
            "0.5 recent and 1 current"
        );
    }

    /// SH-GAME, with the Halo 3, Reach and Halo 4 kits: each shield noise
    /// map carries its bitmap's stored levels (never `None`, which would
    /// have both renderers generate a chain), its format's texels and the
    /// shield pass's sampler (`NOISE_SAMPLER`), as the game makes and
    /// samples it. Reach's `spartan_3p`: the 512² plasma 9 past the top, the
    /// 256² oscillation 8, linear texels. Halo 4's incineration
    /// `ground_3p`: `plasma_energy_03` stops at 3 past its 512² top (`max
    /// mipmap level` 4), the control that the chain is the stored one and
    /// not one to 1×1 (a generated chain would hold 9). Halo 3's global
    /// settings: `cloud_1` / `cloud_2` 8 each, their xRGB curve read sRGB
    /// (the control against Reach's linear).
    #[test]
    fn shield_noise_takes_the_stored_levels_and_the_pass_sampler() {
        use blam_sim::bitmaps::bitmap_images::ImageTexels;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_tags::game::GameId;
        let counts = |textures: &[Gen3Texture]| -> Vec<(String, Option<usize>)> {
            textures.iter().map(|texture| (texture.uniform.clone(), texture.mips.as_ref().map(|mips| mips.len()))).collect()
        };
        let named = |name: &str, levels: usize| (name.to_owned(), Some(levels));
        let sampled = |textures: &[Gen3Texture]| textures.iter().all(|texture| texture.sampler == Some(NOISE_SAMPLER));
        if let Some(source) = kit_source(GameId::HaloReach) {
            let reader = TagReader::new(&source);
            let settings = ShieldSettings::read(&reader, "fx\\shield_impacts\\spartan_3p").expect("spartan_3p");
            let read = counts(&settings.textures);
            eprintln!("Reach spartan_3p noise levels: {read:?}");
            assert_eq!(read, [named(PLASMA[0], 9), named(PLASMA[1], 9), named(OSCILLATION[0], 8), named(OSCILLATION[1], 8)]);
            assert!(sampled(&settings.textures));
            assert!(settings.textures.iter().all(|texture| texture.texels == ImageTexels::Linear));
        } else {
            eprintln!("Reach kit not set: skipped");
        }
        if let Some(source) = kit_source(GameId::Halo4) {
            let reader = TagReader::new(&source);
            let path = "objects\\weapons\\support_high\\storm_forerunner_incineration_launcher\\fx\\parts\\ground_3p";
            let settings = ShieldSettings::read(&reader, path).expect("ground_3p");
            let read = counts(&settings.textures);
            eprintln!("Halo 4 ground_3p noise levels: {read:?}");
            assert_eq!(read, [named(PLASMA[0], 9), named(PLASMA[1], 3), named(OSCILLATION[0], 8), named(OSCILLATION[1], 8)]);
            assert!(sampled(&settings.textures));
        } else {
            eprintln!("Halo 4 kit not set: skipped");
        }
        if let Some(source) = kit_source(GameId::Halo3) {
            let reader = TagReader::with_game_shaders(&source, true);
            let settings = blam_sim::render::render_shield_reach::read_shield_settings(&reader, "globals\\global_shield_impact_settings")
                .expect("the global shield settings");
            let read = counts(&settings.textures);
            eprintln!("Halo 3 global noise levels: {read:?}");
            assert_eq!(read, [named("shield_impact_noise_texture1", 8), named("shield_impact_noise_texture2", 8)]);
            assert!(sampled(&settings.textures));
            assert!(settings.textures.iter().all(|texture| texture.texels == ImageTexels::Srgb));
        } else {
            eprintln!("Halo 3 kit not set: skipped");
        }
    }

    fn model(source: &TagSource, path: &str) -> TagFile {
        load_referenced_tag_from_source(source, path, "model", *b"hlmt").unwrap()
    }

    /// With `BLAM_TEST_HREK`: the Spartan and the Elite take their plain
    /// shields, past the armor lock and engineer sections that start inactive;
    /// a model with no shield section takes none.
    #[test]
    fn the_kits_bipeds_take_their_live_shield() {
        let Some(source) = kit() else {
            return;
        };
        let spartan = model(&source, "objects\\characters\\spartans\\spartans");
        assert_eq!(
            shield_impact_path(&spartan).as_deref(),
            Some("fx\\shield_impacts\\spartan_3p")
        );
        let elite = model(&source, "objects\\characters\\elite\\elite");
        assert_eq!(
            shield_impact_path(&elite).as_deref(),
            Some("fx\\shield_impacts\\elite_3p")
        );
        let grunt = model(&source, "objects\\characters\\grunt\\grunt");
        assert_eq!(shield_impact_path(&grunt), None);
    }

}
