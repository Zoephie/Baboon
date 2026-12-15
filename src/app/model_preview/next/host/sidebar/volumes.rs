//! C9 Volumes (P2-A, view): trigger volumes (every game) and Reach / Halo
//! 4 named location volumes, their overlays and lists. A click on a row
//! selects the volume (the view boxes it, the hierarchy follows); Go to
//! stands the camera off it. Editing (side drag) is P4-D's.

use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectShape};
use blam_tags::game::GameId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::overlay::{self, CARD_VOLUMES, card_subjects, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CARD_VOLUMES,
    title: "Volumes",
    icon: ButtonIcon::Container,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(game) = cx.game else { return };
    overlay::card_toggles(ui, cx, CARD_VOLUMES);
    let (triggers, sectors, named) = match card_subjects(cx) {
        Some(table) => {
            let sectors = table
                .block(SubjectBlockId::TriggerVolume)
                .map_or(0, |b| b.elements.iter().filter(|e| matches!(e.shape, SubjectShape::Sector { .. })).count());
            (table.count(SubjectBlockId::TriggerVolume), sectors, table.block(SubjectBlockId::NamedLocationVolume).map(|b| b.elements.len()))
        }
        None => {
            ui.label(egui::RichText::new("The level's volumes are not read yet.").color(subtle_dark()).small());
            return;
        }
    };
    count_line(ui, "Trigger volumes", triggers);
    if sectors > 0 {
        count_line(ui, "of them sectors", sectors);
    }
    egui::CollapsingHeader::new("Trigger volumes").id_salt(("scenario-volumes-triggers", cx.tab_key)).default_open(true).show(ui, |ui| {
        element_list(ui, cx, SubjectBlockId::TriggerVolume, &|e| element_text("trigger volume", e));
    });
    if let Some(named) = named.filter(|_| matches!(game, GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp)) {
        count_line(ui, "Named location volumes", named);
        egui::CollapsingHeader::new("Named location volumes").id_salt(("scenario-volumes-named", cx.tab_key)).show(ui, |ui| {
            element_list(ui, cx, SubjectBlockId::NamedLocationVolume, &|e| element_text("location", e));
        });
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_VOLUMES);
}
