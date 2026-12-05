//! The Help window's documentation tab.

use super::*;

pub(super) fn draw_doc_tab(ui: &mut Ui, docs: &HelpDocsState, selected: &mut Option<String>, reveal: &mut bool) {
    let docs = match docs {
        HelpDocsState::Loaded(docs) => docs,
        HelpDocsState::Failed(error) => {
            doc_load_error(ui, &format!("Documentation failed to load: {error}"));
            return;
        }
    };
    let Some(tab) = docs.tab("doc") else {
        doc_load_error(ui, "Documentation failed to load: missing doc tab.");
        return;
    };
    if !tab.sections.iter().any(|section| Some(section.title.as_str()) == selected.as_deref()) {
        *selected = tab.sections.first().map(|section| section.title.clone());
        *reveal = true;
    }
    let available = ui.available_size();
    let sidebar_width = (available.x * 0.32).clamp(150.0, 230.0);
    ui.horizontal_top(|ui| {
        help_sidebar(
            ui, Vec2::new(sidebar_width, available.y),
            |ui| {
                ui.label(RichText::new("Sections").color(subtle_dark()).strong());
                ui.add_space(2.0);
                ScrollArea::vertical().id_salt("documentation_sidebar")
                    .auto_shrink([false, false]).show(ui, |ui| {
                        // Room for the first button's hover outline, which the list clips.
                        ui.add_space(2.0);
                        for section in &tab.sections {
                            let active = selected.as_deref() == Some(section.title.as_str());
                            let response = help_sidebar_button(ui, active, &section.title);
                            if *reveal && active { response.scroll_to_me(Some(egui::Align::Center)); }
                            if response.clicked() { *selected = Some(section.title.clone()); }
                        }
                    });
            },
        );
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), available.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ScrollArea::vertical().id_salt(("help documentation", selected.as_deref()))
                    .auto_shrink([false, false]).show(ui, |ui| {
                        // Clear of the rule under the tabs.
                        ui.add_space(10.0);
                        if let Some(section) = tab.sections.iter().find(|section| Some(section.title.as_str()) == selected.as_deref()) {
                            doc_section(ui, section);
                        }
                    });
            },
        );
    });
    *reveal = false;
}

pub(super) fn doc_section(ui: &mut Ui, section: &HelpDocSection) {
    ui.label(
        RichText::new(&section.title)
            .color(foundation_blue())
            .font(FontId::proportional(14.0))
            .strong(),
    );
    ui.add_space(4.0);
    for block in &section.blocks {
        match block {
            HelpDocBlock::Markdown { text, .. } => super::markdown::draw(ui, text),
            HelpDocBlock::Paragraph { text } => {
                ui.add(
                    egui::Label::new(RichText::new(text).color(text_dark()))
                        .wrap()
                        .selectable(false),
                );
                ui.add_space(4.0);
            }
            HelpDocBlock::Bullets { items } => {
                for item in items {
                    doc_bullet(ui, item);
                }
            }
        }
    }
    ui.add_space(12.0);
}

pub(super) fn doc_bullet(ui: &mut Ui, line: &str) {
    ui.horizontal_top(|ui| {
        ui.label(RichText::new("-").color(subtle_dark()));
        ui.add(
            egui::Label::new(RichText::new(line).color(text_dark()))
                .wrap()
                .selectable(false),
        );
    });
}

pub(super) fn doc_load_error(ui: &mut Ui, message: &str) {
    ui.add(
        egui::Label::new(RichText::new(message).color(text_dark()))
            .wrap()
            .selectable(false),
    );
}
