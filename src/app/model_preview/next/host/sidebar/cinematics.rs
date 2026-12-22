//! Cinematics: cutscene flags and cutscene camera points (merged ones
//! included: a cinematics resource's points are listed with the scenario's),
//! their overlays and lists; "View" puts the camera at a camera point looking
//! its way. The recorded animations are listed by name.

use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, camera_for, camera_points, element_rows, note};
use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::editor::lists::LevelList;
use crate::app::model_preview::next::overlay::{self, CARD_CINEMATICS, count_line, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;

pub const CARD: CardDef = CardDef {
    id: CARD_CINEMATICS,
    title: "Cinematics",
    icon: ButtonIcon::Play,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

fn recorded_animations(tag: &TagFile) -> Vec<String> {
    let Some(block) = tag.root().field_path("recorded animations").and_then(|f| f.as_block()) else { return Vec::new() };
    block.iter().enumerate().map(|(i, e)| e.read_string("name").filter(|n| !n.is_empty()).unwrap_or_else(|| format!("animation {i}"))).collect()
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_CINEMATICS);
    let Some(shown) = cx.shown() else { return };
    let table = &shown.level.scenario.subjects;
    let points = table.count(SubjectBlockId::CutsceneCameraPoint);
    count_line(ui, "Cutscene flags", table.count(SubjectBlockId::CutsceneFlag));
    count_line(ui, "Camera points", points);
    egui::CollapsingHeader::new("Cutscene flags").id_salt("scenario-cinematics-flags").show(ui, |ui| {
        element_rows(ui, cx, SubjectBlockId::CutsceneFlag, &|e| element_text("cutscene flag", e));
    });
    egui::CollapsingHeader::new("Camera points").id_salt("scenario-cinematics-points").default_open(true).show(ui, |ui| {
        element_rows(ui, cx, SubjectBlockId::CutsceneCameraPoint, &|e| element_text("camera point", e));
        if points > 0 {
            note(ui, "View from a camera point");
            crate::app::ScrollArea::vertical().id_salt("scenario-cinematics-view").max_height(140.0).show(ui, |ui| {
                for point in camera_points(&shown) {
                    let text = match point.field_of_view {
                        Some(radians) => format!("{} · {:.1}°", point.name, radians.to_degrees()),
                        None => point.name.clone(),
                    };
                    let picked = ui.small_button(text).on_hover_text("Put the camera at this point, looking its way").clicked();
                    if picked && let Some(now) = cx.tab.flying() {
                        cx.tab.camera = Some(ViewCamera::Fly(camera_for(&point, now)));
                        cx.ctx.request_repaint();
                    }
                }
            });
        }
    });
    let recordings = cx.tab.cards.recordings.get(&cx.page, recorded_animations);
    if !recordings.is_empty() {
        egui::CollapsingHeader::new(format!("Recorded animations ({})", recordings.len())).id_salt("scenario-cinematics-recordings").show(ui, |ui| {
            for name in recordings.iter() {
                ui.label(name);
            }
        });
    }
    match cx.list_rows(LevelList::Cinematics) {
        Some(cinematics) if !cinematics.is_empty() => {
            egui::CollapsingHeader::new(format!("Cinematics ({})", cinematics.len())).id_salt("scenario-cinematics-titles").show(ui, |ui| {
                for cinematic in cinematics.iter() {
                    ui.label(cinematic.name.as_ref());
                }
            });
        }
        Some(_) => {}
        None => note(ui, "Reading cinematic titles…"),
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_CINEMATICS);
}
