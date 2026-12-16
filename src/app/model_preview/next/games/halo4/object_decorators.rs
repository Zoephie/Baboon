//! Halo 4's decorator-set view: the kit test that reads through Baboon's kits. The draw is blam-render's `decorators::decorators_halo4::decorator_set_feed`.
//!
//! Test host only.

#![cfg(test)]

mod tests {
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::decorator_set_feed::*;
    #[allow(unused_imports)]
    use std::sync::{Arc, Mutex, PoisonError};
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_bake_halo4::{Halo4BspDecorators, Halo4DecoratorBlock};
    #[allow(unused_imports)]
    use blam_tags_definitions::runtime::TagReference;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::H4DecoratorWind;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::H4DecoratorsBuilt;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::H4SinglePassComposite;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::H4StipplePass;
    #[allow(unused_imports)]
    use blam_sim::scenario::wind_halo4::WindRule;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::composite_quad;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::composite_stage;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::decorator_stage;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::h4_decorators_layer;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_halo4::stipple_stage;
    #[allow(unused_imports)]
    use blam_render::sky_atm::atmosphere_fog_halo4::fog_quad;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::H4Exposure;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view_halo4::frame_targets;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::COMPOSITE;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::H4Composite;
    #[allow(unused_imports)]
    use blam_render::render::views::object_view_halo4::H4CompositeSettings;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_tag_definitions::DecoratorSet;
    #[allow(unused_imports)]
    use blam_render::decorators::decorator_instances::InstanceLayout;
    #[allow(unused_imports)]
    use blam_sim::bitmaps::bitmap_images::Image;
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_sim::effects::screen_effect::Gen3ScreenSettings;
    #[allow(unused_imports)]
    use crate::app::model_preview::load::reader::TagReader;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::screen_instance;
    #[allow(unused_imports)]
    use blam_render::render::screen_postprocess_halo2::screen_quad;
    #[allow(unused_imports)]
    use blam_render::render::views::render_player_view::BitmapSource;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::ClockedDecorator;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::DecoratorClock;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::draw_from_direct_view;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::gen3_set;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators::shown_types;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_reach::HALO4_WHOLE_END;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_reach::pack_blocks;
    #[allow(unused_imports)]
    use blam_render::decorators::decorators_reach::preview_definition;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_render_targets::DEPTH_CLEAR;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    #[allow(unused_imports)]
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    #[allow(unused_imports)]
    use blam_render::render::views::render_object_view::ObjectDraw;
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialEntry;
    #[allow(unused_imports)]
    use blam_render::render_methods::render_method_submit::MaterialId;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshEntry;
    #[allow(unused_imports)]
    use blam_render::render::render_mesh::MeshId;
    #[allow(unused_imports)]
    use blam_render::render::render_scene::Scene;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility::VisibleSet;
    #[allow(unused_imports)]
    use blam_render::render::render_visibility;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::DrawOrder;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::PassFilter;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::Select;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageKind;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageView;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetRef;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::TargetSet;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::ClearValues;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::FrameDesc;
    #[allow(unused_imports)]
    use blam_render::render::render_stages::StageDesc;
    #[allow(unused_imports)]
    use blam_tags::game::GameId;
    #[allow(unused_imports)]
    use blam_shade::interface::TextureKind as InterfaceTextureKind;
    #[allow(unused_imports)]
    use blam_tags::tag_file_backends::TagSource;
    #[allow(unused_imports)]
    use blam_sim::decorators::decorator_draw_halo4::decorator_sun;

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
