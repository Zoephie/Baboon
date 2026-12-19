//! Drawing a [`HudScene`] with wgpu, inside egui's own render pass: each
//! widget a quad whose corners the vertex stage moves onto the virtual
//! screen, bends through the curvature and fits to the safe area, then
//! shades with the widget's pass ([`HudPass`]).
//!
//! `prepare` writes every quad's uniforms and mesh into the view's buffers
//! and makes what a draw binds; `paint` replays the draws. The pipelines,
//! textures and samplers are shared by every HUD view (kept in egui-wgpu's
//! `CallbackResources`); each view (a tab's preview) has its own buffers.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use super::layout::{curvature_basis, safe_area};
use super::pass::{BITMAPS_PASS, HUD_BLOCK_BYTES, HudPass, HudVertex};
use super::scene::{Blend, HudQuad, HudScene, Look, quad_mesh};
use blam_tags::render_method::AlphaBlendMode;
use blam_sim::bitmaps::bitmap_images::{Image, ImageTexels};
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
use blam_render::rasterizer::rasterizer::Gpu;
use blam_render::rasterizer::rasterizer_errors::with_error_scope;
use crate::app::model_preview::next::host::state::Host;
use blam_shade::interface::{TextureKind, UniformBlock, ValueType};

/// The field of view, in radians, of the sphere Halo 3's shaders are given
/// to draw a widget flat.
const FLAT_SPHERE_FOV: f32 = 0.05;

/// Frames a view's buffers are kept after it was last drawn.
const VIEW_KEEP_FRAMES: u64 = 120;

/// A vertex: its position, its texture coordinate (held to the sprite's
/// edge where an extended border stretches) and a colour, each a 4-vector
/// so a stage reading any width of them reads its first components.
const VERTEX_FLOATS: usize = 12;
const VERTEX_BYTES: u64 = (VERTEX_FLOATS * 4) as u64;

/// One HUD view's paint: what egui hands `prepare` and `paint`.
pub(crate) struct HudCallback {
    /// The view, so its buffers are its own.
    pub(crate) view: u64,
    pub(crate) scene: Arc<HudScene>,
    pub(crate) host: Arc<Host>,
    /// The whole screen, in points: past the window's edges when zoomed in.
    pub(crate) whole: egui::Rect,
    /// The part of it in view, in points.
    pub(crate) clip: egui::Rect,
    /// egui's frame, for letting go of views no longer drawn.
    pub(crate) frame: u64,
}

impl CallbackTrait for HudCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if resources.get::<HudResources>().is_none() {
            resources.insert(HudResources::new(&self.host));
        }
        if let Some(hud) = resources.get_mut::<HudResources>() {
            hud.prepare(self, screen);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(hud) = resources.get::<HudResources>() {
            hud.paint(self.view, render_pass);
        }
    }
}

/// The paint callback for `scene` over `whole`, drawn where `clip` shows.
pub(crate) fn hud_paint_callback(ctx: &egui::Context, view: egui::Id, scene: Arc<HudScene>, whole: egui::Rect, clip: egui::Rect) -> Option<egui::PaintCallback> {
    let host = crate::app::model_preview::next::host::state::host(ctx)?;
    let callback = HudCallback { view: view.value(), scene, host, whole, clip, frame: ctx.cumulative_frame_nr() };
    Some(egui_wgpu::Callback::new_paint_callback(whole, callback))
}

/// A pixel rectangle: left, top, width, height.
type Pixels = [f32; 4];

/// `rect` in pixels, rounded as egui rounds its viewports.
fn pixels(rect: egui::Rect, per_point: f32) -> Pixels {
    let left = (rect.min.x * per_point).round();
    let top = (rect.min.y * per_point).round();
    let right = (rect.max.x * per_point).round();
    let bottom = (rect.max.y * per_point).round();
    [left, top, right - left, bottom - top]
}

/// Maps the whole screen's clip space onto the viewport's: the scale, then
/// the offset (see `pass::HudVertex::clip`).
fn clip_fit(whole: Pixels, viewport: Pixels) -> [f32; 4] {
    let [left, top, width, height] = whole;
    let [view_left, view_top, view_width, view_height] = viewport;
    [
        width / view_width,
        height / view_height,
        (width + 2.0 * (left - view_left)) / view_width - 1.0,
        1.0 - (height + 2.0 * (top - view_top)) / view_height,
    ]
}

/// A quad's draw, as `paint` replays it.
struct Draw {
    pipeline: Arc<wgpu::RenderPipeline>,
    uniforms: Arc<wgpu::BindGroup>,
    /// The pass's own block's offset (when it has one), then the HUD's.
    offsets: Vec<u32>,
    textures: Arc<wgpu::BindGroup>,
    vertices: Range<u32>,
}

/// One view's buffers and its last frame's draws.
struct View {
    uniforms: wgpu::Buffer,
    vertices: wgpu::Buffer,
    /// Each pass's uniform bind group over `uniforms`, by pass
    /// ([`arc_id`]): a pass made again is a new key, so a group made for
    /// another uniform layout is never bound to it.
    groups: HashMap<usize, Arc<wgpu::BindGroup>>,
    draws: Vec<Draw>,
    /// Where it draws, in pixels; `None` when nothing of it is in view.
    viewport: Option<Pixels>,
    last_frame: u64,
}

/// A pass on the GPU, and its pipelines by blend.
struct PassGpu {
    /// What it was made from: a pass of the same key made again (another
    /// kit's, or reloaded) replaces it.
    source: Arc<HudPass>,
    uniform_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    vertex: wgpu::ShaderModule,
    pixel: wgpu::ShaderModule,
    buffers: Vec<wgpu::VertexAttribute>,
    pipelines: HashMap<Blend, Option<Arc<wgpu::RenderPipeline>>>,
    /// Texture bind groups.
    texture_groups: HashMap<TextureGroupKey, Arc<wgpu::BindGroup>>,
}

/// A texture bind group's bitmap (`None`: the blank texture), its
/// sampler ([`Sampling`]), and a Halo 2 shader's own bitmaps. Bitmaps go
/// by the image they were made from ([`arc_id`]), so a re-uploaded one,
/// or another kit's at the same path, gets a group of its own.
type TextureGroupKey = (Option<usize>, Sampling, Option<Arc<str>>);

/// How a quad samples its bitmaps: repeating across or clamped, and
/// magnified crisp or smooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Sampling {
    repeats: bool,
    crisp: bool,
}

/// What identifies a pass or an image on the GPU: the `Arc` it was made
/// from. Every view and kit has its own, so two never share or swap one;
/// the cache keeps the `Arc`, so its address can't be reused while kept.
fn arc_id<T: ?Sized>(arc: &Arc<T>) -> usize {
    Arc::as_ptr(arc).cast::<()>() as usize
}

/// How many frames a pass or bitmap no view drew stays on the GPU.
const GPU_KEEP_FRAMES: u64 = 600;

/// A bitmap on the GPU, and the image it was made from.
struct HudTexture {
    /// What it was made from, kept so the address it's keyed by
    /// ([`arc_id`]) isn't another image's while it's here.
    _image: Arc<Image>,
    view: Option<wgpu::TextureView>,
    /// The last frame a view drew it.
    used: u64,
}

/// A pass made on the GPU (or why it couldn't be), and the last frame a
/// view drew with it.
struct PassEntry {
    made: Result<PassGpu, String>,
    used: u64,
}

/// What every HUD view shares, in egui-wgpu's `CallbackResources`.
pub(crate) struct HudResources {
    gpu: Gpu,
    target: wgpu::TextureFormat,
    /// By the `HudPass` each was made from ([`arc_id`]).
    passes: HashMap<usize, PassEntry>,
    /// By the decoded image each was made from ([`arc_id`]).
    textures: HashMap<usize, HudTexture>,
    /// The frame being prepared, for what it uses.
    frame: u64,
    /// What a quad with no bitmap samples.
    blank: wgpu::TextureView,
    /// By [`Sampling`]: across, clamped to the sprite's edge or repeating
    /// (a sliding window, the compass past north); magnified smooth, as
    /// the game draws, or crisp.
    samplers: HashMap<Sampling, wgpu::Sampler>,
    views: HashMap<u64, View>,
    alignment: u64,
}

/// A bitmap drawn larger than its pixels is smoothed between them, as the
/// game draws it, or with `crisp` shows them as squares (the View menu's
/// Crisp Pixels When Zoomed); drawn smaller, its pixels are averaged
/// through its mip levels, as the game does.
fn sampler(gpu: &Gpu, sampling: Sampling) -> wgpu::Sampler {
    gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("hud sampler"),
        address_mode_u: if sampling.repeats { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge },
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: if sampling.crisp { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear },
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        // (No anisotropic filtering: wgpu allows it only with every filter
        // linear.)
        anisotropy_clamp: 1,
        ..Default::default()
    })
}

impl HudResources {
    fn new(host: &Host) -> Self {
        let gpu = host.gpu.clone();
        let blank = upload(&gpu, 1, 1, wgpu::TextureFormat::Rgba8Unorm, &[vec![255; 4]]);
        Self {
            target: host.target_format,
            passes: HashMap::new(),
            textures: HashMap::new(),
            frame: 0,
            blank,
            samplers: [false, true]
                .into_iter()
                .flat_map(|repeats| [false, true].map(|crisp| Sampling { repeats, crisp }))
                .map(|sampling| (sampling, sampler(&gpu, sampling)))
                .collect(),
            views: HashMap::new(),
            alignment: u64::from(gpu.limits.min_uniform_buffer_offset_alignment).max(16),
            gpu,
        }
    }

    /// The pass a quad draws with, made the first time it is asked for
    /// (`name` for a message if it can't be).
    fn pass(&mut self, name: &str, source: &Arc<HudPass>) -> Option<&mut PassGpu> {
        let frame = self.frame;
        let gpu = &self.gpu;
        let entry = self.passes.entry(arc_id(source)).or_insert_with(|| {
            let made = make_pass(gpu, source);
            if let Err(error) = &made {
                eprintln!("hud preview: {name}: {error}");
            }
            PassEntry { made, used: frame }
        });
        entry.used = frame;
        entry.made.as_mut().ok()
    }

    /// A quad's bitmap on the GPU, uploaded the first time it is asked for.
    fn texture(&mut self, quad: &HudQuad) -> Option<wgpu::TextureView> {
        let image = quad.image.as_ref()?;
        self.texture_of(&image.bitmap)
    }

    /// The bitmap on the GPU, uploaded the first time it is asked for.
    fn texture_of(&mut self, bitmap: &Gen3Bitmap) -> Option<wgpu::TextureView> {
        let (decoded, texels, mips) = bitmap;
        let frame = self.frame;
        let gpu = &self.gpu;
        let texture = self.textures.entry(arc_id(decoded)).or_insert_with(|| HudTexture {
            _image: Arc::clone(decoded),
            view: upload_stored(gpu, decoded, *texels).or_else(|| upload_image(gpu, decoded, *texels, mips.as_deref())),
            used: frame,
        });
        texture.used = frame;
        texture.view.clone()
    }

    fn prepare(&mut self, call: &HudCallback, screen: &ScreenDescriptor) {
        let frame = call.frame;
        self.frame = frame;
        self.views.retain(|_, view| view.last_frame + VIEW_KEEP_FRAMES >= frame);
        // What no view has drawn with for a while leaves the GPU, and the
        // bind groups made over it go with it.
        let before = (self.passes.len(), self.textures.len());
        self.passes.retain(|_, pass| pass.used + GPU_KEEP_FRAMES >= frame);
        self.textures.retain(|_, texture| texture.used + GPU_KEEP_FRAMES >= frame);
        if before.0 != self.passes.len() {
            let passes = &self.passes;
            for view in self.views.values_mut() {
                view.groups.retain(|id, _| passes.contains_key(id));
            }
        }
        if before.1 != self.textures.len() {
            let textures = &self.textures;
            for pass in self.passes.values_mut().filter_map(|pass| pass.made.as_mut().ok()) {
                pass.texture_groups.retain(|(bitmap, ..), _| bitmap.is_none_or(|id| textures.contains_key(&id)));
            }
            // A Halo 2 shader's own bitmaps aren't in the key by image, so
            // its groups are made again.
            for pass in self.passes.values_mut().filter_map(|pass| pass.made.as_mut().ok()) {
                pass.texture_groups.retain(|(_, _, maps), _| maps.is_none());
            }
        }
        let per_point = screen.pixels_per_point;
        let whole = pixels(call.whole, per_point);
        let target = [screen.size_in_pixels[0] as f32, screen.size_in_pixels[1] as f32];
        // The part of the screen in view, inside the window: a viewport
        // can't reach past it.
        let clip = pixels(call.clip.intersect(call.whole), per_point);
        let left = clip[0].max(0.0);
        let top = clip[1].max(0.0);
        let right = (clip[0] + clip[2]).min(target[0]);
        let bottom = (clip[1] + clip[3]).min(target[1]);
        let viewport = (right > left && bottom > top && whole[2] > 0.0 && whole[3] > 0.0)
            .then_some([left, top, right - left, bottom - top]);
        let mut uniforms = Vec::new();
        let mut vertices: Vec<f32> = Vec::new();
        let mut planned = Vec::new();
        if let Some(viewport) = viewport {
            self.plan(call, whole, viewport, &mut uniforms, &mut vertices, &mut planned);
        }
        let queue = Arc::clone(&self.gpu.queue);
        let view = self.view(call.view, uniforms.len() as u64, (vertices.len() * 4) as u64);
        view.last_frame = frame;
        view.viewport = viewport;
        if !uniforms.is_empty() {
            queue.write_buffer(&view.uniforms, 0, &uniforms);
        }
        if !vertices.is_empty() {
            let bytes: Vec<u8> = vertices.iter().flat_map(|value| value.to_ne_bytes()).collect();
            queue.write_buffer(&view.vertices, 0, &bytes);
        }
        // The uniform bind groups, over this view's buffer.
        let mut draws = Vec::with_capacity(planned.len());
        for plan in planned {
            let Some(PassEntry { made: Ok(pass), .. }) = self.passes.get(&plan.key) else {
                continue;
            };
            let view = self.views.get_mut(&call.view).expect("made above");
            let group = view
                .groups
                .entry(plan.key)
                .or_insert_with(|| Arc::new(uniform_group(&self.gpu, pass, &view.uniforms)))
                .clone();
            draws.push(Draw {
                pipeline: plan.pipeline,
                uniforms: group,
                offsets: plan.offsets,
                textures: plan.textures,
                vertices: plan.vertices,
            });
        }
        if let Some(view) = self.views.get_mut(&call.view) {
            view.draws = draws;
        }
    }

    /// The view's buffers, grown to hold `uniforms` and `vertices` bytes.
    fn view(&mut self, id: u64, uniforms: u64, vertices: u64) -> &mut View {
        let gpu = &self.gpu;
        let buffer = |label, size: u64, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(256).next_power_of_two(),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let view = self.views.entry(id).or_insert_with(|| View {
            uniforms: buffer("hud uniforms", uniforms, wgpu::BufferUsages::UNIFORM),
            vertices: buffer("hud vertices", vertices, wgpu::BufferUsages::VERTEX),
            groups: HashMap::new(),
            draws: Vec::new(),
            viewport: None,
            last_frame: 0,
        });
        if view.uniforms.size() < uniforms {
            view.uniforms = buffer("hud uniforms", uniforms, wgpu::BufferUsages::UNIFORM);
            view.groups.clear();
        }
        if view.vertices.size() < vertices {
            view.vertices = buffer("hud vertices", vertices, wgpu::BufferUsages::VERTEX);
        }
        view
    }

    /// Each quad's uniforms and mesh, and what its draw binds.
    fn plan(&mut self, call: &HudCallback, whole: Pixels, viewport: Pixels, uniforms: &mut Vec<u8>, vertices: &mut Vec<f32>, planned: &mut Vec<Planned>) {
        let scene = &call.scene;
        let screen = [whole[2], whole[3]];
        let [area_left, area_top, area_width, area_height] = safe_area(screen, &scene.curvature);
        let bent = curvature_basis(&scene.curvature.points);
        let flat = curvature_basis(&super::read::Curvature::flat().points);
        // Halo 3's shaders bend by its sphere; flat, by one narrow enough that
        // it bends under a fifth of a pixel at the screen's edges. Not much
        // narrower: the shaders turn between its corners by `acos` of their dot
        // product about their cross product, and corners a thousandth of a
        // radian apart left both to rounding, turning sprites askew.
        let sphere = scene.curvature.sphere;
        let flat_sphere = super::read::Sphere::of(FLAT_SPHERE_FOV, 1.0, 0.0, [1.0, 1.0]);
        let clip = clip_fit(whole, viewport);
        let Ok(bitmaps) = BITMAPS_PASS.as_ref() else {
            return;
        };
        for quad in &scene.quads {
            let mesh = quad_mesh(&quad.transform, scene.curvature.virtual_size, quad.flat, quad.extend);
            if mesh.is_empty() {
                continue;
            }
            let (key, source) = match (scene.look, &quad.shader) {
                (Look::Game, Some((file, pass))) => (file.as_str(), pass),
                // Bitmaps, or Halo 2's widgets with no shader read.
                _ => ("<bitmaps>", bitmaps),
            };
            let is_bitmaps = Arc::ptr_eq(source, bitmaps);
            let texture = self.texture(quad);
            // A Halo 2 shader's own bitmaps, by sampler slot.
            let maps: Vec<(u32, wgpu::TextureView)> = match (&quad.maps, is_bitmaps) {
                (Some(maps), false) => maps
                    .maps
                    .iter()
                    .filter_map(|map| Some((map.slot, self.texture_of(&map.bitmap)?)))
                    .collect(),
                _ => Vec::new(),
            };
            let maps_key = quad.maps.as_ref().filter(|_| !is_bitmaps).map(|maps| Arc::clone(&maps.key));
            let wraps = quad.wraps;
            let bitmap_key = quad.image.as_ref().filter(|_| texture.is_some()).map(|image| arc_id(&image.bitmap.0));
            let target = self.target;
            let sampling = Sampling { repeats: wraps, crisp: scene.crisp_pixels };
            let sampler = self.samplers[&sampling].clone();
            let blank = self.blank.clone();
            let gpu = self.gpu.clone();
            let alignment = self.alignment;
            let Some(pass) = self.pass(key, source) else {
                continue;
            };
            let Some(pipeline) = pipeline(&gpu, pass, quad.blend, target) else {
                continue;
            };
            let textures = pass
                .texture_groups
                .entry((bitmap_key, sampling, maps_key))
                .or_insert_with(|| {
                    let widget = texture.as_ref().unwrap_or(&blank);
                    Arc::new(texture_group(&gpu, &pass.source, &pass.texture_layout, widget, &maps, &sampler))
                })
                .clone();
            // The pass's own block, then the HUD's.
            let mut offsets = Vec::with_capacity(2);
            if let Some(block) = &pass.source.interface.block {
                let at = align(uniforms, alignment);
                offsets.push(at as u32);
                uniforms.resize(at + block.size as usize, 0);
                let bytes = &mut uniforms[at..];
                let mut set = |name: &str, value: [f32; 4]| write_member(bytes, block, name, value);
                set("chud_screen_size", [screen[0], screen[1], scene.curvature.virtual_size[0], scene.curvature.virtual_size[1]]);
                set("chud_screen_scale_and_offset", [area_left, area_width * 0.5, area_top, area_height * 0.5]);
                set("chud_screenshot_info", [1.0, 1.0, 0.0, 0.0]);
                let basis = if quad.flat { &flat } else { &bent };
                for (name, pair) in [("chud_basis_01", 0), ("chud_basis_23", 2), ("chud_basis_45", 4), ("chud_basis_67", 6)] {
                    set(name, [basis[pair][0], basis[pair][1], basis[pair + 1][0], basis[pair + 1][1]]);
                }
                set("chud_basis_8", [basis[8][0], basis[8][1], 0.0, 0.0]);
                if let Some(sphere) = sphere {
                    let sphere = if quad.flat { &flat_sphere } else { &sphere };
                    // The shaders count the virtual screen up from the bottom
                    // (`1 - y / height`) and the preview down from the top,
                    // so their top corners are given the bottom ones.
                    let [top_left, top_right, bottom_right, bottom_left] = sphere.basis;
                    let turned_over = [bottom_left, bottom_right, top_right, top_left];
                    for (name, [x, y, z]) in ["chud_basis_0", "chud_basis_1", "chud_basis_2", "chud_basis_3"].iter().zip(turned_over) {
                        set(name, [x, y, z, 0.0]);
                    }
                    set("chud_project_scale_and_offset", sphere.project);
                }
                set("chud_widget_offset", [0.0; 4]);
                set("chud_widget_mirror", [1.0; 4]);
                let transform = quad.transform;
                set("chud_widget_transform1", [transform.x[0], transform.x[1], 0.0, transform.x[2]]);
                set("chud_widget_transform2", [transform.y[0], transform.y[1], 0.0, transform.y[2]]);
                set("chud_widget_transform3", [0.0, 0.0, 1.0, 0.0]);
                set("chud_texture_transform", quad.image.as_ref().map_or([1.0, 1.0, 0.0, 0.0], |image| image.uv));
                for (letter, color) in ["A", "B", "C", "D", "E", "F"].iter().zip(quad.colors) {
                    set(&format!("chud_color_output_{letter}"), color);
                }
                let scalars = quad.scalars;
                set("chud_scalar_output_ABCD", [scalars[0], scalars[1], scalars[2], scalars[3]]);
                // `w`: the widget's alpha, its animation's fade.
                set("chud_scalar_output_EF", [scalars[4], scalars[5], 0.0, quad.alpha]);
                set("g_exposure", [1.0; 4]);
                if is_bitmaps {
                    set("c0", [0.0, 0.0, 0.0, quad.alpha]);
                } else {
                    for (register, value) in &quad.constants {
                        set(&format!("c{register}"), *value);
                    }
                }
            }
            let at = align(uniforms, alignment);
            offsets.push(at as u32);
            let basis = if quad.flat { &flat } else { &bent };
            let transform = quad.transform;
            let hud = HudVertex {
                clip,
                screen_size: [screen[0], screen[1], scene.curvature.virtual_size[0], scene.curvature.virtual_size[1]],
                scale_and_offset: [area_left, area_width * 0.5, area_top, area_height * 0.5],
                transform1: [transform.x[0], transform.x[1], 0.0, transform.x[2]],
                transform2: [transform.y[0], transform.y[1], 0.0, transform.y[2]],
                texture_transform: quad.image.as_ref().map_or([1.0, 1.0, 0.0, 0.0], |image| image.uv),
                basis: [
                    [basis[0][0], basis[0][1], basis[1][0], basis[1][1]],
                    [basis[2][0], basis[2][1], basis[3][0], basis[3][1]],
                    [basis[4][0], basis[4][1], basis[5][0], basis[5][1]],
                    [basis[6][0], basis[6][1], basis[7][0], basis[7][1]],
                    [basis[8][0], basis[8][1], 0.0, 0.0],
                ],
            };
            uniforms.truncate(at);
            uniforms.extend(hud.bytes());
            let first = (vertices.len() / VERTEX_FLOATS) as u32;
            vertices.extend(
                mesh.iter()
                    .flat_map(|&[u, v]| [u, v, 0.0, 1.0, u.clamp(0.0, 1.0), v.clamp(0.0, 1.0), 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            );
            let last = (vertices.len() / VERTEX_FLOATS) as u32;
            planned.push(Planned { key: arc_id(source), pipeline, offsets, textures, vertices: first..last });
        }
    }

    fn paint(&self, view: u64, render_pass: &mut wgpu::RenderPass<'static>) {
        let Some(view) = self.views.get(&view) else {
            return;
        };
        let Some([left, top, width, height]) = view.viewport else {
            return;
        };
        render_pass.set_viewport(left, top, width, height, 0.0, 1.0);
        render_pass.set_vertex_buffer(0, view.vertices.slice(..));
        for draw in &view.draws {
            render_pass.set_pipeline(&draw.pipeline);
            render_pass.set_bind_group(0, Some(draw.uniforms.as_ref()), &draw.offsets);
            render_pass.set_bind_group(1, Some(draw.textures.as_ref()), &[]);
            render_pass.draw(draw.vertices.clone(), 0..1);
        }
    }
}

/// A draw `plan` worked out, before its uniform bind group.
struct Planned {
    /// The pass's [`arc_id`].
    key: usize,
    pipeline: Arc<wgpu::RenderPipeline>,
    offsets: Vec<u32>,
    textures: Arc<wgpu::BindGroup>,
    vertices: Range<u32>,
}

/// Pads `bytes` to the next multiple of `alignment`, returning that offset.
fn align(bytes: &mut Vec<u8>, alignment: u64) -> usize {
    let at = (bytes.len() as u64).div_ceil(alignment) * alignment;
    bytes.resize(at as usize, 0);
    at as usize
}

/// Writes `value` into `name`'s place in `block`, as its type takes it:
/// nothing when the pass doesn't read it. `cN` falls back to element N of
/// an array `c`.
fn write_member(bytes: &mut [u8], block: &UniformBlock, name: &str, value: [f32; 4]) {
    let found = block.members.iter().find(|member| member.name == name).map(|member| (member, member.offset)).or_else(|| {
        let index: u32 = name.strip_prefix('c')?.parse().ok()?;
        let member = block.members.iter().find(|member| member.name == "c" && member.count > index)?;
        Some((member, member.offset + index * member.stride))
    });
    let Some((member, offset)) = found else {
        return;
    };
    let components = match member.ty {
        ValueType::Float | ValueType::Int | ValueType::UInt => 1,
        ValueType::Vec2 | ValueType::IVec2 | ValueType::UVec2 => 2,
        ValueType::Vec3 | ValueType::IVec3 | ValueType::UVec3 => 3,
        ValueType::Vec4 | ValueType::IVec4 | ValueType::UVec4 => 4,
        ValueType::Mat3 | ValueType::Mat4 | ValueType::Mat4x3 => return,
    };
    let integer = matches!(member.ty, ValueType::Int | ValueType::IVec2 | ValueType::IVec3 | ValueType::IVec4);
    let unsigned = matches!(member.ty, ValueType::UInt | ValueType::UVec2 | ValueType::UVec3 | ValueType::UVec4);
    for (index, component) in value.iter().take(components).enumerate() {
        let word = if integer {
            (*component as i32).to_ne_bytes()
        } else if unsigned {
            (*component as u32).to_ne_bytes()
        } else {
            component.to_ne_bytes()
        };
        let at = offset as usize + index * 4;
        if let Some(slot) = bytes.get_mut(at..at + 4) {
            slot.copy_from_slice(&word);
        }
    }
}

/// The widget's bitmap on every texture the pass has, but where a Halo 2
/// shader's own bitmap (`maps`) sits on the texture's sampler slot, and the
/// sampler in every sampler slot.
fn texture_group(
    gpu: &Gpu,
    pass: &HudPass,
    layout: &wgpu::BindGroupLayout,
    widget: &wgpu::TextureView,
    maps: &[(u32, wgpu::TextureView)],
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = pass
        .interface
        .textures
        .iter()
        .map(|texture| {
            // A Halo 2 stage names its sampler by register (`s1`).
            let slot = texture.name.strip_prefix('s').and_then(|slot| slot.parse().ok()).unwrap_or(texture.sampler_slot);
            let view = maps.iter().find(|(map, _)| *map == slot).map_or(widget, |(_, view)| view);
            wgpu::BindGroupEntry { binding: texture.binding, resource: wgpu::BindingResource::TextureView(view) }
        })
        .chain(
            pass.interface
                .samplers
                .iter()
                .map(|slot| wgpu::BindGroupEntry { binding: slot.binding, resource: wgpu::BindingResource::Sampler(sampler) }),
        )
        .collect();
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("hud textures"), layout, entries: &entries })
}

/// The pass's block and the HUD's, over a view's uniform buffer.
fn uniform_group(gpu: &Gpu, pass: &PassGpu, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    let mut entries = Vec::with_capacity(2);
    if let Some(block) = &pass.source.interface.block {
        entries.push(wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: wgpu::BufferSize::new(u64::from(block.size)) }),
        });
    }
    entries.push(wgpu::BindGroupEntry {
        binding: 1,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: wgpu::BufferSize::new(HUD_BLOCK_BYTES) }),
    });
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("hud uniforms"), layout: &pass.uniform_layout, entries: &entries })
}

/// The vertex attribute a stage input of `semantic` and `ty` reads.
fn attribute(semantic: &str, location: u32, ty: ValueType) -> Result<wgpu::VertexAttribute, String> {
    let offset = if semantic.starts_with("POSITION") {
        0
    } else if semantic.starts_with("TEXCOORD") {
        16
    } else {
        32
    };
    let format = match ty {
        ValueType::Float => wgpu::VertexFormat::Float32,
        ValueType::Vec2 => wgpu::VertexFormat::Float32x2,
        ValueType::Vec3 => wgpu::VertexFormat::Float32x3,
        ValueType::Vec4 => wgpu::VertexFormat::Float32x4,
        other => return Err(format!("a vertex input {semantic} of {other:?}")),
    };
    Ok(wgpu::VertexAttribute { format, offset, shader_location: location })
}

fn make_pass(gpu: &Gpu, source: &Arc<HudPass>) -> Result<PassGpu, String> {
    let interface = &source.interface;
    if !interface.buffers.is_empty() {
        return Err("a HUD pass reading storage buffers".to_owned());
    }
    let buffers = interface
        .attributes
        .iter()
        .map(|input| attribute(&input.semantic, input.location, input.ty))
        .collect::<Result<Vec<_>, _>>()?;
    let made = with_error_scope(gpu, || {
        let device = &gpu.device;
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let uniform = |binding, size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: both,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let mut uniforms = Vec::with_capacity(2);
        if let Some(block) = &interface.block {
            uniforms.push(uniform(0, u64::from(block.size)));
        }
        uniforms.push(uniform(1, HUD_BLOCK_BYTES));
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("hud uniforms"), entries: &uniforms });
        let mut textures = Vec::new();
        for texture in &interface.textures {
            if texture.kind != TextureKind::D2 {
                return Err(format!("a {:?} texture, {}", texture.kind, texture.name));
            }
            textures.push(wgpu::BindGroupLayoutEntry {
                binding: texture.binding,
                visibility: both,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        for sampler in &interface.samplers {
            textures.push(wgpu::BindGroupLayoutEntry {
                binding: sampler.binding,
                visibility: both,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            });
        }
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("hud textures"), entries: &textures });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud pass"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let module = |label, text: &str, stage| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Glsl { shader: text.into(), stage, defines: &[] },
            })
        };
        let vertex = module("hud vertex", &source.vertex, wgpu::naga::ShaderStage::Vertex);
        let pixel = module("hud pixel", &source.pixel, wgpu::naga::ShaderStage::Fragment);
        Ok((uniform_layout, texture_layout, layout, vertex, pixel))
    })
    .map_err(|error| error.to_string())??;
    let (uniform_layout, texture_layout, layout, vertex, pixel) = made;
    Ok(PassGpu {
        source: Arc::clone(source),
        uniform_layout,
        texture_layout,
        layout,
        vertex,
        pixel,
        buffers,
        pipelines: HashMap::new(),
        texture_groups: HashMap::new(),
    })
}

/// How `blend` mixes a quad over what is under it.
fn blend_state(blend: Blend) -> Option<wgpu::BlendState> {
    match blend {
        Blend::Opaque => None,
        // Halo 2's, as the engine turns a D3D9 blend into wgpu's.
        Blend::Dx9(blend) => Some(blam_render::render_methods::render_method_submit_halo1::materials::blend_state(blend)),
        Blend::Gen3(mode) => gen3_blend_state(mode),
    }
}

/// A gen3 `render_blend_mode` as wgpu's state, colour and alpha, as the
/// engine's render methods set it (`gen3_blend_state`, private to
/// blam-render's `render_method_submit` until the HUD renderer moves
/// into the engine). Halo 4's own modes, which no HUD names, lay over by
/// alpha.
fn gen3_blend_state(mode: AlphaBlendMode) -> Option<wgpu::BlendState> {
    use wgpu::BlendFactor as F;
    let component = |src, dst| wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add };
    let pair = |color, alpha| Some(wgpu::BlendState { color, alpha });
    match mode {
        AlphaBlendMode::Opaque => None,
        AlphaBlendMode::Additive => pair(component(F::One, F::One), component(F::One, F::One)),
        AlphaBlendMode::Multiply => pair(component(F::Dst, F::Zero), component(F::DstAlpha, F::Zero)),
        AlphaBlendMode::InvAlphaBlend => pair(component(F::OneMinusSrcAlpha, F::SrcAlpha), component(F::OneMinusSrcAlpha, F::SrcAlpha)),
        AlphaBlendMode::DoubleMultiply => pair(component(F::Dst, F::Src), component(F::DstAlpha, F::SrcAlpha)),
        AlphaBlendMode::PreMultipliedAlpha | AlphaBlendMode::MultiplyAdd => {
            pair(component(F::One, F::OneMinusSrcAlpha), component(F::One, F::OneMinusSrcAlpha))
        }
        AlphaBlendMode::Maximum | AlphaBlendMode::AlphaBlendMax => {
            let max = wgpu::BlendComponent { src_factor: F::One, dst_factor: F::One, operation: wgpu::BlendOperation::Max };
            pair(max, max)
        }
        AlphaBlendMode::Minimum => {
            let min = wgpu::BlendComponent { src_factor: F::One, dst_factor: F::One, operation: wgpu::BlendOperation::Min };
            pair(min, min)
        }
        AlphaBlendMode::RevSubtract => {
            let subtract = wgpu::BlendComponent { src_factor: F::One, dst_factor: F::One, operation: wgpu::BlendOperation::ReverseSubtract };
            pair(subtract, subtract)
        }
        AlphaBlendMode::AddSrcTimesDstAlpha => pair(component(F::DstAlpha, F::One), component(F::DstAlpha, F::One)),
        AlphaBlendMode::AddSrcTimesSrcAlpha | AlphaBlendMode::AddSrcTimesSrcAlphaAccumAlpha => {
            pair(component(F::SrcAlpha, F::One), component(F::SrcAlpha, F::One))
        }
        _ => pair(component(F::SrcAlpha, F::OneMinusSrcAlpha), component(F::SrcAlpha, F::OneMinusSrcAlpha)),
    }
}

/// The pass's pipeline for `blend`, made the first time it is asked for.
fn pipeline(gpu: &Gpu, pass: &mut PassGpu, blend: Blend, target: wgpu::TextureFormat) -> Option<Arc<wgpu::RenderPipeline>> {
    if let Some(made) = pass.pipelines.get(&blend) {
        return made.clone();
    }
    let made = with_error_scope(gpu, || {
        gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud quad"),
            layout: Some(&pass.layout),
            vertex: wgpu::VertexState {
                module: &pass.vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &pass.buffers,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &pass.pixel,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: target, blend: blend_state(blend), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        })
    });
    let made = match made {
        Ok(pipeline) => Some(Arc::new(pipeline)),
        Err(error) => {
            eprintln!("hud preview: a pipeline: {error}");
            None
        }
    };
    pass.pipelines.insert(blend, made.clone());
    made
}

/// `levels` (RGBA8, the base first) as a texture of `format`.
fn upload(gpu: &Gpu, width: u32, height: u32, format: wgpu::TextureFormat, levels: &[Vec<u8>]) -> wgpu::TextureView {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hud bitmap"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels.len().max(1) as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, bytes) in levels.iter().enumerate() {
        let (level_width, level_height) = ((width >> level).max(1), (height >> level).max(1));
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(level_width * 4), rows_per_image: Some(level_height) },
            wgpu::Extent3d { width: level_width, height: level_height, depth_or_array_layers: 1 },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The next mip level down: each texel the mean of the 2×2 above it (the
/// edge's texels where a side is odd).
fn half(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let (next_width, next_height) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = Vec::with_capacity(next_width * next_height * 4);
    for y in 0..next_height {
        for x in 0..next_width {
            for channel in 0..4 {
                let at = |column: usize, row: usize| u32::from(rgba[(row.min(height - 1) * width + column.min(width - 1)) * 4 + channel]);
                let sum = at(2 * x, 2 * y) + at(2 * x + 1, 2 * y) + at(2 * x, 2 * y + 1) + at(2 * x + 1, 2 * y + 1);
                out.push(((sum + 2) / 4) as u8);
            }
        }
    }
    out
}

/// A widget's bitmap as a texture: its stored mips, or a chain made here.
/// A game bitmap's own blocks at their whole size, with the levels it
/// stores, uploaded as stored and read as `texels` say: the decode the CPU
/// keeps is capped for models, and a HUD draws its bitmaps near their size
/// on a whole screen (Reach's compass strip is 3072 wide). `None` for an
/// image with no stored blocks (text the HUD lays out itself, a recoloured
/// decode).
fn upload_stored(gpu: &Gpu, image: &Image, texels: ImageTexels) -> Option<wgpu::TextureView> {
    use blam_render::cache::texture_cache::OwnedTexture;
    use blam_render::rasterizer::rasterizer_textures::{TextureUpload, upload_raw, upload_texture};
    let (_, source) = blam_render::render_methods::render_method_submit::stored_blocks_texture(image, texels, false)?;
    let made = match source.load().ok()? {
        OwnedTexture::Bitmap { format, kind, width, height, mips, srgb, order, bytes } => {
            upload_texture(gpu, &TextureUpload { format, kind, width, height, mips, srgb, order, bytes: &bytes })
        }
        OwnedTexture::Raw { format, kind, width, height, mips, order, bytes } => {
            upload_raw(gpu, format, kind, width, height, mips, order, &bytes)
        }
    };
    made.ok().map(|texture| texture.view)
}

fn upload_image(gpu: &Gpu, image: &Image, texels: ImageTexels, mips: Option<&[Image]>) -> Option<wgpu::TextureView> {
    let Image::Flat(base) = image else {
        return None;
    };
    // A stored level cut short makes the chain here instead.
    if !image.whole() || base.width == 0 || base.height == 0 {
        return None;
    }
    let limit = gpu.limits.max_texture_dimension_2d as usize;
    if base.width > limit || base.height > limit {
        return None;
    }
    let (width, height) = (base.width, base.height);
    let count = (usize::BITS - width.max(height).leading_zeros()) as usize;
    let stored: Option<Vec<&[u8]>> = mips.filter(|mips| mips.iter().all(Image::whole)).map(|mips| {
        mips.iter()
            .take(count - 1)
            .filter_map(|mip| match mip {
                Image::Flat(mip) => Some(&mip.rgba[..]),
                _ => None,
            })
            .collect()
    });
    let mut levels: Vec<Vec<u8>> = vec![base.rgba.to_vec()];
    // The bitmap's own levels where it stores a chain, even an empty one
    // (a chain cut short stops sampling at its last; with none, the HUD's
    // double- and triple-sized art draws from its full size, as sharp as in
    // game); a chain made here only where it has no chain at all.
    match stored {
        Some(stored) => levels.extend(stored.iter().map(|level| level.to_vec())),
        None => {
            let (mut level_width, mut level_height) = (width, height);
            while levels.len() < count {
                let next = half(&levels[levels.len() - 1], level_width, level_height);
                level_width = (level_width / 2).max(1);
                level_height = (level_height / 2).max(1);
                levels.push(next);
            }
        }
    }
    let format = match texels {
        ImageTexels::Linear => wgpu::TextureFormat::Rgba8Unorm,
        ImageTexels::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
        ImageTexels::Signed => {
            for level in &mut levels {
                level.iter_mut().for_each(|byte| *byte = byte.wrapping_sub(128));
            }
            wgpu::TextureFormat::Rgba8Snorm
        }
    };
    Some(upload(gpu, width as u32, height as u32, format, &levels))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole screen's clip space lands on the viewport: its corners on
    /// the screen's own pixels, wherever the viewport cuts it.
    #[test]
    fn the_clip_fit_lands_the_whole_screen_on_its_pixels() {
        let whole = [-100.0, 50.0, 800.0, 400.0];
        let viewport = [0.0, 60.0, 500.0, 300.0];
        let [scale_x, scale_y, offset_x, offset_y] = clip_fit(whole, viewport);
        // The screen's left edge (NDC -1) at pixel -100; its top (NDC +1) at 50.
        let to_pixel_x = |x: f32| viewport[0] + (x * scale_x + offset_x + 1.0) * 0.5 * viewport[2];
        let to_pixel_y = |y: f32| viewport[1] + (1.0 - (y * scale_y + offset_y)) * 0.5 * viewport[3];
        assert!((to_pixel_x(-1.0) - -100.0).abs() < 1e-3);
        assert!((to_pixel_x(1.0) - 700.0).abs() < 1e-3);
        assert!((to_pixel_y(1.0) - 50.0).abs() < 1e-3);
        assert!((to_pixel_y(-1.0) - 450.0).abs() < 1e-3);
    }

    /// A mip level halves each side, odd sides keeping their last texel.
    #[test]
    fn a_mip_level_averages_its_quarters() {
        let rgba: Vec<u8> = [0u8, 100, 200].iter().flat_map(|value| [*value; 4]).collect();
        assert_eq!(half(&rgba, 3, 1), vec![50; 4]);
    }
}
