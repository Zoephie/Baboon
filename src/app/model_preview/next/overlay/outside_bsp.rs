//! The view with the camera outside the BSP: Sapien's automatic structure
//! wireframe (`todo/scenario-preview/briefs/notes-outside-bsp.md`).
//!
//! Every Sapien runs `render_debug_structure` each frame, and its branch
//! `debug_structure || (debug_structure_automatic && <camera lost>)` draws
//! the structure's collision BSP when the camera's point is in no leaf or
//! cluster. `debug_structure_automatic` is on in every Sapien (Halo 2 MCC
//! `0xF70E20`, Halo 3 `0x141610AB5`, ODST `0x1416F730D`, Reach
//! `0x1423C5D9E`, Halo 4 `0x1427752D1` are 1 in `.data`; Halo CE's Sapien
//! sets its `0x5275032` to 1 at start-up, `0x43C687`) and no Sapien wires
//! it to a menu, so the view follows it automatically and has no toggle.
//! What it draws, read from each Sapien:
//!
//! - every edge of each active structure BSP's collision BSP, green
//!   (`global_real_argb_green`, opaque); instances are not drawn;
//! - a red box (`global_real_argb_red`) round the union of the active BSPs'
//!   `world bounds`: Halo 3 on enclose every active BSP's bounds and draw
//!   it when `x1 > x0`; Halo CE MCC (`render_debug_box_outline` on the
//!   sbsp's `+0xC8`) and Halo 2 MCC (`+72`) draw their one BSP's;
//! - Halo CE and Halo 2 only: each collision surface flagged invisible
//!   (`0x2`) as a fan of triangles from its first vertex, red at alpha 0.25
//!   (CE `0x53CEF5`, Halo 2 MCC `render_debug_polygon` `0x7FF360`).
//!
//! The lines are debug geometry, depth tested against the frame with no
//! see-through pass. Halo CE and Halo 3 on do not write depth (Halo 3
//! `_z_buffer_mode_debug_geometry`; CE MCC `rasterizer_debug_begin_states`
//! `0x67D7E0`: `ZENABLE` 1, `ZWRITEENABLE` 0, its reversed `ZFUNC`
//! `GREATEREQUAL` as the scene's). Halo 2 MCC's immediate lines do
//! (`render_debug_begin` `0x7FB7F0` → `rasterizer_debug_begin(1)` `0xA95B30`:
//! cull none, `ZENABLE` 1, `ZFUNC` `LESSEQUAL`, blend off, `ZWRITEENABLE`
//! 1), so its translucent surfaces, drawn after from the debug cache with
//! blending and no depth write, are hidden behind a nearer line
//! ([`OverlayLines::write_depth`](crate::app::model_preview::next::stages::overlay::OverlayLines::write_depth)).
//! The fans draw after the lines in both games. The shaded view is still drawn, from
//! the cluster the camera was last in (`starting_cluster`, which the
//! renderer already follows); objects draw as they do there.
//!
//! "Lost" is the engine's own test. Halo CE: `structure_bsp_leaf_index_from_point`
//! answering NONE for the camera (`0x504B40`, its result reaching
//! `render_debug_structure` `0x53CDE0` as `0x4E52C46`). Halo 2 MCC:
//! `render_structure_find_camera` (`0x802BC0`) fails when the structure's
//! collision BSP (`bsp3d_test_point` `0x666D30`) has no leaf at the camera;
//! a leaf's cluster is taken as stored, never tested, and
//! `render_player_window` hands the failure to `render_view`, which keeps it
//! in `0x13C25D0` for `render_debug_structure`. Both are the camera's point
//! in no leaf. Halo 3 on: `c_world_view::get_starting_cluster` falling back
//! to the stored cluster (`render_debug_lost_camera`), the point in no
//! cluster, as the status bar shows it.

use std::sync::{Arc, OnceLock};

use blam_sim::physics::collision_bsp::CollisionSurface;
use blam_sim::physics::collisions::LeafLocator as _;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};
use blam_tags::game::GameId;
use blam_tags::math::RealPoint3d;
use eframe::egui;

use super::OverlayOut;
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::level::load::LoadedLevel;
use crate::app::model_preview::next::level::provider::SourceProvider;
use crate::app::model_preview::next::scene::Aabb;

/// The collision edges: `global_real_argb_green` (Halo 2 MCC `0xC76290`,
/// Halo 3 `0x140E36A70`: argb 1, 0, 1, 0).
pub const EDGE_COLOUR: [u8; 4] = [0, 255, 0, 255];
/// The world bounds: `global_real_argb_red` (argb 1, 1, 0, 0).
pub const WORLD_BOUNDS_COLOUR: [u8; 4] = [255, 0, 0, 255];
/// Halo CE's and Halo 2's invisible surfaces: argb 0.25, 1, 0, 0 (CE
/// Sapien's `j_0`, Halo 2 MCC `0xD958B0`).
pub const INVISIBLE_SURFACE_COLOUR: [u8; 4] = [255, 0, 0, 64];

fn point(p: RealPoint3d) -> [f32; 3] {
    [p.x, p.y, p.z]
}

/// Whether Sapien would call the camera at `eye` lost: Halo CE and Halo 2
/// when the point is in no leaf, Halo 3 on when it is in no cluster.
pub fn camera_lost(level: &Level, eye: [f32; 3]) -> bool {
    let p = RealPoint3d { x: eye[0], y: eye[1], z: eye[2] };
    match level.scenario.game {
        GameId::HaloCe | GameId::Halo2 => level.collision.leaf_at(level.active, p).is_none(),
        _ => level.collision.cluster_at(level.active, p).is_none(),
    }
}

/// Whether `game`'s Sapien fills the invisible collision surfaces.
pub fn fills_invisible_surfaces(game: GameId) -> bool {
    matches!(game, GameId::HaloCe | GameId::Halo2)
}

/// Whether `game`'s Sapien writes depth with these lines (Halo 2 only).
pub fn lines_write_depth(game: GameId) -> bool {
    game == GameId::Halo2
}

/// The edges (and, Halo CE / Halo 2, the invisible surfaces) of each
/// active BSP's structure collision.
pub fn geometry_out(level: &Level) -> OverlayOut {
    let mut out = OverlayOut::default();
    let fill = fills_invisible_surfaces(level.scenario.game);
    out.lines.write_depth = lines_write_depth(level.scenario.game);
    for b in level.collision.bsps.iter().filter(|b| level.active.contains(b.index)) {
        let bsp = &b.structure;
        for edge in &bsp.edges {
            let (Some(&a), Some(&z)) = (bsp.vertices.get(edge.start_vertex as usize), bsp.vertices.get(edge.end_vertex as usize)) else { continue };
            out.lines.line(point(a), point(z), EDGE_COLOUR);
        }
        if !fill {
            continue;
        }
        for (s, surface) in bsp.surfaces.iter().enumerate() {
            if surface.flags & CollisionSurface::INVISIBLE == 0 {
                continue;
            }
            let polygon: Vec<[f32; 3]> = bsp.surface_polygon(s as u32).into_iter().map(point).collect();
            for pair in polygon.windows(2).skip(1) {
                out.lines.triangle(polygon[0], pair[0], pair[1], INVISIBLE_SURFACE_COLOUR);
            }
        }
    }
    out
}

/// The structure tags of `level`'s active BSPs.
fn active_structures(level: &Level) -> Vec<TagRef> {
    level
        .bsps
        .iter()
        .filter(|b| level.active.contains(b.index))
        .filter_map(|b| level.scenario.bsps.get(usize::from(b.index)).and_then(|s| s.structure.clone()))
        .collect()
}

/// The union of `structures`' `world bounds`; `None` when none reads or
/// the union holds no x extent (Halo 3's `world_bounds.x1 > x0`).
pub fn world_bounds(structures: &[TagRef], provider: &mut dyn TagProvider) -> Option<Aabb> {
    let mut union = Aabb::EMPTY;
    for r in structures {
        let Ok(tag) = provider.read_tag(&r.group, &r.path) else { continue };
        let root = tag.root();
        let [x, y, z] = ["world bounds x", "world bounds y", "world bounds z"].map(|name| root.read_real_bounds(name));
        union = union.union(Aabb { min: [x.lower, y.lower, z.lower], max: [x.upper, y.upper, z.upper] });
    }
    (union.max[0] > union.min[0]).then_some(union)
}

/// [`world_bounds`] of `level`'s active BSPs, read from `source`.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub fn level_world_bounds(level: &Level, source: &LevelSource) -> Option<Aabb> {
    let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
    world_bounds(&active_structures(level), &mut provider)
}

/// What the camera outside the BSP adds: `geometry` and the bounds box.
pub fn compose(geometry: &OverlayOut, bounds: Option<&Aabb>) -> OverlayOut {
    let mut out = geometry.clone();
    if let Some(bounds) = bounds {
        out.lines.aabb(bounds, WORLD_BOUNDS_COLOUR);
    }
    out
}

/// A level's lost-camera drawing, built the first time the camera leaves.
#[derive(Clone, Default)]
struct OutsideCache {
    level: Option<u64>,
    geometry: Option<Arc<OverlayOut>>,
    /// Filled by a reader thread (the sbsps are large).
    bounds: Option<Arc<OnceLock<Option<Aabb>>>>,
}

/// This frame's addition for a camera at `eye`: nothing while the camera
/// is in the level, else [`compose`] (the box once its tags are read).
pub fn frame(ctx: &egui::Context, tab_key: &str, loaded: &LoadedLevel, eye: [f32; 3]) -> Option<OverlayOut> {
    if !camera_lost(&loaded.level, eye) {
        return None;
    }
    let (geometry, bounds) = with_tab_state::<OutsideCache, _>(ctx, tab_key, |c| {
        if c.level != Some(loaded.id) {
            *c = OutsideCache { level: Some(loaded.id), ..Default::default() };
        }
        (c.geometry.clone(), c.bounds.clone())
    });
    let geometry = geometry.unwrap_or_else(|| {
        let built = Arc::new(geometry_out(&loaded.level));
        let stored = Arc::clone(&built);
        with_tab_state::<OutsideCache, _>(ctx, tab_key, move |c| c.geometry = Some(stored));
        built
    });
    let bounds = bounds.unwrap_or_else(|| {
        let cell = Arc::new(OnceLock::new());
        let stored = Arc::clone(&cell);
        with_tab_state::<OutsideCache, _>(ctx, tab_key, move |c| c.bounds = Some(stored));
        let (structures, source, filled, ctx) = (active_structures(&loaded.level), loaded.source.clone(), Arc::clone(&cell), ctx.clone());
        std::thread::Builder::new()
            .name("outside-bsp world bounds".to_owned())
            .spawn(move || {
                let mut provider = SourceProvider::loose(&source.tags_root, source.game, &source.definitions_root);
                let _ = filled.set(world_bounds(&structures, &mut provider));
                ctx.request_repaint();
            })
            .ok();
        cell
    });
    Some(compose(&geometry, bounds.get().copied().flatten().as_ref()))
}

/// With the kits (`BLAM_TEST_HCEEK`, `BLAM_TEST_H2EK`, `BLAM_TEST_H3EK`):
/// one level per family loaded and drawn through the app's path, the
/// camera at the spawn (in the level) and above the level's collision
/// (outside it). Outside, the wireframe's green is on screen where the
/// collision projects; the same frame without it, and the frame inside,
/// have none; `frame` follows the camera's cluster in and out and back.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::gpu::SceneTargets;
    use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
    use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, scene_at, visible_level};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use crate::app::model_preview::next::stages::overlay::{OverlayInput, OverlayRenderer};
    use crate::app::model_preview::next::stages::run_frame;
    use blam_sim::visibility::visibility_collection::CameraClusterState;

    const SIZE: [u32; 2] = [480, 270];

    fn load(game: GameId, scenario: &str) -> Option<Arc<LoadedLevel>> {
        let var = crate::core::test_kits::kit_var(game).expect("a kit game");
        if std::env::var_os(var).is_none() {
            eprintln!("skip {scenario}: {var} not set");
            return None;
        }
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}")))
    }

    /// The active BSPs' collision vertices' box.
    fn collision_box(level: &Level) -> Aabb {
        let mut b = Aabb::EMPTY;
        for c in level.collision.bsps.iter().filter(|c| level.active.contains(c.index)) {
            for v in &c.structure.vertices {
                b = b.union(Aabb { min: point(*v), max: point(*v) });
            }
        }
        b
    }

    /// Above the collision's top by half its width, looking almost straight
    /// down at its middle.
    fn above(level: &Level, start: FreeCamera) -> FreeCamera {
        let b = collision_box(level);
        let width = (b.max[0] - b.min[0]).max(b.max[1] - b.min[1]);
        let centre = [(b.min[0] + b.max[0]) * 0.5, (b.min[1] + b.max[1]) * 0.5, b.max[2] + width * 0.5];
        FreeCamera { position: RealPoint3d { x: centre[0], y: centre[1], z: centre[2] }, yaw: 0.0, pitch: -1.45, ..start }
    }

    /// The level drawn from `camera` (the walk keeping `walk`, as the app's
    /// does), then `overlay` over it; the LDR pixels, rows as read back.
    fn shoot(loaded: &LoadedLevel, caches: &mut ResourceCaches, camera: &FreeCamera, walk: &mut CameraClusterState, overlay: Option<&OverlayOut>) -> Vec<u8> {
        let gpu = crate::app::model_preview::next::harness::device::gpu_for("outside_bsp").expect("a GPU");
        let visible = visible_level(&loaded.level, &loaded.scene, camera, SIZE, false, walk);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = loaded.scene.frame(DebugColour::Game);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        for _ in 0..60 {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("outside bsp test") });
            let stats = run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            if stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                break;
            }
            caches.pipelines.wait_idle();
        }
        if let Some(out) = overlay {
            let renderer = OverlayRenderer::new(gpu, targets.depth.format);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("outside bsp test overlay") });
            renderer.draw(gpu, &mut encoder, &targets, &view, &OverlayInput { lines: out.lines.clone(), see_through: false, ..OverlayInput::default() });
            gpu.queue.submit([encoder.finish()]);
        }
        read_back_rgba8(gpu, &targets.ldr)
    }

    fn is_edge_green(p: &[u8]) -> bool {
        p[0] <= 8 && p[1] >= 247 && p[2] <= 8
    }

    /// The pixels of `EDGE_COLOUR`, as (column, row).
    fn green_pixels(pixels: &[u8]) -> Vec<(u32, u32)> {
        pixels.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| is_edge_green(&p[..])).map(|(i, _)| (i as u32 % SIZE[0], i as u32 / SIZE[0])).collect()
    }

    /// The screen rectangle (columns, rows as read back) `b` projects to.
    fn screen_rect(camera: &FreeCamera, b: &Aabb) -> ([f32; 2], [f32; 2]) {
        let view = camera.view(SIZE);
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for k in 0..8usize {
            let p: [f32; 3] = std::array::from_fn(|i| if k & (1 << i) != 0 { b.max[i] } else { b.min[i] });
            let c = view.clip(p);
            assert!(c[3] > 0.0, "the collision is in front of the camera");
            // The overlay shader negates clip y; the first row read back is the top.
            let s = [(c[0] / c[3] * 0.5 + 0.5) * SIZE[0] as f32, (c[1] / c[3] * 0.5 + 0.5) * SIZE[1] as f32];
            for i in 0..2 {
                lo[i] = lo[i].min(s[i]);
                hi[i] = hi[i].max(s[i]);
            }
        }
        (lo, hi)
    }

    fn check(game: GameId, scenario: &str) {
        let Some(loaded) = load(game, scenario) else { return };
        let gpu = crate::app::model_preview::next::harness::device::gpu_for("outside_bsp").expect("a GPU");
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let level = &loaded.level;
        let inside = loaded.start_camera();
        let outside = above(level, inside);
        let eye = |c: &FreeCamera| [c.position.x, c.position.y, c.position.z];
        let at = |c: &FreeCamera| RealPoint3d { x: c.position.x, y: c.position.y, z: c.position.z };
        let cluster = |c: &FreeCamera| level.collision.cluster_at(level.active, at(c));
        let leaf = |c: &FreeCamera| level.collision.leaf_at(level.active, at(c));
        assert!(cluster(&inside).is_some() && leaf(&inside).is_some(), "{scenario}: the spawn is in a leaf and a cluster");
        assert!(cluster(&outside).is_none() && leaf(&outside).is_none(), "{scenario}: above the collision is in no leaf or cluster");
        assert!(!camera_lost(level, eye(&inside)) && camera_lost(level, eye(&outside)), "{scenario}: lost follows the camera's leaf / cluster");
        assert_eq!(geometry_out(level).lines.write_depth, game == GameId::Halo2, "{scenario}: only Halo 2's lines write depth");

        // The transition, through the app's entry, one tab: in, out, in.
        let ctx = egui::Context::default();
        let tab = "outside_bsp_test";
        assert!(frame(&ctx, tab, &loaded, eye(&inside)).is_none(), "{scenario}: nothing added in the level");
        let added = frame(&ctx, tab, &loaded, eye(&outside)).expect("the wireframe outside");
        assert!(added.lines.vertices.iter().all(|v| [EDGE_COLOUR, WORLD_BOUNDS_COLOUR].contains(&v.colour)));
        assert_eq!(added.lines.triangles.is_empty(), !fills_invisible_surfaces(game) || geometry_out(level).lines.triangles.is_empty());
        assert!(frame(&ctx, tab, &loaded, eye(&inside)).is_none(), "{scenario}: gone again back inside");

        // The pictures: the walk enters at the spawn, then leaves (the
        // shaded view keeps the last cluster, as the app's does).
        let mut walk = CameraClusterState::default();
        let inside_pixels = shoot(&loaded, &mut caches, &inside, &mut walk, frame(&ctx, tab, &loaded, eye(&inside)).as_ref());
        let geometry = geometry_out(level);
        let bounds = level_world_bounds(level, &loaded.source);
        let wireframe = compose(&geometry, bounds.as_ref());
        let without = shoot(&loaded, &mut caches, &outside, &mut walk.clone(), None);
        let with = shoot(&loaded, &mut caches, &outside, &mut walk, Some(&wireframe));
        let (green_in, green_without, green_with) = (green_pixels(&inside_pixels), green_pixels(&without), green_pixels(&with));
        println!(
            "{scenario}: {} edges, {} triangles, bounds {bounds:?}; green pixels inside {}, outside without {}, outside with {}",
            geometry.lines.len(),
            geometry.lines.triangles.len() / 3,
            green_in.len(),
            green_without.len(),
            green_with.len()
        );
        let pixels = (SIZE[0] * SIZE[1]) as usize;
        assert!(green_with.len() > pixels / 200, "{scenario}: the wireframe shows ({} green pixels)", green_with.len());
        assert!(green_without.len() * 20 < green_with.len(), "{scenario}: the control frame has no wireframe ({} vs {})", green_without.len(), green_with.len());
        assert!(green_in.len() * 20 < green_with.len(), "{scenario}: inside, no wireframe ({} vs {})", green_in.len(), green_with.len());
        let (lo, hi) = screen_rect(&outside, &collision_box(level));
        let within = green_with.iter().filter(|&&(x, y)| (x as f32) >= lo[0] - 2.0 && (x as f32) <= hi[0] + 2.0 && (y as f32) >= lo[1] - 2.0 && (y as f32) <= hi[1] + 2.0).count();
        assert!(within * 100 >= green_with.len() * 95, "{scenario}: the green is where the collision projects ({within} of {} in {lo:?}..{hi:?})", green_with.len());
    }

    #[test]
    fn halo_ce_outside_the_bsp() {
        check(GameId::HaloCe, "levels\\test\\bloodgulch\\bloodgulch");
    }

    #[test]
    fn halo2_outside_the_bsp() {
        check(GameId::Halo2, "scenarios\\multi\\lockout\\lockout");
    }

    #[test]
    fn halo3_outside_the_bsp() {
        check(GameId::Halo3, "levels\\multi\\riverworld\\riverworld");
    }

    /// Only Halo CE's and Halo 2's Sapiens fill the invisible surfaces: a
    /// Halo 3 level with invisible surfaces gets lines only.
    #[test]
    fn only_halo_ce_and_halo2_fill_invisible_surfaces() {
        assert!(fills_invisible_surfaces(GameId::HaloCe) && fills_invisible_surfaces(GameId::Halo2));
        for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            assert!(!fills_invisible_surfaces(game));
        }
        let Some(loaded) = load(GameId::Halo3, "levels\\multi\\riverworld\\riverworld") else { return };
        let invisible = loaded.level.collision.bsps.iter().flat_map(|b| &b.structure.surfaces).filter(|s| s.flags & CollisionSurface::INVISIBLE != 0).count();
        let out = geometry_out(&loaded.level);
        println!("riverworld: {invisible} invisible surfaces, {} triangles", out.lines.triangles.len() / 3);
        assert!(out.lines.triangles.is_empty());
        assert!(out.lines.vertices.iter().all(|v| v.colour == EDGE_COLOUR));
    }

    fn load_zone_set(game: GameId, scenario: &str, zone_set: u16) -> Option<Arc<LoadedLevel>> {
        let var = crate::core::test_kits::kit_var(game).expect("a kit game");
        if std::env::var_os(var).is_none() {
            eprintln!("skip {scenario}: {var} not set");
            return None;
        }
        let request = LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: Some(blam_sim::scenario::scenario_zone_sets::BspSelection::ZoneSet(zone_set)),
        };
        Some(load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}")))
    }

    /// Two Reach cameras that see level geometry but are outside the active
    /// BSPs' leaves, as the game finds them (`scenario_leaf_index_from_point`:
    /// each active BSP's structure collision bsp3d, through its kd
    /// supernodes, first answer wins; MCC reach_tag_test `0x14008B660`).
    /// - m52 (-250.4, 107.3, 189.9) lies in m52_000's seam slab (z 174.2 to
    ///   218.7, `is seam` surfaces) that the night club m52_020 fills. Zone
    ///   set 0 (m52_000 + m52_001): lost. Zone set 2 (`m52_020_b`, adds
    ///   m52_020): in a cluster of BSP 3.
    /// - 30_settlement (111, 226.97, 40.5) is 5.8 units under the ground
    ///   (`30_settlement_040_b_cliff` at z 46.26): lost; 52 above it is in.
    ///
    /// Control: high above m52's world bounds (z 2073) stays lost in zone set 2.
    #[test]
    fn reach_cameras_follow_the_games_leaf_test() {
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        if let Some(m52) = load_zone_set(GameId::HaloReach, "levels\\solo\\m52\\m52", 0) {
            assert!(camera_lost(&m52.level, p(-250.4, 107.3, 189.9)), "m52 zone set 0: the seam slab is outside m52_000 and m52_001");
            assert!(!camera_lost(&m52.level, p(-250.4, 107.3, 160.0)), "m52 zone set 0: under the slab is m52_000's air");
        }
        if let Some(m52) = load_zone_set(GameId::HaloReach, "levels\\solo\\m52\\m52", 2) {
            let cluster = m52.level.collision.cluster_at(m52.level.active, RealPoint3d { x: -250.4, y: 107.3, z: 189.9 });
            assert_eq!(cluster.map(|c| c.bsp), Some(3), "m52 zone set 2: the night club's cluster");
            assert!(camera_lost(&m52.level, p(-250.4, 107.3, 3000.0)), "control: above the world");
        }
        if let Some(settlement) = load(GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement") {
            assert!(camera_lost(&settlement.level, p(111.0, 226.97, 40.5)), "30_settlement: under the ground");
            assert!(!camera_lost(&settlement.level, p(111.0, 226.97, 52.0)), "30_settlement: above the ground");
        }
    }

    /// The user's 35_island camera (issue 16), 4.7 above the ground in
    /// cluster 1 of `35_island`, whose collision BSP keeps 43541 planes in
    /// the packed node: the walk reads a node's plane as an unsigned word
    /// (Reach MCC Sapien `0x140532F60`, `movzx` at `0x140532FB1`), so a
    /// plane past 0x7FFF is a plane and the camera is in the level.
    /// Control: above the world bounds (z 626.4) it is lost.
    #[test]
    fn reach_planes_past_0x7fff_are_planes() {
        let Some(island) = load(GameId::HaloReach, "levels\\multi\\35_island\\35_island") else { return };
        let level = &island.level;
        let planes = level.collision.bsp(0).map_or(0, |b| b.structure.planes.len());
        assert!(planes > 0x8000, "35_island's collision BSP has {planes} planes, past a signed word");
        let eye = [-138.88, -369.43, -52.27];
        let at = RealPoint3d { x: eye[0], y: eye[1], z: eye[2] };
        let cluster = level.collision.cluster_at(level.active, at);
        assert_eq!(cluster.map(|c| (c.bsp, c.cluster)), Some((0, 1)), "the user's camera is in 35_island's cluster 1");
        assert!(!camera_lost(level, eye), "the user's camera is in the level");
        assert!(camera_lost(level, [eye[0], eye[1], 700.0]), "control: above the world");
    }
}
