//! Scenes that test the toolkit itself: reversed depth at 10,000 units, BC
//! uploads, 200,000 instances in one draw, equal-depth multipass, more than
//! 16 textures a stage, read-back determinism. Owned by B-1.
//!
//! Each gate has a case that must fail: standard depth and equal depths for
//! the depth gate, a flipped payload byte for uploads, a missing or altered
//! instance, the multipass without `invariant gl_Position`, swapped
//! samplers, and a moved quad for determinism. The scenes port the proof
//! round's (research 3, sections 3c, 3d, 3e, 3f, 3i, 6).

use crate::app::model_preview::gen3::materials::StoredBlocksTexture as _;
use std::num::NonZeroU64;
use std::sync::Arc;

use blam_tags::bitmap::format::mip_extent;
use blam_tags::bitmap::{BitmapFormat, P8Palette, SubresourceOrder};
use wgpu::util::DeviceExt as _;

use super::device::gpu_for;
use super::gates::{Golden, check_golden, compare, compare_f32, sha256_hex};
use super::shot::shoot_into;
use crate::app::model_preview::next::gpu::pipeline::{ShaderStageDesc, VertexBufferDesc};
use blam_tags::math::half_to_f32;
use crate::app::model_preview::next::gpu::readback::{read_back, read_back_depth};
use crate::app::model_preview::next::gpu::targets::depth_format;
use crate::app::model_preview::next::gpu::texture::upload_raw;
use crate::app::model_preview::next::gpu::{
    CompareKey, CullKey, DEPTH_CLEAR, Filter, FrameUniforms, Gpu, GpuTexture, PassState, PipelineCache,
    PipelineDesc, PipelineKey, PipelineState, PolygonKey, SamplerCache, SamplerState, SceneTargets, ShaderId,
    TargetSetId, TextureKind, TextureUpload, UploadError, VertexLayoutId, upload_texture, with_error_scope,
};
use crate::app::model_preview::next::stages::FrameStats;

// ---------------------------------------------------------------- helpers

/// A deterministic byte source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }

    fn unit(&mut self) -> f32 {
        (self.next() & 0xff_ffff) as f32 / 16_777_216.0
    }
}

fn floats_to_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn bytes_to_floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// A key naming `id`'s shaders, layout and targets, with `state`.
fn key(id: u64, state: PassState) -> PipelineKey {
    PipelineKey {
        vertex: ShaderId(id),
        fragment: Some(ShaderId(id + 1)),
        layout: VertexLayoutId(id as u32),
        targets: TargetSetId(id as u32),
        state,
    }
}

/// The pipeline, built by a worker; panics with wgpu's message if it fails.
fn ready(cache: &PipelineCache, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> Arc<wgpu::RenderPipeline> {
    match cache.get_blocking(key, build) {
        PipelineState::Ready(pipeline) => pipeline,
        other => panic!("pipeline {key:?}: {other:?}"),
    }
}

/// A colour target that can be read back.
fn color_target(gpu: &Gpu, size: [u32; 2], format: wgpu::TextureFormat) -> GpuTexture {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gate target"),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTexture { texture, view, format, size: [size[0], size[1], 1], mips: 1 }
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: None },
        count: None,
    }
}

fn texture_entry(binding: u32, dimension: wgpu::TextureViewDimension, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: dimension,
            multisampled: false,
        },
        count: None,
    }
}

fn layout(gpu: &Gpu, entries: &[wgpu::BindGroupLayoutEntry]) -> Arc<wgpu::BindGroupLayout> {
    Arc::new(gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("gate"), entries }))
}

/// The frame uniforms' buffer at binding 0, sized for every pushed block.
fn uniform_resource(uniforms: &FrameUniforms) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer: uniforms.buffer().expect("flushed uniforms"),
        offset: 0,
        size: NonZeroU64::new(uniforms.binding_size()),
    })
}

fn depth_attachment(view: &wgpu::TextureView, format: wgpu::TextureFormat, load: wgpu::LoadOp<f32>) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }),
        stencil_ops: format
            .has_stencil_aspect()
            .then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
    }
}

fn color_attachment(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
    })
}

fn pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    colors: &[Option<wgpu::RenderPassColorAttachment<'_>>],
    depth: Option<wgpu::RenderPassDepthStencilAttachment<'_>>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("gate"),
        color_attachments: colors,
        depth_stencil_attachment: depth,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

const FULLSCREEN_WGSL: &str = r"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
";

// ------------------------------------------------- devices and pipelines

/// The device asks for the limits B-3's fixed locations need: 30 vertex
/// attributes (DX12's, so WARP on Windows CI; Metal gives 31), 24 varyings (TEXCOORD0–15, COLOR0–3, NORMAL0, FOG0, TANGENT0,
/// BINORMAL0), and more than 16 sampled textures a stage. The adapter's own
/// limits are requested, so the device has whatever the adapter offers.
#[test]
fn the_device_has_the_limits_the_shader_interface_needs() {
    let Some(gpu) = gpu_for("the_device_has_the_limits_the_shader_interface_needs") else { return };
    let limits = &gpu.limits;
    eprintln!(
        "limits: vertex attributes {}, inter-stage variables {}, sampled textures {}, samplers {}, colour attachments {}",
        limits.max_vertex_attributes,
        limits.max_inter_stage_shader_variables,
        limits.max_sampled_textures_per_shader_stage,
        limits.max_samplers_per_shader_stage,
        limits.max_color_attachments
    );
    assert!(limits.max_vertex_attributes >= 30, "{}", limits.max_vertex_attributes);
    assert!(limits.max_inter_stage_shader_variables >= 24, "{}", limits.max_inter_stage_shader_variables);
    assert!(limits.max_sampled_textures_per_shader_stage >= 24, "{}", limits.max_sampled_textures_per_shader_stage);
    assert!(limits.max_samplers_per_shader_stage >= 16);
    assert!(gpu.has(wgpu::Features::TEXTURE_COMPRESSION_BC), "BC is in every adapter this renderer targets");
}

/// The pipeline cache builds on workers: a request is pending, then ready;
/// asking again returns the same pipeline; a shader that doesn't compile
/// and a build closure that panics come back as `Failed` instead of
/// aborting; the pending count returns to zero. An error scope catches an
/// invalid texture.
#[test]
fn the_pipeline_cache_builds_on_workers_and_reports_failures() {
    let Some(gpu) = gpu_for("the_pipeline_cache_builds_on_workers_and_reports_failures") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let good = key(1, PassState::opaque());
    let desc = || PipelineDesc {
        label: "cache good".into(),
        vertex: ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "vs"),
        fragment: Some(ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "fs")),
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    };
    let first = cache.get_or_request(&good, desc);
    assert!(matches!(first, PipelineState::Pending | PipelineState::Ready(_)), "{first:?}");
    cache.wait_idle();
    let (PipelineState::Ready(a), PipelineState::Ready(b)) = (cache.get_or_request(&good, desc), cache.get_or_request(&good, desc)) else {
        panic!("not ready after wait_idle");
    };
    assert!(Arc::ptr_eq(&a, &b));

    let broken = key(3, PassState::opaque());
    let state = cache.get_blocking(&broken, || PipelineDesc {
        label: "cache broken".into(),
        vertex: ShaderStageDesc::glsl("#version 450 core\nvoid main() { gl_Position = undefined_thing; }", wgpu::naga::ShaderStage::Vertex),
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    });
    let PipelineState::Failed(why) = state else { panic!("a broken shader built: {state:?}") };
    eprintln!("broken shader: {why}");

    let panicking = key(5, PassState::opaque());
    assert!(matches!(cache.get_blocking(&panicking, || panic!("the build closure fails")), PipelineState::Failed(_)));
    assert_eq!(cache.pending(), 0);

    let refused = with_error_scope(gpu, || {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("zero"),
            size: wgpu::Extent3d { width: 0, height: 4, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    });
    assert!(refused.is_err(), "a zero-width texture passed validation");
}

/// LOAD-PERF A: a cache with a done hook calls it once per finished request
/// (a built pipeline and a failed one alike), on the worker; control: a
/// cache without one builds the same and calls nothing.
#[test]
fn the_pipeline_cache_calls_its_done_hook_per_request() {
    use std::sync::mpsc;
    let Some(gpu) = gpu_for("the_pipeline_cache_calls_its_done_hook_per_request") else { return };
    let desc = || PipelineDesc {
        label: "hook good".into(),
        vertex: ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "vs"),
        fragment: Some(ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "fs")),
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    };
    let cache = PipelineCache::new(gpu, 2);
    let (tx, rx) = mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    cache.on_done(Arc::new(move || {
        let _ = tx.lock().unwrap().send(());
    }));
    let _ = cache.get_or_request(&key(11, PassState::opaque()), desc);
    let _ = cache.get_or_request(&key(12, PassState::opaque()), || panic!("the build closure fails"));
    // Asked again while known: no new request, no new call.
    let _ = cache.get_or_request(&key(11, PassState::opaque()), desc);
    for _ in 0..2 {
        rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the hook is called per finished request");
    }
    assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "one call per request, not more");
    assert!(matches!(cache.peek(&key(11, PassState::opaque())), Some(PipelineState::Ready(_))));

    // Control: without a hook the same request builds the same way.
    let plain = PipelineCache::new(gpu, 2);
    assert!(matches!(plain.get_blocking(&key(11, PassState::opaque()), desc), PipelineState::Ready(_)));
}

/// LOAD-PERF B: on one busy worker, a request asked `get_or_request_first`
/// is built before the plain requests queued ahead of it, and each builds
/// what it would have; control: asked plainly, requests build in the order
/// asked.
#[test]
fn first_requests_build_before_the_rest() {
    use std::sync::mpsc;
    let Some(gpu) = gpu_for("first_requests_build_before_the_rest") else { return };
    let order = |first: bool| -> Vec<&'static str> {
        let cache = PipelineCache::new(gpu, 1);
        let built = Arc::new(std::sync::Mutex::new(Vec::new()));
        let desc = |name: &'static str, built: &Arc<std::sync::Mutex<Vec<&'static str>>>| {
            let built = Arc::clone(built);
            move || {
                built.lock().unwrap().push(name);
                PipelineDesc {
                    label: name.into(),
                    vertex: ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "vs"),
                    fragment: Some(ShaderStageDesc::wgsl(FULLSCREEN_WGSL.to_owned() + "@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }", "fs")),
                    color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
                    ..PipelineDesc::default()
                }
            }
        };
        // The worker takes the first job and holds it until the rest are
        // queued: the rest are asked only once it has started.
        let (release, gate) = mpsc::channel::<()>();
        let (started, has_started) = mpsc::channel::<()>();
        let (gate, started) = (std::sync::Mutex::new(gate), std::sync::Mutex::new(started));
        let gated = desc("busy", &built);
        let _ = cache.get_or_request(&key(21, PassState::opaque()), move || {
            let _ = started.lock().unwrap().send(());
            let _ = gate.lock().unwrap().recv();
            gated()
        });
        has_started.recv_timeout(std::time::Duration::from_secs(60)).expect("the worker takes the first job");
        let _ = cache.get_or_request(&key(22, PassState::opaque()), desc("draw a", &built));
        let _ = cache.get_or_request(&key(23, PassState::opaque()), desc("draw b", &built));
        let post = desc("post", &built);
        let _ = if first {
            cache.get_or_request_first(&key(24, PassState::opaque()), post)
        } else {
            cache.get_or_request(&key(24, PassState::opaque()), post)
        };
        release.send(()).unwrap();
        cache.wait_idle();
        for id in 21..=24 {
            assert!(matches!(cache.peek(&key(id, PassState::opaque())), Some(PipelineState::Ready(_))), "request {id}");
        }
        
        built.lock().unwrap().clone()
    };
    assert_eq!(order(true), ["busy", "post", "draw a", "draw b"]);
    assert_eq!(order(false), ["busy", "draw a", "draw b", "post"], "control: the order asked");
}

/// The pool keeps three sizes, dropping the least recently used.
#[test]
fn the_target_pool_keeps_three_sizes() {
    let Some(gpu) = gpu_for("the_target_pool_keeps_three_sizes") else { return };
    let mut pool = crate::app::model_preview::next::gpu::TargetPool::default();
    for size in [[16, 16], [32, 16], [16, 32]] {
        assert_eq!(pool.get(gpu, size).size, size);
    }
    let _ = pool.get(gpu, [16, 16]);
    let _ = pool.get(gpu, [64, 64]);
    assert_eq!(pool.len(), 3);
    assert!(pool.holds([16, 16]) && pool.holds([64, 64]) && pool.holds([16, 32]));
    assert!(!pool.holds([32, 16]), "the least recently used size stayed");
    let targets = SceneTargets::new(gpu, [0, 5]);
    assert_eq!(targets.size, [1, 5]);
}

// ---------------------------------------------------------- reversed depth

const REVZ_WGSL: &str = r"
struct Camera { projection: mat4x4<f32> }
@group(0) @binding(0) var<uniform> camera: Camera;
struct Out { @builtin(position) position: vec4<f32>, @location(0) color: vec3<f32> }
@vertex fn vs(@location(0) position: vec3<f32>, @location(1) color: vec3<f32>) -> Out {
    return Out(camera.projection * vec4<f32>(position, 1.0), color);
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
";

const REVZ_NEAR: f32 = 0.01;
const REVZ_FAR: f32 = 1e5;
const REVZ_DISTANCE: f32 = 10_000.0;
/// Depth runs DISTANCE ± TILT across the quads.
const REVZ_TILT: f32 = 50.0;
const REVZ_EXTENT: f32 = 0.4;
const REVZ_SIZE: u32 = 256;
const REVZ_WINDOW: std::ops::Range<u32> = 83..173;

/// Column-major, view space looking down -Z, clip z in 0..1; far 1e5.
fn revz_projection(reversed: bool) -> [f32; 16] {
    let focal = 1.0 / 30.0_f32.to_radians().tan();
    let (n, f) = (REVZ_NEAR, REVZ_FAR);
    let (zz, zw) = if reversed { (n / (f - n), n * f / (f - n)) } else { (f / (n - f), n * f / (n - f)) };
    [focal, 0.0, 0.0, 0.0, 0.0, focal, 0.0, 0.0, 0.0, 0.0, zz, -1.0, 0.0, 0.0, zw, 0.0]
}

/// A quad over NDC ±EXTENT, `left` units away at its left edge and `right`
/// at its right; position and colour per vertex.
fn revz_quad(left: f32, right: f32, color: [f32; 3]) -> Vec<f32> {
    let focal = 1.0 / 30.0_f32.to_radians().tan();
    let ray = REVZ_EXTENT / focal;
    let corner = |sx: f32, sy: f32| {
        let d = if sx < 0.0 { left } else { right };
        [sx * ray * d, sy * ray * d, -d, color[0], color[1], color[2]]
    };
    let (a, b, c, d) = (corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0));
    [a, b, c, c, b, d].concat()
}

/// Draw the near (red) and far (green) quads `s` apart in the given order;
/// the picture, and pixels in the window not showing the near quad.
fn revz_draw(gpu: &Gpu, cache: &PipelineCache, reversed: bool, s: f32, near_first: bool) -> (Vec<u8>, usize) {
    let near = revz_quad(REVZ_DISTANCE - REVZ_TILT, REVZ_DISTANCE + REVZ_TILT, [1.0, 0.0, 0.0]);
    let far = revz_quad(REVZ_DISTANCE - REVZ_TILT + s, REVZ_DISTANCE + REVZ_TILT + s, [0.0, 1.0, 0.0]);
    let vertices = if near_first { [near, far].concat() } else { [far, near].concat() };
    let buffer = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("revz quads"),
        contents: &floats_to_bytes(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let mut uniforms = FrameUniforms::default();
    let offset = uniforms.push(&floats_to_bytes(&revz_projection(reversed)));
    uniforms.flush(gpu);

    let group_layout = layout(gpu, &[uniform_entry(0, wgpu::ShaderStages::VERTEX)]);
    let depth_fmt = depth_format(gpu);
    let state = PassState {
        cull: CullKey::NONE,
        depth_compare: if reversed { CompareKey::default() } else { CompareKey::new(wgpu::CompareFunction::LessEqual) },
        ..PassState::opaque()
    };
    let build_layout = group_layout.clone();
    let pipeline = ready(cache, &key(100, state), move || PipelineDesc {
        label: "reversed depth".into(),
        vertex: ShaderStageDesc::wgsl(REVZ_WGSL, "vs"),
        fragment: Some(ShaderStageDesc::wgsl(REVZ_WGSL, "fs")),
        buffers: vec![VertexBufferDesc {
            stride: 24,
            step: wgpu::VertexStepMode::Vertex,
            attributes: wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3].to_vec(),
        }],
        bind_group_layouts: vec![Some(build_layout)],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        depth_format: Some(depth_fmt),
        ..PipelineDesc::default()
    });
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("revz"),
        layout: &group_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_resource(&uniforms) }],
    });
    let color = color_target(gpu, [REVZ_SIZE; 2], wgpu::TextureFormat::Rgba8Unorm);
    let depth = SceneTargets::new(gpu, [REVZ_SIZE; 2]).depth;
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("revz") });
    {
        let clear = if reversed { DEPTH_CLEAR } else { 1.0 };
        let mut rp = pass(&mut encoder, &[color_attachment(&color.view)], Some(depth_attachment(&depth.view, depth.format, wgpu::LoadOp::Clear(clear))));
        rp.set_pipeline(&pipeline);
        rp.set_bind_group(0, &group, &[offset]);
        rp.set_vertex_buffer(0, buffer.slice(..));
        rp.draw(0..12, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    let pixels = read_back(gpu, &color.texture, wgpu::TextureAspect::All, 0, 0);
    let mut wrong = 0;
    for y in REVZ_WINDOW {
        for x in REVZ_WINDOW {
            let at = ((y * REVZ_SIZE + x) * 4) as usize;
            if pixels[at..at + 3] != [255, 0, 0] {
                wrong += 1;
            }
        }
    }
    (pixels, wrong)
}

/// Reversed depth in a 32-bit float buffer resolves two surfaces 0.002
/// apart at 10,000 units in every one of 8,100 pixels, in both draw orders
/// (research 3 section 3c). Must fail: standard depth at the same distance,
/// and the two surfaces at one depth.
#[test]
fn reversed_depth_resolves_two_thousandths_at_ten_thousand_units() {
    let Some(gpu) = gpu_for("reversed_depth_resolves_two_thousandths_at_ten_thousand_units") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let s = 0.002;
    let (picture, near_first) = revz_draw(gpu, &cache, true, s, true);
    let (_, far_first) = revz_draw(gpu, &cache, true, s, false);
    eprintln!("reversed, s = {s}: wrong pixels {near_first} (near first), {far_first} (far first) of 8100");
    assert_eq!((near_first, far_first), (0, 0));

    let standard = revz_draw(gpu, &cache, false, s, true).1 + revz_draw(gpu, &cache, false, s, false).1;
    let equal = revz_draw(gpu, &cache, true, 0.0, true).1 + revz_draw(gpu, &cache, true, 0.0, false).1;
    eprintln!("controls: standard depth, s = {s}: {standard} wrong; reversed, s = 0: {equal} wrong");
    assert!(standard > 0, "standard depth resolved 0.002 at 10,000 units: the gate can't tell");
    assert!(equal > 0, "coincident surfaces resolved: the gate can't tell");

    let golden = check_golden(gpu, "reversed_depth", [REVZ_SIZE; 2], &picture, 0.0, 0);
    eprintln!("reversed_depth golden: {golden:?}");
}

// ------------------------------------------------------------ BC uploads

const FETCH_WGSL: &str = r"
struct P { layer: i32, mip: i32, pad0: i32, pad1: i32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var t: TEXTURE;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return LOAD;
}
";

/// Every texel of every `(layer or slice, level)` of `view`, fetched into
/// `Rgba32Float` targets: `(layer, level, texels)`.
fn fetch_all(gpu: &Gpu, cache: &PipelineCache, view: &wgpu::TextureView, volume: bool, size: [u32; 2], layers: u32, mips: u32) -> Vec<(u32, u32, Vec<f32>)> {
    let (dimension, source, id) = if volume {
        (wgpu::TextureViewDimension::D3, FETCH_WGSL.replace("TEXTURE", "texture_3d<f32>").replace("LOAD", "textureLoad(t, vec3<i32>(vec2<i32>(at.xy), p.layer), p.mip)"), 202)
    } else {
        (wgpu::TextureViewDimension::D2Array, FETCH_WGSL.replace("TEXTURE", "texture_2d_array<f32>").replace("LOAD", "textureLoad(t, vec2<i32>(at.xy), p.layer, p.mip)"), 200)
    };
    let group_layout = layout(gpu, &[uniform_entry(0, wgpu::ShaderStages::FRAGMENT), texture_entry(1, dimension, false)]);
    let build_layout = group_layout.clone();
    let state = PassState { cull: CullKey::NONE, ..PassState::opaque() };
    let pipeline = ready(cache, &key(id, state), move || PipelineDesc {
        label: "fetch".into(),
        vertex: ShaderStageDesc::wgsl(source.clone(), "vs"),
        fragment: Some(ShaderStageDesc::wgsl(source, "fs")),
        bind_group_layouts: vec![Some(build_layout)],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba32Float)],
        ..PipelineDesc::default()
    });

    let mut uniforms = FrameUniforms::default();
    let mut subresources = Vec::new();
    for level in 0..mips {
        let count = if volume { mip_extent(layers, level) } else { layers };
        for layer in 0..count {
            let block: Vec<u8> = [layer as i32, level as i32, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
            subresources.push((layer, level, uniforms.push(&block)));
        }
    }
    uniforms.flush(gpu);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fetch"),
        layout: &group_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniform_resource(&uniforms) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
        ],
    });
    let targets: Vec<GpuTexture> = subresources
        .iter()
        .map(|&(_, level, _)| color_target(gpu, [mip_extent(size[0], level), mip_extent(size[1], level)], wgpu::TextureFormat::Rgba32Float))
        .collect();
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("fetch") });
    for (&(_, _, offset), target) in subresources.iter().zip(&targets) {
        let mut rp = pass(&mut encoder, &[color_attachment(&target.view)], None);
        rp.set_pipeline(&pipeline);
        rp.set_bind_group(0, &group, &[offset]);
        rp.draw(0..3, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    subresources
        .iter()
        .zip(&targets)
        .map(|(&(layer, level, _), target)| (layer, level, bytes_to_floats(&read_back(gpu, &target.texture, wgpu::TextureAspect::All, 0, 0))))
        .collect()
}

/// What the GPU should fetch for a bitmap subresource: the CPU decode as
/// floats, except that BC5 has no blue (the decoder rebuilds Z) and its
/// signed form is -1..1 (the decoder biases it to bytes).
fn expected_texels(format: BitmapFormat, width: u32, height: u32, stored: &[u8]) -> Vec<f32> {
    let rgba = blam_tags::bitmap::decode::decode_to_rgba8(format, width, height, stored, P8Palette::Halo2).expect("a CPU decode");
    rgba.as_chunks::<4>().0.iter()
        .flat_map(|p| match format {
            BitmapFormat::Dxn => [f32::from(p[0]) / 255.0, f32::from(p[1]) / 255.0, 0.0, 1.0],
            BitmapFormat::DxnSnorm => {
                let signed = |b: u8| ((i32::from(b) - 128) as f32 / 127.0).max(-1.0);
                [signed(p[0]), signed(p[1]), 0.0, 1.0]
            }
            _ => [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0),
        })
        .collect()
}

/// The game's slot for wgpu layer `layer` of `kind`.
fn storage_slot(kind: TextureKind, layer: u32) -> u32 {
    if kind == TextureKind::Cube { [0, 2, 1, 3, 4, 5][layer as usize] } else { layer }
}

/// Upload `upload` and fetch it back; compare each subresource with the CPU
/// decode of `reference` (the same bytes, or the unflipped ones for the
/// control). Pixels beyond `tol`, and the GPU format chosen.
fn bitmap_differences(gpu: &Gpu, cache: &PipelineCache, up: &TextureUpload<'_>, reference: &[u8], tol: f32) -> (usize, wgpu::TextureFormat) {
    let texture = upload_texture(gpu, up).unwrap_or_else(|error| panic!("{:?}: {error}", up.format));
    let volume = matches!(up.kind, TextureKind::D3(_));
    let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(if volume { wgpu::TextureViewDimension::D3 } else { wgpu::TextureViewDimension::D2Array }),
        ..Default::default()
    });
    let layers = up.kind.layers();
    let fetched = fetch_all(gpu, cache, &view, volume, [up.width, up.height], layers, texture.mips);
    let mut differing = 0;
    let mut reported = 0;
    for (layer, level, texels) in fetched {
        let (w, h) = (mip_extent(up.width, level), mip_extent(up.height, level));
        let one = up.format.level_bytes(w, h) as usize;
        let offset = if let TextureKind::D3(depth) = up.kind {
            let before: u64 = (0..level)
                .map(|at| up.format.level_bytes(mip_extent(up.width, at), mip_extent(up.height, at)) * u64::from(mip_extent(depth, at)))
                .sum();
            before as usize + layer as usize * one
        } else {
            blam_tags::bitmap::subresource_offset(up.format, up.width, up.height, up.mips, layers, up.order, storage_slot(up.kind, layer), level) as usize
        };
        let expected = expected_texels(up.format, w, h, &reference[offset..offset + one]);
        let diff = compare_f32(&texels, &expected, 4, tol);
        differing += diff.differing;
        // Name the offenders: which channel, how far, in steps of 1/255.
        for (i, (got, want)) in texels.as_chunks::<4>().0.iter().zip(expected.as_chunks::<4>().0).enumerate() {
            let off = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0, f32::max);
            if off > tol && reported < 8 {
                reported += 1;
                eprintln!(
                    "  {:?} layer {layer} level {level} texel {i}: gpu {:?} cpu {:?} ({:.2} steps)",
                    up.format,
                    got.iter().map(|v| v * 255.0).collect::<Vec<_>>(),
                    want.iter().map(|v| v * 255.0).collect::<Vec<_>>(),
                    off * 255.0
                );
            }
        }
    }
    (differing, texture.format)
}

/// BC1/BC2/BC3/BC5 (both signs)/BC7 upload with no CPU decode, as 2D arrays
/// of 3 layers × 7 levels; a BC1 cube lands each stored face in its wgpu
/// layer; a BC1 volume keeps its level-major slices; the fetched texels
/// equal the CPU decode within the hardware's 2/255 (BC7 exactly; research
/// 3 section 3d). Formats with no GPU twin, and BC with a base not a
/// multiple of 4, decode to RGBA8 and match exactly. BC4 (a format no tag
/// names) goes up through `upload_raw`. A flipped payload byte is caught in
/// every format.
#[test]
fn bc_uploads_match_the_cpu_decode() {
    let Some(gpu) = gpu_for("bc_uploads_match_the_cpu_decode") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let mut rng = Lcg(0x5eed);
    let step = 2.0 / 255.0 + 1e-4;
    let cases: [(BitmapFormat, f32, wgpu::TextureFormat); 6] = [
        (BitmapFormat::Dxt1, step, wgpu::TextureFormat::Bc1RgbaUnorm),
        (BitmapFormat::Dxt3, step, wgpu::TextureFormat::Bc2RgbaUnorm),
        (BitmapFormat::Dxt5, step, wgpu::TextureFormat::Bc3RgbaUnorm),
        // Apple's BC4/BC5 interpolation weights are 6-bit (37/64 for the
        // spec's 4/7, 27/64 for 3/7; solved from round 7's prints), so it
        // differs from bcdec by up to 2.11 steps in 6 of 65,000 texels
        // (round 6); 3/255 keeps a margin.
        (BitmapFormat::Dxn, 3.0 / 255.0 + 1e-4, wgpu::TextureFormat::Bc5RgUnorm),
        // The same 6-bit weights: in the failing block (layer 2, endpoints
        // 114 and -123, round 7) index 4 reads 37/64 where the spec and
        // bcdec use 4/7, 14.02 against 12.43 rounded to 12. The worst weight
        // error, 0.0067 over a 254-step range plus bcdec's rounding, is 2.2
        // steps; 3/127 keeps a margin.
        (BitmapFormat::DxnSnorm, 3.0 / 127.0 + 1e-4, wgpu::TextureFormat::Bc5RgSnorm),
        (BitmapFormat::Bc7, 1e-4, wgpu::TextureFormat::Bc7RgbaUnorm),
    ];
    for (format, tol, gpu_format) in cases {
        let (width, height, mips, kind) = (64, 64, 7, TextureKind::D2Array(3));
        let mut bytes = rng.bytes(format.surface_bytes(width, height, mips) as usize * 3);
        if format == BitmapFormat::Bc7 {
            // A BC7 block whose first byte is 0 names no mode, and what a
            // decoder makes of one is its own: bcdec gives transparent black,
            // Apple's paravirtual GPU (the macOS CI runner) opaque black. No
            // encoder writes one, so the random blocks keep to the eight modes.
            for block in bytes.as_chunks_mut::<16>().0 {
                block[0] |= (block[0] == 0) as u8;
            }
        }
        let up = TextureUpload { format, kind, width, height, mips, srgb: false, order: SubresourceOrder::ChainMajor, bytes: &bytes };
        let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, tol);
        eprintln!("{format:?} 64×64×3, 7 levels as {chosen:?}: {differing} texels beyond {tol}");
        assert_eq!(chosen, gpu_format, "{format:?} was not uploaded natively");
        assert_eq!(differing, 0, "{format:?}");

        // The control: one payload byte flipped in layer 1's base.
        let mut flipped = bytes.clone();
        let at = blam_tags::bitmap::subresource_offset(format, width, height, mips, 3, SubresourceOrder::ChainMajor, 1, 0) as usize + 5;
        flipped[at] ^= 0xff;
        let up = TextureUpload { bytes: &flipped, ..up };
        let (caught, _) = bitmap_differences(gpu, &cache, &up, &bytes, tol);
        assert!(caught > 0, "{format:?}: a flipped byte went unseen");
    }

    // A cube, stored level-major in the game's face slots.
    let bytes = rng.bytes(BitmapFormat::Dxt1.surface_bytes(32, 32, 6) as usize * 6);
    let up = TextureUpload { format: BitmapFormat::Dxt1, kind: TextureKind::Cube, width: 32, height: 32, mips: 6, srgb: false, order: SubresourceOrder::LevelMajor, bytes: &bytes };
    let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, step);
    eprintln!("Dxt1 cube 32×32, 6 levels as {chosen:?}: {differing} texels beyond tolerance");
    assert_eq!(differing, 0);

    // A volume, level-major, natively where the adapter has sliced 3D BC.
    let depth = 4;
    let volume_bytes: u64 = (0..3).map(|l| BitmapFormat::Dxt1.level_bytes(mip_extent(16, l), mip_extent(16, l)) * u64::from(mip_extent(depth, l))).sum();
    let bytes = rng.bytes(volume_bytes as usize);
    let up = TextureUpload { format: BitmapFormat::Dxt1, kind: TextureKind::D3(depth), width: 16, height: 16, mips: 3, srgb: false, order: SubresourceOrder::ChainMajor, bytes: &bytes };
    let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, step);
    eprintln!("Dxt1 volume 16×16×4, 3 levels as {chosen:?}: {differing} texels beyond tolerance");
    assert_eq!(differing, 0);

    // Decoded on the CPU: a Halo-only format, an odd BC size; and BGRA8 native.
    for (format, width, height, mips, decoded) in [
        (BitmapFormat::Dxt5aMono, 64, 64, 7, true),
        (BitmapFormat::Dxt1, 18, 10, 3, true),
        (BitmapFormat::A8r8g8b8, 32, 16, 6, false),
    ] {
        let bytes = rng.bytes(format.surface_bytes(width, height, mips) as usize);
        let up = TextureUpload { format, kind: TextureKind::D2, width, height, mips, srgb: false, order: SubresourceOrder::ChainMajor, bytes: &bytes };
        let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, 1e-4);
        eprintln!("{format:?} {width}×{height} as {chosen:?}: {differing} texels differ");
        assert_eq!(chosen == wgpu::TextureFormat::Rgba8Unorm, decoded, "{format:?} {width}×{height}");
        assert_eq!(differing, 0, "{format:?}");
    }

    // Half floats go up as stored and come back exactly.
    // Normal halves only (exponent 1..=29): no denormals a fetch might flush.
    let halves: Vec<u16> = (0..16 * 16 * 4).map(|_| ((1 + rng.next() % 29) << 10 | rng.next() & 0x3ff) as u16).collect();
    let bytes: Vec<u8> = halves.iter().flat_map(|h| h.to_le_bytes()).collect();
    let up = TextureUpload { format: BitmapFormat::Abgrfp16, kind: TextureKind::D2, width: 16, height: 16, mips: 1, srgb: false, order: SubresourceOrder::ChainMajor, bytes: &bytes };
    let texture = upload_texture(gpu, &up).expect("an abgrfp16 upload");
    assert_eq!(texture.format, wgpu::TextureFormat::Rgba16Float);
    let view = texture.texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
    let fetched = &fetch_all(gpu, &cache, &view, false, [16, 16], 1, 1)[0].2;
    let expected: Vec<f32> = halves.iter().map(|&h| half_to_f32(h)).collect();
    assert_eq!(compare_f32(fetched, &expected, 4, 0.0).differing, 0, "abgrfp16 changed on the way");

    // BC4 through upload_raw, against the decoder's BC4 (`dxt5a_mono` reads
    // the same blocks and replicates them).
    let bytes = rng.bytes(BitmapFormat::Dxt5aMono.surface_bytes(64, 64, 7) as usize);
    let texture = upload_raw(gpu, wgpu::TextureFormat::Bc4RUnorm, TextureKind::D2, 64, 64, 7, SubresourceOrder::ChainMajor, &bytes).expect("a BC4 upload");
    let view = texture.texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
    let mut differing = 0;
    for (_, level, texels) in fetch_all(gpu, &cache, &view, false, [64, 64], 1, 7) {
        let (w, h) = (mip_extent(64, level), mip_extent(64, level));
        let offset = blam_tags::bitmap::subresource_offset(BitmapFormat::Dxt5aMono, 64, 64, 7, 1, SubresourceOrder::ChainMajor, 0, level) as usize;
        let one = BitmapFormat::Dxt5aMono.level_bytes(w, h) as usize;
        let expected: Vec<f32> = expected_texels(BitmapFormat::Dxt5aMono, w, h, &bytes[offset..offset + one])
            .as_chunks::<4>().0.iter()
            .flat_map(|p| [p[0], 0.0, 0.0, 1.0])
            .collect();
        differing += compare_f32(&texels, &expected, 4, step).differing;
    }
    eprintln!("BC4 64×64, 7 levels: {differing} texels beyond tolerance");
    assert_eq!(differing, 0);
}

/// Uploads refuse what they can't hold instead of failing validation: a P8
/// bitmap (its palette is the game's), too few bytes, a zero size.
#[test]
fn uploads_refuse_what_they_cannot_hold() {
    let Some(gpu) = gpu_for("uploads_refuse_what_they_cannot_hold") else { return };
    let bytes = vec![0u8; 64];
    let up = |format, width, bytes: &[u8]| {
        upload_texture(gpu, &TextureUpload { format, kind: TextureKind::D2, width, height: 8, mips: 1, srgb: false, order: SubresourceOrder::ChainMajor, bytes }).err()
    };
    assert!(matches!(up(BitmapFormat::P8, 8, &bytes), Some(UploadError::Unsupported(_))));
    assert!(matches!(up(BitmapFormat::A8r8g8b8, 8, &bytes), Some(UploadError::Size(_))), "64 bytes passed for an 8×8 BGRA8");
    assert!(matches!(up(BitmapFormat::A8r8g8b8, 0, &bytes), Some(UploadError::Size(_))));
    assert!(up(BitmapFormat::Dxt1, 8, &bytes[..32]).is_none(), "an 8×8 BC1 is 32 bytes");
}

// ------------------------------------------------------------- instances

const INSTANCES_WGSL: &str = r"
struct Out { @builtin(position) position: vec4<f32>, @location(0) @interpolate(flat) id: u32 }
@vertex fn vs(@location(0) id: u32) -> Out {
    let x = f32(id % 512u);
    let y = f32(id / 512u);
    let ndc = vec2<f32>((x + 0.5) / 512.0 * 2.0 - 1.0, 1.0 - (y + 0.5) / 400.0 * 2.0);
    return Out(vec4<f32>(ndc, 0.5, 1.0), id);
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    let id = in.id;
    return vec4<f32>(f32(id & 255u), f32((id >> 8u) & 255u), f32((id >> 16u) & 255u), 255.0) / 255.0;
}
";

const INSTANCE_SIZE: [u32; 2] = [512, 400];

/// Draw `ids` as one instanced point draw, each on pixel `id`.
fn draw_instances(gpu: &Gpu, cache: &PipelineCache, ids: &[u32]) -> Vec<u8> {
    let buffer = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("instances"),
        contents: &ids.iter().flat_map(|id| id.to_le_bytes()).collect::<Vec<u8>>(),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let state = PassState {
        cull: CullKey::NONE,
        depth_write: false,
        polygon: PolygonKey::new(wgpu::PolygonMode::Fill, wgpu::PrimitiveTopology::PointList),
        ..PassState::opaque()
    };
    let pipeline = ready(cache, &key(400, state), || PipelineDesc {
        label: "instances".into(),
        vertex: ShaderStageDesc::wgsl(INSTANCES_WGSL, "vs"),
        fragment: Some(ShaderStageDesc::wgsl(INSTANCES_WGSL, "fs")),
        buffers: vec![VertexBufferDesc {
            stride: 4,
            step: wgpu::VertexStepMode::Instance,
            attributes: wgpu::vertex_attr_array![0 => Uint32].to_vec(),
        }],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    });
    let color = color_target(gpu, INSTANCE_SIZE, wgpu::TextureFormat::Rgba8Unorm);
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("instances") });
    {
        let mut rp = pass(&mut encoder, &[color_attachment(&color.view)], None);
        rp.set_pipeline(&pipeline);
        rp.set_vertex_buffer(0, buffer.slice(..));
        rp.draw(0..1, 0..ids.len() as u32);
    }
    gpu.queue.submit([encoder.finish()]);
    read_back(gpu, &color.texture, wgpu::TextureAspect::All, 0, 0)
}

/// Covered pixels, and covered pixels whose colour isn't their own index
/// or lie at or past `n`.
fn instance_errors(pixels: &[u8], n: usize) -> (usize, usize) {
    let mut covered = 0;
    let mut wrong = 0;
    for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[3] == 0 {
            continue;
        }
        covered += 1;
        let id = usize::from(p[0]) | usize::from(p[1]) << 8 | usize::from(p[2]) << 16;
        if id != i || i >= n {
            wrong += 1;
        }
    }
    (covered, wrong)
}

/// 200,000 instances in one draw, each on its own pixel: exactly 200,000
/// pixels are covered, each in its instance's colour (research 3 section
/// 3e). Must fail: a draw one instance short, and an instance whose record
/// was altered.
#[test]
fn two_hundred_thousand_instances_draw_in_one_call() {
    let Some(gpu) = gpu_for("two_hundred_thousand_instances_draw_in_one_call") else { return };
    let cache = PipelineCache::new(gpu, 1);
    let n = 200_000;
    let mut ids: Vec<u32> = (0..n as u32).collect();
    // Draw order is not pixel order.
    let mut rng = Lcg(7);
    for i in (1..ids.len()).rev() {
        ids.swap(i, rng.next() as usize % (i + 1));
    }
    let (covered, wrong) = instance_errors(&draw_instances(gpu, &cache, &ids), n);
    eprintln!("{n} instances: {covered} pixels covered, {wrong} wrong");
    assert_eq!((covered, wrong), (n, 0));

    let short = instance_errors(&draw_instances(gpu, &cache, &ids[..n - 1]), n);
    assert_ne!(short.0, n, "a draw one instance short covered {n} pixels");
    let mut altered = ids.clone();
    altered[1234] = altered[1234].wrapping_add(n as u32);
    let altered = instance_errors(&draw_instances(gpu, &cache, &altered), n);
    assert!(altered.1 > 0 || altered.0 != n, "an altered instance went unseen");
}

// ---------------------------------------------------- equal-depth multipass

const PASS_A_GLSL: &str = "#version 450 core
INVARIANTlayout(std140, set = 0, binding = 0) uniform U_vert {
    mat4x4 View_Projection;
    vec4 Position_Compression_Scale;
    vec4 Position_Compression_Offset;
    vec4 UV_Compression_Scale_Offset;
    vec4 Nodes[3];
};
layout(location = 0) in vec3 a_POSITION0;
layout(location = 1) in vec2 a_TEXCOORD0;
layout(location = 0) out vec2 v_TEXCOORD0;
void main() {
    vec3 l_pos = ((a_POSITION0 * Position_Compression_Scale.xyz) + Position_Compression_Offset.xyz);
    vec4 l_t0 = Nodes[0];
    vec4 l_t1 = Nodes[1];
    vec4 l_t2 = Nodes[2];
    vec3 l_world;
    (l_world.x = dot(vec4(l_pos, 1.0), l_t0));
    (l_world.y = dot(vec4(l_pos, 1.0), l_t1));
    (l_world.z = dot(vec4(l_pos, 1.0), l_t2));
    gl_Position = (View_Projection * vec4(l_world, 1.0));
    v_TEXCOORD0 = ((a_TEXCOORD0 * UV_Compression_Scale_Offset.xy) + UV_Compression_Scale_Offset.zw);
}
";

/// The proof's `B2` stage (rigid): the same position expression inside
/// fog, extrusion, shadow projection, an `fma` and a light loop, with the
/// block's members in another order.
const PASS_B_GLSL: &str = "#version 450 core
INVARIANTlayout(std140, set = 0, binding = 0) uniform U_vert {
    vec4 v_lighting_constant_0;
    vec4 v_lighting_constant_1;
    vec4 v_lighting_constant_2;
    vec4 v_lighting_constant_3;
    mat4x4 View;
    vec4 Fog_Plane;
    float Extrude;
    float Time;
    uint hlslb_v_always_true;
    vec4 Position_Compression_Offset;
    vec4 Light_Position[4];
    vec4 Light_Color[4];
    vec4 Nodes[3];
    vec4 UV_Compression_Scale_Offset;
    mat4x4 Shadow_Projection;
    vec4 Position_Compression_Scale;
    mat4x4 View_Projection;
    vec4 v_clip_plane;
};
layout(location = 0) in vec3 a_POSITION0;
layout(location = 1) in vec2 a_TEXCOORD0;
layout(location = 2) in vec3 a_NORMAL0;
layout(location = 0) out vec4 v_TEXCOORD0;
layout(location = 1) out vec4 v_TEXCOORD1;
layout(location = 2) out vec3 v_TEXCOORD2;
layout(location = 3) out vec4 v_TEXCOORD3;
layout(location = 4) out vec4 v_COLOR0;
layout(location = 5) out vec3 v_COLOR1;
void main() {
    vec2 l_uv = ((a_TEXCOORD0 * UV_Compression_Scale_Offset.xy) + UV_Compression_Scale_Offset.zw);
    float l_scroll = ((Time * v_lighting_constant_0.x) + v_lighting_constant_0.y);
    vec3 l_pos = ((a_POSITION0 * Position_Compression_Scale.xyz) + Position_Compression_Offset.xyz);
    vec4 l_t0 = Nodes[0];
    vec4 l_t1 = Nodes[1];
    vec4 l_t2 = Nodes[2];
    vec3 l_world;
    (l_world.x = dot(vec4(l_pos, 1.0), l_t0));
    (l_world.y = dot(vec4(l_pos, 1.0), l_t1));
    (l_world.z = dot(vec4(l_pos, 1.0), l_t2));
    float l_fog = ((((l_world.x * Fog_Plane.x) + (l_world.y * Fog_Plane.y)) + (l_world.z * Fog_Plane.z)) + Fog_Plane.w);
    vec3 l_n = normalize(vec3(dot(a_NORMAL0, l_t0.xyz), dot(a_NORMAL0, l_t1.xyz), dot(a_NORMAL0, l_t2.xyz)));
    vec3 l_pushed = ((l_n * Extrude) + l_world);
    vec4 l_clip = (View_Projection * vec4(l_world, 1.0));
    vec4 l_clip_pushed = (View_Projection * vec4(l_pushed, 1.0));
    vec4 l_shadow = (Shadow_Projection * vec4(l_world, 1.0));
    float l_w_recip = (1.0 / l_clip.w);
    vec3 l_ndc = (l_clip.xyz * l_w_recip);
    vec2 l_screen = ((l_ndc.xy * 0.5) + 0.5);
    float l_lin = fma(l_clip.z, v_lighting_constant_1.x, v_lighting_constant_1.y);
    vec3 l_light = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        vec3 l_to = (Light_Position[i].xyz - l_world);
        float l_d2 = dot(l_to, l_to);
        float l_att = (1.0 / ((l_d2 * Light_Position[i].w) + 1.0));
        l_light = ((Light_Color[i].xyz * (max(dot(l_n, l_to), 0.0) * l_att)) + l_light);
    }
    gl_Position = l_clip;
    v_TEXCOORD0 = vec4(l_uv, (l_uv * l_scroll));
    v_TEXCOORD1 = vec4(l_ndc, l_fog);
    v_TEXCOORD2 = l_light;
    v_TEXCOORD3 = l_shadow;
    v_COLOR0 = vec4(l_screen, l_lin, (l_clip_pushed.z - l_clip.z));
    v_COLOR1 = l_n;
}
";

const PASS_B_FRAGMENT_GLSL: &str = "#version 450 core
layout(location = 0) in vec4 v_TEXCOORD0;
layout(location = 1) in vec4 v_TEXCOORD1;
layout(location = 2) in vec3 v_TEXCOORD2;
layout(location = 3) in vec4 v_TEXCOORD3;
layout(location = 4) in vec4 v_COLOR0;
layout(location = 5) in vec3 v_COLOR1;
layout(location = 0) out vec4 o_color;
layout(location = 1) out vec4 o_rest;
void main() {
    o_color = vec4(0.0, 1.0, 0.0, 1.0);
    o_rest = v_TEXCOORD0 + v_TEXCOORD1 + vec4(v_TEXCOORD2, 0.0) + v_TEXCOORD3 + v_COLOR0 + vec4(v_COLOR1, 0.0);
}
";

const EQ_GRID: u32 = 160;
const EQ_SIZE: u32 = 512;

type M4 = [[f64; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [[0.0; 4]; 4];
    for (c, column) in out.iter_mut().enumerate() {
        for (r, cell) in column.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

/// Column-major look-at, view space looking down -Z, world Z up.
fn look_at(eye: [f64; 3], target: [f64; 3]) -> M4 {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let norm = |a: [f64; 3]| {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let f = norm(sub(target, eye));
    let s = norm(cross(f, [0.0, 0.0, 1.0]));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ]
}

/// Reversed depth with a far plane, column-major.
fn reversed_projection(fov_y_degrees: f64, near: f64, far: f64) -> M4 {
    let focal = 1.0 / (fov_y_degrees.to_radians() / 2.0).tan();
    [[focal, 0.0, 0.0, 0.0], [0.0, focal, 0.0, 0.0], [0.0, 0.0, near / (far - near), -1.0], [0.0, 0.0, near * far / (far - near), 0.0]]
}

fn m4_f32(m: &M4) -> Vec<f32> {
    m.iter().flatten().map(|&v| v as f32).collect()
}

struct EqMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    scale: [f32; 3],
    offset: [f32; 3],
}

/// A bumpy slanted sheet from 2 to 900 units ahead, positions compressed to
/// 0..1 as the game stores them; position, texcoord, normal (32 bytes).
fn eq_mesh(gpu: &Gpu) -> EqMesh {
    let mut rng = Lcg(42);
    let n = EQ_GRID as usize;
    let mut points = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (i as f64 / (n - 1) as f64, j as f64 / (n - 1) as f64);
            let x = (u - 0.5) * 600.0;
            let y = 2.0 + v * v * 898.0;
            let z = 15.0 * (x * 0.05).sin() * (y * 0.03).cos() + 0.04 * y + f64::from(rng.unit()) * 0.7;
            points.push([x, y, z]);
        }
    }
    let lo = (0..3).map(|a| points.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min)).collect::<Vec<_>>();
    let hi = (0..3).map(|a| points.iter().map(|p| p[a]).fold(f64::NEG_INFINITY, f64::max)).collect::<Vec<_>>();
    let mut data = Vec::with_capacity(n * n * 8);
    for p in &points {
        for ((&v, &l), &h) in p.iter().zip(&lo).zip(&hi) {
            data.push(((v - l) / (h - l)) as f32);
        }
        data.extend([rng.unit(), rng.unit()]);
        let normal = [rng.unit() - 0.5, rng.unit() - 0.5, 1.0];
        data.extend(normal);
    }
    let mut indices = Vec::new();
    for j in 0..n as u32 - 1 {
        for i in 0..n as u32 - 1 {
            let at = j * n as u32 + i;
            indices.extend([at, at + 1, at + n as u32, at + n as u32, at + 1, at + n as u32 + 1]);
        }
    }
    let vertices = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("equal-depth mesh"),
        contents: &floats_to_bytes(&data),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
    let index_buffer = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("equal-depth indices"),
        contents: &index_bytes,
        usage: wgpu::BufferUsages::INDEX,
    });
    EqMesh {
        vertices,
        indices: index_buffer,
        index_count: indices.len() as u32,
        scale: [0, 1, 2].map(|a| (hi[a] - lo[a]) as f32),
        offset: [0, 1, 2].map(|a| lo[a] as f32),
    }
}

/// Write `values` at byte `offset` of `block`.
fn put(block: &mut [u8], offset: usize, values: &[f32]) {
    for (i, v) in values.iter().enumerate() {
        block[offset + i * 4..offset + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// Pixels pass A covered, and pixels of those pass B (`Equal`, another
/// pipeline and stage) left undrawn, for one camera.
fn eq_holes(gpu: &Gpu, cache: &PipelineCache, mesh: &EqMesh, invariant: bool, eye: [f64; 3], target: [f64; 3]) -> (usize, usize) {
    let view = look_at(eye, target);
    let vp = mul(&reversed_projection(60.0, 0.4, 2000.0), &view);
    let angle = 0.2_f32;
    let nodes = [angle.cos(), -angle.sin(), 0.0, 5.0, angle.sin(), angle.cos(), 0.0, 10.0, 0.0, 0.0, 1.0, -20.0];
    let mut a = vec![0u8; 160];
    put(&mut a, 0, &m4_f32(&vp));
    put(&mut a, 64, &[mesh.scale[0], mesh.scale[1], mesh.scale[2], 0.0]);
    put(&mut a, 80, &[mesh.offset[0], mesh.offset[1], mesh.offset[2], 0.0]);
    put(&mut a, 96, &[1.0, 1.0, 0.0, 0.0]);
    put(&mut a, 112, &nodes);
    let mut b = vec![0u8; 528];
    put(&mut b, 0, &[0.3, 0.1, 0.0, 0.0, 0.002, 0.5, 0.0, 0.0, 0.2, 0.3, 0.4, 0.0, 0.1, 0.1, 0.9, 0.0]);
    put(&mut b, 64, &m4_f32(&view));
    put(&mut b, 128, &[0.0, 0.01, 0.002, -1.0, 0.5, 1.25]);
    b[152..156].copy_from_slice(&1u32.to_le_bytes());
    put(&mut b, 160, &[mesh.offset[0], mesh.offset[1], mesh.offset[2], 0.0]);
    put(&mut b, 176, &[0.0, 50.0, 30.0, 0.001, 100.0, 300.0, 20.0, 0.0005, -100.0, 600.0, 40.0, 0.0002, 0.0, 800.0, 5.0, 0.01]);
    put(&mut b, 240, &[1.0, 0.9, 0.8, 0.0, 0.2, 0.4, 1.0, 0.0, 1.0, 0.5, 0.1, 0.0, 0.3, 0.3, 0.3, 0.0]);
    put(&mut b, 304, &nodes);
    put(&mut b, 352, &[1.0, 1.0, 0.0, 0.0]);
    put(&mut b, 368, &m4_f32(&vp));
    put(&mut b, 432, &[mesh.scale[0], mesh.scale[1], mesh.scale[2], 0.0]);
    put(&mut b, 448, &m4_f32(&vp));
    put(&mut b, 512, &[0.0, 0.0, 1.0, 1000.0]);
    let mut uniforms = FrameUniforms::default();
    let (offset_a, offset_b) = (uniforms.push(&a), uniforms.push(&b));
    uniforms.flush(gpu);

    let group_layout = layout(gpu, &[uniform_entry(0, wgpu::ShaderStages::VERTEX)]);
    let depth_fmt = depth_format(gpu);
    let inv = if invariant { "invariant gl_Position;\n" } else { "" };
    let buffers = || {
        vec![VertexBufferDesc {
            stride: 32,
            step: wgpu::VertexStepMode::Vertex,
            attributes: wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x3].to_vec(),
        }]
    };
    let id = if invariant { 300 } else { 320 };
    let state_a = PassState { cull: CullKey::NONE, ..PassState::depth_only() };
    let (layout_a, source_a) = (group_layout.clone(), PASS_A_GLSL.replace("INVARIANT", inv));
    let pipeline_a = ready(cache, &key(id, state_a), move || PipelineDesc {
        label: "equal depth A".into(),
        vertex: ShaderStageDesc::glsl(source_a, wgpu::naga::ShaderStage::Vertex),
        buffers: buffers(),
        bind_group_layouts: vec![Some(layout_a)],
        depth_format: Some(depth_fmt),
        ..PipelineDesc::default()
    });
    let state_b = PassState {
        cull: CullKey::NONE,
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Equal),
        ..PassState::opaque()
    };
    let (layout_b, source_b) = (group_layout.clone(), PASS_B_GLSL.replace("INVARIANT", inv));
    let pipeline_b = ready(cache, &key(id + 10, state_b), move || PipelineDesc {
        label: "equal depth B".into(),
        vertex: ShaderStageDesc::glsl(source_b, wgpu::naga::ShaderStage::Vertex),
        fragment: Some(ShaderStageDesc::glsl(PASS_B_FRAGMENT_GLSL, wgpu::naga::ShaderStage::Fragment)),
        buffers: buffers(),
        bind_group_layouts: vec![Some(layout_b)],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm), Some(wgpu::TextureFormat::Rgba16Float)],
        depth_format: Some(depth_fmt),
        ..PipelineDesc::default()
    });
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("equal depth"),
        layout: &group_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_resource(&uniforms) }],
    });
    let targets = SceneTargets::new(gpu, [EQ_SIZE; 2]);
    let color = color_target(gpu, [EQ_SIZE; 2], wgpu::TextureFormat::Rgba8Unorm);
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("equal depth") });
    {
        let mut rp = pass(&mut encoder, &[], Some(depth_attachment(&targets.depth.view, targets.depth.format, wgpu::LoadOp::Clear(DEPTH_CLEAR))));
        rp.set_pipeline(&pipeline_a);
        rp.set_bind_group(0, &group, &[offset_a]);
        rp.set_vertex_buffer(0, mesh.vertices.slice(..));
        rp.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
        rp.draw_indexed(0..mesh.index_count, 0, 0..1);
    }
    {
        let mut rp = pass(
            &mut encoder,
            &[color_attachment(&color.view), color_attachment(&targets.hdr.view)],
            Some(depth_attachment(&targets.depth.view, targets.depth.format, wgpu::LoadOp::Load)),
        );
        rp.set_pipeline(&pipeline_b);
        rp.set_bind_group(0, &group, &[offset_b]);
        rp.set_vertex_buffer(0, mesh.vertices.slice(..));
        rp.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
        rp.draw_indexed(0..mesh.index_count, 0, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    let depth = read_back_depth(gpu, &targets.depth);
    let pixels = read_back(gpu, &color.texture, wgpu::TextureAspect::All, 0, 0);
    let mut covered = 0;
    let mut holes = 0;
    for (d, p) in depth.iter().zip(pixels.as_chunks::<4>().0) {
        if *d != DEPTH_CLEAR {
            covered += 1;
            if p[1] != 255 {
                holes += 1;
            }
        }
    }
    (covered, holes)
}

/// Two pipelines with different vertex stages computing one position meet
/// at equal depth with `invariant gl_Position` on both: pass B (`Equal`)
/// draws every pixel pass A covered, from four cameras (research 3 section
/// 3i, finding 3). Must fail: the same stages without the qualifier leave
/// holes.
#[test]
fn equal_depth_multipass_needs_invariant_position() {
    let Some(gpu) = gpu_for("equal_depth_multipass_needs_invariant_position") else { return };
    let cache = PipelineCache::new(gpu, 4);
    let mesh = eq_mesh(gpu);
    let cameras = [
        ([0.0, -40.0, 30.0], [0.0, 300.0, 0.0]),
        ([120.0, -10.0, 60.0], [-50.0, 500.0, 0.0]),
        ([-200.0, 100.0, 15.0], [100.0, 700.0, 10.0]),
        ([0.0, -5.0, 200.0], [0.0, 450.0, 0.0]),
    ];
    let mut totals = [(0, 0); 2];
    for (slot, invariant) in [(0, true), (1, false)] {
        for &(eye, target) in &cameras {
            let (covered, holes) = eq_holes(gpu, &cache, &mesh, invariant, eye, target);
            eprintln!("invariant {invariant}, eye {eye:?}: {covered} covered, {holes} holes");
            totals[slot].0 += covered;
            totals[slot].1 += holes;
        }
    }
    assert!(totals[0].0 > 100_000, "pass A covered only {} pixels", totals[0].0);
    assert_eq!(totals[0].1, 0, "holes with invariant on both stages");
    // The control needs a driver that compiles the two stages' position
    // differently without the qualifier (Metal does). A driver that computes
    // both bit-identically anyway (lavapipe, WARP) leaves no holes either way:
    // there the control cannot fail, so it is reported, not asserted.
    if totals[1].1 == 0 {
        eprintln!("NOTE {}: no holes without invariant either; this driver computes both stages identically, so the control is not asserted", gpu.info.name);
    }
}

// ------------------------------------------------- textures and samplers

const TEXTURES: u32 = 24;
const SAMPLERS: u32 = 16;

fn many_textures_fragment() -> String {
    use std::fmt::Write as _;
    let mut s = String::from("#version 450 core\n");
    for i in 0..TEXTURES {
        let _ = writeln!(s, "layout(set = 1, binding = {}) uniform texture2D t{i};", 2 * i);
    }
    for k in 0..SAMPLERS {
        let _ = writeln!(s, "layout(set = 1, binding = {}) uniform sampler s{k};", 2 * k + 1);
    }
    s.push_str("layout(location = 0) out vec4 o_color;\nvoid main() {\n    int x = int(gl_FragCoord.x);\n    vec2 uv = vec2(0.375, 0.5);\n    vec4 c = vec4(0.0);\n");
    for i in 0..TEXTURES {
        let _ = writeln!(s, "    if (x == {i}) c = texture(sampler2D(t{i}, s{}), uv);", i % SAMPLERS);
    }
    s.push_str("    o_color = c;\n}\n");
    s
}

const FULLSCREEN_GLSL: &str = "#version 450 core
void main() {
    int i = int(gl_VertexIndex);
    vec2 uv = vec2(float((i << 1) & 2), float(i & 2));
    gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}
";

/// Draw the 24-texture stage with samplers `states[k]`: one pixel a texture.
fn draw_many_textures(gpu: &Gpu, cache: &PipelineCache, samplers: &mut SamplerCache, states: &[SamplerState]) -> Vec<u8> {
    let mut entries = Vec::new();
    for i in 0..TEXTURES {
        entries.push(texture_entry(2 * i, wgpu::TextureViewDimension::D2, true));
    }
    for k in 0..SAMPLERS {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2 * k + 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let group_layout = layout(gpu, &entries);
    let build_layout = group_layout.clone();
    let state = PassState { cull: CullKey::NONE, ..PassState::opaque() };
    let pipeline = ready(cache, &key(500, state), move || PipelineDesc {
        label: "24 textures".into(),
        vertex: ShaderStageDesc::glsl(FULLSCREEN_GLSL, wgpu::naga::ShaderStage::Vertex),
        fragment: Some(ShaderStageDesc::glsl(many_textures_fragment(), wgpu::naga::ShaderStage::Fragment)),
        bind_group_layouts: vec![None, Some(build_layout)],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    });
    let textures: Vec<GpuTexture> = (0..TEXTURES)
        .map(|i| {
            let (a, b) = (10 * i as u8, 255 - 10 * i as u8);
            let bytes = [0, 0, a, 255, 0, 0, b, 255]; // BGRA: red carries the value
            upload_texture(gpu, &TextureUpload {
                format: BitmapFormat::A8r8g8b8,
                kind: TextureKind::D2,
                width: 2,
                height: 1,
                mips: 1,
                srgb: false,
                order: SubresourceOrder::ChainMajor,
                bytes: &bytes,
            })
            .expect("a 2×1 texture")
        })
        .collect();
    let sampler_objects: Vec<Arc<wgpu::Sampler>> = states.iter().map(|&state| samplers.get(gpu, state)).collect();
    let mut group_entries = Vec::new();
    for (i, texture) in textures.iter().enumerate() {
        group_entries.push(wgpu::BindGroupEntry { binding: 2 * i as u32, resource: wgpu::BindingResource::TextureView(&texture.view) });
    }
    for (k, sampler) in sampler_objects.iter().enumerate() {
        group_entries.push(wgpu::BindGroupEntry { binding: 2 * k as u32 + 1, resource: wgpu::BindingResource::Sampler(sampler) });
    }
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("24 textures"), layout: &group_layout, entries: &group_entries });
    let color = color_target(gpu, [TEXTURES, 1], wgpu::TextureFormat::Rgba8Unorm);
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("24 textures") });
    {
        let mut rp = pass(&mut encoder, &[color_attachment(&color.view)], None);
        rp.set_pipeline(&pipeline);
        rp.set_bind_group(1, &group, &[]);
        rp.draw(0..3, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    read_back(gpu, &color.texture, wgpu::TextureAspect::All, 0, 0)
}

/// What pixel `i` should read: texel 0 through a point sampler, three
/// quarters of texel 0 and a quarter of texel 1 through a bilinear one.
fn many_textures_expected(point: impl Fn(u32) -> bool) -> Vec<u8> {
    (0..TEXTURES)
        .flat_map(|i| {
            let (a, b) = (f32::from(10 * i as u8), f32::from(255 - 10 * i as u8));
            let r = if point(i % SAMPLERS) { a } else { 0.75 * a + 0.25 * b };
            [r.round() as u8, 0, 0, 255]
        })
        .collect()
}

/// One stage binds 24 textures and 16 samplers in the shader interface's
/// layout (textures at 2i, samplers at 2k + 1), through naga's GLSL front
/// end; each texture reads through the sampler it was paired with (point
/// for even slots, bilinear for odd; research 3 section 3f). Samplers are
/// shared by state: two bilinear states that differ only in anisotropy are
/// one sampler. Must fail: every sampler bilinear.
#[test]
fn a_stage_binds_more_than_sixteen_textures_through_shared_samplers() {
    let Some(gpu) = gpu_for("a_stage_binds_more_than_sixteen_textures_through_shared_samplers") else { return };
    let cache = PipelineCache::new(gpu, 1);
    let mut samplers = SamplerCache::default();
    let point = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] };
    let bilinear = SamplerState { filter: Filter::Bilinear, ..point };
    let states: Vec<SamplerState> = (0..SAMPLERS).map(|k| if k % 2 == 0 { point } else { SamplerState { anisotropy: 1 + k as u16, ..bilinear } }).collect();
    let pixels = draw_many_textures(gpu, &cache, &mut samplers, &states);
    assert_eq!(samplers.len(), 2, "bilinear states differing in anisotropy alone made separate samplers");
    let expected = many_textures_expected(|k| k % 2 == 0);
    let diff = compare(&pixels, &expected, 2.0 / 255.0);
    eprintln!("24 textures, 16 samplers: {} of 24 pixels differ, largest {}", diff.differing, diff.max);
    assert_eq!(diff.differing, 0);

    let all_bilinear = vec![bilinear; SAMPLERS as usize];
    let swapped = draw_many_textures(gpu, &cache, &mut samplers, &all_bilinear);
    assert!(compare(&swapped, &expected, 2.0 / 255.0).differing >= 12, "the samplers' pairing doesn't show in the picture");
}

// ------------------------------------------------- determinism and targets

const QUAD_WGSL: &str = r"
struct U { angle: f32, scale: f32, pad0: f32, pad1: f32 }
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    var corners = array<vec2<f32>, 6>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
                                      vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0));
    let corner = corners[i];
    let p = (corner - 0.5) * u.scale;
    let c = cos(u.angle);
    let s = sin(u.angle);
    return Out(vec4<f32>(p.x * c - p.y * s, p.x * s + p.y * c, 0.5, 1.0), corner * 6.0);
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(tex, smp, in.uv);
    return vec4<f32>(c.rgb * 2.5 + vec3<f32>(fwidth(in.uv.x)), 1.0);
}
";

const TONEMAP_WGSL: &str = r"
@group(0) @binding(0) var hdr: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = textureLoad(hdr, vec2<i32>(at.xy), 0).rgb;
    let t = c / (vec3<f32>(1.0) + c);
    let encoded = select(1.055 * pow(t, vec3<f32>(1.0 / 2.4)) - 0.055, t * 12.92, t <= vec3<f32>(0.0031308));
    return vec4<f32>(encoded, 1.0);
}
";

const QUAD_SIZE: [u32; 2] = [160, 120];

/// A trilinear-mipmapped quad, rotated by `angle`, into the scene's HDR
/// target (values above 1), then tone-mapped and sRGB-encoded into its LDR
/// target in a second pass.
fn draw_quad(gpu: &Gpu, cache: &PipelineCache, samplers: &mut SamplerCache, texture: &GpuTexture, angle: f32) -> super::shot::Shot {
    let targets = SceneTargets::new(gpu, QUAD_SIZE);
    let mut uniforms = FrameUniforms::default();
    let offset = uniforms.push(&floats_to_bytes(&[angle, 1.3, 0.0, 0.0]));
    uniforms.flush(gpu);
    let uniform_layout = layout(gpu, &[uniform_entry(0, wgpu::ShaderStages::VERTEX)]);
    let texture_layout = layout(gpu, &[
        texture_entry(0, wgpu::TextureViewDimension::D2, true),
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]);
    let hdr_layout = layout(gpu, &[texture_entry(0, wgpu::TextureViewDimension::D2, false)]);
    let (l0, l1, l2) = (uniform_layout.clone(), texture_layout.clone(), hdr_layout.clone());
    let depth_fmt = targets.depth.format;
    let scene = ready(cache, &key(600, PassState { cull: CullKey::NONE, ..PassState::opaque() }), move || PipelineDesc {
        label: "quad".into(),
        vertex: ShaderStageDesc::wgsl(QUAD_WGSL, "vs"),
        fragment: Some(ShaderStageDesc::wgsl(QUAD_WGSL, "fs")),
        bind_group_layouts: vec![Some(l0), Some(l1)],
        color_formats: vec![Some(targets_hdr_format())],
        depth_format: Some(depth_fmt),
        ..PipelineDesc::default()
    });
    let tonemap = ready(cache, &key(610, PassState { cull: CullKey::NONE, depth_write: false, ..PassState::opaque() }), move || PipelineDesc {
        label: "tone map".into(),
        vertex: ShaderStageDesc::wgsl(TONEMAP_WGSL, "vs"),
        fragment: Some(ShaderStageDesc::wgsl(TONEMAP_WGSL, "fs")),
        bind_group_layouts: vec![Some(l2)],
        color_formats: vec![Some(wgpu::TextureFormat::Rgba8Unorm)],
        ..PipelineDesc::default()
    });
    let sampler = samplers.get(gpu, SamplerState::wrap());
    let uniform_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("quad uniforms"),
        layout: &uniform_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_resource(&uniforms) }],
    });
    let texture_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("quad texture"),
        layout: &texture_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&texture.view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
        ],
    });
    let hdr_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tone map"),
        layout: &hdr_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&targets.hdr.view) }],
    });
    shoot_into(gpu, &targets, |encoder| {
        {
            let mut rp = pass(encoder, &[color_attachment(&targets.hdr.view)], Some(depth_attachment(&targets.depth.view, depth_fmt, wgpu::LoadOp::Clear(DEPTH_CLEAR))));
            rp.set_pipeline(&scene);
            rp.set_bind_group(0, &uniform_group, &[offset]);
            rp.set_bind_group(1, &texture_group, &[]);
            rp.draw(0..6, 0..1);
        }
        {
            let mut rp = pass(encoder, &[color_attachment(&targets.ldr.view)], None);
            rp.set_pipeline(&tonemap);
            rp.set_bind_group(0, &hdr_group, &[]);
            rp.draw(0..3, 0..1);
        }
        FrameStats::default()
    })
}

fn targets_hdr_format() -> wgpu::TextureFormat {
    crate::app::model_preview::next::gpu::targets::HDR_FORMAT
}

/// A mipmapped BGRA8 checker whose levels differ in colour, so trilinear
/// filtering shows in the picture.
fn checker(size: u32, mips: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for level in 0..mips {
        let side = mip_extent(size, level);
        for y in 0..side {
            for x in 0..side {
                let on = ((x * 8 / side.max(1)) + (y * 8 / side.max(1))).is_multiple_of(2);
                let tint = (level * 40) as u8;
                bytes.extend(if on { [tint, 200, 255 - tint, 255] } else { [30, tint, 60, 255] });
            }
        }
    }
    bytes
}

/// The same frame drawn 12 times reads back the same LDR and HDR bytes
/// (research 3 section 6), and matches this adapter's golden. The frame
/// goes through the scene targets: HDR above 1, then a tone-map pass into
/// LDR. Must fail: the quad turned by one degree.
#[test]
fn read_back_is_deterministic_over_twelve_repeats() {
    let Some(gpu) = gpu_for("read_back_is_deterministic_over_twelve_repeats") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let mut samplers = SamplerCache::default();
    let bytes = checker(64, 7);
    let texture = upload_texture(gpu, &TextureUpload {
        format: BitmapFormat::A8r8g8b8,
        kind: TextureKind::D2,
        width: 64,
        height: 64,
        mips: 7,
        srgb: true,
        order: SubresourceOrder::ChainMajor,
        bytes: &bytes,
    })
    .expect("the checker");
    assert_eq!(texture.format, wgpu::TextureFormat::Bgra8UnormSrgb);
    let first = draw_quad(gpu, &cache, &mut samplers, &texture, 0.35);
    let (ldr_hash, hdr_bytes): (String, Vec<u8>) = (sha256_hex(&first.ldr), first.hdr.iter().flat_map(|h| h.to_le_bytes()).collect());
    let hdr_hash = sha256_hex(&hdr_bytes);
    let peak = first.hdr.iter().map(|&h| half_to_f32(h)).fold(0.0, f32::max);
    eprintln!("ldr {ldr_hash}, hdr {hdr_hash}, HDR peak {peak}");
    assert!(peak > 1.0, "the HDR target held nothing above 1");
    for repeat in 1..12 {
        let again = draw_quad(gpu, &cache, &mut samplers, &texture, 0.35);
        assert_eq!(sha256_hex(&again.ldr), ldr_hash, "repeat {repeat}: LDR differs");
        let again_hdr: Vec<u8> = again.hdr.iter().flat_map(|h| h.to_le_bytes()).collect();
        assert_eq!(sha256_hex(&again_hdr), hdr_hash, "repeat {repeat}: HDR differs");
    }
    let turned = draw_quad(gpu, &cache, &mut samplers, &texture, 0.35 + 1.0_f32.to_radians());
    let diff = compare(&first.ldr, &turned.ldr, 2.0 / 255.0);
    eprintln!("turned by 1°: {} pixels differ", diff.differing);
    assert!(diff.differing > 50, "a turned quad looks the same");
    let golden = check_golden(gpu, "textured_quad", QUAD_SIZE, &first.ldr, 2.0 / 255.0, 0);
    assert!(matches!(golden, Golden::Matched | Golden::Recorded | Golden::Close(_)));
}

/// H4-WARTHOG, with `BLAM_TEST_H4EK`: the storm warthog's normal map goes up
/// as its stored blocks: the PC's signed `dxn` at its own 2048×1024 with every
/// level, as BC5 SNORM, and each level fetches what the CPU decode of its
/// blocks reads (within Apple's 6-bit BC5 weights, as above). The control:
/// the decode the preview used to bind is cut to 1024 across, half the
/// game's size, and a flipped byte in the blocks is caught.
#[test]
fn the_warthog_normal_map_uploads_as_its_stored_blocks() {
    use crate::app::model_preview::gen3::materials::{read_gen3_bitmap, stored_blocks};
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::load::TagReader;
    use crate::core::game::GameId;
    use blam_tags::bitmap::SamplerKind;
    let Some(source) = kit_source(GameId::Halo4) else { return };
    let Some(gpu) = gpu_for("the_warthog_normal_map_uploads_as_its_stored_blocks") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let reader = TagReader::with_game_shaders(&source, true);
    let path = "objects\\vehicles\\human\\storm_warthog\\bitmaps\\storm_warthog_default\\storm_warthogexterior_normal";
    let (image, texels, _) = read_gen3_bitmap(&reader, path, 0, SamplerKind::Texture2D).expect("the warthog's normal map decodes");
    let blam_sim::bitmaps::bitmap_images::Image::Flat(decoded) = &*image else { panic!("a flat map") };
    assert_eq!((decoded.width, decoded.height), (1024, 512), "the control: the decode is capped at 1024");
    assert_eq!(texels, blam_sim::bitmaps::bitmap_images::ImageTexels::Signed);
    let blocks = stored_blocks(&image).expect("the decode's stored blocks");
    assert_eq!((blocks.format, blocks.width, blocks.height, blocks.cube), (BitmapFormat::DxnSnorm, 2048, 1024, false));
    assert!(blocks.mips > 1, "every stored level");
    let crate::app::model_preview::next::cache::textures::OwnedTexture::Bitmap { format, kind, width, height, mips, srgb, order, bytes } = blocks.load().expect("the blocks read again")
    else {
        panic!("BC5 goes up as its blocks, not decoded");
    };
    assert_eq!((format, kind, width, height, mips), (BitmapFormat::DxnSnorm, TextureKind::D2, 2048, 1024, blocks.mips));
    let up = TextureUpload { format, kind, width, height, mips, srgb, order, bytes: &bytes };
    let tol = 3.0 / 127.0 + 1e-4;
    let (differing, chosen) = bitmap_differences(gpu, &cache, &up, &bytes, tol);
    eprintln!("warthog normal {}×{}, {} levels as {chosen:?}: {differing} texels beyond {tol}", blocks.width, blocks.height, blocks.mips);
    assert_eq!(chosen, wgpu::TextureFormat::Bc5RgSnorm);
    assert_eq!(differing, 0);
    // The control: the first block's red and green endpoints moved by a
    // quarter of the range (signed endpoints near 0 barely move under a
    // flipped index byte, which the 3/127 tolerance rightly takes).
    let mut flipped = bytes.clone();
    for at in [0, 1, 8, 9] {
        flipped[at] ^= 0x40;
    }
    let (caught, _) = bitmap_differences(gpu, &cache, &TextureUpload { bytes: &flipped, ..up }, &bytes, tol);
    assert!(caught > 0, "a flipped byte went unseen");
}

/// H4-WARTHOG: where BC5 cannot be made (a base not a multiple of 4), the
/// signed `dxn` decodes to SNORM texels that read the values BC5 SNORM
/// would: -1..1, not the decoder's +128 bias read as UNORM. The control: the
/// biased bytes read as UNORM sit about 0.5 away.
#[test]
fn a_signed_dxn_decoded_on_the_cpu_reads_signed() {
    let Some(gpu) = gpu_for("a_signed_dxn_decoded_on_the_cpu_reads_signed") else { return };
    let cache = PipelineCache::new(gpu, 2);
    let mut rng = Lcg(0xd0c5);
    let (width, height, mips) = (18, 10, 2);
    let bytes = rng.bytes(BitmapFormat::DxnSnorm.surface_bytes(width, height, mips) as usize);
    let up = TextureUpload { format: BitmapFormat::DxnSnorm, kind: TextureKind::D2, width, height, mips, srgb: false, order: SubresourceOrder::ChainMajor, bytes: &bytes };
    let texture = upload_texture(gpu, &up).expect("an odd-sized dxn upload");
    assert_eq!(texture.format, wgpu::TextureFormat::Rgba8Snorm, "decoded, under a signed view");
    let view = texture.texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() });
    let fetched = fetch_all(gpu, &cache, &view, false, [width, height], 1, texture.mips);
    let mut worst = 0f32;
    let mut unorm_worst = 0f32;
    for (_, level, texels) in fetched {
        let (w, h) = (mip_extent(width, level), mip_extent(height, level));
        let offset = blam_tags::bitmap::subresource_offset(BitmapFormat::DxnSnorm, width, height, mips, 1, SubresourceOrder::ChainMajor, 0, level) as usize;
        let one = BitmapFormat::DxnSnorm.level_bytes(w, h) as usize;
        let expected = expected_texels(BitmapFormat::DxnSnorm, w, h, &bytes[offset..offset + one]);
        let biased = blam_tags::bitmap::decode::decode_to_rgba8(BitmapFormat::DxnSnorm, w, h, &bytes[offset..offset + one], P8Palette::Halo2).expect("a CPU decode");
        for (i, (got, want)) in texels.as_chunks::<4>().0.iter().zip(expected.as_chunks::<4>().0).enumerate() {
            for c in 0..2 {
                worst = worst.max((got[c] - want[c]).abs());
                unorm_worst = unorm_worst.max((f32::from(biased[i * 4 + c]) / 255.0 - want[c]).abs());
            }
        }
    }
    eprintln!("signed dxn decoded: worst {worst}; read as UNORM it would be {unorm_worst} off");
    assert!(worst <= 1.0 / 127.0 + 1e-4, "the decoded texels read signed");
    assert!(unorm_worst > 0.25, "the control: biased bytes under UNORM read wrong");
}
