//! What the menus, the toolbar and shortcuts can ask the application to do.
//!
//! One list of actions with one handler, so a menu item, a toolbar button and
//! a keyboard shortcut that do the same thing are the same value: the
//! shortcut table ([`SHORTCUTS`]) sends the action its menu item sends. Each
//! runs the operation it names as it ran when clicked; ones that
//! must see an edit the click committed first go through
//! [`AppAction::Defer`].

use super::*;
use super::recents::RecentAction;

/// A shortcut's modifiers and key, and the action it makes.
pub(in crate::app) type AppShortcutKey = (egui::Modifiers, egui::Key, fn() -> AppAction);

/// The keyboard shortcuts: each sends the action its menu item sends, so a
/// key does exactly what the menu does. `COMMAND` is Ctrl on Windows and Linux
/// and Cmd on macOS, where Ctrl alone used to be all that worked. Checked in order, the first match
/// consuming the key. egui matches modifiers logically — Ctrl+Shift+Z matches
/// a plain Ctrl+Z pattern — so Ctrl+Shift+Z has to come first; checked the
/// other way round it was an undo.
pub(in crate::app) const SHORTCUTS: &[AppShortcutKey] = &[
    // Before Cmd+N, which egui would otherwise match with Shift held.
    (egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::N, || AppAction::NewWindow),
    (egui::Modifiers::COMMAND, egui::Key::N, || AppAction::NewTag),
    // macOS's standard app menu claims Cmd+H (Hide) before the window sees
    // the key, so Replace there is also Cmd+Option+F, the usual Mac binding.
    // Listed before Cmd+F, which egui would otherwise match with Option held.
    #[cfg(target_os = "macos")]
    (egui::Modifiers::COMMAND.plus(egui::Modifiers::ALT), egui::Key::F, || AppAction::OpenReplace),
    (egui::Modifiers::COMMAND, egui::Key::F, || AppAction::OpenFind),
    (egui::Modifiers::COMMAND, egui::Key::H, || AppAction::OpenReplace),
    (egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::S, || {
        AppAction::Defer(DeferredFileAction::SaveCurrentTagAs)
    }),
    (egui::Modifiers::COMMAND, egui::Key::S, || {
        AppAction::Defer(DeferredFileAction::SaveCurrentTag)
    }),
    (egui::Modifiers::COMMAND, egui::Key::P, || {
        AppAction::Defer(DeferredFileAction::PokeCurrentTag)
    }),
    // Deferred like the File menu's Close Current Tag: the close runs after
    // the editor renders, so an edit still focused in a field is committed
    // before the dirty check decides whether to prompt.
    (egui::Modifiers::COMMAND, egui::Key::W, || {
        AppAction::Defer(DeferredFileAction::CloseCurrentTab)
    }),
    (
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
        egui::Key::Z,
        || AppAction::Redo,
    ),
    (egui::Modifiers::COMMAND, egui::Key::Z, || AppAction::Undo),
    (egui::Modifiers::COMMAND, egui::Key::Y, || AppAction::Redo),
];

/// The actions this frame's key presses ask for, each press consumed.
///
/// While a text box has the keyboard, its own undo and redo keys are left to
/// it. Taken here first, Ctrl+Z in the Find query, a Settings box or a rename
/// field undid the selected tag's last committed edit -- often a field not even
/// on screen -- and the typing itself was never undone, since egui's text undo
/// never saw the key.
pub(in crate::app) fn pressed_shortcuts(ctx: &egui::Context) -> Vec<AppAction> {
    let typing = ctx.egui_wants_keyboard_input();
    // A scenario viewport flying (Ctrl is Sapien's ×10 boost) keeps
    // Ctrl+W/S/A/D/E/R/Q/F until its movement keys are let go: on Windows
    // and Linux they would close the tab or save it.
    let held = ctx.input(|input| input.modifiers);
    SHORTCUTS
        .iter()
        .filter(|(modifiers, key, _)| !(typing && is_text_undo_key(*modifiers, *key)))
        .filter(|(_, key, _)| !crate::app::model_preview::next::host::input::claims_shortcut(ctx, held, *key))
        .filter(|(modifiers, key, _)| {
            ctx.input_mut(|input| {
                // egui ignores an extra Alt when matching, but on Windows AltGr
                // arrives as Ctrl+Alt: on layouts that type letters with it
                // (Polish AltGr+Z is ż, AltGr+S is ś) typing that letter would
                // undo or save the tag. A press with Alt the pattern lacks is
                // left to the text it types.
                if !modifiers.alt && alt_press_of(input, *key) {
                    return false;
                }
                input.consume_key(*modifiers, *key)
            })
        })
        .map(|(_, _, action)| action())
        .collect()
}

/// Whether this frame holds a press of `key` with Alt down.
fn alt_press_of(input: &egui::InputState, key: egui::Key) -> bool {
    input.events.iter().any(|event| {
        matches!(
            event,
            egui::Event::Key { key: event_key, pressed: true, modifiers, .. }
                if *event_key == key && modifiers.alt
        )
    })
}

/// The keys a text box answers with its own undo and redo.
fn is_text_undo_key(modifiers: egui::Modifiers, key: egui::Key) -> bool {
    modifiers.command && matches!(key, egui::Key::Z | egui::Key::Y)
}

/// An application-level action, carried out once the frame's drawing is over.
pub(in crate::app) enum AppAction {
    /// Make `kit`'s workspace the active one, for the actions sent after it.
    FocusKit(KitId),
    /// Window › New Window.
    NewWindow,
    /// A kit's workspace tab closed in `window`: there only, while another
    /// window shows the kit; else the kit itself.
    CloseKitIn { kit: KitId, window: WindowId },
    /// Bring the window to the front, as the one actions land on.
    FocusWindow(WindowId),
    /// Move the tab at `key` in `kit` to the window `to`, or a new one.
    MoveTabToWindow { kit: KitId, key: String, to: Option<WindowId> },
    /// The tab at `key` in `kit` was dragged out of window `from` and released
    /// at `at` on screen (in points), outside it.
    DropTabOutside { kit: KitId, key: String, from: WindowId, at: Option<egui::Pos2> },
    /// `kit`'s workspace tab was dragged out of window `from` and released at
    /// `at` on screen, outside it.
    DropKitOutside { kit: KitId, from: WindowId, at: Option<egui::Pos2> },
    ShowHome { group: egui_tiles::TileId },
    /// Run a file action on the next frame, once any edit that was focused
    /// when the menu took focus has been committed.
    Defer(DeferredFileAction),
    NewTag,
    /// Open Find, or select its query again if it is open.
    OpenFind,
    OpenReplace,
    /// Import a tag or folder: into the containers for a container source, or
    /// converted from another game's kit for a loose one.
    ImportTags,
    /// File > Port Tags...: this game's tags from another kit or a download.
    PortTags,
    LoadTag,
    LoadFolder,
    LoadMonolithic,
    LoadContainer,
    OpenProject,
    OpenTagsFolder,
    OpenDataFolder,
    OpenDeletedTagsFolder,
    Recent(RecentAction),
    UndoLastPoke,
    ReviewChanges,
    Undo,
    Redo,
    /// Return the tag at `key` in `kit` to the way its source has it.
    DiscardChanges { kit: KitId, key: String },
    /// Show the tag at `key` in `kit`'s browser.
    RevealInBrowser { kit: KitId, key: String },
    /// Close tabs or a kit, through the unsaved-changes prompt when anything
    /// it closes is modified.
    Close(PendingCloseAction),
    /// Ask before clearing every unsaved modification in `kit`.
    ConfirmClearModifications {
        kit: KitId,
        stashed: Vec<String>,
        unsaved: usize,
    },
    /// Open Settings, on `tab` if given.
    OpenSettings(Option<SettingsTab>),
    OpenToolCommands,
    FindReferences(String),
    ExploreReferences(String),
    /// Open Compare Tags on the tag at `key` in `kit`.
    CompareTags { kit: KitId, key: String },
    FixDependencies,
    OpenFieldValueSearch,
    OpenKeywordManager,
    FindUnreferencedTags,
    ListMapIds,
    ListSoundsByClass,
    ListUncompressedSounds,
    BuildReferenceIndex,
    /// Rescan the active loose folder from disk, dropping the cached index.
    RegenerateTagIndex,
    RefreshTagBrowser,
    ToggleTerminal,
    CheckForUpdates,
    LoadEditingKit(CustomEditingKitProfile),
    LaunchAppShortcut(usize),
    LaunchShortcutApp(crate::app::shell::shortcuts::AppShortcut),
    LaunchTagTest,
    LaunchSapien,
    OpenBitmapLibrary,
    OpenModelLibrary,
    OpenBlamPane,
    /// Reopen these kits of the last session.
    RestoreSession(Vec<RestoreKit>),
}

impl Baboon {
    /// Open Port Tags, unless it is already open for the active kit: then
    /// the open window is kept, with its source, the destination the user
    /// typed and anything staged. One still converting is never replaced,
    /// whichever kit it belongs to, since its result would be dropped.
    fn open_port_tags_unless_open(&mut self) {
        if let Some(open) = self.dialogs.get::<crate::app::import::TagImportDialog>() {
            if open.running || open.progress.is_some() {
                self.model.warning("Port Tags is still working; wait for it to finish");
                return;
            }
            if open.kit == self.model.active_kit_id() {
                return;
            }
        }
        self.open_port_tags_dialog(None);
    }

    /// Open Find, or Replace with `replace`, on what is focused. The one way
    /// both the shortcut and the menu open it: the context is read first, so
    /// Replace's default scope sees the string rows selected now. The
    /// shortcut once set the mode first, against the previous context, and
    /// Ctrl+H lost the "Selected rows" default.
    pub(in crate::app) fn open_find_with_mode(&mut self, replace: bool, ctx: &egui::Context) {
        self.open_find_in_context(ctx);
        self.set_find_mode(replace, ctx);
    }

    pub(in crate::app) fn apply_app_action(&mut self, action: AppAction, ctx: &egui::Context) {
        let active = self.model.active;
        match action {
            AppAction::FocusKit(kit) => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                }
            }
            AppAction::ShowHome { group } => {
                if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) = self.windows.active().kit_tree.tiles.get(group)
                    && let Some(egui_tiles::Tile::Pane(kit)) = tabs.active.and_then(|id| self.windows.active().kit_tree.tiles.get(id))
                    && let Some(index) = self.model.kit_index(*kit)
                {
                    self.focus_kit(index);
                }
                self.shell.home_groups.insert(group);
                self.shell.home_open = true;
                self.clear_browser_selection(ctx);
                surrender_keyboard_focus(ctx);
                ctx.request_repaint();
            }
            AppAction::Defer(action) => self.defer_file_action(action, ctx),
            AppAction::NewWindow => {
                self.open_new_window();
            }
            AppAction::CloseKitIn { kit, window } => {
                let elsewhere = self.windows.iter().any(|open| open.id != window && open.shows(kit));
                let action = if elsewhere {
                    let keys = self.window_tabs(window).into_iter()
                        .find(|(tabs_kit, _)| *tabs_kit == kit)
                        .map(|(_, keys)| keys)
                        .unwrap_or_default();
                    PendingCloseAction::KitInWindow { kit, window, keys }
                } else {
                    PendingCloseAction::Kit(kit)
                };
                self.request_close_action(action, ctx);
            }
            AppAction::FocusWindow(window) => {
                if let Some(viewport) = self.windows.get(window).map(|open| open.viewport) {
                    self.activate_window(window);
                    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
                }
            }
            AppAction::MoveTabToWindow { kit, key, to } => self.move_tab_to_window(kit, &key, to),
            AppAction::DropTabOutside { kit, key, from, at } => self.drop_tab_outside(kit, &key, from, at),
            AppAction::DropKitOutside { kit, from, at } => self.drop_kit_outside(kit, from, at),
            AppAction::NewTag => {
                // An open New Tag window is kept, with what was typed in it
                // and the kit it was opened for, rather than replaced.
                if !self.model.editing_kit_is_read_only(active)
                    && self.dialogs.get::<crate::app::tag_ops::NewTagDialog>().is_none()
                {
                    self.open_new_tag_dialog();
                }
            }
            AppAction::OpenFind => self.open_find_with_mode(false, ctx),
            AppAction::OpenReplace => self.open_find_with_mode(true, ctx),
            AppAction::PortTags => self.open_port_tags_unless_open(),
            AppAction::ImportTags => {
                if self.model.current_source_is_container() {
                    self.begin_import_tag(None);
                } else {
                    self.open_port_tags_unless_open();
                }
            }
            AppAction::LoadTag => self.begin_load_single(&ctx.clone()),
            AppAction::LoadFolder => self.begin_load_folder(ctx.clone()),
            AppAction::LoadMonolithic => self.begin_load_monolithic(&ctx.clone()),
            AppAction::LoadContainer => self.begin_load_iostore_container(&ctx.clone()),
            AppAction::OpenProject => self.begin_open_campaign_project(ctx.clone()),
            AppAction::OpenTagsFolder => self.open_loaded_tags_folder(),
            AppAction::OpenDataFolder => self.open_loaded_data_folder(),
            AppAction::OpenDeletedTagsFolder => self.open_deleted_tags_folder(),
            AppAction::Recent(action) => self.apply_recent_action(action, ctx),
            AppAction::UndoLastPoke => self.begin_undo_last_poke(&ctx.clone()),
            AppAction::ReviewChanges => self.review_changes(),
            AppAction::Undo => self.undo_current_tag(),
            AppAction::Redo => self.redo_current_tag(),
            AppAction::RevealInBrowser { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                    self.reveal_in_browser(&key);
                }
            }
            AppAction::Close(action) => self.request_close_action(action, ctx),
            AppAction::DiscardChanges { kit, key } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.discard_tag_changes(index, &key, ctx);
                }
            }
            AppAction::ConfirmClearModifications { kit, stashed, unsaved } => {
                self.dialogs.open(ClearStashConfirm { kit, stashed, unsaved });
            }
            AppAction::OpenSettings(tab) => self.open_settings(tab),
            AppAction::OpenToolCommands => {
                if self.dialogs.get::<ToolCommandsUiState>().is_none() {
                    self.dialogs.open(ToolCommandsUiState::default());
                }
            }
            AppAction::FindReferences(key) => self.show_references_for(&key),
            AppAction::ExploreReferences(key) => self.open_content_explorer(&key),
            AppAction::CompareTags { kit, key } => {
                self.dialogs.open(TagDiffState::new(kit, key, TagCompareSource::OpenTag));
            }
            AppAction::FixDependencies => self.fix_current_tag_dependencies(),
            AppAction::OpenFieldValueSearch => {
                if self.dialogs.get::<FieldValueSearchWindow>().is_none() {
                    self.dialogs.open(FieldValueSearchWindow::default());
                }
            }
            AppAction::OpenKeywordManager => {
                // Reopening replaced the open manager, and a rename or new
                // keyword half typed in it.
                if self.dialogs.get::<KeywordManager>().is_none() {
                    self.dialogs.open(KeywordManager::new());
                }
            }
            AppAction::FindUnreferencedTags => self.show_unreferenced_tags(),
            AppAction::ListMapIds => self.show_map_ids(ctx),
            AppAction::ListSoundsByClass => self.show_sounds_by_class(ctx),
            AppAction::ListUncompressedSounds => self.show_uncompressed_sounds(ctx),
            AppAction::BuildReferenceIndex => self.begin_build_reverse_dependencies(&ctx.clone(), true),
            AppAction::RegenerateTagIndex => {
                // Clear cached entries so the scan runs fresh.
                if let Some(source) = self.source_mut() {
                    source.all_entries.clear();
                    source.group_tree = crate::core::source::build_group_tree(&[]);
                    source.reverse_dependencies = None;
                }
                self.model.kits[active].field_index.invalidate();
                self.begin_scan_all_entries_with_label(&ctx.clone(), "Rebuilding index...");
            }
            AppAction::RefreshTagBrowser => self.refresh_tag_browser(&ctx.clone()),
            AppAction::ToggleTerminal => {
                let terminal = &mut self.views[self.model.kits[active].id].terminal;
                terminal.open = !terminal.open;
                self.remember_terminal_open_for_game();
            }
            AppAction::CheckForUpdates => self.begin_check_for_updates(&ctx.clone(), false),
            AppAction::LoadEditingKit(profile) => {
                self.load_custom_editing_kit_profile(profile, ctx.clone());
            }
            AppAction::LaunchAppShortcut(index) => {
                if let Some(shortcut) = self.model.prefs.app_shortcuts.get(index).cloned() {
                    self.launch_shortcut_app(&shortcut.name, &shortcut.path);
                }
            }
            AppAction::LaunchShortcutApp(app) => {
                self.launch_shortcut_app(&app.name, &app.path);
            }
            AppAction::LaunchTagTest => self.launch_tag_test(),
            AppAction::LaunchSapien => self.launch_sapien(),
            AppAction::OpenBitmapLibrary => self.open_bitmap_library(),
            AppAction::OpenModelLibrary => self.open_model_library(),
            AppAction::RestoreSession(kits) => self.begin_last_session_restore(kits, &ctx.clone()),
            AppAction::OpenBlamPane => {
                // Re-detect on every open: the data folder may have changed
                // since the pane was last shown.
                self.views[self.model.kits[active].id].blam.scanned_path = None;
                self.kit_and_view(active).open_tag_pane(BLAM_KEY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What one frame with `key` pressed under `modifiers` asks for.
    fn pressed(modifiers: egui::Modifiers, key: egui::Key) -> Vec<AppAction> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let mut actions = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, input, |ui| actions = pressed_shortcuts(ui.ctx()));
        actions
    }

    /// AltGr arrives as Ctrl+Alt on Windows, and egui ignores the extra Alt:
    /// AltGr+Z (ż on a Polish layout) used to undo the tag's last edit.
    #[test]
    fn an_altgr_letter_is_not_a_shortcut() {
        let altgr = egui::Modifiers::CTRL
            .plus(egui::Modifiers::COMMAND)
            .plus(egui::Modifiers::ALT);
        assert!(pressed(altgr, egui::Key::Z).is_empty());
        assert!(pressed(altgr, egui::Key::S).is_empty());
        assert!(pressed(altgr.plus(egui::Modifiers::SHIFT), egui::Key::Z).is_empty());
    }

    /// Ctrl+Shift+Z redoes. egui matches a Ctrl+Z pattern against it too, and
    /// when undo was checked first that is what it did.
    #[test]
    fn ctrl_shift_z_redoes_and_ctrl_z_undoes() {
        // As Windows reports Ctrl: `command` set with it.
        let ctrl = egui::Modifiers::CTRL.plus(egui::Modifiers::COMMAND);
        let redo = pressed(ctrl.plus(egui::Modifiers::SHIFT), egui::Key::Z);
        assert!(matches!(redo.as_slice(), [AppAction::Redo]));
        assert!(matches!(
            pressed(ctrl, egui::Key::Z).as_slice(),
            [AppAction::Undo]
        ));
        assert!(matches!(
            pressed(ctrl, egui::Key::Y).as_slice(),
            [AppAction::Redo]
        ));
    }

    /// A key the table does not list asks for nothing.
    #[test]
    fn an_unlisted_key_asks_for_nothing() {
        assert!(pressed(egui::Modifiers::COMMAND, egui::Key::Q).is_empty());
    }

    #[test]
    fn ctrl_n_creates_a_tag_and_plain_n_does_nothing() {
        let ctrl = egui::Modifiers::CTRL.plus(egui::Modifiers::COMMAND);
        assert!(matches!(pressed(ctrl, egui::Key::N).as_slice(), [AppAction::NewTag]));
        assert!(pressed(egui::Modifiers::NONE, egui::Key::N).is_empty());
    }

    /// Cmd+S saves on macOS, which reports Cmd as `mac_cmd` with `command`;
    /// the shortcuts used to want Ctrl, so none of them worked there.
    #[test]
    fn cmd_works_on_macos() {
        let cmd = egui::Modifiers::MAC_CMD.plus(egui::Modifiers::COMMAND);
        assert!(matches!(
            pressed(cmd, egui::Key::S).as_slice(),
            [AppAction::Defer(DeferredFileAction::SaveCurrentTag)]
        ));
        assert!(matches!(pressed(cmd, egui::Key::Z).as_slice(), [AppAction::Undo]));
    }

    /// Choosing Manage Keywords while it is open keeps the open window (and
    /// whatever is half typed in it) rather than replacing it with a new one.
    #[test]
    fn reopening_the_keyword_manager_keeps_the_open_one() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.apply_app_action(AppAction::OpenKeywordManager, &ctx);
        let first = std::ptr::from_ref(app.dialogs.get::<KeywordManager>().expect("opened"));
        app.apply_app_action(AppAction::OpenKeywordManager, &ctx);
        let second = std::ptr::from_ref(app.dialogs.get::<KeywordManager>().expect("still open"));
        assert!(std::ptr::eq(first, second), "the open manager was replaced");
    }

    /// File > New Tag (or Ctrl+N) while New Tag is open keeps the path typed
    /// in it.
    #[test]
    fn reopening_new_tag_keeps_the_typed_path() {
        use crate::app::tag_ops::NewTagDialog;
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.apply_app_action(AppAction::NewTag, &ctx);
        app.dialogs.get_mut::<NewTagDialog>().expect("opened").rel_path = r"objects\typed".to_owned();
        app.apply_app_action(AppAction::NewTag, &ctx);
        assert_eq!(app.dialogs.get::<NewTagDialog>().expect("still open").rel_path, r"objects\typed");
    }

    /// On macOS Replace has a chord the system's app menu doesn't own: Cmd+H
    /// hides the app before Baboon sees it. Cmd+F still opens Find.
    #[cfg(target_os = "macos")]
    #[test]
    fn replace_has_a_macos_chord_the_system_does_not_take() {
        let cmd = egui::Modifiers::MAC_CMD.plus(egui::Modifiers::COMMAND);
        assert!(matches!(
            pressed(cmd.plus(egui::Modifiers::ALT), egui::Key::F).as_slice(),
            [AppAction::OpenReplace]
        ));
        assert!(matches!(pressed(cmd, egui::Key::F).as_slice(), [AppAction::OpenFind]));
    }

    #[test]
    fn save_as_shortcut_takes_precedence_over_save() {
        for command in [egui::Modifiers::CTRL, egui::Modifiers::MAC_CMD] {
            let command = command.plus(egui::Modifiers::COMMAND);
            assert!(matches!(pressed(command.plus(egui::Modifiers::SHIFT), egui::Key::S).as_slice(),
                [AppAction::Defer(DeferredFileAction::SaveCurrentTagAs)]));
            assert!(matches!(pressed(command, egui::Key::S).as_slice(),
                [AppAction::Defer(DeferredFileAction::SaveCurrentTag)]));
        }
    }
}

#[cfg(test)]
mod text_undo_tests {
    use super::*;

    /// Ctrl+Z is the tag's Undo only when no text box has the keyboard; in a
    /// focused text box it is that box's own undo.
    #[test]
    fn a_focused_text_box_keeps_its_own_undo() {
        let ctx = egui::Context::default();
        let undo = || egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        let mut text = String::new();
        let id = egui::Id::unique("typing");
        let frame = |events: Vec<egui::Event>, focus: bool, text: &mut String| -> Vec<bool> {
            let mut undid = Vec::new();
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput { events, ..Default::default() },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        if focus {
                            ui.memory_mut(|memory| memory.request_focus(id));
                        }
                        // Shortcuts are read before the panes draw, as the frame does.
                        undid = pressed_shortcuts(ui.ctx()).iter().map(|action| matches!(action, AppAction::Undo)).collect();
                        ui.add(egui::TextEdit::singleline(text).id(id));
                    });
                },
            );
            undid
        };
        frame(Vec::new(), true, &mut text);
        frame(Vec::new(), true, &mut text);
        assert!(frame(vec![undo()], true, &mut text).is_empty(), "Ctrl+Z in a focused text box became the tag's Undo");

        ctx.memory_mut(|memory| memory.surrender_focus(id));
        frame(Vec::new(), false, &mut text);
        assert_eq!(frame(vec![undo()], false, &mut text), [true], "with no text box focused, Ctrl+Z is the tag's Undo");
    }
}
