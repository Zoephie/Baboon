//! Structure debug (P2-C, plan §1.5 "Structure" and §1.1 C14): what
//! Sapien's cluster tools and structure debug views draw, for the scenario
//! view. View only; the cluster paint edits are P4-B's.
//!
//! - **Cluster palette colourings** ([`ClusterPaletteTable`],
//!   `colouring_scene`): each cluster's entry in one of the game's
//!   cluster palettes (`DebugColour::Palette`), read by field name:
//!   - Halo CE and Halo 2 from each active BSP's sbsp `clusters` block (the
//!     indices are into the sbsp's own palettes; Halo 2's atmospheric fog
//!     into the scenario's `atmospheric fog palette`);
//!   - Halo 3 on from the scenario's `scenario cluster data` (merged and
//!     rebased by the engine's scenario reader, `ScenarioModel::
//!     cluster_data`), each cluster's element picked as tool picks it
//!     (`cluster_palettes_build`: by index, or by nearest centroid when the
//!     data is stale).
//!
//!   The colouring is the plain cluster colouring drawn over a copy of the
//!   scene whose structure instances carry their entry's key in place of
//!   their cluster (`PALETTE_KEY_BSP`), so clusters with one entry share
//!   one colour; an unpainted (NONE) cluster is drawn grey, the cluster
//!   shader's colour for "no cluster".
//! - **PVS from a cluster** (Sapien's `pvs!`, `halo3.md` §6: "marks the
//!   clusters visible from the chosen cluster through the zone set's PVS
//!   bits"): `pvs_set` is the engine's stored row
//!   (`PortalGraph::pvs_row`: Halo CE / Halo 2 the BSP's `cluster data`,
//!   Halo 3 on the zone set's rows). Drawn as boxes (the overlay) and as
//!   the `DebugColour::Pvs` colouring.
//! - **Overlay kinds** ([`KINDS`], P2-A's contract: their toggles are the
//!   tab's `OverlayState`, on the Clusters card and in the View menu):
//!   portal planes (outline, with Sapien's 0–10 "Portal transparency" as a
//!   fan of lines at that opacity), unpainted clusters (their boxes, for
//!   the chosen palette), the PVS set, structure markers (cross and facing,
//!   names as labels), the collision geometry (every collision edge of the
//!   active BSPs), collision planes (Baboon's own per-tab store, below) and
//!   pathfinding ([`PathfindingDraw`], from P2-F's reader; Halo 4's Havok
//!   navmesh is not decoded, [U]).
//! - **Collision planes**: Sapien keeps them in a prefs file
//!   (`map_editor_collision_planes`, format [U], plan §5). Baboon keeps its
//!   own per tab ([`CollisionPlane`] in [`StructureSettings`]); they are
//!   not written to the tag or to disk.
//! - **Reads that need the kit's tags** (the Halo CE / Halo 2 sbsps for the
//!   palettes, every BSP for pathfinding) run once per level from the
//!   panel ([`prime`]).
//!
//! Everything a card or the panel keeps per tab is in egui memory by the
//! tab's key (`host::state::with_tab_state`), each cache keyed by the level
//! it was made for.
//!
//! The palette table, PVS set, cluster lookup and collision planes are
//! blam-sim's; the colourings and line builders are blam-render's
//! (`render::render_debug_structure`); here are the kinds, settings and caches.


use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use blam_render::main::main_game::LoadedLevel;
use blam_render::render::render_debug_commands::OverlayOut;
use blam_render::render::render_debug_structure::{
    DebugColour, PathfindingDraw, collision_out, colouring_for, markers_out, pathfinding_out, planes_out, portals_out, pvs_out, shader_cluster_colour, unpainted_out,
};
use blam_render::render::render_scene::Scene;
use blam_sim::physics::collision_bsp::CollisionPlane;
use blam_sim::scenario::scenario_pathfinding_view::read_level_pathfinding;
use blam_sim::scenario::scenario_pvs::PvsSource;
use blam_sim::structures::structure_cluster_palettes::{ClusterPaletteKind, ClusterPaletteTable};
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::structures::structures::cluster_at;
use blam_sim::tag_files::BackendTags;
use blam_tags::game::GameId;
use eframe::egui;

use super::{BuildFn, CARD_CLUSTERS, OverlayCx, OverlayKey, OverlayKind, with_overlay_state};
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use blam_sim::structures::structure_cluster_palettes::ClusterPaletteKind;
use blam_render::render::render_debug_structure::DebugColour;
use crate::app::model_preview::next::level::load::LoadedLevel;
use blam_render::render::render_scene::Scene;
use blam_sim::math::real_math::cross;


/// [`shader_cluster_colour`] as an egui colour (sRGB encoded).
pub fn swatch(key: Option<(u8, u16)>) -> egui::Color32 {
    let [r, g, b] = shader_cluster_colour(key);
    egui::Color32::from(egui::Rgba::from_rgb(r, g, b))
}

// ---------------------------------------------------------------------------
// Pathfinding (P2-F's reader; the lines are `blam_render::render::render_debug_structure::PathfindingDraw`)

/// The tab's pathfinding data and the level it was read for (`draw` is
/// `None` after a read that failed: not tried again for that level).
#[derive(Debug, Clone, Default)]
struct PathfindingSlot {
    level: Option<u64>,
    draw: Option<Arc<PathfindingDraw>>,
    note: Option<String>,
}

/// The tab's pathfinding data for `level`, if read.
pub fn pathfinding(ctx: &egui::Context, tab_key: &str, level: u64) -> Option<Arc<PathfindingDraw>> {
    with_tab_state::<PathfindingSlot, _>(ctx, tab_key, |slot| slot.draw.clone().filter(|_| slot.level == Some(level)))
}

/// Why the tab's pathfinding read for `level` gave nothing, if it failed.
pub fn pathfinding_note(ctx: &egui::Context, tab_key: &str, level: u64) -> Option<String> {
    with_tab_state::<PathfindingSlot, _>(ctx, tab_key, |slot| slot.note.clone().filter(|_| slot.level == Some(level)))
}

/// Whether the pathfinding overlay is on and `level`'s data not yet read.
pub fn pathfinding_wanted(ctx: &egui::Context, tab_key: &str, level: u64) -> bool {
    let on = super::kind(PATHFINDING.0).is_some_and(|k| with_overlay_state(ctx, tab_key, |s| s.is_on(k)));
    on && with_tab_state::<PathfindingSlot, _>(ctx, tab_key, |slot| slot.level != Some(level))
}

/// Read `loaded`'s pathfinding through `provider` (every BSP tag, or Halo
/// 4's pfnd tag) and keep it for the tab.
pub fn load_pathfinding(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: &BackendTags) {
    let slot = match read_level_pathfinding(provider, &loaded.level.scenario.path) {
        Ok(level) => {
            let note = (!level.missing.is_empty()).then(|| level.missing.iter().map(|(path, why)| format!("{path}: {why}")).collect::<Vec<_>>().join("; "));
            PathfindingSlot { level: Some(loaded.id), draw: Some(Arc::new(PathfindingDraw::from_level(&level))), note }
        }
        Err(error) => PathfindingSlot { level: Some(loaded.id), draw: None, note: Some(format!("{error:?}")) },
    };
    with_tab_state::<PathfindingSlot, _>(ctx, tab_key, |s| *s = slot);
}

/// What the panel runs before the cards and the overlay each frame: the
/// reads that need the kit's tags, each once per level: the Halo CE /
/// Halo 2 palette table (their sbsps) and, while its overlay is on, the
/// pathfinding. `provider` is made only when one of them is due.
pub fn prime(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: impl FnOnce() -> Option<BackendTags>) {
    let game = loaded.level.scenario.game;
    let palettes_due = matches!(game, GameId::HaloCe | GameId::Halo2)
        && with_tab_state::<PaletteTableCache, _>(ctx, tab_key, |c| c.level != Some(loaded.id) || c.table.as_ref().is_none_or(|t| !t.with_provider));
    let path_due = pathfinding_wanted(ctx, tab_key, loaded.id);
    if !palettes_due && !path_due {
        return;
    }
    let Some(provider) = provider() else { return };
    if palettes_due {
        palette_table(ctx, tab_key, loaded, Some(&provider));
    }
    if path_due {
        load_pathfinding(ctx, tab_key, loaded, &provider);
    }
}

// ---------------------------------------------------------------------------
// Settings (beyond the on/off toggles, which are P2-A's `OverlayState`)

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

/// The tab's settings (a copy).
pub fn settings(ctx: &egui::Context, tab_key: &str) -> StructureSettings {
    with_tab_state::<StructureSettings, _>(ctx, tab_key, |s| s.clone())
}

/// Change the tab's settings. `f` runs inside egui's memory lock.
pub fn with_settings<R>(ctx: &egui::Context, tab_key: &str, f: impl FnOnce(&mut StructureSettings) -> R) -> R {
    with_tab_state::<StructureSettings, _>(ctx, tab_key, f)
}


// ---------------------------------------------------------------------------
// The kinds (P2-A's contract, notes-p2-a.md §1)

pub const PORTALS: OverlayKey = OverlayKey("portals");
pub const UNPAINTED_CLUSTERS: OverlayKey = OverlayKey("unpainted_clusters");
pub const PVS: OverlayKey = OverlayKey("pvs");
pub const STRUCTURE_MARKERS: OverlayKey = OverlayKey("structure_markers");
pub const STRUCTURE_COLLISION: OverlayKey = OverlayKey("structure_collision");
pub const COLLISION_PLANES: OverlayKey = OverlayKey("collision_planes");
pub const PATHFINDING: OverlayKey = OverlayKey("pathfinding");

/// Every kind reads this module's settings or a per-level read the
/// shared cache does not key on, so each is `dynamic` (P2-A's cache keys
/// on the selection and the hover: the collision edges, six figures on a
/// large level, must not rebuild on a hover); the costly ones keep their
/// own cache ([`cached`]) keyed on what they read.
const fn structure_kind(key: OverlayKey, label: &'static str, games: GameSet, build: BuildFn) -> OverlayKind {
    OverlayKind { key, label, card: CARD_CLUSTERS, games, default_on: false, dynamic: true, build }
}

pub const KINDS: &[OverlayKind] = &[
    // Halo CE's D20008 and every later Sapien's 20008 "Render planes".
    structure_kind(PORTALS, "Portal planes", GameSet::ALL, build_portals),
    // D20008 "Render non painted clusters": here their boxes, for the chosen palette.
    structure_kind(UNPAINTED_CLUSTERS, "Unpainted clusters", GameSet::ALL, build_unpainted),
    // `pvs!` (H2 on).
    structure_kind(PVS, "PVS from a cluster", GameSet::H2_ON, build_pvs),
    structure_kind(STRUCTURE_MARKERS, "Structure markers", GameSet::ALL, build_markers),
    structure_kind(STRUCTURE_COLLISION, "Collision geometry", GameSet::ALL, build_collision),
    // `colp` (H2 on).
    structure_kind(COLLISION_PLANES, "Collision planes", GameSet::H2_ON, build_planes),
    // `pth!` (H2 on; Halo CE's pathfinding surfaces are opaque bytes).
    structure_kind(PATHFINDING, "Pathfinding", GameSet::H2_ON, build_pathfinding),
];

/// The kinds' own built output, per tab: by kind, the stamp it was built
/// for and the output.
#[derive(Clone, Default)]
struct KindCache {
    /// Each kind's stamp, the allocations whose addresses the stamp hashes
    /// (held so no other can take them: `lights::Pinned`), and its output.
    built: HashMap<&'static str, (u64, Vec<super::lights::Pinned>, Arc<OverlayOut>)>,
}

/// `key`'s output for `stamp`, built by `make` when the stamp changed;
/// `pins`, the allocations whose addresses the stamp hashes, are held with
/// it.
fn cached(cx: &OverlayCx<'_>, key: OverlayKey, stamp: u64, pins: Vec<super::lights::Pinned>, make: impl FnOnce() -> OverlayOut) -> Arc<OverlayOut> {
    let held = with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, |c| c.built.get(key.0).filter(|(s, _, _)| *s == stamp).map(|(_, _, out)| Arc::clone(out)));
    if let Some(out) = held {
        return out;
    }
    let out = Arc::new(make());
    let stored = Arc::clone(&out);
    with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, move |c| {
        c.built.insert(key.0, (stamp, pins, stored));
    });
    out
}

fn stamp_of(level: u64, f: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    level.hash(&mut h);
    f(&mut h);
    h.finish()
}

fn build_portals(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let transparency = settings(cx.ctx, cx.tab_key).portal_transparency;
    let built = cached(cx, PORTALS, stamp_of(cx.loaded.id, |h| transparency.hash(h)), Vec::new(), || portals_out(&cx.loaded.level, transparency));
    out.extend((*built).clone());
}

fn build_unpainted(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(kind) = settings(cx.ctx, cx.tab_key).palette_for(cx.game) else { return };
    let table = palette_table(cx.ctx, cx.tab_key, cx.loaded, None);
    let stamp = stamp_of(cx.loaded.id, |h| {
        kind.hash(h);
        (Arc::as_ptr(&table) as usize).hash(h);
    });
    let built = cached(cx, UNPAINTED_CLUSTERS, stamp, vec![super::lights::Pinned::of(&table)], || unpainted_out(&cx.loaded.level, &cx.loaded.scene.scene, &table, kind));
    out.extend((*built).clone());
}

fn build_pvs(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let source = settings(cx.ctx, cx.tab_key).pvs_source;
    let camera = cluster_at(&cx.loaded.level, cx.view.position);
    let Some(from) = source.resolve(camera, cx.selection.subjects()) else { return };
    let built = cached(cx, PVS, stamp_of(cx.loaded.id, |h| from.hash(h)), Vec::new(), || pvs_out(&cx.loaded.level, &cx.loaded.scene.scene, from));
    out.extend((*built).clone());
}

fn build_markers(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let built = cached(cx, STRUCTURE_MARKERS, stamp_of(cx.loaded.id, |_| {}), Vec::new(), || markers_out(&cx.loaded.level));
    out.extend((*built).clone());
}

fn build_collision(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let built = cached(cx, STRUCTURE_COLLISION, stamp_of(cx.loaded.id, |_| {}), Vec::new(), || collision_out(&cx.loaded.level));
    out.extend((*built).clone());
}

fn build_planes(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    out.extend(planes_out(&settings(cx.ctx, cx.tab_key).planes));
}

fn build_pathfinding(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(draw) = pathfinding(cx.ctx, cx.tab_key, cx.loaded.id) else { return };
    let built = cached(cx, PATHFINDING, stamp_of(cx.loaded.id, |h| (Arc::as_ptr(&draw) as usize).hash(h)), vec![super::lights::Pinned::of(&draw)], || pathfinding_out(&draw));
    out.extend((*built).clone());
}

// ---------------------------------------------------------------------------
// Per-tab caches (the panel and the card)

/// The palette table of the level shown.
#[derive(Clone, Default)]
struct PaletteTableCache {
    level: Option<u64>,
    table: Option<Arc<ClusterPaletteTable>>,
}

/// The palette table of `loaded`, read once per level (again when a
/// provider comes for a table read without one). [`prime`] calls it with
/// the kit's provider; cards and kinds call it with `None`.
pub fn palette_table(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: Option<&BackendTags>) -> Arc<ClusterPaletteTable> {
    let held = with_tab_state::<PaletteTableCache, _>(ctx, tab_key, |c| c.table.clone().filter(|_| c.level == Some(loaded.id)));
    if let Some(table) = held
        && (table.with_provider || provider.is_none())
    {
        return table;
    }
    let table = Arc::new(ClusterPaletteTable::read(&loaded.level, provider));
    with_tab_state::<PaletteTableCache, _>(ctx, tab_key, |c| *c = PaletteTableCache { level: Some(loaded.id), table: Some(Arc::clone(&table)) });
    table
}

/// What the colouring scene was made for.
#[derive(Clone, PartialEq)]
struct ColouringKey {
    level: u64,
    colour: DebugColour,
    pvs_from: Option<ClusterReference>,
    /// The palette table, held (`lights::Pinned`).
    table: super::lights::Pinned,
}

#[derive(Clone, Default)]
struct ColouringCache {
    key: Option<ColouringKey>,
    scene: Option<Arc<Scene>>,
}

/// The scene the viewport draws for `colour` when it remaps clusters
/// (`DebugColour::remaps_clusters`), made once per level, colouring and
/// PVS cluster; `camera` is the eye's position (the PVS debug's camera
/// cluster). `None` for every other colouring (the level's own scene
/// draws), and for the PVS colouring with no cluster to start from.
pub fn colouring_scene_for(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, colour: DebugColour, camera: [f32; 3], selection: &Selection) -> Option<Arc<Scene>> {
    if !colour.remaps_clusters() {
        return None;
    }
    let table = palette_table(ctx, tab_key, loaded, None);
    let pvs_from = match colour {
        DebugColour::Pvs => Some(settings(ctx, tab_key).pvs_source.resolve(cluster_at(&loaded.level, camera), selection.subjects())?),
        _ => None,
    };
    let key = ColouringKey { level: loaded.id, colour, pvs_from, table: super::lights::Pinned::of(&table) };
    if let Some(scene) = with_tab_state::<ColouringCache, _>(ctx, tab_key, |c| c.scene.clone().filter(|_| c.key.as_ref() == Some(&key))) {
        return Some(scene);
    }
    let made = Arc::new(colouring_for(&loaded.level, &loaded.scene.scene, colour, &table, pvs_from)?);
    with_tab_state::<ColouringCache, _>(ctx, tab_key, |c| *c = ColouringCache { key: Some(key), scene: Some(Arc::clone(&made)) });
    Some(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use blam_render::render::render_debug_structure::{PALETTE_KEY_BSP, cluster_boxes, colouring_scene, palette_key, pvs_key};
    use blam_sim::scenario::scenario_pvs::pvs_set;
    use blam_sim::scenario::scenario_zone_state::Level;

    #[test]
    fn kinds_are_unique_on_the_clusters_card_and_cost_no_rebuild_on_hover() {
        let keys: HashSet<&str> = KINDS.iter().map(|k| k.key.0).collect();
        assert_eq!(keys.len(), KINDS.len());
        assert!(KINDS.iter().all(|k| k.card == CARD_CLUSTERS && !k.default_on && k.dynamic));
        // Halo CE has no PVS debug, collision planes or pathfinding node.
        let ce: Vec<&str> = KINDS.iter().filter(|k| k.games.contains(GameId::HaloCe)).map(|k| k.key.0).collect();
        assert!(ce.contains(&"portals") && !ce.contains(&"pvs") && !ce.contains(&"pathfinding"));
        let s = StructureSettings::default();
        assert_eq!(s.palette_for(GameId::HaloCe), Some(ClusterPaletteKind::Fog));
        let chosen = StructureSettings { palette: Some(ClusterPaletteKind::Fog), ..Default::default() };
        assert_eq!(chosen.palette_for(GameId::Halo4), Some(ClusterPaletteKind::Acoustics), "a palette the game lacks falls back");
    }

    /// The gate levels: the palette table and the PVS from the engine's
    /// stored bits, against the stored data read independently.
    mod kits {
        use super::*;
        use blam_render::main::main_game::{LevelRequest, load_level};

        fn load(game: GameId, var: &str, scenario: &str) -> Option<(Arc<LoadedLevel>, std::path::PathBuf)> {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return None;
            }
            let request = LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            Some((load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}")), tags))
        }

        /// `from`'s row read straight from the stored words (Halo CE / Halo 2
        /// the BSP's `cluster data` rows, Halo 3 on the zone set's), doors
        /// open, not through `pvs_test`.
        fn stored_row(level: &Level, from: ClusterReference) -> Option<Vec<ClusterReference>> {
            let graph = &level.portals;
            let mut out = Vec::new();
            if let Some(rows) = &graph.zone_set_pvs {
                let fi = rows.bsps.iter().position(|&b| b == from.bsp)?;
                for (ti, &bsp) in rows.bsps.iter().enumerate() {
                    let words = rows.open.get(fi)?.get(usize::from(from.cluster))?.get(ti)?;
                    let count = graph.bsp(bsp).map_or(0, |b| b.clusters.len());
                    for c in 0..count {
                        if words.get(c / 32).is_some_and(|w| w >> (c % 32) & 1 == 1) {
                            out.push(ClusterReference { bsp, cluster: c as u16 });
                        }
                    }
                }
            } else {
                let b = graph.bsp(from.bsp)?;
                let pvs = b.pvs.as_ref()?;
                let words = pvs.cluster_count.div_ceil(32);
                let base = usize::from(from.cluster) * words;
                for c in 0..pvs.cluster_count {
                    if pvs.rows.get(base + c / 32).is_some_and(|w| w >> (c % 32) & 1 == 1) {
                        out.push(ClusterReference { bsp: from.bsp, cluster: c as u16 });
                    }
                }
            }
            Some(out)
        }

        fn gate(game: GameId, var: &str, scenario: &str) {
            let Some((loaded, tags)) = load(game, var, scenario) else { return };
            let level = &loaded.level;

            // Palettes: with the kit's provider (Halo CE / Halo 2 read their
            // sbsps), one row per cluster of each active BSP.
            let mut provider = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
            let table = ClusterPaletteTable::read(level, Some(&mut provider as &BackendTags));
            assert!(table.notes.is_empty(), "{scenario}: {:?}", table.notes);
            for b in &level.bsps {
                let rows = table.bsps.iter().find(|r| r.bsp == b.index).expect("a row set per active BSP");
                assert_eq!(rows.clusters.len(), b.structure.clusters.len(), "{scenario}: BSP {} rows", b.index);
            }
            for &kind in ClusterPaletteKind::of_game(game) {
                let counts = table.counts(kind);
                println!("{scenario}: {} entries used {:?}, {} unpainted", kind.label(), counts.entries, counts.unpainted);
            }
            // The engine model's weather agrees with the sbsp read (Halo CE /
            // Halo 2: the same field, read two ways).
            if matches!(game, GameId::HaloCe | GameId::Halo2) {
                for b in &level.bsps {
                    for (c, info) in b.structure.clusters.iter().enumerate() {
                        let read = table.entry(ClusterReference { bsp: b.index, cluster: c as u16 }, ClusterPaletteKind::Weather);
                        assert_eq!(read, info.weather.and_then(|w| u32::try_from(w).ok()), "{scenario}: cluster {c} weather");
                        if game == GameId::Halo2 {
                            let fog = table.entry(ClusterReference { bsp: b.index, cluster: c as u16 }, ClusterPaletteKind::AtmosphericFog);
                            assert_eq!(fog, info.atmosphere.and_then(|a| u32::try_from(a).ok()), "{scenario}: cluster {c} atmospheric fog");
                        }
                    }
                }
            }
            // The colouring on the real scene: two structure instances share
            // a colour exactly when their clusters share the entry.
            if let Some(&kind) = ClusterPaletteKind::of_game(game).iter().find(|&&k| table.counts(k).entries.len() >= 2) {
                let s = colouring_scene(&loaded.scene.scene, |c| palette_key(&table, kind, c));
                let mut by_entry: HashMap<Option<u32>, Option<(u8, u16)>> = HashMap::new();
                for (orig, new) in loaded.scene.scene.instances.iter().zip(&s.instances) {
                    let (Some((bsp, cluster)), true) = (orig.cluster, orig.tags.intersects(STRUCTURE_TAGS)) else { continue };
                    let entry = table.entry(ClusterReference { bsp, cluster }, kind);
                    let key = *by_entry.entry(entry).or_insert(new.cluster);
                    assert_eq!(key, new.cluster, "{scenario}: one entry, one key");
                }
                let keys: HashSet<_> = by_entry.values().collect();
                assert_eq!(keys.len(), by_entry.len(), "{scenario}: control: different entries differ");
                println!("{scenario}: {} colouring has {} keys", kind.label(), keys.len());
            }

            // PVS: the set equals the stored bits; another cluster's differs.
            let clusters: Vec<ClusterReference> = level
                .portals
                .bsps
                .iter()
                .flat_map(|b| (0..b.clusters.len() as u16).map(move |c| ClusterReference { bsp: b.index, cluster: c }))
                .collect();
            let Some(&first) = clusters.first() else { panic!("{scenario}: no clusters") };
            let Some(set) = pvs_set(level, first) else {
                println!("{scenario}: no stored PVS");
                return;
            };
            assert_eq!(Some(set.clone()), stored_row(level, first), "{scenario}: PVS from {first:?}");
            let other = clusters.iter().copied().find(|&c| pvs_set(level, c).is_some_and(|s| s != set));
            let other = other.unwrap_or_else(|| panic!("{scenario}: control: every cluster's PVS row is the same"));
            assert_eq!(pvs_set(level, other), stored_row(level, other), "{scenario}: PVS from {other:?}");
            println!("{scenario}: PVS from {first:?} holds {} clusters; from {other:?} {}", set.len(), pvs_set(level, other).map_or(0, |s| s.len()));

            // The lines per kind: every collision edge once, every portal's
            // outline (and its fan with the transparency up), every marker.
            let edges: usize = level.collision.bsps.iter().map(|b| b.structure.edges.len()).sum();
            let outline: usize = level.portals.bsps.iter().flat_map(|b| &b.portals).map(|p| p.vertices.len()).sum();
            let fans: usize = level.portals.bsps.iter().flat_map(|b| &b.portals).filter(|p| p.vertices.len() >= 3).map(|p| p.vertices.len()).sum();
            let markers: usize = level.bsps.iter().map(|b| b.structure.markers.len()).sum();
            assert_eq!(collision_out(level).lines.len(), edges, "{scenario}: one line per collision edge");
            assert_eq!(portals_out(level, 0).lines.len(), outline, "{scenario}: transparency 0 draws outlines only");
            assert_eq!(portals_out(level, 10).lines.len(), outline + fans, "{scenario}: the fan at full transparency");
            assert_eq!(markers_out(level).labels.len(), markers);
            let pvs = pvs_out(level, &loaded.scene.scene, first);
            assert!(!pvs.lines.is_empty(), "{scenario}: the chosen cluster has a box");
            println!("{scenario}: {edges} collision edges, {outline} portal edges, {markers} structure markers, PVS overlay {} lines", pvs.lines.len());

            // Through P2-A's frame entry: each kind on alone draws, and all
            // off draws nothing (the control).
            use blam_render::render::render_picking_placements::PlacementIndex;
            use crate::app::model_preview::next::overlay::{OverlayState, build};
            let ctx = egui::Context::default();
            let index = PlacementIndex::build(level, &loaded.scene);
            let selection = Selection::new();
            let hidden = std::collections::BTreeSet::new();
            let mut camera = loaded.start_camera();
            if let Some(b) = cluster_boxes(level, &loaded.scene.scene).get(&first) {
                let c = b.center();
                camera.position = blam_tags::math::RealPoint3d { x: c[0], y: c[1], z: c[2] };
            }
            let view = camera.view([640, 360]);
            let run = |state: &OverlayState| {
                let cx = OverlayCx {
                    ctx: &ctx,
                    tab_key: "structure-test",
                    game,
                    loaded: &loaded,
                    document: None,
                    index: &index,
                    selection: &selection,
                    hover: None,
                    hidden_nodes: &hidden,
                    state,
                    view: &view,
                    pointer: None,
                    subjects: None,
                };
                build(&cx)
            };
            for k in KINDS.iter().filter(|k| k.games.contains(game)) {
                let out = run(&OverlayState::only(&[k.key]));
                println!("{scenario}: kind {} draws {} lines, {} labels", k.key.0, out.lines.len(), out.labels.len());
            }
            assert_eq!(run(&OverlayState::only(&[STRUCTURE_COLLISION])).lines.len(), edges);
            assert!(run(&OverlayState::only(&[])).lines.is_empty(), "control: every kind off draws nothing");

            // Pathfinding (H2 to Reach): P2-F's reader, drawn.
            if matches!(game, GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach) {
                let provider = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
                let read = read_level_pathfinding(&provider, &level.scenario.path).expect("the pathfinding reads");
                let draw = PathfindingDraw::from_level(&read);
                println!("{scenario}: pathfinding {} sectors ({} broken), {} ledge/threshold links, missing {:?}", draw.sectors.len(), draw.broken, draw.special_links.len(), read.missing);
                // A level with AI has sectors; one without (guardian, P2-F's
                // `a_level_without_ai_reads_no_pathfinding`) reads none.
                let has_ai = !blam_sim::scenario::scenario_ai_shapes::read_ai_shapes_merged(&provider, &level.scenario.path).expect("the AI shapes read").is_empty();
                assert_eq!(!draw.sectors.is_empty(), has_ai, "{scenario}: pathfinding sectors exactly when the level has AI");
                assert_eq!(!pathfinding_out(&draw).lines.is_empty(), has_ai);
            }
        }

        #[test]
        fn a10_structure_debug() {
            gate(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a10\\a10");
        }

        #[test]
        fn high_charity_structure_debug() {
            gate(GameId::Halo2, "BLAM_TEST_H2EK", "scenarios\\solo\\07a_highcharity\\07a_highcharity");
        }

        #[test]
        fn guardian_structure_debug() {
            gate(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\guardian\\guardian");
        }

        #[test]
        fn m60_structure_debug() {
            gate(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\solo\\m60\\m60");
        }
    }
}
