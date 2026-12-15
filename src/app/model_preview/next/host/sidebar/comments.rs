//! C17 Comments (P2-A, view): the scenario's comment flags, drawn in the
//! world with their name and text (Ares `render_debug_scenario_comments`:
//! name red, text salmon) and listed here with their text. Add / move /
//! edit and Import comments are P4-D's.

use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::overlay::markers::comment_text;
use crate::app::model_preview::next::overlay::{self, CARD_COMMENTS, card_subjects, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CARD_COMMENTS,
    title: "Comments",
    icon: ButtonIcon::Doc,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_COMMENTS);
    let Some(table) = card_subjects(cx) else {
        ui.label(egui::RichText::new("The level's comments are not read yet.").color(subtle_dark()).small());
        return;
    };
    let count = table.count(SubjectBlockId::Comment);
    count_line(ui, "Comments", count);
    if count == 0 {
        return;
    }
    // The text of the document's own comments, by index (a merged
    // comment's text is in its resource tag: its name only).
    let texts: Vec<Option<String>> = cx
        .tag
        .root()
        .field_path("comments")
        .and_then(|f| f.as_block())
        .map(|block| block.iter().map(comment_text).collect())
        .unwrap_or_default();
    let text_of = |e: &blam_sim::scenario::scenario_subjects::SubjectElement| {
        let base = element_text("comment", e);
        let body = (e.source == PlacementSource::Scenario).then(|| texts.get(e.index.own() as usize).cloned().flatten()).flatten();
        match body {
            Some(body) => format!("{base} — {}", first_line(&body)),
            None => base,
        }
    };
    element_list(ui, cx, SubjectBlockId::Comment, &text_of);
}

/// A comment's first line, shortened for a row.
pub fn first_line(text: &str) -> String {
    const MAX: usize = 60;
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() > MAX { format!("{}…", line.chars().take(MAX).collect::<String>()) } else { line.to_owned() }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_COMMENTS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_shows_the_first_line_shortened() {
        assert_eq!(first_line("move the crate\nsecond line"), "move the crate");
        let long = "x".repeat(80);
        assert_eq!(first_line(&long).chars().count(), 61);
        assert_eq!(first_line(""), "");
    }
}
