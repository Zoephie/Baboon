use super::*;
use crate::app::tests::shots::install_kit_subtree;

/// Typing in Find over a tag too large to search within a frame: the
/// keystroke's frame doesn't wait for the search, the counter says
/// Searching... meanwhile, and once the results are in, the first match
/// is revealed, as it is at once in a small tag.
#[test]
fn find_searches_a_large_tag_over_frames_and_reveals_the_first_match() {
    let mut h = Harness::new();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    let key = fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    // Stopping at every chance: too large for a frame, on any machine.
    h.app.search.find.tuning.slice = Some(Duration::ZERO);
    h.app.open_find();
    h.idle(2);
    h.frame(vec![egui::Event::Text("0".to_owned())]);
    assert_eq!(h.app.search.find.query.text, "0");
    assert!(h.app.search.find.progress.run.is_some(), "still searching after the keystroke's frame");
    assert!(
        h.app.search.find.progress.run.as_ref().is_some_and(|run| run.worker.is_some()),
        "the rest of the walk went to a worker"
    );
    // Every frame drawn while the worker runs says Searching...; a worker
    // that lands within the next frame (a loaded machine draws slowly)
    // leaves none to check, so the counter is checked whenever one is busy.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        h.frame(Vec::new());
        if !h.app.search.find.busy() {
            break;
        }
        assert!(h.painted.iter().any(|text| text == "Searching\u{2026}"), "{:?}", h.painted);
        assert!(std::time::Instant::now() < deadline, "the search moves forward");
        std::thread::sleep(Duration::from_millis(5));
    }
    let first = h.app.search.find.occurrences.first().expect("matches").clone();
    assert_eq!(h.app.search.find.active, Some(0));
    let nav = h.app.references.field_nav.as_ref().expect("the first match is revealed");
    assert_eq!((nav.tag_key.as_str(), nav.field_path.as_str()), (key.as_str(), first.field_path.as_str()));
    assert!(h.app.search.find.progress.slow_search, "the next search waits for a pause in typing");
    // Typing more narrows those results, and going back recalls them:
    // neither walks the tag again.
    let zeros = h.app.search.find.occurrences.len();
    h.frame(vec![egui::Event::Text(".".to_owned())]);
    assert_eq!(h.app.search.find.query.text, "0.");
    assert!(h.app.search.find.progress.run.is_none(), "narrowed at once");
    assert!(h.app.search.find.occurrences.iter().all(|hit| &hit.text[hit.range.clone()] == "0."));
    h.frame(vec![egui::Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert_eq!(h.app.search.find.query.text, "0");
    assert!(h.app.search.find.progress.run.is_none(), "recalled at once");
    assert_eq!(h.app.search.find.occurrences.len(), zeros);
    // Anything else walks again, once typing pauses.
    h.app.search.find.query.match_case = true;
    h.frame(Vec::new());
    let now = h.ctx.input(|input| input.time);
    let run = h.app.search.find.progress.run.as_ref().expect("the next search is waiting");
    assert!(run.start_at > now && run.slices == 0, "it waits for typing to pause");
}

/// While typing, Find keeps only the first matches, and the counter
/// says there are more; stepping through them searches for the rest,
/// keeping the step's match active.
#[test]
fn find_keeps_the_first_matches_while_typing_and_the_rest_on_enter() {
    let mut h = Harness::new();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    h.app.search.find.tuning.typing_limit = Some(3);
    h.app.open_find();
    h.idle(2);
    h.frame(vec![egui::Event::Text("0".to_owned())]);
    frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
    assert_eq!(h.app.search.find.occurrences.len(), 3);
    assert!(h.app.search.find.progress.capped);
    h.frame(Vec::new());
    assert!(h.painted.iter().any(|text| text == "1/3+"), "{:?}", h.painted);
    let first = h.app.search.find.occurrences.clone();
    h.frame(vec![egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(h.app.search.find.progress.full_results, "Enter asks for every match");
    h.frame(Vec::new());
    frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
    let find = &h.app.search.find;
    assert!(!find.progress.capped && find.occurrences.len() > 3, "{} {}", find.progress.capped, find.occurrences.len());
    assert_eq!(find.occurrences[..3], first[..]);
    assert_eq!(find.active, Some(1), "still on the match stepped to");
}

/// Stepping back from the first of the matches typing kept lands on the last
/// of all the matches, once they are known -- not on the last one typing kept.
#[test]
fn stepping_back_from_the_first_capped_match_lands_on_the_last_of_all() {
    let mut h = Harness::new();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    h.app.search.find.tuning.typing_limit = Some(3);
    h.app.open_find();
    h.idle(2);
    h.frame(vec![egui::Event::Text("0".to_owned())]);
    frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
    assert!(h.app.search.find.progress.capped && h.app.search.find.active == Some(0));

    let ctx = h.ctx.clone();
    h.app.step_find(&ctx, -1);
    h.frame(Vec::new());
    frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
    let find = &h.app.search.find;
    assert!(!find.progress.capped && find.occurrences.len() > 3, "{} {}", find.progress.capped, find.occurrences.len());
    assert_eq!(
        find.active,
        Some(find.occurrences.len() - 1),
        "Shift+Enter from the first match landed on match {:?} of {}",
        find.active.map(|at| at + 1),
        find.occurrences.len()
    );
}

/// The first matches typing kept are not every match, so they never become
/// what Replace acts on: entering Replace drops a capped list and waits for
/// Replace's own Find, which walks them all. Carrying it made Replace All
/// rewrite the first 10,000 matches and silently skip the rest.
#[test]
fn replace_never_acts_on_the_matches_typing_capped() {
    let mut h = Harness::new();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    h.app.search.find.tuning.typing_limit = Some(3);
    h.app.open_find();
    h.idle(2);
    h.frame(vec![egui::Event::Text("0".to_owned())]);
    frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
    assert!(h.app.search.find.progress.capped, "typing kept only the first matches");

    let ctx = h.ctx.clone();
    h.app.set_find_mode(true, &ctx);
    let find = &h.app.search.find;
    assert!(find.replace_run.is_none(), "Replace took the capped list as its matches");
    assert!(find.occurrences.is_empty(), "the capped list is still listed for Replace");
    assert!(!find.progress.capped, "the counter still says the dropped list had more");

    // The Find button in Replace mode.
    h.app.apply_search_command(crate::app::search::SearchCommand::FindRunSelection, &ctx);
    frames_until(&mut h, "every match", |h| !h.app.search.find.busy());
    let find = &h.app.search.find;
    assert!(!find.progress.capped, "Replace's own Find is capped too");
    assert!(find.occurrences.len() > 3, "Replace's Find found {} match(es)", find.occurrences.len());
}

/// A typed search waiting for a pause in typing belongs to Current Tag and
/// Open Tags; when Replace or All Tags takes over, it ends. Left waiting it
/// kept Find on "Searching…" for good -- Enter did nothing and the step arrows
/// stayed off -- until Find closed or went back to Current Tag.
#[test]
fn a_waiting_search_ends_when_replace_or_all_tags_takes_over() {
    let mut h = Harness::new();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    let ctx = h.ctx.clone();
    let waiting = |h: &mut Harness| {
        h.app.search.find.close();
        h.app.open_find();
        h.idle(2);
        // As after a slow search: the next one waits for typing to pause.
        h.app.search.find.progress.slow_search = true;
        h.frame(vec![egui::Event::Text("0".to_owned())]);
        let now = h.ctx.input(|input| input.time);
        let run = h.app.search.find.progress.run.as_ref().expect("a search waiting for a pause");
        assert!(run.start_at > now, "the search did not wait, so nothing below is tested");
    };

    waiting(&mut h);
    h.app.set_find_mode(true, &ctx);
    h.idle(2);
    assert!(!h.app.search.find.busy(), "Replace left the waiting search running");

    h.app.set_find_mode(false, &ctx);
    waiting(&mut h);
    let stuck = h.app.search.find.progress.run.as_ref().map(|run| run.key.clone());
    h.app.search.find.query.within = crate::app::search::FindWithin::AllTags;
    h.app.refresh_find(&ctx);
    // All Tags walks the open tags in slices through a run of its own
    // (which may itself wait for typing to pause); what must be gone is
    // the Current Tag run that was waiting.
    assert!(
        h.app.search.find.progress.run.as_ref().map(|run| run.key.clone()) != stuck,
        "All Tags left the waiting search running"
    );
    assert!(!h.app.search.find.progress.jump_on_results, "and its jump still pending");
}

/// While Find's box holds text, the tag pane's scroll bar marks where
/// its matches are, the active one in its own colour; not while Find
/// filters the fields, nor once it closes.
#[test]
fn find_marks_its_matches_along_the_tag_scroll_bar() {
    let mut h = Harness::recording();
    let tag = fixture::new_tag("scenario");
    pane_kit(&mut h, fixture::GAME, SCENARIO, &tag);
    fixture::open_document(&mut h.app, SCENARIO, tag);
    h.idle(3);
    let marks = |h: &Harness, color: egui::Color32| -> Vec<egui::Rect> {
        h.recording.as_ref().unwrap().shapes.iter().filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if rect.fill == color && rect.rect.height() > 0.0 => Some(rect.rect),
            _ => None,
        }).collect()
    };
    assert!(marks(&h, search_match_bg()).is_empty(), "no marks before Find");
    h.app.open_find();
    h.idle(2);
    h.frame(vec![egui::Event::Text("name".to_owned())]);
    frames_until(&mut h, "the search", |h| !h.app.search.find.busy());
    assert!(!h.app.search.find.occurrences.is_empty(), "matches to mark");
    h.idle(3);
    let found = marks(&h, search_match_bg());
    let bar = h.ctx.global_style().spacing.scroll.bar_width;
    assert!(!found.is_empty(), "marks drawn");
    for mark in &found {
        assert_eq!(mark.width(), bar, "marks span the bar");
        assert!(mark.height() >= 2.0, "marks are at least two points tall: {mark:?}");
    }
    let right = found[0].right();
    assert!(found.iter().all(|mark| mark.right() == right), "all on one bar");
    let active = marks(&h, search_active_match_bg());
    assert_eq!(active.len(), 1, "the active match: {active:?}");
    assert_eq!(active[0].right(), right);

    h.app.search.find.filter_results = true;
    h.idle(3);
    assert!(marks(&h, search_match_bg()).iter().all(|mark| mark.right() != right), "none while filtering");
    h.app.search.find.filter_results = false;
    h.idle(3);
    assert!(!marks(&h, search_match_bg()).is_empty());
    h.app.search.find.close();
    h.idle(3);
    assert!(marks(&h, search_match_bg()).iter().all(|mark| mark.right() != right), "none once Find closes");
}

/// How Find feels on a large scenario: frame times with Find closed,
/// open and showing matches, and for each keystroke of a query, its own
/// frame, the slowest frame until its results are in, and how long they
/// took. `BLAM_TEST_H3EK` names an H3EK `tags` folder; the scenario is
/// 100_citadel's (3.5 million fields).
#[test]
#[ignore = "a timing probe; run with BLAM_TEST_H3EK and --nocapture"]
fn probe_find_on_a_large_scenario() {
    let Ok(root) = std::env::var("BLAM_TEST_H3EK") else { return; };
    let root = std::path::PathBuf::from(root);
    let mut h = Harness::new();
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &root, GameId::Halo3, "levels/solo/100_citadel");
    let key = entries
        .iter()
        .find(|entry| entry.display_path.ends_with("100_citadel.scenario"))
        .expect("100_citadel.scenario")
        .key
        .clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(&mut h, "the scenario", |h| {
        h.app.model.kits[h.app.model.active].parsed_tags.contains_key(&key)
    });
    h.idle(30);
    let frames = |h: &mut Harness| -> Vec<Duration> {
        (0..5).map(|_| h.frame(Vec::new()).total()).collect()
    };
    eprintln!("Find closed: {:?}", frames(&mut h));
    h.app.open_find();
    h.idle(2);
    eprintln!("Find open, empty: {:?}", frames(&mut h));
    // One input, then frames until Find has settled on its results.
    let press = |h: &mut Harness, event: egui::Event| {
        let started = std::time::Instant::now();
        let own = h.frame(vec![event]).total();
        let mut slowest = Duration::ZERO;
        let deadline = started + Duration::from_secs(60);
        // At least one frame: a command takes effect in the next.
        loop {
            assert!(std::time::Instant::now() < deadline, "Find never settled");
            slowest = slowest.max(h.frame(Vec::new()).total());
            if !h.app.search.find.busy() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        eprintln!(
            "{:>8?}: own frame {own:>10.1?}, slowest after {slowest:>10.1?}, results in {:>10.1?}, {}{} matches",
            h.app.search.find.query.text,
            started.elapsed(),
            h.app.search.find.occurrences.len(),
            if h.app.search.find.progress.capped { "+" } else { "" }
        );
    };
    for letter in ["m", "a", "r", "i", "n", "e"] {
        press(&mut h, egui::Event::Text(letter.to_owned()));
    }
    eprintln!("showing matches: {:?}", frames(&mut h));
    let backspace = || egui::Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for _ in 0..6 {
        press(&mut h, backspace());
    }
    press(&mut h, egui::Event::Text("a".to_owned()));
    eprintln!("showing \"a\": {:?}", frames(&mut h));
    eprint!("Enter, every match: ");
    press(&mut h, egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    eprintln!("showing every \"a\": {:?}", frames(&mut h));
}
