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

use super::egui::ViewportResources;
use super::object_draws::{ObjectSceneKey, build_object_draws, rebuilds_every_frame, scene_key};
use super::viewport::size_px;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::cache::ResourceCaches;
use crate::app::model_preview::next::cache::shaders::ShaderCache;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::scene::{Scene, VisibleSet};
use crate::app::model_preview::next::stages::{FrameDesc, FrameStats, run_frame};
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// One thing the object view draws: a scene, the frame it draws in, and
/// how its materials take each frame's values. A view draws its draws in
/// order into one set of targets: the first clears (every game frame and
/// the plain look do), the rest draw over what it left, against its depth.
pub(in crate::app::model_preview) trait ObjectDraw: Send + Sync {
    /// What it is, for notes ("Halo 3", "plain", "overlay").
    fn name(&self) -> &'static str;
    fn scene(&self) -> &Scene;
    fn visible(&self) -> VisibleSet;
    /// Its shader stages into the view's cache; called once per built draw,
    /// before its first frame.
    fn register(&self, cache: &mut ShaderCache);
    /// Its materials' values for `frame` drawn at `size` pixels; called on
    /// the UI thread every frame, before the paint callback is queued.
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]);
    /// The frame it draws in at `size` pixels (a bloom's surfaces are sized
    /// by it); a full-screen stage it names goes in the frame's `shaders`.
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc;
    /// What was left out, and why.
    fn notes(&self) -> &[String];
    /// Itself, for a builder that carries state over from the draw it
    /// replaces (Halo CE's simulations).
    fn as_any(&self) -> &dyn std::any::Any;
}

/// What a snapshot hook (SW-2's `host::snapshot::paint_snapshot`) is given,
/// inside the paint callback's `prepare` before the view draws: the device,
/// the view's caches and its draws, and the view's own frame and size. Draw
/// another frame of the same draws (the snapshot's black and white, a tile)
/// with [`draw_with_frame`]; the view's frame is baked again after the hook.
pub(in crate::app::model_preview) struct SnapshotCx<'a> {
    pub gpu: &'a Gpu,
    pub caches: &'a mut ResourceCaches,
    pub draws: &'a [Arc<dyn ObjectDraw>],
    pub frame: &'a ModelGpuFrame,
    pub size: [u32; 2],
}

/// A hook run before the view draws (the snapshot), inside `prepare`.
pub(in crate::app::model_preview) type SnapshotHook = Arc<dyn Fn(&mut SnapshotCx<'_>) + Send + Sync>;

/// `draws` drawn for `frame` into `targets` on `encoder`: each baked for
/// `frame` at the targets' size, then run in order, from `frame`'s camera.
/// What the snapshot draws each of its pictures with; the stats over every
/// draw.
pub(in crate::app::model_preview) fn draw_with_frame(
    gpu: &Gpu,
    draws: &[Arc<dyn ObjectDraw>],
    frame: &ModelGpuFrame,
    caches: &mut ResourceCaches,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
) -> FrameStats {
    for draw in draws {
        draw.bake(frame, targets.size);
    }
    let view = View::from_model_camera(&frame.camera, targets.size);
    run_draws(gpu, draws, frame, &view, caches, encoder, targets)
}

/// `draws` run in order into `targets` from `view`, as baked.
fn run_draws(
    gpu: &Gpu,
    draws: &[Arc<dyn ObjectDraw>],
    frame: &ModelGpuFrame,
    view: &View,
    caches: &mut ResourceCaches,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
) -> FrameStats {
    let mut total = FrameStats::default();
    for draw in draws {
        let desc = draw.frame_desc(frame, targets.size);
        let stats = run_frame(gpu, &desc, draw.scene(), &draw.visible(), caches, view, encoder, targets);
        add_stats(&mut total, stats);
    }
    total
}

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
    egui::Id::new(("sw1-object-view-source", source_key))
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
        let stats = self.stats.as_ref()?;
        (stats.pipelines_failed > 0 || !stats.errors.is_empty())
            .then(|| format!("{} pipelines failed; {}", stats.pipelines_failed, stats.errors.join("; ")))
    }

    /// Whether the picture may still change by itself: a build running,
    /// pipelines being built, draws that waited on one.
    pub(in crate::app::model_preview) fn settling(&self) -> bool {
        self.building || self.pipelines_pending > 0 || self.stats.as_ref().is_some_and(|stats| stats.draws_waiting > 0)
    }
}

/// What the paint callback writes back for the UI to read next frame.
#[derive(Debug, Default)]
pub(in crate::app::model_preview) struct FrameReport {
    pub stats: Option<FrameStats>,
    pub failure: Option<String>,
    pub pipelines_pending: usize,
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
        crate::app::shell::spawn_worker(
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
    inner.drawing = drawable.is_some();
    if let Some((draws_id, draws)) = drawable {
        for draw in draws.iter() {
            draw.bake(frame, size);
        }
        let call = ObjectCallback {
            view: input.view.value(),
            size_px: size,
            frame_nr: ctx.cumulative_frame_nr(),
            object: ObjectFrame {
                draws,
                draws_id,
                frame: Arc::clone(frame),
                view: View::from_model_camera(&frame.camera, size),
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
    report
}

fn last_view_id() -> egui::Id {
    egui::Id::new("sw1-object-view-last")
}

/// The view drawn last, for a caller that does not hold the viewport's id
/// (the tests).
pub(in crate::app::model_preview) fn last_view(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.data(|data| data.get_temp::<egui::Id>(last_view_id()))
}

/// How view `view` stood after its last frame, if it has drawn.
pub(in crate::app::model_preview) fn report(ctx: &egui::Context, view: egui::Id) -> Option<ObjectViewReport> {
    let id = view.with("sw1-object-view");
    let state = ctx.data(|data| data.get_temp::<ObjectViewState>(id))?;
    let inner = state.0.lock().unwrap_or_else(PoisonError::into_inner);
    Some(inner.report())
}

/// One view's draws for one paint.
pub(in crate::app::model_preview) struct ObjectFrame {
    pub draws: Arc<[Arc<dyn ObjectDraw>]>,
    pub draws_id: u64,
    pub frame: Arc<ModelGpuFrame>,
    pub view: View,
    pub report: Arc<Mutex<FrameReport>>,
    pub snapshot: Option<SnapshotHook>,
}

impl ObjectFrame {
    /// Write what the frame did, for the UI's next frame.
    pub(in crate::app::model_preview) fn set_report(&self, stats: Option<FrameStats>, failure: Option<String>, pipelines_pending: usize) {
        let mut report = self.report.lock().unwrap_or_else(PoisonError::into_inner);
        *report = FrameReport { stats, failure, pipelines_pending };
    }
}

/// The object view's paint callback (route A, as the level view's
/// `ViewCallback`): `prepare` draws into the view's targets, `paint` blits.
pub(in crate::app::model_preview) struct ObjectCallback {
    pub view: u64,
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
            resources.prepare_object(&self.object, self.view, self.size_px, self.frame_nr, egui_encoder);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, callback_resources: &CallbackResources) {
        if let Some(resources) = callback_resources.get::<ViewportResources>() {
            resources.paint(self.view, render_pass);
        }
    }
}

/// `object`'s snapshot hook (which draws its own pictures and leaves the
/// draws baked for them), the draws baked again for the view's frame, then
/// the draws in order into `targets` on `encoder`; the frame's stats over
/// every draw.
pub(in crate::app::model_preview) fn draw_object(
    gpu: &Gpu,
    object: &ObjectFrame,
    caches: &mut ResourceCaches,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
) -> FrameStats {
    let view = View { size: targets.size, ..object.view };
    if let Some(hook) = &object.snapshot {
        hook(&mut SnapshotCx { gpu, caches, draws: &object.draws, frame: &object.frame, size: targets.size });
        for draw in object.draws.iter() {
            draw.bake(&object.frame, targets.size);
        }
    }
    run_draws(gpu, &object.draws, &object.frame, &view, caches, encoder, targets)
}

/// `stats` added into `total`: the counts summed, the pipelines pending the
/// last's, the errors each once.
pub(in crate::app::model_preview) fn add_stats(total: &mut FrameStats, stats: FrameStats) {
    total.stages += stats.stages;
    total.stages_skipped += stats.stages_skipped;
    total.draws += stats.draws;
    total.instances += stats.instances;
    total.triangles += stats.triangles;
    total.draws_waiting += stats.draws_waiting;
    total.pipelines_pending = stats.pipelines_pending;
    total.pipelines_failed += stats.pipelines_failed;
    total.parts_without_pass += stats.parts_without_pass;
    total.layout_mismatches += stats.layout_mismatches;
    total.missing_textures += stats.missing_textures;
    total.frame_textures += stats.frame_textures;
    total.texture_uploads += stats.texture_uploads;
    total.texture_evictions += stats.texture_evictions;
    total.mesh_uploads += stats.mesh_uploads;
    total.mesh_evictions += stats.mesh_evictions;
    for error in stats.errors {
        if !total.errors.contains(&error) {
            total.errors.push(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two draws' stats sum; an error both met is listed once; the pending
    /// pipelines are the last draw's (each frame's count is after it).
    #[test]
    fn stats_add_up_over_the_draws() {
        let mut total = FrameStats::default();
        add_stats(&mut total, FrameStats { draws: 3, triangles: 10, pipelines_pending: 4, errors: vec!["a".to_owned()], ..Default::default() });
        add_stats(&mut total, FrameStats { draws: 2, triangles: 5, pipelines_pending: 1, pipelines_failed: 1, errors: vec!["a".to_owned(), "b".to_owned()], ..Default::default() });
        assert_eq!((total.draws, total.triangles, total.pipelines_pending, total.pipelines_failed), (5, 15, 1, 1));
        assert_eq!(total.errors, ["a", "b"]);
    }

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
}
