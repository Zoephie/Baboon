//! The object preview's own look on the wgpu renderer: what the GL preview
//! draws with its shared program (`renderer/shaders/model.{vert,frag}`,
//! `RenderCore::begin_drawing`, `draw_batches`, `draw_wireframe`,
//! `draw_overlays`, `draw_material_highlight`), as a [`Scene`] built from a
//! [`ModelGpuFrame`] and a [`FrameDesc`]. Owned by SW-2.
//!
//! It is the whole frame when no game shades the object (Game Shaders off,
//! Solid, Textured, Wireframe, and models of no game such as Chimp's
//! standalone mesh): [`plain_object_frame`]. Its helpers (the wireframe
//! overlay, collision and physics overlays, the Material Editor's hover
//! highlight) also go after a game's object frame: [`helper_stages`], with
//! [`PlainObjectScene::merge_into`] putting their instances in the game's
//! scene.
//!
//! As GL, the frame writes the LDR target directly: the shared program's
//! fragment writes gamma values (`to_srgb`) into the framebuffer, with no
//! HDR target and no encode. Depth is the renderer's reversed depth: GL's
//! `LESS` is `Greater` here, `LEQUAL` is `GreaterEqual`, and each polygon
//! offset is negated.
//!
//! The stages, in `ModelGlRenderer::paint`'s order (plain path):
//!
//! 1. **clear** to `frame.background` (`paint_model_gl`'s clear).
//! 2. **grid** (`begin_drawing`): the ground lines, depth tested and written.
//! 3. **shaded** (`PlainRender::shade` → `draw_slot_batches`): every visible
//!    batch through the shared program, lit by the preview's rig, its slots
//!    sampled when the frame's textures are resolved.
//! 4. **wireframe** (`draw_wireframe`): the batches' edges in the wire colour
//!    (an overlay batch in its own), `LEQUAL`.
//! 5. **overlays** (`draw_overlays`): collision and physics, depth laid with a
//!    polygon offset, faces at half strength, then their edges.
//! 6. **highlight** (`draw_material_highlight`): the hovered material over
//!    the finished picture, on depth of its own: depth, an amber fill at
//!    0.45, white edges.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, Weak};

use super::desc::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetRef, TargetSet};
use crate::app::model_preview::common::palette::material_color;
use crate::app::model_preview::data::{BatchOutline, ModelPreviewLayer, RenderModelPreviewBatch, RenderModelPreviewVertex};
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::common::bytes::model_draw_range;
use crate::app::model_preview::materials::mip_below;
use crate::app::model_preview::materials::DetailComposition;
use crate::app::model_preview::materials::DetailFunction;
use crate::app::model_preview::materials::SLOT_COUNT;
use blam_sim::bitmaps::bitmap_texels::TextureImage;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::cache::textures::{OwnedTexture, TextureKey, TextureSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CompareKey, CullKey, DepthBiasKey, PolygonKey};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, Filter, PassState, SamplerState, ShaderId, TextureKind};
use crate::app::model_preview::next::scene::material::MaterialTexture;
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
use blam_sim::math::bounds::Aabb;
use crate::app::model_preview::next::scene::DrawContext;
use crate::app::model_preview::next::scene::DrawableTags;
use crate::app::model_preview::next::scene::EntryName;
use crate::app::model_preview::next::scene::FadeRange;
use crate::app::model_preview::next::scene::Instance;
use crate::app::model_preview::next::scene::InstanceLighting;
use crate::app::model_preview::next::scene::MaterialEntry;
use crate::app::model_preview::next::scene::MaterialId;
use crate::app::model_preview::next::scene::MaterialPasses;
use crate::app::model_preview::next::scene::MeshDesc;
use crate::app::model_preview::next::scene::MeshEntry;
use crate::app::model_preview::next::scene::MeshId;
use crate::app::model_preview::next::scene::MeshPart;
use crate::app::model_preview::next::scene::PartKind;
use crate::app::model_preview::next::scene::PassRef;
use crate::app::model_preview::next::scene::PickId;
use crate::app::model_preview::next::scene::Scene;
use crate::app::model_preview::next::scene::StorageData;
use crate::app::model_preview::next::scene::VertexKind;
use crate::app::model_preview::next::scene::VertexLayout;
use crate::app::model_preview::next::scene::VisibleSet;
use crate::app::model_preview::common::grid::{HIGHLIGHT_FILL_OPACITY, OVERLAY_FACE_OPACITY, background_is_dark, grid_line_color, grid_line_vertices};

/// The model's visible batches.
pub const PLAIN_MODEL: DrawableTags = DrawableTags::PLAIN_MODEL;
/// The collision and physics batches drawn over the model.
pub const PLAIN_OVERLAY: DrawableTags = DrawableTags::PLAIN_OVERLAY;
/// The Material Editor's hovered material.
pub const PLAIN_HIGHLIGHT: DrawableTags = DrawableTags::PLAIN_HIGHLIGHT;
/// The ground grid.
pub const PLAIN_GRID: DrawableTags = DrawableTags::PLAIN_GRID;

/// The shared program's shaded draw (`draw_slot_batches`, `u_unlit` 0).
pub const SHADED: EntryName = EntryName("plain_object_shaded");
/// Edges, flat (`draw_wireframe`, and the overlays' edges).
pub const WIRE: EntryName = EntryName("plain_object_wire");
/// The overlays' depth, a polygon offset behind their edges.
pub const OVERLAY_DEPTH: EntryName = EntryName("plain_object_overlay_depth");
/// The overlays' faces at [`OVERLAY_FACE_OPACITY`], lit.
pub const OVERLAY_FACE: EntryName = EntryName("plain_object_overlay_face");
/// The highlight's own depth.
pub const HIGHLIGHT_DEPTH: EntryName = EntryName("plain_object_highlight_depth");
/// The highlight's amber fill at [`HIGHLIGHT_FILL_OPACITY`].
pub const HIGHLIGHT_FILL: EntryName = EntryName("plain_object_highlight_fill");
/// The highlight's white edges.
pub const HIGHLIGHT_EDGE: EntryName = EntryName("plain_object_highlight_edge");
/// The ground grid's lines.
pub const GRID: EntryName = EntryName("plain_object_grid");

/// `draw_material_highlight`'s fill: fixed, so it reads the same over every background.
const HIGHLIGHT_FILL_COLOUR: [u8; 3] = [255, 176, 32];
/// `draw_material_highlight`'s edges.
const HIGHLIGHT_EDGE_COLOUR: [u8; 3] = [255, 255, 255];
/// `draw_batches`' wire colour over a dark background.
const WIRE_ON_DARK: [u8; 3] = [190, 205, 215];
/// `draw_batches`' wire colour over a light background.
const WIRE_ON_LIGHT: [u8; 3] = [38, 55, 65];
/// `begin_drawing`'s world X axis.
const GRID_X_AXIS: [f32; 3] = [0.72, 0.42, 0.42];
/// `begin_drawing`'s world Y axis.
const GRID_Y_AXIS: [f32; 3] = [0.42, 0.62, 0.42];

/// Bytes of one [`object_layout`] vertex: `RenderModelPreviewVertex` whole.
pub const OBJECT_STRIDE: u32 = 88;

/// `model.vert`'s attributes, as the preview's vertex holds them: position
/// (0), normal (1), texture coordinate (2), tangent (3), binormal (4), node
/// indices (5, as floats) and node weights (6). 88 bytes.
pub fn object_layout() -> VertexLayout {
    let attribute = |location, format, offset| VertexAttribute { location, format, offset };
    VertexLayout {
        stride: OBJECT_STRIDE,
        attributes: vec![
            attribute(0, VertexFormat::Float32x3, 0),
            attribute(1, VertexFormat::Float32x3, 12),
            attribute(2, VertexFormat::Float32x2, 24),
            attribute(3, VertexFormat::Float32x3, 32),
            attribute(4, VertexFormat::Float32x3, 44),
            attribute(5, VertexFormat::Float32x4, 56),
            attribute(6, VertexFormat::Float32x4, 72),
        ],
    }
}

/// `model.vert` and `model.frag` in WGSL. Group 0: the executor's 96-byte
/// header, then the view's normal rotation and the GL uniforms; group 1: the
/// six slots (`TextureSlot` order, texture `i` at binding `2i`, its sampler
/// at `2i + 1`); group 2: the pose's rows (`u_bones`); group 3: the records.
pub const PLAIN_OBJECT_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up).
    params: vec4<f32>,
    // The view's rotation (`rotate_view`), its columns.
    rotation0: vec4<f32>,
    rotation1: vec4<f32>,
    rotation2: vec4<f32>,
    have_a: vec4<f32>,
    have_b: vec4<f32>,
    uv_scale_a: vec4<f32>,
    uv_scale_b: vec4<f32>,
    uv_scale_c: vec4<f32>,
    detail: vec4<f32>,
    base_color: vec4<f32>,
    // x: u_unlit, y: u_shaded, z: u_animated.
    flags: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var t_base: texture_2d<f32>;
@group(1) @binding(1) var s_base: sampler;
@group(1) @binding(2) var t_detail: texture_2d<f32>;
@group(1) @binding(3) var s_detail: sampler;
@group(1) @binding(4) var t_bump: texture_2d<f32>;
@group(1) @binding(5) var s_bump: sampler;
@group(1) @binding(6) var t_bump_detail: texture_2d<f32>;
@group(1) @binding(7) var s_bump_detail: sampler;
@group(1) @binding(8) var t_alpha: texture_2d<f32>;
@group(1) @binding(9) var s_alpha: sampler;
@group(1) @binding(10) var t_multipurpose: texture_2d<f32>;
@group(1) @binding(11) var s_multipurpose: sampler;
@group(2) @binding(0) var<storage, read> bones: array<vec4<f32>>;

struct Record {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    fade: vec4<f32>,
    ids: vec4<u32>,
};
@group(3) @binding(0) var<storage, read> records: array<Record>;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texcoord: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) binormal: vec3<f32>,
    @location(5) node_indices: vec4<f32>,
    @location(6) node_weights: vec4<f32>,
};

struct VsOut {
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) binormal: vec3<f32>,
};

fn rotate_view(v: vec3<f32>) -> vec3<f32> {
    return draw.rotation0.xyz * v.x + draw.rotation1.xyz * v.y + draw.rotation2.xyz * v.z;
}

fn bone_row(index: i32) -> vec4<f32> {
    if (index < 0 || index >= i32(arrayLength(&bones))) {
        return vec4<f32>(0.0);
    }
    return bones[index];
}

struct Skinned {
    position: vec3<f32>,
    normal: vec3<f32>,
    tangent: vec3<f32>,
    binormal: vec3<f32>,
};

// `skin_influence`.
fn skin_influence(s: ptr<function, Skinned>, index_f: f32, weight: f32, point_h: vec4<f32>, n: vec3<f32>, t: vec3<f32>, b: vec3<f32>) {
    if (weight <= 0.0) {
        return;
    }
    let base = i32(index_f + 0.5) * 3;
    let r0 = bone_row(base);
    let r1 = bone_row(base + 1);
    let r2 = bone_row(base + 2);
    (*s).position += weight * vec3<f32>(dot(r0, point_h), dot(r1, point_h), dot(r2, point_h));
    (*s).normal += weight * vec3<f32>(dot(r0.xyz, n), dot(r1.xyz, n), dot(r2.xyz, n));
    (*s).tangent += weight * vec3<f32>(dot(r0.xyz, t), dot(r1.xyz, t), dot(r2.xyz, t));
    (*s).binormal += weight * vec3<f32>(dot(r0.xyz, b), dot(r1.xyz, b), dot(r2.xyz, b));
}

@vertex
fn vs_main(v: VsIn, @builtin(instance_index) instance: u32) -> VsOut {
    // `skinned_pose`.
    var position = v.position;
    var normal_in = v.normal;
    var tangent_in = v.tangent;
    var binormal_in = v.binormal;
    let weight_total = v.node_weights.x + v.node_weights.y + v.node_weights.z + v.node_weights.w;
    if (draw.flags.z > 0.5 && weight_total > 0.0001) {
        let point_h = vec4<f32>(v.position, 1.0);
        var s = Skinned(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0));
        skin_influence(&s, v.node_indices.x, v.node_weights.x, point_h, v.normal, v.tangent, v.binormal);
        skin_influence(&s, v.node_indices.y, v.node_weights.y, point_h, v.normal, v.tangent, v.binormal);
        skin_influence(&s, v.node_indices.z, v.node_weights.z, point_h, v.normal, v.tangent, v.binormal);
        skin_influence(&s, v.node_indices.w, v.node_weights.w, point_h, v.normal, v.tangent, v.binormal);
        position = s.position / weight_total;
        normal_in = s.normal;
        tangent_in = s.tangent;
        binormal_in = s.binormal;
    }
    let r = records[instance];
    let q = vec4<f32>(position, 1.0);
    let world = vec3<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q));
    var clip = draw.view_proj * vec4<f32>(world, 1.0);
    if (draw.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    let placed = vec3<f32>(dot(r.row0.xyz, normal_in), dot(r.row1.xyz, normal_in), dot(r.row2.xyz, normal_in));
    var source_normal = vec3<f32>(0.0, 0.0, 1.0);
    if (length(placed) > 0.0001) {
        source_normal = normalize(placed);
    }
    var out: VsOut;
    out.clip = clip;
    out.uv = v.texcoord;
    out.normal = rotate_view(source_normal);
    out.tangent = rotate_view(vec3<f32>(dot(r.row0.xyz, tangent_in), dot(r.row1.xyz, tangent_in), dot(r.row2.xyz, tangent_in)));
    out.binormal = rotate_view(vec3<f32>(dot(r.row0.xyz, binormal_in), dot(r.row1.xyz, binormal_in), dot(r.row2.xyz, binormal_in)));
    return out;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(c, vec3<f32>(2.2));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

// The six slots, sampled up front: WGSL samples only in uniform control
// flow, where `model.frag` samples inside its branches.
struct Samples {
    base: vec4<f32>,
    detail: vec4<f32>,
    bump: vec4<f32>,
    bump_detail: vec4<f32>,
    alpha: vec4<f32>,
    multipurpose: vec4<f32>,
};

// `model.frag`'s main.
fn shade(i: VsOut, shaded: bool, s: Samples) -> vec4<f32> {
    var albedo = draw.base_color.rgb;
    if (shaded) {
        if (draw.have_b.x > 0.5 && s.alpha.a < 0.5) {
            discard;
        }
        if (draw.have_a.x > 0.5) {
            albedo = to_linear(s.base.rgb);
        }
        if (draw.have_a.y > 0.5) {
            let detail = s.detail.rgb;
            if (draw.detail.x < 0.5) {
                albedo = clamp(albedo * to_linear(detail) * 2.0, vec3<f32>(0.0), vec3<f32>(1.0));
            } else {
                var mask = 1.0;
                if (draw.detail.y > 0.5 && draw.have_b.y > 0.5) {
                    var mp = s.multipurpose;
                    if (draw.detail.z > 0.5) {
                        mp = mp.agrb;
                    }
                    let k = draw.detail.y;
                    let channel = select(select(select(mp.r, mp.a, k < 6.5), mp.g, k < 4.5), mp.b, k < 2.5);
                    mask = select(channel, 1.0 - channel, (k % 2.0) > 0.5);
                }
                let neutral = select(vec3<f32>(0.5), vec3<f32>(1.0), draw.detail.x > 1.5 && draw.detail.x < 2.5);
                let d = mix(neutral, detail, vec3<f32>(mask));
                let base = to_srgb(albedo);
                var combined = base + 2.0 * d - 1.0;
                if (draw.detail.x < 1.5) {
                    combined = base * d * 2.0;
                } else if (draw.detail.x < 2.5) {
                    combined = base * d;
                }
                albedo = to_linear(clamp(combined, vec3<f32>(0.0), vec3<f32>(1.0)));
            }
        }
    }
    var normal = normalize(i.normal);
    if (shaded && (draw.have_a.z > 0.5 || draw.have_a.w > 0.5)) {
        if (length(i.tangent) > 0.0001 && length(i.binormal) > 0.0001) {
            let t = normalize(i.tangent);
            let b = normalize(i.binormal);
            var tn = vec3<f32>(0.0, 0.0, 1.0);
            if (draw.have_a.z > 0.5) {
                let sampled = s.bump.xy * (255.0 / 127.0) - (128.0 / 127.0);
                tn = vec3<f32>(sampled, sqrt(1.0 - min(dot(sampled, sampled), 1.0)));
            }
            if (draw.have_a.w > 0.5) {
                let dn = s.bump_detail.xy * (255.0 / 127.0) - (128.0 / 127.0);
                tn = vec3<f32>(tn.xy + dn, tn.z);
            }
            tn = normalize(tn);
            normal = normalize(t * tn.x + b * tn.y + normal * tn.z);
        }
    }
    let key = max(dot(normal, normalize(vec3<f32>(-0.35, -0.55, 0.76))), 0.0);
    let fill = max(dot(normal, normalize(vec3<f32>(0.72, 0.22, 0.36))), 0.0);
    let rim = pow(clamp(1.0 - abs(normal.y), 0.0, 1.0), 2.0);
    let overhead = clamp(normal.z * 0.5 + 0.5, 0.0, 1.0);
    let light = clamp(0.42 + key * 0.46 + fill * 0.16 + rim * 0.10 + overhead * 0.08, 0.32, 1.22);
    let lit = albedo * light + vec3<f32>(key * key * (22.0 / 255.0));
    let flat_color = select(draw.base_color.rgb, to_srgb(albedo), shaded);
    return vec4<f32>(mix(to_srgb(lit), flat_color, vec3<f32>(draw.flags.x)), 1.0);
}

@fragment
fn fs_shaded(i: VsOut) -> @location(0) vec4<f32> {
    var s: Samples;
    s.base = textureSample(t_base, s_base, i.uv * draw.uv_scale_a.xy);
    s.detail = textureSample(t_detail, s_detail, i.uv * draw.uv_scale_a.zw);
    s.bump = textureSample(t_bump, s_bump, i.uv * draw.uv_scale_b.xy);
    s.bump_detail = textureSample(t_bump_detail, s_bump_detail, i.uv * draw.uv_scale_b.zw);
    s.alpha = textureSample(t_alpha, s_alpha, i.uv * draw.uv_scale_c.xy);
    s.multipurpose = textureSample(t_multipurpose, s_multipurpose, i.uv * draw.uv_scale_c.zw);
    return shade(i, draw.flags.y > 0.5, s);
}

@fragment
fn fs_flat(i: VsOut) -> @location(0) vec4<f32> {
    let zero = vec4<f32>(0.0);
    return shade(i, false, Samples(zero, zero, zero, zero, zero, zero));
}

@fragment
fn fs_depth() {
}
"#;

static SOURCE: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(PLAIN_OBJECT_WGSL));

fn stage_of(entry: &str) -> ShaderStage {
    ShaderStage { label: "plain object", source: StageSource::Wgsl(SOURCE.clone()), entry: entry.to_owned() }
}

/// The shader entry points, hashed once.
struct Ids {
    vertex: ShaderId,
    shaded: ShaderId,
    flat: ShaderId,
    depth: ShaderId,
}

static IDS: LazyLock<Ids> = LazyLock::new(|| Ids {
    vertex: stage_of("vs_main").id(),
    shaded: stage_of("fs_shaded").id(),
    flat: stage_of("fs_flat").id(),
    depth: stage_of("fs_depth").id(),
});

/// The stage an id names, for the executor to register.
fn stage_named(id: ShaderId) -> Option<ShaderStage> {
    [("vs_main", IDS.vertex), ("fs_shaded", IDS.shaded), ("fs_flat", IDS.flat), ("fs_depth", IDS.depth)]
        .into_iter()
        .find(|(_, known)| *known == id)
        .map(|(entry, _)| stage_of(entry))
}

/// `TextureKey` tags of the slot images (no tag path has angle brackets).
const IMAGE_TAG: &str = "<plain object image>";
const WHITE_TAG: &str = "<plain object white>";

/// Each decoded image's key, by identity: an image keeps its key while it
/// lives (the Material Editor's re-resolve hands unchanged maps the same
/// decode, so they are not uploaded again), and a new image never takes a
/// dead one's. The weak reference keeps the address from being reused while
/// its entry stands; dead entries are pruned as the map grows.
struct ImageKeys {
    by_address: HashMap<usize, (Weak<blam_sim::bitmaps::bitmap_texels::Texels>, u32)>,
    next: u32,
    pruned_at: usize,
}

static IMAGE_KEYS: LazyLock<Mutex<ImageKeys>> = LazyLock::new(|| Mutex::new(ImageKeys { by_address: HashMap::new(), next: 0, pruned_at: 0 }));

/// `rgba`'s texture key ([`ImageKeys`]).
fn image_key(rgba: &Arc<blam_sim::bitmaps::bitmap_texels::Texels>) -> TextureKey {
    let mut keys = IMAGE_KEYS.lock().unwrap_or_else(PoisonError::into_inner);
    let address = Arc::as_ptr(rgba) as usize;
    let known = keys.by_address.get(&address).and_then(|(weak, id)| weak.upgrade().filter(|live| Arc::ptr_eq(live, rgba)).map(|_| *id));
    let id = match known {
        Some(id) => id,
        None => {
            let id = keys.next;
            keys.next = keys.next.wrapping_add(1);
            keys.by_address.insert(address, (Arc::downgrade(rgba), id));
            id
        }
    };
    if keys.by_address.len() > keys.pruned_at * 2 + 64 {
        keys.by_address.retain(|_, (weak, _)| weak.strong_count() > 0);
        keys.pruned_at = keys.by_address.len();
    }
    TextureKey::new(IMAGE_TAG, id)
}

/// The tag of a slot image's texture whose generated levels break exact
/// halves down ([`SlotTies::Down`]): another texture than the same image's
/// drawn one.
const IMAGE_DOWN_TAG: &str = "<plain object image, ties down>";

/// How a slot image's generated levels break a box sum that falls exactly
/// on a half. The look draws [`SlotTies::Up`] (`mip_below`, the CPU chain
/// `materials::generated_mips` builds); `Down` is the gate's measure of
/// how much of a difference the chain carries (the GL slot upload's
/// `glGenerateMipmap` breaks ties by the driver's own rule, which no rule
/// reproduces: notes-lv-2-halo2.md, "mip hypothesis measured").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotTies {
    Up,
    #[cfg_attr(not(test), allow(dead_code))]
    Down,
}

/// `level` box-filtered to the next level by `ties`: [`mip_below`], or its
/// rule with halves rounded down (`(sum + 1) / 4`).
fn slot_level_below(level: &[u8], width: usize, height: usize, ties: SlotTies) -> (Vec<u8>, usize, usize) {
    if ties == SlotTies::Up {
        return mip_below(level, width, height);
    }
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let ys = [(2 * y).min(height - 1), (2 * y + 1).min(height - 1)];
        for x in 0..w {
            let xs = [(2 * x).min(width - 1), (2 * x + 1).min(width - 1)];
            for channel in 0..4 {
                let sum: u32 = ys.iter().flat_map(|&sy| xs.iter().map(move |&sx| u32::from(level[(sy * width + sx) * 4 + channel]))).sum();
                out[(y * w + x) * 4 + channel] = ((sum + 1) / 4) as u8;
            }
        }
    }
    (out, w, h)
}

/// A slot's image with the levels its bitmap stores (MIP-RULE), or, for an
/// image no bitmap stores, a generated chain down to 1×1 by [`SlotTies`]
/// (drawn: [`mip_below`], the rule `materials::generated_mips` builds
/// by).
struct SlotImage(TextureImage, SlotTies);

impl TextureSource for SlotImage {
    fn load(&self) -> Result<OwnedTexture, String> {
        let (image, ties) = (&self.0, self.1);
        let (width, height) = (image.width, image.height);
        if width == 0 || height == 0 || !image.whole() {
            return Err(format!("a {width} × {height} slot image holds {} bytes", image.rgba.len()));
        }
        let mut level = image.rgba[..width * height * 4].to_vec();
        let mut bytes = Vec::with_capacity(level.len() * 4 / 3 + 4);
        bytes.extend_from_slice(&level);
        let (mut w, mut h, mut mips) = (width, height, 1u32);
        // MIP-RULE: a slot map decoded from a bitmap takes the levels the
        // bitmap stores (`materials::stored_levels`, found by its texels), as
        // the GL slot upload (`upload_dx9_image`) and the game do; the chain
        // below only for an image no bitmap stores.
        let top = blam_sim::bitmaps::bitmap_images::Image::Flat(image.clone());
        if let Some(levels) = crate::app::model_preview::materials::upload_levels(&top, None) {
            for level in levels.iter() {
                if let blam_sim::bitmaps::bitmap_images::Image::Flat(level) = level {
                    bytes.extend_from_slice(&level.rgba[..level.width * level.height * 4]);
                    mips += 1;
                }
            }
            w = 1;
            h = 1;
        }
        while w > 1 || h > 1 {
            let (next, next_w, next_h) = slot_level_below(&level, w, h, ties);
            bytes.extend_from_slice(&next);
            (level, w, h) = (next, next_w, next_h);
            mips += 1;
        }
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: TextureKind::D2,
            width: width as u32,
            height: height as u32,
            mips,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            bytes,
        })
    }
}

/// The 1×1 texture an absent slot binds (`RenderCore::placeholder`); its
/// `have` flag is 0, so it is never read.
struct White;

impl TextureSource for White {
    fn load(&self) -> Result<OwnedTexture, String> {
        Ok(OwnedTexture::Raw {
            format: wgpu::TextureFormat::Rgba8Unorm,
            kind: TextureKind::D2,
            width: 1,
            height: 1,
            mips: 1,
            order: blam_tags::bitmap::SubresourceOrder::ChainMajor,
            bytes: vec![255; 4],
        })
    }
}

/// A slot's sampler: `upload_image`'s trilinear filter and its wrap per axis.
fn slot_sampler(image: &TextureImage) -> SamplerState {
    let wrap = |repeat: bool| if repeat { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
    SamplerState { address: [wrap(image.repeat_x), wrap(image.repeat_y), wgpu::AddressMode::ClampToEdge], filter: Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// What every material of one scene reads of the frame now, set at build
/// and by [`PlainObjectScene::bake`]: the pose (`u_bones`, `u_animated`),
/// Render Backfaces, and the colours the background picks (the wire's, the
/// grid's minor lines), so a camera, pose, theme or backfaces change needs
/// no rebuild.
struct Live {
    bones: StorageData,
    animated: bool,
    backfaces: bool,
    wire: [f32; 3],
    grid: [f32; 3],
}

impl Live {
    fn of(frame: &ModelGpuFrame) -> Self {
        let wire = unit(if background_is_dark(frame.background) { WIRE_ON_DARK } else { WIRE_ON_LIGHT });
        Self { backfaces: frame.show_backfaces, wire, grid: grid_line_color(frame.background), ..Self::posed(frame.bones.as_deref()) }
    }

    /// The pose of `rows` (none: at rest), over a dark background, back
    /// faces culled.
    fn posed(rows: Option<&Vec<[f32; 4]>>) -> Self {
        let (bones, animated) = match rows.filter(|rows| !rows.is_empty()) {
            Some(rows) => (rows.iter().flatten().flat_map(|value| value.to_le_bytes()).collect(), true),
            // One row, never read: the storage group still binds a buffer.
            None => (vec![0u8; 16], false),
        };
        Self { bones: StorageData::new(Arc::from(bones)), animated, backfaces: false, wire: unit(WIRE_ON_DARK), grid: [0.0; 3] }
    }
}

/// A colour a material draws in: its own, or one the background picks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tone {
    Fixed([f32; 3]),
    /// `draw_batches`' wire colour for the background.
    Wire,
    /// `grid_line_color` of the background.
    GridLine,
}

/// What a material draws as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Role {
    /// A model or overlay batch: shaded, wire, overlay depth and faces.
    Model,
    /// A hovered batch: the highlight's depth, fill and edges.
    Highlight,
    /// Grid lines.
    Grid,
}

/// A material's slots, when the frame's textures are resolved.
struct Slots {
    images: [Option<TextureImage>; SLOT_COUNT],
    detail: DetailComposition,
    ties: SlotTies,
}

impl Slots {
    /// Slot `i`'s image, if GL would bind one (`upload_image` refuses an
    /// image its bytes do not fill).
    fn bound(&self, i: usize) -> Option<&TextureImage> {
        self.images[i].as_ref().filter(|image| image.whole() && image.width > 0 && image.height > 0)
    }
}

/// One batch class's material: its role, outline, colours and slots.
struct PlainObjectMaterial {
    role: Role,
    outline: BatchOutline,
    /// A collision or physics batch: drawn both sides, edges in its colour.
    overlay: bool,
    /// The fill's colour (`u_base_color` of a shaded draw), 0..1.
    colour: Tone,
    /// The edges' colour.
    wire: Tone,
    slots: Option<Slots>,
    live: Arc<RwLock<Live>>,
}

/// The tint passes' blend: GL's `CONSTANT_ALPHA, ONE_MINUS_CONSTANT_ALPHA`,
/// with a constant of `(a, a, a, a)`.
fn constant_blend() -> BlendKey {
    let component = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Constant,
        dst_factor: wgpu::BlendFactor::OneMinusConstant,
        operation: wgpu::BlendOperation::Add,
    };
    BlendKey::new(Some(wgpu::BlendState { color: component, alpha: component }))
}

/// What one entry of a material draws: its state, fragment, whether it
/// samples the slots, `u_unlit` and `u_base_color`.
struct EntryDraw {
    state: PassState,
    fragment: ShaderId,
    samples: bool,
    unlit: f32,
    colour: [f32; 3],
}

impl PlainObjectMaterial {
    fn entry(&self, entry: EntryName) -> Option<EntryDraw> {
        let lines = self.outline == BatchOutline::Lines;
        let hidden = self.outline == BatchOutline::Hidden;
        // Back faces culled unless Render Backfaces is on.
        let (cull, wire_colour, grid_colour) = {
            let live = self.live.read().unwrap_or_else(PoisonError::into_inner);
            (if live.backfaces { CullKey::NONE } else { CullKey::BACK }, live.wire, live.grid)
        };
        let tone = |tone: Tone| match tone {
            Tone::Fixed(colour) => colour,
            Tone::Wire => wire_colour,
            Tone::GridLine => grid_colour,
        };
        let (colour, wire) = (tone(self.colour), tone(self.wire));
        let all = [wgpu::ColorWrites::ALL.bits() as u8; 4];
        let greater = CompareKey::new(wgpu::CompareFunction::Greater);
        let edges = if lines { PolygonKey::new(wgpu::PolygonMode::Fill, wgpu::PrimitiveTopology::LineList) } else { PolygonKey::LINE };
        let depth_only = |cull, bias| PassState { depth_write: true, depth_compare: greater, cull, bias, ..PassState::default() };
        let tint = |cull, bias| PassState { blend: [constant_blend(); 4], depth_write: false, write_mask: all, cull, bias, ..PassState::default() };
        let flat = |state, unlit, colour| EntryDraw { state, fragment: IDS.flat, samples: false, unlit, colour };
        let depth = |state| EntryDraw { state, fragment: IDS.depth, samples: false, unlit: 1.0, colour: [0.0; 3] };
        match (self.role, entry) {
            (Role::Model, SHADED) if !lines => Some(EntryDraw {
                state: PassState { depth_compare: greater, cull, ..PassState::opaque() },
                fragment: IDS.shaded,
                samples: true,
                unlit: 0.0,
                colour,
            }),
            // `draw_wireframe` leaves the depth mask as `begin_drawing` set
            // it (written); `draw_overlays` draws its edges unwritten.
            (Role::Model, WIRE) if !hidden => Some(flat(
                PassState {
                    polygon: edges,
                    depth_write: !self.overlay,
                    write_mask: all,
                    cull: if self.overlay { CullKey::NONE } else { cull },
                    ..PassState::default()
                },
                1.0,
                wire,
            )),
            // Faces a little behind their edges: `polygon_offset(1, 1)`.
            (Role::Model, OVERLAY_DEPTH) if !lines => Some(depth(depth_only(CullKey::NONE, DepthBiasKey::new(-1, -1.0)))),
            (Role::Model, OVERLAY_FACE) if !lines => Some(flat(tint(CullKey::NONE, DepthBiasKey::new(-1, -1.0)), 0.0, colour)),
            // `polygon_offset(-1, -1)` for the fill, `(-2, -2)` for the edges.
            (Role::Highlight, HIGHLIGHT_DEPTH) if !lines => Some(depth(depth_only(cull, DepthBiasKey::new(1, 1.0)))),
            (Role::Highlight, HIGHLIGHT_FILL) if !lines => Some(flat(tint(cull, DepthBiasKey::new(1, 1.0)), 1.0, colour)),
            (Role::Highlight, HIGHLIGHT_EDGE) if !hidden => Some(flat(
                PassState {
                    polygon: edges,
                    depth_write: false,
                    write_mask: all,
                    cull,
                    // A line list takes no bias (wgpu refuses one); its lines
                    // lie on no fill of their own to lose to.
                    bias: if lines { DepthBiasKey::NONE } else { DepthBiasKey::new(2, 2.0) },
                    ..PassState::default()
                },
                1.0,
                wire,
            )),
            (Role::Grid, GRID) => Some(flat(
                PassState {
                    polygon: PolygonKey::new(wgpu::PolygonMode::Fill, wgpu::PrimitiveTopology::LineList),
                    depth_write: true,
                    depth_compare: greater,
                    write_mask: all,
                    cull: CullKey::NONE,
                    ..PassState::default()
                },
                1.0,
                colour,
            )),
            _ => None,
        }
    }

    /// The block after the header: the view's rotation, then the GL
    /// uniforms as `bind_material` and `draw_batches` set them.
    fn block(&self, draw: &EntryDraw, view: &View) -> Vec<u8> {
        let mut have = [0.0f32; SLOT_COUNT];
        let mut scales = [[1.0f32; 2]; SLOT_COUNT];
        let mut detail = [0.0f32; 4];
        let shaded = draw.samples && self.slots.is_some();
        if shaded && let Some(slots) = &self.slots {
            for (i, (flag, scale)) in have.iter_mut().zip(&mut scales).enumerate() {
                if let Some(image) = slots.bound(i) {
                    *flag = 1.0;
                    *scale = image.scale;
                }
            }
            let function = match slots.detail.function {
                DetailFunction::LinearBiasedMultiply => 0.0,
                DetailFunction::BiasedMultiply => 1.0,
                DetailFunction::Multiply => 2.0,
                DetailFunction::BiasedAdd => 3.0,
            };
            detail = [function, f32::from(slots.detail.mask), if slots.detail.xbox_channel_order { 1.0 } else { 0.0 }, 0.0];
        }
        let animated = self.role != Role::Grid && self.live.read().unwrap_or_else(PoisonError::into_inner).animated;
        let [r, g, b] = draw.colour;
        let rotation = normal_rotation(view);
        let rows: [[f32; 4]; 11] = [
            rotation[0],
            rotation[1],
            rotation[2],
            [have[0], have[1], have[2], have[3]],
            [have[4], have[5], 0.0, 0.0],
            [scales[0][0], scales[0][1], scales[1][0], scales[1][1]],
            [scales[2][0], scales[2][1], scales[3][0], scales[3][1]],
            [scales[4][0], scales[4][1], scales[5][0], scales[5][1]],
            detail,
            [r, g, b, 1.0],
            [draw.unlit, if shaded { 1.0 } else { 0.0 }, if animated { 1.0 } else { 0.0 }, 0.0],
        ];
        rows.iter().flatten().flat_map(|value| value.to_le_bytes()).collect()
    }
}

/// `rotate_view`'s matrix, from the view [`View::from_model_camera`] made:
/// its columns are the turned axes times the camera's scale.
fn normal_rotation(view: &View) -> [[f32; 4]; 3] {
    std::array::from_fn(|c| {
        let column = view.view[c];
        let length = (column[0] * column[0] + column[1] * column[1] + column[2] * column[2]).sqrt();
        let inverse = if length > 0.0 { 1.0 / length } else { 0.0 };
        [column[0] * inverse, column[1] * inverse, column[2] * inverse, 0.0]
    })
}

impl MaterialPasses for PlainObjectMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        let draw = self.entry(entry)?;
        Some(PassRef { vertex: IDS.vertex, fragment: Some(draw.fragment), layout: object_layout().id(), interface: None, state: draw.state })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        stage_named(id)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        if !self.entry(entry).is_some_and(|draw| draw.samples) {
            return Vec::new();
        }
        (0..SLOT_COUNT)
            .map(|i| match self.slots.as_ref().and_then(|slots| slots.bound(i)) {
                Some(image) => {
                    // A slot map from a game bitmap goes up as its stored
                    // levels at full size, read linear as the slot upload
                    // reads its decode (H4-WARTHOG); no CPU copy is made.
                    if let Some((key, source)) = crate::app::model_preview::next::games::halo3::materials::stored_blocks_texture(
                        &blam_sim::bitmaps::bitmap_images::Image::Flat(image.clone()),
                        blam_sim::bitmaps::bitmap_images::ImageTexels::Linear,
                        false,
                    ) {
                        return MaterialTexture { key, sampler: slot_sampler(image), source };
                    }
                    let ties = self.slots.as_ref().map_or(SlotTies::Up, |slots| slots.ties);
                    let key = match ties {
                        SlotTies::Up => image_key(&image.rgba),
                        SlotTies::Down => TextureKey::new(IMAGE_DOWN_TAG, image_key(&image.rgba).image),
                    };
                    MaterialTexture { key, sampler: slot_sampler(image), source: Arc::new(SlotImage(image.clone(), ties)) }
                }
                None => MaterialTexture { key: TextureKey::new(WHITE_TAG, 0), sampler: SamplerState::wrap(), source: Arc::new(White) },
            })
            .collect()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.entry(entry).map(|entry| self.block(&entry, draw.view)).unwrap_or_default()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        let _ = (entry, draw);
        vec![self.live.read().unwrap_or_else(PoisonError::into_inner).bones.clone()]
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        let alpha = match entry {
            OVERLAY_FACE => OVERLAY_FACE_OPACITY,
            HIGHLIGHT_FILL => HIGHLIGHT_FILL_OPACITY,
            _ => return None,
        };
        Some([f64::from(alpha); 4])
    }
}

/// A material's identity in one scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct MaterialKey {
    role: Role,
    material: u16,
    colour: [u32; 3],
    outline: u8,
    overlay: bool,
}

fn outline_code(outline: BatchOutline) -> u8 {
    match outline {
        BatchOutline::Triangles => 0,
        BatchOutline::Hidden => 1,
        BatchOutline::Lines => 2,
    }
}

fn unit(bytes: [u8; 3]) -> [f32; 3] {
    bytes.map(|byte| f32::from(byte) / 255.0)
}

/// An object preview's frame as this file's scene.
pub struct PlainObjectScene {
    pub scene: Scene,
    /// What was left out, and why.
    pub notes: Vec<String>,
    live: Arc<RwLock<Live>>,
}

/// What [`plain_object_scene`] builds as it goes.
struct Builder<'a> {
    frame: &'a ModelGpuFrame,
    ties: SlotTies,
    live: Arc<RwLock<Live>>,
    keys: HashMap<MaterialKey, MaterialId>,
    materials: Vec<MaterialEntry>,
}

impl Builder<'_> {
    fn intern(&mut self, key: MaterialKey, make: impl FnOnce() -> PlainObjectMaterial) -> MaterialId {
        if let Some(&id) = self.keys.get(&key) {
            return id;
        }
        let id = MaterialId(self.materials.len() as u32);
        self.materials.push(MaterialEntry { passes: Arc::new(make()) });
        self.keys.insert(key, id);
        id
    }

    /// `batch`'s material in `role`, with its colours as `draw_batches`
    /// picks them.
    fn material(&mut self, batch: &RenderModelPreviewBatch, role: Role) -> MaterialId {
        let overlay_colour = batch.flat_color.filter(|_| matches!(batch.layer, ModelPreviewLayer::Collision | ModelPreviewLayer::Physics));
        let (colour, wire, overlay) = match role {
            Role::Highlight => (unit(HIGHLIGHT_FILL_COLOUR), Tone::Fixed(unit(HIGHLIGHT_EDGE_COLOUR)), false),
            _ => {
                let colour = batch.flat_color.unwrap_or_else(|| {
                    let colour = material_color(batch.material_index);
                    [colour.r(), colour.g(), colour.b()]
                });
                (unit(colour), overlay_colour.map_or(Tone::Wire, |colour| Tone::Fixed(unit(colour))), overlay_colour.is_some())
            }
        };
        let index = if role == Role::Highlight { 0 } else { batch.material_index };
        let key = MaterialKey { role, material: index, colour: colour.map(f32::to_bits), outline: outline_code(batch.outline), overlay };
        let colour = Tone::Fixed(colour);
        let slots = self
            .frame
            .textures
            .as_ref()
            .filter(|_| role == Role::Model)
            .and_then(|textures| textures.get(usize::from(batch.material_index)))
            .map(|material| Slots { images: material.slots.clone(), detail: material.detail, ties: self.ties });
        let (live, outline) = (Arc::clone(&self.live), batch.outline);
        self.intern(key, || PlainObjectMaterial { role, outline, overlay, colour, wire, slots, live })
    }

    /// `batches` as parts in `role`: those `model_draw_range` draws, with
    /// its count (whole triangles).
    fn parts(&mut self, batches: &[usize], role: Role) -> Vec<MeshPart> {
        let frame = self.frame;
        let preview = &frame.preview;
        let mut parts = Vec::with_capacity(batches.len());
        for &index in batches {
            let Some(batch) = preview.batches.get(index) else { continue };
            let Some((_, count)) = model_draw_range(batch.index_start, batch.index_count, preview.indices.len()) else { continue };
            let material = self.material(batch, role);
            parts.push(MeshPart { index_start: batch.index_start, index_count: count as u32, material, kind: PartKind::Opaque, sort: None });
        }
        parts
    }

    /// A grid line class's material (0 the minor lines, 1 and 2 the axes).
    fn grid(&mut self, class: u16, colour: Tone) -> MaterialId {
        let key = MaterialKey { role: Role::Grid, material: class, colour: [0; 3], outline: 0, overlay: false };
        let live = Arc::clone(&self.live);
        self.intern(key, || PlainObjectMaterial { role: Role::Grid, outline: BatchOutline::Lines, overlay: false, colour, wire: colour, slots: None, live })
    }
}

/// The preview's vertices as [`object_layout`] records.
fn object_vertices(vertices: &[RenderModelPreviewVertex]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * OBJECT_STRIDE as usize);
    for vertex in vertices {
        let values = vertex
            .position
            .iter()
            .chain(&vertex.normal)
            .chain(&vertex.texcoord)
            .chain(&vertex.tangent)
            .chain(&vertex.binormal)
            .chain(&vertex.node_indices)
            .chain(&vertex.node_weights);
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

fn placed(mesh: usize, tags: DrawableTags) -> Instance {
    Instance {
        mesh: MeshId(mesh as u32),
        transform: IDENTITY,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags,
        pick: PickId::NONE,
    }
}

fn bounds_of(points: impl Iterator<Item = [f32; 3]>) -> Aabb {
    let mut bounds = Aabb { min: [f32::MAX; 3], max: [f32::MIN; 3] };
    for point in points {
        for axis in 0..3 {
            bounds.min[axis] = bounds.min[axis].min(point[axis]);
            bounds.max[axis] = bounds.max[axis].max(point[axis]);
        }
    }
    if bounds.min[0] > bounds.max[0] {
        return Aabb { min: [0.0; 3], max: [0.0; 3] };
    }
    bounds
}

/// The scene `frame` draws in this look: the visible batches
/// ([`PLAIN_MODEL`]), the overlays ([`PLAIN_OVERLAY`]), the hovered
/// material ([`PLAIN_HIGHLIGHT`]) and the grid's lines ([`PLAIN_GRID`],
/// always built: its stage draws them while the grid is shown); each a mesh
/// over the preview's one vertex array (the grid its own), placed once. Build it again when the frame's batches or textures
/// change; [`PlainObjectScene::bake`] every frame for the pose, Render
/// Backfaces and the background's colours.
pub(in crate::app::model_preview) fn plain_object_scene(frame: &ModelGpuFrame) -> PlainObjectScene {
    plain_object_scene_tied(frame, SlotTies::Up)
}

/// [`plain_object_scene`] with the slots' generated levels breaking halves
/// by `ties`.
fn plain_object_scene_tied(frame: &ModelGpuFrame, ties: SlotTies) -> PlainObjectScene {
    let live = Arc::new(RwLock::new(Live::of(frame)));
    let mut builder = Builder { frame, ties, live: Arc::clone(&live), keys: HashMap::new(), materials: Vec::new() };
    let preview = &frame.preview;
    let mut notes = Vec::new();
    let vertices: Arc<[u8]> = Arc::from(object_vertices(&preview.vertices));
    let indices: Arc<[u32]> = Arc::from(preview.indices.as_slice());
    let bounds = Aabb { min: preview.bounds_min, max: preview.bounds_max };
    let mut meshes = Vec::new();
    let mut instances = Vec::new();
    let lists: [(&[usize], DrawableTags, Role); 3] = [
        (&frame.visible_batches, PLAIN_MODEL, Role::Model),
        (&frame.overlay_batches, PLAIN_OVERLAY, Role::Model),
        (&frame.highlight, PLAIN_HIGHLIGHT, Role::Highlight),
    ];
    for (batches, tags, role) in lists {
        let parts = builder.parts(batches, role);
        if parts.len() < batches.len() {
            notes.push(format!("{} of {} batches have no triangles to draw", batches.len() - parts.len(), batches.len()));
        }
        if parts.is_empty() {
            continue;
        }
        meshes.push(MeshEntry {
            desc: MeshDesc { layout: object_layout(), vertices: Arc::clone(&vertices), indices: Arc::clone(&indices), parts, streams: Vec::new(), bounds },
        });
        instances.push(placed(meshes.len() - 1, tags));
    }
    {
        let (lines, axis_start) = grid_line_vertices(preview);
        if !lines.is_empty() {
            let count = lines.len() as u32;
            let axis_start = axis_start as u32;
            let mut parts = vec![MeshPart {
                index_start: 0,
                index_count: axis_start,
                material: builder.grid(0, Tone::GridLine),
                kind: PartKind::Opaque,
                sort: None,
            }];
            for (class, start, colour) in [(1, axis_start, GRID_X_AXIS), (2, axis_start + 2, GRID_Y_AXIS)] {
                if count >= start + 2 {
                    parts.push(MeshPart { index_start: start, index_count: 2, material: builder.grid(class, Tone::Fixed(colour)), kind: PartKind::Opaque, sort: None });
                }
            }
            parts.retain(|part| part.index_count > 0);
            let grid_bounds = bounds_of(lines.iter().map(|vertex| vertex.position));
            meshes.push(MeshEntry {
                desc: MeshDesc {
                    layout: object_layout(),
                    vertices: Arc::from(object_vertices(&lines)),
                    indices: Arc::from((0..count).collect::<Vec<u32>>()),
                    parts,
                    streams: Vec::new(),
                    bounds: grid_bounds,
                },
            });
            instances.push(placed(meshes.len() - 1, PLAIN_GRID));
        }
    }
    let scene = Scene { meshes, instances, objects: Vec::new(), materials: builder.materials, constants: Default::default(), bounds, moving: Default::default() };
    PlainObjectScene { scene, notes, live }
}

impl PlainObjectScene {
    /// Every instance, drawn whole (a posed object can leave its bind-pose
    /// box, so nothing is culled).
    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: (0..self.scene.instances.len() as u32).map(|index| (index, 1.0)).collect(), objects: Vec::new() }
    }

    /// What every material reads of `frame` now: its pose (`u_bones`,
    /// `u_animated`), Render Backfaces and the background's colours.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        *self.live.write().unwrap_or_else(PoisonError::into_inner) = Live::of(frame);
    }

    /// This scene's meshes, materials and instances added to `scene` (a
    /// game's object scene), their ids moved past the ones there, and its
    /// instances added to `visible`: what [`helper_stages`] draws over a
    /// game's frame. Its tags are its own, so the game's stages never
    /// select them.
    #[cfg(test)]
    pub fn merge_into(&self, scene: &mut Scene, visible: &mut VisibleSet) {
        let mesh_base = scene.meshes.len() as u32;
        let material_base = scene.materials.len() as u32;
        let instance_base = scene.instances.len() as u32;
        for entry in &self.scene.meshes {
            let mut desc = entry.desc.clone();
            for part in &mut desc.parts {
                part.material = MaterialId(part.material.0 + material_base);
            }
            scene.meshes.push(MeshEntry { desc });
        }
        scene.materials.extend(self.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }));
        for (at, instance) in self.scene.instances.iter().enumerate() {
            let mut instance = instance.clone();
            instance.mesh = MeshId(instance.mesh.0 + mesh_base);
            scene.instances.push(instance);
            visible.instances.push((instance_base + at as u32, 1.0));
        }
    }
}

fn ldr_and_depth() -> TargetSet {
    TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() }
}

fn depth_target() -> TargetSet {
    TargetSet { color: Vec::new(), depth: Some(TargetRef::Depth), inputs: Vec::new() }
}

fn draw_stage(name: &'static str, tags: DrawableTags, entry: EntryName, targets: TargetSet) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::Draw,
        targets,
        clear: None,
        select: Select { tags, pass: PassFilter::All },
        entry,
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    }
}

/// The LDR target cleared to `background` and depth cleared:
/// `paint_model_gl`'s clear.
pub fn clear_stage(background: [f32; 3]) -> StageDesc {
    let [r, g, b] = background.map(f64::from);
    StageDesc {
        kind: StageKind::Clear,
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..draw_stage("clear", DrawableTags(0), EntryName(""), ldr_and_depth())
    }
}

/// The ground grid's lines, depth tested and written.
pub fn grid_stage() -> StageDesc {
    draw_stage("grid", PLAIN_GRID, GRID, ldr_and_depth())
}

/// The wireframe overlay (when the render mode draws one) and the
/// collision and physics overlays: GL's steps after the game shades and
/// before its finish (sprites, bloom).
pub(in crate::app::model_preview) fn wire_and_overlay_stages(frame: &ModelGpuFrame) -> Vec<StageDesc> {
    let mut stages = Vec::new();
    if frame.render_mode.draws_wireframe() {
        stages.push(draw_stage("wireframe", PLAIN_MODEL, WIRE, ldr_and_depth()));
    }
    if !frame.overlay_batches.is_empty() {
        stages.push(draw_stage("overlay depth", PLAIN_OVERLAY, OVERLAY_DEPTH, depth_target()));
        stages.push(StageDesc {
            blend_constant: Some([f64::from(OVERLAY_FACE_OPACITY); 4]),
            ..draw_stage("overlay faces", PLAIN_OVERLAY, OVERLAY_FACE, ldr_and_depth())
        });
        stages.push(draw_stage("overlay edges", PLAIN_OVERLAY, WIRE, ldr_and_depth()));
    }
    stages
}

/// The Material Editor's hover, over everything (GL's last step): its own
/// depth, laid afresh, then the fill and the edges.
pub(in crate::app::model_preview) fn highlight_stages(frame: &ModelGpuFrame) -> Vec<StageDesc> {
    if frame.highlight.is_empty() {
        return Vec::new();
    }
    vec![
        StageDesc {
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
            ..draw_stage("highlight depth", PLAIN_HIGHLIGHT, HIGHLIGHT_DEPTH, depth_target())
        },
        StageDesc {
            blend_constant: Some([f64::from(HIGHLIGHT_FILL_OPACITY); 4]),
            ..draw_stage("highlight fill", PLAIN_HIGHLIGHT, HIGHLIGHT_FILL, ldr_and_depth())
        },
        draw_stage("highlight edges", PLAIN_HIGHLIGHT, HIGHLIGHT_EDGE, ldr_and_depth()),
    ]
}

/// What goes after a game's object frame: [`wire_and_overlay_stages`] then
/// [`highlight_stages`]. Where a game draws sprites after its composite, put
/// the first before them and the second after, as GL orders them.
pub(in crate::app::model_preview) fn helper_stages(frame: &ModelGpuFrame) -> Vec<StageDesc> {
    let mut stages = wire_and_overlay_stages(frame);
    stages.extend(highlight_stages(frame));
    stages
}

/// The whole frame when no game shades the object (see the module doc).
pub(in crate::app::model_preview) fn plain_object_frame(frame: &ModelGpuFrame) -> FrameDesc {
    let mut stages = vec![clear_stage(frame.background)];
    if frame.show_grid {
        stages.push(grid_stage());
    }
    if frame.render_mode.draws_shading() {
        stages.push(draw_stage("shaded", PLAIN_MODEL, SHADED, ldr_and_depth()));
    }
    stages.extend(helper_stages(frame));
    FrameDesc { targets: Vec::new(), stages, shaders: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::state::ModelRenderMode;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .expect("validates");
    }

    #[test]
    fn the_plain_object_shader_validates() {
        validate(PLAIN_OBJECT_WGSL);
        for entry in ["vs_main", "fs_shaded", "fs_flat", "fs_depth"] {
            assert!(stage_named(stage_of(entry).id()).is_some(), "{entry} is named");
        }
        assert!(stage_named(ShaderId(1)).is_none());
    }

    fn material(role: Role, outline: BatchOutline, overlay: bool, cull: CullKey) -> PlainObjectMaterial {
        let live = Live { backfaces: cull == CullKey::NONE, ..Live::posed(None) };
        PlainObjectMaterial {
            role,
            outline,
            overlay,
            colour: Tone::Fixed([0.5; 3]),
            wire: Tone::Fixed([0.25; 3]),
            slots: None,
            live: Arc::new(RwLock::new(live)),
        }
    }

    /// Each batch class answers the entries `draw_batches` draws it in: a
    /// line outline only in edge passes (as a line list, unbiased), a hidden
    /// one in none of them; an overlay's edges are both-sided and unwritten,
    /// the model's culled by Render Backfaces and written; the tints blend
    /// by the GL opacities.
    #[test]
    fn each_batch_class_answers_its_entries() {
        let triangles = material(Role::Model, BatchOutline::Triangles, false, CullKey::BACK);
        for entry in [SHADED, WIRE, OVERLAY_DEPTH, OVERLAY_FACE] {
            assert!(triangles.pass(entry, VertexKind::Skinned).is_some(), "{entry:?}");
        }
        assert!(triangles.pass(HIGHLIGHT_FILL, VertexKind::Skinned).is_none(), "a model batch is no highlight");
        let wire = triangles.pass(WIRE, VertexKind::Skinned).unwrap().state;
        assert_eq!((wire.polygon, wire.cull, wire.depth_write), (PolygonKey::LINE, CullKey::BACK, true));
        let shaded = triangles.pass(SHADED, VertexKind::Skinned).unwrap();
        assert_eq!(shaded.state.depth_compare.function(), wgpu::CompareFunction::Greater, "GL's LESS");
        assert_eq!(shaded.layout, object_layout().id());
        assert_eq!(triangles.textures(SHADED).len(), SLOT_COUNT, "every slot binds, white where absent");
        assert!(triangles.textures(WIRE).is_empty());

        let lines = material(Role::Model, BatchOutline::Lines, true, CullKey::BACK);
        assert!(lines.pass(SHADED, VertexKind::Skinned).is_none() && lines.pass(OVERLAY_FACE, VertexKind::Skinned).is_none());
        let edges = lines.pass(WIRE, VertexKind::Skinned).unwrap().state;
        assert_eq!(edges.polygon.topology(), wgpu::PrimitiveTopology::LineList);
        assert_eq!((edges.cull, edges.depth_write), (CullKey::NONE, false), "an overlay's edges");
        let highlight_lines = material(Role::Highlight, BatchOutline::Lines, false, CullKey::BACK);
        assert_eq!(highlight_lines.pass(HIGHLIGHT_EDGE, VertexKind::Skinned).unwrap().state.bias, DepthBiasKey::NONE);

        let hidden = material(Role::Model, BatchOutline::Hidden, true, CullKey::NONE);
        assert!(hidden.pass(WIRE, VertexKind::Skinned).is_none() && hidden.pass(OVERLAY_FACE, VertexKind::Skinned).is_some());
        let face = hidden.pass(OVERLAY_FACE, VertexKind::Skinned).unwrap().state;
        assert_eq!(face.bias, DepthBiasKey::new(-1, -1.0), "behind its edges, under reversed depth");
        assert_eq!(hidden.blend_constant(OVERLAY_FACE), Some([f64::from(OVERLAY_FACE_OPACITY); 4]));
        let fill = material(Role::Highlight, BatchOutline::Triangles, false, CullKey::NONE);
        assert_eq!(fill.blend_constant(HIGHLIGHT_FILL), Some([f64::from(HIGHLIGHT_FILL_OPACITY); 4]));
        assert_eq!(fill.pass(HIGHLIGHT_DEPTH, VertexKind::Skinned).unwrap().state.bias, DepthBiasKey::new(1, 1.0));
        assert!(fill.blend_constant(WIRE).is_none());
    }

    /// What the background and Render Backfaces pick is read at draw time:
    /// baking a frame on a light background with back faces drawn turns the
    /// same material's wire colour and culling, with no rebuild.
    #[test]
    fn the_background_and_backfaces_are_read_live() {
        let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
        let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.1; 3], &[]);
        frame.show_backfaces = false;
        let live = Arc::new(RwLock::new(Live::of(&frame)));
        let wire = PlainObjectMaterial {
            role: Role::Model,
            outline: BatchOutline::Triangles,
            overlay: false,
            colour: Tone::Fixed([0.5; 3]),
            wire: Tone::Wire,
            slots: None,
            live: Arc::clone(&live),
        };
        let grid = PlainObjectMaterial {
            role: Role::Grid,
            outline: BatchOutline::Lines,
            overlay: false,
            colour: Tone::GridLine,
            wire: Tone::GridLine,
            slots: None,
            live: Arc::clone(&live),
        };
        let dark = wire.entry(WIRE).unwrap();
        assert_eq!((dark.colour, dark.state.cull), (unit(WIRE_ON_DARK), CullKey::BACK));
        assert_eq!(grid.entry(GRID).unwrap().colour, grid_line_color([0.1; 3]));
        frame.background = [0.9; 3];
        frame.show_backfaces = true;
        *live.write().unwrap() = Live::of(&frame);
        let light = wire.entry(WIRE).unwrap();
        assert_eq!((light.colour, light.state.cull), (unit(WIRE_ON_LIGHT), CullKey::NONE));
        assert_eq!(grid.entry(GRID).unwrap().colour, grid_line_color([0.9; 3]));
    }

    /// The block is the header's continuation the shader declares: eleven
    /// rows after the header; an untextured shaded draw says unshaded and
    /// unlit 0, a wire draw unlit 1 in its edge colour; the rotation is the
    /// model camera's, unscaled.
    #[test]
    fn the_block_carries_the_gl_uniforms() {
        // A view turned a quarter about Z and scaled by 2.
        let view = View {
            position: [0.0; 3],
            view: [[0.0, 2.0, 0.0, 0.0], [-2.0, 0.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            projection: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            size: [8, 8],
            forward: [0.0, 1.0, 0.0],
            depth: crate::app::model_preview::next::camera::projection::DepthConvention::GlFixup,
        };
        let m = material(Role::Model, BatchOutline::Triangles, false, CullKey::BACK);
        let float = |bytes: &[u8], at: usize| f32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().unwrap());
        let shaded = m.block(&m.entry(SHADED).unwrap(), &view);
        assert_eq!(shaded.len(), 11 * 16);
        assert_eq!((float(&shaded, 40), float(&shaded, 41), float(&shaded, 42)), (0.0, 0.0, 0.0), "unlit 0, unshaded, at rest");
        assert_eq!(float(&shaded, 36), 0.5, "the batch colour");
        let wire = m.block(&m.entry(WIRE).unwrap(), &view);
        assert_eq!((float(&wire, 36), float(&wire, 40)), (0.25, 1.0));
        let columns: [f32; 8] = std::array::from_fn(|i| float(&shaded, i));
        assert_eq!(columns, [0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0], "the rotation's columns, unscaled");
    }

    /// A slot image takes its levels down to 1×1; one whose bytes do not
    /// fill it is refused, as GL refuses it.
    #[test]
    fn slot_images_carry_their_mip_chain() {
        let image = |width: usize, height: usize, bytes: usize| TextureImage {
            rgba: Arc::new(vec![200; bytes].into()),
            width,
            height,
            repeat_x: true,
            repeat_y: false,
            scale: [1.0; 2],
        };
        let Ok(OwnedTexture::Raw { mips, bytes, width, height, .. }) = SlotImage(image(4, 2, 32), SlotTies::Up).load() else { panic!("a raw texture") };
        assert_eq!((width, height, mips), (4, 2, 3));
        assert_eq!(bytes.len(), (8 + 2 + 1) * 4);
        assert!(bytes.iter().all(|&b| b == 200), "a flat image's levels are flat");
        assert!(SlotImage(image(4, 4, 32), SlotTies::Up).load().is_err());
        let sampler = slot_sampler(&image(1, 1, 4));
        assert_eq!(sampler.address[..2], [wgpu::AddressMode::Repeat, wgpu::AddressMode::ClampToEdge]);
    }

    /// The two tie rules part only on a box sum that falls exactly on a
    /// half: 1+2+2+1 = 6 is 1.5 (up 2, down 1); 1+1+1+2 = 5 rounds to 1
    /// either way. `Up` is `mip_below`.
    #[test]
    fn slot_ties_part_only_on_exact_halves() {
        let texels = |values: [u8; 4]| values.iter().flat_map(|&value| [value; 4]).collect::<Vec<u8>>();
        let half = texels([1, 2, 2, 1]);
        assert_eq!(slot_level_below(&half, 2, 2, SlotTies::Up).0, [2; 4]);
        assert_eq!(slot_level_below(&half, 2, 2, SlotTies::Down).0, [1; 4]);
        assert_eq!(slot_level_below(&half, 2, 2, SlotTies::Up), mip_below(&half, 2, 2));
        let quarter = texels([1, 1, 1, 2]);
        assert_eq!(slot_level_below(&quarter, 2, 2, SlotTies::Up).0, slot_level_below(&quarter, 2, 2, SlotTies::Down).0);
    }

    /// One image keeps one key; another image another, also after the first
    /// is gone and its address may be reused.
    #[test]
    fn image_keys_follow_identity() {
        let a = Arc::new(blam_sim::bitmaps::bitmap_texels::Texels::from(vec![1u8; 4]));
        assert_eq!(image_key(&a), image_key(&Arc::clone(&a)));
        let b = Arc::new(blam_sim::bitmaps::bitmap_texels::Texels::from(vec![1u8; 4]));
        assert_ne!(image_key(&a), image_key(&b), "equal bytes, another image");
        let old = image_key(&a);
        drop(a);
        let c = Arc::new(blam_sim::bitmaps::bitmap_texels::Texels::from(vec![1u8; 4]));
        assert_ne!(image_key(&c), old);
    }

    /// The frame follows the render mode: Wireframe draws no shaded stage;
    /// Solid with the grid clears, lays the grid, then shades; a wireframe
    /// overlay follows the shading; a hover adds its stages last, the first
    /// clearing depth.
    #[test]
    fn the_frame_follows_the_render_mode() {
        let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
        let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.1, 0.2, 0.3], &[]);
        let names = |frame: &ModelGpuFrame| plain_object_frame(frame).stages.iter().map(|stage| stage.name).collect::<Vec<_>>();
        frame.render_mode = ModelRenderMode::Wireframe;
        frame.show_grid = false;
        frame.overlay_batches.clear();
        frame.highlight.clear();
        assert_eq!(names(&frame), ["clear", "wireframe"]);
        frame.render_mode = ModelRenderMode::Solid;
        frame.show_grid = true;
        assert_eq!(names(&frame), ["clear", "grid", "shaded"]);
        frame.render_mode = ModelRenderMode::TexturedWireframe;
        frame.highlight = vec![0];
        assert_eq!(names(&frame), ["clear", "grid", "shaded", "wireframe", "highlight depth", "highlight fill", "highlight edges"]);
        let desc = plain_object_frame(&frame);
        assert!(matches!(desc.stages[0].kind, StageKind::Clear));
        assert_eq!(desc.stages[0].clear.and_then(|clear| clear.color), Some([0.1f32 as f64, 0.2f32 as f64, 0.3f32 as f64, 1.0]));
        assert_eq!(desc.stages[4].clear.and_then(|clear| clear.depth), Some(DEPTH_CLEAR));
        assert!(desc.stages[4].targets.color.is_empty(), "depth alone");
        assert!(desc.stages.iter().all(|stage| stage.targets.inputs.is_empty()), "no stage reads a target");
        assert_eq!(helper_stages(&frame).len(), 4, "the wireframe and the highlight go over a game's frame");
    }

    /// Merged into another scene, the helpers keep their parts pointing at
    /// their own materials and meshes, and every instance is visible.
    #[test]
    fn merging_moves_ids_past_the_scenes() {
        let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
        let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.0; 3], &[]);
        frame.show_grid = true;
        let built = plain_object_scene(&frame);
        eprintln!("NOTE empty test model: {} meshes, {} materials, notes {:?}", built.scene.meshes.len(), built.scene.materials.len(), built.notes);
        let mut scene = Scene { meshes: built.scene.meshes.clone(), materials: built.scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(), ..Scene::default() };
        let mut visible = VisibleSet::default();
        built.merge_into(&mut scene, &mut visible);
        assert_eq!(scene.meshes.len(), 2 * built.scene.meshes.len());
        assert_eq!(visible.instances.len(), built.scene.instances.len());
        for (at, _) in &visible.instances {
            let instance = &scene.instances[*at as usize];
            let mesh = &scene.meshes[instance.mesh.0 as usize];
            assert!(instance.mesh.0 as usize >= built.scene.meshes.len());
            assert!(mesh.desc.parts.iter().all(|part| (part.material.0 as usize) >= built.scene.materials.len() && (part.material.0 as usize) < scene.materials.len()));
        }
    }
}

/// The gate (SW-2): kit objects drawn by the GL preview with Game Shaders
/// off and by [`plain_object_frame`], from the same loaded frame and
/// camera, compared over the pixels either draws: at least [`DRAWN_MATCH`]
/// within 1.5/255. Cases cover Textured (each game's detail rule), Solid
/// with the wireframe overlay and the grid, Wireframe, and the Material
/// Editor's hover. The control, which must fail, is the frame drawn from a
/// camera turned 0.3 radians.
#[cfg(all(test, target_os = "macos"))]
mod plain_object_gate {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::device;
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::stages::{FrameStats, run_frame};
    use crate::app::model_preview::state::ModelRenderMode;
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    struct Case {
        game: GameId,
        model: &'static str,
        kind: &'static str,
        mode: ModelRenderMode,
        grid: bool,
        highlight: bool,
    }

    const fn case(game: GameId, model: &'static str, kind: &'static str, mode: ModelRenderMode, grid: bool, highlight: bool) -> Case {
        Case { game, model, kind, mode, grid, highlight }
    }

    const CASES: [Case; 8] = [
        case(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::SolidWireframe, true, false),
        case(GameId::Halo3, "objects\\vehicles\\phantom\\phantom", "vehicle", ModelRenderMode::Wireframe, false, false),
        case(GameId::Halo3, "objects\\vehicles\\phantom\\phantom", "vehicle", ModelRenderMode::Textured, false, true),
        case(GameId::HaloCe, "characters\\cyborg\\cyborg", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::Halo2, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::HaloReach, "objects\\characters\\spartans\\spartans", "biped", ModelRenderMode::Textured, true, false),
        case(GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief", "biped", ModelRenderMode::Textured, false, false),
    ];

    fn draw(gpu: &Gpu, caches: &mut ResourceCaches, frame: &ModelGpuFrame, built: &PlainObjectScene) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let desc = plain_object_frame(frame);
        let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
        let visible = built.visible();
        built.bake(frame);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &built.scene, &visible, caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// How many pixels either picture draws (off the background), and how
    /// many of those match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let mut union = 0;
        let mut matched = 0;
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a[..3].iter().zip(&b[..3]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched)
    }

    #[test]
    fn plain_objects_match_the_gl_preview() {
        let Some(gpu) = device::gpu_for("plain_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        let mut ran = 0;
        for case in &CASES {
            let label = format!("{:?} {} {:?}{}{}", case.game, case.model, case.mode, if case.grid { " grid" } else { "" }, if case.highlight { " hover" } else { "" });
            let Some(source) = kit_source(case.game) else {
                eprintln!("NOTE {label}: kit skipped");
                continue;
            };
            ran += 1;
            let shot = Shot { model: case.model.to_owned(), shaders: false, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(case.kind.to_owned()) };
            let mut options = ShotOptions::new(case.game);
            options.mode = Some(case.mode);
            options.grid = case.grid;
            if case.highlight {
                options.highlight = Some(String::new());
            }
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let built = plain_object_scene(frame);
            for note in &built.notes {
                eprintln!("NOTE {label}: {note}");
            }
            eprintln!(
                "NOTE {label}: {} meshes, {} materials, {} visible batches, {} highlighted, textures {}",
                built.scene.meshes.len(),
                built.scene.materials.len(),
                frame.visible_batches.len(),
                frame.highlight.len(),
                frame.textures.is_some()
            );
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (ours, stats) = draw(gpu, &mut caches, frame, &built);
            let gl = golden_pixels("plain_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {label}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let (union, matched) = drawn_match(&gl, &ours, background);
            let share = matched as f64 / union.max(1) as f64;
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let (control, _) = draw(gpu, &mut caches, &turned, &built);
            let (control_union, control_matched) = drawn_match(&gl, &control, background);
            let control_share = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {label}: drawn {matched} of {union} ({:.2}%); control (turned 0.3 rad) {:.2}%", 100.0 * share, 100.0 * control_share);
            if stats.draws == 0 {
                failures.push(format!("{label}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{label}: only {union} pixels drawn"));
            }
            if share < DRAWN_MATCH {
                failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * share, 100.0 * DRAWN_MATCH));
                // How much of the difference the slots' generated chain
                // carries: GL's slot upload builds it with the driver's
                // `glGenerateMipmap` (its own tie rule); ours rounds halves
                // up. If the match moves with the rule, the chain is the
                // cause (and GL must upload the CPU chain, as its dx9 maps
                // do); if not, look elsewhere.
                let retied = plain_object_scene_tied(frame, SlotTies::Down);
                let (down, _) = draw(gpu, &mut caches, frame, &retied);
                let (down_union, down_matched) = drawn_match(&gl, &down, background);
                let changed = ours.as_chunks::<4>().0.iter().zip(down.as_chunks::<4>().0.iter()).filter(|(a, b)| a != b).count();
                eprintln!(
                    "NOTE {label}: slot mip ties down: {:.2}% match ({changed} pixels differ from ties up)",
                    100.0 * down_matched as f64 / down_union.max(1) as f64
                );
            }
            if control_share >= DRAWN_MATCH {
                failures.push(format!("{label}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_share));
            }
        }
        eprintln!("NOTE plain object gate: {ran} of {} cases ran", CASES.len());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
