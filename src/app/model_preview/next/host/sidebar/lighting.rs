//! Lighting: the light volume, probe and sky lists and their overlay toggles
//! (`overlay::lights`). A click on a light or probe row selects it (the view
//! boxes it, the hierarchy follows); Go to stands the camera off it.

use blam_sim::scenario::scenario_lights::{LightingData, ProbeKind};
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, element_rows, leaf, note, subject_rows};
use crate::app::model_preview::next::overlay::lights;
use crate::app::model_preview::next::overlay::{self, CARD_LIGHTING, OverlayDataCx, count_line, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;

pub const CARD: CardDef = CardDef {
    id: CARD_LIGHTING,
    title: "Lighting",
    icon: ButtonIcon::Shading,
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
    overlay::card_toggles(ui, cx, CARD_LIGHTING);
    let Some(shown) = cx.shown() else { return };
    let read = lights::lighting(&mut cx.tab.overlays, &OverlayDataCx { ctx: &cx.ctx, shown: &shown, tags: cx.page.tags });
    match read {
        Some(data) => draw_data(ui, cx, &data),
        None => note(ui, "Reading the lights' definitions…"),
    }
}

fn draw_data(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, data: &LightingData) {
    let game = cx.game();
    if lights::LIGHT_GAMES.admits(game) {
        count_line(ui, "Light volumes", data.lights.len());
        let without = data.lights.iter().filter(|l| l.shape.is_none()).count();
        if without > 0 {
            count_line(ui, "of them with no shape (marker only)", without);
        }
        let row = |at: usize| {
            let l = &data.lights[at];
            let index = l.subject.index().unwrap_or(0);
            let name = l.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("light {index}"));
            let definition = l.definition.as_deref().map_or(String::new(), |d| format!(" · {}", leaf(d)));
            (l.subject, format!("{name}: {}{definition}", l.summary()))
        };
        egui::CollapsingHeader::new("Light volumes").id_salt("scenario-lighting-lights").default_open(true).show(ui, |ui| {
            subject_rows(ui, cx, "lights", data.lights.len(), &row);
        });
    }
    for kind in [ProbeKind::Cubemap, ProbeKind::ReferencePoint, ProbeKind::Airprobe, ProbeKind::ShLightingPoint] {
        let count = data.count(kind);
        if count > 0 {
            count_line(ui, kind.label(), count);
        }
    }
    if lights::PROBE_GAMES.admits(game) {
        egui::CollapsingHeader::new("Cubemaps").id_salt("scenario-lighting-cubemaps").show(ui, |ui| {
            element_rows(ui, cx, SubjectBlockId::Cubemap, &|e| element_text("cubemap", e));
        });
        egui::CollapsingHeader::new("Airprobes").id_salt("scenario-lighting-airprobes").show(ui, |ui| {
            element_rows(ui, cx, SubjectBlockId::Airprobe, &|e| element_text("airprobe", e));
        });
    }
    count_line(ui, "Skies", data.skies.len());
    if !data.skies.is_empty() {
        egui::CollapsingHeader::new("Skies").id_salt("scenario-lighting-skies").show(ui, |ui| {
            for sky in &data.skies {
                let name = sky.name.as_deref().map_or(String::new(), |n| format!(" ({n})"));
                let bsps = if sky.active_on_bsps.is_empty() {
                    String::new()
                } else {
                    format!(" · BSPs {}", sky.active_on_bsps.iter().map(u8::to_string).collect::<Vec<_>>().join(", "))
                };
                ui.label(format!("{}: {}{name}{bsps}", sky.index, sky.sky.as_deref().map_or("NONE", leaf)));
            }
        });
    }
    if !data.warnings.is_empty() {
        egui::CollapsingHeader::new(format!("Warnings ({})", data.warnings.len())).id_salt("scenario-lighting-warnings").show(ui, |ui| {
            for warning in &data.warnings {
                note(ui, warning);
            }
        });
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_LIGHTING);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every lighting kind's toggle is on this card (so it is in the View
    /// menu with it), and its games are ones the card shows in.
    #[test]
    fn every_lighting_kind_is_on_this_card() {
        assert!(!lights::KINDS.is_empty());
        for kind in lights::KINDS {
            assert_eq!(kind.card, CARD.id, "{}", kind.key.0);
            assert!(overlay::kind(kind.key.0).is_some(), "{} is in the registry", kind.key.0);
        }
        assert_eq!(leaf("levels\\solo\\040_voi\\lights\\factory_arm_blue_a"), "factory_arm_blue_a");
    }
}
