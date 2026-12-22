//! Volumes: trigger volumes (every game) and Reach / Halo 4 named location
//! volumes, their overlays and lists. A click on a row selects the volume
//! (the view boxes it, the hierarchy follows); Go to stands the camera off
//! it.

use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectShape};
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, subject_list};
use crate::app::model_preview::next::overlay::{self, CARD_VOLUMES, count_line};
use crate::app::ui_kit::button_icons::ButtonIcon;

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
    reset: None,
    shown: None,
};

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_VOLUMES);
    let Some(shown) = cx.shown() else { return };
    let table = &shown.level.scenario.subjects;
    let sectors = table
        .block(SubjectBlockId::TriggerVolume)
        .map_or(0, |block| block.elements.iter().filter(|element| matches!(element.shape, SubjectShape::Sector { .. })).count());
    count_line(ui, "Trigger volumes", table.count(SubjectBlockId::TriggerVolume));
    if sectors > 0 {
        count_line(ui, "of them sectors", sectors);
    }
    egui::CollapsingHeader::new("Trigger volumes").id_salt("scenario-volumes-triggers").default_open(true).show(ui, |ui| {
        let subjects = cx.tab.cards.lists.subjects(&shown, SubjectBlockId::TriggerVolume);
        subject_list(ui, cx, &subjects);
    });
    // Only the games that have the block have the row.
    if table.block(SubjectBlockId::NamedLocationVolume).is_some() {
        count_line(ui, "Named location volumes", table.count(SubjectBlockId::NamedLocationVolume));
        egui::CollapsingHeader::new("Named location volumes").id_salt("scenario-volumes-named").show(ui, |ui| {
            let subjects = cx.tab.cards.lists.subjects(&shown, SubjectBlockId::NamedLocationVolume);
            subject_list(ui, cx, &subjects);
        });
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_VOLUMES);
}
