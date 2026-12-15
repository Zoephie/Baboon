//! Culling: frustum, fades, and the portal walk's cluster volumes.
//! Owned by B-2.
//!
//! With a visibility region the rules are the engine's (5-h3-visibility-sapien
//! §A4, `c_visibility_collection`, MCC `0x180250E14`):
//! - A visible cluster draws its whole mesh: its structure instances pass
//!   without a volume test (MCC's per-part MOPP query only narrows what is
//!   drawn, not the pixels).
//! - An instance is reached through a visible cluster's instance buckets,
//!   once a frame however many clusters list it; its world bounding sphere
//!   is tested against **that cluster's** volumes, then faded; alpha 0 is
//!   not drawn.
//! - An object is reached through a visible cluster's partition, sphere
//!   against that cluster's volumes, then faded by its (ultimate parent's)
//!   model fade. An object in no visible cluster is not drawn.
//! - An instance a visible cluster lists `whole` (Halo 3's decal systems)
//!   is drawn with no volume test, then faded.
//! - The sky draws when any cluster is visible (the engine collects it
//!   through the clusters' attached sky; the region given here is already
//!   the active BSPs').
//!
//! Without a region every instance and object is tested against the view
//! frustum instead.
//!
//! Instances tagged [`DrawableTags::RIG`] (Halo 3's caster mirrors, shadow
//! boxes, light volumes, flare quads) are never culled in: only the stages
//! that draw them do, each with its own visible set.

use std::collections::HashMap;

use super::Scene;
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::Plane;
use blam_sim::math::bounds::SphereTest;
use blam_sim::math::bounds::sphere_test;
use super::instance::DrawableTags;
use crate::app::model_preview::next::camera::View;

/// One volume of a visible cluster: a convex pyramid from the eye through a
/// portal, its planes facing out.
#[derive(Debug, Clone, Default)]
pub struct ClusterVolume {
    pub planes: Vec<Plane>,
}

/// A visible cluster as culling reads it.
#[derive(Debug, Clone, Default)]
pub struct RegionCluster {
    /// BSP and cluster.
    pub cluster: (u8, u16),
    /// The volumes the cluster is seen through. None: the whole cluster is
    /// seen (a PVS region).
    pub volumes: Vec<ClusterVolume>,
    /// The scene instances its mesh's instance buckets list.
    pub instances: Vec<u32>,
    /// The scene objects in its partition.
    pub objects: Vec<u32>,
    /// Scene instances drawn whenever the cluster is visible, with no
    /// volume test: Halo 3's decal systems (`c_decal_system::submit`, MCC
    /// halo3.dll `0x1801C0DEC`: any of the system's clusters visible).
    pub whole: Vec<u32>,
}

/// The portal walk's result as culling reads it: the visible clusters in
/// the order the walk reached them.
#[derive(Debug, Clone, Default)]
pub struct VisibilityRegionView {
    pub clusters: Vec<RegionCluster>,
}

/// What survives culling.
#[derive(Debug, Clone, Default)]
pub struct VisibleSet {
    /// Instance index and fade.
    pub instances: Vec<(u32, f32)>,
    pub objects: Vec<u32>,
}

/// An instance's world bounding sphere: its mesh's sphere placed by its
/// transform.
pub fn instance_sphere(scene: &Scene, index: u32) -> Option<BoundingSphere> {
    let instance = scene.instances.get(index as usize)?;
    let mesh = scene.meshes.get(instance.mesh.0 as usize)?;
    Some(mesh.local_sphere().transformed(&scene.placed(index)?))
}

fn seen_through(volumes: &[ClusterVolume], sphere: &BoundingSphere) -> bool {
    volumes.is_empty() || volumes.iter().any(|volume| sphere_test(&volume.planes, sphere) != SphereTest::Outside)
}

/// Each object's ultimate parent, through the attachment lists.
pub(crate) fn ultimate_parents(scene: &Scene) -> Vec<u32> {
    let mut parent: Vec<u32> = (0..scene.objects.len() as u32).collect();
    for (index, object) in scene.objects.iter().enumerate() {
        for child in &object.attachments {
            if let Some(slot) = parent.get_mut(child.0 as usize) {
                *slot = index as u32;
            }
        }
    }
    (0..parent.len())
        .map(|mut at| {
            // Bounded, in case attachments form a loop.
            for _ in 0..parent.len() {
                let up = parent[at] as usize;
                if up == at {
                    break;
                }
                at = up;
            }
            at as u32
        })
        .collect()
}

/// The instances and objects of `scene` visible from `view`, within
/// `region` where given.
pub fn cull(scene: &Scene, view: &View, region: Option<&VisibilityRegionView>) -> VisibleSet {
    let mut visible = VisibleSet::default();
    let parents = ultimate_parents(scene);
    let object_alpha = |index: u32| {
        let object = &scene.objects[index as usize];
        let fade = &scene.objects[parents[index as usize] as usize].fade;
        fade.alpha(view, &object.sphere)
    };
    let Some(region) = region else {
        let frustum = view.frustum();
        for (index, instance) in scene.instances.iter().enumerate() {
            if instance.tags.intersects(DrawableTags::RIG) {
                continue;
            }
            let Some(sphere) = instance_sphere(scene, index as u32) else { continue };
            if !instance.tags.intersects(DrawableTags::SKY) && sphere_test(&frustum, &sphere) == SphereTest::Outside {
                continue;
            }
            let alpha = instance.fade.alpha(view, &sphere);
            if alpha > 0.0 {
                visible.instances.push((index as u32, alpha));
            }
        }
        for (index, object) in scene.objects.iter().enumerate() {
            if sphere_test(&frustum, &object.sphere) != SphereTest::Outside && object_alpha(index as u32) > 0.0 {
                visible.objects.push(index as u32);
            }
        }
        return visible;
    };

    // Instances that belong to a cluster: structure draws with it, others
    // are tested against its volumes.
    let mut by_cluster: HashMap<(u8, u16), Vec<u32>> = HashMap::new();
    for (index, instance) in scene.instances.iter().enumerate() {
        if instance.tags.intersects(DrawableTags::RIG) {
            continue;
        }
        if let Some(cluster) = instance.cluster {
            by_cluster.entry(cluster).or_default().push(index as u32);
        }
    }
    let mut marked = vec![false; scene.instances.len()];
    let mut object_marked = vec![false; scene.objects.len()];
    let mut add = |visible: &mut VisibleSet, index: u32, volumes: &[ClusterVolume]| {
        let i = index as usize;
        if marked.get(i).is_none_or(|&m| m) {
            return;
        }
        let Some(sphere) = instance_sphere(scene, index) else { return };
        let instance = &scene.instances[i];
        if instance.tags.intersects(DrawableTags::RIG) {
            return;
        }
        if !instance.tags.intersects(DrawableTags::STRUCTURE) && !seen_through(volumes, &sphere) {
            return;
        }
        marked[i] = true;
        let alpha = instance.fade.alpha(view, &sphere);
        if alpha > 0.0 {
            visible.instances.push((index, alpha));
        }
    };
    for cluster in &region.clusters {
        for &index in by_cluster.get(&cluster.cluster).into_iter().flatten() {
            add(&mut visible, index, &cluster.volumes);
        }
        for &index in &cluster.instances {
            add(&mut visible, index, &cluster.volumes);
        }
        for &index in &cluster.whole {
            add(&mut visible, index, &[]);
        }
        for &index in &cluster.objects {
            let i = index as usize;
            if object_marked.get(i).is_none_or(|&m| m) {
                continue;
            }
            if seen_through(&cluster.volumes, &scene.objects[i].sphere) {
                object_marked[i] = true;
                if object_alpha(index) > 0.0 {
                    visible.objects.push(index);
                }
            }
        }
    }
    if !region.clusters.is_empty() {
        for (index, instance) in scene.instances.iter().enumerate() {
            if instance.tags.intersects(DrawableTags::SKY) && instance.cluster.is_none() {
                add(&mut visible, index as u32, &[]);
            }
        }
    }
    visible
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use blam_sim::math::bounds::Aabb;
    use blam_sim::math::bounds::translation;
    use crate::app::model_preview::next::scene::instance::{FadeRange, Instance, InstanceLighting, PickId};
    use crate::app::model_preview::next::scene::mesh::{MeshDesc, MeshEntry, MeshId, VertexLayout};
    use crate::app::model_preview::next::scene::object::{FunctionSlot, ModelId, ObjectId, ObjectInstance, ObjectLighting, RegionMask};
    use blam_tags::math::RealPoint3d;

    /// A unit box mesh (radius √3/2 · 2 = √3 about its centre).
    fn unit_mesh() -> MeshEntry {
        MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: Arc::from(vec![0u8; 32]),
                indices: Arc::from(vec![0u32; 3]),
                parts: Vec::new(),
                streams: Vec::new(),
                bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] },
            },
        }
    }

    fn instance(at: [f32; 3], tags: DrawableTags, cluster: Option<(u8, u16)>) -> Instance {
        Instance {
            mesh: MeshId(0),
            transform: translation(at),
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster,
            tags,
            pick: PickId::NONE,
        }
    }

    fn object(at: [f32; 3], fade: FadeRange, attachments: Vec<ObjectId>) -> ObjectInstance {
        ObjectInstance {
            model: ModelId(0),
            transform: translation(at),
            pose: None,
            regions: RegionMask::default(),
            change_colors: [[1.0; 3]; 4],
            functions: FunctionSlot(0),
            lighting: ObjectLighting::None,
            attachments,
            pick: PickId::NONE,
            sphere: BoundingSphere { center: at, radius: 1.0 },
            fade,
        }
    }

    /// From the origin looking down +x, 90° vertical, 16:9.
    fn view() -> View {
        FreeCamera { position: RealPoint3d::default(), fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0, ..FreeCamera::default() }
            .view([1280, 720])
    }

    fn ids(set: &VisibleSet) -> Vec<u32> {
        set.instances.iter().map(|(i, _)| *i).collect()
    }

    #[test]
    fn frustum_cull_keeps_what_the_view_sees() {
        let mut scene = Scene { meshes: vec![unit_mesh()], ..Scene::default() };
        let s = DrawableTags::INSTANCE;
        scene.instances = vec![
            instance([10.0, 0.0, 0.0], s, None),   // ahead
            instance([-10.0, 0.0, 0.0], s, None),  // behind
            instance([10.0, 0.0, 30.0], s, None),  // above the top plane
            instance([10.0, 0.0, 11.5], s, None),  // straddles the top plane
            instance([-10.0, 0.0, 0.0], DrawableTags::SKY, None), // the sky is never frustum culled
            instance([1.0e5, 0.0, 0.0], s, None),  // far: no far plane
        ];
        let visible = cull(&scene, &view(), None);
        assert_eq!(ids(&visible), vec![0, 3, 4, 5]);
        assert!(visible.instances.iter().all(|(_, a)| *a == 1.0));
    }

    /// The rig's instances are left to their own stages, with or without a
    /// region; the same instance tagged as an object is culled in (control).
    #[test]
    fn rig_instances_are_never_culled_in() {
        let mut scene = Scene { meshes: vec![unit_mesh()], ..Scene::default() };
        scene.instances = vec![
            instance([10.0, 0.0, 0.0], DrawableTags::OBJECT, Some((0, 1))),
            instance([10.0, 0.0, 0.0], DrawableTags::SHADOW_CASTER, Some((0, 1))),
            instance([10.0, 0.0, 0.0], DrawableTags::FLARE, None),
        ];
        assert_eq!(ids(&cull(&scene, &view(), None)), vec![0]);
        let region = VisibilityRegionView {
            clusters: vec![RegionCluster { cluster: (0, 1), volumes: Vec::new(), instances: vec![1, 2], ..RegionCluster::default() }],
        };
        assert_eq!(ids(&cull(&scene, &view(), Some(&region))), vec![0]);
        scene.instances[1].tags = DrawableTags::OBJECT;
        assert_eq!(ids(&cull(&scene, &view(), None)), vec![0, 1]);
    }

    #[test]
    fn fades_drop_instances_and_attachments_fade_by_their_parent() {
        let mut scene = Scene { meshes: vec![unit_mesh()], ..Scene::default() };
        let mut faded = instance([500.0, 0.0, 0.0], DrawableTags::INSTANCE, None);
        faded.fade = FadeRange::transition(100.0);
        let mut half = instance([98.5, 0.0, 0.0], DrawableTags::INSTANCE, None);
        half.fade = FadeRange::transition(100.0);
        scene.instances = vec![faded, half];
        // A parent with a 120/130 fade at 125 (alpha 0.5) and its child at
        // 140, which its own fade would keep but its parent's drops.
        scene.objects = vec![
            object([125.0, 0.0, 0.0], FadeRange::halo3_object(120.0, 130.0), vec![ObjectId(1)]),
            object([140.0, 0.0, 0.0], FadeRange::default(), Vec::new()),
            object([140.0, 0.0, 0.0], FadeRange::default(), Vec::new()),
        ];
        let visible = cull(&scene, &view(), None);
        assert_eq!(ids(&visible), vec![1]);
        assert!((visible.instances[0].1 - 0.5).abs() < 1e-3);
        assert_eq!(visible.objects, vec![0, 2], "the attachment fades with its parent; the loose object stays");
    }

    /// Halo 3's decal systems draw when a cluster lists them, whatever the
    /// cluster's volumes (`c_decal_system::submit`); the same instance in
    /// the cluster's buckets is held to the volume (the control).
    #[test]
    fn whole_listed_instances_skip_the_volume_test() {
        let mut scene = Scene { meshes: vec![unit_mesh()], ..Scene::default() };
        scene.instances = vec![instance([10.0, 8.0, 0.0], DrawableTags::DECAL, None)];
        let narrow = ClusterVolume { planes: vec![[0.0, 1.0, 0.0, 2.0], [0.0, -1.0, 0.0, 2.0]] };
        let listed = |whole: bool| VisibilityRegionView {
            clusters: vec![RegionCluster {
                cluster: (0, 0),
                volumes: vec![narrow.clone()],
                instances: if whole { Vec::new() } else { vec![0] },
                whole: if whole { vec![0] } else { Vec::new() },
                ..RegionCluster::default()
            }],
        };
        assert_eq!(ids(&cull(&scene, &view(), Some(&listed(true)))), vec![0]);
        assert!(ids(&cull(&scene, &view(), Some(&listed(false)))).is_empty(), "the control: a bucket instance outside the volume");
    }

    #[test]
    fn region_cull_follows_clusters_buckets_and_volumes() {
        let mut scene = Scene { meshes: vec![unit_mesh()], ..Scene::default() };
        scene.instances = vec![
            instance([10.0, 0.0, 0.0], DrawableTags::STRUCTURE, Some((0, 0))),  // 0: cluster 0's mesh
            instance([10.0, 50.0, 0.0], DrawableTags::STRUCTURE, Some((0, 1))), // 1: cluster 1's mesh, not visible
            instance([10.0, 0.0, 0.0], DrawableTags::INSTANCE, None),          // 2: bucket of cluster 0, inside
            instance([10.0, 8.0, 0.0], DrawableTags::INSTANCE, None),          // 3: bucket of cluster 0, outside its volume
            instance([10.0, 8.0, 0.0], DrawableTags::INSTANCE, None),          // 4: bucket of 0 (outside) and 2 (inside)
            instance([10.0, 0.0, 0.0], DrawableTags::INSTANCE, None),          // 5: in no bucket
            instance([0.0, 0.0, 0.0], DrawableTags::SKY, None),                // 6: sky
        ];
        // Cluster 0 is seen through a narrow volume |y| < 2; cluster 2 is
        // seen whole (no volumes).
        let narrow = ClusterVolume { planes: vec![[0.0, 1.0, 0.0, 2.0], [0.0, -1.0, 0.0, 2.0]] };
        scene.objects = vec![
            object([10.0, 0.0, 0.0], FadeRange::default(), Vec::new()),
            object([10.0, 9.0, 0.0], FadeRange::default(), Vec::new()),
            object([10.0, 0.0, 0.0], FadeRange::default(), Vec::new()),
        ];
        let region = VisibilityRegionView {
            clusters: vec![
                RegionCluster { cluster: (0, 0), volumes: vec![narrow], instances: vec![2, 3, 4], objects: vec![0, 1], ..RegionCluster::default() },
                RegionCluster { cluster: (0, 2), volumes: Vec::new(), instances: vec![4, 2], ..RegionCluster::default() },
            ],
        };
        let visible = cull(&scene, &view(), Some(&region));
        assert_eq!(ids(&visible), vec![0, 2, 4, 6], "instance 2 once, 4 through cluster 2, 3 and 5 not, the sky");
        assert_eq!(visible.objects, vec![0], "object 1 is outside the volume, object 2 in no partition");
        // No visible cluster: nothing, not even the sky.
        let empty = cull(&scene, &view(), Some(&VisibilityRegionView::default()));
        assert!(empty.instances.is_empty() && empty.objects.is_empty());
    }
}
