//! Reach's object shadows on the wgpu renderer: the screen shadow mask of
//! stage 7 (`c_lightmap_shadows_view::render`, read in the Xbox 360
//! symbolled build `haloreach_tag_debug.xex`, X below; MCC values where the
//! GL preview's `reach::shadow` read them, M).
//!
//! Where Reach matches Halo 3 the Halo 3 layer is reused:
//!
//! - **The box and camera** (`object_shadow_visible`, X `0x827347F0`): the
//!   same as Halo 3's (`render_lightmap_shadow_calculate_radius`, start `Rp`
//!   behind the centre, falloff `2Rp + max(|f.x|, |f.y|)`, cutoff `falloff +
//!   Rp`, up `f × left` or `f × backward` past 0.9): `halo3::shadows::
//!   {shadow_radii, shadow_box, shadow_view}`, and its octagonal prism.
//! - **The depth pass**: Halo 3's position-only `ShadowGenerateMaterial` on
//!   mirrors of the caster family's object meshes (bind pose, as the level's
//!   object draws are; a turning gear's skinned by its pose each draw,
//!   `PosedShadowGenerate`); a part whose material alpha-tests draws that
//!   material's own `shadow_generate` on the original mesh instead (MCC
//!   `c_object_renderer::render_shadows_generate`, pass 3, entry 10).
//!
//! Where Reach differs, Reach's rule is ported:
//!
//! - **Who casts** (2-reach §3, X `0x827501C0`): root objects; `default`
//!   casts for bipeds and vehicles only (Halo 3 adds weapons).
//! - **Fade** (`compute_lod_and_alpha`, X `0x83070C08`): shadow alpha =
//!   `fade2(d, model shadow fade distance, 0.15, 2.0, shadow_fade_distance_scale)
//!   × (1 − saturate(5·k))`, a byte; a caster draws when the byte is over 10
//!   (`render_third_person_shadows`, X `0x82735130`). Halo 3 fades from
//!   `reduce to L1` over 7 radii and scales by the lighting's contrast.
//! - **The budget** (`render`, X `0x82734530`): the scale is multiplied (0.9
//!   past twice the throttle's `max shadow casting objects`, 0.985 past it,
//!   1.01 under it less one) and pinned to `[1e-4, 1]`; Halo 3 divides.
//! - **Resolution** (`compute_object_shadow_resolution` X `0x82738A38`,
//!   `compute_shadow_resolution_pixels`): sphere pixels × throttle `shadow
//!   quality lod` over the surface; the side clamped to 16..512, then
//!   `ceil((side + 1) / 8) · 8` again clamped; MCC's high quality doubles it
//!   over a 1600 surface (M, the GL preview's `ReachShadowCamera`).
//! - **Direction** (`calculate_shadow_direction`, X `0x827401A8`, 2-reach
//!   §2.6 step 4): `−normalize(L·m·brightness(L) + dir0·brightness(c0) +
//!   dir1·brightness(c1))` of the object's raw sample, down when degenerate.
//! - **Bias** (`model_postprocess`, X `0x831E9CF8`): the model's `shadow
//!   depth compare bias` and `shadow slope scale bias` turned from degrees to
//!   radians (81° → 1.414); a slope of 0 takes 0.002 / 1.414.
//! - **Apply** (`render_shadow_apply`, X `0x82736498`; kit
//!   `shadows\shadow_apply*.hlsl`): into the mask, **blend 17 (min)**, colour
//!   writes 9 (R, A), no depth; `CHANNEL_TRANSFORM` = the scenario's `global
//!   ssao`'s runtime data 7 (`s_ssao_definition::postprocess`: `(sharp
//!   ambient, sharp point, 1 − sharp ambient, 1 − sharp point)`), else
//!   (1, 1, 0.2, 1); every MCC variant defines `FASTER_SHADOWS`, so the
//!   comparison bias is 0; `cosine_falloff = saturate(0.65 + cos·5)`. The
//!   static passes read the mask (`shadow_mask.fx`: `vmf[0].w *= a`,
//!   `vmf[1].rgb *= r`) once `shadow_mask_enabled` is set (the materials'
//!   part, written in the lead's notes).
//!
//! The six clip planes X sets around the box are the apply's discard of
//! receivers outside it: the box is exactly the shadow camera's `[-1, 1]² ×
//! [0, 1]`. Unclipped, a receiver beside the box read the map's clamped edge
//! texel (a caster cropped by the box leaves its depth there) and was shadowed
//! in a streak past the box, and one past its far end read `darken` 1 only by
//! the falloff.
//!
//! **Blur path** (`try_to_render_blurry_shadow`, X `0x82735790`): a caster
//! whose definition's `lightmap shadow mode` is `blur` and which has a model
//! draws no map and no prism; `render_ambient_apply` (X `0x82737810`) instead
//! darkens the static-lighting targets (blend 10, RGB) with explicit 53 entry
//! 1 (`shadow_apply.hlsl` `albedo_ps`) over the model's `occlusion spheres`
//! (capsules between two markers, at most 20). Ported: who takes the path
//! ([`reach_blurry_shadow`]) and that it casts nothing sharp; the capsules'
//! constants ([`occlusion_capsule`]) and the darkening on the CPU
//! ([`occlusion_darken`]). Not drawn: the capsule pass (no kit object uses
//! `blur`, census of `objects\`; the markers' world positions are not in the
//! level objects).
//!
//! **Stage 7's SSAO** and **stage 8** are below ([`ReachSsao`],
//! [`single_pass_mask_apply_stage`]).
//!
//! Not the game's: `k` (the object's transparency byte) is taken as 0; the
//! distance is the eye to the sphere centre; the scale is settled for a still
//! view.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use blam_sim::objects::object_definitions_reach::model_runtime_bounding_sphere;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_level_assembly_reach::{AnalyticalLight, ReachLevelAssembly};
use blam_sim::scenario::scenario_lightmap_reach::VmfTerms;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;

use super::level_frame::ReachSlot;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, MAT4_IDENTITY, Mat4};
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, LightmapShadowMode};
use crate::app::model_preview::next::games::halo3::device_animation::DeviceAnimations;
use crate::app::model_preview::next::games::halo3::shadows::{CasterMaterials, ShadowBox, box_transform, casts_own_shadow, follow_moving, invert4, prism_mesh, shadow_box, shadow_radii, shadow_view};
use crate::app::model_preview::next::gpu::{BlendKey, CompareKey, CullKey, DEPTH_CLEAR, DepthBiasKey, PassState, SamplerState, ShaderId, StencilKey, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, SphereTest, sphere_test};
use crate::app::model_preview::next::scene::instance::Picked;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PassRef,
    PickId, Scene, VertexKind, VisibleSet,
};
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetRef, TargetSet};

/// `shadow_increase_distance_scale`, `shadow_reduce_distance_scale`,
/// `shadow_drastic_distance_scale` (X `0x852106C4`, `0x852106C0`,
/// `0x852106BC`).
pub const INCREASE_SCALE: f32 = 1.01;
pub const REDUCE_SCALE: f32 = 0.985;
pub const DRASTIC_SCALE: f32 = 0.9;
/// `render`'s `real_pin(scale, 0.0001, 1.0)`.
pub const SCALE_MIN: f32 = 0.000_1;
/// A caster draws when its alpha byte is over this.
pub const ALPHA_BYTE_MIN: u8 = 10;
/// `g_shadow_generate_depth_bias`, `g_shadow_generate_slope_depth_bias`.
pub const DEFAULT_DEPTH_BIAS: f32 = 0.003;
pub const DEFAULT_SLOPE_BIAS: f32 = 1.414;
/// `render_shadow_apply`'s `CHANNEL_TRANSFORM` with no `global ssao`.
pub const DEFAULT_CHANNEL_TRANSFORM: [f32; 4] = [1.0, 1.0, 0.2, 1.0];
/// MCC's shadow surface and its high-quality doubling (M, GL preview).
pub const SURFACE: f32 = 1600.0;
pub const HIGH_QUALITY: u32 = 2;
/// The map target's side: the largest side a caster takes.
pub const MAP_SIDE: u32 = 512 * HIGH_QUALITY;
/// The map's format (the game's D24S8; float here, as Halo 3's rig).
pub const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The D24 unit the game's constant bias is in.
const D24_UNIT: f32 = 16_777_216.0;

/// Mirrors of casting objects, drawn only by the generate stages.
pub const REACH_SHADOW_CASTER: DrawableTags = DrawableTags::SHADOW_CASTER;
/// Shadow prisms, drawn only by the apply stages.
pub const REACH_SHADOW_VOLUME: DrawableTags = DrawableTags::SHADOW_VOLUME;
/// The depth pass (Halo 3's material answers its own entry).
pub const GENERATE: EntryName = crate::app::model_preview::next::games::halo3::shadows::SHADOW_GENERATE;
/// The prism pass into the mask.
pub const APPLY: EntryName = EntryName("reach_shadow_apply");
/// The pick kind of a shadow prism (the rig's kinds are 10–12).
const PRISM_PICK_KIND: u8 = 11;

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = length(a);
    if l > 0.0 { a.map(|v| v / l) } else { a }
}

/// `c_visibility_collection::compute_alpha_fade_from_distance2` (X):
/// `saturate((D·s − d) / max(D·s·percentage, band))`.
pub fn fade_from_distance2(distance: f32, fade_distance: f32, percentage: f32, band: f32, scale: f32) -> f32 {
    let far = fade_distance * scale;
    let width = (far * percentage).max(band);
    if width <= 0.0 {
        return 0.0;
    }
    ((far - distance) / width).clamp(0.0, 1.0)
}

/// The shadow alpha byte `compute_lod_and_alpha` writes (a7[4]): the fade
/// at the model's shadow fade distance, × `1 − saturate(5k)`, truncated.
pub fn shadow_alpha_byte(distance: f32, shadow_fade_distance: f32, scale: f32, transparency: f32) -> u8 {
    let fade = fade_from_distance2(distance, shadow_fade_distance, 0.15, 2.0, scale);
    let alpha = fade * (1.0 - (5.0 * transparency).clamp(0.0, 1.0));
    (alpha * 255.0) as u8
}

/// Who casts (2-reach §3): never with `does not cast shadow`; `default`
/// bipeds and vehicles; `never` none; `always` and `blur` all but
/// equipment, projectiles (never placed) and sound scenery. Roots only:
/// the caller tests the parent.
pub fn reach_casts(kind: ObjectType, mode: LightmapShadowMode, does_not_cast_shadow: bool) -> bool {
    if does_not_cast_shadow {
        return false;
    }
    match mode {
        LightmapShadowMode::Default => matches!(kind, ObjectType::Biped | ObjectType::Vehicle),
        LightmapShadowMode::Never => false,
        LightmapShadowMode::Always | LightmapShadowMode::Blur => !matches!(kind, ObjectType::Equipment | ObjectType::SoundScenery),
    }
}

/// One frame of `render`'s budget: the scale after `count` casters drew
/// against `max`.
pub fn next_fade_scale(scale: f32, count: usize, max: usize) -> f32 {
    let next = if count > 2 * max {
        scale * DRASTIC_SCALE
    } else if count > max {
        scale * REDUCE_SCALE
    } else if count + 1 < max {
        scale * INCREASE_SCALE
    } else {
        scale
    };
    next.clamp(SCALE_MIN, 1.0)
}

/// The scale a still view settles at from 1, after at most `frames`.
pub fn settle_fade_scale(max: usize, frames: usize, count: impl Fn(f32) -> usize) -> f32 {
    let mut scale = 1.0f32;
    for _ in 0..frames {
        let next = next_fade_scale(scale, count(scale), max);
        if next == scale {
            break;
        }
        scale = next;
    }
    scale
}

/// `compute_object_shadow_resolution`: sphere pixels × `shadow quality lod`,
/// as a share of MCC's surface (doubled).
pub fn shadow_resolution(sphere_pixels: f32, quality_lod: f32) -> f32 {
    sphere_pixels * quality_lod * HIGH_QUALITY as f32 / SURFACE
}

/// `compute_shadow_resolution_pixels`: the map's side for `resolution`
/// (the 360's 16..512, rounded up past the side to a multiple of 8), × the
/// high-quality factor.
pub fn shadow_map_side(resolution: f32) -> u32 {
    let side = ((resolution * SURFACE / HIGH_QUALITY as f32) as i64).clamp(16, 512);
    let rounded = (((side + 1) as f32 / 8.0).ceil() * 8.0) as i64;
    rounded.clamp(16, 512) as u32 * HIGH_QUALITY
}

/// `render_shadow_apply`'s filter (`v24`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachShadowFilter {
    Point = 0,
    Bilinear = 1,
    Fancy = 2,
}

/// The filter by resolution: a cinematic the fanciest (3, which MCC's remap
/// sends with 2 to the fancy shader, per the GL preview), under 1 bilinear
/// above 0.18, else point.
pub fn shadow_filter(resolution: f32, cinematic: bool) -> ReachShadowFilter {
    if cinematic || resolution >= 1.0 {
        ReachShadowFilter::Fancy
    } else if resolution > 0.18 {
        ReachShadowFilter::Bilinear
    } else {
        ReachShadowFilter::Point
    }
}

/// The sRGB-weighted brightness the shadow direction weighs by.
fn brightness(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// `calculate_shadow_direction` of a raw sample (terms: dir0 + mask, colour
/// 0, dir1, colour 1) and its analytical light (a position light points
/// from itself to `center` `[inferred]`): from the light toward the object.
pub fn reach_shadow_direction(terms: &VmfTerms, light: Option<AnalyticalLight>, center: [f32; 3]) -> [f32; 3] {
    let mask = terms[0][3];
    let lobe = |row: usize| [terms[row][0], terms[row][1], terms[row][2]];
    let mut sum: [f32; 3] = std::array::from_fn(|i| lobe(0)[i] * brightness(lobe(1)) + lobe(2)[i] * brightness(lobe(3)));
    if let Some(l) = light {
        let toward = if l.directional { normalize(l.vector) } else { normalize(std::array::from_fn(|i| l.vector[i] - center[i])) };
        let weight = mask * brightness(l.colour);
        sum = std::array::from_fn(|i| sum[i] + toward[i] * weight);
    }
    let l = length(sum);
    if !l.is_finite() || l <= 1e-6 {
        return [0.0, 0.0, -1.0];
    }
    sum.map(|v| -v / l)
}

/// What a level's shadows read from its tags: the throttle and the ssao.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachShadowSettings {
    /// `max shadow casting objects`; 0 turns shadows off.
    pub max_casters: usize,
    pub quality_lod: f32,
    pub cinematic: bool,
    pub channel_transform: [f32; 4],
    /// The same throttle's `max screenspace dynamic lights` (stage 10's cap).
    pub max_screen_lights: usize,
    /// `max gpu dynamic lights`: the inlined (`simple_lights`) cap, itself
    /// at most [`super::lights::MAX_SIMPLE_LIGHTS`].
    pub max_gpu_lights: usize,
    /// `max cpu dynamic lights`: the re-render lights' cap.
    pub max_cpu_lights: usize,
    /// Throttle flag `disable ssao` (bit 5, `render_ssao`'s `& 0x20`).
    pub disable_ssao: bool,
    /// Throttle flag `disable dynamic lights shadow` (bit 2).
    pub disable_dynamic_light_shadows: bool,
    /// The scenario's `global ssao`, postprocessed.
    pub ssao: Option<ReachSsaoDefinition>,
}

impl Default for ReachShadowSettings {
    fn default() -> Self {
        Self {
            max_casters: 5,
            quality_lod: 1.0,
            cinematic: false,
            channel_transform: DEFAULT_CHANNEL_TRANSFORM,
            max_screen_lights: super::lights::DEFAULT_MAX_LIGHTS,
            // `globals\defaults\default.performance_throttles`' values.
            max_gpu_lights: 6,
            max_cpu_lights: 2,
            disable_ssao: false,
            disable_dynamic_light_shadows: false,
            ssao: None,
        }
    }
}

/// `s_ssao_definition::postprocess`'s runtime data 7 from `sharp ambient
/// shadow` and `sharp point shadow` (version 0 takes `update_version`'s
/// 0.2 and 1).
#[cfg(test)]
pub fn ssao_channel_transform(version: i128, sharp_ambient: f32, sharp_point: f32) -> [f32; 4] {
    let (a, p) = if version == 0 { (0.2, 1.0) } else { (sharp_ambient, sharp_point) };
    [a, p, 1.0 - a, 1.0 - p]
}

fn strip_extension(path: String, extension: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, e)) if e.eq_ignore_ascii_case(extension) => stem.to_owned(),
        _ => path,
    }
}

impl ReachShadowSettings {
    /// The scenario's `performance throttles` (else `globals\defaults\
    /// default` `[inferred: the globals' default]`), its first element (one
    /// window), and its `global ssao`.
    pub fn read(level: &Level, p: &mut dyn TagProvider, notes: &mut Vec<String>) -> Self {
        let mut out = Self::default();
        let (throttles, ssao) = match p.read_tag("scenario", &level.scenario.path) {
            Ok(tag) => {
                let root = tag.root();
                let path = |name: &str, extension: &str| root.read_tag_ref_path(name).filter(|s| !s.is_empty()).map(|s| strip_extension(s, extension));
                (path("performance throttles", "performance_throttles"), path("global ssao", "ssao_definition"))
            }
            Err(error) => {
                notes.push(format!("shadows: scenario {}: {error}", level.scenario.path));
                (None, None)
            }
        };
        let throttles = throttles.unwrap_or_else(|| "globals\\defaults\\default".to_owned());
        match p.read_tag("performance_throttles", &throttles) {
            Ok(tag) => {
                let root = tag.root();
                let first = root.fields_all().find_map(|f| f.as_block()).and_then(|b| b.iter().next());
                match first {
                    Some(e) => {
                        out.max_casters = e.read_int_any("max shadow casting objects").map_or(out.max_casters, |v| v.max(0) as usize);
                        out.quality_lod = e.read_real("shadow quality lod").unwrap_or(out.quality_lod);
                        out.max_screen_lights = e.read_int_any("max screenspace dynamic lights").map_or(out.max_screen_lights, |v| v.max(0) as usize);
                        out.max_gpu_lights = e.read_int_any("max gpu dynamic lights").map_or(out.max_gpu_lights, |v| v.max(0) as usize);
                        out.max_cpu_lights = e.read_int_any("max cpu dynamic lights").map_or(out.max_cpu_lights, |v| v.max(0) as usize);
                        let flags = e.read_flag_names("flags").unwrap_or_default();
                        let set = |name: &str| flags.iter().any(|(_, n)| blam_tags::option_display_name(n) == name);
                        out.disable_ssao = set("disable ssao");
                        out.disable_dynamic_light_shadows = set("disable dynamic lights shadow");
                    }
                    None => notes.push(format!("shadows: {throttles} has no throttle element")),
                }
            }
            Err(error) => notes.push(format!("shadows: throttles {throttles}: {error}")),
        }
        if let Some(path) = ssao {
            // The group is `ssao_definition` (the kit's `globals\defaults\*.ssao_definition`).
            match p.read_tag("ssao_definition", &path) {
                Ok(tag) => {
                    let definition = ReachSsaoDefinition::read(&tag.root());
                    out.channel_transform = definition.runtime()[6];
                    out.ssao = Some(definition);
                }
                Err(error) => notes.push(format!("shadows: ssao {path}: {error}")),
            }
        }
        out
    }
}

/// What one object brings to the shadows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachShadowObject {
    /// A root that casts by Reach's rule and is drawn.
    pub casts: bool,
    /// The model's `shadow fade distance`.
    pub fade_distance: f32,
    pub depth_bias: f32,
    pub slope_bias: f32,
    /// From the light toward the object.
    pub direction: [f32; 3],
    /// The bounding radius the shadow uses: the object's, or where its
    /// definition leaves `bounding radius` 0 (every kit biped and vehicle read:
    /// spartans, elite, warthog), its model's runtime bounding radius, as
    /// `object_postprocess` (X `0x82CADB08`, M `0x140D88C20`) fills it at load
    /// (`blam_sim::objects::object_definitions_reach`).
    pub radius: f32,
    /// `try_to_render_blurry_shadow` (X `0x82735790`) takes this caster:
    /// `lightmap shadow mode` `blur` on a definition with a model. It draws
    /// no map and no prism (module doc, "Blur path").
    pub blur: bool,
}

/// `try_to_render_blurry_shadow` (X `0x82735790`): the object definition's
/// `lightmap shadow mode` is 3 (`blur`) and its model reference is set; the
/// caller then skips the generate and apply (`render_third_person_shadows`,
/// X `0x82735130`).
pub fn reach_blurry_shadow(mode: LightmapShadowMode, has_model: bool) -> bool {
    mode == LightmapShadowMode::Blur && has_model
}

/// The model fields per object definition, read once.
#[derive(Debug, Clone, Copy)]
struct ModelShadow {
    fade_distance: f32,
    depth_bias: f32,
    slope_bias: f32,
    runtime_radius: f32,
}

/// `model_postprocess` (X `0x831E9CF8`) for the shadow biases, at run time:
/// a `shadow slope scale bias` of 0 takes 1.414 and a depth bias of 0.002;
/// otherwise the slope, stored in degrees (the field's unit, default 81), is
/// turned to radians (`× π / 180`), the value `set_z_buffer_mode(3)` hands
/// the device as its slope-scaled bias. `(depth, slope)`.
pub fn model_shadow_biases(slope_degrees: f32, depth: f32) -> (f32, f32) {
    if slope_degrees == 0.0 { (0.002, DEFAULT_SLOPE_BIAS) } else { (depth, slope_degrees * (std::f32::consts::PI / 180.0)) }
}

/// `model_postprocess_lod` (X `0x831EA968`) for the shadow fade distance:
/// with neither `disappear distance` nor `begin fade distance` set, the
/// disappear is `max(100 · runtime bounding radius, 25)` (2.5 with no
/// radius, the begin 2) and the begin 0.8 of it; with one set, the other
/// from it (begin 0.8 · disappear, disappear 1.2 · begin); a `shadow fade
/// distance` of 0 is 0.75 · begin.
pub fn model_shadow_fade_distance(disappear: f32, begin: f32, shadow: f32, runtime_radius: f32) -> f32 {
    const E: f32 = 0.000_1;
    let (has_begin, has_disappear) = (begin > E, disappear > E);
    let begin = match (has_begin, has_disappear) {
        (true, _) => begin,
        (false, true) => 0.8 * disappear,
        (false, false) if runtime_radius >= E => 0.8 * (100.0 * runtime_radius).max(25.0),
        (false, false) => 2.0,
    };
    if shadow <= E { begin * 0.75 } else { shadow }
}

/// The model's runtime bounding radius (`model_postprocess_bounding_sphere`,
/// X `0x831F0530`, M `0x140284710`): blam-sim's port, which reads the render
/// model's first compression bounds' sphere.
fn runtime_bounding_radius(p: &mut dyn TagProvider, model: &str) -> f32 {
    model_runtime_bounding_sphere(p, model).1
}

fn model_shadow(p: &mut dyn TagProvider, group: &str, path: &str) -> Option<ModelShadow> {
    let object = p.read_tag(group, path).ok()?;
    let holder = crate::app::model_preview::common::fields::object_block(&object, "model")?;
    let model = holder.read_tag_ref_path("model").filter(|s| !s.is_empty()).map(|s| strip_extension(s, "model"))?;
    drop(object);
    let tag = p.read_tag("model", &model).ok()?;
    let root = tag.root();
    let slope = root.read_real("shadow slope scale bias").unwrap_or(0.0);
    let (depth_bias, slope_bias) = model_shadow_biases(slope, root.read_real("shadow depth compare bias").unwrap_or(0.0));
    let disappear = root.read_real("disappear distance").unwrap_or(0.0);
    let begin = root.read_real("begin fade distance").unwrap_or(0.0);
    let shadow = root.read_real("shadow fade distance").unwrap_or(0.0);
    drop(tag);
    let radius = runtime_bounding_radius(p, &model);
    Some(ModelShadow { fade_distance: model_shadow_fade_distance(disappear, begin, shadow, radius), depth_bias, slope_bias, runtime_radius: radius })
}

/// Per object of `objects` (by index), its part in the shadows: who casts,
/// its model's fade distance and biases, and its root's shadow direction
/// from R-E's raw sample (`assembly.object_lights` by `Level::objects`).
pub fn reach_shadow_objects(objects: &Halo3LevelObjects, assembly: &ReachLevelAssembly, p: &mut dyn TagProvider, notes: &mut Vec<String>) -> Vec<ReachShadowObject> {
    let mut models: HashMap<u32, Option<ModelShadow>> = HashMap::new();
    let mut out = Vec::with_capacity(objects.objects.len());
    for (index, o) in objects.objects.iter().enumerate() {
        let definition = objects.definition_of(index);
        let casts = o.parent.is_none() && o.instance.is_some() && definition.is_some_and(|d| reach_casts(o.kind, d.lightmap_shadow_mode, d.does_not_cast_shadow));
        let model = match (casts, o.definition) {
            (true, Some(d)) => *models.entry(d).or_insert_with(|| {
                let tag = &objects.definitions[d as usize].tag;
                let read = model_shadow(p, &tag.group, &tag.path);
                if read.is_none() {
                    notes.push(format!("shadows: {}: no model shadow fields", tag.path));
                }
                read
            }),
            _ => None,
        };
        let root = objects.objects.get(o.root as usize).map_or(o.created, |r| r.created);
        let direction = assembly
            .object_lights
            .get(root as usize)
            .map_or([0.0, 0.0, -1.0], |light| reach_shadow_direction(&light.terms, assembly.analytical_light(light.analytical_light_index), o.sphere.center));
        let m = model.unwrap_or(ModelShadow { fade_distance: 0.0, depth_bias: DEFAULT_DEPTH_BIAS, slope_bias: DEFAULT_SLOPE_BIAS, runtime_radius: 0.0 });
        // `object_postprocess` (X `0x82CADB08`) takes the model's sphere for a
        // stored radius `<= 0`; once the objects read Reach's definitions
        // through it the sphere already holds it and this is a no-op.
        let radius = if o.sphere.radius > 0.0 { o.sphere.radius } else { m.runtime_radius };
        let blur = definition.is_some_and(|d| reach_blurry_shadow(d.lightmap_shadow_mode, model.is_some()));
        out.push(ReachShadowObject { casts: casts && model.is_some(), fade_distance: m.fade_distance, depth_bias: m.depth_bias, slope_bias: m.slope_bias, direction, radius, blur });
    }
    out
}

/// Object `index`'s box along `direction` (Halo 3's, over its family).
pub fn reach_caster_box(objects: &Halo3LevelObjects, index: usize, direction: [f32; 3], radius: f32) -> ShadowBox {
    let o = &objects.objects[index];
    let forward = normalize(direction);
    // The root's own sphere is `radius` (the starting radius); children add
    // theirs.
    let family: Vec<BoundingSphere> = objects.objects.iter().filter(|c| c.root as usize == index).map(|c| c.sphere).collect();
    let (rf, rp) = shadow_radii(o.sphere.center, forward, radius, &family);
    shadow_box(o.sphere.center, forward, rf, rp)
}

/// One caster this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ReachShadowCaster {
    pub object: u32,
    pub alpha: u8,
    pub resolution: f32,
    pub side: u32,
    pub filter: ReachShadowFilter,
}

/// This frame's casters and the settled scale.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReachShadowFrame {
    pub casters: Vec<ReachShadowCaster>,
    pub fade_scale: f32,
}

/// The casters `view` draws: visible casting roots whose alpha byte is over
/// 10 at the settled scale.
pub fn reach_shadow_casters(objects: &Halo3LevelObjects, shadow: &[ReachShadowObject], view: &View, settings: &ReachShadowSettings) -> ReachShadowFrame {
    if settings.max_casters == 0 {
        return ReachShadowFrame { casters: Vec::new(), fade_scale: 1.0 };
    }
    let planes = view.frustum();
    let candidates: Vec<usize> = objects
        .objects
        .iter()
        .enumerate()
        .filter(|(i, o)| {
            shadow.get(*i).is_some_and(|s| {
                let sphere = BoundingSphere { center: o.sphere.center, radius: s.radius };
                s.casts && o.fade.alpha(view, &sphere) > 0.0 && sphere_test(&planes, &sphere) != SphereTest::Outside
            })
        })
        .map(|(i, _)| i)
        .collect();
    let alpha_of = |index: usize, scale: f32| -> u8 {
        let o = &objects.objects[index];
        let distance = length(std::array::from_fn(|k| o.sphere.center[k] - view.position[k]));
        shadow_alpha_byte(distance, shadow[index].fade_distance, scale, 0.0)
    };
    let fade_scale = settle_fade_scale(settings.max_casters, 2000, |s| candidates.iter().filter(|&&i| alpha_of(i, s) > ALPHA_BYTE_MIN).count());
    let casters = candidates
        .iter()
        .filter_map(|&index| {
            let alpha = alpha_of(index, fade_scale);
            (alpha > ALPHA_BYTE_MIN).then(|| {
                let sphere = BoundingSphere { center: objects.objects[index].sphere.center, radius: shadow[index].radius };
                let resolution = shadow_resolution(view.sphere_pixels(&sphere), settings.quality_lod);
                ReachShadowCaster { object: index as u32, alpha, resolution, side: shadow_map_side(resolution), filter: shadow_filter(resolution, settings.cinematic) }
            })
        })
        .collect();
    ReachShadowFrame { casters, fade_scale }
}

/// A caster's per-draw values packed into its record's fade:
/// `(filter·4096 + side)·256 + alpha` (exact in an f32 below 2^24).
pub fn pack_caster(caster: &ReachShadowCaster) -> f32 {
    (((caster.filter as u32) * 4096 + caster.side) * 256 + u32::from(caster.alpha)) as f32
}

/// One mask texel after `darken` lands on `dst` (min blend over R and A,
/// `CHANNEL_TRANSFORM` applied, an 8-bit target clamping the source).
#[cfg(test)]
pub fn mask_after(dst: [f32; 2], darken: f32, channel: [f32; 4]) -> [f32; 2] {
    let r = (darken * channel[0] + channel[2]).clamp(0.0, 1.0);
    let a = (darken * channel[1] + channel[3]).clamp(0.0, 1.0);
    [dst[0].min(r), dst[1].min(a)]
}

/// What the apply writes into the mask instead of its shadow (a test's
/// probe of where the pass lands; never set outside tests). Each writes 0
/// (R and A, min blend) where its condition holds and leaves the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowProbe {
    /// The shadow.
    Off = 0,
    /// Every fragment the prism rasterizes (before the depth read).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Cover = 1,
    /// Fragments over scene depth (past the sky discard).
    #[allow(dead_code)]
    Receivers = 2,
    /// Receivers inside the box (the shadow camera's `[-1, 1]² × [0, 1]`).
    #[allow(dead_code)]
    InBox = 3,
    /// The shadow with the comparison forced to "shadowed" (pc = 0): where
    /// alpha, falloff and the cosine leave any darkness.
    #[allow(dead_code)]
    ForcedShadow = 4,
    /// The comparison alone (R = A = pc, no darkness), inside the box.
    #[allow(dead_code)]
    Comparison = 5,
    /// Every receiver's reconstructed distance to the box centre / 10 wu
    /// (no box test): the darkest R × 10 / 255 is the nearest one.
    #[allow(dead_code)]
    Distance = 6,
}

// ---------------------------------------------------------------------------
// GPU

/// The executor's per-draw header (96 bytes) as the first members of a
/// WGSL block (as Halo 3's rig writes it).
pub(super) const DRAW_HEADER_WGSL: &str = "    view_proj: mat4x4<f32>,\n    eye: vec4<f32>,\n    params: vec4<f32>,\n";

/// The instance records (group 3) and the renderer's clip rule.
pub(super) const RECORDS_WGSL: &str = r"
struct Record {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    fade: vec4<f32>,
    ids: vec4<u32>,
};
@group(3) @binding(0) var<storage, read> records: array<Record>;

fn place(r: Record, p: vec3<f32>) -> vec3<f32> {
    let q = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r.row0, q), dot(r.row1, q), dot(r.row2, q));
}

fn to_clip(c: vec4<f32>) -> vec4<f32> {
    var o = c;
    if (draw.params.x > 0.5) {
        o.z = (o.z + o.w) * 0.5;
    }
    o.y = -o.y;
    return o;
}
";

/// A pixel's world position from the scene depth (`draw.inverse_view_proj`).
pub(super) const WORLD_AT_WGSL: &str = r"
fn world_at(frag: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec2<f32>(frag.x / draw.params.y * 2.0 - 1.0, frag.y / draw.params.z * 2.0 - 1.0);
    var z = d;
    if (draw.params.x > 0.5) {
        z = d * 2.0 - 1.0;
    }
    let h = draw.inverse_view_proj * vec4<f32>(ndc, z, 1.0);
    return h.xyz / h.w;
}
";

pub(super) fn block(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub(super) fn mat4_floats(m: &Mat4) -> impl Iterator<Item = f32> + '_ {
    m.iter().flatten().copied()
}

pub(super) fn wgsl_stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() }
}

/// `shadow_apply*.hlsl`'s `default_ps` in WGSL (see the module doc).
pub fn shadow_apply_source() -> String {
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    inverse_view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // SHADOW_DIRECTION_WORLDSPACE: toward the light.
    toward_light: vec4<f32>,
    // CHANNEL_TRANSFORM.
    channel: vec4<f32>,
    // x: a test's `ShadowProbe` (0 = the shadow); yzw: the box centre.
    probe: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var shadow_map: texture_2d<f32>;
@group(1) @binding(4) var normal_buffer: texture_2d<f32>;
{RECORDS_WGSL}
{WORLD_AT_WGSL}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) packed: f32,
}};

@vertex
fn vs_apply(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    let r = records[i];
    var out: VsOut;
    out.clip = to_clip(draw.view_proj * vec4<f32>(place(r, position), 1.0));
    out.packed = r.fade.x;
    return out;
}}

fn tap(p: vec2<f32>, o: vec2<f32>, side: f32) -> f32 {{
    let t = clamp(floor(p + o), vec2<f32>(0.0), vec2<f32>(side - 1.0));
    return textureLoad(shadow_map, vec2<i32>(t), 0).r;
}}

// The kit's `step(z, stored)`, reversed depth (nearer the light is
// greater): lit where the map is no nearer than the receiver; bias 0
// (FASTER_SHADOWS).
fn lit(stored: f32, receiver: f32) -> f32 {{
    return select(0.0, 1.0, stored <= receiver);
}}

// `sample_percentage_closer_point`.
fn closer_point(p: vec2<f32>, z: f32, side: f32) -> f32 {{
    return lit(tap(p, vec2<f32>(0.0), side), z);
}}

// `sample_percentage_closer_PCF_3x3_block` with BILINEAR_SHADOWS.
fn closer_bilinear(p: vec2<f32>, z: f32, side: f32) -> f32 {{
    let b = fract(p);
    let c = vec2<f32>(1.0) - b;
    let s = c.x * c.y * lit(tap(p, vec2<f32>(-1.0, -1.0), side), z)
        + c.y * lit(tap(p, vec2<f32>(0.0, -1.0), side), z)
        + b.x * c.y * lit(tap(p, vec2<f32>(1.0, -1.0), side), z)
        + c.x * lit(tap(p, vec2<f32>(-1.0, 0.0), side), z)
        + lit(tap(p, vec2<f32>(0.0, 0.0), side), z)
        + b.x * lit(tap(p, vec2<f32>(1.0, 0.0), side), z)
        + c.x * b.y * lit(tap(p, vec2<f32>(-1.0, 1.0), side), z)
        + b.y * lit(tap(p, vec2<f32>(0.0, 1.0), side), z)
        + b.x * b.y * lit(tap(p, vec2<f32>(1.0, 1.0), side), z);
    return s * 0.25;
}}

// `sample_percentage_closer_PCF_5x5_block_predicated`: 4×4 points, a 3×3
// bilinear.
fn closer_fancy(p: vec2<f32>, z: f32, side: f32) -> f32 {{
    let b = fract(p + vec2<f32>(0.5));
    let c = vec2<f32>(1.0) - b;
    var offsets = array<f32, 4>(-1.5, -0.5, 0.5, 1.5);
    var columns = array<f32, 4>(c.x, 1.0, 1.0, b.x);
    var rows = array<f32, 4>(c.y, 1.0, 1.0, b.y);
    var s = 0.0;
    for (var row = 0; row < 4; row = row + 1) {{
        for (var column = 0; column < 4; column = column + 1) {{
            s = s + columns[column] * rows[row] * lit(tap(p, vec2<f32>(offsets[column], offsets[row]), side), z);
        }}
    }}
    return s / 9.0;
}}

fn closer(p: vec2<f32>, z: f32, side: f32, quality: f32) -> f32 {{
    if (quality > 1.5) {{
        return closer_fancy(p, z, side);
    }} else if (quality > 0.5) {{
        return closer_bilinear(p, z, side);
    }}
    return closer_point(p, z, side);
}}

fn probe_is(mode: f32) -> bool {{
    return abs(draw.probe.x - mode) < 0.5;
}}

@fragment
fn fs_apply(i: VsOut) -> @location(0) vec4<f32> {{
    if (probe_is(1.0)) {{
        return vec4<f32>(0.0);
    }}
    let pix = vec2<i32>(i.clip.xy);
    let d = textureLoad(zbuffer, pix, 0).r;
    if (d <= 0.0) {{
        discard;
    }}
    if (probe_is(2.0)) {{
        return vec4<f32>(0.0);
    }}
    let alpha_byte = i.packed - floor(i.packed / 256.0) * 256.0;
    let rest = floor(i.packed / 256.0);
    let quality = floor(rest / 4096.0);
    let side = rest - quality * 4096.0;
    let alpha = alpha_byte / 255.0;
    let w = world_at(i.clip.xy, d);
    let s = draw.shadow_view_proj * vec4<f32>(w, 1.0);
    let q = s.xyz / s.w;
    if (probe_is(6.0)) {{
        let r = clamp(length(w - draw.probe.yzw) / 10.0, 0.0, 1.0);
        return vec4<f32>(r, 0.0, 0.0, r);
    }}
    // The box's six clip planes: the shadow camera's [-1, 1]² × [0, 1].
    let inside = all(abs(q.xy) <= vec2<f32>(1.0)) && q.z >= 0.0 && q.z <= 1.0;
    if (!inside) {{
        discard;
    }}
    if (probe_is(3.0)) {{
        return vec4<f32>(0.0);
    }}
    let p = (q.xy + vec2<f32>(1.0)) * 0.5 * side;
    if (probe_is(5.0)) {{
        let c = closer(p, q.z, side, quality);
        return vec4<f32>(c, 0.0, 0.0, c);
    }}
    let n = textureLoad(normal_buffer, pix, 0).xyz * 2.0 - 1.0;
    let cosine = dot(n, draw.toward_light.xyz);
    // The kit's z runs 0 at the light's end to 1 at the far end.
    var falloff = clamp((1.0 - q.z) * 2.0 - 1.0, 0.0, 1.0);
    falloff = falloff * falloff;
    let cosine_falloff = clamp(0.65 + cosine * 5.0, 0.0, 1.0);
    let darkness = alpha * (1.0 - falloff * falloff) * cosine_falloff;
    var darken = 1.0;
    if (darkness > 0.001) {{
        var pc = closer(p, q.z, side, quality);
        if (probe_is(4.0)) {{
            pc = 0.0;
        }}
        darken = clamp(1.01 - darkness + pc * darkness, 0.0, 1.0);
        darken = darken * darken;
    }}
    let ch = draw.channel;
    return vec4<f32>(darken * ch.x + ch.z, 0.0, 0.0, darken * ch.y + ch.w);
}}
"
    )
}

/// Blend 17 (min, one, one, colour and alpha), colour writes 9 (R, A), no
/// depth; back faces, so an eye inside the prism still covers it.
pub fn shadow_apply_state() -> PassState {
    let min = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Min };
    let mut state = PassState { depth_write: false, cull: CullKey::FRONT, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: min, alpha: min }))) };
    state.write_mask = [(wgpu::ColorWrites::RED | wgpu::ColorWrites::ALPHA).bits() as u8, 0, 0, 0];
    state
}

/// The generate pass at a caster's biases: depth only, back faces culled
/// (the GL preview's), the constant in D24 units and both negated (reversed
/// depth).
pub fn shadow_generate_state(depth_bias: f32, slope_bias: f32) -> PassState {
    PassState { depth_write: true, cull: CullKey::BACK, bias: DepthBiasKey::new(-(depth_bias * D24_UNIT) as i32, -slope_bias), ..PassState::default() }
}

/// The frame targets the shadows read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowTargets {
    pub depth: TargetRef,
    pub normal: TargetRef,
    pub mask: TargetRef,
    pub map: TargetRef,
}

impl ShadowTargets {
    /// The map's description (appended to the frame at `map`).
    pub fn map_desc() -> TargetDesc {
        TargetDesc { name: "reach shadow map", format: MAP_FORMAT, size: Some([MAP_SIDE; 2]) }
    }
}

/// One object's prism pass.
pub struct ShadowApplyMaterial {
    shadow_view_proj: Mat4,
    toward_light: [f32; 3],
    channel: [f32; 4],
    /// The box centre (the distance probe's).
    center: [f32; 3],
    /// The level's [`ShadowProbe`], shared by every caster's material.
    probe: Arc<AtomicU32>,
    targets: ShadowTargets,
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl MaterialPasses for ShadowApplyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == APPLY).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: shadow_apply_state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        vec![MaterialTexture::frame(self.targets.depth, point), MaterialTexture::frame(self.targets.map, point), MaterialTexture::frame(self.targets.normal, point)]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let inverse = invert4(&draw.view.view_projection()).unwrap_or(MAT4_IDENTITY);
        let mut values: Vec<f32> = mat4_floats(&inverse).chain(mat4_floats(&self.shadow_view_proj)).collect();
        let t = self.toward_light;
        values.extend([t[0], t[1], t[2], 0.0]);
        values.extend(self.channel);
        let c = self.center;
        values.extend([self.probe.load(Ordering::Relaxed) as f32, c[0], c[1], c[2]]);
        block(&values)
    }
}

/// Counts of what the shadows built.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReachShadowStats {
    pub casting_objects: usize,
    pub mirrored_instances: usize,
    pub unmirrored: usize,
    /// Opaque parts that cast through their material's own alpha-tested
    /// `shadow_generate` (on the original mesh, with the parts whose
    /// material answers the generate entry depth only).
    pub own_shadow_parts: usize,
}

/// The level's shadows: mirrors and prisms in the scene, and what each
/// view's stages are made from.
pub struct ReachShadows {
    pub settings: ReachShadowSettings,
    pub objects: Halo3LevelObjects,
    pub shadow: Vec<ReachShadowObject>,
    pub targets: ShadowTargets,
    /// Object index → its mirror instances (scene indices).
    mirrors: HashMap<u32, Vec<u32>>,
    /// Object index → its prism instance and its box.
    prisms: HashMap<u32, (u32, ShadowBox)>,
    pub stats: ReachShadowStats,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    probe: Arc<AtomicU32>,
    /// Stage 7's SSAO ([`Self::with_ssao`]).
    pub ssao: Option<ReachSsao>,
    /// Whether stage 8 is drawn ([`Self::with_single_pass_apply`]).
    pub single_pass_apply: bool,
}

impl ReachShadows {
    /// Add mirrors of every object instance and a prism per casting object
    /// to `scene` (after the objects are placed). The level's turning
    /// devices (`devices`, by object index) cast posed each draw
    /// (`halo3::shadows::PosedShadowGenerate`); a mirror of an instance that
    /// moves ([`Scene::moving`]) moves with it.
    pub fn build(
        scene: &mut Scene,
        objects: Halo3LevelObjects,
        devices: Option<DeviceAnimations>,
        shadow: Vec<ReachShadowObject>,
        settings: ReachShadowSettings,
        targets: ShadowTargets,
    ) -> Self {
        let mut stats = ReachShadowStats::default();
        let mut casters = CasterMaterials::new(devices);
        let mut mirror_meshes: HashMap<(u32, bool), u32> = HashMap::new();
        let mut mirrors: HashMap<u32, Vec<u32>> = HashMap::new();
        let originals = scene.instances.len();
        for index in 0..originals {
            let instance = scene.instances[index].clone();
            if !instance.tags.intersects(DrawableTags::OBJECT) {
                continue;
            }
            let Picked::Object(object) = instance.pick.decode() else { continue };
            let Some(desc) = scene.meshes.get(instance.mesh.0 as usize).map(|m| m.desc.clone()) else { continue };
            // Parts whose material answers the generate entry cast through it
            // (`ReachMaterial::add_shadow_generate`: entry 10, which
            // `c_object_renderer::render_shadows_generate` reach_tag_test
            // 0x140883CF0 draws every caster part with; its alpha-tested
            // pixel stage where the method has one): the original mesh draws
            // them in the generate stage (its node maps key by that mesh; its
            // other parts answer no generate pass), the rest through the
            // shared depth-only material.
            let own = |p: &MeshPart| p.kind == PartKind::Opaque && scene.materials.get(p.material.0 as usize).is_some_and(|m| m.passes.pass(GENERATE, VertexKind::Skinned).is_some());
            let own_parts = desc.parts.iter().filter(|p| own(p)).count();
            let clipped = desc.parts.iter().filter(|p| own(p) && scene.materials.get(p.material.0 as usize).is_some_and(|m| casts_own_shadow(&*m.passes, VertexKind::Skinned))).count();
            let shared: Vec<MeshPart> = desc.parts.iter().filter(|p| p.kind == PartKind::Opaque && !own(p)).cloned().collect();
            if own_parts > 0 {
                stats.own_shadow_parts += clipped;
                scene.instances.push(Instance {
                    mesh: instance.mesh,
                    transform: instance.transform,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: instance.cluster,
                    tags: REACH_SHADOW_CASTER,
                    pick: instance.pick,
                });
                mirrors.entry(object).or_default().push((scene.instances.len() - 1) as u32);
                follow_moving(scene, index as u32);
            }
            if shared.is_empty() {
                stats.mirrored_instances += usize::from(own_parts > 0);
                continue;
            }
            let posed = casters.posed(instance.pick);
            let Some(material) = casters.material(&mut scene.materials, &desc.layout, posed) else {
                stats.unmirrored += 1;
                continue;
            };
            let mesh = *mirror_meshes.entry((instance.mesh.0, posed)).or_insert_with(|| {
                let parts: Vec<MeshPart> = shared.iter().map(|p| MeshPart { material: MaterialId(material), sort: None, ..p.clone() }).collect();
                scene.meshes.push(MeshEntry { desc: MeshDesc { layout: desc.layout.clone(), vertices: desc.vertices.clone(), indices: desc.indices.clone(), parts, streams: Vec::new(), bounds: desc.bounds } });
                (scene.meshes.len() - 1) as u32
            });
            scene.instances.push(Instance {
                mesh: MeshId(mesh),
                transform: instance.transform,
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: instance.cluster,
                tags: REACH_SHADOW_CASTER,
                pick: instance.pick,
            });
            mirrors.entry(object).or_default().push((scene.instances.len() - 1) as u32);
            follow_moving(scene, index as u32);
            stats.mirrored_instances += 1;
        }

        let probe = Arc::new(AtomicU32::new(ShadowProbe::Off as u32));
        let source: Arc<str> = Arc::from(shadow_apply_source());
        let prism = prism_mesh(MaterialId(0));
        let layout = prism.layout.id();
        let mut prisms = HashMap::new();
        for (index, s) in shadow.iter().enumerate() {
            if !s.casts {
                continue;
            }
            let bounds = reach_caster_box(&objects, index, s.direction, s.radius);
            scene.materials.push(MaterialEntry {
                passes: Arc::new(ShadowApplyMaterial {
                    shadow_view_proj: shadow_view(&bounds, MAP_SIDE).view_projection(),
                    toward_light: bounds.forward.map(|v| -v),
                    channel: settings.channel_transform,
                    center: bounds.center,
                    probe: probe.clone(),
                    targets,
                    layout,
                    vertex: wgsl_stage("reach shadow apply", &source, "vs_apply"),
                    fragment: wgsl_stage("reach shadow apply", &source, "fs_apply"),
                }),
            });
            let mut desc = prism.clone();
            desc.parts[0].material = MaterialId((scene.materials.len() - 1) as u32);
            scene.bounds = scene.bounds.union(desc.bounds);
            scene.meshes.push(MeshEntry { desc });
            scene.instances.push(Instance {
                mesh: MeshId((scene.meshes.len() - 1) as u32),
                transform: box_transform(&bounds),
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: objects.objects[index].cluster,
                tags: REACH_SHADOW_VOLUME,
                pick: PickId::new(PRISM_PICK_KIND, index as u32),
            });
            prisms.insert(index as u32, ((scene.instances.len() - 1) as u32, bounds));
        }
        stats.casting_objects = prisms.len();
        Self { settings, objects, shadow, targets, mirrors, prisms, stats, probe, ssao: None, single_pass_apply: false }
    }

    /// The SSAO passes after the casters at stage 7 (their targets must be in
    /// the frame: [`SsaoTargets::descs`]).
    pub fn with_ssao(mut self, ssao: Option<ReachSsao>) -> Self {
        self.ssao = ssao;
        self
    }

    /// Stage 8 from the next frame on (the frame must register
    /// [`single_pass_mask_apply_shader`]).
    pub fn with_single_pass_apply(mut self) -> Self {
        self.single_pass_apply = true;
        self
    }

    /// What every caster's apply writes from the next frame on (tests).
    #[cfg(test)]
    pub fn set_probe(&self, probe: ShadowProbe) {
        self.probe.store(probe as u32, Ordering::Relaxed);
    }

    /// Object `index`'s box, if it casts.
    #[cfg(test)]
    pub fn caster_box(&self, index: u32) -> Option<ShadowBox> {
        self.prisms.get(&index).map(|(_, b)| *b)
    }

    /// This view's casters.
    pub fn casters(&self, view: &View) -> ReachShadowFrame {
        reach_shadow_casters(&self.objects, &self.shadow, view, &self.settings)
    }

    /// The mirrors of caster `object`'s family (scene indices).
    pub fn family_mirrors(&self, object: u32) -> Vec<u32> {
        self.objects
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.root == object)
            .flat_map(|(i, _)| self.mirrors.get(&(i as u32)).into_iter().flatten().copied())
            .collect()
    }

    /// This view's stages at stage 7: per caster its map, then its prism
    /// into the mask; the SSAO's passes; stage 8 when enabled and anything
    /// wrote the mask.
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let frame = self.casters(view);
        let mut out = Vec::new();
        for caster in &frame.casters {
            // The blur path draws neither (its ambient apply is the module
            // doc's "not drawn").
            if self.shadow[caster.object as usize].blur {
                continue;
            }
            let Some(&(prism, bounds)) = self.prisms.get(&caster.object) else { continue };
            let family: Vec<(u32, f32)> = self.family_mirrors(caster.object).into_iter().map(|i| (i, 1.0)).collect();
            let s = self.shadow[caster.object as usize];
            out.push((ReachSlot::ShadowMask, generate_stage(self.targets.map, shadow_view(&bounds, caster.side), family, caster.side, shadow_generate_state(s.depth_bias, s.slope_bias))));
            out.push((ReachSlot::ShadowMask, apply_stage(self.targets.mask, view, vec![(prism, pack_caster(caster))])));
        }
        let written = !out.is_empty() || self.ssao.is_some();
        if let Some(ssao) = &self.ssao {
            out.extend(ssao.stages(view));
        }
        if self.single_pass_apply && written {
            out.push((ReachSlot::MaskApply, single_pass_mask_apply_stage(self.targets.mask)));
        }
        out
    }
}

/// A caster's depth into `target` from `view`, into a `side²` viewport.
pub fn generate_stage(target: TargetRef, mut view: View, visible: Vec<(u32, f32)>, side: u32, state: PassState) -> StageDesc {
    view.size = [side, side];
    StageDesc {
        name: "reach shadow generate",
        kind: StageKind::Draw,
        targets: TargetSet { color: Vec::new(), depth: Some(target), inputs: Vec::new() },
        clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
        select: Select { tags: REACH_SHADOW_CASTER, pass: PassFilter::Opaque },
        entry: GENERATE,
        order: DrawOrder::StateSorted,
        state_override: Some(state),
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: Some([0, 0, side, side]) })),
        ..StageDesc::default()
    }
}

/// A caster's prism into the mask, from the frame's view.
pub fn apply_stage(mask: TargetRef, view: &View, visible: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: "reach shadow apply",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![mask], depth: None, inputs: Vec::new() },
        select: Select { tags: REACH_SHADOW_VOLUME, pass: PassFilter::All },
        entry: APPLY,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

// ---------------------------------------------------------------------------
// The blur path's occlusion capsules (`render_ambient_apply`, X `0x82737810`).

/// One `occlusion spheres` element as `render_ambient_apply` packs it into
/// `occlusion_spheres` (two float4): the markers' midpoint and the element's
/// `radius`; the unit axis from marker 2 to marker 1 and half the markers'
/// distance (`normalize3d(p1 − p2) · 0.5`).
#[cfg(test)]
pub fn occlusion_capsule(p1: [f32; 3], p2: [f32; 3], radius: f32) -> [[f32; 4]; 2] {
    let axis: [f32; 3] = std::array::from_fn(|i| p1[i] - p2[i]);
    let half = length(axis) * 0.5;
    let unit = normalize(axis);
    [[(p1[0] + p2[0]) * 0.5, (p1[1] + p2[1]) * 0.5, (p1[2] + p2[2]) * 0.5, radius], [unit[0], unit[1], unit[2], half]]
}

/// `shadow_apply.hlsl`'s `albedo_ps` on the CPU: the darkening `darken`
/// (blend 10's source alpha over the static-lighting targets) at `world`
/// with normal `normal`, `toward_light` the shadow camera's −forward, at the
/// caster's shadow `alpha`.
#[cfg(test)]
pub fn occlusion_darken(capsules: &[[[f32; 4]; 2]], world: [f32; 3], normal: [f32; 3], toward_light: [f32; 3], alpha: f32) -> f32 {
    let mut percentage_closer = 1.0f32;
    for capsule in capsules.iter().take(20) {
        let centre = [capsule[0][0], capsule[0][1], capsule[0][2]];
        let axis = [capsule[1][0], capsule[1][1], capsule[1][2]];
        let (shorter, longer) = (capsule[0][3], capsule[1][3]);
        let to_pixel: [f32; 3] = std::array::from_fn(|i| centre[i] - world[i]);
        let distance = length(to_pixel);
        let across = [to_pixel[1] * toward_light[2] - to_pixel[2] * toward_light[1], to_pixel[2] * toward_light[0] - to_pixel[0] * toward_light[2], to_pixel[0] * toward_light[1] - to_pixel[1] * toward_light[0]];
        let across_length = length(across);
        let along = if across_length > 0.0 { (dot(across, axis) / across_length).abs() } else { 0.0 };
        let radius = shorter + (longer - shorter) * along;
        let darken = (1.0 - 0.3 * (across_length / radius).max(0.5)).clamp(0.0, 1.0);
        let direction = if distance > 0.0 { to_pixel.map(|v| v / distance) } else { to_pixel };
        let influence = (1.0 - 0.2 * distance / shorter).clamp(0.0, 1.0) * (-0.2 + 1.2 * dot(direction, toward_light)).clamp(0.0, 1.0);
        percentage_closer *= 1.0 - darken * influence;
    }
    let shadow_darkness = alpha * (0.6 + 0.4 * dot(normal, toward_light)).clamp(0.0, 1.0);
    if shadow_darkness > 0.001 {
        let d = (1.01 - shadow_darkness + percentage_closer * shadow_darkness).clamp(0.0, 1.0);
        d * d
    } else {
        1.0
    }
}

// ---------------------------------------------------------------------------
// Stage 7's SSAO: `c_render_ssao::render_ssao` (X `0x8278F410`, MCC M
// `0x1407FD180`).
//
// Runs when the scenario has a `global ssao` whose `ssao type` is not `off`
// and the throttle's `disable ssao` (bit 5) is clear. `s_ssao_definition::
// postprocess` (X `0x8278EE20`) builds six vectors at +64 the final pass
// reads as c116–c121 ([`ReachSsaoDefinition::runtime`]); c100 is
// `local_depth_constants` (the inverse-linear-depth pair, then `near clip`,
// `far clip`).
//
// MCC chooses by GPU vendor (`n4318`, the DXGI adapter's vendor id read at
// device creation, M `0x1407C6220`): on NVIDIA (0x10DE) 1–3 downsample steps
// (`round(height / 720)`), no mask, entry 26 (`static_nv_sh`); on every
// other vendor the 360's path. **The other-vendor path is ported** (it is
// the 360's):
//
// 1. explicit 98 entry `[downsample]` (`default`, the block downsample):
//    depth → half-size target, each texel four linear depths of its 2×2
//    block (`_surface_ssao_downsampled_depth4`, ½, X surface table init);
// 2. types 2 and 5: explicit 98 entry 1 (`albedo`, mask generate) → mask0
//    (½), entry 5 (`static_sh`, 2×2 max) → mask1 (¼), then entry 12
//    (`active_camo`, colour writes off) clips under 0.0012 and stamps the
//    stencil with mode 32 (always, replace, ref 0x80, write 0xF7);
// 3. explicit 154 entry `[type]` (type 2 → 5, `static_sh`, the predicated
//    64-sample HDAO) into the shadow mask: blend 17 (min), colour writes 9
//    (R, A), stencil mode 33 (MCC: less, ref 0x10, read 0xFF, pass zero,
//    write 0xF7: only stamped pixels and those an object (0x20) or decorator
//    (0xA0) stamped pass, and each passing pixel's stencil is cleared but
//    bit 3).
//
// Equivalences: the half-size targets are full-size frame targets drawn
// through a viewport over their top-left part (a frame target's size is
// fixed or the scene's); the HDAO's centre depth (`depth_sampler`, the full
// depth, linearised by the same formula) is read from the block downsample's
// texel for the pixel, the same value bit for bit, so the pass can test the
// stencil without sampling the depth it is attached to. Taps are MCC's
// (DX11 integer offsets, `int2(±D − 0.5)` truncated) on the texel
// `floor((x + 0.5) / 2)`.
//
// Not drawn: types 1, 3, 4 and 5, and the clover downsample (every kit
// definition is `hdao large 64 predicated` with `block downsample`); the
// NVIDIA path. Linear depths past 1e6 wu are clamped there (the level camera
// has no far plane; the far fade is 0 long before).

/// `ssao type`'s options.
pub const SSAO_TYPE_NAMES: [&str; 6] = ["off", "hdao large 32 sample", "hdao large 64 predicated", "hdao small 24 sample", "hdao screenshot", "debug mask"];
/// The type this port draws.
pub const SSAO_LARGE_64_PREDICATED: u8 = 2;
/// The SSAO passes' entry (each pass its own material, drawn by its stage's
/// visible set).
pub const SSAO: EntryName = EntryName("reach_ssao");
/// The stencil reference of the stamp (mode 32) and the HDAO (mode 33).
pub const SSAO_STAMP_REFERENCE: u32 = 0x80;
pub const SSAO_TEST_REFERENCE: u32 = 0x10;

/// `s_ssao_definition`'s authored fields.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachSsaoDefinition {
    /// `downsample`: 0 block, 1 clover.
    pub downsample: u8,
    /// `ssao type` (index into [`SSAO_TYPE_NAMES`]).
    pub kind: u8,
    pub hdao_ambient: f32,
    pub hdao_point: f32,
    pub sharp_ambient: f32,
    pub sharp_point: f32,
    pub max_intensity: f32,
    pub min_intensity: f32,
    pub falloff_width: f32,
    pub corner_scale: f32,
    pub corner_bias: f32,
    pub bounds_scale: f32,
    pub bounds_offset: f32,
    pub near_clip: f32,
    pub near_fade: f32,
    pub far_clip: f32,
    pub far_fade: f32,
}

impl ReachSsaoDefinition {
    /// The tag's fields, the enums by option name; `update_version`'s
    /// version-0 defaults (hdao ambient 1, hdao point 1, sharp ambient 0.2,
    /// sharp point 1).
    pub fn read(root: &blam_tags::TagStruct<'_>) -> Self {
        let real = |name: &str| root.read_real(name).unwrap_or(0.0);
        let option = |name: &str, names: &[&str]| root.read_enum_option(name).and_then(|o| names.iter().position(|n| *n == o)).unwrap_or(0) as u8;
        let mut out = Self {
            downsample: option("downsample", &["block downsample", "clover downsample"]),
            kind: option("ssao type", &SSAO_TYPE_NAMES),
            hdao_ambient: real("hdao ambient shadow"),
            hdao_point: real("hdao point shadow"),
            sharp_ambient: real("sharp ambient shadow"),
            sharp_point: real("sharp point shadow"),
            max_intensity: real("max intensity"),
            min_intensity: real("min intensity"),
            falloff_width: real("falloff width"),
            corner_scale: real("corner scale"),
            corner_bias: real("corner bias"),
            bounds_scale: real("bounds scale"),
            bounds_offset: real("bounds offset"),
            near_clip: real("near clip"),
            near_fade: real("near fade width"),
            far_clip: real("far clip"),
            far_fade: real("far fade width"),
        };
        if root.read_int_any("version").unwrap_or(0) == 0 {
            out.update_version();
        }
        out
    }

    /// `update_version` (X `0x8278ED30`) on a version-0 definition.
    pub fn update_version(&mut self) {
        self.hdao_ambient = 1.0;
        self.hdao_point = 1.0;
        self.sharp_ambient = 0.2;
        self.sharp_point = 1.0;
    }

    /// The samples the curve's sigma divides by (`postprocess`: type 1 32,
    /// 2 64, 3 24, else 1).
    pub fn sample_count(&self) -> f32 {
        match self.kind {
            1 => 32.0,
            2 => 64.0,
            3 => 24.0,
            _ => 1.0,
        }
    }

    /// `postprocess`' seven runtime vectors: corner, bounds, curve, fade,
    /// channel scale, channel offset (c116–c121), then the sharp shadows'
    /// channel transform (runtime data 7, `render_shadow_apply`'s
    /// `CHANNEL_TRANSFORM`).
    pub fn runtime(&self) -> [[f32; 4]; 7] {
        let n = self.sample_count();
        let range = self.max_intensity - self.min_intensity;
        let min = self.min_intensity;
        let near = 1.0 / self.near_fade.max(1e-4);
        let far = -1.0 / self.far_fade.max(1e-4);
        let falloff2 = self.falloff_width * self.falloff_width;
        [
            [-self.corner_scale, self.corner_bias + self.corner_scale * 2.0, -1.5 * self.corner_scale, self.corner_bias + self.corner_scale * 3.0],
            [self.bounds_scale, self.bounds_offset - self.bounds_scale, self.bounds_scale * 0.7, self.bounds_offset - self.bounds_scale * 0.7],
            [range, min, -1.0 / (falloff2 * n * n), -1.0 / falloff2],
            [near, -near * self.near_clip, far, -far * self.far_clip],
            [self.hdao_ambient * range, 0.0, 0.0, self.hdao_point * range],
            [1.0 - self.hdao_ambient + min * self.hdao_ambient, 0.0, 0.0, 1.0 - self.hdao_point + min * self.hdao_point],
            [self.sharp_ambient, self.sharp_point, 1.0 - self.sharp_ambient, 1.0 - self.sharp_point],
        ]
    }
}

/// `local_depth_constants.xy` for `view`: `1 / distance = x + depth · y`
/// (`render_ssao`: `1/far, (far − near)/(far·near)` for the float depth,
/// which at an infinite far plane is `0, 1/near`), read off a perspective
/// projection (clip w = −eye z); `None` for any other.
pub fn local_depth_constants(view: &View) -> Option<[f32; 2]> {
    let p = &view.projection;
    if (p[2][3] + 1.0).abs() > 1e-4 || p[3][3].abs() > 1e-4 || p[3][2].abs() < 1e-12 {
        return None;
    }
    Some(match view.depth {
        DepthConvention::Direct => [p[2][2] / p[3][2], 1.0 / p[3][2]],
        DepthConvention::GlFixup => [(p[2][2] - 1.0) / p[3][2], 2.0 / p[3][2]],
    })
}

/// `calc_occlusion_samples` (hdao): bounds × depression over four pairs.
#[cfg(test)]
pub fn hdao_occlusion_samples(d0: [f32; 4], d1: [f32; 4], center: f32, runtime: &[[f32; 4]; 7]) -> f32 {
    let (corner, bounds) = (runtime[0], runtime[1]);
    (0..4)
        .map(|i| {
            let b1 = (bounds[1] + d0[i] * (bounds[0] / center)).clamp(0.0, 1.0);
            let b2 = (bounds[1] + d1[i] * (bounds[0] / center)).clamp(0.0, 1.0);
            let depression = (corner[1] + (d0[i] + d1[i]) * (corner[0] / center)).clamp(0.0, 1.0);
            b1 * b2 * depression
        })
        .sum()
}

/// The predicated 64-sample HDAO's taps (MCC's integer offsets, module
/// section above): the first four pairs, then four more when the
/// occlusion so far is over 1.
#[cfg(test)]
pub const HDAO_PREDICATED_TAPS: [[[i32; 2]; 2]; 8] = [
    [[-4, -2], [3, 1]],
    [[-2, 3], [1, -4]],
    [[-2, -4], [1, 3]],
    [[-4, 1], [3, -2]],
    [[-1, -2], [0, 1]],
    [[-2, 0], [1, -1]],
    [[0, -3], [0, 2]],
    [[-3, 0], [2, 0]],
];

/// `hdao.hlsl`'s `static_sh_ps` on the CPU: `low` reads the half-size
/// target at a texel, `base` is the pixel's texel, `center` its linear depth.
#[cfg(test)]
pub fn hdao_predicated(low: impl Fn([i32; 2]) -> [f32; 4], base: [i32; 2], center: f32, runtime: &[[f32; 4]; 7]) -> [f32; 4] {
    let fade_params = runtime[3];
    let fade = (center * fade_params[0] + fade_params[1]).clamp(0.0, 1.0) * (center * fade_params[2] + fade_params[3]).clamp(0.0, 1.0);
    let pair = |taps: &[[i32; 2]; 2]| {
        let at = |o: [i32; 2]| low([base[0] + o[0], base[1] + o[1]]);
        hdao_occlusion_samples(at(taps[0]), at(taps[1]), center, runtime)
    };
    let mut occlusion: f32 = HDAO_PREDICATED_TAPS[..4].iter().map(pair).sum();
    if occlusion > 1.0 {
        occlusion += HDAO_PREDICATED_TAPS[4..].iter().map(pair).sum::<f32>();
    }
    let curve = (1.0 - fade).max((runtime[2][2] * occlusion * occlusion).exp2());
    std::array::from_fn(|i| runtime[5][i] + runtime[4][i] * curve)
}

/// The stencil modes the SSAO draws with, as MCC's table holds them (3-reach
/// appendix A): 32 the stamp, 33 the HDAO's test.
pub fn ssao_stencil_mode(mode: u8) -> StencilKey {
    let face = |compare, pass_op| wgpu::StencilFaceState { compare, fail_op: wgpu::StencilOperation::Keep, depth_fail_op: wgpu::StencilOperation::Keep, pass_op };
    let state = |compare, pass_op, read_mask, write_mask| {
        let f = face(compare, pass_op);
        StencilKey::new(&wgpu::StencilState { front: f, back: f, read_mask, write_mask })
    };
    match mode {
        32 => state(wgpu::CompareFunction::Always, wgpu::StencilOperation::Replace, 0x00, 0xF7),
        33 => state(wgpu::CompareFunction::Less, wgpu::StencilOperation::Zero, 0xFF, 0xF7),
        _ => StencilKey::NONE,
    }
}

/// The SSAO's targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SsaoTargets {
    pub depth: TargetRef,
    pub mask: TargetRef,
    /// The downsampled depth (its top-left half used).
    pub low: TargetRef,
    /// The mask generate's output (half).
    pub mask0: TargetRef,
    /// The max downsample's (quarter).
    pub mask1: TargetRef,
}

impl SsaoTargets {
    /// `low`, `mask0`, `mask1`'s descriptions, in that order (the caller
    /// appends them to the frame where its `low`.. refs point).
    pub fn descs() -> Vec<TargetDesc> {
        vec![
            TargetDesc { name: "reach ssao depth", format: wgpu::TextureFormat::Rgba32Float, size: None },
            TargetDesc { name: "reach ssao mask0", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
            TargetDesc { name: "reach ssao mask1", format: wgpu::TextureFormat::Rgba8Unorm, size: None },
        ]
    }
}

/// The SSAO's five passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsaoPass {
    Downsample,
    MaskGenerate,
    MaskMax,
    Stamp,
    Hdao,
}

impl SsaoPass {
    pub const ALL: [SsaoPass; 5] = [Self::Downsample, Self::MaskGenerate, Self::MaskMax, Self::Stamp, Self::Hdao];

    fn label(self) -> &'static str {
        match self {
            Self::Downsample => "reach ssao downsample",
            Self::MaskGenerate => "reach ssao mask generate",
            Self::MaskMax => "reach ssao mask max",
            Self::Stamp => "reach ssao stamp",
            Self::Hdao => "reach ssao hdao",
        }
    }

    /// The pass's state (module section above).
    pub fn state(self) -> PassState {
        let plain = PassState { depth_write: false, cull: CullKey::NONE, write_mask: [wgpu::ColorWrites::ALL.bits() as u8; 4], ..PassState::default() };
        let always = CompareKey::new(wgpu::CompareFunction::Always);
        match self {
            Self::Downsample | Self::MaskGenerate | Self::MaskMax => plain,
            Self::Stamp => PassState { depth_compare: always, stencil: ssao_stencil_mode(32), write_mask: [0; 4], ..plain },
            Self::Hdao => {
                let mut state = shadow_apply_state();
                state.cull = CullKey::NONE;
                state.depth_compare = always;
                state.stencil = ssao_stencil_mode(33);
                state
            }
        }
    }
}

const SSAO_HEADER_WGSL: &str = r"
    // c100: the linear-depth pair, near clip, far clip.
    depth_constants: vec4<f32>,
    corner: vec4<f32>,
    bounds: vec4<f32>,
    curve: vec4<f32>,
    fade: vec4<f32>,
    channel_scale: vec4<f32>,
    channel_offset: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
";

const SSAO_VERTEX_WGSL: &str = r"
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) fade: f32,
};

@vertex
fn vs_ssao(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(position.xy, 0.0, 1.0);
    out.fade = records[i].fade.x;
    return out;
}

fn half_last(dims: vec2<u32>) -> vec2<i32> {
    return max(vec2<i32>(dims) / 2, vec2<i32>(1)) - vec2<i32>(1);
}
";

const SSAO_DOWNSAMPLE_WGSL: &str = r"
@group(1) @binding(0) var zbuffer: texture_2d<f32>;

fn linear_depth(d: f32) -> f32 {
    return 1.0 / max(draw.depth_constants.x + d * draw.depth_constants.y, 1.0e-6);
}

fn depth_at(p: vec2<i32>, last: vec2<i32>) -> f32 {
    return linear_depth(textureLoad(zbuffer, clamp(p, vec2<i32>(0), last), 0).r);
}

// explicit 98 `default_ps`: the 2x2 block's depths, linear, packed.
@fragment
fn fs_ssao(i: VsOut) -> @location(0) vec4<f32> {
    let b = vec2<i32>(i.clip.xy) * 2;
    let last = vec2<i32>(textureDimensions(zbuffer)) - vec2<i32>(1);
    return vec4<f32>(depth_at(b, last), depth_at(b + vec2<i32>(1, 0), last), depth_at(b + vec2<i32>(0, 1), last), depth_at(b + vec2<i32>(1, 1), last));
}
";

const SSAO_MASK_GENERATE_WGSL: &str = r"
@group(1) @binding(0) var low: texture_2d<f32>;

fn at(p: vec2<i32>, last: vec2<i32>) -> vec4<f32> {
    return textureLoad(low, clamp(p, vec2<i32>(0), last), 0);
}

// explicit 98 `albedo_ps` (mask generate).
@fragment
fn fs_ssao(i: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(i.clip.xy);
    let last = half_last(textureDimensions(low));
    let d0 = at(p, last);
    let d1 = at(p + vec2<i32>(0, -1), last);
    let d2 = at(p + vec2<i32>(1, 0), last);
    let d3 = at(p + vec2<i32>(0, 1), last);
    let d4 = at(p + vec2<i32>(-1, 0), last);
    let zero = vec4<f32>(0.0);
    let one = vec4<f32>(1.0);
    let test = select(zero, one, d0 < vec4<f32>(draw.depth_constants.w)) * select(zero, one, d0 > vec4<f32>(draw.depth_constants.z));
    let depth_pass = clamp(dot(test, one), 0.0, 1.0);
    let ly = d0.zwxy + vec4<f32>(d1.zw, d3.xy) - 2.0 * d0;
    let lx = d0.yxwz + vec4<f32>(d4.yw, d2.xz) - 2.0 * d0.xzyw;
    let lyr = ly.xzyw;
    let g = sqrt(lx * lx + lyr * lyr) / d0;
    let negatives = clamp(select(zero, one, lx < zero) + select(zero, one, lyr < zero), zero, one);
    let amounts = clamp(30.0 * g - 225.0 * g * g, zero, one) * negatives;
    let a = depth_pass * max(max(amounts.x, amounts.y), max(amounts.z, amounts.w)) - 10.0 / 255.0;
    return vec4<f32>(a, a, a, 1.0);
}
";

const SSAO_MASK_MAX_WGSL: &str = r"
@group(1) @binding(0) var mask0: texture_2d<f32>;

fn at(p: vec2<i32>, last: vec2<i32>) -> f32 {
    return textureLoad(mask0, clamp(p, vec2<i32>(0), last), 0).r;
}

// explicit 98 `static_sh_ps`: the 2x2 maximum.
@fragment
fn fs_ssao(i: VsOut) -> @location(0) vec4<f32> {
    let b = vec2<i32>(i.clip.xy) * 2;
    let last = half_last(textureDimensions(mask0));
    let v = max(max(at(b, last), at(b + vec2<i32>(1, 0), last)), max(at(b + vec2<i32>(1, 1), last), at(b + vec2<i32>(0, 1), last)));
    return vec4<f32>(v);
}
";

const SSAO_STAMP_WGSL: &str = r"
@group(1) @binding(0) var mask1: texture_2d<f32>;

fn at(p: vec2<i32>, last: vec2<i32>) -> f32 {
    return textureLoad(mask1, clamp(p, vec2<i32>(0), last), 0).r;
}

// explicit 98 `active_camo_ps`: the quarter mask, bilinear at the pixel,
// killed under 0.0012; what survives stamps the stencil (mode 32).
@fragment
fn fs_ssao(i: VsOut) {
    let quarter = max(max(vec2<i32>(textureDimensions(mask1)) / 2, vec2<i32>(1)) / 2, vec2<i32>(1));
    let last = quarter - vec2<i32>(1);
    let t = i.clip.xy / 4.0 - vec2<f32>(0.5);
    let f0 = floor(t);
    let f = t - f0;
    let c = vec2<i32>(f0);
    let top = mix(at(c, last), at(c + vec2<i32>(1, 0), last), f.x);
    let bottom = mix(at(c + vec2<i32>(0, 1), last), at(c + vec2<i32>(1, 1), last), f.x);
    if (mix(top, bottom, f.y) - 0.0012 < 0.0) {
        discard;
    }
}
";

const SSAO_HDAO_WGSL: &str = r"
@group(1) @binding(0) var low: texture_2d<f32>;

fn at(p: vec2<i32>, last: vec2<i32>) -> vec4<f32> {
    return textureLoad(low, clamp(p, vec2<i32>(0), last), 0);
}

// `calc_occlusion_samples`.
fn occlusion(d0: vec4<f32>, d1: vec4<f32>, center: f32) -> f32 {
    let zero = vec4<f32>(0.0);
    let one = vec4<f32>(1.0);
    let b1 = clamp(vec4<f32>(draw.bounds.y) + d0 * (draw.bounds.x / center), zero, one);
    let b2 = clamp(vec4<f32>(draw.bounds.y) + d1 * (draw.bounds.x / center), zero, one);
    let depression = clamp(vec4<f32>(draw.corner.y) + (d0 + d1) * (draw.corner.x / center), zero, one);
    return dot(b1 * b2 * depression, one);
}

fn pair(b: vec2<i32>, last: vec2<i32>, center: f32, o0: vec2<i32>, o1: vec2<i32>) -> f32 {
    return occlusion(at(b + o0, last), at(b + o1, last), center);
}

// explicit 154 `static_sh_ps` (predicated 64 sample).
@fragment
fn fs_ssao(i: VsOut) -> @location(0) vec4<f32> {
    let p = vec2<i32>(i.clip.xy);
    let last = half_last(textureDimensions(low));
    let b = clamp(p / 2, vec2<i32>(0), last);
    let quad4 = at(b, last);
    var depths = array<f32, 4>(quad4.x, quad4.y, quad4.z, quad4.w);
    let center = depths[(p.x & 1) + 2 * (p.y & 1)];
    let fade = clamp(center * draw.fade.x + draw.fade.y, 0.0, 1.0) * clamp(center * draw.fade.z + draw.fade.w, 0.0, 1.0);
    var occ = pair(b, last, center, vec2<i32>(-4, -2), vec2<i32>(3, 1))
        + pair(b, last, center, vec2<i32>(-2, 3), vec2<i32>(1, -4))
        + pair(b, last, center, vec2<i32>(-2, -4), vec2<i32>(1, 3))
        + pair(b, last, center, vec2<i32>(-4, 1), vec2<i32>(3, -2));
    if (occ > 1.0) {
        occ = occ + pair(b, last, center, vec2<i32>(-1, -2), vec2<i32>(0, 1))
            + pair(b, last, center, vec2<i32>(-2, 0), vec2<i32>(1, -1))
            + pair(b, last, center, vec2<i32>(0, -3), vec2<i32>(0, 2))
            + pair(b, last, center, vec2<i32>(-3, 0), vec2<i32>(2, 0));
    }
    return draw.channel_offset + draw.channel_scale * max(1.0 - fade, exp2(draw.curve.z * occ * occ));
}
";

/// The WGSL of `pass` (vertex `vs_ssao`, fragment `fs_ssao`).
pub fn ssao_source(pass: SsaoPass) -> String {
    let body = match pass {
        SsaoPass::Downsample => SSAO_DOWNSAMPLE_WGSL,
        SsaoPass::MaskGenerate => SSAO_MASK_GENERATE_WGSL,
        SsaoPass::MaskMax => SSAO_MASK_MAX_WGSL,
        SsaoPass::Stamp => SSAO_STAMP_WGSL,
        SsaoPass::Hdao => SSAO_HDAO_WGSL,
    };
    format!("struct Draw {{\n{DRAW_HEADER_WGSL}{SSAO_HEADER_WGSL}{RECORDS_WGSL}{SSAO_VERTEX_WGSL}{body}")
}

/// One SSAO pass's material.
pub struct SsaoPassMaterial {
    pass: SsaoPass,
    input: TargetRef,
    runtime: [[f32; 4]; 7],
    clips: [f32; 2],
    layout: VertexLayoutId,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl SsaoPassMaterial {
    /// The block after the header for `view`: c100 then c116–c121.
    pub fn values(&self, view: &View) -> Vec<f32> {
        // A view no perspective describes reads depth 1 wu everywhere.
        let [x, y] = local_depth_constants(view).unwrap_or([1.0, 0.0]);
        let mut values = vec![x, y, self.clips[0], self.clips[1]];
        for row in &self.runtime[..6] {
            values.extend(row);
        }
        values
    }
}

impl MaterialPasses for SsaoPassMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SSAO).then(|| PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: self.layout, interface: None, state: self.pass.state() })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        vec![MaterialTexture::frame(self.input, SamplerState::point_clamp())]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        block(&self.values(draw.view))
    }
}

/// The level's SSAO: a full-screen triangle and material per pass.
pub struct ReachSsao {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub definition: ReachSsaoDefinition,
    pub targets: SsaoTargets,
    /// Per pass of [`SsaoPass::ALL`], its scene instance.
    pub instances: [u32; 5],
}

/// A size halved as the game's ½ surfaces are (at least 1).
fn half(size: [u32; 2]) -> [u32; 2] {
    [(size[0] / 2).max(1), (size[1] / 2).max(1)]
}

impl ReachSsao {
    /// The passes in `scene` for `settings`' definition, or why it draws
    /// nothing.
    pub fn build(scene: &mut Scene, settings: &ReachShadowSettings, targets: SsaoTargets) -> Result<Self, String> {
        let definition = settings.ssao.ok_or("no global ssao")?;
        if settings.disable_ssao {
            return Err("the throttle disables ssao".to_owned());
        }
        if definition.kind != SSAO_LARGE_64_PREDICATED {
            return Err(format!("ssao type {:?} not drawn (only {:?})", SSAO_TYPE_NAMES.get(usize::from(definition.kind)), SSAO_TYPE_NAMES[2]));
        }
        if definition.downsample != 0 {
            return Err("the clover downsample is not drawn".to_owned());
        }
        let runtime = definition.runtime();
        let mut instances = [0u32; 5];
        for (k, pass) in SsaoPass::ALL.into_iter().enumerate() {
            let source: Arc<str> = Arc::from(ssao_source(pass));
            let input = match pass {
                SsaoPass::Downsample => targets.depth,
                SsaoPass::MaskGenerate | SsaoPass::Hdao => targets.low,
                SsaoPass::MaskMax => targets.mask0,
                SsaoPass::Stamp => targets.mask1,
            };
            let mesh = super::lights::screen_triangle(MaterialId(scene.materials.len() as u32));
            scene.materials.push(MaterialEntry {
                passes: Arc::new(SsaoPassMaterial {
                    pass,
                    input,
                    runtime,
                    clips: [definition.near_clip, definition.far_clip],
                    layout: mesh.layout.id(),
                    vertex: wgsl_stage(pass.label(), &source, "vs_ssao"),
                    fragment: wgsl_stage(pass.label(), &source, "fs_ssao"),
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
                pick: PickId::new(SSAO_PICK_KIND, k as u32),
            });
            instances[k] = (scene.instances.len() - 1) as u32;
        }
        Ok(Self { definition, targets, instances })
    }

    /// `view`'s five stages, in order, at stage 7 (after the casters).
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let low = half(view.size);
        let quarter = half(low);
        let t = self.targets;
        let stage = |k: usize, color: Vec<TargetRef>, depth: Option<TargetRef>, size: [u32; 2], reference: u32| {
            let mut own = *view;
            own.size = size;
            let viewport = (size != view.size).then_some([0, 0, size[0], size[1]]);
            StageDesc {
                name: SsaoPass::ALL[k].label(),
                kind: StageKind::Draw,
                targets: TargetSet { color, depth, inputs: Vec::new() },
                select: Select { tags: DrawableTags::LIGHT_VOLUME, pass: PassFilter::All },
                entry: SSAO,
                order: DrawOrder::StateSorted,
                stencil_reference: reference,
                view: Some(Arc::new(StageView { view: own, visible: Some(VisibleSet { instances: vec![(self.instances[k], 1.0)], objects: Vec::new() }), viewport })),
                ..StageDesc::default()
            }
        };
        vec![
            (ReachSlot::ShadowMask, stage(0, vec![t.low], None, low, 0)),
            (ReachSlot::ShadowMask, stage(1, vec![t.mask0], None, low, 0)),
            (ReachSlot::ShadowMask, stage(2, vec![t.mask1], None, quarter, 0)),
            (ReachSlot::ShadowMask, stage(3, Vec::new(), Some(t.depth), view.size, SSAO_STAMP_REFERENCE)),
            (ReachSlot::ShadowMask, stage(4, vec![t.mask], Some(t.depth), view.size, SSAO_TEST_REFERENCE)),
        ]
    }
}

/// The pick kind of the SSAO's triangles.
const SSAO_PICK_KIND: u8 = 15;

// ---------------------------------------------------------------------------
// Stage 8: the mask onto the single-pass output
// (`c_player_view::apply_lightmap_shadows_to_single_pass`, X `0x8272E018`).
//
// Explicit 144 (`shadows\shadow_single_pass_apply.hlsl`) over the screen,
// skipped when nothing wrote the mask
// (`g_use_white_texture_as_shadow_mask_for_this_frame`): alpha blend 0, z
// off, stencil mode 26 (MCC: always, keep: no effect), colour writes 15, the
// mask (surface 2) and a copy of the accumulation (surface 30) point
// sampled: `image.rgb · dot(mask.ra, 0.5) · g_exposure.w`. At stage 8 the
// accumulation holds only what the single-pass stage drew (the rest is
// still black), so only single-pass output darkens. Here the copy is the
// target itself under a multiplying blend (`dst · src`, the same product);
// the alpha (`image.a / 256`) is not written: MCC's accumulation is
// R11G11B10F (1-reach §1.1), which has none.

/// The fragment entry of explicit 144's port.
pub const SINGLE_PASS_APPLY_ENTRY: &str = "fs_single_pass_apply";

/// Explicit 144's `default_ps`, `g_exposure.w` written in (1: `stops_
/// exposure`'s w at any stops).
pub fn single_pass_mask_apply_source() -> String {
    let exposure_w = crate::app::model_preview::gen3::exposure::stops_exposure(0.0)[3];
    format!(
        r"@group(0) @binding(0) var shadow_mask: texture_2d<f32>;

@fragment
fn {SINGLE_PASS_APPLY_ENTRY}(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
    let m = textureLoad(shadow_mask, vec2<i32>(frag.xy), 0);
    let darkness = dot(m.xw, vec2<f32>(0.5)) * {exposure_w:?};
    return vec4<f32>(darkness, darkness, darkness, 1.0);
}}
"
    )
}

/// The stage's fragment shader (the frame registers it).
pub fn single_pass_mask_apply_shader() -> ShaderStage {
    let source: Arc<str> = Arc::from(single_pass_mask_apply_source());
    wgsl_stage("reach shadow single pass apply", &source, SINGLE_PASS_APPLY_ENTRY)
}

/// `dst · src` on RGB, alpha kept and not written; no depth.
pub fn single_pass_mask_apply_state() -> PassState {
    let multiply = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Src, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let mut state = PassState { depth_write: false, cull: CullKey::NONE, ..PassState::blended(BlendKey::new(Some(wgpu::BlendState { color: multiply, alpha: keep }))) };
    state.write_mask = [wgpu::ColorWrites::COLOR.bits() as u8, 0, 0, 0];
    state
}

/// Stage 8 reading `mask` into the accumulation.
pub fn single_pass_mask_apply_stage(mask: TargetRef) -> StageDesc {
    StageDesc {
        name: "reach mask onto single pass",
        kind: StageKind::FullScreen(single_pass_mask_apply_shader().id()),
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: None, inputs: vec![mask] },
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        state_override: Some(single_pass_mask_apply_state()),
        ..StageDesc::default()
    }
}

/// One accumulation texel after stage 8 (the CPU reference).
#[cfg(test)]
pub fn single_pass_after(image: [f32; 3], mask: [f32; 4]) -> [f32; 3] {
    let darkness = (mask[0] + mask[3]) * 0.5 * crate::app::model_preview::gen3::exposure::stops_exposure(0.0)[3];
    image.map(|c| c * darkness)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::objects::casts_lightmap_shadow;

    /// Full inside the fade distance less its band, linear over
    /// `max(0.15·D, 2)`, gone past D; the camo term takes it out at 0.2; the
    /// byte truncates. Control: Halo 3's rule (7 radii past `reduce to L1`)
    /// gives another byte at the same distance.
    #[test]
    fn the_shadow_alpha_follows_reachs_fade() {
        // D = 20: band max(3, 2) = 3; full to 17, gone at 20.
        assert_eq!(shadow_alpha_byte(10.0, 20.0, 1.0, 0.0), 255);
        assert_eq!(shadow_alpha_byte(18.5, 20.0, 1.0, 0.0), 127);
        assert_eq!(shadow_alpha_byte(20.0, 20.0, 1.0, 0.0), 0);
        // D = 5: band 2 (0.75 is under it).
        assert_eq!(shadow_alpha_byte(4.0, 5.0, 1.0, 0.0), 127);
        // A smaller scale pulls it in.
        assert_eq!(shadow_alpha_byte(10.0, 20.0, 0.5, 0.0), 0);
        assert_eq!(shadow_alpha_byte(10.0, 20.0, 1.0, 0.2), 0, "5k saturates at 0.2");
        let halo3 = crate::app::model_preview::next::games::halo3::shadows::shadow_alpha(18.5, 1.0, 20.0, 1.0, 8.0);
        assert_ne!(halo3, shadow_alpha_byte(18.5, 20.0, 1.0, 0.0), "Halo 3's rule must disagree here");
        assert!(shadow_alpha_byte(19.9, 20.0, 1.0, 0.0) <= ALPHA_BYTE_MIN, "a sliver of fade is not drawn");
    }

    /// The kit's models leave `shadow fade distance` 0: the postprocess
    /// makes it 0.75 of the begin fade, itself rebuilt when unset (the
    /// control: the raw 0 casts nothing at any distance).
    #[test]
    fn an_unset_shadow_fade_distance_comes_from_the_lod() {
        assert_eq!(model_shadow_fade_distance(0.0, 75.0, 0.0, 1.0), 56.25, "the spartan: 0.75 · 75");
        assert!((model_shadow_fade_distance(100.0, 0.0, 0.0, 1.0) - 60.0).abs() < 1e-4, "begin 0.8 · disappear");
        assert!((model_shadow_fade_distance(0.0, 0.0, 0.0, 2.0) - 120.0).abs() < 1e-4, "0.75 · 0.8 · 100r");
        assert!((model_shadow_fade_distance(0.0, 0.0, 0.0, 0.1) - 15.0).abs() < 1e-4, "the 25 floor");
        assert_eq!(model_shadow_fade_distance(0.0, 0.0, 0.0, 0.0), 1.5);
        assert_eq!(model_shadow_fade_distance(0.0, 75.0, 30.0, 1.0), 30.0, "a set value stands");
        assert_eq!(shadow_alpha_byte(20.0, 0.0, 1.0, 0.0), 0, "the raw 0: the control");
        assert!(shadow_alpha_byte(20.0, model_shadow_fade_distance(0.0, 75.0, 0.0, 1.0), 1.0, 0.0) > ALPHA_BYTE_MIN);
    }

    /// The slope is stored in degrees and handed over in radians: the kit's 81
    /// is the engine's 1.414 (the control: the raw 81, 57 times the bias,
    /// pushed the caster's depth past its receivers).
    /// Kit: the spartans' and warthog's definitions store `bounding radius`
    /// 0 (the control); their models' runtime radius is the one
    /// `object_postprocess` (X `0x82CADB08`) puts in its place (values from
    /// the engine's formula over the same tags, in Python).
    #[test]
    fn a_zero_radius_takes_the_models_runtime_radius() {
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join("objects/characters/spartans/spartans.biped");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::HaloReach, &definitions);
        for (group, path, expected) in [("biped", "objects\\characters\\spartans\\spartans", 0.449_023), ("vehicle", "objects\\vehicles\\human\\warthog\\warthog", 1.183_607)] {
            let tag = provider.read_tag(group, path).expect("definition reads");
            let stored = blam_sim::geometry::geometry_sampling::object_struct(tag.root(), 0).and_then(|o| o.read_real("bounding radius"));
            drop(tag);
            let radius = runtime_bounding_radius(&mut provider, path);
            println!("{path}: stored {stored:?}, runtime {radius}");
            assert_eq!(stored, Some(0.0), "{path}: the tag stores 0");
            assert!((radius - expected).abs() < 1e-5, "{path}: {radius} vs {expected}");
        }
    }

    #[test]
    fn the_slope_bias_turns_from_degrees_to_radians() {
        let (depth, slope) = model_shadow_biases(81.0, 0.002);
        assert!((slope - 1.413_716_7).abs() < 1e-5 && depth == 0.002);
        assert_eq!(model_shadow_biases(0.0, 0.5), (0.002, DEFAULT_SLOPE_BIAS));
        assert_ne!(slope, 81.0, "the raw degrees: the control");
    }

    /// `default` casts for bipeds and vehicles only; the control: Halo 3's
    /// rule casts a weapon's.
    #[test]
    fn default_casts_for_units_only() {
        assert!(reach_casts(ObjectType::Biped, LightmapShadowMode::Default, false));
        assert!(reach_casts(ObjectType::Vehicle, LightmapShadowMode::Default, false));
        assert!(!reach_casts(ObjectType::Weapon, LightmapShadowMode::Default, false));
        assert!(casts_lightmap_shadow(ObjectType::Weapon, LightmapShadowMode::Default, false), "Halo 3's rule: the control");
        assert!(reach_casts(ObjectType::Scenery, LightmapShadowMode::Always, false));
        assert!(!reach_casts(ObjectType::SoundScenery, LightmapShadowMode::Blur, false));
        assert!(!reach_casts(ObjectType::Biped, LightmapShadowMode::Default, true));
        assert!(!reach_casts(ObjectType::Biped, LightmapShadowMode::Never, false));
    }

    /// Over budget the scale shrinks (never above 1, never below 1e-4);
    /// under it, it stays at 1. The control: Halo 3's settle grows past 1.
    #[test]
    fn the_budget_multiplies_the_scale_down() {
        assert_eq!(next_fade_scale(1.0, 11, 5), 0.9);
        assert_eq!(next_fade_scale(1.0, 6, 5), 0.985);
        assert_eq!(next_fade_scale(1.0, 2, 5), 1.0, "pinned to 1");
        assert_eq!(next_fade_scale(0.5, 2, 5), 0.505);
        assert_eq!(next_fade_scale(0.5, 4, 5), 0.5, "max − 1 holds");
        assert_eq!(next_fade_scale(SCALE_MIN, 100, 5), SCALE_MIN);
        let count = |s: f32| (1..=20).filter(|&d| (d as f32) < 10.0 * s).count();
        let s = settle_fade_scale(5, 2000, count);
        assert!(s < 1.0 && count(s) <= 5, "{} cast at {s}", count(s));
        let halo3 = crate::app::model_preview::next::games::halo3::shadows::settle_fade_scale(5, 1000, |s| (1..=20).filter(|&d| (d as f32) * s < 10.0).count());
        assert!(halo3 > 1.0, "Halo 3's scale divides: the control");
    }

    /// The side: 16..512, rounded up past itself to 8, doubled; the filter by
    /// the resolution, not the clamped side.
    #[test]
    fn the_side_and_filter_follow_the_resolution() {
        let res = |px: f32| shadow_resolution(px, 1.0);
        assert_eq!(shadow_map_side(res(200.0)), 208 * 2, "200 → ceil(201/8)·8 = 208");
        assert_eq!(shadow_map_side(res(400.0)), 408 * 2, "a multiple of 8 still moves up");
        assert_eq!(shadow_map_side(res(1.0)), 24 * 2, "the floor of 16 rounds to 24");
        assert_eq!(shadow_map_side(res(5000.0)), 512 * 2, "the ceiling");
        assert_eq!(shadow_filter(res(100.0), false), ReachShadowFilter::Point);
        assert_eq!(shadow_filter(res(300.0), false), ReachShadowFilter::Bilinear);
        assert_eq!(shadow_filter(res(5000.0), false), ReachShadowFilter::Fancy);
        assert_eq!(shadow_filter(res(10.0), true), ReachShadowFilter::Fancy);
        assert!((shadow_resolution(300.0, 0.5) - shadow_resolution(150.0, 1.0)).abs() < 1e-6, "the quality lod scales the pixels");
    }

    /// Lit from above by the sun alone, the shadow falls straight down; the
    /// lobes pull it; a dark sample falls back to down; a position light
    /// points from itself to the object.
    #[test]
    fn the_shadow_direction_weighs_the_light_and_lobes() {
        let mut terms: VmfTerms = [[0.0, 0.0, 1.0, 1.0], [0.0; 4], [1.0, 0.0, 0.0, 0.0], [0.0; 4]];
        let sun = AnalyticalLight { vector: [0.0, 0.0, 1.0], colour: [1.0; 3], directional: true };
        let d = reach_shadow_direction(&terms, Some(sun), [0.0; 3]);
        assert!((d[2] + 1.0).abs() < 1e-5, "{d:?}");
        terms[3] = [1.0, 1.0, 1.0, 0.0];
        let pulled = reach_shadow_direction(&terms, Some(sun), [0.0; 3]);
        assert!(pulled[0] < -0.5, "the second lobe along +x pulls it toward −x: {pulled:?}");
        assert_eq!(reach_shadow_direction(&[[0.0; 4]; 4], None, [0.0; 3]), [0.0, 0.0, -1.0]);
        let lamp = AnalyticalLight { vector: [0.0, 0.0, 10.0], colour: [1.0; 3], directional: false };
        let under = reach_shadow_direction(&[[0.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0; 4], [0.0; 4]], Some(lamp), [0.0, 0.0, 2.0]);
        assert!((under[2] + 1.0).abs() < 1e-5, "{under:?}");
    }

    /// The default transform keeps the analytical mask whole and floors the
    /// lobe at 0.2; a `global ssao` takes its sharp shadows; overlapping
    /// casters keep the darker (min). Control: a plain overwrite would let
    /// the second, lighter caster win.
    #[test]
    fn the_mask_takes_the_channel_transform_and_the_minimum() {
        let one = mask_after([1.0, 1.0], 0.0, DEFAULT_CHANNEL_TRANSFORM);
        assert_eq!(one, [0.2, 1.0]);
        let ssao = ssao_channel_transform(1, 0.6, 0.9);
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(close(ssao, [0.6, 0.9, 0.4, 0.1]), "{ssao:?}");
        let dark = mask_after([1.0, 1.0], 0.0, ssao);
        assert!((dark[0] - 0.4).abs() < 1e-6 && (dark[1] - 0.1).abs() < 1e-5);
        assert!(close(ssao_channel_transform(0, 0.6, 0.9), [0.2, 1.0, 0.8, 0.0]), "version 0 takes update_version's");
        let both = mask_after(mask_after([1.0, 1.0], 0.25, ssao), 0.9, ssao);
        let overwrite = mask_after([1.0, 1.0], 0.9, ssao);
        assert!(both[0] < overwrite[0], "min keeps the first caster's shadow");
    }

    /// The packed record decodes as the shader reads it.
    #[test]
    fn a_caster_packs_into_its_fade() {
        let c = ReachShadowCaster { object: 0, alpha: 200, resolution: 1.2, side: 1024, filter: ReachShadowFilter::Fancy };
        let v = pack_caster(&c);
        let alpha = v - (v / 256.0).floor() * 256.0;
        let rest = (v / 256.0).floor();
        let filter = (rest / 4096.0).floor();
        assert_eq!((alpha, rest - filter * 4096.0, filter), (200.0, 1024.0, 2.0));
    }

    /// The apply's WGSL validates; its state blends by min into R and A.
    #[test]
    fn the_apply_validates_and_blends_by_min() {
        let source = shadow_apply_source();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).expect("valid");
        let state = shadow_apply_state();
        assert_eq!(state.write_mask[0], 9);
        assert!(!state.depth_write);
        assert_ne!(shadow_generate_state(0.002, 81.0), shadow_generate_state(DEFAULT_DEPTH_BIAS, DEFAULT_SLOPE_BIAS), "a model's biases change the pass");
    }

    fn heavy() -> ReachSsaoDefinition {
        // `globals\defaults\default_heavy.ssao_definition` (blam-tag-shell).
        ReachSsaoDefinition {
            downsample: 0,
            kind: 2,
            hdao_ambient: 1.0,
            hdao_point: 0.4,
            sharp_ambient: 0.2,
            sharp_point: 1.0,
            max_intensity: 1.0,
            min_intensity: 0.1,
            falloff_width: 0.15,
            corner_scale: 50.0,
            corner_bias: -0.1,
            bounds_scale: 20.0,
            bounds_offset: 1.1,
            near_clip: -1.0,
            near_fade: 2.0,
            far_clip: 125.0,
            far_fade: 50.0,
        }
    }

    fn close4(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    /// `postprocess`' vectors for the kit's heavy definition, by hand from
    /// X `0x8278EE20`; the control: the same definition as type 1 (32
    /// samples) has another sigma, and version 0 replaces the four shadows.
    #[test]
    fn ssao_runtime_follows_the_postprocess() {
        let r = heavy().runtime();
        assert!(close4(r[0], [-50.0, 99.9, -75.0, 149.9]), "{:?}", r[0]);
        assert!(close4(r[1], [20.0, -18.9, 14.0, -12.9]), "{:?}", r[1]);
        assert!(close4(r[2], [0.9, 0.1, -1.0 / (0.0225 * 4096.0), -1.0 / 0.0225]), "{:?}", r[2]);
        assert!(close4(r[3], [0.5, 0.5, -0.02, 2.5]), "{:?}", r[3]);
        assert!(close4(r[4], [0.9, 0.0, 0.0, 0.36]), "{:?}", r[4]);
        assert!(close4(r[5], [0.1, 0.0, 0.0, 0.64]), "{:?}", r[5]);
        assert!(close4(r[6], ssao_channel_transform(1, 0.2, 1.0)), "runtime data 7 is the sharp transform");
        let large32 = ReachSsaoDefinition { kind: 1, ..heavy() };
        assert_ne!(large32.runtime()[2][2], r[2][2], "the sample count is in the sigma: the control");
        let mut old = heavy();
        old.update_version();
        assert_eq!((old.hdao_point, old.sharp_ambient), (1.0, 0.2));
    }

    /// The linear-depth pair inverts the level camera's depth (control: read
    /// as the GL convention it misses).
    #[test]
    fn local_depth_constants_recover_the_distance() {
        use crate::app::model_preview::next::camera::projection::{look_along, reversed_infinite_projection};
        let mut view = View {
            position: [0.0; 3],
            view: look_along([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 1.5, 0.05),
            size: [64, 64],
            forward: [1.0, 0.0, 0.0],
            depth: DepthConvention::Direct,
        };
        let clip = view.clip([7.0, 0.3, -0.2]);
        let depth = clip[2] / clip[3];
        let [x, y] = local_depth_constants(&view).expect("a perspective");
        assert!((1.0 / (x + depth * y) - 7.0).abs() < 1e-3);
        view.depth = DepthConvention::GlFixup;
        let [x, y] = local_depth_constants(&view).expect("a perspective");
        assert!((1.0 / (x + depth * y) - 7.0).abs() > 0.1, "the wrong convention: the control");
    }

    /// A flat floor is unoccluded (mask 1); a concave corner darkens it; the
    /// controls: the same corner convex, and the corner past the far clip,
    /// stay at 1.
    #[test]
    fn hdao_darkens_corners_only() {
        let r = heavy().runtime();
        let flat = hdao_predicated(|_| [10.0; 4], [8, 8], 10.0, &r);
        assert!((flat[0] - 1.0).abs() < 1e-5 && (flat[3] - 1.0).abs() < 1e-5, "{flat:?}");
        let corner = hdao_predicated(|p| if p == [8, 8] { [10.0; 4] } else { [9.9; 4] }, [8, 8], 10.0, &r);
        assert!(corner[0] < 0.5 && corner[3] < flat[3], "{corner:?}");
        let convex = hdao_predicated(|p| if p == [8, 8] { [10.0; 4] } else { [10.1; 4] }, [8, 8], 10.0, &r);
        assert!((convex[0] - 1.0).abs() < 1e-5, "convex: the control {convex:?}");
        let far = hdao_predicated(|_| [199.0; 4], [8, 8], 200.0, &r);
        assert!((far[0] - 1.0).abs() < 1e-5, "past the far clip the fade removes it");
    }

    /// MCC's modes 32 and 33: the stamp sets 0x80 (bit 3 kept), the test
    /// passes stamped pixels and clears them; an unstamped structure pixel
    /// fails (the control), an object's (0x20) passes.
    #[test]
    fn the_ssao_stencil_follows_mccs_modes() {
        fn passes(key: StencilKey, reference: u32, stored: u32) -> bool {
            let s = key.state();
            let (r, v) = (reference & s.read_mask, stored & s.read_mask);
            match s.front.compare {
                wgpu::CompareFunction::Always => true,
                wgpu::CompareFunction::Less => r < v,
                other => panic!("{other:?}"),
            }
        }
        fn write(key: StencilKey, reference: u32, stored: u32) -> u32 {
            let s = key.state();
            let value = match s.front.pass_op {
                wgpu::StencilOperation::Replace => reference,
                wgpu::StencilOperation::Zero => 0,
                _ => return stored,
            };
            (stored & !s.write_mask) | (value & s.write_mask)
        }
        let (stamp, test) = (ssao_stencil_mode(32), ssao_stencil_mode(33));
        let stamped = write(stamp, SSAO_STAMP_REFERENCE, 0x08);
        assert_eq!(stamped, 0x88);
        assert!(passes(test, SSAO_TEST_REFERENCE, stamped));
        assert_eq!(write(test, SSAO_TEST_REFERENCE, stamped), 0x08, "cleared but bit 3");
        assert!(!passes(test, SSAO_TEST_REFERENCE, 0), "unstamped structure: the control");
        assert!(passes(test, SSAO_TEST_REFERENCE, 0x20), "an object's stamp passes");
        assert_eq!(SsaoPass::Stamp.state().write_mask, [0; 4]);
        assert_eq!(SsaoPass::Hdao.state().write_mask[0], 9, "R and A");
    }

    /// Every SSAO pass and stage 8 validate in naga.
    #[test]
    fn the_ssao_and_stage_eight_wgsl_validate() {
        let validate = |source: &str| {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&module).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
        };
        for pass in SsaoPass::ALL {
            validate(&ssao_source(pass));
        }
        validate(&single_pass_mask_apply_source());
    }

    /// Stage 8: the accumulation times `dot(mask.ra, 0.5)`, alpha untouched;
    /// the control: an overwrite state is another state.
    #[test]
    fn stage_eight_multiplies_the_single_pass_output() {
        let after = single_pass_after([1.0, 0.5, 0.25], [0.2, 1.0, 1.0, 0.6]);
        assert!(after.iter().zip([0.4, 0.2, 0.1]).all(|(a, b)| (a - b).abs() < 1e-6), "{after:?}");
        assert_eq!(single_pass_after([1.0; 3], [1.0; 4]), [1.0; 3], "a white mask changes nothing");
        let state = single_pass_mask_apply_state();
        assert_eq!(state.write_mask[0], 7);
        assert_ne!(state, PassState { depth_write: false, cull: CullKey::NONE, ..PassState::opaque() });
        let stage = single_pass_mask_apply_stage(TargetRef::Frame(2));
        assert_eq!((stage.targets.color.as_slice(), stage.targets.inputs.as_slice()), ([TargetRef::Hdr].as_slice(), [TargetRef::Frame(2)].as_slice()));
    }

    /// The SSAO needs a definition of the ported type, and the throttle's
    /// flag turns it off (the control: with neither refusal it builds five
    /// passes and five stages at stage 7, the HDAO last into the mask).
    #[test]
    fn ssao_builds_only_when_the_tags_say() {
        let targets = SsaoTargets { depth: TargetRef::Depth, mask: TargetRef::Frame(2), low: TargetRef::Frame(9), mask0: TargetRef::Frame(10), mask1: TargetRef::Frame(11) };
        let mut scene = Scene::default();
        assert!(ReachSsao::build(&mut scene, &ReachShadowSettings::default(), targets).is_err());
        let on = ReachShadowSettings { ssao: Some(heavy()), ..ReachShadowSettings::default() };
        assert!(ReachSsao::build(&mut scene, &ReachShadowSettings { disable_ssao: true, ..on }, targets).is_err());
        assert!(ReachSsao::build(&mut scene, &ReachShadowSettings { ssao: Some(ReachSsaoDefinition { kind: 3, ..heavy() }), ..on }, targets).is_err());
        let ssao = ReachSsao::build(&mut scene, &on, targets).expect("builds");
        assert_eq!(scene.instances.len(), 5);
        let view = View { size: [101, 57], ..View::default() };
        let stages = ssao.stages(&view);
        assert_eq!(stages.len(), 5);
        assert!(stages.iter().all(|(slot, _)| *slot == ReachSlot::ShadowMask));
        let viewport = |k: usize| stages[k].1.view.as_ref().and_then(|v| v.viewport);
        assert_eq!(viewport(0), Some([0, 0, 50, 28]));
        assert_eq!(viewport(2), Some([0, 0, 25, 14]));
        assert_eq!(viewport(4), None);
        assert_eq!(stages[4].1.targets.color, [TargetRef::Frame(2)]);
        assert_eq!(stages[4].1.stencil_reference, SSAO_TEST_REFERENCE);
    }

    /// Blur casters take no sharp shadow (control: `default` does); the
    /// capsule darkens what lies under it from the light and not what lies
    /// between it and the light (the control).
    #[test]
    fn the_blur_path_casts_no_sharp_shadow_and_capsules_darken_below() {
        assert!(reach_blurry_shadow(LightmapShadowMode::Blur, true));
        assert!(!reach_blurry_shadow(LightmapShadowMode::Blur, false));
        assert!(!reach_blurry_shadow(LightmapShadowMode::Default, true), "default: the control");
        let capsule = occlusion_capsule([0.5, 0.0, 1.0], [-0.5, 0.0, 1.0], 0.5);
        assert_eq!(capsule, [[0.0, 0.0, 1.0, 0.5], [1.0, 0.0, 0.0, 0.5]]);
        let up = [0.0, 0.0, 1.0];
        let below = occlusion_darken(&[capsule], [0.1, 0.0, 0.0], up, up, 1.0);
        assert!(below < 0.5, "{below}");
        let above = occlusion_darken(&[capsule], [0.1, 0.0, 2.0], up, up, 1.0);
        assert!((above - 1.0).abs() < 1e-6, "between it and the light: the control {above}");
    }

    /// Reach's object casters draw a part through its material's own
    /// `shadow_generate` where the method alpha-tests, as
    /// `c_object_renderer::render_shadows_generate` (reach_tag_test
    /// 0x140883CF0) draws pass 3, entry 10. With the kit: the yellow bush's
    /// leaves (`shader_foliage`, alpha-tested) have the pass, its pixel
    /// stage discarding, and their object's mirror is the original mesh,
    /// whose part answers the generate entry with it. The control, the
    /// warthog's body (alpha test off), casts depth only (its albedo
    /// vertex stage, no pixel stage: a full shadow) from its own mesh too.
    #[test]
    fn reach_alpha_tested_parts_cast_through_their_own_shadow_generate() {
        use super::super::materials::{ReachMaterial, ReachVertexSpec, reach_read_method};
        use super::super::shaders::ReachShaders;
        use crate::app::model_preview::data::RenderModelPreviewMaterial;
        use crate::app::model_preview::load::TagReader;
        use crate::app::model_preview::next::cache::shaders::StageSource;
        use crate::app::model_preview::next::camera::projection::DepthConvention;
        use crate::app::model_preview::next::scene::bounds::Aabb;
        use crate::app::model_preview::next::stages::TargetRef;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else {
            eprintln!("no Reach kit, skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        let mut shaders = ReachShaders::new(&source);
        let mut build = |path: &str, group: [u8; 4], extension: &str| -> Arc<ReachMaterial> {
            let wanted = RenderModelPreviewMaterial { shader_path: path.to_owned(), shader_group: u32::from_be_bytes(group), ..Default::default() };
            let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, &[wanted]).remove(0);
            let gen3 = resolved.gen3.unwrap_or_else(|| panic!("{path}: {:?}", resolved.error));
            let method = reach_read_method(&reader, path, extension, u32::from_be_bytes(group)).unwrap_or_else(|e| panic!("{path}: {e}"));
            Arc::new(ReachMaterial::new(&mut shaders, &method, gen3, DepthConvention::Direct, false).unwrap_or_else(|e| panic!("{path}: {e}")))
        };
        let leaf = build("objects\\props\\human\\foliage\\bush_yellow\\shaders\\bush_yellow", *b"rmfl", "shader_foliage");
        let solid = build("objects\\vehicles\\human\\warthog\\shaders\\warthog", *b"rmsh", "shader");
        let pass = leaf.pass(GENERATE, VertexKind::Skinned).expect("the leaves' own shadow pass");
        let fragment = pass.fragment.and_then(|id| leaf.stage(id)).expect("a pixel stage");
        let StageSource::Glsl { source: text, .. } = &fragment.source else { panic!("translated GLSL") };
        assert!(text.contains("discard"), "the leaves' shadow_generate alpha-tests");
        let depth_only = solid.pass(GENERATE, VertexKind::Skinned).expect("control: a depth-only generate pass");
        assert!(depth_only.fragment.is_none(), "control: alpha test off, no pixel stage");
        // Two objects, one part each.
        let layout = ReachVertexSpec::skinned().layout;
        let triangle = |material: u32| MeshDesc {
            layout: layout.clone(),
            vertices: Arc::from(vec![0u8; layout.stride as usize * 3]),
            indices: Arc::from(vec![0u32, 1, 2]),
            parts: vec![MeshPart { index_start: 0, index_count: 3, material: MaterialId(material), kind: PartKind::Opaque, sort: None }],
            streams: Vec::new(),
            bounds: Aabb::from_points([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        };
        let place = |mesh: u32, object: u32| Instance {
            mesh: MeshId(mesh),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(object),
        };
        let mut scene = Scene {
            meshes: vec![MeshEntry { desc: triangle(0) }, MeshEntry { desc: triangle(1) }],
            materials: vec![MaterialEntry { passes: leaf }, MaterialEntry { passes: solid }],
            instances: vec![place(0, 0), place(1, 1)],
            ..Scene::default()
        };
        let targets = ShadowTargets { depth: TargetRef::Depth, normal: TargetRef::Frame(0), mask: TargetRef::Frame(1), map: TargetRef::Frame(2) };
        let shadows = ReachShadows::build(&mut scene, Halo3LevelObjects::default(), None, Vec::new(), ReachShadowSettings::default(), targets);
        assert_eq!((shadows.stats.mirrored_instances, shadows.stats.own_shadow_parts), (2, 1), "two mirrored, one clipped");
        // Each object's mirror parts as the generate stage gathers them.
        let cast = |object: u32| -> Vec<(bool, bool)> {
            let mut out = Vec::new();
            for &i in &shadows.mirrors[&object] {
                let instance = &scene.instances[i as usize];
                let mesh = &scene.meshes[instance.mesh.0 as usize].desc;
                for part in &mesh.parts {
                    let vertex = crate::app::model_preview::next::stages::executor::vertex_kind(instance.tags);
                    let pass = scene.materials[part.material.0 as usize].passes.pass(GENERATE, vertex).expect("every mirror part answers the generate entry");
                    assert_eq!(pass.layout, mesh.layout_id(), "the mirror's layout is its pass's");
                    out.push((instance.mesh == MeshId(object), pass.fragment.is_some()));
                }
            }
            out
        };
        assert_eq!(cast(0), vec![(true, true)], "the leaves cast from their own mesh, clipped");
        assert_eq!(cast(1), vec![(true, false)], "control: the body casts whole, depth only, from its own mesh");
    }

    /// Reach's other casters of entry 10, with the kit: the object view's
    /// self shadow (`OBJECT_SHADOW_GENERATE`, `c_lightmap_shadows_view`'s
    /// generate) casts the bush's leaves through their own alpha-tested
    /// `shadow_generate` (a pixel stage that discards), and a re-render
    /// light's map takes a structure part of Forge World's pine through its
    /// own pass on the level vertex (`generate_shadow` draws the structure
    /// with entry 10). Controls: the warthog's body casts depth only in the
    /// object view; Forge World's rock, alpha test off, casts depth only on
    /// the level vertex; and the map's stage draws the generate entry over
    /// structure, instances and objects, not the sky.
    #[test]
    fn reach_the_object_view_and_light_maps_cast_through_the_own_shadow_generate() {
        use super::super::level::level_spec;
        use super::super::level_frame::ALBEDO;
        use super::super::lights::{RERENDER_SHADOW_TAGS, rerender_shadow_stage};
        use super::super::materials::{OBJECT_SHADOW_GENERATE, ReachMaterial, reach_read_method};
        use super::super::shaders::ReachShaders;
        use crate::app::model_preview::data::RenderModelPreviewMaterial;
        use crate::app::model_preview::load::TagReader;
        use crate::app::model_preview::next::cache::shaders::StageSource;
        use crate::app::model_preview::next::camera::projection::DepthConvention;
        use crate::app::model_preview::next::games::halo3::shaders::Halo3Vertex;
        let stage = rerender_shadow_stage(TargetRef::Frame(0), View::default());
        assert_eq!(stage.entry, GENERATE);
        assert!(stage.select.tags == RERENDER_SHADOW_TAGS && !RERENDER_SHADOW_TAGS.intersects(DrawableTags::SKY));
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::HaloReach) else {
            eprintln!("no Reach kit, skipped");
            return;
        };
        let reader = TagReader::new(&source);
        let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
        let mut shaders = ReachShaders::new(&source);
        let mut read = |path: &str, group: [u8; 4], extension: &str| {
            let wanted = RenderModelPreviewMaterial { shader_path: path.to_owned(), shader_group: u32::from_be_bytes(group), ..Default::default() };
            let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, &[wanted]).remove(0);
            let gen3 = resolved.gen3.unwrap_or_else(|| panic!("{path}: {:?}", resolved.error));
            let method = reach_read_method(&reader, path, extension, u32::from_be_bytes(group)).unwrap_or_else(|e| panic!("{path}: {e}"));
            (method, gen3)
        };
        let clips = |material: &ReachMaterial, entry| -> Option<bool> {
            let pass = material.pass(entry, VertexKind::Skinned)?;
            Some(pass.fragment.and_then(|id| material.stage(id)).is_some_and(|stage| matches!(&stage.source, StageSource::Glsl { source, .. } if source.contains("discard"))))
        };
        // The object view.
        let state = shadow_generate_state(0.0, 0.0);
        let (method, gen3) = read("objects\\props\\human\\foliage\\bush_yellow\\shaders\\bush_yellow", *b"rmfl", "shader_foliage");
        let mut leaves = ReachMaterial::new(&mut shaders, &method, gen3, DepthConvention::Direct, false).expect("the leaves build");
        assert!(leaves.add_object_shadow_generate(state.clone()), "the leaves cast in the object view");
        assert_eq!(clips(&leaves, OBJECT_SHADOW_GENERATE), Some(true), "the leaves' object-view caster alpha-tests");
        let (method, gen3) = read("objects\\vehicles\\human\\warthog\\shaders\\warthog", *b"rmsh", "shader");
        let mut body = ReachMaterial::new(&mut shaders, &method, gen3, DepthConvention::Direct, false).expect("the body builds");
        assert!(body.add_object_shadow_generate(state));
        assert_eq!(clips(&body, OBJECT_SHADOW_GENERATE), Some(false), "control: the body's caster is depth only");
        // A structure part on the level vertex.
        let spec = level_spec(Halo3Vertex::World);
        let mut level = |path: &str, group: [u8; 4], extension: &str| -> ReachMaterial {
            let (method, gen3) = read(path, group, extension);
            let definition = shaders.definition(&method.definition_path).expect("the definition reads");
            let mut made = ReachMaterial::with_entries(&mut shaders, &method, gen3, &[(ALBEDO, "albedo")], &spec, DepthConvention::Direct, true, None).expect("the albedo pass builds");
            assert!(made.add_shadow_generate(&mut shaders, &definition, &method, &spec, DepthConvention::Direct), "{path}: a generate pass");
            made
        };
        let pine = level("levels\\multi\\forge_halo\\shaders\\forge_pine_tree_foliage", *b"rmfl", "shader_foliage");
        assert_eq!(clips(&pine, GENERATE), Some(true), "the pine's light-map caster alpha-tests");
        let rock = level("levels\\multi\\forge_halo\\shaders\\forge_halo_arena_rock", *b"rmsh", "shader");
        assert_eq!(clips(&rock, GENERATE), Some(false), "control: the rock casts depth only");
    }
}
