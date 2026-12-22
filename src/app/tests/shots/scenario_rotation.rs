//! Exercise the editor, scene audio and real viewport callbacks together.
//! Offscreen presentation has no compositor or vsync. Keep one submission
//! in flight, and report the wait for its predecessor separately.
//! `BABOON_ROTATION` selects `monaco` (default), `h2`, `h3`, `odst`, `m10`,
//! `h4` or `h2amp`. `m10_walk` exercises Reach's lighting transitions
//! through the live viewport including first-use shader and texture loads.
//! `b30`, `voi` and `m020` select campaign alternatives
//! for the CE, H3 and H4 multiplayer cases. No turn may leave a draw waiting
//! or hold its picture once the view has settled. Audio checks cover the active level world, planned owners
//! and offline mixer progress; they do not verify audibility, Wwise voice
//! starts or physical output.
use super::*;
use crate::app::model_preview::next::host::{panel::LevelView, state::with_tab_state};
use blam_render::render::views::render_view::ViewportResources;
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};

#[cfg(target_os = "macos")]
fn thread_time_us() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: t is writable for the duration of this synchronous clock read.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    assert_eq!(result, 0);
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1_000
}

struct Window {
    /// Optional serialized control: charge the current submission's wait
    /// inside the sample so its results are ready at the next retrieval.
    completed: bool,
    state: RenderState,
    view: wgpu::TextureView,
    size: [u32; 2],
    previous: Option<wgpu::SubmissionIndex>,
    /// Keep unpaced turns synchronized with the real-time offline mixer.
    /// Leave unset for deterministic one-sixtieth steps and stress tests.
    realtime: Option<Instant>,
}

impl Window {
    fn new(h: &mut Harness) -> Self {
        let state = h.recording.as_ref().unwrap().wgpu.clone().unwrap();
        let size = h.screen * h.ctx.pixels_per_point();
        let [width, height] = [size.x, size.y].map(|v| v.round() as u32);
        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scenario movement"), size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: state.target_format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
        });
        let mut renderer = state.renderer.write();
        for (id, delta) in h.recording.as_mut().unwrap().textures.drain(..) {
            renderer.update_texture(&state.device, &state.queue, id, &delta);
        }
        drop(renderer);
        Self { state, size: [width, height], view: texture.create_view(&Default::default()), previous: None,
            realtime: std::env::var_os("BABOON_ROTATION_REALTIME").map(|_| Instant::now()),
            completed: std::env::var_os("BABOON_ROTATION_COMPLETED").is_some() }
    }

    fn finish(&mut self) {
        if let Some(index) = self.previous.take() {
            self.state.device.poll(wgpu::PollType::Wait {
                submission_index: Some(index), timeout: Some(Duration::from_secs(30)),
            }).expect("previous frame completed");
        }
    }

    fn frame(&mut self, h: &mut Harness, events: Vec<egui::Event>) -> [f64; 7] {
        h.time += self.realtime.as_mut().map_or(1.0 / 60.0, |last| {
            let now = Instant::now();
            let dt = now.duration_since(*last);
            *last = now;
            dt.as_secs_f64()
        });
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
            time: Some(h.time), focused: true, events, ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(h.pixels_per_point);
        let start = Instant::now();
        let mut output = h.ctx.run_ui(input, |ui| h.app.run_frame(ui));
        let ui = start.elapsed();
        let primitives = h.ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(primitives.iter().any(|p| matches!(p.primitive, egui::epaint::Primitive::Callback(_))));
        let prepared = start.elapsed();
        let (device, queue) = (&self.state.device, &self.state.queue);
        let screen = ScreenDescriptor { size_in_pixels: self.size, pixels_per_point: output.pixels_per_point };
        let mut renderer = self.state.renderer.write();
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in deltas {
                renderer.update_texture(device, queue, id, &delta);
            }
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(device, queue, &mut encoder, &primitives, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scenario movement"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view, depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
        }
        let encoded = start.elapsed();
        let command = encoder.finish();
        let finished = start.elapsed();
        let submission = queue.submit(commands.into_iter().chain([command]));
        let queued = start.elapsed();
        for id in output.textures_delta.free.drain() {
            renderer.free_texture(&id);
        }
        drop(renderer);
        let submitted = start.elapsed();
        self.finish();
        self.previous = Some(submission);
        if self.completed { self.finish(); }
        let total = start.elapsed();
        [ui, submitted - prepared, total - submitted, total, encoded - prepared, finished - encoded, queued - finished]
            .map(|t| t.as_secs_f64() * 1000.0)
    }
}

#[test]
#[ignore = "local MCC kits, GPU and scene audio; run one process per scenario"]
fn scenario_rotation_frame_cost() {
    type RotationCamera = (&'static str, Option<[f32; 5]>);
    const ZANZIBAR_SUN_YAW: f32 = 132f32.to_radians();
    const ZANZIBAR_SUN_PITCH: f32 = 20f32.to_radians();

    let rotation = std::env::var_os("BABOON_ROTATION").unwrap_or_else(|| "monaco".into());
    let (game, subtree, leaf, cameras): (_, _, _, &[RotationCamera]) =
        match rotation.to_str().expect("BABOON_ROTATION must be valid UTF-8") {
            "b30" => (GameId::HaloCe, "levels/b30", "b30.scenario", &[("island", None)]),
            "voi" => (GameId::Halo3, "levels/solo/040_voi", "040_voi.scenario", &[("voi", None)]),
            "m020" => (GameId::Halo4, "environments/solo/m020", "m020.scenario", &[("crater", None)]),
            "monaco" => (
                GameId::HaloCe, "levels/monaco", "monaco.scenario",
                &[
                    ("harbor", Some([-129.87, 96.13, 3.79, 5.50, -0.10])),
                    ("billboard", Some([114.71, -119.80, 4.98, 1.3744, 0.10])),
                    ("bridge", Some([125.45, -99.55, 11.52, 1.90, -0.12])),
                    ("water", Some([7.53, 11.05, 2.15, -2.98, -0.11])),
                ],
            ),
            // The portal and instanced door in halo2_instances_draw_through_the_clusters_that_list_them.
            "h2" => (
                GameId::Halo2, "scenarios/solo/03a_oldmombasa", "03a_oldmombasa.scenario",
                &[("east alley", Some([-592.0, -626.3, 2.6, 0.0, 0.0]))],
            ),
            // The user camera from effects_sort_with_patchy_fog_in_the_shared_transparent_sort.
            "h3" => (
                GameId::Halo3, "levels/multi/guardian", "guardian.scenario",
                &[("man cannon and fog", Some([-0.14, 0.19, 17.29, 3.15, -0.32]))],
            ),
            // The city opening used by the ODST first-picture gate, with its structure,
            // objects and decorators. Use the same start_camera() as that gate.
            "odst" => (
                GameId::Halo3Odst, "levels/atlas/sc100", "sc100.scenario",
                &[("city opening", None)],
            ),
            "m10" => (
                GameId::HaloReach, "levels/solo/m10", "m10.scenario",
                &[
                    ("farm", Some([149.05, 56.43, 2.63, 2.424, 0.156])),
                    ("falls", Some([213.89, 113.36, 2.40, 1.8091, 0.6802])),
                ],
            ),
            "m10_walk" => (GameId::HaloReach, "levels/solo/m10", "m10.scenario", &[("start", None)]),
            // The frame-cache regression's base view and the west launch-pad particle test.
            "h4" => (
                GameId::Halo4, "levels/multi/z11_valhalla", "z11_valhalla.scenario",
                &[
                    ("inside base", Some([83.22, 98.97, 4.46, -2.0, -0.5])),
                    ("west launch pads", Some([87.51, 93.62, 8.34, 3.118, -0.904])),
                ],
            ),
            // The sun-facing fog/sky regression and the Station 7 stencil regression.
            "h2amp" => (
                GameId::Halo2Amp, "levels/sway/ca_zanzibar", "ca_zanzibar.scenario",
                &[
                    ("sun and fog", Some([-16.24, -4.85, 6.37, ZANZIBAR_SUN_YAW, ZANZIBAR_SUN_PITCH])),
                    ("Station 7", Some([10.32, 14.55, 7.24, std::f32::consts::FRAC_PI_2, 0.0])),
                ],
            ),
            other => panic!("unknown BABOON_ROTATION {other:?}; use b30, monaco, h2, voi, h3, odst, m10, m10_walk, m020, h4 or h2amp"),
        };
    let trace = std::env::var_os("BABOON_TRACE_SUBMISSION").is_some();
    let profile = std::env::var_os("BABOON_ROTATION_PROFILE").is_some();
    let stages = match std::env::var("BABOON_ROTATION_STAGES").as_deref() {
        Ok("split") => 2,
        Ok("prepare") => 1,
        _ => 0,
    };
    // Compare in the same scene and process. Counterbalance the order so
    // first-turn uploads and gradual load changes do not always hit one side.
    let compare = profile && std::env::var_os("BABOON_ROTATION_COMPARE").is_some();
    let comparison = match std::env::var("BABOON_ROTATION_COMPARE").as_deref() {
        Ok("stages") => "reach_stages",
        Ok("occlusion") => "occlusion",
        Ok("latency") => "query_latency",
        Ok("finish") => "uniform_last",
        Ok("campaign") => "campaign",
        _ => "reach_draws",
    };
    let whole_turn = matches!(comparison, "occlusion" | "query_latency" | "uniform_last" | "campaign");
    let sustained = profile && std::env::var_os("BABOON_ROTATION_SUSTAIN").is_some();
    let mut h = Harness::shooting();
    h.app.audio.start_benchmark_output();
    h.app.model.prefs.scene_sound.enabled = true;
    h.screen = egui::vec2(1920.0, 1080.0);
    h.pixels_per_point = 2.0;
    h.frame(Vec::new());
    let entries = install_kit_subtree(&mut h, &crate::core::test_kits::kit_tags(game), game, subtree);
    let entry = entry_ending_with(&entries, leaf);
    let key = entry.key.clone();
    let tab = crate::app::model_preview::preview_panel_title(entry.group_tag);
    h.app.select_entry(key.clone(), &h.ctx.clone());
    let started = Instant::now();
    let view = loop {
        h.frame(Vec::new());
        let view = with_tab_state::<LevelView, _>(&h.ctx, &key, |v| v.clone());
        let inner = view.0.lock().unwrap();
        assert!(inner.error.is_none(), "{:?}", inner.error);
        if inner.visible.is_some() {
            drop(inner);
            break view;
        }
        let started_load = inner.started;
        drop(inner);
        if !started_load && h.painted.iter().any(|s| s == tab) {
            h.click(tab, 0);
        }
        assert!(started.elapsed().as_secs() < 180, "{leaf} failed to open");
        std::thread::yield_now();
    };
    let size = || view.0.lock().unwrap().visible.as_ref().unwrap().0.size;
    for _ in 0..4 {
        let [w, hgt] = size();
        if [w, hgt] == [2460, 1568] { break; }
        h.screen += egui::vec2(2460.0 - w as f32, 1568.0 - hgt as f32) / h.ctx.pixels_per_point();
        h.frame(Vec::new());
    }
    let center = h.paint_callback_rects()[0].center();
    let mut window = Window::new(&mut h);
    for &(name, pose) in cameras {
        let (position, yaw) = {
            let mut inner = view.0.lock().unwrap();
            let loaded = inner.loaded.as_ref().unwrap();
            let mut camera = loaded.start_camera();
            if let Some(pose) = pose {
                [camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch] = pose;
            }
            inner.camera = Some((loaded.id, camera));
            inner.colour = blam_render::render::render_debug_structure::DebugColour::Game;
            inner.paused = false;
            ([camera.position.x, camera.position.y, camera.position.z], camera.yaw)
        };
        let press = |pressed| egui::Event::PointerButton {
            pos: center, button: egui::PointerButton::Middle, pressed, modifiers: Default::default(),
        };
        window.frame(&mut h, vec![egui::Event::PointerMoved(center)]);
        let warm = Instant::now();
        loop {
            window.frame(&mut h, vec![]);
            let renderer = window.state.renderer.read();
            let ready = renderer.callback_resources.get::<ViewportResources>().is_some_and(ViewportResources::level_settled);
            let audio = h.app.audio.benchmark_audio();
            if ready && audio.0 > 0 && audio.1 > 0 && audio.2 > 0 { break; }
            assert!(warm.elapsed().as_secs() < 150, "{name}: GPU {ready}, audio {audio:?}, gate {:?}", view.0.lock().unwrap().gate_report());
        }
        assert_eq!(size(), [2460, 1568]);
        assert!(view.0.lock().unwrap().gate_report().unwrap().shown);
        if rotation == "m10_walk" {
            blam_render::render::render::TRACE_SUBMISSION.set(trace);
            m10_walk(&mut h, &mut window, &view);
            blam_render::render::render::TRACE_SUBMISSION.set(false);
            return;
        }
        window.frame(&mut h, vec![press(true)]);
        let offset = |k: usize| 44.0 * (std::f32::consts::TAU * k as f32 / 60.0).sin();
        if compare && matches!(comparison, "uniform_last" | "campaign") {
            // Each layout has its own pipelines. Exercise both over the same
            // headings before comparing steady-state command encoding.
            for layout in [Some(comparison), None] {
                blam_render::render::render::FRAME_PART_OFF.set(layout);
                for k in 1..=60 {
                    window.frame(&mut h, vec![egui::Event::PointerMoved(center + egui::vec2(offset(k), 0.0))]);
                }
                let start = Instant::now();
                loop {
                    window.frame(&mut h, vec![]);
                    if window.state.renderer.read().callback_resources.get::<ViewportResources>()
                        .is_some_and(ViewportResources::level_settled) { break; }
                    assert!(start.elapsed().as_secs() < 150, "{name}: layout warmup {layout:?}");
                }
                window.finish();
                println!("warmup {name} one turn off={layout:?}");
            }
        }
        let cycles = if sustained { 24 } else if profile { 6 } else { 2 };
        for cycle in 0..cycles {
            blam_render::render::render::TRACE_SUBMISSION.set(trace);
            blam_render::render::render::PROFILE_STAGES.set(stages);
            #[cfg(target_os = "macos")]
            if stages != 0 || profile {
                blam_render::render::render::PROFILE_CPU_CLOCK.set(Some(thread_time_us));
            }
            let mut costs = Vec::new();
            let before = h.app.audio.benchmark_audio();
            let mut samples = Vec::new();
            let mut phases = Vec::with_capacity(60);
            let mut pending = 0;
            let mut held = 0;
            let mut waits = [0u64; 5];
            let mut queries = [0u64; 3];
            let mut clipped = 0u64;
            let mut layout_draws = 0u64;
            let mut timing = [0u64; 4];
            let mut worst = (0.0, 0);
            for k in 1..=60 {
                if compare {
                    // Pair adjacent frames, flipping the side at each new
                    // cycle so every heading gets three samples of each.
                    // Interleave whole turns for rolling queries and layouts.
                    let control = if whole_turn {
                        matches!(cycle % 6, 0 | 3 | 4) ^ (cycle / 6 % 2 == 1)
                    } else { (cycle + k) % 2 == 1 };
                    blam_render::render::render::FRAME_PART_OFF.set(control.then_some(comparison));
                }
                let dx = offset(k);
                let times = window.frame(&mut h, vec![egui::Event::PointerMoved(center + egui::vec2(dx, 0.0))]);
                if times[3] > worst.0 { worst = (times[3], k); }
                samples.push(times);
                let inner = view.0.lock().unwrap();
                let camera = inner.visible.as_ref().unwrap().0.camera;
                assert!(((camera.yaw - yaw + dx * 0.005) * 0.5).sin().abs() < 0.0005, "{name} step {k}: yaw {}", camera.yaw);
                assert_eq!([camera.position.x, camera.position.y, camera.position.z], position);
                let renderer = window.state.renderer.read();
                let stats = renderer.callback_resources.get::<ViewportResources>().unwrap().last_stats().unwrap();
                if stages != 0 {
                    costs.push(stats.stage_costs.clone());
                }
                if profile {
                    layout_draws += u64::from(stats.uniform_last_draws);
                    phases.push((stats.plan_us, stats.prepare_us, stats.record_us, stats.draws, stats.uniform_bytes,
                        stats.viewport_finish_us, stats.viewport_submit_us, stats.reused_bindings, stats.submissions));
                }
                if trace {
                    eprintln!("turn {name} {cycle}:{k} plan={} prepare={} record={} encode={} total={} draws={} uniforms={}",
                        stats.plan_us, stats.prepare_us, stats.record_us, (times[1]*1000.0) as u64, (times[3]*1000.0) as u64, stats.draws, stats.uniform_bytes);
                }
                assert!(stats.errors.is_empty(), "{:?}", stats.errors);
                for (total, count) in queries.iter_mut().zip([stats.occlusion_issued, stats.occlusion_returned, stats.occlusion_rejected]) {
                    *total += u64::from(count);
                }
                for (total, count) in timing.iter_mut().zip(stats.query_timing) { *total += count; }
                clipped += u64::from(stats.occlusion_clipped);
                pending += usize::from(stats.draws_waiting != 0);
                held += usize::from(stats.picture_held);
                for (sum, n) in waits.iter_mut().zip([u64::from(stats.waiting_pipelines), u64::from(stats.waiting_screens),
                    u64::from(stats.waiting_textures), stats.texture_uploads, stats.mesh_uploads]) {
                    *sum += n;
                }
            }
            blam_render::render::render::TRACE_SUBMISSION.set(false);
            blam_render::render::render::PROFILE_STAGES.set(0);
            blam_render::render::render::PROFILE_CPU_CLOCK.set(None);
            if compare {
                blam_render::render::render::FRAME_PART_OFF.set(None);
                let assignment = if whole_turn { "cycles-0-3-4-invert-every-six" } else { "even-cycle-plus-zero-based-step" };
                println!("comparison {name} {cycle} control={assignment} off={comparison} completed={}", window.completed);
                println!("layout {name} {cycle} draws={layout_draws}");
            }
            window.finish();
            if game == GameId::HaloReach {
                println!("occlusion {name} {cycle} issued={} returned={} rejected={}", queries[0], queries[1], queries[2]);
                println!("latency {name} {cycle} batches={} elapsed_us={} gpu_ns={} fresh={} clipped={clipped}", timing[0], timing[1], timing[2], timing[3]);
            }
            for (k, stages) in costs.iter().enumerate() {
                for stage in stages {
                    if stage.draws != 0 || stage.prepare_us >= 100 {
                        println!("cost {name} {cycle} {k} {} {} {} {} {} {}", stage.prepare_us,
                            stage.finish_us.map_or(-1, i64::from), stage.draws, stage.groups, stage.pipelines, stage.name);
                        if let Some(cpu) = stage.prepare_cpu_us {
                            println!("cpu {name} {cycle} {k} {cpu} {} {} {} {}", stage.finish_cpu_us.map_or(-1, |us| us as i64),
                                stage.storage, stage.empty_storage, stage.name);
                            if stage.finish_us.is_some() {
                                println!("preceding {name} {cycle} {k} {} {} {}", stage.preceding_us, stage.preceding_cpu_us, stage.name);
                            }
                        }
                    }
                }
            }
            for (k, ((plan, prepare, record, draws, bytes, finish, submit, reused, submissions), times)) in phases.iter().zip(&samples).enumerate() {
                for (label, [finish_wall, submit_wall, finish_cpu, submit_cpu]) in ["prefix", "albedo", "tail"].into_iter().zip(submissions) {
                    println!("submission {name} {cycle} {k} {label} {finish_wall} {submit_wall} {finish_cpu} {submit_cpu}");
                }
                println!("viewport {name} {cycle} {k} {finish} {submit} {reused}");
                println!("phase {name} {cycle} {k} {plan} {prepare} {record} {draws} {bytes} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
                    times[0], times[4], times[5], times[6], times[2], times[3]);
            }
            let audio = h.app.audio.benchmark_audio();
            assert!(audio.0 > 0 && audio.1 > 0 && audio.2 > before.2, "{before:?} -> {audio:?}");
            let summary = |i: usize| {
                let mut values: Vec<_> = samples.iter().map(|s| s[i]).collect();
                values.sort_by(f64::total_cmp);
                format!("{:.2}/{:.2}/{:.2}", values[29], values[56], values[59])
            };
            println!("{name} cycle={cycle} size={:?} audio={audio:?} consumed={} ms median/p95/max ui+audio={} encode+submit={} wait={} total={} worst_step={} pending={pending} held={held} resources={waits:?} over33={}",
                size(), audio.2-before.2, summary(0), summary(1), summary(2), summary(3), worst.1, samples.iter().filter(|s| s[3] > 33.33).count());
            // The view settled at its first heading. What a turn brings into
            // view must be warm too: a draw still waiting holds the picture.
            assert_eq!((pending, held), (0, 0),
                "{name} cycle {cycle}: (pending, held) frames; pipelines, screens, textures, texture and mesh uploads: {waits:?}");
        }
        window.frame(&mut h, vec![press(false)]);
    }
    window.finish();
}

/// Read the actual panel target before any retry at the same pose. A still
/// that waits for the pipelines would miss the brief flash on the first
/// approach to the stump. A held picture must keep the previous LDR bytes.
fn m10_walk(h: &mut Harness, window: &mut Window, view: &LevelView) {
    let gpu = blam_render::rasterizer::Gpu::from_host(
        window.state.device.clone(), window.state.queue.clone(), &window.state.adapter,
    );
    let mut previous = Vec::new();
    let mut capture = |name: &str, pose: [f32; 5], [left, top, right, bottom]: [usize; 4], settle: bool| {
        {
            let mut inner = view.0.lock().unwrap();
            let (_, camera) = inner.camera.as_mut().unwrap();
            [camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch] = pose;
        }
        let started = Instant::now();
        let mut held = 0;
        loop {
            window.frame(h, Vec::new());
            let renderer = window.state.renderer.read();
            let resources = renderer.callback_resources.get::<ViewportResources>().unwrap();
            let stats = resources.last_stats().unwrap();
            assert!(stats.errors.is_empty(), "{stats:?}");
            let ids = resources.view_ids();
            assert_eq!(ids.len(), 1);
            let target = resources.targets(ids[0]).unwrap();
            assert_eq!(target.size, [2460, 1568]);
            let rgba = blam_render::rasterizer::rasterizer_readback::read_back_rgba8(&gpu, &target.ldr);
            if stats.picture_held {
                assert!(previous.is_empty() || previous == rgba, "{name}: held frame overwrote the last picture");
                println!("held {name} at {pose:?}: pipelines={} screens={} textures={}",
                    stats.waiting_pipelines, stats.waiting_screens, stats.waiting_textures);
                held += 1;
            } else {
                // At this resolution the settled bark has individual
                // specular glints. An exposed clear saturates whole tiles.
                let mut rows = vec![0u8; right - left];
                for row in rgba.as_chunks::<4>().0.as_chunks::<2460>().0.iter().rev().skip(top).take(bottom - top) {
                    for (count, pixel) in rows.iter_mut().zip(&row[left..right]) {
                        *count = if pixel[0] == 255 && pixel[1] == 255 { count.saturating_add(1) } else { 0 };
                    }
                    assert!(!rows.windows(4).any(|tile| tile.iter().all(|&n| n >= 4)), "{name}: saturated tile at {pose:?}");
                }
            }
            previous = rgba;
            if !settle || resources.level_settled() {
                println!("walk {name} at {pose:?} pending={} held={held} pipelines={} textures={} queries={}",
                    stats.draws_waiting, stats.waiting_pipelines, stats.waiting_textures, stats.occlusion_issued);
                return !stats.picture_held;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{name}: {stats:?}");
        }
    };
    let stump = [1460, 910, 1950, 1260];
    for pass in 0..2 {
        let mut drawn = 0;
        for step in -14..=20 {
            let t = step as f32 / 10.0;
            let pose = [184.88 + 0.63 * t, 81.87 + 1.16 * t, -0.51 + 0.12 * t, 1.098, 0.061];
            drawn += usize::from(capture("stump", pose, stump, step == -14));
        }
        println!("m10 walk {pass}: displayed {drawn}/35 moving frames");
        assert_eq!(drawn, 35, "the first approach and return must draw every step after positioning");
    }
    let mut approach = |name, path: &[[f32; 5]], area| {
        // Settle the initial jump into this part of the level. Sample each
        // subsequent position once, including both sides of the switches.
        assert!(capture(name, path[0], area, true));
        let mut drawn = 0;
        for pair in path.windows(2) {
            for step in 1..=12 {
                let pose = std::array::from_fn(|i| pair[0][i] + (pair[1][i] - pair[0][i]) * (step as f32 / 12.0));
                drawn += usize::from(capture(name, pose, area, false));
            }
        }
        println!("m10 walk {name}: displayed {drawn}/{} moving frames", 12 * (path.len() - 1));
        assert_eq!(drawn, 12 * (path.len() - 1), "{name}: every step after positioning must draw");
    };
    approach("gate", &[
        [75.31, 69.71, 3.26, -1.39, -0.414],
        [76.14, 65.77, 1.49, -1.34, -0.40],
        [77.81, 58.01, -2.16, -1.34, -0.37],
        [78.84, 55.17, -4.68, -1.44, 0.025],
    ], [1020, 780, 1360, 1080]);
    approach("barn", &[
        [150.80, 60.52, 0.39, -0.70, 0.045],
        [151.49, 60.15, 0.26, -0.70, 0.045],
        [151.87, 59.78, -0.31, -0.70, 0.045],
    ], [800, 990, 1660, 1150]);
    approach("grate", &[
        [135.70, 55.46, 3.08, 2.35, 0.03],
        [135.99, 55.46, 3.08, 2.35, 0.03],
        [136.02, 55.46, 3.08, 2.35, 0.03],
    ], [760, 735, 1840, 910]);
    for (name, pose, area) in [
        ("inside barn", [159.68, 55.53, -1.07, -0.89, 0.0], [700, 720, 1650, 900]),
        ("gate close", [78.84, 55.17, -4.68, -1.44, 0.025], [1020, 720, 1360, 970]),
    ] {
        assert!(capture(name, pose, area, true));
    }
    window.finish();
}
