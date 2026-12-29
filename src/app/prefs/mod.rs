//! Preferences and last-session persistence, including legacy migration.
//! It owns preference/session serialization and migration; interactive settings presentation belongs to the UI layer.

use crate::app::kits::detect::add_standard_editing_kit_profiles;
use super::*;
use crate::app::kits::safe_custom_icon_relative_path;
use crate::app::editor::default_color_swatches;
use crate::app::browser::{BrowserMode, BrowserSearchScope, BrowserSort};
use crate::app::model_preview::prefs::ViewportPrefs;

pub(super) fn prefs_path() -> PathBuf {
    crate::core::storage::data_path("prefs.json")
}

pub(super) fn terminal_logs_dir() -> PathBuf {
    crate::core::storage::data_path("terminal-logs")
}

fn legacy_prefs_path() -> PathBuf {
    crate::core::storage::legacy_installed_path("prefs.json")
}

/// What reading the preferences file gave: its path and text, nothing at
/// all, or the file that could not be read and why.
type PrefsRead = Result<Option<(PathBuf, String)>, (PathBuf, std::io::Error)>;

/// The stored preferences text and the file it came from, or `None` when
/// there is no preferences file yet.
///
/// The legacy file is read only when the current one is missing. Any other
/// failure (permission denied, or a file another program holds open on
/// Windows) is returned as an error naming the file: falling back then loaded
/// a years-old legacy file, or nothing, and the next automatic save wrote that
/// over the current preferences.
fn read_prefs_text_at(current: &Path, legacy: &Path) -> PrefsRead {
    for path in [current, legacy] {
        match fs::read_to_string(path) {
            Ok(text) => return Ok(Some((path.to_path_buf(), text))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err((path.to_path_buf(), error)),
        }
    }
    Ok(None)
}

/// Everything startup reads from `prefs.json`, which is read and parsed once.
pub(super) struct StoredPrefs {
    pub(super) prefs: GuiPrefs,
    /// A line for the status bar when the file could not be used and defaults
    /// are in use instead: without it, the only sign that every setting had
    /// reset was the settings themselves.
    pub(super) notice: Option<String>,
    pub(super) first_run_complete: bool,
    /// The file exists but could not be read. Automatic saves are held back
    /// for the session, so defaults are never written over a file that may
    /// still be intact.
    pub(super) writes_blocked: bool,
}

pub(super) fn load_stored_prefs() -> StoredPrefs {
    stored_prefs_from_text(read_prefs_text_at(&prefs_path(), &legacy_prefs_path()))
}

fn stored_prefs_from_text(read: PrefsRead) -> StoredPrefs {
    let defaults = |notice: Option<String>, first_run_complete: bool, writes_blocked: bool| StoredPrefs {
        prefs: GuiPrefs::default(),
        notice,
        first_run_complete,
        writes_blocked,
    };
    let (path, text) = match read {
        Ok(Some(read)) => read,
        Ok(None) => return defaults(None, false, false),
        Err((path, error)) => {
            let notice = format!(
                "Preferences in {} could not be read ({error}); defaults are in use and will not be saved over it",
                path.display()
            );
            eprintln!("{notice}");
            // The file exists, so this is not a first launch.
            return defaults(Some(notice), true, true);
        }
    };
    let first_run_complete = first_run_complete_from_text(Some(&text));
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        let kept = set_aside_unreadable_prefs(&path);
        return defaults(Some(unreadable_prefs_notice(&path, kept.as_deref())), first_run_complete, false);
    };
    let prefs = prefs_from_value(&value);
    if let Some(migrated) = editing_kit_migration(&value, &prefs)
        && let Ok(text) = serde_json::to_string_pretty(&migrated)
        && let Err(error) = crate::core::fs_atomic::write_atomic(&prefs_path(), text.as_bytes())
    {
        eprintln!("Could not save editing-kit migration: {error}");
    }
    StoredPrefs {
        prefs,
        notice: None,
        first_run_complete,
        writes_blocked: false,
    }
}

fn first_run_complete_from_text(text: Option<&str>) -> bool {
    let Some(text) = text else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        // A pre-existing but malformed preference file still means this is not
        // the user's first launch; normal preference loading will use defaults.
        return true;
    };
    value
        .get("first_run_complete")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// What the status bar says when the preferences file could not be read.
fn unreadable_prefs_notice(path: &Path, kept: Option<&Path>) -> String {
    match kept {
        Some(kept) => format!(
            "Preferences in {} could not be read; defaults are in use and the file was kept as {}",
            path.display(),
            kept.display()
        ),
        None => format!(
            "Preferences in {} could not be read or moved aside; defaults are in use",
            path.display()
        ),
    }
}

/// Move a preferences file that cannot be parsed aside, kept, before Baboon
/// carries on with defaults. The defaults differ from what is stored, so the
/// next automatic save replaced the file within a second: every kit profile,
/// favourite, shortcut and theme choice gone, with nothing left to recover.
fn set_aside_unreadable_prefs(path: &Path) -> Option<PathBuf> {
    match crate::core::keywords::set_aside(path) {
        Ok(kept) => {
            eprintln!(
                "Preferences in {} could not be read; kept as {} and defaults used",
                path.display(),
                kept.display()
            );
            Some(kept)
        }
        Err(error) => {
            eprintln!("Preferences in {} could not be read or moved aside: {error}", path.display());
            None
        }
    }
}

/// The stored preferences with editing kits in their current form, when that
/// differs from what is stored. A profile for a game this build doesn't know
/// is kept as it was, so it never gets a recovery name and would look due for
/// the upgrade every launch; comparing first writes the file once, not every
/// time.
fn editing_kit_migration(value: &Value, prefs: &GuiPrefs) -> Option<Value> {
    let due = value.get("editing_kit_profiles").and_then(Value::as_array).is_some_and(|entries| {
        entries.iter().any(|entry| {
            entry.get("recovery").and_then(|r| r.get("name")).and_then(Value::as_str).is_none_or(str::is_empty)
        })
    }) || (value.get("editing_kit_profiles").is_none()
        && (value.get("editing_kit_paths").is_some() || value.get("custom_editing_kit_profiles").is_some()));
    if !due {
        return None;
    }
    // Preserve unrelated preferences and onboarding state during the upgrade.
    let mut migrated = value.clone();
    let object = migrated.as_object_mut()?;
    object.remove("editing_kit_paths");
    object.remove("custom_editing_kit_profiles");
    let profiles = stored_profile_values(prefs, &prefs.custom_editing_kit_profiles);
    object.insert("editing_kit_profiles".to_owned(), Value::Array(profiles));
    (&migrated != value).then_some(migrated)
}

/// A theme slot's id as the preferences file holds it: lowercase. Before
/// theme files there were two light looks, kept as `"warm"` and
/// `"classic"`; they read as the built-ins they became. A missing value is
/// the slot's built-in.
fn theme_id(value: Option<&Value>, slot: crate::app::ui_kit::themes::BuiltIn) -> String {
    use crate::app::ui_kit::themes::BuiltIn;
    match value
        .and_then(Value::as_str)
        .map(|id| id.trim().to_lowercase())
    {
        Some(id) if id == "warm" => BuiltIn::Light.id().to_owned(),
        Some(id) if id == "classic" => BuiltIn::ClassicLight.id().to_owned(),
        Some(id) if !id.is_empty() => id,
        _ => slot.id().to_owned(),
    }
}

/// Decodes stored preferences, falling back to the default for anything the
/// file does not carry — which is how a file written before a preference
/// existed keeps working.
fn prefs_from_value(value: &Value) -> GuiPrefs {
    let saved_scope = value.get("browser_search_scope");
    let mut browser_search_scope = BrowserSearchScope {
        tags: saved_scope
            .and_then(|v| v.get("tags"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
        folders: saved_scope
            .and_then(|v| v.get("folders"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        keywords: saved_scope
            .and_then(|v| v.get("keywords"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    if !browser_search_scope.tags && !browser_search_scope.folders && !browser_search_scope.keywords
    {
        browser_search_scope = BrowserSearchScope::default();
    }
    let browser_mode = browser_mode_from_str(value.get("browser_mode").and_then(Value::as_str))
        .unwrap_or_default();
    let browser_sort = browser_sort_from_str(value.get("browser_sort").and_then(Value::as_str))
        .unwrap_or_default();
    let terminal_open_games = terminal_open_games_from_value(value);
    let mut prefs = GuiPrefs {
        browser_mode,
        browser_sort,
        browser_search_scope,
        nested_default: nested_default_from_str(
            value.get("nested_default").and_then(Value::as_str),
        )
        .unwrap_or_default(),
        show_browser_prefixes: value
            .get("show_browser_prefixes")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        folders_before_tags: value
            .get("folders_before_tags")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        double_click_to_open_tags: value
            .get("double_click_to_open_tags")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        reveal_active_tab_in_browser: value.get("reveal_active_tab_in_browser")
            .and_then(Value::as_bool).unwrap_or(false),
        session_restore: value
            .get("session_restore")
            .and_then(Value::as_str)
            .and_then(SessionRestore::from_str)
            .unwrap_or_else(|| {
                // Migrate the old boolean: true → Always, absent/false → Ask.
                match value
                    .get("auto_restore_last_session")
                    .and_then(Value::as_bool)
                {
                    Some(true) => SessionRestore::Always,
                    _ => SessionRestore::Ask,
                }
            }),
        update_channel: value
            .get("update_channel")
            .and_then(Value::as_str)
            .and_then(UpdateChannel::from_str)
            .unwrap_or_default(),
        check_updates_on_startup: value
            .get("check_updates_on_startup")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        show_block_sizes: value
            .get("show_block_sizes")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        string_list_checkboxes: value.get("string_list_checkboxes").and_then(Value::as_bool).unwrap_or(false),
        string_list_wrap_text: value.get("string_list_wrap_text").and_then(Value::as_bool).unwrap_or(false),
        shader_grid_classic: value.get("shader_grid_classic").and_then(Value::as_bool).unwrap_or(false),
        task_density: TaskDensity::from_key(value.get("task_density").and_then(Value::as_str)).unwrap_or_default(),
        task_rows_spaced: value.get("task_rows_spaced").and_then(Value::as_bool).unwrap_or(true),
        task_show_priority: value.get("task_show_priority").and_then(Value::as_bool).unwrap_or(true),
        angles_in_degrees: value
            .get("angles_in_degrees")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        scroll_to_cycle_dropdowns: value
            .get("scroll_to_cycle_dropdowns")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        confirm_container_overwrite: value
            .get("confirm_container_overwrite")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        confirm_runtime_poke: value
            .get("confirm_runtime_poke")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        enable_chimp: value
            .get("enable_chimp")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        chimp_output_dir: value
            .get("chimp_output_dir")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        chimp_usmap_path: value
            .get("chimp_usmap_path")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        expert_mode: value
            .get("expert_mode")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        dark_mode: value
            .get("dark_mode")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        follow_system_theme: value
            .get("follow_system_theme")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| value.get("dark_mode").and_then(Value::as_bool).is_none()),
        light_theme: theme_id(
            value.get("light_theme"),
            crate::app::ui_kit::themes::BuiltIn::Light,
        ),
        dark_theme: theme_id(
            value.get("dark_theme"),
            crate::app::ui_kit::themes::BuiltIn::Dark,
        ),
        ui_scale: value
            .get("ui_scale")
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .unwrap_or(DEFAULT_UI_SCALE)
            .clamp(MIN_UI_SCALE, MAX_UI_SCALE),
        scroll_speed: value
            .get("scroll_speed")
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .unwrap_or(DEFAULT_SCROLL_SPEED)
            .clamp(MIN_SCROLL_SPEED, MAX_SCROLL_SPEED),
        zoom_speed: value
            .get("zoom_speed")
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .unwrap_or(DEFAULT_ZOOM_SPEED)
            .clamp(MIN_ZOOM_SPEED, MAX_ZOOM_SPEED),
        // An older `model_preview_size` is ignored: the viewport fills the
        // space the sidebar leaves.
        viewport: ViewportPrefs::from_json(value),
        preview_layouts: crate::app::ui_kit::pane_layouts::PreviewLayouts::from_json(value.get("preview_layouts")),
        scene_sound: crate::app::audio::scene::SceneSoundPrefs::from_json(value.get("scene_sound")),
        bitmap_preview_view: BitmapPreviewViewSettings {
            bg: value
                .get("bitmap_preview_background")
                .and_then(Value::as_str)
                .and_then(BitmapPreviewBg::from_str)
                .unwrap_or(BitmapPreviewBg::DarkGray),
            show_checkerboard: value
                .get("bitmap_preview_checkerboard")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            show_border: value
                .get("bitmap_preview_border")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            sidebar_width: value
                .get("bitmap_preview_sidebar_width")
                .and_then(Value::as_f64)
                .map(|value| value as f32)
                .filter(|width| width.is_finite())
                .unwrap_or(DEFAULT_BITMAP_SIDEBAR_WIDTH)
                .clamp(MIN_BITMAP_SIDEBAR_WIDTH, MAX_BITMAP_SIDEBAR_WIDTH),
            sprites: {
                let defaults = SpriteOverlaySettings::default();
                let flag = |key: &str, default: bool| {
                    value.get(key).and_then(Value::as_bool).unwrap_or(default)
                };
                SpriteOverlaySettings {
                    show_all: flag("bitmap_sprites_show_all", defaults.show_all),
                    show_content: flag("bitmap_sprites_show_content", defaults.show_content),
                    show_registration: flag(
                        "bitmap_sprites_show_registration",
                        defaults.show_registration,
                    ),
                    show_image_registration: flag(
                        "bitmap_sprites_show_image_registration",
                        defaults.show_image_registration,
                    ),
                    pin_registration: flag(
                        "bitmap_sprites_pin_registration",
                        defaults.pin_registration,
                    ),
                    playback_fps: value
                        .get("bitmap_sprites_playback_fps")
                        .and_then(Value::as_u64)
                        .map_or(defaults.playback_fps, |fps| {
                            fps.clamp(1, u64::from(MAX_SPRITE_PLAYBACK_FPS)) as u32
                        }),
                }
            },
        },
        kit_shortcut_layouts: load_map_entries(value, "kit_shortcut_layouts"),
        shortcut_order: value.get("shortcut_order").and_then(Value::as_array)
            .map(|keys| keys.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default(),
        shortcut_overrides: load_map_entries(value, "shortcut_overrides"),
        hidden_shortcuts: load_string_set(value, "hidden_shortcuts"),
        blender_shortcut_migrated: value.get("blender_shortcut_migrated").and_then(Value::as_bool).unwrap_or(false),
        app_shortcuts: value.get("app_shortcuts").and_then(Value::as_array)
            .map(|entries| entries.iter().filter_map(|entry| serde_json::from_value(entry.clone()).ok()).collect())
            .unwrap_or_default(),
        blender_path: value
            .get("blender_path")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        ek_folder_aliases: load_ek_folder_aliases(value),
        custom_editing_kit_profiles: load_unified_editing_kit_profiles(value),
        tool_commands_window_pos: load_pos2(value, "tool_commands_window_pos"),
        tool_commands_window_size: load_vec2(value, "tool_commands_window_size"),
        tool_commands_left_width: value
            .get("tool_commands_left_width")
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .unwrap_or(DEFAULT_TOOL_COMMANDS_LEFT_WIDTH)
            .max(MIN_TOOL_COMMANDS_LEFT_WIDTH),
        tool_commands_collapsed_categories: load_string_set(
            value,
            "tool_commands_collapsed_categories",
        ),
        recent_folders: load_path_list(value, "recent_folders"),
        editing_kit_favorites: load_editing_kit_favorites(value),
        editing_kit_recents: load_kit_path_lists(value, "editing_kit_recents").into_iter().map(|kit| {
            EditingKitRecents { tags_root: kit.tags_root, tags: kit.tags.into_iter().take(MAX_RECENT_CLOSED_TAGS).collect() }
        }).filter(|kit| !kit.tags.is_empty()).collect(),
        recents_handled_session: value.get("recents_handled_session").and_then(Value::as_str).map(str::to_owned),
        browser_section_states: load_map_entries(value, "browser_section_states"),
        custom_color_swatches: load_custom_color_swatches(value),
        palette_last_dir: value
            .get("palette_last_dir")
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        terminal_open_games: terminal_open_games.known,
        unusable_kit_entries: UnusableKitEntries {
            terminal_games: terminal_open_games.unknown,
            profiles: entries_for_unsupported_games(
                value
                    .get("editing_kit_profiles")
                    .or_else(|| value.get("custom_editing_kit_profiles")),
            ),
            aliases: entries_for_unsupported_games(value.get("ek_folder_aliases")),
        },
        unknown: UnknownPrefs {
            keys: unknown_top_level_keys(value),
            profile_fields: unknown_profile_fields(value),
        },
    };
    crate::app::shell::shortcuts::migrate_blender_shortcut(&mut prefs);
    prefs
}

/// Keys an older build wrote that this one reads, if at all, only to upgrade
/// from, and deliberately does not write back.
const RETIRED_PREF_KEYS: [&str; 5] = [
    "auto_restore_last_session",
    "custom_editing_kit_profiles",
    "editing_kit_paths",
    "model_preview_size",
    // Never read: the storage mode is the folder that holds prefs.json.
    "storage_mode",
];

/// The profile fields this build reads and writes.
const PROFILE_KEYS: [&str; 10] = [
    "id", "read_only", "git_tracked", "name", "game", "root", "icon", "recovery", "tags_folder", "data_folder",
];

/// The stored top-level keys this build neither writes nor retires, such as a
/// preference a newer build added. The writer rebuilds the file from what it
/// knows, so without these one save from an older build deleted them.
fn unknown_top_level_keys(value: &Value) -> serde_json::Map<String, Value> {
    let Some(stored) = value.as_object() else {
        return serde_json::Map::new();
    };
    // What the writer produces is what this build knows, so a new preference
    // needs no second list kept in step with it.
    let written = prefs_to_value(&GuiPrefs::default(), true);
    let known = written.as_object();
    stored
        .iter()
        .filter(|(key, _)| {
            !RETIRED_PREF_KEYS.contains(&key.as_str()) && !known.is_some_and(|known| known.contains_key(key.as_str()))
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The fields of each stored profile this build doesn't read, by profile id,
/// so a field a newer build added to a supported kit survives a save. A
/// profile for an unsupported game is kept whole elsewhere.
fn unknown_profile_fields(value: &Value) -> HashMap<String, serde_json::Map<String, Value>> {
    value
        .get("editing_kit_profiles")
        .or_else(|| value.get("custom_editing_kit_profiles"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| saved_game(entry).is_some())
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?.trim();
            let fields: serde_json::Map<String, Value> = entry
                .as_object()?
                .iter()
                .filter(|(key, _)| !PROFILE_KEYS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            (!fields.is_empty()).then(|| (id.to_owned(), fields))
        })
        .collect()
}

/// Adds the fields in `extra` that `object` doesn't already have.
fn keep_unknown_fields(object: &mut Value, extra: Option<&serde_json::Map<String, Value>>) {
    if let (Some(object), Some(extra)) = (object.as_object_mut(), extra) {
        for (key, value) in extra {
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
}

/// The stored profile array: the usable profiles with any fields this build
/// doesn't read, then the profiles for games it doesn't support.
fn stored_profile_values(prefs: &GuiPrefs, profiles: &[CustomEditingKitProfile]) -> Vec<Value> {
    let mut values = custom_editing_kit_profiles_value(profiles);
    for (value, profile) in values.iter_mut().zip(profiles) {
        keep_unknown_fields(value, prefs.unknown.profile_fields.get(&profile.id));
    }
    values.extend(prefs.unusable_kit_entries.profiles.iter().cloned());
    values
}

/// The entries of a profile or alias array whose `game` this build does not
/// support — missing, empty or unknown, such as one a newer Baboon added.
///
/// They used to be dropped while loading, so the next save deleted them for
/// good. They are kept as written instead, never offered as kits, and written
/// back after the usable ones. An entry naming a supported game is the
/// loader's to accept or reject, never kept here, so no entry is both.
fn entries_for_unsupported_games(entries: Option<&Value>) -> Vec<Value> {
    entries
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter(|entry| saved_game(entry).is_none())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// The supported game a stored profile or alias names, read the same way by
/// every reader: the profile and alias loaders and the keeper of unsupported
/// entries. They once disagreed on surrounding spaces, so a padded id was
/// supported to one and rejected by the other, kept by neither, and deleted by
/// the next save.
fn saved_game(entry: &Value) -> Option<GameId> {
    entry.get("game").and_then(Value::as_str).and_then(|game| game_for_saved_id(game.trim()))
}

/// A stored object decoded entry by entry. Decoded whole, one entry this
/// build could not read (an override missing its name, say) emptied the map
/// for every kit, and the next save wrote it back empty.
fn load_map_entries<T: serde::de::DeserializeOwned>(value: &Value, key: &str) -> HashMap<String, T> {
    value
        .get(key)
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(key, entry)| T::deserialize(entry).ok().map(|entry| (key.clone(), entry)))
                .collect()
        })
        .unwrap_or_default()
}

/// Serializes a map in key order. The preferences file is written whole on
/// every change, and a hash map's order differs from one run to the next, so
/// the file reordered itself on every save: noise for anyone keeping a
/// portable install under version control.
pub(in crate::app) fn serialize_sorted_map<K, V, S>(map: &HashMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
where
    K: Ord + serde::Serialize,
    V: serde::Serialize,
    S: serde::Serializer,
{
    serializer.collect_map(map.iter().collect::<std::collections::BTreeMap<_, _>>())
}

/// [`serialize_sorted_map`] for a set.
pub(in crate::app) fn serialize_sorted_set<T, S>(set: &HashSet<T>, serializer: S) -> Result<S::Ok, S::Error>
where
    T: Ord + serde::Serialize,
    S: serde::Serializer,
{
    let mut items: Vec<&T> = set.iter().collect();
    items.sort();
    serializer.collect_seq(items)
}

fn load_pos2(value: &Value, key: &str) -> Option<egui::Pos2> {
    let arr = value.get(key)?.as_array()?;
    let x = arr.first()?.as_f64()? as f32;
    let y = arr.get(1)?.as_f64()? as f32;
    Some(egui::pos2(x, y))
}

fn load_vec2(value: &Value, key: &str) -> Option<Vec2> {
    let arr = value.get(key)?.as_array()?;
    let x = arr.first()?.as_f64()? as f32;
    let y = arr.get(1)?.as_f64()? as f32;
    Some(Vec2::new(
        x.max(MIN_TOOL_COMMANDS_WINDOW_SIZE.x),
        y.max(MIN_TOOL_COMMANDS_WINDOW_SIZE.y),
    ))
}

fn load_string_set(value: &Value, key: &str) -> HashSet<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn load_path_list(value: &Value, key: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(items) = value.get(key).and_then(Value::as_array) {
        for item in items {
            let Some(path) = item.as_str().map(str::trim).filter(|path| !path.is_empty()) else {
                continue;
            };
            let path = clean_recent_path(&PathBuf::from(path));
            if !paths
                .iter()
                .any(|existing| same_recent_path(existing, &path))
            {
                paths.push(path);
            }
            if paths.len() >= MAX_RECENT_FOLDERS {
                break;
            }
        }
    }
    paths
}

fn load_editing_kit_paths(value: &Value) -> HashMap<GameId, PathBuf> {
    let mut paths = HashMap::new();
    let Some(entries) = value.get("editing_kit_paths").and_then(Value::as_object) else {
        return paths;
    };
    for shortcut in EDITING_KIT_SHORTCUTS {
        let Some(path) = entries
            .get(shortcut.game.as_str())
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
        else {
            continue;
        };
        paths.insert(shortcut.game, PathBuf::from(path));
    }
    paths
}

fn load_editing_kit_favorites(value: &Value) -> Vec<EditingKitFavorites> {
    load_kit_path_lists(value, "editing_kit_favorites")
}

fn load_kit_path_lists(value: &Value, field: &str) -> Vec<EditingKitFavorites> {
    let Some(kits) = value.get(field).and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut favorites: Vec<EditingKitFavorites> = Vec::new();
    for kit in kits {
        let Some(root) = kit
            .get("tags_root")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|root| !root.is_empty())
        else {
            continue;
        };
        let root = clean_recent_path(&PathBuf::from(root));
        let relative_paths = relative_path_list(kit, "tags");
        let folder_paths = relative_path_list(kit, "folders");
        if relative_paths.is_empty() && folder_paths.is_empty() {
            continue;
        }
        if let Some(existing) = favorites
            .iter_mut()
            .find(|existing| same_recent_path(&existing.tags_root, &root))
        {
            merge_unique(&mut existing.tags, relative_paths);
            merge_unique(&mut existing.folders, folder_paths);
        } else {
            favorites.push(EditingKitFavorites {
                tags_root: root,
                tags: relative_paths,
                folders: folder_paths,
            });
        }
    }
    favorites
}

/// A kit's stored list of tag or folder paths under `key`: trimmed, safely
/// relative, and without repeats.
fn relative_path_list(kit: &Value, key: &str) -> Vec<PathBuf> {
    let paths = kit
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .filter_map(|path| clean_favorite_relative_path(PathBuf::from(path)));
    let mut unique = Vec::new();
    merge_unique(&mut unique, paths);
    unique
}

/// Appends each of `from` that `into` doesn't already hold.
fn merge_unique(into: &mut Vec<PathBuf>, from: impl IntoIterator<Item = PathBuf>) {
    for path in from {
        if !into.iter().any(|existing| same_recent_path(existing, &path)) {
            into.push(path);
        }
    }
}

pub(super) fn clean_favorite_relative_path(path: PathBuf) -> Option<PathBuf> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return None;
    }
    Some(path)
}

fn load_custom_color_swatches(value: &Value) -> Vec<Option<ColorPaletteSwatch>> {
    let Some(items) = value.get("custom_color_swatches").and_then(Value::as_array) else {
        return default_color_swatches();
    };
    let legacy = items.len() <= LEGACY_CUSTOM_COLOR_SWATCH_COUNT;
    let mut swatches = if legacy {
        default_color_swatches()
    } else {
        vec![None; CUSTOM_COLOR_SWATCH_COUNT]
    };
    let start = if legacy {
        CUSTOM_COLOR_SWATCH_COUNT - LEGACY_CUSTOM_COLOR_SWATCH_COUNT
    } else {
        0
    };
    for (index, item) in items.iter().take(CUSTOM_COLOR_SWATCH_COUNT).enumerate() {
        swatches[start + index] = if let Some(text) = item.as_str() {
            ColorPaletteSwatch::parse_rgba_hex(text).map(ColorPaletteSwatch::unnamed)
        } else {
            let rgba = item
                .get("rgba")
                .and_then(Value::as_str)
                .and_then(ColorPaletteSwatch::parse_rgba_hex);
            rgba.map(|rgba| {
                let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
                ColorPaletteSwatch::named(rgba, name)
            })
        };
    }
    swatches
}

/// `path` without a Windows verbatim prefix (`\\?\C:\…`, `\\?\UNC\…`), the
/// spelling `canonicalize` returns. Done on path components rather than on
/// the displayed text, which replaced any bytes that weren't valid UTF-8, so
/// such a path no longer named its folder.
pub(in crate::app) fn clean_recent_path(path: &Path) -> PathBuf {
    crate::core::tag_key::without_verbatim_prefix(path)
}

pub(super) fn same_recent_path(a: &Path, b: &Path) -> bool {
    // A verbatim `\\?\` spelling (what `canonicalize` returns) names the same
    // folder as the plain one prefs store; compared raw, a favorite toggled
    // twice was added twice, and a kit root never found its saved entry.
    #[cfg(windows)]
    {
        clean_recent_path(a)
            .to_string_lossy()
            .eq_ignore_ascii_case(&clean_recent_path(b).to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn load_ek_folder_aliases(value: &Value) -> Vec<EkFolderAlias> {
    value
        .get("ek_folder_aliases")
        .and_then(Value::as_array)
        .map(|aliases| {
            aliases
                .iter()
                .filter_map(|alias| {
                    let folder_name = alias.get("folder_name")?.as_str()?.trim();
                    if folder_name.is_empty() {
                        return None;
                    }
                    Some(EkFolderAlias {
                        folder_name: folder_name.to_owned(),
                        game: saved_game(alias)?,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn load_custom_editing_kit_profiles(value: &Value) -> Vec<CustomEditingKitProfile> {
    let Some(entries) = value
        .get("editing_kit_profiles")
        .or_else(|| value.get("custom_editing_kit_profiles"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut profiles = Vec::new();
    let mut ids = HashSet::new();
    for entry in entries {
        let Some(id) = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        else {
            continue;
        };
        if !ids.insert(id.to_owned()) {
            continue;
        }
        let Some(name) = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let Some(game) = saved_game(entry) else {
            continue;
        };
        let Some(root) = entry
            .get("root")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(PathBuf::from)
            .map(|path| clean_recent_path(&path))
        else {
            continue;
        };
        let icon = entry
            .get("icon")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|icon| !icon.is_empty())
            .map(PathBuf::from)
            .filter(|icon| safe_custom_icon_relative_path(icon));
        // Read only for the kits that can use them, so a value left behind by
        // a changed engine never redirects a kit whose tools can't follow it.
        let folder = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|folder| !folder.is_empty() && game.tools_take_folder_arguments())
                .map(PathBuf::from)
                .map(|path| clean_recent_path(&path))
        };
        let tags_folder = folder("tags_folder");
        let data_folder = folder("data_folder");
        profiles.push(CustomEditingKitProfile {
            recovery: entry.get("recovery").cloned().and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default(),
            read_only: !game.is_campaign_evolved()
                && entry
                    .get("read_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            git_tracked: entry
                .get("git_tracked")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            id: id.to_owned(),
            name: name.to_owned(),
            game,
            root,
            icon,
            tags_folder,
            data_folder,
        });
    }
    profiles
}

fn custom_editing_kit_profiles_value(profiles: &[CustomEditingKitProfile]) -> Vec<Value> {
    profiles
        .iter()
        .map(|profile| {
            let mut value = json!({
                "id": profile.id,
                "read_only": profile.read_only,
                "git_tracked": profile.git_tracked,
                "name": profile.name,
                "game": profile.game.as_str(),
                "root": profile.root.display().to_string(),
                "icon": profile.icon.as_ref().map(|path| path.display().to_string()),
                "recovery": profile.recovery,
            });
            // Written only when set, so a kit using its root's own folders
            // saves exactly as it did before these existed.
            for (key, folder) in [
                ("tags_folder", &profile.tags_folder),
                ("data_folder", &profile.data_folder),
            ] {
                if let Some(folder) = folder {
                    value[key] = Value::String(folder.display().to_string());
                }
            }
            value
        })
        .collect()
}

fn load_unified_editing_kit_profiles(value: &Value) -> Vec<CustomEditingKitProfile> {
    let mut profiles = load_custom_editing_kit_profiles(value);
    // The new field is authoritative: never resurrect removed legacy entries.
    if value.get("editing_kit_profiles").is_none() {
        add_standard_editing_kit_profiles(&mut profiles, &load_editing_kit_paths(value));
    }
    crate::app::kits::recovery::assign_recovery_names(&mut profiles);
    profiles
}

pub(super) fn save_gui_prefs(prefs: &GuiPrefs, first_run_complete: bool) -> Result<(), String> {
    let path = prefs_path();
    let value = prefs_to_value(prefs, first_run_complete);
    let text = serde_json::to_string_pretty(&value)
        .map_err(|error| format!("Could not encode preferences: {error}"))?;
    crate::core::fs_atomic::write_atomic(&path, text.as_bytes())
        .map_err(|error| format!("Could not save preferences: {error}"))
}

/// Encodes preferences as the JSON stored in `prefs.json`.
/// Split out from [`save_gui_prefs`] so the encoding can be exercised against
/// [`prefs_from_value`] without touching the filesystem.
fn prefs_to_value(prefs: &GuiPrefs, first_run_complete: bool) -> Value {
    let mut collapsed_tool_categories: Vec<&String> =
        prefs.tool_commands_collapsed_categories.iter().collect();
    collapsed_tool_categories.sort();
    let mut value = json!({
        "browser_mode": browser_mode_str(prefs.browser_mode),
        "browser_sort": browser_sort_str(prefs.browser_sort),
        "nested_default": nested_default_str(prefs.nested_default),
        "show_browser_prefixes": prefs.show_browser_prefixes,
        "folders_before_tags": prefs.folders_before_tags,
        "double_click_to_open_tags": prefs.double_click_to_open_tags,
        "session_restore": prefs.session_restore.as_str(),
        "update_channel": prefs.update_channel.as_str(),
        "check_updates_on_startup": prefs.check_updates_on_startup,
        "show_block_sizes": prefs.show_block_sizes,
        "angles_in_degrees": prefs.angles_in_degrees,
        "scroll_to_cycle_dropdowns": prefs.scroll_to_cycle_dropdowns,
        "confirm_container_overwrite": prefs.confirm_container_overwrite,
        "confirm_runtime_poke": prefs.confirm_runtime_poke,
        "enable_chimp": prefs.enable_chimp,
        "chimp_output_dir": prefs.chimp_output_dir.as_ref().map(|path| path.display().to_string()),
        "chimp_usmap_path": prefs.chimp_usmap_path.as_ref().map(|path| path.display().to_string()),
        "expert_mode": prefs.expert_mode,
        "dark_mode": prefs.dark_mode,
        "ui_scale": prefs.ui_scale,
        "scroll_speed": prefs.scroll_speed,
        "zoom_speed": prefs.zoom_speed,
        "bitmap_preview_background": prefs.bitmap_preview_view.bg.as_str(),
        "bitmap_preview_checkerboard": prefs.bitmap_preview_view.show_checkerboard,
        "bitmap_preview_border": prefs.bitmap_preview_view.show_border,
        "blender_path": prefs.blender_path.as_ref().map(|path| path.display().to_string()),
        "ek_folder_aliases": prefs.ek_folder_aliases.iter().map(|alias| {
            json!({
                "folder_name": alias.folder_name,
                "game": alias.game,
            })
        }).chain(prefs.unusable_kit_entries.aliases.iter().cloned()).collect::<Vec<_>>(),
        "editing_kit_profiles": stored_profile_values(prefs, &prefs.custom_editing_kit_profiles),
        "tool_commands_window_pos": prefs.tool_commands_window_pos.map(|pos| vec![pos.x, pos.y]),
        "tool_commands_window_size": prefs.tool_commands_window_size.map(|size| vec![size.x, size.y]),
        "tool_commands_left_width": prefs.tool_commands_left_width,
        "tool_commands_collapsed_categories": collapsed_tool_categories,
        "recent_folders": prefs.recent_folders.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        "editing_kit_favorites": prefs.editing_kit_favorites.iter().filter(|kit| !kit.tags.is_empty() || !kit.folders.is_empty()).map(|kit| {
            json!({
                "tags_root": kit.tags_root.display().to_string(),
                "tags": kit.tags.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                "folders": kit.folders.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
        "custom_color_swatches": prefs.custom_color_swatches.iter().map(|swatch| {
            swatch.as_ref().map(|swatch| {
                let encoded = swatch.rgba_hex();
                match swatch.name.as_deref() {
                    Some(name) => json!({ "rgba": encoded, "name": name }),
                    None => Value::String(encoded),
                }
            })
        }).collect::<Vec<_>>(),
        "palette_last_dir": prefs.palette_last_dir.as_ref().map(|path| path.display().to_string()),
        "first_run_complete": first_run_complete,
        "terminal_open_games": prefs
            .terminal_open_games
            .iter()
            .map(|game| game.as_str().to_owned())
            .chain(prefs.unusable_kit_entries.terminal_games.iter().cloned())
            .collect::<Vec<_>>(),
    });
    prefs.viewport.write_json(&mut value);
    value["preview_layouts"] = prefs.preview_layouts.to_json();
    value["scene_sound"] = prefs.scene_sound.to_json();
    let view = &prefs.bitmap_preview_view;
    value["bitmap_preview_sidebar_width"] = json!(view.sidebar_width);
    value["bitmap_sprites_show_all"] = json!(view.sprites.show_all);
    value["bitmap_sprites_show_content"] = json!(view.sprites.show_content);
    value["bitmap_sprites_show_registration"] = json!(view.sprites.show_registration);
    value["bitmap_sprites_show_image_registration"] = json!(view.sprites.show_image_registration);
    value["bitmap_sprites_pin_registration"] = json!(view.sprites.pin_registration);
    value["bitmap_sprites_playback_fps"] = json!(view.sprites.playback_fps);
    value["app_shortcuts"] = json!(prefs.app_shortcuts);
    value["editing_kit_recents"] = json!(prefs.editing_kit_recents.iter().filter(|kit| !kit.tags.is_empty()).map(|kit| {
        json!({ "tags_root": kit.tags_root.display().to_string(),
            "tags": kit.tags.iter().map(|path| path.display().to_string()).collect::<Vec<_>>() })
    }).collect::<Vec<_>>());
    value["recents_handled_session"] = json!(prefs.recents_handled_session);
    // Maps and sets go out in key order, so an unchanged preference never
    // moves in the file.
    value["kit_shortcut_layouts"] = json!(prefs.kit_shortcut_layouts.iter().collect::<std::collections::BTreeMap<_, _>>());
    value["shortcut_order"] = json!(prefs.shortcut_order);
    value["shortcut_overrides"] = json!(prefs.shortcut_overrides.iter().collect::<std::collections::BTreeMap<_, _>>());
    value["browser_section_states"] = json!(prefs.browser_section_states.iter().collect::<std::collections::BTreeMap<_, _>>());
    let mut hidden_shortcuts: Vec<&String> = prefs.hidden_shortcuts.iter().collect();
    hidden_shortcuts.sort();
    value["hidden_shortcuts"] = json!(hidden_shortcuts);
    value["blender_shortcut_migrated"] = json!(prefs.blender_shortcut_migrated);
    value["follow_system_theme"] = Value::Bool(prefs.follow_system_theme);
    value["light_theme"] = json!(prefs.light_theme);
    value["dark_theme"] = json!(prefs.dark_theme);
    value["string_list_checkboxes"] = Value::Bool(prefs.string_list_checkboxes);
    value["string_list_wrap_text"] = Value::Bool(prefs.string_list_wrap_text);
    value["shader_grid_classic"] = Value::Bool(prefs.shader_grid_classic);
    value["task_density"] = json!(prefs.task_density.key());
    value["task_rows_spaced"] = json!(prefs.task_rows_spaced);
    value["task_show_priority"] = json!(prefs.task_show_priority);
    value["reveal_active_tab_in_browser"] = Value::Bool(prefs.reveal_active_tab_in_browser);
    value["browser_search_scope"] = json!({
        "tags": prefs.browser_search_scope.tags,
        "folders": prefs.browser_search_scope.folders,
        "keywords": prefs.browser_search_scope.keywords,
    });
    // Keys a newer build wrote go back after the ones this build knows.
    keep_unknown_fields(&mut value, Some(&prefs.unknown.keys));
    value
}

/// `terminal_open_games`, parsed: the games this build knows, and the ids it
/// does not, kept to be written back.
struct TerminalOpenGames {
    known: std::collections::BTreeSet<GameId>,
    unknown: Vec<String>,
}

/// The games for which the terminal should auto-open.
fn terminal_open_games_from_value(value: &Value) -> TerminalOpenGames {
    let mut games = TerminalOpenGames { known: Default::default(), unknown: Vec::new() };
    let ids = value.get("terminal_open_games").and_then(Value::as_array).into_iter().flatten();
    for id in ids.filter_map(Value::as_str) {
        match GameId::from_id(id) {
            Some(game) => {
                games.known.insert(game);
            }
            None if !games.unknown.iter().any(|kept| kept == id) => games.unknown.push(id.to_owned()),
            None => {}
        }
    }
    games
}

/// The browser view enums travel as strings in both `prefs.json` and
/// `last_session.json`. Mapped in one place so the two files cannot drift.
pub(in crate::app) fn browser_mode_from_str(text: Option<&str>) -> Option<BrowserMode> {
    match text? {
        "flat" => Some(BrowserMode::Flat),
        "folders" => Some(BrowserMode::Folders),
        "groups" => Some(BrowserMode::Groups),
        _ => None,
    }
}

pub(in crate::app) fn browser_mode_str(mode: BrowserMode) -> &'static str {
    match mode {
        BrowserMode::Flat => "flat",
        BrowserMode::Folders => "folders",
        BrowserMode::Groups => "groups",
    }
}

pub(in crate::app) fn browser_sort_from_str(text: Option<&str>) -> Option<BrowserSort> {
    match text? {
        "natural" => Some(BrowserSort::Natural),
        "name" => Some(BrowserSort::Name),
        "type" => Some(BrowserSort::Type),
        _ => None,
    }
}

fn nested_default_from_str(text: Option<&str>) -> Option<NestedDefault> {
    match text? {
        "schema" => Some(NestedDefault::Schema),
        "collapsed" => Some(NestedDefault::Collapsed),
        "expanded" => Some(NestedDefault::Expanded),
        _ => None,
    }
}

fn nested_default_str(nested: NestedDefault) -> &'static str {
    match nested {
        NestedDefault::Schema => "schema",
        NestedDefault::Collapsed => "collapsed",
        NestedDefault::Expanded => "expanded",
    }
}

pub(in crate::app) fn browser_sort_str(sort: BrowserSort) -> &'static str {
    match sort {
        BrowserSort::Natural => "natural",
        BrowserSort::Name => "name",
        BrowserSort::Type => "type",
    }
}

impl Baboon {
    pub(in crate::app) fn current_prefs(&self) -> GuiPrefs {
        GuiPrefs {
            // The focused workspace's view is what a new one is seeded with,
            // so a single-workspace session remembers its choice as before.
            browser_mode: self.views[self.model.kits[self.model.active].id].browser.home_view().mode,
            browser_sort: self.views[self.model.kits[self.model.active].id].browser.home_view().sort,
            ..self.model.prefs.clone()
        }
    }

    pub(in crate::app) fn persist_prefs_if_changed(&mut self) {
        // A failed write is already on the status line.
        let _ = self.try_persist_prefs();
    }

    /// Write the current prefs, and on success note them as saved (both
    /// mirrors), for a caller that has just changed them.
    pub(in crate::app) fn write_prefs(&mut self, first_run_complete: bool) -> Result<(), String> {
        let prefs = self.current_prefs();
        save_gui_prefs(&prefs, first_run_complete)?;
        self.saved_prefs = prefs;
        Ok(())
    }

    /// Whether a write the user asked for (a kit saved, removed, reordered
    /// or detected) records setup as finished: only once the first-run
    /// wizard has closed. While it is open the wizard finishes setup itself.
    pub(in crate::app) fn user_write_finishes_setup(&self) -> bool {
        self.dialogs
            .get::<crate::app::shell::first_run::FirstRunWizardState>()
            .is_none()
    }

    /// Write the prefs after the user changed the editing-kit profiles, and
    /// note them as saved; setup counts as finished only once the first-run
    /// wizard has closed ([`Self::user_write_finishes_setup`]).
    pub(in crate::app) fn write_profile_prefs(&mut self) -> Result<(), String> {
        self.write_prefs(self.user_write_finishes_setup())
    }

    /// Write prefs if they changed. `Ok` when they were written or nothing
    /// needed writing; `Err` carries a failed write, already reported on the
    /// status line.
    pub(in crate::app) fn try_persist_prefs(&mut self) -> Result<(), String> {
        if self.shell.prefs_writes_blocked {
            return Ok(());
        }
        let Some(first_run_complete) = automatic_prefs_write(
            self.shell.first_run_pending,
            crate::core::storage::active_mode(),
        ) else {
            return Ok(());
        };
        let prefs = self.current_prefs();
        if prefs == self.saved_prefs {
            return Ok(());
        }
        match save_gui_prefs(&prefs, first_run_complete) {
            Ok(()) => {
                self.saved_prefs = prefs;
                Ok(())
            }
            Err(error) => {
                self.model.error(error.clone());
                Err(error)
            }
        }
    }

    /// The per-frame prefs check, at most once a second.
    ///
    /// It ran every frame: a full GuiPrefs rebuilt (recents, favorites, kit
    /// profiles and swatches cloned) just to compare, and while a window, the
    /// UI-scale slider or a splitter was being dragged the value changed every
    /// frame, so prefs.json was rewritten at the frame rate. A failed write was
    /// retried, and reported, every frame too. Explicit calls (settings, runtime
    /// poke) still write at once, and exit flushes whatever is pending.
    pub(in crate::app) fn persist_prefs_throttled(&mut self, now: f64) {
        const CHECK_INTERVAL: f64 = 1.0;
        const RETRY_AFTER_FAILURE: f64 = 10.0;
        if now < self.shell.prefs_next_check_at {
            return;
        }
        self.shell.prefs_next_check_at = now
            + match self.try_persist_prefs() {
                Ok(()) => CHECK_INTERVAL,
                Err(_) => RETRY_AFTER_FAILURE,
            };
    }
}

/// Whether an automatic prefs write (the throttled check, the flush on exit)
/// may run, and if so the `first_run_complete` it records. While setup is
/// unfinished it records `false`, and before a storage location is chosen it
/// writes nothing: the file would land in the Installed folder by default,
/// and its presence there would skip the Storage page on the next launch.
fn automatic_prefs_write(
    first_run_pending: bool,
    storage: Option<crate::core::storage::StorageMode>,
) -> Option<bool> {
    match (first_run_pending, storage) {
        (false, _) => Some(true),
        (true, None) => None,
        (true, Some(_)) => Some(false),
    }
}

pub(in crate::app) mod state;
pub(in crate::app) use state::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::BrowserAction;
    use crate::core::test_kits::{compat_json, compat_samples};
    use std::path::PathBuf;

    /// Path and key equality per OS. On Windows the comparisons are of the
    /// text, ignoring ASCII case; elsewhere paths compare by component and
    /// keys exactly. A typed path or key has to answer every row the same.
    #[test]
    fn path_and_key_equality_follows_the_platform() {
        use crate::core::tag_key::same_entry_key;
        use crate::app::kits::detect::same_path_text;
        // (a, b, equal on Windows, equal elsewhere)
        let paths = [
            (r"C:\Kits\H3EK\tags", r"C:\Kits\H3EK\tags", true, true),
            (r"C:\Kits\H3EK\tags", r"c:\kits\h3ek\TAGS", true, false),
            ("/kits/h3ek/tags", "/kits/H3EK/tags", true, false),
            (r"C:\Kits\H3EK", "C:/Kits/H3EK", false, false),
            ("/kits/h3ek/", "/kits/h3ek", false, true),
            ("/kits/./h3ek", "/kits/h3ek", false, true),
            (r"\\?\C:\Kits\H3EK", r"C:\Kits\H3EK", true, false),
            (r"\\Server\Share\H2EK", r"\\server\share\h2ek", true, false),
        ];
        for (a, b, windows, elsewhere) in paths {
            let expected = if cfg!(windows) { windows } else { elsewhere };
            let (a, b) = (std::path::Path::new(a), std::path::Path::new(b));
            assert_eq!(same_recent_path(a, b), expected, "same_recent_path {a:?} {b:?}");
            assert_eq!(same_path_text(a, b), expected, "same_path_text {a:?} {b:?}");
        }
        let keys = [
            (r"file:C:\Kits\tags\a.weapon", r"file:C:\Kits\tags\a.weapon", true, true),
            (r"file:C:\Kits\tags\a.weapon", r"file:c:\kits\TAGS\A.weapon", true, false),
            (r"file:C:\Kits\tags\a.weapon", "file:C:/Kits/tags/a.weapon", false, false),
            ("file:/kits/tags/a.weapon", "file:/kits/tags//a.weapon", false, false),
            ("cache:rm:shaders\\default", "CACHE:RM:SHADERS\\DEFAULT", true, false),
        ];
        for (a, b, windows, elsewhere) in keys {
            let expected = if cfg!(windows) { windows } else { elsewhere };
            assert_eq!(same_entry_key(a, b), expected, "same_entry_key {a:?} {b:?}");
        }
    }

    #[test]
    fn legacy_custom_color_swatches_migrate_to_last_row() {
        let value = serde_json::json!({
            "custom_color_swatches": [
                "#FF0000FF",
                null,
                "#33669980",
                "not-a-color"
            ]
        });

        let swatches = load_custom_color_swatches(&value);
        assert_eq!(swatches.len(), CUSTOM_COLOR_SWATCH_COUNT);
        assert_eq!(
            swatches[0],
            Some(ColorPaletteSwatch::unnamed([255, 0, 0, 255]))
        );
        assert_eq!(
            swatches[48],
            Some(ColorPaletteSwatch::unnamed([255, 0, 0, 255]))
        );
        assert_eq!(swatches[49], None);
        assert_eq!(
            swatches[50],
            Some(ColorPaletteSwatch::unnamed([51, 102, 153, 128]))
        );
        assert_eq!(swatches[51], None);
    }

    /// Preferences and palette files share one `#RRGGBBAA` form, so what one
    /// writes the other reads.
    #[test]
    fn a_swatch_colour_round_trips_through_its_hex_form() {
        let swatch = ColorPaletteSwatch::unnamed([1, 0xAB, 0xFF, 0x80]);
        assert_eq!(swatch.rgba_hex(), "#01ABFF80");
        assert_eq!(ColorPaletteSwatch::parse_rgba_hex(" #01abff80 "), Some(swatch.rgba));
        assert_eq!(ColorPaletteSwatch::parse_rgba_hex("01ABFF80"), Some(swatch.rgba));
        assert_eq!(ColorPaletteSwatch::parse_rgba_hex("#01ABFF"), None);
        assert_eq!(ColorPaletteSwatch::parse_rgba_hex("#01ABFFZZ"), None);
    }

    #[test]
    fn named_color_swatches_load_from_preferences() {
        let value = serde_json::json!({
            "custom_color_swatches": [
                { "rgba": "#FF0000FF", "name": "Red" }
            ]
        });

        let swatches = load_custom_color_swatches(&value);
        assert_eq!(
            swatches[48],
            Some(ColorPaletteSwatch::named([255, 0, 0, 255], "Red"))
        );
    }

    #[test]
    fn load_editing_kit_paths_ignores_empty_and_unknown_entries() {
        let value = json!({
            "editing_kit_paths": {
                "halo3_mcc": "C:/Games/H3EK",
                "haloce_evolved": "D:/Games/Halo Campaign Evolved",
                "halo4_mcc": "",
                "unknown": "C:/Games/Unknown"
            }
        });

        let paths = load_editing_kit_paths(&value);

        assert_eq!(paths.len(), 2);
        assert_eq!(
            paths.get(&GameId::Halo3),
            Some(&PathBuf::from("C:/Games/H3EK"))
        );
        assert_eq!(
            paths.get(&GameId::CampaignEvolved),
            Some(&PathBuf::from("D:/Games/Halo Campaign Evolved"))
        );
        assert!(!paths.contains_key(&GameId::Halo4));
    }

    /// A verbatim spelling and a plain one of the same folder are the same
    /// recent path: kit roots can arrive from `canonicalize` as `\\?\C:\…`
    /// while prefs store them plain, and a favorite toggled twice was added
    /// twice.
    #[cfg(windows)]
    #[test]
    fn a_verbatim_path_is_the_same_recent_path_as_its_plain_spelling() {
        assert!(same_recent_path(Path::new(r"\\?\C:\Kits\H3EK\tags"), Path::new(r"C:\kits\h3ek\tags")));
        assert!(same_recent_path(
            Path::new(r"\\?\UNC\server\share\tags"),
            Path::new(r"\\server\share\tags")
        ));
        assert!(!same_recent_path(Path::new(r"\\?\C:\Kits\H3EK\tags"), Path::new(r"C:\Kits\H2EK\tags")));
    }

    #[cfg(windows)]
    #[test]
    fn clean_recent_path_hides_windows_verbatim_prefixes() {
        assert_eq!(
            clean_recent_path(Path::new(r"\\?\D:\Games\H2EK")),
            PathBuf::from(r"D:\Games\H2EK")
        );
        assert_eq!(
            clean_recent_path(Path::new(r"\\?\UNC\server\share\H3EK")),
            PathBuf::from(r"\\server\share\H3EK")
        );
        assert_eq!(
            clean_recent_path(Path::new(r"D:\Games\H4EK")),
            PathBuf::from(r"D:\Games\H4EK")
        );
    }

    /// A path whose name isn't valid UTF-8 comes back exactly: going through
    /// its displayed text replaced those bytes, and it named no folder.
    #[cfg(unix)]
    #[test]
    fn clean_recent_path_keeps_a_path_that_is_not_utf8() {
        use std::os::unix::ffi::OsStrExt as _;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/kits/h3\xffek/tags"));
        assert_eq!(clean_recent_path(path), path);
    }

    #[test]
    fn recovery_preferences_preserve_assigned_names_and_custom_paths() {
        let id = "11111111-1111-4111-8111-111111111111";
        let mut prefs = prefs_from_value(&json!({"editing_kit_profiles": [{
            "id": id, "name": "Halo 2 Rebalance", "game": "halo2_mcc", "root": "C:/Kits/Halo2",
            "recovery": { "name": "stable_assigned_name", "folder": "deleted-tags" }
        }]}));
        let profile = prefs.custom_editing_kit_profiles.iter_mut().find(|p| p.id == id).unwrap();
        assert_eq!(profile.recovery.folder.as_deref(), Some(Path::new("deleted-tags")));
        profile.name = "Renamed".into();
        let serialized = prefs_to_value(&prefs, true);
        let reloaded = prefs_from_value(&serialized);
        let profile = reloaded.custom_editing_kit_profiles.iter().find(|p| p.id == id).unwrap();
        assert_eq!(profile.recovery.name, "stable_assigned_name");
        assert_eq!(profile.recovery.folder.as_deref(), Some(Path::new("deleted-tags")));
    }

    #[test]
    fn custom_editing_kit_profiles_round_trip_in_creation_order() {
        assert!(load_custom_editing_kit_profiles(&json!({})).is_empty());
        let value = json!({
            "custom_editing_kit_profiles": [
                {
                    "id": "11111111-1111-4111-8111-111111111111",
                    "name": "Reach Project",
                    "read_only": true,
                    "git_tracked": true,
                    "game": "haloreach_mcc",
                    "root": "\\\\?\\D:\\Kits\\ReachProject",
                    "icon": "editing kit icons/reach-11111111/icon-a.png"
                },
                {
                    "id": "22222222-2222-4222-8222-222222222222",
                    "name": "Second Project",
                    "game": "halo3_mcc",
                    "root": "D:/Kits/H3Project",
                    "icon": "../../unsafe.png"
                }
            ]
        });
        let profiles = load_custom_editing_kit_profiles(&value);
        assert!(profiles[0].read_only);
        assert!(profiles[0].git_tracked);
        assert!(!profiles[1].read_only, "old entries must remain writable");
        assert!(!profiles[1].git_tracked, "old entries must not enable Git");
        assert_eq!(
            profiles
                .iter()
                .map(|profile| profile.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Reach Project", "Second Project"]
        );
        assert_eq!(
            profiles[0].icon.as_deref(),
            Some(Path::new("editing kit icons/reach-11111111/icon-a.png"))
        );
        assert_eq!(profiles[1].icon, None);
        #[cfg(windows)]
        assert_eq!(profiles[0].root, PathBuf::from(r"D:\Kits\ReachProject"));

        let serialized = json!({
            "custom_editing_kit_profiles": custom_editing_kit_profiles_value(&profiles)
        });
        assert_eq!(load_custom_editing_kit_profiles(&serialized), profiles);
    }

    #[test]
    fn editing_kit_favorites_are_scoped_by_tags_root() {
        let value = json!({
            "editing_kit_favorites": [
                {
                    "tags_root": "C:/Games/H2EK/tags",
                    "tags": [
                        "objects/brute.model",
                        "objects/brute.model",
                        "../outside.model"
                    ],
                    "folders": [
                        "objects/characters/brute",
                        "objects/characters/brute",
                        "../outside"
                    ]
                },
                {
                    "tags_root": "C:/Games/H3EK/tags",
                    "tags": ["objects/brute.model"]
                }
            ]
        });

        let favorites = load_editing_kit_favorites(&value);

        assert_eq!(favorites.len(), 2);
        assert_eq!(favorites[0].tags_root, PathBuf::from("C:/Games/H2EK/tags"));
        assert_eq!(
            favorites[0].tags,
            vec![PathBuf::from("objects/brute.model")]
        );
        assert_eq!(
            favorites[0].folders,
            vec![PathBuf::from("objects/characters/brute")]
        );
        assert_eq!(favorites[1].tags_root, PathBuf::from("C:/Games/H3EK/tags"));
        assert_eq!(
            favorites[1].tags,
            vec![PathBuf::from("objects/brute.model")]
        );
        assert!(favorites[1].folders.is_empty());
    }

    /// The previews' settings are keys of the preferences file itself, and
    /// the viewport size of an older file is dropped: it is neither read nor
    /// written back.
    #[test]
    fn the_previews_settings_are_keys_of_the_file_and_the_old_size_is_dropped() {
        let read = prefs_from_value(&json!({ "model_preview_size": 2.0, "model_setup_width": 500.0 }));
        assert_eq!(read.viewport, ViewportPrefs { setup_width: 500.0, ..ViewportPrefs::default() });
        let written = prefs_to_value(&read, true);
        assert_eq!(written["model_setup_width"], json!(500.0));
        assert!(written.get("model_preview_size").is_none());
    }

    #[test]
    fn browser_categories_round_trip_per_kit_and_default_to_collapsed() {
        let prefs = prefs_from_value(&json!({ "browser_section_states": {
            "profile:first": { "favorites": true, "recents": true },
            "profile:second": { "shortcuts": true }
        }}));
        assert_eq!(prefs.browser_section_states["profile:first"], BrowserSectionState {
            favorites: true, shortcuts: false, recents: true,
        });
        assert_eq!(prefs.browser_section_states["profile:second"], BrowserSectionState {
            favorites: false, shortcuts: true, recents: false,
        });
        let restored = prefs_from_value(&prefs_to_value(&prefs, true));
        assert_eq!(restored.browser_section_states, prefs.browser_section_states);
        assert!(prefs_from_value(&json!({})).browser_section_states.is_empty());
        assert_eq!(BrowserSectionState::default(), BrowserSectionState {
            favorites: false, shortcuts: false, recents: false,
        });
    }

    #[test]
    fn recent_closed_tags_round_trip_in_order_and_reject_unsafe_and_duplicate_paths() {
        let prefs = prefs_from_value(&json!({ "editing_kit_recents": [
            { "tags_root": "C:/kit/tags", "tags": ["../outside.model", "objects/b.model", "objects/b.model", "objects/a.model",
                "objects/c.model", "objects/d.model", "objects/e.model", "objects/f.model"] }
        ], "recents_handled_session": "snapshot-token" }));
        assert_eq!(prefs.editing_kit_recents[0].tags, ["b", "a", "c", "d", "e"].map(|name| PathBuf::from(format!("objects/{name}.model"))));
        let decoded = prefs_from_value(&prefs_to_value(&prefs, true));
        assert_eq!(decoded.editing_kit_recents, prefs.editing_kit_recents);
        assert_eq!(decoded.recents_handled_session.as_deref(), Some("snapshot-token"));
        assert!(prefs_from_value(&json!({})).editing_kit_recents.is_empty());
    }

    #[test]
    fn favorite_paths_must_be_relative_and_normalized() {
        assert_eq!(
            clean_favorite_relative_path(PathBuf::from("objects/brute.model")),
            Some(PathBuf::from("objects/brute.model"))
        );
        assert!(clean_favorite_relative_path(PathBuf::from("../brute.model")).is_none());
        assert!(clean_favorite_relative_path(PathBuf::from("./brute.model")).is_none());
        assert!(clean_favorite_relative_path(PathBuf::new()).is_none());
    }

    #[test]
    fn browser_search_scope_defaults_to_tags_and_round_trips_every_selection() {
        let tags_only = BrowserSearchScope::default();
        assert!(tags_only.tags && !tags_only.folders && !tags_only.keywords);
        assert_eq!(prefs_from_value(&json!({})).browser_search_scope, tags_only);
        for selection in 1..8 {
            let scope = BrowserSearchScope {
                tags: selection & 1 != 0,
                folders: selection & 2 != 0,
                keywords: selection & 4 != 0,
            };
            let prefs = GuiPrefs {
                browser_search_scope: scope,
                ..GuiPrefs::default()
            };
            let saved = prefs_to_value(&prefs, false);
            assert_eq!(prefs_from_value(&saved).browser_search_scope, scope);
        }
        assert_eq!(
            prefs_from_value(&json!({"browser_search_scope": {
                "tags": false, "folders": false, "keywords": false
            }}))
            .browser_search_scope,
            tags_only
        );
    }

    #[test]
    fn string_selection_checkboxes_default_hidden_and_remember_the_choice() {
        assert!(!GuiPrefs::default().string_list_checkboxes);
        assert!(!prefs_from_value(&json!({})).string_list_checkboxes);
        for shown in [false, true] {
            let prefs = GuiPrefs { string_list_checkboxes: shown, ..GuiPrefs::default() };
            let saved = prefs_to_value(&prefs, false);
            assert_eq!(prefs_from_value(&saved).string_list_checkboxes, shown);
        }
    }

    #[test]
    fn string_wrapping_defaults_off_and_remembers_the_choice() {
        assert!(!GuiPrefs::default().string_list_wrap_text);
        assert!(!prefs_from_value(&json!({})).string_list_wrap_text);
        for wrap in [false, true] {
            let prefs = GuiPrefs { string_list_wrap_text: wrap, ..GuiPrefs::default() };
            let saved = prefs_to_value(&prefs, false);
            assert_eq!(prefs_from_value(&saved).string_list_wrap_text, wrap);
        }
    }

    #[test]
    fn shader_pages_start_simplified_and_remember_the_choice() {
        assert!(!GuiPrefs::default().shader_grid_classic);
        assert!(!prefs_from_value(&json!({})).shader_grid_classic);
        for classic in [false, true] {
            let prefs = GuiPrefs { shader_grid_classic: classic, ..GuiPrefs::default() };
            let saved = prefs_to_value(&prefs, false);
            assert_eq!(prefs_from_value(&saved).shader_grid_classic, classic);
        }
    }

    #[test]
    fn task_rows_start_at_the_default_density_and_remember_the_choice() {
        assert_eq!(GuiPrefs::default().task_density, TaskDensity::Standard);
        assert_eq!(prefs_from_value(&json!({})).task_density, TaskDensity::Standard);
        assert_eq!(prefs_from_value(&json!({ "task_density": "roomy" })).task_density, TaskDensity::Standard, "an unknown name");
        for density in TaskDensity::ALL {
            let prefs = GuiPrefs { task_density: density, ..GuiPrefs::default() };
            let saved = prefs_to_value(&prefs, false);
            assert_eq!(prefs_from_value(&saved).task_density, density);
        }
        assert!(GuiPrefs::default().task_rows_spaced, "spaced to start with");
        assert!(prefs_from_value(&json!({})).task_rows_spaced);
        let banded = GuiPrefs { task_rows_spaced: false, ..GuiPrefs::default() };
        assert!(!prefs_from_value(&prefs_to_value(&banded, false)).task_rows_spaced);
        assert!(GuiPrefs::default().task_show_priority && prefs_from_value(&json!({})).task_show_priority, "numbers shown to start with");
        let hidden = GuiPrefs { task_show_priority: false, ..GuiPrefs::default() };
        assert!(!prefs_from_value(&prefs_to_value(&hidden, false)).task_show_priority);
    }

    // Every saved format Baboon reads, fed through the real readers from the
    // synthetic samples in `testdata/compat` (see its README; regenerate with
    // `gen_samples.py`). Old files must keep loading, files a newer build wrote
    // must not be destroyed by this one, and the cases a reader refuses are
    // pinned beside the ones it accepts, so a reader that accepted everything
    // would fail here too.

    #[test]
    fn compat_prefs() {
        let prefs = prefs_from_value(&compat_json("prefs/prefs.current.json"));
        assert_eq!(prefs.custom_editing_kit_profiles.len(), 10);
        let games: Vec<&str> = prefs
            .custom_editing_kit_profiles
            .iter()
            .map(|profile| profile.game.as_str())
            .collect();
        for game in [
            "haloce_mcc",
            "halo2_mcc",
            "halo2amp_mcc",
            "halo3_mcc",
            "halo3odst_mcc",
            "haloreach_mcc",
            "halo4_mcc",
            "haloce_evolved",
        ] {
            assert!(games.contains(&game), "{game}");
        }
        let moda = prefs
            .custom_editing_kit_profiles
            .iter()
            .find(|profile| profile.name == "H2 (moda tags)")
            .unwrap();
        assert!(moda.read_only && moda.git_tracked);
        // A backslash icon path is one component on Unix, so it is not under the
        // icon folder there and is dropped; Windows keeps it.
        #[cfg(not(windows))]
        assert!(moda.icon.is_none());
        assert!(moda.tags_folder.is_some());
        let reach = prefs
            .custom_editing_kit_profiles
            .iter()
            .find(|profile| profile.name == "Reach ignored folder")
            .unwrap();
        assert!(
            reach.tags_folder.is_none(),
            "tags_folder is ignored for a game whose folders are not choosable"
        );
        assert_eq!(prefs.ek_folder_aliases.len(), 2);
        assert_eq!(prefs.editing_kit_favorites.len(), 2);

        let encoded = prefs_to_value(&GuiPrefs { terminal_open_games: [GameId::Halo3].into(), ..prefs.clone() }, true);
        let decoded = prefs_from_value(&encoded);
        let ids = |prefs: &GuiPrefs| {
            prefs
                .custom_editing_kit_profiles
                .iter()
                .map(|profile| (profile.id.clone(), profile.game.as_str().to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&prefs), ids(&decoded));

        // Kits for games this build does not support are not offered, but they
        // are written back as they were read (63b257d). Before that, the next
        // save of any preference deleted them.
        let stored = compat_json("prefs/prefs.unknown_game.json");
        let unknown = prefs_from_value(&stored);
        assert_eq!(
            ids(&unknown),
            [(
                "bab00000-0000-4000-8000-000000000002".to_owned(),
                "halo3_mcc".to_owned()
            )]
        );
        assert!(unknown.ek_folder_aliases.is_empty());
        let resaved = prefs_to_value(&unknown, true);
        let profiles = resaved["editing_kit_profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 3, "{profiles:#?}");
        for kept in [
            &stored["editing_kit_profiles"][0],
            &stored["editing_kit_profiles"][2],
        ] {
            assert!(profiles.contains(kept), "{kept} kept field for field");
        }
        assert_eq!(
            resaved["ek_folder_aliases"],
            stored["ek_folder_aliases"],
            "the alias for an unknown game is kept"
        );
        assert_eq!(prefs_from_value(&resaved), unknown, "stable once written");

        // Before unified profiles: `editing_kit_paths`, one standard kit per game.
        let legacy = prefs_from_value(&compat_json("prefs/prefs.legacy_editing_kit_paths.json"));
        assert_eq!(legacy.custom_editing_kit_profiles.len(), 8);
        assert!(
            legacy
                .custom_editing_kit_profiles
                .iter()
                .all(|profile| profile.id.starts_with("bab00000-0000-4000-8000-00000000000"))
        );
        assert_eq!(legacy.session_restore, SessionRestore::Always);
        assert_eq!(
            legacy.custom_color_swatches.len(),
            CUSTOM_COLOR_SWATCH_COUNT
        );

        // The older `custom_editing_kit_profiles` key, a mixed-case game id.
        let old = prefs_from_value(&compat_json("prefs/prefs.legacy_custom_profiles.json"));
        assert!(
            old.custom_editing_kit_profiles
                .iter()
                .any(|profile| profile.game == GameId::Halo3 && profile.name == "Old custom")
        );
        assert!(
            old.custom_editing_kit_profiles
                .iter()
                .any(|profile| profile.game == GameId::HaloReach)
        );

        // A file cut short is not a first run.
        let text = std::fs::read_to_string(compat_samples().join("prefs/prefs.malformed.json")).unwrap();
        assert!(first_run_complete_from_text(Some(&text)));
        assert!(!first_run_complete_from_text(None));
    }

    /// The legacy file stands in only for a missing one. A current file that
    /// exists but can't be read (here a folder in its place) is reported, not
    /// swapped for the legacy file, whose stale contents the next automatic
    /// save would have written over it.
    #[test]
    fn a_prefs_file_that_cannot_be_read_never_falls_back_to_the_legacy_one() {
        let dir = crate::core::test_kits::unique_temp_dir("baboon-prefs-read-error");
        let current = dir.join("prefs.json");
        let legacy = dir.join("legacy-prefs.json");
        std::fs::write(&legacy, r#"{"expert_mode": true}"#).unwrap();

        let missing = read_prefs_text_at(&current, &legacy).unwrap().unwrap();
        assert_eq!(missing.0, legacy, "a missing file still falls back");

        std::fs::create_dir_all(&current).unwrap();
        let read = read_prefs_text_at(&current, &legacy);
        assert!(matches!(&read, Err((path, _)) if *path == current), "{read:?}");
        let stored = stored_prefs_from_text(read);
        assert!(stored.writes_blocked);
        assert!(stored.first_run_complete, "the file exists: not a first launch");
        assert!(!stored.prefs.expert_mode, "the legacy file's value was not loaded");
        assert!(stored.notice.is_some_and(|notice| notice.contains(&current.display().to_string())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A profile whose game id carries spaces is a profile for that game, to
    /// the loader and the keeper of unsupported entries alike. The loader
    /// rejected it while the keeper called it supported, so neither kept it
    /// and the next save deleted it.
    #[test]
    fn a_padded_game_id_is_one_reading_for_every_profile_reader() {
        let value = json!({"editing_kit_profiles": [{
            "id": "11111111-1111-4111-8111-111111111111",
            "name": "Padded", "game": " halo3_mcc ", "root": "C:/Kits/H3EK",
            "recovery": { "name": "padded" }
        }]});
        let prefs = prefs_from_value(&value);
        assert_eq!(
            prefs.custom_editing_kit_profiles.iter().map(|p| (p.name.as_str(), p.game.as_str())).collect::<Vec<_>>(),
            [("Padded", "halo3_mcc")]
        );
        assert!(prefs.unusable_kit_entries.profiles.is_empty(), "no entry is both");
    }

    /// A preference a newer build added, and a field it added to a supported
    /// kit's profile, survive a save from this one. Retired keys, which this
    /// build reads only to upgrade from, do not come back.
    #[test]
    fn keys_and_profile_fields_this_build_does_not_know_survive_a_save() {
        let id = "11111111-1111-4111-8111-111111111111";
        let stored = json!({
            "future_pref": 1,
            "storage_mode": "portable",
            "auto_restore_last_session": true,
            "editing_kit_profiles": [{
                "id": id, "name": "H3", "game": "halo3_mcc", "root": "C:/Kits/H3EK",
                "recovery": { "name": "h3" }, "future_field": 2
            }]
        });
        let prefs = prefs_from_value(&stored);
        let written = prefs_to_value(&prefs, true);
        assert_eq!(written["future_pref"], json!(1));
        assert_eq!(written["editing_kit_profiles"][0]["future_field"], json!(2));
        assert!(written.get("storage_mode").is_none(), "never read, so not written");
        assert!(written.get("auto_restore_last_session").is_none());
        assert_eq!(prefs_from_value(&written), prefs, "stable once written");
        // A file without them writes none.
        let plain = prefs_to_value(&GuiPrefs::default(), true);
        assert!(plain.get("future_pref").is_none() && plain.get("storage_mode").is_none());
    }

    /// One override this build can't read (no name or path) drops only itself:
    /// the other kits' layouts, overrides and section states still load.
    #[test]
    fn one_unreadable_shortcut_entry_drops_only_itself() {
        let shortcut = json!({ "id": "a", "name": "Tool", "path": "/tool" });
        let prefs = prefs_from_value(&json!({
            "kit_shortcut_layouts": {
                "profile:good": { "order": ["builtin:sapien"] },
                "profile:bad": { "order": 7 }
            },
            "shortcut_overrides": {
                "builtin:sapien": shortcut,
                "builtin:tag_test": { "id": "b" }
            },
            "shortcut_order": ["builtin:sapien", 3, "builtin:tag_test"],
            "browser_section_states": {
                "profile:good": { "favorites": true },
                "profile:bad": "expanded"
            }
        }));
        assert_eq!(prefs.kit_shortcut_layouts.keys().collect::<Vec<_>>(), ["profile:good"]);
        assert_eq!(prefs.kit_shortcut_layouts["profile:good"].order, ["builtin:sapien"]);
        assert_eq!(prefs.shortcut_overrides.keys().collect::<Vec<_>>(), ["builtin:sapien"]);
        assert_eq!(prefs.shortcut_order, ["builtin:sapien", "builtin:tag_test"]);
        assert_eq!(prefs.browser_section_states.keys().collect::<Vec<_>>(), ["profile:good"]);
        assert!(prefs.browser_section_states["profile:good"].favorites);
    }

    /// Maps and sets are written in key order, so the same preferences always
    /// produce the same file, however the hash maps happen to be laid out.
    #[test]
    fn maps_and_sets_are_written_in_key_order() {
        let keys: Vec<String> = (0..32).map(|index| format!("key{index:02}")).collect();
        let layout = crate::app::shell::shortcuts::ShortcutLayout {
            hidden: keys.iter().cloned().collect(),
            ..Default::default()
        };
        let prefs = GuiPrefs {
            hidden_shortcuts: keys.iter().cloned().collect(),
            browser_section_states: keys.iter().map(|key| (key.clone(), BrowserSectionState::default())).collect(),
            kit_shortcut_layouts: keys.iter().map(|key| (key.clone(), layout.clone())).collect(),
            ..GuiPrefs::default()
        };
        let written = prefs_to_value(&prefs, true);
        let strings = |value: &Value| value.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect::<Vec<_>>();
        let object_keys = |value: &Value| value.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(strings(&written["hidden_shortcuts"]), keys);
        assert_eq!(object_keys(&written["browser_section_states"]), keys);
        assert_eq!(object_keys(&written["kit_shortcut_layouts"]), keys);
        assert_eq!(strings(&written["kit_shortcut_layouts"]["key00"]["hidden"]), keys);
    }

    /// While the file could not be read, the throttled check writes nothing,
    /// however the live preferences change.
    #[test]
    fn an_automatic_save_is_held_back_while_the_prefs_file_could_not_be_read() {
        let mut app = Baboon::for_test();
        app.saved_prefs = app.current_prefs();
        app.shell.prefs_writes_blocked = true;
        app.model.prefs.expert_mode = true;
        assert_eq!(app.try_persist_prefs(), Ok(()), "nothing was attempted, so nothing failed");
        assert!(!app.saved_prefs.expert_mode, "nothing was written");
    }

    /// The terminal games read as `GameId`s, every game included, and an id
    /// this build does not know is kept and written back rather than dropped.
    #[test]
    fn terminal_games_read_as_game_ids_and_keep_unknown_ones() {
        let every: Vec<GameId> = GameId::ALL.into_iter().chain([GameId::Halo5]).collect();
        let ids: Vec<&str> = every.iter().map(|game| game.as_str()).chain(["halo7_infinite"]).collect();
        let prefs = prefs_from_value(&json!({ "terminal_open_games": ids }));
        assert_eq!(prefs.terminal_open_games, every.iter().copied().collect());
        assert_eq!(prefs.unusable_kit_entries.terminal_games, ["halo7_infinite"]);
        let written = prefs_to_value(&prefs, true);
        let again = prefs_from_value(&written);
        assert_eq!(again.terminal_open_games, prefs.terminal_open_games);
        assert_eq!(again.unusable_kit_entries.terminal_games, ["halo7_infinite"]);
    }

    /// One read yields the preferences, the terminal games and the setup
    /// state, which startup used to read and parse three times over.
    #[test]
    fn one_read_yields_the_prefs_the_terminal_games_and_the_setup_state() {
        let stored = stored_prefs_from_text(Ok(Some((
            PathBuf::from("prefs.json"),
            r#"{"expert_mode": true, "terminal_open_games": ["halo3_mcc"], "first_run_complete": false, "editing_kit_profiles": []}"#.to_owned(),
        ))));
        assert!(stored.prefs.expert_mode);
        assert_eq!(stored.prefs.terminal_open_games, [GameId::Halo3].into());
        assert!(!stored.first_run_complete);
        assert!(!stored.writes_blocked && stored.notice.is_none());
        let none = stored_prefs_from_text(Ok(None));
        assert!(!none.first_run_complete && none.notice.is_none() && !none.writes_blocked);
    }

    #[test]
    fn no_preferences_starts_first_run() {
        assert!(!first_run_complete_from_text(None));
    }

    #[test]
    fn existing_preferences_without_marker_are_complete() {
        assert!(first_run_complete_from_text(Some("{}")));
    }

    #[test]
    fn explicit_false_resumes_and_true_finishes_setup() {
        assert!(!first_run_complete_from_text(Some(
            r#"{"first_run_complete":false}"#
        )));
        assert!(first_run_complete_from_text(Some(
            r#"{"first_run_complete":true}"#
        )));
    }

    #[test]
    fn malformed_existing_preferences_still_skip_first_run() {
        assert!(first_run_complete_from_text(Some("not json")));
    }

    fn stored(prefs: &GuiPrefs) -> GuiPrefs {
        prefs_from_value(&prefs_to_value(prefs, true))
    }

    /// Every preference with a value of its own survives a write and a read,
    /// set away from its default so a key one side forgets reads back as
    /// the default and fails. The exhaustive pattern at the end stops a new
    /// field from compiling until it is added here too.
    #[test]
    fn every_preference_set_away_from_its_default_round_trips() {
        use crate::app::model_preview::next::host::input::{RightClick, ScrollMeaning};
        use crate::app::model_preview::state::{ModelPreviewBackground, ModelShading};
        let mut prefs = GuiPrefs::default();
        prefs.browser_mode = BrowserMode::Groups;
        prefs.browser_sort = BrowserSort::Type;
        prefs.browser_search_scope = BrowserSearchScope { tags: false, folders: true, keywords: true };
        prefs.nested_default = NestedDefault::Expanded;
        prefs.show_browser_prefixes = !prefs.show_browser_prefixes;
        prefs.folders_before_tags = !prefs.folders_before_tags;
        prefs.double_click_to_open_tags = !prefs.double_click_to_open_tags;
        prefs.reveal_active_tab_in_browser = !prefs.reveal_active_tab_in_browser;
        prefs.session_restore = SessionRestore::Never;
        prefs.update_channel = UpdateChannel::Development;
        prefs.check_updates_on_startup = !prefs.check_updates_on_startup;
        prefs.show_block_sizes = !prefs.show_block_sizes;
        prefs.string_list_checkboxes = !prefs.string_list_checkboxes;
        prefs.string_list_wrap_text = !prefs.string_list_wrap_text;
        prefs.shader_grid_classic = !prefs.shader_grid_classic;
        prefs.task_density = TaskDensity::Comfortable;
        prefs.task_rows_spaced = !prefs.task_rows_spaced;
        prefs.task_show_priority = !prefs.task_show_priority;
        prefs.angles_in_degrees = !prefs.angles_in_degrees;
        prefs.scroll_to_cycle_dropdowns = !prefs.scroll_to_cycle_dropdowns;
        prefs.confirm_container_overwrite = !prefs.confirm_container_overwrite;
        prefs.confirm_runtime_poke = !prefs.confirm_runtime_poke;
        prefs.enable_chimp = !prefs.enable_chimp;
        prefs.chimp_output_dir = Some(PathBuf::from("C:/Chimp/out"));
        prefs.chimp_usmap_path = Some(PathBuf::from("C:/Chimp/mappings.usmap"));
        prefs.expert_mode = !prefs.expert_mode;
        prefs.dark_mode = !prefs.dark_mode;
        prefs.follow_system_theme = !prefs.follow_system_theme;
        prefs.light_theme = crate::app::ui_kit::themes::BuiltIn::ClassicLight.id().to_owned();
        prefs.dark_theme = "my theme".to_owned();
        prefs.ui_scale = 1.25;
        prefs.scroll_speed = 2.5;
        prefs.zoom_speed = 0.5;
        prefs.viewport = ViewportPrefs {
            setup_width: 480.0,
            perspective: !prefs.viewport.perspective,
            background: ModelPreviewBackground::GreenScreen,
            snapshot_scale: 2.5,
            shading: ModelShading::Wireframe,
            unsaved_edits: !prefs.viewport.unsaved_edits,
            scroll: ScrollMeaning::Dolly,
            right_click: RightClick::Create,
            invert_look: !prefs.viewport.invert_look,
            lock_aspect: !prefs.viewport.lock_aspect,
            hide_readouts: !prefs.viewport.hide_readouts,
            speed: 20.0,
        };
        prefs.scene_sound = crate::app::audio::scene::SceneSoundPrefs {
            enabled: false,
            h2_remastered: true,
            player_controlled: true,
            footstep_material: Some("dirt".to_owned()),
            volume: 0.5,
            muted: true,
            frame_audition: true,
            listener_underwater: crate::app::audio::scene::PreviewOverride::On,
            raining: crate::app::audio::scene::PreviewOverride::Off,
            first_person: true,
            first_person_arm: blam_sim::sound::sound_commands::FirstPersonArm::Primary,
        };
        let view = &mut prefs.bitmap_preview_view;
        view.bg = BitmapPreviewBg::Magenta;
        view.show_checkerboard = !view.show_checkerboard;
        view.show_border = !view.show_border;
        view.sidebar_width = 420.0;
        let sprites = &mut view.sprites;
        sprites.show_all = !sprites.show_all;
        sprites.show_content = !sprites.show_content;
        sprites.show_registration = !sprites.show_registration;
        sprites.show_image_registration = !sprites.show_image_registration;
        sprites.pin_registration = !sprites.pin_registration;
        sprites.playback_fps = 12;
        prefs.shortcut_order = vec!["b".to_owned(), "a".to_owned()];
        prefs.hidden_shortcuts = HashSet::from(["hidden".to_owned()]);
        // Already migrated (the default): a Blender path then stays a path
        // instead of becoming an app shortcut on the read.
        prefs.blender_path = Some(PathBuf::from("C:/Blender/blender.exe"));
        prefs.tool_commands_window_pos = Some(egui::pos2(40.0, 60.0));
        prefs.tool_commands_window_size = Some(Vec2::new(900.0, 700.0));
        prefs.tool_commands_left_width = 320.0;
        prefs.tool_commands_collapsed_categories = HashSet::from(["Import".to_owned()]);
        prefs.recent_folders = vec![PathBuf::from("C:/Kits/H3EK/tags"), PathBuf::from("C:/Kits/H2EK/tags")];
        prefs.recents_handled_session = Some("session".to_owned());
        prefs.palette_last_dir = Some(PathBuf::from("C:/Palettes"));
        prefs.terminal_open_games = [GameId::Halo3].into();

        let read = stored(&prefs);
        assert_eq!(read, prefs);
        assert_ne!(read, GuiPrefs::default(), "set away from the defaults");

        // Nothing to round-trip, or round-tripped by a test of its own.
        let GuiPrefs {
            kit_shortcut_layouts: _,
            shortcut_order: _,
            shortcut_overrides: _,
            hidden_shortcuts: _,
            // Read only to upgrade an older file; see migrate_blender_shortcut.
            blender_shortcut_migrated: _,
            // app_shortcuts_survive_preferences_round_trip.
            app_shortcuts: _,
            browser_mode: _,
            browser_sort: _,
            browser_search_scope: _,
            nested_default: _,
            show_browser_prefixes: _,
            folders_before_tags: _,
            double_click_to_open_tags: _,
            reveal_active_tab_in_browser: _,
            session_restore: _,
            update_channel: _,
            check_updates_on_startup: _,
            show_block_sizes: _,
            string_list_checkboxes: _,
            string_list_wrap_text: _,
            shader_grid_classic: _,
            task_density: _,
            task_rows_spaced: _,
            task_show_priority: _,
            angles_in_degrees: _,
            scroll_to_cycle_dropdowns: _,
            confirm_container_overwrite: _,
            confirm_runtime_poke: _,
            enable_chimp: _,
            chimp_output_dir: _,
            chimp_usmap_path: _,
            expert_mode: _,
            dark_mode: _,
            follow_system_theme: _,
            light_theme: _,
            dark_theme: _,
            ui_scale: _,
            scroll_speed: _,
            zoom_speed: _,
            viewport: _,
            preview_layouts: _,
            scene_sound: _,
            bitmap_preview_view: _,
            blender_path: _,
            // custom_editing_kit_profiles_round_trip_in_creation_order and
            // the alias tests.
            ek_folder_aliases: _,
            custom_editing_kit_profiles: _,
            tool_commands_window_pos: _,
            tool_commands_window_size: _,
            tool_commands_left_width: _,
            tool_commands_collapsed_categories: _,
            recent_folders: _,
            // recent_closed_tags_round_trip_in_order_and_reject_unsafe_and_duplicate_paths
            // and the favourites tests.
            editing_kit_favorites: _,
            editing_kit_recents: _,
            // browser_categories_round_trip_per_kit_and_default_to_collapsed.
            browser_section_states: _,
            recents_handled_session: _,
            // a_swatch_colour_round_trips_through_its_hex_form.
            custom_color_swatches: _,
            palette_last_dir: _,
            terminal_open_games: _,
            // What an unknown or unsupported entry held, kept by the tests
            // of unknown keys and unsupported games.
            unusable_kit_entries: _,
            unknown: _,
        } = &read;
    }

    #[test]
    fn app_shortcuts_survive_preferences_round_trip() {
        use crate::app::shell::shortcuts::AppShortcut;
        let prefs = GuiPrefs {
            app_shortcuts: vec![
                AppShortcut { kit: None, id: uuid::Uuid::new_v4().to_string(), name: "Blender 4.3 (custom)".to_owned(), path: PathBuf::from("C:/Program Files/Blender/blender.exe") },
                AppShortcut { kit: None, id: uuid::Uuid::new_v4().to_string(), name: "Font Packager".to_owned(), path: PathBuf::from("C:/Tools/font.exe") },
            ],
            ..Default::default()
        };
        assert_eq!(stored(&prefs).app_shortcuts, prefs.app_shortcuts);
        assert!(prefs_from_value(&json!({})).app_shortcuts.is_empty());
        let loaded = prefs_from_value(&json!({"app_shortcuts": [null, {"name":"Valid", "path":"app.exe"}]}));
        assert_eq!(loaded.app_shortcuts.len(), 1);
    }

    #[test]
    fn shortcut_layout_and_legacy_blender_migration_survive_restart() {
        let mut prefs = prefs_from_value(&json!({"blender_path": "C:/Tools/blender.exe"}));
        assert_eq!(prefs.app_shortcuts.len(), 1);
        let key = prefs.app_shortcuts[0].key();
        prefs.shortcut_order = vec![key, "builtin:tag_test".to_owned()];
        prefs.hidden_shortcuts.insert("builtin:sapien".to_owned());
        assert_eq!(stored(&prefs).shortcut_order, prefs.shortcut_order);
        assert_eq!(stored(&prefs).hidden_shortcuts, prefs.hidden_shortcuts);
        assert_eq!(stored(&prefs).app_shortcuts, prefs.app_shortcuts);
        prefs.app_shortcuts.clear();
        assert!(stored(&prefs).app_shortcuts.is_empty(), "removed Blender must not reappear");
        let without_blender = prefs_from_value(&json!({}));
        assert!(without_blender.app_shortcuts.is_empty());
    }

    #[test]
    fn shortcut_kit_scopes_and_layouts_survive_restart() {
        use crate::app::shell::shortcuts::{AppShortcut, ShortcutLayout, shortcut_keys};
        let mut prefs = GuiPrefs::default();
        let local = AppShortcut { id: "local".to_owned(), kit: Some("profile:one".to_owned()), name: "Blender 4.3".to_owned(), path: PathBuf::from("blender43.exe") };
        let global = AppShortcut { id: "global".to_owned(), kit: None, name: "Shared".to_owned(), path: PathBuf::from("shared.exe") };
        prefs.app_shortcuts = vec![local.clone(), global];
        prefs.kit_shortcut_layouts.insert("profile:one".to_owned(), ShortcutLayout {
            order: vec![local.key(), "builtin:tag_test".to_owned()],
            overrides: HashMap::from([("builtin:tag_test".to_owned(), local.clone())]),
            hidden: HashSet::from(["builtin:sapien".to_owned()]),
        });
        let loaded = stored(&prefs);
        assert_eq!(loaded.kit_shortcut_layouts, prefs.kit_shortcut_layouts);
        assert_eq!(loaded.app_shortcuts, prefs.app_shortcuts);
        assert!(shortcut_keys(&loaded, "profile:one").contains(&local.key()));
        assert!(!shortcut_keys(&loaded, "profile:two").contains(&local.key()));
        let legacy = prefs_from_value(&json!({"app_shortcuts": [{"id":"old", "name":"Existing", "path":"existing.exe"}]}));
        assert!(legacy.app_shortcuts[0].kit.is_none());
    }

    #[test]
    fn shortcut_local_copy_preserves_other_kits_after_restart() {
        use crate::app::shell::shortcuts::{AppShortcut, ShortcutLayout, shortcut_keys};
        let global = AppShortcut { id: "shared".to_owned(), kit: None, name: "Blender 4.3".to_owned(), path: PathBuf::from("blender43.exe") };
        let local = AppShortcut { id: "copy".to_owned(), kit: Some("kit-one".to_owned()), name: "Blender 5.1".to_owned(), path: PathBuf::from("blender51.exe") };
        let mut prefs = GuiPrefs { app_shortcuts: vec![global.clone(), local.clone()], ..Default::default() };
        prefs.kit_shortcut_layouts.insert("kit-one".to_owned(), ShortcutLayout {
            order: vec![local.key()], hidden: HashSet::from([global.key()]), ..Default::default()
        });
        let loaded = stored(&prefs);
        assert!(shortcut_keys(&loaded, "kit-one").contains(&local.key()));
        assert!(!shortcut_keys(&loaded, "kit-one").contains(&global.key()));
        assert!(shortcut_keys(&loaded, "kit-two").contains(&global.key()));
        assert!(!shortcut_keys(&loaded, "kit-two").contains(&local.key()));
        assert_eq!(loaded.app_shortcuts, prefs.app_shortcuts);
    }

    #[test]
    fn shortcut_automatic_tools_keep_saved_edits_and_removals_after_reload() {
        use crate::app::shell::shortcuts::{AppShortcut, ShortcutLayout, builtin_shortcut, shortcut_keys};
        let mut prefs = GuiPrefs::default();
        let defaults = shortcut_keys(&prefs, "new-kit");
        assert!(defaults.contains(&"builtin:tag_test".to_owned()));
        assert!(defaults.contains(&"builtin:sapien".to_owned()));
        prefs.kit_shortcut_layouts.insert("custom-kit".to_owned(), ShortcutLayout {
            hidden: HashSet::from(["builtin:tag_test".to_owned()]),
            overrides: HashMap::from([("builtin:sapien".to_owned(), AppShortcut {
                id: "edited-sapien".to_owned(), kit: Some("custom-kit".to_owned()),
                name: "My Sapien".to_owned(), path: PathBuf::from("custom-sapien.exe"),
            })]), ..Default::default()
        });
        for _ in 0..2 {
            prefs = stored(&prefs);
            let keys = shortcut_keys(&prefs, "custom-kit");
            assert!(!keys.contains(&"builtin:tag_test".to_owned()), "a removed default must not return");
            assert_eq!(keys.iter().filter(|key| key.as_str() == "builtin:sapien").count(), 1);
            let sapien = builtin_shortcut(&prefs, "custom-kit", "builtin:sapien", Some(Path::new("kit")), "tag_test.exe");
            assert_eq!(sapien.name, "My Sapien");
            assert_eq!(sapien.path, Path::new("custom-sapien.exe"));
            assert_eq!(shortcut_keys(&prefs, "new-kit"), defaults);
        }
    }

    #[test]
    fn automatic_browser_reveal_is_opt_in_and_survives_save() {
        let mut prefs = prefs_from_value(&json!({}));
        assert!(!prefs.reveal_active_tab_in_browser);
        prefs.reveal_active_tab_in_browser = true;
        assert!(stored(&prefs).reveal_active_tab_in_browser);
        prefs.reveal_active_tab_in_browser = false;
        assert!(!stored(&prefs).reveal_active_tab_in_browser);
    }

    #[test]
    fn system_theme_defaults_preserve_legacy_choices_and_round_trip() {
        let fresh = prefs_from_value(&json!({}));
        assert!(fresh.follow_system_theme);
        assert!(fresh.effective_dark_mode(Some(egui::Theme::Dark)));
        assert!(!fresh.effective_dark_mode(Some(egui::Theme::Light)));
        assert!(!fresh.effective_dark_mode(None));
        for dark in [false, true] {
            let mut legacy = prefs_from_value(&json!({ "dark_mode": dark }));
            assert!(!legacy.follow_system_theme);
            assert_eq!(legacy.effective_dark_mode(Some(egui::Theme::Light)), dark);
            assert_eq!(legacy.effective_dark_mode(Some(egui::Theme::Dark)), dark);
            legacy.follow_system_theme = true;
            let restored = stored(&legacy);
            assert!(restored.follow_system_theme);
            assert_eq!(restored.effective_dark_mode(None), dark);
            assert!(restored.effective_dark_mode(Some(egui::Theme::Dark)));
            assert!(!restored.effective_dark_mode(Some(egui::Theme::Light)));
        }
    }

    #[test]
    fn theme_slots_default_to_the_built_ins_and_round_trip() {
        use crate::app::ui_kit::themes::BuiltIn;
        let fresh = prefs_from_value(&json!({}));
        assert_eq!(fresh.light_theme, BuiltIn::Light.id());
        assert_eq!(fresh.dark_theme, BuiltIn::Dark.id());
        let mut prefs = prefs_from_value(&json!({}));
        prefs.light_theme = "forerunner".to_owned();
        prefs.dark_theme = BuiltIn::Dark.id().to_owned();
        let restored = stored(&prefs);
        assert_eq!(restored.light_theme, "forerunner");
        assert_eq!(restored.dark_theme, BuiltIn::Dark.id());
    }

    /// Preferences from before theme files select what they selected:
    /// `"warm"` and `"classic"` are the two light built-ins, an id no theme
    /// has is kept as written (it shows the slot's built-in until a file
    /// takes it), and the system setting now uses the light slot.
    #[test]
    fn legacy_light_theme_preferences_select_the_built_ins_they_became() {
        use crate::app::ui_kit::themes::BuiltIn;
        let read = |light: &str| prefs_from_value(&json!({ "light_theme": light })).light_theme;
        assert_eq!(read("warm"), BuiltIn::Light.id());
        assert_eq!(read("classic"), BuiltIn::ClassicLight.id());
        assert_eq!(read("Forerunner"), "forerunner", "ids are lowercase");
        let mut prefs = prefs_from_value(&json!({ "dark_mode": false, "light_theme": "classic" }));
        assert_eq!(
            prefs.active_theme(None),
            (BuiltIn::ClassicLight.id(), BuiltIn::Light)
        );
        prefs.follow_system_theme = true;
        assert_eq!(
            prefs.active_theme(Some(egui::Theme::Light)).0,
            BuiltIn::ClassicLight.id()
        );
        assert_eq!(
            prefs.active_theme(Some(egui::Theme::Dark)),
            (BuiltIn::Dark.id(), BuiltIn::Dark)
        );
        assert_ne!(
            read("warm"),
            BuiltIn::ClassicLight.id(),
            "the check tells the two apart"
        );
    }

    #[test]
    fn the_stable_channel_is_the_default() {
        let prefs = prefs_from_value(&json!({}));
        assert_eq!(prefs.update_channel, UpdateChannel::Stable);
        assert!(prefs.check_updates_on_startup);
    }

    #[test]
    fn preferences_written_before_this_setting_existed_load_as_stable() {
        // No `update_channel` key, but plenty of other settings: an existing user's
        // file must not silently move them onto development builds.
        let prefs = prefs_from_value(&json!({
            "session_restore": "always",
            "dark_mode": true,
        }));
        assert_eq!(prefs.update_channel, UpdateChannel::Stable);
        assert!(prefs.check_updates_on_startup);
        assert_eq!(prefs.session_restore, SessionRestore::Always);
    }

    #[test]
    fn the_chosen_channel_survives_a_save_and_load() {
        let mut prefs = GuiPrefs {
            update_channel: UpdateChannel::Development,
            check_updates_on_startup: false,
            ..Default::default()
        };

        let reloaded = stored(&prefs);
        assert_eq!(reloaded.update_channel, UpdateChannel::Development);
        assert!(!reloaded.check_updates_on_startup);

        prefs.update_channel = UpdateChannel::Stable;
        prefs.check_updates_on_startup = true;
        let reloaded = stored(&prefs);
        assert_eq!(reloaded.update_channel, UpdateChannel::Stable);
        assert!(reloaded.check_updates_on_startup);
    }

    #[test]
    fn an_unrecognised_channel_falls_back_to_stable() {
        let prefs = prefs_from_value(&json!({"update_channel": "nightly"}));
        assert_eq!(prefs.update_channel, UpdateChannel::Stable);
    }

    #[test]
    fn old_preferences_keep_the_bitmap_view_defaults() {
        let prefs = prefs_from_value(&json!({}));
        assert_eq!(
            prefs.bitmap_preview_view,
            BitmapPreviewViewSettings::default()
        );
    }

    #[test]
    fn bitmap_view_choices_survive_a_save_and_load() {
        let prefs = GuiPrefs { bitmap_preview_view: BitmapPreviewViewSettings {
            bg: BitmapPreviewBg::Magenta,
            show_checkerboard: false,
            show_border: false,
            sidebar_width: 420.0,
            sprites: SpriteOverlaySettings {
                show_all: false,
                show_content: true,
                show_registration: false,
                show_image_registration: true,
                pin_registration: false,
                playback_fps: 24,
            },
        }, ..Default::default() };

        assert_eq!(
            stored(&prefs).bitmap_preview_view,
            prefs.bitmap_preview_view
        );
    }

    #[test]
    fn an_unknown_bitmap_background_uses_the_default() {
        let prefs = prefs_from_value(&json!({
            "bitmap_preview_background": "chartreuse",
            "bitmap_preview_checkerboard": false,
            "bitmap_preview_border": false,
        }));

        assert_eq!(prefs.bitmap_preview_view.bg, BitmapPreviewBg::DarkGray);
        assert!(!prefs.bitmap_preview_view.show_checkerboard);
        assert!(!prefs.bitmap_preview_view.show_border);
    }

    /// The stored spelling has to round trip, or the setting silently reverts
    /// to Default on the next launch.
    #[test]
    fn every_nested_default_round_trips_through_its_stored_name() {
        for option in NestedDefault::ALL {
            assert_eq!(
                nested_default_from_str(Some(nested_default_str(option))),
                Some(option),
                "{} did not round trip",
                option.label()
            );
        }
        // An absent or unrecognised value falls back rather than failing the
        // whole preferences load.
        assert_eq!(nested_default_from_str(None), None);
        assert_eq!(nested_default_from_str(Some("nonsense")), None);
    }

    #[test]
    fn editing_kit_migration_is_stable_and_saves_only_unified_profiles() {
        let legacy = json!({
            "editing_kit_paths": {
                "halo2_mcc": "Z:/Unavailable/H2EK",
                "haloce_evolved": "Z:/Unavailable/Halo Campaign Evolved"
            },
            "custom_editing_kit_profiles": [{
                "id": "11111111-1111-4111-8111-111111111111",
                "name": "My mod", "game": "halo3_mcc", "root": "Z:/Unavailable/Mod",
                "icon": "editing kit icons/mod/icon.png"
            }]
        });
        let prefs = prefs_from_value(&legacy);
        assert_eq!(prefs.custom_editing_kit_profiles.len(), 3);
        assert_eq!(
            prefs.custom_editing_kit_profiles,
            prefs_from_value(&legacy).custom_editing_kit_profiles
        );
        assert_eq!(prefs.custom_editing_kit_profiles[0].name, "My mod");
        assert!(prefs.custom_editing_kit_profiles[0].icon.is_some());
        let saved = prefs_to_value(&prefs, true);
        assert!(saved.get("editing_kit_paths").is_none());
        assert!(saved.get("custom_editing_kit_profiles").is_none());
        assert_eq!(
            prefs.custom_editing_kit_profiles,
            prefs_from_value(&saved).custom_editing_kit_profiles
        );
        // The file the load rewrites has the profiles and not the old field.
        let rewritten = editing_kit_migration(&legacy, &prefs).expect("the legacy file is upgraded");
        assert!(rewritten.get("editing_kit_paths").is_none());
        assert_eq!(prefs_from_value(&rewritten).custom_editing_kit_profiles, prefs.custom_editing_kit_profiles);
        assert!(editing_kit_migration(&rewritten, &prefs_from_value(&rewritten)).is_none(), "once");
        let mut removed = saved;
        removed["editing_kit_profiles"] = json!([]);
        removed["editing_kit_paths"] = legacy["editing_kit_paths"].clone();
        assert!(
            prefs_from_value(&removed)
                .custom_editing_kit_profiles
                .is_empty()
        );
    }

    #[test]
    fn editing_kit_detection_profiles_deduplicate_roots_without_changing_edits() {
        let paths = HashMap::from([(GameId::Halo2, PathBuf::from("Z:/Unavailable/H2EK"))]);
        let mut profiles = Vec::new();
        assert_eq!(add_standard_editing_kit_profiles(&mut profiles, &paths), 1);
        profiles[0].name = "Renamed kit".to_owned();
        profiles[0].icon = Some(PathBuf::from("editing kit icons/mod/icon.png"));
        let previous = profiles.clone();
        assert_eq!(add_standard_editing_kit_profiles(&mut profiles, &paths), 0);
        assert_eq!(profiles, previous);
        let legacy = json!({
            "editing_kit_paths": { "halo2_mcc": "Z:/Unavailable/H2EK" },
            "custom_editing_kit_profiles": custom_editing_kit_profiles_value(&profiles)
        });
        assert_eq!(
            prefs_from_value(&legacy).custom_editing_kit_profiles,
            previous
        );
    }

    /// A profile or folder alias naming a game this build does not know (one
    /// a newer Baboon supports, or none) used to be dropped on load, and so
    /// deleted from the file by the next save of any preference.
    #[test]
    fn kits_for_unsupported_games_survive_a_save_but_are_not_offered() {
        let usable = json!({
            "id": "6f1c3f9e-1d1b-4c2a-9a55-0d6f1d1b2c3a",
            "name": "Halo 3",
            "game": "halo3_mcc",
            "root": "/kits/h3",
        });
        let future = json!({
            "id": "0b5e2a7c-3a43-4f37-8f2e-6a9d2c1b4e5f",
            "name": "Halo Infinite",
            "game": "haloinfinite",
            "root": "/kits/hi",
            "some_newer_setting": [1, 2, 3],
        });
        let gameless = json!({
            "id": "1c2d3e4f-5a6b-4c7d-8e9f-0a1b2c3d4e5f",
            "name": "No game",
            "game": "",
            "root": "/kits/none",
        });
        let future_alias = json!({ "folder_name": "HIEK", "game": "haloinfinite" });
        let usable_alias = json!({ "folder_name": "H3EK", "game": "halo3_mcc" });
        let stored = json!({
            "editing_kit_profiles": [usable, future, gameless],
            "ek_folder_aliases": [usable_alias, future_alias],
        });

        let prefs = prefs_from_value(&stored);
        let offered: Vec<&str> = prefs
            .custom_editing_kit_profiles
            .iter()
            .map(|profile| profile.game.as_str())
            .collect();
        assert_eq!(offered, ["halo3_mcc"], "only a supported game is a kit");
        assert_eq!(prefs.ek_folder_aliases.len(), 1);

        let written = prefs_to_value(&prefs, true);
        let profiles = written["editing_kit_profiles"].as_array().unwrap();
        assert!(profiles.contains(&future), "{profiles:#?}");
        assert!(profiles.contains(&gameless), "{profiles:#?}");
        assert_eq!(profiles.len(), 3);
        let aliases = written["ek_folder_aliases"].as_array().unwrap();
        assert!(aliases.contains(&future_alias), "{aliases:#?}");
        assert_eq!(aliases.len(), 2);

        // Written back and read again, nothing changes.
        assert_eq!(prefs_from_value(&written), prefs);
    }

    /// The unsupported kit never gets a recovery name, so the file always
    /// looks due for the editing-kit upgrade. It is written once, and not
    /// again on every launch.
    #[test]
    fn the_editing_kit_upgrade_writes_once_with_an_unsupported_kit() {
        let stored = json!({
            "editing_kit_profiles": [
                { "id": "6f1c3f9e-1d1b-4c2a-9a55-0d6f1d1b2c3a", "name": "Halo 3", "game": "halo3_mcc", "root": "/kits/h3" },
                { "id": "0b5e2a7c-3a43-4f37-8f2e-6a9d2c1b4e5f", "name": "Halo Infinite", "game": "haloinfinite", "root": "/kits/hi" },
            ],
        });
        let migrated = editing_kit_migration(&stored, &prefs_from_value(&stored))
            .expect("the first launch upgrades");
        assert!(
            editing_kit_migration(&migrated, &prefs_from_value(&migrated)).is_none(),
            "the next launch has nothing to write"
        );
    }

    #[test]
    fn chimp_is_enabled_for_preferences_written_before_it_existed() {
        let prefs = prefs_from_value(&json!({}));
        assert!(prefs.enable_chimp);
        assert_eq!(prefs.chimp_output_dir, None);
        assert_eq!(prefs.chimp_usmap_path, None);
    }

    #[test]
    fn chimp_visibility_and_output_directory_round_trip() {
        let prefs = GuiPrefs {
            enable_chimp: false,
            chimp_output_dir: Some(PathBuf::from("D:/Mods/Chimp")),
            chimp_usmap_path: Some(PathBuf::from("D:/Mappings/Meteorite.usmap")),
            ..GuiPrefs::default()
        };
        let value = prefs_to_value(&prefs, true);
        let restored = prefs_from_value(&value);
        assert!(!restored.enable_chimp);
        assert_eq!(
            restored.chimp_output_dir,
            Some(PathBuf::from("D:/Mods/Chimp"))
        );
        assert_eq!(
            restored.chimp_usmap_path,
            Some(PathBuf::from("D:/Mappings/Meteorite.usmap"))
        );
    }

    // Preferences are held once, as the `GuiPrefs` that was loaded, so what is
    // written back is what was read plus what the user changed — with no
    // mirrored field for a new preference to be forgotten in.

    fn app_with(prefs: &GuiPrefs) -> Baboon {
        Baboon::assemble(
            &egui::Context::default(),
            crate::app::shell::window_state::WindowStateTracker::for_test(),
            prefs,
            None,
            TagNameIndex::default(),
            None,
        )
    }

    /// Loaded, then written back untouched: every field survives. Most are set
    /// away from their defaults, so a writer that rebuilt the struct from
    /// defaults, or dropped a field on the way through, would differ.
    #[test]
    fn loaded_prefs_are_written_back_unchanged() {
        let prefs = GuiPrefs {
            browser_mode: BrowserMode::Groups,
            browser_search_scope: BrowserSearchScope {
                tags: false,
                folders: true,
                keywords: true,
            },
            show_browser_prefixes: true,
            folders_before_tags: true,
            double_click_to_open_tags: true,
            check_updates_on_startup: false,
            show_block_sizes: true,
            angles_in_degrees: false,
            scroll_to_cycle_dropdowns: false,
            confirm_container_overwrite: false,
            confirm_runtime_poke: false,
            enable_chimp: false,
            chimp_output_dir: Some(PathBuf::from("/out")),
            chimp_usmap_path: Some(PathBuf::from("/mappings.usmap")),
            expert_mode: true,
            dark_mode: true,
            ui_scale: 1.25,
            scroll_speed: 2.5,
            zoom_speed: 0.75,
            viewport: ViewportPrefs {
                setup_width: 333.0,
                perspective: false,
                background: crate::app::model_preview::state::ModelPreviewBackground::GreenScreen,
                unsaved_edits: true,
                ..ViewportPrefs::default()
            },
            blender_path: Some(PathBuf::from("/blender")),
            tool_commands_window_pos: Some(egui::pos2(10.0, 20.0)),
            tool_commands_window_size: Some(egui::vec2(700.0, 500.0)),
            tool_commands_left_width: MIN_TOOL_COMMANDS_LEFT_WIDTH + 40.0,
            tool_commands_collapsed_categories: HashSet::from(["build".to_owned()]),
            recent_folders: vec![PathBuf::from("/recent")],
            custom_color_swatches: vec![Some(ColorPaletteSwatch::named([1, 2, 3, 4], "Sample"))],
            palette_last_dir: Some(PathBuf::from("/palettes")),
            ..GuiPrefs::default()
        };
        let app = app_with(&prefs);
        assert_eq!(app.current_prefs(), prefs, "a loaded preference did not survive");
    }

    /// A value out of range in the file is brought into range once, and that is
    /// what is written back.
    #[test]
    fn out_of_range_prefs_are_corrected_when_loaded() {
        let app = app_with(&GuiPrefs {
            tool_commands_window_size: None,
            tool_commands_left_width: 0.0,
            ..GuiPrefs::default()
        });
        let written = app.current_prefs();
        assert_eq!(
            written.tool_commands_window_size,
            Some(DEFAULT_TOOL_COMMANDS_WINDOW_SIZE)
        );
        assert_eq!(
            written.tool_commands_left_width,
            MIN_TOOL_COMMANDS_LEFT_WIDTH
        );
        assert_ne!(written, app.saved_prefs, "the correction is written back once");
    }

    /// A change made through the live prefs is what gets written.
    #[test]
    fn a_changed_pref_is_what_gets_written() {
        let mut app = app_with(&GuiPrefs::default());
        app.model.prefs.expert_mode = true;
        app.model.prefs.browser_search_scope = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        app.views[app.model.kits[0].id].browser.home_view_mut().mode = BrowserMode::Groups;
        let written = app.current_prefs();
        assert!(written.expert_mode);
        assert_eq!(written.browser_search_scope, app.model.prefs.browser_search_scope);
        assert_eq!(
            written.browser_mode,
            BrowserMode::Groups,
            "the focused kit's view"
        );
    }

    /// The saved search scope seeds the first workspace, a new one, and a folder
    /// browser opened in it.
    #[test]
    fn saved_search_scope_seeds_startup_and_new_workspaces() {
        let scope = BrowserSearchScope {
            tags: true,
            folders: false,
            keywords: true,
        };
        let mut app = app_with(&GuiPrefs {
            browser_search_scope: scope,
            ..GuiPrefs::default()
        });
        assert_eq!(app.views[app.model.kits[0].id].browser.home_view().search_scope, scope);
        let kit = app.add_kit();
        assert_eq!(app.views[kit].browser.home_view().search_scope, scope);
        app.model.active = app.model.kit_index(kit).expect("the new kit");
        app.handle_browser_action(
            BrowserAction::OpenFolderBrowser {
                rel_path: PathBuf::from("objects"),
                label: "objects".into(),
                open_in_new_tab: true,
            },
            egui::Context::default(),
        );
        let pane = app.views[kit].browser.folder_browsers.values().next().expect("a folder browser");
        assert_eq!(pane.search_scope, scope);
    }

    /// Quitting during setup, or launching with a kit flag that hides the
    /// wizard, used to write `first_run_complete: true`, and to the Installed
    /// folder when no storage had been chosen, skipping setup for good.
    #[test]
    fn an_automatic_prefs_write_never_finishes_setup() {
        use crate::core::storage::StorageMode;
        assert_eq!(automatic_prefs_write(false, None), Some(true));
        assert_eq!(automatic_prefs_write(false, Some(StorageMode::Portable)), Some(true));
        assert_eq!(automatic_prefs_write(true, None), None, "no storage chosen: nothing written");
        assert_eq!(automatic_prefs_write(true, Some(StorageMode::Installed)), Some(false));
    }

    /// A kit saved from Settings while the first-run wizard is still open
    /// leaves setup unfinished; it always wrote `first_run_complete: true`,
    /// skipping the rest of the wizard on the next launch.
    #[test]
    fn a_profile_write_finishes_setup_only_once_the_wizard_closed() {
        let mut app = Baboon::for_test();
        let _ = app.dialogs.close_where::<crate::app::shell::first_run::FirstRunWizardState>(|_| true);
        assert!(app.user_write_finishes_setup(), "no wizard: setup is finished");
        app.dialogs.open(crate::app::shell::first_run::FirstRunWizardState::new(
            None,
            &app.model.prefs,
        ));
        assert!(!app.user_write_finishes_setup(), "the wizard is open: it finishes setup");
    }

    /// Baboon reads JSON objects in file order (which duplicate GUID's docs
    /// win, a theme schema's token order, the key order of prefs on disk), so
    /// it asks for serde_json's `preserve_order` itself rather than getting it
    /// only through the engine's features.
    #[test]
    fn json_objects_keep_the_order_their_keys_were_written_in() {
        let value: Value = serde_json::from_str(r#"{"zebra": 1, "apple": 2, "mango": 3}"#).unwrap();
        let keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["zebra", "apple", "mango"]);
    }

    /// An unparseable prefs file is kept beside itself before defaults are
    /// used, so the next save cannot destroy what it held.
    #[test]
    fn unreadable_prefs_are_kept_aside_before_defaults_are_saved() {
        let dir = crate::core::test_kits::unique_temp_dir("baboon-prefs-unreadable");
        let path = dir.join("prefs.json");
        std::fs::write(&path, "{").unwrap();
        let kept = set_aside_unreadable_prefs(&path);
        let kept_text = kept.as_ref().and_then(|kept| std::fs::read_to_string(kept).ok());
        let original_gone = !path.exists();
        let notice = unreadable_prefs_notice(&path, kept.as_deref());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept_text.as_deref(), Some("{"), "the original bytes are kept");
        assert!(original_gone, "a fresh prefs.json can be written in its place");
        // The user is told, and told where the old file went.
        let kept = kept.unwrap();
        assert!(notice.contains(&kept.display().to_string()), "{notice}");
    }

    /// The per-frame prefs check runs at most once a second. It ran every
    /// frame, and wrote prefs.json every frame while a slider was dragged.
    #[test]
    fn the_per_frame_prefs_check_runs_once_a_second() {
        // Unchanged prefs, so nothing is written: this only watches the clock.
        let mut app = Baboon::for_test();
        // Assembly supplies a default tool-window size; start after that correction.
        app.saved_prefs = app.current_prefs();
        app.persist_prefs_throttled(10.0);
        assert_eq!(app.shell.prefs_next_check_at, 11.0);
        app.persist_prefs_throttled(10.5);
        assert_eq!(app.shell.prefs_next_check_at, 11.0, "inside the second: skipped");
        app.persist_prefs_throttled(11.2);
        assert_eq!(app.shell.prefs_next_check_at, 12.2);
    }

    /// A kit's chosen folders survive a save and load. A kit on its root's own
    /// folders saves no folder keys at all, exactly as before they existed,
    /// and an engine whose tools can't use them reads them as unset.
    #[test]
    fn chosen_kit_folders_round_trip_and_stay_out_of_other_kits() {
        let profile = |id: &str, game: &str, tags: Option<&str>, data: Option<&str>| {
            CustomEditingKitProfile {
                recovery: Default::default(),
                read_only: false,
                git_tracked: false,
                id: id.to_owned(),
                name: id.to_owned(),
                game: GameId::from_id(game).expect("a known game"),
                root: PathBuf::from("/kits/H2EK"),
                icon: None,
                tags_folder: tags.map(PathBuf::from),
                data_folder: data.map(PathBuf::from),
            }
        };
        let moda = profile(
            "00000000-0000-4000-8000-00000000000a",
            "halo2_mcc",
            Some("tags_moda"),
            Some("/elsewhere/data_moda"),
        );
        let stock = profile(
            "00000000-0000-4000-8000-00000000000b",
            "halo2_mcc",
            None,
            None,
        );
        let saved = custom_editing_kit_profiles_value(&[moda.clone(), stock.clone()]);
        assert!(saved[1].get("tags_folder").is_none() && saved[1].get("data_folder").is_none());
        let loaded = load_custom_editing_kit_profiles(&json!({ "editing_kit_profiles": saved }));
        assert_eq!(loaded, vec![moda, stock]);

        let mut halo3 = custom_editing_kit_profiles_value(&[profile(
            "00000000-0000-4000-8000-00000000000c",
            "halo3_mcc",
            None,
            None,
        )]);
        halo3[0]["tags_folder"] = json!("tags_moda");
        let loaded = load_custom_editing_kit_profiles(&json!({ "editing_kit_profiles": halo3 }));
        assert_eq!(loaded[0].tags_folder, None);
    }

}
