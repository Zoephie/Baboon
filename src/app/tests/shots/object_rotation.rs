//! Rotate a stock Warthog in the full app, selected by `BABOON_OBJECT_ROTATION`
//! (a game ID). Run one process per kit. The GPU completes each offscreen
//! frame before the next one starts, with no readback or display pacing.

use super::*;
use blam_render::render::render::{FRAME_PART_OFF, frame_caches_off};
use blam_render::render::render::{STAGE_TIMER, StageTimer};
use blam_render::render::views::render_view::ViewportResources;
use crate::app::audio::scene::{self, PlaybackKey};
use crate::app::model_preview::{
    ModelShading,
    next::host::{object_view::last_view_settled, present::BUILDING_NOTE},
};
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};

#[cfg(any(target_os = "macos", windows))]
mod jackal_refresh;

const SWEEP_FRAMES: usize = 80;
const SETUP_TIMEOUT: Duration = Duration::from_secs(180);

struct Window {
    state: RenderState,
    target: wgpu::TextureView,
    size: [u32; 2],
}

struct Frame {
    ui: Duration,
    render: Duration,
    wait: Duration,
    total: Duration,
    viewport: Option<egui::Rect>,
    building: bool,
}

impl Window {
    fn new(h: &mut Harness) -> Self {
        let recording = h.recording.as_mut().unwrap();
        let state = recording.wgpu.clone().unwrap();
        let size = [h.screen.x, h.screen.y].map(|points| (points * recording.pixels_per_point).round() as u32);
        let [width, height] = size;
        let target = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("object rotation"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: state.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        }).create_view(&Default::default());
        {
            let mut renderer = state.renderer.write();
            for (id, delta) in recording.textures.drain(..) {
                renderer.update_texture(&state.device, &state.queue, id, &delta);
            }
        }
        Self { state, target, size }
    }

    fn frame(&self, h: &mut Harness, events: Vec<egui::Event>) -> Frame {
        h.time += 1.0 / 60.0;
        self.at_current_time(h, events)
    }

    fn at_current_time(&self, h: &mut Harness, events: Vec<egui::Event>) -> Frame {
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

        let mut building = false;
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                let text = text.galley.text();
                building |= text == BUILDING_NOTE;
                assert!(!text.starts_with("The new renderer could not draw this"), "{text}");
                assert!(!text.starts_with("Game Shaders not drawn"), "{text}");
            }
        }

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
            building,
        }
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

/// Optional after the measured sweeps. Metal can overlap passes, so these
/// intervals must not be summed or treated as isolated pass timings.
fn trace_gpu(window: &Window, h: &mut Harness, id: &str, yaw: f32) {
    let (device, queue) = (&window.state.device, &window.state.queue);
    if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) { return; }
    let capacity = 512;
    let set = device.create_query_set(&wgpu::QuerySetDescriptor {
        label: Some("object passes"), ty: wgpu::QueryType::Timestamp, count: capacity,
    });
    STAGE_TIMER.set(Some(StageTimer { set, capacity, names: Vec::new() }));
    window.at_current_time(h, vec![]);
    let timer = STAGE_TIMER.take().unwrap();
    let count = timer.names.len() as u32 * 2;
    assert!(count > 0 && count < capacity);
    let size = u64::from(count) * 8;
    let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false });
    let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
    let result = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.resolve_query_set(&timer.set, 0..count, &resolve, 0);
    encoder.copy_buffer_to_buffer(&resolve, 0, &result, 0, size);
    let index = queue.submit([encoder.finish()]);
    result.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait {
        submission_index: Some(index), timeout: Some(Duration::from_secs(30)),
    }).unwrap();
    let data = result.slice(..).get_mapped_range().unwrap();
    for (name, pair) in timer.names.iter().zip(data.as_chunks::<16>().0) {
        let [begin, end] = pair.as_chunks::<8>().0 else { unreachable!() };
        let ns = u64::from_le_bytes(*end).saturating_sub(u64::from_le_bytes(*begin));
        println!("gpu {id} {yaw} {:.3} {name}", ns as f64 * f64::from(queue.get_timestamp_period()) / 1e6);
    }
}

fn preview<'a>(h: &'a Harness, object: &PlaybackKey) -> &'a crate::app::model_preview::state::ModelPreviewState {
    &h.app.views[object.kit].caches.model_previews[&object.key]
}

fn sweep(window: &Window, h: &mut Harness, object: &PlaybackKey, viewport: egui::Rect) -> Vec<Frame> {
    let center = viewport.center();
    let left = center - egui::vec2(12.0, 0.0);
    assert!(viewport.contains(center + egui::vec2(160.0, 0.0)));
    assert!(viewport.contains(center - egui::vec2(160.0, 0.0)));
    let original = preview(h, object).yaw;
    window.frame(h, vec![pointer_at(left)]);
    window.frame(h, vec![press(left, true)]);
    window.frame(h, vec![pointer_at(center)]); // Cross egui's drag threshold before sampling.
    let state = preview(h, object);
    let (yaw, pitch, focus, scale) = (state.yaw, state.pitch, state.focus, state.scale);
    let listener = state.scene_sound.listener.expect("orbit listener");
    assert!((yaw - original - 0.12).abs() < 0.001, "primary drag did not acquire the camera");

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
        assert!(!sample.building, "object left its settled view");
        let state = preview(h, object);
        assert!((state.yaw - yaw - offset * 0.01).abs() < 0.001, "step {step}: yaw {}", state.yaw);
        assert_eq!((state.pitch, state.focus, state.scale), (pitch, focus, scale));
        if step == 20 {
            assert_ne!(state.scene_sound.listener, Some(listener), "the audio listener did not orbit");
        }
        samples.push(sample);
    }
    window.frame(h, vec![pointer_at(left)]);
    window.frame(h, vec![press(left, false)]);
    assert!((preview(h, object).yaw - original).abs() < 0.001, "camera did not return");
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
        _ => panic!("{id} has no stock Warthog fixture"),
    };
    let root = crate::core::test_kits::kit_tags(game);
    assert!(root.is_dir(), "{id}: set {} to the kit's tags folder ({})",
        crate::core::test_kits::kit_var(game).unwrap(), root.display());
    assert!(std::env::var_os("BABOON_FRAME_OFF").is_none(), "unset BABOON_FRAME_OFF for this comparison");
    struct RestoreCacheControl(Option<&'static str>);
    impl Drop for RestoreCacheControl {
        fn drop(&mut self) {
            FRAME_PART_OFF.set(self.0);
        }
    }
    let _restore = RestoreCacheControl(FRAME_PART_OFF.replace(None));
    assert!(!frame_caches_off("campaign_audio"));

    let mut h = Harness::shooting();
    h.screen = egui::vec2(1920.0, 1080.0);
    h.pixels_per_point = 2.0;
    h.app.audio.start_benchmark_output();
    h.app.model.prefs.scene_sound.enabled = true;
    h.app.model.prefs.model_preview_shading = ModelShading::GameShaders;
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
            && let Some(Err(error)) = &state.data
        {
            panic!("{tag}: {error}");
        }
        if let Some(rect) = sample.viewport {
            first_callback.get_or_insert(started.elapsed());
            let renderer = window.state.renderer.read();
            let resources = renderer.callback_resources.get::<ViewportResources>().expect("installed viewport renderer");
            assert!(resources.failure().is_none(), "{:?}", resources.failure());
            if !sample.building && resources.view_count() == 1 && last_view_settled(&h.ctx) {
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
    println!("launch campaign=on frames={launch_frames} first_callback_ms={:.3} tab_to_visible_ms={:.3} selection_to_visible_ms={:.3}",
        first_callback.unwrap().as_secs_f64() * 1000.0,
        (visible_at - started).as_secs_f64() * 1000.0,
        (visible_at - selected_at).as_secs_f64() * 1000.0);
    print_samples("first visible frame", &[sample]);
    assert!(preview(&h, &object).game_shaders);

    let started = Instant::now();
    loop {
        let frame = window.frame(&mut h, vec![]);
        assert_eq!(frame.viewport, Some(viewport));
        let sound = scene::view(&h.ctx, &object);
        if let Some(error) = sound.as_ref().and_then(|sound| sound.error.as_deref()) {
            panic!("{tag}: scene sound: {error}");
        }
        if sound.is_some_and(|sound| sound.world.is_some() && !sound.preparing && !sound.paused)
            && h.app.audio.benchmark_audio().2 > 0
            && !preview(&h, &object).textures_pending
        {
            break;
        }
        assert!(started.elapsed() < SETUP_TIMEOUT, "{tag}: preview assets or scene audio did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }

    let select = |off: bool| {
        FRAME_PART_OFF.set(off.then_some("campaign"));
        assert_eq!(frame_caches_off("campaign"), off);
        assert_eq!(frame_caches_off("campaign_draw"), off);
        assert_eq!(frame_caches_off("campaign_audio"), off);
    };
    for off in [false, true] {
        select(off);
        sweep(&window, &mut h, &object, viewport);
    }
    let mut by_condition = [Vec::new(), Vec::new()];
    for (turn, off) in [false, true, true, false, true, false, false, true].into_iter().enumerate() {
        select(off);
        let before = h.app.audio.benchmark_audio().2;
        let samples = sweep(&window, &mut h, &object, viewport);
        let consumed = h.app.audio.benchmark_audio().2 - before;
        assert!(consumed > 0, "{tag}: offline mixer stopped");
        assert!(scene::view(&h.ctx, &object).is_some_and(|sound| {
            sound.world.is_some() && !sound.paused && sound.error.is_none()
        }), "{tag}: lost the active object sound world");
        let label = if off { "off" } else { "on" };
        print_samples(&format!("turn={turn} campaign={label} mix_frames={consumed}"), &samples);
        by_condition[usize::from(off)].extend(samples);
    }
    print_samples("steady campaign=on", &by_condition[0]);
    print_samples("steady campaign=off", &by_condition[1]);

    // Read back the Game Shaders target, outside all timing samples. Replay
    // the same pose and shader time at each side, including the view's alpha.
    let gpu = blam_render::rasterizer::rasterizer::Gpu::from_host(
        window.state.device.clone(), window.state.queue.clone(), &window.state.adapter,
    );
    let capture = || {
        let renderer = window.state.renderer.read();
        let resources = renderer.callback_resources.get::<ViewportResources>().unwrap();
        let views = resources.view_ids();
        assert_eq!(views.len(), 1);
        assert!(resources.pipelines_idle() && resources.failure().is_none());
        let target = &resources.targets(views[0]).unwrap().ldr;
        blam_render::rasterizer::rasterizer_readback::read_back_rgba8(&gpu, target)
    };
    let center = viewport.center();
    window.frame(&mut h, vec![pointer_at(center), press(center, true)]);
    let mut last = Vec::new();
    for (index, dx) in [40.0, 160.0, 0.0, -160.0, -40.0].into_iter().enumerate() {
        window.frame(&mut h, vec![pointer_at(center + egui::vec2(dx, 0.0))]);
        let yaw = preview(&h, &object).yaw;
        let mut pictures = Vec::new();
        for off in [index % 2 == 0, index % 2 != 0] {
            select(off);
            let sample = window.at_current_time(&mut h, vec![]);
            assert_eq!(preview(&h, &object).yaw, yaw);
            assert!(sample.viewport == Some(viewport) && !sample.building && last_view_settled(&h.ctx));
            pictures.push(capture());
        }
        assert_eq!(pictures[0].len(), pictures[1].len());
        let changed = pictures[0].as_chunks::<4>().0.iter().zip(pictures[1].as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 0, "{id}: yaw={yaw}");
        assert!(pictures[0] != last, "the picture must follow the orbit");
        last = pictures.pop().unwrap();
        println!("object pixels {id} yaw={yaw} pixels={} changed={changed}", last.len() / 4);
        if std::env::var_os("BABOON_OBJECT_GPU").is_some() {
            select(false);
            trace_gpu(&window, &mut h, &id, yaw);
        }
    }
    window.frame(&mut h, vec![press(center, false)]);
}
