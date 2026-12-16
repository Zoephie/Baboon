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
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::camera::flying_camera::{FLYING_CAMERA_FOV_Y, FLYING_CAMERA_NEAR};
use blam_sim::math::bounds::BoundingSphere;
use blam_render::render::render_visibility::ClusterVolume;
use blam_render::render::render_visibility::RegionCluster;
use blam_render::render::render_visibility::instance_sphere;
use blam_render::render::render_picking::Picked as PickedKind;
use blam_sim::game::game_time::STILL_TIME;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibilityRegionView;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_visibility::cull;
use blam_render::render::FrameDesc;
use blam_render::render::render_plain::PlainColour;
use blam_render::render::render_plain::plain_frame;
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::camera_fx::PostChainOf as _;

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
    #[cfg(test)]
    pub fn from_key(key: &str) -> Option<ClusterPaletteKind> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// A short key: `fog`, `background_sound`, `sound_environment`,
    /// `weather`, `atmospheric_fog`, `acoustics`, `atmosphere`, `camera_fx`.
    #[cfg(test)]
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
fn fov_y(camera: &FlyingCamera) -> f32 {
    if camera.fov_y > 0.0 { camera.fov_y } else { FLYING_CAMERA_FOV_Y }
}

/// Tangents of the camera's half angles for a `size` pixel view.
pub fn tan_half(camera: &FlyingCamera, size: [u32; 2]) -> [f32; 2] {
    let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
    let v = (fov_y(camera) * 0.5).tan();
    [v * aspect, v]
}

/// The camera as the portal walk sees it: no far plane.
pub fn walk_projection(camera: &FlyingCamera, size: [u32; 2]) -> VisibilityProjection {
    let [f, u] = [camera.forward(), camera.up()];
    VisibilityProjection {
        position: camera.position,
        forward: RealVector3d { i: f[0], j: f[1], k: f[2] },
        up: RealVector3d { i: u[0], j: u[1], k: u[2] },
        tan_half: tan_half(camera, size),
        z_near: FLYING_CAMERA_NEAR,
        z_far: None,
    }
}

/// The ray through the viewport point `ndc` (−1..1, y up) of a `size` pixel
/// view: its origin and unit direction.
pub fn camera_ray(camera: &FlyingCamera, size: [u32; 2], ndc: [f32; 2]) -> ([f32; 3], [f32; 3]) {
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
    camera: &FlyingCamera,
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
        // H2-FX-AUDIT: `expensive visibility` systems are drawn wherever the
        // view sees them, not by cluster (`sub_815E80`).
        for &instance in &halo2.expensive_effects {
            if !visible.visible.instances.iter().any(|&(i, _)| i == instance) {
                visible.visible.instances.push((instance, 1.0));
            }
        }
        // The lightmap shadows collect what the walk keeps
        // (`visibility_collection_collect_objects_and_lights`).
        halo2.shadows.set_visible(Some(visible.visible.instances.iter().map(|&(i, _)| i).collect()));
    }
    if let Some(ce) = &scene.ce {
        ce.update(level, &camera.view(size));
        // The objects rendered, which alone cast shadows (`CeLevelView::set_rendered_objects`).
        let rendered = visible.visible.instances.iter().filter_map(|&(i, _)| match scene.scene.instances[i as usize].pick.decode() {
            PickedKind::Object(object) => Some(object),
            _ => None,
        });
        ce.view.set_rendered_objects(Some(Arc::new(rendered.collect())));
    }
    if let Some(reach) = &scene.reach {
        reach.set_frame_view(camera.view(size));
        reach.set_frame_cluster(visible.start);
        // FALLS-3: the effects by the game's PVS and frustum rule, not the walk.
        if !all_clusters {
            reach.keep_visible_effects(level, &scene.scene, &mut visible.visible, visible.start, &camera.view(size));
        }
        // Patchy fog's apply, drawn in the sorted transparents.
        reach.add_frame_drawables(&mut visible.visible);
        // Only the view's `skies[0]` draws (`expand_sky_object_into_real_object`).
        reach.keep_visible_sky(level, &mut visible.visible, &visible.clusters);
        reach.set_frame_visible(&visible.visible);
        reach.set_frame_clusters((!all_clusters).then(|| visible.clusters.iter().map(|c| (c.bsp, c.cluster)).collect()));
    }
    if let Some(halo4) = &scene.halo4 {
        halo4.set_frame_view(camera.view(size));
        halo4.set_frame_cluster(visible.start.map(|c| (c.bsp, c.cluster)));
        // The effects and patchy fog's apply, drawn in the sorted transparents.
        halo4.add_frame_drawables(&mut visible.visible);
        // Only the camera BSP's `default sky` draws (`GetSkyObjectFromBspIndex`).
        halo4.keep_visible_sky(level, &mut visible.visible, visible.start.map(|c| (c.bsp, c.cluster)));
    }
    // The game frame's per-view values follow the camera's cluster and the
    // sky its clusters see.
    if let Some(halo3) = &scene.halo3 {
        let eye = camera.position;
        halo3.state.update_view_at(level, visible.start, &visible.clusters, Some([eye.x, eye.y, eye.z]));
        // Only the view's `skies[0]` draws (`expand_sky_object`).
        halo3.frame.keep_visible_sky(&mut visible.visible, &halo3.state);
        // The effects the view draws, in the shared transparent sort.
        halo3.frame.add_effects(&mut visible.visible, &halo3.state);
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
        // H3-SCREENFX: the area screen effects the view stands in, into its
        // camera fx (`screen_effect_sample`, then `setup_camera_fx_parameters`'
        // boost and `postprocess_player_view`'s colouring), on the level's clock.
        if let Some(screen) = halo3.frame.effects.as_ref().and_then(|effects| effects.screen.as_ref()) {
            let fx = halo3.state.view().camera_fx;
            halo3.state.set_camera_fx(screen.apply(fx, &view, STILL_TIME + halo3.state.frame_time()));
        }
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
    #[cfg(test)]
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
        moving: scene.moving.clone(),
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
pub fn advance_level(scene: &LevelScene, camera: &FlyingCamera, size: [u32; 2], moment: LevelMoment) {
    let eye = [camera.position.x, camera.position.y, camera.position.z];
    // The placed cloth on the level's clock (`effects::cloth`): a time that
    // stands (Animate off, a still) steps nothing.
    scene.cloth.advance(moment.time);
    let mut feeds = Vec::new();
    if let Some(halo3) = &scene.halo3 {
        halo3.state.set_frame_time(moment.time);
        if moment.dt > 0.0 {
            halo3.frame.update_at(&halo3.state, &camera.view(size), moment.dt);
        }
        // The effects' water ripples on the same clock, seen from the camera (H3-RIPPLE).
        if let Some(ripples) = &halo3.frame.ripples {
            ripples.advance_to(moment.time, eye);
        }
        if let Some(effects) = &halo3.frame.effects {
            feeds.extend(effects.feeds.iter());
            // The light volumes and beams run on the same clock (FX-AUDIT).
            if let Some(volumes) = &effects.volumes {
                volumes.feed.advance_to(STILL_TIME + moment.time);
            }
        }
    }
    if let Some(halo4) = &scene.halo4
        && let Some(effects) = &halo4.effects
    {
        // REACH-FX-AUDIT: the sets run together with the view's collision heap.
        match &effects.collision_heap {
            Some(heap) => {
                let view = camera.view(size);
                // The observer's field-of-view scale for the LOD distance
                // (Halo 4's reference, `FieldOfViewScale`).
                {
                    use blam_sim::effects::particles::FieldOfViewScale;
                    let field_of_view = FieldOfViewScale(observer_lod_scale(camera, FieldOfViewScale::HALO4_REFERENCE));
                    for feed in &effects.layer.feeds {
                        feed.with_set(|set| set.set_field_of_view(field_of_view));
                    }
                }
                crate::app::model_preview::next::effects::layer::SetFeed::advance_together(&effects.layer.feeds, heap, STILL_TIME + moment.time, &view);
                let planes = view.frustum();
                for feed in &effects.layer.feeds {
                    feed.with_set(|set| set.set_drawn_view(Some(&planes)));
                }
            }
            None => feeds.extend(effects.layer.feeds.iter()),
        }
        // The light volumes and tracers run on the same clock (RH-FX).
        if let Some(strips) = &effects.strips {
            strips.advance_to(STILL_TIME + moment.time);
        }
    }
    // Halo 4's patchy fog: the wind scrolls by the clock's step (H4-PATCHY).
    if let Some(patchy) = scene.halo4.as_ref().and_then(|halo4| halo4.patchy_fog.as_ref()) {
        patchy.advance(moment.dt);
    }
    if let Some(halo2) = &scene.halo2 {
        feeds.extend(halo2.effect_feeds.iter());
        // Objects' light volumes and liquids on the same clock (H2-FX-AUDIT).
        if let Some(sprites) = &halo2.sprites {
            sprites.feed.advance_to(crate::app::model_preview::next::games::halo2::objects::OBJECT_FLARE_TIME + moment.time);
        }
        // The lightmap shadow tracker steps on the same clock (a still settles).
        halo2.shadows.set_moment(moment.time, moment.dt);
    }
    if let Some(reach) = &scene.reach {
        // Reach's patchy fog drifts with the wind by the live view's step
        // (its turn and movement come with the frame's view).
        if moment.dt > 0.0
            && let Some(patchy) = &reach.patchy
        {
            patchy.state.advance(&camera.view(size), moment.dt);
        }
        // The effects' water ripples on the same clock, seen from the camera (REACH-RIPPLE).
        if let Some(ripples) = &reach.ripples {
            ripples.advance_to(moment.time, eye);
        }
        // REACH-FX-AUDIT: the sets run together with the view's collision
        // heap (`particles::collision_heap`), from this frame's view.
        match &reach.collision_heap {
            Some(heap) => {
                let view = camera.view(size);
                crate::app::model_preview::next::effects::layer::SetFeed::advance_together(&reach.effect_feeds, heap, STILL_TIME + moment.time, &view);
                let planes = view.frustum();
                for feed in &reach.effect_feeds {
                    feed.with_set(|set| set.set_drawn_view(Some(&planes)));
                }
            }
            None => feeds.extend(reach.effect_feeds.iter()),
        }
        // The light volumes and beams run on the same clock (RH-FX).
        if let Some(parts) = &reach.effect_parts {
            parts.feed.advance_to(STILL_TIME + moment.time);
        }
        if let Some(cheap) = &reach.effect_cheap {
            cheap.feed.advance_to(STILL_TIME + moment.time);
        }
        if let Some(screen) = &reach.screen_effects {
            screen.advance_to(STILL_TIME + moment.time);
        }
    }
    let particles = STILL_TIME + moment.time;
    // Halo CE's effect scenery on the same clock (its own simulations), and
    // its weather (from its still at time 0: §D.1.5 motion and wind).
    if let Some(ce) = &scene.ce {
        if let Some(feed) = &ce.effect_scenery_feed {
            feed.advance_to(particles);
        }
        for feed in ce.weather.iter().filter_map(|layer| layer.feed.as_ref()) {
            feed.advance_to(moment.time);
        }
    }
    // The view this frame draws: the next advance's pulses read it as the
    // game reads the visibility flags `c_particle_emitter::submit` set the
    // frame before (`particles::sim`'s off-screen release).
    let planes = camera.view(size).frustum();
    // The observer's field-of-view scale for the LOD distance, against the
    // game's reference (`FieldOfViewScale`): Halo 3 and ODST 70°, Reach
    // and Halo 4 78° (MCC's suggested field of view).
    use blam_sim::effects::particles::FieldOfViewScale;
    let field_of_view = if scene.halo4.is_some() {
        FieldOfViewScale(observer_lod_scale(camera, FieldOfViewScale::HALO4_REFERENCE))
    } else if scene.reach.is_some() {
        FieldOfViewScale(observer_lod_scale(camera, FieldOfViewScale::REACH_REFERENCE))
    } else if scene.halo3.is_some() {
        FieldOfViewScale(observer_lod_scale(camera, FieldOfViewScale::HALO3_REFERENCE))
    } else {
        FieldOfViewScale::default()
    };
    for feed in feeds {
        feed.with_set(|set| set.set_field_of_view(field_of_view));
        feed.advance_to(particles, eye);
        feed.with_set(|set| set.set_drawn_view(Some(&planes)));
    }
}

/// The observer's `field_of_view_scale` behind `camera` against `reference`
/// (radians), which the particle LOD distance is multiplied by: the
/// observer's horizontal field of view over the reference, whatever the
/// view's shape (`camera::game_fov::observer_fov_scale`). It had been taken
/// at the window's aspect, about 1.13 at the app's usual 1.57 for Halo 3's
/// 70°, where the game has 1.
fn observer_lod_scale(camera: &FlyingCamera, reference: f32) -> f32 {
    blam_sim::render::render_cameras::observer_fov_scale(fov_y(camera), reference)
}

fn walk_level(
    level: &Level,
    scene: &LevelScene,
    camera: &FlyingCamera,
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
        let mut visible = cull(&scene.scene, &view, None);
        // Reach: each cluster's instances (by their own cluster), then its
        // structure, as `DrawOrder::ClusterTwoPass` reads the list.
        if scene.reach.as_ref().is_some_and(|reach| reach.instance_order.is_some()) {
            let own: Vec<((u8, u16), u32)> = visible.instances.iter().filter_map(|&(i, _)| scene.scene.instances[i as usize].cluster.map(|c| (c, i))).collect();
            let order: Vec<(u8, u16)> = scene.cluster_counts.iter().flat_map(|&(bsp, count)| (0..count).map(move |c| (bsp, c))).collect();
            crate::app::model_preview::next::games::reach::instance_order::ReachInstanceOrder::arrange(&scene.scene, &mut visible, &own, &order);
        }
        halo3_shadow_collection_of(level, scene, None);
        return VisibleLevel { visible, clusters, start, overflowed: false };
    }
    let Some(start) = start else {
        halo3_shadow_collection_of(level, scene, Some(&VisibilityRegionView::default()));
        return VisibleLevel::default();
    };
    let region = walk_region(level, scene, camera, size, start);
    let region_view = region_view(&region, scene, scene.walk.objects(level, &scene.scene));
    halo3_shadow_collection_of(level, scene, Some(&region_view));
    let mut visible = cull(&scene.scene, &view, Some(&region_view));
    // Reach: instanced geometry in the order the game collects it (the
    // static lighting's `ClusterTwoPass` keeps it; `games::reach::instance_order`).
    #[cfg(test)]
    let arranged = !blam_render::render::render::OWN_CLUSTER_KEYS.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let arranged = true;
    if arranged && let Some(order) = scene.reach.as_ref().and_then(|reach| reach.instance_order.as_deref()) {
        let collected = order.collect_by_cluster(&region, &view);
        let clusters: Vec<(u8, u16)> = region.clusters.iter().map(|c| (c.cluster.bsp, c.cluster.cluster)).collect();
        crate::app::model_preview::next::games::reach::instance_order::ReachInstanceOrder::arrange(&scene.scene, &mut visible, &collected, &clusters);
    }
    VisibleLevel {
        visible,
        clusters: region.clusters.iter().map(|c| c.cluster).collect(),
        start: Some(start),
        overflowed: region.overflowed,
    }
}

/// Halo 3 and ODST: hand the level state the root casters the camera's
/// visibility collection keeps in `region` (`None`: every cluster shown,
/// no collection), each found through the clusters the object partition
/// lists it in, by its attached sphere
/// ([`super::object_location::AttachedBounds`]).
fn halo3_shadow_collection_of(level: &Level, scene: &LevelScene, region: Option<&VisibilityRegionView>) {
    use crate::app::model_preview::next::games::halo3::shadows::halo3_shadow_collection;
    use blam_render::render::render_instance::PickId;
    let Some(halo3) = &scene.halo3 else { return };
    let Some(rig) = &halo3.rig else { return };
    let collected = region.map(|region| {
        let mut by_object: HashMap<u32, Vec<(u8, u16)>> = HashMap::new();
        for (&key, instances) in &scene.walk.objects(level, &scene.scene).clusters {
            for &i in instances {
                if let PickedKind::Object(object) = scene.scene.instances[i as usize].pick.decode() {
                    let clusters = by_object.entry(object).or_default();
                    if !clusters.contains(&key) {
                        clusters.push(key);
                    }
                }
            }
        }
        let bounds = super::object_location::AttachedBounds::of(&scene.scene);
        let listed = |object: u32| {
            let (_, sphere, _) = bounds.root_of(&scene.scene, PickId::object(object))?;
            Some((sphere, by_object.get(&object).cloned().unwrap_or_default()))
        };
        Arc::from(halo3_shadow_collection(&rig.objects, &region.clusters, &listed))
    });
    halo3.state.set_shadow_collection(collected);
}

/// The portal walk's region from `camera` in a `size` pixel view, starting
/// in `start`, across the portals the level's doors leave open.
pub(crate) fn walk_region(level: &Level, scene: &LevelScene, camera: &FlyingCamera, size: [u32; 2], start: ClusterReference) -> VisibilityRegion {
    let rules = VisibilityRules::for_family(level.scenario.family);
    let activity = scene.walk.activity(&level.portals);
    visibility_build_region(&level.portals, &rules, &walk_projection(camera, size), start, &activity)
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
                    // Halo 3's decal systems, drawn whole when any of their
                    // clusters is visible (`games::halo3::decals`).
                    whole: scene.halo3.as_ref().and_then(|h| h.whole_instances.get(&key).cloned()).unwrap_or_default(),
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

/// Where an object is looked for when its bounding sphere's centre is in
/// no cluster (`object_reconnect_to_map`, the location it hands
/// `cluster_partition_reconnect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectLocationRetry {
    /// Halo 2: at the object's position (MCC halo2_tag_test `0x8733E0`:
    /// `scenario_location_from_point(object->bounding_sphere_center)`, and
    /// on no cluster again from the position `object_set_position` stores).
    /// An elevator whose sphere centre sinks into the floor under it is
    /// still found from its origin in the shaft.
    Position,
    /// The centre raised [`SOFT_SURFACE_MAXIMUM_SINK`] (Ares
    /// `objects.cpp:8417`, Halo 3 on).
    SoftSurfaceSink,
}

impl ObjectLocationRetry {
    /// The rule `game`'s `object_reconnect_to_map` follows.
    pub fn for_game(game: GameId) -> Self {
        if game == GameId::Halo2 { ObjectLocationRetry::Position } else { ObjectLocationRetry::SoftSurfaceSink }
    }

    /// The cluster an object with this sphere `centre` and `position` is
    /// located in, by `locate` (the cluster holding a point).
    pub fn locate(self, locate: &dyn Fn([f32; 3]) -> Option<ClusterReference>, centre: [f32; 3], position: [f32; 3]) -> Option<ClusterReference> {
        locate(centre).or_else(|| match self {
            ObjectLocationRetry::Position => locate(position),
            ObjectLocationRetry::SoftSurfaceSink => locate([centre[0], centre[1], centre[2] + SOFT_SURFACE_MAXIMUM_SINK]),
        })
    }
}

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
    #[cfg(test)]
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
    let contact = |centre: [f32; 3], radius: f32| {
        super::object_location::sphere_contact_cluster(&level.collision, level.active, centre, radius)
    };
    partition_objects(
        scene,
        ObjectLocationRetry::for_game(level.scenario.game),
        // Halo 3's `object_new` (MCC Sapien `0x14094F080`) looks for the
        // first location before the reconnect's retry; other games unread.
        (level.scenario.game == GameId::Halo3).then_some(&contact as &dyn Fn([f32; 3], f32) -> Option<ClusterReference>),
        &|p| level.collision.cluster_at(level.active, engine_point(p)),
        &|start, centre, radius, max| structure_clusters_in_sphere(&level.portals, start, engine_point(centre), radius, max),
    )
}

/// The object partition of `scene`: every instance tagged `OBJECT` (not the
/// rig's, not the sky's; its own location cluster aside), grouped by its object
/// pick id (an instance without one stands alone). A group's sphere holds
/// its instances' spheres and its position is its first instance's origin;
/// `locate` gives the cluster holding a point (retried as `retry` says),
/// and `reach(start, centre, radius, max)` the clusters the sphere reaches
/// from there.
///
/// With `contact` (a sphere's contact cluster,
/// [`super::object_location::sphere_contact_cluster`]), Halo 3's rule: an
/// instance of a scene object goes with its ultimate parent, whose
/// [`super::object_location::attached_sphere`] locates and lists the group
/// (`object_reconnect_to_map`, MCC Sapien `0x140951580`), and the group is
/// first located as `object_find_initial_location` (`0x14094B5E0`) does,
/// before `retry`: the sphere's centre, else where the sphere touches the
/// structure, else the parent's position. A cannon whose centre is buried
/// in the ground is so found from the ground it stands on.
pub fn partition_objects(
    scene: &Scene,
    retry: ObjectLocationRetry,
    contact: Option<&dyn Fn([f32; 3], f32) -> Option<ClusterReference>>,
    locate: &dyn Fn([f32; 3]) -> Option<ClusterReference>,
    reach: &dyn Fn(ClusterReference, [f32; 3], f32, usize) -> Vec<ClusterReference>,
) -> ObjectPartition {
    let mut groups: Vec<(BoundingSphere, [f32; 3], Vec<u32>)> = Vec::new();
    // Keyed by the object pick, or (Halo 3) by the ultimate parent.
    let mut by_object: HashMap<(bool, u32), usize> = HashMap::new();
    let attached = contact.map(|_| super::object_location::AttachedBounds::of(scene));
    for (index, instance) in scene.instances.iter().enumerate() {
        // An object's cluster (Halo 3's location cluster, which its
        // lighting and cubemap read) does not confine it: the game lists an
        // object in every cluster its sphere reaches
        // (`cluster_partition_reconnect`), so a door leaf on a closed portal
        // still draws from the near side.
        if !instance.tags.intersects(DrawableTags::OBJECT) || instance.tags.intersects(DrawableTags::RIG.union(DrawableTags::SKY)) {
            continue;
        }
        if let Some((root, sphere, position)) = attached.as_ref().and_then(|a| a.root_of(scene, instance.pick)) {
            match by_object.get(&(true, root)) {
                Some(&g) => groups[g].2.push(index as u32),
                None => {
                    by_object.insert((true, root), groups.len());
                    groups.push((sphere, position, vec![index as u32]));
                }
            }
            continue;
        }
        let Some(sphere) = instance_sphere(scene, index as u32) else { continue };
        let group = match instance.pick.decode() {
            PickedKind::Object(object) => by_object.get(&(false, object)).copied(),
            _ => None,
        };
        match group {
            Some(g) => {
                groups[g].0 = merge_spheres(groups[g].0, sphere);
                groups[g].2.push(index as u32);
            }
            None => {
                if let PickedKind::Object(object) = instance.pick.decode() {
                    by_object.insert((false, object), groups.len());
                }
                let t = &instance.transform;
                groups.push((sphere, [t[9], t[10], t[11]], vec![index as u32]));
            }
        }
    }
    let mut out = ObjectPartition { objects: groups.len(), ..ObjectPartition::default() };
    for (sphere, position, instances) in groups {
        let initial = contact.and_then(|contact| {
            locate(sphere.center).or_else(|| contact(sphere.center, sphere.radius)).or_else(|| locate(position))
        });
        let Some(start) = initial.or_else(|| retry.locate(locate, sphere.center, position)) else {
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

/// Draw `frame` until no draw waits on a pipeline (at most 60 times).
#[allow(clippy::too_many_arguments, reason = "run_frame's inputs")]
#[cfg(test)]
pub fn draw_until_ready(
    gpu: &blam_render::rasterizer::Gpu,
    frame: &blam_render::render::FrameDesc,
    scene: &Scene,
    visible: &VisibleSet,
    caches: &mut blam_render::cache::ResourceCaches,
    view: &blam_sim::render::render_view::View,
    targets: &blam_render::rasterizer::SceneTargets,
) -> blam_render::render::FrameStats {
    let mut stats = Default::default();
    for _ in 0..60 {
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("draw until ready") });
        stats = blam_render::render::run_frame(gpu, frame, scene, visible, caches, view, &mut encoder, targets);
        gpu.queue.submit([encoder.finish()]);
        caches.end_frame();
        if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
            break;
        }
        caches.pipelines.wait_idle();
    }
    stats
}

/// An LDR read-back `rgba` as the app shows it: opaque. The host's blit
/// (`host::egui` `fs_blit_gamma` / `fs_blit_linear`) writes alpha 1 whatever
/// the frame's alpha holds, and that alpha is the games' own scratch (Halo
/// 2's post leaves it 0: its bloom reads it as the self-illumination mask).
/// A still saved with it would show white in any viewer that composites over
/// white (H2-WHITE).
#[cfg(test)]
pub fn as_shown(mut rgba: Vec<u8>) -> Vec<u8> {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    rgba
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
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [1280, 720];

    /// F18 diagnostic (see `level_shot`'s `BABOON_LEVEL_PICK`): part `part`
    /// of `instance`'s passes `entries` (entry, stage name) as the executor
    /// draws them.
    fn pick_lit_pass(
        scene: &blam_render::render::render_scene::Scene,
        view: &blam_sim::render::render_view::View,
        instance: u32,
        part: u32,
        entries: &[(blam_render::render_methods::render_method_submit::EntryName, &'static str)],
    ) {
        use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
        use blam_render::render_methods::render_method_submit::DrawContext;
        use blam_render::render::render::vertex_kind;
        let dump = std::env::var("BABOON_LEVEL_PICK_DUMP").ok();
        let placed = &scene.instances[instance as usize];
        let Some(mesh_part) = scene.meshes[placed.mesh.0 as usize].desc.parts.get(part as usize) else { return };
        let passes = &scene.materials[mesh_part.material.0 as usize].passes;
        println!("pick: instance {instance} part {part} material {:?} lighting {:?} pick {:?} tags {:?} cluster {:?} vertex {:?}", mesh_part.material, placed.lighting, placed.pick, placed.tags, placed.cluster, vertex_kind(placed.tags));
        let stride = scene.meshes[placed.mesh.0 as usize].desc.layout.stride.max(1) as usize;
        println!("pick: mesh {:?}: {} vertices, {} indices", placed.mesh, scene.meshes[placed.mesh.0 as usize].desc.vertices.len() / stride, scene.meshes[placed.mesh.0 as usize].desc.indices.len());
        // H4-VALHALLA: a decal's two calls (`games::halo4::decals`) list
        // too, so a decal's pass and block print as a structure part's do.
        for &(entry, stage) in entries {
            let Some(pass) = passes.pass(entry, vertex_kind(placed.tags)) else {
                println!("pick: {entry:?}: no pass");
                continue;
            };
            let instances = [instance];
            let draw = DrawContext { stage, view, scene, instance, instances: &instances, mesh: placed.mesh, part, pass: &pass };
            let Some(interface) = &pass.interface else { continue };
            let mut bindings: Vec<_> = interface.textures.iter().collect();
            bindings.sort_by_key(|binding| binding.binding);
            let bound = passes.draw_textures(entry, &draw);
            for (k, binding) in bindings.iter().enumerate() {
                println!("pick: {entry:?} texture {} ({:?}, slot {}) bound to {:?}", binding.name, binding.kind, binding.sampler_slot, bound.get(k).map(|t| (&t.key, t.sampler)));
            }
            let block = passes.draw_uniforms(entry, &draw);
            if let Some(layout) = &interface.block {
                for m in &layout.members {
                    let floats = (m.count.max(1) as usize * 4).min(36);
                    let values: Vec<f32> = (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
                    println!("pick: {entry:?} block {} ({:?}, count {}) at {}: {values:?}", m.name, m.ty, m.count, m.offset);
                }
            }
            if let Some(dir) = &dump {
                for (kind, id) in [("vs", Some(pass.vertex)), ("ps", pass.fragment)] {
                    if let Some(StageSource::Glsl { source, .. }) = id.and_then(|id| passes.stage(id)).map(|stage| stage.source) {
                        let path = format!("{dir}/{}_{kind}.glsl", stage.replace(' ', "_"));
                        std::fs::write(&path, &*source).expect("the dump directory is writable");
                        println!("pick: wrote {path}");
                    }
                }
            }
        }
    }

    /// `BABOON_LEVEL_PICK_TERMS` (see its use in [`level_shot`]).
    #[allow(clippy::too_many_arguments)]
    fn pick_terms(
        gpu: &blam_render::rasterizer::Gpu,
        caches: &mut ResourceCaches,
        frame: &blam_render::render::FrameDesc,
        targets: &SceneTargets,
        size: [u32; 2],
        spec: &str,
        loaded: &crate::app::model_preview::next::level::load::LoadedLevel,
        view: &blam_sim::render::render_view::View,
        camera: &FlyingCamera,
        picked: Option<(u32, u32, [u32; 3])>,
        game: GameId,
    ) {
        use crate::app::model_preview::next::games::halo4::level_frame::STATIC_LIGHTING;
        use blam_tags::math::half_to_f32;
        use blam_render::rasterizer::rasterizer_readback::read_back;
        use blam_render::render_methods::render_method_submit::DrawContext;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render::render::vertex_kind;
        let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
        let (px, py) = (v[0].max(0.0) as u32, v[1].max(0.0) as u32);
        let texel = |texture: &wgpu::Texture, extent: [u32; 2]| -> Result<Vec<f32>, String> {
            // The level frame draws upside down (the translated stages
            // negate `gl_Position.y`; the composite turns it upright), so
            // the picked pixel's row is counted from the bottom.
            let (x, y) = ((px * extent[0] / size[0].max(1)).min(extent[0] - 1), extent[1] - 1 - (py * extent[1] / size[1].max(1)).min(extent[1] - 1));
            let format = texture.format();
            let Some(bytes_per) = format.block_copy_size(None).filter(|_| format.block_dimensions() == (1, 1)) else { return Err(format!("{format:?} unread")) };
            let bytes = read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0);
            let at = ((y * extent[0] + x) * bytes_per) as usize;
            let Some(b) = bytes.get(at..at + bytes_per as usize) else { return Err("out of range".to_owned()) };
            use wgpu::TextureFormat as F;
            Ok(match format {
                F::Rgba16Float => b.as_chunks::<2>().0.iter().map(|h| half_to_f32(u16::from_le_bytes(*h))).collect(),
                F::Rgba32Float | F::R32Float | F::Rg32Float => b.as_chunks::<4>().0.iter().map(|f| f32::from_le_bytes(*f)).collect(),
                F::Rgba8Unorm | F::Bgra8Unorm | F::R8Unorm | F::Rg8Unorm => b.iter().map(|&c| f32::from(c) / 255.0).collect(),
                // As a shader's fetch reads it: the colour linear, the alpha
                // as stored.
                F::Rgba8UnormSrgb | F::Bgra8UnormSrgb => b
                    .iter()
                    .enumerate()
                    .map(|(k, &c)| {
                        let v = f32::from(c) / 255.0;
                        if k == 3 { v } else if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
                    })
                    .collect(),
                F::Rgb10a2Unorm => {
                    let w = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    vec![(w & 1023) as f32 / 1023.0, ((w >> 10) & 1023) as f32 / 1023.0, ((w >> 20) & 1023) as f32 / 1023.0, (w >> 30) as f32 / 3.0]
                }
                other => return Err(format!("{other:?} unread")),
            })
        };
        let mut read: std::collections::HashMap<&str, Vec<f32>> = std::collections::HashMap::new();
        let hdr = texel(&targets.hdr.texture, targets.size);
        println!("terms at ({px}, {py}): scene hdr {hdr:?}");
        if let Ok(values) = hdr {
            read.insert("scene hdr", values);
        }
        for (target, ordinal) in frame.targets.iter().zip(frame.target_ordinals(size)) {
            let extent = target.size_at(size);
            let texture = caches.meshes.frame.target_nth(gpu, target.format, extent, ordinal);
            let values = texel(&texture.texture, extent);
            println!("terms at ({px}, {py}): {} {:?} {values:?}", target.name, target.format);
            if let Ok(values) = values {
                read.insert(target.name, values);
            }
        }
        let Some((instance, part, tri)) = picked else { return };
        let scene = &loaded.scene.scene;
        let placed = &scene.instances[instance as usize];
        println!("terms: instance {instance} part {part} lighting {:?} triangle {tri:?}", placed.lighting);
        let InstanceLighting::PerVertex { bsp, offset } = placed.lighting else { return };
        let desc = &scene.meshes[placed.mesh.0 as usize].desc;
        let vertices = (desc.vertices.len() / desc.layout.stride.max(1) as usize) as u32;
        let provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
        let sampling = blam_sim::geometry::geometry_sampling_halo4::halo4_sampling_load(&provider, &loaded.level, &[]);
        let Some(ao) = sampling.bsp(bsp).and_then(|b| b.texels.per_vertex_ao.as_ref()) else {
            println!("terms: BSP {bsp} has no per-vertex AO texture");
            return;
        };
        let fetch = |index: u32| ao.texel(0, (offset + index) % 1024, (offset + index) / 1024);
        for index in tri {
            println!("terms: vertex {index}: AO texel {} = {:?}", offset + index, fetch(index));
        }
        let all: Vec<[f32; 4]> = (0..vertices).filter_map(fetch).collect();
        let range = |c: usize| all.iter().fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t[c]), hi.max(t[c])));
        println!("terms: mesh of {vertices} vertices reads texels {offset}..{}: x {:?} y {:?} z {:?}", offset + vertices, range(0), range(1), range(2));
        // The static lighting pass's block as the draw binds it, by name.
        let Some(mesh_part) = desc.parts.get(part as usize) else { return };
        let passes = &scene.materials[mesh_part.material.0 as usize].passes;
        let Some(pass) = passes.pass(STATIC_LIGHTING, vertex_kind(placed.tags)) else { return };
        let Some(layout) = pass.interface.as_ref().and_then(|i| i.block.clone()) else { return };
        let instances = [instance];
        let draw = DrawContext { stage: "static lighting", view, scene, instance, instances: &instances, mesh: placed.mesh, part, pass: &pass };
        let block = passes.draw_uniforms(STATIC_LIGHTING, &draw);
        let member = |name: &str| -> Vec<f32> {
            let Some(m) = layout.members.iter().find(|m| m.name == name) else { return Vec::new() };
            let floats = match m.ty {
                blam_shade::interface::ValueType::Mat3 => 12,
                _ => m.count.max(1) as usize * 4,
            };
            (0..floats).filter_map(|k| block.get(m.offset as usize + 4 * k..m.offset as usize + 4 * k + 4)).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        };
        let uint = |name: &str| member(name).first().is_some_and(|f| f.to_bits() != 0);
        // `static_per_vertex_ao_default_ps` (mode 13), its diffuse terms on
        // the CPU from what the draw binds and the frame targets hold (the
        // vertex texels averaged over the picked triangle), so the specular
        // and anything unaccounted for is the HDR's remainder.
        let (Some(albedo), Some(normal), Some(mask), Some(hdr)) = (read.get("albedo"), read.get("normal"), read.get("shadow_mask"), read.get("scene hdr")) else { return };
        let axis = member("ps_worldspace_normal_axis");
        let vmf = member("ps_lighting_constants");
        let sh = member("ps_model_sh_lighting");
        let exposure = member("ps_view_exposure");
        let scale = member("ps_bsp_lightmap_scale_constants");
        let sun_direction = member("ps_floating_shadow_light_direction");
        let sun_intensity = member("ps_floating_shadow_light_intensity");
        let compress = member("vs_mesh_lightmap_compress_constant");
        if axis.len() < 12 || vmf.len() < 16 || sh.len() < 32 || exposure.is_empty() || scale.len() < 2 || sun_direction.len() < 3 || sun_intensity.len() < 3 || compress.len() < 4 {
            println!("terms: the static lighting block lacks a member mode 13 reads");
            return;
        }
        // `DecodeWorldspaceNormal`: the view-space normal times the axis
        // (`n * M`: n's components weight M's columns).
        let e = [normal[0] - 512.0 / 1023.0, normal[1] - 512.0 / 1023.0];
        let f = e[0] * e[0] + e[1] * e[1];
        let g = [(16.0 - 64.0 * f).max(0.0).sqrt(), 1.0 - 8.0 * f];
        let n_view = [e[0] * g[0], e[1] * g[0], g[1]];
        let n: [f32; 3] = std::array::from_fn(|c| n_view[0] * axis[c * 4] + n_view[1] * axis[c * 4 + 1] + n_view[2] * axis[c * 4 + 2]);
        // The varying at the pixel: the vertex texels weighted by the
        // picked ray's hit (world-space barycentrics, which perspective-
        // correct interpolation reproduces), not their mean.
        let weights = {
            use crate::app::model_preview::next::level::scene_build::mesh_vertex_position;
            use blam_sim::math::bounds::transform_point;
            let ndc = [(px as f32 + 0.5) / size[0] as f32 * 2.0 - 1.0, 1.0 - (py as f32 + 0.5) / size[1] as f32 * 2.0];
            let (o, d) = camera_ray(camera, size, ndc);
            let c: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&placed.transform, mesh_vertex_position(desc, tri[k] as usize)));
            let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let normal = cross(sub(c[1], c[0]), sub(c[2], c[0]));
            let t = dot(normal, sub(c[0], o)) / dot(normal, d);
            let p = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
            let area = dot(normal, normal).max(1e-20);
            let w = |a: [f32; 3], b: [f32; 3]| dot(cross(sub(b, a), sub(p, a)), normal) / area;
            [w(c[1], c[2]), w(c[2], c[0]), w(c[0], c[1])]
        };
        let texels: Vec<[f32; 4]> = tri.iter().filter_map(|&i| fetch(i)).collect();
        let mean = |c: usize| if texels.len() == 3 { (0..3).map(|k| texels[k][c] * weights[k]).sum::<f32>() } else { 0.0 };
        println!("terms: barycentrics {weights:?}");
        let (ao_x, visibility, ao_z) = (mean(0), mean(1) * 2.0, mean(2));
        let analytic = ao_x + compress[3] * vmf[7];
        let lobe = |k: usize| -> [f32; 3] {
            let c = &vmf[k * 8..k * 8 + 4];
            let factor = ((0.488_602_5 * (c[0] * n[0] + c[1] * n[1] + c[2] * n[2]) + 0.282_094_8 * c[3]) * sh[31]).clamp(0.0, 1.0);
            std::array::from_fn(|i| vmf[k * 8 + 4 + i] * visibility * factor)
        };
        let floating = uint("ps_boolean_using_floating_sun");
        let shadow_term = (mask[1] + scale[1]).clamp(0.0, 1.0);
        let saved = if floating { analytic } else { 0.0 };
        let lobe0 = lobe(0).map(|v| v * (shadow_term + (1.0 - shadow_term) * saved));
        let lobe1 = lobe(1);
        let nb = [n[0], n[1], n[2], 1.0];
        let vb = [n[0] * n[1], n[1] * n[2], n[2] * n[2], n[2] * n[0]];
        let dot4 = |r: usize, x: [f32; 4]| (0..4).map(|k| sh[r * 4 + k] * x[k]).sum::<f32>();
        let vc = n[0] * n[0] - n[1] * n[1];
        let sh_term: [f32; 3] = std::array::from_fn(|i| (dot4(i, nb) + dot4(3 + i, vb) + sh[24 + i] * vc) * visibility);
        let sun_on = sun_intensity[..3].iter().any(|v| *v != 0.0);
        let sun_scalar = if floating { analytic } else { analytic * mask[2] };
        let n_dot_l = (-(sun_direction[0] * n[0] + sun_direction[1] * n[1] + sun_direction[2] * n[2])).clamp(0.0, 1.0);
        let sun: [f32; 3] = std::array::from_fn(|i| if sun_on { n_dot_l * sun_scalar * ao_z * sun_intensity[i] / std::f32::consts::PI } else { 0.0 });
        let diffuse: [f32; 3] = std::array::from_fn(|i| lobe0[i] + lobe1[i] + sh_term[i] + sun[i]);
        let lit: [f32; 3] = std::array::from_fn(|i| diffuse[i] * albedo[i] * exposure[0]);
        println!("terms: mode 13 at normal {n:?}: AO x {ao_x:.3} visibility {visibility:.3} AO {ao_z:.3}, floating sun {floating}");
        println!("terms: lobe 0 {lobe0:?} lobe 1 {lobe1:?} SH {sh_term:?} sun {sun:?} (analytic scalar {analytic:.3})");
        println!("terms: diffuse {diffuse:?} × albedo × exposure {:.4} = {lit:?}; the HDR holds {:?}: remainder {:?}", exposure[0], &hdr[..3], [hdr[0] - lit[0], hdr[1] - lit[1], hdr[2] - lit[2]]);
        println!("terms: HDR ÷ (albedo × exposure) per channel {:?} against the diffuse sum {diffuse:?}", std::array::from_fn::<f32, 3, _>(|i| hdr[i] / (albedo[i] * exposure[0]).max(1e-9)));
    }

    #[test]
    fn level_shot() {
        // `BABOON_LEVEL_SIZE=<w>x<h>`: the view size (a Retina viewport); 1280 × 720 by default.
        let size: [u32; 2] = std::env::var("BABOON_LEVEL_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.trim().parse().ok()?, h.trim().parse().ok()?]))).unwrap_or(SIZE);
        let (Ok(wanted), Ok(out)) = (std::env::var("BABOON_LEVEL_SHOT"), std::env::var("BABOON_LEVEL_OUT")) else {
            eprintln!("skip: BABOON_LEVEL_SHOT / BABOON_LEVEL_OUT not set");
            return;
        };
        let (game, scenario) = wanted.split_once(':').expect("<game id>:<scenario path>");
        let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id such as Halo3");
        let Some(gpu) = blam_render::harness::device::gpu_for("level_shot") else { return };
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        // `BABOON_LEVEL_FIRST=<game id>:<scenario path>`: that level loaded,
        // drawn from its starting camera through the same caches and
        // dropped before the shot's level loads, as the app opens one level
        // after another (H2-ZANZ: a key naming a freed image's address must
        // not hand the next level that image's texture).
        if let Ok(first) = std::env::var("BABOON_LEVEL_FIRST") {
            use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
            let (first_game, first_scenario) = first.split_once(':').expect("BABOON_LEVEL_FIRST=<game id>:<scenario path>");
            let first_game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == first_game).expect("a game id such as Halo2");
            let request = LevelRequest {
                tags_root: crate::core::test_kits::kit_tags(first_game),
                kit_root: None,
                game: first_game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: first_scenario.to_owned(),
                document: None,
                selection: None,
            };
            let first_loaded = load_level(request).expect("the first level loads");
            let first_camera = first_loaded.start_camera();
            let mut first_state = CameraClusterState::default();
            let first_visible = visible_level_layered(&first_loaded.level, &first_loaded.scene, &first_camera, size, false, &mut first_state, LevelLayers::ALL_ON);
            advance_level(&first_loaded.scene, &first_camera, size, LevelMoment::still(0.0));
            let first_timed = scene_at(&first_loaded.scene.scene, 0.0);
            let first_frame = layered_frame(&first_loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let first_targets = SceneTargets::new(gpu, size);
            let first_stats = draw_until_ready(gpu, &first_frame, &first_timed, &first_visible.visible, &mut caches, &first_camera.view(size), &first_targets);
            println!("first level {first}: {} draws, {} textures cached", first_stats.draws, caches.textures.store.len());
            drop(first_loaded);
        }
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            // `BABOON_LEVEL_BSP=<i>`: that BSP alone (the panel's "BSP i"),
            // else `BABOON_LEVEL_ZONE_SET=<i>`: that zone set (the panel's
            // "Zone set i"), else the initial selection.
            selection: std::env::var("BABOON_LEVEL_BSP")
                .ok()
                .map(|i| blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(i.trim().parse().expect("BABOON_LEVEL_BSP: a BSP index")))
                .or_else(|| {
                    std::env::var("BABOON_LEVEL_ZONE_SET")
                        .ok()
                        .map(|i| blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(i.trim().parse().expect("BABOON_LEVEL_ZONE_SET: a zone set index")))
                }),
        };
        // `BABOON_LEVEL_NOT_AUTOMATICALLY=1`: Sapien's `not automatically`
        // option (scripted placements created too, the menus' flag).
        let not_automatically = std::env::var("BABOON_LEVEL_NOT_AUTOMATICALLY").is_ok_and(|v| v == "1");
        let creation = blam_sim::objects::object_placement::CreationOptions { not_automatically, ..Default::default() };
        let loaded = crate::app::model_preview::next::level::load::load_level_with(request, &creation).expect("the level loads");
        let mut camera = loaded.start_camera();
        if let Ok(spec) = std::env::var("BABOON_LEVEL_CAMERA") {
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
            camera.position.x = v[0];
            camera.position.y = v[1];
            camera.position.z = v[2];
            camera.yaw = v[3];
            camera.pitch = v[4];
        }
        // `BABOON_LEVEL_GAME_FOV=1`: the app's field of view for the game
        // (the Camera card's default), not the free camera's 70°.
        if std::env::var("BABOON_LEVEL_GAME_FOV").is_ok_and(|v| v == "1") {
            camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, size);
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
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, all, &mut state, layers);
        // `BABOON_LEVEL_PARTITION=<instance>`: the object partition of that
        // instance's object (every instance sharing its pick), its location
        // and the clusters that list it, and whether each was drawn.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_PARTITION") {
            let wanted: usize = spec.trim().parse().expect("BABOON_LEVEL_PARTITION: an instance index");
            let scene = &loaded.scene.scene;
            let pick = scene.instances[wanted].pick;
            let partition = loaded.scene.walk.objects(&loaded.level, scene);
            println!("partition: {} objects, {} outside, {} overflowed", partition.objects, partition.outside, partition.overflowed);
            for (i, instance) in scene.instances.iter().enumerate().filter(|(i, inst)| *i == wanted || inst.pick == pick) {
                let listed: Vec<u16> = partition.clusters.iter().filter(|(_, l)| l.contains(&(i as u32))).map(|(k, _)| k.1).collect();
                println!(
                    "partition instance {i}: tags {:?} cluster {:?} pick {:?} sphere {:?} location {:?} listed in {listed:?} drawn {}",
                    instance.tags,
                    instance.cluster,
                    instance.pick,
                    instance_sphere(scene, i as u32),
                    partition.location.get(&(i as u32)),
                    visible.visible.instances.iter().any(|(v, _)| *v as usize == i)
                );
            }
        }
        let time: f32 = std::env::var("BABOON_LEVEL_TIME").ok().map_or(0.0, |t| t.trim().parse().expect("BABOON_LEVEL_TIME: seconds"));
        advance_level(&loaded.scene, &camera, size, LevelMoment::still(time));
        let timed = scene_at(&loaded.scene.scene, time);
        println!("time {time} s");
        let build_frame = || {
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
            // `BABOON_LEVEL_COPY_FROM=<n>`: Halo 3's albedo copy reads frame
            // target `n` instead (1: the normal target), so with the lit
            // stages dropped the shot shows that target.
            if let Ok(n) = std::env::var("BABOON_LEVEL_COPY_FROM") {
                let n: u32 = n.trim().parse().expect("BABOON_LEVEL_COPY_FROM: a frame target index");
                for stage in frame.stages.iter_mut().filter(|s| s.name == crate::app::model_preview::next::games::halo3::level_frame::ALBEDO_COPY) {
                    stage.targets.inputs = vec![blam_render::render::TargetRef::Frame(n)];
                }
            }
            frame
        };
        let mut frame = build_frame();
        for stage in &frame.stages {
            println!("stage {:?} {:?} tags {:?} entry {:?}", stage.name, stage.kind, stage.select.tags, stage.entry.0);
        }
        let sky = visible.visible.instances.iter().filter(|(i, _)| loaded.scene.scene.instances[*i as usize].tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)).count();
        let skies = loaded.scene.scene.instances.iter().filter(|i| i.tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)).count();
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
            for (i, inst) in loaded.scene.scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(blam_render::render::render_instance::DrawableTags::SKY)) {
                println!("  sky instance {i}: tags {:?}, visible {}", inst.tags, visible.visible.instances.iter().any(|(v, _)| *v as usize == i));
            }
        }
        let mut picked_nearest: Option<(f32, u32, u32, [u32; 3])> = None;
        // F15-STRIP diagnostic: `BABOON_LEVEL_PICK=px,py` lists every
        // triangle the pixel's ray meets (nearest first) with its mesh part
        // and material.
        if let Ok(spec) = std::env::var("BABOON_LEVEL_PICK") {
            use crate::app::model_preview::next::level::picking::ray_triangle;
            use crate::app::model_preview::next::level::scene_build::mesh_vertex_position;
            use blam_sim::math::bounds::transform_point;
            let v: Vec<f32> = spec.split(',').map(|n| n.trim().parse().expect("a number")).collect();
            let ndc = [(v[0] + 0.5) / size[0] as f32 * 2.0 - 1.0, 1.0 - (v[1] + 0.5) / size[1] as f32 * 2.0];
            let (o, d) = camera_ray(&camera, size, ndc);
            let scene = &loaded.scene.scene;
            let mut hits = Vec::new();
            // `BABOON_LEVEL_PICK_ALL=1`: every instance of the scene, drawn
            // or not (REACH-REGRESS: what the walk left out).
            let candidates: Vec<u32> =
                if std::env::var("BABOON_LEVEL_PICK_ALL").is_ok_and(|v| v == "1") { (0..scene.instances.len() as u32).collect() } else { visible.instance_indices() };
            for &i in &candidates {
                let instance = &scene.instances[i as usize];
                let desc = &scene.meshes[instance.mesh.0 as usize].desc;
                if desc.stream_instances().is_some() {
                    continue;
                }
                for (p, part) in desc.parts.iter().enumerate() {
                    let start = part.index_start as usize;
                    let end = (start + part.index_count as usize).min(desc.indices.len());
                    for (t, tri) in desc.indices.get(start..end).unwrap_or(&[]).as_chunks::<3>().0.iter().enumerate() {
                        let c: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&instance.transform, mesh_vertex_position(desc, tri[k] as usize)));
                        let Some(dist) = ray_triangle(o, d, c) else { continue };
                        let e1 = [c[1][0] - c[0][0], c[1][1] - c[0][1], c[1][2] - c[0][2]];
                        let e2 = [c[2][0] - c[0][0], c[2][1] - c[0][1], c[2][2] - c[0][2]];
                        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
                        let facing = (n[0] * d[0] + n[1] * d[1] + n[2] * d[2]) / l;
                        let origin = loaded.scene.origins.get(i as usize).copied();
                        let path = loaded.scene.halo3.as_ref().and_then(|h| h.material_origin.get(part.material.0 as usize).copied()).and_then(|(bsp, local)| {
                            loaded.level.bsps.iter().find(|b| b.index == bsp).and_then(|b| b.structure.materials.get(usize::from(local))).map(|m| m.path.clone())
                        });
                        if picked_nearest.is_none_or(|(d, _, _, _)| dist < d) {
                            picked_nearest = Some((dist, i, p as u32, *tri));
                        }
                        // H3-RECT: `BABOON_LEVEL_PICK_VERTS=1` adds each
                        // vertex's whole record (as f32s) and the instance's
                        // lighting.
                        let records = if std::env::var("BABOON_LEVEL_PICK_VERTS").is_ok_and(|v| v == "1") {
                            let stride = desc.layout.stride as usize;
                            let floats = |v: u32| -> Vec<f32> {
                                desc.vertices.get(v as usize * stride..(v as usize + 1) * stride).unwrap_or(&[]).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
                            };
                            format!(" lighting {:?} stride {stride} records {:?}", instance.lighting, tri.map(floats))
                        } else {
                            String::new()
                        };
                        // REACH-REGRESS: the instance's fade rule and the
                        // alpha the visible set carries for it.
                        let shown = visible.visible.instances.iter().find(|(v, _)| *v == i).map(|(_, a)| *a);
                        hits.push((
                            dist,
                            format!(
                                "inst {i} {origin:?} tags {:?} part {p} kind {:?} tri {t} n·d {facing:.3} mat {:?} {path:?} fade {:?} alpha here {:?} cluster {:?} visible alpha {shown:?} verts {c:?}{records}",
                                instance.tags,
                                part.kind,
                                part.material,
                                instance.fade,
                                blam_render::render::render_visibility::instance_sphere(scene, i).map(|sphere| instance.fade.alpha(&camera.view(size), &sphere)),
                                instance.cluster
                            ),
                        ));
                    }
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (dist, line) in hits.iter().take(12) {
                println!("hit {dist:.5}: {line}");
            }
        }
        let view = camera.view(size);
        // F18 diagnostic: the picked part's Halo 4 lit pass as the executor
        // draws it: the instance's lighting, each texture binding's key, the
        // block's lighting members; `BABOON_LEVEL_PICK_DUMP=<dir>` writes the
        // pass's stages there.
        if let Some((_, instance, part, _)) = picked_nearest {
            use crate::app::model_preview::next::games::{halo3, halo4};
            use halo4::decals::{H4_DECAL_ALBEDO, H4_DECAL_LIT};
            if loaded.scene.halo4.is_some() {
                let entries = [
                    (halo4::level_frame::ALBEDO, "albedo"),
                    (halo4::level_frame::STATIC_LIGHTING, "static lighting"),
                    (halo4::level_frame::TRANSPARENT, "transparents"),
                    (H4_DECAL_ALBEDO, "decals"),
                    (H4_DECAL_LIT, "decals post lighting"),
                ];
                pick_lit_pass(&loaded.scene.scene, &view, instance, part, &entries);
            } else if loaded.scene.halo3.is_some() {
                // BRIGHT (f16): a Halo 3 part's albedo and lit passes.
                let entries = [
                    (halo3::level_frame::ALBEDO, "halo3 albedo"),
                    (halo3::level_frame::STATIC_LIGHTING, "halo3 static lighting"),
                    (halo3::level_frame::TRANSPARENT, halo3::level_frame::TRANSPARENTS_STAGE),
                ];
                pick_lit_pass(&loaded.scene.scene, &view, instance, part, &entries);
            }
        }
        let targets = SceneTargets::new(gpu, size);
        // Halo 3's auto exposure, settled as an unchanging view converges
        // (`ExposureMeter::settle`); `BABOON_LEVEL_EXPOSURE=start` holds the
        // starting target instead, the picture before metering.
        if let Some(halo3) = &loaded.scene.halo3
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = halo3.state.view().camera_fx.stops();
            let settled = halo3.state.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = crate::app::model_preview::next::games::halo3::exposure::read_exposure(gpu, &mut caches, &frame, size);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}");
            frame = build_frame();
        }
        // Reach's, the same way (`ReachPart::settle_exposure`).
        if let Some(reach) = &loaded.scene.reach
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = reach.view_camera_fx().stops();
            let settled = reach.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = crate::app::model_preview::next::games::halo3::exposure::read_exposure(gpu, &mut caches, &frame, size);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}");
            frame = build_frame();
        }
        // Halo 4's and H2AMP's (`Halo4Part::settle_exposure`, H4-EXPOSURE).
        if let Some(halo4) = &loaded.scene.halo4
            && std::env::var("BABOON_LEVEL_EXPOSURE").map_or(true, |v| v != "start")
        {
            let start = halo4.lighting.exposure.stops();
            let settled = halo4.settle_exposure(|e| {
                let frame = build_frame();
                draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
                let measured = crate::app::model_preview::next::games::halo3::exposure::read_exposure(gpu, &mut caches, &frame, size);
                println!("exposure: drawn at {e:.3} stops, the surface reads {measured:?}");
                measured
            });
            println!("exposure: starting {start:.3} stops, settled {settled:?}, view {:.3}", halo4.lighting.exposure.stops());
            frame = build_frame();
        }
        let mut stats = Default::default();
        for _ in 0..60 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot") });
            // The placed cloth at the shot's moment (`advance_level`).
            loaded.scene.cloth.write(gpu, &mut caches.meshes, &timed);
            stats = run_frame(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        println!("{} draws, {} waiting, {} failed, {} without pass, {} missing textures, errors {:?}", stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.missing_textures, stats.errors);
        // Issue 18: what the frame binds against the device's buffer limits.
        println!(
            "uniforms: binding {} bytes (device {}), {} bytes a frame; records {} bytes (storage binding {}); {} bind groups refused",
            caches.meshes.frame.uniforms.binding_size(),
            gpu.limits.max_uniform_buffer_binding_size,
            stats.uniform_bytes,
            stats.record_bytes,
            gpu.limits.max_storage_buffer_binding_size,
            stats.bind_groups_refused
        );
        // H4-VALHALLA diagnostic: `BABOON_LEVEL_PICK_TERMS=1` with
        // `BABOON_LEVEL_PICK=px,py`: the picked pixel's value in the scene's
        // HDR target and in every frame target (albedo, normal, shadow
        // mask, …), and for a per-vertex lit Halo 4 instance the per-vertex
        // AO texels its triangle's vertices fetch
        // (`sample_lightprobe_texture_565_ao_vs`: texel `offset + index`,
        // `(i % 1024, i / 1024)`; x the sun scalar, y the visibility (× 2 in
        // the shader), z the AO) with the range over its whole mesh: the
        // terms of the lit sum, told apart.
        if std::env::var("BABOON_LEVEL_PICK_TERMS").is_ok_and(|v| v == "1")
            && let Ok(spec) = std::env::var("BABOON_LEVEL_PICK")
        {
            pick_terms(gpu, &mut caches, &frame, &targets, size, &spec, &loaded, &view, &camera, picked_nearest.map(|(_, i, p, tri)| (i, p, tri)), game);
        }
        // F15 H2-BRIDGE diagnostic: `BABOON_LEVEL_TEXELS=x,y[;x,y…]` prints
        // each pixel's texel in the HDR and LDR targets and in every frame
        // target of the frame's size (rows as the targets store them).
        if let Ok(spec) = std::env::var("BABOON_LEVEL_TEXELS") {
            use blam_tags::math::half_to_f32;
            use blam_render::rasterizer::rasterizer_readback::read_back;
            let pixels: Vec<[u32; 2]> = spec
                .split(';')
                .map(|p| {
                    let v: Vec<u32> = p.split(',').map(|n| n.trim().parse().expect("BABOON_LEVEL_TEXELS: x,y")).collect();
                    [v[0], v[1]]
                })
                .collect();
            let texels = |format: wgpu::TextureFormat, texture: &wgpu::Texture| -> Option<Vec<f32>> {
                Some(match format {
                    wgpu::TextureFormat::Rgba16Float => read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0).as_chunks::<2>().0.iter().map(|b| half_to_f32(u16::from_le_bytes(*b))).collect(),
                    wgpu::TextureFormat::Rgba32Float => read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
                    wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0).iter().map(|&b| f32::from(b) / 255.0).collect(),
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => read_back(gpu, texture, wgpu::TextureAspect::All, 0, 0).as_chunks::<4>().0.iter().flat_map(|b| [b[2], b[1], b[0], b[3]]).map(|b| f32::from(b) / 255.0).collect(),
                    _ => return None,
                })
            };
            let report = |name: &str, format: wgpu::TextureFormat, texture: &wgpu::Texture| {
                let Some(all) = texels(format, texture) else {
                    println!("texels {name}: format {format:?} not read");
                    return;
                };
                let width = texture.width();
                for [x, y] in &pixels {
                    let at = (*y * width + *x) as usize * 4;
                    println!("texel {name} ({format:?}) at ({x}, {y}): {:?}", all.get(at..at + 4));
                }
            };
            report("scene hdr", targets.hdr.texture.format(), &targets.hdr.texture);
            report("scene ldr", targets.ldr.texture.format(), &targets.ldr.texture);
            let ordinals = frame.target_ordinals(size);
            for (target, ordinal) in frame.targets.iter().zip(ordinals) {
                let extent = target.size_at(size);
                if extent != size {
                    continue;
                }
                let texture = caches.meshes.frame.target_nth(gpu, target.format, extent, ordinal);
                report(target.name, target.format, &texture.texture);
            }
        }
        // H3-RECT diagnostic: `BABOON_LEVEL_NONFINITE=1` scans the HDR
        // target and the frame's float targets for non-finite texels (a
        // NaN or infinity the bloom spreads into a block-edged rectangle).
        if std::env::var("BABOON_LEVEL_NONFINITE").is_ok_and(|v| v == "1") {
            use blam_tags::math::half_to_f32;
            use blam_render::rasterizer::rasterizer_readback::read_back;
            use blam_render::rasterizer::rasterizer_readback::read_back_rgba16f;
            let scan = |name: &str, texels: &[f32], width: u32| {
                let mut count = 0usize;
                let mut bbox = [u32::MAX, u32::MAX, 0, 0];
                let mut max = 0f32;
                for (i, px) in texels.as_chunks::<4>().0.iter().enumerate() {
                    if px.iter().any(|v| !v.is_finite()) {
                        let (x, y) = (i as u32 % width, i as u32 / width);
                        if count < 8 {
                            println!("  {name}: non-finite {px:?} at ({x}, {y})");
                        }
                        count += 1;
                        bbox = [bbox[0].min(x), bbox[1].min(y), bbox[2].max(x), bbox[3].max(y)];
                    } else {
                        max = max.max(px[0].max(px[1]).max(px[2]));
                    }
                }
                println!("non-finite {name}: {count} texels, bbox {bbox:?}, largest finite {max}");
            };
            let hdr: Vec<f32> = read_back_rgba16f(gpu, &targets.hdr).into_iter().map(half_to_f32).collect();
            scan("scene hdr", &hdr, targets.size[0]);
            let ordinals = frame.target_ordinals(size);
            for (target, ordinal) in frame.targets.iter().zip(ordinals) {
                let extent = target.size_at(size);
                let texture = caches.meshes.frame.target_nth(gpu, target.format, extent, ordinal);
                let texels: Vec<f32> = match target.format {
                    wgpu::TextureFormat::Rgba16Float => read_back_rgba16f(gpu, &texture).into_iter().map(half_to_f32).collect(),
                    wgpu::TextureFormat::Rgba32Float => read_back(gpu, &texture.texture, wgpu::TextureAspect::All, 0, 0).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
                    _ => continue,
                };
                scan(target.name, &texels, extent[0]);
            }
            // `BABOON_LEVEL_INSPECT=<bsp>:<instance>`: that instance's
            // lightmap record and its lighting data's non-finite values.
            if let Ok(spec) = std::env::var("BABOON_LEVEL_INSPECT") {
                let (b, i) = spec.split_once(':').expect("BABOON_LEVEL_INSPECT=<bsp>:<instance>");
                let (b, i): (u8, usize) = (b.trim().parse().expect("a BSP"), i.trim().parse().expect("an instance"));
                let bsp = loaded.level.bsps.iter().find(|x| x.index == b).expect("the BSP");
                let lightmap = bsp.lightmap.as_ref().expect("a lightmap");
                let record = lightmap.instances.get(i);
                println!("inspect {b}:{i}: record {record:?}");
                if let Some(block) = record.and_then(|r| r.pervertex_block).and_then(|k| lightmap.per_vertex.get(usize::from(k))) {
                    let values: Vec<f32> = block.halves.iter().map(|&h| half_to_f32(h)).collect();
                    let bad = values.iter().filter(|v| !v.is_finite()).count();
                    let max = values.iter().filter(|v| v.is_finite()).fold(0f32, |m, v| m.max(v.abs()));
                    println!("  per-vertex block: {} halves, stride {}, {bad} non-finite, largest |v| {max}", values.len(), block.stride);
                }
                if let Some(probe) = record.and_then(|r| r.probe_block).and_then(|k| lightmap.probes.get(usize::from(k))) {
                    println!("  probe {probe:?}");
                }
            }
        }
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
            let mut provider = crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root());
            let table = ClusterPaletteTable::read(&loaded.level, Some(&mut provider as &blam_sim::tag_files::BackendTags));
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
                    kit_root: None,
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
            use blam_sim::scenario::scenario_subjects::SubjectRef;
            use blam_render::render::render_instance::PickId;
            use blam_render::render::render_debug::OverlayRenderer;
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
            use blam_sim::scenario::scenario_subjects::SubjectRef;
            use crate::app::model_preview::next::overlay::{OverlayOut, grid, objects, ruler};
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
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
                        let (origin, direction) = camera_ray(&camera, size, [0.0, 0.0]);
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
            let input = OverlayInput { lines: out.lines, see_through: !keys.contains(&"opaque"), ..OverlayInput::default() };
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
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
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
                    crate::core::source::store::loose_tags(&crate::core::test_kits::kit_tags(game), game, &crate::core::bundled::locate_definitions_root())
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
                    subjects: None,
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
                let input = OverlayInput { lines: out.lines, see_through: state.see_through, ..OverlayInput::default() };
                let renderer = OverlayRenderer::new(gpu, targets.depth.format);
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot P2-A overlay") });
                renderer.draw(gpu, &mut encoder, &targets, &view, &input);
                gpu.queue.submit([encoder.finish()]);
            }
        }
        // Sapien's automatic wireframe with the camera outside the BSP
        // (`overlay::outside_bsp`), as the app draws it; no toggle in
        // Sapien, so on unless `BABOON_LEVEL_OUTSIDE_BSP=0`.
        if std::env::var("BABOON_LEVEL_OUTSIDE_BSP").as_deref() != Ok("0") {
            use crate::app::model_preview::next::overlay::outside_bsp;
            use blam_render::render::render_debug::OverlayInput;
            use blam_render::render::render_debug::OverlayRenderer;
            let eye = [camera.position.x, camera.position.y, camera.position.z];
            let lost = outside_bsp::camera_lost(&loaded.level, eye);
            println!("outside BSP: camera {}", if lost { "lost (no cluster): wireframe drawn" } else { "in the level" });
            if lost {
                let bounds = outside_bsp::level_world_bounds(&loaded.level, &loaded.source);
                let out = outside_bsp::compose(&outside_bsp::geometry_out(&loaded.level), bounds.as_ref());
                println!("outside BSP: {} edges, {} invisible-surface triangles, world bounds {bounds:?}", out.lines.len(), out.lines.triangles.len() / 3);
                let input = OverlayInput { lines: out.lines, see_through: false, ..OverlayInput::default() };
                let renderer = OverlayRenderer::new(gpu, targets.depth.format);
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level shot outside BSP") });
                renderer.draw(gpu, &mut encoder, &targets, &view, &input);
                gpu.queue.submit([encoder.finish()]);
            }
        }
        let pixels = as_shown(read_back_rgba8(gpu, &targets.ldr));
        let row = size[0] as usize * 4;
        let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
        image::RgbaImage::from_raw(size[0], size[1], upright).expect("a whole picture").save(&out).expect("the PNG saves");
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
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";

    /// `loaded` from `camera` at the still `time`, the visible instances
    /// `keep` keeps, drawn until every pipeline is built.
    fn shoot_at(loaded: &LoadedLevel, gpu: &blam_render::rasterizer::Gpu, caches: &mut ResourceCaches, camera: &FlyingCamera, time: f32, keep: &dyn Fn(u32) -> bool) -> Vec<u8> {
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
        let Some(gpu) = blam_render::harness::device::gpu_for("riverworld_water_moves_with_the_level_clock") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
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
        let camera_at = |at: [f32; 3]| FlyingCamera { position: engine_point([at[0] - 6.0, at[1], at[2] + 1.5]), yaw: 0.0, pitch: -0.24, fov_y: 1.2, speed: 1.0 };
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

    /// The mean luma difference of two pictures.
    fn mean_luma_change(a: &[u8], b: &[u8]) -> f32 {
        let luma = |p: &[u8; 4]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
        let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        a.iter().zip(b).map(|(x, y)| (luma(x) - luma(y)).abs()).sum::<f32>() / a.len().max(1) as f32
    }

    /// The user's ca_sanctuary view (cluster 9 of bsp01): the wet rocks
    /// (`ca_sanctuary_rockflat_water`, `srf_pbr_rock_world_grime_up_vrough_
    /// water`) scroll a water normal map along their second UV (`uv2 =
    /// texcoord.zw`, `offset v` over a 1 s period). With the raw `texcoord1`
    /// at `TEXCOORD5` the ripples vary over the rock and two frames 1/30 s
    /// apart barely differ. The control, the same level built with the
    /// second UV zero (as before), reads one texel of the wave map over the
    /// whole rock, which pulses as it scrolls: the user's flicker.
    #[test]
    fn sanctuary_wet_rocks_do_not_flicker_on_their_second_uv() {
        use crate::app::model_preview::next::games::halo4::object_frame::second_uv_control;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2Amp);
        let file = tags.join("levels/sway/ca_sanctuary/ca_sanctuary.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("sanctuary_wet_rocks_do_not_flicker_on_their_second_uv") else { return };
        let load = |zero: bool| {
            second_uv_control::set_zero(zero);
            let loaded = load_level(LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo2Amp,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "levels\\sway\\ca_sanctuary\\ca_sanctuary".to_owned(),
                document: None,
                selection: None,
            });
            second_uv_control::set_zero(false);
            loaded.expect("ca_sanctuary loads")
        };
        let change = |loaded: &LoadedLevel| {
            let mut camera = loaded.start_camera();
            camera.position = engine_point([2.39, -6.18, 8.29]);
            (camera.yaw, camera.pitch) = (0.15, 0.35);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let all = |_: u32| true;
            // Two pairs of frames 1/30 s apart, the worst kept.
            [(1.0333, 1.0667), (1.5, 1.5333)]
                .into_iter()
                .map(|(a, b)| mean_luma_change(&shoot_at(loaded, gpu, &mut caches, &camera, a, &all), &shoot_at(loaded, gpu, &mut caches, &camera, b, &all)))
                .fold(0.0_f32, f32::max)
        };
        let fixed = change(&load(false));
        let control = change(&load(true));
        println!("ca_sanctuary: mean luma change over 1/30 s {fixed:.2} with the second UV, {control:.2} with it zero");
        // Measured on 14:26: 0.50 with the second UV, 6.33 with it zero.
        assert!(control > 5.0 * fixed, "control: the zero second UV must pulse far more ({control:.2} against {fixed:.2})");
        assert!(fixed < 1.0, "the wet rocks still flicker ({fixed:.2})");
    }
}

/// H2-WHITE: every game's level still at its start camera, as the app shows
/// it, has a sane luminance histogram (neither blown out nor blank).
#[cfg(test)]
mod start_stills {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [640, 360];

    /// Rec. 601 luma of each pixel of `rgba`, composited over white by its
    /// own alpha (what a viewer that honours alpha shows; opaque pixels are
    /// themselves).
    fn luma_over_white(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                let c = |v: u8| f32::from(v) * a + 255.0 * (1.0 - a);
                (0.299 * c(p[0]) + 0.587 * c(p[1]) + 0.114 * c(p[2])).round() as u8
            })
            .collect()
    }

    /// The histogram's verdict: `Ok(mean)` when under a quarter of the
    /// pixels are saturated (luma ≥ 250), the mean is under 230 and above
    /// 1 (some picture), else why not.
    fn sane(luma: &[u8]) -> Result<f32, String> {
        let mean = luma.iter().map(|&l| f32::from(l)).sum::<f32>() / luma.len() as f32;
        let saturated = luma.iter().filter(|&&l| l >= 250).count() as f32 / luma.len() as f32;
        if saturated >= 0.25 || mean >= 230.0 {
            return Err(format!("saturated: {:.0}% of pixels at luma ≥ 250, mean {mean:.1}", saturated * 100.0));
        }
        if mean <= 1.0 {
            return Err(format!("blank: mean {mean:.2}"));
        }
        Ok(mean)
    }

    /// The level's start still, every layer on (the app's default), read back
    /// raw (the frame's own alpha kept).
    fn start_still(game: GameId, scenario: &str, gpu: &blam_render::rasterizer::Gpu) -> Vec<u8> {
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
        let camera = loaded.start_camera();
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
        assert_eq!(stats.draws_waiting, 0, "{scenario}: every draw ready");
        read_back_rgba8(gpu, &targets.ldr)
    }

    /// Halo 2's 03a and 06a, CE's a30, Halo 3's guardian, Reach's
    /// 30_settlement, Halo 4's z11_valhalla and H2AMP's ca_relic: each start still, as the app
    /// shows it ([`as_shown`]: opaque), is neither saturated nor blank.
    /// Controls: an all-white picture fails the check; and Halo 2's raw still,
    /// its frame alpha kept (0 after its post) and composited over white as
    /// a viewer does, saturates: the "all white" stills H2-FX-AUDIT saw.
    #[test]
    fn level_start_stills_are_not_saturated() {
        assert!(sane(&vec![255u8; 1000]).is_err(), "control: a white picture fails");
        assert!(sane(&vec![0u8; 1000]).is_err(), "control: a black picture fails");
        let Some(gpu) = blam_render::harness::device::gpu_for("level_start_stills_are_not_saturated") else { return };
        let levels = [
            (GameId::Halo2, "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa"),
            (GameId::Halo2, "scenarios\\solo\\06a_sentinelwalls\\06a_sentinelwalls"),
            (GameId::HaloCe, "levels\\a30\\a30"),
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
            (GameId::Halo2Amp, "levels\\sway\\ca_relic\\ca_relic"),
        ];
        let mut failures = Vec::new();
        for (game, scenario) in levels {
            let file = crate::core::test_kits::kit_tags(game).join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("the kit"), &file);
                continue;
            }
            let raw = start_still(game, scenario, gpu);
            let shown = sane(&luma_over_white(&as_shown(raw.clone())));
            let over_white = sane(&luma_over_white(&raw));
            println!("{game:?} {scenario}: as shown {shown:?}; raw alpha over white {over_white:?}");
            if let Err(why) = shown {
                failures.push(format!("{scenario}: {why}"));
            }
            if game == GameId::Halo2 {
                assert!(over_white.is_err(), "control: {scenario}'s raw still over white saturates (its post leaves alpha 0)");
            }
        }
        assert!(failures.is_empty(), "start stills not sane: {failures:#?}");
    }

    /// ca_zanzibar from the user's Sapien camera, (-16.24, -4.85, 6.37), at
    /// the game's field of view, upright as the app shows it.
    fn zanzibar_from_sapiens_camera(gpu: &blam_render::rasterizer::Gpu, loaded: &crate::app::model_preview::next::level::load::LoadedLevel, yaw: f32, pitch: f32) -> Vec<[f32; 3]> {
        let mut camera = loaded.start_camera();
        (camera.position.x, camera.position.y, camera.position.z) = (-16.24, -4.85, 6.37);
        (camera.yaw, camera.pitch) = (yaw, pitch);
        camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo2Amp), None, SIZE);
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
        assert_eq!(stats.draws_waiting, 0, "every draw ready");
        let raw = read_back_rgba8(gpu, &targets.ldr);
        // The read-back is bottom-up; turn it upright.
        raw.as_chunks::<{ SIZE[0] as usize * 4 }>().0.iter().rev().flat_map(|row| row.as_chunks::<4>().0.iter().map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])])).collect()
    }

    /// Mean RGB and luma spread of the rows `rows` (fractions of the height,
    /// top down) of an upright picture from [`zanzibar_from_sapiens_camera`].
    fn band(pixels: &[[f32; 3]], rows: std::ops::Range<f32>) -> ([f32; 3], f32) {
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let picked: Vec<[f32; 3]> = pixels.chunks_exact(w).enumerate().filter(|(y, _)| rows.contains(&(*y as f32 / h as f32))).flat_map(|(_, row)| row.iter().copied()).collect();
        let n = picked.len() as f32;
        let mean = [0, 1, 2].map(|k| picked.iter().map(|p| p[k]).sum::<f32>() / n);
        let luma = |p: &[f32; 3]| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
        let m = picked.iter().map(luma).sum::<f32>() / n;
        let spread = (picked.iter().map(|p| (luma(p) - m).powi(2)).sum::<f32>() / n).sqrt();
        (mean, spread)
    }

    /// H2A-SKY: the user's H2A Sapien shots of ca_zanzibar from (-16.24,
    /// -4.85, 6.37) show a blue sky with crisp clouds away from the sun and a
    /// warm glow only around it. Baboon's sky was washed flat grey-orange. The
    /// cause was the fog light at `tint color intensity` (200) × tint; MCC
    /// adds the plain tint (H2AMP Sapien `sub_140C07A80`, blam-sim
    /// `the_fog_light_colour_is_the_tint`). Away from the sun (yaw 312°,
    /// opposite the fog light's 132°) the sky band must read blue and keep
    /// its cloud detail. The control is the view into the sun (yaw 132°,
    /// pitch 20°): the fog light still glows there, so that band is warmer
    /// than the blue one.
    #[test]
    #[ignore = "open (H2A-SKY): Baboon's fog chain matches MCC's, read stage by stage, yet Sapien shows far less fog; see todo/scenario-preview/briefs/notes-f15-h2asky.md"]
    fn ca_zanzibar_sky_reads_blue_away_from_the_sun() {
        let scenario = "levels\\sway\\ca_zanzibar\\ca_zanzibar";
        let file = crate::core::test_kits::kit_tags(GameId::Halo2Amp).join("levels/sway/ca_zanzibar/ca_zanzibar.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("ca_zanzibar_sky_reads_blue_away_from_the_sun") else { return };
        let loaded = load_level(LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo2Amp),
            kit_root: None,
            game: GameId::Halo2Amp,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        })
        .expect("ca_zanzibar loads");
        let away = zanzibar_from_sapiens_camera(gpu, &loaded, 312f32.to_radians(), 0.35);
        let toward = zanzibar_from_sapiens_camera(gpu, &loaded, 132f32.to_radians(), 20f32.to_radians());
        let (sky, spread) = band(&away, 0.0..0.35);
        let (sun, _) = band(&toward, 0.3..0.7);
        println!("away from the sun: sky mean {sky:?}, luma spread {spread:.1}; toward it: {sun:?}");
        assert!(sky[2] > sky[0] + 10.0, "the sky away from the sun is not blue: {sky:?}");
        assert!(spread > 4.0, "the sky away from the sun is flat (no cloud detail): spread {spread:.1}");
        assert!(sun[0] - sun[2] > sky[0] - sky[2] + 10.0, "control: the fog light's glow is gone ({sun:?} against {sky:?})");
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
        use blam_render::render::render_instance::PickId;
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
        let camera = FlyingCamera { position: engine_point([1.0, 2.0, 3.0]), yaw: 0.8, pitch: -0.3, fov_y: 1.0, speed: 1.0 };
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
    fn unit_mesh() -> blam_render::render::render_mesh::MeshEntry {
        use blam_sim::math::bounds::Aabb;
        use blam_render::render::render_mesh::MeshDesc;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_mesh::VertexLayout;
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

    fn placed(at: [f32; 3], tags: DrawableTags, pick: blam_render::render::render_instance::PickId, cluster: Option<(u8, u16)>) -> blam_render::render::render_instance::Instance {
        use blam_sim::visibility::visibility_collection::FadeRange;
        use blam_render::render::render_instance::Instance;
        use blam_render::render::render_instance::InstanceLighting;
        use blam_render::render::render_mesh::MeshId;
        Instance {
            mesh: MeshId(0),
            transform: blam_sim::math::bounds::translation(at),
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
    /// the sky's and clustered structure are not objects, and an object's
    /// own location cluster does not keep it out.
    #[test]
    fn objects_join_every_cluster_their_sphere_reaches() {
        use blam_render::render::render_instance::PickId;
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
                placed([2.5, 0.0, 0.0], DrawableTags::STRUCTURE, PickId::object(4), Some((0, 2))),
                placed([2.5, 0.0, 0.0], object.union(DrawableTags::SKY), PickId::object(5), None),
                placed([12.5, 0.0, 0.0], object, PickId::object(6), Some((0, 12))), // 8: Halo 3's location cluster
            ],
            ..Scene::default()
        };
        let p = partition_objects(&build(PickId::object(1)), ObjectLocationRetry::SoftSurfaceSink, None, &strip_locate, &strip_reach);
        assert_eq!((p.objects, p.outside, p.overflowed), (5, 1, 0));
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
        // An object with its own location cluster (Deadlock's closed gate
        // in cluster 14) is listed wherever its sphere reaches, not only
        // there: 12.5 ± √3 is clusters 10 to 14.
        for cluster in 10..=14 {
            assert_eq!(listed(&p, cluster), vec![8], "cluster {cluster}");
        }
        assert!(listed(&p, 9).is_empty() && listed(&p, 15).is_empty());
        // Disagreeing twin: as two objects, the first box no longer reaches
        // cluster 8.
        let q = partition_objects(&build(PickId::object(9)), ObjectLocationRetry::SoftSurfaceSink, None, &strip_locate, &strip_reach);
        assert_eq!(q.objects, 6);
        assert_eq!(listed(&q, 8), vec![1]);
        assert_eq!(listed(&q, 0), vec![0]);
    }

    /// Halo 2 locates an object whose sphere centre is in no cluster from
    /// its position (cyclotron's elevator: the model's sphere centre sits
    /// under the shaft's floor, its origin in the shaft); the control, the
    /// soft-surface retry 0.2 up the centre, still finds nothing and lists
    /// the object nowhere.
    #[test]
    fn halo2_locates_an_object_from_its_position_when_its_centre_is_outside() {
        use blam_sim::math::bounds::Aabb;
        use blam_render::render::render_mesh::MeshDesc;
        use blam_render::render::render_mesh::MeshEntry;
        use blam_render::render::render_instance::PickId;
        use blam_render::render::render_mesh::VertexLayout;
        // A box 2 under its origin: centre z −2, radius √3.
        let sunk = MeshEntry {
            desc: MeshDesc {
                layout: VertexLayout::plain(),
                vertices: std::sync::Arc::from(vec![0u8; 32]),
                indices: std::sync::Arc::from(vec![0u32; 3]),
                parts: Vec::new(),
                streams: Vec::new(),
                bounds: Aabb { min: [-1.0, -1.0, -3.0], max: [1.0, 1.0, -1.0] },
            },
        };
        let scene = Scene { meshes: vec![sunk], instances: vec![placed([30.5, 0.0, 0.5], DrawableTags::OBJECT, PickId::object(0), None)], ..Scene::default() };
        assert!(strip_locate([30.5, 0.0, -1.5]).is_none() && strip_locate([30.5, 0.0, -1.3]).is_none(), "the centre and 0.2 above it are outside");
        let p = partition_objects(&scene, ObjectLocationRetry::Position, None, &strip_locate, &strip_reach);
        assert_eq!((p.objects, p.outside), (1, 0));
        assert_eq!(p.location.get(&0), Some(&ClusterReference { bsp: 0, cluster: 30 }));
        for cluster in 28..=32 {
            assert_eq!(listed(&p, cluster), vec![0], "cluster {cluster}");
        }
        let control = partition_objects(&scene, ObjectLocationRetry::SoftSurfaceSink, None, &strip_locate, &strip_reach);
        assert_eq!((control.objects, control.outside), (1, 1));
        assert!(control.clusters.is_empty());
        assert_eq!(ObjectLocationRetry::for_game(GameId::Halo2), ObjectLocationRetry::Position);
        assert_eq!(ObjectLocationRetry::for_game(GameId::Halo3), ObjectLocationRetry::SoftSurfaceSink);
    }

    #[test]
    fn an_object_touching_too_many_clusters_keeps_the_first_256() {
        use blam_render::render::render_instance::PickId;
        let scene = Scene { meshes: vec![unit_mesh()], instances: vec![placed([0.5, 0.0, 0.0], DrawableTags::OBJECT, PickId::object(0), None)], ..Scene::default() };
        let wide = |_: ClusterReference, _: [f32; 3], _: f32, max: usize| -> Vec<ClusterReference> {
            (0..1000u16).map(|cluster| ClusterReference { bsp: 0, cluster }).take(max).collect()
        };
        let p = partition_objects(&scene, ObjectLocationRetry::SoftSurfaceSink, None, &strip_locate, &wide);
        assert_eq!(p.overflowed, 1);
        assert_eq!(p.clusters.len(), MAXIMUM_CLUSTERS_PER_OBJECT);
        let narrow = partition_objects(&scene, ObjectLocationRetry::SoftSurfaceSink, None, &strip_locate, &strip_reach);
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
            cloth: Default::default(),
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
        use blam_render::render::render_instance::PickId;
        let g = door_tunnel();
        let scene = door_scene(Scene {
            meshes: vec![unit_mesh()],
            instances: vec![placed([5.5, 0.0, 0.0], DrawableTags::OBJECT, PickId::object(0), None)],
            ..Scene::default()
        });
        let locate = |p: [f32; 3]| (p[0] >= 0.0 && p[0] < 6.0).then(|| ClusterReference { bsp: 0, cluster: p[0].floor() as u16 });
        let partition = partition_objects(&scene.scene, ObjectLocationRetry::SoftSurfaceSink, None, &locate, &|start, c, r, max| structure_clusters_in_sphere(&g, start, engine_point(c), r, max));
        assert!(!listed(&partition, 5).is_empty() && listed(&partition, 2).is_empty(), "{:?}", partition.clusters);
        let camera = FlyingCamera { position: engine_point([0.5, 0.0, 0.0]), yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_2, speed: 1.0 };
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

/// F14-GLASS: riverworld's glass floor (the lower room under the gravity
/// lift, cluster 8's `glass_wall` part: material model `glass`, blend
/// `pre_multiplied_alpha`, part type `transparent`) reaches the sorted
/// transparents. `submit_visibility` (MCC `0x18068E860`) routes a structure
/// part by its render method's blend (`get_is_transparent`, `0x1806917C0`);
/// Halo 3 parts carry no `transparent` flag, so before the fix every blended
/// structure part was an opaque part with only a transparent pass and drew
/// in no stage. The pictures from the user's two cameras (above the glass
/// looking down, below it looking up) differ with the glass parts taken out
/// of their meshes, and one picture drawn twice agrees.
#[cfg(test)]
mod glass_floor {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use crate::app::model_preview::next::games::halo3::level_frame::{STATIC_LIGHTING, TRANSPARENT};
    use crate::app::model_preview::next::games::halo3::transparents::structure_transparents;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::app::model_preview::next::level::scene_build::mesh_vertex_position;
    use blam_sim::math::bounds::transform_point;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_render::rasterizer::ShaderId;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::SortLayer;
    use blam_render::render_methods::render_method_submit::DrawContext;
    use blam_render::render_methods::render_method_submit::EntryName;
    use blam_render::render_methods::render_method_submit::MaterialId;
    use blam_render::render::render_mesh::PartKind;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_render::render::render::vertex_kind;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";
    /// Riverworld's forerunner glass: `glass_wall`, `glass_wall_waterfallbase`
    /// and `glass_wall_lakebase` (one render method each, the same template).
    /// The glass over the lower room the cameras below look through is
    /// `glass_wall_waterfallbase` (cluster 16, z 2.38); `glass_wall` there is
    /// a thin frame at z 0.82, barely in either picture.
    const GLASS: &str = "levels\\multi\\riverworld\\shaders\\forerunner\\glass_wall";

    /// `scene` (a moment of `loaded`'s) from `camera`, every cluster
    /// visible, drawn until every pipeline is built.
    fn shoot(loaded: &LoadedLevel, scene: &Scene, gpu: &blam_render::rasterizer::Gpu, caches: &mut ResourceCaches, camera: &FlyingCamera) -> Vec<[u8; 4]> {
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, camera, SIZE, true, &mut walk);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
        let frame = loaded.scene.frame(DebugColour::Game);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut last = Vec::new();
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                let s = &shot.stats;
                println!(
                    "    drawn: {} draws, {} triangles, {} waiting, {} failed, {} without a pass, {} layout mismatches",
                    s.draws, s.triangles, s.draws_waiting, s.pipelines_failed, s.parts_without_pass, s.layout_mismatches
                );
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.as_chunks::<4>().0.to_vec()
    }

    /// Forwards a material, its blended passes drawn with `cull`.
    struct Culled {
        inner: Arc<dyn blam_render::render_methods::render_method_submit::MaterialPasses>,
        cull: blam_render::rasterizer::rasterizer_states::CullKey,
    }

    impl blam_render::render_methods::render_method_submit::MaterialPasses for Culled {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            let mut pass = self.inner.pass(entry, vertex)?;
            if entry == TRANSPARENT {
                pass.state.cull = self.cull;
            }
            Some(pass)
        }
        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            self.inner.textures(entry)
        }
        fn uniforms(&self, entry: EntryName) -> Vec<u8> {
            self.inner.uniforms(entry)
        }
        fn merges_instances(&self, entry: EntryName) -> bool {
            self.inner.merges_instances(entry)
        }
        fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
            self.inner.draw_block(entry, draw)
        }
        fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
            self.inner.stage(id)
        }
        fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
            self.inner.draw_textures(entry, draw)
        }
        fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
            self.inner.draw_uniforms(entry, draw)
        }
        fn sort_layer(&self) -> SortLayer {
            self.inner.sort_layer()
        }
    }

    /// `scene` with `glass`'s blended passes drawn with `cull`.
    fn glass_culled(scene: &Scene, glass: &[MaterialId], cull: blam_render::rasterizer::rasterizer_states::CullKey) -> Scene {
        let mut out = scene_at(scene, 0.0);
        for m in glass {
            let inner = Arc::clone(&out.materials[m.0 as usize].passes);
            out.materials[m.0 as usize] = MaterialEntry { passes: Arc::new(Culled { inner, cull }) };
        }
        out
    }

    /// The vertex normal of vertex `i` (after the position in every layout).
    fn vertex_normal(desc: &blam_render::render::render_mesh::MeshDesc, i: usize) -> [f32; 3] {
        let at = i * desc.layout.stride as usize + 12;
        std::array::from_fn(|k| f32::from_le_bytes(desc.vertices[at + 4 * k..at + 4 * k + 4].try_into().expect("four bytes")))
    }

    /// Riverworld's two-sided glass carries both faces in its mesh (every
    /// triangle twice, one copy per side, normals opposed), and the game
    /// culls back faces in the transparents (`c_transparency_renderer::render`,
    /// MCC `0x1802A92EC`: `D3D11_CULL_FRONT`, the opaque structure's
    /// `_cull_mode_cw`). Seen from above, the floor over the lower room
    /// (`glass_wall_waterfallbase`) drew its downward copy too, whose fresnel
    /// saturates the alpha to 1: a dark mirror. Now the picture differs from
    /// the both-sides one from above and from below, and equals the picture
    /// of the glass with its back-facing copies removed. Control: that
    /// front-only glass renders the same culled or not.
    #[test]
    fn riverworld_glass_draws_only_the_side_facing_the_eye() {
        use blam_render::rasterizer::rasterizer_states::CullKey;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let scene = &loaded.scene.scene;
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level dresses");
        let glass: Vec<MaterialId> = halo3
            .material_origin
            .iter()
            .enumerate()
            .filter(|(_, (bsp, local))| {
                let b = loaded.level.bsps.iter().find(|b| b.index == *bsp);
                b.and_then(|b| b.structure.materials.get(usize::from(*local))).is_some_and(|m| m.path.to_ascii_lowercase().starts_with(GLASS))
            })
            .map(|(m, _)| MaterialId(m as u32))
            .collect();
        // Every glass triangle has a twin on the same corners facing the
        // other way.
        let mut parts = 0;
        for instance in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE))) {
            let desc = &scene.meshes[instance.mesh.0 as usize].desc;
            for part in desc.parts.iter().filter(|p| glass.contains(&p.material)) {
                let start = part.index_start as usize;
                let tris = desc.indices[start..start + part.index_count as usize].as_chunks::<3>().0;
                let mut corners: Vec<(Vec<[i32; 3]>, bool)> = tris
                    .iter()
                    .map(|tri| {
                        let mut key: Vec<[i32; 3]> = tri.iter().map(|&v| mesh_vertex_position(desc, v as usize).map(|x| (x * 100.0).round() as i32)).collect();
                        key.sort_unstable();
                        (key, vertex_normal(desc, tri[0] as usize)[2] > 0.0)
                    })
                    .collect();
                corners.sort();
                let twins = corners.chunks(2).filter(|pair| pair.len() == 2 && pair[0].0 == pair[1].0 && pair[0].1 != pair[1].1).count();
                println!("  glass part: material {:?}, {} triangles, {twins} front/back twins", part.material, tris.len());
                assert_eq!(twins * 2, tris.len(), "every glass triangle has an opposed twin");
                parts += 1;
            }
        }
        assert!(parts > 0);
        let Some(gpu) = blam_render::harness::device::gpu_for("riverworld_glass_draws_only_the_side_facing_the_eye") else { return };
        let cameras = [
            FlyingCamera { position: engine_point([80.0, -146.7, 3.2]), yaw: 0.0, pitch: -1.45, fov_y: 1.2, speed: 1.0 },
            FlyingCamera { position: engine_point([80.0, -146.7, 1.7]), yaw: 0.0, pitch: 1.45, fov_y: 1.2, speed: 1.0 },
        ];
        for camera in &cameras {
            let eye = [camera.position.x, camera.position.y, camera.position.z];
            // The glass without its copies facing away from the eye (their
            // indices collapsed to one corner).
            let mut front_only = scene_at(scene, 0.0);
            for instance in scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::STRUCTURE)) {
                let desc = &mut front_only.meshes[instance.mesh.0 as usize].desc;
                if !desc.parts.iter().any(|p| glass.contains(&p.material)) {
                    continue;
                }
                let mut indices = desc.indices.to_vec();
                for part in desc.parts.iter().filter(|p| glass.contains(&p.material)) {
                    let start = part.index_start as usize;
                    for tri in indices[start..start + part.index_count as usize].as_chunks_mut::<3>().0 {
                        let p = transform_point(&instance.transform, mesh_vertex_position(desc, tri[0] as usize));
                        let n = vertex_normal(desc, tri[0] as usize);
                        let local = mesh_vertex_position(desc, tri[0] as usize);
                        let q = transform_point(&instance.transform, [local[0] + n[0], local[1] + n[1], local[2] + n[2]]);
                        let facing = (0..3).map(|k| (q[k] - p[k]) * (eye[k] - p[k])).sum::<f32>();
                        if facing < 0.0 {
                            *tri = [tri[0]; 3];
                        }
                    }
                }
                desc.indices = Arc::from(indices);
            }
            let fresh = || ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let game = shoot(&loaded, &scene_at(scene, 0.0), gpu, &mut fresh(), camera);
            let both = shoot(&loaded, &glass_culled(scene, &glass, CullKey::NONE), gpu, &mut fresh(), camera);
            let front = shoot(&loaded, &front_only, gpu, &mut fresh(), camera);
            let front_both = shoot(&loaded, &glass_culled(&front_only, &glass, CullKey::NONE), gpu, &mut fresh(), camera);
            let differ = |a: &[[u8; 4]], b: &[[u8; 4]]| a.iter().zip(b).filter(|(x, y)| x != y).count();
            let (fixed, same, control) = (differ(&game, &both), differ(&game, &front), differ(&front, &front_both));
            println!("  camera {:?} pitch {}: both sides differ by {fixed} px; front-only differs by {same} px; front-only culled or not {control} px", camera.position, camera.pitch);
            assert!(fixed >= 1000, "the back-facing copies no longer draw ({fixed} px)");
            assert!(same <= 4, "the glass draws as its eye-facing copies alone ({same} px)");
            assert!(control <= 4, "control: front faces render the same culled or not ({control} px)");
        }
    }

    #[test]
    fn riverworld_glass_floor_draws_in_the_transparents() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let scene = &loaded.scene.scene;
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level dresses");
        // The scene materials whose render method is the glass.
        let glass: Vec<MaterialId> = halo3
            .material_origin
            .iter()
            .enumerate()
            .filter(|(_, (bsp, local))| {
                let b = loaded.level.bsps.iter().find(|b| b.index == *bsp);
                b.and_then(|b| b.structure.materials.get(usize::from(*local))).is_some_and(|m| m.path.to_ascii_lowercase().starts_with(GLASS))
            })
            .map(|(m, _)| MaterialId(m as u32))
            .collect();
        let count = structure_transparents(scene);
        println!("riverworld: {} transparent structure parts ({} with a sort point); glass materials {glass:?}", count.parts, count.with_sort_point);
        assert!(!glass.is_empty(), "riverworld's structure names {GLASS}");
        // Every structure part drawn with the glass: transparent, a pass for
        // the transparents' entry and none for the opaque lighting stage.
        let structure = DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE);
        let (mut parts, mut lo, mut hi, mut flat) = (0, [f32::MAX; 3], [f32::MIN; 3], 0);
        for instance in scene.instances.iter().filter(|i| i.tags.intersects(structure)) {
            let desc = &scene.meshes[instance.mesh.0 as usize].desc;
            for part in desc.parts.iter().filter(|p| glass.contains(&p.material)) {
                let passes = &scene.materials[part.material.0 as usize].passes;
                let vertex = vertex_kind(instance.tags);
                println!(
                    "  glass part: material {:?}, kind {:?}, {} indices, transparent pass {}, static lighting pass {}",
                    part.material,
                    part.kind,
                    part.index_count,
                    passes.pass(TRANSPARENT, vertex).is_some(),
                    passes.pass(STATIC_LIGHTING, vertex).is_some()
                );
                assert_eq!(part.kind, PartKind::Transparent, "a glass part is a transparent part (get_is_transparent)");
                assert!(passes.pass(TRANSPARENT, vertex).is_some() && passes.pass(STATIC_LIGHTING, vertex).is_none());
                parts += 1;
                let start = part.index_start as usize;
                for tri in desc.indices[start..start + part.index_count as usize].as_chunks::<3>().0 {
                    let p: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&instance.transform, mesh_vertex_position(desc, tri[k] as usize)));
                    for v in &p {
                        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip(v) {
                            *l = l.min(*x);
                            *h = h.max(*x);
                        }
                    }
                    let (a, b) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
                    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    flat += usize::from(len > 0.0 && n[2].abs() / len > 0.9);
                }
            }
        }
        println!("  {parts} glass parts drawn, world box {lo:?}..{hi:?}, {flat} level triangles (a floor)");
        assert!(parts > 0 && count.parts >= parts, "the glass parts are among the structure's transparents");
        let Some(gpu) = blam_render::harness::device::gpu_for("riverworld_glass_floor_draws_in_the_transparents") else { return };
        // The scene without the glass: the same meshes, the glass parts out.
        let with = scene_at(scene, 0.0);
        let mut without = scene_at(scene, 0.0);
        for mesh in &mut without.meshes {
            mesh.desc.parts.retain(|p| !glass.contains(&p.material));
        }
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        // The user's cameras: above the glass looking down, below it looking up.
        let cameras = [
            FlyingCamera { position: engine_point([80.0, -146.7, 3.2]), yaw: 0.0, pitch: -1.45, fov_y: 1.2, speed: 1.0 },
            FlyingCamera { position: engine_point([80.0, -146.7, 1.7]), yaw: 0.0, pitch: 1.45, fov_y: 1.2, speed: 1.0 },
        ];
        for camera in &cameras {
            let a = shoot(&loaded, &with, gpu, &mut caches, camera);
            let again = shoot(&loaded, &with, gpu, &mut caches, camera);
            let bare = shoot(&loaded, &without, gpu, &mut caches, camera);
            let control = a.iter().zip(&again).filter(|(x, y)| x != y).count();
            let glass_px = a.iter().zip(&bare).filter(|(x, y)| x != y).count();
            println!("  camera {:?} pitch {}: the glass changes {glass_px} px of {}; the same picture twice {control} px", camera.position, camera.pitch, a.len());
            assert!(control <= 4, "one picture drawn twice must agree ({control} px)");
            assert!(glass_px >= 1000, "the glass floor must show from {:?} ({glass_px} px)", camera.position);
        }
    }
}

/// Cyberdyne's sky: its blended parts (clouds, the smoke trails, haze) draw
/// in their own sort, first in the transparents (`render_transparents`:
/// `submit_and_render_sky(_render_sky_transparents)` before the effects and
/// the scene's sort, Ares `render_player_view.cpp:746`), ordered within it
/// as `add_transparent_mesh_part` orders an object's parts: a region's
/// parts a tenth farther per region index (`render_objects.cpp:687`). The
/// controls: a placed object's blended parts stay in the scene's sort, and
/// no sky part is left in it.
#[cfg(test)]
mod sky_transparents {
    use super::*;
    use crate::app::model_preview::next::games::halo3::level_frame::{SKY_TRANSPARENT, SKY_TRANSPARENTS_STAGE, TRANSPARENT};
    use crate::app::model_preview::next::games::halo3::sky::SKY_TAGS;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_sim::math::bounds::transform_point;
    use blam_render::render::render_mesh::PartKind;
    use blam_render::render::render_stages::TargetFormats;
    use blam_render::render::render::plan_frame;
    use blam_render::render::render::vertex_kind;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [1280, 720];

    #[test]
    fn cyberdyne_sky_transparents_draw_in_their_own_sort_first() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/cyberdyne/cyberdyne.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\cyberdyne\\cyberdyne".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("cyberdyne loads");
        let scene = &loaded.scene.scene;
        // Every blended part answers exactly one of the two sorts' entries:
        // the sky's the sky's, a placed object's the scene's.
        let (mut sky_parts, mut object_parts) = (0, 0);
        for instance in &scene.instances {
            let sky = instance.tags == SKY_TAGS;
            let object = instance.tags.intersects(DrawableTags::OBJECT) && !instance.tags.intersects(DrawableTags::SKY);
            if !sky && !object {
                continue;
            }
            for part in scene.meshes[instance.mesh.0 as usize].desc.parts.iter().filter(|p| p.kind == PartKind::Transparent) {
                let passes = &scene.materials[part.material.0 as usize].passes;
                let vertex = vertex_kind(instance.tags);
                let (own, other) = if sky { (SKY_TRANSPARENT, TRANSPARENT) } else { (TRANSPARENT, SKY_TRANSPARENT) };
                if passes.pass(own, vertex).is_none() {
                    continue;
                }
                assert!(passes.pass(other, vertex).is_none(), "a blended part draws in one sort only");
                *if sky { &mut sky_parts } else { &mut object_parts } += 1;
            }
        }
        println!("blended parts: sky {sky_parts}, placed objects {object_parts}");
        assert!(sky_parts > 0 && object_parts > 0, "cyberdyne's sky and its placed objects both have blended parts");

        // From the hillside: the sky's sort draws before the scene's, holds
        // every sky part drawn, and orders a region's parts behind the
        // regions before it.
        for (position, yaw) in [([117.25, 347.97, 32.44], 1.57), ([143.51, 351.72, 31.95], 1.57)] {
            let camera = FlyingCamera { position: engine_point(position), yaw, pitch: 0.0, fov_y: FLYING_CAMERA_FOV_Y, speed: 1.0 };
            let mut walk = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk);
            advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
            let frame = loaded.scene.frame(DebugColour::Game);
            let view = camera.view(SIZE);
            let plan = plan_frame(&frame, scene, &visible.visible, &view, &TargetFormats::scene(&frame));
            let at = |name: &str| frame.stages.iter().position(|s| s.name == name).unwrap_or_else(|| panic!("{name}"));
            let (sky_stage, scene_stage) = (at(SKY_TRANSPARENTS_STAGE), at("halo3 transparents"));
            assert!(sky_stage < scene_stage, "the sky's sort draws first");
            let sky = &plan.stages[sky_stage].batches;
            let sky_in_scene = plan.stages[scene_stage].batches.iter().filter(|b| scene.instances[b.instance as usize].tags == SKY_TAGS).count();
            // (sort point, how much farther) of each sky batch, in draw order.
            let keys: Vec<([f32; 3], f32)> = sky
                .iter()
                .map(|b| {
                    let instance = &scene.instances[b.instance as usize];
                    let sort = scene.meshes[b.mesh.0 as usize].desc.parts[b.part as usize].sort.unwrap_or_default();
                    (transform_point(&instance.transform, sort.position), sort.farther)
                })
                .collect();
            let regions = keys.iter().filter(|(_, farther)| *farther > 0.0).count();
            println!("  camera {position:?}: sky sort {} batches ({regions} past region 0), scene sort {} batches ({sky_in_scene} of the sky)", sky.len(), plan.stages[scene_stage].batches.len());
            assert!(!sky.is_empty() && sky.iter().all(|b| scene.instances[b.instance as usize].tags == SKY_TAGS), "the sky's sort draws the sky's blended parts only");
            assert_eq!(sky_in_scene, 0, "no sky part is left in the scene's sort");
            assert!(regions > 0, "the sky's blended parts span several regions");
            for pair in keys.windows(2) {
                if pair[0].0 == pair[1].0 {
                    assert!(pair[0].1 >= pair[1].1, "at one sort point, a later region draws first: {pair:?}");
                }
            }
        }
    }
}

/// TEMPORARY: what draws at a pixel of docks (the dark grating).
#[cfg(test)]
mod zz_docks_probe {
    use super::*;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use crate::app::model_preview::next::games::halo3::level_frame::{STATIC_LIGHTING, TRANSPARENT};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use crate::app::model_preview::next::level::picking::ray_triangle;
    use crate::app::model_preview::next::level::scene_build::mesh_vertex_position;
    use blam_sim::math::bounds::transform_point;
    use blam_render::render::render::vertex_kind;
    use crate::core::game::GameId;

    #[test]
    fn zz_docks_probe() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let scenario = std::env::var("ZZ_SCEN").unwrap_or("levels\\dlc\\docks\\docks".into());
        if !tags.join(format!("{}.scenario", scenario.replace('\\', "/"))).is_file() {
            eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags folder");
            return;
        }
        let request = LevelRequest { tags_root: tags, kit_root: None, game: GameId::Halo3, definitions_root: crate::core::bundled::locate_definitions_root(), scenario, document: None, selection: None };
        let loaded = load_level(request).expect("the level loads");
        let scene = &loaded.scene.scene;
        let cam: Vec<f32> = std::env::var("ZZ_CAM").unwrap_or("-20.74,-1.00,0.10,0.6,0.1".into()).split(',').map(|s| s.parse().unwrap()).collect();
        let px: Vec<f32> = std::env::var("ZZ_PX").unwrap_or("530,480".into()).split(',').map(|s| s.parse().unwrap()).collect();
        let start = loaded.start_camera();
        let camera = FlyingCamera { position: engine_point([cam[0], cam[1], cam[2]]), yaw: cam[3], pitch: cam[4], ..start };
        let size = [1280u32, 720];
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, false, &mut walk);
        let (y, p) = (camera.yaw, camera.pitch);
        let f = [p.cos() * y.cos(), p.cos() * y.sin(), p.sin()];
        let r = { let c = [f[1], -f[0], 0.0f32]; let l = (c[0] * c[0] + c[1] * c[1]).sqrt(); [c[0] / l, c[1] / l, 0.0] };
        let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
        let t = (camera.fov_y * 0.5).tan();
        let (nx, ny) = ((2.0 * (px[0] + 0.5) / size[0] as f32 - 1.0) * t * size[0] as f32 / size[1] as f32, (1.0 - 2.0 * (px[1] + 0.5) / size[1] as f32) * t);
        let d: [f32; 3] = std::array::from_fn(|k| f[k] + r[k] * nx + u[k] * ny);
        let o = [cam[0], cam[1], cam[2]];
        let mut hits = Vec::new();
        for &(i, _) in &visible.visible.instances {
            let inst = &scene.instances[i as usize];
            let desc = &scene.meshes[inst.mesh.0 as usize].desc;
            for (pi, part) in desc.parts.iter().enumerate() {
                let s = part.index_start as usize;
                for tri in desc.indices[s..s + part.index_count as usize].as_chunks::<3>().0 {
                    let q: [[f32; 3]; 3] = std::array::from_fn(|k| transform_point(&inst.transform, mesh_vertex_position(desc, tri[k] as usize)));
                    if let Some(dist) = ray_triangle(o, d, q) {
                        hits.push((dist, i, pi, *tri));
                    }
                }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.dedup_by_key(|h| (h.1, h.2));
        for (dist, i, pi, hit_tri) in hits.iter().take(6) {
            let inst = &scene.instances[*i as usize];
            let part = &scene.meshes[inst.mesh.0 as usize].desc.parts[*pi];
            let passes = &scene.materials[part.material.0 as usize].passes;
            let v = vertex_kind(inst.tags);
            let origin = loaded.scene.origins.get(*i as usize);
            {
                let desc = &scene.meshes[inst.mesh.0 as usize].desc;
                let stride = desc.layout.stride as usize;
                for &v in hit_tri {
                    let at = v as usize * stride;
                    let floats: Vec<f32> = desc.vertices[at..at + stride].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
                    println!("  vertex {v}: {floats:?}");
                }
            }
            println!("HIT d {dist:.2} instance {i} tags {:?} pick {:?} origin {origin:?} part {pi} kind {:?} material {:?} lighting {:?} transparent {} static {}", inst.tags, inst.pick, part.kind, part.material, inst.lighting, passes.pass(TRANSPARENT, v).is_some(), passes.pass(STATIC_LIGHTING, v).is_some());
            for entry in [TRANSPARENT, STATIC_LIGHTING] {
                if let Some(pass) = passes.pass(entry, v)
                    && let Some(stage) = pass.fragment.and_then(|id| passes.stage(id))
                        && let StageSource::Glsl { source, .. } = &stage.source {
                            let out = format!("/private/tmp/claude-501/s/356252300144/scratchpad/docks/hit_{i}_{pi}_{}.glsl", entry.0);
                            std::fs::write(&out, source.as_bytes()).unwrap();
                            println!("  wrote {out}");
                        }
            }
        }
    }
}

/// Halo 3's auto exposure through the app's path (`camera_fx::ExposureMeter`,
/// `exposure_stage`): construct (auto, 0.045 brightness, bounds −0.5…1) from
/// the user's camera out over the sea. Settled, the exposure is the game's
/// fixed point: the last surface read gives back the stops it was drawn at
/// (`clamp(e + brightness − measured)`). The bright frame settles darker
/// than the same view with nothing drawn (a dark frame, the surface
/// lower); the control: the dark frame's surface reads lower than the
/// bright one's at the same stops.
#[cfg(test)]
mod auto_exposure {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::camera_fx_settings::exposure_target;
    use crate::app::model_preview::next::games::halo3::exposure::read_exposure;
    use blam_render::rasterizer::SceneTargets;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};

    const SIZE: [u32; 2] = [640, 400];

    #[test]
    fn construct_settles_at_the_games_fixed_point_and_darker_than_a_dim_frame() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/construct/construct.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("construct_settles_at_the_games_fixed_point") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\construct\\construct".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("construct loads");
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level");
        let camera = FlyingCamera { position: engine_point([0.54, -20.54, 7.33]), yaw: 4.71, pitch: -0.1, fov_y: 1.2, speed: 1.0 };
        let mut walk = CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut walk);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let exposure = halo3.state.view().camera_fx.exposure;
        assert!(exposure.auto, "construct's exposure is auto");
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let scene = &loaded.scene.scene;
        let measure = |dim: bool, caches: &mut ResourceCaches| {
            let mut frame = loaded.scene.frame(DebugColour::Game);
            if dim {
                // Dark: no draw stage (the cleared targets through the post
                // chain; dropping only the lit stages leaves the sky's and the
                // transparents' light, which meters brighter, not darker).
                frame.stages.retain(|s| !matches!(s.kind, blam_render::render::StageKind::Draw));
            }
            draw_until_ready(gpu, &frame, scene, &visible.visible, caches, &view, &targets);
            read_exposure(gpu, caches, &frame, SIZE)
        };
        // At the starting 0 stops, both frames' surfaces.
        let bright0 = measure(false, &mut caches).expect("the surface reads");
        let dim0 = measure(true, &mut caches).expect("the surface reads");
        println!("construct at 0 stops: bright surface {bright0:.3}, dim {dim0:.3} (log2 intensity)");
        assert!(dim0 < bright0 - 0.5, "the control: the dark frame meters lower ({dim0} vs {bright0})");

        let mut last = None;
        let settled = halo3
            .state
            .settle_exposure(|e| {
                let m = measure(false, &mut caches);
                last = m.map(|m| (e, m));
                m
            })
            .expect("auto");
        let (drawn_at, measured) = last.expect("measured");
        println!("construct settles at {settled:.3} stops (last drawn at {drawn_at:.3}, surface {measured:.3})");
        assert!((exposure_target(&exposure, drawn_at, Some(measured)) - drawn_at).abs() < 0.02, "the fixed point: the target is the stops drawn at");
        assert!((halo3.state.view().camera_fx.stops() - settled).abs() < 1e-6, "the view holds the settled stops");
        assert!(settled < 0.0, "a bright sea and sky settle darker than the starting 0 stops ({settled})");
        let dim_settled = exposure_target(&exposure, 0.0, Some(dim0));
        println!("the dim frame's target from 0 stops: {dim_settled:.3}");
        assert!(dim_settled > settled, "the dim frame settles brighter ({dim_settled} vs {settled})");
    }
}

/// The app's BSP switch (the Level card's zone set picker): a Halo 2 level
/// drawn at BSP 0, reloaded at BSP 1, then at BSP 0 again, each load
/// dropping the last before the next is made, through one set of caches.
/// Caches keyed by a decoded image's address (`<halo2 image {address}>`)
/// once handed the first load's textures to the third load's images made at
/// the freed addresses (a cube on a 2D binding: an invalid "pass textures"
/// bind group, which panicked the app at submit). Every frame runs in a
/// validation error scope and no texture is refused for its shape. With
/// `BLAM_TEST_H2EK`; `BABOON_BSP_SWITCH=<scenario path>` picks the level
/// (03a by default).
#[cfg(all(test, target_os = "macos"))]
mod bsp_switch {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::with_error_scope;
    use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_render::render::run_frame;
    use blam_sim::scenario::scenario_zone_sets::BspSelection;

    const SIZE: [u32; 2] = [640, 400];

    #[test]
    fn switching_bsps_and_back_keeps_every_binding_valid() {
        if std::env::var_os("BLAM_TEST_H2EK").is_none() {
            eprintln!("skip: BLAM_TEST_H2EK not set");
            return;
        }
        let scenario = std::env::var("BABOON_BSP_SWITCH").unwrap_or_else(|_| "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa".to_owned());
        let Some(gpu) = blam_render::harness::device::gpu_for("bsp_switch") else { return };
        let targets = SceneTargets::new(gpu, SIZE);
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        for bsp in [0u8, 1, 0, 1, 0] {
            let request = LevelRequest {
                tags_root: crate::core::test_kits::kit_tags(GameId::Halo2),
                kit_root: None,
                game: GameId::Halo2,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.clone(),
                document: None,
                selection: Some(BspSelection::SingleBsp(bsp)),
            };
            let loaded = load_level(request).expect("the level loads");
            let camera = loaded.start_camera();
            let mut state = CameraClusterState::default();
            let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut state, LevelLayers::ALL_ON);
            advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
            let timed = scene_at(&loaded.scene.scene, 0.0);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let view = camera.view(SIZE);
            let mut stats = Default::default();
            for _ in 0..60 {
                stats = with_error_scope(gpu, || {
                    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bsp switch") });
                    let stats = run_frame(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &mut encoder, &targets);
                    gpu.queue.submit([encoder.finish()]);
                    stats
                })
                .unwrap_or_else(|error| panic!("BSP {bsp}: wgpu refused the frame: {error}"));
                caches.end_frame();
                if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            gpu.wait_idle();
            println!("BSP {bsp}: {} draws, {} missing textures, {} bind groups refused, errors {:?}", stats.draws, stats.missing_textures, stats.bind_groups_refused, stats.errors);
            assert!(stats.draws > 0, "BSP {bsp} draws");
            assert_eq!(stats.bind_groups_refused, 0, "BSP {bsp}: {:?}", stats.errors);
            let refused: Vec<&String> = stats.errors.iter().filter(|e| e.contains("its binding samples")).collect();
            assert!(refused.is_empty(), "BSP {bsp}: textures of another shape than their binding: {refused:?}");
            // The level is dropped here, before the next is loaded: its
            // images' addresses are free for the next load's.
        }
    }
}

/// Cyclotron's elevator (`machines[0]`, origin 0, 16, −1.2): its model's
/// sphere (offset 0, −0.5, 2.25, radius 3.08) has its centre under the
/// shaft's floor, in no cluster. Halo 2 then locates it from its origin
/// ([`ObjectLocationRetry::Position`]) and lists it in every cluster the
/// sphere reaches, the corridor's beside the shaft among them. Before, it
/// was listed nowhere and drew only through its origin's cluster, popping
/// out while still on screen (the user's shots from 0.91, 14.61, 4.95).
/// From there, turned until it is at the screen's lower-right edge, it is
/// drawn; the control, turned away, is off screen and not drawn. With
/// `BLAM_TEST_H2EK`.
#[cfg(test)]
mod halo2_object_location {
    use super::*;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_sim::math::bounds::SphereTest;
    use blam_sim::math::bounds::sphere_test;

    #[test]
    fn cyclotrons_elevator_draws_while_any_of_it_is_on_screen() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join("scenarios/multi/cyclotron/cyclotron.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "scenarios\\multi\\cyclotron\\cyclotron".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("cyclotron loads");
        let scene = &loaded.scene.scene;
        let elevator = (0..scene.instances.len() as u32)
            .find(|&i| {
                let instance = &scene.instances[i as usize];
                let t = &instance.transform;
                instance.tags.intersects(DrawableTags::OBJECT) && (t[9] - 0.0).abs() < 0.01 && (t[10] - 16.0).abs() < 0.01 && (t[11] + 1.2).abs() < 0.01
            })
            .expect("the elevator's instance");
        let sphere = instance_sphere(scene, elevator).expect("its sphere");
        println!("elevator instance {elevator}: sphere {sphere:?}");
        assert!(loaded.level.collision.cluster_at(loaded.level.active, engine_point(sphere.center)).is_none(), "its centre is in no cluster");
        let partition = loaded.scene.walk.objects(&loaded.level, scene);
        assert!(partition.location.contains_key(&elevator), "located from its origin");
        let size = [2460, 1568];
        let camera = |yaw: f32, pitch: f32| FlyingCamera { position: engine_point([0.91, 14.61, 4.95]), yaw, pitch, fov_y: FLYING_CAMERA_FOV_Y, speed: 1.0 };
        let drawn = |camera: &FlyingCamera| {
            let mut state = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, camera, size, false, &mut state);
            let on_screen = sphere_test(&camera.view(size).frustum(), &sphere) != SphereTest::Outside;
            (visible.visible.instances.iter().any(|&(i, _)| i == elevator), on_screen)
        };
        // The user's shot 278 (at the lower right) and 279 (turned a little
        // left, where it vanished).
        for yaw in [3.0, 3.05, 3.1] {
            assert_eq!(drawn(&camera(yaw, -0.25)), (true, true), "yaw {yaw}");
        }
        assert_eq!(drawn(&camera(3.05 - std::f32::consts::PI, 0.3)), (false, false), "control: turned away");
    }
}

/// H3-ORBS: the live view's post chain while it turns. On 040_voi (zone set
/// 2, faa_lakea, bsp 040_bsp_010 cluster 0) the user saw a row of soft
/// glows held at the same pixels whatever the camera looked at: the bloom
/// of a view drawn earlier. The live view meters its exposure every frame,
/// and Halo 3's bloom threshold held the exposure in its source, so each
/// frame asked for a new threshold pipeline and, finding it pending, left
/// the bloom source as an earlier frame drew it.
#[cfg(all(test, target_os = "macos"))]
mod live_post {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_render::render::run_frame;

    const SIZE: [u32; 2] = [640, 360];

    /// The camera at the user's place, looking along `yaw` and `pitch`.
    fn at(loaded: &super::super::load::LoadedLevel, yaw: f32, pitch: f32) -> FlyingCamera {
        let mut camera = loaded.start_camera();
        camera.position = RealPoint3d { x: 23.15, y: -97.16, z: -0.73 };
        camera.yaw = yaw;
        camera.pitch = pitch;
        camera
    }

    /// Two views from the user's place drawn until built, then live frames
    /// turning between them while the meter moves the exposure (a fiftieth
    /// of a stop a frame): no live frame asks for a new pipeline or waits on
    /// one, and the last is the picture its view draws once everything is
    /// built (no earlier frame's bloom held in it). The controls: the
    /// threshold's constant is another value every frame (written into its
    /// source, as it was, every frame was a new shader), and the two views'
    /// pictures differ, so the comparison sees whose picture it is.
    #[test]
    fn a_turning_live_view_asks_for_no_new_pipelines_as_its_exposure_moves() {
        let root = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = root.join("levels/solo/040_voi/040_voi.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("a_turning_live_view_asks_for_no_new_pipelines_as_its_exposure_moves") else { return };
        let loaded = load_level(LevelRequest {
            tags_root: root,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\solo\\040_voi\\040_voi".to_owned(),
            document: None,
            selection: Some(blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(2)),
        })
        .expect("040_voi loads");
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level");
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let targets = SceneTargets::new(gpu, SIZE);
        let mut walk = CameraClusterState::default();
        // One frame from `camera`: drawn once (a live frame), or until every
        // pipeline is built; its picture.
        let mut draw = |caches: &mut ResourceCaches, camera: &FlyingCamera, settle: bool| {
            let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
            advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
            let timed = scene_at(&loaded.scene.scene, 0.0);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            let view = camera.view(SIZE);
            let stats = if settle {
                draw_until_ready(gpu, &frame, &timed, &visible.visible, caches, &view, &targets)
            } else {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("live frame") });
                let stats = run_frame(gpu, &frame, &timed, &visible.visible, caches, &view, &mut encoder, &targets);
                gpu.queue.submit([encoder.finish()]);
                caches.end_frame();
                stats
            };
            (read_back_rgba8(gpu, &targets.ldr), stats)
        };
        let differing = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(*y).any(|(p, q)| p.abs_diff(*q) > 2)).count();
        // The hall ahead, and the floor behind.
        let views = [at(&loaded, 0.0, 0.0), at(&loaded, 2.0, -0.6)];
        // The first view drawn walks the camera's cluster, whose camera fx
        // the view then holds (040_voi's `voi_camera`: auto exposure within
        // 0.5..5 stops, anti-bloom 0.2). Then the meter settled three stops
        // up (a surface that much darker than the target brightness, then
        // on it), as the lit hall's meter holds it (5 stops settled): above
        // 0 stops the threshold follows the exposure (`2^(S·anti_bloom)`, at
        // least 1).
        draw(&mut caches, &views[0], true);
        let brightness = halo3.state.view().camera_fx.exposure.brightness;
        let mut under = true;
        halo3.state.settle_exposure(|_| {
            let measured = if under { brightness - 3.0 } else { brightness };
            under = false;
            Some(measured)
        });
        let start = halo3.state.view().camera_fx;
        println!("exposure {} stops (bounds {}..{}, auto {}), anti-bloom {}", start.stops(), start.exposure.min, start.exposure.max, start.exposure.auto, start.anti_bloom);
        assert!(start.exposure.auto && start.stops() > 0.5 && start.anti_bloom > 0.0, "the threshold follows this view's exposure");
        let (first, _) = draw(&mut caches, &views[0], true);
        let (second, _) = draw(&mut caches, &views[1], true);
        let warmed = caches.pipelines.len();
        let (mut thresholds, mut stops) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        let mut last = None;
        const LIVE: usize = 8;
        for k in 0..LIVE {
            // The meter's step: a measurement a fiftieth of a stop over the
            // target brightness, then on it.
            let mut over = true;
            halo3.state.settle_exposure(|_| {
                let measured = if over { brightness + 0.02 } else { brightness };
                over = false;
                Some(measured)
            });
            let values = halo3.state.view().camera_fx;
            stops.insert(values.stops().to_bits());
            thresholds.insert(format!("{:?}", values.post_chain().threshold.constants));
            let camera = &views[k % 2];
            let (picture, stats) = draw(&mut caches, camera, false);
            assert_eq!(stats.draws_waiting, 0, "live frame {k} waits on a pipeline: {:?}", stats.errors);
            last = Some((k % 2, picture));
        }
        let live_pipelines = caches.pipelines.len();
        let (view, live) = last.expect("live frames");
        let (built, _) = draw(&mut caches, &views[view], true);
        let (stale, apart) = (differing(&live, &built), differing(&first, &second));
        println!(
            "pipelines: {warmed} warmed, {live_pipelines} after {LIVE} live frames; {} threshold constants; the last live frame differs from its view built at {stale} pixels, the two views at {apart}",
            thresholds.len()
        );
        assert_eq!(stops.len(), LIVE, "the meter moved the exposure every frame");
        assert_eq!(live_pipelines, warmed, "the live frames asked for no new pipeline");
        assert_eq!(thresholds.len(), LIVE, "control: the threshold's constant moved every frame");
        assert!(apart > (SIZE[0] * SIZE[1] / 10) as usize, "control: the two views differ ({apart} pixels)");
        assert!(stale * 1000 < (SIZE[0] * SIZE[1]) as usize, "the last live frame is its own view's picture ({stale} pixels differ)");
    }
}

/// ZAN-FOAM: every texture LOD bias member a level's material passes read
/// is written (`TranslateOptions::lod_bias`).
#[cfg(test)]
mod lod_bias_walk {
    use super::DebugColour;
    use blam_sim::bitmaps::bitmap_images::LodBias;
    use blam_sim::render_methods::render_method_types::LOD_BIAS_SUFFIX;
    use blam_render::harness::device;
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render_methods::render_method_submit::DrawContext;
    use blam_render::render::render::vertex_kind;
    use crate::core::game::GameId;
    use blam_shade::interface::UniformMember;
    use std::sync::Arc;

    const SIZE: [u32; 2] = [1476, 946];

    fn load(game: GameId, scenario: &str, test: &str) -> Option<Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing_kit_file(game.as_str(), &file);
            return None;
        }
        device::gpu_for(test)?;
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("the level loads"))
    }

    /// The bias members of `members` in `bytes` that do not hold what
    /// `biases` gives at `height` (0 for a texture the material does not own:
    /// the engine's own, which the game binds unbiased), as `(member, read,
    /// wanted)`; and how many were checked and how many want a bias.
    fn unwritten(members: &[UniformMember], bytes: &[u8], biases: &[(String, LodBias)], height: u32) -> (Vec<(String, f32, f32)>, usize, usize) {
        let mut wrong = Vec::new();
        let (mut checked, mut biased) = (0, 0);
        for member in members {
            let Some(texture) = member.name.strip_suffix(LOD_BIAS_SUFFIX) else { continue };
            let wanted = biases.iter().find(|(uniform, _)| uniform == texture).map_or(0.0, |(_, bias)| bias.at(height));
            let at = member.offset as usize;
            let read = bytes.get(at..at + 4).map_or(f32::NAN, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            checked += 1;
            biased += usize::from(wanted != 0.0);
            if read != wanted {
                wrong.push((member.name.clone(), read, wanted));
            }
        }
        (wrong, checked, biased)
    }

    /// Every instance part, over every entry the level's frame draws, whose
    /// pass reads bias members: their blocks as the material writes them
    /// for the start camera. `(label, members, block, biases)`.
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    fn blocks(loaded: &LoadedLevel) -> Vec<(String, Vec<UniformMember>, Vec<u8>, Vec<(String, LodBias)>)> {
        let scene = &loaded.scene.scene;
        let view = loaded.start_camera().view(SIZE);
        let frame = loaded.scene.frame(DebugColour::Game);
        let mut entries: Vec<(&'static str, blam_render::render_methods::render_method_submit::EntryName)> = Vec::new();
        for stage in &frame.stages {
            if !entries.iter().any(|(_, entry)| *entry == stage.entry) {
                entries.push((stage.name, stage.entry));
            }
        }
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (index, instance) in scene.instances.iter().enumerate() {
            let desc = &scene.meshes[instance.mesh.0 as usize].desc;
            for (part_index, part) in desc.parts.iter().enumerate() {
                let passes = &scene.materials[part.material.0 as usize].passes;
                for &(stage, entry) in &entries {
                    let Some(pass) = passes.pass(entry, vertex_kind(instance.tags)) else { continue };
                    let Some(members) = pass.interface.as_ref().and_then(|i| i.block.as_ref()).map(|block| block.members.clone()) else { continue };
                    if !members.iter().any(|member| member.name.ends_with(LOD_BIAS_SUFFIX)) {
                        continue;
                    }
                    // One block per material, entry and vertex kind.
                    if !seen.insert((part.material.0, entry, vertex_kind(instance.tags))) {
                        continue;
                    }
                    let instances = [index as u32];
                    let draw = DrawContext { stage, view: &view, scene, instance: index as u32, instances: &instances, mesh: instance.mesh, part: part_index as u32, pass: &pass };
                    // As the executor takes it: a game pass's whole block
                    // (`draw_block`), else the material's own part, whose
                    // members its writer puts at their offsets.
                    let bytes = passes.draw_block(entry, &draw).unwrap_or_else(|| passes.draw_uniforms(entry, &draw));
                    assert!(!bytes.is_empty(), "instance {index} part {part_index} {entry:?}: no block written");
                    out.push((format!("instance {index} part {part_index} material {} {entry:?}", part.material.0), members, bytes, passes.lod_biases()));
                }
            }
        }
        out
    }

    /// With the H2AMP and Reach kits and a GPU: in ca_zanzibar and
    /// 20_sword_slayer, every bias member of every material pass the start
    /// camera's frame draws holds its texture's bias (the game's
    /// `MipLODBias`: H2AMP sapien 0x140C269C0, Reach tool 0x14119C7E0), and
    /// some want one (Reach's mode 10, H2AMP's sharpened maps). The control:
    /// a real block with one biased member zeroed, as a writer that left it,
    /// is caught, that member alone.
    #[test]
    fn every_lod_bias_member_of_a_levels_passes_is_written() {
        for (game, scenario) in [(GameId::Halo2Amp, "levels\\sway\\ca_zanzibar\\ca_zanzibar"), (GameId::HaloReach, "levels\\multi\\20_sword_slayer\\20_sword_slayer")] {
            let Some(loaded) = load(game, scenario, "every_lod_bias_member_of_a_levels_passes_is_written") else { continue };
            let blocks = blocks(&loaded);
            let (mut checked, mut biased) = (0, 0);
            let mut wrong = Vec::new();
            for (label, members, bytes, biases) in &blocks {
                let (found, c, b) = unwritten(members, bytes, biases, SIZE[1]);
                checked += c;
                biased += b;
                wrong.extend(found.into_iter().map(|(member, read, wanted)| format!("{label} {member}: {read} (want {wanted})")));
            }
            println!("{game:?} {scenario}: {} blocks, {checked} bias members, {biased} biased, {} wrong", blocks.len(), wrong.len());
            for line in wrong.iter().take(20) {
                println!("  {line}");
            }
            assert!(checked > 0, "{scenario}: no pass reads a bias member");
            assert!(biased > 0, "{scenario}: no texture wants a bias");
            assert!(wrong.is_empty(), "{scenario}: {} bias members unwritten or wrong", wrong.len());
            // Control: one biased member zeroed is caught, alone.
            let wants_bias = |members: &[UniformMember], biases: &[(String, LodBias)]| {
                members.iter().find(|member| {
                    member.name.strip_suffix(LOD_BIAS_SUFFIX).is_some_and(|texture| biases.iter().any(|(uniform, bias)| uniform == texture && bias.at(SIZE[1]) != 0.0))
                }).cloned()
            };
            let (label, members, bytes, biases, member) = blocks
                .iter()
                .find_map(|(label, members, bytes, biases)| wants_bias(members, biases).map(|member| (label, members, bytes, biases, member)))
                .expect("a block with a biased member");
            let target = member.name.clone();
            let mut zeroed = bytes.clone();
            zeroed[member.offset as usize..member.offset as usize + 4].copy_from_slice(&0f32.to_le_bytes());
            let (caught, _, _) = unwritten(members, &zeroed, biases, SIZE[1]);
            assert_eq!(caught.len(), 1, "control: {label}'s zeroed {target} is caught alone: {caught:?}");
        }
    }
}
