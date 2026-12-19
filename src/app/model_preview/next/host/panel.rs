//! The preview panel under wgpu. Owned by B-4; the scenario tab's layout
//! (toolbar, sidebar, status strip) by P1-A.
//!
//! The GL preview's panel dispatches here when the host is installed
//! (`model_preview/panel/layout.rs`), before it starts a GL load job or
//! queues a GL viewport, so no GL callback is ever painted under wgpu.
//!
//! - A scenario tab loads its level on a worker (`level::load`) and lays its
//!   page out as Sapien's window: the toolbar row on top (`super::toolbar`:
//!   menus, tool modes, save badge), the level view in the route A viewport
//!   with a status strip under it, and the sidebar of cards beside it
//!   (`super::sidebar`), folded to an icon rail on a narrow page. The Level
//!   card picks the zone set or BSP, the colouring (flat per part,
//!   lightmap-UV checker, cluster) and whether every cluster draws or only
//!   those the portal walk reaches; a click names the cluster, instance and
//!   part under it in the strip. While the level loads, or when it could
//!   not, the view shows the synthetic scene under a note.
//! - Time: the view runs the level on its own clock (`LevelClock`, ticked by
//!   egui's frame time while Animate is on) and hands each frame its moment,
//!   so water, skies, wind, scrolling textures, patchy fog and particles
//!   move. It asks for the next frame only while it is drawn, its level
//!   animates in the colouring shown and Animate is on (at the display's rate
//!   while the window has focus, ten a second without), so a hidden panel, a
//!   debug colouring or a paused clock repaints nothing.
//! - Scene sound (`crate::app::audio::scene`, unified sound engine spec
//!   §10.1): when it is on, the clock runs while the scene is not paused
//!   (Animate on), even when the picture is static (a debug colouring), so
//!   the sound keeps time; the picture then holds its moment (a step of 0 at
//!   the time it last drew). Animate off is the explicit scene pause (§4.3):
//!   the clock holds, and the world freezes. Each step goes to the tab's
//!   playback world with the flying camera as the listener
//!   (`publish_scene_sound`). Scene sound off, the clock runs exactly as
//!   before (only while the level animates).
//! - Layers (`super::layers`): the Layers & render card hides each layer
//!   the loaded level's game has (sky, structure, objects, fog, weather…),
//!   instantly and without rebuilding the level; the choice is the tab's,
//!   kept across zone-set changes, every layer shown by default.
//! - The Log card hears each load: what loaded, its warnings, or why not.
//! - Any other previewable tab never comes here: `layout.rs` sends only
//!   scenarios, and draws every other tag in the GL preview's own panel with
//!   its picture from `object_view` (SW-1). One that came anyway (a caller
//!   that does not check) says it is not on the new renderer.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_edit_sync::OdstPlacementRefresh;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::visibility::visibility_collection::CameraClusterState;
use blam_tags::TagFile;
use blam_tags::game::GameId;
use blam_tags::game::GameFamily;
use eframe::egui;

use blam_render::render::views::render_view::LevelFrame;
use blam_render::render::render_layer_filter::{AvailableLayers, LevelLayers, available_layers, layered_frame, visible_level_layered};
use super::sidebar::{self, CardCx, LogLevel, PanelRequests, SidebarState};
use super::state::{host, with_tab_state};
use super::toolbar::{TOOLBAR_HEIGHT, ToolMode, draw_toolbar};
use super::input::{Focus, HistoryStep, Intent, Platform, Probe};
use super::readouts::{StripValues, draw_status_strip as draw_readouts};
use super::viewport::{LevelInput, add_level_callback, level_input, level_response, size_px, view_rect};
use blam_render::render::render_picking_placements::PlacementIndex;
use crate::app::model_preview::next::editor::selection::{EditorTabState, ScreenRect, Selection, box_select};
use blam_sim::objects::object_placement::ObjectType;
use crate::app::model_preview::next::editor::{band_candidates, selection_overlay};
use blam_sim::scenario::scenario_subjects::SubjectRef;
use crate::app::model_preview::next::level::picking::pick_subject_in;
use blam_render::render::render::{LevelClock, LevelMoment, advance_level, level_animates};
use blam_render::render::render_debug_structure::DebugColour;
use blam_render::render::render_visibility::{VisibleLevel, camera_ray};
use blam_sim::camera::flying_camera::FlyingCamera;
use crate::app::model_preview::next::level::load::LevelJob;
use blam_render::main::main_game::{LevelRequest, LoadedLevel};
use blam_render::render::render_picking::{PickHit, pick_in};
use blam_render::render::render_structure::{InstanceOrigin, LevelScene};
use crate::app::editor::FieldEditContext;

/// How long a newly shown level keeps repainting while its pipelines build.
const PIPELINE_SETTLE_SECONDS: f64 = 4.0;
/// The height of the status strip under the level view.
pub const STATUS_STRIP_HEIGHT: f32 = 22.0;
/// How often an animating level repaints while the window has no focus.
const UNFOCUSED_REPAINT: std::time::Duration = std::time::Duration::from_millis(100);

/// What a tab not yet on the new renderer shows.
pub const NOT_YET_NOTE: &str = "This tag is not on the new renderer yet.";
/// The loading card's title while a level's tags load.
pub const LOADING_NOTE: &str = "Loading the level…";
/// The note when the tag's kit is not a loose folder.
pub const LOOSE_ONLY_NOTE: &str = "The level view reads loose editing kits only.";

/// The tag the panel shows, and where its kit's tags are.
#[derive(Clone, Copy)]
pub struct PanelTag<'a> {
    pub key: &'a str,
    /// The tag's path under the kit's tags, with its extension.
    pub display_path: &'a str,
    pub group_tag: u32,
    /// The group's name as the tag's game names it.
    pub group_name: Option<&'a str>,
    pub game: Option<GameId>,
    /// The editor's copy, unsaved edits and all.
    pub tag: &'a TagFile,
    pub tags_root: Option<&'a Path>,
    /// The kit's root folder as the kit names it (`KitLayout::root`); `None`:
    /// the tags folder's parent, as a kit is laid out by default.
    pub kit_root: Option<&'a Path>,
    pub definitions_root: Option<&'a Path>,
}

/// Whether the group (its tag and its name in the tag's game) is a
/// scenario, which the new renderer draws.
pub fn is_scenario(group_tag: u32, group_name: Option<&str>) -> bool {
    group_tag == u32::from_be_bytes(*b"scnr") && group_name.is_none_or(|name| name == "scenario")
}

/// A scenario's tag path for the loader: `\`-separated, without its
/// `.scenario` extension.
pub fn scenario_path(display_path: &str) -> String {
    let path = display_path.strip_suffix(".scenario").unwrap_or(display_path);
    path.replace('/', "\\")
}

/// When the walk's input last changed: the level, the camera, the toggle,
/// the layers, the placement types the hierarchy hides (P1-D).
#[derive(Debug, Clone, PartialEq)]
pub struct VisibleKey {
    pub level: u64,
    pub camera: FlyingCamera,
    pub size: [u32; 2],
    pub all_clusters: bool,
    pub layers: LevelLayers,
    pub hidden: Vec<ObjectType>,
}

/// The level view of one tab.
#[derive(Default)]
pub struct LevelViewInner {
    pub job: Option<LevelJob>,
    pub loaded: Option<Arc<LoadedLevel>>,
    pub error: Option<String>,
    pub started: bool,
    pub colour: DebugColour,
    pub all_clusters: bool,
    /// The camera, and the level it was placed for.
    pub camera: Option<(u64, FlyingCamera)>,
    pub cluster_state: CameraClusterState,
    /// The walk of the last frame drawn, and what it was walked for.
    pub visible: Option<(VisibleKey, Arc<VisibleLevel>)>,
    pub picked: Option<PickHit>,
    /// When the loaded level was first shown (egui time), by level.
    shown_since: Option<(u64, f64)>,
    /// The level's clock (module doc), restarted for each level loaded.
    pub clock: LevelClock,
    /// Animate off: the clock holds its moment.
    pub paused: bool,
    /// The layers drawn (the tab's; kept across loads).
    pub layers: LevelLayers,
    /// The layers the loaded level has, by level.
    pub available: Option<(u64, AvailableLayers)>,
    /// The editor's index of the shown level's placements (P1-C), by level.
    pub placement_index: Option<(u64, Arc<PlacementIndex>)>,
    /// The live sync with the scenario document (P3-C): patches, drag overrides, reload carry.
    pub live: crate::app::model_preview::next::editor::sync::LiveSync,
    /// What scene sound keeps for the tab (`publish_scene_sound`).
    pub scene_sound: ScenarioSoundState,
    /// The level walked with every cluster, by level and layers: drawn
    /// first while the view waits to be shown (POP-IN, `present`).
    warm: Option<((u64, LevelLayers), Arc<blam_render::render::render_visibility::VisibleSet>)>,
    /// The view's gate as its last frame left it, by level (`present`).
    gate: (u64, Arc<Mutex<blam_render::render::views::render_view_present::GateReport>>),
    /// What went wrong drawing the level, as the paint callback last wrote
    /// it, by level ([`LevelFrame::problems`](blam_render::render::views::render_view::LevelFrame::problems)),
    /// and the last problem logged, so each is logged once.
    problems: (u64, Arc<Mutex<Option<String>>>),
    logged_problem: Option<String>,
}

impl LevelViewInner {
    /// The loaded level's gate as its last frame left it (`present`).
    pub fn gate_report(&self) -> Option<blam_render::render::views::render_view_present::GateReport> {
        let loaded = self.loaded.as_ref()?;
        (self.gate.0 == loaded.id).then(|| *self.gate.1.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A fallback reload leaves the previous scene on the screen. Its
    /// block indices must never address the newer document's placements.
    pub(super) fn rows_ready(&self) -> bool {
        self.job.is_none() && self.live.rows_current() && !self.live.has_queued_revisions()
    }

    fn suspend_picking(&mut self, ctx: &egui::Context, key: &str) {
        self.picked = None;
        super::input::cancel_picking(ctx, key);
        let dragging = with_tab_state::<super::gizmo::GizmoState, _>(ctx, key, |state| {
            state.hover = None;
            state.drag.take().is_some()
        });
        // A committed transform keeps its preview during the reload.
        // Only an unfinished drag has been cancelled.
        if dragging {
            self.live.clear_overrides();
        }
    }
}

/// Whether two function lists sent to the sound world are the same, NaN
/// (an inactive function) equal to NaN.
fn same_functions(a: &[(String, f32)], b: &[(String, f32)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((an, av), (bn, bv))| an == bn && av.to_bits() == bv.to_bits())
}

/// [`LevelViewInner`] shared, for egui memory.
#[derive(Clone, Default)]
pub struct LevelView(pub Arc<Mutex<LevelViewInner>>);

impl LevelViewInner {
    /// Start a load with the editor's copies of open resource tags.
    fn start_with(
        &mut self, ctx: &egui::Context, request: LevelRequest, creation: blam_sim::objects::object_placement::CreationOptions,
        documents: Vec<(String, String, blam_tags::TagFile)>, refresh: Option<OdstPlacementRefresh>,
    ) {
        self.started = true;
        self.job = Some(crate::app::model_preview::next::level::load::load_level_job_with_documents(ctx, request, creation, documents, refresh));
    }

    /// Take a finished load: a new level resets the camera and the pick.
    /// What finished, for the log.
    fn poll(&mut self, ctx: &egui::Context, tag: &PanelTag<'_>) -> Option<Result<Arc<LoadedLevel>, String>> {
        let result = self.job.as_ref().and_then(LevelJob::poll)?;
        self.job = None;
        match &result {
            Ok(loaded) => {
                use crate::app::model_preview::next::editor::edit::{remap_merged_subjects, subject_merges};
                if let Some(previous) = &self.loaded
                    && remap_merged_subjects(ctx, tag.key, subject_merges(previous), subject_merges(loaded))
                {
                    sidebar::log::push(ctx, tag.key, LogLevel::Warning, "The resource owners changed. The queued edit was cancelled.");
                }
                self.loaded = Some(Arc::clone(loaded));
                self.error = None;
                self.picked = None;
                self.visible = None;
                self.cluster_state = CameraClusterState::default();
                // At the game's tick rate (Halo CE 30, the MCC games 60): the
                // picture and the sound step on one tick count.
                self.clock = tag.game.map_or_else(LevelClock::default, LevelClock::for_game);
            }
            Err(error) => self.error = Some(error.clone()),
        }
        Some(result)
    }
}

/// The camera a finished load starts with: a later load of the tab's
/// scenario (another zone set or BSP) keeps the camera where it was, moved
/// to the new level's id; with no camera yet (the first load) there is none,
/// and the level's start camera is used.
fn carried_camera(camera: Option<(u64, FlyingCamera)>, level: u64) -> Option<(u64, FlyingCamera)> {
    camera.map(|(_, camera)| (level, camera))
}

/// Draw the preview panel for `tag` under wgpu, with the tab's field-edit
/// context for the cards that read or queue edits (`None` where there is
/// none, as in a headless shot).
///
/// The tab never scrolls: the panel takes exactly the rest of the page (no
/// least height, which overflowed a short pane into a scrolling page), draws
/// in a child that cannot grow the page past it, and keeps any scroll left
/// over (the card column at its end, the toolbar, the strip) from the tag
/// page's scroll area, which on a trackpad rubber-bands even when nothing
/// overflows. The view takes its own scroll ([`level_input`]);
/// only the sidebar's card column scrolls.
/// `objectives` is the scenario's AI Objectives page state, which the
/// floating AI Objectives window shares with the page's own tab.
pub fn draw_panel(
    ui: &mut egui::Ui,
    tag: &PanelTag<'_>,
    edit: Option<&mut FieldEditContext<'_>>,
    objectives: Option<&mut crate::app::editor::objectives::ObjectivesViewState>,
) {
    let size = egui::vec2(ui.available_width().max(1.0), ui.available_height().max(1.0));
    let (page, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut page_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("scenario_page")
            .max_rect(page)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    draw_page(&mut page_ui, page, tag, edit, objectives);
    hold_page_still(ui);
}

/// Keep the tag page from scrolling with what the panel left of this
/// frame's scroll, while the pointer is over the page (its header too:
/// nothing there scrolls, and the header widgets that take the wheel drew
/// before this).
fn hold_page_still(ui: &egui::Ui) {
    if ui.rect_contains_pointer(ui.clip_rect()) {
        ui.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
    }
}

/// The panel in `page`.
fn draw_page(
    ui: &mut egui::Ui,
    page: egui::Rect,
    tag: &PanelTag<'_>,
    mut edit: Option<&mut FieldEditContext<'_>>,
    objectives: Option<&mut crate::app::editor::objectives::ObjectivesViewState>,
) {
    let failure = host(ui.ctx()).and_then(|host| host.failure.clone());
    if let Some(failure) = failure {
        centre_note(ui, page, &format!("The new renderer could not start: {failure}"), ui.visuals().error_fg_color);
        return;
    }
    if !is_scenario(tag.group_tag, tag.group_name) {
        centre_note(ui, page, NOT_YET_NOTE, ui.visuals().weak_text_color());
        return;
    }
    let rects = panel_rects(ui.ctx(), tag.key, page);
    let state = with_tab_state::<LevelView, _>(ui.ctx(), tag.key, |view| view.clone());
    let mut inner = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    // The scenario's open resource tags (F15: the moves of the placements
    // they hold are written there): the view's stamp, sync and reloads read
    // them as they read the scenario's document.
    let merge_inputs = |loaded: Option<&LoadedLevel>| {
        use crate::app::model_preview::next::editor::edit::{level_stamp, merged_documents};
        let documents = merged_documents(edit.as_ref().and_then(|edit| edit.open_tags), loaded);
        let stamp = edit.as_ref().map(|edit| level_stamp(edit.document_revision, &documents));
        (documents, stamp)
    };
    let (merged_docs, stamp) = merge_inputs(inner.loaded.as_deref());
    let request = |selection: Option<BspSelection>| -> Option<LevelRequest> {
        Some(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tag.tags_root?.to_path_buf(),
            kit_root: tag.kit_root.map(Path::to_path_buf),
            game: tag.game?,
            definitions_root: tag.definitions_root?.to_path_buf(),
            scenario: scenario_path(tag.display_path),
            document: Some(tag.tag.clone()),
            selection,
        })
    };
    if !inner.started {
        match request(None) {
            Some(request) => {
                let documents = inner.live.initial_load_started(
                    stamp,
                    edit.as_ref().map(|edit| edit.document_revision),
                    edit.as_ref().and_then(|edit| edit.open_tags),
                    tag.tag,
                    request.game,
                );
                inner.start_with(
                    ui.ctx(),
                    request,
                    crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key),
                    documents,
                    None,
                );
            }
            None => {
                inner.started = true;
                inner.error = Some(LOOSE_ONLY_NOTE.to_owned());
                sidebar::log::push(ui.ctx(), tag.key, LogLevel::Error, LOOSE_ONLY_NOTE);
            }
        }
    }
    if let (Some(stamp), Some(edit)) = (stamp, edit.as_ref()) {
        if inner.live.should_load_replacement(stamp) {
            let selection = inner.job.as_ref().map(|job| job.selection)
                .unwrap_or_else(|| inner.loaded.as_ref().and_then(|loaded| loaded.selection));
            if let Some(request) = request(selection) {
                let documents = if request.game == GameId::Halo3Odst {
                    inner.live.initial_load_started(Some(stamp), Some(edit.document_revision), edit.open_tags, tag.tag, request.game)
                } else {
                    inner.live.load_started(Some(stamp));
                    crate::app::model_preview::next::editor::edit::load_documents(&merged_docs)
                };
                inner.start_with(
                    ui.ctx(), request, crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key),
                    documents, None,
                );
            }
        } else if !inner.live.document_replaced(stamp)
            && let Some(loaded) = inner.loaded.clone()
        {
            inner.live.observe_revision(&loaded, stamp, edit.document_revision, tag.tag, &merged_docs);
        }
    }
    let before_poll = inner.loaded.as_ref().map(|loaded| loaded.id);
    if let Some(finished) = inner.poll(ui.ctx(), tag) {
        match &finished {
            Ok(loaded) => {
                // A later load of this tab's scenario (another zone set or
                // BSP) keeps the camera where the user left it; only the
                // first load starts at the level's start camera.
                inner.camera = carried_camera(inner.camera, loaded.id);
                if let Some((camera, clock)) = inner.live.adopt_loaded(loaded) {
                    if let Some(camera) = camera {
                        inner.camera = Some((loaded.id, camera));
                    }
                    inner.clock = clock;
                    // The same level reloaded: its time carries on, marked a
                    // reload (a new epoch), and the scene's sound plan is read
                    // again and reconciled into the tab's world.
                    inner.clock.discontinuity(blam_sim::game::world_clock::Discontinuity::Reload);
                    inner.scene_sound.reloaded = true;
                }
            }
            Err(_) => {
                let level = inner.loaded.as_ref().map(|loaded| loaded.id);
                inner.live.load_failed(level);
            }
        }
        log_load(ui.ctx(), tag.key, &finished);
    }
    // A new merge log defines the actual source ordinals. Fold in the
    // open resources again before comparing the worker and editor stamps.
    let (merged_docs, stamp) = if let Some(loaded) = inner.loaded.clone()
        && Some(loaded.id) != before_poll
    {
        let (documents, stamp) = merge_inputs(Some(&loaded));
        if let (Some(edit), Some(stamp)) = (edit.as_ref(), stamp) {
            inner.live.observe_revision(&loaded, stamp, edit.document_revision, tag.tag, &documents);
        }
        (documents, stamp)
    } else {
        (merged_docs, stamp)
    };
    // P3-C: follow the document (patch, or the fallback reload keeping the camera and selection).
    if let (Some(loaded), Some(stamp)) = (inner.loaded.clone(), stamp)
        && inner.job.is_none()
        && !inner.live.document_replaced(stamp)
    {
        use crate::app::model_preview::next::editor::sync::SyncResponse;
        let creation = crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key);
        let mut builder = blam_render::render::render_scene_patch::object_builder(&loaded);
        let queued = inner.live.pop_revision();
        let stamp = queued.as_ref().map_or(stamp, |revision| revision.stamp);
        let provider = || {
            let provider = crate::core::source::store::loose_tags(tag.tags_root?, tag.game?, tag.definitions_root?);
            let scenario = scenario_path(tag.display_path);
            if let Some(revision) = &queued {
                return Some(revision.provider(provider, &scenario));
            }
            let mut provider = provider.with_document("scenario", &scenario, tag.tag.clone());
            for (group, path, document) in crate::app::model_preview::next::editor::edit::load_documents(&merged_docs) {
                provider = provider.with_document(&group, &path, document);
            }
            Some(provider)
        };
        match inner.live.sync(&loaded, stamp, &creation, provider, builder.as_deref_mut()) {
            SyncResponse::Patched { .. } => {
                let index = inner.live.index(&loaded);
                inner.placement_index = Some((loaded.id, index));
                inner.visible = None;
            }
            SyncResponse::Reload { why } => {
                if let Some(mut request) = request(loaded.selection) {
                    let documents = if let Some(revision) = &queued {
                        request.document = Some((*revision.scenario).clone());
                        revision.load_documents()
                    } else {
                        crate::app::model_preview::next::editor::edit::load_documents(&merged_docs)
                    };
                    let camera = inner.camera.filter(|(id, _)| *id == loaded.id).map(|(_, camera)| camera);
                    let clock = inner.clock;
                    let refresh = inner.live.placement_refresh(&loaded);
                    inner.live.begin_reload(loaded.id, stamp, camera, clock);
                    inner.start_with(ui.ctx(), request, creation, documents, refresh);
                    sidebar::log::push(ui.ctx(), tag.key, LogLevel::Info, format!("reloaded: {why}"));
                }
            }
            SyncResponse::Failed(why) => sidebar::log::push(ui.ctx(), tag.key, LogLevel::Warning, format!("the view could not follow the document: {why}")),
            SyncResponse::Overlays | SyncResponse::Unchanged | SyncResponse::Waiting => {}
        }
        for note in std::mem::take(&mut inner.live.notes) {
            sidebar::log::push(ui.ctx(), tag.key, LogLevel::Warning, note);
        }
        if inner.job.is_none() && inner.live.has_queued_revisions() {
            ui.ctx().request_repaint();
        }
    }
    // The structure overlays' kit reads (P2-C): CE/H2 palettes and
    // pathfinding, each once per level, only when due.
    if let Some(loaded) = inner.loaded.clone() {
        crate::app::model_preview::next::overlay::structure::prime(ui.ctx(), tag.key, &loaded, || {
            let provider = crate::core::source::store::loose_tags(tag.tags_root?, tag.game?, tag.definitions_root?)
                .with_document("scenario", &scenario_path(tag.display_path), tag.tag.clone());
            Some(provider)
        });
    }
    // Scene sound needs the tab's kit (its playback world is the tab's),
    // whether its pane has focus and its language; taken before the cards
    // take the edit context. None in a headless view.
    let scene_sound = edit.as_ref().and_then(|edit| {
        Some(ScenarioSoundCx {
            kit: edit.kit?, focused: edit.sound.has_focus, language: edit.sound.language.map(str::to_owned),
            pose_documents: edit.sound.pose_documents,
        })
    });
    // The toolbar and the cards draw before the view, so what they change
    // shows this frame, and a flyout's Esc is taken before the view hears it.
    let mut requests = PanelRequests::default();
    let rows_ready = stamp.is_none() || inner.loaded.is_none() || inner.rows_ready();
    if !rows_ready && crate::app::model_preview::next::editor::edit::discard_stale_requests(ui.ctx(), tag.key) {
        sidebar::log::push(ui.ctx(), tag.key, LogLevel::Warning, "The placement rows changed. The queued edit was cancelled.");
    }
    {
        let mut cx = CardCx {
            ctx: ui.ctx().clone(),
            tab_key: tag.key,
            game: tag.game,
            tag: tag.tag,
            loaded: inner.loaded.clone().filter(|_| rows_ready),
            view: &mut inner,
            edit: edit.as_deref_mut().filter(|_| rows_ready),
            revealed: false,
            in_flyout: false,
            requests: &mut requests,
        };
        draw_toolbar(ui, rects.toolbar, sidebar::REGISTRY, &mut cx);
        sidebar::draw_sidebar(ui, &rects.sidebar, sidebar::REGISTRY, &mut cx);
    }
    sidebar::ai_objectives::draw_window(ui.ctx(), tag.key, tag.tag, tag.game, edit, objectives);
    if let Some(selection) = requests.selection
        && let Some(request) = request(selection)
    {
        inner.live.load_started(stamp);
        inner.start_with(
            ui.ctx(),
            request,
            crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key),
            crate::app::model_preview::next::editor::edit::load_documents(&merged_docs),
            None,
        );
    }
    // The lighting and sound overlays' reads (P2-D): when a kind is on but
    // its card is closed, and after a reload.
    if let Some(loaded) = inner.loaded.clone() {
        crate::app::model_preview::next::overlay::lights::start_read(ui.ctx(), tag.key, &loaded, false, || request(None));
        crate::app::model_preview::next::overlay::sound::start_read(ui.ctx(), tag.key, &loaded, false, || request(None));
    }
    let (view, strip) = (rects.view, rects.strip);
    if view.width() < 1.0 || view.height() < 1.0 {
        return;
    }
    let Some(loaded) = inner.loaded.clone() else {
        // No scene behind the card while the level's tags load (POP-IN):
        // the object preview's loading rings, or what went wrong.
        match &inner.error {
            Some(error) => {
                ui.painter_at(view).rect_filled(view, 0.0, crate::app::ui_kit::style::editor_bg());
                centre_note(ui, view, &format!("The level did not load: {error}"), ui.visuals().error_fg_color);
            }
            // No tag count yet: `predicted_tags` waits on tag prediction.
            None => {
                super::present::draw_loading_card(ui, view, LOADING_NOTE, &blam_render::render::views::render_view_present::LoadingProgress::default());
            }
        }
        draw_status_strip(ui, strip, view, tag.key, tag.game, &inner, None);
        return;
    };
    // P2-E: the debug objects' collision and physics models, read on a worker when first wanted.
    crate::app::model_preview::next::overlay::objects::service_debug_models(ui.ctx(), tag.key, &loaded, || {
        Some(crate::app::model_preview::next::overlay::objects::KitRoots {
            tags_root: tag.tags_root?.to_path_buf(),
            definitions_root: tag.definitions_root?.to_path_buf(),
            game: tag.game?,
        })
    });
    draw_level_view(ui, view, tag, &loaded, &mut inner, rows_ready);
    if let Some(scene_sound) = &scene_sound {
        publish_scene_sound(ui.ctx(), tag, scene_sound, &loaded, &mut inner, &merged_docs);
    }
    draw_status_strip(ui, strip, view, tag.key, tag.game, &inner, Some(&loaded));
}

/// What scene sound needs of the tab's editor.
struct ScenarioSoundCx<'a> {
    kit: crate::app::kits::kit::KitId,
    focused: bool,
    language: Option<String>,
    pose_documents: Option<&'a std::collections::HashMap<String, crate::core::document::TagDocument>>,
}

/// A placement row the editor deleted or inserted: what the scenario's
/// scene sound needs to keep a shifted placement's sound identity across
/// the fallback reload the edit brings (`SoundWorld::reconcile_with_edits`;
/// host-owners.md #1: "Preservation of B uses the known deletion, not a
/// guess from matching names").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementRowEdit {
    /// The row was deleted: the rows after it moved up one.
    Deleted(SubjectRef),
    /// A row was inserted here: it and the rows after it moved down one.
    #[allow(dead_code, reason = "the editor appends new rows (no shift) and does not yet report an undone delete; kept for the reconcile contract and its tests")]
    Inserted(SubjectRef),
}

/// The row edits noted since the tab's level loaded, in order
/// ([`note_placement_row_edits`]).
#[derive(Debug, Clone, Default)]
struct PendingRowEdits(Vec<PlacementRowEdit>);

pub(super) fn placement_rows_pending(ctx: &egui::Context, tab_key: &str) -> bool {
    with_tab_state::<PendingRowEdits, _>(ctx, tab_key, |pending| !pending.0.is_empty())
}

/// Note placement row edits the editor applied to the tab's document, in
/// the order they applied (a batch's deletions highest index first per
/// block, as `SelectionAfter::Deleted` holds them). The scene sound plan
/// of the level the edit reloads is reconciled with them
/// (`publish_scene_sound`). Only placement rows count; other subjects are
/// passed over.
pub fn note_placement_row_edits(ctx: &egui::Context, tab_key: &str, edits: &[PlacementRowEdit]) {
    let placements = edits.iter().copied().filter(|edit| matches!(edit, PlacementRowEdit::Deleted(SubjectRef::Placement { .. }) | PlacementRowEdit::Inserted(SubjectRef::Placement { .. })));
    with_tab_state::<PendingRowEdits, _>(ctx, tab_key, |pending| pending.0.extend(placements));
}

/// The sound world's [`RowEdit`] for a placement row edit, its source block
/// named as the sound plan names it (`sound_scene.rs`: the scenario's path
/// for its own block, the merged tag's path for a resource's or child
/// scenario's, by `edit_tag_of`); `None` for a subject that is not a
/// placement or whose merge source the level does not hold.
///
/// [`RowEdit`]: blam_sim::sound::sound_world::RowEdit
fn row_edit_of(edit: &PlacementRowEdit, scenario_path: &str, merges: &blam_sim::scenario::scenario::MergeLog) -> Option<blam_sim::sound::sound_world::RowEdit> {
    use blam_sim::scenario::scenario_edit::{EditTag, edit_tag_of};
    use blam_sim::sound::sound_world::RowEdit;
    let (PlacementRowEdit::Deleted(subject) | PlacementRowEdit::Inserted(subject)) = edit;
    let SubjectRef::Placement { source, kind, block_index } = *subject else { return None };
    let source = match edit_tag_of(source.into(), merges)? {
        EditTag::Scenario => scenario_path.to_owned(),
        EditTag::Merged { path, .. } => path,
    };
    let kind = kind.into();
    Some(match edit {
        PlacementRowEdit::Deleted(_) => RowEdit::Deleted { source, kind, block_index },
        PlacementRowEdit::Inserted(_) => RowEdit::Inserted { source, kind, block_index },
    })
}

/// The tab's scene sound bookkeeping (`publish_scene_sound`).
#[derive(Default)]
pub struct ScenarioSoundState {
    /// The level the last plan was asked for.
    level: Option<u64>,
    /// The level just loaded is the same one reloaded (the fallback
    /// reload): its plan is reconciled into the world, not a fresh world.
    reloaded: bool,
    /// The picture's time while the clock runs for the sound alone, by
    /// level (module doc).
    picture_time: Option<(u64, f32)>,
    /// The last step published (a frame that did not tick publishes none).
    last_sequence: Option<(u64, u32)>,
    /// The plan and level the published row deltas were addressed to.
    tick_plan: Option<crate::app::audio::scene::LevelPlanStamp>,
    row_level: Option<u64>,
    /// The reload's clock boundary can arrive before its sound plan.
    pending_reload: bool,
    /// Where the listener was, for a jump.
    listener: Option<[f32; 3]>,
    /// The listener's cluster, looked up once per camera move, with the
    /// level (`LoadedLevel::id`) and position it was looked up for
    /// ([`listener_cluster_for`]).
    cluster: Option<ClusterQuery>,
    /// The live patch the owners were last posed from, and the objects it
    /// had moved off their loaded placement.
    patch: Option<Arc<crate::app::model_preview::next::editor::sync::LivePatch>>,
    moved: Vec<u32>,
    /// The plan inputs' revision the owners' markers and functions were
    /// last sent for, and the function values sent, by level object (each
    /// is sent again only when it changes).
    inputs_revision: Option<u64>,
    sent_functions: std::collections::HashMap<u32, Vec<(String, f32)>>,
    /// The function values sent for answering ancestors by locator
    /// (`OwnerInputs::ancestors`), each sent again only when it changes.
    sent_ancestors: std::collections::HashMap<blam_sim::sound::sound_scene::OwnerLocator, Vec<(String, f32)>>,
    /// `Level::objects` index → the object table's, by level.
    table_index: Option<(u64, std::collections::HashMap<u32, usize>)>,
    /// The live patch the deleted owners were last worked out from, and the
    /// level objects it deletes or replaces (`replaced_owners`): the plan
    /// is read without them, and each goes to the world once as removed.
    deleted_patch: Option<Arc<crate::app::model_preview::next::editor::sync::LivePatch>>,
    deleted: Vec<u32>,
    /// Owners deleted since the last step was published.
    pending_removed: Vec<u32>,
    /// Reach: the scene's one rain amount for audio, sampled at the camera
    /// on a step that advanced the game and kept for a redraw
    /// (`ReachRainAudio`; weather-order.md: audio reads the last completed
    /// sample). One per scene: a new level starts a new one.
    rain: blam_sim::effects::rain_reach::ReachRainAudio,
    /// The level `rain` was sampled for.
    rain_level: Option<u64>,
    /// Reach: Sapien's activation inputs for the level's objects
    /// ([`reach_unrefreshed_owners`]), with the level (`LoadedLevel::id`)
    /// they were built for.
    reach_activation: Option<(u64, blam_sim::sound::sound_world::ReachSapienActivation)>,
}

/// Scene sound for the scenario tab (unified sound engine spec §10.1): ask
/// for the level's sound plan when the level (or a setting the plan is read
/// with) changed, read off the UI thread through the kit's tag view with the
/// editor's documents; then publish the clock's step with the flying camera
/// as the listener (its cluster, a jump), the placements the live patch
/// moved as owner poses, explicit pause (Animate off) and focus.
///
/// The owners the plan places sound on at markers get their markers posed
/// (the model's, under the object's region permutations, composed with
/// where it stands now: `ce-moving-marker.md`, a marker is posed each step,
/// not baked), and the object functions their loops read, at rest
/// (`LevelObjects::function_at_rest`; `vehicle-inputs.md`: an idle object
/// reads its authored rest value, never a default 1), each sent again only
/// when the plan, the object's place or a value changed. Both come from the
/// level's object table, which Halo 3, ODST, Reach and Halo 4 keep. Halo CE
/// and Halo 2 levels keep none: their markers come from the
/// `ObjectMarkerTable` the plan was read with (`scene::object_markers_of`:
/// CE's gbxmodel markers under the regions its desired permutation draws,
/// Halo 2's render model marker groups under its variant's regions; the
/// same table the plan's owners hold, so host and plan agree,
/// [`supply_table_markers`]); Halo CE objects' functions come from the CE
/// frame's per-object values (`A out` … `D out` at the clock's time:
/// [`supply_ce_functions`]; CE `0x803500` reads the object's own output
/// slot, with no parent walk and no variant children). Halo 2's come from
/// the definitions the plan's job read for this host
/// (`scene::rest_functions_of`, `RestFunctionTable`): each root's
/// functions at rest under its placement's inputs, as the other titles'
/// `LevelObjects::function_at_rest` gives them (Halo 2
/// `object_get_function_value` `0x86F2F0`), and each answering variant
/// child's by locator ([`supply_rest_functions`]).
///
/// A placement root that makes no sound (no owner in the plan) still
/// carries its planned variant children: the plan's inputs address it by
/// its level object (`scene::silent_roots`), so its children are posed
/// with it and get the values it answers for them.
///
/// Variant children follow their root (contract 6): every root pose sent
/// this step carries the plan's children with it, from the root's posed
/// markers ([`compose_children`], `scene::child_poses`).
///
/// Halo 2's weather intensity is the global fade's current value, which
/// BSP load sets to [`WEATHER_INTENSITY_AT_LOAD`] and only scripts change
/// (`weather-writers.md`: init `0x6AAC59` writes 1, the audio scale block
/// `0x4521B9` reads current `0xE953E4`; `weather-order.md`: audio reads the
/// last published value). The preview runs no scripts, so it stays 1;
/// Reach sends the rain amount at the camera (`RainParameters.amount`,
/// weather-writers.md `0x144D8D7D4`), from the level's weather read with
/// the plan (`scene::reach_weather_of`) through the scene's one
/// [`ReachRainAudio`], which samples only on a step that advanced the game
/// (a redraw keeps the last amount); before the weather is read it sends
/// none (dry). Every other game sends none (H4/H2AMP's getter was never
/// published to audio in the tested builds, weather-order.md).
///
/// ODST sends whether it rains at the camera (`SceneTick::raining`): the
/// `Raining` flag (`0x8`, which switches footsteps to their rain materials,
/// footfalls.md) of the atmosphere setting of the camera's cluster
/// (`Halo3LevelAssembly::raining`, the setting `get_atmosphere_setting`
/// gives the renderer); outside every cluster, or another game, none. The
/// card's "Raining" override wins over it.
///
/// [`ReachRainAudio`]: blam_sim::effects::rain_reach::ReachRainAudio
///
/// The environment's disabled palettes (`EnvironmentPlan::disabled_palettes`,
/// Reach's live palette mask) stay empty: the scenario preview keeps no
/// live palette mask (the game's comes from scripts at runtime,
/// `reach-transition-gate.md`, `reach-cluster-defaults.md`), so no palette
/// is disabled.
///
/// [`WEATHER_INTENSITY_AT_LOAD`]: blam_sim::render::render_weather_halo2::WEATHER_INTENSITY_AT_LOAD
///
/// Deletions: an object the live patch gives another type or variant
/// ([`replaced_owners`]) is sent once as removed (the world retires it and
/// its effect runs end as the title's teardown does, `scene::cancel_removed`:
/// Halo 4 and H2AMP detach them until their `death_delay` runs out, other
/// titles cancel them), and the plan is
/// read without it (`scene::level_job`'s `deleted`; putting it back plans it
/// again). An object the edit leaves on no active BSP (Sapien deletes it,
/// `creation_change`) comes through `LivePatch::deleted` the same way.
/// Moving devices and machines are not posed (the level exposes no moving
/// state; the plan's initial transforms stand): the Sound card's device
/// audition emits the edges a motion would and moves the machine's door
/// occluders over the same travel (a preview override). The level plays no
/// clip (`ClipMotion::None`); the card's animation audition plays a placed
/// object's clip through its cues (`scene::AnimationAudition`).
fn publish_scene_sound(ctx: &egui::Context, tag: &PanelTag<'_>, cx: &ScenarioSoundCx, loaded: &Arc<LoadedLevel>, inner: &mut LevelViewInner, merged: &[crate::app::model_preview::next::editor::edit::MergedDocument<'_>]) {
    use crate::app::audio::scene::{self, ClipMotion, KitRoots, PlaybackKey, Replace, SceneTick, SceneTickSource};
    use blam_sim::game::world_clock::Discontinuity;
    use blam_sim::sound::sound_commands::ListenerState;
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    if !scene::enabled(ctx) {
        inner.scene_sound = ScenarioSoundState::default();
        return;
    }
    let (Some(game), Some(tags_root), Some(definitions_root)) = (tag.game, tag.tags_root, tag.definitions_root) else { return };
    let key = PlaybackKey { kit: cx.kit, key: tag.key.to_owned() };
    let rows_ready = inner.rows_ready();
    if rows_ready && placement_rows_pending(ctx, tag.key) {
        with_tab_state::<PendingRowEdits, _>(ctx, tag.key, |pending| pending.0.clear());
        ctx.request_repaint();
    }
    // The owners the editor deleted or replaced, once per live patch: each
    // goes to the world as removed (its effect runs stop with it), and the
    // plan is read without them, so one put back is planned again.
    let live_patch = inner.live.patch(loaded).cloned();
    let newly_deleted = {
        let state = &mut inner.scene_sound;
        if state.row_level != Some(loaded.id) {
            state.row_level = Some(loaded.id);
            state.deleted.clear();
            state.pending_removed.clear();
            state.deleted_patch = None;
            state.patch = None;
            state.moved.clear();
            state.last_sequence = None;
            state.pending_reload = false;
        }
        if state.deleted_patch.as_ref().map(Arc::as_ptr) != live_patch.as_ref().map(Arc::as_ptr) {
            let deleted = replaced_owners(&loaded.level, live_patch.as_deref());
            state.pending_removed.retain(|row| deleted.contains(row));
            let added = newly_removed(&state.deleted, &deleted);
            state.deleted = deleted;
            state.deleted_patch = live_patch;
            added
        } else {
            Vec::new()
        }
    };
    // The plan: a new level, a reload of this one, a deletion, or a setting
    // changed.
    let edits = scene::PoseDocuments::of(game, tags_root, cx.pose_documents);
    let source = edits.stamp(plan_source(loaded.id, &inner.scene_sound.deleted));
    // During revision replay the editor supplies the latest open tags
    // while the loaded level still addresses an intermediate set of
    // placements. Never build an audio plan by mixing the two versions.
    // The last accepted plan can still receive its own listener updates.
    if rows_ready && let Some(stamp) = scene::wants_plan(ctx, &key, source, cx.language.as_deref()) {
        let state = &mut inner.scene_sound;
        let replace = if state.level.is_none_or(|level| level == loaded.id) || state.reloaded { Replace::Reconcile } else { Replace::Fresh };
        if replace == Replace::Fresh {
            // Another level's world: its removals are moot.
            state.pending_removed.clear();
        }
        let document = inner.live.loaded_document(loaded.id);
        let history = placement_history(ctx, tag.key, document, &loaded.level.scenario, merged);
        state.level = Some(loaded.id);
        state.reloaded = false;
        let kit = KitRoots { tags_root: tags_root.to_path_buf(), definitions_root: definitions_root.to_path_buf(), game };
        let mut documents = edits.snapshot();
        documents.extend(merged.iter().map(|doc| (doc.group.clone(), doc.path.clone(), Arc::new(doc.tag.clone()))));
        let job = scene::level_job(kit, Arc::clone(loaded), scenario_path(tag.display_path), tag.tag.clone(), documents, state.deleted.clone(), scene::owner_functions_of(ctx, &key), document);
        scene::request_level_plan(ctx, key.clone(), stamp, replace, cx.language.clone(), job, history, (game == GameId::Halo2).then(|| edits.stamp(0)));
    }
    let state = &mut inner.scene_sound;
    state.pending_removed.extend(newly_deleted);
    let Some(mut step) = inner.clock.step() else { return };
    let sequence = (step.sequence, step.epoch);
    if state.last_sequence != Some(sequence) && step.discontinuity == Some(Discontinuity::Reload) {
        state.pending_reload = true;
    }
    let Some((_, camera)) = inner.camera.filter(|(id, _)| *id == loaded.id) else { return };
    let position = [camera.position.x, camera.position.y, camera.position.z];
    let listener = ListenerState { position, forward: camera.forward(), up: camera.up(), velocity: [0.0; 3], scale: 1.0 };
    let plan_inputs = scene::level_owner_inputs(ctx, &key, loaded.id);
    let mut tick = SceneTick {
        key,
        source: SceneTickSource::Level(plan_inputs.as_ref().map(|(plan, _)| *plan)),
        step,
        listener,
        listener_teleported: false,
        listener_cluster: Default::default(),
        weather: None,
        raining: None,
        owners: Vec::new(),
        ancestor_functions: Vec::new(),
        removed: Vec::new(),
        skipped: Vec::new(),
        clip: ClipMotion::None,
        paused: inner.paused,
        focused: cx.focused,
    };
    let Some((plan, inputs)) = plan_inputs else {
        // Keep focus and pause current. Leave the dirty inputs and removals
        // for the first step that can address the accepted level's rows.
        scene::publish(ctx, tick);
        return;
    };
    let fresh_plan = state.tick_plan != Some(plan);
    if state.last_sequence == Some(sequence) {
        if !fresh_plan && !state.pending_reload && state.pending_removed.is_empty()
            && state.patch.as_ref().map(Arc::as_ptr) == inner.live.patch(loaded).map(Arc::as_ptr)
        {
            return;
        }
        // A paused redraw can still owe initial poses or removals. It must
        // not travel the already-consumed animation interval a second time.
        step.from = step.to;
        step.discontinuity = None;
    }
    if std::mem::take(&mut state.pending_reload) {
        step.discontinuity = Some(Discontinuity::Reload);
    }
    state.last_sequence = Some(sequence);
    state.tick_plan = Some(plan);
    if fresh_plan {
        state.inputs_revision = None;
    }
    // A jump: farther than the camera could fly this frame at forty times
    // its speed (Shift and Ctrl held), twice over.
    let dt = ctx.input(|input| input.stable_dt).max(1.0 / 30.0);
    let reach = camera.speed.max(1.0) * 40.0 * dt * 2.0 + 1.0;
    let listener_teleported = state.listener.is_some_and(|previous| {
        let d: f32 = (0..3).map(|axis| (previous[axis] - position[axis]).powi(2)).sum();
        d.sqrt() > reach
    });
    state.listener = Some(position);
    let listener_cluster = listener_cluster_for(&mut state.cluster, loaded.id, position, || blam_sim::sound::sound_environment_definitions::listener_cluster(&loaded.level, position));
    // Owners the live patch moved (or put back), once per patch.
    let patch = inner.live.patch(loaded).cloned();
    let mut ancestor_functions: Vec<(blam_sim::sound::sound_scene::OwnerLocator, Vec<(String, f32)>)> = Vec::new();
    let mut owners: Vec<OwnerPose> = if fresh_plan || state.patch.as_ref().map(Arc::as_ptr) != patch.as_ref().map(Arc::as_ptr) {
        let poses = patched_poses(&loaded.level, patch.as_deref(), &mut state.moved)
            .into_iter()
            .map(|(owner, transform)| OwnerPose { owner: OwnerRef::LevelObject(owner), transform, markers: Vec::new(), functions: Vec::new(), node_zero: None, teleported: true, speed: None })
            .collect();
        state.patch = patch;
        poses
    } else {
        Vec::new()
    };
    // The plan's markers and functions, for the owners that read them,
    // then the variant children of every root posed this step.
    {
        let revision = plan.revision;
        let time = step.to.0 as f32 / step.tick_rate.max(1.0);
        let patch = state.patch.clone();
        if let Some(table) = level_object_table(loaded) {
            supply_owner_inputs(&loaded.level, table, loaded.id, patch.as_deref(), (inputs.as_slice(), revision), time, state, &mut owners, &mut ancestor_functions);
            // Halo 3 and ODST place a named marker the model lacks at node
            // zero (`OwnerPose::node_zero`, family-lifetimes.md: H3
            // "supplied node zero from the object's node array"); every
            // pose sent carries it, as the world takes it from each pose.
            // Reach and Halo 4 play such a miss at the object point and do
            // not read it.
            if matches!(game, GameId::Halo3 | GameId::Halo3Odst)
                && let Some((_, index_of)) = state.table_index.as_ref()
            {
                supply_node_zero(table, index_of, &mut owners);
            }
        } else {
            // Halo CE and Halo 2: no object table; the markers come from the
            // table the plan was read with (`scene::object_markers_of`).
            let fresh = state.inputs_revision != Some(revision);
            if let Some(ce) = loaded.scene.ce.as_ref() {
                supply_ce_functions(&loaded.level, &ce.objects, patch.as_deref(), (inputs.as_slice(), revision), time, state, &mut owners);
            }
            // Halo 2: its roots' and answering children's functions at
            // rest, from the definitions the plan's job read.
            if game == GameId::Halo2
                && let Some(table) = scene::rest_functions_of(ctx, &tick.key)
            {
                supply_rest_functions(&loaded.level, &table, patch.as_deref(), inputs.as_slice(), fresh, time, state, &mut owners, &mut ancestor_functions);
            }
            if let Some(markers) = scene::object_markers_of(ctx, &tick.key) {
                supply_table_markers(&loaded.level, &markers, patch.as_deref(), inputs.as_slice(), fresh, &mut owners);
                // Halo 2 places a named marker that cannot supply a
                // transform at node zero (family-lifetimes.md, "Native
                // results": H2 "the marker routine filled the node-zero
                // matrix. The sound caller consumed its position even
                // though the named lookup returned no match"); the table
                // keeps each object's node zero beside its markers. Halo
                // CE's miss allocates nothing ("A nonempty name that missed
                // prevented allocation"): its table holds none.
                if game == GameId::Halo2 {
                    supply_table_node_zero(&markers, &mut owners);
                }
            }
            state.inputs_revision = Some(revision);
        }
        compose_children(inputs.as_slice(), &mut owners);
    }
    let weather = match game {
        GameId::Halo2 => Some(blam_sim::render::render_weather_halo2::WEATHER_INTENSITY_AT_LOAD),
        GameId::HaloReach => {
            if state.rain_level != Some(loaded.id) {
                state.rain = Default::default();
                state.rain_level = Some(loaded.id);
            }
            scene::reach_weather_of(ctx, &tick.key).map(|weather| state.rain.update(&weather, position, step.ticks() > 0))
        }
        _ => None,
    };
    let raining = if game == GameId::Halo3Odst { odst_raining(loaded, listener_cluster) } else { None };
    let removed: Vec<OwnerRef> = state.pending_removed.drain(..).map(OwnerRef::LevelObject).collect();
    // Reach, Halo 3 and ODST: Sapien's camera-as-player activation and PVS
    // gate (sound_loops_halo3: game.cpp:3422; the H3/ODST walk matches Reach's).
    let skipped = if matches!(game, GameId::HaloReach | GameId::Halo3 | GameId::Halo3Odst) {
        let hidden = super::sidebar::hierarchy::hidden_types(ctx, tag.key, loaded.level.scenario.game);
        let mut skipped = hidden_owners(&loaded.level, &hidden);
        let patch = state.patch.clone();
        skipped.extend(reach_unrefreshed_owners(loaded, patch.as_deref(), listener_cluster, state));
        skipped.sort_unstable();
        skipped.dedup();
        skipped.into_iter().map(OwnerRef::LevelObject).collect()
    } else {
        Vec::new()
    };
    tick.step = step;
    tick.listener_teleported = listener_teleported;
    tick.listener_cluster = listener_cluster;
    tick.weather = weather;
    tick.raining = raining;
    tick.owners = owners;
    tick.ancestor_functions = ancestor_functions;
    tick.removed = removed;
    tick.skipped = skipped;
    scene::publish(ctx, tick);
}

use crate::core::document::ContentStamp;

#[derive(Clone)]
struct PlacementChange {
    step: Option<u64>,
    before: ContentStamp,
    after: ContentStamp,
    edits: Vec<PlacementRowEdit>,
}

#[derive(Clone, Default)]
struct PlacementHistory(std::collections::VecDeque<PlacementChange>);

pub(in crate::app) fn commit_placement_deletion(
    ctx: &egui::Context, key: &str, step: Option<u64>, before: ContentStamp, after: ContentStamp, deleted: Vec<SubjectRef>,
) {
    use crate::app::model_preview::next::editor::edit::{SelectionAfter, apply_selection};

    let edits = deleted.iter().copied().filter(|subject| matches!(subject, SubjectRef::Placement { .. }))
        .map(PlacementRowEdit::Deleted).collect();
    with_tab_state::<EditorTabState, _>(ctx, key, |editor| apply_selection(editor, &SelectionAfter::Deleted(deleted)));
    record_placement_change(ctx, key, PlacementChange { step, before, after, edits });
}

pub(in crate::app) fn restore_placement_deletion(
    ctx: &egui::Context, key: &str, step: u64, before: ContentStamp, after: ContentStamp, redo: bool,
) {
    let Some(mut edits) = with_tab_state::<PlacementHistory, _>(ctx, key, |history| history.0.iter()
        .find(|change| change.step == Some(step) && change.before.document == before.document)
        .map(|change| change.edits.clone())) else { return };
    // Undo takes the steps in reverse order. An inverse is recorded only
    // for an actual journal step, with the revisions it really joined.
    let forward = matches!(edits.first(), Some(PlacementRowEdit::Deleted(_)));
    if forward != redo {
        edits.reverse();
        for edit in &mut edits {
            *edit = match *edit {
                PlacementRowEdit::Deleted(subject) => PlacementRowEdit::Inserted(subject),
                PlacementRowEdit::Inserted(subject) => PlacementRowEdit::Deleted(subject),
            };
        }
    }
    with_tab_state::<EditorTabState, _>(ctx, key, |editor| {
        for edit in &edits {
            match edit {
                PlacementRowEdit::Deleted(subject) => editor.remap(|selected| selected.after_delete(subject)),
                PlacementRowEdit::Inserted(subject) => editor.remap(|selected| Some(selected.after_insert(subject))),
            }
        }
    });
    record_placement_change(ctx, key, PlacementChange { step: Some(step), before, after, edits });
}

fn record_placement_change(ctx: &egui::Context, key: &str, change: PlacementChange) {
    if change.edits.is_empty() || change.before == change.after { return; }
    note_placement_row_edits(ctx, key, &change.edits);
    with_tab_state::<PlacementHistory, _>(ctx, key, |history| {
        // Beyond this window a missing link is unknown, never a row guess.
        const MAX_TRANSITIONS: usize = 128;
        if history.0.len() == MAX_TRANSITIONS { let _ = history.0.pop_front(); }
        history.0.push_back(change);
    });
}

fn placement_history(
    ctx: &egui::Context, key: &str, document: Option<(u64, u64)>, scenario: &blam_sim::scenario::scenario::ScenarioModel,
    merged: &[crate::app::model_preview::next::editor::edit::MergedDocument<'_>],
) -> Vec<crate::app::audio::scene::LevelRowTransition> {
    use crate::app::audio::scene::LevelRowTransition;
    use crate::app::model_preview::next::editor::edit::level_stamp;
    let Some((document, _)) = document else { return Vec::new() };
    let stamp = |content: ContentStamp| level_stamp((content.document, content.revision), merged);
    with_tab_state::<PlacementHistory, _>(ctx, key, |history| history.0.iter()
        .filter(|change| change.before.document == document)
        .filter_map(|change| Some(LevelRowTransition {
            before: stamp(change.before),
            after: stamp(change.after),
            edits: change.edits.iter().map(|edit| row_edit_of(edit, &scenario.path, &scenario.merges)).collect::<Option<_>>()?,
        })).collect())
}

/// The level objects (by `Level::objects` index) the preview stops
/// refreshing for sound (`SceneTick::skipped`) because their placement type
/// the hierarchy hides. Reach's emitter is skipped when the object's
/// eligibility result is negative or the listener-connectivity check fails
/// (reach-expiry.md, `0x1401fb550`), and its loops expire on that first
/// missed game refresh; a type the user hid from the view stands for an
/// object hidden from the simulation (a preview override: showing it again
/// re-enters its loops with the 500 ms fade). The other reason, Sapien's
/// activation and cluster gate around the camera, is
/// [`reach_unrefreshed_owners`].
///
/// Zone-set or BSP eligibility is not simulated here (an object the edit
/// leaves on no active BSP is deleted, not skipped: `replaced_owners`).
/// Objects outside the camera's view frustum are not skipped: the game
/// refreshes an object whether or not it is drawn, and the visible set is
/// a picture cull, not that eligibility. Only Reach expires skipped owners,
/// so only Reach is asked.
fn hidden_owners(level: &Level, hidden: &[ObjectType]) -> Vec<u32> {
    if hidden.is_empty() {
        return Vec::new();
    }
    hidden_of_kinds(level.objects.iter().map(|created| level.scenario.placements.get(created.placement as usize).map(|placement| placement.kind)), hidden)
}

/// The level objects Reach's Sapien does not refresh the looping sounds of
/// with the camera where it is (`ReachSapienActivation::unrefreshed`): in
/// the editor the camera is both the activation point (the zone set's PVS
/// row of its cluster is the cluster activation) and the listener, so an
/// object is refreshed only when the camera's cluster sees its cluster (or,
/// for sound scenery and door machines, a cluster of its own rule). The
/// objects the live patch moved are re-located where they stand now.
/// Nothing is skipped by it where the level stores no zone-set PVS or the
/// camera's cluster is unresolved.
fn reach_unrefreshed_owners(loaded: &LoadedLevel, patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>, camera: blam_sim::sound::sound_environment_definitions::ListenerCluster, state: &mut ScenarioSoundState) -> Vec<u32> {
    use blam_sim::sound::sound_world::ReachSapienActivation;
    if state.reach_activation.as_ref().is_none_or(|(level, _)| *level != loaded.id) {
        let Some(table) = level_object_table(loaded) else { return Vec::new() };
        state.reach_activation = Some((loaded.id, ReachSapienActivation::build(&loaded.level, table)));
    }
    let Some((_, activation)) = state.reach_activation.as_ref() else { return Vec::new() };
    let moved: Vec<(u32, [f32; 12])> = state.moved.iter().filter_map(|&owner| Some((owner, current_transform(&loaded.level, patch, owner)?))).collect();
    activation.unrefreshed(&loaded.level, camera, &moved).unwrap_or_default()
}

/// [`hidden_owners`] over the level objects' placement types in
/// `Level::objects` order (`None`: an object whose placement row is
/// missing, never hidden): the indices of those of a `hidden` type.
fn hidden_of_kinds(kinds: impl Iterator<Item = Option<ObjectType>>, hidden: &[ObjectType]) -> Vec<u32> {
    kinds.enumerate().filter_map(|(index, kind)| kind.filter(|kind| hidden.contains(kind)).and_then(|_| u32::try_from(index).ok())).collect()
}

/// Whether it rains in the listener's cluster of an ODST level: its
/// atmosphere setting's `Raining` flag (`Halo3LevelAssembly::raining`).
/// `None` outside every cluster or without the level's assembly.
fn odst_raining(loaded: &LoadedLevel, cluster: blam_sim::sound::sound_environment_definitions::ListenerCluster) -> Option<bool> {
    let (bsp, cluster) = cluster.bsp_cluster?;
    let bsp = blam_sim::scenario::scenario_constants::BspIndex::try_from(bsp).ok()?;
    let assembly = loaded.assembly.as_ref()?;
    Some(assembly.raining(blam_sim::structures::structure_bsp_constants::ClusterReference { bsp, cluster }))
}

/// One listener cluster lookup: the level (`LoadedLevel::id`, new on every
/// load, a zone set switch among them) and position it was made for, and
/// its answer.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClusterQuery {
    level: u64,
    position: [f32; 3],
    cluster: blam_sim::sound::sound_environment_definitions::ListenerCluster,
}

/// The listener's cluster at `position` in the level `level`, looked up
/// (`lookup`) only when the last answer was for another position or
/// another level. A result is the scene's it was asked of: after a zone
/// switch (`ab → bc`, or back to `ab`, a new load each time) the same
/// position is looked up again, never answered from the old geometry, and
/// an answer for a position the listener has left is never used
/// (`h3-pending.md`: reject a late result once the zone generation or the
/// listener request changed, even with the same BSP mask; audit g4:293).
/// The lookup runs on this thread against the level it is handed, so no
/// answer can arrive for a level or position other than the one asked.
fn listener_cluster_for(
    cache: &mut Option<ClusterQuery>,
    level: u64,
    position: [f32; 3],
    lookup: impl FnOnce() -> blam_sim::sound::sound_environment_definitions::ListenerCluster,
) -> blam_sim::sound::sound_environment_definitions::ListenerCluster {
    match cache {
        Some(query) if query.level == level && query.position == position => query.cluster,
        _ => {
            let cluster = lookup();
            *cache = Some(ClusterQuery { level, position, cluster });
            cluster
        }
    }
}

/// The level objects (by `Level::objects` index) whose placement `patch`
/// gives another type or variant than the loaded one: the object the level
/// created is gone, replaced by one the loaded plan does not know (its
/// sounds are not the old one's). Sorted; empty without a patch.
fn replaced_owners(level: &Level, patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>) -> Vec<u32> {
    let Some(patch) = patch else { return Vec::new() };
    level
        .objects
        .iter()
        .enumerate()
        .filter_map(|(index, created)| {
            let loaded = level.scenario.placements.get(created.placement as usize)?;
            let edited = patch.placements.get(created.placement as usize)?;
            let replaced = loaded.definition != edited.definition || loaded.variant != edited.variant;
            // An edit that leaves the object on no active BSP deletes it.
            let deleted = patch.deleted.contains(&created.placement);
            if replaced || deleted { u32::try_from(index).ok() } else { None }
        })
        .collect()
}

/// The owners in `now` that `before` did not hold: deleted since.
fn newly_removed(before: &[u32], now: &[u32]) -> Vec<u32> {
    now.iter().copied().filter(|owner| !before.contains(owner)).collect()
}

/// The source stamp a level's plan is asked at: the level's id, and the
/// owners it is read without (none: the id alone, as before any deletion).
fn plan_source(level: u64, deleted: &[u32]) -> u64 {
    use std::hash::{Hash, Hasher};
    if deleted.is_empty() {
        return level;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    level.hash(&mut hasher);
    deleted.hash(&mut hasher);
    hasher.finish()
}

/// Object `owner`'s markers in the world from `table` at `transform`;
/// `None` when the table does not know them (the plan's own then stand).
fn table_markers(table: &blam_sim::objects::object_marker_table::ObjectMarkerTable, owner: u32, transform: &[f32; 12]) -> Option<Vec<(String, [f32; 12])>> {
    let index = owner as usize;
    table.local(index)?;
    Some(table.world_at(index, transform))
}

/// Halo CE and Halo 2 levels' posed markers ([`crate::app::audio::scene::owner_inputs`]'s
/// `markers`): each owner's markers from the plan's `ObjectMarkerTable`
/// composed with where it stands now, for the owners in `owners` (moved
/// this step) and for every one when the plan changed (`fresh`).
fn supply_table_markers(
    level: &Level,
    table: &blam_sim::objects::object_marker_table::ObjectMarkerTable,
    patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>,
    inputs: &[crate::app::audio::scene::OwnerInputs],
    fresh: bool,
    owners: &mut Vec<blam_sim::sound::sound_world::OwnerPose>,
) {
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    for wanted in inputs.iter().filter(|wanted| wanted.markers) {
        let Some(owner) = wanted.level_object else { continue };
        let moved = owners.iter().position(|pose| pose.owner == OwnerRef::LevelObject(owner));
        if !(fresh || moved.is_some()) {
            continue;
        }
        let Some(transform) = moved.map(|at| owners[at].transform).or_else(|| current_transform(level, patch, owner)) else { continue };
        let Some(markers) = table_markers(table, owner, &transform) else { continue };
        match moved {
            Some(at) => owners[at].markers = markers,
            None => owners.push(OwnerPose { owner: OwnerRef::LevelObject(owner), transform, markers, functions: Vec::new(), node_zero: None, teleported: fresh, speed: None }),
        }
    }
}

/// Each level object posed this step its node zero in the world
/// (`OwnerPose::node_zero`) from the plan's `ObjectMarkerTable` (Halo 2:
/// its render model's node zero at the default pose, the level keeping no
/// posed skeleton) under where it stands now. A pose that already has one,
/// or an object the table knows no node zero for, is left as it is.
fn supply_table_node_zero(table: &blam_sim::objects::object_marker_table::ObjectMarkerTable, owners: &mut [blam_sim::sound::sound_world::OwnerPose]) {
    use blam_sim::sound::sound_world::OwnerRef;
    for pose in owners.iter_mut() {
        let OwnerRef::LevelObject(owner) = pose.owner else { continue };
        if pose.node_zero.is_some() {
            continue;
        }
        pose.node_zero = table.node_zero_at(owner as usize, &pose.transform);
    }
}

/// The level's object table (placed objects with their models' markers and
/// functions), where the level keeps one: Halo 3 and ODST (the lighting
/// rig's), Reach and Halo 4 (their parts'). Halo CE and Halo 2 levels keep
/// none.
fn level_object_table(loaded: &LoadedLevel) -> Option<&blam_sim::objects::object_placement::LevelObjects> {
    let scene = &loaded.scene;
    if let Some(reach) = &scene.reach {
        return Some(&reach.objects.list);
    }
    if let Some(halo4) = &scene.halo4 {
        return Some(&halo4.objects.list);
    }
    scene.halo3.as_ref()?.rig.as_ref().map(|rig| &rig.objects.list)
}

/// Where level object `owner` stands now: its placement, or the live
/// patch's copy of it.
fn current_transform(level: &Level, patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>, owner: u32) -> Option<[f32; 12]> {
    use blam_sim::objects::object_placement::placement_transform;
    let created = level.objects.get(owner as usize)?;
    let base = level.scenario.placements.get(created.placement as usize)?;
    Some(patch.and_then(|patch| patch.placements.get(created.placement as usize)).map_or_else(|| placement_transform(base), placement_transform))
}

/// Object `index`'s markers in its own space, the first of each name, under
/// its region permutations (`Halo3ObjectModel::marker`).
fn object_markers_local(table: &blam_sim::objects::object_placement::LevelObjects, index: usize) -> Vec<(String, [f32; 12])> {
    let Some(model) = table.objects.get(index).and_then(|object| object.model).and_then(|model| table.models.get(model as usize)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, [f32; 12])> = Vec::new();
    for marker in &model.markers {
        if out.iter().any(|(name, _)| name.eq_ignore_ascii_case(&marker.group)) {
            continue;
        }
        if let Some(frame) = table.marker_local(index, &marker.group) {
            out.push((marker.group.clone(), frame));
        }
    }
    out
}

/// Fill in the plan's per-owner inputs ([`crate::app::audio::scene::owner_inputs`]):
/// markers posed where the owner stands now, for the owners in `owners`
/// (moved this step) and for every owner when the plan changed; function
/// values at rest at `time` seconds, whenever one changed. The variant
/// children that answer their own children's names (owners or not: a
/// silent turret between a vehicle and its light) get theirs into
/// `ancestors` by locator, evaluated on the child object the table made
/// for that slot path ([`variant_child_object`]), whenever one changed.
#[allow(clippy::too_many_arguments)]
fn supply_owner_inputs(
    level: &Level,
    table: &blam_sim::objects::object_placement::LevelObjects,
    level_id: u64,
    patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>,
    (inputs, revision): (&[crate::app::audio::scene::OwnerInputs], u64),
    time: f32,
    state: &mut ScenarioSoundState,
    owners: &mut Vec<blam_sim::sound::sound_world::OwnerPose>,
    ancestors: &mut Vec<(blam_sim::sound::sound_scene::OwnerLocator, Vec<(String, f32)>)>,
) {
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    use blam_tags::math::matrix_math::compose;
    let fresh = state.inputs_revision != Some(revision);
    if fresh {
        state.inputs_revision = Some(revision);
        state.sent_functions.clear();
        state.sent_ancestors.clear();
    }
    if state.table_index.as_ref().is_none_or(|(id, _)| *id != level_id) {
        let map = table.objects.iter().enumerate().filter(|(_, object)| object.created != u32::MAX).map(|(index, object)| (object.created, index)).collect();
        state.table_index = Some((level_id, map));
    }
    let Some((_, index_of)) = state.table_index.as_ref() else { return };
    for wanted in inputs {
        let Some(owner) = wanted.level_object else { continue };
        let Some(&index) = index_of.get(&owner) else { continue };
        // Its answering variant children, by locator (owners or not).
        for ancestor in &wanted.ancestors {
            let Some(child) = variant_child_object(table, index, &ancestor.slots) else { continue };
            let values = rest_function_values(table, child, &ancestor.functions, time);
            if state.sent_ancestors.get(&ancestor.locator).is_some_and(|sent| same_functions(sent, &values)) {
                continue;
            }
            state.sent_ancestors.insert(ancestor.locator.clone(), values.clone());
            ancestors.push((ancestor.locator.clone(), values));
        }
        let moved = owners.iter().position(|pose| pose.owner == OwnerRef::LevelObject(owner));
        // An inactive function goes as NaN (the sound world's "inactive"):
        // the game's loop gate is the function's active bit, not its value
        // (Ares `game_sound.cpp:4158`, `object_get_function_value`'s
        // result; a built-in is active only above 0, `objects.cpp`
        // `object_compute_function_value`: guardian's lifts' `phantom_power`
        // at rest is 0 and off, so `gaurdian_lift_up` stays silent).
        let functions = rest_function_values(table, index, &wanted.functions, time);
        let functions_changed = !state.sent_functions.get(&owner).is_some_and(|sent| same_functions(sent, &functions));
        if !(fresh || moved.is_some() || functions_changed) {
            continue;
        }
        let Some(transform) = current_transform(level, patch, owner) else { continue };
        let markers = if wanted.markers && (fresh || moved.is_some()) {
            object_markers_local(table, index).into_iter().map(|(name, local)| (name, compose(&transform, &local))).collect()
        } else {
            Vec::new()
        };
        state.sent_functions.insert(owner, functions.clone());
        match moved {
            Some(at) => {
                owners[at].markers = markers;
                owners[at].functions = functions;
            }
            None => owners.push(OwnerPose { owner: OwnerRef::LevelObject(owner), transform, markers, functions, node_zero: None, teleported: fresh, speed: None }),
        }
    }
}

/// Object `index`'s `names` at rest at `time` seconds
/// (`LevelObjects::function_at_rest`), an inactive one as NaN (the sound
/// world's "inactive"): the game's loop gate is the function's active bit,
/// not its value (Ares `game_sound.cpp:4158`, `object_get_function_value`'s
/// result; a built-in is active only above 0, `objects.cpp`
/// `object_compute_function_value`: guardian's lifts' `phantom_power` at
/// rest is 0 and off, so `gaurdian_lift_up` stays silent).
fn rest_function_values(table: &blam_sim::objects::object_placement::LevelObjects, index: usize, names: &[String], time: f32) -> Vec<(String, f32)> {
    names
        .iter()
        .map(|name| {
            let (value, active) = table.function_at_rest(index, name, time);
            (name.clone(), if active { value } else { f32::NAN })
        })
        .collect()
}

/// The object the table made for the variant child at `slots` under root
/// object `root` (table indices): each slot the element of its parent's
/// variant's `objects` (`VariantChild::variant_object`, the game's
/// `child_variant_index`), the same element index the sound plan's
/// `OwnerLocator::Child` slot counts (both enumerate the variant's
/// `objects`, a non-object entry keeping its place). `None` when a step is
/// not made (a child the table skipped).
fn variant_child_object(table: &blam_sim::objects::object_placement::LevelObjects, root: usize, slots: &[u16]) -> Option<usize> {
    let mut at = root;
    for slot in slots {
        at = table.variant_children.iter().find(|c| c.parent as usize == at && c.variant_object == *slot)?.object as usize;
    }
    Some(at)
}

/// Fill in Halo CE level objects' function values
/// ([`crate::app::audio::scene::owner_inputs`]'s names are CE outputs,
/// `a out` … `d out`): each object's outputs at `time` seconds as its draw
/// works them out (`CeObjectValues::object_functions` at the scene time,
/// else its fixed outputs), sent whenever one changed. The magnitude goes
/// whatever its active bit (`producer-state.md`, CE `0x803500`).
#[allow(clippy::too_many_arguments)]
fn supply_ce_functions(
    level: &Level,
    objects: &blam_render::render::render_objects_halo1::CeLevelObjects,
    patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>,
    (inputs, revision): (&[crate::app::audio::scene::OwnerInputs], u64),
    time: f32,
    state: &mut ScenarioSoundState,
    owners: &mut Vec<blam_sim::sound::sound_world::OwnerPose>,
) {
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    let fresh = state.inputs_revision != Some(revision);
    if fresh {
        state.inputs_revision = Some(revision);
        state.sent_functions.clear();
    }
    for wanted in inputs {
        let Some(owner) = wanted.level_object else { continue };
        if wanted.functions.is_empty() {
            continue;
        }
        let Some(values) = objects.values.get(owner as usize) else { continue };
        let outputs = values.object_functions.as_ref().map_or(values.outputs, |functions| functions.outputs(time));
        let functions = crate::app::audio::scene::ce_function_values(&wanted.functions, outputs);
        if state.sent_functions.get(&owner).is_some_and(|sent| same_functions(sent, &functions)) {
            continue;
        }
        match owners.iter().position(|pose| pose.owner == OwnerRef::LevelObject(owner)) {
            Some(at) => owners[at].functions.clone_from(&functions),
            None => {
                let Some(transform) = current_transform(level, patch, owner) else { continue };
                owners.push(OwnerPose { owner: OwnerRef::LevelObject(owner), transform, markers: Vec::new(), functions: functions.clone(), node_zero: None, teleported: fresh, speed: None });
            }
        }
        state.sent_functions.insert(owner, functions);
    }
}

/// Fill in the function values of a level whose host keeps no object table
/// (Halo 2) from the objects its plan's job read
/// ([`crate::app::audio::scene::RestFunctionTable`]): each root's names at
/// rest at `time` seconds (`RestObject::values`, the walk of
/// `LevelObjects::function_at_rest`; an inactive one as NaN), sent
/// whenever one changed, and each answering variant child's by locator
/// (`ancestors`, `SoundWorld::set_ancestor_functions`); a silent root's
/// answers (no slots) are its own object's. `fresh`: a new plan's inputs,
/// so everything goes again.
#[allow(clippy::too_many_arguments)]
fn supply_rest_functions(
    level: &Level,
    table: &crate::app::audio::scene::RestFunctionTable,
    patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>,
    inputs: &[crate::app::audio::scene::OwnerInputs],
    fresh: bool,
    time: f32,
    state: &mut ScenarioSoundState,
    owners: &mut Vec<blam_sim::sound::sound_world::OwnerPose>,
    ancestors: &mut Vec<(blam_sim::sound::sound_scene::OwnerLocator, Vec<(String, f32)>)>,
) {
    use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
    if fresh {
        state.sent_functions.clear();
        state.sent_ancestors.clear();
    }
    for wanted in inputs {
        let Some(owner) = wanted.level_object else { continue };
        for ancestor in &wanted.ancestors {
            let rest = if ancestor.slots.is_empty() { table.roots.get(&owner) } else { table.ancestors.get(&ancestor.locator) };
            let Some(rest) = rest else { continue };
            let values = rest.values(&ancestor.functions, time);
            if state.sent_ancestors.get(&ancestor.locator).is_some_and(|sent| same_functions(sent, &values)) {
                continue;
            }
            state.sent_ancestors.insert(ancestor.locator.clone(), values.clone());
            ancestors.push((ancestor.locator.clone(), values));
        }
        if wanted.functions.is_empty() {
            continue;
        }
        let Some(rest) = table.roots.get(&owner) else { continue };
        let functions = rest.values(&wanted.functions, time);
        if state.sent_functions.get(&owner).is_some_and(|sent| same_functions(sent, &functions)) {
            continue;
        }
        match owners.iter().position(|pose| pose.owner == OwnerRef::LevelObject(owner)) {
            Some(at) => owners[at].functions.clone_from(&functions),
            None => {
                let Some(transform) = current_transform(level, patch, owner) else { continue };
                owners.push(OwnerPose { owner: OwnerRef::LevelObject(owner), transform, markers: Vec::new(), functions: functions.clone(), node_zero: None, teleported: fresh, speed: None });
            }
        }
        state.sent_functions.insert(owner, functions);
    }
}

/// Each level object posed this step its node zero in the world
/// (`OwnerPose::node_zero`): the object's node zero in its own space
/// ([`level_node_zero_local`]) under where it stands now. A pose that
/// already has one, or an object without a model, is left as it is.
fn supply_node_zero(
    table: &blam_sim::objects::object_placement::LevelObjects,
    index_of: &std::collections::HashMap<u32, usize>,
    owners: &mut [blam_sim::sound::sound_world::OwnerPose],
) {
    use blam_sim::sound::sound_world::OwnerRef;
    use blam_tags::math::matrix_math::compose;
    for pose in owners.iter_mut() {
        let OwnerRef::LevelObject(owner) = pose.owner else { continue };
        if pose.node_zero.is_some() {
            continue;
        }
        let Some(&index) = index_of.get(&owner) else { continue };
        pose.node_zero = level_node_zero_local(table, index).map(|local| compose(&pose.transform, &local));
    }
}

/// Object `index`'s node zero in its own space: the pose stored with its
/// placement where the level keeps one (`LevelObject::pose`, skinning rows
/// `world × inverse bind`, so the node is the row times the bind), else the
/// render model's default pose (the inverse of node zero's inverse bind).
/// The same composition `object_placement.rs` gives a node's world matrix
/// (`node_world`). `None` without a model or nodes.
fn level_node_zero_local(table: &blam_sim::objects::object_placement::LevelObjects, index: usize) -> Option<[f32; 12]> {
    let object = table.objects.get(index)?;
    let model = table.models.get(object.model? as usize)?;
    let node = model.nodes.first()?;
    let pose = object.pose.as_deref().filter(|rows| rows.len() == model.nodes.len() * 3);
    Some(node_zero_local(node.inverse_bind, pose))
}

/// Node zero in object space from its inverse bind (three rows) and the
/// object's skinning rows (`world × inverse bind`, three a node; `None`:
/// the default pose, where the skin is the identity).
fn node_zero_local(inverse_bind: [[f32; 4]; 3], pose: Option<&[[f32; 4]]>) -> [f32; 12] {
    use blam_tags::math::matrix_math::{affine_inverse, compose};
    let rows_to_columns = |r: [[f32; 4]; 3]| [r[0][0], r[1][0], r[2][0], r[0][1], r[1][1], r[2][1], r[0][2], r[1][2], r[2][2], r[0][3], r[1][3], r[2][3]];
    let bind = affine_inverse(&rows_to_columns(inverse_bind));
    match pose {
        Some(rows) if rows.len() >= 3 => compose(&rows_to_columns([rows[0], rows[1], rows[2]]), &bind),
        _ => bind,
    }
}

/// The variant children of every level object posed this step, carried with
/// it (`crate::app::audio::scene::child_poses`): from its posed markers when
/// the pose has them, else its markers under its new transform. A mount
/// the plan could not find (its markers unknown) hangs at the root's
/// origin: the level keeps no rest markers here.
fn compose_children(inputs: &[crate::app::audio::scene::OwnerInputs], owners: &mut Vec<blam_sim::sound::sound_world::OwnerPose>) {
    use blam_sim::sound::sound_world::OwnerRef;
    let mut children = Vec::new();
    for pose in owners.iter() {
        let OwnerRef::LevelObject(index) = pose.owner else { continue };
        let Some(wanted) = inputs.iter().find(|inputs| inputs.level_object == Some(index)) else { continue };
        if wanted.children.is_empty() {
            continue;
        }
        children.extend(crate::app::audio::scene::child_poses(&pose.transform, &pose.markers, &[], &wanted.children, pose.teleported));
    }
    owners.extend(children);
}

/// The level objects whose placement `patch` moves off the loaded one, and
/// those it moved before and no longer does (back where they were), with
/// their transform now. `moved` keeps the moved set between patches.
fn patched_poses(level: &Level, patch: Option<&crate::app::model_preview::next::editor::sync::LivePatch>, moved: &mut Vec<u32>) -> Vec<(u32, [f32; 12])> {
    use blam_sim::objects::object_placement::placement_transform;
    let mut poses = Vec::new();
    let mut now_moved = Vec::new();
    for (index, created) in level.objects.iter().enumerate() {
        let Ok(owner) = u32::try_from(index) else { break };
        let Some(base) = level.scenario.placements.get(created.placement as usize) else { continue };
        let loaded = placement_transform(base);
        let now = patch.and_then(|patch| patch.placements.get(created.placement as usize)).map_or(loaded, placement_transform);
        let differs = now != loaded;
        if differs {
            now_moved.push(owner);
        }
        if differs || moved.contains(&owner) {
            poses.push((owner, now));
        }
    }
    *moved = now_moved;
    poses
}

/// Where the scenario tab's parts go in `page`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelRects {
    /// The toolbar row, across the page.
    pub toolbar: egui::Rect,
    /// The level view.
    pub view: egui::Rect,
    /// The status strip under the view.
    pub strip: egui::Rect,
    /// The sidebar or rail, beside the view and its strip.
    pub sidebar: sidebar::SidebarLayout,
}

/// Lays `page` out for `tab_key`'s sidebar state.
pub fn panel_rects(ctx: &egui::Context, tab_key: &str, page: egui::Rect) -> PanelRects {
    let state = with_tab_state::<SidebarState, _>(ctx, tab_key, |state| state.clone());
    page_rects(&state, page)
}

/// Lays `page` out for a sidebar in `state`.
pub fn page_rects(state: &SidebarState, page: egui::Rect) -> PanelRects {
    let toolbar_bottom = (page.top() + TOOLBAR_HEIGHT).min(page.bottom());
    let toolbar = egui::Rect::from_min_max(page.min, egui::pos2(page.right(), toolbar_bottom));
    let body = egui::Rect::from_min_max(egui::pos2(page.left(), toolbar_bottom), page.max);
    let sidebar = sidebar::layout(state, body);
    let main = sidebar.main;
    let strip_top = (main.bottom() - STATUS_STRIP_HEIGHT).max(main.top());
    let view = egui::Rect::from_min_max(main.min, egui::pos2(main.right(), strip_top));
    let strip = egui::Rect::from_min_max(egui::pos2(main.left(), strip_top), main.max);
    PanelRects { toolbar, view, strip, sidebar }
}

/// What a finished load tells the tab's log.
fn log_load(ctx: &egui::Context, tab_key: &str, finished: &Result<Arc<LoadedLevel>, String>) {
    match finished {
        Ok(loaded) => {
            let level = &loaded.level;
            sidebar::log::push(
                ctx,
                tab_key,
                LogLevel::Info,
                format!(
                    "loaded {} ({}) in {} ms",
                    level.scenario.path,
                    selection_label(level, loaded.selection),
                    loaded.elapsed.as_millis()
                ),
            );
            for warning in &level.warnings {
                sidebar::log::push(ctx, tab_key, LogLevel::Warning, warning.as_str());
            }
            if let Some(odst) = &loaded.odst {
                for warning in &odst.warnings {
                    sidebar::log::push(ctx, tab_key, LogLevel::Warning, warning.as_str());
                }
            }
        }
        Err(error) => sidebar::log::push(ctx, tab_key, LogLevel::Error, format!("the level did not load: {error}")),
    }
}

/// The status strip under the view: Sapien's readouts (P1-B `readouts`) and
/// the pick description, or the loading hint while there is no level.
pub fn draw_status_strip(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    view: egui::Rect,
    key: &str,
    game: Option<GameId>,
    inner: &LevelViewInner,
    loaded: Option<&Arc<LoadedLevel>>,
) {
    if rect.height() < 1.0 || rect.width() < 1.0 {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.hline(rect.x_range(), rect.top() + 0.5, egui::Stroke::new(1.0, crate::app::ui_kit::style::foundation_group_edge()));
    let camera = match (inner.camera, loaded) {
        (Some((id, camera)), Some(loaded)) if id == loaded.id => camera,
        _ => {
            painter.text(
                rect.left_center() + egui::vec2(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Right-drag, Option/Alt+drag or hold Space to look; W/A/S/D to move; ? lists every binding.",
                egui::FontId::proportional(12.0),
                ui.visuals().weak_text_color(),
            );
            return;
        }
    };
    let note = match (&inner.picked, loaded) {
        (Some(picked), Some(loaded)) => Some(describe_pick(&loaded.level, &loaded.scene, picked)),
        _ => None,
    };
    let start = inner.visible.as_ref().and_then(|(_, visible)| visible.start);
    let bsp = loaded
        .zip(start)
        .and_then(|(loaded, start)| loaded.level.scenario.bsps.get(usize::from(start.bsp)))
        .and_then(|reference| reference.structure.as_ref())
        .map(|structure| structure.path.rsplit('\\').next().unwrap_or(&structure.path).to_owned());
    let size = size_px(ui, view_rect(ui.ctx(), key, view));
    let selected = with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.selection.len());
    let problem = (inner.problems.0 == loaded.map_or(0, |loaded| loaded.id))
        .then(|| inner.problems.1.lock().unwrap_or_else(PoisonError::into_inner).clone())
        .flatten();
    let values = StripValues {
        game,
        camera: &camera,
        size,
        camera_bsp: bsp.as_deref(),
        selected: Some(selected),
        note: note.as_deref(),
        problem: problem.as_deref(),
    };
    draw_readouts(ui, rect.shrink2(egui::vec2(0.0, 1.0)), key, &values);
}

fn centre_note(ui: &egui::Ui, rect: egui::Rect, text: &str, colour: egui::Color32) {
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), colour);
}

/// The name of a zone-set or BSP choice.
pub fn selection_label(level: &Level, selection: Option<BspSelection>) -> String {
    match selection {
        None => "Initial (Sapien)".to_owned(),
        Some(BspSelection::ZoneSet(i)) => match level.scenario.zone_sets.get(usize::from(i)) {
            Some(set) if !set.name.is_empty() => format!("Zone set {i}: {}", set.name),
            _ => format!("Zone set {i}"),
        },
        Some(BspSelection::SingleBsp(i)) => {
            let name = level
                .scenario
                .bsps
                .get(usize::from(i))
                .and_then(|bsp| bsp.structure.as_ref())
                .map(|structure| structure.path.rsplit('\\').next().unwrap_or(&structure.path).to_owned());
            match name {
                Some(name) => format!("BSP {i}: {name}"),
                None => format!("BSP {i}"),
            }
        }
    }
}

/// What a pick names, for the panel.
pub fn describe_pick(level: &Level, scene: &LevelScene, picked: &PickHit) -> String {
    let bsp_of = |index: u8| level.bsps.iter().find(|b| b.index == index);
    let cluster = picked.cluster.map_or("no cluster".to_owned(), |c| format!("cluster {} of BSP {}", c.cluster, c.bsp));
    let what = match picked.origin {
        InstanceOrigin::Cluster { .. } => "the cluster's own mesh".to_owned(),
        InstanceOrigin::Instance { bsp, index } => {
            let name = bsp_of(bsp).and_then(|b| b.structure.instances.get(usize::from(index))).map(|i| i.name.as_str()).unwrap_or("");
            if name.is_empty() { format!("instance {index}") } else { format!("instance {index} '{name}'") }
        }
        // A layer drawable (object, decal, decorator, water): its material
        // is not a BSP's, so it is named by its layer and pick id.
        InstanceOrigin::Layer { layer, pick } => {
            let name = scene.halo3.as_ref().and_then(|h| h.layers.get(usize::from(layer)).copied()).unwrap_or("layer");
            return format!("{cluster} · {name} · {:?}", pick.decode());
        }
    };
    let material = scene
        .material_base
        .iter()
        .filter(|&&(_, base)| base <= picked.material.0)
        .max_by_key(|&&(_, base)| base)
        .and_then(|&(bsp, base)| {
            let local = (picked.material.0 - base) as usize;
            bsp_of(bsp).and_then(|b| b.structure.materials.get(local)).map(|m| m.path.clone())
        })
        .unwrap_or_else(|| format!("material {}", picked.material.0));
    format!("{cluster} · {what} · mesh {} part {} · {material}", picked.mesh.mesh, picked.part)
}

/// The area kinds the view draws: what a click can pick for the AI
/// Objectives window.
fn shown_area_kinds(ctx: &egui::Context, key: &str) -> Vec<blam_sim::scenario::scenario_ai_shapes::AreaKind> {
    use crate::app::model_preview::next::overlay::ai::{AREAS, AREAS_AERIAL, AREAS_GROUND, AREAS_VEHICLE};
    use blam_sim::scenario::scenario_ai_shapes::AreaKind;
    let filter = with_tab_state::<crate::app::model_preview::next::overlay::ai::AreaZoneFilter, _>(ctx, key, |filter| *filter);
    crate::app::model_preview::next::overlay::with_overlay_state(ctx, key, |state| {
        let state = filter.applied(state);
        if state.is_on(&AREAS) {
            return vec![AreaKind::Ground, AreaKind::Vehicle, AreaKind::Aerial];
        }
        [(&AREAS_GROUND, AreaKind::Ground), (&AREAS_VEHICLE, AreaKind::Vehicle), (&AREAS_AERIAL, AreaKind::Aerial)]
            .into_iter()
            .filter(|(overlay, _)| state.is_on(overlay))
            .map(|(_, kind)| kind)
            .collect()
    })
}

fn draw_level_view(ui: &mut egui::Ui, rect: egui::Rect, tag: &PanelTag<'_>, loaded: &Arc<LoadedLevel>, inner: &mut LevelViewInner, rows_ready: bool) {
    let (key, game, document) = (tag.key, tag.game, tag.tag);
    // Adoption precedes presentation: the old picture is held until the
    // first complete frame with the new pick indices actually appeared.
    let picking = rows_ready && inner.job.is_none() && inner.gate_report().is_some_and(|report| report.shown);
    // Lock aspect ratio (C5, View menu): the view keeps 16:9 inside its rect.
    let rect = view_rect(ui.ctx(), key, rect);
    let response = level_response(ui, rect, key);
    let size = size_px(ui, rect);
    let mut camera = match inner.camera {
        Some((id, camera)) if id == loaded.id => camera,
        _ => loaded.start_camera(),
    };
    // The game's own field of view (or the Camera card's), so LOD and
    // fades switch where the game switches them.
    let fov_degrees = super::input::with_viewport_state(ui.ctx(), key, |state| state.fov_degrees);
    camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(game, fov_degrees, size);
    // The editor's placement index, built once per level (P1-C).
    if inner.placement_index.as_ref().is_none_or(|(id, _)| *id != loaded.id) {
        inner.placement_index = Some((loaded.id, Arc::new(PlacementIndex::build(&loaded.level, &loaded.scene))));
    }
    let Some(index) = inner.placement_index.as_ref().map(|(_, index)| Arc::clone(index)) else { return };
    // What the view draws: the live patch and the drag's overrides (P3-C), else the level's own.
    let drawn_scene = inner.live.frame_scene(loaded);
    let scene: &blam_render::render::render_scene::Scene = drawn_scene.as_deref().unwrap_or(&loaded.scene.scene);
    let live_subjects = inner.live.subjects(loaded);
    let gizmo_ctx = ui.ctx().clone();
    let editor_for_frame = || if rows_ready {
        with_tab_state::<EditorTabState, _>(&gizmo_ctx, key, |editor| editor.clone())
    } else {
        EditorTabState::default()
    };
    let editor = editor_for_frame();
    // The overlays (P2), built before the input so their markers are click and band candidates.
    let markers_frame = crate::app::model_preview::next::overlay::frame_overlay(
        ui.ctx(),
        key,
        Some(document),
        loaded,
        &index,
        &editor,
        &camera.view(size),
        live_subjects.clone(),
    );
    let markers = markers_frame.out.markers.as_slice();
    let focus = Focus::of_boxes(editor.selection.iter().filter_map(|subject| crate::app::model_preview::next::editor::subject_box(&index, scene, markers, subject)));
    // A ray from the pointer hits what the last walk drew; the instance
    // list is made only when a ray is cast (a click, a pointer move).
    let walked = inner.visible.as_ref().map(|(_, visible)| Arc::clone(visible));
    let drawn = |walked: &Option<Arc<VisibleLevel>>| walked.as_ref().map(|visible| visible.instance_indices()).unwrap_or_default();
    let mut probe = |origin: [f32; 3], direction: [f32; 3]| {
        if !picking { return None; }
        let hit = pick_subject_in(&loaded.scene, scene, &drawn(&walked), &index, markers, origin, direction);
        let point = hit.point()?;
        let object = hit.subject().and_then(|subject| index.world_box(scene, &subject)).map(|b| b.center());
        Some(Probe { point, object })
    };
    let mut edit_items = |ui: &mut egui::Ui, target: &super::input::MenuTarget| {
        crate::app::model_preview::next::editor::edit::context_menu_items(ui, key, game, target.hit.as_ref().map(|hit| hit.point));
    };
    let space_claim = crate::app::model_preview::next::host::gizmo::space_claim(game, super::toolbar::tool_mode(ui.ctx(), key));
    let mut input = LevelInput {
        tab_key: key,
        game,
        level: loaded.id,
        platform: Platform::current(),
        space_claim,
        focus,
        probe: &mut probe,
        menu_items: if picking { Some(&mut edit_items) } else { None },
    };
    let output = level_input(ui, &response, rect, &mut camera, &mut input);
    // What the input asks of the selection (P1-C's model, through its history).
    let view = camera.view(size);
    // The gizmo and the placement tools (P3-D) take their intents first.
    let mut gizmo_out = Vec::new();
    let gizmo_lines = if picking {
        crate::app::model_preview::next::editor::edit::read_shortcuts(ui.ctx(), &response, key, game);
        use crate::app::model_preview::next::host::gizmo;
        let family = loaded.level.scenario.family;
        let collision = gizmo::level_collision(&loaded.level);
        let snap = gizmo::snap_targets(loaded, markers);
        let live = std::cell::RefCell::new(&mut inner.live);
        let transform_of = |s: &SubjectRef| -> Option<gizmo::SubjectTransform> {
            live.borrow_mut()
                .pose_of(loaded, s)
                .map(|pose| gizmo::pose_transform(family, pose))
                .or_else(|| gizmo::level_transform(loaded, &index, markers, s))
        };
        let mut gizmo_pick = |o: [f32; 3], d: [f32; 3]| {
            let hit = pick_subject_in(&loaded.scene, scene, &drawn(&walked), &index, markers, o, d);
            Some((hit.subject(), hit.point()?))
        };
        let keyboard = !gizmo_ctx.egui_wants_keyboard_input() && (response.contains_pointer() || gizmo::dragging(&gizmo_ctx, key));
        let mut gizmo_cx = gizmo::GizmoCx {
            ctx: &gizmo_ctx,
            tab_key: key,
            game,
            family,
            level: loaded.id,
            camera: &camera,
            size,
            rect,
            selection: &editor.selection,
            lock_selection: editor.lock_selection,
            transform_of: &transform_of,
            collision: &collision,
            pick: &mut gizmo_pick,
            snap: &snap,
            keyboard,
        };
        for intent in output.intents {
            let Some(intent) = gizmo::route(&mut gizmo_cx, intent, &mut gizmo_out) else { continue };
            match intent {
                Intent::Select { ndc, op, .. } => {
                    let (origin, direction) = camera_ray(&camera, size, ndc);
                    let indices = drawn(&walked);
                    inner.picked = pick_in(&loaded.scene, scene, &indices, origin, direction);
                    let hit = pick_subject_in(&loaded.scene, scene, &indices, &index, markers, origin, direction).subject();
                    // The AI Objectives window picking areas for its task:
                    // a click on an area goes to the task, not the selection.
                    let (armed, zone) =
                        with_tab_state::<sidebar::ai_objectives::AreaPicking, _>(ui.ctx(), key, |picking| (picking.armed, picking.zone));
                    if armed
                        && let Some(shapes) = loaded.ai_shapes.as_deref()
                        && let Some(area) = crate::app::model_preview::next::overlay::ai::area_at(
                            shapes,
                            hit,
                            origin,
                            direction,
                            inner.picked.as_ref().map(|picked| picked.distance),
                            &shown_area_kinds(ui.ctx(), key),
                            zone,
                        )
                    {
                        with_tab_state::<sidebar::ai_objectives::AreaPicking, _>(ui.ctx(), key, |picking| picking.clicks.push(area));
                        ui.ctx().request_repaint();
                        continue;
                    }
                    with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.click(hit, op));
                }
                Intent::BoxSelect { rect: band, op, finished: true } => {
                    let ppp = ui.ctx().pixels_per_point();
                    let to_px = |p: egui::Pos2| [(p.x - rect.min.x) * ppp, (p.y - rect.min.y) * ppp];
                    let band = ScreenRect::from_corners(to_px(band.min), to_px(band.max));
                    let inside = box_select(&view, band, band_candidates(&index, scene, markers));
                    with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.apply_box(&inside, op));
                }
                Intent::History(HistoryStep::Back) => {
                    with_tab_state::<EditorTabState, _>(ui.ctx(), key, EditorTabState::back);
                }
                Intent::History(HistoryStep::Forward) => {
                    with_tab_state::<EditorTabState, _>(ui.ctx(), key, EditorTabState::forward);
                }
                Intent::ClearSelection => {
                    with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.select(Selection::new()));
                }
                // The world ruler (P2-E): a left click in the Ruler mode sets its next point.
                Intent::ToolClick { mode: ToolMode::Ruler, ndc, .. } => {
                    let (origin, direction) = camera_ray(&camera, size, ndc);
                    let point = pick_subject_in(&loaded.scene, scene, &drawn(&walked), &index, markers, origin, direction).point();
                    crate::app::model_preview::next::overlay::ruler::click(ui.ctx(), key, loaded.id, point);
                }
                // A band in flight draws itself.
                _ => {}
            }
        }
        gizmo::frame(&mut gizmo_cx, &mut gizmo_out);
        gizmo::overlay_lines(&gizmo_cx)
    } else {
        inner.suspend_picking(ui.ctx(), key);
        Default::default()
    };
    // The drag's preview (P3-C's overrides).
    for out in gizmo_out {
        match out {
            crate::app::model_preview::next::host::gizmo::GizmoOutput::Preview(edits) => {
                for e in &edits {
                    if let Some(pose) = crate::app::model_preview::next::host::gizmo::pose(&e.after) {
                        inner.live.set_override(e.subject, pose);
                    }
                }
                gizmo_ctx.request_repaint();
            }
            crate::app::model_preview::next::host::gizmo::GizmoOutput::Cancel => inner.live.clear_overrides(),
            crate::app::model_preview::next::host::gizmo::GizmoOutput::Settled => inner.live.settle_overrides(),
        }
    }
    // The executor's pipelines build on workers and nothing on this thread
    // hears when they are done, so a new level repaints for a few seconds.
    let now = ui.input(|input| input.time);
    // A layer change can build pipelines too (Halo 3's bloom off bakes new
    // post constants): it repaints for the same while.
    if inner.visible.as_ref().is_some_and(|(k, _)| k.level == loaded.id && k.layers != inner.layers) {
        inner.shown_since = Some((loaded.id, now));
    }
    let since = match inner.shown_since {
        Some((id, since)) if id == loaded.id => since,
        _ => {
            inner.shown_since = Some((loaded.id, now));
            now
        }
    };
    if now - since < PIPELINE_SETTLE_SECONDS {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    // The selection's boxes (P1-C's overlay stage), from the selection as
    // the intents above left it.
    let editor = editor_for_frame();
    let frame_overlay =
        crate::app::model_preview::next::overlay::frame_overlay(ui.ctx(), key, Some(document), loaded, &index, &editor, &camera.view(size), live_subjects);
    let mut overlay = crate::app::model_preview::next::overlay::compose(
        &frame_overlay,
        &selection_overlay(&index, scene, &editor.selection, editor.hover, &frame_overlay.out.markers, false),
    );
    overlay.on_top.extend(&gizmo_lines);
    let overlay = Arc::new(overlay);
    // The placement types the hierarchy hides (P1-D): a toggle re-walks.
    let hidden = super::sidebar::hierarchy::hidden_types(ui.ctx(), key, loaded.level.scenario.game);
    inner.camera = Some((loaded.id, camera));
    let tab_key = key;
    // POP-IN: the view is shown once a frame of it leaves nothing out;
    // until then its loading card, and every cluster's draws asked for.
    if inner.gate.0 != loaded.id {
        inner.gate = (loaded.id, Arc::default());
    }
    let gate = Arc::clone(&inner.gate.1);
    let report = *gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if inner.problems.0 != loaded.id {
        inner.problems = (loaded.id, Arc::default());
        inner.logged_problem = None;
    }
    let problems = Arc::clone(&inner.problems.1);
    // A new problem goes to the tab's log once; the strip shows the latest.
    let problem = problems.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if problem.is_some() && problem != inner.logged_problem {
        if let Some(text) = &problem {
            sidebar::log::push(ui.ctx(), key, LogLevel::Error, format!("the level is not fully drawn: {text}"));
        }
        inner.logged_problem = problem;
    }
    // The warm walk sets the level's per-view state (its camera fx, sky
    // and fog) from every cluster; the view's own walk must then set it
    // back for the camera. On a first frame it does (its key is new). When
    // the view is warmed again with its walk unchanged (a lost GPU device
    // replaced: the new device's view is not shown yet), it is walked again.
    let mut warmed = false;
    let warm = if report.shown {
        inner.warm = None;
        None
    } else {
        let warm_key = (loaded.id, inner.layers);
        if inner.warm.as_ref().is_none_or(|(k, _)| *k != warm_key) {
            let mut state = CameraClusterState::default();
            let all = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, true, &mut state, inner.layers);
            inner.warm = Some((warm_key, Arc::new(all.visible)));
            warmed = true;
        }
        inner.warm.as_ref().map(|(_, set)| Arc::clone(set))
    };
    if !report.shown {
        // Under the view: its picture covers it once shown. The rings
        // repaint the panel while they turn.
        super::present::draw_loading_card(ui, rect, super::present::BUILDING_NOTE, &report.progress());
    }
    let key = VisibleKey { level: loaded.id, camera, size, all_clusters: inner.all_clusters, layers: inner.layers, hidden };
    if warmed || inner.visible.as_ref().is_none_or(|(k, _)| *k != key) || inner.live.has_overrides() {
        let mut visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, inner.all_clusters, &mut inner.cluster_state, inner.layers);
        inner.live.fix_visible(loaded, &mut visible, &camera.view(size), inner.all_clusters, inner.layers);
        super::sidebar::hierarchy::retain_shown(&mut visible.visible, &key.hidden, |i| scene.instances.get(i as usize).and_then(|instance| index.subject_of_pick(instance.pick)));
        inner.visible = Some((key, Arc::new(visible)));
    }
    // The layers the level has, once it has been walked (its per-view
    // stages then exist).
    if inner.available.is_none_or(|(id, _)| id != loaded.id) {
        inner.available = Some((loaded.id, available_layers(&loaded.scene)));
    }
    let Some((_, visible)) = inner.visible.clone() else { return };
    // The level's moment: its clock runs while it animates and Animate is
    // on, and the next frame is asked for only then.
    let animates = level_animates(&loaded.scene, inner.colour) && !inner.paused;
    // With scene sound on the clock runs unless the scene is paused (spec
    // §4.3: a static picture does not silence the scene); the picture then
    // holds the moment it last drew, stepping nothing (module doc).
    let running = if crate::app::audio::scene::enabled(ui.ctx()) { !inner.paused } else { animates };
    let ticked = inner.clock.tick(now, running);
    let moment = match inner.scene_sound.picture_time {
        Some((level, time)) if !animates && level == loaded.id => LevelMoment { time, dt: 0.0 },
        _ if !animates => LevelMoment { time: ticked.time, dt: 0.0 },
        _ => ticked,
    };
    inner.scene_sound.picture_time = Some((loaded.id, moment.time));
    advance_level(&loaded.scene, &camera, size, moment);
    if animates {
        if ui.input(|input| input.focused) {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(UNFOCUSED_REPAINT);
        }
    }
    // Only draw selected items (P2-E) thins the frame's copies of the walk.
    let mut frame = layered_frame(&loaded.scene, inner.colour, inner.layers);
    let mut drawn_set = visible.visible.clone();
    crate::app::model_preview::next::overlay::objects::apply_object_filter(ui.ctx(), tab_key, scene, &index, &editor.selection, &mut drawn_set, &mut frame);
    // A structure colouring's remapped scene (P2-C).
    let scene_override = crate::app::model_preview::next::overlay::structure::colouring_scene_for(
        ui.ctx(), tab_key, loaded, inner.colour, [camera.position.x, camera.position.y, camera.position.z], &editor.selection,
    );
    // The labels' anchors to test against this frame's depth (see-through off).
    let label_probe = crate::app::model_preview::next::overlay::occlusion::request(ui.ctx(), response.id, &camera.view(size), &frame_overlay);
    let level = LevelFrame {
        frame,
        scene: Arc::clone(&loaded.scene),
        visible: drawn_set,
        camera,
        time: moment.time,
        overlay,
        scene_override: scene_override.or(drawn_scene.clone()),
        label_probe,
        warm,
        gate: Some(gate),
        problems: Some(problems),
    };
    add_level_callback(ui, rect, response.id.value(), Some(super::state::tab_owner(ui.ctx(), tab_key)), level);
    // The view's own memory (its labels' occlusion answers) goes when the tab closes.
    super::state::note_tab_slot::<Arc<crate::app::model_preview::next::overlay::occlusion::LabelOcclusion>>(ui.ctx(), tab_key, response.id.with("label occlusion"));
    // Over the picture, so added after it: the box-select band and the Space hint.
    super::viewport::draw_view_marks(ui, rect, tab_key, space_claim);
    let occlusion = crate::app::model_preview::next::overlay::occlusion::occlusion(ui.ctx(), response.id);
    // No labels over the loading card.
    if report.shown {
        crate::app::model_preview::next::overlay::labels::draw_labels(ui, rect, &camera.view(size), &frame_overlay, &occlusion);
    }
    let weak = ui.visuals().weak_text_color();
    if visible.start.is_none()
        && !inner.all_clusters
        && matches!(loaded.level.scenario.family, GameFamily::Halo1 | GameFamily::Halo2)
    {
        centre_note(
            ui,
            rect,
            "The camera has not been in a cluster: Halo CE and Halo 2 draw nothing until it is (or tick All clusters in the Level card).",
            weak,
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_held_level_cannot_queue_delete_for_a_shifted_placement() {
        use crate::app::model_preview::next::editor::edit;
        use blam_sim::scenario::scenario_subjects::SubjectSource;
        let game = GameId::HaloCe;
        let tags = crate::core::test_kits::kit_tags(game);
        let key = "levels/test/beavercreek/beavercreek.scenario";
        let file = tags.join(key);
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_HCEEK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let document = crate::core::source::store::loose_tags(&tags, game, &definitions).read_tag("scenario", &scenario_path(key)).expect("Beaver Creek");
        let loaded = crate::app::model_preview::next::level::load::load_level_in_store(LevelRequest {
            host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags.clone(), kit_root: None, game, definitions_root: definitions.clone(),
            scenario: scenario_path(key), document: Some(document.clone()), selection: None,
        }).expect("Beaver Creek loads");
        let tag = PanelTag {
            key, display_path: key, group_tag: u32::from_be_bytes(*b"scnr"), group_name: Some("scenario"),
            game: Some(game), tag: &document, tags_root: Some(&tags), kit_root: None, definitions_root: Some(&definitions),
        };
        let ctx = egui::Context::default();
        let mut view = LevelViewInner { started: true, loaded: Some(Arc::clone(&loaded)), paused: true, ..Default::default() };
        view.live.load_started(Some((1, 0)));
        view.live.adopt_loaded(&loaded);
        view.gate.0 = loaded.id;
        let kind = loaded.level.scenario.placements.iter().find(|p| {
            SubjectSource::from(p.source) == SubjectSource::Scenario && p.block_index == 2
        }).expect("three inline rows").kind;
        let row = |block_index| SubjectRef::Placement { source: SubjectSource::Scenario, kind, block_index };
        with_tab_state::<EditorTabState, _>(&ctx, key, |editor| editor.select(Selection::from_subjects([row(1)])));
        // A is removed. The selected B is now row 0. In the held picture B
        // is still at row 1, which now belongs to C in the document.
        with_tab_state::<EditorTabState, _>(&ctx, key, |editor| editor.remap(|s| s.after_delete(&row(0))));
        let mut time = 0.0;
        let mut pass = |ready: bool, shown: bool, delete: Option<bool>| {
            view.gate.1.lock().unwrap().shown = shown;
            time += 1.0 / 60.0;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 400.0));
            let mut events = vec![egui::Event::PointerMoved(screen.center())];
            if let Some(pressed) = delete {
                events.push(egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
            }
            let raw = egui::RawInput { screen_rect: Some(screen), time: Some(time), events, focused: true, ..Default::default() };
            let _ = crate::app::run_ui_test(&ctx, raw, |ui| {
                draw_level_view(ui, screen, &tag, &loaded, &mut view, ready);
            });
        };
        pass(false, true, None);
        for (ready, shown) in [(false, true), (true, false), (true, true)] {
            pass(ready, shown, Some(true));
            assert_eq!(edit::has_pending(&ctx, key), ready && shown, "rows {ready}, presented {shown}");
            assert_eq!(with_tab_state::<EditorTabState, _>(&ctx, key, |editor| editor.selection.anchor()), Some(row(0)));
            pass(ready, shown, Some(false));
        }
        assert!(edit::discard_stale_requests(&ctx, key), "a subsequent row change cancels the queued delete");
        assert!(!edit::has_pending(&ctx, key));

        // The sound card and the listener share these indices. A new
        // plan must wait for the active document to agree with the level.
        use crate::app::audio::scene;
        scene::edit_prefs(&ctx, |prefs| prefs.enabled = true);
        let sound = ScenarioSoundCx { kit: crate::app::kits::kit::KitId(1), focused: true, language: None, pose_documents: None };
        let playback = scene::PlaybackKey { kit: sound.kit, key: key.to_owned() };
        let needs_plan = || scene::wants_plan(&ctx, &playback, plan_source(loaded.id, &[]), None).is_some();
        view.live.load_started(Some((2, 0)));
        assert!(!view.rows_ready());
        publish_scene_sound(&ctx, &tag, &sound, &loaded, &mut view, &[]);
        assert!(needs_plan());
        view.live.adopt_loaded(&loaded);
        assert!(view.rows_ready());
        publish_scene_sound(&ctx, &tag, &sound, &loaded, &mut view, &[]);
        assert!(!needs_plan());
    }

    #[test]
    fn refused_scenario_delete_does_not_fence_auditions_or_remap_selection() {
        use super::{EditorTabState, ObjectType, Selection, SubjectRef, placement_rows_pending, with_tab_state};
        use blam_sim::scenario::scenario_subjects::SubjectSource;
        use crate::app::{Baboon, editor::dialogs::EditorCommand, loose_fixture::{LooseKit, app}};
        use crate::core::document::{LayoutStamp, apply::DeferredOps, ops::{BlockEdit, BlockOp}};

        let fixture = LooseKit::new("refused-scenario-delete", "halo2_mcc");
        fixture.write_mcc("scene", "scenario", |tag| {
            let mut root = tag.root_mut();
            let mut field = root.field_mut("bipeds").unwrap();
            let mut block = field.as_block_mut().unwrap();
            block.add_element();
            block.add_element();
        });
        let mut app = app();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "scene.scenario");
        let ctx = app.egui_ctx.clone();
        let subject = |block_index| SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Biped, block_index };
        with_tab_state::<EditorTabState, _>(&ctx, &key, |editor| editor.select(Selection::from_subjects([subject(1)])));
        let kit = app.model.kits[app.model.active].id;
        let opened = app.model.kits[app.model.active].parsed_tags[&key].layout_stamp();
        let delete = |app: &mut Baboon, opened_at| {
            app.apply_editor_command(EditorCommand::ApplyScenarioOps {
                kit, opened_at, tag_key: key.clone(), label: "Delete", deleted: vec![subject(0)],
                ops: DeferredOps { block_ops: vec![BlockOp { path: "bipeds".into(), kind: BlockEdit::Delete(0) }], ..Default::default() },
            }, &ctx);
        };
        let selected = || with_tab_state::<EditorTabState, _>(&ctx, &key, |editor| editor.selection.anchor());
        delete(&mut app, LayoutStamp { revision: opened.revision + 1, ..opened });
        assert!(app.model.status.text().contains("blocks changed"));
        assert!(!placement_rows_pending(&ctx, &key));
        assert_eq!(selected(), Some(subject(1)));
        delete(&mut app, opened);
        assert!(placement_rows_pending(&ctx, &key), "a real delete fences the old row layout");
        assert_eq!(selected(), Some(subject(0)), "the surviving selection follows the committed delete");
        app.undo_current_tag();
        assert_eq!(selected(), Some(subject(1)), "undo applies the actual inverse");
        app.redo_current_tag();
        assert_eq!(selected(), Some(subject(0)), "redo applies the deletion again");
    }

    /// An answering variant child's slot path finds the object the table
    /// made for it: each slot the element of the parent's variant's
    /// `objects` (`VariantChild::variant_object`), from the root down; a
    /// slot the table did not make is no object.
    #[test]
    fn an_ancestor_slot_path_finds_its_variant_child_object() {
        use super::variant_child_object;
        use blam_sim::objects::object_definitions::VariantChild;
        use blam_sim::objects::object_placement::LevelObjects;
        // Root 0 has children at slots 0 (object 3) and 2 (object 4); object
        // 4 has a child at slot 1 (object 5).
        let table = LevelObjects {
            variant_children: vec![
                VariantChild { object: 3, parent: 0, variant_object: 0 },
                VariantChild { object: 4, parent: 0, variant_object: 2 },
                VariantChild { object: 5, parent: 4, variant_object: 1 },
            ],
            ..LevelObjects::default()
        };
        assert_eq!(variant_child_object(&table, 0, &[2]), Some(4));
        assert_eq!(variant_child_object(&table, 0, &[2, 1]), Some(5));
        assert_eq!(variant_child_object(&table, 0, &[0, 1]), None, "object 3 has no child at slot 1");
        assert_eq!(variant_child_object(&table, 0, &[1]), None);
        assert_eq!(variant_child_object(&table, 0, &[]), Some(0), "no slots: the root");
    }

    /// Audit g4:293 (`h3-pending.md`): a listener cluster answer is used
    /// only for the level and position it was asked for. The same position
    /// after a zone switch (`ab → bc → ab`, each a new load) is looked up
    /// again rather than answered from the old geometry; a moved listener
    /// is looked up again; an unchanged one is not.
    #[test]
    fn a_cluster_answer_is_used_only_for_its_level_and_position() {
        use super::{ClusterQuery, listener_cluster_for};
        use blam_sim::sound::sound_environment_definitions::ListenerCluster;
        let at = |bsp: u16, cluster: u16| ListenerCluster { bsp_cluster: Some((bsp, cluster)), resolved: true };
        let mut cache: Option<ClusterQuery> = None;
        let mut lookups = 0;
        let mut ask = |cache: &mut Option<ClusterQuery>, level: u64, position: [f32; 3], answer: ListenerCluster| {
            listener_cluster_for(cache, level, position, || {
                lookups += 1;
                answer
            })
        };
        let here = [1.0, 2.0, 3.0];
        assert_eq!(ask(&mut cache, 1, here, at(0, 4)), at(0, 4));
        assert_eq!(ask(&mut cache, 1, here, at(9, 9)), at(0, 4), "unchanged: the answer stands");
        // Zone switch `ab → bc`: a new load at the same position.
        assert_eq!(ask(&mut cache, 2, here, at(1, 7)), at(1, 7), "another level is asked again");
        // Back to `ab`: another load again; the first answer is not reused.
        assert_eq!(ask(&mut cache, 3, here, at(0, 5)), at(0, 5));
        // The listener moves two units.
        assert_eq!(ask(&mut cache, 3, [3.0, 2.0, 3.0], ListenerCluster { bsp_cluster: None, resolved: true }), ListenerCluster { bsp_cluster: None, resolved: true });
        assert_eq!(ask(&mut cache, 3, here, at(0, 5)), at(0, 5), "back where it was: asked again, not the stale answer");
        drop(ask);
        assert_eq!(lookups, 5);
    }

    /// A placement row edit names its block as the sound plan does: the
    /// scenario's own by the scenario's path, a merged tag's by its path;
    /// other subjects and unknown merge sources give none.
    #[test]
    fn placement_row_edits_name_the_plans_source_blocks() {
        use super::{PlacementRowEdit, row_edit_of};
        use blam_sim::objects::object_placement::ObjectType;
        use blam_sim::scenario::scenario::{MergeLog, MergeSource};
        use blam_sim::scenario::scenario_subjects::{SubjectRef, SubjectSource};
        use blam_sim::sound::sound_world::RowEdit;
        let merges = MergeLog { sources: vec![MergeSource { group: "scenario_scenery_resource".to_owned(), path: "levels\\a\\a_scenery".to_owned(), blocks: Vec::new() }], ..MergeLog::default() };
        let placement = |source, block_index| SubjectRef::Placement { source, kind: ObjectType::Scenery, block_index };
        let kind = ObjectType::Scenery.into();
        assert_eq!(
            row_edit_of(&PlacementRowEdit::Deleted(placement(SubjectSource::Scenario, 3)), "levels\\a\\a", &merges),
            Some(RowEdit::Deleted { source: "levels\\a\\a".to_owned(), kind, block_index: 3 })
        );
        assert_eq!(
            row_edit_of(&PlacementRowEdit::Inserted(placement(SubjectSource::Merged(0), 1)), "levels\\a\\a", &merges),
            Some(RowEdit::Inserted { source: "levels\\a\\a_scenery".to_owned(), kind, block_index: 1 })
        );
        assert_eq!(row_edit_of(&PlacementRowEdit::Deleted(placement(SubjectSource::Merged(4), 1)), "levels\\a\\a", &merges), None);
        assert_eq!(row_edit_of(&PlacementRowEdit::Deleted(SubjectRef::Cluster { bsp: Default::default(), cluster: 0 }), "levels\\a\\a", &merges), None);
    }

    /// An owner deleted once is removed once; one put back is not removed.
    #[test]
    fn deletions_are_sent_once_and_stamp_the_plan() {
        assert_eq!(super::newly_removed(&[], &[3, 5]), vec![3, 5]);
        assert_eq!(super::newly_removed(&[3], &[3, 5]), vec![5]);
        assert!(super::newly_removed(&[3, 5], &[3]).is_empty());
        // No deletion: the level's id alone (the stamp before any edit).
        assert_eq!(super::plan_source(42, &[]), 42);
        assert_ne!(super::plan_source(42, &[1]), super::plan_source(42, &[2]));
        assert_ne!(super::plan_source(42, &[1]), 42);
    }

    /// The host's CE / Halo 2 markers are the table's under where the
    /// object stands; an object whose markers are unknown sends none.
    #[test]
    fn table_markers_follow_the_object() {
        use blam_sim::objects::object_marker_table::ObjectMarkerTable;
        use blam_tags::math::matrix_math::translation;
        let table = ObjectMarkerTable::of(vec![
            (Some(vec![("light".to_owned(), translation([0.0, 0.0, 1.0]))]), translation([0.0; 3])),
            (None, translation([0.0; 3])),
        ]);
        let moved = super::table_markers(&table, 0, &translation([5.0, 0.0, 0.0])).expect("known");
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].0, "light");
        assert_eq!([moved[0].1[9], moved[0].1[10], moved[0].1[11]], [5.0, 0.0, 1.0]);
        assert!(super::table_markers(&table, 1, &translation([0.0; 3])).is_none());
        assert!(super::table_markers(&table, 9, &translation([0.0; 3])).is_none());
    }

    /// Halo 2's poses take the table's node zero under where the object
    /// stands now (family-lifetimes.md: H2 places a missed marker at node
    /// zero); a pose that has one keeps it, an object the table knows no
    /// node zero for sends none.
    #[test]
    fn inactive_functions_compare_equal_and_resend_only_on_change() {
        // An inactive function goes as NaN; the same list again is not a
        // change (NaN compared by bits), a value turning on is.
        let off = vec![("phantom_power".to_owned(), f32::NAN), ("one".to_owned(), 1.0)];
        assert!(super::same_functions(&off, &off.clone()));
        let on = vec![("phantom_power".to_owned(), 0.4), ("one".to_owned(), 1.0)];
        assert!(!super::same_functions(&off, &on));
        assert!(!super::same_functions(&off, &off[..1]));
    }

    /// reach-expiry.md: the level objects whose placement type the
    /// hierarchy hides are the ones skipped (`SceneTick::skipped`), by
    /// their `Level::objects` index; nothing is skipped with no type
    /// hidden, and an object without a placement row never is.
    #[test]
    fn hidden_types_skip_their_level_objects() {
        use blam_sim::objects::object_placement::ObjectType;
        let kinds = [Some(ObjectType::Scenery), Some(ObjectType::Machine), None, Some(ObjectType::Scenery), Some(ObjectType::Crate)];
        assert_eq!(super::hidden_of_kinds(kinds.into_iter(), &[ObjectType::Scenery]), vec![0, 3]);
        assert_eq!(super::hidden_of_kinds(kinds.into_iter(), &[ObjectType::Machine, ObjectType::Crate]), vec![1, 4]);
        assert!(super::hidden_of_kinds(kinds.into_iter(), &[]).is_empty());
        assert!(super::hidden_of_kinds(kinds.into_iter(), &[ObjectType::Biped]).is_empty());
    }

    #[test]
    fn table_node_zero_follows_the_object() {
        use blam_sim::objects::object_marker_table::ObjectMarkerTable;
        use blam_sim::sound::sound_world::{OwnerPose, OwnerRef};
        use blam_tags::math::matrix_math::translation;
        let table = ObjectMarkerTable::of(vec![(Some(Vec::new()), translation([0.0; 3])), (None, translation([0.0; 3])), (Some(Vec::new()), translation([0.0; 3]))])
            .with_node_zeros(vec![Some(translation([0.0, 0.0, 0.5])), None, Some(translation([0.0, 0.0, 0.5]))]);
        let pose = |owner: u32, x: f32, node_zero: Option<[f32; 12]>| OwnerPose { owner: OwnerRef::LevelObject(owner), transform: translation([x, 0.0, 0.0]), markers: Vec::new(), functions: Vec::new(), node_zero, teleported: false, speed: None };
        let kept = translation([9.0, 9.0, 9.0]);
        let mut owners = vec![pose(0, 5.0, None), pose(1, 5.0, None), pose(2, 5.0, Some(kept)), pose(7, 5.0, None)];
        super::supply_table_node_zero(&table, &mut owners);
        let at = |m: Option<[f32; 12]>| m.map(|m| [m[9], m[10], m[11]]);
        assert_eq!(at(owners[0].node_zero), Some([5.0, 0.0, 0.5]));
        assert!(owners[1].node_zero.is_none());
        assert_eq!(owners[2].node_zero, Some(kept));
        assert!(owners[3].node_zero.is_none());
    }

    /// Node zero in object space: the default pose is the inverse of its
    /// inverse bind; a stored pose's skin row times the bind moves it.
    #[test]
    fn node_zero_follows_the_bind_and_the_stored_pose() {
        // Node zero bound one unit up: its inverse bind moves down one.
        let inverse_bind = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, -1.0]];
        let rest = super::node_zero_local(inverse_bind, None);
        assert_eq!([rest[9], rest[10], rest[11]], [0.0, 0.0, 1.0]);
        // A stored pose that slides node zero two units forward.
        let skin = [[1.0, 0.0, 0.0, 2.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let posed = super::node_zero_local(inverse_bind, Some(&skin));
        assert_eq!([posed[9], posed[10], posed[11]], [2.0, 0.0, 1.0]);
        assert_eq!([posed[0], posed[4], posed[8]], [1.0, 1.0, 1.0], "axes kept");
    }

    #[test]
    fn switching_the_zone_set_keeps_the_camera() {
        use blam_tags::math::RealPoint3d;
        let camera = FlyingCamera { position: RealPoint3d { x: 12.0, y: -3.0, z: 4.5 }, yaw: 1.1, pitch: -0.2, fov_y: 1.2, speed: 4.0 };
        // A load after the first keeps the camera, under the new level's id.
        assert_eq!(super::carried_camera(Some((7, camera)), 8), Some((8, camera)));
        // Control: the first load has no camera to keep, so the start camera is used.
        assert_eq!(super::carried_camera(None, 8), None);
    }

    use super::*;

    #[test]
    fn the_page_is_the_toolbar_over_the_view_and_its_strip_beside_the_sidebar() {
        let page = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(1400.0, 800.0));
        let rects = page_rects(&SidebarState::default(), page);
        assert_eq!(rects.toolbar, egui::Rect::from_min_size(page.min, egui::vec2(1400.0, TOOLBAR_HEIGHT)));
        assert_eq!(rects.view.top(), rects.toolbar.bottom());
        assert_eq!(rects.view.bottom(), rects.strip.top());
        assert_eq!(rects.strip.height(), STATUS_STRIP_HEIGHT);
        assert_eq!(rects.strip.bottom(), page.bottom());
        assert_eq!((rects.view.left(), rects.view.right()), (rects.strip.left(), rects.strip.right()));
        assert!(!rects.sidebar.rail);
        assert_eq!(rects.sidebar.side.width(), sidebar::DEFAULT_WIDTH);
        assert_eq!(rects.sidebar.side.top(), rects.toolbar.bottom(), "the sidebar starts under the toolbar");
        assert_eq!(rects.view.right(), rects.sidebar.handle.left());
        // Control: a laptop-narrow page folds the sidebar to the rail and
        // gives the view the room.
        let narrow = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 800.0));
        let rects = page_rects(&SidebarState::default(), narrow);
        assert!(rects.sidebar.rail);
        assert_eq!(rects.view.width(), 800.0 - sidebar::RAIL_WIDTH - sidebar::LIMITS.gap);
    }

    /// A scenario's tab as the editor hosts it: a header over the panel,
    /// both in the tag page's vertical scroll area (`shell::tag_tiles`),
    /// on a laptop-short screen. No kit, so the level never loads: the
    /// view, toolbar, sidebar and strip all draw.
    struct PageRig {
        ctx: egui::Context,
        time: f64,
        tag: TagFile,
    }

    /// What one pass of [`PageRig`] saw.
    struct PagePass {
        output: egui::FullOutput,
        /// The tag page's scroll offset.
        offset: f32,
        /// The header's top.
        header_top: f32,
        /// The space the panel was given, and the page's bottom once drawn.
        given: egui::Rect,
        drawn_bottom: f32,
    }

    const PAGE_SCREEN: egui::Vec2 = egui::vec2(1400.0, 330.0);
    const PAGE_KEY: &str = "levels\\test\\page.scenario";

    impl PageRig {
        fn new() -> PageRig {
            let tag = TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc").join("scenario.json")).unwrap();
            PageRig { ctx: egui::Context::default(), time: 0.0, tag }
        }

        fn pass(&mut self, events: Vec<egui::Event>) -> PagePass {
            self.time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, PAGE_SCREEN)),
                time: Some(self.time),
                events,
                ..egui::RawInput::default()
            };
            let tag = PanelTag {
                key: PAGE_KEY,
                display_path: "levels/test/page.scenario",
                group_tag: u32::from_be_bytes(*b"scnr"),
                group_name: Some("scenario"),
                game: Some(GameId::Halo3),
                tag: &self.tag,
                tags_root: None,
                kit_root: None,
                definitions_root: None,
            };
            let (mut offset, mut header_top) = (0.0, 0.0);
            let (mut given, mut drawn_bottom) = (egui::Rect::NOTHING, 0.0);
            let output = crate::app::run_ui_test(&self.ctx, raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let scrolled = crate::app::ScrollArea::vertical()
                        .id_salt("page_rig_tag_tile")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            header_top = ui.label("Scenario header").rect.top();
                            given = egui::Rect::from_min_size(ui.cursor().min, ui.available_size());
                            draw_panel(ui, &tag, None, None);
                            drawn_bottom = ui.min_rect().bottom();
                        });
                    offset = scrolled.state.unclamped_offset().y;
                });
            });
            PagePass { output, offset, header_top, given, drawn_bottom }
        }

        /// The pointer rests at `pos`, a trackpad scrolls there, and the
        /// smoothed tail and any bounce play out. Every pass after the rest.
        fn scroll_at(&mut self, pos: egui::Pos2, delta: egui::Vec2) -> Vec<PagePass> {
            self.pass(vec![egui::Event::PointerMoved(pos)]);
            self.pass(vec![egui::Event::PointerMoved(pos)]);
            let mut passes = Vec::new();
            for _ in 0..4 {
                passes.push(self.pass(vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Trackpad,
                    modifiers: egui::Modifiers::NONE,
                }]));
            }
            for _ in 0..40 {
                passes.push(self.pass(Vec::new()));
            }
            passes
        }
    }

    /// The first text the pass painted inside `rect`.
    fn first_text_in(output: &egui::FullOutput, rect: egui::Rect) -> Option<(String, egui::Rect)> {
        crate::app::painted_texts(output).into_iter().find(|(_, at)| rect.contains(at.center()))
    }

    #[test]
    fn the_panel_takes_exactly_the_rest_of_the_page() {
        let mut rig = PageRig::new();
        rig.pass(Vec::new());
        let pass = rig.pass(Vec::new());
        // The screen is short: the rest of the page is under the old 360-point
        // least height that made the page scroll.
        assert!(pass.given.height() < 360.0, "the rig's page is laptop-short: {:?}", pass.given);
        assert!((pass.drawn_bottom - pass.given.bottom()).abs() < 0.5, "the panel ends where the page does: {} against {}", pass.drawn_bottom, pass.given.bottom());
        assert_eq!(pass.offset, 0.0);
    }

    #[test]
    fn a_trackpad_scroll_over_the_view_leaves_the_page_still_and_one_over_the_cards_scrolls_them() {
        let mut rig = PageRig::new();
        rig.pass(Vec::new());
        let first = rig.pass(Vec::new());
        let rects = page_rects(&SidebarState::default(), egui::Rect::from_min_max(first.given.min, egui::pos2(first.given.max.x, first.drawn_bottom)));
        assert!(!rects.sidebar.rail, "the rig's page is wide enough for the card column");
        let header_top = first.header_top;

        // Over the view: the view dollies; the page neither scrolls nor
        // rubber-bands, and the header stays where it was.
        for (i, pass) in rig.scroll_at(rects.view.center(), egui::vec2(0.0, -120.0)).iter().enumerate() {
            assert_eq!(pass.offset, 0.0, "pass {i}: the tag page scrolled under the view");
            assert_eq!(pass.header_top, header_top, "pass {i}: the header moved");
        }

        // Control: the same scroll over the card column scrolls the column
        // (its first text rises), and still not the page.
        let side = rects.sidebar.side;
        let before = rig.pass(Vec::new());
        let (text, _) = first_text_in(&before.output, side).expect("the card column paints text");
        let at = crate::app::text_rect(&before.output, &text).expect("the card's text is painted");
        let passes = rig.scroll_at(side.center(), egui::vec2(0.0, -120.0));
        for (i, pass) in passes.iter().enumerate() {
            assert_eq!(pass.offset, 0.0, "pass {i}: the tag page scrolled under the cards");
            assert_eq!(pass.header_top, header_top, "pass {i}: the header moved");
        }
        let after = crate::app::text_rect(&passes.last().unwrap().output, &text).expect("the card's text is still painted");
        assert!(after.top() < at.top() - 1.0, "the card column scrolled: {text:?} from {} to {}", at.top(), after.top());
    }

    #[test]
    fn only_a_scenario_is_drawn() {
        let scnr = u32::from_be_bytes(*b"scnr");
        assert!(is_scenario(scnr, Some("scenario")));
        assert!(is_scenario(scnr, None));
        assert!(!is_scenario(u32::from_be_bytes(*b"sbsp"), Some("scenario_structure_bsp")));
        assert!(!is_scenario(u32::from_be_bytes(*b"hlmt"), Some("model")));
        assert!(!is_scenario(scnr, Some("something_else")));
    }

    #[test]
    fn a_scenario_path_loses_its_extension_and_takes_backslashes() {
        assert_eq!(scenario_path("levels/multi/guardian/guardian.scenario"), "levels\\multi\\guardian\\guardian");
        assert_eq!(scenario_path("levels\\a\\b.scenario"), "levels\\a\\b");
        // Only the scenario extension goes: a dotted name keeps its dot.
        assert_eq!(scenario_path("levels/a/b.v2"), "levels\\a\\b.v2");
    }
}
