//! Sapien's object display options (P2-E): the filters on what objects draw
//! and the debug-object overlays, as overlay kinds on C2 Layers & render
//! (notes-p2-a.md §1). Owned by P2-E.
//!
//! - **Don't draw objects** and **Draw transparent geometry** (tool page
//!   228, every game) are C2's Objects and Transparents layers
//!   (`host::layers`): the card's own layer rows, and the View menu under
//!   Sapien's names ([`layers_menu`]). Halo 2's checkbox is dead in its
//!   Sapien (`halo2.md` §3.4: written by the DDX, read by nothing); Baboon's
//!   layer works there too.
//! - **Only draw selected items** (tool page 228, every game): a kind with
//!   no lines of its own, so its toggle is the tab's overlay state (cached
//!   with it, on C2 and in the View menu like every kind). While it is on,
//!   object instances not of the selection leave the visible set and every
//!   per-view stage's own set ([`ObjectFilter`], [`apply_object_filter`]);
//!   structure and whatever is not an object stay; an empty selection draws
//!   no objects. The debug overlays below follow it.
//! - **Show all marker handles** (ODST on): every created placement's
//!   handle (its axes at its origin), not only the selection's. The handle
//!   geometry is P3-D's gizmo; until then the axes stand in ([U]: Sapien's
//!   exact handle drawing is not in the census).
//! - **Debug objects** (Halo 4's Game Settings > Debug; Baboon offers them
//!   in every game): names, bounding spheres, collision models, physics
//!   models, as `object_render_debug_internal` draws them (Ares
//!   `objects/objects.cpp:9860`): the name `"%s|n"` then the definition
//!   `"%s.%s|n"` (stripped path, group) at the object's origin, green; the
//!   bounding sphere (`render_debug_sphere`, `render/render_debug.cpp:1001`:
//!   three circles of 16 segments) at the definition's offset, radius ×
//!   scale, 0.25 where the radius is 0. Collision and physics are the object
//!   preview's own geometry (`load::overlays`, `ce::overlays`) placed at each
//!   placement, read on a worker ([`service_debug_models`], the panel calls
//!   it each frame) the first time either is on for a level.
//! - Not offered: **Draw objects not created automatically**. Baboon opens
//!   a level with no scripts running (the owner's decision, 2026-12-10), so
//!   there are no script-placed objects for it to add.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::scenario::scenario::Placement;
use blam_tags::game::GameId;
use eframe::egui;

use super::{LabelRole, OverlayCx, OverlayKey, OverlayKind, OverlayOut, with_overlay_state};
use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
use crate::app::model_preview::next::editor::selection::Selection;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use crate::app::model_preview::next::effects::scenery::placement_transform_of;
use crate::app::model_preview::next::host::layers::{Layer, LevelLayers};
use crate::app::model_preview::next::host::sidebar::{CardCx, CardId, GameSet, ToolbarMenu};
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::load::LoadedLevel;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_render::render::render_picking::Picked as PickKind;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::render_debug::OverlayLines;
use crate::app::ui_kit::CheckboxUi as _;

/// The games whose tool page has Show all marker handles (ODST's template
/// added it: `halo3odst.md` §3.4, control 1052; Reach, Halo 4, H2AMP keep it).
pub const MARKER_HANDLE_GAMES: GameSet = GameSet::from_games(&[GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

pub const ONLY_SELECTED: OverlayKey = OverlayKey("only_selected");
pub const MARKER_HANDLES: OverlayKey = OverlayKey("marker_handles");
pub const BOUNDING_SPHERES: OverlayKey = OverlayKey("bounding_spheres");
pub const COLLISION_MODELS: OverlayKey = OverlayKey("collision_models");
pub const PHYSICS_MODELS: OverlayKey = OverlayKey("physics_models");
pub const OBJECT_NAMES: OverlayKey = OverlayKey("object_names");

/// C2's object kinds, in the card's order.
pub const KINDS: &[OverlayKind] = &[
    OverlayKind { key: ONLY_SELECTED, label: "Only draw selected items", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_nothing },
    OverlayKind { key: MARKER_HANDLES, label: "Show all marker handles", card: CardId::LAYERS, games: MARKER_HANDLE_GAMES, default_on: false, dynamic: false, build: build_marker_handles },
    OverlayKind { key: BOUNDING_SPHERES, label: "Bounding spheres", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_bounding_spheres },
    // Dynamic: the models arrive from a worker after the toggle, and a
    // static kind's cache would not see them come.
    OverlayKind { key: COLLISION_MODELS, label: "Collision models", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: true, build: build_collision },
    OverlayKind { key: PHYSICS_MODELS, label: "Physics models", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: true, build: build_physics },
    OverlayKind { key: OBJECT_NAMES, label: "Object names", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_names },
];

/// `render_debug_sphere`'s segments per circle (`CIRCLE_DIVISIONS`, Ares
/// `render/render_debug.cpp:112`).
pub const CIRCLE_DIVISIONS: usize = 16;
/// The radius drawn for an object whose bounding radius is 0 (Ares
/// `objects.cpp:10093`).
pub const BARE_SPHERE_RADIUS: f32 = 0.25;
/// The bounding spheres' colour: `global_real_argb_blue`, the colour of an
/// active object that needs no motion and is asleep, as every object of a
/// level with no simulation is ([U]: the census does not read Sapien's flags
/// at rest).
pub const SPHERE_COLOUR: [u8; 4] = [0, 0, 255, 255];
/// The names' colour (`global_real_argb_green`).
pub const NAME_COLOUR: [u8; 4] = [0, 255, 0, 255];
/// Collision models: the object preview's collision colour (Sapien draws
/// each collision BSP its own way, `render_debug_collision_bsp`).
pub const COLLISION_COLOUR: [u8; 4] = [0xED, 0x5E, 0xBE, 255];
/// Physics models: the object preview's physics colour (Sapien's is black,
/// `render_debug_physics_model(.., global_real_argb_black)`, which a dark
/// level hides).
pub const PHYSICS_COLOUR: [u8; 4] = [0xFF, 0x56, 0x56, 255];
/// The handle axes' colours: forward, left, up.
pub const HANDLE_COLOURS: [[u8; 4]; 3] = [[255, 64, 64, 255], [64, 255, 64, 255], [64, 128, 255, 255]];

/// Whether a kind is on for the tab.
pub fn is_on(ctx: &egui::Context, tab_key: &str, key: OverlayKey) -> bool {
    let Some(kind) = super::kind(key.0) else { return false };
    with_overlay_state(ctx, tab_key, |state| state.is_on(kind))
}

// ---------------------------------------------------------------------------
// Only draw selected items

/// Whether scene instance `instance` is an object's: it carries an object
/// pick (the object, its attachments, children, lights, flares and shadow
/// copies all do) and is not a sky (the sky is its own layer).
pub fn is_object_instance(instance: &Instance) -> bool {
    matches!(instance.pick.decode(), PickKind::Object(_)) && !instance.tags.intersects(DrawableTags::SKY)
}

/// Only draw selected items: what it keeps of a scene's instances.
pub struct ObjectFilter<'a> {
    scene: &'a Scene,
    index: &'a PlacementIndex,
    selection: &'a Selection,
}

impl<'a> ObjectFilter<'a> {
    pub fn new(scene: &'a Scene, index: &'a PlacementIndex, selection: &'a Selection) -> Self {
        Self { scene, index, selection }
    }

    /// Whether instance `i` goes: an object's instance whose placement is not
    /// selected (an object no placement made, a boid, goes too).
    pub fn hides(&self, i: u32) -> bool {
        let Some(instance) = self.scene.instances.get(i as usize) else { return false };
        if !is_object_instance(instance) {
            return false;
        }
        self.index.subject_of_pick(instance.pick).is_none_or(|subject| !self.selection.contains(&subject))
    }

    /// Drop the hidden instances from `visible`.
    pub fn filter_visible(&self, visible: &mut VisibleSet) {
        visible.instances.retain(|&(i, _)| !self.hides(i));
    }

    /// Drop them from every per-view stage's own set too (a shadow map
    /// would still draw a hidden object's shadow).
    pub fn filter_frame(&self, frame: &mut FrameDesc) {
        for stage in &mut frame.stages {
            let Some(view) = &stage.view else { continue };
            let Some(visible) = &view.visible else { continue };
            if !visible.instances.iter().any(|&(i, _)| self.hides(i)) {
                continue;
            }
            let mut own = (**view).clone();
            if let Some(visible) = own.visible.as_mut() {
                self.filter_visible(visible);
            }
            stage.view = Some(Arc::new(own));
        }
    }
}

/// Apply the tab's Only draw selected items to what the view draws: the
/// panel calls it on its copies of the walk's set and the frame.
pub fn apply_object_filter(ctx: &egui::Context, tab_key: &str, scene: &Scene, index: &PlacementIndex, selection: &Selection, visible: &mut VisibleSet, frame: &mut FrameDesc) {
    if !is_on(ctx, tab_key, ONLY_SELECTED) {
        return;
    }
    let filter = ObjectFilter::new(scene, index, selection);
    filter.filter_visible(visible);
    filter.filter_frame(frame);
}

// ---------------------------------------------------------------------------
// The kinds

fn build_nothing(_: &OverlayCx<'_>, _: &mut OverlayOut) {}

/// What the object overlays read: the shown level's placements, which of
/// them to draw, its game.
pub struct ObjectScope<'a> {
    pub game: GameId,
    pub placements: &'a [Placement],
    pub index: &'a PlacementIndex,
    pub selection: &'a Selection,
    pub only_selected: bool,
    /// The hierarchy hides it (P1-D).
    pub hides: &'a dyn Fn(&SubjectRef) -> bool,
}

impl ObjectScope<'_> {
    /// The created placements to draw, with their placements.
    pub fn shown(&self) -> impl Iterator<Item = (SubjectRef, &Placement)> + '_ {
        self.index.subjects().copied().filter_map(move |subject| {
            if (self.hides)(&subject) || (self.only_selected && !self.selection.contains(&subject)) {
                return None;
            }
            let placement = self.index.placement_of(&subject).and_then(|p| self.placements.get(p as usize))?;
            Some((subject, placement))
        })
    }
}

fn with_scope<R>(cx: &OverlayCx<'_>, f: impl FnOnce(&ObjectScope<'_>) -> R) -> R {
    let hides = |subject: &SubjectRef| cx.hides(subject);
    let scope = ObjectScope {
        game: cx.game,
        placements: &cx.loaded.level.scenario.placements,
        index: cx.index,
        selection: cx.selection,
        only_selected: cx.is_on(ONLY_SELECTED),
        hides: &hides,
    };
    f(&scope)
}

fn build_marker_handles(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_scope(cx, |scope| marker_handles(&mut out.lines, scope));
}

fn build_bounding_spheres(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_scope(cx, |scope| bounding_spheres(&mut out.lines, scope));
}

fn build_names(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    with_scope(cx, |scope| names(out, scope, &cx.loaded.level.scenario.object_names));
}

fn build_collision(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    build_models(cx, out, ModelPart::Collision);
}

fn build_physics(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    build_models(cx, out, ModelPart::Physics);
}

/// Every shown placement's handle.
pub fn marker_handles(lines: &mut OverlayLines, scope: &ObjectScope<'_>) {
    if !MARKER_HANDLE_GAMES.contains(scope.game) {
        return;
    }
    for (_, placement) in scope.shown() {
        marker_handle(lines, scope.game, placement);
    }
}

/// Every shown placement's bounding sphere.
pub fn bounding_spheres(lines: &mut OverlayLines, scope: &ObjectScope<'_>) {
    for (_, placement) in scope.shown() {
        let (centre, radius) = bounding_sphere(scope.game, placement);
        debug_sphere(lines, centre, radius, SPHERE_COLOUR);
    }
}

/// Every shown placement's debug name, at its origin (Sapien's node 0).
pub fn names(out: &mut OverlayOut, scope: &ObjectScope<'_>, object_names: &[blam_sim::scenario::scenario::ObjectName]) {
    for (subject, placement) in scope.shown() {
        let name = placement.name.and_then(|n| object_names.get(usize::from(n))).map(|n| n.name.as_str());
        let definition = placement.definition.as_ref().map(|d| (d.group.as_str(), d.path.as_str()));
        if let Some(text) = object_label_text(name, definition) {
            out.label(placement.position.to_array(), text, NAME_COLOUR, LabelRole::Name, Some(subject));
        }
    }
}

/// A sphere as `render_debug_sphere` draws it: circles of
/// [`CIRCLE_DIVISIONS`] segments in the XY, XZ and YZ planes.
pub fn debug_sphere(lines: &mut OverlayLines, centre: [f32; 3], radius: f32, colour: [u8; 4]) {
    let point = |k: usize| {
        let a = k as f32 * std::f32::consts::TAU / CIRCLE_DIVISIONS as f32;
        [radius * a.cos(), radius * a.sin()]
    };
    let [x, y, z] = centre;
    for k in 0..CIRCLE_DIVISIONS {
        let (p0, p1) = (point(k), point(k + 1));
        lines.line([x + p0[0], y + p0[1], z], [x + p1[0], y + p1[1], z], colour);
        lines.line([x + p0[1], y, z + p0[0]], [x + p1[1], y, z + p1[0]], colour);
        lines.line([x, y + p0[0], z + p0[1]], [x, y + p1[0], z + p1[1]], colour);
    }
}

/// A placement's bounding sphere: the definition's offset placed by the
/// placement's matrix, its radius × scale ([`BARE_SPHERE_RADIUS`] where
/// the definition gives none).
pub fn bounding_sphere(game: GameId, placement: &Placement) -> ([f32; 3], f32) {
    let transform = placement_transform_of(game, placement);
    match placement.bounds {
        Some((offset, radius)) if radius > 0.0 => (transform_point(&transform, offset.to_array()), radius * placement.scale_or_one()),
        Some((offset, _)) => (transform_point(&transform, offset.to_array()), BARE_SPHERE_RADIUS),
        None => (placement.position.to_array(), BARE_SPHERE_RADIUS),
    }
}

/// A placement's handle: its three axes from its origin, as long as its
/// bounding radius (within 0.25 and 2 wu).
pub fn marker_handle(lines: &mut OverlayLines, game: GameId, placement: &Placement) {
    let transform = placement_transform_of(game, placement);
    let origin = placement.position.to_array();
    let length = bounding_sphere(game, placement).1.clamp(0.25, 2.0);
    for (axis, colour) in HANDLE_COLOURS.iter().enumerate() {
        let mut unit = [0.0; 3];
        unit[axis] = 1.0;
        let d = transform_vector(&transform, unit);
        let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
        lines.line(origin, std::array::from_fn(|k| origin[k] + d[k] / norm * length), *colour);
    }
}

/// An object's debug name as `object_render_debug_internal` writes it: its
/// name (`"%s|n"`) when it has one, then its definition's stripped path and
/// group (`"%s.%s|n"`).
pub fn object_label_text(name: Option<&str>, definition: Option<(&str, &str)>) -> Option<String> {
    let mut lines = Vec::new();
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        lines.push(name.to_owned());
    }
    if let Some((group, path)) = definition {
        let stripped = path.rsplit(['\\', '/']).next().unwrap_or(path);
        lines.push(format!("{stripped}.{group}"));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

// ---------------------------------------------------------------------------
// Collision and physics models

/// Where the kit's tags are, for the debug models' read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitRoots {
    pub tags_root: PathBuf,
    pub definitions_root: PathBuf,
    pub game: GameId,
}

/// One definition's collision and physics edges, in object space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelLines {
    pub collision: Vec<[[f32; 3]; 2]>,
    pub physics: Vec<[[f32; 3]; 2]>,
}

/// Which model of a definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelPart {
    Collision,
    Physics,
}

impl ModelPart {
    pub fn colour(self) -> [u8; 4] {
        match self {
            ModelPart::Collision => COLLISION_COLOUR,
            ModelPart::Physics => PHYSICS_COLOUR,
        }
    }

    fn edges(self, model: &ModelLines) -> &[[[f32; 3]; 2]] {
        match self {
            ModelPart::Collision => &model.collision,
            ModelPart::Physics => &model.physics,
        }
    }
}

/// The debug models of a level's definitions, by `(group, lower-case path)`.
#[derive(Clone, Debug, Default)]
pub struct DebugModels {
    by_definition: HashMap<(String, String), ModelLines>,
    /// What could not be read, for the log.
    pub notes: Vec<String>,
}

impl DebugModels {
    pub fn of(&self, group: &str, path: &str) -> Option<&ModelLines> {
        self.by_definition.get(&(group.to_owned(), path.to_ascii_lowercase()))
    }

    pub fn insert(&mut self, group: &str, path: &str, lines: ModelLines) {
        self.by_definition.insert((group.to_owned(), path.to_ascii_lowercase()), lines);
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn len(&self) -> usize {
        self.by_definition.len()
    }

}

/// Every shown placement's `part` edges, placed.
pub fn model_lines(lines: &mut OverlayLines, scope: &ObjectScope<'_>, models: &DebugModels, part: ModelPart) {
    for (_, placement) in scope.shown() {
        let Some(model) = placement.definition.as_ref().and_then(|d| models.of(&d.group, &d.path)) else { continue };
        let edges = part.edges(model);
        if edges.is_empty() {
            continue;
        }
        let transform = placement_transform_of(scope.game, placement);
        for [a, b] in edges {
            lines.line(transform_point(&transform, *a), transform_point(&transform, *b), part.colour());
        }
    }
}

enum ModelsLoad {
    Reading(Receiver<DebugModels>),
    Read(Arc<DebugModels>),
}

/// What the placed lines of one part were built for.
#[derive(Clone, Debug, PartialEq)]
struct PlacedKey {
    level: u64,
    /// The models, held by address (`lights::Pinned`): a new read is a new
    /// key.
    models: super::lights::Pinned,
    part: ModelPart,
    only_selected: bool,
    selection: Selection,
    hidden: BTreeSet<&'static str>,
}

/// The tab's debug models: the read for a level, and each part's placed
/// lines (rebuilt only when what they read changes, though the kinds run
/// every frame).
#[derive(Clone, Default)]
pub struct DebugModelsState {
    load: Option<(u64, Arc<Mutex<ModelsLoad>>)>,
    placed: Vec<(PlacedKey, Arc<OverlayLines>)>,
}

/// The tab's read models for `level`, once the read is done.
fn read_models(ctx: &egui::Context, tab_key: &str, level: u64) -> Option<Arc<DebugModels>> {
    let slot = with_tab_state::<DebugModelsState, _>(ctx, tab_key, |state| state.load.clone())?;
    if slot.0 != level {
        return None;
    }
    match &*slot.1.lock().unwrap_or_else(PoisonError::into_inner) {
        ModelsLoad::Read(models) => Some(Arc::clone(models)),
        ModelsLoad::Reading(_) => None,
    }
}

fn build_models(cx: &OverlayCx<'_>, out: &mut OverlayOut, part: ModelPart) {
    let Some(models) = read_models(cx.ctx, cx.tab_key, cx.loaded.id) else { return };
    let key = PlacedKey {
        level: cx.loaded.id,
        models: super::lights::Pinned::of(&models),
        part,
        only_selected: cx.is_on(ONLY_SELECTED),
        selection: if cx.is_on(ONLY_SELECTED) { cx.selection.clone() } else { Selection::new() },
        hidden: cx.hidden_nodes.clone(),
    };
    let cached = with_tab_state::<DebugModelsState, _>(cx.ctx, cx.tab_key, |state| state.placed.iter().find(|(k, _)| *k == key).map(|(_, lines)| Arc::clone(lines)));
    let lines = match cached {
        Some(lines) => lines,
        None => {
            let mut lines = OverlayLines::default();
            with_scope(cx, |scope| model_lines(&mut lines, scope, &models, part));
            let lines = Arc::new(lines);
            let stored = Arc::clone(&lines);
            with_tab_state::<DebugModelsState, _>(cx.ctx, cx.tab_key, move |state| {
                state.placed.retain(|(k, _)| k.part != key.part);
                state.placed.push((key, stored));
            });
            lines
        }
    };
    out.lines.extend(&lines);
}

/// Start, and take, the read of the level's collision and physics models:
/// the panel calls it each frame. Nothing happens unless one of the two
/// kinds is on; the first frame one is, the read starts on a worker from
/// the kit `roots` names (called only then), and the frame it finishes
/// the kinds draw (the worker repaints). What did not read goes to the log.
pub fn service_debug_models(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, roots: impl FnOnce() -> Option<KitRoots>) {
    if !is_on(ctx, tab_key, COLLISION_MODELS) && !is_on(ctx, tab_key, PHYSICS_MODELS) {
        return;
    }
    let slot = with_tab_state::<DebugModelsState, _>(ctx, tab_key, |state| state.load.clone());
    let slot = match slot {
        Some((level, slot)) if level == loaded.id => slot,
        _ => {
            let Some(roots) = roots() else { return };
            let definitions = distinct_definitions(&loaded.level.scenario.placements);
            let (tx, rx) = std::sync::mpsc::channel();
            crate::app::shell::spawn_worker(&tx, ctx, move || read_debug_models(&roots, &definitions), |panic| DebugModels {
                notes: vec![format!("the collision and physics read panicked: {panic}")],
                ..DebugModels::default()
            });
            let slot = Arc::new(Mutex::new(ModelsLoad::Reading(rx)));
            let stored = Arc::clone(&slot);
            let level = loaded.id;
            with_tab_state::<DebugModelsState, _>(ctx, tab_key, move |state| *state = DebugModelsState { load: Some((level, stored)), placed: Vec::new() });
            slot
        }
    };
    let mut load = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let ModelsLoad::Reading(rx) = &*load else { return };
    let read = match rx.try_recv() {
        Ok(models) => models,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => DebugModels { notes: vec!["the collision and physics read ended without a result".to_owned()], ..DebugModels::default() },
    };
    for note in &read.notes {
        crate::app::model_preview::next::host::sidebar::log::push(ctx, tab_key, crate::app::model_preview::next::host::sidebar::LogLevel::Warning, note.as_str());
    }
    *load = ModelsLoad::Read(Arc::new(read));
    ctx.request_repaint();
}

/// The placements' definitions, each once (paths compared without case).
pub fn distinct_definitions(placements: &[Placement]) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    placements
        .iter()
        .filter_map(|p| p.definition.as_ref())
        .filter(|d| seen.insert((d.group.clone(), d.path.to_ascii_lowercase())))
        .map(|d| (d.group.clone(), d.path.clone()))
        .collect()
}

/// Read each definition's collision and physics models (the object
/// preview's geometry, posed on the model's bind pose) as edges.
pub fn read_debug_models(roots: &KitRoots, definitions: &[(String, String)]) -> DebugModels {
    use crate::app::model_preview::load::TagReader;
    use crate::app::model_preview::load::overlays::{OverlaySkeleton, hlmt_collision_overlay, hlmt_physics_overlay};
    let provider = crate::core::source::store::loose_tags(&roots.tags_root, roots.game, &roots.definitions_root);
    let source = crate::core::source::TagSource::LooseFolder {
        root: roots.tags_root.clone(),
        game: Some(roots.game),
        definitions_root: roots.definitions_root.clone(),
    };
    let reader = TagReader::new(&source);
    let mut models = DebugModels::default();
    for (group, path) in definitions {
        let object = match provider.read_tag(group, path) {
            Ok(tag) => tag,
            Err(error) => {
                models.notes.push(format!("debug objects: {path}.{group} did not read: {error:?}"));
                continue;
            }
        };
        let mut lines = ModelLines::default();
        if roots.game == GameId::HaloCe {
            match crate::app::model_preview::ce::overlays::halo1_object_collision_overlay(&object, &reader) {
                Ok(Some(preview)) => lines.collision = preview_edges(&preview),
                Ok(None) => {}
                Err(error) => models.notes.push(format!("debug objects: {error}")),
            }
            // Halo CE's `physics` (`phys`) holds mass points, no shapes: no
            // physics model to draw.
        } else if let Some(model) = crate::app::editor::object_reference(&object, "model").filter(|p| !p.is_empty()) {
            match reader.load(&model, "model", *b"hlmt") {
                Ok(model_tag) => {
                    let skeleton = OverlaySkeleton::new();
                    match hlmt_collision_overlay(&model_tag, &reader, &skeleton) {
                        Ok(Some(preview)) => lines.collision = preview_edges(&preview),
                        Ok(None) => {}
                        Err(error) => models.notes.push(format!("debug objects: {error}")),
                    }
                    match hlmt_physics_overlay(&model_tag, &reader, &skeleton) {
                        Ok(Some(preview)) => lines.physics = preview_edges(&preview),
                        Ok(None) => {}
                        Err(error) => models.notes.push(format!("debug objects: {error}")),
                    }
                }
                Err(error) => models.notes.push(format!("debug objects: {model}.model did not read: {error}")),
            }
        }
        models.insert(group, path, lines);
    }
    models
}

/// A derived preview's edges: each triangle batch's edges once (one
/// permutation per region: `default` where it has one, else the first), each
/// line batch's pairs; faces another batch outlines are skipped.
pub(crate) fn preview_edges(preview: &blam_sim::models::models::LoadedRenderModel) -> Vec<[[f32; 3]; 2]> {
    use blam_sim::models::models::BatchOutline;
    let mut chosen: HashMap<&str, &str> = HashMap::new();
    for batch in &preview.batches {
        let entry = chosen.entry(batch.region_name.as_str()).or_insert(batch.permutation_name.as_str());
        if batch.permutation_name == "default" {
            *entry = "default";
        }
    }
    let position = |i: u32| preview.vertices.get(i as usize).map(|v| v.position);
    let key = |p: [f32; 3]| p.map(|v| (v * 1.0e4).round() as i64);
    let mut seen: HashSet<([i64; 3], [i64; 3])> = HashSet::new();
    let mut edges = Vec::new();
    let mut push = |a: [f32; 3], b: [f32; 3], edges: &mut Vec<[[f32; 3]; 2]>| {
        let (ka, kb) = (key(a), key(b));
        if ka == kb {
            return;
        }
        if seen.insert(if ka <= kb { (ka, kb) } else { (kb, ka) }) {
            edges.push([a, b]);
        }
    };
    for batch in &preview.batches {
        if chosen.get(batch.region_name.as_str()) != Some(&batch.permutation_name.as_str()) {
            continue;
        }
        let start = batch.index_start as usize;
        let end = (start + batch.index_count as usize).min(preview.indices.len());
        let Some(indices) = preview.indices.get(start..end) else { continue };
        match batch.outline {
            BatchOutline::Hidden => {}
            BatchOutline::Lines => {
                for pair in indices.as_chunks::<2>().0 {
                    if let (Some(a), Some(b)) = (position(pair[0]), position(pair[1])) {
                        push(a, b, &mut edges);
                    }
                }
            }
            BatchOutline::Triangles => {
                for tri in indices.as_chunks::<3>().0 {
                    let [Some(a), Some(b), Some(c)] = [position(tri[0]), position(tri[1]), position(tri[2])] else { continue };
                    push(a, b, &mut edges);
                    push(b, c, &mut edges);
                    push(c, a, &mut edges);
                }
            }
        }
    }
    edges
}

// ---------------------------------------------------------------------------
// The View menu's layer rows under Sapien's names

/// View > Don't draw objects / Draw transparent geometry: C2's Objects and
/// Transparents layers (C2's menu calls it; its body has the layer rows).
pub fn layers_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::View {
        return;
    }
    let mut layers = cx.view.layers;
    layer_toggles(ui, &mut layers);
    cx.view.layers = layers;
}

/// Sapien's names for two layers: Don't draw objects is the Objects layer
/// off, Draw transparent geometry the Transparents layer on.
pub fn layer_toggles(ui: &mut egui::Ui, layers: &mut LevelLayers) {
    let mut hide_objects = !layers.shown(Layer::Objects);
    if ui.baboon_checkbox(&mut hide_objects, "Don't draw objects").changed() {
        layers.set(Layer::Objects, !hide_objects);
    }
    let mut transparents = layers.shown(Layer::Transparents);
    if ui.baboon_checkbox(&mut transparents, "Draw transparent geometry").changed() {
        layers.set(Layer::Transparents, transparents);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;
    use blam_sim::visibility::visibility_collection::FadeRange;
    use blam_render::render::render_instance::InstanceLighting;
    use blam_render::render::render_mesh::MeshId;
    use blam_render::render::render_instance::PickId;
    use blam_render::render::StageDesc;
    use blam_render::render::StageView;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::objects::object_placement::CreatedObject;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_tags::math::RealPoint3d;

    fn placement(kind: ObjectType, block_index: u32, at: [f32; 3]) -> Placement {
        Placement {
            kind,
            definition: None,
            name: None,
            position: RealPoint3d { x: at[0], y: at[1], z: at[2] },
            rotation: Default::default(),
            scale: 1.0,
            flags: Default::default(),
            stored_can_attach: Default::default(),
            manual_bsps: Default::default(),
            origin_bsp: None,
            unique_id: 0,
            source: PlacementSource::Scenario,
            editor_folder: None,
            parent: None,
            variant: None,
            change_colors: None,
            device: None,
            multiplayer: None,
            id_source: None,
            bsp_policy: Default::default(),
            block_index,
            bounds: None,
        }
    }

    fn instance(tags: DrawableTags, pick: PickId) -> Instance {
        Instance {
            mesh: MeshId(0),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick,
        }
    }

    /// Three scenery placements, their objects 0..3; the scene: a structure
    /// instance (0), object 0's mesh (1) and shadow copy (2), object 1 (3),
    /// object 2 (4), a boid no placement made (5), a sky with an object pick
    /// (6).
    fn fixture() -> (Vec<Placement>, Scene, PlacementIndex) {
        let placements: Vec<Placement> = (0..3).map(|i| placement(ObjectType::Scenery, i, [i as f32 * 10.0, 0.0, 0.0])).collect();
        let created: Vec<CreatedObject> = (0..3).map(|i| CreatedObject { placement: i, bsps: Default::default(), device_position: None }).collect();
        let scene = Scene {
            instances: vec![
                instance(DrawableTags::STRUCTURE, PickId::instance(0)),
                instance(DrawableTags::OBJECT, PickId::object(0)),
                instance(DrawableTags::SHADOW_CASTER, PickId::object(0)),
                instance(DrawableTags::OBJECT, PickId::object(1)),
                instance(DrawableTags::OBJECT, PickId::object(2)),
                instance(DrawableTags::OBJECT, PickId::object(3)),
                instance(DrawableTags::SKY, PickId::object(4)),
            ],
            ..Scene::default()
        };
        let by_placement = vec![Some(0), Some(1), Some(2), None, None];
        let index = PlacementIndex::from_parts(&created, &placements, &by_placement, &scene);
        (placements, scene, index)
    }

    fn all_visible(scene: &Scene) -> VisibleSet {
        VisibleSet { instances: (0..scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
    }

    fn object_instances(scene: &Scene, visible: &VisibleSet) -> Vec<u32> {
        visible.instances.iter().map(|&(i, _)| i).filter(|&i| is_object_instance(&scene.instances[i as usize])).collect()
    }

    fn no_hiding(_: &SubjectRef) -> bool {
        false
    }

    /// Only draw selected items leaves exactly the selection's object
    /// instances (its shadow copy too) and every non-object instance; an
    /// empty selection draws no objects (the control), and nothing selected
    /// changes structure or the sky.
    #[test]
    fn only_selected_leaves_exactly_the_selections_instances() {
        let (placements, scene, index) = fixture();
        let first = SubjectRef::of_placement(&placements[0]);
        let selection = Selection::single(first);
        let mut visible = all_visible(&scene);
        ObjectFilter::new(&scene, &index, &selection).filter_visible(&mut visible);
        let mut expected: Vec<u32> = index.instances_of(&first).to_vec();
        expected.sort();
        assert_eq!(object_instances(&scene, &visible), expected);
        assert_eq!(expected, vec![1, 2]);
        let kept: Vec<u32> = visible.instances.iter().map(|&(i, _)| i).collect();
        assert_eq!(kept, vec![0, 1, 2, 6], "structure and the sky stay");

        // Control: nothing selected, no object drawn; structure and sky stay.
        let mut visible = all_visible(&scene);
        ObjectFilter::new(&scene, &index, &Selection::new()).filter_visible(&mut visible);
        assert!(object_instances(&scene, &visible).is_empty());
        assert_eq!(visible.instances.iter().map(|&(i, _)| i).collect::<Vec<_>>(), vec![0, 6]);

        // Two selected: both their instances, not the third's.
        let two = Selection::from_subjects([SubjectRef::of_placement(&placements[1]), SubjectRef::of_placement(&placements[2])]);
        let mut visible = all_visible(&scene);
        ObjectFilter::new(&scene, &index, &two).filter_visible(&mut visible);
        assert_eq!(object_instances(&scene, &visible), vec![3, 4]);
    }

    /// The filter runs only while the tab's Only draw selected items kind
    /// is on (the control: off, nothing leaves).
    #[test]
    fn the_filter_follows_the_tabs_toggle() {
        let (placements, scene, index) = fixture();
        let selection = Selection::single(SubjectRef::of_placement(&placements[0]));
        let ctx = egui::Context::default();
        let mut visible = all_visible(&scene);
        let mut frame = FrameDesc::default();
        apply_object_filter(&ctx, "t", &scene, &index, &selection, &mut visible, &mut frame);
        assert_eq!(visible.instances.len(), scene.instances.len());
        let kind = super::super::kind(ONLY_SELECTED.0).expect("the kind is registered");
        with_overlay_state(&ctx, "t", |state| state.set_on(kind, true));
        apply_object_filter(&ctx, "t", &scene, &index, &selection, &mut visible, &mut frame);
        assert_eq!(visible.instances.iter().map(|&(i, _)| i).collect::<Vec<_>>(), vec![0, 1, 2, 6]);
    }

    /// A per-view stage's own set loses the hidden objects too; a stage
    /// without its own set is untouched.
    #[test]
    fn only_selected_filters_the_stage_views() {
        let (placements, scene, index) = fixture();
        let selection = Selection::single(SubjectRef::of_placement(&placements[1]));
        let own = StageView { view: Default::default(), visible: Some(all_visible(&scene)), viewport: None };
        let mut frame = FrameDesc { stages: vec![StageDesc { name: "shadow", view: Some(Arc::new(own)), ..StageDesc::default() }, StageDesc::default()], ..FrameDesc::default() };
        ObjectFilter::new(&scene, &index, &selection).filter_frame(&mut frame);
        let kept: Vec<u32> = frame.stages[0].view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|&(i, _)| i).collect()).unwrap_or_default();
        assert_eq!(kept, vec![0, 3, 6]);
        assert!(frame.stages[1].view.is_none());
    }

    /// The bounding sphere sits at the definition's offset placed by the
    /// placement and grows with its scale; a radius of 0 draws Sapien's
    /// 0.25 (the control), and the drawn circles lie at that radius.
    #[test]
    fn bounding_spheres_take_the_definition_offset_and_scale() {
        let mut p = placement(ObjectType::Scenery, 0, [10.0, 0.0, 5.0]);
        p.scale = 2.0;
        p.bounds = Some((RealPoint3d { x: 1.0, y: 0.0, z: 0.0 }, 3.0));
        let (centre, radius) = bounding_sphere(GameId::Halo3, &p);
        assert!((centre[0] - 12.0).abs() < 1e-4 && centre[1].abs() < 1e-4 && (centre[2] - 5.0).abs() < 1e-4, "{centre:?}");
        assert_eq!(radius, 6.0);
        p.bounds = Some((RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, 0.0));
        assert_eq!(bounding_sphere(GameId::Halo3, &p).1, BARE_SPHERE_RADIUS);
        let mut lines = OverlayLines::default();
        debug_sphere(&mut lines, [1.0, 2.0, 3.0], 4.0, SPHERE_COLOUR);
        assert_eq!(lines.len(), 3 * CIRCLE_DIVISIONS);
        for v in &lines.vertices {
            let d: f32 = (0..3).map(|k| (v.position[k] - [1.0, 2.0, 3.0][k]).powi(2)).sum::<f32>().sqrt();
            assert!((d - 4.0).abs() < 1e-4);
        }
    }

    /// The overlays skip what the hierarchy hides and follow Only draw
    /// selected items; marker handles draw on ODST and not on Halo 3 (the
    /// control: Halo 3's page lacks it).
    #[test]
    fn overlays_follow_the_hierarchy_and_the_selection() {
        let (placements, _, index) = fixture();
        let selection = Selection::single(SubjectRef::of_placement(&placements[2]));
        let hide_scenery = |s: &SubjectRef| matches!(s, SubjectRef::Placement { kind: ObjectType::Scenery, .. });
        let scope = |game, only_selected, hides: &'static dyn Fn(&SubjectRef) -> bool| ObjectScope { game, placements: &placements, index: &index, selection: &selection, only_selected, hides };
        let spheres = |scope: &ObjectScope<'_>| {
            let mut lines = OverlayLines::default();
            bounding_spheres(&mut lines, scope);
            lines.len()
        };
        assert_eq!(spheres(&scope(GameId::Halo3, false, &no_hiding)), 3 * 3 * CIRCLE_DIVISIONS);
        let hidden = ObjectScope { hides: &hide_scenery, ..scope(GameId::Halo3, false, &no_hiding) };
        assert_eq!(spheres(&hidden), 0, "the hierarchy hides scenery");
        assert_eq!(spheres(&scope(GameId::Halo3, true, &no_hiding)), 3 * CIRCLE_DIVISIONS);
        let handles = |scope: &ObjectScope<'_>| {
            let mut lines = OverlayLines::default();
            marker_handles(&mut lines, scope);
            lines.len()
        };
        assert_eq!(handles(&scope(GameId::Halo3Odst, false, &no_hiding)), 9);
        assert_eq!(handles(&scope(GameId::Halo3, false, &no_hiding)), 0);
    }

    /// Collision edges are placed by the placement; physics are their own.
    #[test]
    fn debug_models_are_placed_at_their_placements() {
        let (mut placements, _, _) = fixture();
        placements[0].definition = Some(blam_sim::tag_files::TagRef { group: "scenery".into(), path: "a\\Rock".into() });
        let created = vec![CreatedObject { placement: 0, bsps: Default::default(), device_position: None }];
        let index = PlacementIndex::from_parts(&created, &placements, &[Some(0)], &Scene::default());
        let mut models = DebugModels::default();
        models.insert("scenery", "a\\rock", ModelLines { collision: vec![[[0.0; 3], [1.0, 0.0, 0.0]]], physics: vec![[[0.0; 3], [0.0, 0.0, 1.0]], [[0.0; 3], [0.0, 1.0, 0.0]]] });
        let selection = Selection::new();
        let scope = ObjectScope { game: GameId::Halo3, placements: &placements, index: &index, selection: &selection, only_selected: false, hides: &no_hiding };
        let mut lines = OverlayLines::default();
        model_lines(&mut lines, &scope, &models, ModelPart::Collision);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines.vertices[1].position, [1.0, 0.0, 0.0]);
        assert_eq!(lines.vertices[0].colour, COLLISION_COLOUR);
        let mut physics = OverlayLines::default();
        model_lines(&mut physics, &scope, &models, ModelPart::Physics);
        assert_eq!(physics.len(), 2);
        assert_eq!(physics.vertices[0].colour, PHYSICS_COLOUR);
    }

    /// Sapien's name text: the name, then the stripped definition and group;
    /// an unnamed object shows only its definition. The labels are the
    /// shown placements', at their origins.
    #[test]
    fn names_read_as_sapien_writes_them() {
        assert_eq!(object_label_text(Some("hog_1"), Some(("vehicle", "objects\\vehicles\\warthog\\warthog"))).as_deref(), Some("hog_1\nwarthog.vehicle"));
        assert_eq!(object_label_text(None, Some(("scenery", "a\\b\\rock"))).as_deref(), Some("rock.scenery"));
        assert_eq!(object_label_text(Some(""), None), None);
        let (mut placements, _, index) = fixture();
        placements[1].definition = Some(blam_sim::tag_files::TagRef { group: "scenery".into(), path: "a\\rock".into() });
        placements[1].name = Some(0);
        let object_names = vec![blam_sim::scenario::scenario::ObjectName { name: "rock_a".into(), placement: Some(1) }];
        let selection = Selection::new();
        let scope = ObjectScope { game: GameId::Halo3, placements: &placements, index: &index, selection: &selection, only_selected: false, hides: &no_hiding };
        let mut out = OverlayOut::default();
        names(&mut out, &scope, &object_names);
        assert_eq!(out.labels.len(), 1, "the two without a name or definition have no text");
        assert_eq!((out.labels[0].text.as_str(), out.labels[0].at), ("rock_a\nrock.scenery", [10.0, 0.0, 0.0]));
    }

    /// A triangle batch gives its three edges once each though two
    /// triangles share one; a second permutation of the region is left out.
    #[test]
    fn preview_edges_are_unique_and_one_permutation() {
        use blam_sim::models::models::LoadedRenderModel;
        use blam_sim::models::models::{RenderModelBatch, RenderModelVertex};
        let mut preview = LoadedRenderModel::default();
        for p in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]] {
            preview.vertices.push(RenderModelVertex { position: p, ..Default::default() });
        }
        preview.indices = vec![0, 1, 2, 1, 3, 2, 0, 1, 3];
        preview.batches.push(RenderModelBatch { region_name: "r".into(), permutation_name: "default".into(), index_start: 0, index_count: 6, ..Default::default() });
        preview.batches.push(RenderModelBatch { region_name: "r".into(), permutation_name: "broken".into(), index_start: 6, index_count: 3, ..Default::default() });
        assert_eq!(preview_edges(&preview).len(), 5);
    }

    /// Every kind sits on C2 and the handles only in the games whose page
    /// has them.
    #[test]
    fn the_kinds_are_on_the_layers_card() {
        assert!(KINDS.iter().all(|k| k.card == CardId::LAYERS));
        let handles = KINDS.iter().find(|k| k.key == MARKER_HANDLES).expect("the handles kind");
        assert!(handles.games.contains(GameId::Halo3Odst) && !handles.games.contains(GameId::Halo3));
    }
}
