//! Exercise the editor, scene audio and real viewport callbacks together.
//! Offscreen presentation has no compositor or vsync. Keep one submission
//! in flight, and report the wait for its predecessor separately.
//! `BABOON_ROTATION` selects `monaco` (default), `h2`, `h3`, `odst`, `m10`,
//! `h4` or `h2amp`. `m10_walk` exercises Reach's lighting transitions
//! through the live viewport including first-use shader and texture loads.
//! `bridge` crosses New Mombasa's bridge twice, counting held pictures.
//! `sanctuary` approaches the ruins from the old exterior camera twice.
//! `kiva` turns in place in m10_050 after switching to Reach zone set 5.
//! `BABOON_LOAD_TIMING` stops after timing the initial view.
//! `b30`, `voi` and `m020` select campaign alternatives
//! for the CE, H3 and H4 multiplayer cases. No turn may leave a draw waiting
//! or hold its picture once the view has settled. Audio checks cover the active level world, planned owners
//! and offline mixer progress; they do not verify audibility, Wwise voice
//! starts or physical output.
//!
//! `BABOON_ROTATION_PROFILE` takes six turns a camera and prints every frame,
//! `BABOON_ROTATION_SUSTAIN` with it 24. `BABOON_ROTATION_STAGES` measures the
//! GPU time of each stage, which costs time itself.
use super::*;
use std::sync::Arc;

use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::host::state::host;
use crate::app::tests::model_preview::PageOf;
use blam_render::rasterizer::Gpu;
use blam_render::render::views::render_view_frame::{ViewFrame, ViewReport};
use blam_sim::camera::flying_camera::FlyingCamera;
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};

mod residency;

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn caller_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: t is writable for the whole call. This clock excludes
    // time blocked on the GPU, descheduled, or spent on worker threads.
    assert_eq!(unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) }, 0);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn caller_ns() -> u64 {
    panic!("thread CPU sampling requires macOS or Linux")
}

/// The frame the level's view drew last, with the camera it drew from.
fn drawn<'a>(h: &'a Harness, page: &PageOf) -> Option<&'a Arc<ViewFrame>> {
    let views = &h.app.views[page.kit].caches.model_previews.get(&page.key)?.views;
    views.frame(views.last_pane()?)
}

/// What the renderer said of that frame.
fn report<R>(h: &Harness, page: &PageOf, read: impl FnOnce(&ViewReport) -> R) -> R {
    let views = &page.of(h).views;
    views.last_pane().and_then(|pane| views.report(pane, read)).expect("the level has drawn")
}

/// Whether the last frame left nothing out and is on screen. Not
/// `ViewHost::settled`: a level whose clock runs always wants another frame.
pub(super) fn is_whole(report: &ViewReport) -> bool {
    report.gate.shown
        && report.problem.is_none()
        && report.stats.pipelines_pending == 0
        && !report.stats.picture_held
        && report.stats.draws_waiting == 0
}

fn camera<'a>(h: &'a mut Harness, page: &PageOf) -> &'a mut FlyingCamera {
    match page.of_mut(h).level.as_mut().and_then(|level| level.camera.as_mut()) {
        Some(ViewCamera::Fly(camera)) => camera,
        other => panic!("a level's camera flies: {other:?}"),
    }
}

fn stand(camera: &mut FlyingCamera, pose: [f32; 5]) {
    [camera.position.x, camera.position.y, camera.position.z, camera.yaw, camera.pitch] = pose;
}

struct Window {
    cpu: Option<[u64; 4]>,
    /// Optional serialized control: charge the current submission's wait
    /// inside the sample so its results are ready at the next retrieval.
    completed: bool,
    state: RenderState,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: [u32; 2],
    previous: Option<wgpu::SubmissionIndex>,
    /// Keep unpaced turns synchronized with the real-time offline mixer.
    /// Leave unset for deterministic one-sixtieth steps and stress tests.
    realtime: Option<Instant>,
    /// Pressure trials fail early if speculative I/O keeps repeating.
    range_limit: Option<u64>,
}

impl Window {
    fn new(h: &mut Harness) -> Self {
        let state = h.recording.as_ref().unwrap().wgpu.clone().unwrap();
        let size = h.screen * h.ctx.pixels_per_point();
        let [width, height] = [size.x, size.y].map(|v| v.round() as u32);
        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scenario movement"), size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: state.target_format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[],
        });
        let mut renderer = state.renderer.write();
        for (id, delta) in h.recording.as_mut().unwrap().textures.drain(..) {
            renderer.update_texture(&state.device, &state.queue, id, &delta);
        }
        drop(renderer);
        Self { state, size: [width, height], view: texture.create_view(&Default::default()), texture, previous: None,
            cpu: std::env::var_os("BABOON_ROTATION_THREAD_CPU").map(|_| [0; 4]),
            range_limit: std::env::var("BABOON_MAX_RANGE_MIB").ok().map(|s| {
                s.parse::<u64>().ok().and_then(|m| m.checked_mul(1 << 20)).expect("range-read safety limit in MiB")
            }),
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
        if let Some(limit) = self.range_limit {
            let bytes = blam_tags::tag_file_backends::read_stats::snapshot()[6];
            assert!(bytes <= limit, "range reads exceeded the pressure trial limit: {bytes} > {limit} bytes");
        }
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
        if let Some(cpu) = &mut self.cpu { cpu[0] = caller_ns(); }
        let mut output = h.ctx.run_ui(input, |ui| h.app.run_frame(ui));
        if let Some(cpu) = &mut self.cpu { cpu[1] = caller_ns(); }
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
        if let Some(cpu) = &mut self.cpu { cpu[2] = caller_ns(); }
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
        if let Some(cpu) = &mut self.cpu { cpu[3] = caller_ns(); }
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
            "bridge" => (
                GameId::Halo2, "scenarios/solo/03b_newmombasa", "03b_newmombasa.scenario",
                &[("bridge", Some([-415.0, 326.83, -1.94, -0.19, -0.04]))],
            ),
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
            "kiva" => (GameId::HaloReach, "levels/solo/m10", "m10.scenario", &[("kiva", Some([469.59, 229.72, -34.73, -2.34, 0.02]))]),
            // The frame-cache regression's base view and the west launch-pad particle test.
            "h4" => (
                GameId::Halo4, "levels/multi/z11_valhalla", "z11_valhalla.scenario",
                &[
                    ("inside base", Some([83.22, 98.97, 4.46, -2.0, -0.5])),
                    ("west launch pads", Some([87.51, 93.62, 8.34, 3.118, -0.904])),
                ],
            ),
            // The sun-facing fog/sky regression and the Station 7 stencil regression.
            "sanctuary" => (
                GameId::Halo2Amp, "levels/sway/ca_sanctuary", "ca_sanctuary.scenario",
                &[("Sanctuary", None)],
            ),
            "h2amp" => (
                GameId::Halo2Amp, "levels/sway/ca_zanzibar", "ca_zanzibar.scenario",
                &[
                    ("sun and fog", Some([-16.24, -4.85, 6.37, ZANZIBAR_SUN_YAW, ZANZIBAR_SUN_PITCH])),
                    ("Station 7", Some([10.32, 14.55, 7.24, std::f32::consts::FRAC_PI_2, 0.0])),
                ],
            ),
            other => panic!("unknown BABOON_ROTATION {other:?}; use b30, monaco, h2, bridge, voi, h3, odst, m10, m10_walk, kiva, m020, h4, sanctuary or h2amp"),
        };
    let profile = std::env::var_os("BABOON_ROTATION_PROFILE").is_some();
    let stages = std::env::var_os("BABOON_ROTATION_STAGES").is_some();
    let sustained = profile && std::env::var_os("BABOON_ROTATION_SUSTAIN").is_some();
    let mut trace = residency::Trace::new();
    let mut h = Harness::shooting();
    h.app.audio.start_benchmark_output();
    h.app.model.prefs.scene_sound.enabled = true;
    h.screen = egui::vec2(1920.0, 1080.0);
    h.pixels_per_point = 2.0;
    h.frame(Vec::new());
    trace.mark(&h, "empty");
    let entries = install_kit_subtree(&mut h, &crate::core::test_kits::kit_tags(game), game, subtree);
    trace.mark(&h, "indexed");
    let entry = entry_ending_with(&entries, leaf);
    let page = PageOf { kit: h.app.model.active_kit_id(), key: entry.key.clone() };
    let tab = crate::app::model_preview::preview_panel_title(entry.group_tag);
    h.app.select_entry(page.key.clone(), &h.ctx.clone());
    let started = Instant::now();
    let mut opened = false;
    let mut translated = None;
    let mut loaded = None;
    let mut last_step = "";
    while drawn(&h, &page).is_none() {
        h.frame(Vec::new());
        trace.configure(&h);
        if !opened && h.painted.iter().any(|s| s == tab) {
            trace.mark(&h, "document");
            h.click(tab, 0);
            opened = true;
        }
        let level = h.app.views[page.kit].caches.model_previews.get(&page.key).and_then(|page| page.level.as_ref());
        if let Some(job) = level.and_then(|level| level.job.as_ref()) {
            let step = job.progress().now();
            if step != last_step {
                trace.mark(&h, step);
                last_step = step;
            }
            let count = job.progress().shaders();
            if count.done < count.total {
                translated = None;
            } else if count.total > 0 && translated.is_none_or(|(total, _)| total != count.total) {
                translated = Some((count.total, started.elapsed()));
                trace.mark(&h, "translated");
            }
        }
        if loaded.is_none() && level.is_some_and(|level| level.shown.is_some()) {
            loaded = Some(started.elapsed());
            trace.mark(&h, "built");
        }
        assert_eq!(level.and_then(|level| level.failed.as_ref()), None, "{leaf}");
        assert!(started.elapsed().as_secs() < 180, "{leaf} failed to open");
        std::thread::yield_now();
    }
    trace.configure(&h);
    trace.mark(&h, "requested");
    if std::env::var_os("BABOON_LOAD_TIMING").is_some() {
        let mut window = Window::new(&mut h);
        let mut last = None;
        eprintln!("{leaf}: shader count complete {translated:?}, loaded {loaded:?}, viewport requested {:?}", started.elapsed());
        loop {
            let cost = window.frame(&mut h, vec![]);
            let gate = report(&h, &page, |report| report.gate);
            let phase = (gate.warmed, gate.settled, gate.shown, gate.pipelines_pending == 0, gate.textures_pending == 0);
            if last != Some(phase) || gate.frames.is_multiple_of(60) {
                eprintln!("{leaf} {:?}: {gate:?} frame_ms={cost:.2?}", started.elapsed());
                last = Some(phase);
            }
            if gate.shown { break; }
            assert!(started.elapsed().as_secs() < 180, "{leaf}: {gate:?}");
        }
        window.frame(&mut h, vec![]);
        window.finish();
        eprintln!("{leaf}: first visible frame {:?}", started.elapsed());
        return;
    }
    let target = match std::env::var("BABOON_ROTATION_SIZE").as_deref() {
        Ok("1280x720") if rotation != "m10_walk" => [1280, 720],
        Ok("2460x1568") | Err(_) => [2460, 1568],
        _ => panic!("expected 1280x720 or 2460x1568; m10_walk requires 2460x1568"),
    };
    let size = |h: &Harness| drawn(h, &page).expect("the level has drawn").view.size;
    for _ in 0..4 {
        let [w, hgt] = size(&h);
        if [w, hgt] == target { break; }
        h.screen += egui::vec2(target[0] as f32 - w as f32, target[1] as f32 - hgt as f32) / h.ctx.pixels_per_point();
        // A view that is being resized draws at its old size for a moment.
        h.idle(20);
    }
    let area = h.paint_callback_rects()[0];
    let center = area.center();
    let mut window = Window::new(&mut h);
    if rotation == "kiva" {
        use blam_sim::scenario::scenario_zone_sets::BspSelection;
        let start = Instant::now();
        while !report(&h, &page, is_whole) {
            window.frame(&mut h, vec![]);
            trace.gate(&h, &page);
            assert!(start.elapsed().as_secs() < 180);
        }
        trace.mark(&h, "zone0");
        trace.world(&h, &page);
        let zero = h.painted.iter().find(|s| s.starts_with("Zone set 0")).expect("initial zone picker").clone();
        let kiva = "Zone set 5: zoneset_3kiva";
        let repeats = std::env::var("BABOON_ZONE_REPEATS").map_or(0usize, |s| s.parse().expect("zone round trips"));
        for step in 0..=repeats * 2 {
            let (current, next, zone) = if step % 2 == 0 { (zero.as_str(), kiva, 5) } else { (kiva, zero.as_str(), 0) };
            let switching = Instant::now();
            if step > 0 {
                // Refresh the hit rectangles: the timed window renders to
                // the GPU without gathering the harness's text labels.
                h.idle(2);
            }
            h.click(current, 0);
            h.idle(2);
            h.click(next, 0);
            trace.mark(&h, "zone_request");
            loop {
                window.frame(&mut h, vec![]);
                let tab = page.of(&h).level.as_ref().unwrap();
                assert!(tab.failed.is_none(), "{:?}", tab.failed);
                if drawn(&h, &page).is_some() {
                    trace.gate(&h, &page);
                }
                if !tab.switching() && tab.selection() == Some(BspSelection::ZoneSet(zone)) && report(&h, &page, is_whole) {
                    break;
                }
                assert!(switching.elapsed().as_secs() < 240, "zone {zone} switch timed out");
            }
            trace.mark(&h, if zone == 0 { "zone0" } else { "zone5" });
            trace.world(&h, &page);
        }
    }
    if stages {
        host(&h.ctx).and_then(|host| host.with_viewport_mut(|viewport| viewport.measure_stages(true))).expect("the renderer");
    }
    let start = *camera(&mut h, &page);
    for &(name, pose) in cameras {
        let opened = page.of_mut(&mut h);
        opened.clock.set_paused(false);
        opened.level.as_mut().expect("the level's page").picture.color = None;
        let at = camera(&mut h, &page);
        *at = start;
        if let Some(pose) = pose {
            stand(at, pose);
        }
        let from = *at;
        let press = |pressed| egui::Event::PointerButton {
            pos: center, button: egui::PointerButton::Middle, pressed, modifiers: Default::default(),
        };
        window.frame(&mut h, vec![egui::Event::PointerMoved(center)]);
        trace.gate(&h, &page);
        let warm = Instant::now();
        loop {
            window.frame(&mut h, vec![]);
            let ready = report(&h, &page, is_whole);
            trace.gate(&h, &page);
            let audio = h.app.audio.benchmark_audio();
            if ready && (rotation == "bridge" || rotation == "sanctuary" || (audio.0 > 0 && audio.1 > 0 && audio.2 > 0)) { break; }
            assert!(warm.elapsed().as_secs() < 150, "{name}: picture {ready}, audio {audio:?}, {}",
                report(&h, &page, |report| format!("{:?} {:?}", report.gate, report.problem)));
        }
        assert_eq!(size(&h), target);
        trace.mark(&h, "settled");
        trace.world(&h, &page);
        if rotation == "bridge" || rotation == "sanctuary" {
            eprintln!("{name} opening camera: {start:?}");
            let mut held = 0;
            for pass in 0..2 {
                let mut costs = Vec::new();
                for step in 0..=240 {
                    let t = step as f32 / 240.0;
                    let pose = if rotation == "sanctuary" {
                        let outside = [-1533.4213, -1285.9937, 691.0976, std::f32::consts::FRAC_PI_4, -0.35];
                        let ridge = [-28.06, 11.7, 18.84, -0.47, -0.54];
                        let ruins = [-1.0, -1.0, 2.0, -0.35, -0.15];
                        let (a, b, u) = if t < 0.5 { (outside, ridge, 2.0 * t) } else { (ridge, ruins, 2.0 * t - 1.0) };
                        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u)
                    } else {
                        [-415.0 + 116.67 * t, 326.83 - 8.61 * t, -1.94 + 5.71 * t, -0.19, -0.10]
                    };
                    stand(camera(&mut h, &page), pose);
                    trace.begin_frame();
                    let cost = window.frame(&mut h, vec![]);
                    trace.frame(&h, &page, pass, step);
                    costs.push(cost[3]);
                    report(&h, &page, |view| {
                        let stats = &view.stats;
                        assert!(stats.errors.is_empty(), "{pose:?} {:?}", stats.errors);
                        if stats.picture_held || stats.draws_waiting > 0 {
                            held += 1;
                            let meshes = if rotation == "sanctuary" {
                                format!(" meshes={}", stats.waiting_meshes)
                            } else {
                                String::new()
                            };
                            eprintln!("{name} {pass}:{step} at {pose:?} held={} pipelines={} textures={} screens={} stage={:?}{meshes}",
                                stats.picture_held, stats.waiting_pipelines, stats.waiting_textures, stats.waiting_screens, stats.waiting_stage);
                        }
                        if cost[3] > 50.0 {
                            eprintln!("{name} {pass}:{step} frame_ms={cost:.2?}");
                        }
                    });
                }
                costs.sort_by(f64::total_cmp);
                eprintln!("{name} {pass}: median/p95/max {:.2}/{:.2}/{:.2}ms", costs[120], costs[228], costs[240]);
            }
            assert_eq!(held, 0, "{name} crossing stalled");
            window.finish();
            drop(window);
            trace.close(&mut h, &page, tab);
            return;
        }
        if rotation == "m10_walk" {
            m10_walk(&mut h, &mut window, &page, area);
            window.finish();
            drop(window);
            trace.close(&mut h, &page, tab);
            return;
        }
        window.frame(&mut h, vec![press(true)]);
        let offset = |k: usize| 44.0 * (std::f32::consts::TAU * k as f32 / 60.0).sin();
        let cycles = if sustained { 24 } else if profile { 6 } else { 2 };
        for cycle in 0..cycles {
            let mut upload_totals = [0u64; 17];
            let mut costs = Vec::new();
            let before = h.app.audio.benchmark_audio();
            let mut samples = Vec::new();
            let mut phases = Vec::with_capacity(60);
            let mut cpu_samples = Vec::new();
            let mut pending = 0;
            let mut held = 0;
            let mut waits = [0u64; 4];
            let mut worst = (0.0, 0);
            for k in 1..=60 {
                let last = Arc::clone(drawn(&h, &page).expect("the level has drawn"));
                let dx = offset(k);
                trace.begin_frame();
                let times = window.frame(&mut h, vec![egui::Event::PointerMoved(center + egui::vec2(dx, 0.0))]);
                trace.frame(&h, &page, cycle, k);
                if times[3] > worst.0 { worst = (times[3], k); }
                samples.push(times);
                let at = *camera(&mut h, &page);
                assert!(((at.yaw - from.yaw + dx * 0.005) * 0.5).sin().abs() < 0.0005, "{name} step {k}: yaw {}", at.yaw);
                assert_eq!(at.position, from.position);
                assert!(!Arc::ptr_eq(&last, drawn(&h, &page).expect("the level has drawn")), "{name} step {k} was not drawn");
                let stats = report(&h, &page, |report| report.stats.clone());
                if let Some([start, ui, encoded, end]) = window.cpu {
                    let [setup, bound] = stats.prepare_progress_us;
                    cpu_samples.push((ui - start, encoded - ui, end - encoded, setup, bound - setup, stats.prepare_us - bound));
                }
                if let Some(u) = stats.upload_bytes {
                    assert_eq!(u.total(), stats.bytes_uploaded);
                    let categories = [u.draw_uniforms, u.view_uniforms, u.material_uniforms, u.object_uniforms,
                        u.instance_rows, u.frame_indices, u.screen, u.vertices, u.indices, u.instance_stream,
                        u.uniforms, u.storage, u.kept, u.queue_writes,
                        stats.index_sources[0], stats.index_sources[1], stats.index_sources[2]];
                    for (sum, bytes) in upload_totals.iter_mut().zip(categories) {
                        *sum += bytes;
                    }
                }
                if stages {
                    costs.push(stats.stages.clone());
                }
                if profile {
                    phases.push((stats.plan_us, stats.prepare_us, stats.record_us, stats.draws, stats.passes, stats.bytes_uploaded, stats.blocks_written, stats.blocks_kept));
                }
                assert!(stats.errors.is_empty(), "{:?}", stats.errors);
                pending += usize::from(stats.draws_waiting != 0);
                held += usize::from(stats.picture_held);
                for (sum, n) in waits.iter_mut().zip([stats.waiting_pipelines, stats.waiting_screens, stats.waiting_textures, stats.waiting_meshes]) {
                    *sum += u64::from(n);
                }
            }
            window.finish();
            for (k, (ui, encode, rest, setup, bind, flush)) in cpu_samples.iter().enumerate() {
                println!("caller {name} {cycle} {k} {ui} {encode} {rest} {setup} {bind} {flush}");
            }
            for (k, stages) in costs.iter().enumerate() {
                for (stage, ns) in stages {
                    println!("cost {name} {cycle} {k} {ns} {}", stage.name());
                }
            }
            for (k, ((plan, prepare, record, draws, passes, bytes, written, kept), times)) in phases.iter().zip(&samples).enumerate() {
                println!("phase {name} {cycle} {k} {plan} {prepare} {record} {draws} {passes} {bytes} {written} {kept} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
                    times[0], times[4], times[5], times[6], times[2], times[3]);
            }
            let audio = h.app.audio.benchmark_audio();
            trace.mark(&h, "turn");
            if upload_totals[13] > 0 {
                println!("uploads {}", serde_json::json!(upload_totals));
            }
            assert!(audio.0 > 0 && audio.1 > 0 && audio.2 > before.2, "{before:?} -> {audio:?}");
            let summary = |i: usize| {
                let mut values: Vec<_> = samples.iter().map(|s| s[i]).collect();
                values.sort_by(f64::total_cmp);
                format!("{:.2}/{:.2}/{:.2}", values[29], values[56], values[59])
            };
            println!("{name} cycle={cycle} size={:?} audio={audio:?} consumed={} ms median/p95/max ui+audio={} encode+submit={} wait={} total={} worst_step={} pending={pending} held={held} resources={waits:?} over33={}",
                size(&h), audio.2-before.2, summary(0), summary(1), summary(2), summary(3), worst.1, samples.iter().filter(|s| s[3] > 33.33).count());
            // The view settled at its first heading. What a turn brings into
            // view must be warm too: a draw still waiting holds the picture.
            assert_eq!((pending, held), (0, 0),
                "{name} cycle {cycle}: (pending, held) frames; waited for pipelines, screens, textures, meshes: {waits:?}");
        }
        window.frame(&mut h, vec![press(false)]);
    }
    window.finish();
    drop(window);
    trace.close(&mut h, &page, tab);
}

/// Read the window itself before any retry at the same pose. A still that
/// waits for the pipelines would miss the brief flash on the first approach to
/// the stump. A held picture must stay as it was, looked at where the app
/// draws nothing over it.
fn m10_walk(h: &mut Harness, window: &mut Window, page: &PageOf, view: egui::Rect) {
    let gpu = Gpu::from_host(window.state.device.clone(), window.state.queue.clone(), &window.state.adapter);
    let origin = (view.min.to_vec2() * h.ctx.pixels_per_point()).round();
    let origin = [origin.x as usize, origin.y as usize];
    // Red's place in a pixel of the window; green is second in both.
    let red = match window.state.target_format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => 2,
        _ => 0,
    };
    let row_bytes = window.size[0] as usize * 4;
    // The pixels of a part of the view, by its left, top, right and bottom
    // edge in the view.
    let part = |screen: &[u8], [left, top, right, bottom]: [usize; 4]| -> Vec<u8> {
        let row = |y: usize| &screen[(origin[1] + y) * row_bytes..][(origin[0] + left) * 4..(origin[0] + right) * 4];
        (top..bottom).flat_map(row).copied().collect()
    };
    let mut previous: Option<Vec<u8>> = None;
    let mut capture = |name: &str, pose: [f32; 5], area: [usize; 4], settle: bool| {
        let width = area[2] - area[0];
        stand(camera(h, page), pose);
        let started = Instant::now();
        let mut held = 0;
        loop {
            window.frame(h, Vec::new());
            let (stats, whole) = report(h, page, |report| (report.stats.clone(), is_whole(report)));
            assert!(stats.errors.is_empty(), "{stats:?}");
            assert_eq!(drawn(h, page).expect("the level has drawn").view.size, [2460, 1568]);
            let screen = blam_render::rasterizer::rasterizer_readback::read_back(&gpu, &window.texture, wgpu::TextureAspect::All, 0, 0)
                .expect("the window reads back");
            let shown = part(&screen, area);
            if stats.picture_held {
                assert!(previous.as_ref().is_none_or(|before| part(before, area) == shown), "{name}: a held frame changed the picture");
                println!("held {name} at {pose:?}: pipelines={} screens={} textures={}",
                    stats.waiting_pipelines, stats.waiting_screens, stats.waiting_textures);
                held += 1;
            } else {
                // At this resolution the settled bark has individual
                // specular glints. An exposed clear saturates whole tiles.
                let mut rows = vec![0u8; width];
                for row in shown.as_chunks::<4>().0.chunks_exact(width) {
                    for (count, pixel) in rows.iter_mut().zip(row) {
                        *count = if pixel[red] == 255 && pixel[1] == 255 { count.saturating_add(1) } else { 0 };
                    }
                    assert!(!rows.windows(4).any(|tile| tile.iter().all(|&n| n >= 4)), "{name}: saturated tile at {pose:?}");
                }
            }
            previous = Some(screen);
            if !settle || whole {
                println!("walk {name} at {pose:?} pending={} held={held} pipelines={} textures={}",
                    stats.draws_waiting, stats.waiting_pipelines, stats.waiting_textures);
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
