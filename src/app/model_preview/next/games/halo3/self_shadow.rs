//! Halo 3's (and ODST's) object self shadow on the wgpu renderer (SW-H3b):
//! the GL preview's `H3Game::self_shadow` and `H3Game::after_opaque`, which
//! draw it through the dx9 shadow passes, as two stages of the featured
//! object frame (`super::object_features`).
//!
//! 1. **Generate** (`draw_dx9_shadow` with `h3_shadow_style`, layer
//!    `ShadowCaster`): every part of the object, posed, into a 512² depth
//!    map (`k_shadow_resolution`) through `shadow_matrix`, the orthographic
//!    box round the whole model looking along the dominant probe light
//!    (`h3_shadow_light`), biased as `set_shadow_generate_mode` biases it
//!    (slope 1.414, 0.003 of the depth range).
//! 2. **Apply** (`after_opaque`, layer `ShadowApply`, `shadow_apply_pass`):
//!    after the opaque lit pass, before the object's lights, every part again
//!    from the camera, depth tested `LEQUAL` against the albedo pass's depth
//!    pulled 0.00002 of the range toward the eye, darkening the accumulation
//!    by `shadow_apply.glsl`'s alpha (`ZERO, SRC_ALPHA`, alpha kept): the
//!    3×3 bilinear block of map tests at the receiver's place, faded by the
//!    receiver's normal (the albedo pass's normal target) toward the light
//!    and by its depth in the box.
//!
//! The map holds the GL preview's own depth (its window depth, compared
//! `LessEqual` from a clear of one), rows as GL's (bottom row first: the
//! stage turns y as every stage of the renderer does, so texel `(x, y)` is
//! GL's texel `(x, y)`), so the apply reads it exactly as
//! `shadow_apply.glsl` does. The constant biases are added in clip space
//! (both cameras' depth is affine in clip z, so this is the polygon
//! offset's constant term); the generate's slope term is the pipeline's
//! slope bias, in the same window units.
//!
//! The pose reaches both passes as `node_rows` (the translated passes'
//! `Nodes`), and each vertex is skinned as the dx9 stages skin it
//! (`skinned_pose`: the weighted rows over the weights' total; a vertex the
//! object view put on the spare node rides its identity rows, as the dx9
//! stages leave an unweighted vertex where it is).

use std::sync::Arc;

use super::materials::{Halo3ObjectValues, NORMAL_TARGET, node_rows, skinned_layout};
use super::shadows::DRAW_HEADER_WGSL;
use crate::app::model_preview::dx9::shadow_light::shadow_matrix;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::h3::shadow::{H3_SHADOW_APPLY_BIAS, H3_SHADOW_DEPTH_BIAS, H3_SHADOW_MAP_SIZE, H3_SHADOW_SLOPE_BIAS, h3_shadow_light};
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::DepthConvention;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::VertexLayoutId;
#[cfg(test)]
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::interface::texture_binding;

/// The caster pass into the map.
pub const SELF_SHADOW_GENERATE: EntryName = EntryName("halo3_self_shadow_generate");
/// The darkening pass over the accumulation.
pub const SELF_SHADOW_APPLY: EntryName = EntryName("halo3_self_shadow_apply");

/// The map: the featured frame's third target, right after the albedo
/// pass's two (`object_features` appends it first).
pub const SELF_SHADOW_MAP: TargetRef = TargetRef::Frame(2);
pub const SELF_SHADOW_MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// `k_shadow_resolution` (the GL preview's `H3_SHADOW_MAP_SIZE`).
pub const SELF_SHADOW_MAP_SIDE: u32 = H3_SHADOW_MAP_SIZE as u32;

/// Nodes the passes' block holds. Halo 3's `Nodes` holds 70; a model's
/// node slots past this ride the last.
pub const SELF_SHADOW_NODES: usize = 128;

/// Floats of the block after the executor's header: the camera's matrix, the
/// shadow matrix, the light, the settings, the node rows.
pub const SELF_SHADOW_BLOCK_FLOATS: usize = 16 + 16 + 4 + 4 + SELF_SHADOW_NODES * 3 * 4;

/// What the passes read of the frame's self shadow (`h3_shadow_style`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Halo3SelfShadow {
    /// `shadow_matrix`: column-major, as the GL preview uploads it.
    pub matrix: [f32; 16],
    /// Toward the light, and the apply's strength (`h3_shadow_light`).
    pub toward: [f32; 3],
    pub alpha: f32,
    /// The node slots the object's vertices index (the last the spare).
    pub node_slots: usize,
    /// The caster's constant bias scaled as a floating-point depth buffer
    /// scales a polygon offset's units (`2^(e - 23)`, `e` the exponent of
    /// the depth: half the bias below 0.5, a quarter below 0.25, ...), not
    /// the game's flat 0.003 (`set_rasterizer_depth_bias`: `0.003 · 2²⁴`
    /// units on `_surface_shadow_1`, a `D24_UNORM_S8_UINT` target; Ares
    /// `rasterizer_states.cpp` 2381, `rasterizer_render_targets.cpp` 127).
    /// Off for every draw; the self shadow gate turns it on once to measure
    /// whether the GL preview's `DEPTH_COMPONENT24` map biases as a float
    /// target does on its driver (S2-H3 notes).
    pub bias_by_exponent: bool,
}

impl Halo3SelfShadow {
    /// The frame's self shadow, if it is on (`frame.self_shadow`), for an
    /// object whose vertices index `node_slots` slots.
    pub(in crate::app::model_preview) fn of_frame(frame: &ModelGpuFrame, node_slots: usize) -> Option<Self> {
        if !frame.self_shadow {
            return None;
        }
        let (toward, alpha) = h3_shadow_light(frame);
        Some(Self { matrix: shadow_matrix(&frame.preview, toward), toward, alpha, node_slots, bias_by_exponent: false })
    }
}

/// The map's target description.
pub fn self_shadow_map_target() -> TargetDesc {
    TargetDesc { name: "halo3 self shadow", format: SELF_SHADOW_MAP_FORMAT, size: Some([SELF_SHADOW_MAP_SIDE; 2]) }
}

/// The generate stage: every object part into the map, cleared to the far
/// end (one: the map keeps GL's depth).
pub fn self_shadow_generate_stage() -> StageDesc {
    StageDesc {
        name: "self shadow generate",
        kind: StageKind::Draw,
        targets: TargetSet { color: Vec::new(), depth: Some(SELF_SHADOW_MAP), inputs: Vec::new() },
        clear: Some(ClearValues { color: None, depth: Some(1.0), stencil: None }),
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: SELF_SHADOW_GENERATE,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// The apply stage: every object part over the accumulation, on the albedo
/// pass's depth (`draw_dx9_layer` draws the whole order, blended parts too).
pub fn self_shadow_apply_stage() -> StageDesc {
    StageDesc {
        name: "self shadow apply",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::All },
        entry: SELF_SHADOW_APPLY,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// The caster's state (`draw_dx9_shadow`): depth tested `LEQUAL` (the map
/// keeps GL's depth) and written, no colour, the slope bias of
/// `set_shadow_generate_mode`, faces culled as the frame culls them
/// (`Dx9Cull::Frame`: back faces unless Render Backfaces).
pub fn self_shadow_generate_state(two_sided: bool) -> PassState {
    PassState {
        depth_write: true,
        depth_compare: CompareKey::new(wgpu::CompareFunction::LessEqual),
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        bias: DepthBiasKey::new(0, H3_SHADOW_SLOPE_BIAS),
        write_mask: [0; 4],
        ..PassState::default()
    }
}

/// The apply's state (`shadow_apply_pass`): `ZERO, SRC_ALPHA` on colour, the
/// accumulation's alpha kept (it is what covers the background), depth
/// tested as the scene tests it (`LessOrEqual`, reversed here) and not
/// written, culled as the frame culls.
pub fn self_shadow_apply_state(two_sided: bool) -> PassState {
    let darken = BlendKey::new(Some(wgpu::BlendState {
        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
    }));
    PassState {
        cull: if two_sided { CullKey::NONE } else { CullKey::BACK },
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8, 0, 0, 0],
        ..PassState::blended(darken)
    }
}

/// A material's own `shadow_generate` vertex stage (translated GLSL, before
/// `patch_stage`) as the self shadow's caster draws it: the block header,
/// then the map's depth as [`self_shadow_source`]'s `vs_generate` writes
/// it (GL's window depth plus the caster's constant bias, rows as GL's).
/// The draw supplies `View_Projection` as the shadow matrix
/// (`Halo3Material`'s self shadow values). MCC draws an object's shadow
/// casters with their material's own `shadow_generate` (entry 10:
/// `c_object_renderer::render_shadows_generate` halo3.dll 0x1802B485C, ODST
/// atlas_tag_test 0x140978700), whose pixel stage alpha-tests.
pub fn patch_self_shadow_generate(stage: &str) -> Result<String, String> {
    use blam_shade::hlsl::emit::Stage;
    const FLIP: &str = "    gl_Position.y = -gl_Position.y;\n";
    let patched = super::materials::patch_stage(stage, Stage::Vertex, DepthConvention::Direct)?;
    if !patched.contains(FLIP) {
        return Err("the stage's gl_Position was not patched".to_owned());
    }
    let depth = format!("{FLIP}    gl_Position.z = gl_Position.z * 0.5 + gl_Position.w * ({} + 0.5);\n", H3_SHADOW_DEPTH_BIAS);
    Ok(patched.replace(FLIP, &depth))
}

/// The passes' WGSL for a camera of `depth` (the object materials'): the
/// caster (`vs_generate`, no fragment stage), and the apply (`vs_apply`,
/// `fs_apply`: `shadow_apply.glsl`).
pub fn self_shadow_source(depth: DepthConvention) -> String {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let (position, indices, weights) = (at("POSITION0"), at("BLENDINDICES0"), at("BLENDWEIGHT0"));
    // As `patch_stage` follows a translated stage's `gl_Position`.
    let fixup = if depth == DepthConvention::GlFixup { "    c.z = (c.w - c.z) * 0.5;\n" } else { "" };
    let (normal, map) = (texture_binding(0), texture_binding(1));
    let rows = SELF_SHADOW_NODES * 3;
    let last = SELF_SHADOW_NODES - 1;
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    object_view_projection: mat4x4<f32>,
    shadow_matrix: mat4x4<f32>,
    // xyz: toward the light; w: the shadow's alpha.
    shadow_light: vec4<f32>,
    // x: the map's side; y: the caster's constant bias; z: the apply's,
    // toward the eye; w: one to scale y by the depth's exponent.
    settings: vec4<f32>,
    nodes: array<vec4<f32>, {rows}>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding({normal}) var normal_target: texture_2d<f32>;
@group(1) @binding({map}) var shadow_map: texture_2d<f32>;

// `skin_influence`: one node's rows, weighted.
fn influence(index: f32, weight: f32, p: vec4<f32>) -> vec3<f32> {{
    let base = min(u32(max(index, 0.0) + 0.5), {last}u) * 3u;
    let moved = vec3<f32>(dot(draw.nodes[base], p), dot(draw.nodes[base + 1u], p), dot(draw.nodes[base + 2u], p));
    return select(vec3<f32>(0.0), weight * moved, weight > 0.0);
}}

// `skinned_pose`: the weighted rows over the weights' total.
fn skinned(position: vec3<f32>, indices: vec4<f32>, weights: vec4<f32>) -> vec4<f32> {{
    let p = vec4<f32>(position, 1.0);
    let total = weights.x + weights.y + weights.z + weights.w;
    let sum = influence(indices.x, weights.x, p) + influence(indices.y, weights.y, p)
        + influence(indices.z, weights.z, p) + influence(indices.w, weights.w, p);
    return vec4<f32>(select(position, sum / max(total, 0.0001), total > 0.0001), 1.0);
}}

// The caster: GL's window depth with the constant bias (the matrix is
// orthographic, w is one), rows as GL's. With `settings.w`, the bias is
// scaled by the depth's exponent as a float target scales a polygon
// offset's units (per vertex here, per primitive there).
@vertex
fn vs_generate(@location({position}) position: vec3<f32>, @location({indices}) indices: vec4<f32>, @location({weights}) weights: vec4<f32>) -> @builtin(position) vec4<f32> {{
    let s = draw.shadow_matrix * skinned(position, indices, weights);
    let window = s.z * 0.5 + s.w * 0.5;
    let scale = select(1.0, exp2(floor(log2(max(window, 0.00000001))) + 1.0), draw.settings.w > 0.5);
    return vec4<f32>(s.x, -s.y, window + s.w * draw.settings.y * scale, s.w);
}}

struct Applied {{
    @builtin(position) clip: vec4<f32>,
    // `v_tc0`: the receiver in the shadow's box.
    @location(0) shadow: vec4<f32>,
}};

@vertex
fn vs_apply(@location({position}) position: vec3<f32>, @location({indices}) indices: vec4<f32>, @location({weights}) weights: vec4<f32>) -> Applied {{
    let p = skinned(position, indices, weights);
    var c = draw.object_view_projection * p;
    c.y = -c.y;
{fixup}    c.z = c.z + draw.settings.z * c.w;
    var out: Applied;
    out.clip = c;
    out.shadow = draw.shadow_matrix * p;
    return out;
}}

fn closer(t: vec2<i32>, o: vec2<i32>, depth: f32) -> f32 {{
    return step(depth, textureLoad(shadow_map, t + o, 0).r);
}}

@fragment
fn fs_apply(i: Applied) -> @location(0) vec4<f32> {{
    let place = i.shadow.xyz * 0.5 + vec3<f32>(0.5);
    let normal = textureLoad(normal_target, vec2<i32>(i.clip.xy), 0).xyz * 2.0 - vec3<f32>(1.0);
    let cosine = dot(normal, draw.shadow_light.xyz);
    var falloff = clamp(place.z * 2.0 - 1.0, 0.0, 1.0);
    falloff = falloff * falloff;
    let darkness = draw.shadow_light.w * (1.0 - falloff * falloff) * clamp(cosine, 0.0, 1.0);
    var darken = 1.0;
    let size = draw.settings.x;
    let pixel = place.xy * size;
    if (darkness > 0.001 && all(pixel > vec2<f32>(1.0)) && all(pixel < vec2<f32>(size - 2.0))) {{
        let t = vec2<i32>(floor(pixel));
        let f = fract(pixel);
        let r = vec2<f32>(1.0) - f;
        var lit = r.x * r.y * closer(t, vec2<i32>(-1, -1), place.z)
            + r.y * closer(t, vec2<i32>(0, -1), place.z)
            + f.x * r.y * closer(t, vec2<i32>(1, -1), place.z)
            + r.x * closer(t, vec2<i32>(-1, 0), place.z)
            + closer(t, vec2<i32>(0, 0), place.z)
            + f.x * closer(t, vec2<i32>(1, 0), place.z)
            + r.x * f.y * closer(t, vec2<i32>(-1, 1), place.z)
            + f.y * closer(t, vec2<i32>(0, 1), place.z)
            + f.x * f.y * closer(t, vec2<i32>(1, 1), place.z);
        lit = lit * 0.25;
        darken = clamp(1.01 - darkness + lit * darkness, 0.0, 1.0);
        darken = darken * darken;
    }}
    return vec4<f32>(0.0, 0.0, 0.0, darken);
}}
"
    )
}

/// A material's two self shadow passes (built when
/// `Halo3MaterialExtras::self_shadow` asks).
#[derive(Debug, Clone)]
pub struct SelfShadowPasses {
    generate: ShaderStage,
    apply_vertex: ShaderStage,
    apply_fragment: ShaderStage,
    two_sided: bool,
    /// The layout id the passes name: the skinned vertex's, or with the PRT
    /// stream beside it ([`Self::with_layout`]).
    layout: VertexLayoutId,
}

impl SelfShadowPasses {
    /// The passes for a camera of `depth`, both faces drawn if `two_sided`.
    pub fn new(depth: DepthConvention, two_sided: bool) -> Self {
        let source: Arc<str> = Arc::from(self_shadow_source(depth));
        let stage = |entry: &str| ShaderStage { label: "halo3 self shadow", source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() };
        Self { generate: stage("vs_generate"), apply_vertex: stage("vs_apply"), apply_fragment: stage("fs_apply"), two_sided, layout: skinned_layout().id() }
    }

    /// The passes naming `layout` (the mesh's, streams included: SW-H3c's
    /// PRT stream rides beside the skinned vertex, which these passes read
    /// alone).
    pub fn with_layout(self, layout: VertexLayoutId) -> Self {
        Self { layout, ..self }
    }

    /// Whether `entry` is one of these passes.
    pub fn answers(entry: EntryName) -> bool {
        entry == SELF_SHADOW_GENERATE || entry == SELF_SHADOW_APPLY
    }

    /// `entry`'s pass on the skinned vertex.
    pub fn pass(&self, entry: EntryName) -> Option<PassRef> {
        let layout = self.layout;
        if entry == SELF_SHADOW_GENERATE {
            return Some(PassRef { vertex: self.generate.id(), fragment: None, layout, interface: None, state: self_shadow_generate_state(self.two_sided) });
        }
        (entry == SELF_SHADOW_APPLY).then(|| PassRef {
            vertex: self.apply_vertex.id(),
            fragment: Some(self.apply_fragment.id()),
            layout,
            interface: None,
            state: self_shadow_apply_state(self.two_sided),
        })
    }

    /// The three stages, to register.
    pub fn stages(&self) -> [&ShaderStage; 3] {
        [&self.generate, &self.apply_vertex, &self.apply_fragment]
    }

    /// The stage `id` names, if it is one of these.
    #[cfg(test)]
    pub fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages().into_iter().find(|stage| stage.id() == id).cloned()
    }

    /// What `entry` samples: the apply reads the albedo pass's normals and
    /// the map, each texel by texel.
    pub fn textures(entry: EntryName) -> Vec<MaterialTexture> {
        if entry != SELF_SHADOW_APPLY {
            return Vec::new();
        }
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(NORMAL_TARGET, point), MaterialTexture::frame(SELF_SHADOW_MAP, point)]
    }

    /// The block after the header for `values`: no self shadow in them
    /// leaves the light's alpha zero (the apply then darkens nothing).
    pub fn uniforms(values: &Halo3ObjectValues) -> Vec<u8> {
        let shadow = values.self_shadow.as_ref();
        let mut floats: Vec<f32> = Vec::with_capacity(SELF_SHADOW_BLOCK_FLOATS);
        floats.extend(values.view_projection);
        floats.extend(shadow.map_or([0.0; 16], |shadow| shadow.matrix));
        let toward = shadow.map_or([0.0; 3], |shadow| shadow.toward);
        floats.extend([toward[0], toward[1], toward[2], shadow.map_or(0.0, |shadow| shadow.alpha)]);
        let by_exponent = shadow.is_some_and(|shadow| shadow.bias_by_exponent);
        floats.extend([SELF_SHADOW_MAP_SIDE as f32, H3_SHADOW_DEPTH_BIAS, -H3_SHADOW_APPLY_BIAS, if by_exponent { 1.0 } else { 0.0 }]);
        let slots = shadow.map_or(SELF_SHADOW_NODES, |shadow| shadow.node_slots).clamp(1, SELF_SHADOW_NODES);
        for row in node_rows(slots * 3, &values.pose, values.transform.as_ref()) {
            floats.extend(row);
        }
        floats.resize(SELF_SHADOW_BLOCK_FLOATS, 0.0);
        floats.iter().flat_map(|value| value.to_le_bytes()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render::HEADER_BYTES;

    fn module(depth: DepthConvention) -> naga::Module {
        let source = self_shadow_source(depth);
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        module
    }

    /// Both cameras' source parses and validates, has the three entries,
    /// and its `Draw` block is the executor's header and exactly the bytes
    /// [`SelfShadowPasses::uniforms`] writes; the two differ only in the
    /// apply's depth fix-up.
    #[test]
    fn the_passes_validate_and_the_block_fits() {
        for depth in [DepthConvention::GlFixup, DepthConvention::Direct] {
            let module = module(depth);
            let entries: Vec<_> = module.entry_points.iter().map(|entry| entry.name.as_str()).collect();
            assert_eq!(entries, ["vs_generate", "vs_apply", "fs_apply"]);
            let span = module
                .types
                .iter()
                .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
                    (Some(name), naga::TypeInner::Struct { span, .. }) if name == "Draw" => Some(*span),
                    _ => None,
                })
                .expect("the Draw block");
            assert_eq!(span as usize, HEADER_BYTES + SELF_SHADOW_BLOCK_FLOATS * 4);
        }
        assert_ne!(self_shadow_source(DepthConvention::GlFixup), self_shadow_source(DepthConvention::Direct));
        let block = SelfShadowPasses::uniforms(&Halo3ObjectValues::default());
        assert_eq!(block.len(), SELF_SHADOW_BLOCK_FLOATS * 4);
    }

    /// The block: the camera's matrix, the shadow matrix, the light, the
    /// settings (map side, the caster's 0.003, the apply's 0.00002 toward
    /// the eye), then the pose's rows with the spare node still; with no
    /// self shadow the alpha is zero (the control: the apply darkens
    /// nothing).
    #[test]
    fn the_block_carries_the_light_the_settings_and_the_pose() {
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().unwrap());
        let shadow = Halo3SelfShadow { matrix: std::array::from_fn(|i| i as f32), toward: [0.0, 0.6, 0.8], alpha: 0.5, node_slots: 3, bias_by_exponent: false };
        let moved = [[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, 6.0], [0.0, 0.0, 1.0, 7.0]];
        let values = Halo3ObjectValues { view_projection: [2.0; 16], pose: moved.to_vec(), self_shadow: Some(shadow), ..Default::default() };
        let block = SelfShadowPasses::uniforms(&values);
        assert_eq!(float(&block, 0), 2.0);
        assert_eq!(float(&block, 16 + 5), 5.0);
        assert_eq!([float(&block, 33), float(&block, 34), float(&block, 35)], [0.6, 0.8, 0.5]);
        assert_eq!([float(&block, 36), float(&block, 37), float(&block, 38)], [512.0, 0.003, 0.00002]);
        let rows = 40;
        assert_eq!(float(&block, rows + 3), 5.0, "node 0 moved");
        assert_eq!(float(&block, rows + 12 * 2), 1.0, "the spare node (slot 2) stands still");
        assert_eq!(float(&block, rows + 12 * 2 + 3), 0.0);
        assert_eq!(float(&block, 39), 0.0, "the game's flat bias");
        let scaled = SelfShadowPasses::uniforms(&Halo3ObjectValues { self_shadow: Some(Halo3SelfShadow { bias_by_exponent: true, ..shadow }), ..values.clone() });
        assert_eq!(float(&scaled, 39), 1.0);
        let off = SelfShadowPasses::uniforms(&Halo3ObjectValues { self_shadow: None, ..values });
        assert_eq!(float(&off, 35), 0.0, "no self shadow: nothing darkens");
    }

    /// The caster keeps GL's depth (`LEQUAL`, written, slope 1.414, no
    /// colour); the apply darkens colour alone (`ZERO, SRC_ALPHA`), depth
    /// tested and not written; both cull as the frame does.
    #[test]
    fn the_states_follow_the_dx9_shadow_passes() {
        let generate = self_shadow_generate_state(false);
        assert!(generate.depth_write);
        assert_eq!(generate.depth_compare.function(), wgpu::CompareFunction::LessEqual);
        assert_eq!(generate.bias.state().slope_scale, 1.414);
        assert_eq!(generate.write_mask, [0; 4]);
        assert_eq!(generate.cull, CullKey::BACK);
        assert_eq!(self_shadow_generate_state(true).cull, CullKey::NONE);
        let apply = self_shadow_apply_state(false);
        assert!(!apply.depth_write);
        assert_eq!(apply.depth_compare.function(), blam_render::rasterizer::DEPTH_COMPARE);
        assert_eq!(apply.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        let passes = SelfShadowPasses::new(DepthConvention::GlFixup, false);
        let generate = passes.pass(SELF_SHADOW_GENERATE).unwrap();
        assert!(generate.fragment.is_none());
        let apply = passes.pass(SELF_SHADOW_APPLY).unwrap();
        assert!(apply.fragment.and_then(|id| passes.stage(id)).is_some(), "the apply's fragment stage is the material's");
        assert!(passes.pass(EntryName("albedo")).is_none());
        assert_eq!(SelfShadowPasses::textures(SELF_SHADOW_APPLY).len(), 2);
        assert!(SelfShadowPasses::textures(SELF_SHADOW_GENERATE).is_empty());
    }
}
