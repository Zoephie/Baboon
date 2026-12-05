//! Opening an editing kit from a built-in shortcut, a custom profile or the
//! command line, and finding or asking for the kit's folder.

use super::*;
use super::loading::spawn_source_load;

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

impl Baboon {
    /// Open the built-in kit for `shortcut`'s game. Returns false when nothing
    /// was asked to load: the kit is not set up, or its folder failed
    /// validation, and Settings was opened to ask for it instead.
    pub(in crate::app) fn load_editing_kit_shortcut(
        &mut self,
        shortcut: EditingKitShortcut,
        ctx: egui::Context,
    ) -> bool {
        let Some(path) = self.model.prefs.editing_kit_paths.get(shortcut.game.as_str()).cloned() else {
            if let Some(profile) = self
                .model.prefs
                .custom_editing_kit_profiles
                .iter()
                .find(|profile| profile.game == shortcut.game.as_str())
                .cloned()
            {
                return self.load_custom_editing_kit_profile(profile, ctx);
            }
            self.prompt_for_editing_kit_path(
                shortcut,
                format!("Set the {} path in Settings first", shortcut.label()),
            );
            return false;
        };
        let status = self
            .kit_tools.editing_kit_validation
            .refresh_builtin(shortcut, Some(&path));
        let Some(layout) = status.layout().cloned() else {
            self.prompt_for_editing_kit_path(shortcut, status.message());
            return false;
        };
        if shortcut.game.is_campaign_evolved() {
            self.begin_load_folder_path(path, ctx);
        } else {
            self.begin_load_editing_kit_layout(
                layout,
                shortcut.game,
                shortcut.game.display_name().to_owned(),
                None,
                false,
                &ctx,
            );
        }
        true
    }

    pub(in crate::app) fn begin_command_line_launch(
        &mut self,
        launch: CommandLineLaunch,
        ctx: egui::Context,
    ) {
        let Some(shortcut) = EDITING_KIT_SHORTCUTS
            .iter()
            .copied()
            .find(|shortcut| shortcut.game == launch.game)
        else {
            self.model.warning(format!(
                "Command line: {} is not a supported MCC editing kit",
                launch.kit_label
            ));
            return;
        };
        // Several kits of one game can share a root, each with its own tags
        // folder; the one holding the first tag named is the one meant.
        let profiles = &self.model.prefs.custom_editing_kit_profiles;
        let first_absolute = launch.tag_paths.iter().find(|path| path.is_absolute());
        let profile = first_absolute
            .and_then(|tag| {
                let tag = canonical_or_clean(tag);
                profiles.iter().find(|profile| {
                    profile.game == shortcut.game.as_str() && tag.starts_with(profile_tags_folder_checked(profile))
                })
            })
            .or_else(|| {
                profiles
                    .iter()
                    .find(|profile| profile.game == shortcut.game.as_str())
            })
            .cloned();
        if let Some(profile) = profile
            .as_ref()
            .filter(|profile| profile.has_chosen_folders())
            .cloned()
        {
            self.model.kits[self.model.active].restore.pending_launch_tags = Some(launch.tag_paths);
            if !self.load_custom_editing_kit_profile(profile, ctx) {
                self.model.kits[self.model.active].restore.pending_launch_tags = None;
                self.model.info(format!("Command line: {}", self.model.status));
            }
            return;
        }
        let from_profile = profile.is_some();
        let Some(path) = profile
            .map(|profile| profile.root)
            .or_else(|| self.model.prefs.editing_kit_paths.get(shortcut.game.as_str()).cloned())
        else {
            self.model.warning(format!(
                "Command line: set the {} path in Settings before launching tags",
                launch.kit_label
            ));
            return;
        };
        // A profile's root is the profile's, not the built-in kit's: cached as
        // the built-in's status, it listed a built-in kit in the menu with no
        // path configured, and drawing the menu panicked.
        let status = if from_profile {
            validate_builtin_editing_kit(shortcut, Some(&path))
        } else {
            self.kit_tools
                .editing_kit_validation
                .refresh_builtin(shortcut, Some(&path))
        };
        let Some(layout) = status.layout().cloned() else {
            self.model.info(format!("Command line: {}", status.message()));
            return;
        };
        self.model.kits[self.model.active].restore.pending_launch_tags = Some(launch.tag_paths);
        self.begin_load_editing_kit_layout(
            layout,
            shortcut.game,
            shortcut.game.display_name().to_owned(),
            None,
            false,
            &ctx,
        );
    }

    /// Open the tags the command line named, in kit `kit_index`, once its
    /// source has loaded.
    pub(in crate::app) fn finish_pending_command_line_launch(&mut self, kit_index: usize, ctx: &egui::Context) {
        let Some(requested) = self.model.kits[kit_index].restore.pending_launch_tags.take() else {
            return;
        };
        // Command-line startup deliberately remains popup-free. Indexing still
        // runs in the background and remains visible in the status bar.
        self.dialogs.close::<IndexingNotice>();
        let Some(source) = self.model.kits[kit_index].source.as_ref() else {
            self.model.warning("Command line: the editing-kit source did not load");
            return;
        };
        let Some(root) = source.source.loose_root().map(Path::to_path_buf) else {
            self.model.warning("Command line: the selected source is not a loose editing kit");
            return;
        };
        let names = source.names.clone();
        let resolved = match resolve_launch_tag_entries(&root, &requested, &names) {
            Ok(resolved) => resolved,
            Err(error) => {
                self.model.error(format!("Command line: {error}"));
                return;
            }
        };
        let errors = resolved.errors;
        let entries = resolved.entries;
        let folder_seeds = self.model.kits[kit_index].folder_seeds();
        if let Some(source) = self.model.kits[kit_index].source.as_mut() {
            let mut seen = HashSet::new();
            let missing: Vec<TagEntry> = entries
                .iter()
                .filter(|entry| source.entry_for_key(&entry.key).is_none() && seen.insert(entry.key.as_str()))
                .cloned()
                .collect();
            source.upsert_entries(missing, &folder_seeds);
        }
        for entry in &entries {
            self.select_entry_in(kit_index, entry.key.clone(), &ctx.clone());
        }
        self.model.set_status(match (entries.len(), errors.len()) {
            (opened, 0) => Status::info(format!("Opened {opened} command-line tag(s)")),
            (opened, skipped) => Status::warning(format!(
                "Opened {opened} command-line tag(s); skipped {skipped}: {}",
                errors.join("; ")
            )),
        });
    }

    pub(in crate::app) fn load_custom_editing_kit_profile(
        &mut self,
        profile: CustomEditingKitProfile,
        ctx: egui::Context,
    ) -> bool {
        let layout = match self.kit_tools.editing_kit_validation.refresh_custom(&profile) {
            Ok(layout) => layout,
            Err(error) => {
                self.model.error(format!("{} is unavailable: {error}", profile.name));
                return false;
            }
        };
        if profile.is_campaign_evolved() {
            self.begin_load_folder_path(profile.root.clone(), ctx);
            // A load refused before it started released the workspace it had
            // reserved; the profile written there would label whatever loads
            // into it next, so it goes only on a kit reserved or loaded.
            let kit = &mut self.model.kits[self.model.active];
            if !kit.can_accept_source_load() {
                kit.profile = Some(EditingKitProfileIdentity {
                    id: profile.id,
                    name: profile.name,
                });
            }
            return true;
        }
        let chosen_folders = profile.has_chosen_folders();
        // Profiles keep the game id they were saved with; one this build does
        // not know has no definitions to load against.
        let Some(game) = GameId::from_id(&profile.game) else {
            self.model.warning(format!(
                "{} is for a game this version of Baboon does not know ({})",
                profile.name, profile.game
            ));
            return true;
        };
        self.begin_load_editing_kit_layout(
            layout,
            game,
            profile.name.clone(),
            Some(EditingKitProfileIdentity {
                id: profile.id,
                name: profile.name,
            }),
            chosen_folders,
            &ctx,
        );
        true
    }

    /// Load a kit from its validated layout. `chosen_folders` is a profile
    /// that names its own tags or data folder: the loaded source then carries
    /// exactly this layout, rather than working out its root and data folder
    /// from its tags folder, and the kit is identified by its tags folder,
    /// since its root may be shared with other kits.
    pub(in crate::app) fn begin_load_editing_kit_layout(
        &mut self,
        layout: EditingKitLayout,
        game: GameId,
        label: String,
        profile: Option<EditingKitProfileIdentity>,
        chosen_folders: bool,
        ctx: &egui::Context,
    ) {
        let chosen_layout = chosen_folders.then(|| KitLayout {
            root: layout.root.clone(),
            tags: layout.tags.clone(),
            data: layout
                .data
                .clone()
                .unwrap_or_else(|| layout.root.join("data")),
        });
        // What the kit is remembered and matched by: its root, unless other
        // kits may share that root, when it is its tags folder.
        let identity_path = if chosen_folders {
            layout.tags.clone()
        } else {
            layout.root.clone()
        };
        if let Some(profile_identity) = profile.as_ref() {
            if let Some(index) = self.model.kits.iter().position(|kit| {
                kit.profile.as_ref().map(|open| open.id.as_str())
                    == Some(profile_identity.id.as_str())
            }) {
                self.focus_kit(index);
                self.model.info(format!("Switched to {}", label));
                return;
            }
            // A kit already open on this profile's tags folder (opened as a
            // folder) becomes this profile's. Matched on the tags folder, not
            // the root: kits sharing a root are different kits. Whichever
            // folder was picked to open it (the root or the tags folder
            // itself) does not matter.
            if !chosen_folders
                && let Some(index) = self.model.kits.iter().position(|kit| {
                    kit.source
                            .as_ref()
                            .and_then(LoadedSourceData::kit_layout)
                            .is_some_and(|open| same_recent_path(&open.tags, &layout.tags))
                        && kit
                            .source
                            .as_ref()
                            .and_then(|source| source.game)
                            == Some(game)
                })
            {
                self.focus_kit(index);
                self.model.kits[index].profile = Some(profile_identity.clone());
                self.model.info(format!("Switched to {}", label));
                return;
            }
            if !self.model.kits[self.model.active].can_accept_source_load() {
                self.add_kit();
            }
            self.model.kits[self.model.active].requested_path = Some(identity_path.clone());
        } else if self.open_kit_for(&layout.root) {
            self.model.info(format!("Switched to {}", label));
            return;
        }
        self.model.kits[self.model.active].profile = profile;
        self.model.kits[self.model.active].loading_label = Some(label.clone());
        let (tx, kit, names) = self.source_load_parts();
        let definitions_root = locate_definitions_root();
        let tags_root = layout.tags;
        let recent_path = identity_path;
        self.model.info(format!("Indexing {} as {game}", tags_root.display()));
        spawn_source_load(&tx, ctx, kit, Some(recent_path), move || {
            load_editing_kit_layout(tags_root, label, game, &names, &definitions_root)
                .map(|mut source| {
                    source.chosen_kit_layout = chosen_layout;
                    source
                })
                .map_err(|error| error.to_string())
        });
    }

    pub(in crate::app) fn choose_editing_kit_path(&mut self, shortcut: EditingKitShortcut) {
        let title = if shortcut.game.is_campaign_evolved() {
            "Select Campaign Evolved Install or Paks Folder".to_owned()
        } else {
            format!("Select {} Editing Kit Folder", shortcut.label())
        };
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(path) = self.model.prefs.editing_kit_paths.get(shortcut.game.as_str()) {
            if path.is_dir() {
                dialog = dialog.set_directory(path);
            } else if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
                dialog = dialog.set_directory(parent);
            }
        }
        if let Some(path) = dialog.pick_folder() {
            self.model.prefs
                .editing_kit_paths
                .insert(shortcut.game.as_str().to_owned(), path.clone());
            self.kit_tools.editing_kit_path_inputs
                .insert(shortcut.game.as_str().to_owned(), path.display().to_string());
            self.model.info(format!("{} path set to {}", shortcut.label(), path.display()));
            self.refresh_builtin_editing_kit_validation(shortcut);
        }
    }

    pub(in crate::app) fn auto_detect_editing_kit_paths(&mut self) {
        let detected = detect_editing_kit_paths();
        let previous = self.model.prefs.custom_editing_kit_profiles.clone();
        let added = add_standard_editing_kit_profiles(
            &mut self.model.prefs.custom_editing_kit_profiles,
            &detected,
        );
        if added > 0 {
            let first_run_complete = self.dialogs.get::<FirstRunWizardState>().is_none();
            if let Err(error) = self.write_prefs(first_run_complete) {
                self.model.prefs.custom_editing_kit_profiles = previous;
                self.model.error(error);
                return;
            }
        }
        self.refresh_editing_kit_validation();
        // Show what was found (or saved by an earlier run) in the path boxes.
        crate::app::kits::detect::fill_blank_editing_kit_inputs(
            &mut self.kit_tools.editing_kit_path_inputs,
            &self.model.prefs,
        );
        self.model.info(if added == 0 {
            "No new editing kit paths detected".to_owned()
        } else {
            format!("Detected {added} editing kit path(s)")
        });
    }

    pub(in crate::app) fn prompt_for_editing_kit_path(&mut self, shortcut: EditingKitShortcut, status: String) {
        self.open_settings(Some(SettingsTab::EditingKits));
        self.kit_tools.editing_kit_path_inputs
            .entry(shortcut.game.as_str().to_owned())
            .or_default();
        self.model.info(status);
    }
}
