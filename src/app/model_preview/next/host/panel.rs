//! The preview panel under wgpu. Owned by B-4.
//!
//! The GL preview's panel dispatches here when the host is installed
//! (`model_preview/panel/layout.rs`), before it starts a GL load job or
//! queues a GL viewport, so no GL callback is ever painted under wgpu.
//!
//! - A scenario tab loads its level on a worker (`level::load`) and draws it
//!   in the route A viewport with the debug frame: a card over the view
//!   picks the zone set or BSP, the colouring (flat per part, lightmap-UV
//!   checker, cluster) and whether every cluster draws or only those the
//!   portal walk reaches; a click names the cluster, instance and part
//!   under it. While the level loads, or when it could not, the view shows
//!   the synthetic scene under a note.
//! - Time: the view runs the level on its own clock (`LevelClock`, ticked by
//!   egui's frame time while Animate is on) and hands each frame its moment,
//!   so water, skies, wind, scrolling textures, patchy fog and particles
//!   move. It asks for the next frame only while it is drawn, its level
//!   animates in the colouring shown and Animate is on (at the display's rate
//!   while the window has focus, ten a second without), so a hidden panel, a
//!   debug colouring or a paused clock repaints nothing.
//! - Layers (`super::layers`): a menu beside the colouring hides each layer
//!   the loaded level's game has (sky, structure, objects, fog, weather…),
//!   instantly and without rebuilding the level; the choice is the tab's,
//!   kept across zone-set changes, every layer shown by default.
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
use super::layers::{AvailableLayers, LevelLayers, available_layers, draw_layers_menu, layered_frame, visible_level_layered};
use super::state::{host, with_tab_state};
use super::viewport::{add_level_callback, click_ndc, draw_viewport, fly_from_input, level_response, size_px};
use crate::app::model_preview::next::level::debug_frame::{
    DebugColour, LevelClock, VisibleLevel, advance_level, camera_ray, level_animates,
};
use crate::app::model_preview::next::camera::FreeCamera;
use crate::app::model_preview::next::level::load::{LevelJob, LevelRequest, LoadedLevel, load_level_job};
use crate::app::model_preview::next::level::picking::{Picked, pick};
use crate::app::model_preview::next::level::scene_build::{InstanceOrigin, LevelScene};
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

/// The least height the panel takes, as the GL preview's.
const MIN_PANEL_HEIGHT: f32 = 360.0;
/// How long a newly shown level keeps repainting while its pipelines build.
const PIPELINE_SETTLE_SECONDS: f64 = 4.0;
/// The height of the card over the level view.
const CARD_HEIGHT: f32 = 28.0;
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
/// the layers.
#[derive(Debug, Clone, Copy, PartialEq)]
struct VisibleKey {
    level: u64,
    camera: FreeCamera,
    size: [u32; 2],
    all_clusters: bool,
    layers: LevelLayers,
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
    visible: Option<(VisibleKey, Arc<VisibleLevel>)>,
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
    available: Option<(u64, AvailableLayers)>,
}

/// [`LevelViewInner`] shared, for egui memory.
#[derive(Clone, Default)]
pub struct LevelView(pub Arc<Mutex<LevelViewInner>>);

impl LevelViewInner {
    fn start(&mut self, ctx: &egui::Context, request: LevelRequest) {
        self.started = true;
        self.job = Some(load_level_job(ctx, request));
    }

    /// Take a finished load: a new level resets the camera and the pick.
    fn poll(&mut self) {
        let Some(result) = self.job.as_ref().and_then(LevelJob::poll) else { return };
        self.job = None;
        match result {
            Ok(loaded) => {
                self.loaded = Some(loaded);
                self.error = None;
                self.picked = None;
                self.visible = None;
                self.cluster_state = CameraClusterState::default();
                self.clock = LevelClock::default();
            }
            Err(error) => self.error = Some(error),
        }
    }
}

/// Draw the preview panel for `tag` under wgpu.
pub fn draw_panel(ui: &mut egui::Ui, tag: &PanelTag<'_>) {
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
    let card = egui::Rect::from_min_size(page.min, egui::vec2(page.width(), CARD_HEIGHT));
    let view = egui::Rect::from_min_max(egui::pos2(page.min.x, card.max.y), page.max);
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
            Some(request) => inner.start(ui.ctx(), request),
            None => {
                inner.started = true;
                inner.error = Some(LOOSE_ONLY_NOTE.to_owned());
            }
        }
    }
    inner.poll();
    if let Some(selection) = draw_card(ui, card, &mut inner)
        && let Some(request) = request(selection)
    {
        inner.start(ui.ctx(), request);
    }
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
        return;
    };
    draw_level_view(ui, view, tag.key, &loaded, &mut inner);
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

/// The card over the view: the zone-set or BSP picker, the colouring, the
/// all-clusters toggle and the status. A new choice of zone set or BSP.
fn draw_card(ui: &mut egui::Ui, card: egui::Rect, inner: &mut LevelViewInner) -> Option<Option<BspSelection>> {
    let mut chosen = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(card.shrink2(egui::vec2(4.0, 2.0))), |ui| {
        ui.horizontal_centered(|ui| {
            if let Some(loaded) = inner.loaded.clone() {
                let level = &loaded.level;
                let current = inner.job.as_ref().map_or(loaded.selection, |job| job.selection);
                let mut picked = current;
                ValueComboBox::from_id_salt("next-level-selection")
                    .width(220.0)
                    .selected_text(selection_label(level, current))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut picked, None, selection_label(level, None));
                        for i in 0..level.scenario.zone_sets.len() {
                            let choice = Some(BspSelection::ZoneSet(i as u16));
                            ui.selectable_value(&mut picked, choice, selection_label(level, choice));
                        }
                        for i in 0..level.scenario.bsps.len() {
                            let choice = Some(BspSelection::SingleBsp(i as u8));
                            ui.selectable_value(&mut picked, choice, selection_label(level, choice));
                        }
                    });
                if picked != current {
                    chosen = Some(picked);
                }
            }
            let mut colour = inner.colour;
            ValueComboBox::from_id_salt("next-level-colour")
                .width(170.0)
                .selected_text(colour.label())
                .show_ui(ui, |ui| {
                    for choice in DebugColour::ALL {
                        ui.selectable_value(&mut colour, choice, choice.label());
                    }
                });
            inner.colour = colour;
            if let (Some(loaded), Some((id, available))) = (&inner.loaded, inner.available)
                && loaded.id == id
            {
                draw_layers_menu(ui, &mut inner.layers, available);
            }
            ui.baboon_checkbox(&mut inner.all_clusters, "All clusters");
            let mut animate = !inner.paused;
            ui.baboon_checkbox(&mut animate, "Animate");
            inner.paused = !animate;
            let status = status_text(inner);
            ui.label(egui::RichText::new(status).weak());
        });
    });
    chosen
}

fn status_text(inner: &LevelViewInner) -> String {
    let mut text = String::new();
    if inner.job.is_some() {
        text.push_str("Loading… ");
    }
    let Some(loaded) = &inner.loaded else { return text };
    let total: usize = loaded.scene.cluster_counts.iter().map(|&(_, n)| usize::from(n)).sum();
    if let Some((_, visible)) = &inner.visible {
        use std::fmt::Write as _;
        let _ = write!(text, "{}/{} clusters · {} instances", visible.clusters.len(), total, visible.visible.instances.len());
        if let Some(start) = visible.start {
            let _ = write!(text, " · camera in {}:{}", start.bsp, start.cluster);
        }
        if visible.overflowed {
            text.push_str(" · walk overflowed");
        }
    }
    {
        use std::fmt::Write as _;
        let _ = write!(text, " · loaded in {} ms", loaded.elapsed.as_millis());
        if !loaded.level.warnings.is_empty() {
            let _ = write!(text, " · {} load warnings", loaded.level.warnings.len());
        }
    }
    text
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

fn draw_level_view(ui: &mut egui::Ui, rect: egui::Rect, key: &str, loaded: &Arc<LoadedLevel>, inner: &mut LevelViewInner) {
    let response = level_response(ui, rect, key);
    let size = size_px(ui, rect);
    let mut camera = match inner.camera {
        Some((id, camera)) if id == loaded.id => camera,
        _ => loaded.start_camera(),
    };
    fly_from_input(ui, &response, &mut camera);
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
    inner.camera = Some((loaded.id, camera));
    let key = VisibleKey { level: loaded.id, camera, size, all_clusters: inner.all_clusters, layers: inner.layers };
    if inner.visible.as_ref().is_none_or(|(k, _)| *k != key) {
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, inner.all_clusters, &mut inner.cluster_state, inner.layers);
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
    let level = LevelFrame { frame: layered_frame(&loaded.scene, inner.colour, inner.layers), scene: Arc::clone(&loaded.scene), visible: visible.visible.clone(), camera, time: moment.time };
    add_level_callback(ui, rect, response.id.value(), level);
    if let Some(ndc) = click_ndc(&response, rect) {
        let (origin, direction) = camera_ray(&camera, size, ndc);
        inner.picked = pick(&loaded.scene, &visible.instance_indices(), origin, direction);
    }
    let painter = ui.painter_at(rect);
    let weak = ui.visuals().weak_text_color();
    if visible.start.is_none()
        && !inner.all_clusters
        && matches!(loaded.level.scenario.family, LevelFamily::Halo1 | LevelFamily::Halo2)
    {
        centre_note(
            ui,
            rect,
            "The camera has not been in a cluster: Halo CE and Halo 2 draw nothing until it is (or tick All clusters).",
            weak,
        );
    }
    let line = match &inner.picked {
        Some(picked) => describe_pick(&loaded.level, &loaded.scene, picked),
        None => "Drag to look, W/A/S/D/Q/E to move, the wheel for speed; click to name what is there.".to_owned(),
    };
    painter.text(
        rect.left_bottom() + egui::vec2(6.0, -6.0),
        egui::Align2::LEFT_BOTTOM,
        line,
        egui::FontId::proportional(12.0),
        ui.visuals().strong_text_color(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
