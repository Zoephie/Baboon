//! Editing-kit discovery and Steam library path parsing.

use super::*;

const CAMPAIGN_EVOLVED_INSTALL_FOLDER: &str = "Halo Campaign Evolved";

/// Converts legacy game-keyed entries and discovered installs to ordinary profiles.
/// Missing installs are retained during migration; validation is a separate concern.
pub(in crate::app) fn add_standard_editing_kit_profiles(
    profiles: &mut Vec<CustomEditingKitProfile>,
    paths: &HashMap<GameId, PathBuf>,
) -> usize {
    let mut added = 0;
    for shortcut in EDITING_KIT_SHORTCUTS {
        let Some(path) = paths
            .get(&shortcut.game)
            .filter(|path| !path.as_os_str().is_empty())
        else {
            continue;
        };
        let (root, tags) = standard_kit_folders(shortcut, path);
        if kit_is_profiled(profiles, &tags) {
            continue;
        }
        profiles.push(standard_profile(profiles, shortcut, root));
        added += 1;
    }
    crate::app::kits::recovery::assign_recovery_names(profiles);
    added
}

/// Make `path`, typed or browsed to in the first-run wizard, `shortcut`'s
/// game's kit, as Finish saves it: a profile already on its tags folder
/// leaves everything as it is, a standard profile of that game (the one an
/// earlier typed path or the legacy setting made) is moved to it, and
/// otherwise a standard profile is added. Returns whether `profiles`
/// changed.
///
/// **Touches the disk** (the kit's layout is resolved), so it is for the
/// moment the path is committed, not for a draw.
pub(in crate::app) fn set_standard_editing_kit_profile(
    profiles: &mut Vec<CustomEditingKitProfile>,
    shortcut: EditingKitShortcut,
    path: &Path,
) -> bool {
    let (root, tags) = standard_kit_folders(shortcut, path);
    if kit_is_profiled(profiles, &tags) {
        return false;
    }
    let id = standard_profile_id(shortcut);
    if let Some(profile) = profiles.iter_mut().find(|profile| profile.id == id && profile.game == shortcut.game) {
        profile.root = root;
        profile.tags_folder = None;
        profile.data_folder = None;
    } else {
        let profile = standard_profile(profiles, shortcut, root);
        profiles.push(profile);
    }
    crate::app::kits::recovery::assign_recovery_names(profiles);
    true
}

/// Configure `root` as `game`'s kit the way Finish in the first-run wizard
/// does, for tests that used to set the retired per-game path.
#[cfg(test)]
pub(in crate::app) fn configure_standard_kit(prefs: &mut GuiPrefs, game: GameId, root: &Path) {
    let shortcut = EDITING_KIT_SHORTCUTS
        .into_iter()
        .find(|shortcut| shortcut.game == game)
        .expect("a game with an editing kit");
    set_standard_editing_kit_profile(&mut prefs.custom_editing_kit_profiles, shortcut, root);
}

/// The root and tags folder of the standard kit at `path`: its validated
/// layout's, or where they would be when it does not validate.
fn standard_kit_folders(shortcut: EditingKitShortcut, path: &Path) -> (PathBuf, PathBuf) {
    let layout = validate_builtin_editing_kit(shortcut, Some(path));
    let root = layout
        .layout()
        .map(|layout| layout.root.clone())
        .unwrap_or_else(|| canonical_or_clean(path));
    let tags = layout
        .layout()
        .map(|layout| layout.tags.clone())
        .unwrap_or_else(|| root.join("tags"));
    (root, tags)
}

/// Kits may share a root (a CE or H2 kit choosing another tags folder
/// beside the stock one), so a kit is already there only when a profile
/// uses its tags folder.
fn kit_is_profiled(profiles: &[CustomEditingKitProfile], tags: &Path) -> bool {
    profiles
        .iter()
        .any(|profile| same_recent_path(&profile_tags_folder_checked(profile), tags))
}

/// The stable id of `shortcut`'s game's standard profile, so reading legacy
/// preferences again never churns identities.
fn standard_profile_id(shortcut: EditingKitShortcut) -> String {
    let index = EDITING_KIT_SHORTCUTS
        .iter()
        .position(|candidate| candidate.game == shortcut.game)
        .unwrap_or_default();
    uuid::Uuid::from_u128(0xbab00000000040008000000000000000 + index as u128).to_string()
}

fn standard_profile(
    profiles: &[CustomEditingKitProfile],
    shortcut: EditingKitShortcut,
    root: PathBuf,
) -> CustomEditingKitProfile {
    let mut id = standard_profile_id(shortcut);
    if profiles.iter().any(|profile| profile.id == id) {
        id = uuid::Uuid::new_v4().to_string();
    }
    CustomEditingKitProfile {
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
    }
}

pub(in crate::app) fn detect_editing_kit_paths() -> HashMap<GameId, PathBuf> {
    detect_editing_kit_paths_in_common_roots(steam_common_roots())
}

pub(in crate::app) fn detect_editing_kit_paths_in_common_roots<I>(
    common_roots: I,
) -> HashMap<GameId, PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut detected = HashMap::new();
    for common_root in common_roots {
        let campaign_evolved = common_root.join(CAMPAIGN_EVOLVED_INSTALL_FOLDER);
        if !detected.contains_key(&GameId::CampaignEvolved)
            && crate::core::source::find_paks_dir(&campaign_evolved).is_some()
        {
            detected.insert(GameId::CampaignEvolved, campaign_evolved);
        }

        for shortcut in EDITING_KIT_SHORTCUTS {
            if shortcut.game.is_campaign_evolved() {
                continue;
            }
            if detected.contains_key(&shortcut.game) {
                continue;
            }
            let candidate = common_root.join(shortcut.label());
            if candidate.is_dir() && candidate.join("tags").is_dir() {
                detected.insert(shortcut.game, candidate);
            }
        }
    }
    detected
}

/// Fill every blank kit path box from the kits Baboon has configured: a
/// saved or just-detected profile, the first of its game. A box the user has
/// typed in is left alone, as the page's own text promises ("Detected paths
/// fill only empty entries").
pub(in crate::app) fn fill_blank_editing_kit_inputs(
    inputs: &mut HashMap<GameId, String>,
    prefs: &GuiPrefs,
) -> usize {
    let mut filled = 0;
    for (game, root) in crate::app::kits::configured_kit_roots(prefs) {
        if !EDITING_KIT_SHORTCUTS.iter().any(|shortcut| shortcut.game == game) {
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
            assert_eq!(detected.get(&shortcut.game), Some(&expected));
        }
        let _ = std::fs::remove_dir_all(common);
    }

    #[test]
    fn detect_editing_kit_paths_ignores_campaign_evolved_without_containers() {
        let common = crate::core::test_kits::unique_temp_path("ek-detect-campaign-evolved-containers-required");
        std::fs::create_dir_all(common.join("Halo Campaign Evolved")).unwrap();

        let detected = detect_editing_kit_paths_in_common_roots(vec![common.clone()]);

        assert!(!detected.contains_key(&GameId::CampaignEvolved));
        let _ = std::fs::remove_dir_all(common);
    }

    #[test]
    fn detect_editing_kit_paths_ignores_folder_without_tags_child() {
        let common = crate::core::test_kits::unique_temp_path("ek-detect-tags-required");
        std::fs::create_dir_all(common.join("H3EK")).unwrap();
        std::fs::create_dir_all(common.join("H4EK").join("tags")).unwrap();

        let detected = detect_editing_kit_paths_in_common_roots(vec![common.clone()]);

        assert!(!detected.contains_key(&GameId::Halo3));
        assert_eq!(detected.get(&GameId::Halo4), Some(&common.join("H4EK")));
        let _ = std::fs::remove_dir_all(common);
    }

    /// A typed kit path adds its game's standard profile; typed again
    /// elsewhere it moves that profile rather than adding another, keeping
    /// a name the user gave it; a path some profile already uses changes
    /// nothing; and a custom profile of the game is never touched.
    #[test]
    fn a_typed_kit_path_adds_or_moves_the_standard_profile() {
        let root = crate::core::test_kits::unique_temp_dir("standard-profile");
        let (first, second) = (root.join("H3EK"), root.join("H3EK-2"));
        for kit in [&first, &second] {
            std::fs::create_dir_all(kit.join("tags")).unwrap();
        }
        let shortcut = EDITING_KIT_SHORTCUTS
            .into_iter()
            .find(|shortcut| shortcut.game == GameId::Halo3)
            .unwrap();
        let custom = CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "custom".to_owned(),
            name: "My mod".to_owned(),
            game: GameId::Halo3,
            root: root.join("Mod"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        };
        let mut profiles = vec![custom.clone()];

        assert!(set_standard_editing_kit_profile(&mut profiles, shortcut, &first));
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[1].name, shortcut.label());
        assert!(same_recent_path(&profiles[1].root, &canonical_or_clean(&first)));
        profiles[1].name = "Renamed".to_owned();

        assert!(!set_standard_editing_kit_profile(&mut profiles, shortcut, &first), "already there");
        assert!(set_standard_editing_kit_profile(&mut profiles, shortcut, &second));
        assert_eq!(profiles.len(), 2, "moved, not added: {profiles:?}");
        assert!(same_recent_path(&profiles[1].root, &canonical_or_clean(&second)));
        assert_eq!(profiles[1].name, "Renamed");
        assert_eq!(profiles[0].root, custom.root);
        assert_eq!(profiles[0].name, custom.name);

        // A path the custom profile uses is that kit, already set up.
        assert!(!set_standard_editing_kit_profile(&mut profiles, shortcut, &custom.root));
        let _ = std::fs::remove_dir_all(&root);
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
        let prefs = GuiPrefs {
            custom_editing_kit_profiles: vec![
                profile("h3", "halo3_mcc", "C:/Steam/H3EK"),
                profile("h4", "halo4_mcc", "C:/Steam/H4EK"),
            ],
            ..GuiPrefs::default()
        };
        let mut inputs = HashMap::from([
            (GameId::Halo3, "C:/Custom/H3EK".to_owned()),
            (GameId::Halo4, String::new()),
        ]);

        let filled = fill_blank_editing_kit_inputs(&mut inputs, &prefs);

        assert_eq!(filled, 1);
        assert_eq!(inputs[&GameId::Halo3], "C:/Custom/H3EK", "typed text is kept");
        assert_eq!(inputs[&GameId::Halo4], PathBuf::from("C:/Steam/H4EK").display().to_string());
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
