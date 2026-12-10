//! Reach's patchy fog on the wgpu renderer (explicit shader 56,
//! `shaders\explicit\patchy_fog`), ported from the Xbox 360 tag build
//! (`haloreach_tag_debug.xex`, symbolled) with Ares' Halo 3
//! `render/render_patchy_fog.cpp` as the map of its structure.
//!
//! - **When** (`c_patchy_fog::render_patchy_fog` X `0x8277BFD8`): the
//!   game-state fog flag (on in a preview), the view's default atmosphere
//!   with patchy fog (`s_atmosphere_parameters::patchy_fog_active` X
//!   `0x8277C690`: sheet density > 0), the `atmosphere globals`' fog bitmap
//!   set, density > 0.001, and `evaluate_shader_constants` agreeing (the
//!   eye's height attenuation at least 1e-4).
//! - **What it reads** (`render_patchy_fog`'s `s_patchy_fog_parameters`, X
//!   stack `+0x340`): 8 sheets; `1 / texture repeat rate`, the distance
//!   between sheets and the depth fade factor from the `atmosphere_globals`;
//!   the view atmosphere's sheet density, `Color tint`, `Color tint inner`
//!   (each × `Intensity`: `s_patchy_fog_parameters::postprocess` X
//!   `0x8279F498`), the half and full intensity heights (each + the
//!   reference plane height) and the wind.
//! - **The constants** (`c_patchy_fog::evaluate_shader_constants` X
//!   `0x8277A920`, laid out as PS c32–c51, c80–c101 in
//!   `patchy_fog_registers.fx`): the sheets start at the first multiple of
//!   the spacing past the near plane; each sheet's noise transform is its
//!   sheet offset (`get_patchy_fog_sheet_offset` X `0x8277A848`: `77·i mod
//!   100`, a 10 × 10 grid) plus its lateral and vertical drift, scaled by
//!   `repeat / 2π · half fov · distance / spacing`; the height fade is
//!   `(1 + k·(z − full))²` with `k = −0.5^¼ / (half − full)`; the depth fade
//!   per sheet `saturate((d − sheet) · depth fade factor)`; the first sheet
//!   fades in by `(sheet₀ − near) / spacing`, the last out by the rest.
//! - **Two passes** (`render_patchy_fog`): the prepass (`albedo`, blend
//!   opaque, every channel) writes eight sheets' noise into two surfaces
//!   (87 and 88); the apply (`default`, blend mode 10 = `inv_alpha_blend`
//!   in Reach's blend-mode name table at X `0x851B61C8`, RGB written) reads
//!   them with the depth buffer onto the accumulation: `inv = exp2(−density ·
//!   Σ fade · noise²)`, `colour = lerp(tint inner, tint, inv) · g_exposure.r`,
//!   so the picture becomes `colour · (1 − inv) + picture · inv`.
//!
//! Here, both passes are WGSL ports of the kit's `patchy_fog.hlsl` (the
//! surfaces full size, Rgba16Float `[inferred: 87 and 88's size and format
//! not read]`); the scene point comes from the depth through the view's
//! inverse instead of `k_ps_inverse_z_transform` (the same view-space
//! depth). Deviations: a still picture has no camera history, so the drift
//! (`get_relative_movement`, the wind times `ms_dt`, the roll) is zero and
//! the sheets are where a camera at rest leaves them (the closest fog
//! distance 0, as the constructor sets it); the fog draws as one element
//! before the sorted transparents rather than at the globals' transparent
//! sort distance among them (`queue_patchy_fog` X `0x8272EF38`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_reach::{PatchyFog, ReachAtmosphere};
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::math::RealPoint3d;

use super::level_frame::ReachSlot;
use super::shadows::{DRAW_HEADER_WGSL, WORLD_AT_WGSL, block, mat4_floats, wgsl_stage};
use crate::app::model_preview::gen3::pipeline::stops_exposure;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{MAT4_IDENTITY, Mat4};
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use crate::app::model_preview::next::games::halo3::shadows::invert4;
use crate::app::model_preview::next::gpu::{BlendKey, CompareKey, CullKey, Filter, PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshEntry, MeshId, PassRef, PickId, Scene, VertexKind, VisibleSet,
};
use crate::app::model_preview::next::stages::{DrawOrder, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetRef, TargetSet};
use crate::core::shader_interface::TextureKind as InterfaceTextureKind;
use crate::core::source::TagSource;

/// The prepass's entry (`albedo`).
pub const PATCHY_PREPASS: EntryName = EntryName("reach_patchy_fog_prepass");
/// The apply's entry (`default`).
pub const PATCHY_APPLY: EntryName = EntryName("reach_patchy_fog");
/// Sheets drawn (`render_patchy_fog` sets 8; the 4-sheet form is a debug
/// switch).
pub const SHEETS: usize = 8;
/// `k_fog_sheet_offset_steps` (X `0x8200A550`).
pub const SHEET_OFFSET_STEPS: u32 = 10;
/// `k_fog_sheet_types` (X `0x8200A554`).
pub const SHEET_TYPES: u32 = 100;
/// `render_patchy_fog`'s density floor.
pub const DENSITY_FLOOR: f32 = 0.001;
/// `evaluate_shader_constants`' attenuation floor.
pub const ATTENUATION_FLOOR: f32 = 0.000_1;
/// The pick kind of the fog's triangle: Halo 3's patchy fog kind
/// (`pick_kind::PATCHY_FOG`, 6). A kind is four bits (`PickId::new` takes
/// 1..=15): the old 16 kept only its low bits and decoded as nothing. Free
/// in a Reach scene (1 instance, 2 object, 3 water, 4 decal, 7 planar fog,
/// 10 flares, 11 shadow prisms, 12 `stli` lights, 13 sky, 14 screen fog,
/// 15 decorators and the SSAO quad).
const PATCHY_PICK_KIND: u8 = crate::app::model_preview::next::games::halo3::transparents::pick_kind::PATCHY_FOG;
const _: () = assert!(PATCHY_PICK_KIND != 0 && PATCHY_PICK_KIND < 16);

/// The `atmosphere_globals` fields patchy fog reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchyGlobals {
    /// `Fog Bitmap` (the noise).
    pub fog_bitmap: Option<String>,
    pub texture_repeat_rate: f32,
    pub distance_between_sheets: f32,
    pub depth_fade_factor: f32,
}

/// The scenario's `atmosphere globals` as patchy fog reads them; `None` with
/// no tag or one that does not read (the warning says which).
pub fn patchy_globals_load(p: &mut dyn TagProvider, globals: Option<&TagRef>, warnings: &mut Vec<String>) -> Option<PatchyGlobals> {
    let reference = globals?;
    let tag = match p.read_tag(&reference.group, &reference.path) {
        Ok(tag) => tag,
        Err(e) => {
            warnings.push(format!("{} {}: {e}", reference.group, reference.path));
            return None;
        }
    };
    let root = tag.root();
    let bitmap = root.read_tag_ref_path("Fog Bitmap").filter(|s| !s.is_empty()).map(|s| s.strip_suffix(".bitmap").map_or_else(|| s.clone(), str::to_owned));
    Some(PatchyGlobals {
        fog_bitmap: bitmap,
        texture_repeat_rate: root.read_real("Texture repeat rate").unwrap_or(0.0),
        distance_between_sheets: root.read_real("Distance between sheets").unwrap_or(0.0),
        depth_fade_factor: root.read_real("Depth fade factor").unwrap_or(0.0),
    })
}

/// `s_patchy_fog_parameters` as `render_patchy_fog` hands it to
/// `evaluate_shader_constants`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PatchyInputs {
    /// The texture repeat rate (`evaluate` reads `1 / (1 / rate)`).
    pub repeat: f32,
    pub spacing: f32,
    pub depth_fade: f32,
    pub density: f32,
    /// `Color tint` × intensity (c37).
    pub tint: [f32; 3],
    /// `Color tint inner` × intensity (c38).
    pub tint_inner: [f32; 3],
    /// Half intensity height + the reference plane.
    pub half: f32,
    /// Full intensity height + the reference plane.
    pub full: f32,
    pub wind: [f32; 3],
}

impl PatchyInputs {
    /// From the globals and the view's blended atmosphere.
    pub fn of(globals: &PatchyGlobals, patchy: &PatchyFog) -> Self {
        let k = patchy.intensity;
        Self {
            repeat: globals.texture_repeat_rate,
            spacing: globals.distance_between_sheets,
            depth_fade: globals.depth_fade_factor,
            density: patchy.sheet_density,
            tint: patchy.color_tint.map(|c| c * k),
            tint_inner: patchy.color_tint_inner.map(|c| c * k),
            half: patchy.half_intensity_height + patchy.reference_plane_height,
            full: patchy.full_intensity_height + patchy.reference_plane_height,
            wind: patchy.wind_direction,
        }
    }
}

/// `get_patchy_fog_sheet_offset`: sheet attribute `index`'s noise offset.
pub fn sheet_offset(index: u32) -> [f32; 2] {
    let t = index.wrapping_mul(77) % SHEET_TYPES;
    [(t % SHEET_OFFSET_STEPS) as f32 * 0.1, (t / SHEET_OFFSET_STEPS) as f32 * 0.1]
}

/// Where a camera at rest leaves the sheets: from the constructor's state
/// (distance 0, attribute 0), the first evaluation advances
/// `ceil(near / spacing)` sheets. Returns the distance to the first sheet
/// and the starting attribute index.
pub fn sheets_at_rest(near: f32, spacing: f32) -> (f32, u32) {
    if spacing <= 0.0 || near <= 0.0 {
        return (0.0, 0);
    }
    let advance = (near / spacing).ceil();
    (spacing * advance, ((advance + 0.000_001) as i64).rem_euclid(i64::from(SHEET_TYPES)) as u32)
}

/// The view's camera as `evaluate_shader_constants` reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatchyCamera {
    pub eye: [f32; 3],
    /// The near plane's distance.
    pub near: f32,
    /// `1 / projection._11`, `1 / projection._22` (the half fovs' tangents).
    pub tan: [f32; 2],
}

impl PatchyCamera {
    /// `view`'s: its near plane from its projection (reversed infinite:
    /// `projection[3][2]`; a finite GL one `p32 / (p22 − 1)`).
    pub fn of(view: &View) -> Self {
        let p = &view.projection;
        let near = if p[2][2].abs() < 1e-9 { p[3][2] } else { p[3][2] / (p[2][2] - 1.0) };
        let tan = [1.0 / p[0][0].abs().max(1e-6), 1.0 / p[1][1].abs().max(1e-6)];
        Self { eye: view.position, near: near.abs(), tan }
    }
}

/// The pixel shader's constants (the registers the HLSL reads).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PatchyConstants {
    /// c37, c38.
    pub tint: [f32; 4],
    pub tint_inner: [f32; 4],
    /// c39: −density, the sphere warp scale (unread), the half fovs' tangents.
    pub optical_depth_scale: [f32; 4],
    /// c80–c91: per sheet pair its noise offsets and x, y scales.
    pub offsets: [[f32; 4]; 4],
    pub x_scale: [[f32; 4]; 4],
    pub y_scale: [[f32; 4]; 4],
    /// c92–c101.
    pub height_scales: [[f32; 4]; 2],
    pub height_offsets: [[f32; 4]; 2],
    pub depth_scales: [[f32; 4]; 2],
    pub depth_offsets: [[f32; 4]; 2],
    pub sheet_fade: [[f32; 4]; 2],
    /// c42–c43 (unread by the shader; tests).
    pub sheet_depths: [f32; SHEETS],
}

/// `evaluate_shader_constants` for a camera at rest (module doc), or `None`
/// where the game draws nothing (density at or under the floor, no spacing,
/// or the eye's height attenuation under 1e-4).
pub fn patchy_constants(inputs: &PatchyInputs, camera: &PatchyCamera) -> Option<PatchyConstants> {
    if inputs.density <= DENSITY_FLOOR || inputs.spacing <= 0.0 {
        return None;
    }
    let spacing = inputs.spacing;
    let (first, start) = sheets_at_rest(camera.near, spacing);
    // The height attenuation of the eye above the sheets.
    let factor = if inputs.half == inputs.full { 10000.0 } else { std::f32::consts::LN_2 / (inputs.half - inputs.full) };
    let above = (camera.eye[2] - spacing * SHEETS as f32 - inputs.full).max(0.0);
    if (-factor * above).exp() < ATTENUATION_FLOOR {
        return None;
    }
    // The closest fog distance stays 0: the first sheet drawn is 0.
    let fade_z = camera.near.max(0.0);
    let nearest = ((first - fade_z) / spacing).min(1.0);
    let furthest = 1.0 - nearest;
    let mut out = PatchyConstants {
        tint: [inputs.tint[0], inputs.tint[1], inputs.tint[2], 0.0],
        tint_inner: [inputs.tint_inner[0], inputs.tint_inner[1], inputs.tint_inner[2], 1.0],
        optical_depth_scale: [-inputs.density, 0.0, camera.tan[0], camera.tan[1]],
        ..PatchyConstants::default()
    };
    // The roll is 0: the basis (cos, sin, −sin, cos) is the identity.
    let basis = [1.0f32, 0.0, 0.0, 1.0];
    let periodicity = inputs.repeat / std::f32::consts::TAU;
    let half_fov = camera.tan.map(f32::atan);
    let k = if (inputs.half - inputs.full).abs() <= 0.000_1 { 0.0 } else { -0.5f32.sqrt().sqrt() / (inputs.half - inputs.full) };
    let k_offset = 1.0 - k * inputs.full;
    for j in 0..SHEETS {
        let depth = first + j as f32 * spacing;
        out.sheet_depths[j] = depth;
        let scale = depth / spacing;
        let offset = sheet_offset((start + j as u32) % SHEET_TYPES);
        // No drift and a centred projection: the transform is the offset
        // and the half extents.
        let transform = [offset[0], offset[1], periodicity * half_fov[0] * scale, periodicity * half_fov[1] * scale];
        let (pair, lane) = (j / 2, (j & 1) * 2);
        out.offsets[pair][lane] = transform[0];
        out.offsets[pair][lane + 1] = transform[1];
        out.x_scale[pair][lane] = transform[2] * basis[0];
        out.x_scale[pair][lane + 1] = transform[2] * basis[1];
        out.y_scale[pair][lane] = transform[3] * basis[2];
        out.y_scale[pair][lane + 1] = transform[3] * basis[3];
        let (four, lane) = (j / 4, j % 4);
        out.height_scales[four][lane] = k * depth;
        out.height_offsets[four][lane] = k * camera.eye[2] + k_offset;
        out.depth_scales[four][lane] = inputs.depth_fade;
        out.depth_offsets[four][lane] = -depth * inputs.depth_fade;
        out.sheet_fade[four][lane] = match j {
            0 => nearest,
            7 => furthest,
            _ => 1.0,
        };
    }
    Some(out)
}

/// The apply's result over `picture` for one pixel (the CPU reference):
/// `noise` the eight sheets' prepass values, `distance` the scene's view
/// depth, `exposure` `g_exposure.r`.
pub fn patchy_apply(c: &PatchyConstants, noise: [f32; SHEETS], distance: f32, exposure: f32, picture: [f32; 3]) -> [f32; 3] {
    let mut optical = 0.0;
    for (j, n) in noise.iter().enumerate() {
        let (four, lane) = (j / 4, j % 4);
        let fade = (distance * c.depth_scales[four][lane] + c.depth_offsets[four][lane]).clamp(0.0, 1.0);
        optical += fade * n * n;
    }
    let inv = (optical * c.optical_depth_scale[0]).exp2();
    std::array::from_fn(|i| (c.tint_inner[i] + (c.tint[i] - c.tint_inner[i]) * inv) * exposure * (1.0 - inv) + picture[i] * inv)
}

// ---------------------------------------------------------------- GPU

const PATCHY_HEADER_WGSL: &str = r"
    inverse_view_proj: mat4x4<f32>,
    forward: vec4<f32>,
    tint: vec4<f32>,
    tint2: vec4<f32>,
    // -density, warp scale, the half fovs' tangents (k_ps_projective_to_tangent_space).
    optical: vec4<f32>,
    exposure: vec4<f32>,
    offsets: array<vec4<f32>, 4>,
    x_scale: array<vec4<f32>, 4>,
    y_scale: array<vec4<f32>, 4>,
    height_scales: array<vec4<f32>, 2>,
    height_offsets: array<vec4<f32>, 2>,
    depth_scales: array<vec4<f32>, 2>,
    depth_offsets: array<vec4<f32>, 2>,
    sheet_fade: array<vec4<f32>, 2>,
};
@group(0) @binding(0) var<uniform> draw: Draw;

@vertex
fn vs_patchy(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(position.xy, 0.0, 1.0);
}

// The pixel in D3D's window terms: x right, y up, [-1, 1] (`texcoord.zw`).
fn screen_biased(frag: vec2<f32>) -> vec2<f32> {
    let size = max(draw.params.yz, vec2<f32>(1.0));
    return vec2<f32>(frag.x / size.x * 2.0 - 1.0, 1.0 - frag.y / size.y * 2.0);
}
";

const PATCHY_PREPASS_WGSL: &str = r"
@group(1) @binding(0) var noise: texture_2d<f32>;
@group(1) @binding(1) var noise_sampler: sampler;

// `calc_warp_offset`.
fn warp_offset(t: vec2<f32>) -> vec2<f32> {
    let tangent = max(draw.optical.zw, vec2<f32>(1.0e-6));
    let delta = t * tangent;
    let d2 = dot(delta, delta);
    let d4 = d2 * d2;
    let offset = d2 * -0.185 + d4 * -0.023;
    return (delta * offset) / tangent;
}

fn sheet_noise(pair: u32, s: vec2<f32>) -> vec2<f32> {
    let uvs = draw.offsets[pair] + draw.x_scale[pair] * s.x + draw.y_scale[pair] * s.y;
    return vec2<f32>(textureSample(noise, noise_sampler, uvs.xy).x, textureSample(noise, noise_sampler, uvs.zw).x);
}

struct Prepass {
    @location(0) color0: vec4<f32>,
    @location(1) color1: vec4<f32>,
};

// `albedo_ps`: eight sheets' noise, faded by height and by sheet.
@fragment
fn fs_patchy_prepass(@builtin(position) frag: vec4<f32>) -> Prepass {
    let t = screen_biased(frag.xy);
    let s = t + warp_offset(t);
    // `world_space`: the pixel's ray at unit view depth, from the eye.
    let p = world_at(frag.xy, 0.5);
    let ray = p - draw.eye.xyz;
    let world_space = ray / max(dot(ray, draw.forward.xyz), 1.0e-6);
    var n0 = vec4<f32>(sheet_noise(0u, s), sheet_noise(1u, s));
    var n1 = vec4<f32>(sheet_noise(2u, s), sheet_noise(3u, s));
    let h0 = clamp(draw.height_scales[0] * world_space.z + draw.height_offsets[0], vec4<f32>(0.0), vec4<f32>(1.0));
    let h1 = clamp(draw.height_scales[1] * world_space.z + draw.height_offsets[1], vec4<f32>(0.0), vec4<f32>(1.0));
    n0 = n0 * h0 * h0 * draw.sheet_fade[0];
    n1 = n1 * h1 * h1 * draw.sheet_fade[1];
    var out: Prepass;
    out.color0 = n0;
    out.color1 = n1;
    return out;
}
";

const PATCHY_APPLY_WGSL: &str = r"
@group(1) @binding(0) var scene_depth: texture_2d<f32>;
@group(1) @binding(2) var buffer0: texture_2d<f32>;
@group(1) @binding(4) var buffer1: texture_2d<f32>;

// The scene's view depth at the pixel (the sky, at infinity, far).
fn view_distance(frag: vec2<f32>, d: f32) -> f32 {
    let ndc = vec2<f32>(frag.x / draw.params.y * 2.0 - 1.0, frag.y / draw.params.z * 2.0 - 1.0);
    var z = d;
    if (draw.params.x > 0.5) {
        z = d * 2.0 - 1.0;
    }
    let h = draw.inverse_view_proj * vec4<f32>(ndc, z, 1.0);
    if (abs(h.w) < 1.0e-12) {
        return 1.0e9;
    }
    return dot(h.xyz / h.w - draw.eye.xyz, draw.forward.xyz);
}

// `default_ps`.
@fragment
fn fs_patchy_apply(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(frag.xy);
    let distance = view_distance(frag.xy, textureLoad(scene_depth, p, 0).r);
    let f0 = clamp(vec4<f32>(distance) * draw.depth_scales[0] + draw.depth_offsets[0], vec4<f32>(0.0), vec4<f32>(1.0));
    let f1 = clamp(vec4<f32>(distance) * draw.depth_scales[1] + draw.depth_offsets[1], vec4<f32>(0.0), vec4<f32>(1.0));
    var n0 = textureLoad(buffer0, p, 0);
    var n1 = textureLoad(buffer1, p, 0);
    n0 = n0 * n0;
    n1 = n1 * n1;
    let optical_depth = dot(f0, n0) + dot(f1, n1);
    let inv = exp2(optical_depth * draw.optical.x);
    return vec4<f32>(mix(draw.tint2.rgb, draw.tint.rgb, inv) * draw.exposure.x, inv);
}
";

/// The WGSL of the prepass (`fs_patchy_prepass`) or the apply
/// (`fs_patchy_apply`), both with `vs_patchy`.
pub fn patchy_source(prepass: bool) -> String {
    let body = if prepass { PATCHY_PREPASS_WGSL } else { PATCHY_APPLY_WGSL };
    format!("struct Draw {{\n{DRAW_HEADER_WGSL}{PATCHY_HEADER_WGSL}{WORLD_AT_WGSL}{body}")
}

/// The prepass's state: opaque, both surfaces' every channel, no depth.
pub fn prepass_state() -> PassState {
    PassState {
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4],
        ..PassState::default()
    }
}

/// The apply's state: `inv_alpha_blend` (`src · (1 − a) + dst · a`), RGB.
pub fn apply_state() -> PassState {
    let blend = wgpu::BlendState {
        color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusSrcAlpha, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusSrcAlpha, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
    };
    PassState { blend: [BlendKey::new(Some(blend)); 4], write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4], ..prepass_state() }
}

/// The two noise surfaces (87 and 88), appended to the frame by the level
/// where its [`PatchyTargets`] point.
pub fn patchy_target_descs() -> Vec<TargetDesc> {
    vec![
        TargetDesc { name: "reach patchy buffer0", format: wgpu::TextureFormat::Rgba16Float, size: None },
        TargetDesc { name: "reach patchy buffer1", format: wgpu::TextureFormat::Rgba16Float, size: None },
    ]
}

/// Where the passes read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchyTargets {
    pub buffers: [TargetRef; 2],
    pub depth: TargetRef,
    pub color: TargetRef,
}

/// What every draw of the level's patchy fog reads beyond the view.
pub struct PatchyState {
    pub globals: PatchyGlobals,
    pub atmosphere: ReachAtmosphere,
    /// The view's camera cluster's stored atmosphere index.
    cluster_atmosphere: Mutex<Option<i16>>,
    /// The view's exposure in stops (`f32` bits).
    stops: AtomicU32,
}

impl PatchyState {
    /// The view atmosphere's patchy fields at `eye` (`sample_atmosphere`),
    /// zero where the level fogs nothing.
    pub fn patchy_at(&self, eye: [f32; 3]) -> PatchyFog {
        let cluster = *self.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner);
        let [x, y, z] = eye;
        self.atmosphere.sample(cluster, RealPoint3d { x, y, z }).map(|(_, parameters, _)| parameters.patchy).unwrap_or_default()
    }

    /// `view`'s constants, or `None` where the game draws no patchy fog.
    pub fn constants(&self, view: &View) -> Option<PatchyConstants> {
        self.globals.fog_bitmap.as_ref()?;
        let inputs = PatchyInputs::of(&self.globals, &self.patchy_at(view.position));
        patchy_constants(&inputs, &PatchyCamera::of(view))
    }
}

/// The fog's material: both passes over one full-screen triangle.
pub struct PatchyMaterial {
    state: Arc<PatchyState>,
    targets: PatchyTargets,
    noise: MaterialTexture,
    layout: VertexLayoutId,
    /// Each pass's stages come from its own module.
    vertex: ShaderStage,
    prepass: ShaderStage,
    apply_vertex: ShaderStage,
    apply: ShaderStage,
}

impl PatchyMaterial {
    /// The block after the header for `view`.
    pub fn values(&self, view: &View) -> Vec<f32> {
        let c = self.state.constants(view).unwrap_or_default();
        let inverse: Mat4 = invert4(&view.view_projection()).unwrap_or(MAT4_IDENTITY);
        let mut values: Vec<f32> = mat4_floats(&inverse).collect();
        let f = view.forward;
        values.extend([f[0], f[1], f[2], 0.0]);
        values.extend(c.tint);
        values.extend(c.tint_inner);
        values.extend(c.optical_depth_scale);
        values.extend(stops_exposure(f32::from_bits(self.state.stops.load(Ordering::Relaxed))));
        for rows in [&c.offsets[..], &c.x_scale[..], &c.y_scale[..], &c.height_scales[..], &c.height_offsets[..], &c.depth_scales[..], &c.depth_offsets[..], &c.sheet_fade[..]] {
            values.extend(rows.iter().flatten());
        }
        values
    }
}

impl MaterialPasses for PatchyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        if entry == PATCHY_PREPASS {
            Some(PassRef { vertex: self.vertex.id(), fragment: Some(self.prepass.id()), layout: self.layout, interface: None, state: prepass_state() })
        } else if entry == PATCHY_APPLY {
            Some(PassRef { vertex: self.apply_vertex.id(), fragment: Some(self.apply.id()), layout: self.layout, interface: None, state: apply_state() })
        } else {
            None
        }
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.prepass, &self.apply_vertex, &self.apply].into_iter().find(|s| s.id() == id).cloned()
    }

    /// The prepass: the noise (wrap, bilinear: sampler 0's state). The
    /// apply: the depth and both surfaces, point read.
    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let point = SamplerState::point_clamp();
        if entry == PATCHY_PREPASS {
            vec![self.noise.clone()]
        } else if entry == PATCHY_APPLY {
            vec![
                MaterialTexture::frame(self.targets.depth, point),
                MaterialTexture::frame(self.targets.buffers[0], point),
                MaterialTexture::frame(self.targets.buffers[1], point),
            ]
        } else {
            Vec::new()
        }
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        block(&self.values(draw.view))
    }
}

/// The level's patchy fog: its triangle in the scene and each view's
/// stages.
pub struct ReachPatchyFog {
    pub state: Arc<PatchyState>,
    pub targets: PatchyTargets,
    /// The fog's scene instance.
    pub instance: u32,
}

impl ReachPatchyFog {
    /// The fog in `scene` (one material and triangle, tagged as the SSAO's
    /// full-screen passes, drawn only by its own stages), reading `globals`
    /// and `atmosphere` per view; `None` where the globals name no fog
    /// bitmap or no atmosphere setting has patchy fog.
    pub fn build(scene: &mut Scene, source: &TagSource, globals: PatchyGlobals, atmosphere: ReachAtmosphere, cluster_atmosphere: Option<i16>, stops: f32, targets: PatchyTargets) -> Result<Self, String> {
        let bitmap = globals.fog_bitmap.clone().ok_or("the atmosphere globals name no fog bitmap")?;
        if !atmosphere.settings.iter().any(|(_, d)| d.patchy.sheet_density > 0.0) {
            return Err("no atmosphere setting has patchy fog".to_owned());
        }
        let noise = BitmapSource { source: source.clone(), path: bitmap, image: 0, kind: InterfaceTextureKind::D2 }.texture(SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() });
        let state = Arc::new(PatchyState { globals, atmosphere, cluster_atmosphere: Mutex::new(cluster_atmosphere), stops: AtomicU32::new(stops.to_bits()) });
        let prepass: Arc<str> = Arc::from(patchy_source(true));
        let apply: Arc<str> = Arc::from(patchy_source(false));
        let mesh = super::lights::screen_triangle(MaterialId(scene.materials.len() as u32));
        scene.materials.push(MaterialEntry {
            passes: Arc::new(PatchyMaterial {
                state: Arc::clone(&state),
                targets,
                noise,
                layout: mesh.layout.id(),
                vertex: wgsl_stage("reach patchy fog", &prepass, "vs_patchy"),
                prepass: wgsl_stage("reach patchy fog prepass", &prepass, "fs_patchy_prepass"),
                apply_vertex: wgsl_stage("reach patchy fog apply", &apply, "vs_patchy"),
                apply: wgsl_stage("reach patchy fog apply", &apply, "fs_patchy_apply"),
            }),
        });
        scene.meshes.push(MeshEntry { desc: mesh });
        scene.instances.push(Instance {
            mesh: MeshId((scene.meshes.len() - 1) as u32),
            transform: crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::LIGHT_VOLUME,
            pick: PickId::new(PATCHY_PICK_KIND, 0),
        });
        Ok(Self { state, targets, instance: (scene.instances.len() - 1) as u32 })
    }

    /// The view's camera cluster's stored atmosphere index and exposure.
    pub fn set_view(&self, cluster_atmosphere: Option<i16>, stops: f32) {
        *self.state.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner) = cluster_atmosphere;
        self.state.stops.store(stops.to_bits(), Ordering::Relaxed);
    }

    /// `view`'s two stages before the sorted transparents (module doc), or
    /// none where the game draws no patchy fog from it.
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        if self.state.constants(view).is_none() {
            return Vec::new();
        }
        let stage = |name: &'static str, entry: EntryName, color: Vec<TargetRef>| StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color, depth: None, inputs: Vec::new() },
            select: Select { tags: DrawableTags::LIGHT_VOLUME, pass: PassFilter::All },
            entry,
            order: DrawOrder::StateSorted,
            view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: vec![(self.instance, 1.0)], objects: Vec::new() }), viewport: None })),
            ..StageDesc::default()
        };
        vec![
            (ReachSlot::Transparents, stage("reach patchy fog prepass", PATCHY_PREPASS, self.targets.buffers.to_vec())),
            (ReachSlot::Transparents, stage("reach patchy fog", PATCHY_APPLY, vec![self.targets.color])),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> PatchyInputs {
        // m35_level's patchy block with m35's globals (repeat 1, spacing 5,
        // depth fade 0.1).
        let globals = PatchyGlobals { fog_bitmap: Some("b".to_owned()), texture_repeat_rate: 1.0, distance_between_sheets: 5.0, depth_fade_factor: 0.1 };
        let patchy = PatchyFog {
            sheet_density: 0.1,
            color_tint: [0.5; 3],
            color_tint_inner: [0.54; 3],
            intensity: 0.6,
            full_intensity_height: 20.0,
            half_intensity_height: 30.0,
            wind_direction: [-4.0, -2.0, 0.5],
            reference_plane_height: 0.0,
        };
        PatchyInputs::of(&globals, &patchy)
    }

    fn camera(z: f32) -> PatchyCamera {
        PatchyCamera { eye: [0.0, 0.0, z], near: 0.05, tan: [1.0, 0.5625] }
    }

    /// The parameters as `render_patchy_fog` builds them: tints × intensity
    /// (`postprocess`), heights + the reference plane (the control: the tag's
    /// tint alone is another value).
    #[test]
    fn the_inputs_follow_render_patchy_fog() {
        let i = inputs();
        assert!((i.tint[0] - 0.3).abs() < 1e-6 && (i.tint_inner[0] - 0.324).abs() < 1e-6);
        assert_ne!(i.tint[0], 0.5, "control: the tag's tint unscaled");
        let raised = PatchyInputs::of(&PatchyGlobals::default(), &PatchyFog { full_intensity_height: 20.0, half_intensity_height: 30.0, reference_plane_height: 5.0, ..PatchyFog::default() });
        assert_eq!((raised.full, raised.half), (25.0, 35.0));
    }

    /// `get_patchy_fog_sheet_offset`: `77·i mod 100` on a 10 × 10 grid.
    #[test]
    fn sheet_offsets_walk_the_grid() {
        assert_eq!(sheet_offset(0), [0.0, 0.0]);
        let one = sheet_offset(1);
        assert!((one[0] - 0.7).abs() < 1e-6 && (one[1] - 0.7).abs() < 1e-6, "77: column 7, row 7");
        let two = sheet_offset(2);
        assert!((two[0] - 0.4).abs() < 1e-6 && (two[1] - 0.5).abs() < 1e-6, "154 mod 100 = 54");
        assert_eq!(sheets_at_rest(0.05, 5.0), (5.0, 1));
        assert_eq!(sheets_at_rest(12.0, 5.0), (15.0, 3));
    }

    /// The constants of a camera at rest at the fog's full height: the
    /// first sheet past the near plane, fading in; the depth fade crossing
    /// zero at each sheet; the height fade 1 at the full height; the scales
    /// growing with distance. The controls: high above the half height the
    /// game draws nothing; with density 0.001 neither.
    #[test]
    fn the_constants_follow_evaluate_shader_constants() {
        let c = patchy_constants(&inputs(), &camera(20.0)).expect("at the full height the fog draws");
        assert_eq!(c.sheet_depths[0], 5.0);
        assert_eq!(c.sheet_depths[7], 40.0);
        assert!((c.sheet_fade[0][0] - (5.0 - 0.05) / 5.0).abs() < 1e-6);
        assert!((c.sheet_fade[1][3] - 0.05 / 5.0).abs() < 1e-5);
        assert_eq!(c.sheet_fade[0][1], 1.0);
        // Depth fade: 0 at the sheet, 1 a tenth-reciprocal past it.
        let at = |d: f32, j: usize| (d * c.depth_scales[j / 4][j % 4] + c.depth_offsets[j / 4][j % 4]).clamp(0.0, 1.0);
        assert_eq!(at(5.0, 0), 0.0);
        assert!((at(15.0, 0) - 1.0).abs() < 1e-6);
        assert_eq!(at(14.0, 2), 0.0, "a sheet behind the scene adds nothing");
        // Height fade at the eye's height (ray z 0): 1 + k (z − full) = 1.
        assert!((c.height_offsets[0][0] - 1.0).abs() < 1e-6);
        assert!(c.height_scales[1][3] < c.height_scales[0][0], "k < 0 grows with the sheet's distance");
        assert!(c.x_scale[3][2] > c.x_scale[0][0], "farther sheets span more of the noise");
        assert_eq!(c.optical_depth_scale[0], -0.1);
        // Controls.
        assert!(patchy_constants(&inputs(), &camera(2000.0)).is_none(), "the eye far above the half height draws nothing");
        assert!(patchy_constants(&PatchyInputs { density: 0.001, ..inputs() }, &camera(20.0)).is_none(), "density at the floor draws nothing");
    }

    /// The apply: no noise leaves the picture; thick noise past every sheet
    /// pulls it toward the inner tint; the control: the same noise in front
    /// of the first sheet (the scene nearer than it) changes nothing.
    #[test]
    fn the_apply_fogs_only_behind_the_sheets() {
        let c = patchy_constants(&inputs(), &camera(20.0)).expect("drawn");
        let picture = [1.0, 0.5, 0.25];
        assert_eq!(patchy_apply(&c, [0.0; SHEETS], 100.0, 1.0, picture), picture);
        let thick = patchy_apply(&c, [1.0; SHEETS], 100.0, 1.0, picture);
        assert!(thick[0] < picture[0] && thick != picture, "{thick:?}");
        assert_eq!(patchy_apply(&c, [1.0; SHEETS], 4.0, 1.0, picture), picture, "control: nearer than every sheet");
    }

    /// Both passes validate, and their states are the game's: the prepass
    /// opaque into both surfaces, the apply `inv_alpha_blend` on RGB (the
    /// control: the planar fog's `dst · src.a + src` is another state).
    #[test]
    fn the_patchy_wgsl_validates_and_the_states_follow_the_game() {
        for prepass in [true, false] {
            let source = patchy_source(prepass);
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
        }
        assert_eq!(apply_state().write_mask[0], 7);
        assert_eq!(prepass_state().write_mask[1], 15);
        let planar = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::SrcAlpha, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        assert_ne!(apply_state().blend[0], BlendKey::new(Some(planar)));
    }

    /// The block the material writes is the WGSL's: the header's 96 bytes,
    /// then 36 + 20 + 48 + 40 floats.
    #[test]
    fn the_block_matches_the_wgsl() {
        let floats = 16 + 4 * 5 + 16 * 3 + 8 * 5;
        let state = Arc::new(PatchyState {
            globals: PatchyGlobals { fog_bitmap: Some("b".to_owned()), texture_repeat_rate: 1.0, distance_between_sheets: 5.0, depth_fade_factor: 0.1 },
            atmosphere: ReachAtmosphere::default(),
            cluster_atmosphere: Mutex::new(None),
            stops: AtomicU32::new(0.0f32.to_bits()),
        });
        let source: Arc<str> = Arc::from(patchy_source(true));
        let mesh = super::super::lights::screen_triangle(MaterialId(0));
        let material = PatchyMaterial {
            state,
            targets: PatchyTargets { buffers: [TargetRef::Frame(20), TargetRef::Frame(21)], depth: TargetRef::Depth, color: TargetRef::Hdr },
            noise: crate::app::model_preview::next::games::halo3::level_frame::constant_texture(InterfaceTextureKind::D2, [255; 4]),
            layout: mesh.layout.id(),
            vertex: wgsl_stage("t", &source, "vs_patchy"),
            prepass: wgsl_stage("t", &source, "fs_patchy_prepass"),
            apply_vertex: wgsl_stage("t", &source, "vs_patchy"),
            apply: wgsl_stage("t", &source, "fs_patchy_apply"),
        };
        let view = View { size: [640, 360], ..View::default() };
        assert_eq!(material.values(&view).len(), floats);
        // No atmosphere: the constants are zero, no stage is made.
        assert_eq!(material.state.constants(&view), None);
        assert_eq!(material.textures(PATCHY_APPLY).len(), 3);
        assert_eq!(material.textures(PATCHY_PREPASS).len(), 1);
    }
}
