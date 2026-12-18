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
use blam_render::render::render::{LevelClock, advance_level, level_animates};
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
    #[cfg(test)]
    pub fn gate_report(&self) -> Option<blam_render::render::views::render_view_present::GateReport> {
        let loaded = self.loaded.as_ref()?;
        (self.gate.0 == loaded.id).then(|| *self.gate.1.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// [`LevelViewInner`] shared, for egui memory.
#[derive(Clone, Default)]
pub struct LevelView(pub Arc<Mutex<LevelViewInner>>);

impl LevelViewInner {
    fn start(&mut self, ctx: &egui::Context, request: LevelRequest, creation: blam_sim::objects::object_placement::CreationOptions) {
        self.start_with(ctx, request, creation, Vec::new());
    }

    /// [`Self::start`], reading the editor's copies of the scenario's open
    /// resource tags (`edit::load_documents`) instead of their files.
    fn start_with(&mut self, ctx: &egui::Context, request: LevelRequest, creation: blam_sim::objects::object_placement::CreationOptions, documents: Vec<(String, String, blam_tags::TagFile)>) {
        self.started = true;
        self.job = Some(crate::app::model_preview::next::level::load::load_level_job_with_documents(ctx, request, creation, documents));
    }

    /// Take a finished load: a new level resets the camera and the pick.
    /// What finished, for the log.
    fn poll(&mut self) -> Option<Result<Arc<LoadedLevel>, String>> {
        let result = self.job.as_ref().and_then(LevelJob::poll)?;
        self.job = None;
        match &result {
            Ok(loaded) => {
                self.loaded = Some(Arc::clone(loaded));
                self.error = None;
                self.picked = None;
                self.visible = None;
                self.cluster_state = CameraClusterState::default();
                self.clock = LevelClock::default();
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
    let merged_docs = crate::app::model_preview::next::editor::edit::merged_documents(edit.as_ref().and_then(|edit| edit.open_tags), inner.loaded.as_deref());
    let stamp = edit.as_ref().map(|edit| crate::app::model_preview::next::editor::edit::level_stamp(edit.document_revision, &merged_docs));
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
                inner.live.load_started(stamp);
                inner.start(ui.ctx(), request, crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key));
            }
            None => {
                inner.started = true;
                inner.error = Some(LOOSE_ONLY_NOTE.to_owned());
                sidebar::log::push(ui.ctx(), tag.key, LogLevel::Error, LOOSE_ONLY_NOTE);
            }
        }
    }
    if let Some(finished) = inner.poll() {
        match &finished {
            Ok(loaded) => {
                // A later load of this tab's scenario (another zone set or
                // BSP) keeps the camera where the user left it; only the
                // first load starts at the level's start camera.
                inner.camera = carried_camera(inner.camera, loaded.id);
                if let Some((camera, clock)) = inner.live.adopt(loaded.id) {
                    if let Some(camera) = camera {
                        inner.camera = Some((loaded.id, camera));
                    }
                    inner.clock = clock;
                }
            }
            Err(_) => {
                let level = inner.loaded.as_ref().map(|loaded| loaded.id);
                inner.live.load_failed(level);
            }
        }
        log_load(ui.ctx(), tag.key, &finished);
    }
    // P3-C: follow the document (patch, or the fallback reload keeping the camera and selection).
    if let (Some(loaded), Some(stamp)) = (inner.loaded.clone(), stamp) {
        use crate::app::model_preview::next::editor::sync::SyncResponse;
        let creation = crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key);
        let mut builder = blam_render::render::render_scene_patch::object_builder(&loaded);
        let provider = || {
            let mut provider = crate::core::source::store::loose_tags(tag.tags_root?, tag.game?, tag.definitions_root?)
                .with_document("scenario", &scenario_path(tag.display_path), tag.tag.clone());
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
                if let Some(request) = request(loaded.selection) {
                    let camera = inner.camera.filter(|(id, _)| *id == loaded.id).map(|(_, camera)| camera);
                    let clock = inner.clock;
                    inner.live.begin_reload(loaded.id, stamp, camera, clock);
                    inner.start_with(ui.ctx(), request, creation, crate::app::model_preview::next::editor::edit::load_documents(&merged_docs));
                    sidebar::log::push(ui.ctx(), tag.key, LogLevel::Info, format!("reloaded: {why}"));
                }
            }
            SyncResponse::Failed(why) => sidebar::log::push(ui.ctx(), tag.key, LogLevel::Warning, format!("the view could not follow the document: {why}")),
            SyncResponse::Overlays | SyncResponse::Unchanged | SyncResponse::Waiting => {}
        }
        for note in std::mem::take(&mut inner.live.notes) {
            sidebar::log::push(ui.ctx(), tag.key, LogLevel::Warning, note);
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
    // The toolbar and the cards draw before the view, so what they change
    // shows this frame, and a flyout's Esc is taken before the view hears it.
    let mut requests = PanelRequests::default();
    {
        let mut cx = CardCx {
            ctx: ui.ctx().clone(),
            tab_key: tag.key,
            game: tag.game,
            tag: tag.tag,
            loaded: inner.loaded.clone(),
            view: &mut inner,
            edit: edit.as_deref_mut(),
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
    draw_level_view(ui, view, tag.key, tag.game, tag.tag, &loaded, &mut inner);
    draw_status_strip(ui, strip, view, tag.key, tag.game, &inner, Some(&loaded));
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

fn draw_level_view(ui: &mut egui::Ui, rect: egui::Rect, key: &str, game: Option<GameId>, document: &TagFile, loaded: &Arc<LoadedLevel>, inner: &mut LevelViewInner) {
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
    let editor = with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.clone());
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
        menu_items: Some(&mut edit_items),
    };
    let output = level_input(ui, &response, rect, &mut camera, &mut input);
    crate::app::model_preview::next::editor::edit::read_shortcuts(ui.ctx(), &response, key, game);
    // What the input asks of the selection (P1-C's model, through its history).
    let view = camera.view(size);
    // The gizmo and the placement tools (P3-D) take their intents first.
    let gizmo_ctx = ui.ctx().clone();
    let mut gizmo_out = Vec::new();
    let gizmo_lines;
    {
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
        gizmo_lines = gizmo::overlay_lines(&gizmo_cx);
    }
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
    let editor = with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.clone());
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
    let warm = if report.shown {
        inner.warm = None;
        None
    } else {
        let warm_key = (loaded.id, inner.layers);
        if inner.warm.as_ref().is_none_or(|(k, _)| *k != warm_key) {
            let mut state = CameraClusterState::default();
            let all = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, true, &mut state, inner.layers);
            inner.warm = Some((warm_key, Arc::new(all.visible)));
        }
        inner.warm.as_ref().map(|(_, set)| Arc::clone(set))
    };
    if !report.shown {
        // Under the view: its picture covers it once shown. The rings
        // repaint the panel while they turn.
        super::present::draw_loading_card(ui, rect, super::present::BUILDING_NOTE, &report.progress());
    }
    let key = VisibleKey { level: loaded.id, camera, size, all_clusters: inner.all_clusters, layers: inner.layers, hidden };
    if inner.visible.as_ref().is_none_or(|(k, _)| *k != key) || inner.live.has_overrides() {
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
    let moment = inner.clock.tick(now, animates);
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
