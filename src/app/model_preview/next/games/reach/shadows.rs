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
//!   object draws are).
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
//! Not the game's: the blur path
//! (`try_to_render_blurry_shadow`) is not drawn; `k` (the object's
//! transparency byte) is taken as 0; the distance is the eye to the sphere
//! centre; the scale is settled for a still view.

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
use crate::app::model_preview::next::camera::projection::{MAT4_IDENTITY, Mat4};
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, LightmapShadowMode};
use crate::app::model_preview::next::games::halo3::shadows::{ShadowBox, ShadowGenerateMaterial, box_transform, invert4, prism_mesh, shadow_box, shadow_radii, shadow_view};
use crate::app::model_preview::next::gpu::{BlendKey, CullKey, DEPTH_CLEAR, DepthBiasKey, PassState, SamplerState, ShaderId, VertexLayoutId};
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
}

impl Default for ReachShadowSettings {
    fn default() -> Self {
        Self { max_casters: 5, quality_lod: 1.0, cinematic: false, channel_transform: DEFAULT_CHANNEL_TRANSFORM, max_screen_lights: super::lights::DEFAULT_MAX_LIGHTS }
    }
}

/// `s_ssao_definition::postprocess`'s runtime data 7 from `sharp ambient
/// shadow` and `sharp point shadow` (version 0 takes `update_version`'s
/// 0.2 and 1).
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
                (path("performance throttles", "performance_throttles"), path("global ssao", "ssao"))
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
                    }
                    None => notes.push(format!("shadows: {throttles} has no throttle element")),
                }
            }
            Err(error) => notes.push(format!("shadows: throttles {throttles}: {error}")),
        }
        if let Some(path) = ssao {
            match p.read_tag("ssao", &path) {
                Ok(tag) => {
                    let root = tag.root();
                    let version = root.read_int_any("version").unwrap_or(0);
                    let a = root.read_real("sharp ambient shadow").unwrap_or(0.2);
                    let s = root.read_real("sharp point shadow").unwrap_or(1.0);
                    out.channel_transform = ssao_channel_transform(version, a, s);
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
        out.push(ReachShadowObject { casts: casts && model.is_some(), fade_distance: m.fade_distance, depth_bias: m.depth_bias, slope_bias: m.slope_bias, direction, radius });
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
    Cover = 1,
    /// Fragments over scene depth (past the sky discard).
    Receivers = 2,
    /// Receivers inside the box (the shadow camera's `[-1, 1]² × [0, 1]`).
    InBox = 3,
    /// The shadow with the comparison forced to "shadowed" (pc = 0): where
    /// alpha, falloff and the cosine leave any darkness.
    ForcedShadow = 4,
    /// The comparison alone (R = A = pc, no darkness), inside the box.
    Comparison = 5,
    /// Every receiver's reconstructed distance to the box centre / 10 wu
    /// (no box test): the darkest R × 10 / 255 is the nearest one.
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
    probe: Arc<AtomicU32>,
}

impl ReachShadows {
    /// Add mirrors of every object instance and a prism per casting object
    /// to `scene` (after the objects are placed).
    pub fn build(scene: &mut Scene, objects: Halo3LevelObjects, shadow: Vec<ReachShadowObject>, settings: ReachShadowSettings, targets: ShadowTargets) -> Self {
        let mut stats = ReachShadowStats::default();
        let mut layout_materials: HashMap<VertexLayoutId, Option<u32>> = HashMap::new();
        let mut mirror_meshes: HashMap<u32, u32> = HashMap::new();
        let mut mirrors: HashMap<u32, Vec<u32>> = HashMap::new();
        let originals = scene.instances.len();
        for index in 0..originals {
            let instance = scene.instances[index].clone();
            if !instance.tags.intersects(DrawableTags::OBJECT) {
                continue;
            }
            let Picked::Object(object) = instance.pick.decode() else { continue };
            let Some(desc) = scene.meshes.get(instance.mesh.0 as usize).map(|m| m.desc.clone()) else { continue };
            let material = *layout_materials.entry(desc.layout.id()).or_insert_with(|| {
                ShadowGenerateMaterial::new(&desc.layout).map(|m| {
                    scene.materials.push(MaterialEntry { passes: Arc::new(m) });
                    (scene.materials.len() - 1) as u32
                })
            });
            let Some(material) = material else {
                stats.unmirrored += 1;
                continue;
            };
            let mesh = *mirror_meshes.entry(instance.mesh.0).or_insert_with(|| {
                let parts: Vec<MeshPart> = desc.parts.iter().filter(|p| p.kind == PartKind::Opaque).map(|p| MeshPart { material: MaterialId(material), sort: None, ..p.clone() }).collect();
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
        Self { settings, objects, shadow, targets, mirrors, prisms, stats, probe }
    }

    /// What every caster's apply writes from the next frame on (tests).
    pub fn set_probe(&self, probe: ShadowProbe) {
        self.probe.store(probe as u32, Ordering::Relaxed);
    }

    /// Object `index`'s box, if it casts.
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
    /// into the mask.
    pub fn stages(&self, view: &View) -> Vec<(ReachSlot, StageDesc)> {
        let frame = self.casters(view);
        let mut out = Vec::new();
        for caster in &frame.casters {
            let Some(&(prism, bounds)) = self.prisms.get(&caster.object) else { continue };
            let family: Vec<(u32, f32)> = self.family_mirrors(caster.object).into_iter().map(|i| (i, 1.0)).collect();
            let s = self.shadow[caster.object as usize];
            out.push((ReachSlot::ShadowMask, generate_stage(self.targets.map, shadow_view(&bounds, caster.side), family, caster.side, shadow_generate_state(s.depth_bias, s.slope_bias))));
            out.push((ReachSlot::ShadowMask, apply_stage(self.targets.mask, view, vec![(prism, pack_caster(caster))])));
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
}
