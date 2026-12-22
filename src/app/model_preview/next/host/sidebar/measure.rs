//! Measure: the world ruler (Sapien's `rul!`, H2 on) and the world grid at
//! the cursor's height (a Baboon extra).
//!
//! The ruler takes left clicks in the Ruler tool mode (`overlay::ruler`);
//! the card switches to it, shows the two points and the length in Sapien's
//! format, and clears them. The two overlay kinds' toggles (World ruler,
//! Grid at cursor height) are here and in the View menu, the grid's spacing
//! and held height here. Offered in every game: Halo CE's Sapien has no
//! ruler, and Baboon offers it there as it offers Go To Selection
//! everywhere. The hierarchy's World ruler node (`rul!`) reveals this card
//! by its id.

use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolMode, ToolbarMenu};
use crate::app::model_preview::next::overlay::grid::{SPACINGS, spacing_label};
use crate::app::model_preview::next::overlay::ruler::length_text;
use crate::app::model_preview::next::overlay::{CARD_MEASURE, card_menu, card_toggles};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
use crate::app::ui_kit::style::subtle_dark;
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

pub const CARD: CardDef = CardDef {
    id: CARD_MEASURE,
    title: "Measure",
    icon: ButtonIcon::Markers,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// The measured length at the header's right.
fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    if let Some(length) = cx.tab.overlays.ruler.length() {
        ui.label(egui::RichText::new(length_text(length)).monospace().color(subtle_dark()));
    }
}

fn point_text(p: Option<[f32; 3]>) -> String {
    match p {
        Some([x, y, z]) => format!("{x:.3}, {y:.3}, {z:.3}"),
        None => "–".to_owned(),
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    ui.label(egui::RichText::new("World ruler").strong());
    let measuring = cx.tool_mode() == ToolMode::Ruler;
    ui.horizontal(|ui| {
        if ui.selectable_label(measuring, "Measure").on_hover_text("The Ruler tool (8): click two points on the level").clicked() {
            let next = if measuring { ToolMode::Select } else { ToolMode::Ruler };
            cx.tab.tools.set_tool_mode(next);
        }
        if ui.button("Clear").clicked() {
            cx.tab.overlays.ruler.clear();
        }
    });
    let ruler = &cx.tab.overlays.ruler;
    let (a, b, length) = (ruler.a, ruler.b, ruler.length());
    egui::Grid::new("measure-card-points").num_columns(2).show(ui, |ui| {
        ui.label("A");
        ui.label(egui::RichText::new(point_text(a)).monospace());
        ui.end_row();
        ui.label("B");
        ui.label(egui::RichText::new(point_text(b)).monospace());
        ui.end_row();
        ui.label("Length");
        ui.label(egui::RichText::new(length.map_or("–".to_owned(), length_text)).monospace().strong());
        ui.end_row();
    });
    if measuring && a.is_none() {
        ui.label(egui::RichText::new("Click the first point on the level.").color(subtle_dark()));
    } else if measuring && b.is_none() {
        ui.label(egui::RichText::new("Click the second point.").color(subtle_dark()));
    }
    ui.add_space(6.0);
    // World ruler and Grid at cursor height.
    card_toggles(ui, cx, CARD_MEASURE);
    let grid = &mut cx.tab.overlays.grid;
    ui.horizontal(|ui| {
        ui.label("Grid spacing");
        ValueComboBox::from_id_salt("measure-card-grid-spacing").width(110.0).selected_text(spacing_label(grid.spacing)).show_ui(ui, |ui| {
            for spacing in SPACINGS {
                ui.selectable_value(&mut grid.spacing, spacing, spacing_label(spacing));
            }
        });
    });
    ui.baboon_checkbox(&mut grid.hold_height, "Hold the grid's height");
}

/// View > World ruler / Grid at cursor height; Tools > Clear ruler.
fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    card_menu(ui, menu, cx, CARD_MEASURE);
    if menu == ToolbarMenu::Tools {
        let ruler = &mut cx.tab.overlays.ruler;
        if ui.add_enabled(ruler.a.is_some(), egui::Button::new("Clear ruler")).clicked() {
            ruler.clear();
            close_menu(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo CE gets the card too (a Baboon extra), so the grid is reachable
    /// in every game; the id is the one the hierarchy's `rul!` reveals, and
    /// both kinds show their toggles on it.
    #[test]
    fn the_measure_card_is_offered_everywhere_under_its_hierarchy_id() {
        use crate::app::model_preview::next::overlay::kinds_of_card;
        use blam_tags::game::GameId;
        assert!(CARD.games.contains(GameId::HaloCe) && CARD.games.contains(GameId::Halo4));
        assert_eq!(CARD.id.0, "measure");
        let keys: Vec<&str> = kinds_of_card(CARD_MEASURE, Some(GameId::HaloCe)).map(|k| k.key.0).collect();
        assert_eq!(keys, ["ruler", "grid"]);
    }
}
