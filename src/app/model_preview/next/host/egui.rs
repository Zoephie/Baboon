//! The egui callback (route A). Owned by B-4.
//!
//! Route A (design §2.5): an [`egui_wgpu::CallbackTrait`] whose `prepare`
//! renders the view into its own targets on egui's encoder (HDR colour and
//! reversed depth, then a tone map into an sRGB-encoded LDR target), and
//! whose `paint` draws one triangle sampling the LDR target into egui's pass.
//! The targets are the view's own, so nothing here depends on egui's depth
//! buffer or sample count: egui's pass has no depth (`depth_buffer: 0`) and
//! one sample, and only the last pipeline is built against it.
//!
//! A view draws a loaded level's debug frame when it is given one
//! ([`LevelFrame`]: B-2's `run_frame` over the level's scene and culled set,
//! into the same targets, its own last stage writing LDR), and otherwise a synthetic scene made in the vertex shader:
//! a ground slab and a 5×5 grid of boxes, one of them emissive well above
//! 1.0 so the tone map has something to do. The panel shows the synthetic
//! scene while a level loads or when it could not.
//!
//! egui's surface is `Bgra8Unorm`, a gamma-space target, so the LDR target
//! already holds sRGB-encoded values and the last pass copies them; on an
//! sRGB surface it decodes them first (`target_format.is_srgb()`).
//!
//! An object view (SW-1, `object_view`) draws through the same targets with
//! its own callback, `ObjectCallback`: `prepare_object` runs its draws (the
//! per-game object frames) in order, and `paint` blits as for a level.
//!
//! Route B (snapshots through a registered native texture) is not built yet.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui_wgpu;
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::DEPTH_COMPARE;
use blam_render::rasterizer::DEPTH_FORMAT;
use blam_render::rasterizer::Gpu;
use blam_render::rasterizer::GpuTexture;
use blam_render::rasterizer::SceneTargets;
use blam_render::rasterizer::with_error_scope;
use blam_render::cache::Budget;
use blam_render::cache::ResourceCaches;
use blam_sim::camera::flying_camera::FlyingCamera;
use crate::app::model_preview::next::level::debug_frame::scene_at;
use crate::app::model_preview::next::level::scene_build::LevelScene;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::FrameStats;
use super::object_view::{ObjectFrame, draw_object};

/// The HDR target's format.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The LDR target's format: sRGB-encoded by the tone map, not an `*Srgb`
/// format, so read-back and the last pass see the encoded bytes.
pub const LDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Frames a view's targets are kept after it was last drawn.
const VIEW_KEEP_FRAMES: u64 = 120;

/// The bytes of [`SceneUniforms`]: a 4×4 matrix and two vectors.
const SCENE_UNIFORM_BYTES: u64 = 96;

/// What the scene pass reads: the camera and the light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneUniforms {
    /// Column-major view-projection, reversed depth (GL clip orientation).
    pub view_proj: [f32; 16],
    /// The camera's position (w unused).
    pub eye: [f32; 4],
    /// Towards the light, normalized (w: ambient).
    pub light: [f32; 4],
}

impl SceneUniforms {
    fn bytes(&self) -> Vec<u8> {
        self.view_proj
            .iter()
            .chain(&self.eye)
            .chain(&self.light)
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }
}

/// One view's frame: which view, its size in pixels, and its uniforms.
pub struct ViewCallback {
    /// Which view's targets to draw into; one per panel on screen.
    pub view: u64,
    pub size_px: [u32; 2],
    pub uniforms: SceneUniforms,
    /// egui's frame number, to let go of views no longer drawn.
    pub frame_nr: u64,
    /// A level to draw in place of the synthetic scene.
    pub level: Option<LevelFrame>,
    /// The tab it is drawn for (`state::tab_owner`): what its frame takes
    /// from the shared caches is noted as that tab's, and let go of when
    /// the tab closes. `None`: no tab's (a harness, a shot), kept.
    pub owner: Option<u64>,
}

/// A level's frame for one view: its scene, the frame as data, what the
/// camera sees, the camera (viewed at the view's target size) and the
/// moment drawn.
pub struct LevelFrame {
    pub scene: Arc<LevelScene>,
    pub frame: FrameDesc,
    pub visible: VisibleSet,
    pub camera: FlyingCamera,
    /// The level's time, seconds (the live view's clock,
    /// `debug_frame::LevelClock`; a still's fixed moment): the scene's view
    /// time the executor draws with ([`timed_scene`]).
    pub time: f32,
    /// The editor's overlay (selection boxes), drawn after the frame (`stages::overlay`).
    pub overlay: std::sync::Arc<blam_render::render::render_debug::OverlayInput>,
    /// A structure colouring's remapped scene (`overlay::structure::colouring_scene_for`), drawn in
    /// place of the level's own; `None`: the level's scene at its moment.
    pub scene_override: Option<Arc<Scene>>,
    /// The labels' anchors to test against the frame's depth
    /// (`overlay::occlusion`); `None` while see-through overlays are on.
    pub label_probe: Option<Arc<crate::app::model_preview::next::overlay::occlusion::ProbeRequest>>,
    /// The level walked with every cluster, drawn first while the view
    /// waits to be shown so everything it can draw is asked for (POP-IN,
    /// `present`); `None`: the frame's own set alone.
    pub warm: Option<Arc<VisibleSet>>,
    /// Where the view's gate is written for the panel's loading card
    /// (`present::GateReport`).
    pub gate: Option<Arc<std::sync::Mutex<super::present::GateReport>>>,
    /// Where the paint callback writes what went wrong drawing the level
    /// (a frame that failed, failed pipelines, the executor's errors), for
    /// the panel's status strip and log; `None` once a frame drew cleanly.
    pub problems: Option<Arc<std::sync::Mutex<Option<String>>>>,
}

/// The scene `level` draws at its moment: the level's own while its time is
/// the moment's, else `held`, the view's copy of it ([`scene_at`], made once
/// per level, its meshes and materials shared), its view time set.
fn timed_scene<'a>(held: &'a mut Option<(Arc<LevelScene>, Scene)>, level: &'a LevelFrame) -> &'a Scene {
    let own = &level.scene.scene;
    if own.constants.view.time == level.time {
        return own;
    }
    match held {
        Some((scene, copy)) if Arc::ptr_eq(scene, &level.scene) => copy.constants.view.time = level.time,
        _ => *held = Some((Arc::clone(&level.scene), scene_at(own, level.time))),
    }
    let held: &'a Option<(Arc<LevelScene>, Scene)> = held;
    held.as_ref().map_or(own, |(_, copy)| copy)
}

/// `scene` (a level's override) at `time`: itself while its time is the moment's, else `held`, a copy
/// made once per override (meshes and materials shared) with its view time set.
fn timed_override<'a>(held: &'a mut Option<(Arc<Scene>, Scene)>, scene: &'a Arc<Scene>, time: f32) -> &'a Scene {
    if scene.constants.view.time == time {
        return scene;
    }
    match held {
        Some((own, copy)) if Arc::ptr_eq(own, scene) => copy.constants.view.time = time,
        _ => *held = Some((Arc::clone(scene), scene_at(scene, time))),
    }
    let held: &'a Option<(Arc<Scene>, Scene)> = held;
    held.as_ref().map_or(scene.as_ref(), |(_, copy)| copy)
}

impl CallbackTrait for ViewCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(resources) = callback_resources.get_mut::<ViewportResources>() {
            resources.prepare(self, egui_encoder);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        if let Some(resources) = callback_resources.get::<ViewportResources>() {
            resources.paint(self.view, render_pass);
        }
    }
}

/// A view's targets and the bind groups that read them.
struct ViewTargets {
    targets: SceneTargets,
    uniforms: wgpu::Buffer,
    scene_group: wgpu::BindGroup,
    tonemap_group: wgpu::BindGroup,
    blit_group: wgpu::BindGroup,
    last_frame: u64,
    /// The level it last drew and its copy at a moment ([`timed_scene`]).
    timed: Option<(Arc<LevelScene>, Scene)>,
    /// The override scene it last drew and its copy at a moment ([`timed_override`]).
    timed_override: Option<(Arc<Scene>, Scene)>,
    /// The tab it was last drawn for: closing the tab drops it.
    owner: Option<u64>,
    /// Halo 3's exposure surface read back for this view's meter, a few
    /// frames late (`games::halo3::exposure`): the view's own, so another
    /// view's surface never meters its level.
    exposure: crate::app::model_preview::next::games::halo3::exposure::ExposureReadback,
    /// The labels' depth test for this view, made the first time its level
    /// asks for one: the view's own read-back buffers.
    label_probe: Option<crate::app::model_preview::next::overlay::occlusion::LabelProbe>,
    /// Whether its level is shown yet (POP-IN, `present`).
    gate: super::present::PresentGate,
    /// Whether `paint` shows its picture: a level's once its gate opened;
    /// any other view's always.
    shown: bool,
    /// Where a waiting level's warm-up draws (`present::gated_level_frame`).
    warm: Option<SceneTargets>,
    /// Whether a level's picture has been shown in these targets.
    pictured: bool,
    /// The last picture of the level shown before another level came to
    /// this view (a reload: an edit the scene could not patch, another zone
    /// set), painted in place of the loading card until the new level's
    /// gate opens, so a reload never flashes the card (round 16b).
    held: Option<HeldPicture>,
}

/// A copy of a view's last shown picture and the bind group that blits it.
struct HeldPicture {
    _texture: GpuTexture,
    group: wgpu::BindGroup,
}

/// The viewport's shaders, layouts and pipelines.
struct Pipelines {
    scene_layout: wgpu::BindGroupLayout,
    hdr_layout: wgpu::BindGroupLayout,
    ldr_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    scene: wgpu::RenderPipeline,
    tonemap: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
}

/// The viewport's GPU state, kept in egui-wgpu's `CallbackResources`.
pub struct ViewportResources {
    gpu: Gpu,
    depth_format: wgpu::TextureFormat,
    /// The pipelines, or the validation error that stopped them: then
    /// nothing is drawn and the panel says why.
    pipelines: Result<Pipelines, String>,
    views: HashMap<u64, ViewTargets>,
    /// A validation error making a view's targets; nothing is drawn after.
    target_failure: Option<String>,
    /// B-2's caches, made the first time a level is drawn.
    caches: Option<ResourceCaches>,
    /// A validation error drawing a level, by view: that view draws its
    /// level no more; another view (another game in a split) still draws.
    level_failures: HashMap<u64, String>,
    /// What the last level frame did (draws, instances, draws waiting on a
    /// pipeline still being built).
    last_stats: Option<FrameStats>,
    /// The view time the last level frame drew its scene at.
    last_level_time: Option<f32>,
    /// The object views' draws whose stages are registered (SW-1).
    registered_draws: HashSet<u64>,
    /// Object draws that met a validation error or panicked, and what went
    /// wrong: they draw no more.
    failed_draws: HashMap<u64, String>,
    /// What each object view's last frame did, by view.
    object_stats: HashMap<u64, FrameStats>,
    /// The editor overlay's renderer, made the first time a level draws one.
    overlay: Option<blam_render::render::render_debug::OverlayRenderer>,
    /// Asks for a repaint when a pipeline lands ([`Self::repaint_on_pipelines`]).
    repaint: Option<blam_render::rasterizer::rasterizer_states::DoneHook>,
    /// Texture decoders, when textures decode off the UI thread
    /// ([`Self::decode_textures_on_workers`]).
    decoders: usize,
    /// Tabs closed whose views and cache entries are still to be let go
    /// of ([`Self::release_queue`]): taken at the next prepare, or at once
    /// by the host when it can reach the renderer.
    released: Arc<std::sync::Mutex<Vec<u64>>>,
}

const SHADER: &str = r"
struct Scene {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    light: vec4<f32>,
};
@group(0) @binding(0) var<uniform> scene: Scene;

struct Box {
    center: vec3<f32>,
    half: vec3<f32>,
    color: vec3<f32>,
};

fn hue(h: f32) -> vec3<f32> {
    let k = vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0);
    return clamp(abs(fract(vec3<f32>(h) + k) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Instance 0 is the ground slab; 1..=25 a 5x5 grid of boxes, Z up. The
// middle box is emissive, well above 1.0.
fn instance_box(i: u32) -> Box {
    var b: Box;
    if i == 0u {
        b.center = vec3<f32>(0.0, 0.0, -0.1);
        b.half = vec3<f32>(6.0, 6.0, 0.1);
        b.color = vec3<f32>(0.32, 0.33, 0.35);
        return b;
    }
    let n = i - 1u;
    let x = f32(n % 5u) - 2.0;
    let y = f32(n / 5u) - 2.0;
    let height = 0.3 + 0.25 * f32((n * 7u) % 5u);
    b.center = vec3<f32>(x * 2.0, y * 2.0, height);
    b.half = vec3<f32>(0.6, 0.6, height);
    b.color = hue(f32(n) / 25.0) * 0.8 + vec3<f32>(0.1);
    if n == 12u {
        b.color = vec3<f32>(6.0, 4.5, 2.0);
    }
    return b;
}

fn axis(a: u32) -> vec3<f32> {
    var v = vec3<f32>(0.0);
    v[a] = 1.0;
    return v;
}

struct SceneOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) @interpolate(flat) emissive: u32,
};

@vertex
fn vs_scene(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> SceneOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let face = v / 6u;
    let a = face / 2u;
    let sign = select(-1.0, 1.0, face % 2u == 0u);
    let n = axis(a) * sign;
    let t = axis((a + 1u) % 3u);
    let bt = axis((a + 2u) % 3u);
    let c = corners[v % 6u];
    let b = instance_box(i);
    let local = n + t * c.x + bt * c.y;
    let world = b.center + local * b.half;
    var out: SceneOut;
    out.position = scene.view_proj * vec4<f32>(world, 1.0);
    out.normal = n;
    out.color = b.color;
    out.emissive = select(0u, 1u, i == 13u);
    return out;
}

@fragment
fn fs_scene(in: SceneOut) -> @location(0) vec4<f32> {
    if in.emissive == 1u {
        return vec4<f32>(in.color, 1.0);
    }
    let lambert = max(dot(normalize(in.normal), scene.light.xyz), 0.0);
    let lit = in.color * (scene.light.w + lambert * 1.6);
    return vec4<f32>(lit, 1.0);
}

struct ScreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_screen(@builtin(vertex_index) v: u32) -> ScreenOut {
    let x = f32((v << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(v & 2u) * 2.0 - 1.0;
    var out: ScreenOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    // The LDR is in GL row order (every pass of the renderer turns y, so
    // row 0 is the bottom of the picture): the top of the screen reads its
    // last row.
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 + y * 0.5);
    return out;
}

@group(0) @binding(0) var hdr: texture_2d<f32>;

fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn srgb_decode(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_tonemap(in: ScreenOut) -> @location(0) vec4<f32> {
    // The synthetic scene draws unturned; its LDR is written in GL row
    // order like every frame's, for the blit to turn back.
    let size = vec2<i32>(textureDimensions(hdr));
    let at = vec2<i32>(in.position.xy);
    let c = textureLoad(hdr, vec2<i32>(at.x, size.y - 1 - at.y), 0).rgb;
    let mapped = c / (vec3<f32>(1.0) + c);
    return vec4<f32>(srgb_encode(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}

@group(0) @binding(0) var ldr: texture_2d<f32>;
@group(0) @binding(1) var ldr_sampler: sampler;

@fragment
fn fs_blit_gamma(in: ScreenOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(ldr, ldr_sampler, in.uv).rgb, 1.0);
}

@fragment
fn fs_blit_linear(in: ScreenOut) -> @location(0) vec4<f32> {
    return vec4<f32>(srgb_decode(textureSample(ldr, ldr_sampler, in.uv).rgb), 1.0);
}
";

/// The boxes the synthetic scene draws: the ground and a 5×5 grid.
const SCENE_INSTANCES: u32 = 26;

fn texture_entry(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn color_target(format: wgpu::TextureFormat) -> [Option<wgpu::ColorTargetState>; 1] {
    [Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })]
}

impl ViewportResources {
    /// The viewport's shaders, layouts and pipelines on `gpu`, the last one
    /// for egui's `target_format`. A validation error is caught (inside
    /// winit it would abort) and kept as [`Self::failure`].
    pub fn new(gpu: &Gpu, target_format: wgpu::TextureFormat) -> Self {
        let depth_format = if gpu.features.contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
            DEPTH_FORMAT
        } else {
            wgpu::TextureFormat::Depth32Float
        };
        let pipelines = with_error_scope(gpu, || Pipelines::make(gpu, target_format, depth_format))
            .map_err(|error| error.to_string());
        Self {
            gpu: gpu.clone(),
            depth_format,
            pipelines,
            views: HashMap::new(),
            target_failure: None,
            caches: None,
            level_failures: HashMap::new(),
            last_stats: None,
            last_level_time: None,
            registered_draws: HashSet::new(),
            failed_draws: HashMap::new(),
            object_stats: HashMap::new(),
            overlay: None,
            repaint: None,
            decoders: 0,
            released: Arc::default(),
        }
    }

    /// Where a closed tab's token is put for these resources to let go of
    /// its views and cache entries ([`Self::release_queued`]).
    pub fn release_queue(&self) -> Arc<std::sync::Mutex<Vec<u64>>> {
        Arc::clone(&self.released)
    }

    /// Let go of every closed tab's views and cache entries queued so far.
    pub fn release_queued(&mut self) {
        let owners = std::mem::take(&mut *self.released.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        for owner in owners {
            self.release_owner(owner);
        }
    }

    /// Let go of what tab `owner` alone held: its views' targets (and the
    /// level scene each holds a timed copy of), their stats, and the
    /// textures, meshes, shader stages and pipelines only it drew with.
    pub fn release_owner(&mut self, owner: u64) -> Option<blam_render::cache::cache_budget::Released> {
        self.views.retain(|_, view| view.owner != Some(owner));
        self.forget_gone_views();
        self.caches.as_mut().map(|caches| caches.release(owner))
    }

    /// Let go of what is kept by view for views whose targets are gone:
    /// their stats, level failures and full-screen slots.
    fn forget_gone_views(&mut self) {
        let alive = &self.views;
        self.object_stats.retain(|view, _| alive.contains_key(view));
        self.level_failures.retain(|view, _| alive.contains_key(view));
        if let Some(caches) = &mut self.caches {
            caches.shaders.retain_views(|view| alive.contains_key(&view));
        }
    }

    /// How many entries each shared cache holds (`None` before the first
    /// level or object frame made them).
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn cache_sizes(&self) -> Option<blam_render::cache::cache_budget::CacheSizes> {
        self.caches.as_ref().map(ResourceCaches::sizes)
    }

    /// The views drawn for tab `owner`.
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn views_of(&self, owner: u64) -> usize {
        self.views.values().filter(|view| view.owner == Some(owner)).count()
    }

    /// Decode textures on `threads` workers rather than on the UI thread
    /// as a frame first needs them (LOAD-PERF H): the app's. A draw waits
    /// for its textures as it waits for its pipeline, and each decode
    /// landing repaints ([`Self::repaint_on_pipelines`]'s hook).
    pub fn decode_textures_on_workers(&mut self, threads: usize) {
        self.decoders = threads;
        if let Some(caches) = &mut self.caches {
            caches.textures.decode_on_workers(threads, self.repaint.as_ref());
        }
    }

    /// Call `hook` whenever one of the caches' pipelines finishes building
    /// (the app's asks egui to repaint): a view drawn while its pipelines
    /// build is drawn again as each lands, rather than staying as the clear
    /// colour until the camera moves.
    pub fn repaint_on_pipelines(&mut self, hook: blam_render::rasterizer::rasterizer_states::DoneHook) {
        if let Some(caches) = &self.caches {
            caches.pipelines.on_done(Arc::clone(&hook));
        }
        self.repaint = Some(hook);
    }
}

/// New caches on `gpu`, their pipeline workers calling `repaint` as each
/// pipeline lands.
fn new_caches(gpu: &Gpu, repaint: Option<&blam_render::rasterizer::rasterizer_states::DoneHook>, decoders: usize) -> ResourceCaches {
    let mut caches = ResourceCaches::new(gpu, Budget::default());
    if let Some(hook) = repaint {
        caches.pipelines.on_done(Arc::clone(hook));
    }
    if decoders > 0 {
        caches.textures.decode_on_workers(decoders, repaint);
    }
    caches
}

impl Pipelines {
    fn make(gpu: &Gpu, target_format: wgpu::TextureFormat, depth_format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("next host viewport"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next host scene"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(SCENE_UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let hdr_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next host hdr"),
            entries: &[texture_entry(0, false)],
        });
        let ldr_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("next host ldr"),
            entries: &[
                texture_entry(0, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("next host ldr"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = |label, group: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        };
        let pipeline = |label,
                        layout: &wgpu::PipelineLayout,
                        vertex: &str,
                        fragment: &str,
                        format: wgpu::TextureFormat,
                        depth: Option<wgpu::DepthStencilState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    // The OpenGL clip orientation the renderer keeps
                    // (design §2.2); nothing is culled here.
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: depth,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    targets: &color_target(format),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let scene_pipeline = pipeline(
            "next host scene",
            &layout("next host scene", &scene_layout),
            "vs_scene",
            "fs_scene",
            HDR_FORMAT,
            Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(DEPTH_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
        );
        let tonemap_pipeline = pipeline(
            "next host tone map",
            &layout("next host tone map", &hdr_layout),
            "vs_screen",
            "fs_tonemap",
            LDR_FORMAT,
            None,
        );
        let blit_pipeline = pipeline(
            "next host blit",
            &layout("next host blit", &ldr_layout),
            "vs_screen",
            if target_format.is_srgb() { "fs_blit_linear" } else { "fs_blit_gamma" },
            target_format,
            None,
        );
        Self {
            scene_layout,
            hdr_layout,
            ldr_layout,
            sampler,
            scene: scene_pipeline,
            tonemap: tonemap_pipeline,
            blit: blit_pipeline,
        }
    }
}

impl ViewportResources {
    /// Why nothing can be drawn, if so.
    pub fn failure(&self) -> Option<&str> {
        self.pipelines.as_ref().err().or(self.target_failure.as_ref()).map(String::as_str)
    }

    /// Pipelines B-2's caches are still building (a level draw skips what
    /// waits on one).
    #[cfg(test)]
    pub fn pipelines_pending(&self) -> usize {
        self.caches.as_ref().map_or(0, |caches| caches.pipelines.pending())
    }

    /// What the last level frame did.
    #[cfg(test)]
    pub fn last_stats(&self) -> Option<&FrameStats> {
        self.last_stats.as_ref()
    }

    /// Whether the last level frame drew everything it meant to: no draw
    /// waited on a pipeline and none is still being built. A frame drawn
    /// while pipelines build leaves those draws out (the picture is the
    /// clear colour until they land).
    #[cfg(test)]
    pub fn level_settled(&self) -> bool {
        self.pipelines_pending() == 0 && self.last_stats.as_ref().is_some_and(|stats| stats.draws_waiting == 0)
    }

    /// The view time (`ViewConstants::time`) the last level frame drew its
    /// scene at: the moment the panel's clock handed it.
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn last_level_time(&self) -> Option<f32> {
        self.last_level_time
    }

    /// Why a level could not be drawn in some view, if so.
    #[cfg(test)]
    pub fn level_failure(&self) -> Option<&str> {
        self.level_failures.values().next().map(String::as_str)
    }

    /// Why view `view`'s level could not be drawn, if so.
    #[cfg(test)]
    pub fn level_failure_of(&self, view: u64) -> Option<&str> {
        self.level_failures.get(&view).map(String::as_str)
    }

    /// Views with targets alive.
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn view_count(&self) -> usize {
        self.views.len()
    }

    /// A view's targets, for read-back in tests.
    #[cfg(test)]
    pub fn targets(&self, view: u64) -> Option<&SceneTargets> {
        self.views.get(&view).map(|view| &view.targets)
    }

    fn texture(&self, label: &str, size: [u32; 2], format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> GpuTexture {
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        GpuTexture { texture, view, format, size: [size[0], size[1], 1], mips: 1 }
    }

    fn make_view(&self, pipelines: &Pipelines, size: [u32; 2]) -> ViewTargets {
        let target = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let hdr = self.texture("next host hdr", size, HDR_FORMAT, target);
        let depth = self.texture(
            "next host depth",
            size,
            self.depth_format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let ldr = self.texture("next host ldr", size, LDR_FORMAT, target);
        let device = &self.gpu.device;
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("next host scene"),
            size: SCENE_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next host scene"),
            layout: &pipelines.scene_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let tonemap_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next host tone map"),
            layout: &pipelines.hdr_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&hdr.view) }],
        });
        let blit_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next host blit"),
            layout: &pipelines.ldr_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&ldr.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&pipelines.sampler) },
            ],
        });
        ViewTargets {
            targets: SceneTargets { size, hdr, depth, ldr },
            uniforms,
            scene_group,
            tonemap_group,
            blit_group,
            last_frame: 0,
            timed: None,
            timed_override: None,
            owner: None,
            exposure: Default::default(),
            label_probe: None,
            gate: Default::default(),
            shown: true,
            warm: None,
            pictured: false,
            held: None,
        }
    }

    /// A copy of `ldr` (a view's picture as its last frame left it), made on
    /// `encoder` before this frame's draws, to blit while the next level waits.
    fn hold_picture(&self, pipelines: &Pipelines, ldr: &GpuTexture, encoder: &mut wgpu::CommandEncoder) -> HeldPicture {
        let size = [ldr.size[0], ldr.size[1]];
        let texture = self.texture("next host held picture", size, ldr.format, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        encoder.copy_texture_to_texture(
            ldr.texture.as_image_copy(),
            texture.texture.as_image_copy(),
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        let group = self.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("next host held picture"),
            layout: &pipelines.ldr_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&pipelines.sampler) },
            ],
        });
        HeldPicture { _texture: texture, group }
    }

    /// Render `call`'s view into its targets on `encoder`: the scene into
    /// HDR and depth, then the tone map into LDR.
    pub fn prepare(&mut self, call: &ViewCallback, encoder: &mut wgpu::CommandEncoder) {
        self.release_queued();
        if !self.ensure_view(call.view, call.size_px, call.frame_nr, call.owner) {
            return;
        }
        // The synthetic scene is whole every frame (POP-IN's gate is a level's).
        if call.level.is_none()
            && let Some(view) = self.views.get_mut(&call.view)
        {
            view.shown = true;
        }
        // A level's warm-up targets: small, the view's formats.
        if call.level.is_some() && self.views.get(&call.view).is_some_and(|view| view.warm.is_none()) {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
            let size = super::present::WARM_SIZE;
            let warm = SceneTargets {
                size,
                hdr: self.texture("next host warm hdr", size, HDR_FORMAT, usage),
                depth: self.texture("next host warm depth", size, self.depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING),
                ldr: self.texture("next host warm ldr", size, LDR_FORMAT, usage),
            };
            if let Some(view) = self.views.get_mut(&call.view) {
                view.warm = Some(warm);
            }
        }
        let (Ok(pipelines), Some(view)) = (&self.pipelines, self.views.get(&call.view)) else {
            return;
        };
        self.gpu.queue.write_buffer(&view.uniforms, 0, &call.uniforms.bytes());
        // A level: B-2's executor draws the frame, its last stage the LDR.
        if let Some(level) = &call.level {
            let report = |problem: Option<String>| {
                if let Some(problems) = &level.problems {
                    *problems.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = problem;
                }
            };
            if let Some(failure) = self.level_failures.get(&call.view) {
                report(Some(format!("the level could not be drawn: {failure}")));
                return;
            }
            // Another level than the one shown: its picture is held until
            // the new one's gate opens (a second reload in that time keeps
            // the first hold, the last picture shown).
            if let Some(view) = self.views.get(&call.view)
                && !view.gate.is_for(Arc::as_ptr(&level.scene) as usize)
                && view.pictured
                && view.shown
            {
                let held = self.hold_picture(pipelines, &view.targets.ldr, encoder);
                if let Some(view) = self.views.get_mut(&call.view) {
                    view.held = Some(held);
                }
            }
            let Some(view) = self.views.get_mut(&call.view) else {
                return;
            };
            let overlay = &mut self.overlay;
            let gpu = &self.gpu;
            let caches = self.caches.get_or_insert_with(|| new_caches(gpu, self.repaint.as_ref(), self.decoders));
            caches.set_owner(call.owner);
            caches.set_view(Some(call.view));
            let camera_view = level.camera.view(view.targets.size);
            let scene = match &level.scene_override {
                Some(scene) => timed_override(&mut view.timed_override, scene, level.time),
                None => timed_scene(&mut view.timed, level),
            };
            let drawn_at = scene.constants.view.time;
            let targets = &view.targets;
            let exposure = &mut view.exposure;
            let label_probe = &mut view.label_probe;
            let gate = &mut view.gate;
            let shown = &mut view.shown;
            let pictured = &mut view.pictured;
            let held = &mut view.held;
            let warm_targets = view.warm.as_ref();
            let drawn = with_error_scope(gpu, || {
                // The frame writes the uniform ring and the instance records
                // from offset 0 with `Queue::write_buffer`, which lands at
                // the next submit, before any of its commands: two views on
                // one encoder (a split) would both draw with the last one's.
                // So what the encoder holds is submitted before this view's
                // frame and its frame after (`object_view::submit_through`).
                super::object_view::submit_through(gpu, encoder);
                // The placed cloth as `advance_level` stepped it, over its
                // meshes where the drawn scene holds them (`effects::cloth`:
                // an edit's patched scene shares the loaded meshes).
                level.scene.cloth.write(gpu, &mut caches.meshes, scene);
                // Halo 3's auto exposure: what has come back of earlier
                // frames' exposure surfaces steps the meter, then this
                // frame's surface is copied for a later frame.
                // Until the view is first shown (FIRST-FRAME), the meter
                // snaps to the converged exposure instead, and the view
                // waits for it: a still camera's first frame shows the
                // settled exposure, not a ramp.
                let halo3 = level.scene.halo3.as_ref().filter(|_| level.scene_override.is_none());
                let mut exposure_settled = true;
                if let Some(halo3) = halo3 {
                    let measured = exposure.collect(gpu);
                    if *shown {
                        halo3.state.meter_exposure(&measured);
                    } else {
                        exposure_settled = halo3.state.snap_exposure(&measured);
                    }
                }
                // Reach's, the same meter over its own exposure surface
                // (`reach::level_frame::exposure_shader`).
                let reach = level.scene.reach.as_ref().filter(|_| level.scene_override.is_none());
                if let Some(reach) = reach {
                    let measured = exposure.collect(gpu);
                    if *shown {
                        reach.meter_exposure(&measured);
                    } else {
                        exposure_settled = reach.snap_exposure(&measured);
                    }
                }
                // Halo 4's and H2AMP's (H4-EXPOSURE), over their own surface
                // and `calculate_new_value` (`games::halo4::exposure`).
                let halo4 = level.scene.halo4.as_ref().filter(|_| level.scene_override.is_none());
                if let Some(halo4) = halo4 {
                    let measured = exposure.collect(gpu);
                    if *shown {
                        halo4.meter_exposure(&measured);
                    } else {
                        exposure_settled = halo4.snap_exposure(&measured);
                    }
                }
                // Shown only once a frame leaves nothing out (POP-IN): until
                // then each frame also asks for every cluster's draws.
                let stats = super::present::gated_level_frame(
                    gpu,
                    &level.frame,
                    scene,
                    &level.visible,
                    level.warm.as_deref(),
                    caches,
                    &camera_view,
                    encoder,
                    targets,
                    warm_targets.unwrap_or(targets),
                    Arc::as_ptr(&level.scene) as usize,
                    gate,
                    super::object_view::submit_through,
                );
                *shown = gate.shown() && (*shown || exposure_settled);
                if *shown {
                    *pictured = true;
                    *held = None;
                }
                if let Some(report) = &level.gate {
                    *report.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = gate.report();
                }
                if (halo3.is_some() || reach.is_some() || halo4.is_some_and(|h| h.exposure_stages.is_some()))
                    && let Some(texture) = crate::app::model_preview::next::games::halo3::exposure::exposure_texture(gpu, caches, &level.frame, targets.size)
                {
                    exposure.copy(gpu, encoder, &texture);
                }
                if !level.overlay.lines.is_empty() {
                    overlay
                        .get_or_insert_with(|| blam_render::render::render_debug::OverlayRenderer::new(gpu, targets.depth.format))
                        .draw(gpu, encoder, targets, &camera_view, &level.overlay);
                }
                // The labels' depth test: earlier frames' answers go to their
                // views, then this frame's is recorded.
                if let Some(probe) = label_probe.as_mut() {
                    probe.collect(gpu);
                }
                if let Some(request) = &level.label_probe {
                    label_probe
                        .get_or_insert_with(|| crate::app::model_preview::next::overlay::occlusion::LabelProbe::new(gpu))
                        .probe(gpu, encoder, targets, &camera_view, request);
                }
                super::object_view::submit_through(gpu, encoder);
                stats
            });
            caches.set_owner(None);
            caches.set_view(None);
            match drawn {
                Ok(stats) => {
                    caches.end_frame();
                    report(super::object_view::frame_problems(&stats));
                    self.last_stats = Some(stats);
                    self.last_level_time = Some(drawn_at);
                }
                Err(error) => {
                    report(Some(format!("the level could not be drawn: {error}")));
                    self.level_failures.insert(call.view, error.to_string());
                }
            }
            return;
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("next host scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view.targets.hdr.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.05, g: 0.06, b: 0.08, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view.targets.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: self.depth_format.has_stencil_aspect().then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.scene);
            pass.set_bind_group(0, &view.scene_group, &[]);
            pass.draw(0..36, 0..SCENE_INSTANCES);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("next host tone map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view.targets.ldr.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.tonemap);
            pass.set_bind_group(0, &view.tonemap_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Make sure view `id` has targets of `size_px` (clamped to the device),
    /// letting go of views not drawn for a while, and mark it drawn in
    /// `frame_nr`. False when nothing can be drawn: the pipelines or a
    /// view's targets failed.
    fn ensure_view(&mut self, id: u64, size_px: [u32; 2], frame_nr: u64, owner: Option<u64>) -> bool {
        if self.pipelines.is_err() || self.target_failure.is_some() {
            return false;
        }
        // Views not drawn for a while let go of their targets.
        self.views.retain(|_, view| view.last_frame + VIEW_KEEP_FRAMES >= frame_nr);
        self.forget_gone_views();
        let (Ok(pipelines), None) = (&self.pipelines, &self.target_failure) else {
            return false;
        };
        let max = self.gpu.limits.max_texture_dimension_2d.max(1);
        let size = [size_px[0].clamp(1, max), size_px[1].clamp(1, max)];
        if self.views.get(&id).is_none_or(|view| view.targets.size != size) {
            match with_error_scope(&self.gpu, || self.make_view(pipelines, size)) {
                Ok(mut view) => {
                    // A resize keeps the view's read-backs in flight.
                    if let Some(old) = self.views.remove(&id) {
                        view.exposure = old.exposure;
                        view.label_probe = old.label_probe;
                    }
                    self.views.insert(id, view);
                }
                Err(error) => {
                    self.target_failure = Some(error.to_string());
                    self.views.clear();
                    return false;
                }
            }
        }
        match self.views.get_mut(&id) {
            Some(view) => {
                view.last_frame = frame_nr;
                view.owner = owner;
                true
            }
            None => false,
        }
    }

    /// Render an object view's draws (SW-1, `object_view`) into view
    /// `view`'s targets on `encoder`, each draw's stages registered the first
    /// time it draws, and write what the frame did to the object's report.
    /// A draw that met a validation error draws no more; another model's
    /// draws are not stopped by it.
    pub(in crate::app::model_preview) fn prepare_object(&mut self, object: &ObjectFrame, view: u64, size_px: [u32; 2], frame_nr: u64, owner: Option<u64>, encoder: &mut wgpu::CommandEncoder) {
        self.release_queued();
        if !self.ensure_view(view, size_px, frame_nr, owner) {
            object.set_report(None, Some(self.failure().unwrap_or("the view's targets could not be made").to_owned()), 0);
            return;
        }
        if let Some(failure) = self.failed_draws.get(&object.draws_id) {
            object.set_report(None, Some(failure.clone()), 0);
            return;
        }
        let gpu = &self.gpu;
        let caches = self.caches.get_or_insert_with(|| new_caches(gpu, self.repaint.as_ref(), self.decoders));
        // Its stages are the tab's, as what its frame takes is.
        caches.set_owner(owner);
        if self.registered_draws.insert(object.draws_id) {
            for draw in object.draws.iter() {
                draw.register(&mut caches.shaders);
            }
        }
        // The loading card counts the model's shaders from what the cache
        // held before its first frame (`present`).
        if let Some(targets) = self.views.get_mut(&view) {
            targets.gate.count_shaders_from(object.frame.geometry_id as usize, caches.pipelines.len());
        }
        let Some(targets) = self.views.get(&view).map(|view| &view.targets) else {
            caches.set_owner(None);
            return;
        };
        caches.set_view(Some(view));
        // A draw that panics is caught, as the GL preview caught one
        // (`model_gl_failure`): unwinding through egui's paint would take
        // the app down. Its error scopes pop as they unwind; what it
        // recorded on egui's encoder is dropped unsubmitted, a fresh
        // encoder in its place; and its draws draw no more.
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with_error_scope(gpu, || draw_object(gpu, object, caches, encoder, targets))));
        let drawn = match drawn {
            Ok(drawn) => drawn.map_err(|error| error.to_string()),
            Err(panic) => {
                *encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("object view") });
                Err(format!("drawing this panicked: {}", crate::app::shell::worker::panic_detail(panic.as_ref())))
            }
        };
        caches.set_view(None);
        caches.set_owner(None);
        // Shown once a frame of these draws leaves nothing out (POP-IN):
        // until then the view's loading card.
        if let (Ok(stats), Some(targets)) = (&drawn, self.views.get_mut(&view)) {
            targets.gate.note(object.frame.geometry_id as usize, stats, None, true, caches.pipelines.pending(), caches.textures.pending());
            targets.gate.note_shaders(caches.pipelines.len(), caches.pipelines.pending());
            targets.shown = targets.gate.shown();
        }
        match drawn {
            Ok(stats) => {
                caches.end_frame();
                object.set_report(Some(stats.clone()), None, caches.pipelines.pending());
                object.set_shown(self.views.get(&view).is_some_and(|v| v.shown));
                if let Some(v) = self.views.get(&view) {
                    object.set_shaders(v.gate.report().shaders);
                }
                self.object_stats.insert(view, stats);
            }
            Err(failure) => {
                object.set_report(None, Some(failure.clone()), 0);
                self.failed_draws.insert(object.draws_id, failure);
            }
        }
    }

    /// The views with targets alive.
    #[cfg(test)]
    pub fn view_ids(&self) -> Vec<u64> {
        self.views.keys().copied().collect()
    }

    /// Whether the pipelines the caches were asked for are all built.
    #[cfg(test)]
    pub fn pipelines_idle(&self) -> bool {
        self.pipelines_pending() == 0
    }

    /// Draw `view`'s LDR target into egui's pass, over the viewport egui set
    /// for the callback.
    pub fn paint(&self, view: u64, render_pass: &mut wgpu::RenderPass<'static>) {
        let (Ok(pipelines), None) = (&self.pipelines, &self.target_failure) else {
            return;
        };
        let Some(view) = self.views.get(&view) else {
            return;
        };
        // A level still building shows nothing of itself (POP-IN): the
        // picture held from the level before it, else the panel's loading
        // card, painted under the view.
        let group = match (&view.held, view.shown) {
            (_, true) => &view.blit_group,
            (Some(held), false) => &held.group,
            (None, false) => return,
        };
        render_pass.set_pipeline(&pipelines.blit);
        render_pass.set_bind_group(0, group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

/// The callback for egui's painter: `view` drawn into `rect`.
pub fn paint_callback(rect: eframe::egui::Rect, call: ViewCallback) -> eframe::egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_uniforms_are_the_size_the_layout_declares() {
        let uniforms = SceneUniforms { view_proj: [0.0; 16], eye: [0.0; 4], light: [0.0; 4] };
        assert_eq!(uniforms.bytes().len() as u64, SCENE_UNIFORM_BYTES);
    }

    fn level(time: f32) -> Arc<LevelScene> {
        use crate::app::model_preview::next::level::debug_frame::LevelWalk;
        let mut scene = Scene::default();
        scene.constants.view.time = time;
        Arc::new(LevelScene {
            scene,
            meshes: Vec::new(),
            origins: Vec::new(),
            material_base: Vec::new(),
            cluster_counts: Vec::new(),
            bucket_instances: Default::default(),
            halo3: None,
            reach: None,
            halo4: None,
            halo2: None,
            ce: None,
            walk: LevelWalk::default(),
            cloth: Default::default(),
        })
    }

    fn frame_at(scene: &Arc<LevelScene>, time: f32) -> LevelFrame {
        LevelFrame {
            scene: Arc::clone(scene),
            frame: crate::app::model_preview::next::level::debug_frame::debug_frame(Default::default()),
            visible: VisibleSet::default(),
            camera: FlyingCamera::default(),
            time,
            overlay: Default::default(),
            scene_override: None,
            label_probe: None,
            warm: None,
            gate: None,
            problems: None,
        }
    }

    /// The level's own scene draws at its own time (no copy); another time
    /// draws the view's copy with that time, kept and retimed while the
    /// level stays, made again for a new level.
    #[test]
    fn a_level_draws_at_its_moment() {
        let first = level(0.0);
        let mut held = None;
        let own = frame_at(&first, 0.0);
        assert!(std::ptr::eq(timed_scene(&mut held, &own), &first.scene), "time 0: the level's own scene");
        assert!(held.is_none(), "no copy at the level's own time");
        let later = frame_at(&first, 2.5);
        assert_eq!(timed_scene(&mut held, &later).constants.view.time, 2.5);
        let copy = held.as_ref().map(|(_, s)| s as *const Scene).expect("a copy");
        assert_eq!(first.scene.constants.view.time, 0.0, "the level itself is untouched");
        let again = frame_at(&first, 4.0);
        let drawn = timed_scene(&mut held, &again);
        assert_eq!(drawn.constants.view.time, 4.0);
        assert!(std::ptr::eq(drawn, copy), "the same level keeps its copy");
        // Control: a new level makes a new copy at its own moment.
        let second = level(0.0);
        let other = frame_at(&second, 4.0);
        assert_eq!(timed_scene(&mut held, &other).constants.view.time, 4.0);
        assert!(held.as_ref().is_some_and(|(scene, _)| Arc::ptr_eq(scene, &second)));
    }

    #[test]
    fn the_viewport_shader_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("the viewport's WGSL parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("the viewport's WGSL validates");
    }
}

/// The live level clock through the panel as the app runs it (F11-CLOCK; the
/// user's case: riverworld held still with Animate ticked). `draw_panel` runs
/// pass after pass under egui and egui-wgpu, each pass at a later egui time,
/// with riverworld loaded into the tab's state and the camera over its
/// water; each pass is painted as eframe paints (the callbacks' `prepare`,
/// then egui's pass). With Animate off (the control, which must hold) two
/// passes half a second apart draw the same moment and the same picture;
/// with Animate on the panel's clock reaches the executor (the view time the
/// level frame drew at follows the egui time) and the view's picture changes
/// between two moments 2.5 s apart.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod panel_clock {
    use std::sync::{Arc, PoisonError};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use eframe::egui_wgpu;

    use super::ViewportResources;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::GpuTexture;
    use crate::app::model_preview::next::host::panel::{LevelView, LevelViewInner, PanelTag, draw_panel};
    use crate::app::model_preview::next::host::state::{install_on, with_tab_state};
    use crate::app::model_preview::next::level::debug_frame::engine_point;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::render_instance::DrawableTags;
    use crate::core::game::GameId;

    /// egui's surface here, as the app's on Metal is a gamma-space target.
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const SCREEN: [u32; 2] = [800, 520];
    /// The longest the level may take to land its pipelines.
    const SETTLE: Duration = Duration::from_secs(240);
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";
    /// The tab's key: the panel keeps its state in egui memory by it.
    const KEY: &str = "panel-clock-riverworld";

    struct Harness {
        ctx: egui::Context,
        gpu: &'static Gpu,
        renderer: egui_wgpu::Renderer,
        screen: GpuTexture,
        /// egui's time at the last pass, seconds.
        time: f64,
    }

    impl Harness {
        fn new(gpu: &'static Gpu) -> Self {
            let ctx = egui::Context::default();
            let resources = install_on(&ctx, gpu.clone(), FORMAT);
            assert!(resources.failure().is_none(), "the host's pipelines: {:?}", resources.failure());
            let mut renderer = egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
            renderer.callback_resources.insert(resources);
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("panel clock screen"),
                size: wgpu::Extent3d { width: SCREEN[0], height: SCREEN[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let screen = GpuTexture { texture, view, format: FORMAT, size: [SCREEN[0], SCREEN[1], 1], mips: 1 };
            Self { ctx, gpu, renderer, screen, time: 0.0 }
        }

        /// One pass of the panel `step` seconds of egui time after the last,
        /// painted as eframe paints.
        fn pass(&mut self, tag: &PanelTag<'_>, step: f64) {
            self.pass_with(step, |ui| draw_panel(ui, tag, None));
        }

        /// One pass drawing `draw` in the central panel, `step` seconds of
        /// egui time after the last, painted as eframe paints.
        fn pass_with(&mut self, step: f64, mut draw: impl FnMut(&mut egui::Ui)) {
            self.time += step;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(SCREEN[0] as f32, SCREEN[1] as f32))),
                time: Some(self.time),
                focused: true,
                ..Default::default()
            };
            let output = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| draw(ui));
            });
            let gpu = self.gpu;
            for (id, deltas) in &output.textures_delta.set {
                for delta in deltas {
                    self.renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
                }
            }
            let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SCREEN, pixels_per_point: output.pixels_per_point };
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("panel clock") });
            let mut buffers = self.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel clock egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.screen.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let mut pass = pass.forget_lifetime();
                self.renderer.render(&mut pass, &jobs, &screen);
            }
            buffers.push(encoder.finish());
            gpu.queue.submit(buffers);
            gpu.wait_idle();
            for id in &output.textures_delta.free {
                self.renderer.free_texture(id);
            }
        }

        fn resources(&self) -> &ViewportResources {
            self.renderer.callback_resources.get::<ViewportResources>().expect("the host's resources")
        }

        fn resources_mut(&mut self) -> &mut ViewportResources {
            self.renderer.callback_resources.get_mut::<ViewportResources>().expect("the host's resources")
        }

        /// Run `f` on the tab's level state, as the panel keeps it.
        fn inner<R>(&self, f: impl FnOnce(&mut LevelViewInner) -> R) -> R {
            let view = with_tab_state::<LevelView, _>(&self.ctx, KEY, |view| view.clone());
            let mut inner = view.0.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut inner)
        }

        /// Passes a sixtieth of a second apart until the level frame drew
        /// everything with no pipeline pending.
        fn settle(&mut self, tag: &PanelTag<'_>) {
            let started = Instant::now();
            loop {
                self.pass(tag, 1.0 / 60.0);
                assert!(self.resources().level_failure().is_none(), "the level failed: {:?}", self.resources().level_failure());
                if self.resources().level_settled() {
                    return;
                }
                assert!(started.elapsed() < SETTLE, "the level never settled: {:?}", self.resources().last_stats());
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The level view's LDR target and the view time it was drawn at.
        fn view(&self) -> (Vec<u8>, f32) {
            let ids = self.resources().view_ids();
            assert_eq!(ids.len(), 1, "one level view");
            let targets = self.resources().targets(ids[0]).expect("the view's targets");
            let time = self.resources().last_level_time().expect("a level frame drew");
            (read_back_rgba8(self.gpu, &targets.ldr), time)
        }
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x != y).count()
    }

    #[test]
    fn the_panels_clock_moves_the_level_and_animate_off_holds_it() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("the_panels_clock_moves_the_level_and_animate_off_holds_it") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded: Arc<LoadedLevel> = load_level(request).expect("riverworld loads");
        let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
        let tag = PanelTag {
            key: KEY,
            display_path: "levels/multi/riverworld/riverworld.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        // Cameras over the first water instances, as the level clock's own
        // test places them: their bounds' centre, 6 units back along −x and
        // 1.5 up, looking a little down.
        let scene = &loaded.scene.scene;
        let water: Vec<usize> = (0..scene.instances.len()).filter(|&i| scene.instances[i].tags.intersects(DrawableTags::WATER)).collect();
        println!("riverworld: {} water instances of {}", water.len(), scene.instances.len());
        assert!(!water.is_empty(), "riverworld has water");
        let cameras: Vec<FlyingCamera> = water
            .iter()
            .take(3)
            .map(|&i| {
                let instance = &scene.instances[i];
                let at = scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform).center();
                FlyingCamera { position: engine_point([at[0] - 6.0, at[1], at[2] + 1.5]), yaw: 0.0, pitch: -0.24, fov_y: 1.2, speed: 1.0 }
            })
            .collect();

        let mut harness = Harness::new(gpu);
        // The tab with the level loaded, as the panel holds it once its load
        // job has finished.
        harness.inner(|inner| {
            inner.started = true;
            inner.loaded = Some(Arc::clone(&loaded));
        });
        let mut best = 0;
        for camera in &cameras {
            // Animate off: the clock holds while the pipelines land.
            harness.inner(|inner| {
                inner.paused = true;
                inner.camera = Some((loaded.id, *camera));
            });
            harness.settle(&tag);
            // Halo 3's auto exposure keeps metering with Animate off, as the
            // game's does (the clock holds, the meter does not). After a
            // camera move it closes on the new view's target by
            // 0.05·distance² a surface, the game's own creep, for minutes.
            // Steps of under 1e-4 stops still move a handful of pixels by
            // more than a level (6–11 at the third camera, against 0 at the
            // first two, whose exposure is fixed) [inferred: roundings in
            // the 8-bit accumulation target, carried out by the tone curve
            // and bloom]. What this test
            // holds is the clock: once the meter is near its target, the
            // exposure is held where it is, as the game's own auto-exposure
            // lock holds it, for the two held pictures.
            let stops = || loaded.scene.halo3.as_ref().map_or(0.0, |h| h.state.view().camera_fx.stops());
            let (mut metered, mut still) = (0, 0);
            while still < 3 {
                let before = stops();
                harness.pass(&tag, 0.0);
                metered += 1;
                still = if (stops() - before).abs() < 1e-3 { still + 1 } else { 0 };
                assert!(metered < 2000, "the exposure meter is still adapting after {metered} passes ({} stops)", stops());
            }
            // Control: two held pictures with the meter running.
            harness.pass(&tag, 0.5);
            let (running_a, _) = harness.view();
            let running_stops_a = stops();
            harness.pass(&tag, 0.5);
            let (running_b, _) = harness.view();
            let running_stops_b = stops();
            let running = differing(&running_a, &running_b);
            let lock = |held: bool| {
                if let Some(halo3) = loaded.scene.halo3.as_ref() {
                    let mut fx = halo3.state.view().camera_fx;
                    if held && fx.exposure.auto {
                        fx.exposure.stops = fx.stops();
                        fx.exposure.auto = false;
                        halo3.state.set_camera_fx(fx);
                        return true;
                    }
                    if !held && !fx.exposure.auto {
                        fx.exposure.auto = true;
                        halo3.state.set_camera_fx(fx);
                    }
                }
                false
            };
            let locked = lock(true);
            harness.pass(&tag, 0.5);
            let (held_a, held_at_a) = harness.view();
            let stops_a = stops();
            harness.pass(&tag, 0.5);
            let (held_b, held_at_b) = harness.view();
            let stops_b = stops();
            if locked {
                lock(false);
            }
            println!(
                "  exposure near its target after {metered} passes; meter running: {running_stops_a} then {running_stops_b} stops, {running} px differ; held at {stops_a} and {stops_b} stops (locked {locked})"
            );
            assert_eq!(stops_a.to_bits(), stops_b.to_bits(), "the held pictures share one exposure");
            let held = differing(&held_a, &held_b);
            // Animate on: the clock runs by egui's time, at most a quarter
            // of a second a pass.
            harness.inner(|inner| inner.paused = false);
            harness.pass(&tag, 0.25);
            if !harness.resources().level_settled() {
                harness.settle(&tag);
            }
            let (early, early_at) = harness.view();
            for _ in 0..10 {
                harness.pass(&tag, 0.25);
            }
            if !harness.resources().level_settled() {
                harness.settle(&tag);
            }
            let (late, late_at) = harness.view();
            let clock = harness.inner(|inner| inner.clock.time);
            let moved = differing(&early, &late);
            println!(
                "  camera {:?}: Animate off {held_at_a} s and {held_at_b} s, {held} px differ; Animate on {early_at} s to {late_at} s (clock {clock} s), {moved} px differ",
                camera.position
            );
            assert_eq!(held_at_a, held_at_b, "Animate off: the clock holds");
            assert!(held <= 4, "Animate off: one moment drawn twice must agree ({held} px; the level gates allow 4; exposure {stops_a} then {stops_b} stops)");
            // The control is reported, not asserted: the meter may land on
            // the same value twice (no surface back between the passes).
            if running_stops_a != running_stops_b {
                println!("  control: the running meter moved {} stops and {running} px", running_stops_b - running_stops_a);
            }
            assert!(late_at - early_at >= 2.4, "Animate on: the panel's clock must reach the level frame ({early_at} s to {late_at} s)");
            assert_eq!(late_at, clock, "the level frame draws at the panel's clock");
            best = best.max(moved);
        }
        assert!(best >= 100, "riverworld's picture does not move with the panel's clock (best {best} px)");
    }
    /// Round 16b (the owner's report, riverworld): an edit the scene cannot
    /// patch reloads the level, and on release the loading card flashed
    /// before the edit showed. The reloaded level (another load of the same
    /// scenario, a new level as the panel's poll takes it) is drawn in the
    /// same view: until its gate opens the view keeps the last picture it
    /// showed, so every pass's screen is the settled one's. Control: the
    /// first load of a fresh view has nothing to hold and shows the card.
    #[test]
    fn a_reloaded_level_keeps_the_last_picture_till_it_is_whole() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("a_reloaded_level_keeps_the_last_picture_till_it_is_whole") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = || LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
        let tag = PanelTag {
            key: KEY,
            display_path: "levels/multi/riverworld/riverworld.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        let first: Arc<LoadedLevel> = load_level(request()).expect("riverworld loads");
        let camera = first.start_camera();
        let show = |harness: &Harness, loaded: &Arc<LoadedLevel>| {
            harness.inner(|inner| {
                inner.started = true;
                inner.paused = true;
                inner.loaded = Some(Arc::clone(loaded));
                inner.camera = Some((loaded.id, camera));
            });
        };
        let screen = |harness: &Harness| read_back_rgba8(harness.gpu, &harness.screen);
        let shown = |harness: &Harness| harness.inner(|inner| inner.gate_report().is_some_and(|r| r.shown));

        let mut harness = Harness::new(gpu);
        show(&harness, &first);
        // Control: a fresh view's first pass shows the card, not a picture.
        harness.pass(&tag, 0.0);
        let card = screen(&harness);
        assert!(!shown(&harness), "the first pass of a fresh view is not whole");
        harness.settle(&tag);
        let opened = Instant::now();
        while !shown(&harness) {
            harness.pass(&tag, 0.0);
            assert!(opened.elapsed() < SETTLE, "the first level never opened its gate");
        }
        harness.pass(&tag, 0.0);
        let settled = screen(&harness);
        harness.pass(&tag, 0.0);
        let again = differing(&settled, &screen(&harness));
        let pixels = settled.len() / 4;
        let card_px = differing(&card, &settled);
        println!("riverworld: the card differs from the settled picture in {card_px} of {pixels} px; two settled passes in {again}");
        assert!(card_px > pixels / 4, "control: the card is told from the picture ({card_px} of {pixels} px)");

        // The reload, as the panel's poll takes it. The caches go with
        // it, so its first passes are not whole (its pipelines and textures
        // build again), as a reload's are when its draws are new: with
        // everything cached, the reloaded level opens its gate on its first
        // pass and nothing is held.
        let reloaded: Arc<LoadedLevel> = load_level(request()).expect("riverworld loads again");
        harness.resources_mut().caches = None;
        assert_ne!(reloaded.id, first.id);
        show(&harness, &reloaded);
        let started = Instant::now();
        let mut waited = 0;
        loop {
            harness.pass(&tag, 0.0);
            let now = differing(&settled, &screen(&harness));
            if shown(&harness) {
                break;
            }
            waited += 1;
            assert!(now <= again.max(pixels / 100), "pass {waited} of the reload: {now} of {pixels} px differ from the held picture (the card differs in {card_px})");
            assert!(started.elapsed() < SETTLE, "the reloaded level never opened its gate");
        }
        println!("riverworld: the reloaded level waited {waited} passes behind the held picture");
        assert!(waited > 0, "the reload's gate opened at once: nothing was held, the case is not tested");
    }

    /// Closing a tab frees all it held. Two guardian tabs, each its own
    /// load, drawn side by side; closing the first (by the app's path, the
    /// tab gone from the open set) lets its level go (its `Arc`'s count is
    /// zero), drops its view and its own meshes, while the second tab, the
    /// control, keeps its level, view and every shared texture, stage and
    /// pipeline, and draws again making nothing new. Closing the second too
    /// leaves the caches as a fresh renderer's.
    #[test]
    fn closing_a_tab_frees_its_level_and_its_caches_and_keeps_the_other_tabs() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use super::super::state::{free_closed_tabs, holds_tab, tab_owner};
        const A: &str = "free-tab-guardian-a";
        const B: &str = "free-tab-guardian-b";
        const GUARDIAN: &str = "levels\\multi\\guardian\\guardian";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let name = "closing_a_tab_frees_its_level_and_its_caches_and_keeps_the_other_tabs";
        let Some(gpu) = blam_render::harness::device::gpu_for(name) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let load = || {
            load_level(LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo3,
                definitions_root: definitions.clone(),
                scenario: GUARDIAN.to_owned(),
                document: None,
                selection: None,
            })
            .expect("guardian loads")
        };
        let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
        let tag = |key| PanelTag {
            key,
            display_path: "levels/multi/guardian/guardian.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        let (tag_a, tag_b) = (tag(A), tag(B));
        let mut harness = Harness::new(gpu);
        let baseline = ResourceCaches::new(gpu, Budget::default()).sizes();
        // Each tab with its own load, as the panel holds it once its job
        // has finished; only the tabs hold the levels.
        let (level_a, level_b) = (load(), load());
        let (weak_a, weak_b) = (Arc::downgrade(&level_a), Arc::downgrade(&level_b));
        let (scene_a, scene_b) = (Arc::downgrade(&level_a.scene), Arc::downgrade(&level_b.scene));
        for (key, level) in [(A, level_a), (B, level_b)] {
            let view = with_tab_state::<LevelView, _>(&harness.ctx, key, |view| view.clone());
            let mut inner = view.0.lock().unwrap_or_else(PoisonError::into_inner);
            inner.started = true;
            inner.paused = true;
            inner.loaded = Some(level);
        }
        let (owner_a, owner_b) = (tab_owner(&harness.ctx, A), tab_owner(&harness.ctx, B));
        let both = |ui: &mut egui::Ui| {
            ui.columns(2, |columns| {
                draw_panel(&mut columns[0], &tag_a, None);
                draw_panel(&mut columns[1], &tag_b, None);
            });
        };
        let started = Instant::now();
        loop {
            harness.pass_with(1.0 / 60.0, both);
            assert!(harness.resources().level_failure().is_none(), "{:?}", harness.resources().level_failure());
            if harness.resources().level_settled() {
                break;
            }
            assert!(started.elapsed() < SETTLE, "the two views never settled");
            std::thread::sleep(Duration::from_millis(20));
        }
        // One more pass, every pipeline built: both views' frames whole.
        harness.pass_with(1.0 / 60.0, both);
        let drawn = harness.resources().cache_sizes().expect("the caches");
        println!("two tabs: {drawn:?}; views {} and {}", harness.resources().views_of(owner_a), harness.resources().views_of(owner_b));
        assert_eq!((harness.resources().views_of(owner_a), harness.resources().views_of(owner_b)), (1, 1));
        assert!(drawn.meshes > baseline.meshes && drawn.pipelines > baseline.pipelines && drawn.textures > baseline.textures);

        // Close A: the app's per-frame pass finds it no longer open.
        free_closed_tabs(&harness.ctx, |key| key == B);
        harness.resources_mut().release_queued();
        assert!(!holds_tab(&harness.ctx, A) && holds_tab(&harness.ctx, B));
        assert_eq!(weak_a.strong_count(), 0, "the closed tab's level is still held");
        assert_eq!(scene_a.strong_count(), 0, "the closed tab's scene is still held");
        assert!(weak_b.strong_count() > 0 && scene_b.strong_count() > 0, "the control: the open tab keeps its level");
        assert_eq!(harness.resources().views_of(owner_a), 0, "the closed tab's view is dropped");
        assert_eq!(harness.resources().views_of(owner_b), 1, "the control: the open tab keeps its view");
        let after_a = harness.resources().cache_sizes().expect("the caches");
        println!("A closed: {after_a:?}");
        assert!(after_a.meshes < drawn.meshes, "the closed tab's own meshes go");
        assert!(after_a.meshes > baseline.meshes, "the control: the open tab's meshes stay");
        // Same level, same camera: what both drew with (textures by tag,
        // stages by source, pipelines by key) stays for the open tab; only
        // what A's own load made (images keyed by their address) may go.
        for (kind, left, before, base) in [
            ("textures", after_a.textures, drawn.textures, baseline.textures),
            ("stages", after_a.stages, drawn.stages, baseline.stages),
            ("pipelines", after_a.pipelines, drawn.pipelines, baseline.pipelines),
        ] {
            assert!(left <= before && left > base, "{kind}: {left} left of {before} (baseline {base})");
        }
        // B draws on, making nothing again: all it uses was kept.
        // In its own column, as before: the same view, the same size.
        harness.pass_with(1.0 / 60.0, |ui| ui.columns(2, |columns| draw_panel(&mut columns[1], &tag_b, None)));
        assert!(harness.resources().level_settled(), "the open tab draws whole at once");
        assert_eq!(harness.resources().cache_sizes(), Some(after_a), "the open tab's resources were all kept");

        // Close B too: back to a fresh renderer's caches.
        free_closed_tabs(&harness.ctx, |_| false);
        harness.resources_mut().release_queued();
        assert_eq!(weak_b.strong_count(), 0, "the last tab's level is still held");
        assert_eq!(scene_b.strong_count(), 0, "the last tab's scene is still held");
        assert_eq!(harness.resources().view_count(), 0);
        assert_eq!(harness.resources().cache_sizes(), Some(baseline), "the caches return to their baseline");
        assert_eq!(harness.resources().pipelines_pending(), 0);
    }
}

/// A draw that panics in the object view, as the GL preview's
/// `model_gl_failure` caught one: in the paint callback (its frame) and on
/// the UI thread (its bake), reported, not drawn again, and egui's encoder
/// left fit to submit.
#[cfg(test)]
mod draw_panics {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use super::ViewportResources;
    use blam_render::render::render::ModelGpuFrame;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::with_error_scope;
    use crate::app::model_preview::next::host::object_view::{FrameReport, ObjectDraw, ObjectFrame, bake_draws};
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::FrameDesc;

    /// Where a test draw panics, if anywhere.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Panics {
        Never,
        /// In `frame_desc`, inside the paint callback's `prepare`.
        InFrame,
        /// In `bake`, on the UI thread.
        InBake,
    }

    /// A draw with no stages that panics where `panics` says; how many
    /// frames it described.
    struct Panicky {
        scene: Scene,
        panics: Panics,
        described: AtomicUsize,
    }

    impl Panicky {
        fn new(panics: Panics) -> Arc<Self> {
            Arc::new(Self { scene: Scene::default(), panics, described: AtomicUsize::new(0) })
        }
    }

    impl ObjectDraw for Panicky {
        fn name(&self) -> &'static str {
            "panicky"
        }
        fn scene(&self) -> &Scene {
            &self.scene
        }
        fn visible(&self) -> VisibleSet {
            VisibleSet::default()
        }
        fn register(&self, _cache: &mut ShaderCache) {}
        fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {
            assert!(self.panics != Panics::InBake, "a test draw's bake panicked");
        }
        fn frame_desc(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            self.described.fetch_add(1, Ordering::Relaxed);
            assert!(self.panics != Panics::InFrame, "a test draw's frame panicked");
            FrameDesc { targets: Vec::new(), stages: Vec::new(), shaders: Vec::new() }
        }
        fn notes(&self) -> &[String] {
            &[]
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn test_frame() -> Arc<ModelGpuFrame> {
        use crate::app::model_preview::data::{model_preview_data};
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::state::ModelPreviewState;
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel::default(), Vec::new());
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(32.0, 32.0));
        Arc::new(build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]))
    }

    /// GPU: a draw whose frame panics in the paint callback reports
    /// "drawing this panicked" with the panic's words, is described once
    /// over two frames (not drawn again), and egui's encoder after it
    /// submits with no validation error. The control: the same draw not
    /// panicking reports no failure and is described each frame.
    #[test]
    fn a_draw_that_panics_is_reported_and_not_drawn_again() {
        let Some(gpu) = blam_render::harness::device::gpu_for("a_draw_that_panics_is_reported_and_not_drawn_again") else { return };
        let size = [32u32, 32];
        let frame = test_frame();
        for (view, panics) in [(1u64, Panics::InFrame), (2, Panics::Never)] {
            let mut resources = ViewportResources::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
            let draw = Panicky::new(panics);
            let object = ObjectFrame {
                draws: Arc::from(vec![Arc::clone(&draw) as Arc<dyn ObjectDraw>]),
                draws_id: 0xd7a1_0000 + view,
                frame: Arc::clone(&frame),
                view: View { size, ..View::default() },
                report: Arc::new(Mutex::new(FrameReport::default())),
                snapshot: None,
            };
            for frame_nr in 1..=2 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("egui's, in the test") });
                resources.prepare_object(&object, view, size, frame_nr, None, &mut encoder);
                let submitted = with_error_scope(gpu, || gpu.queue.submit([encoder.finish()]));
                assert!(submitted.is_ok(), "egui's encoder submits after the draw ({panics:?}): {submitted:?}");
            }
            let failure = object.report.lock().unwrap_or_else(PoisonError::into_inner).failure.clone();
            let described = draw.described.load(Ordering::Relaxed);
            if panics == Panics::InFrame {
                assert!(
                    failure.as_deref().is_some_and(|failure| failure.starts_with("drawing this panicked") && failure.contains("a test draw's frame panicked")),
                    "the panic is reported: {failure:?}"
                );
                assert_eq!(described, 1, "a draw that panicked is not drawn again");
            } else {
                assert_eq!(failure, None, "the control reports nothing");
                assert_eq!(described, 2, "the control draws each frame");
            }
        }
    }

    /// A bake that panics on the UI thread is caught and said with the
    /// panic's words; the control, a bake that does not, is `Ok`.
    #[test]
    fn a_bake_that_panics_is_caught() {
        let frame = test_frame();
        let draws = |panics| vec![Panicky::new(Panics::Never) as Arc<dyn ObjectDraw>, Panicky::new(panics)];
        let failed = bake_draws(&draws(Panics::InBake), &frame, [32, 32]);
        assert!(
            failed.as_ref().is_err_and(|failure| failure.starts_with("drawing this panicked") && failure.contains("a test draw's bake panicked")),
            "{failed:?}"
        );
        assert_eq!(bake_draws(&draws(Panics::Never), &frame, [32, 32]), Ok(()), "the control");
    }
}
