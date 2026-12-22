//! The object view's gate (SW-1): the GL preview's viewport under wgpu, run
//! through egui and egui-wgpu as the app runs it, on a kit object of each
//! game.
//!
//! For each game a biped of its object gate (`next/games/*/object_frame.rs`)
//! is loaded as the panel loads it (`harness::shot::shot_frame`: the
//! resolved materials, Game Shaders on, the gate's camera), the host is
//! installed on the test device with an `egui_wgpu::Renderer` holding its
//! resources, and `draw_model_viewport` is run pass after pass (each pass
//! tessellated, its callbacks prepared and egui's pass rendered into an
//! offscreen screen) until the view's draws are built and every pipeline has
//! landed. It passes when the view drew (draws and drawn pixels in its LDR
//! target), nothing failed (no build error, no failed pipeline, no executor
//! error, no validation error), and the screen shows the view's picture where
//! the viewport lies. The control, which must draw nothing: an empty tag of
//! the same game through the same panel.
//!
//! The per-frame cost of animation and pose mode is printed beside it: the
//! pose is skinned on the GPU from the node matrices the CPU makes, so a
//! moving pose costs `build_frame` (which runs the animation or the pose into
//! `frame.bones`) and every draw's bake, and uploads nothing.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui_wgpu;

use blam_render::render::views::render_view::ViewportResources;
use blam_render::render::views::render_object_view_draws::build_object_draws;
use super::object_view::{ObjectViewReport, PreviewSource, last_view, model_view_notes, report, set_preview_source};
use super::state::install_on;
use crate::app::model_preview::data::{ModelPreviewData, model_preview_data};
use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::frame::build_frame;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{Shot, ShotOptions, shot_frame};
use crate::app::model_preview::panel::say_preview_source;
use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
use blam_render::rasterizer::Gpu;
use blam_render::rasterizer::GpuTexture;
use blam_render::harness::device;
use crate::app::model_preview::state::{ModelPreviewState, ModelRenderMode};
use crate::app::model_preview::viewport::draw_model_viewport;
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// egui's surface here, as the app's on Metal is a gamma-space target.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The screen, in pixels at one pixel per point.
const SCREEN: [u32; 2] = [640, 480];
/// The longest a view may take to build its draws and land its pipelines.
const SETTLE: Duration = Duration::from_secs(240);

/// A biped of each game's object gate (ODST's from SW-H3's ODST gate).
const OBJECTS: [(GameId, &str); 6] = [
    (GameId::HaloCe, "characters\\cyborg\\cyborg"),
    (GameId::Halo2, "objects\\characters\\masterchief\\masterchief"),
    (GameId::Halo3, "objects\\characters\\masterchief\\masterchief"),
    (GameId::Halo3Odst, "objects\\characters\\odst\\odst"),
    (GameId::HaloReach, "objects\\characters\\spartans\\spartans"),
    (GameId::Halo4, "objects\\characters\\storm_masterchief\\storm_masterchief"),
];

fn viewport_size() -> egui::Vec2 {
    egui::Vec2::new(560.0, 420.0)
}

/// egui on the host, painting into an offscreen screen.
struct PanelHarness {
    ctx: egui::Context,
    gpu: &'static Gpu,
    renderer: egui_wgpu::Renderer,
    screen: GpuTexture,
    time: f64,
    /// Where the viewport lay in the last pass, in points (= pixels).
    viewport: egui::Rect,
    /// The texts the last pass painted inside the viewport.
    texts: Vec<String>,
    /// The textured meshes (images: the loading rings) the last pass
    /// painted inside the viewport.
    images: usize,
}

impl PanelHarness {
    fn new(gpu: &'static Gpu) -> Self {
        let ctx = egui::Context::default();
        let resources = install_on(&ctx, gpu.clone(), FORMAT);
        assert!(resources.failure().is_none(), "the host's pipelines: {:?}", resources.failure());
        assert!(crate::app::model_preview::next::host::active(&ctx), "installed, the host is active");
        let mut renderer = egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
        renderer.callback_resources.insert(resources);
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("object view gate screen"),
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
        Self { ctx, gpu, renderer, screen, time: 0.0, viewport: egui::Rect::NOTHING, texts: Vec::new(), images: 0 }
    }

    /// One pass of the panel's viewport over `data`, painted as eframe
    /// paints: the textures, the callbacks' `prepare` (in `update_buffers`),
    /// then egui's pass, whose callback blits the view.
    fn pass(&mut self, data: &ModelPreviewData, state: &mut ModelPreviewState) {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(SCREEN[0] as f32, SCREEN[1] as f32))),
            time: Some(self.time),
            focused: true,
            ..Default::default()
        };
        let viewport = &mut self.viewport;
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                *viewport = egui::Rect::from_min_size(ui.cursor().min, viewport_size());
                draw_model_viewport(ui, data, state, viewport_size());
            });
        });
        let inside = self.viewport.expand(1.0);
        self.texts = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if inside.contains_rect(clipped.shape.visual_bounding_rect()) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        self.images = output
            .shapes
            .iter()
            .filter(|clipped| matches!(&clipped.shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && inside.intersects(mesh.calc_bounds())))
            .count();
        let gpu = self.gpu;
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                self.renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SCREEN, pixels_per_point: output.pixels_per_point };
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("object view gate") });
        let mut buffers = self.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("object view gate egui"),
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
        for id in &output.textures_delta.free {
            self.renderer.free_texture(id);
        }
        output.textures_delta.clear();
    }

    fn resources(&self) -> &ViewportResources {
        self.renderer.callback_resources.get::<ViewportResources>().expect("the host's resources")
    }

    /// The view's report after the last pass.
    fn report(&self) -> Option<ObjectViewReport> {
        report(&self.ctx, last_view(&self.ctx)?)
    }

    /// Passes until the view's draws are built and drew with nothing
    /// waiting and no pipeline pending, or a build failed with nothing to
    /// draw; the report.
    fn settle(&mut self, data: &ModelPreviewData, state: &mut ModelPreviewState) -> ObjectViewReport {
        let started = Instant::now();
        loop {
            self.pass(data, state);
            // The report a pass reads is the frame before's: one more pass
            // reads this pass's.
            let report = self.report().unwrap_or_default();
            let drew_settled = report.drawing && report.stats.is_some() && !report.settling() && self.resources().pipelines_idle();
            let failed = !report.drawing && !report.building && report.build_error.is_some();
            if drew_settled || failed {
                return report;
            }
            assert!(started.elapsed() < SETTLE, "the view never settled: {report:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The view's LDR target, read back.
    fn view_pixels(&self) -> Option<(Vec<u8>, [u32; 2])> {
        let view = last_view(&self.ctx)?.value();
        let targets = self.resources().targets(view)?;
        Some((read_back_rgba8(self.gpu, &targets.ldr), targets.size))
    }
}

/// How many pixels differ from the first (a corner: the cleared background
/// around a centred object) by more than two steps.
fn drawn_pixels(pixels: &[u8]) -> usize {
    let Some((first, rest)) = pixels.as_chunks::<4>().0.split_first() else { return 0 };
    rest.iter().filter(|pixel| pixel[..3].iter().zip(&first[..3]).any(|(a, b)| a.abs_diff(*b) > 2)).count()
}

/// The share of the view's pixels the screen shows unchanged where the
/// viewport lies (egui's pass blits the LDR target one to one).
fn screen_shows_view(screen: &[u8], view: &[u8], size: [u32; 2], at: egui::Pos2) -> f64 {
    let (x0, y0) = (at.x.round() as usize, at.y.round() as usize);
    let (width, height) = (size[0] as usize, size[1] as usize);
    let mut same = 0usize;
    let mut total = 0usize;
    for y in 0..height {
        for x in 0..width {
            let (sx, sy) = (x0 + x, y0 + y);
            if sx >= SCREEN[0] as usize || sy >= SCREEN[1] as usize {
                continue;
            }
            total += 1;
            // The view's target is in GL row order (row 0 the bottom of
            // the picture); the screen shows it upright, as the blit turns it.
            let (s, v) = ((sy * SCREEN[0] as usize + sx) * 4, ((height - 1 - y) * width + x) * 4);
            if screen[s..s + 3].iter().zip(&view[v..v + 3]).all(|(a, b)| a.abs_diff(*b) <= 2) {
                same += 1;
            }
        }
    }
    same as f64 / total.max(1) as f64
}

fn preview_source(source: &TagSource, game: GameId) -> PreviewSource {
    PreviewSource {
        tags_root: source.loose_root().expect("a loose kit").to_path_buf(),
        game: Some(game),
        definitions_root: source.definitions_root().expect("a loose kit").to_path_buf(),
    }
}

/// The tab's kit said as the app's panel says it
/// (`panel::say_preview_source`, from the roots the tag pane gives a loose
/// kit: its tags folder and definitions), over the state holding `data` as
/// the app's state holds the loaded preview.
fn say_as_the_panel(ctx: &egui::Context, state: &mut ModelPreviewState, data: &ModelPreviewData, source: &TagSource, game: GameId) {
    let kept = state.data.replace(Ok(data.clone()));
    say_preview_source(ctx, state, source.loose_root(), source.definitions_root(), Some(game));
    state.data = kept;
}

/// The games whose object frames read render methods from the kit, so a
/// view without the tab's kit draws them plainly.
fn reads_the_kit(game: GameId) -> bool {
    matches!(game, GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp)
}

/// The empty tag of the control: a preview of `game` with no part, its
/// (empty) materials resolved for Game Shaders.
fn empty_tag(game: GameId) -> ModelPreviewData {
    let mut data = model_preview_data("file:empty.model".to_owned(), "empty".to_owned(), LoadedRenderModel { game: Some(game), ..Default::default() }, Vec::new());
    data.set_textures(Vec::new(), true);
    data
}

/// The cost of a moving pose per frame for `data` as `state` shows it:
/// `build_frame` (the pose made on the CPU) and every draw's bake, each the
/// mean over 60 frames, with the pose held as identity matrices for every
/// node when the state plays none.
fn print_pose_cost(game: GameId, source: &TagSource, data: &ModelPreviewData, state: &ModelPreviewState) {
    const FRAMES: u32 = 60;
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, viewport_size());
    let size = [rect.width() as u32, rect.height() as u32];
    let frame = build_frame(data, state, rect, 0.0, [0.1, 0.1, 0.1], &[]);
    let Ok((draws, _)) = build_object_draws(&crate::app::model_preview::load::render_host::render_host(), Some(source), &frame, &[]) else {
        eprintln!("NOTE {game:?}: pose cost not measured: the draws did not build");
        return;
    };
    let started = Instant::now();
    let mut frames = Vec::with_capacity(FRAMES as usize);
    for at in 0..FRAMES {
        let mut frame = build_frame(data, state, rect, at as f32 / 60.0, [0.1, 0.1, 0.1], &[]);
        if frame.bones.is_none() {
            let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
            frame.bones = Some(Arc::new(data.model.nodes.iter().flat_map(|_| identity).collect()));
        }
        frames.push(frame);
    }
    let built = started.elapsed() / FRAMES;
    let started = Instant::now();
    for frame in &frames {
        for draw in &draws {
            draw.bake(frame, size);
        }
    }
    let baked = started.elapsed() / FRAMES;
    eprintln!(
        "NOTE {game:?}: a moving pose costs {:.3} ms a frame: build_frame {:.3} ms, bake {:.3} ms over {} draws, {} nodes, nothing uploaded",
        (built + baked).as_secs_f64() * 1e3,
        built.as_secs_f64() * 1e3,
        baked.as_secs_f64() * 1e3,
        draws.len(),
        data.model.nodes.len()
    );
}

#[test]
fn each_game_draws_its_object_in_the_panel_under_wgpu() {
    let Some(gpu) = device::gpu_for("each_game_draws_its_object_in_the_panel_under_wgpu") else {
        return;
    };
    let mut failures = Vec::new();
    let mut drawn_games = 0;
    for (game, model) in OBJECTS {
        let Some(source) = kit_source(game) else {
            eprintln!("each_game_draws_its_object_in_the_panel_under_wgpu: {game:?} kit skipped");
            continue;
        };
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let loaded = shot_frame(&source, &shot, &ShotOptions::new(game));
        let (data, mut state) = (loaded.data, loaded.state);
        state.game_shaders = true;
        state.render_mode = ModelRenderMode::Textured;
        state.show_grid = std::env::var("BABOON_PANEL_GRID").is_ok_and(|v| v == "1");
        let mut harness = PanelHarness::new(gpu);
        // The tab's own key, as the tag pane's entry for the biped spells it:
        // not the data's `source_key` (its render model's) for an object.
        let tab_key = crate::core::tag_key::file_entry_key(&source.loose_root().expect("a loose kit").join(format!("{}.biped", model.replace('\\', "/"))));
        eprintln!("NOTE {game:?} {model}: tab key {tab_key}, data source key {}", data.source_key);
        say_as_the_panel(&harness.ctx, &mut state, &data, &source, game);
        let report = harness.settle(&data, &mut state);
        for note in &report.notes {
            eprintln!("NOTE {game:?} {model}: {note}");
        }
        let stats = report.stats.clone().unwrap_or_default();
        eprintln!(
            "NOTE {game:?} {model}: {} draws, {} triangles, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
            stats.draws, stats.triangles, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
        );
        if let Some(error) = &report.build_error {
            failures.push(format!("{game:?}: the draws did not build: {error}"));
            continue;
        }
        if let Some(failure) = report.failure_text() {
            failures.push(format!("{game:?}: {failure}"));
        }
        if report.notes.iter().any(|note| note.contains("drawn plainly")) {
            failures.push(format!("{game:?}: the game frame was not used"));
        }
        if model_view_notes(&harness.ctx, data.geometry_id).is_some_and(|notes| notes.iter().any(|note| note.contains("drawn plainly"))) {
            failures.push(format!("{game:?}: the footer's notes say drawn plainly"));
        }
        let Some((pixels, size)) = harness.view_pixels() else {
            failures.push(format!("{game:?}: the view has no targets"));
            continue;
        };
        let drawn = drawn_pixels(&pixels);
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            // The view upright (its target is in GL row order), for looking by eye.
            let row = size[0] as usize * 4;
            let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
            let path = std::path::PathBuf::from(dir).join(format!("panel_{game:?}.png"));
            image::RgbaImage::from_raw(size[0], size[1], upright).expect("a whole view").save(&path).expect("the PNG saves");
        }
        // The screen as the app shows it, and how much of the view it shows.
        let screen = read_back_rgba8(gpu, &harness.screen);
        let shown = screen_shows_view(&screen, &pixels, size, harness.viewport.min);
        eprintln!("NOTE {game:?} {model}: {drawn} pixels drawn of {}x{}; the screen shows {:.2}% of the view", size[0], size[1], 100.0 * shown);
        if stats.draws == 0 || drawn < 1000 {
            failures.push(format!("{game:?}: nothing drew ({} draws, {drawn} pixels)", stats.draws));
        }
        if shown < 0.99 {
            failures.push(format!("{game:?}: the screen shows only {:.2}% of the view", 100.0 * shown));
        }
        print_pose_cost(game, &source, &data, &state);
        // The control for the kit: the source said only under the tab's own
        // key (as the panel said it before), which the viewport does not
        // read. A game that reads the kit must draw plainly and say so where
        // the footer reads it; otherwise the gate cannot tell the kit reached
        // the view.
        if reads_the_kit(game) && tab_key != data.source_key {
            let mut harness = PanelHarness::new(gpu);
            set_preview_source(&harness.ctx, &tab_key, preview_source(&source, game));
            let unread = harness.settle(&data, &mut state);
            let footer = model_view_notes(&harness.ctx, data.geometry_id).unwrap_or_default();
            let plain = footer.iter().any(|note| note.contains("drawn plainly"));
            eprintln!("NOTE {game:?} control (kit under the tab's key): {} draws, footer says drawn plainly: {plain}", unread.stats.unwrap_or_default().draws);
            if !plain {
                failures.push(format!("{game:?}: the kit said under the tab's key still reached the view: the gate cannot tell"));
            }
        }
        // The control: an empty tag of the same game through the same panel,
        // on a host of its own (a view keeps its last picture while it draws
        // nothing new, which would be the biped's).
        let empty = empty_tag(game);
        let mut harness = PanelHarness::new(gpu);
        let mut empty_state = ModelPreviewState { game_shaders: true, render_mode: ModelRenderMode::Textured, show_grid: false, ..Default::default() };
        say_as_the_panel(&harness.ctx, &mut empty_state, &empty, &source, game);
        let control = harness.settle(&empty, &mut empty_state);
        let control_stats = control.stats.clone().unwrap_or_default();
        let control_drawn = harness.view_pixels().map_or(0, |(pixels, _)| drawn_pixels(&pixels));
        eprintln!("NOTE {game:?} control (empty tag): {} draws, {control_drawn} pixels drawn, build error {:?}", control_stats.draws, control.build_error);
        // The game's frame runs with no geometry in view too (what hangs on
        // an object draws without it), so its full-screen draws count.
        if control_drawn > 0 {
            failures.push(format!("{game:?}: the empty tag drew {control_drawn} pixels: the gate cannot tell"));
        }
        drawn_games += 1;
    }
    eprintln!("NOTE {drawn_games} games drawn in the panel under wgpu");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The object view's wait (POP-IN), as the level view's: until a frame of
/// the model leaves nothing out, the viewport is the loading card (the
/// object preview's rings, "Building the view…", the shader count once
/// one is asked for, nothing about textures); once shown, no card, and the
/// screen shows the view. A fresh host has built nothing, so the first
/// drawing frame waits. The control: the card goes once the picture is
/// shown (the same texts, read the same way, no longer hold the title).
#[test]
fn the_object_view_is_the_loading_card_until_its_picture_is_whole() {
    use super::present::BUILDING_NOTE;
    let Some(gpu) = device::gpu_for("the_object_view_is_the_loading_card_until_its_picture_is_whole") else {
        return;
    };
    let Some((game, model, source)) = OBJECTS.iter().find_map(|(game, model)| Some((*game, *model, kit_source(*game)?))) else {
        eprintln!("the_object_view_is_the_loading_card_until_its_picture_is_whole: no kit");
        return;
    };
    let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
    let loaded = shot_frame(&source, &shot, &ShotOptions::new(game));
    let (data, mut state) = (loaded.data, loaded.state);
    state.game_shaders = true;
    state.render_mode = ModelRenderMode::Textured;
    let mut harness = PanelHarness::new(gpu);
    egui_extras::install_image_loaders(&harness.ctx);
    say_as_the_panel(&harness.ctx, &mut state, &data, &source, game);
    let started = Instant::now();
    let (mut previous, mut cards, mut counted, mut after) = (ObjectViewReport::default(), 0, false, 0);
    loop {
        harness.pass(&data, &mut state);
        let report = harness.report().unwrap_or_default();
        let card = harness.texts.iter().any(|text| text == BUILDING_NOTE);
        // The card a pass paints reads the frame before's report.
        if previous.drawing && !previous.shown {
            cards += 1;
            assert!(card, "{game:?}: waiting, the viewport is the card (said {:?})", harness.texts);
            assert!(harness.images >= 2, "{game:?}: waiting, the rings draw ({} images)", harness.images);
            assert!(harness.texts.iter().all(|text| !text.to_lowercase().contains("texture")), "{game:?}: no textures count (said {:?})", harness.texts);
            counted |= harness.texts.iter().any(|text| text.starts_with("Shaders ") && text.contains(" / "));
        }
        if previous.drawing && previous.shown {
            assert!(!card, "{game:?}: shown, no card (said {:?})", harness.texts);
            after += 1;
            if after >= 2 {
                break;
            }
        }
        previous = report;
        assert!(started.elapsed() < SETTLE, "{game:?}: the view was never shown: {previous:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    eprintln!("NOTE {game:?} {model}: {cards} passes showed the card; a shader count said: {counted}");
    assert!(cards >= 1, "{game:?}: a fresh host's first drawing frame waits, so a card was shown");
    // Its first card reads a frame that had asked for its shaders: from the
    // second card on, the count is there.
    if cards >= 2 {
        assert!(counted, "{game:?}: a waiting card said its shader count");
    }
    let (pixels, size) = harness.view_pixels().expect("the view's targets");
    let screen = read_back_rgba8(gpu, &harness.screen);
    let shown = screen_shows_view(&screen, &pixels, size, harness.viewport.min);
    assert!(shown >= 0.99, "{game:?}: shown, the screen shows the view ({:.2}%)", 100.0 * shown);
}
