//! POP-IN's loading card: what a gated view shows until its picture is whole. The gate itself is
//! blam-render's (`blam_render::render::views::render_view_present`).

use blam_render::render::views::render_view_present::{GateReport, LoadingProgress};
use crate::app::shell::loading::CaptionedRings;
use crate::app::shell::loading::paint_loading_rings_captioned;
use eframe::egui;

/// The two phases of opening a scenario or switching its zone set.
pub const LOADING_NOTE: &str = "Loading the level…";
pub const BUILDING_NOTE: &str = "Building the view…";

/// The loading card over `rect`: the theme's background, the object
/// preview's loading rings (`shell::loading`), `title` and `progress`
/// under them. Painted under the view's picture, which covers it once
/// shown; nothing of the level is drawn over it until then (POP-IN).
pub fn draw_loading_card(ui: &egui::Ui, rect: egui::Rect, title: &str, progress: &LoadingProgress) -> CaptionedRings {
    draw_card(ui, rect, title, &progress.lines())
}

/// Keep the same selection and timer as the tag loader hands the scene to
/// the renderer. The first gate report adds the renderer's live counts.
pub(super) fn draw_level_card(
    ui: &egui::Ui, rect: egui::Rect, selection: &str, started_at: f64, report: Option<GateReport>,
) {
    let title = if report.is_some() { BUILDING_NOTE } else { LOADING_NOTE };
    let mut lines = vec![selection.to_owned()];
    if let Some(report) = report {
        lines.extend(report.progress().lines());
        if report.textures_pending > 0 {
            lines.push(format!("Textures pending: {}", report.textures_pending));
        }
    }
    let elapsed = ui.input(|input| input.time - started_at).max(0.0);
    lines.push(format!("Elapsed: {:.0}s", elapsed.floor()));
    draw_card(ui, rect, title, &lines);
    // A short viewport may have no room for the rings to drive repaints.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}

fn draw_card(ui: &egui::Ui, rect: egui::Rect, title: &str, lines: &[String]) -> CaptionedRings {
    ui.painter_at(rect).rect_filled(rect, 0.0, crate::app::ui_kit::style::editor_bg());
    paint_loading_rings_captioned(ui, rect, title, lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::views::render_view_present::Count;

    #[test]
    fn level_card_keeps_the_selection_and_elapsed_time_across_both_phases() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        let card = |time, report| {
            let input = egui::RawInput { screen_rect: Some(rect), time: Some(time), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| draw_level_card(ui, rect, "Zone set 0: opening", 10.0, report));
            output.textures_delta.clear();
            output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            }).collect::<Vec<_>>()
        };
        assert_eq!(card(10.0, None), [LOADING_NOTE, "Zone set 0: opening", "Elapsed: 0s"]);
        let mut report = GateReport { shaders: Count { done: 12, total: 60 }, textures_pending: 8, ..Default::default() };
        assert_eq!(card(14.8, Some(report)), [BUILDING_NOTE, "Zone set 0: opening", "Shaders 12 / 60", "Textures pending: 8", "Elapsed: 4s"]);
        report.textures_pending = 0;
        report.shaders.done = 54;
        assert_eq!(card(16.2, Some(report)), [BUILDING_NOTE, "Zone set 0: opening", "Shaders 54 / 60", "Elapsed: 6s"]);
    }

    /// The object card headless in each built-in theme: the rings draw (the
    /// object preview's artwork, two textured meshes inside the rings'
    /// square), the title and the shader count under them, nothing about
    /// textures, and each reads against the card's background. Control: a
    /// card too short for rings draws none, so the count can fail.
    #[test]
    fn the_card_draws_the_rings_and_the_count_legibly_in_each_theme() {
        use crate::app::ui_kit::themes::BuiltIn;
        let progress = LoadingProgress { predicted_tags: None, shaders: Some(Count { done: 142, total: 354 }) };
        for theme in BuiltIn::ALL {
            crate::app::ui_kit::style::with_built_in(theme, || {
                let ctx = egui::Context::default();
                egui_extras::install_image_loaders(&ctx);
                let contrast = |a: egui::Color32, b: egui::Color32| {
                    crate::app::ui_kit::themes::color_math::srgb_contrast([a.r(), a.g(), a.b()], [b.r(), b.g(), b.b()])
                };
                let card = |ctx: &egui::Context, rect: egui::Rect, time: f64| {
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                        time: Some(time),
                        ..Default::default()
                    };
                    let mut placed = None;
                    let mut output = ctx.run_ui(input, |ui| {
                        placed = Some(draw_loading_card(ui, rect, BUILDING_NOTE, &progress));
                    });
                    // No renderer takes the frame's textures: drop them, as
                    // egui asks (a debug build panics on deltas left over).
                    output.textures_delta.clear();
                    (placed.expect("the card drew"), output.shapes)
                };
                let rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(600.0, 450.0));
                // Images load on their first ask: a few frames.
                for frame in 0..3 {
                    card(&ctx, rect, f64::from(frame) / 60.0);
                }
                let (placed, shapes) = card(&ctx, rect, 0.05);
                let rings = shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
                        _ => None,
                    })
                    .filter(|bounds| placed.rings.expand(placed.rings.width() * 0.25).contains_rect(*bounds))
                    .count();
                assert!(rings >= 2, "{theme:?}: the rings' two parts draw ({rings} meshes)");
                let texts: Vec<(String, egui::Color32, egui::Rect)> = shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.fallback_color, clipped.shape.visual_bounding_rect())),
                        _ => None,
                    })
                    .collect();
                let said: Vec<&str> = texts.iter().map(|(text, _, _)| text.as_str()).collect();
                assert_eq!(said, [BUILDING_NOTE, "Shaders 142 / 354"], "{theme:?}");
                let background = crate::app::ui_kit::style::editor_bg();
                for (text, colour, bounds) in &texts {
                    assert!(bounds.min.y >= placed.rings.max.y, "{theme:?}: '{text}' is under the rings");
                    let ratio = contrast(*colour, background);
                    assert!(ratio >= 3.0, "{theme:?}: '{text}' at {ratio:.2}:1 against the card");
                }
                let primary = crate::app::ui_kit::style::loading_primary();
                assert!(contrast(primary, background) >= 3.0, "{theme:?}: the rings at {:.2}:1", contrast(primary, background));
                // Control: too short for rings.
                let short = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(600.0, 30.0));
                let (placed, shapes) = card(&ctx, short, 0.1);
                assert_eq!(placed.rings.height(), 0.0);
                assert!(!shapes.iter().any(|clipped| matches!(&clipped.shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default())), "{theme:?}: no rings");
            });
        }
    }
}

/// The level view on screen, through egui and egui-wgpu as the app paints
/// it (`panel_clock`'s harness): until its gate opens, the view's rect is
/// the loading card (the card's background along its edges, the rings
/// drawn, the selection, elapsed time and live progress), none of
/// the level's picture; once open, the picture. The control is the open
/// view: the same edge pixels then are the level's, not the card's.
#[cfg(test)]
mod card_on_screen {
    use std::time::{Duration, Instant};

    use eframe::egui;
    use eframe::egui_wgpu;

    use super::{BUILDING_NOTE, LOADING_NOTE};
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::rasterizer::rasterizer::Gpu;
    use blam_render::rasterizer::rasterizer_textures::GpuTexture;
    use blam_render::render::views::render_view::ViewportResources;
    use crate::app::model_preview::next::host::panel::LevelView;
    use crate::app::model_preview::next::host::panel::PanelTag;
    use crate::app::model_preview::next::host::panel::draw_panel;
    use crate::app::model_preview::next::host::panel::panel_rects;
    use crate::app::model_preview::next::host::state::install_on;
    use crate::app::model_preview::next::host::state::with_tab_state;
    use crate::app::model_preview::next::host::viewport::view_rect;
    use crate::core::game::GameId;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const SCREEN: [u32; 2] = [800, 520];
    const SETTLE: Duration = Duration::from_secs(240);
    const KEY: &str = "loading-card-riverworld";
    /// The edge band of the view checked, in pixels: well clear of the
    /// rings and text centred in it.
    const BAND: u32 = 24;
    /// Pixels at the very edge left out: whatever the panel strokes there.
    const INSET: u32 = 3;

    struct Harness {
        ctx: egui::Context,
        gpu: &'static Gpu,
        renderer: egui_wgpu::Renderer,
        screen: GpuTexture,
        time: f64,
    }

    impl Harness {
        fn new(gpu: &'static Gpu) -> Self {
            let ctx = egui::Context::default();
            egui_extras::install_image_loaders(&ctx);
            let mut resources = install_on(&ctx, gpu.clone(), FORMAT);
            resources.decode_textures_on_workers(blam_render::cache::texture_cache::app_decoders());
            assert!(resources.failure().is_none(), "the host's pipelines: {:?}", resources.failure());
            let mut renderer = egui_wgpu::Renderer::new(&gpu.device, FORMAT, egui_wgpu::RendererOptions::default());
            renderer.callback_resources.insert(resources);
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("loading card screen"),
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

        fn page() -> egui::Rect {
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN[0] as f32, SCREEN[1] as f32))
        }

        /// One pass of the panel over the whole screen, painted as eframe
        /// paints; the texts it painted, with where.
        fn pass(&mut self, tag: &PanelTag<'_>) -> Vec<(String, egui::Rect)> {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput { screen_rect: Some(Self::page()), time: Some(self.time), focused: true, ..Default::default() };
            let mut output = self.ctx.run_ui(input, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(Self::page()), |ui| draw_panel(ui, tag, None, None));
            });
            let texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), clipped.shape.visual_bounding_rect())),
                    _ => None,
                })
                .collect();
            let gpu = self.gpu;
            for (id, deltas) in output.textures_delta.set.drain() {
                for delta in deltas {
                    self.renderer.update_texture(&gpu.device, &gpu.queue, id, &delta);
                }
            }
            let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SCREEN, pixels_per_point: output.pixels_per_point };
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("loading card") });
            let mut buffers = self.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("loading card egui"),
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
            texts
        }

        fn resources(&self) -> &ViewportResources {
            self.renderer.callback_resources.get::<ViewportResources>().expect("the host's resources")
        }

        /// Whether the view's gate is open after the last pass's frame.
        fn shown(&self) -> bool {
            let view = with_tab_state::<LevelView, _>(&self.ctx, KEY, |view| view.clone());
            let inner = view.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.gate_report().is_some_and(|report| report.shown)
        }

        /// The level view's rect on screen (points are pixels here).
        fn view(&self) -> egui::Rect {
            view_rect(&self.ctx, KEY, panel_rects(&self.ctx, KEY, Self::page()).view)
        }

        /// The view's edge band on screen, and the same pixels of the view's
        /// own picture (its LDR target).
        fn band(&self) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
            let view = self.view();
            let screen = read_back_rgba8(self.gpu, &self.screen);
            let ids = self.resources().view_ids();
            assert_eq!(ids.len(), 1, "one level view");
            let targets = self.resources().targets(ids[0]).expect("the view's targets");
            let picture = read_back_rgba8(self.gpu, &targets.ldr);
            let width = targets.size[0];
            // The target's first pixel is the view's, rounded as egui
            // rounds the callback's viewport.
            let (x0, y0) = (view.min.x.round() as u32, view.min.y.round() as u32);
            let (w, h) = ((view.width() as u32).min(targets.size[0]), (view.height() as u32).min(targets.size[1]));
            let at = |bytes: &[u8], stride: u32, x: u32, y: u32| {
                let i = ((y * stride + x) * 4) as usize;
                [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
            };
            let (mut on_screen, mut drawn) = (Vec::new(), Vec::new());
            for y in 0..h {
                for x in 0..w {
                    let edge = x.min(y).min(w - 1 - x).min(h - 1 - y);
                    if (INSET..BAND).contains(&edge) {
                        on_screen.push(at(&screen, SCREEN[0], x0 + x, y0 + y));
                        // The target is in GL row order (row 0 the
                        // picture's bottom); the blit shows it upright
                        // (as `object_gate::screen_shows_view` reads it).
                        drawn.push(at(&picture, width, x, targets.size[1] - 1 - y));
                    }
                }
            }
            (on_screen, drawn)
        }
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a[..3].iter().zip(&b[..3]).all(|(x, y)| x.abs_diff(*y) <= 2)
    }

    #[test]
    fn the_level_view_is_the_loading_card_until_its_picture_is_whole() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            blam_tags::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("the_level_view_is_the_loading_card_until_its_picture_is_whole") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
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
        let mut harness = Harness::new(gpu);
        // Start through the panel so the timer must survive the worker's
        // handoff to the renderer. Advance egui time without delaying the load.
        let first = harness.pass(&tag);
        let view = harness.view();
        let initial: Vec<_> = first.iter().filter(|(_, at)| view.contains_rect(*at)).map(|(text, _)| text.as_str()).collect();
        let selection = initial.iter().find(|line| line.starts_with("Zone set 0: ")).expect("the named starting zone");
        for line in [LOADING_NOTE, "Elapsed: 0s"] {
            assert!(initial.contains(&line), "initial card missing {line}: {initial:?}");
        }
        harness.time += 4.25;
        let background = crate::app::ui_kit::style::editor_bg().to_array();
        // Waiting: a fresh host has built nothing, so the first frames wait.
        let started = Instant::now();
        let (mut waited, mut counted, mut textures, mut checked) = (0, false, false, 0);
        loop {
            let texts = harness.pass(&tag);
            // The card this pass painted (under the picture, if the gate
            // opened in this pass's frame) says its title and count.
            let view = harness.view();
            let said: Vec<&str> = texts.iter().filter(|(_, at)| view.contains_rect(*at)).map(|(text, _)| text.as_str()).collect();
            assert!(started.elapsed() < SETTLE, "the gate never opened");
            assert!(said.contains(selection), "missing zone selection: {said:?}");
            assert!(said.iter().any(|line| line.starts_with("Elapsed: ") && *line != "Elapsed: 0s"), "timer reset: {said:?}");
            if said.contains(&LOADING_NOTE) {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            if said.contains(&BUILDING_NOTE) {
                textures |= said.iter().any(|text| text.starts_with("Textures pending: "));
                counted |= said.iter().any(|text| text.starts_with("Shaders ") && text.contains(" / "));
            }
            if harness.shown() {
                break;
            }
            waited += 1;
            assert!(said.contains(&BUILDING_NOTE), "waiting, the card's title (said {said:?})");
            let (on_screen, drawn) = harness.band();
            let card = on_screen.iter().filter(|pixel| near(**pixel, background)).count();
            assert_eq!(card, on_screen.len(), "waiting frame {waited}: the view's edges are the card's background ({card} of {})", on_screen.len());
            // Whatever the waiting frame drew of the level stays off screen.
            let level = drawn.iter().filter(|pixel| !near(**pixel, background)).count();
            checked = checked.max(level);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(waited > 0, "the gate opened on the first frame: a fresh host built nothing, so it cannot have");
        assert!(counted, "a waiting frame said its shader count");
        assert!(textures, "a waiting frame said how many textures were pending");
        println!("waited {waited} frames; the waiting frames' level pixels in the band, at most {checked}");
        // Shown: the band is the level's picture. The control: the same
        // test that found the card finds the level.
        let (on_screen, drawn) = harness.band();
        let same = on_screen.iter().zip(&drawn).filter(|(a, b)| near(**a, **b)).count();
        let off_card = on_screen.iter().filter(|pixel| !near(**pixel, background)).count();
        println!("shown: {same} of {} band pixels are the picture's; {off_card} are not the card's", on_screen.len());
        assert!(same * 10 >= on_screen.len() * 9, "shown, the view's edges are its picture ({same} of {})", on_screen.len());
        assert!(off_card * 2 >= on_screen.len(), "shown, the view's edges are not the card's background ({off_card} of {})", on_screen.len());
    }
}
