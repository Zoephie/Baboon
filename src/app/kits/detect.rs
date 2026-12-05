//! Editing-kit discovery and Steam library path parsing.

use super::*;

const CAMPAIGN_EVOLVED_INSTALL_FOLDER: &str = "Halo Campaign Evolved";

/// Converts legacy game-keyed entries and discovered installs to ordinary profiles.
/// Missing installs are retained during migration; validation is a separate concern.
pub(in crate::app) fn add_standard_editing_kit_profiles(
    profiles: &mut Vec<CustomEditingKitProfile>,
    paths: &HashMap<String, PathBuf>,
) -> usize {
    let mut added = 0;
    for (index, shortcut) in EDITING_KIT_SHORTCUTS.into_iter().enumerate() {
        let Some(path) = paths
            .get(shortcut.game.as_str())
            .filter(|path| !path.as_os_str().is_empty())
        else {
            continue;
        };
        let layout = validate_builtin_editing_kit(shortcut, Some(path));
        let root = layout
            .layout()
            .map(|layout| layout.root.clone())
            .unwrap_or_else(|| canonical_or_clean(path));
        // Kits may share a root (a CE or H2 kit choosing another tags folder
        // beside the stock one), so the stock kit is already there only when
        // a profile uses its tags folder.
        let tags = layout
            .layout()
            .map(|layout| layout.tags.clone())
            .unwrap_or_else(|| root.join("tags"));
        if profiles
            .iter()
            .any(|profile| same_recent_path(&profile_tags_folder_checked(profile), &tags))
        {
            continue;
        }
        // Stable IDs prevent identity churn if legacy preferences are read again.
        let mut id =
            uuid::Uuid::from_u128(0xbab00000000040008000000000000000 + index as u128).to_string();
        if profiles.iter().any(|profile| profile.id == id) {
            id = uuid::Uuid::new_v4().to_string();
        }
        profiles.push(CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id,
            name: shortcut.label().to_owned(),
            game: shortcut.game,
            root,
            icon: None,
            tags_folder: None,
            data_folder: None,
        });
        added += 1;
    }
    crate::app::kits::recovery::assign_recovery_names(profiles);
    added
}

pub(in crate::app) fn detect_editing_kit_paths() -> HashMap<String, PathBuf> {
    detect_editing_kit_paths_in_common_roots(steam_common_roots())
}

pub(in crate::app) fn detect_editing_kit_paths_in_common_roots<I>(
    common_roots: I,
) -> HashMap<String, PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut detected = HashMap::new();
    for common_root in common_roots {
        let campaign_evolved = common_root.join(CAMPAIGN_EVOLVED_INSTALL_FOLDER);
        if !detected.contains_key(GameId::CampaignEvolved.as_str())
            && crate::core::source::find_paks_dir(&campaign_evolved).is_some()
        {
            detected.insert(GameId::CampaignEvolved.as_str().to_owned(), campaign_evolved);
        }

        for shortcut in EDITING_KIT_SHORTCUTS {
            if shortcut.game.is_campaign_evolved() {
                continue;
            }
            if detected.contains_key(shortcut.game.as_str()) {
                continue;
            }
            let candidate = common_root.join(shortcut.label());
            if candidate.is_dir() && candidate.join("tags").is_dir() {
                detected.insert(shortcut.game.as_str().to_owned(), candidate);
            }
        }
    }
    detected
}

/// Fill every blank kit path box from the kits Baboon has configured: a path
/// typed this session, or a saved or just-detected profile. A box the user
/// has typed in is left alone, as the page's own text promises ("Detected
/// paths fill only empty entries"). The boxes used to be seeded only from the
/// session map, which is empty after load, so the page showed nothing even
/// when kits had just been found.
pub(in crate::app) fn fill_blank_editing_kit_inputs(
    inputs: &mut HashMap<String, String>,
    prefs: &GuiPrefs,
) -> usize {
    let mut filled = 0;
    for (game, root) in crate::app::kits::configured_kit_roots(prefs) {
        if !EDITING_KIT_SHORTCUTS.iter().any(|shortcut| shortcut.game.as_str() == game) {
            continue;
        }
        let input = inputs.entry(game).or_default();
        if !input.trim().is_empty() {
            continue;
        }
        *input = root.display().to_string();
        filled += 1;
    }
    filled
}

fn steam_common_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for steam_root in default_steam_roots() {
        push_unique_path(&mut roots, steam_root.join("steamapps").join("common"));
        let library_file = steam_root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(library_file) {
            for library_root in parse_steam_library_paths(&text) {
                push_unique_path(&mut roots, library_root.join("steamapps").join("common"));
            }
        }
    }
    roots
}

fn default_steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(root) = std::env::var_os(var) {
            push_unique_path(&mut roots, PathBuf::from(root).join("Steam"));
        }
    }
    push_unique_path(&mut roots, PathBuf::from(r"C:\Program Files (x86)\Steam"));
    roots
}

pub(in crate::app) fn parse_steam_library_paths(text: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let tokens = quoted_vdf_tokens(line);
        if tokens.len() >= 2 && tokens[0].eq_ignore_ascii_case("path") {
            push_unique_path(&mut paths, PathBuf::from(&tokens[1]));
        }
    }
    paths
}

fn quoted_vdf_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut in_quote = false;
    let mut escape = false;
    for ch in line.chars() {
        if !in_quote {
            if ch == '"' {
                in_quote = true;
                token.clear();
            }
            continue;
        }
        if escape {
            token.push(ch);
            escape = false;
            continue;
        }
        match ch {
            '\\' => escape = true,
            '"' => {
                tokens.push(token.clone());
                token.clear();
                in_quote = false;
            }
            _ => token.push(ch),
        }
    }
    tokens
}

fn push_unique_path(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.iter().any(|existing| same_path_text(existing, &path)) {
        paths.push(path);
    }
}

/// Whether two kit paths name the same folder: the same answer as
/// `same_recent_path`, which a verbatim `\\?\` spelling and a plain one agree on.
pub(in crate::app) fn same_path_text(a: &Path, b: &Path) -> bool {
    crate::app::prefs::same_recent_path(a, b)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn detect_editing_kit_paths_finds_all_known_common_folder_names() {
        let common = crate::core::test_kits::unique_temp_path("ek-detect-all");
        for shortcut in EDITING_KIT_SHORTCUTS {
            if shortcut.game.is_campaign_evolved() {
                continue;
            }
            std::fs::create_dir_all(common.join(shortcut.label()).join("tags")).unwrap();
        }
        let campaign_evolved_paks = common
            .join("Halo Campaign Evolved")
            .join("Meteorite")
            .join("Content")
            .join("Paks");
        std::fs::create_dir_all(&campaign_evolved_paks).unwrap();
        std::fs::write(campaign_evolved_paks.join("pakchunk0-WinGDK.utoc"), []).unwrap();

        let detected = detect_editing_kit_paths_in_common_roots(vec![common.clone()]);

        for shortcut in EDITING_KIT_SHORTCUTS {
            let expected = if shortcut.game.is_campaign_evolved() {
                common.join("Halo Campaign Evolved")
            } else {
                common.join(shortcut.label())
            };
            assert_eq!(detected.get(shortcut.game.as_str()), Some(&expected));
        }
        let _ = std::fs::remove_dir_all(common);
    }

    #[test]
    fn detect_editing_kit_paths_ignores_campaign_evolved_without_containers() {
        let common = crate::core::test_kits::unique_temp_path("ek-detect-campaign-evolved-containers-required");
        std::fs::create_dir_all(common.join("Halo Campaign Evolved")).unwrap();

        let detected = detect_editing_kit_paths_in_common_roots(vec![common.clone()]);

        assert!(!detected.contains_key("haloce_evolved"));
        let _ = std::fs::remove_dir_all(common);
    }

    #[test]
    fn detect_editing_kit_paths_ignores_folder_without_tags_child() {
        let common = crate::core::test_kits::unique_temp_path("ek-detect-tags-required");
        std::fs::create_dir_all(common.join("H3EK")).unwrap();
        std::fs::create_dir_all(common.join("H4EK").join("tags")).unwrap();

        let detected = detect_editing_kit_paths_in_common_roots(vec![common.clone()]);

        assert!(!detected.contains_key("halo3_mcc"));
        assert_eq!(detected.get("halo4_mcc"), Some(&common.join("H4EK")));
        let _ = std::fs::remove_dir_all(common);
    }

    #[test]
    fn detected_and_saved_kits_fill_only_the_blank_path_boxes() {
        let profile = |id: &str, game: &str, root: &str| CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: id.to_owned(),
            name: id.to_owned(),
            game: GameId::from_id(game).expect("a known game"),
            root: PathBuf::from(root),
            icon: None,
            tags_folder: None,
            data_folder: None,
        };
        let mut prefs = GuiPrefs::default();
        prefs.editing_kit_paths.clear();
        prefs.custom_editing_kit_profiles = vec![
            profile("h3", "halo3_mcc", "C:/Steam/H3EK"),
            profile("h4", "halo4_mcc", "C:/Steam/H4EK"),
        ];
        let mut inputs = HashMap::from([
            ("halo3_mcc".to_owned(), "C:/Custom/H3EK".to_owned()),
            ("halo4_mcc".to_owned(), String::new()),
        ]);

        let filled = fill_blank_editing_kit_inputs(&mut inputs, &prefs);

        assert_eq!(filled, 1);
        assert_eq!(inputs["halo3_mcc"], "C:/Custom/H3EK", "typed text is kept");
        assert_eq!(inputs["halo4_mcc"], PathBuf::from("C:/Steam/H4EK").display().to_string());
    }

    #[test]
    fn parse_steam_library_paths_reads_libraryfolders_vdf_paths() {
        let text = r#"
            "libraryfolders"
            {
                "0"
                {
                    "path"      "C:\\Program Files (x86)\\Steam"
                }
                "1"
                {
                    "path"      "D:\\SteamLibrary"
                }
            }
        "#;

        let paths = parse_steam_library_paths(text);

        assert!(paths.contains(&PathBuf::from(r"C:\Program Files (x86)\Steam")));
        assert!(paths.contains(&PathBuf::from(r"D:\SteamLibrary")));
    }
}
