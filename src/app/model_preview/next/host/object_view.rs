//! The object view under wgpu (SW-1): the GL preview's viewport, its model
//! drawn by the new renderer in place of the GL paint callback.
//!
//! The panel, its cards, the camera, the animation player, pose mode and the
//! overlays (markers, armature and gizmo, bounds, error geometry, inspect)
//! are the GL preview's own: they draw with egui's painter over whatever the
//! viewport's callback painted, so they work over this one unchanged. Only
//! the picture changes: `viewport/mod.rs` asks [`draw_object_view`] for it.
//!
//! - **The draws** ([`ObjectDraw`]): the game's object frame or SW-2's
//!   plain look, then SW-2's overlays (`object_draws::build_object_draws`),
//!   built on a worker from the frame the GL preview would paint
//!   (`ModelGpuFrame`), and built again only when what the builders read
//!   changes (`object_draws::scene_key`). While a build runs the last draws
//!   of the same model keep drawing; with none, the viewport shows the
//!   loading rings.
//! - **Every frame**: each draw bakes the frame (its camera, the pose the
//!   animation player or pose mode put in `frame.bones`, functions, time) at
//!   the view's size, then the paint callback ([`ObjectCallback`]) runs the
//!   draws in order into the view's own targets (`ViewportResources`) and
//!   blits the LDR into egui's pass, as the level view does (route A). The
//!   pose is skinned on the GPU from those CPU-made node matrices: nothing is
//!   uploaded again when it moves.
//! - **Passes inside a frame** ([`FramePass`], FL-CORE): a draw may ask
//!   for passes encoded between two of its frame's stages
//!   ([`ObjectDraw::frame_passes`]: the flare resolve, after the stages that
//!   leave the depth final). Its frame then runs in segments, each with the
//!   frame's targets, so its own targets keep what the segment before drew.
//!   What the encoder holds is submitted after each segment and each draw:
//!   every `run_frame` writes the uniform ring and records from offset 0.
//! - **What went wrong** ([`ObjectViewReport`]): the build's error and notes,
//!   and the last frame's `FrameStats` (failed pipelines, errors) and any
//!   validation error, which the viewport shows where the GL preview showed
//!   `model_gl_failure`.


use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use eframe::egui_wgpu;
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use blam_render::render::views::render_object_view::{FrameReport, ObjectDraw, ObjectFrame, SnapshotHook, frame_problems};
use blam_render::render::views::render_view::ViewportResources;
use blam_render::render::views::render_object_view_draws::ObjectSceneKey;
use blam_render::render::views::render_object_view_draws::build_object_draws;
use blam_render::render::views::render_object_view_draws::rebuilds_every_frame;
use blam_render::render::views::render_object_view_draws::scene_key;
use crate::app::model_preview::next::host::viewport::size_px;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::render::render_view::View;
use blam_render::render::render::FrameStats;
use blam_render::cache::ResourceCaches;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::SceneTargets;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::TargetRef;
use blam_render::render::run_frame;
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// A loose kit the panel's tab reads from, for the games whose object frames
/// read render methods from the kit.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct PreviewSource {
    pub tags_root: PathBuf,
    pub game: Option<GameId>,
    pub definitions_root: PathBuf,
}

impl PreviewSource {
    pub(in crate::app::model_preview) fn source(&self) -> TagSource {
        TagSource::LooseFolder { root: self.tags_root.clone(), game: self.game, definitions_root: self.definitions_root.clone() }
    }
}

fn source_id(source_key: &str) -> egui::Id {
    egui::Id::unique(("sw1-object-view-source", source_key))
}

/// Say where the tab `source_key` (a `ModelPreviewData::source_key`, the
/// tag's key) reads its kit from. The panel says it every frame it draws.
pub(in crate::app::model_preview) fn set_preview_source(ctx: &egui::Context, source_key: &str, source: PreviewSource) {
    let id = source_id(source_key);
    ctx.data_mut(|data| {
        if data.get_temp::<PreviewSource>(id).as_ref() != Some(&source) {
            data.insert_temp(id, source);
        }
    });
}

/// Where the tab `source_key` reads its kit from, if the panel said.
pub(in crate::app::model_preview) fn preview_source(ctx: &egui::Context, source_key: &str) -> Option<PreviewSource> {
    ctx.data(|data| data.get_temp::<PreviewSource>(source_id(source_key)))
}

/// What the object view is asked to draw beside the frame.
pub(in crate::app::model_preview) struct ObjectViewInput {
    /// The view: one per viewport on screen (its response's id), so one tag
    /// in two tiles keeps two sets of targets and bakes.
    pub view: egui::Id,
    /// The tab's kit, if it is a loose one.
    pub source: Option<TagSource>,
    /// Run before the view draws (SW-2's snapshot), if any.
    pub snapshot: Option<SnapshotHook>,
    /// The token of the state drawing it (`state::GpuOwner`): the view's
    /// state and what only it took from the shared caches go when that
    /// state is dropped. `None`: kept (a harness).
    pub owner: Option<u64>,
}

/// How the view stands, for the viewport and the tests.
#[derive(Debug, Clone, Default)]
pub(in crate::app::model_preview) struct ObjectViewReport {
    /// The last frame drawn, over all its draws.
    pub stats: Option<FrameStats>,
    /// A validation error drawing; the draws that met it draw no more.
    pub failure: Option<String>,
    /// Pipelines still being built after the last frame.
    pub pipelines_pending: usize,
    /// Why the draws did not build, if the last build failed.
    pub build_error: Option<String>,
    /// What the built draws left out.
    pub notes: Vec<String>,
    /// A build is running.
    pub building: bool,
    /// Draws were queued this frame.
    pub drawing: bool,
    /// The view's picture is shown (POP-IN): its last frame left nothing out.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub shown: bool,
}

impl ObjectViewReport {
    /// What the viewport says went wrong, if anything: a validation error,
    /// a build that failed with nothing to draw, failed pipelines or the
    /// executor's errors.
    pub(in crate::app::model_preview) fn failure_text(&self) -> Option<String> {
        if let Some(failure) = &self.failure {
            return Some(failure.clone());
        }
        if !self.drawing
            && let Some(error) = &self.build_error
        {
            return Some(error.clone());
        }
        frame_problems(self.stats.as_ref()?)
    }

    /// Whether the picture may still change by itself: a build running,
    /// pipelines being built, draws that waited on one.
    pub(in crate::app::model_preview) fn settling(&self) -> bool {
        self.building || self.pipelines_pending > 0 || self.stats.as_ref().is_some_and(|stats| stats.draws_waiting > 0)
    }
}


static NEXT_DRAWS_ID: AtomicU64 = AtomicU64::new(1);

/// `frame`'s draws built for `key` over `previous`.
fn build(source: Option<&TagSource>, frame: &ModelGpuFrame, previous: &[Arc<dyn ObjectDraw>], key: ObjectSceneKey) -> Result<Built, String> {
    let (draws, notes) = build_object_draws(source, frame, previous)?;
    Ok(Built {
        id: NEXT_DRAWS_ID.fetch_add(1, Ordering::Relaxed),
        key,
        model: [frame.geometry_id, frame.mesh_id, frame.textures_id],
        draws: Arc::from(draws),
        notes,
    })
}

/// Draws built for one key.
struct Built {
    /// Told apart in the view's resources, which register each once.
    id: u64,
    key: ObjectSceneKey,
    /// The model they were built from: its geometry, vertices and materials.
    model: [u64; 3],
    draws: Arc<[Arc<dyn ObjectDraw>]>,
    notes: Vec<String>,
}

impl Built {
    fn draws_model_of(&self, frame: &ModelGpuFrame) -> bool {
        self.model == [frame.geometry_id, frame.mesh_id, frame.textures_id]
    }
}

type BuildResult = Result<Built, String>;

/// A build on a worker, and the key it builds.
struct BuildJob {
    key: ObjectSceneKey,
    rx: Receiver<BuildResult>,
}

/// One view's draws, their build and what its frames reported.
#[derive(Default)]
struct ObjectViewInner {
    built: Option<Built>,
    job: Option<BuildJob>,
    build_error: Option<String>,
    /// The key whose build failed, not tried again until the key moves.
    failed_key: Option<ObjectSceneKey>,
    report: Arc<Mutex<FrameReport>>,
    drawing: bool,
    /// The draws whose bake panicked: they draw no more, and the report
    /// keeps why (as the GL preview's `model_gl_failure` did).
    panicked: Option<u64>,
}

/// [`ObjectViewInner`] shared, for egui memory.
#[derive(Clone, Default)]
struct ObjectViewState(Arc<Mutex<ObjectViewInner>>);

fn view_state(ctx: &egui::Context, view: egui::Id) -> ObjectViewState {
    let id = view.with("sw1-object-view");
    ctx.data_mut(|data| data.get_temp_mut_or_default::<ObjectViewState>(id).clone())
}

impl ObjectViewInner {
    /// Take a finished build.
    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the object's scene build ended without a result".to_owned()),
        };
        let key = self.job.take().map(|job| job.key);
        match result {
            Ok(built) => {
                self.built = Some(built);
                self.build_error = None;
                self.failed_key = None;
            }
            Err(why) => {
                self.build_error = Some(why);
                self.failed_key = key;
            }
        }
    }

    /// Build `frame`'s draws for `key` on a worker.
    fn start(&mut self, ctx: &egui::Context, key: ObjectSceneKey, frame: &ModelGpuFrame, source: Option<TagSource>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let frame = frame.clone();
        let built_key = key.clone();
        let previous = self.previous_draws(&frame);
        crate::app::shell::worker::spawn_worker(
            &tx,
            ctx,
            move || build(source.as_ref(), &frame, &previous, built_key),
            |panic| Err(format!("building the object's scene panicked: {panic}")),
        );
        self.job = Some(BuildJob { key, rx });
    }

    /// The built draws, when they are of `frame`'s model: what a new build
    /// carries simulations over from.
    fn previous_draws(&self, frame: &ModelGpuFrame) -> Arc<[Arc<dyn ObjectDraw>]> {
        self.built.as_ref().filter(|built| built.draws_model_of(frame)).map_or_else(|| Arc::from(Vec::new()), |built| Arc::clone(&built.draws))
    }

    /// Build `frame`'s draws for `key` now, on this thread: a scene built
    /// every frame (it reads no tag, and a worker would lag a frame behind).
    fn build_now(&mut self, key: ObjectSceneKey, frame: &ModelGpuFrame, source: Option<&TagSource>) {
        let previous = self.previous_draws(frame);
        match build(source, frame, &previous, key.clone()) {
            Ok(built) => {
                self.built = Some(built);
                self.build_error = None;
                self.failed_key = None;
            }
            Err(why) => {
                self.build_error = Some(why);
                self.failed_key = Some(key);
            }
        }
    }

    fn report(&self) -> ObjectViewReport {
        let frame = self.report.lock().unwrap_or_else(PoisonError::into_inner);
        ObjectViewReport {
            stats: frame.stats.clone(),
            failure: frame.failure.clone(),
            pipelines_pending: frame.pipelines_pending,
            build_error: self.build_error.clone(),
            notes: self.built.as_ref().map(|built| built.notes.clone()).unwrap_or_default(),
            building: self.job.is_some(),
            drawing: self.drawing,
            shown: frame.shown,
        }
    }
}

/// How often a settling view repaints.
const SETTLE_REPAINT: std::time::Duration = std::time::Duration::from_millis(100);

/// Paint `frame` into `rect` through the new renderer as view `input.view`
/// (see the module doc). How the view stands.
pub(in crate::app::model_preview) fn draw_object_view(ui: &egui::Ui, rect: egui::Rect, frame: &Arc<ModelGpuFrame>, input: ObjectViewInput) -> ObjectViewReport {
    let ctx = ui.ctx().clone();
    ctx.data_mut(|data| data.insert_temp(last_view_id(), input.view));
    let state = view_state(&ctx, input.view);
    if let Some(owner) = input.owner {
        crate::app::model_preview::next::host::state::note_object_slot::<ObjectViewState>(&ctx, owner, input.view.with("sw1-object-view"));
    }
    let mut inner = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    let key = scene_key(frame, input.source.is_some());
    inner.poll();
    let stale = inner.built.as_ref().is_none_or(|built| built.key != key);
    if stale && inner.job.is_none() && inner.failed_key.as_ref() != Some(&key) {
        let same_model = inner.built.as_ref().is_some_and(|built| built.draws_model_of(frame));
        if same_model && rebuilds_every_frame(frame) {
            inner.build_now(key, frame, input.source.as_ref());
        } else {
            inner.start(&ctx, key, frame, input.source);
        }
    }
    let size = size_px(ui, rect);
    let drawable = inner.built.as_ref().filter(|built| built.draws_model_of(frame)).map(|built| (built.id, Arc::clone(&built.draws)));
    let drawable = drawable.filter(|(draws_id, _)| inner.panicked != Some(*draws_id));
    inner.drawing = drawable.is_some();
    if let Some((draws_id, draws)) = drawable {
        if let Err(failure) = bake_draws(&draws, frame, size) {
            *inner.report.lock().unwrap_or_else(PoisonError::into_inner) = FrameReport { failure: Some(failure), ..FrameReport::default() };
            inner.panicked = Some(draws_id);
            inner.drawing = false;
            let report = inner.report();
            keep_model_notes(&ctx, frame.geometry_id, &report);
            return report;
        }
        // Until a frame of the model leaves nothing out, its loading card,
        // under the view (POP-IN): the callback shows nothing till then.
        let (shown, shaders) = {
            let report = inner.report.lock().unwrap_or_else(PoisonError::into_inner);
            (report.shown, report.shaders)
        };
        if !shown {
            let progress = blam_render::render::views::render_view_present::LoadingProgress { predicted_tags: None, shaders: Some(shaders) };
            crate::app::model_preview::next::host::present::draw_loading_card(ui, rect, crate::app::model_preview::next::host::present::BUILDING_NOTE, &progress);
            ctx.request_repaint_after(SETTLE_REPAINT);
        }
        let call = ObjectCallback {
            view: input.view.value(),
            owner: input.owner,
            size_px: size,
            frame_nr: ctx.cumulative_frame_nr(),
            object: ObjectFrame {
                draws,
                draws_id,
                frame: Arc::clone(frame),
                view: View::of_orbit(&frame.camera, size),
                report: Arc::clone(&inner.report),
                snapshot: input.snapshot,
            },
        };
        ui.painter_at(rect).add(egui_wgpu::Callback::new_paint_callback(rect, call));
    }
    let report = inner.report();
    if report.settling() {
        ctx.request_repaint_after(SETTLE_REPAINT);
    }
    keep_model_notes(&ctx, frame.geometry_id, &report);
    report
}

/// Each of `draws` baked for `frame` at `size`; a bake that panics is
/// caught and said, as the GL preview's paint caught one (a panic here, on
/// the UI thread, would take the app down).
pub(in crate::app::model_preview) fn bake_draws(draws: &[Arc<dyn ObjectDraw>], frame: &ModelGpuFrame, size: [u32; 2]) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for draw in draws {
            draw.bake(frame, size);
        }
    }))
    .map_err(|panic| format!("drawing this panicked: {}", crate::app::shell::worker::panic_detail(panic.as_ref())))
}

fn model_notes_id(geometry_id: u64) -> egui::Id {
    egui::Id::unique(("sw1-object-view-notes", geometry_id))
}

/// Keep what the view of the model of load `geometry_id` left out (its
/// draws' notes, "drawn plainly" among them, and a build that failed) for
/// the panel's footer, which holds the data and not the view.
fn keep_model_notes(ctx: &egui::Context, geometry_id: u64, report: &ObjectViewReport) {
    let mut notes = report.notes.clone();
    if let Some(error) = &report.build_error {
        notes.push(format!("the object's draws did not build: {error}"));
    }
    let id = model_notes_id(geometry_id);
    ctx.data_mut(|data| {
        if data.get_temp::<Vec<String>>(id).as_ref() != Some(&notes) {
            data.insert_temp(id, notes);
        }
    });
}

/// What the object view last left out drawing the model of load
/// `geometry_id`, if anything: the footer's counterpart of the GL preview's
/// `renderer::model_gl_notes`.
pub(in crate::app::model_preview) fn model_view_notes(ctx: &egui::Context, geometry_id: u64) -> Option<Vec<String>> {
    ctx.data(|data| data.get_temp::<Vec<String>>(model_notes_id(geometry_id))).filter(|notes| !notes.is_empty())
}

fn last_view_id() -> egui::Id {
    egui::Id::unique("sw1-object-view-last")
}

/// The view drawn last, for a caller that does not hold the viewport's id
/// (the tests).
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn last_view(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp::<egui::Id>(last_view_id()))
}

/// Whether the view drawn last has settled: its draws built and drawn with
/// nothing waiting ([`ObjectViewReport::settling`]); true when none has
/// drawn. What the app's shots wait for.
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app) fn last_view_settled(ctx: &egui::Context) -> bool {
    last_view(ctx).and_then(|view| report(ctx, view)).is_none_or(|report| !report.settling())
}

/// How view `view` stood after its last frame, if it has drawn.
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn report(ctx: &egui::Context, view: egui::Id) -> Option<ObjectViewReport> {
    let id = view.with("sw1-object-view");
    let state = ctx.data(|data| data.get_temp::<ObjectViewState>(id))?;
    let inner = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    Some(inner.report())
}

/// The object view's paint callback (route A, as the level view's
/// `ViewCallback`): `prepare` draws into the view's targets, `paint` blits.
pub(in crate::app::model_preview) struct ObjectCallback {
    pub view: u64,
    /// The drawing state's token ([`ObjectViewInput::owner`]).
    pub owner: Option<u64>,
    pub size_px: [u32; 2],
    pub frame_nr: u64,
    pub object: ObjectFrame,
}

impl CallbackTrait for ObjectCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(resources) = callback_resources.get_mut::<ViewportResources>() {
            resources.prepare_object(&self.object, self.view, self.size_px, self.frame_nr, self.owner, egui_encoder);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, callback_resources: &CallbackResources) {
        if let Some(resources) = callback_resources.get::<ViewportResources>() {
            resources.paint(self.view, render_pass);
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::views::render_object_view::{FramePass, run_draws};
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    use blam_render::rasterizer::rasterizer_render_targets::SceneTargets;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_stages::TargetRef;


    /// The viewport's note: a validation error first; a failed build only
    /// while nothing draws; failed pipelines and errors; nothing for a clean
    /// frame.
    #[test]
    fn the_failure_note_reads_the_frame_stats() {
        let clean = ObjectViewReport { stats: Some(FrameStats { draws: 4, ..Default::default() }), drawing: true, ..Default::default() };
        assert_eq!(clean.failure_text(), None);
        let failed = ObjectViewReport { stats: Some(FrameStats { pipelines_failed: 2, errors: vec!["bad".to_owned()], ..Default::default() }), ..clean.clone() };
        assert!(failed.failure_text().is_some_and(|text| text.contains('2') && text.contains("bad")));
        let built_badly = ObjectViewReport { build_error: Some("no".to_owned()), drawing: false, stats: None, ..Default::default() };
        assert_eq!(built_badly.failure_text().as_deref(), Some("no"));
        let still_drawing = ObjectViewReport { build_error: Some("no".to_owned()), ..clean.clone() };
        assert_eq!(still_drawing.failure_text(), None, "the last draws still draw");
        let invalid = ObjectViewReport { failure: Some("validation".to_owned()), ..clean };
        assert_eq!(invalid.failure_text().as_deref(), Some("validation"));
    }


    /// A test draw: two depth clears (open, 0, then a wall, 0.5) and the
    /// flare resolve at `at`.
    struct ClearsAndResolve {
        scene: Scene,
        pass: Arc<blam_render::rasterizer::rasterizer_occlusion_queries::FlareResolvePass>,
        at: usize,
    }

    impl ObjectDraw for ClearsAndResolve {
        fn name(&self) -> &'static str {
            "clears and resolve"
        }
        fn scene(&self) -> &Scene {
            &self.scene
        }
        fn visible(&self) -> VisibleSet {
            VisibleSet::default()
        }
        fn register(&self, _cache: &mut ShaderCache) {}
        fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {}
        fn frame_desc(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            use blam_render::render::render_stages::ClearValues;
            use blam_render::render::render_stages::StageDesc;
            use blam_render::render::render_stages::StageKind;
            use blam_render::render::render_stages::TargetSet;
            let clear = |depth: f32| StageDesc {
                name: "clear depth",
                kind: StageKind::Clear,
                targets: TargetSet { depth: Some(TargetRef::Depth), ..Default::default() },
                clear: Some(ClearValues { color: None, depth: Some(depth), stencil: Some(0) }),
                ..Default::default()
            };
            FrameDesc {
                targets: vec![blam_render::rasterizer::rasterizer_occlusion_queries::result_target()],
                stages: vec![clear(0.0), clear(0.5)],
                shaders: Vec::new(),
            }
        }
        fn frame_passes(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
            vec![(self.at, Arc::clone(&self.pass) as Arc<dyn FramePass>)]
        }
        fn notes(&self) -> &[String] {
            &[]
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// GPU: the host encodes a draw's pass where it asks, against the depth
    /// the stages before it left. A flare patch at depth 0.25 resolved
    /// between the clears sees the open depth (share 1); the same pass
    /// asked for after the second clear sees the wall (share 0: the control
    /// that must disagree). Both count the patch's 256 samples, and the
    /// frame reports no error.
    #[test]
    fn a_pass_runs_between_the_stages_it_names() {
        use crate::app::model_preview::data::model_preview_data;
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::frame::build_frame;
        use blam_render::cache::cache_budget::Budget;
        use blam_render::rasterizer::rasterizer_occlusion_queries::FlarePatch;
        use blam_render::rasterizer::rasterizer_occlusion_queries::FlareResolvePass;
        use blam_render::rasterizer::rasterizer_occlusion_queries::MAX_FLARES;
        use blam_render::rasterizer::rasterizer_occlusion_queries::RESULT_FORMAT;
        use crate::app::model_preview::state::ModelPreviewState;
        let Some(gpu) = blam_render::harness::device::gpu_for("a_pass_runs_between_the_stages_it_names") else { return };
        let size = [64u32, 64];
        let targets = SceneTargets::new(gpu, size);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel::default(), Vec::new());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
        let frame = build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]);
        let view = View { size, ..View::default() };
        // Pixels 24..40 each way, at depth 0.25, w 1 (the direct convention).
        let at = |p: f32| p / 64.0 * 2.0 - 1.0;
        let corners = [[24.0f32, 24.0], [40.0, 24.0], [40.0, 40.0], [24.0, 40.0]].map(|[x, y]| [at(x), at(y), 0.25, 1.0]);
        for (place, want) in [(1usize, 1.0f32), (2, 0.0)] {
            let pass = Arc::new(FlareResolvePass::new(TargetRef::Frame(0), TargetRef::Depth));
            pass.set_patches(vec![FlarePatch { corners }]);
            let draw: Arc<dyn ObjectDraw> = Arc::new(ClearsAndResolve { scene: Scene::default(), pass, at: place });
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame pass test") });
            let stats = run_draws(gpu, &[draw], &frame, &view, &mut caches, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            assert!(stats.errors.is_empty(), "{:?}", stats.errors);
            let out = caches.meshes.frame.target_nth(gpu, RESULT_FORMAT, [MAX_FLARES, 1], 0);
            let bytes = blam_render::rasterizer::rasterizer_readback::read_back(gpu, &out.texture, wgpu::TextureAspect::All, 0, 0);
            let texel: [f32; 4] = std::array::from_fn(|k| f32::from_le_bytes([bytes[k * 4], bytes[k * 4 + 1], bytes[k * 4 + 2], bytes[k * 4 + 3]]));
            println!("frame pass at stage {place}: {texel:?}");
            assert_eq!((texel[0], texel[2]), (want, 256.0), "the pass at stage {place}");
        }
    }

    /// The source the panel gives is read back by the tab's key, and only
    /// by it.
    #[test]
    fn the_preview_source_is_kept_by_tab() {
        let ctx = egui::Context::default();
        let source = PreviewSource { tags_root: PathBuf::from("/kit/tags"), game: Some(GameId::Halo3), definitions_root: PathBuf::from("/defs") };
        set_preview_source(&ctx, "file:a.model", source.clone());
        assert_eq!(preview_source(&ctx, "file:a.model"), Some(source));
        assert_eq!(preview_source(&ctx, "file:b.model"), None);
    }

    /// The panel says the tab's kit where the viewport reads it: under the
    /// shown data's `source_key` (an object's is its render model's key),
    /// the loaded data's and a reload's held data's both, and not only under
    /// the tab's own key, which the viewport never reads (the control: the
    /// biped's key finds nothing). Outside a loose kit nothing is said.
    #[test]
    fn the_panel_says_the_source_under_the_key_the_viewport_reads() {
        use crate::app::model_preview::data::model_preview_data;
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::panel::layout::say_preview_source;
        use crate::app::model_preview::state::ModelPreviewState;
        use crate::app::model_preview::state::ReloadingPreview;
        let (tags, defs) = (PathBuf::from("/kit/tags"), PathBuf::from("/defs"));
        let render_model = "file:/kit/tags/objects/chief/chief.render_model";
        let biped = "file:/kit/tags/objects/chief/chief.biped";
        let data = |key: &str| model_preview_data(key.to_owned(), "objects\\chief\\chief".to_owned(), LoadedRenderModel::default(), Vec::new());

        let ctx = egui::Context::default();
        let mut state = ModelPreviewState { data: Some(Ok(data(render_model))), ..Default::default() };
        say_preview_source(&ctx, &state, None, Some(&defs), Some(GameId::Halo3));
        assert_eq!(preview_source(&ctx, render_model), None, "no loose kit, nothing said");
        say_preview_source(&ctx, &state, Some(&tags), Some(&defs), Some(GameId::Halo3));
        let said = PreviewSource { tags_root: tags.clone(), game: Some(GameId::Halo3), definitions_root: defs.clone() };
        assert_eq!(preview_source(&ctx, render_model), Some(said.clone()), "found where the viewport reads it");
        assert_eq!(preview_source(&ctx, biped), None, "the tab's own key is not what the viewport reads");

        let held = "file:/kit/tags/objects/chief/held.render_model";
        let animation = state.animation.display_copy();
        state.data = None;
        state.reloading = Some(ReloadingPreview { data: data(held), animation });
        say_preview_source(&ctx, &state, Some(&tags), Some(&defs), Some(GameId::Halo3));
        assert_eq!(preview_source(&ctx, held), Some(said), "a reload's held data is said too");
    }
}
