//! Sapien's object display options (P2-E): the filters on what objects draw
//! and the debug-object overlays, as overlay kinds on C2 Layers & render
//! (notes-p2-a.md §1). Owned by P2-E. The lines, the filter and the debug
//! models are the engine's (`blam_render::render::old_render_debug`); the
//! kinds, toggles, caches and the models' read through the tag store are
//! here.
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
//!   preview's own geometry (`load::overlays`, the engine's `physics::collision_models_halo1`) placed at each
//!   placement, read on a worker ([`service_debug_models`], the panel calls
//!   it each frame) the first time either is on for a level.
//! - Not offered: **Draw objects not created automatically**. Baboon opens
//!   a level with no scripts running (the owner's decision, 2026-12-10), so
//!   there are no script-placed objects for it to add.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use blam_render::render::old_render_debug::{
    DebugModels, ModelLines, ModelPart, ObjectFilter, ObjectScope, bounding_spheres, distinct_definitions, marker_handles, model_lines, names, preview_edges,
};
use blam_render::render::render_debug::OverlayLines;
use blam_render::render::render_picking_placements::PlacementIndex;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_stages::FrameDesc;
use blam_render::render::render_visibility::VisibleSet;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_tags::game::GameId;
use eframe::egui;

use super::{OverlayCx, OverlayKey, OverlayKind, OverlayOut, with_overlay_state};
use crate::app::model_preview::next::editor::selection::Selection;
use blam_render::render::render_layer_filter::{Layer, LevelLayers};
use crate::app::model_preview::next::host::sidebar::{CardCx, CardId, GameSet, ToolbarMenu};
use crate::app::model_preview::next::host::state::with_tab_state;
use blam_render::main::main_game::LoadedLevel;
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

/// Whether a kind is on for the tab.
pub fn is_on(ctx: &egui::Context, tab_key: &str, key: OverlayKey) -> bool {
    let Some(kind) = super::kind(key.0) else { return false };
    with_overlay_state(ctx, tab_key, |state| state.is_on(kind))
}

// ---------------------------------------------------------------------------
// Only draw selected items

/// Apply the tab's Only draw selected items to what the view draws: the
/// panel calls it on its copies of the walk's set and the frame.
pub fn apply_object_filter(ctx: &egui::Context, tab_key: &str, scene: &Scene, index: &PlacementIndex, selection: &Selection, visible: &mut VisibleSet, frame: &mut FrameDesc) {
    if !is_on(ctx, tab_key, ONLY_SELECTED) {
        return;
    }
    let selected = |subject: &SubjectRef| selection.contains(subject);
    let filter = ObjectFilter::new(scene, index, &selected);
    filter.filter_visible(visible);
    filter.filter_frame(frame);
}

// ---------------------------------------------------------------------------
// The kinds

fn build_nothing(_: &OverlayCx<'_>, _: &mut OverlayOut) {}

fn with_scope<R>(cx: &OverlayCx<'_>, f: impl FnOnce(&ObjectScope<'_>) -> R) -> R {
    let hides = |subject: &SubjectRef| cx.hides(subject);
    let selected = |subject: &SubjectRef| cx.selection.contains(subject);
    let scope = ObjectScope {
        game: cx.game,
        placements: &cx.loaded.level.scenario.placements,
        index: cx.index,
        selected: &selected,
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

// ---------------------------------------------------------------------------
// Collision and physics models

/// Where the kit's tags are, for the debug models' read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KitRoots {
    pub tags_root: PathBuf,
    pub definitions_root: PathBuf,
    pub game: GameId,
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
            crate::app::shell::spawn_worker(&tx, ctx, move || read_debug_models(&roots, &definitions), |panic| DebugModels::with_note(format!("the collision and physics read panicked: {panic}")));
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
        Err(TryRecvError::Disconnected) => DebugModels::with_note("the collision and physics read ended without a result".to_owned()),
    };
    for note in &read.notes {
        crate::app::model_preview::next::host::sidebar::log::push(ctx, tab_key, crate::app::model_preview::next::host::sidebar::LogLevel::Warning, note.as_str());
    }
    *load = ModelsLoad::Read(Arc::new(read));
    ctx.request_repaint();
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
            match blam_sim::physics::collision_models_halo1::halo1_object_collision_overlay(&object, &reader) {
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
    use blam_render::render::render_instance::{DrawableTags, Instance, InstanceLighting, PickId};
    use blam_render::render::render_mesh::MeshId;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;
    use blam_sim::visibility::visibility_collection::FadeRange;

    fn instance(tags: DrawableTags, pick: PickId) -> Instance {
        Instance { mesh: MeshId(0), transform: IDENTITY_TRANSFORM, lighting: InstanceLighting::None, cubemap: None, fade: FadeRange::default(), cluster: None, tags, pick }
    }

    /// The filter runs only while the tab's Only draw selected items kind
    /// is on (the control: off, nothing leaves). A structure instance stays
    /// either way; an object no placement made leaves once it is on.
    #[test]
    fn the_filter_follows_the_tabs_toggle() {
        let scene = Scene { instances: vec![instance(DrawableTags::STRUCTURE, PickId::instance(0)), instance(DrawableTags::OBJECT, PickId::object(0))], ..Scene::default() };
        let index = PlacementIndex::default();
        let selection = Selection::new();
        let ctx = egui::Context::default();
        let mut visible = VisibleSet { instances: vec![(0, 1.0), (1, 1.0)], objects: Vec::new() };
        let mut frame = FrameDesc::default();
        apply_object_filter(&ctx, "t", &scene, &index, &selection, &mut visible, &mut frame);
        assert_eq!(visible.instances.len(), 2);
        let kind = super::super::kind(ONLY_SELECTED.0).expect("the kind is registered");
        with_overlay_state(&ctx, "t", |state| state.set_on(kind, true));
        apply_object_filter(&ctx, "t", &scene, &index, &selection, &mut visible, &mut frame);
        assert_eq!(visible.instances.iter().map(|&(i, _)| i).collect::<Vec<_>>(), vec![0]);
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
