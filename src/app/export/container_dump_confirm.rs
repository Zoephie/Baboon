//! The "this will take a while" confirmation for a container extraction.
//! It owns presentation and the choice; the extraction is
//! [`ExportCommand::StartContainerDump`].

use super::*;

/// "This will take a while" for a container extraction, whether it covers
/// the whole workspace or one right-clicked folder.
///
/// Nothing here is destructive, so the wording is about cost rather than
/// danger: how many files, roughly how long, and — the part that surprises
/// people — that a mod mounted over the game is ignored, because this
/// extracts what the game *ships*, not what it currently loads. That last
/// point holds for a folder too, so it is said unconditionally.
impl Dialog for ContainerDumpConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let folder = match &self.scope {
            ContainerDumpScope::AllShipped => None,
            ContainerDumpScope::Folder { label, .. } => Some(label.clone()),
        };
        let (kit, output, total) = (self.kit, self.output.clone(), self.total);
        let mut open = true;
        let mut do_extract = false;
        let mut cancel = false;
        let title = match &folder {
            Some(_) => "Extract this folder's tags?",
            None => "Extract every shipped tag?",
        };
        egui::Window::new(title)
            .id(egui::Id::unique("container_dump_confirm"))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 520.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, title, ButtonIcon::Export, &mut open);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(match &folder {
                        Some(label) => {
                            format!("This writes the {total} shipped tag(s) in {label} into:")
                        }
                        None => {
                            format!(
                                "This writes all {total} tags from the mounted containers into:"
                            )
                        }
                    })
                    .color(text_dark()),
                );
                ui.add_space(5.0);
                ui.label(
                    RichText::new(output.display().to_string())
                        .color(text_dark())
                        .monospace(),
                );
                ui.add_space(9.0);
                // Measured on the shipping install: 12,292 tags, 5.4 GB, about a
                // minute on an SSD. Stated as a range because a slow disk is
                // several times that, and a promise of "a minute" that turns
                // into ten is worse than no estimate at all. A folder is a
                // fraction of that and gets no figure at all rather than one
                // scaled from a total it has no fixed relation to.
                ui.label(
                    RichText::new(match &folder {
                        Some(_) => {
                            "Every container payload has to be read and decompressed, so this \
                             takes longer than the tag count suggests. Baboon stays usable while \
                             it runs, and you can cancel it from the status bar."
                        }
                        None => {
                            "Every container payload has to be read and decompressed. Expect a \
                             few gigabytes of files and anywhere from a minute to considerably \
                             longer, depending on the disk. Baboon stays usable while it runs, \
                             and you can cancel it from the status bar."
                        }
                    })
                    .color(replace_warning_text()),
                );
                ui.add_space(5.0);
                ui.label(
                    RichText::new(match &folder {
                        // The folder's full path is recreated rather than
                        // flattened, so several folder extractions into one
                        // destination merge into a single loadable kit.
                        Some(label) => format!(
                            "Tags keep their full paths, so this lands under {label}/ inside the \
                             folder you pick and can be reopened with File \u{2192} Load Folder.",
                        ),
                        None => "Tags are laid out like an editing kit — levels/, objects/, \
                                 shaders/ — so the result can be reopened with File \
                                 \u{2192} Load Folder."
                            .to_owned(),
                    })
                    .color(subtle_dark())
                    .small(),
                );
                ui.add_space(3.0);
                ui.label(
                    RichText::new(
                        "Mods mounted over the game are ignored: this extracts the copy the game \
                         ships, and tags that only a mod provides are skipped.",
                    )
                    .color(subtle_dark())
                    .small(),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let accept = match &folder {
                        Some(_) => "Extract Tags",
                        None => "Extract All Tags",
                    };
                    if ui.button(accept).clicked() {
                        do_extract = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if !open || cancel {
            return false;
        }
        if do_extract {
            // The scope captured at right-click is what the run covers.
            cx.send(ExportCommand::StartContainerDump {
                kit,
                output,
                scope: self.scope.clone(),
            });
            return false;
        }
        true
    }
}
