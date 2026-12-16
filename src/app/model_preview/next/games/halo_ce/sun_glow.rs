//! Halo CE's sun glow (G-CE2): `rasterizer_sun_glow_draw` MCC `0x850360`
//! (`rasterizer_dx9_lights.c`), drawn last by `rasterizer_lens_flares_draw`
//! (MCC `0x839E40`) for each queued flare whose occlusion count is above 0,
//! in the main window, whose lens flare has `occlusion radius` 50 or the
//! `sun` flag (`byte_C5517E`, set, gates it).
//!
//! The rules, read from MCC (`haloce_mcc_tag_test.exe`):
//!
//! - **Square** ([`sun_glow_square`]). The sun point is the flare's position
//!   plus its packed forward times the occlusion radius; the glow's world
//!   size `R = occlusion radius × 1.25` (drawn only when above 0 and the
//!   point lies in front of the eye). Projected to pixels as the game's
//!   D3D9 rule has it (`((ndc + 1) × size − 1) / 2`), half sizes `R × p₀₀ ×
//!   W / 2w` and `R × p₁₁ × H / 2w`, the four sides floored (clamped to
//!   ±32767); its depth `min(z / w, 1)` (MCC's depth is reversed: the
//!   structure passes test `GREATEREQUAL`, so `GREATEREQUAL` at the sun's
//!   depth passes where nothing nearer hides it).
//! - **Fade** ([`sun_glow_fade`]). `θ` the angle from the view axis to the
//!   flare; `x = sin θ × r₄₀ / r_B × (4/3) / aspect` with `r_a = √(sin² a +
//!   sin²(atan(tan a ÷ or × 4/3)))` (40° divided, the view's half field of
//!   view `B` multiplied), fade `saturate((cos(asin x) − cos 45°) / (1 − cos
//!   45°))`, 0 past `x = 1` (the game's NaN writes alpha 0). The game's `B`
//!   is `render_camera.field_of_view / 0.785 / 2` (`dword_C1FD74`); here
//!   the view's own horizontal half field of view, `atan(1 / p₀₀)`.
//! - **Mask** (effect 77 `sun_glow_draw.psh`, `lens_flare.vsh`): pass 1
//!   `clear_alpha` (alpha only, no depth) over the square, pass 2
//!   `write_alpha` (alpha only, depth `GREATEREQUAL` at the sun's depth, no
//!   depth write, the `rasterizer data` `glow` bitmap clamped and linear):
//!   `t0.a × 4`. The game writes the frame's alpha (target 1); here a frame
//!   target of its own ([`SUN_GLOW_MASK`]), cleared whole (only the square
//!   is read), so the level's alpha stays as it was.
//! - **Copy** (`sub_84FD70`, effect 76 `sun_glow_convolve.psh` P0,
//!   `convolution.vsh`): into each of targets 6 and 7 (64 × 64, `B8G8R8A8`,
//!   `rasterizer_primary_targets_initialize`'s table) a full quad, `T0` the
//!   square's part of the mask (`(u × (r − l) + l) / W`, `(v × (b − t) + t)
//!   / H`), `T1` the glow: `rgb = mask`, `a = glow.a × 192/255 × 2`, no
//!   blend, every channel.
//! - **Blur** (`sub_84F950(6, 7, 4)`, effect 76 P1): four passes, 6 → 7 →
//!   6 → 7 → 6 (the result in 6), each sampling its source at the four
//!   diagonal half texels (`±1/128`, `0xB34F30`) border-addressed (black)
//!   and linear: `rgb = ((t0.b + t1.b)/2 + (t2 + t3)/2) × c0` (`c0` 1 the
//!   first pass, ½ after), blended `DESTALPHA, ZERO` into RGB only (the
//!   destination's alpha, the copy's glow, weights every pass).
//! - **Draw** (effect 77 P0, `lens_flare.vsh`): sixteen quads from target 6
//!   into the frame, quad `i` the square grown by `((i/16 × 80) − 4)/32` of
//!   its half size on each side, vertex alpha `⌊fade/(i+1) × 255⌋ / 255`:
//!   `a = saturate(2 t0.b − 1)`, `rgb = lerp((0.69, 0.69, 0.50), 1, a) ×
//!   t0`, blended `SRCALPHA, ONE` into RGB, no depth.
//!
//! The occlusion count: the flare's own occlusion square measured as the
//! flare stage measures it (`flares::FLARE_WGSL`), here in the mask's vertex
//! stage; a sun glow whose share is 0 (or whose square is wholly off
//! screen) writes no mask, and so draws nothing. Frame targets here are
//! stored as the stages store every target (y turned), so each sampled
//! frame target reads `v` turned; the glow bitmap reads as the game reads
//! it. Not ported: the forward's 11/11/10 packing.

use std::sync::Arc;

use super::flares::{CeFlareTag, FlareCamera, FlareSource, FlareTable, occlusion_square};
use super::materials::image_texture;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use blam_render::sky_atm::atmosphere_fog_reach::screen_quad_layout;
use blam_render::sky_atm::atmosphere_fog_reach::screen_quad_mesh;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::StageDesc;
use blam_render::render::render_stages::ClearValues;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetDesc;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_tags::bitmap::SamplerKind;
use blam_sim::math::real_math::dot;

/// The mask pass (effect 77 passes 1 and 2).
pub const SUN_GLOW_MASK_ENTRY: EntryName = EntryName("ce sun glow mask");
/// The copy into targets 6 and 7 (effect 76 pass 0).
pub const SUN_GLOW_COPY: EntryName = EntryName("ce sun glow copy");
/// The four blur passes (effect 76 pass 1), by pass.
pub const SUN_GLOW_BLUR: [EntryName; 4] = [EntryName("ce sun glow blur 0"), EntryName("ce sun glow blur 1"), EntryName("ce sun glow blur 2"), EntryName("ce sun glow blur 3")];
/// The sixteen quads into the frame (effect 77 pass 0).
pub const SUN_GLOW_DRAW: EntryName = EntryName("ce sun glow");
/// What a sun glow instance is tagged (drawn only by its own stages' sets).
pub const SUN_GLOW_TAGS: DrawableTags = DrawableTags::FLARE;
/// The pick kind of sun glow instances.
pub const SUN_GLOW_PICK_KIND: u8 = 12;

/// The level frame's mask target (the frame's alpha in the game), the
/// scene's size: `FrameDesc::targets` 3 of every level frame
/// (`structure::ce_frame_targets`).
pub const SUN_GLOW_MASK: TargetRef = TargetRef::Frame(3);
/// The game's targets 6 and 7: `FrameDesc::targets` 4 and 5.
pub const SUN_GLOW_A: TargetRef = TargetRef::Frame(4);
pub const SUN_GLOW_B: TargetRef = TargetRef::Frame(5);
/// Targets 6 and 7's side.
pub const SUN_GLOW_SIDE: u32 = 64;
/// Quads the draw adds.
pub const SUN_GLOW_QUADS: u32 = 16;
/// Bytes of a sun glow block after the header: four rows.
pub const SUN_GLOW_BLOCK: usize = 64;

/// The sun glow's three frame targets, in [`SUN_GLOW_MASK`],
/// [`SUN_GLOW_A`], [`SUN_GLOW_B`] order.
pub fn sun_glow_targets() -> [TargetDesc; 3] {
    [
        TargetDesc { name: "ce sun glow mask", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        TargetDesc { name: "ce sun glow 6", format: wgpu::TextureFormat::Rgba8Unorm, size: Some([SUN_GLOW_SIDE, SUN_GLOW_SIDE]) },
        TargetDesc { name: "ce sun glow 7", format: wgpu::TextureFormat::Rgba8Unorm, size: Some([SUN_GLOW_SIDE, SUN_GLOW_SIDE]) },
    ]
}

/// Whether `tag` draws a sun glow (`occlusion radius == 50` or `sun`).
pub fn draws_sun_glow(tag: &CeFlareTag) -> bool {
    tag.occlusion_radius == 50.0 || tag.sun
}

/// The glow's square as `0x850360` works it out for a view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunGlowSquare {
    /// `(left, top, right, bottom)` in the game's pixels (y down), floored.
    pub rect: [f32; 4],
    /// Half its width and height in pixels, unfloored (the draw grows the
    /// quads by them).
    pub half: [f32; 2],
    /// Its depth, wgpu's `0..1` reversed.
    pub depth: f32,
    /// [`sun_glow_fade`].
    pub fade: f32,
}

/// The fade of a flare at `to_flare` from the eye (module doc).
pub fn sun_glow_fade(view: &View, to_flare: [f32; 3]) -> f32 {
    let length = dot(to_flare, to_flare).sqrt();
    let direction = if length < 0.0001 { to_flare } else { to_flare.map(|c| c / length) };
    let forward = {
        let f = view.forward;
        let l = dot(f, f).sqrt();
        if l < 0.0001 { f } else { f.map(|c| c / l) }
    };
    let sine = dot(direction, forward).clamp(-1.0, 1.0).acos().sin();
    let reference = |a: f32, divide: bool| {
        let other = if divide { (a.tan() / (4.0 / 3.0)).atan() } else { (a.tan() * (4.0 / 3.0)).atan() };
        (a.sin() * a.sin() + other.sin() * other.sin()).sqrt()
    };
    let p00 = view.projection[0][0].abs().max(1e-6);
    let half_fov = (1.0 / p00).atan();
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let x = sine * (reference(40f32.to_radians(), true) / reference(half_fov, false)) * ((4.0 / 3.0) / (w / h));
    if x.is_nan() || x > 1.0 {
        return 0.0;
    }
    let cos45 = std::f32::consts::FRAC_PI_4.cos();
    ((x.asin().cos() - cos45) / (1.0 - cos45)).clamp(0.0, 1.0)
}

/// `0x850360`'s square of `source` (its tag `tag`) in `view`; `None` where
/// the game draws none (no size, or the sun point behind the eye).
pub fn sun_glow_square(tag: &CeFlareTag, source: &FlareSource, view: &View) -> Option<SunGlowSquare> {
    let size = tag.occlusion_radius * 1.25;
    if size <= 0.0 {
        return None;
    }
    let (position, forward) = source.at(view.position);
    let sun: [f32; 3] = std::array::from_fn(|k| position[k] + forward[k] * tag.occlusion_radius);
    let c = view.clip(sun);
    if c[3] <= 0.0 {
        return None;
    }
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let (x, y) = (c[0] / c[3], c[1] / c[3]);
    let cx = ((x + 1.0) * w - 1.0) * 0.5;
    let cy = ((1.0 - y) * h - 1.0) * 0.5;
    let z = c[2] / c[3];
    let depth = if view.depth == DepthConvention::GlFixup { (z + 1.0) * 0.5 } else { z }.min(1.0);
    let hw = view.projection[0][0].abs() * size * 0.5 / c[3] * w;
    let hh = view.projection[1][1].abs() * size * 0.5 / c[3] * h;
    let side = |v: f32| v.clamp(-32767.0, 32767.0).floor();
    let to_flare: [f32; 3] = std::array::from_fn(|k| position[k] - view.position[k]);
    Some(SunGlowSquare { rect: [side(cx - hw), side(cy - hh), side(cx + hw), side(cy + hh)], half: [hw, hh], depth, fade: sun_glow_fade(view, to_flare) })
}

/// Quad `i` of the draw: the square grown by `((i/16 × 80) − 4)/32` of its
/// half size on each side, and its vertex alpha.
pub fn sun_glow_quad(square: &SunGlowSquare, i: u32) -> ([f32; 4], f32) {
    let grow = ((i as f32 * 0.0625 * 80.0) - 4.0) * 0.03125;
    let [l, t, r, b] = square.rect;
    let [hw, hh] = square.half;
    let alpha = ((square.fade / (i as f32 + 1.0)) * 255.0).trunc().clamp(0.0, 255.0) / 255.0;
    ([l - hw * grow, t - hh * grow, r + hw * grow, b + hh * grow], alpha)
}

/// What every sun glow stage module starts with: the block and the quad in
/// the game's pixels.
const PRELUDE: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;

struct VsIn {
    @location(0) corner: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
};

// `lens_flare.vsh`'s screen rows: a pixel `(x, y)` of the game (y down) to
// its ndc (`2x/W - 1 - 1/W`, `1 + 1/H - 2y/H`), then the stages' y turn.
fn screen_quad(corner: vec2<f32>, quad: vec4<f32>, size: vec2<f32>, z: f32, drawn: bool) -> vec4<f32> {
    let p = mix(quad.xy, quad.zw, corner);
    let ndc = vec2<f32>((2.0 * p.x - 1.0) / size.x - 1.0, 1.0 - (2.0 * p.y - 1.0) / size.y);
    var w = 1.0;
    if (!drawn) {
        w = 0.0;
    }
    return vec4<f32>(ndc.x * w, -ndc.y * w, z * w, w);
}

// `convolution.vsh`'s full quad: corner (0, 0) the target's top left.
fn full_quad(corner: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(2.0 * corner.x - 1.0, 2.0 * corner.y - 1.0, 0.0, 1.0);
}

// A game texture coordinate of a frame target, as the stages store it.
fn turned(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x, 1.0 - uv.y);
}
"#;

/// The mask module: `write_alpha` and the occlusion gate.
const MASK_WGSL: &str = r#"
@group(1) @binding(0) var glow: texture_2d<f32>;
@group(1) @binding(1) var glow_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;

// The flare's occlusion share (`flares::FLARE_WGSL`): the share of the
// square's on-screen taps the depth does not hide; -1 with none on screen.
fn occlusion_share() -> f32 {
    let p = draw.c;
    if (p.w <= 0.0) {
        return -1.0;
    }
    var z = p.z / p.w;
    if (draw.params.x > 0.5) {
        z = (z + 1.0) * 0.5;
    }
    let size = vec2<f32>(textureDimensions(scene_depth));
    let centre = p.xy / p.w;
    var seen = 0.0;
    var on = 0.0;
    let n = 8u;
    for (var j = 0u; j < n; j = j + 1u) {
        for (var i = 0u; i < n; i = i + 1u) {
            let f = (vec2<f32>(f32(i), f32(j)) + vec2<f32>(0.5)) / f32(n) * 2.0 - vec2<f32>(1.0);
            let ndc = centre + f * draw.d.xy;
            if (abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0) {
                continue;
            }
            let pixel = vec2<i32>(vec2<f32>((ndc.x + 1.0) * 0.5, (ndc.y + 1.0) * 0.5) * size);
            let clamped = clamp(pixel, vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
            on = on + 1.0;
            if (z >= textureLoad(scene_depth, clamped, 0).r) {
                seen = seen + 1.0;
            }
        }
    }
    if (on == 0.0) {
        return -1.0;
    }
    return seen / on;
}

@vertex
fn vs_mask(v: VsIn) -> VsOut {
    var out: VsOut;
    let share = occlusion_share();
    let counted = share >= 0.0 && (draw.d.z > 0.5 || share > 0.0);
    out.clip = screen_quad(v.corner, draw.a, draw.b.xy, draw.b.z, draw.b.w > 0.5 && counted);
    out.uv = v.corner;
    out.alpha = 1.0;
    return out;
}

// `sun_glow_draw.psh` `main_T0_P2` (`write_alpha`), into every channel of
// the mask.
@fragment
fn fs_mask(i: VsOut) -> @location(0) vec4<f32> {
    let t0 = textureSample(glow, glow_sampler, i.uv);
    return vec4<f32>(clamp(t0.a * 4.0, 0.0, 1.0));
}
"#;

/// The copy module (`sub_84FD70`).
const COPY_WGSL: &str = r#"
@group(1) @binding(0) var mask: texture_2d<f32>;
@group(1) @binding(1) var mask_sampler: sampler;
@group(1) @binding(2) var glow: texture_2d<f32>;
@group(1) @binding(3) var glow_sampler: sampler;

@vertex
fn vs_full(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = full_quad(v.corner);
    out.uv = v.corner;
    out.alpha = 1.0;
    return out;
}

// `sun_glow_convolve.psh` `main_T0_P0`: `T0` the square's part of the
// mask (c13, c14), `T1` the glow.
@fragment
fn fs_copy(i: VsOut) -> @location(0) vec4<f32> {
    let t0_uv = vec2<f32>(i.uv.x * draw.a.x + draw.a.y, i.uv.y * draw.a.z + draw.a.w);
    let t0 = textureSample(mask, mask_sampler, turned(t0_uv));
    let t1 = textureSample(glow, glow_sampler, i.uv);
    return vec4<f32>(vec3<f32>(t0.a), clamp(t1.a * 192.0 / 255.0 * 2.0, 0.0, 1.0));
}
"#;

/// The blur module (`sub_84F950`).
const BLUR_WGSL: &str = r#"
@group(1) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs_full(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = full_quad(v.corner);
    out.uv = v.corner;
    out.alpha = 1.0;
    return out;
}

// A linear sample with D3D9's border address (black outside).
fn border_sample(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(source));
    let p = uv * vec2<f32>(size) - vec2<f32>(0.5);
    let base = floor(p);
    let f = p - base;
    let origin = vec2<i32>(base);
    var texel: array<vec4<f32>, 4>;
    for (var k = 0; k < 4; k = k + 1) {
        let at = origin + vec2<i32>(k % 2, k / 2);
        if (at.x < 0 || at.y < 0 || at.x >= size.x || at.y >= size.y) {
            texel[k] = vec4<f32>(0.0);
        } else {
            texel[k] = textureLoad(source, at, 0);
        }
    }
    return mix(mix(texel[0], texel[1], f.x), mix(texel[2], texel[3], f.x), f.y);
}

// `sun_glow_convolve.psh` `main_T0_P1`: the four diagonal half texels
// (c13-c20, `0xB34F30`), times `c0.a`.
@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let half = 1.0 / 128.0;
    let t0 = border_sample(turned(i.uv + vec2<f32>(-half, -half)));
    let t1 = border_sample(turned(i.uv + vec2<f32>(half, half)));
    let t2 = border_sample(turned(i.uv + vec2<f32>(-half, half)));
    let t3 = border_sample(turned(i.uv + vec2<f32>(half, -half)));
    let a = (t0.b + t1.b) * 0.5;
    let rgb = (vec3<f32>(a) + (t2.rgb + t3.rgb) * 0.5) * draw.a.x;
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

/// The draw module (effect 77 pass 0).
const DRAW_WGSL: &str = r#"
@group(1) @binding(0) var glow_target: texture_2d<f32>;
@group(1) @binding(1) var glow_sampler: sampler;

@vertex
fn vs_draw(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = screen_quad(v.corner, draw.a, draw.b.xy, 0.5, draw.b.w > 0.5);
    out.uv = v.corner;
    out.alpha = draw.b.z;
    return out;
}

// `sun_glow_draw.psh` `main_T0_P0`.
@fragment
fn fs_draw(i: VsOut) -> @location(0) vec4<f32> {
    let t0 = textureSample(glow_target, glow_sampler, turned(i.uv));
    let a = clamp(2.0 * t0.b - 1.0, 0.0, 1.0);
    let c0 = vec3<f32>(0.6901960784313725, 0.6901960784313725, 0.5019607843137254);
    return vec4<f32>(mix(c0, vec3<f32>(1.0), a) * t0.rgb, i.alpha);
}
"#;

/// A module's whole source: the prelude and its body.
pub fn sun_glow_source(body: &str) -> String {
    let mut source = String::with_capacity(PRELUDE.len() + body.len());
    source.push_str(PRELUDE);
    source.push_str(body);
    source
}

/// The four modules' bodies: mask, copy, blur, draw.
pub const SUN_GLOW_MODULES: [&str; 4] = [MASK_WGSL, COPY_WGSL, BLUR_WGSL, DRAW_WGSL];

fn stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(Arc::clone(source)), entry: entry.to_owned() }
}

fn rgb() -> u8 {
    (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8
}

/// `write_alpha`: no blend, depth `GREATEREQUAL` (the game's, on MCC's
/// reversed depth), not written, nothing culled.
pub fn mask_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::GreaterEqual),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The copy: no blend, no depth, every channel.
pub fn copy_state() -> PassState {
    PassState { depth_write: false, depth_compare: CompareKey::new(wgpu::CompareFunction::Always), cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() }
}

/// A blur pass: `DESTALPHA, ZERO` into RGB.
pub fn blur_state() -> PassState {
    let weighted = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::DstAlpha, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState { blend: [BlendKey::new(Some(wgpu::BlendState { color: weighted, alpha: keep })); 4], write_mask: [rgb(); 4], ..copy_state() }
}

/// The draw: `SRCALPHA, ONE` into RGB, no depth test.
pub fn draw_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState { blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: keep })); 4], write_mask: [rgb(); 4], ..copy_state() }
}

fn linear_clamp() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// One sun-capable flare source, placed: its square instance (the mask,
/// copy and blur draw it) and its draw instance (sixteen quads).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SunGlowEntry {
    /// The [`FlareTable::sources`] index.
    pub source: usize,
    pub square: u32,
    pub draw: u32,
}

/// What the sun glow material reads.
pub struct SunGlowTable {
    pub flares: Arc<FlareTable>,
    pub entries: Vec<SunGlowEntry>,
}

/// The one sun glow material: every pass, keyed by entry.
pub struct SunGlowMaterial {
    table: Arc<SunGlowTable>,
    glow: Arc<Image>,
    passes: Vec<(EntryName, PassRef)>,
    stages: Vec<ShaderStage>,
}

impl SunGlowMaterial {
    fn entry_of(&self, instance: u32) -> Option<&SunGlowEntry> {
        self.table.entries.iter().find(|entry| entry.square == instance || entry.draw == instance)
    }

    fn glow_texture(&self) -> MaterialTexture {
        // Sampler: clamp, linear (`0x850360`'s and `0x84FD70`'s states).
        MaterialTexture { sampler: linear_clamp(), ..image_texture(&self.glow) }
    }
}

fn put(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The block of `entry` for sun `source` (tag `tag`) in `view`, quad
/// `part` of the draw ([`SUN_GLOW_BLOCK`] bytes; a square the game would
/// not draw collapses).
pub fn sun_glow_block(entry: EntryName, tag: &CeFlareTag, source: &FlareSource, view: &View, part: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SUN_GLOW_BLOCK);
    let square = sun_glow_square(tag, source, view);
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    if entry == SUN_GLOW_MASK_ENTRY {
        let camera = FlareCamera::of(view);
        let (centre, r) = occlusion_square(tag, source, &camera);
        let clip = view.clip(centre);
        let (ex, ey) = if clip[3] > 0.0 { (r * view.projection[0][0].abs() / clip[3], r * view.projection[1][1].abs() / clip[3]) } else { (0.0, 0.0) };
        match square {
            Some(s) => {
                put(&mut bytes, &s.rect);
                put(&mut bytes, &[w, h, s.depth, 1.0]);
            }
            None => put(&mut bytes, &[0.0; 8]),
        }
        put(&mut bytes, &clip);
        put(&mut bytes, &[ex, ey, if tag.no_occlusion_test { 1.0 } else { 0.0 }, 0.0]);
    } else if entry == SUN_GLOW_DRAW {
        match square {
            Some(s) => {
                let (quad, alpha) = sun_glow_quad(&s, part);
                put(&mut bytes, &quad);
                put(&mut bytes, &[w, h, alpha, 1.0]);
            }
            None => put(&mut bytes, &[0.0; 8]),
        }
        put(&mut bytes, &[0.0; 8]);
    } else {
        put(&mut bytes, &[0.0; 16]);
    }
    bytes
}

/// The copy's rows: `T0 = (u × (r − l)/W + l/W, v × (b − t)/H + t/H)` for
/// the square in a frame view of `size`.
pub fn sun_glow_copy_rows(square: &SunGlowSquare, size: [u32; 2]) -> [f32; 4] {
    let [w, h] = size.map(|side| side.max(1) as f32);
    let [l, t, r, b] = square.rect;
    [(r - l) / w, l / w, (b - t) / h, t / h]
}

impl MaterialPasses for SunGlowMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        self.passes.iter().find(|(name, _)| *name == entry).map(|(_, pass)| pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = draw;
        if entry == SUN_GLOW_MASK_ENTRY {
            vec![self.glow_texture(), MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
        } else if entry == SUN_GLOW_COPY {
            vec![MaterialTexture::frame(SUN_GLOW_MASK, linear_clamp()), self.glow_texture()]
        } else if let Some(pass) = SUN_GLOW_BLUR.iter().position(|blur| *blur == entry) {
            // 6 → 7 → 6 → 7 → 6: pass k reads 6 when k is even.
            vec![MaterialTexture::frame(if pass % 2 == 0 { SUN_GLOW_A } else { SUN_GLOW_B }, SamplerState::point_clamp())]
        } else if entry == SUN_GLOW_DRAW {
            vec![MaterialTexture::frame(SUN_GLOW_A, linear_clamp())]
        } else {
            Vec::new()
        }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(found) = self.entry_of(draw.instance) else { return vec![0u8; SUN_GLOW_BLOCK] };
        let flares = &self.table.flares;
        let Some(source) = flares.sources.get(found.source) else { return vec![0u8; SUN_GLOW_BLOCK] };
        let Some(tag) = flares.tags.get(source.tag) else { return vec![0u8; SUN_GLOW_BLOCK] };
        if let Some(pass) = SUN_GLOW_BLUR.iter().position(|blur| *blur == entry) {
            let mut bytes = Vec::with_capacity(SUN_GLOW_BLOCK);
            put(&mut bytes, &[if pass == 0 { 1.0 } else { 0.5 }, 0.0, 0.0, 0.0]);
            put(&mut bytes, &[0.0; 12]);
            return bytes;
        }
        if entry == SUN_GLOW_COPY {
            // The copy's stage keeps the main view (its viewport the 64²
            // target), so the square is the main view's.
            let rows = sun_glow_square(tag, source, draw.view).map_or([0.0; 4], |s| sun_glow_copy_rows(&s, draw.view.size));
            let mut bytes = Vec::with_capacity(SUN_GLOW_BLOCK);
            put(&mut bytes, &rows);
            put(&mut bytes, &[0.0; 12]);
            return bytes;
        }
        sun_glow_block(entry, tag, source, draw.view, draw.part)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// The level's sun glows as placed.
#[derive(Default)]
pub struct CeSunGlow {
    pub table: Option<Arc<SunGlowTable>>,
    /// The scene instances placed (`first..first + 2 × entries`).
    pub instances: std::ops::Range<u32>,
    pub notes: Vec<String>,
}

impl CeSunGlow {
    /// The suns `view` draws, of the flare instances `flares` it draws (the
    /// lens flare stage's set), with their squares; a sun whose square the
    /// game would not draw, or whose fade is 0 (its quads add nothing), is
    /// left out.
    pub fn visible(&self, view: &View, flares: &[u32]) -> Vec<SunGlowEntry> {
        let Some(table) = &self.table else { return Vec::new() };
        table
            .entries
            .iter()
            .filter(|entry| flares.contains(&(table.flares.first_instance + entry.source as u32)))
            .filter(|entry| {
                let source = &table.flares.sources[entry.source];
                sun_glow_square(&table.flares.tags[source.tag], source, view).is_some_and(|square| square.fade > 0.0)
            })
            .copied()
            .collect()
    }
}

/// The sun glows of `flares` (every source whose tag draws one) placed into
/// `scene`: one material, a square mesh and a sixteen-quad mesh, two
/// instances a sun. `None` (noted) without the `glow` bitmap.
pub fn ce_place_sun_glow(reader: &TagReader, flares: &Arc<FlareTable>, scene: &mut Scene) -> CeSunGlow {
    let mut out = CeSunGlow::default();
    let suns: Vec<usize> = flares.sources.iter().enumerate().filter(|(_, source)| flares.tags.get(source.tag).is_some_and(draws_sun_glow)).map(|(i, _)| i).collect();
    if suns.is_empty() {
        return out;
    }
    let glow = match super::dynamic_lights::rasterizer_data_map(reader, "glow", SamplerKind::Texture2D) {
        Ok(glow) => glow,
        Err(why) => {
            out.notes.push(format!("sun glow: {why}"));
            return out;
        }
    };
    let sources: Vec<Arc<str>> = SUN_GLOW_MODULES.iter().map(|body| Arc::from(sun_glow_source(body))).collect();
    let mask = (stage("ce sun glow mask", &sources[0], "vs_mask"), stage("ce sun glow mask", &sources[0], "fs_mask"));
    let copy = (stage("ce sun glow copy", &sources[1], "vs_full"), stage("ce sun glow copy", &sources[1], "fs_copy"));
    let blur = (stage("ce sun glow blur", &sources[2], "vs_full"), stage("ce sun glow blur", &sources[2], "fs_blur"));
    let drawn = (stage("ce sun glow", &sources[3], "vs_draw"), stage("ce sun glow", &sources[3], "fs_draw"));
    let layout = screen_quad_layout().id();
    let pass = |(vertex, fragment): &(ShaderStage, ShaderStage), state: PassState| PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout, interface: None, state };
    let mut passes = vec![(SUN_GLOW_MASK_ENTRY, pass(&mask, mask_state())), (SUN_GLOW_COPY, pass(&copy, copy_state())), (SUN_GLOW_DRAW, pass(&drawn, draw_state()))];
    passes.extend(SUN_GLOW_BLUR.iter().map(|&entry| (entry, pass(&blur, blur_state()))));
    let stages = vec![mask.0, mask.1, copy.0, copy.1, blur.0, blur.1, drawn.0, drawn.1];
    let first = scene.instances.len() as u32;
    let entries: Vec<SunGlowEntry> = suns.iter().enumerate().map(|(k, &source)| SunGlowEntry { source, square: first + 2 * k as u32, draw: first + 2 * k as u32 + 1 }).collect();
    let table = Arc::new(SunGlowTable { flares: Arc::clone(flares), entries });
    let material = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes: Arc::new(SunGlowMaterial { table: Arc::clone(&table), glow, passes, stages }) });
    let square_mesh = MeshId(scene.meshes.len() as u32);
    let mut quad = screen_quad_mesh(material);
    quad.parts[0].kind = PartKind::Transparent;
    scene.meshes.push(MeshEntry { desc: quad });
    // Sixteen quads, a part each (the draw's quad `i` is part `i`).
    let mut vertices: Vec<u8> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut parts = Vec::new();
    for k in 0..SUN_GLOW_QUADS {
        for corner in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
            vertices.extend(corner.iter().flat_map(|v| v.to_le_bytes()));
        }
        let base = 4 * k;
        let start = indices.len() as u32;
        indices.extend([base, base + 1, base + 2, base + 2, base + 1, base + 3]);
        parts.push(MeshPart { index_start: start, index_count: 6, material, kind: PartKind::Transparent, sort: None });
    }
    let draw_mesh = MeshId(scene.meshes.len() as u32);
    scene.meshes.push(MeshEntry {
        desc: MeshDesc { layout: screen_quad_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] } },
    });
    for k in 0..table.entries.len() as u32 {
        for (mesh, pick) in [(square_mesh, 2 * k), (draw_mesh, 2 * k + 1)] {
            scene.instances.push(Instance {
                mesh,
                transform: IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: SUN_GLOW_TAGS,
                pick: PickId::new(SUN_GLOW_PICK_KIND, pick),
            });
        }
    }
    out.instances = first..scene.instances.len() as u32;
    out.table = Some(table);
    out
}

fn one(instance: u32) -> Option<VisibleSet> {
    Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() })
}

/// The stage names a sun glow adds, in order.
pub const SUN_GLOW_STAGE_NAMES: [&str; 4] = ["sun glow mask", "sun glow copy", "sun glow blur", "sun glow"];

/// The stages of sun `entry` in `view`, after the lens flares: the mask
/// (cleared, then `write_alpha` against the depth), the copies into 6 and
/// 7, the four blurs, the sixteen quads into the frame.
pub fn ce_sun_glow_stages(entry: &SunGlowEntry, view: &View) -> Vec<StageDesc> {
    let main = |name: &'static str, entry_name: EntryName, instance: u32, color: TargetRef, clear: Option<ClearValues>| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear,
        select: Select { tags: SUN_GLOW_TAGS, pass: PassFilter::All },
        entry: entry_name,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view: *view, visible: one(instance), viewport: None })),
        ..StageDesc::default()
    };
    // The 64² passes: the main view's matrices (the copy's square is worked
    // out from them and the frame's size), drawn over the whole target.
    let small = |name: &'static str, entry_name: EntryName, color: TargetRef| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: None, inputs: Vec::new() },
        select: Select { tags: SUN_GLOW_TAGS, pass: PassFilter::All },
        entry: entry_name,
        view: Some(Arc::new(StageView { view: *view, visible: one(entry.square), viewport: Some([0, 0, SUN_GLOW_SIDE, SUN_GLOW_SIDE]) })),
        ..StageDesc::default()
    };
    let mut stages = vec![
        main(SUN_GLOW_STAGE_NAMES[0], SUN_GLOW_MASK_ENTRY, entry.square, SUN_GLOW_MASK, Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None })),
        small(SUN_GLOW_STAGE_NAMES[1], SUN_GLOW_COPY, SUN_GLOW_A),
        small(SUN_GLOW_STAGE_NAMES[1], SUN_GLOW_COPY, SUN_GLOW_B),
    ];
    for (k, blur) in SUN_GLOW_BLUR.iter().enumerate() {
        stages.push(small(SUN_GLOW_STAGE_NAMES[2], *blur, if k % 2 == 0 { SUN_GLOW_B } else { SUN_GLOW_A }));
    }
    stages.push(main(SUN_GLOW_STAGE_NAMES[3], SUN_GLOW_DRAW, entry.draw, TargetRef::Ldr, None));
    stages
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{look_along, reversed_infinite_projection};
    use crate::app::model_preview::next::games::halo_ce::flares::{CeCoronaRotation, CeOcclusionOffset, FlarePlace};

    fn view(forward: [f32; 3]) -> View {
        View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 640.0 / 480.0, 0.05),
            size: [640, 480],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    fn sun_tag() -> CeFlareTag {
        CeFlareTag {
            path: "sun".to_owned(),
            cos_falloff: 1.0,
            cos_cutoff: 0.0,
            occlusion_radius: 50.0,
            occlusion_offset: CeOcclusionOffset::TowardViewer,
            near_fade: 0.0,
            far_fade: 0.0,
            no_occlusion_test: false,
            first_person_only: false,
            sun: false,
            scale_by_marker: false,
            rotation_function: CeCoronaRotation::None,
            rotation_scale: std::f32::consts::TAU,
            corona_scale: [1.0, 1.0],
            reflections: Vec::new(),
            images: Vec::new(),
        }
    }

    fn sky(direction: [f32; 3]) -> FlareSource {
        FlareSource { place: FlarePlace::Sky { direction }, tag: 0, color: [1.0; 4], value: 1.0, scale: 1.0, sky: Some(0) }
    }

    /// A sun straight ahead: its square is centred (the game's half-pixel
    /// rule), `R = 62.5` at `1023.875 − 50` across `R p₀₀ W / w` pixels,
    /// fade 1, depth `near / distance`. The `sun` flag or radius 50 draws a
    /// glow; another radius without the flag does not (the control).
    #[test]
    fn a_sun_ahead_is_centred_at_full_fade() {
        let v = view([1.0, 0.0, 0.0]);
        let tag = sun_tag();
        let square = sun_glow_square(&tag, &sky([1.0, 0.0, 0.0]), &v).expect("in front");
        let distance = 1023.875 - 50.0;
        let p00 = v.projection[0][0].abs();
        let hw = p00 * 62.5 * 0.5 / distance * 640.0;
        assert!((square.half[0] - hw).abs() < 1e-3, "{square:?} vs {hw}");
        let [l, t, r, b] = square.rect;
        assert_eq!([l, r], [(319.5 - hw).floor(), (319.5 + hw).floor()]);
        assert_eq!([t, b], [(239.5 - square.half[1]).floor(), (239.5 + square.half[1]).floor()]);
        assert!((square.fade - 1.0).abs() < 1e-5, "{}", square.fade);
        assert!((square.depth - 0.05 / distance).abs() < 1e-6, "{}", square.depth);
        assert!(draws_sun_glow(&tag));
        let mut small = sun_tag();
        small.occlusion_radius = 0.25;
        assert!(!draws_sun_glow(&small), "radius 0.25 without `sun`");
        small.sun = true;
        assert!(draws_sun_glow(&small));
        // Behind the eye: none.
        assert!(sun_glow_square(&tag, &sky([-1.0, 0.0, 0.0]), &v).is_none());
    }

    /// The fade falls off the view axis and is 0 well before the edge of a
    /// 4:3 view; the quads grow from −1/8 to 71/32 of the half size, their
    /// alpha the fade over `i + 1`, truncated to 8 bits.
    #[test]
    fn the_fade_falls_off_the_axis_and_the_quads_grow() {
        let v = view([1.0, 0.0, 0.0]);
        let angle = |degrees: f32| sun_glow_fade(&v, [degrees.to_radians().cos(), degrees.to_radians().sin(), 0.0]);
        assert!((angle(0.0) - 1.0).abs() < 1e-5);
        let (a, b, c) = (angle(10.0), angle(20.0), angle(70.0));
        assert!(a > b && b >= c, "{a} {b} {c}");
        assert!(a < 1.0 && c == 0.0, "{a} {c}");
        let square = SunGlowSquare { rect: [100.0, 50.0, 140.0, 90.0], half: [20.0, 20.0], depth: 0.0, fade: 1.0 };
        let (first, alpha0) = sun_glow_quad(&square, 0);
        assert_eq!(first, [102.5, 52.5, 137.5, 87.5]);
        assert_eq!(alpha0, 1.0);
        let (last, alpha15) = sun_glow_quad(&square, 15);
        assert!((last[0] - (100.0 - 20.0 * 71.0 / 32.0)).abs() < 1e-4);
        assert_eq!(alpha15, (255.0f32 / 16.0).trunc() / 255.0);
    }

    /// The four modules parse and validate; the blocks are the size the
    /// prelude's rows take; the blur reads 6, 7, 6, 7 and its stages write
    /// 7, 6, 7, 6 (the result in 6, which the draw reads).
    #[test]
    fn the_sun_glow_modules_validate_and_the_blur_ping_pongs() {
        for body in SUN_GLOW_MODULES {
            let source = sun_glow_source(body);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        }
        let v = view([1.0, 0.0, 0.0]);
        let tag = sun_tag();
        for entry in [SUN_GLOW_MASK_ENTRY, SUN_GLOW_DRAW, SUN_GLOW_COPY] {
            assert_eq!(sun_glow_block(entry, &tag, &sky([1.0, 0.0, 0.0]), &v, 3).len(), SUN_GLOW_BLOCK);
        }
        let entry = SunGlowEntry { source: 0, square: 10, draw: 11 };
        let stages = ce_sun_glow_stages(&entry, &v);
        let written: Vec<TargetRef> = stages.iter().filter(|s| s.name == "sun glow blur").map(|s| s.targets.color[0]).collect();
        assert_eq!(written, [SUN_GLOW_B, SUN_GLOW_A, SUN_GLOW_B, SUN_GLOW_A]);
        assert_eq!(stages.last().map(|s| (s.name, s.targets.color[0])), Some(("sun glow", TargetRef::Ldr)));
        assert_eq!(stages[0].clear.and_then(|c| c.color), Some([0.0; 4]), "the mask starts cleared");
        assert_eq!(sun_glow_targets()[1].size, Some([64, 64]));
    }
}
