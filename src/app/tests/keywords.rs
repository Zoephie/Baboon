use super::*;
use crate::app::ui_kit::search_field::browser_search_field_with_keywords;
use crate::app::browser::keyword_bar::draw_keyword_bar;
use crate::app::tests::typed_edits::press_key;

/// Two panes showing the same tag keep their own keyword drafts. The draft
/// used to be one field on the app, shared by every pane in every kit.
/// Typed into the first pane's box as a user would, the text shows there
/// and only there.
#[test]
fn each_pane_keeps_its_own_keyword_draft() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut app = Baboon::for_test();
    let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<(String, egui::Rect)> {
        let mut panes = Vec::new();
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput { events, ..Default::default() },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    for pane in ["pane a", "pane b"] {
                        ui.push_id(pane, |ui| {
                            let egui = ui.ctx().clone();
                            let top = ui.cursor().top();
                            let pane_id = ui.scope_id();
                            draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane_id);
                            panes.push((pane.to_owned(), top..=ui.cursor().top()));
                        });
                    }
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "rocket" => {
                    let rect = text.visual_bounding_rect();
                    panes
                        .iter()
                        .find(|(_, span)| span.contains(&rect.center().y))
                        .map(|(pane, _)| (pane.clone(), rect))
                }
                _ => None,
            })
            .collect()
    };

    frame(&mut app, Vec::new());
    // Tab reaches the first pane's field, the first thing that takes the keyboard.
    frame(&mut app, vec![egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    frame(&mut app, vec![egui::Event::Text("rocket".to_owned())]);
    let painted = frame(&mut app, Vec::new());
    let panes: Vec<&str> = painted.iter().map(|(pane, _)| pane.as_str()).collect();
    assert_eq!(panes, ["pane a"], "the typed draft shows in the pane it was typed into only");
}

/// A pane narrower than its header's breakpoint draws the keyword bar in
/// another spot. The draft and the keyboard stay with it: ids taken from
/// the bar's own scope changed with the spot, so the box came up empty.
#[test]
fn the_keyword_draft_survives_the_bar_moving_to_its_other_spot() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut app = Baboon::for_test();
    let pane = egui::Id::unique("keyword bar pane");
    let frame = |app: &mut Baboon, inline: bool, events: Vec<egui::Event>| -> Vec<String> {
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput { events, ..Default::default() },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let egui = ui.ctx().clone();
                    if inline {
                        ui.horizontal(|ui| {
                            ui.label("title");
                            draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                        });
                    } else {
                        draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                    }
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    };

    frame(&mut app, true, Vec::new());
    frame(&mut app, true, vec![egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    frame(&mut app, true, vec![egui::Event::Text("rocket".to_owned())]);
    assert!(frame(&mut app, true, Vec::new()).iter().any(|text| text == "rocket"));
    let focused = ctx.memory(|memory| memory.focused());
    assert!(focused.is_some(), "the field has the keyboard before the move");

    let painted = frame(&mut app, false, Vec::new());
    assert!(painted.iter().any(|text| text == "rocket"), "the draft after the move: {painted:?}");
    assert_eq!(ctx.memory(|memory| memory.focused()), focused, "the field kept the keyboard");
}

/// Tab into an empty keyword field lists every keyword, but the next Tab
/// still leaves the field: nothing is typed, so there is nothing to fill in.
#[test]
fn tab_leaves_an_empty_keyword_field_even_while_it_lists_keywords() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut app = Baboon::for_test();
    app.model.kits[0].keywords.add("file:a", "brute");
    let pane = egui::Id::unique("keyword bar tab pane");
    let tab = egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<String> {
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput { events, ..Default::default() },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let egui = ui.ctx().clone();
                    draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    };

    frame(&mut app, Vec::new());
    frame(&mut app, vec![tab.clone()]);
    let field = ctx.memory(|memory| memory.focused());
    assert!(field.is_some(), "the first Tab reaches the field");
    let painted = frame(&mut app, Vec::new());
    assert!(painted.iter().any(|text| text == "brute"), "the list is up, so the check below means something: {painted:?}");
    frame(&mut app, vec![tab]);
    frame(&mut app, Vec::new());
    assert_ne!(ctx.memory(|memory| memory.focused()), field, "the second Tab was swallowed");
}

/// Typing in the keyword field lists the keywords already in use that
/// match, so a tag gets "brute" rather than a new spelling; Down and
/// Enter add the highlighted one rather than what was typed.
#[test]
fn the_keyword_field_suggests_keywords_already_in_use() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut app = Baboon::for_test();
    for (key, keyword) in [
        ("file:a", "brute"),
        ("file:b", "brute"),
        ("file:c", "brutes"),
        ("file:d", "wip"),
    ] {
        app.model.kits[0].keywords.add(key, keyword);
    }
    let key = |key: egui::Key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |app: &mut Baboon, events: Vec<egui::Event>| -> Vec<String> {
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let egui = ui.ctx().clone();
                    draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", egui::Id::unique("keyword pane"));
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    };

    let painted = frame(&mut app, Vec::new());
    assert!(!painted.iter().any(|text| text == "brutes"), "listed before typing: {painted:?}");
    // Tab gives the field the keyboard, then "bru" is typed.
    frame(&mut app, vec![key(egui::Key::Tab)]);
    frame(&mut app, vec![egui::Event::Text("bru".to_owned())]);
    let painted = frame(&mut app, Vec::new());
    for listed in ["brute", "2", "brutes"] {
        assert!(painted.iter().any(|text| text == listed), "{listed}: {painted:?}");
    }
    assert!(!painted.iter().any(|text| text == "wip"), "{painted:?}");

    frame(&mut app, vec![key(egui::Key::ArrowDown)]);
    frame(&mut app, vec![key(egui::Key::Enter)]);
    app.apply_commands(&ctx);
    assert_eq!(app.model.kits[0].keywords.keywords("file:crate.model"), ["brute"]);
}

/// The highlighted suggestion is a keyword, not a row: after arrowing to
/// one and typing on, Enter adds what was typed rather than whichever
/// keyword the new list happens to put in the old row.
#[test]
fn typing_after_a_highlight_does_not_move_it_onto_another_keyword() {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut app = Baboon::for_test();
    app.model.kits[0].keywords.add("file:a", "apple");
    app.model.kits[0].keywords.add("file:b", "banana");
    let pane = egui::Id::unique("keyword highlight pane");
    let key = |key: egui::Key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |app: &mut Baboon, events: Vec<egui::Event>| {
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 400.0))),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let egui = ui.ctx().clone();
                    draw_keyword_bar(&cx!(app, &egui), ui, 0, "file:crate.model", pane);
                });
            },
        );
    };

    frame(&mut app, Vec::new());
    frame(&mut app, vec![key(egui::Key::Tab)]);
    // "a" lists apple (starts with it) above banana (contains it).
    frame(&mut app, vec![egui::Event::Text("a".to_owned())]);
    frame(&mut app, Vec::new());
    frame(&mut app, vec![key(egui::Key::ArrowDown)]);
    // "an" lists only banana, in the row apple was highlighted in.
    frame(&mut app, vec![egui::Event::Text("n".to_owned())]);
    frame(&mut app, Vec::new());
    frame(&mut app, vec![key(egui::Key::Enter)]);
    app.apply_commands(&ctx);
    assert_eq!(app.model.kits[0].keywords.keywords("file:crate.model"), ["an"]);
}

/// Keyword pills that do not fit in a narrow search box still filter, so a
/// chip counts them; they used to vanish without a trace.
#[test]
fn pills_that_do_not_fit_the_search_box_are_counted() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut value = String::new();
    let mut pills: Vec<String> =
        ["alpha", "bravo", "charlie", "delta", "echo"].map(str::to_owned).to_vec();
    let output = crate::app::run_ui_test(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(236.0, 200.0))),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.set_width(220.0);
                browser_search_field_with_keywords(
                    ui, "pill overflow", &mut value, &mut pills, "Search", None, false,
                );
            });
        },
    );
    let painted: Vec<String> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    let drawn = pills.iter().filter(|pill| painted.contains(pill)).count();
    assert!(drawn < pills.len(), "every pill fit, so the check below means nothing: {painted:?}");
    let chip = format!("+{}", pills.len() - drawn);
    assert!(painted.contains(&chip), "no {chip} chip for the hidden pills: {painted:?}");
}

/// The browser handed its tables the keyword catalog by copying the whole thing into a
/// fresh `Arc` — every keyword's name and colour, plus the removed-key list — once per
/// frame, for a list that changes when the user edits it (the audit's WP01b-03, the
/// sharing half of it).
#[test]
fn a_frame_borrows_the_keyword_catalog_instead_of_copying_it() {
    let (_kit, mut h, kit, alpha, beta) = keyword_kit("catalog-sharing");
    add_keyword(&mut h, kit, &alpha, "Field Tested");
    add_keyword(&mut h, kit, &beta, "Shared Catalog");
    // A folder pane on the folder the two tags are in, in table view: that is the pane
    // which takes the catalog for its rows' pills (the sidebar's tree does not).
    let ctx = h.ctx.clone();
    h.app.handle_browser_action(
        BrowserAction::OpenFolderBrowser {
            rel_path: std::path::PathBuf::from("objects"),
            label: "objects".into(),
            open_in_new_tab: true,
        },
        ctx,
    );
    for pane in h.app.views[kit].browser.folder_browsers.values_mut() {
        pane.mode = BrowserMode::Flat;
    }
    // Let the first frames settle: an edit marks the catalog dirty, and the frame that
    // writes the sidecar may copy it on its way, which is the edit's cost, not the
    // frame's.
    h.idle(4);
    assert!(
        h.painted_contains("Field Tested"),
        "the folder pane is not drawing the keyword its row carries, so the count below \
         proves nothing: {:?}",
        h.painted
    );

    let before = crate::core::keyword_catalog::catalog_clones();
    h.idle(12);
    assert_eq!(
        crate::core::keyword_catalog::catalog_clones(),
        before,
        "twelve idle frames of the browser copied the whole keyword catalog {} times to \
         put it where a frame could read it",
        crate::core::keyword_catalog::catalog_clones() - before
    );

    // The counter counts the copy an edit legitimately makes, and only makes it once
    // per edit rather than once per call...
    let held = std::sync::Arc::clone(&h.app.model.keyword_catalog);
    let before_edit = crate::core::keyword_catalog::catalog_clones();
    h.app.model.keyword_catalog_mut().ensure("Field Tested");
    h.app.model.keyword_catalog_mut().ensure("Second Addition");
    assert_eq!(
        crate::core::keyword_catalog::catalog_clones(),
        before_edit + 1,
        "an edit did not copy the catalog once while a frame was holding it, which means \
         the sharing above is not what saved the frames"
    );
    // ...and not at all when nothing else holds it, which is what an edit in a quiet
    // app costs.
    drop(held);
    let after_drop = crate::core::keyword_catalog::catalog_clones();
    h.app.model.keyword_catalog_mut().ensure("Third Addition");
    assert_eq!(
        crate::core::keyword_catalog::catalog_clones(),
        after_drop,
        "an edit still copies the catalog when nothing else holds it"
    );
    // The shared catalog is the same list, not a snapshot that went stale: the row's
    // keyword is still there, in the order the user gave it.
    assert_eq!(
        h.app.model.keyword_catalog.display("field tested"),
        "Field Tested",
        "reads through the `Arc` see the edits"
    );
}

/// A tag in a scratch kit, with the keywords that tests below give it.
fn keyword_kit(name: &str) -> (LooseKit, Harness, KitId, String, String) {
    let kit = LooseKit::new(name, "halo3_mcc");
    kit.write_mcc("objects\\alpha", "scenery", |_| {});
    kit.write_mcc("objects\\beta", "scenery", |_| {});
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let started = Instant::now();
    while h.app.model.kits[h.app.model.active]
        .source
        .as_ref()
        .is_none_or(|source| source.entries.len() < 2)
    {
        h.frame(Vec::new());
        assert!(started.elapsed().as_secs() < 20, "the scratch kit's tags");
        std::thread::sleep(Duration::from_millis(5));
    }
    let active = h.app.model.active;
    let kit_id = h.app.model.kits[active].id;
    let key = |name: &str| {
        h.app.model.kits[active]
            .source
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .find(|entry| entry.display_path.contains(name))
            .unwrap()
            .key
            .clone()
    };
    let (alpha, beta) = (key("alpha"), key("beta"));
    (kit, h, kit_id, alpha, beta)
}

fn add_keyword(h: &mut Harness, kit: KitId, key: &str, keyword: &str) {
    let ctx = h.ctx.clone();
    h.app.apply_browser_command(
        BrowserCommand::AddKeyword { kit, key: key.to_owned(), keyword: keyword.to_owned() },
        &ctx,
    );
}

/// Manage Keywords lists keywords as typed, in the user's order; Search
/// opens the kit's root in a folder window holding the keyword's pill and
/// finds only the tag carrying it; a merge and a delete ask first.
/// A keyword-scoped search box decides what to suggest by walking the kit's keywords
/// and the whole shared catalog -- per frame, per word boundary, for every box on
/// screen, gated on nothing (the audit's WP02b-02). Unfocused the decision cannot be
/// acted on at all, so the walk is gated on the keyboard; focused, what is left must
/// not grow with how many keywords the user has.
#[test]
fn a_search_box_walks_keywords_only_while_it_can_suggest() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("suggest-per-frame");
    add_keyword(&mut h, kit, &alpha, "Field Tested");
    for name in 0..24 {
        h.app.model.keyword_catalog_mut().ensure(&format!("Unrelated {name}"));
    }
    let measure = |h: &mut Harness, frames: usize| -> usize {
        let before = crate::core::keyword_catalog::keyword_key_builds();
        h.idle(frames);
        crate::core::keyword_catalog::keyword_key_builds() - before
    };

    let browser = &mut h.app.views[kit].browser;
    browser.home_view_mut().search_scope.keywords = true;
    browser.home_view_mut().filter = "field".to_owned();
    h.idle(4);
    assert!(
        h.painted_contains("field"),
        "the search box is not painted holding the word, so the counts below prove \
         nothing: {:?}",
        h.painted
    );
    let unfocused = measure(&mut h, 10);
    assert_eq!(
        unfocused,
        0,
        "ten idle frames with the box unfocused built {unfocused} lowercase keywords \
         deciding whether to suggest a keyword that could not be picked"
    );

    // With the keyboard the box does the work, and the amount of it does not follow
    // the size of the catalog.
    // The box holds the word, so its hint is not painted: click the word itself.
    h.click("field", 0);
    h.idle(3);
    assert!(
        h.painted_contains("Field Tested"),
        "no suggestion is offered while the box is focused, so the count below measures \
         nothing: {:?}",
        h.painted
    );
    let with_25 = measure(&mut h, 10);
    assert!(
        with_25 > 0,
        "the focused box builds nothing either, which means the gate shut the feature"
    );
    for name in 24..224 {
        h.app.model
            .keyword_catalog_mut()
            .ensure(&format!("Also Unrelated {name}"));
    }
    h.idle(3);
    let with_225 = measure(&mut h, 10);
    assert_eq!(
        with_225, with_25,
        "the same ten frames with nine times the keywords built {with_225} keys against \
         {with_25}: the walk still scales with the catalog"
    );
}

#[test]
fn manage_keywords_searches_merges_and_asks_before_deleting() {
    let (_kit, mut h, kit, alpha, beta) = keyword_kit("manage-keywords");
    add_keyword(&mut h, kit, &alpha, "Mk Ready");
    add_keyword(&mut h, kit, &beta, "Mk Draft");
    let ctx = h.ctx.clone();
    let command = |h: &mut Harness, command: BrowserCommand| {
        h.app.apply_browser_command(command, &ctx);
        h.idle(3);
    };
    command(&mut h, BrowserCommand::SetKeywordColour {
        keyword: "mk ready".into(),
        colour: Some(crate::core::keyword_catalog::KeywordColour::Green),
    });
    h.app.dialogs.open(KeywordManager::new());
    h.idle(3);
    assert!(h.painted_contains("Manage Keywords"), "{:?}", h.painted);
    assert!(h.painted_contains("Mk Ready") && h.painted_contains("Mk Draft"));
    assert!(h.painted_contains("Add New Keyword"));
    let catalog = &h.app.model.keyword_catalog;
    let ready = catalog.position("mk ready").unwrap();
    let draft = catalog.position("mk draft").unwrap();
    assert!(ready < draft);
    command(&mut h, BrowserCommand::MoveKeyword { from: draft, to: ready });
    let keywords = ["mk ready".to_owned(), "mk draft".to_owned()];
    assert_eq!(h.app.model.keyword_catalog.ordered(&keywords), ["mk draft", "mk ready"]);

    // Search: a root folder window whose box holds the pill.
    command(&mut h, BrowserCommand::SearchKeyword("mk ready".into()));
    let root = h.app.views[kit]
        .browser
        .folder_browsers
        .values()
        .find(|pane| pane.rel_path.as_os_str().is_empty())
        .expect("a root folder window");
    assert_eq!(root.keyword_terms, ["mk ready"]);
    assert!(root.filter.is_empty() && root.search_scope.keywords);
    let started = Instant::now();
    loop {
        h.frame(Vec::new());
        let pane = h.app.views[kit]
            .browser
            .folder_browsers
            .values()
            .find(|pane| pane.rel_path.as_os_str().is_empty())
            .unwrap();
        // Flat lists every match beneath the root.
        let found: Vec<String> = pane.selection.rows.iter().map(|row| row.0.clone()).collect();
        if !found.is_empty() {
            assert_eq!(found, std::slice::from_ref(&alpha));
            break;
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
        std::thread::sleep(Duration::from_millis(10));
    }

    // Renaming onto another keyword merges them, after asking.
    command(&mut h, BrowserCommand::RenameKeyword { old: "mk draft".into(), new: "MK READY".into() });
    assert!(h.painted_contains("Merge Keywords?"), "{:?}", h.painted);
    assert_eq!(h.app.model.kits[h.app.model.active].keywords.keywords(&beta), ["mk draft"]);
    h.click("Merge", 0);
    h.idle(3);
    let store = &h.app.model.kits[h.app.model.active].keywords;
    assert_eq!(store.keywords(&beta), ["mk ready"]);
    assert!(h.app.model.keyword_catalog.get("mk draft").is_none());
    assert_eq!(h.app.model.keyword_catalog.display("mk ready"), "Mk Ready");

    // A plain rename respells it, straight away.
    command(&mut h, BrowserCommand::RenameKeyword { old: "mk ready".into(), new: "Mk Done".into() });
    assert_eq!(h.app.model.kits[h.app.model.active].keywords.keywords(&alpha), ["mk done"]);
    let root = h.app.views[kit]
        .browser
        .folder_browsers
        .values()
        .find(|pane| pane.rel_path.as_os_str().is_empty())
        .unwrap();
    assert_eq!(root.keyword_terms, ["mk done"], "the search pill follows the rename");
    assert_eq!(h.app.model.keyword_catalog.colour("mk done"), Some(crate::core::keyword_catalog::KeywordColour::Green));

    // Delete asks, and Cancel keeps it.
    command(&mut h, BrowserCommand::DeleteKeyword("mk done".into()));
    assert!(h.painted_contains("Delete Keyword?"), "{:?}", h.painted);
    assert!(h.painted_contains("Remove \u{201c}Mk Done\u{201d} from every tag and folder"), "{:?}", h.painted);
    assert!(h.painted_contains("This editing kit") && h.painted_contains("2 tags and folders"), "{:?}", h.painted);
    h.click("Cancel", 0);
    h.idle(3);
    assert_eq!(h.app.model.kits[h.app.model.active].keywords.count_of("mk done"), 2);
    command(&mut h, BrowserCommand::DeleteKeyword("mk done".into()));
    h.click("Delete Keyword", 0);
    h.idle(3);
    assert_eq!(h.app.model.kits[h.app.model.active].keywords.count_of("mk done"), 0);
    assert!(h.app.model.keyword_catalog.get("mk done").is_none());
}

/// With Keywords ticked, a word typed in the search box suggests the
/// keywords it matches; Tab makes the pick a pill, and Backspace in the
/// empty box takes it off again.
#[test]
fn typing_a_keyword_in_the_search_box_makes_a_pill() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-pills");
    add_keyword(&mut h, kit, &alpha, "Sp Ready");
    h.app.views[kit].browser.home_view_mut().search_scope.keywords = true;
    h.idle(2);
    let hint = h.app.views[kit].browser.home_view().search_scope.hint();
    h.click(&hint, 0);
    h.frame(vec![egui::Event::Text("sp re".to_owned())]);
    h.idle(2);
    assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
    press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.idle(2);
    let browser = &h.app.views[kit].browser;
    assert_eq!(browser.home_view().keyword_terms, ["sp ready"]);
    assert_eq!(browser.home_view().filter, "");
    assert!(h.painted_contains("Sp Ready"), "the pill: {:?}", h.painted);
    press_key(&mut h, egui::Key::Backspace, egui::Modifiers::NONE);
    h.idle(2);
    assert!(h.app.views[kit].browser.home_view().keyword_terms.is_empty());
}

/// Tab makes a pill of a keyword typed out in full, exactly as it is
/// stored. The pick used to be inferred from the word changing, and a word
/// typed in full does not change, so Tab did nothing at all.
#[test]
fn tab_makes_a_pill_of_a_keyword_typed_in_full() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-exact");
    add_keyword(&mut h, kit, &alpha, "Sp Ready");
    h.app.views[kit].browser.home_view_mut().search_scope.keywords = true;
    h.idle(2);
    let hint = h.app.views[kit].browser.home_view().search_scope.hint();
    h.click(&hint, 0);
    h.frame(vec![egui::Event::Text("sp ready".to_owned())]);
    h.idle(2);
    assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
    press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.idle(2);
    let browser = &h.app.views[kit].browser;
    assert_eq!(browser.home_view().keyword_terms, ["sp ready"]);
    assert_eq!(browser.home_view().filter, "");
}

/// A pill picked with Tab after some free text leaves the caret at the end
/// of that text. It used to land at the keyword's length into the text, so
/// the next key went into the middle of a word.
#[test]
fn a_pill_picked_after_free_text_leaves_the_caret_at_the_end() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-caret");
    add_keyword(&mut h, kit, &alpha, "Sp Ready");
    h.app.views[kit].browser.home_view_mut().search_scope.keywords = true;
    h.idle(2);
    let hint = h.app.views[kit].browser.home_view().search_scope.hint();
    h.click(&hint, 0);
    h.frame(vec![egui::Event::Text("the quick brown sp re".to_owned())]);
    h.idle(2);
    assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
    press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.idle(2);
    assert_eq!(h.app.views[kit].browser.home_view().keyword_terms, ["sp ready"]);
    h.frame(vec![egui::Event::Text("x".to_owned())]);
    h.idle(2);
    assert_eq!(h.app.views[kit].browser.home_view().filter, "the quick brownx");
}

/// Once a Tab pick has made a pill, the next Tab leaves the search box.
/// Last frame's suggestion list used to linger, holding Tab in the box.
#[test]
fn tab_leaves_the_search_box_after_a_pick() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-tab-out");
    add_keyword(&mut h, kit, &alpha, "Sp Ready");
    h.app.views[kit].browser.home_view_mut().search_scope.keywords = true;
    h.idle(2);
    let hint = h.app.views[kit].browser.home_view().search_scope.hint();
    h.click(&hint, 0);
    h.frame(vec![egui::Event::Text("sp re".to_owned())]);
    h.idle(2);
    press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.idle(2);
    assert_eq!(h.app.views[kit].browser.home_view().keyword_terms, ["sp ready"]);
    let field = h.ctx.memory(|memory| memory.focused());
    assert!(field.is_some(), "the box keeps the keyboard after the pick");
    press_key(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.idle(2);
    assert_ne!(h.ctx.memory(|memory| memory.focused()), field, "the second Tab was swallowed");
}

/// Enter on a highlighted suggestion, and a click on one, make it a pill too. Both
/// land in a frame where the box has just given up the keyboard, so a gate on focus
/// alone drops them; only Tab, which keeps the focus, survived one.
#[test]
fn enter_or_a_click_on_a_suggestion_in_the_search_box_makes_a_pill() {
    let (_kit, mut h, kit, alpha, _beta) = keyword_kit("search-pick");
    add_keyword(&mut h, kit, &alpha, "Sp Ready");
    h.app.views[kit].browser.home_view_mut().search_scope.keywords = true;
    h.idle(2);
    let hint = h.app.views[kit].browser.home_view().search_scope.hint();
    let type_word = |h: &mut Harness| {
        h.click(&hint, 0);
        h.frame(vec![egui::Event::Text("sp re".to_owned())]);
        h.idle(2);
        assert!(h.painted_contains("Sp Ready"), "the suggestion: {:?}", h.painted);
    };

    type_word(&mut h);
    press_key(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
    press_key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    h.idle(2);
    let browser = &h.app.views[kit].browser;
    assert_eq!(browser.home_view().keyword_terms, ["sp ready"], "Enter on the highlighted suggestion");
    assert_eq!(browser.home_view().filter, "");

    h.app.views[kit].browser.home_view_mut().keyword_terms.clear();
    h.idle(2);
    type_word(&mut h);
    h.click("Sp Ready", 0);
    h.idle(2);
    let browser = &h.app.views[kit].browser;
    assert_eq!(browser.home_view().keyword_terms, ["sp ready"], "a click on the suggestion");
    assert_eq!(browser.home_view().filter, "");
}
