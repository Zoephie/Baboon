//! C15 Lighting (P2-D, view): the light volume, probe and sky lists and
//! their overlay toggles (`overlay::lights`). A click on a light or probe
//! row selects it (the view boxes it, the hierarchy follows); Go to stands
//! the camera off it. Light editing (flags, actions) is P4-D's; CE's
//! lightmap spray is P4's.
//!
//! The light definitions are read in the background the first time the
//! card is open or one of its overlays is on (`lights::start_read`).

use std::sync::Arc;

use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::editor::selection::{EditorTabState, Selection};
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::scenario::scenario_lights::{LightingData, ProbeKind};
use crate::app::model_preview::next::overlay::lights;
use crate::app::model_preview::next::overlay::{self, CARD_LIGHTING, MARKER_HALF, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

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
};

/// Start the tab's lighting read (`force`: the card is open), with the kit
/// the tab's edit context names.
fn start(cx: &CardCx<'_, '_>, force: bool) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let tags_root = cx.edit.as_ref().and_then(|edit| edit.tags_root);
    let definitions_root = cx.edit.as_ref().and_then(|edit| edit.definitions_root);
    lights::start_read(&cx.ctx, cx.tab_key, &loaded, force, || lights::request_for(&loaded, tags_root, definitions_root, cx.tag));
}

/// A note in the card's weak style.
pub(super) fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(subtle_dark()).small());
}

/// Rows of subjects: a click selects one, Go to stands the camera off it.
/// Virtualized; scrolls by its bar (no wheel needed).
pub(super) fn subject_rows(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, salt: &str, rows: &[(SubjectRef, String, [f32; 3])]) {
    if rows.is_empty() {
        return;
    }
    let selection = cx.tab_state::<EditorTabState, _>(|editor| editor.selection.clone());
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let mut picked: Option<(SubjectRef, Option<[f32; 3]>)> = None;
    crate::app::ScrollArea::vertical()
        .id_salt(("scenario-p2d-list", cx.tab_key, salt))
        .max_height(row_height * 8.0)
        .auto_shrink([false, true])
        .show_rows(ui, row_height, rows.len(), |ui, range| {
            for (subject, text, at) in &rows[range] {
                ui.horizontal(|ui| {
                    if ui.small_button("Go to").on_hover_text("Select it and stand the camera off it").clicked() {
                        picked = Some((*subject, Some(*at)));
                    }
                    if ui.selectable_label(selection.contains(subject), text.as_str()).clicked() {
                        picked = Some((*subject, None));
                    }
                });
            }
        });
    if let Some((subject, go)) = picked {
        cx.tab_state::<EditorTabState, _>(|editor| editor.select(Selection::single(subject)));
        if let Some(point) = go {
            overlay::go_to(cx, point, MARKER_HALF * 8.0);
        }
        cx.ctx.request_repaint();
    }
}

/// The last part of a tag path.
pub(super) fn leaf(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    start(cx, true);
    overlay::card_toggles(ui, cx, CARD_LIGHTING);
    let Some(loaded) = cx.loaded.clone() else { return };
    let Some(data) = lights::data(&loaded) else {
        if cx.edit.as_ref().and_then(|edit| edit.tags_root).is_none() {
            note(ui, "The lights' definitions are read from the kit's tags folder, which this tab has none of.");
        } else {
            note(ui, "Reading the lights' definitions…");
        }
        return;
    };
    draw_data(ui, cx, &data);
}

fn draw_data(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, data: &Arc<LightingData>) {
    let game = cx.game;
    if lights::LIGHT_GAMES.admits(game) {
        count_line(ui, "Light volumes", data.lights.len());
        let without = data.lights.iter().filter(|l| l.shape.is_none()).count();
        if without > 0 {
            count_line(ui, "of them with no shape (marker only)", without);
        }
        let rows: Vec<(SubjectRef, String, [f32; 3])> = data
            .lights
            .iter()
            .map(|l| {
                let index = l.subject.index().unwrap_or(0);
                let name = l.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("light {index}"));
                let definition = l.definition.as_deref().map_or(String::new(), |d| format!(" · {}", leaf(d)));
                (l.subject, format!("{name}: {}{definition}", l.summary()), l.position)
            })
            .collect();
        egui::CollapsingHeader::new("Light volumes").id_salt(("scenario-lighting-lights", cx.tab_key)).default_open(true).show(ui, |ui| {
            subject_rows(ui, cx, "lights", &rows);
        });
    }
    for kind in [ProbeKind::Cubemap, ProbeKind::ReferencePoint, ProbeKind::Airprobe, ProbeKind::ShLightingPoint] {
        let count = data.count(kind);
        if count > 0 {
            count_line(ui, kind.label(), count);
        }
    }
    if lights::PROBE_GAMES.admits(game) {
        egui::CollapsingHeader::new("Cubemaps").id_salt(("scenario-lighting-cubemaps", cx.tab_key)).show(ui, |ui| {
            element_list(ui, cx, SubjectBlockId::Cubemap, &|e| element_text("cubemap", e));
        });
        egui::CollapsingHeader::new("Airprobes").id_salt(("scenario-lighting-airprobes", cx.tab_key)).show(ui, |ui| {
            element_list(ui, cx, SubjectBlockId::Airprobe, &|e| element_text("airprobe", e));
        });
    }
    count_line(ui, "Skies", data.skies.len());
    if !data.skies.is_empty() {
        egui::CollapsingHeader::new("Skies").id_salt(("scenario-lighting-skies", cx.tab_key)).show(ui, |ui| {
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
        egui::CollapsingHeader::new(format!("Warnings ({})", data.warnings.len())).id_salt(("scenario-lighting-warnings", cx.tab_key)).show(ui, |ui| {
            for warning in &data.warnings {
                note(ui, warning);
            }
        });
    }
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_LIGHTING);
    if menu == ToolbarMenu::View {
        // A toggle turned on here reads the level without the card open.
        start(cx, false);
    }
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
