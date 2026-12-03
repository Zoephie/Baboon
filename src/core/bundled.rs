//! Where the files shipped beside the binary are: the tag definitions and the
//! help docs. Release builds copy both next to `Baboon.exe`; development
//! builds fall back to the checkout.

use std::path::{Path, PathBuf};

/// Locate the runtime definitions root, once per process.
///
/// The primary runtime contract is: `definitions/` sits next to `Baboon.exe`.
///
/// The answer is a fact about where the executable is, so it cannot change while the
/// process runs -- and reaching it costs `current_exe` plus up to three `is_dir`
/// stats. It used to be paid per call, across 275 of them: the string editors ask for
/// every field row they draw (the audit's WP05b-01), and the docs browser, the group
/// hierarchies and the icon loader had each built a `OnceLock` of their own over this
/// function to stop the bleeding.
///
/// A definitions folder appearing or disappearing mid-session is not something Baboon
/// can honour anyway: `build.rs` copies it in at build time, and
/// [`definitions_missing_message`] tells the user to fix the install -- which is a
/// restart, not a repaint.
pub(crate) fn locate_definitions_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        note_probe();
        locate_definitions_root_uncached()
    })
    .clone()
}

#[cfg(test)]
pub(crate) static BUNDLED_ROOT_PROBES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// One filesystem probe of the "where did the install put it" kind. Counted only
/// under `cfg(test)`, as the seed of what the report's `FrameBudget` hook wants: a way
/// to say "this frame touched the disk N times" without arguing about it.
fn note_probe() {
    #[cfg(test)]
    BUNDLED_ROOT_PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn locate_definitions_root_uncached() -> PathBuf {
    let mut expected = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let beside_exe = exe_dir.join("definitions");
            if beside_exe.is_dir() {
                return beside_exe;
            }
            expected = Some(beside_exe);
        }
    }
    // The repo's own submodule first, as build.rs copies it: a sibling
    // checkout beside the repo can be at any other commit, and tests (which run
    // from target/*/deps, with no copy beside them) read whatever they find.
    let dev_at_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("definitions");
    if dev_at_manifest.is_dir() {
        return dev_at_manifest;
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("definitions");
    if dev.is_dir() {
        return dev;
    }
    expected.unwrap_or(dev_at_manifest)
}

pub(crate) fn definitions_missing_message(path: &Path) -> String {
    format!(
        "Could not find definitions folder. Expected it at {} — ensure the definitions submodule is initialised with 'git submodule update --init'.",
        path.display()
    )
}

/// The bundled script documentation, in the help docs root.
pub(crate) const SCRIPT_DOCS_FILE: &str = "script_docs.sqlite3";
/// The script documentation schema this build reads.
pub(crate) const SCRIPT_DOCS_SCHEMA_VERSION: i64 = 1;

/// Open the script documentation read-only, refusing a schema this build
/// doesn't read. The Script Docs window and the script path checks share it.
pub(crate) fn open_script_docs(path: &Path) -> Result<rusqlite::Connection, String> {
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let version: Option<String> = connection
        .query_row("SELECT value FROM metadata WHERE key='schema_version'", [], |row| row.get(0))
        .optional()
        .map_err(|error| format!("Could not read script documentation schema: {error}"))?;
    if version.as_deref().and_then(|value| value.parse::<i64>().ok()) != Some(SCRIPT_DOCS_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported script documentation schema in {} (expected version {}).",
            path.display(),
            SCRIPT_DOCS_SCHEMA_VERSION
        ));
    }
    Ok(connection)
}

/// Locate the runtime help docs root, once per process, for the same reason and at
/// the same price as [`locate_definitions_root`]: release builds copy `docs/` next to
/// `Baboon.exe`, matching the editable-on-disk contract used by `definitions/`.
pub(crate) fn locate_help_docs_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        note_probe();
        locate_help_docs_root_uncached()
    })
    .clone()
}

fn locate_help_docs_root_uncached() -> PathBuf {
    let mut expected = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let beside_exe = exe_dir.join("docs");
            if beside_exe.is_dir() {
                return beside_exe;
            }
            expected = Some(beside_exe);
        }
    }
    let dev_at_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs");
    if dev_at_manifest.is_dir() {
        return dev_at_manifest;
    }
    expected.unwrap_or(dev_at_manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::format::TagNameIndex;
    use crate::core::game::GameId;

    /// The two bundled roots are facts about the install, so each is worked out
    /// once: every candidate costs `current_exe` plus up to three `is_dir` stats, and
    /// the string editors asked per field row (WP05b-01).
    #[test]
    fn a_bundled_root_is_located_once_rather_than_per_call() {
        let definitions = locate_definitions_root();
        let docs = locate_help_docs_root();
        for _ in 0..200 {
            assert_eq!(locate_definitions_root(), definitions);
            assert_eq!(locate_help_docs_root(), docs);
        }
        assert_eq!(
            BUNDLED_ROOT_PROBES.load(std::sync::atomic::Ordering::Relaxed),
            2,
            "402 calls re-probed the install: one probe per root is all the process \
             can ever need, because the answer is where the executable sits"
        );
    }

    use blam_tags::TagFile;

    #[test]
    fn copied_classic_definitions_load_halo2_shader_layout() {
        let schema_path = locate_definitions_root()
            .join("halo2_mcc")
            .join("shader.json");
        assert!(schema_path.is_file());
        TagFile::new(&schema_path).expect("copied halo2 shader schema loads");
        let names = TagNameIndex::load_game(&locate_definitions_root(), GameId::Halo2)
            .expect("copied halo2 meta loads");
        assert_eq!(names.name_for(u32::from_be_bytes(*b"shad")), Some("shader"));
    }

    #[test]
    fn copied_definitions_include_all_known_games() {
        let root = locate_definitions_root();
        for game in [
            "haloce_mcc",
            "halo2_mcc",
            "halo2amp_mcc",
            "halo3_mcc",
            "halo3odst_mcc",
            "haloreach_mcc",
            "halo4_mcc",
            "halo5_guardians",
        ] {
            assert!(
                root.join(game).join("_meta.json").is_file(),
                "missing copied definitions for {game}"
            );
        }
    }
}
