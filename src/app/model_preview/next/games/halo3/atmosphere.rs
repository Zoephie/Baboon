//! Halo 3's atmosphere for a view: which `sky_atm_parameters` settings the
//! camera's clusters blend, their weighted sum, the sun, and the seven
//! vertex constants every lit entry point fogs with. Owned by B-6.
//!
//! Sources (1-h3-level.md part D):
//! - `get_atmosphere_setting(cluster)` (dll `0x1801C4DE0`, D.2.1): a
//!   cluster's palette index, or `settings[0]` for NONE.
//! - `compute_single_cluster_weight` (Ares `atmosphere.cpp:1217-1239`,
//!   D.2.2): `w = 1` if `R ≤ F`, else `clamp((R − d)/(R − F), 0, 1)^P`.
//! - `accumulate_atmosphere_settings` (dll `0x1801C4F44`, D.2.3): a plain
//!   weighted sum of every enabled setting's fields.
//! - `get_sun_parameters` / `get_sun_constants_from_sky` (dll `0x1801C4B6C`,
//!   `0x1801C4A24`, D.3.2): the override sun from colour, intensity, pitch
//!   and heading through CIE xyY; else the sky's last `sky lights` element;
//!   else white straight down.
//! - `set_constant` (dll `0x1801C55C0`, D.3.3): the seven `float4`s;
//!   `disable_atmosphere` (`0x1801C49DC`) writes only
//!   `v_atmosphere_constant_1 = (−1, −1, −1, −1)`.
//! - `compute_scattering` (HLSL `atmosphere_fx:31-107`, D.4.1): the shader
//!   side, ported here as the CPU twin the tests check against.
//!
//! The β vectors are tool output (E-F's `sky_atm_parameters_postprocess`):
//! read a tag through it first.
//!
//! The blended path's cluster gathering (`compute_cluster_weights`, Ares
//! `sky_atm/atmosphere.cpp:528`, MCC `0x1803ADE40` in Ares's build):
//! [`clusters_around`] walks `structure_clusters_in_sphere` (E-D's, in
//! blam-sim) from the camera's cluster over `max(20, 3R)`, at most 100,
//! and measures each with `structure_compute_cluster_distances` (Ares
//! `structures/structures.cpp:469`): 0 for the camera's cluster, else the
//! distance to its nearest portal (`structure_distance_to_portal`, Ares
//! `0x1803BA1F0`), the least over a seam-connected set, which the set's
//! clusters share. The multiplayer fast path (a multiplayer game whose
//! scenario has at most one `atmosphere` palette entry) weighs the camera's
//! cluster alone.

use blam_sim::render::camera_fx_settings::parameter_flag;
use blam_sim::sky_atm::atmosphere::{AtmosphereSetting, SkyAtmParameters};
use blam_sim::structures::cluster_partitions::structure_clusters_in_sphere;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::visibility::visibility_collection::{Portal, PortalGraph};
use blam_tags::math::RealPoint3d;

/// `log2(e)`, which the constants carry (`k_log2_e`).
pub const LOG2_E: f32 = std::f32::consts::LOG2_E;

/// One `atmosphere settings` element, the fields the constants read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AtmosphereValues {
    pub enabled: bool,
    pub override_sun: bool,
    pub patchy_fog: bool,
    /// Degrees from straight up.
    pub pitch: f32,
    pub heading: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    pub sea_level: f32,
    pub rayleigh_height: f32,
    pub mie_height: f32,
    pub sun_phase: f32,
    pub distance_bias: f32,
    pub max_fog_thickness: f32,
    pub beta_m: [f32; 3],
    pub beta_p: [f32; 3],
    pub beta_m_theta: [f32; 3],
    pub beta_p_theta: [f32; 3],
    pub sheet_density: f32,
    pub full_intensity_height: f32,
    pub half_intensity_height: f32,
    pub wind_direction: [f32; 3],
}

fn vec3(v: &blam_tags::math::RealVector3d) -> [f32; 3] {
    [v.i, v.j, v.k]
}

impl AtmosphereValues {
    /// From a setting already through the postprocess.
    pub fn from_setting(s: &AtmosphereSetting) -> Self {
        let color = s.color.as_ref().map_or([1.0; 3], |c| [c.red, c.green, c.blue]);
        Self {
            enabled: parameter_flag(&s.flags, "Enable Atmosphere"),
            override_sun: parameter_flag(&s.flags, "Override Real Sun Values"),
            patchy_fog: parameter_flag(&s.flags, "Patchy Fog"),
            pitch: s.pitch_0_to_90.unwrap_or(0.0),
            heading: s.heading_0_to_360.unwrap_or(0.0),
            color,
            intensity: s.intensity.unwrap_or(0.0),
            sea_level: s.sea_level.unwrap_or(0.0),
            rayleigh_height: s.rayleign_height_scale.unwrap_or(0.0),
            mie_height: s.mie_height_scale.unwrap_or(0.0),
            sun_phase: s.sun_phase_function.unwrap_or(0.0),
            distance_bias: s.distance_bias.0,
            max_fog_thickness: s.max_fog_thickness.unwrap_or(0.0),
            beta_m: s.beta_m.as_ref().map_or([0.0; 3], vec3),
            beta_p: s.beta_p.as_ref().map_or([0.0; 3], vec3),
            beta_m_theta: s.beta_m_theta_prefix.as_ref().map_or([0.0; 3], vec3),
            beta_p_theta: s.beta_p_theta_prefix.as_ref().map_or([0.0; 3], vec3),
            sheet_density: s.sheet_density,
            full_intensity_height: s.full_intensity_height,
            half_intensity_height: s.half_intensity_height,
            wind_direction: vec3(&s.wind_direction),
        }
    }
}

/// A level's `sky_atm_parameters`, the root fields the weights read and
/// every setting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LevelAtmosphere {
    /// `Cluster search radius` (R).
    pub search_radius: f32,
    /// `Falloff start distance` (F; the generated name is `max_fog_distance`).
    pub falloff_start: f32,
    /// `Distance falloff power` (P).
    pub falloff_power: f32,
    pub lock_effects_to_nearest_cluster: bool,
    pub settings: Vec<AtmosphereValues>,
}

impl LevelAtmosphere {
    /// From a tag already through `sky_atm_parameters_postprocess`.
    pub fn from_tag(skya: &SkyAtmParameters) -> Self {
        Self {
            search_radius: skya.cluster_search_radius.unwrap_or(25.0),
            falloff_start: skya.max_fog_distance,
            falloff_power: skya.distance_falloff_power,
            lock_effects_to_nearest_cluster: skya.flags.as_ref().is_some_and(|f| parameter_flag(f, "Lock Effects To Nearest Cluster")),
            settings: skya.atmosphere_settings.iter().map(AtmosphereValues::from_setting).collect(),
        }
    }

    /// `get_atmosphere_setting`: a cluster's setting from its palette
    /// entry's `Atmosphere Setting Index` (`None` = the cluster's index is
    /// NONE, which takes `settings[0]`); past the block, none.
    #[cfg(test)]
    pub fn setting_for(&self, palette_setting: Option<usize>) -> Option<usize> {
        let index = palette_setting.unwrap_or(0);
        (index < self.settings.len()).then_some(index)
    }
}

/// `compute_single_cluster_weight(d, F, P, R)`.
pub fn single_cluster_weight(distance: f32, falloff_start: f32, power: f32, radius: f32) -> f32 {
    if radius <= falloff_start {
        return 1.0;
    }
    ((radius - distance) / (radius - falloff_start)).clamp(0.0, 1.0).powf(power)
}

/// The per-setting weights of `compute_cluster_weights`' blended path for
/// clusters found around the camera, each `(its setting, its distance)`: a
/// cluster without a setting still counts toward the total.
pub fn cluster_weights(atmosphere: &LevelAtmosphere, clusters: &[(Option<usize>, f32)]) -> Vec<f32> {
    let mut weights = vec![0.0; atmosphere.settings.len()];
    let w: Vec<f32> = clusters
        .iter()
        .map(|&(_, d)| single_cluster_weight(d, atmosphere.falloff_start, atmosphere.falloff_power, atmosphere.search_radius))
        .collect();
    let total: f32 = w.iter().sum();
    if total <= 0.0 {
        return weights;
    }
    for (&(setting, _), wi) in clusters.iter().zip(&w) {
        if let Some(slot) = setting.and_then(|s| weights.get_mut(s)) {
            *slot += wi / total;
        }
    }
    weights
}

/// The most clusters `compute_cluster_weights` gathers.
pub const MAX_BLENDED_CLUSTERS: usize = 100;

/// `structure_distance_to_portal`: the distance from `p` to the portal's
/// disc (its centroid, plane normal and bounding radius): across the plane
/// inside the radius, else to the disc's rim.
pub fn distance_to_portal(portal: &Portal, p: [f32; 3]) -> f32 {
    let n = [portal.plane.i, portal.plane.j, portal.plane.k];
    let c = [portal.centroid.x, portal.centroid.y, portal.centroid.z];
    let v: [f32; 3] = std::array::from_fn(|i| p[i] - c[i]);
    let along = v[0] * n[0] + v[1] * n[1] + v[2] * n[2];
    let across: [f32; 3] = std::array::from_fn(|i| v[i] - n[i] * along);
    let across_sq = across[0] * across[0] + across[1] * across[1] + across[2] * across[2];
    if across_sq <= portal.radius * portal.radius {
        along.abs()
    } else {
        let rim = across_sq.sqrt() - portal.radius;
        (along * along + rim * rim).sqrt()
    }
}

/// `structure_distance_to_closest_portal`: the least over the cluster's
/// portals (`f32::MAX` with none).
fn distance_to_closest_portal(g: &PortalGraph, cluster: ClusterReference, p: [f32; 3]) -> f32 {
    let Some(bsp) = g.bsp(cluster.bsp) else { return f32::MAX };
    let Some(k) = bsp.clusters.get(usize::from(cluster.cluster)) else { return f32::MAX };
    k.portals.iter().filter_map(|&i| bsp.portals.get(usize::from(i))).map(|portal| distance_to_portal(portal, p)).fold(f32::MAX, f32::min)
}

/// `structure_compute_cluster_distances`: each cluster's distance from `p`
/// (0 for `start`), a seam-connected set taking its least, shared by every
/// member listed after the first.
pub fn cluster_distances(g: &PortalGraph, start: ClusterReference, p: [f32; 3], clusters: &[ClusterReference]) -> Vec<f32> {
    let mut class: std::collections::HashMap<ClusterReference, usize> = std::collections::HashMap::new();
    let mut out = vec![0.0f32; clusters.len()];
    for (index, &cluster) in clusters.iter().enumerate() {
        if let Some(&first) = class.get(&cluster) {
            out[index] = out[first];
            continue;
        }
        // `structure_find_closest_cluster_distance_by_seams`: marks the set
        // from this cluster, each member's own distance, the least kept.
        let mut least = f32::MAX;
        let mut stack = vec![cluster];
        class.insert(cluster, index);
        while let Some(c) = stack.pop() {
            let d = if c == start { 0.0 } else { distance_to_closest_portal(g, c, p) };
            least = least.min(d);
            for next in g.seams.connected_cluster_references(c, false) {
                if let std::collections::hash_map::Entry::Vacant(slot) = class.entry(next) {
                    slot.insert(index);
                    stack.push(next);
                }
            }
        }
        out[index] = least;
    }
    out
}

/// The clusters `compute_cluster_weights` blends from `start` with the eye
/// at `eye`, each with its distance.
pub fn clusters_around(g: &PortalGraph, start: ClusterReference, eye: [f32; 3], search_radius: f32) -> Vec<(ClusterReference, f32)> {
    let centre = RealPoint3d { x: eye[0], y: eye[1], z: eye[2] };
    let clusters = structure_clusters_in_sphere(g, start, centre, (search_radius * 3.0).max(20.0), MAX_BLENDED_CLUSTERS);
    let distances = cluster_distances(g, start, eye, &clusters);
    clusters.into_iter().zip(distances).collect()
}

/// The sun a setting blends in: `(intensity rgb, direction toward the sun)`.
pub fn sun_parameters(setting: &AtmosphereValues, sky_sun: Option<([f32; 3], [f32; 3])>) -> ([f32; 3], [f32; 3]) {
    if setting.override_sun {
        let (theta, phi) = (setting.pitch.to_radians(), setting.heading.to_radians());
        let direction = [theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos()];
        return (override_sun_color(setting.color, setting.intensity), direction);
    }
    sky_sun.unwrap_or(([1.0; 3], [0.0, 0.0, -1.0]))
}

/// `Color` → CIE XYZ → xyY, Y replaced by `Intensity`, back to RGB
/// (`sky_math.inl:22-93`).
pub fn override_sun_color(rgb: [f32; 3], intensity: f32) -> [f32; 3] {
    let [r, g, b] = rgb;
    let x = 0.412_424 * r + 0.357_579 * g + 0.180_464 * b;
    let y = 0.212_656 * r + 0.715_158 * g + 0.072_185_6 * b;
    let z = 0.019_332_4 * r + 0.119_193 * g + 0.950_444 * b;
    let sum = x + y + z;
    let (cx, cy) = if sum != 0.0 { (x / sum, y / sum) } else { (0.0, 0.0) };
    let big_y = intensity;
    let (bx, bz) = if cy != 0.0 { (cx * big_y / cy, (1.0 - cx - cy) * big_y / cy) } else { (0.0, 0.0) };
    let by = if cy != 0.0 { big_y } else { 0.0 };
    [
        3.240_479 * bx - 1.537_15 * by - 0.498_535 * bz,
        -0.969_256 * bx + 1.875_991 * by + 0.041_556 * bz,
        0.055_648 * bx - 0.204_043 * by + 1.057_311 * bz,
    ]
}

/// `s_weighted_atmosphere_parameters` (`atmosphere.h:22-42`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WeightedAtmosphere {
    pub enabled: bool,
    pub sun_intensity: [f32; 3],
    pub sun_direction: [f32; 3],
    pub distance_bias: f32,
    pub max_fog_thickness: f32,
    pub beta_m: [f32; 3],
    pub beta_p: [f32; 3],
    pub beta_m_angular: [f32; 3],
    pub beta_p_angular: [f32; 3],
    pub heyey_greenstein: f32,
    pub reference_datum_plane: f32,
    pub mie_height: f32,
    pub rayleigh_height: f32,
    pub patchy_fog_density: f32,
    pub full_intensity_height: f32,
    pub half_intensity_height: f32,
    pub wind_direction: [f32; 3],
}

/// `accumulate_atmosphere_settings` over `weights` (one per setting); the
/// sun of every setting comes from the camera BSP's sky (`sky_sun`).
pub fn accumulate(atmosphere: &LevelAtmosphere, weights: &[f32], sky_sun: Option<([f32; 3], [f32; 3])>) -> WeightedAtmosphere {
    let mut p = WeightedAtmosphere::default();
    let add3 = |to: &mut [f32; 3], v: [f32; 3], w: f32| to.iter_mut().zip(v).for_each(|(a, b)| *a += w * b);
    for (s, &w) in atmosphere.settings.iter().zip(weights) {
        if !s.enabled {
            continue;
        }
        if w > 0.0 {
            p.enabled = true;
        }
        let (intensity, direction) = sun_parameters(s, sky_sun);
        add3(&mut p.sun_intensity, intensity, w);
        add3(&mut p.sun_direction, direction, w);
        p.distance_bias += w * s.distance_bias;
        p.max_fog_thickness += w * s.max_fog_thickness;
        add3(&mut p.beta_m, s.beta_m, w);
        add3(&mut p.beta_p, s.beta_p, w);
        add3(&mut p.beta_m_angular, s.beta_m_theta, w);
        add3(&mut p.beta_p_angular, s.beta_p_theta, w);
        p.heyey_greenstein += w * s.sun_phase;
        p.reference_datum_plane += w * s.sea_level;
        p.mie_height += w * s.mie_height;
        p.rayleigh_height += w * s.rayleigh_height;
        if s.patchy_fog {
            p.patchy_fog_density += w * s.sheet_density;
            p.full_intensity_height += w * s.full_intensity_height;
            p.half_intensity_height += w * s.half_intensity_height;
            add3(&mut p.wind_direction, s.wind_direction, w);
        }
    }
    p
}

/// The seven constants: `v_atmosphere_constant_0..5` then `_extra`.
pub type AtmosphereConstants = [[f32; 4]; 7];

/// What `disable_atmosphere` leaves: `v_atmosphere_constant_1 = −1`, the
/// rest as they were (zero here).
pub const DISABLED: AtmosphereConstants = {
    let mut c = [[0.0; 4]; 7];
    c[1] = [-1.0; 4];
    c
};

/// `set_constant(parameters, vs = true)`.
pub fn atmosphere_constants(p: &WeightedAtmosphere) -> AtmosphereConstants {
    if !p.enabled {
        return DISABLED;
    }
    let length = p.sun_direction.iter().map(|v| v * v).sum::<f32>().sqrt();
    let sun = if length > 1e-6 { p.sun_direction.map(|v| v / length) } else { [0.0, 0.0, -1.0] };
    let sums: [f32; 3] = std::array::from_fn(|i| p.beta_m[i] + p.beta_p[i]);
    let over = if sums.iter().all(|s| *s > 0.0001) { std::array::from_fn(|i| p.sun_intensity[i] / sums[i]) } else { [0.0; 3] };
    let g = p.heyey_greenstein;
    let v4 = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
    [
        v4(sun, p.distance_bias),
        v4(over, p.max_fog_thickness.max(0.1)),
        v4(p.beta_m.map(|b| b * LOG2_E), g + 1.0),
        v4(p.beta_p.map(|b| b * LOG2_E), p.reference_datum_plane),
        v4(p.beta_m_angular, p.mie_height),
        v4(p.beta_p_angular.map(|b| b * (1.0 - g * g)), p.rayleigh_height),
        [2.0 * g; 4],
    ]
}

/// One setting alone at weight 1: a render method's `use custom setting`
/// (`set_atmosphere_constants_by_index`, D.3.4); past the block, disabled.
pub fn custom_constants(atmosphere: &LevelAtmosphere, index: i32, sky_sun: Option<([f32; 3], [f32; 3])>) -> AtmosphereConstants {
    let Some(index) = usize::try_from(index).ok().filter(|i| *i < atmosphere.settings.len()) else {
        return DISABLED;
    };
    let mut weights = vec![0.0; atmosphere.settings.len()];
    weights[index] = 1.0;
    atmosphere_constants(&accumulate(atmosphere, &weights, sky_sun))
}

/// The view's constants with the camera in `cluster_setting`'s cluster
/// (its palette's setting, `None` for NONE).
#[cfg(test)]
pub fn view_constants(atmosphere: &LevelAtmosphere, cluster_setting: Option<usize>, sky_sun: Option<([f32; 3], [f32; 3])>) -> AtmosphereConstants {
    let setting = atmosphere.setting_for(cluster_setting);
    let weights = cluster_weights(atmosphere, &[(setting, 0.0)]);
    atmosphere_constants(&accumulate(atmosphere, &weights, sky_sun))
}

/// `compute_scattering(eye, point)` from the constants, as the vertex
/// shaders evaluate it: `(extinction, inscatter)`.
pub fn compute_scattering(c: &AtmosphereConstants, eye: [f32; 3], point: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    if c[1][3] < 0.0 {
        return ([1.0; 3], [0.0; 3]);
    }
    let sun = [c[0][0], c[0][1], c[0][2]];
    let v: [f32; 3] = std::array::from_fn(|i| eye[i] - point[i]);
    let d = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    let cos = -(v[0] * sun[0] + v[1] * sun[1] + v[2] * sun[2]) / d;
    let dist = (d + c[0][3]).max(0.0).min(c[1][3]);
    let sea = c[3][3];
    let (hm, hr) = (c[4][3], c[5][3]);
    let he = (eye[2] - sea).max(0.0);
    let hp = (point[2] - sea).max(0.0);
    let delta = he - hp;
    let (s_m, s_r) = if delta * delta > 0.001 {
        (
            -((-he / hm).exp() - (-hp / hm).exp()) * dist * hm / delta,
            -((-he / hr).exp() - (-hp / hr).exp()) * dist * hr / delta,
        )
    } else {
        ((-he / hm).exp() * dist, (-he / hr).exp() * dist)
    };
    let g_plus_one = c[2][3];
    let g2 = c[6][0];
    let extinction: [f32; 3] = std::array::from_fn(|i| (-(c[2][i] / LOG2_E * s_r + c[3][i] / LOG2_E * s_m)).exp());
    let inscatter = std::array::from_fn(|i| {
        let phase = c[4][i] * (1.0 + cos * cos) + c[5][i] * (g_plus_one - g2 * cos).max(1e-6).powf(-1.5);
        c[1][i] * phase * (1.0 - extinction[i])
    });
    (extinction, inscatter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jungle's `light_haze` override sun, heading 240 and pitch 58
    /// (D.3.2): the direction D.3.3's table prints for jungle[2].
    #[test]
    fn the_override_sun_points_by_pitch_from_up_and_heading() {
        let s = AtmosphereValues { override_sun: true, pitch: 58.0, heading: 240.0, color: [1.0; 3], intensity: 1.0, ..Default::default() };
        let (_, d) = sun_parameters(&s, None);
        for (got, want) in d.iter().zip([-0.42402, -0.73443, 0.52992]) {
            assert!((got - want).abs() < 2e-4, "{d:?}");
        }
        // Without the override: the sky's sun, else white straight down.
        let real = AtmosphereValues { override_sun: false, ..s };
        assert_eq!(sun_parameters(&real, None), ([1.0; 3], [0.0, 0.0, -1.0]));
        assert_eq!(sun_parameters(&real, Some(([2.0; 3], [1.0, 0.0, 0.0]))).1, [1.0, 0.0, 0.0]);
        // White at intensity Y keeps its chromaticity: Y of the result is the intensity.
        let rgb = override_sun_color([1.0; 3], 3.0);
        let y = 0.212_656 * rgb[0] + 0.715_158 * rgb[1] + 0.072_185_6 * rgb[2];
        assert!((y - 3.0).abs() < 1e-3, "{rgb:?}");
    }

    fn guardian_like() -> AtmosphereValues {
        AtmosphereValues {
            enabled: true,
            override_sun: true,
            pitch: 56.0,
            heading: 30.0,
            color: [1.0; 3],
            intensity: 1.0,
            sea_level: -10.0,
            rayleigh_height: 100.0,
            mie_height: 25.0,
            sun_phase: 0.75,
            distance_bias: -20.0,
            max_fog_thickness: 65535.0,
            beta_m: [0.001; 3],
            beta_p: [0.2; 3],
            beta_m_theta: [6e-5; 3],
            beta_p_theta: [0.0464; 3],
            ..Default::default()
        }
    }

    /// The seven constants follow `set_constant`'s table: β × log2(e),
    /// `g + 1`, `(1 − g²) × β_p angular`, `2g` in the extra; guardian's
    /// layout of values (D.3.3: c2.w 1.75, c3.w −10, c4.w 25, c5.w 100,
    /// extra 1.5).
    #[test]
    fn the_constants_follow_set_constant() {
        let level = LevelAtmosphere { search_radius: 25.0, falloff_start: 5.0, falloff_power: 2.0, settings: vec![guardian_like()], ..Default::default() };
        let c = view_constants(&level, None, None);
        assert_eq!(c[0][3], -20.0);
        assert_eq!(c[1][3], 65535.0);
        assert!((c[2][0] - 0.001 * LOG2_E).abs() < 1e-9);
        assert_eq!(c[2][3], 1.75);
        assert_eq!(c[3][3], -10.0);
        assert_eq!(c[4][3], 25.0);
        assert_eq!(c[5][3], 100.0);
        assert!((c[5][0] - 0.0464 * (1.0 - 0.5625)).abs() < 1e-7);
        assert_eq!(c[6], [1.5; 4]);
        // SUN / (β_m + β_p): intensity over 0.201.
        let (sun, _) = sun_parameters(&guardian_like(), None);
        assert!((c[1][0] - sun[0] / 0.201).abs() < 1e-3);
        // A disabled setting, or none in the block, is the disabled set.
        let off = LevelAtmosphere { settings: vec![AtmosphereValues { enabled: false, ..guardian_like() }], ..level };
        assert_eq!(view_constants(&off, None, None), DISABLED);
        assert_eq!(view_constants(&level, Some(3), None), DISABLED, "a palette index past the block is no setting");
        assert_eq!(custom_constants(&level, 0, None), c);
        assert_eq!(custom_constants(&level, -1, None), DISABLED);
    }

    /// The weights: full inside F, falling as a power to 0 at R; a cluster
    /// without a setting dilutes the rest.
    /// A portal in the plane x = 0, centred at the origin, radius 2,
    /// between clusters 0 and 1 of BSP 0; cluster 2 has no portal.
    fn two_rooms() -> PortalGraph {
        use blam_sim::visibility::visibility_collection::{BspPortals, ClusterPortals, PortalFlags};
        use blam_tags::math::RealPlane3d;
        let portal = Portal {
            back: 0,
            front: 1,
            plane: RealPlane3d { i: 1.0, j: 0.0, k: 0.0, d: 0.0 },
            vertices: vec![RealPoint3d { x: 0.0, y: -2.0, z: -2.0 }, RealPoint3d { x: 0.0, y: 2.0, z: -2.0 }, RealPoint3d { x: 0.0, y: 2.0, z: 2.0 }, RealPoint3d { x: 0.0, y: -2.0, z: 2.0 }],
            flags: PortalFlags::default(),
            centroid: RealPoint3d::default(),
            radius: 2.0,
        };
        let cluster = |portals: Vec<u16>| ClusterPortals { portals, ..ClusterPortals::default() };
        PortalGraph {
            bsps: vec![BspPortals { index: 0, portals: vec![portal], clusters: vec![cluster(vec![0]), cluster(vec![0]), cluster(Vec::new())], ..BspPortals::default() }],
            ..PortalGraph::default()
        }
    }

    /// `structure_distance_to_portal`: across the plane inside the disc,
    /// to the rim outside it; the camera's cluster is 0 away, a neighbour
    /// its portal's distance, a cluster with no portal unreachable
    /// (`f32::MAX`). Gathered through the portal the sphere reaches, the
    /// blend then weighs the neighbour by its distance.
    #[test]
    fn clusters_around_the_eye_are_measured_to_their_portals() {
        let g = two_rooms();
        let portal = &g.bsps[0].portals[0];
        assert_eq!(distance_to_portal(portal, [-3.0, 1.0, 0.0]), 3.0, "inside the disc: the plane distance");
        assert!((distance_to_portal(portal, [-3.0, 6.0, 0.0]) - 5.0).abs() < 1e-5, "outside: 3 across, 4 past the rim");
        let at = |cluster: u16| ClusterReference { bsp: 0, cluster };
        let eye = [-3.0, 0.0, 0.0];
        let d = cluster_distances(&g, at(0), eye, &[at(0), at(1), at(2)]);
        assert_eq!(d[0], 0.0);
        assert_eq!(d[1], 3.0);
        assert_eq!(d[2], f32::MAX);
        let found = clusters_around(&g, at(0), eye, 25.0);
        let mut clusters: Vec<u16> = found.iter().map(|(c, _)| c.cluster).collect();
        clusters.sort_unstable();
        assert_eq!(clusters, vec![0, 1], "the sphere reaches room 1 through the portal, never room 2");
        // Room 0 takes setting 0, room 1 setting 1, F 0, R 25, P 1.
        let atmosphere = LevelAtmosphere { search_radius: 25.0, falloff_start: 0.0, falloff_power: 1.0, settings: vec![AtmosphereValues::default(); 2], ..Default::default() };
        let weighed: Vec<(Option<usize>, f32)> = found.iter().map(|(c, d)| (Some(usize::from(c.cluster)), *d)).collect();
        let w = cluster_weights(&atmosphere, &weighed);
        assert!((w[0] - 1.0 / (1.0 + 22.0 / 25.0)).abs() < 1e-5 && w[1] > 0.4, "{w:?}");
    }

    #[test]
    fn cluster_weights_fall_off_and_dilute() {
        assert_eq!(single_cluster_weight(3.0, 5.0, 2.0, 25.0), 1.0);
        assert!((single_cluster_weight(15.0, 5.0, 2.0, 25.0) - 0.25).abs() < 1e-6);
        assert_eq!(single_cluster_weight(30.0, 5.0, 2.0, 25.0), 0.0);
        assert_eq!(single_cluster_weight(30.0, 25.0, 2.0, 25.0), 1.0, "R <= F weighs everything fully");
        let level = LevelAtmosphere { search_radius: 25.0, falloff_start: 5.0, falloff_power: 1.0, settings: vec![guardian_like(); 2], ..Default::default() };
        let w = cluster_weights(&level, &[(Some(0), 0.0), (None, 0.0)]);
        assert_eq!(w, vec![0.5, 0.0]);
        let w = cluster_weights(&level, &[(Some(0), 0.0), (Some(1), 15.0), (Some(1), 0.0)]);
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert!(w[1] > w[0]);
    }

    /// F10-SKYATM: riverworld's sky dome (`skydome.shader`, `use custom
    /// setting` 1, `haze_skydome`) fogs with that setting alone. At sky
    /// distance (the dome reaches 7400 units up and out) its inscatter is
    /// the bright blue the game shows, from the spawn's eye: straight up
    /// about (0.104, 0.174, 0.499), at the horizon about (0.85, 0.88,
    /// 1.35) with the dome's own colour extinguished. The values are a
    /// double-precision Python port of `compute_scattering` over Ares'
    /// curves × the setting's multipliers (scratch `f10/scat.py`). The
    /// controls: the disabled set scatters nothing, and the level's view
    /// setting (0, `haze_level`) is a different, thinner blue.
    #[test]
    fn riverworld_skydome_setting_scatters_blue_at_sky_distance() {
        use blam_sim::sky_atm::atmosphere::sky_atm_parameters_postprocess;
        use blam_sim::tag_files::TagProvider;
        use blam_tags::game::GameId;
        use blam_tags_definitions::runtime::TagStructDecode;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/sky/riverworld.sky_atm_parameters");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let tag = provider.read_tag("sky_atm_parameters", "levels\\multi\\riverworld\\sky\\riverworld").expect("riverworld's skya reads");
        let (mut skya, _) = SkyAtmParameters::decode_root(tag.root(), GameId::Halo3);
        sky_atm_parameters_postprocess(&mut skya);
        let level = LevelAtmosphere::from_tag(&skya);
        let dome = custom_constants(&level, 1, None);
        let eye = [78.09, -56.76, 2.8];
        let (up_extinction, up) = compute_scattering(&dome, eye, [78.09, -56.76, 7396.0]);
        let (horizon_extinction, horizon) = compute_scattering(&dome, eye, [7500.0, -56.76, 2.8]);
        let view = custom_constants(&level, 0, None);
        let (_, thin) = compute_scattering(&view, eye, [78.09, -56.76, 7396.0]);
        println!(
            "riverworld skya: {} settings; haze_skydome up {up:?} (extinction {up_extinction:?}), horizon {horizon:?} (extinction {horizon_extinction:?}); haze_level up {thin:?}",
            level.settings.len()
        );
        let close = |got: [f32; 3], want: [f32; 3], what: &str| {
            for (g, w) in got.iter().zip(want) {
                assert!(((g - w) / w).abs() < 0.01, "{what}: {got:?} against {want:?}");
            }
        };
        close(up, [0.104_104, 0.173_992, 0.498_808], "straight up");
        close(up_extinction, [0.881_276, 0.807_789, 0.640_569], "straight up, extinction");
        close(horizon, [0.853_794, 0.880_059, 1.345_657], "the horizon");
        assert!(horizon_extinction.iter().all(|e| *e < 1e-5), "the horizon's own colour is gone: {horizon_extinction:?}");
        assert!(up[2] > 2.5 * up[0] && horizon[2] > horizon[0], "blue: {up:?} {horizon:?}");
        assert_eq!(compute_scattering(&DISABLED, eye, [78.09, -56.76, 7396.0]), ([1.0; 3], [0.0; 3]), "the control: unfogged");
        assert!((thin[2] - up[2]).abs() > 0.01, "the control: the view's setting is another blue ({thin:?})");
    }

    /// The CPU scattering: no fog at zero distance, more with distance,
    /// none when disabled; the inscatter is brighter looking toward the sun
    /// (Mie forward peak).
    #[test]
    fn scattering_grows_with_distance_and_peaks_toward_the_sun() {
        let level = LevelAtmosphere { search_radius: 25.0, falloff_start: 5.0, falloff_power: 2.0, settings: vec![guardian_like()], ..Default::default() };
        let c = view_constants(&level, None, None);
        let eye = [0.0, 0.0, 5.0];
        // The distance bias (−20) leaves the first 20 units unfogged.
        let (near, _) = compute_scattering(&c, eye, [15.0, 0.0, 5.0]);
        assert_eq!(near, [1.0; 3]);
        let (e0, _) = compute_scattering(&c, eye, [50.0, 0.0, 5.0]);
        let (e1, _) = compute_scattering(&c, eye, [200.0, 0.0, 5.0]);
        assert!(e0[0] > e1[0] && e1[0] > 0.0 && e0[0] < 1.0, "{e0:?} {e1:?}");
        let sun = [c[0][0], c[0][1], c[0][2]];
        let toward = [eye[0] + sun[0] * 100.0, eye[1] + sun[1] * 100.0, eye[2]];
        let away = [eye[0] - sun[0] * 100.0, eye[1] - sun[1] * 100.0, eye[2]];
        let (_, i_toward) = compute_scattering(&c, eye, toward);
        let (_, i_away) = compute_scattering(&c, eye, away);
        assert!(i_toward[0] > i_away[0], "{i_toward:?} {i_away:?}");
        assert_eq!(compute_scattering(&DISABLED, eye, toward), ([1.0; 3], [0.0; 3]));
    }
}
