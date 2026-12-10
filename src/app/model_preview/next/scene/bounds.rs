//! Axis-aligned bounds, bounding spheres, culling planes, and the 4x3
//! transforms instances and objects are placed by. Owned by B-2.
//!
//! A transform is 12 floats, column major: the x, y and z axes, then the
//! translation, three floats each. A point `p` lands at
//! `x·p.x + y·p.y + z·p.z + t`.

/// The identity transform.
pub const IDENTITY_TRANSFORM: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// A transform that only moves.
pub fn translation(t: [f32; 3]) -> [f32; 12] {
    scale_translation(1.0, t)
}

/// A transform that scales uniformly by `s`, then moves to `t`.
pub fn scale_translation(s: f32, t: [f32; 3]) -> [f32; 12] {
    [s, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, s, t[0], t[1], t[2]]
}

/// `p` placed by `m`.
pub fn transform_point(m: &[f32; 12], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i] * p[0] + m[3 + i] * p[1] + m[6 + i] * p[2] + m[9 + i])
}

/// The direction `v` turned (and scaled) by `m`, without its translation.
pub fn transform_vector(m: &[f32; 12], v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i] * v[0] + m[3 + i] * v[1] + m[6 + i] * v[2])
}

/// The longest of `m`'s axes: how much it grows a radius.
pub fn max_axis_scale(m: &[f32; 12]) -> f32 {
    (0..3).map(|axis| length([m[axis * 3], m[axis * 3 + 1], m[axis * 3 + 2]])).fold(0.0, f32::max)
}

pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn length(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = length(v);
    if l > 0.0 { [v[0] / l, v[1] / l, v[2] / l] } else { v }
}

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    /// A box holding nothing: the identity of [`Aabb::union`].
    pub const EMPTY: Aabb = Aabb { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] };

    /// Whether the box holds no point.
    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    /// The box around `points`; [`Aabb::EMPTY`] for none.
    pub fn from_points(points: impl IntoIterator<Item = [f32; 3]>) -> Aabb {
        points.into_iter().fold(Aabb::EMPTY, Aabb::with_point)
    }

    /// The box grown to hold `p`.
    pub fn with_point(self, p: [f32; 3]) -> Aabb {
        Aabb {
            min: std::array::from_fn(|i| self.min[i].min(p[i])),
            max: std::array::from_fn(|i| self.max[i].max(p[i])),
        }
    }

    /// The box around both.
    pub fn union(self, other: Aabb) -> Aabb {
        Aabb {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    pub fn center(&self) -> [f32; 3] {
        std::array::from_fn(|i| (self.min[i] + self.max[i]) * 0.5)
    }

    /// Half the diagonal: the radius of the sphere about the centre that
    /// holds the box.
    pub fn radius(&self) -> f32 {
        if self.is_empty() { 0.0 } else { length(sub(self.max, self.min)) * 0.5 }
    }

    /// The box around this box's eight corners placed by `m`.
    pub fn transformed(&self, m: &[f32; 12]) -> Aabb {
        if self.is_empty() {
            return *self;
        }
        Aabb::from_points((0..8).map(|corner| {
            let p = std::array::from_fn(|i| if corner & (1 << i) != 0 { self.max[i] } else { self.min[i] });
            transform_point(m, p)
        }))
    }

    /// The sphere about the centre that holds the box.
    pub fn sphere(&self) -> BoundingSphere {
        BoundingSphere { center: self.center(), radius: self.radius() }
    }
}

/// A bounding sphere.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BoundingSphere {
    pub center: [f32; 3],
    pub radius: f32,
}

impl BoundingSphere {
    /// The sphere placed by `m`: its centre moved, its radius grown by `m`'s
    /// longest axis.
    pub fn transformed(&self, m: &[f32; 12]) -> BoundingSphere {
        BoundingSphere { center: transform_point(m, self.center), radius: self.radius * max_axis_scale(m) }
    }
}

/// A plane as the engine stores it (`real_plane3d`): a unit normal and `d`,
/// a point's distance being `n·p − d`. Culling planes face out of the volume
/// they bound, so a positive distance is outside.
pub type Plane = [f32; 4];

/// `p`'s signed distance from `plane`.
pub fn plane_distance(plane: &Plane, p: [f32; 3]) -> f32 {
    plane[0] * p[0] + plane[1] * p[1] + plane[2] * p[2] - plane[3]
}

/// Where a sphere is against a convex volume of outward planes, as
/// `visibility_volume_test_sphere` answers (5-h3-visibility-sapien §A4):
/// outside if some plane's distance exceeds the radius, fully inside if
/// every distance is below minus the radius.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SphereTest {
    Outside,
    Partial,
    Inside,
}

/// [`SphereTest`] of `sphere` against the volume bounded by `planes`.
pub fn sphere_test(planes: &[Plane], sphere: &BoundingSphere) -> SphereTest {
    let mut inside = true;
    for plane in planes {
        let d = plane_distance(plane, sphere.center);
        if d > sphere.radius {
            return SphereTest::Outside;
        }
        if d >= -sphere.radius {
            inside = false;
        }
    }
    if inside { SphereTest::Inside } else { SphereTest::Partial }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_place_points_boxes_and_spheres() {
        // A quarter turn about z, scale 2, moved to (10, 0, 0).
        let m = [0.0, 2.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 10.0, 0.0, 0.0];
        assert_eq!(transform_point(&m, [1.0, 0.0, 0.0]), [10.0, 2.0, 0.0]);
        assert_eq!(transform_vector(&m, [0.0, 1.0, 0.0]), [-2.0, 0.0, 0.0]);
        let s = BoundingSphere { center: [0.0, 1.0, 0.0], radius: 1.5 }.transformed(&m);
        assert_eq!(s, BoundingSphere { center: [8.0, 0.0, 0.0], radius: 3.0 });
        let b = Aabb { min: [0.0; 3], max: [1.0, 2.0, 3.0] }.transformed(&m);
        assert_eq!(b, Aabb { min: [6.0, 0.0, 0.0], max: [10.0, 2.0, 6.0] });
        assert!(Aabb::EMPTY.is_empty());
        assert_eq!(Aabb::EMPTY.transformed(&m), Aabb::EMPTY);
    }

    #[test]
    fn sphere_test_matches_the_engine_rule() {
        let cube: Vec<Plane> = vec![
            [1.0, 0.0, 0.0, 1.0],
            [-1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, -1.0, 1.0],
        ];
        let at = |x: f32, r: f32| BoundingSphere { center: [x, 0.0, 0.0], radius: r };
        assert_eq!(sphere_test(&cube, &at(0.0, 0.5)), SphereTest::Inside);
        assert_eq!(sphere_test(&cube, &at(0.9, 0.5)), SphereTest::Partial);
        // Touching from outside is still in: the engine's test is `> r`.
        assert_eq!(sphere_test(&cube, &at(1.5, 0.5)), SphereTest::Partial);
        assert_eq!(sphere_test(&cube, &at(1.6, 0.5)), SphereTest::Outside);
    }
}
