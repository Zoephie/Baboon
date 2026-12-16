//! Kit tests of `blam_render::structures::structure_detail_objects_halo1::object`, read through the preview's harness and kits, so they stay with it.

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use blam_render::render::render_instance::DrawableTags;
    #[allow(unused_imports)]
    use blam_render::structures::structure_detail_objects_halo1::level::DETAIL_OBJECTS;
    #[allow(unused_imports)]
    use blam_render::structures::structure_detail_objects_halo1::level::DETAIL_TAG;
    use blam_render::structures::structure_detail_objects_halo1::object::*;
    use blam_sim::structures::detail_object_definitions_halo1::HaloCeCollection;

    fn collection() -> HaloCeCollection {
        let mut collection = HaloCeCollection::default();
        let instance = |type_index: usize, frame: usize, x: f32| {
            blam_sim::structures::detail_object_tool_handler_halo1::Instance { type_index, frame, position: [x, -3.0, 1.0], color: [1.0, 0.5, 0.0] }
        };
        collection.instances = vec![instance(0, 2, 1.0), instance(1, 17, 12.0)];
        collection
    }

    /// The patch's instances become baked instances of layer 0: the type in
    /// `data`'s high nibble and the frame in its low (as the level's
    /// `type_index` and `frame` read them back), the colour in bytes, the
    /// cell `floor(position / 8)`. The control: a hidden type is left out.
    #[test]
    fn the_patch_becomes_baked_instances() {
        let baked = baked_instances(&collection(), &[true, true]);
        assert_eq!(baked.len(), 2);
        assert_eq!(baked[0].type_index(2), Some(0));
        assert_eq!(baked[0].frame(10, 4), 12, "frame 2 of the type's 4 from its first, 10");
        assert_eq!(baked[1].type_index(2), Some(1));
        assert_eq!(baked[1].frame(0, 32), 1, "frame 17 keeps its low nibble");
        assert_eq!(baked[0].color, [255, 128, 0]);
        assert_eq!(baked[1].cell, [1, -1, 0]);
        assert!(baked.iter().all(|instance| instance.layer == 0));
        let only = baked_instances(&collection(), &[false, true]);
        assert_eq!(only.len(), 1, "the control: type 0 hidden");
    }

    /// The fade off writes no fade (equal distances); the control, the fade
    /// on, keeps the type's.
    #[test]
    fn fade_off_writes_no_fade() {
        let kind = blam_sim::structures::detail_object_definitions_halo1::DetailType { near_fade: 3.0, far_fade: 8.0, ..Default::default() };
        assert_eq!(fades(&kind, false), (0.0, 0.0));
        assert_eq!(fades(&kind, true), (3.0, 8.0), "the control");
    }

    /// The frame draws the detail objects' entry over the clear; the
    /// control: the object frame's stages select no detail objects.
    #[test]
    fn the_frame_draws_the_detail_objects() {
        let frame = ce_detail_set_frame([0.0; 3]);
        assert_eq!(frame.stages.len(), 2);
        assert_eq!(frame.stages[1].entry, DETAIL_OBJECTS);
        assert!(frame.stages[1].select.tags.0 & DETAIL_TAG.0 != 0);
        let object = blam_render::render::views::object_view_halo1::ce_object_frame([0.0; 3]);
        assert!(object.stages.iter().all(|stage| stage.select.tags.0 & DETAIL_TAG.0 == 0 || stage.select.tags == DrawableTags::ALL), "the control");
    }

    /// With the CE kit: a kit collection, loaded as the panel loads it,
    /// places its patch and routes to this draw with Game Shaders on. The
    /// control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_collection_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use blam_render::render::views::render_object_view_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        use blam_tags::game::GameId;
        let (Some(root), Some(source)) = (kit_root(GameId::HaloCe), kit_source(GameId::HaloCe)) else { return };
        let Some(found) = walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok).find(|e| e.path().extension().is_some_and(|x| x == "detail_object_collection")) else {
            eprintln!("no detail object collection in the kit");
            return;
        };
        let relative = found.path().strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('/', "\\");
        let mut data = kit_preview(&root, GameId::HaloCe, &relative, "detail_object_collection", *b"dobc");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = ce_detail_set_draw(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame).expect("a collection").expect("it builds");
        eprintln!("{relative}: {} placed, {} instances, notes {:?}", built.placed.placed, built.scene.instances.len(), built.placed.notes);
        assert!(built.placed.placed > 0 && !built.scene.instances.is_empty(), "{:?}", built.placed.notes);
        let (draws, notes) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo CE detail objects", "{notes:?}");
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

