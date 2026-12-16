//! Halo 2's sun glow (H2-SUN): `suns_draw` (M `0x92E7C0`, per sun
//! `sub_952F70`, `rasterizer_dx11_lens_flares.cpp`), drawn by
//! `rasterizer_postprocess_scene` after the bloom and screen effects and
//! before the gamma pass. It is the sun's disk and halo: the lens flare's
//! own reflections are only the corona and ghosts.
//!
//! Read from `halo2_tag_test.exe`:
//!
//! - **Which sun** (`lens_flare_draw_callback` M `0x92C920`): a drawn flare
//!   whose tag has the `sun` flag (set by the postprocess for `occlusion
//!   radius` 50) records its position, the first one a scene only ("too many
//!   suns"). Here: the first sky light of the view's sky whose flare is a
//!   sun ([`H2SunGlow::sources`]).
//! - **Square** ([`sun_glow_square`]): the sun point moved onto the far
//!   plane along its direction (`eye + d·z_far/(d·forward)`), projected by
//!   `sub_937170` with size 64: centre `(x/w, y/w)`, half extents
//!   `(P₀₀·64/w, P₁₁·64/w)` in NDC (`w = z_far`). None when behind the eye
//!   or wholly off screen.
//! - **Fade** ([`sun_glow_fade`]): `x = min(r_ref/r_view × (4/3)/aspect, 1)
//!   × sin θ` (θ the angle off the view axis; `r_a,b = √(sin² a + sin² b)`
//!   of the view's half fields of view, vertical `B` from the render
//!   camera's field of view and horizontal `atan(tan B × aspect)`; `r_ref`
//!   the same of the fixed 35° worked through `sub_442A20` and the 0.785
//!   factor), fade `saturate((cos(asin x) − cos 45°)/(1 − cos 45°))`, times
//!   `saturate(1 − sky fog alpha)` (`dword_1B9CAA8`, the atmospheric
//!   setup's `fog_sky_color.w`).
//! - **Mask**: `clear_alpha` (`vertex_color` blob, alpha only, no depth)
//!   over the square, then `write_alpha` (`lens_flare.sun_texture`: `t =
//!   glow.a`, out `(4t, 4t, 4t, 1.5059t)`, every channel, no blend) with
//!   the `rasterizer data` `glow` bitmap (`globals +108`), depth `LESSEQUAL`
//!   at the far plane and stencil `EQUAL 204` (which `suns_occlude` M
//!   `0x92E870` wrote over the square, depth tested at the far plane, right
//!   before the postprocess: the same test, so it is folded into the
//!   depth's here). The game writes target 0's colour (the scene before
//!   the postprocess, which then only feeds the copy); here a frame target
//!   of its own ([`SUN_GLOW_MASK`]), cleared whole.
//! - **Copy** (`rasterizer_copy_to_target`, `screen_effect` copy blob): the
//!   square's pixels (`(int)` of `W·(x+1)/2`, `H·(1−y)/2`) of the mask
//!   into each of targets 16 and 17 (`sun_glow_primary`/`secondary`,
//!   square, side `(int)(screen height × 0.1333)`), every channel, linear,
//!   clamped.
//! - **Blur** (`sub_952BC0(16, 17, 4)`, `lens_flare.sunshine`): four passes,
//!   16 → 17 → 16 → 17 → 16, each sampling its source at the four diagonal
//!   half texels (`±0.5/side`, `convolution` vertex shader) border-addressed
//!   (black) and linear: `out = v·(t₀ + t₁ + t₂ + t₃)/2` (`v` the vertex
//!   alpha, 255 the first pass, 127 after), blended `DESTALPHA, ZERO` into
//!   RGB only.
//! - **Halo** (`lens_flare.tinted`, `lens_flare` vertex shader): sixteen
//!   quads from target 16 into the frame, quad `i` the square grown by
//!   `((i/16 × 80) − 4)/32` of its half extents, vertex alpha `⌊fade/(i+1)
//!   × 255⌋/255`: `a = saturate(2 t.b − 1)`, `rgb = t·lerp((0.690, 0.690,
//!   0.502), 1, a)`, blended `SRCALPHA, ONE` into RGB, no depth.
//!
//! Quads follow `sub_938D60`'s corner table: corner `(a[0], a[2])` takes uv
//! `(0, 0)`, `(a[0], a[3])` uv `(0, 1)`, `(a[1], a[2])` uv `(1, 0)`. The mask
//! passes `[l, r, b, t]` (its glow bitmap upside down; the glow is round),
//! the halo `[l, r, t, b]`. `[inferred]`: the `lens_flare` vertex shader
//! passes positions and coordinates through; the copy's texture coordinates
//! (`sub_945B20`) are the pixel rectangle over the source's size; the far
//! plane is the level's `H2_Z_FAR`. Not ported: the flare's outer occlusion
//! result gating the record (a sun the depth hides writes no mask, so its
//! halo adds nothing either way), first-person suns.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::render::render_lens_flares_halo2::{FlareCamera, SkyLensFlare, sky_lens_flares};

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::DepthConvention;
use blam_render::sky_atm::atmosphere_fog_reach::screen_quad_layout;
use blam_render::sky_atm::atmosphere_fog_reach::screen_quad_mesh;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::ClearValues;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetDesc;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;

use super::materials::H2_TARGET_FORMAT;
use super::screen::{H2_SCREEN, LINEAR_CLAMP};
use blam_sim::math::real_math::dot;

/// The mask pass (`clear_alpha` is the stage's clear).
pub const SUN_GLOW_MASK_ENTRY: EntryName = EntryName("h2 sun glow mask");
/// The copy into targets 16 and 17.
pub const SUN_GLOW_COPY: EntryName = EntryName("h2 sun glow copy");
/// The four blur passes, by pass.
pub const SUN_GLOW_BLUR: [EntryName; 4] = [EntryName("h2 sun glow blur 0"), EntryName("h2 sun glow blur 1"), EntryName("h2 sun glow blur 2"), EntryName("h2 sun glow blur 3")];
/// The sixteen halo quads into the frame.
pub const SUN_GLOW_HALO: EntryName = EntryName("h2 sun glow halo");
/// The stage names a sun glow adds, in order.
pub const SUN_GLOW_STAGE_NAMES: [&str; 4] = ["h2 sun glow mask", "h2 sun glow copy", "h2 sun glow blur", "h2 sun glow halo"];

/// Where the sun glow's targets start in a level frame: after the
/// lightmap shadows' (`shadows::SHADOW_INDEX` + 2).
pub const SUN_GLOW_INDEX: usize = 12;
/// The mask (the game's target 0 colour), the scene's size.
pub const SUN_GLOW_MASK: TargetRef = TargetRef::Frame(SUN_GLOW_INDEX as u32);
/// The game's targets 16 and 17.
pub const SUN_GLOW_PRIMARY: TargetRef = TargetRef::Frame(SUN_GLOW_INDEX as u32 + 1);
pub const SUN_GLOW_SECONDARY: TargetRef = TargetRef::Frame(SUN_GLOW_INDEX as u32 + 2);
/// `sub_937170`'s size argument (`0xEBC954`).
pub const SUN_GLOW_SIZE: f32 = 64.0;
/// Targets 16 and 17's side over the screen height (`dword_E95378`).
pub const SUN_GLOW_SIDE_SCALE: f32 = 0.133_333_34;
/// Quads the halo adds.
pub const SUN_GLOW_QUADS: u32 = 16;
/// Bytes of a block after the header: four rows.
pub const SUN_GLOW_BLOCK: usize = 64;
/// `globals.rasterizer data.glow`.
pub const GLOW_BITMAP: &str = "rasterizer\\glow";

/// Targets 16 and 17's side for a screen `height` pixels tall.
pub fn sun_glow_side(height: u32) -> u32 {
    ((height as f32 * SUN_GLOW_SIDE_SCALE) as u32).max(1)
}

/// The square as `sub_952F70` works it out for a view, in the game's NDC
/// (y up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunGlowSquare {
    pub centre: [f32; 2],
    /// Half its width and height.
    pub extent: [f32; 2],
    /// The far plane's depth in the view's depth (wgpu's `0..1`).
    pub depth: f32,
    /// [`sun_glow_fade`] (before the sky fog).
    pub fade: f32,
}

impl SunGlowSquare {
    /// `[l, r, b, t]`.
    pub fn sides(&self) -> [f32; 4] {
        let ([x, y], [ex, ey]) = (self.centre, self.extent);
        [x - ex, x + ex, y - ey, y + ey]
    }

    /// The square's pixels (`v64`: left, top, right, bottom; y down) in a
    /// `size` view.
    pub fn pixels(&self, size: [u32; 2]) -> [i32; 4] {
        let [w, h] = size.map(|side| side.max(1) as f32);
        let [l, r, b, t] = self.sides();
        let (hw, hh) = ((size[0] / 2) as f32, (size[1] / 2) as f32);
        [(w * l * 0.5 + hw) as i32, (h - (h * t * 0.5 + hh)) as i32, (w * r * 0.5 + hw) as i32, (h - (h * b * 0.5 + hh)) as i32]
    }
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if (length - 0.0).abs() < 0.0001 { v } else { v.map(|c| c / length) }
}

/// `sub_442A20`: the fixed 35° (`qword_BB2F40`) worked through the 4:3 and
/// 0.85 conversions, a full angle.
fn reference_angle() -> f32 {
    let four_thirds = 4.0f32 / 3.0;
    let a = (35f32.to_radians().tan() / four_thirds).atan() * 2.0 * 0.785 * 0.5;
    let b = (a.tan() / 0.85).atan();
    (b.tan() * four_thirds).atan() * 2.0
}

/// The fade of a sun in direction `to_sun` from the eye (module doc), the
/// view's own fields of view standing for the render camera's.
pub fn sun_glow_fade(view: &View, to_sun: [f32; 3]) -> f32 {
    let four_thirds = 4.0f32 / 3.0;
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let aspect = w / h;
    let cosine = dot(unit(to_sun), unit(view.forward)).clamp(-1.0, 1.0);
    let angle = cosine.acos();
    let half_v = (1.0 / view.projection[1][1].abs().max(1e-6)).atan();
    let half_h = (half_v.tan() * aspect).atan();
    let a = reference_angle() * 0.5;
    let p = (a.tan() / four_thirds).atan() * 2.0 * 0.785 * 0.5;
    let q = (p.tan() * four_thirds).atan();
    let reference = (q.sin().powi(2) + p.sin().powi(2)).sqrt();
    let viewed = (half_h.sin().powi(2) + half_v.sin().powi(2)).sqrt();
    let ratio = (reference / viewed * four_thirds / aspect).min(1.0);
    let x = (ratio * angle.sin()).clamp(-1.0, 1.0);
    let cos45 = std::f32::consts::FRAC_PI_4.cos();
    ((x.asin().cos() - cos45) / (1.0 - cos45)).clamp(0.0, 1.0)
}

/// The square of a sun in direction `to_sun` from `view`'s eye, the far
/// plane `z_far` away; `None` where the game draws none.
pub fn sun_glow_square(view: &View, to_sun: [f32; 3], z_far: f32) -> Option<SunGlowSquare> {
    let d = unit(to_sun);
    let along = dot(d, unit(view.forward));
    if along <= 0.0 {
        return None;
    }
    let point: [f32; 3] = std::array::from_fn(|k| view.position[k] + d[k] * (z_far / along));
    let c = view.clip(point);
    if c[3] <= 0.0 {
        return None;
    }
    let centre = [c[0] / c[3], c[1] / c[3]];
    let extent = [view.projection[0][0].abs() * SUN_GLOW_SIZE / c[3], view.projection[1][1].abs() * SUN_GLOW_SIZE / c[3]];
    let z = c[2] / c[3];
    let depth = if view.depth == DepthConvention::GlFixup { (z + 1.0) * 0.5 } else { z }.clamp(0.0, 1.0);
    let square = SunGlowSquare { centre, extent, depth, fade: sun_glow_fade(view, to_sun) };
    let [l, r, b, t] = square.sides();
    (l < 1.0 && b < 1.0 && r > -1.0 && t > -1.0).then_some(square)
}

/// Halo quad `i`: `[l, r, t, b]` grown by `((i/16 × 80) − 4)/32` of the
/// half extents, and its vertex alpha for a sun of `strength` (the fade
/// times the sky fog's share).
pub fn sun_glow_quad(square: &SunGlowSquare, strength: f32, i: u32) -> ([f32; 4], f32) {
    let grow = ((i as f32 * 0.0625 * 80.0) - 4.0) / (SUN_GLOW_SIZE * 0.5);
    let [l, r, b, t] = square.sides();
    let [ex, ey] = square.extent;
    let alpha = ((strength / (i as f32 + 1.0)).clamp(0.0, 1.0) * 255.0).trunc() / 255.0;
    ([l - grow * ex, r + grow * ex, t + grow * ey, b - grow * ey], alpha)
}

/// What every module starts with: the block (the renderer's header, then
/// four rows) and the quad's vertex.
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

// `sub_938D60`'s quad: corner (0, 0) at (a.x, a.z) with uv (0, 0), x from
// a.x to a.y and y from a.z to a.w (the game's NDC, y up), then the stages'
// y turn; collapsed when not drawn.
fn game_quad(corner: vec2<f32>, a: vec4<f32>, z: f32, drawn: bool) -> vec4<f32> {
    let x = mix(a.x, a.y, corner.x);
    let y = mix(a.z, a.w, corner.y);
    var w = 1.0;
    if (!drawn) {
        w = 0.0;
    }
    return vec4<f32>(x * w, -y * w, z * w, w);
}

// A full-screen pass's quad: corner (0, 0) the target's top left.
fn full_quad(corner: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(2.0 * corner.x - 1.0, 2.0 * corner.y - 1.0, 0.0, 1.0);
}

// A game texture coordinate of a frame target, as the stages store it.
fn turned(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x, 1.0 - uv.y);
}
"#;

/// The mask: `lens_flare.sun_texture` (`sample r0.x, t0.w; o = r0.x ×
/// (4, 4, 4, 1.5058825)`).
const MASK_WGSL: &str = r#"
@group(1) @binding(0) var glow: texture_2d<f32>;
@group(1) @binding(1) var glow_sampler: sampler;

@vertex
fn vs_mask(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = game_quad(v.corner, draw.a, draw.b.x, draw.b.y > 0.5);
    out.uv = v.corner;
    out.alpha = 1.0;
    return out;
}

@fragment
fn fs_mask(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(glow, glow_sampler, i.uv).a;
    return clamp(vec4<f32>(4.0, 4.0, 4.0, 1.5058825) * t, vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

/// The copy: the `screen_effect` copy blob (`sample o0, t0`) over the
/// square's pixels.
const COPY_WGSL: &str = r#"
@group(1) @binding(0) var mask: texture_2d<f32>;
@group(1) @binding(1) var mask_sampler: sampler;

@vertex
fn vs_full(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = full_quad(v.corner);
    out.uv = v.corner;
    out.alpha = 1.0;
    return out;
}

@fragment
fn fs_copy(i: VsOut) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(draw.a.x + i.uv.x * draw.a.y, draw.a.z + i.uv.y * draw.a.w);
    return textureSample(mask, mask_sampler, turned(uv));
}
"#;

/// The blur: `lens_flare.sunshine` (`o = v1.w × ((t₃ + t₂)/2 + (t₁ +
/// t₀)/2)`, every channel).
const BLUR_WGSL: &str = r#"
@group(1) @binding(0) var source: texture_2d<f32>;

@vertex
fn vs_full(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = full_quad(v.corner);
    out.uv = v.corner;
    out.alpha = draw.a.x;
    return out;
}

// A linear sample with D3D's border address (black outside).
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

@fragment
fn fs_blur(i: VsOut) -> @location(0) vec4<f32> {
    let h = draw.a.y;
    let t0 = border_sample(turned(i.uv + vec2<f32>(-h, -h)));
    let t1 = border_sample(turned(i.uv + vec2<f32>(h, h)));
    let t2 = border_sample(turned(i.uv + vec2<f32>(-h, h)));
    let t3 = border_sample(turned(i.uv + vec2<f32>(h, -h)));
    let sum = (t3 * 0.5 + t2 * 0.5) * i.alpha + i.alpha * (t1 * 0.5 + t0 * 0.5);
    return clamp(sum, vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

/// The halo: `lens_flare.tinted` (`a = sat(2 t.z − 1)`, `rgb = t ×
/// ((1 − a)·(0.690196, 0.690196, 0.501961) + a)`, `o.w = v1.w`).
const HALO_WGSL: &str = r#"
@group(1) @binding(0) var glow_target: texture_2d<f32>;
@group(1) @binding(1) var glow_sampler: sampler;

@vertex
fn vs_halo(v: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = game_quad(v.corner, draw.a, 0.5, draw.b.y > 0.5);
    out.uv = v.corner;
    out.alpha = draw.b.x;
    return out;
}

@fragment
fn fs_halo(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(glow_target, glow_sampler, turned(i.uv));
    let a = clamp(t.z * 2.0 - 1.0, 0.0, 1.0);
    let tint = vec3<f32>(1.0 - a) * vec3<f32>(0.690196097, 0.690196097, 0.501960814) + vec3<f32>(a);
    return vec4<f32>(t.xyz * tint, i.alpha);
}
"#;

/// The four modules' bodies: mask, copy, blur, halo.
pub const SUN_GLOW_MODULES: [&str; 4] = [MASK_WGSL, COPY_WGSL, BLUR_WGSL, HALO_WGSL];

/// A module's whole source.
pub fn sun_glow_source(body: &str) -> String {
    format!("{PRELUDE}{body}")
}

fn rgb() -> u8 {
    (wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE).bits() as u8
}

/// `write_alpha`: no blend, every channel, depth `LESSEQUAL` at the far
/// plane (`GreaterEqual` on the reversed depth), not written.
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

/// The halo: `SRCALPHA, ONE` into RGB, no depth.
pub fn halo_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState { blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: keep })); 4], write_mask: [rgb(); 4], ..copy_state() }
}

/// One sky light whose flare is a sun: its sky (scenario sky index), the
/// light and the sky's rotation, and its two instances.
#[derive(Debug, Clone)]
pub struct H2SunSource {
    pub sky: u16,
    pub light: SkyLensFlare,
    pub rotation: f32,
    pub square: u32,
    pub halo: u32,
}

impl H2SunSource {
    /// The direction from the eye to the sun (`render_sky_submit_lens_flares`'
    /// position less the eye).
    pub fn direction(&self, camera: &FlareCamera) -> [f32; 3] {
        let submit = sky_lens_flares(std::slice::from_ref(&self.light), self.rotation, camera, 0.0);
        submit.first().map_or([0.0; 3], |s| std::array::from_fn(|k| s.position[k] - camera.position[k]))
    }
}

/// The level's suns and the share of the sky fog the frame sets.
pub struct H2SunGlowTable {
    pub sources: Vec<H2SunSource>,
    pub z_far: f32,
    /// `saturate(1 − sky fog alpha)` for the frame being drawn.
    pub fog_share: Mutex<f32>,
}

/// The one sun glow material: every pass, keyed by entry.
pub struct H2SunGlowMaterial {
    table: Arc<H2SunGlowTable>,
    glow: MaterialTexture,
    passes: Vec<(EntryName, PassRef)>,
    stages: Vec<ShaderStage>,
}

fn put(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The rows of `entry` for a sun in direction `to_sun` from `view` (its
/// halo quad `part`), the sun's strength `fog_share × fade`.
pub fn sun_glow_rows(entry: EntryName, view: &View, to_sun: [f32; 3], z_far: f32, fog_share: f32, part: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SUN_GLOW_BLOCK);
    let square = sun_glow_square(view, to_sun, z_far);
    if let Some(pass) = SUN_GLOW_BLUR.iter().position(|blur| *blur == entry) {
        // Vertex alpha 255 the first pass, 127 after; half a texel of the
        // square target.
        let side = sun_glow_side(view.size[1]) as f32;
        put(&mut bytes, &[if pass == 0 { 1.0 } else { 127.0 / 255.0 }, 0.5 / side, 0.0, 0.0]);
    } else if entry == SUN_GLOW_MASK_ENTRY {
        match square {
            Some(s) => {
                put(&mut bytes, &s.sides());
                put(&mut bytes, &[s.depth, 1.0, 0.0, 0.0]);
            }
            None => put(&mut bytes, &[0.0; 8]),
        }
    } else if entry == SUN_GLOW_COPY {
        let [w, h] = view.size.map(|side| side.max(1) as f32);
        let rows = square.map_or([0.0; 4], |s| {
            let [l, t, r, b] = s.pixels(view.size).map(|p| p as f32);
            [l / w, (r - l) / w, t / h, (b - t) / h]
        });
        put(&mut bytes, &rows);
    } else if entry == SUN_GLOW_HALO {
        match square {
            Some(s) => {
                let (quad, alpha) = sun_glow_quad(&s, fog_share * s.fade, part);
                put(&mut bytes, &quad);
                put(&mut bytes, &[alpha, 1.0, 0.0, 0.0]);
            }
            None => put(&mut bytes, &[0.0; 8]),
        }
    }
    bytes.resize(SUN_GLOW_BLOCK, 0);
    bytes
}

impl H2SunGlowMaterial {
    fn source_of(&self, instance: u32) -> Option<&H2SunSource> {
        self.table.sources.iter().find(|s| s.square == instance || s.halo == instance)
    }
}

impl MaterialPasses for H2SunGlowMaterial {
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
            vec![self.glow.clone()]
        } else if entry == SUN_GLOW_COPY {
            vec![MaterialTexture::frame(SUN_GLOW_MASK, LINEAR_CLAMP)]
        } else if let Some(pass) = SUN_GLOW_BLUR.iter().position(|blur| *blur == entry) {
            // 16 → 17 → 16 → 17 → 16: pass k reads 16 when k is even.
            vec![MaterialTexture::frame(if pass % 2 == 0 { SUN_GLOW_PRIMARY } else { SUN_GLOW_SECONDARY }, SamplerState::point_clamp())]
        } else if entry == SUN_GLOW_HALO {
            vec![MaterialTexture::frame(SUN_GLOW_PRIMARY, LINEAR_CLAMP)]
        } else {
            Vec::new()
        }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let Some(source) = self.source_of(draw.instance) else { return vec![0u8; SUN_GLOW_BLOCK] };
        let camera = super::lens_flares::flare_camera(draw.view);
        let share = *self.table.fog_share.lock().unwrap_or_else(PoisonError::into_inner);
        sun_glow_rows(entry, draw.view, source.direction(&camera), self.table.z_far, share, draw.part)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

fn stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(Arc::clone(source)), entry: entry.to_owned() }
}

/// The level's suns as placed.
#[derive(Default)]
pub struct H2SunGlow {
    pub table: Option<Arc<H2SunGlowTable>>,
}

impl H2SunGlow {
    /// The sun `view` draws for the view's `sky` (the first of its lights
    /// whose flare is a sun), when its square is drawn.
    pub fn visible(&self, view: &View, sky: Option<u16>) -> Option<&H2SunSource> {
        let table = self.table.as_ref()?;
        let sky = sky?;
        let source = table.sources.iter().find(|s| s.sky == sky)?;
        let camera = super::lens_flares::flare_camera(view);
        sun_glow_square(view, source.direction(&camera), table.z_far).map(|_| source)
    }

    /// Set the frame's sky fog alpha (`saturate(1 − alpha)` is the halo's
    /// share).
    pub fn set_sky_fog_alpha(&self, alpha: f32) {
        if let Some(table) = &self.table {
            *table.fog_share.lock().unwrap_or_else(PoisonError::into_inner) = (1.0 - alpha).clamp(0.0, 1.0);
        }
    }
}

/// The pieces the level scene takes for the suns: the material and the two
/// meshes (the square quad, the sixteen halo quads), given the material's
/// id and the instances' numbering, and the table.
pub struct H2SunGlowParts {
    pub material: H2SunGlowMaterial,
    pub square_mesh: MeshDesc,
    pub halo_mesh: MeshDesc,
    pub table: Arc<H2SunGlowTable>,
}

/// The material and meshes for `sources` (their instances already
/// numbered), drawn as material `material`, the glow bitmap `glow`.
pub fn sun_glow_parts(sources: Vec<H2SunSource>, z_far: f32, glow: MaterialTexture, material: blam_render::render_methods::render_method_submit::MaterialId) -> H2SunGlowParts {
    let modules: Vec<Arc<str>> = SUN_GLOW_MODULES.iter().map(|body| Arc::from(sun_glow_source(body))).collect();
    let mask = (stage("h2 sun glow mask", &modules[0], "vs_mask"), stage("h2 sun glow mask", &modules[0], "fs_mask"));
    let copy = (stage("h2 sun glow copy", &modules[1], "vs_full"), stage("h2 sun glow copy", &modules[1], "fs_copy"));
    let blur = (stage("h2 sun glow blur", &modules[2], "vs_full"), stage("h2 sun glow blur", &modules[2], "fs_blur"));
    let halo = (stage("h2 sun glow halo", &modules[3], "vs_halo"), stage("h2 sun glow halo", &modules[3], "fs_halo"));
    let layout = screen_quad_layout().id();
    let pass = |(vertex, fragment): &(ShaderStage, ShaderStage), state: PassState| PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout, interface: None, state };
    let mut passes = vec![(SUN_GLOW_MASK_ENTRY, pass(&mask, mask_state())), (SUN_GLOW_COPY, pass(&copy, copy_state())), (SUN_GLOW_HALO, pass(&halo, halo_state()))];
    passes.extend(SUN_GLOW_BLUR.iter().map(|&entry| (entry, pass(&blur, blur_state()))));
    let stages = vec![mask.0, mask.1, copy.0, copy.1, blur.0, blur.1, halo.0, halo.1];
    let table = Arc::new(H2SunGlowTable { sources, z_far, fog_share: Mutex::new(1.0) });
    let mut square_mesh = screen_quad_mesh(material);
    square_mesh.parts[0].kind = PartKind::Transparent;
    // Sixteen quads, a part each (halo quad `i` is part `i`).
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
    let halo_mesh = MeshDesc { layout: screen_quad_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] } };
    H2SunGlowParts { material: H2SunGlowMaterial { table: Arc::clone(&table), glow, passes, stages }, square_mesh, halo_mesh, table }
}

/// The sun glow's three targets at [`SUN_GLOW_INDEX`] (the slots before
/// them 1×1 when unused) for a `size` scene; false when they do not fit.
pub fn add_sun_glow_targets(frame: &mut FrameDesc, size: [u32; 2]) -> bool {
    while frame.targets.len() < SUN_GLOW_INDEX {
        frame.targets.push(TargetDesc { name: "unused", format: H2_TARGET_FORMAT, size: Some([1, 1]) });
    }
    if frame.targets.len() != SUN_GLOW_INDEX {
        return false;
    }
    let side = sun_glow_side(size[1]);
    frame.targets.push(TargetDesc { name: "sun glow mask", format: H2_TARGET_FORMAT, size: None });
    frame.targets.push(TargetDesc { name: "sun glow primary", format: H2_TARGET_FORMAT, size: Some([side, side]) });
    frame.targets.push(TargetDesc { name: "sun glow secondary", format: H2_TARGET_FORMAT, size: Some([side, side]) });
    true
}

fn one(instance: u32) -> Option<VisibleSet> {
    Some(VisibleSet { instances: vec![(instance, 1.0)], objects: Vec::new() })
}

/// The stages of `source` in `view`: the mask (cleared, then
/// `write_alpha` against the depth), the copies into 16 and 17, the four
/// blurs, the sixteen quads into the frame.
pub fn sun_glow_stages(source: &H2SunSource, view: &View) -> Vec<StageDesc> {
    let main = |name: &'static str, entry: EntryName, instance: u32, color: TargetRef, clear: Option<ClearValues>| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear,
        select: Select { tags: H2_SCREEN, pass: PassFilter::All },
        entry,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view: *view, visible: one(instance), viewport: None })),
        ..StageDesc::default()
    };
    let side = sun_glow_side(view.size[1]);
    let small = |name: &'static str, entry: EntryName, color: TargetRef| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: None, inputs: Vec::new() },
        select: Select { tags: H2_SCREEN, pass: PassFilter::All },
        entry,
        view: Some(Arc::new(StageView { view: *view, visible: one(source.square), viewport: Some([0, 0, side, side]) })),
        ..StageDesc::default()
    };
    let mut stages = vec![
        main(SUN_GLOW_STAGE_NAMES[0], SUN_GLOW_MASK_ENTRY, source.square, SUN_GLOW_MASK, Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None })),
        small(SUN_GLOW_STAGE_NAMES[1], SUN_GLOW_COPY, SUN_GLOW_PRIMARY),
        small(SUN_GLOW_STAGE_NAMES[1], SUN_GLOW_COPY, SUN_GLOW_SECONDARY),
    ];
    for (k, blur) in SUN_GLOW_BLUR.iter().enumerate() {
        stages.push(small(SUN_GLOW_STAGE_NAMES[2], *blur, if k % 2 == 0 { SUN_GLOW_SECONDARY } else { SUN_GLOW_PRIMARY }));
    }
    stages.push(main(SUN_GLOW_STAGE_NAMES[3], SUN_GLOW_HALO, source.halo, TargetRef::Ldr, None));
    stages
}

/// `suns_draw` in `rasterizer_postprocess_scene`: `source`'s stages after
/// the bloom and screen effects, right before the gamma pass's resolve (the
/// frame's last). False (nothing added) without that resolve or room for
/// the targets.
pub fn sun_glow_stages_at(frame: &mut FrameDesc, view: &View, source: &H2SunSource) -> bool {
    let Some(at) = frame.stages.iter().rposition(|stage| stage.name == "resolve") else { return false };
    if !add_sun_glow_targets(frame, view.size) {
        return false;
    }
    for (k, stage) in sun_glow_stages(source, view).into_iter().enumerate() {
        frame.stages.insert(at + k, stage);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{look_along, reversed_infinite_projection};

    fn view(forward: [f32; 3], size: [u32; 2]) -> View {
        View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.0, size[0] as f32 / size[1] as f32, 0.05),
            size,
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// A sun straight ahead: its square is centred, `P₀₀·64/1024` by
    /// `P₁₁·64/1024` in NDC, at full fade, its depth the far plane's (the
    /// near over 1024 on the reversed infinite depth). Behind the eye, or
    /// wholly off screen, there is none (the controls).
    #[test]
    fn a_sun_ahead_is_centred_at_full_fade() {
        let v = view([1.0, 0.0, 0.0], [2460, 1568]);
        let s = sun_glow_square(&v, [1.0, 0.0, 0.0], 1024.0).expect("ahead");
        assert!(s.centre[0].abs() < 1e-5 && s.centre[1].abs() < 1e-5, "{s:?}");
        assert!((s.extent[0] - v.projection[0][0] * 64.0 / 1024.0).abs() < 1e-6, "{s:?}");
        assert!((s.extent[1] - v.projection[1][1] * 64.0 / 1024.0).abs() < 1e-6, "{s:?}");
        assert!((s.fade - 1.0).abs() < 1e-5, "{}", s.fade);
        assert!((s.depth - 0.05 / 1024.0).abs() < 1e-6, "{}", s.depth);
        assert!(sun_glow_square(&v, [-1.0, 0.0, 0.0], 1024.0).is_none(), "behind the eye");
        assert!(sun_glow_square(&v, [1.0, 3.0, 0.0], 1024.0).is_none(), "off screen to the left");
        // The square's pixels: centred, y down.
        let [l, t, r, b] = s.pixels(v.size);
        assert!(l < 1230 && r > 1230 && t < 784 && b > 784, "{:?}", [l, t, r, b]);
    }

    /// The fade falls off the view axis (θ = 19°, the user's 03a view, keeps
    /// most of it; 60° is past the 45° cut for a 16:10 view); the halo quads
    /// grow from −1/8 to 71/32 of the extents with alpha `strength/(i+1)`
    /// truncated to 8 bits, the quad `[l, r, t, b]`.
    #[test]
    fn the_fade_falls_off_the_axis_and_the_quads_grow() {
        let v = view([1.0, 0.0, 0.0], [2460, 1568]);
        let at = |degrees: f32| sun_glow_fade(&v, [degrees.to_radians().cos(), degrees.to_radians().sin(), 0.0]);
        let (a, b, c) = (at(0.0), at(19.0), at(60.0));
        assert!((a - 1.0).abs() < 1e-5 && b > 0.5 && b < 1.0 && c < b, "{a} {b} {c}");
        let square = SunGlowSquare { centre: [0.0, 0.0], extent: [0.1, 0.2], depth: 0.0, fade: 1.0 };
        let (first, alpha0) = sun_glow_quad(&square, 1.0, 0);
        assert!((first[0] - (-0.1 + 0.1 / 8.0)).abs() < 1e-6 && (first[2] - (0.2 - 0.2 / 8.0)).abs() < 1e-6, "{first:?}");
        assert_eq!(alpha0, 1.0);
        let (last, alpha15) = sun_glow_quad(&square, 1.0, 15);
        assert!((last[1] - (0.1 + 0.1 * 71.0 / 32.0)).abs() < 1e-5, "{last:?}");
        assert_eq!(alpha15, (255.0f32 / 16.0).trunc() / 255.0);
        // The sky fog's share scales it (a fully fogged sky: nothing).
        assert_eq!(sun_glow_quad(&square, 0.0, 0).1, 0.0);
    }

    /// The modules validate; the blocks are four rows; the blur reads 16,
    /// 17, 16, 17 and writes 17, 16, 17, 16 (the halo reads 16); the stages
    /// sit right after the bloom composite and the targets are the screen
    /// height × 0.1333 square.
    #[test]
    fn the_modules_validate_and_the_blur_ping_pongs() {
        for body in SUN_GLOW_MODULES {
            let source = sun_glow_source(body);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}"));
        }
        let v = view([1.0, 0.0, 0.0], [2460, 1568]);
        for entry in [SUN_GLOW_MASK_ENTRY, SUN_GLOW_COPY, SUN_GLOW_HALO, SUN_GLOW_BLUR[2]] {
            assert_eq!(sun_glow_rows(entry, &v, [1.0, 0.0, 0.0], 1024.0, 1.0, 3).len(), SUN_GLOW_BLOCK);
        }
        let light = SkyLensFlare { light: 0, flare: blam_sim::tag_files::TagRef { group: "lens_flare".to_owned(), path: "sun".to_owned() }, direction: [1.0, 0.0, 0.0] };
        let source = H2SunSource { sky: 0, light, rotation: 0.0, square: 10, halo: 11 };
        let stages = sun_glow_stages(&source, &v);
        let written: Vec<TargetRef> = stages.iter().filter(|s| s.name == SUN_GLOW_STAGE_NAMES[2]).map(|s| s.targets.color[0]).collect();
        assert_eq!(written, [SUN_GLOW_SECONDARY, SUN_GLOW_PRIMARY, SUN_GLOW_SECONDARY, SUN_GLOW_PRIMARY]);
        assert_eq!(stages.last().map(|s| (s.name, s.targets.color[0])), Some((SUN_GLOW_STAGE_NAMES[3], TargetRef::Ldr)));
        assert_eq!(stages[0].clear.and_then(|c| c.color), Some([0.0; 4]), "the mask starts cleared");
        assert_eq!(sun_glow_side(1568), 209);
        let mut frame = super::super::level_frame::h2_level_frame(&v, 7, [0.0; 3], super::super::level_frame::H2LevelOptions::default(), super::super::level_frame::z_target_stage(0.01, 1024.0, 0.01));
        assert!(sun_glow_stages_at(&mut frame, &v, &source));
        let names: Vec<&str> = frame.stages.iter().map(|s| s.name).collect();
        let composite = frame.stages.iter().position(|s| s.entry == super::super::level_frame::entries::BLOOM_COMPOSITE).expect("composite");
        assert_eq!(names[composite + 1], SUN_GLOW_STAGE_NAMES[0], "{names:?}");
        assert_eq!(names[composite + 1 + stages.len()], "resolve", "{names:?}");
        assert_eq!(frame.target_size(SUN_GLOW_INDEX as u32 + 1, [2460, 1568]), Some([209, 209]));
    }
}
