//! Lighting overlays (P2-D, plan §1.5 "Light volumes", §1.1 C15): the
//! scenario's light volumes with Sapien's three per-light views (the light
//! bounding sphere, the gel, the projection on structure), and the probe
//! points (cubemaps, cubemap reference points, airprobes, Halo 2's
//! spherical-harmonic lighting points). View only.
//!
//! What is drawn, and from where:
//! - **Light volumes** (Halo 2, Halo 3, ODST, Reach: the level's merged
//!   subject table, `LightVolume`). Position and orientation from the
//!   element; the shape from the palette entry's `light` tag, or from the
//!   element's own `light data` when its `custom geometry` flag is set (as
//!   `games::halo3::lights` reads them for drawing; Ares
//!   `lights.cpp:968–1039`). Orientation follows Halo 3: zero rotation points
//!   the light along `euler_basis`'s third row, its up along the second.
//!   Halo 2 is taken to be the same **[U: Halo 2's light basis was not
//!   read]**.
//! - The light's marker is the three vectors of Ares `render_debug_light`
//!   (forward yellow, up orange, right purple) at its origin.
//! - **Gel** (Sapien's "don't render gel" off): a frustum light's frustum,
//!   drawn as `render_debug_light` draws it: the near, falloff and cutoff
//!   quadrilaterals and the four edges. The width at distance `d` is
//!   `near width + 2·tan(fov/2)·d`, the height that × `height scale` (0
//!   reads as 1) **[inferred: Ares reads the projection and the inverse
//!   aspect from `geometry->intermediate`, which this does not derive; the
//!   gel's own aspect is taken as square]**. A sphere light has no gel
//!   geometry.
//! - **Bounding sphere** (Sapien's "render light bounding sphere"): a sphere
//!   light's radius (the definition's `maximum distance`, Halo 2's
//!   `radius`); a frustum light's sphere round its cutoff length, as
//!   `Halo3Light::sphere` computes it.
//! - **Projection on structure** (Sapien's "render projection on
//!   structure"): rays from the light through its cutoff quadrilateral's
//!   corners and centre (a frustum) or along its six axes to its radius (a
//!   sphere), against the level's collision; the hits, joined **[inferred:
//!   Sapien's projection drawing was not decoded; this shows where the
//!   light lands]**.
//! - A light whose palette entry is NONE, or whose definition did not read,
//!   draws its marker and nothing else.
//! - **Probes:** cubemaps (Halo 3 on) as small boxes, their reference
//!   points (Reach, Halo 4) as crosses joined to their cubemap, airprobes
//!   (Halo 3 on) as 0.5 wu aqua spheres (Ares `geometry_sampling.cpp:1306`),
//!   Halo 2's SH lighting points as crosses. The skies are the card's list
//!   ([`LightingData::skies`]).
//!
//! The data and its reading are the engine's
//! (`blam_sim::scenario::scenario_lights`), the drawing too
//! (`blam_render::objects::lights`); here are the kinds, the read store and
//! the caches. The light definitions are tag reads, so `read_lighting` runs off the UI
//! thread ([`start_read`], from the card and the panel) and its result is
//! kept per level id ([`data`]), where a shot's fresh context finds it too
//! ([`read_now`]). The kinds are `dynamic` (their data arrives after the
//! toggle) and keep their own lines per read
//! ([`cached`]).
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use blam_render::main::main_game::{LevelRequest, LoadedLevel};
use blam_render::render::render_debug_commands::OverlayOut;
use blam_render::objects::lights::part_out;
use blam_render::objects::lights::Part;
use blam_sim::scenario::scenario_lights::{LightingData, ProbeKind, read_lighting};
use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId, SubjectRef, SubjectSource, SubjectTable, read_subjects_merged};
use blam_sim::tag_files::BackendTags;
use blam_tags::game::GameId;
use blam_tags::TagFile;
use eframe::egui;

use super::{CARD_LIGHTING, OverlayCx, OverlayKey, OverlayKind, with_overlay_state};
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;

// ---------------------------------------------------------------------------
// Kinds

pub const LIGHT_VOLUMES: OverlayKey = OverlayKey("light_volumes");
pub const LIGHT_GELS: OverlayKey = OverlayKey("light_gels");
pub const LIGHT_SPHERES: OverlayKey = OverlayKey("light_spheres");
pub const LIGHT_PROJECTION: OverlayKey = OverlayKey("light_projection");
pub const CUBEMAPS: OverlayKey = OverlayKey("cubemaps");
pub const CUBEMAP_REFERENCE_POINTS: OverlayKey = OverlayKey("cubemap_reference_points");
pub const AIRPROBES: OverlayKey = OverlayKey("airprobes");
pub const SH_LIGHTING_POINTS: OverlayKey = OverlayKey("sh_lighting_points");

/// The games whose scenarios place light volumes (P1-E's row: Halo 2 to
/// Reach).
pub const LIGHT_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach]);
/// Cubemaps and airprobes: Halo 3 on.
pub const PROBE_GAMES: GameSet = GameSet::H3_ON;
/// Cubemap reference points: Reach, Halo 4 (and H2AMP).
pub const REFERENCE_GAMES: GameSet = GameSet::from_games(&[GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);
pub const SH_GAMES: GameSet = GameSet::from_games(&[GameId::Halo2]);

const fn kind(key: OverlayKey, label: &'static str, games: GameSet, build: super::BuildFn) -> OverlayKind {
    // Dynamic: the data is read in the background after the toggle, and
    // the static cache would keep the empty build (the kind caches itself).
    OverlayKind { key, label, card: CARD_LIGHTING, games, default_on: false, dynamic: true, build }
}

pub const KINDS: &[OverlayKind] = &[
    kind(LIGHT_VOLUMES, "Light volumes", LIGHT_GAMES, |cx, out| build(Part::Markers, cx, out)),
    kind(LIGHT_GELS, "Light gels", LIGHT_GAMES, |cx, out| build(Part::Gels, cx, out)),
    kind(LIGHT_SPHERES, "Light bounding spheres", LIGHT_GAMES, |cx, out| build(Part::Spheres, cx, out)),
    kind(LIGHT_PROJECTION, "Light projection on structure", LIGHT_GAMES, |cx, out| build(Part::Projection, cx, out)),
    kind(CUBEMAPS, "Cubemaps", PROBE_GAMES, |cx, out| build(Part::Probes(ProbeKind::Cubemap), cx, out)),
    kind(CUBEMAP_REFERENCE_POINTS, "Cubemap reference points", REFERENCE_GAMES, |cx, out| build(Part::Probes(ProbeKind::ReferencePoint), cx, out)),
    kind(AIRPROBES, "Airprobes", PROBE_GAMES, |cx, out| build(Part::Probes(ProbeKind::Airprobe), cx, out)),
    kind(SH_LIGHTING_POINTS, "SH lighting points", SH_GAMES, |cx, out| build(Part::Probes(ProbeKind::ShLightingPoint), cx, out)),
];

/// A provider over `request`'s kit, reading its document for the scenario.
pub fn provider_for(request: &LevelRequest) -> blam_sim::tag_files::BackendTags {
    let provider = crate::core::source::store::loose_tags(&request.tags_root, request.game, &request.definitions_root);
    match &request.document {
        Some(document) => provider.with_document("scenario", &request.scenario, document.clone()),
        None => provider,
    }
}

/// `f` over the level's merged subject table: the loader's when it read
/// one, else one read now through `p`.
pub fn with_subjects<R>(loaded: &LoadedLevel, p: &BackendTags, f: impl FnOnce(&SubjectTable, &BackendTags) -> R) -> Result<R, String> {
    if let Some(table) = loaded.subjects.as_deref() {
        return Ok(f(table, p));
    }
    let table = read_subjects_merged(p, &loaded.level.scenario.path).map_err(|error| format!("{error:?}"))?;
    Ok(f(&table, p))
}

/// `loaded`'s lighting, read through a provider over `request`'s kit.
pub fn read_lighting_for(request: &LevelRequest, loaded: &LoadedLevel) -> LightingData {
    let provider = provider_for(request);
    with_subjects(loaded, &provider, |table, p| read_lighting(&loaded.level, table, p))
        .unwrap_or_else(|error| LightingData { warnings: vec![format!("the scenario's subjects did not read: {error}")], ..LightingData::default() })
}

// ---------------------------------------------------------------------------
// Reads kept per level id (shared with `sound`)

/// Reads of one kind of level data, kept per level id (process-wide, so a
/// shot's fresh context and every split view of one level share one read).
/// The newest [`ReadStore::KEPT`] levels are kept.
pub struct ReadStore<T> {
    reads: Mutex<Vec<StoredRead<T>>>,
}

/// One level's read: its id and the slot the worker fills.
type StoredRead<T> = (u64, Arc<OnceLock<Arc<T>>>);

impl<T: Send + Sync + 'static> ReadStore<T> {
    pub const KEPT: usize = 8;

    pub const fn new() -> Self {
        Self { reads: Mutex::new(Vec::new()) }
    }

    fn slot(&self, level: u64, create: bool) -> Option<(Arc<OnceLock<Arc<T>>>, bool)> {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, slot)) = reads.iter().find(|(id, _)| *id == level) {
            return Some((Arc::clone(slot), false));
        }
        if !create {
            return None;
        }
        let slot = Arc::new(OnceLock::new());
        reads.push((level, Arc::clone(&slot)));
        if reads.len() > Self::KEPT {
            reads.remove(0);
        }
        Some((slot, true))
    }

    /// Level `level`'s data, once read.
    pub fn get(&self, level: u64) -> Option<Arc<T>> {
        self.slot(level, false).and_then(|(slot, _)| slot.get().cloned())
    }

    /// Whether a read of `level` was started (finished or not).
    pub fn started(&self, level: u64) -> bool {
        self.slot(level, false).is_some()
    }

    /// Start reading `level` on a worker with `job` (when it gives work:
    /// none without a kit), unless a read was started; a repaint of `ctx`
    /// when it is done.
    pub fn start(&self, level: u64, ctx: &egui::Context, job: impl FnOnce() -> Option<Box<dyn FnOnce() -> T + Send + 'static>>) {
        if self.started(level) {
            return;
        }
        let Some(work) = job() else { return };
        let Some((slot, true)) = self.slot(level, true) else { return };
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new().name("scenario overlay read".to_owned()).spawn(move || {
            let _ = slot.set(Arc::new(work()));
            repaint.request_repaint();
        });
        if spawned.is_err() {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).retain(|(id, _)| *id != level);
        }
    }

    /// Keep `data` as level `level`'s (a read done on this thread: a shot).
    #[cfg(test)]
    pub fn put(&self, level: u64, data: T) -> Arc<T> {
        let data = Arc::new(data);
        if let Some((slot, _)) = self.slot(level, true)
            && slot.set(Arc::clone(&data)).is_err()
        {
            self.reads.lock().unwrap_or_else(PoisonError::into_inner).retain(|(id, _)| *id != level);
            if let Some((slot, _)) = self.slot(level, true) {
                let _ = slot.set(Arc::clone(&data));
            }
        }
        data
    }
}

static LIGHTING: ReadStore<LightingData> = ReadStore::new();

/// The kit and document a read needs, from what a card holds (`tags_root`
/// from the tab's edit context; the bundled definitions when it names
/// none).
pub fn request_for(loaded: &LoadedLevel, tags_root: Option<&std::path::Path>, definitions_root: Option<&std::path::Path>, document: &TagFile) -> Option<LevelRequest> {
    Some(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
        tags_root: tags_root?.to_path_buf(),
        kit_root: loaded.source.kit_root.clone(),
        game: loaded.level.scenario.game,
        definitions_root: definitions_root.map_or_else(crate::core::bundled::locate_definitions_root, PathBuf::from),
        scenario: loaded.level.scenario.path.clone(),
        document: Some(document.clone()),
        selection: None,
    })
}

/// Whether any of `kinds` is on in the tab.
pub fn any_on(ctx: &egui::Context, tab_key: &str, kinds: &[OverlayKind]) -> bool {
    with_overlay_state(ctx, tab_key, |state| kinds.iter().any(|kind| state.is_on(kind)))
}

/// Start reading `loaded`'s lighting in the background when `force` (the
/// card is open) or one of its kinds is on, and `request` gives the kit.
/// Once per level.
pub fn start_read(ctx: &egui::Context, tab_key: &str, loaded: &Arc<LoadedLevel>, force: bool, request: impl FnOnce() -> Option<LevelRequest>) {
    if LIGHTING.started(loaded.id) || !(force || any_on(ctx, tab_key, KINDS)) {
        return;
    }
    let level = Arc::clone(loaded);
    LIGHTING.start(loaded.id, ctx, move || {
        let request = request()?;
        Some(Box::new(move || read_lighting_for(&request, &level)) as Box<dyn FnOnce() -> LightingData + Send>)
    });
}

/// Read `loaded`'s lighting now, on this thread, and keep it (a shot).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub fn read_now(loaded: &LoadedLevel, request: &LevelRequest) -> Arc<LightingData> {
    LIGHTING.put(loaded.id, read_lighting_for(request, loaded))
}

/// `loaded`'s lighting, once read.
pub fn data(loaded: &LoadedLevel) -> Option<Arc<LightingData>> {
    LIGHTING.get(loaded.id)
}

/// A kind's output, kept per tab until its data changes (the kinds are
/// `dynamic`, so this is what keeps them cheap; a hidden node builds
/// nothing).
#[derive(Clone, Default)]
struct KindCache {
    entries: Vec<(&'static str, Pinned, Arc<OverlayOut>)>,
}

/// An allocation's address as a cache key, with the allocation held: while
/// the key lives no other allocation can take the address, so a new read
/// is always a new key (an address alone is reused once its allocation is
/// freed: F16's frozen water ripples, whose textures were keyed by the
/// address of images already dropped).
#[derive(Clone)]
pub(crate) struct Pinned {
    address: usize,
    _held: Arc<dyn std::any::Any + Send + Sync>,
}

impl Pinned {
    pub(crate) fn of<T: Send + Sync + 'static>(data: &Arc<T>) -> Self {
        Self { address: Arc::as_ptr(data) as *const () as usize, _held: Arc::clone(data) as Arc<dyn std::any::Any + Send + Sync> }
    }

}

impl PartialEq for Pinned {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
    }
}

impl std::fmt::Debug for Pinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pinned({:#x})", self.address)
    }
}

/// `build`'s output for kind `key` over `data` (a new read is a new
/// allocation, held by the key: [`Pinned`]), from the tab's cache.
pub(crate) fn cached<T: Send + Sync + 'static>(cx: &OverlayCx<'_>, key: OverlayKey, data: &Arc<T>, build: impl FnOnce() -> OverlayOut) -> Arc<OverlayOut> {
    let data = Pinned::of(data);
    let found = with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, |cache| {
        cache.entries.iter().find(|(k, d, _)| *k == key.0 && *d == data).map(|(_, _, out)| Arc::clone(out))
    });
    if let Some(out) = found {
        return out;
    }
    let out = Arc::new(build());
    let kept = Arc::clone(&out);
    with_tab_state::<KindCache, _>(cx.ctx, cx.tab_key, move |cache| {
        cache.entries.retain(|(k, _, _)| *k != key.0);
        cache.entries.push((key.0, data, kept));
    });
    out
}

/// Whether the hierarchy hides block `id` (its node, or one above it).
pub(crate) fn hides_block(cx: &OverlayCx<'_>, id: SubjectBlockId) -> bool {
    cx.hides(&SubjectRef::element(SubjectSource::Scenario, id, ElementIndex::new(&[0])))
}

/// A kind's build: its part of the level's lighting, once read.
fn build(part: Part, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let Some(data) = data(cx.loaded) else { return };
    let (key, block) = match part {
        Part::Markers => (LIGHT_VOLUMES, Some(SubjectBlockId::LightVolume)),
        Part::Gels => (LIGHT_GELS, Some(SubjectBlockId::LightVolume)),
        Part::Spheres => (LIGHT_SPHERES, Some(SubjectBlockId::LightVolume)),
        Part::Projection => (LIGHT_PROJECTION, Some(SubjectBlockId::LightVolume)),
        Part::Probes(ProbeKind::Cubemap) => (CUBEMAPS, Some(SubjectBlockId::Cubemap)),
        Part::Probes(ProbeKind::ReferencePoint) => (CUBEMAP_REFERENCE_POINTS, Some(SubjectBlockId::Cubemap)),
        Part::Probes(ProbeKind::Airprobe) => (AIRPROBES, Some(SubjectBlockId::Airprobe)),
        Part::Probes(ProbeKind::ShLightingPoint) => (SH_LIGHTING_POINTS, None),
    };
    // Reference points have no node of their own: they hide with their
    // cubemaps.
    if block.is_some_and(|id| hides_block(cx, id)) {
        return;
    }
    let built = cached(cx, key, &data, || part_out(&data, part, &|_| false));
    out.extend((*built).clone());
}

// ---------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::objects::lights::{MARKER_LINES, SPHERE_SEGMENTS, light_lines};
    use blam_render::render::render_debug::OverlayLines;
    use blam_tags::math::real_math::{length, minus as sub};
    use blam_sim::scenario::scenario_lights::{LightMarker, LightShape};

    fn lines_of(light: &LightMarker, parts: &[Part]) -> OverlayLines {
        let mut lines = OverlayLines::default();
        for &part in parts {
            light_lines(&mut lines, light, part);
        }
        lines
    }

    const ALL_LIGHT_PARTS: [Part; 4] = [Part::Markers, Part::Gels, Part::Spheres, Part::Projection];

    /// A pinned address keeps its allocation: after the data's own handle is
    /// dropped, no new allocation can take the address while the key lives,
    /// so a new read is a new key. The control: two live allocations with
    /// equal contents are two keys; one allocation pinned twice is one.
    #[test]
    fn pinned_keys_hold_their_allocation() {
        let data = Arc::new(vec![1u32; 64]);
        let key = Pinned::of(&data);
        let weak = Arc::downgrade(&data);
        drop(data);
        assert!(weak.upgrade().is_some(), "the key holds the data");
        let fresh: Vec<Arc<Vec<u32>>> = (0..64).map(|_| Arc::new(vec![1u32; 64])).collect();
        assert!(fresh.iter().all(|other| Pinned::of(other) != key), "no new allocation takes a pinned address");
        let again = weak.upgrade().expect("held");
        assert_eq!(Pinned::of(&again), key);
        assert_ne!(Pinned::of(&fresh[0]), Pinned::of(&fresh[1]));
        drop(key);
        drop(again);
        assert!(weak.upgrade().is_none(), "dropping the key frees the data");
    }

    /// The store keeps one read per level and drops the oldest past
    /// `KEPT`; a read put twice keeps the second.
    #[test]
    fn the_read_store_keeps_the_newest_levels() {
        static STORE: ReadStore<u32> = ReadStore::new();
        for level in 0..(ReadStore::<u32>::KEPT as u64 + 2) {
            STORE.put(level, level as u32);
        }
        assert!(STORE.get(0).is_none() && STORE.get(1).is_none(), "the oldest went");
        assert_eq!(STORE.get(5).as_deref(), Some(&5));
        STORE.put(5, 50);
        assert_eq!(STORE.get(5).as_deref(), Some(&50));
    }

    /// Kit levels: every light volume with a definition and no custom
    /// geometry reaches exactly what its definition says (read here by
    /// name, apart from the overlay's reader: Halo 3 `maximum distance`,
    /// Halo 2 `radius` / `cutoff distance`), and its drawn bounding sphere
    /// has the sphere's radius; a light whose palette entry is NONE
    /// (040_voi's first) has no shape and draws only its marker.
    #[test]
    fn kit_light_reach_equals_the_definition_and_a_light_without_one_has_no_sphere() {
        let levels = [(GameId::Halo3, "levels\\solo\\040_voi\\040_voi"), (GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity")];
        for (game, scenario) in levels {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("kit"), &file);
                continue;
            }
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = blam_render::main::main_game::load_level(request.clone()).expect("the level loads");
            let data = read_lighting_for(&request, &loaded);
            let with_definition = data.lights.iter().filter(|l| l.definition.is_some()).count();
            println!(
                "{game:?} {scenario}: {} lights ({with_definition} with a definition), {} cubemaps, {} reference points, {} airprobes, {} SH points, {} skies; warnings {:?}",
                data.lights.len(),
                data.count(ProbeKind::Cubemap),
                data.count(ProbeKind::ReferencePoint),
                data.count(ProbeKind::Airprobe),
                data.count(ProbeKind::ShLightingPoint),
                data.skies.len(),
                data.warnings
            );
            assert!(with_definition > 0, "{scenario}: the gate level has light volumes with definitions");
            let provider = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
            let mut checked = 0;
            for l in data.lights.iter().filter(|l| !l.custom_geometry) {
                let Some(path) = &l.definition else {
                    assert!(l.shape.is_none(), "a light with no definition has no shape");
                    assert_eq!(lines_of(l, &ALL_LIGHT_PARTS).len(), MARKER_LINES, "its marker alone, no sphere");
                    continue;
                };
                let tag = provider.read_tag("light", path).expect("the definition reads");
                let root = tag.root();
                let shape = l.shape.expect("a definition that reads gives a shape");
                let expected = match (game, shape) {
                    (GameId::Halo2, LightShape::Sphere { .. }) => root.read_real("radius"),
                    (GameId::Halo2, LightShape::Frustum { .. }) => root.read_real("cutoff distance"),
                    _ => root.read_real("maximum distance"),
                }
                .expect("the definition's distance field");
                assert_eq!(shape.reach(), expected, "{path}: the light reaches what its definition says");
                let (centre, radius) = shape.bounding_sphere(l.position, l.forward);
                if let LightShape::Sphere { .. } = shape {
                    assert_eq!(radius, expected, "{path}: sphere radius = the definition's");
                }
                let lines = lines_of(l, &[Part::Spheres]);
                if radius > 0.0 {
                    assert_eq!(lines.len(), 3 * SPHERE_SEGMENTS);
                    assert!(lines.vertices.iter().all(|v| (length(sub(v.position, centre)) - radius).abs() < 1e-3 * radius.max(1.0)));
                }
                checked += 1;
            }
            println!("  {checked} lights checked against their definitions");
            assert!(checked > 0);
            if game == GameId::Halo3 {
                assert!(data.lights.iter().any(|l| l.definition.is_none()), "040_voi's first light volume names no palette entry (the control)");
                assert!(data.count(ProbeKind::Cubemap) > 0 && data.count(ProbeKind::Airprobe) > 0, "040_voi has cubemaps and airprobes");
            }
        }
    }
}
