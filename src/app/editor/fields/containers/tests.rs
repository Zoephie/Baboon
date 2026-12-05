use super::*;

/// A structure-locked tag offers no paste into an array, any more than
/// into a block: replacing an entry rewrites its string ids and
/// references, which the locked writer refuses.
#[test]
fn a_hovered_selector_leaves_the_arrow_keys_to_a_focused_text_box() {
    assert!(selector_takes_arrow_keys(true, false, false));
    assert!(!selector_takes_arrow_keys(true, false, true));
    assert!(selector_takes_arrow_keys(false, true, true));
    assert!(!selector_takes_arrow_keys(false, false, false));
}

#[test]
fn a_structure_locked_tag_offers_no_paste_into_a_block_or_an_array() {
    let clip = crate::app::editor::state::BlockClipboard {
        game: Some(GameId::Halo3),
        group_tag: 1,
        block_path: "values".to_owned(),
        label: "values".to_owned(),
        element_size: None,
        whole_block: false,
        elements: Vec::new(),
        id: 0,
    };
    let mut sinks = crate::app::editor::state::EditSinks::default();
    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
    edit.game = Some(GameId::Halo3);
    edit.group_tag = 1;
    edit.editable = true;
    edit.block_clipboard = Some(&clip);
    assert!(matches!(clipboard_paste_gate(&edit, "values", None), PasteGate::Ready { .. }));
    edit.structure_locked = true;
    assert!(matches!(clipboard_paste_gate(&edit, "values", None), PasteGate::Empty));
    assert!(matches!(clipboard_paste_gate(&edit, "values", Some(4)), PasteGate::Empty));
}

/// A block header's selected-element label is built once per document
/// revision and selection, not every frame; without a revision it is
/// built every time.
#[test]
fn a_block_headers_selected_label_is_kept_until_the_document_changes() {
    let ctx = egui::Context::default();
    let built = std::cell::Cell::new(0usize);
    with_test_edit_context(|edit| {
        let frame = |edit: &FieldEditContext<'_>, revision: (u64, u64), selected: usize| {
            let mut label = String::new();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                label = selected_element_label(ui, edit, "palette", 10, selected, || {
                    built.set(built.get() + 1);
                    format!("{selected}. crate {}", revision.1)
                });
            });
            label
        };
        edit.document_revision = (1, 1);
        assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
        assert_eq!(frame(&*edit, (1, 1), 2), "2. crate 1");
        assert_eq!(built.get(), 1, "the same revision and selection reuse the label");
        edit.document_revision = (1, 2);
        assert_eq!(frame(&*edit, (1, 2), 2), "2. crate 2");
        assert_eq!(frame(&*edit, (1, 2), 3), "3. crate 2");
        assert_eq!(built.get(), 3);
        edit.document_revision = (0, 0);
        frame(&*edit, (0, 0), 3);
        frame(&*edit, (0, 0), 3);
        assert_eq!(built.get(), 5, "no revision, no cache");
    });
}

/// An open block popup labels its elements once, not every frame: later
/// frames check only the selected element's label, and the count changing,
/// the selected label changing or the popup reopening builds them again.
#[test]
fn an_open_block_popup_labels_its_elements_once() {
    let ctx = egui::Context::default();
    let built = std::cell::Cell::new(0usize);
    let suffix = std::cell::RefCell::new(String::new());
    let cache_id = egui::Id::unique("popup_element_labels_test");
    let frame = |count: usize| {
        built.set(0);
        let mut labels = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let label = |index: usize| {
                built.set(built.get() + 1);
                format!("{index}. Entry{}", suffix.borrow())
            };
            labels = popup_element_labels(ui, cache_id, count, 1, &label).to_vec();
        });
        (built.get(), labels)
    };
    let (first, labels) = frame(100);
    assert_eq!(first, 100);
    assert_eq!(labels[1], ("1. Entry".to_owned(), "1. entry".to_owned()));
    assert_eq!(frame(100).0, 1, "an open popup checks only the selected label");
    assert_eq!(frame(101).0, 101, "a new element labels them all again");
    *suffix.borrow_mut() = " renamed".to_owned();
    let (renamed, labels) = frame(101);
    assert_eq!(renamed, 1 + 101);
    assert_eq!(labels[0].0, "0. Entry renamed");
}

/// A row's display meta shares the definition's text. Help, unit, range and the
/// allowed tag groups used to be copied out of the docs overlay for every visible row,
/// every frame, and thrown away again on the next one -- about four allocations a row
/// for text that never changes (the audit's WP05a-01).
#[test]
fn a_field_row_shares_its_definition_strings() {
    use std::sync::Arc;

    let help: Arc<str> = Arc::from("how far the flag flies");
    let unit: Arc<str> = Arc::from("world units");
    let range: Arc<str> = Arc::from("[0,+inf]");
    let allowed: Arc<[u32]> = Arc::from(vec![u32::from_be_bytes(*b"shdr")]);
    let entry = DefEntry::Field {
        clean_name: "cell width".to_owned(),
        help: Some(help.clone()),
        unit: Some(unit.clone()),
        range: Some(range.clone()),
        tag_reference_allowed: allowed.clone(),
        read_only: true,
        hidden: true,
        slider: None,
    };
    let meta = field_meta_for_entry("cell width", &entry).expect("a field entry");
    assert_eq!(
        meta.help.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&help)),
        "the row copied the definition's help text"
    );
    assert_eq!(
        meta.unit.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&unit)),
        "the row copied the definition's unit"
    );
    assert_eq!(
        meta.range.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&range)),
        "the row copied the definition's range hint"
    );
    assert_eq!(
        Some(Arc::as_ptr(&meta.tag_reference_allowed)),
        Some(Arc::as_ptr(&allowed)),
        "the row copied the definition's allowed groups"
    );
    // The label is the field's own name -- the one string a row has to build, built
    // from the field rather than the schema, as the merge always did -- and the
    // definition's markers still apply.
    assert_eq!(&*meta.label, "cell width");
    assert!(meta.read_only && meta.advanced, "definition markers still apply");
    assert!(
        field_meta_for_entry("cell width", &DefEntry::Explanation { title: "t".into(), body: "b".into() }).is_none(),
        "an explanation entry is not a field"
    );
}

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

/// A block jump queued for one tag is taken only by that tag's pane: a
/// pane showing another tag with a block at the same path leaves it.
#[test]
fn a_block_jump_for_another_tag_is_left_for_that_tags_pane() {
    let ctx = egui::Context::default();
    ctx.data_mut(|data| data.insert_temp(jump_target_id("other"), "block_0".to_owned()));
    let draw = |tag_key: &'static str| {
        crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let _ = draw_foundation_block_control(
                ui,
                BlockControl {
                    name: "Block",
                    selected_label: "0. entry",
                    selected_index: 0,
                    count: 1,
                    max_count: None,
                    editable: true,
                    allow_structural: true,
                    view_scope: "jump",
                    tag_key,
                    path_salt: "block_0",
                    depth: 0,
                    default_open: true,
                    open_override: None,
                    show_search_jump: false,
                    paste_gate: PasteGate::Empty,
                    block_size_label: None,
                }, |_| "0. entry".to_owned(), |_| {});
        });
    };
    draw("this");
    assert!(
        ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_some()),
        "another tag's pane must not consume the jump"
    );
    draw("other");
    assert!(ctx.data(|data| data.get_temp::<String>(jump_target_id("other")).is_none()));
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
                    draw_foundation_editable_text_row(ui, &field_display_meta(&format!("field_depth_{depth}")),
                        "0", "real", depth, 140.0, &format!("number_{depth}"), edit);
                    draw_foundation_flags_row(ui, &field_display_meta(&format!("flags_depth_{depth}")),
                        0, &[], flags, depth, &format!("flags_{depth}"), edit);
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
fn parent_jump_does_not_reach_another_workspace_with_the_same_tag() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let frame = |events| {
        let mut opened = [false; 2];
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1240.0, 600.0))),
            ..Default::default()
        }, |ui| {
            for (pane, pane_opened) in opened.iter_mut().enumerate() {
                let area = egui::Rect::from_min_size(egui::pos2(pane as f32 * 620.0, 0.0), Vec2::new(600.0, 600.0));
                ui.scope_builder(egui::UiBuilder::new().id_salt(pane).max_rect(area), |ui| {
                    let scope = format!("workspace_{pane}/tag_pane");
                    let key = "objects/characters/brute/brute.model";
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: "Variants",
                            selected_label: "0. entry",
                            selected_index: 0,
                            count: 1,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: &scope,
                            tag_key: key,
                            path_salt: "variants",
                            depth: 0,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: None,
                        }, |_| "0. entry".to_owned(), |_| {
                            *pane_opened = true;
                        });
                    // The child is drawn independently so opening the target
                    // parent exposes which pane consumed the actual click.
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: &format!("Child {pane}"),
                            selected_label: "0. entry",
                            selected_index: 0,
                            count: 1,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: &scope,
                            tag_key: key,
                            path_salt: "variants[0]/regions",
                            depth: 1,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: None,
                        }, |_| "0. entry".to_owned(), |_| {});
                });
            }
        });
        (opened, output)
    };
    frame(vec![]);
    let (_, output) = frame(vec![]);
    let title = output.shapes.iter().find_map(|paint| match &paint.shape {
        egui::Shape::Text(text) if text.galley.text() == "Child 1" =>
            Some(egui::Rect::from_min_size(text.pos, text.galley.size())),
        _ => None,
    }).expect("the second workspace's child block is visible");
    let pos = egui::pos2(1220.0 - 20.0, title.center().y);
    frame(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton { pos, pressed,
            button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
    }
    let (opened, _) = frame(vec![]);
    assert_eq!(opened, [false, true], "only the workspace whose Jump to parent button was clicked may react");
}

#[test]
fn parent_jump_stays_at_the_top_right_in_both_header_layouts() {
    for width in [280.0, 600.0, 1200.0] {
        for depth in [1, 3] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0))),
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: "Nested test",
                            selected_label: "0. selected",
                            selected_index: 0,
                            count: 4,
                            max_count: None,
                            editable: true,
                            allow_structural: true,
                            view_scope: "jump",
                            tag_key: "test",
                            path_salt: "regions[0]/permutations",
                            depth,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: Some("160 bytes"),
                        }, |index| format!("{index}. selected"), |_| {});
                });
            });
            let output = frame(Vec::new());
            let jump = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.width() - ICON_BUTTON_SIZE.x).abs() < 0.1
                    && (rect.rect.height() - ICON_BUTTON_SIZE.y).abs() < 0.1
                    && (rect.rect.right() - (width - 16.0)).abs() < 1.0 => Some(rect.rect),
                _ => None,
            }).min_by(|a, b| a.top().total_cmp(&b.top())).expect("a right-aligned parent jump button");
            let title = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("Nested") =>
                    Some(text.galley.rect.translate(text.pos.to_vec2())),
                _ => None,
            }).unwrap();
            assert!((jump.center().y - title.center().y).abs() < 1.0, "the parent jump stays on the title row at {width}px");
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(jump.center()), egui::Event::PointerButton {
                    pos: jump.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(ctx.data(|data| data.get_temp::<String>(parent_block_jump_id("jump", "test"))).as_deref(), Some("regions"));
        }
    }
}

#[test]
fn block_paste_actions_respect_schema_capacity() {
    for (label, max_count, count, copied_count, whole_block, expected) in [
        ("Paste", Some(1), 0, 1, false, "none"),
        ("Paste", Some(1), 1, 1, false, "none"),
        ("Paste to Replace Entry", Some(1), 0, 1, false, "paste"),
        ("Paste to Replace Entry", Some(1), 1, 1, false, "entry"),
        ("Paste to Replace Entry", Some(1), 3, 1, false, "entry"),
        ("Paste to Replace Block", Some(1), 3, 2, true, "block"),
        ("Paste to Replace Block", Some(1), 1, 1, true, "block"),
        ("Paste to Replace Block", Some(1), 1, 2, true, "none"),
        ("Paste to Replace Entry", Some(1), 1, 2, false, "none"),
        ("Paste", Some(4), 3, 2, true, "none"),
        ("Paste", Some(4), 3, 1, false, "paste"),
        ("Paste to Replace Block", Some(4), 4, 4, true, "block"),
        ("Paste to Replace Block", Some(4), 4, 5, true, "none"),
        ("Paste", Some(0), 10, 2, true, "paste"),
        ("Paste", None, 10, 2, true, "paste"),
    ] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut actions = BlockHeaderActions::default();
        let mut frame = |events| crate::app::run_ui_test(&ctx,
            egui::RawInput { events, ..Default::default() }, |ui| {
                ui.vertical(|ui| draw_block_header_menu(ui, count, max_count, true, true,
                    PasteGate::Ready { count: copied_count, whole_block }, &mut actions));
            });
        let output = frame(vec![]);
        let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label =>
                Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).expect(label);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }]);
        }
        assert_eq!(actions.paste, expected == "paste", "{label}, cap={max_count:?}, count={count}, copied={copied_count}");
        assert_eq!(actions.replace_element, expected == "entry");
        assert_eq!(actions.replace_block, expected == "block");
    }
}

#[test]
fn single_entry_block_options_disable_insertion_paste() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut last_actions = BlockHeaderActions::default();
    let mut frame = |events| {
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 600.0))),
            events, ..Default::default()
        }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                last_actions = draw_foundation_block_control(
                    ui,
                    BlockControl {
                        name: "Limited",
                        selected_label: "0. entry",
                        selected_index: 0,
                        count: 1,
                        max_count: Some(1),
                        editable: true,
                        allow_structural: true,
                        view_scope: "paste_limit",
                        tag_key: "test",
                        path_salt: "effect",
                        depth: 0,
                        default_open: true,
                        open_override: None,
                        show_search_jump: false,
                        paste_gate: PasteGate::Ready { count: 1, whole_block: false },
                        block_size_label: None,
                    },
                    |_| "0. entry".to_owned(), |_| {});
            });
        });
        (output, last_actions.paste)
    };
    frame(vec![]);
    let (output, _) = frame(vec![]);
    let title = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "Limited" => Some(text.pos + text.galley.rect.center().to_vec2()),
        _ => None,
    }).unwrap();
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerMoved(title), egui::Event::PointerButton {
            pos: title, pressed, button: egui::PointerButton::Secondary, modifiers: Default::default(),
        }]);
    }
    let (output, _) = frame(vec![]);
    let paste = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "Paste" => Some(text.pos + text.galley.rect.center().to_vec2()),
        _ => None,
    }).expect("block context menu has Paste");
    let mut inserted = false;
    for pressed in [true, false] {
        inserted |= frame(vec![egui::Event::PointerMoved(paste), egui::Event::PointerButton {
            pos: paste, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
        }]).1;
    }
    assert!(!inserted, "Paste must not insert a second entry into a single-entry block");
}

#[test]
fn paste_to_replace_uses_copy_mode_including_single_entry_blocks() {
    for (whole_block, copied_count, structural, editable, target_count, expected) in [
        (false, 1, true, true, 3, Some(false)),
        (true, 1, true, true, 3, Some(true)),
        (true, 4, true, true, 3, Some(true)),
        (true, 1, true, true, 0, Some(true)),
        (false, 1, true, true, 0, None),
        (true, 1, true, false, 3, None),
        (false, 1, false, true, 3, Some(false)),
        (true, 1, false, true, 3, None),
    ] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut actions = BlockHeaderActions::default();
        let mut frame = |events| crate::app::run_ui_test(&ctx,
            egui::RawInput { events, ..Default::default() }, |ui| {
                ui.vertical(|ui| draw_block_header_menu(ui, target_count, None, structural, editable,
                    PasteGate::Ready { count: copied_count, whole_block }, &mut actions));
            });
        let output = frame(vec![]);
        let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == if whole_block { "Paste to Replace Block" } else { "Paste to Replace Entry" } =>
                Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).expect("replacement is visible for a compatible clipboard");
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }]);
        }
        assert_eq!(actions.replace_block, expected == Some(true));
        assert_eq!(actions.replace_element, expected == Some(false));
        assert!(!actions.paste, "replacement must not insert entries");
    }
}

#[test]
fn block_options_preserve_copy_and_mutation_gates() {
    for (label, structural, editable, count, paste_gate, expected) in [
        ("Delete All", true, true, 3, PasteGate::Empty, true),
        ("Delete All", true, false, 3, PasteGate::Empty, false),
        ("Delete All", true, true, 0, PasteGate::Empty, false),
        ("Copy Entry", false, false, 3, PasteGate::Empty, true),
        ("Copy Entire Block", true, false, 3, PasteGate::Empty, true),
        ("Copy Entry", true, true, 0, PasteGate::Empty, false),
        ("Paste", true, true, 0, PasteGate::Ready { count: 1, whole_block: false }, true),
        ("Paste", true, false, 3, PasteGate::Ready { count: 1, whole_block: false }, false),
        ("Paste", true, true, 3, PasteGate::VersionMismatch, false),
        ("Paste", true, true, 3, PasteGate::Empty, false),
        ("Paste to Replace Entry", false, true, 3, PasteGate::Ready { count: 1, whole_block: false }, true),
        ("Paste to Replace Entry", false, false, 3, PasteGate::Ready { count: 1, whole_block: false }, false),
        // A fixed-size array shows a whole-block paste, disabled.
        ("Paste to Replace Block", false, true, 3, PasteGate::Ready { count: 3, whole_block: true }, false),
        ("Update Entries from TSV…", true, false, 3, PasteGate::Empty, false),
    ] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut actions = BlockHeaderActions::default();
        let mut frame = |events| crate::app::run_ui_test(&ctx,
            egui::RawInput { events, ..Default::default() }, |ui| {
                ui.vertical(|ui| draw_block_header_menu(ui, count, None, structural, editable, paste_gate, &mut actions));
            });
        let output = frame(vec![]);
        let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).expect(label);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }]);
        }
        let activated = actions.delete_all || actions.copy || actions.copy_block
            || actions.paste || actions.replace_element || actions.replace_block || actions.paste_tsv;
        assert_eq!(activated, expected, "{label}: structural={structural}, editable={editable}, count={count}");
    }
    // Fixed-size arrays must never expose collection-size mutations.
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
        draw_block_header_menu(ui, 3, None, false, true, PasteGate::Ready { count: 1, whole_block: false }, &mut BlockHeaderActions::default());
    });
    for shape in output.shapes {
        if let egui::Shape::Text(text) = shape.shape {
            assert!(!matches!(text.galley.text(), "Delete All" | "Paste"));
        }
    }
}

#[test]
fn compact_block_actions_preserve_editing_and_capacity_gates() {
    for (label, editable, selected, capped, expected) in [
        ("Add Entry", true, false, false, true),
        ("Add Entry", true, false, true, false),
        ("Add Entry", false, true, false, false),
        ("Duplicate Entry", true, false, false, false),
        ("Duplicate Entry", true, true, false, true),
        ("Delete Entry", true, true, true, true),
    ] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut actions = BlockHeaderActions::default();
        let mut frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.vertical(|ui| draw_block_compact_actions(ui, editable, selected, capped, None, &mut actions));
            });
        });
        let output = frame(Vec::new());
        let target = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).unwrap();
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerMoved(target), egui::Event::PointerButton {
                pos: target, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert_eq!(actions.add || actions.duplicate || actions.delete, expected, "{label}, editable={editable}, selected={selected}, capped={capped}");
    }
}

#[test]
fn stacked_block_toolbar_fills_its_row_without_wrapping() {
    for depth in [0, 1, 3] {
    for width in [280.0, 480.0, 720.0, 860.0] {
        for structural in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_fonts(foundation_fonts());
            let mut expected_right = 0.0;
            let mut top = 0.0;
            let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 400.0))),
                ..Default::default()
            }, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    top = ui.cursor().top();
                    expected_right = ui.max_rect().right() - 8.0;
                    draw_foundation_block_control(
                        ui,
                        BlockControl {
                            name: "Toolbar test",
                            selected_label: "0. selected",
                            selected_index: 0,
                            count: 4,
                            max_count: None,
                            editable: true,
                            allow_structural: structural,
                            view_scope: "toolbar",
                            tag_key: "test",
                            path_salt: "block",
                            depth,
                            default_open: false,
                            open_override: None,
                            show_search_jump: false,
                            paste_gate: PasteGate::Empty,
                            block_size_label: Some("160 bytes"),
                        }, |index| format!("{index}. selected"), |_| {});
                });
            });
            let buttons = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.height() - BUTTON_HEIGHT).abs() < 0.1
                    && rect.rect.width() >= ICON_BUTTON_SIZE.x && rect.rect.center().y > top + 35.0 => Some(rect.rect),
                _ => None,
            }).collect::<Vec<_>>();
            let selector = buttons.iter().max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
            let title_left = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.height() - BUTTON_HEIGHT).abs() < 0.1
                    && (rect.rect.width() - ICON_BUTTON_SIZE.x).abs() < 0.1
                    && rect.rect.center().y < top + 35.0 => Some(rect.rect.left()),
                _ => None,
            }).fold(f32::INFINITY, f32::min);
            let toolbar_left = buttons.iter().map(|rect| rect.left()).fold(f32::INFINITY, f32::min);
            assert!((title_left - toolbar_left).abs() < 1.0,
                "title and toolbar buttons align at nesting depth {depth}");
            assert!(buttons.iter().all(|rect| (rect.center().y - selector.center().y).abs() < 1.0),
                "the selector and all visible buttons share one row at {width}px");
            let right = buttons.iter().map(|rect| rect.right()).fold(f32::NEG_INFINITY, f32::max);
            assert!((right - expected_right).abs() < 1.0, "the toolbar fills its row at {width}px");
            assert!(selector.width() > (width - 300.0).max(80.0), "the selector uses the remaining width at {width}px");
        }
    }
    }
}

/// Block headers and block-index dropdowns show the game's own editor
/// label (blam-tags `element_label`) with Baboon's `N. ` prefix, not
/// Baboon's content guess. The prefix isn't doubled on the editor's own
/// `"N. <struct>"` fallback, and a Halo 2 entry is found because the
/// labeller passes the tag's group.
#[test]
fn block_labels_come_from_the_games_editor() {
    let defs = crate::core::bundled::locate_definitions_root();
    let names = TagNameIndex::default();
    let h3 = crate::core::test_kits::h3ek_tags();
    let chud = h3.join("ui/chud/globals.chud_globals_definition");
    if chud.exists() {
        let game = GameId::from_id("halo3_mcc");
        let tag = crate::core::source::read_tag_at_path(&chud, game, Some(&defs), u32::from_be_bytes(*b"chgd")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
        let skins = tag.root().field_path("skins").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("skins", skins, 1), "1. dervish");
        let jungle = crate::core::source::read_tag_at_path(
            &h3.join("levels/solo/010_jungle/010_jungle.scenario"), game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, jungle.group().tag, Some(jungle.root()), &names);
        let pvs = jungle.root().field_path("zone set pvs").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("zone set pvs", pvs, 0), "0. scenario_zone_set_pvs_block");
    } else {
        eprintln!("skipped the H3 half: set BLAM_TEST_H3EK");
    }
    let h2 = crate::core::test_kits::h2ek_tags();
    let delta = h2.join("scenarios/solo/08b_deltacontrol/08b_deltacontrol.scenario");
    if delta.exists() {
        let game = GameId::from_id("halo2_mcc");
        let tag = crate::core::source::read_tag_at_path(&delta, game, Some(&defs), u32::from_be_bytes(*b"scnr")).unwrap();
        let labeler = BlockLabeler::for_tag(Some(&defs), game, tag.group().tag, Some(tag.root()), &names);
        let controls = tag.root().field_path("controls").unwrap().as_block().unwrap();
        assert_eq!(labeler.label("controls", controls, 0), "0. s8_hunter_door_switch dcr_holo_switch");
    } else {
        eprintln!("skipped the H2 half: set BLAM_TEST_H2EK");
    }
}
use crate::core::source::{load_iostore_container_set, read_entry};
use std::path::{Path, PathBuf};

#[test]
fn picker_popup_matches_button_width_with_long_entries_and_reference_none() {
    for width in [150.0, 300.0, 700.0] {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let popup_id = egui::Id::unique("reference_picker_width");
        let mut button_rect = egui::Rect::NOTHING;
        egui::Popup::open_id(&ctx, popup_id);
        for query in ["", "missing", ""] {
            ctx.data_mut(|data| {
                data.insert_temp(popup_id.with("entry_search"), query.to_owned())
            });
            for _ in 0..5 {
                let _ = crate::app::run_ui_test(&ctx, 
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(1000.0, 800.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            button_rect = searchable_block_selector_with_none(
                                ui,
                                popup_id,
                                "<none>",
                                usize::MAX,
                                2,
                                width,
                                &|index| {
                                    format!(
                                        "{index}. {}",
                                        "very long block entry name ".repeat(8)
                                    )
                                },
                                Some("<none>"),
                            )
                            .0
                            .rect;
                        });
                    },
                );
            }
            let popup_rect = ctx.memory(|memory| memory.area_rect(popup_id).unwrap());
            assert!(
                (popup_rect.width() - button_rect.width()).abs() < 1.0,
                "button {button_rect:?}, popup {popup_rect:?}, query {query}"
            );
        }
        // Unassigning remains available even when the referenced block is empty.
        let mut choice = None;
        let frame = |events, choice: &mut Option<usize>| {
            crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        *choice = searchable_block_selector_with_none(
                            ui,
                            popup_id,
                            "<none>",
                            usize::MAX,
                            0,
                            width,
                            &|_| unreachable!("empty blocks have no entry labels"),
                            Some("<none>"),
                        )
                        .1;
                    });
                },
            )
        };
        let output = frame(Vec::new(), &mut choice);
        let pos = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape)
                    if shape.galley.text() == "<none>"
                        && shape.pos.y > button_rect.bottom() =>
                {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("unassigned row");
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            vec![egui::Event::PointerMoved(pos), pointer(true)],
            &mut choice,
        );
        frame(vec![pointer(false)], &mut choice);
        assert_eq!(choice, Some(usize::MAX));
    }
}

#[test]
fn clearing_search_restores_the_full_popup_height() {
    let ctx = egui::Context::default();
    ctx.set_fonts(foundation_fonts());
    ctx.set_global_style(foundation_style());
    install_focus_outlines(&ctx);
    let popup_id = egui::Id::unique("test_block_search_resize");
    let frame = |events| {
        let mut response = None;
        let _ = crate::app::run_ui_test(&ctx, 
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    response = Some(searchable_block_selector(
                        ui,
                        popup_id,
                        "0. entry 0",
                        0,
                        40,
                        240.0,
                        &|index| format!("{index}. entry {index}"),
                    ));
                });
            },
        );
        response.unwrap().0
    };
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let pos = frame(Vec::new()).rect.center();
    frame(vec![egui::Event::PointerMoved(pos), pointer(pos, true)]);
    frame(vec![pointer(pos, false)]);
    for _ in 0..5 {
        frame(Vec::new());
    }
    let height = || ctx.memory(|memory| memory.area_rect(popup_id).unwrap().height());
    let full_height = height();
    let focused_search = ctx.memory(|memory| memory.focused()).expect("opening the dropdown focuses search");
    assert_eq!(ctx.read_response(focused_search).unwrap().rect.height(), BUTTON_HEIGHT,
        "the entry search uses the standard input height");
    frame(vec![egui::Event::Text("entry 39".to_owned())]);
    for _ in 0..5 {
        frame(Vec::new());
    }
    let filtered_height = height();
    assert!(
        full_height - filtered_height > 200.0,
        "filtering should hug its single result"
    );
    let search_id = ctx
        .memory(|memory| memory.focused())
        .expect("search has focus");
    let search = ctx.read_response(search_id).unwrap();
    let clear_response = ctx
        .read_response(search_id.with("clear_search"))
        .expect("clear control exists");
    assert!(
        (clear_response.rect.right() - search.rect.right()).abs() < 0.1,
        "clear control must reach the search field's outer right edge"
    );
    let clear_pos = clear_response.rect.center();
    frame(vec![
        egui::Event::PointerMoved(clear_pos),
        pointer(clear_pos, true),
    ]);
    frame(vec![pointer(clear_pos, false)]);
    for _ in 0..5 {
        frame(Vec::new());
    }
    assert_eq!(
        ctx.data(|data| data.get_temp::<String>(popup_id.with("entry_search")))
            .as_deref(),
        Some(""),
        "search {:?}; clear {:?}",
        search.rect,
        ctx.read_response(search_id.with("clear_search"))
    );
    assert!(
        egui::Popup::is_id_open(&ctx, popup_id),
        "clearing keeps the picker open"
    );
    assert!(
        (height() - full_height).abs() < 1.0,
        "the cleared popup must recover its original height"
    );
}

#[test]
fn typing_filters_without_closing_and_selects_the_original_entry_index() {
    let ctx = egui::Context::default();
    ctx.set_fonts(foundation_fonts());
    ctx.set_global_style(foundation_style());
    let popup_id = egui::Id::unique("test_block_search");
    let labels_built = std::cell::Cell::new(0);
    let labels = ["0. minor", "1. major", "2. minor veteran"];
    let frame = |events| {
        let mut result = None;
        let output = crate::app::run_ui_test(&ctx, 
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1000.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    result = Some(searchable_block_selector(
                        ui,
                        popup_id,
                        labels[0],
                        0,
                        labels.len(),
                        240.0,
                        &|index| {
                            labels_built.set(labels_built.get() + 1);
                            labels[index].to_owned()
                        },
                    ));
                });
            },
        );
        (result.unwrap(), output)
    };
    let ((response, _, _), _) = frame(Vec::new());
    assert_eq!(
        labels_built.get(),
        0,
        "closed pickers must build no list labels"
    );
    let button_pos = response.rect.center();
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(vec![
        egui::Event::PointerMoved(button_pos),
        pointer(button_pos, true),
    ]);
    frame(vec![pointer(button_pos, false)]);
    frame(Vec::new());
    let ((_, _, open), output) = frame(vec![egui::Event::Text("VETERAN".to_owned())]);
    assert!(open, "typing must keep the popup open");
    assert_eq!(
        ctx.data(|data| data.get_temp::<String>(popup_id.with("entry_search")))
            .as_deref(),
        Some("VETERAN")
    );
    let text_rect = |text: &str| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(egui::Rect::from_min_size(shape.pos, shape.galley.size()))
                }
                _ => None,
            })
    };
    assert!(
        text_rect(labels[1]).is_none(),
        "nonmatching entries must be hidden"
    );
    assert!(
        text_rect("(3)").is_some(),
        "the count is the block total, not the number of matches"
    );
    let row_pos = text_rect(labels[2])
        .expect("case-insensitive search match")
        .center();
    frame(vec![
        egui::Event::PointerMoved(row_pos),
        pointer(row_pos, true),
    ]);
    let ((_, selection, _), _) = frame(vec![pointer(row_pos, false)]);
    assert_eq!(
        selection,
        Some(2),
        "filtered results must preserve the source index"
    );
    assert!(!egui::Popup::is_id_open(&ctx, popup_id));
    ctx.data_mut(|data| {
        data.insert_temp(popup_id.with("entry_search"), "no such entry".to_owned())
    });
    egui::Popup::open_id(&ctx, popup_id);
    let (_, output) = frame(Vec::new());
    assert!(output.shapes.iter().any(|clipped| matches!(&clipped.shape,
        egui::Shape::Text(shape) if shape.galley.text() == "No entries match.")));
}

#[test]
fn block_jump_matches_exact_paths_and_opens_ancestors() {
    let target = "regions#4[2]/permutations#7";
    assert!(block_paths_match(target, "regions[2]/permutations"));
    assert!(!block_paths_match(target, "regions[1]/permutations"));
    assert!(block_jump_opens_path(target, "regions#4"));
    assert!(block_jump_opens_path(target, target));
    assert!(!block_jump_opens_path(target, "materials#5"));
}

#[test]
fn block_jump_scroll_keeps_two_rows_of_leading_context() {
    let header = egui::Rect::from_min_size(
        egui::pos2(12.0, 240.0),
        egui::vec2(600.0, 40.0),
    );
    let target = block_jump_scroll_rect(header);

    assert_eq!(target.top(), 160.0);
    assert_eq!(target.bottom(), header.bottom());
    assert_eq!(target.left(), header.left());
    assert_eq!(target.right(), header.right());
}

#[test]
fn material_damage_section_uses_named_sections_and_tracks_block_edits() {
    assert_model_damage_section_references(false);
}

#[test]
fn target_damage_section_uses_named_sections_and_tracks_block_edits() {
    assert_model_damage_section_references(true);
}

fn assert_model_damage_section_references(is_target: bool) {
    use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
    use crate::core::document::ops::{BlockOp, BlockOpKind};
    for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc", "haloreach_mcc", "halo4_mcc", "halo2amp_mcc", "haloce_evolved"] {
        let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
        let modern = tag.root().field_path("model materials").is_some();
        let references = match (is_target, modern) {
            (true, true) => "model targets",
            (true, false) => "targets",
            (false, true) => "model materials",
            (false, false) => "materials",
        };
        let sections = if modern { "damage info/damage sections" } else { "new damage info[0]/damage sections" };
        let op = |tag: &mut TagFile, path: &str, kind| {
            apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
        };
        if !modern { op(&mut tag, "new damage info", BlockOpKind::Add); }
        op(&mut tag, references, BlockOpKind::Add);
        for (index, name) in ["body", "shield"].iter().enumerate() {
            op(&mut tag, sections, BlockOpKind::Add);
            apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
        }
        let holder_path = format!("{references}[0]");
        let field_path = format!("{holder_path}/damage section");
        apply_field_edit(&mut tag, &field_path, "1").unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
            let root = tag.root();
            let holder = root.descend(&holder_path).unwrap();
            let field = holder.field_path("damage section").unwrap();
            let target = block_index_target_options(&holder, &field, Some(root), &holder_path, &targets)
                .unwrap_or_else(|| panic!("{game}: {references} damage section needs a named picker"));
            assert_eq!(target.len, 2, "{game}");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
            let value = |tag: &TagFile| match tag.root().field_path(&field_path).unwrap().value().unwrap() {
                TagFieldData::CustomShortBlockIndex(v) | TagFieldData::ShortBlockIndex(v) => v,
                other => panic!("unexpected index: {other:?}"),
            };
            op(&mut tag, sections, BlockOpKind::Insert(0));
            assert_eq!(value(&tag), 2, "{game}");
            op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
            assert_eq!(value(&tag), 0, "{game}");
            op(&mut tag, sections, BlockOpKind::Delete(0));
            assert_eq!(value(&tag), -1, "{game}");
        }
    }
}

#[test]
fn installed_models_resolve_material_and_target_damage_section_pickers() {
    let definitions = crate::core::bundled::locate_definitions_root();
    for (game, rel) in [
        ("halo2_mcc", "objects/characters/brute/brute.model"),
        ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
        ("halo3odst_mcc", "objects/characters/brute/brute.model"),
        ("haloreach_mcc", "objects/characters/spartan_jorge/spartan_jorge.model"),
        ("halo2amp_mcc", "objects/characters/storm_masterchief/storm_masterchief.model"),
    ] {
        let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
        let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
        if !path.exists() { eprintln!("skip {game}: installed model not available"); continue; }
        let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
        let root = tag.root();
        let modern = root.field_path("model materials").is_some();
        for holder_path in if modern {
            ["model materials[0]", "model targets[0]"]
        } else {
            ["materials[0]", "targets[0]"]
        } {
            let holder = root.descend(holder_path).expect("model has materials and targets");
            let field = holder.field_path("damage section").unwrap();
            let target = block_index_target_options(&holder, &field, Some(root), holder_path, &targets)
                .unwrap_or_else(|| panic!("{game}: {holder_path} must resolve damage sections"));
            let sections = root.field_path(&target.path).unwrap().as_block().unwrap();
            assert!(target.len > 0, "{game}");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            eprintln!("{game}: {} -> {labels:?}", target.path);
            for (index, label) in labels.iter().enumerate() {
                let name = sections.element(index).unwrap().read_string_id("name").unwrap();
                assert!(!name.is_empty());
                assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
            }
        }
    }
}

#[test]
fn indirect_damage_section_uses_named_sections_and_tracks_block_edits() {
    use crate::core::document::apply::{apply_field_edit, apply_one_block_op_with_targets};
    use crate::core::document::ops::{BlockOp, BlockOpKind};
    for game in ["halo2_mcc", "halo3_mcc", "halo3odst_mcc"] {
        let targets = blam_tags::index_targets::IndexTargets::load(crate::core::bundled::locate_definitions_root().join(game)).unwrap();
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("{game}/model.json"))).unwrap();
        let op = |tag: &mut TagFile, path: &str, kind| {
            apply_one_block_op_with_targets(tag, &BlockOp { path: path.into(), kind }, &targets).unwrap();
        };
        op(&mut tag, "new damage info", BlockOpKind::Add);
        let sections = "new damage info[0]/damage sections";
        for name in ["body", "shield"] {
            op(&mut tag, sections, BlockOpKind::Add);
            let index = tag.root().field_path(sections).unwrap().as_block().unwrap().len() - 1;
            apply_field_edit(&mut tag, &format!("{sections}[{index}]/name"), name).unwrap();
        }
        let field_path = "new damage info[0]/indirect damage section";
        apply_field_edit(&mut tag, field_path, "1").unwrap();
        // Embedded layouts retain custom index types, too. The picker
        // must work without changing those types or serializing metadata.
        let bytes = tag.write_to_bytes().unwrap();
        for mut tag in [tag, TagFile::read_from_bytes(&bytes).unwrap()] {
            let root = tag.root();
            let holder = root.descend("new damage info[0]").unwrap();
            let field = holder.field_path("indirect damage section").unwrap();
            assert_eq!(field.field_type(), blam_tags::TagFieldType::CustomShortBlockIndex);
            let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
                .unwrap_or_else(|| panic!("{game}: indirect damage section needs a named picker"));
            assert_eq!(target.len, 2);
            assert_eq!(root.field_path(&target.path).unwrap().as_block().unwrap().definition().name(), "global_damage_section_block");
            let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
            assert!(labels[0].contains("body") && labels[1].contains("shield"), "{game}: {labels:?}");
            op(&mut tag, sections, BlockOpKind::Insert(0));
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(2))));
            op(&mut tag, sections, BlockOpKind::Reorder { order: vec![2, 0, 1] });
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(0))));
            op(&mut tag, sections, BlockOpKind::Delete(0));
            assert!(matches!(tag.root().field_path(field_path).unwrap().value(), Some(TagFieldData::CustomShortBlockIndex(-1))));
        }
    }
}

#[test]
fn installed_models_resolve_their_indirect_damage_section_picker() {
    let definitions = crate::core::bundled::locate_definitions_root();
    for (game, rel) in [
        ("halo2_mcc", "objects/characters/brute/brute.model"),
        ("halo3_mcc", "objects/characters/masterchief/masterchief.model"),
        ("halo3odst_mcc", "objects/characters/brute/brute.model"),
    ] {
        let targets = blam_tags::index_targets::IndexTargets::load(definitions.join(game)).unwrap();
        let path = std::path::PathBuf::from(crate::core::test_kits::tag_path(game, rel));
        if !path.exists() { eprintln!("skip {game}: installed model not available"); continue; }
        let tag = crate::core::source::read_tag_at_path(&path, GameId::from_id(game), Some(&definitions), u32::from_be_bytes(*b"hlmt")).unwrap();
        let root = tag.root();
        let holder = root.descend("new damage info[0]").unwrap();
        let field = holder.field_path("indirect damage section").unwrap();
        eprintln!("{game}: {} / {}", holder.name(), field.name());
        let target = block_index_target_options(&holder, &field, Some(root), "new damage info[0]", &targets)
            .unwrap_or_else(|| panic!("{game}: saved model must resolve damage sections"));
        let sections = holder.field_path("damage sections").unwrap().as_block().unwrap();
        assert_eq!(target.len, sections.len());
        assert!(target.len > 0);
        let labels = block_index_target_labels(Some(root), &target, &TagNameIndex::default());
        eprintln!("{game}: {labels:?}");
        for (index, label) in labels.iter().enumerate() {
            let name = sections.element(index).unwrap().read_string_id("name").unwrap();
            assert!(!name.is_empty());
            assert!(label.contains(&name), "{game}: {label:?} should identify {name:?}");
        }
    }
}

#[test]
fn block_index_target_uses_the_renderers_exact_widget_path() {
    let tag = TagFile::new(crate::app::test_definition_path(
        "haloreach_mcc/test_tag.json",
    ))
    .unwrap();
    let root = tag.root();
    let index = root
        .fields_all()
        .find(|field| field.name() == "short block index")
        .unwrap();
    let target = block_index_target_options(&root, &index, Some(root), "", &Default::default())
        .unwrap()
        .path;

    assert!(target.contains('#'), "target should carry an exact ordinal");
    assert!(
        root.field_path(&target).is_some(),
        "target path should resolve exactly"
    );
}

/// Reproduction probe for "a tag added to the scenario vehicle palette does
/// not appear in the vehicles block's dropdown until save + reopen".
/// Runs the same add-then-set-reference flow on every editing kit present.
#[test]
fn palette_addition_reaches_the_block_index_dropdown() {
    let cases = [
        ("halo3_mcc", "levels/multi/riverworld/riverworld.scenario"),
        ("haloreach_mcc", "levels/multi/35_island/35_island.scenario"),
        (
            "halo2_mcc",
            "scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario",
        ),
        ("haloce_mcc", "levels/d40/d40.scenario"),
    ];
    let defs = std::path::Path::new("definitions");
    let names = crate::core::format::TagNameIndex::default();
    let group = u32::from_be_bytes(*b"scnr");
    let mut failures = Vec::new();

    for (game, rel) in cases {
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
        if !tag_path.exists() {
            eprintln!("skip {game}: {} missing", tag_path.display());
            continue;
        }
        let Ok(mut tag) =
            crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
        else {
            eprintln!("skip {game}: could not read scenario");
            continue;
        };
        // The rules the app resolves with, not an empty table that
        // leaves every annotated field to its declared fallback.
        let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();

        // The dropdown a `vehicles` element's block-index field would show.
        let options = |tag: &blam_tags::TagFile| -> Option<Vec<String>> {
            let root = tag.root();
            for field in root.fields_all() {
                if let Some(block) = field.as_block()
                    && field.name() == "vehicles"
                    && let Some(element) = block.element(0)
                {
                    for sub in element.fields_all() {
                        if sub.definition().block_index_target().is_some()
                            && let Some(target) = block_index_target_options(
                                &element,
                                &sub,
                                Some(root),
                                "vehicles[0]", &targets)
                            && target.path.contains("palette")
                        {
                            return Some(block_index_target_labels(
                                Some(root),
                                &target,
                                &names,
                            ));
                        }
                    }
                }
            }
            None
        };
        let palette_len = |tag: &blam_tags::TagFile| -> Option<usize> {
            tag.root().fields_all().find_map(|field| {
                (field.name() == "vehicle palette")
                    .then(|| field.as_block().map(|block| block.len()))
                    .flatten()
            })
        };

        let Some(before) = options(&tag) else {
            eprintln!("skip {game}: no vehicles block-index field resolved");
            continue;
        };
        let before_len = palette_len(&tag).unwrap_or(0);
        let mut dirty = Dirty::default();
        let status = crate::core::document::apply::apply_block_ops(
            &mut tag,
            vec![BlockOp {
                path: "vehicle palette".to_owned(),
                kind: BlockOpKind::Add,
            }],
            &mut dirty,
        );
        let after_len = palette_len(&tag).unwrap_or(0);
        let after = options(&tag).unwrap_or_default();
        eprintln!(
            "{game}: palette {before_len} -> {after_len}, dropdown {} -> {} ({status:?})",
            before.len(),
            after.len()
        );
        if after_len != before_len + 1 {
            failures.push(format!("{game}: palette did not grow"));
            continue;
        }
        if after.len() != before.len() + 1 {
            failures.push(format!(
                "{game}: dropdown stayed at {} option(s) after the palette grew to {after_len}",
                after.len()
            ));
            continue;
        }
        // And the label follows the reference the user then sets.
        let edit = PendingFieldEdit {
            path: format!("vehicle palette[{before_len}]/name"),
            input: "objects/vehicles/warthog/warthog.vehicle".to_owned(),
        };
        let applied =
            crate::core::document::apply::apply_pending_edits(&mut tag, vec![edit], &mut dirty, GameId::from_id(game));
        let labelled = options(&tag).unwrap_or_default();
        let last = labelled.last().cloned().unwrap_or_default();
        eprintln!("{game}: new label {last:?} ({:?})", applied.status);
        if !last.contains("warthog") {
            failures.push(format!(
                "{game}: label did not pick up the reference: {last:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Every block-index field in a tag, at every depth, with the struct path
/// the app itself would render it under (`name#ordinal` segments) -- so the
/// ancestor walk in `block_index_target_options` is exercised through
/// `root.descend`, not just the root-level shortcut.
fn collect_block_index_fields(
    st: &blam_tags::TagStruct<'_>,
    path: &str,
    out: &mut Vec<String>,
    depth: usize,
) {
    if depth > 6 || out.len() > 400 {
        return;
    }
    for field in st.fields_all() {
        let field_path = crate::core::document::value::append_field_path_for(path, &field);
        if field.definition().block_index_target().is_some() {
            out.push(path.to_owned());
        }
        if let Some(block) = field.as_block()
            && !block.is_empty()
            && let Some(element) = block.element(0)
        {
            let element_path = format!("{field_path}[0]");
            collect_block_index_fields(&element, &element_path, out, depth + 1);
        }
    }
}

/// The general form of Crisp's report: for a block-index field anywhere in
/// a tag, adding an element to the block it targets must be offered by the
/// dropdown immediately, with no save and reopen.
#[test]
fn adding_to_a_targeted_block_reaches_its_dropdown_at_every_depth() {
    let defs = std::path::Path::new("definitions");
    let cases = [
        (
            "halo3_mcc",
            "levels/multi/riverworld/riverworld.scenario",
            *b"scnr",
        ),
        (
            "haloreach_mcc",
            "levels/multi/35_island/35_island.scenario",
            *b"scnr",
        ),
    ];
    let mut failures = Vec::new();
    let mut checked = 0usize;

    for (game, rel, group_bytes) in cases {
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
        if !tag_path.exists() {
            eprintln!("skip {game}: {} missing", tag_path.display());
            continue;
        }
        let group = u32::from_be_bytes(group_bytes);
        let Ok(tag) = crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
        else {
            eprintln!("skip {game}: unreadable");
            continue;
        };
        // The rules the app resolves with (see the palette test).
        let targets = blam_tags::index_targets::IndexTargets::load(defs.join(game)).unwrap();
        let mut struct_paths = Vec::new();
        collect_block_index_fields(&tag.root(), "", &mut struct_paths, 0);
        struct_paths.sort();
        struct_paths.dedup();
        eprintln!(
            "{game}: {} struct(s) holding block-index fields",
            struct_paths.len()
        );

        for struct_path in struct_paths.iter().take(40) {
            // Re-read per case: each one mutates the tag.
            let Ok(mut tag) =
                crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                continue;
            };
            let resolve = |tag: &blam_tags::TagFile| -> Option<(String, usize)> {
                let root = tag.root();
                let st = if struct_path.is_empty() {
                    root
                } else {
                    root.descend(struct_path)?
                };
                for field in st.fields_all() {
                    if field.definition().block_index_target().is_some()
                        && let Some(target) =
                            block_index_target_options(&st, &field, Some(root), struct_path, &targets)
                    {
                        return Some((target.path, target.len));
                    }
                }
                None
            };
            let Some((target, before)) = resolve(&tag) else {
                continue;
            };
            let mut dirty = Dirty::default();
            let status = crate::core::document::apply::apply_block_ops(
                &mut tag,
                vec![BlockOp {
                    path: target.clone(),
                    kind: BlockOpKind::Add,
                }],
                &mut dirty,
            );
            if status.as_deref().is_some_and(|s| s.contains("failed")) {
                eprintln!("  {struct_path:?} -> {target:?}: add failed: {status:?}");
                continue;
            }
            let after = resolve(&tag).map(|(_, n)| n).unwrap_or(0);
            checked += 1;
            if after != before + 1 {
                failures.push(format!(
                    "{game} {struct_path:?} -> target {target:?}: {before} option(s) before, \
                     {after} after adding an element (expected {})",
                    before + 1
                ));
            }
        }
    }
    eprintln!("checked {checked} block-index field(s)");
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Crisp's report, stated exactly: adding an element to a block must make
/// that block's own instance selector offer it, without a save and reopen.
/// The selector lists `0..block.len()`, so this checks the length the
/// renderer would read on the next frame.
#[test]
fn adding_an_element_grows_the_blocks_own_length() {
    let defs = std::path::Path::new("definitions");
    let cases = [
        (
            "halo3_mcc",
            "levels/multi/riverworld/riverworld.scenario",
            *b"scnr",
        ),
        (
            "haloreach_mcc",
            "levels/multi/35_island/35_island.scenario",
            *b"scnr",
        ),
        (
            "halo2_mcc",
            "scenarios/solo/05a_deltaapproach/05a_deltaapproach.scenario",
            *b"scnr",
        ),
        ("haloce_mcc", "levels/d40/d40.scenario", *b"scnr"),
    ];
    let mut failures = Vec::new();

    for (game, rel, group_bytes) in cases {
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(game, "")).join(rel);
        if !tag_path.exists() {
            eprintln!("skip {game}: missing");
            continue;
        }
        let group = u32::from_be_bytes(group_bytes);
        let Ok(tag) = crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
        else {
            eprintln!("skip {game}: unreadable");
            continue;
        };
        // Root-level blocks, split by whether they start empty: an
        // empty-on-disk block is the case that has bitten before.
        let mut blocks: Vec<(String, usize)> = Vec::new();
        for field in tag.root().fields_all() {
            if let Some(block) = field.as_block() {
                blocks.push((field.name().to_owned(), block.len()));
            }
        }
        let empty = blocks.iter().filter(|(_, n)| *n == 0).count();
        eprintln!("{game}: {} root block(s), {empty} empty", blocks.len());

        let mut checked = 0usize;
        let mut stale = 0usize;
        for (name, before) in blocks {
            let Ok(mut tag) =
                crate::core::source::read_tag_at_path(&tag_path, GameId::from_id(game), Some(defs), group)
            else {
                continue;
            };
            let mut dirty = Dirty::default();
            let status = crate::core::document::apply::apply_block_ops(
                &mut tag,
                vec![BlockOp {
                    path: name.clone(),
                    kind: BlockOpKind::Add,
                }],
                &mut dirty,
            );
            if status.as_deref().is_some_and(|s| s.contains("failed")) {
                continue;
            }
            let after = tag
                .root()
                .fields_all()
                .find_map(|field| {
                    (field.name() == name)
                        .then(|| field.as_block().map(|block| block.len()))
                        .flatten()
                })
                .unwrap_or(0);
            checked += 1;
            if after != before + 1 {
                stale += 1;
                failures.push(format!(
                    "{game} block {name:?}: len {before} -> {after} after adding an element \
                     (status {status:?})"
                ));
            }
        }
        eprintln!("{game}: checked {checked} block(s), {stale} stale");
    }
    assert!(
        failures.is_empty(),
        "{} failure(s):\n{failures:#?}",
        failures.len()
    );
}

// Foundation unit tests.

#[test]
fn parent_block_path_and_breadcrumb() {
    assert_eq!(parent_block_path("definitions/skeleton nodes"), None);
    assert_eq!(parent_block_path("regions[0]/definitions/skeleton nodes").as_deref(), Some("regions"));
    assert_eq!(
        parent_block_path("regions[0]/permutations").as_deref(),
        Some("regions")
    );
    assert_eq!(parent_block_path("a/b/c"), None);
    assert_eq!(parent_block_path("a/b[3]"), None);
    assert_eq!(parent_block_path("regions"), None);

    assert_eq!(
        breadcrumb_for_path("regions[0]/permutations"),
        "regions › permutations"
    );
    assert_eq!(breadcrumb_for_path("variants"), "variants");
}

/// A closed block-index dropdown builds the label it shows, not one per
/// element of its target block. Every block-index field on screen used to
/// build all of them every frame, so a frame's labels grew with the size
/// of every block an index pointed into.
#[test]
fn closed_block_index_dropdowns_do_not_label_every_target_element() {
    let mut tag = TagFile::new(crate::app::test_definition_path(
        "haloreach_mcc/test_tag.json",
    ))
    .unwrap();
    let target = {
        let root = tag.root();
        let index = root
            .fields_all()
            .find(|field| field.name() == "short block index")
            .unwrap();
        block_index_target_options(&root, &index, Some(root), "", &Default::default())
            .expect("the test tag's block index resolves")
            .path
    };
    let grow = |tag: &mut TagFile, by: usize| {
        for _ in 0..by {
            crate::core::document::apply::apply_block_ops(
                tag,
                vec![BlockOp {
                    path: target.clone(),
                    kind: BlockOpKind::Add,
                }],
                &mut Dirty::default(),
            );
        }
    };
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let definitions_root = crate::core::bundled::locate_definitions_root();
    let labels_for_one_frame = |tag: &TagFile| {
        DROPDOWN_LABELS_BUILT.with(|count| count.set(0));
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            // With the tag's root, as the app draws it: the block-index
            // row labels through the labeller only when it has one.
            let mut sinks = crate::app::editor::state::EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
            edit.root = Some(tag.root());
            edit.group_tag = tag.header.group_tag;
            edit.game = Some(GameId::HaloReach);
            edit.definitions_root = Some(definitions_root.as_path());
            edit.editable = true;
            egui::CentralPanel::default().show(ui, |ui| {
                draw_fields_with_docs(
                    ui,
                    &tag.root(),
                    FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: true, path_prefix: "" },
                    &mut edit,
                    None,
                );
            });
        });
        DROPDOWN_LABELS_BUILT.with(std::cell::Cell::get)
    };

    grow(&mut tag, 8);
    crate::core::document::apply::apply_field_edit(&mut tag, "short block index", "2").unwrap();
    let small = labels_for_one_frame(&tag);
    grow(&mut tag, 32);
    let large = labels_for_one_frame(&tag);

    assert!(small > 0, "the closed dropdown labels its own value, so the counter is live");
    assert_eq!(
        small, large,
        "a frame built {small} labels over 8 target elements and {large} over 40"
    );
}

/// What one frame of [`TextBoxRows`] showed.
struct TextBoxFrame {
    /// Texts in view, as `text@y`, sorted.
    shown: Vec<String>,
    /// How far the field list is scrolled.
    offset: f32,
    /// The text data field's box, and its resize grip.
    text_box: Option<egui::Rect>,
    grip: Option<egui::Rect>,
    /// Where the box's first line is painted.
    first_line: Option<f32>,
}

/// A tag of rows with a text data field `notes` holding `text` between
/// them, drawn in a scroll area as the tag pane draws them, step by step:
/// each step is the scroll offset to set (when it changes) and the events
/// of that frame.
struct TextBoxRows {
    root: std::path::PathBuf,
    tag: TagFile,
}

impl TextBoxRows {
    fn new(text: &str) -> Self {
        let root = crate::core::test_kits::unique_temp_path("data-rows");
        let game = root.join("haloreach_mcc");
        std::fs::create_dir_all(&game).unwrap();
        let mut fields: Vec<String> =
            (0..3).map(|n| format!(r#"{{"type":"long_integer","name":"before_{n}"}}"#)).collect();
        fields.push(r#"{"type":"data","name":"notes","definition":"notes_text"}"#.to_owned());
        fields.extend((0..40).map(|n| format!(r#"{{"type":"long_integer","name":"after_{n:02}"}}"#)));
        fields.push(r#"{"type":"terminator","name":null}"#.to_owned());
        std::fs::write(
            game.join("data_rows.json"),
            format!(
                r#"{{"name":"data_rows","tag":"drow","version":1,"flags":0,"block":"data_rows_block",
                        "blocks":{{"data_rows_block":{{"max_count":1,"struct":"data_rows_struct"}}}},
                        "structs":{{"data_rows_struct":{{"guid":"00112233445566778899aabbccddeeff","size":192,"fields":[{}]}}}},
                        "datas":{{"notes_text":{{"flags":2,"alignment_bits":0,"max_size":65536}}}}}}"#,
                fields.join(",")
            ),
        )
        .unwrap();
        let mut tag = TagFile::new(game.join("data_rows.json")).unwrap();
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        tag.root_mut().field_path_mut("notes").unwrap().set(TagFieldData::Data(bytes)).unwrap();
        Self { root, tag }
    }

    fn run(&self, culling: bool, steps: &[(f32, Vec<egui::Event>)]) -> Vec<TextBoxFrame> {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        // The edit context's lifetime is the helper's own; test code may leak.
        let heights: &'static mut RowHeights = Box::leak(Box::default());
        let root: &'static std::path::Path = Box::leak(self.root.clone().into_boxed_path());
        let mut frames = Vec::new();
        with_test_edit_context(|edit| {
            edit.definitions_root = Some(root);
            edit.game = Some(GameId::HaloReach);
            edit.group_tag = self.tag.group().tag;
            // Rows are keyed by positional field path: `notes` is field 3.
            let grip_id = edit
                .widget_id(("data_text", &format!("{}|notes#3", edit.tag_key)))
                .with("resize")
                .with("__resize_corner");
            edit.row_heights = Some(heights);
            for (index, (offset, events)) in steps.iter().enumerate() {
                edit.row_heights.as_deref_mut().unwrap().begin(
                    RowHeightsBasis { layout: (0, 0), width: 900.0, pixels_per_point: 1.0, expert_mode: false, filtering: false },
                    culling,
                );
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0))),
                    time: Some(index as f64 / 30.0),
                    events: events.clone(),
                    ..Default::default()
                };
                let (mut shown_offset, mut grip) = (0.0, None);
                let output = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        // As the tag pane's: full width, so its floating scroll
                        // bar runs down the right edge.
                        let mut area = crate::app::ScrollArea::vertical().auto_shrink([false, false]);
                        // Set only when a step moves it, as a user's scroll does.
                        if index == 0 || steps[index - 1].0 != *offset {
                            area = area.vertical_scroll_offset(*offset);
                        }
                        shown_offset = area
                            .show(ui, |ui| {
                                draw_fields_with_docs(ui, &self.tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                            })
                            .state
                            .clamped_offset()
                            .y;
                        // Read in the pass: egui forgets widgets once it ends.
                        grip = ui.ctx().read_response(grip_id).map(|response| response.rect);
                    });
                });
                let texts = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if clipped.clip_rect.contains(text.pos) => Some((text.galley.text().to_owned(), text.pos.y)),
                    _ => None,
                });
                // Every input shares this fill. The multiline box is
                // taller than this fixture's single-line fields.
                let box_fill = foundation_input();
                fn filled(shape: &egui::Shape, fill: egui::Color32) -> Option<egui::Rect> {
                    match shape {
                        egui::Shape::Rect(rect) if rect.fill == fill
                            && rect.rect.height() > BUTTON_HEIGHT => Some(rect.rect),
                        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| filled(shape, fill)),
                        _ => None,
                    }
                }
                let text_box = output.shapes.iter().find_map(|clipped| filled(&clipped.shape, box_fill));
                let mut shown = Vec::new();
                let mut first_line = None;
                for (text, y) in texts {
                    if text.starts_with("line 00") {
                        first_line = Some(y);
                    }
                    shown.push(format!("{text}@{y:.0}"));
                }
                shown.sort();
                frames.push(TextBoxFrame { shown, offset: shown_offset, text_box, grip, first_line });
            }
        });
        frames
    }

    /// Steps that settle, then drag the box's grip down by `by`.
    fn drag_grip(&self, by: f32) -> Vec<(f32, Vec<egui::Event>)> {
        let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
        let grip = self.run(false, &steps).last().unwrap().grip.expect("the text box has a resize grip").center();
        let press = |pos: egui::Pos2, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for step in 1..=3 {
            steps.push((0.0, vec![egui::Event::PointerMoved(grip - egui::vec2(30.0, 30.0) * (1.0 - step as f32 / 3.0))]));
        }
        steps.push((0.0, vec![press(grip, true)]));
        for step in 1..=6 {
            steps.push((0.0, vec![egui::Event::PointerMoved(grip + egui::vec2(0.0, by * step as f32 / 6.0))]));
        }
        steps.push((0.0, vec![press(grip + egui::vec2(0.0, by), false)]));
        steps.push((0.0, Vec::new()));
        steps
    }
}

impl Drop for TextBoxRows {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn numbered_lines(count: usize) -> String {
    (0..count).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\r\n")
}

fn top_of(frame: &TextBoxFrame, label: &str) -> f32 {
    frame
        .shown
        .iter()
        .find_map(|shown| shown.strip_prefix(&format!("{label}@")).map(|y| y.parse().unwrap()))
        .unwrap_or_else(|| panic!("{label} is not in view: {:?}", frame.shown))
}

/// A text data field's box resized by its grip changes its row's height,
/// and rows out of view are stood in for by the height they had when last
/// drawn. Resizing only happens with the row on screen, so the height kept
/// for it follows; scrolled away and back, every row shows where it would
/// with nothing skipped.
#[test]
fn a_resized_text_box_keeps_hidden_rows_in_place() {
    let rows = TextBoxRows::new(&numbered_lines(30));
    let mut steps = rows.drag_grip(150.0);
    let resized = steps.len() - 1;
    // Scrolled until the data row is above the view, then back.
    steps.extend([(900.0, Vec::new()), (900.0, Vec::new())]);
    let scrolled = steps.len() - 1;
    steps.extend([(0.0, Vec::new()), (0.0, Vec::new())]);
    let back = steps.len() - 1;

    let culled = rows.run(true, &steps);
    let all = rows.run(false, &steps);
    let grown = top_of(&culled[resized], "after_00") - top_of(&culled[2], "after_00");
    assert!(grown > 100.0, "the grip drag grew the box by {grown}");
    for (step, name) in [(resized, "resized"), (scrolled, "scrolled away"), (back, "scrolled back")] {
        assert_eq!(culled[step].shown, all[step].shown, "{name}: rows show where drawing every row puts them");
    }
}

/// The grip is the box's own corner, and the box grows no bigger than its
/// text: dragged far past it, it stops where the text ends.
#[test]
fn a_text_box_grows_no_bigger_than_its_text() {
    let rows = TextBoxRows::new(&numbered_lines(30));
    let frames = rows.run(false, &rows.drag_grip(2000.0));
    let settled = &frames[2];
    let (text_box, grip) = (settled.text_box.unwrap(), settled.grip.unwrap());
    assert!(
        (grip.max - text_box.max).length() < 1.0,
        "the grip {grip:?} is not at the box's corner {text_box:?}"
    );
    assert!(text_box.width() <= 900.0 - DATA_TEXT_EDGE_GAP, "{text_box:?}");
    let grown = frames.last().unwrap().text_box.unwrap();
    assert!(grown.height() > settled.text_box.unwrap().height() + 100.0, "the box didn't grow: {grown:?}");
    // As tall as its 30 lines and their padding, and no taller.
    let ctx = egui::Context::default();
    let mut row_height = 0.0;
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        row_height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::monospace(12.0)));
    });
    let text_height = 30.0 * row_height + 2.0 * DATA_TEXT_PADDING.y;
    assert!(
        (grown.height() - text_height).abs() < 2.0,
        "dragged far past its text, the box is {} tall, its text {text_height}",
        grown.height()
    );
}

/// The wheel over a box whose text can still scroll moves only the box;
/// over a box that shows all its text, it moves the pane.
#[test]
fn the_wheel_scrolls_a_text_box_or_the_pane_never_both() {
    let wheel = |dy: f32| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    };
    for (lines, box_scrolls) in [(60, true), (3, false)] {
        let rows = TextBoxRows::new(&numbered_lines(lines));
        let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
        let text_box = rows.run(false, &steps).last().unwrap().text_box.unwrap();
        let over = text_box.center();
        steps.push((0.0, vec![egui::Event::PointerMoved(over)]));
        // Well past the end of the box's 60 lines: what it can't use
        // used to scroll the pane on.
        for _ in 0..40 {
            steps.push((0.0, vec![egui::Event::PointerMoved(over), wheel(-40.0)]));
        }
        steps.extend((0..20).map(|_| (0.0, Vec::new())));
        let frames = rows.run(false, &steps);
        let (before, after) = (&frames[3], frames.last().unwrap());
        // How far the text sits into its box: the box's own scroll.
        let into_box = |frame: &TextBoxFrame| {
            frame.first_line.unwrap_or(f32::NEG_INFINITY) - frame.text_box.unwrap().top()
        };
        let box_moved = into_box(before) - into_box(after) > 1.0;
        if box_scrolls {
            assert!(box_moved, "{lines} lines: the box didn't scroll");
            assert_eq!(after.offset, 0.0, "{lines} lines: the pane scrolled along with the box");
        } else {
            assert!(after.offset > 1.0, "{lines} lines: the wheel didn't scroll the pane");
        }
    }
}

/// A data field gets the function editor when its definition says it
/// holds a function, not when its bytes happen to parse as one: a Halo 3
/// bitmap's processed pixels did, and showed a function editor.
#[test]
fn only_function_data_gets_the_function_editor() {
    let function = blam_tags::default_function_definition_bytes(blam_tags::io::Endian::Le);
    let painted = |group: &str, path: &str| {
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("halo3_mcc/{group}.json"))).unwrap();
        tag.root_mut().field_path_mut(path).unwrap().set(TagFieldData::Data(function.clone())).unwrap();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut texts = Vec::new();
        with_test_edit_context(|edit| {
            for _ in 0..2 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    // Keep the editor below the tag's preceding fields visible.
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 2000.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        crate::app::ScrollArea::vertical().show(ui, |ui| {
                            draw_fields_with_docs(ui, &tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                        });
                    });
                });
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
        });
        texts
    };
    let bitmap = painted("bitmap", "processed pixel data");
    assert!(!bitmap.iter().any(|text| text == "Function Type"), "a bitmap's pixels drew a function editor");
    assert!(bitmap.iter().any(|text| text.starts_with("Data size:")), "{bitmap:?}");
    let widget = painted("gui_widget_color_animation_definition", "default function/data");
    assert!(widget.iter().any(|text| text == "Function Type"), "a function field drew no function editor: {widget:?}");
}

/// Documentation reflows when its pane changes width, preserving the text's
/// explicit line breaks and its upright monospace styling.
#[test]
fn explanations_wrap_to_the_pane_and_keep_explicit_line_breaks() {
    let docs = crate::app::help::build_def_docs(&locate_definitions_root(), GameId::Halo3, "bitmap");
    let body = docs
        .all_entries()
        .find_map(|entry| match entry {
            DefEntry::Explanation { title, body } if title == "IMPORT DATA" => Some(body.clone()),
            _ => None,
        })
        .expect("the bitmap's IMPORT DATA explanation");
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut row_counts = Vec::new();
    for width in [400.0, 1000.0, 400.0] {
        let mut galley = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0))),
                ..Default::default()
            };
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_explanation_row(ui, "IMPORT DATA", Some(&body), 0, "import data", None);
                });
            });
            galley = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().contains("Everything below") => Some(text.galley.clone()),
                _ => None,
            });
        }
        let galley = galley.expect("the explanation's text is painted");
        let format = &galley.job.sections[0].format;
        assert_eq!(format.font_id.family, egui::FontFamily::Monospace);
        assert!(!format.italics);
        let written = body.trim_end();
        assert!(written.starts_with("\n\n\n"), "the blank lines it was written with are kept");
        assert_eq!(galley.text(), written, "explicit line breaks and blank lines are retained");
        assert!(galley.size().x <= width - 48.0, "documentation stays within its padded pane");
        row_counts.push(galley.rows.len());
    }
    assert!(row_counts[0] > row_counts[1], "a narrower pane wraps into more rows");
    assert_eq!(row_counts[0], row_counts[2], "resizing back restores the same layout");
}

/// Halo 3's `left/right bleed` shows its name as written (with `/`, as
/// Foundation does, not the `\` of its addressable name) and its range
/// closed, though the definition leaves the `[` open.
#[test]
fn a_field_name_shows_as_written_with_its_range_closed() {
    let tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/sound_mix.json")).unwrap();
    let docs: &'static _ = Box::leak(Box::new(crate::app::help::build_def_docs(
        &locate_definitions_root(),
        GameId::Halo3,
        "sound_mix",
    )));
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut texts = Vec::new();
    with_test_edit_context(|edit| {
        edit.docs = Some(docs);
        edit.expand_all = Some(true);
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
                ..Default::default()
            };
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_fields_with_docs(ui, &tag.root(), FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode: false, path_prefix: "" }, edit, None);
                });
            });
            texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
    });
    assert!(texts.iter().any(|t| t == "left/right bleed"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("left\\right")), "{texts:?}");
    assert!(
        texts.iter().any(|t| t == "real [0 = no bleed, 1 = swap left/right, 0.5 = mono]"),
        "{texts:?}"
    );
}

/// A tag's field names have lost their trailing `*` and `!` (shipped
/// tags store them stripped, and so do layouts built from the
/// definitions), so read-only and hidden come from the definition. A `!`
/// field shows only in expert mode, and a `*` field is marked read-only.
#[test]
fn read_only_and_hidden_come_from_the_definition() {
    let root = crate::core::test_kits::unique_temp_path("marker-definitions");
    let game = root.join("haloreach_mcc");
    std::fs::create_dir_all(&game).unwrap();
    std::fs::write(
        game.join("marker_test.json"),
        r#"{"name":"marker_test","tag":"mrkt","version":1,"flags":0,"block":"marker_test_block",
                "blocks":{"marker_test_block":{"max_count":1,"struct":"marker_test_struct"}},
                "structs":{"marker_test_struct":{"guid":"0123456789abcdef0123456789abcdef","size":12,
                  "fields":[{"type":"long_integer","name":"visible"},{"type":"long_integer","name":"locked*"},
                            {"type":"long_integer","name":"secret!"},{"type":"custom","name":"editor hook"},
                            {"type":"terminator","name":null}]}}}"#,
    )
    .unwrap();
    let tag = TagFile::new(game.join("marker_test.json")).unwrap();
    assert!(
        tag.root().fields().all(|field| !field.name().contains(['*', '!'])),
        "the tag's own names should be stripped, as a shipped tag's are"
    );
    // The edit context's lifetime is the helper's own; test code may leak.
    let docs: &'static _ =
        Box::leak(Box::new(crate::app::help::build_def_docs(&root, GameId::HaloReach, "marker_test")));
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let texts = |expert_mode: bool| -> Vec<String> {
        let mut texts = Vec::new();
        with_test_edit_context(|edit| {
            edit.docs = Some(docs);
            for _ in 0..2 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_fields_with_docs(
                            ui,
                            &tag.root(),
                            FieldScope { names: &TagNameIndex::default(), depth: 0, expert_mode, path_prefix: "" },
                            edit,
                            None,
                        );
                    });
                });
                // Read-only values fade as a whole, including their text.
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if text.galley.text() == "0"
                            && text.galley.rows.iter().flat_map(|row| &row.visuals.mesh.vertices)
                                .any(|vertex| vertex.color == text_dark().gamma_multiply(0.5)) =>
                            Some("<dimmed value>".to_owned()),
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect();
            }
        });
        texts
    };
    let normal = texts(false);
    assert!(normal.iter().any(|t| t == "visible"), "{normal:?}");
    assert!(normal.iter().any(|t| t == "locked"), "{normal:?}");
    assert!(!normal.iter().any(|t| t == "secret"), "a `!` field shows outside expert mode: {normal:?}");
    // Only the read-only field has dimmed value text, with no extra note.
    assert_eq!(
        normal.iter().filter(|t| *t == "<dimmed value>").count(),
        1,
        "only the `*` field is dimmed: {normal:?}"
    );
    assert!(!normal.iter().any(|t| t == "read-only"), "a read-only note: {normal:?}");
    let expert = texts(true);
    assert!(expert.iter().any(|t| t == "secret"), "expert mode hides a `!` field: {expert:?}");
    for texts in [&normal, &expert] {
        assert!(
            !texts.iter().any(|t| t == "editor hook" || t.starts_with("custom [")),
            "a custom field, which nothing here draws, is shown: {texts:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A field link opens the definition section holding its target, and leaves every other
/// section (and every section while nothing links or filters) to its own state.
#[test]
fn a_field_link_opens_the_section_holding_its_target() {
    let link = |tag_key: &str| -> &'static FieldNav {
        Box::leak(Box::new(FieldNav {
            kit: KitId(0),
            tag_key: tag_key.to_owned(),
            field_path: "emitters#0[2]/particle lifespan#7".to_owned(),
            block_indices: Vec::new(),
            glow_until: 0.0,
        }))
    };
    let holding = ["emitters#0[0]/particle starting count#6", "emitters#0[0]/particle lifespan#7"]
        .map(str::to_owned);
    let elsewhere = ["emitters#0[0]/emitter name#0".to_owned()];
    with_test_edit_context(|edit| {
        assert_eq!(edit.section_open(&holding, false), None, "nothing links or filters");
        edit.field_nav = Some(link("test"));
        assert_eq!(edit.section_open(&holding, false), Some(true), "its target is inside");
        assert_eq!(edit.section_open(&elsewhere, false), None, "its target is not");
        edit.field_nav = Some(link("another tag"));
        assert_eq!(edit.section_open(&holding, false), None, "a link into another tag");
    });
}

/// A field navigation (reference jump, Find) selects the element holding
/// its target in whatever pane draws the block. Panes are scoped `tile{N}`;
/// the selection used to be written only under the pre-tiles `docked` /
/// `floating` scopes, so no pane ever saw it.
#[test]
fn field_nav_selects_target_element_in_any_pane_scope() {
    let ctx = egui::Context::default();
    let nav = |glow_until: f64| FieldNav {
        kit: KitId(0),
        tag_key: "test".to_owned(),
        field_path: "sounds#2[3]/sound#0".to_owned(),
        block_indices: vec![("sounds#2".to_owned(), 3)],
        glow_until,
    };
    // The harness's context borrows for a lifetime local to its closure.
    let first: &'static FieldNav = Box::leak(Box::new(nav(10.0)));
    let second: &'static FieldNav = Box::leak(Box::new(nav(20.0)));
    let other_tag: &'static FieldNav = Box::leak(Box::new(FieldNav {
        tag_key: "other".to_owned(),
        ..nav(30.0)
    }));
    with_test_edit_context(|edit| {
        edit.view_scope = "tile7";
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 0);

                edit.field_nav = Some(first);
                assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 3);
                // Blocks off the target path are left alone.
                assert_eq!(block_selected_index(ui, edit, "other#4", 5), 0);

                // Applied once: paging while the target still glows sticks.
                set_block_selected_index(ui, edit, "sounds#2", 1);
                assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 1);

                // A new navigation to the same block selects again.
                edit.field_nav = Some(second);
                assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 3);

                // Another tag's navigation does not move this pane.
                set_block_selected_index(ui, edit, "sounds#2", 2);
                edit.field_nav = Some(other_tag);
                assert_eq!(block_selected_index(ui, edit, "sounds#2", 5), 2);
            });
        });
    });
}

#[test]
fn screen_flash_explanation_fallback_present() {
    let text = known_explanation_text("screen flash").unwrap();
    assert!(text.contains("There are seven screen flash types"));
    assert!(text.contains("LIGHTEN"));

    assert!(text.contains("DST'"));
}

#[test]
fn internal_placeholder_titles_do_not_leak() {
    assert_eq!(
        inline_function_label("dirty whore", "rumble/low frequency rumble"),
        "function"
    );
    assert_eq!(
        visible_container_title("dirty whore", "rumble/low frequency rumble"),
        "low frequency rumble"
    );
    assert!(is_internal_schema_marker_name("HIDE_GROUP_ID"));
    assert!(is_internal_schema_marker_name("END_HIDE_GROUP_ID"));
    assert!(is_internal_schema_marker_name("whore function"));
}

#[test]
fn format_block_size_label_is_stable_and_human_readable() {
    assert_eq!(format_block_size_label(2, 36), "2 x 36 B = 72 B");
    assert_eq!(format_block_size_label(64, 36), "64 x 36 B = 2.2 KiB");
}

#[test]
fn combo_scroll_next_index_clamps_and_uses_delta_direction() {
    assert_eq!(combo_scroll_next_index(1, 3, 1), Some(2));
    assert_eq!(combo_scroll_next_index(1, 3, 120), Some(2));
    assert_eq!(combo_scroll_next_index(1, 3, -1), Some(0));
    assert_eq!(combo_scroll_next_index(1, 3, -120), Some(0));
    assert_eq!(combo_scroll_next_index(0, 3, -1), None);
    assert_eq!(combo_scroll_next_index(2, 3, 1), None);
    assert_eq!(combo_scroll_next_index(0, 0, 1), None);
}

#[test]
fn a_block_index_past_its_block_shows_its_number_not_none() {
    assert_eq!(unresolved_block_index_text(-1), "<none>");
    assert_eq!(unresolved_block_index_text(7), "7. (out of range)");
}

#[test]
fn a_wheel_from_out_of_range_lands_on_the_nearest_end() {
    assert_eq!(combo_scroll_next_i64(500, -1, 9, -1), Some(9));
    assert_eq!(combo_scroll_next_i64(500, -1, 9, 1), None);
    assert_eq!(combo_scroll_next_i64(-5, 0, 9, 1), Some(0));
    assert_eq!(combo_scroll_next_i64(-5, 0, 9, -1), None);
    assert_eq!(combo_scroll_next_i64(3, 0, 9, 1), Some(4));
    assert_eq!(combo_scroll_next_i64(9, 0, 9, 1), None);
}

#[test]
fn foundation_selected_width_reserves_only_current_header_cells() {
    assert_eq!(foundation_selected_width(1_000.0), 398.0);
    assert_eq!(foundation_selected_width(500.0), 120.0);
    assert_eq!(foundation_selected_width(2_000.0), 420.0);
}

static PAKS: std::sync::LazyLock<&'static str> =
    std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

/// Mirrors how the editor builds paths: the inherited-parent chain
/// contributes a name-only prefix, leaves add `name#ordinal`.
fn collect(st: blam_tags::TagStruct<'_>, prefix: &str, out: &mut Vec<String>, depth: usize) {
    if depth > 6 {
        return;
    }
    for (chain_struct, chain_prefix) in crate::app::editor::fields::inherited_struct_chain(st) {
        let base = if chain_prefix.is_empty() {
            prefix.to_string()
        } else if prefix.is_empty() {
            chain_prefix
        } else {
            format!("{prefix}/{chain_prefix}")
        };
        for field in chain_struct.fields() {
            if crate::app::editor::fields::is_inherited_parent_name(field.name()) {
                continue;
            }
            let path = crate::app::editor::append_field_path_for(&base, &field);
            if let Some(block) = field.as_block() {
                if let Some(child) = block.element(0) {
                    collect(child, &format!("{path}[0]"), out, depth + 1);
                }
            } else if let Some(child) = field.as_struct() {
                collect(child, &path, out, depth + 1);
            } else if field.value().is_some() {
                out.push(path);
            }
        }
    }
}

#[test]
fn every_ui_field_path_resolves_on_campaign_evolved_vehicles() {
    if !Path::new(*PAKS).exists() {
        eprintln!("skipping: {} not present", *PAKS);
        return;
    }
    let defs = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
    let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
    let loaded =
        load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs).expect("mount");
    let vehicles: Vec<_> = loaded
        .entries
        .iter()
        .filter(|e| e.display_path.ends_with(".vehicle"))
        .cloned()
        .collect();
    eprintln!("{} vehicle tags", vehicles.len());

    let mut total = 0usize;
    let mut broken: Vec<(String, String)> = Vec::new();
    for entry in vehicles.iter().take(8) {
        let Ok(mut tag) = read_entry(&loaded.source, entry) else {
            continue;
        };
        let mut paths = Vec::new();
        collect(tag.root(), "", &mut paths, 0);
        total += paths.len();
        for path in &paths {
            let mut root = tag.root_mut();
            if root.field_path_mut(path).is_none() {
                broken.push((entry.display_path.clone(), path.clone()));
            }
        }
    }
    eprintln!("checked {total} paths; UNRESOLVABLE {}", broken.len());
    for (tagname, p) in broken.iter().take(30) {
        eprintln!("  {tagname}  ->  {p}");
    }
    assert!(broken.is_empty(), "{} unresolvable paths", broken.len());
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

/// A struct's planned rows in brief: `name` for a field, and
/// `[title: rows]` for a section, padding and markers left out.
fn planned(rows: &[PlannedRow<'_>], entries: &[DefEntry]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row {
            PlannedRow::Field(field, _) => shows_as_a_row(field).then(|| field.name().to_owned()),
            PlannedRow::Explanation(_) => None,
            PlannedRow::Section(index, rows) => {
                let DefEntry::SectionStart { title, tint } = &entries[*index] else {
                    panic!("a section starts at a section entry");
                };
                Some(format!("[{title} {tint:?}: {}]", planned(rows, entries).join(", ")))
            }
        })
        .collect()
}

#[test]
fn a_struct_that_only_wraps_a_function_is_one_function_group() {
    let defs = locate_definitions_root();
    let mut tag = TagFile::new(defs.join("halo3_mcc/area_screen_effect.json")).unwrap();
    tag.root_mut().field_path_mut("screen effects").unwrap().as_block_mut().unwrap().add_element();
    let effect = tag.root().field_path("screen effects").unwrap().as_block().unwrap().element(0).unwrap();
    // The falloff struct holds only its Mapping: its function is lifted out.
    let falloff = effect.field_path("distance falloff").unwrap().as_struct().unwrap();
    let (_, data_path) = lone_wrapped_function(falloff, "screen effects[0]/distance falloff").unwrap();
    assert!(
        data_path.starts_with("screen effects[0]/distance falloff/") && data_path.ends_with("/data"),
        "{data_path}"
    );
    // A struct with fields of its own beside a function is not.
    assert!(lone_wrapped_function(effect, "screen effects[0]").is_none());
}

#[test]
fn definition_sections_hold_their_fields_and_a_whole_struct_section_folds_away() {
    let defs = locate_definitions_root();
    // An emitter: its name, then the four green sections Guerilla shows.
    let mut tag = TagFile::new(defs.join("halo3_mcc/effect.json")).unwrap();
    for path in ["events", "events[0]/particle systems", "events[0]/particle systems[0]/emitters"] {
        tag.root_mut().field_path_mut(path).unwrap().as_block_mut().unwrap().add_element();
    }
    let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "effect");
    let emitters = tag.root().field_path("events[0]/particle systems[0]/emitters").unwrap();
    let emitter = emitters.as_block().unwrap().element(0).unwrap();
    let entries = docs.entries_for_struct(&emitter);
    let rows = planned(&plan_rows(&emitter, entries, None, None), entries);
    assert_eq!(rows[0], "emitter name", "{rows:#?}");
    let sections: Vec<&str> = rows[1..]
        .iter()
        .filter_map(|row| row.strip_prefix('[')?.split(':').next())
        .collect();
    assert_eq!(
        sections,
        ["EMITTER SETTINGS Green", "EMISSION SETTINGS Green", "PARTICLE MOTION Green", "PARTICLE APPEARANCE Green"],
        "{rows:#?}"
    );
    assert!(
        rows[2].contains("particle starting count") && rows[2].contains("particle lifespan"),
        "{rows:#?}"
    );
    // A custom presentation's fields take no sections.
    let ordinals: Vec<usize> = emitter.fields_all().map(|field| field.ordinal()).collect();
    let selected = plan_rows(&emitter, entries, None, Some(&ordinals));
    assert!(selected.iter().all(|row| matches!(row, PlannedRow::Field(..))));

    // A unit: `$$$ UNIT $$$` holds everything, so it folds away, and the
    // uncoloured sections inside it are blue.
    let tag = TagFile::new(defs.join("halo3_mcc/biped.json")).unwrap();
    let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "biped");
    let (unit, _) = inherited_struct_chain(tag.root())
        .into_iter()
        .find(|(st, _)| st.definition().name() == "unit_struct_definition")
        .expect("a biped inherits a unit");
    let entries = docs.entries_for_struct(&unit);
    let parent = inherited_parent_field_name(unit);
    let rows = planned(&plan_rows(&unit, entries, parent, None), entries);
    assert!(rows.iter().all(|row| !row.contains("UNIT")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.starts_with("[pings Blue: ")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.starts_with("[melee damage Blue: ")), "{rows:#?}");
    assert!(rows.iter().any(|row| !row.starts_with('[')), "fields outside sections stay plain: {rows:#?}");
}
