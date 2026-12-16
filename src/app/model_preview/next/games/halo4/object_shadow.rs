//! Halo 4's object self shadow on the wgpu object frame (SW-H4): the GL
//! preview's `H4Game::draw_shadow` (`h4::shadow_pass`,
//! `c_lightmap_shadows_view::render` X360 0x829C7E18) between the albedo
//! and the static lighting, and the mask the lit passes then read.
//!
//! With the preview's self shadow on, an object whose definition casts a
//! lightmap shadow (`H4Features::shadow_caster`, the GL preview's
//! `h4_shadow_caster`) draws, in order (each the GL preview's):
//!
//! 1. **The mask** cleared white (`setup_targets_shadow_mask`; GL's
//!    `RGBA8`).
//! 2. **Generate** (`render_shadow_generate` X360 0x83A99FA0): the object's
//!    opaque parts, posed, into a [`SHADOW_SIDE`]² depth map from the GL
//!    preview's camera ([`H4ShadowCamera::new`] straight down over the
//!    preview's bounding sphere: no level, so the default lighting's
//!    direction). The camera is the GL one with its depth made this
//!    renderer's reversed `[0, 1]` (1 at the light plane, [`generate_view`]),
//!    so `1 − depth` is GL's stored depth. Its own skinned vertex stage
//!    ([`generate_source`]) reads the Halo 4 vertex and the pose. As the
//!    GL preview's `generate_shadow_depth`: only the parts whose material
//!    has a `shadow_generate` pass cast (`shadow_casters`:
//!    [`H4Material::casts_shadow`]), back faces are culled unless the
//!    preview shows them, and the bias is GL's `polygon_offset(1.414,
//!    1e-4 · 2^24)` turned for the reversed depth ([`generate_state`]; a
//!    float depth's unit is GL's 24-bit one from 0.5 to 1 and halves below
//!    each power of two, so the constant pulls less on the map's far half)
//!    `[deviation, named: each caster's own shadow_generate pixel stage,
//!    which alpha tests, is not drawn: an alpha-tested part shadows whole]`.
//! 3. **Variance** (explicit 85): the level's two blurs
//!    (`super::shadows::across_source`, `down_source`: the GL preview's
//!    `shadow_horizontal.frag` / `shadow_vertical.frag`, symmetric, so the
//!    picture's orientation does not matter), into `RG32F` as GL's.
//! 4. **Apply** (explicit 84, or 87 for the blob): over the whole picture
//!    (GL's full-screen pass, not the level's box), each drawn pixel taken
//!    to the world through the GL preview's `view_projection` under the
//!    object view's `GlFixup` patch (a pixel's GL clip y is `2y/h − 1`, its z
//!    `1 − 2·depth`), then into the map; outside the map's box discarded; the
//!    darkening `(d, knockout + d, d)` kept as the least of G and B
//!    (`shadow_apply.frag`'s numbers: [`VSM`], [`FADE`], alpha 1, knockout 0,
//!    the normal test unless the blob).
//!
//! The lit passes then read the mask as `ps_view_shadow_mask`
//! ([`SelfShadowMask`]) and `ps_bsp_lightmap_scale_constants` =
//! `(0, DIRECT_FLOOR, 0, 0)` (the GL preview's `lit_values`).

use std::sync::{Arc, Mutex, PoisonError};

use super::materials::{H4Material, NORMAL_TARGET, normal_axis};
#[cfg(test)]
use super::materials::H4LevelGlobals;
use super::shadows::{SHADOW_SIDE, across_source, down_source};
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::view_projection;
#[cfg(test)]
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::common::camera::DEPTH_UNITS;
use blam_sim::render::render_lightmap_shadows_halo4::DEPTH_BIAS;
use blam_sim::render::render_lightmap_shadows_halo4::DIRECT_FLOOR;
use blam_sim::render::render_lightmap_shadows_halo4::FADE;
use blam_sim::render::render_lightmap_shadows_halo4::H4ShadowCamera;
use blam_sim::render::render_lightmap_shadows_halo4::SLOPE_BIAS;
use blam_sim::render::render_lightmap_shadows_halo4::VSM;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{DepthConvention, MAT4_IDENTITY, Mat4};
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_layout, screen_quad};
use blam_render::render_methods::render_method_submit::node_rows;
use blam_render::render::render_lightmap_shadows::SHADOW_MAP_FORMAT;
use blam_render::render::render_lightmap_shadows::invert4;
use blam_render::render_methods::render_method_submit_reach::NodeMaps;
use blam_render::render_methods::render_method_submit_reach::mapped_pose;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::ClearValues;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use blam_shade::interface::texture_binding;

/// The object's depth mirror: drawn only by the generate stage.
pub const SELF_SHADOW_MIRROR: DrawableTags = DrawableTags::H4_SELF_SHADOW_MIRROR;
/// The apply's quad: drawn only by the apply stage.
pub const SELF_SHADOW_APPLY_TAGS: DrawableTags = DrawableTags::H4_SELF_SHADOW_APPLY;

pub const SELF_SHADOW_GENERATE: EntryName = EntryName("halo4_self_shadow_generate");
pub const SELF_SHADOW_APPLY: EntryName = EntryName("halo4_self_shadow_apply");

/// The variance targets' format: the GL preview's `RG32F`.
pub const SELF_SHADOW_VARIANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
/// The mask's: the GL preview's `RGBA8`.
pub const SELF_SHADOW_MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The four targets, in order: the mask (scene size), the depth map, the
/// horizontal blur, the vertical blur.
pub fn self_shadow_targets() -> Vec<TargetDesc> {
    let map = Some([SHADOW_SIDE; 2]);
    vec![
        TargetDesc { name: "halo4 self shadow mask", format: SELF_SHADOW_MASK_FORMAT, size: None },
        TargetDesc { name: "halo4 self shadow map", format: SHADOW_MAP_FORMAT, size: map },
        TargetDesc { name: "halo4 self shadow across", format: SELF_SHADOW_VARIANCE_FORMAT, size: map },
        TargetDesc { name: "halo4 self shadow variance", format: SELF_SHADOW_VARIANCE_FORMAT, size: map },
    ]
}

/// The generate's view: `camera`'s GL `View_Projection` (x and y across the
/// map, depth along the light into GL's [-1, 1]) with its depth turned into
/// this renderer's reversed `[0, 1]`: `z' = (w − z) / 2`, 1 at the light
/// plane. The view is the identity, so the matrix is the projection.
pub fn generate_view(camera: &H4ShadowCamera) -> View {
    let vp = &camera.view_projection;
    let projection: Mat4 = std::array::from_fn(|c| [vp[c * 4], vp[c * 4 + 1], 0.5 * (vp[c * 4 + 3] - vp[c * 4 + 2]), vp[c * 4 + 3]]);
    let side = camera.pixels.max(1) as u32;
    // Nothing the generate draws reads the eye.
    View { position: [0.0; 3], view: MAT4_IDENTITY, projection, size: [side; 2], forward: camera.direction, depth: DepthConvention::Direct }
}

/// The generate's vertex stage: the Halo 4 skinned vertex (position at
/// location 0, node indices and weights at theirs) through `rows / 3`
/// nodes of three rows each, placed by the instance, into the light's clip
/// space, `y = −y` as every renderer stage.
pub fn generate_source(rows: usize) -> String {
    let at = |semantic: &str| blam_shade::hlsl::wgpu_layout::attribute_location(semantic).expect("a semantic of the fixed table");
    let last = (rows / 3).max(1) - 1;
    format!(
        r"struct Draw {{
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    nodes: array<vec4<f32>, {rows}>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;

struct Record {{
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    fade: vec4<f32>,
    ids: vec4<u32>,
}};
@group(3) @binding(0) var<storage, read> records: array<Record>;

fn place(r: Record, p: vec3<f32>) -> vec3<f32> {{
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q));
}}

@vertex
fn vs_h4_self_shadow(@location(0) position: vec4<f32>, @location({indices}) indices: vec4<f32>, @location({weights}) weights: vec4<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{
    let q = vec4<f32>(position.xyz, 1.0);
    var p = vec3<f32>(0.0);
    for (var k = 0; k < 4; k++) {{
        let n = min(u32(max(indices[k], 0.0)), {last}u) * 3u;
        p += weights[k] * vec3<f32>(dot(draw.nodes[n], q), dot(draw.nodes[n + 1u], q), dot(draw.nodes[n + 2u], q));
    }}
    var c = draw.view_proj * vec4<f32>(place(records[i], p), 1.0);
    c.y = -c.y;
    return c;
}}
",
        indices = at("BLENDINDICES0"),
        weights = at("BLENDWEIGHT0"),
    )
}

/// The apply (module doc): a full-screen quad; the fragment stage the GL
/// preview's `shadow_apply.frag` with the map read as the level's apply
/// reads it (a bilinear read of the blurred moments at the map's texel).
pub fn apply_source() -> String {
    format!(
        r"struct Draw {{
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // The inverse of the GL preview's view_projection.
    inverse_view_proj: mat4x4<f32>,
    // The generate view's matrix (reversed depth, 1 at the light plane).
    shadow_view_proj: mat4x4<f32>,
    // xyz: the light's way back in the normal buffer's space; w: knockout.
    shadow_dir: vec4<f32>,
    // x: the normal test; y: the shadow alpha; zw: the fade.
    settings: vec4<f32>,
    vsm: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding({zbuffer}) var zbuffer: texture_2d<f32>;
@group(1) @binding({normals}) var normal_buffer: texture_2d<f32>;
@group(1) @binding({variance}) var variance: texture_2d<f32>;

@vertex
fn vs_h4_self_shadow_apply(@location(0) corner: vec2<f32>) -> @builtin(position) vec4<f32> {{
    return vec4<f32>(2.0 * corner.x - 1.0, 1.0 - 2.0 * corner.y, 0.0, 1.0);
}}

fn moments_at(p: vec2<f32>) -> vec2<f32> {{
    let side = {side};
    let q = p - vec2<f32>(0.5);
    let b = floor(q);
    let f = q - b;
    let lo = clamp(vec2<i32>(b), vec2<i32>(0), vec2<i32>(side - 1));
    let hi = clamp(vec2<i32>(b) + vec2<i32>(1), vec2<i32>(0), vec2<i32>(side - 1));
    let a = textureLoad(variance, vec2<i32>(lo.x, lo.y), 0).xy;
    let c = textureLoad(variance, vec2<i32>(hi.x, lo.y), 0).xy;
    let d = textureLoad(variance, vec2<i32>(lo.x, hi.y), 0).xy;
    let e = textureLoad(variance, vec2<i32>(hi.x, hi.y), 0).xy;
    return mix(mix(a, c, f.x), mix(d, e, f.x), f.y);
}}

@fragment
fn fs_h4_self_shadow_apply(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let pix = vec2<i32>(frag.xy);
    let depth = textureLoad(zbuffer, pix, 0).r;
    if (depth <= 0.0) {{
        discard;
    }}
    let size = vec2<f32>(textureDimensions(zbuffer));
    let h = draw.inverse_view_proj * vec4<f32>(frag.x / size.x * 2.0 - 1.0, frag.y / size.y * 2.0 - 1.0, 1.0 - 2.0 * depth, 1.0);
    let w = h.xyz / h.w;
    let s = draw.shadow_view_proj * vec4<f32>(w, 1.0);
    let c = s.xyz / s.w;
    if (abs(c.x) > 1.0 || abs(c.y) > 1.0 || c.z < 0.0 || c.z > 1.0) {{
        discard;
    }}
    let t = 1.0 - c.z;
    var falloff = max(t * draw.settings.z + draw.settings.w, 0.0);
    falloff = falloff * falloff / 2.25;
    var darkness = draw.settings.y * (1.0 - falloff);
    let expanded = textureLoad(normal_buffer, pix, 0).xy * 2.0 - 1.0;
    let f = dot(expanded, expanded);
    let normal = vec3<f32>(expanded * sqrt(max(4.0 - 4.0 * f, 0.0)), 1.0 - 2.0 * f);
    if (draw.settings.x > 0.5) {{
        darkness *= clamp(0.65 + dot(normal, draw.shadow_dir.xyz) * 5.0, 0.0, 1.0);
    }}
    var darken = 1.0;
    if (darkness > 0.001) {{
        let z = min(t, 0.99);
        let m = moments_at(vec2<f32>((c.x + 1.0) * 0.5, (c.y + 1.0) * 0.5) * f32({side}));
        var closer = 1.0;
        if (z > m.x) {{
            let spread = clamp(m.y - m.x * m.x + draw.vsm.x, 0.0, 1.0);
            let d2 = pow(z - m.x, draw.vsm.y);
            closer = pow(spread / (spread + d2), draw.vsm.z);
        }}
        darken = clamp(1.01 - darkness + closer * darkness, 0.0, 1.0);
        darken = darken * darken;
    }}
    return vec4<f32>(darken, draw.shadow_dir.w + darken, darken, 0.0);
}}
",
        zbuffer = texture_binding(0),
        normals = texture_binding(1),
        variance = texture_binding(2),
        side = SHADOW_SIDE as i32,
    )
}

/// The generate's state (`generate_shadow_depth`): depth tested and
/// written, no colour, back faces culled unless the preview shows both, GL's
/// `polygon_offset(SLOPE_BIAS, DEPTH_BIAS · 2^24)` negated for the map's
/// reversed depth (away from the light).
pub fn generate_state(show_backfaces: bool) -> PassState {
    PassState {
        depth_write: true,
        cull: if show_backfaces { CullKey::NONE } else { CullKey::BACK },
        bias: DepthBiasKey::new(-(DEPTH_BIAS * DEPTH_UNITS) as i32, -SLOPE_BIAS),
        ..PassState::default()
    }
}

/// The least of G and B kept (the GL preview's colour mask and min blend),
/// no depth, no culling (a screen quad).
pub fn apply_state() -> PassState {
    let least = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Min };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: least, alpha: least })); 4],
        depth_write: false,
        cull: CullKey::NONE,
        write_mask: [(wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8; 4],
        ..PassState::default()
    }
}

fn wgsl_stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() }
}

/// The object's depth from the light: its parts on the Halo 4 skinned
/// vertex, posed by the bake.
pub struct H4SelfShadowGenerate {
    layout: VertexLayoutId,
    vertex: ShaderStage,
    /// The node rows the stage holds (`3 ×` the material's node slots).
    rows: usize,
    pose: Mutex<Arc<Vec<[f32; 4]>>>,
    /// Each part's node map by (0, part), when the object is split.
    node_maps: Option<Arc<NodeMaps>>,
    /// [`generate_state`]'s.
    state: PassState,
}

impl H4SelfShadowGenerate {
    /// For the object mesh's `layout`, its materials' `slots` nodes, its
    /// parts' `node_maps`, both faces drawn when `show_backfaces`.
    pub fn new(layout: &VertexLayout, slots: usize, node_maps: Option<Arc<NodeMaps>>, show_backfaces: bool) -> Self {
        let rows = slots.max(1) * 3;
        let source: Arc<str> = Arc::from(generate_source(rows));
        Self {
            layout: layout.id(),
            vertex: wgsl_stage("halo4 self shadow generate", &source, "vs_h4_self_shadow"),
            rows,
            pose: Mutex::new(Arc::new(Vec::new())),
            node_maps,
            state: generate_state(show_backfaces),
        }
    }

    pub fn set_pose(&self, pose: Vec<[f32; 4]>) {
        *self.pose.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(pose);
    }
}

impl MaterialPasses for H4SelfShadowGenerate {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SELF_SHADOW_GENERATE).then(|| PassRef { vertex: self.vertex.id(), fragment: None, layout: self.layout, interface: None, state: self.state.clone() })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The nodes after the header: the part's own map of the pose when the
    /// object is split, the spare node still.
    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != SELF_SHADOW_GENERATE {
            return Vec::new();
        }
        let pose = self.pose.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let map = self.node_maps.as_deref().and_then(|maps| maps.get(&(0, draw.part)));
        let rows = match map {
            Some(map) => node_rows(self.rows, &mapped_pose(&pose, map), None),
            None => node_rows(self.rows, &pose, None),
        };
        rows.iter().flatten().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        (id == self.vertex.id()).then(|| self.vertex.clone())
    }
}

/// What the apply reads this frame: the inverse of the GL preview's
/// `view_projection` and the light's way back in the normal buffer's space.
#[derive(Debug, Clone, Copy)]
struct ApplyFrame {
    inverse_view_proj: Mat4,
    direction: [f32; 3],
}

/// The apply over the whole picture.
pub struct H4SelfShadowApply {
    vertex: ShaderStage,
    fragment: ShaderStage,
    /// The vertical blur's frame target.
    variance: TargetRef,
    shadow_view_proj: Mat4,
    normal_test: bool,
    frame: Mutex<Option<ApplyFrame>>,
}

impl H4SelfShadowApply {
    pub fn new(camera: &H4ShadowCamera, blob: bool, variance: TargetRef) -> Self {
        let source: Arc<str> = Arc::from(apply_source());
        Self {
            vertex: wgsl_stage("halo4 self shadow apply", &source, "vs_h4_self_shadow_apply"),
            fragment: wgsl_stage("halo4 self shadow apply", &source, "fs_h4_self_shadow_apply"),
            variance,
            shadow_view_proj: generate_view(camera).view_projection(),
            normal_test: !blob,
            frame: Mutex::new(None),
        }
    }

    /// The block after the header ([`apply_source`]'s `Draw`).
    fn values(&self, frame: &ApplyFrame) -> Vec<f32> {
        let d = frame.direction;
        let mut values: Vec<f32> = frame.inverse_view_proj.iter().flatten().chain(self.shadow_view_proj.iter().flatten()).copied().collect();
        // No level puts the object in no sun: knockout 0.
        values.extend([d[0], d[1], d[2], 0.0]);
        // `min(1, 2·fade)` with the fade byte full at a preview's framing.
        values.extend([if self.normal_test { 1.0 } else { 0.0 }, 1.0, FADE[0], FADE[1]]);
        values.extend([VSM[0], VSM[1], VSM[2], 0.0]);
        values
    }
}

impl MaterialPasses for H4SelfShadowApply {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SELF_SHADOW_APPLY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: screen_layout().id(), interface: None, state: apply_state() })
    }

    /// The scene depth, the normal buffer, the blurred moments (all read by
    /// `textureLoad`).
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(TargetRef::Depth, point), MaterialTexture::frame(NORMAL_TARGET, point), MaterialTexture::frame(self.variance, point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = draw;
        if entry != SELF_SHADOW_APPLY {
            return Vec::new();
        }
        let Some(frame) = *self.frame.lock().unwrap_or_else(PoisonError::into_inner) else { return Vec::new() };
        self.values(&frame).iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The lit passes' level answers with a self shadow: the mask by name.
#[cfg(test)]
pub struct SelfShadowMask {
    pub target: TargetRef,
}

#[cfg(test)]
impl H4LevelGlobals for SelfShadowMask {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        let _ = (name, view, instance);
        None
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        let _ = instance;
        (name == "ps_view_shadow_mask").then(|| MaterialTexture::frame(self.target, SamplerState::point_clamp()))
    }
}

/// `ps_bsp_lightmap_scale_constants` under the mask (the GL preview's
/// `lit_values`: the floor under the shadowed direct light).
pub const SHADOWED_LIGHTMAP_SCALE: [f32; 4] = [0.0, DIRECT_FLOOR, 0.0, 0.0];

/// The object's self shadow: its camera, materials, the scene places of its
/// mirror and quad, and the frame targets it draws through.
pub struct H4SelfShadow {
    pub camera: H4ShadowCamera,
    pub view: View,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub blob: bool,
    pub generate: Arc<H4SelfShadowGenerate>,
    pub apply: Arc<H4SelfShadowApply>,
    across: ShaderStage,
    down: ShaderStage,
    /// The first of [`self_shadow_targets`] in the frame's.
    pub base: u32,
    /// The mirror's and the quad's scene instances.
    pub mirror: u32,
    pub quad: u32,
}

impl H4SelfShadow {
    /// The shadow of `frame`'s object if it casts one: the GL preview's
    /// camera over its bounds, its targets from frame target `base`, the
    /// object mesh's `layout`, `slots` nodes and `node_maps`. The scene
    /// places are filled in by [`Self::place`].
    pub(in crate::app::model_preview) fn new(frame: &ModelGpuFrame, base: u32, layout: &VertexLayout, slots: usize, node_maps: Option<Arc<NodeMaps>>) -> Option<Self> {
        let caster = frame.preview.h4.shadow_caster?;
        let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        let radius = (0..3).map(|axis| (high[axis] - center[axis]).powi(2)).sum::<f32>().sqrt();
        let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, center, radius);
        let view = generate_view(&camera);
        Some(Self {
            camera,
            view,
            blob: caster.blob,
            generate: Arc::new(H4SelfShadowGenerate::new(layout, slots, node_maps, frame.show_backfaces)),
            apply: Arc::new(H4SelfShadowApply::new(&camera, caster.blob, TargetRef::Frame(base + 3))),
            across: wgsl_stage("halo4 self shadow across", &Arc::from(across_source()), "fs_across"),
            down: wgsl_stage("halo4 self shadow down", &Arc::from(down_source()), "fs_down"),
            base,
            mirror: 0,
            quad: 0,
        })
    }

    /// The mask's frame target.
    pub fn mask(&self) -> TargetRef {
        TargetRef::Frame(self.base)
    }

    fn target(&self, k: u32) -> TargetRef {
        TargetRef::Frame(self.base + k)
    }

    /// The mirror of the object mesh `object` (its buffers shared, every
    /// part drawn by `generate`), and the apply's quad drawn by `apply`. A
    /// part not of a caster (`casts`: [`H4Material::casts_shadow`] of the
    /// part's material) is marked transparent, so the generate stage (opaque
    /// parts only) leaves it out; the parts keep their places, which the
    /// node maps are keyed by.
    pub fn meshes(object: &MeshDesc, casts: &dyn Fn(MaterialId) -> bool, generate: MaterialId, apply: MaterialId) -> (MeshDesc, MeshDesc) {
        let mut mirror = object.clone();
        for part in &mut mirror.parts {
            if !casts(part.material) {
                part.kind = PartKind::Transparent;
            }
            part.material = generate;
        }
        (mirror, screen_quad(&[apply]))
    }

    /// Whether the object has a part to cast with: opaque, of a caster
    /// (`shadow_casters`; the GL preview draws no shadow without one).
    pub fn casts(object: &MeshDesc, casts: &dyn Fn(MaterialId) -> bool) -> bool {
        object.parts.iter().any(|part| matches!(part.kind, PartKind::Opaque) && casts(part.material))
    }

    /// [`H4Material::casts_shadow`] of `materials[id]` (the object
    /// scene's materials, by scene id).
    pub fn caster_of(materials: &[(usize, Arc<H4Material>)], id: MaterialId) -> bool {
        materials.get(id.0 as usize).is_some_and(|(_, material)| material.casts_shadow())
    }

    /// The mirror's and the quad's instances (meshes `mirror`, `quad`).
    pub fn instances(mirror: MeshId, quad: MeshId) -> [Instance; 2] {
        [Instance { tags: SELF_SHADOW_MIRROR, ..screen_instance(mirror) }, Instance { tags: SELF_SHADOW_APPLY_TAGS, ..screen_instance(quad) }]
    }

    /// Where the mirror and quad were placed.
    pub fn place(&mut self, mirror: u32, quad: u32) {
        self.mirror = mirror;
        self.quad = quad;
    }

    /// The full-screen shaders (the frame registers them).
    pub fn shaders(&self) -> Vec<ShaderStage> {
        vec![self.across.clone(), self.down.clone()]
    }

    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.generate.vertex.clone());
        cache.register(self.apply.vertex.clone());
        cache.register(self.apply.fragment.clone());
    }

    /// `frame`'s pose and camera.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        self.generate.set_pose(frame.bones.as_deref().cloned().unwrap_or_default());
        let vp = view_projection(&frame.camera);
        let columns: Mat4 = std::array::from_fn(|c| std::array::from_fn(|r| vp[c * 4 + r]));
        let inverse_view_proj = invert4(&columns).unwrap_or(MAT4_IDENTITY);
        let direction = self.camera.direction_in(&normal_axis(&camera_to_world(frame)));
        *self.apply.frame.lock().unwrap_or_else(PoisonError::into_inner) = Some(ApplyFrame { inverse_view_proj, direction });
    }

    /// The stages, between the albedo and the static lighting: the mask's
    /// clear, the generate (from the light, into its viewport), the two
    /// blurs, the apply.
    pub fn stages(&self) -> Vec<StageDesc> {
        let side = self.view.size[0];
        let mut out = vec![StageDesc {
            name: "halo4 self shadow mask",
            kind: StageKind::Clear,
            targets: TargetSet { color: vec![self.mask()], depth: None, inputs: Vec::new() },
            clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
            ..StageDesc::default()
        }];
        out.push(StageDesc {
            name: "halo4 self shadow generate",
            kind: StageKind::Draw,
            targets: TargetSet { color: Vec::new(), depth: Some(self.target(1)), inputs: Vec::new() },
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
            select: Select { tags: SELF_SHADOW_MIRROR, pass: PassFilter::Opaque },
            entry: SELF_SHADOW_GENERATE,
            view: Some(Arc::new(StageView { view: self.view, visible: Some(VisibleSet { instances: vec![(self.mirror, 1.0)], objects: Vec::new() }), viewport: Some([0, 0, side, side]) })),
            ..StageDesc::default()
        });
        for (name, shader, from, to) in [("halo4 self shadow across", &self.across, 1, 2), ("halo4 self shadow down", &self.down, 2, 3)] {
            out.push(StageDesc {
                name,
                kind: StageKind::FullScreen(shader.id()),
                targets: TargetSet { color: vec![self.target(to)], depth: None, inputs: vec![self.target(from)] },
                select: Select { tags: DrawableTags(0), pass: PassFilter::All },
                ..StageDesc::default()
            });
        }
        out.push(StageDesc {
            name: "halo4 self shadow apply",
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![self.mask()], depth: None, inputs: Vec::new() },
            select: Select { tags: SELF_SHADOW_APPLY_TAGS, pass: PassFilter::All },
            entry: SELF_SHADOW_APPLY,
            ..StageDesc::default()
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validates(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
    }

    /// The generate's depth is GL's turned over: 1 at the light plane (the
    /// sphere's top for a light from above), 0 at the far end, and `1 −
    /// depth` is GL's stored depth there; x and y are GL's. The control: a
    /// point below the box lies past 0.
    #[test]
    fn the_generate_view_is_the_gl_camera_reversed() {
        let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, [0.0, 0.0, 1.0], 1.0);
        let view = generate_view(&camera);
        let m = view.view_projection();
        let gl = |p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| (0..3).map(|a| camera.view_projection[a * 4 + r] * p[a]).sum::<f32>() + camera.view_projection[12 + r]) };
        let ours = |p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| (0..3).map(|a| m[a][r] * p[a]).sum::<f32>() + m[3][r]) };
        let top = [0.3, -0.2, 2.0];
        assert!((ours(top)[2] - 1.0).abs() < 1e-5, "{:?}", ours(top));
        for p in [top, [0.1, 0.4, 0.5], [0.0, 0.0, -0.4]] {
            let (a, b) = (gl(p), ours(p));
            assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5);
            assert!(((1.0 - b[2]) - (a[2] * 0.5 + 0.5)).abs() < 1e-5, "{a:?} {b:?}");
        }
        assert!(ours([0.0, 0.0, -3.0])[2] < 0.0);
        assert_eq!(view.size, [camera.pixels as u32; 2]);
        assert_eq!(view.depth, DepthConvention::Direct);
    }

    /// Both stages parse and validate; the generate's node count and the
    /// vertex's locations are written in, and another node count is another
    /// stage (the control).
    #[test]
    fn the_self_shadow_stages_validate() {
        let source = generate_source(70 * 3);
        validates(&source);
        assert!(source.contains("array<vec4<f32>, 210>") && source.contains("69u"), "{source}");
        assert_ne!(generate_source(64 * 3), source);
        validates(&apply_source());
        validates(&across_source());
        validates(&down_source());
    }

    /// The stage order and targets: the mask cleared white, the generate
    /// into the map from its own view and viewport, the blurs map → across
    /// → variance, the apply into the mask; the apply keeps only G and B, at
    /// their least.
    #[test]
    fn the_self_shadow_draws_between_its_targets_in_order() {
        let camera = H4ShadowCamera::new(H4ShadowCamera::DOWN, [0.0; 3], 1.0);
        let view = generate_view(&camera);
        let layout = super::super::materials::h4_skinned_layout();
        let shadow = H4SelfShadow {
            camera,
            view,
            blob: false,
            generate: Arc::new(H4SelfShadowGenerate::new(&layout, 70, None, false)),
            apply: Arc::new(H4SelfShadowApply::new(&camera, false, TargetRef::Frame(5))),
            across: wgsl_stage("a", &Arc::from(across_source()), "fs_across"),
            down: wgsl_stage("d", &Arc::from(down_source()), "fs_down"),
            base: 2,
            mirror: 3,
            quad: 4,
        };
        let stages = shadow.stages();
        let names: Vec<_> = stages.iter().map(|s| s.name).collect();
        assert_eq!(names, ["halo4 self shadow mask", "halo4 self shadow generate", "halo4 self shadow across", "halo4 self shadow down", "halo4 self shadow apply"]);
        assert_eq!(stages[0].clear.as_ref().and_then(|c| c.color), Some([1.0; 4]));
        assert_eq!(stages[1].targets.depth, Some(TargetRef::Frame(3)));
        let own = stages[1].view.as_ref().expect("the light's view");
        assert_eq!(own.viewport, Some([0, 0, SHADOW_SIDE, SHADOW_SIDE]));
        assert_eq!(own.visible.as_ref().map(|v| v.instances.clone()), Some(vec![(3, 1.0)]));
        assert_eq!((stages[2].targets.inputs.clone(), stages[2].targets.color.clone()), (vec![TargetRef::Frame(3)], vec![TargetRef::Frame(4)]));
        assert_eq!((stages[3].targets.inputs.clone(), stages[3].targets.color.clone()), (vec![TargetRef::Frame(4)], vec![TargetRef::Frame(5)]));
        assert_eq!(stages[4].targets.color, [TargetRef::Frame(2)]);
        let state = apply_state();
        assert_eq!(state.write_mask[0], (wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8);
        assert_eq!(camera.pixels as u32, SHADOW_SIDE, "the GL preview's map is the level's side");
        assert_eq!(self_shadow_targets()[0].size, None);
    }

    /// The generate's state is the GL preview's `generate_shadow_depth`:
    /// back faces culled unless shown, biased away from the light by both
    /// of GL's terms, `−(1e-4 · 2^24)` and `−1.414`. The control: Halo 3's
    /// level generate state (the slope alone, nothing culled) differs.
    #[test]
    fn the_generate_state_is_the_gl_previews() {
        let state = generate_state(false);
        let bias = state.bias.state();
        assert_eq!(bias.constant, -1677);
        assert!((bias.slope_scale + 1.414).abs() < 1e-6);
        assert_eq!(state.cull, CullKey::BACK);
        assert_eq!(generate_state(true).cull, CullKey::NONE);
        assert!(state.depth_write);
        assert_ne!(blam_render::render::render_lightmap_shadows::shadow_generate_state(), state);
    }

    /// Only casters' parts reach the generate: a part of a material without
    /// `shadow_generate` is marked transparent (left out by the opaque-only
    /// stage) and keeps its place, every part drawn by the generate. The
    /// control: with every material a caster, no part is marked.
    #[test]
    fn only_casters_reach_the_generate() {
        use blam_render::render::render_mesh::MeshPart;
        let mut object = screen_quad(&[MaterialId(0)]);
        let second = MeshPart { material: MaterialId(1), ..object.parts[0].clone() };
        object.parts.push(second);
        let (mirror, _) = H4SelfShadow::meshes(&object, &|id| id == MaterialId(0), MaterialId(7), MaterialId(8));
        assert_eq!(mirror.parts.len(), 2, "places kept for the node maps");
        assert!(matches!(mirror.parts[0].kind, PartKind::Opaque));
        assert!(matches!(mirror.parts[1].kind, PartKind::Transparent));
        assert!(mirror.parts.iter().all(|part| part.material == MaterialId(7)));
        assert!(H4SelfShadow::casts(&object, &|id| id == MaterialId(1)));
        assert!(!H4SelfShadow::casts(&object, &|_| false));
        let (all, _) = H4SelfShadow::meshes(&object, &|_| true, MaterialId(7), MaterialId(8));
        assert!(all.parts.iter().all(|part| matches!(part.kind, PartKind::Opaque)));
    }

    /// The lit passes read the mask by its name alone (the control: another
    /// engine texture is not answered).
    #[test]
    fn the_mask_is_answered_by_name() {
        let mask = SelfShadowMask { target: TargetRef::Frame(2) };
        assert_eq!(mask.texture("ps_view_shadow_mask", None).and_then(|t| t.frame_target()), Some(TargetRef::Frame(2)));
        assert!(mask.texture("ps_view_albedo", None).is_none());
    }
}
