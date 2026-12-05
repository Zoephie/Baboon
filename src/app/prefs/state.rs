//! prefs application state.
//! It owns state types only; drawing them and acting on them belong to the feature's other modules.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum FirstRunPage {
    Storage,
    Interface,
    EditingKits,
}

pub(in crate::app) struct FirstRunWizardState {
    pub(in crate::app) page: FirstRunPage,
    pub(in crate::app) selected_storage: Option<crate::core::storage::StorageMode>,
    pub(in crate::app) committed_storage: Option<crate::core::storage::StorageMode>,
    pub(in crate::app) editing_kit_detection_ran: bool,
    pub(in crate::app) validation_error: Option<String>,
    /// The UI scale while its slider is dragged, applied on release.
    pub(in crate::app) pending_ui_scale: f32,
}

impl FirstRunWizardState {
    /// Setup from the start, or from the interface page when a storage mode
    /// was already chosen; its inputs start from `prefs`.
    pub(in crate::app) fn new(
        existing_mode: Option<crate::core::storage::StorageMode>,
        prefs: &GuiPrefs,
    ) -> Self {
        Self {
            page: if existing_mode.is_some() {
                FirstRunPage::Interface
            } else {
                FirstRunPage::Storage
            },
            selected_storage: existing_mode,
            committed_storage: existing_mode,
            editing_kit_detection_ran: false,
            validation_error: None,
            pending_ui_scale: prefs.ui_scale,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum HelpPanelTab {
    About,
    Doc,
    Tutorials,
    ScriptDoc,
    TagCompat,
    MapNames,
}

/// How nested containers in the tag editor start out.
///
/// `Schema` keeps each container's own judgement — top-level groups and
/// priority sections open, deeply nested blocks closed — which suits browsing
/// an unfamiliar tag. The other two override it outright for people who would
/// rather always start from one end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(in crate::app) enum NestedDefault {
    #[default]
    Schema,
    Collapsed,
    Expanded,
}

impl NestedDefault {
    pub(in crate::app) const ALL: [NestedDefault; 3] = [
        NestedDefault::Schema,
        NestedDefault::Collapsed,
        NestedDefault::Expanded,
    ];

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            NestedDefault::Schema => "Default",
            NestedDefault::Collapsed => "Collapsed",
            NestedDefault::Expanded => "Expanded",
        }
    }

    pub(in crate::app) fn help(self) -> &'static str {
        match self {
            NestedDefault::Schema => {
                "Each group, struct and block decides for itself — top-level \
                 sections open, deeply nested ones closed"
            }
            NestedDefault::Collapsed => "Every nested group, struct and block starts closed",
            NestedDefault::Expanded => "Every nested group, struct and block starts open",
        }
    }

    /// The starting open state for a container whose schema-derived default is
    /// `schema_default`.
    pub(in crate::app) fn applies_to(self, schema_default: bool) -> bool {
        match self {
            NestedDefault::Schema => schema_default,
            NestedDefault::Collapsed => false,
            NestedDefault::Expanded => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum SettingsTab {
    General,
    Interface,
    EditingKits,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct EditingKitFavorites {
    pub(in crate::app) tags_root: PathBuf,
    pub(in crate::app) tags: Vec<PathBuf>,
    pub(in crate::app) folders: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct EditingKitRecents {
    pub(in crate::app) tags_root: PathBuf,
    /// Most recently closed first; paths are relative to tags_root.
    pub(in crate::app) tags: Vec<PathBuf>,
}

/// Expanded sidebar categories, saved independently for each editing kit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in crate::app) struct BrowserSectionState {
    pub(in crate::app) favorites: bool,
    pub(in crate::app) shortcuts: bool,
    pub(in crate::app) recents: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) struct EditingKitShortcut {
    pub(in crate::app) label: &'static str,
    pub(in crate::app) game: GameId,
    pub(in crate::app) fallback: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct CustomEditingKitProfile {
    pub(in crate::app) recovery: crate::core::recovery::RecoveryLocation,
    pub(in crate::app) read_only: bool,
    pub(in crate::app) git_tracked: bool,
    pub(in crate::app) id: String,
    pub(in crate::app) name: String,
    pub(in crate::app) game: String,
    pub(in crate::app) root: PathBuf,
    /// Relative to the active data directory, with legacy executable-relative lookup.
    /// `None` uses the bundled engine artwork.
    pub(in crate::app) icon: Option<PathBuf>,
    /// The kit's tags and data folders, relative to `root` or absolute; `None`
    /// is the root's own `tags`/`data`. Only kits whose tools accept
    /// `-tags_dir`/`-data_dir` can set them (see [`kit_folders_are_choosable`]).
    pub(in crate::app) tags_folder: Option<PathBuf>,
    pub(in crate::app) data_folder: Option<PathBuf>,
}

/// Whether a kit of `game` can use tags and data folders other than its root's
/// own `tags` and `data`.
///
/// Only the Halo CE and Halo 2 MCC tools take `-tags_dir`/`-data_dir`. The
/// Halo 3-era tools open `tags\` and `data\` relative to the folder they run
/// in and accept no option to change it (checked in IDA for the Halo 3 and
/// Reach `tool.exe`), so a kit editing another folder would have its tools
/// working on a different one.
pub(in crate::app) fn kit_folders_are_choosable(game: &str) -> bool {
    GameId::from_id(game).is_some_and(GameFacts::tools_take_folder_arguments)
}

impl CustomEditingKitProfile {
    /// The profile's game, or `None` for a game id this build does not know.
    pub(in crate::app) fn game_id(&self) -> Option<GameId> {
        GameId::from_id(&self.game)
    }

    /// Whether the profile is for Campaign Evolved, whose installs are never
    /// read-only or Git-tracked in Baboon's sense.
    pub(in crate::app) fn is_campaign_evolved(&self) -> bool {
        self.game_id().is_some_and(GameId::is_campaign_evolved)
    }

    /// Whether this profile names a tags or data folder of its own.
    pub(in crate::app) fn has_chosen_folders(&self) -> bool {
        kit_folders_are_choosable(&self.game)
            && (self.tags_folder.is_some() || self.data_folder.is_some())
    }
}

impl CustomEditingKitProfile {
    pub(in crate::app) fn is_read_only_for(
        &self,
        identity: Option<&EditingKitProfileIdentity>,
        root: Option<&Path>,
    ) -> bool {
        let scope = self.read_only_scope();
        self.read_only
            && !self.is_campaign_evolved()
            && (identity.is_some_and(|identity| identity.id == self.id)
                || root.is_some_and(|root| {
                    root.ancestors()
                        .any(|ancestor| same_recent_path(ancestor, &scope))
                }))
    }

    /// The folder a read-only profile protects for tags not opened through it.
    ///
    /// Its root, except for an engine whose kits may share a root: there it is
    /// its tags folder, so a read-only kit doesn't make a writable kit beside
    /// it read-only too. Worked out without touching the disk, since the
    /// banner asks every frame; a default tags folder is taken to be `tags`.
    fn read_only_scope(&self) -> PathBuf {
        if kit_folders_are_choosable(&self.game) {
            self.root
                .join(self.tags_folder.as_deref().unwrap_or(Path::new("tags")))
        } else {
            self.root.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct EditingKitProfileIdentity {
    pub(in crate::app) id: String,
    pub(in crate::app) name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum CustomEditingKitIconDraft {
    Default,
    Existing(PathBuf),
    Selected(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum CustomEditingKitInput {
    Name,
    Root,
    Tags,
    Data,
    Recovery,
    Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum EditingKitFormTab {
    General,
    Advanced,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct CustomEditingKitDraft {
    pub(in crate::app) tab: EditingKitFormTab,
    pub(in crate::app) recovery: crate::core::recovery::RecoveryLocation,
    pub(in crate::app) recovery_input: String,
    pub(in crate::app) original_recovery_folder: Option<PathBuf>,
    pub(in crate::app) read_only: bool,
    pub(in crate::app) git_tracked: bool,
    pub(in crate::app) editing_id: Option<String>,
    pub(in crate::app) name: String,
    pub(in crate::app) game: String,
    pub(in crate::app) root_input: String,
    /// The tags and data folder inputs, shown only for engines that can use
    /// them. Empty is the root's own folder.
    pub(in crate::app) tags_folder_input: String,
    pub(in crate::app) data_folder_input: String,
    /// Whether each folder input still holds what choosing the root filled in.
    /// Changing the root refills only these, never a folder the user picked.
    pub(in crate::app) tags_folder_auto: bool,
    pub(in crate::app) data_folder_auto: bool,
    pub(in crate::app) icon: CustomEditingKitIconDraft,
    pub(in crate::app) error: Option<String>,
    pub(in crate::app) error_input: Option<CustomEditingKitInput>,
    pub(in crate::app) icon_warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct CustomEditingKitRemoval {
    pub(in crate::app) id: String,
    pub(in crate::app) name: String,
}

impl CustomEditingKitDraft {
    /// Whether the draft's chosen game is Campaign Evolved.
    pub(in crate::app) fn is_campaign_evolved(&self) -> bool {
        GameId::from_id(&self.game).is_some_and(GameId::is_campaign_evolved)
    }

    pub(in crate::app) fn new() -> Self {
        Self {
            tab: EditingKitFormTab::General,
            recovery: Default::default(),
            recovery_input: String::new(),
            original_recovery_folder: None,
            read_only: false,
            git_tracked: false,
            editing_id: None,
            name: String::new(),
            game: GameId::Halo2.as_str().to_owned(),
            root_input: String::new(),
            tags_folder_input: String::new(),
            data_folder_input: String::new(),
            tags_folder_auto: true,
            data_folder_auto: true,
            icon: CustomEditingKitIconDraft::Default,
            error: None,
            error_input: None,
            icon_warning: None,
        }
    }

    pub(in crate::app) fn from_profile(profile: &CustomEditingKitProfile) -> Self {
        Self {
            tab: EditingKitFormTab::General,
            recovery: profile.recovery.clone(),
            recovery_input: profile.recovery.folder.as_ref().map(|folder| folder.display().to_string())
                .unwrap_or_default(),
            original_recovery_folder: Some(crate::app::kits::recovery::profile_recovery_folder(profile)),
            read_only: profile.read_only,
            git_tracked: profile.git_tracked,
            editing_id: Some(profile.id.clone()),
            name: profile.name.clone(),
            game: profile.game.clone(),
            root_input: profile.root.display().to_string(),
            tags_folder_input: folder_input(profile.tags_folder.as_deref()),
            data_folder_input: folder_input(profile.data_folder.as_deref()),
            tags_folder_auto: profile.tags_folder.is_none(),
            data_folder_auto: profile.data_folder.is_none(),
            icon: profile
                .icon
                .clone()
                .map(CustomEditingKitIconDraft::Existing)
                .unwrap_or(CustomEditingKitIconDraft::Default),
            error: None,
            error_input: None,
            icon_warning: None,
        }
    }
}

fn folder_input(folder: Option<&Path>) -> String {
    folder
        .map(|folder| folder.display().to_string())
        .unwrap_or_default()
}

pub(in crate::app) const EDITING_KIT_SHORTCUTS: [EditingKitShortcut; 8] = [
    EditingKitShortcut {
        label: "HCEEK",
        game: GameId::HaloCe,
        fallback: "CE",
    },
    EditingKitShortcut {
        label: "H2EK",
        game: GameId::Halo2,
        fallback: "H2",
    },
    EditingKitShortcut {
        label: "H3EK",
        game: GameId::Halo3,
        fallback: "H3",
    },
    EditingKitShortcut {
        label: "H3ODSTEK",
        game: GameId::Halo3Odst,
        fallback: "ODST",
    },
    EditingKitShortcut {
        label: "HREK",
        game: GameId::HaloReach,
        fallback: "R",
    },
    EditingKitShortcut {
        label: "H4EK",
        game: GameId::Halo4,
        fallback: "H4",
    },
    EditingKitShortcut {
        label: "H2AMPEK",
        game: GameId::Halo2Amp,
        fallback: "H2A",
    },
    EditingKitShortcut {
        label: "Campaign Evolved",
        game: GameId::CampaignEvolved,
        fallback: "HCE",
    },
];

/// What Baboon does with the previous session's open windows on startup.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum SessionRestore {
    /// Ask which windows to reopen (shows the "Last Opened Windows" prompt).
    Ask,
    /// Silently reopen the last session.
    Always,
    /// Start fresh — never reopen and never ask.
    Never,
}

impl SessionRestore {
    pub(in crate::app) fn as_str(self) -> &'static str {
        match self {
            SessionRestore::Ask => "ask",
            SessionRestore::Always => "always",
            SessionRestore::Never => "never",
        }
    }

    pub(in crate::app) fn from_str(value: &str) -> Option<Self> {
        match value {
            "ask" => Some(SessionRestore::Ask),
            "always" => Some(SessionRestore::Always),
            "never" => Some(SessionRestore::Never),
            _ => None,
        }
    }
}

/// Which build track Baboon checks against and points people at.
///
/// The two tracks are what `release.yml` publishes: `v*` tags, and a `dev`
/// prerelease that is deleted and recreated on every push to `main`. Because
/// the development release always carries the same tag, the two are compared
/// against different things — a version number for [`UpdateChannel::Stable`],
/// the build commit for [`UpdateChannel::Development`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(in crate::app) enum UpdateChannel {
    #[default]
    Stable,
    Development,
}

impl UpdateChannel {
    pub(in crate::app) const ALL: [UpdateChannel; 2] =
        [UpdateChannel::Stable, UpdateChannel::Development];

    pub(in crate::app) fn as_str(self) -> &'static str {
        match self {
            UpdateChannel::Stable => "stable",
            UpdateChannel::Development => "development",
        }
    }

    pub(in crate::app) fn from_str(value: &str) -> Option<Self> {
        match value {
            "stable" => Some(UpdateChannel::Stable),
            "development" => Some(UpdateChannel::Development),
            _ => None,
        }
    }

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            UpdateChannel::Stable => "Stable releases",
            UpdateChannel::Development => "Development builds",
        }
    }

    pub(in crate::app) fn help(self) -> &'static str {
        match self {
            UpdateChannel::Stable => {
                "Only published, versioned releases — the tested build most people want"
            }
            UpdateChannel::Development => {
                "The rolling build from the latest commit, rebuilt on every change — \
                 newer features, less testing"
            }
        }
    }
}

/// The user's preferences, as `prefs.json` stores them.
#[cfg_attr(not(test), derive(Clone))]
#[derive(Debug, PartialEq)]
pub(in crate::app) struct GuiPrefs {
    pub(in crate::app) kit_shortcut_layouts: HashMap<String, crate::app::shell::shortcuts::ShortcutLayout>,
    pub(in crate::app) shortcut_order: Vec<String>,
    pub(in crate::app) shortcut_overrides: HashMap<String, crate::app::shell::shortcuts::AppShortcut>,
    pub(in crate::app) hidden_shortcuts: HashSet<String>,
    pub(in crate::app) blender_shortcut_migrated: bool,
    pub(in crate::app) app_shortcuts: Vec<crate::app::shell::shortcuts::AppShortcut>,
    pub(in crate::app) browser_mode: BrowserMode,
    pub(in crate::app) browser_sort: BrowserSort,
    /// Last explicitly chosen search targets; seeds new browsers across sessions.
    pub(in crate::app) browser_search_scope: BrowserSearchScope,
    pub(in crate::app) nested_default: NestedDefault,
    pub(in crate::app) show_browser_prefixes: bool,
    pub(in crate::app) folders_before_tags: bool,
    pub(in crate::app) double_click_to_open_tags: bool,
    pub(in crate::app) reveal_active_tab_in_browser: bool,
    pub(in crate::app) session_restore: SessionRestore,
    pub(in crate::app) update_channel: UpdateChannel,
    pub(in crate::app) check_updates_on_startup: bool,
    pub(in crate::app) show_block_sizes: bool,
    pub(in crate::app) string_list_checkboxes: bool,
    pub(in crate::app) string_list_wrap_text: bool,
    /// Shader pages show the Classic grid (Default and Override columns)
    /// rather than the Simplified one (a single Value column). The Material
    /// Editor is always Simplified.
    pub(in crate::app) shader_grid_classic: bool,
    /// Show angle fields in degrees, as Guerilla does, rather than the
    /// radians they hold on disk. Default on: it is what every other Halo
    /// tool shows, and what the field names themselves claim.
    pub(in crate::app) angles_in_degrees: bool,
    pub(in crate::app) scroll_to_cycle_dropdowns: bool,
    /// Warn before Save overwrites Campaign Evolved pak files in place.
    pub(in crate::app) confirm_container_overwrite: bool,
    /// Show the preflight plan and wait for confirmation before a runtime poke.
    /// Cleared, a poke writes to the running game as soon as it is requested.
    pub(in crate::app) confirm_runtime_poke: bool,
    pub(in crate::app) enable_chimp: bool,
    pub(in crate::app) chimp_output_dir: Option<PathBuf>,
    /// Optional external Unreal mappings used by Chimp instead of the bundled
    /// Campaign Evolved mappings.
    pub(in crate::app) chimp_usmap_path: Option<PathBuf>,
    pub(in crate::app) expert_mode: bool,
    pub(in crate::app) dark_mode: bool,
    /// Follow the OS appearance; dark_mode remains the fallback if unavailable.
    pub(in crate::app) follow_system_theme: bool,
    /// The theme used when the appearance is light: a built-in's id or a user
    /// theme file's.
    pub(in crate::app) light_theme: String,
    /// The theme used when the appearance is dark.
    pub(in crate::app) dark_theme: String,
    pub(in crate::app) ui_scale: f32,
    /// Multiplier on mouse-wheel and trackpad scrolling in scroll areas.
    /// 1.0 is egui's own speed, which is what Baboon always scrolled at.
    pub(in crate::app) scroll_speed: f32,
    /// Multiplier on mouse-wheel zoom in the model and bitmap viewports.
    pub(in crate::app) zoom_speed: f32,
    /// The model preview's Model Setup sidebar width, dragged by its edge
    /// and shared by every tag pane.
    pub(in crate::app) model_setup_width: f32,
    /// The model preview's projection: perspective, or orthographic when
    /// cleared. Shared by every tag pane and remembered across sessions.
    pub(in crate::app) model_preview_perspective: bool,
    /// What the model preview's viewport is cleared to. Shared by every tag
    /// pane and remembered across sessions.
    pub(in crate::app) model_preview_background: crate::app::model_preview::ModelPreviewBackground,
    /// The model preview's snapshot size, as a scale of its viewport's.
    /// Shared by every tag pane and remembered across sessions.
    pub(in crate::app) model_preview_snapshot_scale: f32,
    /// How a model preview shades its model when it opens: the last one
    /// picked. Remembered across sessions.
    pub(in crate::app) model_preview_shading: crate::app::model_preview::ModelShading,
    /// The model preview draws other open tags' unsaved edits (a shader
    /// being tuned) instead of their saved files. Shared by every tag pane
    /// and remembered across sessions; off by default.
    pub(in crate::app) model_preview_unsaved_edits: bool,
    pub(in crate::app) bitmap_preview_view: BitmapPreviewViewSettings,
    pub(in crate::app) blender_path: Option<PathBuf>,
    pub(in crate::app) editing_kit_paths: HashMap<String, PathBuf>,
    pub(in crate::app) ek_folder_aliases: Vec<EkFolderAlias>,
    pub(in crate::app) custom_editing_kit_profiles: Vec<CustomEditingKitProfile>,
    pub(in crate::app) tool_commands_window_pos: Option<egui::Pos2>,
    pub(in crate::app) tool_commands_window_size: Option<Vec2>,
    pub(in crate::app) tool_commands_left_width: f32,
    pub(in crate::app) tool_commands_collapsed_categories: HashSet<String>,
    pub(in crate::app) recent_folders: Vec<PathBuf>,
    pub(in crate::app) editing_kit_favorites: Vec<EditingKitFavorites>,
    pub(in crate::app) editing_kit_recents: Vec<EditingKitRecents>,
    pub(in crate::app) browser_section_states: HashMap<String, BrowserSectionState>,
    pub(in crate::app) recents_handled_session: Option<String>,
    pub(in crate::app) custom_color_swatches: Vec<Option<ColorPaletteSwatch>>,
    pub(in crate::app) palette_last_dir: Option<PathBuf>,
    /// Editing-kit profiles and folder aliases naming a game this build does
    /// not support (a newer Baboon's, or none at all), kept as they were read
    /// so saving preferences writes them back. They are never offered as kits.
    pub(in crate::app) unusable_kit_entries: UnusableKitEntries,
    /// What the stored file held that this build doesn't read, written back
    /// as it was so running an older build after a newer one loses nothing.
    pub(in crate::app) unknown: UnknownPrefs,
}

// Copying the whole preferences -- every shortcut layout, recent folder, favourite, colour
// swatch, editing-kit profile and JSON blob beside them -- is what Settings' draft used to do
// on every frame the window was open, and what the shell throttles elsewhere to once a second.
// Under `cfg(test)` that copy is counted, so a multi-frame test can assert the frame copies
// none of it (the audit's WP02c-01). Production builds keep the derive; the impl below is the
// derive's own field-by-field clone, and the compiler is what keeps it complete.
#[cfg(test)]
thread_local! {
    static PREFS_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::app) fn prefs_clones() -> usize {
    PREFS_CLONES.with(std::cell::Cell::get)
}

#[cfg(test)]
impl Clone for GuiPrefs {
    fn clone(&self) -> Self {
        PREFS_CLONES.with(|clones| clones.set(clones.get() + 1));
        Self {
            kit_shortcut_layouts: self.kit_shortcut_layouts.clone(),
            shortcut_order: self.shortcut_order.clone(),
            shortcut_overrides: self.shortcut_overrides.clone(),
            hidden_shortcuts: self.hidden_shortcuts.clone(),
            blender_shortcut_migrated: self.blender_shortcut_migrated,
            app_shortcuts: self.app_shortcuts.clone(),
            browser_mode: self.browser_mode,
            browser_sort: self.browser_sort,
            browser_search_scope: self.browser_search_scope,
            nested_default: self.nested_default,
            show_browser_prefixes: self.show_browser_prefixes,
            folders_before_tags: self.folders_before_tags,
            double_click_to_open_tags: self.double_click_to_open_tags,
            reveal_active_tab_in_browser: self.reveal_active_tab_in_browser,
            session_restore: self.session_restore,
            update_channel: self.update_channel,
            check_updates_on_startup: self.check_updates_on_startup,
            show_block_sizes: self.show_block_sizes,
            string_list_checkboxes: self.string_list_checkboxes,
            string_list_wrap_text: self.string_list_wrap_text,
            shader_grid_classic: self.shader_grid_classic,
            angles_in_degrees: self.angles_in_degrees,
            scroll_to_cycle_dropdowns: self.scroll_to_cycle_dropdowns,
            confirm_container_overwrite: self.confirm_container_overwrite,
            confirm_runtime_poke: self.confirm_runtime_poke,
            enable_chimp: self.enable_chimp,
            chimp_output_dir: self.chimp_output_dir.clone(),
            chimp_usmap_path: self.chimp_usmap_path.clone(),
            expert_mode: self.expert_mode,
            dark_mode: self.dark_mode,
            follow_system_theme: self.follow_system_theme,
            light_theme: self.light_theme.clone(),
            dark_theme: self.dark_theme.clone(),
            ui_scale: self.ui_scale,
            scroll_speed: self.scroll_speed,
            zoom_speed: self.zoom_speed,
            model_setup_width: self.model_setup_width,
            model_preview_perspective: self.model_preview_perspective,
            model_preview_background: self.model_preview_background,
            model_preview_snapshot_scale: self.model_preview_snapshot_scale,
            model_preview_shading: self.model_preview_shading,
            model_preview_unsaved_edits: self.model_preview_unsaved_edits,
            bitmap_preview_view: self.bitmap_preview_view,
            blender_path: self.blender_path.clone(),
            editing_kit_paths: self.editing_kit_paths.clone(),
            ek_folder_aliases: self.ek_folder_aliases.clone(),
            custom_editing_kit_profiles: self.custom_editing_kit_profiles.clone(),
            tool_commands_window_pos: self.tool_commands_window_pos,
            tool_commands_window_size: self.tool_commands_window_size,
            tool_commands_left_width: self.tool_commands_left_width,
            tool_commands_collapsed_categories: self.tool_commands_collapsed_categories.clone(),
            recent_folders: self.recent_folders.clone(),
            editing_kit_favorites: self.editing_kit_favorites.clone(),
            editing_kit_recents: self.editing_kit_recents.clone(),
            browser_section_states: self.browser_section_states.clone(),
            recents_handled_session: self.recents_handled_session.clone(),
            custom_color_swatches: self.custom_color_swatches.clone(),
            palette_last_dir: self.palette_last_dir.clone(),
            unusable_kit_entries: self.unusable_kit_entries.clone(),
            unknown: self.unknown.clone(),
        }
    }
}

/// See [`GuiPrefs::unusable_kit_entries`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct UnusableKitEntries {
    pub(in crate::app) profiles: Vec<serde_json::Value>,
    pub(in crate::app) aliases: Vec<serde_json::Value>,
}

/// See [`GuiPrefs::unknown`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct UnknownPrefs {
    /// Top-level keys, such as a preference a newer build added.
    pub(in crate::app) keys: serde_json::Map<String, serde_json::Value>,
    /// Fields of each supported kit's profile, by profile id.
    pub(in crate::app) profile_fields: HashMap<String, serde_json::Map<String, serde_json::Value>>,
}

impl GuiPrefs {
    /// The theme to draw in, and the built-in shown if it cannot be: the
    /// dark slot's or the light slot's, by the appearance in use.
    pub(in crate::app) fn active_theme(
        &self,
        system_theme: Option<egui::Theme>,
    ) -> (&str, crate::app::ui_kit::themes::BuiltIn) {
        use crate::app::ui_kit::themes::BuiltIn;
        if self.effective_dark_mode(system_theme) {
            (&self.dark_theme, BuiltIn::Dark)
        } else {
            (&self.light_theme, BuiltIn::Light)
        }
    }

    pub(in crate::app) fn effective_dark_mode(&self, system_theme: Option<egui::Theme>) -> bool {
        if self.follow_system_theme {
            system_theme
                .map(|theme| theme == egui::Theme::Dark)
                .unwrap_or(self.dark_mode)
        } else {
            self.dark_mode
        }
    }
}

impl Default for GuiPrefs {
    fn default() -> Self {
        Self {
            kit_shortcut_layouts: HashMap::new(),
            shortcut_order: Vec::new(),
            shortcut_overrides: HashMap::new(),
            hidden_shortcuts: HashSet::new(),
            blender_shortcut_migrated: true,
            app_shortcuts: Vec::new(),
            browser_mode: BrowserMode::default(),
            browser_sort: BrowserSort::default(),
            browser_search_scope: BrowserSearchScope::default(),
            nested_default: NestedDefault::default(),
            show_browser_prefixes: false,
            folders_before_tags: false,
            double_click_to_open_tags: true,
            reveal_active_tab_in_browser: false,
            show_block_sizes: false,
            string_list_checkboxes: false,
            string_list_wrap_text: false,
            shader_grid_classic: false,
            angles_in_degrees: true,
            scroll_to_cycle_dropdowns: true,
            confirm_container_overwrite: true,
            confirm_runtime_poke: true,
            enable_chimp: true,
            chimp_output_dir: None,
            chimp_usmap_path: None,
            expert_mode: false,
            dark_mode: false,
            follow_system_theme: true,
            light_theme: crate::app::ui_kit::themes::BuiltIn::Light.id().to_owned(),
            dark_theme: crate::app::ui_kit::themes::BuiltIn::Dark.id().to_owned(),
            ui_scale: DEFAULT_UI_SCALE,
            scroll_speed: DEFAULT_SCROLL_SPEED,
            zoom_speed: DEFAULT_ZOOM_SPEED,
            model_setup_width: DEFAULT_MODEL_SETUP_WIDTH,
            model_preview_perspective: true,
            model_preview_unsaved_edits: false,
            model_preview_background: crate::app::model_preview::ModelPreviewBackground::Theme,
            model_preview_snapshot_scale: 1.0,
            model_preview_shading: crate::app::model_preview::ModelShading::Textured,
            bitmap_preview_view: BitmapPreviewViewSettings::default(),
            blender_path: None,
            editing_kit_paths: HashMap::new(),
            session_restore: SessionRestore::Ask,
            update_channel: UpdateChannel::default(),
            check_updates_on_startup: true,
            ek_folder_aliases: Vec::new(),
            custom_editing_kit_profiles: Vec::new(),
            tool_commands_window_pos: None,
            tool_commands_window_size: None,
            tool_commands_left_width: DEFAULT_TOOL_COMMANDS_LEFT_WIDTH,
            tool_commands_collapsed_categories: HashSet::new(),
            recent_folders: Vec::new(),
            editing_kit_favorites: Vec::new(),
            editing_kit_recents: Vec::new(),
            browser_section_states: HashMap::new(),
            recents_handled_session: None,
            custom_color_swatches: default_color_swatches(),
            palette_last_dir: None,
            unusable_kit_entries: UnusableKitEntries::default(),
            unknown: UnknownPrefs::default(),
        }
    }
}

pub(in crate::app) const DEFAULT_UI_SCALE: f32 = 1.0;
pub(in crate::app) const MIN_UI_SCALE: f32 = 0.6;
pub(in crate::app) const MAX_UI_SCALE: f32 = 1.5;

pub(in crate::app) const DEFAULT_SCROLL_SPEED: f32 = 1.0;
pub(in crate::app) const MIN_SCROLL_SPEED: f32 = 0.5;
pub(in crate::app) const MAX_SCROLL_SPEED: f32 = 4.0;

pub(in crate::app) const DEFAULT_ZOOM_SPEED: f32 = 1.0;
pub(in crate::app) const MIN_ZOOM_SPEED: f32 = 0.25;
pub(in crate::app) const MAX_ZOOM_SPEED: f32 = 4.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_kit_shortcuts_include_expected_profiles() {
        let pairs: Vec<(&str, &str)> = EDITING_KIT_SHORTCUTS
            .iter()
            .map(|shortcut| (shortcut.label, shortcut.game.as_str()))
            .collect();

        assert_eq!(
            pairs,
            vec![
                ("HCEEK", "haloce_mcc"),
                ("H2EK", "halo2_mcc"),
                ("H3EK", "halo3_mcc"),
                ("H3ODSTEK", "halo3odst_mcc"),
                ("HREK", "haloreach_mcc"),
                ("H4EK", "halo4_mcc"),
                ("H2AMPEK", "halo2amp_mcc"),
                ("Campaign Evolved", "haloce_evolved"),
            ]
        );
    }

    #[test]
    fn update_channel_round_trips_through_its_stored_string() {
        for channel in UpdateChannel::ALL {
            assert_eq!(UpdateChannel::from_str(channel.as_str()), Some(channel));
        }
        assert_eq!(UpdateChannel::from_str("nightly"), None);
        assert_eq!(UpdateChannel::default(), UpdateChannel::Stable);
    }
}

pub(in crate::app) const DEFAULT_TOOL_COMMANDS_WINDOW_SIZE: Vec2 = Vec2::new(800.0, 600.0);
pub(in crate::app) const MIN_TOOL_COMMANDS_WINDOW_SIZE: Vec2 = Vec2::new(600.0, 400.0);
pub(in crate::app) const DEFAULT_TOOL_COMMANDS_LEFT_WIDTH: f32 = 280.0;
pub(in crate::app) const MIN_TOOL_COMMANDS_LEFT_WIDTH: f32 = 200.0;
pub(in crate::app) const MAX_RECENT_FOLDERS: usize = 10;
/// How many recently closed tags each kit remembers.
pub(in crate::app) const MAX_RECENT_CLOSED_TAGS: usize = 5;
pub(in crate::app) const CUSTOM_COLOR_SWATCH_COUNT: usize = 64;
pub(in crate::app) const LEGACY_CUSTOM_COLOR_SWATCH_COUNT: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct ColorPaletteSwatch {
    pub(in crate::app) rgba: [u8; 4],
    pub(in crate::app) name: Option<String>,
}

impl ColorPaletteSwatch {
    pub(in crate::app) fn unnamed(rgba: [u8; 4]) -> Self {
        Self { rgba, name: None }
    }

    /// A colour written `#RRGGBBAA`, as prefs.json and Baboon palette files
    /// store swatches; the `#` is optional and surrounding spaces are ignored.
    pub(in crate::app) fn parse_rgba_hex(text: &str) -> Option<[u8; 4]> {
        crate::app::editor::parse_hex_channels(text)
    }

    /// This swatch's colour as `#RRGGBBAA`, the form [`Self::parse_rgba_hex`] reads.
    pub(in crate::app) fn rgba_hex(&self) -> String {
        let [r, g, b, a] = self.rgba;
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }

    pub(in crate::app) fn named(rgba: [u8; 4], name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            rgba,
            name: (!name.trim().is_empty()).then(|| name.trim().to_owned()),
        }
    }
}
