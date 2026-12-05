use super::*;

// Menus close when an item closes them, or on a click outside — not on every
// click inside, which is egui 0.36's default and would shut the View menu
// each time one of its checkboxes was ticked.

/// Whether the View menu is showing, told by one of its items.
fn view_menu_open(h: &Harness) -> bool {
    h.painted.iter().any(|text| text == "Expert mode")
}

#[test]
fn view_menu_toggles_keep_it_open_and_an_action_closes_it() {
    let mut h = Harness::new();
    let kit = h.app.model.active_kit_id();
    h.app.views[kit].terminal.work_dir = Some(std::env::temp_dir());
    idle(&mut h);
    assert!(!view_menu_open(&h));
    h.click("View", 0);
    idle(&mut h);
    assert!(view_menu_open(&h), "the View menu opened");

    let block_sizes = h.app.model.prefs.show_block_sizes;
    h.click("Show block sizes", 0);
    idle(&mut h);
    assert_eq!(h.app.model.prefs.show_block_sizes, !block_sizes, "the checkbox toggled");
    assert!(view_menu_open(&h), "a toggle leaves the menu open");

    let expert = h.app.model.prefs.expert_mode;
    h.click("Expert mode", 0);
    idle(&mut h);
    assert_eq!(h.app.model.prefs.expert_mode, !expert);
    assert!(view_menu_open(&h), "so does a second one");

    assert!(!h.painted.iter().any(|text| text == "Folders" || text == "Tag Groups"
        || text.starts_with("Sort by:") || text == "Scroll wheel cycles dropdowns"),
        "browser controls stay in the browser toolbar and wheel cycling lives in Settings");
    h.click("Terminal", 0);
    idle(&mut h);
    assert!(h.app.views[kit].terminal.open);
    assert!(!view_menu_open(&h), "an action closes it");
}

#[test]
fn a_click_outside_a_menu_closes_it() {
    let mut h = Harness::new();
    idle(&mut h);
    h.click("View", 0);
    idle(&mut h);
    assert!(view_menu_open(&h));
    h.click("Recent", 0);
    idle(&mut h);
    assert!(!view_menu_open(&h));
}

/// Outside a menu `close_menu` does nothing, as egui 0.29's `Ui::close_menu`
/// did. egui 0.36's `Ui::close`, which the menus' former `close_menu` calls
/// would otherwise map to, collapses the header around it instead.
#[test]
fn close_menu_outside_a_menu_leaves_its_container_alone() {
    let openness_after = |close: fn(&Ui)| {
        let ctx = egui::Context::default();
        let mut openness = 0.0;
        for frame in 0..4 {
            let input = egui::RawInput {
                time: Some(f64::from(frame)),
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                openness = egui::CollapsingHeader::new("Header")
                    .default_open(true)
                    .show(ui, |ui| {
                        if frame == 1 {
                            close(ui);
                        }
                    })
                    .openness;
            });
        }
        openness
    };
    assert_eq!(openness_after(close_menu), 1.0);
    assert_eq!(openness_after(|ui| ui.close()), 0.0, "egui's close collapses it");
}

// The Help menu opens Help on the tab it names. The menu sends a command and
// the window draws from Help's own state, so this crosses the whole path: a
// click, the queue, the frame applying it, and the next frame's window.

#[test]
fn a_help_menu_item_opens_help_on_its_tab() {
    let mut h = Harness::new();
    idle(&mut h);
    assert!(h.app.dialogs.get::<HelpWindow>().is_none());
    assert!(!h.painted.iter().any(|text| text == "Baboon Help"));

    h.click("Help", 0);
    idle(&mut h);
    h.click("Map Names...", 0);
    idle(&mut h);
    let help = h.app.dialogs.get::<HelpWindow>().expect("Help opened");
    assert!(help.tab == HelpPanelTab::MapNames);
    assert!(h.painted.iter().any(|text| text == "Baboon Help"), "the window draws");
}
