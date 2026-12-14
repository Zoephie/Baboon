//! H3-FXCULL: Halo 3 riverworld's man cannon (the light shafts over the
//! drain, `levels\multi\riverworld\fx\man_cannon\man_cannon` on the
//! `man_cannon_river` crate's `up` marker) went out as the user's camera at
//! (81.73, −144.22, 3.91) pitched up a little: its emitters were tested
//! against the view with a radius of 0 (the tag stores none), where MCC
//! Sapien's `effect_postprocess` works one out at load
//! (`particles::emitter::h3_emitter_bounding_radius`).

#[cfg(test)]
mod tests {
    #[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
    use blam_sim::visibility::visibility_collection::CameraClusterState;

    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::core::game::GameId;

    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    const SIZE: [u32; 2] = [1230, 784];
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    const EYE: [f32; 3] = [81.73, -144.22, 3.91];
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    const YAW: f32 = 1.63;

    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    fn riverworld() -> Option<std::sync::Arc<LoadedLevel>> {
        let game = GameId::Halo3;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return None;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\riverworld\\riverworld".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("riverworld loads"))
    }

    /// The user's camera (shots 504 and 505) at `yaw` and `pitch`, at the
    /// app's field of view for Halo 3.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    fn camera(loaded: &LoadedLevel, yaw: f32, pitch: f32) -> FreeCamera {
        let mut camera = loaded.start_camera();
        camera.position.x = EYE[0];
        camera.position.y = EYE[1];
        camera.position.z = EYE[2];
        camera.yaw = yaw;
        camera.pitch = pitch;
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo3), None, SIZE);
        camera
    }

    /// `camera`'s LDR picture with every layer shown, or with the particles
    /// hidden.
    #[cfg(target_os = "macos")]
    fn shoot(
        loaded: &LoadedLevel,
        gpu: &crate::app::model_preview::next::gpu::Gpu,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        camera: &FreeCamera,
        particles: bool,
    ) -> Vec<u8> {
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{Layer, LevelLayers, layered_frame, visible_level_layered};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
        let layers = if particles { LevelLayers::ALL_ON } else { LevelLayers::ALL_ON.without(Layer::Particles) };
        let mut state = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, false, &mut state, layers);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let targets = SceneTargets::new(gpu, SIZE);
        let stats = draw_until_ready(gpu, &frame, &timed, &visible.visible, caches, &camera.view(SIZE), &targets);
        assert_eq!(stats.draws_waiting, 0, "the frame drew whole");
        read_back_rgba8(gpu, &targets.ldr)
    }

    /// The pixels the particles change at `camera` (an RGB step over 30).
    #[cfg(target_os = "macos")]
    fn particle_pixels(
        loaded: &LoadedLevel,
        gpu: &crate::app::model_preview::next::gpu::Gpu,
        caches: &mut crate::app::model_preview::next::cache::ResourceCaches,
        camera: &FreeCamera,
    ) -> usize {
        let with = shoot(loaded, gpu, caches, camera, true);
        let without = shoot(loaded, gpu, caches, camera, false);
        with.as_chunks::<4>().0.iter()
            .zip(without.as_chunks::<4>().0)
            .filter(|(a, b)| (0..3).map(|k| (i32::from(a[k]) - i32::from(b[k])).abs()).sum::<i32>() > 30)
            .count()
    }

    /// H3-FXCULL: the man cannon's light shafts draw at the user's lower
    /// pitch (shot 504, −0.22) and still at the higher one (shot 505, −0.13),
    /// where they went out: each emitter is tested by
    /// `c_particle_emitter::submit` with its location's sphere plus the
    /// radius `effect_postprocess` gives it (2 to 3.5 units), not the
    /// marker's point, which leaves the frustum's lower plane as the camera
    /// pitches up. Control: turned round (yaw + π), the particles change
    /// next to nothing, so the count is the shafts'.
    #[cfg(target_os = "macos")]
    #[test]
    fn riverworld_man_cannon_shafts_draw_as_the_camera_pitches_up() {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let Some(loaded) = riverworld() else { return };
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("riverworld_man_cannon_shafts_draw_as_the_camera_pitches_up") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let low = particle_pixels(&loaded, gpu, &mut caches, &camera(&loaded, YAW, -0.22));
        let high = particle_pixels(&loaded, gpu, &mut caches, &camera(&loaded, YAW, -0.13));
        let behind = particle_pixels(&loaded, gpu, &mut caches, &camera(&loaded, YAW + std::f32::consts::PI, -0.13));
        println!("particle pixels: pitch -0.22 {low}, pitch -0.13 {high}, turned round {behind}");
        assert!(low > 20_000, "the shafts draw at the lower pitch (shot 504): {low}");
        assert!(high > 20_000, "the shafts still draw at the higher pitch (shot 505): {high}");
        assert!(behind < 2_000, "control: turned round, the particles change little: {behind}");
    }
}
