//! The scenario view's overlays: the markers, volumes, AI shapes,
//! structure debug, light and sound shapes, ruler and grid drawn over the
//! level (plan §1.5), with their labels and the shapes a click or a band
//! picks. Owned by P2-A; each P2 package adds its own kind file
//! (notes-p2-a.md §1 is the contract).
//!
//! - **A kind** is an [`OverlayKind`] in a kind file's `KINDS` slice, listed
//!   in [`REGISTRY`]: a key, a label, the card whose checkbox turns it on,
//!   its games, and a `build` fn that appends lines, labels and pickable
//!   markers to an [`OverlayOut`] from what an [`OverlayCx`] holds.
//! - **Drawing.** The lines go through P1-C's overlay pass
//!   (`stages::overlay`, depth tested as Sapien's are; the see-through pass
//!   only when the Layers card's toggle asks), so the
//!   app and `level_shot` draw the same; the labels are egui text projected
//!   from world space ([`labels`]); the markers join the click and band
//!   candidates (`level::picking::pick_subject`, `editor::band_candidates`).
//! - **Toggles** are the tab's ([`OverlayState`]): each kind's checkbox sits
//!   on its card and, the same, in the toolbar's View menu ([`card_toggles`],
//!   [`card_menu`]), so nothing needs a wheel or a middle button.
//! - **Caching.** Kinds that read neither the view nor the pointer are built
//!   once per change of the level, the toggles, the selection, the hover or
//!   the hierarchy's hidden nodes; `dynamic` kinds every frame.

pub mod labels; // P2-A
pub mod occlusion;
pub mod markers; // P2-A
pub mod ai; // P2-B
pub mod structure; // P2-C
pub mod lights; // P2-D
pub mod sound; // P2-D
pub mod objects; // P2-E
pub mod ruler; // P2-E
pub mod grid; // P2-E
pub mod outside_bsp;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement, SubjectTable};
use blam_tags::TagFile;
use blam_tags::game::GameId;
use eframe::egui;

use blam_sim::render::render_view::View;
use crate::app::model_preview::next::editor::catalog;
use blam_render::render::render_picking_placements::PlacementIndex;
use crate::app::model_preview::next::editor::selection::{EditorTabState, Selection};
use blam_sim::scenario::scenario_subjects::SubjectRef;
use crate::app::model_preview::next::host::input::with_viewport_state;
use crate::app::model_preview::next::host::sidebar::hierarchy::HierarchyState;
use crate::app::model_preview::next::host::sidebar::{CardCx, CardId, GameSet, ToolbarMenu};
use crate::app::model_preview::next::host::state::with_tab_state;
use blam_render::main::main_game::LoadedLevel;
use blam_render::render::render_picking::AnalyticSubject;
#[cfg(test)]
use blam_render::render::render_debug::OverlayInput;
// The engine's debug commands and glyphs, for the kind files.
pub use blam_render::render::render_debug_commands::{
    LabelRole, MARKER_HALF, WorldLabel, compose,
};
use crate::app::ui_kit::CheckboxUi as _;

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
pub type BuildFn = fn(&OverlayCx<'_>, &mut OverlayOut);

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
    /// Reads `cx.view` or `cx.pointer`: built every frame, never cached.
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

/// Words `level_shot`'s `BABOON_LEVEL_OVERLAYS` accepts besides P1-C's
/// (`placements`, `opaque`), `all` and the kinds' keys: the ones a P2
/// package's own `level_shot` block reads. Add yours here through the lead
/// (notes-p2-a.md §1.10).
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub const EXTRA_SHOT_KEYS: &[&str] = &[];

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

/// Run `f` on the tab's overlay state. `f` runs inside egui's memory lock:
/// it must not call into the context.
pub fn with_overlay_state<R>(ctx: &egui::Context, tab_key: &str, f: impl FnOnce(&mut OverlayState) -> R) -> R {
    with_tab_state::<OverlayState, R>(ctx, tab_key, f)
}

/// The creation options the tab's level loads with.
pub fn creation_options(ctx: &egui::Context, tab_key: &str) -> CreationOptions {
    with_overlay_state(ctx, tab_key, |state| state.creation.clone())
}

/// Store `options` for the tab and, when they changed, ask the panel to
/// load the level again with the zone set it shows. Whether they changed.
pub fn set_creation(cx: &mut CardCx<'_, '_>, options: CreationOptions) -> bool {
    let changed = cx.tab_state::<OverlayState, _>(|state| {
        if state.creation == options {
            false
        } else {
            state.creation = options;
            true
        }
    });
    if changed {
        // The zone set shown, or the one a load in flight is bringing.
        let shown = cx.loaded.as_ref().and_then(|loaded| loaded.selection);
        let selection = cx.view.job.as_ref().map_or(shown, |job| job.selection);
        cx.requests.selection = Some(selection);
    }
    changed
}

// ---------------------------------------------------------------------------
// What a kind reads and writes

/// What a kind's `build` reads.
pub struct OverlayCx<'a> {
    /// For a kind's own per-tab state (`with_tab_state(cx.ctx, cx.tab_key, ..)`).
    pub ctx: &'a egui::Context,
    pub tab_key: &'a str,
    pub game: GameId,
    pub loaded: &'a LoadedLevel,
    /// The editor's copy of the scenario, for fields the subject table does
    /// not read; `None` in a shot.
    pub document: Option<&'a TagFile>,
    pub index: &'a PlacementIndex,
    pub selection: &'a Selection,
    /// The hierarchy's hidden node keys (P1-D).
    pub hidden_nodes: &'a BTreeSet<&'static str>,
    pub state: &'a OverlayState,
    /// This frame's view (dynamic kinds only).
    pub view: &'a View,
    /// The world point under the pointer (dynamic kinds only).
    pub pointer: Option<[f32; 3]>,
    /// The subject table re-read after an edit (P3-C's `LiveSync::subjects`);
    /// `None`: the loaded level's.
    pub subjects: Option<Arc<SubjectTable>>,
}

impl OverlayCx<'_> {
    /// The level's merged subject table (the loader reads it).
    pub fn subjects(&self) -> Option<&SubjectTable> {
        self.subjects.as_deref().or(self.loaded.subjects.as_deref())
    }

    /// The table's elements of `id`, or none.
    pub fn elements(&self, id: SubjectBlockId) -> &[SubjectElement] {
        self.subjects().and_then(|table| table.block(id)).map(|block| block.elements.as_slice()).unwrap_or_default()
    }

    /// Whether the hierarchy hides `subject` (its node or one above it).
    pub fn hides(&self, subject: &SubjectRef) -> bool {
        if self.hidden_nodes.is_empty() {
            return false;
        }
        let Some(row) = catalog::row_of_subject(self.game, subject) else { return false };
        self.hidden_nodes.iter().any(|hidden| catalog::is_under(self.game, row.key, hidden))
    }

    pub fn is_on(&self, key: OverlayKey) -> bool {
        kind(key.0).is_some_and(|kind| self.state.is_on(kind))
    }

}

/// What kinds append: the engine's [`OverlayOut`](blam_render::render::render_debug_commands::OverlayOut)
/// with this app's pickable markers.
pub type OverlayOut = blam_render::render::render_debug_commands::OverlayOut<AnalyticSubject>;


/// Every kind that is on and that `cx.game` has, in [`REGISTRY`] order.
#[cfg(test)]
pub fn build(cx: &OverlayCx<'_>) -> OverlayOut {
    build_where(cx, |_| true)
}

/// As [`build`], only the kinds `keep` keeps.
pub fn build_where(cx: &OverlayCx<'_>, keep: impl Fn(&OverlayKind) -> bool) -> OverlayOut {
    let mut out = OverlayOut::default();
    for kind in kinds_for(cx.game).filter(|kind| cx.state.is_on(kind) && keep(kind)) {
        (kind.build)(cx, &mut out);
    }
    out
}

// ---------------------------------------------------------------------------
// The frame entry (the panel)

/// One frame's overlay.
pub type FrameOverlay = blam_render::render::render_debug_commands::FrameOverlay<AnalyticSubject>;

/// What the static kinds were built for.
#[derive(Clone, Debug, PartialEq)]
struct CacheKey {
    level: u64,
    /// The subject table, held by address (`lights::Pinned`): a re-read
    /// after an edit is a new one.
    subjects: Option<lights::Pinned>,
    state: OverlayState,
    selection: Selection,
    hover: Option<SubjectRef>,
    hidden: BTreeSet<&'static str>,
    /// The AI Objectives window's zone: the areas drawn change with it.
    area_zone: ai::AreaZoneFilter,
    /// The task it edits: the areas' colours change with it.
    task_areas: ai::TaskAreaTypes,
}

/// The tab's built static kinds.
#[derive(Clone, Default)]
struct OverlayCache {
    key: Option<CacheKey>,
    statics: Arc<OverlayOut>,
}

/// The tab's overlay for this frame: the static kinds from the cache when
/// nothing they read changed, the dynamic kinds built now. Before input the
/// panel needs only the pick markers; it can skip copying cached lines and labels.
#[allow(clippy::too_many_arguments)]
pub fn frame_overlay(
    ctx: &egui::Context,
    tab_key: &str,
    document: Option<&TagFile>,
    loaded: &LoadedLevel,
    index: &PlacementIndex,
    selection: &Selection,
    hover: Option<SubjectRef>,
    view: &View,
    subjects: Option<Arc<SubjectTable>>,
    pick_only: bool,
) -> Arc<FrameOverlay> {
    let game = loaded.level.scenario.game;
    // While a task is edited in the AI Objectives window its areas draw,
    // whatever the area checkboxes say.
    let area_zone = with_tab_state::<ai::AreaZoneFilter, _>(ctx, tab_key, |filter| *filter);
    let state = with_overlay_state(ctx, tab_key, |state| area_zone.applied(state));
    let hidden = with_tab_state::<HierarchyState, _>(ctx, tab_key, |state| state.hidden.clone());
    let pointer = with_viewport_state(ctx, tab_key, |state| state.pointer_world);
    let subjects_at = subjects.as_ref().or(loaded.subjects.as_ref()).map(lights::Pinned::of);
    let key = CacheKey {
        level: loaded.id,
        subjects: subjects_at,
        state: state.clone(),
        selection: selection.clone(),
        hover,
        hidden: hidden.clone(),
        area_zone,
        task_areas: with_tab_state::<ai::TaskAreaTypes, _>(ctx, tab_key, |task| task.clone()),
    };
    let cx = OverlayCx {
        ctx,
        tab_key,
        game,
        loaded,
        document,
        index,
        selection,
        hidden_nodes: &hidden,
        state: &state,
        view,
        pointer,
        subjects,
    };
    let cached = with_tab_state::<OverlayCache, _>(ctx, tab_key, |cache| (cache.key.as_ref() == Some(&key)).then(|| Arc::clone(&cache.statics)));
    let statics = match cached {
        Some(statics) => statics,
        None => {
            let statics = Arc::new(build_where(&cx, |kind| !kind.dynamic));
            let stored = Arc::clone(&statics);
            with_tab_state::<OverlayCache, _>(ctx, tab_key, move |cache| {
                cache.key = Some(key);
                cache.statics = stored;
            });
            statics
        }
    };
    let mut out = if pick_only && !blam_render::render::render::frame_caches_off("campaign_ui") {
        OverlayOut { markers: statics.markers.clone(), ..OverlayOut::default() }
    } else {
        (*statics).clone()
    };
    let caches_off = blam_render::render::render::frame_caches_off("campaign_pick");
    let markers_only = pick_only && !caches_off;
    out.extend(build_where(&cx, |kind| {
        // These producers append only drawing geometry. Their render-time
        // pass still runs with the camera and selection after input.
        kind.dynamic
            && !(markers_only
                && matches!(kind.key, grid::GRID | structure::STRUCTURE_COLLISION | objects::COLLISION_MODELS | objects::PHYSICS_MODELS))
    }));
    if markers_only && cx.is_on(grid::GRID) {
        // Held height can be initialized by the pre-input pointer, so follow
        // it here even though the grid's geometry has no pick markers.
        grid::follow_pointer(&cx);
    }
    // Sapien's automatic wireframe with the camera outside the BSP (no
    // toggle: `debug_structure_automatic` is on and on no menu).
    if caches_off {
        if let Some(outside) = outside_bsp::frame(ctx, tab_key, loaded, view.position) {
            out.extend(outside);
        }
    } else {
        outside_bsp::append_frame(ctx, tab_key, loaded, view.position, markers_only, &mut out);
    }
    Arc::new(FrameOverlay { out, see_through: state.see_through, labels: state.labels })
}


// ---------------------------------------------------------------------------
// Widgets

/// One kind's checkbox (absent when the tab's game lacks it). Whether it
/// changed.
pub fn kind_toggle(ui: &mut egui::Ui, cx: &CardCx<'_, '_>, key: OverlayKey) -> bool {
    let Some(kind) = kind(key.0).filter(|kind| kind.games.admits(cx.game)) else { return false };
    let mut on = cx.tab_state::<OverlayState, _>(|state| state.is_on(kind));
    let changed = ui.baboon_checkbox(&mut on, kind.label).changed();
    if changed {
        cx.tab_state::<OverlayState, _>(|state| state.set_on(kind, on));
    }
    changed
}

/// A checkbox per kind of `card` the tab's game has.
pub fn card_toggles(ui: &mut egui::Ui, cx: &CardCx<'_, '_>, card: CardId) {
    for kind in kinds_of_card(card, cx.game) {
        kind_toggle(ui, cx, kind.key);
    }
}

/// In the View menu: the same checkboxes as [`card_toggles`].
pub fn card_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &CardCx<'_, '_>, card: CardId) {
    if menu != ToolbarMenu::View || kinds_of_card(card, cx.game).next().is_none() {
        return;
    }
    ui.separator();
    card_toggles(ui, cx, card);
}

/// Labels and see-through, for every overlay of the tab.
pub fn global_toggles(ui: &mut egui::Ui, cx: &CardCx<'_, '_>) {
    let (mut labels, mut see_through) = cx.tab_state::<OverlayState, _>(|state| (state.labels, state.see_through));
    let labels_changed = ui.baboon_checkbox(&mut labels, "Overlay labels").on_hover_text("Names, indices and comment text over the markers").changed();
    let see_changed =
        ui.baboon_checkbox(&mut see_through, "See-through overlays").on_hover_text("Draw the parts of markers and volumes behind geometry, faint").changed();
    if labels_changed || see_changed {
        cx.tab_state::<OverlayState, _>(|state| {
            state.labels = labels;
            state.see_through = see_through;
        });
    }
}

/// The tab's level's subject table, from a card.
pub fn card_subjects<'c>(cx: &'c CardCx<'_, '_>) -> Option<&'c SubjectTable> {
    cx.loaded.as_ref().and_then(|loaded| loaded.subjects.as_deref())
}

/// Stand the camera off `point` (`radius` around it), as Go To does.
pub fn go_to(cx: &mut CardCx<'_, '_>, point: [f32; 3], radius: f32) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let mut camera = match cx.view.camera {
        Some((id, camera)) if id == loaded.id => camera,
        _ => loaded.start_camera(),
    };
    let distance = camera.framing_distance(radius);
    camera.stand_off(point, distance);
    cx.view.camera = Some((loaded.id, camera));
    cx.ctx.request_repaint();
}

/// The level's elements of `id` as a list: a click selects one (the view
/// and the hierarchy follow), Go to stands the camera off it. Rows are
/// virtualized and the list scrolls by its bar (no wheel needed). `text`
/// names a row. Nothing when the level has none.
pub fn element_list(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>, id: SubjectBlockId, text: &dyn Fn(&SubjectElement) -> String) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let Some(elements) = loaded.subjects.as_deref().and_then(|table| table.block(id)).map(|block| &block.elements) else { return };
    if elements.is_empty() {
        return;
    }
    let selection = cx.tab_state::<EditorTabState, _>(|editor| editor.selection.clone());
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let mut picked: Option<(SubjectRef, Option<[f32; 3]>)> = None;
    crate::app::ScrollArea::vertical()
        .id_salt(("scenario-overlay-list", cx.tab_key, format!("{id:?}")))
        .max_height(row_height * 8.0)
        .auto_shrink([false, true])
        .show_rows(ui, row_height, elements.len(), |ui, rows| {
            for element in &elements[rows] {
                let subject = SubjectRef::element(element.source.into(), id, element.index);
                ui.horizontal(|ui| {
                    if ui.small_button("Go to").on_hover_text("Select it and stand the camera off it").clicked() {
                        let p = element.position;
                        picked = Some((subject, Some([p.x, p.y, p.z])));
                    }
                    if ui.selectable_label(selection.contains(&subject), text(element)).clicked() {
                        picked = Some((subject, None));
                    }
                });
            }
        });
    if let Some((subject, go)) = picked {
        cx.tab_state::<EditorTabState, _>(|editor| editor.select(Selection::single(subject)));
        if let Some(point) = go {
            go_to(cx, point, MARKER_HALF * 4.0);
        }
        cx.ctx.request_repaint();
    }
}

/// An element's row text: its name, else `prefix` and its index (with the
/// tag it lives in when merged).
pub fn element_text(prefix: &str, element: &SubjectElement) -> String {
    let own = element.index.own();
    let base = match element.name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => format!("{own}: {name}"),
        None => format!("{prefix} {own}"),
    };
    match element.source {
        blam_sim::scenario::scenario::PlacementSource::Scenario => base,
        blam_sim::scenario::scenario::PlacementSource::Merged(m) => format!("{base} (merged #{m})"),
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
        let frame = FrameOverlay { out: OverlayOut::default(), see_through: state.see_through, labels: true };
        assert!(!compose(&frame, &OverlayInput::default()).see_through);
        let on = FrameOverlay { see_through: true, ..frame };
        assert!(compose(&on, &OverlayInput::default()).see_through, "control: the toggle's pass");
    }
}
