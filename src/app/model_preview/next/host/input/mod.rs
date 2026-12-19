//! The scenario viewport's input: the bindings table, the gesture machine
//! and the per-tab state they keep. Owned by P1-B.
//!
//! Laptop first (plan §2): every camera action works with a one-button
//! pointer or a trackpad and the keyboard, with Sapien's bindings kept where
//! they need no middle button and no wheel. [`bindings`] holds every
//! binding in one table; [`gestures`] turns a frame of egui input into
//! gestures; the viewport ([`super::viewport::level_input`]) applies them.

pub mod bindings;
pub mod gestures;

use eframe::egui;

pub use bindings::{Action, HistoryStep, Platform};
pub use gestures::{Gestures, ScrollMeaning};

use super::state::with_tab_state;
use crate::app::model_preview::next::camera::bookmarks::Bookmarks;
use crate::app::model_preview::next::editor::selection::ClickModifier;
use blam_tags::math::real_math::Aabb;
use crate::app::model_preview::next::host::toolbar::ToolMode;
use bindings::{SPEED_MAX, SPEED_MIN, WHEEL_SPEED_STEP};

/// What a right-click on geometry does (a preference, §2.4).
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

/// The input preferences, per tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputPrefs {
    pub scroll: ScrollMeaning,
    pub right_click: RightClick,
    /// H4's Invert mouse look.
    pub invert_look: bool,
    /// H3+ Lock aspect ratio: the view keeps 16:9 inside its rect.
    pub lock_aspect: bool,
    /// The status strip under the view (View > Status readouts).
    pub hide_readouts: bool,
}

/// The tool's own meaning for Space, which then does not look (§2.2).
#[allow(dead_code, reason = "the P3/P4 tools (CE Place, cluster paint, camera points) claim Space")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceClaim {
    /// CE Place: create at the cursor.
    CePlace,
    /// Cluster paint: apply.
    ClusterPaint,
    /// Camera points: set to the current camera.
    CameraPoint,
}

impl SpaceClaim {
    /// The toolbar hint for it.
    pub fn hint(self) -> &'static str {
        match self {
            SpaceClaim::CePlace => "Space creates at the cursor (look: right-drag or Option/Alt+drag)",
            SpaceClaim::ClusterPaint => "Space applies the paint (look: right-drag or Option/Alt+drag)",
            SpaceClaim::CameraPoint => "Space sets the camera point (look: right-drag or Option/Alt+drag)",
        }
    }
}

/// Where the selection is, for Go To, framing, orbit and Snap Camera:
/// the panel builds it from P1-C's selection (`None`: nothing selected).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    /// The selection's centre (one element: its origin).
    pub center: [f32; 3],
    /// A sphere around the selection's centre holding all of it.
    pub radius: f32,
}

impl Focus {
    /// The focus of a selection whose elements have `boxes` (P1-C's
    /// `PlacementIndex::world_box` of each): the sphere around their union.
    /// `None` for no boxes.
    pub fn of_boxes(boxes: impl IntoIterator<Item = Aabb>) -> Option<Focus> {
        let union = boxes.into_iter().filter(|b| !b.is_empty()).fold(Aabb::EMPTY, Aabb::union);
        (!union.is_empty()).then(|| Focus { center: union.center(), radius: union.radius() })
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

/// The camera's speed: a multiplier of the level's base (the start
/// camera's speed, wu/s), as Sapien's "Camera Speed: Nx".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    /// The level the base was taken from.
    pub level: Option<u64>,
    pub base: f32,
    pub multiplier: f32,
}

impl Default for Speed {
    fn default() -> Self {
        Speed { level: None, base: 1.0, multiplier: 1.0 }
    }
}

impl Speed {
    /// Take the base from `camera_speed` when `level` is new (a level's
    /// start camera arrives with its own speed); the multiplier is kept
    /// across loads, as Sapien keeps it across zone-set switches.
    pub fn sync(&mut self, level: u64, camera_speed: f32) {
        if self.level != Some(level) {
            self.level = Some(level);
            self.base = if camera_speed > 0.0 { camera_speed } else { 1.0 };
        }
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

/// What the viewport asks of the selection and the tools this frame
/// (P1-C applies the selection ones; P3/P4 the tool ones).
#[allow(dead_code, reason = "the tool and create intents' fields are read by the P3/P4 tools")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Intent {
    /// Pick at `ndc` and change the selection by `op`.
    Select { pos: egui::Pos2, ndc: [f32; 2], op: ClickModifier },
    /// A rubber band from the press to the pointer (screen points), in
    /// flight or `finished`; P1-C selects every element whose screen box is
    /// inside on finish.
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
    /// preference, or the menu's "Create here"; P3).
    CreateAt { pos: egui::Pos2, ndc: [f32; 2] },
    History(HistoryStep),
    /// Esc with no drag in flight.
    ClearSelection,
}

/// Where the context menu was opened.
#[allow(dead_code, reason = "the screen place is read by the P3 menu items (Create here, Paste here)")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuTarget {
    pub pos: egui::Pos2,
    pub ndc: [f32; 2],
    pub hit: Option<Probe>,
}

/// The viewport's per-tab state, in egui memory by tag key.
#[derive(Clone, Debug, Default)]
pub struct ViewportState {
    pub gestures: Gestures,
    pub prefs: InputPrefs,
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
    pub probed_at: Option<egui::Pos2>,
    /// The context menu's target while it is open.
    pub menu: Option<MenuTarget>,
    /// Snap Camera's fields while it is open.
    pub snap: Option<[f32; 3]>,
    pub help: bool,
    pub bookmarks: Bookmarks,
    /// The egui frame whose input was last read (a discarded pass that
    /// runs again must not fly twice).
    pub last_frame: Option<u64>,
    /// The camera is flying: it flew on a frame since which one of the
    /// movement keys has stayed held (the pointer may have left the view).
    pub flying: bool,
    /// The level view's horizontal field of view in degrees, set in the
    /// Camera card; `None` is the game's own default
    /// (`camera::game_fov::default_horizontal_fov_degrees`).
    pub fov_degrees: Option<f32>,
}

/// Drop the old picture's hit, including a press whose release could
/// otherwise arrive after a replacement has already been presented.
pub(super) fn cancel_picking(ctx: &egui::Context, tab_key: &str) {
    with_viewport_state(ctx, tab_key, |state| {
        state.gestures.cancel_picking();
        state.menu = None;
        state.probed_at = None;
        state.pointer_world = None;
    });
}

/// The level camera's vertical field of view (radians) for `game` in a view
/// `size` pixels: the Camera card's horizontal field of view (else the
/// game's default) as the game builds its render camera
/// (`camera::game_fov::game_vertical_fov`). Without a game, the free
/// camera's own.
pub fn level_fov_y(game: Option<crate::core::game::GameId>, fov_degrees: Option<f32>, size: [u32; 2]) -> f32 {
    use blam_sim::render::render_cameras::default_horizontal_fov_degrees;
    use blam_sim::render::render_cameras::game_vertical_fov;
    let Some(game) = game else { return blam_sim::camera::flying_camera::FLYING_CAMERA_FOV_Y };
    let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
    game_vertical_fov(game, fov_degrees.unwrap_or_else(|| default_horizontal_fov_degrees(game)), aspect)
}

/// Run `f` on the tab's viewport state. `f` runs inside egui's memory
/// lock: it must not call into the context.
pub fn with_viewport_state<R>(ctx: &egui::Context, tab_key: &str, f: impl FnOnce(&mut ViewportState) -> R) -> R {
    with_tab_state::<ViewportState, R>(ctx, tab_key, f)
}

/// The frame on which a viewport was last flying, for [`claims_shortcut`].
#[derive(Clone, Copy, Debug, Default)]
struct FlyingClaim(u64);

fn flying_claim_id() -> egui::Id {
    egui::Id::unique("scenario-viewport-flying")
}

/// Record that a viewport is flying this frame (a movement key it flew with
/// is still held).
pub(super) fn claim_flight(ctx: &egui::Context) {
    // Read before the memory lock (a context call inside it deadlocks).
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|data| data.insert_temp(flying_claim_id(), FlyingClaim(frame)));
}

/// Whether the app's shortcut for `key` must stand down while `modifiers`
/// (the modifiers held now, not the shortcut's pattern) are down, because a
/// scenario viewport is flying (Ctrl is Sapien's ×10 boost): on Windows and
/// Linux Ctrl+W closes the tab and Ctrl+S saves, and a key repeat of the W
/// being flown with, once Ctrl is down, would close the tab. Only the
/// movement keys, only with Ctrl as the command, only while the viewport
/// was flying on the previous frame: from the frame it flew (boosted or
/// not) until every movement key is let go, the pointer on the view or
/// not. Ctrl+W from rest still closes. The app's shortcut table, which runs
/// before the view each frame, consults it (a lead line in
/// `shell/actions.rs`).
pub fn claims_shortcut(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> bool {
    if !modifiers.ctrl || modifiers.mac_cmd || !bindings::MOVE_KEYS.contains(&key) {
        return false;
    }
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|data| data.get_temp::<FlyingClaim>(flying_claim_id())).is_some_and(|FlyingClaim(at)| at + 1 >= frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::game::GameId;
    use bindings::speed_steps;

    /// The level camera takes the game's field of view: Halo 4 at 16:9 is
    /// 0.785 of the observer's 62.54° at its 4/3 (≈ 49.10°), a Camera card setting of
    /// 90° wider; the control: no game keeps the free camera's 70°.
    #[test]
    fn the_level_camera_takes_the_games_field_of_view() {
        let h4 = level_fov_y(Some(GameId::Halo4), None, [1920, 1080]).to_degrees();
        assert!((h4 - 49.10).abs() < 0.05, "{h4}");
        assert!(level_fov_y(Some(GameId::Halo4), Some(90.0), [1920, 1080]).to_degrees() > h4);
        assert_eq!(level_fov_y(None, None, [1920, 1080]), blam_sim::camera::flying_camera::FLYING_CAMERA_FOV_Y, "control");
    }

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

    #[test]
    fn the_base_comes_from_each_new_level() {
        let mut speed = Speed::default();
        speed.sync(1, 4.0);
        speed.set_multiplier(5.0);
        assert_eq!(speed.units_per_second(), 20.0);
        speed.sync(1, 99.0);
        assert_eq!(speed.base, 4.0, "the same level keeps its base");
        speed.sync(2, 3.0);
        assert_eq!(speed.units_per_second(), 15.0, "a new level takes its own base and keeps the multiplier");
    }

    #[test]
    fn focus_holds_every_box_and_none_is_no_focus() {
        assert_eq!(Focus::of_boxes(std::iter::empty()), None, "an empty selection has no focus");
        let focus = Focus::of_boxes([
            Aabb { min: [0.0, 0.0, 0.0], max: [2.0, 2.0, 2.0] },
            Aabb { min: [8.0, 0.0, 0.0], max: [10.0, 2.0, 2.0] },
        ])
        .unwrap();
        assert_eq!(focus.center, [5.0, 1.0, 1.0]);
        assert!(focus.radius >= 5.0);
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
}
