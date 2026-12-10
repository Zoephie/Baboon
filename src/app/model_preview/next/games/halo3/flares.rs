//! Halo 3's lens flares in a level: where they are, the patch each tests
//! for occlusion, and the GPU pass that measures how much of each patch is
//! visible. Owned by B-7.
//!
//! Sources (1-h3-level E.6.1): `lens` attachments of objects (sky scenery
//! included: a "sun flare" is a `lens_flare` attached to the sky), and
//! lights with a `Lens Flare` (`light_submit_lens_flares`, G `0x1803A046C`).
//! Effect parts are B-8's.
//!
//! Occlusion (E-6.2): the game draws a camera-facing quad at the flare
//! (radius ÷ `2^occlusion inner radius scale`, pushed `occlusion offset
//! distance` toward the viewer or along the marker's forward) against the
//! depth buffer and counts the pixels that pass; `visible = clamp(pixels /
//! expected, 0, 1)`, drawn when above 0.05, through the flare's `falloff
//! function`. wgpu's occlusion queries are boolean, so the count is a
//! resolve pass instead (proven in 3-wgpu-proof §3a, 108 of 108 exact): one
//! fragment per flare tests N×N taps of the patch against the scene depth
//! and writes passed / taps on screen. Depth here is reversed: a tap passes
//! when the flare's depth is at least the scene's.
//!
//! Not done: drawing the reflections (explicit shader 46, the 156-byte
//! reflection walk with opacity feedback), the flare's distance and angle
//! fades on the patch, and `rotate occlusion testing box`.

use std::borrow::Cow;

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::TagStruct;
use blam_tags::tag_function::transition_function_evaluate;

use super::lights::Halo3Lights;
use super::objects::{Halo3LevelObjects, compose, dot3, elements, halo3_object_definition, has_flag, normalize3};
use crate::app::model_preview::common::flares::{OcclusionOffset, occlusion_inner_scale};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::DepthConvention;
use crate::app::model_preview::next::gpu::{Gpu, GpuTexture, with_error_scope};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, IDENTITY_TRANSFORM};

/// The most flares a frame resolves (`lens_flares_create`'s table holds 256).
pub const MAX_FLARES: usize = 256;
/// Taps a side: N×N per patch.
pub const RESOLVE_TAPS: u32 = 16;
/// `k_minimum_visible_lens_flare`.
pub const MINIMUM_VISIBLE: f32 = 0.05;
/// The resolve target's format: a texel per flare (fraction, share of taps
/// on screen, passed taps, 1).
pub const RESOLVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

/// `occlusion offset direction`: where the patch moves from the flare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlareOffset {
    TowardViewer,
    MarkerForward,
    None,
}

/// What occlusion needs of a `lens_flare` tag, by field name.
#[derive(Debug, Clone, PartialEq)]
pub struct Halo3FlareTag {
    pub path: String,
    pub tests_occlusion: bool,
    pub first_person_only: bool,
    /// `falloff function`, a transition table index.
    pub falloff: u8,
    pub occlusion_offset: f32,
    pub offset_direction: FlareOffset,
    /// The patch's share of the radius (`occlusion inner radius scale`).
    pub inner_share: f32,
    /// Reflection 0's `radius` bounds.
    pub radius: [f32; 2],
    /// Reflection 0's `radius scaled by distance`.
    pub radius_by_distance: bool,
}

impl Halo3FlareTag {
    pub fn read(path: &str, root: &TagStruct<'_>) -> Self {
        let reflection = elements(root, "reflections").into_iter().next();
        let radius = reflection.as_ref().map_or([0.0; 2], |r| {
            let b = r.read_real_bounds("radius");
            [b.lower, b.upper]
        });
        Self {
            path: path.to_owned(),
            tests_occlusion: !has_flag(root, "flags", "no occlusion test"),
            first_person_only: has_flag(root, "flags", "only render in first person"),
            falloff: root.read_int_any("falloff function").and_then(|i| u8::try_from(i).ok()).unwrap_or(0),
            occlusion_offset: root.read_real("occlusion offset distance").unwrap_or(0.0),
            offset_direction: match OcclusionOffset::read(*root, OcclusionOffset::TowardViewer) {
                OcclusionOffset::TowardViewer => FlareOffset::TowardViewer,
                OcclusionOffset::MarkerForward => FlareOffset::MarkerForward,
                OcclusionOffset::None => FlareOffset::None,
            },
            inner_share: occlusion_inner_scale(*root).unwrap_or(1.0),
            radius,
            radius_by_distance: reflection.as_ref().is_some_and(|r| has_flag(r, "flags", "radius scaled by distance")),
        }
    }

    /// The drawn radius at `scale`: `(upper − lower)·scale + lower`.
    pub fn radius_at(&self, scale: f32) -> f32 {
        (self.radius[1] - self.radius[0]) * scale + self.radius[0]
    }
}

/// What a flare hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlareOwner {
    /// A light in [`Halo3Lights::lights`].
    Light(u32),
    /// An object's attachment.
    Object { object: u32, attachment: u32 },
    /// A sky's scenery attachment (`ScenarioModel::skies` index).
    Sky { sky: u32, attachment: u32 },
}

/// One flare in the level.
#[derive(Debug, Clone, PartialEq)]
pub struct FlareSource {
    pub owner: FlareOwner,
    /// An index into [`Halo3Flares::tags`].
    pub tag: u32,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    /// The light's colour, or the attachment's change colour.
    pub tint: [f32; 3],
    pub scale: f32,
}

/// The level's flares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Halo3Flares {
    pub tags: Vec<Halo3FlareTag>,
    pub sources: Vec<FlareSource>,
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct FlareTable {
    tags: Vec<Halo3FlareTag>,
    by_path: std::collections::HashMap<String, Option<u32>>,
}

impl FlareTable {
    fn get(&mut self, p: &mut dyn TagProvider, path: &str, warnings: &mut Vec<String>) -> Option<u32> {
        if let Some(&known) = self.by_path.get(path) {
            return known;
        }
        let read = match p.read_tag("lens_flare", path) {
            Ok(tag) => {
                let flare = Halo3FlareTag::read(path, &tag.root());
                (!flare.first_person_only).then(|| {
                    self.tags.push(flare);
                    (self.tags.len() - 1) as u32
                })
            }
            Err(error) => {
                warnings.push(format!("lens_flare {path}: {error}"));
                None
            }
        };
        self.by_path.insert(path.to_owned(), read);
        read
    }
}

fn is_flare(r: &TagRef) -> bool {
    r.group == "lens_flare"
}

/// Every flare: lights' `Lens Flare`s (at the light's position and forward,
/// tinted by its colour at `time`), objects' and skies' `lens_flare`
/// attachments at their markers (skies at the origin, scale 1).
pub fn halo3_flare_sources(level: &Level, objects: &Halo3LevelObjects, lights: &Halo3Lights, time: f32, p: &mut dyn TagProvider) -> Halo3Flares {
    let mut table = FlareTable::default();
    let mut out = Halo3Flares::default();
    for (index, light) in lights.lights.iter().enumerate() {
        let Some(flare) = &lights.tags[light.tag as usize].lens_flare else { continue };
        let Some(tag) = table.get(p, &flare.path, &mut out.warnings) else { continue };
        out.sources.push(FlareSource {
            owner: FlareOwner::Light(index as u32),
            tag,
            position: light.position,
            forward: light.forward,
            tint: lights.color(light, time),
            scale: 1.0,
        });
    }
    for (object_index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(object_index) else { continue };
        for (attachment_index, attachment) in definition.attachments.iter().enumerate() {
            if !is_flare(&attachment.kind) {
                continue;
            }
            let Some(at) = objects.marker_frame(object_index, &attachment.marker) else { continue };
            let Some(tag) = table.get(p, &attachment.kind.path, &mut out.warnings) else { continue };
            out.sources.push(FlareSource {
                owner: FlareOwner::Object { object: object_index as u32, attachment: attachment_index as u32 },
                tag,
                position: [at[9], at[10], at[11]],
                forward: normalize3([at[0], at[1], at[2]]),
                tint: attachment.change_color.and_then(|c| object.change_colors.get(c).copied()).unwrap_or([1.0; 3]),
                scale: 1.0,
            });
        }
    }
    for (sky_index, sky) in level.scenario.skies.iter().enumerate() {
        let Some(r) = &sky.sky else { continue };
        let Some((definition, model)) = halo3_object_definition(p, r, &mut out.warnings) else { continue };
        let variant = definition.variants.iter().find(|v| v.name == definition.default_variant);
        let regions = model.as_ref().map(|m| m.region_mask(variant)).unwrap_or_default();
        for (attachment_index, attachment) in definition.attachments.iter().enumerate() {
            if !is_flare(&attachment.kind) {
                continue;
            }
            let at = match &model {
                Some(m) => m.marker(&attachment.marker, &regions),
                None => attachment.marker.is_empty().then_some(IDENTITY_TRANSFORM),
            };
            let Some(at) = at.map(|local| compose(&IDENTITY_TRANSFORM, &local)) else { continue };
            let Some(tag) = table.get(p, &attachment.kind.path, &mut out.warnings) else { continue };
            out.sources.push(FlareSource {
                owner: FlareOwner::Sky { sky: sky_index as u32, attachment: attachment_index as u32 },
                tag,
                position: [at[9], at[10], at[11]],
                forward: normalize3([at[0], at[1], at[2]]),
                tint: [1.0; 3],
                scale: 1.0,
            });
        }
    }
    out.tags = table.tags;
    out
}

/// One flare's occlusion patch on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlareProbe {
    /// The source's index in [`Halo3Flares::sources`].
    pub source: u32,
    /// The patch centre, pixels from the target's top-left corner.
    pub center: [f32; 2],
    /// Half its width and height, pixels.
    pub half: [f32; 2],
    /// The patch's depth as the depth buffer holds it (reversed: 1 near).
    pub depth: f32,
}

/// Where world point `p` lands in `view`'s target: pixels from the top-left
/// and buffer depth, or none behind the eye. The renderer's shaders keep
/// OpenGL's clip space and append `y = −y` (B-2), so row = (ndc y + 1) / 2 ×
/// height; depth is `z / w` (direct) or `(z / w + 1) / 2` (the GL form).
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

/// The patch of every flare that tests occlusion and is in front of the eye
/// (`lens_flare_render_occlusion`): its centre pushed `occlusion offset
/// distance` along its direction, its radius the drawn one (× distance
/// where the reflection asks) × the inner share, as a square on screen.
pub fn flare_probes(flares: &Halo3Flares, view: &View) -> Vec<FlareProbe> {
    let mut out = Vec::new();
    for (index, source) in flares.sources.iter().enumerate().take(MAX_FLARES) {
        let tag = &flares.tags[source.tag as usize];
        if !tag.tests_occlusion {
            continue;
        }
        let to_eye: [f32; 3] = std::array::from_fn(|i| view.position[i] - source.position[i]);
        let offset = match tag.offset_direction {
            FlareOffset::TowardViewer => normalize3(to_eye),
            FlareOffset::MarkerForward => source.forward,
            FlareOffset::None => [0.0; 3],
        };
        let center: [f32; 3] = std::array::from_fn(|i| source.position[i] + offset[i] * tag.occlusion_offset);
        let distance = dot3(view.forward, std::array::from_fn(|i| center[i] - view.position[i]));
        if distance <= 0.0 {
            continue;
        }
        let mut radius = tag.radius_at(source.scale);
        if tag.radius_by_distance {
            radius *= distance;
        }
        radius *= tag.inner_share;
        let Some((pixel, depth)) = project(view, center) else { continue };
        let half = (view.sphere_pixels(&BoundingSphere { center, radius }) * 0.5).max(0.5);
        out.push(FlareProbe { source: index as u32, center: pixel, half: [half; 2], depth });
    }
    out
}

/// What `lens_flares_render` makes of a resolved fraction: 0 at or under
/// 0.05 when tested, else through the falloff transition; a flare that does
/// not test is whole.
pub fn flare_visibility(tag: &Halo3FlareTag, fraction: Option<f32>) -> f32 {
    if !tag.tests_occlusion {
        return transition_function_evaluate(tag.falloff, 1.0);
    }
    let fraction = fraction.unwrap_or(0.0);
    if fraction <= MINIMUM_VISIBLE {
        return 0.0;
    }
    transition_function_evaluate(tag.falloff, fraction)
}

const RESOLVE_WGSL: &str = r"
struct Params { header: vec4<u32>, flares: array<vec4<f32>, 512> }
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// N x N texel taps spread over the patch; a tap off the screen is not
// counted, as a drawn patch's off-screen pixels are not. Reversed depth: a
// tap passes when the patch is at least as near as the scene.
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let index = u32(at.x);
    if (index >= params.header.y) { return vec4<f32>(0.0, 0.0, 0.0, 0.0); }
    let rect = params.flares[index * 2u];
    let depth = params.flares[index * 2u + 1u].x;
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let n = params.header.x;
    var passed = 0u;
    var total = 0u;
    for (var y = 0u; y < n; y++) {
        for (var x = 0u; x < n; x++) {
            let t = (vec2<f32>(f32(x), f32(y)) + 0.5) / f32(n) * 2.0 - 1.0;
            let texel = vec2<i32>(floor(rect.xy + t * rect.zw));
            if (all(texel >= vec2<i32>(0)) && all(texel < dims)) {
                total++;
                if (depth >= textureLoad(scene_depth, texel, 0)) { passed++; }
            }
        }
    }
    var fraction = 0.0;
    if (total > 0u) { fraction = f32(passed) / f32(total); }
    return vec4<f32>(fraction, f32(total) / f32(n * n), f32(passed), 1.0);
}
";

/// The occlusion resolve: a pipeline and its target.
pub struct FlareResolve {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    /// `MAX_FLARES` × 1, [`RESOLVE_FORMAT`].
    pub target: GpuTexture,
}

/// Bytes of the resolve's uniform block: a header and two vectors a flare.
const PARAMS_BYTES: u64 = 16 + (MAX_FLARES as u64) * 32;

impl FlareResolve {
    pub fn new(gpu: &Gpu) -> Result<Self, String> {
        with_error_scope(gpu, || {
            let device = &gpu.device;
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("flare occlusion resolve"),
                source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(RESOLVE_WGSL)),
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flare occlusion resolve"),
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
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flare occlusion resolve"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flare occlusion resolve"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: RESOLVE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            });
            let params = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("flare occlusion resolve"),
                size: PARAMS_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let size = wgpu::Extent3d { width: MAX_FLARES as u32, height: 1, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("flare occlusion"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: RESOLVE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let target = GpuTexture { texture, view, format: RESOLVE_FORMAT, size: [MAX_FLARES as u32, 1, 1], mips: 1 };
            Self { pipeline, layout, params, target }
        })
        .map_err(|error| error.to_string())
    }

    /// A view of `depth`'s depth aspect, as the resolve binds it.
    pub fn depth_view(depth: &wgpu::Texture) -> wgpu::TextureView {
        depth.create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() })
    }

    /// Record the resolve of `probes` (at most [`MAX_FLARES`]) against
    /// `depth` into [`Self::target`]: texel `i` is probe `i`'s (fraction,
    /// share of taps on screen, passed taps, 1). Run it after the opaque
    /// depth is final; the flares' own pass then `textureLoad`s its texel
    /// in the same frame.
    pub fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, probes: &[FlareProbe]) {
        let count = probes.len().min(MAX_FLARES);
        let mut words: Vec<u32> = vec![0; (PARAMS_BYTES / 4) as usize];
        words[0] = RESOLVE_TAPS;
        words[1] = count as u32;
        for (i, probe) in probes.iter().take(count).enumerate() {
            let at = 4 + i * 8;
            for (k, v) in [probe.center[0], probe.center[1], probe.half[0], probe.half[1], probe.depth].into_iter().enumerate() {
                words[at + k] = v.to_bits();
            }
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 0, &bytes);
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flare occlusion resolve"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth) },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("flare occlusion resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_viewport(0.0, 0.0, count as f32, 1.0, 0.0, 1.0);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::readback::read_back;
    use crate::app::model_preview::next::harness::device::gpu_for;
    use blam_tags::math::RealPoint3d;

    fn tag() -> Halo3FlareTag {
        Halo3FlareTag {
            path: "f".into(),
            tests_occlusion: true,
            first_person_only: false,
            falloff: 0,
            occlusion_offset: 0.0,
            offset_direction: FlareOffset::TowardViewer,
            inner_share: 1.0,
            radius: [1.0, 1.0],
            radius_by_distance: false,
        }
    }

    #[test]
    fn a_flare_projects_where_the_view_puts_it() {
        let camera = FreeCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let view = camera.view([200, 100]);
        let (pixel, depth) = project(&view, [10.0, 0.0, 0.0]).expect("in front");
        assert!((pixel[0] - 100.0).abs() < 1e-3 && (pixel[1] - 50.0).abs() < 1e-3, "{pixel:?}");
        assert!((0.0..1.0).contains(&depth));
        let (nearer, near_depth) = project(&view, [5.0, 0.0, 0.0]).unwrap();
        assert!(near_depth > depth, "reversed: nearer is deeper in the buffer");
        assert_eq!(nearer, pixel);
        assert!(project(&view, [-10.0, 0.0, 0.0]).is_none(), "behind the eye");
        let flares = Halo3Flares {
            tags: vec![tag(), Halo3FlareTag { inner_share: 0.25, ..tag() }, Halo3FlareTag { tests_occlusion: false, ..tag() }],
            sources: (0..3)
                .map(|t| FlareSource { owner: FlareOwner::Light(t), tag: t, position: [10.0, 0.0, 0.0], forward: [1.0, 0.0, 0.0], tint: [1.0; 3], scale: 1.0 })
                .collect(),
            warnings: Vec::new(),
        };
        let probes = flare_probes(&flares, &view);
        assert_eq!(probes.len(), 2, "a flare with no occlusion test has no patch");
        assert!((probes[0].half[0] - 4.0 * probes[1].half[0]).abs() < 1e-3, "the inner share shrinks the patch");
        assert_eq!(flare_visibility(&flares.tags[2], None), 1.0);
        assert_eq!(flare_visibility(&flares.tags[0], Some(0.05)), 0.0, "0.05 or less is not drawn");
        assert!((flare_visibility(&flares.tags[0], Some(0.5)) - 0.5).abs() < 1e-6, "linear falloff");
    }

    const OCCLUDER_WGSL: &str = r"
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.5, 1.0);
}
";

    /// The resolve measures what share of each patch the scene hides: an
    /// occluder at depth 0.5 over the left half of a 256² target; patches
    /// behind it (depth 0.25) read 0 over it, 1 clear of it, 0.5 straddling
    /// its edge; a patch in front of it (0.75) reads 1; a patch half off the
    /// screen counts only its on-screen taps.
    #[test]
    fn the_resolve_counts_the_hidden_share_of_each_patch() {
        let Some(gpu) = gpu_for("the_resolve_counts_the_hidden_share_of_each_patch") else { return };
        let size = 256u32;
        let format = wgpu::TextureFormat::Depth32Float;
        let depth = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("flare test depth"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("occluder"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(OCCLUDER_WGSL)),
        });
        let occluder = gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
        let resolve = FlareResolve::new(gpu).expect("the resolve pipeline builds");
        let depth_view = FlareResolve::depth_view(&depth);
        let probe = |x: f32, y: f32, d: f32| FlareProbe { source: 0, center: [x, y], half: [8.0, 8.0], depth: d };
        let probes = [
            probe(64.0, 128.0, 0.25),  // behind the occluder: hidden
            probe(192.0, 128.0, 0.25), // clear of it
            probe(128.0, 128.0, 0.25), // across its edge
            probe(64.0, 128.0, 0.75),  // in front of it
            probe(250.0, 128.0, 0.25), // half off the screen, clear
        ];
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare test") });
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
        resolve.encode(gpu, &mut encoder, &depth_view, &probes);
        gpu.queue.submit([encoder.finish()]);
        let bytes = read_back(gpu, &resolve.target.texture, wgpu::TextureAspect::All, 0, 0);
        let texel = |i: usize| -> [f32; 4] { std::array::from_fn(|k| f32::from_le_bytes(bytes[(i * 4 + k) * 4..(i * 4 + k) * 4 + 4].try_into().unwrap())) };
        let fractions: Vec<f32> = (0..probes.len()).map(|i| texel(i)[0]).collect();
        println!("flare fractions {fractions:?}, off-screen share {}", texel(4)[1]);
        assert_eq!(fractions[0], 0.0, "hidden");
        assert_eq!(fractions[1], 1.0, "clear");
        assert_eq!(fractions[2], 0.5, "half across the edge");
        assert_eq!(fractions[3], 1.0, "in front of the occluder");
        assert_eq!(fractions[4], 1.0, "only on-screen taps count");
        assert!((texel(4)[1] - 0.875).abs() < 1e-6, "14 of 16 columns are on screen: {}", texel(4)[1]);
        assert_eq!(texel(5), [0.0; 4], "texels past the count stay clear");
    }
}
