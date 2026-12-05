//! Refactor gates: snapshots of what the preview produces, compared before and
//! after a change that should not alter it.
//!
//! `BABOON_GATE_DIR` names a folder outside the repo for the baselines;
//! `BABOON_GATE_BLESS=1` writes them instead of comparing. Each game's objects
//! load from its kit, named by the usual `BLAM_TEST_*` variable; a kit that is
//! not set is skipped and says so.
//!
//! - `load`: G-load, a line per field of what each object loads.
//! - `options`: G-opt, every option read the old way and by name.
//! - `pixels`: G-px, G-sim, G-gl and G-calls, from one set of shots.
//! - `field_lines`: the streaming `Debug` splitter the snapshots share.

use super::data::ModelPreviewData;
use super::harness::kit::kit_preview;
use crate::core::game::GameId;
use std::fmt::Write as _;
use std::path::PathBuf;

mod field_lines;
mod load;
mod options;
#[cfg(target_os = "macos")]
mod pixels;

pub(super) use field_lines::field_lines;
use field_lines::{debug_text, inline_field_lines, line};
pub(super) use load::LOAD_SET;

/// The gates' folder, from `BABOON_GATE_DIR`. Set but empty counts as
/// unset: an empty path joins into folders relative to the working
/// directory, which under `cargo test` is inside the repository.
fn gate_dir() -> Option<PathBuf> {
    gate_dir_from(std::env::var_os("BABOON_GATE_DIR"))
}

fn gate_dir_from(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.filter(|value| !value.is_empty()).map(PathBuf::from)
}

#[test]
fn an_empty_gate_folder_variable_counts_as_unset() {
    assert_eq!(gate_dir_from(Some("".into())), None);
    assert_eq!(gate_dir_from(None), None);
    assert_eq!(gate_dir_from(Some("/gates".into())), Some(PathBuf::from("/gates")));
}

/// Whether this run blesses the baselines (`BABOON_GATE_BLESS`) rather than
/// comparing with them.
fn blessing() -> bool {
    std::env::var_os("BABOON_GATE_BLESS").is_some()
}

/// Writes `snapshot` as `name`'s baseline, or compares it with the one there,
/// naming each line that differs.
fn bless_or_compare(dir: &std::path::Path, name: &str, snapshot: &str) -> Result<(), String> {
    let path = dir.join(name);
    if blessing() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        std::fs::write(&path, snapshot).map_err(|error| error.to_string())?;
        eprintln!("blessed {}", path.display());
        return Ok(());
    }
    let baseline =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    if baseline == snapshot {
        return Ok(());
    }
    Err(line_diff(name, &baseline, snapshot))
}

/// What differs between `baseline` and `snapshot`, line by line, counting
/// repeats: a line dropped or doubled shows as `-`/`+` with how many times,
/// and only when every line is there as often is it "another order".
fn line_diff(name: &str, baseline: &str, snapshot: &str) -> String {
    let mut counts: std::collections::HashMap<&str, isize> = std::collections::HashMap::new();
    for line in baseline.lines() {
        *counts.entry(line).or_default() += 1;
    }
    for line in snapshot.lines() {
        *counts.entry(line).or_default() -= 1;
    }
    let times = |count: isize| {
        if count.abs() > 1 { format!(" ×{}", count.abs()) } else { String::new() }
    };
    let mut report = format!("{name} differs from its baseline:\n");
    let mut said = std::collections::HashSet::new();
    for line in baseline.lines() {
        let count = counts[line];
        if count > 0 && said.insert(line) {
            let _ = writeln!(report, "  - {line}{}", times(count));
        }
    }
    for line in snapshot.lines() {
        let count = counts[line];
        if count < 0 && said.insert(line) {
            let _ = writeln!(report, "  + {line}{}", times(count));
        }
    }
    if counts.values().all(|&count| count == 0) {
        report.push_str("  (the same lines, in another order)\n");
    }
    report
}

#[test]
fn a_dropped_repeat_line_is_named_not_called_a_reordering() {
    let report = line_diff("g", "a\nb\nb\n", "b\na\n");
    assert!(report.contains("  - b\n"), "{report}");
    assert!(!report.contains("another order"), "{report}");
    let reordered = line_diff("g", "a\nb\n", "b\na\n");
    assert!(reordered.contains("another order"), "{reordered}");
    let doubled = line_diff("g", "a\n", "a\na\na\n");
    assert!(doubled.contains("  + a ×2"), "{doubled}");
}
