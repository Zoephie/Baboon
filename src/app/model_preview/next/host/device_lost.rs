//! A lost GPU device (sleep, a driver reset), and the app resuming in place
//! on a new one: the same pictures, nothing failed, no panic.
//!
//! The loss is forced as the engine's and egui's own tests force it:
//! `Device::destroy`, then a poll, which runs the same wgpu paths a real loss
//! takes once reported (every call on the device fails, staging buffers
//! can't be made, buffers made after it are invalid). The recovery is
//! eframe's (the egui fork's `recover_lost_device`) done by hand: a new
//! render state on a new instance, the retained textures queued whole again
//! (`Context::reupload_all_textures`), then the app's hook,
//! [`sync_render_state`], at the next pass.
//!
//! The screen holds a Halo 3 biped as an object preview, a level
//! (riverworld), both with their clocks stopped, a second tab on the biped,
//! a bitmap canvas, and egui's text. Its picture after the recovery must be the one before,
//! and both must be the picture of a third device never lost.
//!
//! Between the loss and the recovery one pass draws on the lost device, with
//! the cameras moved so that there is something to draw: its egui upload
//! fails (reported, not a panic), and the views' paint callbacks are prepared
//! and painted all the same, as a loss arriving between egui's upload and the
//! views' prepare leaves them.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu;

use blam_render::main::preview_load::{Cancel, LevelRequest, LoadError, LoadOptions, LoadServices, LoadedPreview, ObjectRequest, PreviewLoad, VideoSettings};
use blam_render::rasterizer::GpuTexture;
use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
use blam_render::render::render_layer_filter::LevelLayers;
use blam_render::render::render_structure::starting_camera;
use blam_render::render::render_studio::{Backdrop, DecoratorPage, RenderMode, ShownModel, StudioExposure, StudioInput, StudioLight, StudioSwitches};
use blam_render::render::views::render_view::ViewportResources;
use blam_render::render::views::render_view_frame::{OwnerId, ViewId, ViewInput, ViewProblem};
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::decorators::decorator_placement_reach::Layout;
use blam_sim::game::game_rules::GameRules;
use blam_sim::objects::object_placement::{CreationOptions, ObjectPicks};
use blam_sim::tag_files::TagKit;
use blam_sim::tag_files::object_load::ObjectLoadSettings;
use blam_sim::tag_files::test_kits::kit;
use blam_tags::game::GameId;

use super::clock::PreviewClock;
use super::present::problem_text;
use super::state::{begin_app_frame, generation, host, sync_render_state};
use super::view::{ViewContent, ViewHost, WorldView};
use crate::app::editor::bitmap_paint::{ChannelMask, paint_page_image};
use crate::app::editor::bitmap_state::{BitmapPreviewViewSettings, PageImage, PageImageHandle};
use crate::app::model_preview::load::job::JobCx;
use crate::app::ui_kit::pace::Pace;

/// The app's surface format on Metal.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SCREEN: [u32; 2] = [1200, 600];
/// The longest a view may take to land its pipelines and textures.
const SETTLE: Duration = Duration::from_secs(300);
/// egui's clock, held.
const TIME: f64 = 2.0;
const SCENARIO: &str = r"levels\multi\riverworld\riverworld";
const OBJECT: &str = r"objects\characters\masterchief\masterchief";
const BITMAP_PIXEL: [u8; 4] = [0, 255, 0, 255];
const BITMAP_CENTER: [usize; 2] = [280, 475];
/// How far two devices' pictures may be apart in a channel: each measures
/// its own way to the exposure the level settles at.
const NEAR: u8 = 2;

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

/// A page: a loaded world, its views, and a clock that stands still.
struct Page {
    loaded: LoadedPreview,
    views: ViewHost,
    clock: PreviewClock,
    camera: FlyingCamera,
    studio: Option<Arc<StudioInput>>,
}

impl Page {
    fn new(loaded: LoadedPreview, views: ViewHost, studio: Option<StudioInput>) -> Self {
        let start = loaded.level.as_ref().and_then(|level| level.start.as_ref());
        let camera = starting_camera(start, &loaded.world.assets.bounds);
        Self { loaded, views, clock: a_stopped_clock(), camera, studio: studio.map(Arc::new) }
    }
}

fn a_stopped_clock() -> PreviewClock {
    let mut clock = PreviewClock::for_game(Some(GameId::Halo3));
    clock.set_paused(true);
    clock
}

/// How the biped stands alone.
fn studio() -> StudioInput {
    StudioInput {
        backdrop: Backdrop::Theme([0.1, 0.1, 0.12]),
        exposure: StudioExposure::Default,
        light: StudioLight::Default,
        switches: StudioSwitches { prt: true, bloom: true, lights: true, effects: true, ..StudioSwitches::default() },
        mode: RenderMode::Textured,
        slots: false,
        shown: ShownModel::ByDistance,
        decorators: DecoratorPage { fade: 1.0, sway: 0.0, level: None },
    }
}

/// What is on screen.
struct Screen {
    object: Page,
    level: Page,
    /// Another tab on the biped, closed after the recovery.
    second: Option<ViewHost>,
    bitmap: PageImageHandle,
    /// How far the cameras stand from their places, in world units.
    moved: f32,
}

impl Screen {
    fn draw(&mut self, ui: &mut egui::Ui) {
        ui.label("A lost GPU device: the same screen on the new one");
        let top = ui.cursor().min;
        let at = |x: f32, y: f32, width: f32, height: f32| egui::Rect::from_min_size(top + egui::vec2(x, y), egui::vec2(width, height));
        let app_frame = host(ui.ctx()).expect("the host").app_frame();
        let moved = self.moved;
        for (page, rect) in [(&mut self.object, at(0.0, 0.0, 480.0, 400.0)), (&mut self.level, at(500.0, 0.0, 680.0, 520.0))] {
            draw_view(ui, &mut page.views, &mut page.loaded, &mut page.clock, (page.camera, moved), &page.studio, app_frame, rect);
        }
        if let Some(views) = &mut self.second {
            let page = &mut self.object;
            draw_view(ui, views, &mut page.loaded, &mut page.clock, (page.camera, moved), &page.studio, app_frame, at(0.0, 410.0, 200.0, 110.0));
        }
        let [x, y] = BITMAP_CENTER.map(|axis| axis as f32);
        let rect = egui::Rect::from_center_size(egui::pos2(x, y), egui::vec2(80.0, 60.0));
        paint_page_image(
            ui,
            rect,
            &self.bitmap,
            BitmapPreviewViewSettings::default(),
            ChannelMask { red: true, green: true, blue: true, alpha: true },
            rect,
        );
    }

    fn views(&self) -> impl Iterator<Item = &ViewHost> {
        [&self.object.views, &self.level.views].into_iter().chain(&self.second)
    }

    fn settled(&self) -> bool {
        self.views().all(ViewHost::settled)
    }

    /// The views and worlds on screen.
    fn names(&self) -> Vec<Option<ViewId>> {
        self.views().map(ViewHost::last_pane).collect()
    }

    /// Fails if a view could not draw its world.
    fn check(&self) {
        for views in self.views() {
            let problem = views.last_pane().and_then(|pane| views.report(pane, |report| report.problem.clone())).flatten();
            match problem {
                None => {}
                Some(ViewProblem::Partial(why)) => println!("drawn without something: {why}"),
                Some(problem @ (ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_))) => panic!("{}", problem_text(&problem)),
            }
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "one call for the three views")]
fn draw_view(
    ui: &mut egui::Ui,
    views: &mut ViewHost,
    loaded: &mut LoadedPreview,
    clock: &mut PreviewClock,
    (mut camera, moved): (FlyingCamera, f32),
    studio: &Option<Arc<StudioInput>>,
    app_frame: u64,
    rect: egui::Rect,
) {
    let pane = views.pane(ui, rect, "page");
    camera.position.z += moved;
    let input = ViewInput {
        view: camera.view(GameRules::of(Some(GameId::Halo3)).camera, pane.size),
        layers: LevelLayers::default(),
        color: None,
        all_clusters: false,
        app_frame,
        overlay: Arc::default(),
        labels: None,
        hidden: Arc::from([]),
        only: None,
        studio: studio.clone(),
    };
    let moments = clock.tick(TIME, app_frame, None);
    let content = WorldView { world: &mut loaded.world, moments, input, pace: Pace::Moving, changed: false, sound: None };
    views.show(ui, &pane, ViewContent::World(content));
}

/// egui and the app's host on one render state, painting as eframe paints.
struct Harness {
    ctx: egui::Context,
    render_state: egui_wgpu::RenderState,
    watch: Arc<Watch>,
    generation: u64,
    screen: GpuTexture,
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
        Self { ctx, render_state, watch, generation: 0, screen }
    }

    /// One pass painted as eframe paints: the app's hook, the UI, the
    /// textures, egui's upload with the views' `prepare`, then egui's pass.
    /// Whether egui's upload failed.
    fn pass(&mut self, content: &mut Screen) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN[0] as f32, SCREEN[1] as f32))),
            time: Some(TIME),
            focused: true,
            ..Default::default()
        };
        let (render_state, generation) = (&self.render_state, self.generation);
        let mut output = self.ctx.run_ui(input, |ui| {
            // `App::logic`'s hooks, before the views draw.
            sync_render_state(ui.ctx(), Some(render_state), generation);
            begin_app_frame(ui.ctx());
            egui::CentralPanel::default().show(ui, |ui| content.draw(ui));
        });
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

    /// Passes until every view shows its whole picture with nothing pending.
    fn settle(&mut self, content: &mut Screen) {
        let started = Instant::now();
        let mut passes = 0u64;
        loop {
            self.pass(content);
            content.check();
            if content.settled() {
                // The report is of the frame just drawn: that is on screen
                // only where the picture was whole before it.
                self.pass(content);
                return;
            }
            passes += 1;
            if passes.is_power_of_two() {
                for (index, view) in content.views().enumerate().filter(|(_, view)| !view.settled()) {
                    let report = view.last_pane().and_then(|pane| view.report(pane, |r| {
                        (r.world, r.gate, r.wants_frame, r.stats.draws, r.stats.draws_waiting, r.stats.errors.clone())
                    }));
                    eprintln!("device {} pass {passes} view {index}: {report:?}", self.generation);
                }
            }
            assert!(started.elapsed() < SETTLE, "the views never settled");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The screen as the app shows it.
    fn screen(&self) -> Vec<u8> {
        read_back_rgba8(host(&self.ctx).expect("the host").gpu(), &self.screen)
    }

    fn errors(&self) -> Vec<String> {
        self.watch.errors.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// What a load for `owner` works with, as a page's job gets it.
    fn services(&self, owner: OwnerId, kit: &TagKit) -> LoadServices {
        let job = JobCx { cancel: Cancel::default(), progress: Arc::default() };
        host(&self.ctx).expect("the host").load_services(owner, kit.clone(), &job)
    }
}

/// How many pixels of the two are further apart than `most` in a channel.
fn differing(a: &[u8], b: &[u8], most: u8) -> usize {
    assert_eq!(a.len(), b.len());
    let far = |(x, y): (&[u8; 4], &[u8; 4])| x.iter().zip(y).any(|(x, y)| x.abs_diff(*y) > most);
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|pair| far(*pair)).count()
}

const OPTIONS: LoadOptions = LoadOptions { game_shaders: true, video: VideoSettings { high_shadow_quality: false, antialiasing: true } };

fn load_object(harness: &Harness, kit: &TagKit) -> Page {
    let views = ViewHost::default();
    let request = ObjectRequest {
        tag: kit.tags().key((b"bipd", OBJECT)).expect("the biped's name"),
        settings: ObjectLoadSettings { game_shaders: true, picks: ObjectPicks::default() },
        decorators: Layout::default(),
        options: OPTIONS,
        foreign: None,
    };
    let loaded = PreviewLoad::new(harness.services(views.owner(), kit)).object(request);
    Page::new(loaded_or_fail(loaded, OBJECT), views, Some(studio()))
}

fn open_level(harness: &Harness, kit: &TagKit) -> Page {
    let views = ViewHost::default();
    let request = LevelRequest { scenario: SCENARIO.into(), selection: None, creation: CreationOptions::default(), previous: None, options: OPTIONS };
    let loaded = PreviewLoad::new(harness.services(views.owner(), kit)).level(request);
    Page::new(loaded_or_fail(loaded, SCENARIO), views, None)
}

fn loaded_or_fail(loaded: Result<LoadedPreview, LoadError>, tag: &str) -> LoadedPreview {
    match loaded {
        Ok(loaded) => loaded,
        Err(LoadError::Failed(why)) => panic!("{tag} did not load: {why}"),
        Err(LoadError::Cancelled) => panic!("{tag}: nobody cancelled this load"),
    }
}

#[test]
fn a_lost_device_resumes_in_place_with_the_same_pictures() {
    let name = "a_lost_device_resumes_in_place_with_the_same_pictures";
    let Some(kit) = kit(GameId::Halo3) else {
        eprintln!("{name}: skipped, no Halo 3 kit");
        return;
    };
    let Some(first) = crate::app::tests::shots::wgpu_render_state() else {
        eprintln!("{name}: skipped, no adapter");
        return;
    };

    // Before: everything drawn and settled on the first device.
    let mut harness = Harness::new(first);
    let (object, level) = (load_object(&harness, &kit), open_level(&harness, &kit));
    let bitmap = PageImageHandle::new(PageImage::Rgba { size: [1, 1], bytes: Arc::from(BITMAP_PIXEL) });
    let mut content = Screen { object, level, second: Some(ViewHost::default()), bitmap, moved: 0.0 };
    harness.pass(&mut content);
    let nothing_yet = harness.screen();
    harness.settle(&mut content);
    let before = harness.screen();
    let [x, y] = BITMAP_CENTER;
    let bitmap_offset = (y * SCREEN[0] as usize + x) * 4;
    assert_eq!(&before[bitmap_offset..bitmap_offset + 4], &BITMAP_PIXEL, "the bitmap canvas painted");
    // Control: with no loss the screen holds still, pass after pass, and it
    // is not the empty one.
    for _ in 0..20 {
        harness.pass(&mut content);
    }
    assert_eq!(differing(&before, &harness.screen(), 0), 0, "control: with no loss the screen holds still");
    assert!(differing(&before, &nothing_yet, NEAR) > before.len() / 16, "control: the views fill a good part of the screen");
    assert!(harness.errors().is_empty(), "errors before the loss: {:?}", harness.errors());
    let old_id = host(&harness.ctx).expect("the host").gpu().id;
    let panes = content.names();
    let worlds = [content.object.loaded.world.id, content.level.loaded.world.id];

    // The loss.
    harness.render_state.device.destroy();
    let _ = harness.render_state.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(5)) });
    assert!(harness.watch.lost.load(Ordering::Acquire), "the device's lost callback ran");

    // A pass on the lost device: no panic, the upload failure reported.
    content.moved = 0.05;
    let failed = harness.pass(&mut content);
    content.moved = 0.0;
    assert!(failed, "egui's upload on the lost device is reported as failed");
    println!("{name}: {} errors on the lost device let go of", harness.watch.ignored.load(Ordering::Relaxed));

    // While eframe fails to make another device it has no render state. The
    // logic hook must leave the host in place.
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
    assert!(harness.ctx.reupload_all_textures() > 0, "the retained textures are queued again");
    harness.settle(&mut content);
    let after = harness.screen();
    assert_eq!(&after[bitmap_offset..bitmap_offset + 4], &BITMAP_PIXEL, "the bitmap callback uploaded on the replacement device");
    assert_eq!(content.names(), panes, "the tabs kept their views");
    assert_eq!([content.object.loaded.world.id, content.level.loaded.world.id], worlds, "nothing was loaded again");
    let new_host = host(&harness.ctx).expect("the host");
    assert_ne!(new_host.gpu().id, old_id, "the host draws on the new device");
    assert_eq!(generation(&harness.ctx), Some(1), "installed for the recovery's generation");
    {
        let renderer = harness.render_state.renderer.read();
        assert!(renderer.callback_resources.get::<ViewportResources>().is_some(), "the new renderer holds the host's resources");
        let textures = harness.ctx.tex_manager();
        let textures = textures.read();
        let missing: Vec<_> = textures.allocated().map(|(id, _)| *id).filter(|id| renderer.texture(id).is_none()).collect();
        assert!(missing.is_empty(), "every managed texture is on the new device ({} allocated), missing {missing:?}", textures.num_allocated());
    }

    // A tab from before the loss that closes now is let go of by the new
    // host, and only that one.
    let has_picture = |pane: Option<ViewId>| new_host.with_viewport(|viewport| pane.is_some_and(|pane| viewport.has_picture(pane)));
    assert_eq!(has_picture(panes[2]), Some(true));
    drop(content.second.take());
    harness.pass(&mut content);
    assert_eq!(panes.iter().map(|pane| has_picture(*pane)).collect::<Vec<_>>(), [Some(true), Some(true), Some(false)]);
    assert!(harness.errors().is_empty(), "errors on the new device: {:?}", harness.errors());

    // The same worlds on a third device, never lost.
    let Some(third) = crate::app::tests::shots::wgpu_render_state() else { panic!("no third device") };
    let mut control = Harness::new(third);
    content.object.views = ViewHost::default();
    content.level.views = ViewHost::default();
    content.second = Some(ViewHost::default());
    control.settle(&mut content);
    // New views measure their way to the level's exposure from the start, as
    // the views before the loss did over every pass the first device took to
    // settle; the screen before the loss held still, so the control's is
    // taken once it holds still too.
    let mut never_lost = control.screen();
    let started = Instant::now();
    loop {
        for _ in 0..20 {
            control.pass(&mut content);
        }
        let next = control.screen();
        let moved = differing(&never_lost, &next, 0);
        never_lost = next;
        if moved == 0 {
            break;
        }
        assert!(started.elapsed() < SETTLE, "the control's screen never held still");
    }
    assert!(control.errors().is_empty(), "errors on the control's device: {:?}", control.errors());

    let (recovered, deterministic) = (differing(&before, &after, NEAR), differing(&before, &never_lost, NEAR));
    println!("{name}: {recovered} px differ after the recovery, {deterministic} px on a device never lost");
    if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
        for (label, pixels) in [("before", &before), ("after", &after), ("never_lost", &never_lost)] {
            let path = std::path::PathBuf::from(&dir).join(format!("device_lost_{label}.png"));
            image::RgbaImage::from_raw(SCREEN[0], SCREEN[1], pixels.clone()).expect("a whole screen").save(&path).expect("the PNG saves");
        }
    }
    assert_eq!(deterministic, 0, "control: a device never lost draws the same screen, or the comparison cannot tell");
    assert_eq!(recovered, 0, "the screen after the recovery is the screen before it");
}
