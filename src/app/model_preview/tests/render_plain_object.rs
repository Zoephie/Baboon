//! Tests of the renderer's plain object frame (`blam_render::render::render_plain_object`)
//! that build their frames through the app's loads and kits.
#![allow(unused_imports)]
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_render_targets::DEPTH_CLEAR;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_states::CullKey;
#[allow(unused_imports)]
use blam_render::render::render_debug::grid_line_color;
#[allow(unused_imports)]
use blam_render::render::render_scene::Scene;
#[allow(unused_imports)]
use blam_render::render::render_stages::StageKind;
#[allow(unused_imports)]
use blam_render::render::render_visibility::VisibleSet;
#[allow(unused_imports)]
use blam_render::render_methods::render_method_submit::MaterialEntry;
#[allow(unused_imports)]
use blam_sim::models::models::BatchOutline;


use std::sync::{Arc, RwLock};

use blam_render::render::render_plain_object::*;
use blam_render::render::render::{ModelGpuFrame, RenderMode};

/// What the background and Render Backfaces pick is read at draw time:
/// baking a frame on a light background with back faces drawn turns the
/// same material's wire colour and culling, with no rebuild.
#[test]
fn the_background_and_backfaces_are_read_live() {
    let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
    let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
    let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.1; 3], &[]);
    frame.show_backfaces = false;
    let live = Arc::new(RwLock::new(Live::of(&frame)));
    let wire = PlainObjectMaterial {
        role: Role::Model,
        outline: BatchOutline::Triangles,
        overlay: false,
        colour: Tone::Fixed([0.5; 3]),
        wire: Tone::Wire,
        slots: None,
        live: Arc::clone(&live),
    };
    let grid = PlainObjectMaterial {
        role: Role::Grid,
        outline: BatchOutline::Lines,
        overlay: false,
        colour: Tone::GridLine,
        wire: Tone::GridLine,
        slots: None,
        live: Arc::clone(&live),
    };
    let dark = wire.entry(WIRE).unwrap();
    assert_eq!((dark.colour, dark.state.cull), (unit(WIRE_ON_DARK), CullKey::BACK));
    assert_eq!(grid.entry(GRID).unwrap().colour, grid_line_color([0.1; 3]));
    frame.background = [0.9; 3];
    frame.show_backfaces = true;
    *live.write().unwrap() = Live::of(&frame);
    let light = wire.entry(WIRE).unwrap();
    assert_eq!((light.colour, light.state.cull), (unit(WIRE_ON_LIGHT), CullKey::NONE));
    assert_eq!(grid.entry(GRID).unwrap().colour, grid_line_color([0.9; 3]));
}

/// The frame follows the render mode: Wireframe draws no shaded stage;
/// Solid with the grid clears, lays the grid, then shades; a wireframe
/// overlay follows the shading; a hover adds its stages last, the first
/// clearing depth.
#[test]
fn the_frame_follows_the_render_mode() {
    let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
    let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
    let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.1, 0.2, 0.3], &[]);
    let names = |frame: &ModelGpuFrame| plain_object_frame(frame).stages.iter().map(|stage| stage.name).collect::<Vec<_>>();
    frame.render_mode = RenderMode::Wireframe;
    frame.show_grid = false;
    frame.overlay_batches.clear();
    frame.highlight.clear();
    assert_eq!(names(&frame), ["clear", "wireframe"]);
    frame.render_mode = RenderMode::Solid;
    frame.show_grid = true;
    assert_eq!(names(&frame), ["clear", "grid", "shaded"]);
    frame.render_mode = RenderMode::TexturedWireframe;
    frame.highlight = vec![0];
    assert_eq!(names(&frame), ["clear", "grid", "shaded", "wireframe", "highlight depth", "highlight fill", "highlight edges"]);
    let desc = plain_object_frame(&frame);
    assert!(matches!(desc.stages[0].kind, StageKind::Clear));
    assert_eq!(desc.stages[0].clear.and_then(|clear| clear.color), Some([0.1f32 as f64, 0.2f32 as f64, 0.3f32 as f64, 1.0]));
    assert_eq!(desc.stages[4].clear.and_then(|clear| clear.depth), Some(DEPTH_CLEAR));
    assert!(desc.stages[4].targets.color.is_empty(), "depth alone");
    assert!(desc.stages.iter().all(|stage| stage.targets.inputs.is_empty()), "no stage reads a target");
    assert_eq!(helper_stages(&frame).len(), 4, "the wireframe and the highlight go over a game's frame");
}

/// Merged into another scene, the helpers keep their parts pointing at
/// their own materials and meshes, and every instance is visible.
#[test]
fn merging_moves_ids_past_the_scenes() {
    let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
    let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
    let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
    let mut frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.0; 3], &[]);
    frame.show_grid = true;
    let built = plain_object_scene(&frame);
    eprintln!("NOTE empty test model: {} meshes, {} materials, notes {:?}", built.scene.meshes.len(), built.scene.materials.len(), built.notes);
    let mut scene = Scene { meshes: built.scene.meshes.clone(), materials: built.scene.materials.iter().map(|m| MaterialEntry { passes: Arc::clone(&m.passes) }).collect(), ..Scene::default() };
    let mut visible = VisibleSet::default();
    built.merge_into(&mut scene, &mut visible);
    assert_eq!(scene.meshes.len(), 2 * built.scene.meshes.len());
    assert_eq!(visible.instances.len(), built.scene.instances.len());
    for (at, _) in &visible.instances {
        let instance = &scene.instances[*at as usize];
        let mesh = &scene.meshes[instance.mesh.0 as usize];
        assert!(instance.mesh.0 as usize >= built.scene.meshes.len());
        assert!(mesh.desc.parts.iter().all(|part| (part.material.0 as usize) >= built.scene.materials.len() && (part.material.0 as usize) < scene.materials.len()));
    }
}

/// The gate (SW-2): kit objects drawn by the GL preview with Game Shaders
/// off and by [`plain_object_frame`], from the same loaded frame and
/// camera, compared over the pixels either draws: at least [`DRAWN_MATCH`]
/// within 1.5/255. Cases cover Textured (each game's detail rule), Solid
/// with the wireframe overlay and the grid, Wireframe, and the Material
/// Editor's hover. The control, which must fail, is the frame drawn from a
/// camera turned 0.3 radians.
#[cfg(all(test, target_os = "macos"))]
mod plain_object_gate {
    #[allow(unused_imports)]
    use blam_render::render::render::ModelGpuFrame;
    #[allow(unused_imports)]
    use blam_render::render::render::RenderMode;
    #[allow(unused_imports)]
    use blam_sim::render::render_view::View;
    use blam_render::render::render_plain_object::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::SHOT_SIZE;
    use crate::app::model_preview::harness::shot::Shot;
    use crate::app::model_preview::harness::shot::ShotOptions;
    use crate::app::model_preview::harness::shot::shot_frame;
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::shot::shoot_into;
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use blam_tags::game::GameId;
    use crate::app::model_preview::state::ModelRenderMode;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    struct Case {
        game: GameId,
        model: &'static str,
        kind: &'static str,
        mode: ModelRenderMode,
        grid: bool,
        highlight: bool,
    }

    const fn case(game: GameId, model: &'static str, kind: &'static str, mode: ModelRenderMode, grid: bool, highlight: bool) -> Case {
        Case { game, model, kind, mode, grid, highlight }
    }

    const CASES: [Case; 8] = [
        case(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::Halo3, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::SolidWireframe, true, false),
        case(GameId::Halo3, "objects\\vehicles\\phantom\\phantom", "vehicle", ModelRenderMode::Wireframe, false, false),
        case(GameId::Halo3, "objects\\vehicles\\phantom\\phantom", "vehicle", ModelRenderMode::Textured, false, true),
        case(GameId::HaloCe, "characters\\cyborg\\cyborg", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::Halo2, "objects\\characters\\masterchief\\masterchief", "biped", ModelRenderMode::Textured, false, false),
        case(GameId::HaloReach, "objects\\characters\\spartans\\spartans", "biped", ModelRenderMode::Textured, true, false),
        case(GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief", "biped", ModelRenderMode::Textured, false, false),
    ];

    fn draw(gpu: &Gpu, caches: &mut ResourceCaches, frame: &ModelGpuFrame, built: &PlainObjectScene) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let desc = plain_object_frame(frame);
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let visible = built.visible();
        built.bake(frame);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &desc, &built.scene, &visible, caches, &view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
    }

    /// How many pixels either picture draws (off the background), and how
    /// many of those match.
    fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let mut union = 0;
        let mut matched = 0;
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a[..3].iter().zip(&b[..3]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched)
    }

    #[test]
    fn plain_objects_match_the_gl_preview() {
        let Some(gpu) = device::gpu_for("plain_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        let mut ran = 0;
        for case in &CASES {
            let label = format!("{:?} {} {:?}{}{}", case.game, case.model, case.mode, if case.grid { " grid" } else { "" }, if case.highlight { " hover" } else { "" });
            let Some(source) = kit_source(case.game) else {
                eprintln!("NOTE {label}: kit skipped");
                continue;
            };
            ran += 1;
            let shot = Shot { model: case.model.to_owned(), shaders: false, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(case.kind.to_owned()) };
            let mut options = ShotOptions::new(case.game);
            options.mode = Some(case.mode);
            options.grid = case.grid;
            if case.highlight {
                options.highlight = Some(String::new());
            }
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let built = plain_object_scene(frame);
            for note in &built.notes {
                eprintln!("NOTE {label}: {note}");
            }
            eprintln!(
                "NOTE {label}: {} meshes, {} materials, {} visible batches, {} highlighted, textures {}",
                built.scene.meshes.len(),
                built.scene.materials.len(),
                frame.visible_batches.len(),
                frame.highlight.len(),
                frame.textures.is_some()
            );
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let (ours, stats) = draw(gpu, &mut caches, frame, &built);
            let gl = golden_pixels("plain_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {label}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
            let (union, matched) = drawn_match(&gl, &ours, background);
            let share = matched as f64 / union.max(1) as f64;
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            let (control, _) = draw(gpu, &mut caches, &turned, &built);
            let (control_union, control_matched) = drawn_match(&gl, &control, background);
            let control_share = control_matched as f64 / control_union.max(1) as f64;
            eprintln!("NOTE {label}: drawn {matched} of {union} ({:.2}%); control (turned 0.3 rad) {:.2}%", 100.0 * share, 100.0 * control_share);
            if stats.draws == 0 {
                failures.push(format!("{label}: the wgpu picture drew nothing"));
                continue;
            }
            if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
            }
            if union < 1000 {
                failures.push(format!("{label}: only {union} pixels drawn"));
            }
            if share < DRAWN_MATCH {
                failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * share, 100.0 * DRAWN_MATCH));
                // How much of the difference the slots' generated chain
                // carries: GL's slot upload builds it with the driver's
                // `glGenerateMipmap` (its own tie rule); ours rounds halves
                // up. If the match moves with the rule, the chain is the
                // cause (and GL must upload the CPU chain, as its dx9 maps
                // do); if not, look elsewhere.
                let retied = plain_object_scene_tied(frame, SlotTies::Down);
                let (down, _) = draw(gpu, &mut caches, frame, &retied);
                let (down_union, down_matched) = drawn_match(&gl, &down, background);
                let changed = ours.as_chunks::<4>().0.iter().zip(down.as_chunks::<4>().0.iter()).filter(|(a, b)| a != b).count();
                eprintln!(
                    "NOTE {label}: slot mip ties down: {:.2}% match ({changed} pixels differ from ties up)",
                    100.0 * down_matched as f64 / down_union.max(1) as f64
                );
            }
            if control_share >= DRAWN_MATCH {
                failures.push(format!("{label}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_share));
            }
        }
        eprintln!("NOTE plain object gate: {ran} of {} cases ran", CASES.len());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

