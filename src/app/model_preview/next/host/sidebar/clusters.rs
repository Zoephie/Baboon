//! Clusters & structure debug, the view parts:
//!
//! - The coloring by cluster palette (Halo CE's "Cluster properties", Halo 2
//!   on "Cluster palettes"), with each entry's color, name and cluster
//!   count, and the unpainted clusters; the PVS coloring.
//! - The structure overlays (`overlay::structure`), each a checkbox here
//!   and the same in the View menu: portal planes with Sapien's 0–10
//!   transparency, unpainted clusters, the PVS from a cluster (the camera's,
//!   the selected one, or one named here), structure markers, the collision
//!   geometry, collision planes (Baboon's own, per tab: add one ahead of the
//!   camera, remove) and pathfinding.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use blam_render::render::render_debug_structure::{DebugColor, cluster_colors};
use blam_render::render::render_world::{RenderWorld, WorldRef};
use blam_sim::physics::collision_bsp::CollisionPlane;
use blam_sim::scenario::scenario_pvs::{PvsSource, pvs_set};
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::structures::structure_cluster_palettes::{ClusterPaletteKind, ClusterPaletteTable};
use blam_tags::game::GameId;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::overlay::structure::{
    COLLISION_PLANES, PATHFINDING, PORTALS, PVS, STRUCTURE_COLLISION, STRUCTURE_MARKERS, UNPAINTED_CLUSTERS, palette_table, pathfinding, pathfinding_note,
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
    reset: None,
    shown: None,
};

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    card_menu(ui, menu, cx, CARD_CLUSTERS);
}

/// One palette of the level as the card lists it: worked out once per table
/// and palette.
pub(super) struct PaletteRows {
    table: Arc<ClusterPaletteTable>,
    kind: ClusterPaletteKind,
    entries: Vec<PaletteRow>,
    unpainted: usize,
    /// `None`: every cluster has an entry.
    unpainted_color: Option<egui::Color32>,
}

struct PaletteRow {
    color: Option<egui::Color32>,
    name: String,
    clusters: usize,
}

impl PaletteRows {
    fn of(level: &Level, world: &RenderWorld, table: &Arc<ClusterPaletteTable>, kind: ClusterPaletteKind) -> Self {
        let world = WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects };
        // The view's own colors, by cluster.
        let colors = cluster_colors(level, world, DebugColor::Palette(kind), table, None).unwrap_or_default();
        let clusters = world.assets.origins.cluster_counts.iter().flat_map(|&(bsp, count)| (0..count).map(move |cluster| ClusterReference { bsp, cluster: cluster as u16 }));
        let mut by_entry = BTreeMap::new();
        for (cluster, &color) in clusters.zip(colors.iter()) {
            by_entry.entry(table.entry(cluster, kind)).or_insert_with(|| swatch(color));
        }
        let counts = table.counts(kind);
        let entries = counts.entries.iter().map(|(&entry, &clusters)| PaletteRow { color: by_entry.get(&Some(entry)).copied(), name: table.entry_name(kind, entry), clusters }).collect();
        PaletteRows { table: Arc::clone(table), kind, entries, unpainted: counts.unpainted, unpainted_color: by_entry.get(&None).copied() }
    }
}

/// A cluster's color (linear light) as egui has colors.
fn swatch([r, g, b, _]: [u8; 4]) -> egui::Color32 {
    let light = |channel: u8| f32::from(channel) / 255.0;
    egui::Color32::from(egui::Rgba::from_rgb(light(r), light(g), light(b)))
}

/// A row's small color square.
fn swatch_square(ui: &mut egui::Ui, color: Option<egui::Color32>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if let Some(color) = color {
        ui.painter().rect_filled(rect, 2.0, color);
    }
}

/// `3 clusters`.
fn clusters_text(count: usize) -> String {
    format!("{count} cluster{}", if count == 1 { "" } else { "s" })
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let Some(loaded) = cx.level().cloned() else { return };
    let game = loaded.scenario.game;
    let weak = subtle_dark();

    ui.horizontal(|ui| {
        ui.label("Coloring");
        let current = cx.tab.picture.color.unwrap_or_default();
        let mut color = current;
        ValueComboBox::from_id_salt("scenario-clusters-color")
            .width((ui.available_width() - 4.0).max(120.0))
            .selected_text(color.label())
            .show_ui(ui, |ui| {
                for choice in DebugColor::choices(Some(game)) {
                    ui.selectable_value(&mut color, choice, choice.label());
                }
            });
        if color != current {
            cx.tab.picture.color = Some(color);
        }
    });
    draw_palette(ui, cx, &loaded, game);

    ui.separator();
    // Portal planes and their transparency.
    kind_toggle(ui, cx, PORTALS);
    ui.add(egui::Slider::new(&mut cx.tab.overlays.structure.portal_transparency, 0..=10).text("Portal transparency"))
        .on_hover_text("Sapien's portal transparency (0–10): the opacity of each portal's fill; 0 draws outlines only.");
    kind_toggle(ui, cx, UNPAINTED_CLUSTERS);

    // PVS from a cluster (H2 on).
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, PVS);
        draw_pvs(ui, cx, &loaded);
    }

    ui.separator();
    let markers: usize = loaded.bsps.iter().map(|bsp| bsp.structure.markers.len()).sum();
    ui.horizontal(|ui| {
        kind_toggle(ui, cx, STRUCTURE_MARKERS);
        ui.label(egui::RichText::new(format!("{markers}")).color(weak));
    });
    let edges: usize = loaded.collision.bsps.iter().map(|(_, bsp)| bsp.structure.edges.len()).sum();
    ui.horizontal(|ui| {
        kind_toggle(ui, cx, STRUCTURE_COLLISION);
        ui.label(egui::RichText::new(format!("{edges} edges")).color(weak));
    });

    // Collision planes (H2 on): Baboon's own, per tab.
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, COLLISION_PLANES);
        draw_planes(ui, cx);
    }

    // Pathfinding (H2 on).
    if GameSet::H2_ON.contains(game) {
        ui.separator();
        kind_toggle(ui, cx, PATHFINDING);
        let text = match (pathfinding(&cx.tab.overlays), pathfinding_note(&cx.tab.overlays)) {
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

/// The palette: its entries, their colors and counts.
fn draw_palette(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, level: &Level, game: GameId) {
    let weak = subtle_dark();
    let Some(current) = cx.tab.overlays.structure.palette_for(game) else {
        ui.label(egui::RichText::new("This game's Sapien paints no cluster palette.").color(weak));
        return;
    };
    let mut kind = current;
    ui.horizontal(|ui| {
        ui.label("Palette");
        ValueComboBox::from_id_salt("scenario-clusters-palette")
            .width((ui.available_width() - 4.0).max(120.0))
            .selected_text(kind.label())
            .show_ui(ui, |ui| {
                for &choice in ClusterPaletteKind::of_game(game) {
                    ui.selectable_value(&mut kind, choice, choice.label());
                }
            });
    });
    if kind != current {
        cx.tab.overlays.structure.palette = Some(kind);
        if matches!(cx.tab.picture.color, Some(DebugColor::Palette(_))) {
            cx.tab.picture.color = Some(DebugColor::Palette(kind));
        }
    }
    if ui.button(format!("Color by {}", kind.label())).clicked() {
        cx.tab.picture.color = Some(DebugColor::Palette(kind));
    }
    let (Some(table), Some(shown)) = (palette_table(&cx.tab.overlays), &cx.tab.shown) else {
        ui.label(egui::RichText::new("Reading the cluster palettes…").color(weak));
        return;
    };
    let kept = cx.tab.cards.palette.take().filter(|rows| rows.kind == kind && Arc::ptr_eq(&rows.table, table));
    let rows = kept.unwrap_or_else(|| PaletteRows::of(level, &shown.world, table, kind));
    for row in &rows.entries {
        ui.horizontal(|ui| {
            swatch_square(ui, row.color);
            ui.label(&row.name);
            ui.label(egui::RichText::new(clusters_text(row.clusters)).color(weak));
        });
    }
    ui.horizontal(|ui| {
        swatch_square(ui, rows.unpainted_color);
        ui.label(format!("Unpainted: {}", clusters_text(rows.unpainted)));
    });
    for bsp in rows.table.bsps.iter().filter(|bsp| bsp.stale) {
        ui.label(egui::RichText::new(format!("BSP {}: the scenario's cluster data is stale; clusters take the nearest centroid's entry (as tool does).", bsp.bsp)).color(weak));
    }
    for note in &rows.table.notes {
        ui.label(egui::RichText::new(note).color(weak));
    }
    cx.tab.cards.palette = Some(rows);
}

/// The cluster the PVS is shown from, and how much it sees.
fn draw_pvs(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, level: &Level) {
    let camera = cx.camera_cluster();
    let source = &mut cx.tab.overlays.structure.pvs_source;
    ui.horizontal_wrapped(|ui| {
        ui.label("From");
        ui.radio_value(source, PvsSource::Camera, "Camera");
        ui.radio_value(source, PvsSource::Selection, "Selection");
        if ui.radio(matches!(source, PvsSource::Fixed(_)), "Cluster").clicked() && !matches!(source, PvsSource::Fixed(_)) {
            *source = PvsSource::Fixed(camera.unwrap_or(ClusterReference { bsp: 0, cluster: 0 }));
        }
        if let PvsSource::Fixed(cluster) = source {
            ui.add(egui::DragValue::new(&mut cluster.bsp).prefix("BSP ").range(0..=31));
            ui.add(egui::DragValue::new(&mut cluster.cluster).prefix("cluster ").range(0..=u16::MAX));
        }
    });
    let source = *source;
    let from = source.resolve(camera, cx.tab.editor.selection.subjects());
    let text = match from {
        None if source == PvsSource::Selection => "Select a cluster (click the structure) to start from.".to_owned(),
        None => "The camera is in no cluster.".to_owned(),
        Some(c) => match pvs_set(level, c) {
            Some(set) => format!("Cluster {}:{} sees {}.", c.bsp, c.cluster, clusters_text(set.len())),
            None => format!("Cluster {}:{}: the level stores no PVS for it.", c.bsp, c.cluster),
        },
    };
    ui.label(egui::RichText::new(text).color(subtle_dark()));
    if ui.add_enabled(from.is_some(), egui::Button::new("Color by PVS")).clicked() {
        cx.tab.picture.color = Some(DebugColor::Pvs);
    }
}

/// The tab's collision planes: a row each, and a button for one more.
fn draw_planes(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    ui.label(egui::RichText::new("Kept in this tab only: Sapien's prefs-file planes are not read.").color(subtle_dark()));
    let planes = &mut cx.tab.overlays.structure.planes;
    let mut remove = None;
    for (i, plane) in planes.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{}  ({:.2}, {:.2}, {:.2})", plane.name, plane.point[0], plane.point[1], plane.point[2]));
            if ui.small_button("Remove").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        planes.remove(i);
    }
    if let Some(camera) = cx.tab.flying().copied()
        && ui.button("Add plane ahead of the camera").clicked()
    {
        let f = camera.forward();
        let p = camera.position;
        let planes = &mut cx.tab.overlays.structure.planes;
        let name = format!("plane {}", planes.len() + 1);
        planes.push(CollisionPlane::level_at(name, [p.x + f[0] * 5.0, p.y + f[1] * 5.0, p.z + f[2] * 5.0]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_is_on_every_game() {
        assert_eq!(CARD.id, CARD_CLUSTERS);
        assert_eq!(CARD.id.0, "clusters", "the hierarchy names it so");
        assert!(CARD.games.contains(GameId::HaloCe) && CARD.games.contains(GameId::Halo4));
        assert!(CARD.needs_level && CARD.menu.is_some());
    }

    /// The view's cluster colors are linear light: half of it is egui's 188.
    #[test]
    fn a_swatch_is_encoded_as_egui_shows_it() {
        assert_eq!(swatch([255, 0, 0, 255]).to_array(), [255, 0, 0, 255]);
        assert_eq!(swatch([128, 128, 128, 255]).r(), 188);
    }
}
