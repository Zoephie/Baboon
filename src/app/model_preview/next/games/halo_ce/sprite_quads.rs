//! The GL preview's sprite program (`common/sprite_gl.rs`, `flare.vert` /
//! `flare.frag`) on the wgpu renderer, for the object frames' camera-facing
//! quads drawn after the model (SW-SP): Halo CE's lens flares
//! (`CeGame::draw_flares`, [`super::object_flares`]) and Halo 2's light
//! volumes, liquids, contrails and lens flares (`H2Game::draw_before_antennas`
//! and `draw_flares`, `games::halo2::object_sprites`). Both games draw them
//! through the one GL program, so its wgpu twin is shared here.
//!
//! - **Quads.** A plain quad (`draw_sprite_quad`, `draw_sprite_quad_colored`)
//!   is four world corners, each with its map coordinates and colour, taken
//!   to clip space one by one. A flare's quad (`sprite_quad`) is its corners
//!   in the view's plane about its centre, each brought to the centre's clip
//!   `w` and depth (`corner_scale`: a corner's `w` held at
//!   [`PERSPECTIVE_NEAR_FRACTION`] at least).
//! - **Fragment** (`flare.frag`): colour times map (`u_highlight < 0`), or
//!   Halo 2's highlight branch (`sub_92E4A0`'s pixel shader): `rgb = (1 − c) ·
//!   h · t⁶ + t · c`, `a = c.a`. Neither game's quads take the tint, disc or
//!   depth fade branches.
//! - **State.** A plain quad blends as `gen3_set_blend` sets it (the alpha
//!   channel written unless the mode only adds) under the widgets' depth
//!   state (`widget_state`: tested `LEQUAL`, reversed here, not written); a
//!   flare as `flares_state` (`SRC_ALPHA, ONE`, colour only), depth tested
//!   only when it says so (Halo 2's `occluded by solid objects`).
//! - **Occlusion.** The GL preview measures a flare's patch with two
//!   samples-passed queries (`sprite_occlusion`): the patch drawn `LEQUAL`
//!   against the model's depth over the patch drawn `ALWAYS`, both clipped
//!   to the window, synchronously, then works the flare's sprites from that
//!   share on the CPU. Here the share is counted in the vertex stage over
//!   the same pixels: those whose centres the patch's rectangle covers, on
//!   screen, each passing when the patch is at least as near as the depth
//!   buffer (reversed); a rectangle covering no pixel on screen (or behind
//!   the eye, or outside the depth range) is the GL's `None`. Past
//!   [`MOST_TAPS`] pixels a side the count takes every `k`th pixel each way
//!   `[deviation: the GL counts every pixel; a patch that large is a third of
//!   the window]`. The flare's sprites are worked on the CPU with the shares
//!   taken as 1, then the shares applied here, which is exact: every sprite's
//!   alpha is linear in its share (Halo CE's one share; Halo 2's chained or
//!   outer, [`OcclusionFactor`]), a flare whose chained share is not above 0
//!   draws nothing, and `radius scaled by occlusion` grows a sprite about
//!   its centre by `clamp(chained / 2 + ½)` (Halo CE's `(o + 1) / 2`, the
//!   same over `[0, 1]`). A still view holds one moment: the GL's queries
//!   read the same frame's depth, so there is no history to keep.
//! - **Feed** (as `object_sprites`' slots): the scene holds [`QUAD_SLOTS`]
//!   placeholder parts of one instance; each bake hands the frame's quads to
//!   [`QuadFeed::set`], which cuts them into runs of one map and look (cut at
//!   [`QUADS_PER_SLOT`]), dealt to the slots in order. A slot answers its
//!   run's state, map and records (a storage buffer read by vertex index); a
//!   slot with no run has no pass. Every part sorts from one point, so the
//!   back-to-front stage keeps the slots' order: the GL's draw order.

use std::sync::{Arc, Mutex, PoisonError};

use super::materials::image_texture;
use crate::app::model_preview::common::camera::PERSPECTIVE_NEAR_FRACTION;
use blam_sim::effects::lens_flares::FlareSprite;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::render::render_view::ViewFrame;
use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use crate::app::model_preview::next::effects::shader::particle_layout;
use crate::app::model_preview::next::games::halo3::materials::pass_state;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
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
use blam_render::render::StageDesc;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;

/// The placeholder parts a scene holds for the quads.
pub const QUAD_SLOTS: usize = 32;
/// The quads a slot draws at most.
pub const QUADS_PER_SLOT: usize = 1024;
/// A slot's indices: six records a quad.
const SLOT_INDICES: u32 = (QUADS_PER_SLOT * 6) as u32;
/// Floats in a corner's record (eight `vec4`s).
pub const RECORD_FLOATS: usize = 32;
/// Pixels a side the occlusion count takes at most before it strides.
pub const MOST_TAPS: u32 = 128;
/// A strip quad's two triangles, each wound as the strip winds it.
const STRIP_TRIANGLES: [usize; 6] = [0, 1, 2, 2, 1, 3];
/// The entry [`quad_state`] asks `pass_state` for a blended state under.
const BLENDED: EntryName = EntryName("sprite quads");

/// How a quad blends and tests (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum QuadLook {
    /// `gen3_set_blend(blend)` under the widgets' depth state.
    Widget(Gen3Blend),
    /// The flares' `SRC_ALPHA, ONE` into colour, depth tested or not.
    Flare { depth_tested: bool },
    /// A dx9 antenna's (`draw_antennas` outside gen3, SW-H2CE): `SRC_ALPHA,
    /// ONE_MINUS_SRC_ALPHA` into colour only (`color_mask(.., false)`),
    /// under the widgets' depth state.
    Antenna,
}

/// Which occlusion share a flare sprite's alpha takes (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcclusionFactor {
    /// The chained share (outer × inner; Halo CE's one share).
    Chained,
    /// The outer share alone (Halo 2's `not affected by inner occlusion`).
    Outer,
}

/// An occlusion patch as `sprite_quad` draws it (no turn): its centre, and
/// its corner along the view's right and up by its extents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadPatch {
    pub center: [f32; 3],
    pub corner: [f32; 3],
}

impl QuadPatch {
    /// `patch` (a `FlareSprite` of no turn) seen from `view`.
    pub(in crate::app::model_preview) fn of(patch: &FlareSprite, view: &ViewFrame) -> Self {
        let corner = std::array::from_fn(|axis| patch.center[axis] + view.right[axis] * patch.extent[0] + view.up[axis] * patch.extent[1]);
        Self { center: patch.center, corner }
    }
}

/// What makes a quad a flare's sprite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadFlare {
    /// The sprite's centre: its corners take its clip depth and `w`.
    pub center: [f32; 3],
    pub factor: OcclusionFactor,
    /// `radius scaled by occlusion`.
    pub grows: bool,
    /// Halo 2's highlight (`1 − modulation`); none draws colour times map.
    pub highlight: Option<f32>,
    /// The outer patch and the inner one chained under it; none for a flare
    /// that takes no test (both shares 1).
    pub occlusion: Option<(QuadPatch, Option<QuadPatch>)>,
}

/// One quad the frame draws.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct QuadSprite {
    pub image: Arc<Image>,
    pub look: QuadLook,
    /// Each corner's place and map coordinates, in strip order.
    pub corners: [[f32; 5]; 4],
    /// Each corner's colour, in strip order.
    pub colors: [[f32; 4]; 4],
    pub flare: Option<QuadFlare>,
}

/// A flare sprite's corners as `sprite_quad` places them before it brings
/// them to the centre's depth: about the centre in the view's plane, turned
/// by its rotation, map coordinates `(u, 1 − v)`.
pub(in crate::app::model_preview) fn flare_corners(sprite: &FlareSprite, view: &ViewFrame) -> [[f32; 5]; 4] {
    let (sine, cosine) = sprite.rotation.sin_cos();
    let center = sprite.center;
    [[0.0, 0.0, -1.0, -1.0], [1.0, 0.0, 1.0, -1.0], [0.0, 1.0, -1.0, 1.0], [1.0, 1.0, 1.0, 1.0f32]].map(|[u, v, x, y]| {
        let across = x * sprite.extent[0];
        let upward = y * sprite.extent[1];
        let (right, up) = (across * cosine - upward * sine, across * sine + upward * cosine);
        let [a, b, c] = std::array::from_fn(|axis| center[axis] + view.right[axis] * right + view.up[axis] * up);
        [a, b, c, u, 1.0 - v]
    })
}

/// `sprite` (worked with its shares at 1) as a quad of `image`.
pub(in crate::app::model_preview) fn flare_quad(sprite: &FlareSprite, image: Arc<Image>, view: &ViewFrame, flare: QuadFlare) -> QuadSprite {
    let [red, green, blue] = sprite.color;
    QuadSprite {
        image,
        look: QuadLook::Flare { depth_tested: sprite.depth_tested },
        corners: flare_corners(sprite, view),
        colors: [[red, green, blue, sprite.alpha]; 4],
        flare: Some(QuadFlare { center: sprite.center, highlight: sprite.highlight, ..flare }),
    }
}

/// A quad's six records (two triangles of its strip): place and kind, map
/// coordinates with the highlight and the occlusion factor, colour, the
/// flare's centre and growth, then its outer and inner patches.
pub(in crate::app::model_preview) fn quad_records(quad: &QuadSprite, out: &mut Vec<f32>) {
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let (kind, center, grows, highlight, factor) = match &quad.flare {
        Some(flare) => {
            let factor = match flare.factor {
                OcclusionFactor::Chained => 1.0,
                OcclusionFactor::Outer => 2.0,
            };
            (1.0, flare.center, flag(flare.grows), flare.highlight.unwrap_or(-1.0), factor)
        }
        None => (0.0, [0.0; 3], 0.0, -1.0, 0.0),
    };
    let occlusion = quad.flare.as_ref().and_then(|flare| flare.occlusion);
    let outer = occlusion.map(|(outer, _)| outer);
    let inner = occlusion.and_then(|(_, inner)| inner);
    let patch = |patch: Option<QuadPatch>| match patch {
        Some(patch) => ([patch.center[0], patch.center[1], patch.center[2], 1.0], [patch.corner[0], patch.corner[1], patch.corner[2], 0.0]),
        None => ([0.0; 4], [0.0; 4]),
    };
    let (outer_center, outer_corner) = patch(outer);
    let (inner_center, inner_corner) = patch(inner);
    for corner in STRIP_TRIANGLES {
        let [x, y, z, u, v] = quad.corners[corner];
        out.extend_from_slice(&[x, y, z, kind, u, v, highlight, factor]);
        out.extend_from_slice(&quad.colors[corner]);
        out.extend_from_slice(&[center[0], center[1], center[2], grows]);
        out.extend_from_slice(&outer_center);
        out.extend_from_slice(&outer_corner);
        out.extend_from_slice(&inner_center);
        out.extend_from_slice(&inner_corner);
    }
}

/// One run of quads a slot draws: one map and look.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct QuadRun {
    pub look: QuadLook,
    pub image: Arc<Image>,
    pub records: StorageData,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub quads: usize,
}

/// `quads` as the runs the slots draw, in order: consecutive quads of one
/// map and look share a run, cut every [`QUADS_PER_SLOT`].
pub(in crate::app::model_preview) fn quad_runs(quads: &[QuadSprite]) -> Vec<QuadRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < quads.len() {
        let first = &quads[start];
        let mut end = start + 1;
        while end < quads.len() && end - start < QUADS_PER_SLOT && Arc::ptr_eq(&first.image, &quads[end].image) && first.look == quads[end].look {
            end += 1;
        }
        let mut floats = Vec::with_capacity((end - start) * 6 * RECORD_FLOATS);
        for quad in &quads[start..end] {
            quad_records(quad, &mut floats);
        }
        let bytes: Vec<u8> = floats.iter().flat_map(|value| value.to_le_bytes()).collect();
        runs.push(QuadRun { look: first.look, image: first.image.clone(), records: StorageData::new(Arc::from(bytes)), quads: end - start });
        start = end;
    }
    runs
}

#[derive(Default)]
struct FeedState {
    runs: Vec<QuadRun>,
    /// Runs past the slots this frame.
    left_out: usize,
}

/// This frame's runs, which the slots draw (module doc).
#[derive(Default)]
pub struct QuadFeed {
    state: Mutex<FeedState>,
}

impl QuadFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The frame's quads, in draw order, dealt to the slots.
    pub(in crate::app::model_preview) fn set(&self, quads: &[QuadSprite]) {
        let runs = quad_runs(quads);
        let mut state = self.lock();
        state.left_out = runs.len().saturating_sub(QUAD_SLOTS);
        state.runs = runs;
    }

    /// This frame's runs drawn, the quads they hold, and the runs past the
    /// slots.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize, usize) {
        let state = self.lock();
        (state.runs.len().min(QUAD_SLOTS), state.runs.iter().take(QUAD_SLOTS).map(|run| run.quads).sum(), state.left_out)
    }

    fn run(&self, slot: usize) -> Option<QuadRun> {
        self.lock().runs.get(slot).cloned()
    }
}

/// The quad stages: the corner read from the slot's records by vertex index
/// (past them, a point: nothing drawn), a flare's shares counted against
/// the depth; `flare.frag`'s plain and highlight branches.
pub fn quad_wgsl() -> String {
    format!(
        r#"
struct Draw {{
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth (apply the fix-up).
    params: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;

struct Record {{
    // w: 1 for a flare's corner.
    position: vec4<f32>,
    // The map coordinates, the highlight (below 0: none), the occlusion
    // factor (1 chained, 2 outer).
    uv: vec4<f32>,
    color: vec4<f32>,
    // The flare's centre; w: 1 when it grows with the chained share.
    center: vec4<f32>,
    // w: 1 when the patch is tested.
    outer: vec4<f32>,
    outer_corner: vec4<f32>,
    inner: vec4<f32>,
    inner_corner: vec4<f32>,
}};
@group(2) @binding(0) var<storage, read> records: array<Record>;

const NEAR: f32 = {PERSPECTIVE_NEAR_FRACTION:?};
const MOST_TAPS: i32 = {MOST_TAPS};

struct VsOut {{
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) highlight: f32,
}};

fn buffer_depth(clip: vec4<f32>) -> f32 {{
    let z = clip.z / clip.w;
    if (draw.params.x > 0.5) {{
        return z * 0.5 + 0.5;
    }}
    return z;
}}

// The GL's samples-passed share of a patch (`sprite_occlusion`): the pixels
// whose centres its rectangle covers on screen, each passing when the patch
// is at least as near as the depth (reversed); -1 when it covers none.
fn patch_share(center: vec3<f32>, corner: vec3<f32>) -> f32 {{
    let c = draw.view_proj * vec4<f32>(center, 1.0);
    if (c.w <= 0.0) {{
        return -1.0;
    }}
    let depth = buffer_depth(c);
    if (depth < 0.0 || depth > 1.0) {{
        return -1.0;
    }}
    let k = draw.view_proj * vec4<f32>(corner, 1.0);
    let ndc = c.xy / c.w;
    let half = abs(k.xy / max(k.w, NEAR) - ndc);
    let size = vec2<f32>(textureDimensions(scene_depth));
    // Rows as the GL's window rows: the renderer turns y at the end.
    let lo = clamp((ndc - half + vec2<f32>(1.0)) * 0.5 * size, vec2<f32>(-1.0), size + vec2<f32>(1.0));
    let hi = clamp((ndc + half + vec2<f32>(1.0)) * 0.5 * size, vec2<f32>(-1.0), size + vec2<f32>(1.0));
    let first = max(vec2<i32>(ceil(lo - vec2<f32>(0.5))), vec2<i32>(0));
    let end = min(vec2<i32>(ceil(hi - vec2<f32>(0.5))), vec2<i32>(size));
    if (end.x <= first.x || end.y <= first.y) {{
        return -1.0;
    }}
    let count = end - first;
    let step = max(1, (max(count.x, count.y) + MOST_TAPS - 1) / MOST_TAPS);
    var passed = 0u;
    var total = 0u;
    for (var y = first.y; y < end.y; y += step) {{
        for (var x = first.x; x < end.x; x += step) {{
            total += 1u;
            if (depth >= textureLoad(scene_depth, vec2<i32>(x, y), 0).r) {{
                passed += 1u;
            }}
        }}
    }}
    return f32(passed) / f32(total);
}}

@vertex
fn vs_quad(@location(0) unused: f32, @builtin(vertex_index) index: u32) -> VsOut {{
    var out: VsOut;
    out.position = vec4<f32>(0.0, 0.0, 0.0, 1.0) + vec4<f32>(unused * 0.0);
    out.uv = vec2<f32>(0.0);
    out.color = vec4<f32>(0.0);
    out.highlight = -1.0;
    if (index >= arrayLength(&records)) {{
        return out;
    }}
    let r = records[index];
    var world = r.position.xyz;
    var color = r.color;
    var clip = draw.view_proj * vec4<f32>(world, 1.0);
    if (r.position.w > 0.5) {{
        var chained = 1.0;
        var outer = 1.0;
        if (r.outer.w > 0.5) {{
            outer = patch_share(r.outer.xyz, r.outer_corner.xyz);
            if (outer < 0.0) {{
                return out;
            }}
            var inner = 1.0;
            if (r.inner.w > 0.5) {{
                inner = max(patch_share(r.inner.xyz, r.inner_corner.xyz), 0.0);
            }}
            chained = outer * inner;
            if (chained <= 0.0) {{
                return out;
            }}
        }}
        let factor = i32(r.uv.w + 0.5);
        if (factor == 1) {{
            color.a = color.a * chained;
        }} else if (factor == 2) {{
            color.a = color.a * outer;
        }}
        if (r.center.w > 0.5) {{
            let grow = clamp(chained * 0.5 + 0.5, 0.0, 1.0);
            world = r.center.xyz + (world - r.center.xyz) * grow;
        }}
        // `sprite_quad`: the corner brought to the centre's w and depth.
        let middle = draw.view_proj * vec4<f32>(r.center.xyz, 1.0);
        let k = draw.view_proj * vec4<f32>(world, 1.0);
        let scale = middle.w / max(k.w, NEAR);
        clip = vec4<f32>(k.xy * scale, middle.z, middle.w);
    }}
    if (draw.params.x > 0.5) {{
        clip.z = (clip.z + clip.w) * 0.5;
    }}
    clip.y = -clip.y;
    out.position = clip;
    out.uv = r.uv.xy;
    out.color = color;
    out.highlight = r.uv.z;
    return out;
}}

// `flare.frag`: colour times map, or Halo 2's highlight.
@fragment
fn fs_quad(i: VsOut) -> @location(0) vec4<f32> {{
    let t = textureSample(map, map_sampler, i.uv);
    let c = i.color;
    if (i.highlight < 0.0) {{
        return vec4<f32>(c.rgb * t.rgb, c.a * t.a);
    }}
    let square = t.rgb * t.rgb;
    let sixth = square * square * square;
    return vec4<f32>((vec3<f32>(1.0) - c.rgb) * i.highlight * sixth + t.rgb * c.rgb, c.a);
}}
"#
    )
}

fn quad_stage_source(label: &'static str, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(Arc::from(quad_wgsl())), entry: entry.to_owned() }
}

/// `look`'s state (module doc): no culling, depth not written.
pub(in crate::app::model_preview) fn quad_state(look: QuadLook) -> PassState {
    match look {
        QuadLook::Widget(blend) => {
            let base = pass_state(BLENDED, blend, true);
            PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual), cull: CullKey::NONE, ..base }
        }
        QuadLook::Antenna => {
            let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
            PassState {
                blend: [BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })); 4],
                depth_write: false,
                depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual),
                cull: CullKey::NONE,
                write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
                ..PassState::default()
            }
        }
        QuadLook::Flare { depth_tested } => {
            let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
            let compare = if depth_tested { wgpu::CompareFunction::GreaterEqual } else { wgpu::CompareFunction::Always };
            PassState {
                blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: add })); 4],
                depth_write: false,
                depth_compare: CompareKey::new(compare),
                cull: CullKey::NONE,
                write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
                ..PassState::default()
            }
        }
    }
}

/// One slot's material: whatever run the feed deals it this frame.
pub struct QuadSlot {
    slot: usize,
    entry: EntryName,
    feed: Arc<QuadFeed>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl QuadSlot {
    pub fn register(&self, cache: &mut ShaderCache) {
        cache.register(self.vertex.clone());
        cache.register(self.fragment.clone());
    }
}

impl MaterialPasses for QuadSlot {
    /// None for a slot the frame deals no run.
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        if entry != self.entry {
            return None;
        }
        let run = self.feed.run(self.slot)?;
        Some(PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: quad_state(run.look) })
    }

    /// The run's map, and the depth the flares' shares are counted against.
    fn draw_textures(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let Some(run) = self.feed.run(self.slot).filter(|_| entry == self.entry) else { return Vec::new() };
        vec![image_texture(&run.image), MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
    }

    fn draw_storage(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<StorageData> {
        match self.feed.run(self.slot).filter(|_| entry == self.entry) {
            Some(run) => vec![run.records],
            None => vec![StorageData::new(Arc::from(Vec::new()))],
        }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// What [`add_quad_slots`] put in a scene.
pub struct QuadSlots {
    pub feed: Arc<QuadFeed>,
    pub materials: Vec<Arc<QuadSlot>>,
    /// The slots' scene instance.
    pub instance: u32,
}

impl QuadSlots {
    pub fn register(&self, cache: &mut ShaderCache) {
        for material in &self.materials {
            material.register(cache);
        }
    }
}

/// The quad slots into `scene`: one mesh of [`QUAD_SLOTS`] placeholder
/// parts (each [`QUADS_PER_SLOT`] quads of indices over one unread float a
/// vertex), each its slot's material answering `entry`, all sorting from
/// one point; one instance tagged `OBJECT` at the identity (the records are
/// world space). `label` names the stages.
pub(in crate::app::model_preview) fn add_quad_slots(scene: &mut Scene, entry: EntryName, label: &'static str) -> QuadSlots {
    let feed = Arc::new(QuadFeed::default());
    let (vertex, fragment) = (quad_stage_source(label, "vs_quad"), quad_stage_source(label, "fs_quad"));
    let mut materials = Vec::with_capacity(QUAD_SLOTS);
    let mut parts = Vec::with_capacity(QUAD_SLOTS);
    let mut indices = Vec::with_capacity(QUAD_SLOTS * SLOT_INDICES as usize);
    for slot in 0..QUAD_SLOTS {
        let material = Arc::new(QuadSlot { slot, entry, feed: Arc::clone(&feed), vertex: vertex.clone(), fragment: fragment.clone() });
        let id = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry { passes: material.clone() });
        materials.push(material);
        let start = indices.len() as u32;
        indices.extend(0..SLOT_INDICES);
        parts.push(MeshPart { index_start: start, index_count: SLOT_INDICES, material: id, kind: PartKind::Transparent, sort: Some(SortPoint { position: [0.0; 3], farther: 0.0, plane: None }) });
    }
    // The quads go wherever the object's markers take them: no bounds to
    // cull by.
    let reach = 1.0e5;
    let mesh = MeshDesc {
        layout: particle_layout(),
        vertices: Arc::from(vec![0u8; SLOT_INDICES as usize * 4]),
        indices: Arc::from(indices),
        parts,
        streams: Vec::new(),
        bounds: Aabb { min: [-reach; 3], max: [reach; 3] },
    };
    scene.meshes.push(MeshEntry { desc: mesh });
    scene.instances.push(Instance {
        mesh: MeshId(scene.meshes.len() as u32 - 1),
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: DrawableTags::OBJECT,
        pick: PickId::NONE,
    });
    QuadSlots { feed, materials, instance: scene.instances.len() as u32 - 1 }
}

/// The quads' stage: `entry`'s slots in order into the LDR target, the depth
/// attached read-only (tested, and read for the flares' shares).
pub fn quad_stage(name: &'static str, entry: EntryName) -> StageDesc {
    StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: PassFilter::Transparent },
        entry,
        order: DrawOrder::BackToFront,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// The GL's share of a patch on the CPU (the shader's twin, for the tests):
/// `depth_at` reads the reversed depth buffer at a pixel of a `size` target;
/// `patch` is in pixels (centre, half extents, rows as the GL's window
/// rows) at buffer depth `depth`. None when it covers no pixel on screen.
#[cfg(test)]
pub fn patch_share(depth_at: impl Fn([i32; 2]) -> f32, size: [u32; 2], center: [f32; 2], half: [f32; 2], depth: f32) -> Option<f32> {
    let side = |axis: usize| {
        let extent = size[axis] as f32;
        let lo = (center[axis] - half[axis]).clamp(-1.0, extent + 1.0);
        let hi = (center[axis] + half[axis]).clamp(-1.0, extent + 1.0);
        let first = ((lo - 0.5).ceil() as i32).max(0);
        let end = ((hi - 0.5).ceil() as i32).min(size[axis] as i32);
        (first, end)
    };
    let ((x0, x1), (y0, y1)) = (side(0), side(1));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step = (((x1 - x0).max(y1 - y0) + MOST_TAPS as i32 - 1) / MOST_TAPS as i32).max(1);
    let (mut passed, mut total) = (0u32, 0u32);
    for y in (y0..y1).step_by(step as usize) {
        for x in (x0..x1).step_by(step as usize) {
            total += 1;
            if depth >= depth_at([x, y]) {
                passed += 1;
            }
        }
    }
    Some(passed as f32 / total as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::bitmaps::bitmap_texels::TextureImage;

    fn image() -> Arc<Image> {
        Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![255; 4].into()), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }))
    }

    fn looking_along_y() -> ViewFrame {
        ViewFrame { eye: [0.0; 3], forward: [0.0, 1.0, 0.0], right: [1.0, 0.0, 0.0], up: [0.0, 0.0, 1.0] }
    }

    fn sprite(rotation: f32) -> FlareSprite {
        FlareSprite {
            center: [0.0, 10.0, 0.0],
            extent: [2.0, 1.0],
            rotation,
            color: [1.0, 0.5, 0.25],
            alpha: 0.75,
            image: 0,
            highlight: Some(0.5),
            tint: None,
            depth_tested: true,
        }
    }

    fn plain(map: &Arc<Image>, look: QuadLook) -> QuadSprite {
        QuadSprite { image: map.clone(), look, corners: [[0.0; 5]; 4], colors: [[1.0; 4]; 4], flare: None }
    }

    /// `sprite_quad`'s corners: about the centre along right and up by the
    /// extents, in strip order, map v turned; a quarter turn swaps the axes.
    #[test]
    fn flare_corners_are_sprite_quads() {
        let view = looking_along_y();
        let corners = flare_corners(&sprite(0.0), &view);
        assert_eq!(corners[0], [-2.0, 10.0, -1.0, 0.0, 1.0]);
        assert_eq!(corners[3], [2.0, 10.0, 1.0, 1.0, 0.0]);
        let turned = flare_corners(&sprite(std::f32::consts::FRAC_PI_2), &view);
        // A quarter turn: x · 2 along up, y · 1 against right.
        assert!((turned[3][0] - -1.0).abs() < 1e-5 && (turned[3][2] - 2.0).abs() < 1e-5, "{:?}", turned[3]);
    }

    /// A flare quad's records carry its kind, highlight, factor, centre,
    /// growth and both patches; a plain quad's none of them. Control: the
    /// plain quad's kind and highlight differ.
    #[test]
    fn records_carry_the_flare_and_its_patches() {
        let view = looking_along_y();
        let patch = QuadPatch { center: [0.0, 9.0, 0.0], corner: [0.5, 9.0, 0.5] };
        let flare = QuadFlare { center: [0.0; 3], factor: OcclusionFactor::Outer, grows: true, highlight: None, occlusion: Some((patch, None)) };
        let quad = flare_quad(&sprite(0.0), image(), &view, flare);
        assert_eq!(quad.look, QuadLook::Flare { depth_tested: true });
        let mut out = Vec::new();
        quad_records(&quad, &mut out);
        assert_eq!(out.len(), 6 * RECORD_FLOATS);
        let first = &out[..RECORD_FLOATS];
        assert_eq!((first[3], first[6], first[7]), (1.0, 0.5, 2.0), "a flare, highlight 0.5, outer factor");
        assert_eq!(&first[8..12], &[1.0, 0.5, 0.25, 0.75]);
        assert_eq!(&first[12..16], &[0.0, 10.0, 0.0, 1.0], "the sprite's centre, growing");
        assert_eq!(&first[16..20], &[0.0, 9.0, 0.0, 1.0], "the outer patch, tested");
        assert_eq!(first[27], 0.0, "no inner patch");
        let xs: Vec<f32> = out.chunks(RECORD_FLOATS).map(|record| record[0]).collect();
        assert_eq!(xs, [-2.0, 2.0, -2.0, -2.0, 2.0, 2.0], "the strip's two triangles");
        let mut plain_out = Vec::new();
        quad_records(&plain(&image(), QuadLook::Widget(Gen3Blend::Additive)), &mut plain_out);
        assert_eq!((plain_out[3], plain_out[6]), (0.0, -1.0), "the control: a plain quad");
    }

    /// Runs keep the order and split at a change of map or look, and at the
    /// slot's size; the feed counts what the slots hold.
    #[test]
    fn runs_split_at_a_change_and_the_feed_counts_them() {
        let (a, b) = (image(), image());
        let add = QuadLook::Widget(Gen3Blend::Additive);
        let over = QuadLook::Widget(Gen3Blend::PreMultiplied);
        let quads = vec![plain(&a, add), plain(&a, add), plain(&a, over), plain(&b, over)];
        let runs = quad_runs(&quads);
        assert_eq!(runs.iter().map(|run| run.quads).collect::<Vec<_>>(), [2, 1, 1]);
        assert_eq!(runs[0].records.bytes.len(), 2 * 6 * RECORD_FLOATS * 4);
        let many = vec![plain(&a, add); QUADS_PER_SLOT + 2];
        assert_eq!(quad_runs(&many).iter().map(|run| run.quads).collect::<Vec<_>>(), [QUADS_PER_SLOT, 2]);
        let feed = QuadFeed::default();
        feed.set(&quads);
        assert_eq!(feed.counts(), (3, 4, 0));
        feed.set(&[]);
        assert_eq!(feed.counts(), (0, 0, 0));
    }

    /// The states: a widget quad blends as `gen3_set_blend` (premultiplied
    /// writes alpha, additive keeps it), tested at or nearer and not
    /// written; a flare adds `SRC_ALPHA, ONE` into colour, tested only when
    /// it says so.
    #[test]
    fn states_follow_the_gl_draws() {
        let premultiplied = quad_state(QuadLook::Widget(Gen3Blend::PreMultiplied));
        let additive = quad_state(QuadLook::Widget(Gen3Blend::Additive));
        assert_eq!(premultiplied.write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_eq!(additive.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert!(!premultiplied.depth_write && !additive.depth_write);
        assert_eq!(additive.depth_compare, CompareKey::new(wgpu::CompareFunction::GreaterEqual));
        assert_eq!(additive.cull, CullKey::NONE);
        let opaque = quad_state(QuadLook::Widget(Gen3Blend::Opaque));
        assert!(!opaque.depth_write, "the widgets' state writes no depth, whatever the blend");
        let flare = quad_state(QuadLook::Flare { depth_tested: false });
        assert_eq!(flare.depth_compare, CompareKey::new(wgpu::CompareFunction::Always));
        assert_eq!(flare.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(quad_state(QuadLook::Flare { depth_tested: true }).depth_compare, CompareKey::new(wgpu::CompareFunction::GreaterEqual));
        // SW-H2CE: a dx9 antenna, source alpha over its inverse into colour
        // only, under the widgets' depth; the control: gen3's alpha blend
        // (a spring's) writes alpha.
        let antenna = quad_state(QuadLook::Antenna);
        let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        assert_eq!(antenna.blend[0], BlendKey::new(Some(wgpu::BlendState { color: over, alpha: over })));
        assert_eq!(antenna.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!((antenna.depth_write, antenna.depth_compare), (false, CompareKey::new(wgpu::CompareFunction::GreaterEqual)));
        assert_ne!(quad_state(QuadLook::Widget(Gen3Blend::AlphaBlend)).write_mask[0], antenna.write_mask[0]);
    }

    /// The share counts the pixels whose centres the rectangle covers: a
    /// wall at depth 0.5 over the left half of a 64² target hides a patch
    /// behind it, not one in front; across its edge half; half off the
    /// screen only the on-screen half counts (the GL's queries are clipped
    /// to the window, unlike the level layers' unclipped rule); wholly off
    /// it, or covering no pixel centre, none.
    #[test]
    fn the_share_counts_the_covered_pixels_on_screen() {
        let wall = |at: [i32; 2]| if at[0] < 32 { 0.5 } else { 0.0 };
        let size = [64, 64];
        assert_eq!(patch_share(wall, size, [16.0, 32.0], [4.0, 4.0], 0.25), Some(0.0), "behind the wall");
        assert_eq!(patch_share(wall, size, [16.0, 32.0], [4.0, 4.0], 0.75), Some(1.0), "in front of it");
        assert_eq!(patch_share(wall, size, [32.0, 32.0], [4.0, 4.0], 0.25), Some(0.5), "across its edge");
        assert_eq!(patch_share(wall, size, [64.0, 32.0], [4.0, 4.0], 0.25), Some(1.0), "half off the screen: the on-screen half");
        assert_eq!(patch_share(wall, size, [-10.0, 32.0], [4.0, 4.0], 0.25), None, "off the screen");
        assert_eq!(patch_share(wall, size, [40.2, 32.0], [0.1, 4.0], 0.25), None, "between pixel centres");
        // A patch past MOST_TAPS pixels a side strides, and still reads a
        // wall down its middle as half.
        let wide = |at: [i32; 2]| if at[0] < 512 { 0.5 } else { 0.0 };
        let share = patch_share(wide, [1024, 1024], [512.0, 512.0], [400.0, 400.0], 0.25).unwrap();
        assert!((share - 0.5).abs() < 0.02, "{share}");
    }

    /// The WGSL parses and validates; a slot without a run draws nothing;
    /// the slots are one transparent instance tagged OBJECT.
    #[test]
    fn the_stages_validate_and_empty_slots_draw_nothing() {
        let source = quad_wgsl();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the quad WGSL validates");
        let mut scene = Scene::default();
        let entry = EntryName("test quads");
        let slots = add_quad_slots(&mut scene, entry, "test quads");
        assert_eq!(slots.materials.len(), QUAD_SLOTS);
        assert_eq!(scene.instances[slots.instance as usize].tags, DrawableTags::OBJECT);
        assert!(slots.materials[0].pass(entry, VertexKind::World).is_none());
        slots.feed.set(&[plain(&image(), QuadLook::Widget(Gen3Blend::Additive))]);
        assert!(slots.materials[0].pass(entry, VertexKind::World).is_some());
        assert!(slots.materials[1].pass(entry, VertexKind::World).is_none(), "the second slot has no run");
        assert!(slots.materials[0].pass(EntryName("other"), VertexKind::World).is_none());
        let stage = quad_stage("test quads", entry);
        assert!(stage.depth_read_only, "the flares read the depth they test");
    }
}
