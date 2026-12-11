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
//!
//! The walk (W12) reads the level's door state and its object partition
//! ([`LevelWalk`], kept on the scene):
//! - Doors: the portals the placed machines leave open at rest
//!   (`visibility_doors_level::level_doors`, read at load). A level loaded
//!   without it walks every portal open.
//! - Objects: an object belongs to every cluster its bounding sphere reaches
//!   from the cluster holding its centre (`object_reconnect_to_map` →
//!   `cluster_partition_reconnect` → `structure_clusters_in_sphere`, Ares
//!   `objects.cpp:8462`, `cluster_partitions.cpp:118`), at most 256
//!   (`MAXIMUM_CLUSTERS_PER_DATUM`); one outside the map is in none and is
//!   not drawn by the walk. A visible cluster lists its objects' instances
//!   beside its instance buckets, so B-2's `cull` tests them against that
//!   cluster's volumes.
//!
//! Time (F8-TIME): a still view holds one moment, never the wall clock. The
//! live view runs a [`LevelClock`] on the host's frame time and hands each
//! frame its [`LevelMoment`]: [`scene_at`] gives the executor the scene at
//! that time (`ViewConstants::time`, which every layer's time functions,
//! water, skies, wind and scrolling read per draw), and [`advance_level`]
//! steps what runs by steps (Halo 3's patchy fog by the frame's `dt`, the
//! effect scenery and weather particles to `STILL_TIME` + time, Halo 3's
//! light functions). Tests and stills pass a fixed moment
//! ([`LevelMoment::still`]: no step), so they stay deterministic.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use blam_sim::physics::collisions::LeafLocator;
use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::cluster_partitions::structure_clusters_in_sphere;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::visibility::visibility_collection::{CameraClusterState, PortalGraph, VisibilityRegion, VisibilityRules, starting_cluster};
use blam_sim::visibility::visibility_doors_level::LevelDoors;
use blam_sim::visibility::visibility_portal_activation::PortalActivity;
use blam_sim::visibility::visibility_portal_traversal::visibility_build_region;
use blam_sim::visibility::visibility_projections_and_volumes::VisibilityProjection;
use blam_tags::game::GameId;
use blam_tags::math::{RealPoint3d, RealVector3d};

use super::scene_build::LevelScene;
use crate::app::model_preview::next::camera::FreeCamera;
use crate::app::model_preview::next::camera::free::{FREE_CAMERA_FOV_Y, FREE_CAMERA_NEAR};
use crate::app::model_preview::next::scene::bounds::BoundingSphere;
use crate::app::model_preview::next::scene::cull::{ClusterVolume, RegionCluster, instance_sphere};
use crate::app::model_preview::next::scene::instance::Picked as PickedKind;
use crate::app::model_preview::next::effects::systems::STILL_TIME;
use crate::app::model_preview::next::scene::{DrawableTags, MaterialEntry, Scene, VisibilityRegionView, VisibleSet, cull};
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
    /// A colour per entry of one cluster palette (Sapien's cluster
    /// properties / cluster palettes, plan §1.1 C14): clusters that take the
    /// same entry share a colour, unpainted (NONE) clusters are grey. The
    /// frame is the cluster colouring's; the scene it draws has each
    /// cluster's id replaced by its entry's
    /// (`overlay::structure::colouring_scene`), which the panel hands the
    /// viewport in place of the level's scene.
    Palette(ClusterPaletteKind),
    /// The PVS from a chosen cluster (Sapien's `pvs!` debug): the chosen
    /// cluster, the clusters its stored PVS row holds, and the rest grey.
    /// Drawn as [`Self::Palette`] is, through a remapped scene.
    Pvs,
}

impl DebugColour {
    /// The colourings every level offers (the Level card's list). The
    /// palette and PVS colourings depend on the game and the level and are
    /// offered by the Clusters card ([`Self::choices`]).
    pub const ALL: [DebugColour; 4] = [DebugColour::Game, DebugColour::FlatPart, DebugColour::LightmapChecker, DebugColour::Cluster];

    /// Every colouring for `game`: [`Self::ALL`], the game's cluster
    /// palettes, then the PVS colouring.
    pub fn choices(game: Option<GameId>) -> Vec<DebugColour> {
        let mut out = Self::ALL.to_vec();
        if let Some(game) = game {
            out.extend(ClusterPaletteKind::of_game(game).iter().map(|&k| DebugColour::Palette(k)));
        }
        out.push(DebugColour::Pvs);
        out
    }

    /// Whether the colouring draws a remapped scene (cluster ids replaced:
    /// palette entries, the PVS set) rather than the level's own.
    pub fn remaps_clusters(self) -> bool {
        matches!(self, DebugColour::Palette(_) | DebugColour::Pvs)
    }

    /// B-2's plain colouring for it (the game frame's stand-in where a
    /// level has none: flat colours).
    pub fn plain(self) -> PlainColour {
        match self {
            DebugColour::Game | DebugColour::FlatPart => PlainColour::Material,
            DebugColour::LightmapChecker => PlainColour::LightmapChecker,
            DebugColour::Cluster | DebugColour::Palette(_) | DebugColour::Pvs => PlainColour::Cluster,
        }
    }

    /// The name the panel shows.
    pub fn label(self) -> &'static str {
        match self {
            DebugColour::Game => "Game shaders",
            DebugColour::FlatPart => "Flat colour per part",
            DebugColour::LightmapChecker => "Lightmap UV checker",
            DebugColour::Cluster => "Cluster colour",
            DebugColour::Palette(kind) => kind.colouring_label(),
            DebugColour::Pvs => "PVS from a cluster",
        }
    }
}

/// One per-cluster palette a game's Sapien paints (the union over the
/// games; [`Self::of_game`] lists each game's, from the census):
/// - Halo CE "Cluster properties": Fog, Background sound, Sound
///   environment, Weather (`haloce.md` §3.3), the sbsp clusters' `fog`,
///   `background sound`, `sound environment`, `weather`;
/// - Halo 2 "Cluster palettes": Background sound, Sound environment,
///   Weather, Atmospheric fog (`halo2.md` §3.2), the sbsp clusters'
///   `background sound`, `sound environment`, `weather`, `scenario
///   atmospheric fog index`;
/// - Halo 3, ODST, Reach: Acoustics, Weather, Atmosphere, CameraFX
///   (`halo3.md` §3.1, `halo3odst.md` §3.1, `haloreach.md` §3.1), the
///   scenario's `scenario cluster data`;
/// - Halo 4 and H2AMP: Acoustics, Atmosphere, CameraFX (`halo4.md` §3.2,
///   `halo2amp.md` §3.2).
///
/// (The plan's C14 row lists "H2+ acoustics / weather / atmosphere /
/// camera FX"; the Halo 2 census names Halo 2's own four, which this
/// follows.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClusterPaletteKind {
    Fog,
    BackgroundSound,
    SoundEnvironment,
    Weather,
    AtmosphericFog,
    Acoustics,
    Atmosphere,
    CameraFx,
}

impl ClusterPaletteKind {
    pub const ALL: [ClusterPaletteKind; 8] = [
        ClusterPaletteKind::Fog,
        ClusterPaletteKind::BackgroundSound,
        ClusterPaletteKind::SoundEnvironment,
        ClusterPaletteKind::Weather,
        ClusterPaletteKind::AtmosphericFog,
        ClusterPaletteKind::Acoustics,
        ClusterPaletteKind::Atmosphere,
        ClusterPaletteKind::CameraFx,
    ];

    /// The palettes `game`'s Sapien paints, in its hierarchy's order.
    pub fn of_game(game: GameId) -> &'static [ClusterPaletteKind] {
        use ClusterPaletteKind::*;
        match game {
            GameId::HaloCe => &[Fog, BackgroundSound, SoundEnvironment, Weather],
            GameId::Halo2 => &[BackgroundSound, SoundEnvironment, Weather, AtmosphericFog],
            GameId::Halo3 | GameId::Halo3Odst => &[Acoustics, Weather, Atmosphere, CameraFx],
            GameId::HaloReach => &[Acoustics, Atmosphere, CameraFx, Weather],
            GameId::Halo4 | GameId::Halo2Amp => &[Acoustics, Atmosphere, CameraFx],
            _ => &[],
        }
    }

    /// Its slot in a per-cluster row ([`Self::ALL`] order).
    pub fn slot(self) -> usize {
        self as usize
    }

    /// The palette's name, as Sapien's hierarchy shows it.
    pub fn label(self) -> &'static str {
        match self {
            ClusterPaletteKind::Fog => "Fog",
            ClusterPaletteKind::BackgroundSound => "Background sound",
            ClusterPaletteKind::SoundEnvironment => "Sound environment",
            ClusterPaletteKind::Weather => "Weather",
            ClusterPaletteKind::AtmosphericFog => "Atmospheric fog",
            ClusterPaletteKind::Acoustics => "Acoustics",
            ClusterPaletteKind::Atmosphere => "Atmosphere",
            ClusterPaletteKind::CameraFx => "CameraFX",
        }
    }

    /// The colouring's name in the colouring lists.
    pub fn colouring_label(self) -> &'static str {
        match self {
            ClusterPaletteKind::Fog => "Cluster palette: Fog",
            ClusterPaletteKind::BackgroundSound => "Cluster palette: Background sound",
            ClusterPaletteKind::SoundEnvironment => "Cluster palette: Sound environment",
            ClusterPaletteKind::Weather => "Cluster palette: Weather",
            ClusterPaletteKind::AtmosphericFog => "Cluster palette: Atmospheric fog",
            ClusterPaletteKind::Acoustics => "Cluster palette: Acoustics",
            ClusterPaletteKind::Atmosphere => "Cluster palette: Atmosphere",
            ClusterPaletteKind::CameraFx => "Cluster palette: CameraFX",
        }
    }

    /// The key [`Self::key`] gives back, for the level shot's
    /// `BABOON_LEVEL_COLOUR` and the hierarchy.
    pub fn from_key(key: &str) -> Option<ClusterPaletteKind> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// A short key: `fog`, `background_sound`, `sound_environment`,
    /// `weather`, `atmospheric_fog`, `acoustics`, `atmosphere`, `camera_fx`.
    pub fn key(self) -> &'static str {
        match self {
            ClusterPaletteKind::Fog => "fog",
            ClusterPaletteKind::BackgroundSound => "background_sound",
            ClusterPaletteKind::SoundEnvironment => "sound_environment",
            ClusterPaletteKind::Weather => "weather",
            ClusterPaletteKind::AtmosphericFog => "atmospheric_fog",
            ClusterPaletteKind::Acoustics => "acoustics",
            ClusterPaletteKind::Atmosphere => "atmosphere",
            ClusterPaletteKind::CameraFx => "camera_fx",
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
/// buckets list and the objects its partition holds, culled and faded by
/// B-2's `cull`; the walk crosses only the portals the level's doors leave
/// open ([`LevelWalk`]). With `all_clusters`, the frustum alone.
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
        reach.set_frame_cluster(visible.start);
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
        // Only the view's `skies[0]` draws (`expand_sky_object`).
        halo3.frame.keep_visible_sky(&mut visible.visible, &halo3.state);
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

/// The longest step the live clock takes in one frame, seconds: a frame
/// after a pause (the panel hidden, the app idle) steps this far, not the
/// whole pause, so no stepped layer runs minutes of simulation at once.
pub const LEVEL_CLOCK_MAX_STEP: f32 = 0.25;

/// One moment of the level: its time (seconds since the view opened, on
/// the level's clock) and the step since the last frame drawn (0 in a
/// still).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LevelMoment {
    pub time: f32,
    pub dt: f32,
}

impl LevelMoment {
    /// A still at `time`: nothing steps.
    pub fn still(time: f32) -> Self {
        Self { time, dt: 0.0 }
    }
}

/// The live view's clock: the level's time, advanced by the host's frame
/// time while running, each step at most [`LEVEL_CLOCK_MAX_STEP`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LevelClock {
    /// Seconds the level has run.
    pub time: f32,
    /// The host's time at the last tick (egui's `input.time`).
    last: Option<f64>,
}

impl LevelClock {
    /// The moment at the host's time `now`: the step since the last tick
    /// when `running` (0 the first tick, when paused, or when `now` goes
    /// back), clamped to [`LEVEL_CLOCK_MAX_STEP`].
    pub fn tick(&mut self, now: f64, running: bool) -> LevelMoment {
        let dt = match self.last {
            Some(last) if running => ((now - last) as f32).clamp(0.0, LEVEL_CLOCK_MAX_STEP),
            _ => 0.0,
        };
        self.last = Some(now);
        self.time += dt;
        LevelMoment { time: self.time, dt }
    }
}

/// `scene` at `time` seconds: the same meshes, instances, objects and
/// materials (shared, so the caches see the same meshes), with the view's
/// time set. The executor writes it to the view header and every layer
/// reads it per draw (`DrawContext::scene.constants.view.time`).
pub fn scene_at(scene: &Scene, time: f32) -> Scene {
    let mut constants = scene.constants.clone();
    constants.view.time = time;
    Scene {
        meshes: scene.meshes.clone(),
        instances: scene.instances.clone(),
        objects: scene.objects.clone(),
        materials: scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(),
        constants,
        bounds: scene.bounds,
    }
}

/// Whether the level's picture changes with time in `colour`: the game
/// frame of a level with one (every game's carries some animated layer:
/// water, sky, wind, scrolling textures, particles). The debug colourings
/// are still.
pub fn level_animates(scene: &LevelScene, colour: DebugColour) -> bool {
    colour == DebugColour::Game
        && (scene.halo3.is_some() || scene.reach.is_some() || scene.halo4.is_some() || scene.halo2.is_some() || scene.ce.is_some())
}

/// Run the level's stepped layers to `moment` as seen from `camera` in a
/// `size` pixel view (call after [`visible_level`], each frame drawn):
/// Halo 3's light functions take the moment's time and its patchy fog
/// drifts by the moment's step; every game's kept particle sets (effect
/// scenery, Halo 3's weather) run to `STILL_TIME` + time, so time 0 is the
/// still's moment and changes nothing. A still ([`LevelMoment::still`])
/// steps nothing that is not a function of its time.
pub fn advance_level(scene: &LevelScene, camera: &FreeCamera, size: [u32; 2], moment: LevelMoment) {
    let eye = [camera.position.x, camera.position.y, camera.position.z];
    let mut feeds = Vec::new();
    if let Some(halo3) = &scene.halo3 {
        halo3.state.set_frame_time(moment.time);
        if moment.dt > 0.0 {
            halo3.frame.update_at(&halo3.state, &camera.view(size), moment.dt);
        }
        if let Some(effects) = &halo3.frame.effects {
            feeds.extend(effects.feeds.iter());
        }
    }
    if let Some(halo4) = &scene.halo4
        && let Some(effects) = &halo4.effects
    {
        feeds.extend(effects.layer.feeds.iter());
    }
    if let Some(halo2) = &scene.halo2 {
        feeds.extend(halo2.effect_feeds.iter());
    }
    if let Some(reach) = &scene.reach {
        feeds.extend(reach.effect_feeds.iter());
    }
    let particles = STILL_TIME + moment.time;
    for feed in feeds {
        feed.advance_to(particles, eye);
    }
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
    let activity = scene.walk.activity(&level.portals);
    let region = visibility_build_region(&level.portals, &rules, &walk_projection(camera, size), start, &activity);
    let region_view = region_view(&region, scene, scene.walk.objects(level, &scene.scene));
    VisibleLevel {
        visible: cull(&scene.scene, &view, Some(&region_view)),
        clusters: region.clusters.iter().map(|c| c.cluster).collect(),
        start: Some(start),
        overflowed: region.overflowed,
    }
}

/// The walk's region as B-2's `cull` reads it: each reached cluster with
/// the volumes it is seen through (outward planes,
/// `visibility_volume_test_sphere`'s), the placed instances its buckets
/// list, and the object instances its partition holds.
pub fn region_view(region: &VisibilityRegion, scene: &LevelScene, objects: &ObjectPartition) -> VisibilityRegionView {
    VisibilityRegionView {
        clusters: region
            .clusters
            .iter()
            .map(|reached| {
                let key = (reached.cluster.bsp, reached.cluster.cluster);
                let mut instances = scene.bucket_instances.get(&key).cloned().unwrap_or_default();
                if let Some(listed) = objects.clusters.get(&key) {
                    instances.extend_from_slice(listed);
                }
                RegionCluster {
                    cluster: key,
                    volumes: region
                        .cluster_volumes(reached)
                        .iter()
                        .map(|volume| ClusterVolume { planes: volume.planes.iter().map(|p| [p.i, p.j, p.k, p.d]).collect() })
                        .collect(),
                    instances,
                    // The scene's own object list is unused: objects are
                    // drawn as instances tagged `OBJECT` (above).
                    objects: Vec::new(),
                }
            })
            .collect(),
    }
}

/// The most clusters one object joins (`MAXIMUM_CLUSTERS_PER_DATUM`, Ares
/// `cluster_partitions.cpp:42`).
pub const MAXIMUM_CLUSTERS_PER_OBJECT: usize = 256;

/// How far an object's centre is raised when it lies in no cluster
/// (`k_soft_surface_maximum_sink`, Ares `objects.cpp:636`; the retry in
/// `object_reconnect_to_map`).
pub const SOFT_SURFACE_MAXIMUM_SINK: f32 = 0.2;

/// What the portal walk keeps per level beside the scene.
#[derive(Debug, Default)]
pub struct LevelWalk {
    /// The doors' state at rest, read at load (`level_doors`); `None`: every
    /// portal open (Halo 2's `no-way` ones closed).
    pub doors: Option<LevelDoors>,
    /// The object partition, built at the first walk (the scene's objects
    /// do not move in the still view).
    objects: OnceLock<ObjectPartition>,
}

impl LevelWalk {
    /// A walk with the level's door state.
    pub fn with_doors(doors: LevelDoors) -> Self {
        LevelWalk { doors: Some(doors), objects: OnceLock::new() }
    }

    /// A walk with its object partition already built.
    pub fn with_objects(doors: Option<LevelDoors>, objects: ObjectPartition) -> Self {
        LevelWalk { doors, objects: OnceLock::from(objects) }
    }

    /// The portals the walk may cross.
    pub fn activity<'a>(&'a self, g: &PortalGraph) -> Cow<'a, PortalActivity> {
        match &self.doors {
            Some(doors) => Cow::Borrowed(&doors.activity),
            None => Cow::Owned(PortalActivity::all_open(g)),
        }
    }

    /// The object partition of `scene` in `level`, built once.
    pub fn objects(&self, level: &Level, scene: &Scene) -> &ObjectPartition {
        self.objects.get_or_init(|| level_object_partition(level, scene))
    }

    /// An object instance's location cluster, once the partition is built.
    pub fn object_location(&self, instance: u32) -> Option<ClusterReference> {
        self.objects.get()?.location.get(&instance).copied()
    }
}

/// Which clusters list each object's instances.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectPartition {
    /// Per cluster, the object instances it lists (scene instance indices,
    /// in scene order).
    pub clusters: HashMap<(BspIndex, u16), Vec<u32>>,
    /// Each placed object instance's location cluster.
    pub location: HashMap<u32, ClusterReference>,
    /// Objects partitioned (instances sharing an object pick id are one).
    pub objects: usize,
    /// Objects whose centre is in no cluster: listed nowhere.
    pub outside: usize,
    /// Objects that reached more than [`MAXIMUM_CLUSTERS_PER_OBJECT`]
    /// clusters (the engine's "touched too many clusters").
    pub overflowed: usize,
}

/// A sphere holding both.
fn merge_spheres(a: BoundingSphere, b: BoundingSphere) -> BoundingSphere {
    let d: [f32; 3] = std::array::from_fn(|k| b.center[k] - a.center[k]);
    let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if distance + b.radius <= a.radius {
        return a;
    }
    if distance + a.radius <= b.radius {
        return b;
    }
    let radius = (distance + a.radius + b.radius) * 0.5;
    let t = (radius - a.radius) / distance.max(f32::MIN_POSITIVE);
    BoundingSphere { center: std::array::from_fn(|k| a.center[k] + d[k] * t), radius }
}

/// [`partition_objects`] over the level's leaves and portals.
pub fn level_object_partition(level: &Level, scene: &Scene) -> ObjectPartition {
    partition_objects(
        scene,
        &|p| level.collision.cluster_at(level.active, engine_point(p)),
        &|start, centre, radius, max| structure_clusters_in_sphere(&level.portals, start, engine_point(centre), radius, max),
    )
}

/// The object partition of `scene`: every instance tagged `OBJECT` with no
/// cluster of its own (not the rig's, not the sky's), grouped by its object
/// pick id (an instance without one stands alone). A group's sphere holds
/// its instances' spheres; `locate` gives the cluster holding a point
/// (retried [`SOFT_SURFACE_MAXIMUM_SINK`] higher), and `reach(start,
/// centre, radius, max)` the clusters the sphere reaches from there.
pub fn partition_objects(
    scene: &Scene,
    locate: &dyn Fn([f32; 3]) -> Option<ClusterReference>,
    reach: &dyn Fn(ClusterReference, [f32; 3], f32, usize) -> Vec<ClusterReference>,
) -> ObjectPartition {
    let mut groups: Vec<(BoundingSphere, Vec<u32>)> = Vec::new();
    let mut by_object: HashMap<u32, usize> = HashMap::new();
    for (index, instance) in scene.instances.iter().enumerate() {
        if !instance.tags.intersects(DrawableTags::OBJECT)
            || instance.tags.intersects(DrawableTags::RIG.union(DrawableTags::SKY))
            || instance.cluster.is_some()
        {
            continue;
        }
        let Some(sphere) = instance_sphere(scene, index as u32) else { continue };
        let group = match instance.pick.decode() {
            PickedKind::Object(object) => by_object.get(&object).copied(),
            _ => None,
        };
        match group {
            Some(g) => {
                groups[g].0 = merge_spheres(groups[g].0, sphere);
                groups[g].1.push(index as u32);
            }
            None => {
                if let PickedKind::Object(object) = instance.pick.decode() {
                    by_object.insert(object, groups.len());
                }
                groups.push((sphere, vec![index as u32]));
            }
        }
    }
    let mut out = ObjectPartition { objects: groups.len(), ..ObjectPartition::default() };
    for (sphere, instances) in groups {
        let [x, y, z] = sphere.center;
        let Some(start) = locate(sphere.center).or_else(|| locate([x, y, z + SOFT_SURFACE_MAXIMUM_SINK])) else {
            out.outside += 1;
            continue;
        };
        let mut clusters = reach(start, sphere.center, sphere.radius, MAXIMUM_CLUSTERS_PER_OBJECT + 1);
        if clusters.len() > MAXIMUM_CLUSTERS_PER_OBJECT {
            out.overflowed += 1;
            clusters.truncate(MAXIMUM_CLUSTERS_PER_OBJECT);
        }
        for &i in &instances {
            out.location.insert(i, start);
        }
        for c in clusters {
            out.clusters.entry((c.bsp, c.cluster)).or_default().extend_from_slice(&instances);
        }
    }
    for list in out.clusters.values_mut() {
        list.sort_unstable();
    }
    out
}

/// `p` as the engine's point.
pub fn engine_point(p: [f32; 3]) -> RealPoint3d {
    RealPoint3d { x: p[0], y: p[1], z: p[2] }
}


/// A level shot through the app's own path (`visible_level`, the scene's
/// game frame, the executor), for looking at by eye: with
/// `BABOON_LEVEL_SHOT=<game id>:<scenario path>` (for example
/// `Halo3:levels\multi\riverworld\riverworld`), the camera from
/// `BABOON_LEVEL_CAMERA=x,y,z,yaw,pitch` (else the level's starting camera),
/// at the moment `BABOON_LEVEL_TIME` (seconds on the level's clock, a still:
/// 0 when unset), written upright to `BABOON_LEVEL_OUT` (a PNG path). Skips
/// without them. `BABOON_LEVEL_LAYERS_OFF=<comma list>` hides layers as the
/// panel's Layers menu does (`host::layers::Layer::key` names: `sky`,
/// `structure`, `objects`, `fog`, `post`…; `+visr` shows ODST's VISR).
/// `BABOON_LEVEL_SELECT=<subjects>` (`scenery:0`, `scenery[12]`, `pick:<n>`)
/// draws the editor's selection boxes over the shot, and
/// `BABOON_LEVEL_OVERLAYS=placements,opaque` every placement's box / no
/// see-through pass (P1-C).
#[cfg(all(test, target_os = "macos"))]
mod level_shot {
    use super::*;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::gpu::SceneTargets;
    use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use crate::app::model_preview::next::stages::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [1280, 720];

    #[test]
    fn level_shot() {
        let (Ok(wanted), Ok(out)) = (std::env::var("BABOON_LEVEL_SHOT"), std::env::var("BABOON_LEVEL_OUT")) else {
            eprintln!("skip: BABOON_LEVEL_SHOT / BABOON_LEVEL_OUT not set");
            return;
        };
        let (game, scenario) = wanted.split_once(':').expect("<game id>:<scenario path>");
        let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id such as Halo3");
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("level_shot") else { return };
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("the level loads");
        let mut camera = loaded.start_camera();
        if let Ok(spec) = std::env::var("BABOON_LEVEL_CAMERA") {
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
            camera.position.x = v[0];
            camera.position.y = v[1];
            camera.position.z = v[2];
            camera.yaw = v[3];
            camera.pitch = v[4];
        }
        println!("camera {:?} yaw {} pitch {}", camera.position, camera.yaw, camera.pitch);
        use crate::app::model_preview::next::host::layers::{Layer, LevelLayers, available_layers, layered_frame, visible_level_layered};
        let layers = std::env::var("BABOON_LEVEL_LAYERS_OFF").map_or(LevelLayers::ALL_ON, |list| LevelLayers::parse_off(&list).expect("BABOON_LEVEL_LAYERS_OFF"));
        let available = available_layers(&loaded.scene);
        let hidden: Vec<&str> = Layer::ALL.into_iter().filter(|&l| !layers.shown(l)).map(Layer::key).collect();
        let offered: Vec<&str> = Layer::ALL.into_iter().filter(|&l| available.has(l)).map(Layer::key).collect();
        println!("layers hidden {hidden:?}, VISR {}; the level offers {offered:?} (VISR {})", layers.visr, available.visr);
        let mut state = CameraClusterState::default();
        let all = std::env::var("BABOON_LEVEL_ALL").is_ok_and(|v| v == "1");
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, all, &mut state, layers);
        let time: f32 = std::env::var("BABOON_LEVEL_TIME").ok().map_or(0.0, |t| t.trim().parse().expect("BABOON_LEVEL_TIME: seconds"));
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(time));
        let timed = scene_at(&loaded.scene.scene, time);
        println!("time {time} s");
        let mut frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        if std::env::var("BABOON_LEVEL_RED_CLEAR").is_ok_and(|v| v == "1") {
            for stage in frame.stages.iter_mut().filter(|s| s.name.ends_with(" clear")) {
                if let Some(clear) = stage.clear.as_mut() {
                    clear.color = Some([1.0, 0.0, 0.0, 1.0]);
                }
            }
        }
        if let Ok(names) = std::env::var("BABOON_LEVEL_DROP") {
            frame.stages.retain(|s| !names.split(',').any(|n| s.name == n));
        }
        for stage in &frame.stages {
            println!("stage {:?} {:?} tags {:?} entry {:?}", stage.name, stage.kind, stage.select.tags, stage.entry.0);
        }
        let sky = visible.visible.instances.iter().filter(|(i, _)| loaded.scene.scene.instances[*i as usize].tags.intersects(crate::app::model_preview::next::scene::DrawableTags::SKY)).count();
        let skies = loaded.scene.scene.instances.iter().filter(|i| i.tags.intersects(crate::app::model_preview::next::scene::DrawableTags::SKY)).count();
        println!("sky instances: {sky} visible of {skies}");
        if let Some(halo3) = &loaded.scene.halo3 {
            println!("halo3 frame skies {:?}, view sky {:?}, scenario skies {}", halo3.frame.skies, halo3.state.view().sky, loaded.level.scenario.skies.len());
            println!("attached to sky 0: {:?}", loaded.level.portals.clusters_attached_to_sky(0));
            println!("visible clusters: {:?}", visible.clusters);
            for bsp in &loaded.level.bsps {
                let n = bsp.structure.clusters.len() as u16;
                let row: Vec<Option<i16>> = (0..n).map(|c| loaded.level.portals.visible_sky(ClusterReference { bsp: bsp.index, cluster: c })).collect();
                println!("bsp {:?} visible_sky per cluster: {:?}", bsp.index, row);
            }
            println!("zone set pvs present: {}", loaded.level.portals.zone_set_pvs.is_some());
            for (i, inst) in loaded.scene.scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(crate::app::model_preview::next::scene::DrawableTags::SKY)) {
                println!("  sky instance {i}: tags {:?}, visible {}", inst.tags, visible.visible.instances.iter().any(|(v, _)| *v as usize == i));
            }
        }
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let mut stats = Default::default();
        for _ in 0..60 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot") });
            stats = run_frame(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        println!("{} draws, {} waiting, {} failed, {} without pass, {} missing textures, errors {:?}", stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.missing_textures, stats.errors);
        // What each missing texture is (the stand-in took its place): the
        // textures the cache could not make, with why.
        let mut failed: Vec<String> = caches.textures.failed.iter().map(|(key, why)| format!("{} #{}: {why}", key.tag, key.image)).collect();
        failed.sort();
        for line in &failed {
            println!("texture failed: {line}");
        }
        // P2-C: `BABOON_LEVEL_COLOUR=<colouring>` draws the level in a
        // structure colouring: `cluster`, `palette:<key>` (`fog`, `weather`,
        // `acoustics`, … `ClusterPaletteKind::key`) or `pvs` (from
        // `BABOON_LEVEL_PVS_FROM=<bsp>:<cluster>`, else the camera's
        // cluster). It redraws the frame, so it stands before the overlay
        // blocks; the
        // structure overlays themselves are kinds (`portals`, `pvs`, …) and
        // draw through P2-A's block.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_COLOUR") {
            use crate::app::model_preview::next::level::provider::SourceProvider;
            use crate::app::model_preview::next::overlay::structure::{ClusterPaletteTable, cluster_at, colouring_for, pvs_set};
            let colour = match spec.trim() {
                "cluster" => DebugColour::Cluster,
                "pvs" => DebugColour::Pvs,
                other => DebugColour::Palette(
                    other
                        .strip_prefix("palette:")
                        .and_then(ClusterPaletteKind::from_key)
                        .unwrap_or_else(|| panic!("BABOON_LEVEL_COLOUR: cluster, pvs or palette:<{}>", ClusterPaletteKind::ALL.map(|k| k.key()).join("|"))),
                ),
            };
            let mut provider = SourceProvider::loose(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
            let table = ClusterPaletteTable::read(&loaded.level, Some(&mut provider as &mut dyn blam_sim::tag_files::TagProvider));
            for note in &table.notes {
                println!("palette table: {note}");
            }
            let pvs_from = std::env::var("BABOON_LEVEL_PVS_FROM")
                .ok()
                .map(|s| {
                    let (b, c) = s.split_once(':').expect("BABOON_LEVEL_PVS_FROM=<bsp>:<cluster>");
                    ClusterReference { bsp: b.trim().parse().expect("a BSP index"), cluster: c.trim().parse().expect("a cluster index") }
                })
                .or_else(|| cluster_at(&loaded.level, [camera.position.x, camera.position.y, camera.position.z]));
            match colour {
                DebugColour::Palette(kind) => {
                    let counts = table.counts(kind);
                    println!("colour by {}: entries {:?}, {} unpainted", kind.label(), counts.entries, counts.unpainted);
                }
                DebugColour::Pvs => println!("colour by PVS from {pvs_from:?}: {:?} clusters", pvs_from.and_then(|c| pvs_set(&loaded.level, c)).map(|s| s.len())),
                _ => {}
            }
            let recoloured = colouring_for(&loaded.level, &timed, colour, &table, pvs_from);
            if colour.remaps_clusters() && recoloured.is_none() {
                println!("colour {spec}: nothing to remap (no PVS cluster): drawn as cluster colour");
            }
            let scene = recoloured.as_ref().unwrap_or(&timed);
            let frame = layered_frame(&loaded.scene, colour, layers);
            for _ in 0..60 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-C colouring") });
                stats = run_frame(gpu, &frame, scene, &visible.visible, &mut caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                caches.end_frame();
                if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            println!("colouring {spec}: {} draws, {} waiting", stats.draws, stats.draws_waiting);
        }
        // The editor's overlay (P1-C): `BABOON_LEVEL_SELECT=<subject list>`
        // (`SubjectRef::label` / `parse` forms, comma separated: `scenery:0`,
        // `scenery[12]`, `biped@1[0]`; `pick:<n>` names the object of
        // `PickId::object(n)`) boxes the selection; `BABOON_LEVEL_OVERLAYS=
        // <keys>`: `placements` boxes every created placement, `opaque`
        // turns the see-through pass off.
        let select = std::env::var("BABOON_LEVEL_SELECT").ok();
        let overlays = std::env::var("BABOON_LEVEL_OVERLAYS").unwrap_or_default();
        let keys: Vec<&str> = overlays.split(',').map(str::trim).filter(|k| !k.is_empty()).collect();
        for key in &keys {
            // P1-C's words, every overlay kind's key, `all`, and the words
            // other P2 blocks read (`overlay::EXTRA_SHOT_KEYS`), P2-A.
            let known = ["placements", "opaque", "all"].contains(key)
                || crate::app::model_preview::next::overlay::kind(key).is_some()
                || crate::app::model_preview::next::overlay::EXTRA_SHOT_KEYS.contains(key);
            assert!(known, "BABOON_LEVEL_OVERLAYS: unknown key {key:?} (placements, opaque, all, an overlay kind's key, or {:?})", crate::app::model_preview::next::overlay::EXTRA_SHOT_KEYS);
        }
        // P2-D: the lighting and sound kinds (`light_volumes`, `light_gels`,
        // `light_spheres`, `light_projection`, `cubemaps`,
        // `cubemap_reference_points`, `airprobes`, `sh_lighting_points`,
        // `sound_scenery`, `sound_radii`, `acoustic_spaces`,
        // `acoustic_sectors`, `acoustic_transitions`, `atmosphere_dumplings`,
        // `weather_dumplings`) draw from tag reads the app makes in the
        // background: read them here, on this thread, before any block
        // builds the kinds (kept per level id, so `overlay::build` finds
        // them).
        {
            use crate::app::model_preview::next::overlay::{OverlayKind, lights, sound};
            let wants = |kinds: &[OverlayKind]| keys.contains(&"all") || kinds.iter().any(|kind| keys.contains(&kind.key.0));
            let (want_lights, want_sound) = (wants(lights::KINDS), wants(sound::KINDS));
            if want_lights || want_sound {
                let request = LevelRequest {
                    tags_root: crate::core::test_kits::kit_tags(game),
                    game,
                    definitions_root: crate::core::bundled::locate_definitions_root(),
                    scenario: scenario.to_owned(),
                    document: None,
                    selection: None,
                };
                if want_lights {
                    let data = lights::read_now(&loaded, &request);
                    println!("P2-D lighting: {} lights, {} probes, {} skies, warnings {:?}", data.lights.len(), data.probes.len(), data.skies.len(), data.warnings);
                }
                if want_sound {
                    let data = sound::read_now(&loaded, &request);
                    println!("P2-D sound: {} sound scenery, {} acoustic volumes, {} transitions, {} warnings", data.scenery.len(), data.volumes.len(), data.transitions.len(), data.warnings.len());
                }
            }
        }
        if select.is_some() || !keys.is_empty() {
            use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
            use crate::app::model_preview::next::editor::selection::{Selection, project_to_screen};
            use crate::app::model_preview::next::editor::selection_overlay;
            use crate::app::model_preview::next::editor::subjects::SubjectRef;
            use crate::app::model_preview::next::scene::PickId;
            use crate::app::model_preview::next::stages::overlay::OverlayRenderer;
            let index = PlacementIndex::build(&loaded.level, &loaded.scene);
            println!("placement index: {} created placements", index.len());
            let mut selection = Selection::new();
            for spec in select.as_deref().unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let subject = match spec.strip_prefix("pick:") {
                    Some(n) => index.subject_of_pick(PickId::object(n.trim().parse().expect("pick:<object index>"))).unwrap_or_else(|| panic!("{spec}: names no placement")),
                    None => SubjectRef::parse(spec).unwrap_or_else(|e| panic!("BABOON_LEVEL_SELECT: {e}")),
                };
                let world = index.world_box(&loaded.scene.scene, &subject);
                let placement = index.placement_of(&subject).and_then(|p| loaded.level.scenario.placements.get(p as usize));
                let corner = world.and_then(|b| project_to_screen(&view, b.max));
                println!(
                    "selected {}: definition {:?}, position {:?}, box {world:?}, box max corner on screen (y down) {corner:?}, {} instances",
                    subject.label(),
                    placement.and_then(|p| p.definition.as_ref()).map(|d| d.path.as_str()),
                    index.position_of(&subject),
                    index.instances_of(&subject).len()
                );
                assert!(world.is_some(), "{spec}: not a created placement of this level");
                selection.add(subject);
            }
            let mut input = selection_overlay(&index, &loaded.scene.scene, &selection, None, &[], keys.contains(&"placements"));
            input.see_through = !keys.contains(&"opaque");
            println!("overlay: {} lines", input.lines.len());
            let renderer = OverlayRenderer::new(gpu, targets.depth.format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot overlay") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &input);
            gpu.queue.submit([encoder.finish()]);
        }
        // P2-E's overlays that need more than P2-A's block gives a kind
        // (which builds every named key, P2-E's `bounding_spheres`,
        // `marker_handles`, `object_names` and `only_selected` included):
        // `collision_models` and `physics_models` read the debug models now;
        // `grid` stands at `BABOON_LEVEL_GRID=x,y,z[,spacing]` (else where
        // the view's centre ray hits the level); `ruler` measures
        // `BABOON_LEVEL_RULER=ax,ay,az,bx,by,bz` and prints the length.
        // `all` takes the first three, and the ruler when its points are set;
        // `opaque` turns the see-through pass off here too.
        const P2E_KEYS: [&str; 4] = ["collision_models", "physics_models", "grid", "ruler"];
        let all = keys.contains(&"all");
        let p2e = |key: &str| keys.contains(&key) || (all && (key != "ruler" || std::env::var("BABOON_LEVEL_RULER").is_ok()));
        if P2E_KEYS.into_iter().any(p2e) {
            use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
            use crate::app::model_preview::next::editor::selection::Selection;
            use crate::app::model_preview::next::editor::subjects::SubjectRef;
            use crate::app::model_preview::next::overlay::{OverlayOut, grid, objects, ruler};
            use crate::app::model_preview::next::stages::overlay::{OverlayInput, OverlayRenderer};
            let numbers = |var: &str| -> Option<Vec<f32>> { std::env::var(var).ok().map(|s| s.split(',').map(|n| n.trim().parse().unwrap_or_else(|_| panic!("{var}: numbers"))).collect()) };
            let mut out = OverlayOut::default();
            let parts: Vec<objects::ModelPart> = [("collision_models", objects::ModelPart::Collision), ("physics_models", objects::ModelPart::Physics)]
                .into_iter()
                .filter(|(key, _)| p2e(key))
                .map(|(_, part)| part)
                .collect();
            if !parts.is_empty() {
                let roots = objects::KitRoots { tags_root: crate::core::test_kits::kit_tags(game), definitions_root: crate::core::bundled::locate_definitions_root(), game };
                let models = objects::read_debug_models(&roots, &objects::distinct_definitions(&loaded.level.scenario.placements));
                println!("debug models: {} definitions read, {} notes", models.len(), models.notes.len());
                for note in &models.notes {
                    println!("  {note}");
                }
                let index = PlacementIndex::build(&loaded.level, &loaded.scene);
                let selection = Selection::new();
                let hides = |_: &SubjectRef| false;
                let scope = objects::ObjectScope { game, placements: &loaded.level.scenario.placements, index: &index, selection: &selection, only_selected: false, hides: &hides };
                for part in parts {
                    let before = out.lines.len();
                    objects::model_lines(&mut out.lines, &scope, &models, part);
                    println!("{part:?} models: {} lines over {} created placements", out.lines.len() - before, index.len());
                }
            }
            if p2e("grid") {
                let given = numbers("BABOON_LEVEL_GRID");
                let at = match &given {
                    Some(v) => Some([v[0], v[1], v[2]]),
                    None => {
                        let (origin, direction) = camera_ray(&camera, SIZE, [0.0, 0.0]);
                        crate::app::model_preview::next::level::picking::pick(&loaded.scene, &visible.instance_indices(), origin, direction).map(|hit| hit.point)
                    }
                };
                let spacing = given.as_ref().and_then(|v| v.get(3).copied()).unwrap_or(grid::DEFAULT_SPACING);
                match at {
                    Some(at) => {
                        let lines = grid::grid_lines(at, spacing);
                        println!("grid at {at:?}, spacing {spacing}: {} lines", lines.len());
                        out.lines.extend(&lines);
                    }
                    None => println!("grid: the centre ray hit nothing (set BABOON_LEVEL_GRID)"),
                }
            }
            if p2e("ruler") {
                let v = numbers("BABOON_LEVEL_RULER").expect("BABOON_LEVEL_RULER=ax,ay,az,bx,by,bz");
                let mut state = ruler::RulerState::default();
                state.click(loaded.id, Some([v[0], v[1], v[2]]));
                state.click(loaded.id, Some([v[3], v[4], v[5]]));
                ruler::draw_ruler(&mut out, &state, loaded.id, None);
                println!("ruler length {} (label {:?})", state.length(loaded.id).map_or("–".to_owned(), ruler::length_text), out.labels.last().map(|l| l.text.as_str()));
            }
            let input = OverlayInput { lines: out.lines, see_through: !keys.contains(&"opaque") };
            let renderer = OverlayRenderer::new(gpu, targets.depth.format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-E overlay") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &input);
            gpu.queue.submit([encoder.finish()]);
        }
        // P2-A: the overlay kinds (`next::overlay`) named in
        // `BABOON_LEVEL_OVERLAYS` (`player_starts`, `trigger_volumes`,
        // `comments`… any kind's key; `all` = every kind the game has),
        // built through `overlay::build` with every other kind off, drawn
        // through the overlay pass; per-kind line / label / marker counts and
        // the labels the view would place are printed (labels are egui text,
        // not in the PNG). `opaque` turns the see-through pass off.
        {
            use crate::app::model_preview::next::editor::placement_index::PlacementIndex;
            use crate::app::model_preview::next::editor::selection::Selection;
            use crate::app::model_preview::next::overlay::{self, OverlayCx, OverlayKey, OverlayState};
            use crate::app::model_preview::next::stages::overlay::{OverlayInput, OverlayRenderer};
            let named: Vec<OverlayKey> = if keys.contains(&"all") {
                overlay::kinds_for(loaded.level.scenario.game).map(|kind| kind.key).collect()
            } else {
                keys.iter().filter_map(|key| overlay::kind(key)).map(|kind| kind.key).collect()
            };
            if !named.is_empty() {
                let index = PlacementIndex::build(&loaded.level, &loaded.scene);
                let ctx = eframe::egui::Context::default();
                let selection = Selection::new();
                let hidden = std::collections::BTreeSet::new();
                let mut state = OverlayState::only(&named);
                state.see_through = !keys.contains(&"opaque");
                println!("subject table: {}", loaded.subjects.as_ref().map_or("not read".to_owned(), |t| format!("{} rows, {} unresolved", t.blocks.len(), t.unresolved.len())));
                // The scenario as a document (P2-B: patrol points, cues,
                // performances, set names and CE labels read it).
                let document = {
                    use blam_sim::tag_files::TagProvider as _;
                    crate::app::model_preview::next::level::provider::SourceProvider::loose(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root())
                        .read_tag("scenario", scenario)
                        .ok()
                };
                let cx = OverlayCx {
                    ctx: &ctx,
                    tab_key: "level_shot",
                    game: loaded.level.scenario.game,
                    loaded: &loaded,
                    document: document.as_ref(),
                    index: &index,
                    selection: &selection,
                    hover: None,
                    hidden_nodes: &hidden,
                    state: &state,
                    view: &view,
                    pointer: None,
                };
                for key in &named {
                    let one = overlay::build_where(&cx, |kind| kind.key == *key);
                    println!("overlay {}: {} lines, {} labels, {} markers", key.0, one.lines.len(), one.labels.len(), one.markers.len());
                }
                let out = overlay::build(&cx);
                let placed = overlay::labels::place_labels(&view, &out.labels);
                println!("overlay labels: {} of {} placed in the view", placed.len(), out.labels.len());
                for label in placed.iter().take(12) {
                    println!("  label {:?} at pixel {:?} ({:.1} wu)", label.label.text, label.pixel, label.distance);
                }
                let input = OverlayInput { lines: out.lines, see_through: state.see_through };
                let renderer = OverlayRenderer::new(gpu, targets.depth.format);
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-A overlay") });
                renderer.draw(gpu, &mut encoder, &targets, &view, &input);
                gpu.queue.submit([encoder.finish()]);
            }
        }
        let pixels = read_back_rgba8(gpu, &targets.ldr);
        let row = SIZE[0] as usize * 4;
        let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
        image::RgbaImage::from_raw(SIZE[0], SIZE[1], upright).expect("a whole picture").save(&out).expect("the PNG saves");
        println!("wrote {out}");
    }
}

/// The live view's time reaches the level's picture (the user's case:
/// riverworld's water held still in the app): drawn through the app's path
/// (`visible_level`, `advance_level`, `scene_at`, the executor), the water
/// moves between two moments where the same frames without the water do
/// not, and one moment drawn twice is the same picture.
#[cfg(test)]
mod level_time {
    use super::*;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::gpu::SceneTargets;
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::app::model_preview::next::stages::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";

    /// `loaded` from `camera` at the still `time`, the visible instances
    /// `keep` keeps, drawn until every pipeline is built.
    fn shoot_at(loaded: &LoadedLevel, gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches, camera: &FreeCamera, time: f32, keep: &dyn Fn(u32) -> bool) -> Vec<u8> {
        let mut walk = CameraClusterState::default();
        let mut visible = visible_level(&loaded.level, &loaded.scene, camera, SIZE, true, &mut walk);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(time));
        let scene = scene_at(&loaded.scene.scene, time);
        let frame = loaded.scene.frame(DebugColour::Game);
        visible.visible.instances.retain(|(i, _)| keep(*i));
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last
    }

    fn pixels(a: &[u8]) -> Vec<[u8; 4]> {
        a.as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn riverworld_water_moves_with_the_level_clock() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("riverworld_water_moves_with_the_level_clock") else { return };
        let request = LevelRequest {
            tags_root: tags,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let scene = &loaded.scene.scene;
        let water: Vec<u32> = (0..scene.instances.len() as u32).filter(|&i| scene.instances[i as usize].tags.intersects(DrawableTags::WATER)).collect();
        println!("riverworld: {} water instances of {}", water.len(), scene.instances.len());
        assert!(!water.is_empty(), "riverworld has water");
        assert!(level_animates(&loaded.scene, DebugColour::Game) && !level_animates(&loaded.scene, DebugColour::Cluster));
        // Cameras over the first water instances: their transform's place
        // and their bounds' centre, 6 units back along −x and 1.5 up.
        let camera_at = |at: [f32; 3]| FreeCamera { position: engine_point([at[0] - 6.0, at[1], at[2] + 1.5]), yaw: 0.0, pitch: -0.24, fov_y: 1.2, speed: 1.0 };
        let mut cameras = Vec::new();
        for &i in water.iter().take(3) {
            let instance = &scene.instances[i as usize];
            let t = instance.transform;
            cameras.push(camera_at([t[9], t[10], t[11]]));
            cameras.push(camera_at(scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform).center()));
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let (early, late) = (0.0, 2.5);
        let mut best = 0;
        for camera in &cameras {
            let all = |_: u32| true;
            let dry = |i: u32| !water.contains(&i);
            // In time order, so the particles only run forward.
            let a = pixels(&shoot_at(&loaded, gpu, &mut caches, camera, early, &all));
            let a_dry = pixels(&shoot_at(&loaded, gpu, &mut caches, camera, early, &dry));
            let b = pixels(&shoot_at(&loaded, gpu, &mut caches, camera, late, &all));
            let again = pixels(&shoot_at(&loaded, gpu, &mut caches, camera, late, &all));
            let b_dry = pixels(&shoot_at(&loaded, gpu, &mut caches, camera, late, &dry));
            let moved = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            let dry_moved = a_dry.iter().zip(&b_dry).filter(|(x, y)| x != y).count();
            // Pixels the water moves: they change over time with the water
            // and hold without it.
            let water_moved = (0..a.len()).filter(|&k| a[k] != b[k] && a_dry[k] == b_dry[k]).count();
            let control = b.iter().zip(&again).filter(|(x, y)| x != y).count();
            println!("  camera {:?}: {moved} px move from {early} s to {late} s, {dry_moved} without the water, {water_moved} by the water; the same moment twice {control} px", camera.position);
            assert!(control <= 4, "one moment drawn twice must agree ({control} px; the level gates allow 4)");
            best = best.max(water_moved);
        }
        assert!(best >= 100, "riverworld's water does not move with the level clock (best {best} px)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clock runs by the host's steps while running, at most
    /// [`LEVEL_CLOCK_MAX_STEP`] at once, and holds when paused, on its first
    /// tick and when the host's time goes back.
    #[test]
    fn the_level_clock_steps_by_the_host_and_holds_when_paused() {
        let mut clock = LevelClock::default();
        assert_eq!(clock.tick(10.0, true), LevelMoment { time: 0.0, dt: 0.0 }, "the first tick starts the clock");
        let m = clock.tick(10.1, true);
        assert!((m.dt - 0.1).abs() < 1e-6 && (m.time - 0.1).abs() < 1e-6, "{m:?}");
        let held = clock.tick(11.0, false);
        assert_eq!(held.dt, 0.0, "paused: no step");
        assert!((held.time - 0.1).abs() < 1e-6);
        // Resumed: the step is from the paused tick, not the last running one.
        let resumed = clock.tick(11.05, true);
        assert!((resumed.dt - 0.05).abs() < 1e-5, "{resumed:?}");
        let long = clock.tick(100.0, true);
        assert_eq!(long.dt, LEVEL_CLOCK_MAX_STEP, "a long pause steps at most the cap");
        assert_eq!(clock.tick(50.0, true).dt, 0.0, "time going back steps nothing");
        assert_eq!(LevelMoment::still(3.0), LevelMoment { time: 3.0, dt: 0.0 });
    }

    /// The scene at a time shares the level's meshes and materials and sets
    /// only the view's time; the level's own is untouched.
    #[test]
    fn a_scene_at_a_time_differs_only_in_its_time() {
        use crate::app::model_preview::next::scene::PickId;
        let scene = Scene {
            meshes: vec![unit_mesh()],
            instances: vec![placed([1.0, 2.0, 3.0], DrawableTags::STRUCTURE, PickId::NONE, Some((0, 1)))],
            ..Scene::default()
        };
        let later = scene_at(&scene, 4.5);
        assert_eq!(later.constants.view.time, 4.5);
        assert_eq!(scene.constants.view.time, 0.0, "the level's own scene keeps its moment");
        assert_eq!(later.constants.view.exposure, scene.constants.view.exposure);
        assert!(Arc::ptr_eq(&later.meshes[0].desc.vertices, &scene.meshes[0].desc.vertices), "the meshes are shared (the caches key them by address)");
        assert_eq!(later.instances.len(), 1);
        assert_eq!(later.instances[0].transform, scene.instances[0].transform);
        // Control: two times give two view times.
        assert_ne!(scene_at(&scene, 1.0).constants.view.time, scene_at(&scene, 2.0).constants.view.time);
    }

    /// A level with no game frame, and every debug colouring, is still.
    #[test]
    fn debug_colourings_and_frameless_levels_do_not_animate() {
        let scene = door_scene(Scene::default());
        for colour in DebugColour::ALL {
            assert!(!level_animates(&scene, colour), "{colour:?}");
        }
    }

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

    /// A unit box mesh (sphere radius √3).
    fn unit_mesh() -> crate::app::model_preview::next::scene::MeshEntry {
        use crate::app::model_preview::next::scene::{Aabb, MeshDesc, MeshEntry, VertexLayout};
        MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: std::sync::Arc::from(vec![0u8; 32]),
                indices: std::sync::Arc::from(vec![0u32; 3]),
                parts: Vec::new(),
                streams: Vec::new(),
                bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] },
            },
        }
    }

    fn placed(at: [f32; 3], tags: DrawableTags, pick: crate::app::model_preview::next::scene::PickId, cluster: Option<(u8, u16)>) -> crate::app::model_preview::next::scene::Instance {
        use crate::app::model_preview::next::scene::{FadeRange, Instance, InstanceLighting, MeshId};
        Instance {
            mesh: MeshId(0),
            transform: crate::app::model_preview::next::scene::bounds::translation(at),
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster,
            tags,
            pick,
        }
    }

    /// Cluster `floor(x)` of BSP 0 within |y| < 10 and z ≥ 0.
    fn strip_locate(p: [f32; 3]) -> Option<ClusterReference> {
        (p[1].abs() < 10.0 && p[2] >= 0.0 && p[0] >= 0.0).then(|| ClusterReference { bsp: 0, cluster: p[0].floor() as u16 })
    }

    /// The clusters `floor(c − r) ..= floor(c + r)` along x.
    fn strip_reach(_start: ClusterReference, c: [f32; 3], r: f32, max: usize) -> Vec<ClusterReference> {
        let (lo, hi) = ((c[0] - r).floor().max(0.0) as u16, (c[0] + r).floor() as u16);
        (lo..=hi).map(|cluster| ClusterReference { bsp: 0, cluster }).take(max).collect()
    }

    fn listed(p: &ObjectPartition, cluster: u16) -> Vec<u32> {
        p.clusters.get(&(0, cluster)).cloned().unwrap_or_default()
    }

    /// An object's instances share one sphere and its clusters; a lone
    /// object instance stands alone; one outside the map is listed nowhere;
    /// one a little under the floor is found by the sink retry; the rig's,
    /// the sky's and clustered instances are not objects.
    #[test]
    fn objects_join_every_cluster_their_sphere_reaches() {
        use crate::app::model_preview::next::scene::PickId;
        let object = DrawableTags::OBJECT;
        let build = |second: PickId| Scene {
            meshes: vec![unit_mesh()],
            instances: vec![
                placed([2.5, 0.0, 0.0], object, PickId::object(1), None),   // 0: object 1
                placed([6.5, 0.0, 0.0], object, second, None),              // 1: object 1
                placed([20.5, 0.0, 0.0], object, PickId::NONE, None),       // 2: alone
                placed([2.5, 50.0, 0.0], object, PickId::object(2), None),  // 3: outside
                placed([30.5, 0.0, -0.1], object, PickId::object(3), None), // 4: under the floor
                placed([2.5, 0.0, 0.0], DrawableTags::SHADOW_CASTER, PickId::object(1), None),
                placed([2.5, 0.0, 0.0], object, PickId::object(4), Some((0, 2))),
                placed([2.5, 0.0, 0.0], object.union(DrawableTags::SKY), PickId::object(5), None),
            ],
            ..Scene::default()
        };
        let p = partition_objects(&build(PickId::object(1)), &strip_locate, &strip_reach);
        assert_eq!((p.objects, p.outside, p.overflowed), (4, 1, 0));
        // Object 1's sphere holds both boxes: centre 4.5, radius 2 + √3.
        for cluster in 0..=8 {
            assert_eq!(listed(&p, cluster), vec![0, 1], "cluster {cluster}");
        }
        assert!(listed(&p, 9).is_empty());
        assert_eq!(p.location.get(&0), Some(&ClusterReference { bsp: 0, cluster: 4 }));
        assert_eq!(listed(&p, 20), vec![2]);
        assert!(listed(&p, 17).is_empty() && listed(&p, 23).is_empty());
        assert!(strip_locate([30.5, 0.0, -0.1]).is_none(), "the centre itself is in no cluster");
        assert_eq!(listed(&p, 30), vec![4], "found 0.2 higher");
        assert!(!p.clusters.values().flatten().any(|i| [3, 5, 6, 7].contains(i)));
        // Disagreeing twin: as two objects, the first box no longer reaches
        // cluster 8.
        let q = partition_objects(&build(PickId::object(9)), &strip_locate, &strip_reach);
        assert_eq!(q.objects, 5);
        assert_eq!(listed(&q, 8), vec![1]);
        assert_eq!(listed(&q, 0), vec![0]);
    }

    #[test]
    fn an_object_touching_too_many_clusters_keeps_the_first_256() {
        use crate::app::model_preview::next::scene::PickId;
        let scene = Scene { meshes: vec![unit_mesh()], instances: vec![placed([0.5, 0.0, 0.0], DrawableTags::OBJECT, PickId::object(0), None)], ..Scene::default() };
        let wide = |_: ClusterReference, _: [f32; 3], _: f32, max: usize| -> Vec<ClusterReference> {
            (0..1000u16).map(|cluster| ClusterReference { bsp: 0, cluster }).take(max).collect()
        };
        let p = partition_objects(&scene, &strip_locate, &wide);
        assert_eq!(p.overflowed, 1);
        assert_eq!(p.clusters.len(), MAXIMUM_CLUSTERS_PER_OBJECT);
        let narrow = partition_objects(&scene, &strip_locate, &strip_reach);
        assert_eq!(narrow.overflowed, 0, "control");
    }

    /// A six-cluster tunnel along +x (Halo 3's portal facing: the normal
    /// points into the front, higher cluster), portal 2 a door of device 77.
    fn door_tunnel() -> PortalGraph {
        use blam_sim::scenario::scenario_constants::LevelFamily;
        use blam_sim::visibility::visibility_collection::{BspPortals, ClusterPortals, Portal, PortalFlags};
        use blam_sim::visibility::visibility_portal_activation::DoorPortals;
        let mut b = BspPortals { index: 0, ..BspPortals::default() };
        for _ in 0..6 {
            b.clusters.push(ClusterPortals { attached_sky: None, visible_sky: None, ..ClusterPortals::default() });
        }
        for i in 0..5usize {
            let x0 = i as f32 + 1.0;
            let v = |y: f32, z: f32| RealPoint3d { x: x0, y, z };
            b.portals.push(Portal {
                back: i as u16,
                front: i as u16 + 1,
                plane: blam_tags::math::RealPlane3d { i: 1.0, j: 0.0, k: 0.0, d: x0 },
                vertices: vec![v(-1.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(-1.0, 1.0)],
                flags: PortalFlags { door: i == 2, ..PortalFlags::default() },
                centroid: v(0.0, 0.0),
                radius: 2f32.sqrt(),
            });
            b.clusters[i].portals.push(i as u16);
            b.clusters[i + 1].portals.push(i as u16);
        }
        let mut g = PortalGraph { family: Some(LevelFamily::Halo3), bsps: vec![b], ..PortalGraph::default() };
        g.doors.push(DoorPortals { bsp: 0, portals: vec![2], device_id: Some(77) });
        g
    }

    fn door_scene(scene: Scene) -> LevelScene {
        LevelScene {
            scene,
            meshes: Vec::new(),
            origins: Vec::new(),
            material_base: Vec::new(),
            cluster_counts: vec![(0, 6)],
            bucket_instances: Default::default(),
            halo3: None,
            reach: None,
            halo4: None,
            halo2: None,
            ce: None,
            walk: LevelWalk::default(),
        }
    }

    /// The walk from cluster 0 crosses only the portals the door state
    /// leaves open, and draws an object through its partition: behind a
    /// door at rest closed it is hidden, behind the same door open it is
    /// drawn, and without the partition (the old empty object list) it is
    /// not drawn even with the door open.
    #[test]
    fn a_closed_door_hides_the_object_behind_it() {
        use blam_sim::scenario::scenario_constants::LevelFamily;
        use blam_sim::visibility::visibility_doors_level::{LevelMachine, level_doors_from};
        use crate::app::model_preview::next::scene::PickId;
        let g = door_tunnel();
        let scene = door_scene(Scene {
            meshes: vec![unit_mesh()],
            instances: vec![placed([5.5, 0.0, 0.0], DrawableTags::OBJECT, PickId::object(0), None)],
            ..Scene::default()
        });
        let locate = |p: [f32; 3]| (p[0] >= 0.0 && p[0] < 6.0).then(|| ClusterReference { bsp: 0, cluster: p[0].floor() as u16 });
        let partition = partition_objects(&scene.scene, &locate, &|start, c, r, max| structure_clusters_in_sphere(&g, start, engine_point(c), r, max));
        assert!(!listed(&partition, 5).is_empty() && listed(&partition, 2).is_empty(), "{:?}", partition.clusters);
        let camera = FreeCamera { position: engine_point([0.5, 0.0, 0.0]), yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
        let size = [1280, 720];
        let machine = |position: f32| LevelMachine {
            created: 0,
            placement: 0,
            unique_id: 77,
            position,
            center: engine_point([3.0, 0.0, 0.0]),
            radius: 1.0,
            door: true,
            cluster: Some(ClusterReference { bsp: 0, cluster: 2 }),
        };
        let draws = |walk: &LevelWalk, partition: &ObjectPartition| {
            let activity = walk.activity(&g);
            let region = visibility_build_region(&g, &VisibilityRules::for_family(LevelFamily::Halo3), &walk_projection(&camera, size), ClusterReference { bsp: 0, cluster: 0 }, &activity);
            let seen = cull(&scene.scene, &camera.view(size), Some(&region_view(&region, &scene, partition)));
            (region.clusters.len(), seen.instances.iter().any(|(i, _)| *i == 0))
        };
        let closed = LevelWalk::with_doors(level_doors_from(&g, vec![machine(0.0)], Vec::new()));
        let open = LevelWalk::with_doors(level_doors_from(&g, vec![machine(1.0)], Vec::new()));
        assert_eq!(draws(&closed, &partition), (3, false), "the door at rest closed stops the walk at cluster 2");
        assert_eq!(draws(&open, &partition), (6, true), "open, the object is drawn through its cluster");
        assert_eq!(draws(&open, &ObjectPartition::default()), (6, false), "control: no partition, no object");
        // Without door state every portal is open.
        assert_eq!(draws(&LevelWalk::default(), &partition), (6, true));
        assert_eq!(*LevelWalk::default().activity(&g), PortalActivity::all_open(&g));
        assert_ne!(*closed.activity(&g), PortalActivity::all_open(&g));
        // The partition built once answers the object's location.
        let built = LevelWalk::with_objects(None, partition.clone());
        assert_eq!(built.object_location(0), partition.location.get(&0).copied());
        assert!(built.object_location(0).is_some() && LevelWalk::default().object_location(0).is_none());
    }
}
