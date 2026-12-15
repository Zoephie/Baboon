//! The editor's overlay: lines drawn over a finished frame (selection
//! boxes, the hover highlight; P2's markers and volumes later), depth
//! tested against the frame's depth, with an optional see-through pass that
//! draws the hidden parts faint; then the gizmo's handles
//! ([`OverlayInput::on_top`]) with no depth test, so they stay visible and
//! reachable inside the object they move. Owned by P1-C.
//!
//! It is its own render pass after `run_frame`, not a [`FrameDesc`](super::FrameDesc)
//! stage: every `DrawableTags` bit is taken, so no stage could select only
//! its instances, and as its own pass it stays out of the layer filter, the
//! portal walk and picking. It writes the LDR target (sRGB-encoded values,
//! as the frame's last pass leaves it), RGB only, and attaches the scene
//! depth read-only (reversed: nearer is greater). Each call makes its own
//! buffers, so two views drawn on one encoder never share them.

use wgpu::util::DeviceExt as _;

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
use crate::app::model_preview::next::scene::Aabb;
use crate::app::model_preview::next::scene::bounds::transform_point;

/// One end of a line: a world point and its colour (sRGB-encoded, alpha
/// the line's opacity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayVertex {
    pub position: [f32; 3],
    pub colour: [u8; 4],
}

/// The selection's boxes (amber).
pub const SELECTION_COLOUR: [u8; 4] = [255, 196, 32, 255];
/// The box under the cursor (white).
pub const HOVER_COLOUR: [u8; 4] = [255, 255, 255, 255];
/// Every placement's box, when shown (a dim blue).
pub const PLACEMENT_COLOUR: [u8; 4] = [96, 160, 255, 200];
/// The opacity of a line's hidden parts in the see-through pass.
pub const SEE_THROUGH_ALPHA: f32 = 0.35;

/// A line list (each pair of vertices is one line) and a triangle list
/// (each three of `triangles` one filled triangle, for Sapien's debug
/// polygons: Halo CE's and Halo 2's invisible collision surfaces with the
/// camera outside the BSP, `overlay::outside_bsp`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayLines {
    pub vertices: Vec<OverlayVertex>,
    pub triangles: Vec<OverlayVertex>,
    /// The lines write the depth they pass at, so the triangles (drawn
    /// after them) are hidden behind a nearer line: Halo 2 Sapien's
    /// immediate debug lines (`rasterizer_debug_begin(1)`, MCC `0xA95B30`:
    /// `ZWRITEENABLE` 1, `ZFUNC` `LESSEQUAL`). Off: the depth is only read.
    pub write_depth: bool,
}

impl OverlayLines {
    pub fn line(&mut self, a: [f32; 3], b: [f32; 3], colour: [u8; 4]) {
        self.vertices.push(OverlayVertex { position: a, colour });
        self.vertices.push(OverlayVertex { position: b, colour });
    }

    /// One filled triangle.
    pub fn triangle(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], colour: [u8; 4]) {
        for position in [a, b, c] {
            self.triangles.push(OverlayVertex { position, colour });
        }
    }

    /// The twelve edges of a box whose corner `k` is `corner(k)` (bit 0 x,
    /// bit 1 y, bit 2 z: max where set).
    fn edges(&mut self, corner: impl Fn(usize) -> [f32; 3], colour: [u8; 4]) {
        for a in 0..8usize {
            for axis in 0..3 {
                let b = a | (1 << axis);
                if b != a {
                    self.line(corner(a), corner(b), colour);
                }
            }
        }
    }

    /// A world-axis box; nothing for an empty one.
    pub fn aabb(&mut self, b: &Aabb, colour: [u8; 4]) {
        if b.is_empty() {
            return;
        }
        self.edges(|k| std::array::from_fn(|i| if k & (1 << i) != 0 { b.max[i] } else { b.min[i] }), colour);
    }

    /// A box `local` (object space) placed by `transform` (4x3, column
    /// major).
    pub fn oriented_box(&mut self, transform: &[f32; 12], local: &Aabb, colour: [u8; 4]) {
        if local.is_empty() {
            return;
        }
        self.edges(|k| transform_point(transform, std::array::from_fn(|i| if k & (1 << i) != 0 { local.max[i] } else { local.min[i] })), colour);
    }

    /// Three axis lines through `p`, `half` long each way.
    pub fn cross(&mut self, p: [f32; 3], half: f32, colour: [u8; 4]) {
        for axis in 0..3 {
            let mut a = p;
            let mut b = p;
            a[axis] -= half;
            b[axis] += half;
            self.line(a, b, colour);
        }
    }

    pub fn extend(&mut self, other: &OverlayLines) {
        self.vertices.extend_from_slice(&other.vertices);
        self.triangles.extend_from_slice(&other.triangles);
        self.write_depth |= other.write_depth;
    }

    /// No lines and no triangles.
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.triangles.is_empty()
    }

    /// Lines held.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.vertices.len() / 2
    }

    fn bytes(&self) -> Vec<u8> {
        vertex_bytes(&self.vertices)
    }
}

fn vertex_bytes(vertices: &[OverlayVertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vertices.len() * VERTEX_BYTES as usize);
    for v in vertices {
        for c in v.position {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&v.colour);
    }
    out
}

/// What one view's overlay draws.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayInput {
    pub lines: OverlayLines,
    /// Draw the hidden parts too, at [`SEE_THROUGH_ALPHA`].
    pub see_through: bool,
    /// Lines drawn last with no depth test, whatever stands in front: the
    /// gizmo's handles, which must stay reachable inside the object they
    /// move. Their triangles are drawn too.
    pub on_top: OverlayLines,
}

impl Default for OverlayInput {
    fn default() -> Self {
        Self { lines: OverlayLines::default(), see_through: true, on_top: OverlayLines::default() }
    }
}

const VERTEX_BYTES: u64 = 16;
/// `view_proj` (64 bytes), then `params` (x: the GL depth fix-up).
const UNIFORM_BYTES: u64 = 80;

const OVERLAY_WGSL: &str = r#"
struct Overlay {
    view_proj: mat4x4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up);
    // y: the see-through opacity.
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> overlay: Overlay;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) colour: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) colour: vec4<f32>,
};

@vertex
fn vs_overlay(v: VsIn) -> VsOut {
    var clip = overlay.view_proj * vec4<f32>(v.position, 1.0);
    if (overlay.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    var out: VsOut;
    out.clip = clip;
    out.colour = v.colour;
    return out;
}

@fragment
fn fs_visible(i: VsOut) -> @location(0) vec4<f32> {
    return i.colour;
}

@fragment
fn fs_hidden(i: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(i.colour.rgb, i.colour.a * overlay.params.y);
}
"#;

/// The overlay's pipelines for one depth format.
pub struct OverlayRenderer {
    depth_format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    visible: wgpu::RenderPipeline,
    hidden: wgpu::RenderPipeline,
    visible_triangles: wgpu::RenderPipeline,
    hidden_triangles: wgpu::RenderPipeline,
    /// `visible` writing depth ([`OverlayLines::write_depth`]).
    visible_writing: wgpu::RenderPipeline,
    /// [`OverlayInput::on_top`]'s lines and triangles: no depth test.
    on_top: wgpu::RenderPipeline,
    on_top_triangles: wgpu::RenderPipeline,
}

impl OverlayRenderer {
    /// Its pipelines on `gpu`, for scene depth of `depth_format` (the
    /// targets' `depth.format`).
    pub fn new(gpu: &Gpu, depth_format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("editor overlay"), source: wgpu::ShaderSource::Wgsl(OVERLAY_WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("editor overlay"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES) },
                count: None,
            }],
        });
        let pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("editor overlay"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let attributes = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 12, shader_location: 1 },
        ];
        let buffers = [Some(wgpu::VertexBufferLayout { array_stride: VERTEX_BYTES, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })];
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::OVER,
        };
        let targets = [Some(wgpu::ColorTargetState { format: crate::app::model_preview::next::gpu::targets::LDR_FORMAT, blend: Some(blend), write_mask: wgpu::ColorWrites::COLOR })];
        let pipeline = |label, fragment: &str, compare, topology, write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_overlay"), compilation_options: wgpu::PipelineCompilationOptions::default(), buffers: &buffers },
                primitive: wgpu::PrimitiveState { topology, front_face: wgpu::FrontFace::Cw, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fragment), compilation_options: wgpu::PipelineCompilationOptions::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Reversed depth: in front of what is drawn is GreaterEqual; behind
        // it, Less.
        let (lines, triangles) = (wgpu::PrimitiveTopology::LineList, wgpu::PrimitiveTopology::TriangleList);
        let visible = pipeline("editor overlay", "fs_visible", wgpu::CompareFunction::GreaterEqual, lines, false);
        let hidden = pipeline("editor overlay see-through", "fs_hidden", wgpu::CompareFunction::Less, lines, false);
        let visible_triangles = pipeline("editor overlay triangles", "fs_visible", wgpu::CompareFunction::GreaterEqual, triangles, false);
        let hidden_triangles = pipeline("editor overlay see-through triangles", "fs_hidden", wgpu::CompareFunction::Less, triangles, false);
        let visible_writing = pipeline("editor overlay depth-writing lines", "fs_visible", wgpu::CompareFunction::GreaterEqual, lines, true);
        let on_top = pipeline("editor overlay on top", "fs_visible", wgpu::CompareFunction::Always, lines, false);
        let on_top_triangles = pipeline("editor overlay on top triangles", "fs_visible", wgpu::CompareFunction::Always, triangles, false);
        Self { depth_format, layout, visible, hidden, visible_triangles, hidden_triangles, visible_writing, on_top, on_top_triangles }
    }

    /// Record `input`'s lines over `targets` (after the frame, on the same
    /// encoder), seen from `view`. Nothing for no lines or a depth target of
    /// another format.
    pub fn draw(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, targets: &SceneTargets, view: &View, input: &OverlayInput) {
        if (input.lines.is_empty() && input.on_top.is_empty()) || targets.depth.format != self.depth_format {
            return;
        }
        let device = &gpu.device;
        let mut uniform = Vec::with_capacity(UNIFORM_BYTES as usize);
        for column in view.view_projection() {
            for v in column {
                uniform.extend_from_slice(&v.to_le_bytes());
            }
        }
        let fixup = if view.depth == DepthConvention::GlFixup { 1.0f32 } else { 0.0 };
        for v in [fixup, SEE_THROUGH_ALPHA, 0.0, 0.0] {
            uniform.extend_from_slice(&v.to_le_bytes());
        }
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("editor overlay"), contents: &uniform, usage: wgpu::BufferUsages::UNIFORM });
        // wgpu refuses an empty buffer: one of the two lists may be.
        let buffer = |label, bytes: Vec<u8>| (!bytes.is_empty()).then(|| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &bytes, usage: wgpu::BufferUsages::VERTEX }));
        let vertices = buffer("editor overlay lines", input.lines.bytes());
        let triangles = buffer("editor overlay triangles", vertex_bytes(&input.lines.triangles));
        let top_vertices = buffer("editor overlay on-top lines", input.on_top.bytes());
        let top_triangles = buffer("editor overlay on-top triangles", vertex_bytes(&input.on_top.triangles));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("editor overlay"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("editor overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.ldr.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            // Read-only (no depth or stencil operations) unless the lines
            // write depth.
            depth_stencil_attachment: Some(match input.lines.write_depth {
                false => wgpu::RenderPassDepthStencilAttachment { view: &targets.depth.view, depth_ops: None, stencil_ops: None },
                true => {
                    let depth = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
                    let stencil = targets.depth.format.has_stencil_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store });
                    wgpu::RenderPassDepthStencilAttachment { view: &targets.depth.view, depth_ops: Some(depth), stencil_ops: stencil }
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &group, &[]);
        // The lines, then the triangles over them (Sapien's translucent
        // debug polygons come after its opaque lines: Halo CE's cache draws
        // its opaque list first, Halo 2's cached polygons follow the
        // immediate lines).
        let lines_visible = if input.lines.write_depth { &self.visible_writing } else { &self.visible };
        let lists = [(vertices.as_ref(), input.lines.vertices.len(), &self.hidden, lines_visible), (triangles.as_ref(), input.lines.triangles.len(), &self.hidden_triangles, &self.visible_triangles)];
        for (buffer, count, hidden, visible) in lists {
            let Some(buffer) = buffer else { continue };
            let count = count as u32;
            pass.set_vertex_buffer(0, buffer.slice(..));
            if input.see_through {
                pass.set_pipeline(hidden);
                pass.draw(0..count, 0..1);
            }
            pass.set_pipeline(visible);
            pass.draw(0..count, 0..1);
        }
        // The on-top lists last, over everything the frame and the lists
        // above drew.
        let on_top = [(top_vertices.as_ref(), input.on_top.vertices.len(), &self.on_top), (top_triangles.as_ref(), input.on_top.triangles.len(), &self.on_top_triangles)];
        for (buffer, count, pipeline) in on_top {
            let Some(buffer) = buffer else { continue };
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.set_pipeline(pipeline);
            pass.draw(0..count as u32, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
    use crate::app::model_preview::next::harness::device;
    use blam_tags::math::RealPoint3d;

    const SIZE: [u32; 2] = [320, 240];

    #[test]
    fn a_box_has_twelve_edges() {
        let mut lines = OverlayLines::default();
        lines.aabb(&Aabb { min: [0.0; 3], max: [1.0; 3] }, SELECTION_COLOUR);
        assert_eq!(lines.len(), 12);
        lines.aabb(&Aabb::EMPTY, SELECTION_COLOUR);
        assert_eq!(lines.len(), 12, "an empty box draws nothing");
        assert_eq!(lines.bytes().len(), 24 * VERTEX_BYTES as usize);
    }

    /// Clear the targets: LDR black, depth to `depth` (0 = far, 1 = near).
    fn clear(gpu: &Gpu, targets: &SceneTargets, depth: f32) {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("overlay test clear") });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("overlay test clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.ldr.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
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

    /// The brightest red within a pixel of `at` (GL row order: row 0 at the
    /// bottom), and the whole picture's count of lit pixels.
    fn red_near(pixels: &[u8], at: [f32; 2]) -> u8 {
        let (x, y) = (at[0].round() as i64, at[1].round() as i64);
        let mut best = 0;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (px, py) = (x + dx, y + dy);
                if px < 0 || py < 0 || px >= i64::from(SIZE[0]) || py >= i64::from(SIZE[1]) {
                    continue;
                }
                best = best.max(pixels[(py as usize * SIZE[0] as usize + px as usize) * 4]);
            }
        }
        best
    }

    /// A box ahead of the camera: its colour is at its projected corner over
    /// a far (cleared) depth; with no lines, nothing is (the control). Behind
    /// a near depth only the see-through pass shows it, faint; with
    /// see-through off, not at all (the control).
    #[test]
    fn the_box_colour_is_at_its_projected_corner_and_hidden_parts_are_faint() {
        let Some(gpu) = device::gpu_for("overlay") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let renderer = OverlayRenderer::new(gpu, targets.depth.format);
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let world = Aabb { min: [10.0, -2.0, -1.5], max: [12.0, 2.0, 1.5] };
        let red = [255, 0, 0, 255];
        let mut lines = OverlayLines::default();
        lines.aabb(&world, red);
        // The near top-left corner, in GL rows (the selection module's
        // projection is y-down).
        let corner = crate::app::model_preview::next::editor::selection::project_to_screen(&view, [10.0, 2.0, 1.5]).expect("ahead");
        let gl = [corner[0], SIZE[1] as f32 - corner[1]];
        let shoot = |depth: f32, input: &OverlayInput| {
            clear(gpu, &targets, depth);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("overlay test") });
            renderer.draw(gpu, &mut encoder, &targets, &view, input);
            gpu.queue.submit([encoder.finish()]);
            read_back_rgba8(gpu, &targets.ldr)
        };
        let shown = shoot(0.0, &OverlayInput { lines: lines.clone(), see_through: true, ..OverlayInput::default() });
        assert!(red_near(&shown, gl) > 200, "the box's corner at {gl:?}");
        let none = shoot(0.0, &OverlayInput::default());
        assert_eq!(red_near(&none, gl), 0, "control: no lines, no colour");
        assert!(none.as_chunks::<4>().0.iter().all(|p| p[0] == 0));
        let hidden = shoot(1.0, &OverlayInput { lines: lines.clone(), see_through: true, ..OverlayInput::default() });
        let faint = red_near(&hidden, gl);
        // The see-through alpha blended once per edge over the corner pixel
        // (two or three of the box's edges meet there): 1 - (1 - a)^k.
        let blended = |k: i32| 255.0 * (1.0 - (1.0 - SEE_THROUGH_ALPHA).powi(k));
        assert!((1..=3).any(|k| (f32::from(faint) - blended(k)).abs() <= 3.0), "behind the depth: faint ({faint}), the alpha over 1 to 3 edges");
        let off = shoot(1.0, &OverlayInput { lines, see_through: false, ..OverlayInput::default() });
        assert_eq!(red_near(&off, gl), 0, "control: see-through off hides it");
    }

    /// The gizmo's on-top lines show at full colour behind a near depth,
    /// see-through off; the same lines in the depth-tested list are hidden
    /// there (the control).
    #[test]
    fn on_top_lines_show_through_what_stands_in_front() {
        let Some(gpu) = device::gpu_for("overlay on top") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let renderer = OverlayRenderer::new(gpu, targets.depth.format);
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let mut lines = OverlayLines::default();
        lines.aabb(&Aabb { min: [10.0, -2.0, -1.5], max: [12.0, 2.0, 1.5] }, [255, 0, 0, 255]);
        let corner = crate::app::model_preview::next::editor::selection::project_to_screen(&view, [10.0, 2.0, 1.5]).expect("ahead");
        let gl = [corner[0], SIZE[1] as f32 - corner[1]];
        let shoot = |input: &OverlayInput| {
            clear(gpu, &targets, 1.0);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("overlay on-top test") });
            renderer.draw(gpu, &mut encoder, &targets, &view, input);
            gpu.queue.submit([encoder.finish()]);
            read_back_rgba8(gpu, &targets.ldr)
        };
        let on_top = shoot(&OverlayInput { see_through: false, on_top: lines.clone(), ..OverlayInput::default() });
        assert!(red_near(&on_top, gl) > 200, "on top: full colour behind the near depth");
        let tested = shoot(&OverlayInput { lines, see_through: false, ..OverlayInput::default() });
        assert_eq!(red_near(&tested, gl), 0, "control: the depth-tested list is hidden there");
    }

    /// Halo 2's debug lines write depth: a translucent triangle drawn after
    /// a nearer line is hidden on the line's pixels, which stay the line's
    /// colour; the control, the same lines reading depth only, has the
    /// triangle's red blended over them. Away from the line the triangle
    /// shows either way.
    #[test]
    fn depth_writing_lines_hide_the_triangles_behind_them() {
        let Some(gpu) = device::gpu_for("overlay") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let renderer = OverlayRenderer::new(gpu, targets.depth.format);
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 };
        let view = camera.view(SIZE);
        let mut lines = OverlayLines::default();
        lines.line([10.0, -1.0, 0.0], [10.0, 1.0, 0.0], [0, 255, 0, 255]);
        lines.triangle([12.0, -3.0, -3.0], [12.0, 3.0, -3.0], [12.0, 0.0, 3.0], [255, 0, 0, 64]);
        let shoot = |write_depth: bool| {
            clear(gpu, &targets, 0.0);
            let input = OverlayInput { lines: OverlayLines { write_depth, ..lines.clone() }, see_through: false, ..OverlayInput::default() };
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("overlay depth-writing test") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &input);
            gpu.queue.submit([encoder.finish()]);
            read_back_rgba8(gpu, &targets.ldr)
        };
        // The line's greenest pixel in the middle column, and a pixel of the
        // triangle off the line (the middle column, three eighths up).
        let at = |pixels: &[u8], x: u32, y: u32| -> [u8; 4] {
            let i = (y as usize * SIZE[0] as usize + x as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        let on_line = |pixels: &[u8]| (0..SIZE[1]).map(|y| at(pixels, SIZE[0] / 2, y)).max_by_key(|p| p[1]).expect("a column");
        let written = shoot(true);
        let read_only = shoot(false);
        let (w, r) = (on_line(&written), on_line(&read_only));
        println!("on the line: writing {w:?}, reading only {r:?}");
        assert!(w[1] > 240 && w[0] <= 4, "writing depth: the line stays green ({w:?})");
        assert!(r[0] >= 40 && r[1] < 230, "control, reading only: the triangle's red over the line ({r:?})");
        for pixels in [&written, &read_only] {
            let off = at(pixels, SIZE[0] / 2, SIZE[1] * 3 / 8);
            assert!(off[0] >= 40 && off[1] == 0, "the triangle off the line ({off:?})");
        }
    }
}
