//! Halo 4's lens flares on the wgpu object frame (OF-H4): the GL preview's
//! `H4Game::draw_flares` (`lens_flares_render`, X360 0x82A708D0, MCC
//! 0x1408D1030; `h4::flares::pass`), each flare's occlusion patch counted
//! against the frame's depth by FL-CORE's resolve
//! (`effects::flare_resolve`), then its reflections added into the light
//! through explicit shader 46's `screen` pass (`lens_flare_render_internal`,
//! X360 0x83AE8330, MCC 0x1408CF390).
//!
//! - **The patch** (`lens_flare_render_occlusion`, X360 0x83AE82E0): the GL
//!   preview's own (`H4FlareAt::occlusion_patch`), its four world corners
//!   projected each on its own (`FlarePatch::from_world`), counted by
//!   [`FlareResolvePass`] between the stage before the flares and theirs.
//!   A flare that tests nothing (`no occlusion test`) is wholly visible; one
//!   whose patch the CPU cannot make (its scale off, behind the eye) has no
//!   visibility and draws nothing, as in GL (`visibility(None)` = 0).
//! - **The visibility** (`lens_flares_render`), on the GPU from the count:
//!   `passed / max(expected, 10)`, a count under 10 (but above 0) taken as 10
//!   (`H4FlareAt::visibility`); at most 0.05 draws nothing.
//! - **Each reflection** (`lens_flare_render_internal`): its draw is the GL
//!   preview's at opacity 1 (`H4FlareAt::reflection_draws`), and the GPU
//!   applies what the opacity changes: the opacity is the falloff transition
//!   (`transition_function_evaluate`, its 1024-entry row in a storage
//!   buffer) applied once per reflection up to this one (each eases the
//!   last's), or once from the visibility (`no reflection opacity
//!   feedback`); at most 1e-4 draws nothing; the brightness
//!   (`modulationFactor.z`) goes by it, and with `radius scaled by occlusion
//!   factor` the size by `saturate(opacity / 2 + 1/2)`. Nothing else in the
//!   draw reads the opacity (`LensFlareEvaluateParameters`: brightness
//!   multiplies, the radius scales; the CPU's tests on both keep their sign).
//! - **The pass** is explicit 46's `DefaultVS` / `DefaultPS`, ported from
//!   the kit's source (`lens_flare.material_shader`; a WGSL stage, since
//!   the opacity must reach both stages from the count): the quad turned by
//!   the rotation, scaled by `flareScale`, pulled toward its origin within
//!   the offset bounds, mirrored through the flare for `mirror across
//!   flare` (GL's second draw), at `w` 1; the map's green to the
//!   `modulationFactor.y`, times `.x`, over the tinted map, by `tintColor.a ×
//!   ps_alt_exposure.g` (`ps_view_self_illum_exposure`, the `#define` the
//!   source makes) `× ps_scale.r` (1, `c_surface::get_alpha_multiplier`) `×
//!   modulationFactor.z`. Added (`ONE, ONE`), colour without alpha, no depth
//!   test, clamped bilinear maps (`rasterizer_draw_screen_facing_lens_flare`).
//!   Positions are GL's clip with y turned, as `patch_stage` turns every
//!   translated stage's.
//! - **Order**: after the transparents, the shield and the particles, before
//!   the bloom (`c_player_view::render`, `late_sprites`).
//!
//! Each reflection is its own material and quad pair (one map each), so a
//! flare's reflections are fixed at attach; the frame's draw of each is
//! baked into its block (none: the quad is placed off screen).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_tags::tag_function::transition_function_evaluate;

use crate::app::model_preview::common::camera::{ModelGpuCamera, clip_position};
use blam_sim::models::model_features::paths;
use blam_sim::render::render_view::camera_view_frame;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::render_methods::render_method_types::{Gen3Texture, Gen3Value};
#[cfg(test)]
use blam_sim::effects::lens_flares_halo4::H4FlareDraw;
use blam_sim::effects::lens_flares_halo4::{H4FlareView, H4OcclusionRule, H4ReflectionDraw};
use crate::app::model_preview::h4::lighting::h4_frame_values;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::rasterizer_occlusion_queries::FlarePatch;
use blam_render::rasterizer::rasterizer_occlusion_queries::FlareResolvePass;
use blam_render::rasterizer::rasterizer_occlusion_queries::MAX_FLARES;
use blam_render::rasterizer::rasterizer_occlusion_queries::flare_counts_wgsl;
use blam_render::effects::particle_emitter::particle_layout;
use blam_render::render_methods::render_method_submit::gen3_texture;
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CompareKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use crate::app::model_preview::next::host::object_view::FramePass;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::interface::{
    Attribute, SamplerBinding, StorageBinding, TextureBinding, TextureKind as InterfaceTextureKind, UniformBlock, ValueType, WgpuInterface, sampler_binding,
    texture_binding,
};
use blam_tags::render_method::{BitmapAddressMode, BitmapFilterMode};

/// The flares' entry, drawn by [`flare_stage`].
pub const FLARE_ENTRY: EntryName = EntryName("halo4_object_flare");

/// The flares' stage's name.
pub const FLARE_STAGE: &str = "halo4 object flares";

/// `lens_flares_render`'s least visible share that draws (`MINIMUM_VISIBLE`).
pub const MINIMUM_VISIBLE: f32 = 0.05;

/// The fewest samples `lens_flares_render` counts a patch as (`FEWEST_SAMPLES`).
pub const FEWEST_SAMPLES: f32 = 10.0;

/// The opacity at or under which a reflection draws nothing (`SMALLEST`).
pub const SMALLEST: f32 = 1e-4;

/// Entries of a transition function's row (`transition_function_evaluate`'s
/// LUT).
pub const TRANSITION_ENTRIES: usize = 1024;

/// The block: nine rows (module doc; [`FlareBlock`]).
const BLOCK_BYTES: usize = 9 * 16;

/// Vertices of a reflection's mesh: its quad, then the quad mirrored.
const QUAD_VERTICES: u32 = 12;

/// The map's sampler (`rasterizer_draw_screen_facing_lens_flare`: clamped,
/// bilinear; `gen3_apply_sampler`'s `LINEAR_MIPMAP_NEAREST`).
const FLARE_SAMPLER: blam_sim::bitmaps::bitmap_images::Sampler =
    blam_sim::bitmaps::bitmap_images::Sampler { address: [BitmapAddressMode::Clamp; 2], filter: BitmapFilterMode::Bilinear, mips: [None; 2] };

/// One reflection's block for a frame, as explicit 46 and the resolve read
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FlareBlock {
    pub center_rotation: [f32; 4],
    pub scale: [f32; 4],
    pub origin_bounds: [f32; 4],
    pub axes: [f32; 4],
    pub modulation: [f32; 4],
    pub tint: [f32; 4],
    /// Flip u, flip v, mirror (0 or 1), radius by occlusion (0 or 1).
    pub flags: [f32; 4],
    /// The result texel (−1: no test, wholly visible), the expected count,
    /// the transition's steps, the falloff function.
    pub occlusion: [f32; 4],
    /// `ps_alt_exposure.g`, `ps_scale.r`, whether it draws (0 or 1), 0.
    pub misc: [f32; 4],
}

impl FlareBlock {
    /// The block's bytes, row by row.
    pub fn bytes(&self) -> Vec<u8> {
        let rows = [self.center_rotation, self.scale, self.origin_bounds, self.axes, self.modulation, self.tint, self.flags, self.occlusion, self.misc];
        rows.iter().flatten().flat_map(|value| value.to_le_bytes()).collect()
    }
}

/// Where a flare's visibility comes from this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlareOcclusion {
    /// `no occlusion test`: 1.
    Untested,
    /// The resolve's texel and the patch's expected count.
    Counted { texel: u32, expected: f32 },
}

/// `transition_function_evaluate`'s row for `function`, as the GPU reads
/// it: entry `k` the function at `k / 1023`.
pub fn transition_row(function: u8) -> Vec<f32> {
    (0..TRANSITION_ENTRIES).map(|k| transition_function_evaluate(function, k as f32 / (TRANSITION_ENTRIES - 1) as f32)).collect()
}

#[cfg(test)]
/// The GPU's `transition_evaluate` on the CPU (the WGSL's twin): the
/// engine's indexing (`(int)(x · 1023 + 0.4)`) and lerp over `row`.
pub fn transition_from_row(row: &[f32], function: u8, value: f32) -> f32 {
    let x = value.clamp(0.0, 1.0);
    if function == 0 {
        return x;
    }
    let last = TRANSITION_ENTRIES - 1;
    let scaled = x * last as f32;
    let fraction = scaled - scaled.floor();
    let index = (scaled + 0.4) as usize;
    let result = if index >= last { row[last] } else { row[index] * (1.0 - fraction) + row[index + 1] * fraction };
    result.clamp(0.0, 1.0)
}

/// How many times the transition runs for reflection `reflection`: once per
/// reflection up to it, each easing the last's opacity; once from the
/// visibility without that feedback.
pub fn transition_steps(rule: H4OcclusionRule, reflection: usize) -> u32 {
    if rule.feedback { reflection as u32 + 1 } else { 1 }
}

#[cfg(test)]
/// `lens_flares_render`'s visibility from the samples that passed
/// (`H4FlareAt::visibility`).
pub fn counted_visibility(passed: f32, expected: f32) -> f32 {
    let passed = if passed > 0.0 && passed < FEWEST_SAMPLES { FEWEST_SAMPLES } else { passed };
    passed / expected.max(FEWEST_SAMPLES)
}

#[cfg(test)]
/// The CPU twin of the GPU's occlusion: `draws` at `visibility`, as the GL
/// preview's `H4FlareAt::draws` makes them (the kit test proves the two
/// agree).
pub fn occluded(draws: &[H4ReflectionDraw], rule: H4OcclusionRule, visibility: f32) -> Vec<H4FlareDraw> {
    if visibility <= MINIMUM_VISIBLE {
        return Vec::new();
    }
    draws
        .iter()
        .filter_map(|draw| {
            let mut opacity = visibility;
            for _ in 0..transition_steps(rule, draw.reflection) {
                opacity = transition_function_evaluate(rule.falloff_function, opacity);
            }
            if opacity <= SMALLEST {
                return None;
            }
            let mut made = draw.draw.clone();
            made.modulation[2] *= opacity;
            if draw.radius_by_occlusion {
                let factor = (opacity * 0.5 + 0.5).clamp(0.0, 1.0);
                made.scale[0] *= factor;
                made.scale[1] *= factor;
            }
            Some(made)
        })
        .collect()
}

/// The camera as the flares read it (the GL preview's `project`): a point's
/// normalized device position and the projection's scale there, or none
/// behind the eye.
fn project(camera: &ModelGpuCamera, eye: [f32; 3], forward: [f32; 3], point: [f32; 3]) -> Option<([f32; 2], [f32; 2])> {
    let clip = clip_position(camera, point);
    let depth: f32 = (0..3).map(|axis| (point[axis] - eye[axis]) * forward[axis]).sum();
    if clip[3] <= 1e-6 || depth <= 1e-6 {
        return None;
    }
    let focal = [0, 1].map(|axis| camera.scale * camera.clip_scale[axis] * depth / clip[3]);
    Some(([clip[0] / clip[3], clip[1] / clip[3]], focal))
}

/// Explicit 46's `screen` pass with the occlusion (module doc), its map at
/// texture 0, the resolve's results at texture 1 (read by `textureLoad`),
/// the transition row in storage buffer 0.
pub fn flare_source() -> String {
    format!(
        r"
struct FlareBlock {{
    center_rotation: vec4<f32>,
    scale: vec4<f32>,
    origin_bounds: vec4<f32>,
    axes: vec4<f32>,
    modulation: vec4<f32>,
    tint: vec4<f32>,
    flags: vec4<f32>,
    occlusion: vec4<f32>,
    misc: vec4<f32>,
}}
@group(0) @binding(0) var<uniform> block: FlareBlock;
@group(1) @binding({image}) var flare_image: texture_2d<f32>;
@group(1) @binding({image_sampler}) var flare_sampler: sampler;
@group(1) @binding({results}) var flare_results: texture_2d<f32>;
@group(1) @binding({results_sampler}) var results_sampler: sampler;
@group(2) @binding(0) var<storage, read> transition: array<f32>;
{counts}
// `transition_function_evaluate` over the falloff's row.
fn transition_evaluate(kind: f32, value: f32) -> f32 {{
    let x = clamp(value, 0.0, 1.0);
    if (kind < 0.5) {{
        return x;
    }}
    let scaled = x * 1023.0;
    let fraction = scaled - floor(scaled);
    let index = i32(scaled + 0.4);
    var result = transition[1023];
    if (index < 1023) {{
        result = transition[index] * (1.0 - fraction) + transition[index + 1] * fraction;
    }}
    return clamp(result, 0.0, 1.0);
}}

// `lens_flares_render`'s visibility.
fn visibility() -> f32 {{
    if (block.occlusion.x < 0.0) {{
        return 1.0;
    }}
    var passed = flare_counts(u32(block.occlusion.x)).x;
    if (passed > 0.0 && passed < {fewest}) {{
        passed = {fewest};
    }}
    return passed / max(block.occlusion.y, {fewest});
}}

struct FlareOut {{
    @builtin(position) position: vec4<f32>,
    @location(0) texcoord: vec2<f32>,
    @location(1) @interpolate(flat) brightness: f32,
}}

@vertex
fn vs_h4_object_flare(@builtin(vertex_index) vid: u32) -> FlareOut {{
    var out: FlareOut;
    out.position = vec4<f32>(-2.0, -2.0, 0.0, 1.0);
    out.texcoord = vec2<f32>(0.0);
    out.brightness = 0.0;
    let mirrored = vid >= 6u;
    if (block.misc.z < 0.5 || (mirrored && block.flags.z < 0.5)) {{
        return out;
    }}
    let seen = visibility();
    if (seen <= {minimum}) {{
        return out;
    }}
    var opacity = seen;
    let steps = i32(block.occlusion.z);
    for (var at = 0; at < steps; at = at + 1) {{
        opacity = transition_evaluate(block.occlusion.w, opacity);
    }}
    if (opacity <= {smallest}) {{
        return out;
    }}
    var size = block.scale.xy;
    if (block.flags.w > 0.5) {{
        size = size * clamp(opacity * 0.5 + 0.5, 0.0, 1.0);
    }}
    // The strip's corners (-1,-1) (1,-1) (-1,1) (1,1) as two triangles.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0),
        vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    );
    let corner = corners[vid % 6u];
    // `DefaultVS`.
    let sine = sin(block.center_rotation.z);
    let cosine = cos(block.center_rotation.z);
    let scaled = corner * size;
    var place = vec2<f32>(dot(vec2<f32>(cosine, sine), scaled), dot(vec2<f32>(-sine, cosine), scaled));
    place = place * block.scale.zw;
    place = place.x * block.axes.xy + place.y * block.axes.zw;
    var center = block.center_rotation.xy;
    let origin = block.origin_bounds.xy;
    if (block.origin_bounds.z > 0.0 || block.origin_bounds.w > 0.0) {{
        var from_flare = center - origin;
        let span = length(from_flare);
        from_flare = from_flare * (clamp(span, block.origin_bounds.z, block.origin_bounds.w) / span);
        center = origin + from_flare;
    }}
    place = place + center;
    if (mirrored) {{
        place = place + 2.0 * (origin - place);
    }}
    // GL's clip, y turned as every translated stage's is.
    out.position = vec4<f32>(place.x, -place.y, 0.0, 1.0);
    let u = (corner.x + 1.0) * 0.5;
    let v = (1.0 - corner.y) * 0.5;
    out.texcoord = vec2<f32>(abs(u - block.flags.x), abs(v - block.flags.y));
    out.brightness = block.tint.a * block.misc.x * block.misc.y * block.modulation.z * opacity;
    return out;
}}

@fragment
fn fs_h4_object_flare(input: FlareOut) -> @location(0) vec4<f32> {{
    // `DefaultPS`.
    let color = textureSample(flare_image, flare_sampler, input.texcoord);
    let nth = pow(color.g, block.modulation.y);
    let lit = vec4<f32>(nth) * block.modulation.x + color * block.tint;
    return lit * input.brightness;
}}
",
        image = texture_binding(0),
        image_sampler = sampler_binding(0),
        results = texture_binding(1),
        results_sampler = sampler_binding(1),
        counts = flare_counts_wgsl("flare_results"),
        fewest = literal(FEWEST_SAMPLES),
        minimum = literal(MINIMUM_VISIBLE),
        smallest = literal(SMALLEST),
    )
}

/// `value` as a WGSL float literal.
fn literal(value: f32) -> String {
    format!("{value:?}")
}

/// The pass's two stages.
pub fn flare_stages() -> (ShaderStage, ShaderStage) {
    let source: Arc<str> = Arc::from(flare_source());
    (
        ShaderStage { label: "halo4 object flare vertex", source: StageSource::Wgsl(Arc::clone(&source)), entry: "vs_h4_object_flare".to_owned() },
        ShaderStage { label: "halo4 object flare fragment", source: StageSource::Wgsl(source), entry: "fs_h4_object_flare".to_owned() },
    )
}

/// The pass's interface: the block, the map and the results each with a
/// sampler, the transition row, the placeholder corner.
pub fn flare_interface() -> WgpuInterface {
    WgpuInterface {
        block: Some(UniformBlock { size: BLOCK_BYTES as u32, members: Vec::new() }),
        textures: vec![
            TextureBinding { name: "flare_image".to_owned(), kind: InterfaceTextureKind::D2, binding: texture_binding(0), sampler_slot: 0 },
            TextureBinding { name: "flare_results".to_owned(), kind: InterfaceTextureKind::D2, binding: texture_binding(1), sampler_slot: 1 },
        ],
        samplers: vec![SamplerBinding { slot: 0, binding: sampler_binding(0) }, SamplerBinding { slot: 1, binding: sampler_binding(1) }],
        buffers: vec![StorageBinding { name: "transition".to_owned(), binding: 0 }],
        attributes: vec![Attribute { semantic: "POSITION0".to_owned(), location: 0, ty: ValueType::Float }],
        varyings: Vec::new(),
    }
}

/// `set_alpha_blend_mode(1)`: added; colour without alpha
/// (`color_mask(true, true, true, false)`); no depth test or write; both
/// faces.
pub fn flare_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let mut state = PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })));
    state.depth_write = false;
    state.depth_compare = CompareKey::new(wgpu::CompareFunction::Always);
    state.cull = CullKey::NONE;
    state.write_mask = [wgpu::ColorWrites::COLOR.bits() as u8; 4];
    state
}

/// The flares' stage: into the light, the depth attached read only (nothing
/// tests it), every flare part.
pub fn flare_stage() -> StageDesc {
    StageDesc {
        name: FLARE_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::FLARE, pass: PassFilter::All },
        entry: FLARE_ENTRY,
        order: DrawOrder::StateSorted,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// Where the flares' stage goes in an object frame's `stages`: after the
/// last of the fringe, the shield and the particles (`late_sprites` runs
/// after the sprites, before the bloom).
pub fn flare_stage_place(stages: &[StageDesc]) -> usize {
    stages.iter().rposition(|stage| matches!(stage.name, "fringe" | "halo4 shield" | "particles")).map_or(stages.len(), |at| at + 1)
}

/// `desc` with the flares: the result target appended (it must land at
/// `result`, the index the materials were made for), the stage at
/// [`flare_stage_place`]. The stage's index: the resolve goes before it.
pub fn add_flares(desc: &mut FrameDesc, result: TargetRef) -> usize {
    debug_assert_eq!(TargetRef::Frame(desc.targets.len() as u32), result, "the flares' result target lands where their materials read it");
    desc.targets.push(blam_render::rasterizer::rasterizer_occlusion_queries::result_target());
    let at = flare_stage_place(&desc.stages);
    desc.stages.insert(at, flare_stage());
    at
}

/// What one reflection's material shares with its flare's others.
struct FlarePass {
    vertex: ShaderStage,
    fragment: ShaderStage,
    pass: PassRef,
}

/// One reflection of one flare (module doc).
pub struct H4FlareMaterial {
    /// `preview.h4.flares[flare]`.
    pub flare: usize,
    /// Its place among the flare's reflections.
    pub reflection: usize,
    shared: Arc<FlarePass>,
    textures: Vec<MaterialTexture>,
    transition: StorageData,
    block: Mutex<FlareBlock>,
}

impl H4FlareMaterial {
    /// Whether its last bake draws.
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn draws(&self) -> bool {
        self.block.lock().unwrap_or_else(PoisonError::into_inner).misc[2] > 0.5
    }

    /// Its last bake's block.
    pub fn block(&self) -> FlareBlock {
        *self.block.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, block: FlareBlock) {
        *self.block.lock().unwrap_or_else(PoisonError::into_inner) = block;
    }
}

impl MaterialPasses for H4FlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == FLARE_ENTRY).then(|| self.shared.pass.clone())
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if entry == FLARE_ENTRY { self.textures.clone() } else { Vec::new() }
    }

    /// Never: each draw's block holds its own reflection.
    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        let _ = draw;
        (entry == FLARE_ENTRY).then(|| self.block().bytes())
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = draw;
        if entry == FLARE_ENTRY { vec![self.transition.clone()] } else { Vec::new() }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.shared.vertex, &self.shared.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A flare's map `image` as the GL preview uploads it (`h4_flare_images`:
/// `upload_image_linear` with its stored levels and the flare sampler).
fn flare_map(frame: &ModelGpuFrame, flare: usize, image: usize) -> Option<MaterialTexture> {
    let (picture, texels, mips) = frame.preview.h4.flares.get(flare)?.flare.images.get(image)?.clone();
    let texture = Gen3Texture::sampled("flare_image", picture, texels, mips, Some(FLARE_SAMPLER));
    let (key, source, sampler) = gen3_texture(&texture, None);
    Some(MaterialTexture { key, sampler, source })
}

/// The object's flares in its scene (module doc).
pub struct H4ObjectFlares {
    pub materials: Vec<Arc<H4FlareMaterial>>,
    /// Each material's scene instance.
    instances: Vec<u32>,
    resolve: Arc<FlareResolvePass>,
    /// The frame target the resolve writes and the reflections read.
    result: TargetRef,
    pub notes: Vec<String>,
}

impl H4ObjectFlares {
    /// Every reflection of every flare of `frame` with a map, added to
    /// `scene` (tagged `FLARE`), reading the resolve's results from frame
    /// target `result` (where [`add_flares`] puts it). `None` (said in
    /// `notes`) with none.
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene, result: TargetRef, notes: &mut Vec<String>) -> Option<Self> {
        let mut flares = Self { materials: Vec::new(), instances: Vec::new(), resolve: Arc::new(FlareResolvePass::new(result, TargetRef::Depth)), result, notes: Vec::new() };
        let (vertex, fragment) = flare_stages();
        let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: particle_layout().id(), interface: Some(Arc::new(flare_interface())), state: flare_state() };
        let shared = Arc::new(FlarePass { vertex, fragment, pass });
        let results = MaterialTexture::frame(result, SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Point, anisotropy: 1, border: None, lod: [None; 2] });
        let mut rows: HashMap<u8, StorageData> = HashMap::new();
        let mut missing = 0;
        for (index, at) in frame.preview.h4.flares.iter().enumerate() {
            let rule = at.occlusion_rule();
            let transition = rows
                .entry(rule.falloff_function)
                .or_insert_with(|| StorageData::new(Arc::from(transition_row(rule.falloff_function).iter().flat_map(|value| value.to_le_bytes()).collect::<Vec<u8>>())))
                .clone();
            for reflection in 0..at.reflection_count() {
                let Some(map) = at.reflection_image(reflection).and_then(|image| flare_map(frame, index, image)) else {
                    missing += 1;
                    continue;
                };
                let made = Arc::new(H4FlareMaterial {
                    flare: index,
                    reflection,
                    shared: Arc::clone(&shared),
                    textures: vec![map, results.clone()],
                    transition: transition.clone(),
                    block: Mutex::new(FlareBlock::default()),
                });
                scene.materials.push(MaterialEntry { passes: made.clone() });
                let material = MaterialId(scene.materials.len() as u32 - 1);
                let list: Vec<u32> = (0..QUAD_VERTICES).collect();
                let mesh = MeshDesc {
                    layout: particle_layout(),
                    vertices: Arc::from(vec![0u8; QUAD_VERTICES as usize * 4]),
                    parts: vec![MeshPart { index_start: 0, index_count: QUAD_VERTICES, material, kind: PartKind::Transparent, sort: Some(SortPoint { position: [0.0; 3], farther: 0.0, plane: None }) }],
                    indices: Arc::from(list),
                    streams: Vec::new(),
                    bounds: Aabb { min: [-1.0e4; 3], max: [1.0e4; 3] },
                };
                scene.meshes.push(MeshEntry { desc: mesh });
                scene.instances.push(Instance {
                    mesh: MeshId(scene.meshes.len() as u32 - 1),
                    transform: IDENTITY_TRANSFORM,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: None,
                    tags: DrawableTags::FLARE,
                    pick: PickId::NONE,
                });
                flares.instances.push(scene.instances.len() as u32 - 1);
                flares.materials.push(made);
            }
        }
        if missing > 0 {
            flares.notes.push(format!("{missing} flare reflections have no map and are not drawn"));
        }
        flares.notes.push(format!("flares: {} flares, {} reflections", frame.preview.h4.flares.len(), flares.materials.len()));
        notes.extend(flares.notes.iter().cloned());
        if flares.materials.is_empty() {
            notes.push("no flare reflection draws".to_owned());
            return None;
        }
        Some(flares)
    }

    /// The frame target the resolve writes ([`add_flares`] puts it there).
    pub fn result(&self) -> TargetRef {
        self.result
    }

    /// The resolve to encode before the flares' stage (`ObjectDraw::frame_passes`).
    pub(in crate::app::model_preview) fn resolve_pass(&self) -> Arc<dyn FramePass> {
        Arc::clone(&self.resolve) as Arc<dyn FramePass>
    }

    /// This frame's patches, in result texel order.
    #[cfg(test)]
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub fn patches(&self) -> Arc<[FlarePatch]> {
        self.resolve.patches()
    }

    /// Every reflection's instance, whole (a reflection that does not draw
    /// this frame places its quad off screen).
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        if let Some(first) = self.materials.first() {
            cache.register(first.shared.vertex.clone());
            cache.register(first.shared.fragment.clone());
        }
    }

    /// `frame` drawn at `size`: each shown flare's patch for the resolve
    /// (in texel order) and each reflection's block (module doc).
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let camera = &frame.camera;
        let eyes = camera_view_frame(camera);
        let projector = |point: [f32; 3]| project(camera, eyes.eye, eyes.forward, point);
        let flare_view = H4FlareView { eye: eyes.eye, forward: eyes.forward, right: eyes.right, up: eyes.up, viewport: size.map(|side| side as f32), project: &projector };
        let view = View::of_orbit(camera, size);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let exposure = match h4_frame_values(frame, "ps_view_self_illum_exposure", size.map(|side| side as i32), 0.0) {
            Some(Gen3Value::Floats(value)) => value[1],
            _ => 0.0,
        };
        let mut patches = Vec::new();
        let mut each: Vec<Option<(FlareOcclusion, H4OcclusionRule, Vec<H4ReflectionDraw>)>> = Vec::new();
        for (index, at) in frame.preview.h4.flares.iter().enumerate() {
            if !frame.shown.is(paths::H4_FLARES, index) {
                each.push(None);
                continue;
            }
            let values = frame.function_values_of_object(at.object);
            let colors = frame.change_colors_of_object(at.object);
            let rule = at.occlusion_rule();
            let occlusion = if rule.tests {
                at.occlusion_patch(values, &colors, bones, &flare_view, frame.time).and_then(|patch| {
                    // The resolve counts no more than its table holds.
                    if patches.len() >= MAX_FLARES as usize {
                        return None;
                    }
                    patches.push(FlarePatch::from_world(&view, patch.corners));
                    Some(FlareOcclusion::Counted { texel: patches.len() as u32 - 1, expected: patch.expected })
                })
            } else {
                Some(FlareOcclusion::Untested)
            };
            each.push(occlusion.map(|occlusion| (occlusion, rule, at.reflection_draws(values, &colors, bones, &flare_view, frame.time))));
        }
        self.resolve.set_patches(patches);
        for material in &self.materials {
            let block = each.get(material.flare).and_then(Option::as_ref).and_then(|(occlusion, rule, draws)| {
                let draw = draws.iter().find(|draw| draw.reflection == material.reflection)?;
                Some(reflection_block(draw, *occlusion, *rule, exposure))
            });
            material.set(block.unwrap_or_default());
        }
    }
}

/// One reflection's block: its draw at opacity 1 and how its visibility is
/// found.
pub fn reflection_block(draw: &H4ReflectionDraw, occlusion: FlareOcclusion, rule: H4OcclusionRule, exposure: f32) -> FlareBlock {
    let flare = &draw.draw;
    let (texel, expected) = match occlusion {
        FlareOcclusion::Untested => (-1.0, 0.0),
        FlareOcclusion::Counted { texel, expected } => (texel as f32, expected),
    };
    FlareBlock {
        center_rotation: flare.center_rotation,
        scale: flare.scale,
        origin_bounds: flare.origin_bounds,
        axes: flare.axes,
        modulation: flare.modulation,
        tint: flare.tint,
        flags: [f32::from(flare.flip[0]), f32::from(flare.flip[1]), f32::from(flare.mirror), f32::from(draw.radius_by_occlusion)],
        occlusion: [texel, expected, transition_steps(rule, draw.reflection) as f32, f32::from(rule.falloff_function)],
        misc: [exposure, 1.0, 1.0, 0.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The row's lerp reproduces the engine's function for every transition
    /// (the control: another function's row does not).
    #[test]
    fn the_transition_row_reads_back_the_engines_function() {
        for function in 0..=7u8 {
            let row = transition_row(function);
            for step in 0..=200 {
                let x = step as f32 / 200.0;
                let ours = transition_from_row(&row, function, x);
                let theirs = transition_function_evaluate(function, x);
                assert!((ours - theirs).abs() < 1e-4, "function {function} at {x}: {ours} vs {theirs}");
            }
        }
        let wrong = transition_row(2);
        let differs = (0..=200).any(|step| {
            let x = step as f32 / 200.0;
            (transition_from_row(&wrong, 3, x) - transition_function_evaluate(3, x)).abs() > 1e-3
        });
        assert!(differs, "rows 2 and 3 must differ somewhere");
    }

    /// Few samples count as ten; the expected count is at least ten (the
    /// control: a zero count is no visibility).
    #[test]
    fn the_visibility_follows_lens_flares_render() {
        assert_eq!(counted_visibility(4.0, 100.0), 0.1);
        assert_eq!(counted_visibility(50.0, 4.0), 5.0);
        assert_eq!(counted_visibility(0.0, 100.0), 0.0);
    }

    /// The feedback chains the transition once per reflection; without it
    /// each takes it once (the control: the two differ past the first).
    #[test]
    fn the_steps_follow_the_feedback() {
        let rule = H4OcclusionRule { falloff_function: 2, feedback: true, tests: true };
        assert_eq!(transition_steps(rule, 0), 1);
        assert_eq!(transition_steps(rule, 3), 4);
        let flat = H4OcclusionRule { feedback: false, ..rule };
        assert_eq!(transition_steps(flat, 3), 1);
    }

    fn draw() -> H4FlareDraw {
        H4FlareDraw {
            image: 0,
            center_rotation: [0.1, 0.2, 0.3, 0.0],
            scale: [0.2, 0.1, 1.5, 1.5],
            origin_bounds: [0.1, 0.2, 0.0, 0.0],
            axes: [1.0, 0.0, 0.0, 1.0],
            mirror: false,
            modulation: [0.5, 2.0, 3.0, 0.5],
            tint: [1.0, 0.5, 0.25, 1.0],
            flip: [false, true],
        }
    }

    /// The opacity scales the brightness, and the size only with the radius
    /// flag; under the least visibility nothing draws (the control: at
    /// visibility 1 with a linear transition the draw is unchanged).
    #[test]
    fn the_occlusion_scales_brightness_and_flagged_radius() {
        let rule = H4OcclusionRule { falloff_function: 0, feedback: true, tests: true };
        let plain = H4ReflectionDraw { reflection: 0, draw: draw(), radius_by_occlusion: false };
        let sized = H4ReflectionDraw { reflection: 1, draw: draw(), radius_by_occlusion: true };
        let made = occluded(&[plain.clone(), sized], rule, 0.5);
        assert_eq!(made.len(), 2);
        assert_eq!(made[0].modulation[2], 1.5);
        assert_eq!(made[0].scale, draw().scale);
        assert_eq!(made[1].scale[0], 0.2 * 0.75);
        assert_eq!(made[1].scale[2], 1.5, "the focal scale is not the radius");
        assert!(occluded(std::slice::from_ref(&plain), rule, 0.05).is_empty());
        assert_eq!(occluded(std::slice::from_ref(&plain), rule, 1.0), vec![draw()]);
    }

    /// The block carries the draw row by row, the flags as 0 or 1, the
    /// texel or −1 untested (the control: the two occlusions differ only in
    /// the occlusion row).
    #[test]
    fn the_block_lays_out_the_draw() {
        let rule = H4OcclusionRule { falloff_function: 3, feedback: true, tests: true };
        let reflection = H4ReflectionDraw { reflection: 2, draw: draw(), radius_by_occlusion: true };
        let counted = reflection_block(&reflection, FlareOcclusion::Counted { texel: 5, expected: 400.0 }, rule, 0.7);
        let untested = reflection_block(&reflection, FlareOcclusion::Untested, rule, 0.7);
        assert_eq!(counted.flags, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(counted.occlusion, [5.0, 400.0, 3.0, 3.0]);
        assert_eq!(untested.occlusion[0], -1.0);
        assert_eq!(FlareBlock { occlusion: counted.occlusion, ..untested }, counted);
        assert_eq!(counted.bytes().len(), BLOCK_BYTES);
        assert_eq!(f32::from_le_bytes(counted.bytes()[0..4].try_into().unwrap()), 0.1);
    }

    /// The stage goes after the last late stage, before the bloom and the
    /// composite (the control: with no late stage, after the fringe).
    #[test]
    fn the_flares_follow_the_sprites() {
        let named = |name: &'static str| StageDesc { name, ..StageDesc::default() };
        let stages = vec![named("albedo"), named("fringe"), named("halo4 shield"), named("particles"), named("bloom"), named("composite")];
        assert_eq!(flare_stage_place(&stages), 4);
        let plain = vec![named("albedo"), named("fringe"), named("composite")];
        assert_eq!(flare_stage_place(&plain), 2);
        let mut desc = FrameDesc { targets: Vec::new(), stages: plain, shaders: Vec::new() };
        assert_eq!(add_flares(&mut desc, TargetRef::Frame(0)), 2);
        assert_eq!(desc.stages[2].name, FLARE_STAGE);
        assert_eq!(desc.targets.len(), 1);
    }

    /// The pass's WGSL validates in naga.
    #[test]
    fn the_flare_pass_validates() {
        let module = naga::front::wgsl::parse_str(&flare_source()).expect("the flare WGSL parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("the flare WGSL validates");
    }
}

/// The kit checks: the GPU's twin agrees with the GL preview's draws, and
/// the gate against the GL picture.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod kit {
    use super::super::object_frame::{H4ObjectFeatures, H4ObjectScene};
    use super::super::object_tracers::picture::*;
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use crate::app::model_preview::next::games::halo4::shaders::H4Shaders;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::read_back_rgba8;
    use blam_render::harness::device;
    use crate::app::model_preview::next::host::object_view::{ObjectDraw, draw_with_frame};
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::FrameStats;
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// The Jackal (its sniper eye: `h4::flares`' kit test) and the forge's
    /// white light, each with the yaw it is shot from.
    ///
    /// The Jackal is seen from in front (S4-H4): its eye flares face the
    /// way it does (+x, the marker's forward) and go out past their 25°
    /// cone (`H4FlareAt::draws`, `cutoff`). At the shared yaw of 0.6 the eye
    /// sits at (−sin 0.6, −cos 0.6), behind its left shoulder, so neither
    /// picture drew a flare (switch-failures-4: 0 patches, 0 of 25
    /// reflections, the flares changed 0 pixels, flares off matched as
    /// well as on). Yaw −π/2 puts the eye on +x (`eye_position`: view
    /// (0, −d, 0) unrotated); 0.15 off it keeps the turned control (0.3 rad
    /// more) a different picture.
    ///
    /// Each candidate names the model variant it is shot in (F5-H4RE). The
    /// Jackal's `fx_sniper_eye` markers (all four flares' and the glow's
    /// marker) are the `armor_pieces` region's `sniper` and `sniper_0x`
    /// permutations' alone (`marker groups[16]`: region 1, permutations 1,
    /// 16 to 19), and `object_get_markers_by_string_id` finds only the shown
    /// permutations' markers (`FeatureShown`), so under the default variant
    /// `minor` the game makes no sniper eye flare, and neither preview drew
    /// one (switch-failures-5: 0 patches, 0 of 25 reflections, after the
    /// yaw fix). The model's `sniper` variant shows permutation 1.
    const CANDIDATES: [(&str, &str, f32, Option<&str>); 2] = [
        ("objects\\characters\\storm_jackal\\storm_jackal", "biped", -std::f32::consts::FRAC_PI_2 + 0.15, Some("sniper")),
        ("objects\\levels\\forge\\ff_light_white\\ff_light_white", "crate", 0.6, None),
    ];

    fn options(variant: Option<&str>) -> ShotOptions {
        let mut options = ShotOptions::new(GameId::Halo4);
        options.dropped = PLAIN_DROPPED.iter().filter(|name| **name != "h4.flares").map(|name| (*name).to_owned()).collect();
        options.variant = variant.map(str::to_owned);
        options
    }

    fn shot(model: &str, kind: &str, yaw: f32) -> Shot {
        Shot { model: model.to_owned(), shaders: true, lights: true, yaw, pitch: 0.1, kind: Some(kind.to_owned()) }
    }

    /// The GPU's twin (`occluded` of the opacity-1 draws) is the GL
    /// preview's `draws` at every visibility, on every flare of the
    /// candidates (the control: at the least visibility both are empty).
    #[test]
    fn the_occlusion_twin_is_the_gl_previews_draws() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("the_occlusion_twin_is_the_gl_previews_draws: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut compared = 0;
        let mut failures = Vec::new();
        for (model, kind, yaw, variant) in CANDIDATES {
            let loaded = shot_frame(&source, &shot(model, kind, yaw), &options(variant));
            let frame = &loaded.frame;
            let camera = &frame.camera;
            let eyes = camera_view_frame(camera);
            let projector = |point: [f32; 3]| project(camera, eyes.eye, eyes.forward, point);
            let view = H4FlareView { eye: eyes.eye, forward: eyes.forward, right: eyes.right, up: eyes.up, viewport: SHOT_SIZE.map(|side| side as f32), project: &projector };
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            eprintln!("NOTE {model}: {} flares", frame.preview.h4.flares.len());
            for (index, at) in frame.preview.h4.flares.iter().enumerate() {
                let values = frame.function_values_of_object(at.object);
                let colors = frame.change_colors_of_object(at.object);
                let base = at.reflection_draws(values, &colors, bones, &view, frame.time);
                for visibility in [0.04, 0.06, 0.2, 0.4, 1.0] {
                    let theirs = at.draws(values, &colors, bones, &view, frame.time, visibility);
                    let ours = occluded(&base, at.occlusion_rule(), visibility);
                    compared += 1;
                    let close = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-5 * x.abs().max(y.abs()).max(1.0));
                    let same = theirs.len() == ours.len()
                        && theirs.iter().zip(&ours).all(|(a, b)| {
                            a.image == b.image && a.mirror == b.mirror && a.flip == b.flip && close(&a.center_rotation, &b.center_rotation) && close(&a.scale, &b.scale) && close(&a.modulation, &b.modulation) && close(&a.tint, &b.tint) && close(&a.origin_bounds, &b.origin_bounds)
                        });
                    if !same {
                        failures.push(format!("{model} flare {index} at {visibility}: GL {theirs:?}, ours {ours:?}"));
                    }
                }
            }
        }
        eprintln!("NOTE {compared} flare visibilities compared");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The object frame as the host's `H4Draw` draws it, its flares
    /// attached by the frame itself (the hookup in notes-of-h4.md) and their
    /// resolve encoded where `frame_passes` asks.
    struct FlaredDraw {
        built: H4ObjectScene,
    }

    impl ObjectDraw for FlaredDraw {
        fn name(&self) -> &'static str {
            "Halo 4 with flares"
        }
        fn scene(&self) -> &Scene {
            &self.built.scene
        }
        fn visible(&self) -> VisibleSet {
            self.built.visible()
        }
        fn register(&self, cache: &mut ShaderCache) {
            self.built.register(cache);
        }
        fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
            self.built.bake(frame, size);
        }
        fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            self.built.frame_desc(frame.background)
        }
        fn frame_passes(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
            self.built.frame_passes(frame.background)
        }
        fn notes(&self) -> &[String] {
            &self.built.notes
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// `frame`'s object frame, its flares on when `flared`, as the host
    /// draws it; redrawn while pipelines build.
    fn picture(source: &TagSource, gpu: &'static blam_render::rasterizer::Gpu, frame: &ModelGpuFrame, flared: bool) -> Result<(Vec<u8>, FrameStats, Vec<String>), String> {
        let mut shaders = H4Shaders::new(source);
        let features = H4ObjectFeatures { flares: flared && H4ObjectFeatures::of(frame).flares, ..H4ObjectFeatures::of(frame) };
        let built = object_scene(source, frame, &mut shaders, features)?;
        let draw = Arc::new(FlaredDraw { built });
        let shared: Arc<dyn ObjectDraw> = draw.clone();
        let mut caches = caches(gpu);
        shared.register(&mut caches.shaders);
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("flare gate") });
            let stats = draw_with_frame(gpu, std::slice::from_ref(&shared), frame, &mut caches, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            let settled = stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((read_back_rgba8(gpu, &targets.ldr), stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let (pixels, stats) = last.expect("at least one round");
        let mut notes = draw.built.notes.clone();
        if let Some(flares) = &draw.built.flares {
            notes.push(format!("{} patches, {} of {} reflections draw", flares.patches().len(), flares.materials.iter().filter(|material| material.draws()).count(), flares.materials.len()));
        }
        Ok((pixels, stats, notes))
    }

    /// The gate (switch3.md): the GL picture with the object's flares
    /// against this one (≥98% of drawn pixels within 1.5/255); controls: the
    /// flares left out must disagree on a candidate, the camera turned 0.3
    /// rad must not match, and the flares must change at least 100 pixels.
    #[test]
    fn halo4_object_flares_match_the_gl_preview() {
        const NAME: &str = "halo4_object_flares_match_the_gl_preview";
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("{NAME}: kit skipped (no Halo 4 kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(NAME) else { return };
        let mut failures = Vec::new();
        let mut shown = 0;
        for (model, kind, yaw, variant) in CANDIDATES {
            let shot = shot(model, kind, yaw);
            let options = options(variant);
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            if let Some(name) = variant
                && !loaded.data.variants.iter().any(|known| known.name == name)
            {
                failures.push(format!("{model}: no variant {name}"));
                continue;
            }
            if frame.preview.h4.flares.is_empty() {
                eprintln!("NOTE {NAME} {model}: no flares: skipped");
                continue;
            }
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let (ours, stats, notes) = match picture(&source, gpu, frame, true) {
                Ok(made) => made,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            let gl = golden_pixels(NAME, &shot, &options, &ours);
            for note in &notes {
                eprintln!("NOTE {NAME} {model}: {note}");
            }
            eprintln!("NOTE {NAME} {model}: {} draws, {} failed, errors {:?}", stats.draws, stats.pipelines_failed, stats.errors);
            let off = picture(&source, gpu, frame, false).map(|(pixels, ..)| pixels);
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let turned = picture(&source, gpu, &turned, true).map(|(pixels, ..)| pixels);
            let (union, drawn) = drawn_match(&gl, &ours, background);
            let off_drawn = off.as_deref().map_or(1.0, |pixels| drawn_match(&gl, pixels, background).1);
            let turned_drawn = turned.as_deref().map_or(1.0, |pixels| drawn_match(&gl, pixels, background).1);
            let flare_pixels = off.as_deref().map_or(Vec::new(), |pixels| changed(&ours, pixels));
            eprintln!(
                "NOTE {NAME} {model}: drawn match {:.2}% of {union}; flares off {:.2}%; turned {:.2}%; the flares change {} pixels, {:.2}% match there",
                100.0 * drawn,
                100.0 * off_drawn,
                100.0 * turned_drawn,
                flare_pixels.len(),
                100.0 * match_over(&gl, &ours, &flare_pixels)
            );
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if drawn < DRAWN_MATCH {
                failures.push(format!("{model}: {:.2}% of drawn pixels match with the flares, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            }
            if turned_drawn >= DRAWN_MATCH {
                failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * turned_drawn));
            }
            if off.is_err() || turned.is_err() {
                failures.push(format!("{model}: a control did not build"));
            }
            if off_drawn < DRAWN_MATCH && flare_pixels.len() >= FEWEST_FEATURE_PIXELS {
                shown += 1;
            } else {
                eprintln!("NOTE {NAME} {model}: without the flares the picture still matches, or they change too little: it shows too little here");
            }
        }
        if shown == 0 {
            failures.push("no candidate shows the flares: the off control never disagreed".to_owned());
        }
        assert!(failures.is_empty(), "{NAME}: {}", failures.join("\n"));
    }
}
