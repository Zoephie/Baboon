//! Halo 2's decorator set draw is blam-render's
//! (`decorators::decorators_halo2`, `h2_decorator_set_draw`); its kit test
//! loads the set as the panel does, so it stays with the panel's state.

#[cfg(test)]
mod kit_tests {
    use blam_render::decorators::decorators_halo2::h2_decorator_set_draw;

    /// With `BLAM_TEST_H2EK`: a kit decorator set, loaded as the panel loads
    /// it, builds parts and placements and routes to this draw with Game
    /// Shaders on. The control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo2_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::kit_preview;
        use blam_sim::tag_files::test_kits::kit_root;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render::views::render_object_view_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        use blam_tags::game::GameId;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo2), kit_source(GameId::Halo2)) else { return };
        let Some(found) = walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok).find(|e| e.path().extension().is_some_and(|x| x == "decorator_set")) else {
            eprintln!("no Halo 2 decorator set in the kit");
            return;
        };
        let relative = found.path().strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('/', "\\");
        let mut data = kit_preview(&root, GameId::Halo2, &relative, "decorator_set", *b"DECR");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = h2_decorator_set_draw(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame).expect("a decorator set").expect("it builds");
        eprintln!("{relative}: {:?} placements read and drawn, {} instances, notes {:?}", built.counts, built.scene.instances.len(), built.notes);
        assert!(built.counts.1 > 0 && !built.scene.instances.is_empty(), "{:?}", built.notes);
        assert!(built.scene.meshes.iter().any(|m| !m.desc.parts.is_empty()), "some pass translated: {:?}", built.notes);
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 2 decorators", "{notes:?}");
        let off_state = {
            let mut off_state = ModelPreviewState { game_shaders: false, ..ModelPreviewState::default() };
            crate::app::model_preview::selection::reset_model_preview_selection(&mut off_state, &data, crate::app::model_preview::selection::default_variant_index(&data));
            off_state
        };
        let off = build_frame(&data, &off_state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let (plain, _) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &off, &[]).expect("the draws build");
        assert_eq!(plain[0].name(), "plain", "the control: Game Shaders off");
    }
}
