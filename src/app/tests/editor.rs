use super::*;
use crate::core::document::apply::{DeferredOps, UndoStep};

// An open tag's pane hands its edits on every frame, an empty set included,
// because applying none is what ends the undo step that typing coalesces
// into. Were the empty frames skipped, every edit after the first would fold
// into one step that undo could only take back whole.

fn steps(h: &Harness, key: &str) -> usize {
    h.app.model.kits[h.app.model.active].parsed_tags[key].journal.stacks().0.len()
}

/// Set the shader's `material name`, as a pane hands over what its row
/// committed.
fn set_material_name(h: &mut Harness, key: &str, name: &str) {
    let ops = DeferredOps {
        pending: vec![PendingFieldEdit { path: "material name".to_owned(), input: name.to_owned() }],
        ..Default::default()
    };
    let applied = h.app.apply_doc_ops(h.app.model.active, key, "Edit", ops, UndoStep::Coalesce)
        .expect("the tag is open and can be edited");
    assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()), "{:?}", applied.status);
}

#[test]
fn a_drawn_frame_with_no_edits_ends_the_undo_step() {
    let mut h = Harness::new();
    let tag = fixture::synthetic_shader(1);
    let path = "shaders\\undo.shader";
    let mut entries = fixture::synthetic_entries(1, 1, 1);
    entries.push(fixture::document_entry(path, &tag));
    fixture::install_kit(&mut h.app, entries);
    let key = fixture::open_document(&mut h.app, path, tag);
    h.frame(Vec::new());

    // Two edits a frame apart, as typing makes them.
    set_material_name(&mut h, &key, "first");
    h.frame(Vec::new());
    set_material_name(&mut h, &key, "second");
    assert_eq!(steps(&h, &key), 2, "the frame between them ended the first");
}

/// The check can fail: with no frame drawn between them, the two edits are
/// one step.
#[test]
fn edits_with_no_frame_between_them_are_one_step() {
    let mut h = Harness::new();
    let tag = fixture::synthetic_shader(1);
    let path = "shaders\\undo.shader";
    let mut entries = fixture::synthetic_entries(1, 1, 1);
    entries.push(fixture::document_entry(path, &tag));
    fixture::install_kit(&mut h.app, entries);
    let key = fixture::open_document(&mut h.app, path, tag);
    h.frame(Vec::new());

    set_material_name(&mut h, &key, "first");
    set_material_name(&mut h, &key, "second");
    assert_eq!(steps(&h, &key), 1);
}

/// An open tag that nobody touches does not keep the window drawing. The
/// pane and the tile tree send a command every frame; applying one that
/// changed nothing used to ask for the next frame, which sent them again,
/// keeping a core busy for as long as any tag was open.
#[test]
fn an_open_tag_left_alone_lets_the_window_sleep() {
    let kit = LooseKit::new("idle-repaint", "haloce_mcc");
    kit.write_classic_ce("weapons\\rifle", "weapon");
    let mut app = app();
    kit.install(&mut app);
    let key = kit.open(&mut app, "weapons\\rifle.weapon");
    assert!(
        app.views[app.model.kits[0].id].tag_trees.home_tree().unwrap().tiles.iter().any(
            |(_, tile)| matches!(tile, egui_tiles::Tile::Pane(pane) if *pane == key)
        ),
        "the tag is laid out as a pane, so its frames send the commands"
    );

    // A worker whose answer comes in during one frame asks for the next
    // (`pace::answer`); one that keeps drawing asks in every frame.
    let longest = |app: &mut Baboon, draw: fn(&mut Baboon, &mut egui::Ui)| {
        (0..5).map(|_| repaint_delay_after(app, draw, |_| {})).max().unwrap_or_default()
    };
    let idle = longest(&mut app, Baboon::run_frame);
    assert!(
        idle > Duration::from_millis(100),
        "an idle open tag repaints every {idle:?}"
    );

    // The same measurements see a frame that did change something, and frames
    // that each do.
    fn change(app: &mut Baboon) {
        app.commands.send(crate::app::context::Command::Status(crate::app::status::Status::info("Changed")));
    }
    let always = longest(&mut app, |app, ui| {
        change(app);
        app.run_frame(ui);
    });
    assert_eq!(always, Duration::ZERO, "a window that changes in every frame never sleeps");
    let changed = repaint_delay_after(&mut app, Baboon::run_frame, change);
    assert_eq!(changed, Duration::ZERO, "a change applied after drawing is drawn");
}

#[test]
fn ce_collision_material_type_dropdown_stays_open() {
    let kit = LooseKit::new("ce-collision-material-menu", "haloce_mcc");
    let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
    let source = kit.source();
    let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
    crate::core::document::apply::apply_block_ops(&mut tag, vec![BlockOp {
        path: "materials".to_owned(), kind: BlockEdit::Add,
    }], &mut Default::default());
    assert_eq!(tag.root().field("materials").unwrap().as_block().unwrap().len(), 1);
    tag.write(&path).unwrap();
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
    h.idle(8);
    for _ in 0..15 {
        if h.painted.iter().any(|text| text == "material type") { break; }
        h.frame(vec![pointer_at(PANE_POINT), wheel(-200.0)]);
        h.idle(3);
    }
    h.idle(40); // Let wheel inertia finish before targeting a field.
    assert!(h.painted.iter().any(|text| text == "material type"), "material field not visible: {:?}", h.painted);
    let option = h.painted_rects.iter().rfind(|(text, _)| text.contains("dirt"))
        .expect("default material type is displayed").1.center();
    assert!(option.y > 200.0 && option.y < SCREEN.y - 50.0, "the material dropdown is in view: {option:?}");
    h.press_at(option, egui::PointerButton::Primary);
    for _ in 0..12 { h.frame(Vec::new()); }
    assert!(h.painted.iter().any(|text| text == "Search…"),
        "the material dropdown must remain open after its search gains focus: {:?}", h.painted);
    assert!(!h.app.model.kits[h.app.model.active].parsed_tags[&key].dirty.is_set(),
        "opening the dropdown does not modify the tag");
    h.frame(vec![egui::Event::Text("metal".to_owned())]);
    h.idle(4);
    assert!(h.painted.iter().any(|text| text == "metal (thin)"), "search filters the material options");
    click(&mut h, "metal (thin)", 0);
    h.idle(4);
    let tag = h.app.model.kits[h.app.model.active].parsed_tags[&key].tag();
    assert_eq!(
        tag.root().descend("materials[0]").unwrap().read_enum_option("material type").as_deref(),
        Some("metal (thin)")
    );
}

#[test]
fn block_entry_dropdown_focuses_search_in_full_editor() {
    let kit = LooseKit::new("block-search-focus", "haloce_mcc");
    let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
    let source = kit.source();
    let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
    for name in ["Alpha", "Bravo"] {
        crate::core::document::apply::add_block_element(&mut tag, "materials").unwrap();
        let index = if name == "Alpha" { 0 } else { 1 };
        crate::core::document::apply::apply_field_edit(&mut tag,
            &format!("materials[{index}]/name"), name).unwrap();
    }
    tag.write(&path).unwrap();
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
    h.idle(12);
    let jump = h.ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique((
        "block_index_jump_test", key.as_str(), "indirect damage material",
    )))).unwrap();
    h.press_at(jump.center(), egui::PointerButton::Primary);
    h.idle(30);
    let selector = h.painted_rects.iter().find(|(text, _)| text.contains("0.") && text.contains("Alpha"))
        .expect("the materials selector is visible").1.center();
    h.press_at(selector, egui::PointerButton::Primary);
    h.idle(8);
    assert!(h.painted.iter().any(|text| text == "Search Entries"));
    h.frame(vec![egui::Event::Text("Bravo".to_owned())]);
    h.idle(3);
    assert!(h.painted.iter().any(|text| text == "Bravo"),
        "the popup filters immediately: {:?}", h.painted);
}

#[test]
fn block_index_jump_scrolls_to_already_selected_and_other_entries() {
    for index in [0, 1] {
        let kit = LooseKit::new("block-index-jump", "haloce_mcc");
        let path = kit.write_classic_ce("objects/collision", "model_collision_geometry");
        let source = kit.source();
        let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
        for _ in 0..2 {
            crate::core::document::apply::add_block_element(&mut tag, "materials").unwrap();
        }
        for (path, value) in [
            ("materials[0]/name", "Alpha"), ("materials[1]/name", "Bravo"),
            ("indirect damage material", if index == 0 { "0" } else { "1" }),
        ] {
            crate::core::document::apply::apply_field_edit(&mut tag, path, value).unwrap();
        }
        tag.write(&path).unwrap();
        let mut h = Harness::new();
        kit.install(&mut h.app);
        let key = kit.open(&mut h.app, "objects/collision.model_collision_geometry");
        h.idle(12);
        let jump = h.ctx.data(|data| data.get_temp::<egui::Rect>(egui::Id::unique((
            "block_index_jump_test", key.as_str(), "indirect damage material",
        )))).expect("the index reference's Jump To button is visible");
        h.press_at(jump.center(), egui::PointerButton::Primary);
        h.idle(30);
        let expected = if index == 0 { "Alpha" } else { "Bravo" };
        assert!(h.painted_rects.iter().any(|(text, rect)| text == expected
            && rect.top() > 150.0 && rect.bottom() < SCREEN.y - 40.0),
            "Jump To must show material {index} without opening its dropdown: {:?}", h.painted);
    }
}

/// A block index's dropdown opens on a click, lists the target block's
/// elements, and picking one writes its index into the tag: a field of
/// the tag itself (a Halo CE collision model's `indirect damage
/// material`), and one inside a block element behind a `filt` field (a
/// Halo 3 scenario's effect scenery `type`).
#[test]
fn a_block_index_dropdown_picks_another_element() {
    for nested in [false, true] {
        block_index_pick(nested);
    }
}

/// [`a_block_index_dropdown_picks_another_element`]'s case.
fn block_index_pick(nested: bool) {
    let (game, rel, group, field) = if nested {
        ("halo3_mcc", "levels/docks", "scenario", "effect scenery[0]/type")
    } else {
        ("haloce_mcc", "objects/collision", "model_collision_geometry", "indirect damage material")
    };
    let kit = LooseKit::new("block-index-pick", game);
    let (block, names) = if nested {
        ("effect scenery palette", "effect scenery palette[{}]/name")
    } else {
        ("materials", "materials[{}]/name")
    };
    let edit = |tag: &mut blam_tags::TagFile| {
        for _ in 0..2 {
            crate::core::document::apply::add_block_element(tag, block).unwrap();
        }
        if nested {
            crate::core::document::apply::add_block_element(tag, "effect scenery").unwrap();
        }
        // Halo 3's palette names a tag.
        let named = |name: &str| if nested { format!("objects\\{name}.effect_scenery") } else { name.to_owned() };
        for (path, value) in [
            (names.replace("{}", "0"), named("Alpha")),
            (names.replace("{}", "1"), named("Bravo")),
            (field.to_owned(), "1".to_owned()),
        ] {
            crate::core::document::apply::apply_field_edit(tag, &path, &value)
                .unwrap_or_else(|error| panic!("{path}: {error}"));
        }
    };
    if nested {
        kit.write_mcc(rel, group, edit);
    } else {
        let path = kit.write_classic_ce(rel, group);
        let source = kit.source();
        let mut tag = read_entry(&source.source, &source.entries[0]).unwrap();
        edit(&mut tag);
        tag.write(&path).unwrap();
    }
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, &format!("{rel}.{group}"));
    h.idle(12);
    let value = |h: &Harness| {
        let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
        doc.tag().root().field_path(field).and_then(|field| field.value()).map(|value| format!("{value:?}"))
    };
    let before = value(&h);
    // The field's row: its label, and the dropdown showing Bravo beside it.
    let label = field.rsplit('/').next().unwrap();
    let mut button = None;
    for _ in 0..200 {
        let row = h.painted_rects.iter().find(|(text, rect)| text == label && rect.top() > 200.0 && rect.bottom() < SCREEN.y - 80.0);
        button = row.and_then(|(_, row)| {
            h.painted_rects
                .iter()
                .find(|(text, rect)| text.contains("Bravo") && (rect.center().y - row.center().y).abs() < 6.0)
                .map(|(_, rect)| *rect)
        });
        if button.is_some() {
            break;
        }
        h.frame(vec![pointer_at(PANE_POINT), wheel(-200.0)]);
        h.idle(2);
    }
    button.unwrap_or_else(|| panic!("nested {nested}: the dropdown shows Bravo: {:?}", h.painted));
    // Where it comes to rest once the scroll has eased out.
    h.idle(60);
    let row = h.painted_rects.iter().find(|(text, _)| text == label).map(|(_, rect)| *rect).unwrap();
    let button = h
        .painted_rects
        .iter()
        .find(|(text, rect)| text.contains("Bravo") && (rect.center().y - row.center().y).abs() < 6.0)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("nested {nested}: the dropdown shows Bravo at rest: {:?}", h.painted));
    assert_eq!(before.as_deref(), Some("ShortBlockIndex(1)"));
    h.press_at(button.center(), egui::PointerButton::Primary);
    // Held open as the pointer moves down over it.
    for step in 1..=6 {
        h.frame(vec![pointer_at(button.center() + egui::vec2(0.0, 6.0 * step as f32))]);
    }
    let search = h
        .painted_rects
        .iter()
        .find(|(text, _)| text == "Search Entries")
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("nested {nested}: the dropdown opened: {:?}", h.painted));
    let row = h
        .painted_rects
        .iter()
        .filter(|(text, rect)| text.contains("Alpha") && rect.top() > search.bottom())
        .map(|(_, rect)| *rect)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("nested {nested}: the dropdown lists Alpha: {:?}", h.painted));
    h.press_at(row.center(), egui::PointerButton::Primary);
    h.idle(4);
    assert_eq!(value(&h).as_deref(), Some("ShortBlockIndex(0)"), "nested {nested}: picking Alpha writes its index");
}

/// Rows out of view are not built, and what shows is what drawing every
/// row shows, scrolled anywhere. Painted text alone can't tell: egui
/// skips painting text out of view by itself, so rows built are counted.
#[test]
fn rows_out_of_view_are_skipped_and_nothing_in_view_changes() {
    use crate::app::editor::{FIELD_ROWS_BUILT, ROW_CULLING_OFF};
    let kit = LooseKit::new("row-culling", "haloce_mcc");
    kit.write_classic_ce("weapons\\b", "weapon");
    let run = |culling: bool| {
        ROW_CULLING_OFF.with(|off| off.set(!culling));
        let mut h = Harness::new();
        kit.install(&mut h.app);
        kit.open(&mut h.app, "weapons\\b.weapon");
        h.idle(8);
        let mut views = Vec::new();
        let mut built = Vec::new();
        for _ in 0..6 {
            FIELD_ROWS_BUILT.with(|rows| rows.set(0));
            h.frame(vec![pointer_at(PANE_POINT), wheel(-600.0)]);
            h.idle(2);
            FIELD_ROWS_BUILT.with(|rows| rows.set(0));
            h.frame(Vec::new());
            built.push(FIELD_ROWS_BUILT.with(std::cell::Cell::get));
            // What the field area shows: below the pane's tabs and header,
            // above its bottom edge. Rows scrolled above or below it are
            // laid out without culling but clipped, so not seen.
            let mut shown: Vec<String> = h
                .painted_rects
                .iter()
                .filter(|(_, rect)| rect.top() > 200.0 && rect.bottom() < SCREEN.y * 0.8)
                .map(|(text, rect)| format!("{text}@{:.0},{:.0}", rect.left(), rect.top()))
                .collect();
            shown.sort();
            views.push(shown);
        }
        ROW_CULLING_OFF.with(|off| off.set(false));
        (views, built)
    };
    let (culled, culled_built) = run(true);
    let (all, all_built) = run(false);
    assert_eq!(culled, all, "the same rows show at every scroll position");
    for (culled, all) in culled_built.iter().zip(&all_built) {
        assert!(culled * 2 < *all, "built {culled} rows of {all}");
    }
}

/// While Find filters the fields, rows out of view are still skipped, and
/// what shows is what drawing every row shows, scrolled anywhere: the
/// heights are measured under the filter applied.
#[test]
fn rows_out_of_view_are_skipped_while_find_filters() {
    use crate::app::editor::{FIELD_ROWS_BUILT, ROW_CULLING_OFF};
    let kit = LooseKit::new("row-culling-filter", "haloce_mcc");
    kit.write_classic_ce("weapons\\b", "weapon");
    let run = |culling: bool| {
        ROW_CULLING_OFF.with(|off| off.set(!culling));
        let mut h = Harness::new();
        kit.install(&mut h.app);
        kit.open(&mut h.app, "weapons\\b.weapon");
        h.idle(8);
        h.app.open_find();
        h.idle(2);
        // A letter most field names hold, so the filter leaves many rows.
        h.frame(vec![egui::Event::Text("e".to_owned())]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.search.find.busy() || h.app.search.find.occurrences.is_empty() {
            assert!(std::time::Instant::now() < deadline, "Find never settled");
            h.frame(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.app.search.find.filter_results = true;
        h.idle(8);
        let mut views = Vec::new();
        let mut built = Vec::new();
        for _ in 0..6 {
            FIELD_ROWS_BUILT.with(|rows| rows.set(0));
            h.frame(vec![pointer_at(PANE_POINT), wheel(-600.0)]);
            h.idle(2);
            FIELD_ROWS_BUILT.with(|rows| rows.set(0));
            h.frame(Vec::new());
            built.push(FIELD_ROWS_BUILT.with(std::cell::Cell::get));
            let mut shown: Vec<String> = h
                .painted_rects
                .iter()
                .filter(|(_, rect)| rect.top() > 200.0 && rect.bottom() < SCREEN.y * 0.8)
                .map(|(text, rect)| format!("{text}@{:.0},{:.0}", rect.left(), rect.top()))
                .collect();
            shown.sort();
            views.push(shown);
        }
        ROW_CULLING_OFF.with(|off| off.set(false));
        (views, built)
    };
    let (culled, culled_built) = run(true);
    let (all, all_built) = run(false);
    assert_eq!(culled, all, "the same rows show at every scroll position");
    // Most of this weapon's rows match "e", and a screenful of them is over
    // half the tag (73-78 of 129 built): culled is a quarter fewer at least,
    // where a pane that never culled builds all 129.
    for (culled, all) in culled_built.iter().zip(&all_built) {
        assert!(culled * 4 < all * 3, "built {culled} rows of {all}");
    }
}

/// A pasted reference is written `path.extension`, and in a Halo CE kit
/// `.shader` is `shdr`: the paste must not take another game's `shader`.
#[test]
fn a_pasted_reference_takes_its_group_from_the_kits_game() {
    let kit = LooseKit::new("tsv-reference", "haloce_mcc");
    kit.write_classic_ce("weapons\\b", "weapon");
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, "weapons\\b.weapon");
    h.idle(2);
    let active = h.app.model.active;
    let block = "item/object/attachments";
    let committed = h.app.model.kits[active]
        .parsed_tags
        .get_mut(&key)
        .unwrap()
        .test_edit(|tag| {
            crate::core::document::apply::add_block_element(tag, block).unwrap();
        });
    h.app.commit_documents(active, vec![(key.clone(), committed)]);
    h.app.dialogs.open(TsvPasteState {
        kit: h.app.model.kits[active].id,
        tag_key: key.clone(),
        block_path: block.to_owned(),
        block_label: "attachments".to_owned(),
        element_count: 1,
        text: "type\neffects\\glow.shader\n".to_owned(),
        status: None,
        opened_at: None,
    });
    h.app.apply_tsv_paste();
    let doc = &h.app.model.kits[active].parsed_tags[&key];
    let value = doc
        .tag()
        .root()
        .field_path(&format!("{block}[0]/type"))
        .and_then(|field| field.value());
    let Some(TagFieldData::TagReference(reference)) = value else {
        panic!("no reference at {block}[0]/type: {value:?}");
    };
    assert_eq!(
        reference.group_tag_and_name,
        Some((u32::from_be_bytes(*b"shdr"), r"effects\glow".to_owned()))
    );
}

/// Reach's `multiplayer\globals.multiplayer_object_type_list` has four
/// blocks of one struct (weapons, vehicles, grenades, equipment), each
/// element with an `object type` block-index dropdown. A click on each
/// opens that dropdown's popup, beside that button: not the first block's,
/// and not nothing once the first block's row has scrolled out of view.
/// The press takes focus, which turns row culling off for a frame, and the
/// weapons row drawn again took the vehicles row's id when ids came from
/// the label and its count in the parent.
#[test]
fn each_object_type_dropdown_opens_its_own_popup() {
    let display = "multiplayer\\globals.multiplayer_object_type_list";
    let path = crate::core::test_kits::hrek_tags().join("multiplayer/globals.multiplayer_object_type_list");
    if !path.is_file() {
        eprintln!("skipping: {} not present", path.display());
        return;
    }
    let mut h = Harness::new();
    let entry = TagEntry {
        key: fixture::entry_key(display),
        display_path: display.to_owned(),
        group_tag: u32::from_be_bytes(*b"motl"),
        group_name: Some("multiplayer_object_type_list".into()),
        location: TagEntryLocation::LooseFile(display.into()),
    };
    fixture::install_kit_for_game(&mut h.app, vec![entry], "haloreach_mcc");
    fixture::open_document(&mut h.app, display, blam_tags::TagFile::read(&path).unwrap());
    h.idle(20);

    // Each `object type` row in the field area (below the pane's header:
    // text scrolled under it is still in the shapes, clipped), top to
    // bottom, and the text its dropdown shows: the first painted text
    // right of the label.
    let buttons = |h: &Harness| -> Vec<egui::Rect> {
        let mut rows: Vec<egui::Rect> = h
            .painted_rects
            .iter()
            .filter(|(text, rect)| text == "object type" && rect.top() > 200.0 && rect.bottom() < SCREEN.y - 20.0)
            .map(|(_, rect)| *rect)
            .collect();
        rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
        rows.iter()
            .map(|label| {
                h.painted_rects
                    .iter()
                    .filter(|(_, rect)| (rect.center().y - label.center().y).abs() < 6.0 && rect.left() > label.right() + 10.0)
                    .map(|(_, rect)| *rect)
                    .min_by(|a, b| a.left().total_cmp(&b.left()))
                    .unwrap_or_else(|| panic!("no dropdown beside the row at {label:?}: {:?}", h.painted))
            })
            .collect()
    };
    // The open popup's rect: the visible foreground area holding its search.
    let popup = |h: &Harness| -> Option<egui::Rect> {
        let search = h.painted_rects.iter().find(|(text, _)| text == "Search Entries")?.1;
        h.ctx.memory(|memory| {
            let visible = memory.areas().visible_layer_ids();
            visible
                .iter()
                .filter(|layer| layer.order == egui::Order::Foreground)
                .filter_map(|layer| memory.area_rect(layer.id))
                .find(|rect| rect.contains(search.center()))
        })
    };
    let check = |h: &mut Harness, case: &str| {
        let shown = buttons(h);
        assert!(shown.len() >= 2, "{case}: object type rows on screen: {shown:?}");
        for (row, text) in shown.iter().enumerate() {
            egui::Popup::close_all(&h.ctx);
            h.idle(3);
            h.press_at(text.center(), egui::PointerButton::Primary);
            h.idle(6);
            let opened = popup(h).unwrap_or_else(|| panic!("{case}: row {row}'s dropdown at {text:?} opened nothing"));
            // Below the button, or flipped above it near the pane's bottom.
            let below = (opened.top() - text.bottom()).abs() < 16.0;
            let above = (opened.bottom() - text.top()).abs() < 16.0;
            assert!(
                below || above,
                "{case}: row {row}'s dropdown at {text:?} opened a popup at {opened:?}, not beside it"
            );
        }
        egui::Popup::close_all(&h.ctx);
        h.idle(3);
    };

    // All four in view, weapons first.
    assert_eq!(buttons(&h).len(), 4, "the four blocks' rows show at the top: {:?}", h.painted);
    check(&mut h, "all in view");
    // Scrolled until the weapons row is out of view.
    h.frame(vec![pointer_at(PANE_POINT), wheel(-300.0)]);
    h.idle(30);
    assert_eq!(buttons(&h).len(), 3, "the weapons row is out of view: {:?}", h.painted);
    check(&mut h, "weapons out of view");
    // At the bottom: vehicles' row under the header, grenades' and
    // equipment's in view.
    for _ in 0..3 {
        h.frame(vec![pointer_at(PANE_POINT), wheel(-300.0)]);
        h.idle(30);
    }
    assert_eq!(buttons(&h).len(), 2, "grenades and equipment show at the bottom: {:?}", h.painted);
    check(&mut h, "scrolled to the bottom");
}
