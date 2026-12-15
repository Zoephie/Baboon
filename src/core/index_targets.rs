//! Shared per-game index metadata for picker presentation and structural edits.
use blam_tags::{game::GameId, tag_files::tag_group_editing::block_index_targets::IndexTargets};
use crate::core::game_cache::LoadCache;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

/// Loose kits pass their definitions root; other sources use bundled schemas.
/// A failed load is retained as an error, never replaced by an empty rule table.
/// `halo5` says the tag is a Halo 5 one, which reads [`GameId::Halo5`]'s
/// folder when the source names no game.
pub(crate) fn load(
    root: Option<&Path>,
    game: Option<GameId>,
    halo5: bool,
) -> Result<Arc<IndexTargets>, String> {
    let root = root.unwrap_or_else(|| crate::core::game_cache::bundled_definitions_root());
    let game = game.or(halo5.then_some(GameId::Halo5));
    let path = match game {
        Some(game) => root.join(game.as_str()),
        None => root.to_path_buf(),
    };
    load_directory(&path, game.is_none())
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

/// A hit (every pane, every frame) compares the path in place; only a miss
/// copies it into the cache.
///
/// A table is kept for the session. A failure is kept only until the
/// definitions it read change, so fixing a broken JSON takes effect without
/// a restart; while it stays broken a pane's frame costs a short listing.
fn load_directory(path: &Path, all_games: bool) -> Result<Arc<IndexTargets>, String> {
    static TABLES: LoadCache<(PathBuf, bool), Cached> = LoadCache::new();
    let cached = TABLES.get_or_load(
        |(held, held_all)| *held_all == all_games && held == path,
        |cached| match cached {
            Cached::Loaded(_) => true,
            Cached::Failed { changed, .. } => *changed == newest_change(path),
        },
        || (path.to_path_buf(), all_games),
        || {
            let changed = newest_change(path);
            let targets = if all_games {
                IndexTargets::load_all(path)
            } else {
                IndexTargets::load(path)
            };
            match targets {
                Ok(targets) => Cached::Loaded(Arc::new(targets)),
                Err(error) => Cached::Failed { error: format!("Cannot load index-target metadata: {error}"), changed },
            }
        },
    );
    match cached {
        Cached::Loaded(targets) => Ok(targets),
        Cached::Failed { error, .. } => Err(error),
    }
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
        let fixed = load(Some(&root), Some(GameId::Halo3), false).expect("the fixed rules load");
        // A table that loaded is kept for the session: a later change to
        // its definitions is not read again.
        std::fs::write(game.join("more.json"), r#"{"structs":{"more":{"fields":[]}}}"#).unwrap();
        std::fs::File::options()
            .write(true)
            .open(game.join("more.json"))
            .unwrap()
            .set_modified(later + std::time::Duration::from_secs(5))
            .unwrap();
        let again = load(Some(&root), Some(GameId::Halo3), false).unwrap();
        assert!(Arc::ptr_eq(&fixed, &again), "a loaded table is not read again");
        let _ = std::fs::remove_dir_all(root);
    }
}
