//! The level's debug frame: per-part flat colour, lightmap-UV checker or
//! cluster colour. Owned by B-4 (stage 2).
//!
//! - [`debug_frame`] is B-2's plain frame (`stages::plain::plain_frame`) in
//!   the chosen colouring; B-2's `run_frame` draws it into the host's
//!   targets (route A).
//! - [`visible_level`] is what it draws: the portal walk from the free
//!   camera (`starting_cluster`, then `visibility_build_region`) handed to
//!   B-2's `cull` as a [`VisibilityRegionView`], or every cluster (the
//!   frustum alone) when asked.

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::visibility::visibility_collection::{CameraClusterState, VisibilityRules, starting_cluster};
use blam_sim::visibility::visibility_portal_activation::PortalActivity;
use blam_sim::visibility::visibility_portal_traversal::visibility_build_region;
use blam_sim::visibility::visibility_projections_and_volumes::VisibilityProjection;
use blam_tags::math::{RealPoint3d, RealVector3d};

use super::scene_build::LevelScene;
use crate::app::model_preview::next::camera::FreeCamera;
use crate::app::model_preview::next::camera::free::{FREE_CAMERA_FOV_Y, FREE_CAMERA_NEAR};
use crate::app::model_preview::next::scene::cull::{ClusterVolume, RegionCluster};
use crate::app::model_preview::next::scene::{VisibilityRegionView, VisibleSet, cull};
use crate::app::model_preview::next::stages::FrameDesc;
use crate::app::model_preview::next::stages::plain::{PlainColour, plain_frame};

/// How the level view draws: the game's own frame, or a debug colouring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DebugColour {
    /// The game's frame (Halo 3: `games::halo3::level_frame`); a level with
    /// none draws [`Self::FlatPart`].
    #[default]
    Game,
    /// A flat colour per part, by its material.
    FlatPart,
    /// A checker over the lightmap texcoords.
    LightmapChecker,
    /// A colour per cluster.
    Cluster,
}

impl DebugColour {
    pub const ALL: [DebugColour; 4] = [DebugColour::Game, DebugColour::FlatPart, DebugColour::LightmapChecker, DebugColour::Cluster];

    /// B-2's plain colouring for it (the game frame's stand-in where a
    /// level has none: flat colours).
    pub fn plain(self) -> PlainColour {
        match self {
            DebugColour::Game | DebugColour::FlatPart => PlainColour::Material,
            DebugColour::LightmapChecker => PlainColour::LightmapChecker,
            DebugColour::Cluster => PlainColour::Cluster,
        }
    }

    /// The name the panel shows.
    pub fn label(self) -> &'static str {
        match self {
            DebugColour::Game => "Game shaders",
            DebugColour::FlatPart => "Flat colour per part",
            DebugColour::LightmapChecker => "Lightmap UV checker",
            DebugColour::Cluster => "Cluster colour",
        }
    }
}

/// The level's debug frame for `colour`: B-2's plain frame, no wireframe.
/// (The game frame needs the level: `LevelScene::frame`.)
pub fn debug_frame(colour: DebugColour) -> FrameDesc {
    plain_frame(colour.plain(), false)
}

/// A flat colour for `key`, sRGB bytes with alpha 255: hashed, kept away
/// from black and white.
pub fn key_colour(key: u32) -> [u8; 4] {
    let mut x = key.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    let channel = |shift: u32| 48 + ((x >> shift) & 0xFF) as u8 / 4 * 3;
    [channel(0), channel(8), channel(16), 255]
}

/// [`key_colour`] as a linear, opaque material colour.
pub fn material_colour(key: u32) -> [f32; 4] {
    let [r, g, b, _] = key_colour(key);
    let linear = |c: u8| (f32::from(c) / 255.0).powf(2.2);
    [linear(r), linear(g), linear(b), 1.0]
}

/// The camera's vertical field of view (B-2's default when unset).
fn fov_y(camera: &FreeCamera) -> f32 {
    if camera.fov_y > 0.0 { camera.fov_y } else { FREE_CAMERA_FOV_Y }
}

/// Tangents of the camera's half angles for a `size` pixel view.
pub fn tan_half(camera: &FreeCamera, size: [u32; 2]) -> [f32; 2] {
    let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
    let v = (fov_y(camera) * 0.5).tan();
    [v * aspect, v]
}

/// The camera as the portal walk sees it: no far plane.
pub fn walk_projection(camera: &FreeCamera, size: [u32; 2]) -> VisibilityProjection {
    let [f, u] = [camera.forward(), camera.up()];
    VisibilityProjection {
        position: camera.position,
        forward: RealVector3d { i: f[0], j: f[1], k: f[2] },
        up: RealVector3d { i: u[0], j: u[1], k: u[2] },
        tan_half: tan_half(camera, size),
        z_near: FREE_CAMERA_NEAR,
        z_far: None,
    }
}

/// The ray through the viewport point `ndc` (−1..1, y up) of a `size` pixel
/// view: its origin and unit direction.
pub fn camera_ray(camera: &FreeCamera, size: [u32; 2], ndc: [f32; 2]) -> ([f32; 3], [f32; 3]) {
    let [tx, ty] = tan_half(camera, size);
    let [f, u, r] = [camera.forward(), camera.up(), camera.right()];
    let d: [f32; 3] = std::array::from_fn(|i| f[i] + r[i] * ndc[0] * tx + u[i] * ndc[1] * ty);
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(f32::MIN_POSITIVE);
    let p = camera.position;
    ([p.x, p.y, p.z], [d[0] / length, d[1] / length, d[2] / length])
}

/// What the camera sees of the level.
#[derive(Debug, Clone, Default)]
pub struct VisibleLevel {
    /// B-2's culled set: scene instances and their fades.
    pub visible: VisibleSet,
    /// The clusters the walk reached (every cluster when all are shown).
    pub clusters: Vec<ClusterReference>,
    /// The cluster the walk started from; `None` when the camera has never
    /// been in a leaf (Halo CE and Halo 2 then draw nothing).
    pub start: Option<ClusterReference>,
    /// The walk hit a family limit: the region is incomplete.
    pub overflowed: bool,
}

impl VisibleLevel {
    /// The scene instances drawn.
    pub fn instance_indices(&self) -> Vec<u32> {
        self.visible.instances.iter().map(|&(i, _)| i).collect()
    }
}

/// What `camera` sees of `level` in a `size` pixel view: the clusters the
/// portal walk reaches, each with the volumes it is seen through (outward
/// planes, `visibility_volume_test_sphere`'s) and the placed instances its
/// buckets list, culled and faded by B-2's `cull`; with `all_clusters`, the
/// frustum alone.
pub fn visible_level(
    level: &Level,
    scene: &LevelScene,
    camera: &FreeCamera,
    size: [u32; 2],
    all_clusters: bool,
    state: &mut CameraClusterState,
) -> VisibleLevel {
    let mut visible = walk_level(level, scene, camera, size, all_clusters, state);
    // Reach's rain follows the camera: its drops join every visible set.
    if let Some(reach) = &scene.reach {
        visible.visible.instances.retain(|(i, _)| !reach.rain.iter().any(|(r, _)| r == i));
        visible.visible.instances.extend(reach.rain.iter().copied());
    }
    if let Some(halo2) = &scene.halo2 {
        halo2.set_frame_view(camera.view(size), visible.start, all_clusters);
    }
    if let Some(ce) = &scene.ce {
        ce.update(level, &camera.view(size));
    }
    if let Some(reach) = &scene.reach {
        reach.set_frame_view(camera.view(size));
    }
    if let Some(halo4) = &scene.halo4 {
        halo4.set_frame_view(camera.view(size));
        halo4.set_frame_cluster(visible.start.map(|c| (c.bsp, c.cluster)));
    }
    // The game frame's per-view values follow the camera's cluster and the
    // sky its clusters see.
    if let Some(halo3) = &scene.halo3 {
        let eye = camera.position;
        halo3.state.update_view_at(level, visible.start, &visible.clusters, Some([eye.x, eye.y, eye.z]));
        if let Some(odst) = &halo3.odst {
            // ODST's camera fx (the vision overlay first while VISR shows,
            // no palette bloom override), and the culled set the fade
            // stages split.
            use crate::app::model_preview::next::games::odst::frame::odst_view_camera_fx;
            let overlay = odst.overlay.as_ref().filter(|_| odst.visr_shown() && odst.visr.as_ref().is_some_and(|v| v.overlays_camera_fx()));
            halo3.state.set_camera_fx(odst_view_camera_fx(&halo3.state, visible.start, overlay));
            if let Ok(mut held) = odst.visible.write() {
                *held = Some(visible.visible.clone());
            }
        }
        let view = camera.view(size);
        halo3.state.set_frame_view(view);
        halo3.frame.update(&halo3.state, &view);
    }
    visible
}

fn walk_level(
    level: &Level,
    scene: &LevelScene,
    camera: &FreeCamera,
    size: [u32; 2],
    all_clusters: bool,
    state: &mut CameraClusterState,
) -> VisibleLevel {
    let view = camera.view(size);
    let start = starting_cluster(&level.collision, &level.portals, level.active, camera.position, state);
    if all_clusters {
        let clusters = scene
            .cluster_counts
            .iter()
            .flat_map(|&(bsp, count)| (0..count).map(move |cluster| ClusterReference { bsp, cluster }))
            .collect();
        return VisibleLevel { visible: cull(&scene.scene, &view, None), clusters, start, overflowed: false };
    }
    let Some(start) = start else {
        return VisibleLevel::default();
    };
    let rules = VisibilityRules::for_family(level.scenario.family);
    let activity = PortalActivity::all_open(&level.portals);
    let region = visibility_build_region(&level.portals, &rules, &walk_projection(camera, size), start, &activity);
    let region_view = VisibilityRegionView {
        clusters: region
            .clusters
            .iter()
            .map(|reached| {
                let c = reached.cluster;
                RegionCluster {
                    cluster: (c.bsp, c.cluster),
                    volumes: region
                        .cluster_volumes(reached)
                        .iter()
                        .map(|volume| ClusterVolume { planes: volume.planes.iter().map(|p| [p.i, p.j, p.k, p.d]).collect() })
                        .collect(),
                    instances: scene.bucket_instances.get(&(c.bsp, c.cluster)).cloned().unwrap_or_default(),
                    objects: Vec::new(),
                }
            })
            .collect(),
    };
    VisibleLevel {
        visible: cull(&scene.scene, &view, Some(&region_view)),
        clusters: region.clusters.iter().map(|c| c.cluster).collect(),
        start: Some(start),
        overflowed: region.overflowed,
    }
}

/// `p` as the engine's point.
pub fn engine_point(p: [f32; 3]) -> RealPoint3d {
    RealPoint3d { x: p[0], y: p[1], z: p[2] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_colouring_is_its_own_plain_entry() {
        let entries: std::collections::HashSet<&str> =
            DebugColour::ALL.iter().filter(|c| **c != DebugColour::Game).map(|c| debug_frame(*c).stages[1].entry.0).collect();
        assert_eq!(entries.len(), 3, "the three colourings must differ");
        assert_eq!(debug_frame(DebugColour::Game).stages[1].entry, debug_frame(DebugColour::FlatPart).stages[1].entry, "without a level, the game frame stands in as flat colour");
        assert_eq!(debug_frame(DebugColour::Cluster).stages[0].name, "depth prepass");
        assert!(!debug_frame(DebugColour::FlatPart).stages.iter().any(|s| s.name == "wireframe"));
    }

    #[test]
    fn key_colours_are_stable_and_differ() {
        assert_eq!(key_colour(7), key_colour(7));
        assert_ne!(key_colour(7), key_colour(8));
        assert!(key_colour(0)[..3].iter().all(|&c| (48..=240).contains(&c)));
        let linear = material_colour(7);
        assert!(linear[..3].iter().all(|&c| c > 0.0 && c < 1.0) && linear[3] == 1.0);
    }

    #[test]
    fn the_centre_ray_is_forward_and_the_edge_leans_by_the_half_angle() {
        let camera = FreeCamera { position: engine_point([1.0, 2.0, 3.0]), yaw: 0.8, pitch: -0.3, fov_y: 1.0, speed: 1.0 };
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let size = [300, 200];
        let (origin, dir) = camera_ray(&camera, size, [0.0, 0.0]);
        assert_eq!(origin, [1.0, 2.0, 3.0]);
        assert!((dot(dir, camera.forward()) - 1.0).abs() < 1e-5);
        let (_, edge) = camera_ray(&camera, size, [1.0, 0.0]);
        let r = camera.right();
        assert!((dot(edge, r) / dot(edge, camera.forward()) - tan_half(&camera, size)[0]).abs() < 1e-4);
        assert!((tan_half(&camera, size)[0] / tan_half(&camera, size)[1] - 1.5).abs() < 1e-5);
    }
}
