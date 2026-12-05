//! The Help window's HaloScript Docs tab.

use super::*;

pub(super) fn draw_script_doc_tab(ui: &mut Ui, docs: &mut ScriptDocsUiState) {
    docs.ensure_loaded(&locate_help_docs_root());
    if let Some(error) = docs.error() {
        doc_load_error(ui, &format!("Script documentation failed to load: {error}"));
        return;
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new("Game").color(subtle_dark()));
        crate::app::ui_kit::ValueComboBox::from_id_salt("script_docs_game")
            .selected_text(
                script_doc_games()
                    .find(|game| game.as_str() == docs.game)
                    .map_or("Unknown game", GameFacts::display_name),
            )
            .show_ui(ui, |ui| {
                for game in script_doc_games() {
                    ui.selectable_value(
                        &mut docs.game,
                        game.as_str().to_owned(),
                        game.display_name(),
                    );
                }
            });
        ui.separator();
        ui.selectable_value(
            &mut docs.category,
            ScriptDocCategory::Functions,
            "Functions",
        );
        ui.selectable_value(
            &mut docs.category,
            ScriptDocCategory::Globals,
            "Globals",
        );
        ui.selectable_value(
            &mut docs.category,
            ScriptDocCategory::Types,
            "Types",
        );
        if docs.category == ScriptDocCategory::Functions {
            ui.separator();
            ui.label(RichText::new("Network safe").color(subtle_dark()));
            crate::app::ui_kit::ValueComboBox::from_id_salt("script_docs_network_safe")
                .selected_text(match docs.network_filter {
                    ScriptDocNetworkFilter::All => "All",
                    ScriptDocNetworkFilter::Yes => "Yes",
                    ScriptDocNetworkFilter::Unknown => "Unknown",
                    ScriptDocNetworkFilter::No => "No",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut docs.network_filter,
                        ScriptDocNetworkFilter::All,
                        "All",
                    );
                    ui.selectable_value(
                        &mut docs.network_filter,
                        ScriptDocNetworkFilter::Yes,
                        "Yes",
                    );
                    ui.selectable_value(
                        &mut docs.network_filter,
                        ScriptDocNetworkFilter::Unknown,
                        "Unknown",
                    );
                    ui.selectable_value(
                        &mut docs.network_filter,
                        ScriptDocNetworkFilter::No,
                        "No",
                    );
                });
        }
    });
    ui.add(
        crate::app::ui_kit::singleline_text_edit(&mut docs.search)
            .hint_text(placeholder_text(
                "Search names, signatures, descriptions, types, or examples...",
            ))
            .desired_width(f32::INFINITY),
    );
    // `refresh` notices any change of game, category, filter or search
    // itself, and keeps the selection when only the search or filter moved.
    docs.refresh();
    ui.add_space(6.0);
    ui.separator();

    let available = ui.available_size();
    let list_width = (available.x * 0.42).clamp(280.0, 390.0);
    let mut clicked = None;
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(list_width, available.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} results", docs.rows.len()))
                            .color(subtle_dark()),
                    );
                });
                ui.separator();
                let selected = docs.selected.as_deref();
                ScrollArea::vertical()
                    .id_salt("script_docs_results")
                    .auto_shrink([false, false])
                    .show_rows(ui, 42.0, docs.rows.len(), |ui, range| {
                        for index in range {
                            let row = &docs.rows[index];
                            let response = ui
                                .allocate_ui(Vec2::new(ui.available_width(), 42.0), |ui| {
                                    let response = ui.selectable_label(
                                        selected == Some(row.key.as_str()),
                                        RichText::new(format!("{}  : {}", row.name, row.kind))
                                            .color(text_dark()),
                                    );
                                    let summary =
                                        row.summary.chars().take(48).collect::<String>();
                                    ui.label(
                                        RichText::new(summary).color(subtle_dark()).small(),
                                    );
                                    response
                                })
                                .inner;
                            response.clone().on_hover_text(&row.summary);
                            if response.clicked() {
                                clicked = Some(row.key.clone());
                            }
                        }
                    });
            },
        );
        ui.separator();
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), available.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ScrollArea::vertical()
                    .id_salt("script_docs_detail")
                    .auto_shrink([false, false])
                    .show(ui, |ui| match &docs.detail {
                        Some(detail) => draw_script_doc_detail(ui, detail),
                        None => {
                            ui.label(
                                RichText::new("Select a result to view its documentation.")
                                    .color(subtle_dark()),
                            );
                        }
                    });
            },
        );
    });
    if let Some(key) = clicked {
        docs.select(key);
    }
}

pub(super) fn draw_script_doc_detail(ui: &mut Ui, detail: &ScriptDocDetail) {
    match detail {
        ScriptDocDetail::Function {
            name,
            overloads,
            examples,
        } => {
            ui.heading(RichText::new(name).color(foundation_blue()));
            for (index, overload) in overloads.iter().enumerate() {
                if overloads.len() > 1 {
                    ui.label(
                        RichText::new(format!("Overload {}", index + 1))
                            .color(subtle_dark())
                            .strong(),
                    );
                }
                script_code(ui, &overload.signature);
                ui.label(
                    RichText::new(format!("Returns: {}", overload.return_type))
                        .color(subtle_dark()),
                );
                if !overload.description.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(&overload.description).color(text_dark()))
                            .wrap(),
                    );
                }
                if let Some(network_safe) = &overload.network_safe {
                    ui.label(
                        RichText::new(format!("Network safe: {network_safe}")).color(subtle_dark()),
                    );
                }
                ui.add_space(10.0);
            }
            ui.separator();
            ui.label(RichText::new("Examples").color(foundation_blue()).strong());
            if examples.is_empty() {
                ui.label(
                    RichText::new("No matching usage was found in the supplied HSC examples. Use the documented signature above as syntax.")
                        .color(subtle_dark()),
                );
            } else {
                for example in examples {
                    ui.label(
                        RichText::new(format!("{}:{}", example.source_file, example.source_line))
                            .color(subtle_dark()),
                    );
                    script_code(ui, &example.code);
                    ui.add_space(6.0);
                }
            }
        }
        ScriptDocDetail::Global {
            name,
            value_type,
            signature,
            description,
        } => {
            ui.heading(RichText::new(name).color(foundation_blue()));
            ui.label(RichText::new(format!("Type: {value_type}")).color(subtle_dark()));
            script_code(ui, signature);
            if !description.is_empty() {
                ui.add(egui::Label::new(RichText::new(description).color(text_dark())).wrap());
            } else {
                ui.label(
                    RichText::new("The source document provides no additional description for this external global.")
                        .color(subtle_dark()),
                );
            }
        }
        ScriptDocDetail::Type {
            name,
            usages,
            total,
        } => {
            ui.heading(RichText::new(name).color(foundation_blue()));
            ui.label(
                RichText::new(
                    "Structural reference from documented signatures and external globals.",
                )
                .color(subtle_dark()),
            );
            if let Some(notice) = type_usage_cap_notice(usages.len(), *total) {
                ui.label(RichText::new(notice).color(subtle_dark()));
            }
            ui.add_space(8.0);
            for usage in usages {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [70.0, 18.0],
                        egui::Label::new(RichText::new(&usage.role).color(subtle_dark())),
                    );
                    ui.label(
                        RichText::new(&usage.symbol_name)
                            .color(text_dark())
                            .strong(),
                    );
                });
                script_code(ui, &usage.signature);
                ui.add_space(4.0);
            }
        }
    }
}

/// Said above a type's usages when the list stops short of all of them, so
/// the roles past the cut are not taken for absent.
pub(super) fn type_usage_cap_notice(shown: usize, total: i64) -> Option<String> {
    (i64::try_from(shown).unwrap_or(i64::MAX) < total)
        .then(|| format!("Showing the first {shown} of {total} usages."))
}

pub(super) fn script_code(ui: &mut Ui, code: &str) {
    Frame::NONE
        .fill(help_code_bg())
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(code).monospace().color(text_dark()))
                    .wrap()
                    .selectable(true),
            );
        });
}
