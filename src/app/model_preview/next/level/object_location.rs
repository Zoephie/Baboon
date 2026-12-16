//! Where a placed object is first found (Halo 3's `object_find_initial_location`).
//!
//! CANNON (fix round 16): Avalanche's man cannon cores (`machines[0]` to
//! `[3]`, `avalanche_man_cannon_01`, the moving part inside each structure
//! shell) never drew: their bounding sphere's centre lies under the ground,
//! in no cluster, and so does the centre raised by the reconnect's
//! soft-surface retry, which left them in no cluster's object list. The game
//! first locates a new object with `object_find_initial_location`, whose
//! sphere test finds the ground the cannon stands in.

use std::collections::HashMap;

use blam_sim::physics::collisions::LevelCollision;
use blam_sim::scenario::scenario_constants::BspMask;
use blam_sim::structures::structure_bsp_constants::ClusterReference;

use super::debug_frame::engine_point;
use blam_render::render::render_scene::Scene;
use blam_sim::math::bounds::BoundingSphere;
use blam_render::render::render_visibility::ultimate_parents;
use blam_render::render::render_instance::PickId;

/// How much wider an object's attached sphere is than its bounding sphere
/// (`k_object_bounding_sphere_motion_distance`, Ares `objects.cpp:643`).
pub const OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE: f32 = 0.1;

/// How far off a surface's plane [`sphere_contact_cluster`] looks for the
/// leaf beside it.
const SURFACE_LEAF_OFFSET: f32 = 1.0e-3;

/// `object_placement_find_initial_location` (H3 MCC Sapien `0x14095ECE0`):
/// in each active BSP in index order, the first structure surface a sphere
/// about `centre` of `radius` touches (`collision_bsp_test_sphere` with flags
/// 5, early out and test geometry: blam-sim `surfaces_in_sphere`'s first, the
/// same walk), and the cluster of the leaf the walk found it in
/// (`surface_leaf_indices[0]`, `scenario_location_from_leaf`). The first BSP
/// with a surface decides.
///
/// The leaf is taken as the one holding the surface's centre just off its
/// plane, the back side first (the walk descends a straddled plane's back
/// child first), since a leaf lists the surfaces on its own boundary.
pub fn sphere_contact_cluster(collision: &LevelCollision, active: BspMask, centre: [f32; 3], radius: f32) -> Option<ClusterReference> {
    let c = engine_point(centre);
    let bsp = collision.bsps.iter().filter(|bsp| active.contains(bsp.index)).find_map(|bsp| {
        let surface = *bsp.structure.surfaces_in_sphere(c, radius).first()?;
        Some((bsp, surface))
    });
    let (bsp, surface) = bsp?;
    let model = &bsp.structure;
    let polygon = model.surface_polygon(surface);
    let plane = model.planes.get(model.surfaces.get(surface as usize)?.plane_index() as usize)?;
    if polygon.is_empty() {
        return None;
    }
    let n = polygon.len() as f32;
    let middle = polygon.iter().fold([0.0f32; 3], |m, p| [m[0] + p.x / n, m[1] + p.y / n, m[2] + p.z / n]);
    let leaf = [-SURFACE_LEAF_OFFSET, SURFACE_LEAF_OFFSET].into_iter().find_map(|t| {
        model.bsp3d_test_point(engine_point([middle[0] + plane.i * t, middle[1] + plane.j * t, middle[2] + plane.k * t]))
    })?;
    Some(ClusterReference { bsp: bsp.index, cluster: bsp.cluster_of_leaf(leaf)? })
}

/// A scene object's attached sphere, which the game lists and locates it
/// by (`object_compute_bounding_sphere`, Ares `objects.cpp:9586`, and
/// `object_compute_bounding_sphere_recursive` `:9663`): its bounding sphere
/// (`ObjectInstance::sphere`) grown to hold each descendant's bounding
/// sphere about the same centre, then wider by
/// [`OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE`].
pub fn attached_sphere(scene: &Scene, object: u32) -> Option<BoundingSphere> {
    let root = scene.objects.get(object as usize)?;
    let centre = root.sphere.center;
    let mut radius = root.sphere.radius;
    let mut pending: Vec<u32> = root.attachments.iter().map(|a| a.0).collect();
    // Bounded, in case attachments form a loop.
    let mut left = scene.objects.len();
    while let Some(child) = pending.pop() {
        let Some(child) = scene.objects.get(child as usize).filter(|_| left > 0) else { continue };
        left -= 1;
        let d: f32 = (0..3).map(|k| (child.sphere.center[k] - centre[k]).powi(2)).sum::<f32>().sqrt();
        radius = radius.max(d + child.sphere.radius);
        pending.extend(child.attachments.iter().map(|a| a.0));
    }
    Some(BoundingSphere { center: centre, radius: radius + OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE })
}

/// Where each of a scene's objects is located from: the ultimate parent
/// (a child is not connected to the map itself; it draws where its parent
/// is listed), that parent's [`attached_sphere`] and its position.
pub struct AttachedBounds {
    by_pick: HashMap<PickId, u32>,
    roots: Vec<u32>,
}

impl AttachedBounds {
    /// The bounds of `scene`'s objects.
    pub fn of(scene: &Scene) -> Self {
        let by_pick = scene.objects.iter().enumerate().map(|(i, o)| (o.pick, i as u32)).collect();
        AttachedBounds { by_pick, roots: ultimate_parents(scene) }
    }

    /// For the object `pick` names: its ultimate parent (a `scene.objects`
    /// index), that parent's attached sphere and its position.
    pub fn root_of(&self, scene: &Scene, pick: PickId) -> Option<(u32, BoundingSphere, [f32; 3])> {
        let object = *self.by_pick.get(&pick)?;
        let root = *self.roots.get(object as usize)?;
        let t = &scene.objects.get(root as usize)?.transform;
        Some((root, attached_sphere(scene, root)?, [t[9], t[10], t[11]]))
    }
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::next::level::debug_frame::{
        ObjectLocationRetry, engine_point, level_object_partition, partition_objects,
    };
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use super::{AttachedBounds, OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE, attached_sphere};
    use blam_sim::math::bounds::BoundingSphere;
    use blam_sim::visibility::visibility_collection::FadeRange;
    use blam_render::render::render_instance::PickId;
    use blam_render::render::render_objects::FunctionSlot;
    use blam_render::render::render_objects::ModelId;
    use blam_render::render::render_objects::ObjectId;
    use blam_render::render::render_objects::ObjectInstance;
    use blam_render::render::render_objects::ObjectLighting;
    use blam_render::render::render_objects::RegionMask;
    use blam_render::render::render_instance::DrawableTags;
    use blam_render::render::render_scene::Scene;
    use crate::core::game::GameId;
    use blam_sim::physics::collisions::LeafLocator;
    use blam_sim::structures::cluster_partitions::structure_clusters_in_sphere;

    /// `machines[0]`, `[1]` and `[2]` (`avalanche_man_cannon_01`, the
    /// cannon's moving core inside its structure shell), each with the
    /// cluster the user's camera was in near it (shots 8 and 1).
    /// The buried cannons, each with the cluster of the user's camera that
    /// saw it (23 in shot 8, 6 in shot 1); machines[0], the −x mirror of
    /// machines[1], was in no shot, so only its listing is checked.
    const BURIED: [([f32; 3], Option<u16>); 3] = [
        ([-26.997_9, -4.298_59, -4.365_41], None),
        ([27.039_4, -4.287_32, -4.352_309], Some(23)),
        ([48.102_92, 33.639_68, -0.241_519_8], Some(6)),
    ];

    fn avalanche() -> Option<std::sync::Arc<LoadedLevel>> {
        let game = GameId::Halo3;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join("levels/multi/s3d_avalanche/s3d_avalanche.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return None;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\s3d_avalanche\\s3d_avalanche".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("s3d_avalanche loads"))
    }

    /// The object instances whose origin is `at`.
    fn instances_at(loaded: &LoadedLevel, at: [f32; 3]) -> Vec<u32> {
        let scene = &loaded.scene.scene;
        (0..scene.instances.len() as u32)
            .filter(|&i| {
                let instance = &scene.instances[i as usize];
                let t = &instance.transform;
                instance.tags.intersects(DrawableTags::OBJECT) && (0..3).all(|k| (t[9 + k] - at[k]).abs() < 1.0e-3)
            })
            .collect()
    }

    /// The cannons, whose sphere centres lie in the ground, are located and
    /// listed (in the cluster of the user's camera near them, where a shot
    /// saw them) once the partition first looks as
    /// `object_find_initial_location` does. Control: without that search
    /// (the reconnect's retry alone, the old rule) each is outside.
    #[test]
    fn avalanche_buried_man_cannons_join_the_clusters_around_them() {
        let Some(loaded) = avalanche() else { return };
        let level = &loaded.level;
        let partition = level_object_partition(level, &loaded.scene.scene);
        let old = partition_objects(
            &loaded.scene.scene,
            ObjectLocationRetry::for_game(level.scenario.game),
            None,
            &|p| level.collision.cluster_at(level.active, engine_point(p)),
            &|start, centre, radius, max| structure_clusters_in_sphere(&level.portals, start, engine_point(centre), radius, max),
        );
        let listed_in = |p: &crate::app::model_preview::next::level::debug_frame::ObjectPartition, i: u32| {
            let mut clusters: Vec<u16> = p.clusters.iter().filter(|(_, l)| l.contains(&i)).map(|(k, _)| k.1).collect();
            clusters.sort_unstable();
            clusters
        };
        for (at, cluster) in BURIED {
            let instances = instances_at(&loaded, at);
            assert!(!instances.is_empty(), "a cannon at {at:?}");
            for i in instances {
                println!("cannon at {at:?}, instance {i}: located {:?}, listed in {:?}", partition.location.get(&i), listed_in(&partition, i));
                assert!(partition.location.contains_key(&i), "instance {i} is located");
                let listed = listed_in(&partition, i);
                assert!(!listed.is_empty(), "instance {i} is listed");
                if let Some(cluster) = cluster {
                    assert!(listed.contains(&cluster), "instance {i} is listed in cluster {cluster}");
                }
                assert_eq!(old.location.get(&i), None, "control: the retry alone leaves instance {i} outside");
                assert!(listed_in(&old, i).is_empty(), "control: instance {i} listed nowhere");
            }
        }
    }

    fn object(at: [f32; 3], radius: f32, attachments: Vec<u32>, pick: u32) -> ObjectInstance {
        let mut transform = blam_sim::math::bounds::IDENTITY_TRANSFORM;
        transform[9..12].copy_from_slice(&at);
        ObjectInstance {
            model: ModelId(0),
            transform,
            pose: None,
            regions: RegionMask::default(),
            change_colors: [[1.0; 3]; 4],
            functions: FunctionSlot(0),
            lighting: ObjectLighting::None,
            attachments: attachments.into_iter().map(ObjectId).collect(),
            pick: PickId::object(pick),
            sphere: BoundingSphere { center: at, radius },
            fade: FadeRange::default(),
        }
    }

    /// An object's attached sphere keeps its own centre and holds its
    /// children's and grandchildren's spheres, 0.1 wider; a child is located
    /// from its ultimate parent. Control: a lone object's is its own sphere
    /// 0.1 wider.
    #[test]
    fn attached_spheres_hold_the_children_about_the_parents_centre() {
        let scene = Scene {
            objects: vec![
                object([0.0; 3], 1.0, vec![1], 10),
                object([3.0, 0.0, 0.0], 0.5, vec![2], 11),
                object([0.0, 4.0, 0.0], 2.0, Vec::new(), 12),
                object([9.0, 9.0, 9.0], 0.25, Vec::new(), 13),
            ],
            ..Default::default()
        };
        let parent = attached_sphere(&scene, 0).expect("a sphere");
        assert_eq!(parent.center, [0.0; 3]);
        assert!((parent.radius - (6.0 + OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE)).abs() < 1e-5, "{parent:?}");
        let bounds = AttachedBounds::of(&scene);
        let (root, sphere, position) = bounds.root_of(&scene, PickId::object(12)).expect("the grandchild's root");
        assert_eq!((root, sphere.center, position), (0, [0.0; 3], [0.0; 3]));
        let lone = attached_sphere(&scene, 3).expect("a sphere");
        assert!((lone.radius - (0.25 + OBJECT_BOUNDING_SPHERE_MOTION_DISTANCE)).abs() < 1e-6, "control: {lone:?}");
        assert_eq!(bounds.root_of(&scene, PickId::object(13)).map(|r| r.0), Some(3));
    }
}
