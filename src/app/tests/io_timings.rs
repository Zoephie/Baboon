//! One-shot timings: calls the app makes once per action (a navigation, a
//! dialog opening, a refresh landing), timed on real kits in a release build.
//!
//! Each `#[ignore]`d test below loads one kit the way the app does and times
//! the calls the audit's measurement plan (M2) lists, one row per call:
//! `call,kit,input,ms,count`, printed and appended to `BABOON_IO_CSV` when it
//! is set. Nothing here asserts a time; a test fails only when the state it
//! times is not what it claims (no tag found, a dialog that did not open).
//!
//! Run:
//!
//! ```text
//! BLAM_TEST_H2EK=… BLAM_TEST_H3EK=… BLAM_TEST_HREK=… BABOON_IO_CSV=io.csv \
//!   cargo test --release io_timings -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The `BLAM_TEST_*` variables name each kit's `tags` folder. A test whose
//! variable is unset says `skipped:` and times nothing, so a run that meant
//! to time it can be seen to have failed.
//!
//! The file system cache is whatever the machine left: a call that reads the
//! disk is timed warm unless the kit was not touched since boot. The kit
//! loads (scan, folder tree, reference index) are timed too, for scale; they
//! run on workers in the app.

use super::*;
use crate::app::editor::shader::grid_forms::{GridForms, load_grid_forms};

/// The timed rows of one test, printed and written as they come.
struct Rows {
    test: &'static str,
    rows: Vec<String>,
}

impl Rows {
    fn new(test: &'static str) -> Self {
        Self { test, rows: Vec::new() }
    }

    /// Record `call` on `kit`'s `input` as taking `elapsed`, with `count`
    /// (what the call produced, where that says how much work it did).
    fn add(&mut self, call: &str, kit: &str, input: &str, elapsed: Duration, count: Option<usize>) {
        let ms = elapsed.as_secs_f64() * 1000.0;
        let count = count.map(|count| count.to_string()).unwrap_or_default();
        eprintln!("[io] {:<52} {:<8} {:>12.3} ms  count {:<8} {input}", call, kit, ms, count);
        // Quoted: an input is a path, which may hold a comma.
        self.rows.push(format!("{call},{kit},\"{}\",{ms:.3},{count}", input.replace('"', "'")));
    }

    /// Time `run`, record it, and hand back what it made.
    fn time<T>(&mut self, call: &str, kit: &str, input: &str, count: impl Fn(&T) -> Option<usize>, run: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let made = run();
        let elapsed = started.elapsed();
        self.add(call, kit, input, elapsed, count(&made));
        made
    }

    /// A row that could not be timed, and why.
    fn blocked(&mut self, call: &str, kit: &str, why: &str) {
        eprintln!("[io] {call:<52} {kit:<8} blocked: {why}");
        self.rows.push(format!("{call},{kit},\"blocked: {}\",,", why.replace('"', "'")));
    }
}

impl Drop for Rows {
    fn drop(&mut self) {
        let Ok(path) = std::env::var("BABOON_IO_CSV") else { return };
        use std::io::Write;
        let exists = std::path::Path::new(&path).exists();
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("open BABOON_IO_CSV");
        if !exists {
            writeln!(file, "test,call,kit,input,ms,count").unwrap();
        }
        for row in &self.rows {
            writeln!(file, "{},{row}", self.test).unwrap();
        }
        eprintln!("[io] {}: appended {} rows to {path}", self.test, self.rows.len());
    }
}

/// The tags folder `var` names, or `None` (said, as `skipped:`) when unset.
fn kit(var: &str, test: &str) -> Option<PathBuf> {
    match std::env::var(var) {
        Ok(root) => Some(PathBuf::from(root.replace('/', std::path::MAIN_SEPARATOR_STR))),
        Err(_) => {
            eprintln!("skipped: {test}: {var} is not set");
            None
        }
    }
}

/// The loose source a kit's tags folder loads as.
fn loose_source(root: &std::path::Path, game: GameId) -> TagSource {
    TagSource::LooseFolder { root: root.to_owned(), game: Some(game), definitions_root: locate_definitions_root() }
}

/// A whole kit, loaded as the app loads a folder once its full scan and its
/// reference index are in, each step timed. Its folder tree is handed over
/// to the one install.
struct LoadedKit {
    root: PathBuf,
    names: TagNameIndex,
    entries: Vec<TagEntry>,
    tree: TagTree,
    index: crate::core::source::TagDependencies,
}

fn load_kit(rows: &mut Rows, label: &str, root: &std::path::Path, game: GameId) -> LoadedKit {
    let definitions = locate_definitions_root();
    let names = rows.time("TagNameIndex::load_game", label, "", |_| None, || TagNameIndex::load_game(&definitions, game).unwrap());
    let entries = rows.time("scan_folder_subtree_entries (whole kit; worker)", label, &root.display().to_string(), |entries: &Vec<TagEntry>| Some(entries.len()), || {
        crate::core::source::scan_folder_subtree_entries(root, std::path::Path::new(""), &names).unwrap()
    });
    let tree = rows.time("build_folder_directory_tree", label, &root.display().to_string(), |_| None, || {
        crate::core::source::build_folder_directory_tree(root).unwrap()
    });
    let source = loose_source(root, game);
    let (index, unanswered) = rows.time("build_reverse_dependency_index_parallel (worker)", label, "", |(_, unanswered): &(_, usize)| Some(*unanswered), || {
        crate::app::references::build_reverse_dependency_index_parallel(&source, &entries, |_| {})
    });
    eprintln!("[io] {label}: {} tags, {unanswered} unreadable for the reference index", entries.len());
    LoadedKit { root: root.to_owned(), names, entries, tree, index }
}

impl LoadedKit {
    /// Install the kit as the app's active one: full scan, folder tree and
    /// reference index all in, the periodic refresh held off.
    fn install(&mut self, app: &mut Baboon, game: GameId, extra: Vec<TagEntry>) {
        let mut entries = self.entries.clone();
        entries.extend(extra);
        app.install_loaded_source(LoadedSourceData {
            // Taken: a tree is not `Clone`, and each kit installs once.
            tree: std::mem::take(&mut self.tree),
            reverse_dependencies: Some(std::sync::Arc::new(self.index.clone())),
            complete_scan: true,
            ..LoadedSourceData::for_entries(format!("{game:?}"), loose_source(&self.root, game), Some(game), self.names.clone(), entries)
        });
        let active = app.model.active;
        app.model.kits[active].index_jobs.next_refresh_at = f64::INFINITY;
    }

    fn entry(&self, rel: &str) -> &TagEntry {
        let wanted = crate::core::tag_path::comparable(rel);
        self.entries
            .iter()
            .find(|entry| crate::core::tag_path::comparable(&entry.display_path) == wanted)
            .unwrap_or_else(|| panic!("{rel} is not in {}", self.root.display()))
    }
}

/// Halo 3: the browser's reference queries, the kit names' clone, a refresh
/// landing, Port's template walk, a cold shader editor model, the Paks probe,
/// the FMOD banks' first open and Recompile's scenario scan.
#[test]
#[ignore = "a timing probe; run with BLAM_TEST_H3EK, --release and --nocapture"]
fn io_timings_halo3() {
    let Some(root) = kit("BLAM_TEST_H3EK", "io_timings_halo3") else { return };
    let mut rows = Rows::new("io_timings_halo3");
    let label = "h3ek";

    // WP11-a-S3-01: the Paks probe, on the kit root and its tags folder.
    let kit_root = root.parent().expect("the kit root above tags").to_owned();
    for path in [&kit_root, &root] {
        rows.time("find_paks_dir (WP11-a-S3-01)", label, &path.display().to_string(), |found: &Option<PathBuf>| Some(found.is_some() as usize), || {
            crate::core::source::find_paks_dir(path)
        });
        // What Load Folder asks now: a folder in a kit is not searched.
        rows.time("paks_dir_for_folder (Load Folder's probe; WP11-a-S3-01)", label, &path.display().to_string(), |found: &Option<PathBuf>| Some(found.is_some() as usize), || {
            crate::app::kits::loading::paks_dir_for_folder(path, &[])
        });
    }

    // WP11a-05: the first open of the kit's FMOD banks, as `ensure_banks` does
    // on the first play, at the default (no) language.
    let _ = rows.time("SoundBanks::open_pc_language (ensure_banks first open; WP11a-05)", label, "fmod/pc, default language", |opened: &Result<_, _>| Some(opened.is_ok() as usize), || {
        blam_tags::audio::SoundBanks::open_pc_language(&root, None)
    });

    let mut loaded = load_kit(&mut rows, label, &root, GameId::Halo3);

    // Recompile's scan (WP11b-29) runs for a script tag; H3EK ships none, so
    // one is listed beside 100_citadel's scenario, naming no file. The scan
    // reads every scenario in that folder to find the one listing it; none
    // does, so Recompile stops there with its error and launches nothing.
    let script_rel = r"levels\solo\100_citadel\scripts\perf_probe.hs_source_file";
    let script = TagEntry {
        key: root.join("levels/solo/100_citadel/scripts/perf_probe.hs_source_file").display().to_string(),
        display_path: script_rel.to_owned(),
        group_tag: u32::from_be_bytes(*b"hsc*"),
        group_name: Some("hs_source_file".into()),
        location: TagEntryLocation::LooseFile(root.join("levels/solo/100_citadel/scripts/perf_probe.hs_source_file")),
    };
    let script_key = script.key.clone();
    let mut h = Harness::new();
    loaded.install(&mut h.app, GameId::Halo3, vec![script]);
    h.idle(3);
    let active = h.app.model.active;

    // WP10b-05: the kit's group names, cloned as the copy import does.
    let names = &h.app.model.kits[active].names;
    rows.time("TagNameIndex clone (kit names; WP10b-05)", label, "", |_| None, || names.clone());

    // WP08b-35: the Content Explorer's two queries, on a widely referenced
    // tag, a mission scenario and a weapon.
    for rel in ["shaders/shader.render_method_definition", "levels/solo/100_citadel/100_citadel.scenario", "objects/weapons/rifle/assault_rifle/assault_rifle.weapon"] {
        let entry = loaded.entry(rel).clone();
        rows.time("Model::references_to_entry (WP08b-35)", label, rel, |found: &Option<Vec<TagEntry>>| found.as_ref().map(Vec::len), || {
            h.app.model.references_to_entry(&entry)
        });
        rows.time("Model::children_of_entry (WP08b-35)", label, rel, |(children, _, _): &(Vec<TagEntry>, Vec<String>, bool)| Some(children.len()), || {
            h.app.model.children_of_entry(&entry.key)
        });
    }

    // WP11b-29: Recompile's synchronous scenario scan.
    let ctx = h.ctx.clone();
    rows.time("recompile_script scenario scan (WP11b-29)", label, "levels/solo/100_citadel (3 scenarios read)", |_| None, || {
        h.app.recompile_script(&script_key, &ctx)
    });
    // The scan itself now runs on a worker: what was timed above is the UI
    // thread's part. The worker's answer lands within a few frames.
    let scanned = Instant::now();
    let deadline = scanned + Duration::from_secs(60);
    let stopped = |h: &Harness| {
        let status = format!("{:?}", h.app.model.status);
        status.contains("lists this script") || status.contains("No scenario")
    };
    while !stopped(&h) {
        assert!(Instant::now() < deadline, "Recompile did not stop at its scan: {:?}", h.app.model.status);
        h.frame(Vec::new());
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("[io] recompile_script scan answered on its worker after {:.1} ms", scanned.elapsed().as_secs_f64() * 1000.0);

    // WP11b-13: a refresh landing, with eight folder tabs open.
    let id = h.app.model.kits[active].id;
    let folders = ["objects", "objects/characters", "objects/weapons", "levels/solo", "shaders", "sound", "ui", "fx"];
    for folder in folders {
        let pane = crate::app::browser::FolderBrowserState::new(
            PathBuf::from(folder.replace('/', std::path::MAIN_SEPARATOR_STR)),
            folder.to_owned(),
            Default::default(),
            h.app.model.prefs.browser_search_scope,
        );
        h.app.views[id].browser.folder_browsers.insert(crate::app::browser::folder_pane_key(std::path::Path::new(folder)), pane);
    }
    // Settled, so each pane's own tree is built as on screen.
    h.idle(5);
    let refreshed = loaded.entries.clone();
    // Made on the scan's worker in the app; the UI thread only installs it.
    let catalog = rows.time("PreparedCatalog::new (worker; WP11b-13)", label, "whole kit", |_| None, || {
        crate::app::kits::loading::PreparedCatalog::new(refreshed, &[])
    });
    rows.time("install_catalog, 8 folder tabs (WP11b-13)", label, "whole kit", |_| None, || {
        h.app.install_catalog(active, catalog)
    });
    let installed = h.app.model.kits[active].source.as_ref().expect("the kit's source").all_entries.len();
    assert_eq!(installed, loaded.entries.len(), "the refresh installed another list");

    drop(h);
    let definitions = locate_definitions_root();

    // WP10-b-S4-03: Port's per-run walk of the destination kit for templates.
    let mut templates = crate::app::import::tags::NativeTemplateCache::default();
    rows.time("NativeTemplateCache::ensure (NativeTemplateIndex::build; WP10-b-S4-03)", label, "whole kit", |_| None, || {
        templates.ensure("halo3_mcc", &root, &definitions)
    });

    // WP06b-06: a cold shader grid, nothing it refers to read yet, for a shader
    // of shaders\shader, the definition with the most categories and options.
    // The app reads its forms on a worker and builds the rows as it draws.
    let shader = walk_shaders(&root.join("objects/characters/masterchief")).expect("a masterchief .shader");
    let tag = crate::core::source::read_tag_at_path(&shader, Some(GameId::Halo3), Some(&definitions), u32::from_be_bytes(*b"rmsh")).unwrap();
    let group = tag.header.group_tag;
    let rel = shader.strip_prefix(&root).unwrap_or(&shader).display().to_string();
    let tags = crate::core::source::store::loose_tags(&root, GameId::Halo3, &definitions);
    let forms = rows.time("load_grid_forms, cold (worker; WP06b-06)", label, &rel, |forms: &GridForms| Some(forms.options.len()), || {
        load_grid_forms(&tags, &tag, group)
    });
    let model = rows.time("build_shader_editor_model (WP06b-06)", label, &rel, |model: &Option<_>| Some(model.is_some() as usize), || {
        crate::app::editor::shader::build_shader_editor_model(&tag, group, &forms)
    });
    assert!(model.is_some(), "{rel} built no shader model");
}

/// The first `.shader` under `folder`, by name.
fn walk_shaders(folder: &std::path::Path) -> Option<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for item in std::fs::read_dir(&folder).ok()?.flatten() {
            let path = item.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "shader") {
                found.push(path);
            }
        }
    }
    found.sort();
    found.into_iter().next()
}

/// Reach: Bulk Rename's referrer list, built when its dialog first draws, and
/// the FMOD banks' first open.
#[test]
#[ignore = "a timing probe; run with BLAM_TEST_HREK, --release and --nocapture"]
fn io_timings_reach() {
    let Some(root) = kit("BLAM_TEST_HREK", "io_timings_reach") else { return };
    let mut rows = Rows::new("io_timings_reach");
    let label = "hrek";

    let _ = rows.time("SoundBanks::open_pc_language (ensure_banks first open; WP11a-05)", label, "fmod/pc, default language", |opened: &Result<_, _>| Some(opened.is_ok() as usize), || {
        blam_tags::audio::SoundBanks::open_pc_language(&root, None)
    });

    let mut loaded = load_kit(&mut rows, label, &root, GameId::HaloReach);
    let mut h = Harness::new();
    loaded.install(&mut h.app, GameId::HaloReach, Vec::new());
    h.idle(3);

    // WP04a-14: the referrer list used to be built inside the dialog's first
    // draw (and again on every (generation, building_references) change); it
    // is built on a worker now, so the first frame, less the next, is what
    // the dialog still does once on the UI thread (the script check's list of
    // renamed tags; on the session's first dialog, egui's first layout of its
    // text too).
    let biped = loaded.entry("objects/characters/spartans/spartans.biped").key.clone();
    let selections: [(&str, Vec<String>); 3] = [
        ("objects/characters/spartans/spartans.biped", vec![biped]),
        ("folder objects/characters", vec![crate::app::browser::folder_pane_key(std::path::Path::new(&"objects/characters".replace('/', std::path::MAIN_SEPARATOR_STR)))]),
        ("folder objects", vec![crate::app::browser::folder_pane_key(std::path::Path::new("objects"))]),
    ];
    for (input, keys) in selections {
        let ctx = h.ctx.clone();
        h.app.begin_browser_bulk("perf".into(), keys, crate::app::browser::selection::BulkAction::Rename, &ctx);
        assert!(
            h.app.dialogs.get::<crate::app::browser::bulk_rename::BulkRenameDialog>().is_some(),
            "Bulk Rename did not open on {input}: {}",
            h.app.model.status
        );
        let building = h.frame(Vec::new()).total();
        let held = h.frame(Vec::new()).total();
        rows.add("BulkRenameDialog first frame (referrer list on a worker; WP04a-14)", label, input, building, None);
        rows.add("  less the next frame (list held)", label, input, building.saturating_sub(held), None);
        h.app.dialogs.close::<crate::app::browser::bulk_rename::BulkRenameDialog>();
        h.idle(3);
    }
}

/// Halo 2: what an undo or redo of a classic tag re-reads. Each re-parse
/// goes through `classic_layout_path`, which loads the game's group names
/// again; both are timed.
#[test]
#[ignore = "a timing probe; run with BLAM_TEST_H2EK, --release and --nocapture"]
fn io_timings_halo2() {
    let Some(root) = kit("BLAM_TEST_H2EK", "io_timings_halo2") else { return };
    let mut rows = Rows::new("io_timings_halo2");
    let label = "h2ek";
    let definitions = locate_definitions_root();
    let rel = "objects/characters/masterchief/masterchief.biped";
    let bytes = std::fs::read(root.join(rel)).unwrap_or_else(|error| panic!("{rel}: {error}"));
    let group = u32::from_be_bytes(*b"bipd");
    for round in 0..3 {
        rows.time("TagNameIndex::load_game (classic_layout_path's cost; WP01c-17)", label, &format!("round {round}"), |_| None, || {
            TagNameIndex::load_game(&definitions, GameId::Halo2).unwrap()
        });
        let tag = rows.time("read_tag_from_bytes (one undo/redo re-parse; WP01c-17)", label, &format!("{rel}, round {round}"), |_| None, || {
            crate::core::source::read_tag_from_bytes(&bytes, Some(GameId::Halo2), Some(&definitions), group)
        });
        assert!(tag.is_ok(), "{rel} did not re-parse: {:?}", tag.err());
    }
}

/// No kit: staging a 500-entry delete in the block table, and assembling
/// the app with and without its help documents.
#[test]
#[ignore = "a timing probe; run with --release and --nocapture"]
fn io_timings_no_kit() {
    let mut rows = Rows::new("io_timings_no_kit");
    let label = "none";
    let definitions = locate_definitions_root();

    // PR142-C2-blocks-08: an H3 scenario's scenery block (cap 2,000) holding
    // 1,000 entries; every other one deleted in one staged change.
    let mut tag = TagFile::new(definitions.join("halo3_mcc").join("scenario.json")).unwrap();
    {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut("scenery").expect("the scenery block");
        let mut block = field.as_block_mut().expect("scenery is a block");
        for _ in 0..1000 {
            block.add_element();
        }
    }
    let mut app = Baboon::for_test();
    let path = "levels\\perf\\perf.scenario";
    let mut entries = fixture::synthetic_entries(2, 2, 5);
    entries.push(fixture::document_entry(path, &tag));
    fixture::install_kit(&mut app, entries);
    let key = fixture::open_document(&mut app, path, tag);
    let active = app.model.active;
    let kit_id = app.model.kits[active].id;
    let names = app.model.kits[active].names.clone();
    let request = crate::app::editor::BlockTableRequest { path: "scenery".to_owned(), label: "scenery".to_owned(), view_scope: "perf".to_owned(), selected: 0 };
    let doc = &app.model.kits[active].parsed_tags[&key];
    let mut state = rows.time("block_table_for, 1,000 entries", label, "synthetic H3 scenario scenery", |state: &Result<crate::app::editor::BlockTableState, String>| state.as_ref().ok().map(|state| state.rows.len()), || {
        crate::app::editor::block_table_for(kit_id, &key, doc, app.model.kits[active].source.as_ref(), &names, request)
    })
    .unwrap();
    assert_eq!(state.rows.len(), 1000);
    let deletes: Vec<BlockEdit> = (0..1000).step_by(2).rev().map(BlockEdit::Delete).collect();
    let staged = rows.time("BlockTableState::stage_all, delete 500 of 1,000 (PR142-C2-blocks-08)", label, "synthetic H3 scenario scenery", |_| None, || {
        state.stage_all(deletes, &names)
    });
    assert!(staged.is_ok(), "the delete did not stage: {staged:?}");
    assert_eq!(state.rows.len(), 500);
    drop(app);

    // WP02-a-S3-03: `assemble` (through `for_test`) loads both help documents;
    // each is also timed alone. The first build is cold; the next three warm.
    for round in 0..4 {
        rows.time("Baboon assemble with help (for_test; WP02-a-S3-03)", label, &format!("round {round}"), |_| None, Baboon::for_test);
    }
    for round in 0..3 {
        rows.time("TutorialsState::load (two 1280x720 PNGs; WP02-a-S3-03)", label, &format!("round {round}"), |_| None, || {
            crate::app::help::TutorialsState::load()
        });
        rows.time("HelpDocsState::load (WP02-a-S3-03)", label, &format!("round {round}"), |_| None, crate::app::help::HelpDocsState::load);
    }
}

/// Halo 5's trial copy (write, re-parse, write) per batch needs a real Halo 5
/// tag; there is no Halo 5 kit on hand, so the row is recorded as blocked.
#[test]
#[ignore = "a timing probe; records WP01a-S1-07 as blocked"]
fn io_timings_halo5() {
    let mut rows = Rows::new("io_timings_halo5");
    rows.blocked("apply.rs Halo 5 trial copy (WP01a-S1-07)", "h5", "no Halo 5 tags on this machine");
}
