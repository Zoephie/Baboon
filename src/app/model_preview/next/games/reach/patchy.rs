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
//! depth). The fog keeps the game's `c_patchy_fog` state across a view's
//! frames ([`PatchyHistory`]): each frame's turn (damped 0.87 in yaw, 0.94
//! in pitch: Reach's, not Halo 3's whole turn) and movement (forward 1,
//! up 0.85, right 0.7) move each sheet's noise and the first sheet's
//! distance, so the sheets stay in the world as the camera turns; a still
//! shot is the game's first frame from a cleared state (whose turn from a
//! zero basis is a roll of π). Deviations: the off-centre projection term
//! is left out (the views are centred); the wind drifts only by the live
//! view's step (`advance_level`); the fog draws as one element before the
//! sorted transparents rather than at the globals' transparent
//! sort distance among them (`queue_patchy_fog` X `0x8272EF38`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::sky_atm::atmosphere_fog_reach::{PatchyFog, ReachAtmosphere};
use blam_sim::tag_files::{BackendTags, TagRef};
use blam_tags::math::RealPoint3d;

use super::level_frame::{ReachSlot, TRANSPARENT};
use crate::app::model_preview::next::effects::sorted::{SortedEntry, ViewSorted};
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_mesh::PartKind;
use super::shadows::{DRAW_HEADER_WGSL, WORLD_AT_WGSL, block, mat4_floats, wgsl_stage};
use blam_sim::render::render_exposure::stops_exposure;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::{MAT4_IDENTITY, Mat4};
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use crate::app::model_preview::next::games::halo3::shadows::invert4;
use blam_render::rasterizer::BlendKey;
use blam_render::rasterizer::CompareKey;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::rasterizer::VertexLayoutId;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::sub;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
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
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::DrawOrder;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetDesc;
use blam_render::render::TargetRef;
use blam_render::render::TargetSet;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use crate::core::source::TagSource;

/// The prepass's entry (`albedo`).
pub const PATCHY_PREPASS: EntryName = EntryName("reach_patchy_fog_prepass");
/// The apply's entry (`default`).
pub const PATCHY_APPLY: EntryName = EntryName("reach_patchy_fog");

/// The fog's tags: drawn by its prepass stage (its own visible set) and by
/// the sorted transparents ([`super::level_frame::TRANSPARENTS_SELECT`]);
/// patchy fog to the layers menu and the picker.
pub const PATCHY_TAGS: DrawableTags = DrawableTags::LIGHT_VOLUME.union(DrawableTags::PATCHY_FOG);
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
    /// `Transparent sort distance`: `queue_patchy_fog` (X `0x8272EF38`)
    /// queues the fog this far ahead of the render camera.
    pub transparent_sort_distance: f32,
    /// `Transparent sort layer`, 0 (invalid) taken as normal (2), as
    /// `queue_patchy_fog` does.
    pub sort_layer: u8,
}

/// The scenario's `atmosphere globals` as patchy fog reads them; `None` with
/// no tag or one that does not read (the warning says which).
pub fn patchy_globals_load(p: &BackendTags, globals: Option<&TagRef>, warnings: &mut Vec<String>) -> Option<PatchyGlobals> {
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
        transparent_sort_distance: root.read_real("Transparent sort distance").unwrap_or(0.0),
        sort_layer: match root.read_int_any("Transparent sort layer").unwrap_or(0) {
            layer @ 1..=3 => layer as u8,
            _ => 2,
        },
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

/// `evaluate_shader_constants`' damping of the view's turn and movement
/// before they move the sheets (X `0x85212AA8`, `0x85212AA4`, `0x85212AA0`,
/// `0x85212A9C`, `0x85212A98`): the yaw, the pitch, then the forward,
/// upward and rightward movement. Halo 3 has none (Ares'
/// `render_patchy_fog.cpp` takes them whole): Reach's noise follows the
/// world a little less than the camera's turn.
pub const YAW_DAMPING: f32 = 0.87;
pub const PITCH_DAMPING: f32 = 0.94;
pub const FORWARD_DAMPING: f32 = 1.0;
pub const UPWARD_DAMPING: f32 = 0.85;
pub const RIGHTWARD_DAMPING: f32 = 0.7;

/// The view's camera as `evaluate_shader_constants` reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatchyCamera {
    pub eye: [f32; 3],
    /// The camera's unit forward and up, world space.
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// The near plane's distance.
    pub near: f32,
    /// `1 / projection._11`, `1 / projection._22` (the half fovs' tangents).
    pub tan: [f32; 2],
}

impl PatchyCamera {
    /// `view`'s: its near plane from its projection (reversed infinite:
    /// `projection[3][2]`; a finite GL one `p32 / (p22 − 1)`), its up the
    /// view matrix's second row.
    pub fn of(view: &View) -> Self {
        let p = &view.projection;
        let near = if p[2][2].abs() < 1e-9 { p[3][2] } else { p[3][2] / (p[2][2] - 1.0) };
        let tan = [1.0 / p[0][0].abs().max(1e-6), 1.0 / p[1][1].abs().max(1e-6)];
        let v = &view.view;
        let up = normalize([v[0][1], v[1][1], v[2][1]]);
        Self { eye: view.position, forward: view.forward, up, near: near.abs(), tan }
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

/// `c_patchy_fog`'s state (Reach X `0x8277A660` `clear`: the last eye at the
/// origin, the last forward and up zero, everything else zero). The game
/// keeps one per player view and moves it every frame the fog draws; so
/// does a level view here (one per [`ReachPatchyFog`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PatchyHistory {
    pub last_eye: [f32; 3],
    pub last_forward: [f32; 3],
    pub last_up: [f32; 3],
    /// `m_roll` (+0x24).
    pub roll: f32,
    /// `m_closest_fog_z` (+0x28): nothing sets it; 0.
    pub closest_fog_z: f32,
    /// `m_distance_to_first_sheet` (+0x2C).
    pub distance_to_first_sheet: f32,
    /// `m_starting_sheet_attribute_index` (+0x30, signed: a retreat leaves
    /// C's remainder, which can be negative).
    pub starting_sheet: i32,
    /// `m_lateral_offsets`, `m_vertical_offsets` (+0x34, +0x1C4): each
    /// sheet attribute's noise drift.
    pub lateral: [f32; SHEET_TYPES as usize],
    pub vertical: [f32; SHEET_TYPES as usize],
}

impl Default for PatchyHistory {
    fn default() -> Self {
        Self {
            last_eye: [0.0; 3],
            last_forward: [0.0; 3],
            last_up: [0.0; 3],
            roll: 0.0,
            closest_fog_z: 0.0,
            distance_to_first_sheet: 0.0,
            starting_sheet: 0,
            lateral: [0.0; SHEET_TYPES as usize],
            vertical: [0.0; SHEET_TYPES as usize],
        }
    }
}

/// `matrix3x3_rotation_to_quaternion` (Reach X, `matrix_math.cpp`) of the
/// basis rows `m` (forward, left, up): `[i, j, k, w]`, `w` made positive.
fn rotation_to_quaternion(m: [f32; 9]) -> [f32; 4] {
    let mut q = [0.0f32; 4];
    let trace = m[0] + m[4] + m[8];
    if trace <= 0.0 {
        let mut a = usize::from(m[4] > m[0]);
        if m[8] > m[3 * a + a] {
            a = 2;
        }
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        q[a] = 0.5 * (m[3 * a + a] - m[3 * b + b] - m[3 * c + c] + 1.0).max(0.0).sqrt();
        let k = 0.25 / q[a].max(1e-12);
        q[3] = (m[3 * b + c] - m[3 * c + b]) * k;
        q[b] = (m[3 * b + a] + m[3 * a + b]) * k;
        q[c] = (m[3 * c + a] + m[3 * a + c]) * k;
    } else {
        q[3] = 0.5 * (trace + 1.0).sqrt();
        let k = 0.25 / q[3];
        q[0] = (m[5] - m[7]) * k;
        q[1] = (m[6] - m[2]) * k;
        q[2] = (m[1] - m[3]) * k;
    }
    if q[3] < 0.0 {
        q = q.map(|x| -x);
    }
    q
}

/// `quaternion_to_euler_angles` (Reach X `quaternion_to_euler_angles_internal`,
/// tolerance 1e-4): `[yaw, pitch, roll]`, the yaw about up (left
/// positive), the pitch about left, the roll about forward.
fn quaternion_to_euler(q: [f32; 4]) -> [f32; 3] {
    let [i, j, k, w] = q;
    let (ii, jj, kk, ww) = (i * i, j * j, k * k, w * w);
    let s = i * k - j * w;
    let total = ii + jj + kk + ww;
    let pin = (2.0 * s).clamp(-1.0, 1.0);
    let pitch = (pin / if total == 0.0 { 1.0 } else { total }).clamp(-1.0, 1.0).asin();
    if (s.abs() - 0.5).abs() >= 0.000_1 {
        let roll = (2.0 * (j * k + i * w)).atan2(-ii - jj + kk + ww);
        let yaw = (2.0 * (i * j + k * w)).atan2(ii - jj - kk + ww);
        [yaw, pitch, roll]
    } else {
        let sign = if s == 0.0 { 0.0 } else { s.signum() };
        [sign * 2.0 * i.atan2(w), sign * std::f32::consts::FRAC_PI_2, 0.0]
    }
}

/// `c_patchy_fog::get_relative_movement` (X `0x8277A758`): the turn from
/// the last view to `camera` as euler angles in the last view's basis
/// (forward, left, up), the pitch negated, and the eye's movement. From a
/// cleared state (the last basis zero) the turn is the zero matrix's: a
/// roll of π, as the game's first frame has it.
fn relative_movement(history: &PatchyHistory, camera: &PatchyCamera) -> ([f32; 3], [f32; 3]) {
    let last_left = cross(history.last_up, history.last_forward);
    let rel = |v: [f32; 3]| [dot(v, history.last_forward), dot(v, last_left), dot(v, history.last_up)];
    let forward = rel(camera.forward);
    let up = rel(camera.up);
    // `find_euler_angles`: the basis (forward, up × forward, up).
    let left = cross(up, forward);
    let m = [forward[0], forward[1], forward[2], left[0], left[1], left[2], up[0], up[1], up[2]];
    let mut angles = quaternion_to_euler(rotation_to_quaternion(m));
    angles[1] = -angles[1];
    (angles, sub(camera.eye, history.last_eye))
}

/// `c_patchy_fog::evaluate_shader_constants` (X `0x8277A920`) for `camera`,
/// `dt` seconds after the last frame: moves `history` as the game does
/// (the turn and the movement, the wind's drift, the sheets stepping past
/// the near plane), and returns the pixel constants, or `None` where the
/// game draws nothing (density at or under the floor, no spacing, or the
/// eye's height attenuation under 1e-4; the first two leave `history` as it
/// was, as `render_patchy_fog` returns before it evaluates).
pub fn patchy_constants(inputs: &PatchyInputs, camera: &PatchyCamera, history: &mut PatchyHistory, dt: f32) -> Option<PatchyConstants> {
    if inputs.density <= DENSITY_FLOOR || inputs.spacing <= 0.0 {
        return None;
    }
    let spacing = inputs.spacing;
    let near = camera.near;
    let (angles, movement) = relative_movement(history, camera);
    let d_theta = -angles[0] * YAW_DAMPING;
    let d_phi = -angles[1] * PITCH_DAMPING;
    history.roll -= angles[2];
    let half_fov = camera.tan.map(f32::atan);
    // The wind blows the fog the other way to the eye's movement.
    let net: [f32; 3] = std::array::from_fn(|k| inputs.wind[k] * -dt + movement[k]);
    let right = cross(camera.forward, camera.up);
    let forward_motion = dot(net, camera.forward) * FORWARD_DAMPING;
    let upward_motion = dot(net, camera.up) * UPWARD_DAMPING;
    let rightward_motion = dot(net, right) * RIGHTWARD_DAMPING;
    history.distance_to_first_sheet -= forward_motion;
    if history.distance_to_first_sheet < near {
        let advance = ((near - history.distance_to_first_sheet) / spacing).ceil();
        history.distance_to_first_sheet += advance * spacing;
        history.starting_sheet = history.starting_sheet.wrapping_add((advance + 0.000_001) as i32) % SHEET_TYPES as i32;
    } else if history.distance_to_first_sheet > spacing + near {
        let retreat = ((history.distance_to_first_sheet - near) / spacing).floor();
        history.distance_to_first_sheet -= retreat * spacing;
        history.starting_sheet = history.starting_sheet.wrapping_sub((retreat + 0.000_001) as i32) % SHEET_TYPES as i32;
    }
    let first = if history.closest_fog_z > history.distance_to_first_sheet { ((history.closest_fog_z - history.distance_to_first_sheet) / spacing).ceil() as u32 } else { 0 };
    let fade_z = near.max(history.closest_fog_z);
    let nearest = ((history.distance_to_first_sheet + first as f32 * spacing - fade_z) / spacing).min(1.0);
    let furthest = 1.0 - nearest;
    let (cos, sin) = (history.roll.cos(), history.roll.sin());
    let basis = [cos, sin, -sin, cos];
    // The height attenuation of the eye above the sheets.
    let factor = if inputs.half == inputs.full { 10000.0 } else { std::f32::consts::LN_2 / (inputs.half - inputs.full) };
    let above = (camera.eye[2] - spacing * SHEETS as f32 - inputs.full).max(0.0);
    if (-factor * above).exp() < ATTENUATION_FLOOR {
        return None;
    }
    let mut out = PatchyConstants {
        tint: [inputs.tint[0], inputs.tint[1], inputs.tint[2], 0.0],
        tint_inner: [inputs.tint_inner[0], inputs.tint_inner[1], inputs.tint_inner[2], 1.0],
        optical_depth_scale: [-inputs.density, 0.0, camera.tan[0], camera.tan[1]],
        ..PatchyConstants::default()
    };
    let periodicity = inputs.repeat / std::f32::consts::TAU;
    for j in 0..SHEETS {
        let index = first + j as u32;
        let attribute = (history.starting_sheet.wrapping_add(index as i32) as u32) % SHEET_TYPES;
        let offset = sheet_offset(attribute);
        let depth = history.distance_to_first_sheet + index as f32 * spacing;
        let scale = depth / spacing;
        let a = attribute as usize;
        let (r, u) = (rightward_motion / spacing, upward_motion / spacing);
        history.lateral[a] += r * basis[0] + u * basis[2];
        history.vertical[a] += r * basis[1] + u * basis[3];
        history.lateral[a] += d_theta * scale * basis[0] + d_phi * scale * basis[2];
        history.vertical[a] += d_theta * scale * basis[1] + d_phi * scale * basis[3];
        // A centred projection: no off-centre term.
        let transform = [
            periodicity * history.lateral[a] + offset[0],
            periodicity * history.vertical[a] + offset[1],
            periodicity * half_fov[0] * scale,
            periodicity * half_fov[1] * scale,
        ];
        let (pair, lane) = (j / 2, (j & 1) * 2);
        out.offsets[pair][lane] = transform[0];
        out.offsets[pair][lane + 1] = transform[1];
        out.x_scale[pair][lane] = transform[2] * basis[0];
        out.x_scale[pair][lane + 1] = transform[2] * basis[1];
        out.y_scale[pair][lane] = transform[3] * basis[2];
        out.y_scale[pair][lane + 1] = transform[3] * basis[3];
    }
    let k = if (inputs.half - inputs.full).abs() <= 0.000_1 { 0.0 } else { -0.5f32.sqrt().sqrt() / (inputs.half - inputs.full) };
    let k_offset = 1.0 - k * inputs.full;
    for j in 0..SHEETS {
        let depth = history.distance_to_first_sheet + j as f32 * spacing;
        out.sheet_depths[j] = depth;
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
    history.last_eye = camera.eye;
    history.last_forward = camera.forward;
    history.last_up = camera.up;
    Some(out)
}

/// The apply's result over `picture` for one pixel (the CPU reference):
/// `noise` the eight sheets' prepass values, `distance` the scene's view
/// depth, `exposure` `g_exposure.r`.
#[cfg(test)]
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
// The renderer turns clip y over, so the top of the view is the last row
// (`world_at` reads the rows the same way): y is +1 there, as the engine's
// `texcoord.zw` is at the top of its window.
fn screen_biased(frag: vec2<f32>) -> vec2<f32> {
    let size = max(draw.params.yz, vec2<f32>(1.0));
    return vec2<f32>(frag.x / size.x * 2.0 - 1.0, frag.y / size.y * 2.0 - 1.0);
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
    /// The fog's `c_patchy_fog` across the view's frames.
    history: Mutex<PatchyHistory>,
}

impl PatchyState {
    /// The view atmosphere's patchy fields at `eye` (`sample_atmosphere`),
    /// zero where the level fogs nothing.
    pub fn patchy_at(&self, eye: [f32; 3]) -> PatchyFog {
        let cluster = *self.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner);
        let [x, y, z] = eye;
        self.atmosphere.sample(cluster, RealPoint3d { x, y, z }).map(|(_, parameters, _)| parameters.patchy).unwrap_or_default()
    }

    /// `view`'s constants from the history as it stands, or `None` where
    /// the game draws no patchy fog. The history is left alone: after
    /// [`Self::advance`] to the same view this is that frame's constants
    /// (no turn, no movement), however many draws ask.
    pub fn constants(&self, view: &View) -> Option<PatchyConstants> {
        self.globals.fog_bitmap.as_ref()?;
        let inputs = PatchyInputs::of(&self.globals, &self.patchy_at(view.position));
        let mut history = self.history.lock().unwrap_or_else(PoisonError::into_inner).clone();
        patchy_constants(&inputs, &PatchyCamera::of(view), &mut history, 0.0)
    }

    /// One frame of the game's `render_patchy_fog` for `view`, `dt` seconds
    /// after the last: the history turns and moves with the camera (and
    /// the wind) so the sheets' noise stays with the world, as the game's
    /// does, instead of riding on the screen.
    pub fn advance(&self, view: &View, dt: f32) {
        if self.globals.fog_bitmap.is_none() {
            return;
        }
        let inputs = PatchyInputs::of(&self.globals, &self.patchy_at(view.position));
        let mut history = self.history.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = patchy_constants(&inputs, &PatchyCamera::of(view), &mut history, dt);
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
    /// Its material in the scene: the apply in the sorted transparents,
    /// `Transparent sort distance` ahead of each view ([`Self::stages`]).
    pub sort: Arc<ViewSorted>,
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
        let (distance, layer) = (globals.transparent_sort_distance, SortLayer(globals.sort_layer));
        let state = Arc::new(PatchyState { globals, atmosphere, cluster_atmosphere: Mutex::new(cluster_atmosphere), stops: AtomicU32::new(stops.to_bits()), history: Mutex::new(PatchyHistory::default()) });
        let prepass: Arc<str> = Arc::from(patchy_source(true));
        let apply: Arc<str> = Arc::from(patchy_source(false));
        let mut mesh = super::lights::screen_triangle(MaterialId(scene.materials.len() as u32));
        // A transparent part: the sorted transparents draw the apply.
        mesh.parts[0].kind = PartKind::Transparent;
        let material: Arc<dyn MaterialPasses> = Arc::new(PatchyMaterial {
                state: Arc::clone(&state),
                targets,
                noise,
                layout: mesh.layout.id(),
                vertex: wgsl_stage("reach patchy fog", &prepass, "vs_patchy"),
                prepass: wgsl_stage("reach patchy fog prepass", &prepass, "fs_patchy_prepass"),
                apply_vertex: wgsl_stage("reach patchy fog apply", &apply, "vs_patchy"),
                apply: wgsl_stage("reach patchy fog apply", &apply, "fs_patchy_apply"),
            });
        // The triangle's sort point is its instance's origin (no part sort
        // point): the world origin.
        let mut sorted = ViewSorted::new(material, [0.0; 3], distance);
        // Queued with its plane (`queue_patchy_fog`, MCC `0x18026EFEC`:
        // `n = −forward`, radius `Transparent sort distance`).
        sorted.plane = true;
        sorted.layer = Some(layer);
        sorted.entry = Some(SortedEntry { sorted: TRANSPARENT, own: PATCHY_APPLY });
        let sort = Arc::new(sorted);
        scene.materials.push(MaterialEntry { passes: sort.clone() });
        scene.meshes.push(MeshEntry { desc: mesh });
        scene.instances.push(Instance {
            mesh: MeshId((scene.meshes.len() - 1) as u32),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: PATCHY_TAGS,
            pick: PickId::new(PATCHY_PICK_KIND, 0),
        });
        Ok(Self { state, targets, instance: (scene.instances.len() - 1) as u32, sort })
    }

    /// The view's camera cluster's stored atmosphere index and exposure.
    pub fn set_view(&self, cluster_atmosphere: Option<i16>, stops: f32) {
        *self.state.cluster_atmosphere.lock().unwrap_or_else(PoisonError::into_inner) = cluster_atmosphere;
        self.state.stops.store(stops.to_bits(), Ordering::Relaxed);
    }

    /// `view`'s prepass before the sorted transparents, the apply sorted
    /// among them `Transparent sort distance` ahead of the view (the frame's
    /// visible set holds the fog: [`Self::add_visible`]), or nothing where
    /// the game draws no patchy fog from it. The frame's view moves the
    /// fog's history first ([`PatchyState::advance`]; a second frame from
    /// the same view moves nothing).
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        self.state.advance(view, 0.0);
        let shown = self.state.constants(view).is_some();
        self.sort.set_shown(shown);
        if !shown {
            return Vec::new();
        }
        self.sort.follow(view);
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
        vec![(ReachSlot::Transparents, stage("reach patchy fog prepass", PATCHY_PREPASS, self.targets.buffers.to_vec()))]
    }

    /// Add the fog to the frame's visible set, where the sorted
    /// transparents draw its apply.
    pub fn add_visible(&self, visible: &mut VisibleSet) {
        if !visible.instances.iter().any(|&(i, _)| i == self.instance) {
            visible.instances.push((self.instance, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> PatchyInputs {
        // m35_level's patchy block with m35's globals (repeat 1, spacing 5,
        // depth fade 0.1).
        let globals = PatchyGlobals { fog_bitmap: Some("b".to_owned()), texture_repeat_rate: 1.0, distance_between_sheets: 5.0, depth_fade_factor: 0.1, ..PatchyGlobals::default() };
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
        turned(0.0, [0.0, 0.0, z])
    }

    /// A level camera at `eye` turned `yaw` radians left of +x.
    fn turned(yaw: f32, eye: [f32; 3]) -> PatchyCamera {
        PatchyCamera { eye, forward: [yaw.cos(), yaw.sin(), 0.0], up: [0.0, 0.0, 1.0], near: 0.05, tan: [1.0, 0.5625] }
    }

    /// The game's first frame (a cleared history).
    fn first_frame(inputs: &PatchyInputs, camera: &PatchyCamera) -> Option<PatchyConstants> {
        patchy_constants(inputs, camera, &mut PatchyHistory::default(), 0.0)
    }

    /// Sheet `j`'s noise coordinate at the screen's `x` (`texcoord.zw.x`,
    /// the row's centre), through the prepass's warp.
    fn noise_at(c: &PatchyConstants, j: usize, x: f32) -> [f32; 2] {
        let tangent = c.optical_depth_scale[2];
        let delta = x * tangent;
        let d2 = delta * delta;
        let s = x + delta * (d2 * -0.185 + d2 * d2 * -0.023) / tangent;
        let (pair, lane) = (j / 2, (j & 1) * 2);
        [c.offsets[pair][lane] + c.x_scale[pair][lane] * s, c.offsets[pair][lane + 1] + c.x_scale[pair][lane + 1] * s]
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
        // The first frame steps the cleared first sheet (0) past the near
        // plane, whole sheets advancing the attribute index.
        let mut history = PatchyHistory::default();
        let _ = patchy_constants(&inputs(), &camera(20.0), &mut history, 0.0);
        assert_eq!((history.distance_to_first_sheet, history.starting_sheet), (5.0, 1));
        let mut far = PatchyHistory::default();
        let _ = patchy_constants(&inputs(), &PatchyCamera { near: 12.0, ..camera(20.0) }, &mut far, 0.0);
        assert_eq!((far.distance_to_first_sheet, far.starting_sheet), (15.0, 3));
    }

    /// The constants of a camera at rest at the fog's full height: the
    /// first sheet past the near plane, fading in; the depth fade crossing
    /// zero at each sheet; the height fade 1 at the full height; the scales
    /// growing with distance. The controls: high above the half height the
    /// game draws nothing; with density 0.001 neither.
    #[test]
    fn the_constants_follow_evaluate_shader_constants() {
        let c = first_frame(&inputs(), &camera(20.0)).expect("at the full height the fog draws");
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
        assert!(c.x_scale[3][2].abs() > c.x_scale[0][0].abs(), "farther sheets span more of the noise");
        assert_eq!(c.optical_depth_scale[0], -0.1);
        // Controls.
        assert!(first_frame(&inputs(), &camera(2000.0)).is_none(), "the eye far above the half height draws nothing");
        assert!(first_frame(&PatchyInputs { density: 0.001, ..inputs() }, &camera(20.0)).is_none(), "density at the floor draws nothing");
    }

    /// The game's turn from a cleared state: the zero basis's quaternion is
    /// `(0.5, 0, 0, 0)`, a roll of π, so the first frame's noise basis is
    /// `(−1, 0, 0, −1)`; the same view again turns nothing.
    #[test]
    fn the_first_frame_turns_from_a_zero_basis() {
        let mut history = PatchyHistory::default();
        let (angles, _) = relative_movement(&history, &camera(20.0));
        assert!(angles[0].abs() < 1e-6 && angles[1].abs() < 1e-6 && (angles[2] - std::f32::consts::PI).abs() < 1e-6, "{angles:?}");
        let _ = patchy_constants(&inputs(), &camera(20.0), &mut history, 0.0);
        let (again, moved) = relative_movement(&history, &camera(20.0));
        assert_eq!((again, moved), ([0.0; 3], [0.0; 3]), "the control: the same view again");
    }

    /// The sheets stay in the world as the view turns (the user's m10
    /// mist sliding with the camera): after a turn of `dθ` left, the
    /// screen's centre reads each sheet's noise where the last frame's
    /// screen read it at `dθ` left of centre, damped by the game's 0.87
    /// (and its `tan / atan` of the half fov).
    /// A second frame from the same view moves nothing. The must-fail
    /// control is the old stateless fog (a fresh history every frame): the
    /// noise rides on the screen, a shift of 0. The eye is above the
    /// origin: a cleared history's first frame moves each sheet by the eye's
    /// offset from the origin along the view's right (0.7 · eye · right /
    /// spacing), which turns with the view, so an eye off the origin would
    /// move the stateless noise too (by −0.009 at (10, −4, 20)), a term of
    /// the game's first frame and not of the turn.
    #[test]
    fn the_sheets_stay_with_the_world_as_the_view_turns() {
        let eye = [0.0, 0.0, 20.0];
        let d_theta = 0.05f32;
        let mut history = PatchyHistory::default();
        let a = patchy_constants(&inputs(), &turned(0.3, eye), &mut history, 0.0).expect("drawn");
        let held = history.clone();
        let again = patchy_constants(&inputs(), &turned(0.3, eye), &mut history, 0.0).expect("drawn");
        assert_eq!((&held, a), (&history, again), "the same view again moves nothing");
        let b = patchy_constants(&inputs(), &turned(0.3 + d_theta, eye), &mut history, 0.0).expect("drawn");
        let control = first_frame(&inputs(), &turned(0.3 + d_theta, eye)).expect("drawn");
        // Where the turned centre's direction was on the last frame's screen.
        let x = -d_theta.tan() / a.optical_depth_scale[2];
        for j in 0..SHEETS {
            let seen = noise_at(&a, j, x)[0] - noise_at(&a, j, 0.0)[0];
            let shift = noise_at(&b, j, 0.0)[0] - noise_at(&a, j, 0.0)[0];
            let ratio = shift / seen;
            println!("sheet {j}: last frame's noise {seen:.5} left of centre, the turned centre moved {shift:.5} (ratio {ratio:.3})");
            // The noise spans the half fov's angle across the screen's
            // half width, so a turn reads `tan / atan` of it at the centre.
            let tangent = a.optical_depth_scale[2];
            let want = YAW_DAMPING * tangent / tangent.atan();
            assert!((ratio - want).abs() < 0.01, "sheet {j}: the noise follows the world, damped: {ratio} against {want}");
            let fixed = noise_at(&control, j, 0.0)[0] - noise_at(&a, j, 0.0)[0];
            assert!(fixed.abs() < 0.1 * seen.abs(), "control, sheet {j}: the stateless noise stays on the screen ({fixed})");
        }
    }

    /// The same check from the level view's own cameras (`PatchyCamera::of`
    /// a free camera's view at ca_sanctuary's spot, the app's 1476 × 946):
    /// per sheet, the noise the prepass gives a fixed world point after a
    /// turn in place (yaw, pitch, both) against before, over a
    /// screen-locked fog's change (the turn unseen: the history's last view
    /// the new one). Reach damps the turn against its warp, so the slip is
    /// small, not 0. The control: the screen-locked change is the point's
    /// own motion on the screen.
    #[test]
    fn turning_the_level_view_keeps_the_patchy_fog_on_the_world() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let camera = |yaw: f32, pitch: f32| FlyingCamera { position: RealPoint3d { x: -8.82, y: 18.21, z: 8.4 }, yaw, pitch, fov_y: 1.0, speed: 1.0 }.view([1476, 946]);
        let inputs = PatchyInputs { full: -100.0, half: 100.0, ..inputs() };
        let uv = |c: &PatchyConstants, j: usize, ndc: [f32; 2]| -> [f32; 2] {
            let t = [c.optical_depth_scale[2], c.optical_depth_scale[3]];
            let delta = [ndc[0] * t[0], ndc[1] * t[1]];
            let d2 = delta[0] * delta[0] + delta[1] * delta[1];
            let offset = d2 * -0.185 + d2 * d2 * -0.023;
            let s = [ndc[0] + delta[0] * offset / t[0], ndc[1] + delta[1] * offset / t[1]];
            let (pair, lane) = (j / 2, (j & 1) * 2);
            let at = |k: usize| c.offsets[pair][lane + k] + c.x_scale[pair][lane + k] * s[0] + c.y_scale[pair][lane + k] * s[1];
            [at(0), at(1)]
        };
        let ndc = |view: &View, point: [f32; 3]| {
            let c = view.clip(point);
            [c[0] / c[3], c[1] / c[3]]
        };
        let distance = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        for (yaw, pitch) in [(0.55f32, -0.1f32), (0.4, 0.05), (0.52, 0.02)] {
            let (va, vb) = (camera(0.4, -0.1), camera(yaw, pitch));
            let point: [f32; 3] = std::array::from_fn(|k| vb.position[k] + 60.0 * vb.forward[k]);
            let mut history = PatchyHistory::default();
            patchy_constants(&inputs, &PatchyCamera::of(&va), &mut history, 0.0).expect("drawn");
            let before = patchy_constants(&inputs, &PatchyCamera::of(&va), &mut history, 0.0).expect("drawn");
            let mut unseen = history.clone();
            let after = patchy_constants(&inputs, &PatchyCamera::of(&vb), &mut history, 0.0).expect("drawn");
            let b = PatchyCamera::of(&vb);
            (unseen.last_eye, unseen.last_forward, unseen.last_up) = (b.eye, b.forward, b.up);
            let locked = patchy_constants(&inputs, &b, &mut unseen, 0.0).expect("drawn");
            for j in 0..SHEETS {
                let was = uv(&before, j, ndc(&va, point));
                let riding = distance(uv(&locked, j, ndc(&vb, point)), was);
                let slip = distance(uv(&after, j, ndc(&vb, point)), was) / riding;
                println!("turn to ({yaw}, {pitch}) sheet {j}: slip {slip:.3} of the screen-locked change {riding:.4}");
                assert!(riding > 1e-3, "the control: the turn moves the point on the screen");
                assert!(slip < 0.25, "sheet {j}: the noise at the world point slipped {slip:.3} of a screen-locked fog's change");
            }
        }
    }

    /// The eye's sideways step moves every sheet's noise by the game's
    /// damped `0.7 · step / spacing` (× the repeat over 2π, the basis' −1 of
    /// the first frame's roll); a forward step of a whole sheet steps the
    /// attribute index instead of the noise. The control: a step up moves
    /// the u coordinate by nothing.
    #[test]
    fn the_sheets_move_with_the_eye() {
        let eye = [0.0, 0.0, 20.0];
        let mut history = PatchyHistory::default();
        let a = patchy_constants(&inputs(), &camera(20.0), &mut history, 0.0).expect("drawn");
        let mut up = history.clone();
        // Forward +x, up +z: right is −y.
        let b = patchy_constants(&inputs(), &turned(0.0, [eye[0], eye[1] - 1.0, eye[2]]), &mut history, 0.0).expect("drawn");
        let periodicity = inputs().repeat / std::f32::consts::TAU;
        let want = -(periodicity * RIGHTWARD_DAMPING / inputs().spacing);
        for j in 0..SHEETS {
            let shift = noise_at(&b, j, 0.0)[0] - noise_at(&a, j, 0.0)[0];
            assert!((shift - want).abs() < 1e-5, "sheet {j}: {shift} against {want}");
        }
        let c = patchy_constants(&inputs(), &turned(0.0, [eye[0], eye[1], eye[2] + 1.0]), &mut up, 0.0).expect("drawn");
        assert!((0..SHEETS).all(|j| (noise_at(&c, j, 0.0)[0] - noise_at(&a, j, 0.0)[0]).abs() < 1e-5), "control: a step up moves u by nothing");
        let start = history.starting_sheet;
        let _ = patchy_constants(&inputs(), &turned(0.0, [eye[0] + 5.0, eye[1] - 1.0, eye[2]]), &mut history, 0.0);
        assert_eq!(history.starting_sheet, start + 1, "a forward step of one spacing steps one sheet");
        assert_eq!(history.distance_to_first_sheet, 5.0);
    }

    /// The apply: no noise leaves the picture; thick noise past every sheet
    /// pulls it toward the inner tint; the control: the same noise in front
    /// of the first sheet (the scene nearer than it) changes nothing.
    #[test]
    fn the_apply_fogs_only_behind_the_sheets() {
        let c = first_frame(&inputs(), &camera(20.0)).expect("drawn");
        let picture = [1.0, 0.5, 0.25];
        assert_eq!(patchy_apply(&c, [0.0; SHEETS], 100.0, 1.0, picture), picture);
        let thick = patchy_apply(&c, [1.0; SHEETS], 100.0, 1.0, picture);
        assert!(thick[0] < picture[0] && thick != picture, "{thick:?}");
        assert_eq!(patchy_apply(&c, [1.0; SHEETS], 4.0, 1.0, picture), picture, "control: nearer than every sheet");
    }

    /// The prepass's noise at the top of the view is the engine's: its
    /// `texcoord.zw` is y +1 at the top of the window, and the renderer
    /// keeps the top of the view at the last row (y turned over, as
    /// `world_at` reads it). One sheet samples a two-row noise at
    /// `v = 0.5 + 0.25 · y`: the top row of the view reads the lower row
    /// (200). The must-fail control, the shader with the old
    /// `1 − 2·frag.y/h`, reads the upper row (50) there.
    #[test]
    fn the_prepass_noise_is_upright() {
        use blam_render::cache::texture_cache::OwnedTexture;
        use blam_render::cache::texture_cache::TextureKey;
        use blam_render::cache::texture_cache::TextureSource;
        use blam_render::rasterizer::TextureKind;
        use blam_tags::bitmap::SubresourceOrder;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::read_back_rgba8;
        use blam_render::render::FrameDesc;
        use blam_render::render::run_frame;

        struct TwoRows;
        impl TextureSource for TwoRows {
            fn load(&self) -> Result<OwnedTexture, String> {
                Ok(OwnedTexture::Raw {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    kind: TextureKind::D2,
                    width: 1,
                    height: 2,
                    mips: 1,
                    order: SubresourceOrder::ChainMajor,
                    bytes: vec![50, 50, 50, 255, 200, 200, 200, 255],
                })
            }
        }
        struct Probe {
            source: Arc<str>,
            layout: VertexLayoutId,
        }
        const PROBE: EntryName = EntryName("reach patchy probe");
        impl Probe {
            fn vertex(&self) -> ShaderStage {
                wgsl_stage("reach patchy probe", &self.source, "vs_patchy")
            }
            fn fragment(&self) -> ShaderStage {
                wgsl_stage("reach patchy probe", &self.source, "fs_patchy_prepass")
            }
        }
        impl MaterialPasses for Probe {
            fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
                (entry == PROBE).then(|| PassRef { vertex: self.vertex().id(), fragment: Some(self.fragment().id()), layout: self.layout, interface: None, state: prepass_state() })
            }
            fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
                [self.vertex(), self.fragment()].into_iter().find(|s| s.id() == id)
            }
            fn textures(&self, _entry: EntryName) -> Vec<MaterialTexture> {
                vec![MaterialTexture { key: TextureKey::new("test\\two rows", 0), sampler: SamplerState::point_clamp(), source: Arc::new(TwoRows) }]
            }
            fn draw_uniforms(&self, _entry: EntryName, _draw: &DrawContext<'_>) -> Vec<u8> {
                let mut v: Vec<f32> = mat4_floats(&MAT4_IDENTITY).collect();
                v.extend([1.0, 0.0, 0.0, 0.0]); // forward
                v.extend([0.0; 8]); // tints
                v.extend([0.0, 0.0, 0.0, 0.0]); // optical: no warp
                v.extend([1.0; 4]); // exposure
                v.extend([0.5, 0.5, 0.5, 0.5]); // offsets[0]
                v.extend([0.0; 12]);
                v.extend([0.0; 16]); // x_scale
                v.extend([0.0, 0.25, 0.0, 0.0]); // y_scale[0]: v = 0.5 + 0.25 y
                v.extend([0.0; 12]);
                v.extend([0.0; 8]); // height scales
                v.extend([1.0; 8]); // height offsets: no height fade
                v.extend([0.0; 16]); // depth scales, offsets
                v.extend([1.0; 8]); // sheet fades
                block(&v)
            }
        }

        let Ok(gpu) = Gpu::windowless() else {
            println!("SKIPPED: no windowless adapter");
            return;
        };
        const SIZE: [u32; 2] = [32, 16];
        let view = FlyingCamera { fov_y: 1.0, speed: 1.0, ..FlyingCamera::default() }.view(SIZE);
        let top_row = |source: String| -> Vec<u8> {
            let mut scene = Scene::default();
            let mesh = super::super::lights::screen_triangle(MaterialId(0));
            scene.materials.push(MaterialEntry { passes: Arc::new(Probe { source: Arc::from(source), layout: mesh.layout.id() }) });
            scene.meshes.push(MeshEntry { desc: mesh });
            scene.instances.push(Instance {
                mesh: MeshId(0),
                transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: DrawableTags::LIGHT_VOLUME,
                pick: PickId(1),
            });
            let stage = StageDesc {
                name: "probe",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Ldr, TargetRef::Frame(0)], depth: None, inputs: Vec::new() },
                select: Select { tags: DrawableTags::LIGHT_VOLUME, pass: PassFilter::All },
                entry: PROBE,
                ..StageDesc::default()
            };
            let frame = FrameDesc {
                targets: vec![TargetDesc { name: "probe second", format: wgpu::TextureFormat::Rgba8Unorm, size: None }],
                stages: vec![stage],
                ..FrameDesc::default()
            };
            let targets = SceneTargets::new(&gpu, SIZE);
            let mut caches = ResourceCaches::new(&gpu, Budget::UNLIMITED);
            let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
            for _ in 0..100 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                let stats = run_frame(&gpu, &frame, &scene, &visible, &mut caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                assert!(stats.errors.is_empty() && stats.pipelines_failed == 0, "{:?}", stats.errors);
                if stats.draws_waiting == 0 {
                    gpu.wait_idle();
                    let picture = read_back_rgba8(&gpu, &targets.ldr);
                    let row = (SIZE[1] - 1) as usize * SIZE[0] as usize * 4;
                    return picture[row..row + SIZE[0] as usize * 4].chunks(4).map(|p| p[0]).collect();
                }
                caches.pipelines.wait_idle();
            }
            panic!("the probe never drew");
        };
        let ours = top_row(patchy_source(true));
        let old = "1.0 - frag.y / size.y * 2.0";
        let control_source = patchy_source(true).replace("frag.y / size.y * 2.0 - 1.0", old);
        assert!(control_source.contains(old), "the control swaps the sign");
        let control = top_row(control_source);
        println!("top of the view: ours {ours:?}, the old sign {control:?}");
        assert!(ours.iter().all(|&v| v.abs_diff(200) <= 2), "the top of the view reads the engine's lower noise row: {ours:?}");
        assert!(control.iter().all(|&v| v.abs_diff(50) <= 2), "the control reads the upper row: {control:?}");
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
            globals: PatchyGlobals { fog_bitmap: Some("b".to_owned()), texture_repeat_rate: 1.0, distance_between_sheets: 5.0, depth_fade_factor: 0.1, ..PatchyGlobals::default() },
            atmosphere: ReachAtmosphere::default(),
            cluster_atmosphere: Mutex::new(None),
            stops: AtomicU32::new(0.0f32.to_bits()),
            history: Mutex::new(PatchyHistory::default()),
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
