//! The Help window's Tag Compatibility tab, and exporting what it shows.

use super::*;

/// What a tag loses crossing between two games, read out of the generated
/// compatibility database.
pub(super) fn draw_tag_compat_tab(cx: &Ctx, ui: &mut Ui, state: &mut TagCompatUiState) {
    state.ensure_loaded(&locate_help_docs_root());
    match draw_tag_compat_body(ui, state) {
        Some(TagCompatRequest::ExportSheet) => cx.send(HelpCommand::ExportTagCompatSheet),
        None => {}
    }
}

impl Baboon {
    /// Ask where to write the compatibility rows on show, and write them.
    pub(in crate::app) fn export_tag_compat_sheet(&mut self) {
        let Some(compat) = self
            .dialogs
            .get::<HelpWindow>()
            .map(|help| &help.tag_compat)
        else {
            return;
        };
        let pair = compat.pairs.get(compat.pair);
        let stem = pair
            .map(|pair| format!("{}-to-{}", pair.source_game, pair.target_game))
            .unwrap_or_else(|| "tag-compat".to_owned());
        let group = compat.selected_group.clone().unwrap_or_default();
        let csv = compat.visible_csv();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export compatibility sheet")
            .add_filter("Comma-separated values", &["csv"])
            .set_file_name(format!("{stem}-{group}.csv"))
            .save_file()
        else {
            return;
        };
        self.model.set_status(match std::fs::write(&path, csv) {
            Ok(()) => Status::info(format!("Wrote {}", path.display())),
            Err(error) => Status::error(format!("Could not write {}: {error}", path.display())),
        });
    }
}

/// What the compatibility tab wants done. The tab itself only collects the
/// request — picking a path and writing the file is
/// [`HelpCommand::ExportTagCompatSheet`]'s job, per this module's contract.
pub(super) enum TagCompatRequest {
    ExportSheet,
}

/// Shown when the compatibility database holds no profile pairs at all.
pub(super) const NO_COMPAT_PAIRS_MESSAGE: &str = "The tag compatibility database covers no profile pairs. \
     Rebuild it with `cargo run --bin build_tag_compat`.";

pub(super) const LOSSES_ONLY_TOOLTIP: &str = "Hide every field that transfers unchanged. There are tens \
     of thousands of those, and they are not what you came to find out.";

/// A group row's hover text: the verdict's explanation, then its counts on
/// a line of their own.
pub(super) fn compat_group_tooltip(row: &CompatGroupRow) -> String {
    format!(
        "{}\n{} struct(s) change size · {} field(s) dropped · {} left at default",
        row.verdict.explain(),
        row.size_diff_structs,
        row.source_only_fields,
        row.target_only_fields,
    )
}

/// The tab body. Free-standing and doing no I/O, so a test can lay it out
/// without a whole `Baboon`.
pub(super) fn draw_tag_compat_body(ui: &mut Ui, state: &mut TagCompatUiState) -> Option<TagCompatRequest> {
    if let Some(error) = state.error() {
        doc_load_error(
            ui,
            &format!("Tag compatibility data failed to load: {error}"),
        );
        return None;
    }
    if state.pairs.is_empty() {
        doc_load_error(
            ui,
            NO_COMPAT_PAIRS_MESSAGE,
        );
        return None;
    }

    let mut request = None;
    let pair_before = state.pair;
    ui.horizontal(|ui| {
        let current = state.pairs[state.pair].label();
        crate::app::ui_kit::ValueComboBox::from_id_salt("tag_compat_pair")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (index, pair) in state.pairs.iter().enumerate() {
                    ui.selectable_value(&mut state.pair, index, pair.label());
                }
            });
        ui.separator();
        ui.baboon_checkbox(&mut state.losses_only, "Only what is lost")
            .on_hover_text(
                LOSSES_ONLY_TOOLTIP,
            );
        ui.separator();
        ui.add(
            crate::app::ui_kit::singleline_text_edit(&mut state.search)
                .hint_text(placeholder_text("Filter groups"))
                .desired_width(180.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(!state.fields.is_empty(), egui::Button::new("Export sheet..."))
                .on_hover_text("Write the rows shown here to a CSV file")
                .clicked()
            {
                request = Some(TagCompatRequest::ExportSheet);
            }
        });
    });
    ui.add_space(6.0);

    // Picking a pair answers the question a focus could not.
    if state.pair != pair_before {
        state.unavailable_pair = None;
    }
    if let Some((source, target)) = &state.unavailable_pair {
        ui.label(
            RichText::new(format!(
                "There is no compatibility data for {source} to {target}. Pick a pair above to browse another."
            ))
            .color(subtle_dark()),
        );
        return request;
    }

    state.refresh();

    let mut clicked: Option<String> = None;
    egui::Panel::left("tag_compat_groups")
        .resizable(true)
        .default_size(300.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("{} group(s)", state.groups.len()))
                    .color(subtle_dark())
                    .small(),
            );
            // Only the rows in view are laid out, and each tooltip is only
            // written while its row is hovered: with the loss filter off there
            // are thousands of rows, each formatted twice a frame.
            let row_height = ui.spacing().interact_size.y;
            crate::app::ScrollArea::vertical()
                .id_salt("tag_compat_group_list")
                .show_rows(ui, row_height, state.groups.len(), |ui, range| {
                    for row in &state.groups[range] {
                        let selected = state.selected_group.as_deref() == Some(&row.group);
                        let response = ui.selectable_label(
                            selected,
                            RichText::new(format!("{}  ·  {}", row.group, row.verdict.label()))
                                .color(row.verdict.color()),
                        );
                        let response = match &row.blocked_reason {
                            Some(reason) => response.on_hover_text(reason),
                            None => response.on_hover_ui(|ui| {
                                ui.label(compat_group_tooltip(row));
                            }),
                        };
                        if response.clicked() {
                            clicked = Some(row.group.clone());
                        }
                    }
                });
        });

    egui::CentralPanel::default().show(ui, |ui| {
        let Some(group) = state.selected_group.clone() else {
            ui.label(
                RichText::new("Select a tag group to see what happens to each of its fields.")
                    .color(subtle_dark()),
            );
            return;
        };
        if state.fields.is_empty() {
            ui.label(
                RichText::new(format!(
                    "Nothing to report for {group} — every field transfers unchanged."
                ))
                .color(subtle_dark()),
            );
            return;
        }
        // A table that lays out only the rows in view: a group can have tens
        // of thousands of field rows, and a grid laid every one of them out,
        // with two formatted strings apiece, on every frame. Rows are a fixed
        // two lines tall, as a cell can hold a name with its type beneath.
        let line = ui.text_style_height(&egui::TextStyle::Small);
        let row_height = line * 2.0 + ui.spacing().item_spacing.y;
        let header_height = line + ui.spacing().item_spacing.y;
        let cell_margin = crate::app::ui_kit::table_cell_margin(ui);
        egui_extras::TableBuilder::new(ui)
            .id_salt("tag_compat_fields")
            .cell_margin(cell_margin)
            .edge_margin(false)
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .columns(egui_extras::Column::auto().resizable(true), 3)
            .column(egui_extras::Column::remainder())
            .header(header_height, |mut header| {
                for title in ["Where", "Source", "Target", "What happens"] {
                    header.col(|ui| {
                        ui.label(RichText::new(title).color(subtle_dark()).small());
                    });
                }
            })
            .body(|body| {
                body.rows(row_height, state.fields.len(), |mut table_row| {
                    let row = &state.fields[table_row.index()];
                    table_row.col(|ui| {
                        ui.label(RichText::new(&row.first_path).small())
                            .on_hover_text(&row.struct_key);
                    });
                    table_row.col(|ui| {
                        ui.label(field_cell(
                            row.source_name.as_deref(),
                            row.source_type.as_deref(),
                            row.target_type.as_deref(),
                        ));
                    });
                    table_row.col(|ui| {
                        ui.label(field_cell(
                            row.target_name.as_deref(),
                            row.target_type.as_deref(),
                            row.source_type.as_deref(),
                        ));
                    });
                    table_row.col(|ui| {
                        let mut text = row.verdict.label().to_owned();
                        if !row.detail.is_empty() {
                            text.push_str("  ·  ");
                            text.push_str(&row.detail);
                        }
                        ui.label(RichText::new(text).color(row.verdict.color()).small())
                            .on_hover_ui(|ui| {
                                ui.label(format!(
                                    "{}\nmatched by: {}",
                                    row.verdict.explain(),
                                    row.rule,
                                ));
                            });
                    });
                });
            });
    });

    if let Some(group) = clicked {
        state.select_group(group);
    }
    request
}

/// Lay out the compatibility tab against a state, for tests. A native GL window
/// is not something a test can click through, and an egui panel that panics on
/// an empty selection or a grid whose column count disagrees with its cells
/// shows up nowhere until something actually lays it out.
#[cfg(test)]
pub(in crate::app) fn draw_tag_compat_body_for_tests(ui: &mut Ui, state: &mut TagCompatUiState) {
    let _ = draw_tag_compat_body(ui, state);
}

/// One side of a field row: its name, with the type underneath when the two
/// sides disagree about it. The generator stores both types on every row, so
/// showing them unconditionally would repeat an unchanged type on each side.
pub(super) fn field_cell(name: Option<&str>, type_name: Option<&str>, other_type: Option<&str>) -> RichText {
    match (name, type_name) {
        (Some(name), Some(type_name)) if Some(type_name) != other_type => {
            RichText::new(format!("{name}\n{type_name}")).small()
        }
        (Some(name), _) => RichText::new(name).small(),
        _ => RichText::new("—").color(subtle_dark()).small(),
    }
}
