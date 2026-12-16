//! Halo 4's decorator-set view: the kit test that reads through Baboon's kits. The draw is blam-render's `decorators::decorators_halo4::decorator_set_feed`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[cfg(any(target_os = "macos", windows))]
    use blam_render::decorators::decorators_halo4::decorator_set_feed::*;
    #[cfg(any(target_os = "macos", windows))]
    use blam_render::render::views::render_object_view::ObjectDraw;
    #[cfg(any(target_os = "macos", windows))]
    use blam_tags::game::GameId;

    /// With `BLAM_TEST_H4EK`: the kit's juniper, loaded as the panel loads
    /// it, builds blocks with their shader, the stipple and both composites,
    /// and routes to this draw with Game Shaders on. The control: Game
    /// Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo4_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use blam_render::render::views::render_object_view_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo4), kit_source(GameId::Halo4)) else { return };
        let mut data = kit_preview(&root, GameId::Halo4, "levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = h4_decorator_set_draw(&crate::app::model_preview::load::render_host::render_host(), &source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} blocks, {} instances, quads {:?}, notes {:?}", built.built.blocks, built.built.instances, built.quads, built.notes());
        assert!(built.built.blocks > 0, "{:?}", built.notes());
        assert!(built.quads.stipple.is_some() && built.quads.single_pass.is_some(), "{:?}", built.notes());
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 4 decorators", "{notes:?}");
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
