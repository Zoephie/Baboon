//! C14 Clusters & structure debug (P2-C, plan §1.1 C14), the view parts:
//!
//! - The colouring by cluster palette (Halo CE's "Cluster properties", Halo
//!   2 on "Cluster palettes"), with each entry's colour, name and cluster
//!   count, and the unpainted clusters; the PVS colouring.
//! - The structure overlays (`overlay::structure`), each a checkbox here
//!   and the same in the View menu: portal planes with Sapien's 0–10
//!   transparency, unpainted clusters, the PVS from a cluster (the camera's,
//!   the selected one, or one named here), structure markers, the collision
//!   geometry, collision planes (Baboon's own per-tab store: add one under
//!   the camera, remove) and pathfinding.
//!
//! Cluster paint (Space / unpainted / eyedropper) is P4-B's.

use std::fmt::Write as _;

use blam_sim::structures::structure_bsp_constants::ClusterReference;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::editor::selection::EditorTabState;
use blam_render::render::render_debug_structure::{DebugColour, PALETTE_KEY_BSP};
use blam_sim::physics::collision_bsp::CollisionPlane;
use blam_sim::scenario::scenario_pvs::{PvsSource, pvs_set};
use blam_sim::structures::structure_cluster_palettes::ClusterPaletteKind;
use blam_sim::structures::structures::cluster_at;
use crate::app::model_preview::next::overlay::structure::{
    COLLISION_PLANES, PATHFINDING, PORTALS, PVS, STRUCTURE_COLLISION, STRUCTURE_MARKERS, UNPAINTED_CLUSTERS, palette_table, pathfinding, pathfinding_note, settings, swatch,
    with_settings,
};
use crate::app::model_preview::next::overlay::{CARD_CLUSTERS, card_menu, kind_toggle};
use crate::app::ui_kit::ValueComboBox;
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CARD_CLUSTERS,
    title: "Clusters & structure",
    icon: ButtonIcon::Group,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    card_menu(ui, menu, cx, CARD_CLUSTERS);
}

/// A row's small colour square.
fn swatch_square(ui: &mut egui::Ui, colour: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, colour);
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let game = loaded.level.scenario.game;
    let weak = subtle_dark();
    let mut current = settings(&cx.ctx, cx.tab_key);
    let table = palette_table(&cx.ctx, cx.tab_key, &loaded, None);
    let palettes = ClusterPaletteKind::of_game(game);

    // Colouring.
    ui.horizontal(|ui| {
        ui.label("Colouring");
        let mut colour = cx.view.colour;
        ValueComboBox::from_id_salt(("scenario-clusters-colour", cx.tab_key))
            .width((ui.available_width() - 4.0).max(120.0))
            .selected_text(colour.label())
            .show_ui(ui, |ui| {
                for choice in DebugColour::choices(Some(game)) {
                    ui.selectable_value(&mut colour, choice, choice.label());
                }
            });
        cx.view.colour = colour;
    });

    // The palette: its entries, their colours and counts.
    let palette = current.palette_for(game);
    if let Some(kind) = palette {
        ui.horizontal(|ui| {
            ui.label("Palette");
            let mut chosen = kind;
            ValueComboBox::from_id_salt(("scenario-clusters-palette", cx.tab_key))
                .width((ui.available_width() - 4.0).max(120.0))
                .selected_text(kind.label())
                .show_ui(ui, |ui| {
                    for &k in palettes {
                        ui.selectable_value(&mut chosen, k, k.label());
                    }
                });
            if chosen != kind {
                current.palette = Some(chosen);
                with_settings(&cx.ctx, cx.tab_key, |s| s.palette = Some(chosen));
                if matches!(cx.view.colour, DebugColour::Palette(_)) {
                    cx.view.colour = DebugColour::Palette(chosen);
                }
            }
        });
        let kind = current.palette_for(game).unwrap_or(kind);
        let counts = table.counts(kind);
        if ui.button(format!("Colour by {}", kind.label())).clicked() {
            cx.view.colour = DebugColour::Palette(kind);
        }
        for (&entry, &count) in &counts.entries {
            ui.horizontal(|ui| {
                swatch_square(ui, swatch(Some((PALETTE_KEY_BSP, entry.min(u32::from(u16::MAX)) as u16))));
                ui.label(table.entry_name(kind, entry));
                ui.label(egui::RichText::new(format!("{count} cluster{}", if count == 1 { "" } else { "s" })).color(weak));
            });
        }
        ui.horizontal(|ui| {
            swatch_square(ui, swatch(None));
            ui.label(format!("Unpainted: {} cluster{}", counts.unpainted, if counts.unpainted == 1 { "" } else { "s" }));
        });
        for b in table.bsps.iter().filter(|b| b.stale) {
            ui.label(egui::RichText::new(format!("BSP {}: the scenario's cluster data is stale; clusters take the nearest centroid's entry (as tool does).", b.bsp)).color(weak));
        }
        for note in &table.notes {
            ui.label(egui::RichText::new(note).color(weak));
        }
    } else {
        ui.label(egui::RichText::new("This game's Sapien paints no cluster palette.").color(weak));
    }

    ui.separator();
    // Portal planes and their transparency.
    kind_toggle(ui, cx, PORTALS);
    let mut transparency = current.portal_transparency;
    if ui
        .add(egui::Slider::new(&mut transparency, 0..=10).text("Portal transparency"))
        .on_hover_text("Sapien's portal transparency (0–10): the opacity of each portal's fill; 0 draws outlines only.")
        .changed()
    {
        with_settings(&cx.ctx, cx.tab_key, |s| s.portal_transparency = transparency);
    }
    kind_toggle(ui, cx, UNPAINTED_CLUSTERS);

    // PVS from a cluster (H2 on).
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, PVS);
        let camera = cx.view.camera.as_ref().map(|(_, c)| [c.position.x, c.position.y, c.position.z]);
        let camera_cluster = camera.and_then(|p| cluster_at(&loaded.level, p));
        let selection = cx.tab_state::<EditorTabState, _>(|e| e.selection.clone());
        let mut source = current.pvs_source;
        ui.horizontal_wrapped(|ui| {
            ui.label("From");
            ui.radio_value(&mut source, PvsSource::Camera, "Camera");
            ui.radio_value(&mut source, PvsSource::Selection, "Selection");
            let fixed = match source {
                PvsSource::Fixed(c) => c,
                _ => camera_cluster.unwrap_or(ClusterReference { bsp: 0, cluster: 0 }),
            };
            if ui.radio(matches!(source, PvsSource::Fixed(_)), "Cluster").clicked() {
                source = PvsSource::Fixed(fixed);
            }
            if let PvsSource::Fixed(mut c) = source {
                ui.add(egui::DragValue::new(&mut c.bsp).prefix("BSP ").range(0..=31));
                ui.add(egui::DragValue::new(&mut c.cluster).prefix("cluster ").range(0..=u16::MAX));
                source = PvsSource::Fixed(c);
            }
        });
        if source != current.pvs_source {
            with_settings(&cx.ctx, cx.tab_key, |s| s.pvs_source = source);
        }
        let from = source.resolve(camera_cluster, selection.subjects());
        let text = match from {
            None if source == PvsSource::Selection => "Select a cluster (click the structure) to start from.".to_owned(),
            None => "The camera is in no cluster.".to_owned(),
            Some(c) => match pvs_set(&loaded.level, c) {
                Some(set) => format!("Cluster {}:{} sees {} cluster{}.", c.bsp, c.cluster, set.len(), if set.len() == 1 { "" } else { "s" }),
                None => format!("Cluster {}:{}: the level stores no PVS for it.", c.bsp, c.cluster),
            },
        };
        ui.label(egui::RichText::new(text).color(weak));
        if ui.add_enabled(from.is_some(), egui::Button::new("Colour by PVS")).clicked() {
            cx.view.colour = DebugColour::Pvs;
        }
    }

    ui.separator();
    let markers: usize = loaded.level.bsps.iter().map(|b| b.structure.markers.len()).sum();
    ui.horizontal(|ui| {
        kind_toggle(ui, cx, STRUCTURE_MARKERS);
        ui.label(egui::RichText::new(format!("{markers}")).color(weak));
    });
    let edges: usize = loaded.level.collision.bsps.iter().map(|b| b.structure.edges.len()).sum();
    ui.horizontal(|ui| {
        kind_toggle(ui, cx, STRUCTURE_COLLISION);
        ui.label(egui::RichText::new(format!("{edges} edges")).color(weak));
    });

    // Collision planes (H2 on): Baboon's own, per tab.
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, COLLISION_PLANES);
        ui.label(egui::RichText::new("Kept in this tab only: Sapien's prefs-file planes are not read.").color(weak));
        let mut remove = None;
        for (i, plane) in current.planes.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{}  ({:.2}, {:.2}, {:.2})", plane.name, plane.point[0], plane.point[1], plane.point[2]));
                if ui.small_button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            with_settings(&cx.ctx, cx.tab_key, |s| {
                if i < s.planes.len() {
                    s.planes.remove(i);
                }
            });
        }
        if let Some((_, camera)) = &cx.view.camera
            && ui.button("Add plane ahead of the camera").clicked()
        {
            let f = camera.forward();
            let p = camera.position;
            let at = [p.x + f[0] * 5.0, p.y + f[1] * 5.0, p.z + f[2] * 5.0];
            let name = format!("plane {}", current.planes.len() + 1);
            with_settings(&cx.ctx, cx.tab_key, |s| s.planes.push(CollisionPlane::level_at(name, at)));
        }
    }

    // Pathfinding (H2 on).
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, PATHFINDING);
        let text = match (pathfinding(&cx.ctx, cx.tab_key, loaded.id), pathfinding_note(&cx.ctx, cx.tab_key, loaded.id)) {
            (Some(draw), note) => {
                let mut text = format!("{} sectors, {} ledge / threshold links", draw.sectors.len(), draw.special_links.len());
                if draw.broken > 0 {
                    let _ = write!(text, "; {} sectors whose outline would not walk", draw.broken);
                }
                if draw.undecoded_navmeshes > 0 {
                    let _ = write!(text, "; {} navmeshes not drawn (Havok data, not decoded)", draw.undecoded_navmeshes);
                }
                if let Some(note) = note {
                    let _ = write!(text, "; not read: {note}");
                }
                text
            }
            (None, Some(note)) => format!("Would not read: {note}"),
            (None, None) => "Read when turned on.".to_owned(),
        };
        ui.label(egui::RichText::new(text).color(weak));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_is_c14_on_every_game() {
        assert_eq!(CARD.id, CARD_CLUSTERS);
        assert_eq!(CARD.id.0, "clusters", "P1-D's ToolCard string");
        assert!(CARD.games.contains(blam_tags::game::GameId::HaloCe) && CARD.games.contains(blam_tags::game::GameId::Halo4));
        assert!(CARD.needs_level && CARD.menu.is_some());
    }
}
