//! Halo 3's object shadows: which objects cast this frame, how strongly,
//! and each caster's box, camera, map size and apply shader. Owned by B-7.
//!
//! `c_lightmap_shadows_view::render` (Ares
//! `render/render_lightmap_shadows.cpp:1313`, G `0x1802A05F4`, 2-h3-placed
//! §3): every visible root object that casts (`render_object_has_lightmap_
//! shadow`, [`super::objects::casts_lightmap_shadow`]) with a shadow alpha
//! above zero gets its own orthographic map along its lighting's shadow
//! direction; there is no hard cap, the fade range shrinks instead. The map
//! is then applied in screen space inside an octagonal prism round the box.
//!
//! What this file gives is the data each caster's passes need. The passes
//! are not drawn here: the executor draws a frame from one view, and a
//! generate pass per caster needs a stage that overrides the view; the
//! apply needs explicit shaders 52 (`shadow_geometry`, stencil 64) and
//! 76–79 ([`ShadowApplyQuality`]).

use super::objects::{Halo3LevelObjects, cross3, dot3, length3, normalize3};
use super::shaders::ShadowApplyQuality;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::{DepthConvention, Mat4, look_along};
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, SphereTest, sphere_test};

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
pub const GENERATE_DEPTH_BIAS: f32 = 0.003;

/// The throttles' shadow settings (the default tag for one window: 5
/// casters, `shadow quality lod` 0.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowSettings {
    /// `shadow generate count`; 0 turns shadows off.
    pub max_casters: usize,
    pub quality_lod: f32,
    /// A cinematic or screenshot: the 4×4 apply.
    pub cinematic: bool,
    /// The camera's `field_of_view_scale`.
    pub fov_scale: f32,
}

impl Default for ShadowSettings {
    fn default() -> Self {
        Self { max_casters: 5, quality_lod: 0.7, cinematic: false, fov_scale: 1.0 }
    }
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
        .filter(|(_, o)| {
            // An off-screen caster stays while its 3× sphere is in view.
            let potential = BoundingSphere { center: o.sphere.center, radius: o.sphere.radius * 3.0 };
            sphere_test(&planes, &potential) != SphereTest::Outside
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
}
