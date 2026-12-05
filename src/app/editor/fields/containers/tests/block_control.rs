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
        elements: Vec::new().into(),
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

/// Crisp's report, stated exactly: adding an element to a block must make
/// that block's own instance selector offer it, without a save and reopen.
/// The selector lists `0..block.len()`, so this checks the length the
/// renderer would read on the next frame.
#[test]
fn adding_an_element_grows_the_blocks_own_length() {
    let defs_root = crate::core::bundled::locate_definitions_root();
    let defs = defs_root.as_path();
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
            crate::core::test_kits::skip_missing_kit_file(game, &tag_path);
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
