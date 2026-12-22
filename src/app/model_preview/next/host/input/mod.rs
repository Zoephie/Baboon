//! The input of a preview's viewport, for a level and for an object alike:
//! [`view_input`] reads one frame's pointer, wheel, pinch and keys, moves the
//! camera, draws what belongs to the view (context menu, Snap Camera, the
//! bindings overlay), and hands what the selection and the tools must do back
//! as [`Intent`]s.
//!
//! One gesture machine ([`gestures`]) and two tables of bindings
//! ([`bindings`], [`InputTable`]). A level is laptop first: every camera
//! action works with a one-button pointer or a trackpad and the keyboard,
//! with Sapien's bindings kept where they need no middle button and no wheel.
//! Look is a right-drag, an Option/Alt+drag, Space held, a drag in Look mode
//! or a middle-drag; W/A/S/D move, E/R up, Q/F down, Ctrl x10, Shift x4; a
//! Shift tap, `[` / `]` or the wheel set the speed; a trackpad scroll or a
//! pinch dollies; a right-click is the context menu; a click selects and a
//! drag on empty space boxes; a double-click flies to the point; G goes to
//! the selection; Cmd/Ctrl+G snaps the camera to a typed point; `?` lists it
//! all. An object turns under a drag, moves under a middle-drag or a drag
//! with Shift, and zooms to the pointer.
//!
//! What a tab keeps between frames is its [`ViewportState`]; what outlives
//! the session is [`ViewportPrefs`]. Nothing here animates by itself, so an
//! idle view asks for no frames; a held movement key asks for the next one.

pub mod bindings;
pub mod gestures;

use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::camera::flying_camera::{FlyingCamera, STAND_OFF_DISTANCE};
use blam_sim::camera::orbiting_camera::{MAX_ORBIT_SCALE, OrbitingCamera, WIDEST_ORBIT_VIEW, unrotate_view_vector};
use blam_sim::game::game_rules::GameRules;
use blam_tags::game::GameId;
use blam_tags::math::RealRectangle2d;
use blam_tags::math::real_math::{length, minus};
use eframe::egui;

pub use bindings::{Action, HistoryStep, Platform};
pub use gestures::{Gestures, ScrollMeaning};

use super::readouts::{camera_text, pointer_text, speed_value};
use super::state::host;
use super::toolbar::ToolMode;
use super::view::Eye;
use super::viewport::{go_to_focus, open_snap, toggle_orbit};
use crate::app::model_preview::next::camera::bookmarks::Bookmarks;
use crate::app::model_preview::next::camera::{Focus, ViewCamera, least_depth_radius};
use crate::app::model_preview::next::editor::selection::ClickModifier;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::ui_kit::button_icons::{close_menu, menu_config, shortcut_menu_button};
use crate::app::ui_kit::pace::{Pace, pace};
use crate::app::ui_kit::wheel::{viewport_wheel_zoom, zoom_speed};
use bindings::{
    DOLLY_POINTS_PER_SECOND, HELP_ROWS, KEY_BINDINGS, LOOK_RADIANS_PER_POINT, MOVE_KEYS, OBJECT_HELP_ROWS, OBJECT_PITCH_LIMIT,
    PINCH_SECONDS, SPEED_MAX, SPEED_MIN, TURN_RADIANS_PER_POINT, WHEEL_SPEED_STEP, ZOOM_POINTS_PER_E_FOLD, help_text, speed_steps,
};
use gestures::{FrameInput, Gesture, PressKind, Situation, WheelAction};

/// Which habits a view follows: a model viewer's, or Sapien's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputTable {
    Object,
    Level,
}

/// What a right-click on a level's geometry does (a preference).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightClick {
    /// The context menu (Baboon's default; a laptop needs a menu where
    /// Sapien uses keys).
    #[default]
    Menu,
    /// Sapien's create on right-click (CE, H3+); Shift+right-click then
    /// opens the menu.
    Create,
}

/// The tool's own meaning for Space, which then does not look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceClaim {
    /// CE Place: create at the cursor.
    CePlace,
}

impl SpaceClaim {
    /// The hint over the view for it.
    pub fn hint(self) -> &'static str {
        match self {
            SpaceClaim::CePlace => "Space creates at the cursor (look: right-drag or Option/Alt+drag)",
        }
    }
}

/// The selection change a click with `modifiers` makes (H3+ Sapien: Shift
/// adds, the command key toggles: Cmd on macOS, Ctrl elsewhere; on macOS a
/// Ctrl+click never gets here, it is the secondary click).
pub fn click_modifier(modifiers: egui::Modifiers) -> ClickModifier {
    ClickModifier::from_keys(modifiers.shift, modifiers.command, false)
}

/// What a ray from the pointer hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// The surface point hit.
    pub point: [f32; 3],
    /// The origin of the placed object hit, if it was one (a double-click
    /// on an object goes to it, as H2's create tool focuses it).
    pub object: Option<[f32; 3]>,
}

/// The camera's speed: a multiplier of the level's base (the speed its first
/// camera came with, world units a second), as Sapien's "Camera Speed: Nx".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    pub base: f32,
    pub multiplier: f32,
    /// The speed the camera was left with, and the base it was made from. A
    /// camera that comes with another speed is another level's.
    left: Option<(f32, f32)>,
    /// The same of the camera before this one: a cancelled zone switch brings
    /// it back.
    before: Option<(f32, f32)>,
    /// The saved multiplier as this view last saw it: another one was set
    /// elsewhere, and counts here too.
    saved: Option<f32>,
}

impl Default for Speed {
    fn default() -> Self {
        Speed { base: 1.0, multiplier: 1.0, left: None, before: None, saved: None }
    }
}

impl Speed {
    /// Take the base from a camera that is new here, and the multiplier when
    /// it was set elsewhere; the multiplier stays across loads, as Sapien
    /// keeps it across zone-set switches. Whether the camera is new.
    fn sync(&mut self, camera_speed: f32, saved: f32) -> bool {
        let new = self.left.is_none_or(|(speed, _)| speed != camera_speed);
        if new {
            let known = self.before.filter(|(speed, _)| *speed == camera_speed);
            self.before = self.left;
            self.base = match known {
                Some((_, base)) => base,
                None if camera_speed > 0.0 => camera_speed,
                None => 1.0,
            };
        }
        if self.saved != Some(saved) {
            self.set(saved);
        }
        new
    }

    /// Leave the camera and the saved setting with this speed.
    fn leave(&mut self, camera_speed: &mut f32, saved: &mut f32) {
        *camera_speed = self.units_per_second();
        self.left = Some((*camera_speed, self.base));
        *saved = self.multiplier;
        self.saved = Some(self.multiplier);
    }

    /// World units a second.
    pub fn units_per_second(&self) -> f32 {
        self.base * self.multiplier
    }

    fn set(&mut self, multiplier: f32) {
        self.multiplier = multiplier.clamp(SPEED_MIN, SPEED_MAX);
    }

    /// The next step of `steps` above the multiplier, wrapping to the first
    /// (a Shift tap).
    pub fn cycle(&mut self, steps: &[f32]) {
        let next = steps.iter().copied().find(|&step| step > self.multiplier * 1.0001).or_else(|| steps.first().copied());
        if let Some(next) = next {
            self.set(next);
        }
    }

    /// One step of `steps` up (`]`), staying at the top.
    pub fn step_up(&mut self, steps: &[f32]) {
        if let Some(next) = steps.iter().copied().find(|&step| step > self.multiplier * 1.0001) {
            self.set(next);
        }
    }

    /// One step of `steps` down (`[`), staying at the bottom.
    pub fn step_down(&mut self, steps: &[f32]) {
        if let Some(next) = steps.iter().copied().rev().find(|&step| step < self.multiplier / 1.0001) {
            self.set(next);
        }
    }

    /// Scale by [`WHEEL_SPEED_STEP`] to the power `notches` (a wheel).
    pub fn scale(&mut self, notches: f32) {
        self.set(self.multiplier * WHEEL_SPEED_STEP.powf(notches));
    }

    /// Set the multiplier from the slider.
    pub fn set_multiplier(&mut self, multiplier: f32) {
        self.set(multiplier);
    }
}

/// What the viewport asks of the selection and the tools this frame.
#[allow(dead_code, reason = "not every tool reads every field")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Intent {
    /// Pick at `ndc` and change the selection by `op`.
    Select { pos: egui::Pos2, ndc: [f32; 2], op: ClickModifier },
    /// A rubber band from the press to the pointer (screen points), in
    /// flight or `finished`; the editor selects every element whose screen
    /// box is inside on finish.
    BoxSelect { rect: egui::Rect, op: ClickModifier, finished: bool },
    /// The rubber band was cancelled (Esc): the selection stays as it was.
    BoxCancelled,
    /// A click in a tool's mode (Move, Rotate, Scale, Place, Paint, Ruler).
    ToolClick { mode: ToolMode, pos: egui::Pos2, ndc: [f32; 2], modifiers: egui::Modifiers },
    /// A drag in a tool's mode.
    ToolDrag { mode: ToolMode, origin: egui::Pos2, pos: egui::Pos2, modifiers: egui::Modifiers, finished: bool },
    /// The tool's drag was cancelled (Esc).
    ToolCancelled { mode: ToolMode },
    /// Create the current palette type at `ndc` (the right-click
    /// preference, or the menu's "Create here").
    CreateAt { pos: egui::Pos2, ndc: [f32; 2] },
    History(HistoryStep),
    /// Esc with no drag in flight.
    ClearSelection,
}

/// Where the context menu was opened.
#[allow(dead_code, reason = "not every menu item reads every field")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuTarget {
    pub pos: egui::Pos2,
    pub ndc: [f32; 2],
    pub hit: Option<Probe>,
}

/// What adds items to a level's context menu, called inside the open menu.
pub type MenuItems<'a> = dyn FnMut(&mut egui::Ui, &MenuTarget) + 'a;

/// What the page hands [`view_input`] each frame.
pub struct ViewInputCx<'a> {
    pub game: Option<GameId>,
    /// The active tool's own meaning for Space, if it has one.
    pub space_claim: Option<SpaceClaim>,
    /// Of a level: where the selection is (`None`: nothing selected), for Go
    /// To, orbit and Snap Camera. Of an object: the sphere that holds it as
    /// it is posed now, which the depth of its picture must hold too.
    pub focus: Option<Focus>,
    /// First surface or marker on a ray (origin, unit direction). Called at
    /// most once per pointer move, and for a double-click or a right-click.
    pub probe: &'a mut dyn FnMut([f32; 3], [f32; 3]) -> Option<Probe>,
    /// Items the page adds under the camera's in the context menu.
    pub menu_items: Option<&'a mut MenuItems<'a>>,
}

/// What one tab's viewport keeps between frames, one for its level and one
/// for its object. Panes that show the same content share it: the pane under
/// the pointer reads the input, and keeps it while a gesture or its menu
/// lasts.
#[derive(Clone, Debug, Default)]
pub struct ViewportState {
    pub gestures: Gestures,
    /// What the left mouse button does over a level. The page sets it from
    /// its toolbar before [`view_input`].
    pub mode: ToolMode,
    /// The key presses that act on the page, not on the view: a tool mode,
    /// the zone-set picker, Edit Types, the encounter labels. The page takes
    /// them after [`view_input`].
    pub actions: Vec<Action>,
    /// Lines for the page's log, taken with [`Self::actions`].
    pub said: Vec<String>,
    pub speed: Speed,
    /// Orbiting the selection: its pivot (followed each frame while the
    /// selection lasts).
    pub orbit: Option<[f32; 3]>,
    /// The selection's focus as the view last saw it, for the Camera card
    /// and the menus.
    pub focus: Option<Focus>,
    /// The world point under the pointer, from the last pointer move.
    pub pointer_world: Option<[f32; 3]>,
    /// Where the pointer was when it was last probed.
    probed_at: Option<egui::Pos2>,
    /// The context menu's target while it is open.
    pub menu: Option<MenuTarget>,
    /// Snap Camera's fields while it is open.
    pub snap: Option<[f32; 3]>,
    pub help: bool,
    pub bookmarks: Bookmarks,
    /// The app frame whose input was last read (a discarded pass that runs
    /// again must not fly twice).
    pub last_frame: Option<u64>,
    /// The pane that read it.
    pane: Option<ViewId>,
    /// The camera is flying: it flew on a frame since which one of the
    /// movement keys has stayed held (the pointer may have left the view).
    pub flying: bool,
    /// The level's horizontal field of view in degrees, set in the Camera
    /// card; `None` is the camera's own: the game's, or a camera point's.
    pub fov_degrees: Option<f32>,
    /// [`Self::fov_degrees`] as the camera last got it.
    fov_given: Option<f32>,
}

impl ViewportState {
    /// Whether `pane` reads this app frame's input, and whether it has not
    /// yet. `over`: the pointer is over the pane.
    fn turn_of(&mut self, pane: ViewId, over: bool, frame: u64) -> Option<bool> {
        let held = self.gestures.busy() || self.menu.is_some();
        let mine = match self.pane {
            None => true,
            Some(owner) if owner == pane => true,
            // Another pane's, until that one is gone or lets go of it.
            Some(_) => self.last_frame.is_none_or(|last| last + 1 < frame) || (over && !held),
        };
        if !mine {
            return None;
        }
        let fresh = self.last_frame != Some(frame) || self.pane != Some(pane);
        if self.pane != Some(pane) {
            self.pane = Some(pane);
            self.probed_at = None;
        }
        self.last_frame = Some(frame);
        Some(fresh)
    }

    /// Give the camera the Camera card's field of view when it changed, or
    /// when the camera is `new` here. A camera that came with its own (a
    /// Halo CE camera point) keeps it as long as the card has none.
    fn give_field_of_view(&mut self, camera: &mut FlyingCamera, own: f32, new: bool) {
        if self.fov_degrees != self.fov_given || (new && self.fov_degrees.is_some()) {
            camera.field_of_view = self.fov_degrees.unwrap_or(own);
            self.fov_given = self.fov_degrees;
        }
    }
}

/// Drop the old picture's hit, including a press whose release could
/// otherwise arrive after a replacement has already been presented.
pub fn cancel_picking(state: &mut ViewportState) {
    state.gestures.cancel_picking();
    state.menu = None;
    state.probed_at = None;
    state.pointer_world = None;
}

/// The number of this app frame, one for all windows; egui's own where no
/// renderer is installed.
fn app_frame(ctx: &egui::Context) -> u64 {
    host(ctx).map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame())
}

/// The app frame on which a viewport was last flying, for
/// [`claims_shortcut`].
#[derive(Clone, Copy, Debug, Default)]
struct FlyingClaim(u64);

fn flying_claim_id() -> egui::Id {
    egui::Id::unique("scenario-viewport-flying")
}

/// Record that a viewport is flying this frame (a movement key it flew with
/// is still held).
fn claim_flight(ctx: &egui::Context) {
    // Read before the memory lock (a context call inside it deadlocks).
    let frame = app_frame(ctx);
    ctx.data_mut(|data| data.insert_temp(flying_claim_id(), FlyingClaim(frame)));
}

/// Whether the app's shortcut for `key` must stand down while `modifiers`
/// (the modifiers held now, not the shortcut's pattern) are down, because a
/// scenario viewport is flying (Ctrl is Sapien's x10 boost): on Windows and
/// Linux Ctrl+W closes the tab and Ctrl+S saves, and a key repeat of the W
/// being flown with, once Ctrl is down, would close the tab. Only the
/// movement keys, only with Ctrl as the command, only while the viewport
/// was flying on the previous frame: from the frame it flew (boosted or
/// not) until every movement key is let go, the pointer on the view or
/// not. Ctrl+W from rest still closes. The app's shortcut table, which runs
/// before the view each frame, consults it.
pub fn claims_shortcut(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> bool {
    if !modifiers.ctrl || modifiers.mac_cmd || !MOVE_KEYS.contains(&key) {
        return false;
    }
    let frame = app_frame(ctx);
    ctx.data(|data| data.get_temp::<FlyingClaim>(flying_claim_id())).is_some_and(|FlyingClaim(at)| at + 1 >= frame)
}

/// Whether a widget other than the view (`view`) holds the pointer's drag.
/// A floating window's resize grab reaches a few points past its edge, over
/// the view: egui gives that press to the window, so the camera must not
/// take it too (it looked and moved while the window was being resized).
fn dragging_something_else(ctx: &egui::Context, view: egui::Id) -> bool {
    ctx.dragged_id().is_some_and(|id| id != view)
}

/// A level takes the keys while the pointer is over it, as Sapien's view
/// does: a widget elsewhere that kept the focus (the browser row the tag was
/// opened from, which egui lets go of only on a click, never on a look drag)
/// gives it up. A text field keeps it, until a press in the view.
fn take_the_keyboard(ctx: &egui::Context) {
    let Some(focused) = ctx.memory(|memory| memory.focused()) else { return };
    let pressed = ctx.input(|input| input.pointer.any_pressed());
    if pressed || !ctx.text_edit_focused() {
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
    }
}

/// `pos` in `rect` as viewport NDC (−1..1, y up).
fn ndc_of(pos: egui::Pos2, rect: egui::Rect) -> [f32; 2] {
    let x = (pos.x - rect.min.x) / rect.width().max(1.0) * 2.0 - 1.0;
    let y = 1.0 - (pos.y - rect.min.y) / rect.height().max(1.0) * 2.0;
    [x, y]
}

/// One frame of one view, read.
struct Pass<'a> {
    ctx: &'a egui::Context,
    response: &'a egui::Response,
    eye: &'a Eye<'a>,
    input: FrameInput,
    gestures: Vec<Gesture>,
    /// The first pass of this app frame.
    fresh: bool,
    over: bool,
}

/// Reads one frame's pointer, wheel, pinch and keys for either table.
/// Pinch zooms an object and dollies through a level at its speed; Cmd or
/// Ctrl with the wheel is not counted twice.
///
/// `eye` is the view the pane shows, `response` its rect's (a click and a
/// drag). `state` is the content's own: one for the tab's level, one for its
/// object. A page whose own handle holds the pointer (a joint, a placement's
/// axis) does not call this for the frame, or takes the press from
/// `state.gestures`. A camera of the other kind than `table` stays as it is.
#[allow(clippy::too_many_arguments)]
pub fn view_input(
    ui: &egui::Ui,
    response: &egui::Response,
    eye: &Eye<'_>,
    table: InputTable,
    camera: &mut ViewCamera,
    state: &mut ViewportState,
    prefs: &mut ViewportPrefs,
    input: &mut ViewInputCx<'_>,
) -> Vec<Intent> {
    let ctx = ui.ctx();
    state.focus = input.focus;
    let over = (response.contains_pointer() || response.hovered()) && !dragging_something_else(ctx, response.id);
    let Some(fresh) = state.turn_of(eye.pane.id, over, app_frame(ctx)) else { return Vec::new() };
    // A level's letters fly, so no other widget may keep the keyboard; an
    // object answers two keys, which no widget but a text field wants.
    let keyboard_free = match table {
        InputTable::Level => {
            if over {
                take_the_keyboard(ctx);
            }
            !ctx.egui_wants_keyboard_input()
        }
        InputTable::Object => !ctx.text_edit_focused(),
    };
    let frame = ui.input(|input| FrameInput::read(input, over, keyboard_free));
    let situation = Situation {
        table,
        platform: Platform::current(),
        mode: state.mode,
        space_claimed: input.space_claim.is_some(),
        scroll: prefs.scroll,
    };
    let gestures = if fresh { state.gestures.step(&frame, situation) } else { Vec::new() };
    let pass = Pass { ctx, response, eye, input: frame, gestures, fresh, over };
    let intents = match (table, camera) {
        (InputTable::Object, ViewCamera::Orbit(camera)) => {
            let wheel = viewport_wheel_zoom(ui, response);
            if over {
                ui.input_mut(|input| input.events.retain(|event| !matches!(event, egui::Event::Zoom(_))));
            }
            turn_object(&pass, wheel, camera, state, prefs, input.focus);
            Vec::new()
        }
        (InputTable::Level, ViewCamera::Fly(camera)) => {
            // The view takes every scroll and pinch over it (dolly, strafe,
            // speed): the page around it must not scroll with them.
            if over {
                ui.input_mut(FrameInput::consume_scroll);
            }
            fly_level(&pass, camera, state, prefs, input)
        }
        (InputTable::Object, ViewCamera::Fly(_)) | (InputTable::Level, ViewCamera::Orbit(_)) => Vec::new(),
    };
    if state.help {
        state.help = draw_help(&pass, table);
    }
    intents
}

/// A model viewer's habits: a drag turns the object, a middle-drag or a drag
/// with Shift moves it, the wheel (`wheel`: its travel in points) and a pinch
/// zoom to the pointer. `held` is the sphere the object fills.
fn turn_object(pass: &Pass<'_>, wheel: Option<f32>, camera: &mut OrbitingCamera, state: &mut ViewportState, prefs: &ViewportPrefs, held: Option<Focus>) {
    let rect = pass.eye.pane.rect;
    camera.viewport = RealRectangle2d { x0: rect.min.x, x1: rect.max.x, y0: rect.min.y, y1: rect.max.y };
    camera.perspective = prefs.perspective;
    let from = camera.center;
    for gesture in &pass.gestures {
        match *gesture {
            Gesture::Turn(delta) => {
                let invert = if prefs.invert_look { -1.0 } else { 1.0 };
                camera.yaw += delta.x * TURN_RADIANS_PER_POINT;
                camera.pitch = (camera.pitch + delta.y * TURN_RADIANS_PER_POINT * invert).clamp(-OBJECT_PITCH_LIMIT, OBJECT_PITCH_LIMIT);
            }
            Gesture::Pan(delta) => {
                let per_point = 1.0 / (camera.screen_fit() * camera.scale).max(0.0001);
                slide(camera, [-delta.x * per_point, 0.0, delta.y * per_point]);
            }
            Gesture::Pinch(factor) => zoom_object(camera, rect, pass.input.pointer, factor.powf(zoom_speed(pass.ctx))),
            Gesture::Key(Action::Help) => state.help = !state.help,
            Gesture::Key(Action::Escape) => state.help = false,
            // A level's.
            Gesture::Key(_)
            | Gesture::Look(_)
            | Gesture::Fly(_)
            | Gesture::Click { .. }
            | Gesture::SecondaryClick { .. }
            | Gesture::Drag { .. }
            | Gesture::DragCancelled { .. }
            | Gesture::Wheel(_)
            | Gesture::SpeedTap
            | Gesture::GrabCursor(_) => {}
        }
    }
    if let Some(scroll) = wheel {
        zoom_object(camera, rect, pass.input.pointer, (scroll / ZOOM_POINTS_PER_E_FOLD).exp());
    }
    // The picture's depth holds the object wherever the user moved to, and a
    // clip that carries it far from where it stands. Without its sphere the
    // depth grows with every move, which costs only precision.
    let depth = match held {
        Some(held) => held.radius + length(minus(camera.center, held.center)),
        None => camera.depth_radius + length(minus(camera.center, from)),
    };
    camera.depth_radius = depth.max(least_depth_radius(camera));
}

/// Move the point an object is turned about by `offset`, in the view's axes:
/// right, forward and up. The world moves, not the picture, so the camera
/// turns and zooms about whatever the user brought into the middle; that is
/// what makes a corner of a large model inspectable.
fn slide(camera: &mut OrbitingCamera, offset: [f32; 3]) {
    let moved = unrotate_view_vector(camera.yaw, camera.pitch, offset);
    camera.center = std::array::from_fn(|axis| camera.center[axis] + moved[axis]);
}

/// Zoom by `factor` towards the pointer: what is under it stays there.
/// Without this, zooming in always dives at the middle and what the user
/// looks at drifts off the screen.
fn zoom_object(camera: &mut OrbitingCamera, rect: egui::Rect, pointer: Option<egui::Pos2>, factor: f32) {
    let least = (camera.radius * 1.1 / WIDEST_ORBIT_VIEW).min(1.0);
    let old = camera.scale.clamp(least, MAX_ORBIT_SCALE);
    let new = (old * factor).clamp(least, MAX_ORBIT_SCALE);
    if let Some(pointer) = pointer {
        let towards = pointer - rect.center();
        let fit = camera.screen_fit();
        let shift = 1.0 / (fit * old) - 1.0 / (fit * new);
        slide(camera, [towards.x * shift, 0.0, -towards.y * shift]);
    }
    camera.scale = new;
}

/// The orbit's end when its selection goes, for the page's log.
const ORBIT_ENDED: &str = "Orbit ended: nothing is selected.";

/// Sapien's habits: the camera flies, looks, steps its speed and goes to
/// things; the context menu and Snap Camera draw; what the selection and the
/// tools must do comes back.
fn fly_level(pass: &Pass<'_>, camera: &mut FlyingCamera, state: &mut ViewportState, prefs: &mut ViewportPrefs, input: &mut ViewInputCx<'_>) -> Vec<Intent> {
    let ctx = pass.ctx;
    let rect = pass.eye.pane.rect;
    let mode = state.mode;
    let rules = GameRules::of(input.game).camera;
    let steps = speed_steps(input.game);
    let mut intents = Vec::new();
    let new_camera = state.speed.sync(camera.speed, prefs.speed);
    state.give_field_of_view(camera, rules.field_of_view, new_camera);
    // The orbit follows its selection, and ends when there is none.
    if state.orbit.is_some() {
        state.orbit = input.focus.map(|focus| focus.center);
        if state.orbit.is_none() {
            state.said.push(ORBIT_ENDED.to_owned());
        }
    }
    let mut open_menu = None;
    let mut flew = false;
    for gesture in &pass.gestures {
        match *gesture {
            Gesture::Look(motion) => {
                let invert = if prefs.invert_look { -1.0 } else { 1.0 };
                let (yaw, pitch) = (-motion.x * LOOK_RADIANS_PER_POINT, -motion.y * LOOK_RADIANS_PER_POINT * invert);
                match state.orbit {
                    Some(pivot) => camera.orbit(pivot, yaw, pitch, rules.pitch_limit),
                    None => camera.look_within(yaw, pitch, rules.pitch_limit),
                }
            }
            Gesture::Fly(fly) => {
                camera.speed = state.speed.units_per_second();
                camera.fly(fly, pass.input.dt);
                flew = true;
                pace(ctx, Pace::MovingLevel);
            }
            Gesture::Click { pos, modifiers, kind, double } => {
                let ndc = ndc_of(pos, rect);
                if kind == PressKind::Tool {
                    intents.push(Intent::ToolClick { mode, pos, ndc, modifiers });
                } else if double {
                    let (origin, direction) = pass.eye.ray(pos);
                    if let Some(hit) = (input.probe)(origin, direction) {
                        fly_to(camera, hit);
                    }
                } else {
                    intents.push(Intent::Select { pos, ndc, op: click_modifier(modifiers) });
                }
            }
            Gesture::SecondaryClick { pos, modifiers } => {
                let ndc = ndc_of(pos, rect);
                let (origin, direction) = pass.eye.ray(pos);
                let hit = (input.probe)(origin, direction);
                if prefs.right_click == RightClick::Create && !modifiers.shift && hit.is_some() {
                    intents.push(Intent::CreateAt { pos, ndc });
                } else {
                    open_menu = Some(MenuTarget { pos, ndc, hit });
                }
            }
            Gesture::Drag { kind, origin, pos, modifiers, finished } => intents.push(if kind == PressKind::Tool {
                Intent::ToolDrag { mode, origin, pos, modifiers, finished }
            } else {
                Intent::BoxSelect { rect: egui::Rect::from_two_pos(origin, pos), op: click_modifier(modifiers), finished }
            }),
            Gesture::DragCancelled { kind } => {
                intents.push(if kind == PressKind::Tool { Intent::ToolCancelled { mode } } else { Intent::BoxCancelled });
            }
            Gesture::Wheel(WheelAction::Speed(notches)) => state.speed.scale(notches),
            Gesture::Wheel(WheelAction::Dolly { forward, right }) => {
                let per_point = state.speed.units_per_second() / DOLLY_POINTS_PER_SECOND * zoom_speed(ctx);
                camera.dolly(forward * per_point);
                camera.strafe(right * per_point);
            }
            Gesture::Pinch(factor) => camera.dolly(factor.ln() * PINCH_SECONDS * state.speed.units_per_second() * zoom_speed(ctx)),
            Gesture::SpeedTap => {
                state.speed.cycle(steps);
                say_speed(state);
            }
            Gesture::Key(action) => match action {
                Action::Mode(_) | Action::SwitchZoneSet | Action::EditTypes | Action::EncounterLabels => state.actions.push(action),
                Action::FrameSelection => {
                    if let Err(why) = go_to_focus(camera, input.focus, input.game) {
                        state.said.push(why.to_owned());
                    }
                }
                Action::SpeedDown => {
                    state.speed.step_down(steps);
                    say_speed(state);
                }
                Action::SpeedUp => {
                    state.speed.step_up(steps);
                    say_speed(state);
                }
                Action::SnapCamera => open_snap(state, camera, input.focus),
                Action::History(step) => intents.push(Intent::History(step)),
                Action::Help => state.help = !state.help,
                Action::Escape => {
                    if state.help {
                        state.help = false;
                    } else if state.snap.is_some() {
                        state.snap = None;
                    } else {
                        intents.push(Intent::ClearSelection);
                    }
                }
            },
            Gesture::GrabCursor(on) => {
                // macOS locks the cursor in place; Windows and X11 can only
                // confine it, and motion still arrives as raw mouse motion.
                let grab = match (on, Platform::current()) {
                    (false, _) => egui::CursorGrab::None,
                    (true, Platform::MacOs) => egui::CursorGrab::Locked,
                    (true, Platform::Other) => egui::CursorGrab::Confined,
                };
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(grab));
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!on));
            }
            // An object's.
            Gesture::Turn(_) | Gesture::Pan(_) => {}
        }
    }
    // The pointer readout: a pick per pointer move, never per frame.
    if pass.over
        && !state.gestures.busy()
        && pass.input.pointer_delta != egui::Vec2::ZERO
        && let Some(pos) = pass.input.pointer
        && state.probed_at != Some(pos)
    {
        let (origin, direction) = pass.eye.ray(pos);
        state.pointer_world = (input.probe)(origin, direction).map(|hit| hit.point);
        state.probed_at = Some(pos);
    }
    // The context menu: Sapien has none, a laptop needs one.
    if open_menu.is_some() {
        state.menu = open_menu;
    }
    let target = state.menu;
    let shown = egui::Popup::context_menu(pass.response)
        .id(egui::Popup::default_response_id(pass.response))
        .open_memory(open_menu.map(|_| egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(menu_config().style)
        .show(|ui| {
            if let Some(target) = target {
                draw_context_menu(ui, &target, camera, state, input);
            }
        });
    if shown.is_none() {
        state.menu = None;
    }
    draw_snap_camera(pass, state, camera);
    state.speed.leave(&mut camera.speed, &mut prefs.speed);
    // A flight lasts while any of its movement keys stays held, over the
    // view or not (a key repeat of W with Ctrl held is Ctrl+W to the
    // app's shortcuts): it ends on the first frame none is.
    if pass.fresh {
        let moving = pass.input.held.iter().any(|key| MOVE_KEYS.contains(key));
        state.flying = flew || (state.flying && moving);
    }
    if state.flying {
        claim_flight(ctx);
    }
    intents
}

/// Fly to what a probe hit: 2.5 wu back from the point along the view
/// (every Sapien's double-click), or from the object's origin when it hit a
/// placed object (H2's create tool focuses a double-clicked object).
fn fly_to(camera: &mut FlyingCamera, hit: Probe) {
    camera.stand_off(hit.object.unwrap_or(hit.point), STAND_OFF_DISTANCE);
}

/// The log's line for a new speed.
fn say_speed(state: &mut ViewportState) {
    let line = format!("Camera speed is now {}", speed_value(state.speed.multiplier));
    state.said.push(line);
}

/// The camera's items in the context menu, then the page's.
fn draw_context_menu(ui: &mut egui::Ui, target: &MenuTarget, camera: &mut FlyingCamera, state: &mut ViewportState, input: &mut ViewInputCx<'_>) {
    if let Some(hit) = target.hit
        && ui.button("Fly here").on_hover_text("Stand 2.5 wu back from this point, as a double-click does").clicked()
    {
        fly_to(camera, hit);
        close_menu(ui);
    }
    let go = shortcut_menu_button(ui, "Go to selection", None, egui::Modifiers::NONE, egui::Key::G, input.focus.is_some());
    // The two below are off with nothing selected, so neither is refused.
    if go.clicked() {
        let _ = go_to_focus(camera, input.focus, input.game);
        close_menu(ui);
    }
    let orbit = if state.orbit.is_some() { "Stop orbiting" } else { "Orbit the selection" };
    if ui.add_enabled(state.orbit.is_some() || input.focus.is_some(), egui::Button::new(orbit)).clicked() {
        let _ = toggle_orbit(state, camera, input.focus, input.game);
        close_menu(ui);
    }
    if shortcut_menu_button(ui, "Snap camera…", None, egui::Modifiers::COMMAND, egui::Key::G, true).clicked() {
        open_snap(state, camera, input.focus);
        close_menu(ui);
    }
    if ui.button("Bookmark this view").clicked() {
        let index = state.bookmarks.add(camera);
        if let Some(bookmark) = state.bookmarks.items.get(index) {
            state.said.push(format!("Bookmarked the view as {}", bookmark.name));
        }
        close_menu(ui);
    }
    ui.separator();
    if ui.button("Copy camera position").clicked() {
        ui.ctx().copy_text(camera_text(camera));
        close_menu(ui);
    }
    if let Some(hit) = target.hit
        && ui.button("Copy pointer position").clicked()
    {
        ui.ctx().copy_text(pointer_text(input.game, hit.point));
        close_menu(ui);
    }
    if let Some(items) = input.menu_items.as_mut() {
        ui.separator();
        items(ui, target);
    }
}

/// Snap Camera while it is open: X, Y, Z and Go.
fn draw_snap_camera(pass: &Pass<'_>, state: &mut ViewportState, camera: &mut FlyingCamera) {
    let Some(mut point) = state.snap else { return };
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    egui::Window::new("Snap Camera")
        .id(egui::Id::unique(("scenario-viewport-snap", pass.eye.pane.id)))
        .collapsible(false)
        .resizable(false)
        .default_pos(pass.eye.pane.rect.center() - egui::vec2(140.0, 50.0))
        .open(&mut open)
        .show(pass.ctx, |ui| {
            ui.label("The camera stands 2.5 wu back from the point, looking the way it looks now.");
            ui.horizontal(|ui| {
                for (label, value) in ["X", "Y", "Z"].into_iter().zip(point.iter_mut()) {
                    ui.label(label);
                    ui.add(egui::DragValue::new(value).speed(0.1).max_decimals(4));
                }
            });
            ui.horizontal(|ui| {
                go = ui.button("Go").clicked();
                cancel = ui.button("Cancel").clicked();
            });
            go |= ui.input(|input| input.key_pressed(egui::Key::Enter));
        });
    if go {
        camera.stand_off(point, STAND_OFF_DISTANCE);
    }
    state.snap = if go || cancel || !open { None } else { Some(point) };
}

/// The bindings overlay (`?`). Whether it stays open.
fn draw_help(pass: &Pass<'_>, table: InputTable) -> bool {
    let rect = pass.eye.pane.rect;
    let platform = Platform::current();
    // No Sapien shows an object alone, so its list has nothing to compare.
    let sapien = table == InputTable::Level;
    let rows = match table {
        InputTable::Level => HELP_ROWS,
        InputTable::Object => OBJECT_HELP_ROWS,
    };
    let keys = KEY_BINDINGS.iter().filter(|binding| binding.on.includes(platform)).filter(|binding| match table {
        // The mode for paint tools, of which there are none.
        InputTable::Level => binding.action != Action::Mode(ToolMode::Paint),
        InputTable::Object => binding.action == Action::Help,
    });
    let mut open = true;
    egui::Area::new(egui::Id::unique(("viewport-help", pass.eye.pane.id)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min + egui::vec2(12.0, 12.0))
        .show(pass.ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width((rect.width() - 48.0).max(240.0));
                ui.horizontal(|ui| {
                    ui.strong("Viewport bindings");
                    if ui.small_button("Close").clicked() {
                        open = false;
                    }
                });
                egui::ScrollArea::vertical().max_height((rect.height() - 72.0).max(120.0)).show(ui, |ui| {
                    egui::Grid::new(("viewport-help-grid", pass.eye.pane.id)).striped(true).show(ui, |ui| {
                        ui.weak("Action");
                        ui.weak("Baboon");
                        if sapien {
                            ui.weak("Sapien");
                        }
                        ui.end_row();
                        let mut line = |what: &str, how: String, theirs: &str| {
                            ui.label(what);
                            ui.label(how);
                            if sapien {
                                ui.weak(theirs);
                            }
                            ui.end_row();
                        };
                        for row in rows {
                            line(row.what, help_text(row, platform), row.sapien);
                        }
                        for binding in keys {
                            line(binding.what, binding.chord.label(platform), binding.sapien);
                        }
                    });
                });
            });
        });
    // Where the overlay lies under the pointer it takes the view's keys too:
    // the ones that close it still do.
    let closes = |event: &gestures::KeyEvent| event.pressed && matches!(event.key, egui::Key::Escape | egui::Key::Questionmark);
    if pass.fresh && !pass.over && pass.input.keyboard_free && pass.input.keys.iter().any(closes) {
        open = false;
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::host::view::Pane;
    use blam_sim::camera::camera_rules::CameraRules;
    use blam_tags::math::RealPoint3d;

    #[test]
    fn shift_taps_cycle_each_games_table() {
        // Six taps bring H4's six-step table back to where it started;
        // Reach's five-step table is one step past it.
        let mut h4 = Speed::default();
        let mut reach = Speed::default();
        let mut h4_seen = Vec::new();
        for _ in 0..6 {
            h4.cycle(speed_steps(Some(GameId::Halo4)));
            reach.cycle(speed_steps(Some(GameId::HaloReach)));
            h4_seen.push(h4.multiplier);
        }
        assert_eq!(h4_seen, [5.0, 20.0, 60.0, 200.0, 0.2, 1.0]);
        assert_eq!(h4.multiplier, 1.0);
        assert_eq!(reach.multiplier, 5.0, "control: Reach's table has five steps");
    }

    #[test]
    fn brackets_stop_at_the_table_ends_and_the_wheel_at_its_clamp() {
        let steps = speed_steps(Some(GameId::Halo3));
        let mut speed = Speed::default();
        speed.step_down(steps);
        assert_eq!(speed.multiplier, 1.0, "1 is H3's lowest step");
        for _ in 0..10 {
            speed.step_up(steps);
        }
        assert_eq!(speed.multiplier, 64.0);
        speed.step_down(steps);
        assert_eq!(speed.multiplier, 28.0);
        speed.scale(1.0);
        assert!((speed.multiplier - 28.0 * 1.3).abs() < 1e-4);
        speed.scale(100.0);
        assert_eq!(speed.multiplier, SPEED_MAX);
        speed.scale(-1000.0);
        assert_eq!(speed.multiplier, SPEED_MIN);
    }

    /// The base is the speed a level's first camera came with; the
    /// multiplier outlives it and is the saved one, set here or elsewhere.
    #[test]
    fn a_new_levels_camera_brings_its_base_and_keeps_the_multiplier() {
        let mut speed = Speed::default();
        let (mut first, mut saved) = (4.0, 5.0);
        assert!(speed.sync(first, saved));
        speed.leave(&mut first, &mut saved);
        assert_eq!((first, saved), (20.0, 5.0), "the saved multiple of 4");
        assert!(!speed.sync(first, saved), "the same camera is not new");
        speed.set_multiplier(2.0);
        speed.leave(&mut first, &mut saved);
        assert_eq!((first, saved), (8.0, 2.0), "the slider's is saved");

        let mut second = 3.0;
        assert!(speed.sync(second, saved));
        speed.leave(&mut second, &mut saved);
        assert_eq!(second, 6.0);
        // The switch is cancelled: the first level's camera is back.
        assert!(speed.sync(first, saved));
        assert_eq!(speed.base, 4.0, "its own base, not the speed it was left with");
        speed.leave(&mut first, &mut saved);
        // Set in another tab.
        assert!(!speed.sync(first, 1.0));
        assert_eq!(speed.units_per_second(), 4.0);
    }

    #[test]
    fn click_modifiers_follow_h3() {
        let none = egui::Modifiers::NONE;
        assert_eq!(click_modifier(none), ClickModifier::Replace);
        assert_eq!(click_modifier(egui::Modifiers { shift: true, ..none }), ClickModifier::Add);
        assert_eq!(click_modifier(egui::Modifiers { ctrl: true, command: true, ..none }), ClickModifier::Toggle);
        assert_eq!(click_modifier(egui::Modifiers { mac_cmd: true, command: true, ..none }), ClickModifier::Toggle);
    }

    #[test]
    fn ctrl_flight_claims_only_movement_shortcuts() {
        // Inside frames, as the app runs them: the viewport flies on one
        // frame, the shortcut table asks on the next.
        let ctx = egui::Context::default();
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };
        let cmd = egui::Modifiers { mac_cmd: true, command: true, ..egui::Modifiers::NONE };
        let mut answers = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            answers.push(claims_shortcut(ui.ctx(), ctrl, egui::Key::W));
            claim_flight(ui.ctx());
        });
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let ctx = ui.ctx();
            answers.extend([
                claims_shortcut(ctx, ctrl, egui::Key::W),
                claims_shortcut(ctx, ctrl, egui::Key::S),
                // Control: Ctrl+Z is no movement key; Cmd+W on a Mac is never a boost.
                claims_shortcut(ctx, ctrl, egui::Key::Z),
                claims_shortcut(ctx, cmd, egui::Key::W),
            ]);
        });
        // Long after the flight, the claim is gone.
        for _ in 0..3 {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |_| {});
        }
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| answers.push(claims_shortcut(ui.ctx(), ctrl, egui::Key::W)));
        assert_eq!(answers, [false, true, true, false, false, false], "nothing flew; flew: W, S; Z; Cmd+W; stale");
    }

    /// Two panes of one tab side by side, driven headlessly: the pointer
    /// slides onto its target over three frames (egui hit-tests against the
    /// frame before).
    struct Rig {
        ctx: egui::Context,
        time: f64,
        table: InputTable,
        camera: ViewCamera,
        state: ViewportState,
        prefs: ViewportPrefs,
        focus: Option<Focus>,
        hit: Option<Probe>,
        modifiers: egui::Modifiers,
        intents: Vec<Intent>,
        probes: usize,
        /// Discard the next frame's first pass and run it again, as egui
        /// does for a new Grid.
        discard: bool,
    }

    const PANE: egui::Vec2 = egui::vec2(400.0, 300.0);
    const LEFT: egui::Pos2 = egui::pos2(200.0, 150.0);
    const RIGHT: egui::Pos2 = egui::pos2(600.0, 150.0);

    impl Rig {
        fn level() -> Rig {
            Rig::new(
                InputTable::Level,
                ViewCamera::Fly(FlyingCamera { position: RealPoint3d::default(), yaw: 0.3, pitch: 0.0, field_of_view: 70.0, speed: 4.0 }),
            )
        }

        fn object() -> Rig {
            let viewport = RealRectangle2d { x0: 0.0, x1: PANE.x, y0: 0.0, y1: PANE.y };
            let camera = OrbitingCamera { viewport, center: [0.0; 3], radius: 1.0, depth_radius: 1.1, yaw: 0.0, pitch: 0.0, scale: 1.0, perspective: true };
            Rig::new(InputTable::Object, ViewCamera::Orbit(camera))
        }

        fn new(table: InputTable, camera: ViewCamera) -> Rig {
            let mut rig = Rig {
                ctx: egui::Context::default(),
                time: 0.0,
                table,
                camera,
                state: ViewportState::default(),
                prefs: ViewportPrefs::default(),
                focus: None,
                hit: None,
                modifiers: egui::Modifiers::NONE,
                intents: Vec::new(),
                probes: 0,
                discard: false,
            };
            rig.frame(vec![egui::Event::PointerMoved(LEFT - egui::vec2(20.0, 0.0))]);
            rig.slide(LEFT);
            rig
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(PANE.x * 2.0, PANE.y))),
                time: Some(self.time),
                // This egui takes the held modifiers from an event.
                events: std::iter::once(egui::Event::ModifiersChanged(self.modifiers)).chain(events).collect(),
                ..egui::RawInput::default()
            };
            let ctx = self.ctx.clone();
            let discard = std::mem::take(&mut self.discard);
            let _ = crate::app::run_ui_test(&ctx, raw, |ui| {
                crate::app::ui_kit::wheel::begin_wheel_gesture(ui.ctx());
                if discard && ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("test: a pass run again");
                }
                for (id, x) in [(1, 0.0), (2, PANE.x)] {
                    let rect = egui::Rect::from_min_size(egui::pos2(x, 0.0), PANE);
                    let response = ui.interact(rect, egui::Id::unique(("input rig", id)), egui::Sense::click_and_drag());
                    let pane = Pane { id: ViewId(id), rect, size: [PANE.x as u32, PANE.y as u32], pixels_per_point: 1.0 };
                    let view = FlyingCamera { position: RealPoint3d::default(), yaw: 0.0, pitch: 0.0, field_of_view: 70.0, speed: 1.0 }
                        .view(&CameraRules::HALO3, pane.size);
                    let hit = self.hit;
                    let probes = &mut self.probes;
                    let mut probe = |_: [f32; 3], _: [f32; 3]| {
                        *probes += 1;
                        hit
                    };
                    let mut input = ViewInputCx { game: Some(GameId::Halo3), space_claim: None, focus: self.focus, probe: &mut probe, menu_items: None };
                    let intents = view_input(ui, &response, &Eye { view: &view, pane }, self.table, &mut self.camera, &mut self.state, &mut self.prefs, &mut input);
                    self.intents.extend(intents);
                }
            });
        }

        fn slide(&mut self, to: egui::Pos2) {
            let from = self.ctx.input(|input| input.pointer.latest_pos()).unwrap_or(to);
            for step in 1..=3 {
                self.frame(vec![egui::Event::PointerMoved(from + (to - from) * step as f32 / 3.0)]);
            }
        }

        fn button(&mut self, button: egui::PointerButton, pressed: bool) {
            let pos = self.ctx.input(|input| input.pointer.latest_pos()).unwrap_or(LEFT);
            self.frame(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: self.modifiers }]);
        }

        fn drag(&mut self, button: egui::PointerButton, by: egui::Vec2) {
            let from = self.ctx.input(|input| input.pointer.latest_pos()).unwrap_or(LEFT);
            self.button(button, true);
            self.slide(from + by);
            self.button(button, false);
        }

        fn key(&mut self, key: egui::Key, pressed: bool) {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: self.modifiers }]);
        }

        fn wheel(&mut self, lines: f32) {
            self.frame(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, lines),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: self.modifiers,
            }]);
        }

        fn flying(&self) -> FlyingCamera {
            let ViewCamera::Fly(camera) = &self.camera else { panic!("an orbit") };
            *camera
        }

        fn orbit(&self) -> OrbitingCamera {
            let ViewCamera::Orbit(camera) = &self.camera else { panic!("a flight") };
            *camera
        }
    }

    #[test]
    fn a_right_click_opens_the_menu_and_a_right_drag_looks() {
        let mut rig = Rig::level();
        let before = rig.flying();
        rig.button(egui::PointerButton::Secondary, true);
        rig.button(egui::PointerButton::Secondary, false);
        assert!(rig.state.menu.is_some());
        assert_eq!((rig.flying().yaw, rig.flying().pitch), (before.yaw, before.pitch));

        let mut rig = Rig::level();
        rig.drag(egui::PointerButton::Secondary, egui::vec2(40.0, 20.0));
        assert!(rig.state.menu.is_none());
        let looked = rig.flying();
        assert!(looked.yaw < before.yaw && looked.pitch < before.pitch, "right and down: {looked:?}");
        // The same drag with the saved Invert mouse look.
        let mut rig = Rig::level();
        rig.prefs.invert_look = true;
        rig.drag(egui::PointerButton::Secondary, egui::vec2(40.0, 20.0));
        assert!((rig.flying().pitch + looked.pitch).abs() < 1e-5);
    }

    #[test]
    fn a_wheel_steps_the_levels_speed_and_a_pinch_moves_the_camera() {
        let mut rig = Rig::level();
        let start = rig.flying();
        rig.wheel(1.0);
        assert!((rig.prefs.speed - WHEEL_SPEED_STEP).abs() < 1e-5, "and it is saved: {}", rig.prefs.speed);
        assert!((rig.flying().speed - 4.0 * WHEEL_SPEED_STEP).abs() < 1e-4);
        assert_eq!(rig.flying().position, start.position);
        rig.frame(vec![egui::Event::Zoom(1.2)]);
        let moved = rig.flying();
        assert!(moved.position.x > start.position.x, "forward: {moved:?}");
        assert!((rig.prefs.speed - WHEEL_SPEED_STEP).abs() < 1e-5, "the pinch leaves the speed");
    }

    /// Keys of the page come back as actions, and a key held for one app
    /// frame flies once though egui runs the frame's pass twice.
    #[test]
    fn a_frame_flies_once_and_page_keys_come_back() {
        let flown = |discard: bool| {
            let mut rig = Rig::level();
            rig.discard = discard;
            rig.key(egui::Key::W, true);
            let camera = rig.flying();
            (camera.position.x * camera.position.x + camera.position.y * camera.position.y).sqrt()
        };
        assert!(flown(false) > 0.0);
        assert!((flown(true) - flown(false)).abs() < 1e-6);

        let mut rig = Rig::level();
        rig.key(egui::Key::Num2, true);
        assert_eq!(rig.state.actions, [Action::Mode(ToolMode::Select)]);
        rig.key(egui::Key::G, true);
        assert_eq!(rig.state.said, [crate::app::model_preview::next::host::viewport::NOTHING_SELECTED]);
    }

    #[test]
    fn a_double_click_stands_back_from_the_point() {
        let mut rig = Rig::level();
        rig.hit = Some(Probe { point: [10.0, 0.0, 0.0], object: Some([20.0, 0.0, 0.0]) });
        for _ in 0..2 {
            rig.button(egui::PointerButton::Primary, true);
            rig.button(egui::PointerButton::Primary, false);
        }
        let camera = rig.flying();
        assert!((camera.depth_of([20.0, 0.0, 0.0]) - STAND_OFF_DISTANCE).abs() < 1e-3, "from the object's origin: {camera:?}");
        assert!(matches!(rig.intents.as_slice(), [Intent::Select { .. }]), "the first click selects: {:?}", rig.intents);
        // A pointer at rest asks for nothing.
        let probes = rig.probes;
        for _ in 0..5 {
            rig.frame(Vec::new());
        }
        assert_eq!(rig.probes, probes);
    }

    /// An object keeps its own habits: a drag turns it, up to its limit; the
    /// middle button moves it without turning; the wheel zooms.
    #[test]
    fn an_object_turns_moves_and_zooms() {
        let mut rig = Rig::object();
        rig.drag(egui::PointerButton::Primary, egui::vec2(50.0, 0.0));
        assert!((rig.orbit().yaw - 0.5).abs() < 1e-4, "{:?}", rig.orbit());
        rig.slide(LEFT);
        rig.drag(egui::PointerButton::Primary, egui::vec2(0.0, 140.0));
        rig.slide(LEFT);
        rig.drag(egui::PointerButton::Primary, egui::vec2(0.0, 140.0));
        assert_eq!(rig.orbit().pitch, OBJECT_PITCH_LIMIT);

        let mut rig = Rig::object();
        rig.drag(egui::PointerButton::Middle, egui::vec2(30.0, 0.0));
        let moved = rig.orbit();
        // 300 points show 2.2 radii.
        assert!((moved.center[0] + 30.0 * 2.2 / 300.0).abs() < 1e-4, "{moved:?}");
        assert_eq!((moved.yaw, moved.pitch), (0.0, 0.0));
        assert!(moved.depth_radius > 1.1, "what was moved out of the middle stays in the depth");

        let mut rig = Rig::object();
        rig.wheel(1.0);
        assert!(rig.orbit().scale > 1.0);
        assert_eq!(rig.prefs.speed, 1.0, "no speed to step");
    }

    /// A pinch zooms an object, with the saved zoom speed, towards the
    /// pointer; the wheel with Cmd or Ctrl held zooms it as without.
    #[test]
    fn a_pinch_zooms_an_object_and_a_modified_wheel_counts_once() {
        let mut rig = Rig::object();
        rig.frame(vec![egui::Event::Zoom(1.5)]);
        assert!((rig.orbit().scale - 1.5).abs() < 1e-4);
        assert!(rig.orbit().center.iter().all(|axis| axis.abs() < 1e-5), "about the pointer in the middle");

        let mut rig = Rig::object();
        rig.slide(LEFT + egui::vec2(60.0, 0.0));
        rig.frame(vec![egui::Event::Zoom(2.0)]);
        let camera = rig.orbit();
        // What was 60 points right of the middle is there still.
        let under = 60.0 * 2.2 / 300.0;
        assert!((camera.center[0] + under / 2.0 - under).abs() < 1e-4, "{camera:?}");

        let zoomed = |modifiers: egui::Modifiers| {
            let mut rig = Rig::object();
            rig.modifiers = modifiers;
            rig.wheel(1.0);
            rig.orbit().scale
        };
        let command = egui::Modifiers { command: true, ctrl: true, ..egui::Modifiers::NONE };
        assert!((zoomed(command) - zoomed(egui::Modifiers::NONE)).abs() < 1e-5);
    }

    #[test]
    fn the_overlay_opens_and_closes_over_both() {
        for mut rig in [Rig::level(), Rig::object()] {
            rig.key(egui::Key::Questionmark, true);
            assert!(rig.state.help, "{:?}", rig.table);
            rig.key(egui::Key::Escape, true);
            assert!(!rig.state.help, "{:?}", rig.table);
            assert!(rig.intents.is_empty(), "the Escape closed it, and no more");
        }
    }

    /// Two panes show one level: the pane the drag began in keeps it, and
    /// the camera looks once a frame, not once a pane.
    #[test]
    fn the_pane_under_the_pointer_reads_the_input() {
        let mut one = Rig::level();
        one.drag(egui::PointerButton::Secondary, egui::vec2(-60.0, 0.0));
        let turned = one.flying().yaw;
        let mut other = Rig::level();
        other.slide(RIGHT);
        other.drag(egui::PointerButton::Secondary, egui::vec2(-60.0, 0.0));
        assert!((other.flying().yaw - turned).abs() < 1e-5);
        // Out of the pane it began in, into the other.
        let mut across = Rig::level();
        across.drag(egui::PointerButton::Secondary, egui::vec2(400.0, 0.0));
        let expected = 0.3 - 400.0 * LOOK_RADIANS_PER_POINT;
        assert!((across.flying().yaw - expected.rem_euclid(std::f32::consts::TAU)).abs() < 1e-3, "{}", across.flying().yaw);
    }

    /// The card's field of view reaches the camera; without one the camera
    /// keeps what it came with.
    #[test]
    fn the_cards_field_of_view_wins_over_the_cameras() {
        let mut rig = Rig::level();
        let ViewCamera::Fly(camera) = &mut rig.camera else { panic!("an orbit") };
        camera.field_of_view = 55.0;
        rig.frame(Vec::new());
        assert_eq!(rig.flying().field_of_view, 55.0, "a camera point's own");
        rig.state.fov_degrees = Some(90.0);
        rig.frame(Vec::new());
        assert_eq!(rig.flying().field_of_view, 90.0);
        rig.state.fov_degrees = None;
        rig.frame(Vec::new());
        assert_eq!(rig.flying().field_of_view, 70.0, "back to Halo 3's");
    }
}
