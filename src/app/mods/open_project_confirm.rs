//! The question File > Open Baboon Project asks when this workspace's recovery
//! file holds stashed edits the project lacks. It owns presentation and the
//! choice; acting on it is [`ModsCommand::ResolveProjectOpen`].

use super::*;

/// Opening a project replaces the workspace's recovery file, which is the only
/// copy of anything stashed since. Rather than decide, this lists what the
/// project lacks and asks: merge it in, keep the file aside, or don't open.
impl Dialog for OpenProjectConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let mut choice = None;
        egui::Window::new("Keep this workspace's stashed modifications?")
            .id(egui::Id::unique("open_project_confirm"))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 560.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(
                    ui,
                    "Keep this workspace's stashed modifications?",
                    ButtonIcon::Open,
                    &mut open,
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "{} replaces this workspace's stash, which holds {} modified tag(s) the \
                         project does not:",
                        self.project,
                        self.lacking.len()
                    ))
                    .color(text_dark()),
                );
                ui.add_space(4.0);
                crate::app::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for (path, differs) in &self.lacking {
                        let text = if *differs {
                            format!("{path}  (the project has another version)")
                        } else {
                            path.clone()
                        };
                        ui.label(RichText::new(text).color(text_dark()).monospace().small());
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Merge adds them to the project, keeping the project's version where both \
                         have a tag. Keep Aside saves the stash under a dated name next to it and \
                         opens the project as it is.",
                    )
                    .color(text_dark()),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Merge").clicked() {
                        choice = Some(ProjectOpenChoice::Merge);
                    }
                    if ui.button("Keep Aside").clicked() {
                        choice = Some(ProjectOpenChoice::SetAside);
                    }
                    if ui.button("Don't Open").clicked() {
                        choice = Some(ProjectOpenChoice::Cancel);
                    }
                });
            });
        // Closing the window is "Don't Open": the project waits for an answer,
        // and the safe one keeps every stashed edit where it is.
        let choice = choice.or((!open).then_some(ProjectOpenChoice::Cancel));
        if let Some(choice) = choice {
            cx.send(ModsCommand::ResolveProjectOpen { kit: self.kit, choice });
            return false;
        }
        true
    }
}
