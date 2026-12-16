//! The particle program on wgpu: the GL preview's `particle.vert` and
//! `particle.frag` (`particles/gl.rs`, `ParticleGl::draw`) in WGSL, with what
//! the GL preview does on the processor moved into the vertex stage, so one
//! pipeline serves every view.
//!
//! - The corners (`ParticleCorner`, built per view on the processor by the GL
//!   preview's own `ParticleField::vertices`) reach the vertex stage as a
//!   storage buffer the material gives per draw ([`CORNER_FLOATS`] floats
//!   each, read by `vertex_index`); the mesh is a placeholder of as many
//!   indices as the set can draw, and indices past the buffer's corners
//!   collapse to nothing. The scene a level view draws is immutable, so its
//!   meshes cannot be rebuilt per view; a draw's own buffer can.
//! - The GL preview projects each corner on the processor (`particle_floats`,
//!   `clip_position`); here the stage projects the corner's world place by
//!   the per-draw header's view-projection (with the GL depth fix-up and the
//!   y turn every pass of the renderer applies).
//! - A distortion corner's two world sides (its `lean`) go to view space as
//!   `particle_render.hlsl`'s vertex stage turns `vertex_basis` (right and
//!   up components, `mul(float3x3(-Camera_Left, Camera_Up, Camera_Forward),
//!   ..)`), with the corner's depth along the view (`m_depth`); the fragment
//!   stage's `compute_normalized_distortion` divides by the interpolated
//!   depth, as the game's does (the GL preview projects the sides instead,
//!   `screen_lean`, and since F7-DIST mixes the push with them in pixels
//!   before making it frame widths and heights, as this does:
//!   `the_distortion_push_is_the_games_on_both_sides_in_the_object_view`).
//! - The soft fade's `view_depth` reads the frame's depth through the view's
//!   own clip z and w along its forward axis ([`depth_terms`]), so it holds
//!   for the level's direct depth and for the object view's GL form alike.
//!
//! Distortion (package W3, [`super::distortion`]):
//! - A gen3 distortion particle (`specialized_rendering` other than `none`)
//!   writes its displacement instead of colour (`default_ps`'s
//!   `IS_DISTORTION_PARTICLE` branch: `compute_normalized_distortion`, with
//!   MCC's PC range `× 1024 / 32767`), drawn by the distortion stage into the
//!   distortion target; its soft fade reads the depth at its pixel scaled to
//!   the depth target (`screen_coords *= 2` under `DISTORTION_MULTISAMPLED`).
//!   The map is read as sampled: the source's unsigned unpack
//!   (`× 255/127 − 128/127`) is compiled for `pc && DX_VERSION == 9` only,
//!   and MCC's DX11 template (`particle_templates/_0_8_1_0_0_1_0_0_0_0`)
//!   holds `1024 / 32767` but none of its constants. MCC halo3.dll uploads
//!   `a8r8g8b8` as `B8G8R8A8_UNORM` and `dxn` as `BC5_SNORM` (table
//!   `0x180801D30`), so an unsigned map pushes `0..1` (F16-DISTORT).
//! - Halo 2's frame distortion (`effect_shader_alphablend_distortion_0.psh`)
//!   reads a copy of the frame (the palette slot) at its pixel moved by its
//!   bump map, as the GL preview's `particle.frag` does.

use std::sync::{Arc, LazyLock};

use blam_sim::render::render_exposure::probe_of_lighting;
use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::mat_vec;
#[cfg(test)]
use blam_sim::render::render_view::DepthConvention;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_mesh::VertexAttribute;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_mesh::VertexLayout;
use blam_sim::effects::particles::ParticleAlbedo;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::SpriteShader;

/// The entry point particle materials answer.
pub const PARTICLE_ENTRY: EntryName = EntryName("fx_particles");

/// Floats in one corner as the storage buffer holds it: place 3, sprite 2,
/// next sprite 2, billboard 2, colour 4, extra 3, the two lean sides 3 + 3,
/// normal 3, the fog's colour added 3.
pub const CORNER_FLOATS: usize = 28;
/// Bytes in one corner.
pub const CORNER_BYTES: usize = CORNER_FLOATS * 4;
/// Where each of a corner's fields starts, in floats, in [`pack_corner`]'s
/// order (the vertex stage reads these offsets).
pub const CORNER_OFFSETS: [usize; 10] = [0, 3, 5, 7, 9, 13, 16, 19, 22, 25];
/// Bytes of the material's part of the block, after the 96-byte header:
/// nine vectors, the probe light's three rows, the distortion's four (the
/// camera's right, up and forward axes with `screen_constants`, and the
/// distortion flag and range), the fog's eight, the four maps' LOD bias
/// and the ten lighting constants.
pub const BLOCK_BYTES: usize = (9 + 3 + 4 + 8 + 1 + 10) * 16;

/// Reach's particle fog as one draw reads it (`compute_scattering` in
/// `shared\atmosphere.fx`, the vertex shader's): the fog table's
/// `s_atmosphere_precomputed_LUT_constants` (`lut_data[0..4]`), the fog light
/// (`s_fog_light_constants`, `fog_data0..2`), and `v_exposure.x`, which the
/// in-scatter is added at. The table is the level's fog table target, which
/// the particle material binds where it is given one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachParticleFog {
    pub lut: [[f32; 4]; 4],
    pub light: [[f32; 4]; 3],
    pub exposure: f32,
}

/// Halo 2's particle fog for one view (F16 H2-FOG): the vertex constants
/// `rasterizer_fog_set_vertex_constants` (M `0x934BA0`) sets once per
/// window, which `rasterizer\vertex_shaders_dx9\particle.vertex_shader`
/// (and `particle_plasma`, `particle_distortion`) reads: c12 the atmospheric
/// coordinate, c13 the depth below the planar fog's plane over its opaque
/// depth, c14 the planar distance coordinate, and c15 (clamp01(−eye
/// distance / opaque depth), 0, atmospheric max density, planar max
/// density). The shader multiplies the particle's alpha (`oD1.w`) by what
/// the fogs let through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2ParticleFog {
    pub rows: [[f32; 4]; 4],
}

impl H2ParticleFog {
    /// What the fogs let through at `point` (`particle.vertex_shader`'s
    /// `r8` block, with c4.w = 1 and c15.y = 0): the planar term blends the
    /// above-the-plane shape (depth and distance) toward the in-fog one
    /// (distance alone) by c15.x. The WGSL `h2_particle_fog` is the same.
    #[cfg(test)]
    pub fn transmission(&self, point: [f32; 3]) -> f32 {
        let [c12, c13, c14, c15] = self.rows;
        let dot = |c: [f32; 4]| c[0] * point[0] + c[1] * point[1] + c[2] * point[2] + c[3];
        let ramp = |t: f32| (1.0 - t).max(0.0).powi(2).min(1.0);
        let (depth, distance, atmospheric) = (ramp(dot(c13)), ramp(dot(c14)), ramp(dot(c12)));
        let above = (1.0 - (depth + distance).min(1.0)).powi(2);
        let inside = (1.0 - distance).powi(2);
        let planar = (c15[0] * (inside - above) + above) * c15[3];
        let atmospheric = (1.0 - atmospheric).powi(2) * c15[2];
        (1.0 - atmospheric) * (1.0 - planar)
    }
}

/// MCC's PC distortion range (`compute_normalized_distortion`: "on PC use
/// [0, 1] range instead", `distortion × 1024 / 32767`).
pub const DISTORTION_PC_RANGE: f32 = 1024.0 / 32767.0;

/// `_render_method_extern_screen_constants` for `view` (Ares
/// `render_method_submit.cpp`, the extern's case): `1 / width`,
/// `1 / height`, and `height / (2 tan(fov_y / 2))`, the pixels one unit
/// spans one unit ahead.
///
/// The span is measured through the view's own matrix (a unit up, one
/// unit ahead of the eye, after the divide), not read off
/// `projection[1][1]`: that is `1 / tan(fov_y / 2)` only in a standard
/// projection. The object view's (`View::of_orbit`, the GL
/// preview's `clip_position`) keeps the depth in its second row, where
/// `projection[1][1]` is the clip offset's share, 0 for a centred view:
/// every distortion there leaned by nothing and was clipped (F6-DIST,
/// the man cannon's shimmer).
pub fn screen_constants(view: &View) -> [f32; 3] {
    let [width, height] = view.size.map(|n| n.max(1) as f32);
    [1.0 / width, 1.0 / height, height * unit_span(view) * 0.5]
}

/// How much of the frame's height, in normalised device units, one world
/// unit across the view spans one unit ahead of the eye (0 where either
/// point has no place on the screen).
fn unit_span(view: &View) -> f32 {
    unit_spans(view)[1]
}

/// [`unit_span`] across and up: the frame's width and height, in normalised
/// device units, one world unit spans one unit ahead of the eye; at `d`
/// ahead it spans this over `d` (the view distance, not the clip w). The
/// standard projection's `P₀₀` and `P₁₁`, measured through the view's own
/// matrix, so it holds for the object view too (whose depth sits in eye y,
/// where `P₁₁` is 0 for a centred shot).
pub(in crate::app::model_preview) fn unit_spans(view: &View) -> [f32; 2] {
    let frame = blam_sim::render::render_view::view_frame_of(view);
    let ahead: [f32; 3] = std::array::from_fn(|k| frame.eye[k] + frame.forward[k]);
    let low = view.clip(ahead);
    if low[3].abs() <= f32::EPSILON {
        return [0.0; 2];
    }
    let span = |axis: [f32; 3], at: usize| {
        let high = view.clip(std::array::from_fn(|k| ahead[k] + axis[k]));
        if high[3].abs() <= f32::EPSILON {
            return 0.0;
        }
        (high[at] / high[3] - low[at] / low[3]).abs()
    };
    [span(frame.right, 0), span(frame.up, 1)]
}

/// The placeholder mesh's layout: one float per index, which the vertex
/// stage does not read (it reads the draw's corners by `vertex_index`).
pub fn particle_layout() -> VertexLayout {
    VertexLayout { stride: 4, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32, offset: 0 }] }
}

/// `corner` appended to `out` in [`CORNER_OFFSETS`]' order.
pub(in crate::app::model_preview) fn pack_corner(corner: &ParticleCorner, out: &mut Vec<u8>) {
    let [lean_u, lean_v] = corner.lean;
    let floats = corner
        .place
        .iter()
        .chain(&corner.sprite)
        .chain(&corner.next_sprite)
        .chain(&corner.billboard)
        .chain(&corner.color)
        .chain(&corner.extra)
        .chain(&lean_u)
        .chain(&lean_v)
        .chain(&corner.normal)
        .chain(&corner.add);
    for value in floats {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// `corners` as the storage buffer's bytes.
pub(in crate::app::model_preview) fn pack_corners(corners: &[ParticleCorner]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(corners.len() * CORNER_BYTES);
    for corner in corners {
        pack_corner(corner, &mut bytes);
    }
    bytes
}

/// How the program's `view_depth` turns a depth-buffer value back into a
/// distance along the view: the clip z and w of the eye (`b`, `e`) and their
/// change one world unit ahead (`a`, `c`), as `[a, b, c, e]`. Both are affine
/// along the forward axis, so `q = (a·t + b) / (c·t + e)` inverts to
/// `t = (b − q·e) / (q·c − a)`.
pub fn depth_terms(view: &View) -> [f32; 4] {
    let vp = view.view_projection();
    let p = view.position;
    let f = view.forward;
    let at = mat_vec(&vp, [p[0], p[1], p[2], 1.0]);
    let ahead = mat_vec(&vp, [p[0] + f[0], p[1] + f[1], p[2] + f[2], 1.0]);
    [ahead[2] - at[2], at[2], ahead[3] - at[3], at[3]]
}

/// The distance along the view a depth-buffer value `window` stands for, as
/// the program's `view_depth` computes it.
#[cfg(test)]
pub fn view_depth(terms: [f32; 4], depth: DepthConvention, window: f32) -> f32 {
    let q = match depth {
        DepthConvention::Direct => window,
        DepthConvention::GlFixup => window * 2.0 - 1.0,
    };
    let [a, b, c, e] = terms;
    (b - q * e) / (q * c - a)
}

/// The material's part of a particle draw's block (std140, after the header),
/// as `ParticleGl::draw` sets its uniforms: `look`'s option values, its
/// exposure-added light at `stops`, the soft fade's range where the frame's
/// depth is bound (`depth_fade`), the view's depth terms, Reach's probe light
/// and the ten lighting constants.
#[cfg(test)]
pub(in crate::app::model_preview) fn particle_block(look: &SpriteShader, lighting: &[[f32; 4]; 10], stops: f32, depth_fade: bool, view: &View) -> Vec<u8> {
    particle_block_at(look, lighting, (stops, None), depth_fade, view)
}

/// [`particle_block`] with the view's `V_ILLUM_EXPOSURE` (`illum`) where a
/// level's camera fx gives one, which Halo 3's constant self-illumination is
/// added at ([`SpriteShader::add_at`]).
#[cfg(test)]
pub(in crate::app::model_preview) fn particle_block_at(look: &SpriteShader, lighting: &[[f32; 4]; 10], (stops, illum): (f32, Option<f32>), depth_fade: bool, view: &View) -> Vec<u8> {
    particle_block_fogged(look, lighting, (stops, illum), depth_fade, view, None)
}

/// [`particle_block_at`] with Reach's particle fog where the look fogs
/// (`SpriteShader::reach_fog`) and the draw has the level's fog table.
#[cfg(test)]
pub(in crate::app::model_preview) fn particle_block_fogged(look: &SpriteShader, lighting: &[[f32; 4]; 10], (stops, illum): (f32, Option<f32>), depth_fade: bool, view: &View, fog: Option<ReachParticleFog>) -> Vec<u8> {
    particle_block_with_fog(look, lighting, (stops, illum), depth_fade, view, fog, None)
}

/// [`particle_block_fogged`] with Halo 2's particle fog (`h2`), which every
/// look of a Halo 2 set takes: its rows sit where Reach's LUT constants do
/// (a Halo 2 draw has none), flagged by `fog[7].z`.
pub(in crate::app::model_preview) fn particle_block_with_fog(
    look: &SpriteShader,
    lighting: &[[f32; 4]; 10],
    (stops, illum): (f32, Option<f32>),
    depth_fade: bool,
    view: &View,
    fog: Option<ReachParticleFog>,
    h2: Option<H2ParticleFog>,
) -> Vec<u8> {
    let flag = f32::from;
    let constants = look.constants;
    let fade = if depth_fade { look.depth_fade.unwrap_or(0.0) } else { 0.0 };
    let contrast = look.smooth_contrast();
    let [add_r, add_g, add_b] = look.add_at(stops, illum);
    let [tint_r, tint_g, tint_b] = constants.tint;
    let [scale, offset] = contrast.unwrap_or([0.0; 2]);
    // The effect's lightprobe (its object's sample in a Reach level).
    let light = probe_of_lighting(lighting);
    let row = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
    let frame = blam_sim::render::render_view::view_frame_of(view);
    let [inverse_width, inverse_height, pixels_per_unit] = screen_constants(view);
    let with = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
    let vectors: [[f32; 4]; 16] = [
        [look.albedo as i32 as f32, flag(look.black_point), flag(look.blend == Gen3Blend::Multiply), flag(look.lit_pixels)],
        [flag(look.blend == Gen3Blend::PreMultiplied), flag(look.alpha_test), 0.0, flag(contrast.is_some())],
        [tint_r, tint_g, tint_b, look.distortion.unwrap_or(0.0)],
        [constants.modulation, constants.alpha_modulation, fade, look.sphere_warp.unwrap_or(0.0)],
        [add_r, add_g, add_b, look.palette_shift.unwrap_or(0.0)],
        constants.base_xform,
        constants.second_xform,
        [flag(look.plasma_second_sprite), flag(look.unit_particle_alpha), scale, offset],
        depth_terms(view),
        row(light.direction),
        row(light.bright),
        row(light.dark),
        with(frame.right, pixels_per_unit),
        with(frame.up, inverse_width),
        with(frame.forward, inverse_height),
        [flag(look.distortion.is_some() && look.albedo != ParticleAlbedo::FrameDistortion), DISTORTION_PC_RANGE, 0.0, 0.0],
    ];
    let fog = fog.filter(|_| look.reach_fog);
    let h2 = h2.filter(|_| fog.is_none());
    let [lut0, lut1, lut2, lut3] = fog.map_or_else(|| h2.map_or([[0.0; 4]; 4], |h2| h2.rows), |fog| fog.lut);
    let [light0, light1, light2] = fog.map_or([[0.0; 4]; 3], |fog| fog.light);
    let fogged = [lut0, lut1, lut2, lut3, light0, light1, light2, [flag(fog.is_some()), fog.map_or(0.0, |fog| fog.exposure), flag(h2.is_some()), 0.0]];
    let mut bytes = Vec::with_capacity(BLOCK_BYTES);
    let lod_bias = [look.lod_bias.map(|bias| bias.at(view.size[1]))];
    for value in vectors.iter().chain(fogged.iter()).chain(lod_bias.iter()).chain(lighting.iter()).flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// The program, with each albedo option's number written in.
const PARTICLE_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // x: 1 when the matrix writes OpenGL depth; y, z: the viewport; w: time.
    params: vec4<f32>,
    // albedo, black point, multiply, lit
    mode0: vec4<f32>,
    // premultiplied, alpha test, (unused), per-pixel smooth
    mode1: vec4<f32>,
    // tint, distortion scale
    tint: vec4<f32>,
    // modulation, alpha modulation, depth fade range, sphere warp
    shape: vec4<f32>,
    // the added light, palette shift
    add: vec4<f32>,
    base_xform: vec4<f32>,
    second_xform: vec4<f32>,
    // plasma reads its second noise at the second sprite, unit particle alpha, contrast scale, offset
    mode2: vec4<f32>,
    // the view's clip z and w along its forward axis: a, b, c, e
    depth: vec4<f32>,
    reach_light: array<vec4<f32>, 3>,
    // The camera's right (w: screen_constants.z, pixels a unit spans a
    // unit ahead), up (w: 1 / width) and forward (w: 1 / height) axes;
    // then x: a distortion particle, y: MCC's PC range.
    distortion: array<vec4<f32>, 4>,
    // Reach's particle fog: the LUT constants (lut_data[0..4]), the fog
    // light (fog_data0..2), then x: on, y: v_exposure.x. z: Halo 2's
    // particle fog on, its c12..c15 in the first four.
    fog: array<vec4<f32>, 8>,
    // The sampler LOD bias of the base, alpha, palette and second maps
    // (Reach's `MipLODBias`; 0 for Halo 3 and ODST).
    lod_bias: vec4<f32>,
    lighting: array<vec4<f32>, 10>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var base_map: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var alpha_map: texture_2d<f32>;
@group(1) @binding(3) var alpha_sampler: sampler;
@group(1) @binding(4) var palette_map: texture_2d<f32>;
@group(1) @binding(5) var palette_sampler: sampler;
@group(1) @binding(6) var second_map: texture_2d<f32>;
@group(1) @binding(7) var second_sampler: sampler;
@group(1) @binding(8) var scene_depth: texture_2d<f32>;
@group(1) @binding(10) var fog_table: texture_2d<f32>;
@group(1) @binding(11) var fog_sampler: sampler;

// Halo 2's particle fog (`particle.vertex_shader`'s `r8` block, c12..c15
// in `fog[0..4]`): what the atmospheric and planar fogs let through at
// `world`, which the particle's alpha is multiplied by.
fn h2_particle_fog(world: vec3<f32>) -> f32 {
    let p = vec4<f32>(world, 1.0);
    let depth = h2_fog_ramp(dot(p, draw.fog[1]));
    let distance = h2_fog_ramp(dot(p, draw.fog[2]));
    let atmospheric = h2_fog_ramp(dot(p, draw.fog[0]));
    let above = 1.0 - min(depth + distance, 1.0);
    let inside = 1.0 - distance;
    let c15 = draw.fog[3];
    let planar = (c15.x * (inside * inside - above * above) + above * above) * c15.w;
    return (1.0 - (1.0 - atmospheric) * (1.0 - atmospheric) * c15.z) * (1.0 - planar);
}

// `min(max(1 - t, 0)², 1)`.
fn h2_fog_ramp(t: f32) -> f32 {
    let r = max(1.0 - t, 0.0);
    return min(r * r, 1.0);
}

// Reach's `get_atmosphere_fog_optimized_LUT` with its fog light
// (`shared\atmosphere_core.fx`, `atmosphere_lut.fx`): (inscatter, extinction).
fn reach_particle_fog(world: vec3<f32>) -> vec4<f32> {
    let eye = draw.eye.xyz;
    var direction = world - eye;
    let distance = length(direction);
    direction = direction / max(distance, 1e-6);
    let lut0 = draw.fog[0];
    let lut1 = draw.fog[1];
    let lut2 = draw.fog[2];
    let z_geom = abs(world.z - eye.z) + 0.0001;
    let z_table = abs(clamp(world.z, lut0.z, lut0.w) - lut1.z) + 0.0001;
    let x = clamp(sqrt(distance * lut0.y * z_table / z_geom), 0.0, 1.0);
    let relative = max(world.z - lut0.z, 0.0001);
    let y = clamp(exp2(log2(relative) * lut2.x - lut2.y), 0.0, 1.0);
    var fog = textureSampleLevel(fog_table, fog_sampler, vec2<f32>(x, y), 0.0);
    fog = vec4<f32>(fog.rgb * fog.rgb, fog.a);
    let light0 = draw.fog[4];
    let light1 = draw.fog[5];
    let light2 = draw.fog[6];
    var scale = 1.0 - fog.a;
    scale = clamp((scale - light2.z) / (1.0 - light2.z), 0.0, 1.0);
    scale = pow(max(scale, 0.0000001), light2.y);
    let ratio = clamp(dot(direction, light0.xyz) * light0.w + light1.w, 0.0, 1.0);
    let light = light1.xyz * pow(ratio, light2.x);
    return vec4<f32>(fog.rgb + scale * light, fog.a);
}

const ALBEDO_DIFFUSE_BILLBOARD_ALPHA: i32 = $DIFFUSE_BILLBOARD_ALPHA;
const ALBEDO_DIFFUSE_SPRITE_ALPHA: i32 = $DIFFUSE_SPRITE_ALPHA;
const ALBEDO_PALETTE: i32 = $PALETTE;
const ALBEDO_PALETTE_BILLBOARD_ALPHA: i32 = $PALETTE_BILLBOARD_ALPHA;
const ALBEDO_PALETTE_SPRITE_ALPHA: i32 = $PALETTE_SPRITE_ALPHA;
const ALBEDO_DIFFUSE_MODULATED: i32 = $DIFFUSE_MODULATED;
const ALBEDO_PALETTE_GLOW: i32 = $PALETTE_GLOW;
const ALBEDO_PALETTE_PLASMA: i32 = $PALETTE_PLASMA;
const ALBEDO_H2_TINT: i32 = $H2_TINT;
const ALBEDO_H2_MULTIPLY_ADD: i32 = $H2_MULTIPLY_ADD;
const ALBEDO_H2_DISTORTION: i32 = $H2_DISTORTION;
const ALBEDO_PALETTE_2D_PLASMA: i32 = $PALETTE_2D_PLASMA;

@group(2) @binding(0) var<storage, read> corners: array<f32>;

fn corner2(at: u32) -> vec2<f32> {
    return vec2<f32>(corners[at], corners[at + 1u]);
}

fn corner3(at: u32) -> vec3<f32> {
    return vec3<f32>(corners[at], corners[at + 1u], corners[at + 2u]);
}

fn corner4(at: u32) -> vec4<f32> {
    return vec4<f32>(corners[at], corners[at + 1u], corners[at + 2u], corners[at + 3u]);
}

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) sprite: vec2<f32>,
    @location(1) next_sprite: vec2<f32>,
    @location(2) billboard: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) extra: vec3<f32>,
    // A distortion's tangent and binormal in view space (right, up).
    @location(5) lean: vec4<f32>,
    @location(6) normal: vec3<f32>,
    // `m_depth`: the corner's distance along the view.
    @location(7) depth: f32,
    // `m_color_add` past the constant self-illumination: the fog's in-scatter.
    @location(8) add: vec3<f32>,
};

@vertex
fn vs_particle(@builtin(vertex_index) index: u32) -> VsOut {
    var out: VsOut;
    // Indices past the draw's corners collapse, whole triangles at a time,
    // to one point outside the view.
    if (index >= arrayLength(&corners) / $CORNER_FLOATSu) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let at = index * $CORNER_FLOATSu;
    let place = corner3(at + $AT_PLACEu);
    var clip = draw.view_proj * vec4<f32>(place, 1.0);
    // `vertex_basis` in view space: (-Camera_Left, Camera_Up) components.
    let side_u = corner3(at + $AT_LEAN_Uu);
    let side_v = corner3(at + $AT_LEAN_Vu);
    let right = draw.distortion[0].xyz;
    let up = draw.distortion[1].xyz;
    out.lean = vec4<f32>(dot(right, side_u), dot(up, side_u), dot(right, side_v), dot(up, side_v));
    out.depth = dot(draw.distortion[2].xyz, place - draw.eye.xyz);
    if (draw.params.x > 0.5) {
        clip.z = (clip.z + clip.w) * 0.5;
    }
    clip.y = -clip.y;
    out.clip = clip;
    out.sprite = corner2(at + $AT_SPRITEu);
    out.next_sprite = corner2(at + $AT_NEXT_SPRITEu);
    out.billboard = corner2(at + $AT_BILLBOARDu);
    out.color = corner4(at + $AT_COLORu);
    out.extra = corner3(at + $AT_EXTRAu);
    out.normal = corner3(at + $AT_NORMALu);
    out.add = corner3(at + $AT_ADDu);
    // Reach's `fog` `on` (`particle_render.hlsl`): `m_color.xyz *=
    // extinction`, `m_color_add += inscatter * v_exposure.x`, per vertex.
    if (draw.fog[7].x > 0.5) {
        let fog = reach_particle_fog(place);
        out.color = vec4<f32>(out.color.rgb * fog.a, out.color.a);
        out.add = out.add + fog.rgb * draw.fog[7].y;
    }
    // Halo 2's: `oD1.w = alpha × r8.w`, per vertex.
    if (draw.fog[7].z > 0.5) {
        out.color = vec4<f32>(out.color.rgb, out.color.a * h2_particle_fog(place));
    }
    return out;
}

// The distance along the view a depth-buffer value stands for.
fn view_depth(window: f32) -> f32 {
    var q = window;
    if (draw.params.x > 0.5) {
        q = window * 2.0 - 1.0;
    }
    let t = draw.depth;
    return (t.y - q * t.w) / (q * t.z - t.x);
}

// `sample_diffuse`; `other` is the second sprite, which only the plasmas read.
fn albedo_at(sprite: vec2<f32>, other: vec2<f32>, billboard: vec2<f32>, row: f32, particle_alpha: f32, depth_fade: f32) -> vec4<f32> {
    let albedo = i32(draw.mode0.x + 0.5);
    let external_alpha = particle_alpha * depth_fade;
    if (albedo == ALBEDO_DIFFUSE_MODULATED) {
        let diffuse = textureSampleBias(base_map, base_sampler, sprite, draw.lod_bias.x);
        let brightness = dot(diffuse.rgb, diffuse.rgb) / sqrt(3.0);
        return vec4<f32>(diffuse.rgb * mix(draw.tint.xyz, vec3<f32>(1.0), vec3<f32>(draw.shape.x * brightness)), diffuse.a);
    }
    if (albedo == ALBEDO_PALETTE_GLOW) {
        let ramp = textureSampleBias(base_map, base_sampler, sprite, draw.lod_bias.x).g;
        let glow = row * ramp;
        return vec4<f32>(clamp(draw.tint.xyz * glow * pow(2.0, glow * 6.0), vec3<f32>(0.0), vec3<f32>(1.0)), ramp);
    }
    if (albedo == ALBEDO_PALETTE_PLASMA || albedo == ALBEDO_PALETTE_2D_PLASMA) {
        var second = sprite;
        if (draw.mode2.x > 0.5) {
            second = other;
        }
        let noise_a = textureSampleBias(base_map, base_sampler, sprite * draw.base_xform.xy + draw.base_xform.zw, draw.lod_bias.x).r;
        let noise_b = textureSampleBias(second_map, second_sampler, second * draw.second_xform.xy + draw.second_xform.zw, draw.lod_bias.w).r;
        let alpha = textureSampleBias(alpha_map, alpha_sampler, billboard, draw.lod_bias.y).a;
        if (albedo == ALBEDO_PALETTE_2D_PLASMA) {
            var index = clamp(abs(noise_a - noise_b), 0.0, 1.0);
            index = clamp(index + (1.0 - alpha * particle_alpha) * draw.add.w, 0.0, 1.0);
            return vec4<f32>(textureSampleBias(palette_map, palette_sampler, vec2<f32>(index, depth_fade), draw.lod_bias.z).rgb, alpha);
        }
        let index = clamp(abs(noise_a - noise_b) + (1.0 - alpha * external_alpha) * draw.shape.y, 0.0, 1.0);
        return vec4<f32>(textureSampleBias(palette_map, palette_sampler, vec2<f32>(index, row), draw.lod_bias.z).rgb, alpha);
    }
    let base = textureSampleBias(base_map, base_sampler, sprite, draw.lod_bias.x);
    var tone = base;
    if (albedo >= ALBEDO_PALETTE && albedo <= ALBEDO_PALETTE_SPRITE_ALPHA) {
        var index = clamp(base.r + (1.0 - depth_fade * particle_alpha) * draw.add.w, 0.0, 1.0);
        if (draw.add.w == 0.0) {
            index = base.r;
        }
        tone = textureSampleBias(palette_map, palette_sampler, vec2<f32>(index, row), draw.lod_bias.z);
    }
    if (albedo == ALBEDO_DIFFUSE_BILLBOARD_ALPHA || albedo == ALBEDO_PALETTE_BILLBOARD_ALPHA) {
        tone.a = textureSampleBias(alpha_map, alpha_sampler, billboard, draw.lod_bias.y).a;
    } else if (albedo == ALBEDO_DIFFUSE_SPRITE_ALPHA || albedo == ALBEDO_PALETTE_SPRITE_ALPHA) {
        tone.a = textureSampleBias(alpha_map, alpha_sampler, sprite, draw.lod_bias.y).a;
    }
    return tone;
}

@fragment
fn fs_particle(i: VsOut) -> @location(0) vec4<f32> {
    let albedo = i32(draw.mode0.x + 0.5);
    let distorts = draw.distortion[3].x > 0.5;
    if (albedo == ALBEDO_H2_DISTORTION) {
        // `effect_shader_alphablend_distortion_0.psh` (U is the decode's
        // green, V its red), as the GL preview's `particle.frag`: MCC makes
        // `v8u8` an `R8G8_SNORM` texture, so the shader's unsigned-to-signed
        // `bump - round(bump)` runs on bytes already signed.
        let signed_byte = round(textureSample(base_map, base_sampler, i.sprite).gr * 127.0);
        let signed_unit = max(signed_byte / 127.0, vec2<f32>(-1.0));
        let bump = signed_unit - round(signed_unit);
        // The targets keep OpenGL's rows (finding 7): the game's v runs down
        // the frame, these up.
        let screen = i.clip.xy / max(draw.params.yz, vec2<f32>(1.0));
        let moved = screen + draw.shape.x / 64.0 * vec2<f32>(bump.x, -bump.y);
        let behind = textureSample(palette_map, palette_sampler, moved).rgb;
        if (i.color.a <= 0.0) {
            discard;
        }
        return vec4<f32>(behind * i.color.rgb, i.color.a);
    }
    var depth_fade = 1.0;
    if (draw.shape.z > 0.0) {
        let size = vec2<i32>(textureDimensions(scene_depth));
        // A distortion draws into the distortion target's viewport, which
        // may be smaller than the depth (`screen_coords *= 2` under
        // `DISTORTION_MULTISAMPLED`): its pixel is scaled to the depth's.
        var scale = vec2<f32>(1.0);
        if (distorts) {
            scale = vec2<f32>(size) / max(draw.params.yz, vec2<f32>(1.0));
        }
        let texel = clamp(vec2<i32>(i.clip.xy * scale), vec2<i32>(0), size - vec2<i32>(1));
        let scene = textureLoad(scene_depth, texel, 0).r;
        let behind = view_depth(scene) - view_depth(i.clip.z);
        depth_fade = clamp(behind / draw.shape.z, 0.0, 1.0);
    }
    // Reach's `calc_warp` `sphere`: both sprites pushed out toward the rim.
    let rim = i.billboard * 2.0 - 1.0;
    var warp = vec2<f32>(0.0);
    if (draw.shape.w != 0.0) {
        warp = rim * dot(rim, rim) * dot(rim, rim) * draw.shape.w;
    }
    let sprite = i.sprite + warp;
    let next_sprite = i.next_sprite + warp;
    // Reach's beams sample with a `particle_alpha` of 1.
    var particle_alpha = i.color.a;
    if (draw.mode2.y > 0.5) {
        particle_alpha = 1.0;
    }
    let first = albedo_at(sprite, next_sprite, i.billboard, i.extra.y, particle_alpha, depth_fade);
    let second = albedo_at(next_sprite, sprite, i.billboard, i.extra.y, particle_alpha, depth_fade);
    var color = mix(first, second, vec4<f32>(i.extra.x));
    if (distorts) {
        // `compute_normalized_distortion`: the map's push along the
        // particle's view-space sides, over its depth, in pixels
        // (`screen_constants.z`), times `distortion_scale` and MCC's PC range,
        // then in frame widths and heights (`screen_constants.xy`). The
        // map is read as sampled: MCC's DX11 build has no unsigned unpack
        // (`× 255/127 − 128/127` is `pc && DX_VERSION == 9` only), so an
        // unsigned map pushes 0..1 and a `dxn` (BC5_SNORM) −1..1.
        let map = color.xy;
        let displacement = vec2<f32>(map.x, -map.y) * draw.distortion[0].w * i.color.a * depth_fade;
        let frame = vec2<f32>(dot(i.lean.xy, displacement), dot(i.lean.zw, displacement)) / i.depth;
        // "We now require pixel kill for correctness, because we don't use
        // depth test."
        if (dot(frame, frame) == 0.0) {
            discard;
        }
        let distortion = draw.tint.w * frame * draw.distortion[3].y;
        return vec4<f32>(distortion * vec2<f32>(draw.distortion[1].w, draw.distortion[2].w), 0.0, 1.0);
    }
    color.a = color.a * depth_fade;
    if (draw.mode0.y > 0.5) {
        let black = i.extra.z;
        let middle = (black + 1.0) * 0.5;
        color.a = middle * clamp((color.a - black) / (middle - black), 0.0, 1.0) + clamp(color.a - middle, 0.0, 1.0);
    }
    if (draw.mode1.y > 0.5) {
        if (color.a < 0.5) {
            discard;
        }
        color.a = 1.0;
    }
    if (albedo == ALBEDO_H2_TINT) {
        var fourth = color.rgb * color.rgb;
        fourth = fourth * fourth;
        let toward = mix(fourth, color.rgb, i.color.rgb);
        color = vec4<f32>(mix(toward, color.rgb * i.color.rgb, vec3<f32>(draw.shape.x)), color.a * i.color.a);
    } else if (albedo == ALBEDO_H2_MULTIPLY_ADD) {
        color = vec4<f32>(color.rgb * i.color.rgb * i.color.a, color.a * i.color.a);
    } else {
        color = color * i.color;
    }
    if (draw.mode0.w > 0.5) {
        let ambient = 0.886227 * draw.lighting[0].xyz;
        let n = normalize(i.normal);
        let a = n * n.yzx;
        let b = vec4<f32>(n * n, 1.0 / 3.0);
        let first_order = vec3<f32>(dot(n, draw.lighting[1].xyz), dot(n, draw.lighting[2].xyz), dot(n, draw.lighting[3].xyz));
        let second_order = vec3<f32>(dot(a, draw.lighting[4].xyz), dot(a, draw.lighting[5].xyz), dot(a, draw.lighting[6].xyz));
        let third_order = vec3<f32>(dot(b, draw.lighting[7]), dot(b, draw.lighting[8]), dot(b, draw.lighting[9]));
        let full = ambient - 2.0 * 0.511664 * first_order - 2.0 * 0.429043 * second_order - 0.429043 * third_order;
        color = vec4<f32>(color.rgb * mix(ambient, full, vec3<f32>(color.a)) / 3.1415926535, color.a);
    }
    if (draw.mode1.w > 0.5) {
        // Reach's `per_pixel_smooth`: from the probe's dark to its bright.
        let cosine = dot(normalize(i.normal), draw.reach_light[0].xyz);
        let toward = pow(clamp(cosine * draw.mode2.z + draw.mode2.w, 0.0, 1.0), 3.0);
        color = vec4<f32>(color.rgb * mix(draw.reach_light[2].xyz, draw.reach_light[1].xyz, vec3<f32>(toward)), color.a);
    }
    if (draw.mode0.z > 0.5) {
        color = vec4<f32>(mix(vec3<f32>(1.0), color.rgb, vec3<f32>(color.a)), color.a);
    } else {
        color = vec4<f32>(color.rgb + draw.add.xyz + i.add, color.a);
    }
    // `convert_to_render_target_premultiplied_alpha`.
    if (draw.mode1.x > 0.5 && albedo != ALBEDO_H2_MULTIPLY_ADD) {
        color = vec4<f32>(color.rgb * color.a, color.a);
    }
    return color;
}
"#;

/// The program's source, each albedo option's number written in from the
/// option it stands for.
pub fn particle_wgsl() -> String {
    let numbers = [
        ("$DIFFUSE_BILLBOARD_ALPHA", ParticleAlbedo::DiffuseBillboardAlpha),
        ("$DIFFUSE_SPRITE_ALPHA", ParticleAlbedo::DiffuseSpriteAlpha),
        // Before `$PALETTE`, which is a prefix of these.
        ("$PALETTE_BILLBOARD_ALPHA", ParticleAlbedo::PaletteBillboardAlpha),
        ("$PALETTE_SPRITE_ALPHA", ParticleAlbedo::PaletteSpriteAlpha),
        ("$PALETTE_GLOW", ParticleAlbedo::PaletteGlow),
        ("$PALETTE_PLASMA", ParticleAlbedo::PalettePlasma),
        ("$PALETTE_2D_PLASMA", ParticleAlbedo::Palette2dPlasma),
        ("$PALETTE", ParticleAlbedo::Palette),
        ("$DIFFUSE_MODULATED", ParticleAlbedo::DiffuseModulated),
        ("$H2_TINT", ParticleAlbedo::BrightTint),
        ("$H2_MULTIPLY_ADD", ParticleAlbedo::MultiplyAdd),
        ("$H2_DISTORTION", ParticleAlbedo::FrameDistortion),
    ];
    let text = numbers.iter().fold(PARTICLE_WGSL.to_owned(), |text, (name, albedo)| text.replace(name, &(*albedo as i32).to_string()));
    let [place, sprite, next_sprite, billboard, color, extra, lean_u, lean_v, normal, add] = CORNER_OFFSETS;
    let offsets = [
        ("$CORNER_FLOATS", CORNER_FLOATS),
        ("$AT_PLACE", place),
        ("$AT_SPRITE", sprite),
        ("$AT_NEXT_SPRITE", next_sprite),
        ("$AT_BILLBOARD", billboard),
        ("$AT_COLOR", color),
        ("$AT_EXTRA", extra),
        ("$AT_LEAN_U", lean_u),
        ("$AT_LEAN_V", lean_v),
        ("$AT_NORMAL", normal),
        ("$AT_ADD", add),
    ];
    offsets.iter().fold(text, |text, (name, offset)| text.replace(name, &offset.to_string()))
}

static SOURCE: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(particle_wgsl()));

fn stage(entry: &str) -> ShaderStage {
    ShaderStage { label: "particles", source: StageSource::Wgsl(SOURCE.clone()), entry: entry.to_owned() }
}

/// The program's vertex stage.
pub fn vertex_stage() -> ShaderStage {
    stage("vs_particle")
}

/// The program's fragment stage.
pub fn fragment_stage() -> ShaderStage {
    stage("fs_particle")
}

static IDS: LazyLock<(ShaderId, ShaderId)> = LazyLock::new(|| (vertex_stage().id(), fragment_stage().id()));

/// The vertex and fragment stages' ids.
pub fn stage_ids() -> (ShaderId, ShaderId) {
    *IDS
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_tags::math::RealPoint3d;

    #[test]
    fn the_particle_program_validates() {
        let source = particle_wgsl();
        assert!(!source.contains('$'), "every albedo number is written in");
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
        // Each option keeps its own number: `$PALETTE` did not eat the
        // longer names that start with it.
        assert!(source.contains(&format!("ALBEDO_PALETTE_GLOW: i32 = {};", ParticleAlbedo::PaletteGlow as i32)));
        assert!(source.contains(&format!("ALBEDO_PALETTE: i32 = {};", ParticleAlbedo::Palette as i32)));
    }

    /// A corner packs each field where [`CORNER_OFFSETS`] says (what the
    /// vertex stage reads), in [`CORNER_BYTES`].
    #[test]
    fn a_corner_packs_where_the_vertex_stage_reads_it() {
        let corner = ParticleCorner {
            place: [1.0, 2.0, 3.0],
            sprite: [4.0, 5.0],
            next_sprite: [6.0, 7.0],
            billboard: [8.0, 9.0],
            color: [10.0, 11.0, 12.0, 13.0],
            extra: [14.0, 15.0, 16.0],
            lean: [[17.0, 18.0, 19.0], [20.0, 21.0, 22.0]],
            normal: [23.0, 24.0, 25.0],
            add: [26.0, 27.0, 28.0],
        };
        let bytes = pack_corners(&[corner, corner]);
        assert_eq!(bytes.len(), 2 * CORNER_BYTES);
        let float_at = |index: usize| f32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().expect("four bytes"));
        let firsts: Vec<f32> = CORNER_OFFSETS.iter().map(|&offset| float_at(CORNER_FLOATS + offset)).collect();
        assert_eq!(firsts, vec![1.0, 4.0, 6.0, 8.0, 10.0, 14.0, 17.0, 20.0, 23.0, 26.0], "the second corner's fields");
        // The placeholder mesh carries one float an index.
        assert_eq!(particle_layout().stride, 4);
    }

    /// The block is the WGSL struct's size after the header, the albedo
    /// option first and the lighting constants last.
    /// ZAN-FOAM: the four maps' LOD bias sits after the fog's eight rows,
    /// at the view's height: Reach's mode 10 is −0.5, a self-illum map at
    /// 1080 rows moves to mode 8 (none), a sharpened one (12) is −1. The
    /// control: a Halo 3 look (no bias) writes zeros there.
    #[test]
    fn the_block_carries_each_maps_lod_bias() {
        use blam_sim::bitmaps::bitmap_images::LodBias;
        let lighting = [[0.0; 4]; 10];
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([1920, 1080]);
        let mut look = SpriteShader::plain(Gen3Blend::AlphaBlend);
        look.lod_bias = [LodBias { mode: 10, by_height: false }, LodBias { mode: 10, by_height: true }, LodBias { mode: 12, by_height: false }, LodBias::NONE];
        let block = particle_block(&look, &lighting, 0.0, false, &view);
        assert_eq!(block.len(), BLOCK_BYTES);
        let at = (9 + 3 + 4 + 8) * 16;
        let row = |block: &[u8]| -> [f32; 4] { std::array::from_fn(|k| f32::from_le_bytes(block[at + 4 * k..at + 4 * k + 4].try_into().expect("four bytes"))) };
        assert_eq!(row(&block), [-0.5, 0.0, -1.0, 0.0]);
        let plain = particle_block(&SpriteShader::plain(Gen3Blend::AlphaBlend), &lighting, 0.0, false, &view);
        assert_eq!(row(&plain), [0.0; 4], "control: no bias");
    }

    #[test]
    fn the_block_lays_out_as_the_program_reads_it() {
        let mut look = SpriteShader::plain(Gen3Blend::Multiply);
        look.albedo = ParticleAlbedo::PaletteGlow;
        look.depth_fade = Some(0.25);
        let mut lighting = [[0.0; 4]; 10];
        lighting[9] = [9.0, 8.0, 7.0, 6.0];
        let view = FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360]);
        let block = particle_block(&look, &lighting, 0.0, true, &view);
        assert_eq!(block.len(), BLOCK_BYTES);
        let float_at = |offset: usize| f32::from_le_bytes(block[offset..offset + 4].try_into().expect("four bytes"));
        assert_eq!(float_at(0), ParticleAlbedo::PaletteGlow as i32 as f32);
        assert_eq!(float_at(8), 1.0, "a multiply blends toward white");
        assert_eq!(float_at(3 * 16 + 8), 0.25, "the fade range, with depth bound");
        assert_eq!(float_at(BLOCK_BYTES - 16), 9.0);
        assert_eq!(float_at(BLOCK_BYTES - 4), 6.0);
        let no_depth = particle_block(&look, &lighting, 0.0, false, &view);
        assert_eq!(f32::from_le_bytes(no_depth[56..60].try_into().expect("four bytes")), 0.0, "no depth, no fade");
        // The distortion's four vectors sit after the probe light's rows:
        // the camera's right with `screen_constants.z`, up with `1 / width`,
        // forward with `1 / height`, then the flag (off: not a distortion).
        let frame = blam_sim::render::render_view::view_frame_of(&view);
        let [inverse_width, inverse_height, pixels] = screen_constants(&view);
        let at = 12 * 16;
        assert_eq!([float_at(at), float_at(at + 4), float_at(at + 8), float_at(at + 12)], [frame.right[0], frame.right[1], frame.right[2], pixels]);
        assert_eq!(float_at(at + 16 + 12), inverse_width);
        assert_eq!([float_at(at + 32), float_at(at + 44)], [frame.forward[0], inverse_height]);
        assert_eq!(float_at(at + 48), 0.0, "a plain look is not a distortion");
        let mut bends = SpriteShader::plain(Gen3Blend::Additive);
        bends.distortion = Some(2.0);
        let bent = particle_block(&bends, &lighting, 0.0, true, &view);
        let bent_at = |offset: usize| f32::from_le_bytes(bent[offset..offset + 4].try_into().expect("four bytes"));
        assert_eq!((bent_at(at + 48), bent_at(at + 52), bent_at(2 * 16 + 12)), (1.0, DISTORTION_PC_RANGE, 2.0), "flag, range, scale");
        // Halo 2's frame distortion is its own albedo, not a gen3 distortion.
        bends.albedo = ParticleAlbedo::FrameDistortion;
        let h2 = particle_block(&bends, &lighting, 0.0, true, &view);
        assert_eq!(f32::from_le_bytes(h2[at + 48..at + 52].try_into().expect("four bytes")), 0.0);
    }

    /// Reach's particle fog rides the block between the distortion's
    /// vectors and the lighting: the LUT constants, the fog light, then the
    /// flag and `v_exposure.x`, as the program's `fog` array reads them.
    /// Control: a look that does not fog (`reach_fog` off) gets the flag off
    /// and nothing else, whatever fog the draw has.
    #[test]
    fn reach_particle_fog_rides_the_block() {
        let view = FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360]);
        let fog = ReachParticleFog { lut: [[1.0, 2.0, 3.0, 4.0], [5.0; 4], [6.0; 4], [7.0; 4]], light: [[8.0; 4], [9.0; 4], [10.0, 11.0, 12.0, 0.0]], exposure: 0.5 };
        let mut look = SpriteShader::plain(Gen3Blend::AlphaBlend);
        look.reach_fog = true;
        let block = particle_block_fogged(&look, &[[0.0; 4]; 10], (0.0, None), true, &view, Some(fog));
        assert_eq!(block.len(), BLOCK_BYTES);
        let float_at = |bytes: &[u8], offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"));
        let at = 16 * 16;
        assert_eq!([float_at(&block, at), float_at(&block, at + 12)], [1.0, 4.0], "lut_data[0]");
        assert_eq!(float_at(&block, at + 6 * 16 + 8), 12.0, "fog_data2.z, the nearby cutoff");
        assert_eq!([float_at(&block, at + 7 * 16), float_at(&block, at + 7 * 16 + 4)], [1.0, 0.5], "on, at v_exposure.x");
        assert_eq!(float_at(&block, at + 8 * 16), 0.0, "the lighting follows");
        let plain = particle_block_fogged(&SpriteShader::plain(Gen3Blend::AlphaBlend), &[[0.0; 4]; 10], (0.0, None), true, &view, Some(fog));
        assert!((at..at + 8 * 16).step_by(4).all(|offset| float_at(&plain, offset) == 0.0), "control: no fog option, no fog");
    }

    /// Halo 2's particle fog rides where Reach's LUT constants do, flagged
    /// by `fog[7].z`, for every look. Controls: no fog leaves the rows and
    /// flag 0; a Reach-fogged look with both takes Reach's alone.
    #[test]
    fn h2_particle_fog_rides_the_block() {
        let view = FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.3, pitch: -0.2, fov_y: 1.1, speed: 1.0 }.view([640, 360]);
        let h2 = H2ParticleFog { rows: [[1.0, 2.0, 3.0, 4.0], [5.0; 4], [6.0; 4], [0.25, 0.0, 0.5, 1.0]] };
        let look = SpriteShader::plain(Gen3Blend::AlphaBlend);
        let float_at = |bytes: &[u8], offset: usize| f32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"));
        let at = 16 * 16;
        let block = particle_block_with_fog(&look, &[[0.0; 4]; 10], (0.0, None), false, &view, None, Some(h2));
        assert_eq!(block.len(), BLOCK_BYTES);
        assert_eq!([float_at(&block, at), float_at(&block, at + 12)], [1.0, 4.0], "c12");
        assert_eq!(float_at(&block, at + 3 * 16 + 12), 1.0, "c15.w, the planar max density");
        assert_eq!([float_at(&block, at + 7 * 16), float_at(&block, at + 7 * 16 + 8)], [0.0, 1.0], "Reach's off, Halo 2's on");
        let plain = particle_block_with_fog(&look, &[[0.0; 4]; 10], (0.0, None), false, &view, None, None);
        assert!((at..at + 8 * 16).step_by(4).all(|offset| float_at(&plain, offset) == 0.0), "control: no fog, nothing");
        let reach = ReachParticleFog { lut: [[9.0; 4]; 4], light: [[0.0; 4]; 3], exposure: 1.0 };
        let mut fogging = SpriteShader::plain(Gen3Blend::AlphaBlend);
        fogging.reach_fog = true;
        let both = particle_block_with_fog(&fogging, &[[0.0; 4]; 10], (0.0, None), false, &view, Some(reach), Some(h2));
        assert_eq!([float_at(&both, at), float_at(&both, at + 7 * 16), float_at(&both, at + 7 * 16 + 8)], [9.0, 1.0, 0.0], "control: Reach's wins");
    }

    /// `particle.vertex_shader`'s fog on ascension's shape (plane z = 0,
    /// opaque depth 10, opaque distance 0 so the distance coordinate is
    /// past 1 everywhere ahead): above the plane, a point 5 below lets
    /// through 1 − (1 − ¼)² and a point above all of it (control); an eye in
    /// the fog (c15.x = 1) lets nothing through at any depth.
    #[test]
    fn h2_particle_fog_follows_the_vertex_shader() {
        let forward = [0.0, 0.0, -1.0];
        let rows = |eye: f32| H2ParticleFog {
            rows: [
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, -0.1, 0.0],
                [forward[0] * 1e4, forward[1] * 1e4, forward[2] * 1e4, -20.0 * forward[2] * 1e4],
                [eye, 0.0, 0.0, 1.0],
            ],
        };
        let above = rows(0.0);
        assert!((above.transmission([0.0, 0.0, -5.0]) - (1.0 - 0.5625)).abs() < 1e-5, "{}", above.transmission([0.0, 0.0, -5.0]));
        assert_eq!(above.transmission([0.0, 0.0, 1.0]), 1.0, "control: above the plane");
        assert_eq!(above.transmission([0.0, 0.0, -10.0]), 0.0, "at the opaque depth");
        assert_eq!(rows(1.0).transmission([0.0, 0.0, -0.5]), 0.0, "an eye in the fog");
        // No density: everything through.
        let clear = H2ParticleFog { rows: [above.rows[0], above.rows[1], above.rows[2], [0.0; 4]] };
        assert_eq!(clear.transmission([0.0, 0.0, -5.0]), 1.0);
    }

    /// `screen_constants` is the extern's: one over each side, and the
    /// pixels a unit spans a unit ahead, `height / (2 tan(fov_y / 2))`;
    /// a wider field of view spans fewer (the control).
    #[test]
    fn screen_constants_follow_the_extern() {
        let camera = |fov_y: f32| FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y, speed: 1.0 }.view([640, 360]);
        let [w, h, k] = screen_constants(&camera(1.0));
        assert_eq!((w, h), (1.0 / 640.0, 1.0 / 360.0));
        let expected = 360.0 / (2.0 * 0.5f32.tan());
        assert!((k - expected).abs() < 1e-3 * expected, "{k} for {expected}");
        let [_, _, wider] = screen_constants(&camera(1.4));
        assert!(wider < k * 0.8, "a wider view spans fewer pixels a unit ({wider} vs {k})");
    }

    /// The object view (`View::of_orbit`) spans what the GL
    /// preview's own projection (`clip_position`) spans: a unit up, one
    /// unit ahead of its eye, is `height / 2 · clip_scale.y / perspective`
    /// pixels, centred or offset (a snapshot tile), at any zoom; and a
    /// distortion's block carries it. Control: `projection[1][1]`, the
    /// standard projection's `1 / tan(fov_y / 2)`, is the clip offset's
    /// share in this matrix, 0 for a centred view, which zeroed every
    /// distortion in the object frame (F6-DIST: the man cannon's shimmer
    /// changed no pixel).
    #[test]
    fn screen_constants_hold_for_the_object_view() {
        use crate::app::model_preview::common::camera::{ModelGpuCamera, clip_position, eye_position, unrotate_view_vector};
        const SIZE: [u32; 2] = [800, 600];
        let fit = 300.0;
        for (clip_offset, scale) in [([0.0, 0.0], 1.0), ([0.0, 0.0], 3.5), ([0.1, -0.05], 1.7)] {
            let camera = ModelGpuCamera {
                center: [1.0, -2.0, 0.5],
                scale,
                yaw: 0.6,
                pitch: 0.25,
                clip_scale: [2.0 * fit / SIZE[0] as f32, 2.0 * fit / SIZE[1] as f32],
                clip_offset,
                depth_scale: 0.02,
                depth_map: [0.9, -0.1],
                perspective: 0.08,
            };
            let view = View::of_orbit(&camera, SIZE);
            // The GL preview's own measure, through its own projection.
            let eye = eye_position(&camera);
            let forward = unrotate_view_vector(camera.yaw, camera.pitch, [0.0, 1.0, 0.0]);
            let up = unrotate_view_vector(camera.yaw, camera.pitch, [0.0, 0.0, 1.0]);
            let ahead: [f32; 3] = std::array::from_fn(|k| eye[k] + forward[k]);
            let above: [f32; 3] = std::array::from_fn(|k| ahead[k] + up[k]);
            let (low, high) = (clip_position(&camera, ahead), clip_position(&camera, above));
            let gl = SIZE[1] as f32 * 0.5 * (high[1] / high[3] - low[1] / low[3]).abs();
            let analytic = SIZE[1] as f32 * 0.5 * camera.clip_scale[1] / camera.perspective;
            assert!((gl - analytic).abs() < 1e-3 * analytic, "the GL measure {gl} is the analytic {analytic}");
            let [w, h, pixels] = screen_constants(&view);
            assert_eq!((w, h), (1.0 / SIZE[0] as f32, 1.0 / SIZE[1] as f32));
            assert!((pixels - gl).abs() < 1e-3 * gl, "{clip_offset:?} at {scale}: {pixels} px a unit, the GL's {gl}");
            let mut bends = SpriteShader::plain(Gen3Blend::Additive);
            bends.distortion = Some(2.0);
            let block = particle_block(&bends, &[[0.0; 4]; 10], 0.0, true, &view);
            let carried = f32::from_le_bytes(block[12 * 16 + 12..12 * 16 + 16].try_into().expect("four bytes"));
            assert_eq!(carried, pixels, "the distortion reads it");
            // The control: the standard projection's reading of this matrix.
            let standard = SIZE[1] as f32 * view.projection[1][1].abs() * 0.5;
            assert!((standard - gl).abs() > 0.5 * gl, "{clip_offset:?}: projection[1][1] gives {standard}, not the GL's {gl}");
            if clip_offset == [0.0, 0.0] {
                assert_eq!(standard, 0.0, "a centred object view's projection[1][1] is nothing");
            }
        }
    }

    /// A distortion's push in the object view as our program computes it
    /// (`compute_normalized_distortion`: the sides' view-space right and up
    /// components mixed with the push, times `screen_constants.z` over the
    /// depth, then made frame widths and heights) and as the GL preview's
    /// now does (`screen_lean` times the frame's size, mixed, then over the
    /// size) agree, signs included, at places off the view's centre and for
    /// sides turned in the screen (F7-DIST). Control: the GL's mix before
    /// F7-DIST (the half-screen leans themselves) scales a turned side's
    /// cross terms by the frame's aspect and disagrees; an unturned side
    /// has none, and agrees with it.
    #[test]
    fn the_distortion_push_is_the_games_on_both_sides_in_the_object_view() {
        use crate::app::model_preview::common::camera::{ModelGpuCamera, clip_position};
        use blam_sim::effects::particles::screen_lean;
        const SIZE: [u32; 2] = [1000, 760];
        let fit = 300.0;
        let camera = ModelGpuCamera {
            center: [1.0, -2.0, 0.5],
            scale: 1.7,
            yaw: 0.6,
            pitch: 0.25,
            clip_scale: [2.0 * fit / SIZE[0] as f32, 2.0 * fit / SIZE[1] as f32],
            clip_offset: [0.0, 0.0],
            depth_scale: 0.02,
            depth_map: [0.9, -0.1],
            perspective: 0.08,
        };
        let view = View::of_orbit(&camera, SIZE);
        let frame = blam_sim::render::render_view::view_frame_of(&view);
        let [inverse_width, inverse_height, pixels] = screen_constants(&view);
        let size = [SIZE[0] as f32, SIZE[1] as f32];
        let dot3 = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let push = [0.6f32, -0.35];
        let mut turned_disagreed = 0;
        for (shift, turn) in [([0.0f32, 0.0f32], 0.0f32), ([0.3, -0.2], 0.7), ([-0.4, 0.25], -2.4)] {
            // In the screen's plane through the centre, off it.
            let place: [f32; 3] = std::array::from_fn(|k| camera.center[k] + frame.right[k] * shift[0] + frame.up[k] * shift[1]);
            let (sin, cos) = turn.sin_cos();
            let side_u: [f32; 3] = std::array::from_fn(|k| 0.05 * (cos * frame.right[k] + sin * frame.up[k]));
            let side_v: [f32; 3] = std::array::from_fn(|k| 0.08 * (cos * frame.up[k] - sin * frame.right[k]));
            // Ours: the WGSL's arithmetic.
            let depth = dot3(frame.forward, std::array::from_fn(|k| place[k] - frame.eye[k]));
            let lean = [dot3(frame.right, side_u), dot3(frame.up, side_u), dot3(frame.right, side_v), dot3(frame.up, side_v)];
            let displacement = push.map(|component| component * pixels);
            let ours = [
                (lean[0] * displacement[0] + lean[1] * displacement[1]) / depth * inverse_width,
                (lean[2] * displacement[0] + lean[3] * displacement[1]) / depth * inverse_height,
            ];
            // The GL preview's: `particle_floats`, then `particle.frag`.
            let [a, b, _, d] = clip_position(&camera, place);
            let gl_lean = |side: [f32; 3]| screen_lean([a, b, d], clip_position(&camera, std::array::from_fn(|k| place[k] + side[k])));
            let (u, v) = (gl_lean(side_u), gl_lean(side_v));
            let (tangent, binormal) = ([u[0] * size[0], u[1] * size[1]], [v[0] * size[0], v[1] * size[1]]);
            let gl = [(tangent[0] * push[0] + tangent[1] * push[1]) / size[0], (binormal[0] * push[0] + binormal[1] * push[1]) / size[1]];
            for axis in 0..2 {
                assert!(ours[axis].abs() > 1e-4, "{turn}: a push to measure on axis {axis}: {ours:?}");
                assert!((ours[axis] - gl[axis]).abs() <= 1e-3 * ours[axis].abs(), "{turn} at {shift:?}, axis {axis}: ours {ours:?}, the GL's {gl:?}");
            }
            // The control: the old mix.
            let old = [u[0] * push[0] + u[1] * push[1], v[0] * push[0] + v[1] * push[1]];
            let off = (0..2).map(|axis| (old[axis] - ours[axis]).abs() / ours[axis].abs()).fold(0.0f32, f32::max);
            if turn == 0.0 {
                assert!(off < 1e-3, "an unturned side has no cross terms: {old:?} against {ours:?}");
            } else {
                assert!(off > 0.05, "{turn}: the old mix should miss by the aspect: {old:?} against {ours:?}");
                turned_disagreed += 1;
            }
        }
        assert_eq!(turned_disagreed, 2);
    }

    /// `view_depth` gives back how far a point lies along the view from the
    /// depth it writes, under both conventions; read under the other
    /// convention it does not.
    #[test]
    fn view_depth_inverts_the_depth_each_convention_writes() {
        let direct = FlyingCamera { position: RealPoint3d { x: 10.0, y: -4.0, z: 2.0 }, yaw: 0.7, pitch: 0.1, fov_y: 1.0, speed: 1.0 }.view([800, 600]);
        // A GL-form view: the same matrix with an OpenGL-style z row
        // (near 0.1, far 500, reversed) and the fix-up.
        let mut gl = direct;
        gl.depth = DepthConvention::GlFixup;
        let (near, far) = (0.1f32, 500.0f32);
        gl.projection[2][2] = (far + near) / (far - near);
        gl.projection[3][2] = 2.0 * far * near / (far - near);
        for view in [direct, gl] {
            let terms = depth_terms(&view);
            for distance in [0.5f32, 3.0, 40.0, 250.0] {
                let p: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * distance + if k == 2 { 0.3 } else { 0.0 });
                let clip = view.clip(p);
                let ndc = clip[2] / clip[3];
                let window = match view.depth {
                    DepthConvention::Direct => ndc,
                    DepthConvention::GlFixup => (ndc + 1.0) * 0.5,
                };
                let back = view_depth(terms, view.depth, window);
                let along = view.depth_of(p);
                // The GL form loses precision with the square of the
                // distance (f32 depth at near 0.1: 0.28 wu at 250 wu);
                // the direct form keeps it.
                let tolerance = match view.depth {
                    DepthConvention::Direct => 1e-3 * along.max(1.0),
                    DepthConvention::GlFixup => 1e-3 * along.max(1.0) + 1e-5 * along * along,
                };
                assert!((back - along).abs() <= tolerance, "{:?} at {distance}: {back} for {along}", view.depth);
                let other = match view.depth {
                    DepthConvention::Direct => DepthConvention::GlFixup,
                    DepthConvention::GlFixup => DepthConvention::Direct,
                };
                let wrong = view_depth(terms, other, window);
                assert!((wrong - along).abs() > 1e-2, "{:?} read as {other:?} agrees at {distance}", view.depth);
            }
        }
    }
}
