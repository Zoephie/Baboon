//! POP-IN: a view is shown only once its picture is whole.
//!
//! Pipelines build on workers and textures decode on workers, so a frame
//! drawn before they land leaves out the draws that wait on them (and a
//! full-screen stage draws with the pipeline it last had). The app showed
//! those frames: the level appeared layer by layer, material by material,
//! over seconds. Sapien and the game show nothing of a level until it is
//! loaded, then the whole of it; the view does the same here. Until a
//! frame leaves nothing out the view shows its loading card (what is still
//! building), and its first picture is the one drawn with everything
//! built.
//!
//! While a level waits, each frame also asks for what its every cluster
//! draws ([`gated_level_frame`]'s `warm` set: the level walked with All
//! clusters, drawn into small targets of its own), so turning or walking
//! after it is shown reveals nothing that
//! still has to build. A new level (another zone set or BSP is another
//! load) waits again.

use blam_render::cache::ResourceCaches;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::Gpu;
use blam_render::rasterizer::SceneTargets;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::FrameStats;
use blam_render::render::run_frame;
use crate::app::shell::loading::{CaptionedRings, paint_loading_rings_captioned};
use eframe::egui;

/// The warm-up's target size: small (it is drawn over nothing anyone
/// sees), its own so its frame targets are not the view's.
pub const WARM_SIZE: [u32; 2] = [256, 144];

/// How a gated view stands after its last frame: the panel's loading card
/// reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GateReport {
    /// The view's picture is shown: a frame of its level left nothing out.
    pub shown: bool,
    /// Frames drawn while it waited.
    pub frames: u32,
    /// What the last waiting frame (and its warm-up) left out: draws and
    /// copies on their pipelines, full-screen stages on theirs, draws on
    /// their textures.
    pub pipelines: u32,
    pub screens: u32,
    pub textures: u32,
    /// Pipeline requests not yet built, textures not yet decoded, over the
    /// whole cache.
    pub pipelines_pending: u32,
    pub textures_pending: u32,
    /// The shaders (pipelines) this level asked for, and how many of them
    /// are built ([`PresentGate::note_shaders`]).
    pub shaders: Count,
}

impl GateReport {
    /// What the loading card counts. Textures are left out: no level
    /// was ever seen waiting on one (the user, 2026-12-12).
    pub fn progress(&self) -> LoadingProgress {
        LoadingProgress { predicted_tags: None, shaders: Some(self.shaders) }
    }
}

/// The level view's loading card's title while its frame builds.
pub const BUILDING_NOTE: &str = "Building the view…";

/// So many of so many.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub done: u32,
    pub total: u32,
}

/// What a loading card counts under its rings: each count that is there is
/// a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadingProgress {
    /// Tags read of those the level is predicted to need. Nothing predicts
    /// them yet, so nothing fills this; a loader that predicts its tags
    /// fills it, and the card shows it.
    pub predicted_tags: Option<Count>,
    /// Shaders (pipelines) built of those the view asked for while it
    /// waits.
    pub shaders: Option<Count>,
}

impl LoadingProgress {
    /// The card's lines under its title.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(Count { done, total }) = self.predicted_tags {
            lines.push(format!("Tags {done} / {total}"));
        }
        if let Some(Count { done, total }) = self.shaders.filter(|count| count.total > 0) {
            lines.push(format!("Shaders {done} / {total}"));
        }
        lines
    }
}

/// The loading card over `rect`: the theme's background, the object
/// preview's loading rings (`shell::loading`), `title` and `progress`
/// under them. Painted under the view's picture, which covers it once
/// shown; nothing of the level is drawn over it until then (POP-IN).
pub fn draw_loading_card(ui: &egui::Ui, rect: egui::Rect, title: &str, progress: &LoadingProgress) -> CaptionedRings {
    ui.painter_at(rect).rect_filled(rect, 0.0, crate::app::ui_kit::style::editor_bg());
    paint_loading_rings_captioned(ui, rect, title, &progress.lines())
}

/// A view's gate: which level it is for and whether it is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PresentGate {
    /// The level (its scene's address) the gate is for; another level
    /// starts it again.
    level: usize,
    report: GateReport,
    /// Whether a warm-up was drawn for this level: the first asks for
    /// everything; another is drawn only once nothing is pending, to see
    /// that it left nothing out.
    warm_asked: bool,
    /// The pipelines the cache held before this level's first frame: not
    /// this level's to count.
    pipelines_before: Option<u32>,
}
impl PresentGate {
    /// Whether the view's picture is shown.
    pub fn shown(&self) -> bool {
        self.report.shown
    }

    pub fn report(&self) -> GateReport {
        self.report
    }

    /// Whether the gate is `level`'s (its scene's address): another level's
    /// first frame starts it again.
    pub fn is_for(&self, level: usize) -> bool {
        self.level == level
    }

    /// Start `level`'s frame: another level than the last starts the gate
    /// again.
    fn begin(&mut self, level: usize) {
        if self.level != level {
            *self = Self { level, ..Self::default() };
        }
    }

    /// Note a frame of `level` that left out what `stats` say, its warm-up
    /// (if drawn) what `warm` says, `warm_whole` whether the warm-up is
    /// satisfied (none wanted, or one drawn this frame left nothing out),
    /// with `pipelines_pending` and `textures_pending` still building: once
    /// a frame leaves nothing out, the view is shown, and stays shown until
    /// another level is drawn.
    pub fn note(&mut self, level: usize, stats: &FrameStats, warm: Option<&FrameStats>, warm_whole: bool, pipelines_pending: usize, textures_pending: usize) -> GateReport {
        self.begin(level);
        if self.report.shown {
            return self.report;
        }
        let whole = stats.draws_waiting == 0 && warm_whole;
        let sum = |f: fn(&FrameStats) -> u32| f(stats) + warm.map_or(0, f);
        self.report = GateReport {
            shown: whole,
            frames: self.report.frames + u32::from(!whole),
            pipelines: sum(|s| s.waiting_pipelines),
            screens: sum(|s| s.waiting_screens),
            textures: sum(|s| s.waiting_textures),
            pipelines_pending: pipelines_pending as u32,
            textures_pending: textures_pending as u32,
            shaders: self.report.shaders,
        };
        self.report
    }

    /// Start counting `level`'s shaders from the `held` pipelines the
    /// cache holds before its first frame (once a level; another level
    /// starts the gate again).
    pub fn count_shaders_from(&mut self, level: usize, held: usize) {
        self.begin(level);
        self.pipelines_before.get_or_insert(held as u32);
    }

    /// Count this level's shaders: the cache now holds `held` pipelines,
    /// `pending` of them not yet built. Held once shown.
    pub fn note_shaders(&mut self, held: usize, pending: usize) {
        if self.report.shown {
            return;
        }
        let before = *self.pipelines_before.get_or_insert(0);
        let total = (held as u32).saturating_sub(before);
        self.report.shaders = Count { done: total.saturating_sub(pending as u32), total };
    }
}

/// Draw a level's frame for a gated view: while the gate waits, first the
/// `warm` set (every cluster's), which asks for everything the level draws
/// into `warm_targets` (small, the view's formats: its own frame targets
/// too, so a warm-up never touches what the view's frames keep from one to
/// the next, such as Halo 3's exposure history); then the frame. `between` runs
/// after the warm-up (the viewport submits it: each frame writes the shared
/// uniform ring and instance records from offset 0, landing at the next
/// submit). Notes both in `gate` and returns the frame's stats.
#[allow(clippy::too_many_arguments, reason = "run_frame's inputs and the gate")]
pub fn gated_level_frame(
    gpu: &Gpu,
    frame: &FrameDesc,
    scene: &Scene,
    visible: &VisibleSet,
    warm: Option<&VisibleSet>,
    caches: &mut ResourceCaches,
    view: &View,
    encoder: &mut wgpu::CommandEncoder,
    targets: &SceneTargets,
    warm_targets: &SceneTargets,
    level: usize,
    gate: &mut PresentGate,
    between: impl FnOnce(&Gpu, &mut wgpu::CommandEncoder),
) -> FrameStats {
    gate.count_shaders_from(level, caches.pipelines.len());
    // The first warm-up asks for everything every cluster draws; later
    // frames draw the view alone (a warm-up of a big level costs as much
    // as the rest of the frame) until nothing is pending, then one more
    // warm-up sees whether it left anything out.
    let idle = caches.pipelines.pending() == 0 && caches.textures.pending() == 0;
    let warm_now = warm.filter(|_| !gate.shown() && (!gate.warm_asked || idle));
    let warm_stats = warm_now.map(|warm| {
        let stats = run_frame(gpu, frame, scene, warm, caches, view, encoder, warm_targets);
        between(gpu, encoder);
        stats
    });
    if warm_stats.is_some() {
        gate.warm_asked = true;
    }
    let stats = run_frame(gpu, frame, scene, visible, caches, view, encoder, targets);
    let warm_whole = warm.is_none() || warm_stats.as_ref().is_some_and(|w| w.draws_waiting == 0);
    gate.note(level, &stats, warm_stats.as_ref(), warm_whole, caches.pipelines.pending(), caches.textures.pending());
    gate.note_shaders(caches.pipelines.len(), caches.pipelines.pending());
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(pipelines: u32, screens: u32, textures: u32) -> FrameStats {
        FrameStats {
            draws_waiting: pipelines + screens + textures,
            waiting_pipelines: pipelines,
            waiting_screens: screens,
            waiting_textures: textures,
            ..FrameStats::default()
        }
    }

    /// The gate opens on the first frame that leaves nothing out, its
    /// warm-up included, stays open for that level, and closes for the
    /// next. Controls: a frame waiting on any one kind keeps it shut.
    #[test]
    fn the_gate_opens_on_the_first_whole_frame_of_each_level() {
        let mut gate = PresentGate::default();
        for (p, s, t) in [(3, 0, 0), (0, 1, 0), (0, 0, 2)] {
            assert!(!gate.note(1, &waiting(p, s, t), None, true, 4, 2).shown, "waiting on {p} pipelines, {s} screens, {t} textures");
        }
        assert!(!gate.note(1, &waiting(0, 0, 0), Some(&waiting(1, 0, 0)), false, 1, 0).shown, "the warm-up still waits");
        assert!(!gate.note(1, &waiting(0, 0, 0), None, false, 1, 0).shown, "no warm-up drawn this frame: not yet seen whole");
        let opened = gate.note(1, &waiting(0, 0, 0), Some(&waiting(0, 0, 0)), true, 0, 0);
        assert!(opened.shown);
        assert_eq!(opened.frames, 5, "five frames waited");
        assert!(gate.note(1, &waiting(5, 0, 0), None, true, 5, 0).shown, "shown, it stays shown");
        assert!(!gate.note(2, &waiting(0, 0, 1), None, true, 0, 1).shown, "another level waits again");
        assert!(gate.note(2, &waiting(0, 0, 0), None, true, 0, 0).shown);
    }

    /// The card counts this level's shaders as they build, from those the
    /// cache held before its first frame; textures waiting are never said.
    /// Controls: the report holds the textures (so leaving them out is the
    /// card's doing), and a count of none says nothing.
    #[test]
    fn the_card_counts_shaders_as_they_build_and_never_textures() {
        let mut gate = PresentGate::default();
        // Another view's 4 pipelines are held before this level's first frame.
        gate.count_shaders_from(7, 4);
        gate.note(7, &waiting(10, 2, 5), None, true, 12, 5);
        gate.note_shaders(16, 12);
        let report = gate.report();
        assert_eq!(report.shaders, Count { done: 0, total: 12 });
        assert_eq!(report.textures_pending, 5, "control: the report holds the textures waiting");
        assert_eq!(report.progress().lines(), ["Shaders 0 / 12"]);
        gate.note(7, &waiting(3, 0, 5), None, true, 3, 5);
        gate.note_shaders(16, 3);
        let lines = gate.report().progress().lines();
        assert_eq!(lines, ["Shaders 9 / 12"], "the count moves as they build");
        assert!(lines.iter().all(|line| !line.to_lowercase().contains("texture")));
        // Control: nothing asked yet, nothing said.
        assert!(LoadingProgress::default().lines().is_empty());
        // Another level counts from what the cache holds at its first frame.
        gate.count_shaders_from(8, 16);
        gate.note(8, &waiting(1, 0, 0), None, true, 1, 0);
        gate.note_shaders(17, 1);
        assert_eq!(gate.report().shaders, Count { done: 0, total: 1 });
    }

    /// The hook for a predicted tag count: shown, before the shaders, only
    /// when a loader fills it (none does yet).
    #[test]
    fn a_predicted_tag_count_is_a_line_only_when_there_is_one() {
        let shaders = Some(Count { done: 3, total: 9 });
        assert_eq!(LoadingProgress { predicted_tags: None, shaders }.lines(), ["Shaders 3 / 9"]);
        assert_eq!(
            LoadingProgress { predicted_tags: Some(Count { done: 12, total: 80 }), shaders }.lines(),
            ["Tags 12 / 80", "Shaders 3 / 9"]
        );
    }

    /// The card headless in each built-in theme: the rings draw (the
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
/// drawn, "Building the view…" and a shader count, no textures), none of
/// the level's picture; once open, the picture. The control is the open
/// view: the same edge pixels then are the level's, not the card's.
#[cfg(test)]
mod card_on_screen {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use eframe::egui;
    use eframe::egui_wgpu;

    use super::BUILDING_NOTE;
    use blam_render::rasterizer::rasterizer_readback::read_back_rgba8;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::GpuTexture;
    use crate::app::model_preview::next::host::egui::ViewportResources;
    use crate::app::model_preview::next::host::panel::{LevelView, PanelTag, draw_panel, panel_rects};
    use crate::app::model_preview::next::host::state::{install_on, with_tab_state};
    use crate::app::model_preview::next::host::viewport::view_rect;
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use crate::core::game::GameId;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const SCREEN: [u32; 2] = [800, 520];
    const SETTLE: Duration = Duration::from_secs(240);
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";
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
            let resources = install_on(&ctx, gpu.clone(), FORMAT);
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
            let output = self.ctx.run_ui(input, |ui| {
                ui.scope_builder(egui::UiBuilder::new().max_rect(Self::page()), |ui| draw_panel(ui, tag, None));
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
            for (id, deltas) in &output.textures_delta.set {
                for delta in deltas {
                    self.renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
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
            for id in &output.textures_delta.free {
                self.renderer.free_texture(id);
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
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("the_level_view_is_the_loading_card_until_its_picture_is_whole") else { return };
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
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
        {
            let view = with_tab_state::<LevelView, _>(&harness.ctx, KEY, |view| view.clone());
            let mut inner = view.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.started = true;
            inner.loaded = Some(Arc::clone(&loaded));
        }
        let background = crate::app::ui_kit::style::editor_bg().to_array();
        // Waiting: a fresh host has built nothing, so the first frames wait.
        let started = Instant::now();
        let (mut waited, mut counted, mut checked) = (0, false, 0);
        loop {
            let texts = harness.pass(&tag);
            // The card this pass painted (under the picture, if the gate
            // opened in this pass's frame) says its title and count.
            let view = harness.view();
            let said: Vec<&str> = texts.iter().filter(|(_, at)| view.contains_rect(*at)).map(|(text, _)| text.as_str()).collect();
            if said.contains(&BUILDING_NOTE) {
                assert!(said.iter().all(|text| !text.to_lowercase().contains("texture")), "no textures count (said {said:?})");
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
            assert!(started.elapsed() < SETTLE, "the gate never opened");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(waited > 0, "the gate opened on the first frame: a fresh host built nothing, so it cannot have");
        assert!(counted, "a waiting frame said its shader count");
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
