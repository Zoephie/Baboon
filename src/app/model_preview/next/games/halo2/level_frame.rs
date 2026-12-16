//! Halo 2's level frame is blam-render's (render::views::render_player_view_halo2); its kit test stays here.

#[cfg(test)]
mod tests {
    use blam_render::render::views::render_player_view_halo2::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::ScreenVertex;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_shade::dxbc::{Library, Role};

    /// On the GPU, with the kit's own gamma blob: at the preview's settings
    /// the pass gives back the picture it read (within a step: `exp2(log2)`);
    /// the control, a gamma of 2, darkens a mid grey to about its square, so
    /// the pass draws and its constant reaches it.
    #[test]
    fn the_kit_gamma_pass_keeps_the_picture_at_rest() {
        use blam_render::render::screen_postprocess_halo2::screen_instance;
        use blam_render::render::screen_postprocess_halo2::screen_quad;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
        use blam_render::harness::device;
        use blam_render::harness::shot::shoot_into;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::MeshId;
        use blam_render::render::render_scene::Scene;
        use blam_render::render::render::run_frame;
        let Some(root) = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf).filter(|root| root.join("halo2_tag_test.exe").is_file()) else {
            eprintln!("the_kit_gamma_pass_keeps_the_picture_at_rest: kit skipped (no Halo 2 kit executables)");
            return;
        };
        let Some(gpu) = device::gpu_for("the_kit_gamma_pass_keeps_the_picture_at_rest") else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let screens = H2LevelScreens::new(&library);
        let gamma = screens.materials.iter().find(|material| material.role() == Role::ScreenGamma).expect("the kit's gamma pass").clone();
        let size = [64, 48];
        let scene = Scene {
            meshes: vec![MeshEntry { desc: screen_quad(&[MaterialId(0)]) }],
            instances: vec![screen_instance(MeshId(0))],
            materials: vec![MaterialEntry { passes: gamma.clone() }],
            ..Scene::default()
        };
        let view = FlyingCamera::default().view(size);
        let options = H2LevelOptions { world: false, sky: false, atmospheric_fog: false, sky_fog: false, bloom: false, sky_instance: None, particles: false, holograms: false };
        let grey = 0.5f32;
        let desc = h2_level_frame(&view, 0, [grey; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let targets = SceneTargets::new(gpu, size);
        let mut draw = |constants: [f32; 2]| {
            gamma.set(&[("gamma_bright", &constants)], &ScreenVertex::default()).unwrap();
            let mut last = None;
            for _ in 0..8 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &scene, &VisibleSet::default(), &mut caches, &view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some(shot);
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let rest = draw(gamma_constants(1.0, 1.0, 0.0));
        eprintln!("NOTE gamma: {} draws, errors {:?}", rest.stats.draws, rest.stats.errors);
        assert!(rest.stats.draws >= 1 && rest.stats.errors.is_empty(), "{:?}", rest.stats.errors);
        // `sub_4B7E50` truncates: 0.5 clears to 127.
        let clear = (h2_clear_color([grey; 3])[0] * 255.0).round() as u8;
        assert_eq!(clear, 127);
        assert!(rest.ldr.as_chunks::<4>().0.iter().all(|pixel| pixel[..3].iter().all(|channel| channel.abs_diff(clear) <= 1)), "{:?}", &rest.ldr[..4]);
        let control = draw(gamma_constants(2.0, 1.0, 0.0));
        let dark = control.ldr[0];
        assert!(dark.abs_diff(64) <= 2, "a gamma of 2 squares 0.5: {dark}");
    }
}