use crate::app::ui_kit::button_icons::{
    ButtonIcon, icon_button, icon_text_dropdown_button, selectable_icon_text_button,
};
use crate::app::ui_kit::style::{
    BUTTON_HEIGHT, ICON_BUTTON_SIZE, foundation_fonts, foundation_style,
};
use crate::app::{Baboon, TagSource};
use blam_sim::game::game_time::AUTHORED_TICK_RATE;
use crate::app::model_preview::state::MIN_MODEL_SETUP_WIDTH;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::models::render_model_markers::ModelRegionSelection;
use crate::app::model_preview::state::ModelShading;
use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::models::RenderModelLayer;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::models::RenderModelBatch;
use blam_sim::models::render_model_markers::RenderModelPreviewRegion;
use crate::app::model_preview::data::model_preview_data;
use crate::app::model_preview::load::PHYSICS_REGION;
use crate::app::model_preview::load::build_render_preview;
use crate::app::model_preview::load::merge_preview_append;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::animation_playback::PreviewAnimationPlayback;
use blam_sim::animations::animation_pose::PreviewAnimationPose;
use crate::app::model_preview::frame;
use crate::app::model_preview::selection::is_model_physics_overlay_region;
use crate::app::model_preview::selection::reset_model_preview_selection;
use crate::app::model_preview::selection::selected_variant_regions;
use crate::app::export::load_referenced_tag_from_source;
use super::animation::{
    ANIMATION_SEARCH_SALT, advance_playback_clock, draw_animation_combo, frame_tick_xs,
};
use super::model_preview_supports_textures;
use super::variants::{draw_variant_controls, draw_variant_selector};
use super::view_menu::{
    ModelViewCheckboxIcon, draw_marker_filter_field, draw_model_view_settings_menu,
    model_view_icon_checkbox, overlay_layer_available,
};
use super::weapons::{weapon_matches, weapon_picker_scrolls};
use super::*;
use crate::app::model_preview::harness::kit::kit_root;
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::radio::RadioUi as _;
use crate::core::game::GameId;
use eframe::egui;
use eframe::egui::Vec2;

#[test]
fn middle_drag_pans_model_without_starting_page_autoscroll() {
    let context = egui::Context::default();
    crate::app::ui_kit::autoscroll::install(&context);
    let data = model_preview_data(
        "test".into(),
        "test".into(),
        LoadedRenderModel::default(),
        vec![],
    );
    let mut state = ModelPreviewState::default();
    let initial_focus = state.focus;
    let mut time = 0.0;
    let mut frame = |events| {
        time += 1.0 / 60.0;
        let mut offset = 0.0;
        let mut rect = egui::Rect::NOTHING;
        let output = crate::app::run_ui_test(
            &context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(500.0, 350.0),
                )),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let scroll = crate::app::ScrollArea::vertical().show(ui, |ui| {
                        rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 180.0));
                        crate::app::model_preview::viewport::draw_model_viewport(
                            ui,
                            &data,
                            &mut state,
                            rect.size(),
                        );
                        ui.add_space(900.0);
                    });
                    offset = scroll.state.clamped_offset().y;
                });
                crate::app::ui_kit::autoscroll::draw_blocker(ui);
            },
        );
        let anchor = output.shapes.iter().any(|shape| {
            matches!(&shape.shape,
            egui::Shape::Circle(circle) if (circle.radius - 13.0).abs() < 0.01)
        });
        (rect, offset, anchor)
    };
    frame(vec![]);
    let (rect, _, _) = frame(vec![]);
    let origin = rect.center();
    frame(vec![egui::Event::PointerMoved(origin)]);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, _, anchor) = frame(vec![button(origin, true)]);
    assert!(!anchor, "model panning must own the initial middle press");
    frame(vec![egui::Event::PointerMoved(
        origin + Vec2::new(30.0, 45.0),
    )]);
    for _ in 0..8 {
        let (_, offset, anchor) = frame(vec![]);
        assert_eq!(
            offset, 0.0,
            "panning a model must not move its containing page"
        );
        assert!(!anchor);
    }
    frame(vec![button(origin + Vec2::new(30.0, 45.0), false)]);
    // A click without a drag must not latch page autoscroll either.
    frame(vec![button(origin, true)]);
    frame(vec![button(origin, false)]);
    assert!(!frame(vec![]).2);
    drop(frame);
    assert_ne!(
        state.focus, initial_focus,
        "middle-drag must still pan the camera"
    );
}

fn bitmap_header_control_rows(screen_width: f32, wrap_width: f32) -> (f32, f32) {
    let context = egui::Context::default();
    let mut left_y = 0.0;
    let mut right_y = 0.0;
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(screen_width, 160.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                draw_model_preview_section_with_header_wrap(
                    ui,
                    SectionKind::Bitmap,
                    "Bitmap Preview",
                    Some(1.0),
                    Some(wrap_width),
                    |ui, part| {
                        if part == ModelPreviewSectionPart::Header {
                            left_y = ui.button("Selector").rect.center().y;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    right_y = ui.button("Actions").rect.center().y;
                                },
                            );
                        }
                    },
                );
            });
        },
    );
    (left_y, right_y)
}

#[test]
fn bitmap_header_moves_actions_to_a_second_row_below_its_wrap_width() {
    let (wide_left, wide_right) = bitmap_header_control_rows(640.0, 400.0);
    assert!((wide_left - wide_right).abs() < 1.0);

    let (narrow_left, narrow_right) = bitmap_header_control_rows(320.0, 400.0);
    assert!(narrow_right > narrow_left + BUTTON_HEIGHT);
}

/// The Permutations card's first row holds the variant picker between its
/// arrows and, at the row's right end, Save then Delete, all on one line
/// and inside the card from the narrowest sidebar up.
#[test]
fn variant_row_keeps_save_and_delete_beside_the_picker() {
    let data = model_preview_data(
        String::new(),
        String::new(),
        LoadedRenderModel::default(),
        Vec::new(),
    );
    for width in [MIN_MODEL_SETUP_WIDTH, 360.0, 520.0] {
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        context.set_global_style(foundation_style());
        let mut state = ModelPreviewState::default();
        let (mut row, mut save, mut delete) =
            (egui::Rect::NOTHING, egui::Rect::NOTHING, egui::Rect::NOTHING);
        let _ = crate::app::run_ui_test(
            &context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 200.0),
                )),
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    let top = ui.cursor().top();
                    let mut rows = super::rows::CardRows::default();
                    draw_variant_selector(ui, &data, &mut state, &mut rows, &mut |ui, _| {
                        delete = icon_button(
                            ui,
                            ButtonIcon::Garbage,
                            "Delete selected variant",
                            true,
                            egui::Color32::BLACK,
                        )
                        .rect;
                        save = icon_text_dropdown_button(ui, ButtonIcon::Save, "Save", |_| {})
                            .response
                            .rect;
                    });
                    row = egui::Rect::from_min_max(
                        egui::pos2(0.0, top),
                        egui::pos2(width, ui.cursor().top()),
                    );
                });
            },
        );
        assert!(save.right() <= delete.left(), "width {width}: Save {save:?}, Delete {delete:?}");
        assert!(
            (save.center().y - delete.center().y).abs() < 1.0,
            "width {width}: Save {save:?}, Delete {delete:?}"
        );
        assert!(delete.right() <= width, "width {width}: Delete {delete:?} past the pane");
        assert!(row.height() < 2.0 * BUTTON_HEIGHT, "width {width}: row {row:?} wrapped");
    }
}

#[test]
fn marker_filter_field_matches_button_height() {
    let context = egui::Context::default();
    context.set_fonts(foundation_fonts());
    let mut filter = String::new();
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(320.0, 100.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                let available = ui.available_width();
                let response = draw_marker_filter_field(ui, &mut filter);
                assert_eq!(response.rect.height(), BUTTON_HEIGHT);
                assert_eq!(response.rect.width(), available);
            });
        },
    );
}

#[test]
fn physics_overlay_is_not_a_model_setup_variant_region() {
    let preview = LoadedRenderModel {
        regions: vec![
            RenderModelPreviewRegion {
                name: "body".into(),
                permutations: vec!["default".into()],
            },
            RenderModelPreviewRegion {
                name: PHYSICS_REGION.into(),
                permutations: vec!["default".into()],
            },
        ],
        batches: vec![
            RenderModelBatch {
                region_name: "body".into(),
                layer: RenderModelLayer::Render,
                sort_position: None,
                ..Default::default()
            },
            RenderModelBatch {
                region_name: PHYSICS_REGION.into(),
                layer: RenderModelLayer::Physics,
                sort_position: None,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let mut state = ModelPreviewState {
        overlays_loaded: true,
        ..Default::default()
    };
    reset_model_preview_selection(&mut state, &data, None);

    assert!(is_model_physics_overlay_region(
        &data,
        &data.model.regions[1]
    ));
    assert!(state.region_selections[PHYSICS_REGION].enabled);
    assert_eq!(selected_variant_regions(&data, &state).len(), 1);
    assert_eq!(
        selected_variant_regions(&data, &state)[0].region_name,
        "body"
    );

    // Its overlays loading again, the model drawn still has them.
    state.overlays_loaded = false;
    assert!(is_model_physics_overlay_region(
        &data,
        &data.model.regions[1]
    ));
    // A physics tag opened on its own lists its region.
    let mut alone = (*data.model).clone();
    alone.batches.retain(|batch| batch.layer == RenderModelLayer::Physics);
    let alone = model_preview_data(String::new(), String::new(), alone, Vec::new());
    assert!(!is_model_physics_overlay_region(
        &alone,
        &alone.model.regions[1]
    ));
}

fn layer_batch(
    region: &str,
    permutation: &str,
    layer: RenderModelLayer,
) -> RenderModelBatch {
    RenderModelBatch {
        region_name: region.into(),
        permutation_name: permutation.into(),
        layer,
        ..Default::default()
    }
}

fn select(state: &mut ModelPreviewState, region: &str, permutation: &str) {
    state.region_selections.insert(
        region.into(),
        ModelRegionSelection {
            enabled: true,
            permutation: permutation.into(),
        },
    );
}

/// An overlay that shares a region name but none of its permutation
/// names falls back to its own first permutation; one that does share
/// the name follows the selection, and render batches never fall back.
#[test]
fn overlay_permutations_follow_the_selection_or_fall_back() {
    use RenderModelLayer::{Collision, Render};
    let preview = LoadedRenderModel {
        batches: vec![
            layer_batch("__unnamed", "monitor", Render),
            layer_batch("__unnamed", "lightning-100", Render),
            layer_batch("__unnamed", "__base", Collision),
            layer_batch("__unnamed", "damaged", Collision),
            layer_batch("hull", "base", Render),
            layer_batch("hull", "base", Collision),
            layer_batch("hull", "broken", Collision),
        ],
        ..Default::default()
    };
    let mut state = ModelPreviewState {
        overlays_loaded: true,
        show_render: true,
        show_collision: true,
        ..Default::default()
    };
    select(&mut state, "__unnamed", "monitor");
    select(&mut state, "hull", "base");
    assert_eq!(frame::visible_batch_indices(&preview, &state), [0, 2, 4, 5]);

    // A matching collision permutation wins over the fallback.
    select(&mut state, "hull", "broken");
    assert_eq!(frame::visible_batch_indices(&preview, &state), [0, 2, 6]);

    // A disabled region hides its overlay too.
    state
        .region_selections
        .get_mut("__unnamed")
        .unwrap()
        .enabled = false;
    assert_eq!(frame::visible_batch_indices(&preview, &state), [6]);

    // A standalone tag's batches are the primary preview: exact match only.
    state.overlays_loaded = false;
    select(&mut state, "__unnamed", "monitor");
    assert_eq!(frame::visible_batch_indices(&preview, &state), [0, 6]);
}

/// The monitor biped against `BLAM_TEST_HCEEK` (the kit's `tags`): its
/// gbxmodel and collision model share the `__unnamed` region but no
/// permutation name, which hid the collision layer entirely.
#[test]
fn halo_ce_monitor_collision_overlay_is_drawn() {
    let Some(tags) = kit_root(GameId::HaloCe) else {
        return;
    };
    let biped = tags.join("characters/monitor/monitor.biped");
    let definitions = crate::core::bundled::locate_definitions_root();
    let source = TagSource::LooseFolder {
        root: tags,
        game: Some(GameId::HaloCe),
        definitions_root: definitions.clone(),
    };
    let object = crate::core::source::read_tag_from_bytes(
        &std::fs::read(&biped).unwrap(),
        Some(GameId::HaloCe),
        Some(definitions.as_path()),
        u32::from_be_bytes(*b"bipd"),
    )
    .unwrap();
    let render = load_referenced_tag_from_source(
        &source,
        r"characters\monitor\monitor",
        "gbxmodel",
        *b"mod2",
    )
    .unwrap();
    let mut preview = build_render_preview(&render, None).unwrap();
    let collision = blam_sim::physics::collision_models_halo1::halo1_object_collision_overlay(
        &object,
        &crate::app::model_preview::load::TagReader::new(&source),
    )
    .unwrap()
    .expect("collision overlay");
    merge_preview_append(&mut preview, &collision);
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let mut state = ModelPreviewState {
        overlays_loaded: true,
        show_render: true,
        show_collision: true,
        ..Default::default()
    };
    reset_model_preview_selection(&mut state, &data, None);

    let visible = frame::visible_batch_indices(&data.model, &state);
    let layers = |layer| {
        visible
            .iter()
            .filter(|&&index| data.model.batches[index].layer == layer)
            .count()
    };
    assert!(layers(RenderModelLayer::Render) > 0);
    assert!(
        layers(RenderModelLayer::Collision) > 0,
        "collision batches hidden"
    );
}

#[test]
fn halo_ce_grunt_collision_uses_both_full_region_names() {
    let Some(tags) = kit_root(GameId::HaloCe) else { return };
    let source = TagSource::LooseFolder {
        root: tags,
        game: Some(GameId::HaloCe),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let path = r"characters\grunt\grunt";
    let object = load_referenced_tag_from_source(&source, path, "biped", *b"bipd").unwrap();
    let render = load_referenced_tag_from_source(&source, path, "gbxmodel", *b"mod2").unwrap();
    let mut preview = build_render_preview(&render, None).unwrap();
    let collision = blam_sim::physics::collision_models_halo1::halo1_object_collision_overlay(
        &object, &crate::app::model_preview::load::TagReader::new(&source),
    ).unwrap().expect("grunt collision");
    merge_preview_append(&mut preview, &collision);
    let arms = "perm arms and legs";
    let head = "perm head and back";
    assert_eq!(preview.regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), [arms, head]);
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let mut state = ModelPreviewState { overlays_loaded: true, show_render: true, show_collision: true, ..Default::default() };
    reset_model_preview_selection(&mut state, &data, None);
    for choice in ["base00", "shellback"] {
        state.region_selections.get_mut(head).unwrap().permutation = choice.into();
        let visible = frame::visible_batch_indices(&data.model, &state);
        for layer in [RenderModelLayer::Render, RenderModelLayer::Collision] {
            let cells: std::collections::BTreeSet<_> = visible.iter().map(|&i| &data.model.batches[i])
                .filter(|b| b.layer == layer)
                .map(|b| (b.region_name.as_str(), b.permutation_name.as_str())).collect();
            assert_eq!(cells, [(arms, "base00"), (head, choice)].into());
        }
    }
}

/// The collision toggle disables only once the overlays have landed
/// without a collision layer.
#[test]
fn collision_toggle_is_available_only_with_collision_geometry() {
    let render_only = LoadedRenderModel {
        batches: vec![layer_batch("body", "base", RenderModelLayer::Render)],
        ..Default::default()
    };
    let mut with_collision = render_only.clone();
    with_collision
        .batches
        .push(layer_batch("body", "base", RenderModelLayer::Collision));
    let render_only = model_preview_data(String::new(), String::new(), render_only, Vec::new());
    let with_collision =
        model_preview_data(String::new(), String::new(), with_collision, Vec::new());
    let mut state = ModelPreviewState::default();
    let collision = RenderModelLayer::Collision;

    assert!(
        overlay_layer_available(&render_only, &state, collision),
        "unknown yet"
    );
    state.overlays_loaded = true;
    assert!(!overlay_layer_available(&render_only, &state, collision));
    assert!(overlay_layer_available(&with_collision, &state, collision));
}

#[test]
fn permutation_rows_fit_a_narrow_setup_card() {
    let preview = LoadedRenderModel {
        regions: vec![RenderModelPreviewRegion {
            name: "helmet_with_a_name_longer_than_any_sidebar_column".into(),
            permutations: vec![
                "minor".into(),
                "chiefweapon".into(),
                "jump_pack".into(),
                "stalker".into(),
            ],
        }],
        ..Default::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    for width in [240.0, 280.0, 360.0, 520.0] {
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        let mut state = ModelPreviewState::default();
        let mut card_rect = egui::Rect::NOTHING;
        let _ = crate::app::run_ui_test(
            &context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(width, 600.0),
                )),
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let available = ui.available_width();
                    card_rect = draw_model_preview_section(ui, "Model Setup", None, |ui, part| {
                        if part == ModelPreviewSectionPart::Body {
                            let mut rows = super::rows::CardRows::default();
                            draw_variant_controls(ui, &data, &mut state, &mut rows);
                        }
                    });
                    assert!(
                        card_rect.width() <= available + 1.0,
                        "pane {width}: card {}, available {available}",
                        card_rect.width()
                    );
                });
            },
        );
    }
}

#[test]
fn variant_rows_are_not_capped_shorter_than_the_setup_card() {
    let preview = LoadedRenderModel {
        regions: (0..20)
            .map(|index| RenderModelPreviewRegion {
                name: format!("region_{index}"),
                permutations: vec!["default".into()],
            })
            .collect(),
        ..Default::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let context = egui::Context::default();
    context.set_fonts(foundation_fonts());
    let mut state = ModelPreviewState::default();
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(500.0, 900.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                let top = ui.next_widget_position().y;
                draw_variant_controls(ui, &data, &mut state, &mut super::rows::CardRows::default());
                assert!(ui.min_rect().bottom() - top > 500.0);
            });
        },
    );
}

/// The Animation Player card, its own header and scrubber over a few clips,
/// stays within a narrow pane.
#[test]
fn animation_groups_and_scrubber_fit_narrow_cards() {
    let mut data = model_preview_data(String::new(), String::new(), LoadedRenderModel::default(), Vec::new());
    data.animations = Some(std::sync::Arc::new(test_clips(9)));
    with_fixture_panel(&data, |panel| {
        for width in [280.0, 360.0, 520.0, 800.0] {
            let context = egui::Context::default();
            context.set_fonts(foundation_fonts());
            let mut state = ModelPreviewState::default();
            state.animation.selected = Some(2);
            let _ = crate::app::run_ui_test(
                &context,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 600.0))),
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        let available = ui.available_width();
                        let rect = ui.scope(|ui| super::animation::draw_animation_player(ui, panel, &mut state)).response.rect;
                        assert!(
                            rect.width() <= available + 1.0,
                            "pane {width}: card {}, available {available}",
                            rect.width()
                        );
                    });
                },
            );
        }
    });
}

/// A [`super::layout::PreviewPanel`] over `data` with no kit: a new Halo 3
/// biped from the bundled definitions stands in for the open tag.
fn with_fixture_panel<R>(
    data: &ModelPreviewData,
    draw: impl FnOnce(&super::layout::PreviewPanel<'_>) -> R,
) -> R {
    use crate::app::tests::fixture::{GAME, new_tag_for};
    let tag = new_tag_for(GAME, "biped");
    let entry = crate::app::TagEntry {
        key: "fixture.biped".to_owned(),
        display_path: "fixture.biped".to_owned(),
        group_tag: u32::from_be_bytes(*b"bipd"),
        group_name: Some("biped".into()),
        location: crate::app::TagEntryLocation::LooseFile("fixture.biped".into()),
    };
    draw(&super::layout::PreviewPanel {
        tag: &tag,
        entry: &entry,
        source_game: Some(GameId::Halo3),
        supports_textures: false,
        own_view: None,
        data,
        reloading: false,
    })
}

/// The cards split the page with nothing over: the animation player along
/// the bottom, the sidebar as wide as asked within its clamp, and the
/// viewport taking the rest.
#[test]
fn panel_rects_split_the_page_and_clamp_the_sidebar() {
    let page = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(1_400.0, 900.0));
    let rects = panel_rects(page, 360.0);
    assert_eq!(rects.setup.width(), 360.0);
    assert_eq!(rects.animation.bottom(), page.bottom());
    assert_eq!(rects.animation.width(), page.width());
    assert_eq!(
        rects.animation.height(),
        super::animation::animation_card_height(page.width())
    );
    assert_eq!(rects.preview.left(), page.left());
    assert_eq!(rects.setup.right(), page.right());
    assert_eq!(rects.preview.right(), rects.handle.left());
    assert_eq!(rects.handle.right(), rects.setup.left());
    assert_eq!(
        rects.preview.bottom() + MODEL_PREVIEW_SECTION_GAP,
        rects.animation.top()
    );
    assert_eq!(
        rects.preview.width() + rects.handle.width() + rects.setup.width(),
        page.width()
    );
    // Too narrow: the sidebar keeps its least width.
    assert_eq!(panel_rects(page, 10.0).setup.width(), MIN_MODEL_SETUP_WIDTH);
    // Too wide: the viewport keeps its own.
    let wide = panel_rects(page, 5_000.0);
    assert_eq!(wide.preview.width(), MIN_MODEL_VIEWPORT_WIDTH);
    assert_eq!(
        panel_rects(page, f32::NAN).setup.width(),
        MIN_MODEL_SETUP_WIDTH
    );
}

/// Each card drawn into its rect fills it exactly, at the sidebar header's
/// breakpoints and the animation header's, so nothing pushes the page into
/// scrolling.
#[test]
fn cards_fill_their_rects_at_the_header_breakpoints() {
    let data = model_preview_data(String::new(), String::new(), LoadedRenderModel::default(), Vec::new());
    with_fixture_panel(&data, cards_fill_their_rects);
}

/// The Model Preview card and the Animation Player, each drawn into its
/// rect of [`panel_rects`], fill it.
fn cards_fill_their_rects(panel: &super::layout::PreviewPanel<'_>) {
    for (page_width, setup_width) in [(1_600.0, 360.0), (1_600.0, 800.0), (700.0, 300.0)] {
        let mut state = ModelPreviewState::default();
        // Untextured, so the viewport draws rather than waiting on textures.
        state.set_shading(crate::app::model_preview::state::ModelShading::Solid);
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        context.set_global_style(foundation_style());
        let page = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(page_width, 800.0));
        let rects = panel_rects(page, setup_width);
        let mut drawn = [egui::Rect::NOTHING; 2];
        let _ = crate::app::run_ui_test(
            &context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(page_width, 800.0),
                )),
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    drawn[0] = in_rect(ui, rects.preview, "preview", |ui| {
                        ui.scope(|ui| {
                            let mut requests = super::layout::SetupRequests::default();
                            super::layout::draw_preview_card(ui, panel, &mut state, &mut requests, rects.preview.height());
                        })
                        .response
                        .rect
                    });
                    drawn[1] = in_rect(ui, rects.animation, "animation", |ui| {
                        ui.scope(|ui| super::animation::draw_animation_player(ui, panel, &mut state)).response.rect
                    });
                });
            },
        );
        for (card, rect) in drawn.iter().zip([rects.preview, rects.animation]) {
            assert!(
                (card.height() - rect.height()).abs() < 1.0
                    && (card.top() - rect.top()).abs() < 1.0,
                "page {page_width}, setup {setup_width}: card {card:?} in {rect:?}"
            );
        }
    }
}

#[test]
fn section_body_stays_below_header_inside_a_horizontal_row() {
    let context = egui::Context::default();
    context.set_fonts(foundation_fonts());
    let mut header_rect = None;
    let mut body_rect = None;
    let _ = crate::app::run_ui_test(
        &context,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            ..Default::default()
        },
        |context| {
            egui::CentralPanel::default().show(context, |ui| {
                ui.horizontal(|ui| {
                    ui.allocate_ui(Vec2::new(360.0, 0.0), |ui| {
                        draw_model_preview_section(
                            ui,
                            "Model Preview",
                            None,
                            |ui, part| match part {
                                ModelPreviewSectionPart::Header => {
                                    header_rect = Some(ui.max_rect())
                                }
                                ModelPreviewSectionPart::Body => body_rect = Some(ui.max_rect()),
                            },
                        );
                    });
                });
            });
        },
    );

    let header_rect = header_rect.expect("header was drawn");
    let body_rect = body_rect.expect("body was drawn");
    assert!(body_rect.min.y >= header_rect.max.y);
    // The preview viewport now reaches the card edge; the title retains
    // its 8-point header inset.
    assert!((header_rect.min.x - body_rect.min.x - 8.0).abs() < 1.0);
}

#[test]
fn model_geometry_uses_the_model_preview_tab_name() {
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"hlmt")),
        "Model Preview"
    );
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"mode")),
        "Model Preview"
    );
    assert_eq!(
        preview_panel_title(u32::from_be_bytes(*b"coll")),
        "Collision Model"
    );
}

/// Clearing the picker's search gives the popup back its full height.
#[test]
fn animation_picker_expands_after_clearing_search() {
    let ctx = egui::Context::default();
    ctx.set_fonts(foundation_fonts());
    ctx.set_global_style(foundation_style());
    let animations = test_clips(40);
    let mut playback = PreviewAnimationPlayback::default();
    let popup_id = std::cell::Cell::new(None);
    let frame = |playback: &mut PreviewAnimationPlayback| {
        draw_open_clip_picker(&ctx, &animations, playback, &popup_id);
        ctx.memory(|memory| memory.area_rect(popup_id.get().unwrap()).unwrap().height())
    };
    for _ in 0..5 {
        frame(&mut playback);
    }
    let full_height = frame(&mut playback);
    let search = |text: &str| {
        let id = popup_id.get().unwrap().with(ANIMATION_SEARCH_SALT);
        ctx.data_mut(|data| data.insert_temp(id, text.to_owned()));
    };
    search("animation 39");
    for _ in 0..5 {
        frame(&mut playback);
    }
    let filtered_height = frame(&mut playback);
    assert!(full_height - filtered_height > 150.0);
    search("");
    for _ in 0..5 {
        frame(&mut playback);
    }
    assert!((frame(&mut playback) - full_height).abs() < 1.0);
}

/// `count` playable clips named `animation 0`, `animation 1`, ….
fn test_clips(count: usize) -> Vec<PreviewAnimationEntry> {
    (0..count)
        .map(|index| PreviewAnimationEntry {
            name: format!("animation {index}"),
            frame_count: 30,
            kind: "jma",
            playable: true,
        })
        .collect()
}

/// One pass of the clip picker, held open, noting its popup's id.
fn draw_open_clip_picker(
    ctx: &egui::Context,
    animations: &[PreviewAnimationEntry],
    playback: &mut PreviewAnimationPlayback,
    popup_id: &std::cell::Cell<Option<egui::Id>>,
) -> egui::FullOutput {
    crate::app::run_ui_test(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 800.0))),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let id = ui.make_persistent_id(("model_animation_popup", "test_animation_picker"));
                egui::Popup::open_id(ui.ctx(), id);
                popup_id.set(Some(id));
                draw_animation_combo(ui, "test_animation_picker", animations, &Default::default(), playback, 240.0);
            });
        },
    )
}

/// An open clip list of thousands builds only the rows in view once it
/// knows a row's height, and a search narrows it by name whatever the case.
#[test]
fn the_clip_picker_builds_only_the_rows_in_view() {
    let ctx = egui::Context::default();
    ctx.set_fonts(foundation_fonts());
    ctx.set_global_style(foundation_style());
    let animations = test_clips(3000);
    let mut playback = PreviewAnimationPlayback::default();
    let popup_id = std::cell::Cell::new(None);
    let built = |playback: &mut PreviewAnimationPlayback| {
        super::animation::CLIP_ROWS_BUILT.with(|built| built.set(0));
        let output = draw_open_clip_picker(&ctx, &animations, playback, &popup_id);
        (super::animation::CLIP_ROWS_BUILT.with(std::cell::Cell::get), output)
    };
    for _ in 0..3 {
        built(&mut playback);
    }
    let (rows, output) = built(&mut playback);
    assert!(rows > 0 && rows < 100, "{rows} of 3000 rows built");
    let texts = crate::app::painted_texts(&output);
    assert!(texts.iter().any(|(text, _)| text.starts_with("animation 0  ")));
    // The list keeps its full height: the last row's space is still there.
    let id = popup_id.get().unwrap().with(ANIMATION_SEARCH_SALT);
    ctx.data_mut(|data| data.insert_temp(id, "ANIMATION 2999".to_owned()));
    for _ in 0..3 {
        built(&mut playback);
    }
    let (rows, output) = built(&mut playback);
    assert_eq!(rows, 1, "one clip matches");
    assert!(crate::app::painted_texts(&output).iter().any(|(text, _)| text.starts_with("animation 2999  ")));
}

/// Two panes on the same tag draw the same playback state in one pass; the
/// clock moves once. Each pane used to move it, so playback ran at 2x.
#[test]
fn two_panes_advance_the_clock_once_per_pass() {
    let mut playback = PreviewAnimationPlayback {
        playing: true,
        ..Default::default()
    };
    advance_playback_clock(&mut playback, 7, 0.1, 300, 300.0);
    advance_playback_clock(&mut playback, 7, 0.1, 300, 300.0);
    assert!((playback.time - 0.1).abs() < 1e-6, "{}", playback.time);
    advance_playback_clock(&mut playback, 8, 0.1, 300, 300.0);
    assert!((playback.time - 0.2).abs() < 1e-6, "{}", playback.time);
}

/// The header's model toggles take the bitmap channels' shortcuts: a click
/// flips one, Alt shows only it, Shift hides only it, and a toggle that
/// can't be used (no collision model) is left as it is.
#[test]
fn model_toggles_take_alt_and_shift_clicks() {
    use super::view_menu::{LayerAction, ModelLayer, apply_layer_actions};
    let mut state = ModelPreviewState::default();
    let shown = |state: &ModelPreviewState| {
        (state.show_render, state.show_collision, state.show_physics, state.show_armature)
    };
    let drawn = |clicked: ModelLayer, action: LayerAction| {
        [ModelLayer::Render, ModelLayer::Collision, ModelLayer::Physics, ModelLayer::Armature]
            .map(|layer| {
                let enabled = layer != ModelLayer::Collision;
                (layer, enabled, if layer == clicked { action } else { LayerAction::None })
            })
    };
    state.show_render = true;
    apply_layer_actions(&mut state, &drawn(ModelLayer::Armature, LayerAction::Toggle));
    assert_eq!(shown(&state), (true, false, false, true));
    apply_layer_actions(&mut state, &drawn(ModelLayer::Physics, LayerAction::Solo));
    assert_eq!(shown(&state), (false, false, true, false));
    apply_layer_actions(&mut state, &drawn(ModelLayer::Physics, LayerAction::Exclude));
    // Collision has nothing to show, so it stays off.
    assert_eq!(shown(&state), (true, false, false, true));
}

/// A clip carried through a reload (Game Shaders on or off) comes back as it
/// was, paused, stopped or playing, at its time; one picked from the list
/// plays from the top.
#[test]
fn a_reloaded_clip_resumes_as_it_was() {
    use crate::app::model_preview::animation::resume_or_start;
    for (playing, stopped) in [(false, false), (false, true), (true, false)] {
        let mut playback = PreviewAnimationPlayback {
            playing,
            stopped,
            time: 1.5,
            resume_on_decode: true,
            ..Default::default()
        };
        resume_or_start(&mut playback);
        assert_eq!((playback.playing, playback.stopped), (playing, stopped));
        assert_eq!(playback.time, 1.5);
        assert!(!playback.resume_on_decode, "resumed once, not every decode");
        // The next clip decoded is a pick: it plays from the top.
        resume_or_start(&mut playback);
        assert_eq!((playback.playing, playback.stopped, playback.time), (true, false, 0.0));
    }
}

/// A looping clock wraps to the animation's loop frame, not to 0, so the
/// slider and the pose agree on where playback is.
#[test]
fn a_looping_clock_wraps_to_the_loop_frame() {
    let frames = vec![Vec::new(); 10];
    let mut playback = PreviewAnimationPlayback {
        playing: true,
        pose: Some(std::sync::Arc::new(PreviewAnimationPose {
            loop_frame: 4,
            ..PreviewAnimationPose::new(0, frames, &[])
        })),
        ..Default::default()
    };
    playback.time = 9.5 / AUTHORED_TICK_RATE;
    advance_playback_clock(
        &mut playback,
        1,
        1.0 / AUTHORED_TICK_RATE,
        10,
        9.0,
    );
    assert!(
        (playback.time * AUTHORED_TICK_RATE - 4.5).abs() < 1e-3,
        "{}",
        playback.time * AUTHORED_TICK_RATE
    );
}

/// The clock reports the frames it travelled unwrapped: a step that wraps
/// a looping clip runs past its end (scene sound finds the crossings after
/// the loop frame on the next lap), while the clock itself wraps; a clip
/// that does not loop reports up to its frame count and stops; a second
/// pane in the same pass reports nothing.
#[test]
fn the_clock_reports_its_unwrapped_interval() {
    let frames = vec![Vec::new(); 10];
    let mut playback = PreviewAnimationPlayback {
        playing: true,
        looped: true,
        pose: Some(std::sync::Arc::new(PreviewAnimationPose {
            loop_frame: 4,
            ..PreviewAnimationPose::new(0, frames, &[])
        })),
        ..Default::default()
    };
    playback.time = 9.0 / AUTHORED_TICK_RATE;
    let travelled = advance_playback_clock(&mut playback, 1, 2.0 / AUTHORED_TICK_RATE, 10, 9.0).expect("moved");
    assert!((travelled.0 - 9.0).abs() < 1e-3 && (travelled.1 - 11.0).abs() < 1e-3, "{travelled:?}");
    // The clock wrapped to the loop frame: 4 + (11 - 4) % 6 = 5.
    assert!((playback.time * AUTHORED_TICK_RATE - 5.0).abs() < 1e-3, "{}", playback.time * AUTHORED_TICK_RATE);
    assert_eq!(advance_playback_clock(&mut playback, 1, 0.5, 10, 9.0), None, "once a pass");

    let mut once = PreviewAnimationPlayback { playing: true, looped: false, ..Default::default() };
    once.time = 8.5 / AUTHORED_TICK_RATE;
    assert!(!super::animation::played_to_its_end(&once), "still playing");
    let travelled = advance_playback_clock(&mut once, 2, 3.0 / AUTHORED_TICK_RATE, 10, 9.0).expect("moved");
    // The time's true travel (the cue times map over it); the terminal
    // crossings stop at the clip's end (`ClipPlay::ended`).
    assert!((travelled.0 - 8.5).abs() < 1e-3 && (travelled.1 - 11.5).abs() < 1e-3, "{travelled:?}");
    assert!(!once.playing, "a clip that does not loop stops at its end");
    assert!(super::animation::played_to_its_end(&once), "the advance that stopped it completed it");
}

// ---------------------------------------------------------------------------
// Scene sound host fixtures (`readiness-ce-h2.md` and `readiness-h3-odst.md`
// acceptance fixtures, through this host's own path; audit g4:276, g4:289)

/// The object player's scene sound path over a run of passes, as
/// `draw_animation_scrubber` and `publish_object_sound` drive it: the clip's
/// clock advances once a pass (`advance_playback_clock`), the world clock
/// accepts the same time (`WorldClock::accept` under the preview's 0.1 s
/// cap), the scene's cue clock says where the step began, and the clip's
/// cues cross (`scene::clip_cues_from`, with the completion flag the host
/// sets). `edges` are the host's times in the clip's frames, the first
/// where the clip starts. Each cue comes back as (sample at 48 kHz, frame,
/// row ordinal, world tick), in the order the world receives them.
fn host_cues(
    game: GameId,
    sounds: &blam_sim::sound::game_sound::AnimationSounds,
    name: &str,
    frames: usize,
    loop_frame: Option<usize>,
    edges: &[f32],
) -> Vec<(i64, u16, u16, u64)> {
    use crate::app::audio::scene::{ClipPlay, CueClock, clip_cues_from};
    use blam_sim::game::world_clock::{StepEventKind, StepEvents, WorldClock};
    let mut playback = PreviewAnimationPlayback {
        playing: true,
        looped: loop_frame.is_some(),
        pose: Some(std::sync::Arc::new(PreviewAnimationPose {
            loop_frame: loop_frame.unwrap_or(0),
            ..PreviewAnimationPose::new(0, vec![Vec::new(); frames], &[])
        })),
        ..Default::default()
    };
    playback.time = edges.first().copied().unwrap_or(0.0) / AUTHORED_TICK_RATE;
    let last_frame = frames.saturating_sub(1) as f32;
    let frame_count = frames as f32;
    // As `draw_animation_scrubber` gives it.
    let loop_at = match loop_frame {
        Some(frame) => frame.min(frames.saturating_sub(1)) as f32,
        None => frame_count,
    };
    let mut clock = WorldClock::for_game(game);
    let mut cue_clock = CueClock::default();
    let mut out = Vec::new();
    for (pass, pair) in edges.windows(2).enumerate() {
        // Paused (here: stopped at its end), the host advances nothing and
        // publishes no clip; its world clock still steps.
        let dt = (pair[1] - pair[0]) / AUTHORED_TICK_RATE;
        let travelled = if playback.playing { advance_playback_clock(&mut playback, pass as u64 + 1, dt, frames, last_frame) } else { None };
        let step = clock.accept(f64::from(dt), 0.1);
        let start = cue_clock.start(&step);
        let Some((from, to)) = travelled else { continue };
        let clip = ClipPlay {
            name: name.to_owned(),
            from,
            to,
            frame_count,
            loop_frame: loop_at,
            reverse: false,
            ended: super::animation::played_to_its_end(&playback),
        };
        let mut events = StepEvents::default();
        clip_cues_from(sounds, "objects\\thing\\thing", &clip, &step, Some(start), game, &mut events);
        events.sort();
        for event in events.events {
            if let StepEventKind::AnimationCue { frame, index, .. } = event.kind {
                let sample = (event.at.as_ticks() / f64::from(step.tick_rate) * 48_000.0).round() as i64;
                out.push((sample, frame, index, event.at.tick.0));
            }
        }
    }
    out
}

/// A sound cue row of the clip `name` at `frame`, its row `ordinal`.
fn cue_row(name: &str, frame: u16, ordinal: u16) -> blam_sim::sound::game_sound::AnimationSoundCue {
    blam_sim::sound::game_sound::AnimationSoundCue {
        graph: "objects\\thing\\thing".to_owned(),
        animation: 0,
        animation_name: name.to_owned(),
        frame,
        sound: format!("sound\\row{ordinal}"),
        marker: None,
        ordinal,
        source: "graph",
        flags: Vec::new(),
        footstep: false,
    }
}

/// `animation-sync.md` "Preview timing contract" #3 and its executable
/// check (`verify_animation_sync.py`, `timeline`): a six-frame clip looping
/// to frame 2, its deliberately unsorted rows on frames `3,0,2,2,5,1,4`
/// (rows 0 to 6), played from 0 to frame 10 at 30 frames a second. Every
/// row lands at `frame * 1600` samples at 48 kHz (frame 2 at 3,200 on the
/// first pass and 9,600 on the second), the two rows on frame 2 both, in
/// storage order; and the targets are the same whether the host's frames
/// split the travel regularly or irregularly (a zero step and a step
/// crossing the loop among them). Every range-scanning game (Halo 2 on);
/// audit g4:289, g4:276 ("H2 tied rows distinct").
#[test]
fn host_six_frame_cue_targets_agree_under_any_partition() {
    use blam_sim::sound::game_sound::AnimationSounds;
    let rows: Vec<_> = [3u16, 0, 2, 2, 5, 1, 4].iter().enumerate().map(|(ordinal, frame)| cue_row("loop", *frame, ordinal as u16)).collect();
    let sounds = AnimationSounds { cues: rows, ..AnimationSounds::default() };
    // `verify_animation_sync.py`'s expected schedule: (sample, row), the
    // generation implied by the sample; with each row's frame.
    let expected: Vec<(i64, u16, u16)> = vec![
        (0, 0, 1),
        (1600, 1, 5),
        (3200, 2, 2),
        (3200, 2, 3),
        (4800, 3, 0),
        (6400, 4, 6),
        (8000, 5, 4),
        (9600, 2, 2),
        (9600, 2, 3),
        (11200, 3, 0),
        (12800, 4, 6),
        (14400, 5, 4),
    ];
    let regular: Vec<f32> = (0..=10).map(|frame| frame as f32).collect();
    let irregular = [0.0, 0.5, 2.0, 2.0, 4.75, 6.25, 9.0, 10.0];
    for game in [GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
        for edges in [&regular[..], &irregular[..]] {
            let found: Vec<(i64, u16, u16)> = host_cues(game, &sounds, "loop", 6, Some(2), edges).into_iter().map(|(sample, frame, row, _)| (sample, frame, row)).collect();
            assert_eq!(found, expected, "{game:?}, edges {edges:?}");
        }
    }
}

/// `readiness-ce-h2.md` "Cue boundaries": Halo CE checks the frame it is on
/// before advancing, so a six-frame clip looping to frame 2, played a tick
/// at a time, delivers frame 2's cue on ticks 2, 6 and 10
/// (`animation-sync.md`, CE Sapien `0x58d000`: tag 77 on zero-based ticks
/// 2/6/10), through this host. Audit g4:276.
#[test]
fn host_ce_delivers_frame_two_on_ticks_two_six_and_ten() {
    use blam_sim::sound::game_sound::AnimationSounds;
    let sounds = AnimationSounds { cues: vec![cue_row("loop", 2, 0)], ..AnimationSounds::default() };
    let edges: Vec<f32> = (0..=12).map(|tick| tick as f32).collect();
    let ticks: Vec<u64> = host_cues(GameId::HaloCe, &sounds, "loop", 6, Some(2), &edges).into_iter().map(|(_, _, _, tick)| tick).collect();
    assert_eq!(ticks, vec![2, 6, 10]);
}

/// `readiness-ce-h2.md` "Cue boundaries" and `animation-sync.md` "Terminal
/// and loop behavior": a clip that does not loop fires its final frame's
/// cues once, on its natural completion (`4 → 5` emits frame 4 only, the
/// completion emits frame 5), at the moment it reaches that frame, both
/// tied rows on it, however the host's frames split the travel; nothing
/// fires after it stopped. Audit g4:276.
#[test]
fn host_terminal_cue_fires_once_on_completion() {
    use blam_sim::sound::game_sound::AnimationSounds;
    let sounds = AnimationSounds { cues: vec![cue_row("once", 4, 0), cue_row("once", 5, 1), cue_row("once", 5, 2)], ..AnimationSounds::default() };
    let expected: Vec<(i64, u16, u16)> = vec![(6400, 4, 0), (8000, 5, 1), (8000, 5, 2)];
    let regular: Vec<f32> = (0..=9).map(|frame| frame as f32).collect();
    for edges in [&regular[..], &[0.0, 2.5, 4.6, 7.0, 8.0][..]] {
        for game in [GameId::Halo2, GameId::Halo3, GameId::HaloReach] {
            let found: Vec<(i64, u16, u16)> = host_cues(game, &sounds, "once", 6, None, edges).into_iter().map(|(sample, frame, row, _)| (sample, frame, row)).collect();
            assert_eq!(found, expected, "{game:?}, edges {edges:?}");
        }
    }
}

/// `readiness-ce-h2.md` "Cue boundaries": repeated draws, a pause, a seek
/// (a scrub without frame audition) and a held reload emit no cues. The
/// object player advances its clock once a pass however many panes draw
/// it, publishes no clip while paused or reloading (`ClipMotion::None`),
/// and a scrub is a seek. Audit g4:276.
#[test]
fn host_draws_pauses_seeks_and_reloads_emit_no_cues() {
    use crate::app::audio::scene::{ClipMotion, ClipPlay, cue_clip};
    let mut playback = PreviewAnimationPlayback { playing: true, ..Default::default() };
    assert!(advance_playback_clock(&mut playback, 7, 0.1, 30, 29.0).is_some());
    assert_eq!(advance_playback_clock(&mut playback, 7, 0.1, 30, 29.0), None, "a second draw in the pass moves nothing");
    let clip = ClipPlay { name: "idle".to_owned(), from: 0.0, to: 3.0, frame_count: 30.0, loop_frame: 0.0, reverse: false, ended: false };
    assert!(cue_clip(&ClipMotion::None, true).is_none(), "paused or reloading: no clip");
    assert!(cue_clip(&ClipMotion::Scrubbed(clip.clone()), false).is_none(), "a scrub is a seek");
    assert!(cue_clip(&ClipMotion::Played(clip), false).is_some());
    assert!(!super::animation::played_to_its_end(&PreviewAnimationPlayback { playing: false, looped: true, ..Default::default() }), "a paused loop has not ended");
}

/// The host fixtures on a real kit's animation graph: every cue of one of
/// its clips fires exactly once when the clip plays through without looping
/// (its last frame's on completion), at `frame * 1600` samples, whether the
/// host's frames split the travel regularly or not (Halo CE: a frame a
/// tick). Skipped
/// without the kit (`BLAM_TEST_HCEEK`, `BLAM_TEST_H2EK`, `BLAM_TEST_H3EK`:
/// a kit's `tags` folder).
#[test]
fn host_kit_clip_cues_fire_once_each_at_their_frames() {
    use blam_sim::sound::game_sound::{AnimationSounds, read_animation_sounds};
    for (game, graph, file) in [
        (GameId::HaloCe, "characters\\cyborg\\cyborg", "characters/cyborg/cyborg.model_animations"),
        (GameId::Halo2, "objects\\characters\\masterchief\\masterchief", "objects/characters/masterchief/masterchief.model_animation_graph"),
        (GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "objects/characters/masterchief/masterchief.model_animation_graph"),
    ] {
        let tags_root = crate::core::test_kits::kit_tags(game);
        let path = tags_root.join(file);
        if !path.is_file() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &path);
            continue;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let tags = crate::core::source::store::loose_tags(&tags_root, game, &definitions);
        let all = read_animation_sounds(&tags, graph);
        // The first clip with cues (footstep keys cross like sound cues).
        let Some(name) = all.cues.first().map(|cue| cue.animation_name.clone()) else {
            panic!("{game:?} {graph}: no sound cue read ({:?})", all.notes);
        };
        let cues: Vec<_> = all.cues.iter().filter(|cue| cue.animation_name == name).cloned().collect();
        let sounds = AnimationSounds { cues: cues.clone(), ..AnimationSounds::default() };
        // The clip ends on its last cue's frame: that cue fires on the
        // completion.
        let frames = cues.iter().map(|cue| usize::from(cue.frame)).max().unwrap_or(0) + 1;
        let mut expected: Vec<(i64, u16, u16)> = cues.iter().map(|cue| (i64::from(cue.frame) * 1600, cue.frame, cue.ordinal)).collect();
        expected.sort_by_key(|&(sample, _, _)| sample);
        let regular: Vec<f32> = (0..=frames + 2).map(|frame| frame as f32).collect();
        let irregular: Vec<f32> = (0..=frames + 2).map(|frame| frame as f32 * 1.37).take_while(|&t| t <= frames as f32 + 2.0).chain([frames as f32 + 2.0]).collect();
        // Halo CE checks the frame it is on each tick: its cue times follow
        // the ticks, so only a tick-a-frame run lands them on their frames.
        let partitions: Vec<&Vec<f32>> = if game == GameId::HaloCe { vec![&regular] } else { vec![&regular, &irregular] };
        for edges in partitions {
            let found: Vec<(i64, u16, u16)> = host_cues(game, &sounds, &name, frames, None, edges).into_iter().map(|(sample, frame, row, _)| (sample, frame, row)).collect();
            assert_eq!(found, expected, "{game:?} {graph} clip {name}, edges {edges:?}");
        }
    }
}

#[test]
fn textured_shading_is_limited_to_supported_editing_kits() {
    assert!(model_preview_supports_textures(Some(GameId::Halo3)));
    assert!(model_preview_supports_textures(Some(GameId::Halo3Odst)));
    assert!(model_preview_supports_textures(Some(GameId::HaloReach)));
    assert!(model_preview_supports_textures(Some(GameId::Halo4)));
    // H2AMP draws through Halo 4's paths (its rules, materials and shaders).
    assert!(model_preview_supports_textures(Some(GameId::Halo2Amp)));
    assert!(model_preview_supports_textures(Some(GameId::Halo2)));
    assert!(model_preview_supports_textures(Some(GameId::HaloCe)));
    for game in [None, Some(GameId::CampaignEvolved)] {
        assert!(!model_preview_supports_textures(game), "{game:?}");
    }
}

/// Each frame's tick sits exactly where the timeline's handle lands for that
/// frame: the handle travels a range inset from the slider's ends, and ticks
/// spread across the whole slider would drift off it towards each end.
#[test]
fn frame_ticks_sit_where_the_handle_lands() {
    let frames = 12usize;
    let last = (frames - 1) as f32;
    for frame in [0usize, 3, 7, 11] {
        let ctx = egui::Context::default();
        let mut slider_rect = egui::Rect::NOTHING;
        let mut handle_shape = egui::style::HandleShape::Circle;
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.spacing_mut().slider_width = 400.0;
                let mut value = frame as f32;
                let response = ui.add(
                    egui::Slider::new(&mut value, 0.0..=last)
                        .show_value(false)
                        .step_by(1.0),
                );
                slider_rect = response.rect;
                handle_shape = ui.style().visuals.handle_shape;
            });
        });
        // The handle is the one narrow shape inside the slider: not the
        // panel's background, and not the rail, which spans the slider.
        fn handle_x(shape: &egui::Shape, slider: egui::Rect) -> Option<f32> {
            let rect = match shape {
                egui::Shape::Rect(rect) => rect.rect,
                egui::Shape::Circle(circle) => egui::Rect::from_center_size(
                    circle.center,
                    egui::Vec2::splat(circle.radius * 2.0),
                ),
                egui::Shape::Vec(shapes) => {
                    return shapes.iter().find_map(|shape| handle_x(shape, slider));
                }
                _ => return None,
            };
            (slider.contains(rect.center()) && rect.width() < slider.height() * 2.0)
                .then(|| rect.center().x)
        }
        let handle_x = output
            .shapes
            .iter()
            .find_map(|clipped| handle_x(&clipped.shape, slider_rect))
            .expect("the slider paints its handle");
        let ticks = frame_tick_xs(slider_rect, handle_shape, last, frames);
        assert_eq!(ticks.len(), frames, "a tick per frame at this width");
        assert!(
            (ticks[frame] - handle_x).abs() < 0.5,
            "frame {frame}: tick at {} but the handle at {handle_x}",
            ticks[frame]
        );
    }
}

/// A long animation is ticked sparsely rather than drawn as a solid bar.
#[test]
fn a_long_animation_is_ticked_every_few_frames() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 18.0));
    let ticks = frame_tick_xs(rect, egui::style::HandleShape::Circle, 999.0, 1000);
    assert!(
        ticks.len() < 100 && ticks.len() > 10,
        "{} ticks",
        ticks.len()
    );
    assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] >= 3.0));
}

/// A shading choice is picked from inside the Shading menu. It was a combo
/// box in the View menu, whose list is a popup of its own; egui 0.36 keeps one
/// popup open at a time, so opening the list closed the menu and nothing could
/// be picked. Game Shaders is one of the choices, and picking it turns the
/// game's shaders on.
#[test]
fn a_shading_choice_is_picked_inside_the_shading_menu() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    ctx.set_global_style(crate::app::foundation_style());
    let data = model_preview_data(
        "test".to_owned(),
        "test".to_owned(),
        LoadedRenderModel::default(),
        Vec::new(),
    );
    let mut state = ModelPreviewState::default();
    let target = ModelShading::GameShaders;
    assert_ne!(state.shading(), target);
    let mut time = 0.0;
    type Painted = Vec<(String, egui::Rect)>;
    let mut frame = |events: Vec<egui::Event>, state: &mut ModelPreviewState| -> Painted {
        time += 0.1;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_model_view_settings_menu(
                        ui,
                        &data,
                        state,
                        true,
                        None,
                        false,
                    );
                });
            },
        );
        crate::app::painted_texts(&output)
            .into_iter()
            .map(|(text, rect)| (text.trim().to_owned(), rect))
            .collect()
    };
    fn click(
        frame: &mut impl FnMut(Vec<egui::Event>, &mut ModelPreviewState) -> Vec<(String, egui::Rect)>,
        at: egui::Pos2,
        state: &mut ModelPreviewState,
    ) -> Vec<(String, egui::Rect)> {
        for step in 1..=3 {
            frame(
                vec![egui::Event::PointerMoved(
                    at - egui::vec2(0.0, 3.0 - step as f32),
                )],
                state,
            );
        }
        for pressed in [true, false] {
            frame(
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
                state,
            );
        }
        frame(Vec::new(), state)
    }
    frame(Vec::new(), &mut state);
    let shown = frame(Vec::new(), &mut state);
    let menu = shown
        .iter()
        .find(|(text, _)| text == "Textured")
        .unwrap_or_else(|| panic!("the Shading button: {shown:?}"))
        .1
        .center();
    let shown = click(&mut frame, menu, &mut state);
    let option = shown
        .iter()
        .find(|(text, _)| text == target.label())
        .unwrap_or_else(|| panic!("the menu lists {:?}: {shown:?}", target.label()))
        .1
        .center();
    click(&mut frame, option, &mut state);
    assert_eq!(state.shading(), target, "the choice was picked");
    assert!(state.game_shaders, "Game Shaders is on");
}

#[test]
fn the_weapon_picker_filters_only_a_list_that_scrolls() {
    let weapon = |class: &str, name: &str| blam_sim::units::units::WeaponOption {
        path: name.to_owned(),
        name: name.to_owned(),
        class: class.to_owned(),
    };
    let few = [weapon("pistol", "pistol"), weapon("rifle", "needler")];
    assert!(!weapon_picker_scrolls(&few.iter().collect::<Vec<_>>(), 20.0));
    let shotgun = weapon("rifle", "shotgun");
    let many = vec![&shotgun; 15];
    assert!(weapon_picker_scrolls(&many, 20.0));
    let ce = weapon("", "pistol");
    assert!(!weapon_picker_scrolls(&[&ce; 14], 20.0), "no blank heading for classless CE weapons");
    assert!(weapon_picker_scrolls(&[&shotgun; 14], 20.0), "the rifle heading takes a row");

    assert!(weapon_matches(&few[0], ""));
    assert!(weapon_matches(&few[1], "rifle"));
    assert!(!weapon_matches(&few[1], "pistol"));
}

#[test]
fn icon_checkbox_label_has_no_text_cursor() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut checked = false;
    let mut frame = |events, time| {
        crate::app::run_ui_test(
            &ctx,
            crate::app::loose_fixture::screen(events, time),
            |ui| {
                model_view_icon_checkbox(
                    ui,
                    &mut checked,
                    ModelViewCheckboxIcon::Markers,
                    "Markers",
                );
            },
        )
    };
    let first = frame(vec![], 0.0);
    let at = first
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Markers" => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()).center())
            }
            _ => None,
        })
        .expect("checkbox label");
    let hover = frame(vec![egui::Event::PointerMoved(at)], 0.1);
    assert_ne!(hover.platform_output.cursor_icon, egui::CursorIcon::Text);
    for (time, pressed) in [(0.2, true), (0.3, false)] {
        frame(
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }],
            time,
        );
    }
    assert!(checked, "clicking the label still toggles its checkbox");
}

#[test]
fn menu_checkbox_glyphs_align_with_option_icons() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut checked = false;
    let mut output = None;
    for time in [0.0, 0.1] {
        output = Some(crate::app::run_ui_test(
            &ctx,
            crate::app::loose_fixture::screen(vec![], time),
            |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .ui_stack_info(egui::UiStackInfo::new(egui::UiKind::Menu)),
                    |ui| {
                        crate::app::browser::style_list_menu(ui);
                        selectable_icon_text_button(ui, ButtonIcon::FolderOpen, "Folders", true);
                        model_view_icon_checkbox(
                            ui,
                            &mut checked,
                            ModelViewCheckboxIcon::Markers,
                            "Markers",
                        );
                        ui.baboon_checkbox(&mut checked, "Show prefixes");
                        ui.baboon_radio_value(&mut checked, true, "Textured");
                    },
                );
            },
        ));
    }
    let output = output.unwrap();
    let images: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds()),
            egui::Shape::Circle(circle) => Some(egui::Rect::from_center_size(
                circle.center,
                Vec2::splat(circle.radius * 2.0),
            )),
            egui::Shape::Rect(rect) if rect.brush.is_some() => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| {
            (14.0..=16.1).contains(&rect.width()) && (rect.height() - rect.width()).abs() < 0.1
        })
        .collect();
    let glyph_x = |label| {
        let y = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos.y + text.galley.size().y * 0.5)
                }
                _ => None,
            })
            .expect("row label");
        images
            .iter()
            .filter(|rect| (rect.center().y - y).abs() < 1.0)
            .map(|rect| rect.left())
            .min_by(f32::total_cmp)
            .expect("row glyph")
    };
    assert_eq!(
        glyph_x("Markers"),
        glyph_x("Folders"),
        "icon-checkbox row inset"
    );
    assert_eq!(
        glyph_x("Show prefixes"),
        glyph_x("Folders"),
        "plain checkbox inset"
    );
    assert_eq!(glyph_x("Textured"), glyph_x("Folders"), "radio row inset");
}

/// The sidebar's cards, 360 points wide, drawn frame after frame.
struct SetupBody {
    context: egui::Context,
    time: f64,
}

impl SetupBody {
    const WIDTH: f32 = 360.0;

    fn new() -> Self {
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        context.set_global_style(foundation_style());
        Self { context, time: 0.0 }
    }

    /// One frame with `events`: the texts it painted, and where.
    fn frame(
        &mut self,
        data: &ModelPreviewData,
        state: &mut ModelPreviewState,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        self.time += 1.0 / 60.0;
        let output = crate::app::run_ui_test(
            &self.context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(Self::WIDTH, 900.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(context, |ui| {
                        super::functions::draw_setup_body(ui, data, state, true, &mut |_, _| {})
                    });
            },
        );
        crate::app::painted_texts(&output)
    }

    /// Where `title`'s section header puts its Reset: at the row's right.
    fn reset_of(texts: &[(String, egui::Rect)], title: &str) -> egui::Pos2 {
        let row = texts
            .iter()
            .find(|(text, _)| text == title)
            .unwrap_or_else(|| panic!("no {title} section: {texts:?}"))
            .1;
        // Past the card's 8-point header padding.
        egui::pos2(Self::WIDTH - 8.0 - ICON_BUTTON_SIZE.x / 2.0, row.center().y)
    }

    /// Whether the widget at `at` in the last frame was enabled. A pass
    /// ends by swapping its widgets into `prev_pass`.
    fn enabled_at(&self, at: egui::Pos2) -> Option<bool> {
        self.context.viewport(|viewport| {
            viewport
                .prev_pass
                .widgets
                .layers()
                .flat_map(|(_, widgets)| widgets.iter())
                .filter(|widget| widget.rect.contains(at) && widget.sense.senses_click())
                .last()
                .map(|widget| widget.enabled)
        })
    }

    fn click(&mut self, data: &ModelPreviewData, state: &mut ModelPreviewState, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(data, state, vec![egui::Event::PointerMoved(at)]);
        self.frame(data, state, vec![button(true)]);
        self.frame(data, state, vec![button(false)]);
    }
}

/// The CE engine reads the same inputs as the model, including with Game
/// Shaders off. Click the real setup card and inspect both activity and value.
#[test]
fn ce_warthog_simulation_drives_releases_and_resets_per_tab() {
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::load::TagReader;
    use blam_sim::objects::objects_halo1::{load_ce_object, object_states};
    let Some(source) = kit_source(GameId::HaloCe) else { return };
    for (path, game_shaders) in [(r"vehicles\warthog\warthog", false), (r"vehicles\warthog\mp_warthog", true)] {
        let reader = TagReader::with_game_shaders(&source, game_shaders);
        let tag = reader.load(path, "vehicle", *b"vehi").unwrap();
        let object = load_ce_object(&reader, &tag, &Default::default()).unwrap();
        let data = ModelPreviewData::of(path.into(), object);
        let mut state = ModelPreviewState { game_shaders, ..Default::default() };
        let other = ModelPreviewState::default();
        let mut body = SetupBody::new();
        let read = |s: &ModelPreviewState| {
            let samples = object_states(&data.object, data.geometry_id, &s.ce.function_inputs, &s.ce.shots, 0.0);
            let own = &samples[0];
            let values = crate::app::audio::scene::ce_function_values_active(
                &["C out".to_owned(), "A out".to_owned()], own.outputs, own.active,
            );
            eprintln!("{path} driver and engine: {:?}, active {:?}, audio {values:?}", own.outputs, own.active);
            (own.outputs[2], values[0].1, values[1].1)
        };
        let button = |texts: &[(String,egui::Rect)], label: &str| {
            texts.iter().find(|(text,_)| text == label).unwrap_or_else(|| panic!("missing {label}: {texts:?}")).1.center()
        };
        let (speed, scale, power) = read(&state);
        assert!(speed == 0.0 && scale.is_nan() && power.is_nan());
        body.frame(&data, &mut state, vec![]);
        let texts = body.frame(&data, &mut state, vec![]);
        assert!(texts.iter().any(|(text, _)| text == "Driver seat power"));
        assert!(texts.iter().any(|(text, _)| text == "Engine input"));
        body.click(&data, &mut state, button(&texts, "Drive"));
        assert_eq!(read(&state), (0.5, 0.5, 1.0));
        assert!(read(&other).1.is_nan(), "a second preview with the same geometry stays parked");
        let texts = body.frame(&data, &mut state, vec![]);
        body.click(&data, &mut state, button(&texts, "Release driver"));
        let (speed, scale, power) = read(&state);
        assert!(speed == 0.5 && scale.is_nan() && power.is_nan(), "inactive with a nonzero magnitude");
        body.click(&data, &mut state, button(&texts, "Drive"));
        assert_eq!(read(&state), (0.5, 0.5, 1.0));
        let texts = body.frame(&data, &mut state, vec![]);
        body.click(&data, &mut state, SetupBody::reset_of(&texts, "Simulation"));
        assert!(state.ce.function_inputs.is_empty());
        let (speed, scale, power) = read(&state);
        assert!(speed == 0.0 && scale.is_nan() && power.is_nan());
    }
}

#[test]
fn halo2_warthog_simulation_distinguishes_idle_drive_and_release() {
    use crate::app::model_preview::harness::kit::kit_preview_with;
    use crate::app::model_preview::load::PreviewLoadSettings;
    use blam_sim::objects::function_exports_halo2::Halo2JeepEngine;
    let Some(root) = kit_root(GameId::Halo2) else { return };
    for game_shaders in [false, true] {
        let settings = PreviewLoadSettings { game_shaders, ..Default::default() };
        let data = kit_preview_with(&root, GameId::Halo2, r"objects\vehicles\warthog\warthog", "vehicle", *b"vehi", &settings);
        let engine = data.halo2_jeep.expect("Halo 2 human jeep engine");
        assert_eq!(engine.maximum_angular_velocity, 7.75);
        let functions = data.object_functions.as_ref().expect("audio needs the functions even without shaders");
        let mut state = ModelPreviewState { game_shaders, ..Default::default() };
        let other = ModelPreviewState::default();
        let mut body = SetupBody::new();
        let key = data.geometry_id;
        let names = ["sound_engine_power".to_owned(), Halo2JeepEngine::CONTROL.to_owned()];
        let check = |s: &ModelPreviewState, rpm, controlled| {
            let values = functions.values_with_activity(&s.function_inputs, key, &names, 0.0, 0);
            let drawn = frame::object_function_values(&data, &s.function_inputs, 0.0);
            eprintln!("H2 shaders={game_shaders}: RPM {rpm}, {values:?}");
            assert_eq!(drawn[Halo2JeepEngine::RPM], rpm);
            assert_eq!(values[0].2, controlled);
            assert_eq!(values[1].2, controlled);
            assert_eq!(values[1].1, if controlled { 1.0 } else { 0.0 });
            assert_eq!(drawn["sound_engine_power"], values[0].1);
            if controlled {
                assert_eq!(values[0].1, rpm);
            }
        };
        let click = |body: &mut SetupBody, s: &mut ModelPreviewState, name: &str| {
            let texts = body.frame(&data, s, vec![]);
            let at = texts.iter().find(|(label, _)| label == name).unwrap_or_else(|| panic!("{name} absent: {texts:?}")).1.center();
            body.click(&data, s, at);
        };
        body.frame(&data, &mut state, vec![]);
        check(&state, 0.0, false);
        click(&mut body, &mut state, "Idle");
        check(&state, 0.0, true);
        click(&mut body, &mut state, "Drive");
        check(&state, 0.5, true);
        check(&other, 0.0, false);
        click(&mut body, &mut state, "Release driver");
        check(&state, 0.5, false);
        click(&mut body, &mut state, "Drive");
        state.function_inputs.insert(key, "integrated_light_power", 0.625);
        let texts = body.frame(&data, &mut state, vec![]);
        body.click(&data, &mut state, SetupBody::reset_of(&texts, "Simulation"));
        check(&state, 0.0, false);
        assert_eq!(state.function_inputs.get(key, "integrated_light_power"), Some(0.625));
        assert!(!state.function_inputs.contains(key, Halo2JeepEngine::CONTROL));
        assert!(!state.function_inputs.contains(key, Halo2JeepEngine::RPM));
    }
}

#[test]
fn gen3_warthog_controls_feed_the_live_graph_and_reset_per_tab() {
    use crate::app::model_preview::harness::kit::kit_preview_with;
    use crate::app::model_preview::load::PreviewLoadSettings;
    use blam_sim::units::vehicle_type_human_jeep::JeepExports;
    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        let Some(root) = kit_root(game) else { continue };
        let path = if game == GameId::HaloReach { r"objects\vehicles\human\warthog\warthog" } else { r"objects\vehicles\warthog\warthog" };
        for game_shaders in [false, true] {
            let settings = PreviewLoadSettings { game_shaders, ..Default::default() };
            let data = kit_preview_with(&root, game, path, "vehicle", *b"vehi", &settings);
            let key = data.geometry_id;
            let graph = data.object_functions.as_ref().expect("vehicle graph");
            assert_eq!(data.gen3_jeep.as_ref().unwrap().maximum_angular_velocity, 9.5);
            let mut state = ModelPreviewState { game_shaders, ..Default::default() };
            let mut body = SetupBody::new();
            let names = ["sound_engine_power".to_owned(), JeepExports::CONTROL.to_owned(), JeepExports::POWER.to_owned()];
            let check = |state: &ModelPreviewState, occupied, power: f32, powered| {
                let values = graph.values_with_activity(&state.function_inputs, key, &names, 0.0, 0);
                let drawn = frame::object_function_values(&data, &state.function_inputs, 0.0);
                eprintln!("{game:?} shaders={game_shaders}: {values:?}");
                assert_eq!((values[0].2, values[1].2, values[2].2), (occupied, occupied, powered));
                assert!((values[0].1 - power).abs() < 1e-6);
                assert_eq!(drawn["sound_engine_power"], values[0].1);
            };
            let click = |body: &mut SetupBody, state: &mut ModelPreviewState, name: &str| {
                let texts = body.frame(&data, state, vec![]);
                let at = texts.iter().find(|(label, _)| label == name).unwrap_or_else(|| panic!("{name} absent: {texts:?}")).1.center();
                body.click(&data, state, at);
            };
            body.frame(&data, &mut state, vec![]);
            check(&state, false, 0.0, false);
            click(&mut body, &mut state, "Idle");
            check(&state, true, 0.0, true);
            click(&mut body, &mut state, "Drive");
            check(&state, true, 0.5438932, true);
            check(&ModelPreviewState::default(), false, 0.0, false);
            click(&mut body, &mut state, "Shift");
            for _ in 0..7 {
                body.frame(&data, &mut state, vec![]);
                super::vehicle::advance_jeep(&body.context, &data, &mut state);
                let first = state.function_inputs.get(key, JeepExports::POWER).unwrap();
                super::vehicle::advance_jeep(&body.context, &data, &mut state);
                assert_eq!(state.function_inputs.get(key, JeepExports::POWER), Some(first));
            }
            let dip = state.function_inputs.get(key, JeepExports::POWER).unwrap();
            assert!(dip < 0.5 && dip > 0.0, "{game:?}: expected the shift dip, got {dip}");
            state.function_inputs.insert(key, JeepExports::POWER, 0.125);
            for _ in 0..35 {
                body.frame(&data, &mut state, vec![]);
                super::vehicle::advance_jeep(&body.context, &data, &mut state);
            }
            assert_eq!(state.function_inputs.get(key, JeepExports::POWER), Some(0.125));
            state.function_inputs.remove(key, JeepExports::POWER);
            check(&state, true, 0.5438932, true);
            click(&mut body, &mut state, "Release driver");
            check(&state, false, 0.0, false);
            assert_eq!(state.function_inputs.get(key, JeepExports::RPM), Some(0.5));
            click(&mut body, &mut state, "Drive");
            let texts = body.frame(&data, &mut state, vec![]);
            body.click(&data, &mut state, SetupBody::reset_of(&texts, "Simulation"));
            check(&state, false, 0.0, false);
            assert!(state.jeep.is_none());
            assert_eq!(state.function_inputs.get(key, JeepExports::POWER), None);
        }
    }
}

#[test]
fn wwise_warthog_simulation_advances_once_per_frame_and_resets() {
    use crate::app::model_preview::harness::kit::kit_preview_with;
    use crate::app::model_preview::load::PreviewLoadSettings;
    use blam_sim::units::vehicle_type_human_jeep::JeepExports;
    for (game, path) in [
        (GameId::Halo4, r"objects\vehicles\human\storm_warthog\storm_warthog"),
        (GameId::Halo2Amp, r"objects\vehicles\h2a_warthog\h2a_warthog"),
    ] {
        let Some(root) = kit_root(game) else { continue };
        for game_shaders in [false, true] {
            let settings = PreviewLoadSettings { game_shaders, ..Default::default() };
            let data = kit_preview_with(&root, game, path, "vehicle", *b"vehi", &settings);
            let key = data.geometry_id;
            let engine = data.gen3_jeep.as_ref().unwrap();
            let params = engine.audio_speed.expect("fake audio speed settings");
            assert_eq!((params.increase, params.boost_increase, params.decrease), (0.002,0.002,0.02));
            assert_eq!((params.non_boost_limit, params.max_speed_scale), (1.0,5.0));
            let graph = data.object_functions.as_ref().unwrap();
            let names = [JeepExports::CONTROL.to_owned(), JeepExports::AUDIO_SPEED.to_owned(), "sound_engine_power".to_owned()];
            let mut body = SetupBody::new();
            let mut state = ModelPreviewState { game_shaders, ..Default::default() };
            let check = |s: &ModelPreviewState, control: bool, expected: f32| {
                let values = graph.values_with_activity(&s.function_inputs, key, &names, 0.0, 0);
                eprintln!("{game:?} shaders={game_shaders}: {values:?}");
                assert_eq!((values[0].2, values[2].2), (control, control));
                assert!((values[1].1 - expected).abs() < 1e-6);
                assert_eq!(frame::object_function_values(&data, &s.function_inputs, 0.0)["sound_engine_power"], values[2].1);
            };
            let click = |body: &mut SetupBody, s: &mut ModelPreviewState, name: &str| {
                let texts = body.frame(&data, s, vec![]);
                let at = texts.iter().find(|(label, _)| label == name).unwrap_or_else(|| panic!("{name} absent: {texts:?}")).1.center();
                body.click(&data, s, at);
            };
            let advance = |body: &mut SetupBody, s: &mut ModelPreviewState, ticks| {
                for _ in 0..ticks {
                    body.frame(&data, s, vec![]);
                    super::vehicle::advance_jeep(&body.context, &data, s);
                    let once = s.function_inputs.get(key, JeepExports::AUDIO_SPEED);
                    assert!(!s.function_inputs.contains(key, JeepExports::AUDIO_SPEED), "drawing a live sample created a manual override");
                    super::vehicle::advance_jeep(&body.context, &data, s);
                    assert_eq!(s.function_inputs.get(key, JeepExports::AUDIO_SPEED), once);
                }
            };
            body.frame(&data, &mut state, vec![]);
            check(&state, false, 0.0);
            click(&mut body, &mut state, "Idle");
            check(&state, true, 0.0);
            click(&mut body, &mut state, "Drive");
            advance(&mut body, &mut state, 100);
            check(&state, true, 0.2);
            check(&ModelPreviewState::default(), false, 0.0);
            click(&mut body, &mut state, "Boost");
            assert!(state.jeep.unwrap().drive.boost);
            assert_eq!(state.function_inputs.get(key, "boost"), None, "audio boost is separate from the unit's boost function");
            assert!((state.function_inputs.get(key, "speed_absolute").unwrap() - 0.3125).abs() < f32::EPSILON);
            advance(&mut body, &mut state, 50);
            check(&state, true, 0.3);
            click(&mut body, &mut state, "Release driver");
            check(&state, false, 0.3);
            advance(&mut body, &mut state, 20);
            check(&state, false, 0.0);
            click(&mut body, &mut state, "Drive");
            advance(&mut body, &mut state, 10);
            check(&state, true, 0.02);
            let texts = body.frame(&data, &mut state, vec![]);
            body.click(&data, &mut state, SetupBody::reset_of(&texts, "Simulation"));
            check(&state, false, 0.0);
            assert!(state.jeep.is_none());
            assert_eq!(state.function_inputs.get(key, JeepExports::AUDIO_SPEED), None);
        }
    }
}

/// Each gen3 game, whether its vehicles export their throttle, and whether
/// they have a fake audio speed.
const GEN3_JEEPS: [(GameId, bool, bool); 5] = [
    (GameId::Halo3, false, false),
    (GameId::Halo3Odst, false, false),
    (GameId::HaloReach, true, false),
    (GameId::Halo4, true, true),
    (GameId::Halo2Amp, true, true),
];

/// A jeep of `game` whose one function maps `import` while a driver is
/// aboard, as a stock mongoose's maps `engine_rpm`.
fn jeep_data(game: GameId, import: &str, max_speed_scale: f32) -> ModelPreviewData {
    use blam_sim::objects::object_functions::{FunctionFlags, ObjectFunction, ObjectFunctions};
    use blam_sim::units::vehicle_type_human_jeep::{FakeAudioSpeed, JeepEngine, JeepExports};
    use blam_tags::tag_function::{FunctionEncoding, H2Function};
    let (_, exports_throttle, fakes_speed) = GEN3_JEEPS.into_iter().find(|(jeep, ..)| *jeep == game).expect("a gen3 game");
    let preview = LoadedRenderModel { game: Some(game), ..LoadedRenderModel::default() };
    let mut data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    data.gen3_jeep = Some(JeepEngine {
        maximum_angular_velocity: 8.0,
        audio_speed: fakes_speed.then_some(FakeAudioSpeed { increase: 0.1, boost_increase: 0.1, decrease: 0.1, non_boost_limit: 1.0, max_speed_scale }),
        gear_ratios: vec![-1.0, 0.5, 1.0],
        exports_throttle,
    });
    let curve = blam_tags::TagFunction::parse_encoded(FunctionEncoding::H2, &H2Function::new_constant(1.0).to_bytes()).expect("a constant");
    data.object_functions = Some(ObjectFunctions {
        functions: vec![ObjectFunction {
            flags: FunctionFlags::default(),
            import: import.to_owned(),
            export: "sound_engine".to_owned(),
            turn_off_with: JeepExports::CONTROL.to_owned(),
            range: String::new(),
            min_value: 0.0,
            function: std::sync::Arc::new(curve),
            scale_by: String::new(),
        }],
        ..Default::default()
    });
    data
}

/// The Simulation card shows for a driver's function of any export the jeep
/// has, a mongoose's `engine_rpm` as much as a warthog's power, and offers
/// what the vehicle exports: no velocity without a max speed scale.
#[test]
fn gen3_simulation_offers_what_each_jeep_exports() {
    use blam_sim::units::vehicle_type_human_jeep::JeepExports;
    for (game, throttle, fakes_speed) in GEN3_JEEPS {
        for max_speed_scale in [0.0, 5.0] {
            let speed = fakes_speed && max_speed_scale > 0.0;
            for (import, shown) in [
                (JeepExports::RPM, true),
                (JeepExports::POWER, true),
                (JeepExports::SPEED, true),
                (JeepExports::CRUISING, true),
                (JeepExports::AUDIO_SPEED, fakes_speed),
                (JeepExports::IN_REVERSE, throttle),
                ("jump", false),
            ] {
                let data = jeep_data(game, import, max_speed_scale);
                let mut state = ModelPreviewState::default();
                let mut body = SetupBody::new();
                body.frame(&data, &mut state, vec![]);
                let texts = body.frame(&data, &mut state, vec![]);
                for (label, offered) in [
                    ("Simulation", true),
                    ("Drive", true),
                    ("Gear ratio", true),
                    ("Engine load", true),
                    ("Throttle", throttle),
                    ("Velocity", speed),
                    ("Boost", speed),
                    ("Audio speed", speed),
                    ("Engine power", !speed),
                ] {
                    assert_eq!(
                        texts.iter().any(|(text, _)| text == label),
                        shown && offered,
                        "{game:?} {import} at scale {max_speed_scale}: {label}"
                    );
                }
            }
        }
    }
}

/// A reload of the same vehicle (a weapon, Game Shaders, a tag edit) goes on
/// with its simulation, sampled on the engine it read; the page before it
/// keeps its own sample until it has settled.
#[test]
fn a_reload_carries_the_vehicle_simulation() {
    use blam_sim::units::vehicle_type_human_jeep::JeepExports;
    for (game, ..) in GEN3_JEEPS {
        let before = jeep_data(game, JeepExports::RPM, 5.0);
        let mut after = jeep_data(game, JeepExports::RPM, 5.0);
        after.gen3_jeep.as_mut().unwrap().maximum_angular_velocity = 16.0;
        let (old, new) = (before.geometry_id, after.geometry_id);
        let mut state = ModelPreviewState::default();
        let mut body = SetupBody::new();
        body.frame(&before, &mut state, vec![]);
        let texts = body.frame(&before, &mut state, vec![]);
        let drive = texts.iter().find(|(text, _)| text == "Drive").expect("Drive").1.center();
        body.click(&before, &mut state, drive);
        let driven = state.jeep.expect("driven").drive;
        assert_eq!(state.function_inputs.get(old, JeepExports::RPM), Some(0.5), "{game:?}");

        state.carry_function_inputs(old, &after);
        state.forget_function_inputs_except(&[new, old]);
        let carried = state.jeep.expect("the reload keeps the simulation");
        assert_eq!((carried.geometry, carried.drive), (new, driven), "{game:?}");
        assert_eq!(state.function_inputs.get(new, JeepExports::CONTROL), Some(1.0), "{game:?}");
        assert_eq!(state.function_inputs.get(new, JeepExports::RPM), Some(0.25), "{game:?}: the engine it read");
        assert_eq!(state.function_inputs.get(old, JeepExports::RPM), Some(0.5), "{game:?}: the settling page's");
        for data in [&before, &after] {
            let texts = body.frame(data, &mut state, vec![]);
            assert_eq!(body.enabled_at(SetupBody::reset_of(&texts, "Simulation")), Some(true), "{game:?}: both pages show it driven");
        }
        state.forget_function_inputs_except(&[new]);
        assert!(state.jeep.is_some());
        assert_eq!(state.function_inputs.get(old, JeepExports::RPM), None, "{game:?}: settled");

        // A reload that reads no jeep engine has nothing to simulate.
        let mut parked = jeep_data(game, JeepExports::RPM, 5.0);
        parked.gen3_jeep = None;
        state.carry_function_inputs(new, &parked);
        state.forget_function_inputs_except(&[parked.geometry_id]);
        assert!(state.jeep.is_none(), "{game:?}");
        assert_eq!(state.function_inputs.get(parked.geometry_id, JeepExports::RPM), None, "{game:?}");
    }
}

/// A moving jeep asks for its next frame as the viewport does: at once with
/// focus, on the slow timer without it.
#[test]
fn a_moving_jeep_waits_between_frames_without_focus() {
    use blam_sim::units::vehicle_type_human_jeep::JeepExports;
    use std::time::Duration;
    let data = jeep_data(GameId::Halo3, JeepExports::RPM, 0.0);
    let mut shifting = ModelPreviewState::default();
    let mut body = SetupBody::new();
    body.frame(&data, &mut shifting, vec![]);
    let texts = body.frame(&data, &mut shifting, vec![]);
    let shift = texts.iter().find(|(text, _)| text == "Shift").expect("Shift").1.center();
    body.click(&data, &mut shifting, shift);
    assert!(shifting.jeep.is_some_and(|jeep| jeep.drive.shift_counter.is_some()));
    for focused in [true, false] {
        let context = egui::Context::default();
        let delay = |number: u32, state: &mut ModelPreviewState| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(100.0))),
                time: Some(f64::from(number) / 60.0),
                focused,
                ..Default::default()
            };
            let output = crate::app::run_ui_test(&context, input, |ui| super::vehicle::advance_jeep(ui.ctx(), &data, state));
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        // The control: a parked jeep asks for nothing once egui has settled.
        let mut parked = ModelPreviewState::default();
        for number in 0..30 {
            delay(number, &mut parked);
        }
        let rest = delay(30, &mut parked);
        assert!(rest > Duration::from_secs(1), "focused {focused}: {rest:?} at rest");
        let moving = delay(31, &mut shifting);
        assert_eq!(moving.is_zero(), focused, "focused {focused}: {moving:?}");
        assert!(moving < Duration::from_millis(100), "focused {focused}: {moving:?}");
    }
}

/// A Halo CE biped with a scenario BSP, two permutations of one region, a
/// weapon it can hold and functions, but no effects.
fn sectioned_object() -> ModelPreviewData {
    let preview = LoadedRenderModel {
        game: Some(GameId::HaloCe),
        regions: vec![RenderModelPreviewRegion {
            name: "body".into(),
            permutations: vec!["base".into(), "alt".into()],
        }],
        ..LoadedRenderModel::default()
    };
    let mut data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    data.scenario_bsps = vec![Some("levels\\a\\a.scenario_structure_bsp".into())];
    data.ce.weapons = Some(blam_sim::units::units_halo1::CeBipedWeapons {
        equippable: Some(vec![
            blam_sim::units::units_halo1::CeEquippable::for_test("weapons\\rifle\\rifle"),
        ]),
        hidden_clips: Default::default(),
    });
    data.ce.functions = Some(Default::default());
    data
}

/// A biped's weapons are listed once its picker opens, not by the load: until
/// then the picker counts none and opening it asks for them. A listed one
/// never asks.
#[test]
fn the_weapon_picker_asks_for_its_weapons_when_first_opened() {
    let opened = |listed: bool| {
        let mut data = sectioned_object();
        if !listed && let Some(weapons) = data.ce.weapons.as_mut() {
            weapons.equippable = None;
        }
        let mut state = ModelPreviewState::default();
        reset_model_preview_selection(&mut state, &data, None);
        let mut body = SetupBody::new();
        body.frame(&data, &mut state, Vec::new());
        let texts = body.frame(&data, &mut state, Vec::new());
        let count = if listed { "(1)" } else { "(…)" };
        let button = texts
            .iter()
            .find(|(text, _)| text == count)
            .unwrap_or_else(|| panic!("no {count} on the picker: {texts:?}"))
            .1
            .center();
        assert!(!state.list_weapons, "nothing asks before it opens");
        body.click(&data, &mut state, button);
        let texts = body.frame(&data, &mut state, Vec::new());
        let listing = texts.iter().any(|(text, _)| text == "Listing weapons…");
        (state.list_weapons, listing)
    };
    assert_eq!(opened(false), (true, true));
    assert_eq!(opened(true), (false, false));
}

/// Without Game Shaders the object's functions get no card, though it has
/// some: only Game Shaders read them.
#[test]
fn the_functions_card_shows_with_game_shaders_alone() {
    let data = sectioned_object();
    let shown = |game_shaders| {
        let mut state = ModelPreviewState {
            game_shaders,
            ..Default::default()
        };
        reset_model_preview_selection(&mut state, &data, None);
        let mut body = SetupBody::new();
        body.frame(&data, &mut state, Vec::new());
        let texts = body.frame(&data, &mut state, Vec::new());
        texts.iter().any(|(text, _)| text == "Object Functions")
    };
    assert!(shown(true));
    assert!(!shown(false));
}

/// Each section shows only with something in it, and its Reset is enabled
/// only once something in it is changed, and puts that back.
#[test]
fn setup_sections_reset_what_they_hold_and_only_once_it_changed() {
    const TITLES: [&str; 4] = [
        "Structure BSPs",
        "Permutations",
        "Weapons",
        "Object Functions",
    ];
    let data = sectioned_object();
    // The Effects and Object Functions cards show with Game Shaders alone.
    let mut state = ModelPreviewState {
        game_shaders: true,
        ..Default::default()
    };
    reset_model_preview_selection(&mut state, &data, None);
    let mut body = SetupBody::new();
    body.frame(&data, &mut state, Vec::new());
    let texts = body.frame(&data, &mut state, Vec::new());
    assert!(
        !texts.iter().any(|(text, _)| text == "Effects"),
        "an Effects section with no effects: {texts:?}"
    );
    for title in TITLES {
        let at = SetupBody::reset_of(&texts, title);
        assert_eq!(
            body.enabled_at(at),
            Some(false),
            "{title}'s Reset with nothing changed"
        );
    }

    state.scenario_bsp_selection.insert(0);
    state.region_selections.get_mut("body").unwrap().permutation = "alt".into();
    state.weapon = Some("weapons\\rifle\\rifle".into());
    state
        .ce
        .function_inputs
        .insert((data.geometry_id, 0), [0.5; 4]);
    let texts = body.frame(&data, &mut state, Vec::new());
    for title in TITLES {
        let at = SetupBody::reset_of(&texts, title);
        assert_eq!(
            body.enabled_at(at),
            Some(true),
            "{title}'s Reset with it changed"
        );
    }

    for title in TITLES {
        let texts = body.frame(&data, &mut state, Vec::new());
        body.click(&data, &mut state, SetupBody::reset_of(&texts, title));
    }
    assert!(state.scenario_bsp_selection.is_empty());
    assert_eq!(state.region_selections["body"].permutation, "base");
    assert_eq!(state.weapon, None);
    assert!(
        state.reload_carry.is_some(),
        "the selection rides the weapon's reload"
    );
    assert!(state.ce.function_inputs.is_empty());
}

/// Halo CE's Effects reset puts its scales back and forgets its plays and
/// shots, of this object only.
#[test]
fn halo_ce_effects_reset_forgets_this_objects_plays() {
    let controls = crate::app::model_preview::ce::panel::CONTROLS.effects;
    let data = sectioned_object();
    let mut state = ModelPreviewState::default();
    assert!(!(controls.changed)(&data, &state));
    state.ce.event_scales = [0.5, 0.5];
    assert!((controls.changed)(&data, &state));
    (controls.reset)(&data, &mut state);
    assert!(!(controls.changed)(&data, &state));
    state.ce.event_counts.insert((data.geometry_id, 0), 2);
    state.ce.event_counts.insert((data.geometry_id + 1, 0), 3);
    assert!((controls.changed)(&data, &state));
    (controls.reset)(&data, &mut state);
    assert!(!(controls.changed)(&data, &state));
    assert_eq!(
        state.ce.event_counts.len(),
        1,
        "another object's plays went too"
    );
}

/// The shared Effects and Object Functions sections split the object's
/// inputs between them: each resets its own and leaves the other's.
#[test]
fn effects_and_functions_reset_their_own_inputs() {
    use super::functions::{held_inputs, release_inputs};
    let mut state = ModelPreviewState::default();
    let (events, sliders) = (["fire"], ["speed"]);
    state.function_inputs.insert(7, "fire", 1.0);
    state.function_inputs.insert(7, "speed", 0.3);
    state.function_inputs.insert(8, "fire", 1.0);
    assert!(held_inputs(&state, 7, &events));
    assert!(held_inputs(&state, 7, &sliders));
    release_inputs(&mut state, 7, &events);
    assert!(!held_inputs(&state, 7, &events));
    assert!(
        held_inputs(&state, 7, &sliders),
        "the slider went with the effect"
    );
    assert!(state.function_inputs.contains(8, "fire"));
    release_inputs(&mut state, 7, &sliders);
    assert!(!held_inputs(&state, 7, &sliders));
    assert_eq!(state.function_inputs.len(), 1);
}

/// A load keeps only the inputs of the geometry it drew and the settling
/// page's: an earlier load's, Halo 2's by name and Halo CE's by object, are
/// dropped once carried, not left for nothing to read.
#[test]
fn a_load_drops_the_inputs_of_earlier_loads() {
    let mut state = ModelPreviewState::default();
    state.function_inputs.insert(7, "heat", 0.5);
    state.function_inputs.carry(7, 8);
    state.function_inputs.insert(9, "speed", 0.3);
    state.ce.function_inputs.insert((7, 0), [0.1; 4]);
    state.ce.carry_function_inputs(7, 8);
    state.forget_function_inputs_except(&[8, 9]);
    assert!(!state.function_inputs.contains(7, "heat"), "the old geometry's went");
    assert!(state.function_inputs.contains(8, "heat"), "carried");
    assert!(state.function_inputs.contains(9, "speed"), "the settling page's stays");
    assert_eq!(state.ce.function_inputs.len(), 1);
    assert!(state.ce.function_inputs.contains_key(&(8, 0)));
    state.forget_function_inputs_except(&[8]);
    assert_eq!(state.function_inputs.len(), 1, "settled: only the loaded geometry's");
}

/// A name an earlier load set, carried through a reload into geometry that
/// reads no such input, lights neither card's Reset: no row shows it.
#[test]
fn a_carried_input_no_row_shows_leaves_the_cards_at_rest() {
    use super::functions::held_inputs;
    let mut state = ModelPreviewState::default();
    let (events, sliders) = (["fire"], ["speed"]);
    state.function_inputs.insert(7, "old_weapon_heat", 0.8);
    assert!(!held_inputs(&state, 7, &events));
    assert!(!held_inputs(&state, 7, &sliders), "the carried name has no slider here");
}

/// A region's permutations are a dropdown: it opens on a search field that
/// narrows the list, and picking one sets and turns on the region.
#[test]
fn permutation_dropdown_filters_and_picks() {
    let data = sectioned_object();
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, None);
    state.region_selections.get_mut("body").unwrap().enabled = false;
    let mut body = SetupBody::new();
    body.frame(&data, &mut state, Vec::new());
    let texts = body.frame(&data, &mut state, Vec::new());
    let count = |texts: &[(String, egui::Rect)], needle: &str| {
        texts.iter().filter(|(text, _)| text == needle).count()
    };
    assert_eq!(
        count(&texts, "alt"),
        0,
        "a closed dropdown lists nothing: {texts:?}"
    );
    let button = texts
        .iter()
        .find(|(text, _)| text == "base")
        .expect("the dropdown")
        .1;
    body.click(&data, &mut state, button.center());
    let texts = body.frame(&data, &mut state, Vec::new());
    assert_eq!(count(&texts, "alt"), 1, "the open list: {texts:?}");
    assert_eq!(
        count(&texts, "base"),
        2,
        "the button and the list: {texts:?}"
    );
    body.frame(&data, &mut state, vec![egui::Event::Text("al".into())]);
    let texts = body.frame(&data, &mut state, Vec::new());
    assert_eq!(count(&texts, "base"), 1, "the filter kept base: {texts:?}");
    let alt = texts
        .iter()
        .find(|(text, _)| text == "alt")
        .expect("alt listed")
        .1;
    body.click(&data, &mut state, alt.center());
    let selection = &state.region_selections["body"];
    assert_eq!(selection.permutation, "alt");
    assert!(
        selection.enabled,
        "picking a permutation turns its region on"
    );
}

/// An object's bounding sphere is its bounding radius about its bounding
/// offset, found under the parent groups' fields; none until the radius is
/// set, and none for a tag that is no object.
#[test]
fn an_objects_bounding_sphere_reads_its_radius_and_offset() {
    let definitions = crate::core::bundled::locate_definitions_root();
    let mut biped = blam_tags::TagFile::new(definitions.join("halo3_mcc/biped.json")).unwrap();
    let game = Some(GameId::Halo3);
    assert_eq!(super::view_menu::object_bounding_sphere(&biped, game), None);
    // The parent groups' fields sit in a struct named after each.
    let (radius, offset) = ("unit/object/bounding radius", "unit/object/bounding offset");
    let mut root = biped.root_mut();
    root.field_path_mut(radius)
        .unwrap_or_else(|| panic!("{radius}"))
        .set(blam_tags::TagFieldData::Real(0.75))
        .unwrap();
    root.field_path_mut(offset)
        .unwrap_or_else(|| panic!("{offset}"))
        .set(blam_tags::TagFieldData::RealPoint3d(blam_tags::math::RealPoint3d {
            x: 0.0,
            y: 0.0,
            z: 0.5,
        }))
        .unwrap();
    let sphere = super::view_menu::object_bounding_sphere(&biped, game).expect("a sphere");
    assert_eq!(sphere.radius, 0.75);
    assert_eq!(sphere.center, [0.0, 0.0, 0.5]);

    let render = blam_tags::TagFile::new(definitions.join("halo3_mcc/render_model.json")).unwrap();
    assert_eq!(super::view_menu::object_bounding_sphere(&render, game), None);
}

/// With the H3 and Halo CE kits: a shipped object's bounding sphere sits
/// about its root node, as the game puts it, so it holds the middle of what
/// it bounds. From the object's origin, a biped's sat at its feet.
#[test]
fn a_shipped_objects_bounding_sphere_holds_its_geometry() {
    use crate::app::model_preview::harness::kit::kit_preview;
    let cases: &[(GameId, &str, &str, &[u8; 4])] = &[
        (GameId::Halo3, r"objects\characters\masterchief\masterchief", "biped", b"bipd"),
        (GameId::Halo3, r"objects\weapons\rifle\assault_rifle\assault_rifle", "weapon", b"weap"),
        (GameId::Halo3, r"objects\vehicles\warthog\warthog", "vehicle", b"vehi"),
        (GameId::HaloCe, r"characters\cyborg\cyborg", "biped", b"bipd"),
        (GameId::HaloCe, r"vehicles\warthog\mp_warthog", "vehicle", b"vehi"),
    ];
    for (game, path, extension, group) in cases {
        let Some(root) = kit_root(*game) else { continue };
        let source = crate::app::model_preview::harness::kit::kit_source(*game).unwrap();
        let tag = crate::app::export::load_referenced_tag_from_source(&source, path, extension, **group)
            .unwrap_or_else(|error| panic!("{game:?} {path}: {error}"));
        let sphere = super::view_menu::object_bounding_sphere(&tag, Some(*game));
        let data = kit_preview(&root, *game, path, extension, **group);
        let mut min = [f32::MAX; 3];
        let mut max = [f32::MIN; 3];
        for vertex in &data.model.vertices {
            for axis in 0..3 {
                min[axis] = min[axis].min(vertex.position[axis]);
                max[axis] = max[axis].max(vertex.position[axis]);
            }
        }
        let mid: Vec<f32> = (0..3).map(|a| (min[a] + max[a]) * 0.5).collect();
        let state = ModelPreviewState::default();
        let root = crate::app::model_preview::animation::armature_node_matrices(&data, &state);
        let placed = sphere
            .expect("a bounding sphere")
            .about_root(root.first());
        let distance = (0..3)
            .map(|axis| (placed.center[axis] - mid[axis]).powi(2))
            .sum::<f32>()
            .sqrt();
        assert!(
            distance < placed.radius * 0.5,
            "{game:?} {path}: {placed:?} about the middle {mid:?}"
        );
    }
}

/// With `BLAM_TEST_H3EK`: the Model Preview card's header fits its width,
/// from wide down to narrow: no two of its labels or icons overlap, and
/// none leaves the card. Posing, the header carries its most.
#[test]
fn the_preview_header_never_overlaps_itself() {
    use crate::app::model_preview::load::TagReader;
    use crate::app::{TagEntry, TagEntryLocation};
    let Some(root) = kit_root(GameId::Halo3) else {
        return;
    };
    let path = "objects\\characters\\masterchief\\masterchief";
    let data = crate::app::model_preview::harness::kit::kit_preview(&root, GameId::Halo3, path, "biped", *b"bipd");
    let source = TagSource::LooseFolder {
        root: root.clone(),
        game: Some(GameId::Halo3),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let tag = TagReader::new(&source).load(path, "biped", *b"bipd").unwrap();
    let entry = TagEntry {
        key: format!("{path}.biped"),
        display_path: format!("{path}.biped"),
        group_tag: u32::from_be_bytes(*b"bipd"),
        group_name: Some("biped".into()),
        location: TagEntryLocation::LooseFile(root.join("objects/characters/masterchief/masterchief.biped")),
    };
    let panel = super::layout::PreviewPanel {
        tag: &tag,
        entry: &entry,
        source_game: Some(GameId::Halo3),
        supports_textures: true,
        own_view: None,
        data: &data,
        reloading: false,
    };
    for width in [1400.0_f32, 1000.0, 800.0, 640.0, 520.0, 440.0, 380.0, 340.0] {
        let mut state = ModelPreviewState::default();
        state.pose.on = true;
        state.pose.follow(&data.model.nodes);
        state.pose.turns.insert(0, blam_tags::math::RealQuaternion::IDENTITY);
        // Untextured, so the viewport draws rather than waiting on textures.
        state.set_shading(crate::app::model_preview::state::ModelShading::Solid);
        let context = egui::Context::default();
        let mut card = egui::Rect::NOTHING;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let output = crate::app::run_ui_test(
                &context,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width + 40.0, 500.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut requests = super::layout::SetupRequests::default();
                        ui.allocate_ui(Vec2::new(width, 480.0), |ui| {
                            ui.set_width(width);
                            card = ui.max_rect();
                            super::layout::draw_preview_card(ui, &panel, &mut state, &mut requests, 460.0);
                        });
                    });
                },
            );
            shapes = output.shapes;
        }
        // What the header paints: each label's and each icon's bounds.
        let header = egui::Rect::from_min_size(card.min, Vec2::new(card.width(), super::layout::PREVIEW_HEADER_HEIGHT));
        let mut pieces: Vec<egui::Rect> = Vec::new();
        let mut labels = String::new();
        for clipped in &shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && header.contains(text.visual_bounding_rect().center())
            {
                labels.push_str(text.galley.text());
                labels.push('|');
            }
            let rect = match &clipped.shape {
                egui::Shape::Text(text) => text.visual_bounding_rect(),
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
                _ => continue,
            };
            // A hair's overlap at an edge is anti-aliasing, not a clash.
            let rect = rect.shrink(1.0);
            if rect.is_positive() && header.contains(rect.center()) {
                pieces.push(rect);
            }
        }
        assert!(pieces.len() > 3, "{width}: the header drew its controls");
        // Nothing in the header is cut at its top or bottom, where a hovered
        // button's outline stands a point past its frame.
        for clipped in &shapes {
            let rect = clipped.shape.visual_bounding_rect();
            if rect.is_positive() && header.contains(rect.center()) {
                let clip = clipped.clip_rect;
                assert!(
                    clip.top() <= rect.top() - 1.0 && clip.bottom() >= rect.bottom() + 1.0,
                    "{width}: {rect:?} is cut by {clip:?}"
                );
            }
        }
        if width >= 1000.0 {
            assert!(labels.contains("Refresh Model") && labels.contains("Pose"), "{width}: {labels}");
        }
        // Pose's tools ride in the viewport, not the header.
        assert!(!labels.contains("Rotate"), "{width}: {labels}");
        let strip = shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "Rotate" => Some(text.visual_bounding_rect()),
            _ => None,
        });
        let strip = strip.unwrap_or_else(|| panic!("{width}: no Rotate in the viewport"));
        assert!(strip.top() > header.bottom() && strip.left() < card.left() + 200.0, "{width}: {strip:?}");
        for (index, a) in pieces.iter().enumerate() {
            assert!(a.min.x >= card.min.x - 1.0 && a.max.x <= card.max.x + 1.0, "{width}: {a:?} leaves the card {card:?}");
            for b in &pieces[index + 1..] {
                assert!(!a.intersects(*b), "{width}: {a:?} overlaps {b:?}");
            }
        }
    }
}

/// A still page (the held one, drawn disabled while the next model loads)
/// shows the old model's regions without adding them to the live
/// selections; drawn live, the same rows do.
#[test]
fn a_still_page_adds_nothing_to_the_live_region_selections() {
    let preview = LoadedRenderModel {
        regions: vec![RenderModelPreviewRegion {
            name: "old_region".into(),
            permutations: vec!["base".into()],
        }],
        ..LoadedRenderModel::default()
    };
    let data = model_preview_data(String::new(), String::new(), preview, Vec::new());
    let drawn = |enabled: bool| {
        let context = egui::Context::default();
        let mut state = ModelPreviewState::default();
        let _ = crate::app::run_ui_test(&context, egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    let mut rows = super::rows::CardRows::default();
                    draw_variant_controls(ui, &data, &mut state, &mut rows);
                });
            });
        });
        state.region_selections
    };
    assert!(drawn(false).is_empty(), "the still page wrote a selection");
    assert!(drawn(true).contains_key("old_region"));
}

/// A still page leaves the variant alone too: the live selection names the
/// base, not the variant selected, and drawn live the selector adopts the
/// base; drawn still it keeps the selected variant and every selection.
#[test]
fn a_still_page_leaves_the_selected_variant_and_selections_alone() {
    let preview = LoadedRenderModel {
        regions: vec![RenderModelPreviewRegion {
            name: "head".into(),
            permutations: vec!["base".into(), "helmet".into()],
        }],
        ..LoadedRenderModel::default()
    };
    let variant = blam_sim::models::models::ModelVariant {
        name: "helmeted".to_owned(),
        regions: std::collections::HashMap::from([("head".to_owned(), "helmet".to_owned())]),
        hidden_regions: Default::default(),
        muted_nodes: Vec::new(),
    };
    let data = model_preview_data(String::new(), String::new(), preview, vec![variant]);
    let drawn = |enabled: bool| {
        let context = egui::Context::default();
        let mut state = ModelPreviewState { selected_variant: Some(0), ..Default::default() };
        state.region_selections.insert(
            "head".to_owned(),
            ModelRegionSelection { enabled: true, permutation: "base".to_owned() },
        );
        for _ in 0..2 {
            let _ = crate::app::run_ui_test(&context, egui::RawInput::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let mut rows = super::rows::CardRows::default();
                        draw_variant_selector(ui, &data, &mut state, &mut rows, &mut |_, _| {});
                        draw_variant_controls(ui, &data, &mut state, &mut rows);
                    });
                });
            });
        }
        state
    };
    let still = drawn(false);
    assert_eq!(still.selected_variant, Some(0), "the still page adopted a variant");
    assert_eq!(still.region_selections.len(), 1);
    assert_eq!(still.region_selections["head"].permutation, "base");
    // Drawn live, the same selection is the base's, and is adopted.
    assert_eq!(drawn(true).selected_variant, None);
}

#[test]
fn object_permutation_memos_follow_manual_picks_and_reloaded_variants() {
    use super::functions::{active_variant, permutations_changed};
    use crate::app::model_preview::selection::ActiveVariant;
    use blam_sim::models::models::ModelVariant;

    let load = |variants| model_preview_data(
        "test".into(), "test".into(), LoadedRenderModel {
            regions: vec![RenderModelPreviewRegion {
                name: "head".into(),
                permutations: vec!["base".into(), "helmet".into()],
            }],
            ..Default::default()
        }, variants,
    );
    let data = load(vec![ModelVariant {
        name: "helmeted".into(),
        regions: std::collections::HashMap::from([("head".into(), "helmet".into())]),
        hidden_regions: Default::default(),
        muted_nodes: Vec::new(),
    }]);
    let mut state = ModelPreviewState::default();
    reset_model_preview_selection(&mut state, &data, None);

    let check = |data: &ModelPreviewData, state: &mut ModelPreviewState, changed, variant| {
        for _ in 0..2 {
            assert_eq!(permutations_changed(data, state), changed);
            assert_eq!(active_variant(data, state), variant);
        }
    };
    check(&data, &mut state, false, ActiveVariant::Base);
    state.region_selections.get_mut("head").unwrap().permutation = "helmet".into();
    check(&data, &mut state, true, ActiveVariant::Variant(0));
    state.selected_variant = Some(0);
    check(&data, &mut state, false, ActiveVariant::Variant(0));
    state.region_selections.get_mut("head").unwrap().enabled = false;
    check(&data, &mut state, true, ActiveVariant::Custom);
    state.region_selections.get_mut("head").unwrap().enabled = true;
    check(&data, &mut state, false, ActiveVariant::Variant(0));

    let reloaded = load(Vec::new());
    check(&reloaded, &mut state, true, ActiveVariant::Custom);
    // The old page can still be drawn while a replacement settles.
    check(&data, &mut state, false, ActiveVariant::Variant(0));
}

#[test]
fn object_overlay_memo_follows_pending_state_and_mesh_merge() {
    use super::view_menu::overlay_layers_available;
    use crate::app::model_preview::data::NEXT_MODEL_GEOMETRY_ID;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    let mut data = model_preview_data(
        "test".into(), "test".into(), LoadedRenderModel::default(), Vec::new(),
    );
    let mut state = ModelPreviewState::default();
    assert_eq!(overlay_layers_available(&data, &mut state), (true, true));
    state.overlays_loaded = true;
    assert_eq!(overlay_layers_available(&data, &mut state), (false, false));
    assert_eq!(overlay_layers_available(&data, &mut state), (false, false));
    let before_merge = data.clone();
    Arc::make_mut(&mut data.model).batches.push(RenderModelBatch {
        layer: RenderModelLayer::Collision, ..Default::default()
    });
    data.mesh_id = NEXT_MODEL_GEOMETRY_ID.fetch_add(1, Ordering::Relaxed);
    assert_eq!(overlay_layers_available(&data, &mut state), (true, false));
    assert_eq!(overlay_layers_available(&before_merge, &mut state), (false, false));
    assert_eq!(overlay_layers_available(&data, &mut state), (true, false));
}

/// A unit holding a weapon asks for a load when its variant is picked after
/// the load: its weapons attach under the variant picked
/// (`ModelPreviewState::weapon_variant`, `attach_unit_weapons`'s variant),
/// as the sound follows the pick. With no weapon held a pick asks for no
/// load; while no page is loaded the last load's answer stands.
#[test]
fn picking_a_variant_reattaches_held_weapons() {
    let variant = |name: &str| blam_sim::models::models::ModelVariant {
        name: name.to_owned(),
        regions: Default::default(),
        hidden_regions: Default::default(),
        muted_nodes: Vec::new(),
    };
    let data = model_preview_data(String::new(), String::new(), LoadedRenderModel::default(), vec![variant("campaign"), variant("mp")]);
    let mut state = ModelPreviewState { selected_variant: Some(0), loaded_key: Some("unit".to_owned()), ..Default::default() };
    state.data = Some(Ok(data));
    assert_eq!(state.weapon_variant(), None, "no weapon held");
    state.selected_variant = Some(1);
    assert!(state.loaded.is_requested_by(&state), "a pick without a held weapon asks for no load");
    state.weapon = Some("objects\\weapons\\rifle\\rifle".to_owned());
    state.loaded.weapon = state.weapon.clone();
    state.loaded.weapon_variant = Some("campaign".to_owned());
    assert_eq!(state.weapon_variant().as_deref(), Some("mp"));
    assert!(!state.loaded.is_requested_by(&state), "the weapon was attached under another variant");
    state.loaded.weapon_variant = state.weapon_variant();
    assert!(state.loaded.is_requested_by(&state));
    state.selected_variant = None;
    assert_eq!(state.weapon_variant().as_deref(), Some(""), "the base selection: the object's default");
    // A load in flight: the last load's answer stands.
    state.data = None;
    assert_eq!(state.weapon_variant().as_deref(), Some("mp"));
}

/// The reload a variant pick makes while a unit holds a weapon carries the
/// page's function inputs (`reload_carry`: the old geometry's id, no region
/// selections, so the pick's own stand), as a weapon change's does; a pick
/// the weapons are already attached under carries nothing, and a carry a
/// weapon change already noted is kept.
#[test]
fn a_variant_picks_reload_carries_function_inputs() {
    let variant = |name: &str| blam_sim::models::models::ModelVariant {
        name: name.to_owned(),
        regions: Default::default(),
        hidden_regions: Default::default(),
        muted_nodes: Vec::new(),
    };
    let data = model_preview_data(String::new(), String::new(), LoadedRenderModel::default(), vec![variant("campaign"), variant("mp")]);
    let geometry_id = data.geometry_id;
    let mut state = ModelPreviewState { selected_variant: Some(1), loaded_key: Some("unit".to_owned()), ..Default::default() };
    state.data = Some(Ok(data));
    state.weapon = Some("objects\\weapons\\rifle\\rifle".to_owned());
    state.loaded.weapon = state.weapon.clone();
    state.loaded.weapon_variant = Some("mp".to_owned());
    // The control: the weapons are attached under the variant asked for.
    state.carry_inputs_through_variant_reload(Some("mp"));
    assert!(state.reload_carry.is_none(), "no variant change: nothing carried");
    state.carry_inputs_through_variant_reload(Some("campaign"));
    let (carried, regions) = state.reload_carry.clone().expect("the variant pick's reload carries");
    assert_eq!(carried, geometry_id, "the old geometry's id, for its function inputs");
    assert!(regions.is_empty(), "the pick's own region selections stand");
    // A carry already noted stands.
    state.reload_carry = Some((7, std::collections::HashMap::new()));
    state.carry_inputs_through_variant_reload(Some("campaign"));
    assert_eq!(state.reload_carry.as_ref().map(|(id, _)| *id), Some(7));
}
