//! The translated WGSL drawn by wgpu and compared with the reference
//! interpreter and the engine formulas (research 6 section 5, ported from
//! the prototype's `run` and the study's interp.py / formulas.py). Skipped,
//! with a line, when no adapter answers.
//!
//! Each pixel shader draws one 32×32 `Rgba32Float` quad whose varyings are
//! affine in the quad's (u, v), from 8×8 RGBA8 textures sampled clamp to
//! edge with nearest or linear filtering.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::future::Future;
use std::task::{Context, Poll, Waker};

use super::bytecode::Stage;
use super::interp::{self, COEFF_ROWS, Filter, H, Run, TEX, W};
use super::manifest::Role;
use super::tests::corpus;
use super::wgsl::{Bindings, Translation, Varying};
use super::{Shader, formulas};

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        std::thread::yield_now();
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Option<Gpu> {
    if std::env::var_os("BABOON_SKIP_GPU_TESTS").is_some_and(|value| !value.is_empty()) {
        eprintln!("skip: BABOON_SKIP_GPU_TESTS");
        return None;
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("skip: no wgpu adapter");
        return None;
    };
    eprintln!("adapter: {} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
    Some(Gpu { device, queue })
}

/// A vertex stage feeding each varying `row0 + row1·u + row2·v` over a
/// full-target quad, from a uniform of coefficient rows.
fn test_vertex_stage(varyings: &[Varying]) -> String {
    let mut s = format!(
        "struct Coeff {{ c: array<vec4<f32>, {COEFF_ROWS}> }}\n@group(1) @binding(0) var<uniform> k: Coeff;\nstruct VOut {{\n    @builtin(position) pos: vec4<f32>,\n"
    );
    for varying in varyings {
        let _ = writeln!(s, "    @location({0}) l{0}: vec4<f32>,", varying.location);
    }
    s.push_str("}\n@vertex\nfn vs_main(@builtin(vertex_index) i: u32) -> VOut {\n    let u = f32(i & 1u);\n    let v = f32(i >> 1u);\n    var o: VOut;\n    o.pos = vec4<f32>(2.0 * u - 1.0, 1.0 - 2.0 * v, 0.5, 1.0);\n");
    for varying in varyings {
        let row = varying.location * 3;
        let _ = writeln!(s, "    o.l{} = k.c[{row}] + k.c[{}] * u + k.c[{}] * v;", varying.location, row + 1, row + 2);
    }
    s.push_str("    return o;\n}\n");
    s
}

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    resources: wgpu::BindGroupLayout,
    coefficients: wgpu::BindGroupLayout,
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn pixel_pipeline(g: &Gpu, t: &Translation) -> Result<Pipeline, String> {
    let scope = g.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fs = g.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(t.wgsl.as_str().into()),
    });
    let vs = g.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(test_vertex_stage(&t.varyings).into()),
    });
    let stage = wgpu::ShaderStages::FRAGMENT;
    let mut entries: Vec<wgpu::BindGroupLayoutEntry> = t.constant_buffers.iter().map(|cb| uniform_entry(cb.binding, stage)).collect();
    for texture in &t.textures {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: texture.binding,
            visibility: stage,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        });
    }
    for sampler in &t.samplers {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: sampler.binding,
            visibility: stage,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let resources = g.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
    let coefficients = g.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
    });
    let layout = g.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&resources), Some(&coefficients)],
        immediate_size: 0,
    });
    let targets: Vec<Option<wgpu::ColorTargetState>> = t
        .color_outputs
        .iter()
        .map(|_| {
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba32Float, blend: None, write_mask: wgpu::ColorWrites::ALL })
        })
        .collect();
    let pipeline = g.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: &vs, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: &fs,
            entry_point: Some(t.entry),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    match block_on(scope.pop()) {
        Some(error) => Err(error.to_string()),
        None => Ok(Pipeline { pipeline, resources, coefficients }),
    }
}

fn buffer(g: &Gpu, bytes: &[u8]) -> wgpu::Buffer {
    let buffer = g.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.len().max(16) as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    g.queue.write_buffer(&buffer, 0, bytes);
    buffer
}

/// Draw `run` through the translated shader; the first target's texels.
fn render(g: &Gpu, t: &Translation, p: &Pipeline, run: &Run) -> Vec<[f32; 4]> {
    let words = |w: &[u32]| -> Vec<u8> { w.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let cb_buffers: BTreeMap<u32, wgpu::Buffer> = run.cbs.iter().map(|(slot, w)| (*slot, buffer(g, &words(w)))).collect();
    let extent = wgpu::Extent3d { width: TEX, height: TEX, depth_or_array_layers: 1 };
    let mut views = BTreeMap::new();
    for (slot, bytes) in &run.textures {
        let texture = g.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        g.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(TEX * 4), rows_per_image: Some(TEX) },
            extent,
        );
        views.insert(*slot, texture.create_view(&Default::default()));
    }
    let filter = match run.filter {
        Filter::Nearest => wgpu::FilterMode::Nearest,
        Filter::Linear => wgpu::FilterMode::Linear,
    };
    let sampler = g.device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        ..Default::default()
    });
    let mut entries = Vec::new();
    for cb in &t.constant_buffers {
        entries.push(wgpu::BindGroupEntry { binding: cb.binding, resource: cb_buffers[&cb.slot].as_entire_binding() });
    }
    for texture in &t.textures {
        entries.push(wgpu::BindGroupEntry { binding: texture.binding, resource: wgpu::BindingResource::TextureView(&views[&texture.slot]) });
    }
    for s in &t.samplers {
        entries.push(wgpu::BindGroupEntry { binding: s.binding, resource: wgpu::BindingResource::Sampler(&sampler) });
    }
    let resources = g.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &p.resources, entries: &entries });
    let coeff: Vec<u8> = run.coeff.iter().flat_map(|f| f.to_le_bytes()).collect();
    let coeff = buffer(g, &coeff);
    let coefficients = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.coefficients,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: coeff.as_entire_binding() }],
    });
    let target_extent = wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 };
    let targets: Vec<wgpu::Texture> = t
        .color_outputs
        .iter()
        .map(|_| {
            g.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: target_extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        })
        .collect();
    let target_views: Vec<wgpu::TextureView> = targets.iter().map(|t| t.create_view(&Default::default())).collect();
    let readback = g.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(W * H * 16),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = g.device.create_command_encoder(&Default::default());
    {
        let attachments: Vec<Option<wgpu::RenderPassColorAttachment>> = target_views
            .iter()
            .map(|view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: -7.0, g: -7.0, b: -7.0, a: -7.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &resources, &[]);
        pass.set_bind_group(1, &coefficients, &[]);
        pass.draw(0..4, 0..1);
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &targets[0], mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 16), rows_per_image: Some(H) },
        },
        target_extent,
    );
    g.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = slice.get_mapped_range().unwrap();
    let floats: Vec<f32> = data.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    floats.as_chunks::<4>().0.to_vec()
}

fn widen(pixels: &[[f32; 4]]) -> Vec<[f64; 4]> {
    pixels.iter().map(|p| p.map(f64::from)).collect()
}

fn tolerance(filter: Filter) -> f64 {
    match filter {
        Filter::Nearest => 1e-4,
        // The GPU's bilinear weights are quantised to about 1/256.
        Filter::Linear => 2e-2,
    }
}

#[test]
fn the_translated_pixel_shaders_draw_what_the_interpreter_computes() {
    let Some(corpus) = corpus() else { return };
    let Some(g) = gpu() else { return };
    let mut runs = 0;
    for (index, (entry, bytes)) in corpus.iter().filter(|(entry, _)| entry.stage == Stage::Pixel).enumerate() {
        let shader = Shader::parse(bytes).unwrap();
        let t = shader.translate(&Bindings::default()).unwrap();
        let p = pixel_pipeline(&g, &t).unwrap_or_else(|error| panic!("{}: {error}", entry.role.name()));
        // The depth-as-colour digits y and z read float32 bits below the
        // interpolant's last-ulp agreement (research 6 section 5): only x
        // and w are compared.
        let lanes: &[usize] = if entry.role == Role::DefaultDepth { &[0, 3] } else { &[0, 1, 2, 3] };
        for case in 0..2 {
            let base = Run::random(&t, index as u64 * 1000 + case, None, Filter::Nearest);
            for filter in [Filter::Nearest, Filter::Linear] {
                let run = base.with_filter(filter);
                let gpu = render(&g, &t, &p, &run);
                let want = widen(&interp::render(&shader, &t, &run));
                let (worst, over) = interp::compare(&want, &gpu, lanes, tolerance(filter));
                // Linear filtering's rounding may flip a branch on a pixel or
                // two (`0.5 < r1.y` in the UI shader at 0.49999).
                let allowed = match (filter, entry.role) {
                    (Filter::Nearest, Role::DefaultDepth) => 8,
                    (Filter::Nearest, _) => 0,
                    (Filter::Linear, _) => 4,
                };
                assert!(over <= allowed, "{} case {case} {filter:?}: {over} pixels over, worst {worst:e}", entry.role.name());
                runs += 1;
            }
        }
    }
    eprintln!("{runs} GPU runs agree with the interpreter");
    assert_eq!(runs, 49 * 4);

    // Must disagree: the gamma shader drawn with another gamma.
    let shader = Shader::parse(&super::tests::blob_for(&corpus, Role::ScreenGamma)).unwrap();
    let t = shader.translate(&Bindings::default()).unwrap();
    let p = pixel_pipeline(&g, &t).unwrap();
    let drawn = Run::random(&t, 3, Some(&[0.714, 0.1]), Filter::Nearest);
    let other = Run::random(&t, 3, Some(&[0.8, 0.1]), Filter::Nearest);
    let (_, over) = interp::compare(&widen(&interp::render(&shader, &t, &other)), &render(&g, &t, &p, &drawn), &[0, 1, 2], 1e-4);
    assert!(over > 512, "{over}");
}

#[test]
fn the_translated_shaders_draw_the_engine_formulas() {
    let Some(corpus) = corpus() else { return };
    let Some(g) = gpu() else { return };
    let mut runs = 0;
    for (role, constants) in formulas::COMPARED {
        let shader = Shader::parse(&super::tests::blob_for(&corpus, role)).unwrap();
        let t = shader.translate(&Bindings::default()).unwrap();
        let p = pixel_pipeline(&g, &t).unwrap();
        for seed in 0..4 {
            for filter in [Filter::Nearest, Filter::Linear] {
                let run = Run::random(&t, 9000 + seed, constants, filter);
                let (want, channels) = formulas::render(role, &run);
                let lanes: Vec<usize> = (0..channels).collect();
                let (worst, over) = interp::compare(&want, &render(&g, &t, &p, &run), &lanes, tolerance(filter));
                assert_eq!(over, 0, "{} seed {seed} {filter:?}: worst {worst:e}", role.name());
                runs += 1;
            }
        }
    }
    eprintln!("{runs} GPU runs agree with the engine formulas");
}
