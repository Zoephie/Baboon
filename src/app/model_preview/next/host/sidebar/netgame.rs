//! Netgame / MP: the multiplayer markers' overlays and lists (player
//! starting locations, Halo CE / Halo 2 netgame flags and equipment, Halo 2
//! to ODST spawn zones), the scenario's starting profiles, the game-mode
//! filter (the engine's `GameModeFilter`: the level loads again with it) and
//! Halo 4's Infinity mission.
//!
//! - The game-mode filter is off by default: the placements Sapien creates
//!   (every one up to ODST; Reach on, those its own campaign game allows,
//!   `SAPIEN_GAME`: game-mode objects included, `asymmetric` ones not). On,
//!   the engine creates only the placements a game of the chosen mode would
//!   (`allowed_by_game_mode`); the engines offered are the ones the game's
//!   placements can name (Halo CE vehicles' spawn flags, Halo 2 scenery's
//!   valid games, Halo 3 / ODST `global_game_engine_type_flags`, Reach and
//!   Halo 4's sandbox / megalo / campaign / survival / firefight).
//! - Infinity mission: Sapien rebuilds the list from its editor facade's
//!   mission table; no scenario block lists missions, so only "No Mission"
//!   is offered and the item says why.

use blam_sim::objects::object_placement::{CreationOptions, GameEngine, GameModeFilter};
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, LogLevel, ToolbarMenu, note, subject_list};
use crate::app::model_preview::next::host::level_tab::LevelPageCx;
use crate::app::model_preview::next::overlay::{self, CARD_NETGAME, count_line};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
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
    reset: None,
    shown: None,
};

/// The engines a game's placements can name, in the game's own order.
pub fn engines(game: GameId) -> &'static [GameEngine] {
    use GameEngine as E;
    match game {
        GameId::HaloCe => &[E::Slayer, E::Ctf, E::King, E::Oddball],
        GameId::Halo2 => &[E::Ctf, E::Slayer, E::Oddball, E::King, E::Juggernaut, E::Territories, E::Assault, E::Medic, E::Vip, E::Infection, E::Headhunter],
        GameId::Halo3 | GameId::Halo3Odst => &[E::Ctf, E::Slayer, E::Oddball, E::King, E::Juggernaut, E::Territories, E::Assault, E::Vip, E::Infection, E::Forge],
        GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => &[E::Forge, E::Megalo, E::Campaign, E::Firefight],
        GameId::CampaignEvolved | GameId::Halo5 | GameId::HaloCeSpeartest => &[],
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

/// The names of the document's starting profiles.
pub fn starting_profiles(tag: &TagFile) -> Vec<String> {
    let Some(block) = tag.root().field_path("player starting profile").and_then(|f| f.as_block()) else { return Vec::new() };
    block
        .iter()
        .enumerate()
        .map(|(i, e)| e.read_string("name").or_else(|| e.read_string_id("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("profile {i}")))
        .collect()
}

/// The filter as the panel loads with it, edited; `None` turns it off.
fn filter_controls(ui: &mut egui::Ui, game: GameId, current: &CreationOptions) -> CreationOptions {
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
            ValueComboBox::from_id_salt("scenario-netgame-engine")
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
    let Some(game) = cx.game() else { return };
    overlay::card_toggles(ui, cx, CARD_NETGAME);
    if let Some(shown) = cx.shown() {
        let table = &shown.level.scenario.subjects;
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
        egui::CollapsingHeader::new("Player starting locations").id_salt("scenario-netgame-starts").show(ui, |ui| {
            let subjects = cx.tab.cards.lists.subjects(&shown, SubjectBlockId::PlayerStartingLocation);
            subject_list(ui, cx, &subjects);
        });
        if matches!(game, GameId::HaloCe | GameId::Halo2) {
            egui::CollapsingHeader::new("Netgame flags").id_salt("scenario-netgame-flags").show(ui, |ui| {
                let subjects = cx.tab.cards.lists.subjects(&shown, SubjectBlockId::NetgameFlag);
                subject_list(ui, cx, &subjects);
            });
        }
    }
    let profiles = cx.tab.cards.starting_profiles.get(&cx.page, starting_profiles);
    if !profiles.is_empty() {
        egui::CollapsingHeader::new(format!("Starting profiles ({})", profiles.len())).id_salt("scenario-netgame-profiles").show(ui, |ui| {
            for name in profiles.iter() {
                ui.label(name);
            }
        });
    }
    ui.separator();
    let current = cx.tab.overlays.state.creation.clone();
    let next = filter_controls(ui, game, &current);
    if next != current && overlay::set_creation(cx, next.clone()) {
        let what = match next.game_mode {
            Some(filter) => format!("loading with the game mode filter: {}", engine_label(filter.engine)),
            None => "loading without a game mode filter".to_owned(),
        };
        cx.log(LogLevel::Info, what);
        let page = LevelPageCx { ctx: &cx.ctx, tag: &cx.page, owner: cx.views.owner() };
        cx.tab.reload(&page);
    }
    if GameSet::H4.contains(game) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Infinity mission");
            mission_choice(ui, cx);
        });
        note(ui, MISSION_NOTE);
    }
}

/// Halo 4's Infinity mission, "No Mission" only (module doc). Whether it was
/// clicked.
fn mission_choice(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) -> bool {
    let mission = &mut cx.tab.overlays.state.mission;
    let clicked = ui.radio(mission.is_none(), "No Mission").clicked();
    if clicked {
        *mission = None;
    }
    clicked
}

/// Why the Infinity mission list holds only "No Mission".
pub const MISSION_NOTE: &str = "Sapien fills the mission list from a source not yet read; the scenario lists none.";

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_NETGAME);
    if menu == ToolbarMenu::Scenario && cx.game().is_some_and(|game| GameSet::H4.contains(game)) {
        ui.menu_button("Infinity mission", |ui| {
            if mission_choice(ui, cx) {
                close_menu(ui);
            }
            note(ui, MISSION_NOTE);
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
