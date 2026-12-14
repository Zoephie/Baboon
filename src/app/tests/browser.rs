use super::*;

// Revealing a tag inside folders the loose browser has not loaded yet. Each
// folder loads once the frame that drew it open is over, so a reveal can only
// open the next folder down a frame later; it has to stay armed until it
// reaches its tag rather than be spent on the first frame.

#[test]
fn a_reveal_through_unloaded_folders_reaches_its_tag() {
    let kit = LooseKit::new("lazy-reveal", "halo3_mcc");
    kit.write_mcc("objects\\weapons\\rifle\\assault_rifle", "biped", |_| {});
    let mut h = Harness::new();
    kit.install(&mut h.app);
    for _ in 0..2 {
        h.frame(Vec::new());
    }
    let tree = &h.app.model.kits[0].source.as_ref().unwrap().tree;
    assert!(
        tree.children.iter().all(|node| !node.entries_loaded),
        "no folder is loaded before the reveal"
    );

    let key = kit.key("objects\\weapons\\rifle\\assault_rifle.biped");
    h.app.reveal_in_browser(&key);
    // One unloaded folder a frame, three deep, plus the frames a background
    // index job may take to land and rebuild the tree under it: bounded, not
    // fixed, so a slow machine waits rather than fails.
    for _ in 0..60 {
        h.frame(Vec::new());
        if h.painted.iter().any(|text| text.contains("assault_rifle"))
            && h.app.views[h.app.model.active_kit_id()].browser.home_view().reveal_target.is_none()
        {
            break;
        }
    }
    assert!(
        h.painted.iter().any(|text| text.contains("assault_rifle")),
        "the revealed tag is drawn: {:?}",
        h.painted.iter().filter(|text| text.contains("rifle")).collect::<Vec<_>>()
    );
    assert!(h.app.views[h.app.model.active_kit_id()].browser.home_view().reveal_target.is_none(), "and the reveal is spent");
}

/// Clicking a group's arrow opens it, as a folder's does: the row's own
/// click once covered the arrow and nothing opened the group.
#[test]
fn clicking_a_group_opens_it() {
    let kit = LooseKit::new("groups-open", "halo3_mcc");
    for rel in ["objects/a/one", "objects/b/two", "objects/c/three"] {
        kit.write_mcc(rel, "scenery", |_| {});
    }
    let mut h = Harness::new();
    kit.install(&mut h.app);
    h.idle(2);
    let id = h.app.model.kits[h.app.model.active].id;
    let chevron = |h: &mut Harness, label: &str| {
        let rect = h.painted_rects.iter().find(|(t, _)| t == label).map(|(_, r)| *r).expect("label");
        let target = egui::pos2(rect.left() - 12.0, rect.center().y);
        for events in [vec![pointer_at(target)], vec![primary(target, true)], vec![primary(target, false)]] {
            h.frame(events);
        }
        h.idle(30);
    };
    h.idle(20);
    chevron(&mut h, "objects");
    assert!(h.painted.iter().any(|text| text == "b"), "{:?}", h.painted);
    h.app.views[id].browser.home_view_mut().mode = BrowserMode::Groups;
    for _ in 0..40 { h.frame(Vec::new()); std::thread::sleep(Duration::from_millis(5)); }
    chevron(&mut h, "scenery");
    assert!(h.painted_contains("two.scenery"), "{:?}", h.painted);
}

/// Search results start with their folders closed and counted; opening
/// one follows a lone path down until it branches, and clearing the
/// search leaves the browser's own folders as they were.
#[test]
fn search_results_open_folder_by_folder() {
    let kit = LooseKit::new("search-folders", "halo3_mcc");
    for rel in [
        "objects\\characters\\brute\\zz_one",
        "objects\\characters\\brute\\zz_two",
        "objects\\characters\\elite\\zz_three",
        "scenarios\\solo\\zz_four",
        "objects\\plain",
    ] {
        kit.write_mcc(rel, "scenery", |_| {});
    }
    let mut h = Harness::new();
    kit.install(&mut h.app);
    h.idle(2);
    let id = h.app.model.kits[h.app.model.active].id;
    h.app.views[id].browser.home_view_mut().filter = "zz".into();
    let started = Instant::now();
    h.frame(Vec::new());
    while h.app.views[id].browser.home_view().filter_cache.tree.children.is_empty()
        || h.app.views[id].browser.home_view().filter_cache.is_searching()
    {
        assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }
    h.idle(2);
    let shown = |h: &Harness, text: &str| h.painted.iter().any(|painted| painted == text);
    assert!(shown(&h, "objects") && shown(&h, "3") && shown(&h, "1"), "{:?}", h.painted);
    assert!(!shown(&h, "characters") && !shown(&h, "solo"), "{:?}", h.painted);

    // scenarios holds one folder, so it opens through to the tag.
    h.click("scenarios", 0);
    h.idle(3);
    assert!(shown(&h, "solo") && h.painted_contains("zz_four"), "{:?}", h.painted);
    // objects holds only characters, which holds two folders: stop there.
    h.click("objects", 0);
    h.idle(3);
    assert!(shown(&h, "brute") && shown(&h, "elite"), "{:?}", h.painted);
    assert!(!h.painted_contains("zz_one"), "{:?}", h.painted);

    // Refining keeps what was opened.
    h.app.views[id].browser.home_view_mut().filter = "zz_".into();
    let started = Instant::now();
    while !shown(&h, "brute") || h.app.views[id].browser.home_view().filter_cache.waiting_for_results() {
        assert!(started.elapsed().as_secs() < 20, "{:?}", h.painted);
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(10));
    }

    // Collapse All closes everything; clearing shows the plain tree.
    h.app.views[id].browser.home_view_mut().collapse_all = true;
    h.idle(3);
    assert!(!shown(&h, "characters"), "{:?}", h.painted);
    h.app.views[id].browser.home_view_mut().filter.clear();
    h.idle(3);
    assert!(shown(&h, "objects") && !shown(&h, "characters"), "{:?}", h.painted);
    assert!(!shown(&h, "3"), "no counts outside a search: {:?}", h.painted);
}
