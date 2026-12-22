//! C1 Level (P1-A): what Sapien's zone-set switch (Ctrl+B, dlg 258) and
//! status readouts hold, with the view's own options.
//!
//! - The zone set or BSP shown: a picker, or the full list when Scenario >
//!   Switch zone set opens it ([`open_picker`]). A new choice loads the level
//!   again and keeps the current camera.
//! - The camera's BSP (Sapien's "Camera BSP - %s" / "- NONE"), a button
//!   back to the player start, the walk's counts and the load time.
//! - The colouring, All clusters and Animate (the old card over the view).
//! - The designer zones (Halo 3 on), read from the document by field name,
//!   each marked when the zone set shown requires it.
//! - The load warnings count, which opens the Log card.

use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet};
use crate::app::model_preview::next::host::panel::selection_label;
use blam_render::render::render_debug_structure::DebugColour;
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
};

/// The card's per-tab state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LevelCardState {
    /// The full zone-set list is shown (Scenario > Switch zone set).
    picker_open: bool,
}

/// Shows the full zone-set list in `tab_key`'s Level card, as Sapien's
/// Ctrl+B dialog does; pair it with `sidebar::reveal(.., CardId::LEVEL)`.
pub fn open_picker(ctx: &egui::Context, tab_key: &str) {
    crate::app::model_preview::next::host::state::with_tab_state::<LevelCardState, _>(ctx, tab_key, |state| {
        state.picker_open = true;
    });
}

/// The loader selects one of these entries on open.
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
    let mut picker_open = cx.tab_state::<LevelCardState, _>(|state| state.picker_open);
    let picker_was_open = picker_open;
    let loaded = if cx.view.switching_zone() { cx.view.loaded.clone() } else { cx.loaded.clone() };
    if let Some(loaded) = loaded {
        let level = &loaded.level;
        let current = cx.view.requested_selection().unwrap_or(level.selection);
        let mut picked = current;
        ui.horizontal(|ui| {
            ui.label("Zone set");
            ValueComboBox::from_id_salt(("scenario-level-selection", cx.tab_key))
                .width((ui.available_width() - 4.0).max(120.0))
                .truncate()
                .selected_text(selection_label(level, current))
                .show_ui(ui, |ui| {
                    for choice in selection_choices(level) {
                        ui.selectable_value(&mut picked, choice, selection_label(level, choice));
                    }
                });
        });
        if picker_open {
            ui.label(egui::RichText::new("Switch zone set / BSP").color(subtle_dark()).small());
            crate::app::ScrollArea::vertical()
                .id_salt(("scenario-level-picker", cx.tab_key))
                .max_height(220.0)
                .show(ui, |ui| {
                    for choice in selection_choices(level) {
                        if ui.selectable_label(choice == current, selection_label(level, choice)).clicked() {
                            picked = choice;
                            picker_open = false;
                        }
                    }
                });
            if ui.button("Close").clicked() {
                picker_open = false;
            }
        }
        if picked != current {
            cx.requests.zone_switch = Some(picked);
        }
        if cx.view.switching_zone() && ui.button("Cancel switch").clicked() {
            cx.requests.zone_switch = Some(level.selection);
        }
        if picker_open != picker_was_open {
            cx.tab_state::<LevelCardState, _>(|state| state.picker_open = picker_open);
        }
        if cx.view.switching_zone() || cx.requests.zone_switch.is_some() {
            return;
        }
        if let Some(error) = &cx.view.error {
            ui.colored_label(crate::app::ui_kit::panel_error_text(), format!("The level did not load: {error}"));
        }
        let start = cx.view.visible.as_ref().and_then(|(_, visible)| visible.start);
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
            cx.view.camera = Some((loaded.id, loaded.start_camera()));
        }
        ui.label(egui::RichText::new(status_line(cx)).color(subtle_dark()).small());
        let warnings = level.warnings.len();
        if warnings > 0
            && icon_text_button(ui, ButtonIcon::Warning, format!("{warnings} load warnings"), true)
                .on_hover_text("Show them in the Log card.")
                .clicked()
        {
            cx.reveal(CardId::LOG);
        }
    } else if cx.view.job.is_some() || cx.view.error.is_none() {
        ui.label(egui::RichText::new("Loading the level…").color(subtle_dark()));
    } else if let Some(error) = &cx.view.error {
        ui.colored_label(crate::app::ui_kit::panel_error_text(), format!("The level did not load: {error}"));
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Colouring");
        let mut colour = cx.view.colour;
        ValueComboBox::from_id_salt(("scenario-level-colour", cx.tab_key))
            .width((ui.available_width() - 4.0).max(120.0))
            .selected_text(colour.label())
            .show_ui(ui, |ui| {
                for choice in DebugColour::choices(cx.game) {
                    ui.selectable_value(&mut colour, choice, choice.label());
                }
            });
        cx.view.colour = colour;
    });
    ui.horizontal_wrapped(|ui| {
        ui.baboon_checkbox(&mut cx.view.all_clusters, "All clusters")
            .on_hover_text("Draw every cluster, not only those the portal walk reaches.");
        let mut animate = !cx.view.paused;
        ui.baboon_checkbox(&mut animate, "Animate").on_hover_text("Run the level's clock: water, skies, wind, particles.");
        cx.view.paused = !animate;
    });

    draw_designer_zones(ui, cx);
}

/// The walk's counts and the load time, as the old card's status said.
fn status_line(cx: &CardCx<'_, '_>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    if cx.view.job.is_some() {
        text.push_str("Loading… ");
    }
    let Some(loaded) = &cx.loaded else { return text };
    let total: usize = loaded.scene.cluster_counts.iter().map(|&(_, n)| usize::from(n)).sum();
    if let Some((_, visible)) = &cx.view.visible {
        let _ = write!(text, "{}/{} clusters · {} instances", visible.clusters.len(), total, visible.visible.instances.len());
        if visible.overflowed {
            text.push_str(" · walk overflowed");
        }
        text.push_str(" · ");
    }
    let _ = write!(text, "loaded in {} ms", loaded.elapsed.as_millis());
    text
}

/// The designer zones (Halo 3 on), each marked when the zone set shown
/// requires it.
fn draw_designer_zones(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let zones = designer_zones(cx.tag);
    if zones.is_empty() {
        return;
    }
    let required = cx.loaded.as_ref().map_or(0, |loaded| match loaded.level.selection {
        BspSelection::ZoneSet(i) => {
            loaded.level.scenario.zone_sets.get(usize::from(i)).map_or(0, |set| set.required_designer_zones)
        }
        BspSelection::SingleBsp(_) => 0,
    });
    ui.separator();
    egui::CollapsingHeader::new(format!("Designer zones ({})", zones.len()))
        .id_salt(("scenario-level-designer-zones", cx.tab_key))
        .default_open(false)
        .show(ui, |ui| {
            for (i, name) in zones.iter().enumerate() {
                let needed = i < 32 && required & (1 << i) != 0;
                let text = if needed { format!("{name} (required by this zone set)") } else { name.clone() };
                ui.label(text);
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
