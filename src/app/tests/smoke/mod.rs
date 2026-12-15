use super::*;

pub(in crate::app::tests) mod bases;
use bases::*;
mod cases;
use cases::*;
mod registry;

// Whole-frame smoke test: every window, dialog, prompt and pane the app can
// show, opened one at a time over a populated app and drawn through
// [`Baboon::run_frame`] — `eframe::App::logic` then `App::ui` — for several
// frames.
//
// Each case is a `base` state (a kit of some kind, or nothing) and an `open`
// step that puts one window or pane on top of it. The case runs [`FRAMES`]
// frames and requires every one of its `expect` strings in the last frame's
// painted text; a panic anywhere in the frame fails it too. A window paints
// nothing on its first frame, and one that never drew would leave its title
// and labels unpainted, so a window that silently stayed shut fails rather
// than passing on an empty screen.
//
// The expectations are themselves checked: each case also runs its `base`
// alone, and at least one `expect` string must be missing there. An
// expectation the base already paints (a menu label, a browser row) would
// pass whether or not the window drew, so it is rejected.
//
// The cases are split across [`SHARDS`] tests, which run in parallel; each
// runs all of its cases and reports every failure together. Run them with
// `cargo test frame_smoke`. `BABOON_SMOKE_ONLY=name,name` runs only cases
// whose name contains one of them; `BABOON_SMOKE_DUMP=1` (with
// `--nocapture`) prints every case's painted text.
//
// All data is synthetic: tags are built from this repository's
// `definitions/` schemas, and the loose kits are temporary folders of those
// tags. Nothing is read from a real kit or game.
//
// Adding a window is one row in [`cases`]. [`every_window_has_a_smoke_case`]
// is what notices a window without one: it reads the `Baboon` struct out of
// `src/app/mod.rs` and every `egui::Window::new` site out of `src/app/`, and
// requires each field shaped like window state and each file that opens a
// window to be named by some case, or listed in [`NOT_WINDOWS`] with the
// reason. A new `Option<…Dialog>` field, or a new file with a window in it,
// fails that test until it has a row here.

/// Frames each case runs after its setup. A window's first frame only
/// measures it; the second is the first that paints; the rest let anything
/// it asks for on its first frames (a second layout pass, a fast worker)
/// land.
const FRAMES: usize = 6;

type Step = fn(&mut Harness);

/// One smoke case: a base state, one thing opened over it, and what must be
/// on screen.
struct Case {
    name: &'static str,
    /// `Baboon` fields this case opens: the registry
    /// [`every_window_has_a_smoke_case`] checks the struct against.
    fields: &'static [&'static str],
    /// Files under `src/app/` whose `egui::Window::new` this case draws.
    sources: &'static [&'static str],
    base: Step,
    open: Step,
    /// Every one must be painted by the last frame, and at least one must
    /// not be painted by `base` alone.
    expect: &'static [&'static str],
    /// Drawn only on a GPU (the wgpu renderer's level panel): skipped,
    /// and said so, on a machine with no adapter, as every GPU test is.
    needs_gpu: bool,
}

const fn case(
    name: &'static str,
    fields: &'static [&'static str],
    sources: &'static [&'static str],
    base: Step,
    open: Step,
    expect: &'static [&'static str],
) -> Case {
    Case {
        name,
        fields,
        sources,
        base,
        open,
        expect,
        needs_gpu: false,
    }
}

/// A [`case`] that needs a GPU ([`Case::needs_gpu`]).
const fn gpu_case(
    name: &'static str,
    fields: &'static [&'static str],
    sources: &'static [&'static str],
    base: Step,
    open: Step,
    expect: &'static [&'static str],
) -> Case {
    Case { needs_gpu: true, ..case(name, fields, sources, base, open, expect) }
}

// ---------------------------------------------------------------------------
// Runner
// ---------------------------------------------------------------------------

/// Run `steps` on a fresh app, then [`FRAMES`] frames; what the last painted.
fn painted_after(steps: &[Step]) -> (Vec<String>, String) {
    let mut h = Harness::new();
    for step in steps {
        step(&mut h);
    }
    for _ in 0..FRAMES {
        h.frame(Vec::new());
    }
    // The harness's TempDirs removes the bases' folders as it goes.
    (h.painted, h.app.model.status.text().to_owned())
}

fn missing(painted: &[String], expect: &[&'static str]) -> Vec<&'static str> {
    expect
        .iter()
        .copied()
        .filter(|needle| !painted.iter().any(|text| text.contains(needle)))
        .collect()
}

/// The Content Explorer's lists fill its window, which can be resized:
/// they must not ask for more than the window has, or a resizable window
/// grows to fit them a little more every frame.
#[test]
fn the_content_explorer_keeps_its_height_with_long_lists() {
    let mut h = Harness::new();
    memory_kit(&mut h);
    let entries = h.app.model.kits[h.app.model.active]
        .source
        .as_ref()
        .unwrap()
        .entries
        .clone();
    h.app.dialogs.open(ContentExplorer {
        kit: active_id(&h),
        focus: entries[0].clone(),
        parents: entries[1..200].to_vec(),
        children: entries[200..240].to_vec(),
        filter: String::new(),
        index_unavailable: false,
        back: Vec::new(),
        forward: Vec::new(),
        revision: 0,
        missing_children: Vec::new(),
    });
    let height = |h: &Harness| {
        h.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("content_explorer")))
            .expect("the explorer is open")
            .height()
    };
    for _ in 0..FRAMES {
        h.frame(Vec::new());
    }
    let settled = height(&h);
    for _ in 0..30 {
        h.frame(Vec::new());
    }
    assert_eq!(height(&h), settled, "the window kept growing");
    assert!(h.painted.iter().any(|text| text == "Referenced By (199)"));
    assert!(h.painted.iter().any(|text| text == "References (40)"));
}

fn run_case(case: &Case) -> Result<(), String> {
    if case.needs_gpu && crate::app::model_preview::next::harness::device::gpu_for(case.name).is_none() {
        return Ok(());
    }
    let (painted, status) = painted_after(&[case.base, case.open]);
    if std::env::var_os("BABOON_SMOKE_DUMP").is_some() {
        eprintln!("[smoke] {}: status `{status}`; painted {painted:?}", case.name);
    }
    let absent = missing(&painted, case.expect);
    if !absent.is_empty() {
        let mut shown = painted;
        shown.truncate(80);
        return Err(format!(
            "not painted: {absent:?}; status `{status}`; painted: {shown:?}"
        ));
    }
    let (control, _) = painted_after(&[case.base]);
    if missing(&control, case.expect).is_empty() {
        return Err(format!(
            "the base alone already paints every expectation {:?}, so they cannot show \
         the window drew",
            case.expect
        ));
    }
    Ok(())
}

/// Run every `SHARDS`th case from `shard`, each on a fresh app, and report
/// every failure at once.
fn run_shard(shard: usize) {
    let only: Vec<String> = std::env::var("BABOON_SMOKE_ONLY")
        .map(|value| value.split(',').map(str::trim).map(str::to_owned).collect())
        .unwrap_or_default();
    let mut failures = Vec::new();
    let mut ran = 0;
    for (index, case) in cases().iter().enumerate() {
        if index % SHARDS != shard
            || (!only.is_empty() && !only.iter().any(|part| case.name.contains(part.as_str())))
        {
            continue;
        }
        ran += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_case(case)))
            .unwrap_or_else(|panic| Err(format!("panicked: {}", panic_message(&*panic))));
        if let Err(problem) = result {
            failures.push(format!("{}: {problem}", case.name));
        }
    }
    assert!(ran > 0 || !only.is_empty(), "shard {shard} has no cases");
    assert!(
        failures.is_empty(),
        "{} of {ran} case(s) failed:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// The cases are split across this many tests, which the harness runs in
/// parallel: run one after another they take most of a minute.
const SHARDS: usize = 8;

macro_rules! smoke_shards {
    ($($name:ident = $shard:literal),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_shard($shard);
            }
        )*
        #[test]
        fn every_case_is_in_a_shard() {
            assert_eq!([$($shard),*], std::array::from_fn::<usize, SHARDS, _>(|i| i));
        }
    };
}

smoke_shards!(
    windows_draw_shard_0 = 0,
    windows_draw_shard_1 = 1,
    windows_draw_shard_2 = 2,
    windows_draw_shard_3 = 3,
    windows_draw_shard_4 = 4,
    windows_draw_shard_5 = 5,
    windows_draw_shard_6 = 6,
    windows_draw_shard_7 = 7,
);
