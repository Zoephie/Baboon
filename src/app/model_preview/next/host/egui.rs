//! The egui callback (route A). Owned by B-4.
//!
//! The view itself (its targets, pipelines, prepare and blit) is blam-render's
//! (`blam_render::render::views::render_view`): here it is hosted in egui. A
//! [`ViewCallback`] (a view's frame: which view, its size, its uniforms, a
//! level to draw) goes into egui's paint list as [`paint_callback`], whose
//! `prepare` runs [`ViewportResources::prepare`] on egui's encoder and whose
//! `paint` blits the view's LDR into egui's pass. `ViewportResources` lives in
//! egui-wgpu's `CallbackResources`.
//!
//! An object view (SW-1, `object_view`) draws through the same targets with
//! its own callback, `ObjectCallback`.

use eframe::egui_wgpu;
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;

use blam_render::render::views::render_view::{ViewCallback, ViewportResources};

/// A view's frame in egui's paint list.
struct ViewPaint {
    call: ViewCallback,
    covered: bool,
}

impl CallbackTrait for ViewPaint {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(resources) = callback_resources.get_mut::<ViewportResources>() {
            resources.prepare(&self.call, egui_encoder);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &CallbackResources,
    ) {
        if !self.covered && let Some(resources) = callback_resources.get::<ViewportResources>() {
            resources.paint(self.call.view, render_pass);
        }
    }
}

/// The callback for egui's painter: `view` drawn into `rect`.
pub(super) fn paint_callback(rect: eframe::egui::Rect, call: ViewCallback, covered: bool) -> eframe::egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, ViewPaint { call, covered })
}

/// A view kept for another frame without being drawn.
struct KeepView {
    view: u64,
    frame_nr: u64,
}

impl CallbackTrait for KeepView {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen_descriptor: &ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(resources) = callback_resources.get_mut::<ViewportResources>() {
            resources.keep_view(self.view, self.frame_nr);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, _render_pass: &mut wgpu::RenderPass<'static>, _callback_resources: &CallbackResources) {}
}

/// The callback that keeps `view` and its picture while something covers it.
pub(super) fn keep_callback(rect: eframe::egui::Rect, view: u64, frame_nr: u64) -> eframe::egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, KeepView { view, frame_nr })
}

/// The live level clock through the panel as the app runs it (F11-CLOCK; the
/// user's case: riverworld held still with Animate ticked). `draw_panel` runs
/// pass after pass under egui and egui-wgpu, each pass at a later egui time,
/// with riverworld loaded into the tab's state and the camera over its
/// water; each pass is painted as eframe paints (the callbacks' `prepare`,
/// then egui's pass). With Animate off (the control, which must hold) two
/// passes half a second apart draw the same moment and the same picture;
/// with Animate on the panel's clock reaches the executor (the view time the
/// level frame drew at follows the egui time) and the view's picture changes
/// between two moments 2.5 s apart.
#[cfg(all(test, any(target_os = "macos", windows)))]
mod panel_clock {
    use std::sync::{Arc, PoisonError};
    use std::time::{Duration, Instant};

    use eframe::egui;
    use eframe::egui_wgpu;

    use blam_render::render::views::render_view::ViewportResources;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_textures::GpuTexture;
    use crate::app::model_preview::next::host::panel::LevelView;
    use crate::app::model_preview::next::host::panel::LevelViewInner;
    use crate::app::model_preview::next::host::panel::PanelTag;
    use crate::app::model_preview::next::host::panel::draw_panel;
    use crate::app::model_preview::next::host::state::install_on;
    use crate::app::model_preview::next::host::state::with_tab_state;
    use blam_sim::structures::cluster_partitions::engine_point;
    use blam_render::main::main_game::LevelRequest;
    use blam_render::main::main_game::LoadedLevel;
    use blam_render::main::main_game::load_level;
    use blam_render::render::render_instance::DrawableTags;
    use crate::core::game::GameId;

    /// egui's surface here, as the app's on Metal is a gamma-space target.
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const SCREEN: [u32; 2] = [800, 520];
    /// The longest the level may take to land its pipelines.
    const SETTLE: Duration = Duration::from_secs(240);
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";
    /// The tab's key: the panel keeps its state in egui memory by it.
    const KEY: &str = "panel-clock-riverworld";

    struct Harness {
        ctx: egui::Context,
        gpu: &'static Gpu,
        renderer: egui_wgpu::Renderer,
        screen: GpuTexture,
        /// egui's time at the last pass, seconds.
        time: f64,
    }

    impl Harness {
        fn new(gpu: &'static Gpu) -> Self {
            let ctx = egui::Context::default();
            let resources = install_on(&ctx, gpu.clone(), FORMAT);
            assert!(resources.failure().is_none(), "the host's pipelines: {:?}", resources.failure());
            let mut renderer = egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
            renderer.callback_resources.insert(resources);
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("panel clock screen"),
                size: wgpu::Extent3d { width: SCREEN[0], height: SCREEN[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let screen = GpuTexture { texture, view, format: FORMAT, size: [SCREEN[0], SCREEN[1], 1], mips: 1 };
            Self { ctx, gpu, renderer, screen, time: 0.0 }
        }

        /// One pass of the panel `step` seconds of egui time after the last,
        /// painted as eframe paints.
        fn pass(&mut self, tag: &PanelTag<'_>, step: f64) {
            self.pass_with(step, |ui| draw_panel(ui, tag, None, None));
        }

        /// One pass drawing `draw` in the central panel, `step` seconds of
        /// egui time after the last, painted as eframe paints.
        fn pass_with(&mut self, step: f64, mut draw: impl FnMut(&mut egui::Ui)) {
            self.time += step;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(SCREEN[0] as f32, SCREEN[1] as f32))),
                time: Some(self.time),
                focused: true,
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| draw(ui));
            });
            let gpu = self.gpu;
            for (id, deltas) in output.textures_delta.set.drain() {
                for delta in deltas {
                    self.renderer.update_texture(&gpu.device, &gpu.queue, id, &delta);
                }
            }
            let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SCREEN, pixels_per_point: output.pixels_per_point };
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("panel clock") });
            let mut buffers = self.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("panel clock egui"),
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
                self.renderer.render(&mut pass, &jobs, &screen);
            }
            buffers.push(encoder.finish());
            gpu.queue.submit(buffers);
            gpu.wait_idle();
            for id in output.textures_delta.free.drain() {
                self.renderer.free_texture(&id);
            }
        }

        fn resources(&self) -> &ViewportResources {
            self.renderer.callback_resources.get::<ViewportResources>().expect("the host's resources")
        }

        fn resources_mut(&mut self) -> &mut ViewportResources {
            self.renderer.callback_resources.get_mut::<ViewportResources>().expect("the host's resources")
        }

        /// Run `f` on the tab's level state, as the panel keeps it.
        fn inner<R>(&self, f: impl FnOnce(&mut LevelViewInner) -> R) -> R {
            let view = with_tab_state::<LevelView, _>(&self.ctx, KEY, |view| view.clone());
            let mut inner = view.0.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut inner)
        }

        /// Passes a sixtieth of a second apart until the level frame drew
        /// everything with no pipeline pending.
        fn settle(&mut self, tag: &PanelTag<'_>) {
            let started = Instant::now();
            loop {
                self.pass(tag, 1.0 / 60.0);
                assert!(self.resources().level_failure().is_none(), "the level failed: {:?}", self.resources().level_failure());
                if self.resources().level_settled() {
                    return;
                }
                assert!(started.elapsed() < SETTLE, "the level never settled: {:?}", self.resources().last_stats());
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The level view's LDR target and the view time it was drawn at.
        fn view(&self) -> (Vec<u8>, f32) {
            let ids = self.resources().view_ids();
            assert_eq!(ids.len(), 1, "one level view");
            let targets = self.resources().targets(ids[0]).expect("the view's targets");
            let time = self.resources().last_level_time().expect("a level frame drew");
            (read_back_rgba8(self.gpu, &targets.ldr), time)
        }
    }

    fn differing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(x, y)| x != y).count()
    }

    #[test]
    fn the_panels_clock_moves_the_level_and_animate_off_holds_it() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("the_panels_clock_moves_the_level_and_animate_off_holds_it") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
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
        let tag = PanelTag {
            key: KEY,
            display_path: "levels/multi/riverworld/riverworld.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        // Cameras over the first water instances, as the level clock's own
        // test places them: their bounds' centre, 6 units back along −x and
        // 1.5 up, looking a little down.
        let scene = &loaded.scene.scene;
        let water: Vec<usize> = (0..scene.instances.len()).filter(|&i| scene.instances[i].tags.intersects(DrawableTags::WATER)).collect();
        println!("riverworld: {} water instances of {}", water.len(), scene.instances.len());
        assert!(!water.is_empty(), "riverworld has water");
        let cameras: Vec<FlyingCamera> = water
            .iter()
            .take(3)
            .map(|&i| {
                let instance = &scene.instances[i];
                let at = scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform).center();
                FlyingCamera { position: engine_point([at[0] - 6.0, at[1], at[2] + 1.5]), yaw: 0.0, pitch: -0.24, fov_y: 1.2, speed: 1.0 }
            })
            .collect();

        let mut harness = Harness::new(gpu);
        // The tab with the level loaded, as the panel holds it once its load
        // job has finished.
        harness.inner(|inner| {
            inner.started = true;
            inner.loaded = Some(Arc::clone(&loaded));
        });
        let mut best = 0;
        for camera in &cameras {
            // Animate off: the clock holds while the pipelines land.
            harness.inner(|inner| {
                inner.paused = true;
                inner.camera = Some((loaded.id, *camera));
            });
            harness.settle(&tag);
            // Halo 3's auto exposure keeps metering with Animate off, as the
            // game's does (the clock holds, the meter does not). After a
            // camera move it closes on the new view's target by
            // 0.05·distance² a surface, the game's own creep, for minutes.
            // Steps of under 1e-4 stops still move a handful of pixels by
            // more than a level (6–11 at the third camera, against 0 at the
            // first two, whose exposure is fixed) [inferred: roundings in
            // the 8-bit accumulation target, carried out by the tone curve
            // and bloom]. What this test
            // holds is the clock: once the meter is near its target, the
            // exposure is held where it is, as the game's own auto-exposure
            // lock holds it, for the two held pictures.
            let stops = || loaded.scene.halo3.as_ref().map_or(0.0, |h| h.state.view().camera_fx.stops());
            let (mut metered, mut still) = (0, 0);
            while still < 3 {
                let before = stops();
                harness.pass(&tag, 0.0);
                metered += 1;
                still = if (stops() - before).abs() < 1e-3 { still + 1 } else { 0 };
                assert!(metered < 2000, "the exposure meter is still adapting after {metered} passes ({} stops)", stops());
            }
            // Control: two held pictures with the meter running.
            harness.pass(&tag, 0.5);
            let (running_a, _) = harness.view();
            let running_stops_a = stops();
            harness.pass(&tag, 0.5);
            let (running_b, _) = harness.view();
            let running_stops_b = stops();
            let running = differing(&running_a, &running_b);
            let lock = |held: bool| {
                if let Some(halo3) = loaded.scene.halo3.as_ref() {
                    let mut fx = halo3.state.view().camera_fx;
                    if held && fx.exposure.auto {
                        fx.exposure.stops = fx.stops();
                        fx.exposure.auto = false;
                        halo3.state.set_camera_fx(fx);
                        return true;
                    }
                    if !held && !fx.exposure.auto {
                        fx.exposure.auto = true;
                        halo3.state.set_camera_fx(fx);
                    }
                }
                false
            };
            let locked = lock(true);
            harness.pass(&tag, 0.5);
            let (held_a, held_at_a) = harness.view();
            let stops_a = stops();
            harness.pass(&tag, 0.5);
            let (held_b, held_at_b) = harness.view();
            let stops_b = stops();
            if locked {
                lock(false);
            }
            println!(
                "  exposure near its target after {metered} passes; meter running: {running_stops_a} then {running_stops_b} stops, {running} px differ; held at {stops_a} and {stops_b} stops (locked {locked})"
            );
            assert_eq!(stops_a.to_bits(), stops_b.to_bits(), "the held pictures share one exposure");
            let held = differing(&held_a, &held_b);
            // Animate on: the clock runs by egui's time, at most a quarter
            // of a second a pass.
            harness.inner(|inner| inner.paused = false);
            harness.pass(&tag, 0.25);
            if !harness.resources().level_settled() {
                harness.settle(&tag);
            }
            let (early, early_at) = harness.view();
            for _ in 0..10 {
                harness.pass(&tag, 0.25);
            }
            if !harness.resources().level_settled() {
                harness.settle(&tag);
            }
            let (late, late_at) = harness.view();
            let clock = harness.inner(|inner| inner.clock.time);
            let moved = differing(&early, &late);
            println!(
                "  camera {:?}: Animate off {held_at_a} s and {held_at_b} s, {held} px differ; Animate on {early_at} s to {late_at} s (clock {clock} s), {moved} px differ",
                camera.position
            );
            assert_eq!(held_at_a, held_at_b, "Animate off: the clock holds");
            assert!(held <= 4, "Animate off: one moment drawn twice must agree ({held} px; the level gates allow 4; exposure {stops_a} then {stops_b} stops)");
            // The control is reported, not asserted: the meter may land on
            // the same value twice (no surface back between the passes).
            if running_stops_a != running_stops_b {
                println!("  control: the running meter moved {} stops and {running} px", running_stops_b - running_stops_a);
            }
            assert!(late_at - early_at >= 2.4, "Animate on: the panel's clock must reach the level frame ({early_at} s to {late_at} s)");
            assert_eq!(late_at, clock, "the level frame draws at the panel's clock");
            best = best.max(moved);
        }
        assert!(best >= 100, "riverworld's picture does not move with the panel's clock (best {best} px)");
    }
    /// Round 16b (the owner's report, riverworld): an edit the scene cannot
    /// patch reloads the level, and on release the loading card flashed
    /// before the edit showed. The reloaded level (another load of the same
    /// scenario, a new level as the panel's poll takes it) is drawn in the
    /// same view: until its gate opens the view keeps the last picture it
    /// showed, so every pass's screen is the settled one's. Control: the
    /// first load of a fresh view has nothing to hold and shows the card.
    #[test]
    fn a_reloaded_level_keeps_the_last_picture_till_it_is_whole() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("a_reloaded_level_keeps_the_last_picture_till_it_is_whole") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = || LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
        let tag = PanelTag {
            key: KEY,
            display_path: "levels/multi/riverworld/riverworld.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        let first: Arc<LoadedLevel> = load_level(request()).expect("riverworld loads");
        let camera = first.start_camera();
        let show = |harness: &Harness, loaded: &Arc<LoadedLevel>| {
            harness.inner(|inner| {
                inner.started = true;
                inner.paused = true;
                inner.loaded = Some(Arc::clone(loaded));
                inner.camera = Some((loaded.id, camera));
            });
        };
        let screen = |harness: &Harness| read_back_rgba8(harness.gpu, &harness.screen);
        let shown = |harness: &Harness| harness.inner(|inner| inner.gate_report().is_some_and(|r| r.shown));

        let mut harness = Harness::new(gpu);
        show(&harness, &first);
        // Control: a fresh view's first pass shows the card, not a picture.
        harness.pass(&tag, 0.0);
        let card = screen(&harness);
        assert!(!shown(&harness), "the first pass of a fresh view is not whole");
        harness.settle(&tag);
        let opened = Instant::now();
        while !shown(&harness) {
            harness.pass(&tag, 0.0);
            assert!(opened.elapsed() < SETTLE, "the first level never opened its gate");
        }
        // The live meter continues adapting with Animate off. Freeze it
        // at the shown value for the held-picture control: otherwise a
        // moving baseline can hide a genuine change across the reload.
        let state = &first.scene.halo3.as_ref().expect("Riverworld's view").state;
        let mut fx = state.view().camera_fx;
        fx.exposure.stops = fx.stops();
        fx.exposure.auto = false;
        state.set_camera_fx(fx);
        harness.pass(&tag, 0.0);
        let settled = screen(&harness);
        harness.pass(&tag, 0.0);
        let again = differing(&settled, &screen(&harness));
        let pixels = settled.len() / 4;
        let card_px = differing(&card, &settled);
        println!("riverworld: the card differs from the settled picture in {card_px} of {pixels} px; two settled passes in {again}");
        assert_eq!(again, 0, "the held-picture control is still");
        assert!(card_px > pixels / 4, "control: the card is told from the picture ({card_px} of {pixels} px)");

        // The reload, as the panel's poll takes it. The caches go with
        // it, so its first passes are not whole (its pipelines and textures
        // build again), as a reload's are when its draws are new: with
        // everything cached, the reloaded level opens its gate on its first
        // pass and nothing is held.
        let reloaded: Arc<LoadedLevel> = load_level(request()).expect("riverworld loads again");
        harness.resources_mut().drop_level_caches();
        assert_ne!(reloaded.id, first.id);
        show(&harness, &reloaded);
        let started = Instant::now();
        let mut waited = 0;
        loop {
            harness.pass(&tag, 0.0);
            let now = differing(&settled, &screen(&harness));
            if shown(&harness) {
                break;
            }
            waited += 1;
            assert!(now <= again.max(pixels / 100), "pass {waited} of the reload: {now} of {pixels} px differ from the held picture (the card differs in {card_px})");
            assert!(started.elapsed() < SETTLE, "the reloaded level never opened its gate");
        }
        println!("riverworld: the reloaded level waited {waited} passes behind the held picture");
        assert!(waited > 0, "the reload's gate opened at once: nothing was held, the case is not tested");
    }

    /// Closing a tab frees all it held. Two guardian tabs, each its own
    /// load, drawn side by side; closing the first (by the app's path, the
    /// tab gone from the open set) lets its level go (its `Arc`'s count is
    /// zero), drops its view and its own meshes, while the second tab, the
    /// control, keeps its level, view and every shared texture, stage and
    /// pipeline, and draws again making nothing new. Closing the second too
    /// leaves the caches as a fresh renderer's.
    #[test]
    fn closing_a_tab_frees_its_level_and_its_caches_and_keeps_the_other_tabs() {
        use blam_render::cache::cache_budget::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::host::state::{free_closed_tabs, holds_tab, tab_owner};
        const A: &str = "free-tab-guardian-a";
        const B: &str = "free-tab-guardian-b";
        const GUARDIAN: &str = "levels\\multi\\guardian\\guardian";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let name = "closing_a_tab_frees_its_level_and_its_caches_and_keeps_the_other_tabs";
        let Some(gpu) = blam_render::harness::device::gpu_for(name) else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let load = || {
            load_level(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game: GameId::Halo3,
                definitions_root: definitions.clone(),
                scenario: GUARDIAN.to_owned(),
                document: None,
                selection: None,
            })
            .expect("guardian loads")
        };
        let document = blam_tags::TagFile::read(&file).expect("the scenario reads");
        let tag = |key| PanelTag {
            key,
            display_path: "levels/multi/guardian/guardian.scenario",
            group_tag: u32::from_be_bytes(*b"scnr"),
            group_name: Some("scenario"),
            game: Some(GameId::Halo3),
            tag: &document,
            tags_root: Some(tags.as_path()),
            kit_root: None,
            definitions_root: Some(definitions.as_path()),
        };
        let (tag_a, tag_b) = (tag(A), tag(B));
        let mut harness = Harness::new(gpu);
        let baseline = ResourceCaches::new(gpu, Budget::default()).sizes();
        // Each tab with its own load, as the panel holds it once its job
        // has finished; only the tabs hold the levels.
        let (level_a, level_b) = (load(), load());
        let (weak_a, weak_b) = (Arc::downgrade(&level_a), Arc::downgrade(&level_b));
        let (scene_a, scene_b) = (Arc::downgrade(&level_a.scene), Arc::downgrade(&level_b.scene));
        for (key, level) in [(A, level_a), (B, level_b)] {
            let view = with_tab_state::<LevelView, _>(&harness.ctx, key, |view| view.clone());
            let mut inner = view.0.lock().unwrap_or_else(PoisonError::into_inner);
            inner.started = true;
            inner.paused = true;
            inner.loaded = Some(level);
        }
        let (owner_a, owner_b) = (tab_owner(&harness.ctx, A), tab_owner(&harness.ctx, B));
        let both = |ui: &mut egui::Ui| {
            ui.columns(2, |columns| {
                draw_panel(&mut columns[0], &tag_a, None, None);
                draw_panel(&mut columns[1], &tag_b, None, None);
            });
        };
        let started = Instant::now();
        loop {
            harness.pass_with(1.0 / 60.0, both);
            assert!(harness.resources().level_failure().is_none(), "{:?}", harness.resources().level_failure());
            if harness.resources().level_settled() {
                break;
            }
            assert!(started.elapsed() < SETTLE, "the two views never settled");
            std::thread::sleep(Duration::from_millis(20));
        }
        // One more pass, every pipeline built: both views' frames whole.
        harness.pass_with(1.0 / 60.0, both);
        let drawn = harness.resources().cache_sizes().expect("the caches");
        println!("two tabs: {drawn:?}; views {} and {}", harness.resources().views_of(owner_a), harness.resources().views_of(owner_b));
        assert_eq!((harness.resources().views_of(owner_a), harness.resources().views_of(owner_b)), (1, 1));
        assert!(drawn.meshes > baseline.meshes && drawn.pipelines > baseline.pipelines && drawn.textures > baseline.textures);

        // Close A: the app's per-frame pass finds it no longer open.
        free_closed_tabs(&harness.ctx, |key| key == B);
        harness.resources_mut().release_queued();
        assert!(!holds_tab(&harness.ctx, A) && holds_tab(&harness.ctx, B));
        assert_eq!(weak_a.strong_count(), 0, "the closed tab's level is still held");
        assert_eq!(scene_a.strong_count(), 0, "the closed tab's scene is still held");
        assert!(weak_b.strong_count() > 0 && scene_b.strong_count() > 0, "the control: the open tab keeps its level");
        assert_eq!(harness.resources().views_of(owner_a), 0, "the closed tab's view is dropped");
        assert_eq!(harness.resources().views_of(owner_b), 1, "the control: the open tab keeps its view");
        let after_a = harness.resources().cache_sizes().expect("the caches");
        println!("A closed: {after_a:?}");
        assert!(after_a.meshes < drawn.meshes, "the closed tab's own meshes go");
        assert!(after_a.meshes > baseline.meshes, "the control: the open tab's meshes stay");
        // Same level, same camera: what both drew with (textures by tag,
        // stages by source, pipelines by key) stays for the open tab; only
        // what A's own load made (images keyed by their address) may go.
        for (kind, left, before, base) in [
            ("textures", after_a.textures, drawn.textures, baseline.textures),
            ("stages", after_a.stages, drawn.stages, baseline.stages),
            ("pipelines", after_a.pipelines, drawn.pipelines, baseline.pipelines),
        ] {
            assert!(left <= before && left > base, "{kind}: {left} left of {before} (baseline {base})");
        }
        // B draws on, making nothing again: all it uses was kept.
        // In its own column, as before: the same view, the same size.
        harness.pass_with(1.0 / 60.0, |ui| ui.columns(2, |columns| draw_panel(&mut columns[1], &tag_b, None, None)));
        assert!(harness.resources().level_settled(), "the open tab draws whole at once");
        assert_eq!(harness.resources().cache_sizes(), Some(after_a), "the open tab's resources were all kept");

        // Close B too: back to a fresh renderer's caches.
        free_closed_tabs(&harness.ctx, |_| false);
        harness.resources_mut().release_queued();
        assert_eq!(weak_b.strong_count(), 0, "the last tab's level is still held");
        assert_eq!(scene_b.strong_count(), 0, "the last tab's scene is still held");
        assert_eq!(harness.resources().view_count(), 0);
        assert_eq!(harness.resources().cache_sizes(), Some(baseline), "the caches return to their baseline");
        assert_eq!(harness.resources().pipelines_pending(), 0);
    }
}

/// A draw that panics in the object view, as the GL preview's
/// `model_gl_failure` caught one: in the paint callback (its frame) and on
/// the UI thread (its bake), reported, not drawn again, and egui's encoder
/// left fit to submit.
#[cfg(test)]
mod draw_panics {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use blam_render::render::views::render_view::ViewportResources;
    use blam_render::render::render::ModelGpuFrame;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer_errors::with_error_scope;
    use blam_render::render::views::render_object_view::FrameReport;
    use blam_render::render::views::render_object_view::ObjectDraw;
    use blam_render::render::views::render_object_view::ObjectFrame;
    use crate::app::model_preview::next::host::object_view::bake_draws;
    use blam_render::render::render_scene::Scene;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::FrameDesc;

    /// Where a test draw panics, if anywhere.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Panics {
        Never,
        /// In `frame_desc`, inside the paint callback's `prepare`.
        InFrame,
        /// In `bake`, on the UI thread.
        InBake,
    }

    /// A draw with no stages that panics where `panics` says; how many
    /// frames it described.
    struct Panicky {
        scene: Scene,
        panics: Panics,
        described: AtomicUsize,
        desc: FrameDesc,
    }

    impl Panicky {
        fn new(panics: Panics) -> Arc<Self> {
            Arc::new(Self { scene: Scene::default(), panics, described: AtomicUsize::new(0), desc: FrameDesc::default() })
        }
    }

    impl ObjectDraw for Panicky {
        fn name(&self) -> &'static str {
            "panicky"
        }
        fn scene(&self) -> &Scene {
            &self.scene
        }
        fn visible(&self) -> VisibleSet {
            VisibleSet::default()
        }
        fn register(&self, _cache: &mut ShaderCache) {}
        fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {
            assert!(self.panics != Panics::InBake, "a test draw's bake panicked");
        }
        fn frame_desc(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            self.described.fetch_add(1, Ordering::Relaxed);
            assert!(self.panics != Panics::InFrame, "a test draw's frame panicked");
            self.desc.clone()
        }
        fn notes(&self) -> &[String] {
            &[]
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    fn test_frame() -> Arc<ModelGpuFrame> {
        use crate::app::model_preview::data::model_preview_data;
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::state::ModelPreviewState;
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel::default(), Vec::new());
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(32.0, 32.0));
        Arc::new(build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]))
    }

    #[test]
    fn a_late_object_overlay_preserves_the_previous_complete_model() {
        use blam_render::rasterizer::rasterizer_shader_definitions::{ShaderStage, StageSource};
        use blam_render::render::render_stages::{ClearValues, StageDesc, StageKind, TargetRef, TargetSet};
        let Some(gpu) = blam_render::harness::device::gpu_for("object overlay while compiling") else { return };
        let size = [32, 32];
        let mut resources = ViewportResources::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
        let draw = |kind, color, shaders| {
            let mut draw = Panicky::new(Panics::Never);
            Arc::get_mut(&mut draw).unwrap().desc = FrameDesc {
                stages: vec![StageDesc {
                    kind,
                    targets: TargetSet { color: vec![TargetRef::Ldr], ..Default::default() },
                    clear: Some(ClearValues { color: Some(color), ..Default::default() }),
                    ..Default::default()
                }],
                shaders,
                ..Default::default()
            };
            draw as Arc<dyn ObjectDraw>
        };
        let mut object = ObjectFrame {
            draws: Arc::from([draw(StageKind::Clear, [1.0, 0.0, 0.0, 1.0], vec![])]),
            draws_id: 1,
            frame: test_frame(),
            view: View { size, ..Default::default() },
            report: Arc::default(), snapshot: None,
        };
        let mut paint = |object: &ObjectFrame, n| {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            resources.prepare_object(object, 1, size, n, None, &mut encoder);
            gpu.queue.submit([encoder.finish()]);
            let report = object.report.lock().unwrap();
            assert!(report.shown && report.failure.is_none(), "{report:?}");
            let stats = report.stats.as_ref().unwrap();
            assert!(stats.errors.is_empty(), "{stats:?}");
            let pixels = blam_render::rasterizer::read_back_rgba8(gpu, &resources.targets(1).unwrap().ldr);
            (stats.picture_held, pixels[..4].to_vec())
        };
        let red = vec![255, 0, 0, 255];
        assert_eq!(paint(&object, 1), (false, red.clone()));
        let shader = ShaderStage {
            label: "test overlay", entry: "fs".into(),
            source: StageSource::Wgsl("@fragment fn fs() -> @location(0) vec4f { return vec4f(0.0, 0.0, 1.0, 1.0); }".into()),
        };
        // The green base is submitted before the blue overlay requests a
        // fresh pipeline. Green alone must never reach the object viewport.
        let green = [0.0, 1.0, 0.0, 1.0];
        object.draws_id = 2;
        object.draws = Arc::from([
            draw(StageKind::Clear, green, vec![]),
            draw(StageKind::FullScreen(shader.id()), green, vec![shader]),
        ]);
        assert_eq!(paint(&object, 2), (true, red.clone()));
        for n in 3..1000 {
            let (held, colour) = paint(&object, n);
            if !held {
                assert_eq!(colour, [0, 0, 255, 255]);
                return;
            }
            assert_eq!(colour, red);
            // The overlay's pipeline compiles on another thread.
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("overlay pipeline never became ready");
    }

    /// GPU: a draw whose frame panics in the paint callback reports
    /// "drawing this panicked" with the panic's words, is described once
    /// over two frames (not drawn again), and egui's encoder after it
    /// submits with no validation error. The control: the same draw not
    /// panicking reports no failure and is described each frame.
    #[test]
    fn a_draw_that_panics_is_reported_and_not_drawn_again() {
        let Some(gpu) = blam_render::harness::device::gpu_for("a_draw_that_panics_is_reported_and_not_drawn_again") else { return };
        let size = [32u32, 32];
        let frame = test_frame();
        for (view, panics) in [(1u64, Panics::InFrame), (2, Panics::Never)] {
            let mut resources = ViewportResources::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
            let draw = Panicky::new(panics);
            let object = ObjectFrame {
                draws: Arc::from(vec![Arc::clone(&draw) as Arc<dyn ObjectDraw>]),
                draws_id: 0xd7a1_0000 + view,
                frame: Arc::clone(&frame),
                view: View { size, ..View::default() },
                report: Arc::new(Mutex::new(FrameReport::default())),
                snapshot: None,
            };
            for frame_nr in 1..=2 {
                let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("egui's, in the test") });
                resources.prepare_object(&object, view, size, frame_nr, None, &mut encoder);
                let submitted = with_error_scope(gpu, || gpu.queue.submit([encoder.finish()]));
                assert!(submitted.is_ok(), "egui's encoder submits after the draw ({panics:?}): {submitted:?}");
            }
            let failure = object.report.lock().unwrap_or_else(PoisonError::into_inner).failure.clone();
            let described = draw.described.load(Ordering::Relaxed);
            if panics == Panics::InFrame {
                assert!(
                    failure.as_deref().is_some_and(|failure| failure.starts_with("drawing this panicked") && failure.contains("a test draw's frame panicked")),
                    "the panic is reported: {failure:?}"
                );
                assert_eq!(described, 1, "a draw that panicked is not drawn again");
            } else {
                assert_eq!(failure, None, "the control reports nothing");
                assert_eq!(described, 2, "the control draws each frame");
            }
        }
    }

    /// A bake that panics on the UI thread is caught and said with the
    /// panic's words; the control, a bake that does not, is `Ok`.
    #[test]
    fn a_bake_that_panics_is_caught() {
        let frame = test_frame();
        let draws = |panics| vec![Panicky::new(Panics::Never) as Arc<dyn ObjectDraw>, Panicky::new(panics)];
        let failed = bake_draws(&draws(Panics::InBake), &frame, [32, 32]);
        assert!(
            failed.as_ref().is_err_and(|failure| failure.starts_with("drawing this panicked") && failure.contains("a test draw's bake panicked")),
            "{failed:?}"
        );
        assert_eq!(bake_draws(&draws(Panics::Never), &frame, [32, 32]), Ok(()), "the control");
    }
}
