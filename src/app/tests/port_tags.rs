use super::*;

/// Field Losses: clicking a tag lists the fields it loses, each with the
/// converter's reason, and clicking it again hides them.
#[test]
fn a_field_losses_tag_opens_to_list_its_fields() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_conversion(&mut h);
    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap().copy.tab =
        crate::app::import::PortTab::FieldLosses;
    h.idle(5);
    assert!(!h.painted_contains("variants \u{203a} voice"), "closed to begin with");
    h.click("2 fields left behind", 0);
    h.idle(3);
    assert!(h.painted_contains("variants \u{203a} voice"), "{:?}", h.painted);
    assert!(h.painted_contains("No compatible target field for block"));
    assert!(h.painted_contains("Collapse All"));
    h.click("2 fields left behind", 0);
    h.idle(3);
    assert!(!h.painted_contains("variants \u{203a} voice"), "closed again");
}

/// Missing References with nothing the source has: there is nothing to
/// choose, so it reads Fix Later and Port doesn't wait for it.
#[test]
fn missing_references_the_source_lacks_are_fixed_later_without_asking() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
    dialog.copy.conflicts_chosen = true;
    dialog.copy.tab = crate::app::import::copy_import::PortTab::MissingReferences;
    for row in &mut dialog.copy.review.as_mut().unwrap().chain {
        row.in_source = false;
    }
    h.idle(5);
    assert!(h.painted_contains("Fix Later"), "{:?}", h.painted);
    assert!(h.painted_contains("None of these are in the source"));
    assert!(!h.painted_contains("Action required on Missing References"));
    assert!(!h.painted_contains("Choose\u{2026}"));
}

/// Port waits until every tab with a dropdown has been answered.
#[test]
fn port_waits_for_a_choice_on_each_tab() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    h.idle(30);
    assert!(h.painted_contains("Action required on Conflicts and Missing References"));

    // Answering the Conflicts tab leaves the other one to answer. All
    // Tags opens first.
    assert!(h.painted_contains("2 of 2 ticked"));
    h.click("Conflicts", 0);
    h.idle(5);
    h.click("Choose\u{2026}", 0);
    h.idle(5);
    h.click("Skip All\nThe kit keeps its own; the ported tags point at them", 0);
    h.idle(5);
    assert!(h.painted_contains("Skip All"));
    assert!(h.painted_contains("Action required on Missing References"));

    h.click("Missing References", 0);
    h.idle(5);
    h.click("Choose\u{2026}", 0);
    h.idle(5);
    h.click("Fix Later\nPort without them, and fix their references afterwards", 0);
    h.idle(5);
    assert!(!h.painted_contains("Action required"), "Port still waits for a choice");
    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
    assert!(dialog.copy.conflicts_chosen && dialog.copy.missing_chosen);
    assert!(!dialog.copy.include_missing);
}

/// A tick that adds a line to the summary takes the room from the box
/// above it, so ticking on and off leaves the window as tall as it was:
/// while it checks again too, and in a window as narrow as it goes.
#[test]
fn ticking_leaves_port_tags_as_tall_as_it_was() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    h.idle(30);
    let window = |h: &Harness| {
        h.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("port_tags")))
            .expect("Port Tags is open")
    };
    let rounds = |h: &mut Harness, width: &str| {
        let before = window(h).height();
        for round in 0..4 {
            for ticked in [false, true] {
                let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.tick_port_tags(["barrel.model"], ticked);
                // Checking again, as a tick does: the summary says so.
                dialog.copy.checking = true;
                h.idle(5);
                assert!(h.painted_contains("Updating\u{2026}"));
                let now = window(h).height();
                assert!((now - before).abs() < 1.0, "{width}, round {round}, updating: {before} became {now}");
                // As though its check came back unchanged.
                let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.checking = false;
                dialog.copy.checked_for = Some(dialog.copy_key());
                h.idle(5);
                assert_eq!(
                    h.painted_contains("1 tag unticked, and left out"),
                    !ticked,
                    "the summary follows the tick"
                );
                let now = window(h).height();
                assert!((now - before).abs() < 1.0, "{width}, round {round}: {before} became {now}");
            }
        }
    };
    rounds(&mut h, "wide");

    // As narrow as it goes, where the banner and footer wrap, and taller,
    // so the box has room to give rather than sitting at its least.
    let rect = window(&h);
    drag(&mut h, egui::pos2(rect.right() - 1.0, rect.center().y), egui::vec2(-2000.0, 0.0));
    let rect = window(&h);
    drag(&mut h, egui::pos2(rect.center().x, rect.bottom() - 1.0), egui::vec2(0.0, 200.0));
    h.idle(10);
    assert!(window(&h).width() < 500.0, "the window narrows");
    rounds(&mut h, "narrow");
}

/// Port Tags part way through converting another game's tags: 34 of 120
/// done, with nothing to review yet.
pub(super) fn converting(dialog: &mut crate::app::import::TagImportDialog) {
    dialog.copy.staging = Some(dialog.stage_key());
    dialog.copy.staged = None;
    dialog.copy.review = None;
    dialog.progress = Some(crate::app::shell::FolderConversionProgress {
        run: 0,
        phase: "Converting".to_owned(),
        current: String::new(),
        processed: 34,
        total: 120,
        converted: 34,
        failed: 0,
    });
}

/// While another game's tags convert, the review keeps its shape: its
/// panel says what is happening and that the kit isn't touched yet, and
/// its box stands empty where the lists will go.
#[test]
fn converting_keeps_the_reviews_shape_and_says_the_kit_is_untouched() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_conversion(&mut h);
    converting(h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap());
    h.idle(5);
    assert!(h.painted_contains("Porting Tags"));
    assert!(h.painted_contains(": 34 of 120"), "the progress");
    assert!(h.painted_contains("Nothing is written to your kit until you Port."));
    assert!(!h.painted_contains("Field Losses"), "no lists until they're known");
}

/// While a port runs, the app-wide lock stands in for Port Tags, with
/// the port's progress and a Cancel that stops it.
#[test]
fn a_running_port_shows_the_lock_in_place_of_port_tags() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    h.idle(30);
    let control = std::sync::Arc::new(crate::app::tag_ops::folder_merge_review::MergeControl::default());
    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
    dialog.copy.applying = true;
    dialog.copy.cancel = Some(control.clone());
    h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
        label: crate::app::import::PORT_LOCK_TITLE.to_owned(),
        phase: "Copying 3 of 10 tags".to_owned(),
        progress: Some(0.15),
    });
    h.idle(5);
    assert!(h.painted_contains("Porting Tags"));
    assert!(h.painted_contains("Copying 3 of 10 tags"));
    assert!(h.painted_contains("Baboon is locked until the port finishes."));
    assert!(!h.painted_contains("Missing References"), "Port Tags is out of the way");
    h.click("Cancel", 0);
    h.idle(3);
    assert!(control.cancelled());
    assert!(h.painted_contains("Cancelling"));
}

/// Once the port has run, its result is a window of its own, with Undo
/// Port, rather than the Port Tags window.
#[test]
fn a_finished_port_says_what_it_did_in_its_own_window() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    h.idle(30);
    let dialog = h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
    dialog.copy.summary = Some("3 copied".to_owned());
    dialog.copy.can_undo = true;
    h.idle(5);
    assert!(h.painted_contains("Tags Ported"));
    assert!(h.painted_contains("3 copied"));
    assert!(h.painted_contains("Undo Port"));
    assert!(!h.painted_contains("Missing References"), "Port Tags is closed");
    h.click("Close", 0);
    h.idle(3);
    assert!(h.app.dialogs.get::<crate::app::import::TagImportDialog>().is_none());
}

/// Port Tags moves only by its header, and its contents fill it, so
/// dragging a side edge keeps its height.
#[test]
fn port_tags_moves_by_its_header_and_keeps_its_height_when_widened() {
    let mut h = Harness::new();
    h.frame(Vec::new());
    loose_kit(&mut h);
    h.frame(Vec::new());
    seed_port_review(&mut h);
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    let window = |h: &Harness| {
        h.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("port_tags")))
            .expect("Port Tags is showing")
    };
    let start = window(&h);

    // A drag in the body, away from any control, leaves it where it is.
    let body = egui::pos2(start.center().x, start.top() + 300.0);
    drag(&mut h, body, egui::vec2(-60.0, 40.0));
    assert_eq!(window(&h).min, start.min, "a body drag moved the window");

    // A drag on its header moves it.
    let header = egui::pos2(start.left() + 60.0, start.top() + 14.0);
    drag(&mut h, header, egui::vec2(30.0, 20.0));
    let moved = window(&h);
    assert!(
        (moved.min - (start.min + egui::vec2(30.0, 20.0))).length() < 3.0,
        "the header drag moved it from {:?} to {:?}",
        start.min,
        moved.min
    );

    // Made taller from its bottom edge, the boxes take the room.
    let bottom = egui::pos2(moved.center().x, moved.bottom() - 1.0);
    drag(&mut h, bottom, egui::vec2(0.0, 150.0));
    let tall = window(&h);
    assert!(tall.height() > moved.height() + 100.0, "{moved:?} to {tall:?}");

    // Widening it from its right edge, more than once, keeps its height.
    for _ in 0..3 {
        let before = window(&h);
        let edge = egui::pos2(before.right() - 1.0, before.center().y);
        drag(&mut h, edge, egui::vec2(20.0, 0.0));
        let widened = window(&h);
        assert!(widened.width() > before.width() + 10.0, "{before:?} to {widened:?}");
        assert!(
            (widened.height() - tall.height()).abs() < 1.0,
            "widening changed the height from {} to {}",
            tall.height(),
            widened.height()
        );
    }
}
