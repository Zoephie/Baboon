//! POP-IN: how long a live view takes, from the level's first frame, until
//! its picture is whole, what its frames wait on meanwhile, and the gate
//! that shows nothing of it before then (`host::present`).
//!
//! The level shot draws a frame, waits for every pipeline, and draws again:
//! it never sees what the app's view shows while things build. The
//! measurement here draws as the panel does, a frame at the app's cadence
//! from the first, metering Halo 3's exposure from each frame's read-back,
//! and logs per frame what each frame left out and why.

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use crate::app::model_preview::next::games::halo3::exposure::{ExposureReadback, exposure_texture};
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
    use crate::app::model_preview::next::host::present::{PresentGate, WARM_SIZE, gated_level_frame};
    use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelClock, LevelMoment, advance_level, draw_until_ready, scene_at};
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render::OLD_TEXTURE_WAIT;
    use blam_render::render::FrameDesc;
    use blam_render::render::StageKind;
    use blam_render::render::run_frame;
    use blam_sim::visibility::visibility_collection::CameraClusterState;
    use crate::core::game::GameId;

    /// The build f15-2129's post chain: every full-screen stage's constants
    /// written into its source, so each value a stage takes is another
    /// shader (and another pipeline to build). The control's frame.
    fn bake_constants(frame: &mut FrameDesc) {
        let mut baked = Vec::new();
        for stage in &mut frame.stages {
            let StageKind::FullScreenWith { fragment, constants } = &stage.kind else { continue };
            let Some(shader) = frame.shaders.iter().find(|s| s.id() == *fragment) else { continue };
            let StageSource::Wgsl(source) = &shader.source else { continue };
            let bits: Vec<u32> = constants.iter().flatten().map(|v| v.to_bits()).collect();
            let shader = ShaderStage { label: shader.label, source: StageSource::Wgsl(format!("{source}\n// baked {bits:?}\n").into()), entry: shader.entry.clone() };
            stage.kind = StageKind::FullScreenWith { fragment: shader.id(), constants: constants.clone() };
            baked.push(shader);
        }
        frame.shaders.extend(baked);
    }

    /// What the encoder holds submitted and a fresh one in its place (the
    /// viewport's `submit_through`).
    fn submit_through(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        let fresh = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pop-in") });
        gpu.queue.submit([std::mem::replace(encoder, fresh).finish()]);
    }

    fn load(game: GameId, scenario: &str, selection: Option<blam_sim::scenario::scenario_zone_sets::BspSelection>) -> Arc<LoadedLevel> {
        load_level(LevelRequest {
            tags_root: crate::core::test_kits::kit_tags(game),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection,
        })
        .expect("the level loads")
    }

    /// The app's caches: textures decoded on its workers
    /// (`BABOON_POPIN_DECODERS` overrides the count).
    fn app_caches(gpu: &Gpu) -> ResourceCaches {
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let decoders = std::env::var("BABOON_POPIN_DECODERS").ok().and_then(|n| n.parse().ok()).unwrap_or_else(blam_render::cache::texture_cache::app_decoders);
        caches.textures.decode_on_workers(decoders, None);
        caches
    }

    /// The start camera's walk and the every-cluster walk (the gate's warm set).
    fn walks(loaded: &LoadedLevel, size: [u32; 2]) -> (VisibleSet, Arc<VisibleSet>) {
        let camera = loaded.start_camera();
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, false, &mut walk, LevelLayers::ALL_ON);
        let mut all = CameraClusterState::default();
        let warm = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, true, &mut all, LevelLayers::ALL_ON);
        (visible.visible, Arc::new(warm.visible))
    }

    /// `BABOON_POPIN=<game>:<scenario>[@<bsp>]` (riverworld with `1`): the
    /// level loaded, then drawn live at 60 frames a second from its start
    /// camera until a frame leaves nothing out and nothing builds, at most
    /// `BABOON_POPIN_SECONDS` (60). `BABOON_POPIN_BAKE=1`: f15-2129's post
    /// chain (constants in the source); `BABOON_POPIN_OLD=1`: the old
    /// texture wait; `BABOON_POPIN_GATE=1`: the app's gate (every cluster's
    /// draws asked for while it waits). Prints the waits per frame and the
    /// totals.
    #[test]
    fn level_pop_in() {
        let Ok(wanted) = std::env::var("BABOON_POPIN") else {
            eprintln!("skip: BABOON_POPIN not set");
            return;
        };
        let wanted = if wanted == "1" { "Halo3:levels\\multi\\riverworld\\riverworld".to_owned() } else { wanted };
        let (game, scenario) = wanted.split_once(':').expect("<game id>:<scenario path>");
        let (scenario, selection) = match scenario.split_once('@') {
            Some((s, bsp)) => (s, Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(bsp.parse().expect("a BSP index")))),
            None => (scenario, None),
        };
        let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id");
        let flag = |name: &str| std::env::var(name).is_ok_and(|v| v == "1");
        let (bake, old, gated) = (flag("BABOON_POPIN_BAKE"), flag("BABOON_POPIN_OLD"), flag("BABOON_POPIN_GATE"));
        OLD_TEXTURE_WAIT.set(old);
        let limit = std::env::var("BABOON_POPIN_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(60.0f64);
        let size = [1280, 720];
        let Some(gpu) = blam_render::harness::device::gpu_for("level_pop_in") else { return };
        let opened = Instant::now();
        let loaded = load(game, scenario, selection);
        let loaded_at = opened.elapsed().as_secs_f64();
        println!("pop-in: {wanted}: loaded in {loaded_at:.2} s (bake {bake}, old {old}, gate {gated}); steps {:?}", loaded.steps);
        let mut caches = app_caches(gpu);
        let targets = SceneTargets::new(gpu, size);
        let warm_targets = SceneTargets::new(gpu, WARM_SIZE);
        let camera = loaded.start_camera();
        let (visible, warm) = walks(&loaded, size);
        println!("pop-in: {} instances in view, {} in every cluster", visible.instances.len(), warm.instances.len());
        let view = camera.view(size);
        let mut clock = LevelClock::default();
        let mut exposure = ExposureReadback::default();
        let mut gate = PresentGate::default();
        let start = Instant::now();
        let mut screens = std::collections::HashSet::new();
        let (mut stable_at, mut first_whole) = (None, None);
        let mut frames = 0u32;
        while start.elapsed().as_secs_f64() < limit {
            let now = start.elapsed().as_secs_f64();
            let moment = clock.tick(now, true);
            advance_level(&loaded.scene, &camera, size, moment);
            let timed = scene_at(&loaded.scene.scene, moment.time);
            let mut frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            if bake {
                bake_constants(&mut frame);
            }
            for stage in &frame.stages {
                if let StageKind::FullScreen(id) | StageKind::FullScreenWith { fragment: id, .. } = &stage.kind {
                    screens.insert(*id);
                }
            }
            let halo3 = loaded.scene.halo3.as_ref();
            if let Some(halo3) = halo3 {
                halo3.state.meter_exposure(&exposure.collect(gpu));
            }
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("pop-in") });
            let stats = if gated {
                gated_level_frame(gpu, &frame, &timed, &visible, Some(&warm), &mut caches, &view, &mut encoder, &targets, &warm_targets, 1, &mut gate, submit_through)
            } else {
                run_frame(gpu, &frame, &timed, &visible, &mut caches, &view, &mut encoder, &targets)
            };
            if halo3.is_some()
                && let Some(texture) = exposure_texture(gpu, &mut caches, &frame, size)
            {
                exposure.copy(gpu, &mut encoder, &texture);
            }
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            frames += 1;
            let (pending, queued, textures) = (caches.pipelines.pending(), caches.pipelines.queued(), caches.textures.pending());
            if frames <= 5 || frames.is_multiple_of(30) || stats.draws_waiting == 0 {
                println!(
                    "pop-in frame {frames} t {now:.2}: {} draws; waiting {} (pipelines {}, screens {}, textures {}); pipelines held {} pending {pending} queued {queued}; textures pending {textures}",
                    stats.draws, stats.draws_waiting, stats.waiting_pipelines, stats.waiting_screens, stats.waiting_textures, caches.pipelines.len(),
                );
            }
            if stats.draws_waiting == 0 && first_whole.is_none() {
                first_whole = Some((frames, now));
            }
            if stats.draws_waiting == 0 && pending == 0 && textures == 0 && (!gated || gate.shown()) {
                stable_at = Some((frames, now));
                break;
            }
            let next = Duration::from_secs_f64(f64::from(frames) / 60.0);
            if let Some(rest) = next.checked_sub(start.elapsed()) {
                std::thread::sleep(rest);
            }
        }
        OLD_TEXTURE_WAIT.set(false);
        println!(
            "pop-in summary {wanted} bake {bake} old {old} gate {gated}: loaded {loaded_at:.2} s; first whole frame {first_whole:?}; stable (frame, s) {stable_at:?}; {frames} frames; {} pipelines, {} textures held, {} full-screen shaders seen",
            caches.pipelines.len(),
            caches.textures.store.len(),
            screens.len()
        );
    }

    /// Pixels of `a` and `b` (RGBA8) that differ by more than 2 in a channel.
    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(*y).any(|(p, q)| p.abs_diff(*q) > 2)).count()
    }

    /// One level through the gate as the app draws it: its first shown
    /// picture, then the same view drawn until built.
    ///
    /// - The first shown frame is the built frame (pixel for pixel).
    /// - The gate's first frame asks for every pipeline the view ever uses
    ///   (none is asked for after it), its textures pending or not.
    /// - Controls: the first frame, had it been shown, differs from the
    ///   built one; and with the old texture wait the first frame asks for
    ///   fewer pipelines (a draw meeting a pending texture asked for nothing
    ///   more until it landed).
    fn gate_level(game: GameId, var: &str, scenario: &str, file: &str) {
        let tags = crate::core::test_kits::kit_tags(game);
        if !tags.join(file).exists() {
            crate::core::test_kits::skip_missing(var, &tags.join(file));
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("the_first_shown_frame_is_the_built_frame") else { return };
        const SIZE: [u32; 2] = [640, 360];
        let loaded = load(game, scenario, None);
        let (visible, warm) = walks(&loaded, SIZE);
        let camera = loaded.start_camera();
        let view = camera.view(SIZE);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
        let targets = SceneTargets::new(gpu, SIZE);
        let warm_targets = SceneTargets::new(gpu, WARM_SIZE);

        // The control ordering's first frame: what it asks for.
        let old_asked = {
            let mut caches = app_caches(gpu);
            OLD_TEXTURE_WAIT.set(true);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("old first") });
            let mut gate = PresentGate::default();
            gated_level_frame(gpu, &frame, &timed, &visible, Some(&warm), &mut caches, &view, &mut encoder, &targets, &warm_targets, 1, &mut gate, submit_through);
            OLD_TEXTURE_WAIT.set(false);
            gpu.queue.submit([encoder.finish()]);
            // A frame drawn before anything was built: the control picture.
            let blank = read_back_rgba8(gpu, &targets.ldr);
            caches.pipelines.wait_idle();
            (caches.pipelines.len(), blank)
        };
        let (old_asked, blank) = old_asked;

        let mut caches = app_caches(gpu);
        let mut gate = PresentGate::default();
        let (mut early, mut shown, mut first_asked, mut first_waiting) = (None, None, 0, 0u32);
        let started = Instant::now();
        let mut frames = 0;
        while started.elapsed() < Duration::from_secs(300) {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gated") });
            let stats = gated_level_frame(gpu, &frame, &timed, &visible, Some(&warm), &mut caches, &view, &mut encoder, &targets, &warm_targets, 1, &mut gate, submit_through);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            frames += 1;
            if frames == 1 {
                first_waiting = stats.draws_waiting;
                first_asked = caches.pipelines.len();
                early = Some(read_back_rgba8(gpu, &targets.ldr));
            }
            if gate.shown() {
                shown = Some(read_back_rgba8(gpu, &targets.ldr));
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        let shown_after = started.elapsed().as_secs_f64();
        let shown = shown.expect("the gate opened");
        let early = early.expect("a first frame");
        let report = gate.report();
        let built_stats = draw_until_ready(gpu, &frame, &timed, &visible, &mut caches, &view, &targets);
        let built = read_back_rgba8(gpu, &targets.ldr);
        let asked = caches.pipelines.len();
        let (stale, early_off) = (differing(&shown, &built), differing(&early, &built));
        println!(
            "gate {game:?} {scenario}: loaded in {:.2} s, shown after {frames} frames ({shown_after:.2} s); pipelines asked: first frame {first_asked}, old ordering's first {old_asked}, in all {asked}; shown vs built {stale} px, first frame ({first_waiting} waiting) vs built {early_off} px; built {} draws, {} waiting; report {report:?}",
            loaded.elapsed.as_secs_f64(),
            built_stats.draws,
            built_stats.draws_waiting,
        );
        assert!(built_stats.draws > 0, "the view draws");
        assert_eq!(stale, 0, "the first shown frame is the built frame");
        assert_eq!(first_asked, asked, "the first frame asked for every pipeline the view uses");
        // Controls: a frame drawn before anything was built (fresh caches,
        // every pipeline and texture pending) differs from the built one, so
        // the comparison sees a picture that is not whole. The gate's own
        // first frame is only reported: it can leave out draws that add
        // nothing from this view (a30 left 3 out under a cold shader cache
        // and still matched the built picture), and with a warm cache it can
        // be whole.
        let blank_off = differing(&blank, &built);
        println!("gate {game:?}: a frame before anything was built differs from the built one at {blank_off} px");
        assert!(blank_off > 0, "control: a frame drawn before anything was built differs from the built one");
        assert!(frames == 1 || old_asked < first_asked, "control: the old texture wait asks for fewer pipelines in its first frame");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_halo1() {
        gate_level(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a30\\a30", "levels/a30/a30.scenario");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_halo2() {
        gate_level(GameId::Halo2, "BLAM_TEST_H2EK", "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa", "scenarios/solo/03a_oldmombasa/03a_oldmombasa.scenario");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_halo3() {
        gate_level(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\riverworld\\riverworld", "levels/multi/riverworld/riverworld.scenario");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_odst() {
        gate_level(GameId::Halo3Odst, "BLAM_TEST_ODSTEK", "levels\\atlas\\sc100\\sc100", "levels/atlas/sc100/sc100.scenario");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_reach() {
        gate_level(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\multi\\30_settlement\\30_settlement", "levels/multi/30_settlement/30_settlement.scenario");
    }

    #[test]
    fn the_first_shown_frame_is_the_built_frame_halo4() {
        gate_level(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\z11_valhalla\\z11_valhalla", "levels/multi/z11_valhalla/z11_valhalla.scenario");
    }
}

/// POP-IN: Halo 3's exposure meter in a still view, its surfaces read back
/// in bursts as the GPU returns them (every 6 frames, 6 at a time).
#[cfg(test)]
mod meter {
    use blam_sim::render::camera_fx_settings::{Exposure, ExposureMeter};

    fn exposure() -> Exposure {
        Exposure { auto: true, stops: 0.0, min: -10.0, max: 10.0, brightness: 0.0, blend_speed: 0.1, delay: 0.33 }
    }

    /// The still view: each frame drawn at the meter's exposure `e` gives
    /// the surface `L + e` (L = −2: the view settles at 2 stops), read back
    /// six frames at a time. `per_surface`: the meter takes one update per
    /// surface ([`ExposureMeter::step`]); else the old one update a frame,
    /// reusing the queue while nothing comes back. Returns the exposure per
    /// frame and, per frame, whether a surface came back.
    fn still_view(per_surface: bool, frames: usize) -> (Vec<f32>, Vec<bool>) {
        let x = exposure();
        let mut meter = ExposureMeter::default();
        let (mut drawn, mut out, mut arrived) = (Vec::new(), Vec::with_capacity(frames), Vec::with_capacity(frames));
        for frame in 0..frames {
            drawn.push(-2.0 + meter.exposure);
            let back: Vec<f32> = if frame % 6 == 5 { std::mem::take(&mut drawn) } else { Vec::new() };
            arrived.push(!back.is_empty());
            if per_surface {
                meter.step(&x, &back);
            } else {
                for &m in &back {
                    meter.sampled(m);
                }
                meter.update(&x);
            }
            out.push(meter.exposure);
        }
        (out, arrived)
    }

    /// One update per surface: the exposure changes only on frames a
    /// surface came back, rises to the view's 2 stops without swinging past,
    /// and comes to rest (the same value, bit for bit, ever after: its last
    /// steps fall under a float's step, as the game's do). Control: one
    /// update a frame moves the exposure on frames no surface came back.
    #[test]
    fn a_still_views_meter_comes_to_rest_and_steps_only_on_its_surfaces() {
        const FRAMES: usize = 400_000;
        let (exposure, arrived) = still_view(true, FRAMES);
        let moved_without = (1..FRAMES).filter(|&k| !arrived[k] && exposure[k] != exposure[k - 1]).count();
        let last_change = (1..FRAMES).rev().find(|&k| exposure[k] != exposure[k - 1]).unwrap_or(0);
        let peak = exposure.iter().copied().fold(f32::MIN, f32::max);
        let rest = exposure[FRAMES - 1];
        println!("per surface: rests at {rest} stops from frame {last_change}, peak {peak}");
        assert_eq!(moved_without, 0, "no surface, no step");
        assert!(last_change < FRAMES - 10_000, "the meter comes to rest (last change at frame {last_change})");
        assert!((rest - 2.0).abs() < 0.01 && peak <= 2.01, "it settles at the view's 2 stops, not swinging past them ({rest}, peak {peak})");

        let (old, old_arrived) = still_view(false, 10_000);
        let old_moved_without = (1..10_000).filter(|&k| !old_arrived[k] && old[k] != old[k - 1]).count();
        println!("control, one update a frame: {old_moved_without} frames moved with no surface back");
        assert!(old_moved_without > 0, "control: one update a frame steps on stale surfaces");
    }
}
