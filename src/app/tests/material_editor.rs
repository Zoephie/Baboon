use super::*;
use crate::app::model_preview::state::{ModelPreviewState, PreviewTab};
use crate::app::ui_kit::pane_grid::Side;
use crate::app::tests::typed_edits::press_key;
use blam_tags::{OpenTag, TagKey};

/// The preview page of the tag `key`, which is open.
fn page<'a>(h: &'a Harness, key: &str) -> &'a PreviewTab {
    preview_page(h, key).expect("the tag's preview page")
}

/// Which load of `key`'s page is on show: another one after every load.
fn shown_load(h: &Harness, key: &str) -> u64 {
    page(h, key).shown().expect("the preview is loaded").world.id.get()
}

/// The states `key`'s page draws ahead of their documents: what an open
/// picker would write.
fn drafts<'a>(h: &'a Harness, key: &str) -> &'a [(TagKey, OpenTag)] {
    page(h, key).changes.drafts()
}

/// The Material Editor always shows a shader Simplified, with no tabs to
/// change it, and leaves the shader pages' choice (Classic, here) alone.
#[test]
fn the_material_editor_is_always_simplified() {
    let mut h = Harness::new();
    h.app.model.prefs.shader_grid_classic = true;
    let kit = crate::app::loose_fixture::LooseKit::new("material_editor_simplified", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.write_mcc("shaders\\smoke", "shader", |_| {});
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, "objects\\smoke.render_model");
    let shader = kit.key("shaders\\smoke.shader");
    show_object_page(&mut h, &model, ModelPreviewState::loaded_with_shaders_for_test(&model, &[(b"rmsh", "shaders\\smoke")]));
    h.idle(4);
    h.pick_setup_tab("materials");
    h.click("None", 0);
    h.idle(4);
    let smoke = h.painted_rects.iter().filter(|(text, _)| text.trim() == "smoke").map(|(_, rect)| *rect).next_back().unwrap();
    h.click_at(smoke.center());
    frames_until(&mut h, "the shader to open", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
    h.idle(4);
    assert!(!h.painted_contains("Default Value"), "no Default column: {:?}", h.painted);
    assert!(!h.painted_contains("Override Value"), "no column header: {:?}", h.painted);
    assert!(!h.painted.iter().any(|text| text.trim() == "Classic"), "no view tabs: {:?}", h.painted);
    assert!(h.app.model.prefs.shader_grid_classic, "the shader pages keep Classic");
}

/// Clicking the sidebar's strip shows that tab's cards alone; its top
/// button folds the sidebar away, and clicking a tab while folded opens it.
#[test]
fn clicking_the_sidebars_strip_changes_folds_and_opens_it() {
    let mut h = Harness::new();
    let (_kit, model) = switch_card(&mut h, "sidebar_strip", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke")]);
    let id = h.app.model.kits[h.app.model.active].id;
    h.idle(4);
    let shows = |h: &Harness, card: &str| h.painted.iter().any(|text| text.trim() == card);
    let folded = |h: &Harness| crate::app::model_preview::setup_folded(&h.app.views[id].caches.model_previews[&model].object, Side::Right);
    h.click_rail("Object");
    assert!(shows(&h, "Permutations") && !shows(&h, "Materials"), "{:?}", h.painted);
    h.click_rail("Materials");
    assert!(shows(&h, "Materials") && !shows(&h, "Permutations"), "{:?}", h.painted);
    h.click_rail("Hide the sidebar");
    assert!(folded(&h) && !shows(&h, "Materials"), "{:?}", h.painted);
    // Folded, a tab slides out over the view, and the side stays folded.
    h.click_rail("Object");
    h.idle(30);
    assert!(folded(&h) && shows(&h, "Permutations"), "{:?}", h.painted);
    // The fold button opens the side for good, on the tab that was out.
    h.click_rail("Show the sidebar");
    h.idle(30);
    assert!(!folded(&h) && shows(&h, "Permutations") && !shows(&h, "Materials"), "{:?}", h.painted);
}

/// A setup tab dragged to the viewport's left edge gets a side of its own
/// there, beside the one it left, both showing at once; the saved width
/// stays the right side's. A shader picked there widens the left side, and
/// folding it away lets the shader go. Reset layout puts the tab back.
#[test]
fn a_setup_tab_drags_to_a_left_side_and_back() {
    let mut h = Harness::new();
    let (_kit, model) = switch_card(&mut h, "setup_left_side", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke")]);
    h.app.model.prefs.viewport.setup_width = crate::app::model_preview::DEFAULT_MODEL_SETUP_WIDTH;
    let id = h.app.model.kits[h.app.model.active].id;
    h.idle(4);
    let title = |h: &Harness, card: &str| h.painted_rects.iter().find(|(text, _)| text.trim() == card).map(|(_, rect)| *rect);
    let tab = |h: &Harness, tip: &str| {
        let id = crate::app::ui_kit::dock::rail_button_id(tip);
        h.ctx.data(|data| data.get_temp::<egui::Rect>(id)).unwrap_or_else(|| panic!("no {tip:?} on the strip")).center()
    };
    let editing = |h: &Harness| h.app.views[id].caches.model_previews[&model].object.material_editor.is_some();
    assert!(title(&h, "Permutations").is_none(), "Materials' pane shows it alone");
    let viewport = h.painted_rects.iter().find(|(text, _)| text.trim() == "Refresh Model").map(|(_, rect)| *rect).expect("the header");

    let from = tab(&h, "Materials");
    let width = h.app.model.prefs.viewport.setup_width;
    // The viewport's left edge: past the folders beside the page.
    let left = h.painted_rects.iter().find(|(text, _)| text.trim() == "Animation Player").map(|(_, rect)| rect.left()).expect("the player");
    h.drag(from, egui::vec2(left + 20.0 - from.x, 300.0));
    let (materials, permutations) = (title(&h, "Materials").expect("on the left"), title(&h, "Permutations").expect("on the right"));
    assert!(materials.right() < permutations.left(), "{materials:?} left of {permutations:?}");
    assert!(materials.left() < viewport.left(), "{materials:?} left of the viewport");
    assert!(editing(&h), "still open");
    assert_eq!(h.app.model.prefs.viewport.setup_width, width, "the right side's width is kept");

    // Folding the right side leaves the left as it is, and its own folds it.
    let folded = |h: &Harness, side| crate::app::model_preview::setup_folded(&h.app.views[id].caches.model_previews[&model].object, side);
    // Its strip's own top button, level with its card's title: both sides'
    // have the same name.
    h.click_at(egui::pos2(tab(&h, "Materials").x, materials.center().y - 2.0));
    // Once it has slid shut.
    h.idle(30);
    assert!(folded(&h, Side::Left) && !folded(&h, Side::Right));
    assert!(!editing(&h), "put away with its side");
    // Its fold button opens it again (a tab on its strip would only slide
    // out over the view).
    h.click_at(egui::pos2(tab(&h, "Materials").x, materials.center().y - 2.0));
    h.idle(30);
    assert!(!folded(&h, Side::Left) && editing(&h), "opened again");

    let at = tab(&h, "Materials");
    h.frame(vec![pointer_at(at)]);
    for pressed in [true, false] {
        h.frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE }]);
    }
    h.idle(4);
    h.click("Reset layout", 0);
    h.idle(4);
    assert!(title(&h, "Permutations").is_some() && title(&h, "Materials").is_none(), "one pane again: {:?}", h.painted);
}

/// The Material Editor is the sidebar's Materials card, on a tab of its
/// own after Permutations', closed at first. Shown, it shows its dropdown
/// alone, on "None", holding nothing; a material picked, it opens that
/// shader as a document of its own, with no tab, held for the preview, and
/// draws it; another tab shown, it lets go of it.
#[test]
fn the_materials_card_holds_the_shader_it_shows_and_lets_it_go() {
    let mut h = Harness::new();
    let kit = crate::app::loose_fixture::LooseKit::new("material_editor_pane", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.write_mcc("shaders\\smoke", "shader", |_| {});
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, "objects\\smoke.render_model");
    let shader = kit.key("shaders\\smoke.shader");
    show_object_page(&mut h, &model, ModelPreviewState::loaded_with_shaders_for_test(&model, &[(b"rmsh", "shaders\\smoke")]));
    h.idle(4);
    let rect = |h: &Harness, needle: &str| {
        h.painted_rects.iter().find(|(text, _)| text.trim() == needle).map(|(_, rect)| *rect)
    };
    assert!(rect(&h, "Permutations").is_some(), "Permutations' tab first");
    assert!(rect(&h, "Materials").is_none(), "Materials on a tab of its own: {:?}", h.painted);
    assert!(page(&h, &model).object.material_editor.is_none(), "closed at first");

    h.pick_setup_tab("materials");
    assert!(rect(&h, "Materials").is_some(), "the Materials card");
    assert!(!h.painted_contains("Material Editor"), "no header button");
    assert!(page(&h, &model).object.material_editor.is_some(), "opened");
    assert!(h.painted.iter().any(|text| text.trim() == "None"), "on None: {:?}", h.painted);
    assert!(!h.app.model.kits[0].parsed_tags.contains_key(&shader), "None holds nothing");
    assert!(!h.painted_contains("Open"), "the dropdown alone: {:?}", h.painted);

    // Picked from the dropdown: "None" first, then the shader.
    h.click("None", 0);
    h.idle(4);
    let rows: Vec<&str> = h.painted.iter().map(|text| text.trim()).filter(|text| *text == "None" || *text == "smoke").collect();
    assert!(rows.windows(2).any(|pair| pair == ["None", "smoke"]), "None before the materials: {rows:?}");
    let smoke = h.painted_rects.iter().filter(|(text, _)| text.trim() == "smoke").map(|(_, rect)| *rect).next_back().unwrap();
    h.click_at(smoke.center());
    frames_until(&mut h, "the shader to open", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
    h.idle(4);
    let kit_state = &h.app.model.kits[0];
    assert!(!kit_state.open_tabs.contains(&shader), "no tab of its own");
    assert!(kit_state.held_documents[&shader].contains(&model), "held for the preview");

    // The pointer over the dropdown lights the material it shows; away
    // from it, nothing is lit.
    let hovered = |h: &Harness| {
        page(h, &model).object.material_editor.as_ref().and_then(|editor| editor.hovered.clone())
    };
    let dropdown = h.painted_rects.iter().find(|(text, _)| text.trim() == "smoke").map(|(_, rect)| rect.center()).unwrap();
    h.frame(vec![pointer_at(dropdown)]);
    h.idle(4);
    assert_eq!(hovered(&h).map(|key| key.path), Some("shaders\\smoke".to_owned()), "lit while over the dropdown");
    h.frame(vec![pointer_at(egui::pos2(5.0, 5.0))]);
    h.idle(4);
    assert_eq!(hovered(&h), None, "unlit away from it");

    // Another tab shown, its clean shader goes.
    h.pick_setup_tab("object");
    assert!(!h.app.model.kits[0].parsed_tags.contains_key(&shader), "let go");
    assert!(h.app.model.kits[0].held_documents.is_empty());

    // Shown again, it shows the shader it showed, not None.
    h.pick_setup_tab("materials");
    frames_until(&mut h, "the shader to open again", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
    h.idle(4);
    let selected = page(&h, &model).object.material_editor.as_ref().and_then(|editor| editor.selected.clone());
    assert_eq!(selected.map(|key| key.path), Some("shaders\\smoke".to_owned()), "as it was closed on");
}

/// On a sidebar narrower than a shader's grid, the Materials card draws
/// at the sidebar's width, its dropdown inside it, and never scrolls
/// sideways.
#[test]
fn the_materials_card_fits_a_narrow_sidebar() {
    let mut h = Harness::new();
    let kit = crate::app::loose_fixture::LooseKit::new("material_editor_narrow", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, "objects\\smoke.render_model");
    h.app.model.prefs.viewport.setup_width = crate::app::model_preview::state::MIN_MODEL_SETUP_WIDTH;
    let mut object = ModelPreviewState::loaded_with_shaders_for_test(&model, &[(b"rmsh", "shaders\\smoke")]);
    object.material_editor = Some(Default::default());
    show_object_page(&mut h, &model, object);
    h.idle(4);
    let header = h.painted_rects.iter().find(|(text, _)| text.trim() == "Materials").map(|(_, rect)| *rect).unwrap();
    let count = h
        .painted_rects
        .iter()
        .find(|(text, rect)| text.trim() == "(1)" && rect.top() > header.bottom())
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("the dropdown's count: {:?}", h.painted));
    // The sidebar's right edge: Permutations' own dropdown count is
    // inside it, as far right as a row reaches.
    let sidebar_right = h.screen.x - crate::app::model_preview::SETUP_PANEL_PADDING;
    assert!(count.right() < sidebar_right, "inside the sidebar: {count:?} {sidebar_right}");
}

/// Press the Materials card's action `which`: 0 Save, 1 Reset, 2 Save
/// All, 3 Reset All.
fn press_material_action(h: &mut Harness, which: usize) {
    let rects: [egui::Rect; 4] = h
        .ctx
        .data(|data| data.get_temp(crate::app::editor::material_actions_id()))
        .expect("the card's actions drawn");
    h.click_at(rects[which].center());
    h.idle(4);
}

/// A Materials card on the shaders `shaders`, its editor open on the
/// first, over a loose Halo 3 kit whose `objects\smoke` render model
/// names `shaders\smoke` in slot 0, with `shaders\smoke` and
/// `shaders\other` beside it; opened from its `opened` tag (the render
/// model itself, or the `.model` naming it).
fn switch_card(h: &mut Harness, name: &str, opened: &str, shaders: &[(&[u8; 4], &str)]) -> (crate::app::loose_fixture::LooseKit, String) {
    let rmsh = u32::from_be_bytes(*b"rmsh");
    let mode = u32::from_be_bytes(*b"mode");
    let kit = crate::app::loose_fixture::LooseKit::new(name, "halo3_mcc");
    kit.write_mcc("shaders\\smoke", "shader", |_| {});
    kit.write_mcc("shaders\\other", "shader", |_| {});
    kit.write_mcc("shaders\\held", "shader", |_| {});
    kit.write_mcc("objects\\smoke", "model", |tag| {
        tag.root_mut().field_mut("render model").unwrap()
            .set(blam_tags::TagFieldData::TagReference(blam_tags::TagReferenceData {
                group_tag_and_name: Some((mode, "objects\\smoke".to_owned())),
            }))
            .unwrap();
    });
    kit.write_mcc("objects\\smoke", "render_model", |tag| {
        let mut root = tag.root_mut();
        let mut materials = root.field_mut("materials").unwrap();
        let mut block = materials.as_block_mut().unwrap();
        block.add_element();
        block.element_mut(0).unwrap().field_mut("render method").unwrap()
            .set(blam_tags::TagFieldData::TagReference(blam_tags::TagReferenceData {
                group_tag_and_name: Some((rmsh, "shaders\\smoke".to_owned())),
            }))
            .unwrap();
    });
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, opened);
    // The synthetic mesh supplies the drawn materials. On the `.model` page
    // the editor also needs the root object's link to the render-model tag.
    let mut object = ModelPreviewState::loaded_with_shaders_for_test("objects\\smoke.render_model", shaders);
    if opened == "objects\\smoke.model" {
        use blam_sim::objects::object_definitions::ObjectDefinition;
        use std::sync::Arc;

        let tags = h.app.model.kits[h.app.model.active].source.as_ref().unwrap().tags.tags();
        let definition = tags.runtime::<ObjectDefinition>((b"hlmt", "objects\\smoke"), &()).expect("the fixture's model definition");
        let render_model = definition.model.clone().expect("the model names a render model");
        let shown = object.data.as_mut().unwrap().as_mut().unwrap();
        let loaded = Arc::make_mut(shown.object.as_mut().unwrap());
        let objects = Arc::make_mut(&mut loaded.objects);
        objects.objects[0].model = Some(0);
        objects.models = vec![render_model];
    }
    object.open_material_editor_for_test();
    h.app.model.prefs.viewport.setup_width = 760.0;
    h.screen = egui::vec2(SCREEN.x, 2400.0);
    show_object_page(h, &model, object);
    (kit, model)
}

/// Type `input` into the Materials card's shader reference, showing
/// `current`, and commit it.
fn type_shader_reference(h: &mut Harness, current: &str, input: &str) {
    let field = h.painted_rects.iter().find(|(text, _)| text.trim() == current).map(|(_, rect)| *rect).unwrap();
    h.click_at(field.center());
    press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
    h.frame(vec![egui::Event::Text(input.to_owned())]);
    press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
    h.idle(4);
}

/// The Materials card's shader reference is the render model's own
/// field, with no label or type caption and its own Open, under the
/// dropdown, its buttons in line with the dropdown row's; no header line
/// of group, version and endian shows over the shader. Switching it
/// rewrites the render model's slot, unsaved, as switching it in the
/// render model's tab would, and the editor waits to show the slot's new
/// material.
#[test]
fn switching_the_cards_shader_rewrites_the_render_models_slot() {
    let rmsh = u32::from_be_bytes(*b"rmsh");
    let mut h = Harness::new();
    h.app.model.prefs.expert_mode = true;
    let (kit, model) = switch_card(&mut h, "material_editor_switch", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke"), (b"rmsh", "shaders\\held")]);
    let shader = kit.key("shaders\\smoke.shader");
    frames_until(&mut h, "the shader and its reference", |h| {
        h.app.model.kits[0].parsed_tags.contains_key(&shader) && h.painted_contains("shaders\\smoke.shader")
    });
    h.idle(4);
    assert!(!h.painted_contains("Open in Tab"), "the field's own Open");
    let headers = h.painted_rects.iter().filter(|(text, _)| text.trim() == "Header group:").count();
    assert_eq!(headers, 1, "only the tab's: {:?}", h.painted);
    let field = h.painted_rects.iter().find(|(text, _)| text.trim() == "shaders\\smoke.shader").map(|(_, rect)| *rect).unwrap();
    let caption = h.painted_rects.iter().any(|(text, rect)| text.trim() == "tag reference" && (rect.center().y - field.center().y).abs() < 8.0);
    assert!(!caption, "no type caption on the row");
    // The dropdown row's four buttons line up with the reference row's.
    let actions: [egui::Rect; 4] = h.ctx.data(|data| data.get_temp(crate::app::editor::material_actions_id())).unwrap();
    let reference_right: f32 = h
        .ctx
        .data(|data| data.get_temp(crate::app::editor::material_actions_id().with("reference_row_right")))
        .unwrap();
    assert!((actions[3].right() - reference_right).abs() < 0.5, "aligned: {:?} {reference_right}", actions[3]);

    type_shader_reference(&mut h, "shaders\\smoke.shader", "shaders\\other.shader");
    let document = &h.app.model.kits[0].parsed_tags[&model];
    assert!(document.dirty.is_set(), "the render model has unsaved edits");
    let switched = document
        .tag()
        .root()
        .field("materials")
        .and_then(|field| field.as_block())
        .and_then(|block| block.element(0))
        .and_then(|element| element.read_tag_ref_with_group("render method"));
    assert_eq!(switched, Some((rmsh, "shaders\\other".to_owned())));
    // This test's model has no geometry to load again, so the editor keeps
    // waiting for the load that has the new material.
    let follow = page(&h, &model).object.material_editor.as_ref().and_then(|editor| editor.follow_slot);
    assert_eq!(follow.map(|(slot, _)| slot), Some(0), "shows slot 0's material once loaded");
}

/// Opened from its `.model`, the render model the switch rewrites is held
/// for the preview with no tab, as the shaders are, and it stays held while
/// it has unsaved edits.
#[test]
fn switching_a_models_shader_holds_its_render_model_without_a_tab() {
    let mut h = Harness::new();
    let (kit, model) = switch_card(&mut h, "material_editor_switch_hlmt", "objects\\smoke.model", &[(b"rmsh", "shaders\\smoke")]);
    let id = h.app.model.kits[0].id;
    let render_model = kit.key("objects\\smoke.render_model");
    frames_until(&mut h, "the render model's slot", |h| h.painted_contains("shaders\\smoke.shader"));
    h.idle(4);
    let kit_state = &h.app.model.kits[0];
    assert!(kit_state.held_documents[&render_model].contains(&model), "held for the preview");
    assert!(!kit_state.open_tabs.contains(&render_model), "no tab of its own");

    type_shader_reference(&mut h, "shaders\\smoke.shader", "shaders\\other.shader");
    assert!(h.app.model.kits[0].parsed_tags[&render_model].dirty.is_set(), "the render model has unsaved edits");
    assert!(!h.app.model.kits[0].parsed_tags[&model].dirty.is_set(), "the model itself is untouched");

    // Closed with the switch unsaved, the render model stays held.
    if let Some(tab) = h.app.views[id].caches.model_previews.get_mut(&model) {
        tab.object.material_editor = None;
    }
    h.idle(4);
    assert!(h.app.model.kits[0].held_documents.get(&render_model).is_some_and(|holders| holders.contains(&model)), "kept: it has unsaved edits");
}

/// A shader no slot of the render model names (a held object's) shows
/// its path, with an Open, not a field to switch.
#[test]
fn a_shader_the_render_model_doesnt_name_isnt_offered_to_switch() {
    let mut h = Harness::new();
    let (kit, _model) = switch_card(&mut h, "material_editor_unswitchable", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\held")]);
    let shader = kit.key("shaders\\held.shader");
    frames_until(&mut h, "the shader", |h| h.app.model.kits[0].parsed_tags.contains_key(&shader));
    h.idle(4);
    assert!(h.painted_contains("shaders\\held"), "its path: {:?}", h.painted);
    assert!(!h.painted_contains("shaders\\held.shader"), "not a field: {:?}", h.painted);
    assert!(h.painted.iter().any(|text| text.trim() == "Open"), "still opens in a tab");
}

/// Override a Simplified grid row at its default, as a user does: type
/// `input` into its value box (showing `shown`) and commit. Simplified
/// has no Override Default; an edit to an at-default row creates its value.
fn type_into_row(h: &mut Harness, label: &str, shown: &str, input: &str) {
    h.click_at(rightmost_on_row(h, label, shown));
    press_key(h, egui::Key::A, egui::Modifiers::COMMAND);
    h.frame(vec![egui::Event::Text(input.to_owned())]);
    press_key(h, egui::Key::Enter, egui::Modifiers::NONE);
    h.idle(4);
}

/// The centre of the rightmost `text` painted on `label`'s row.
fn rightmost_on_row(h: &Harness, label: &str, text: &str) -> egui::Pos2 {
    let row = h
        .painted_rects
        .iter()
        .find(|(painted, _)| painted.trim() == label)
        .map(|(_, rect)| rect.center().y)
        .unwrap_or_else(|| panic!("no {label:?} in {:?}", h.painted));
    // A text cut short to fit ends in an ellipsis: matched by what it
    // shows of `text`.
    let shows = |painted: &str| {
        let painted = painted.trim();
        painted == text || painted.strip_suffix('…').is_some_and(|start| !start.is_empty() && text.starts_with(start))
    };
    h.painted_rects
        .iter()
        .filter(|(painted, rect)| shows(painted) && (rect.center().y - row).abs() < 6.0)
        .map(|(_, rect)| rect.center())
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("no {text:?} on {label:?}'s row in {:?}", h.painted))
}

/// An edit made in the Material Editor's window lands in the shader's
/// document, as one made in its tab would: a Halo 4 material's default,
/// overridden from the window, is a parameter of the material, unsaved.
#[test]
fn an_edit_in_the_material_editor_lands_in_the_shaders_document() {
    let mut h = Harness::new();
    let Some((_kit, model, material_key)) =
        open_darth_material_editor(&mut h, "material_editor_edit", "Diffuse Intensity")
    else {
        return;
    };
    // The card is as tall as the shader's fields, scrolling with the
    // sidebar rather than in a box of its own: it ends just under its
    // last row, however much room the sidebar has.
    let top = h.painted_rects.iter().find(|(text, _)| text.trim() == "darth_shader").map(|(_, rect)| rect.top()).unwrap();
    let room = page(&h, &model).object.material_content_height.expect("measured");
    let sidebar = h.painted_rects.iter().find(|(text, _)| text.trim() == "Materials").map(|(_, rect)| rect.left()).unwrap() - 40.0;
    let last = h
        .painted_rects
        .iter()
        .filter(|(text, rect)| !text.trim().is_empty() && rect.top() > top && rect.bottom() <= top + room + 1.0 && rect.left() > sidebar)
        .map(|(_, rect)| rect.bottom())
        .fold(top, f32::max);
    assert!(top + room - last < 60.0, "ends under its last row: room {room}, last row {}", last - top);

    type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
    let document = &h.app.model.kits[0].parsed_tags[&material_key];
    assert!(document.dirty.is_set(), "the material has unsaved edits");
    let names = parameter_names(document.tag());
    assert!(names.contains(&"diffuse_intensity".to_owned()), "{names:?}");
    assert!(!h.app.model.kits[0].open_tabs.contains(&material_key), "still no tab");
}

/// The Halo 4 kit's `darth_shader.material`, in kit-relative form.
const DARTH_MATERIAL: &str = "objects\\multi\\darth_shader.material";
/// The material shader `darth_shader.material` is built on.
const DARTH_SHADER: &str = "shaders\\material_shaders\\materials\\srf_lambert.material_shader";

/// A loose Halo 4 kit named `name` holding copies of the Halo 4 editing
/// kit's `darth_shader.material` and its material shader; `None`, with a
/// skip message, without that kit.
fn darth_kit(name: &str) -> Option<crate::app::loose_fixture::LooseKit> {
    let kit_tags = std::path::PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
    if !kit_tags.join(DARTH_MATERIAL.replace('\\', "/")).exists() {
        eprintln!("skipping: set BLAM_TEST_H4EK");
        return None;
    }
    let kit = crate::app::loose_fixture::LooseKit::new(name, "halo4_mcc");
    copy_kit_tags(&kit, &kit_tags, &[DARTH_MATERIAL, DARTH_SHADER]);
    Some(kit)
}

/// Copy `tags` (kit-relative, with extensions) from the editing kit's
/// `kit_tags` folder into `kit`.
fn copy_kit_tags(kit: &crate::app::loose_fixture::LooseKit, kit_tags: &std::path::Path, tags: &[&str]) {
    for tag in tags {
        let to = kit.path(tag);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(kit_tags.join(tag.replace('\\', "/")), to).unwrap();
    }
}

/// A Halo 4 material's preview, with its Material Editor open on it, in a
/// loose kit holding the kit's `darth_shader.material`; `None` without the
/// kit.
fn material_editor_on_darth(h: &mut Harness, name: &str) -> Option<(crate::app::loose_fixture::LooseKit, String, String)> {
    open_darth_material_editor(h, name, "Color Tint")
}

/// [`material_editor_on_darth`], settled once `ready` is painted.
fn open_darth_material_editor(
    h: &mut Harness,
    name: &str,
    ready: &str,
) -> Option<(crate::app::loose_fixture::LooseKit, String, String)> {
    let material = DARTH_MATERIAL;
    let kit = darth_kit(name)?;
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, "objects\\smoke.render_model");
    let material_key = kit.key(material);
    let mut object = ModelPreviewState::loaded_with_shaders_for_test(&model, &[(b"mat ", "objects\\multi\\darth_shader")]);
    object.open_material_editor_for_test();
    // The page draws with the material, so its load read it: changes of the
    // material are the page's.
    let tags = h.app.model.kits[h.app.model.active].source.as_ref().unwrap().tags.tags();
    assert!(tags.exists((b"mat ", "objects\\multi\\darth_shader")), "the kit has the material");
    if let Some(Ok(loaded)) = object.data.as_mut() {
        loaded.reads.merge(&tags.finish());
    }
    // Room for the shader's grid at its own width, as the editor wants,
    // and for the whole card without scrolling the sidebar.
    h.app.model.prefs.viewport.setup_width = 760.0;
    h.screen = egui::vec2(SCREEN.x, 2400.0);
    show_object_page(h, &model, object);
    frames_until(h, "the material's grid", |h| h.painted_contains(ready));
    // The card's room follows what it drew.
    h.idle(4);
    Some((kit, model, material_key))
}

/// Where the Color Tint row's override swatch is: left of its override
/// cell's label, the row's second "color:", where the grid is wide enough
/// to label it; else right of its default cell, whose label is then the
/// row's only one (the override draws as a preview, with none).
fn color_tint_swatch(h: &Harness) -> egui::Pos2 {
    let row = h.painted_rects.iter().find(|(text, _)| text.trim() == "Color Tint").map(|(_, rect)| rect.center().y).unwrap();
    let mut cells: Vec<egui::Rect> = h
        .painted_rects
        .iter()
        .filter(|(text, rect)| text.trim().starts_with("color:") && (rect.center().y - row).abs() < 6.0)
        .map(|(_, rect)| *rect)
        .collect();
    cells.sort_by(|a, b| a.left().total_cmp(&b.left()));
    match cells[..] {
        // The swatch is left of its label: the override's in Classic,
        // and in Simplified (no Default column) the row's only one.
        [_, override_cell, ..] => egui::pos2(override_cell.left() - 14.0, row),
        [only] => egui::pos2(only.left() - 14.0, row),
        [] => panic!("no Color Tint cells in {:?}", h.painted),
    }
}

/// The card draws the shader with the shader's own definition docs: the
/// pane's are the previewed model's, whose structs the material's never
/// match, so its explanations went missing.
#[test]
fn the_material_editor_holds_the_shaders_own_docs() {
    let mut h = Harness::new();
    let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_docs") else { return };
    let docs = page(&h, &model).object.material_live.docs.get(&material).cloned().expect("the shader's docs were resolved");
    assert!(
        docs.all_entries().any(|entry| matches!(
            entry,
            crate::app::help::DefEntry::Field { clean_name, .. } if clean_name == "material shader"
        )),
        "the docs describe the material's own fields"
    );
}

/// A colour picker opened in the Material Editor draws what it picks in
/// the preview while it is dragged, writing nothing; Cancel draws the
/// material as it was.
#[test]
fn a_picker_opened_in_the_material_editor_previews_live_and_writes_nothing() {
    let mut h = Harness::new();
    let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_picker") else { return };
    h.click_at(color_tint_swatch(&h));
    frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
    assert!(drafts(&h, &model).is_empty(), "nothing picked yet");

    h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(1.0, 0.0, 0.0);
    frames_until(&mut h, "the draft to be drawn", |h| !drafts(h, &model).is_empty());
    let [(tag, draft)] = drafts(&h, &model) else { panic!("one draft, of the material") };
    assert_eq!(tag.name, blam_tags::TagName::new("objects\\multi\\darth_shader"));
    assert_ne!(
        draft.tag.write_to_bytes().unwrap(),
        h.app.model.kits[0].parsed_tags[&material].tag().write_to_bytes().unwrap(),
        "drawn with the picked colour"
    );
    assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "nothing written while dragging");

    h.click("Cancel", 0);
    frames_until(&mut h, "the material drawn as it was", |h| drafts(h, &model).is_empty());
    assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "cancelled: still nothing written");
}

/// A live picker's draft goes when another picker takes its place
/// before it could say so.
#[test]
fn a_live_pickers_draft_goes_when_another_picker_replaces_it() {
    let mut h = Harness::new();
    let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_replaced") else { return };
    h.click_at(color_tint_swatch(&h));
    frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
    h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(0.0, 0.0, 1.0);
    frames_until(&mut h, "the draft", |h| !drafts(h, &model).is_empty());

    let kit = h.app.model.kits[0].id;
    let other = MaterialColorPopup::new("Other", 1.0, 1.0, 1.0, 1.0).with_write(material, "material parameters[0]/color");
    h.app.dialogs.open(ColorPopupWindow { popup: Some(other), kit, opened_at: None, live: None });
    frames_until(&mut h, "the draft to go", |h| drafts(h, &model).is_empty());
}

/// A live picker's draft goes when its document's blocks change shape
/// while it is open: its path may name another element by then, and OK
/// would refuse it.
#[test]
fn a_live_pickers_draft_goes_when_its_documents_layout_moves() {
    let mut h = Harness::new();
    let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_layout") else { return };
    h.click_at(color_tint_swatch(&h));
    frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
    h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(0.2, 0.4, 0.6);
    frames_until(&mut h, "the draft", |h| !drafts(h, &model).is_empty());

    // A parameter added: the material's blocks change shape.
    add_shader_param_op(&mut h, &material, "added");
    frames_until(&mut h, "the draft to go", |h| drafts(h, &model).is_empty());
}

/// Override Diffuse Intensity in the Material Editor's window, as a user
/// would, and wait for it to land.
fn override_diffuse_intensity(h: &mut Harness, material: &str) {
    type_into_row(h, "Diffuse Intensity", "1.0", "0.5");
    frames_until(h, "the edit", |h| h.app.model.kits[0].parsed_tags[material].dirty.is_set());
}

/// Add the parameter `name` to the open `material`'s parameters, as the
/// grid's Add does, as its own undo step.
fn add_shader_param_op(h: &mut Harness, material: &str, name: &str) {
    let ops = crate::core::document::apply::DeferredOps {
        shader_param_ops: vec![crate::core::document::ops::ShaderParamOp {
            parameters_block_path: "material parameters".to_owned(),
            parameter_name: name.to_owned(),
            parameter_type: None,
            initial_fields: Vec::new(),
            animated_parameters: Vec::new(),
        }],
        ..Default::default()
    };
    h.app.apply_doc_ops(0, material, "Add", ops, crate::core::document::apply::UndoStep::Own);
}

fn parameter_names(tag: &TagFile) -> Vec<String> {
    tag.root()
        .field("material parameters")
        .and_then(|field| field.as_block())
        .map(|block| block.iter().map(|element| element.read_string_id("parameter name").unwrap_or_default()).collect())
        .unwrap_or_default()
}

/// A modified material is marked in the card's dropdown, and its Save
/// (the first icon right of the dropdown) writes its file; the preview,
/// which already draws it, is not loaded again.
#[test]
fn the_cards_save_writes_the_material_without_a_load() {
    let mut h = Harness::new();
    let Some((kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_save") else { return };
    override_diffuse_intensity(&mut h, &material);
    h.idle(4);
    assert!(h.painted.iter().any(|text| text.trim() == "● darth_shader"), "marked: {:?}", h.painted);
    assert!(!h.painted_contains("Modified ("), "no list at the foot");
    let before = shown_load(&h, &model);

    press_material_action(&mut h, 0);
    assert!(!h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "saved");
    let on_disk = TagFile::read(kit.path(DARTH_MATERIAL)).unwrap();
    assert!(parameter_names(&on_disk).contains(&"diffuse_intensity".to_owned()));
    assert!(page(&h, &model).object.job.is_none(), "no load for a save it already draws");
    assert_eq!(shown_load(&h, &model), before);
    assert!(h.painted.iter().any(|text| text.trim() == "darth_shader"), "no longer marked: {:?}", h.painted);
}

/// The card's Reset asks first, then discards: the material opens again
/// from its file.
#[test]
fn the_cards_reset_asks_then_puts_the_material_back() {
    let mut h = Harness::new();
    let Some((_kit, _model, material)) = material_editor_on_darth(&mut h, "material_editor_reset") else { return };
    override_diffuse_intensity(&mut h, &material);
    h.idle(4);
    press_material_action(&mut h, 1);
    assert!(h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "one click discards nothing");
    assert!(h.painted_contains("Discard the unsaved changes to darth_shader"), "{:?}", h.painted);
    assert!(!h.painted_contains("its tab"), "it has no tab");

    h.click("Discard", 0);
    frames_until(&mut h, "the material opened again", |h| {
        h.app.model.kits[0].parsed_tags.get(&material).is_some_and(|document| !document.dirty.is_set())
    });
    let document = &h.app.model.kits[0].parsed_tags[&material];
    assert!(!parameter_names(document.tag()).contains(&"diffuse_intensity".to_owned()), "back to its file");
}

/// Reset with the shader open in a tab too says that tab's edits go with
/// it, and leaves the tab open on the file.
#[test]
fn reset_with_the_shader_in_a_tab_warns_and_reloads_the_tab() {
    let mut h = Harness::new();
    let Some((_kit, _model, material)) = material_editor_on_darth(&mut h, "material_editor_reset_tab") else { return };
    // The path row's Open: the one on the row of the shader's path.
    h.click_at(rightmost_on_row(&h, "objects\\multi\\darth_shader", "Open"));
    frames_until(&mut h, "the shader's tab", |h| h.app.model.kits[0].open_tabs.contains(&material));
    // An edit, then back to the model, whose preview the editor is over.
    add_shader_param_op(&mut h, &material, "diffuse_intensity");
    let model = h.app.model.kits[0].open_tabs.iter().find(|key| key.ends_with("smoke.render_model")).unwrap().clone();
    h.app.kit_and_view(0).open_tag_pane(&model);
    h.app.kit_and_view(0).focus_pane(model);
    frames_until(&mut h, "the model's editor", |h| h.painted.iter().any(|text| text.trim() == "● darth_shader"));
    press_material_action(&mut h, 1);
    assert!(h.painted_contains("its tab"), "{:?}", h.painted);
    h.click("Discard", 0);
    frames_until(&mut h, "the tab's material read again", |h| {
        h.app.model.kits[0].parsed_tags.get(&material).is_some_and(|document| !document.dirty.is_set())
    });
    assert!(h.app.model.kits[0].open_tabs.contains(&material), "its tab stays");
}

/// A Halo 4 material's own tab edits it in the grid too: Override
/// Default there adds the parameter.
#[test]
fn a_halo_4_materials_own_tab_overrides_a_default() {
    let Some(kit) = darth_kit("material_tab_edit") else { return };
    let mut h = Harness::new();
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, DARTH_MATERIAL);
    frames_until(&mut h, "the material's grid", |h| h.painted_contains("Diffuse Intensity"));
    // The card's room follows what it drew.
    h.idle(4);
    type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
    frames_until(&mut h, "the edit", |h| h.app.model.kits[0].parsed_tags[&key].dirty.is_set());
    assert!(parameter_names(h.app.model.kits[0].parsed_tags[&key].tag()).contains(&"diffuse_intensity".to_owned()));
}

/// A material that can't be saved says why, in the window and on its
/// Save, which writes nothing.
#[test]
fn an_unsaveable_material_says_why_and_its_save_writes_nothing() {
    let mut h = Harness::new();
    let Some((kit, _model, material)) = material_editor_on_darth(&mut h, "material_editor_unsaveable") else { return };
    // As a big-endian (Xbox 360) tag is: the MCC writer has no round trip.
    let committed = h.app.model.kits[0].parsed_tags.get_mut(&material).unwrap().test_edit(|tag| tag.endian = blam_tags::Endian::Be);
    h.app.commit_documents(0, vec![(material.clone(), committed)]);
    // Drawn so, with the note above its grid, before the click.
    h.idle(4);
    override_diffuse_intensity(&mut h, &material);
    h.idle(4);
    assert!(h.painted_contains("Cannot be saved: Only little-endian MCC tags can be saved"), "{:?}", h.painted);
    let file = kit.path(DARTH_MATERIAL);
    let before = std::fs::read(&file).unwrap();
    press_material_action(&mut h, 0);
    press_material_action(&mut h, 2);
    h.idle(4);
    assert!(h.app.model.kits[0].parsed_tags[&material].dirty.is_set(), "still unsaved");
    assert_eq!(std::fs::read(&file).unwrap(), before, "nothing written");
}

/// OK on a live picker writes what it drew.
#[test]
fn ok_on_a_live_picker_writes_what_it_drew() {
    let mut h = Harness::new();
    let Some((_kit, model, material)) = material_editor_on_darth(&mut h, "material_editor_ok") else { return };
    h.click_at(color_tint_swatch(&h));
    frames_until(&mut h, "the colour picker", |h| h.app.dialogs.get::<ColorPopupWindow>().is_some());
    frames_until(&mut h, "the picker's OK", |h| h.painted.iter().any(|text| text == "OK"));
    assert!(drafts(&h, &model).is_empty(), "an unchanged picker shows no draft");
    h.app.dialogs.get_mut::<ColorPopupWindow>().unwrap().popup.as_mut().unwrap().pick_for_test(1.0, 0.5, 0.0);
    frames_until(&mut h, "the draft", |h| !drafts(h, &model).is_empty());
    let drafted = drafts(&h, &model)[0].1.tag.clone();
    let before = h.app.model.kits[0].parsed_tags[&material].tag().write_to_bytes().unwrap();
    frames_until(&mut h, "the picker's OK", |h| h.painted.iter().any(|text| text == "OK"));
    h.click("OK", 0);
    frames_until(&mut h, "the edit to land", |h| h.app.model.kits[0].parsed_tags[&material].dirty.is_set());
    let written = h.app.model.kits[0].parsed_tags[&material].tag().write_to_bytes().unwrap();
    assert_eq!(written, drafted.write_to_bytes().unwrap(), "OK wrote what the draft drew");
    assert_ne!(written, before, "the material changed");
    frames_until(&mut h, "the draft to go", |h| drafts(h, &model).is_empty());
}

/// An edit in the Material Editor does not load the model again: a
/// material's change is that material's alone.
#[test]
fn an_edit_in_the_material_editor_loads_no_model() {
    let mut h = Harness::new();
    let Some((_kit, model, material_key)) =
        open_darth_material_editor(&mut h, "material_editor_live", "Diffuse Intensity")
    else {
        return;
    };
    let before = shown_load(&h, &model);
    type_into_row(&mut h, "Diffuse Intensity", "1.0", "0.5");
    assert!(h.app.model.kits[0].parsed_tags[&material_key].dirty.is_set(), "the edit landed");
    h.idle(4);
    assert!(page(&h, &model).object.job.is_none(), "no load of the model");
    assert_eq!(shown_load(&h, &model), before);
}

/// A Model Preview showing a saved layout keeps that layout's right-side
/// width when another tab's resizing changes the shared width, and leaves
/// the shared width alone; control: on Standard it follows the shared one.
#[test]
fn a_saved_layout_keeps_its_own_right_width() {
    let mut h = Harness::new();
    let kit = crate::app::loose_fixture::LooseKit::new("model_layout_width", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.install(&mut h.app);
    let model = kit.open(&mut h.app, "objects\\smoke.render_model");
    let id = h.app.model.kits[h.app.model.active].id;
    h.app.model.prefs.viewport.setup_width = crate::app::model_preview::DEFAULT_MODEL_SETUP_WIDTH;
    let state = crate::app::model_preview::state::ModelPreviewState::loaded_with_shaders_for_test(&model, &[(b"rmsh", "shaders\\smoke")]);
    show_object_page(&mut h, &model, state);
    h.idle(4);
    let right = |h: &Harness| h.app.views[id].caches.model_previews[&model].object.sidebar.grid.width(Side::Right);
    let shared = h.app.model.prefs.viewport.setup_width;
    let saved_width = right(&h);

    h.click("Standard", 0);
    h.click("Save as New Layout\u{2026}", 0);
    h.frame(vec![egui::Event::Text("Mine".to_owned())]);
    h.click("Save", 0);
    h.idle(4);
    // Another tab widened the shared width.
    h.app.model.prefs.viewport.setup_width = shared + 60.0;
    h.idle(4);
    assert_eq!(right(&h), saved_width, "the layout's own width");
    assert_eq!(h.app.model.prefs.viewport.setup_width, shared + 60.0, "the shared width left alone");
    assert!(h.painted.iter().any(|text| text.trim() == "Mine"), "unchanged: {:?}", h.painted);

    h.click("Mine", 0);
    h.click("Standard", 0);
    h.idle(4);
    assert_eq!(right(&h), shared + 60.0 + crate::app::ui_kit::dock::TAB_RAIL_WIDTH, "Standard follows the shared width");
}

/// Textured shading reads none of a Halo 3 model's shader tags, but the
/// Materials tab stays: it says to switch to Game Shaders, and its button
/// does, for the page and the shading new pages open with. With
/// `BLAM_TEST_H3EK` naming the kit's tags.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn the_materials_tab_offers_game_shaders_while_textured() {
    let root = crate::core::test_kits::kit_tags(GameId::Halo3);
    let folder = "objects/vehicles/warthog";
    if !root.join(folder).exists() {
        return crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &root.join(folder));
    }
    if super::shots::wgpu_render_state().is_none() {
        eprintln!("skip: no wgpu adapter");
        return;
    }
    let mut h = Harness::shooting();
    h.frame(Vec::new());
    let entries = super::shots::install_kit_subtree(&mut h, &root, GameId::Halo3, folder);
    let key = super::shots::open_model_page(&mut h, &entries, &format!("{folder}/warthog.model"));
    assert!(!page(&h, &key).object.game_shaders, "the page opens textured");
    h.pick_setup_tab("materials");
    assert!(h.painted.iter().any(|text| text == "Use Game Shaders"), "the tab offers Game Shaders: {:?}", h.painted);
    h.click("Use Game Shaders", 0);
    h.idle(4);
    assert!(page(&h, &key).object.game_shaders, "the button switches the page to Game Shaders");
    assert_eq!(h.app.model.prefs.viewport.shading, crate::app::model_preview::state::ModelShading::GameShaders);
}

/// The Windows menu lists a group's cards under the group's name, as its
/// tab is named, even with only one of them on the page.
#[test]
fn the_windows_menu_heads_a_groups_cards_with_its_name() {
    let mut h = Harness::new();
    let (_kit, _model) = switch_card(&mut h, "windows_groups", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke")]);
    h.idle(4);
    let count = |h: &Harness, text: &str| h.painted.iter().filter(|painted| *painted == text).count();
    let (objects, permutations) = (count(&h, "Object"), count(&h, "Permutations"));
    h.click("Windows", 0);
    h.idle(2);
    assert_eq!(count(&h, "Permutations"), permutations + 1, "its row: {:?}", h.painted);
    assert_eq!(count(&h, "Object"), objects + 1, "under the Object heading, though the render model has no Weapons: {:?}", h.painted);
}

/// The Model Preview's Windows menu has a checkbox per card the object
/// has: unticked, the card and its tab go; ticked again, both come back.
#[test]
fn the_windows_menu_hides_and_shows_a_card() {
    let mut h = Harness::new();
    let (_kit, model) = switch_card(&mut h, "windows_menu", "objects\\smoke.render_model", &[(b"rmsh", "shaders\\smoke")]);
    let id = h.app.model.kits[h.app.model.active].id;
    h.idle(4);
    let hidden = |h: &Harness| h.app.views[id].caches.model_previews[&model].object.sidebar.hidden.contains(&crate::app::model_preview::next::host::sidebar::CardId("materials"));
    assert!(!hidden(&h), "Materials shows at first");

    h.click("Windows", 0);
    h.idle(2);
    // The menu's row: drawn last, over the card's title.
    let row = h.painted.iter().filter(|text| *text == "Materials").count() - 1;
    h.click("Materials", row);
    h.idle(4);
    assert!(hidden(&h), "unticked, Materials is hidden");

    // The menu stays open for the next row; the hidden card's title is gone,
    // so its row is the one "Materials" left.
    if !h.painted.iter().any(|text| text == "Materials") {
        h.click("Windows", 0);
        h.idle(2);
    }
    // The menu's row: drawn last, over the card's title.
    let row = h.painted.iter().filter(|text| *text == "Materials").count() - 1;
    h.click("Materials", row);
    h.idle(4);
    assert!(!hidden(&h), "ticked again, Materials shows");
}
