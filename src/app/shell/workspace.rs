//! The root frame and the workspace chrome around the kits: the order a frame
//! draws and settles in, the deferred file actions and status expiry, the
//! status bar, the indexing notice, the terminal panel, and the lock shown
//! while a folder operation runs. Menus live in `menus`, tabs in `tag_tiles`
//! and `kit_tiles`.

use super::*;
use crate::app::shell::actions::pressed_shortcuts;
use crate::app::editor::DraftFlush;
use crate::app::shell::frame::kit_banner::terminal_line_is_strong;
use crate::app::shell::frame::kit_banner::terminal_line_color;
use crate::app::kits::terminal::open_terminal_log;
use crate::app::shell::frame::kit_banner::draw_index_progress_bar;
use std::fmt::Write as _;

/// How often a progress bar is redrawn while its job runs.
const PROGRESS_REPAINT: std::time::Duration = std::time::Duration::from_millis(200);

impl Baboon {
    pub(in crate::app) fn draw_root_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        if self.dialogs.get::<FirstRunWizardState>().is_some() {
            // Setup draws alone, over an empty window.
            ctx.set_zoom_factor(self.model.prefs.ui_scale);
            self.apply_theme(ctx);
            ctx.set_theme(egui_theme());
            ctx.set_visuals(foundation_visuals());
            egui::CentralPanel::default().show(ui, |_ui| {});
            self.dialogs.draw(&cx!(self, ctx), &app_reads!(self));
            self.apply_commands(ctx);
            return;
        }
        self.prepare_app_frame(ctx);
        // The window drawn in the root viewport, while it is open. Once it
        // closes with others still open, the root stays hidden and only hosts
        // them.
        match self.windows.root_window() {
            Some(window) => {
                // The root's title is set by command, and only when it changes.
                let title = self.window_title(window);
                if let Some(open) = self.windows.get_mut(window)
                    && open.title != title
                {
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Title(title.clone()));
                    open.title = title;
                }
                self.draw_window(ui, window);
            }
            None => {
                egui::CentralPanel::default().show(ui, |_ui| {});
            }
        }
        // Every other window, each in a viewport of its own, drawn inside this
        // pass so it can reach the application as the root's does. Where egui
        // cannot open native windows (headless tests) it would draw them inside
        // the root, sharing one pass and its widget ids with it; they keep their
        // state there but are not drawn.
        let native_windows = !ctx.embed_viewports();
        for window in self.windows.ids().into_iter().filter(|_| native_windows) {
            let Some(viewport) = self.windows.get(window).map(|open| open.viewport) else {
                continue;
            };
            if viewport == egui::ViewportId::ROOT {
                continue;
            }
            let mut builder = egui::ViewportBuilder::default()
                .with_title(self.window_title(window))
                .with_inner_size(crate::app::shell::window_state::DEFAULT_INNER_SIZE)
                .with_min_inner_size(crate::app::shell::window_state::MIN_INNER_SIZE);
            if let Some(at) = self.windows.get(window).and_then(|open| open.open_at) {
                builder = builder.with_position(at);
            }
            if let Some(size) = self.windows.get(window).and_then(|open| open.open_size) {
                builder = builder.with_inner_size(size);
            }
            ctx.show_viewport_immediate(viewport, builder, |ui, _class| {
                self.draw_window(ui, window);
            });
        }
        // The draws' commands land first: some of them queue the very requests
        // processed next (the tag pane sends its sound player's plays this way),
        // and the next frame's draws have to see those requests settled, or
        // they ask again.
        self.apply_commands(ctx);
        self.process_frame_requests(ctx);
        self.apply_commands(ctx);
        self.raise_requested_windows();
        // A field typed into and then not drawn on this pass -- its section
        // collapsed, its pane switched to another sub-tab or block element,
        // its tab closed or hidden -- never sees its box lose focus, so it
        // commits here instead of keeping the edit to itself.
        if self.commit_drafts(DraftFlush::NotDrawnOn(crate::app::ui_kit::frame_pass(ctx))) {
            ctx.request_repaint();
        }
    }

    /// The kit a confirmed popup applies to: the one it was opened from, or
    /// none if that kit has closed since, so the edit is dropped rather than
    /// landing in another kit's tag that happens to share its key. A popup
    /// with no recorded kit applies to the active one.
    pub(in crate::app) fn popup_target_kit(&mut self, opened_from: Option<KitId>) -> Option<usize> {
        match opened_from {
            Some(kit) => {
                let index = self.model.resolve_kit(kit);
                if index.is_none() {
                    self.model.warning("The editing kit this was opened from has closed; the edit was dropped.");
                }
                index
            }
            None => Some(self.model.active),
        }
    }

    /// Settle what this frame queued after every window has drawn: prompts,
    /// pending opens and field navigation, and the sound drains.
    fn process_frame_requests(&mut self, ctx: &egui::Context) {
        self.process_pending_open(ctx);
        self.apply_field_nav(ctx);
        // A referenced sound on a container source resolves to its own Wwise
        // binding first, and queues an ordinary play/extract from there — so it
        // must run before both drains below, not after.
        self.process_ce_sound_ref();
        // Drain queued sound-player actions: resolve the permutation against the
        // FMOD banks, decode (cached), and play/stop. Runs every frame so voices
        // are reaped even when idle; the tags root is only cloned when acting.
        // Playback carries on in another tab, under the mini player, and is
        // disposed of once its tab is closed, whichever way that happened.
        // Checked against the open tabs rather than hooked into each close
        // path, so a close confirmed after the save prompt counts and a
        // cancelled one does not.
        let kits = &self.model.kits;
        self.audio.follow_tabs(|owner| {
            kits.iter()
                .find(|kit| kit.id == owner.kit)
                .is_some_and(|kit| kit.open_tabs.contains(&owner.key))
        });
        // And the players forget what they kept for a tab that is gone.
        crate::app::editor::forget_closed_players(ctx, |tag_key| {
            kits.iter()
                .any(|kit| kit.open_tabs.iter().any(|key| key == tag_key))
        });
        // Each play carries its own tab's tags root; the active kit's would
        // be another kit's whenever a pane from a second kit is open.
        self.audio.process(ctx);
        // Scene sound (docs/unified-sound-engine.md section 10): the previews
        // published their steps while they drew; route them, the session's
        // feedback and focus, and keep the Sound card's settings in the
        // preferences. A closed tab's world went with `follow_tabs` above.
        self.audio.process_scene(ctx, &mut self.model.prefs.scene_sound);
        // A bank rebuild leaves documents as they were, so the players'
        // per-revision "nothing to preview" sets would outlive it.
        if self.audio.banks_changed_for_players() {
            crate::app::editor::forget_unplayable_previews(ctx);
        }
        // A single interaction can queue a transport update before playback
        // (most notably H3's language fallback followed by Play). Draining only
        // one item left Play waiting for a repaint that might never arrive,
        // making the click silently do nothing. Preserve queue order, but
        // settle the whole interaction in this frame.
        while !self.audio.pending.is_empty() {
            self.audio.process(ctx);
        }
        // Drain a queued sound extraction (decode + write files off the render
        // hot loop) and a reimport hand-off (opens the tool runner pre-filled).
        if let Some(request) = self.export.pending_sound_extract.take() {
            self.audio.run_extract(request, ctx);
            if let Some(status) = self.audio.status.clone() {
                self.model.set_status(status);
            }
        }
        self.process_pending_tool_import(ctx);
    }

    /// Clear the status line once its message has been up for a while.
    ///
    /// Runs after the worker drain so a message set this frame is timed from
    /// this frame. Progress states are rendered from their own fields rather
    /// than from `status`, so expiring it never blanks a running scan.
    pub(in crate::app) fn expire_status(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        // The same words raised again restart the time, not just new words.
        if !self.model.status.is_same_message(&self.status_shown) {
            self.status_shown.clone_from(&self.model.status);
            self.status_changed_at = now;
        }
        if self.model.status.is_empty() {
            return;
        }
        let elapsed = now - self.status_changed_at;
        if elapsed >= STATUS_LINGER_SECS {
            self.model.clear_status();
            self.status_shown.clear();
        } else {
            // Nothing else may be animating, so ask for the frame that will
            // do the clearing rather than waiting for the next interaction.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                STATUS_LINGER_SECS - elapsed,
            ));
        }
    }

    pub(in crate::app) fn run_deferred_file_action(&mut self, ctx: &egui::Context) {
        // A save, poke or close reads the tags as they stand, so every field
        // still holding a typed change commits first. Usually the pass that
        // queued the action already committed it; but a window that is
        // minimized runs no UI pass at all, and the close is decided here.
        if self.editor.deferred_file_action.is_some() {
            self.commit_drafts(DraftFlush::All);
        }
        let Some((kit, action)) = self.editor.deferred_file_action.take() else {
            return;
        };
        // Worker results are handled between the frame that queued the action
        // and this one, and some move focus to another kit. The save, poke or
        // close acts on the kit it was asked for in, or not at all. Every
        // close names its own target (the app, a kit, or a kit's tabs), so it
        // goes ahead whichever kit is active.
        let names_its_target = matches!(action, DeferredFileAction::Close(_));
        match self.model.resolve_kit(kit) {
            Some(index) if index != self.model.active && !names_its_target => self.focus_kit(index),
            Some(_) => {}
            None if names_its_target => {}
            None => {
                self.model.warning("The editing kit this was asked for in has closed.");
                return;
            }
        }
        match action {
            DeferredFileAction::SaveCurrentTag
                if self.model.prefs.enable_chimp
                    && self.views[self.model.kits[self.model.active].id].surface == KitSurface::Chimp =>
            {
                self.open_chimp_save_dialog(self.model.active)
            }
            DeferredFileAction::SaveCurrentTag => self.save_current_tag(ctx),
            DeferredFileAction::SaveCurrentTagAs => self.save_current_tag_as(),
            DeferredFileAction::SaveProject => {
                let (kit, now) = (self.model.active, ctx.input(|input| input.time));
                self.save_campaign_project_file(kit, now);
            }
            DeferredFileAction::SaveProjectAs => {
                let (kit, now) = (self.model.active, ctx.input(|input| input.time));
                self.save_campaign_project_file_as(kit, now);
            }
            DeferredFileAction::ExportMod => self.export_mod(),
            DeferredFileAction::ExtractAllContainerTags => {
                self.begin_extract_all_container_tags(ctx.clone())
            }
            DeferredFileAction::PokeCurrentTag => self.begin_poke_current_tag(&ctx.clone()),
            DeferredFileAction::Close(action) => {
                let action = self.scope_close_to_active_window(action);
                self.request_close_action(action, ctx);
            }
            DeferredFileAction::CloseCurrentTab
                if self.model.prefs.enable_chimp
                    && self.views[self.model.kits[self.model.active].id].surface == KitSurface::Chimp =>
            {
                if let Some(package) = self.model.kits[self.model.active].chimp.selected_package.clone() {
                    let kit = self.model.active;
                    if !self.close_chimp_package(kit, &package) {
                        self.model.warning("Save or discard modified Chimp packages before closing them.");
                    }
                }
            }
            DeferredFileAction::CloseCurrentTab => {
                if let Some(key) = self.model.kits[self.model.active].selected_key.clone() {
                    let kit = self.model.kits[self.model.active].id;
                    self.request_close_action(PendingCloseAction::Tab { kit, key }, ctx);
                }
            }
        }
    }

    /// Write every kit's keyword sidecar that has unsaved changes. Every kit,
    /// not just the active one: a background kit's sidecar can be dirty from
    /// edits made before the user switched away. Run with a frame's logic, so
    /// it also happens while the window is minimized, and on exit; it used to
    /// run only in a UI pass, and keywords edited just before minimizing or
    /// quitting were never written.
    pub(in crate::app) fn save_keyword_sidecars(&mut self) {
        let mut keyword_notice = None;
        for kit in &mut self.model.kits {
            kit.keywords.save_if_dirty();
            if let Some(notice) = kit.keywords.take_notice() {
                keyword_notice = Some(notice);
            }
        }
        // Runs every frame, so read before reaching through the `Arc`: with the
        // browser's tables holding a clone, `Arc::make_mut` would copy the whole catalog
        // per frame whether or not anything had changed.
        if self.model.keyword_catalog.is_dirty() {
            self.model.keyword_catalog_mut().save_if_dirty();
        }
        if self.model.keyword_catalog.has_notice() {
            // The catalog's problem is still the latest word on the status line, as it was
            // before the guard above.
            keyword_notice = self.model.keyword_catalog_mut().take_notice().or(keyword_notice);
        }
        if let Some(notice) = keyword_notice {
            self.model.error(notice);
        }
    }

    pub(in crate::app) fn defer_file_action(
        &mut self,
        action: DeferredFileAction,
        ctx: &egui::Context,
    ) {
        surrender_keyboard_focus(ctx);
        self.editor.deferred_file_action = Some((self.model.active_kit_id(), action));
        // It runs at the start of the next frame, which a window with
        // nothing else to do would otherwise never draw.
        ctx.request_repaint();
    }

    /// Installs the theme the preferences choose for the appearance in use,
    /// and forgets the icon images a theme change left behind.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let (id, slot) = self.model.prefs.active_theme(ctx.system_theme());
        if let Some(status) = crate::app::ui_kit::apply_theme(id, slot) {
            self.model.warning(status);
        }
        crate::app::ui_kit::forget_icon_images(ctx);
    }

    /// Close All Tabs closes the tabs of the window it was picked in: for a
    /// kit whose tabs are in more than one window, the tabs in the active one,
    /// as their group. Any other close is left as it is.
    pub(in crate::app) fn scope_close_to_active_window(&self, action: PendingCloseAction) -> PendingCloseAction {
        let PendingCloseAction::AllTabs { kit } = action else {
            return action;
        };
        let trees = &self.views[kit].tag_trees;
        if trees.iter().filter(|(_, tree)| !tree.is_empty()).count() <= 1 {
            return action;
        }
        let window = self.windows.active_id();
        let keys = self.window_tabs(window).into_iter()
            .find(|(tabs_kit, _)| *tabs_kit == kit)
            .map(|(_, keys)| keys)
            .unwrap_or_default();
        PendingCloseAction::TabGroup { kit, keys, keep: None }
    }

    /// What a frame sets up once, for every window: zoom, theme and visuals,
    /// the preferences free functions read, the entry index, and the kits'
    /// layout in the windows.
    fn prepare_app_frame(&mut self, ctx: &egui::Context) {
        ctx.set_zoom_factor(self.model.prefs.ui_scale);
        self.handle_pixels_per_point_change(ctx);
        self.maybe_refresh_entry_index(&ctx.clone());
        self.apply_theme(ctx);
        ctx.set_theme(egui_theme());
        // Pushed the same way and for the same reason as the theme: the two
        // halves of the angle conversion are free functions on opposite sides
        // of the frame, and neither can reach `Baboon`.
        crate::core::format::set_angles_in_degrees(self.model.prefs.angles_in_degrees);
        ctx.set_visuals(foundation_visuals());
        set_combo_scroll_cycle_enabled(ctx, self.model.prefs.scroll_to_cycle_dropdowns);
        apply_scroll_speed(ctx, self.model.prefs.scroll_speed);
        set_zoom_speed(ctx, self.model.prefs.zoom_speed);
        // Kits opened or closed since the last frame, in every window.
        self.sync_kit_tree();
        self.close_empty_windows();
        // Last frame's drag off a window, for the window under it to show.
        self.shell.cross_drag_shown = self.shell.cross_drag.take();
    }

    /// One window's frame: it becomes the active window when it has the
    /// keyboard or is pressed in, takes its own input (each OS window gets
    /// its own keys, drops and wheel), then draws its menu bar, status bar,
    /// terminal and kits. The active window also draws the app's dialogs.
    pub(in crate::app) fn draw_window(&mut self, ui: &mut egui::Ui, window: WindowId) {
        let ctx = &ui.ctx().clone();
        let screen_rect = ctx.input(|input| input.viewport().inner_rect);
        if let Some(open) = self.windows.get_mut(window) {
            open.screen_rect = screen_rect;
        }
        let focused = ctx.input(|input| input.viewport().focused) == Some(true);
        let pressed = ctx.input(|input| input.pointer.any_pressed());
        if (focused || pressed) && self.windows.active_id() != window {
            self.activate_window(window);
        }
        if window != self.windows.root_window().unwrap_or(window)
            && ctx.input(|input| input.viewport().close_requested())
        {
            self.request_window_close(window, ctx);
        }
        self.take_window_input(ctx);

        let menu = self.menu_state(ctx);
        let active = self.model.kits[self.model.active].id;
        draw_menu_bar(&cx!(self, ctx), ui, &menu, &mut self.views[active]);
        draw_status_bar(
            &cx!(self, ctx),
            ui,
            self.export.container_dump_job.as_ref(),
            self.tag_ops.folder_refactor.as_ref(),
            self.shell.available_update(),
        );
        // Terminal panel — rendered AFTER status so it sits above it.
        let active = self.model.kits[self.model.active].id;
        draw_terminal_panel(&cx!(self, ctx), ui, &mut self.views[active]);
        set_window_work_area(ctx, ui.available_rect_before_wrap());

        // Before the kits draw: their folders can't reach the model to say
        // whether a drag from another kit can be copied in.
        crate::app::import::note_kit_drops(&self.model, ctx);
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(chrome_bar()).inner_margin(egui::Margin {
                top: 6, ..egui::Margin::ZERO
            }))
            .show(ui, |ui| {
                self.draw_workspace_tiles(ui, ctx, window);
            });
        self.paint_drop_target(ctx, window);
        crate::app::browser::drag_move::draw_drag_label(ctx);
        if self.windows.active_id() == window {
            crate::app::editor::draw_sound_mini_player(&cx!(self, ctx), &self.audio);
        }
        self.draw_auxiliary_windows(ctx, window);
        end_wheel_gesture(ctx);
        crate::app::ui_kit::autoscroll::draw_blocker(ui);
    }

    /// Make `window` the one actions land on, and its front kit the active
    /// kit, so the menus, shortcuts and save prompt act on what it shows.
    pub(in crate::app) fn activate_window(&mut self, window: WindowId) {
        self.windows.activate(window);
        // A dialog opened from here on shows in this window.
        self.dialogs.opening_window = self.windows.active_id();
        let Some(open) = self.windows.get(window) else {
            return;
        };
        if let Some(index) = open.front_kit().and_then(|kit| self.model.kit_index(kit)) {
            self.focus_kit(index);
        }
    }

    /// The app's setup and one window's input, as a frame of the root window
    /// takes them, for tests that drive a frame's input by hand.
    #[cfg(test)]
    pub(in crate::app) fn prepare_root_frame(&mut self, ctx: &egui::Context) {
        self.prepare_app_frame(ctx);
        self.take_window_input(ctx);
    }

    /// One window's input, read in its viewport: the browser's keys, the
    /// shortcuts, files dropped on it, and a drag ending on Sapien's window.
    fn take_window_input(&mut self, ctx: &egui::Context) {
        // Opened before any pane draws and settled after the last one, so a
        // dropdown can only claim a gesture on the frame it began.
        begin_wheel_gesture(ctx);
        // A folder move or rename is rewriting tags on disk. Nothing may edit,
        // save or open them until it lands, so no shortcut or dropped file is
        // taken, and no text field keeps the keyboard.
        if self.tag_ops.folder_refactor.is_some() {
            surrender_keyboard_focus(ctx);
            return;
        }
        // After the lock: the lock is an area, not a modal, and the focus it
        // takes leaves egui wanting no keyboard, so the browser's own keys
        // (F5, Alt+Up, and on the first locked frame Enter or Delete) would
        // still reach it.
        self.handle_browser_selection_input(ctx);
        let shortcuts = pressed_shortcuts(ctx);
        let shortcuts = shortcuts.into_iter().filter(|_| !self.shell.home_open).collect::<Vec<_>>();
        // Save, close and poke act on the tags as they stand. Giving up the
        // focused field now, before any pane draws, lets it see the loss and
        // commit on this pass; given up when the action is applied, after
        // the draw, the field committed a frame after the save had run.
        if shortcuts.iter().any(|action| matches!(action, AppAction::Defer(_))) {
            surrender_keyboard_focus(ctx);
        }
        for action in shortcuts {
            // Opened now, before Find refreshes and draws below; applied with
            // the frame's commands, it opened a frame late.
            if matches!(action, AppAction::OpenFind | AppAction::OpenReplace) {
                self.open_find_with_mode(matches!(action, AppAction::OpenReplace), ctx);
            } else {
                self.commands.send(action);
            }
        }
        self.refresh_find(ctx);
        let dropped_paths = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect::<Vec<_>>()
        });
        if !dropped_paths.is_empty() {
            self.open_dropped_files(dropped_paths, &ctx.clone());
        }
        // The other direction: a browser drag that ends on Sapien's window.
        self.track_kit_tool_drop(ctx);
    }

    /// The app's dialogs that show in `window` (each in the window it was
    /// opened from), and the lock a folder operation holds over every window.
    /// The active window also draws a folder merge's review.
    fn draw_auxiliary_windows(&mut self, ctx: &egui::Context, window: WindowId) {
        let active = self.windows.active_id();
        if window == active {
            self.diff_expanded_mod_export_rows(ctx);
            // Walk any expanded rows whose fields are not known yet before the
            // window reads them.
            self.refresh_ref_jump_occurrences(ctx);
        }
        let open_windows = self.windows.ids();
        self.dialogs.draw_in(&cx!(self, ctx), &app_reads!(self), window, active, &open_windows);
        // While a review is open, it is what the user sees and answers; the
        // lock returns once the operation runs.
        let reviewing = self.tag_ops.folder_merge.as_ref()
            .is_some_and(|merge| merge.review.is_some() || merge.items_preview.is_some());
        if !reviewing {
            // A port's Cancel is the port's own; a folder operation's is its merge's.
            let port = self.dialogs.get::<crate::app::import::TagImportDialog>()
                .and_then(|dialog| dialog.copy.cancel.clone());
            let control = self.tag_ops.folder_merge.as_ref().map(|merge| merge.control.clone()).or(port);
            draw_folder_refactor_lock(ctx, self.tag_ops.folder_refactor.as_ref(), control.as_deref());
        }
        let phase = self.tag_ops.folder_refactor.as_ref().map(|progress| progress.phase.as_str());
        if let Some(merge) = &mut self.tag_ops.folder_merge
            && reviewing && window == active {
                crate::app::tag_ops::folder_merge_review::draw(ctx, merge, phase);
                if merge.items_preview.is_some() {
                    ctx.request_repaint_after(PROGRESS_REPAINT);
                }
            }
    }

}

pub(in crate::app) fn recent_folder_menu_label(path: &Path) -> String {
    const MAX_CHARS: usize = 54;
    let text = path.display().to_string();
    let count = text.chars().count();
    if count <= MAX_CHARS {
        return text;
    }
    let keep = MAX_CHARS.saturating_sub(3);
    let tail = text
        .chars()
        .rev()
        .take(keep)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    format!("...{tail}")
}

fn terminal_line_text(line: &TerminalLineEntry) -> RichText {
    let text = RichText::new(&line.text).color(terminal_line_color(line.severity));
    if terminal_line_is_strong(line.severity) {
        text.font(bold_font(13.0)).strong()
    } else {
        text.monospace().font(FontId::monospace(13.0))
    }
}

/// The terminal's output lines, scrolled.
///
/// Only the lines in view are laid out and drawn. The rest are placed by
/// their wrapped heights, which each line keeps for the width it was last
/// wrapped at: a width change re-measures once, an appended line measures
/// itself. Drawing every line as a label, up to the 20,000 kept, cost 4.5 ms
/// a frame in a release build.
pub(in crate::app) fn draw_terminal_output(
    ui: &mut Ui,
    lines: &[TerminalLineEntry],
    want_scroll_bottom: bool,
) {
    let gap = ui.spacing().item_spacing.y;
    crate::app::ScrollArea::vertical()
        .id_salt("terminal_output")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.visuals_mut().override_text_color = None;
            ui.set_min_width(ui.available_width());
            let width = ui.available_width();
            let height_of = |line: &TerminalLineEntry| match line.wrapped.get() {
                Some((at, height)) if at == width => height,
                _ => {
                    let height = egui::WidgetText::from(terminal_line_text(line))
                        .into_galley(ui, Some(egui::TextWrapMode::Wrap), width, TextStyle::Body)
                        .size()
                        .y;
                    line.wrapped.set(Some((width, height)));
                    height
                }
            };
            // Where each line starts, from the top of the content.
            let mut top = 0.0;
            let mut first = None;
            let mut first_top = 0.0;
            let mut last = 0;
            for (index, line) in lines.iter().enumerate() {
                let bottom = top + height_of(line);
                if first.is_none() && bottom >= viewport.min.y {
                    first = Some(index);
                    first_top = top;
                }
                if top <= viewport.max.y {
                    last = index + 1;
                }
                top = bottom + gap;
            }
            let total = (top - gap).max(0.0);
            ui.set_height(total);
            let origin = ui.max_rect().top();
            if let Some(first) = first {
                let rect = egui::Rect::from_x_y_ranges(
                    ui.max_rect().x_range(),
                    origin + first_top..=origin + total,
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    ui.skip_ahead_auto_ids(first);
                    for line in &lines[first..last.max(first)] {
                        #[cfg(test)]
                        tests::LINES_BUILT.with(|built| built.set(built.get() + 1));
                        ui.add(egui::Label::new(terminal_line_text(line)).wrap());
                    }
                });
            }
            if want_scroll_bottom {
                let bottom = egui::Rect::from_x_y_ranges(
                    ui.max_rect().x_range(),
                    origin + total..=origin + total,
                );
                ui.scroll_to_rect(bottom, Some(egui::Align::BOTTOM));
            }
        });
}

/// The status bar: the status line, index and job progress, the update
/// link and the workspace's project.
pub(in crate::app) fn draw_status_bar(
    cx: &Ctx,
    ui: &mut egui::Ui,
    container_dump: Option<&ContainerDumpJob>,
    folder_refactor: Option<&FolderRefactorUiState>,
    available_update: Option<&UpdateCheckResult>,
) {
    let ctx = &ui.ctx().clone();
    let bar = egui::Panel::bottom("status")
        .frame(Frame::NONE.fill(status_bar()).inner_margin(egui::Margin {
            left: 6,
            right: 6,
            top: 2,
            bottom: 2,
        }))
        .show(ui, |ui| {
            // Text the bar does not colour itself is the bar's own.
            ui.visuals_mut().override_text_color = Some(status_bar_text());
            // Anchored to the right edge, out of the way of the status text
            // and the progress bars that share this row. The status line
            // expires on a timer, so an update found by the silent startup
            // check would otherwise scroll past unread; this link stays until
            // the next check clears it.
            let update = available_update;
            // Which `.baboon` this workspace's changes belong to, and where
            // they are actually being kept. Autosave and Save write different
            // files, and a workspace that has never been saved writes only the
            // recovery file — none of which was visible anywhere before.
            let project = cx
                .model.current_source_is_campaign_project_capable(cx.model.active)
                .then(|| cx.model.kits[cx.model.active].project.active.as_ref())
                .flatten()
                // A workspace with neither a project file nor a stash has
                // nothing to say here, and saying it anyway on every
                // Campaign Evolved kit would just be furniture.
                .filter(|project| {
                    project.project_path.is_some() || !project.overlays.is_empty()
                })
                .map(|project| (format!("Project: {}", project.label()), project));
            // An explicit colour beats the app-wide `override_text_color`,
            // which would otherwise flatten both this and the link colour to
            // ordinary body text. `strong()` only brightens; the weight comes
            // from the bold family, at the body size of the row it sits in.
            let update_label = update.map(|update| {
                RichText::new(format!("Update available: {}", update.short_name()))
                    .font(bold_font(12.0))
                    .color(good_news())
            });
            let project_label = project
                .as_ref()
                .map(|(label, _)| RichText::new(label).small().color(subtle_dark()));
            ui.horizontal(|ui| {
                ui.label(RichText::new("Status").strong());


                ui.separator();
                if cx.model.kits[cx.model.active].scanning_entries {
                    let progress = cx.model.kits[cx.model.active].index_jobs.entry_progress.as_ref();
                    let label = progress
                        .map(|progress| progress.label.as_str())
                        .unwrap_or("Indexing tags...");
                    ui.label(RichText::new(label).strong());
                    if let Some(progress) = progress {
                        draw_index_progress_bar(ui, 260.0, Some(progress.fraction()), &progress.text());
                    }
                } else if cx.model.kits[cx.model.active].index_jobs.building_references {
                    let progress = cx.model.kits[cx.model.active]
                        .index_jobs
                        .reference_progress
                        .as_ref();
                    let label = progress
                        .map(|progress| progress.label.as_str())
                        .unwrap_or("Building reference index...");
                    ui.label(RichText::new(label).strong());
                    if let Some(progress) = progress {
                        draw_index_progress_bar(ui, 260.0, Some(progress.fraction()), &progress.text());
                    }
                } else {
                    let room = status_text_room(
                        ui,
                        [update_label.clone(), project_label.clone()],
                        container_dump.is_some(),
                        folder_refactor.is_some(),
                    );
                    status_text_label(ui, &cx.model.status, room);
                }
                // Beside the progress, not instead of it: a status raised
                // during a long index build (a save's result, a worker's
                // error) used to be hidden, then expired unseen.
                let kit = &cx.model.kits[cx.model.active];
                if (kit.scanning_entries || kit.index_jobs.building_references)
                    && !cx.model.status.is_empty()
                {
                    ui.separator();
                    let room = status_text_room(
                        ui,
                        [update_label.clone(), project_label.clone()],
                        container_dump.is_some(),
                        folder_refactor.is_some(),
                    );
                    status_text_label(ui, &cx.model.status, room);
                }
                // Additive rather than part of the chain above: the
                // extraction outlives whatever the user does next, and its
                // bar is the only place a cancel is reachable from.
                if let Some(job) = container_dump {
                    let (fraction, done, total) = (job.fraction(), job.done, job.total);
                    let remaining = job.remaining();
                    ui.separator();
                    ui.label(RichText::new("Extracting tags").strong())
                        // Where it is writing. The folder was chosen minutes
                        // ago in a native dialog and is nowhere else on
                        // screen once the confirm has closed.
                        .on_hover_text(format!("Writing to {}", job.output.display()));
                    draw_index_progress_bar(
                        ui,
                        220.0,
                        Some(fraction),
                        &format!("{done} / {total} tags"),
                    );
                    if let Some(remaining) = remaining {
                        ui.label(
                            RichText::new(format!("{} left", format_remaining(remaining)))
                                .color(subtle_dark())
                                .small(),
                        );
                    }
                    if ui.small_button("Cancel").clicked() {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                    // A few times a second moves the bar and the estimate;
                    // every frame kept the app at full frame rate for the
                    // whole of a multi-minute extraction.
                    ctx.request_repaint_after(PROGRESS_REPAINT);
                }
                if let Some(progress) = folder_refactor {
                    ui.separator();
                    ui.label(RichText::new(&progress.label).strong());
                    ui.add(
                        folder_refactor_bar(progress)
                            .desired_width(180.0)
                            .text(RichText::new(&progress.phase).color(text_dark())),
                    );
                    // A few times a second picks up the phase and fraction
                    // the worker reports.
                    ctx.request_repaint_after(PROGRESS_REPAINT);
                }
                if update.is_some() || project.is_some() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let (Some(update), Some(label)) = (update, update_label) {
                            let hover = match update.channel {
                                UpdateChannel::Stable => "Open the release page on GitHub",
                                UpdateChannel::Development => {
                                    "Open the latest development build on GitHub"
                                }
                            };
                            ui.hyperlink_to(label, &update.release_url)
                                .on_hover_text(hover);
                        }
                        if let (Some((_, project)), Some(label)) = (project, project_label) {
                            // Built only while hovered: the bar draws every frame.
                            ui.label(label).on_hover_ui(|ui| {
                                ui.label(project_hover(project));
                            });
                        }
                    });
                }
            });
        });
    ui.painter().hline(bar.response.rect.x_range(), bar.response.rect.top() + 0.5,
        Stroke::new(1.0, chrome_edge()));
}

/// The hover text of the status bar's project label: the `.baboon` the
/// workspace belongs to, and the recovery file it autosaves to.
fn project_hover(project: &crate::app::mods::project::ActiveCampaignProject) -> String {
    let mut hover = match project.project_path.as_deref() {
        Some(path) => format!("Baboon project: {}", path.display()),
        None => "This workspace has no saved Baboon project yet — use \
                 File > Save Baboon Project"
            .to_owned(),
    };
    let _ = write!(hover, "\nAutosaved to {}", project.recovery_path.display());
    hover
}

/// How wide the status text may be: what is left of the row once the
/// right-anchored labels and any job bars that follow it have their room.
/// A label in a horizontal row does not wrap, so an unbounded one (an I/O
/// error with a full path) ran off the edge and under the update link.
fn status_text_room(
    ui: &Ui,
    right: [Option<RichText>; 2],
    container_dump: bool,
    folder_refactor: bool,
) -> f32 {
    let spacing = ui.spacing().item_spacing.x;
    let right_width: f32 = right
        .into_iter()
        .flatten()
        .map(|text| {
            egui::WidgetText::from(text)
                .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                .size()
                .x
                + spacing
        })
        .sum();
    // The job bars' widths as drawn below, with room for their labels.
    const JOB_LABEL_ROOM: f32 = 160.0;
    let jobs = f32::from(u8::from(container_dump)) * (220.0 + JOB_LABEL_ROOM + 60.0)
        + f32::from(u8::from(folder_refactor)) * (180.0 + JOB_LABEL_ROOM);
    (ui.available_width() - right_width - jobs - 2.0 * spacing).max(0.0)
}

/// The status text, cut to `room` with an ellipsis; a cut label shows the
/// whole text on hover. A caution or a failure takes its kind's colour;
/// anything else is the bar's own text.
fn status_text_label(ui: &mut Ui, status: &Status, room: f32) {
    let text = match status.kind() {
        StatusKind::Info => RichText::new(status.text()),
        StatusKind::Warning => RichText::new(status.text()).color(status_bar_warning_text()),
        StatusKind::Error => RichText::new(status.text()).color(status_bar_error_text()),
    };
    ui.allocate_ui(egui::vec2(room, ui.available_height()), |ui| {
        ui.add(egui::Label::new(text).truncate());
    });
}

/// A folder operation's progress bar. A phase that reports no fraction
/// shows a still, empty bar under its phase text rather than egui's animated
/// one, which asks for a frame on every frame while it shows: with the lock
/// up, that redrew the whole window at full rate for the length of the phase.
fn folder_refactor_bar(progress: &FolderRefactorUiState) -> egui::ProgressBar {
    egui::ProgressBar::new(progress.progress.map_or(0.0, |value| value.clamp(0.0, 1.0)))
}

/// "Please wait" while the active workspace indexes its tags or their
/// references. Opened when an index job starts and closed when it ends; between
/// jobs of its own it stays open and draws nothing.
pub(in crate::app) struct IndexingNotice;

impl Dialog for IndexingNotice {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        if cx.model.kits[cx.model.active].scanning_entries
            || cx.model.kits[cx.model.active]
                .index_jobs
                .references_for_entry_index
        {
            let mut open = true;
            let mut hide_notice = false;
            WindowHeader::new("Indexing").icon(ButtonIcon::Search).close(&mut open)
                .width(window_width(ctx, 420.0)).gap(12.0).show(ctx, |window| window
                .id(egui::Id::unique("indexing_notice_window"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .frame(Frame::window(&ctx.global_style())),
                |ui| {
                    ui.label("Please wait until indexing is completed for best compatibility.");
                    ui.add_space(8.0);
                    if cx.model.kits[cx.model.active].scanning_entries {
                        let progress = cx.model.kits[cx.model.active]
                            .index_jobs
                            .entry_progress
                            .as_ref();
                        let label = progress
                            .map(|progress| progress.label.as_str())
                            .unwrap_or("Indexing tags...");
                        ui.label(RichText::new(label).strong());
                        if let Some(progress) = progress {
                            draw_index_progress_bar(ui, 330.0, Some(progress.fraction()), &progress.text());
                        }
                    } else if cx.model.kits[cx.model.active]
                        .index_jobs
                        .references_for_entry_index
                    {
                        ui.label(RichText::new("Building reference index...").strong());
                        if let Some(progress) = cx.model.kits[cx.model.active]
                            .index_jobs
                            .reference_progress
                            .as_ref()
                        {
                            draw_index_progress_bar(ui, 330.0, Some(progress.fraction()), &progress.text());
                        } else {
                            draw_index_progress_bar(
                                ui,
                                330.0,
                                None,
                                "Scanning tag dependencies...",
                            );
                        }
                    }
                    ui.add_space(8.0);
                    popup_footer(ui, |ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_text_button(ui, ButtonIcon::Closed, "Hide", true).clicked() { hide_notice = true; }
                        });
                    });
                });
            return open && !hide_notice;
        }
        true
    }
}

/// The terminal panel, when the active kit has it open.
pub(in crate::app) fn draw_terminal_panel(
    cx: &Ctx,
    ui: &mut egui::Ui,
    view: &mut KitView,
) {
    if view.terminal.open {
        let work_dir_label = view
            .terminal.work_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        egui::Panel::bottom("terminal")
            .resizable(true)
            .default_size(180.0)
            .size_range(90.0..=600.0)
            .frame(
                Frame::NONE
                    .fill(foundation_group_bg())
                    .inner_margin(egui::Margin {
                        left: 6,
                        right: 6,
                        top: 4,
                        bottom: 4,
                    }),
            )
            .show(ui, |ui| {
                // Header pinned to the top of the panel.
                egui::Panel::top("terminal_header")
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(RichText::new("Terminal").color(text_dark()));
                            ui.small(
                                RichText::new(&work_dir_label)
                                    .color(subtle_dark())
                                    .monospace(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("×").on_hover_text("Close terminal").clicked()
                                    {
                                        cx.send(KitsCommand::CloseTerminal);
                                    }
                                    if icon_button(
                                        ui,
                                        ButtonIcon::Clear,
                                        "Clear terminal",
                                        true,
                                        text_dark(),
                                    )
                                    .clicked()
                                    {
                                        cx.send(KitsCommand::ClearTerminal);
                                    }
                                    let open_log_enabled =
                                        view.terminal.last_log_path.is_some();
                                    let mut open_log_button = ui.add_enabled(
                                        open_log_enabled,
                                        egui::Button::new(
                                            RichText::new("Open full log").small(),
                                        ),
                                    );
                                    if let Some(path) = view.terminal.last_log_path.as_ref() {
                                        open_log_button = open_log_button
                                            .on_hover_text(path.display().to_string());
                                    }
                                    if open_log_button.clicked()
                                        && let Some(path) = view.terminal.last_log_path.clone()
                                        && let Err(error) = open_terminal_log(&path)
                                    {
                                        cx.set_status(Status::error(error));
                                    }
                                    if view.terminal.running {
                                        if view.terminal.process.is_some()
                                            && ui.small_button("Stop").clicked()
                                        {
                                            cx.send(KitsCommand::StopTerminal);
                                        }
                                        let running_label = view
                                            .terminal
                                            .running_command
                                            .as_deref()
                                            .unwrap_or("running...");
                                        // Cut to the room left beside the
                                        // buttons: a long `tool` command line
                                        // otherwise grew over the title.
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(running_label)
                                                    .color(subtle_dark())
                                                    .monospace()
                                                    .small(),
                                            )
                                            .truncate(),
                                        );
                                    }
                                },
                            );
                        });
                        ui.add_space(2.0);
                    });

                // Input row pinned to the bottom of the panel.
                egui::Panel::bottom("terminal_input")
                    .frame(Frame::NONE)
                    .show(ui, |ui| {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(">").monospace().color(subtle_dark()));
                            // Reserve a fixed width for the Run button on
                            // the right; the TextEdit fills the rest. (Do
                            // NOT wrap the button in a right_to_left layout
                            // — that consumes all remaining width and leaves
                            // nothing for the input field.)
                            let button_w = 52.0;
                            let text_w = (ui.available_width() - button_w - 8.0).max(40.0);
                            let resp = ui.add_enabled(
                                !view.terminal.running,
                                crate::app::ui_kit::singleline_text_edit(&mut view.terminal.input)
                                    .desired_width(text_w)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text(placeholder_text("tool <command> …")),
                            );
                            if view.terminal.refocus_input && !view.terminal.running {
                                resp.request_focus();
                                view.terminal.refocus_input = false;
                            }
                            let run_clicked = ui
                                .add_enabled(!view.terminal.running, egui::Button::new("Run"))
                                .clicked();
                            let enter = lost_focus_once(&resp)
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if resp.has_focus() && !view.terminal.running {
                                let recall = ui.input(|i| {
                                    if i.key_pressed(egui::Key::ArrowUp) {
                                        -1
                                    } else if i.key_pressed(egui::Key::ArrowDown) {
                                        1
                                    } else {
                                        0
                                    }
                                });
                                if recall != 0 {
                                    view.terminal.recall_history(recall);
                                    resp.request_focus();
                                }
                            }
                            if run_clicked || enter {
                                cx.send(KitsCommand::RunTerminalInput);
                                // Refocus the input so the user can keep typing.
                                resp.request_focus();
                            }
                        });
                    });

                // Output fills the remaining center space. The CentralPanel
                // bounds the scroll area exactly, so there's no available_height
                // feedback to fight the resize handle.
                egui::CentralPanel::default()
                    .frame(
                        Frame::NONE
                            .fill(terminal_bg())
                            .inner_margin(egui::Margin {
                                left: 6,
                                right: 6,
                                top: 4,
                                bottom: 4,
                            }),
                    )
                    .show(ui, |ui| {
                        let want_scroll_bottom = view.terminal.scroll_to_bottom;
                        view.terminal.scroll_to_bottom = false;
                        draw_terminal_output(ui, &view.terminal.lines, want_scroll_bottom);
                    });
            });
    }
}

/// While a folder move or rename runs, cover the whole window with a layer
/// that takes every click, drag and scroll, and show its progress on it.
///
/// The job rewrites tags on disk from a snapshot taken when it started; an
/// edit, save or second refactor in the meantime would be overwritten or
/// would race it. Drawn last and in the foreground so no window or panel
/// sits above it.
/// A folder-operation lock's title, icon and the line under its progress
/// bar, by what the lock is for.
fn folder_lock_presentation(progress: &FolderRefactorUiState) -> (&str, ButtonIcon, &'static str) {
    match progress.kind {
        LockKind::Move => ("Moving Tag", ButtonIcon::FolderClosed, FOLDER_LOCK_NOTE),
        LockKind::Rename => ("Renaming Tag", ButtonIcon::FolderClosed, FOLDER_LOCK_NOTE),
        LockKind::Folder => (&progress.label, ButtonIcon::FolderClosed, FOLDER_LOCK_NOTE),
        // Preparing the bulk delete review only reads; say so, so it doesn't
        // look like the delete has already started.
        LockKind::DeleteReview => (
            &progress.label,
            ButtonIcon::Garbage,
            "Finding the tags that reference these items. Nothing is deleted until you confirm.",
        ),
        LockKind::Port => (
            &progress.label,
            ButtonIcon::Port,
            "Baboon is locked until the port finishes. Cancel takes out every tag ported so far.",
        ),
        LockKind::UndoPort => (&progress.label, ButtonIcon::Port, "Baboon is locked until the port is undone."),
    }
}

const FOLDER_LOCK_NOTE: &str = "Baboon is locked until the folder operation finishes.";

pub(in crate::app) fn draw_folder_refactor_lock(ctx: &egui::Context, folder_refactor: Option<&FolderRefactorUiState>, control: Option<&crate::app::tag_ops::folder_merge_review::MergeControl>) {
    let Some(progress) = folder_refactor else {
        return;
    };
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("folder_refactor_lock"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _) =
                ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
            ui.painter()
                .rect_filled(rect, 0.0, modal_scrim());
            let panel = egui::Rect::from_center_size(rect.center(), egui::vec2(window_width(ctx, 460.0), if control.is_some_and(|control| !control.is_applying()) { 210.0 } else { 160.0 }));
            ui.scope_builder(egui::UiBuilder::new().max_rect(panel), |ui| {
                Frame::window(&ctx.global_style()).show(ui, |ui| {
                    ui.set_width(panel.width());
                    let (title, icon, note) = folder_lock_presentation(progress);
                    WindowHeader::new(title).icon(icon).gap(4.0).draw(ui);
                    ui.add(folder_refactor_bar(progress).text(RichText::new(&progress.phase).color(text_dark())));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(note)
                        .color(subtle_dark())
                        .small(),
                    );
                    if let Some(control) = control.filter(|control| !control.is_applying()) {
                        ui.add_space(12.0);
                        popup_footer(ui, |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_text_button(ui, ButtonIcon::Clear, if control.cancelled() { "Cancelling…" } else { "Cancel" }, !control.cancelled()).clicked() { control.cancel(); }
                            });
                        });
                    }
                });
            });
        });
    ctx.request_repaint_after(PROGRESS_REPAINT);
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use super::*;
    use crate::app::editor::{ColorPopupWindow, MaterialColorPopup};

    thread_local! {
        /// Output lines laid out. egui skips painting offscreen labels by
        /// itself, so the painted text alone cannot show that the pane lays
        /// out only what is in view.
        pub(in crate::app) static LINES_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn lines(count: usize) -> Vec<TerminalLineEntry> {
        (0..count)
            .map(|index| {
                TerminalLineEntry::new(format!(
                    "{index}: tool.exe: importing C:\\Halo\\tags\\objects\\weapons\\rifle_{index}\\\
                     render\\rifle_{index}.render_model from data\\objects\\weapons ... done"
                ))
            })
            .collect()
    }

    fn frame(
        ctx: &egui::Context,
        lines: &[TerminalLineEntry],
        bottom: bool,
    ) -> std::time::Duration {
        let started = std::time::Instant::now();
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_terminal_output(ui, lines, bottom);
                });
            },
        );
        started.elapsed()
    }

    /// The text of every line painted in a frame.
    fn painted(ctx: &egui::Context, lines: &[TerminalLineEntry], bottom: bool) -> Vec<String> {
        LINES_BUILT.with(|built| built.set(0));
        let output = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 300.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_terminal_output(ui, lines, bottom);
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// Only the lines in view are drawn, and they are the right ones: the
    /// top of the output when opened, the end of it after scrolling there.
    #[test]
    fn the_terminal_draws_the_lines_in_view() {
        let lines = lines(20_000);
        let starts =
            |painted: &[String], prefix: &str| painted.iter().any(|text| text.starts_with(prefix));

        let top = painted(&egui::Context::default(), &lines, false);
        assert!(starts(&top, "0: ") && !starts(&top, "19999: "));
        let built = LINES_BUILT.with(std::cell::Cell::get);
        assert!(built < 100, "laid out {built} of 20,000 lines");

        let ctx = egui::Context::default();
        // Scrolling animates over frames; land in one.
        ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        painted(&ctx, &lines, true);
        // Three frames, each painted (`.map(..).last()` style shortcuts can skip
        // the side effects of all but the last).
        let mut bottom = Vec::new();
        for _ in 0..3 {
            bottom = painted(&ctx, &lines, false);
        }
        assert!(starts(&bottom, "19999: "), "the last line is in view");
        assert!(!starts(&bottom, "0: "));
        let built = LINES_BUILT.with(std::cell::Cell::get);
        assert!(built < 100, "laid out {built} of 20,000 lines");
    }

    /// Frame time with a full terminal. Run with `--release --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn bench_terminal_frame() {
        let lines = lines(20_000);
        let ctx = egui::Context::default();
        for index in 0..6 {
            eprintln!("frame {index}: {:?}", frame(&ctx, &lines, index == 0));
        }
    }

    // While a folder move or rename rewrites tags on disk, nothing under the lock
    // takes a click and no shortcut runs. Each check has an unlocked control that
    // must disagree, so a lock that blocked nothing would fail here.

    fn app(locked: bool) -> Baboon {
        let mut app = Baboon::assemble(
            &egui::Context::default(),
            crate::app::shell::window_state::WindowStateTracker::for_test(),
            &GuiPrefs::default(),
            None,
            TagNameIndex::default(),
            None,
        );
        if locked {
            app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                kind: crate::app::shell::LockKind::Folder,
                label: "Renaming creep to shadow".to_owned(),
                phase: "Moving files".to_owned(),
                progress: Some(0.5),
            });
        }
        app
    }

    fn input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        }
    }

    /// Click a button drawn beneath the lock layer; whether it saw the click.
    fn button_sees_click(locked: bool) -> bool {
        let mut app = app(locked);
        let ctx = egui::Context::default();
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let clicked = std::cell::Cell::new(false);
        let frame = |events: Vec<egui::Event>, app: &mut Baboon| {
            let _ = crate::app::run_ui_test(&ctx, input(events), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.button("Save");
                    rect.set(response.rect);
                    clicked.set(clicked.get() | response.clicked());
                });
                draw_folder_refactor_lock(&ctx, app.tag_ops.folder_refactor.as_ref(), None);
            });
        };
        frame(Vec::new(), &mut app);
        let pos = rect.get().center();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(pos)], &mut app);
        frame(vec![press(true)], &mut app);
        frame(vec![press(false)], &mut app);
        frame(Vec::new(), &mut app);
        clicked.get()
    }

    #[test]
    fn the_lock_swallows_clicks_meant_for_the_app_beneath() {
        assert!(
            button_sees_click(false),
            "control: the click lands unlocked"
        );
        assert!(!button_sees_click(true), "the lock must take the click");
    }

    /// Press Ctrl+S; whether a save was queued.
    fn ctrl_s_queues_save(locked: bool) -> bool {
        let mut app = app(locked);
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(
            &ctx,
            input(vec![egui::Event::Key {
                key: egui::Key::S,
                physical_key: None,
                pressed: true,
                repeat: false,
                // As Windows reports Ctrl: `command` set with it.
                modifiers: egui::Modifiers::CTRL.plus(egui::Modifiers::COMMAND),
            }]),
            |_| {
                app.prepare_root_frame(&ctx);
                // A shortcut's action is applied with the frame's commands.
                app.apply_commands(&ctx);
            },
        );
        app.editor.deferred_file_action.is_some()
    }

    /// Clear in the terminal header goes through the command queue, as Close,
    /// Stop and Run do, rather than editing the shared output mid-draw.
    #[test]
    fn the_terminal_clear_command_empties_the_output() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.handle_terminal_line("hello".to_owned());
        assert!(!app.terminal().lines.is_empty());
        app.apply_kits_command(KitsCommand::ClearTerminal, &ctx);
        assert!(app.terminal().lines.is_empty());
    }

    /// The lock is titled and explained by its kind, not by its label's
    /// words: a folder that happens to be named "tag" moving is a folder
    /// move, and a tag move is titled as one whatever its label says.
    #[test]
    fn the_folder_lock_reads_its_kind_not_its_label() {
        let lock = |kind, label: &str| FolderRefactorUiState {
            kind,
            label: label.to_owned(),
            phase: String::new(),
            progress: None,
        };
        let moving_tag = lock(LockKind::Move, "Moving tag");
        assert_eq!(folder_lock_presentation(&moving_tag).0, "Moving Tag");
        let folder_named_tag = lock(LockKind::Folder, "Moving tag");
        assert_eq!(folder_lock_presentation(&folder_named_tag).0, "Moving tag");
        let review = lock(LockKind::DeleteReview, "Deleting Items");
        assert!(folder_lock_presentation(&review).2.contains("Nothing is deleted"));
        let port = lock(LockKind::Port, crate::app::import::PORT_LOCK_TITLE);
        assert!(folder_lock_presentation(&port).2.contains("Cancel takes out"));
        let titled_like_a_port = lock(LockKind::Folder, crate::app::import::PORT_LOCK_TITLE);
        assert_eq!(folder_lock_presentation(&titled_like_a_port).2, FOLDER_LOCK_NOTE);
    }

    /// A folder phase with no fraction does not keep the app redrawing every
    /// frame behind the lock: it waits the progress pace between frames.
    #[test]
    fn an_indeterminate_folder_phase_redraws_at_the_progress_pace() {
        let mut app = Baboon::for_test();
        app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: "Moving folder".to_owned(),
            phase: "Moving folder to deleted-tags".to_owned(),
            progress: None,
        });
        let delay = crate::app::loose_fixture::repaint_delay_after(
            &mut app,
            |app, ui| draw_folder_refactor_lock(ui.ctx(), app.tag_ops.folder_refactor.as_ref(), None),
            |_| {},
        );
        assert!(delay >= PROGRESS_REPAINT / 2, "redraws every {delay:?}");
    }

    /// A long status is cut to the room the row has left, so it cannot run
    /// under the right-anchored labels.
    #[test]
    fn a_long_status_is_cut_to_the_room_left_in_the_row() {
        let ctx = egui::Context::default();
        let status = "Could not save: ".to_owned() + &"C:\\Halo\\tags\\objects\\".repeat(40);
        let mut width = 0.0;
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| {
                let before = ui.cursor().left();
                status_text_label(ui, &Status::error(status.clone()), 200.0);
                width = ui.cursor().left() - before;
            });
        });
        assert!(width <= 200.0 + ctx.global_style().spacing.item_spacing.x + 0.5, "the status took {width}");
    }

    /// A deferred action runs in the kit it was asked for in, even if a
    /// worker result moved focus in between, and is dropped once that kit has
    /// closed rather than acting on whichever kit is active.
    #[test]
    fn a_deferred_action_runs_in_the_kit_it_was_asked_for_in() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let first = app.model.kits[0].id;
        let second = app.add_kit();
        app.focus_kit(0);
        app.defer_file_action(DeferredFileAction::CloseCurrentTab, &ctx);
        app.focus_kit(1);
        app.run_deferred_file_action(&ctx);
        assert_eq!(app.model.active_kit_id(), first);

        app.focus_kit(1);
        app.defer_file_action(DeferredFileAction::CloseCurrentTab, &ctx);
        app.remove_kit(second);
        app.model.clear_status();
        app.run_deferred_file_action(&ctx);
        assert!(app.editor.deferred_file_action.is_none());
        assert_eq!(app.model.status, "The editing kit this was asked for in has closed.");
    }

    /// Press F5 with no loose folder loaded; whether the browser answered.
    fn f5_reaches_the_browser(locked: bool) -> bool {
        let mut app = app(locked);
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(
            &ctx,
            input(vec![egui::Event::Key {
                key: egui::Key::F5,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]),
            |_| app.prepare_root_frame(&ctx),
        );
        app.model.status == "No loose tag folder is loaded"
    }

    #[test]
    fn shortcuts_do_not_run_while_locked() {
        assert!(
            ctrl_s_queues_save(false),
            "control: Ctrl+S queues a save unlocked"
        );
        assert!(
            !ctrl_s_queues_save(true),
            "Ctrl+S must not run under the lock"
        );
        assert!(f5_reaches_the_browser(false), "control: F5 reaches the browser unlocked");
        assert!(!f5_reaches_the_browser(true), "F5 must not reach the browser under the lock");
    }

    // A confirmed colour or function popup edits the kit it was opened from.
    //
    // The shader and material grids used to write the shared popup directly,
    // with no record of their kit, so the stamp left by whichever popup was
    // opened before decided where the edit went: dropped, or applied to another
    // kit's tag with the same key.

    fn two_kits() -> (Baboon, KitId, KitId) {
        let mut app = Baboon::for_test();
        let a = app.model.kits[0].id;
        let b = KitId(a.0 + 1);
        app.push_kit(Kit::empty(b, TagNameIndex::default()));
        (app, a, b)
    }

    /// A colour popup opened from `kit`, as a tag pane opens one.
    fn open_popup(app: &mut Baboon, kit: KitId) {
        app.dialogs.open(ColorPopupWindow {
            popup: Some(MaterialColorPopup::new("color", 1.0, 0.5, 0.25, 1.0)),
            kit,
            opened_at: None,
            live: None,
        });
    }

    /// The kit the open colour popup applies to.
    fn popup_kit(app: &mut Baboon) -> Option<usize> {
        let opened_from = app
            .dialogs
            .get::<ColorPopupWindow>()
            .map(|window| window.kit);
        app.popup_target_kit(opened_from)
    }

    #[test]
    fn a_grid_popup_opened_after_another_kits_popup_edits_its_own_kit() {
        let (mut app, a, b) = two_kits();
        // A normal swatch in B opens the picker; it is stamped with B.
        open_popup(&mut app, b);
        assert_eq!(popup_kit(&mut app), Some(1));

        // Then the shader grid in A opens one, B still active.
        app.model.active = 1;
        open_popup(&mut app, a);
        assert_eq!(
            popup_kit(&mut app),
            Some(0),
            "the edit lands in A, where the popup was opened"
        );
    }

    #[test]
    fn a_popup_from_a_closed_kit_is_dropped_not_redirected() {
        let (mut app, _, b) = two_kits();
        open_popup(&mut app, b);
        app.model.kits.pop();
        assert_eq!(popup_kit(&mut app), None);
        // A popup with no recorded kit still applies to the active one.
        assert_eq!(app.popup_target_kit(None), Some(app.model.active));
    }

    /// What the tag pane asks of the sound player during a frame is taken up
    /// in that same frame. The pane sends it as a command, and when commands
    /// were applied after the audio queue had been processed, each draw saw
    /// the player as it was before its own last requests: it asked again for
    /// a preview, which, processed after Play, replaced it. Nothing played.
    #[test]
    fn a_sound_request_sent_during_a_frame_is_taken_up_that_frame() {
        use crate::app::audio::{AudioCommand, SoundAction, SoundRequest};
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| app.draw_root_ui(ui));

        app.commands.send(AudioCommand::Queue(std::collections::VecDeque::from([
            SoundRequest::from(SoundAction::Stop),
        ])));
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| app.draw_root_ui(ui));

        assert!(app.audio.pending.is_empty(), "the request is still waiting for another frame");
    }

    /// A keyword added just before the window is minimized is written by the
    /// logic that still runs then; it used to be written only in a UI pass.
    #[test]
    fn keywords_are_written_without_a_ui_pass() {
        let dir = crate::core::test_kits::unique_temp_dir("keywords-logic");
        let sidecar = dir.join("keywords.json");
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.model.kits[0].keywords.load_at(Some(sidecar.clone()));
        app.model.kits[0].keywords.add("file:a.weapon", "rocket");
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| app.run_logic(ctx));
        let written = std::fs::read_to_string(&sidecar).expect("the sidecar was written");
        assert!(written.contains("rocket"), "{written}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Ctrl+H opens Replace before it draws, and Ctrl+F switches back.
    #[test]
    fn ctrl_h_opens_replace_before_it_draws_and_ctrl_f_switches_back() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        for (key, replace) in [(egui::Key::H, true), (egui::Key::F, false)] {
            let _ = crate::app::run_ui_test(&ctx, input(vec![egui::Event::Key {
                key, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::CTRL.plus(egui::Modifiers::COMMAND),
            }]), |_| app.prepare_root_frame(&ctx));
            assert!(app.search.find.open);
            assert_eq!(app.search.find.replace_mode, replace);
        }
    }

    /// Ctrl+F opens Find on the frame the key is pressed, before Find draws.
    #[test]
    fn ctrl_f_opens_find_before_it_draws() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(
            &ctx,
            input(vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL.plus(egui::Modifiers::COMMAND),
            }]),
            |_| app.prepare_root_frame(&ctx),
        );
        assert!(app.search.find.open, "open before the frame's commands are applied");
    }
}
