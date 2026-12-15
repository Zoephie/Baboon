//! `collision_get_unobstructed_point` (REACH-FX-AUDIT): where an effect part
//! marked `offset origin away from geometry (lights)` is moved to.
//!
//! `event_generate_parts` (Reach's 0x82EB4108; Halo 3's Ares
//! `effects.cpp:6170`) draws a radius from the part's `radius modifier
//! bounds`, gathers the collision features in that sphere about the part's
//! origin (`collision_get_features_in_sphere`: structure and instanced
//! geometry, both faces, invisible and breakable surfaces ignored), and asks
//! `collision_get_unobstructed_point` (Reach 0x82F8C538, Ares
//! `collisions.cpp:1813`) for a new centre; the part is then made
//! unattached at it. Per prism (surface) the centre is dropped onto its plane
//! and the nearest point of the polygon found; a prism the sphere reaches
//! brackets a midpoint between two casts (along the plane's normal when the
//! centre lies on the surface, else toward and away from the nearest point),
//! and the new centre is the mean of the midpoints of the surfaces under it,
//! else of the clear ones. Prisms are the surfaces `collision_bsp_test_sphere`
//! lists (blam-sim `surfaces_in_sphere`), their planes facing as the
//! surface does; a cast hits a prism only front on (`collision_prism_test_vector`
//! at height 0, `collision_features_test_vector`'s `v·n < −ε`).

use blam_sim::physics::collision_bsp::{CollisionBspModel, CollisionSurface};
use blam_sim::physics::collisions::LevelCollision;
use blam_sim::scenario::scenario_constants::BspMask;
use blam_tags::math::{RealMatrix4x3, RealPoint3d};

/// `k_obstructed_by_plane_tolerance`.
const PLANE_TOLERANCE: f32 = 0.01;
/// `k_real_epsilon`.
const EPSILON: f32 = 1.0e-6;

/// One collision prism of height 0: a surface's polygon and its plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Prism {
    pub normal: [f32; 3],
    pub d: f32,
    pub points: Vec<[f32; 3]>,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn along(p: [f32; 3], v: [f32; 3], t: f32) -> [f32; 3] {
    [p[0] + v[0] * t, p[1] + v[1] * t, p[2] + v[2] * t]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn xyz(p: RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

/// `collision_features_from_surface`: surface `s` of `bsp`, carried by
/// `matrix` (an instance's) where given.
fn prism_of(bsp: &CollisionBspModel, s: u32, matrix: Option<&RealMatrix4x3>) -> Option<Prism> {
    let surface = bsp.surfaces.get(s as usize)?;
    if surface.flags & (CollisionSurface::INVISIBLE | CollisionSurface::BREAKABLE) != 0 {
        return None;
    }
    let plane = bsp.planes.get(surface.plane_index() as usize)?;
    let sign = if surface.faces_back() { -1.0 } else { 1.0 };
    let mut normal = [plane.i * sign, plane.j * sign, plane.k * sign];
    let mut points: Vec<[f32; 3]> = bsp.surface_polygon(s).into_iter().map(xyz).collect();
    if points.len() < 3 {
        return None;
    }
    if let Some(m) = matrix {
        let turn = |v: [f32; 3]| {
            let (f, l, u) = (m.forward, m.left, m.up);
            [f.i * v[0] + l.i * v[1] + u.i * v[2], f.j * v[0] + l.j * v[1] + u.j * v[2], f.k * v[0] + l.k * v[1] + u.k * v[2]]
        };
        points = points.into_iter().map(|p| along(xyz(m.position), turn(p), m.scale)).collect();
        normal = turn(normal);
    }
    let d = dot(normal, points[0]);
    Some(Prism { normal, d, points })
}

/// The prisms in the sphere about `c` of radius `r` (`collision_get_features_in_sphere`
/// with the effect's flags): each active BSP's structure, then its
/// instances whose bounds reach the sphere, tested in their own space.
pub fn prisms_in_sphere(collision: &LevelCollision, active: BspMask, c: [f32; 3], r: f32) -> Vec<Prism> {
    let mut out = Vec::new();
    for bsp in collision.bsps.iter().filter(|bsp| active.contains(bsp.index)) {
        let model = &bsp.structure;
        for s in model.surfaces_in_sphere(RealPoint3d { x: c[0], y: c[1], z: c[2] }, r) {
            out.extend(prism_of(model, s, None));
        }
        let instances = &bsp.instances;
        for instance in &instances.instances {
            let Some(Some(model)) = instances.definitions.get(instance.definition as usize) else { continue };
            let to_center = sub(c, instance.center);
            if instance.radius < 0.0 || dot(to_center, to_center) > (r + instance.radius).powi(2) {
                continue;
            }
            let m = &instance.transform;
            let scale = if m.scale.abs() > EPSILON { m.scale } else { 1.0 };
            let rel = sub(c, xyz(m.position));
            let local = [
                (m.forward.i * rel[0] + m.forward.j * rel[1] + m.forward.k * rel[2]) / scale,
                (m.left.i * rel[0] + m.left.j * rel[1] + m.left.k * rel[2]) / scale,
                (m.up.i * rel[0] + m.up.j * rel[1] + m.up.k * rel[2]) / scale,
            ];
            for s in model.surfaces_in_sphere(RealPoint3d { x: local[0], y: local[1], z: local[2] }, r / scale) {
                out.extend(prism_of(model, s, Some(m)));
            }
        }
    }
    out
}

/// `collision_prism_test_vector` at height 0: where along `v` (0 to 1) from
/// `p` the segment crosses the prism's polygon, front on.
fn prism_test_vector(prism: &Prism, p: [f32; 3], v: [f32; 3]) -> Option<f32> {
    let d = dot(prism.normal, p) - prism.d;
    let vn = dot(v, prism.normal);
    if vn >= -EPSILON {
        return None;
    }
    let t = -d / vn;
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let hit = along(p, v, t);
    // Inside every edge, the polygon's winding about its normal.
    let count = prism.points.len();
    (0..count)
        .all(|at| {
            let (a, b) = (prism.points[at], prism.points[(at + 1) % count]);
            dot(cross(sub(b, a), sub(hit, a)), prism.normal) >= 0.0
        })
        .then_some(t)
}

/// `collision_features_test_vector`: the nearest front-on crossing of the
/// prisms along `v` from `p`, its point.
fn features_test_vector(prisms: &[Prism], p: [f32; 3], v: [f32; 3]) -> Option<[f32; 3]> {
    prisms.iter().filter_map(|prism| prism_test_vector(prism, p, v)).fold(None, |best: Option<f32>, t| Some(best.map_or(t, |b| b.min(t)))).map(|t| along(p, v, t))
}

/// `collision_get_unobstructed_point` over `prisms`: the new centre and
/// radius, and whether it moved (module doc).
pub fn unobstructed_point(prisms: &[Prism], center: [f32; 3], radius: f32) -> ([f32; 3], f32, bool) {
    if radius <= 0.0 {
        return (center, radius, false);
    }
    let (mut surface_sum, mut surface_count, mut surface_radius) = ([0.0f32; 3], 0usize, radius);
    let (mut clear_sum, mut clear_count, mut clear_radius) = ([0.0f32; 3], 0usize, radius);
    for prism in prisms {
        let plane_distance = dot(prism.normal, center) - prism.d;
        let test_point = along(center, prism.normal, -plane_distance);
        let mut inside = true;
        let mut closest = test_point;
        let mut closest_distance = f32::MAX;
        let count = prism.points.len().min(8);
        for at in 0..count {
            let point = prism.points[at];
            let other = prism.points[(at + 1) % prism.points.len()];
            let to_point = sub(test_point, point);
            let edge = sub(other, point);
            if dot(cross(edge, to_point), prism.normal) < 0.0 {
                inside = false;
                continue;
            }
            // Sic: the game's perpendicular is not unit length.
            let perpendicular = cross(edge, prism.normal);
            let edge_point = along(test_point, perpendicular, -dot(to_point, perpendicular));
            let distance_along = dot(sub(edge_point, point), edge);
            let length2 = dot(edge, edge);
            let possible = if distance_along <= 0.0 {
                point
            } else if distance_along >= length2 {
                other
            } else {
                edge_point
            };
            let gap = sub(test_point, possible);
            let distance2 = dot(gap, gap);
            if distance2 < closest_distance {
                closest_distance = distance2;
                closest = possible;
            }
        }
        if inside {
            closest_distance = 0.0;
            closest = test_point;
        }
        if closest_distance >= radius * radius {
            continue;
        }
        let mut on_surface = true;
        let mut ray = [0.0f32; 3];
        if plane_distance.abs() >= PLANE_TOLERANCE || !inside {
            ray = sub(closest, center);
            let length = dot(ray, ray).sqrt();
            if length > 0.0 {
                ray = ray.map(|axis| axis / length);
            }
            if length > PLANE_TOLERANCE {
                on_surface = false;
            }
        }
        let (bracket0, bracket1) = if on_surface {
            let reach = prism.normal.map(|axis| axis * radius);
            (features_test_vector(prisms, center, reach).unwrap_or_else(|| along(center, reach, 1.0)), center)
        } else {
            let out = ray.map(|axis| axis * radius);
            let back = ray.map(|axis| -axis * radius);
            (
                features_test_vector(prisms, center, out).unwrap_or_else(|| along(center, out, 1.0)),
                features_test_vector(prisms, center, back).unwrap_or_else(|| along(center, back, 1.0)),
            )
        };
        let midpoint = std::array::from_fn(|axis| (bracket0[axis] + bracket1[axis]) * 0.5);
        let gap = sub(bracket0, midpoint);
        let midpoint_radius = dot(gap, gap).sqrt();
        if on_surface {
            surface_sum = along(surface_sum, midpoint, 1.0);
            surface_radius = surface_radius.min(midpoint_radius);
            surface_count += 1;
        } else {
            clear_sum = along(clear_sum, midpoint, 1.0);
            clear_radius = clear_radius.min(midpoint_radius);
            clear_count += 1;
        }
    }
    if surface_count > 0 {
        (surface_sum.map(|axis| axis / surface_count as f32), surface_radius, true)
    } else if clear_count > 0 {
        (clear_sum.map(|axis| axis / clear_count as f32), clear_radius, true)
    } else {
        (center, radius, false)
    }
}

/// [`unobstructed_point`] against the level about `center`.
pub fn level_unobstructed_point(collision: &LevelCollision, active: BspMask, center: [f32; 3], radius: f32) -> ([f32; 3], f32, bool) {
    if radius <= 0.0 {
        return (center, radius, false);
    }
    unobstructed_point(&prisms_in_sphere(collision, active, center, radius), center, radius)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit floor square at z = 0 facing up, wound about +z.
    fn floor() -> Prism {
        Prism { normal: [0.0, 0.0, 1.0], d: 0.0, points: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]] }
    }

    /// A light 0.1 above a floor, pushed with radius 0.5: the floor is clear
    /// of the centre (0.1 off its plane), so the casts toward it (down) and
    /// away (up, nothing hit) bracket the midpoint of the floor and 0.6
    /// up, 0.3 above the floor, radius 0.3. Controls: a sphere that reaches
    /// no point of the floor (2 past its edge) stays where it was; no
    /// radius, no move. (A sphere above the floor's middle is kept out by
    /// the gather, `collision_get_features_in_sphere`, not here: the game's
    /// loop measures from the centre dropped onto the plane.)
    #[test]
    fn a_light_by_a_floor_moves_off_it() {
        let (center, radius, moved) = unobstructed_point(&[floor()], [0.0, 0.0, 0.1], 0.5);
        assert!(moved);
        assert!((center[2] - 0.3).abs() < 1e-5 && center[0].abs() < 1e-6 && center[1].abs() < 1e-6, "{center:?}");
        assert!((radius - 0.3).abs() < 1e-5, "{radius}");
        assert_eq!(unobstructed_point(&[floor()], [3.0, 0.0, 0.1], 0.5), ([3.0, 0.0, 0.1], 0.5, false), "the control: out of reach");
        assert_eq!(unobstructed_point(&[floor()], [0.0, 0.0, 0.1], 0.0), ([0.0, 0.0, 0.1], 0.0, false), "the control: no radius");
    }

    /// A centre on the floor casts along the floor's normal: the bracket is
    /// the centre and the radius above it, so it moves up half the radius.
    /// A cast meets a prism only front on (control: from below, the floor's
    /// back, no hit).
    #[test]
    fn a_centre_on_a_surface_moves_along_its_normal_and_casts_hit_front_on() {
        let (center, _, moved) = unobstructed_point(&[floor()], [0.2, 0.2, 0.0], 0.4);
        assert!(moved);
        assert!((center[2] - 0.2).abs() < 1e-5 && (center[0] - 0.2).abs() < 1e-6, "{center:?}");
        assert_eq!(features_test_vector(&[floor()], [0.0, 0.0, 1.0], [0.0, 0.0, -2.0]), Some([0.0, 0.0, 0.0]));
        assert_eq!(features_test_vector(&[floor()], [0.0, 0.0, -1.0], [0.0, 0.0, 2.0]), None, "the control: its back");
    }
}
