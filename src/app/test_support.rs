//! A headless egui driver for tests: frames with a clock that advances, a
//! pointer that slides onto its target the way a hand does, presses, keys
//! and typing, and the texts each frame painted.

/// The screen a [`HeadlessDriver`] draws on unless told otherwise.
pub(in crate::app) const DEFAULT_SCREEN: egui::Vec2 = egui::vec2(1600.0, 2400.0);

/// The margin a default central panel keeps inside the screen.
pub(in crate::app) const PANEL_MARGIN: f32 = 8.0;

/// Just inside the right edge of a default central panel on the default
/// screen: where a right-aligned value widget sits.
pub(in crate::app) const VALUE_X: f32 = DEFAULT_SCREEN.x - PANEL_MARGIN - 6.0;

/// Headless frames with a clock that advances and a pointer that moves the
/// way a hand does: onto a target over several frames, so hover and hit
/// tests (which read the previous frame) have settled before it presses.
pub(in crate::app) struct HeadlessDriver {
    pub(in crate::app) ctx: egui::Context,
    time: f64,
    pointer: egui::Pos2,
    /// Where each painted text landed on the last frame.
    pub(in crate::app) labels: Vec<(String, egui::Rect)>,
    /// Where [`HeadlessDriver::click_value_of`] clicks across: [`VALUE_X`]
    /// unless the panel is nested deeper.
    pub(in crate::app) value_x: f32,
    screen: egui::Vec2,
    /// How far the clock moves a frame.
    time_step: f64,
    /// Whether the window has focus, which a text box needs to take keys.
    focused: bool,
}

impl HeadlessDriver {
    /// The default screen, a tenth of a second a frame (so two clicks a press
    /// apart are not a double click), unfocused.
    pub(in crate::app) fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
            pointer: egui::Pos2::ZERO,
            labels: Vec::new(),
            value_x: VALUE_X,
            screen: DEFAULT_SCREEN,
            time_step: 0.1,
            focused: false,
        }
    }

    /// Draw on `ctx` instead of a new context.
    pub(in crate::app) fn with_context(mut self, ctx: egui::Context) -> Self {
        self.ctx = ctx;
        self
    }

    /// Draw on a `screen` of this size.
    pub(in crate::app) fn with_screen(mut self, screen: egui::Vec2) -> Self {
        self.screen = screen;
        self.value_x = screen.x - PANEL_MARGIN - 6.0;
        self
    }

    /// Move the clock `step` seconds a frame.
    pub(in crate::app) fn with_time_step(mut self, step: f64) -> Self {
        self.time_step = step;
        self
    }

    /// Draw with the window focused.
    pub(in crate::app) fn focused(mut self) -> Self {
        self.focused = true;
        self
    }


    /// The clock the next frame will run at.
    pub(in crate::app) fn time(&self) -> f64 {
        self.time
    }

    /// One frame of `events`, drawn by `draw`.
    pub(in crate::app) fn frame(
        &mut self,
        events: Vec<egui::Event>,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) -> &[(String, egui::Rect)] {
        self.time += self.time_step;
        let output = crate::app::run_ui_test(
            &self.ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
                time: Some(self.time),
                focused: self.focused,
                events,
                ..Default::default()
            },
            |ui| draw(ui),
        );
        self.labels = output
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
        &self.labels
    }

    /// Whether any painted text on the last frame starts with `text`. A
    /// `DragValue` paints its prefix and its number as two texts, one after
    /// the other on the same line; such a pair counts as one text.
    pub(in crate::app) fn shows(&self, text: &str) -> bool {
        self.labels.iter().any(|(label, _)| label.starts_with(text))
            || self.labels.windows(2).any(|pair| {
                let ((first, a), (second, b)) = (&pair[0], &pair[1]);
                let gap = b.left() - a.right();
                (a.center().y - b.center().y).abs() < 1.0
                    && (-0.5..20.0).contains(&gap)
                    && format!("{first}{second}").starts_with(text)
            })
    }

    /// The `nth` painted text starting with `text`, once it has stopped
    /// moving. A window lays itself out unseen on its first frame, and an
    /// anchored one settles its position on the next.
    pub(in crate::app) fn find(
        &mut self,
        text: &str,
        nth: usize,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) -> egui::Rect {
        self.find_by(&|label| label.starts_with(text), text, nth, draw)
    }

    fn find_by(
        &mut self,
        matches: &dyn Fn(&str) -> bool,
        text: &str,
        nth: usize,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) -> egui::Rect {
        let located = |labels: &[(String, egui::Rect)]| {
            labels
                .iter()
                .filter(|(label, _)| matches(label))
                .nth(nth)
                .map(|(_, rect)| *rect)
        };
        let mut previous = located(&self.labels);
        for _ in 0..5 {
            let current = located(self.frame(Vec::new(), draw));
            if let Some(found) = current
                && current == previous
            {
                return found;
            }
            previous = current;
        }
        panic!("no settled `{text}` #{nth} drawn; drew {:?}", self.labels);
    }

    /// Click the `nth` painted text that is exactly `text`.
    pub(in crate::app) fn click_exact(
        &mut self,
        text: &str,
        nth: usize,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) {
        let rect = self.find_by(&|label| label == text, text, nth, draw);
        self.slide_to(rect.center(), draw);
        self.press(egui::PointerButton::Primary, draw);
    }

    /// Right-click the first painted text that is exactly `text`.
    pub(in crate::app) fn right_click_exact(&mut self, text: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
        let rect = self.find_by(&|label| label == text, text, 0, draw);
        self.slide_to(rect.center(), draw);
        self.press(egui::PointerButton::Secondary, draw);
    }

    /// Click the value widget on the row labelled exactly `label`, which a
    /// property row right-aligns against the panel's edge.
    pub(in crate::app) fn click_value_of(&mut self, label: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
        let rect = self.find_by(&|text| text == label, label, 0, draw);
        self.slide_to(egui::pos2(self.value_x, rect.center().y), draw);
        self.press(egui::PointerButton::Primary, draw);
    }

    /// Type over the value on the row labelled `label` and press Enter.
    pub(in crate::app) fn enter_value_of(
        &mut self,
        label: &str,
        text: &str,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) {
        self.click_value_of(label, draw);
        self.replace_text(text, draw);
        self.key(egui::Key::Enter, egui::Modifiers::NONE, draw);
        self.frame(Vec::new(), draw);
    }

    /// Move onto `target` over three frames.
    pub(in crate::app) fn slide_to(&mut self, target: egui::Pos2, draw: &mut dyn FnMut(&mut egui::Ui)) {
        let start = self.pointer;
        for step in 1..=3 {
            let at = start + (target - start) * (step as f32 / 3.0);
            self.pointer = at;
            self.frame(vec![egui::Event::PointerMoved(at)], draw);
        }
    }

    /// Press and release at the pointer, then draw a frame for the result.
    pub(in crate::app) fn press(
        &mut self,
        button: egui::PointerButton,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) {
        let pos = self.pointer;
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![event(true)], draw);
        self.frame(vec![event(false)], draw);
        self.frame(Vec::new(), draw);
    }

    /// Click the `nth` painted text starting with `text`.
    pub(in crate::app) fn click_nth(
        &mut self,
        text: &str,
        nth: usize,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) {
        let rect = self.find(text, nth, draw);
        self.slide_to(rect.center(), draw);
        self.press(egui::PointerButton::Primary, draw);
    }

    pub(in crate::app) fn click(&mut self, text: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
        self.click_nth(text, 0, draw);
    }

    /// Click at `pos`, which need not be on any text.
    pub(in crate::app) fn click_at(&mut self, pos: egui::Pos2, draw: &mut dyn FnMut(&mut egui::Ui)) {
        self.slide_to(pos, draw);
        self.press(egui::PointerButton::Primary, draw);
    }

    /// Type `text` into whatever has focus.
    pub(in crate::app) fn type_text(&mut self, text: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
        self.frame(vec![egui::Event::Text(text.to_owned())], draw);
    }

    pub(in crate::app) fn key(
        &mut self,
        key: egui::Key,
        modifiers: egui::Modifiers,
        draw: &mut dyn FnMut(&mut egui::Ui),
    ) {
        self.frame(
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            draw,
        );
    }

    /// Select everything in the focused text box and replace it with `text`.
    pub(in crate::app) fn replace_text(&mut self, text: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
        self.key(egui::Key::A, egui::Modifiers::COMMAND, draw);
        self.type_text(text, draw);
    }
}
