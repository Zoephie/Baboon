use super::*;
use crate::app::shell::frame::pane_header::navigate_folder_browser;
use crate::app::tests::typed_edits::CTRL;
use crate::app::tests::typed_edits::click_point;
use crate::app::tests::typed_edits::press_key;

// A kit's tag tabs: pressing in a pane focuses its tag, a middle-click closes
// a tab, and the tab menu's closes reach the right tabs. Each goes through a
// command sent while the tiles draw, so these drive whole frames.

const PATHS: [&str; 3] = [
    "folder_00\\sub_00\\tag_000.biped",
    "folder_00\\sub_00\\tag_001.biped",
    "folder_00\\sub_00\\tag_002.biped",
];

/// A kit with the three tags open in one tab group, `tag_002` showing.
pub(super) fn three_tabs() -> (Harness, Vec<String>) {
    let mut h = Harness::new();
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(1, 1, 3));
    let keys = PATHS
        .iter()
        .map(|path| fixture::open_document(&mut h.app, path, fixture::new_tag("biped")))
        .collect();
    idle(&mut h);
    (h, keys)
}

/// Slide onto the first painting of `text` and press and release `button`
/// on it, as [`Harness::click`] does with the primary button.
fn press(h: &mut Harness, text: &str, button: egui::PointerButton) {
    let target = h
        .painted_rects
        .iter()
        .find(|(painted, _)| painted == text)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", h.painted));
    press_at(h, target, button);
}

/// Press a tag tab, distinguishing its title from matching browser entries
/// using the native tab response bounds rather than browser indentation.
fn press_tab(h: &mut Harness, text: &str, button: egui::PointerButton) {
    let kit = h.app.model.kits[h.app.model.active].id;
    let tree = &h.app.views[kit].tag_tree;
    let tabs: Vec<_> = tree.tiles.iter().filter_map(|(id, tile)| {
        matches!(tile, egui_tiles::Tile::Pane(_))
            .then(|| h.ctx.read_response(id.egui_id(tree.id())).map(|response| response.rect)).flatten()
    }).collect();
    let target = h.painted_rects.iter()
        .find(|(painted, rect)| painted == text && tabs.iter().any(|tab| tab.contains(rect.center())))
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("no tab {text:?} is painted: {:?}", h.painted));
    press_at(h, target, button);
}

pub(super) fn press_at(h: &mut Harness, target: egui::Pos2, button: egui::PointerButton) {
    let from = target - egui::vec2(30.0, 30.0);
    for step in 1..=3 {
        h.frame(vec![egui::Event::PointerMoved(
            from + (target - from) * step as f32 / 3.0,
        )]);
    }
    for pressed in [true, false] {
        h.frame(vec![egui::Event::PointerButton {
            pos: target,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    idle(h);
}

/// The kit's open tabs, sorted: they are read off the tile tree, which does
/// not keep them in any order.
fn open_tabs(h: &Harness) -> Vec<String> {
    let mut tabs = h.app.model.kits[h.app.model.active].open_tabs.clone();
    tabs.sort();
    tabs
}

/// A press inside a pane makes its tag the one the file actions act on.
#[test]
fn a_press_in_a_pane_focuses_its_tag() {
    let (mut h, keys) = three_tabs();
    let active = h.app.model.active;
    h.app.model.kits[active].selected_key = Some(keys[0].clone());
    press(&mut h, "runtime object type", egui::PointerButton::Primary);
    assert_eq!(
        h.app.model.kits[active].selected_key.as_ref(),
        Some(&keys[2])
    );
}

/// Dirty indicators must not resize tabs or shift their neighbors.
#[test]
fn tab_geometry_stays_fixed_when_a_document_becomes_dirty_and_clean_again() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[h.app.model.active].id;
    let ids: Vec<_> = keys.iter().map(|key| h.app.views[kit].tag_tree.tiles.iter()
        .find_map(|(id, tile)| matches!(tile, egui_tiles::Tile::Pane(open) if open == key)
            .then(|| id.egui_id(crate::app::kits::tag_tree_id(kit)))).unwrap()).collect();
    let rects = |h: &Harness| ids.iter().map(|id| h.ctx.read_response(*id).expect("tab response").rect).collect::<Vec<_>>();
    let clean = rects(&h);
    for key in &keys {
        h.app.model.kits[h.app.model.active].parsed_tags.get_mut(key).unwrap().dirty.touch();
        idle(&mut h);
        assert_eq!(rects(&h), clean, "marking a tab dirty must not move its close button or neighboring tabs");
        h.app.model.kits[h.app.model.active].parsed_tags.get_mut(key).unwrap().dirty.clear();
        idle(&mut h);
        assert_eq!(rects(&h), clean, "clearing the dirty state must not resize tabs");
    }
}

#[test]
fn split_page_gaps_and_browser_edges_remain_resizable() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[0].id;
    h.app.views[kit].tag_tree = egui_tiles::Tree::new_horizontal(
        crate::app::kits::tag_tree_id(kit), keys[..2].to_vec());
    idle(&mut h);
    let page = |h: &Harness, key: &str| {
        let tree = &h.app.views[kit].tag_tree;
        tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(open) if open == key)
                .then(|| tree.tiles.rect(*id)).flatten()).unwrap()
    };
    let left = page(&h, &keys[0]);
    let right = page(&h, &keys[1]);
    assert!((right.left() - left.right() - 5.0).abs() < 0.1);
    let drag = |h: &mut Harness, from: egui::Pos2, to: egui::Pos2| {
        for _ in 0..3 { h.frame(vec![egui::Event::PointerMoved(from)]); }
        h.frame(vec![egui::Event::PointerButton {
            pos: from, button: egui::PointerButton::Primary, pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        for step in 1..=3 {
            h.frame(vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / 3.0))]);
        }
        h.frame(vec![egui::Event::PointerButton {
            pos: to, button: egui::PointerButton::Primary, pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        idle(h);
    };
    let divider = egui::pos2((left.right() + right.left()) * 0.5, left.center().y);
    drag(&mut h, divider, divider + egui::vec2(40.0, 0.0));
    assert!(page(&h, &keys[0]).width() > left.width() + 25.0);

    // The browser sits left of the pages with a 5 point gap, its edge in
    // the middle; dragging that edge moves the pages over.
    let before = page(&h, &keys[0]);
    let edge = egui::pos2(before.left() - 2.5, before.center().y);
    drag(&mut h, edge, edge + egui::vec2(40.0, 0.0));
    let after = page(&h, &keys[0]);
    assert!(after.left() > before.left() + 25.0, "the browser edge resizes alongside its scroll area");
}

#[test]
fn dirty_tag_tabs_are_amber_and_inactive_neighbors_have_dividers() {
    let (mut h, keys) = three_tabs();
    h.app.model.kits[0].parsed_tags.get_mut(&keys[0]).unwrap().dirty.touch();
    let mut output = None;
    for _ in 0..2 {
        output = Some(crate::app::run_ui_test(&h.ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            focused: true,
            ..Default::default()
        }, |ui| h.app.run_frame(ui)));
    }
    let kit = h.app.model.kits[0].id;
    let tree = &h.app.views[kit].tag_tree;
    let pane = tree.tiles.iter().find_map(|(id, tile)|
        matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[0]).then_some(*id)).unwrap();
    let tab = h.ctx.read_response(pane.egui_id(tree.id())).unwrap().rect;
    let amber = crate::app::browser::modified_text();
    let shapes = output.unwrap().shapes;
    assert!(shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Circle(circle) if circle.fill == amber && tab.contains(circle.center))), "dirty tabs have an amber dot");
    assert!(shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == amber.gamma_multiply(0.12) && tab.contains_rect(rect.rect))), "dirty tabs have an amber fill");
    assert!(shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::LineSegment { points, stroke } if stroke.color == grid_line()
            && (points[0].x - (tab.right() - 0.5)).abs() < 0.1
            && points[0].x == points[1].x && points[0].y > tab.top() && points[1].y < tab.bottom())),
        "neighboring inactive tabs have a visible divider");
}

#[test]
fn tag_content_keeps_the_shared_bottom_gutter() {
    let (mut h, keys) = three_tabs();
    let mut output = None;
    for _ in 0..2 {
        output = Some(crate::app::run_ui_test(&h.ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            focused: true,
            ..Default::default()
        }, |ui| h.app.run_frame(ui)));
    }
    let kit = h.app.model.kits[0].id;
    let tree = &h.app.views[kit].tag_tree;
    let page = tree.tiles.iter().find_map(|(id, tile)|
        matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2]).then(|| tree.tiles.rect(*id)).flatten()).unwrap();
    let clip = output.unwrap().shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().starts_with("OBJECT") => Some(shape.clip_rect),
        _ => None,
    }).expect("the actual field group was painted");
    let gutter = f32::from(crate::app::ui_kit::style::pane_content_margin().bottom);
    assert!((page.bottom() - clip.bottom() - gutter).abs() < 1.0,
        "scrolling content keeps the {gutter}px bottom gutter: clip={clip:?}, page={page:?}");
}

pub(super) fn home_group(h: &Harness) -> egui_tiles::TileId {
    let kit = h.app.model.kits[h.app.model.active].id;
    let pane = h.app.kit_tree.tiles.iter().find_map(|(id, tile)|
        matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)).unwrap();
    h.app.kit_tree.tiles.parent_of(pane).unwrap()
}
#[test]
fn regression_home_only_appears_in_the_primary_split() {
    let (mut h, _) = three_tabs();
    let left = h.app.model.kits[0].id;
    let right = h.app.add_kit();
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(1, 1, 4));
    fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_003.biped", fixture::new_tag("biped"));
    h.app.kit_tree = egui_tiles::Tree::new_horizontal(egui::Id::unique("home_split_regression"), vec![left, right]);
    idle(&mut h);
    let pane_id = |h: &Harness, kit| h.app.kit_tree.tiles.iter().find_map(|(id, tile)| {
        matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)
    }).unwrap();
    let left_pane = pane_id(&h, left);
    let right_pane = pane_id(&h, right);
    let left_group = h.app.kit_tree.tiles.parent_of(left_pane).unwrap();
    let right_group = h.app.kit_tree.tiles.parent_of(right_pane).unwrap();
    let left_rect = h.app.kit_tree.tiles.rect(left_group).unwrap();
    let right_rect = h.app.kit_tree.tiles.rect(right_group).unwrap();
    assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(left_group)).is_some());
    assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(right_group)).is_none(),
        "only the top-left Editing Kit split has a Home tab");
    click_point(&mut h, left_rect.min + egui::vec2(16.0, 13.0));
    idle(&mut h);
    assert!(h.painted.iter().any(|text| text == "tag_003.biped"),
        "opening Home on the left must keep the right-hand tag page visible");
    let right_tab = h.ctx.read_response(right_pane.egui_id(h.app.kit_tree.id())).unwrap().rect;
    assert!(right_tab.left() >= right_rect.left(), "the other split's kit tabs must not move into the left tab bar");
    assert_eq!(h.app.kit_tree.tiles.rect(left_group), Some(left_rect));
    assert_eq!(h.app.kit_tree.tiles.rect(right_group), Some(right_rect));
}

#[test]
fn home_tab_preserves_dirty_documents_and_split_layout_and_returns_to_the_kit() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[h.app.model.active].id;
    h.app.views[kit].tag_tree = egui_tiles::Tree::new_horizontal(crate::app::kits::tag_tree_id(kit), keys.clone());
    h.app.model.kits[0].parsed_tags.get_mut(&keys[0]).unwrap().dirty.touch();
    idle(&mut h);
    let layout = |h: &Harness| h.app.views[kit].tag_tree.tiles.iter().filter_map(|(id, tile)| {
        match tile { egui_tiles::Tile::Container(container) => Some((*id, container.children_vec())), _ => None }
    }).collect::<HashMap<_, _>>();
    let before = layout(&h);
    let root = h.app.views[kit].tag_tree.root();
    let home = h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).unwrap().rect.center();
    click_point(&mut h, home);
    idle(&mut h);
    assert!(h.app.shell.home_open);
    assert!(h.painted.iter().any(|text| text.contains("Open a tags folder")), "Home draws the welcome page");
    h.app.views[kit].terminal.open = true;
    idle(&mut h);
    assert!(h.painted.iter().any(|text| text == "Terminal"), "the terminal remains visible on Home");
    h.app.views[kit].terminal.open = false;
    idle(&mut h);
    assert_eq!(h.app.model.kits.len(), 1, "Home is not an extra empty editing kit");
    assert_eq!(open_tabs(&h), keys);
    assert!(h.app.model.kits[0].parsed_tags[&keys[0]].dirty.is_set());
    press_key(&mut h, egui::Key::W, egui::Modifiers::COMMAND);
    idle(&mut h);
    assert_eq!(open_tabs(&h), keys, "Ctrl+W on Home must not close the hidden tag");
    assert!(h.app.shell.home_open);
    let tab_id = h.app.kit_tree.tiles.iter().find_map(|(id, tile)| {
        matches!(tile, egui_tiles::Tile::Pane(id) if *id == kit).then_some(*id)
    }).unwrap().egui_id(h.app.kit_tree.id());
    let tab = h.ctx.read_response(tab_id).unwrap().rect.center();
    click_point(&mut h, tab);
    idle(&mut h);
    assert!(!h.app.shell.home_open);
    assert_eq!(h.app.views[kit].tag_tree.root(), root);
    assert_eq!(layout(&h), before);
    assert_eq!(open_tabs(&h), keys);
    assert!(h.app.model.kits[0].parsed_tags[&keys[0]].dirty.is_set());
}

#[test]
fn add_workspace_tab_follows_the_last_kit_and_opens_the_load_menu() {
    let mut h = Harness::new();
    memory_kit(&mut h);
    h.app.add_kit();
    memory_kit(&mut h);
    h.app.focus_kit(0);
    idle(&mut h);
    let output = crate::app::run_ui_test(&h.ctx, egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        focused: true,
        ..Default::default()
    }, |ui| h.app.run_frame(ui));
    let group = home_group(&h);
    let add = h.ctx.read_response(egui::Id::unique("workspace_add_tab").with(group)).unwrap().rect;
    let tree = &h.app.kit_tree;
    let last = match tree.tiles.get(group).unwrap() {
        egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs)) => *tabs.children.last().unwrap(),
        _ => panic!("expected tabs"),
    };
    let tab = h.ctx.read_response(last.egui_id(tree.id())).unwrap().rect;
    assert!((add.left() - tab.right()).abs() < 1.0, "Add follows the last kit, rather than the window edge");
    assert!((add.width() - 32.0).abs() < 1.0);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::LineSegment { points, stroke } if stroke.color == grid_line()
            && (points[0].x - (add.left() - 0.5)).abs() < 0.1
            && points[0].x == points[1].x && points[0].y > add.top() && points[1].y < add.bottom())),
        "the last inactive kit is separated from Add");
    click_point(&mut h, add.center());
    idle(&mut h);
    for label in ["Load Folder...", "Load Tag...", "Load Monolithic blob_index.dat...", "Recent"] {
        assert!(h.painted.iter().any(|text| text == label), "missing menu entry {label}");
    }
    assert_eq!(h.app.model.active, 0, "opening the menu alone does not activate another kit");
}

#[test]
fn loading_workspace_activates_its_kit_tab_instead_of_home() {
    for with_loaded_kit in [false, true] {
        let mut h = Harness::new();
        if with_loaded_kit { memory_kit(&mut h); }
        idle(&mut h);
        let group = home_group(&h);
        h.app.apply_app_action(AppAction::ShowHome { group }, &h.ctx.clone());
        assert!(!h.app.open_kit_for(std::path::Path::new("C:/test-loading-kit")));
        idle(&mut h);
        let output = crate::app::run_ui_test(&h.ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            focused: true,
            ..Default::default()
        }, |ui| h.app.run_frame(ui));
        let home = h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).unwrap().rect;
        let kit = h.app.model.active_kit_id();
        let tree = &h.app.kit_tree;
        let pane = tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id)).unwrap();
        let tab = h.ctx.read_response(pane.egui_id(tree.id())).unwrap().rect;
        let outlined = |rect: egui::Rect| output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Path(path) if path.points.len() > 10
                && path.points.iter().all(|point| rect.contains(*point))));
        assert!(!outlined(home), "Home must not look active while a kit is loading");
        assert!(tab.width() > 0.0 && outlined(tab), "the loading workspace tab must look active");
    }
}

#[test]
fn the_empty_workspace_has_only_the_icon_home_tab() {
    let mut h = Harness::new();
    idle(&mut h);
    assert!(h.ctx.read_response(egui::Id::unique("workspace_home_tab").with(home_group(&h))).is_some());
    assert!(!h.painted.iter().any(|text| text == "New workspace"));
    assert!(h.painted.iter().any(|text| text.contains("Open a tags folder")));
    assert_eq!(h.app.model.kits.len(), 1);
}

/// Clicking a tab also selects its tag for file actions such as Save As.
#[test]
fn clicking_a_tab_focuses_its_tag() {
    let (mut h, keys) = three_tabs();
    let active = h.app.model.active;
    h.app.model.kits[active].selected_key = Some(keys[2].clone());
    press_tab(&mut h, "tag_000.biped", egui::PointerButton::Primary);
    assert_eq!(
        h.app.model.kits[active].selected_key.as_ref(),
        Some(&keys[0])
    );
}

/// A middle-click on a tab closes it, and only it.
#[test]
fn a_middle_click_closes_a_tab() {
    let (mut h, keys) = three_tabs();
    assert_eq!(open_tabs(&h), keys);
    press_tab(&mut h, "tag_000.biped", egui::PointerButton::Middle);
    assert_eq!(open_tabs(&h), keys[1..]);
    assert_eq!(h.app.model.kits[h.app.model.active].selected_key, Some(keys[2].clone()));
}

#[test]
fn closing_an_active_tab_from_the_tab_bar_selects_its_neighbour() {
    for closing in 0..3 {
        let (mut h, keys) = three_tabs();
        let label = format!("tag_{closing:03}.biped");
        let active = h.app.model.active;
        h.app.kit_and_view(active).open_tag_pane(&keys[closing]);
        idle(&mut h);
        press_tab(&mut h, &label, egui::PointerButton::Middle);
        let expected = if closing == 0 { 1 } else { closing - 1 };
        let kit = &h.app.model.kits[h.app.model.active];
        assert!(!kit.open_tabs.contains(&keys[closing]), "tab {closing} did not close: {:?}", kit.open_tabs);
        assert_eq!(kit.selected_key, Some(keys[expected].clone()), "after closing tab {closing}; remaining {:?}", kit.open_tabs);
        assert_eq!(kit.current_pane, Some(keys[expected].clone()));
    }
}

#[test]
fn folder_browser_footer_and_tab_menu_follow_its_current_folder() {
    let mut h = Harness::new();
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 1));
    h.app.handle_browser_action(
        BrowserAction::OpenFolderBrowser {
            rel_path: PathBuf::new(),
            label: "Tags".into(),
            open_in_new_tab: true,
        },
        h.ctx.clone(),
    );
    idle(&mut h);
    let kit = h.app.model.active_kit_id();
    let key = h.app.model.kits[0].current_pane.clone().unwrap();
    let selected = crate::app::browser::folder_pane_key(Path::new("folder_00"));
    h.app.views[kit]
        .browser
        .folder_browsers
        .get_mut(&key)
        .unwrap()
        .selection
        .keys
        .insert(selected);
    idle(&mut h);
    let footers: Vec<_> = h
        .painted_rects
        .iter()
        .filter(|(text, _)| text == "2 items · 1 folder selected")
        .collect();
    assert_eq!(
        footers.len(),
        1,
        "the count appears only inside this browser"
    );
    assert!(
        footers[0].1.bottom() < h.screen.y - 20.0,
        "footer remains above global status"
    );
    let about_at = egui::pos2(footers[0].1.left() - 20.0, footers[0].1.center().y);
    press_at(&mut h, about_at, egui::PointerButton::Primary);
    idle(&mut h);
    let help = h
        .app
        .dialogs
        .get::<crate::app::help::HelpWindow>()
        .expect("footer About opens Help");
    assert_eq!(
        help.doc_section.as_deref(),
        Some(crate::app::help::FOLDER_BROWSER_HELP_SECTION)
    );
    h.app.dialogs.close::<crate::app::help::HelpWindow>();
    h.app.views[kit]
        .browser
        .folder_browsers
        .get_mut(&key)
        .unwrap()
        .filter = "folder_00".into();
    h.app.views[kit]
        .browser
        .folder_browsers
        .get_mut(&key)
        .unwrap()
        .search_scope
        .folders = true;
    // The search answers from a worker.
    for _ in 0..400 {
        idle(&mut h);
        if !h.app.views[kit].browser.folder_browsers[&key].filter_cache.is_searching() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    idle(&mut h);
    assert!(
        h.painted
            .iter()
            .any(|text| text.starts_with("2 results · ")),
        "a search counts its results: {:?}",
        h.painted
    );
    let pane = h.app.views[kit]
        .browser
        .folder_browsers
        .get_mut(&key)
        .unwrap();
    navigate_folder_browser(pane, PathBuf::from("folder_01/sub_00"), "sub_00".into());
    h.app.views[kit].navigation_hidden = true;
    idle(&mut h);
    press_tab(&mut h, "sub_00", egui::PointerButton::Secondary);
    for label in [
        "Reveal in Browser",
        crate::app::browser::actions::folder_opener_label(),
        "Close All",
        "Close All Other Tabs",
    ] {
        assert!(
            h.painted.iter().any(|text| text == label),
            "missing tab action {label}: {:?}",
            h.painted
        );
    }
    h.click("Reveal in Browser", 0);
    assert!(!h.app.views[kit].navigation_hidden);
    idle(&mut h);
    assert_eq!(h.app.views[kit].browser.mode, BrowserMode::Folders);
    assert!(h.painted.iter().any(|text| text == "folder_01"));
}

#[test]
fn tab_menu_closes_only_the_clicked_split_in_its_workspace() {
    for action in ["Close Tab", "Close All", "Close All Other Tabs"] {
        let (mut h, keys) = three_tabs();
        let kit = h.app.model.active_kit_id();
        let mut tiles = egui_tiles::Tiles::default();
        let panes: Vec<_> = keys
            .iter()
            .map(|key| tiles.insert_pane(key.clone()))
            .collect();
        let left = tiles.insert_tab_tile(panes[..2].to_vec());
        let right = tiles.insert_tab_tile(vec![panes[2]]);
        let root = tiles.insert_horizontal_tile(vec![left, right]);
        h.app.views[kit].tag_tree =
            egui_tiles::Tree::new(egui::Id::unique(("group-close", action)), root, tiles);
        let other = h.app.add_kit();
        h.app.kit_and_view(1).open_tag_pane(&keys[0]);
        h.app.focus_kit(0);
        h.app.kit_and_view(0).focus_pane(keys[0].clone());
        idle(&mut h);
        press_tab(&mut h, "tag_000.biped", egui::PointerButton::Secondary);
        for label in ["Close Tab", "Close All", "Close All Other Tabs"] {
            assert!(h.painted.iter().any(|text| text == label));
        }
        h.click(action, 0);
        idle(&mut h);
        let open = &h.app.model.kits[0].open_tabs;
        assert!(open.contains(&keys[2]), "{action} closed the other split");
        assert_eq!(open.contains(&keys[0]), action == "Close All Other Tabs");
        assert_eq!(open.contains(&keys[1]), action == "Close Tab");
        assert_eq!(h.app.model.kits[1].id, other);
        assert!(
            h.app.model.kits[1].open_tabs.contains(&keys[0]),
            "{action} touched another workspace"
        );
    }
}

/// The tab menu's "Close all but this" keeps the tab it was opened on.
#[test]
fn close_all_but_this_keeps_that_tab() {
    let (mut h, keys) = three_tabs();
    press_tab(&mut h, "tag_001.biped", egui::PointerButton::Secondary);
    h.click("Close All Other Tabs", 0);
    idle(&mut h);
    assert_eq!(open_tabs(&h), [keys[1].clone()]);
}

/// Closing the current tab moves the browser to the tab shown in its
/// place, opening the folder that holds it, as an editor's explorer
/// follows the active file.
#[test]
fn closing_the_current_tab_reveals_the_next_one_in_the_browser() {
    let mut h = Harness::new();
    h.app.model.prefs.reveal_active_tab_in_browser = true;
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 1));
    let first = fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
    idle(&mut h);
    fixture::open_document(&mut h.app, "folder_01\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
    idle(&mut h);
    // The tree's `sub_00` rows, not the breadcrumb's, which sits in the
    // tag pane to the right of the tree.
    let tree_subfolders = |h: &Harness| {
        let tree_left = h
            .painted_rects
            .iter()
            .filter(|(text, _)| text == "folder_00")
            .map(|(_, rect)| rect.left())
            .fold(f32::INFINITY, f32::min);
        h.painted_rects
            .iter()
            .filter(|(text, rect)| text == "sub_00" && rect.left() < tree_left + 100.0)
            .count()
    };
    assert_eq!(tree_subfolders(&h), 2, "each folder opened as its tab became current");
    h.click("folder_00", 0);
    idle(&mut h);
    assert_eq!(tree_subfolders(&h), 1, "folder_00 collapsed by hand");
    press_key(&mut h, egui::Key::W, CTRL);
    idle(&mut h);
    let active = h.app.model.active;
    assert_eq!(h.app.model.kits[active].selected_key, Some(first));
    assert_eq!(tree_subfolders(&h), 2, "the browser did not open folder_00 to the tab now in front");
}

#[test]
fn switching_and_closing_tabs_preserve_browser_place_unless_explicitly_revealed() {
    let mut h = Harness::new();
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(2, 1, 2));
    assert!(!h.app.model.prefs.reveal_active_tab_in_browser);
    let first = fixture::open_document(&mut h.app, "folder_00\\sub_00\\tag_000.biped", fixture::new_tag("biped"));
    let second = fixture::open_document(&mut h.app, "folder_01\\sub_00\\tag_001.biped", fixture::new_tag("biped"));
    idle(&mut h);
    let count = |h: &Harness| h.painted_rects.iter().filter(|(text, rect)| text == "sub_00" && rect.left() < 300.0).count();
    assert_eq!(count(&h), 0, "opening tabs must not expand their browser folders");
    h.app.reveal_in_browser(&second);
    idle(&mut h);
    assert_eq!(count(&h), 1);
    press_tab(&mut h, "tag_000.biped", egui::PointerButton::Primary);
    assert_eq!(count(&h), 1, "switching to the first tag must not expand its folder");
    press_key(&mut h, egui::Key::W, CTRL);
    idle(&mut h);
    assert_eq!(count(&h), 1, "closing the tab must preserve browser expansion");
    assert!(h.app.views[h.app.model.active_kit_id()].browser.reveal_target.is_none());
    h.app.reveal_in_browser(&first);
    idle(&mut h);
    assert_eq!(count(&h), 2, "explicit reveal still opens the requested folder");
}
