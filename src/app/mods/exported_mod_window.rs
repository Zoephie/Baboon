//! The window shown after Export Mod: where the mod went and what to copy.
//! It owns presentation only; revealing the folder is a command.

use super::*;

/// The files an export named `stem` wrote, as the window lists them: the
/// `.utoc` Export Mod is given and the `.ucas` and `.pak` beside it.
fn exported_mod_files(stem: &str) -> [String; 3] {
    ["utoc", "ucas", "pak"].map(|extension| format!("{stem}.{extension}"))
}

/// What to do with a mod that was just exported.
///
/// A mod is three files and only the `.pak` looks like one, so copying that
/// alone -- the obvious thing to do -- produces a mod the game finds and
/// then has nothing to load. The instruction used to live in the status
/// line, was lost when exports moved onto projects, and the status line now
/// clears itself after a few seconds besides.
impl Dialog for ExportedMod {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let exported = &*self;
        let stem = exported.stem.clone();
        let directory = exported.directory.clone();
        // Export Mod writes the three files straight into the chosen folder,
        // with nothing appended to it, so the files are what to copy: that
        // folder may be a Desktop or a folder of other mods.
        let files = exported_mod_files(&stem);
        let count = exported.count;
        let skipped = exported.skipped;
        let mut open = true;
        let mut close = false;
        let mut reveal = false;
        egui::Window::new("Mod exported")
            .id(egui::Id::unique("exported_mod"))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 560.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Mod exported", ButtonIcon::HaloMods, &mut open);
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "{count} tag(s) exported. The base game is unchanged."
                    ))
                    .color(text_dark()),
                );
                if skipped > 0 {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{skipped} tag(s) in this workspace's project could not be resolved \
                             and are NOT in this mod."
                        ))
                        .color(replace_warning_text()),
                    );
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!(
                        "Copy these three files from {} into the game:",
                        directory.display()
                    ))
                    .color(text_dark()),
                );
                ui.add_space(4.0);
                for file in &files {
                    ui.label(
                        RichText::new(format!("    {file}"))
                            .color(text_dark())
                            .monospace(),
                    );
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("    Meteorite/Content/Paks/{MODS_DIR}/"))
                        .color(text_dark())
                        .monospace(),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "All three are needed. The .pak is the only one the game scans for, but \
                         the tag data is in the .ucas -- copying it alone loads nothing.",
                    )
                    .color(subtle_dark())
                    .small(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "If you rename them, keep the _P suffix. It is what gives the mod \
                         priority over the game's own files; without it the mod is ignored.",
                    )
                    .color(subtle_dark())
                    .small(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if !directory.as_os_str().is_empty()
                        && ui.button("Show in file browser").clicked()
                    {
                        reveal = true;
                    }
                    if ui.button("Done").clicked() {
                        close = true;
                    }
                });
            });
        if reveal {
            cx.open_folder(directory, "mod");
        }
        open && !close
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The listed files are the very triplet written beside the chosen
    /// `.utoc`, not a folder named after where they were written.
    #[test]
    fn the_files_to_copy_are_the_ones_the_export_wrote() {
        let output = PathBuf::from("D:/Mods/my_mod_P.utoc");
        let stem = output.file_stem().and_then(|stem| stem.to_str()).unwrap();
        let written: Vec<String> = ["utoc", "ucas", "pak"]
            .iter()
            .map(|extension| {
                output
                    .with_extension(extension)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(exported_mod_files(stem).to_vec(), written);
        assert!(exported_mod_files(stem).iter().all(|file| !file.contains("Mods")));
    }
}
