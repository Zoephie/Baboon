//! The editor's game FOV, layer toggles and material resolver at two m10
//! locations. A scorch decal should hide distant silhouettes; the ramp
//! should actually show the geometry behind its perforations.

use super::*;
use blam_render::cache::{ResourceCaches, cache_budget::Budget};
use blam_render::main::main_game::{LevelRequest, load_level};
use blam_render::rasterizer::{SceneTargets, rasterizer_readback::read_back_depth, read_back_hdr, read_back_rgba8};
use blam_render::render::render::run_frame;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_layer_filter::{Layer, LevelLayers, layered_frame, visible_level_layered};
use blam_render::render::render_structure::InstanceOrigin;
use blam_tags::game::GameId;
use blam_tags::math::floating_point_tools::half_to_f32;

const SIZE: [u32; 2] = [784, 500];

/// The level targets store rows bottom first.
fn region([left, top, right, bottom]: [usize; 4]) -> impl Iterator<Item = usize> {
    let [w, h] = SIZE.map(|n| n as usize);
    (top..bottom).flat_map(move |y| (left..right).map(move |x| (h - 1 - y) * w + x))
}

#[test]
fn m10_wall_decals_and_grate_cutouts_keep_their_coverage() {
    let game = GameId::HaloReach;
    let tags_root = crate::core::test_kits::kit_tags(game);
    let file = tags_root.join("levels/solo/m10/m10.scenario");
    if !file.is_file() {
        crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
        return;
    }
    let Some(gpu) = blam_render::harness::device::gpu_for("m10 wall and grate") else { return };
    let loaded = load_level(LevelRequest {
        host: crate::app::model_preview::load::render_host::render_host(),
        tags_root, game, kit_root: None, definitions_root: crate::core::bundled::locate_definitions_root(),
        scenario: "levels\\solo\\m10\\m10".to_owned(), document: None, selection: None,
    }).expect("m10 loads");
    let mut caches = ResourceCaches::new(gpu, Budget::default());
    let mut camera = loaded.start_camera();
    camera.fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, SIZE);
    let all = LevelLayers::ALL_ON;
    let mut draw = |pose: [f32; 5], layers, omit_grate| {
        [camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch] = pose;
        let walked = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut CameraClusterState::default(), layers);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let mut scene = scene_at(&loaded.scene.scene, 0.0);
        if omit_grate {
            for (i, origin) in loaded.scene.origins.iter().enumerate() {
                if matches!(origin, InstanceOrigin::Instance { bsp: 2, index: 1953..=1955 }) {
                    omit_part(&mut scene, i, 1);
                }
            }
        }
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let targets = SceneTargets::for_frame(gpu, SIZE, &frame);
        let view = camera.view(SIZE);
        if caches.pipelines.is_empty() {
            // First visit: make only the wall's runtime decals cold. A frame
            // waiting for them must leave the last complete picture intact.
            let mut bare = frame.clone();
            for stage in &mut bare.stages {
                if stage.select.tags.intersects(DrawableTags::DECAL.union(DrawableTags::DECAL_BUMP)) {
                    stage.select.tags = DrawableTags(0);
                }
            }
            let ready = draw_until_ready(gpu, &bare, &scene, &walked.visible, &mut caches, &view, &targets);
            assert!(ready.errors.is_empty() && !ready.picture_held && ready.draws_waiting == 0, "{ready:?}");
            let prior = read_back_rgba8(gpu, &targets.ldr);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let cold = run_frame(gpu, &frame, &scene, &walked.visible, &mut caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            assert!(cold.waiting_pipelines > 0 && cold.picture_held && cold.stages == 0 && cold.errors.is_empty(), "{cold:?}");
            assert!(read_back_rgba8(gpu, &targets.ldr) == prior, "partial decal frame was presented");
        }
        let stats = draw_until_ready(gpu, &frame, &scene, &walked.visible, &mut caches, &view, &targets);
        assert!(stats.errors.is_empty() && !stats.picture_held && stats.draws_waiting == 0, "{pose:?}: {stats:?}");
        (read_back_rgba8(gpu, &targets.ldr), read_back_depth(gpu, &targets.depth), read_back_hdr(gpu, &targets.hdr))
    };

    for y in [39.39, 39.13] {
        let pose = [66.55, y, -6.12, std::f32::consts::PI, -0.3695];
        let (wall, ..) = draw(pose, all, false);
        let (no_trees, ..) = draw(pose, all.without(Layer::Decorators), false);
        let (bare, ..) = draw(pose, all.without(Layer::Decals), false);
        let panel = || region([325, 200, 610, 345]);
        assert!(panel().filter(|&p| bare[p * 4].saturating_sub(wall[p * 4]) > 24).count() > 1_000, "missing burn decal at {pose:?}");
        assert!(panel().all(|p| wall[p * 4].abs_diff(no_trees[p * 4]) <= 2), "hidden trees cut the decal at {pose:?}");
    }
    for pose in [[150.71, 55.10, 0.36, -0.68, -0.46], [151.43, 51.20, -1.46, 1.07, -0.22]] {
        let (_, depth, hdr) = draw(pose, all, false);
        let (_, behind, _) = draw(pose, all, true);
        let ramp = || region([390, 190, 526, 275]);
        let covered = ramp().filter(|&p| depth[p] > behind[p]).count();
        let open = ramp().filter(|&p| depth[p] == behind[p] && behind[p] > 0.0).count();
        assert!(covered > 500 && open > 500, "{pose:?}: {covered} metal pixels, {open} background pixels");
        assert!(ramp().all(|p| half_to_f32(hdr[p * 4]) < 0.5), "unlit clear in a grate opening at {pose:?}");
    }
}
