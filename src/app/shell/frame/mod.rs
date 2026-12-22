//! Top-level windows, menus, dialogs, and frame composition for [`Baboon`].

use super::*;

pub(in crate::app) mod pane_header;
pub(in crate::app) mod tab_paint;
pub(in crate::app) mod kit_banner;

impl eframe::App for Baboon {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.native_clock = raw_input.time;
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // eframe replaced a lost GPU device (after sleep, a driver reset)
        // before this pass: the previews' renderer goes on the new device
        // before any view adds a paint callback.
        let generation = frame.wgpu_generation();
        let installed = crate::app::model_preview::next::host::sync_render_state(ctx, frame.wgpu_render_state(), generation);
        if installed && generation != 0 {
            self.thumbnails.forget_gpu_textures();
        }
        self.run_logic(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw_root_ui(ui);
    }

    fn on_exit(&mut self) {
        // A quit that never asks the window to close (macOS Cmd+Q) skips the
        // close request, which is where waiting checkpoints are otherwise flushed.
        self.flush_all_chimp_checkpoints();
        // The per-frame prefs write is throttled; whatever changed in the last
        // second would otherwise be lost.
        self.persist_prefs_if_changed();
        self.window_state.persist_now();
        self.save_keyword_sidecars();
        self.persist_session_on_exit();
    }
}

impl Baboon {
    /// One whole application frame while the window shows: what eframe runs,
    /// `App::logic` and then `App::ui`. For headless tests, which cannot
    /// build the `eframe::Frame` those take and need not, since nothing here
    /// uses one — so they drive exactly the frame the window does.
    #[cfg(test)]
    pub(crate) fn run_frame(&mut self, ui: &mut egui::Ui) {
        self.run_logic(&ui.ctx().clone());
        self.draw_root_ui(ui);
    }

    /// The part of a frame that needs no UI. eframe runs it before the UI,
    /// and on its own while the window is minimized or covered, when there is
    /// no UI pass at all; so background work keeps landing, saves keep being
    /// written and closing the window still asks first.
    pub(crate) fn run_logic(&mut self, ctx: &egui::Context) {
        // While the window is hidden egui's clock stays at the last frame
        // shown, and every timer below reads it.
        if let Some(now) = self.native_clock.take() {
            ctx.input_mut(|input| input.time = input.time.max(now));
        }
        self.window_state.observe(ctx);
        // The previews' own part of the frame, also while setup is open: what
        // their jobs answered, what waits to be loaded again, and letting go of
        // tabs that closed since the last frame.
        self.update_previews(ctx);
        if self.dialogs.get::<FirstRunWizardState>().is_none() {
            self.process_worker_messages(ctx);
            self.show_source_notices();
            self.refresh_string_row_cut(ctx);
            self.check_open_tags_on_focus(ctx);
            self.check_open_tags_on_watch(ctx);
            self.run_due_git_review_refreshes(ctx);
            // After everything above that changes a document or hears of a
            // file, so a change reaches whoever shows the tag in the frame it
            // was made.
            self.publish_changes(ctx);
            self.expire_status(ctx);
        }
        // Raised by the previous frame, whose UI has since committed any edit
        // that was still focused, so the action sees it.
        self.run_deferred_file_action(ctx);
        self.save_keyword_sidecars();
        if self.dialogs.get::<FirstRunWizardState>().is_none() {
            // Defers the close, so the UI commits a focused edit before the
            // next frame decides whether there is anything to save.
            self.handle_app_close_request(ctx);
            // macOS asked to quit and was told to wait: quit the way closing
            // the last window does. And tell it, for next time, whether a quit
            // now would lose work (unsaved edits, or a folder being rewritten).
            if crate::app::shell::macos_quit::take_quit_request() {
                self.request_app_quit(ctx);
            }
            crate::app::shell::macos_quit::set_would_lose_work(
                self.model.any_kit_dirty() || self.tag_ops.folder_refactor.is_some(),
            );
            self.persist_prefs_throttled(ctx.input(|input| input.time));
        }
        // A container write whose workspace closed while it was in flight left
        // a mapping released and an Unreal package mount idle. Nothing else
        // would ever put those back.
        self.sweep_container_write_leases(ctx);
        self.maybe_autosave_campaign_projects(ctx);
        // Every kit, not only one whose Chimp workspace is on screen: a
        // checkpoint waiting on a workspace the user switched away from would
        // otherwise wait until they came back.
        for kit_index in 0..self.model.kits.len() {
            self.run_due_chimp_checkpoints(kit_index, ctx);
        }
    }
}
