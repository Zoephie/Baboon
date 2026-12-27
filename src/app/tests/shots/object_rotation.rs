//! Rotate a stock Warthog in the full app, selected by `BABOON_OBJECT_ROTATION`
//! (a game ID). Run one process per kit. The GPU completes each offscreen
//! frame before the next one starts, with no readback or display pacing.

use super::*;
use blam_render::rasterizer::Gpu;
use crate::app::audio::scene::PlaybackKey;
use crate::app::model_preview::{
    ModelShading,
    next::{camera::ViewCamera, host::state::host},
    panel::vehicle::drive_benchmark_vehicle,
    state::PreviewTab,
};
use blam_sim::camera::orbiting_camera::OrbitingCamera;
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};

#[cfg(any(target_os = "macos", windows))]
mod jackal_refresh;

const SWEEP_FRAMES: usize = 80;
const SETUP_TIMEOUT: Duration = Duration::from_secs(180);

struct Window {
    state: RenderState,
    texture: wgpu::Texture,
    target: wgpu::TextureView,
    size: [u32; 2],
}

struct Frame {
    ui: Duration,
    render: Duration,
    wait: Duration,
    total: Duration,
    viewport: Option<egui::Rect>,
}

impl Window {
    fn new(h: &mut Harness) -> Self {
        let recording = h.recording.as_mut().unwrap();
        let state = recording.wgpu.clone().unwrap();
        let size = [h.screen.x, h.screen.y].map(|points| (points * recording.pixels_per_point).round() as u32);
        let [width, height] = size;
        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("object rotation"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: state.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target = texture.create_view(&Default::default());
        {
            let mut renderer = state.renderer.write();
            for (id, delta) in recording.textures.drain(..) {
                renderer.update_texture(&state.device, &state.queue, id, &delta);
            }
        }
        Self { state, texture, target, size }
    }

    fn frame(&self, h: &mut Harness, events: Vec<egui::Event>) -> Frame {
        h.time += 1.0 / 60.0;
        self.with_focus(h, true, events)
    }

    fn with_focus(&self, h: &mut Harness, focused: bool, events: Vec<egui::Event>) -> Frame {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
            time: Some(h.time),
            focused,
            events,
            ..Default::default()
        };
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(h.pixels_per_point);
        viewport.focused = Some(focused);
        let start = Instant::now();
        let mut output = h.ctx.run_ui(input, |ui| h.app.run_frame(ui));
        let ui = start.elapsed();

        let start = Instant::now();
        let primitives = h.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = ScreenDescriptor { size_in_pixels: self.size, pixels_per_point: output.pixels_per_point };
        let (device, queue) = (&self.state.device, &self.state.queue);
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
                label: Some("object rotation"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
        }
        let submission = queue.submit(commands.into_iter().chain([encoder.finish()]));
        for id in output.textures_delta.free.drain() {
            renderer.free_texture(&id);
        }
        drop(renderer);
        let submitted = start.elapsed();
        // Charge the current frame to its own condition, including GPU drain.
        device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(30)),
        }).expect("object rotation frame completed");
        let render_and_wait = start.elapsed();

        let mut viewport = None;
        for clipped in &primitives {
            if let egui::epaint::Primitive::Callback(callback) = &clipped.primitive {
                assert!(viewport.replace(callback.rect).is_none(), "expected just the object callback");
            }
        }
        Frame {
            ui,
            render: submitted,
            wait: render_and_wait - submitted,
            total: ui + render_and_wait,
            viewport,
        }
    }

    /// Read the viewport itself, excluding the editor controls around it.
    fn picture(&self, viewport: egui::Rect, pixels_per_point: f32) -> Vec<u8> {
        let state = &self.state;
        let gpu = Gpu::from_host(state.device.clone(), state.queue.clone(), &state.adapter);
        let screen = blam_render::rasterizer::rasterizer_readback::read_back(
            &gpu, &self.texture, wgpu::TextureAspect::All, 0, 0,
        ).expect("read the rendered window");
        let [width, height] = self.size.map(|value| value as usize);
        let pixel = |points: f32, limit: usize| ((points * pixels_per_point).round() as usize).min(limit);
        let (left, right) = (pixel(viewport.left(), width), pixel(viewport.right(), width));
        let (top, bottom) = (pixel(viewport.top(), height), pixel(viewport.bottom(), height));
        screen.chunks_exact(width * 4).skip(top).take(bottom - top)
            .flat_map(|row| row[left * 4..right * 4].iter().copied())
            .collect()
    }
}

fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn preview<'a>(h: &'a Harness, object: &PlaybackKey) -> &'a PreviewTab {
    &h.app.views[object.kit].caches.model_previews[&object.key]
}

fn orbit(h: &Harness, object: &PlaybackKey) -> OrbitingCamera {
    let ViewCamera::Orbit(camera) = &preview(h, object).object.camera else { panic!("the object camera orbits") };
    *camera
}

fn check_picture(page: &PreviewTab) {
    let views = &page.views;
    let why = views.last_pane().and_then(|pane| views.report(pane, |report| report.problem.clone())).flatten();
    assert!(why.is_none(), "the object picture is incomplete: {why:?}");
}

fn sweep(window: &Window, h: &mut Harness, object: &PlaybackKey, viewport: egui::Rect) -> Vec<Frame> {
    let center = viewport.center();
    let left = center - egui::vec2(12.0, 0.0);
    assert!(viewport.contains(center + egui::vec2(160.0, 0.0)));
    assert!(viewport.contains(center - egui::vec2(160.0, 0.0)));
    let original = orbit(h, object).yaw;
    window.frame(h, vec![pointer_at(left)]);
    window.frame(h, vec![press(left, true)]);
    window.frame(h, vec![pointer_at(center)]); // Cross egui's drag threshold before sampling.
    let start = orbit(h, object);
    assert!((start.yaw - original - 0.12).abs() < 0.001, "primary drag did not acquire the camera");

    let mut samples = Vec::with_capacity(SWEEP_FRAMES);
    for step in 1..=SWEEP_FRAMES {
        // Center → +160 → -160 → center, moving 8 points every frame.
        let offset = match step {
            1..=20 => step as f32 * 8.0,
            21..=60 => (40.0 - step as f32) * 8.0,
            _ => (step as f32 - 80.0) * 8.0,
        };
        let sample = window.frame(h, vec![pointer_at(center + egui::vec2(offset, 0.0))]);
        assert_eq!(sample.viewport, Some(viewport));
        let page = preview(h, object);
        check_picture(page);
        assert!(page.views.settled(), "object left its settled view at step {step}: {:?}",
            page.views.last_pane().and_then(|pane| page.views.report(pane, |report| {
                (report.gate, report.wants_frame, report.stats.clone())
            })));
        let camera = orbit(h, object);
        assert!((camera.yaw - start.yaw - offset * 0.01).abs() < 0.001, "step {step}: yaw {}", camera.yaw);
        assert_eq!((camera.pitch, camera.center, camera.scale), (start.pitch, start.center, start.scale));
        samples.push(sample);
    }
    window.frame(h, vec![pointer_at(left)]);
    window.frame(h, vec![press(left, false)]);
    assert!((orbit(h, object).yaw - original).abs() < 0.001, "camera did not return");
    samples
}

fn print_samples(label: &str, samples: &[Frame]) {
    let summary = |metric: fn(&Frame) -> Duration| {
        let mut values: Vec<_> = samples.iter().map(metric).collect();
        values.sort_unstable();
        let percentile = |p: usize| values[(values.len() * p).div_ceil(100) - 1].as_secs_f64() * 1000.0;
        format!("{:.3}/{:.3}/{:.3}", percentile(50), percentile(95), percentile(100))
    };
    println!("{label} frames={} ms p50/p95/max ui={} render={} wait={} total={}",
        samples.len(), summary(|f| f.ui), summary(|f| f.render), summary(|f| f.wait), summary(|f| f.total));
}

#[test]
#[ignore = "local MCC kit and GPU; set BABOON_OBJECT_ROTATION and run one process per kit"]
fn object_rotation_frame_cost() {
    let id = std::env::var("BABOON_OBJECT_ROTATION").expect("set BABOON_OBJECT_ROTATION to the MCC game ID");
    let game = GameId::from_id(&id).unwrap_or_else(|| panic!("unknown game ID {id:?}"));
    let tag = match game {
        GameId::HaloCe => "vehicles/warthog/warthog.vehicle",
        GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst => "objects/vehicles/warthog/warthog.vehicle",
        GameId::HaloReach => "objects/vehicles/human/warthog/warthog.vehicle",
        GameId::Halo4 => "objects/vehicles/human/storm_warthog/storm_warthog.vehicle",
        GameId::Halo2Amp => "objects/vehicles/h2a_warthog/h2a_warthog.vehicle",
        GameId::Halo5 | GameId::HaloCeSpeartest | GameId::CampaignEvolved => panic!("{id} has no stock Warthog fixture"),
    };
    let root = crate::core::test_kits::kit_tags(game);
    assert!(root.is_dir(), "{id}: set {} to the kit's tags folder ({})",
        crate::core::test_kits::kit_var(game).unwrap(), root.display());
    let mut h = Harness::shooting();
    h.screen = egui::vec2(1920.0, 1080.0);
    h.pixels_per_point = 2.0;
    h.app.audio.start_benchmark_output();
    h.app.model.prefs.scene_sound.enabled = true;
    h.app.model.prefs.viewport.shading = ModelShading::GameShaders;
    let subtree = tag.rsplit_once('/').unwrap().0;
    let entries = install_kit_subtree(&mut h, &root, game, subtree);
    let entry = entry_ending_with(&entries, tag);
    let tab = crate::app::model_preview::preview_panel_title(entry.group_tag);
    let object = PlaybackKey { kit: h.app.model.kits[h.app.model.active].id, key: entry.key.clone() };
    let selected_at = Instant::now();
    h.app.select_entry(object.key.clone(), &h.ctx.clone());
    frames_until(&mut h, tab, |h| h.painted.iter().any(|text| text == tab));
    let tab_at = h.painted_rect(tab).center();
    let window = Window::new(&mut h);
    window.frame(&mut h, vec![pointer_at(tab_at)]);
    window.frame(&mut h, vec![press(tab_at, true)]);

    let started = Instant::now();
    let mut launch_frames = 1;
    let mut sample = window.frame(&mut h, vec![press(tab_at, false)]);
    let mut first_callback = None;
    let viewport = loop {
        if let Some(state) = h.app.views[object.kit].caches.model_previews.get(&object.key)
            && let Some(Err(error)) = &state.object.data
        {
            panic!("{tag}: {error}");
        }
        if let Some(rect) = sample.viewport {
            first_callback.get_or_insert(started.elapsed());
            let page = preview(&h, &object);
            check_picture(page);
            if page.views.settled() {
                break rect;
            }
        }
        assert!(started.elapsed() < SETUP_TIMEOUT, "{tag}: model preview never became visible");
        std::thread::sleep(Duration::from_millis(5));
        sample = window.frame(&mut h, vec![]);
        launch_frames += 1;
    };
    let visible_at = Instant::now();
    let adapter = window.state.adapter.get_info();
    println!("object {id} {tag} adapter={:?} backend={:?} window_px={:?} viewport_px={:?}",
        adapter.name, adapter.backend, window.size, viewport.size() * h.ctx.pixels_per_point());
    println!("launch frames={launch_frames} first_callback_ms={:.3} tab_to_visible_ms={:.3} selection_to_visible_ms={:.3}",
        first_callback.unwrap().as_secs_f64() * 1000.0,
        (visible_at - started).as_secs_f64() * 1000.0,
        (visible_at - selected_at).as_secs_f64() * 1000.0);
    print_samples("first visible frame", &[sample]);
    assert!(preview(&h, &object).object.game_shaders);

    // At rest the Warthog has no driver and its engine makes no sound. The
    // offline output opens only after the scene starts a sound.
    let page = h.app.views[object.kit].caches.model_previews.get_mut(&object.key).unwrap();
    assert!(drive_benchmark_vehicle(&mut page.object), "{tag}: no vehicle simulation controls");

    let started = Instant::now();
    loop {
        let frame = window.frame(&mut h, vec![]);
        assert_eq!(frame.viewport, Some(viewport));
        let page = preview(&h, &object);
        let sound = page.object.sound.view(&h.ctx);
        if let Some(error) = sound.as_ref().and_then(|sound| sound.error.as_deref()) {
            panic!("{tag}: scene sound: {error}");
        }
        let audio = h.app.audio.benchmark_audio();
        if sound.as_ref().is_some_and(|sound| sound.counts.is_some() && !sound.preparing && !sound.paused)
            && audio.2 > 0
            && page.object.complete.is_none()
            && page.views.settled()
        {
            break;
        }
        assert!(started.elapsed() < SETUP_TIMEOUT,
            "{tag}: preview assets or scene audio did not settle; \
             sound (plan, has counts, preparing, paused, audible, peak)={:?}, \
             mixer (playing worlds, owners, consumed frames)={audio:?}, status={:?}, \
             enabled={}, clock={:.3}s paused={}, world shown={}, view settled={}, completion pending={}, model complete={:?}",
            sound.as_ref().map(|sound| (sound.plan, sound.counts.is_some(), sound.preparing, sound.paused, sound.audible, sound.peak)),
            crate::app::audio::scene::status(&h.ctx), crate::app::audio::scene::enabled(&h.ctx),
            page.clock.time(), page.clock.is_paused(), page.views.world_shown(), page.views.settled(),
            page.object.complete.is_some(), page.shown().map(|shown| shown.complete));
        std::thread::sleep(Duration::from_millis(5));
    }

    sweep(&window, &mut h, &object, viewport);
    let mut steady = Vec::new();
    for turn in 0..8 {
        let before = h.app.audio.benchmark_audio().2;
        let samples = sweep(&window, &mut h, &object, viewport);
        let consumed = h.app.audio.benchmark_audio().2 - before;
        assert!(consumed > 0, "{tag}: offline mixer stopped");
        assert!(preview(&h, &object).object.sound.view(&h.ctx).is_some_and(|sound| {
            sound.counts.is_some() && !sound.paused && sound.error.is_none()
        }), "{tag}: lost the active object sound world");
        print_samples(&format!("turn={turn} mix_frames={consumed}"), &samples);
        steady.extend(samples);
    }
    print_samples("steady", &steady);

    // Read back the actual app picture outside the timing samples.
    let stages = std::env::var_os("BABOON_OBJECT_GPU").is_some();
    if stages {
        host(&h.ctx).and_then(|host| host.with_viewport_mut(|viewport| viewport.measure_stages(true))).expect("the renderer");
    }
    let center = viewport.center();
    window.frame(&mut h, vec![pointer_at(center), press(center, true)]);
    let mut last = Vec::new();
    for dx in [40.0, 160.0, 0.0, -160.0, -40.0] {
        let sample = window.frame(&mut h, vec![pointer_at(center + egui::vec2(dx, 0.0))]);
        let yaw = orbit(&h, &object).yaw;
        let page = preview(&h, &object);
        check_picture(page);
        assert!(sample.viewport == Some(viewport) && page.views.settled());
        let picture = window.picture(viewport, h.ctx.pixels_per_point());
        assert!(!picture.is_empty() && picture != last, "the picture must follow the orbit");
        last = picture;
        println!("object pixels {id} yaw={yaw} pixels={}", last.len() / 4);
        if stages {
            let views = &page.views;
            let stages = views.last_pane().and_then(|pane| views.report(pane, |report| report.stats.stages.clone()));
            for (stage, ns) in stages.into_iter().flatten() {
                println!("gpu {id} {yaw} {:.3} {}", f64::from(ns) / 1e6, stage.name());
            }
        }
    }
    window.frame(&mut h, vec![press(center, false)]);
}
