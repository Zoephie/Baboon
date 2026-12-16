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

use super::egui::ViewportResources;
use super::object_draws::{ObjectSceneKey, build_object_draws, rebuilds_every_frame, scene_key};
use super::viewport::size_px;
use blam_render::render::render::ModelGpuFrame;
use blam_render::cache::ResourceCaches;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::Gpu;
use blam_render::rasterizer::SceneTargets;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::FrameStats;
use blam_render::render::TargetRef;
use blam_render::render::run_frame;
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
    /// Passes encoded inside its frame (FL-CORE): `(k, pass)` encodes
    /// `pass` after stage `k - 1` and before stage `k` of
    /// [`Self::frame_desc`]'s stages (`k` = the stage count encodes it after
    /// the last), reading what the stages before it left (the depth, a
    /// frame target). Called each draw, after [`Self::bake`], at the same
    /// size. None by default.
    fn frame_passes(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
        let _ = (frame, size);
        Vec::new()
    }
    /// Its frame's bloom chains, which a snapshot builds once and holds
    /// (`effects::held_bloom`). None by default.
    fn bloom_sites(&self) -> &'static [crate::app::model_preview::next::effects::held_bloom::BloomSite] {
        &[]
    }
    /// What was left out, and why.
    fn notes(&self) -> &[String];
    /// Its cloth, stepped by its bake into its scene's first mesh and
    /// written over that mesh's buffer before each of its frames
    /// (`effects::cloth`). None by default.
    fn cloth(&self) -> Option<&crate::app::model_preview::next::effects::cloth::ClothPatch> {
        None
    }
    /// Itself, for a builder that carries state over from the draw it
    /// replaces (Halo CE's simulations).
    fn as_any(&self) -> &dyn std::any::Any;
}

/// A pass an [`ObjectDraw`] encodes inside its frame, between two of its
/// stages ([`ObjectDraw::frame_passes`]): the flare resolve
/// (`effects::flare_resolve::FlareResolvePass`), which counts each flare's
/// occlusion against the depth the stages before it left. What went wrong
/// goes into the frame's errors.
pub(in crate::app::model_preview) trait FramePass: Send + Sync {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String>;
}

/// What a [`FramePass`] is given: the device, the encoder the frame records
/// on, the view's targets, the frame's view and its preview frame, and
/// (through [`Self::texture`]) every target the frame's stages see.
pub(in crate::app::model_preview) struct FramePassCx<'a> {
    pub gpu: &'a Gpu,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub targets: &'a SceneTargets,
    pub view: &'a View,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub frame: &'a ModelGpuFrame,
    desc: &'a FrameDesc,
    caches: &'a mut ResourceCaches,
}

impl FramePassCx<'_> {
    /// `target` as the frame's stages see it: one of the view's three, or
    /// one of the frame's own (the same texture the executor gives its
    /// stages: by format, size and ordinal). None for a frame target the
    /// frame does not list.
    pub fn texture(&mut self, target: TargetRef) -> Option<wgpu::Texture> {
        match target {
            TargetRef::Hdr => Some(self.targets.hdr.texture.clone()),
            TargetRef::Ldr => Some(self.targets.ldr.texture.clone()),
            TargetRef::Depth => Some(self.targets.depth.texture.clone()),
            TargetRef::Frame(index) => {
                let desc = self.desc.targets.get(index as usize)?;
                let nth = *self.desc.target_ordinals(self.targets.size).get(index as usize)?;
                let texture = self.caches.meshes.frame.target_nth(self.gpu, desc.format, desc.size_at(self.targets.size), nth);
                Some(texture.texture.clone())
            }
        }
    }

    /// `desc` run over another draw's `scene` (its `visible` set) into the
    /// view's targets from the frame's view, then submitted, so the frame's
    /// next segment (which writes the uniform ring from its start again)
    /// does not overwrite what this one wrote: the helpers' grid laid under
    /// a game's composite (`object_draws::GridUnder`).
    pub fn run_scene(&mut self, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet) -> FrameStats {
        let stats = run_frame(self.gpu, desc, scene, visible, self.caches, self.view, self.encoder, self.targets);
        submit_through(self.gpu, self.encoder);
        stats
    }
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
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub frame: &'a ModelGpuFrame,
    #[allow(dead_code)]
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
    let view = View::of_orbit(&frame.camera, targets.size);
    run_draws(gpu, draws, frame, &view, caches, encoder, targets)
}

/// `draws` run in order into `targets` from `view`, as baked: each draw's
/// frame, cut where its [`ObjectDraw::frame_passes`] go
/// ([`run_draw_frame`]). What `encoder` holds is submitted after each draw
/// ([`submit_through`]): every `run_frame` writes the uniform ring and the
/// instance records from offset 0 with `Queue::write_buffer`, which lands
/// before the encoder's commands run, so two frames recorded on one encoder
/// would both read the last one's (the helpers over a game's frame, two
/// object views in one egui frame). What it held before is submitted first,
/// for the same reason.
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
    submit_through(gpu, encoder);
    for draw in draws {
        let mut desc = draw.frame_desc(frame, targets.size);
        let mut passes = draw.frame_passes(frame, targets.size);
        // A snapshot's held bloom, when one is drawing.
        crate::app::model_preview::next::effects::held_bloom::apply(draw.bloom_sites(), &mut desc, &mut passes, targets.size);
        let stats = run_draw_frame(gpu, &**draw, &desc, &passes, frame, view, caches, encoder, targets);
        add_stats(&mut total, stats);
        submit_through(gpu, encoder);
    }
    total
}

/// What `encoder` has recorded submitted, and a fresh encoder in its place
/// for what follows (the caller's own commands, egui's pass).
pub(super) fn submit_through(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
    let fresh = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("object view") });
    let recorded = std::mem::replace(encoder, fresh);
    gpu.queue.submit([recorded.finish()]);
}

/// `desc`'s stages cut before each of `at` (clamped to the stage count,
/// in order): the segments between, each with the frame's targets and
/// shaders (so the frame's own targets are the same textures in each, and
/// keep what the segment before drew). Empty segments are left out; the
/// second of each pair is the cut the segment ends at (`None` for the last).
fn frame_segments(desc: &FrameDesc, at: &[usize]) -> Vec<(FrameDesc, Option<usize>)> {
    let count = desc.stages.len();
    let mut cuts: Vec<usize> = at.iter().map(|&k| k.min(count)).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut segments = Vec::new();
    let mut start = 0;
    for cut in cuts.iter().copied().map(Some).chain([None]) {
        let end = cut.unwrap_or(count);
        if end > start {
            let segment = FrameDesc { targets: desc.targets.clone(), stages: desc.stages[start..end].to_vec(), shaders: desc.shaders.clone() };
            segments.push((segment, cut));
        }
        start = end;
    }
    segments
}

/// `draw`'s frame `desc` run with its `passes` (see
/// [`ObjectDraw::frame_passes`]): without passes, one `run_frame`; with
/// them, the stages run in segments ([`frame_segments`]) with each pass
/// encoded at its place, what the encoder holds submitted after each
/// segment a pass follows (so the next segment's uniforms do not overwrite
/// this one's). A pass's failure goes into the stats' errors.
#[allow(clippy::too_many_arguments)]
fn run_draw_frame(
    gpu: &Gpu,
    draw: &dyn ObjectDraw,
    desc: &FrameDesc,
    passes: &[(usize, Arc<dyn FramePass>)],
    frame: &ModelGpuFrame,
    view: &View,
    caches: &mut ResourceCaches,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
) -> FrameStats {
    let scene = draw.scene();
    let visible = draw.visible();
    // The cloth as the bake stepped it, over the mesh's loaded sheet.
    if let Some(cloth) = draw.cloth() {
        cloth.write(gpu, &mut caches.meshes, scene);
    }
    if passes.is_empty() {
        return run_frame(gpu, desc, scene, &visible, caches, view, encoder, targets);
    }
    let count = desc.stages.len();
    let mut passes: Vec<(usize, &Arc<dyn FramePass>)> = passes.iter().map(|(k, pass)| ((*k).min(count), pass)).collect();
    passes.sort_by_key(|(k, _)| *k);
    let cuts: Vec<usize> = passes.iter().map(|(k, _)| *k).collect();
    let mut total = FrameStats::default();
    let encode_at = |k: usize, caches: &mut ResourceCaches, encoder: &mut wgpu::CommandEncoder, total: &mut FrameStats| {
        for (_, pass) in passes.iter().filter(|(at, _)| *at == k) {
            let mut cx = FramePassCx { gpu, encoder: &mut *encoder, targets, view, frame, desc, caches: &mut *caches };
            if let Err(why) = pass.encode(&mut cx) {
                let why = format!("{}: {why}", draw.name());
                if !total.errors.contains(&why) {
                    total.errors.push(why);
                }
            }
        }
    };
    // Passes before the first stage.
    if cuts.first() == Some(&0) {
        encode_at(0, caches, encoder, &mut total);
    }
    let mut start = 0;
    for (segment, cut) in frame_segments(desc, &cuts) {
        add_stats(&mut total, run_frame(gpu, &segment, scene, &visible, caches, view, encoder, targets));
        start += segment.stages.len();
        if let Some(k) = cut {
            debug_assert_eq!(k, start, "a segment ends at its cut");
            submit_through(gpu, encoder);
            encode_at(k, caches, encoder, &mut total);
        }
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

/// What a frame's stats say went wrong, if anything: failed pipelines and
/// the executor's errors (the object and level views both report them).
pub(in crate::app::model_preview) fn frame_problems(stats: &FrameStats) -> Option<String> {
    (stats.pipelines_failed > 0 || !stats.errors.is_empty())
        .then(|| format!("{} pipelines failed; {}", stats.pipelines_failed, stats.errors.join("; ")))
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

/// What the paint callback writes back for the UI to read next frame.
#[derive(Debug, Default)]
pub(in crate::app::model_preview) struct FrameReport {
    pub stats: Option<FrameStats>,
    pub failure: Option<String>,
    pub pipelines_pending: usize,
    /// Whether the view's picture is shown: a frame of its model left
    /// nothing out (POP-IN, `present`).
    pub shown: bool,
    /// The model's shaders built of those it asked for while it waits to
    /// be shown: the loading card's count.
    pub shaders: super::present::Count,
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
        super::state::note_object_slot::<ObjectViewState>(&ctx, owner, input.view.with("sw1-object-view"));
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
            let progress = super::present::LoadingProgress { predicted_tags: None, shaders: Some(shaders) };
            super::present::draw_loading_card(ui, rect, super::present::BUILDING_NOTE, &progress);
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
        *report = FrameReport { stats, failure, pipelines_pending, ..FrameReport::default() };
    }

    /// Note whether the view's picture is shown (after [`Self::set_report`]).
    pub(in crate::app::model_preview) fn set_shown(&self, shown: bool) {
        self.report.lock().unwrap_or_else(PoisonError::into_inner).shown = shown;
    }

    /// Note the loading card's shader count (after [`Self::set_report`]).
    pub(in crate::app::model_preview) fn set_shaders(&self, shaders: super::present::Count) {
        self.report.lock().unwrap_or_else(PoisonError::into_inner).shaders = shaders;
    }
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
    total.waiting_pipelines += stats.waiting_pipelines;
    total.waiting_screens += stats.waiting_screens;
    total.waiting_textures += stats.waiting_textures;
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

    /// A frame is cut before each pass: no pass, one segment; passes out of
    /// order or twice at one place, one cut each; a pass before the first
    /// stage cuts nothing off, one past the last ends the only segment.
    /// Every segment keeps the frame's targets.
    #[test]
    fn frames_are_cut_where_their_passes_go() {
        use blam_render::render::StageDesc;
        use blam_render::render::TargetDesc;
        let stage = |name| StageDesc { name, ..Default::default() };
        let desc = FrameDesc { targets: vec![TargetDesc::default()], stages: vec![stage("a"), stage("b"), stage("c")], shaders: Vec::new() };
        let names = |segments: Vec<(FrameDesc, Option<usize>)>| {
            segments.into_iter().map(|(segment, cut)| (segment.stages.iter().map(|s| s.name).collect::<Vec<_>>(), cut)).collect::<Vec<_>>()
        };
        assert_eq!(names(frame_segments(&desc, &[])), [(vec!["a", "b", "c"], None)]);
        assert_eq!(names(frame_segments(&desc, &[2, 1, 2])), [(vec!["a"], Some(1)), (vec!["b"], Some(2)), (vec!["c"], None)]);
        assert_eq!(names(frame_segments(&desc, &[0, 9])), [(vec!["a", "b", "c"], Some(3))]);
        assert!(frame_segments(&desc, &[1]).iter().all(|(segment, _)| segment.targets.len() == 1));
    }

    /// A test draw: two depth clears (open, 0, then a wall, 0.5) and the
    /// flare resolve at `at`.
    struct ClearsAndResolve {
        scene: Scene,
        pass: Arc<crate::app::model_preview::next::effects::flare_resolve::FlareResolvePass>,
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
            use blam_render::render::ClearValues;
            use blam_render::render::StageDesc;
            use blam_render::render::StageKind;
            use blam_render::render::TargetSet;
            let clear = |depth: f32| StageDesc {
                name: "clear depth",
                kind: StageKind::Clear,
                targets: TargetSet { depth: Some(TargetRef::Depth), ..Default::default() },
                clear: Some(ClearValues { color: None, depth: Some(depth), stencil: Some(0) }),
                ..Default::default()
            };
            FrameDesc {
                targets: vec![crate::app::model_preview::next::effects::flare_resolve::result_target()],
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
        use blam_render::cache::Budget;
        use crate::app::model_preview::next::effects::flare_resolve::{FlarePatch, FlareResolvePass, MAX_FLARES, RESULT_FORMAT};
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
        use crate::app::model_preview::data::{model_preview_data};
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::panel::say_preview_source;
        use crate::app::model_preview::state::{ModelPreviewState, ReloadingPreview};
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
