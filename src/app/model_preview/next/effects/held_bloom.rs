//! The snapshot's held bloom on the wgpu renderer: GL's `held_bloom`
//! (`renderer/snapshot.rs`, `RenderCore::held_bloom`).
//!
//! A snapshot draws its frame again on black and on white, in tiles when it
//! is large. A bloom built by each of those draws would be wrong twice: the
//! bright pass reads the whole picture, so on white the background itself
//! would bloom and the picture would not be linear in its background (the
//! matte's premise); and a tile's own bloom stops at its edges and is sized
//! by the tile, not the picture. So, as GL does, the snapshot builds the
//! bloom once, from the whole picture at the viewport's size on black
//! ([`HeldBloom::capture`]), and every draw after adds that bloom
//! ([`HeldBloom::hold`]): its tiles, on black and on white, each through its
//! window of the picture.
//!
//! - **Where a frame blooms** ([`BloomSite`]): a game draw names its bloom
//!   chains by their stages' names (`ObjectDraw::bloom_sites`); the chain's
//!   result is what its last stage draws into, which the composite (or the
//!   hologram's combine) reads.
//! - **Capturing**: a pass after the chain's last stage copies its result
//!   into a texture of the session's own.
//! - **Holding**: the chain's stages are left out, and a pass where the
//!   chain was draws the held texture into its result, through the draw's
//!   window `[x, y, w, h]` of the whole picture (fractions, from its bottom
//!   left: the renderer's pictures are stored bottom row first, the bloom the
//!   same way up), bilinear and clamped, as GL samples `bloom_window`; the
//!   whole picture at the size it was built at is copied back as it was.
//!   Held but never captured, the result is cleared: no bloom.
//!
//! The session is the thread's ([`HeldBloom::capture`] and
//! [`HeldBloom::hold`] set it for the draws they run), as the snapshot
//! draws in one call on one thread; with none, frames draw their own bloom.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::next::host::object_view::{FramePass, FramePassCx};
use crate::app::model_preview::next::stages::{FrameDesc, TargetRef};

/// One bloom chain of a game's frame: its stages, by name, and the key its
/// held texture is kept under (a frame may have two: Halo 4's view bloom and
/// its holograms').
#[derive(Debug, Clone, Copy)]
pub struct BloomSite {
    pub key: &'static str,
    pub is_chain: fn(&str) -> bool,
    /// Whether what reads the result reads it at its own place, by its size
    /// (a composite's bilinear `bloom_at`): then a draw other than the one
    /// that built the bloom takes the result at the frame's whole size, the
    /// held bloom read for each pixel at its place in the picture, as GL's
    /// composite reads `held_bloom` through `bloom_window` for each pixel.
    /// Where a reader's own offsets assume the chain's size (a translated
    /// DXBC composite), the result keeps its size.
    pub per_pixel: bool,
}

/// What the session's draws do with their bloom.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Capture,
    Hold { window: [f32; 4] },
}

/// The whole picture, as a window of itself.
pub const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A snapshot's held bloom: the textures captured, by site, and the hold
/// pass's pipelines, by target format.
#[derive(Default)]
pub struct HeldBloom {
    textures: Mutex<HashMap<&'static str, Held>>,
    pipelines: Mutex<HashMap<wgpu::TextureFormat, Arc<HoldPipeline>>>,
}

/// A captured bloom: the chain's result, and the size of the frame that
/// built it.
#[derive(Clone)]
struct Held {
    texture: wgpu::Texture,
    frame: [u32; 2],
}

thread_local! {
    static SESSION: RefCell<Option<(Arc<HeldBloom>, Mode)>> = const { RefCell::new(None) };
}

impl HeldBloom {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Run `draw` with its frames' blooms captured into this session.
    pub fn capture<R>(self: &Arc<Self>, draw: impl FnOnce() -> R) -> R {
        self.with(Mode::Capture, draw)
    }

    /// Run `draw` with its frames adding the captured blooms through
    /// `window` of the whole picture.
    pub fn hold<R>(self: &Arc<Self>, window: [f32; 4], draw: impl FnOnce() -> R) -> R {
        self.with(Mode::Hold { window }, draw)
    }

    fn with<R>(self: &Arc<Self>, mode: Mode, draw: impl FnOnce() -> R) -> R {
        let before = SESSION.with(|session| session.replace(Some((Arc::clone(self), mode))));
        // Put back as it was, even when the draw panics (the snapshot catches it).
        struct Restore(Option<(Arc<HeldBloom>, Mode)>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let before = self.0.take();
                SESSION.with(|session| *session.borrow_mut() = before);
            }
        }
        let _restore = Restore(before);
        draw()
    }
}

/// The window of the whole picture the thread's draws are of (`[x, y, w,
/// h]`, fractions from its bottom left): a held snapshot tile's, else the
/// whole picture. GL's `bloom_window`, which its picture effects (Halo 3's
/// suck and VISR) also placed themselves by.
pub fn hold_window() -> [f32; 4] {
    SESSION.with(|session| match session.borrow().as_ref() {
        Some((_, Mode::Hold { window })) => *window,
        _ => WHOLE,
    })
}

/// `desc` and `passes` of a draw whose blooms are `sites`, as the thread's
/// session asks (module doc); as they are with no session.
/// `size` is the frame's.
pub(in crate::app::model_preview) fn apply(sites: &[BloomSite], desc: &mut FrameDesc, passes: &mut Vec<(usize, Arc<dyn FramePass>)>, size: [u32; 2]) {
    let Some((held, mode)) = SESSION.with(|session| session.borrow().clone()) else { return };
    for site in sites {
        apply_site(&held, mode, site, desc, passes, size);
    }
}

fn apply_site(held: &Arc<HeldBloom>, mode: Mode, site: &BloomSite, desc: &mut FrameDesc, passes: &mut Vec<(usize, Arc<dyn FramePass>)>, size: [u32; 2]) {
    let chain: Vec<usize> = desc.stages.iter().enumerate().filter(|(_, stage)| (site.is_chain)(stage.name)).map(|(at, _)| at).collect();
    let (Some(&first), Some(&last)) = (chain.first(), chain.last()) else { return };
    let Some(&result) = desc.stages[last].targets.color.first() else { return };
    match mode {
        Mode::Capture => {
            passes.push((last + 1, Arc::new(CapturePass { held: Arc::clone(held), key: site.key, result })));
        }
        Mode::Hold { window } => {
            // The passes after a removed stage move up by it.
            for (at, _) in passes.iter_mut() {
                *at -= chain.iter().filter(|&&removed| removed < *at).count();
            }
            let mut index = 0;
            desc.stages.retain(|_| {
                let keep = !chain.contains(&index);
                index += 1;
                keep
            });
            // The draw that built it reads it back as built; another (a tile,
            // a larger picture) reads it for each pixel (`BloomSite::per_pixel`).
            let built_here = window == WHOLE && held.frame_of(site.key) == Some(size);
            if site.per_pixel
                && !built_here
                && let TargetRef::Frame(index) = result
                && let Some(target) = desc.targets.get_mut(index as usize)
            {
                target.size = None;
            }
            passes.push((first, Arc::new(HoldPass { held: Arc::clone(held), key: site.key, result, window })));
        }
    }
}

/// Copies the chain's result into the session's texture for its site.
struct CapturePass {
    held: Arc<HeldBloom>,
    key: &'static str,
    result: TargetRef,
}

impl FramePass for CapturePass {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String> {
        let source = cx.texture(self.result).ok_or_else(|| format!("held bloom: the frame has no {:?}", self.result))?;
        let size = source.size();
        let copy = cx.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("held bloom"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: source.format(),
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        cx.encoder.copy_texture_to_texture(source.as_image_copy(), copy.as_image_copy(), size);
        let frame = cx.targets.size;
        self.held.textures.lock().unwrap_or_else(PoisonError::into_inner).insert(self.key, Held { texture: copy, frame });
        Ok(())
    }
}

/// Draws the held texture for its site into the chain's result, through
/// the draw's window; clears it when nothing was captured.
struct HoldPass {
    held: Arc<HeldBloom>,
    key: &'static str,
    result: TargetRef,
    window: [f32; 4],
}

impl FramePass for HoldPass {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String> {
        let target = cx.texture(self.result).ok_or_else(|| format!("held bloom: the frame has no {:?}", self.result))?;
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let held = self.held.textures.lock().unwrap_or_else(PoisonError::into_inner).get(self.key).map(|held| held.texture.clone());
        let Some(held) = held else {
            let pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("held bloom: none captured"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            drop(pass);
            return Ok(());
        };
        let size = target.size();
        // The picture that built it, at its size: the bloom as it was built,
        // copied, so a held draw of the whole picture is the draw that built
        // it to the bit (a full-screen read's coordinates can land a hair
        // off a texel's centre, and an eight-bit target rounds that a step).
        if self.window == WHOLE && held.size() == size && held.format() == target.format() {
            cx.encoder.copy_texture_to_texture(held.as_image_copy(), target.as_image_copy(), size);
            return Ok(());
        }
        let pipeline = self.held.pipeline(cx.gpu, target.format());
        let block: [f32; 8] = [self.window[0], self.window[1], self.window[2], self.window[3], size.width as f32, size.height as f32, 0.0, 0.0];
        let bytes: Vec<u8> = block.iter().flat_map(|value| value.to_le_bytes()).collect();
        let uniform = cx.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("held bloom window"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cx.gpu.queue.write_buffer(&uniform, 0, &bytes);
        let held_view = held.create_view(&wgpu::TextureViewDescriptor::default());
        let group = cx.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("held bloom"),
            layout: &pipeline.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&held_view) },
                wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
            ],
        });
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("held bloom"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

/// The hold pass's pipeline for one target format.
struct HoldPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl HeldBloom {
    /// The size of the frame that built the bloom under `key`, if one did.
    fn frame_of(&self, key: &str) -> Option<[u32; 2]> {
        self.textures.lock().unwrap_or_else(PoisonError::into_inner).get(key).map(|held| held.frame)
    }

    fn pipeline(&self, gpu: &crate::app::model_preview::next::gpu::Gpu, format: wgpu::TextureFormat) -> Arc<HoldPipeline> {
        let mut pipelines = self.pipelines.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(pipelines.entry(format).or_insert_with(|| Arc::new(HoldPipeline::new(gpu, format))))
    }
}

/// The hold pass: a full-screen triangle; each texel of the target reads
/// the held bloom at its place in the window, bilinear and clamped to the
/// held texture's edges, as GL's `bloom_window` sampling does.
pub const HOLD_WGSL: &str = r#"
@group(0) @binding(0) var held: texture_2d<f32>;
struct Window {
    window: vec4<f32>,
    size: vec4<f32>,
}
@group(0) @binding(1) var<uniform> block: Window;

@vertex
fn vs_held_bloom(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_held_bloom(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let place = frag.xy / block.size.xy;
    let uv = block.window.xy + place * block.window.zw;
    let size = vec2<i32>(textureDimensions(held));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let i0 = vec2<i32>(base);
    let hi = size - vec2<i32>(1);
    let a = textureLoad(held, clamp(i0, vec2<i32>(0), hi), 0);
    let b = textureLoad(held, clamp(i0 + vec2<i32>(1, 0), vec2<i32>(0), hi), 0);
    let c = textureLoad(held, clamp(i0 + vec2<i32>(0, 1), vec2<i32>(0), hi), 0);
    let d = textureLoad(held, clamp(i0 + vec2<i32>(1, 1), vec2<i32>(0), hi), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
"#;

impl HoldPipeline {
    fn new(gpu: &crate::app::model_preview::next::gpu::Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("held bloom"), source: wgpu::ShaderSource::Wgsl(HOLD_WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("held bloom"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("held bloom"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("held bloom"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_held_bloom"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_held_bloom"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::stages::{StageDesc, TargetSet};

    fn chain_stage(name: &str) -> bool {
        name.starts_with("bloom ")
    }

    const SITE: BloomSite = BloomSite { key: "test", is_chain: chain_stage, per_pixel: false };

    fn desc() -> FrameDesc {
        let stage = |name: &'static str, color: u32| StageDesc { name, targets: TargetSet { color: vec![TargetRef::Frame(color)], ..Default::default() }, ..Default::default() };
        FrameDesc { targets: Vec::new(), stages: vec![stage("scene", 0), stage("bloom a", 1), stage("bloom b", 2), stage("composite", 3), stage("after", 4)], shaders: Vec::new() }
    }

    struct Marker;
    impl FramePass for Marker {
        fn encode(&self, _cx: &mut FramePassCx<'_>) -> Result<(), String> {
            Ok(())
        }
    }

    /// With no session nothing changes (the control); capturing adds a pass
    /// after the chain's last stage and keeps every stage; holding leaves
    /// the chain's stages out and adds its pass where the chain was, the
    /// other passes moved up with the stages they follow.
    #[test]
    fn a_session_captures_after_the_chain_and_holds_in_its_place() {
        let names = |desc: &FrameDesc| desc.stages.iter().map(|stage| stage.name).collect::<Vec<_>>();
        let (mut plain, mut passes) = (desc(), vec![(4usize, Arc::new(Marker) as Arc<dyn FramePass>)]);
        apply(&[SITE], &mut plain, &mut passes, [64, 64]);
        assert_eq!(names(&plain), ["scene", "bloom a", "bloom b", "composite", "after"]);
        assert_eq!(passes.len(), 1, "no session: the control");
        let held = HeldBloom::new();
        let (mut captured, mut passes) = (desc(), vec![(4usize, Arc::new(Marker) as Arc<dyn FramePass>)]);
        held.capture(|| apply(&[SITE], &mut captured, &mut passes, [64, 64]));
        assert_eq!(names(&captured), ["scene", "bloom a", "bloom b", "composite", "after"]);
        assert_eq!(passes.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [4, 3], "after the chain's last stage");
        let (mut holding, mut passes) = (desc(), vec![(4usize, Arc::new(Marker) as Arc<dyn FramePass>)]);
        held.hold(WHOLE, || apply(&[SITE], &mut holding, &mut passes, [64, 64]));
        assert_eq!(names(&holding), ["scene", "composite", "after"]);
        assert_eq!(passes.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [2, 1], "the marker moved up two; the hold where the chain was");
        assert!(SESSION.with(|session| session.borrow().is_none()), "the session ends with its draws");
    }

    /// Held for a draw other than the one that built it, a per-pixel site's
    /// result takes the frame's size; the draw that built it (the whole
    /// window, the same frame size) keeps the chain's, as does a site whose
    /// reader assumes the chain's size (the control).
    #[test]
    fn a_tile_takes_a_per_pixel_result_at_the_frames_size() {
        use crate::app::model_preview::next::stages::TargetDesc;
        let with_targets = || {
            let mut frame = desc();
            frame.targets = (0..5).map(|_| TargetDesc { name: "t", format: wgpu::TextureFormat::Rgba16Float, size: Some([0, 4]) }).collect();
            frame
        };
        let per_pixel = BloomSite { per_pixel: true, ..SITE };
        let held = HeldBloom::new();
        let texture = |held: &HeldBloom| {
            let Some(gpu) = crate::app::model_preview::next::harness::device::gpu() else { return false };
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            held.textures.lock().unwrap().insert("test", Held { texture, frame: [64, 64] });
            true
        };
        let result_size = |site: BloomSite, window: [f32; 4], size: [u32; 2]| {
            let (mut frame, mut passes) = (with_targets(), Vec::new());
            held.hold(window, || apply(&[site], &mut frame, &mut passes, size));
            frame.targets[2].size
        };
        assert_eq!(result_size(per_pixel, [0.0, 0.0, 0.5, 0.5], [32, 32]), None, "a tile: the frame's size");
        assert_eq!(result_size(SITE, [0.0, 0.0, 0.5, 0.5], [32, 32]), Some([0, 4]), "a reader of the chain's size keeps it: the control");
        if texture(&held) {
            assert_eq!(result_size(per_pixel, WHOLE, [64, 64]), Some([0, 4]), "the draw that built it reads it as built");
            assert_eq!(result_size(per_pixel, WHOLE, [128, 128]), None, "a larger picture: the frame's size");
        }
    }

    /// GPU: the hold pass draws its window of the held bloom: a held 4×4
    /// texture red on its left half and blue on its right, read through the
    /// window's left half, is red outweighing blue everywhere; through the
    /// whole window (the control) the blue half shows.
    #[test]
    fn the_hold_pass_reads_its_window_of_the_held_bloom() {
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("the_hold_pass_reads_its_window_of_the_held_bloom") else { return };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = |label| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        // Left half red, right half blue.
        let mut texels = Vec::new();
        for _ in 0..4 {
            for x in 0..4 {
                texels.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let source = texture("held source");
        gpu.queue.write_texture(
            source.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: Some(4) },
            wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        );
        let held = HeldBloom::new();
        held.textures.lock().unwrap().insert("test", Held { texture: source, frame: [4, 4] });
        let draw = |window: [f32; 4]| {
            let target = texture("held target");
            let pipeline = held.pipeline(gpu, format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("held test") });
            // Drawn directly: the pass's own draw, onto `target`.
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            let block: [f32; 8] = [window[0], window[1], window[2], window[3], 4.0, 4.0, 0.0, 0.0];
            let bytes: Vec<u8> = block.iter().flat_map(|value| value.to_le_bytes()).collect();
            let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            gpu.queue.write_buffer(&uniform, 0, &bytes);
            let held_texture = held.textures.lock().unwrap().get("test").map(|held| held.texture.clone()).unwrap();
            let held_view = held_texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&held_view) },
                    wgpu::BindGroupEntry { binding: 1, resource: uniform.as_entire_binding() },
                ],
            });
            {
                let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                render.set_pipeline(&pipeline.pipeline);
                render.set_bind_group(0, &group, &[]);
                render.draw(0..3, 0..1);
            }
            gpu.queue.submit([encoder.finish()]);
            crate::app::model_preview::next::gpu::readback::read_back(gpu, &target, wgpu::TextureAspect::All, 0, 0)
        };
        let left = draw([0.0, 0.0, 0.5, 1.0]);
        // The window's right edge meets the blue half, which the bilinear
        // read lets in a little: red still outweighs it everywhere.
        assert!(left.chunks(4).all(|texel| texel[0] > texel[2]), "the left half: {left:?}");
        let whole = draw(WHOLE);
        assert!(whole.chunks(4).any(|texel| texel[2] > 200), "the whole window reads the blue half too: the control");
    }
}
