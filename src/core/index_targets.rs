//! Shared per-game index metadata for picker presentation and structural edits.
use blam_tags::{game::GameId, index_targets::IndexTargets};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

/// Loose kits pass their definitions root; other sources use bundled schemas.
/// A failed load is retained as an error, never replaced by an empty rule table.
pub(crate) fn load(
    root: Option<&Path>,
    game: Option<GameId>,
    halo5: bool,
) -> Result<Arc<IndexTargets>, String> {
    // Panes ask every frame, and locating the bundled root touches the disk.
    static BUNDLED: OnceLock<PathBuf> = OnceLock::new();
    let root = root.unwrap_or_else(|| {
        BUNDLED.get_or_init(crate::core::bundled::locate_definitions_root).as_path()
    });
    let path = match game {
        Some(game) => root.join(game.as_str()),
        None if halo5 => root.join(crate::core::format::HALO5_DEFINITIONS),
        None => root.to_path_buf(),
    };
    load_directory(path, game.is_none() && !halo5)
}

/// A loaded table, or a failed load and when the definitions it read last
/// changed.
#[derive(Clone)]
enum Cached {
    Loaded(Arc<IndexTargets>),
    Failed { error: String, changed: Option<SystemTime> },
}

/// The newest modification time among the files under `path`, two levels
/// deep (a game's folder of JSON, or a root of game folders).
fn newest_change(path: &Path) -> Option<SystemTime> {
    walkdir::WalkDir::new(path)
        .max_depth(2)
        .into_iter()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max()
}

/// Taking the path by value, so a hit (every pane, every frame) costs only
/// the lookup rather than another copy of the path for `entry`.
///
/// A table is kept for the session. A failure is kept only until the
/// definitions it read change, so fixing a broken JSON takes effect without
/// a restart; while it stays broken a pane's frame costs a short listing.
fn load_directory(path: PathBuf, all_games: bool) -> Result<Arc<IndexTargets>, String> {
    static TABLES: OnceLock<Mutex<HashMap<(PathBuf, bool), Cached>>> = OnceLock::new();
    let mut tables = TABLES
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Index-target metadata cache is unavailable.".to_owned())?;
    let key = (path, all_games);
    match tables.get(&key) {
        Some(Cached::Loaded(targets)) => return Ok(Arc::clone(targets)),
        Some(Cached::Failed { error, changed }) if *changed == newest_change(&key.0) => return Err(error.clone()),
        _ => {}
    }
    let changed = newest_change(&key.0);
    let targets = if all_games {
        IndexTargets::load_all(&key.0)
    } else {
        IndexTargets::load(&key.0)
    };
    let targets = targets
        .map(Arc::new)
        .map_err(|error| format!("Cannot load index-target metadata: {error}"));
    let cached = match &targets {
        Ok(targets) => Cached::Loaded(Arc::clone(targets)),
        Err(error) => Cached::Failed { error: error.clone(), changed },
    };
    tables.insert(key, cached);
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standalone_tags_load_all_bundled_game_rules() {
        load(None, None, false).unwrap();
    }

    #[test]
    fn broken_rules_are_errors_and_custom_roots_are_not_replaced_by_bundled_rules() {
        let root = crate::core::test_kits::unique_temp_path("broken-index-targets");
        let game = root.join("halo3_mcc");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("bad.json"), r#"{"structs":{"bad":{"fields":[{"type":"custom_short_block_index","name":"index","index_target":{"unsupported":"value"}}]}}}"#).unwrap();
        let error = load(Some(&root), Some(GameId::Halo3), false).unwrap_err();
        assert!(error.contains("bad.json"), "{error}");
        assert!(load(Some(&root), Some(GameId::Halo3), false).is_err());
        assert!(
            load(Some(&root), Some(GameId::Halo2), false).is_err(),
            "missing custom schemas must not fall back to bundled ones"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_fixed_definition_is_read_again_without_a_restart() {
        let root = crate::core::test_kits::unique_temp_path("fixed-index-targets");
        let game = root.join("halo3_mcc");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("bad.json"), r#"{"structs":{"bad":{"fields":[{"type":"custom_short_block_index","name":"index","index_target":{"unsupported":"value"}}]}}}"#).unwrap();
        assert!(load(Some(&root), Some(GameId::Halo3), false).is_err());
        // A new file, so the folder's newest change moves whatever the
        // clock's resolution.
        std::fs::remove_file(game.join("bad.json")).unwrap();
        std::fs::write(game.join("good.json"), r#"{"structs":{"good":{"fields":[]}}}"#).unwrap();
        let modified = std::fs::metadata(game.join("good.json")).unwrap().modified().unwrap();
        let later = modified + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(game.join("good.json"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(load(Some(&root), Some(GameId::Halo3), false).is_ok(), "the fixed rules load");
        let _ = std::fs::remove_dir_all(root);
    }
}
