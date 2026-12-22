//! The live viewport and its input. Owned by B-4; the level view's
//! Sapien input (plan §2) by P1-B.
//!
//! The viewport fills its rect with a route A paint callback
//! ([`blam_render::render::views::render_view::ViewCallback`]).
//!
//! - The synthetic scene orbits: drag to turn, wheel to dolly, double-click
//!   to reset. Its camera is per tab, in egui memory by tag.
//! - A level flies B-2's `FlyingCamera` through [`level_input`], laptop first:
//!   every camera action works with a one-button pointer or a trackpad and
//!   the keyboard (the bindings: [`super::input::bindings`]). Look is a
//!   right-drag, an Option/Alt+drag, Space held, a drag in Look mode or a
//!   middle-drag; W/A/S/D move, E/R up, Q/F down, Ctrl ×10, Shift ×4; a Shift
//!   tap, `[` / `]`, the wheel or the strip's slider set the speed; a
//!   trackpad scroll or a pinch dollies; a right-click is the context menu; a
//!   click selects and a drag on empty space boxes (both handed to P1-C as
//!   [`Intent`]s); a double-click flies to the point; an F tap frames the
//!   selection; Cmd/Ctrl+G snaps the camera to a typed point; `?` lists it
//!   all. Its view is B-2's (`FlyingCamera::view`: the direct 0..1 reversed
//!   infinite projection, the owner's decision).
//!
//! Nothing animates, so an idle viewport asks for no repaints; a held
//! movement key asks for the next frame.

use blam_tags::game::GameId;
use eframe::egui;

use super::egui::{keep_callback, paint_callback};
use blam_render::render::views::render_view::{LevelFrame, SceneUniforms, ViewCallback};
use super::input::bindings::{HELP_ROWS, KEY_BINDINGS, LOOK_RADIANS_PER_POINT, MOVE_KEYS, help_text, speed_steps};
use super::input::gestures::{FrameInput, Gesture, PressKind, Situation, WheelAction};
use super::input::{
    Action, Focus, Intent, MenuTarget, Platform, Probe, RightClick, SpaceClaim, ViewportState, claim_flight, click_modifier,
    with_viewport_state,
};
use super::readouts::{camera_text, pointer_text, speed_value};
use super::sidebar::{self, CardId, LogLevel};
#[cfg(test)]
use super::state::with_tab_state;
use super::toolbar;
use blam_sim::camera::flying_camera::FlyingCamera;
use blam_sim::camera::flying_camera::{STAND_OFF_DISTANCE, pitch_limit};
use blam_render::render::render_visibility::camera_ray;
use crate::app::ui_kit::button_icons::{close_menu, menu_config, shortcut_menu_button};
use blam_tags::math::real_math::cross;
use blam_tags::math::real_math::clamped_unit_at;
use blam_tags::math::real_math::dot;
use blam_tags::math::real_math::minus as sub;

/// The orbit camera around the synthetic scene (Z up, radians).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view.
    pub fov_y: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self { yaw: 0.7, pitch: 0.55, distance: 16.0, fov_y: 50_f32.to_radians() }
    }
}

/// The nearest the reversed infinite projection sees.
const NEAR: f32 = 0.05;

/// `a * b`, both column-major.
pub fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            out[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    out
}

/// A right-handed view matrix (the camera looks down its −Z), column-major.
pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [f32; 16] {
    let f = clamped_unit_at(sub(target, eye), f32::MIN_POSITIVE);
    let s = clamped_unit_at(cross(f, up), f32::MIN_POSITIVE);
    let u = cross(s, f);
    [
        s[0], u[0], -f[0], 0.0, //
        s[1], u[1], -f[1], 0.0, //
        s[2], u[2], -f[2], 0.0, //
        -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0,
    ]
}

/// Reversed depth, infinite far plane, clip z in 0..1: depth is `near / -z`,
/// 1 at the near plane falling to 0 at infinity. Column-major.
pub fn reversed_infinite(fov_y: f32, aspect: f32, near: f32) -> [f32; 16] {
    let f = 1.0 / (fov_y * 0.5).tan();
    [
        f / aspect, 0.0, 0.0, 0.0, //
        0.0, f, 0.0, 0.0, //
        0.0, 0.0, 0.0, -1.0, //
        0.0, 0.0, near, 0.0,
    ]
}

impl OrbitCamera {
    /// The camera's position, orbiting the origin.
    pub fn eye(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [cy * cp * self.distance, sy * cp * self.distance, sp * self.distance]
    }

    /// The scene pass's uniforms for a view of `aspect` (width / height).
    pub fn uniforms(&self, aspect: f32) -> SceneUniforms {
        let eye = self.eye();
        let view = look_at(eye, [0.0, 0.0, 0.5], [0.0, 0.0, 1.0]);
        let projection = reversed_infinite(self.fov_y, aspect.max(1e-3), NEAR);
        let light = clamped_unit_at([0.4, 0.25, 0.9], f32::MIN_POSITIVE);
        SceneUniforms {
            view_proj: mul(&projection, &view),
            eye: [eye[0], eye[1], eye[2], 1.0],
            light: [light[0], light[1], light[2], 0.25],
        }
    }
}

/// The level view's input over `rect`: its response (a click picks).
pub fn level_response(ui: &mut egui::Ui, rect: egui::Rect, tag_key: &str) -> egui::Response {
    ui.interact(rect, level_view_id(ui, tag_key), egui::Sense::click_and_drag())
}

pub(super) fn level_view_id(ui: &egui::Ui, tag_key: &str) -> egui::Id {
    ui.scope_id().with(("next-host-level-viewport", tag_key))
}

/// Paint `scene` as `visible` from `camera` into `rect` (route A), as view
/// `view` of the tab `owner` (`state::tab_owner`). A covered frame prepares
/// its targets but leaves presenting them to a later frame.
pub fn add_level_callback(ui: &egui::Ui, rect: egui::Rect, view: u64, owner: Option<u64>, level: LevelFrame, covered: bool) {
    let call = ViewCallback {
        view,
        size_px: size_px(ui, rect),
        // Unused while a level draws; kept valid for the synthetic pass.
        uniforms: OrbitCamera::default().uniforms(rect.width() / rect.height().max(1.0)),
        frame_nr: ui.ctx().cumulative_frame_nr(),
        level: Some(level),
        owner,
    };
    ui.painter().add(paint_callback(rect, call, covered));
}

/// Keep view `view`'s picture through a frame that covers `rect` with
/// something else.
pub(super) fn add_keep_callback(ui: &egui::Ui, rect: egui::Rect, view: u64) {
    ui.painter().add(keep_callback(rect, view, ui.ctx().cumulative_frame_nr()));
}

/// `rect` in physical pixels: the view's target size.
pub fn size_px(ui: &egui::Ui, rect: egui::Rect) -> [u32; 2] {
    let pixels_per_point = ui.ctx().pixels_per_point();
    [
        (rect.width() * pixels_per_point).round().max(1.0) as u32,
        (rect.height() * pixels_per_point).round().max(1.0) as u32,
    ]
}

/// Points of trackpad scroll that dolly one second of flight.
const DOLLY_POINTS_PER_SECOND: f32 = 100.0;
/// Seconds of flight a pinch dollies per e-fold of its zoom factor.
const PINCH_SECONDS: f32 = 4.0;
/// Lock aspect ratio's shape (H3+ Sapien locks the game view's aspect;
/// its exact ratio is not in the census: MCC's 16:9 is taken).
pub const LOCKED_ASPECT: f32 = 16.0 / 9.0;

/// What a frame needs refused, said in the Log card.
pub const NOTHING_SELECTED: &str = "Nothing is selected: select something first.";
/// The orbit's end when its selection goes.
pub const ORBIT_ENDED: &str = "Orbit ended: nothing is selected.";

/// What the panel hands the level view's input each frame.
pub struct LevelInput<'a> {
    pub tab_key: &'a str,
    pub game: Option<GameId>,
    /// The loaded level's id: a new one takes the speed's base from the
    /// camera it starts with.
    pub level: u64,
    pub platform: Platform,
    /// The active tool's own meaning for Space, if it has one.
    pub space_claim: Option<SpaceClaim>,
    /// Where the selection is (`None`: nothing selected).
    pub focus: Option<Focus>,
    /// Cast a ray (origin, unit direction) into the level: double-click
    /// fly-to, the pointer readout and the context menu's target.
    pub probe: &'a mut dyn FnMut([f32; 3], [f32; 3]) -> Option<Probe>,
    /// Items other packages add under the camera's in the context menu
    /// (P1-C's Select / Go to, P3's edits); called inside the open menu.
    pub menu_items: Option<&'a mut MenuItems<'a>>,
}

/// What adds items to the view's context menu, called inside the open menu.
pub type MenuItems<'a> = dyn FnMut(&mut egui::Ui, &MenuTarget) + 'a;

/// What a frame of the level view's input did.
#[derive(Debug, Default)]
pub struct LevelOutput {
    /// The camera moved.
    #[allow(dead_code, reason = "for the P3 tools, which drop a hover pick when the camera moves")]
    pub moved: bool,
    /// What the selection and the tools are asked for, in order.
    pub intents: Vec<Intent>,
}

/// `pos` in `rect` as viewport NDC (−1..1, y up).
pub fn ndc_of(pos: egui::Pos2, rect: egui::Rect) -> [f32; 2] {
    let x = (pos.x - rect.min.x) / rect.width().max(1.0) * 2.0 - 1.0;
    let y = 1.0 - (pos.y - rect.min.y) / rect.height().max(1.0) * 2.0;
    [x, y]
}

/// The largest rect of `aspect` (width / height) centred in `rect`.
pub fn letterbox(rect: egui::Rect, aspect: f32) -> egui::Rect {
    let (width, height) = (rect.width().max(1.0), rect.height().max(1.0));
    let size = if width / height > aspect { egui::vec2(height * aspect, height) } else { egui::vec2(width, width / aspect) };
    egui::Rect::from_center_size(rect.center(), size)
}

/// Where the level view draws in `rect`: all of it, or 16:9 inside it
/// while Lock aspect ratio is on.
pub fn view_rect(ctx: &egui::Context, tab_key: &str, rect: egui::Rect) -> egui::Rect {
    if with_viewport_state(ctx, tab_key, |state| state.prefs.lock_aspect) { letterbox(rect, LOCKED_ASPECT) } else { rect }
}

/// The context menu's popup id for the view's `response`.
pub fn context_menu_id(response: &egui::Response) -> egui::Id {
    egui::Popup::default_response_id(response)
}

/// Fly to what a probe hit: 2.5 wu back from the point along the view
/// (every Sapien's double-click), or from the object's origin when it hit a
/// placed object (H2's create tool focuses a double-clicked object).
pub fn fly_to(camera: &mut FlyingCamera, hit: Probe) {
    camera.stand_off(hit.object.unwrap_or(hit.point), STAND_OFF_DISTANCE);
}

/// Go To Selection (CE, live everywhere in Baboon): stand back from the
/// selection along the view, 2.5 wu as Sapien does, further when the
/// selection would not fit the view. Refused with nothing selected.
pub fn go_to_focus(camera: &mut FlyingCamera, focus: Option<Focus>) -> Result<(), &'static str> {
    let focus = focus.ok_or(NOTHING_SELECTED)?;
    let distance = camera.framing_distance(focus.radius);
    camera.stand_off(focus.center, distance);
    Ok(())
}

/// Start or stop orbiting the selection (CE "attach camera to unit", H2
/// "follow object"): while on, a look turns the camera about the selection.
/// Whether it is now on; refused, and off, with nothing selected.
pub fn toggle_orbit(
    state: &mut ViewportState,
    camera: &mut FlyingCamera,
    focus: Option<Focus>,
    game: Option<GameId>,
) -> Result<bool, &'static str> {
    if state.orbit.take().is_some() {
        return Ok(false);
    }
    let focus = focus.ok_or(NOTHING_SELECTED)?;
    camera.face(focus.center, pitch_limit(game));
    state.orbit = Some(focus.center);
    Ok(true)
}

/// Open Snap Camera (H4 dlg 295, Ctrl+G), its fields prefilled with the
/// selection's centre, else the point 2.5 wu ahead (so Go leaves the
/// camera where it is).
pub fn open_snap(state: &mut ViewportState, camera: &FlyingCamera, focus: Option<Focus>) {
    let ahead = {
        let f = camera.forward();
        let p = camera.position;
        [p.x + f[0] * STAND_OFF_DISTANCE, p.y + f[1] * STAND_OFF_DISTANCE, p.z + f[2] * STAND_OFF_DISTANCE]
    };
    state.snap = Some(focus.map_or(ahead, |focus| focus.center));
}

/// The Log card's line for a new speed.
fn speed_line(state: &ViewportState) -> String {
    format!("Camera speed is now {}", speed_value(state.speed.multiplier))
}

/// Whether a widget other than the view (`view`) holds the pointer's drag.
/// A floating window's resize grab reaches a few points past its edge, over
/// the view: egui gives that press to the window, so the camera must not
/// take it too (it looked and moved while the window was being resized).
fn dragging_something_else(ctx: &egui::Context, view: egui::Id) -> bool {
    ctx.dragged_id().is_some_and(|id| id != view)
}

/// The view takes the keys while the pointer is over it, as Sapien's view
/// does: a widget elsewhere that kept the focus (the browser row the tag was
/// opened from, which egui lets go of only on a click, never on a look drag)
/// gives it up. A text field keeps it, until a press in the view.
fn take_the_keyboard(ui: &egui::Ui, over: bool) {
    if !over {
        return;
    }
    let ctx = ui.ctx();
    let Some(focused) = ctx.memory(|memory| memory.focused()) else { return };
    let pressed = ui.input(|input| input.pointer.any_pressed());
    if pressed || !ctx.text_edit_focused() {
        ctx.memory_mut(|memory| memory.surrender_focus(focused));
    }
}

/// The level view's input for a frame over `response` (its rect `rect`):
/// the camera flies, looks, steps its speed and goes to things; the
/// context menu, Snap Camera, the help overlay and the rubber band draw;
/// what the selection and tools must do comes back as intents.
pub fn level_input(
    ui: &mut egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
    camera: &mut FlyingCamera,
    input: &mut LevelInput<'_>,
) -> LevelOutput {
    let ctx = ui.ctx().clone();
    let key = input.tab_key;
    let size = size_px(ui, rect);
    let mode = toolbar::tool_mode(&ctx, key);
    let limit = pitch_limit(input.game);
    let steps = speed_steps(input.game);
    let mut state = with_viewport_state(&ctx, key, |state| state.clone());
    let mut out = LevelOutput::default();
    let mut log: Vec<String> = Vec::new();
    state.speed.sync(input.level, camera.speed);
    state.focus = input.focus;
    // The orbit follows its selection, and ends when there is none.
    if state.orbit.is_some() {
        match input.focus {
            Some(focus) => state.orbit = Some(focus.center),
            None => {
                state.orbit = None;
                log.push(ORBIT_ENDED.to_owned());
            }
        }
    }
    let over = (response.contains_pointer() || response.hovered()) && !dragging_something_else(&ctx, response.id);
    take_the_keyboard(ui, over);
    let keyboard_free = !ctx.egui_wants_keyboard_input();
    let frame = ui.input(|input| FrameInput::read(input, over, keyboard_free));
    // The view takes every scroll and pinch over it (dolly, strafe, speed):
    // the page around it must not scroll with them.
    if over {
        ui.input_mut(FrameInput::consume_scroll);
    }
    // A pass egui discards and runs again (a new Grid) sees the frame once.
    let frame_nr = ctx.cumulative_frame_nr();
    let fresh = state.last_frame != Some(frame_nr);
    state.last_frame = Some(frame_nr);
    let situation = Situation { platform: input.platform, mode, space_claimed: input.space_claim.is_some(), scroll: state.prefs.scroll };
    let gestures = if fresh { state.gestures.step(&frame, situation) } else { Vec::new() };
    let mut open_menu = None;
    let mut flew = false;
    for gesture in gestures {
        match gesture {
            Gesture::Look(motion) => {
                let invert = if state.prefs.invert_look { -1.0 } else { 1.0 };
                let (yaw, pitch) = (-motion.x * LOOK_RADIANS_PER_POINT, -motion.y * LOOK_RADIANS_PER_POINT * invert);
                match state.orbit {
                    Some(pivot) => camera.orbit(pivot, yaw, pitch, limit),
                    None => camera.look_within(yaw, pitch, limit),
                }
                out.moved = true;
            }
            Gesture::Fly(fly) => {
                camera.speed = state.speed.units_per_second();
                camera.fly(fly, frame.dt);
                flew = true;
                ctx.request_repaint();
                out.moved = true;
            }
            Gesture::Click { pos, modifiers, kind, double } => {
                let ndc = ndc_of(pos, rect);
                if kind == PressKind::Tool {
                    out.intents.push(Intent::ToolClick { mode, pos, ndc, modifiers });
                } else if double {
                    let (origin, direction) = camera_ray(camera, size, ndc);
                    if let Some(hit) = (input.probe)(origin, direction) {
                        fly_to(camera, hit);
                        out.moved = true;
                    }
                } else {
                    out.intents.push(Intent::Select { pos, ndc, op: click_modifier(modifiers) });
                }
            }
            Gesture::SecondaryClick { pos, modifiers } => {
                let ndc = ndc_of(pos, rect);
                let (origin, direction) = camera_ray(camera, size, ndc);
                let hit = (input.probe)(origin, direction);
                if state.prefs.right_click == RightClick::Create && !modifiers.shift && hit.is_some() {
                    out.intents.push(Intent::CreateAt { pos, ndc });
                } else {
                    open_menu = Some(MenuTarget { pos, ndc, hit });
                }
            }
            Gesture::Drag { kind, origin, pos, modifiers, finished } => out.intents.push(match kind {
                PressKind::Tool => Intent::ToolDrag { mode, origin, pos, modifiers, finished },
                _ => Intent::BoxSelect { rect: egui::Rect::from_two_pos(origin, pos), op: click_modifier(modifiers), finished },
            }),
            Gesture::DragCancelled { kind } => {
                out.intents.push(if kind == PressKind::Tool { Intent::ToolCancelled { mode } } else { Intent::BoxCancelled });
            }
            Gesture::Wheel(WheelAction::Speed(notches)) => state.speed.scale(notches),
            Gesture::Wheel(WheelAction::Dolly { forward, right }) => {
                let per_point = state.speed.units_per_second() / DOLLY_POINTS_PER_SECOND;
                camera.dolly(forward * per_point);
                camera.strafe(right * per_point);
                out.moved = true;
            }
            Gesture::Pinch(factor) => {
                camera.dolly(factor.ln() * PINCH_SECONDS * state.speed.units_per_second());
                out.moved = true;
            }
            Gesture::SpeedTap => {
                state.speed.cycle(steps);
                log.push(speed_line(&state));
            }
            Gesture::Key(action) => match action {
                Action::Mode(mode) => {
                    // A mode the phases built so far do not offer is refused.
                    toolbar::set_tool_mode(&ctx, key, mode);
                }
                Action::FrameSelection => match go_to_focus(camera, input.focus) {
                    Ok(()) => out.moved = true,
                    Err(why) => log.push(why.to_owned()),
                },
                Action::SpeedDown => {
                    state.speed.step_down(steps);
                    log.push(speed_line(&state));
                }
                Action::SpeedUp => {
                    state.speed.step_up(steps);
                    log.push(speed_line(&state));
                }
                Action::SnapCamera => open_snap(&mut state, camera, input.focus),
                Action::History(step) => out.intents.push(Intent::History(step)),
                Action::Help => state.help = !state.help,
                Action::Escape => {
                    if state.help {
                        state.help = false;
                    } else if state.snap.is_some() {
                        state.snap = None;
                    } else {
                        out.intents.push(Intent::ClearSelection);
                    }
                }
                Action::SwitchZoneSet => {
                    sidebar::reveal(&ctx, key, CardId::LEVEL);
                    sidebar::level::open_picker(&ctx, key);
                }
                Action::EditTypes => sidebar::reveal(&ctx, key, sidebar::palettes::PALETTES),
                Action::EncounterLabels => {
                    if input.game == Some(GameId::HaloCe) {
                        crate::app::model_preview::next::overlay::ai::toggle_encounter_labels(&ctx, key);
                    }
                }
            },
            Gesture::GrabCursor(on) => {
                // macOS locks the cursor in place; Windows and X11 can only
                // confine it, and motion still arrives as raw mouse motion.
                let grab = match (on, input.platform) {
                    (false, _) => egui::CursorGrab::None,
                    (true, Platform::MacOs) => egui::CursorGrab::Locked,
                    (true, Platform::Other) => egui::CursorGrab::Confined,
                };
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(grab));
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!on));
            }
        }
    }
    camera.speed = state.speed.units_per_second();
    // The pointer readout: a pick per pointer move, never per frame.
    if over
        && !state.gestures.busy()
        && frame.pointer_delta != egui::Vec2::ZERO
        && let Some(pos) = frame.pointer
        && state.probed_at != Some(pos)
    {
        let (origin, direction) = camera_ray(camera, size, ndc_of(pos, rect));
        state.pointer_world = (input.probe)(origin, direction).map(|hit| hit.point);
        state.probed_at = Some(pos);
    }
    // The context menu (§1.3): Sapien has none, a laptop needs one.
    if let Some(target) = open_menu {
        state.menu = Some(target);
    }
    let target = state.menu;
    let mut moved_by_menu = false;
    let shown = egui::Popup::context_menu(response)
        .id(context_menu_id(response))
        .open_memory(open_menu.map(|_| egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(menu_config().style)
        .show(|ui| {
            if let Some(target) = target {
                moved_by_menu = draw_context_menu(ui, &target, &mut *camera, &mut state, &mut *input, &mut log);
            }
        });
    if shown.is_none() {
        state.menu = None;
    }
    out.moved |= moved_by_menu;
    out.moved |= draw_snap_camera(&ctx, rect, key, &mut state, camera);
    if state.help {
        state.help = draw_help(&ctx, rect, key, input.platform);
    }
    // A flight lasts while any of its movement keys stays held, over the
    // view or not (a key repeat of W with Ctrl held is Ctrl+W to the
    // app's shortcuts): it ends on the first frame none is.
    if fresh {
        let moving = frame.held.iter().any(|key| MOVE_KEYS.contains(key));
        state.flying = flew || (state.flying && moving);
    }
    if state.flying {
        claim_flight(&ctx);
    }
    with_viewport_state(&ctx, key, |stored| *stored = state);
    for line in log {
        sidebar::log::push(&ctx, key, LogLevel::Info, line);
    }
    out
}

/// What the level view paints over its picture: the rubber band of a box
/// select in flight and the tool's Space hint. Call it after the level's
/// paint callback is added, or the picture covers them (it is painted in
/// the order shapes were added).
pub fn draw_view_marks(ui: &egui::Ui, rect: egui::Rect, tab_key: &str, space_claim: Option<SpaceClaim>) {
    let state = with_viewport_state(ui.ctx(), tab_key, |state| state.clone());
    let pointer = ui.input(|input| input.pointer.latest_pos());
    draw_rubber_band(ui, rect, &state, pointer);
    if let Some(claim) = space_claim {
        ui.painter_at(rect).text(
            rect.left_top() + egui::vec2(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            claim.hint(),
            egui::FontId::proportional(12.0),
            ui.visuals().weak_text_color(),
        );
    }
}

/// The rubber band of a box select in flight.
fn draw_rubber_band(ui: &egui::Ui, rect: egui::Rect, state: &ViewportState, pointer: Option<egui::Pos2>) {
    let Some(press) = state.gestures.press else { return };
    let Some(pointer) = pointer else { return };
    if !press.dragging || press.kind != PressKind::Select {
        return;
    }
    let band = egui::Rect::from_two_pos(press.origin, pointer);
    let painter = ui.painter_at(rect);
    let stroke = ui.visuals().selection.stroke;
    painter.rect_filled(band, 0.0, ui.visuals().selection.bg_fill.gamma_multiply(0.25));
    painter.rect_stroke(band, 0.0, egui::Stroke::new(1.0, stroke.color), egui::StrokeKind::Middle);
}

/// The camera's items in the context menu, then the other packages'.
/// Whether the camera moved.
fn draw_context_menu(
    ui: &mut egui::Ui,
    target: &MenuTarget,
    camera: &mut FlyingCamera,
    state: &mut ViewportState,
    input: &mut LevelInput<'_>,
    log: &mut Vec<String>,
) -> bool {
    let mut moved = false;
    if let Some(hit) = target.hit
        && ui.button("Fly here").on_hover_text("Stand 2.5 wu back from this point, as a double-click does").clicked()
    {
        fly_to(camera, hit);
        moved = true;
        close_menu(ui);
    }
    let selected = input.focus.is_some();
    if shortcut_menu_button(ui, "Go to selection", None, egui::Modifiers::NONE, egui::Key::F, selected).clicked() {
        moved |= go_to_focus(camera, input.focus).is_ok();
        close_menu(ui);
    }
    let orbit_label = if state.orbit.is_some() { "Stop orbiting" } else { "Orbit the selection" };
    if ui.add_enabled(selected || state.orbit.is_some(), egui::Button::new(orbit_label)).clicked() {
        match toggle_orbit(state, camera, input.focus, input.game) {
            Ok(_) => moved = true,
            Err(why) => log.push(why.to_owned()),
        }
        close_menu(ui);
    }
    if shortcut_menu_button(ui, "Snap camera…", None, egui::Modifiers::COMMAND, egui::Key::G, true).clicked() {
        open_snap(state, camera, input.focus);
        close_menu(ui);
    }
    if ui.button("Bookmark this view").clicked() {
        let index = state.bookmarks.add(camera);
        log.push(format!("Bookmarked the view as {}", state.bookmarks.items[index].name));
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
    moved
}

/// Snap Camera while it is open: X, Y, Z and Go. Whether the camera moved.
fn draw_snap_camera(ctx: &egui::Context, rect: egui::Rect, key: &str, state: &mut ViewportState, camera: &mut FlyingCamera) -> bool {
    let Some(mut point) = state.snap else { return false };
    let mut open = true;
    let mut go = false;
    let mut cancel = false;
    egui::Window::new("Snap Camera")
        .id(egui::Id::unique(("scenario-viewport-snap", key)))
        .collapsible(false)
        .resizable(false)
        .default_pos(rect.center() - egui::vec2(140.0, 50.0))
        .open(&mut open)
        .show(ctx, |ui| {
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
        state.snap = None;
        return true;
    }
    state.snap = if cancel || !open { None } else { Some(point) };
    false
}

/// The bindings overlay (`?`). Whether it stays open.
fn draw_help(ctx: &egui::Context, rect: egui::Rect, key: &str, platform: Platform) -> bool {
    let mut open = true;
    egui::Area::new(egui::Id::unique(("scenario-viewport-help", key)))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min + egui::vec2(12.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width((rect.width() - 48.0).max(240.0));
                ui.horizontal(|ui| {
                    ui.strong("Viewport bindings");
                    if ui.small_button("Close").clicked() {
                        open = false;
                    }
                });
                egui::ScrollArea::vertical().max_height((rect.height() - 72.0).max(120.0)).show(ui, |ui| {
                    egui::Grid::new(("scenario-viewport-help-grid", key)).striped(true).show(ui, |ui| {
                        ui.weak("Action");
                        ui.weak("Baboon");
                        ui.weak("Sapien");
                        ui.end_row();
                        for row in HELP_ROWS {
                            ui.label(row.what);
                            ui.label(help_text(row, platform));
                            ui.weak(row.sapien);
                            ui.end_row();
                        }
                        for binding in KEY_BINDINGS.iter().filter(|binding| binding.on.includes(platform)) {
                            if let Action::Mode(mode) = binding.action
                                && !mode.offered()
                            {
                                continue;
                            }
                            ui.label(binding.what);
                            ui.label(binding.chord.label(platform));
                            ui.weak(binding.sapien);
                            ui.end_row();
                        }
                    });
                });
            });
        });
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transform(m: &[f32; 16], p: [f32; 3]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (row, value) in out.iter_mut().enumerate() {
            *value = m[row] * p[0] + m[4 + row] * p[1] + m[8 + row] * p[2] + m[12 + row];
        }
        out
    }

    #[test]
    fn depth_is_reversed_and_the_target_is_centred() {
        let camera = OrbitCamera::default();
        let m = camera.uniforms(1.5).view_proj;
        let centre = transform(&m, [0.0, 0.0, 0.5]);
        assert!((centre[0] / centre[3]).abs() < 1e-4 && (centre[1] / centre[3]).abs() < 1e-4);
        // Nearer is greater: a point near the camera against one far away.
        let eye = camera.eye();
        let near = transform(&m, [eye[0] * 0.9, eye[1] * 0.9, eye[2] * 0.9 + 0.05]);
        let far = transform(&m, [-eye[0] * 5.0, -eye[1] * 5.0, -eye[2] * 5.0]);
        let (dn, df) = (near[2] / near[3], far[2] / far[3]);
        assert!(dn > df, "near {dn} must be greater than far {df}");
        assert!((0.0..=1.0).contains(&dn) && (0.0..=1.0).contains(&df));
    }

    // The level view's input, driven headlessly (plan §2.6). The pointer
    // slides onto its target over three frames with a clock; the first frame
    // is a warm-up (egui hit-tests against the previous frame).
    mod level {
        use super::super::*;
        use crate::app::model_preview::next::editor::selection::ClickModifier;
        use crate::app::model_preview::next::host::input::Gestures;
        use crate::app::model_preview::next::host::input::gestures::ScrollMeaning;
        use crate::app::model_preview::next::host::sidebar::log::ScenarioLog;
        use blam_tags::math::RealPoint3d;

        const KEY: &str = "tests/viewport.scenario";
        const CENTRE: egui::Pos2 = egui::pos2(400.0, 300.0);

        fn rect() -> egui::Rect {
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))
        }

        struct Rig {
            ctx: egui::Context,
            time: f64,
            camera: FlyingCamera,
            platform: Platform,
            game: Option<GameId>,
            claim: Option<SpaceClaim>,
            focus: Option<Focus>,
            hit: Option<Probe>,
            modifiers: egui::Modifiers,
            intents: Vec<Intent>,
            commands: Vec<egui::ViewportCommand>,
            menu_open: bool,
            /// A widget beside the view (in its top-left corner, away from
            /// the pointer) and whether it asks for the focus next frame.
            other: Other,
            grab_focus: bool,
            text: String,
            other_focused: bool,
            /// Run the app's shortcut table before the view each pass, as
            /// a window's frame does (`take_window_input` before the panes).
            shortcuts: bool,
            /// The frames (counted from the rig's first) on which the table
            /// asked to close the tab.
            closes: Vec<usize>,
            /// The frames on which it asked to undo.
            undos: Vec<usize>,
            frames: usize,
            /// Discard the next frame's first pass and run it again, as egui
            /// does for a new Grid.
            discard: bool,
            /// Leave the view out of the next frame's passes (the tab not drawn).
            hide_view: bool,
        }

        /// What else the rig's page holds.
        #[derive(Clone, Copy, PartialEq)]
        enum Other {
            Nothing,
            /// A focusable non-text widget, as the browser's tag row.
            Button,
            Text,
        }

        impl Rig {
            fn new(platform: Platform) -> Rig {
                let mut rig = Rig {
                    ctx: egui::Context::default(),
                    time: 0.0,
                    camera: FlyingCamera { position: RealPoint3d::default(), yaw: 0.3, pitch: 0.0, fov_y: 1.2, speed: 4.0 },
                    platform,
                    game: Some(GameId::Halo3),
                    claim: None,
                    focus: None,
                    hit: None,
                    modifiers: egui::Modifiers::NONE,
                    intents: Vec::new(),
                    commands: Vec::new(),
                    menu_open: false,
                    other: Other::Nothing,
                    grab_focus: false,
                    text: String::new(),
                    other_focused: false,
                    shortcuts: false,
                    closes: Vec::new(),
                    undos: Vec::new(),
                    frames: 0,
                    discard: false,
                    hide_view: false,
                };
                // Warm-up: the view exists and the pointer rests on it.
                rig.frame(vec![egui::Event::PointerMoved(CENTRE - egui::vec2(20.0, 0.0))]);
                rig.slide(CENTRE);
                rig
            }

            fn frame(&mut self, events: Vec<egui::Event>) {
                self.time += 1.0 / 60.0;
                // This egui takes the held modifiers from an event.
                let events = std::iter::once(egui::Event::ModifiersChanged(self.modifiers)).chain(events).collect();
                let raw = egui::RawInput {
                    screen_rect: Some(rect()),
                    time: Some(self.time),
                    events,
                    ..egui::RawInput::default()
                };
                let (camera, platform, game, claim, focus, hit) =
                    (&mut self.camera, self.platform, self.game, self.claim, self.focus, self.hit);
                let mut intents = Vec::new();
                let mut menu = None;
                let (other, grab, text) = (self.other, std::mem::take(&mut self.grab_focus), &mut self.text);
                let mut other_id = None;
                let (shortcuts, discard, hide_view) = (self.shortcuts, std::mem::take(&mut self.discard), std::mem::take(&mut self.hide_view));
                let (mut closes, mut undos) = (0, 0);
                let output = crate::app::run_ui_test(&self.ctx, raw, |ui| {
                    if shortcuts {
                        use crate::app::editor::state::DeferredFileAction;
                        use crate::app::shell::actions::AppAction;
                        for action in crate::app::shell::actions::pressed_shortcuts(ui.ctx()) {
                            match action {
                                AppAction::Defer(DeferredFileAction::CloseCurrentTab) => closes += 1,
                                AppAction::Undo => undos += 1,
                                _ => {}
                            }
                        }
                    }
                    if discard && ui.ctx().current_pass_index() == 0 {
                        ui.ctx().request_discard("test: a pass run again");
                    }
                    let corner = egui::Rect::from_min_size(egui::pos2(4.0, 4.0), egui::vec2(80.0, 20.0));
                    let widget = match other {
                        Other::Nothing => None,
                        Other::Button => Some(ui.put(corner, egui::Button::new("row"))),
                        Other::Text => Some(ui.put(corner, egui::TextEdit::singleline(text))),
                    };
                    if let Some(widget) = widget {
                        if grab {
                            widget.request_focus();
                        }
                        other_id = Some(widget.id);
                    }
                    if hide_view {
                        return;
                    }
                    let response = level_response(ui, rect(), KEY);
                    let mut probe = |_: [f32; 3], _: [f32; 3]| hit;
                    let mut input = LevelInput {
                        tab_key: KEY,
                        game,
                        level: 1,
                        platform,
                        space_claim: claim,
                        focus,
                        probe: &mut probe,
                        menu_items: None,
                    };
                    intents.extend(level_input(ui, &response, rect(), &mut *camera, &mut input).intents);
                    menu = Some(context_menu_id(&response));
                });
                self.frames += 1;
                if closes > 0 {
                    self.closes.push(self.frames);
                }
                if undos > 0 {
                    self.undos.push(self.frames);
                }
                self.intents.extend(intents);
                self.other_focused = other_id.is_some_and(|id| self.ctx.memory(|memory| memory.focused()) == Some(id));
                self.commands.extend(output.viewport_output.values().flat_map(|viewport| viewport.commands.iter().cloned()));
                self.menu_open = menu.is_some_and(|id| egui::Popup::is_id_open(&self.ctx, id));
            }

            /// Three frames of pointer motion from where it is to `to`.
            fn slide(&mut self, to: egui::Pos2) {
                let from = self.ctx.input(|input| input.pointer.latest_pos()).unwrap_or(to);
                for step in 1..=3 {
                    self.frame(vec![egui::Event::PointerMoved(from + (to - from) * step as f32 / 3.0)]);
                }
            }

            fn button(&mut self, button: egui::PointerButton, pressed: bool) {
                let pos = self.ctx.input(|input| input.pointer.latest_pos()).unwrap_or(CENTRE);
                self.frame(vec![egui::Event::PointerButton { pos, button, pressed, modifiers: self.modifiers }]);
            }

            fn key(&mut self, key: egui::Key, pressed: bool) {
                self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: self.modifiers }]);
            }

            fn wheel(&mut self, unit: egui::MouseWheelUnit, delta: egui::Vec2) {
                self.frame(vec![egui::Event::MouseWheel {
                    unit,
                    delta,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: self.modifiers,
                }]);
            }

            fn speed(&self) -> f32 {
                with_viewport_state(&self.ctx, KEY, |state| state.speed.multiplier)
            }

            fn grabbed(&self) -> bool {
                self.commands.iter().any(|command| {
                    matches!(command, egui::ViewportCommand::CursorGrab(egui::CursorGrab::Locked | egui::CursorGrab::Confined))
                })
            }

            fn selects(&self) -> bool {
                self.intents.iter().any(|intent| matches!(intent, Intent::Select { .. } | Intent::BoxSelect { .. }))
            }
        }

        fn at(camera: &FlyingCamera) -> [f32; 3] {
            [camera.position.x, camera.position.y, camera.position.z]
        }

        #[test]
        fn a_right_click_opens_the_menu_and_a_right_drag_looks() {
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            rig.button(egui::PointerButton::Secondary, true);
            rig.slide(CENTRE + egui::vec2(2.0, 0.0));
            rig.button(egui::PointerButton::Secondary, false);
            assert!(rig.menu_open, "a press and release under 4 pt opens the menu");
            assert_eq!(rig.camera, before, "and leaves the camera");
            // Control: past the threshold it looks, and no menu opens.
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            rig.button(egui::PointerButton::Secondary, true);
            rig.slide(CENTRE + egui::vec2(40.0, 0.0));
            rig.button(egui::PointerButton::Secondary, false);
            assert!(!rig.menu_open);
            assert!(rig.camera.yaw != before.yaw, "the drag turned the camera");
            assert_eq!(at(&rig.camera), at(&before), "looking does not move it");
        }

        #[test]
        fn an_option_drag_looks_and_leaves_the_selection() {
            let mut rig = Rig::new(Platform::MacOs);
            let before = rig.camera;
            rig.modifiers = egui::Modifiers { alt: true, ..egui::Modifiers::NONE };
            rig.button(egui::PointerButton::Primary, true);
            rig.slide(CENTRE + egui::vec2(30.0, 12.0));
            rig.button(egui::PointerButton::Primary, false);
            assert!(rig.camera.yaw != before.yaw && rig.camera.pitch != before.pitch, "it looked");
            assert!(!rig.selects(), "no click, no box: {:?}", rig.intents);
            // Control: the same drag without Option boxes (Select mode; the
            // view opens in Look mode, so the control picks Select).
            let mut rig = Rig::new(Platform::MacOs);
            assert!(toolbar::set_tool_mode(&rig.ctx, KEY, toolbar::ToolMode::Select));
            let before = rig.camera;
            rig.button(egui::PointerButton::Primary, true);
            rig.slide(CENTRE + egui::vec2(30.0, 12.0));
            rig.button(egui::PointerButton::Primary, false);
            assert_eq!(rig.camera, before);
            assert!(rig.intents.iter().any(|intent| matches!(intent, Intent::BoxSelect { finished: true, .. })));
        }

        #[test]
        fn space_held_grabs_the_cursor_and_looks() {
            let mut rig = Rig::new(Platform::MacOs);
            let before = rig.camera;
            rig.key(egui::Key::Space, true);
            rig.slide(CENTRE + egui::vec2(25.0, 0.0));
            assert!(rig.grabbed(), "the cursor grab was asked for");
            assert!(rig.camera.yaw != before.yaw, "motion looked");
            rig.key(egui::Key::Space, false);
            assert!(rig.commands.iter().any(|c| matches!(c, egui::ViewportCommand::CursorGrab(egui::CursorGrab::None))));
            // Control: with cluster paint's claim on Space, it does not look.
            let mut rig = Rig::new(Platform::MacOs);
            rig.claim = Some(SpaceClaim::ClusterPaint);
            let before = rig.camera;
            rig.key(egui::Key::Space, true);
            rig.slide(CENTRE + egui::vec2(25.0, 0.0));
            assert!(!rig.grabbed());
            assert_eq!(rig.camera, before);
        }

        #[test]
        fn ctrl_click_is_the_secondary_click_on_macos_only() {
            let mut rig = Rig::new(Platform::MacOs);
            rig.modifiers = egui::Modifiers { ctrl: true, ..egui::Modifiers::NONE };
            rig.button(egui::PointerButton::Primary, true);
            rig.button(egui::PointerButton::Primary, false);
            assert!(rig.menu_open, "Ctrl+click opens the menu on macOS");
            assert!(!rig.selects());
            // Control: on Windows the same event toggles the selection.
            let mut rig = Rig::new(Platform::Other);
            rig.modifiers = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };
            rig.button(egui::PointerButton::Primary, true);
            rig.button(egui::PointerButton::Primary, false);
            assert!(!rig.menu_open);
            assert!(
                rig.intents.iter().any(|intent| matches!(intent, Intent::Select { op: ClickModifier::Toggle, .. })),
                "{:?}",
                rig.intents
            );
        }

        #[test]
        fn a_wheel_notch_scales_the_speed_and_a_trackpad_scroll_dollies() {
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            rig.wheel(egui::MouseWheelUnit::Line, egui::vec2(0.0, 1.0));
            assert!((rig.speed() - 1.3).abs() < 1e-5, "one notch: ×1.3, got {}", rig.speed());
            assert_eq!(at(&rig.camera), at(&before), "and nothing moved");
            // Control: the same delta in points (a trackpad) moves the camera and keeps the speed.
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            rig.wheel(egui::MouseWheelUnit::Point, egui::vec2(0.0, 1.0));
            assert_eq!(rig.speed(), 1.0);
            assert!(rig.camera.depth_of(at(&before)) < 0.0, "it went forward");
            // The preference turns a trackpad into Sapien's speed wheel.
            let mut rig = Rig::new(Platform::Other);
            with_viewport_state(&rig.ctx, KEY, |state| state.prefs.scroll = ScrollMeaning::Speed);
            rig.wheel(egui::MouseWheelUnit::Point, egui::vec2(0.0, 40.0));
            assert!((rig.speed() - 1.3).abs() < 1e-5);
        }

        #[test]
        fn the_view_takes_the_scroll_over_it_and_leaves_the_rest_for_the_page() {
            // What a scroll area drawn after the view would still see.
            let left = |rig: &Rig| {
                rig.ctx.input(|input| {
                    (input.smooth_scroll_delta, input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. })))
                })
            };
            let mut rig = Rig::new(Platform::Other);
            rig.wheel(egui::MouseWheelUnit::Point, egui::vec2(0.0, -40.0));
            assert_eq!(left(&rig), (egui::Vec2::ZERO, false), "the view took the scroll it dollied with");
            rig.frame(vec![egui::Event::Zoom(1.2)]);
            assert!(!rig.ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Zoom(_)))), "and the pinch");
            // Control: with the pointer off the view the scroll is left alone.
            rig.frame(vec![egui::Event::PointerGone]);
            rig.frame(Vec::new());
            rig.wheel(egui::MouseWheelUnit::Point, egui::vec2(0.0, -40.0));
            assert!(left(&rig).1, "the wheel event is still there for the page");
        }

        fn shift_taps(game: GameId, taps: usize) -> f32 {
            let mut rig = Rig::new(Platform::Other);
            rig.game = Some(game);
            for _ in 0..taps {
                rig.modifiers = egui::Modifiers { shift: true, ..egui::Modifiers::NONE };
                rig.frame(Vec::new());
                rig.modifiers = egui::Modifiers::NONE;
                rig.frame(Vec::new());
            }
            let logged = with_tab_state::<ScenarioLog, _>(&rig.ctx, KEY, |log| log.text());
            assert_eq!(logged.matches("Camera speed is now").count(), taps, "each tap is logged");
            rig.speed()
        }

        #[test]
        fn a_shift_tap_steps_each_games_table() {
            assert_eq!(shift_taps(GameId::Halo3, 1), 5.0);
            assert_eq!(shift_taps(GameId::Halo3, 2), 14.0);
            assert_eq!(shift_taps(GameId::HaloCe, 5), 1.0, "CE's five steps wrap");
            // H4's six-entry table is back at 1 after six taps; Reach's five-entry one is not.
            assert_eq!(shift_taps(GameId::Halo4, 6), 1.0);
            assert_eq!(shift_taps(GameId::HaloReach, 6), 5.0);
        }

        const SHIFT: egui::Modifiers = egui::Modifiers { shift: true, ..egui::Modifiers::NONE };

        /// The key event this egui sends for the Shift key itself, beside
        /// the modifier change (egui-winit maps the physical ShiftLeft).
        fn shift_key(pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
            egui::Event::Key { key: egui::Key::ShiftLeft, physical_key: Some(egui::Key::ShiftLeft), pressed, repeat: false, modifiers }
        }

        /// The user's case (macOS, the app): a quick Shift tap arrives as
        /// the modifier change and a ShiftLeft key event, down in one frame
        /// and up in the next. The key event of Shift itself spoiled every
        /// tap, so the speed stayed at 1×.
        #[test]
        fn a_shift_tap_with_its_own_key_events_steps_the_speed() {
            let mut rig = Rig::new(Platform::MacOs);
            rig.modifiers = SHIFT;
            rig.frame(vec![shift_key(true, SHIFT)]);
            rig.modifiers = egui::Modifiers::NONE;
            rig.frame(vec![shift_key(false, egui::Modifiers::NONE)]);
            assert_eq!(rig.speed(), 5.0, "one tap: Halo 3's next step");
            // Control: Shift with W pressed between is a boost, no tap.
            rig.modifiers = SHIFT;
            rig.frame(vec![shift_key(true, SHIFT)]);
            rig.frame(vec![egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: true, repeat: false, modifiers: SHIFT }]);
            rig.frame(vec![egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: false, repeat: false, modifiers: SHIFT }]);
            rig.modifiers = egui::Modifiers::NONE;
            rig.frame(vec![shift_key(false, egui::Modifiers::NONE)]);
            assert_eq!(rig.speed(), 5.0, "Shift used with W is a boost, not a tap");
        }

        /// A tap whose down and up land in one frame (a slow frame on a big
        /// level): the per-frame modifiers end where they began, so only the
        /// frame's events in order show the tap. Control: the same frame read
        /// by the per-frame sample alone (no events, the modifiers as they
        /// ended) is no tap.
        #[test]
        fn a_shift_tap_inside_one_frame_steps_the_speed() {
            let mut rig = Rig::new(Platform::MacOs);
            rig.frame(vec![
                egui::Event::ModifiersChanged(SHIFT),
                shift_key(true, SHIFT),
                shift_key(false, egui::Modifiers::NONE),
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ]);
            assert_eq!(rig.speed(), 5.0);
            // The machine on that frame with its events in order, then the
            // control: the same frame as the per-frame sample alone sees it.
            use crate::app::model_preview::next::host::input::gestures::ShiftStep;
            let situation = Situation { platform: Platform::MacOs, mode: toolbar::ToolMode::Look, space_claimed: false, scroll: ScrollMeaning::Auto };
            let ordered = FrameInput {
                time: 1.0,
                over: true,
                keyboard_free: true,
                zoom: 1.0,
                shift_steps: vec![ShiftStep::Shift(true), ShiftStep::Shift(false)],
                ..FrameInput::default()
            };
            assert!(Gestures::default().step(&ordered, situation).contains(&Gesture::SpeedTap));
            let sampled = FrameInput { shift_steps: Vec::new(), ..ordered };
            assert!(!Gestures::default().step(&sampled, situation).contains(&Gesture::SpeedTap), "control");
        }

        /// No frame between the down and the up (the app repaints only on
        /// input): the tap is timed by the two frames' clocks.
        #[test]
        fn a_shift_tap_across_a_gap_without_frames_is_timed_by_its_frames() {
            let mut rig = Rig::new(Platform::MacOs);
            rig.modifiers = SHIFT;
            rig.frame(vec![shift_key(true, SHIFT)]);
            rig.time += 0.15;
            rig.modifiers = egui::Modifiers::NONE;
            rig.frame(vec![shift_key(false, egui::Modifiers::NONE)]);
            assert_eq!(rig.speed(), 5.0, "0.17 s down is a tap");
            // Control: held 0.4 s is no tap.
            rig.modifiers = SHIFT;
            rig.frame(vec![shift_key(true, SHIFT)]);
            rig.time += 0.4;
            rig.modifiers = egui::Modifiers::NONE;
            rig.frame(vec![shift_key(false, egui::Modifiers::NONE)]);
            assert_eq!(rig.speed(), 5.0);
        }

        /// Shift held while flying boosts ×4 (and is no tap).
        #[test]
        fn shift_held_while_flying_boosts_and_is_no_tap() {
            let flown = |shift: bool| {
                let mut rig = Rig::new(Platform::MacOs);
                let before = at(&rig.camera);
                rig.modifiers = if shift { SHIFT } else { egui::Modifiers::NONE };
                if shift {
                    rig.frame(vec![shift_key(true, SHIFT)]);
                }
                rig.key(egui::Key::W, true);
                for _ in 0..5 {
                    rig.frame(Vec::new());
                }
                rig.key(egui::Key::W, false);
                rig.modifiers = egui::Modifiers::NONE;
                rig.frame(if shift { vec![shift_key(false, egui::Modifiers::NONE)] } else { Vec::new() });
                let after = at(&rig.camera);
                let distance = (0..3).map(|i| (after[i] - before[i]).powi(2)).sum::<f32>().sqrt();
                (distance, rig.speed())
            };
            let (boosted, speed) = flown(true);
            let (plain, _) = flown(false);
            assert_eq!(speed, 1.0, "no tap");
            assert!(plain > 0.0 && (boosted / plain - 4.0).abs() < 0.2, "×4: {boosted} against {plain}");
        }

        /// The user's case: the tag was opened from the browser, whose row
        /// kept the focus (egui lets go of it on a click, never on a look
        /// drag), so `[` and `]` over the view did nothing until a click in
        /// it. The pointer over the view takes the keys from it.
        #[test]
        fn the_view_takes_the_keys_from_a_focused_row_and_a_text_field_keeps_them() {
            let mut rig = Rig::new(Platform::MacOs);
            rig.other = Other::Button;
            rig.grab_focus = true;
            rig.frame(Vec::new());
            rig.key(egui::Key::CloseBracket, true);
            rig.key(egui::Key::CloseBracket, false);
            assert_eq!(rig.speed(), 5.0, "] stepped the speed");
            assert!(!rig.other_focused, "the row let go of the focus");
            // Control: a text field keeps the keys while the pointer only rests on the view.
            let mut rig = Rig::new(Platform::MacOs);
            rig.other = Other::Text;
            rig.grab_focus = true;
            rig.frame(Vec::new());
            rig.key(egui::Key::CloseBracket, true);
            rig.key(egui::Key::CloseBracket, false);
            assert_eq!(rig.speed(), 1.0, "the field has the keyboard");
            assert!(rig.other_focused);
            // ...until a press in the view (a look drag's press is enough).
            rig.button(egui::PointerButton::Secondary, true);
            assert!(!rig.other_focused);
            rig.button(egui::PointerButton::Secondary, false);
            rig.key(egui::Key::CloseBracket, true);
            assert_eq!(rig.speed(), 5.0);
        }

        #[test]
        fn a_double_click_flies_to_the_hit() {
            let mut rig = Rig::new(Platform::Other);
            let hit = [12.0, 3.0, -1.0];
            rig.hit = Some(Probe { point: hit, object: None });
            for _ in 0..2 {
                rig.button(egui::PointerButton::Primary, true);
                rig.button(egui::PointerButton::Primary, false);
            }
            let f = rig.camera.forward();
            let expected = [hit[0] - 2.5 * f[0], hit[1] - 2.5 * f[1], hit[2] - 2.5 * f[2]];
            assert!(at(&rig.camera).iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4), "{:?} vs {expected:?}", at(&rig.camera));
            // A double-click on an object goes to its origin.
            let mut rig = Rig::new(Platform::Other);
            rig.hit = Some(Probe { point: hit, object: Some([0.0, 10.0, 0.0]) });
            for _ in 0..2 {
                rig.button(egui::PointerButton::Primary, true);
                rig.button(egui::PointerButton::Primary, false);
            }
            assert!((rig.camera.depth_of([0.0, 10.0, 0.0]) - 2.5).abs() < 1e-4);
            // Control: on the sky (no hit) the camera stays.
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            for _ in 0..2 {
                rig.button(egui::PointerButton::Primary, true);
                rig.button(egui::PointerButton::Primary, false);
            }
            assert_eq!(rig.camera, before);
        }

        #[test]
        fn g_frames_the_selection_and_an_f_tap_does_not() {
            let mut rig = Rig::new(Platform::Other);
            rig.focus = Some(Focus { center: [5.0, 5.0, 1.0], radius: 0.5 });
            rig.key(egui::Key::G, true);
            rig.key(egui::Key::G, false);
            assert!((rig.camera.depth_of([5.0, 5.0, 1.0]) - 2.5).abs() < 1e-4, "2.5 wu back from a small selection");
            // Control: with a selection, a quick F only sinks (x, y kept).
            let mut rig = Rig::new(Platform::Other);
            rig.focus = Some(Focus { center: [5.0, 5.0, 1.0], radius: 0.5 });
            let before = rig.camera;
            rig.key(egui::Key::F, true);
            rig.key(egui::Key::F, false);
            assert_eq!([rig.camera.position.x, rig.camera.position.y], [before.position.x, before.position.y]);
            assert!(rig.camera.position.z <= before.position.z);
            // With nothing selected, G stays and the log says why.
            let mut rig = Rig::new(Platform::Other);
            let before = rig.camera;
            rig.key(egui::Key::G, true);
            rig.key(egui::Key::G, false);
            assert_eq!(rig.camera, before);
            let logged = with_tab_state::<ScenarioLog, _>(&rig.ctx, KEY, |log| log.text());
            assert!(logged.contains(NOTHING_SELECTED), "{logged}");
        }

        #[test]
        fn orbit_with_an_empty_selection_is_refused() {
            let mut state = ViewportState::default();
            let mut camera = FlyingCamera { position: RealPoint3d { x: -6.0, y: 0.0, z: 0.0 }, fov_y: 1.2, ..FlyingCamera::default() };
            let before = camera;
            assert_eq!(toggle_orbit(&mut state, &mut camera, None, Some(GameId::Halo3)), Err(NOTHING_SELECTED));
            assert_eq!(state.orbit, None);
            assert_eq!(camera, before, "a refusal moves nothing");
            // Control: with a selection it starts, facing the pivot, and a second toggle stops it.
            let focus = Focus { center: [0.0, 3.0, 0.0], radius: 1.0 };
            assert_eq!(toggle_orbit(&mut state, &mut camera, Some(focus), Some(GameId::Halo3)), Ok(true));
            assert_eq!(state.orbit, Some(focus.center));
            let to: [f32; 3] = [6.0, 3.0, 0.0];
            let distance = (to[0] * to[0] + to[1] * to[1]).sqrt();
            assert!((camera.depth_of(focus.center) - distance).abs() < 1e-3, "the pivot is straight ahead");
            assert_eq!(toggle_orbit(&mut state, &mut camera, None, Some(GameId::Halo3)), Ok(false));
            assert_eq!(state.orbit, None);
        }

        #[test]
        fn a_look_while_orbiting_turns_about_the_selection() {
            let mut rig = Rig::new(Platform::Other);
            let focus = Focus { center: [10.0, 0.0, 0.0], radius: 1.0 };
            rig.focus = Some(focus);
            with_viewport_state(&rig.ctx, KEY, |state| state.orbit = Some(focus.center));
            let distance = |camera: &FlyingCamera| {
                let p = at(camera);
                ((p[0] - 10.0).powi(2) + p[1].powi(2) + p[2].powi(2)).sqrt()
            };
            let before = distance(&rig.camera);
            rig.button(egui::PointerButton::Secondary, true);
            rig.slide(CENTRE + egui::vec2(60.0, 0.0));
            rig.button(egui::PointerButton::Secondary, false);
            assert!((distance(&rig.camera) - before).abs() < 1e-3, "the distance to the pivot is kept");
            assert!(at(&rig.camera)[1].abs() > 0.1, "the camera swung round");
            // Control: losing the selection ends the orbit.
            rig.focus = None;
            rig.frame(Vec::new());
            assert_eq!(with_viewport_state(&rig.ctx, KEY, |state| state.orbit), None);
        }

        // Ctrl+W while flying (a Discord report: "I end up holding Ctrl+W
        // to move, which causes the whole tag to close after a few
        // seconds"). Driven as the OS sends it: a held key repeats about
        // 30 times a second after a delay, every repeat a pressed event with
        // the modifiers held then; the app's shortcut table runs before the
        // view each frame, as a window's frame runs it.

        fn ctrl() -> egui::Modifiers {
            egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE }
        }

        fn press(key: egui::Key, modifiers: egui::Modifiers, repeat: bool) -> egui::Event {
            egui::Event::Key { key, physical_key: None, pressed: true, repeat, modifiers }
        }

        fn release(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }
        }

        /// `seconds` of 60 Hz frames with `key` held, a repeat every other
        /// frame; `each` may change a frame first (its index given).
        fn hold(rig: &mut Rig, key: egui::Key, seconds: f64, mut each: impl FnMut(&mut Rig, usize) -> Vec<egui::Event>) {
            for i in 0..(seconds * 60.0) as usize {
                let mut events = each(rig, i);
                if i % 2 == 1 {
                    events.push(press(key, rig.modifiers, true));
                }
                rig.frame(events);
            }
        }

        fn shortcut_rig() -> Rig {
            let mut rig = Rig::new(Platform::Other);
            rig.shortcuts = true;
            rig
        }

        #[test]
        fn w_held_then_ctrl_flies_for_seconds_and_never_closes() {
            let mut rig = shortcut_rig();
            let before = rig.camera;
            rig.frame(vec![press(egui::Key::W, egui::Modifiers::NONE, false)]);
            // The OS's repeat delay, then Ctrl on a frame of its own.
            hold(&mut rig, egui::Key::W, 0.5, |_, _| Vec::new());
            rig.modifiers = ctrl();
            rig.frame(Vec::new());
            hold(&mut rig, egui::Key::W, 4.0, |_, _| Vec::new());
            assert_eq!(rig.closes, Vec::<usize>::new(), "frames that closed the tab");
            assert!(rig.camera.depth_of(at(&before)) < 0.0, "it flew forward");
        }

        #[test]
        fn ctrl_pressed_on_the_frame_of_a_w_repeat_does_not_close() {
            // Ctrl lands in the same frame as the next repeat: the frame
            // before flew without the boost.
            let mut rig = shortcut_rig();
            rig.frame(vec![press(egui::Key::W, egui::Modifiers::NONE, false)]);
            hold(&mut rig, egui::Key::W, 0.5, |_, _| Vec::new());
            rig.modifiers = ctrl();
            rig.frame(vec![press(egui::Key::W, ctrl(), true)]);
            hold(&mut rig, egui::Key::W, 4.0, |_, _| Vec::new());
            assert_eq!(rig.closes, Vec::<usize>::new(), "frames that closed the tab");
        }

        #[test]
        fn ctrl_then_w_from_rest_closes_once_and_its_repeats_fly() {
            // Ctrl+W from rest is the close (Baboon's tabs; muscle memory).
            let mut rig = shortcut_rig();
            rig.modifiers = ctrl();
            rig.frame(Vec::new());
            let pressed_at = rig.frames + 1;
            rig.frame(vec![press(egui::Key::W, ctrl(), false)]);
            hold(&mut rig, egui::Key::W, 4.0, |_, _| Vec::new());
            assert_eq!(rig.closes, vec![pressed_at], "the press from rest closes; none of its repeats do");
        }

        #[test]
        fn a_w_press_while_another_movement_key_flies_does_not_close() {
            let mut rig = shortcut_rig();
            rig.modifiers = ctrl();
            rig.frame(vec![press(egui::Key::A, ctrl(), false)]);
            hold(&mut rig, egui::Key::A, 0.5, |_, _| Vec::new());
            rig.frame(vec![press(egui::Key::W, ctrl(), false)]);
            hold(&mut rig, egui::Key::W, 3.0, |_, _| Vec::new());
            assert_eq!(rig.closes, Vec::<usize>::new(), "frames that closed the tab");
        }

        #[test]
        fn the_pointer_leaving_the_view_mid_flight_does_not_close() {
            let mut rig = shortcut_rig();
            rig.frame(vec![press(egui::Key::W, egui::Modifiers::NONE, false)]);
            hold(&mut rig, egui::Key::W, 0.5, |_, _| Vec::new());
            rig.modifiers = ctrl();
            hold(&mut rig, egui::Key::W, 1.0, |_, _| Vec::new());
            // Off the view (past the window's edge), then gone.
            hold(&mut rig, egui::Key::W, 2.0, |_, i| match i {
                0 => vec![egui::Event::PointerMoved(egui::pos2(900.0, 300.0))],
                30 => vec![egui::Event::PointerGone],
                _ => Vec::new(),
            });
            assert_eq!(rig.closes, Vec::<usize>::new(), "frames that closed the tab");
        }

        #[test]
        fn discarded_passes_and_still_frames_mid_flight_do_not_close() {
            let mut rig = shortcut_rig();
            rig.frame(vec![press(egui::Key::W, egui::Modifiers::NONE, false)]);
            rig.modifiers = ctrl();
            hold(&mut rig, egui::Key::W, 4.0, |rig, i| {
                // A pass run again every fifth frame; every seventh a frame
                // with no time passing (a repaint at the same instant).
                rig.discard = i % 5 == 0;
                if i % 7 == 0 {
                    rig.time -= 1.0 / 60.0;
                }
                Vec::new()
            });
            assert_eq!(rig.closes, Vec::<usize>::new(), "frames that closed the tab");
        }

        #[test]
        fn after_the_movement_keys_are_let_go_ctrl_w_closes_again() {
            let mut rig = shortcut_rig();
            rig.modifiers = ctrl();
            rig.frame(vec![press(egui::Key::D, ctrl(), false)]);
            hold(&mut rig, egui::Key::D, 1.0, |_, _| Vec::new());
            rig.frame(vec![release(egui::Key::D, ctrl())]);
            rig.frame(Vec::new());
            let pressed_at = rig.frames + 1;
            rig.frame(vec![press(egui::Key::W, ctrl(), false)]);
            assert_eq!(rig.closes, vec![pressed_at]);
            // Control: Ctrl+Z mid-flight is still the undo's (no movement key).
            let mut rig = shortcut_rig();
            rig.modifiers = ctrl();
            rig.frame(vec![press(egui::Key::W, ctrl(), false)]);
            hold(&mut rig, egui::Key::W, 1.0, |_, _| Vec::new());
            rig.frame(vec![press(egui::Key::Z, ctrl(), false)]);
            assert_eq!(rig.undos, vec![rig.frames]);
        }

        #[test]
        fn cmd_w_while_flying_on_a_mac_closes() {
            // Cmd is never a boost: Cmd+W mid-flight is the close.
            let mut rig = Rig::new(Platform::MacOs);
            rig.shortcuts = true;
            rig.frame(vec![press(egui::Key::W, egui::Modifiers::NONE, false)]);
            hold(&mut rig, egui::Key::W, 0.5, |_, _| Vec::new());
            rig.modifiers = egui::Modifiers { mac_cmd: true, command: true, ..egui::Modifiers::NONE };
            rig.frame(Vec::new());
            let repeated_at = rig.frames + 1;
            rig.frame(vec![press(egui::Key::W, rig.modifiers, true)]);
            assert_eq!(rig.closes, vec![repeated_at]);
        }

        #[test]
        fn letterbox_keeps_the_locked_aspect() {
            let wide = letterbox(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 400.0)), LOCKED_ASPECT);
            assert!((wide.width() / wide.height() - LOCKED_ASPECT).abs() < 1e-4 && wide.height() == 400.0);
            let tall = letterbox(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 1000.0)), LOCKED_ASPECT);
            assert!((tall.width() / tall.height() - LOCKED_ASPECT).abs() < 1e-4 && tall.width() == 400.0);
        }
    }
}
