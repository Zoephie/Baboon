//! Portals, clusters, structure collision and pathfinding.

use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_debug_structure::{
    DebugColor, PathfindingDraw, cluster_colors, collision_out, markers_out, pathfinding_out, planes_out, portals_out, pvs_out, unpainted_out,
};
pub(super) use blam_sim::physics::collision_bsp::CollisionPlane;
use blam_sim::scenario::scenario_pathfinding_view::read_level_pathfinding;
use blam_sim::scenario::scenario_pvs::PvsSource;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
pub(super) use blam_sim::structures::structure_cluster_palettes::{ClusterPaletteKind, ClusterPaletteTable};
use blam_tags::game::{GameId, GameSet};

use super::{BuildFn, CARD_CLUSTERS, OverlayCx, OverlayDataCx, OverlayKey, OverlayKind, OverlayOut, OverlayTab};

/// The structure overlays' settings, per tab.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureSettings {
    /// Sapien's "Portal transparency" slider, 0–10 (D20008 control 1052):
    /// the opacity of the portals' fill fan; 0 draws outlines only.
    pub portal_transparency: u8,
    /// The palette the card lists and the unpainted boxes test (`None`:
    /// the game's first).
    pub palette: Option<ClusterPaletteKind>,
    /// Where the PVS debug takes its cluster from.
    pub pvs_source: PvsSource,
    /// Baboon's collision planes for this tab.
    pub planes: Vec<CollisionPlane>,
}

impl Default for StructureSettings {
    fn default() -> Self {
        StructureSettings { portal_transparency: 3, palette: None, pvs_source: PvsSource::Camera, planes: Vec::new() }
    }
}

impl StructureSettings {
    /// The palette in use for `game`.
    pub fn palette_for(&self, game: GameId) -> Option<ClusterPaletteKind> {
        self.palette.filter(|k| ClusterPaletteKind::of_game(game).contains(k)).or_else(|| ClusterPaletteKind::of_game(game).first().copied())
    }
}

pub const PORTALS: OverlayKey = OverlayKey("portals");
pub const UNPAINTED_CLUSTERS: OverlayKey = OverlayKey("unpainted_clusters");
pub const PVS: OverlayKey = OverlayKey("pvs");
pub const STRUCTURE_MARKERS: OverlayKey = OverlayKey("structure_markers");
pub const STRUCTURE_COLLISION: OverlayKey = OverlayKey("structure_collision");
pub const COLLISION_PLANES: OverlayKey = OverlayKey("collision_planes");
pub const PATHFINDING: OverlayKey = OverlayKey("pathfinding");

const fn structure_kind(key: OverlayKey, label: &'static str, games: GameSet, build: BuildFn) -> OverlayKind {
    OverlayKind { key, label, card: CARD_CLUSTERS, games, default_on: false, dynamic: false, build }
}

pub const KINDS: &[OverlayKind] = &[
    // Halo CE's D20008 and every later Sapien's 20008 "Render planes".
    structure_kind(PORTALS, "Portal planes", GameSet::ALL, build_portals),
    // D20008 "Render non painted clusters": here their boxes, for the chosen palette.
    structure_kind(UNPAINTED_CLUSTERS, "Unpainted clusters", GameSet::ALL, build_unpainted),
    // `pvs!` (H2 on).
    OverlayKind { dynamic: true, ..structure_kind(PVS, "PVS from a cluster", GameSet::H2_ON, build_pvs) },
    structure_kind(STRUCTURE_MARKERS, "Structure markers", GameSet::ALL, build_markers),
    structure_kind(STRUCTURE_COLLISION, "Collision geometry", GameSet::ALL, build_collision),
    // `colp` (H2 on).
    structure_kind(COLLISION_PLANES, "Collision planes", GameSet::H2_ON, build_planes),
    // `pth!` (H2 on; Halo CE's pathfinding surfaces are opaque bytes).
    structure_kind(PATHFINDING, "Pathfinding", GameSet::H2_ON, build_pathfinding),
];

pub(super) struct PathfindingData {
    draw: Arc<PathfindingDraw>,
    note: Option<String>,
}

pub fn pathfinding(tab: &OverlayTab) -> Option<Arc<PathfindingDraw>> {
    Some(tab.reads.pathfinding.data.as_ref()?.draw.clone())
}

pub fn pathfinding_note(tab: &OverlayTab) -> Option<&str> {
    tab.reads.pathfinding.note.as_deref().or_else(|| tab.reads.pathfinding.data.as_ref()?.note.as_deref())
}

pub fn palette_table(tab: &OverlayTab) -> Option<&Arc<ClusterPaletteTable>> {
    tab.reads.palettes.data.as_ref()
}

pub(super) fn service(tab: &mut OverlayTab, data: &OverlayDataCx<'_>) {
    tab.reads.palettes.service(data, |shown, _| Ok(ClusterPaletteTable::of(&shown.level)));
    if tab.is_on(PATHFINDING) {
        tab.reads.pathfinding.service(data, |shown, tags| {
            let level = read_level_pathfinding(tags, &shown.level.scenario.path).map_err(|error| LoadError::Failed(format!("{error:?}")))?;
            let note = (!level.missing.is_empty()).then(|| level.missing.iter().map(|(path, why)| format!("{path}: {why}")).collect::<Vec<_>>().join("; "));
            let draw = Arc::new(PathfindingDraw::from_level(&level));
            Ok(PathfindingData { draw, note })
        });
    }
    if tab.is_on(STRUCTURE_COLLISION) {
        tab.reads.collision.service(data, |shown, _| Ok(collision_out(&shown.level)));
    }
}

pub(super) fn pvs_from(tab: &OverlayTab, cx: &OverlayCx<'_>) -> Option<ClusterReference> {
    let camera = cx.shown.level.cluster_at(cx.view.position);
    tab.structure.pvs_source.resolve(camera, cx.selection.subjects())
}

pub(super) fn colors(table: &ClusterPaletteTable, cx: &OverlayCx<'_>, color: DebugColor, from: Option<ClusterReference>) -> Option<Arc<[[u8; 4]]>> {
    cluster_colors(&cx.shown.level, cx.world, color, table, from)
}

fn build_portals(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    *out = portals_out(&cx.shown.level, tab.structure.portal_transparency);
}

fn build_unpainted(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    if let (Some(kind), Some(table)) = (tab.structure.palette_for(cx.game), palette_table(tab)) {
        *out = unpainted_out(&cx.shown.level, cx.world, table, kind);
    }
}

fn build_pvs(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    if let Some(from) = pvs_from(tab, cx) {
        *out = pvs_out(&cx.shown.level, cx.world, from);
    }
}

fn build_markers(_: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    *out = markers_out(&cx.shown.level);
}

fn build_collision(tab: &OverlayTab, _: &OverlayCx<'_>, out: &mut OverlayOut) {
    if let Some(collision) = &tab.reads.collision.data {
        *out = (**collision).clone();
    }
}

fn build_planes(tab: &OverlayTab, _: &OverlayCx<'_>, out: &mut OverlayOut) {
    *out = planes_out(&tab.structure.planes);
}

fn build_pathfinding(tab: &OverlayTab, _: &OverlayCx<'_>, out: &mut OverlayOut) {
    if let Some(data) = &tab.reads.pathfinding.data {
        *out = pathfinding_out(&data.draw);
    }
}
