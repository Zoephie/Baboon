//! A lost GPU device (sleep, a driver reset), and the app resuming in place
//! on a new one: the same pictures, nothing failed, no panic.
//!
//! The loss is forced as the engine's and egui's own tests force it:
//! `Device::destroy`, then a poll, which runs the same wgpu paths a real loss
//! takes once reported (every call on the device fails, staging buffers
//! can't be made, buffers made after it are invalid). The recovery is
//! eframe's (the egui fork's `recover_lost_device`) done by hand: a new
//! render state on a new instance, the managed textures queued whole again
//! (`Context::reupload_all_textures`), then the app's hook,
//! [`sync_render_state`], at the next pass.
//!
//! The screen holds an object preview (a Halo 3 biped, as the object gate
//! loads it), a level view (riverworld, Animate off, its exposure held) and
//! egui's text. Its picture after the recovery must equal the one before,
//! and both must equal the same screen drawn on a third device never lost
//! (the control that the comparison is deterministic).
//!
//! Between the loss and the recovery one pass draws on the lost device: its
//! egui upload fails (reported, not a panic), and the views' paint
//! callbacks are prepared and painted all the same, as a loss arriving
//! between egui's upload and the views' prepare leaves them.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu;

use blam_render::main::main_game::{LevelRequest, LoadedLevel, load_level};
use blam_render::rasterizer::GpuTexture;
use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
use blam_render::render::views::render_view::ViewportResources;

use super::object_view::{last_view, report};
use super::panel::{LevelView, PanelTag, draw_panel};
use super::state::{GpuOwner, dropped_owners, generation, host, sync_render_state, with_tab_state};
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shot_frame};
use crate::app::model_preview::panel::say_preview_source;
use crate::app::model_preview::state::{ModelPreviewState, ModelRenderMode};
use crate::app::model_preview::viewport::draw_model_viewport;
use crate::core::game::GameId;

/// The app's surface format on Metal.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SCREEN: [u32; 2] = [1200, 600];
/// The longest a view may take to land its pipelines and textures.
const SETTLE: Duration = Duration::from_secs(300);
/// egui's clock, held: the object preview's clock is egui's.
const TIME: f64 = 2.0;
const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";
const LEVEL_KEY: &str = "device-lost-riverworld";
const OBJECT: &str = "objects\\characters\\masterchief\\masterchief";

/// What a device told: its loss, and the errors no scope caught.
#[derive(Default)]
struct Watch {
    lost: AtomicBool,
    /// Errors while the device was not lost: each a failure.
    errors: Mutex<Vec<String>>,
    /// Errors after the loss, let go of as the app's painter lets them go.
    ignored: AtomicUsize,
}

/// Watch `device` as the egui fork's painter watches its devices.
fn watch(device: &wgpu::Device) -> Arc<Watch> {
    let watch = Arc::new(Watch::default());
    let lost = Arc::clone(&watch);
    device.set_device_lost_callback(move |_reason, _message| lost.lost.store(true, Ordering::Release));
    let errors = Arc::clone(&watch);
    device.on_uncaptured_error(Arc::new(move |error| {
        if errors.lost.load(Ordering::Acquire) {
            errors.ignored.fetch_add(1, Ordering::Relaxed);
        } else {
            errors.errors.lock().unwrap_or_else(PoisonError::into_inner).push(error.to_string());
        }
    }));
    watch
}

fn screen_texture(device: &wgpu::Device) -> GpuTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("device lost screen"),
        size: wgpu::Extent3d { width: SCREEN[0], height: SCREEN[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTexture { texture, view, format: FORMAT, size: [SCREEN[0], SCREEN[1], 1], mips: 1 }
}

/// The screen's two views: the object preview and the level's tab.
struct Views<'a> {
    data: &'a ModelPreviewData,
    state: &'a mut ModelPreviewState,
    level: &'a PanelTag<'a>,
}

impl Views<'_> {
    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.label("A lost GPU device: the same screen on the new one");
        let top = ui.cursor().min;
        let object = egui::Rect::from_min_size(top, egui::vec2(480.0, 400.0));
        let level = egui::Rect::from_min_size(top + egui::vec2(500.0, 0.0), egui::vec2(680.0, 520.0));
        let (data, state) = (self.data, &mut *self.state);
        ui.scope_builder(egui::UiBuilder::new().max_rect(object), |ui| draw_model_viewport(ui, data, state, object.size()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(level), |ui| draw_panel(ui, self.level, None, None));
    }
}

/// egui and the app's host on one render state, painting as eframe paints.
struct Harness {
    ctx: egui::Context,
    render_state: egui_wgpu::RenderState,
    watch: Arc<Watch>,
    generation: u64,
    screen: GpuTexture,
    /// The level's exposure held at, once held ([`hold_exposure`]).
    held: Option<(Arc<LoadedLevel>, f32)>,
}

impl Harness {
    /// A context keeping CPU copies of its textures (as eframe's wgpu path
    /// does), the host installed through the app's hook.
    fn new(render_state: egui_wgpu::RenderState) -> Self {
        let ctx = egui::Context::default();
        ctx.tex_manager().write().set_retain_images(true);
        let watch = watch(&render_state.device);
        assert!(sync_render_state(&ctx, Some(&render_state), 0), "the first sync installs the host");
        assert!(!sync_render_state(&ctx, Some(&render_state), 0), "the same generation installs nothing again");
        let screen = screen_texture(&render_state.device);
        Self { ctx, render_state, watch, generation: 0, screen, held: None }
    }

    /// One pass painted as eframe paints: the app's hook, the UI, the
    /// textures, egui's upload with the views' `prepare`, then egui's pass.
    /// Whether egui's upload failed.
    fn pass(&mut self, views: &mut Views<'_>) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN[0] as f32, SCREEN[1] as f32))),
            time: Some(TIME),
            focused: true,
            ..Default::default()
        };
        let (render_state, generation) = (&self.render_state, self.generation);
        let mut output = self.ctx.run_ui(input, |ui| {
            // `App::logic`'s hook, before the views draw.
            sync_render_state(ui.ctx(), Some(render_state), generation);
            egui::CentralPanel::default().show(ui, |ui| views.draw(ui));
        });
        if let Some((loaded, stops)) = &self.held {
            hold_exposure(loaded, *stops);
        }
        let rs = &self.render_state;
        let lost = self.watch.lost.load(Ordering::Acquire);
        let mut renderer = rs.renderer.write();
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                renderer.update_texture(&rs.device, &rs.queue, *id, delta);
            }
        }
        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SCREEN, pixels_per_point: output.pixels_per_point };
        let mut encoder = rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("device lost") });
        let mut buffers = renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
        let upload_failed = renderer.upload_failed();
        // On the lost device egui prepares no callback once its upload
        // fails: prepare and paint the views' alone (no mesh to upload), as
        // a loss between egui's upload and their prepare leaves them.
        let jobs = if upload_failed && lost {
            let callbacks: Vec<egui::ClippedPrimitive> = jobs.into_iter().filter(|job| matches!(job.primitive, egui::epaint::Primitive::Callback(_))).collect();
            assert!(!callbacks.is_empty(), "the views painted callbacks");
            buffers.extend(renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &callbacks, &screen));
            callbacks
        } else {
            jobs
        };
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("device lost egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.screen.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        buffers.push(encoder.finish());
        rs.queue.submit(buffers);
        // A lost device's poll is an error; the frame is done either way.
        let _ = rs.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(30)) });
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
        output.textures_delta.clear();
        upload_failed
    }

    fn with_resources<R>(&self, f: impl FnOnce(&ViewportResources) -> R) -> R {
        let renderer = self.render_state.renderer.read();
        f(renderer.callback_resources.get::<ViewportResources>().expect("the host's resources"))
    }

    /// Passes until both views drew everything with nothing pending.
    fn settle(&mut self, views: &mut Views<'_>) {
        let started = Instant::now();
        loop {
            self.pass(views);
            let object = last_view(&self.ctx).and_then(|view| report(&self.ctx, view)).unwrap_or_default();
            assert!(object.failure_text().is_none(), "the object view failed: {:?}", object.failure_text());
            let (level_failure, level_settled, idle) = self.with_resources(|resources| (resources.level_failure().map(str::to_owned), resources.level_settled(), resources.pipelines_idle()));
            assert!(level_failure.is_none(), "the level failed: {level_failure:?}");
            let object_settled = object.drawing && object.stats.is_some() && object.shown && !object.settling();
            if object_settled && level_settled && idle {
                // The reports a pass reads are the frame before's: two more
                // passes draw the settled picture.
                self.pass(views);
                self.pass(views);
                return;
            }
            assert!(started.elapsed() < SETTLE, "the views never settled: object {object:?}, level settled {level_settled}, pipelines idle {idle}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The screen as the app shows it.
    fn screen(&self) -> Vec<u8> {
        let gpu = host(&self.ctx).expect("the host").gpu.clone();
        read_back_rgba8(&gpu, &self.screen)
    }

    fn errors(&self) -> Vec<String> {
        self.watch.errors.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x != y).count()
}

/// The biped, loaded as the object gate loads it.
fn object(source: &crate::core::source::TagSource) -> (ModelPreviewData, ModelPreviewState) {
    let shot = Shot { model: OBJECT.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
    let loaded = shot_frame(source, &shot, &ShotOptions::new(GameId::Halo3));
    let (data, mut state) = (loaded.data, loaded.state);
    state.game_shaders = true;
    state.render_mode = ModelRenderMode::Textured;
    state.show_grid = false;
    (data, state)
}

/// The tab's kit said as the app's panel says it, over the state holding
/// `data` as the app's state holds the loaded preview (as the object gate).
fn say_as_the_panel(ctx: &egui::Context, state: &mut ModelPreviewState, data: &ModelPreviewData, source: &crate::core::source::TagSource) {
    let kept = state.data.replace(Ok(data.clone()));
    say_preview_source(ctx, state, source.loose_root(), source.definitions_root(), Some(GameId::Halo3));
    state.data = kept;
}

/// The level's tab in `ctx`'s memory, loaded and held still (Animate off).
fn open_level(ctx: &egui::Context, loaded: &Arc<LoadedLevel>) {
    let view = with_tab_state::<LevelView, _>(ctx, LEVEL_KEY, |view| view.clone());
    let mut inner = view.0.lock().unwrap_or_else(PoisonError::into_inner);
    inner.started = true;
    inner.loaded = Some(Arc::clone(loaded));
    inner.paused = true;
}

/// Halo 3's auto exposure keeps metering with Animate off (as the game's
/// does), and a view's walk puts it back on: held at `stops` after every
/// pass's UI, before its frame is prepared (where the meter steps), as the
/// panel clock's test holds it, so every screen here draws at one exposure.
fn hold_exposure(loaded: &LoadedLevel, stops: f32) {
    if let Some(halo3) = loaded.scene.halo3.as_ref() {
        let mut fx = halo3.state.view().camera_fx;
        fx.exposure.stops = stops;
        fx.exposure.auto = false;
        halo3.state.set_camera_fx(fx);
    }
}

/// The exposure the level's meter has reached, stops.
fn metered_stops(loaded: &LoadedLevel) -> Option<f32> {
    loaded.scene.halo3.as_ref().map(|halo3| halo3.state.view().camera_fx.stops())
}

#[test]
fn a_lost_device_resumes_in_place_with_the_same_pictures() {
    let name = "a_lost_device_resumes_in_place_with_the_same_pictures";
    let Some(source) = kit_source(GameId::Halo3) else {
        eprintln!("{name}: skipped, no Halo 3 kit");
        return;
    };
    let tags = source.loose_root().expect("a loose kit").to_path_buf();
    let file = tags.join("levels/multi/riverworld/riverworld.scenario");
    if !file.exists() {
        blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
        return;
    }
    let Some(first) = crate::app::tests::shots::wgpu_render_state() else {
        eprintln!("{name}: skipped, no adapter");
        return;
    };
    let definitions = crate::core::bundled::locate_definitions_root();
    let request = LevelRequest {
        host: crate::app::model_preview::load::render_host::render_host(),
        tags_root: tags.clone(),
        kit_root: None,
        game: GameId::Halo3,
        definitions_root: definitions.clone(),
        scenario: SCENARIO.to_owned(),
        document: None,
        selection: None,
    };
    let loaded: Arc<LoadedLevel> = load_level(request).expect("riverworld loads");
    let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
    let level = PanelTag {
        key: LEVEL_KEY,
        display_path: "levels/multi/riverworld/riverworld.scenario",
        group_tag: u32::from_be_bytes(*b"scnr"),
        group_name: Some("scenario"),
        game: Some(GameId::Halo3),
        tag: &document,
        tags_root: Some(tags.as_path()),
        kit_root: None,
        definitions_root: Some(definitions.as_path()),
    };

    // Before: everything drawn and settled on the first device.
    let (data, mut state) = object(&source);
    let mut harness = Harness::new(first);
    say_as_the_panel(&harness.ctx, &mut state, &data, &source);
    open_level(&harness.ctx, &loaded);
    let mut views = Views { data: &data, state: &mut state, level: &level };
    harness.settle(&mut views);
    let held = metered_stops(&loaded).map(|stops| (Arc::clone(&loaded), stops));
    harness.held.clone_from(&held);
    harness.settle(&mut views);
    let before = harness.screen();
    // Control: with no loss the screen holds still, pass after pass.
    for _ in 0..20 {
        harness.pass(&mut views);
    }
    assert_eq!(differing(&before, &harness.screen()), 0, "control: with no loss the screen holds still");
    assert!(harness.errors().is_empty(), "errors before the loss: {:?}", harness.errors());
    let old_id = host(&harness.ctx).expect("the host").gpu.id;
    let open_tab = with_tab_state::<LevelView, _>(&harness.ctx, LEVEL_KEY, |view| view.clone());
    let camera_before = open_tab.0.lock().unwrap_or_else(PoisonError::into_inner).camera.expect("the open level has a camera");
    // An object view's claim taken on the first device, let go of after the
    // recovery: its token must reach the new host's queue.
    let owner = GpuOwner::default();
    let token = owner.token(&harness.ctx).expect("the host is installed");

    // The loss.
    harness.render_state.device.destroy();
    let _ = harness.render_state.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(5)) });
    assert!(harness.watch.lost.load(Ordering::Acquire), "the device's lost callback ran");

    // A pass on the lost device: no panic, the upload failure reported.
    let failed = harness.pass(&mut views);
    assert!(failed, "egui's upload on the lost device is reported as failed");
    println!("{name}: {} errors on the lost device let go of", harness.watch.ignored.load(Ordering::Relaxed));

    // During failed replacement attempts eframe has no render state. The
    // logic hook must leave the host and the open CPU scene in place.
    let old_host = host(&harness.ctx).expect("the host before recovery");
    for _ in 0..3 {
        assert!(!sync_render_state(&harness.ctx, None, harness.generation));
        assert!(Arc::ptr_eq(&old_host, &host(&harness.ctx).expect("the retained host")));
    }
    drop(old_host);

    // The recovery, as eframe does it, then the app's hook at the next pass.
    let Some(second) = crate::app::tests::shots::wgpu_render_state() else { panic!("no second device") };
    harness.watch = watch(&second.device);
    harness.screen = screen_texture(&second.device);
    harness.render_state = second;
    harness.generation = 1;
    assert!(harness.ctx.reupload_all_textures() > 0, "the managed textures are queued again");
    harness.settle(&mut views);
    let after = harness.screen();
    let resumed_tab = with_tab_state::<LevelView, _>(&harness.ctx, LEVEL_KEY, |view| view.clone());
    assert!(Arc::ptr_eq(&resumed_tab.0, &open_tab.0), "recovery kept the open tab");
    {
        let tab = resumed_tab.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(Arc::ptr_eq(tab.loaded.as_ref().expect("the level is still open"), &loaded), "recovery kept the loaded level and its selection");
        assert_eq!(tab.camera, Some(camera_before), "recovery kept the camera");
        assert!(tab.job.is_none(), "recovery did not start another load");
    }
    let new_host = host(&harness.ctx).expect("the host");
    assert_ne!(new_host.gpu.id, old_id, "the host draws on the new device");
    assert_eq!(generation(&harness.ctx), Some(1), "installed for the recovery's generation");
    assert!(harness.render_state.renderer.read().callback_resources.get::<ViewportResources>().is_some(), "the new renderer holds the host's resources");
    {
        let renderer = harness.render_state.renderer.read();
        let textures = harness.ctx.tex_manager();
        let textures = textures.read();
        let missing: Vec<_> = textures.allocated().map(|(id, _)| *id).filter(|id| renderer.texture(id).is_none()).collect();
        assert!(missing.is_empty(), "every managed texture is on the new device ({} allocated), missing {missing:?}", textures.num_allocated());
    }
    drop(owner);
    assert!(dropped_owners(&harness.ctx).contains(&token), "an owner from before the loss frees through the new host");
    assert!(harness.errors().is_empty(), "errors on the new device: {:?}", harness.errors());

    // The control: the same screen on a third device, never lost.
    let Some(third) = crate::app::tests::shots::wgpu_render_state() else { panic!("no third device") };
    let (control_data, mut control_state) = object(&source);
    let mut control = Harness::new(third);
    control.held = held;
    say_as_the_panel(&control.ctx, &mut control_state, &control_data, &source);
    open_level(&control.ctx, &loaded);
    let mut control_views = Views { data: &control_data, state: &mut control_state, level: &level };
    control.settle(&mut control_views);
    let never_lost = control.screen();
    assert!(control.errors().is_empty(), "errors on the control's device: {:?}", control.errors());

    let (recovered, deterministic) = (differing(&before, &after), differing(&before, &never_lost));
    println!("{name}: {recovered} px differ after the recovery, {deterministic} px on a device never lost (the control)");
    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
        for (label, pixels) in [("before", &before), ("after", &after), ("never_lost", &never_lost)] {
            let path = std::path::PathBuf::from(&dir).join(format!("device_lost_{label}.png"));
            image::RgbaImage::from_raw(SCREEN[0], SCREEN[1], pixels.clone()).expect("a whole screen").save(&path).expect("the PNG saves");
        }
    }
    assert_eq!(deterministic, 0, "control: the same screen drawn on a device never lost must match, or the comparison cannot tell");
    assert_eq!(recovered, 0, "the screen after the recovery is the screen before it");
}
