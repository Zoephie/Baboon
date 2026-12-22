//! Level: what Sapien's zone-set switch (Ctrl+B, dialog 258) and status
//! readouts hold, with the view's own options.
//!
//! - The zone set or BSP shown: a picker, or the full list when Scenario >
//!   Switch zone set opens it ([`open_picker`]). A new choice loads the level
//!   again and keeps the current camera.
//! - The camera's BSP (Sapien's "Camera BSP - %s" / "- NONE"), a button
//!   back to the player start and the walk's counts.
//! - The coloring, All clusters and Animate.
//! - The designer zones (Halo 3 on), read from the document by field name,
//!   each marked when the zone set shown requires it.
//! - The load warnings count, which opens the Log card.

use blam_render::render::render_debug_structure::DebugColor;
use blam_render::render::render_structure::starting_camera;
use blam_sim::game::game_rules::GameRules;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet};
use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::host::level_tab::{LevelPageCx, LevelTab};
use crate::app::model_preview::next::host::panel::selection_label;
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_text_button};
use crate::app::ui_kit::style::subtle_dark;
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

pub const CARD: CardDef = CardDef {
    id: CardId::LEVEL,
    title: "Level",
    icon: ButtonIcon::Home,
    games: GameSet::ALL,
    default_open: true,
    needs_level: false,
    header: None,
    body: draw_body,
    menu: None,
    reset: None,
    shown: None,
};

/// What the card keeps between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LevelCardState {
    /// The full zone-set list is shown (Scenario > Switch zone set).
    picker_open: bool,
}

/// Shows the full zone-set list in the Level card, as Sapien's Ctrl+B dialog
/// does; pair it with revealing [`CardId::LEVEL`].
pub fn open_picker(tab: &mut LevelTab) {
    tab.cards.level.picker_open = true;
}

/// What can be picked: every zone set, then every BSP alone.
pub fn selection_choices(level: &Level) -> impl Iterator<Item = BspSelection> {
    (0..level.scenario.zone_sets.len()).map(|i| BspSelection::ZoneSet(i as u16))
        .chain((0..level.scenario.bsps.len()).map(|i| BspSelection::SingleBsp(i as u8)))
}

/// Sapien's camera BSP readout for the cluster the walk started from.
pub fn camera_bsp_label(level: &Level, bsp: Option<u8>) -> String {
    let Some(bsp) = bsp else { return "Camera BSP - NONE".to_owned() };
    let name = level
        .scenario
        .bsps
        .get(usize::from(bsp))
        .and_then(|reference| reference.structure.as_ref())
        .map(|structure| structure.path.rsplit('\\').next().unwrap_or(&structure.path).to_owned());
    match name {
        Some(name) => format!("Camera BSP - {name}"),
        None => format!("Camera BSP - {bsp}"),
    }
}

/// The scenario's designer zones by name, in block order (Halo 3 on); empty
/// for a game without the block.
pub fn designer_zones(tag: &TagFile) -> Vec<String> {
    let root = tag.root();
    let Some(block) = root.field("designer zones").and_then(|field| field.as_block()) else {
        return Vec::new();
    };
    block
        .iter()
        .enumerate()
        .map(|(i, zone)| zone.read_string_id("name").unwrap_or_else(|| format!("designer zone {i}")))
        .collect()
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    if let Some(loaded) = cx.level().cloned() {
        if !draw_level(ui, cx, &loaded) {
            return;
        }
    } else if let Some(error) = cx.tab.failed.as_ref().filter(|_| cx.tab.job.is_none()) {
        ui.colored_label(crate::app::ui_kit::panel_error_text(), format!("The level did not load: {error}"));
    } else {
        ui.label(egui::RichText::new("Loading the level…").color(subtle_dark()));
    }
    ui.separator();
    let game = cx.game();
    let picture = &mut cx.tab.picture;
    ui.horizontal(|ui| {
        ui.label("Coloring");
        let current = picture.color.unwrap_or_default();
        let mut color = current;
        ValueComboBox::from_id_salt("scenario-level-color")
            .width((ui.available_width() - 4.0).max(120.0))
            .selected_text(color.label())
            .show_ui(ui, |ui| {
                for choice in DebugColor::choices(game) {
                    ui.selectable_value(&mut color, choice, choice.label());
                }
            });
        if color != current {
            picture.color = Some(color);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.baboon_checkbox(&mut picture.all_clusters, "All clusters")
            .on_hover_text("Draw every cluster, not only those the portal walk reaches.");
        let mut animate = !cx.clock.is_paused();
        if ui.baboon_checkbox(&mut animate, "Animate").on_hover_text("Run the level's clock: water, skies, wind, particles.").changed() {
            cx.clock.set_paused(!animate);
        }
    });

    draw_designer_zones(ui, cx);
}

/// The part of the card that is of the level on show. False while another
/// zone set is on its way: only the picker and Cancel are there then.
fn draw_level(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, level: &Level) -> bool {
    let current = cx.tab.selection().unwrap_or(level.selection);
    let mut picked = current;
    ui.horizontal(|ui| {
        ui.label("Zone set");
        ValueComboBox::from_id_salt("scenario-level-selection")
            .width((ui.available_width() - 4.0).max(120.0))
            .truncate()
            .selected_text(selection_label(level, current))
            .show_ui(ui, |ui| {
                for choice in selection_choices(level) {
                    ui.selectable_value(&mut picked, choice, selection_label(level, choice));
                }
            });
    });
    if cx.tab.cards.level.picker_open {
        let mut open = true;
        ui.label(egui::RichText::new("Switch zone set / BSP").color(subtle_dark()).small());
        crate::app::ScrollArea::vertical().id_salt("scenario-level-picker").max_height(220.0).show(ui, |ui| {
            for choice in selection_choices(level) {
                if ui.selectable_label(choice == current, selection_label(level, choice)).clicked() {
                    picked = choice;
                    open = false;
                }
            }
        });
        if ui.button("Close").clicked() {
            open = false;
        }
        cx.tab.cards.level.picker_open = open;
    }
    if picked != current {
        let page = LevelPageCx { ctx: &cx.ctx, tag: &cx.page, prefs: &*cx.prefs, owner: cx.views.owner() };
        cx.tab.switch_to(picked, &page);
        return false;
    }
    if cx.tab.switching() {
        if ui.button("Cancel switch").clicked() {
            cx.tab.cancel_switch();
        }
        return false;
    }
    if let Some(error) = &cx.tab.failed {
        ui.colored_label(crate::app::ui_kit::panel_error_text(), format!("The level did not load: {error}"));
    }
    let start = cx.camera_cluster();
    ui.horizontal(|ui| {
        ui.label(camera_bsp_label(level, start.map(|cluster| cluster.bsp)));
        if let Some(cluster) = start {
            ui.label(egui::RichText::new(format!("cluster {}", cluster.cluster)).color(subtle_dark()));
        }
    });
    if icon_text_button(ui, ButtonIcon::Home, "Player start", true)
        .on_hover_text("Put the camera at the scenario's first player start.")
        .clicked()
    {
        to_player_start(cx);
    }
    ui.label(egui::RichText::new(status_line(cx)).color(subtle_dark()).small());
    let warnings = cx.tab.shown.as_ref().map_or(0, |shown| shown.notes.len());
    if warnings > 0
        && icon_text_button(ui, ButtonIcon::Warning, format!("{warnings} load warnings"), true)
            .on_hover_text("Show them in the Log card.")
            .clicked()
    {
        cx.reveal(CardId::LOG);
    }
    true
}

/// The camera the level opens with: the first player start, else a place that
/// looks at the level.
fn to_player_start(cx: &mut CardCx<'_, '_>) {
    let Some(shown) = &cx.tab.shown else { return };
    let start = cx.level().and_then(|level| level.start.as_ref());
    let mut camera = starting_camera(start, &shown.world.assets.bounds);
    camera.field_of_view = cx.tab.input.fov_degrees.unwrap_or(GameRules::of(cx.page.game).camera.field_of_view);
    cx.tab.camera = Some(ViewCamera::Fly(camera));
    cx.ctx.request_repaint();
}

/// The walk's counts, and whether the level is being loaded again.
fn status_line(cx: &CardCx<'_, '_>) -> String {
    let mut parts = Vec::new();
    if cx.tab.job.is_some() {
        parts.push("Loading…".to_owned());
    }
    if let (Some(level), Some(visible)) = (cx.level(), cx.drawn()) {
        let total: usize = level.bsps.iter().map(|bsp| bsp.structure.clusters.len()).sum();
        parts.push(format!("{}/{total} clusters", visible.clusters.len()));
        parts.push(format!("{} instances", visible.visible.instances.len()));
        if visible.overflowed {
            parts.push("walk overflowed".to_owned());
        }
    }
    parts.join(" · ")
}

/// The designer zones (Halo 3 on), each marked when the zone set shown
/// requires it.
fn draw_designer_zones(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let zones = cx.tab.cards.designer_zones.get(&cx.page, designer_zones);
    if zones.is_empty() {
        return;
    }
    let required = cx.level().map_or(0, |level| match level.selection {
        BspSelection::ZoneSet(i) => level.scenario.zone_sets.get(usize::from(i)).map_or(0, |set| set.required_designer_zones),
        BspSelection::SingleBsp(_) => 0,
    });
    ui.separator();
    egui::CollapsingHeader::new(format!("Designer zones ({})", zones.len()))
        .id_salt("scenario-level-designer-zones")
        .default_open(false)
        .show(ui, |ui| {
            for (i, name) in zones.iter().enumerate() {
                let needed = i < 32 && required & (1 << i) != 0;
                if needed {
                    ui.label(format!("{name} (required by this zone set)"));
                } else {
                    ui.label(name);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenario(game: &str) -> TagFile {
        TagFile::new(crate::core::bundled::locate_definitions_root().join(game).join("scenario.json")).unwrap()
    }

    #[test]
    fn a_new_scenario_has_no_designer_zones_and_halo_ce_has_no_block() {
        // A Halo 3 scenario has the block, empty when new.
        assert!(designer_zones(&scenario("halo3_mcc")).is_empty());
        assert!(scenario("halo3_mcc").root().field("designer zones").is_some(), "Halo 3 has the block");
        // Control: Halo CE's scenario has no such block at all.
        assert!(scenario("haloce_mcc").root().field("designer zones").is_none());
        assert!(designer_zones(&scenario("haloce_mcc")).is_empty());
    }

    #[test]
    fn designer_zones_are_read_by_name_in_block_order() {
        let mut tag = scenario("halo3_mcc");
        {
            let mut root = tag.root_mut();
            let mut zones = root.field_mut("designer zones").unwrap();
            let mut block = zones.as_block_mut().unwrap();
            block.add_element();
            block.add_element();
        }
        // Two unnamed zones read by their place.
        assert_eq!(designer_zones(&tag), ["designer zone 0", "designer zone 1"]);
    }
}
