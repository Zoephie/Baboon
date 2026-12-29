//! Editing-kit folder resolution, aliases, and game detection.

use std::path::{Path, PathBuf};

use anyhow::Result;
use walkdir::WalkDir;

use super::{EkFolderAlias, FolderRootInfo};
use crate::core::game::{GameId, game_for_kit_folder};
use std::fmt::Write as _;

pub(crate) fn resolve_folder_root(
    selected_root: &Path,
    aliases: &[EkFolderAlias],
) -> Result<FolderRootInfo> {
    let ek_root = detect_ek_root_with_aliases(selected_root, aliases);
    let kit_game = ek_root.as_ref().map(|(_, game)| *game);
    let scan_root = if is_tags_folder(selected_root) {
        selected_root.to_path_buf()
    } else if let Some(tags) = ek_root
        .as_ref()
        .and_then(|(ek_root, _)| other_tags_folder(ek_root, selected_root))
    {
        tags
    } else if let Some((ek_root, _)) = ek_root {
        let tags = ek_root.join("tags");
        if !tags.is_dir() {
            anyhow::bail!(
                "recognized {} as an EK root, but expected tags folder was missing: {}",
                ek_root.display(),
                tags.display()
            );
        }
        tags
    } else {
        find_tags_folder(selected_root).unwrap_or_else(|| selected_root.to_path_buf())
    };
    // Told by what is in it: the 1999 tools' tags come in no named kit.
    let game = kit_game
        .or_else(|| crate::core::group_folders::folder_holds_speartest_tags(&scan_root).then_some(GameId::HaloCeSpeartest));
    let label = folder_source_label(selected_root, &scan_root, game);
    Ok(FolderRootInfo {
        scan_root,
        label,
        game,
    })
}

/// The folder under `ek_root` holding `selected`, when its name contains
/// `tags` but isn't the root's own `tags` folder: a kit keeping another tags
/// folder (`tags_moda`) beside the stock one. Picking it, or a folder inside
/// it, browses that folder rather than the root's `tags`.
fn other_tags_folder(ek_root: &Path, selected: &Path) -> Option<PathBuf> {
    let child = selected.strip_prefix(ek_root).ok()?.components().next()?;
    let std::path::Component::Normal(name) = child else {
        return None;
    };
    let name = name.to_str()?;
    if name.eq_ignore_ascii_case("tags") || !name.to_ascii_lowercase().contains("tags") {
        return None;
    }
    let folder = ek_root.join(name);
    folder.is_dir().then_some(folder)
}

fn find_tags_folder(selected_root: &Path) -> Option<PathBuf> {
    if is_tags_folder(selected_root) {
        return Some(selected_root.to_path_buf());
    }

    let direct = selected_root.join("tags");
    if direct.is_dir() {
        return Some(direct);
    }

    // The shallowest match, ties broken by name, so which folder is browsed
    // doesn't depend on the order the file system lists them in.
    WalkDir::new(selected_root)
        .min_depth(1)
        .max_depth(3)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().is_dir()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("tags"))
        })
        .min_by_key(walkdir::DirEntry::depth)
        .map(walkdir::DirEntry::into_path)
}

fn is_tags_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("tags"))
}

#[cfg(test)]
pub(super) fn detect_ek_game(path: &Path) -> Option<GameId> {
    detect_ek_root_with_aliases(path, &[]).map(|(_, game)| game)
}

pub(super) fn detect_ek_root_with_aliases(
    path: &Path,
    aliases: &[EkFolderAlias],
) -> Option<(PathBuf, GameId)> {
    let built_in = path
        .ancestors()
        .filter_map(|ancestor| {
            ancestor
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| game_for_kit_folder(name).map(|game| (ancestor.to_path_buf(), game)))
        })
        .next();
    if built_in.is_some() {
        return built_in;
    }

    path.ancestors()
        .filter_map(|ancestor| {
            let name = ancestor.file_name().and_then(|name| name.to_str())?;
            let game = alias_folder_game(name, aliases)?;
            Some((ancestor.to_path_buf(), game))
        })
        .next()
}


/// The game of the editing kit `path` is in or is, told by the kit folder's
/// name alone (no disk access): one of the kits with tools, never Campaign
/// Evolved, which is opened from its install's containers.
pub(crate) fn editing_kit_named_in(path: &Path, aliases: &[EkFolderAlias]) -> Option<GameId> {
    detect_ek_root_with_aliases(path, aliases)
        .map(|(_, game)| game)
        .filter(|game| *game != GameId::CampaignEvolved)
}

fn alias_folder_game(name: &str, aliases: &[EkFolderAlias]) -> Option<GameId> {
    aliases.iter().rev().find_map(|alias| {
        let folder_name = alias.folder_name.trim();
        if folder_name.is_empty() || !folder_name.eq_ignore_ascii_case(name) {
            return None;
        }
        Some(alias.game)
    })
}

fn folder_source_label(
    selected_root: &Path,
    scan_root: &Path,
    game: Option<GameId>,
) -> String {
    let selected_label = selected_root
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| selected_root.display().to_string());
    let mut label = if scan_root != selected_root {
        let scan_name = scan_root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("tags");
        format!("{selected_label}/{scan_name}")
    } else {
        selected_label
    };
    if let Some(game) = game {
        let _ = write!(label, " ({game})");
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::source::test_support::temp_dir;
    use crate::core::test_kits::unique_temp_dir;
    use std::fs;

    #[test]
    fn the_shallowest_tags_folder_is_found_whatever_the_listing_order() {
        let root = unique_temp_dir("find-tags-folder");
        std::fs::create_dir_all(root.join("aa").join("deep").join("tags")).unwrap();
        std::fs::create_dir_all(root.join("zz").join("tags")).unwrap();
        assert_eq!(find_tags_folder(&root), Some(root.join("zz").join("tags")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detect_game_from_game_id_folder_name() {
        // A folder named after the game (not the EK) must still resolve, so the
        // definitions/per-game features (incl. the doc overlay) work.
        assert_eq!(
            detect_ek_game(Path::new("/Users/x/Halo/halo3_mcc/tags/objects")),
            Some(GameId::Halo3)
        );
        assert_eq!(
            detect_ek_game(Path::new("/data/haloreach_mcc/tags")),
            Some(GameId::HaloReach)
        );
        // EK-style names still work.
        assert_eq!(detect_ek_game(Path::new("/x/H3EK/tags")), Some(GameId::Halo3));
    }

    #[test]
    fn ek_root_without_tags_folder_errors_without_deep_search() {
        let root = temp_dir("missing_tags");
        let ek_root = root.join("HREK");
        fs::create_dir_all(ek_root.join("data/tags")).unwrap();

        let error = resolve_folder_root(&ek_root, &[]).unwrap_err().to_string();
        fs::remove_dir_all(&root).unwrap();

        assert!(error.contains("expected tags folder was missing"));
        assert!(error.contains("HREK"));
    }

    /// A kit keeping a second tags folder beside the stock one opens that
    /// folder when it (or a folder in it) is picked. Picking the root, the
    /// stock tags folder, or the data folder still opens the stock `tags`.
    #[test]
    fn another_tags_folder_under_an_ek_root_opens_itself() {
        let root = temp_dir("other_tags_folder");
        let ek_root = root.join("H2EK");
        for folder in ["tags", "tags_moda/objects", "data", "data_moda"] {
            fs::create_dir_all(ek_root.join(folder)).unwrap();
        }
        let scan = |selected: &Path| resolve_folder_root(selected, &[]).unwrap().scan_root;

        let other = scan(&ek_root.join("tags_moda"));
        let inside = scan(&ek_root.join("tags_moda/objects"));
        let stock = scan(&ek_root);
        let from_data = scan(&ek_root.join("data_moda"));
        let label = resolve_folder_root(&ek_root, &[]).unwrap().label;
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(other, ek_root.join("tags_moda"));
        assert_eq!(inside, ek_root.join("tags_moda"));
        assert_eq!(stock, ek_root.join("tags"));
        assert_eq!(from_data, ek_root.join("tags"));
        assert_eq!(label, "H2EK/tags (halo2_mcc)");
    }

    #[test]
    fn detects_supported_ek_games_from_root_or_tags_folder() {
        assert_eq!(detect_ek_game(&PathBuf::from("HCEEK")), Some(GameId::HaloCe));
        assert_eq!(
            detect_ek_game(&PathBuf::from("H1EK").join("tags")),
            Some(GameId::HaloCe)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H2EK").join("tags")),
            Some(GameId::Halo2)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("HREK")),
            Some(GameId::HaloReach)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H4EK").join("tags")),
            Some(GameId::Halo4)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H3ODSTEK").join("tags")),
            Some(GameId::Halo3Odst)
        );
        assert_eq!(
            detect_ek_game(&PathBuf::from("H3EK").join("tags")),
            Some(GameId::Halo3)
        );
    }

    #[test]
    fn custom_ek_alias_detects_root_folder() {
        let root = temp_dir("custom_ek_alias_root");
        let ek_root = root.join("h2rek");
        fs::create_dir_all(ek_root.join("tags/objects")).unwrap();
        let aliases = vec![EkFolderAlias {
            folder_name: "h2rek".to_owned(),
            game: GameId::Halo2,
        }];

        let info = resolve_folder_root(&ek_root, &aliases).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(info.game, Some(GameId::Halo2));
        assert!(info.scan_root.ends_with("tags"));
        assert_eq!(info.label, "h2rek/tags (halo2_mcc)");
    }

    #[test]
    fn custom_ek_alias_detects_tags_folder() {
        let root = temp_dir("custom_ek_alias_tags");
        let tags_root = root.join("h2rek").join("tags");
        fs::create_dir_all(tags_root.join("objects")).unwrap();
        let aliases = vec![EkFolderAlias {
            folder_name: "h2rek".to_owned(),
            game: GameId::Halo2,
        }];

        let info = resolve_folder_root(&tags_root, &aliases).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(info.game, Some(GameId::Halo2));
        assert!(info.scan_root.ends_with("tags"));
        assert_eq!(info.label, "tags (halo2_mcc)");
    }

    #[test]
    fn built_in_ek_name_takes_precedence_over_alias() {
        let path = PathBuf::from("H2EK").join("tags");
        let aliases = vec![EkFolderAlias {
            folder_name: "H2EK".to_owned(),
            game: GameId::Halo3,
        }];

        let detected = detect_ek_root_with_aliases(&path, &aliases).map(|(_, game)| game);

        assert_eq!(detected, Some(GameId::Halo2));
    }
}
