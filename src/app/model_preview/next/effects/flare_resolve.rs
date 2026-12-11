//! The object view's lens flare occlusion, counted as the GL preview counts
//! it, on the GPU, before the flares draw (package FL-CORE).
//!
//! The GL preview turns each flare's occlusion samples into its
//! reflections' opacity and size on the CPU. Halo 3's sprite is not linear
//! in the share (its falloff transition, the radius scaled by the share
//! twice: Ares `render/render_lens_flares.cpp` 441-446), so the share must
//! be known before the flare's quad is placed. Here it is counted in a pass
//! the host encodes inside the object frame, after the stages that leave the
//! depth final ([`FlareResolvePass`], given through `ObjectDraw::frame_passes`),
//! into a texel per flare that the flare draw reads in its vertex stage.
//!
//! What the GL path counts, and what this copies:
//!
//! - **Halo 3, ODST, Reach** (`gen3/sprites.rs` `draw_flares` →
//!   `common/sprite_gl.rs` `sprite_occlusion_late`): the patch is the flare's
//!   sprite quad (`sprite_quad`: turned by its rotation along the view's
//!   right and up, every corner at the centre's clip depth), drawn under two
//!   `SAMPLES_PASSED` queries, depth `LEQUAL` (passed) and `ALWAYS` (total:
//!   the samples on screen). The share is passed over total; with no sample
//!   on screen there is none and the flare is not drawn.
//! - **Halo 4** (`h4/flares/pass.rs` `draw_flares`): the patch's four world
//!   corners, each projected on its own, under one query (passed); the
//!   visibility divides it by the patch's `expected` count, made on the CPU.
//!
//! One rasterisation of each patch counts both numbers with atomics (a
//! fragment per covered pixel centre, as the GL queries count samples of a
//! single-sampled target); each game reads what its own path uses. The GL
//! path reads its queries a frame late; a still holds one moment, so the
//! count is this frame's, which is the value GL settles on. Depth is
//! reversed in this renderer: GL's `LEQUAL` is `fragment depth >= scene
//! depth` here, and the depth test is made in the fragment shader against
//! the depth target attached read-only (a hardware test would run the
//! shader's atomics for failing fragments too).
//!
//! [`count_patch`] is the count's CPU twin, the unit tests' reference.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use crate::app::model_preview::common::camera::PERSPECTIVE_NEAR_FRACTION;
use crate::app::model_preview::common::flares::FlareSprite;
use crate::app::model_preview::common::view::ViewFrame;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::{Gpu, with_error_scope};
use crate::app::model_preview::next::host::object_view::{FramePass, FramePassCx};
use crate::app::model_preview::next::stages::{TargetDesc, TargetRef};

/// The most flares one resolve counts (`lens_flares_create`'s table holds
/// 256).
pub const MAX_FLARES: u32 = 256;

/// The result target's format: a texel per flare, (share or −1, passed,
/// total, 1).
pub const RESULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// The frame target the resolve writes: [`MAX_FLARES`] × 1 of
/// [`RESULT_FORMAT`]. A game's frame lists it in `FrameDesc::targets` and
/// hands its `TargetRef::Frame` to [`FlareResolvePass::new`] and to its flare
/// draw's material.
pub fn result_target() -> TargetDesc {
    TargetDesc { name: "flare occlusion", format: RESULT_FORMAT, size: Some([MAX_FLARES, 1]) }
}

/// One flare's occlusion patch: four clip positions in the view's clip
/// space (`View::clip`, before the shaders' depth fix-up), in order around
/// the quad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlarePatch {
    pub corners: [[f32; 4]; 4],
}

impl FlarePatch {
    /// Halo 4's patch: each world corner projected on its own
    /// (`h4/flares/pass.rs`, `clip_position` of each `patch.corners`).
    pub fn from_world(view: &View, corners: [[f32; 3]; 4]) -> Self {
        Self { corners: corners.map(|corner| view.clip(corner)) }
    }

    /// The gen3 games' patch: `sprite`'s quad as `sprite_quad` makes it.
    /// Each corner lies `extent` along the view's right and up from the
    /// centre, turned by `rotation`; it keeps the centre's clip depth and w,
    /// its x and y brought to the centre's w (`corner_scale`: a corner at or
    /// behind the eye held at the near limit). `frame` is the camera's
    /// (`common::view::camera_view_frame`).
    pub(in crate::app::model_preview) fn sprite(view: &View, frame: &ViewFrame, sprite: &FlareSprite) -> Self {
        let (sine, cosine) = sprite.rotation.sin_cos();
        let center = view.clip(sprite.center);
        let corners = [[-1.0f32, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[x, y]| {
            let across = x * sprite.extent[0];
            let upward = y * sprite.extent[1];
            let (right, up) = (across * cosine - upward * sine, across * sine + upward * cosine);
            let corner: [f32; 3] = std::array::from_fn(|axis| sprite.center[axis] + frame.right[axis] * right + frame.up[axis] * up);
            let clip = view.clip(corner);
            let scale = center[3] / clip[3].max(PERSPECTIVE_NEAR_FRACTION);
            [clip[0] * scale, clip[1] * scale, center[2], center[3]]
        });
        Self { corners }
    }

    /// The 16 floats the GPU reads: the corners in order.
    fn words(&self) -> impl Iterator<Item = f32> + '_ {
        self.corners.iter().flatten().copied()
    }
}

/// What one patch's samples found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlareCounts {
    /// Samples on screen the scene does not hide (GL's `LEQUAL` query).
    pub passed: u32,
    /// Samples on screen (GL's `ALWAYS` query).
    pub total: u32,
}

impl FlareCounts {
    /// The gen3 games' share (`sprite_occlusion_late`): passed over total,
    /// none when no sample is on screen.
    pub fn share(&self) -> Option<f32> {
        (self.total > 0).then(|| self.passed as f32 / self.total as f32)
    }
}

/// A clip position in the target: pixels from the top-left corner (row =
/// (ndc y + 1) / 2 × height: the renderer's shaders turn y at the end) and
/// the depth the buffer would hold.
fn to_screen(c: [f32; 4], size: [u32; 2], depth: DepthConvention) -> [f32; 3] {
    let ndc = [c[0] / c[3], c[1] / c[3], c[2] / c[3]];
    let z = match depth {
        DepthConvention::Direct => ndc[2],
        DepthConvention::GlFixup => (ndc[2] + 1.0) * 0.5,
    };
    [(ndc[0] + 1.0) * 0.5 * size[0] as f32, (ndc[1] + 1.0) * 0.5 * size[1] as f32, z]
}

/// The depth at `p` when it lies inside triangle `t` (screen points), by
/// its barycentric weights; none outside or for a triangle of no area.
fn in_triangle(t: [[f32; 3]; 3], p: [f32; 2]) -> Option<f32> {
    let edge = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let area = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]);
    if area.abs() < 1e-12 {
        return None;
    }
    let w = [edge(t[1], t[2]) / area, edge(t[2], t[0]) / area, edge(t[0], t[1]) / area];
    w.iter().all(|&k| k >= 0.0).then(|| w[0] * t[0][2] + w[1] * t[1][2] + w[2] * t[2][2])
}

/// The GPU count on the CPU: every pixel centre of a `size` target inside
/// the patch's two triangles (0, 1, 2) and (0, 2, 3), with its depth inside
/// 0..1, is on screen; it passes when its depth is at least the scene's
/// (`depth_at(texel)`, the reversed buffer). A patch with a corner at or
/// behind the eye is none: the GPU clips it, this twin does not. Pixel
/// centres exactly on an edge are a tie the hardware's fill rule settles;
/// the tests keep their edges off the centres.
pub fn count_patch(depth_at: impl Fn([i32; 2]) -> f32, size: [u32; 2], patch: &FlarePatch, depth: DepthConvention) -> Option<FlareCounts> {
    if patch.corners.iter().any(|c| c[3] <= 1e-6) {
        return None;
    }
    let s = patch.corners.map(|c| to_screen(c, size, depth));
    let low = |axis: usize, side: u32| s.iter().map(|p| p[axis]).fold(f32::INFINITY, f32::min).floor().clamp(0.0, side as f32) as u32;
    let high = |axis: usize, side: u32| s.iter().map(|p| p[axis]).fold(f32::NEG_INFINITY, f32::max).ceil().clamp(0.0, side as f32) as u32;
    let mut counts = FlareCounts::default();
    for y in low(1, size[1])..high(1, size[1]) {
        for x in low(0, size[0])..high(0, size[0]) {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let Some(z) = in_triangle([s[0], s[1], s[2]], p).or_else(|| in_triangle([s[0], s[2], s[3]], p)) else { continue };
            if !(0.0..=1.0).contains(&z) {
                continue;
            }
            counts.total += 1;
            if z >= depth_at([x as i32, y as i32]) {
                counts.passed += 1;
            }
        }
    }
    Some(counts)
}

/// The count pass: a quad per patch (instance), each covered pixel adding
/// to the patch's total, and to its passed count when it is not behind the
/// scene.
const COUNT_WGSL: &str = r"
struct Params { header: vec4<u32> };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> patches: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) index: u32,
};

@vertex
fn vs_count(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> VsOut {
    var order = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    var c = patches[i * 4u + order[v]];
    // The renderer's fix-up for a GL-form matrix, then its turn of y.
    if (params.header.y != 0u) {
        c.z = (c.z + c.w) * 0.5;
    }
    c.y = -c.y;
    var out: VsOut;
    out.clip = c;
    out.index = i;
    return out;
}

@fragment
fn fs_count(fragment: VsOut) {
    let texel = vec2<i32>(floor(fragment.clip.xy));
    atomicAdd(&counts[fragment.index * 2u + 1u], 1u);
    // Reversed depth: GL's LEQUAL on a forward buffer.
    if (fragment.clip.z >= textureLoad(scene_depth, texel, 0)) {
        atomicAdd(&counts[fragment.index * 2u], 1u);
    }
}
";

/// The write pass: texel i of the result row from patch i's counts.
const WRITE_WGSL: &str = r"
struct Params { header: vec4<u32> };
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> counts: array<u32>;

@vertex
fn vs_write(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_write(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let i = u32(at.x);
    if (i >= params.header.x) {
        return vec4<f32>(-1.0, 0.0, 0.0, 1.0);
    }
    let passed = f32(counts[i * 2u]);
    let total = f32(counts[i * 2u + 1u]);
    var share = -1.0;
    if (total > 0.0) {
        share = passed / total;
    }
    return vec4<f32>(share, passed, total, 1.0);
}
";

/// WGSL for a flare draw reading the result target, which the shader
/// declares itself as `var <texture>: texture_2d<f32>` (bound through
/// `MaterialTexture::frame(target, SamplerState::point_clamp())`):
/// `flare_counts(i)` is patch i's (passed, total), `flare_share(i)` its
/// share, −1 when no sample was on screen (the gen3 games then draw nothing).
pub fn flare_counts_wgsl(texture: &str) -> String {
    format!(
        r"
// Lens flare occlusion counts (effects::flare_resolve): texel i holds
// (share or -1, passed, total, 1).
fn flare_counts(i: u32) -> vec2<f32> {{
    return textureLoad({texture}, vec2<i32>(i32(i), 0), 0).yz;
}}

fn flare_share(i: u32) -> f32 {{
    let t = textureLoad({texture}, vec2<i32>(i32(i), 0), 0);
    if (t.z <= 0.0) {{
        return -1.0;
    }}
    return t.x;
}}
"
    )
}

/// Bytes of the patches buffer: four corners a patch.
const PATCH_BYTES: u64 = 64;

/// The GPU resolve: its pipelines (the count's by depth format), its
/// buffers. Encode it with [`Self::encode`]; [`FlareResolvePass`] does so
/// inside the object frame.
pub struct FlareResolver {
    count_module: wgpu::ShaderModule,
    count_layout: wgpu::BindGroupLayout,
    count_pipeline_layout: wgpu::PipelineLayout,
    /// The count pipeline for each depth format met.
    count_pipelines: Mutex<Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>>,
    write_layout: wgpu::BindGroupLayout,
    write_pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    patches: wgpu::Buffer,
    counts: wgpu::Buffer,
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn storage_entry(binding: u32, visibility: wgpu::ShaderStages, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

impl FlareResolver {
    pub fn new(gpu: &Gpu) -> Result<Self, String> {
        with_error_scope(gpu, || {
            let device = &gpu.device;
            let count_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("flare resolve count"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(COUNT_WGSL)),
            });
            let count_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flare resolve count"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::VERTEX),
                    storage_entry(1, wgpu::ShaderStages::VERTEX, true),
                    storage_entry(2, wgpu::ShaderStages::FRAGMENT, false),
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let count_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flare resolve count"),
                bind_group_layouts: &[Some(&count_layout)],
                immediate_size: 0,
            });
            let write_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("flare resolve write"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(WRITE_WGSL)),
            });
            let write_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flare resolve write"),
                entries: &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT), storage_entry(1, wgpu::ShaderStages::FRAGMENT, true)],
            });
            let write_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flare resolve write"),
                bind_group_layouts: &[Some(&write_layout)],
                immediate_size: 0,
            });
            let write_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flare resolve write"),
                layout: Some(&write_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &write_module,
                    entry_point: Some("vs_write"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &write_module,
                    entry_point: Some("fs_write"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: RESULT_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
                device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
            };
            let params = buffer("flare resolve params", 16, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
            let patches = buffer("flare resolve patches", u64::from(MAX_FLARES) * PATCH_BYTES, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
            let counts = buffer(
                "flare resolve counts",
                u64::from(MAX_FLARES) * 8,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            );
            Self {
                count_module,
                count_layout,
                count_pipeline_layout,
                count_pipelines: Mutex::new(Vec::new()),
                write_layout,
                write_pipeline,
                params,
                patches,
                counts,
            }
        })
        .map_err(|error| error.to_string())
    }

    /// The count pipeline for a depth target of `format`: no colour, the
    /// depth attached read-only, no hardware test.
    fn count_pipeline(&self, gpu: &Gpu, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let mut pipelines = self.count_pipelines.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, pipeline)) = pipelines.iter().find(|(f, _)| *f == format) {
            return pipeline.clone();
        }
        let pipeline = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flare resolve count"),
            layout: Some(&self.count_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.count_module,
                entry_point: Some("vs_count"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.count_module,
                entry_point: Some("fs_count"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        pipelines.push((format, pipeline.clone()));
        pipeline
    }

    /// The raw counts: (passed, total) as two `u32` per patch,
    /// `STORAGE | COPY_SRC`, valid after the encoded commands run.
    pub fn counts_buffer(&self) -> &wgpu::Buffer {
        &self.counts
    }

    /// Record the resolve of `patches` (at most [`MAX_FLARES`]; the rest are
    /// dropped) against `depth` (a depth texture of any of the renderer's
    /// depth formats, sampled through its depth aspect and attached
    /// read-only), the clip depth mapped by `convention`: the counts
    /// cleared, every patch counted, then texel i of `out` (a
    /// [`RESULT_FORMAT`] target [`MAX_FLARES`] wide) written (share or −1,
    /// passed, total, 1), −1 past the last patch. Run it after the depth is
    /// final; the flares' draw reads `out` in the same frame.
    pub fn encode(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::Texture,
        convention: DepthConvention,
        patches: &[FlarePatch],
        out: &wgpu::TextureView,
    ) {
        let count = patches.len().min(MAX_FLARES as usize);
        let fixup = u32::from(convention == DepthConvention::GlFixup);
        let header: Vec<u8> = [count as u32, fixup, 0, 0].iter().flat_map(|w| w.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 0, &header);
        if count > 0 {
            let words: Vec<u8> = patches[..count].iter().flat_map(FlarePatch::words).flat_map(f32::to_le_bytes).collect();
            gpu.queue.write_buffer(&self.patches, 0, &words);
        }
        encoder.clear_buffer(&self.counts, 0, None);
        let sampled = depth.create_view(&wgpu::TextureViewDescriptor { label: Some("flare resolve depth"), aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
        let attached = depth.create_view(&wgpu::TextureViewDescriptor::default());
        if count > 0 {
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("flare resolve count"),
                layout: &self.count_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.patches.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.counts.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&sampled) },
                ],
            });
            let pipeline = self.count_pipeline(gpu, depth.format());
            // Read-only: no depth or stencil operations, so the pass can
            // sample the target it is attached to.
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("flare resolve count"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &attached, depth_ops: None, stencil_ops: None }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..6, 0..count as u32);
        }
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flare resolve write"),
            layout: &self.write_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: self.counts.as_entire_binding() },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flare resolve write"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.write_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The resolve as a pass inside an object frame (`ObjectDraw::frame_passes`):
/// this frame's patches, set at each bake, counted against the frame's depth
/// into its result target.
pub struct FlareResolvePass {
    target: TargetRef,
    depth: TargetRef,
    patches: RwLock<Arc<[FlarePatch]>>,
    /// Made on the first encode, on the device that draws.
    resolver: OnceLock<Result<FlareResolver, String>>,
}

impl FlareResolvePass {
    /// A pass writing `target` (the frame's [`result_target`] entry) from
    /// the depth of `depth` (normally `TargetRef::Depth`).
    pub fn new(target: TargetRef, depth: TargetRef) -> Self {
        Self { target, depth, patches: RwLock::new(Arc::from(Vec::new())), resolver: OnceLock::new() }
    }

    /// This frame's patches; patch i is texel i. Set them at each bake.
    pub fn set_patches(&self, patches: Vec<FlarePatch>) {
        *self.patches.write().unwrap_or_else(PoisonError::into_inner) = Arc::from(patches);
    }

    pub fn patches(&self) -> Arc<[FlarePatch]> {
        Arc::clone(&self.patches.read().unwrap_or_else(PoisonError::into_inner))
    }
}

impl FramePass for FlareResolvePass {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String> {
        let resolver = self.resolver.get_or_init(|| FlareResolver::new(cx.gpu)).as_ref().map_err(|why| format!("the flare resolve did not build: {why}"))?;
        let depth = cx.texture(self.depth).ok_or("the flare resolve's depth target is missing")?;
        if !depth.format().has_depth_aspect() {
            return Err(format!("the flare resolve's depth target is {:?}, not a depth format", depth.format()));
        }
        let out = cx.texture(self.target).ok_or("the flare resolve's result target is missing")?;
        if out.format() != RESULT_FORMAT || out.width() < MAX_FLARES {
            return Err(format!("the flare resolve's result target is {:?} {} wide, not result_target()", out.format(), out.width()));
        }
        let out_view = out.create_view(&wgpu::TextureViewDescriptor::default());
        let patches = self.patches();
        let convention = cx.view.depth;
        resolver.encode(cx.gpu, cx.encoder, &depth, convention, &patches, &out_view);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: u32 = 256;

    /// A wall at depth 0.5 over the left half of a 256² target; open
    /// (cleared, depth 0) on the right.
    fn wall(texel: [i32; 2]) -> f32 {
        if texel[0] < 128 { 0.5 } else { 0.0 }
    }

    /// A square patch centred at pixel (`x`, `y`) of half side `half`, all
    /// at depth `z`, as clip positions with w 1 (the direct convention).
    fn rect(x: f32, y: f32, half: f32, z: f32) -> FlarePatch {
        let s = SIZE as f32;
        let at = |px: f32, py: f32| [px / s * 2.0 - 1.0, py / s * 2.0 - 1.0, z, 1.0];
        FlarePatch { corners: [at(x - half, y - half), at(x + half, y - half), at(x + half, y + half), at(x - half, y + half)] }
    }

    fn cpu(patch: &FlarePatch) -> FlareCounts {
        count_patch(wall, [SIZE, SIZE], patch, DepthConvention::Direct).expect("in front of the eye")
    }

    /// Behind the wall nothing passes; clear of it all; across its edge
    /// half; in front of it all. Half off the screen the GL count sees only
    /// the samples on screen (gen3's share 1, the total half the patch:
    /// Halo 4's passed over `expected` is 0.5); wholly off, no share.
    #[test]
    fn the_cpu_count_follows_the_gl_queries() {
        assert_eq!(cpu(&rect(64.0, 128.0, 8.0, 0.25)), FlareCounts { passed: 0, total: 256 }, "behind the wall");
        assert_eq!(cpu(&rect(192.0, 128.0, 8.0, 0.25)), FlareCounts { passed: 256, total: 256 }, "in the open");
        assert_eq!(cpu(&rect(128.0, 128.0, 8.0, 0.25)), FlareCounts { passed: 128, total: 256 }, "across the edge");
        assert_eq!(cpu(&rect(64.0, 128.0, 8.0, 0.75)), FlareCounts { passed: 256, total: 256 }, "in front of the wall");
        let edge = cpu(&rect(256.0, 128.0, 8.0, 0.25));
        assert_eq!(edge, FlareCounts { passed: 128, total: 128 }, "half off the screen");
        assert_eq!(edge.share(), Some(1.0));
        let gone = cpu(&rect(-100.0, 128.0, 8.0, 0.25));
        assert_eq!((gone, gone.share()), (FlareCounts::default(), None), "wholly off the screen");
        // Past the depth range (in front of the near plane) nothing is on
        // screen: the GPU clips it.
        assert_eq!(cpu(&rect(192.0, 128.0, 8.0, 1.5)).total, 0);
        let behind = FlarePatch { corners: [[0.0, 0.0, 0.5, -1.0]; 4] };
        assert_eq!(count_patch(wall, [SIZE, SIZE], &behind, DepthConvention::Direct), None);
    }

    /// The GL form maps clip z −w..w to 0..1: a patch at clip z 0 lies at
    /// depth 0.5, the wall's, and passes (GL's LEQUAL takes the tie); at −0.5
    /// (depth 0.25) it is hidden.
    #[test]
    fn the_gl_form_maps_depth_as_the_shaders_do() {
        let at = |z: f32| count_patch(wall, [SIZE, SIZE], &rect(64.0, 128.0, 8.0, z), DepthConvention::GlFixup).unwrap();
        assert_eq!(at(0.0).passed, 256);
        assert_eq!(at(-0.5).passed, 0);
    }

    /// A gen3 sprite patch keeps the centre's clip depth and w on every
    /// corner (`sprite_quad`), and a quarter turn of a wide sprite makes it
    /// tall. Halo 4's corners are each their own projection.
    #[test]
    fn sprite_patches_follow_sprite_quad() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use blam_tags::math::RealPoint3d;
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([200, 100]);
        let frame = ViewFrame { eye: [0.0; 3], forward: [1.0, 0.0, 0.0], right: camera.right(), up: camera.up() };
        let sprite = FlareSprite {
            center: [10.0, 0.0, 0.0],
            extent: [2.0, 1.0],
            rotation: 0.0,
            color: [1.0; 3],
            alpha: 1.0,
            image: 0,
            highlight: None,
            tint: None,
            depth_tested: false,
        };
        let center = view.clip(sprite.center);
        let flat = FlarePatch::sprite(&view, &frame, &sprite);
        for corner in flat.corners {
            assert_eq!([corner[2], corner[3]], [center[2], center[3]], "every corner at the centre's depth");
        }
        let width = |p: &FlarePatch| (p.corners[1][0] - p.corners[0][0]).abs().max((p.corners[3][0] - p.corners[0][0]).abs());
        let turned = FlarePatch::sprite(&view, &frame, &FlareSprite { rotation: std::f32::consts::FRAC_PI_2, ..sprite });
        assert!((width(&flat) - 2.0 * width(&turned)).abs() < 1e-3 * width(&flat), "{flat:?} {turned:?}");
        let world = [[10.0, -1.0, -1.0], [10.0, 1.0, -1.0], [10.0, 1.0, 1.0], [12.0, -1.0, 1.0]];
        let h4 = FlarePatch::from_world(&view, world);
        assert_eq!(h4.corners[3], view.clip(world[3]), "Halo 4's corners are their own");
        assert_ne!(h4.corners[3][3], h4.corners[0][3]);
    }

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    }

    /// The count, the write and the readers' functions validate.
    #[test]
    fn the_shaders_validate() {
        validate(COUNT_WGSL);
        validate(WRITE_WGSL);
        let reader = format!(
            "@group(1) @binding(2) var occlusion: texture_2d<f32>;\n{}\n@vertex fn vs(@builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{ let c = flare_counts(i); return vec4<f32>(flare_share(i), c.x, c.y, 1.0); }}\n",
            flare_counts_wgsl("occlusion")
        );
        validate(&reader);
    }

    fn depth_with_wall(gpu: &Gpu, format: wgpu::TextureFormat) -> wgpu::Texture {
        const OCCLUDER: &str = r"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);
}
";
        let device = &gpu.device;
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare resolve test depth"),
            size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("occluder"), source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(OCCLUDER)) });
        let occluder = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("occluder"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare resolve test wall") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("occluder"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&occluder);
            pass.set_scissor_rect(0, 0, SIZE / 2, SIZE);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        depth
    }

    /// The result row's texels: (share or −1, passed, total, 1).
    fn read_results(gpu: &Gpu, out: &wgpu::Texture) -> Vec<[f32; 4]> {
        let bytes = crate::app::model_preview::next::gpu::readback::read_back(gpu, out, wgpu::TextureAspect::All, 0, 0);
        bytes.as_chunks::<16>().0.iter().map(|t| std::array::from_fn(|k| f32::from_le_bytes([t[k * 4], t[k * 4 + 1], t[k * 4 + 2], t[k * 4 + 3]]))).collect()
    }

    fn result_texture(gpu: &Gpu) -> wgpu::Texture {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare resolve test result"),
            size: wgpu::Extent3d { width: MAX_FLARES, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: RESULT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// GPU gate: a wall at depth 0.5 over the left half of a 256² depth
    /// target, in both the plain depth format and the scene's. A flare
    /// behind it resolves to 0 (it draws nothing); the same patch in the
    /// open to 1 (the control that must disagree); across the edge 0.5; in
    /// front of the wall 1; half off the screen 1 over half the samples (the
    /// GL count sees only those on screen); wholly off none (−1). Every
    /// count matches the CPU twin exactly, and texels past the last patch
    /// are none.
    #[test]
    fn a_wall_hides_the_flare_and_the_open_screen_does_not() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("a_wall_hides_the_flare_and_the_open_screen_does_not") else { return };
        let resolver = FlareResolver::new(gpu).expect("the resolve builds");
        let patches = [
            rect(64.0, 128.0, 8.0, 0.25),
            rect(192.0, 128.0, 8.0, 0.25),
            rect(128.0, 128.0, 8.0, 0.25),
            rect(64.0, 128.0, 8.0, 0.75),
            rect(256.0, 128.0, 8.0, 0.25),
            rect(-100.0, 128.0, 8.0, 0.25),
        ];
        let mut formats = vec![wgpu::TextureFormat::Depth32Float];
        let scene = crate::app::model_preview::next::gpu::targets::depth_format(gpu);
        if !formats.contains(&scene) {
            formats.push(scene);
        }
        for format in formats {
            let depth = depth_with_wall(gpu, format);
            let out = result_texture(gpu);
            let out_view = out.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare resolve test") });
            resolver.encode(gpu, &mut encoder, &depth, DepthConvention::Direct, &patches, &out_view);
            gpu.queue.submit([encoder.finish()]);
            let texels = read_results(gpu, &out);
            let shares: Vec<f32> = texels[..patches.len()].iter().map(|t| t[0]).collect();
            println!("flare resolve gate ({format:?}): shares {shares:?}, half-off total {}", texels[4][2]);
            assert_eq!(shares[0], 0.0, "{format:?}: behind the wall the flare draws nothing");
            assert_eq!(shares[1], 1.0, "{format:?}: in the open it draws (the control)");
            assert_eq!(shares[2], 0.5, "{format:?}: across the wall's edge");
            assert_eq!(shares[3], 1.0, "{format:?}: in front of the wall");
            assert_eq!((shares[4], texels[4][2]), (1.0, 128.0), "{format:?}: half off the screen counts only its samples on screen");
            assert_eq!(shares[5], -1.0, "{format:?}: wholly off the screen there is no share");
            for (i, patch) in patches.iter().enumerate() {
                let counts = cpu(patch);
                assert_eq!([texels[i][1], texels[i][2]], [counts.passed as f32, counts.total as f32], "{format:?}: patch {i}, the GPU and its CPU twin agree");
            }
            assert!(texels[patches.len()..].iter().all(|t| t[0] == -1.0 && t[2] == 0.0), "{format:?}: no patch past the last");
        }
    }
}
