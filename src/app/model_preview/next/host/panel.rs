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
use blam_sim::scenario::scenario_constants::LevelFamily;
use eframe::egui;

use super::egui::LevelFrame;
use super::layers::{AvailableLayers, LevelLayers, available_layers, layered_frame, visible_level_layered};
use super::sidebar::{self, CardCx, LogLevel, PanelRequests, SidebarState};
use super::state::{host, with_tab_state};
use super::toolbar::{TOOLBAR_HEIGHT, ToolMode, draw_toolbar};
use super::input::{Focus, HistoryStep, Intent, Platform, Probe};
use super::readouts::{StripValues, draw_status_strip as draw_readouts};
use super::viewport::{LevelInput, add_level_callback, draw_viewport, level_input, level_response, size_px, view_rect};
use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
use crate::app::model_preview::next::editor::selection::{EditorTabState, ScreenRect, Selection, box_select};
use crate::app::model_preview::next::editor::subjects::ObjectType;
use crate::app::model_preview::next::editor::{band_candidates, selection_overlay};
use crate::app::model_preview::next::level::picking::pick_subject;
use crate::app::model_preview::next::level::debug_frame::{
    DebugColour, LevelClock, VisibleLevel, advance_level, camera_ray, level_animates,
};
use crate::app::model_preview::next::camera::FreeCamera;
use crate::app::model_preview::next::level::load::{LevelJob, LevelRequest, LoadedLevel};
use crate::app::model_preview::next::level::picking::{Picked, pick};
use crate::app::model_preview::next::level::scene_build::{InstanceOrigin, LevelScene};
use crate::app::editor::FieldEditContext;

/// The least height the panel takes, as the GL preview's.
const MIN_PANEL_HEIGHT: f32 = 360.0;
/// How long a newly shown level keeps repainting while its pipelines build.
const PIPELINE_SETTLE_SECONDS: f64 = 4.0;
/// The height of the status strip under the level view.
pub const STATUS_STRIP_HEIGHT: f32 = 22.0;
/// How often an animating level repaints while the window has no focus.
const UNFOCUSED_REPAINT: std::time::Duration = std::time::Duration::from_millis(100);

/// What a tab not yet on the new renderer shows.
pub const NOT_YET_NOTE: &str = "This tag is not on the new renderer yet.";
/// The caption over the synthetic scene while a level loads.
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
    pub camera: FreeCamera,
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
    pub camera: Option<(u64, FreeCamera)>,
    pub cluster_state: CameraClusterState,
    /// The walk of the last frame drawn, and what it was walked for.
    pub visible: Option<(VisibleKey, Arc<VisibleLevel>)>,
    pub picked: Option<Picked>,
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
}

/// [`LevelViewInner`] shared, for egui memory.
#[derive(Clone, Default)]
pub struct LevelView(pub Arc<Mutex<LevelViewInner>>);

impl LevelViewInner {
    fn start(&mut self, ctx: &egui::Context, request: LevelRequest, creation: blam_sim::objects::object_placement::CreationOptions) {
        self.started = true;
        self.job = Some(crate::app::model_preview::next::level::load::load_level_job_with(ctx, request, creation));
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

/// Draw the preview panel for `tag` under wgpu, with the tab's field-edit
/// context for the cards that read or queue edits (`None` where there is
/// none, as in a headless shot).
pub fn draw_panel(ui: &mut egui::Ui, tag: &PanelTag<'_>, edit: Option<&mut FieldEditContext<'_>>) {
    let size = egui::vec2(ui.available_width().max(1.0), ui.available_height().max(MIN_PANEL_HEIGHT));
    let (page, _) = ui.allocate_exact_size(size, egui::Sense::hover());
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
    let request = |selection: Option<BspSelection>| -> Option<LevelRequest> {
        Some(LevelRequest {
            tags_root: tag.tags_root?.to_path_buf(),
            game: tag.game?,
            definitions_root: tag.definitions_root?.to_path_buf(),
            scenario: scenario_path(tag.display_path),
            document: Some(tag.tag.clone()),
            selection,
        })
    };
    if !inner.started {
        match request(None) {
            Some(request) => inner.start(ui.ctx(), request, crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key)),
            None => {
                inner.started = true;
                inner.error = Some(LOOSE_ONLY_NOTE.to_owned());
                sidebar::log::push(ui.ctx(), tag.key, LogLevel::Error, LOOSE_ONLY_NOTE);
            }
        }
    }
    if let Some(finished) = inner.poll() {
        log_load(ui.ctx(), tag.key, &finished);
    }
    // The structure overlays' kit reads (P2-C): CE/H2 palettes and
    // pathfinding, each once per level, only when due.
    if let Some(loaded) = inner.loaded.clone() {
        crate::app::model_preview::next::overlay::structure::prime(ui.ctx(), tag.key, &loaded, || {
            let provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(tag.tags_root?, tag.game?, tag.definitions_root?)
                .with_document("scenario", &scenario_path(tag.display_path), tag.tag.clone());
            Some(Box::new(provider) as Box<dyn blam_sim::tag_files::TagProvider>)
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
            edit,
            revealed: false,
            in_flyout: false,
            requests: &mut requests,
        };
        draw_toolbar(ui, rects.toolbar, sidebar::REGISTRY, &mut cx);
        sidebar::draw_sidebar(ui, &rects.sidebar, sidebar::REGISTRY, &mut cx);
    }
    sidebar::ai_objectives::draw_window(ui.ctx(), tag.key, tag.tag, tag.game);
    if let Some(selection) = requests.selection
        && let Some(request) = request(selection)
    {
        inner.start(ui.ctx(), request, crate::app::model_preview::next::overlay::creation_options(ui.ctx(), tag.key));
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
        draw_viewport(ui, view, tag.key);
        let (text, colour) = match &inner.error {
            Some(error) => (format!("The level did not load: {error}"), ui.visuals().error_fg_color),
            None => (LOADING_NOTE.to_owned(), ui.visuals().strong_text_color()),
        };
        centre_note(ui, view, &text, colour);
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
    let values = StripValues { game, camera: &camera, size, camera_bsp: bsp.as_deref(), selected: Some(selected), note: note.as_deref() };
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
pub fn describe_pick(level: &Level, scene: &LevelScene, picked: &Picked) -> String {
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

fn draw_level_view(ui: &mut egui::Ui, rect: egui::Rect, key: &str, game: Option<GameId>, document: &TagFile, loaded: &Arc<LoadedLevel>, inner: &mut LevelViewInner) {
    // Lock aspect ratio (C5, View menu): the view keeps 16:9 inside its rect.
    let rect = view_rect(ui.ctx(), key, rect);
    let response = level_response(ui, rect, key);
    let size = size_px(ui, rect);
    let mut camera = match inner.camera {
        Some((id, camera)) if id == loaded.id => camera,
        _ => loaded.start_camera(),
    };
    // The editor's placement index, built once per level (P1-C).
    if inner.placement_index.as_ref().is_none_or(|(id, _)| *id != loaded.id) {
        inner.placement_index = Some((loaded.id, Arc::new(PlacementIndex::build(&loaded.level, &loaded.scene))));
    }
    let Some(index) = inner.placement_index.as_ref().map(|(_, index)| Arc::clone(index)) else { return };
    let scene = &loaded.scene.scene;
    let editor = with_tab_state::<EditorTabState, _>(ui.ctx(), key, |editor| editor.clone());
    // The overlays (P2), built before the input so their markers are click and band candidates.
    let markers_frame = crate::app::model_preview::next::overlay::frame_overlay(ui.ctx(), key, Some(document), loaded, &index, &editor, &camera.view(size));
    let markers = markers_frame.out.markers.as_slice();
    let focus = Focus::of_boxes(editor.selection.iter().filter_map(|subject| crate::app::model_preview::next::editor::subject_box(&index, scene, markers, subject)));
    // A ray from the pointer hits what the last walk drew; the instance
    // list is made only when a ray is cast (a click, a pointer move).
    let walked = inner.visible.as_ref().map(|(_, visible)| Arc::clone(visible));
    let drawn = |walked: &Option<Arc<VisibleLevel>>| walked.as_ref().map(|visible| visible.instance_indices()).unwrap_or_default();
    let mut probe = |origin: [f32; 3], direction: [f32; 3]| {
        let hit = pick_subject(&loaded.scene, &drawn(&walked), &index, markers, origin, direction);
        let point = hit.point()?;
        let object = hit.subject().and_then(|subject| index.world_box(scene, &subject)).map(|b| b.center());
        Some(Probe { point, object })
    };
    let mut input = LevelInput {
        tab_key: key,
        game,
        level: loaded.id,
        platform: Platform::current(),
        space_claim: None,
        focus,
        probe: &mut probe,
        menu_items: None,
    };
    let output = level_input(ui, &response, rect, &mut camera, &mut input);
    // What the input asks of the selection (P1-C's model, through its history).
    let view = camera.view(size);
    for intent in output.intents {
        match intent {
            Intent::Select { ndc, op, .. } => {
                let (origin, direction) = camera_ray(&camera, size, ndc);
                let indices = drawn(&walked);
                inner.picked = pick(&loaded.scene, &indices, origin, direction);
                let hit = pick_subject(&loaded.scene, &indices, &index, markers, origin, direction).subject();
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
                let point = pick_subject(&loaded.scene, &drawn(&walked), &index, markers, origin, direction).point();
                crate::app::model_preview::next::overlay::ruler::click(ui.ctx(), key, loaded.id, point);
            }
            // A band in flight draws itself; the tool and create intents are P3's.
            _ => {}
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
    let frame_overlay = crate::app::model_preview::next::overlay::frame_overlay(ui.ctx(), key, Some(document), loaded, &index, &editor, &camera.view(size));
    let overlay = Arc::new(crate::app::model_preview::next::overlay::compose(
        &frame_overlay,
        &selection_overlay(&index, scene, &editor.selection, editor.hover, &frame_overlay.out.markers, false),
    ));
    // The placement types the hierarchy hides (P1-D): a toggle re-walks.
    let hidden = super::sidebar::hierarchy::hidden_types(ui.ctx(), key, loaded.level.scenario.game);
    inner.camera = Some((loaded.id, camera));
    let tab_key = key;
    let key = VisibleKey { level: loaded.id, camera, size, all_clusters: inner.all_clusters, layers: inner.layers, hidden };
    if inner.visible.as_ref().is_none_or(|(k, _)| *k != key) {
        let mut visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, inner.all_clusters, &mut inner.cluster_state, inner.layers);
        super::sidebar::hierarchy::retain_shown(&mut visible.visible, &key.hidden, |i| index.subject_of_instance(&loaded.scene, i));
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
    let level = LevelFrame { frame, scene: Arc::clone(&loaded.scene), visible: drawn_set, camera, time: moment.time, overlay, scene_override };
    add_level_callback(ui, rect, response.id.value(), level);
    crate::app::model_preview::next::overlay::labels::draw_labels(ui, rect, &camera.view(size), &frame_overlay);
    let weak = ui.visuals().weak_text_color();
    if visible.start.is_none()
        && !inner.all_clusters
        && matches!(loaded.level.scenario.family, LevelFamily::Halo1 | LevelFamily::Halo2)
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
