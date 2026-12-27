//! AI layout: the AI overlays' toggles (`overlay::ai`, also in the View
//! menu), the AI blocks' counts, a list of the AI points the engine's subject
//! table reads (a click selects one, Go to stands the camera off it), Halo
//! CE's `M` labels' encounter, and the way into the AI Objectives window
//! (Halo 3 on).
//!
//! Placements only: no AI runs.

use blam_sim::scenario::scenario_ai_shapes::field_text;
use blam_sim::scenario::scenario_subjects::{self, SubjectBlockId};
use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu, element_rows, note};
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::next::overlay::{self, CARD_AI, count_line, element_text};
use crate::app::ui_kit::ValueComboBox;
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CARD_AI,
    title: "AI layout",
    icon: ButtonIcon::NavigationPane,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
    reset: None,
    shown: None,
};

/// What the card keeps between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiCardState {
    /// The AI block the list shows; `None`: the first one there is.
    list: Option<SubjectBlockId>,
}

/// The AI blocks the list offers in `game`, in Sapien's tree order.
pub fn listed_blocks(game: GameId) -> &'static [SubjectBlockId] {
    use SubjectBlockId as B;
    match game {
        GameId::HaloCe => &[B::EncounterSquadStartingLocation, B::EncounterSquadMovePosition, B::EncounterFiringPosition, B::EncounterPlayerStartingLocation, B::CommandListPoint],
        GameId::Halo2 | GameId::Halo3 => &[B::SquadStartingLocation, B::FiringPosition, B::ScriptPoint, B::FlockSource, B::FlockSink],
        GameId::Halo3Odst => &[B::SquadSpawnPoint, B::SquadSpawnFormation, B::FiringPosition, B::ScriptPoint, B::FlockSource, B::FlockSink],
        GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => {
            &[B::SquadSpawnPoint, B::SquadSpawnFormation, B::FiringPosition, B::ScriptPoint, B::FlockSource, B::FlockDestination]
        }
        GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => &[],
    }
}

/// A block's label, as the engine's subject table names it.
fn block_label(game: GameId, id: SubjectBlockId) -> &'static str {
    scenario_subjects::row(game, id).map_or("?", |row| row.label)
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let (Some(game), Some(shown)) = (cx.game(), cx.shown()) else { return };
    overlay::card_toggles(ui, cx, CARD_AI);
    if game == GameId::HaloCe {
        draw_encounter_pick(ui, cx);
    }
    ui.separator();
    draw_counts(ui, &shown, game);
    if GameSet::H3_ON.contains(game) && ui.button("AI Objectives…").on_hover_text("The objectives' task grid (Sapien's AI Objectives window)").clicked() {
        super::ai_objectives::open(cx.tab);
        cx.ctx.request_repaint();
    }
    draw_list(ui, cx, &shown, game);
}

/// Halo CE's encounters, by index.
fn encounter_names(tag: &TagFile) -> Vec<String> {
    let root = tag.root();
    let Some(block) = root.field("encounters").and_then(|field| field.as_block()) else { return Vec::new() };
    let name = |(i, e): (usize, TagStruct<'_>)| e.field("name").and_then(field_text).map_or_else(|| format!("encounter {i}"), |n| format!("{i}: {n}"));
    block.iter().enumerate().map(name).collect()
}

/// Halo CE: the encounter whose squads the `M` labels name when nothing in
/// an encounter is selected.
fn draw_encounter_pick(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let names = cx.tab.cards.encounters.get(&cx.page, encounter_names);
    if names.is_empty() {
        return;
    }
    let current = cx.tab.overlays.encounter.encounter;
    let mut picked = current;
    let text = |e: Option<u32>| e.and_then(|i| names.get(i as usize).cloned()).unwrap_or_else(|| "The selection's".to_owned());
    ui.horizontal(|ui| {
        ui.label("Labels for").on_hover_text("Encounter labels (M): the encounter of a selected point, else this one");
        ValueComboBox::from_id_salt("scenario-ai-encounter")
            .width((ui.available_width() - 4.0).max(120.0))
            .truncate()
            .selected_text(text(current))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut picked, None, "The selection's");
                for i in 0..names.len() as u32 {
                    ui.selectable_value(&mut picked, Some(i), text(Some(i)));
                }
            });
    });
    if picked != current {
        cx.tab.overlays.encounter.encounter = picked;
        cx.ctx.request_repaint();
    }
}

/// The subject table's AI counts, and the AI shapes' (zones, areas, hints,
/// patrols) with what did not resolve.
fn draw_counts(ui: &mut egui::Ui, shown: &ShownLevel, game: GameId) {
    let scenario = &shown.level.scenario;
    for &id in listed_blocks(game) {
        if scenario.subjects.block(id).is_some() {
            count_line(ui, block_label(game, id), scenario.subjects.count(id));
        }
    }
    let shapes = &scenario.ai;
    let counts = shapes.counts();
    if game != GameId::HaloCe {
        count_line(ui, "Zones", counts.zones);
        count_line(ui, "Areas", counts.areas);
        count_line(ui, "Hints", counts.hints.values().sum());
    }
    if GameSet::H3_ON.without(GameId::Halo3).contains(game) {
        count_line(ui, "Squad patrols", counts.patrols);
    }
    let framed = shapes.zones.iter().flat_map(|zone| &zone.firing_positions).filter(|fp| fp.point.reference_frame.is_some()).count();
    if framed > 0 {
        note(ui, format!("{framed} firing positions sit on a reference frame: drawn gray at their stored (frame-local) point"));
    }
    if !shapes.unresolved.is_empty() {
        ui.label(egui::RichText::new(format!("{} AI fields did not read", shapes.unresolved.len())).color(subtle_dark()).small())
            .on_hover_text(shapes.unresolved.join("\n"));
    }
}

/// One AI block's elements as a list (virtualized, scrolled by its bar).
fn draw_list(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, shown: &ShownLevel, game: GameId) {
    let subjects = &shown.level.scenario.subjects;
    let offered: Vec<SubjectBlockId> = listed_blocks(game).iter().copied().filter(|&id| subjects.count(id) > 0).collect();
    let Some(&first) = offered.first() else { return };
    let current = cx.tab.cards.ai.list.filter(|id| offered.contains(id)).unwrap_or(first);
    let mut picked = current;
    ui.horizontal(|ui| {
        ui.label("List");
        ValueComboBox::from_id_salt("scenario-ai-list")
            .width((ui.available_width() - 4.0).max(120.0))
            .truncate()
            .selected_text(block_label(game, current))
            .show_ui(ui, |ui| {
                for &id in &offered {
                    ui.selectable_value(&mut picked, id, block_label(game, id));
                }
            });
    });
    if picked != current {
        cx.tab.cards.ai.list = Some(picked);
    }
    let prefix = block_label(game, picked);
    element_rows(ui, cx, picked, &|element| element_text(prefix, element));
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_AI);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every listed block is a row of its game's subject table (the list
    /// never offers a block the game lacks); the control: Halo 3 has no
    /// spawn points (ODST's), Halo CE no zones' firing positions.
    #[test]
    fn listed_blocks_are_the_games_subject_rows() {
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
            for &id in listed_blocks(game) {
                assert!(scenario_subjects::row(game, id).is_some(), "{game:?}: {id:?} is not a row");
            }
        }
        assert!(scenario_subjects::row(GameId::Halo3, SubjectBlockId::SquadSpawnPoint).is_none());
        assert!(!listed_blocks(GameId::Halo3).contains(&SubjectBlockId::SquadSpawnPoint));
        assert!(!listed_blocks(GameId::HaloCe).contains(&SubjectBlockId::FiringPosition));
    }
}
