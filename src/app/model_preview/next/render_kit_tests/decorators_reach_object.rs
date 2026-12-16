//! Kit tests of `blam_render::decorators::decorators_reach` that read through Baboon (its preview state and
//! selection), so they stay here; moved from `src/app/model_preview/next/games/reach/object_decorators.rs`.

#[cfg(test)]
mod tests {
    use blam_render::decorators::decorators_reach::*;
    use blam_tags::game::GameId;

    /// The kit's arid grass (`BLAM_TEST_HREK`), loaded as the panel loads
    /// it, builds as its object draw: blocks placed, a material and mesh per
    /// block and level, its shader's stages; the object view routes it with
    /// Game Shaders on. The control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_reach_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::kit_preview;
        use blam_sim::tag_files::test_kits::kit_root;
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render::views::render_object_view_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::HaloReach), kit_source(GameId::HaloReach)) else { return };
        let mut data = kit_preview(&root, GameId::HaloReach, "levels\\shared\\decorators\\grass_arid\\grass_arid", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = reach_decorator_set_draw(&crate::app::model_preview::load::render_host::render_host(), &source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} blocks, {} instances, notes {:?}", built.built.blocks, built.built.instances, built.built.notes);
        assert!(built.built.blocks > 0 && !built.scene.instances.is_empty(), "{:?}", built.built.notes);
        assert_eq!(built.scene.materials.len(), built.scene.instances.len(), "a material per block and level");
        assert!(!built.built.stages.is_empty());
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Reach decorators", "{notes:?}");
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
