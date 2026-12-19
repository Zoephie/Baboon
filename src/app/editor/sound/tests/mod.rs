use super::*;

#[test]
fn only_a_block_named_old_is_skipped_as_deprecated() {
    assert!(is_deprecated_old_block("old materials (DO NOT USE)"));
    assert!(is_deprecated_old_block("Old Materials"));
    assert!(!is_deprecated_old_block("threshold materials"));
    assert!(!is_deprecated_old_block("sounds"));
}

#[test]
fn a_typed_percentage_must_be_a_finite_non_negative_number() {
    assert_eq!(parse_percent("150%"), Some(1.5));
    assert_eq!(parse_percent(" 50 "), Some(0.5));
    assert_eq!(parse_percent("nan"), None);
    assert_eq!(parse_percent("-20"), None);
    assert_eq!(parse_percent("inf"), None);
}

/// A loose tag's status line names the tag, not its whole key.
#[test]
fn an_extract_status_names_the_tag_rather_than_its_key() {
    assert_eq!(tag_key_name("file:/kit/tags/sound/loop/x.sound_looping"), "x");
    assert_eq!(tag_key_name(r"cache:sound\loop\x"), "x");
}

/// The player's error line takes a status by its kind, not its words: a
/// failure worded unlike any FMOD message is on it, and an info line that
/// starts like one is not (WP07c-16).
#[test]
fn the_sound_error_line_follows_the_status_kind_not_its_wording() {
    use crate::app::status::Status;
    let mut sinks = crate::app::editor::state::EditSinks::default();
    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
    let failure = Status::error("Wwise audio unavailable: no .pck under sound\\pc");
    edit.sound.status = Some(&failure);
    assert_eq!(sound_error_status(&edit), Some(&failure));
    let note = Status::info("FMOD audio unavailable: only a test's words");
    edit.sound.status = Some(&note);
    assert_eq!(sound_error_status(&edit), None);
    let caution = Status::warning("nothing to play: the sound has no audio");
    edit.sound.status = Some(&caution);
    assert_eq!(sound_error_status(&edit), None);
}

/// English spelled as `None` by one game and `"english"` by another, or
/// in another letter case, is the same language: no pane re-commits it.
#[test]
fn english_spelled_two_ways_is_not_recommitted_as_a_fallback() {
    assert!(!fallback_language_differs(None, Some("english")));
    assert!(!fallback_language_differs(Some("english"), None));
    assert!(!fallback_language_differs(Some("English"), Some("english")));
    assert!(!fallback_language_differs(Some("english(us)"), None));
    assert!(!fallback_language_differs(Some("english"), Some("English(US)")));
    assert!(fallback_language_differs(Some("french"), None));
    assert!(fallback_language_differs(None, Some("german")));
}

/// The installed-language list is a per-second question, not a per-frame one,
/// and both callers read the same cached answer (WP07c-02).
#[test]
fn the_installed_language_scan_is_reasked_on_a_clock_rather_than_a_frame() {
    /// One headless frame at `time`, returning what `ask` answered inside it.
    /// The cache lives in the context's memory, so the test drives several
    /// frames through one context and lets `time` move between them.
    fn frame_at(
        ctx: &egui::Context,
        time: f64,
        ask: impl Fn(&egui::Ui) -> Vec<String> + Send + Sync + 'static,
    ) -> Vec<String> {
        let cell = std::sync::Arc::new(std::sync::Mutex::new(None));
        let out = cell.clone();
        crate::app::run_ui_test(
            ctx,
            crate::app::loose_fixture::screen(Vec::new(), time),
            move |ui| *out.lock().unwrap() = Some(ask(ui)),
        );
        cell.lock().unwrap().take().expect("the frame ran")
    }

    let base = crate::core::test_kits::unique_temp_dir("sound-language-scan");
    let kit = base.join("H3EK");
    let root = kit.join("tags");
    std::fs::create_dir_all(root.join("sound")).unwrap();
    let bank_dir = kit.join("fmod").join("pc");
    std::fs::create_dir_all(&bank_dir).unwrap();

    let ctx = crate::app::loose_fixture::ctx();
    let scan = |time: f64| {
        let root = root.clone();
        frame_at(&ctx, time, move |ui| {
            installed_sound_languages(ui.ctx(), Some(GameId::Halo3), &root)
        })
    };

    assert!(scan(0.0).is_empty(), "no banks, nothing installed");
    std::fs::write(bank_dir.join("english.fsb"), []).unwrap();

    // A frame inside the recheck window does not go back to the disk, so the
    // bank that appeared is not seen yet. Re-reading the directory on every
    // frame is exactly what this change is about: two players, several panes,
    // sixty times a second, on a tree that is often a network drive.
    let second = scan(0.25);
    assert!(
        second.is_empty(),
        "the second frame rescanned the bank directory: {second:?}"
    );
    // Past the window the question is asked again, and answers.
    assert_eq!(scan(2.0), vec!["english".to_owned()]);
    let _ = std::fs::remove_dir_all(&base);
}

use blam_tags::TagFieldData;
use crate::app::audio::{InlineCodec, SoundAction, SoundOwner, SoundRequest, SoundRequests};
use std::collections::VecDeque;

pub(super) mod support;
use support::*;
mod kit_fixtures;
mod bank_routing;
mod synthetic;
mod playback;
