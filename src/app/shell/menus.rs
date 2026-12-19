//! The menu bar and the toolbar's launcher buttons.
//!
//! Drawn from a [`Ctx`] and a [`MenuState`]: what the menus show that is not
//! in the model, gathered before they draw. A click sends an [`AppAction`].

use super::*;
use crate::app::shell::WindowId;
use super::recents::draw_recent_folders_menu;
use crate::app::shell::frame::kit_banner::{
    EDITING_KIT_MENU_MIN_WIDTH, editing_kit_menu_row_with_read_only,
    monitor_commands_for_game,
};

/// What the menus show that the model does not hold, gathered before they
/// draw: undo availability, the poke record, a running extraction, the
/// update link, the editing kits with their banners, and the toolbar icons.
pub(in crate::app) struct MenuState {
    /// Every open window, by title, and whether it is the one drawing this
    /// menu, for the Window menu's list.
    windows: Vec<(WindowId, String, bool)>,
    home: bool,
    can_undo: bool,
    can_redo: bool,
    last_poke: bool,
    poke_undo_running: bool,
    container_dump_running: bool,
    /// Whether the focused workspace shows Chimp, whose save the File
    /// menu's Save then is.
    chimp_surface: bool,
    /// The menu label and release page of an available update.
    available_update: Option<(String, String)>,
    /// The Editing Kits menu's rows, built only while that menu is open
    /// (see [`editing_kits_menu_drawn`]).
    editing_kits: Option<Vec<EditingKitRow>>,
    /// What the last import did, while it can be undone.
    import_undo: Option<String>,
}

/// One row of the Editing Kits menu, ready to draw.
struct EditingKitRow {
    // Boxed: a profile is hundreds of bytes (more on Windows).
    kit: Box<CustomEditingKitProfile>,
    name: String,
    fallback: &'static str,
    texture: Option<egui::TextureHandle>,
    show_fallback: bool,
    enabled: bool,
    read_only: bool,
    tooltip: String,
}

#[cfg(test)]
impl MenuState {
    /// The profile ids of the Editing Kits menu's rows, in order; empty
    /// while the menu is closed.
    pub(in crate::app) fn editing_kit_ids(&self) -> Vec<String> {
        self.editing_kits
            .iter()
            .flatten()
            .map(|row| row.kit.id.clone())
            .collect()
    }
}

/// Where the Editing Kits menu records the pass it was last drawn in.
pub(in crate::app) fn editing_kits_menu_drawn() -> egui::Id {
    egui::Id::NULL.with("editing kits menu drawn")
}

impl Baboon {
    /// Gather what the menus show beyond the model.
    ///
    /// The Editing Kits rows (a clone of every profile, a tooltip apiece, a
    /// banner lookup) are only built while that menu is open: it marks the
    /// pass it was drawn in, and on the pass it opens it asks for the pass to
    /// be run again with its rows. They used to be built every frame for a
    /// menu that is almost always closed.
    pub(in crate::app) fn menu_state(&mut self, ctx: &egui::Context) -> MenuState {
        let open = ctx
            .data(|data| data.get_temp::<u64>(editing_kits_menu_drawn()))
            .is_some_and(|drawn| drawn.saturating_add(1) >= crate::app::ui_kit::frame_pass(ctx));
        let editing_kits = open.then(|| self.editing_kit_rows(ctx));
        let current = self.windows.active_id();
        let windows = self.windows.ids().into_iter()
            .map(|window| (window, self.window_title(window), window == current))
            .collect();
        MenuState {
            windows,
            home: self.shell.home_open,
            can_undo: self.can_undo_current(),
            can_redo: self.can_redo_current(),
            last_poke: self.poke.last_poke.is_some(),
            poke_undo_running: self.poke.poke_undo_running,
            container_dump_running: self.export.container_dump_job.is_some(),
            chimp_surface: self.views[self.model.kits[self.model.active].id].surface == KitSurface::Chimp,
            available_update: self.shell.available_update().map(|update| {
                (
                    format!("Update available: {}...", update.short_name()),
                    update.release_url.clone(),
                )
            }),
            editing_kits,
            import_undo: self
                .import
                .undo
                .as_ref()
                .filter(|_| !self.import.undoing)
                .map(|undo| undo.summary.clone()),
        }
    }

    /// The Editing Kits menu's rows, ready to draw.
    fn editing_kit_rows(&mut self, ctx: &egui::Context) -> Vec<EditingKitRow> {
        self.model
            .prefs
            .custom_editing_kit_profiles
            .iter()
            .map(|profile| {
                // Borrowed, like the other two kit lists: a menu redraws on every
                // pointer move over it (WP02c-01).
                let (layout, error) =
                    self.kit_tools.editing_kit_validation.custom_status(&profile.id);
                let enabled = layout.is_some();
                let tooltip = layout.map_or_else(
                    || format!("{} is unavailable: {}", profile.name, error.unwrap_or_default()),
                    |layout| {
                        format!(
                            "Load {} from {}",
                            profile.name,
                            profile_location(profile, Some(layout)).display()
                        )
                    },
                );
                let texture = self.shell.artwork.workspace_banner(
                    ctx,
                    &self.model.prefs.custom_editing_kit_profiles,
                    Some(profile.game),
                    Some(&profile.id),
                );
                EditingKitRow {
                    name: profile.name.clone(),
                    fallback: "EK",
                    show_fallback: texture.is_none(),
                    texture,
                    enabled,
                    read_only: profile.read_only && !profile.is_campaign_evolved(),
                    tooltip,
                    kit: Box::new(profile.clone()),
                }
            })
            .collect()
    }
}

/// The top menu bar: the File, Edit, Tools, View, Help and Editing Kits
/// menus, then the tool launcher buttons.
pub(in crate::app) fn draw_menu_bar(cx: &Ctx, ui: &mut egui::Ui, menu: &MenuState, view: &mut KitView) {
    let bar = egui::Panel::top("menu")
        .frame(Frame::NONE.fill(chrome_bar()).inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top: 2,
            bottom: 2,
        }))
        .show(ui, |ui| {
            egui::MenuBar::new().config(menu_config()).ui(ui, |ui| {
                aligned_menu_button(ui, "File", |ui| {
                    draw_file_menu(cx, ui, menu);
                });
                // Edit stays openable on Home for its Settings item; its other
                // items are disabled there inside the menu.
                aligned_menu_button(ui, "Edit", |ui| { draw_edit_menu(cx, ui, menu); });
                ui.add_enabled_ui(!menu.home, |ui| {
                    aligned_menu_button(ui, "Tools", |ui| { draw_tools_menu(cx, ui); });
                });
                aligned_menu_button(ui, "View", |ui| {
                    draw_view_menu(cx, ui, view, !menu.home && !menu.chimp_surface);
                });
                aligned_menu_button(ui, "Window", |ui| {
                    draw_window_menu(cx, ui, menu);
                });
                aligned_menu_button(ui, "Help", |ui| {
                    draw_help_menu(cx, ui, menu);
                });
                aligned_menu_button(ui, "Editing Kits", |ui| {
                    draw_editing_kits_menu(cx, ui, menu);
                });
                ui.add_enabled_ui(!menu.home, |ui| draw_tool_launcher_buttons(cx, ui));
            });
        });
    ui.painter().hline(bar.response.rect.x_range(), bar.response.rect.bottom() - 0.5,
        Stroke::new(1.0, chrome_edge()));
}

/// The Window menu: opening another window, and every open window by its
/// title, the current one ticked; picking one brings it to the front.
fn draw_window_menu(cx: &Ctx, ui: &mut Ui, menu: &MenuState) {
    style_list_menu(ui);
    if shortcut_menu_button(
        ui, "New Window", None, egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::N, true,
    )
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::NewWindow);
    }
    ui.separator();
    for (window, title, current) in &menu.windows {
        let mut ticked = *current;
        if ui.baboon_checkbox(&mut ticked, title).changed() {
            close_menu(ui);
            cx.send(AppAction::FocusWindow(*window));
        }
    }
}

/// The File menu: loading sources, saving tags and projects, and closing.
fn draw_file_menu(cx: &Ctx, ui: &mut Ui, menu: &MenuState) {
    style_list_menu(ui);
    if shortcut_menu_button(
        ui, "New Tag...", Some(ButtonIcon::NewTag), egui::Modifiers::COMMAND, egui::Key::N,
        !menu.home && !cx.model.editing_kit_is_read_only(cx.model.active),
    )
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::NewTag);
    }
    // Editing kits port tags in, whichever game they're from; Campaign
    // Evolved containers import them, as a container tag is a package
    // rather than a file.
    if !menu.home
        && cx.model.current_source_is_container()
        && ui
            .button("Import Tags...")
            .on_hover_text("Bring a tag file into these containers")
            .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::ImportTags);
    }
    let can_port = !menu.home && cx.model.can_import_tags();
    if ui
        .add_enabled(can_port, egui::Button::new("Port Tags..."))
        .on_hover_text(
            "Bring in tags from another kit or a download: this game's are copied as they \
             are, and another game's are converted",
        )
        .on_disabled_hover_text("Load an editing kit first")
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::PortTags);
    }
    if ui.button("Load Tag...").clicked() {
        close_menu(ui);
        cx.send(AppAction::LoadTag);
    }
    if ui.button("Load Folder...").clicked() {
        close_menu(ui);
        cx.send(AppAction::LoadFolder);
    }
    if ui.button("Load Monolithic blob_index.dat...").clicked() {
        close_menu(ui);
        cx.send(AppAction::LoadMonolithic);
    }
    if ui
        .button("Open Campaign Evolved container (.utoc)...")
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::LoadContainer);
    }
    if ui.button("Open Baboon Project...").clicked() {
        close_menu(ui);
        cx.send(AppAction::OpenProject);
    }
    // A workspace's edits are autosaved to a recovery file
    // whether or not they are ever saved anywhere else, so
    // these write a copy the user owns and can move, back up
    // or hand to someone. Before them, the only way to get a
    // `.baboon` out of Baboon was to export a mod.
    let can_save_project = !menu.home && cx.model.current_source_is_campaign_project_capable(cx.model.active);
    let project_target = cx.model.kits[cx.model.active]
        .project.active
        .as_ref()
        .and_then(|project| project.project_path.clone());
    if ui
        .add_enabled(can_save_project, egui::Button::new("Save Baboon Project"))
        .on_hover_text(match project_target.as_deref() {
            Some(path) => format!("Write this workspace's changes to {}", path.display()),
            None => "Choose a .baboon file to keep this workspace's changes in".to_owned(),
        })
        .on_disabled_hover_text("Baboon projects hold changes to Campaign Evolved containers")
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::Defer(DeferredFileAction::SaveProject));
    }
    if ui
        .add_enabled(
            can_save_project,
            egui::Button::new("Save Baboon Project As..."),
        )
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::Defer(DeferredFileAction::SaveProjectAs));
    }
    ui.separator();
    let has_loaded_folder = !menu.home && cx.model.loaded_tags_root().is_some();
    if ui
        .add_enabled(has_loaded_folder, egui::Button::new("Open Tags Folder"))
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::OpenTagsFolder);
    }
    if ui
        .add_enabled(has_loaded_folder, egui::Button::new("Open Data Folder"))
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::OpenDataFolder);
    }
    if ui.add_enabled(!menu.home && cx.model.source().is_some_and(|source|
        matches!(source.source, TagSource::LooseFolder { .. } | TagSource::SingleFile { .. })), egui::Button::new("Open Deleted Tags Folder")).clicked() {
        close_menu(ui);
        cx.send(AppAction::OpenDeletedTagsFolder);
    }
    let recent_action = right_opening_menu_button(ui, "Recent Folders", 280.0, |ui| {
        style_list_menu(ui);
        draw_recent_folders_menu(ui, &cx.model.prefs.recent_folders)
    })
    .inner
    .flatten();
    if let Some(action) = recent_action {
        close_menu(ui);
        cx.send(AppAction::Recent(action));
    }
    ui.separator();
    let save_label =
        if cx.model.prefs.enable_chimp && menu.chimp_surface {
            "Save Chimp Changes..."
        } else {
            "Save Current Tag"
        };
    if shortcut_menu_button(
        ui,
        save_label,
        Some(ButtonIcon::Save),
        egui::Modifiers::COMMAND,
        egui::Key::S,
        !menu.home && !cx.model.editing_kit_is_read_only(cx.model.active),
    )
    .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::Defer(DeferredFileAction::SaveCurrentTag));
    }
    if shortcut_menu_button(ui, "Save Current Tag As...", None,
        egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::S,
        !menu.home && cx.model.kits[cx.model.active].selected_key.is_some()
            && !cx.model.editing_kit_is_read_only(cx.model.active))
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::Defer(DeferredFileAction::SaveCurrentTagAs));
    }
    if !menu.home && cx.model.current_source_is_container() {
        if shortcut_menu_button(
            ui, "Poke Current Tag...", Some(ButtonIcon::Poke), egui::Modifiers::COMMAND, egui::Key::P,
            cx.model.can_poke_current_tag(),
        )
            .on_hover_text(
                "Apply supported changes to this already-loaded tag in the verified Campaign Evolved process",
            )
            .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::Defer(DeferredFileAction::PokeCurrentTag));
        }
        if menu.last_poke
            && ui
                .add_enabled(!menu.poke_undo_running, egui::Button::new("Undo Last Poke"))
                .on_hover_text("Restore the bytes from Baboon's last verified runtime poke")
                .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::UndoLastPoke);
        }
        if ui
            .add_enabled(
                cx.model.kits[cx.model.active].parsed_tags.values().any(|d| d.dirty.is_set())
                    || cx.model.kits[cx.model.active]
                        .project.active
                        .as_ref()
                        .is_some_and(|project| !project.overlays.is_empty()),
                egui::Button::new("Export Mod..."),
            )
            .on_hover_text(
                "Bundle every modified project tag into one portable mod overlay, with a copy of this project saved beside it",
            )
            .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::Defer(DeferredFileAction::ExportMod));
        }
        // The same review, opened to look rather than to
        // export -- which is how you check what a workspace
        // is carrying before quitting.
        if ui
            .add_enabled(
                cx.model.kits[cx.model.active].has_unwritten_modifications(),
                egui::Button::new("Review Changes..."),
            )
            .on_hover_text(
                "See every edit this workspace is holding that is not written into the game",
            )
            .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::ReviewChanges);
        }
        // Expert-gated because it is the one action here
        // that writes tens of thousands of files: useful
        // for getting the tag set out to diff or grep, and
        // not something to trip over while editing.
        if cx.model.prefs.expert_mode
            && ui
                .add_enabled(
                    !menu.container_dump_running,
                    egui::Button::new("Extract All Tags to Folder\u{2026}"),
                )
                .on_hover_text(
                    "Expert feature: write every tag these containers ship to a folder laid out like an editing kit. Tens of thousands of files \u{2014} this takes a while",
                )
                .on_disabled_hover_text(
                    "An extraction is already running",
                )
                .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::Defer(DeferredFileAction::ExtractAllContainerTags));
        }
    }
    ui.separator();
    if shortcut_menu_button(
        ui, "Close Current Tag", None, egui::Modifiers::COMMAND, egui::Key::W,
        !menu.home && cx.model.kits[cx.model.active].selected_key.is_some(),
    )
        .clicked()
    {
        // Deferred, per upstream: the close runs after the
        // editor renders, so an edit committed by the menu
        // taking focus is applied before the dirty check.
        if let Some(key) = cx.model.kits[cx.model.active].selected_key.clone() {
            let kit = cx.model.kits[cx.model.active].id;
            cx.send(AppAction::Defer(DeferredFileAction::Close(PendingCloseAction::Tab { kit, key })));
        }
        close_menu(ui);
    }
    if ui
        .add_enabled(
            !menu.home && !cx.model.kits[cx.model.active].open_tabs.is_empty(),
            egui::Button::new("Close All Tags"),
        )
        .clicked()
    {
        let kit = cx.model.kits[cx.model.active].id;
        cx.send(AppAction::Defer(DeferredFileAction::Close(PendingCloseAction::AllTabs { kit })));
        close_menu(ui);
    }
    ui.separator();
    // Goes through the same close request as the window's own close
    // button, so unsaved tags are still offered for saving first.
    if ui.button("Exit").clicked() {
        close_menu(ui);
        cx.send(AppAction::Defer(DeferredFileAction::Close(PendingCloseAction::App)));
    }
}

/// The Edit menu: undo and redo, and discarding unsaved changes.
fn draw_edit_menu(cx: &Ctx, ui: &mut Ui, menu: &MenuState) {
    style_list_menu(ui);
    // Home has no tag to edit, so everything but Settings is disabled there.
    ui.add_enabled_ui(!menu.home, |ui| {
        if shortcut_menu_button(
            ui,
            "Undo",
            Some(ButtonIcon::Undo),
            egui::Modifiers::COMMAND,
            egui::Key::Z,
            menu.can_undo,
        )
        .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::Undo);
        }
        if shortcut_menu_button(
            ui,
            "Redo",
            Some(ButtonIcon::Redo),
            egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT),
            egui::Key::Z,
            menu.can_redo,
        )
        .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::Redo);
        }
        // Only while the last import can still be undone.
        if let Some(summary) = &menu.import_undo
            && ui
                .button("Undo Port")
                .on_hover_text(format!(
                    "Take back the last port ({summary}): the tags it added are \
                     removed and any it replaced are put back"
                ))
                .clicked()
        {
            close_menu(ui);
            cx.send(crate::app::import::ImportCommand::UndoImport);
        }
        ui.separator();
        // The same two actions as the tab context menu and the
        // toolbar, spelled out. An unlabelled trash icon among
        // the tool launchers is not where anyone looks for this.
        let selected = cx.model.kits[cx.model.active].selected_key.clone();
        let discardable = selected
            .as_deref()
            .is_some_and(|key| cx.model.tag_has_discardable_changes(cx.model.active, key));
        if ui
            .add_enabled(discardable, egui::Button::new("Discard Unsaved Changes"))
            .on_hover_text("Return the current tag to the way its source has it")
            .clicked()
        {
            close_menu(ui);
            if let Some(key) = selected {
                cx.send(AppAction::DiscardChanges {
                    kit: cx.model.active_kit_id(),
                    key,
                });
            }
        }
        if cx
            .model
            .current_source_is_campaign_project_capable(cx.model.active)
        {
            let (stashed, unsaved) = cx.model.clearable_modifications(cx.model.active);
            if ui
                .add_enabled(
                    stashed || unsaved > 0,
                    egui::Button::new("Clear All Unsaved Modifications..."),
                )
                .on_hover_text(
                    "Return every tag in this workspace to the way the game \
                     ships it, including edits stashed in earlier sessions",
                )
                .on_disabled_hover_text("This workspace has no unsaved modifications")
                .clicked()
            {
                close_menu(ui);
                send_clear_modifications(cx, unsaved);
            }
        }
    });
    ui.separator();
    if icon_text_button(ui, ButtonIcon::Settings, "Settings...", true).clicked() {
        cx.send(AppAction::OpenSettings(None));
        close_menu(ui);
    }
}

/// The Tools menu, in four sections: the tool and asset launchers, actions
/// on the current tag, searches and listings across the workspace, and the
/// indexes those searches run on.
fn draw_tools_menu(cx: &Ctx, ui: &mut Ui) {
    style_list_menu(ui);
    if ui.button("Run Tool...").clicked() {
        close_menu(ui);
        cx.send(AppAction::OpenToolCommands);
    }
    draw_monitor_tools_menu(cx, ui);
    draw_assets_tools_menu(cx, ui);

    ui.separator();
    let has_current = cx.model.kits[cx.model.active].selected_key.is_some();
    if ui
        .add_enabled(
            has_current,
            egui::Button::new("Find References to Current Tag"),
        )
        .clicked()
    {
        close_menu(ui);
        if let Some(key) = cx.model.kits[cx.model.active].selected_key.clone() {
            cx.send(AppAction::FindReferences(key));
        }
    }
    if ui
        .add_enabled(
            has_current,
            egui::Button::new("Explore References to Current Tag..."),
        )
        .clicked()
    {
        close_menu(ui);
        if let Some(key) = cx.model.kits[cx.model.active].selected_key.clone() {
            cx.send(AppAction::ExploreReferences(key));
        }
    }
    if icon_text_button(ui, ButtonIcon::Compare, "Compare Tags...", has_current).clicked() {
        close_menu(ui);
        if let Some(key) = cx.model.kits[cx.model.active].selected_key.clone() {
            cx.send(AppAction::CompareTags {
                kit: cx.model.active_kit_id(),
                key,
            });
        }
    }
    let can_fix_dependencies = has_current
        && cx
            .model.source()
            .is_some_and(|source| source.source.is_loose_folder());
    if icon_text_button(ui, ButtonIcon::FixDependencies, "Fix Tag Dependencies", can_fix_dependencies)
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::FixDependencies);
    }

    ui.separator();
    if ui.button("Search Field Values...").clicked() {
        close_menu(ui);
        cx.send(AppAction::OpenFieldValueSearch);
    }
    if ui.button("Manage Keywords...").clicked() {
        close_menu(ui);
        cx.send(AppAction::OpenKeywordManager);
    }
    if ui.button("Find Unreferenced Tags...").clicked() {
        close_menu(ui);
        cx.send(AppAction::FindUnreferencedTags);
    }
    if ui.button("List Scenario Map IDs...").clicked() {
        close_menu(ui);
        cx.send(AppAction::ListMapIds);
    }
    if ui.button("List Sounds by Class...").clicked() {
        close_menu(ui);
        cx.send(AppAction::ListSoundsByClass);
    }
    if ui.button("List Uncompressed Sounds...").clicked() {
        close_menu(ui);
        cx.send(AppAction::ListUncompressedSounds);
    }

    ui.separator();
    {
        // Loose folders and Campaign Evolved containers can
        // both be indexed; cache sources cannot.
        let indexable = cx.model.source().is_some_and(|source| {
            source.source.is_loose_folder() || source.source.is_container_set()
        });
        let has_index = cx
            .model.source()
            .is_some_and(|source| source.reverse_dependencies.is_some());
        let label = if cx.model.kits[cx.model.active].index_jobs.building_references {
            "Building Reference Index…"
        } else if has_index {
            "Rebuild Reference Index"
        } else {
            "Build Reference Index"
        };
        if ui
            .add_enabled(
                indexable && !cx.model.kits[cx.model.active].index_jobs.building_references,
                egui::Button::new(label),
            )
            .on_hover_text("Which tags reference which, for the reference searches above")
            .clicked()
        {
            close_menu(ui);
            cx.send(AppAction::BuildReferenceIndex);
        }
    }
    // Regenerate the tag index: force a fresh full scan and overwrite the
    // cached index file.
    let can_regen = cx
        .model.source()
        .map(|s| s.source.is_loose_folder() && s.game.is_some())
        .unwrap_or(false);
    if ui
        .add_enabled(
            can_regen && !cx.model.kits[cx.model.active].scanning_entries,
            egui::Button::new("Regenerate Tag Index"),
        )
        .on_hover_text("Rescan every tag in the folder from disk")
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::RegenerateTagIndex);
    }
    let can_refresh_browser = cx.model.source().is_some_and(|source| {
        source.source.is_loose_folder() && source.game.is_some()
    });
    if ui
        .add_enabled(
            can_refresh_browser
                && !cx.model.kits[cx.model.active].scanning_entries
                && !cx.model.kits[cx.model.active].index_jobs.refreshing,
            egui::Button::new("Refresh Tag Browser").shortcut_text("F5"),
        )
        .clicked()
    {
        close_menu(ui);
        cx.send(AppAction::RefreshTagBrowser);
    }
}

/// The View menu: browser mode and sort, display toggles, expert mode, and
/// the terminal.
fn draw_view_menu(cx: &Ctx, ui: &mut Ui, view: &mut KitView, navigation_enabled: bool) {
    style_list_menu(ui);
    let mut navigation_visible = !view.navigation_hidden;
    if ui.add_enabled_ui(navigation_enabled && !view.tag_trees.is_empty(), |ui| {
        ui.baboon_checkbox(&mut navigation_visible, "Navigation Pane")
    }).inner.changed() {
        view.navigation_hidden = !navigation_visible;
    }
    ui.separator();
    // Toggles on copies of the preferences, sent as a change once drawn.
    let prefs = &cx.model.prefs;
    let mut show_browser_prefixes = prefs.show_browser_prefixes;
    let mut show_block_sizes = prefs.show_block_sizes;
    let mut angles_in_degrees = prefs.angles_in_degrees;
    let mut expert_mode = prefs.expert_mode;
    ui.baboon_checkbox(&mut show_browser_prefixes, "Show [tag]/[folder]");
    ui.baboon_checkbox(&mut show_block_sizes, "Show block sizes");
    ui.baboon_checkbox(&mut angles_in_degrees, "Angles in degrees")
        .on_hover_text(
            "Angle fields hold radians on disk. Guerilla and the other Halo \
             tools show them in degrees, and so does Baboon — turn this off to \
             read and type the stored radians instead.",
        );
    ui.baboon_checkbox(&mut expert_mode, "Expert mode");
    if (show_browser_prefixes, show_block_sizes, angles_in_degrees, expert_mode)
        != (
            prefs.show_browser_prefixes,
            prefs.show_block_sizes,
            prefs.angles_in_degrees,
            prefs.expert_mode,
        )
    {
        cx.edit_prefs(move |prefs| {
            prefs.show_browser_prefixes = show_browser_prefixes;
            prefs.show_block_sizes = show_block_sizes;
            prefs.angles_in_degrees = angles_in_degrees;
            prefs.expert_mode = expert_mode;
        });
    }
    ui.separator();
    let terminal_enabled = view.terminal.work_dir.is_some();
    if ui
        .add_enabled(terminal_enabled, egui::Button::selectable(view.terminal.open, "Terminal"))
        .clicked()
    {
        cx.send(AppAction::ToggleTerminal);
        close_menu(ui);
    }
    ui.separator();
    if icon_text_button(ui, ButtonIcon::ColorPicker, "Theme Editor...", true).clicked() {
        cx.send(crate::app::context::Command::OpenDialog(Box::new(
            super::ThemeEditorWindow::for_active_theme(),
        )));
        close_menu(ui);
    }
}

/// The Help menu: About, documentation, tutorials, and the update check.
fn draw_help_menu(cx: &Ctx, ui: &mut Ui, menu: &MenuState) {
    style_list_menu(ui);
    if ui.button("About...").clicked() {
        cx.send(HelpCommand::Open(HelpPanelTab::About));
        close_menu(ui);
    }
    if icon_text_button(ui, ButtonIcon::Doc, "Doc...", true).clicked() {
        cx.send(HelpCommand::Open(HelpPanelTab::Doc));
        close_menu(ui);
    }
    if ui.button("Tutorials...").clicked() {
        cx.send(HelpCommand::Open(HelpPanelTab::Tutorials));
        close_menu(ui);
    }
    if ui.button("Tag Compatibility...").clicked() {
        cx.send(HelpCommand::Open(HelpPanelTab::TagCompat));
        close_menu(ui);
    }
    if ui.button("Map Names...").clicked() {
        cx.send(HelpCommand::Open(HelpPanelTab::MapNames));
        close_menu(ui);
    }
    if ui.button("Check for updates").clicked() {
        cx.send(AppAction::CheckForUpdates);
        close_menu(ui);
    }
    if let Some((label, url)) = menu.available_update.as_ref()
        && ui.button(label).clicked() {
            cx.egui.open_url(egui::OpenUrl::new_tab(url));
            close_menu(ui);
        }
    // For checking the recovery from a lost GPU device in the real app:
    // debug builds, or any build with `BABOON_DEBUG_DEVICE_LOSS=1`.
    if crate::app::model_preview::next::host::device_loss_simulation_offered()
        && crate::app::model_preview::next::host::active(cx.egui)
    {
        ui.separator();
        if ui.button("Simulate GPU Device Loss").clicked() {
            close_menu(ui);
            crate::app::model_preview::next::host::simulate_device_loss(cx.egui);
        }
    }
}

/// The Editing Kits menu: one entry per configured editing kit.
fn draw_editing_kits_menu(cx: &Ctx, ui: &mut Ui, menu: &MenuState) {
    ui.set_min_width(EDITING_KIT_MENU_MIN_WIDTH);
    let pass = crate::app::ui_kit::frame_pass(ui.ctx());
    ui.ctx().data_mut(|data| data.insert_temp(editing_kits_menu_drawn(), pass));
    let Some(rows) = menu.editing_kits.as_ref() else {
        // Opened this pass, before its rows were built: run the pass again
        // with them rather than show an empty menu for a frame.
        ui.ctx().request_discard("the Editing Kits menu opened");
        return;
    };
    let total_rows = rows.len();
    for (index, row) in rows.iter().enumerate() {
        let response = editing_kit_menu_row_with_read_only(
            ui,
            &row.name,
            row.fallback,
            row.texture.as_ref(),
            row.show_fallback,
            row.enabled,
            row.read_only,
        );
        let response = if row.enabled {
            response.on_hover_text(&row.tooltip)
        } else {
            response.on_disabled_hover_text(&row.tooltip)
        };
        if response.clicked() {
            close_menu(ui);
            cx.send(AppAction::LoadEditingKit((*row.kit).clone()));
        }
        if index + 1 < total_rows {
            ui.separator();
        }
    }
    if total_rows == 0 {
        ui.add_enabled(false, egui::Button::new("No configured editing kits"));
    }
    ui.separator();
    if icon_text_button(ui, ButtonIcon::Settings, "Editing Kit Settings...", true).clicked() {
        cx.send(AppAction::OpenSettings(Some(SettingsTab::EditingKits)));
        close_menu(ui);
    }
}

fn draw_tool_launcher_buttons(cx: &Ctx, ui: &mut Ui) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Campaign Evolved holds unsaved edits in a project rather than in
        // the game's files, so a workspace accumulates stashed
        // modifications across sessions. This is the way back to the
        // shipped tags; it is drawn here, outside the workspace tree, so it
        // always acts on the focused kit.
        if cx.model.current_source_is_campaign_project_capable(cx.model.active) {
            let (stashed, unsaved) = cx.model.clearable_modifications(cx.model.active);
            let anything = stashed || unsaved > 0;
            let icon = button_icon_image(ui, ButtonIcon::Garbage, text_dark(), 16.0);
            let response = ui.add_enabled(anything, egui::Button::image(icon));
            if response
                .on_hover_text(
                    "Clear this workspace's unsaved modifications, returning every tag to \
                     the way the game ships it",
                )
                .on_disabled_hover_text("This workspace has no unsaved modifications")
                .clicked()
            {
                send_clear_modifications(cx, unsaved);
            }
        }
    });
}

/// Ask to clear the focused kit's modifications. The stashed tags are listed
/// here, on the click, rather than on every frame the button is drawn.
fn send_clear_modifications(cx: &Ctx, unsaved: usize) {
    cx.send(AppAction::ConfirmClearModifications {
        kit: cx.model.active_kit_id(),
        stashed: cx.model.stashed_campaign_tags(cx.model.active),
        unsaved,
    });
}

fn draw_monitor_tools_menu(cx: &Ctx, ui: &mut Ui) {
    let game = cx.model.source_game();
    let commands = monitor_commands_for_game(game);
    let enabled = !commands.is_empty();
    let menu = ui
        .add_enabled_ui(enabled, |ui| {
            right_opening_menu_button(ui, "Monitor", 222.0, |ui| {
                style_list_menu(ui);
                ui.set_min_width(210.0);
                for command in commands {
                    if ui.button(*command).clicked() {
                        return Some(*command);
                    }
                }
                None
            })
        })
        .inner;
    if let Some(command) = menu.inner.flatten() {
        cx.send(KitsCommand::RunToolCommand(format!("tool {command}")));
        close_menu(ui);
    }
    let response = menu.response;
    if enabled {
        response.on_hover_text("Run monitor command");
    } else {
        response.on_disabled_hover_text("No monitor commands available for this game");
    }
}

/// Tools ▸ Assets: the asset libraries, browsed across the whole kit rather
/// than one tag at a time.
fn draw_assets_tools_menu(cx: &Ctx, ui: &mut Ui) {
    let enabled = cx.model.source().is_some();
    let menu = ui
        .add_enabled_ui(enabled, |ui| {
            right_opening_menu_button(ui, "Assets", 222.0, |ui| {
                style_list_menu(ui);
                ui.set_min_width(210.0);
                if ui.button("Bitmap Browser").clicked() {
                    return Some(AppAction::OpenBitmapLibrary);
                }
                if ui.button("Model Browser").clicked() {
                    return Some(AppAction::OpenModelLibrary);
                }
                // Baboon's own import pipelines only cover Halo 3 so far,
                // so the entry only appears there.
                if cx.model.active_kit_is_halo3() && ui.button("Blam!").clicked() {
                    return Some(AppAction::OpenBlamPane);
                }
                None
            })
        })
        .inner;
    if let Some(action) = menu.inner.flatten() {
        cx.send(action);
        close_menu(ui);
    }
    let response = menu.response;
    if !enabled {
        response.on_disabled_hover_text("Load an editing kit to browse its assets");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Editing Kits rows cost a clone of every profile and a tooltip
    /// apiece, so they are built only while that menu is drawn.
    #[test]
    fn the_editing_kits_rows_are_built_only_while_the_menu_is_open() {
        let ctx = egui::Context::default();
        let mut app = Baboon::for_test();
        assert!(app.menu_state(&ctx).editing_kits.is_none(), "closed: nothing built");
        // Read before taking the context's data lock: asking the context inside
        // its own closure deadlocks.
        let pass = crate::app::ui_kit::frame_pass(&ctx);
        ctx.data_mut(|data| data.insert_temp(editing_kits_menu_drawn(), pass));
        assert!(app.menu_state(&ctx).editing_kits.is_some(), "drawn last pass: built");
    }


    /// A kit path typed in the first-run wizard is listed, once the wizard
    /// has made it a profile, as that profile's row: named for the kit, not
    /// the game, and enabled while its folder validates. Its folder gone,
    /// the disagreeing case, the row stays but is disabled and says why.
    #[test]
    fn a_typed_kit_path_is_listed_as_its_profile_row() {
        let root = crate::core::test_kits::unique_temp_dir("menu-typed-kit-row");
        let h2 = root.join("h2");
        std::fs::create_dir_all(h2.join("tags")).unwrap();
        let shortcut = EDITING_KIT_SHORTCUTS
            .into_iter()
            .find(|shortcut| shortcut.game == GameId::Halo2)
            .unwrap();
        let mut app = Baboon::for_test();
        app.model.prefs.custom_editing_kit_profiles.clear();
        assert!(crate::app::kits::detect::set_standard_editing_kit_profile(
            &mut app.model.prefs.custom_editing_kit_profiles,
            shortcut,
            &h2,
        ));
        app.refresh_editing_kit_validation();
        let rows = app.editing_kit_rows(&egui::Context::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, shortcut.label());
        assert!(rows[0].enabled, "{}", rows[0].tooltip);
        assert!(rows[0].tooltip.starts_with(&format!("Load {} from ", shortcut.label())), "{}", rows[0].tooltip);

        std::fs::remove_dir_all(h2.join("tags")).unwrap();
        app.refresh_editing_kit_validation();
        let rows = app.editing_kit_rows(&egui::Context::default());
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].enabled);
        assert!(rows[0].tooltip.contains("is unavailable"), "{}", rows[0].tooltip);
    }

    #[test]
    fn menu_shortcuts_share_a_right_edge_and_use_half_opacity_in_both_themes() {
        for dark in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
            let mut expected_color = Color32::TRANSPARENT;
            let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                        ui.set_width(360.0);
                        expected_color = ui.visuals().text_color().gamma_multiply(0.5);
                        shortcut_menu_button(ui, "New Tag...", None, egui::Modifiers::COMMAND, egui::Key::N, true);
                        shortcut_menu_button(ui, "A much longer action label", None, egui::Modifiers::COMMAND, egui::Key::S, true);
                    });
                });
            });
            let hints: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if [shortcut_text(&ctx, egui::Modifiers::COMMAND, egui::Key::N),
                        shortcut_text(&ctx, egui::Modifiers::COMMAND, egui::Key::S)]
                        .iter().any(|hint| hint == text.galley.text()) => Some(text),
                _ => None,
            }).collect();
            assert_eq!(hints.len(), 2);
            let right = |text: &egui::epaint::TextShape| text.pos.x + text.galley.rect.right();
            assert!((right(hints[0]) - right(hints[1])).abs() < 1.0);
            for hint in hints {
                assert!(hint.galley.job.sections.iter().all(|section| section.format.color == expected_color));
            }
        }
    }
}
