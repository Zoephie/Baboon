//! The viewports' gesture machine: one frame of pointer, key and wheel
//! input in, what the user asked for out.
//!
//! Pure, so it is driven by [`FrameInput`] (read from egui's input state
//! by [`FrameInput::read`]) and its state lives in the tab's
//! [`super::ViewportState`]. [`super::view_input`] applies the [`Gesture`]s
//! it returns to the camera and turns the rest into intents for the
//! selection and the tools.
//!
//! One machine for both tables ([`super::InputTable`]). Over an object a
//! left-drag turns it, a middle-drag or a drag with Shift moves it, and a
//! pinch zooms; its wheel is read by [`super::view_input`], which shares it
//! with the page around the view.
//!
//! The rules of a level:
//! - Look: right-drag past [`DRAG_THRESHOLD`] (under it, a right-click is
//!   the context menu); Alt/Option+left-drag; Space held (the cursor is
//!   grabbed, motion looks) unless the tool claims Space; left-drag in Look
//!   mode; middle-drag (Sapien's own).
//! - On macOS Ctrl+left-click is the secondary click.
//! - Left-click selects (Shift adds, Cmd on macOS / Ctrl elsewhere
//!   toggles); a left-drag in Select mode boxes; two clicks close together
//!   are a double-click.
//! - A Line wheel scales the speed; a Point scroll (a trackpad) dollies and
//!   strafes; a pinch or Cmd/Ctrl+scroll dollies; Alt/Option+scroll is speed.
//! - A Shift tap (down and up inside [`TAP_SECONDS`] with nothing else in
//!   between) steps the speed.

use eframe::egui::{self, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Vec2};

use super::bindings::{
    Action, DOUBLE_CLICK_DISTANCE, DOUBLE_CLICK_SECONDS, DRAG_THRESHOLD, HistoryStep, LOOK_HOLD, MOVE_BACK, MOVE_DOWN,
    MOVE_FORWARD, MOVE_KEYS, MOVE_LEFT, MOVE_RIGHT, MOVE_UP, POINTS_PER_LINE, Platform, TAP_SECONDS, action_for,
    object_action_for,
};
use super::InputTable;
use blam_sim::camera::flying_camera::FlyInput;
use crate::app::model_preview::next::host::toolbar::ToolMode;

/// A pointer button pressed or released this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonEvent {
    pub button: PointerButton,
    pub pos: Pos2,
    pub pressed: bool,
    pub modifiers: Modifiers,
}

/// A key pressed or released this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyEvent {
    pub key: Key,
    pub pressed: bool,
    pub repeat: bool,
    pub modifiers: Modifiers,
}

/// A wheel or scroll event this frame, as the platform reported it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelEvent {
    pub unit: MouseWheelUnit,
    pub delta: Vec2,
    pub source: MouseWheelSource,
    pub modifiers: Modifiers,
}

/// What the frame's events did to a Shift tap, in their order: egui's
/// per-frame `modifiers` is only where Shift ended, so a tap whose down and
/// up land in one frame would never be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftStep {
    /// Shift went (or stayed) down or up (`Event::ModifiersChanged`).
    Shift(bool),
    /// A key, button or wheel turned the tap into a chord or a boost.
    Spoil,
}

/// Whether `key` is a modifier's own key (this egui sends `Key::ShiftLeft`
/// and the rest as key events as well as the modifier change): pressing
/// Shift is not a key "used with" Shift.
pub fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

/// How the user wants scrolling over a level read (a preference): by the
/// event's unit and source, or always one way, for a mouse that reports
/// itself as a trackpad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollMeaning {
    #[default]
    Auto,
    /// Sapien's: the wheel sets the speed.
    Speed,
    Dolly,
}

/// One frame of input, as the machine reads it.
#[derive(Clone, Debug, Default)]
pub struct FrameInput {
    /// egui's time, seconds.
    pub time: f64,
    /// The frame's length, seconds (clamped to 0.1).
    pub dt: f32,
    pub pointer: Option<Pos2>,
    /// How far the pointer moved this frame, points.
    pub pointer_delta: Vec2,
    /// Unaccelerated mouse motion this frame (egui's `MouseMoved`), which
    /// keeps coming while the cursor is grabbed.
    pub raw_motion: Option<Vec2>,
    pub buttons: Vec<ButtonEvent>,
    /// Which buttons are down at the end of the frame (primary, secondary,
    /// middle, extra 1, extra 2).
    pub buttons_down: [bool; 5],
    pub keys: Vec<KeyEvent>,
    /// The keys held at the end of the frame, of those the machine reads.
    pub held: Vec<Key>,
    pub wheel: Vec<WheelEvent>,
    /// The product of this frame's pinch factors (1: none).
    pub zoom: f32,
    pub modifiers: Modifiers,
    /// The Shift changes and tap spoilers of the frame, in event order
    /// (empty for a frame built by hand: then only `modifiers` is read).
    pub shift_steps: Vec<ShiftStep>,
    /// The pointer is over the viewport and nothing covers it.
    pub over: bool,
    /// The viewport may read keys: no text field has the keyboard.
    pub keyboard_free: bool,
}

/// The keys [`FrameInput::held`] tracks.
const HELD_KEYS: &[Key] = &[Key::W, Key::S, Key::A, Key::D, Key::E, Key::R, Key::Q, Key::F, Key::Space];

fn button_index(button: PointerButton) -> usize {
    match button {
        PointerButton::Primary => 0,
        PointerButton::Secondary => 1,
        PointerButton::Middle => 2,
        PointerButton::Extra1 => 3,
        PointerButton::Extra2 => 4,
    }
}

impl FrameInput {
    /// Read a frame from egui's input. `over`: the viewport's response
    /// contains the pointer; `keyboard_free`: no text field wants keys.
    pub fn read(input: &egui::InputState, over: bool, keyboard_free: bool) -> FrameInput {
        let mut frame = FrameInput {
            time: input.time,
            dt: input.stable_dt.clamp(0.0, 0.1),
            pointer: input.pointer.latest_pos(),
            pointer_delta: input.pointer.delta(),
            zoom: 1.0,
            modifiers: input.modifiers,
            over,
            keyboard_free,
            ..FrameInput::default()
        };
        for (i, button) in
            [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
                .into_iter()
                .enumerate()
        {
            frame.buttons_down[i] = input.pointer.button_down(button);
        }
        frame.held = HELD_KEYS.iter().copied().filter(|&key| input.key_down(key)).collect();
        for event in &input.events {
            match *event {
                egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                    frame.buttons.push(ButtonEvent { button, pos, pressed, modifiers });
                    if pressed {
                        frame.shift_steps.push(ShiftStep::Spoil);
                    }
                }
                egui::Event::Key { key, pressed, repeat, modifiers, .. } => {
                    frame.keys.push(KeyEvent { key, pressed, repeat, modifiers });
                    if pressed && !is_modifier_key(key) {
                        frame.shift_steps.push(ShiftStep::Spoil);
                    }
                }
                egui::Event::ModifiersChanged(modifiers) => frame.shift_steps.push(ShiftStep::Shift(modifiers.shift)),
                egui::Event::MouseWheel { unit, delta, source, modifiers, .. } => {
                    frame.wheel.push(WheelEvent { unit, delta, source, modifiers });
                    frame.shift_steps.push(ShiftStep::Spoil);
                }
                egui::Event::MouseMoved(delta) => {
                    *frame.raw_motion.get_or_insert(Vec2::ZERO) += delta;
                }
                egui::Event::Zoom(factor) => frame.zoom *= factor,
                _ => {}
            }
        }
        frame
    }

    /// Take this frame's scroll and pinch from egui's input once the view
    /// has read them: the smoothed scroll (its tail too, over the frames
    /// after the wheel stops), the wheel events and the zoom events, so no
    /// scroll area around the view (the tag page's) scrolls, or rubber-bands
    /// on a trackpad, with what the view used.
    pub fn consume_scroll(input: &mut egui::InputState) {
        input.smooth_scroll_delta = Vec2::ZERO;
        input.events.retain(|event| !matches!(event, egui::Event::MouseWheel { .. } | egui::Event::Zoom(_)));
    }

    fn holds(&self, keys: &[Key]) -> bool {
        keys.iter().any(|key| self.held.contains(key))
    }

    fn axis(&self, plus: &[Key], minus: &[Key]) -> f32 {
        f32::from(u8::from(self.holds(plus))) - f32::from(u8::from(self.holds(minus)))
    }
}

/// What a press turned into, decided when it went down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressKind {
    /// Right button (or Ctrl+left on macOS): a click opens the menu, a drag
    /// looks.
    Secondary,
    /// Left button in Look mode: a drag looks, a click selects.
    LookMode,
    /// Alt/Option+left: a drag looks, a click does nothing.
    AltLook,
    /// Middle button: Sapien's look.
    Middle,
    /// Left button in Select mode: a drag boxes, a click selects.
    Select,
    /// Left button in a tool's mode: the tool's click or drag.
    Tool,
    /// Left button over an object: a drag turns it, or moves it while Shift
    /// is held.
    Turn,
    /// Middle button over an object: a drag moves it.
    Pan,
}

impl PressKind {
    fn looks(self) -> bool {
        matches!(self, PressKind::Secondary | PressKind::LookMode | PressKind::AltLook | PressKind::Middle)
    }
}

/// A pointer press in flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    /// The physical button, whose release ends it.
    pub button: PointerButton,
    pub kind: PressKind,
    pub origin: Pos2,
    pub modifiers: Modifiers,
    /// Past the threshold: a drag, not a click.
    pub dragging: bool,
}

/// What the wheel asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WheelAction {
    /// Scale the speed by [`super::bindings::WHEEL_SPEED_STEP`] to this power.
    Speed(f32),
    /// Points of dolly (positive: forward) and strafe (positive: right).
    Dolly { forward: f32, right: f32 },
}

/// Read one wheel event over a level.
pub fn classify_wheel(event: &WheelEvent, meaning: ScrollMeaning) -> WheelAction {
    let lines = matches!(event.unit, MouseWheelUnit::Line | MouseWheelUnit::Page);
    let points = |v: f32| if lines { v * POINTS_PER_LINE } else { v };
    let notches = |v: f32| if lines { v } else { v / POINTS_PER_LINE };
    // The content moves the way the delta points: a wheel turned away from
    // the user, or two fingers pulled down with natural scrolling, is
    // positive y, which pulls the world nearer: forward. Fingers to the
    // right pull it right: the camera goes left.
    let dolly = WheelAction::Dolly { forward: points(event.delta.y), right: -points(event.delta.x) };
    let speed = WheelAction::Speed(notches(event.delta.y + event.delta.x));
    if event.modifiers.alt {
        return speed;
    }
    if event.modifiers.command {
        return dolly;
    }
    match meaning {
        ScrollMeaning::Speed => speed,
        ScrollMeaning::Dolly => dolly,
        ScrollMeaning::Auto => match event.source {
            MouseWheelSource::Wheel => speed,
            MouseWheelSource::Trackpad | MouseWheelSource::Momentum => dolly,
            MouseWheelSource::Unknown => {
                if lines {
                    speed
                } else {
                    dolly
                }
            }
        },
    }
}

/// What one frame asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// Look by this many points of motion (x right, y down).
    Look(Vec2),
    /// Turn the object by this many points of a drag.
    Turn(Vec2),
    /// Move the object by this many points of a drag.
    Pan(Vec2),
    /// The held movement keys.
    Fly(FlyInput),
    /// A left-click (or one in a tool's mode); `double` when it closes a
    /// double-click.
    Click { pos: Pos2, modifiers: Modifiers, kind: PressKind, double: bool },
    /// A right-click (Ctrl+click on macOS).
    SecondaryClick { pos: Pos2, modifiers: Modifiers },
    /// A select or tool drag from `origin` to `pos`.
    Drag { kind: PressKind, origin: Pos2, pos: Pos2, modifiers: Modifiers, finished: bool },
    /// The select or tool drag in flight was cancelled (Esc).
    DragCancelled { kind: PressKind },
    Wheel(WheelAction),
    /// A pinch: the zoom factor (above 1 spreads).
    Pinch(f32),
    /// A Shift tap: the next speed step.
    SpeedTap,
    /// A bound key press.
    Key(Action),
    /// Grab (`true`) or release the cursor for Space look.
    GrabCursor(bool),
}

/// The machine's state, kept per tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gestures {
    pub press: Option<Press>,
    /// Space is held for look and the cursor is grabbed.
    pub space_look: bool,
    shift_down_since: Option<f64>,
    shift_spoiled: bool,
    /// The last click, for double-clicks.
    last_click: Option<(f64, Pos2)>,
}

/// What the viewport tells the machine about the frame beyond its input.
#[derive(Clone, Copy, Debug)]
pub struct Situation {
    pub table: InputTable,
    pub platform: Platform,
    pub mode: ToolMode,
    /// The active tool gives Space a meaning of its own (CE Place: create),
    /// so Space does not look.
    pub space_claimed: bool,
    pub scroll: ScrollMeaning,
}

impl Gestures {
    /// A held picture can still move the camera, but a press begun on
    /// those rows must not select or transform a replacement on release.
    pub(super) fn cancel_picking(&mut self) {
        self.last_click = None;
        if let Some(press) = &mut self.press {
            match press.kind {
                PressKind::Select | PressKind::Tool => self.press = None,
                PressKind::LookMode | PressKind::Secondary => press.kind = PressKind::AltLook,
                PressKind::AltLook | PressKind::Middle | PressKind::Turn | PressKind::Pan => {}
            }
        }
    }

    /// Whether a gesture of the viewport's own is in flight (it keeps the
    /// keyboard while it is).
    pub fn busy(&self) -> bool {
        self.press.is_some() || self.space_look
    }

    /// Run one frame.
    pub fn step(&mut self, input: &FrameInput, situation: Situation) -> Vec<Gesture> {
        let mut out = Vec::new();
        let keyboard = input.keyboard_free && (input.over || self.busy());
        self.buttons(input, situation, &mut out);
        self.motion(input, &mut out);
        if situation.table == InputTable::Object {
            if keyboard {
                object_keys(input, situation.platform, &mut out);
            }
            pinch(input, &mut out);
            return out;
        }
        if keyboard {
            self.keys(input, situation, &mut out);
        } else if self.space_look {
            // The keyboard went to a text field: let the cursor go.
            self.space_look = false;
            out.push(Gesture::GrabCursor(false));
        }
        if self.space_look && !input.holds(&[LOOK_HOLD]) {
            self.space_look = false;
            out.push(Gesture::GrabCursor(false));
        }
        if self.space_look {
            let motion = input.raw_motion.unwrap_or(input.pointer_delta);
            if motion != Vec2::ZERO {
                out.push(Gesture::Look(motion));
            }
        }
        if input.over {
            for event in &input.wheel {
                out.push(Gesture::Wheel(classify_wheel(event, situation.scroll)));
            }
        }
        pinch(input, &mut out);
        self.taps(input, keyboard, &mut out);
        if keyboard {
            // On macOS Cmd+W closes and Cmd+S saves: the app takes the
            // press, and the held letter must not fly.
            let commanding = input.modifiers.mac_cmd;
            let fly = FlyInput {
                forward: input.axis(MOVE_FORWARD, MOVE_BACK),
                right: input.axis(MOVE_RIGHT, MOVE_LEFT),
                up: input.axis(MOVE_UP, MOVE_DOWN),
                fast: input.modifiers.shift,
                turbo: input.modifiers.ctrl,
            };
            if !commanding && (fly.forward != 0.0 || fly.right != 0.0 || fly.up != 0.0) {
                out.push(Gesture::Fly(fly));
            }
        }
        out
    }

    fn buttons(&mut self, input: &FrameInput, situation: Situation, out: &mut Vec<Gesture>) {
        for event in &input.buttons {
            if event.pressed {
                self.press_down(event, input.over, situation, out);
            } else if self.press.is_some_and(|press| press.button == event.button) {
                self.release(event, input.time, out);
            }
        }
        // A press whose release never came (it went to another window).
        if let Some(press) = self.press
            && !input.buttons_down[button_index(press.button)]
        {
            if press.dragging && matches!(press.kind, PressKind::Select | PressKind::Tool) {
                out.push(Gesture::DragCancelled { kind: press.kind });
            }
            self.press = None;
        }
    }

    fn press_down(&mut self, event: &ButtonEvent, over: bool, situation: Situation, out: &mut Vec<Gesture>) {
        if !over || self.press.is_some() {
            return;
        }
        if situation.table == InputTable::Object {
            let kind = match event.button {
                PointerButton::Primary => PressKind::Turn,
                PointerButton::Middle => PressKind::Pan,
                PointerButton::Secondary | PointerButton::Extra1 | PointerButton::Extra2 => return,
            };
            self.press = Some(Press { button: event.button, kind, origin: event.pos, modifiers: event.modifiers, dragging: false });
            return;
        }
        // On macOS, Ctrl+click is the secondary click (the platform's rule).
        let mac_secondary = situation.platform == Platform::MacOs && event.modifiers.ctrl;
        let kind = match event.button {
            PointerButton::Extra1 => {
                out.push(Gesture::Key(Action::History(HistoryStep::Back)));
                return;
            }
            PointerButton::Extra2 => {
                out.push(Gesture::Key(Action::History(HistoryStep::Forward)));
                return;
            }
            PointerButton::Secondary => PressKind::Secondary,
            PointerButton::Primary if mac_secondary => PressKind::Secondary,
            PointerButton::Middle => PressKind::Middle,
            PointerButton::Primary if event.modifiers.alt => PressKind::AltLook,
            PointerButton::Primary => match situation.mode {
                ToolMode::Look => PressKind::LookMode,
                ToolMode::Select => PressKind::Select,
                ToolMode::Move | ToolMode::Rotate | ToolMode::Scale | ToolMode::Place | ToolMode::Paint | ToolMode::Ruler => PressKind::Tool,
            },
        };
        self.press = Some(Press {
            button: event.button,
            kind,
            origin: event.pos,
            modifiers: event.modifiers,
            // Sapien's middle button looks at once.
            dragging: kind == PressKind::Middle,
        });
    }

    fn release(&mut self, event: &ButtonEvent, time: f64, out: &mut Vec<Gesture>) {
        let Some(press) = self.press.take() else { return };
        let dragging = press.dragging || (event.pos - press.origin).length() > DRAG_THRESHOLD;
        if dragging {
            if matches!(press.kind, PressKind::Select | PressKind::Tool) {
                out.push(Gesture::Drag { kind: press.kind, origin: press.origin, pos: event.pos, modifiers: press.modifiers, finished: true });
            }
            return;
        }
        match press.kind {
            PressKind::Secondary => out.push(Gesture::SecondaryClick { pos: event.pos, modifiers: press.modifiers }),
            PressKind::LookMode | PressKind::Select | PressKind::Tool => {
                let double = self.last_click.is_some_and(|(at, pos)| {
                    time - at <= DOUBLE_CLICK_SECONDS && (pos - event.pos).length() <= DOUBLE_CLICK_DISTANCE
                });
                // A double-click's second click does not start a third.
                self.last_click = if double { None } else { Some((time, event.pos)) };
                out.push(Gesture::Click { pos: event.pos, modifiers: press.modifiers, kind: press.kind, double });
            }
            PressKind::AltLook | PressKind::Middle | PressKind::Turn | PressKind::Pan => {}
        }
    }

    fn motion(&mut self, input: &FrameInput, out: &mut Vec<Gesture>) {
        let Some(press) = self.press.as_mut() else { return };
        let Some(pos) = input.pointer else { return };
        if !press.dragging && (pos - press.origin).length() > DRAG_THRESHOLD {
            press.dragging = true;
        }
        if !press.dragging {
            return;
        }
        if press.kind.looks() {
            if input.pointer_delta != Vec2::ZERO {
                out.push(Gesture::Look(input.pointer_delta));
            }
        } else if matches!(press.kind, PressKind::Turn | PressKind::Pan) {
            if input.pointer_delta != Vec2::ZERO {
                // Shift may be pressed or let go in the middle of a drag.
                let moves = press.kind == PressKind::Pan || input.modifiers.shift;
                out.push(if moves { Gesture::Pan(input.pointer_delta) } else { Gesture::Turn(input.pointer_delta) });
            }
        } else if input.pointer_delta != Vec2::ZERO || !input.buttons.is_empty() {
            out.push(Gesture::Drag { kind: press.kind, origin: press.origin, pos, modifiers: press.modifiers, finished: false });
        }
    }

    fn keys(&mut self, input: &FrameInput, situation: Situation, out: &mut Vec<Gesture>) {
        for event in &input.keys {
            if !event.pressed || is_modifier_key(event.key) {
                continue;
            }
            if event.key == LOOK_HOLD {
                if !event.repeat && !situation.space_claimed && !self.space_look && self.press.is_none() {
                    self.space_look = true;
                    out.push(Gesture::GrabCursor(true));
                }
                continue;
            }
            if event.key == Key::Escape
                && !event.repeat
                && let Some(press) = self.press.take()
            {
                if press.dragging && matches!(press.kind, PressKind::Select | PressKind::Tool) {
                    out.push(Gesture::DragCancelled { kind: press.kind });
                }
                continue;
            }
            // Brackets repeat while held, as a slider would; the rest act once.
            let repeats = matches!(event.key, Key::OpenBracket | Key::CloseBracket);
            if event.repeat && !repeats {
                continue;
            }
            if let Some(action) = action_for(event.key, event.modifiers, situation.platform) {
                out.push(Gesture::Key(action));
            }
        }
    }

    /// A Shift tap: down and up inside [`TAP_SECONDS`] with no key, button,
    /// wheel or movement between, read from the frame's events in order (a
    /// tap whose down and up land in one frame is still a tap), then from
    /// where the frame's modifiers ended.
    fn taps(&mut self, input: &FrameInput, keyboard: bool, out: &mut Vec<Gesture>) {
        if !keyboard {
            // The keyboard went elsewhere: no tap from what it did there.
            self.shift_down_since = None;
            return;
        }
        let moving = MOVE_KEYS.iter().any(|&key| input.held.contains(&key));
        // A frame built by hand has no event order: its spoilers are the
        // frame's presses (the frame Shift went down in may hold them).
        let unordered_spoiler = input.shift_steps.is_empty()
            && (input.buttons.iter().any(|event| event.pressed)
                || !input.wheel.is_empty()
                || input.keys.iter().any(|event| event.pressed && !is_modifier_key(event.key)));
        let steps = input.shift_steps.iter().copied().chain(std::iter::once(ShiftStep::Shift(input.modifiers.shift)));
        for step in steps {
            match (step, self.shift_down_since) {
                (ShiftStep::Shift(true), None) => {
                    self.shift_down_since = Some(input.time);
                    self.shift_spoiled = moving || unordered_spoiler;
                }
                (ShiftStep::Shift(false), Some(since)) => {
                    self.shift_down_since = None;
                    if !self.shift_spoiled && input.time - since <= TAP_SECONDS {
                        out.push(Gesture::SpeedTap);
                    }
                }
                (ShiftStep::Spoil, Some(_)) => self.shift_spoiled = true,
                _ => {}
            }
        }
        if moving || unordered_spoiler {
            // Shift held while flying is the ×4 boost, not a tap.
            self.shift_spoiled = true;
        }
    }
}

/// A pinch over the view: only the platform's own, read from its events.
/// egui's `zoom_delta` also holds Cmd or Ctrl with the wheel, which both
/// tables read as a wheel already.
fn pinch(input: &FrameInput, out: &mut Vec<Gesture>) {
    if input.over && input.zoom != 1.0 && input.zoom > 0.0 {
        out.push(Gesture::Pinch(input.zoom));
    }
}

/// The keys an object's view answers.
fn object_keys(input: &FrameInput, platform: Platform, out: &mut Vec<Gesture>) {
    for event in input.keys.iter().filter(|event| event.pressed && !event.repeat) {
        if let Some(action) = object_action_for(event.key, event.modifiers, platform) {
            out.push(Gesture::Key(action));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn situation() -> Situation {
        Situation { table: InputTable::Level, platform: Platform::Other, mode: ToolMode::Select, space_claimed: false, scroll: ScrollMeaning::Auto }
    }

    fn frame(time: f64) -> FrameInput {
        FrameInput { time, dt: 1.0 / 60.0, pointer: Some(Pos2::new(100.0, 100.0)), zoom: 1.0, over: true, keyboard_free: true, ..FrameInput::default() }
    }

    fn wheel(unit: MouseWheelUnit, source: MouseWheelSource, delta: Vec2, modifiers: Modifiers) -> WheelEvent {
        WheelEvent { unit, delta, source, modifiers }
    }

    #[test]
    fn wheel_units_split_speed_from_dolly() {
        let up = Vec2::new(0.0, 1.0);
        let none = Modifiers::NONE;
        assert_eq!(classify_wheel(&wheel(MouseWheelUnit::Line, MouseWheelSource::Unknown, up, none), ScrollMeaning::Auto), WheelAction::Speed(1.0));
        assert_eq!(
            classify_wheel(&wheel(MouseWheelUnit::Point, MouseWheelSource::Unknown, up, none), ScrollMeaning::Auto),
            WheelAction::Dolly { forward: 1.0, right: -0.0 }
        );
        // macOS says which is which, whatever the unit.
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Point, MouseWheelSource::Wheel, up, none), ScrollMeaning::Auto), WheelAction::Speed(_)));
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Line, MouseWheelSource::Trackpad, up, none), ScrollMeaning::Auto), WheelAction::Dolly { .. }));
        // Option/Alt+scroll is speed; Cmd/Ctrl+scroll dollies.
        let alt = Modifiers { alt: true, ..none };
        let command = Modifiers { command: true, ctrl: true, ..none };
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Point, MouseWheelSource::Trackpad, up, alt), ScrollMeaning::Auto), WheelAction::Speed(_)));
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Line, MouseWheelSource::Wheel, up, command), ScrollMeaning::Auto), WheelAction::Dolly { .. }));
        // The preference overrides the detection.
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Point, MouseWheelSource::Trackpad, up, none), ScrollMeaning::Speed), WheelAction::Speed(_)));
        assert!(matches!(classify_wheel(&wheel(MouseWheelUnit::Line, MouseWheelSource::Wheel, up, none), ScrollMeaning::Dolly), WheelAction::Dolly { .. }));
    }

    #[test]
    fn a_shift_held_too_long_or_used_is_no_tap() {
        let mut gestures = Gestures::default();
        let shift = Modifiers { shift: true, ..Modifiers::NONE };
        let mut down = frame(0.0);
        down.modifiers = shift;
        gestures.step(&down, situation());
        let up = frame(0.4);
        assert!(!gestures.step(&up, situation()).contains(&Gesture::SpeedTap), "held 0.4 s");
        // Shift with a movement key between is a boost, not a tap.
        let mut down = frame(1.0);
        down.modifiers = shift;
        gestures.step(&down, situation());
        let mut moving = frame(1.05);
        moving.modifiers = shift;
        moving.held = vec![Key::W];
        gestures.step(&moving, situation());
        assert!(!gestures.step(&frame(1.1), situation()).contains(&Gesture::SpeedTap));
        // Control: a quick clean tap is one.
        let mut down = frame(2.0);
        down.modifiers = shift;
        gestures.step(&down, situation());
        assert!(gestures.step(&frame(2.1), situation()).contains(&Gesture::SpeedTap));
    }

    #[test]
    fn an_f_tap_only_flies_down() {
        // A quick F is a short descent, never a jump to the selection (the
        // user sank through a floor in short taps and was thrown about).
        let mut gestures = Gestures::default();
        let key = |pressed| KeyEvent { key: Key::F, pressed, repeat: false, modifiers: Modifiers::NONE };
        let mut press = frame(0.0);
        press.keys = vec![key(true)];
        press.held = vec![Key::F];
        let out = gestures.step(&press, situation());
        assert!(out.iter().any(|g| matches!(g, Gesture::Fly(f) if f.up < 0.0)), "F is down while held");
        let mut release = frame(0.1);
        release.keys = vec![key(false)];
        let out = gestures.step(&release, situation());
        assert!(!out.iter().any(|g| matches!(g, Gesture::Key(_))), "{out:?}");
        // Control: G is the frame key.
        let mut press = frame(1.0);
        press.keys = vec![KeyEvent { key: Key::G, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        assert!(gestures.step(&press, situation()).contains(&Gesture::Key(Action::FrameSelection)));
    }

    #[test]
    fn a_press_on_a_held_picture_cannot_pick_or_edit_its_replacement() {
        let at = Pos2::new(100.0, 100.0);
        for (mode, button) in [
            (ToolMode::Look, PointerButton::Primary), (ToolMode::Select, PointerButton::Primary),
            (ToolMode::Move, PointerButton::Primary), (ToolMode::Select, PointerButton::Secondary),
        ] {
            let situation = Situation { mode, ..situation() };
            let event = |pressed| ButtonEvent { button, pos: at, pressed, modifiers: Modifiers::NONE };
            let mut down = frame(0.0);
            down.buttons = vec![event(true)];
            down.buttons_down[button_index(button)] = true;
            let mut up = frame(0.05);
            up.buttons = vec![event(false)];
            let mut held = Gestures::default();
            held.step(&down, situation);
            let mut active = held.clone();
            assert!(matches!(active.step(&up, situation).as_slice(), [Gesture::Click { .. } | Gesture::SecondaryClick { .. }]));
            held.cancel_picking();
            let mut drag = held.clone();
            assert!(held.step(&up, situation).is_empty());
            assert!(!held.busy());
            let delta = Vec2::new(20.0, 0.0);
            let motion = FrameInput { pointer_delta: delta, pointer: Some(at + delta), buttons: Vec::new(), ..down };
            let out = drag.step(&motion, situation);
            if mode == ToolMode::Look || button == PointerButton::Secondary {
                assert_eq!(out, [Gesture::Look(delta)], "camera movement stays available");
            } else {
                assert!(out.is_empty(), "a box or tool drag cannot start on stale rows");
            }
        }
    }

    /// Over an object a drag turns it, Shift or the middle button moves it,
    /// Shift counting while the drag lasts, and no click, look or flight
    /// comes of it.
    #[test]
    fn an_object_turns_and_moves_and_never_flies() {
        let situation = Situation { table: InputTable::Object, ..situation() };
        let shift = Modifiers { shift: true, ..Modifiers::NONE };
        let delta = Vec2::new(12.0, -3.0);
        for (button, modifiers, expected) in [
            (PointerButton::Primary, Modifiers::NONE, Some(Gesture::Turn(delta))),
            (PointerButton::Primary, shift, Some(Gesture::Pan(delta))),
            (PointerButton::Middle, Modifiers::NONE, Some(Gesture::Pan(delta))),
            (PointerButton::Secondary, Modifiers::NONE, None),
        ] {
            let mut gestures = Gestures::default();
            let mut press = frame(0.0);
            press.buttons = vec![ButtonEvent { button, pos: Pos2::new(100.0, 100.0), pressed: true, modifiers: Modifiers::NONE }];
            press.buttons_down[button_index(button)] = true;
            press.held = vec![Key::W, Key::Space];
            press.keys = vec![KeyEvent { key: Key::Space, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
            assert!(gestures.step(&press, situation).is_empty(), "{button:?}");
            let mut moved = frame(0.05);
            moved.buttons_down[button_index(button)] = true;
            moved.pointer = Some(Pos2::new(112.0, 97.0));
            moved.pointer_delta = delta;
            moved.modifiers = modifiers;
            assert_eq!(gestures.step(&moved, situation), expected.into_iter().collect::<Vec<_>>(), "{button:?} {modifiers:?}");
        }
    }

    #[test]
    fn a_drag_past_the_threshold_boxes_and_under_it_clicks() {
        let mut gestures = Gestures::default();
        let button = |pressed, pos| ButtonEvent { button: PointerButton::Primary, pos, pressed, modifiers: Modifiers::NONE };
        let mut press = frame(0.0);
        press.buttons = vec![button(true, Pos2::new(100.0, 100.0))];
        press.buttons_down[0] = true;
        gestures.step(&press, situation());
        let mut release = frame(0.05);
        release.buttons = vec![button(false, Pos2::new(103.0, 100.0))];
        let out = gestures.step(&release, situation());
        assert!(matches!(out.as_slice(), [Gesture::Click { double: false, kind: PressKind::Select, .. }]), "{out:?}");
        let mut press = frame(1.0);
        press.buttons = vec![button(true, Pos2::new(100.0, 100.0))];
        press.buttons_down[0] = true;
        gestures.step(&press, situation());
        let mut moved = frame(1.05);
        moved.pointer = Some(Pos2::new(140.0, 130.0));
        moved.pointer_delta = Vec2::new(40.0, 30.0);
        moved.buttons_down[0] = true;
        assert!(matches!(gestures.step(&moved, situation()).as_slice(), [Gesture::Drag { finished: false, .. }]));
        let mut release = frame(1.1);
        release.pointer = Some(Pos2::new(140.0, 130.0));
        release.buttons = vec![button(false, Pos2::new(140.0, 130.0))];
        assert!(matches!(gestures.step(&release, situation()).as_slice(), [Gesture::Drag { finished: true, .. }]));
    }
}
