//! C8 Netgame / MP (P2-A, view): the multiplayer markers' overlays and
//! lists (player starting locations, Halo CE / Halo 2 netgame flags and
//! equipment, Halo 2 to ODST spawn zones), the scenario's starting
//! profiles, the game-mode filter (the engine's `GameModeFilter`: the level
//! loads again with it) and Halo 4's Infinity mission.
//!
//! - The game-mode filter is off by default: the placements Sapien creates
//!   (every one up to ODST; Reach on, those its own campaign game allows,
//!   `SAPIEN_GAME`: game-mode objects included, `asymmetric` ones not). On,
//!   the engine creates only the placements a game of the chosen mode would
//!   (`allowed_by_game_mode`); the engines
//!   offered are the ones the game's placements can name (the reader's maps
//!   in `scenario.rs`: Halo CE vehicles' spawn flags, Halo 2 scenery's
//!   valid games, Halo 3 / ODST `global_game_engine_type_flags`, Reach and
//!   Halo 4's sandbox / megalo / campaign / survival / firefight).
//! - Infinity mission [U]: Sapien rebuilds the list from its editor facade's
//!   mission table, whose filler was not traced (`halo4.md` §2,
//!   `halo2amp.md`); no scenario block was found that lists missions, so
//!   only "No Mission" is offered and the item says why.

use blam_sim::objects::object_placement::{CreationOptions, GameEngine, GameModeFilter};
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::overlay::{self, CARD_NETGAME, OverlayState, card_subjects, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
use crate::app::ui_kit::style::subtle_dark;
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

pub const CARD: CardDef = CardDef {
    id: CARD_NETGAME,
    title: "Netgame / MP",
    icon: ButtonIcon::Markers,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

/// The engines a game's placements can name, in the game's own order.
pub fn engines(game: GameId) -> &'static [GameEngine] {
    use GameEngine as E;
    match game {
        GameId::HaloCe => &[E::Slayer, E::Ctf, E::King, E::Oddball],
        GameId::Halo2 => &[E::Ctf, E::Slayer, E::Oddball, E::King, E::Juggernaut, E::Territories, E::Assault, E::Medic, E::Vip, E::Infection, E::Headhunter],
        GameId::Halo3 | GameId::Halo3Odst => &[E::Ctf, E::Slayer, E::Oddball, E::King, E::Juggernaut, E::Territories, E::Assault, E::Vip, E::Infection, E::Forge],
        GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => &[E::Forge, E::Megalo, E::Campaign, E::Firefight],
        _ => &[],
    }
}

/// An engine's name as the menus show it.
pub fn engine_label(engine: GameEngine) -> &'static str {
    use GameEngine as E;
    match engine {
        E::Ctf => "Capture the flag",
        E::Slayer => "Slayer",
        E::Oddball => "Oddball",
        E::King => "King of the hill",
        E::Juggernaut => "Juggernaut",
        E::Territories => "Territories",
        E::Assault => "Assault",
        E::Vip => "VIP",
        E::Infection => "Infection",
        E::Medic => "Medic",
        E::Headhunter => "Headhunter",
        E::Race => "Race",
        E::Forge => "Forge (sandbox)",
        E::Megalo => "Custom game (megalo)",
        E::Campaign => "Campaign",
        E::Firefight => "Firefight",
    }
}

/// Whether the game's placements carry a symmetry (Halo 3 on).
fn has_symmetry(game: GameId) -> bool {
    !matches!(game, GameId::HaloCe | GameId::Halo2)
}

/// Whether the game's placements can be megalo props (Reach, Halo 4).
fn has_megalo_props(game: GameId) -> bool {
    matches!(game, GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp)
}

/// The names of the scenario's starting profiles (the document's block).
pub fn starting_profiles(tag: &TagFile) -> Vec<String> {
    let Some(block) = tag.root().field_path("player starting profile").and_then(|f| f.as_block()) else { return Vec::new() };
    block
        .iter()
        .enumerate()
        .map(|(i, e)| e.read_string("name").or_else(|| e.read_string_id("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("profile {i}")))
        .collect()
}

/// The filter as the panel loads with it, edited; `None` turns it off.
fn filter_controls(ui: &mut egui::Ui, cx: &CardCx<'_, '_>, game: GameId, current: &CreationOptions) -> CreationOptions {
    let mut next = current.clone();
    let offered = engines(game);
    let mut on = next.game_mode.is_some();
    if ui.baboon_checkbox(&mut on, "Filter placements by game mode").on_hover_text("Off: the placements Sapien creates. On: only the placements a game of this mode creates. The level loads again.").changed() {
        next.game_mode = on.then(|| GameModeFilter { engine: offered.first().copied().unwrap_or_default(), ..GameModeFilter::default() });
    }
    if let Some(filter) = next.game_mode.as_mut() {
        let mut engine = filter.engine;
        ui.horizontal(|ui| {
            ui.label("Mode");
            ValueComboBox::from_id_salt(("scenario-netgame-engine", cx.tab_key))
                .width((ui.available_width() - 4.0).max(120.0))
                .selected_text(engine_label(engine))
                .show_ui(ui, |ui| {
                    for &choice in offered {
                        ui.selectable_value(&mut engine, choice, engine_label(choice));
                    }
                });
        });
        filter.engine = engine;
        if has_symmetry(game) {
            ui.baboon_checkbox(&mut filter.symmetric, "Symmetric game").on_hover_text("Symmetric placements need it, asymmetric ones need it off (not in Forge)");
        }
        if has_megalo_props(game) {
            ui.baboon_checkbox(&mut filter.show_megalo_props, "Show megalo props").on_hover_text("Placements flagged 'hide unless megalo required'");
        }
    }
    next
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(game) = cx.game else { return };
    overlay::card_toggles(ui, cx, CARD_NETGAME);
    if let Some(table) = card_subjects(cx) {
        for (id, what) in [
            (SubjectBlockId::PlayerStartingLocation, "Player starting locations"),
            (SubjectBlockId::NetgameFlag, "Netgame flags"),
            (SubjectBlockId::NetgameEquipment, "Netgame equipment"),
            (SubjectBlockId::StaticRespawnZone, "Respawn zones"),
            (SubjectBlockId::StaticInitialSpawnZone, "Initial spawn zones"),
        ] {
            if table.block(id).is_some() {
                count_line(ui, what, table.count(id));
            }
        }
    } else {
        ui.label(egui::RichText::new("The level's markers are not read yet.").color(subtle_dark()).small());
    }
    egui::CollapsingHeader::new("Player starting locations").id_salt(("scenario-netgame-starts", cx.tab_key)).show(ui, |ui| {
        element_list(ui, cx, SubjectBlockId::PlayerStartingLocation, &|e| element_text("start", e));
    });
    if matches!(game, GameId::HaloCe | GameId::Halo2) {
        egui::CollapsingHeader::new("Netgame flags").id_salt(("scenario-netgame-flags", cx.tab_key)).show(ui, |ui| {
            element_list(ui, cx, SubjectBlockId::NetgameFlag, &|e| element_text("flag", e));
        });
    }
    let profiles = starting_profiles(cx.tag);
    if !profiles.is_empty() {
        egui::CollapsingHeader::new(format!("Starting profiles ({})", profiles.len())).id_salt(("scenario-netgame-profiles", cx.tab_key)).show(ui, |ui| {
            for name in &profiles {
                ui.label(name);
            }
        });
    }
    ui.separator();
    let current = cx.tab_state::<OverlayState, _>(|state| state.creation.clone());
    let next = filter_controls(ui, cx, game, &current);
    if next != current && overlay::set_creation(cx, next.clone()) {
        let what = match next.game_mode {
            Some(filter) => format!("loading with the game mode filter: {}", engine_label(filter.engine)),
            None => "loading without a game mode filter".to_owned(),
        };
        cx.log(super::LogLevel::Info, what);
    }
    if GameSet::H4.contains(game) {
        ui.separator();
        mission_controls(ui, cx);
    }
}

/// Halo 4's Infinity mission: "No Mission" only (module doc).
fn mission_controls(ui: &mut egui::Ui, cx: &CardCx<'_, '_>) {
    let none = cx.tab_state::<OverlayState, _>(|state| state.mission.is_none());
    ui.horizontal(|ui| {
        ui.label("Infinity mission");
        if ui.radio(none, "No Mission").clicked() {
            cx.tab_state::<OverlayState, _>(|state| state.mission = None);
        }
    });
    ui.label(egui::RichText::new(MISSION_NOTE).color(subtle_dark()).small());
}

/// Why the Infinity mission list holds only "No Mission".
pub const MISSION_NOTE: &str = "Sapien fills the mission list from a source not yet read; the scenario lists none.";

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_NETGAME);
    if menu == ToolbarMenu::Scenario && cx.game.is_some_and(|game| GameSet::H4.contains(game)) {
        ui.menu_button("Infinity mission", |ui| {
            let none = cx.tab_state::<OverlayState, _>(|state| state.mission.is_none());
            if ui.radio(none, "No Mission").clicked() {
                cx.tab_state::<OverlayState, _>(|state| state.mission = None);
                close_menu(ui);
            }
            ui.label(egui::RichText::new(MISSION_NOTE).color(subtle_dark()).small());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each game offers the engines its placements can name; Halo CE's
    /// vehicle flags name no Forge (the control).
    #[test]
    fn engines_follow_the_games_placement_flags() {
        assert!(engines(GameId::HaloCe).contains(&GameEngine::Ctf));
        assert!(!engines(GameId::HaloCe).contains(&GameEngine::Forge));
        assert!(engines(GameId::Halo2).contains(&GameEngine::Headhunter));
        assert!(engines(GameId::Halo3).contains(&GameEngine::Forge));
        assert!(engines(GameId::HaloReach).contains(&GameEngine::Megalo));
        assert!(!engines(GameId::HaloReach).contains(&GameEngine::Slayer), "Reach's placements name sandbox / megalo / campaign / survival only");
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
            assert!(!engines(game).is_empty(), "{game:?}");
        }
    }
}
