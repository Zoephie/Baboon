//! The TSV paste window: tab-separated rows pasted into a block.
//! It owns presentation and the pasted text; applying the rows belongs elsewhere.

use super::*;

/// TSV import window: the user pastes tab-separated rows (header = field
/// names) and applies them onto the target block's existing elements.
impl Dialog for TsvPasteState {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        // The rows go into a tag of one workspace: once it has closed there
        // is nothing to apply them to, so the window goes and says why.
        if cx.model.kit(self.kit).is_none() {
            cx.set_status(super::block_table_window::WORKSPACE_CLOSED);
            return false;
        }
        // The window is modeless, so the block can grow or shrink while it is
        // open: the hint counts its entries as they are now, as Apply will.
        if let Some(count) = cx.model.kit(self.kit)
            .and_then(|kit| kit.parsed_tags.get(&self.tag_key))
            .and_then(|doc| doc.tag.root().field_path(&self.block_path).and_then(|field| field.as_block()).map(|block| block.len()))
        {
            self.element_count = count;
        }
        let paste_shortcut = crate::app::ui_kit::shortcut_text(ctx, egui::Modifiers::COMMAND, egui::Key::V);
        let mut open = true;
        let mut do_apply = false;
        {
            let paste = &mut *self;
            egui::Window::new(format!("Update Entries from TSV → {}", paste.block_label))
                .constrain_to(window_work_area(ctx))
                .id(egui::Id::unique("tsv_paste"))
                .default_width(window_width(ctx, 560.0))
                .title_bar(false)
                .show(ctx, |ui| {
                    crate::app::search::draw_icon_window_header(ui, &format!("Update Entries from TSV → {}", paste.block_label), ButtonIcon::TableView, &mut open);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "Paste tab-separated rows (first row = field names) to update \
                             this block's {} entries in order, cell by cell. Only the columns \
                             pasted change. Extra rows are ignored: add entries first if you \
                             need more.",
                            paste.element_count
                        ))
                        .color(subtle_dark()),
                    );
                    ui.add_space(4.0);
                    crate::app::ScrollArea::vertical()
                        .max_height(280.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut paste.text)
                                    .desired_rows(12)
                                    .desired_width(f32::INFINITY)
                                    .font(egui::TextStyle::Monospace)
                                    .hint_text(placeholder_text(format!("paste TSV here ({paste_shortcut})"))),
                            );
                        });
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!paste.text.trim().is_empty(), egui::Button::new("Apply"))
                            .clicked()
                        {
                            do_apply = true;
                        }
                        if let Some(status) = &paste.status {
                            ui.label(RichText::new(status).color(subtle_dark()));
                        }
                    });
                });
        }
        if do_apply {
            cx.send(EditorCommand::ApplyTsvPaste);
        }
        open
    }
}
