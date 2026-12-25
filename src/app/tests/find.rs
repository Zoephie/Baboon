use super::*;
use crate::app::tests::shots::install_kit_subtree;
use crate::app::search::{FindLookIn, FindQuery, FindTargetKind, FindWithin, SearchCommand};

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
    let Ok(root) = std::env::var("BLAM_TEST_H3EK") else {
        eprintln!("skip: set BLAM_TEST_H3EK");
        return;
    };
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

/// Opens the tag whose path ends `rel`, in `subtree` of the Halo 3 kit
/// (`BLAM_TEST_H3EK`), and runs frames until it has parsed and drawn; `None`
/// (skipping) where the kit isn't installed.
fn open_h3_kit_tag(h: &mut Harness, subtree: &str, rel: &str) -> Option<String> {
    open_kit_tag(h, GameId::Halo3, subtree, rel)
}

/// [`open_h3_kit_tag`] in `game`'s kit.
fn open_kit_tag(h: &mut Harness, game: GameId, subtree: &str, rel: &str) -> Option<String> {
    let root = crate::core::test_kits::kit_tags(game);
    if !root.join(subtree.replace('/', std::path::MAIN_SEPARATOR_STR)).exists() {
        crate::core::test_kits::skip_missing_kit_file(game.as_str(), &root);
        return None;
    }
    h.frame(Vec::new());
    let entries = install_kit_subtree(h, &root, game, subtree);
    let key = entries
        .iter()
        .find(|entry| crate::core::tag_path::comparable(&entry.display_path).ends_with(&crate::core::tag_path::comparable(rel)))
        .unwrap_or_else(|| panic!("{rel} is in the kit"))
        .key
        .clone();
    h.app.select_entry(key.clone(), &h.ctx.clone());
    frames_until(h, rel, |h| h.app.model.kits[h.app.model.active].parsed_tags.contains_key(&key));
    h.idle(10);
    Some(key)
}

/// Runs Find over the current tag for `text`, looking in `look_in`, and frames until
/// its results are in.
fn find_in_current_tag(h: &mut Harness, text: &str, look_in: FindLookIn) {
    h.app.open_find();
    h.idle(2);
    let query = FindQuery { text: text.to_owned(), within: FindWithin::CurrentTag, look_in, ..h.app.search.find.query.clone() };
    h.app.commands.send(SearchCommand::FindChanged(query));
    h.frame(Vec::new());
    frames_until(h, "the search", |h| !h.app.search.find.busy());
}

/// Find on a shader page searches the grid it shows: row and category names with
/// Field Names, the values shown with Field Values. Its matches are the grid's own
/// rows, which Replace leaves alone, and stepping to one opens and scrolls to it.
#[test]
fn find_searches_a_shader_pages_grid() {
    let mut h = Harness::recording();
    let subtree = "objects/weapons/rifle/assault_rifle/shaders";
    let Some(key) = open_h3_kit_tag(&mut h, subtree, "assault_rifle.shader") else { return };
    find_in_current_tag(&mut h, "albedo", FindLookIn::default());
    let hits = h.app.search.find.occurrences.clone();
    assert!(!hits.is_empty(), "albedo is a category of the shader");
    for hit in &hits {
        assert!(hit.field_path.starts_with("@grid/"), "{} is a grid match", hit.field_path);
        assert!(!hit.is_replaceable(), "{} is not replaced", hit.field_path);
        assert_ne!(hit.kind, FindTargetKind::GridPlaceholder);
    }
    assert!(hits.iter().any(|hit| hit.kind == FindTargetKind::Label), "{:?}", hits.iter().map(|hit| &hit.field_path).collect::<Vec<_>>());
    // The first match is revealed: its row was reached, and the jump is spent.
    h.idle(10);
    let nav = h.app.references.field_nav.as_ref().expect("the first match is revealed");
    assert_eq!(nav.field_path, hits[0].field_path);
    let target = h.ctx.data(|data| data.get_temp::<String>(crate::app::editor::field_jump_target_id(&key)));
    assert_eq!(target, None, "the row was drawn and scrolled to");
    // The grid's scroll bar marks the matches, the one Find is on over them.
    let bar = h.ctx.global_style().spacing.scroll.bar_width;
    let marks = |h: &Harness, color: egui::Color32| -> usize {
        h.recording.as_ref().unwrap().shapes.iter().filter(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) => rect.fill == color && rect.rect.height() > 0.0 && rect.rect.width() == bar,
            _ => false,
        }).count()
    };
    assert!(marks(&h, search_match_bg()) > 0, "marks along the grid's bar");
    assert_eq!(marks(&h, search_active_match_bg()), 1, "the match Find is on");

    // Field Names alone finds only names.
    let names = FindLookIn { field_names: true, field_values: false, blocks: false };
    find_in_current_tag(&mut h, "albedo", names);
    assert!(!h.app.search.find.occurrences.is_empty());
    assert!(h.app.search.find.occurrences.iter().all(|hit| hit.kind == FindTargetKind::Label));

    // Field Values finds the bitmaps the shader shows.
    let values = FindLookIn { field_names: false, field_values: true, blocks: false };
    find_in_current_tag(&mut h, "assault_rifle", values);
    let hits = &h.app.search.find.occurrences;
    assert!(!hits.is_empty(), "the shader's bitmaps are the rifle's");
    assert!(hits.iter().all(|hit| hit.kind != FindTargetKind::Label && hit.field_path.starts_with("@grid/")));
}

/// A particle's embedded render method is searched as the grid its page draws, at
/// the struct's own path: none of the struct's raw fields are matches.
#[test]
fn find_searches_a_particles_embedded_shader_grid() {
    let mut h = Harness::new();
    let subtree = "objects/weapons/rifle/assault_rifle/fx/particles";
    let Some(_) = open_h3_kit_tag(&mut h, subtree, "muzzle_flash_long.particle") else { return };
    find_in_current_tag(&mut h, "albedo", FindLookIn::default());
    let hits = &h.app.search.find.occurrences;
    let grid: Vec<&str> = hits.iter().map(|hit| hit.field_path.as_str()).filter(|path| path.contains("/@grid/")).collect();
    assert!(!grid.is_empty(), "the embedded grid's albedo category");
    let root = grid[0].split("/@grid/").next().unwrap_or_default();
    assert!(
        hits.iter().all(|hit| !hit.field_path.starts_with(&format!("{root}/")) || hit.field_path.contains("/@grid/")),
        "no raw field under {root} matches"
    );
    assert!(hits.iter().all(|hit| hit.kind != FindTargetKind::GridPlaceholder));
    // Filter Results keeps the grid showing, though no field of it matched.
    h.app.commands.send(SearchCommand::FindFilter(true));
    h.idle(10);
    // (Its black_point category, not albedo: that is in Find's box too.)
    assert!(h.painted.iter().any(|text| text == "black_point"), "the grid shows: {:?}", h.painted);
}

/// Runs Replace over the current tag: `text` looked for in `look_in`, every match
/// Replace can change set to `replacement`. The status line Replace left.
fn replace_all_in_current_tag(h: &mut Harness, text: &str, replacement: &str, look_in: FindLookIn) -> String {
    h.app.open_find();
    h.idle(2);
    h.app.commands.send(SearchCommand::FindMode(true));
    h.frame(Vec::new());
    let query = FindQuery { text: text.to_owned(), within: FindWithin::CurrentTag, look_in, ..h.app.search.find.query.clone() };
    h.app.commands.send(SearchCommand::FindChanged(query));
    h.app.commands.send(SearchCommand::FindRunSelection);
    h.frame(Vec::new());
    frames_until(h, "the search", |h| !h.app.search.find.busy());
    h.app.commands.send(SearchCommand::ReplacementChanged(replacement.to_owned()));
    h.app.commands.send(SearchCommand::Replace(true));
    h.idle(5);
    let status = h.app.model.status.to_string();
    h.app.commands.send(SearchCommand::FindMode(false));
    h.idle(2);
    status
}

/// The rows of the current tag's grid whose values hold `text`, as Find finds them.
fn grid_value_rows(h: &mut Harness, text: &str) -> Vec<String> {
    let values = FindLookIn { field_names: false, field_values: true, blocks: false };
    find_in_current_tag(h, text, values);
    h.app.search.find.occurrences.iter().map(|hit| hit.field_path.clone()).collect()
}

/// Replace on a shader page rewrites the values its text boxes and references hold,
/// as typing would: a bitmap's folder, a number, both undone in one step. Dropdowns,
/// and values the shader leaves at their defaults, are not matches Replace offers.
#[test]
fn replace_rewrites_a_shader_grids_values() {
    let mut h = Harness::new();
    let subtree = "objects/weapons/rifle/assault_rifle/shaders";
    let Some(key) = open_h3_kit_tag(&mut h, subtree, "assault_rifle.shader") else { return };
    let before = h.app.model.kits[h.app.model.active].parsed_tags[&key].tag().write_to_bytes().unwrap();
    let values = FindLookIn { field_names: false, field_values: true, blocks: false };
    let detail = ["@grid/ALBEDO/detail_map", "@grid/BUMP_MAPPING/bump_detail_map"];
    assert_eq!(grid_value_rows(&mut h, "battle_rifle"), detail);

    // Repoint the bitmaps from the battle rifle's folder.
    let status = replace_all_in_current_tag(&mut h, "battle_rifle", "assault_rifle", values);
    assert!(status.starts_with("Replaced 2"), "{status}");
    assert!(grid_value_rows(&mut h, "battle_rifle").is_empty());
    assert!(grid_value_rows(&mut h, "assault_rifle\\bitmaps\\gun_").len() == 2);

    // A number, in a constant function: what isn't one is refused, changing nothing.
    let unchanged = h.app.model.kits[h.app.model.active].parsed_tags[&key].tag().write_to_bytes().unwrap();
    let status = replace_all_in_current_tag(&mut h, "0.75", "most", values);
    assert!(status.contains("is not a number"), "{status}");
    let after = h.app.model.kits[h.app.model.active].parsed_tags[&key].tag().write_to_bytes().unwrap();
    assert!(after == unchanged, "a refused Replace changes nothing");
    let status = replace_all_in_current_tag(&mut h, "0.75", "0.6", values);
    assert!(status.starts_with("Replaced"), "{status}");
    let rows = grid_value_rows(&mut h, "0.6");
    assert!(rows.iter().any(|row| row.ends_with("/albedo_blend")), "{rows:?}");

    // A dropdown's option, and a bitmap left at its default, are found but not offered.
    let options = grid_value_rows(&mut h, "anisotropic");
    assert!(!options.is_empty());
    assert!(!grid_value_rows(&mut h, "gray_50_percent").is_empty());
    for (text, what) in [("anisotropic", "a dropdown"), ("gray_50_percent", "a default")] {
        replace_all_in_current_tag(&mut h, text, "x", values);
        assert!(!grid_value_rows(&mut h, text).is_empty(), "{what} is left alone");
    }

    h.app.undo_current_tag();
    h.app.undo_current_tag();
    let after = h.app.model.kits[h.app.model.active].parsed_tags[&key].tag().write_to_bytes().unwrap();
    assert!(after == before, "two undos restore the shader");
}

/// Replace reaches a particle's embedded shader grid as it does a shader page's.
#[test]
fn replace_rewrites_a_particles_embedded_shader_grid() {
    let mut h = Harness::new();
    let subtree = "objects/weapons/rifle/assault_rifle/fx/particles";
    let Some(_) = open_h3_kit_tag(&mut h, subtree, "muzzle_flash_long.particle") else { return };
    let values = FindLookIn { field_names: false, field_values: true, blocks: false };
    let bitmaps: Vec<String> = grid_value_rows(&mut h, ".bitmap");
    assert!(!bitmaps.is_empty(), "the particle's shader has bitmaps");
    let status = replace_all_in_current_tag(&mut h, ".bitmap", "_x.bitmap", values);
    assert!(status.starts_with("Replaced"), "{status}");
    let renamed = grid_value_rows(&mut h, "_x.bitmap");
    assert!(!renamed.is_empty() && renamed.iter().all(|path| path.contains("/@grid/")), "{renamed:?}");
}

/// A Halo 2 shader's own numbers and bitmaps are replaced in its parameters; its
/// template's defaults are found but left alone.
#[test]
fn replace_rewrites_a_halo2_shaders_parameters() {
    let mut h = Harness::new();
    let subtree = "objects/weapons/rifle/battle_rifle/shaders";
    let Some(_) = open_kit_tag(&mut h, GameId::Halo2, subtree, "battle_rifle_metal.shader") else { return };
    let values = FindLookIn { field_names: false, field_values: true, blocks: false };
    assert_eq!(grid_value_rows(&mut h, "0.85"), ["@grid/UNUSED PARAMETERS/env_brightness"]);
    let status = replace_all_in_current_tag(&mut h, "0.85", "0.9", values);
    assert!(status.starts_with("Replaced"), "{status}");
    assert_eq!(grid_value_rows(&mut h, "0.9"), ["@grid/UNUSED PARAMETERS/env_brightness"]);
    let status = replace_all_in_current_tag(&mut h, "battle_rifle_bump", "battle_rifle_dent", values);
    assert!(status.starts_with("Replaced 2"), "{status}");
    assert_eq!(grid_value_rows(&mut h, "battle_rifle_dent").len(), 2);
    // The template's default detail map is shown, not the shader's: left alone.
    replace_all_in_current_tag(&mut h, "default_detail", "x", values);
    assert_eq!(grid_value_rows(&mut h, "default_detail"), ["@grid/TEXTURE/detail_map"]);
}
