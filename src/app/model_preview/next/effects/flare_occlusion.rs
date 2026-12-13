//! Lens flare occlusion for a still view, shared by every game's flare
//! layer (package G-FL).
//!
//! The games test a flare's occlusion area with a hardware occlusion query:
//! a camera-facing quad drawn depth tested against the scene, its passed
//! pixels counted and divided by the pixels the quad should cover, the
//! result smoothed over frames. A still preview has one moment and no
//! history, so the share is measured directly: N × N taps spread over the
//! area's rectangle on screen, each compared with the depth buffer, in the
//! same frame and after the opaque depth is final. Nothing reads a clock.
//!
//! The rule the games share:
//!
//! - **Halo 3** (Ares `render/render_lens_flares.cpp`, `lens_flares_render`
//!   `0x1806AF990`): `visible = clamp(pixels_visible /
//!   expected_pixel_count)`, the expected count the area's whole rectangle
//!   in pixels (`lens_flare_render_internal`, `occlusion_screen_extents`,
//!   not clipped to the window), so the share of an area hanging off the
//!   screen counts its off-screen part as hidden. ODST, Reach and Halo 4
//!   descend from it `[inferred: their own counts not read]`.
//! - **Halo 2** (`lens_flare_occlusion_callback` M `0x92DCD0`, read this
//!   round in `halo2_tag_test.exe`): the callback returns the projected
//!   square's whole area in pixels (`(2w)(2h)/4 × width × height`, not
//!   clipped) as the query's expected count; the same rule.
//! - **Halo CE** (`rasterizer_lens_flares_submit_occlusion_tests` MCC
//!   `0x83A9A0`): its count and history filter (`sub_83AD70`) were not read;
//!   W10's layer divides by the taps on screen and draws nothing when none
//!   is ([`FlareTaps::visible_on_screen`]).
//!
//! [`flare_taps_wgsl`] is the tap loop as a WGSL function each game's shader
//! includes; [`flare_taps`] is its CPU twin (the unit tests' reference), and
//! [`camera_facing_patch`] the screen rectangle of a camera-facing square of
//! a world radius (`sub_937170` in Halo 2, the same projection CE's layer
//! uses). Depth is reversed in this renderer: a tap passes when the area's
//! depth is at least the scene's (the games' `GREATEREQUAL` on their own
//! reversed buffers, `LESSEQUAL` on a forward one).

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;

/// Taps a side the gen3 games and Halo 2 take (Halo 3's resolve, proven in
/// 3-wgpu-proof §3a).
pub const TAPS: u32 = 16;

/// An occlusion area on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcclusionPatch {
    /// Its centre, pixels from the target's top-left corner (row = (ndc y +
    /// 1) / 2 × height: the renderer's shaders turn y at the end).
    pub center: [f32; 2],
    /// Half its width and height, pixels.
    pub half: [f32; 2],
    /// Its depth as the depth buffer holds it.
    pub depth: f32,
}

/// What the taps of one area found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub struct FlareTaps {
    /// Taps on screen the scene does not hide.
    pub passed: u32,
    /// Taps on screen.
    pub on_screen: u32,
    /// Every tap (N × N).
    pub total: u32,
}

#[cfg(test)]
impl FlareTaps {
    /// The games' share: passed over the whole area, off-screen taps
    /// hidden (module doc).
    #[cfg(test)]
    pub fn visible(&self) -> f32 {
        if self.total == 0 { 0.0 } else { self.passed as f32 / self.total as f32 }
    }

    /// The share of the taps on screen, none when no tap is (Halo CE's
    /// layer).
    #[cfg(test)]
    pub fn visible_on_screen(&self) -> Option<f32> {
        (self.on_screen > 0).then(|| self.passed as f32 / self.on_screen as f32)
    }
}

/// Where world point `p` lands in `view`'s target: pixels from the top-left
/// and buffer depth, none behind the eye. Depth is `z / w` (direct) or
/// `(z / w + 1) / 2` (the GL form).
pub fn project(view: &View, p: [f32; 3]) -> Option<([f32; 2], f32)> {
    let c = view.clip(p);
    if c[3] <= 1e-6 {
        return None;
    }
    let ndc = [c[0] / c[3], c[1] / c[3], c[2] / c[3]];
    let depth = match view.depth {
        DepthConvention::Direct => ndc[2],
        DepthConvention::GlFixup => (ndc[2] + 1.0) * 0.5,
    };
    let [w, h] = view.size.map(|s| s as f32);
    Some(([(ndc[0] + 1.0) * 0.5 * w, (ndc[1] + 1.0) * 0.5 * h], depth))
}

/// The screen rectangle of a camera-facing square of half side `radius`
/// (world units) centred at `center`: half extents `radius · P₀₀ / w` and
/// `radius · P₁₁ / w` of the half screen (`sub_937170`'s `a4`), none behind
/// the eye or with no extent.
pub fn camera_facing_patch(view: &View, center: [f32; 3], radius: f32) -> Option<OcclusionPatch> {
    if radius <= 0.0 {
        return None;
    }
    let (pixel, depth) = project(view, center)?;
    let [width, height] = view.size.map(|s| s as f32);
    // `P₀₀ / w` and `P₁₁ / w` of a standard projection, measured through the
    // view's own matrix (`shader::unit_spans`) over the distance along the
    // view, which holds for the object view too (its `P₁₁` is 0 centred,
    // and its w is not the distance).
    let frame = super::systems::view_frame_of(view);
    let distance: f32 = (0..3).map(|k| (center[k] - frame.eye[k]) * frame.forward[k]).sum();
    if distance <= f32::EPSILON {
        return None;
    }
    let [across, up] = super::shader::unit_spans(view);
    let half = [radius * across / distance * width * 0.5, radius * up / distance * height * 0.5];
    Some(OcclusionPatch { center: pixel, half, depth })
}

/// Tap `(x, y)`'s texel over `patch` (`n` a side): the WGSL's rule.
#[cfg(test)]
fn tap_texel(patch: &OcclusionPatch, x: u32, y: u32, n: u32) -> [i32; 2] {
    std::array::from_fn(|k| {
        let i = if k == 0 { x } else { y };
        let t = (i as f32 + 0.5) / n as f32 * 2.0 - 1.0;
        (patch.center[k] + t * patch.half[k]).floor() as i32
    })
}

/// [`flare_taps_wgsl`] on the CPU: `depth_at` reads the buffer at a texel of
/// a `size` target.
#[cfg(test)]
pub fn flare_taps(depth_at: impl Fn([i32; 2]) -> f32, size: [u32; 2], patch: &OcclusionPatch, n: u32) -> FlareTaps {
    let mut taps = FlareTaps { passed: 0, on_screen: 0, total: n * n };
    for y in 0..n {
        for x in 0..n {
            let texel = tap_texel(patch, x, y, n);
            if texel[0] >= 0 && texel[1] >= 0 && texel[0] < size[0] as i32 && texel[1] < size[1] as i32 {
                taps.on_screen += 1;
                if patch.depth >= depth_at(texel) {
                    taps.passed += 1;
                }
            }
        }
    }
    taps
}

/// The tap loop as WGSL, reading the module-scope texture `depth` (a
/// `texture_depth_2d` when `depth_texture`, else a `texture_2d<f32>` whose
/// red channel is the depth): `flare_occlusion_taps(center, half,
/// patch_depth, n)` returns (passed, on screen, total) as floats, the
/// arguments as in [`OcclusionPatch`]. Callable from any stage.
pub fn flare_taps_wgsl(depth: &str, depth_texture: bool) -> String {
    let channel = if depth_texture { "" } else { ".r" };
    format!(
        r"
// Lens flare occlusion taps (effects::flare_occlusion): n x n taps over the
// area's rectangle; an off-screen tap is not on screen and does not pass;
// reversed depth: a tap passes when the area is at least as near as the scene.
fn flare_occlusion_taps(center: vec2<f32>, half: vec2<f32>, patch_depth: f32, n: u32) -> vec3<f32> {{
    let dims = vec2<i32>(textureDimensions({depth}));
    var passed = 0u;
    var on_screen = 0u;
    for (var y = 0u; y < n; y++) {{
        for (var x = 0u; x < n; x++) {{
            let t = (vec2<f32>(f32(x), f32(y)) + 0.5) / f32(n) * 2.0 - 1.0;
            let texel = vec2<i32>(floor(center + t * half));
            if (all(texel >= vec2<i32>(0)) && all(texel < dims)) {{
                on_screen++;
                if (patch_depth >= textureLoad({depth}, texel, 0){channel}) {{
                    passed++;
                }}
            }}
        }}
    }}
    return vec3<f32>(f32(passed), f32(on_screen), f32(n * n));
}}

// The games' share (passed over the whole area); 0 for no taps.
fn flare_occlusion_visible(taps: vec3<f32>) -> f32 {{
    if (taps.z <= 0.0) {{
        return 0.0;
    }}
    return taps.x / taps.z;
}}
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(texel: [i32; 2]) -> f32 {
        // A wall at depth 0.5 over the left half of a 256² target; open
        // (cleared, depth 0) on the right.
        if texel[0] < 128 { 0.5 } else { 0.0 }
    }

    fn patch(x: f32, y: f32, depth: f32) -> OcclusionPatch {
        OcclusionPatch { center: [x, y], half: [8.0, 8.0], depth }
    }

    /// Behind the wall nothing passes; clear of it all; across its edge half;
    /// in front of it all. Half off the screen the games' share counts the
    /// off-screen half hidden (14 of 16 columns on screen: 0.875), where the
    /// on-screen share (CE's) says 1: the control that the two rules differ.
    #[test]
    fn taps_measure_the_visible_share_of_the_whole_area() {
        let size = [256, 256];
        let at = |p: OcclusionPatch| flare_taps(wall, size, &p, TAPS);
        assert_eq!(at(patch(64.0, 128.0, 0.25)).visible(), 0.0, "behind the wall");
        assert_eq!(at(patch(192.0, 128.0, 0.25)).visible(), 1.0, "clear of it");
        assert_eq!(at(patch(128.0, 128.0, 0.25)).visible(), 0.5, "across its edge");
        assert_eq!(at(patch(64.0, 128.0, 0.75)).visible(), 1.0, "in front of it");
        let edge = at(patch(250.0, 128.0, 0.25));
        assert_eq!((edge.on_screen, edge.total), (224, 256));
        assert!((edge.visible() - 0.875).abs() < 1e-6, "{edge:?}");
        assert_eq!(edge.visible_on_screen(), Some(1.0));
        let gone = at(patch(-100.0, 128.0, 0.25));
        assert_eq!((gone.visible(), gone.visible_on_screen()), (0.0, None), "wholly off screen");
    }

    /// A camera-facing square straight ahead lands at the centre with the
    /// projection's extent; behind the eye or of no radius there is none.
    #[test]
    fn a_square_ahead_projects_to_the_centre() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use blam_tags::math::RealPoint3d;
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([200, 100]);
        let p = camera_facing_patch(&view, [10.0, 0.0, 0.0], 1.0).expect("ahead");
        assert!((p.center[0] - 100.0).abs() < 1e-3 && (p.center[1] - 50.0).abs() < 1e-3, "{p:?}");
        // fov 90° vertical: P11 = 1, so 1 unit at 10 is 1/10 of the half height.
        assert!((p.half[1] - 5.0).abs() < 1e-3, "{p:?}");
        let near = camera_facing_patch(&view, [5.0, 0.0, 0.0], 1.0).unwrap();
        assert!((near.half[1] - 2.0 * p.half[1]).abs() < 1e-3 && near.depth > p.depth, "nearer: larger, and deeper in the reversed buffer");
        assert!(camera_facing_patch(&view, [-10.0, 0.0, 0.0], 1.0).is_none());
        assert!(camera_facing_patch(&view, [10.0, 0.0, 0.0], 0.0).is_none());
    }

    /// Under the object view (`View::from_model_camera`, whose depth sits in
    /// eye y) the patch spans what the sphere's edge projects to: one radius
    /// up from the centre, along the camera's up, lands `half[1]` pixels
    /// away. The control: the standard reading `P₁₁ / w` gives nothing for a
    /// centred object view.
    #[test]
    fn the_patch_holds_for_the_object_view() {
        use crate::app::model_preview::common::camera::ModelGpuCamera;
        const SIZE: [u32; 2] = [800, 600];
        let camera = ModelGpuCamera {
            center: [1.0, -2.0, 0.5],
            scale: 1.0,
            yaw: 0.6,
            pitch: 0.25,
            clip_scale: [2.0 * 300.0 / SIZE[0] as f32, 2.0 * 300.0 / SIZE[1] as f32],
            clip_offset: [0.0, 0.0],
            depth_scale: 0.02,
            depth_map: [0.9, -0.1],
            perspective: 0.08,
        };
        let view = View::from_model_camera(&camera, SIZE);
        let frame = super::super::systems::view_frame_of(&view);
        let center = camera.center;
        let radius = 0.05;
        let p = camera_facing_patch(&view, center, radius).expect("in view");
        let edge: [f32; 3] = std::array::from_fn(|k| center[k] + frame.up[k] * radius);
        let (low, high) = (view.clip(center), view.clip(edge));
        let pixels = (high[1] / high[3] - low[1] / low[3]).abs() * SIZE[1] as f32 * 0.5;
        assert!(pixels > 1.0, "the edge moves on screen: {pixels}");
        assert!((p.half[1] - pixels).abs() < 0.02 * pixels, "the patch's {} px, the edge's {pixels}", p.half[1]);
        let standard = radius * view.projection[1][1].abs() / low[3] * SIZE[1] as f32 * 0.5;
        assert!((standard - pixels).abs() > 0.5 * pixels, "the old reading {standard} must miss the edge's {pixels}");
    }

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    }

    const PROBE_WGSL: &str = r"
struct Params { count: vec4<u32>, patches: array<vec4<f32>, 16> }
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let index = u32(at.x);
    if (index >= params.count.x) { return vec4<f32>(0.0); }
    let rect = params.patches[index * 2u];
    let depth = params.patches[index * 2u + 1u].x;
    let taps = flare_occlusion_taps(rect.xy, rect.zw, depth, params.count.y);
    return vec4<f32>(flare_occlusion_visible(taps), taps.y / taps.z, taps.x, 1.0);
}
";

    fn probe_source() -> String {
        format!("{PROBE_WGSL}{}", flare_taps_wgsl("scene_depth", true))
    }

    /// The function validates over both texture kinds.
    #[test]
    fn the_tap_function_validates() {
        validate(&probe_source());
        let float = format!(
            "@group(0) @binding(0) var zbuffer: texture_2d<f32>;\n{}\n@fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(flare_occlusion_visible(flare_occlusion_taps(vec2<f32>(4.0), vec2<f32>(2.0), 0.5, 8u))); }}\n",
            flare_taps_wgsl("zbuffer", false)
        );
        validate(&float);
    }

    const OCCLUDER_WGSL: &str = r"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);
}
";

    /// GPU gate: a wall at depth 0.5 over the left half of a 256² depth
    /// buffer. An area behind it reads 0 (the flare draws nothing); the same
    /// area moved clear of it reads 1 (it draws: the control that must
    /// disagree); across the edge 0.5; in front of the wall 1; half off the
    /// screen 0.875 by the games' rule. Each matches the CPU twin.
    #[test]
    fn a_wall_hides_the_area_and_the_open_screen_does_not() {
        use std::borrow::Cow;
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("a_wall_hides_the_area_and_the_open_screen_does_not") else { return };
        let device = &gpu.device;
        let size = 256u32;
        let format = wgpu::TextureFormat::Depth32Float;
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare occlusion test depth"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
        let occluder_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("occluder"), source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(OCCLUDER_WGSL)) });
        let occluder = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("occluder"),
            layout: None,
            vertex: wgpu::VertexState { module: &occluder_module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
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
        let probe_source = probe_source();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("flare taps probe"), source: wgpu::ShaderSource::Wgsl(Cow::Owned(probe_source)) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("flare taps probe"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("flare taps probe"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let out_format = wgpu::TextureFormat::Rgba32Float;
        let probe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flare taps probe"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: out_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let patches = [patch(64.0, 128.0, 0.25), patch(192.0, 128.0, 0.25), patch(128.0, 128.0, 0.25), patch(64.0, 128.0, 0.75), patch(250.0, 128.0, 0.25)];
        let mut words = vec![0u32; 4 + 16 * 4];
        words[0] = patches.len() as u32;
        words[1] = TAPS;
        for (i, p) in patches.iter().enumerate() {
            let at = 4 + i * 8;
            for (k, v) in [p.center[0], p.center[1], p.half[0], p.half[1], p.depth].into_iter().enumerate() {
                words[at + k] = v.to_bits();
            }
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("flare taps probe"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&params, 0, &bytes);
        let out = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare taps out"),
            size: wgpu::Extent3d { width: 8, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: out_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out.create_view(&wgpu::TextureViewDescriptor::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flare taps probe"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&depth_view) },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare taps test") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("occluder"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&occluder);
            pass.set_scissor_rect(0, 0, size / 2, size);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("flare taps probe"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&probe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        let read = crate::app::model_preview::next::gpu::readback::read_back(gpu, &out, wgpu::TextureAspect::All, 0, 0);
        let texel = |i: usize| -> [f32; 4] { std::array::from_fn(|k| f32::from_le_bytes(read[(i * 4 + k) * 4..(i * 4 + k) * 4 + 4].try_into().unwrap())) };
        let visible: Vec<f32> = (0..patches.len()).map(|i| texel(i)[0]).collect();
        println!("flare occlusion gate: visible {visible:?}, edge on-screen share {}", texel(4)[1]);
        assert_eq!(visible[0], 0.0, "behind the wall: the flare draws nothing");
        assert_eq!(visible[1], 1.0, "clear of the wall: the flare draws (the control)");
        assert_eq!(visible[2], 0.5, "across the wall's edge");
        assert_eq!(visible[3], 1.0, "in front of the wall");
        assert!((visible[4] - 0.875).abs() < 1e-6, "half off the screen counts its off-screen part hidden: {}", visible[4]);
        assert!((texel(4)[1] - 0.875).abs() < 1e-6);
        for (i, p) in patches.iter().enumerate() {
            assert_eq!(visible[i], flare_taps(wall, [size, size], p, TAPS).visible(), "patch {i}: the GPU and its CPU twin agree");
        }
    }
}
