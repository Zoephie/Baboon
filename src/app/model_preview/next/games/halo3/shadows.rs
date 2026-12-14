//! Halo 3's object shadows: which objects cast this frame, how strongly,
//! and each caster's box, camera, map size and apply shader; and (round 2)
//! the GPU rig that draws them, the expensive lights and the flares as
//! stages of the level frame. Owned by B-7.
//!
//! `c_lightmap_shadows_view::render` (Ares
//! `render/render_lightmap_shadows.cpp:1313`, G `0x1802A05F4`, 2-h3-placed
//! §3): every visible root object that casts (`render_object_has_lightmap_
//! shadow`, [`super::objects::casts_lightmap_shadow`]) with a shadow alpha
//! above zero gets its own orthographic map along its lighting's shadow
//! direction; there is no hard cap, the fade range shrinks instead. The map
//! is then applied in screen space inside an octagonal prism round the box
//! (`shadow_apply.hlsl`, read from the kit's `shaders\shadow_apply_hlsl`).
//! [`Halo3LightingRig`] draws both through `StageDesc::view` (B-9).

use super::atmosphere::AtmosphereConstants;
use super::objects::{Halo3LevelObjects, cross3, dot3, length3, normalize3};
use super::shaders::ShadowApplyQuality;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, Mat4, look_along};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, SphereTest, sphere_test};
use crate::app::model_preview::next::scene::cull::{ClusterVolume, RegionCluster};

/// `k_shadow_resolution`: the shadow target's side (constant in MCC).
pub const SHADOW_RESOLUTION: u32 = 512;
/// `k_lightmap_shadow_resolution_minimum` / `_maximum`.
pub const SHADOW_SIDE_MIN: u32 = 16;
pub const SHADOW_SIDE_MAX: u32 = 512;
/// `k_lightmap_shadow_falloff_scale`, `k_lightmap_shadow_cutoff_scale`
/// (Ares `:176–177`).
const FALLOFF_SCALE: f32 = 2.0;
const CUTOFF_SCALE: f32 = 1.0;
/// `k_fade_interpolation_distance` (Ares `visibility_render_objects.cpp:382`).
const FADE_INTERPOLATION: f32 = 7.0;
/// `k_shadow_alpha_min_cutoff`.
const ALPHA_MIN_CUTOFF: f32 = 0.03;
/// Generate pass bias (`set_shadow_generate_mode`, z-buffer mode 3).
pub const GENERATE_SLOPE_BIAS: f32 = 1.414;

/// The throttles' shadow settings (the default tag for one window: 5
/// casters, `shadow quality lod` 0.7).
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowSettings {
    /// `shadow generate count`; 0 turns shadows off.
    pub max_casters: usize,
    pub quality_lod: f32,
    /// A cinematic or screenshot: the 4×4 apply.
    pub cinematic: bool,
    /// The camera's `field_of_view_scale`.
    pub fov_scale: f32,
    /// The root objects the camera's visibility collection keeps
    /// ([`halo3_shadow_collection`]), sorted; `None` (every cluster shown,
    /// or no walk) keeps every caster whose 3× sphere is in the frustum.
    pub collected: Option<Arc<[u32]>>,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self { max_casters: 5, quality_lod: 0.7, cinematic: false, fov_scale: 1.0, collected: None }
    }
}

/// A caster's listing for [`halo3_shadow_collection`]: its attached sphere
/// and the `(BSP, cluster)` keys the object partition lists it in.
pub type CasterListing = (BoundingSphere, Vec<(u8, u16)>);

/// The root casters the camera's visibility collection keeps for the
/// shadow pass (`c_visibility_collection::collect_objects_and_lights_from_
/// regions`, Ares `visibility_collection_objects.cpp:123`, MCC halo3.dll
/// `0x180252100`): an object is found only through the walk's `region`
/// clusters that list it (`listed`: its attached sphere, the payload
/// `cluster_build_object_payload` carries, and the clusters the object
/// partition lists it in), and kept there when that sphere
/// (`object_is_visible`, `0x180252734`) or the shadow's potential bounds,
/// 3× the radius (`object_shadow_get_potential_bounds`), meet one of that
/// cluster's volumes. A caster on the floor above a room the camera's walk
/// does not reach is never collected, so its box does not darken the room
/// under it.
pub fn halo3_shadow_collection(
    objects: &Halo3LevelObjects,
    region: &[RegionCluster],
    listed: &dyn Fn(u32) -> Option<CasterListing>,
) -> Vec<u32> {
    let seen = |volumes: &[ClusterVolume], s: &BoundingSphere| {
        volumes.is_empty() || volumes.iter().any(|v| sphere_test(&v.planes, s) != SphereTest::Outside)
    };
    let mut out = Vec::new();
    for (index, o) in objects.objects.iter().enumerate() {
        if !o.casts_shadow || o.parent.is_some() || o.instance.is_none() {
            continue;
        }
        let Some((sphere, clusters)) = listed(index as u32) else { continue };
        let potential = BoundingSphere { center: sphere.center, radius: sphere.radius * 3.0 };
        let kept = clusters.iter().any(|key| {
            region.iter().any(|c| c.cluster == *key && (seen(&c.volumes, &sphere) || seen(&c.volumes, &potential)))
        });
        if kept {
            out.push(index as u32);
        }
    }
    out
}

/// The box a caster's shadow fills (`object_shadow_visible`, Ares `:266`,
/// G `0x18029E0DC`): axes, centre and half extents (along forward, left,
/// up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowBox {
    pub forward: [f32; 3],
    pub left: [f32; 3],
    pub up: [f32; 3],
    pub center: [f32; 3],
    pub extents: [f32; 3],
}

impl ShadowBox {
    /// A box-local point (each axis −1..1 of its extent) in the world.
    #[cfg(test)]
    pub fn world(&self, local: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| {
            self.center[i]
                + self.forward[i] * local[0] * self.extents[0]
                + self.left[i] * local[1] * self.extents[1]
                + self.up[i] * local[2] * self.extents[2]
        })
    }
}

/// One caster this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowCaster {
    /// Its index in [`Halo3LevelObjects::objects`].
    pub object: u32,
    /// `shadow_alpha`, 0–255; the apply shader takes `alpha / 255`.
    pub alpha: u8,
    /// `shadow_resolution`: screen pixels × quality / 512.
    pub resolution: f32,
    /// The map's side inside the 512² target.
    pub map_side: u32,
    pub quality: ShadowApplyQuality,
    /// `lightmap shadow mode` = blur with a model: `render_ambient` (no map;
    /// occlusion-sphere capsules), not ported.
    pub blur: bool,
    pub bounds: ShadowBox,
    /// The orthographic camera of the generate pass (direct reversed depth).
    pub view: View,
}

/// This frame's casters, and the fade-distance scale that left them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShadowFrame {
    pub casters: Vec<ShadowCaster>,
    /// `shadow_fade_distance_scale` after settling.
    pub fade_scale: f32,
}

/// `render_lightmap_shadow_calculate_radius` (Ares `:1409`, G
/// `0x1806BDD40`) over `spheres` (the root and its descendants): the
/// largest perpendicular offset + radius (the frustum's radius) and the
/// largest axial offset + radius (the projected radius), each at least the
/// starting `radius`.
pub fn shadow_radii(center: [f32; 3], direction: [f32; 3], radius: f32, spheres: &[BoundingSphere]) -> (f32, f32) {
    let start = radius.max(2.0 * 1e-4);
    let (mut frustum, mut projected) = (start, start);
    for s in spheres {
        let delta: [f32; 3] = std::array::from_fn(|i| s.center[i] - center[i]);
        let along = dot3(delta, direction);
        let across = length3(std::array::from_fn(|i| delta[i] - direction[i] * along));
        frustum = frustum.max(across + s.radius);
        projected = projected.max(along.abs() + s.radius);
    }
    (frustum, projected)
}

/// The caster's box: from `centre − f·Rp`, falloff `2Rp + max(|f.x|, |f.y|)`,
/// cutoff `falloff + Rp`, near width `2Rf`; the box is the cutoff long and
/// `Rf` either side `[inferred: the 0.0056-radian frustum's widening over
/// the cutoff is not added]`. Up is `f × left` (or `f × backward` when `f`
/// is within 0.9 of left), the box's left `up × f`.
pub fn shadow_box(center: [f32; 3], direction: [f32; 3], frustum_radius: f32, projected_radius: f32) -> ShadowBox {
    let mut forward = normalize3(direction);
    if length3(forward) == 0.0 {
        forward = [0.0, 0.0, 1.0];
    }
    let falloff = FALLOFF_SCALE * projected_radius + forward[0].abs().max(forward[1].abs());
    let cutoff = falloff + CUTOFF_SCALE * projected_radius;
    let start: [f32; 3] = std::array::from_fn(|i| center[i] - forward[i] * projected_radius);
    let global_left = [0.0, 1.0, 0.0];
    let global_backward = [-1.0, 0.0, 0.0];
    let mut up = if dot3(global_left, forward).abs() < 0.9 { cross3(forward, global_left) } else { cross3(forward, global_backward) };
    up = normalize3(up);
    if length3(forward) <= 0.995 || length3(up) <= 0.995 {
        forward = [0.0, 0.0, -1.0];
        up = [1.0, 0.0, 0.0];
    }
    let half = cutoff * 0.5;
    ShadowBox {
        forward,
        left: cross3(up, forward),
        up,
        center: std::array::from_fn(|i| start[i] + forward[i] * half),
        extents: [half, frustum_radius, frustum_radius],
    }
}

/// `setup_camera` (Ares `:470`): the eye `2·extent` behind the box centre
/// along forward, near = extent, far = 3·extent, orthographic over the
/// box's cross-section; depth reversed and direct (1 at near, 0 at far).
pub fn shadow_view(b: &ShadowBox, side: u32) -> View {
    let e = b.extents[0].max(1e-4);
    let eye: [f32; 3] = std::array::from_fn(|i| b.center[i] - b.forward[i] * 2.0 * e);
    let (near, far) = (e, 3.0 * e);
    let projection: Mat4 = [
        [1.0 / b.extents[1].max(1e-6), 0.0, 0.0, 0.0],
        [0.0, 1.0 / b.extents[2].max(1e-6), 0.0, 0.0],
        [0.0, 0.0, 1.0 / (far - near), 0.0],
        [0.0, 0.0, far / (far - near), 1.0],
    ];
    View { position: eye, view: look_along(eye, b.forward, b.up), projection, size: [side, side], forward: b.forward, depth: DepthConvention::Direct }
}

/// `visibility_render_objects_compute_lod_transparency`'s shadow alpha (Ares
/// `:383–404`) × `(clamp(contrast, 2, 8) − 2) / 6` (`render_object_calculate_
/// lod_transparency`, `render_objects_static_lighting.cpp:765`): 1 up to the
/// model's `reduce to L1`, then linear to 0 over 7 radii of the scaled
/// distance, 0.03 or less → 0; each step kept as a byte as the engine keeps
/// it.
pub fn shadow_alpha(distance: f32, fade_scale: f32, reduce_to_l1: f32, radius: f32, contrast: f32) -> u8 {
    let interpolation = radius * FADE_INTERPOLATION;
    let d = distance * fade_scale;
    let mut alpha = 1.0f32;
    if d < reduce_to_l1 + interpolation {
        if d > reduce_to_l1 {
            alpha = (1.0 - (d - reduce_to_l1) / interpolation).clamp(0.0, 1.0);
        }
    } else {
        alpha = 0.0;
    }
    if alpha <= ALPHA_MIN_CUTOFF {
        alpha = 0.0;
    }
    let byte = (alpha * 255.0) as u8;
    ((contrast.clamp(2.0, 8.0) - 2.0) * (1.0 / 6.0) * f32::from(byte)) as u8
}

/// `submit_visibility_and_render`'s choices (Ares `:512`, G `0x18029E848`):
/// the apply shader by resolution, and the map side `clamp(int(512·res),
/// 16, 512)`.
pub fn shadow_quality(resolution: f32, cinematic: bool) -> (ShadowApplyQuality, u32) {
    let quality = if cinematic {
        ShadowApplyQuality::Fancy
    } else if resolution >= 1.0 {
        ShadowApplyQuality::Bilinear
    } else if resolution > 0.18 {
        ShadowApplyQuality::Faster
    } else {
        ShadowApplyQuality::Point
    };
    let side = ((SHADOW_RESOLUTION as f32 * resolution) as i64).clamp(i64::from(SHADOW_SIDE_MIN), i64::from(SHADOW_SIDE_MAX)) as u32;
    (quality, side)
}

/// `shadow_octagon_quad_vertices` (Ares `:178`, `0x180EC14D0`): 14 quads in
/// box-local shorts, which `shadow_geometry` scales by the extents and
/// places by the box (`render_mesh_submit_rigid_matrix`, compression scale
/// = extents).
pub const OCTAGON_QUADS: [[i16; 3]; 56] = [
    [32767, 32767, 13573], [32767, 13573, 32767], [32767, 13573, -32767], [32767, 32767, -13573],
    [32767, 13573, 32767], [32767, -13573, 32767], [32767, -13573, -32767], [32767, 13573, -32767],
    [32767, -13573, 32767], [32767, -32767, 13573], [32767, -32767, -13573], [32767, -13573, -32767],
    [-21845, 32767, 13573], [-21845, 32767, -13573], [-32767, 13573, -32767], [-32767, 13573, 32767],
    [-32767, 13573, 32767], [-32767, 13573, -32767], [-32767, -13573, -32767], [-32767, -13573, 32767],
    [-32767, -13573, 32767], [-32767, -13573, -32767], [-21845, -32767, -13573], [-21845, -32767, 13573],
    [32767, 32767, 13573], [32767, 32767, -13573], [-21845, 32767, -13573], [-21845, 32767, 13573],
    [32767, -32767, 13573], [-21845, -32767, 13573], [-21845, -32767, -13573], [32767, -32767, -13573],
    [32767, 13573, 32767], [-32767, 13573, 32767], [-32767, -13573, 32767], [32767, -13573, 32767],
    [32767, 13573, -32767], [32767, -13573, -32767], [-32767, -13573, -32767], [-32767, 13573, -32767],
    [32767, 13573, 32767], [32767, 32767, 13573], [-21845, 32767, 13573], [-32767, 13573, 32767],
    [32767, -13573, -32767], [32767, -32767, -13573], [-21845, -32767, -13573], [-32767, -13573, -32767],
    [32767, 32767, -13573], [32767, 13573, -32767], [-32767, 13573, -32767], [-21845, 32767, -13573],
    [32767, -13573, 32767], [-32767, -13573, 32767], [-21845, -32767, 13573], [32767, -32767, 13573],
];

/// The prism's 56 corners (14 quads) in the world.
#[cfg(test)]
pub fn shadow_prism(b: &ShadowBox) -> Vec<[f32; 3]> {
    OCTAGON_QUADS.iter().map(|v| b.world(v.map(|c| f32::from(c) / 32767.0))).collect()
}

/// The fade-distance scale after `frames` of `c_lightmap_shadows_view::
/// render`'s update with `count(scale)` casters (Ares `:1381–1399`): over
/// twice the cap × 1.1, over the cap × 1.01, under cap − 1 eased back toward
/// 1 (0.99·s + 0.01), never below 1. A still view settles where the count
/// stops changing it.
pub fn settle_fade_scale(max: usize, frames: usize, count: impl Fn(f32) -> usize) -> f32 {
    let mut scale = 1.0f32;
    for _ in 0..frames {
        let n = count(scale);
        let next = if n > 2 * max {
            scale * 1.1
        } else if n > max {
            scale * 1.01
        } else if n + 1 < max {
            0.99 * scale + 0.01
        } else {
            scale
        };
        let next = next.max(1.0);
        if next == scale {
            break;
        }
        scale = next;
    }
    scale
}

/// The casters `view` draws this frame.
pub fn halo3_shadow_casters(objects: &Halo3LevelObjects, view: &View, settings: &ShadowSettings) -> ShadowFrame {
    if settings.max_casters == 0 {
        return ShadowFrame { casters: Vec::new(), fade_scale: 1.0 };
    }
    let planes = view.frustum();
    // Candidates: visible root casters.
    let candidates: Vec<usize> = objects
        .objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.casts_shadow && o.parent.is_none() && o.instance.is_some())
        .filter(|(_, o)| o.fade.alpha(view, &o.sphere) > 0.0)
        .filter(|&(i, o)| match &settings.collected {
            Some(collected) => collected.binary_search(&(i as u32)).is_ok(),
            None => {
                // An off-screen caster stays while its 3× sphere is in view.
                let potential = BoundingSphere { center: o.sphere.center, radius: o.sphere.radius * 3.0 };
                sphere_test(&planes, &potential) != SphereTest::Outside
            }
        })
        .map(|(i, _)| i)
        .collect();
    let alpha_of = |index: usize, scale: f32| -> u8 {
        let o = &objects.objects[index];
        let reduce = objects.definition_of(index).map_or(0.0, |d| d.reduce_to_l1);
        let distance = length3(std::array::from_fn(|i| o.sphere.center[i] - view.position[i])) * settings.fov_scale;
        let contrast = objects.lights.get(o.light as usize).map_or(0.0, |l| l.sample.contrast);
        shadow_alpha(distance, scale, reduce, o.sphere.radius, contrast)
    };
    let fade_scale = settle_fade_scale(settings.max_casters, 1000, |s| candidates.iter().filter(|&&i| alpha_of(i, s) > 0).count());
    let mut casters = Vec::new();
    for &index in &candidates {
        let alpha = alpha_of(index, fade_scale);
        if alpha == 0 {
            continue;
        }
        let o = &objects.objects[index];
        let direction = objects.lights.get(o.light as usize).map_or([0.0, 0.0, -1.0], |l| l.shadow_direction);
        let family: Vec<BoundingSphere> =
            objects.objects.iter().filter(|c| c.root as usize == index).map(|c| c.sphere).collect();
        let forward = normalize3(direction);
        let (frustum_radius, projected_radius) = shadow_radii(o.sphere.center, forward, o.sphere.radius, &family);
        let bounds = shadow_box(o.sphere.center, forward, frustum_radius, projected_radius);
        let pixels = view.sphere_pixels(&o.sphere).trunc();
        let resolution = pixels * settings.quality_lod / SHADOW_RESOLUTION as f32;
        let (quality, map_side) = shadow_quality(resolution, settings.cinematic);
        let blur = objects.definition_of(index).is_some_and(|d| d.lightmap_shadow_mode == super::objects::LightmapShadowMode::Blur);
        casters.push(ShadowCaster { object: index as u32, alpha, resolution, map_side, quality, blur, bounds, view: shadow_view(&bounds, map_side) });
    }
    ShadowFrame { casters, fade_scale }
}

// ---------------------------------------------------------------------------
// GPU: the stages the level frame composes (round 2, on B-9's stage views)
//
// Everything here draws through the executor with WGSL passes of this
// file's own, so it needs nothing from the game materials:
//
// - **Casters** are mirrors of the scene's structure, instance and object
//   instances ([`SHADOW_CASTER`]): the same vertex and index buffers (the
//   mesh cache keys by them, so nothing is uploaded twice) with one
//   depth-only material per vertex layout ([`SHADOW_GENERATE`]); a part
//   whose material alpha-tests draws that material's own `shadow_generate`
//   instead ([`OwnShadowGenerate`]), as the game draws entry 10. A shadow
//   map is a depth target drawn from the caster's orthographic camera
//   through `StageDesc::view` into a `side × side` viewport. A turning
//   gear's mirror is skinned by its pose each draw ([`PosedShadowGenerate`],
//   the node matrices the game's lit and shadow passes share), and a mirror
//   of a moving instance moves with it (`Scene::moving`). The caster's box
//   and camera stay at its placement's sphere.
// - **Apply** draws the caster's box (its octagonal prism, back faces, so a
//   camera inside the box still covers it) over the lit targets: each pixel
//   rebuilds its world position from the scene depth, keeps to the box,
//   and darkens by `shadow_apply.hlsl`'s rule (`darken = saturate(1.01 −
//   darkness + pc·darkness)²`, blended `dst·darken`). The prism's per-frame
//   values ride in the instance record's fade: `side·256 + alpha`.
//   Not the engine's stencil-64 prism (the depth reconstruction replaces it),
//   no inscatter (`inscatter·(1 − darken)` is left out), first-person bit not
//   tested.
//
// [`Halo3LightingRig`] holds every part: [`Halo3LightingRig::take_layer`]
// gives the [`Halo3Layer`] to add once at load, [`Halo3LightingRig::append_targets`]
// and [`Halo3LightingRig::frame_stages`] what each frame adds.

use std::collections::HashMap;
use std::sync::Arc;

use super::level_frame::{Halo3Layer, Halo3Slot};
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::gpu::pipeline::{BlendKey, CullKey, DepthBiasKey};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, PassState, SamplerState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::cull::instance_sphere;
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::mesh::{VertexAttribute, VertexFormat};
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MaterialPasses, MeshDesc, MeshEntry,
    MeshId, MeshPart, PartKind, PassRef, PickId, Scene, VertexKind, VertexLayout, VisibleSet,
};
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, PassFilter, Select, StageDesc, StageKind, StageView, TargetDesc, TargetRef, TargetSet};
#[cfg(test)]
use crate::app::model_preview::next::stages::FrameDesc;

/// Mirrors of the scene's casters, drawn only by shadow-generate stages.
pub const SHADOW_CASTER: DrawableTags = DrawableTags::SHADOW_CASTER;
/// Shadow boxes, drawn only by shadow-apply stages.
pub const SHADOW_VOLUME: DrawableTags = DrawableTags::SHADOW_VOLUME;
/// The depth-only pass of a shadow map.
pub const SHADOW_GENERATE: EntryName = EntryName("halo3_shadow_generate");
/// The box pass that darkens the lit targets.
pub const SHADOW_APPLY: EntryName = EntryName("halo3_shadow_apply");
/// What a shadow map is.
pub const SHADOW_MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The executor's per-draw header (96 bytes) as the first members of a
/// WGSL block.
pub(super) const DRAW_HEADER_WGSL: &str = "    view_proj: mat4x4<f32>,\n    eye: vec4<f32>,\n    params: vec4<f32>,\n";

/// The instance records (group 3) and the clip-space rule every renderer
/// shader follows (the GL fix-up under `params.x`, then `y = −y`).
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

/// A pixel's world position from the scene depth (needs
/// `draw.inverse_view_proj`): row = (GL ndc y + 1) / 2 × height, as the
/// renderer's `y = −y` leaves it.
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

/// The inverse of a column-major 4×4 matrix, or `None` when singular.
pub fn invert4(m: &Mat4) -> Option<Mat4> {
    let a: [f32; 16] = std::array::from_fn(|i| m[i / 4][i % 4]);
    let mut inv = [0.0f32; 16];
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15] + a[9] * a[7] * a[14] + a[13] * a[6] * a[11] - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15] - a[8] * a[7] * a[14] - a[12] * a[6] * a[11] + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15] + a[8] * a[7] * a[13] + a[12] * a[5] * a[11] - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14] - a[8] * a[6] * a[13] - a[12] * a[5] * a[10] + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15] - a[9] * a[3] * a[14] - a[13] * a[2] * a[11] + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15] + a[8] * a[3] * a[14] + a[12] * a[2] * a[11] - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15] - a[8] * a[3] * a[13] - a[12] * a[1] * a[11] + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14] + a[8] * a[2] * a[13] + a[12] * a[1] * a[10] - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15] + a[5] * a[3] * a[14] + a[13] * a[2] * a[7] - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15] - a[4] * a[3] * a[14] - a[12] * a[2] * a[7] + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15] + a[4] * a[3] * a[13] + a[12] * a[1] * a[7] - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14] - a[4] * a[2] * a[13] - a[12] * a[1] * a[6] + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11] - a[5] * a[3] * a[10] - a[9] * a[2] * a[7] + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11] + a[4] * a[3] * a[10] + a[8] * a[2] * a[7] - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11] - a[4] * a[3] * a[9] - a[8] * a[1] * a[7] + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10] + a[4] * a[2] * a[9] + a[8] * a[1] * a[6] - a[8] * a[2] * a[5];
    let det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    if det.abs() < 1e-30 {
        return None;
    }
    Some(std::array::from_fn(|c| std::array::from_fn(|r| inv[c * 4 + r] / det)))
}

/// Floats as a block's bytes.
pub(super) fn block(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub(super) fn mat4_floats(m: &Mat4) -> impl Iterator<Item = f32> + '_ {
    m.iter().flatten().copied()
}

/// A stage of `source`'s entry `entry`.
pub(super) fn wgsl_stage(label: &'static str, source: &Arc<str>, entry: &str) -> ShaderStage {
    ShaderStage { label, source: StageSource::Wgsl(source.clone()), entry: entry.to_owned() }
}

/// A position-only layout (location 0, `Float32x3`).
pub(super) fn position_layout() -> VertexLayout {
    VertexLayout { stride: 12, attributes: vec![VertexAttribute { location: 0, format: VertexFormat::Float32x3, offset: 0 }] }
}

/// A closed mesh with outward faces (counter-clockwise seen from outside,
/// front under the renderer's winding) of `triangles`, one part.
pub(super) fn volume_mesh(positions: &[[f32; 3]], triangles: &[[u32; 3]], material: MaterialId) -> MeshDesc {
    let center = positions.iter().fold([0.0; 3], |a, p| std::array::from_fn(|i| a[i] + p[i] / positions.len() as f32));
    let mut indices = Vec::with_capacity(triangles.len() * 3);
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let n = cross3(std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
        let mid: [f32; 3] = std::array::from_fn(|i| (a[i] + b[i] + c[i]) / 3.0 - center[i]);
        if dot3(n, mid) >= 0.0 { indices.extend(t) } else { indices.extend([t[0], t[2], t[1]]) }
    }
    let vertices: Vec<u8> = positions.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let count = indices.len() as u32;
    MeshDesc {
        layout: position_layout(),
        vertices: Arc::from(vertices),
        indices: Arc::from(indices),
        parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
        streams: Vec::new(),
        bounds: Aabb::from_points(positions.iter().copied()),
    }
}

/// The octagonal prism (14 quads of [`OCTAGON_QUADS`], box-local) as a
/// closed triangle mesh.
pub fn prism_mesh(material: MaterialId) -> MeshDesc {
    let positions: Vec<[f32; 3]> = OCTAGON_QUADS.iter().map(|v| v.map(|c| f32::from(c) / 32767.0)).collect();
    let triangles: Vec<[u32; 3]> = (0..14u32).flat_map(|q| [[4 * q, 4 * q + 1, 4 * q + 2], [4 * q, 4 * q + 2, 4 * q + 3]]).collect();
    volume_mesh(&positions, &triangles, material)
}

/// Back faces only, no depth, blended `dst·src.a` (+ `src·(1 − src.a)`,
/// which is black here): `shadow_apply`'s blend into the lit targets.
pub fn shadow_apply_state(targets: usize) -> PassState {
    let darken = BlendKey::new(Some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            dst_factor: wgpu::BlendFactor::SrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
    }));
    let mut state = PassState { depth_write: false, cull: CullKey::FRONT, ..PassState::blended(darken) };
    for (i, mask) in state.write_mask.iter_mut().enumerate() {
        if i >= targets {
            *mask = 0;
        }
    }
    state
}

/// Depth only, both faces, biased away from the light (reversed depth:
/// negative), the slope of `set_shadow_generate_mode`; its constant 0.003
/// is the apply's comparison bias instead.
pub fn shadow_generate_state() -> PassState {
    PassState { depth_write: true, cull: CullKey::NONE, bias: DepthBiasKey::new(0, -GENERATE_SLOPE_BIAS), ..PassState::default() }
}

/// The depth-only caster pass for meshes whose position (location 0) is
/// `Float32x3` or `Float32x4`.
fn generate_source(position: VertexFormat) -> Option<String> {
    let ty = match position {
        VertexFormat::Float32x3 => "vec3<f32>",
        VertexFormat::Float32x4 => "vec4<f32>",
        _ => return None,
    };
    Some(format!(
        "struct Draw {{\n{DRAW_HEADER_WGSL}}};\n@group(0) @binding(0) var<uniform> draw: Draw;\n{RECORDS_WGSL}\n\
@vertex\nfn vs_generate(@location(0) position: {ty}, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
    let w = place(records[i], position.xyz);\n    return to_clip(draw.view_proj * vec4<f32>(w, 1.0));\n}}\n"
    ))
}

/// The depth-only material of one vertex layout.
pub struct ShadowGenerateMaterial {
    layout: VertexLayoutId,
    vertex: ShaderStage,
}

impl ShadowGenerateMaterial {
    /// `None` when the layout's location 0 is no float position.
    pub fn new(layout: &VertexLayout) -> Option<Self> {
        let position = layout.attributes.iter().find(|a| a.location == 0)?;
        let source: Arc<str> = Arc::from(generate_source(position.format)?);
        Some(Self { layout: layout.id(), vertex: wgsl_stage("halo3 shadow generate", &source, "vs_generate") })
    }
}

impl MaterialPasses for ShadowGenerateMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHADOW_GENERATE).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: None,
            layout: self.layout,
            interface: None,
            state: shadow_generate_state(),
        })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        (id == self.vertex.id()).then(|| self.vertex.clone())
    }
}

/// Node slots a [`PosedShadowGenerate`] draw holds (the self shadow's
/// count); a vertex naming a slot past them rides the last, which stays
/// still.
pub const POSED_CASTER_NODES: usize = super::self_shadow::SELF_SHADOW_NODES;

/// The most nodes a posed caster's model may have (below the object
/// meshes' spare slot, 69 of 70: no node maps).
pub const POSED_MAX_NODES: usize = 69;

/// The posed caster's source: [`generate_source`]'s pass with each vertex
/// skinned first by the draw's node rows (object space), as the
/// self shadow skins it (`skinned_pose`: the weighted rows over the
/// weights' total; an unweighted vertex stays where it is), then placed by
/// its record.
fn posed_generate_source(position: VertexFormat) -> Option<String> {
    let ty = match position {
        VertexFormat::Float32x3 => "vec3<f32>",
        VertexFormat::Float32x4 => "vec4<f32>",
        _ => return None,
    };
    let at = |semantic: &str| crate::core::hlsl::wgpu::attribute_location(semantic);
    let (position, indices, weights) = (at("POSITION0")?, at("BLENDINDICES0")?, at("BLENDWEIGHT0")?);
    let rows = POSED_CASTER_NODES * 3;
    let last = POSED_CASTER_NODES - 1;
    Some(format!(
        "struct Draw {{\n{DRAW_HEADER_WGSL}    nodes: array<vec4<f32>, {rows}>,\n}};\n\
@group(0) @binding(0) var<uniform> draw: Draw;\n{RECORDS_WGSL}\n\
fn influence(index: f32, weight: f32, p: vec4<f32>) -> vec3<f32> {{\n\
    let base = min(u32(max(index, 0.0) + 0.5), {last}u) * 3u;\n\
    let moved = vec3<f32>(dot(draw.nodes[base], p), dot(draw.nodes[base + 1u], p), dot(draw.nodes[base + 2u], p));\n\
    return select(vec3<f32>(0.0), weight * moved, weight > 0.0);\n}}\n\
@vertex\nfn vs_generate(@location({position}) position: {ty}, @location({indices}) indices: vec4<f32>, \
@location({weights}) weights: vec4<f32>, @builtin(instance_index) i: u32) -> @builtin(position) vec4<f32> {{\n\
    let p = vec4<f32>(position.xyz, 1.0);\n\
    let total = weights.x + weights.y + weights.z + weights.w;\n\
    let sum = influence(indices.x, weights.x, p) + influence(indices.y, weights.y, p)\n\
        + influence(indices.z, weights.z, p) + influence(indices.w, weights.w, p);\n\
    let posed = select(position.xyz, sum / max(total, 0.0001), total > 0.0001);\n\
    let w = place(records[i], posed);\n    return to_clip(draw.view_proj * vec4<f32>(w, 1.0));\n}}\n"
    ))
}

/// The caster of a turning device (a gear machine: [`DeviceAnimations`]):
/// the shared depth-only pass on the object's vertices skinned by its pose
/// at the view's time, the rows its draws take
/// ([`super::device_animation::device_pose_for`]). The game draws every
/// caster through `render_object_context_mesh_part`, whose node matrices
/// (`0x1802B5450` in MCC halo3.dll, copied from the frame's render node
/// buffer) are the ones the lit passes take, so a turning fan's shadow
/// turns with it. Each draw is its own (its rows are its object's).
///
/// [`DeviceAnimations`]: super::device_animation::DeviceAnimations
pub struct PosedShadowGenerate {
    layout: VertexLayoutId,
    vertex: ShaderStage,
    devices: super::device_animation::DeviceAnimations,
}

impl PosedShadowGenerate {
    /// `None` when the layout has no float position, node indices and
    /// weights at their semantics' locations.
    pub fn new(layout: &VertexLayout, devices: super::device_animation::DeviceAnimations) -> Option<Self> {
        let at = |semantic: &str| {
            let location = crate::core::hlsl::wgpu::attribute_location(semantic)?;
            layout.attributes.iter().find(|a| a.location == location).map(|a| a.format)
        };
        if at("BLENDINDICES0")? != VertexFormat::Float32x4 || at("BLENDWEIGHT0")? != VertexFormat::Float32x4 {
            return None;
        }
        let source: Arc<str> = Arc::from(posed_generate_source(at("POSITION0")?)?);
        Some(Self { layout: layout.id(), vertex: wgsl_stage("halo3 posed shadow generate", &source, "vs_generate"), devices })
    }

    /// The node rows past the header for a draw of object `pick` at scene
    /// time `time`: its pose's rows up to the last slot, every other slot
    /// still (identity).
    pub fn rows_for(&self, pick: Option<PickId>, time: f32) -> Vec<u8> {
        let pose = super::device_animation::device_pose_for(Some(&self.devices), pick, time);
        let rows = super::materials::node_rows(POSED_CASTER_NODES * 3, &pose, None);
        rows.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
    }
}

/// The instance last pushed into `scene`, a caster mirror of `original`,
/// moves as `original` does ([`Scene::moving`]): a moving caster's shadow
/// follows it, its placement read through `Scene::instance_now` as every
/// draw's is.
pub fn follow_moving(scene: &mut Scene, original: u32) {
    let Some(mirror) = scene.instances.len().checked_sub(1) else { return };
    if let Some(motion) = scene.moving.get(&original).cloned() {
        scene.moving.insert(mirror as u32, motion);
    }
}

/// The shared depth-only caster materials of a level's mirrors (Halo 3,
/// ODST, Reach, Halo 4): one [`ShadowGenerateMaterial`] per vertex layout,
/// and for the objects a level's turning devices pose, one
/// [`PosedShadowGenerate`] per layout (a layout it cannot skin falls back to
/// the still one).
#[derive(Default)]
pub struct CasterMaterials {
    devices: Option<super::device_animation::DeviceAnimations>,
    made: HashMap<(VertexLayoutId, bool), Option<u32>>,
}

impl CasterMaterials {
    /// With `devices` the level's turning devices by object index (none:
    /// every caster is still).
    pub fn new(devices: Option<super::device_animation::DeviceAnimations>) -> Self {
        Self { devices: devices.filter(|d| d.iter().any(Option::is_some)), made: HashMap::new() }
    }

    /// Whether the instance `pick` names an object that turns. One whose
    /// model has more nodes than [`POSED_MAX_NODES`] stays still: the object
    /// meshes may split such a model by node maps (Reach, Halo 4), whose
    /// slots the caster does not map.
    pub fn posed(&self, pick: PickId) -> bool {
        let crate::app::model_preview::next::scene::instance::Picked::Object(object) = pick.decode() else { return false };
        let animation = self.devices.as_ref().and_then(|d| d.get(object as usize)).and_then(Option::as_ref);
        animation.is_some_and(|a| a.node_count() <= POSED_MAX_NODES)
    }

    /// The caster material (an index into `materials`, pushed there when
    /// first made) for `layout`, posed or still; `None` when the layout's
    /// position cannot be drawn.
    pub fn material(&mut self, materials: &mut Vec<MaterialEntry>, layout: &VertexLayout, posed: bool) -> Option<u32> {
        fn push(materials: &mut Vec<MaterialEntry>, passes: Arc<dyn MaterialPasses>) -> u32 {
            materials.push(MaterialEntry { passes });
            (materials.len() - 1) as u32
        }
        let id = layout.id();
        if posed && let Some(devices) = self.devices.clone() {
            let made = *self.made.entry((id, true)).or_insert_with(|| PosedShadowGenerate::new(layout, devices).map(|m| push(materials, Arc::new(m))));
            if made.is_some() {
                return made;
            }
        }
        *self.made.entry((id, false)).or_insert_with(|| ShadowGenerateMaterial::new(layout).map(|m| push(materials, Arc::new(m))))
    }

    /// Whether `layout`'s still caster was asked for and cannot be made.
    pub fn refused(&self, layout: &VertexLayout) -> bool {
        self.made.get(&(layout.id(), false)) == Some(&None)
    }
}

impl MaterialPasses for PosedShadowGenerate {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHADOW_GENERATE).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: None,
            layout: self.layout,
            interface: None,
            state: shadow_generate_state(),
        })
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != SHADOW_GENERATE {
            return Vec::new();
        }
        let pick = draw.scene.instances.get(draw.instance as usize).map(|i| i.pick);
        self.rows_for(pick, draw.scene.constants.view.time)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        (id == self.vertex.id()).then(|| self.vertex.clone())
    }
}

/// Whether `definition` under `options` alpha-tests: its `alpha_test`
/// category's choice is not off (`none` in the templates' option lists:
/// `calc_alpha_test_off_ps` is empty, every other choice clips). Every
/// template's `shadow_generate_ps` calls `calc_alpha_test_ps`
/// (`shadow_generate.fx` in the Halo 3, ODST and Reach kits), so only such
/// a material's own `shadow_generate` differs from the shared depth-only
/// [`ShadowGenerateMaterial`].
pub fn alpha_tested(definition: &crate::app::model_preview::gen3::shaders::Gen3Definition, options: &[usize]) -> bool {
    definition.chosen("alpha_test", options).is_some_and(|name| !matches!(name, "none" | "off"))
}

/// Whether `material` casts through its own [`SHADOW_GENERATE`] pass on
/// `vertex`: one with a pixel stage (the alpha-tested `shadow_generate`).
pub fn casts_own_shadow(material: &dyn MaterialPasses, vertex: VertexKind) -> bool {
    material.pass(SHADOW_GENERATE, vertex).is_some_and(|pass| pass.fragment.is_some())
}

/// A scene material's own [`SHADOW_GENERATE`] pass as a mirror in the rig's
/// layer draws it: that entry alone, on the vertex type the original
/// instance draws with (a mirror's tags name none), every per-draw answer
/// the scene material's. The layer shares the material (an `Arc`), so
/// nothing is translated or copied, and no other stage draws the mirror.
pub struct OwnShadowGenerate {
    pub inner: Arc<dyn MaterialPasses>,
    pub vertex: VertexKind,
}

impl MaterialPasses for OwnShadowGenerate {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHADOW_GENERATE).then(|| self.inner.pass(entry, self.vertex)).flatten()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.inner.uniforms(entry)
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.inner.merges_instances(entry)
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(entry, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.inner.draw_textures(entry, draw)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.inner.draw_uniforms(entry, draw)
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<crate::app::model_preview::next::scene::StorageData> {
        self.inner.draw_storage(entry, draw)
    }
}

/// The apply pass's source, writing `targets` lit targets (1 or 2).
pub fn shadow_apply_source(targets: usize) -> String {
    let (outputs, second) = if targets > 1 {
        ("    @location(0) c0: vec4<f32>,\n    @location(1) c1: vec4<f32>,\n", "    out.c1 = vec4<f32>(out.c0.rgb * draw.settings.z, out.c0.a);\n")
    } else {
        ("    @location(0) c0: vec4<f32>,\n", "")
    };
    format!(
        r"struct Draw {{
{DRAW_HEADER_WGSL}    inverse_view_proj: mat4x4<f32>,
    shadow_view_proj: mat4x4<f32>,
    // The box: centre; forward, left and up (w: the half extent along each).
    box_center: vec4<f32>,
    box_forward: vec4<f32>,
    box_left: vec4<f32>,
    box_up: vec4<f32>,
    // x: a normal target is bound; y: the shadow target's side (512);
    // z: 1 / `g_exposure.y` (the dark target's `DARK_COLOR_MULTIPLIER`).
    settings: vec4<f32>,
    // `INSCATTER_SCALE` / `INSCATTER_OFFSET` (× `g_exposure.x`) per metre of
    // view depth, and the camera's forward.
    inscatter_scale: vec4<f32>,
    inscatter_offset: vec4<f32>,
    view_forward: vec4<f32>,
}};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var zbuffer: texture_2d<f32>;
@group(1) @binding(2) var shadow_map: texture_2d<f32>;
@group(1) @binding(4) var normal_buffer: texture_2d<f32>;
{RECORDS_WGSL}
{WORLD_AT_WGSL}
struct VsOut {{
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) fade: f32,
}};

@vertex
fn vs_apply(@location(0) position: vec3<f32>, @builtin(instance_index) i: u32) -> VsOut {{
    let r = records[i];
    var out: VsOut;
    out.clip = to_clip(draw.view_proj * vec4<f32>(place(r, position), 1.0));
    out.fade = r.fade.x;
    return out;
}}

fn tap(p: vec2<f32>, o: vec2<f32>, side: f32) -> f32 {{
    let t = clamp(floor(p + o), vec2<f32>(0.0), vec2<f32>(side - 1.0));
    return textureLoad(shadow_map, vec2<i32>(t), 0).r;
}}

// Lit when the map is no nearer the light than the receiver (reversed
// depth: nearer is greater).
fn lit(stored: f32, receiver: f32) -> f32 {{
    return select(0.0, 1.0, stored <= receiver);
}}

// `sample_percentage_closer_PCF_3x3_block` with bilinear edges at full
// size, a bilinear 2×2 (`[inferred]`: the faster shader was not read) above
// 92 pixels, one tap below; the comparison depth moved to each tap's far
// corner by the slope bias (1, √20, 3 for the centre, edges and corners).
fn pcf(p: vec2<f32>, z: f32, bias: f32, side: f32) -> f32 {{
    let m0 = z + bias;
    let m1 = z + bias * sqrt(20.0);
    let m2 = z + bias * 3.0;
    if (side <= 92.0) {{
        return lit(tap(p, vec2<f32>(0.0, 0.0), side), m0);
    }}
    let b = fract(p);
    let c = vec2<f32>(1.0) - b;
    if (side < 512.0) {{
        return c.x * c.y * lit(tap(p, vec2<f32>(0.0, 0.0), side), m0)
            + b.x * c.y * lit(tap(p, vec2<f32>(1.0, 0.0), side), m1)
            + c.x * b.y * lit(tap(p, vec2<f32>(0.0, 1.0), side), m1)
            + b.x * b.y * lit(tap(p, vec2<f32>(1.0, 1.0), side), m2);
    }}
    let s = c.x * c.y * lit(tap(p, vec2<f32>(-1.0, -1.0), side), m2)
        + c.y * lit(tap(p, vec2<f32>(0.0, -1.0), side), m1)
        + b.x * c.y * lit(tap(p, vec2<f32>(1.0, -1.0), side), m2)
        + c.x * lit(tap(p, vec2<f32>(-1.0, 0.0), side), m1)
        + lit(tap(p, vec2<f32>(0.0, 0.0), side), m0)
        + b.x * lit(tap(p, vec2<f32>(1.0, 0.0), side), m1)
        + c.x * b.y * lit(tap(p, vec2<f32>(-1.0, 1.0), side), m2)
        + b.y * lit(tap(p, vec2<f32>(0.0, 1.0), side), m1)
        + b.x * b.y * lit(tap(p, vec2<f32>(1.0, 1.0), side), m2);
    return s * 0.25;
}}

struct Lit {{
{outputs}}};

@fragment
fn fs_apply(i: VsOut) -> Lit {{
    let pix = vec2<i32>(i.clip.xy);
    let d = textureLoad(zbuffer, pix, 0).r;
    if (d <= 0.0) {{
        discard;
    }}
    let w = world_at(i.clip.xy, d);
    let rel = w - draw.box_center.xyz;
    let in_box = vec3<f32>(
        dot(rel, draw.box_forward.xyz) / draw.box_forward.w,
        dot(rel, draw.box_left.xyz) / draw.box_left.w,
        dot(rel, draw.box_up.xyz) / draw.box_up.w,
    );
    if (any(abs(in_box) > vec3<f32>(1.0))) {{
        discard;
    }}
    let side = floor(i.fade / 256.0);
    let alpha = (i.fade - side * 256.0) / 255.0;
    let s = draw.shadow_view_proj * vec4<f32>(w, 1.0);
    let receiver = s.z / s.w;
    let p = vec2<f32>((s.x / s.w + 1.0) * 0.5, (s.y / s.w + 1.0) * 0.5) * side;
    var cosine = 1.0;
    if (draw.settings.x > 0.5) {{
        let n = textureLoad(normal_buffer, pix, 0).xyz * 2.0 - 1.0;
        cosine = dot(n, -draw.box_forward.xyz);
    }}
    // z from 0 at the light's end of the box to 1 at the far end.
    var falloff = clamp((1.0 - receiver) * 2.0 - 1.0, 0.0, 1.0);
    falloff = falloff * falloff;
    let darkness = alpha * (1.0 - falloff * falloff) * clamp(cosine, 0.0, 1.0);
    if (darkness <= 0.001) {{
        discard;
    }}
    let c = max(cosine, 0.24253562);
    let slope = sqrt(1.0 - c * c) / c + 0.2;
    let bias = slope * sqrt(2.0) / draw.settings.y;
    let pc = pcf(p, receiver, bias, side);
    var darken = clamp(1.01 - darkness + pc * darkness, 0.0, 1.0);
    darken = darken * darken;
    // The target holds `pixel·extinction + inscatter`; the blend leaves
    // `pixel·darken·extinction + inscatter` (`inscatter·(1 − darken)` added).
    let depth = dot(w - draw.eye.xyz, draw.view_forward.xyz);
    let inscatter = depth * draw.inscatter_scale.xyz + draw.inscatter_offset.xyz;
    var out: Lit;
    out.c0 = vec4<f32>(inscatter, darken);
{second}    return out;
}}
"
    )
}

/// The view's fog for the apply's inscatter: the atmosphere constants
/// (`restore_default_atmosphere_constants`: the view's blend) and
/// `g_exposure`, set for each view the rig draws
/// ([`Halo3LightingRig::set_view_fog`]); unset, no inscatter.
#[derive(Debug, Default)]
pub struct ShadowApplyFog(std::sync::RwLock<Option<(AtmosphereConstants, [f32; 4])>>);

impl ShadowApplyFog {
    fn get(&self) -> Option<(AtmosphereConstants, [f32; 4])> {
        self.0.read().ok().and_then(|f| *f)
    }
}

/// The apply's inscatter as a line in the pixel's view depth `t`:
/// `inscatter(t) = t·scale + offset` (`submit_visibility_and_render`, Ares
/// `render_lightmap_shadows.cpp:738–775`; the shader's `−pixel_depth ·
/// INSCATTER_SCALE + INSCATTER_OFFSET` with the view-space z negative ahead).
/// `compute_scattering` from `eye` to the box's `shadow_center` (the
/// projection's near face moved along the shadow direction by the box's
/// `up` half extent, as the engine writes it) with the distance biased by
/// ∓|extents|: the near value at `max(d − r, 0)`, the far one at `d + r`.
pub fn apply_inscatter(c: &AtmosphereConstants, eye: [f32; 3], b: &ShadowBox) -> ([f32; 3], [f32; 3]) {
    let near_face: [f32; 3] = std::array::from_fn(|i| b.center[i] - b.forward[i] * b.extents[0]);
    let shadow_center: [f32; 3] = std::array::from_fn(|i| near_face[i] + b.forward[i] * b.extents[2]);
    let radius = length3(b.extents);
    let distance = length3(std::array::from_fn(|i| shadow_center[i] - eye[i]));
    let biased = |bias: f32| {
        let mut constants = *c;
        constants[0][3] += bias;
        super::atmosphere::compute_scattering(&constants, eye, shadow_center).1
    };
    let (near, far) = (biased(-radius), biased(radius));
    let start = (distance - radius).max(0.0);
    let span = 1.0 / (distance + radius - start).max(0.0001);
    let scale: [f32; 3] = std::array::from_fn(|i| (far[i] - near[i]) * span);
    (scale, std::array::from_fn(|i| near[i] - scale[i] * start))
}

/// One caster's apply: its box and the shadow camera's matrix.
pub struct ShadowApplyMaterial {
    pub bounds: ShadowBox,
    shadow_view_proj: Mat4,
    targets: RigTargets,
    fog: Arc<ShadowApplyFog>,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

impl ShadowApplyMaterial {
    pub fn new(bounds: ShadowBox, source: &Arc<str>, targets: &RigTargets, fog: &Arc<ShadowApplyFog>) -> Self {
        Self {
            bounds,
            shadow_view_proj: shadow_view(&bounds, SHADOW_RESOLUTION).view_projection(),
            targets: targets.clone(),
            fog: Arc::clone(fog),
            vertex: wgsl_stage("halo3 shadow apply", source, "vs_apply"),
            fragment: wgsl_stage("halo3 shadow apply", source, "fs_apply"),
        }
    }
}

impl MaterialPasses for ShadowApplyMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == SHADOW_APPLY).then(|| PassRef {
            vertex: self.vertex.id(),
            fragment: Some(self.fragment.id()),
            layout: position_layout().id(),
            interface: None,
            state: shadow_apply_state(self.targets.lit.len()),
        })
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|s| s.id() == id).cloned()
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        let _ = entry;
        let point = SamplerState::point_clamp();
        let normal = self.targets.normal.unwrap_or(self.targets.depth);
        vec![
            MaterialTexture::frame(self.targets.depth, point),
            MaterialTexture::frame(self.targets.object_shadow(), point),
            MaterialTexture::frame(normal, point),
        ]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let inverse = invert4(&draw.view.view_projection()).unwrap_or(crate::app::model_preview::next::camera::projection::MAT4_IDENTITY);
        let b = &self.bounds;
        let v4 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let mut values: Vec<f32> = mat4_floats(&inverse).chain(mat4_floats(&self.shadow_view_proj)).collect();
        for v in [v4(b.center, 1.0), v4(b.forward, b.extents[0]), v4(b.left, b.extents[1]), v4(b.up, b.extents[2])] {
            values.extend(v);
        }
        let ((scale, offset), exposure) = match self.fog.get() {
            Some((constants, exposure)) => (apply_inscatter(&constants, draw.view.position, b), exposure),
            None => (([0.0; 3], [0.0; 3]), [1.0; 4]),
        };
        let dark = if exposure[1] != 0.0 { 1.0 / exposure[1] } else { 1.0 };
        values.extend([if self.targets.normal.is_some() { 1.0 } else { 0.0 }, SHADOW_RESOLUTION as f32, dark, 0.0]);
        values.extend(v4(scale.map(|v| v * exposure[0]), 0.0));
        values.extend(v4(offset.map(|v| v * exposure[0]), 0.0));
        values.extend(v4(draw.view.forward, 0.0));
        block(&values)
    }
}

/// The frame targets the rig samples and adds. The rig's own come after
/// the frame's `base` targets: the object shadow map, the light shadow map
/// and the flare occlusion row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RigTargets {
    /// How many targets the frame has before the rig's.
    pub base: u32,
    pub depth: TargetRef,
    /// The albedo pass's targets (expensive lights read them); `None` reads
    /// white albedo and the light's own direction as the normal.
    pub albedo: Option<TargetRef>,
    pub normal: Option<TargetRef>,
    /// The lit targets shadows darken (HDR, then the dark target); lights
    /// and flares add into the first.
    pub lit: Vec<TargetRef>,
}

impl RigTargets {
    /// The Halo 3 level frame's (`level_frame::halo3_frame`: its fifteen
    /// own targets, `LAST_FRAME_TARGET` the last).
    pub fn halo3() -> Self {
        use super::level_frame::{ALBEDO_TARGET, DARK_TARGET, LAST_FRAME_TARGET, NORMAL_TARGET};
        Self {
            base: LAST_FRAME_TARGET.index() - TargetRef::Frame(0).index() + 1,
            depth: TargetRef::Depth,
            albedo: Some(ALBEDO_TARGET),
            normal: Some(NORMAL_TARGET),
            lit: vec![TargetRef::Hdr, DARK_TARGET],
        }
    }

    pub fn object_shadow(&self) -> TargetRef {
        TargetRef::Frame(self.base)
    }

    pub fn light_shadow(&self) -> TargetRef {
        TargetRef::Frame(self.base + 1)
    }

    pub fn flare_occlusion(&self) -> TargetRef {
        TargetRef::Frame(self.base + 2)
    }

    /// The three targets, in their order.
    pub fn descs() -> Vec<TargetDesc> {
        let map = [SHADOW_RESOLUTION; 2];
        vec![
            TargetDesc { name: "halo3 object shadow", format: SHADOW_MAP_FORMAT, size: Some(map) },
            TargetDesc { name: "halo3 light shadow", format: SHADOW_MAP_FORMAT, size: Some(map) },
            TargetDesc { name: "halo3 flare occlusion", format: super::flares::RESOLVE_FORMAT, size: Some([super::flares::MAX_FLARES as u32, 1]) },
        ]
    }
}

/// Counts of what the rig built.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RigStats {
    pub mirrored_instances: usize,
    pub mirrored_meshes: usize,
    /// Instances whose layout has no float position at location 0.
    pub unmirrored: usize,
    /// Opaque mirrored parts that cast through their material's own
    /// alpha-tested `shadow_generate` ([`OwnShadowGenerate`]).
    pub own_shadow_parts: usize,
    pub shadow_boxes: usize,
    pub light_volumes: usize,
    pub flares: usize,
}

/// What one frame asks of the rig.
pub struct RigFrame<'a> {
    pub objects: &'a Halo3LevelObjects,
    pub lights: &'a super::lights::Halo3Lights,
    pub view: &'a View,
    pub shadows: &'a ShadowSettings,
    pub caps: &'a super::lights::LightCaps,
    pub flares: bool,
}

/// Every GPU part of placements and lighting: caster mirrors, shadow
/// boxes, light volumes, flare quads.
pub struct Halo3LightingRig {
    pub targets: RigTargets,
    layer: Option<Halo3Layer>,
    /// Object index → its mirror instances (layer-local).
    object_mirrors: HashMap<u32, Vec<u32>>,
    /// Every mirror instance (layer-local) and the original's sphere.
    mirrors: Vec<(u32, BoundingSphere)>,
    /// Object index → its box instance (layer-local).
    boxes: HashMap<u32, u32>,
    /// Light index → its volume instance (layer-local).
    pub(super) light_volumes: HashMap<u32, u32>,
    /// Flare quad instances (layer-local), by source index.
    pub(super) flare_quads: Vec<u32>,
    /// The view's fog every shadow apply reads.
    apply_fog: Arc<ShadowApplyFog>,
    pub stats: RigStats,
}

/// The scene instances that cast: structure, instanced geometry, objects.
const CASTS: DrawableTags = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT);

impl Halo3LightingRig {
    /// Build the rig over `scene` (with the structure, objects and other
    /// layers already in it). `source` reads the flares' bitmaps.
    pub fn new(
        scene: &Scene,
        objects: &Halo3LevelObjects,
        lights: &super::lights::Halo3Lights,
        flares: &super::flares::Halo3Flares,
        source: &crate::core::source::TagSource,
        targets: RigTargets,
    ) -> Self {
        Self::with_devices(scene, objects, None, lights, flares, source, targets)
    }

    /// [`Self::new`] with the level's turning devices (`devices`, by object
    /// index): their casters are skinned by their pose each draw
    /// ([`PosedShadowGenerate`]). A mirror of an instance that moves
    /// ([`Scene::moving`]) moves with it (the layer's
    /// [`Halo3Layer::moving`]), so its shadow follows it.
    pub fn with_devices(
        scene: &Scene,
        objects: &Halo3LevelObjects,
        devices: Option<&super::device_animation::DeviceAnimations>,
        lights: &super::lights::Halo3Lights,
        flares: &super::flares::Halo3Flares,
        source: &crate::core::source::TagSource,
        targets: RigTargets,
    ) -> Self {
        let mut layer = Halo3Layer { name: "halo3 placements lighting", ..Halo3Layer::default() };
        let mut stats = RigStats::default();
        // Caster mirrors: one depth material per layout, one mirror mesh
        // per caster mesh. A part whose material alpha-tests casts through
        // that material's own `shadow_generate` instead (entry 10, as
        // `c_object_renderer::render_shadows_generate` halo3.dll
        // 0x1802B485C and `c_structure_renderer::render_shadows_generate`
        // 0x180280054 draw every caster part): those parts go in a second
        // mirror mesh (the original's layout and streams, which their pass
        // reads) over the scene material, shared ([`OwnShadowGenerate`]).
        let mut own_materials: HashMap<(u32, VertexKind), u32> = HashMap::new();
        let mut casters = CasterMaterials::new(devices.cloned());
        let mut mirror_meshes: HashMap<(u32, VertexKind, bool), [Option<u32>; 2]> = HashMap::new();
        let mut object_mirrors: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut mirrors = Vec::new();
        let mut mirrored_instances = 0;
        for (index, instance) in scene.instances.iter().enumerate() {
            if !instance.tags.intersects(CASTS) || instance.tags.intersects(DrawableTags::SKY) {
                continue;
            }
            let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
            let vertex = crate::app::model_preview::next::stages::executor::vertex_kind(instance.tags);
            // Tests' before/after shots: `BABOON_SHADOWGEN_OFF=1` casts every
            // part through the shared depth-only caster, as before.
            #[cfg(test)]
            let off = std::env::var_os("BABOON_SHADOWGEN_OFF").is_some_and(|v| v == "1");
            #[cfg(not(test))]
            let off = false;
            let own = |part: &MeshPart| !off && scene.materials.get(part.material.0 as usize).is_some_and(|m| casts_own_shadow(&*m.passes, vertex));
            // `BABOON_SHADOWGEN_LIST=1`: each caster with an own-pass part, and where.
            #[cfg(test)]
            if std::env::var_os("BABOON_SHADOWGEN_LIST").is_some() && mesh.desc.parts.iter().any(|p| p.kind == PartKind::Opaque && own(p)) {
                let t = instance.transform;
                println!("shadowgen caster: tags {:?} pick {:?} at ({:.2}, {:.2}, {:.2})", instance.tags, instance.pick.decode(), t[9], t[10], t[11]);
            }
            // A turning device's shared parts cast posed (its own-pass parts
            // take its pose through their material's draw values).
            let posed = casters.posed(instance.pick);
            let meshes = *mirror_meshes.entry((instance.mesh.0, vertex, posed)).or_insert_with(|| {
                let desc = &mesh.desc;
                let opaque = || desc.parts.iter().filter(|p| p.kind == PartKind::Opaque);
                let shared_parts: Vec<&MeshPart> = opaque().filter(|p| !own(p)).collect();
                let own_parts: Vec<&MeshPart> = opaque().filter(|p| own(p)).collect();
                let shared = if shared_parts.is_empty() {
                    None
                } else {
                    let material = casters.material(&mut layer.materials, &desc.layout, posed);
                    material.map(|material| {
                        layer.meshes.push(MeshEntry {
                            desc: MeshDesc {
                                layout: desc.layout.clone(),
                                vertices: desc.vertices.clone(),
                                indices: desc.indices.clone(),
                                parts: shared_parts.iter().map(|p| MeshPart { material: MaterialId(material), sort: None, ..(*p).clone() }).collect(),
                                streams: Vec::new(),
                                bounds: desc.bounds,
                            },
                        });
                        (layer.meshes.len() - 1) as u32
                    })
                };
                let own = (!own_parts.is_empty()).then(|| {
                    let parts = own_parts
                        .iter()
                        .map(|p| {
                            let material = *own_materials.entry((p.material.0, vertex)).or_insert_with(|| {
                                let inner = Arc::clone(&scene.materials[p.material.0 as usize].passes);
                                layer.materials.push(MaterialEntry { passes: Arc::new(OwnShadowGenerate { inner, vertex }) });
                                (layer.materials.len() - 1) as u32
                            });
                            MeshPart { material: MaterialId(material), sort: None, ..(*p).clone() }
                        })
                        .collect::<Vec<_>>();
                    stats.own_shadow_parts += parts.len();
                    layer.meshes.push(MeshEntry {
                        desc: MeshDesc {
                            layout: desc.layout.clone(),
                            vertices: desc.vertices.clone(),
                            indices: desc.indices.clone(),
                            parts,
                            streams: desc.streams.clone(),
                            bounds: desc.bounds,
                        },
                    });
                    (layer.meshes.len() - 1) as u32
                });
                [shared, own]
            });
            if meshes.iter().all(Option::is_none) {
                // No opaque part, or none the layout's position can draw.
                if casters.refused(&mesh.desc.layout) {
                    stats.unmirrored += 1;
                }
                continue;
            }
            mirrored_instances += 1;
            let sphere = instance_sphere(scene, index as u32).unwrap_or_default();
            for local_mesh in meshes.into_iter().flatten() {
                let local = layer.instances.len() as u32;
                layer.instances.push(Instance {
                    mesh: MeshId(local_mesh),
                    transform: instance.transform,
                    lighting: InstanceLighting::None,
                    cubemap: None,
                    fade: FadeRange::default(),
                    cluster: instance.cluster,
                    tags: SHADOW_CASTER,
                    pick: instance.pick,
                });
                mirrors.push((local, sphere));
                if let Some(motion) = scene.moving.get(&(index as u32)) {
                    layer.moving.insert(local, Arc::clone(motion));
                }
                if instance.tags.intersects(DrawableTags::OBJECT)
                    && let crate::app::model_preview::next::scene::instance::Picked::Object(object) = instance.pick.decode()
                {
                    object_mirrors.entry(object).or_default().push(local);
                }
            }
        }
        stats.mirrored_instances = mirrored_instances;
        // `BABOON_SHADOWGEN_LIST=1`: the expensive lights that cast, and where.
        #[cfg(test)]
        if std::env::var_os("BABOON_SHADOWGEN_LIST").is_some() {
            for light in &lights.lights {
                if let Some(tag) = lights.tags.get(light.tag as usize).filter(|tag| tag.expensive() && tag.shadow_casting) {
                    let p = light.position;
                    println!("shadowgen light: {} at ({:.2}, {:.2}, {:.2}) forward {:?}", tag.path, p[0], p[1], p[2], light.forward);
                }
            }
        }
        stats.mirrored_meshes = mirror_meshes.len();

        // Shadow boxes: one per object that may cast (its box is fixed: its
        // lighting does not move).
        let apply_source: Arc<str> = Arc::from(shadow_apply_source(targets.lit.len()));
        let apply_fog = Arc::new(ShadowApplyFog::default());
        let prism = prism_mesh(MaterialId(0));
        let mut boxes = HashMap::new();
        for (index, object) in objects.objects.iter().enumerate() {
            if !object.casts_shadow || object.parent.is_some() || object.instance.is_none() {
                continue;
            }
            let bounds = caster_box(objects, index);
            layer.materials.push(MaterialEntry { passes: Arc::new(ShadowApplyMaterial::new(bounds, &apply_source, &targets, &apply_fog)) });
            let material = MaterialId((layer.materials.len() - 1) as u32);
            let mut desc = prism.clone();
            desc.parts[0].material = material;
            layer.meshes.push(MeshEntry { desc });
            let local = layer.instances.len() as u32;
            layer.instances.push(Instance {
                mesh: MeshId((layer.meshes.len() - 1) as u32),
                transform: box_transform(&bounds),
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: object.cluster,
                tags: SHADOW_VOLUME,
                pick: PickId::new(11, index as u32),
            });
            boxes.insert(index as u32, local);
        }
        stats.shadow_boxes = boxes.len();

        let mut rig = Self { targets, layer: None, object_mirrors, mirrors, boxes, light_volumes: HashMap::new(), flare_quads: Vec::new(), apply_fog, stats };
        super::lights::add_light_volumes(&mut rig, &mut layer, lights);
        super::flares::add_flare_quads(&mut rig, &mut layer, flares, source);
        rig.layer = Some(layer);
        rig
    }

    /// The view's atmosphere constants and `g_exposure`, which every shadow
    /// apply's inscatter reads ([`apply_inscatter`]) until the next view.
    pub fn set_view_fog(&self, atmosphere: AtmosphereConstants, exposure: [f32; 4]) {
        if let Ok(mut fog) = self.apply_fog.0.write() {
            *fog = Some((atmosphere, exposure));
        }
    }

    /// The layer to add to the level once (`Halo3Scene::add_layer`). Its
    /// instances' scene indices start at the scene's instance count before
    /// the add: pass that as `instance_base` to [`Self::frame_stages`].
    pub fn take_layer(&mut self) -> Halo3Layer {
        self.layer.take().unwrap_or_default()
    }

    /// Append the rig's targets to `frame` (built by `halo3_frame`, before
    /// any other target is added): an error, and nothing appended, if the
    /// frame does not have exactly `base` targets.
    #[cfg(test)]
    pub fn append_targets(&self, frame: &mut FrameDesc) -> Result<(), String> {
        if frame.targets.len() != self.targets.base as usize {
            return Err(format!("the frame has {} targets; the rig was built for {}", frame.targets.len(), self.targets.base));
        }
        frame.targets.extend(RigTargets::descs());
        Ok(())
    }

    /// This frame's stages, each at its slot of the level frame: per caster
    /// a generate and an apply stage (slot `Shadows`), per expensive light a
    /// generate (if it casts) and an apply stage (`Lights`), and the flare
    /// resolve and draw (`AfterTransparents`).
    pub fn frame_stages(&self, instance_base: u32, frame: &RigFrame<'_>) -> Vec<(Halo3Slot, StageDesc)> {
        let mut out = Vec::new();
        let shadow = halo3_shadow_casters(frame.objects, frame.view, frame.shadows);
        for caster in &shadow.casters {
            let Some(&box_instance) = self.boxes.get(&caster.object) else { continue };
            let family: Vec<(u32, f32)> = frame
                .objects
                .objects
                .iter()
                .enumerate()
                .filter(|(_, o)| o.root == caster.object)
                .flat_map(|(i, _)| self.object_mirrors.get(&(i as u32)).into_iter().flatten())
                .map(|&local| (instance_base + local, 1.0))
                .collect();
            out.push((Halo3Slot::Shadows, self.generate_stage("halo3 shadow generate", self.targets.object_shadow(), caster.view, family, caster.map_side)));
            let fade = (caster.map_side * 256 + u32::from(caster.alpha)) as f32;
            out.push((Halo3Slot::Shadows, self.volume_stage("halo3 shadow apply", (SHADOW_VOLUME, SHADOW_APPLY), frame.view, vec![(instance_base + box_instance, fade)], self.targets.lit.clone())));
        }
        out.extend(super::lights::light_stages(self, instance_base, frame));
        if frame.flares {
            out.extend(super::flares::flare_stages(self, instance_base, frame.view));
        }
        out
    }

    /// A depth-only stage into `target`, from `view`, drawing `visible`
    /// mirrors into a `side × side` viewport after clearing the target.
    pub(super) fn generate_stage(&self, name: &'static str, target: TargetRef, mut view: View, visible: Vec<(u32, f32)>, side: u32) -> StageDesc {
        view.size = [side, side];
        StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color: Vec::new(), depth: Some(target), inputs: Vec::new() },
            clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
            select: Select { tags: SHADOW_CASTER, pass: PassFilter::Opaque },
            entry: SHADOW_GENERATE,
            order: DrawOrder::StateSorted,
            view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: Some([0, 0, side, side]) })),
            ..StageDesc::default()
        }
    }

    /// A stage drawing the rig's own volumes (`visible`, with their fades)
    /// from the frame's view into `color`.
    pub(super) fn volume_stage(&self, name: &'static str, select: (DrawableTags, EntryName), view: &View, visible: Vec<(u32, f32)>, color: Vec<TargetRef>) -> StageDesc {
        let (tags, entry) = select;
        StageDesc {
            name,
            kind: StageKind::Draw,
            targets: TargetSet { color, depth: None, inputs: Vec::new() },
            select: Select { tags, pass: PassFilter::All },
            entry,
            order: DrawOrder::StateSorted,
            view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: None })),
            ..StageDesc::default()
        }
    }

    /// Every mirror whose original's sphere meets `planes`, layer-local.
    pub(super) fn mirrors_in(&self, planes: &[crate::app::model_preview::next::scene::bounds::Plane]) -> Vec<u32> {
        self.mirrors.iter().filter(|(_, s)| sphere_test(planes, s) != SphereTest::Outside).map(|(local, _)| *local).collect()
    }
}

/// Object `index`'s shadow box ([`shadow_radii`] over its family,
/// [`shadow_box`] along its lighting's shadow direction).
pub fn caster_box(objects: &Halo3LevelObjects, index: usize) -> ShadowBox {
    let o = &objects.objects[index];
    let direction = objects.lights.get(o.light as usize).map_or([0.0, 0.0, -1.0], |l| l.shadow_direction);
    let forward = normalize3(direction);
    let family: Vec<BoundingSphere> = objects.objects.iter().filter(|c| c.root as usize == index).map(|c| c.sphere).collect();
    let (rf, rp) = shadow_radii(o.sphere.center, forward, o.sphere.radius, &family);
    shadow_box(o.sphere.center, forward, rf, rp)
}

/// The box as an instance transform: box-local `[-1, 1]` per axis onto the
/// box.
pub fn box_transform(b: &ShadowBox) -> [f32; 12] {
    let s = |v: [f32; 3], k: f32| v.map(|x| x * k);
    let (f, l, u) = (s(b.forward, b.extents[0]), s(b.left, b.extents[1]), s(b.up, b.extents[2]));
    [f[0], f[1], f[2], l[0], l[1], l[2], u[0], u[1], u[2], b.center[0], b.center[1], b.center[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_alpha_follows_the_lod_rule_and_the_contrast() {
        // reduce to L1 10, radius 1: full to 10, gone at 17.
        assert_eq!(shadow_alpha(5.0, 1.0, 10.0, 1.0, 8.0), 255);
        assert_eq!(shadow_alpha(13.5, 1.0, 10.0, 1.0, 8.0), 127, "half way down the 7-radius ramp");
        assert_eq!(shadow_alpha(17.0, 1.0, 10.0, 1.0, 8.0), 0);
        assert_eq!(shadow_alpha(16.9, 1.0, 10.0, 1.0, 8.0), 0, "0.014 is under the 0.03 cutoff");
        // A larger fade scale pulls the range in.
        assert_eq!(shadow_alpha(6.75, 2.0, 10.0, 1.0, 8.0), 127);
        // Flat lighting casts nothing; contrast 5 halves it.
        assert_eq!(shadow_alpha(5.0, 1.0, 10.0, 1.0, 2.0), 0);
        assert_eq!(shadow_alpha(5.0, 1.0, 10.0, 1.0, 5.0), 127);
    }

    /// The apply's inscatter (`submit_visibility_and_render`): a line in
    /// view depth from `compute_scattering` at the box's near distance to
    /// its far one, nothing without fog. Thicker fog further away; the line
    /// passes through both ends.
    #[test]
    fn the_apply_inscatter_runs_from_the_boxs_near_to_its_far_scattering() {
        let b = shadow_box([20.0, 0.0, 1.0], [0.0, 0.0, -1.0], 1.0, 1.0);
        let eye = [0.0, 0.0, 2.0];
        assert_eq!(apply_inscatter(&super::super::atmosphere::DISABLED, eye, &b), ([0.0; 3], [0.0; 3]), "the control: unfogged");
        let mut c: AtmosphereConstants = [[0.0; 4]; 7];
        c[0] = [0.0, 0.0, -1.0, 0.0];
        c[1] = [2.0, 1.0, 0.5, 1000.0];
        c[2] = [0.02, 0.02, 0.02, 1.0];
        c[3] = [0.01, 0.01, 0.01, -100.0];
        c[4] = [0.3, 0.3, 0.3, 50.0];
        c[5] = [0.2, 0.2, 0.2, 50.0];
        let (scale, offset) = apply_inscatter(&c, eye, &b);
        let near_face: [f32; 3] = std::array::from_fn(|i| b.center[i] - b.forward[i] * b.extents[0]);
        let center: [f32; 3] = std::array::from_fn(|i| near_face[i] + b.forward[i] * b.extents[2]);
        let (r, d) = (length3(b.extents), length3(std::array::from_fn(|i| center[i] - eye[i])));
        let at = |bias: f32| {
            let mut k = c;
            k[0][3] += bias;
            super::super::atmosphere::compute_scattering(&k, eye, center).1
        };
        for (t, want) in [(d - r, at(-r)), (d + r, at(r))] {
            for i in 0..3 {
                assert!((t * scale[i] + offset[i] - want[i]).abs() < 1e-4, "{t}: {scale:?} {offset:?} vs {want:?}");
            }
        }
        assert!(scale.iter().all(|&v| v > 0.0), "more inscatter further in: {scale:?}");
    }

    /// The collection keeps a caster only through a walked cluster that
    /// lists it and sees its sphere or 3× sphere: listed nowhere the walk
    /// reached, it casts no shadow; the casters then follow the collection.
    #[test]
    fn a_caster_the_walk_does_not_reach_is_not_collected() {
        let objects = cube_object(10.0);
        let sphere = objects.objects[0].sphere;
        let region = [RegionCluster { cluster: (0, 1), ..RegionCluster::default() }];
        assert_eq!(halo3_shadow_collection(&objects, &region, &|_| Some((sphere, vec![(0, 1)]))), vec![0], "listed in a walked cluster seen whole");
        assert!(halo3_shadow_collection(&objects, &region, &|_| Some((sphere, vec![(0, 2)]))).is_empty(), "listed only in a cluster the walk left out");
        // A volume that sees neither sphere: everything 100 m past x = −100.
        let far = ClusterVolume { planes: vec![[-1.0, 0.0, 0.0, -100.0]] };
        let unseen = [RegionCluster { cluster: (0, 1), volumes: vec![far], ..RegionCluster::default() }];
        assert!(halo3_shadow_collection(&objects, &unseen, &|_| Some((sphere, vec![(0, 1)]))).is_empty(), "outside its cluster's volumes");
        let view = gate_view();
        let all = halo3_shadow_casters(&objects, &view, &ShadowSettings::default());
        assert_eq!(all.casters.len(), 1, "the control: without a collection the cube casts");
        let none = ShadowSettings { collected: Some(Arc::from(Vec::new())), ..ShadowSettings::default() };
        assert!(halo3_shadow_casters(&objects, &view, &none).casters.is_empty(), "not collected, no caster");
    }

    #[test]
    fn the_quality_and_side_follow_the_resolution() {
        assert_eq!(shadow_quality(1.5, false), (ShadowApplyQuality::Bilinear, 512));
        assert_eq!(shadow_quality(0.5, false), (ShadowApplyQuality::Faster, 256));
        assert_eq!(shadow_quality(0.1, false), (ShadowApplyQuality::Point, 51));
        assert_eq!(shadow_quality(0.001, false), (ShadowApplyQuality::Point, 16), "at least 16");
        assert_eq!(shadow_quality(0.1, true).0, ShadowApplyQuality::Fancy);
    }

    /// Lit from straight above, the box hangs below the object: the camera
    /// sits above it looking down, the object's centre lands mid-map in
    /// depth 0..1, and its whole sphere fits the map.
    #[test]
    fn a_caster_lit_from_above_gets_a_box_below_and_a_camera_above() {
        let center = [10.0, 20.0, 5.0];
        let down = [0.0, 0.0, -1.0];
        let (rf, rp) = shadow_radii(center, down, 1.0, &[BoundingSphere { center, radius: 1.0 }]);
        assert_eq!((rf, rp), (1.0, 1.0));
        let b = shadow_box(center, down, rf, rp);
        // From 1 above the centre, 3 long (2·1 + 0 + 1): its centre 0.5 below.
        assert!((b.extents[0] - 1.5).abs() < 1e-5);
        assert!((b.center[2] - 4.5).abs() < 1e-5, "{:?}", b.center);
        assert!(dot3(b.up, b.forward).abs() < 1e-5 && dot3(b.left, b.forward).abs() < 1e-5);
        let v = shadow_view(&b, 128);
        assert!(v.position[2] > center[2], "the camera is above");
        let clip = v.clip(center);
        assert!(clip[0].abs() < 1e-4 && clip[1].abs() < 1e-4);
        assert!((0.0..=1.0).contains(&(clip[2] / clip[3])));
        for edge in [[11.0, 20.0, 5.0], [10.0, 21.0, 5.0], [9.0, 19.0, 5.0]] {
            let c = v.clip(edge);
            assert!(c[0].abs() <= 1.0 + 1e-4 && c[1].abs() <= 1.0 + 1e-4, "{edge:?} → {c:?}");
        }
        // The ground 1.9 below the centre is still in front of the far plane;
        // 3 below is past it (must disagree).
        let ground = v.clip([10.0, 20.0, 3.1]);
        assert!(ground[2] / ground[3] > 0.0);
        let past = v.clip([10.0, 20.0, 1.0]);
        assert!(past[2] / past[3] < 0.0);
        // A sideways light pushes the box out by max(|f.x|, |f.y|).
        let side = shadow_box(center, normalize3([1.0, 0.0, -1.0]), rf, rp);
        assert!(side.extents[0] > b.extents[0]);
    }

    #[test]
    fn a_childs_sphere_widens_the_box() {
        let center = [0.0; 3];
        let child = BoundingSphere { center: [3.0, 0.0, 0.0], radius: 0.5 };
        let (rf, rp) = shadow_radii(center, [0.0, 0.0, -1.0], 1.0, &[BoundingSphere { center, radius: 1.0 }, child]);
        assert_eq!((rf, rp), (3.5, 1.0), "across the direction it widens, along it not");
    }

    #[test]
    fn the_prism_stays_inside_the_box() {
        let b = shadow_box([0.0; 3], [0.0, 0.0, -1.0], 2.0, 1.0);
        let prism = shadow_prism(&b);
        assert_eq!(prism.len(), 56);
        for p in prism {
            let d: [f32; 3] = std::array::from_fn(|i| p[i] - b.center[i]);
            assert!(dot3(d, b.forward).abs() <= b.extents[0] + 1e-4);
            assert!(dot3(d, b.left).abs() <= b.extents[1] + 1e-4);
            assert!(dot3(d, b.up).abs() <= b.extents[2] + 1e-4);
        }
    }

    #[test]
    fn the_fade_scale_settles_under_the_cap() {
        // Twenty casters at distances 1..20; each casts while d·s < 10.
        let count = |s: f32| (1..=20).filter(|&d| (d as f32) * s < 10.0).count();
        let s = settle_fade_scale(5, 1000, count);
        assert!(count(s) <= 5, "{} cast at scale {s}", count(s));
        assert!(count(s) >= 4, "the scale stops once under the cap: {} at {s}", count(s));
        assert_eq!(settle_fade_scale(5, 1000, |_| 3), 1.0, "a few casters keep the scale at 1");
    }

    // ------------------------------------------------------------------
    // Round 2: the rig's shaders and stages

    fn validate(label: &str, source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
    }

    #[test]
    fn every_rig_shader_validates_in_naga() {
        validate("generate f32x3", &generate_source(VertexFormat::Float32x3).unwrap());
        validate("generate f32x4", &generate_source(VertexFormat::Float32x4).unwrap());
        validate("posed generate f32x3", &posed_generate_source(VertexFormat::Float32x3).unwrap());
        validate("posed generate f32x4", &posed_generate_source(VertexFormat::Float32x4).unwrap());
        assert!(generate_source(VertexFormat::Snorm16x4).is_none(), "a packed position has no caster pass");
        validate("apply, one target", &shadow_apply_source(1));
        validate("apply, two targets", &shadow_apply_source(2));
        validate("light", &super::super::lights::light_apply_source());
        validate("flare resolve", &super::super::flares::flare_resolve_source());
        validate("flare draw", &super::super::flares::flare_draw_source());
    }

    /// GEARPOSE: a two-node fan whose blade (node 1) turns a quarter turn a
    /// frame over five frames, at one turn a second.
    fn turning_fan() -> Arc<super::super::device_animation::DeviceAnimation> {
        use crate::app::model_preview::data::RenderModelPreviewNode;
        use blam_sim::animations::animation_pose::PreviewNodeTransform;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let node = |name: &str, parent: i16| RenderModelPreviewNode { name: name.to_owned(), parent, bind_rotation: [0.0, 0.0, 0.0, 1.0], bind_translation: [0.0; 3], inverse_bind: identity };
        let turn = |k: f32| {
            let half = k * std::f32::consts::FRAC_PI_4;
            PreviewNodeTransform { rotation: [0.0, 0.0, half.sin(), half.cos()], translation: [0.0; 3], scale: 1.0 }
        };
        let frames: Vec<Vec<PreviewNodeTransform>> = (0..5).map(|f| vec![turn(0.0), turn(f as f32)]).collect();
        let names = vec!["fan_cage".to_owned(), "fan".to_owned()];
        Arc::new(super::super::device_animation::DeviceAnimation::new(&[node("fan_cage", -1), node("fan", 0)], &names, &frames, 0.0, 1.0))
    }

    /// The ground and the cube, the cube's mesh on the objects' skinned
    /// layout (its bytes unread here), with a second still cube (object 1)
    /// beside it.
    fn skinned_scene() -> Scene {
        let mut scene = scenes::ground_and_cube();
        let layout = super::super::materials::skinned_layout();
        let cube = &mut scene.meshes[1].desc;
        cube.vertices = Arc::from(vec![0u8; 24 * layout.stride as usize]);
        cube.layout = layout;
        let beside = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 3.0, 0.0, 1.0];
        let still = Instance { pick: PickId::object(1), transform: beside, ..scene.instances[1].clone() };
        scene.instances.push(still);
        scene
    }

    /// The rig's mirrors over `scene` (`devices`), added to a level scene:
    /// the scene and each mirror (scene index) by the pick it copies.
    fn mirrored(scene: Scene, devices: Option<&super::super::device_animation::DeviceAnimations>) -> (Scene, HashMap<PickId, u32>) {
        let objects = Halo3LevelObjects::default();
        let (lights, flares) = (Default::default(), Default::default());
        let mut rig = Halo3LightingRig::with_devices(&scene, &objects, devices, &lights, &flares, &missing_source(), gate_targets());
        let mut level = super::super::level_frame::Halo3Scene { scene, ..Default::default() };
        let base = level.scene.instances.len();
        level.add_layer(rig.take_layer());
        let mirrors = (base..level.scene.instances.len())
            .filter(|&i| level.scene.instances[i].tags == SHADOW_CASTER)
            .map(|i| (level.scene.instances[i].pick, i as u32))
            .collect();
        (level.scene, mirrors)
    }

    /// The generate uniforms of mirror `instance`'s first part at scene
    /// time `time`.
    fn generate_uniforms(scene: &mut Scene, instance: u32, time: f32) -> Vec<u8> {
        scene.constants.view.time = time;
        let view = gate_view();
        let mesh = scene.instances[instance as usize].mesh;
        let material = Arc::clone(&scene.materials[scene.meshes[mesh.0 as usize].desc.parts[0].material.0 as usize].passes);
        let pass = material.pass(SHADOW_GENERATE, VertexKind::Skinned).expect("a generate pass");
        let draw = DrawContext { stage: "test", view: &view, scene: &*scene, instance, instances: &[instance], mesh, part: 0, pass: &pass };
        material.draw_uniforms(SHADOW_GENERATE, &draw)
    }

    /// GEARPOSE: a turning gear's caster is skinned by its pose at the
    /// view's time: its generate rows differ between 0 s and 0.3 s, and its
    /// draws do not merge. Controls: the still object beside it (no
    /// animation) keeps the shared position-only caster, whose uniforms are
    /// the same (none) at both times; with no devices the gear's caster is
    /// the still one too.
    #[test]
    fn a_turning_gears_caster_follows_its_pose() {
        let devices: super::super::device_animation::DeviceAnimations = Arc::from(vec![Some(turning_fan()), None]);
        let (mut scene, mirrors) = mirrored(skinned_scene(), Some(&devices));
        let (gear, still) = (mirrors[&PickId::object(0)], mirrors[&PickId::object(1)]);
        let (early, late) = (generate_uniforms(&mut scene, gear, 0.0), generate_uniforms(&mut scene, gear, 0.3));
        assert_eq!(early.len(), POSED_CASTER_NODES * 3 * 16, "the node rows");
        assert_ne!(early, late, "the gear's caster turns");
        let gear_material = &scene.materials[scene.meshes[scene.instances[gear as usize].mesh.0 as usize].desc.parts[0].material.0 as usize];
        assert!(!gear_material.passes.merges_instances(SHADOW_GENERATE), "each gear draws its own rows");
        // Node 1 at 0.3 s: frame 1.2 of 4, about a quarter turn, x onto y.
        let float = |bytes: &[u8], i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        assert!((float(&early, 12) - 1.0).abs() < 1e-5 && float(&late, 12) < 0.3, "row 3 x: {} → {}", float(&early, 12), float(&late, 12));
        let (a, b) = (generate_uniforms(&mut scene, still, 0.0), generate_uniforms(&mut scene, still, 0.3));
        assert!(a.is_empty() && a == b, "control: the still object's caster is unchanged");
        let (mut plain, plain_mirrors) = mirrored(skinned_scene(), None);
        let gear = plain_mirrors[&PickId::object(0)];
        assert!(generate_uniforms(&mut plain, gear, 0.3).is_empty(), "control: no devices, no pose");
    }

    /// GEARPOSE: a mirror of an instance that moves ([`Scene::moving`])
    /// moves with it: its placement this frame is the motion's. Control: the
    /// still object's mirror stays at its own placement.
    #[test]
    fn a_moving_casters_mirror_moves_with_it() {
        struct Rising;
        impl crate::app::model_preview::next::scene::InstanceMotion for Rising {
            fn transform_at(&self, time: f32) -> Option<[f32; 12]> {
                Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0 + time])
            }
        }
        let mut scene = skinned_scene();
        scene.moving.insert(1, Arc::new(Rising));
        let (mut scene, mirrors) = mirrored(scene, None);
        let (moving, still) = (mirrors[&PickId::object(0)], mirrors[&PickId::object(1)]);
        scene.constants.view.time = 2.0;
        assert_eq!(scene.instance_now(moving).expect("placed").transform[11], 3.0, "the mirror rose with its caster");
        assert_eq!(scene.placed(1), scene.placed(moving), "the mirror is where its caster is");
        assert_eq!(scene.placed(still), Some(scene.instances[2].transform), "control: a still caster's mirror stays");
        // Reach and Halo 4 push their mirrors into the scene: the same rule.
        let mut direct = skinned_scene();
        direct.moving.insert(1, Arc::new(Rising));
        direct.instances.push(direct.instances[1].clone());
        follow_moving(&mut direct, 1);
        direct.instances.push(direct.instances[2].clone());
        follow_moving(&mut direct, 2);
        direct.constants.view.time = 2.0;
        assert_eq!(direct.placed(3).map(|t| t[11]), Some(3.0));
        assert!(!direct.moving.contains_key(&4), "control: a still caster's mirror does not move");
    }

    #[test]
    fn matrices_invert_and_volumes_face_out() {
        let camera = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: 1.0, y: -4.0, z: 3.0 },
            yaw: 1.2,
            pitch: -0.5,
            fov_y: 1.0,
            speed: 1.0,
        };
        let vp = camera.view([320, 200]).view_projection();
        let inverse = invert4(&vp).expect("invertible");
        let id = crate::app::model_preview::next::camera::projection::mat_mul(&vp, &inverse);
        for (c, column) in id.iter().enumerate() {
            for (r, v) in column.iter().enumerate() {
                assert!((v - if c == r { 1.0 } else { 0.0 }).abs() < 1e-3, "{id:?}");
            }
        }
        assert!(invert4(&[[0.0; 4]; 4]).is_none());
        // Every face of the prism and the cube points away from its centre.
        for desc in [prism_mesh(MaterialId(0)), super::super::lights::cube_mesh(MaterialId(0))] {
            let p = |i: u32| -> [f32; 3] {
                let at = i as usize * 12;
                std::array::from_fn(|k| f32::from_le_bytes(desc.vertices[at + k * 4..at + k * 4 + 4].try_into().unwrap()))
            };
            let count = desc.vertices.len() / 12;
            let center = (0..count as u32).fold([0.0; 3], |a, i| std::array::from_fn(|k| a[k] + p(i)[k] / count as f32));
            for t in desc.indices.chunks(3) {
                let [a, b, c] = [p(t[0]), p(t[1]), p(t[2])];
                let n = cross3(std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
                let mid: [f32; 3] = std::array::from_fn(|k| (a[k] + b[k] + c[k]) / 3.0 - center[k]);
                assert!(dot3(n, mid) >= 0.0, "an inward face");
            }
        }
        // The box transform puts the unit corners on the box.
        let b = shadow_box([1.0, 2.0, 3.0], [0.0, 0.0, -1.0], 2.0, 1.0);
        let t = box_transform(&b);
        let corner = crate::app::model_preview::next::scene::bounds::transform_point(&t, [1.0, 1.0, 1.0]);
        assert!((0..3).all(|k| (corner[k] - b.world([1.0, 1.0, 1.0])[k]).abs() < 1e-5));
        assert_eq!(RigTargets::halo3().base, 15, "after the level frame's fifteen targets");
        assert_eq!(RigTargets::halo3().flare_occlusion(), TargetRef::Frame(17));
    }

    // A ground plane and a unit cube over it, a white plain material.
    mod scenes {
        use std::sync::Arc;

        use crate::app::model_preview::next::scene::bounds::Aabb;
        use crate::app::model_preview::next::scene::{
            DrawableTags, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId,
            Scene, VertexLayout,
        };
        use crate::app::model_preview::next::stages::plain::PlainMaterial;

        fn mesh(quads: &[([f32; 3], [[f32; 3]; 4])]) -> MeshDesc {
            let mut vertices = Vec::new();
            let mut indices = Vec::new();
            let mut points = Vec::new();
            for (n, corners) in quads {
                let base = (vertices.len() / 32) as u32;
                for c in corners {
                    for v in c.iter().chain(n.iter()).chain([0.0f32, 0.0].iter()) {
                        vertices.extend_from_slice(&v.to_le_bytes());
                    }
                    points.push(*c);
                }
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
            let count = indices.len() as u32;
            MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count: count, material: MaterialId(0), kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb::from_points(points),
            }
        }

        /// Ground at z = 0 (instance 0, structure) and a unit cube centred at
        /// (0, 0, 1) (instance 1, object 0).
        pub fn ground_and_cube() -> Scene {
            let s = 10.0;
            let ground = mesh(&[([0.0, 0.0, 1.0], [[-s, -s, 0.0], [s, -s, 0.0], [s, s, 0.0], [-s, s, 0.0]])]);
            let h = 0.5;
            let faces = [
                ([1.0, 0.0, 0.0], [[h, -h, -h], [h, h, -h], [h, h, h], [h, -h, h]]),
                ([-1.0, 0.0, 0.0], [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]]),
                ([0.0, 1.0, 0.0], [[-h, h, -h], [-h, h, h], [h, h, h], [h, h, -h]]),
                ([0.0, -1.0, 0.0], [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]]),
                ([0.0, 0.0, 1.0], [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]]),
                ([0.0, 0.0, -1.0], [[-h, -h, -h], [-h, h, -h], [h, h, -h], [h, -h, -h]]),
            ];
            let cube = mesh(&faces);
            let place = |mesh: u32, z: f32, tags: DrawableTags, pick: PickId| Instance {
                mesh: MeshId(mesh),
                transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, z],
                lighting: InstanceLighting::None,
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags,
                pick,
            };
            Scene {
                bounds: ground.bounds.union(cube.bounds),
                meshes: vec![MeshEntry { desc: ground }, MeshEntry { desc: cube }],
                materials: vec![MaterialEntry { passes: Arc::new(PlainMaterial::new([0.8, 0.8, 0.8, 1.0])) }],
                instances: vec![
                    place(0, 0.0, DrawableTags::STRUCTURE, PickId::instance(0)),
                    place(1, 1.0, DrawableTags::OBJECT, PickId::object(0)),
                ],
                ..Scene::default()
            }
        }
    }

    /// The cube as a casting object lit from straight above.
    fn cube_object(reduce_to_l1: f32) -> Halo3LevelObjects {
        use blam_sim::geometry::geometry_sampling::Sh9Light;
        use blam_sim::objects::object_placement::ObjectType;
        use blam_sim::scenario::scenario_constants::BspMask;
        use super::super::objects::{Halo3LevelObject, Halo3ObjectDefinition, Halo3ObjectLight};
        use crate::app::model_preview::next::scene::{FadeRange, RegionMask};
        let light = Halo3ObjectLight::new(Sh9Light { dominant_direction: [0.0, 0.0, 1.0], dominant_intensity: [1.0; 3], contrast: 8.0, ..Sh9Light::default_sample() });
        Halo3LevelObjects {
            objects: vec![Halo3LevelObject {
                created: 0,
                placement: 0,
                kind: ObjectType::Biped,
                definition: Some(0),
                model: Some(0),
                name: None,
                variant: String::new(),
                regions: RegionMask::default(),
                change_colors: [[1.0; 3]; 4],
                transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
                sphere: BoundingSphere { center: [0.0, 0.0, 1.0], radius: 0.87 },
                parent: None,
                root: 0,
                bsps: BspMask::EMPTY,
                cluster: None,
                device: None,
                light: 0,
                casts_shadow: true,
                cubemap: None,
                fade: FadeRange::default(),
                instance: Some(0),
                pose: None,
            }],
            definitions: vec![Halo3ObjectDefinition { reduce_to_l1, ..Default::default() }],
            lights: vec![light],
            ..Default::default()
        }
    }

    fn gate_targets() -> RigTargets {
        RigTargets { base: 0, depth: TargetRef::Depth, albedo: None, normal: None, lit: vec![TargetRef::Hdr] }
    }

    fn missing_source() -> crate::core::source::TagSource {
        crate::core::source::TagSource::LooseFolder {
            root: std::env::temp_dir().join("baboon-b7-rig-test-missing-root"),
            game: None,
            definitions_root: crate::core::bundled::locate_definitions_root(),
        }
    }

    /// Looking at the cube from (0, −4, 3).
    fn gate_view() -> View {
        let camera = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: 0.0, y: -4.0, z: 3.0 },
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: -0.6435,
            fov_y: 1.0,
            speed: 1.0,
        };
        camera.view([256, 256])
    }

    /// The plain frame (prepass, white colour) with `stages` after the
    /// colour stage and the rig's targets.
    fn gate_frame(rig: &Halo3LightingRig, stages: Vec<StageDesc>) -> FrameDesc {
        use crate::app::model_preview::next::stages::plain::{PlainColour, plain_frame};
        let mut frame = plain_frame(PlainColour::Material, false);
        rig.append_targets(&mut frame).expect("the plain frame has no targets of its own");
        let tail = frame.stages.split_off(2);
        frame.stages.extend(stages);
        frame.stages.extend(tail);
        frame
    }

    /// Red of HDR pixel at world `p`, which must be on screen (a pixel past
    /// the right edge would read the next row's first ones).
    fn red_at(shot: &crate::app::model_preview::next::harness::shot::Shot, view: &View, p: [f32; 3]) -> f32 {
        let (pixel, _) = super::super::flares::project(view, p).expect("in front");
        let on_screen = (0.0..view.size[0] as f32).contains(&pixel[0]) && (0.0..view.size[1] as f32).contains(&pixel[1]);
        assert!(on_screen, "{p:?} lands at {pixel:?}, off the {:?} screen", view.size);
        let (x, y) = (pixel[0] as usize, pixel[1] as usize);
        crate::app::model_preview::next::gpu::readback::half_to_f32(shot.hdr[(y * view.size[0] as usize + x) * 4])
    }

    /// `harness::shot::shoot`, redrawn until a frame drew with no pipeline
    /// waiting. `shoot` stops once no pipeline is *pending* after a frame,
    /// which its read-back leaves time for: the workers finish while the
    /// first frame (which drew nothing but its clears) is read back, and
    /// that empty frame is returned. Every gate here then read the clear
    /// colour (0.02) or, against a drawn frame, the whole scene as "added".
    fn shoot(scene: &Scene, frame: &FrameDesc, view: &View) -> crate::app::model_preview::next::harness::shot::Shot {
        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        let gpu = crate::app::model_preview::next::harness::device::gpu().expect("a windowless adapter");
        let targets = crate::app::model_preview::next::gpu::SceneTargets::new(gpu, view.size);
        let mut caches = ResourceCaches::new(gpu, Budget::UNLIMITED);
        let visible = crate::app::model_preview::next::scene::cull(scene, view, None);
        for _ in 0..16 {
            let shot = crate::app::model_preview::next::harness::shot::shoot_into(gpu, &targets, |encoder| {
                crate::app::model_preview::next::stages::run_frame(gpu, frame, scene, &visible, &mut caches, view, encoder, &targets)
            });
            if shot.stats.draws_waiting == 0 {
                assert_eq!(shot.stats.pipelines_failed, 0, "{:?}", shot.stats.errors);
                assert!(shot.stats.draws > 0, "the frame draws");
                return shot;
            }
            caches.pipelines.wait_idle();
        }
        panic!("pipelines never finished");
    }

    struct Gate {
        scene: Scene,
        rig: Halo3LightingRig,
        base: u32,
    }

    fn gate(objects: &Halo3LevelObjects, lights: &super::super::lights::Halo3Lights, flares: &super::super::flares::Halo3Flares) -> Gate {
        let scene = scenes::ground_and_cube();
        let mut rig = Halo3LightingRig::new(&scene, objects, lights, flares, &missing_source(), gate_targets());
        let mut level = super::super::level_frame::Halo3Scene { scene, ..Default::default() };
        let base = level.scene.instances.len() as u32;
        level.add_layer(rig.take_layer());
        Gate { scene: level.scene, rig, base }
    }

    /// A caster's generate and apply stages darken the ground under it: the
    /// pixel under the cube reads under half the open ground's. Controls:
    /// the generate stage drawing no mirror (an empty map) darkens nothing;
    /// a caster out of its fade range (`reduce to L1` 0, 4 units away, 7
    /// radii 6.1: still cast) against one past it (no stage at all).
    #[test]
    fn a_casters_shadow_darkens_the_ground_under_it_and_only_there() {
        let Some(_gpu) = crate::app::model_preview::next::harness::device::gpu_for("a_casters_shadow_darkens_the_ground_under_it_and_only_there") else { return };
        let objects = cube_object(100.0);
        let g = gate(&objects, &Default::default(), &Default::default());
        assert_eq!((g.rig.stats.mirrored_instances, g.rig.stats.shadow_boxes), (2, 1));
        let view = gate_view();
        let settings = ShadowSettings::default();
        let caps = super::super::lights::LightCaps::default();
        let frame_in = RigFrame { objects: &objects, lights: &Default::default(), view: &view, shadows: &settings, caps: &caps, flares: false };
        let stages: Vec<StageDesc> = g.rig.frame_stages(g.base, &frame_in).into_iter().map(|(_, s)| s).collect();
        assert_eq!(stages.len(), 2, "one caster: generate and apply");
        let under = [0.0, -0.3, 0.0];
        // Beside the box (its half width 0.87), on screen: (3, −0.3, 0)
        // projected past the right edge (x 275 of 256).
        let open = [1.5, -0.3, 0.0];
        let shot = shoot(&g.scene, &gate_frame(&g.rig, stages.clone()), &view);
        println!("shadow gate: errors {:?}, frame textures {}", shot.stats.errors, shot.stats.frame_textures);
        let (dark, light) = (red_at(&shot, &view, under), red_at(&shot, &view, open));
        println!("shadow gate: under the cube {dark}, open ground {light}");
        assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
        assert!(light > 0.1, "the open ground is drawn");
        assert!(dark < 0.5 * light, "the shadow darkens the ground under the cube");
        // Control: the map from no caster.
        let mut empty = stages;
        if let Some(view) = &mut empty[0].view {
            Arc::make_mut(view).visible = Some(VisibleSet { instances: Vec::new(), objects: Vec::new() });
        }
        let shot = shoot(&g.scene, &gate_frame(&g.rig, empty), &view);
        let (dark, light) = (red_at(&shot, &view, under), red_at(&shot, &view, open));
        println!("shadow gate control (empty map): under {dark}, open {light}");
        assert!(dark > 0.9 * light, "with nothing in the map nothing is darkened");
        // Past its fade range the caster has no stages.
        let far = cube_object(0.0);
        let far_view = crate::app::model_preview::next::camera::FreeCamera {
            position: blam_tags::math::RealPoint3d { x: 0.0, y: -12.0, z: 3.0 },
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: -0.2,
            fov_y: 1.0,
            speed: 1.0,
        }
        .view([256, 256]);
        let frame_far = RigFrame { objects: &far, view: &far_view, ..frame_in };
        assert!(g.rig.frame_stages(g.base, &frame_far).is_empty(), "12 units off, past 7 radii, no shadow");
    }

    /// An expensive shadow-casting light over the ground adds light round
    /// the cube and none under it. Control: the same light not casting
    /// lights under the cube too.
    #[test]
    fn an_expensive_light_lights_the_ground_and_its_shadow_map_keeps_the_cube_s_shadow() {
        use super::super::lights::{Halo3Light, Halo3LightTag, Halo3Lights, LightCaps, LightGeometry, LightSource};
        let Some(_gpu) = crate::app::model_preview::next::harness::device::gpu_for("an_expensive_light_lights_the_ground_and_its_shadow_map_keeps_the_cube_s_shadow") else { return };
        let lights_with = |casting: bool| {
            let tag = Halo3LightTag {
                path: "t".into(),
                allow_shadows_and_gels: true,
                shadow_casting: casting,
                first_person_only: false,
                never_priority_cull: true,
                frustum: true,
                maximum_distance: 10.0,
                near_width: 0.2,
                height_scale: 1.0,
                field_of_view: 1.6,
                color: None,
                intensity: None,
                gel: None,
                diffusion: 1.0,
                smoothness: 1.0,
                spherical: 0.0,
                destroy_after: 0.0,
                priority: (0, 0, 0),
                lens_flare: None,
            };
            let geometry = LightGeometry { frustum: true, radius: 10.0, near_width: 0.2, height_scale: 1.0, field_of_view: 1.6, falloff: 10.0, cutoff: 10.0 };
            Halo3Lights {
                tags: vec![tag],
                lights: vec![Halo3Light {
                    source: LightSource::Scenario(0),
                    tag: 0,
                    position: [0.0, 0.0, 3.0],
                    forward: [0.0, 0.0, -1.0],
                    up: [1.0, 0.0, 0.0],
                    target: [0.0, 0.0, -7.0],
                    geometry,
                    cinematic_only: false,
                    tint: None,
                    effect: None,
                }],
                ..Default::default()
            }
        };
        let objects = Halo3LevelObjects::default();
        let view = gate_view();
        let settings = ShadowSettings::default();
        let caps = LightCaps { intensity_scale: 20.0, ..LightCaps::default() };
        let under = [0.0, -0.3, 0.0];
        let lit = [1.5, -0.3, 0.0];
        let mut added = Vec::new();
        for casting in [true, false] {
            let lights = lights_with(casting);
            let g = gate(&objects, &lights, &Default::default());
            assert_eq!(g.rig.stats.light_volumes, 1);
            let frame_in = RigFrame { objects: &objects, lights: &lights, view: &view, shadows: &settings, caps: &caps, flares: false };
            let stages: Vec<StageDesc> = g.rig.frame_stages(g.base, &frame_in).into_iter().map(|(_, s)| s).collect();
            assert_eq!(stages.len(), if casting { 2 } else { 1 });
            let base = shoot(&g.scene, &gate_frame(&g.rig, Vec::new()), &view);
            let shot = shoot(&g.scene, &gate_frame(&g.rig, stages), &view);
            assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
            let diff = |p| red_at(&shot, &view, p) - red_at(&base, &view, p);
            added.push((diff(under), diff(lit)));
        }
        println!("light gate: (under, lit) added, casting {:?}, not casting {:?}", added[0], added[1]);
        assert!(added[0].1 > 0.01, "the light adds round the cube");
        assert!(added[0].0 < 0.1 * added[0].1, "its shadow map keeps light from under the cube");
        assert!(added[1].0 > 0.5 * added[1].1, "control: not casting, the light reaches under the cube");
    }

    /// Flares: one in the open adds light at its pixel, one inside the cube
    /// (its patch behind the cube's face) adds none — the resolve's
    /// fraction reaching the draw in the same frame.
    #[test]
    fn a_flare_draws_where_its_patch_is_seen_and_not_where_it_is_hidden() {
        use super::super::flares::{FlareOffset, FlareOwner, FlareSource, Halo3FlareTag, Halo3Flares};
        let Some(_gpu) = crate::app::model_preview::next::harness::device::gpu_for("a_flare_draws_where_its_patch_is_seen_and_not_where_it_is_hidden") else { return };
        let tag = Halo3FlareTag {
            path: "f".into(),
            tests_occlusion: true,
            first_person_only: false,
            falloff: 0,
            occlusion_offset: 0.0,
            offset_direction: FlareOffset::TowardViewer,
            inner_share: 1.0,
            radius: [0.3, 0.3],
            radius_by_distance: false,
            bitmap: None,
            bitmap_index: 0,
            color: [1.0; 3],
            modulation: 0.0,
            tint_power: 4.0,
            brightness: [1.0; 2],
            legacy: false,
        };
        // On screen with its whole quad (x ≈ 206 of 256, half size ≈ 19
        // pixels); (2, −1, 1) sat on the right edge.
        let open = [1.2, -1.0, 1.0];
        let hidden = [0.0, 0.0, 1.0];
        let source = |p: [f32; 3], i: u32| FlareSource { owner: FlareOwner::Light(i), tag: 0, position: p, forward: [1.0, 0.0, 0.0], tint: [1.0; 3], scale: 1.0 };
        let flares = Halo3Flares { tags: vec![tag], sources: vec![source(open, 0), source(hidden, 1)], warnings: Vec::new() };
        let objects = Halo3LevelObjects::default();
        let g = gate(&objects, &Default::default(), &flares);
        assert_eq!(g.rig.stats.flares, 2);
        let view = gate_view();
        let settings = ShadowSettings::default();
        let caps = super::super::lights::LightCaps::default();
        let frame_in = RigFrame { objects: &objects, lights: &Default::default(), view: &view, shadows: &settings, caps: &caps, flares: true };
        let stages: Vec<StageDesc> = g.rig.frame_stages(g.base, &frame_in).into_iter().map(|(_, s)| s).collect();
        assert_eq!(stages.len(), 2, "resolve and draw");
        let base = shoot(&g.scene, &gate_frame(&g.rig, Vec::new()), &view);
        let shot = shoot(&g.scene, &gate_frame(&g.rig, stages), &view);
        assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
        let diff = |p| red_at(&shot, &view, p) - red_at(&base, &view, p);
        let (seen, behind) = (diff(open), diff(hidden));
        println!("flare gate: added at the open flare {seen}, at the hidden one {behind}");
        assert!(seen > 0.5, "the open flare draws (white bitmap: 2 × brightness)");
        assert!(behind.abs() < 1e-3, "the hidden flare draws nothing");
    }

    /// Halo 3's and ODST's casters draw a part through its material's own
    /// `shadow_generate` where the method alpha-tests (the generate's pixel
    /// stage clips, so the shadow is cut out as the part is), as
    /// `c_object_renderer::render_shadows_generate` and
    /// `c_structure_renderer::render_shadows_generate` draw entry 10. With
    /// the kit: `leaf` (a `shader_foliage`, alpha-tested) has the pass, its
    /// pixel stage discarding, as an object material and as a level
    /// (instanced geometry) material; the rig's mirrors of it answer the
    /// generate entry with that pass. The control `solid` (alpha test off)
    /// has none, and its mirrors keep the shared depth-only caster (no
    /// pixel stage, a full shadow).
    fn alpha_tested_parts_cast_through_their_own_shadow_generate(game: crate::core::game::GameId, leaf: &str, solid: &str) {
        use super::super::level_frame::{Halo3LevelState, Halo3MaterialBuilder, MaterialAsk, base_layout};
        use super::super::lightmaps::Halo3Lighting;
        use super::super::materials::skinned_layout;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            eprintln!("no {game:?} kit, skipped");
            return;
        };
        let foliage = (*b"rmfl", "shader_foliage");
        let shader = (*b"rmsh", "shader");
        // The object materials.
        let mut kit = KitObjects::new(&source);
        let leaf_object = kit.material(leaf, foliage);
        let solid_object = kit.material(solid, shader);
        let pass = leaf_object.pass(SHADOW_GENERATE, VertexKind::Rigid).expect("the leaf's own shadow pass");
        let fragment = pass.fragment.and_then(|id| leaf_object.stage(id)).expect("a pixel stage");
        let StageSource::Glsl { source: text, .. } = &fragment.source else { panic!("translated GLSL") };
        assert!(text.contains("discard"), "the leaf's shadow_generate alpha-tests");
        assert!(solid_object.pass(SHADOW_GENERATE, VertexKind::Rigid).is_none(), "control: alpha test off, no own pass");
        // The level materials (instanced geometry).
        let state = Arc::new(Halo3LevelState::default());
        let mut builder = Halo3MaterialBuilder::new(&source, &crate::core::bundled::locate_definitions_root(), state);
        let refs = [(leaf, foliage.1), (solid, shader.1)].map(|(path, group)| blam_sim::tag_files::TagRef { group: group.to_owned(), path: path.to_owned() });
        for (k, method) in refs.iter().enumerate() {
            builder.request(MaterialAsk { bsp: 0, material: k as u16, method: Some(method), lighting: Halo3Lighting::Default, vertex: VertexKind::Rigid, per_vertex_layout: false, colour: [1.0; 4] });
        }
        let (level, _, stats, _) = builder.finish_with_methods();
        assert!(casts_own_shadow(&*level[0].passes, VertexKind::Rigid), "the leaf's level material: {:?}", stats.failures);
        assert!(!casts_own_shadow(&*level[1].passes, VertexKind::Rigid), "control: the solid level material");
        // The rig over two objects and two instances.
        let triangle = |layout: VertexLayout, material: u32| {
            let vertices = vec![0u8; layout.stride as usize * 3];
            MeshDesc {
                layout,
                vertices: Arc::from(vertices),
                indices: Arc::from(vec![0u32, 1, 2]),
                parts: vec![MeshPart { index_start: 0, index_count: 3, material: MaterialId(material), kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb::from_points([[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
            }
        };
        let place = |mesh: u32, tags: DrawableTags, pick: PickId| Instance {
            mesh: MeshId(mesh),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick,
        };
        let scene = Scene {
            meshes: [triangle(skinned_layout(), 0), triangle(skinned_layout(), 1), triangle(base_layout(), 2), triangle(base_layout(), 3)].map(|desc| MeshEntry { desc }).into(),
            materials: vec![
                MaterialEntry { passes: leaf_object },
                MaterialEntry { passes: solid_object },
                MaterialEntry { passes: Arc::clone(&level[0].passes) },
                MaterialEntry { passes: Arc::clone(&level[1].passes) },
            ],
            instances: vec![
                place(0, DrawableTags::OBJECT, PickId::object(0)),
                place(1, DrawableTags::OBJECT, PickId::object(1)),
                place(2, DrawableTags::INSTANCE, PickId::instance(0)),
                place(3, DrawableTags::INSTANCE, PickId::instance(1)),
            ],
            ..Scene::default()
        };
        let mut rig = Halo3LightingRig::new(&scene, &Halo3LevelObjects::default(), &Default::default(), &Default::default(), &missing_source(), gate_targets());
        assert_eq!((rig.stats.mirrored_instances, rig.stats.own_shadow_parts), (4, 2));
        let mut level_scene = super::super::level_frame::Halo3Scene { scene, ..Default::default() };
        level_scene.add_layer(rig.take_layer());
        let scene = level_scene.scene;
        // Each mirror's pass as the generate stage gathers it.
        let mut cast: Vec<(PickId, bool)> = Vec::new();
        for instance in scene.instances.iter().filter(|i| i.tags == SHADOW_CASTER) {
            let mesh = &scene.meshes[instance.mesh.0 as usize].desc;
            for part in &mesh.parts {
                let material = &scene.materials[part.material.0 as usize];
                let pass = material.passes.pass(SHADOW_GENERATE, crate::app::model_preview::next::stages::executor::vertex_kind(instance.tags)).expect("every mirror part answers the generate entry");
                assert_eq!(pass.layout, mesh.layout_id(), "the mirror's layout is its pass's");
                cast.push((instance.pick, pass.fragment.is_some()));
            }
        }
        cast.sort_by_key(|(pick, _)| pick.0);
        let mut expected = vec![(PickId::object(0), true), (PickId::object(1), false), (PickId::instance(0), true), (PickId::instance(1), false)];
        expected.sort_by_key(|(pick, _)| pick.0);
        assert_eq!(cast, expected, "the alpha-tested parts clip, the controls cast whole");
    }

    #[test]
    fn halo3_alpha_tested_parts_cast_through_their_own_shadow_generate() {
        alpha_tested_parts_cast_through_their_own_shadow_generate(
            crate::core::game::GameId::Halo3,
            "levels\\multi\\riverworld\\shaders\\riverworld_tree_leafa",
            "objects\\vehicles\\warthog\\shaders\\exterior",
        );
    }

    #[test]
    fn odst_alpha_tested_parts_cast_through_their_own_shadow_generate() {
        alpha_tested_parts_cast_through_their_own_shadow_generate(
            crate::core::game::GameId::Halo3Odst,
            "levels\\dlc\\bunkerworld\\shaders\\bunkerworld_treebranch",
            "objects\\vehicles\\warthog\\shaders\\exterior",
        );
    }

    /// What share of a grid of ground points under a quad caster at z = 1
    /// (UVs 0..1 across it, lit from straight above) its shadow darkens,
    /// with `material` on the quad: the rig's generate and apply stages
    /// drawn on the GPU.
    fn quad_shadow_coverage(material: Arc<dyn MaterialPasses>) -> f32 {
        use super::super::materials::{SKINNED_STRIDE, skinned_layout};
        let mut scene = scenes::ground_and_cube();
        let h = 0.6f32;
        let mut vertices = Vec::new();
        for (x, y, u, v) in [(-h, -h, 0.0f32, 1.0f32), (h, -h, 1.0, 1.0), (h, h, 1.0, 0.0), (-h, h, 0.0, 0.0)] {
            let mut vertex = vec![0u8; SKINNED_STRIDE as usize];
            let floats: [(usize, &[f32]); 6] = [(0, &[x, y, 0.0]), (12, &[0.0, 0.0, 1.0]), (24, &[u, v]), (32, &[1.0, 0.0, 0.0]), (44, &[0.0, 1.0, 0.0]), (72, &[1.0, 0.0, 0.0, 0.0])];
            for (at, values) in floats {
                for (k, value) in values.iter().enumerate() {
                    vertex[at + 4 * k..at + 4 * k + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
            vertices.extend(vertex);
        }
        scene.materials.push(MaterialEntry { passes: material });
        scene.meshes[1].desc = MeshDesc {
            layout: skinned_layout(),
            vertices: Arc::from(vertices),
            indices: Arc::from(vec![0u32, 1, 2, 0, 2, 3]),
            parts: vec![MeshPart { index_start: 0, index_count: 6, material: MaterialId(1), kind: PartKind::Opaque, sort: None }],
            streams: Vec::new(),
            bounds: Aabb::from_points([[-h, -h, 0.0], [h, h, 0.0]]),
        };
        let objects = cube_object(100.0);
        let mut rig = Halo3LightingRig::new(&scene, &objects, &Default::default(), &Default::default(), &missing_source(), gate_targets());
        let mut level = super::super::level_frame::Halo3Scene { scene, ..Default::default() };
        let base = level.scene.instances.len() as u32;
        level.add_layer(rig.take_layer());
        let view = gate_view();
        let settings = ShadowSettings::default();
        let caps = super::super::lights::LightCaps::default();
        let frame = RigFrame { objects: &objects, lights: &Default::default(), view: &view, shadows: &settings, caps: &caps, flares: false };
        let stages: Vec<StageDesc> = rig.frame_stages(base, &frame).into_iter().map(|(_, s)| s).collect();
        assert_eq!(stages.len(), 2, "one caster: generate and apply");
        let shot = shoot(&level.scene, &gate_frame(&rig, stages), &view);
        assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
        println!("quad shadow: {} draws, {} layout mismatches, {} missing textures", shot.stats.draws, shot.stats.layout_mismatches, shot.stats.missing_textures);
        assert_eq!(shot.stats.layout_mismatches, 0, "every mirror part draws");
        let open = red_at(&shot, &view, [1.5, -0.3, 0.0]);
        assert!(open > 0.1, "the open ground is drawn");
        let steps = 9;
        let mut dark = 0;
        for i in 0..steps {
            for j in 0..steps {
                let at = |k: usize| -0.5 + k as f32 / (steps - 1) as f32;
                if red_at(&shot, &view, [at(i), at(j), 0.0]) < 0.5 * open {
                    dark += 1;
                }
            }
        }
        dark as f32 / (steps * steps) as f32
    }

    /// On the GPU: a leaf quad's shadow (`leaf`, alpha-tested, through its
    /// own `shadow_generate`) has holes where the leaf texture's alpha cuts
    /// the quad, while some of it still shadows. Control: the same quad
    /// with `solid` (alpha test off, the shared depth-only caster) shadows
    /// the whole grid.
    fn an_alpha_tested_quads_shadow_is_clipped(game: crate::core::game::GameId, name: &str, leaf: &str, solid: &str) {
        let Some(_gpu) = crate::app::model_preview::next::harness::device::gpu_for(name) else { return };
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            eprintln!("no {game:?} kit, skipped");
            return;
        };
        let mut kit = KitObjects::new(&source);
        let leaf = kit.material(leaf, (*b"rmfl", "shader_foliage"));
        let solid = kit.material(solid, (*b"rmsh", "shader"));
        let clipped = quad_shadow_coverage(leaf);
        let whole = quad_shadow_coverage(solid);
        println!("{name}: quad shadow coverage: leaf {clipped}, solid {whole}");
        assert!(whole > 0.99, "control: the solid quad shadows the whole grid");
        assert!(clipped > 0.0 && clipped < whole - 0.05, "the leaf's shadow is cut out by its alpha test");
    }

    #[test]
    fn halo3_an_alpha_tested_quads_shadow_is_clipped_and_a_solid_ones_is_whole() {
        an_alpha_tested_quads_shadow_is_clipped(
            crate::core::game::GameId::Halo3,
            "halo3_an_alpha_tested_quads_shadow_is_clipped_and_a_solid_ones_is_whole",
            "levels\\multi\\riverworld\\shaders\\riverworld_tree_leafa",
            "objects\\vehicles\\warthog\\shaders\\exterior",
        );
    }

    #[test]
    fn odst_an_alpha_tested_quads_shadow_is_clipped_and_a_solid_ones_is_whole() {
        an_alpha_tested_quads_shadow_is_clipped(
            crate::core::game::GameId::Halo3Odst,
            "odst_an_alpha_tested_quads_shadow_is_clipped_and_a_solid_ones_is_whole",
            "levels\\dlc\\bunkerworld\\shaders\\bunkerworld_treebranch",
            "objects\\vehicles\\warthog\\shaders\\exterior",
        );
    }

    /// Object materials from a kit, as the level's object builder makes them.
    struct KitObjects {
        reader: crate::app::model_preview::load::TagReader,
        caches: crate::app::model_preview::materials::ResolveCaches,
        shaders: super::super::shaders::Halo3Shaders,
    }

    impl KitObjects {
        fn new(source: &crate::core::source::TagSource) -> Self {
            Self {
                reader: crate::app::model_preview::load::TagReader::new(source),
                caches: crate::app::model_preview::materials::resolve_caches(source),
                shaders: super::super::shaders::Halo3Shaders::new(source),
            }
        }

        fn material(&mut self, path: &str, group: ([u8; 4], &str)) -> Arc<super::super::materials::Halo3Material> {
            self.material_with(path, group, super::super::materials::Halo3MaterialExtras::default())
        }

        fn material_with(&mut self, path: &str, (group, extension): ([u8; 4], &str), extras: super::super::materials::Halo3MaterialExtras) -> Arc<super::super::materials::Halo3Material> {
            use crate::app::model_preview::data::RenderModelPreviewMaterial;
            use crate::app::model_preview::next::camera::projection::DepthConvention;
            use super::super::materials::Halo3Material;
            let wanted = RenderModelPreviewMaterial { shader_path: path.to_owned(), shader_group: u32::from_be_bytes(group), ..Default::default() };
            let resolved = crate::app::model_preview::materials::resolve_model_textures_with(&self.reader, &mut self.caches, &[wanted]).remove(0);
            let gen3 = resolved.gen3.unwrap_or_else(|| panic!("{path}: {:?}", resolved.error));
            let tag = self.reader.load(path, extension, group).unwrap_or_else(|e| panic!("{path}: {e}"));
            let method = blam_tags::render_method::RenderMethod::from_tag(&tag).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            Arc::new(Halo3Material::new_with(&mut self.shaders, &method, gen3, DepthConvention::Direct, false, extras).unwrap_or_else(|e| panic!("{path}: {e}")))
        }
    }

    /// The object view's self shadow casts as the object's shadow generate
    /// does (entry 10): with the kit, the leaf method (alpha-tested) built
    /// with the self shadow casts through its own `shadow_generate`, its
    /// pixel stage discarding, its vertex stage laying the self shadow map's
    /// depth (GL's window depth plus the caster's bias); the control, the
    /// warthog's `exterior` (alpha test off), keeps the depth-only caster
    /// (no pixel stage).
    fn the_self_shadow_casts_through_the_own_shadow_generate(game: crate::core::game::GameId, leaf: &str) {
        use super::super::materials::Halo3MaterialExtras;
        use super::super::self_shadow::SELF_SHADOW_GENERATE;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            eprintln!("no {game:?} kit, skipped");
            return;
        };
        let mut kit = KitObjects::new(&source);
        let extras = Halo3MaterialExtras { self_shadow: true, ..Halo3MaterialExtras::default() };
        let leaf = kit.material_with(leaf, (*b"rmfl", "shader_foliage"), extras);
        let solid = kit.material_with("objects\\vehicles\\warthog\\shaders\\exterior", (*b"rmsh", "shader"), extras);
        assert!(leaf.casts_own_self_shadow(), "{:?}", leaf.skipped());
        let pass = leaf.pass(SELF_SHADOW_GENERATE, VertexKind::Skinned).expect("the leaf's self shadow caster");
        let fragment = pass.fragment.and_then(|id| leaf.stage(id)).expect("a pixel stage");
        let StageSource::Glsl { source: text, .. } = &fragment.source else { panic!("translated GLSL") };
        assert!(text.contains("discard"), "the caster alpha-tests");
        let vertex = leaf.stage(pass.vertex).expect("the vertex stage");
        let StageSource::Glsl { source: text, .. } = &vertex.source else { panic!("translated GLSL") };
        assert!(text.contains("gl_Position.z = gl_Position.z * 0.5 + gl_Position.w * (0.003 + 0.5);"), "the self shadow map's depth");
        assert!(solid.casts_self_shadow() && !solid.casts_own_self_shadow());
        let pass = solid.pass(SELF_SHADOW_GENERATE, VertexKind::Skinned).expect("control: the depth-only caster");
        assert!(pass.fragment.is_none(), "control: no pixel stage");
    }

    #[test]
    fn halo3_the_self_shadow_casts_through_the_own_shadow_generate() {
        the_self_shadow_casts_through_the_own_shadow_generate(crate::core::game::GameId::Halo3, "levels\\multi\\riverworld\\shaders\\riverworld_tree_leafa");
    }

    #[test]
    fn odst_the_self_shadow_casts_through_the_own_shadow_generate() {
        the_self_shadow_casts_through_the_own_shadow_generate(crate::core::game::GameId::Halo3Odst, "levels\\dlc\\bunkerworld\\shaders\\bunkerworld_treebranch");
    }
}
