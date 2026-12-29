use super::*;
use crate::app::tests::smoke::bases::TempDirs;

// ---------------------------------------------------------------------------
// Counters
// ---------------------------------------------------------------------------

/// Layout work the app reports through its `#[cfg(test)]` counters. Each is
/// reset before a frame and read after it.
#[derive(Clone, Copy, Default)]
pub(super) struct Counters {
    /// Browser rows (tags and folder headers) laid out.
    pub(super) tree_rows: usize,
    /// Read-only function previews built.
    pub(super) function_previews: usize,
    /// Block-element dropdown labels built.
    pub(super) dropdown_labels: usize,
    /// Terminal output lines laid out.
    pub(super) terminal_lines: usize,
    /// Shader editor models built (should be 0 once warm: it is memoized).
    pub(super) shader_models: usize,
    /// File-system probes made through `core::fs_probe` (a stat per frame is a
    /// stall per frame on a slow drive).
    pub(super) disk_probes: usize,
    /// Reads of the OS clipboard by the string-row clipboard.
    pub(super) clipboard_reads: usize,
    /// Heap allocations (and reallocations) on the UI thread during `ctx.run`.
    pub(super) allocations: usize,
}

impl Counters {
    pub(super) fn reset() {
        crate::app::browser::TREE_ROWS_LAID_OUT.with(|c| c.set(0));
        crate::app::editor::fields::FUNCTION_PREVIEWS_BUILT.with(|c| c.set(0));
        crate::app::editor::fields::DROPDOWN_LABELS_BUILT.with(|c| c.set(0));
        crate::app::shell::workspace::tests::LINES_BUILT.with(|c| c.set(0));
        crate::app::editor::material::SHADER_MODELS_BUILT.with(|c| c.set(0));
        crate::core::fs_probe::DISK_PROBES.with(|c| c.set(0));
        crate::app::editor::string_row_clipboard::CLIPBOARD_READS.with(|c| c.set(0));
        super::counting_alloc::ALLOCATIONS.with(|c| c.set(0));
    }

    fn read() -> Self {
        Self {
            tree_rows: crate::app::browser::TREE_ROWS_LAID_OUT.with(std::cell::Cell::get),
            function_previews: crate::app::editor::fields::FUNCTION_PREVIEWS_BUILT
                .with(std::cell::Cell::get),
            dropdown_labels: crate::app::editor::fields::DROPDOWN_LABELS_BUILT
                .with(std::cell::Cell::get),
            terminal_lines: crate::app::shell::workspace::tests::LINES_BUILT
                .with(std::cell::Cell::get),
            shader_models: crate::app::editor::material::SHADER_MODELS_BUILT.with(std::cell::Cell::get),
            disk_probes: crate::core::fs_probe::DISK_PROBES.with(std::cell::Cell::get),
            clipboard_reads: crate::app::editor::string_row_clipboard::CLIPBOARD_READS
                .with(std::cell::Cell::get),
            allocations: super::counting_alloc::ALLOCATIONS.with(std::cell::Cell::get),
        }
    }
}

// ---------------------------------------------------------------------------
// Harness: one app on one headless context, driven frame by frame
// ---------------------------------------------------------------------------

pub(super) struct FrameSample {
    /// `ctx.run` around the app's frame.
    pub(super) run: Duration,
    /// `ctx.tessellate` of that frame's shapes.
    pub(super) tessellate: Duration,
    pub(super) counters: Counters,
}

impl FrameSample {
    pub(super) fn total(&self) -> Duration {
        self.run + self.tessellate
    }
}

pub(super) struct Harness {
    pub(super) ctx: egui::Context,
    pub(super) app: Baboon,
    /// Seconds; advanced 1/60 s a frame so animations, tooltips and the
    /// app's own throttles see time pass as they would at 60 Hz.
    pub(super) time: f64,
    pub(super) pixels_per_point: f32,
    /// The window, in points.
    pub(super) screen: egui::Vec2,
    /// Every text painted by the last frame, for the scenario checks.
    pub(super) painted: Vec<String>,
    /// The same texts with where they were painted, for clicking them.
    pub(super) painted_rects: Vec<(String, egui::Rect)>,
    /// What the last frame asked the platform to do.
    pub(super) commands: Vec<egui::OutputCommand>,
    /// How soon the last frame asked to be followed by another, as eframe
    /// reads it: `Duration::MAX` is an app that may sleep until input.
    pub(super) repaint_delay: Duration,
    /// Every texture upload since the harness began, in order, and the
    /// last frame's shapes: what [`Harness::shoot`] paints. `None`
    /// keeps neither.
    pub(super) recording: Option<Recording>,
    /// Dropped after the app (fields drop in order), so the kit lets go
    /// of its folders before they are removed.
    _temp_dirs: TempDirs,
}

/// What a frame needs to be painted after the fact.
#[derive(Default)]
pub(super) struct Recording {
    pub(super) textures: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
    pub(super) shapes: Vec<egui::epaint::ClippedShape>,
    pub(super) pixels_per_point: f32,
    /// The wgpu device a shooting harness paints with ([`Harness::shooting`]),
    /// the new renderer installed on it.
    #[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
    pub(super) wgpu: Option<eframe::egui_wgpu::RenderState>,
}

impl Harness {
    pub(super) fn new() -> Self {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let names = TagNameIndex::load_from_definitions(&locate_definitions_root());
        // A wheel over a dropdown would otherwise cycle it, editing the tag
        // under a scroll scenario.
        let prefs = GuiPrefs { scroll_to_cycle_dropdowns: false, ..Default::default() };
        let app = Baboon::assemble(
            &ctx,
            crate::app::shell::window_state::WindowStateTracker::for_test(),
            &prefs,
            None,
            names,
            None,
        );
        let pixels_per_point = std::env::var("BABOON_PERF_PPP")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1.0);
        Self {
            ctx,
            app,
            time: 0.0,
            pixels_per_point,
            screen: SCREEN,
            painted: Vec::new(),
            painted_rects: Vec::new(),
            commands: Vec::new(),
            repaint_delay: Duration::MAX,
            recording: None,
            _temp_dirs: TempDirs,
        }
    }

    /// A harness that keeps what [`Harness::shoot`] needs.
    pub(super) fn recording() -> Self {
        let mut harness = Self::new();
        harness.recording = Some(Recording::default());
        harness
    }

    /// Draw in the dark theme when `dark`, else the light one, whatever the
    /// system's is: what a shot taken in both themes sets first.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(super) fn with_theme(mut self, dark: bool) -> Self {
        self.app.model.prefs.follow_system_theme = false;
        self.app.model.prefs.dark_mode = dark;
        self
    }

    /// A harness with a loose kit installed and Port Tags opened over it on
    /// what `seed` stages ([`seed_port_review`], [`seed_port_conversion`]).
    pub(super) fn port_tags(seed: fn(&mut Harness)) -> Self {
        let mut h = Self::new();
        h.frame(Vec::new());
        loose_kit(&mut h);
        h.frame(Vec::new());
        seed(&mut h);
        h
    }

    /// Where the window (or other area) with the unique id `id` was last
    /// laid out; a panic when it is not showing.
    pub(super) fn window_rect(&self, id: &str) -> egui::Rect {
        self.ctx
            .memory(|memory| memory.area_rect(egui::Id::unique(id)))
            .unwrap_or_else(|| panic!("{id} is not showing"))
    }

    /// Run one whole application frame with `events`, timed.
    pub(super) fn frame(&mut self, events: Vec<egui::Event>) -> FrameSample {
        self.run(events, false).0
    }

    /// [`Self::frame`] with no input, returning the shapes it painted, for a
    /// check on what was drawn rather than on the text alone. The copy is
    /// made outside the timed spans.
    pub(super) fn frame_shapes(&mut self) -> Vec<egui::epaint::ClippedShape> {
        self.run(Vec::new(), true).1
    }

    /// The frame both of the above run; `keep_shapes` copies the painted
    /// shapes out before they are tessellated.
    fn run(
        &mut self,
        events: Vec<egui::Event>,
        keep_shapes: bool,
    ) -> (FrameSample, Vec<egui::epaint::ClippedShape>) {
        self.time += 1.0 / 60.0;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(self.pixels_per_point);
        Counters::reset();
        let app = &mut self.app;
        let started = Instant::now();
        let mut output = self.ctx.run_ui(input, |ui| app.run_frame(ui));
        let run = started.elapsed();
        let counters = Counters::read();
        // Outside the timed spans: what a shot and the checks read. The
        // copies they make are not part of a real frame, so neither span
        // may include them.
        if let Some(recording) = &mut self.recording {
            for (id, deltas) in output.textures_delta.set.drain() {
                recording.textures.extend(deltas.into_iter().map(|delta| (id, delta)));
            }
            recording.shapes = output.shapes.clone();
            recording.pixels_per_point = output.pixels_per_point;
        }
        output.textures_delta.clear();
        self.painted_rects = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect();
        self.painted = self.painted_rects.iter().map(|(text, _)| text.clone()).collect();
        let kept = if keep_shapes { output.shapes.clone() } else { Vec::new() };
        // Moved, as eframe hands them over, rather than copied.
        let shapes = std::mem::take(&mut output.shapes);
        let started = Instant::now();
        let primitives = self.ctx.tessellate(shapes, output.pixels_per_point);
        let tessellate = started.elapsed();
        std::hint::black_box(primitives);
        self.commands = output.platform_output.commands;
        self.repaint_delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |viewport| viewport.repaint_delay);
        (
            FrameSample {
                run,
                tessellate,
                counters,
            },
            kept,
        )
    }

    pub(super) fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    pub(super) fn painted_contains(&self, needle: &str) -> bool {
        self.painted.iter().any(|text| text.contains(needle))
    }

    /// Where the first painting of exactly `text` sits, or a panic listing
    /// what was painted.
    pub(super) fn painted_rect(&self, text: &str) -> egui::Rect {
        self.painted_rects
            .iter()
            .find(|(painted, _)| painted == text)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", self.painted))
    }

    /// The tile of `kit`'s tag tree holding the tag `key`.
    pub(super) fn tag_tile(&self, kit: KitId, key: &str) -> egui_tiles::TileId {
        self.app.views[kit]
            .tag_trees
            .home_tree()
            .unwrap()
            .tiles
            .iter()
            .find_map(|(id, tile)| matches!(tile, egui_tiles::Tile::Pane(open) if open == key).then_some(*id))
            .unwrap_or_else(|| panic!("{key:?} has no page in the kit's tag tree"))
    }

    /// The page `key` fills in `kit`'s tag tree, as last laid out.
    pub(super) fn tag_page_rect(&self, kit: KitId, key: &str) -> egui::Rect {
        let tile = self.tag_tile(kit, key);
        self.app.views[kit].tag_trees.home_tree().unwrap().tiles.rect(tile).expect("the tag's page is laid out")
    }

    /// The tab of `key` in `kit`'s tag tree, as last drawn.
    pub(super) fn tag_tab_rect(&self, kit: KitId, key: &str) -> egui::Rect {
        let tree = self.app.views[kit].tag_trees.home_tree().unwrap();
        let id = self.tag_tile(kit, key).egui_id(tree.id());
        self.ctx.read_response(id).expect("the tag's tab is drawn").rect
    }

    /// The tile of the workspace tree holding `kit`.
    pub(super) fn kit_tile(&self, kit: KitId) -> egui_tiles::TileId {
        self.app
            .windows
            .active()
            .kit_tree
            .tiles
            .iter()
            .find_map(|(id, tile)| matches!(tile, egui_tiles::Tile::Pane(open) if *open == kit).then_some(*id))
            .expect("the kit has a tile in the workspace tree")
    }

    /// The workspace tab of `kit`, as last drawn.
    pub(super) fn kit_tab_rect(&self, kit: KitId) -> egui::Rect {
        let id = self.kit_tile(kit).egui_id(self.app.windows.active().kit_tree.id());
        self.ctx.read_response(id).expect("the kit's tab is drawn").rect
    }

    /// Slide onto the `nth` painting of exactly `text` over a few frames,
    /// press and release, and return everything those frames asked the
    /// platform to do.
    pub(super) fn click(&mut self, text: &str, nth: usize) -> Vec<egui::OutputCommand> {
        let rect = self
            .painted_rects
            .iter()
            .filter(|(painted, _)| painted == text)
            .nth(nth)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("{text:?} is not painted: {:?}", self.painted));
        self.click_at(rect.center())
    }

    /// [`Self::click`], at `target`.
    pub(super) fn click_at(&mut self, target: egui::Pos2) -> Vec<egui::OutputCommand> {
        let mut commands = self.press_at(target, egui::PointerButton::Primary);
        self.frame(Vec::new());
        commands.extend(self.commands.iter().cloned());
        commands
    }

    /// Slide onto `target` over three frames, then press and release
    /// `button` there, returning everything those frames asked the platform
    /// to do.
    pub(super) fn press_at(
        &mut self,
        target: egui::Pos2,
        button: egui::PointerButton,
    ) -> Vec<egui::OutputCommand> {
        let mut steps = slide(target - egui::vec2(30.0, 30.0), target, 3);
        steps.extend([
            vec![pointer_button(target, button, true)],
            vec![pointer_button(target, button, false)],
        ]);
        let mut commands = Vec::new();
        for events in steps {
            self.frame(events);
            commands.extend(self.commands.iter().cloned());
        }
        commands
    }

    /// Hover `from` for three frames, press there, slide by `by` over four,
    /// release, and let the app settle.
    pub(super) fn drag(&mut self, from: egui::Pos2, by: egui::Vec2) {
        let to = from + by;
        for _ in 0..3 {
            self.frame(vec![pointer_at(from)]);
        }
        self.frame(vec![primary(from, true)]);
        for events in slide(from, to, 4) {
            self.frame(events);
        }
        self.frame(vec![primary(to, false)]);
        self.idle(4);
    }

    /// Click the button called `tip` on a sidebar's strip of tabs.
    pub(super) fn click_rail(&mut self, tip: &str) {
        let id = crate::app::ui_kit::dock::rail_button_id(tip);
        let rect = self.ctx.data(|data| data.get_temp::<egui::Rect>(id)).unwrap_or_else(|| panic!("no {tip:?} on the strip"));
        self.click_at(rect.center());
        self.idle(4);
    }

    /// Shows the Model Preview sidebar's `tab` on every preview, as its tab
    /// strip does, and lets the frames after it settle.
    /// `tab` is a card's id (or a tab group's) of a Halo 3 page.
    pub(super) fn pick_setup_tab(&mut self, tab: &'static str) {
        let ids: Vec<_> = self.app.model.kits.iter().map(|kit| kit.id).collect();
        for id in ids {
            for state in self.app.views[id].caches.model_previews.values_mut() {
                crate::app::model_preview::show_setup_tab(&mut state.object, Some(crate::core::game::GameId::Halo3), tab);
            }
        }
        self.idle(4);
    }

    /// Click the chevron of the container titled `title`: its title is a
    /// label, and only the chevron opens and closes it.
    pub(super) fn toggle(&mut self, title: &str) -> Vec<egui::OutputCommand> {
        let rect = self
            .painted_rects
            .iter()
            .find(|(painted, _)| painted.trim() == title)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("{title:?} is not painted: {:?}", self.painted));
        self.click_at(crate::app::editor::header_chevron_center(rect))
    }
}

/// What a caught panic said, for a report that runs on past it.
pub(super) fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "panicked".to_owned())
}

pub(super) fn pointer_at(point: egui::Pos2) -> egui::Event {
    egui::Event::PointerMoved(point)
}

pub(super) fn wheel(dy: f32) -> egui::Event {
    egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    }
}

/// A wheel that scrolls down for 40 frames, then up for 40, so a long
/// measurement neither runs out of content nor sits at one end.
pub(super) fn ping_pong_wheel(frame: usize) -> f32 {
    if (frame / 40).is_multiple_of(2) {
        -WHEEL_STEP
    } else {
        WHEEL_STEP
    }
}
