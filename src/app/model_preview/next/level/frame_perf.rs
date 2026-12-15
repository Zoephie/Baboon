//! FRAME-PERF: where a live level view's frame time goes.
//!
//! The panel's per-frame path ([`super::super::host::panel`]) drawn the way
//! the app draws it: the walk (`visible_level_layered`, run whenever the
//! camera moves), the stepped layers (`advance_level`), the frame
//! (`layered_frame`) and the executor (`run_frame`: plan, prepare, record),
//! then the GPU. Each frame's CPU stages are timed, the GPU's passes by
//! timestamp queries where the adapter has them, and the frame's counts
//! (draws, instances, pipeline switches, bind groups, bytes written)
//! printed. A measurement, not a test: nothing is asserted.

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::collections::HashMap;
    use std::time::Instant;

    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
    use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level, draw_until_ready, scene_at};
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use crate::app::model_preview::next::level::scene_build::starting_camera;
    use crate::app::model_preview::next::stages::executor::{FRAME_CACHES_OFF, STAGE_TIMER, StageTimer};
    use crate::app::model_preview::next::gpu::readback::read_back_rgba8;
    use crate::app::model_preview::next::stages::{FrameStats, run_frame};
    use blam_sim::visibility::visibility_collection::CameraClusterState;
    use crate::core::game::GameId;

    /// Timestamps the query set holds: two per render pass.
    const QUERIES: u32 = 1024;

    fn load(game: GameId, scenario: &str, selection: Option<blam_sim::scenario::scenario_zone_sets::BspSelection>) -> std::sync::Arc<LoadedLevel> {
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

    fn percentile(values: &[f64], p: f64) -> f64 {
        if values.is_empty() {
            return 0.0;
        }
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted[((sorted.len() - 1) as f64 * p).round() as usize]
    }

    /// The cameras: `BABOON_PERF_CAMERAS="x,y,z,yaw,pitch;..."`, else the
    /// overview (above the structure) and the start (the first spawn).
    fn cameras(loaded: &LoadedLevel) -> Vec<(String, FreeCamera)> {
        let start = loaded.start_camera();
        if let Ok(spec) = std::env::var("BABOON_PERF_CAMERAS") {
            return spec
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|one| {
                    let v: Vec<f32> = one.split(',').map(|n| n.trim().parse().expect("a number")).collect();
                    let mut camera = start;
                    camera.position.x = v[0];
                    camera.position.y = v[1];
                    camera.position.z = v[2];
                    camera.yaw = v[3];
                    camera.pitch = v[4];
                    (one.trim().to_owned(), camera)
                })
                .collect();
        }
        vec![("overview".to_owned(), starting_camera(&loaded.scene.scene)), ("start".to_owned(), start)]
    }

    /// Resolve the frame's timestamps, wait for the GPU, and read them:
    /// per pass, its stage and its GPU microseconds, and the frame's span
    /// (the first pass's start to the last pass's end, microseconds): on a
    /// tiler passes overlap, so their sum overstates the frame.
    fn read_timestamps(gpu: &Gpu, set: &wgpu::QuerySet, names: &[&'static str], encoder: wgpu::CommandEncoder) -> (Vec<(&'static str, f64)>, f64) {
        let mut encoder = encoder;
        let count = names.len() as u32 * 2;
        let bytes = u64::from(count.max(2)) * 8;
        let resolve = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf resolve"), size: bytes, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false });
        let read = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf read"), size: bytes, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        if count > 0 {
            encoder.resolve_query_set(set, 0..count, &resolve, 0);
            encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, bytes);
        }
        gpu.queue.submit([encoder.finish()]);
        if count == 0 {
            let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) });
            return (Vec::new(), 0.0);
        }
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) });
        let data = read.slice(..).get_mapped_range().expect("the timestamps' bytes");
        let ticks: Vec<u64> = data.chunks(8).map(|c| u64::from_le_bytes(c.try_into().expect("eight bytes"))).collect();
        drop(data);
        read.unmap();
        let period = f64::from(gpu.queue.get_timestamp_period());
        let first = ticks.iter().step_by(2).copied().filter(|&t| t > 0).min().unwrap_or(0);
        let last = ticks.iter().skip(1).step_by(2).copied().max().unwrap_or(0);
        let span = last.saturating_sub(first) as f64 * period / 1000.0;
        (names.iter().enumerate().map(|(i, name)| (*name, ticks[2 * i + 1].saturating_sub(ticks[2 * i]) as f64 * period / 1000.0)).collect(), span)
    }

    #[derive(Default)]
    struct Samples {
        walk: Vec<f64>,
        advance: Vec<f64>,
        frame: Vec<f64>,
        plan: Vec<f64>,
        prepare: Vec<f64>,
        record: Vec<f64>,
        run: Vec<f64>,
        cpu: Vec<f64>,
        gpu_wait: Vec<f64>,
        gpu_passes: Vec<f64>,
        gpu_span: Vec<f64>,
        passes: HashMap<&'static str, Vec<f64>>,
    }

    fn line(name: &str, values: &[f64]) -> String {
        format!("{name} {:.2}/{:.2}", percentile(values, 0.5), percentile(values, 0.95))
    }

    /// `BABOON_PERF=<game>:<scenario>[@<bsp>]`: the level drawn from each
    /// camera for `BABOON_PERF_FRAMES` (120) frames once built, the clock
    /// stepping 1/60 s a frame. `BABOON_PERF_MOVE=1`: the camera turns a
    /// little each frame, so the walk runs every frame (a flying camera);
    /// else it runs once (a still camera, as the panel keys it).
    /// `BABOON_PERF_SIZE=<w>x<h>` (2460x1568, the user's view).
    /// Prints, per camera, the median/p95 milliseconds of each stage and
    /// the frame's counts.
    #[test]
    fn level_frame_perf() {
        let Ok(wanted) = std::env::var("BABOON_PERF") else {
            eprintln!("skip: BABOON_PERF not set");
            return;
        };
        let (game, scenario) = wanted.split_once(':').expect("<game id>:<scenario path>");
        let (scenario, selection) = match scenario.split_once('@') {
            Some((s, bsp)) => (s, Some(blam_sim::scenario::scenario_zone_sets::BspSelection::SingleBsp(bsp.parse().expect("a BSP index")))),
            None => (scenario, None),
        };
        let game = GameId::ALL.iter().copied().find(|g| format!("{g:?}") == game).expect("a game id");
        let frames: usize = std::env::var("BABOON_PERF_FRAMES").ok().and_then(|n| n.parse().ok()).unwrap_or(120);
        let moving = std::env::var("BABOON_PERF_MOVE").is_ok_and(|v| v == "1");
        let size: [u32; 2] = std::env::var("BABOON_PERF_SIZE")
            .ok()
            .and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.trim().parse().ok()?, h.trim().parse().ok()?])))
            .unwrap_or([2460, 1568]);
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("level_frame_perf") else { return };
        let timed_gpu = gpu.has(wgpu::Features::TIMESTAMP_QUERY);
        let loaded = load(game, scenario, selection);
        println!("perf {wanted}: loaded in {:.2} s; {} instances, {} meshes, {} materials; size {size:?}, moving {moving}, GPU timestamps {timed_gpu}", loaded.elapsed.as_secs_f64(), loaded.scene.scene.instances.len(), loaded.scene.scene.meshes.len(), loaded.scene.scene.materials.len());
        let mut caches = ResourceCaches::new(gpu, Budget::default());
        let targets = SceneTargets::new(gpu, size);
        let layers = LevelLayers::ALL_ON;
        let mut time = 0.0f32;
        for (name, base) in cameras(&loaded) {
            // Built first: every pipeline and texture this view draws.
            let mut state = CameraClusterState::default();
            let visible = visible_level_layered(&loaded.level, &loaded.scene, &base, size, false, &mut state, layers);
            advance_level(&loaded.scene, &base, size, LevelMoment::still(time));
            let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
            let warm = draw_until_ready(gpu, &frame, &scene_at(&loaded.scene.scene, time), &visible.visible, &mut caches, &base.view(size), &targets);
            println!("perf {wanted} [{name}] built: {} draws, {} waiting, {} clusters, {} instances in view", warm.draws, warm.draws_waiting, visible.clusters.len(), visible.visible.instances.len());
            let mut samples = Samples::default();
            let mut walked = visible;
            let mut last = FrameStats::default();
            for k in 0..frames {
                let mut camera = base;
                if moving {
                    camera.yaw += 0.01 * ((k % 2) as f32 * 2.0 - 1.0);
                }
                time += 1.0 / 60.0;
                let started = Instant::now();
                if moving {
                    let t = Instant::now();
                    walked = visible_level_layered(&loaded.level, &loaded.scene, &camera, size, false, &mut state, layers);
                    samples.walk.push(t.elapsed().as_secs_f64() * 1e3);
                }
                let t = Instant::now();
                advance_level(&loaded.scene, &camera, size, LevelMoment { time, dt: 1.0 / 60.0 });
                samples.advance.push(t.elapsed().as_secs_f64() * 1e3);
                let t = Instant::now();
                let mut frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
                if let Ok(names) = std::env::var("BABOON_PERF_DROP") {
                    frame.stages.retain(|s| !names.split(',').any(|n| s.name == n));
                }
                samples.frame.push(t.elapsed().as_secs_f64() * 1e3);
                let timed = scene_at(&loaded.scene.scene, time);
                let set = timed_gpu.then(|| gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("perf"), ty: wgpu::QueryType::Timestamp, count: QUERIES }));
                if let Some(set) = &set {
                    STAGE_TIMER.set(Some(StageTimer { set: set.clone(), capacity: QUERIES, names: Vec::new() }));
                }
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("perf") });
                let t = Instant::now();
                let stats = run_frame(gpu, &frame, &timed, &walked.visible, &mut caches, &camera.view(size), &mut encoder, &targets);
                samples.run.push(t.elapsed().as_secs_f64() * 1e3);
                samples.cpu.push(started.elapsed().as_secs_f64() * 1e3);
                samples.plan.push(f64::from(stats.plan_us) / 1e3);
                samples.prepare.push(f64::from(stats.prepare_us) / 1e3);
                samples.record.push(f64::from(stats.record_us) / 1e3);
                let names = STAGE_TIMER.take().map(|timer| timer.names).unwrap_or_default();
                let t = Instant::now();
                let (passes, span) = match &set {
                    Some(set) => read_timestamps(gpu, set, &names, encoder),
                    None => {
                        gpu.queue.submit([encoder.finish()]);
                        let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) });
                        (Vec::new(), 0.0)
                    }
                };
                samples.gpu_wait.push(t.elapsed().as_secs_f64() * 1e3);
                caches.end_frame();
                let mut per_frame: HashMap<&'static str, f64> = HashMap::new();
                for (pass, us) in &passes {
                    *per_frame.entry(pass).or_default() += us / 1e3;
                }
                samples.gpu_passes.push(per_frame.values().sum());
                samples.gpu_span.push(span / 1e3);
                for (pass, ms) in per_frame {
                    samples.passes.entry(pass).or_default().push(ms);
                }
                last = stats;
            }
            println!(
                "perf {wanted} [{name}] ms median/p95: cpu {} = walk {} + advance {} + frame {} + run_frame {} (plan {}, prepare {}, record {}); gpu span {} (passes summed {}); submit+wait {}",
                line("", &samples.cpu),
                line("", &samples.walk),
                line("", &samples.advance),
                line("", &samples.frame),
                line("", &samples.run),
                line("", &samples.plan),
                line("", &samples.prepare),
                line("", &samples.record),
                line("", &samples.gpu_span),
                line("", &samples.gpu_passes),
                line("", &samples.gpu_wait),
            );
            println!(
                "perf {wanted} [{name}] counts: {} clusters, {} instances in view; {} stages, {} draws, {} instances drawn, {} triangles, {} pipeline switches, {} bind groups made, {} KiB uniforms, {} KiB records, {} texture uploads, {} mesh uploads, {} waiting",
                walked.clusters.len(),
                walked.visible.instances.len(),
                last.stages,
                last.draws,
                last.instances,
                last.triangles,
                last.pipeline_switches,
                last.bind_groups_made,
                last.uniform_bytes / 1024,
                last.record_bytes / 1024,
                last.texture_uploads,
                last.mesh_uploads,
                last.draws_waiting,
            );
            let mut passes: Vec<(&'static str, f64, f64)> = samples.passes.iter().map(|(n, v)| (*n, percentile(v, 0.5), percentile(v, 0.95))).collect();
            passes.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (pass, median, p95) in passes.iter().take(25) {
                println!("perf {wanted} [{name}] gpu pass {pass}: {median:.3}/{p95:.3} ms");
            }
        }
    }

    /// Pixels of `a` and `b` (RGBA8) that differ at all.
    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count()
    }

    /// FRAME-PERF on z11_valhalla at the base camera (the user's "inside
    /// the base"): each optimisation off alone draws the picture drawn with
    /// all of them on, pixel for pixel; a still frame makes under half the
    /// bind groups (it takes the last frame's texture groups). Control: a
    /// frame without its albedo differs, so the comparison sees a change.
    #[test]
    fn valhalla_draws_the_same_picture_with_the_frame_caches() {
        same_picture_with_the_frame_caches(GameId::Halo4, "BLAM_TEST_H4EK", "levels\\multi\\z11_valhalla\\z11_valhalla", Some((83.22, 98.97, 4.46, -2.0, -0.5)), "albedo", &[]);
    }

    /// FRAME-PERF on s3d_reactor at the user's camera (its tag grades
    /// colour and turns lightshafts on): as above, but the lightshafts. On
    /// the game's quarter-size `aux_small` (downsampled by
    /// `downsample_4x4_gaussian`'s bilinear taps, blurred there, read back
    /// bilinearly) they differ from the full-size approximation by a few
    /// levels where the shafts reach (expected: the full-size form was
    /// "equal in extent, not in sampling").
    #[test]
    fn reactor_draws_the_same_picture_with_the_frame_caches() {
        same_picture_with_the_frame_caches(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\multi\\s3d_reactor\\s3d_reactor", Some((-28.62, -21.96, 4.35, 0.6, -0.35)), "halo3 albedo", &[("lightshafts", 16)]);
    }

    /// FRAME-PERF on 30_settlement at its start: as for valhalla, with its
    /// screen lights drawn over their rectangles (`reach::lights::light_rect`).
    /// Drawn over the whole screen, the lights used to light ~2000 far pixels
    /// of the distant tower by up to 20–35 levels, every one outside every
    /// light's rectangle: there the position rebuilt from a far depth
    /// (`world_at`) is imprecise and fell inside a light's reach. The game
    /// draws each light's sphere or frustum, so a pixel whose view ray misses
    /// the sphere takes nothing; `fs_light` now discards those
    /// (closest approach of the ray against the attenuation end), and the two
    /// paths draw the same picture (the diagnostic below still counts any
    /// difference inside or outside the rectangles).
    #[test]
    fn settlement_draws_the_same_picture_with_the_frame_caches() {
        same_picture_with_the_frame_caches(GameId::HaloReach, "BLAM_TEST_HREK", "levels\\multi\\30_settlement\\30_settlement", None, "albedo", &[]);
    }

    /// The largest channel difference between `a` and `b` (RGBA8).
    fn largest_difference(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
    }

    /// `scenario` from `camera` (x, y, z, yaw, pitch; else its start), every
    /// FRAME-PERF optimisation on, against each one off alone
    /// (`executor::FRAME_PARTS`): the same picture, but for `expected`
    /// parts, whose pictures may differ by up to their level. A still
    /// frame makes under half the bind groups of one with them all off.
    /// Control: dropping the `control` stage differs.
    fn same_picture_with_the_frame_caches(game: GameId, var: &str, scenario: &str, at: Option<(f32, f32, f32, f32, f32)>, control: &str, expected: &[(&str, u8)]) {
        use crate::app::model_preview::next::stages::executor::{FRAME_PART_OFF, FRAME_PARTS};
        let tags = crate::core::test_kits::kit_tags(game);
        let file = format!("{}.scenario", scenario.replace('\\', "/"));
        if !tags.join(&file).exists() {
            crate::core::test_kits::skip_missing(var, &tags.join(&file));
            return;
        }
        let Some(gpu) = crate::app::model_preview::next::harness::device::gpu_for("same_picture_with_the_frame_caches") else { return };
        const SIZE: [u32; 2] = [640, 400];
        let loaded = load(game, scenario, None);
        let mut camera = loaded.start_camera();
        if let Some(at) = at {
            (camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch) = at;
        }
        let layers = LevelLayers::ALL_ON;
        let mut state = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut state, layers);
        advance_level(&loaded.scene, &camera, SIZE, LevelMoment::still(0.0));
        let timed = scene_at(&loaded.scene.scene, 0.0);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        let draw = |caches: &mut ResourceCaches, frame: &crate::app::model_preview::next::stages::FrameDesc| {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame caches") });
            let stats = run_frame(gpu, frame, &timed, &visible.visible, caches, &view, &mut encoder, &targets);
            gpu.queue.submit([encoder.finish()]);
            caches.end_frame();
            (stats, read_back_rgba8(gpu, &targets.ldr))
        };
        // A picture drawn built, with fresh caches; the frame made under the
        // same switches (some change the frame's stages).
        let picture = |part: Option<&'static str>, all_off: bool| {
            FRAME_PART_OFF.set(part);
            FRAME_CACHES_OFF.set(all_off);
            let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            draw_until_ready(gpu, &frame, &timed, &visible.visible, &mut caches, &view, &targets);
            let (first, _) = draw(&mut caches, &frame);
            let (second, pixels) = draw(&mut caches, &frame);
            FRAME_PART_OFF.set(None);
            FRAME_CACHES_OFF.set(false);
            // The HDR's non-finite pixels (what the composite clamps).
            let hdr = crate::app::model_preview::next::gpu::readback::read_back_rgba16f(gpu, &targets.hdr);
            let non_finite = hdr.chunks(4).filter(|p| p[..3].iter().any(|&h| !crate::app::model_preview::next::gpu::readback::half_to_f32(h).is_finite())).count();
            println!("frame caches: part {part:?} all off {all_off}: {non_finite} HDR pixels not finite");
            (first, second, pixels, frame, caches)
        };
        let (_, all_off, off_pixels, _, _) = picture(None, true);
        let (_, on, on_pixels, frame, mut caches) = picture(None, false);
        let (_, _, again, _, _) = picture(None, false);
        let name = scenario.rsplit('\\').next().unwrap_or("level");
        let save = |tag: &str, pixels: &[u8]| {
            if let Ok(dir) = std::env::var("BABOON_PERF_DIFF_DIR") {
                image::save_buffer(format!("{dir}/{name}-{tag}.png"), pixels, SIZE[0], SIZE[1], image::ExtendedColorType::Rgba8).expect("saved");
            }
        };
        save("on", &on_pixels);
        println!(
            "frame caches {name}: {} draws; bind groups a still frame {} on, {} all off; all off differs at {} px (max {}); drawn again {} px",
            on.draws, on.bind_groups_made, all_off.bind_groups_made, differing(&off_pixels, &on_pixels), largest_difference(&off_pixels, &on_pixels), differing(&again, &on_pixels)
        );
        assert!(on.draws > 300 && on.draws_waiting == 0 && all_off.draws_waiting == 0, "the view draws, built");
        assert_eq!(differing(&again, &on_pixels), 0, "a still view draws the same picture twice");
        let mut failures = Vec::new();
        for part in FRAME_PARTS {
            let (_, stats, pixels, _, _) = picture(Some(part), false);
            save(part, &pixels);
            let (count, largest) = (differing(&pixels, &on_pixels), largest_difference(&pixels, &on_pixels));
            let allowed = expected.iter().find(|(p, _)| *p == part).map_or(0, |(_, level)| *level);
            println!("frame caches {name}: {part} off: {} draws, {count} px differ (max {largest}, allowed {allowed})", stats.draws);
            // Where the screen lights' rectangles left a differing pixel.
            if part == "lights"
                && let Some(lighting) = loaded.scene.reach.as_ref().and_then(|reach| reach.lighting.as_ref())
            {
                use crate::app::model_preview::next::games::reach::lights::{light_rect, lights_for_view};
                let eye = [camera.position.x, camera.position.y, camera.position.z];
                let rects: Vec<[f32; 4]> = lights_for_view(&lighting.lights.lights, eye, lighting.lights.max)
                    .into_iter()
                    .map(|(i, _)| {
                        let l = &lighting.lights.lights[i];
                        let [x0, y0, x1, y1] = light_rect(&view, l.position, l.attenuation[0]);
                        // In the read-back rows, as the renderer lays them
                        // (y = −y: row = (NDC y + 1) / 2 × height), the rows
                        // `vs_light` draws the rectangle over.
                        [(x0 + 1.0) * 0.5 * SIZE[0] as f32, (y0 + 1.0) * 0.5 * SIZE[1] as f32, (x1 + 1.0) * 0.5 * SIZE[0] as f32, (y1 + 1.0) * 0.5 * SIZE[1] as f32]
                    })
                    .collect();
                let (mut inside, mut outside) = (0, 0);
                for (k, (a, b)) in pixels.chunks(4).zip(on_pixels.chunks(4)).enumerate() {
                    if a == b {
                        continue;
                    }
                    let (x, y) = ((k as u32 % SIZE[0]) as f32 + 0.5, (k as u32 / SIZE[0]) as f32 + 0.5);
                    if rects.iter().any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]) {
                        inside += 1;
                    } else {
                        outside += 1;
                    }
                }
                println!("frame caches {name}: {} lights drawn; differing pixels inside a rectangle {inside}, outside every one {outside}", rects.len());
                assert_eq!(inside, 0, "the rectangles change only pixels no light reaches");
            }
            if largest > allowed {
                failures.push(format!("{part}: {count} px, max {largest} > {allowed}"));
            }
        }
        assert!(failures.is_empty(), "each part off alone draws the same picture: {failures:?}");
        assert!(on.bind_groups_made * 2 < all_off.bind_groups_made, "a still frame takes its texture groups from the last");

        let mut dark = frame.clone();
        dark.stages.retain(|stage| stage.name != control);
        assert!(dark.stages.len() < frame.stages.len(), "control: the frame has a {control} stage");
        let (_, without) = draw(&mut caches, &dark);
        assert!(differing(&without, &on_pixels) > 1000, "control: a frame without its {control} stage differs");
    }
}
