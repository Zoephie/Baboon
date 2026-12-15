//! Picking: names the cluster, instance and part under the cursor. Owned by
//! B-4 (stage 2).
//!
//! A ray against the drawn triangles of the visible instances, nearest hit
//! first, both faces (the debug frame culls nothing). Each instance's mesh
//! bounds, placed, reject it before its triangles are tried. The hit names
//! the scene instance (and so its cluster or placed instance), its mesh and
//! part, and the part's material (numbered as `LevelScene::material_base`
//! numbers them, whatever the scene's own material list). Owned by B-6 this
//! phase.

use blam_sim::structures::structure_bsp_constants::ClusterReference;

use super::scene_build::{InstanceOrigin, LevelScene, MeshOrigin, mesh_vertex_position};
use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
use crate::app::model_preview::next::editor::subjects::SubjectRef;
use blam_sim::math::bounds::Aabb;
use crate::app::model_preview::next::scene::{DrawableTags, MaterialId, MeshDesc, Scene};
use blam_sim::math::bounds::max_axis_scale;
use blam_sim::math::bounds::transform_point;

/// What is under the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked {
    /// The scene instance.
    pub instance: u32,
    pub origin: InstanceOrigin,
    /// The instance's cluster, where it has one.
    pub cluster: Option<ClusterReference>,
    pub mesh: MeshOrigin,
    /// The part's index in its mesh.
    pub part: u16,
    pub material: MaterialId,
    pub point: [f32; 3],
    pub distance: f32,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The distance along the unit ray `(o, d)` to triangle `t`, either face
/// (Möller–Trumbore).
pub fn ray_triangle(o: [f32; 3], d: [f32; 3], t: [[f32; 3]; 3]) -> Option<f32> {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = dot(e2, q) * inv;
    (distance > 0.0).then_some(distance)
}

/// Whether the unit ray `(o, d)` passes within `r` of `c`, ahead of `o`.
fn ray_meets_sphere(o: [f32; 3], d: [f32; 3], c: [f32; 3], r: f32) -> bool {
    let to = sub(c, o);
    let along = dot(to, d);
    let closest = dot(to, to) - along * along;
    closest <= r * r && (along >= 0.0 || dot(to, to) <= r * r)
}

/// The nearest drawn triangle of `visible` (scene instance indices) along
/// the unit ray from `origin` in `direction`.
#[cfg(test)]
pub fn pick(scene: &LevelScene, visible: &[u32], origin: [f32; 3], direction: [f32; 3]) -> Option<Picked> {
    pick_in(scene, &scene.scene, visible, origin, direction)
}

/// [`pick`] over `instances`, the scene the view draws (a live patch of
/// `scene`'s, P3-C: moved instances, appended ones); an instance past
/// `scene`'s origins (appended by a patch) is a layer drawable named by its
/// pick id.
pub fn pick_in(scene: &LevelScene, instances: &Scene, visible: &[u32], origin: [f32; 3], direction: [f32; 3]) -> Option<Picked> {
    let mut best: Option<Picked> = None;
    for &i in visible {
        let Some(instance) = instances.instances.get(i as usize) else { continue };
        // The rig's mirrors, boxes, volumes and quads are drawn only by its
        // own stages (a mirror keeps its original's pick id); patchy fog is
        // a quad over the screen.
        if instance.tags.intersects(DrawableTags::RIG.union(DrawableTags::PATCHY_FOG)) {
            continue;
        }
        // Layer drawables (objects, decals, water, decorators) are named by
        // their layer and pick id (`InstanceOrigin::Layer`).
        let instance_origin = scene.origins.get(i as usize).copied().unwrap_or(InstanceOrigin::Layer { layer: u16::MAX, pick: instance.pick });
        let Some(mesh) = instances.meshes.get(instance.mesh.0 as usize) else { continue };
        let desc = &mesh.desc;
        // A mesh drawn through a per-instance stream (water's shared patch)
        // holds `bc` in its vertices, not positions: not picked here.
        if desc.stream_instances().is_some() {
            continue;
        }
        if desc.bounds.is_empty() {
            continue;
        }
        // A moving instance is picked where it is this frame.
        let Some(placed) = instances.placed(i) else { continue };
        let sphere = desc.bounds.sphere();
        let centre = transform_point(&placed, sphere.center);
        if !ray_meets_sphere(origin, direction, centre, sphere.radius * max_axis_scale(&placed) + 1e-3) {
            continue;
        }
        for (p, part) in desc.parts.iter().enumerate() {
            let start = part.index_start as usize;
            let end = (start + part.index_count as usize).min(desc.indices.len());
            // A posed instance (an animated scenery) is picked as it stands
            // now: its vertices skinned by its material's bones.
            let bones = instances.materials.get(part.material.0 as usize).and_then(|m| m.passes.pose(instances, i));
            for tri in desc.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0 {
                let corner = |k: usize| {
                    let at = tri[k] as usize;
                    transform_point(&placed, bones.as_deref().map_or_else(|| mesh_vertex_position(desc, at), |b| skinned_vertex_position(desc, at, b)))
                };
                let Some(distance) = ray_triangle(origin, direction, [corner(0), corner(1), corner(2)]) else { continue };
                if best.is_some_and(|b| b.distance <= distance) {
                    continue;
                }
                best = Some(Picked {
                    instance: i,
                    origin: instance_origin,
                    // An object has no cluster of its own: its location
                    // cluster from the walk's partition, once built.
                    cluster: instance.cluster.map(|(bsp, cluster)| ClusterReference { bsp, cluster }).or_else(|| scene.walk.object_location(i)),
                    mesh: scene.meshes.get(instance.mesh.0 as usize).copied().unwrap_or(MeshOrigin { bsp: 0, mesh: 0, layer: None }),
                    part: p as u16,
                    material: scene.pick_material(part.material),
                    point: std::array::from_fn(|k| origin[k] + direction[k] * distance),
                    distance,
                });
            }
        }
    }
    best
}

/// Vertex `i` of `desc` skinned by `bones` (three rows a node,
/// bind-relative): each influence's node (`BLENDINDICES0`) and weight
/// (`BLENDWEIGHT0`), the weighted sum ÷ the weights' total, as the CE object
/// stages' `ce_skinned_pose`; the bind position where the layout has no
/// influences, they weigh nothing, or a node lies past `bones`.
pub fn skinned_vertex_position(desc: &MeshDesc, i: usize, bones: &[[f32; 4]]) -> [f32; 3] {
    let position = mesh_vertex_position(desc, i);
    let read = |semantic: &str| -> Option<[f32; 4]> {
        let location = crate::core::hlsl::wgpu::attribute_location(semantic)?;
        let attribute = desc.layout.attributes.iter().find(|a| a.location == location && a.format == crate::app::model_preview::next::scene::mesh::VertexFormat::Float32x4)?;
        let at = i * desc.layout.stride as usize + attribute.offset as usize;
        let bytes = desc.vertices.get(at..at + 16)?;
        Some(std::array::from_fn(|k| f32::from_le_bytes([bytes[4 * k], bytes[4 * k + 1], bytes[4 * k + 2], bytes[4 * k + 3]])))
    };
    let (Some(nodes), Some(weights)) = (read("BLENDINDICES0"), read("BLENDWEIGHT0")) else { return position };
    skin_point(bones, position, nodes, weights)
}

/// `p` skinned by `bones` through four (node, weight) influences (see
/// [`skinned_vertex_position`]).
pub fn skin_point(bones: &[[f32; 4]], p: [f32; 3], nodes: [f32; 4], weights: [f32; 4]) -> [f32; 3] {
    let total: f32 = weights.iter().sum();
    if total <= 0.0001 {
        return p;
    }
    let mut sum = [0.0f32; 3];
    for (node, weight) in nodes.into_iter().zip(weights) {
        if weight <= 0.0 {
            continue;
        }
        let base = (node.max(0.0) + 0.5) as usize * 3;
        let Some(rows) = bones.get(base..base + 3) else { return p };
        for (k, row) in rows.iter().enumerate() {
            sum[k] += weight * (row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3]);
        }
    }
    sum.map(|v| v / total)
}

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

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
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
/// [`pick`], resolved by `index`) or `markers` (analytic). A marker wins a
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
    use std::sync::Arc;

    use blam_sim::geometry::geometry_definitions::MeshOwner;
    use blam_tags::render_model::GeometryPartType;

    use super::*;
    use blam_sim::math::bounds::translation;
    use blam_sim::math::bounds::Aabb;
    use crate::app::model_preview::next::scene::DrawableTags;
    use crate::app::model_preview::next::scene::FadeRange;
    use crate::app::model_preview::next::scene::Instance;
    use crate::app::model_preview::next::scene::InstanceLighting;
    use crate::app::model_preview::next::scene::MeshDesc;
    use crate::app::model_preview::next::scene::MeshEntry;
    use crate::app::model_preview::next::scene::MeshId;
    use crate::app::model_preview::next::scene::MeshPart;
    use crate::app::model_preview::next::scene::PartKind;
    use crate::app::model_preview::next::scene::PickId;
    use crate::app::model_preview::next::scene::Scene;
    use crate::app::model_preview::next::scene::VertexLayout;
    use crate::app::model_preview::next::level::scene_build::{test_triangle, vertex_bytes};

    #[test]
    fn a_ray_meets_a_triangle_from_either_side_and_misses_beside_it() {
        let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(ray_triangle([0.2, 0.2, 5.0], [0.0, 0.0, -1.0], t), Some(5.0));
        assert_eq!(ray_triangle([0.2, 0.2, -2.0], [0.0, 0.0, 1.0], t), Some(2.0));
        assert_eq!(ray_triangle([0.9, 0.9, 5.0], [0.0, 0.0, -1.0], t), None);
        assert_eq!(ray_triangle([0.2, 0.2, 5.0], [0.0, 0.0, 1.0], t), None, "behind the origin");
    }

    /// Two triangles, one in front of the other along the ray, in different
    /// clusters and with different materials.
    fn stacked() -> LevelScene {
        let mesh = test_triangle(MeshOwner::Cluster(0), 0, 0.0, GeometryPartType::OpaqueNonShadowing);
        let entry = MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vertex_bytes(&mesh)),
                indices: Arc::from(mesh.indices.as_slice()),
                parts: vec![MeshPart { index_start: 0, index_count: 3, material: MaterialId(5), kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds: Aabb { min: [0.0; 3], max: [1.0, 1.0, 0.0] },
            },
        };
        let at = |z: f32, cluster: u16| Instance {
            mesh: MeshId(0),
            transform: translation([0.0, 0.0, z]),
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: Some((0, cluster)),
            tags: DrawableTags::STRUCTURE,
            pick: PickId(0),
        };
        LevelScene {
            scene: Scene { meshes: vec![entry], instances: vec![at(0.0, 3), at(2.0, 7)], ..Default::default() },
            meshes: vec![MeshOrigin { bsp: 0, mesh: 4, layer: None }],
            origins: vec![InstanceOrigin::Cluster { bsp: 0, cluster: 3 }, InstanceOrigin::Cluster { bsp: 0, cluster: 7 }],
            material_base: Vec::new(),
            cluster_counts: Vec::new(),
            bucket_instances: Default::default(),
            halo3: None,
            reach: None,
            halo4: None,
            halo2: None,
            ce: None,
            walk: Default::default(),
            cloth: Default::default(),
        }
    }

    #[test]
    fn the_nearest_visible_triangle_is_named() {
        let scene = stacked();
        let down = [0.0, 0.0, -1.0];
        let hit = pick(&scene, &[0, 1], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(hit.instance, 1);
        assert_eq!(hit.cluster, Some(ClusterReference { bsp: 0, cluster: 7 }));
        assert_eq!(hit.mesh, MeshOrigin { bsp: 0, mesh: 4, layer: None });
        assert_eq!(hit.material, MaterialId(5));
        assert!((hit.distance - 8.0).abs() < 1e-5);
        // With the near one not visible, the far one is named instead.
        let hidden = pick(&scene, &[0], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(hidden.cluster, Some(ClusterReference { bsp: 0, cluster: 3 }));
        // Beside both, nothing.
        assert!(pick(&scene, &[0, 1], [5.0, 5.0, 10.0], down).is_none());
    }

    /// A layer's drawable is named by its layer and pick id; a rig mirror
    /// in front of it (the caster copy that keeps its original's pick id)
    /// is passed over, as is patchy fog's screen quad. Control: the same
    /// mirror tagged as an object is the hit.
    #[test]
    fn layer_drawables_are_named_and_the_rigs_are_passed_over() {
        let mut scene = stacked();
        let layer_instance = |z: f32, tags: DrawableTags, pick: PickId| Instance {
            transform: translation([0.0, 0.0, z]),
            tags,
            pick,
            ..scene.scene.instances[0].clone()
        };
        let object = PickId::object(9);
        let extra = [
            layer_instance(4.0, DrawableTags::OBJECT, object),
            layer_instance(6.0, DrawableTags::SHADOW_CASTER, object),
            layer_instance(7.0, DrawableTags::PATCHY_FOG.union(DrawableTags::SKY), PickId::new(6, 0)),
        ];
        for (k, instance) in extra.into_iter().enumerate() {
            scene.scene.instances.push(instance);
            scene.origins.push(InstanceOrigin::Layer { layer: k as u16, pick: scene.scene.instances.last().unwrap().pick });
        }
        let down = [0.0, 0.0, -1.0];
        let hit = pick(&scene, &[0, 1, 2, 3, 4], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(hit.instance, 2, "the object, not the mirror above it nor the fog");
        assert_eq!(hit.origin, InstanceOrigin::Layer { layer: 0, pick: object });
        scene.scene.instances[3].tags = DrawableTags::OBJECT;
        let hit = pick(&scene, &[0, 1, 2, 3, 4], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(hit.instance, 3, "control: an object there is the hit");
    }

    /// An object instance is named with its location cluster once the
    /// walk's partition is built; before, it has none (control).
    #[test]
    fn a_picked_object_names_its_location_cluster() {
        use crate::app::model_preview::next::level::debug_frame::{LevelWalk, ObjectPartition};
        let mut scene = stacked();
        scene.scene.instances[1].cluster = None;
        scene.scene.instances[1].tags = DrawableTags::OBJECT;
        let down = [0.0, 0.0, -1.0];
        let before = pick(&scene, &[0, 1], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!((before.instance, before.cluster), (1, None));
        let mut partition = ObjectPartition::default();
        partition.location.insert(1, ClusterReference { bsp: 0, cluster: 11 });
        scene.walk = LevelWalk::with_objects(None, partition);
        let after = pick(&scene, &[0, 1], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(after.cluster, Some(ClusterReference { bsp: 0, cluster: 11 }));
        // A structure instance keeps its own cluster.
        let below = pick(&scene, &[0], [0.25, 0.25, 10.0], down).expect("a hit");
        assert_eq!(below.cluster, Some(ClusterReference { bsp: 0, cluster: 3 }));
    }

    fn marker(i: u32, origin: [f32; 3], shape: MarkerShape) -> AnalyticSubject {
        use blam_sim::scenario::scenario_subjects::ElementIndex;
        use blam_sim::scenario::scenario_subjects::SubjectBlockId;
        use crate::app::model_preview::next::editor::subjects::SubjectSource;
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
        let scene = stacked();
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
