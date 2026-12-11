//! C2 Layers & render (P1-A): the level's layer toggles, which were the
//! Layers menu over the view (`host::layers`, unchanged in what they do:
//! no rebuild, the tab's choice kept across zone-set changes). Sapien's
//! render toggles (don't draw objects, only selected, not-auto-created,
//! transparent geometry, marker handles, debug objects) join them in P2.

use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet};
use crate::app::model_preview::next::host::layers::{draw_layers_body, hidden_count};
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
};

/// The layers the loaded level has, once it has been walked.
fn available(cx: &CardCx<'_, '_>) -> Option<crate::app::model_preview::next::host::layers::AvailableLayers> {
    let loaded = cx.loaded.as_ref()?;
    cx.view.available.filter(|(id, _)| *id == loaded.id).map(|(_, available)| available)
}

/// How many layers are off, at the header's right.
fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(available) = available(cx) else { return };
    let hidden = hidden_count(cx.view.layers, available);
    if hidden > 0 {
        ui.label(egui::RichText::new(format!("{hidden} off")).color(subtle_dark()).small());
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    match available(cx) {
        Some(available) => draw_layers_body(ui, &mut cx.view.layers, available),
        None => {
            ui.label(egui::RichText::new("Waiting for the level's first frame…").color(subtle_dark()));
        }
    }
    ui.separator();
    crate::app::model_preview::next::overlay::card_toggles(ui, cx, CardId::LAYERS);
    crate::app::model_preview::next::overlay::global_toggles(ui, cx);
}

fn draw_menu(ui: &mut egui::Ui, menu: super::ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    crate::app::model_preview::next::overlay::objects::layers_menu(ui, menu, cx);
    crate::app::model_preview::next::overlay::card_menu(ui, menu, cx, CardId::LAYERS);
    if menu == super::ToolbarMenu::View {
        crate::app::model_preview::next::overlay::global_toggles(ui, cx);
    }
}
