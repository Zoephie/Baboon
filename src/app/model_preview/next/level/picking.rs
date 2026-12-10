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
use crate::app::model_preview::next::scene::{DrawableTags, MaterialId};
use crate::app::model_preview::next::scene::bounds::{max_axis_scale, transform_point};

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
pub fn pick(scene: &LevelScene, visible: &[u32], origin: [f32; 3], direction: [f32; 3]) -> Option<Picked> {
    let mut best: Option<Picked> = None;
    for &i in visible {
        let Some(instance) = scene.scene.instances.get(i as usize) else { continue };
        // The rig's mirrors, boxes, volumes and quads are drawn only by its
        // own stages (a mirror keeps its original's pick id); patchy fog is
        // a quad over the screen.
        if instance.tags.intersects(DrawableTags::RIG.union(DrawableTags::PATCHY_FOG)) {
            continue;
        }
        // Layer drawables (objects, decals, water, decorators) are named by
        // their layer and pick id (`InstanceOrigin::Layer`).
        let Some(&instance_origin) = scene.origins.get(i as usize) else { continue };
        let desc = &scene.scene.meshes[instance.mesh.0 as usize].desc;
        // A mesh drawn through a per-instance stream (water's shared patch)
        // holds `bc` in its vertices, not positions: not picked here.
        if desc.stream_instances().is_some() {
            continue;
        }
        if desc.bounds.is_empty() {
            continue;
        }
        let sphere = desc.bounds.sphere();
        let centre = transform_point(&instance.transform, sphere.center);
        if !ray_meets_sphere(origin, direction, centre, sphere.radius * max_axis_scale(&instance.transform) + 1e-3) {
            continue;
        }
        for (p, part) in desc.parts.iter().enumerate() {
            let start = part.index_start as usize;
            let end = (start + part.index_count as usize).min(desc.indices.len());
            for tri in desc.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0 {
                let corner = |k: usize| transform_point(&instance.transform, mesh_vertex_position(desc, tri[k] as usize));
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use blam_sim::geometry::geometry_definitions::MeshOwner;
    use blam_tags::render_model::GeometryPartType;

    use super::*;
    use crate::app::model_preview::next::scene::bounds::translation;
    use crate::app::model_preview::next::scene::{
        Aabb, DrawableTags, FadeRange, Instance, InstanceLighting, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind,
        PickId, Scene, VertexLayout,
    };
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
}
