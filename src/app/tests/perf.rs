use crate::core::format::TagNameIndexExt as _;
use super::*;

// Frame-time baselines: whole application frames, run headless.
//
// Every scenario drives [`Baboon::run_frame`] — the body of
// `eframe::App::logic` then `App::ui` — on an egui context configured by
// [`Baboon::configure_context`], exactly as the window does, then
// tessellates the output as eframe would before handing it to the GPU. What
// is timed is therefore the CPU side of a real frame: input, every panel,
// the worker drain, the prefs throttle, autosave checks, and tessellation.
// The GPU upload and draw are not (there is no GPU here).
//
// All data is synthetic: tags are built from this repository's own
// `definitions/` schemas, never read from a kit, so this runs anywhere.
//
// Run (release is the number that matters; debug only proves it works):
//
// ```text
// cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
// ```
//
// Comparing against a baseline: run once on the commit to compare against
// and once on the change, on the same machine, quiet, with the same
// `BABOON_PERF_PPP`, appending to one CSV under two labels:
//
// ```text
// BABOON_PERF_LABEL=before BABOON_PERF_CSV=perf.csv cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
// BABOON_PERF_LABEL=after  BABOON_PERF_CSV=perf.csv cargo test --release perf_baseline -- --ignored --nocapture --test-threads=1
// ```
//
// then compare rows by `scenario`: `median_ms` and `p95_ms` for time, and
// the counter columns (rows laid out, labels built, ...) for work, which
// do not depend on the machine and should match exactly unless the change
// meant to alter them. A run on a loaded machine is noise; differences of
// a few percent in time are noise anyway. A failed scenario check (the
// state did not show what the scenario claims) fails the test; the
// numbers of the scenarios that passed are still printed.
//
// Environment:
// - `BABOON_PERF_WARMUP`  warm-up frames per scenario (default 20)
// - `BABOON_PERF_FRAMES`  measured frames per scenario (default 120)
// - `BABOON_PERF_ONLY`    comma-separated substrings; run only scenarios
//   whose name contains one of them
// - `BABOON_PERF_PPP`     pixels per point (default 1.0; 2.0 for Retina)
// - `BABOON_PERF_CSV`     append one CSV row per scenario to this file
// - `BABOON_PERF_LABEL`   the CSV's label column, e.g. `before` / `after`
// - `BABOON_PERF_REAL_TAG` `game|path/in/tags`, e.g.
//   `haloreach_mcc|levels/solo/m10/m10.scenario`: also time that tag from
//   the kit its game's `BLAM_TEST_*` variable names (tags folder),
//   collapsed, expanded and scrolling; skipped when unset
//
// Surviving a restructure: scenarios only describe *what is on screen*
// through the [`fixture`] module below, which is the one place that knows
// how app state is laid out (kits, documents, the terminal, caches). When
// that layout changes, only `fixture` needs porting; scenario definitions,
// measurement and reporting stay as they are, so before/after numbers stay
// comparable. The layout counters are `#[cfg(test)]` thread-locals the app
// already keeps; [`Counters`] is the one place that reads them.

// ---------------------------------------------------------------------------
// Scenarios
// ---------------------------------------------------------------------------

/// What one scenario puts on screen, and what each measured frame does.
struct Scenario {
    name: &'static str,
    what: &'static str,
    /// Build the state, and settle it over as many frames as it needs. Not
    /// timed.
    setup: fn(&mut Harness),
    /// The events for measured (and warm-up) frame `index`; may also change
    /// app state, as typing or streaming output would.
    step: fn(&mut Harness, usize) -> Vec<egui::Event>,
    /// Evidence the scenario showed what it claims, from the last frame.
    /// A scenario whose setup silently drew nothing would otherwise time an
    /// empty window and report it as a baseline. Runs after the measurement,
    /// so it may first run untimed frames to let background work land, as a
    /// search does.
    check: fn(&mut Harness, &Measured) -> Result<(), String>,
}

const MIDDLE_TAG: &str = "folder_20\\sub_05\\tag_075.biped";

fn no_events(_: &mut Harness, _: usize) -> Vec<egui::Event> {
    Vec::new()
}

fn setup_kit_60k(h: &mut Harness) {
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(40, 10, 150));
    h.idle(3);
}

/// The real tag `BABOON_PERF_REAL_TAG` names, as `game|path/in/tags`
/// (`haloreach_mcc|levels/solo/m10/m10.scenario`), from the kit its game's
/// `BLAM_TEST_*` variable points at.
const REAL_TAG: &str = "BABOON_PERF_REAL_TAG";

/// Load the [`REAL_TAG`] kit and open the tag in it, settled, its
/// sections collapsed.
fn setup_real_tag(h: &mut Harness) {
    let spec = std::env::var(REAL_TAG).unwrap_or_else(|_| panic!("{REAL_TAG} is not set"));
    let (game_id, rel) = spec
        .split_once('|')
        .unwrap_or_else(|| panic!("{REAL_TAG} should be game|path, not {spec:?}"));
    let game = GameId::from_id(game_id).unwrap_or_else(|| panic!("no game {game_id:?}"));
    let root = PathBuf::from(crate::core::test_kits::tag_path(game_id, ""));
    let names = TagNameIndex::load_game(&locate_definitions_root(), game).unwrap();
    let entries = crate::core::source::scan_folder_subtree_entries(
        &root,
        std::path::Path::new(""),
        &names,
    )
    .unwrap();
    let key = entries
        .iter()
        .find(|entry| entry.display_path == tag_path::from_input(rel))
        .unwrap_or_else(|| panic!("{rel} is not in {}", root.display()))
        .key
        .clone();
    h.app.install_loaded_source(LoadedSourceData {
        label: "perf".to_owned(),
        source: TagSource::LooseFolder {
            root,
            game: Some(game),
            definitions_root: locate_definitions_root(),
        },
        names,
        game: Some(game),
        tree: crate::core::source::build_tree(&entries),
        group_tree: crate::core::source::build_group_tree(&entries),
        all_entries: entries.clone().into(),
        entries: entries.into(),
        reverse_dependencies: None,
        initial_tag: None,
        key_hints: Default::default(),
        complete_scan: true,
        chosen_kit_layout: None,
    });
    // The periodic index refresh would rescan the kit mid-measurement.
    let active = h.app.model.active;
    h.app.model.kits[active].index_jobs.next_refresh_at = f64::INFINITY;
    h.idle(3);
    let ctx = h.ctx.clone();
    h.app.select_entry(key.clone(), &ctx);
    let started = Instant::now();
    while !h.app.model.kits[h.app.model.active]
        .parsed_tags
        .contains_key(&key)
    {
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            started.elapsed().as_secs() < 120,
            "{rel} took over 2 minutes to open"
        );
    }
    h.idle(5);
}

/// [`setup_real_tag`] with every section expanded.
fn setup_real_tag_expanded(h: &mut Harness) {
    setup_real_tag(h);
    let key = h.app.model.kits[h.app.model.active].open_tabs[0].clone();
    fixture::expand_all(&mut h.app, &key);
    h.idle(5);
}

/// The real tag's pane drew its fields.
fn real_tag_shown(h: &mut Harness, _: &Measured) -> Result<(), String> {
    let open = h.app.model.kits[h.app.model.active].open_tabs.len();
    (open == 1 && h.painted.len() > 20)
        .then_some(())
        .ok_or_else(|| format!("{open} tabs open, {} texts painted", h.painted.len()))
}

/// Every one of the 400 subfolders opened (by revealing a tag in each, the
/// way "Reveal in browser" does), then the middle tag revealed: 60,440 rows
/// expanded, the viewport in the middle of them.
fn setup_browser_expanded(h: &mut Harness) {
    setup_kit_60k(h);
    for top in 0..40 {
        for sub in 0..10 {
            // Spelled with `\` as the synthetic entries are: a `/` path
            // stays one segment, which matches only where the platform
            // happens to display `/`, so on Windows no folder opened.
            let key = fixture::entry_key(&format!(r"folder_{top:02}\sub_{sub:02}\tag_000.biped"));
            fixture::reveal(&mut h.app, &key);
            h.idle(2);
        }
    }
    fixture::reveal(&mut h.app, &fixture::entry_key(MIDDLE_TAG));
    h.idle(4);
}

fn setup_large_tag(h: &mut Harness) -> String {
    let (tag, _) = fixture::large_scenario(&[64, 8]);
    let path = "levels\\perf\\perf.scenario";
    let mut entries = fixture::synthetic_entries(4, 5, 50);
    entries.push(fixture::document_entry(path, &tag));
    fixture::install_kit(&mut h.app, entries);
    let key = fixture::open_document(&mut h.app, path, tag);
    h.idle(2);
    key
}

fn setup_large_tag_expanded(h: &mut Harness) {
    let key = setup_large_tag(h);
    fixture::expand_all(&mut h.app, &key);
    h.idle(3);
}

/// A field label painted once, partway down the tag pane, and where.
fn pane_label(h: &Harness) -> (String, f32) {
    h.painted_rects
        .iter()
        .filter(|(text, rect)| {
            rect.min.x > SCREEN.x * 0.3
                && rect.min.y > SCREEN.y * 0.4
                && rect.min.y < SCREEN.y * 0.7
                && text.chars().any(|c| c.is_alphabetic())
                && h.painted.iter().filter(|other| *other == text).count() == 1
        })
        .map(|(text, rect)| (text.clone(), rect.min.y))
        .next()
        .expect("a field label in the middle of the pane")
}

fn label_y(h: &Harness, label: &str) -> Option<f32> {
    h.painted_rects.iter().find(|(text, _)| text == label).map(|(_, rect)| rect.min.y)
}

/// Cancel in Save's changed-on-disk window closes it and leaves the
/// tag's banner, so the choice is still waiting.
#[test]
fn cancelling_the_disk_save_window_keeps_the_banner() {
    let mut h = Harness::new();
    loose_kit(&mut h);
    let path = loose_path(&h, r"objects\weapons\rifle\rifle.biped");
    let key = file_entry_key(&path);
    let now = DiskStamp::of_file(&path).unwrap();
    let kit = active_id(&h);
    h.app.model.kits[h.app.model.active]
        .disk
        .notices
        .insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
    h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
        kit,
        key: key.clone(),
        display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
        group_tag: crate::app::loose_fixture::group_tag(fixture::GAME, "biped"),
    });
    h.idle(3);
    assert!(h.painted_contains("Tag Changed on Disk"));

    h.click("Cancel", 0);
    h.idle(2);

    assert!(h.app.dialogs.get::<crate::app::documents::DiskSaveConfirm>().is_none());
    assert!(!h.painted_contains("Tag Changed on Disk"));
    assert!(h.app.model.kits[h.app.model.active].disk.notices.contains_key(&key));
}

/// The changed-on-disk banner sits above the scrolling fields: showing it
/// moves them down by its own height and no more, and answering it puts
/// them back. The scroll position itself is untouched.
#[test]
fn the_disk_banner_keeps_the_fields_scrolled_where_they_were() {
    let mut h = Harness::new();
    let key = setup_large_tag(&mut h);
    fixture::expand_all(&mut h.app, &key);
    h.idle(3);
    let over = egui::pos2(SCREEN.x * 0.6, SCREEN.y * 0.6);
    h.frame(vec![pointer_at(over)]);
    let (top_label, _) = pane_label(&h);
    for _ in 0..12 {
        h.frame(vec![pointer_at(over), wheel(-120.0)]);
    }
    h.idle(30);
    assert!(
        label_y(&h, &top_label).is_none_or(|y| y < SCREEN.y * 0.4),
        "the wheel did not scroll the pane"
    );
    let (label, before) = pane_label(&h);

    let file = temp_dir("disk-banner").join("perf.scenario");
    std::fs::write(&file, b"changed").unwrap();
    let now = DiskStamp::of_file(&file).unwrap();
    h.app.model.kits[h.app.model.active].disk.notices.insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
    h.idle(3);
    assert!(h.painted_contains("perf.scenario changed on disk. You have unsaved edits."));
    let shown = label_y(&h, &label).expect("the field stays on screen");
    let moved = shown - before;
    assert!((16.0..=48.0).contains(&moved), "the fields moved {moved} points under the banner");

    h.click("Keep My Edits", 0);
    h.idle(3);
    assert!(!h.painted_contains("changed on disk"), "the banner goes once answered");
    assert!(!h.app.model.kits[h.app.model.active].disk.notices.contains_key(&key));
    let back = label_y(&h, &label).expect("the field is still on screen");
    assert!((back - before).abs() < 1.0, "the fields return to {before}, not {back}");
}

/// Typing `tag_075`, deleting back to `t`, then `tag_14`: every frame is a
/// new query, so every frame re-filters all 60,000 entries.
const FILTER_KEYSTROKES: [&str; 16] = [
    "t", "ta", "tag", "tag_", "tag_0", "tag_07", "tag_075", "tag_07", "tag_0", "tag_", "tag", "ta",
    "tag", "tag_", "tag_1", "tag_14",
];

/// The last query typed filtered the tree. Typing a key a frame never lets
/// the search run: it waits out a 120 ms debounce, then runs on a worker. So
/// the check lets the last query's results land, untimed, and looks for a
/// row matching it besides the search field's own text, and for no empty
/// state.
fn filtered_tree_shows_matches(h: &mut Harness, _: &Measured) -> Result<(), String> {
    let query = h.app.views[h.app.model.kits[h.app.model.active].id].browser.filter.clone();
    let deadline = Instant::now() + WORKER_WAIT;
    while h.painted_contains("Searching…") && Instant::now() < deadline {
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    h.idle(2);
    let matching = h.painted.iter().filter(|text| text.contains(query.as_str())).count();
    (matching >= 2 && !h.painted_contains("No matching results"))
        .then_some(())
        .ok_or_else(|| format!("the tree showed no match for {query:?}: {:?}", h.painted))
}

fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "real_tag_collapsed",
            what: "the BABOON_PERF_REAL_TAG tag open, sections collapsed, no input",
            setup: setup_real_tag,
            step: no_events,
            check: real_tag_shown,
        },
        Scenario {
            name: "real_tag_expanded",
            what: "the BABOON_PERF_REAL_TAG tag open, every section expanded, no input",
            setup: setup_real_tag_expanded,
            step: no_events,
            check: real_tag_shown,
        },
        Scenario {
            name: "real_tag_expanded_wheel",
            what: "the BABOON_PERF_REAL_TAG tag expanded, mouse wheel over the fields every frame",
            setup: setup_real_tag_expanded,
            step: |_, index| vec![pointer_at(PANE_POINT), wheel(ping_pong_wheel(index))],
            check: real_tag_shown,
        },
        Scenario {
            name: "idle_welcome",
            what: "no kit loaded; the welcome screen",
            setup: |h| h.idle(3),
            step: no_events,
            check: |h, _| {
                (!h.painted.is_empty())
                    .then_some(())
                    .ok_or_else(|| "nothing was painted".to_owned())
            },
        },
        Scenario {
            name: "idle_kit_60k",
            what: "60,000-tag kit loaded, folders collapsed, no tabs, no input",
            setup: setup_kit_60k,
            step: no_events,
            check: |h, _| {
                h.painted_contains("folder_00")
                    .then_some(())
                    .ok_or_else(|| "browser did not show folder_00".to_owned())
            },
        },
        Scenario {
            name: "browser_60k_expanded_static",
            what: "60,440 rows expanded, viewport at the middle, no input",
            setup: setup_browser_expanded,
            step: no_events,
            check: |h, _| {
                h.painted_contains("tag_075")
                    .then_some(())
                    .ok_or_else(|| format!("{MIDDLE_TAG} not in view after reveal"))
            },
        },
        Scenario {
            name: "browser_60k_wheel_scroll",
            what: "60,440 rows expanded, mouse wheel over the browser every frame",
            setup: setup_browser_expanded,
            step: |_, index| vec![pointer_at(BROWSER_POINT), wheel(ping_pong_wheel(index))],
            check: |_, measured| measured.scrolled(),
        },
        Scenario {
            name: "browser_filter_typing",
            what: "60,000-tag kit, the search query changes every frame",
            setup: setup_kit_60k,
            step: |h, index| {
                fixture::set_filter(
                    &mut h.app,
                    FILTER_KEYSTROKES[index % FILTER_KEYSTROKES.len()],
                );
                Vec::new()
            },
            check: filtered_tree_shows_matches,
        },
        Scenario {
            name: "tag_pane_scenario_static",
            what: "H3 scenario, every block 64 elements (first element's blocks 8), collapsed defaults, no input",
            setup: |h| {
                setup_large_tag(h);
            },
            step: no_events,
            check: |h, _| {
                h.painted_contains("perf.scenario")
                    .then_some(())
                    .ok_or_else(|| "the scenario tab did not draw".to_owned())
            },
        },
        Scenario {
            name: "tag_pane_scenario_expanded_static",
            what: "same scenario after Expand All, no input",
            setup: setup_large_tag_expanded,
            step: no_events,
            check: |h, _| {
                h.painted_contains("perf.scenario")
                    .then_some(())
                    .ok_or_else(|| "the scenario tab did not draw".to_owned())
            },
        },
        Scenario {
            name: "tag_pane_scenario_expanded_scroll",
            what: "same scenario after Expand All, mouse wheel over the pane every frame",
            setup: setup_large_tag_expanded,
            step: |_, index| vec![pointer_at(PANE_POINT), wheel(ping_pong_wheel(index))],
            check: |_, measured| measured.scrolled(),
        },
        Scenario {
            name: "shader_editor",
            what: "H3 shader: 12 categories x 4 options, 12 parameters per option (memoized model)",
            setup: |h| {
                let shader = fixture::synthetic_shader(12);
                let path = "shaders\\perf.shader";
                let mut entries = fixture::synthetic_entries(4, 5, 50);
                entries.push(fixture::document_entry(path, &shader));
                fixture::install_kit(&mut h.app, entries);
                fixture::install_render_method(&mut h.app, &shader, 12, 4, 12);
                fixture::open_document(&mut h.app, path, shader);
                Counters::reset();
                h.idle(3);
            },
            step: no_events,
            check: |h, _| {
                h.painted_contains("PERF_CATEGORY_0")
                    .then_some(())
                    .ok_or_else(|| "the shader grid did not draw (raw-field fallback?)".to_owned())
            },
        },
        Scenario {
            name: "sound_player_ce_inline",
            what: "Halo CE sound, 24 permutations x 10 s inline PCM, player + waveform, no input",
            setup: |h| {
                let sound = fixture::synthetic_ce_sound(24, 10.0);
                let path = "sound\\perf\\perf.sound";
                let mut entries = fixture::synthetic_entries(4, 5, 50);
                entries.push(fixture::document_entry(path, &sound));
                fixture::install_kit_for_game(&mut h.app, entries, "haloce_mcc");
                fixture::open_document(&mut h.app, path, sound);
                // The idle player asks the audio worker for its waveform;
                // give the decode time to land.
                for _ in 0..20 {
                    h.idle(1);
                    std::thread::sleep(Duration::from_millis(25));
                }
            },
            step: no_events,
            check: |h, _| {
                // The clip's length is read from its inline samples: proof the
                // player found 10 s of PCM, not an empty tag.
                // The permutation picker counts the 24 beside the first.
                (h.painted.iter().any(|text| text == "(24)") && h.painted_contains("/ 0:10.000"))
                    .then_some(())
                    .ok_or_else(|| "the sound player did not find the inline samples".to_owned())
            },
        },
        Scenario {
            name: "loose_kit_browser",
            what: "a small loose kit on disk, browser shown, no input (its tool and launch checks stat once a second)",
            setup: |h| {
                loose_kit(h);
                h.idle(3);
            },
            step: no_events,
            check: |h, _| {
                h.painted_contains("objects")
                    .then_some(())
                    .ok_or_else(|| "the loose kit's browser did not draw".to_owned())
            },
        },
        Scenario {
            name: "string_list_row_copied",
            what: "H3 string list open with a row copied (copy mode on), no input",
            setup: setup_string_row_copied,
            step: no_events,
            check: |h, _| {
                (crate::app::editor::string_row_clipboard::active(&h.ctx).is_some()
                    && h.painted_contains("Smoke string"))
                .then_some(())
                .ok_or_else(|| "the copied row is not on screen in copy mode".to_owned())
            },
        },
        Scenario {
            name: "string_list_menu_open",
            what: "H3 string list with a row copied and its row menu held open, no input",
            setup: |h| {
                setup_string_row_copied(h);
                right_click(h, "Smoke string");
            },
            step: no_events,
            check: |h, _| {
                h.painted_contains("Paste")
                    .then_some(())
                    .ok_or_else(|| "the row menu is not open".to_owned())
            },
        },
        Scenario {
            name: "terminal_20k_static",
            what: "terminal open at the bottom of 20,000 lines (the app's cap), no input",
            setup: |h| {
                fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
                fixture::open_terminal(&mut h.app, (0..20_000).map(fixture::terminal_line));
                h.idle(4);
            },
            step: no_events,
            check: |h, _| {
                h.painted_contains("19999: ")
                    .then_some(())
                    .ok_or_else(|| "the last terminal line is not in view".to_owned())
            },
        },
        Scenario {
            name: "terminal_20k_streaming",
            what: "terminal at its 20,000-line cap, one new line and autoscroll every frame",
            setup: |h| {
                fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
                fixture::open_terminal(&mut h.app, (0..20_000).map(fixture::terminal_line));
                h.idle(4);
            },
            step: |h, index| {
                h.app.terminal_mut().push_line(fixture::terminal_line(1_000_000 + index));
                Vec::new()
            },
            check: |h, _| {
                // Autoscroll lands a frame after the line arrives, so the
                // newest line itself may be just below the view; one of the
                // last few streamed ones must be in it (scroll animation trails a
                // line-per-frame stream by ~3 lines).
                let last = fixture::last_terminal_line(&h.app).unwrap_or_default();
                let newest: usize = last
                    .split(':')
                    .next()
                    .and_then(|number| number.parse().ok())
                    .unwrap_or_default();
                (newest >= 1_000_000
                    && (newest - 8..=newest).any(|n| h.painted_contains(&format!("{n}: "))))
                .then_some(())
                .ok_or_else(|| format!("none of the newest lines (to {newest}) is in view"))
            },
        },
    ]
}

// ---------------------------------------------------------------------------
// Measurement and report
// ---------------------------------------------------------------------------

struct Measured {
    samples: Vec<FrameSample>,
    /// Painted text of the first and last measured frames.
    first_painted: Vec<String>,
    last_painted: Vec<String>,
}

impl Measured {
    /// For scroll scenarios: the view changed while measuring.
    fn scrolled(&self) -> Result<(), String> {
        (self.first_painted != self.last_painted)
            .then_some(())
            .ok_or_else(|| "the wheel did not move the view".to_owned())
    }

    fn millis(&self, of: impl Fn(&FrameSample) -> Duration) -> Vec<f64> {
        let mut values: Vec<f64> = self
            .samples
            .iter()
            .map(|sample| of(sample).as_secs_f64() * 1000.0)
            .collect();
        values.sort_by(|a, b| a.partial_cmp(b).unwrap());
        values
    }

    fn mean_counter(&self, of: impl Fn(&Counters) -> usize) -> f64 {
        let total: usize = self.samples.iter().map(|sample| of(&sample.counters)).sum();
        total as f64 / self.samples.len().max(1) as f64
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len().max(1) as f64
}

/// Nearest-rank percentile of sorted `values`.
fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0) * values.len() as f64).ceil() as usize;
    values[rank.clamp(1, values.len()) - 1]
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn run_scenario(scenario: &Scenario, warmup: usize, frames: usize) -> (Measured, Duration) {
    let setup_started = Instant::now();
    let mut harness = Harness::new();
    (scenario.setup)(&mut harness);
    // No hover unless a step puts the pointer somewhere: a pointer resting
    // on a field raises its tooltip after a delay, which would time the
    // tooltip rather than the scenario.
    harness.frame(vec![egui::Event::PointerGone]);
    let setup = setup_started.elapsed();
    for index in 0..warmup {
        let events = (scenario.step)(&mut harness, index);
        harness.frame(events);
    }
    let mut samples = Vec::with_capacity(frames);
    let mut first_painted = Vec::new();
    for index in 0..frames {
        let events = (scenario.step)(&mut harness, warmup + index);
        samples.push(harness.frame(events));
        if index == 0 {
            first_painted = harness.painted.clone();
        }
    }
    let measured = Measured {
        samples,
        first_painted,
        last_painted: harness.painted.clone(),
    };
    if std::env::var_os("BABOON_PERF_DUMP").is_some() {
        eprintln!(
            "[perf] {}: last frame painted {} texts: {:?}",
            scenario.name,
            harness.painted.len(),
            harness.painted
        );
    }
    if let Err(problem) = (scenario.check)(&mut harness, &measured) {
        panic!("{}: {problem}", scenario.name);
    }
    (measured, setup)
}

/// Frame-time table for every scenario. `#[ignore]`d: it takes minutes in a
/// debug build and its numbers mean nothing there or on a busy machine.
#[test]
#[ignore]
fn perf_baseline() {
    let warmup = env_usize("BABOON_PERF_WARMUP", 20);
    let frames = env_usize("BABOON_PERF_FRAMES", 120).max(1);
    let only: Vec<String> = std::env::var("BABOON_PERF_ONLY")
        .map(|value| value.split(',').map(str::trim).map(str::to_owned).collect())
        .unwrap_or_default();
    let label = std::env::var("BABOON_PERF_LABEL").unwrap_or_default();
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let ppp = Harness::new().pixels_per_point;

    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for scenario in scenarios() {
        if !only.is_empty()
            && !only
                .iter()
                .any(|part| scenario.name.contains(part.as_str()))
        {
            continue;
        }
        if scenario.name.starts_with("real_tag") && std::env::var_os(REAL_TAG).is_none() {
            eprintln!("[perf] {} skipped: {REAL_TAG} is not set", scenario.name);
            continue;
        }
        eprintln!("[perf] {} — {}", scenario.name, scenario.what);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_scenario(&scenario, warmup, frames)
        }));
        match result {
            Ok((measured, setup)) => rows.push((scenario.name, measured, setup)),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "panicked".to_owned());
                eprintln!("[perf] {} FAILED: {message}", scenario.name);
                failures.push(format!("{}: {message}", scenario.name));
            }
        }
    }

    eprintln!();
    eprintln!(
        "Baboon frame-time baseline — {profile} build, {warmup} warm-up + {frames} measured frames, \
     {}x{} points @ {ppp} ppp{}",
        SCREEN.x,
        SCREEN.y,
        if label.is_empty() {
            String::new()
        } else {
            format!(", label `{label}`")
        }
    );
    eprintln!(
        "{:<34} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} | {:>8} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6} {:>8} | {:>8}",
        "scenario",
        "frames",
        "mean",
        "median",
        "p95",
        "max",
        "run",
        "tess",
        "treeRows",
        "fnPrev",
        "ddLbl",
        "termLn",
        "shader",
        "disk",
        "clip",
        "allocs",
        "setup s"
    );
    let csv_path = std::env::var("BABOON_PERF_CSV").ok();
    let mut csv = String::new();
    for (name, measured, setup) in &rows {
        let total = measured.millis(FrameSample::total);
        let run = measured.millis(|sample| sample.run);
        let tess = measured.millis(|sample| sample.tessellate);
        let line = format!(
            "{:<34} {:>6} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} | {:>8.1} {:>7.1} {:>7.1} {:>7.1} {:>6.2} {:>6.2} {:>6.2} {:>8.1} | {:>8.1}",
            name,
            measured.samples.len(),
            mean(&total),
            percentile(&total, 50.0),
            percentile(&total, 95.0),
            total.last().copied().unwrap_or_default(),
            mean(&run),
            mean(&tess),
            measured.mean_counter(|c| c.tree_rows),
            measured.mean_counter(|c| c.function_previews),
            measured.mean_counter(|c| c.dropdown_labels),
            measured.mean_counter(|c| c.terminal_lines),
            measured.mean_counter(|c| c.shader_models),
            measured.mean_counter(|c| c.disk_probes),
            measured.mean_counter(|c| c.clipboard_reads),
            measured.mean_counter(|c| c.allocations),
            setup.as_secs_f64(),
        );
        eprintln!("{line}");
        let _ = writeln!(csv, "{label},{profile},{ppp},{name},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.4},{:.2},{:.2},{:.2},{:.2},{:.3},{:.3},{:.3},{:.1}",
            measured.samples.len(),
            mean(&total),
            percentile(&total, 50.0),
            percentile(&total, 95.0),
            total.last().copied().unwrap_or_default(),
            mean(&run),
            mean(&tess),
            measured.mean_counter(|c| c.tree_rows),
            measured.mean_counter(|c| c.function_previews),
            measured.mean_counter(|c| c.dropdown_labels),
            measured.mean_counter(|c| c.terminal_lines),
            measured.mean_counter(|c| c.shader_models),
            measured.mean_counter(|c| c.disk_probes),
            measured.mean_counter(|c| c.clipboard_reads),
            measured.mean_counter(|c| c.allocations),);
    }
    eprintln!(
        "(ms per frame; run = ctx.run around Baboon::run_frame, tess = ctx.tessellate; counters are per-frame means)"
    );
    if let Some(path) = csv_path {
        use std::io::Write;
        let exists = std::path::Path::new(&path).exists();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .expect("open BABOON_PERF_CSV");
        if !exists {
            writeln!(
                file,
                "label,profile,ppp,scenario,frames,mean_ms,median_ms,p95_ms,max_ms,run_ms,tess_ms,\
             tree_rows,function_previews,dropdown_labels,terminal_lines,shader_models,\
             disk_probes,clipboard_reads,allocations"
            )
            .unwrap();
        }
        file.write_all(csv.as_bytes()).unwrap();
        eprintln!("appended to {path}");
    }
    assert!(failures.is_empty(), "scenarios failed: {failures:#?}");
}

// ---------------------------------------------------------------------------
// The counters' disagreeing cases
// ---------------------------------------------------------------------------
//
// A column that can only ever read 0 proves nothing, so each work counter the
// harness reports is shown here to count a frame that does the work.

/// The `disk` column sees a draw that touches the disk: a loose kit's browser
/// re-asks whether its tools and launch targets exist once a second (through
/// `is_file_cached`), so a second and a half of frames probes on some and not
/// on the frames in between.
#[test]
fn the_disk_counter_sees_a_loose_kit_recheck_its_files_once_a_second() {
    let mut h = Harness::new();
    loose_kit(&mut h);
    h.idle(3);
    let probes: Vec<usize> = (0..90).map(|_| h.frame(Vec::new()).counters.disk_probes).collect();
    let probing = probes.iter().filter(|&&count| count > 0).count();
    assert!(probing > 0, "90 frames of a loose kit's browser counted no probe");
    assert!(
        probing <= 3,
        "the browser's file checks are cached for a second, yet {probing} of 90 frames probed: {probes:?}"
    );
}

/// The other side: an in-memory kit has no file to ask about.
#[test]
fn an_in_memory_kit_frame_counts_no_disk_probe() {
    let mut h = Harness::new();
    setup_kit_60k(&mut h);
    let probes: usize = (0..90).map(|_| h.frame(Vec::new()).counters.disk_probes).sum();
    assert_eq!(probes, 0);
}

/// The `allocs` column counts the UI thread's allocations during the frame,
/// which any drawn frame makes some of (egui's shapes, if nothing else).
#[test]
fn the_allocation_counter_sees_a_frame_allocate() {
    let mut h = Harness::new();
    setup_kit_60k(&mut h);
    let sample = h.frame(Vec::new());
    assert!(sample.counters.allocations > 0, "a whole frame allocated nothing");
}

/// Copy the open string list's first row, as its context menu's Copy does.
fn copy_first_string_row(h: &mut Harness) {
    use crate::app::editor::string_row_clipboard::{RowAction, RowCommand, RowDocument, RowRequest};
    let key = fixture::entry_key(STRING_TAG);
    let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
    let command = RowCommand {
        document: RowDocument { kit: active_id(h), key, id: doc.id },
        revision: None,
        confirmed: false,
        cut_token: None,
        request: RowRequest {
            action: RowAction::Copy { cut: false },
            selected: [0].into_iter().collect(),
            language: 0,
            scope: "perf".to_owned(),
        },
    };
    h.app.apply_string_row_command(command, &h.ctx);
}

/// What another application's copy looks like to the string-row clipboard in
/// a test build.
fn copy_elsewhere(h: &Harness, text: &str) {
    h.ctx.data_mut(|data| {
        data.insert_temp(egui::Id::unique("test string row clipboard"), text.to_owned());
    });
}

/// The `clip` column sees a frame read the clipboard: with rows copied and the
/// list on screen, a copy made in another application is noticed, which takes
/// a read, and it ends the copy mode.
#[test]
fn the_clipboard_counter_sees_a_copy_made_elsewhere_get_read() {
    let mut h = Harness::new();
    string_kit(&mut h);
    h.idle(3);
    copy_first_string_row(&mut h);
    h.idle(3);
    assert!(
        crate::app::editor::string_row_clipboard::active(&h.ctx).is_some(),
        "the copy did not start the copy mode"
    );
    copy_elsewhere(&h, "something else");
    let reads: usize = (0..30).map(|_| h.frame(Vec::new()).counters.clipboard_reads).sum();
    assert!(reads > 0, "half a second of frames never read the changed clipboard");
    assert!(
        crate::app::editor::string_row_clipboard::active(&h.ctx).is_none(),
        "the copy mode outlived a clipboard that no longer holds its rows"
    );
}

/// Right-click the first painting of `text`, sliding onto it first, and let
/// the menu open.
fn right_click(h: &mut Harness, text: &str) {
    let target = h
        .painted_rects
        .iter()
        .find(|(painted, _)| painted == text)
        .map(|(_, rect)| rect.center())
        .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", h.painted));
    let button = |pressed| egui::Event::PointerButton {
        pos: target,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for step in 1..=3 {
        h.frame(vec![pointer_at(target - egui::vec2(30.0, 30.0) * (3 - step) as f32 / 3.0)]);
    }
    h.frame(vec![button(true)]);
    h.frame(vec![button(false)]);
    h.idle(2);
}

/// The string list open with its first row copied, settled.
fn setup_string_row_copied(h: &mut Harness) {
    string_kit(h);
    h.idle(3);
    copy_first_string_row(h);
    h.idle(3);
}

/// Copy mode lets the app idle: after a row Copy, with the list on screen,
/// idle frames read no clipboard and schedule no repaint of their own (it used
/// to read the clipboard and wake four times a second until Escape).
#[test]
fn copied_string_rows_leave_the_app_idle() {
    use crate::app::editor::string_row_clipboard as row_clipboard;
    let mut h = Harness::new();
    setup_string_row_copied(&mut h);
    // The copied row's marching border repaints at 30 Hz while it is on
    // screen, on purpose; with the row out of view (no rows held here, as
    // when they are scrolled away) nothing in copy mode should.
    let mut active = (*row_clipboard::active(&h.ctx).expect("the copy started copy mode")).clone();
    active.indices.clear();
    row_clipboard::set_active(&h.ctx, active);
    h.idle(3);
    let reads: usize = (0..60).map(|_| h.frame(Vec::new()).counters.clipboard_reads).sum();
    assert_eq!(reads, 0, "60 idle frames in copy mode read the clipboard");
    assert!(
        h.repaint_delay > Duration::from_millis(250),
        "copy mode keeps the app awake: the frame asked to repaint in {:?}",
        h.repaint_delay
    );
    assert!(row_clipboard::active(&h.ctx).is_some());

    // Coming back to the window is when another program may have copied: one read.
    let sample = h.frame(vec![egui::Event::WindowFocused(true)]);
    assert_eq!(sample.counters.clipboard_reads, 1, "regaining focus should check the clipboard once");
    assert!(row_clipboard::active(&h.ctx).is_some(), "our rows are still there");
}

/// An open row menu reads the clipboard once, however long it stays open.
#[test]
fn an_open_string_row_menu_reads_the_clipboard_once() {
    let mut h = Harness::new();
    setup_string_row_copied(&mut h);
    right_click(&mut h, "Smoke string");
    assert!(h.painted_contains("Paste"), "the row menu did not open: {:?}", h.painted);
    let reads: usize = (0..30).map(|_| h.frame(Vec::new()).counters.clipboard_reads).sum();
    assert!(h.painted_contains("Paste"), "the row menu closed while idle");
    assert_eq!(reads, 0, "30 frames of an open menu re-read the clipboard");
    // And a copy made elsewhere reaches the open menu.
    copy_elsewhere(&h, "other_id\tother text");
    let reads: usize = (0..5).map(|_| h.frame(Vec::new()).counters.clipboard_reads).sum();
    assert!(reads >= 1, "the menu never read the changed clipboard");
}
