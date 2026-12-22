//! Retained overlay pieces and their background reads, owned by the level tab.

pub mod labels;
pub mod occlusion;
pub mod markers;
pub mod ai;
pub mod structure;
pub mod lights;
pub mod sound;
pub mod objects;
pub mod ruler;
pub mod grid;
pub mod outside_bsp;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_debug::{OverlayInput, OverlayLines, OverlayMesh};
use blam_render::render::render_debug_structure::DebugColor;
use blam_render::render::render_picking::AnalyticSubject;
use blam_render::render::render_scene_patch::PlacementPose;
use blam_render::render::render_world::WorldRef;
use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::render::render_view::View;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectOrientation, SubjectRef, SubjectTable};
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::game::{GameId, GameSet};
use blam_tags::math::RealPoint3d;
use eframe::egui;

use crate::app::audio::scene::SceneView;
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::camera::Focus;
use crate::app::model_preview::next::editor::{catalog, selection_overlay};
use crate::app::model_preview::next::editor::selection::Selection;
use crate::app::model_preview::next::editor::sync::{LiveSync, ShownLevel};
use crate::app::model_preview::next::host::sidebar::hierarchy::HierarchyState;
use crate::app::model_preview::next::host::sidebar::{CardCx, CardId, ToolbarMenu, go_to};
use crate::app::ui_kit::CheckboxUi as _;

pub use blam_render::render::render_debug_commands::{FrameOverlay, LabelRole, MARKER_HALF, OverlayOut, WorldLabel};
use blam_render::render::render_debug_commands::{KeptOverlay, compose};
pub use lights::lighting;
pub use sound::sound;
pub use structure::palette_table;

// ---------------------------------------------------------------------------
// Card ids: kinds name their card without importing it.

/// C8 Netgame / MP (P2-A).
pub const CARD_NETGAME: CardId = CardId("netgame");
/// C9 Volumes (P2-A).
pub const CARD_VOLUMES: CardId = CardId("volumes");
/// C10 Cinematics (P2-A).
pub const CARD_CINEMATICS: CardId = CardId("cinematics");
/// C11 AI layout (P2-B).
pub const CARD_AI: CardId = CardId("ai");
/// C12 AI Objectives (P2-B; P1-D's `ToolCard` string).
pub const CARD_AI_OBJECTIVES: CardId = CardId("ai_objectives");
/// C14 Clusters & structure debug (P2-C; P1-D's `ToolCard` string).
pub const CARD_CLUSTERS: CardId = CardId("clusters");
/// C15 Lighting (P2-D).
pub const CARD_LIGHTING: CardId = CardId("lighting");
/// C16 Sound (P2-D).
pub const CARD_SOUND: CardId = CardId("sound");
/// C17 Comments (P2-A).
pub const CARD_COMMENTS: CardId = CardId("comments");
/// C18 Measure (P2-E; P1-D's `ToolCard` string).
pub const CARD_MEASURE: CardId = CardId("measure");

// ---------------------------------------------------------------------------
// Kinds

/// A kind's stable key: the tab's toggles, the View menu and
/// `BABOON_LEVEL_OVERLAYS` name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OverlayKey(pub &'static str);

/// Appends a kind's lines, labels and markers.
pub type BuildFn = fn(&OverlayTab, &OverlayCx<'_>, &mut OverlayOut);

/// One overlay.
#[derive(Clone, Copy)]
pub struct OverlayKind {
    pub key: OverlayKey,
    /// The checkbox's text.
    pub label: &'static str,
    /// The card whose body shows its checkbox (and groups it in the View
    /// menu).
    pub card: CardId,
    pub games: GameSet,
    pub default_on: bool,
    /// Has a per-view piece.
    pub dynamic: bool,
    pub build: BuildFn,
}

impl std::fmt::Debug for OverlayKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayKind").field("key", &self.key).field("card", &self.card).finish_non_exhaustive()
    }
}

/// Every package's kinds, in the order they draw (later ones on top).
pub const REGISTRY: &[&[OverlayKind]] = &[
    markers::KINDS,
    ai::KINDS,
    structure::KINDS,
    lights::KINDS,
    sound::KINDS,
    objects::KINDS,
    ruler::KINDS,
    grid::KINDS,
];

/// Every kind, in [`REGISTRY`] order.
pub fn kinds() -> impl Iterator<Item = &'static OverlayKind> {
    REGISTRY.iter().flat_map(|kinds| kinds.iter())
}

/// The kind of `key`.
pub fn kind(key: &str) -> Option<&'static OverlayKind> {
    kinds().find(|kind| kind.key.0 == key)
}

/// The kinds `game` has.
pub fn kinds_for(game: GameId) -> impl Iterator<Item = &'static OverlayKind> {
    kinds().filter(move |kind| kind.games.contains(game))
}

/// The kinds `game` has whose checkbox is on `card`.
pub fn kinds_of_card(card: CardId, game: Option<GameId>) -> impl Iterator<Item = &'static OverlayKind> {
    kinds().filter(move |kind| kind.card == card && kind.games.admits(game))
}

// ---------------------------------------------------------------------------
// Per-tab state

/// The tab's overlay choices.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayState {
    /// Kinds the user turned on or off; the rest are as they start.
    pub on: BTreeMap<OverlayKey, bool>,
    /// Draw the labels.
    pub labels: bool,
    /// Draw the overlays' hidden parts faint. Off by default: Sapien's debug
    /// geometry is depth tested with no see-through pass (Halo 2 Sapien's
    /// `rasterizer_debug_begin` `0xA95B30`, reached from `render_debug_begin`
    /// `0x7FB7F0` and per cached entry in `0x7FC3B0`, sets `ZENABLE` 1 and
    /// `ZFUNC` `LESSEQUAL` for its opaque and its blended states alike). Its
    /// strings at points (`0x7FC3B0` case 10) are 2D text, not depth tested,
    /// as the labels here are.
    pub see_through: bool,
    /// The engine's creation options the level loads with: the game-mode
    /// filter (C8, P2-A), not-automatically-created objects (C2, P2-E).
    pub creation: CreationOptions,
    /// Halo 4's Infinity mission (`None`: Sapien's "No Mission").
    pub mission: Option<u32>,
}

impl Default for OverlayState {
    fn default() -> Self {
        OverlayState { on: BTreeMap::new(), labels: true, see_through: false, creation: CreationOptions::default(), mission: None }
    }
}

impl OverlayState {
    pub fn is_on(&self, kind: &OverlayKind) -> bool {
        self.on.get(&kind.key).copied().unwrap_or(kind.default_on)
    }

    pub fn set_on(&mut self, kind: &OverlayKind, on: bool) {
        if on == kind.default_on {
            self.on.remove(&kind.key);
        } else {
            self.on.insert(kind.key, on);
        }
    }

    /// Every kind off but `keys` (the shot's choice).
    #[cfg(test)]
    pub fn only(keys: &[OverlayKey]) -> OverlayState {
        let mut state = OverlayState::default();
        for kind in kinds() {
            state.set_on(kind, keys.contains(&kind.key));
        }
        state
    }
}

#[derive(Default)]
pub struct OverlayTab {
    pub state: OverlayState,
    pub grid: grid::GridState,
    pub ruler: ruler::RulerState,
    pub structure: structure::StructureSettings,
    pub encounter: ai::EncounterFocus,
    pub objective: ai::ObjectiveHighlight,
    pub task_areas: ai::TaskAreaTypes,
    pub area_zone: ai::AreaZoneFilter,
    kept: HashMap<(OverlayKey, Option<ViewId>), CachedPiece>,
    panes: HashMap<ViewId, PaneOverlays>,
    revision: u64,
    reads: Reads,
}

impl OverlayTab {
    pub fn is_on(&self, key: OverlayKey) -> bool {
        kind(key.0).is_some_and(|kind| self.state.is_on(kind))
    }
}

pub struct OverlayCx<'a> {
    pub ctx: &'a egui::Context,
    pub game: GameId,
    pub shown: &'a ShownLevel,
    pub world: WorldRef<'a>,
    pub live: &'a LiveSync,
    pub tags: &'a TagKit,
    pub selection: &'a Selection,
    pub hover: Option<SubjectRef>,
    pub hidden: &'a HierarchyState,
    pub view_id: ViewId,
    pub view: &'a View,
    pub pointer: Option<[f32; 3]>,
    pub color: Option<DebugColor>,
    pub sound: Option<Arc<SceneView>>,
}

impl OverlayCx<'_> {
    pub fn hides(&self, subject: &SubjectRef) -> bool {
        catalog::row_of_subject(self.game, subject).is_some_and(|row| self.hidden.is_hidden(self.game, row.key))
    }

    fn subjects(&self) -> &SubjectTable {
        &self.shown.level.scenario.subjects
    }

    fn elements(&self, id: SubjectBlockId) -> &[SubjectElement] {
        self.subjects().block(id).map_or(&[], |block| &block.elements)
    }

    fn placed_element(&self, id: SubjectBlockId, element: &SubjectElement) -> Option<SubjectElement> {
        let pose = self.live.pose_of(&SubjectRef::element(element.source, id, element.index))?;
        let offset = blam_tags::math::real_math::minus(pose.position, element.position.to_array());
        let mut element = element.clone();
        let [x, y, z] = pose.position;
        element.position = RealPoint3d { x, y, z };
        match &mut element.shape {
            blam_sim::scenario::scenario_subjects::SubjectShape::Sector { points, .. }
            | blam_sim::scenario::scenario_subjects::SubjectShape::Polygon { points, .. } => {
                for point in points {
                    point.x += offset[0];
                    point.y += offset[1];
                    point.z += offset[2];
                }
            }
            _ => {}
        }
        element.orientation = SubjectOrientation::Euler(pose.rotation);
        Some(element)
    }
}

pub struct OverlayDataCx<'a> {
    pub ctx: &'a egui::Context,
    pub shown: &'a ShownLevel,
    pub tags: &'a TagKit,
}

struct Read<T> {
    generation: Option<u64>,
    job: Option<LoadJob<T>>,
    data: Option<Arc<T>>,
    note: Option<String>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self { generation: None, job: None, data: None, note: None }
    }
}

impl<T: Send + Sync + 'static> Read<T> {
    fn service(&mut self, cx: &OverlayDataCx<'_>, work: impl FnOnce(&ShownLevel, &Tags) -> Result<T, LoadError> + Send + 'static) {
        if self.generation != Some(cx.shown.generation) {
            let shown = ShownLevel { level: Arc::clone(&cx.shown.level), index: Arc::clone(&cx.shown.index), generation: cx.shown.generation };
            let tags = cx.tags.tags();
            *self = Self {
                generation: Some(cx.shown.generation),
                job: Some(LoadJob::start(cx.ctx, JobKind::Small, true, move |job| {
                    job.cancel.watch(tags.view());
                    job.cancel.check()?;
                    let result = work(&shown, &tags);
                    job.cancel.check()?;
                    result
                })),
                data: None,
                note: None,
            };
        }
        if let Some(result) = self.job.as_mut().and_then(LoadJob::poll) {
            self.job = None;
            match result {
                Ok(data) => self.data = Some(Arc::new(data)),
                Err(LoadError::Failed(note)) => self.note = Some(note),
                Err(LoadError::Cancelled) => self.generation = None,
            }
        }
    }
}

#[derive(Default)]
struct Reads {
    generation: Option<u64>,
    lighting: Read<lights::LightingData>,
    sound: Read<sound::SoundData>,
    remastered: bool,
    scenario: Read<ai::ScenarioOverlayData>,
    markers: Read<markers::MarkerModels>,
    palettes: Read<structure::ClusterPaletteTable>,
    pathfinding: Read<structure::PathfindingData>,
    collision: Read<OverlayOut>,
    outline: Read<OverlayOut>,
    models: Read<objects::DebugModels>,
}

impl Reads {
    fn reset(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            *self = Self { generation: Some(generation), ..Self::default() };
        }
    }
}

#[derive(Clone, PartialEq, Default)]
struct SubjectKey {
    selection: Selection,
    hover: Option<SubjectRef>,
    hidden: BTreeSet<&'static str>,
    poses: Vec<(SubjectRef, PlacementPose)>,
}

impl SubjectKey {
    fn of(cx: &OverlayCx<'_>) -> Self {
        Self {
            selection: cx.selection.clone(),
            hover: cx.hover,
            hidden: cx.hidden.hidden.clone(),
            poses: cx.selection.iter().filter_map(|subject| Some((*subject, cx.live.pose_of(subject)?))).collect(),
        }
    }

    fn for_kind(&self, selection: bool, hover: bool) -> Self {
        Self {
            selection: if selection { self.selection.clone() } else { Selection::new() },
            hover: if hover { self.hover } else { None },
            hidden: self.hidden.clone(),
            poses: self.poses.clone(),
        }
    }

    fn matches(&self, before: &Self, selection: bool, hover: bool) -> bool {
        self.hidden == before.hidden && self.poses == before.poses
            && (!selection || self.selection == before.selection)
            && (!hover || self.hover == before.hover)
    }
}

#[derive(PartialEq)]
enum KindKey {
    Level,
    Subjects,
    Encounter(ai::EncounterFocus),
    Areas(ai::AreaZoneFilter, ai::TaskAreaTypes),
    Objective(ai::ObjectiveHighlight),
    Grid(Option<[f32; 3]>, f32),
    Ruler(ruler::RulerState, Option<[f32; 3]>),
    Portals(u8),
    Planes(Vec<structure::CollisionPlane>),
    Pvs(Option<ClusterReference>),
    Palette(Option<structure::ClusterPaletteKind>, bool),
    Read(bool),
    Objects(bool, bool, u64),
    CeFiring(Option<ClusterReference>, bool),
    SoundScene(ScenePublication),
}

// SceneView carries a read-only publication, replaced when the mixer answers.
struct ScenePublication(Option<Arc<SceneView>>);

impl PartialEq for ScenePublication {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            (None, Some(_)) | (Some(_), None) => false,
        }
    }
}

struct CachedPiece {
    generation: u64,
    supplement: bool,
    marker_models: bool,
    encounter: Option<ai::EncounterFocus>,
    state: KindKey,
    subjects: Option<SubjectKey>,
    piece: Arc<KeptOverlay>,
    meshes: Vec<OverlayMesh>,
}

#[derive(Default)]
struct PaneOverlays {
    last_seen: u64,
    analytic_pieces: Vec<Arc<[AnalyticSubject]>>,
    analytic: Arc<[AnalyticSubject]>,
    input_pieces: Vec<Arc<KeptOverlay>>,
    input_subjects: SubjectKey,
    input_generation: Option<u64>,
    input_colors: Option<ColorKey>,
    input_gizmo: Option<Arc<OverlayLines>>,
    input: Arc<OverlayInput>,
    selection_overlay: OverlayInput,
    selection_markers: Arc<[AnalyticSubject]>,
    only: Option<Arc<[u32]>>,
    labels: occlusion::LabelPane,
}

impl PaneOverlays {
    fn keep_analytic(&mut self, pieces: &[Arc<KeptOverlay>]) {
        let marker_parts = || pieces.iter().map(|part| &part.markers).filter(|markers| !markers.is_empty());
        let mut current = marker_parts();
        if self.analytic_pieces.iter().all(|part| current.next().is_some_and(|markers| Arc::ptr_eq(part, markers))) && current.next().is_none() {
            return;
        }
        self.analytic_pieces = marker_parts().cloned().collect();
        self.analytic = self.analytic_pieces.iter().flat_map(|part| part.iter().cloned()).collect();
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ColorKey {
    generation: u64,
    color: DebugColor,
    from: Option<ClusterReference>,
}

fn same_pieces(a: &[Arc<KeptOverlay>], b: &[Arc<KeptOverlay>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

fn same_lines(a: &Option<Arc<OverlayLines>>, b: &Option<Arc<OverlayLines>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        (None, Some(_)) | (Some(_), None) => false,
    }
}

fn kind_key(tab: &OverlayTab, cx: &OverlayCx<'_>, key: OverlayKey) -> KindKey {
    match key {
        grid::GRID => KindKey::Grid(tab.grid.at.map(|at| grid::snapped(at, tab.grid.spacing)), tab.grid.spacing),
        ruler::RULER => KindKey::Ruler(tab.ruler, (tab.ruler.a.is_some() && tab.ruler.b.is_none()).then_some(cx.pointer).flatten()),
        structure::PORTALS => KindKey::Portals(tab.structure.portal_transparency),
        structure::COLLISION_PLANES => KindKey::Planes(tab.structure.planes.clone()),
        structure::PVS => KindKey::Pvs(structure::pvs_from(tab, cx)),
        structure::UNPAINTED_CLUSTERS => KindKey::Palette(tab.structure.palette_for(cx.game), tab.reads.palettes.data.is_some()),
        structure::STRUCTURE_COLLISION => KindKey::Read(tab.reads.collision.data.is_some()),
        structure::PATHFINDING => KindKey::Read(tab.reads.pathfinding.data.is_some()),
        outside_bsp::OUTLINE => KindKey::Read(tab.reads.outline.data.is_some()),
        objects::COLLISION_MODELS | objects::PHYSICS_MODELS => KindKey::Objects(tab.is_on(objects::ONLY_SELECTED), tab.reads.models.data.is_some(), objects::pose_revision(cx)),
        objects::MARKER_HANDLES | objects::BOUNDING_SPHERES | objects::OBJECT_NAMES => {
            KindKey::Objects(tab.is_on(objects::ONLY_SELECTED), true, objects::pose_revision(cx))
        }
        sound::SCENE_SOUND_OWNERS => KindKey::SoundScene(ScenePublication(cx.sound.clone())),
        _ if lights::KINDS.iter().any(|kind| kind.key == key) => KindKey::Read(tab.reads.lighting.data.is_some()),
        _ if sound::KINDS.iter().any(|kind| kind.key == key) => KindKey::Read(tab.reads.sound.data.is_some()),
        key if key == ai::FIRING_POSITIONS.key && cx.game == GameId::HaloCe => {
            KindKey::CeFiring(cx.shown.level.cluster_at(cx.view.position), tab.is_on(ai::ENCOUNTER_LABELS.key))
        }
        key if ai::AreaZoneFilter::KINDS.iter().any(|kind| kind.key == key) || key == ai::FIRING_POSITIONS.key => {
            KindKey::Areas(tab.area_zone, tab.task_areas.clone())
        }
        key if key == ai::OBJECTIVE_FIRING_POINTS.key => KindKey::Objective(tab.objective.clone()),
        key if key == ai::ENCOUNTER_LABELS.key => KindKey::Encounter(tab.encounter),
        key if structure::KINDS.iter().any(|kind| kind.key == key) => KindKey::Level,
        _ => KindKey::Subjects,
    }
}

fn service_reads(tab: &mut OverlayTab, cx: &OverlayCx<'_>, picking: bool, outline: bool) {
    let now = cx.ctx.cumulative_frame_nr();
    tab.panes.retain(|_, pane| now.saturating_sub(pane.last_seen) <= 1);
    tab.kept.retain(|(_, view), piece| {
        piece.generation == cx.shown.generation && view.is_none_or(|view| view == cx.view_id || tab.panes.contains_key(&view))
    });
    tab.panes.entry(cx.view_id).or_default().last_seen = now;
    tab.reads.reset(cx.shown.generation);
    let data = OverlayDataCx { ctx: cx.ctx, shown: cx.shown, tags: cx.tags };
    if kinds_for(cx.game).any(|kind| tab.state.is_on(kind) && ai::uses_supplement(kind.key)) {
        tab.reads.scenario.service(&data, ai::ScenarioOverlayData::read);
    }
    if cx.game == GameId::HaloCe && kinds_for(cx.game).any(|kind| tab.state.is_on(kind) && markers::uses_model(kind.key)) {
        tab.reads.markers.service(&data, |_, tags| Ok(markers::MarkerModels::load(tags)));
    }
    if !picking {
        structure::service(tab, &data);
        if lights::KINDS.iter().any(|kind| tab.state.is_on(kind)) {
            lighting(tab, &data);
        }
        if sound::KINDS.iter().any(|kind| kind.key != sound::SCENE_SOUND_OWNERS && tab.state.is_on(kind)) {
            sound(tab, &data);
        }
        objects::service(tab, &data);
        if outline {
            outside_bsp::service(tab, &data);
        }
    }
}

fn pieces(tab: &mut OverlayTab, cx: &OverlayCx<'_>, picking: bool) -> Vec<Arc<KeptOverlay>> {
    let outline = !picking && outside_bsp::wanted(cx);
    service_reads(tab, cx, picking, outline);
    if !picking && tab.is_on(grid::GRID) {
        tab.grid.follow(cx.pointer);
    }
    let selected = SubjectKey::of(cx);
    let mut result = Vec::new();
    for kind in kinds_for(cx.game).chain(outline.then_some(&outside_bsp::KIND)) {
        let key = kind.key;
        let pickable = markers::KINDS.iter().chain(ai::KINDS).any(|kind| kind.key == key)
            || matches!(key, lights::LIGHT_VOLUMES | lights::CUBEMAPS | lights::AIRPROBES | sound::SOUND_SCENERY);
        let on = key == outside_bsp::OUTLINE || tab.state.is_on(kind) || tab.area_zone.enables(kind);
        if !on || (picking && !pickable) || key == objects::ONLY_SELECTED {
            continue;
        }
        let settings = kind_key(tab, cx, key);
        let reads_subjects = pickable || matches!(key, objects::MARKER_HANDLES | objects::BOUNDING_SPHERES | objects::COLLISION_MODELS
            | objects::PHYSICS_MODELS | objects::OBJECT_NAMES)
            || lights::KINDS.iter().chain(sound::KINDS).any(|kind| kind.key == key);
        let slot = (key, by_view(kind, cx));
        let see_through = tab.state.see_through && key != outside_bsp::OUTLINE;
        let ce_model = cx.game == GameId::HaloCe && markers::uses_model(key);
        let ce_firing = cx.game == GameId::HaloCe && key == ai::FIRING_POSITIONS.key;
        let reads_hover = ce_model || ce_firing;
        let reads_selection = reads_hover || key == ai::ENCOUNTER_LABELS.key
            || matches!(settings, KindKey::Objects(true, _, _));
        let marker_models = ce_model && tab.reads.markers.data.is_some();
        let encounter = ce_model.then_some(tab.encounter);
        let supplement = (ai::uses_supplement(key) || ce_model) && tab.reads.scenario.data.is_some();
        let held = tab.kept.get_mut(&slot).filter(|piece| {
            piece.generation == cx.shown.generation && piece.state == settings
                && (!reads_subjects || piece.subjects.as_ref().is_some_and(|before| selected.matches(before, reads_selection, reads_hover)))
                && piece.supplement == supplement && piece.marker_models == marker_models && piece.encounter == encounter
        });
        if let Some(held) = held {
            if held.piece.piece.see_through != see_through {
                Arc::make_mut(&mut held.piece).piece.see_through = see_through;
            }
            result.push(Arc::clone(&held.piece));
            continue;
        }
        let mut out = OverlayOut::default();
        (kind.build)(tab, cx, &mut out);
        let meshes = markers::meshes(tab, cx, key, &mut out);
        let piece = Arc::new(out.keep(see_through));
        result.push(Arc::clone(&piece));
        tab.kept.insert(slot, CachedPiece {
            generation: cx.shown.generation, supplement, marker_models, encounter,
            state: settings, subjects: reads_subjects.then(|| selected.for_kind(reads_selection, reads_hover)), piece, meshes,
        });
    }
    result
}

fn by_view(kind: &OverlayKind, cx: &OverlayCx<'_>) -> Option<ViewId> {
    (kind.dynamic || (kind.key == ai::FIRING_POSITIONS.key && cx.game == GameId::HaloCe)).then_some(cx.view_id)
}

pub fn analytic_subjects(tab: &mut OverlayTab, cx: &OverlayCx<'_>) -> Arc<[AnalyticSubject]> {
    let parts = pieces(tab, cx, true);
    let pane = tab.panes.entry(cx.view_id).or_default();
    pane.keep_analytic(&parts);
    Arc::clone(&pane.analytic)
}

pub fn frame_overlay(tab: &mut OverlayTab, cx: &OverlayCx<'_>) -> FrameOverlay {
    FrameOverlay { kept: pieces(tab, cx, false), labels: tab.state.labels }
}

pub fn overlay_input(tab: &mut OverlayTab, cx: &OverlayCx<'_>, frame: &FrameOverlay, gizmo: Option<Arc<OverlayLines>>) -> Arc<OverlayInput> {
    let colors = cx.color.filter(|color| matches!(color, DebugColor::Palette(_) | DebugColor::Pvs)).and_then(|color| {
        tab.reads.palettes.data.as_ref()?;
        let from = if color == DebugColor::Pvs { Some(structure::pvs_from(tab, cx)?) } else { None };
        Some(ColorKey { generation: cx.shown.generation, color, from })
    });
    let subjects = SubjectKey::of(cx);
    let only = tab.is_on(objects::ONLY_SELECTED);
    let pane = tab.panes.entry(cx.view_id).or_default();
    if only {
        if pane.only.is_none() || pane.input_generation != Some(cx.shown.generation) || pane.input_subjects.selection != subjects.selection {
            pane.only = Some(selected_slots(cx));
        }
    } else {
        pane.only = None;
    }
    if pane.input_generation == Some(cx.shown.generation) && same_pieces(&frame.kept, &pane.input_pieces)
        && subjects == pane.input_subjects && colors == pane.input_colors && same_lines(&gizmo, &pane.input_gizmo)
    {
        return Arc::clone(&pane.input);
    }
    pane.keep_analytic(&frame.kept);
    if pane.input_generation != Some(cx.shown.generation) || subjects != pane.input_subjects || !Arc::ptr_eq(&pane.analytic, &pane.selection_markers) {
        pane.selection_overlay = selection_overlay(cx.shown, cx.world, cx.selection, cx.hover, &pane.analytic);
        pane.selection_markers = pane.analytic.clone();
    }
    let mut input = compose(frame, &pane.selection_overlay);
    if let Some(grid) = tab.kept.get(&(grid::GRID, Some(cx.view_id))).filter(|grid| frame.kept.iter().any(|part| Arc::ptr_eq(part, &grid.piece))) {
        input.under = Some(Arc::clone(&grid.piece.piece.lines));
        input.pieces.retain(|piece| !Arc::ptr_eq(&piece.lines, &grid.piece.piece.lines));
    }
    input.on_top = gizmo.clone();
    // Use frame order, rather than iteration order of the cache.
    for kind in kinds_for(cx.game) {
        let slot = (kind.key, by_view(kind, cx));
        if let Some(cached) = tab.kept.get(&slot).filter(|cached| frame.kept.iter().any(|part| Arc::ptr_eq(part, &cached.piece))) {
            input.meshes.extend(cached.meshes.iter().cloned());
        }
    }
    if cx.game == GameId::HaloCe {
        // All normal-marker underlays precede the depth-tested marker pass.
        input.meshes.sort_by_key(|mesh| mesh.depth_test);
    }
    input.cluster_colors = if colors == pane.input_colors {
        pane.input.cluster_colors.clone()
    } else {
        colors.and_then(|key| structure::colors(tab.reads.palettes.data.as_deref()?, cx, key.color, key.from))
    };
    tab.revision = tab.revision.wrapping_add(1);
    input.revision = tab.revision;
    pane.input_pieces.clone_from(&frame.kept);
    pane.input_subjects = subjects;
    pane.input_generation = Some(cx.shown.generation);
    pane.input_colors = colors;
    pane.input_gizmo = gizmo;
    pane.input = Arc::new(input);
    Arc::clone(&pane.input)
}

pub fn only_selected(tab: &OverlayTab, cx: &OverlayCx<'_>) -> Option<Arc<[u32]>> {
    if !tab.is_on(objects::ONLY_SELECTED) {
        return None;
    }
    Some(tab.panes.get(&cx.view_id)
        .filter(|pane| pane.input_generation == Some(cx.shown.generation) && &pane.input_subjects.selection == cx.selection)
        .and_then(|pane| pane.only.clone())
        .unwrap_or_else(|| selected_slots(cx)))
}

fn selected_slots(cx: &OverlayCx<'_>) -> Arc<[u32]> {
    let mut slots = cx.selection.iter().flat_map(|subject| cx.shown.index.instances_of(subject)).copied().collect::<Vec<_>>();
    slots.sort_unstable();
    slots.dedup();
    slots.into()
}

pub fn set_creation(cx: &mut CardCx<'_, '_>, options: CreationOptions) -> bool {
    let creation = &mut cx.tab.overlays.state.creation;
    if *creation == options {
        return false;
    }
    *creation = options;
    true
}

pub fn kind_toggle(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, key: OverlayKey) -> bool {
    let Some(kind) = kind(key.0).filter(|kind| kind.games.admits(cx.game())) else { return false };
    let state = &mut cx.tab.overlays.state;
    let mut on = state.is_on(kind);
    let changed = ui.baboon_checkbox(&mut on, kind.label).changed();
    if changed {
        state.set_on(kind, on);
    }
    changed
}

pub fn card_toggles(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, card: CardId) {
    for kind in kinds_of_card(card, cx.game()) {
        kind_toggle(ui, cx, kind.key);
    }
    let tab = &cx.tab.overlays;
    let note = match card {
        CARD_LIGHTING => lights::lighting_note(tab),
        CARD_SOUND => sound::sound_note(tab),
        CARD_CLUSTERS => tab.reads.palettes.note.as_deref().or(tab.reads.collision.note.as_deref()).or(tab.reads.outline.note.as_deref()),
        CardId::LAYERS => tab.reads.models.note.as_deref().or_else(|| tab.reads.models.data.as_ref()?.notes.first().map(String::as_str)),
        CARD_AI | CARD_AI_OBJECTIVES | CARD_NETGAME | CARD_CINEMATICS | CARD_COMMENTS | CARD_VOLUMES => {
            tab.reads.scenario.note.as_deref()
                .or_else(|| tab.reads.scenario.data.as_ref()?.notes.first().map(String::as_str))
                .or(tab.reads.markers.note.as_deref())
                .or_else(|| tab.reads.markers.data.as_ref()?.note.as_deref())
        }
        _ => None,
    };
    if let Some(note) = note {
        super::host::sidebar::note(ui, note);
    }
}

pub fn card_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>, card: CardId) {
    if menu == ToolbarMenu::View && kinds_of_card(card, cx.game()).next().is_some() {
        ui.separator();
        card_toggles(ui, cx, card);
    }
}

pub fn global_toggles(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let state = &mut cx.tab.overlays.state;
    ui.baboon_checkbox(&mut state.labels, "Overlay labels").on_hover_text("Names, indices and comment text over the markers");
    ui.baboon_checkbox(&mut state.see_through, "See-through overlays").on_hover_text("Draw the parts of markers and volumes behind geometry, faint");
}

pub fn element_list(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, id: SubjectBlockId, text: &dyn Fn(&SubjectElement) -> String) {
    let Some(shown) = cx.tab.live.shown().cloned() else { return };
    let Some(block) = shown.level.scenario.subjects.block(id) else { return };
    let elements = &block.elements;
    if elements.is_empty() {
        return;
    }
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let mut picked = None;
    crate::app::ScrollArea::vertical().id_salt(("scenario-overlay-list", id)).max_height(row_height * 8.0).auto_shrink([false, true])
        .show_rows(ui, row_height, elements.len(), |ui, rows| {
            for element in &elements[rows] {
                let subject = SubjectRef::element(element.source, id, element.index);
                ui.horizontal(|ui| {
                    if ui.small_button("Go to").on_hover_text("Select it and stand the camera off it").clicked() {
                        let point = cx.tab.live.pose_of(&subject).map_or(element.position.to_array(), |pose| pose.position);
                        picked = Some((subject, Some(point)));
                    }
                    if ui.selectable_label(cx.tab.editor.selection.contains(&subject), text(element)).clicked() && picked.is_none() {
                        picked = Some((subject, None));
                    }
                });
            }
        });
    if let Some((subject, point)) = picked {
        cx.tab.editor.select(Selection::single(subject));
        if let Some(center) = point {
            go_to(cx, Focus { center, radius: MARKER_HALF * 4.0 });
        }
        cx.ctx.request_repaint();
    }
}

pub fn element_text(prefix: &str, element: &SubjectElement) -> String {
    let own = element.index.own();
    let base = match element.name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => format!("{own}: {name}"),
        None => format!("{prefix} {own}"),
    };
    match element.source {
        blam_sim::scenario::scenario::PlacementSource::Scenario => base,
        blam_sim::scenario::scenario::PlacementSource::Merged(merged) => format!("{base} (merged #{merged})"),
    }
}

/// `count` of `what`, for a card's header line.
pub fn count_line(ui: &mut egui::Ui, what: &str, count: usize) {
    ui.label(egui::RichText::new(format!("{what}: {count}")).color(crate::app::ui_kit::style::subtle_dark()).small());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_name_their_cards() {
        let mut seen = BTreeSet::new();
        for kind in kinds() {
            assert!(seen.insert(kind.key), "{:?} twice", kind.key);
            assert!(kind.key.0.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()), "{:?}: lower_snake", kind.key);
            assert!(kind.key.0 != "placements" && kind.key.0 != "opaque" && kind.key.0 != "all", "{:?}: a level_shot word", kind.key);
            assert_ne!(kind.games, GameSet::NONE, "{:?}: no game", kind.key);
        }
        assert!(kind("player_starts").is_some());
        assert!(kind("no_such_overlay").is_none());
    }

    /// A toggle stores only what differs from the default; `only` turns
    /// exactly the named kinds on (the control: another kind stays off).
    #[test]
    fn toggles_store_changes_and_only_names_its_kinds() {
        let starts = kind("player_starts").expect("P2-A kind");
        let flags = kind("cutscene_flags").expect("P2-A kind");
        let mut state = OverlayState::default();
        state.set_on(starts, starts.default_on);
        assert!(state.on.is_empty());
        state.set_on(starts, !starts.default_on);
        assert_eq!(state.is_on(starts), !starts.default_on);
        let only = OverlayState::only(&[starts.key]);
        assert!(only.is_on(starts));
        assert!(!only.is_on(flags), "control: a kind not named is off");
    }

    /// Sapien depth tests its debug geometry with no see-through pass, so
    /// the default is depth tested; the toggle still turns the pass on
    /// (the control: a frame built from a state with it on carries it).
    #[test]
    fn overlays_are_depth_tested_by_default_as_in_sapien() {
        let state = OverlayState::default();
        assert!(!state.see_through, "Sapien's default: depth tested only");
        assert!(state.labels);
        let frame = FrameOverlay { kept: vec![Arc::new(OverlayOut::default().keep(state.see_through))], labels: true };
        assert!(!frame.kept[0].piece.see_through);
    }

    #[test]
    fn moving_a_drawing_only_piece_does_not_replace_pick_markers() {
        use blam_render::render::render_picking::MarkerShape;
        use blam_sim::scenario::scenario::PlacementSource;
        use blam_sim::scenario::scenario_subjects::ElementIndex;

        let out = OverlayOut {
            markers: vec![AnalyticSubject {
                subject: SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::PlayerStartingLocation, ElementIndex::new(&[0])),
                origin: [0.0; 3], shape: MarkerShape::Point { radius: MARKER_HALF },
            }],
            ..OverlayOut::default()
        };
        let kept = Arc::new(out.keep(false));
        let mut pane = PaneOverlays::default();
        pane.keep_analytic(&[kept.clone()]);
        let before = pane.analytic.clone();
        let grid = Arc::new(OverlayOut::default().keep(false));
        pane.keep_analytic(&[kept, grid]);
        assert!(Arc::ptr_eq(&before, &pane.analytic));
        assert_eq!(pane.analytic.len(), 1);
    }
}
