//! Layers & render: the level's layer toggles ([`draw_layers_body`]; the
//! tab's choice stays over zone-set changes, and nothing is built again), and
//! Sapien's render toggles.

use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet, ToolbarMenu};
use crate::app::model_preview::next::host::layers::{draw_layers_body, hidden_count};
use crate::app::model_preview::next::overlay;
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CardId::LAYERS,
    title: "Layers & render",
    icon: ButtonIcon::View,
    games: GameSet::ALL,
    default_open: true,
    needs_level: true,
    header: Some(draw_header),
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// How many layers are off, at the header's right.
fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let hidden = hidden_count(cx.tab.picture.layers, cx.tab.picture.available);
    if hidden > 0 {
        ui.label(egui::RichText::new(format!("{hidden} off")).color(subtle_dark()).small());
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let picture = &mut cx.tab.picture;
    draw_layers_body(ui, &mut picture.layers, picture.available);
    ui.separator();
    overlay::card_toggles(ui, cx, CardId::LAYERS);
    overlay::global_toggles(ui, cx);
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::objects::layers_menu(ui, menu, cx);
    overlay::card_menu(ui, menu, cx, CardId::LAYERS);
    if menu == ToolbarMenu::View {
        overlay::global_toggles(ui, cx);
    }
}
