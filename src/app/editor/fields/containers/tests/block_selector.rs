use super::*;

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
