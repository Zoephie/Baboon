//! Labels hidden behind the level: with see-through overlays off, a label
//! whose anchor the frame's depth covers is not drawn, as its marker's lines
//! are not (`stages::overlay`'s visible pass, `GreaterEqual` on reversed
//! depth). With see-through on every label draws, as Sapien draws its label
//! text with no depth test.
//!
//! The labels are egui text painted over the view, so the test is made on
//! the GPU after the frame and read back a frame or more late, as the Halo 3
//! exposure meter reads its surface (`games::halo3::exposure`): the view
//! asks ([`request`]) for the anchors its labels sit at, the paint callback
//! records one texel per anchor against the frame's depth
//! ([`LabelProbe::probe`]) and hands what has come back to the view
//! ([`LabelProbe::collect`]), which hides the labels found covered
//! ([`LabelOcclusion::hidden`]). Each view has its own probe (the host keeps
//! it with the view's targets), and a read-back buffer is mapped only once
//! the commands copying into it are submitted
//! (`CommandEncoder::map_buffer_on_submit`): mapped any earlier, while
//! another view's frame is still being recorded on the same encoder, the
//! submit fails (`Buffer ... is still mapped`). An anchor not yet answered
//! stays hidden until its answer comes (a label does not pop up over a wall for a frame
//! as the view turns to it); an answer from an earlier view holds until the
//! next one lands (labels do not flicker while panning).

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash as _, Hasher as _};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use wgpu::util::DeviceExt as _;

use super::FrameOverlay;
use super::labels::{MAX_LABELS, place_labels};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};

/// How far (world units) an anchor is moved toward the eye before its depth
/// is compared: a point on a surface (a start location on the floor) is not
/// hidden by that surface.
pub const ANCHOR_BIAS: f32 = 0.02;

/// While the view's answer is for another request, it repaints this soon...
const PENDING_REPAINT: std::time::Duration = std::time::Duration::from_millis(30);
/// ...at most this many times for one request (a view that never draws its
/// level never answers).
const MAX_PENDING_REPAINTS: u32 = 30;

/// Anchors remembered across answers before the memory starts again (a level
/// has far fewer labels; a level change leaves the old ones behind).
const MAX_REMEMBERED: usize = 8192;

/// An anchor's key: its coordinates' bits.
fn anchor_key(at: [f32; 3]) -> [u32; 3] {
    at.map(f32::to_bits)
}

/// What the view knows of its labels' anchors, shared between the view
/// (which reads it) and the paint callback (which answers into it).
#[derive(Default)]
pub struct LabelOcclusion {
    inner: Mutex<Answer>,
}

#[derive(Default)]
struct Answer {
    /// The last answer: each anchor's visibility.
    visible: HashMap<[u32; 3], bool>,
    /// The request it answered.
    answered: Option<u64>,
    /// The last request and the repaints asked for it.
    pending: Option<(u64, u32)>,
}

impl LabelOcclusion {
    /// Whether the anchor `at` is hidden: its latest answer found it covered
    /// by the level, or it has had no answer yet.
    pub fn hidden(&self, at: [f32; 3]) -> bool {
        self.inner.lock().map_or(true, |answer| answer.visible.get(&anchor_key(at)) != Some(&true))
    }

    /// Record the answer to request `key`: `visible[i]` for `anchors[i]`.
    pub fn answer(&self, key: u64, anchors: &[[f32; 3]], visible: &[bool]) {
        if let Ok(mut answer) = self.inner.lock() {
            // Answers merge: an anchor this one did not test keeps its last.
            if answer.visible.len() + anchors.len() > MAX_REMEMBERED {
                answer.visible.clear();
            }
            answer.visible.extend(anchors.iter().zip(visible).map(|(&at, &v)| (anchor_key(at), v)));
            answer.answered = Some(key);
        }
    }

    /// Note request `key`; whether the view should repaint to collect its
    /// answer (not yet answered, and not asked too often).
    fn note_request(&self, key: u64) -> bool {
        let Ok(mut answer) = self.inner.lock() else { return false };
        if answer.answered == Some(key) {
            return false;
        }
        let count = match answer.pending {
            Some((pending, count)) if pending == key => count + 1,
            _ => 1,
        };
        answer.pending = Some((key, count));
        count <= MAX_PENDING_REPAINTS
    }
}

/// What the paint callback tests: the anchors, at most [`MAX_LABELS`], and
/// where the answer goes.
pub struct ProbeRequest {
    pub anchors: Vec<[f32; 3]>,
    /// The view and anchors it was made for (a hash).
    pub key: u64,
    pub sink: Arc<LabelOcclusion>,
}

/// The view `id`'s occlusion answers (kept in the context's memory).
pub fn occlusion(ctx: &egui::Context, id: egui::Id) -> Arc<LabelOcclusion> {
    ctx.data_mut(|data| Arc::clone(data.get_temp_mut_or_default::<Arc<LabelOcclusion>>(id.with("label occlusion"))))
}

/// The distinct anchors of the labels `view` places, nearest first.
pub fn anchors(view: &View, frame: &FrameOverlay) -> Vec<[f32; 3]> {
    let mut seen = std::collections::HashSet::new();
    place_labels(view, &frame.out.labels).iter().map(|placed| placed.label.at).filter(|&at| seen.insert(anchor_key(at))).take(MAX_LABELS).collect()
}

/// The request view `id` hands its paint callback this frame: `None` while
/// labels are off, see-through is on (labels then draw regardless), or no
/// label is placed. Asks for a repaint while its answer has not come.
pub fn request(ctx: &egui::Context, id: egui::Id, view: &View, frame: &FrameOverlay) -> Option<Arc<ProbeRequest>> {
    if !frame.labels || frame.see_through || frame.out.labels.is_empty() {
        return None;
    }
    let anchors = anchors(view, frame);
    if anchors.is_empty() {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    view.view_projection().iter().flatten().for_each(|v| v.to_bits().hash(&mut hasher));
    view.size.hash(&mut hasher);
    anchors.iter().for_each(|at| anchor_key(*at).hash(&mut hasher));
    let key = hasher.finish();
    let sink = occlusion(ctx, id);
    if sink.note_request(key) {
        ctx.request_repaint_after(PENDING_REPAINT);
    }
    Some(Arc::new(ProbeRequest { anchors, key, sink }))
}

/// `view_proj` (64 bytes), `params` (x: the GL depth fix-up, y: anchors,
/// zw: the depth target's size), `eye` (xyz; w: [`ANCHOR_BIAS`]), then the
/// anchors.
const HEADER_BYTES: u64 = 96;
const UNIFORM_BYTES: u64 = HEADER_BYTES + 16 * MAX_LABELS as u64;
/// The answer target's format: one texel per anchor, red 1 when visible.
const ANSWER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The answer row's bytes, padded to the copy alignment.
const ROW: u64 = (MAX_LABELS as u64 * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;
/// At most this many answers wait to be read (a stalled GPU skips frames).
const MAX_IN_FLIGHT: usize = 4;

fn probe_wgsl() -> String {
    format!(
        r#"
struct Probe {{
    view_proj: mat4x4<f32>,
    params: vec4<f32>,
    eye: vec4<f32>,
    anchors: array<vec4<f32>, {MAX_LABELS}>,
}};
@group(0) @binding(0) var<uniform> probe: Probe;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex
fn vs_probe(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}}

// As the overlay's vertex stage (`stages::overlay`), before its y flip.
fn clip_of(p: vec3<f32>) -> vec4<f32> {{
    var clip = probe.view_proj * vec4<f32>(p, 1.0);
    if (probe.params.x > 0.5) {{
        clip.z = (clip.z + clip.w) * 0.5;
    }}
    return clip;
}}

@fragment
fn fs_probe(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    let i = u32(at.x);
    if (f32(i) >= probe.params.y) {{
        return vec4<f32>(0.0);
    }}
    let anchor = probe.anchors[i].xyz;
    let clip = clip_of(anchor);
    if (clip.w <= 1e-6) {{
        return vec4<f32>(0.0, 1.0, 0.0, 1.0);
    }}
    let ndc = clip.xy / clip.w;
    let size = probe.params.zw;
    // The overlay flips y, so the depth target's rows run up the view
    // (GL row order): row = (1 + ndc.y) / 2 * height.
    let pixel = vec2<f32>((ndc.x * 0.5 + 0.5) * size.x, (ndc.y * 0.5 + 0.5) * size.y);
    let texel = clamp(vec2<i32>(floor(pixel)), vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    let stored = textureLoad(scene_depth, texel, 0);
    let to_eye = probe.eye.xyz - anchor;
    let distance = length(to_eye);
    let nudged = anchor + to_eye / max(distance, 1e-6) * min(probe.eye.w, distance * 0.5);
    let near = clip_of(nudged);
    // Reversed depth: the overlay's visible pass is GreaterEqual.
    let visible = near.z / near.w >= stored;
    return vec4<f32>(select(0.0, 1.0, visible), 1.0, 0.0, 1.0);
}}
"#
    )
}

/// A buffer's state: waiting for its copy's submission and map, mapped,
/// failed.
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

/// Collects a slot may wait for its map before it is given up: its encoder
/// was dropped unsubmitted (a frame that failed), so its map never comes.
const MAX_WAIT: u32 = 240;

/// One frame's answer, on its way back.
struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    request: Arc<ProbeRequest>,
    /// Collects it has waited through.
    waited: u32,
}

/// The paint callback's half: tests anchors against the frame's depth and
/// reads the answers back without waiting on the GPU.
pub struct LabelProbe {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    answers: wgpu::Texture,
    answers_view: wgpu::TextureView,
    /// Answers in flight, oldest first.
    slots: VecDeque<Slot>,
    /// Buffers read and free again.
    free: Vec<wgpu::Buffer>,
}

impl LabelProbe {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("label occlusion"), source: wgpu::ShaderSource::Wgsl(probe_wgsl().into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("label occlusion"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES) },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("label occlusion"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("label occlusion"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_probe"), compilation_options: wgpu::PipelineCompilationOptions::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_probe"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState { format: ANSWER_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let answers = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("label occlusion answers"),
            size: wgpu::Extent3d { width: MAX_LABELS as u32, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ANSWER_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let answers_view = answers.create_view(&wgpu::TextureViewDescriptor::default());
        Self { pipeline, layout, answers, answers_view, slots: VecDeque::new(), free: Vec::new() }
    }

    /// Hand the answers that have arrived to their views. Nothing is mapped
    /// here: each copy maps itself once submitted ([`Self::probe`]), so a
    /// copy recorded but not yet submitted (another view's, on the encoder
    /// still being recorded) is never mapped under it.
    pub fn collect(&mut self, gpu: &Gpu) {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        while let Some(slot) = self.slots.front_mut() {
            match slot.state.load(Ordering::Acquire) {
                MAPPED => {
                    let slot = self.slots.pop_front().expect("a front slot");
                    if let Ok(mapped) = slot.buffer.slice(..).get_mapped_range() {
                        let visible = answer_texels(&mapped, slot.request.anchors.len());
                        slot.request.sink.answer(slot.request.key, &slot.request.anchors, &visible);
                    }
                    slot.buffer.unmap();
                    self.free.push(slot.buffer);
                }
                FAILED => {
                    self.slots.pop_front();
                }
                _ if slot.waited >= MAX_WAIT => {
                    // Never submitted: the buffer goes with it (it may yet
                    // be mapped by a late submit, so it is not reused).
                    self.slots.pop_front();
                }
                _ => {
                    slot.waited += 1;
                    break;
                }
            }
        }
    }

    /// Record `request`'s test against `targets`' depth as drawn from
    /// `view` (after the frame, on the same encoder), and the copy of its
    /// answer; nothing when too many answers already wait.
    pub fn probe(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, targets: &SceneTargets, view: &View, request: &Arc<ProbeRequest>) {
        if self.slots.len() >= MAX_IN_FLIGHT || request.anchors.is_empty() {
            return;
        }
        let buffer = self.free.pop().unwrap_or_else(|| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("label occlusion read-back"),
                size: ROW,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        self.record(gpu, encoder, targets, view, &request.anchors, &buffer);
        // Mapped when the encoder's commands are submitted, not before.
        let state = Arc::new(AtomicU8::new(MAPPING));
        let mapped = Arc::clone(&state);
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
            mapped.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
        });
        self.slots.push_back(Slot { buffer, state, request: Arc::clone(request), waited: 0 });
    }

    /// The test's pass and the copy of its answer row into `buffer`.
    fn record(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, targets: &SceneTargets, view: &View, anchors: &[[f32; 3]], buffer: &wgpu::Buffer) {
        let device = &gpu.device;
        let count = anchors.len().min(MAX_LABELS);
        let mut uniform = Vec::with_capacity(UNIFORM_BYTES as usize);
        let mut push = |v: f32| uniform.extend_from_slice(&v.to_le_bytes());
        for column in view.view_projection() {
            column.into_iter().for_each(&mut push);
        }
        let fixup = if view.depth == DepthConvention::GlFixup { 1.0 } else { 0.0 };
        [fixup, count as f32, targets.size[0] as f32, targets.size[1] as f32].into_iter().for_each(&mut push);
        [view.position[0], view.position[1], view.position[2], ANCHOR_BIAS].into_iter().for_each(&mut push);
        for k in 0..MAX_LABELS {
            let at = anchors.get(k).copied().unwrap_or_default();
            [at[0], at[1], at[2], 1.0].into_iter().for_each(&mut push);
        }
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("label occlusion"), contents: &uniform, usage: wgpu::BufferUsages::UNIFORM });
        let depth = targets.depth.texture.create_view(&wgpu::TextureViewDescriptor { label: Some("label occlusion depth"), aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("label occlusion"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth) },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("label occlusion"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.answers_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.answers, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW as u32), rows_per_image: None } },
            wgpu::Extent3d { width: MAX_LABELS as u32, height: 1, depth_or_array_layers: 1 },
        );
    }
}

/// The first `count` texels' answers: red set is visible.
fn answer_texels(row: &[u8], count: usize) -> Vec<bool> {
    row.as_chunks::<4>().0.iter().take(count).map(|texel| texel[0] >= 128).collect()
}

#[cfg(test)]
mod tests {
    use super::super::labels::shown_labels;
    use super::super::{LabelRole, OverlayOut, WorldLabel};
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::harness::device;
    use blam_tags::math::RealPoint3d;

    const SIZE: [u32; 2] = [320, 240];

    fn label(at: [f32; 3], text: &str) -> WorldLabel {
        WorldLabel { at, text: text.to_owned(), colour: [255; 4], role: LabelRole::Name, subject: None }
    }

    /// Clear `targets`' depth to `depth` (reversed: 0 far, 1 near).
    fn clear_depth(gpu: &Gpu, targets: &SceneTargets, depth: f32) {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion test clear") });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("occlusion test clear"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.depth.view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(depth), store: wgpu::StoreOp::Store }),
                    stencil_ops: targets.depth.format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// A wall across the whole view 5 units ahead (the depth a point there
    /// writes): a label 10 ahead is behind it, one 3 ahead in open view.
    /// With see-through off the one behind the wall is hidden and the open
    /// one shown (the control); with it on both show, as Sapien draws them.
    /// Through the live path: request, probe, collect until answered.
    #[test]
    fn a_label_behind_a_wall_hides_unless_overlays_are_see_through() {
        let Some(gpu) = device::gpu_for("label occlusion") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let clip = view.clip([5.0, 0.0, 0.0]);
        let mut wall = clip[2] / clip[3];
        if view.depth == DepthConvention::GlFixup {
            wall = (clip[2] + clip[3]) * 0.5 / clip[3];
        }
        clear_depth(gpu, &targets, wall);
        let behind = label([10.0, 0.5, 0.2], "behind");
        let open = label([3.0, -0.5, 0.2], "open");
        let frame = FrameOverlay { out: OverlayOut { labels: vec![behind.clone(), open.clone()], ..Default::default() }, see_through: false, labels: true };

        let ctx = egui::Context::default();
        let id = egui::Id::unique("occlusion test view");
        let request = request(&ctx, id, &view, &frame).expect("see-through off asks");
        assert_eq!(request.anchors.len(), 2);
        let names = |see_through: bool| -> Vec<String> {
            let frame = FrameOverlay { see_through, ..frame.clone() };
            shown_labels(&view, &frame, &occlusion(&ctx, id)).iter().map(|p| p.label.text.clone()).collect()
        };
        assert!(names(false).is_empty(), "before their answer, new anchors are hidden (no pop-up over the wall)");
        assert_eq!(names(true), ["open", "behind"], "control: see-through on draws them unanswered");
        let mut probe = LabelProbe::new(gpu);
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion test") });
        probe.probe(gpu, &mut encoder, &targets, &view, &request);
        gpu.queue.submit([encoder.finish()]);
        let sink = occlusion(&ctx, id);
        for _ in 0..100 {
            probe.collect(gpu);
            if sink.inner.lock().unwrap().answered == Some(request.key) {
                break;
            }
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(5)) });
        }
        assert_eq!(sink.inner.lock().unwrap().answered, Some(request.key), "the answer came back");
        assert!(sink.hidden(behind.at), "the wall covers the far label's anchor");
        assert!(!sink.hidden(open.at), "control: the near one is in open view");

        assert_eq!(names(false), ["open"], "see-through off: the label behind the wall is hidden");
        assert_eq!(names(true), ["open", "behind"], "see-through on: both, as Sapien draws label text");
        assert!(request_none_when_see_through(&ctx, id, &view, &frame), "see-through on asks nothing");
    }

    /// Two views on one encoder, as egui records every paint callback's
    /// prepare before one submit (the user's split of a30 and 010_jungle:
    /// "Buffer with 'label occlusion read-back' label is still mapped").
    /// Each view's probe is its own, and a collect between one view's copy
    /// and the submit maps nothing, so every submit is clean and each view
    /// gets its own answer: view A's label behind its wall hidden, view B's
    /// (no wall) shown. Also one probe shared by both views (the old shape)
    /// over two frames, a copy of the first still mapping when the second
    /// is recorded: clean. The control: the old order (a copy recorded,
    /// mapped before its submit) does fail the submit, so the error scope
    /// sees this error.
    #[test]
    fn two_views_on_one_encoder_never_submit_a_mapped_read_back() {
        let Some(gpu) = device::gpu_for("label occlusion, two views") else { return };
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let clip = view.clip([5.0, 0.0, 0.0]);
        let mut wall = clip[2] / clip[3];
        if view.depth == DepthConvention::GlFixup {
            wall = (clip[2] + clip[3]) * 0.5 / clip[3];
        }
        let walled = SceneTargets::new(gpu, SIZE);
        clear_depth(gpu, &walled, wall);
        let open = SceneTargets::new(gpu, SIZE);
        clear_depth(gpu, &open, 0.0);
        let far = label([10.0, 0.5, 0.2], "far");
        let frame = FrameOverlay { out: OverlayOut { labels: vec![far.clone()], ..Default::default() }, see_through: false, labels: true };
        let ctx = egui::Context::default();
        let (a, b) = (egui::Id::unique("occlusion view a"), egui::Id::unique("occlusion view b"));
        let request_a = request(&ctx, a, &view, &frame).expect("view a asks");
        let request_b = request(&ctx, b, &view, &frame).expect("view b asks");
        let mut probe_a = LabelProbe::new(gpu);
        let mut probe_b = LabelProbe::new(gpu);
        let answered = |id: egui::Id, key: u64| occlusion(&ctx, id).inner.lock().unwrap().answered == Some(key);
        for frame_nr in 0..6 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion two views") });
            let submitted = crate::app::model_preview::next::gpu::with_error_scope(gpu, || {
                probe_a.collect(gpu);
                probe_a.probe(gpu, &mut encoder, &walled, &view, &request_a);
                probe_b.collect(gpu);
                probe_b.probe(gpu, &mut encoder, &open, &view, &request_b);
                gpu.queue.submit([encoder.finish()]);
            });
            assert!(submitted.is_ok(), "frame {frame_nr}: {submitted:?}");
            if answered(a, request_a.key) && answered(b, request_b.key) {
                break;
            }
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(5)) });
        }
        assert!(answered(a, request_a.key) && answered(b, request_b.key), "both views were answered");
        assert!(occlusion(&ctx, a).hidden(far.at), "view a: its wall covers the label");
        assert!(!occlusion(&ctx, b).hidden(far.at), "control: view b has no wall, its answer is its own");

        // One probe for both views, copies still mapping across frames.
        let mut shared = LabelProbe::new(gpu);
        for frame_nr in 0..3 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion shared probe") });
            let submitted = crate::app::model_preview::next::gpu::with_error_scope(gpu, || {
                shared.collect(gpu);
                shared.probe(gpu, &mut encoder, &walled, &view, &request_a);
                shared.collect(gpu);
                shared.probe(gpu, &mut encoder, &open, &view, &request_b);
                gpu.queue.submit([encoder.finish()]);
            });
            assert!(submitted.is_ok(), "shared probe, frame {frame_nr}: {submitted:?}");
        }

        // Control: mapped before its copy is submitted, the submit fails.
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("occlusion control"), size: ROW, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("occlusion control") });
        shared.record(gpu, &mut encoder, &walled, &view, &request_a.anchors, &buffer);
        let failed = crate::app::model_preview::next::gpu::with_error_scope(gpu, || {
            buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            gpu.queue.submit([encoder.finish()]);
        });
        assert!(failed.is_err(), "control: a copy into a buffer mapped before its submit fails the submit");
    }

    fn request_none_when_see_through(ctx: &egui::Context, id: egui::Id, view: &View, frame: &FrameOverlay) -> bool {
        request(ctx, id, view, &FrameOverlay { see_through: true, ..frame.clone() }).is_none()
    }

    /// A new anchor is hidden until its answer, shown after a visible one;
    /// an anchor a later answer did not test keeps its last answer (no
    /// flicker while panning); a newer answer overrides.
    #[test]
    fn unanswered_anchors_stay_hidden_and_stale_answers_hold() {
        let sink = LabelOcclusion::default();
        assert!(sink.hidden([1.0, 2.0, 3.0]), "no answer yet: hidden");
        sink.answer(1, &[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]], &[false, true]);
        assert!(sink.hidden([1.0, 2.0, 3.0]), "covered");
        assert!(!sink.hidden([4.0, 5.0, 6.0]), "control: a visible answer shows it");
        sink.answer(2, &[[7.0, 8.0, 9.0]], &[true]);
        assert!(!sink.hidden([4.0, 5.0, 6.0]), "not in the new answer: its last answer holds");
        assert!(sink.hidden([1.0, 2.0, 3.0]), "control: so does a covered one's");
        sink.answer(3, &[[4.0, 5.0, 6.0]], &[false]);
        assert!(sink.hidden([4.0, 5.0, 6.0]), "a newer answer overrides");
        assert!(sink.note_request(4), "a new request repaints");
        sink.answer(4, &[], &[]);
        assert!(!sink.note_request(4), "control: an answered one does not");
        assert!(sink.hidden([4.0, 5.0, 6.0]), "an empty answer keeps the last ones");
    }
}
