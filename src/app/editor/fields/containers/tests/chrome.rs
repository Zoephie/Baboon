use super::*;

#[test]
fn containers_leave_eight_points_before_fields_and_adjacent_containers() {
    for blocks in [false, true] {
        for open in [false, true] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let mut following_top = 0.0;
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for index in 0..2 {
                    if blocks {
                        draw_foundation_block_control(
                            ui,
                            BlockControl {
                                name: "Block",
                                selected_label: "0. entry",
                                selected_index: 0,
                                count: 1,
                                max_count: None,
                                editable: true,
                                allow_structural: true,
                                view_scope: "spacing",
                                tag_key: "test",
                                path_salt: &format!("block_{index}"),
                                depth: 0,
                                default_open: true,
                                open_override: Some(open),
                                show_search_jump: false,
                                paste_gate: PasteGate::Empty,
                                block_size_label: None,
                            }, |_| "0. entry".to_owned(), |ui| {
                                ui.label("Field");
                            });
                    } else {
                        draw_foundation_group(ui, "Group", index, 0, open, Some(open), |ui| {
                            ui.label("Field");
                        });
                    }
                }
                following_top = ui.allocate_exact_size(Vec2::new(100.0, 24.0), Sense::hover()).0.top();
            });
            let outlines: Vec<_> = output.shapes.iter().filter_map(|paint| match &paint.shape {
                egui::Shape::Rect(rect) if rect.stroke.width == 1.0
                    && rect.stroke.color == foundation_block_edge()
                    && rect.corner_radius.nw == FOUNDATION_CONTAINER_RADIUS as u8
                    && rect.rect.width() > 300.0 => Some(rect.rect),
                _ => None,
            }).collect();
            assert_eq!(outlines.len(), 2);
            assert!((outlines[1].top() - outlines[0].bottom() - 8.0).abs() < 0.1,
                "adjacent containers share one 8pt gap: blocks={blocks}, open={open}, {outlines:?}");
            assert!((following_top - outlines[1].bottom() - 8.0).abs() < 0.1,
                "the following field gets an 8pt gap: blocks={blocks}, open={open}");
        }
    }
}

#[test]
fn nested_blocks_and_fields_use_fixed_local_padding() {
    fn nested(ui: &mut Ui, depth: usize, flags: TagField<'_>, positions: &mut Vec<(usize, f32, f32)>) {
        let left = ui.cursor().left();
        draw_foundation_block_control(
            ui,
            BlockControl {
                name: &format!("Depth {depth}"),
                selected_label: "0. entry",
                selected_index: 0,
                count: 1,
                max_count: None,
                editable: true,
                allow_structural: true,
                view_scope: "padding",
                tag_key: "test",
                path_salt: &format!("block_{depth}"),
                depth,
                default_open: true,
                open_override: Some(true),
                show_search_jump: false,
                paste_gate: PasteGate::Empty,
                block_size_label: None,
            }, |_| "0. entry".to_owned(), |ui| {
                positions.push((depth, ui.max_rect().left(), ui.max_rect().left() - left));
                with_test_edit_context(|edit| {
                    draw_foundation_editable_text_row(ui, FieldRow { meta: &field_display_meta(&format!("field_depth_{depth}")), depth, path: &format!("number_{depth}") }, "0", "real", 140.0, edit);
                    draw_foundation_flags_row(ui, FieldRow { meta: &field_display_meta(&format!("flags_depth_{depth}")), depth, path: &format!("flags_{depth}") }, 0, &[], flags, edit);
                });
                if depth < 3 { nested(ui, depth + 1, flags, positions); }
            });
    }
    let tag = TagFile::new(locate_definitions_root().join("halo3_mcc/damage_effect.json")).unwrap();
    let root = tag.root();
    let flags = root.fields_all().find(|field| matches!(field.options(), Some(blam_tags::TagOptions::Flags(_)))).unwrap();
    for width in [450.0, 1200.0] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut positions = Vec::new();
        let mut painted = Vec::new();
        let mut group_inset = 0.0;
        for _ in 0..2 {
            positions.clear();
            let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 5000.0))),
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let group_left = ui.cursor().left();
                    draw_foundation_group(ui, "Overall group", "overall_padding", 0, true, Some(true), |ui| {
                        group_inset = ui.max_rect().left() - group_left;
                        nested(ui, 0, flags, &mut positions);
                    });
                });
            });
            painted = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
                _ => None,
            }).collect::<Vec<_>>();
        }
        assert_eq!(positions.len(), 4);
        let inset = positions[0].2;
        assert!((group_inset - inset).abs() < 1.0, "the overall group and nested block bodies use the same inset");
        for (depth, body_left, body_inset) in positions {
            assert!((body_inset - inset).abs() < 1.0, "block body padding is fixed at depth {depth}, {width}px");
            for label in [format!("field_depth_{depth}"), format!("flags_depth_{depth}")] {
                let rect = painted.iter().find(|(text, _)| *text == label).unwrap().1;
                assert!((rect.left() - body_left - FOUNDATION_LABEL_INSET).abs() < 1.0,
                    "{label} uses the same local field padding at {width}px");
            }
        }
    }
}

#[test]
fn foundation_selected_width_reserves_only_current_header_cells() {
    assert_eq!(foundation_selected_width(1_000.0), 398.0);
    assert_eq!(foundation_selected_width(500.0), 120.0);
    assert_eq!(foundation_selected_width(2_000.0), 420.0);
}

/// A header whose controls wrap onto rows of their own keeps its height
/// from frame to frame. Centred, the rows sat at the middle of the last
/// frame's height and the header doubled each frame, pushing a model's
/// Permutations card far off the sidebar.
#[test]
fn a_wrapped_header_keeps_its_height() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(320.0, 2000.0),
        )),
        ..Default::default()
    };
    let mut heights = Vec::new();
    for _ in 0..8 {
        let mut height = 0.0;
        crate::app::run_ui_test(&ctx, input(), |ui| {
            let top = ui.cursor().top();
            draw_resettable_box(ui, "Permutations", "wrapped", false, |ui, part| {
                if part == BoxPart::Controls {
                    for _ in 0..3 {
                        ui.add_sized([120.0, 24.0], egui::Button::new("control"));
                    }
                }
            });
            height = ui.cursor().top() - top;
        });
        heights.push(height);
    }
    let settled = heights[heights.len() - 1];
    assert_eq!(heights[heights.len() - 2], settled, "{heights:?}");
    assert!(settled < 200.0, "{heights:?}");
}

/// A sidebar card's header keeps its Reset at the right end of the title
/// row; header controls (a picker and actions) follow the title where they fit and
/// take a row of their own under it where they do not, inside the card at
/// every width, down to the narrowest the model preview's setup sidebar
/// goes.
#[test]
fn setup_card_header_wraps_its_controls_under_the_title_when_narrow() {
    use crate::app::model_preview::state::MIN_MODEL_SETUP_WIDTH;
    use crate::app::ui_kit::button_icons::{ButtonIcon, icon_text_button, icon_text_dropdown_button};
    use crate::app::ui_kit::style::{BUTTON_HEIGHT, foundation_fonts, foundation_style};
    use egui::Vec2;
    let mut wrapped_at = Vec::new();
    for width in [MIN_MODEL_SETUP_WIDTH, 300.0, 360.0, 520.0, 900.0] {
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        context.set_global_style(foundation_style());
        let (mut card, mut controls, mut reset) = (
            egui::Rect::NOTHING,
            egui::Rect::NOTHING,
            egui::Rect::NOTHING,
        );
        // The header sizes its rows from the widths its controls drew at
        // the frame before.
        for _ in 0..3 {
            let _ = crate::app::run_ui_test(
                &context,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(width, 400.0),
                    )),
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(context, |ui| {
                            let top = ui.cursor().top();
                            draw_foundation_box(ui, "Permutations", "card", |ui, part| {
                                match part {
                                    BoxPart::Controls => {
                                        // A picker between arrows, as a
                                        // header's controls might be.
                                        ui.add_sized(
                                            Vec2::new(24.0, BUTTON_HEIGHT),
                                            egui::Button::new("<"),
                                        );
                                        ui.add_sized(
                                            Vec2::new(150.0, BUTTON_HEIGHT),
                                            egui::Button::new("0. default"),
                                        );
                                        ui.add_sized(
                                            Vec2::new(24.0, BUTTON_HEIGHT),
                                            egui::Button::new(">"),
                                        );
                                        icon_text_dropdown_button(
                                            ui,
                                            ButtonIcon::Save,
                                            "Save",
                                            |_| {},
                                        );
                                        icon_text_button(ui, ButtonIcon::Garbage, "Delete", true);
                                        controls = ui.min_rect();
                                    }
                                    BoxPart::Trailing => {
                                        reset = ui.button("R").rect;
                                    }
                                    BoxPart::Body => {}
                                }
                            });
                            card = egui::Rect::from_min_max(
                                egui::pos2(0.0, top),
                                egui::pos2(width, ui.min_rect().bottom()),
                            );
                        });
                },
            );
        }
        let title_row = reset.center().y;
        assert!(
            reset.right() <= card.right() - 7.0,
            "width {width}: Reset {reset:?} in {card:?}"
        );
        assert!(
            controls.right() <= card.right() + 1.0,
            "width {width}: controls {controls:?} overflow {card:?}"
        );
        assert!(
            controls.right() <= reset.left() || controls.top() > reset.bottom(),
            "width {width}: controls {controls:?} under Reset {reset:?}"
        );
        if controls.center().y > title_row + 8.0 {
            wrapped_at.push(width);
        } else {
            assert!(
                (controls.center().y - title_row).abs() < 2.0,
                "width {width}: {controls:?}"
            );
        }
    }
    assert!(
        wrapped_at.contains(&MIN_MODEL_SETUP_WIDTH) && !wrapped_at.contains(&900.0),
        "wrapped at {wrapped_at:?}"
    );
}
