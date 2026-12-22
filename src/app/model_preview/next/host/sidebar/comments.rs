//! Comments: the scenario's comment flags, drawn in the world with their
//! name and text (Ares `render_debug_scenario_comments`: name red, text
//! salmon) and listed here with their text.

use blam_render::render::old_render_debug::comment_text;
use blam_sim::scenario::scenario::PlacementSource;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement};
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, element_rows};
use crate::app::model_preview::next::overlay::{self, CARD_COMMENTS, count_line, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;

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
    reset: None,
    shown: None,
};

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_COMMENTS);
    let count = cx.shown().map_or(0, |shown| shown.level.scenario.subjects.count(SubjectBlockId::Comment));
    count_line(ui, "Comments", count);
    if count == 0 {
        return;
    }
    let texts = cx.tab.cards.comments.get(&cx.page, comment_texts);
    let text_of = |element: &SubjectElement| {
        let base = element_text("comment", element);
        // A merged comment's text is in its resource tag: its name only.
        let text = match element.source {
            PlacementSource::Scenario => texts.get(element.index.own() as usize).and_then(Option::as_deref),
            PlacementSource::Merged(_) => None,
        };
        match text {
            Some(text) => format!("{base} — {}", first_line(text)),
            None => base,
        }
    };
    element_rows(ui, cx, SubjectBlockId::Comment, &text_of);
}

/// The text of each of the document's own comments, in block order.
fn comment_texts(tag: &TagFile) -> Vec<Option<String>> {
    let Some(block) = tag.root().field_path("comments").and_then(|field| field.as_block()) else { return Vec::new() };
    block.iter().map(comment_text).collect()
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
