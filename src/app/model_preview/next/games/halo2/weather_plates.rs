//! Halo 2's weather background plates are blam-render's (`render::render_weather_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
mod kit_tests {
    use blam_render::render::render_weather_halo2::*;
    use std::sync::Arc;
    use blam_sim::render::render_weather_halo2::{WEATHER_INTENSITY_AT_LOAD, WeatherBackgroundPlate};
    use blam_render::render::screen_postprocess_halo2::screen_stage;
    use blam_shade::dxbc::Role;
    use blam_tags::tag_file_backends::TagSource;
    use blam_sim::camera::flying_camera::FlyingCamera;

    /// The kit's `weather.rain_snow` binds four textures (`t0` the depth
    /// digits, `t1..t3` the plates) and six `cb0` rows, and takes the
    /// plate's constants by name (the control: a plate with a texture
    /// missing is refused).
    #[test]
    fn kit_rain_snow_binds() {
        let Some(root) = crate::app::model_preview::next::games::halo2::weather::kit_tests::kit_exe_root() else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let stage = screen_stage(&library, Role::WeatherRainSnow).expect("weather.rain_snow");
        eprintln!("NOTE weather.rain_snow slots {:?} rows {}", stage.texture_slots, stage.rows);
        assert_eq!((stage.texture_slots.clone(), stage.rows), (vec![0, 1, 2, 3], 6));
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        let reference = |path: &str| Some(blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"bitm")), path: path.to_owned() });
        let plate = WeatherBackgroundPlate {
            textures: [reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_a_4"), reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_a_4"), reference("scenarios\\bitmaps\\solo\\sentinelhq\\snow_c_4")],
            plate_z: (5.0, 50.0),
            depth_blend_z: (10.0, 60.0),
            opacity: [1.0; 3],
            flags: 6,
            tint: [[1.0; 3]; 3],
            texture_scale: [0.3, 0.2, 0.03],
            ..WeatherBackgroundPlate::default()
        };
        let built = H2WeatherPlate::new(&library, &source, 0, plate.clone(), Arc::default()).expect("plate material");
        let view = FlyingCamera::default().view([640, 480]);
        built.update(&view, 1024.0).expect("constants by name");
        let block = built.material.block_bytes();
        let float = |at: usize| f32::from_le_bytes(block[at..at + 4].try_into().unwrap());
        // dot_factors[0].x at row 3, the tint's red at row 0.
        assert_eq!((float(0), float(48)), (1.0, 1.0));
        // Kept between frames: the first frame is the still; a turn with
        // the clock standing scrolls every plate (the world slides past),
        // then time scrolls it down (the control: the still from the
        // turned camera scrolls nothing).
        let still = blam_sim::render::render_weather_halo2::plate_still(&plate, &plate_camera(&view, 1024.0), WEATHER_INTENSITY_AT_LOAD);
        assert_eq!(built.material.frame(&view, Some(1.0)), still);
        let mut camera = FlyingCamera::default();
        camera.yaw += 0.2;
        let turned = camera.view([640, 480]);
        let after = built.material.frame(&turned, Some(1.0));
        assert!(after.uv_offset.iter().all(|o| o[0].abs() > 1e-3), "a turn scrolls: {:?}", after.uv_offset);
        let still_turned = blam_sim::render::render_weather_halo2::plate_still(&plate, &plate_camera(&turned, 1024.0), WEATHER_INTENSITY_AT_LOAD);
        assert_eq!(still_turned.uv_offset, [[0.0; 2]; 3], "the control: the still is screen-locked");
        eprintln!("NOTE turned 0.2 rad: offsets {:?}", after.uv_offset);
        let missing = WeatherBackgroundPlate { textures: [None, None, None], ..plate };
        assert!(H2WeatherPlate::new(&library, &source, 0, missing, Arc::default()).is_err());
    }
}
