use super::*;

// Settings edits a draft of the preferences and sends it once drawn. A tick
// has to reach the live preferences that way, and only the setting ticked
// may change.

#[test]
fn a_settings_checkbox_changes_the_live_preference() {
    let mut h = Harness::new();
    h.app.open_settings(Some(SettingsTab::Interface));
    for _ in 0..4 {
        h.frame(Vec::new());
    }
    let before = h.app.model.prefs.clone();
    h.click("Double-Click to Open", 0);
    for _ in 0..2 {
        h.frame(Vec::new());
    }
    let after = &h.app.model.prefs;
    assert_eq!(after.double_click_to_open_tags, !before.double_click_to_open_tags);
    let mut expected = before;
    expected.double_click_to_open_tags = after.double_click_to_open_tags;
    assert!(*after == expected, "nothing else changed");
}

/// A draft the commit refuses comes back as its dialog, with the reason.
/// Settings drew from a copy of the entire preferences -- every shortcut layout, recent
/// folder, favourite, swatch, editing-kit profile and JSON blob -- and compared all of it
/// against the live struct to decide whether to send it back, on every frame the window was
/// open. That same rebuild is throttled to once a second everywhere else; here it ran at
/// frame rate (the audit's WP02c-01, and WP02a-21 for the wizard's identical draft).
#[test]
fn the_settings_window_copies_no_preferences_while_it_paints() {
    let mut h = Harness::new();
    h.app.open_settings(Some(SettingsTab::Interface));
    h.idle(3);
    assert!(
        h.painted_contains("Double-Click to Open"),
        "the Settings contents are not painted, so the counts below prove nothing: {:?}",
        h.painted
    );
    // Twelve frames is a fifth of a second of the harness's clock, so the throttled
    // persist -- the one other caller that copies the whole struct, and legitimately --
    // cannot be what moves this number.
    let clones = || crate::app::prefs::state::prefs_clones();
    let before = clones();
    h.idle(12);
    assert_eq!(
        clones(),
        before,
        "twelve idle frames of the Settings window copied the whole preferences {} times \
         to hold a draft of twenty-two fields",
        clones() - before
    );

    // The first-run wizard drafts the same way, on the same struct.
    h.app.dialogs.close::<SettingsWindow>();
    h.app.dialogs.open(FirstRunWizardState::new(None, &h.app.model.prefs));
    h.idle(3);
    assert!(
        h.painted.iter().any(|text| text.contains("Baboon")),
        "the wizard is not painted, so the count below proves nothing: {:?}",
        h.painted
    );
    let before = clones();
    h.idle(12);
    assert_eq!(
        clones(),
        before,
        "twelve idle frames of the first-run wizard copied the whole preferences {} times",
        clones() - before
    );
    h.app.dialogs.close::<FirstRunWizardState>();

    // A draft is still a draft: the tick lands, and lands alone.
    h.app.open_settings(Some(SettingsTab::Interface));
    h.idle(2);
    let before = h.app.model.prefs.clone();
    h.click("Double-Click to Open", 0);
    h.idle(2);
    let after = &h.app.model.prefs;
    assert_eq!(
        after.double_click_to_open_tags, !before.double_click_to_open_tags,
        "the tick did not reach the live preferences"
    );
    let mut expected = before;
    expected.double_click_to_open_tags = after.double_click_to_open_tags;
    assert!(*after == expected, "something else changed with it");
}

#[test]
fn a_refused_editing_kit_draft_reopens_with_its_reason() {
    let mut app = Baboon::for_test();
    app.commands.send(SettingsCommand::CommitEditingKitDraft(
        CustomEditingKitDraft::new(),
    ));
    app.apply_commands(&egui::Context::default());
    let draft = app
        .dialogs
        .get::<CustomEditingKitDraft>()
        .expect("reopened");
    assert_eq!(draft.error.as_deref(), Some("Enter an editing kit name"));
}
