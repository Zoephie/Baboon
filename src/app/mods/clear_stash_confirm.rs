//! The Campaign Evolved "clear modifications" confirmation.
//! It owns presentation and the choice; clearing the stash is
//! [`ModsCommand::ClearStash`].

use super::*;

/// Confirmation for the Campaign Evolved "clear modifications" action.
///
/// It is irreversible and can drop work stashed in earlier sessions, so it
/// lists exactly what is about to go rather than asking in the abstract.
impl Dialog for ClearStashConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let kit = self.kit;
        let stashed = &self.stashed;
        let unsaved = self.unsaved;
        let mut open = true;
        let mut do_clear = false;
        let mut cancel = false;
        egui::Window::new("Clear unsaved modifications?")
            .id(egui::Id::unique("clear_stash_confirm"))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 520.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Clear unsaved modifications?", ButtonIcon::Reset, &mut open);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Every tag in this workspace goes back to the way the game ships it.",
                    )
                    .color(text_dark()),
                );
                ui.add_space(6.0);
                if unsaved > 0 {
                    let noun = if unsaved == 1 { "tag" } else { "tags" };
                    ui.label(
                        RichText::new(format!("{unsaved} open {noun} with unsaved edits"))
                            .color(text_dark()),
                    );
                }
                if !stashed.is_empty() {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} tag(s) stashed in this workspace's project, including any kept \
                             from earlier sessions:",
                            stashed.len()
                        ))
                        .color(text_dark()),
                    );
                    ui.add_space(4.0);
                    crate::app::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for path in stashed {
                                ui.label(
                                    RichText::new(path).color(text_dark()).monospace().small(),
                                );
                            }
                        });
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "This cannot be undone. Tags already saved into the game's pak files, \
                         and mods you have already exported, are not affected.",
                    )
                    .color(replace_warning_text()),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Clear Modifications").clicked() {
                        do_clear = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if do_clear {
            cx.send(ModsCommand::ClearStash { kit });
        }
        open && !cancel && !do_clear
    }
}
