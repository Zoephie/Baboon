use super::*;

/// Read the navigation control from a full application draw.
fn navigation_button_rect(h: &mut Harness) -> egui::Rect {
    h.time += 1.0 / 60.0;
    let _ = crate::app::run_ui_test(&h.ctx, egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(h.time),
        focused: true,
        ..Default::default()
    }, |ui| h.app.run_frame(ui));
    let kit = h.app.model.kits[0].id;
    h.ctx.read_response(egui::Id::unique(("navigation_pane_toggle", kit.0)))
        .expect("navigation toggle remains available").rect
}

// Panel IDs are scoped by the containing workspace in egui 0.37. Inspect
// the panel beside the control rather than duplicating egui_tiles' scopes.
fn navigation_panel_rect(h: &mut Harness) -> egui::Rect {
    let toggle = navigation_button_rect(h);
    h.ctx.data(|data| data.iter_temp_by_type::<egui::containers::panel::PanelState>()
        .map(|state| state.outer_rect)
        .find(|rect| rect.contains(toggle.left_center() - egui::vec2(5.0, 0.0))))
        .expect("expanded navigation panel has persisted its size")
}

#[test]
fn navigation_toggle_restores_width_and_survives_closing_all_tags() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[0].id;
    let page = |h: &Harness| {
        let tree = &h.app.views[kit].tag_tree;
        tree.tiles
            .iter()
            .find_map(|(id, tile)| {
                matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2])
                    .then(|| tree.tiles.rect(*id))
                    .flatten()
            })
            .unwrap()
    };
    let before = page(&h);
    let browser_rect = navigation_panel_rect(&mut h);
    let width = browser_rect.width();
    let toggle = navigation_button_rect(&mut h);
    assert!(
        (toggle.left() - browser_rect.right() - 4.0).abs() < 1.0,
        "the main view contributes 4px to the shared 8px gutter"
    );
    press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
    assert!(h.app.views[kit].navigation_hidden);
    h.idle(12);
    assert!(page(&h).width() > before.width() + 250.0);
    let toggle = navigation_button_rect(&mut h);
    assert!(
        (toggle.left() - browser_rect.left() - 8.0).abs() < 1.0,
        "collapsed navigation leaves an 8px left gutter"
    );
    press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
    assert!(!h.app.views[kit].navigation_hidden);
    h.idle(12);
    assert!((page(&h).width() - before.width()).abs() < 1.0);
    assert!((navigation_panel_rect(&mut h).width() - width).abs() < 1.0);

    h.app.views[kit].tag_tree =
        egui_tiles::Tree::new_horizontal(egui::Id::unique("navigation_split"), keys.clone());
    idle(&mut h);
    navigation_button_rect(&mut h); // The primary split keeps the toggle reachable.
    h.app.views[kit].navigation_hidden = true;
    h.app.reveal_in_browser(&keys[2]);
    assert!(
        !h.app.views[kit].navigation_hidden,
        "Reveal in Browser reopens navigation"
    );

    h.app.views[kit].navigation_hidden = true;
    h.app.close_all_tabs();
    assert!(
        !h.app.views[kit].navigation_hidden,
        "closing all tabs restores navigation"
    );
    idle(&mut h);
    assert!(
        h.ctx
            .read_response(egui::Id::unique(("navigation_pane_toggle", kit.0)))
            .is_none(),
        "the empty editor has no navigation toggle"
    );
    h.click("View", 0);
    h.click("Navigation Pane", 0);
    assert!(
        !h.app.views[kit].navigation_hidden,
        "the empty editor cannot hide navigation from View"
    );
}

#[test]
fn navigation_slide_has_intermediate_layout_and_restores_editor_width() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[0].id;
    let page_width = |h: &Harness| {
        let tree = &h.app.views[kit].tag_tree;
        tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(key) if key == &keys[2])
                .then(|| tree.tiles.rect(*id)).flatten()).unwrap().width()
    };
    let expanded = page_width(&h);
    h.app.views[kit].navigation_hidden = true;
    h.frame(Vec::new());
    h.frame(Vec::new());
    let during = page_width(&h);
    h.idle(12);
    let collapsed = page_width(&h);
    assert!(during > expanded + 1.0 && during < collapsed - 1.0,
        "editor width slides between endpoints: {expanded}, {during}, {collapsed}");
    h.app.views[kit].navigation_hidden = false;
    h.idle(12);
    assert!((page_width(&h) - expanded).abs() < 1.0, "slide restores the original panel width");
}

#[test]
fn closing_the_last_tag_restores_navigation_but_other_tabs_keep_it_hidden() {
    let (mut h, keys) = three_tabs();
    let kit = h.app.model.kits[0].id;
    h.app.views[kit].navigation_hidden = true;
    for key in &keys[..2] {
        h.app.kit_and_view(0).close_tag_pane(key);
        assert!(h.app.views[kit].navigation_hidden);
    }
    h.app.kit_and_view(0).close_tag_pane(&keys[2]);
    assert!(!h.app.views[kit].navigation_hidden);
    idle(&mut h);
    assert!(h.ctx.read_response(egui::Id::unique(("navigation_pane_toggle", kit.0))).is_none());
}

#[test]
fn navigation_view_menu_and_button_share_workspace_state() {
    let (mut h, _) = three_tabs();
    let kit = h.app.model.kits[0].id;
    h.click("View", 0);
    h.click("Navigation Pane", 0);
    assert!(h.app.views[kit].navigation_hidden);
    h.frame(vec![egui::Event::Key {
        key: egui::Key::Escape, physical_key: None, pressed: true,
        repeat: false, modifiers: egui::Modifiers::NONE,
    }]);
    idle(&mut h);
    let toggle = navigation_button_rect(&mut h);
    press_at(&mut h, toggle.center(), egui::PointerButton::Primary);
    assert!(!h.app.views[kit].navigation_hidden);
    h.app.views[kit].navigation_hidden = true;
    let other = h.app.add_kit();
    assert!(!h.app.views[other].navigation_hidden, "other workspaces keep their own state");
    assert!(h.app.views[kit].navigation_hidden);
}
