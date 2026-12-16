//! The editor's picking: an element that is not a mesh (a marker, volume or
//! AI point) by its analytic shape, and a click resolved to the subject it
//! names. The ray against the scene's triangles is blam-render's
//! (`render::render_picking`).

use blam_render::render::render_picking::{Picked, pick_in};
use blam_render::render::render_picking_placements::PlacementIndex;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_structure::LevelScene;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::real_math::dot;
use blam_sim::math::real_math::minus as sub;
use blam_sim::math::real_math::plus as add3;
use blam_sim::math::real_math::scaled as scale3;
use blam_sim::scenario::scenario_subjects::SubjectRef;

/// The shape an element that is not a mesh is picked and boxed by (a
/// marker, volume or AI point of the engine's subject table, P1-E's
/// `SubjectShape`, placed in world space by whoever converts the row).
#[derive(Debug, Clone, PartialEq)]
pub enum MarkerShape {
    /// A point, picked within `radius` (a screen-sized handle in world units).
    Point { radius: f32 },
    /// A sphere about the origin.
    Sphere { radius: f32 },
    /// A box about the origin: half extents along `axes` (unit, world space).
    Box { half: [f32; 3], axes: [[f32; 3]; 3] },
    /// An upright cylinder from `origin.z + lower` to `origin.z + upper`.
    Cylinder { radius: f32, lower: f32, upper: f32 },
    /// A polygon's outline (world points) extruded up by `height`.
    Polygon { points: Vec<[f32; 3]>, height: f32 },
    /// A segment from the origin to `to`, picked within `radius`.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Segment { to: [f32; 3], radius: f32 },
}

/// One analytically picked element.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyticSubject {
    pub subject: SubjectRef,
    pub origin: [f32; 3],
    pub shape: MarkerShape,
}

/// The distance along the unit ray to the sphere `(c, r)`, the near side,
/// or 0 from inside.
fn ray_sphere(o: [f32; 3], d: [f32; 3], c: [f32; 3], r: f32) -> Option<f32> {
    let to = sub(c, o);
    let along = dot(to, d);
    let closest = dot(to, to) - along * along;
    if closest > r * r {
        return None;
    }
    let half = (r * r - closest).sqrt();
    let near = along - half;
    if near >= 0.0 {
        Some(near)
    } else if along + half >= 0.0 {
        Some(0.0)
    } else {
        None
    }
}

/// The slab test of the unit ray against a box given in its own frame
/// (`o`, `d` already in it): the entry distance, or 0 from inside.
fn ray_local_box(o: [f32; 3], d: [f32; 3], min: [f32; 3], max: [f32; 3]) -> Option<f32> {
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for k in 0..3 {
        if d[k].abs() < 1e-12 {
            if o[k] < min[k] || o[k] > max[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((min[k] - o[k]) / d[k], (max[k] - o[k]) / d[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far && far >= 0.0).then_some(near.max(0.0))
}

/// The closest distances between the ray `(o, d)` and the segment `a..b`:
/// `(along the ray, gap)`.
fn ray_segment(o: [f32; 3], d: [f32; 3], a: [f32; 3], b: [f32; 3]) -> (f32, f32) {
    let u = sub(b, a);
    let w = sub(o, a);
    let (uu, ud, uw, dw) = (dot(u, u), dot(u, d), dot(u, w), dot(d, w));
    let denom = uu - ud * ud;
    let s = if uu < 1e-12 || denom.abs() < 1e-9 { 0.0 } else { ((uw - ud * dw) / denom).clamp(0.0, 1.0) };
    let on_segment = add3(a, scale3(u, s));
    let t = dot(sub(on_segment, o), d).max(0.0);
    let gap = sub(add3(o, scale3(d, t)), on_segment);
    (t, dot(gap, gap).sqrt())
}

/// Whether `(x, y)` lies inside the polygon's outline (even-odd).
fn inside_outline(points: &[[f32; 3]], x: f32, y: f32) -> bool {
    let mut inside = false;
    let mut j = points.len().wrapping_sub(1);
    for (i, p) in points.iter().enumerate() {
        let q = points[j];
        if (p[1] > y) != (q[1] > y) && x < (q[0] - p[0]) * (y - p[1]) / (q[1] - p[1]) + p[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

impl AnalyticSubject {
    /// Its world box.
    pub fn bounds(&self) -> Aabb {
        let o = self.origin;
        match &self.shape {
            MarkerShape::Point { radius } | MarkerShape::Sphere { radius } => Aabb { min: o.map(|v| v - radius), max: o.map(|v| v + radius) },
            MarkerShape::Box { half, axes } => {
                let reach: [f32; 3] = std::array::from_fn(|k| (0..3).map(|a| (axes[a][k] * half[a]).abs()).sum());
                Aabb { min: std::array::from_fn(|k| o[k] - reach[k]), max: std::array::from_fn(|k| o[k] + reach[k]) }
            }
            MarkerShape::Cylinder { radius, lower, upper } => {
                Aabb { min: [o[0] - radius, o[1] - radius, o[2] + lower.min(*upper)], max: [o[0] + radius, o[1] + radius, o[2] + upper.max(*lower)] }
            }
            MarkerShape::Polygon { points, height } => {
                let base = Aabb::from_points(points.iter().copied());
                if base.is_empty() { Aabb { min: o, max: o } } else { base.with_point([base.max[0], base.max[1], base.max[2] + height.max(0.0)]) }
            }
            MarkerShape::Segment { to, radius } => Aabb::from_points([o, *to]).union(Aabb { min: o.map(|v| v - radius), max: o.map(|v| v + radius) }).union(Aabb { min: to.map(|v| v - radius), max: to.map(|v| v + radius) }),
        }
    }

    /// The distance along the unit ray `(o, d)` to it.
    pub fn ray(&self, o: [f32; 3], d: [f32; 3]) -> Option<f32> {
        let c = self.origin;
        match &self.shape {
            MarkerShape::Point { radius } | MarkerShape::Sphere { radius } => ray_sphere(o, d, c, *radius),
            MarkerShape::Box { half, axes } => {
                let rel = sub(o, c);
                let lo = [dot(rel, axes[0]), dot(rel, axes[1]), dot(rel, axes[2])];
                let ld = [dot(d, axes[0]), dot(d, axes[1]), dot(d, axes[2])];
                ray_local_box(lo, ld, half.map(|h| -h), *half)
            }
            MarkerShape::Cylinder { radius, lower, upper } => {
                let (z0, z1) = (c[2] + lower.min(*upper), c[2] + upper.max(*lower));
                // Side: the 2D circle; caps: the z slab.
                let (ox, oy, dx, dy) = (o[0] - c[0], o[1] - c[1], d[0], d[1]);
                let a = dx * dx + dy * dy;
                let b = ox * dx + oy * dy;
                let k = ox * ox + oy * oy - radius * radius;
                let (t_in, t_out) = if a < 1e-12 {
                    if k > 0.0 {
                        return None;
                    }
                    (f32::NEG_INFINITY, f32::INFINITY)
                } else {
                    let disc = b * b - a * k;
                    if disc < 0.0 {
                        return None;
                    }
                    let root = disc.sqrt();
                    ((-b - root) / a, (-b + root) / a)
                };
                let (z_in, z_out) = if d[2].abs() < 1e-12 {
                    if o[2] < z0 || o[2] > z1 {
                        return None;
                    }
                    (f32::NEG_INFINITY, f32::INFINITY)
                } else {
                    let (p, q) = ((z0 - o[2]) / d[2], (z1 - o[2]) / d[2]);
                    (p.min(q), p.max(q))
                };
                let near = t_in.max(z_in);
                let far = t_out.min(z_out);
                (near <= far && far >= 0.0).then_some(near.max(0.0))
            }
            MarkerShape::Polygon { points, height } => {
                if points.len() < 3 {
                    return None;
                }
                // The box first, then the hit's footprint inside the outline
                // (at the entry point, or where the ray crosses the base).
                let b = self.bounds();
                let t = ray_local_box(o, d, b.min, b.max)?;
                let floor = points.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
                let top = floor + height.max(0.0);
                let candidates = [Some(t), (d[2].abs() > 1e-12).then(|| (floor - o[2]) / d[2]), (d[2].abs() > 1e-12).then(|| (top - o[2]) / d[2])];
                candidates
                    .into_iter()
                    .flatten()
                    .filter(|&s| s >= 0.0)
                    .filter(|&s| {
                        let p = add3(o, scale3(d, s));
                        inside_outline(points, p[0], p[1]) && p[2] >= floor - 1e-3 && p[2] <= top + 1e-3
                    })
                    .reduce(f32::min)
            }
            MarkerShape::Segment { to, radius } => {
                let (t, gap) = ray_segment(o, d, c, *to);
                (gap <= *radius).then_some(t)
            }
        }
    }
}

/// The nearest of `subjects` along the unit ray, and its distance.
pub fn pick_analytic(subjects: &[AnalyticSubject], origin: [f32; 3], direction: [f32; 3]) -> Option<(SubjectRef, f32)> {
    subjects
        .iter()
        .filter_map(|s| s.ray(origin, direction).map(|t| (s.subject, t)))
        .fold(None, |best: Option<(SubjectRef, f32)>, hit| match best {
            Some(b) if b.1 <= hit.1 => Some(b),
            _ => Some(hit),
        })
}

/// What a click is on, as the editor sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum SubjectPick {
    /// A placed object (through its mesh) or an element (through its shape).
    Subject { subject: SubjectRef, point: [f32; 3], distance: f32 },
    /// Structure or anything else drawn that names no subject: the mesh hit.
    Structure(Picked),
    Nothing,
}

impl SubjectPick {
    pub fn subject(&self) -> Option<SubjectRef> {
        match self {
            SubjectPick::Subject { subject, .. } => Some(*subject),
            _ => None,
        }
    }

    /// The world point hit, if anything was.
    pub fn point(&self) -> Option<[f32; 3]> {
        match self {
            SubjectPick::Subject { point, .. } => Some(*point),
            SubjectPick::Structure(hit) => Some(hit.point),
            SubjectPick::Nothing => None,
        }
    }
}

/// The nearest thing along the unit ray: the meshes of `visible` (through
/// `blam_render::render::render_picking::pick`, resolved by `index`) or `markers` (analytic). A marker wins a
/// tie, being drawn over the geometry it sits on.
#[cfg(test)]
pub fn pick_subject(
    scene: &LevelScene,
    visible: &[u32],
    index: &PlacementIndex,
    markers: &[AnalyticSubject],
    origin: [f32; 3],
    direction: [f32; 3],
) -> SubjectPick {
    pick_subject_in(scene, &scene.scene, visible, index, markers, origin, direction)
}

/// [`pick_subject`] over `instances`, the scene the view draws ([`pick_in`]).
pub fn pick_subject_in(
    scene: &LevelScene,
    instances: &Scene,
    visible: &[u32],
    index: &PlacementIndex,
    markers: &[AnalyticSubject],
    origin: [f32; 3],
    direction: [f32; 3],
) -> SubjectPick {
    let mesh = pick_in(scene, instances, visible, origin, direction);
    let marker = pick_analytic(markers, origin, direction);
    let at = |t: f32| std::array::from_fn(|k| origin[k] + direction[k] * t);
    match (mesh, marker) {
        (Some(hit), Some((subject, t))) if t <= hit.distance => SubjectPick::Subject { subject, point: at(t), distance: t },
        (None, Some((subject, t))) => SubjectPick::Subject { subject, point: at(t), distance: t },
        (Some(hit), _) => match instances.instances.get(hit.instance as usize).and_then(|i| index.subject_of_pick(i.pick)) {
            Some(subject) => SubjectPick::Subject { subject, point: hit.point, distance: hit.distance },
            None => SubjectPick::Structure(hit),
        },
        (None, None) => SubjectPick::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_picking::stacked_test_scene;

    fn marker(i: u32, origin: [f32; 3], shape: MarkerShape) -> AnalyticSubject {
        use blam_sim::scenario::scenario_subjects::ElementIndex;
        use blam_sim::scenario::scenario_subjects::SubjectBlockId;
        use blam_sim::scenario::scenario_subjects::SubjectSource;
        AnalyticSubject { subject: SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[i])), origin, shape }
    }

    /// Each shape is hit by a ray through it at the right distance and
    /// missed by the same ray moved beside it (the control).
    #[test]
    fn analytic_shapes_are_hit_through_them_and_missed_beside_them() {
        let down = [0.0, 0.0, -1.0];
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let shapes = [
            (MarkerShape::Point { radius: 0.5 }, 9.5),
            (MarkerShape::Sphere { radius: 2.0 }, 8.0),
            (MarkerShape::Box { half: [1.0, 1.0, 1.0], axes }, 9.0),
            (MarkerShape::Cylinder { radius: 1.0, lower: -1.0, upper: 3.0 }, 7.0),
            (MarkerShape::Polygon { points: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], height: 2.0 }, 8.0),
            (MarkerShape::Segment { to: [0.0, 0.0, -4.0], radius: 0.25 }, 10.0),
        ];
        for (k, (shape, expected)) in shapes.into_iter().enumerate() {
            let m = marker(k as u32, [0.0, 0.0, 0.0], shape);
            let t = m.ray([0.0, 0.0, 10.0], down).unwrap_or_else(|| panic!("{:?} is hit", m.shape));
            assert!((t - expected).abs() < 1e-4, "{:?}: {t} not {expected}", m.shape);
            assert!(m.ray([5.0, 5.0, 10.0], down).is_none(), "{:?} is missed beside it", m.shape);
            let b = m.bounds();
            assert!(b.min[0] <= 0.0 && b.max[0] >= 0.0 && !b.is_empty(), "{:?}: {b:?}", m.shape);
        }
        // A concave outline: its notch is missed though its box is hit.
        let notch = marker(9, [0.0; 3], MarkerShape::Polygon { points: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [2.0, 1.0, 0.0], [0.0, 4.0, 0.0]], height: 1.0 });
        assert!(notch.ray([2.0, 3.0, 10.0], down).is_none());
        assert!(notch.ray([2.0, 0.5, 10.0], down).is_some());
    }

    /// A marker nearer than the mesh wins; behind the mesh, the mesh (named
    /// as structure, as it names no placement) wins; with neither, nothing.
    #[test]
    fn pick_subject_takes_the_nearer_of_mesh_and_marker() {
        let scene = stacked_test_scene();
        let index = PlacementIndex::default();
        let down = [0.0, 0.0, -1.0];
        let above = [marker(0, [0.25, 0.25, 5.0], MarkerShape::Point { radius: 0.5 })];
        let picked = pick_subject(&scene, &[0, 1], &index, &above, [0.25, 0.25, 10.0], down);
        assert_eq!(picked.subject(), Some(above[0].subject));
        let below = [marker(0, [0.25, 0.25, -5.0], MarkerShape::Point { radius: 0.5 })];
        let picked = pick_subject(&scene, &[0, 1], &index, &below, [0.25, 0.25, 10.0], down);
        assert!(matches!(picked, SubjectPick::Structure(hit) if hit.instance == 1), "{picked:?}");
        assert_eq!(pick_subject(&scene, &[0, 1], &index, &[], [5.0, 5.0, 10.0], down), SubjectPick::Nothing);
    }
}
