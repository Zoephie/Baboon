//! Structure debug (P2-C, plan §1.5 "Structure" and §1.1 C14): what
//! Sapien's cluster tools and structure debug views draw, for the scenario
//! view. View only; the cluster paint edits are P4-B's.
//!
//! - **Cluster palette colourings** ([`ClusterPaletteTable`],
//!   [`colouring_scene`]): each cluster's entry in one of the game's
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
//!   their cluster ([`PALETTE_KEY_BSP`]), so clusters with one entry share
//!   one colour; an unpainted (NONE) cluster is drawn grey, the cluster
//!   shader's colour for "no cluster".
//! - **PVS from a cluster** (Sapien's `pvs!`, `halo3.md` §6: "marks the
//!   clusters visible from the chosen cluster through the zone set's PVS
//!   bits"): [`pvs_set`] is the engine's stored row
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

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use blam_sim::physics::collisions::LeafLocator as _;
use blam_sim::scenario::scenario::ScenarioClusterData;
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_pathfinding_view::{LevelPathfinding, read_level_pathfinding};
use blam_sim::scenario::scenario_zone_state::{Level, LoadedBsp};
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::structures::structure_cluster_palettes::{ClusterBounds, ClusterDataSource, cluster_palettes_build};
use blam_sim::tag_files::TagProvider;
use blam_tags::TagStruct;
use blam_tags::game::GameId;
use eframe::egui;

use super::{BuildFn, CARD_CLUSTERS, LabelRole, MARKER_HALF, OverlayCx, OverlayKey, OverlayKind, OverlayOut, glyph_arrow, with_overlay_state};
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::editor::subjects::SubjectRef;
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::debug_frame::{ClusterPaletteKind, DebugColour};
use crate::app::model_preview::next::level::load::LoadedLevel;
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::{DrawableTags, MaterialEntry, Scene};

// ---------------------------------------------------------------------------
// Cluster palettes

/// The palettes a row holds, one slot per [`ClusterPaletteKind`].
pub const PALETTE_SLOTS: usize = ClusterPaletteKind::ALL.len();

/// One cluster's palette entries, by [`ClusterPaletteKind::slot`]; `None` is
/// NONE (unpainted) or a palette the game does not have.
pub type ClusterPaletteRow = [Option<u32>; PALETTE_SLOTS];

/// One active BSP's rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BspPaletteRows {
    pub bsp: BspIndex,
    /// Halo 3 on: the scenario's cluster data was stale for this BSP, so
    /// clusters took the element of the nearest centroid (tool's rule).
    pub stale: bool,
    /// Per cluster, in the BSP's order.
    pub clusters: Vec<ClusterPaletteRow>,
}

/// Every active cluster's palette entries, and the entries' names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClusterPaletteTable {
    pub game: Option<GameId>,
    pub bsps: Vec<BspPaletteRows>,
    /// Per palette slot: the entries' names, in palette order, where read
    /// (an entry past the list is shown by its index).
    pub names: [Vec<String>; PALETTE_SLOTS],
    /// What could not be read, for the card and the log.
    pub notes: Vec<String>,
    /// Whether the table was read with a tag provider (Halo CE and Halo 2
    /// need one for their sbsp palettes; without, only the engine model's
    /// weather is known).
    pub with_provider: bool,
}

/// How many clusters take each entry of one palette, and how many take
/// none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaletteCounts {
    pub entries: BTreeMap<u32, usize>,
    pub unpainted: usize,
}

impl ClusterPaletteTable {
    /// The entry of `kind` that cluster `c` takes.
    pub fn entry(&self, c: ClusterReference, kind: ClusterPaletteKind) -> Option<u32> {
        self.row(c).and_then(|row| row[kind.slot()])
    }

    /// Cluster `c`'s row.
    pub fn row(&self, c: ClusterReference) -> Option<&ClusterPaletteRow> {
        self.bsps.iter().find(|b| b.bsp == c.bsp)?.clusters.get(usize::from(c.cluster))
    }

    /// Every cluster and its row.
    pub fn clusters(&self) -> impl Iterator<Item = (ClusterReference, &ClusterPaletteRow)> + '_ {
        self.bsps
            .iter()
            .flat_map(|b| b.clusters.iter().enumerate().map(move |(c, row)| (ClusterReference { bsp: b.bsp, cluster: c as u16 }, row)))
    }

    /// How many clusters take each entry of `kind`.
    pub fn counts(&self, kind: ClusterPaletteKind) -> PaletteCounts {
        let mut out = PaletteCounts::default();
        for (_, row) in self.clusters() {
            match row[kind.slot()] {
                Some(e) => *out.entries.entry(e).or_default() += 1,
                None => out.unpainted += 1,
            }
        }
        out
    }

    /// The clusters that take no entry of `kind`.
    pub fn unpainted(&self, kind: ClusterPaletteKind) -> Vec<ClusterReference> {
        self.clusters().filter(|(_, row)| row[kind.slot()].is_none()).map(|(c, _)| c).collect()
    }

    /// Entry `index` of `kind` as the card names it.
    pub fn entry_name(&self, kind: ClusterPaletteKind, index: u32) -> String {
        match self.names[kind.slot()].get(index as usize).filter(|n| !n.is_empty()) {
            Some(name) => format!("{index}: {name}"),
            None => format!("{index}"),
        }
    }

    /// The table of `level`'s active BSPs. `provider` reads the Halo CE and
    /// Halo 2 sbsps (and Halo 2's scenario, for its atmospheric fog names);
    /// without one those games fall back to the engine model's per-cluster
    /// weather. Halo 3 on read only the level.
    pub fn read(level: &Level, mut provider: Option<&mut dyn TagProvider>) -> ClusterPaletteTable {
        let game = level.scenario.game;
        let mut table = ClusterPaletteTable { game: Some(game), with_provider: provider.is_some(), ..Default::default() };
        match game {
            GameId::HaloCe | GameId::Halo2 => {
                for b in &level.bsps {
                    let reference = level.scenario.bsps.get(usize::from(b.index)).and_then(|s| s.structure.as_ref());
                    let read = match (provider.as_deref_mut(), reference) {
                        (Some(p), Some(r)) => match p.read_tag(&r.group, &r.path) {
                            Ok(tag) => Some(read_sbsp_palettes(game, tag.root())),
                            Err(error) => {
                                table.notes.push(format!("BSP {}: {} would not read: {error}", b.index, r.path));
                                None
                            }
                        },
                        _ => None,
                    };
                    match read {
                        Some((clusters, names)) => {
                            for (slot, list) in names.into_iter().enumerate() {
                                if table.names[slot].is_empty() {
                                    table.names[slot] = list;
                                }
                            }
                            table.bsps.push(BspPaletteRows { bsp: b.index, stale: false, clusters });
                        }
                        None => table.bsps.push(BspPaletteRows { bsp: b.index, stale: false, clusters: model_rows(b) }),
                    }
                }
                if table.with_provider && game == GameId::Halo2 {
                    let path = level.scenario.path.clone();
                    if let Some(p) = provider
                        && let Ok(tag) = p.read_tag("scenario", &path)
                    {
                        table.names[ClusterPaletteKind::AtmosphericFog.slot()] = palette_names(tag.root(), "atmospheric fog palette");
                    }
                } else if !table.with_provider {
                    table.notes.push("Read without the kit's tags: only each cluster's weather (and Halo 2's atmospheric fog) is known.".to_owned());
                }
            }
            _ => {
                for b in &level.bsps {
                    let data = level.scenario.cluster_data.get(usize::from(b.index));
                    let (stale, clusters) = cluster_data_rows(data, b);
                    table.bsps.push(BspPaletteRows { bsp: b.index, stale, clusters });
                }
                let file = |r: &blam_sim::tag_files::TagRef| r.path.rsplit('\\').next().unwrap_or(&r.path).to_owned();
                table.names[ClusterPaletteKind::Weather.slot()] = level.scenario.weather_palette.iter().map(file).collect();
                table.names[ClusterPaletteKind::Atmosphere.slot()] = level.scenario.atmosphere_palette.iter().map(file).collect();
                table.names[ClusterPaletteKind::CameraFx.slot()] = level.scenario.camera_fx_palette.iter().map(file).collect();
                // Acoustics names: not on the engine model ([U] until a reader
                // keeps the acoustics palette); entries show by index.
            }
        }
        table
    }
}

/// A NONE-able index as read: negative is NONE.
fn index_of(v: Option<i128>) -> Option<u32> {
    v.and_then(|v| u32::try_from(v).ok())
}

/// The names of `block`'s elements (`name`), in order.
fn palette_names(root: TagStruct<'_>, block: &str) -> Vec<String> {
    let Some(block) = root.field(block).and_then(|f| f.as_block()) else { return Vec::new() };
    block.iter().map(|e| e.read_string("name").unwrap_or_default()).collect()
}

/// The sbsp's per-cluster palette fields (Halo CE: `fog`, `background
/// sound`, `sound environment`, `weather`; Halo 2: `background sound`,
/// `sound environment`, `weather`, `scenario atmospheric fog index`), and
/// the sbsp palettes' names.
pub fn read_sbsp_palettes(game: GameId, root: TagStruct<'_>) -> (Vec<ClusterPaletteRow>, [Vec<String>; PALETTE_SLOTS]) {
    use ClusterPaletteKind::*;
    let fields: &[(ClusterPaletteKind, &str)] = match game {
        GameId::HaloCe => &[(Fog, "fog"), (BackgroundSound, "background sound"), (SoundEnvironment, "sound environment"), (Weather, "weather")],
        GameId::Halo2 => &[
            (BackgroundSound, "background sound"),
            (SoundEnvironment, "sound environment"),
            (Weather, "weather"),
            (AtmosphericFog, "scenario atmospheric fog index"),
        ],
        _ => &[],
    };
    let rows = root
        .field("clusters")
        .and_then(|f| f.as_block())
        .map(|clusters| {
            clusters
                .iter()
                .map(|cluster| {
                    let mut row: ClusterPaletteRow = [None; PALETTE_SLOTS];
                    for &(kind, field) in fields {
                        row[kind.slot()] = index_of(cluster.read_int_any(field));
                    }
                    row
                })
                .collect()
        })
        .unwrap_or_default();
    let mut names: [Vec<String>; PALETTE_SLOTS] = Default::default();
    let palettes: &[(ClusterPaletteKind, &str)] = match game {
        GameId::HaloCe => &[
            (Fog, "fog palette"),
            (BackgroundSound, "background sound palette"),
            (SoundEnvironment, "sound environment palette"),
            (Weather, "weather palette"),
        ],
        GameId::Halo2 => &[(BackgroundSound, "background sound palette"), (SoundEnvironment, "sound environment palette"), (Weather, "weather palette")],
        _ => &[],
    };
    for &(kind, block) in palettes {
        names[kind.slot()] = palette_names(root, block);
    }
    (rows, names)
}

/// Without the sbsp: the engine model's per-cluster weather (Halo CE and
/// Halo 2 read it from the sbsp's `weather`) and Halo 2's atmospheric fog.
fn model_rows(b: &LoadedBsp) -> Vec<ClusterPaletteRow> {
    b.structure
        .clusters
        .iter()
        .map(|c| {
            let mut row: ClusterPaletteRow = [None; PALETTE_SLOTS];
            row[ClusterPaletteKind::Weather.slot()] = c.weather.and_then(|w| u32::try_from(w).ok());
            if b.structure.game == GameId::Halo2 {
                // The model's `atmosphere` is Halo 2's `scenario atmospheric fog index`.
                row[ClusterPaletteKind::AtmosphericFog.slot()] = c.atmosphere.and_then(|a| u32::try_from(a).ok());
            }
            row
        })
        .collect()
}

/// Halo 3 on: each cluster's element of the scenario's cluster data, by
/// tool's rule (`cluster_palettes_build`), with all six per-cluster blocks
/// (the engine's `cluster_palettes` adapter carries three). With no element
/// for the BSP, the sbsp's stored atmosphere, camera fx and weather (as
/// tool leaves them).
fn cluster_data_rows(data: Option<&ScenarioClusterData>, b: &LoadedBsp) -> (bool, Vec<ClusterPaletteRow>) {
    use ClusterPaletteKind::*;
    let bounds: Vec<ClusterBounds> = b
        .structure
        .clusters
        .iter()
        .map(|c| ClusterBounds { x: (c.bounds[0].lower, c.bounds[0].upper), y: (c.bounds[1].lower, c.bounds[1].upper), z: (c.bounds[2].lower, c.bounds[2].upper) })
        .collect();
    let widen = |v: &[Option<u16>]| v.iter().map(|i| i.map(u32::from)).collect::<Vec<_>>();
    let source = data.filter(|d| !d.centroids.is_empty()).map(|d| ClusterDataSource {
        bsp_checksum: d.bsp_checksum,
        centroids: d.centroids.clone(),
        acoustics: widen(&d.acoustics),
        background_sounds: widen(&d.background_sounds),
        sound_environments: widen(&d.sound_environments),
        weather: widen(&d.weather),
        atmospheric: widen(&d.atmosphere),
        camera_fx: widen(&d.camera_fx),
    });
    match cluster_palettes_build(source.as_ref(), b.structure.import_checksum as i32, &bounds) {
        Some(built) => {
            let rows = built
                .clusters
                .iter()
                .map(|e| {
                    let mut row: ClusterPaletteRow = [None; PALETTE_SLOTS];
                    row[Acoustics.slot()] = e.acoustics;
                    row[BackgroundSound.slot()] = e.background_sound;
                    row[SoundEnvironment.slot()] = e.sound_environment;
                    row[Weather.slot()] = e.weather;
                    row[Atmosphere.slot()] = e.atmosphere.map(u32::from);
                    row[CameraFx.slot()] = e.camera_fx.map(u32::from);
                    row
                })
                .collect();
            (built.stale, rows)
        }
        None => {
            let stored = |v: Option<i16>| v.and_then(|i| u32::try_from(i).ok());
            let rows = b
                .structure
                .clusters
                .iter()
                .map(|c| {
                    let mut row: ClusterPaletteRow = [None; PALETTE_SLOTS];
                    row[Weather.slot()] = stored(c.weather);
                    // Stored as bytes: 0xFF is NONE.
                    row[Atmosphere.slot()] = stored(c.atmosphere).filter(|&a| a != 0xFF);
                    row[CameraFx.slot()] = stored(c.camera_fx).filter(|&a| a != 0xFF);
                    row
                })
                .collect();
            (false, rows)
        }
    }
}

// ---------------------------------------------------------------------------
// The remapped colouring scene

/// The BSP byte a palette colouring writes into a structure instance's
/// cluster, its cluster word the entry: no real BSP has it (a scenario has
/// at most 32 BSPs here), so a palette key never takes a real cluster's
/// colour by accident.
pub const PALETTE_KEY_BSP: u8 = 0xFE;
/// The BSP byte of the PVS colouring's two keys: cluster 0 the chosen
/// cluster, 1 the clusters its row holds.
pub const PVS_KEY_BSP: u8 = 0xFD;

/// The instances a colouring recolours: the level's own geometry.
const STRUCTURE_TAGS: DrawableTags = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE);

/// `scene` with every structure instance's cluster replaced by `key` of its
/// cluster (`None` draws the cluster shader's grey), and every other
/// instance's cleared (grey): the plain cluster colouring then colours by
/// the key. Meshes and materials are shared, as `scene_at` shares them.
pub fn colouring_scene(scene: &Scene, key: impl Fn(ClusterReference) -> Option<(u8, u16)>) -> Scene {
    let instances = scene
        .instances
        .iter()
        .map(|i| {
            let mut i = i.clone();
            i.cluster = match i.cluster {
                Some((bsp, cluster)) if i.tags.intersects(STRUCTURE_TAGS) => key(ClusterReference { bsp, cluster }),
                _ => None,
            };
            i
        })
        .collect();
    Scene {
        meshes: scene.meshes.clone(),
        instances,
        objects: scene.objects.clone(),
        materials: scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(),
        constants: scene.constants.clone(),
        bounds: scene.bounds,
    }
}

/// The palette colouring's key of a cluster: its entry of `kind` under
/// [`PALETTE_KEY_BSP`], `None` when unpainted.
pub fn palette_key(table: &ClusterPaletteTable, kind: ClusterPaletteKind, c: ClusterReference) -> Option<(u8, u16)> {
    table.entry(c, kind).map(|e| (PALETTE_KEY_BSP, e.min(u32::from(u16::MAX)) as u16))
}

/// The PVS colouring's key of a cluster: the chosen cluster, one in its
/// set, or `None` (grey).
pub fn pvs_key(from: ClusterReference, set: &HashSet<ClusterReference>, c: ClusterReference) -> Option<(u8, u16)> {
    if c == from {
        Some((PVS_KEY_BSP, 0))
    } else if set.contains(&c) {
        Some((PVS_KEY_BSP, 1))
    } else {
        None
    }
}

/// The cluster shader's colour for a record's cluster word (`plain.rs`
/// `id_color`, the same hash), as linear RGB 0–1: for the card's swatches.
pub fn shader_cluster_colour(key: Option<(u8, u16)>) -> [f32; 3] {
    let Some((bsp, cluster)) = key else { return [0.5; 3] };
    let id = u32::from(bsp) << 16 | u32::from(cluster);
    let mut x = id.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = ((x >> ((x >> 28) + 4)) ^ x).wrapping_mul(277_803_737);
    x ^= x >> 22;
    let c = |shift: u32| f32::from(((x >> shift) & 255) as u8) / 255.0 * 0.75 + 0.25;
    [c(0), c(8), c(16)]
}

/// [`shader_cluster_colour`] as an egui colour (sRGB encoded).
pub fn swatch(key: Option<(u8, u16)>) -> egui::Color32 {
    let [r, g, b] = shader_cluster_colour(key);
    egui::Color32::from(egui::Rgba::from_rgb(r, g, b))
}

// ---------------------------------------------------------------------------
// PVS

/// The clusters `from`'s stored PVS row holds (doors open): the engine's
/// bits. `None` when the level stores no PVS for it.
pub fn pvs_set(level: &Level, from: ClusterReference) -> Option<Vec<ClusterReference>> {
    level.portals.pvs_row(from)
}

/// Where the PVS debug takes its cluster from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PvsSource {
    /// The cluster the camera stands in (the walk's start).
    #[default]
    Camera,
    /// The first cluster in the selection (a structure click selects one).
    Selection,
    /// A cluster the card names.
    Fixed(ClusterReference),
}

impl PvsSource {
    /// The cluster it names now.
    pub fn resolve(self, camera: Option<ClusterReference>, selection: &Selection) -> Option<ClusterReference> {
        match self {
            PvsSource::Camera => camera,
            PvsSource::Selection => selection.subjects().iter().find_map(|s| match *s {
                SubjectRef::Cluster { bsp, cluster } => Some(ClusterReference { bsp, cluster }),
                _ => None,
            }),
            PvsSource::Fixed(c) => Some(c),
        }
    }
}

// ---------------------------------------------------------------------------
// Pathfinding (P2-F's reader)

/// What the pathfinding debug draws, from P2-F's reader
/// (`blam_sim::scenario::scenario_pathfinding_view::read_level_pathfinding`)
/// in world lines ([`PathfindingDraw::from_level`]), kept per tab
/// ([`set_pathfinding`], [`load_pathfinding`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathfindingDraw {
    /// Sector outlines (closed), world space, and whether the sector is
    /// walkable.
    pub sectors: Vec<(Vec<[f32; 3]>, bool)>,
    /// Links flagged ledge or threshold (the plain links are the outlines).
    pub special_links: Vec<[[f32; 3]; 2]>,
    /// Sectors whose outline walk broke (P2-F's `PathSector::broken`).
    pub broken: usize,
    /// Halo 4: the navmesh is Havok-serialized and not decoded (P2-F [U]):
    /// nothing is drawn; the count of meshes it holds, for the card.
    pub undecoded_navmeshes: usize,
}

impl PathfindingDraw {
    pub fn is_empty(&self) -> bool {
        self.sectors.is_empty() && self.special_links.is_empty()
    }

    /// The level's pathfinding as lines: each BSP's sector outlines (the
    /// engine's link walk) and its ledge / threshold links.
    pub fn from_level(level: &LevelPathfinding) -> PathfindingDraw {
        let mut out = PathfindingDraw::default();
        for (_, view) in &level.bsps {
            for (s, sector) in view.sectors.iter().enumerate() {
                if sector.broken {
                    out.broken += 1;
                    continue;
                }
                let outline: Vec<[f32; 3]> = view.sector_outline(s).into_iter().map(point).collect();
                if outline.len() >= 2 {
                    out.sectors.push((outline, sector.walkable));
                }
            }
            for (l, link) in view.links.iter().enumerate() {
                if (link.ledge || link.threshold)
                    && let Some((a, b)) = view.link_segment(l)
                {
                    out.special_links.push([point(a), point(b)]);
                }
            }
        }
        if let Some(navmesh) = &level.navmesh {
            out.undecoded_navmeshes = navmesh.bsp_meshes.len() + navmesh.mobile_meshes.len();
        }
        out
    }
}

/// The tab's pathfinding data and the level it was read for (`draw` is
/// `None` after a read that failed: not tried again for that level).
#[derive(Debug, Clone, Default)]
struct PathfindingSlot {
    level: Option<u64>,
    draw: Option<Arc<PathfindingDraw>>,
    note: Option<String>,
}

/// Keep `draw` as the pathfinding data of `level` in the tab `tab_key`.
pub fn set_pathfinding(ctx: &egui::Context, tab_key: &str, level: u64, draw: Option<Arc<PathfindingDraw>>) {
    with_tab_state::<PathfindingSlot, _>(ctx, tab_key, |slot| *slot = PathfindingSlot { level: Some(level), draw, note: None });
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
pub fn load_pathfinding(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: &mut dyn TagProvider) {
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
pub fn prime(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: impl FnOnce() -> Option<Box<dyn TagProvider>>) {
    let game = loaded.level.scenario.game;
    let palettes_due = matches!(game, GameId::HaloCe | GameId::Halo2)
        && with_tab_state::<PaletteTableCache, _>(ctx, tab_key, |c| c.level != Some(loaded.id) || c.table.as_ref().is_none_or(|t| !t.with_provider));
    let path_due = pathfinding_wanted(ctx, tab_key, loaded.id);
    if !palettes_due && !path_due {
        return;
    }
    let Some(mut provider) = provider() else { return };
    if palettes_due {
        palette_table(ctx, tab_key, loaded, Some(provider.as_mut()));
    }
    if path_due {
        load_pathfinding(ctx, tab_key, loaded, provider.as_mut());
    }
}

// ---------------------------------------------------------------------------
// Collision planes (Baboon's own store)

/// One collision plane: a square of `half_extent` about `point`, facing
/// `normal` (unit). Sapien's own record (`editor_collision_plane_block`,
/// kept in a prefs file) is [U]; this is Baboon's.
#[derive(Debug, Clone, PartialEq)]
pub struct CollisionPlane {
    pub name: String,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub half_extent: f32,
}

impl CollisionPlane {
    /// A level plane (facing up) about `point`.
    pub fn level_at(name: String, point: [f32; 3]) -> CollisionPlane {
        CollisionPlane { name, point, normal: [0.0, 0.0, 1.0], half_extent: 2.0 }
    }

    /// The square's four corners, in order around it.
    pub fn corners(&self) -> [[f32; 3]; 4] {
        let n = normalised(self.normal).unwrap_or([0.0, 0.0, 1.0]);
        // Any vector not along the normal gives the square's axes.
        let helper = if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let u = normalised(cross(helper, n)).unwrap_or([1.0, 0.0, 0.0]);
        let v = cross(n, u);
        let h = self.half_extent;
        let at = |a: f32, b: f32| std::array::from_fn(|i| self.point[i] + u[i] * a * h + v[i] * b * h);
        [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)]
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

/// The cluster holding `p` among the level's active BSPs (the camera's,
/// for the PVS debug).
pub fn cluster_at(level: &Level, p: [f32; 3]) -> Option<ClusterReference> {
    level.collision.cluster_at(level.active, blam_tags::math::RealPoint3d { x: p[0], y: p[1], z: p[2] })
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

pub const PORTAL_COLOUR: [u8; 4] = [64, 200, 255, 255];
pub const DOOR_PORTAL_COLOUR: [u8; 4] = [255, 128, 32, 255];
pub const UNPAINTED_COLOUR: [u8; 4] = [255, 48, 48, 255];
pub const PVS_FROM_COLOUR: [u8; 4] = [255, 230, 32, 255];
pub const PVS_SET_COLOUR: [u8; 4] = [64, 255, 96, 200];
pub const MARKER_COLOUR: [u8; 4] = [255, 64, 255, 255];
pub const COLLISION_COLOUR: [u8; 4] = [160, 160, 160, 160];
pub const COLLISION_PLANE_COLOUR: [u8; 4] = [255, 160, 220, 255];
pub const PATHFINDING_COLOUR: [u8; 4] = [80, 255, 200, 220];
pub const PATHFINDING_BLOCKED_COLOUR: [u8; 4] = [255, 96, 96, 220];
pub const PATHFINDING_LINK_COLOUR: [u8; 4] = [255, 255, 255, 220];

fn point(p: blam_tags::math::RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalised(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-6).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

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
    let Some(from) = source.resolve(camera, cx.selection) else { return };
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

/// Each cluster's world box: the union of its structure instances' boxes
/// (every game draws its clusters as instances carrying their cluster);
/// a cluster with none takes its sbsp `bounds` when they hold a volume.
pub fn cluster_boxes(level: &Level, scene: &Scene) -> HashMap<ClusterReference, Aabb> {
    let mut out: HashMap<ClusterReference, Aabb> = HashMap::new();
    for instance in &scene.instances {
        let (Some((bsp, cluster)), true) = (instance.cluster, instance.tags.intersects(DrawableTags::STRUCTURE)) else { continue };
        let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        let world = mesh.desc.bounds.transformed(&instance.transform);
        let entry = out.entry(ClusterReference { bsp, cluster }).or_insert(Aabb::EMPTY);
        *entry = entry.union(world);
    }
    for b in &level.bsps {
        for (c, info) in b.structure.clusters.iter().enumerate() {
            let key = ClusterReference { bsp: b.index, cluster: c as u16 };
            let stored = Aabb { min: std::array::from_fn(|i| info.bounds[i].lower), max: std::array::from_fn(|i| info.bounds[i].upper) };
            let volume = (0..3).all(|i| stored.max[i] > stored.min[i] && stored.max[i] < 1e18);
            if volume && out.get(&key).is_none_or(Aabb::is_empty) {
                out.insert(key, stored);
            }
        }
    }
    out
}

/// Every portal of the active BSPs: its outline (door portals in their
/// own colour) and, when `transparency` (0–10) is above 0, a fan from its
/// centroid at that opacity, the lines' stand-in for Sapien's filled
/// plane.
pub fn portals_out(level: &Level, transparency: u8) -> OverlayOut {
    let mut out = OverlayOut::default();
    let fill = (u32::from(transparency.min(10)) * 255 / 10) as u8;
    for b in &level.portals.bsps {
        for portal in &b.portals {
            let colour = if portal.flags.door { DOOR_PORTAL_COLOUR } else { PORTAL_COLOUR };
            let vertices: Vec<[f32; 3]> = portal.vertices.iter().copied().map(point).collect();
            for (i, &v) in vertices.iter().enumerate() {
                out.lines.line(v, vertices[(i + 1) % vertices.len()], colour);
            }
            if fill > 0 && vertices.len() >= 3 {
                let centre = point(portal.centroid);
                for &v in &vertices {
                    out.lines.line(centre, v, [colour[0], colour[1], colour[2], fill]);
                }
            }
        }
    }
    out
}

/// Boxes round the clusters that take no entry of `kind`.
pub fn unpainted_out(level: &Level, scene: &Scene, table: &ClusterPaletteTable, kind: ClusterPaletteKind) -> OverlayOut {
    let mut out = OverlayOut::default();
    let boxes = cluster_boxes(level, scene);
    for c in table.unpainted(kind) {
        if let Some(b) = boxes.get(&c) {
            out.lines.aabb(b, UNPAINTED_COLOUR);
        }
    }
    out
}

/// The PVS from `from`: its set's boxes, the chosen cluster's own box and
/// its label. Nothing where the level stores no PVS.
pub fn pvs_out(level: &Level, scene: &Scene, from: ClusterReference) -> OverlayOut {
    let mut out = OverlayOut::default();
    let Some(set) = pvs_set(level, from) else { return out };
    let boxes = cluster_boxes(level, scene);
    for c in set.iter().filter(|&&c| c != from) {
        if let Some(b) = boxes.get(c) {
            out.lines.aabb(b, PVS_SET_COLOUR);
        }
    }
    if let Some(b) = boxes.get(&from) {
        out.lines.aabb(b, PVS_FROM_COLOUR);
        let subject = Some(SubjectRef::Cluster { bsp: from.bsp, cluster: from.cluster });
        out.label(b.center(), format!("PVS from cluster {}:{} ({} visible)", from.bsp, from.cluster, set.len()), PVS_FROM_COLOUR, LabelRole::Name, subject);
    }
    out
}

/// The active BSPs' structure markers: a cross, the facing (the rotation
/// applied to +x) and the name.
pub fn markers_out(level: &Level) -> OverlayOut {
    let mut out = OverlayOut::default();
    for b in &level.bsps {
        for marker in &b.structure.markers {
            let p = point(marker.position);
            out.lines.cross(p, MARKER_HALF * 2.0, MARKER_COLOUR);
            let q = marker.rotation;
            let (i, j, k, w) = (q.i, q.j, q.k, q.w);
            let forward = [1.0 - 2.0 * (j * j + k * k), 2.0 * (i * j + w * k), 2.0 * (i * k - w * j)];
            glyph_arrow(&mut out.lines, p, forward, 0.5, MARKER_COLOUR);
            out.label(p, marker.name.clone(), MARKER_COLOUR, LabelRole::Name, None);
        }
    }
    out
}

/// Every collision edge of the active BSPs' structure collision (the
/// instanced geometry's own collision is not drawn).
pub fn collision_out(level: &Level) -> OverlayOut {
    let mut out = OverlayOut::default();
    for b in &level.collision.bsps {
        let bsp = &b.structure;
        for edge in &bsp.edges {
            let (Some(&a), Some(&z)) = (bsp.vertices.get(edge.start_vertex as usize), bsp.vertices.get(edge.end_vertex as usize)) else { continue };
            out.lines.line(point(a), point(z), COLLISION_COLOUR);
        }
    }
    out
}

/// The collision planes: each square, a diagonal, its normal and name.
pub fn planes_out(planes: &[CollisionPlane]) -> OverlayOut {
    let mut out = OverlayOut::default();
    for plane in planes {
        let c = plane.corners();
        for i in 0..4 {
            out.lines.line(c[i], c[(i + 1) % 4], COLLISION_PLANE_COLOUR);
        }
        out.lines.line(c[0], c[2], COLLISION_PLANE_COLOUR);
        let n = normalised(plane.normal).unwrap_or([0.0, 0.0, 1.0]);
        glyph_arrow(&mut out.lines, plane.point, n, plane.half_extent * 0.5, COLLISION_PLANE_COLOUR);
        out.label(plane.point, plane.name.clone(), COLLISION_PLANE_COLOUR, LabelRole::Name, None);
    }
    out
}

/// The pathfinding lines: sector outlines (walkable or not) and the
/// ledge / threshold links.
pub fn pathfinding_out(draw: &PathfindingDraw) -> OverlayOut {
    let mut out = OverlayOut::default();
    for (sector, walkable) in &draw.sectors {
        let colour = if *walkable { PATHFINDING_COLOUR } else { PATHFINDING_BLOCKED_COLOUR };
        for (i, &v) in sector.iter().enumerate() {
            out.lines.line(v, sector[(i + 1) % sector.len()], colour);
        }
    }
    for &[a, b] in &draw.special_links {
        out.lines.line(a, b, PATHFINDING_LINK_COLOUR);
    }
    out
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
pub fn palette_table(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, provider: Option<&mut dyn TagProvider>) -> Arc<ClusterPaletteTable> {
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
        DebugColour::Pvs => Some(settings(ctx, tab_key).pvs_source.resolve(cluster_at(&loaded.level, camera), selection)?),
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

/// The remapped scene of `colour` (no cache): the palette colouring by
/// `table`, the PVS colouring from `pvs_from`.
pub fn colouring_for(level: &Level, scene: &Scene, colour: DebugColour, table: &ClusterPaletteTable, pvs_from: Option<ClusterReference>) -> Option<Scene> {
    match colour {
        DebugColour::Palette(kind) => Some(colouring_scene(scene, |c| palette_key(table, kind, c))),
        DebugColour::Pvs => {
            let from = pvs_from?;
            let set: HashSet<ClusterReference> = pvs_set(level, from).unwrap_or_default().into_iter().collect();
            Some(colouring_scene(scene, |c| pvs_key(from, &set, c)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::{Instance, MeshId, PickId};

    fn row(entries: &[(ClusterPaletteKind, u32)]) -> ClusterPaletteRow {
        let mut r: ClusterPaletteRow = [None; PALETTE_SLOTS];
        for &(k, e) in entries {
            r[k.slot()] = Some(e);
        }
        r
    }

    /// One structure instance per cluster of BSP 0, plus an object
    /// instance in cluster 0.
    fn scene(clusters: u16) -> Scene {
        let mut scene = Scene::default();
        let template = |cluster: Option<(u8, u16)>, tags: DrawableTags| Instance {
            mesh: MeshId(0),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            lighting: Default::default(),
            cubemap: None,
            fade: Default::default(),
            cluster,
            tags,
            pick: PickId::default(),
        };
        for c in 0..clusters {
            scene.instances.push(template(Some((0, c)), DrawableTags::STRUCTURE));
        }
        scene.instances.push(template(Some((0, 0)), DrawableTags::OBJECT));
        scene
    }

    fn table() -> ClusterPaletteTable {
        use ClusterPaletteKind::*;
        ClusterPaletteTable {
            game: Some(GameId::Halo3),
            bsps: vec![BspPaletteRows {
                bsp: 0,
                stale: false,
                // Clusters 0 and 2 share weather entry 1; cluster 1 takes 4;
                // cluster 3 is unpainted.
                clusters: vec![row(&[(Weather, 1), (Atmosphere, 0)]), row(&[(Weather, 4)]), row(&[(Weather, 1)]), row(&[])],
            }],
            ..Default::default()
        }
    }

    /// The palette colouring gives clusters with equal entries equal
    /// colours, different entries differ (the control), and an unpainted
    /// cluster and every non-structure instance draw the shader's grey.
    #[test]
    fn palette_colouring_follows_entries() {
        let t = table();
        let s = colouring_scene(&scene(4), |c| palette_key(&t, ClusterPaletteKind::Weather, c));
        let colour = |i: usize| shader_cluster_colour(s.instances[i].cluster);
        assert_eq!(s.instances[0].cluster, s.instances[2].cluster, "clusters 0 and 2 take weather 1");
        assert_eq!(colour(0), colour(2));
        assert_ne!(s.instances[0].cluster, s.instances[1].cluster, "control: entries 1 and 4 must differ");
        assert_ne!(colour(0), colour(1));
        assert_eq!(s.instances[3].cluster, None, "unpainted cluster 3");
        assert_eq!(colour(3), [0.5; 3]);
        assert_eq!(s.instances[4].cluster, None, "the object is not recoloured");
        // Another palette: clusters 0 and 2 no longer agree.
        let a = colouring_scene(&scene(4), |c| palette_key(&t, ClusterPaletteKind::Atmosphere, c));
        assert_ne!(a.instances[0].cluster, a.instances[2].cluster);
        // A key never collides with a real cluster's id.
        assert!(s.instances.iter().filter_map(|i| i.cluster).all(|(bsp, _)| bsp == PALETTE_KEY_BSP));
    }

    #[test]
    fn counts_and_unpainted() {
        let t = table();
        let counts = t.counts(ClusterPaletteKind::Weather);
        assert_eq!(counts.entries.get(&1), Some(&2));
        assert_eq!(counts.entries.get(&4), Some(&1));
        assert_eq!(counts.unpainted, 1);
        assert_eq!(t.unpainted(ClusterPaletteKind::Weather), vec![ClusterReference { bsp: 0, cluster: 3 }]);
        assert_eq!(t.unpainted(ClusterPaletteKind::Atmosphere).len(), 3);
        assert_eq!(t.entry_name(ClusterPaletteKind::Weather, 4), "4");
    }

    #[test]
    fn pvs_keys_mark_the_cluster_and_its_set() {
        let from = ClusterReference { bsp: 0, cluster: 1 };
        let set: HashSet<_> = [from, ClusterReference { bsp: 0, cluster: 2 }].into_iter().collect();
        let s = colouring_scene(&scene(4), |c| pvs_key(from, &set, c));
        assert_eq!(s.instances[1].cluster, Some((PVS_KEY_BSP, 0)));
        assert_eq!(s.instances[2].cluster, Some((PVS_KEY_BSP, 1)));
        assert_eq!(s.instances[0].cluster, None, "control: cluster 0 is not in the set");
    }

    /// The swatch hash is the shader's (`plain.rs` `id_color`): grey for no
    /// cluster, in range and distinct for two keys.
    #[test]
    fn swatch_hash_matches_the_shader_shape() {
        assert_eq!(shader_cluster_colour(None), [0.5; 3]);
        let a = shader_cluster_colour(Some((PALETTE_KEY_BSP, 1)));
        let b = shader_cluster_colour(Some((PALETTE_KEY_BSP, 4)));
        assert!(a.iter().chain(&b).all(|&c| (0.25..=1.0).contains(&c)));
        assert_ne!(a, b);
        // The copy follows the shader: its constants and grey are the WGSL's.
        let wgsl = crate::app::model_preview::next::stages::plain::PLAIN_WGSL;
        for constant in ["747796405u", "2891336453u", "277803737u", "(x >> 22u) ^ x", "0.75 + 0.25", "vec3<f32>(0.5, 0.5, 0.5)"] {
            assert!(wgsl.contains(constant), "plain.rs id_color no longer has {constant}: update shader_cluster_colour");
        }
    }

    #[test]
    fn colouring_choices_per_game() {
        let ce = DebugColour::choices(Some(GameId::HaloCe));
        assert!(ce.contains(&DebugColour::Palette(ClusterPaletteKind::Fog)));
        assert!(!ce.contains(&DebugColour::Palette(ClusterPaletteKind::Acoustics)), "control: CE has no acoustics palette");
        let h4 = DebugColour::choices(Some(GameId::Halo4));
        assert!(!h4.contains(&DebugColour::Palette(ClusterPaletteKind::Weather)), "Halo 4's Sapien paints no weather");
        assert!(h4.contains(&DebugColour::Pvs));
        assert!(DebugColour::Palette(ClusterPaletteKind::Weather).remaps_clusters() && !DebugColour::Cluster.remaps_clusters());
        for kind in ClusterPaletteKind::ALL {
            assert_eq!(ClusterPaletteKind::from_key(kind.key()), Some(kind));
            assert_eq!(ClusterPaletteKind::ALL[kind.slot()], kind);
        }
    }

    #[test]
    fn collision_plane_corners_lie_in_the_plane() {
        let p = CollisionPlane { name: "a".into(), point: [1.0, 2.0, 3.0], normal: [0.0, 1.0, 1.0], half_extent: 2.0 };
        let n = normalised(p.normal).unwrap();
        for c in p.corners() {
            let d: f32 = (0..3).map(|i| (c[i] - p.point[i]) * n[i]).sum();
            assert!(d.abs() < 1e-5, "{c:?} off the plane by {d}");
            let r: f32 = (0..3).map(|i| (c[i] - p.point[i]).powi(2)).sum::<f32>().sqrt();
            assert!((r - 2.0 * 2f32.sqrt()).abs() < 1e-4, "a corner sits at the half diagonal");
        }
    }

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

    #[test]
    fn planes_and_pathfinding_draw_their_lines() {
        let planes = [CollisionPlane::level_at("floor".into(), [0.0, 0.0, 1.0])];
        let out = planes_out(&planes);
        assert!(out.lines.len() >= 5 && out.labels.len() == 1);
        assert!(planes_out(&[]).is_empty(), "control: no plane, no lines");
        let draw = PathfindingDraw { sectors: vec![(vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], true)], special_links: vec![[[0.0; 3], [0.0, 0.0, 1.0]]], ..Default::default() };
        assert_eq!(pathfinding_out(&draw).lines.len(), 4);
        assert!(pathfinding_out(&PathfindingDraw::default()).is_empty());
    }

    /// The gate levels: the palette table and the PVS from the engine's
    /// stored bits, against the stored data read independently.
    mod kits {
        use super::*;
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::app::model_preview::next::level::provider::SourceProvider;

        fn load(game: GameId, var: &str, scenario: &str) -> Option<(Arc<LoadedLevel>, std::path::PathBuf)> {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return None;
            }
            let request = LevelRequest {
                tags_root: tags.clone(),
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
            let mut provider = SourceProvider::loose(&tags, game, &crate::core::bundled::locate_definitions_root());
            let table = ClusterPaletteTable::read(level, Some(&mut provider as &mut dyn TagProvider));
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
            use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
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
                let mut provider = SourceProvider::loose(&tags, game, &crate::core::bundled::locate_definitions_root());
                let read = read_level_pathfinding(&mut provider, &level.scenario.path).expect("the pathfinding reads");
                let draw = PathfindingDraw::from_level(&read);
                println!("{scenario}: pathfinding {} sectors ({} broken), {} ledge/threshold links, missing {:?}", draw.sectors.len(), draw.broken, draw.special_links.len(), read.missing);
                // A level with AI has sectors; one without (guardian, P2-F's
                // `a_level_without_ai_reads_no_pathfinding`) reads none.
                let has_ai = !blam_sim::scenario::scenario_ai_shapes::read_ai_shapes_merged(&mut provider, &level.scenario.path).expect("the AI shapes read").is_empty();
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
