//! The level view's gizmo and placement tools.
//!
//! - **Handles.** Move: a center (free move along the level's collision,
//!   Sapien's `simple_free_move_task`), three axes and three planes. Rotate:
//!   three rings (and the center). Scale: one uniform handle (placements hold
//!   one scale; Halo CE's hold none, so the Scale mode is not offered there).
//!   Shapes, tolerances and what a drag asks for are [`handles`]', with the
//!   sizes of [`PLACEMENT`]. A click off every handle selects what is under
//!   it as Select mode would. Select mode shows the Move handles too: a drag
//!   that starts on one moves the selection, any other drag still boxes.
//! - **Laptop first.** Every drag is the left button. While dragging, X, Y
//!   or Z locks the move to that axis and Shift+X/Y/Z to the plane across it
//!   (rotate: X/Y/Z picks the ring); the same key again lets go. Tab held
//!   uses the anchor's local axes, as every Sapien does
//!   (`GetAsyncKeyState(9)`), and so does the Tool options card's Local axes.
//! - **Keys** (the view holds the keyboard): arrows nudge X/Y, Shift+Up
//!   / Down and PageUp / PageDown nudge Z, Cmd/Ctrl+arrows rotate by the
//!   angular nudge, Cmd/Ctrl+Shift+Left/Right about the third axis (CE).
//!   Halo CE's Place mode takes Space to create at the cursor. Drop to
//!   ground, Reset object Z and Snap to normal arrive as tool requests of
//!   the edit queue, because the collision queries are here.
//! - **Writing.** Nothing here writes the document. A drag, and a nudge for
//!   as long as its key is held, yields [`GizmoOutput::Preview`]; the end of
//!   it asks for one `EditAction::SetTransforms`, one undo step. Drops and
//!   snaps ask for theirs at once, Place mode for an `EditAction::Create`
//!   with the Palettes card's current entry.
//! - **Engine queries.** Free move, drop to ground, snap to normal, gravity
//!   and the slope limit cast against the level's collision
//!   (`LevelCollision::test_vector` over the active BSPs, [`level_collision`]),
//!   not the drawn meshes, so a dragged object never lands on itself.
//!
//! The options (Sapien's dlg 228, "Tool window") are the tab's
//! [`GizmoOptions`], shown by the Tool options card
//! (`sidebar/tool_options.rs`).

use std::f32::consts::TAU;

use blam_render::render::render_picking::AnalyticSubject;
use blam_render::render::render_picking_placements::PlacementIndex;
use blam_render::render::render_scene_patch::PlacementPose;
use blam_render::render::render_world::WorldRef;
use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::objects::object_definitions::ModelMarker;
use blam_sim::objects::object_placement::ObjectOrigin;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::scenario::scenario_edit;
use blam_sim::scenario::scenario_subjects::{self, EulerRule, SubjectBlockId, SubjectOrientation, SubjectRef};
use blam_sim::scenario::scenario_zone_state::{Level, LoadedLevel};
use blam_tags::game::{GameFamily, GameId};
use blam_tags::math::matrix_math::compose;
use blam_tags::math::real_math::{self, cross, dot, length, minus as sub, plus as add, scaled as mul, unit_by_reciprocal_above};
use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealVector3d};
use eframe::egui;

use super::input::gestures::{PressKind, is_modifier_key};
use super::input::{Intent, SpaceClaim, ViewportState, click_modifier};
use super::sidebar::log::{LogLine, ScenarioLog};
use super::sidebar::palettes::{PALETTES, PaletteState};
use super::sidebar::{LogLevel, SidebarState};
use super::state::host;
use super::toolbar::ToolMode;
use super::view::Eye;
use crate::app::model_preview::next::editor::edit::{EditAction, EditRequests, ResetZDirection, ResetZParams, ToolRequest};
use crate::app::model_preview::next::editor::selection::{ClickModifier, EditorTabState, Selection};
use crate::app::model_preview::next::editor::sync::ShownLevel;
use crate::app::model_preview::viewport::handles::{self, Handle, HandleDrag, HandleFrame, HandleMove, PLACEMENT};

type V3 = [f32; 3];

/// A move snaps to a marker whose projection lies within this many points
/// of the anchor's.
const SNAP_RADIUS_PT: f32 = 12.0;
/// Drop to ground and snap to normal cast down from this far above the
/// origin (an object resting on the ground lands where it is).
const DROP_LIFT: f32 = 0.05;
/// How far down a drop looks (world units).
const DROP_REACH: f32 = 1024.0;
/// How far a free move's pointer ray looks (world units).
const FREE_REACH: f32 = 4096.0;
/// Halo 3 snaps a decal's rotation to a quarter turn within this many
/// radians, unless Alt is held.
const DECAL_SNAP_WINDOW: f32 = 0.1;
/// App frames after an edit has left the queue in which its change reaches
/// the level. What still stands where a drag left it then was refused.
const SETTLE_FRAMES: u64 = 3;

// ---------------------------------------------------------------------------
// What the gizmo works on and hands out

/// A subject's placement as the gizmo edits it: world position, yaw / pitch
/// / roll in radians (`None` for a subject whose orientation it does not
/// turn, such as a point marker), and scale (`None` where the block has
/// none: Halo CE).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SubjectTransform {
    pub position: V3,
    pub rotation: Option<RealEulerAngles3d>,
    pub scale: Option<f32>,
}

/// One subject's change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformEdit {
    pub subject: SubjectRef,
    pub before: SubjectTransform,
    pub after: SubjectTransform,
}

/// What the gizmo asks of the page.
#[derive(Clone, Debug, PartialEq)]
pub enum GizmoOutput {
    /// Something is being moved: show these transforms (`LiveSync::drag`
    /// with [`pose`]).
    Preview(Vec<TransformEdit>),
    /// What stands elsewhere than in the document goes back
    /// (`LiveSync::cancel_drag`): the move was cancelled or changed nothing,
    /// or its edit was refused.
    Cancel,
    /// The move is over and its edit, one undo step, is in the queue. What it
    /// moved stays where it is until the document says the same.
    Settled,
}

/// Which surfaces a cast reports: those entered from open space (front),
/// or those left into it as well (a cast up from under the ground).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Faces {
    Front,
    Both,
}

/// Where a cast hit the level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    pub point: V3,
    /// Unit, facing the caster.
    pub normal: V3,
}

/// What a move can snap to: scenario markers (Snap to markers) and object
/// model markers (Snap to object markers, OD+).
#[derive(Clone, Debug, Default)]
pub struct SnapTargets {
    pub markers: Vec<(SubjectRef, V3)>,
    pub object_markers: Vec<(SubjectRef, V3)>,
}

// ---------------------------------------------------------------------------
// Options

/// The tab's Tool options (Sapien's dlg 228), per tab.
#[derive(Clone, Debug, PartialEq)]
pub struct GizmoOptions {
    /// The game whose defaults were taken (`None`: not yet).
    pub game: Option<GameId>,
    /// Translate Nudge (1030): world units an arrow moves.
    pub translate_nudge: f32,
    /// Angular Nudge (1031): degrees Cmd/Ctrl+arrow turns; also the angle
    /// snap's step.
    pub angular_nudge_degrees: f32,
    /// Max nudge slope angle (1032): a free move or gravity nudge onto
    /// ground steeper than this is refused.
    pub max_slope_degrees: f32,
    /// Local axes (1048); Tab held does the same.
    pub local_axes: bool,
    /// Gravity (1038, CE / H2 only: H3 on leaves it unbound): moves drop to
    /// the ground, and the translation handles are off.
    pub gravity: bool,
    /// Snap to markers (1085).
    pub snap_to_markers: bool,
    /// Snap to object markers (1086, OD on).
    pub snap_to_object_markers: bool,
    /// Active marker handles: Center position (1033), Translation (1034),
    /// Rotation (1035).
    pub show_center: bool,
    pub show_translation: bool,
    pub show_rotation: bool,
    /// Halo CE's "Don't draw non-selected axes" (1050): while dragging, only
    /// the dragged handle draws.
    pub only_active_axis: bool,
    /// Creation options: Random yaw / pitch / roll (1040 / 1041 / 1042).
    pub random_yaw: bool,
    pub random_pitch: bool,
    pub random_roll: bool,
    /// Lock position (1051, H3 on): no move starts.
    pub lock_position: bool,
    /// Rotate Objects Locally (1053, R on): each turns about its own origin
    /// rather than the selection's center.
    pub rotate_locally: bool,
    /// Grid snap (not Sapien's): axis and plane moves step by this.
    pub grid_snap: bool,
    pub grid_step: f32,
    /// Angle snap: rings step by the angular nudge.
    pub angle_snap: bool,
}

impl Default for GizmoOptions {
    fn default() -> Self {
        GizmoOptions::for_game(None)
    }
}

impl GizmoOptions {
    /// `game`'s defaults. Halo CE's are read (nudge 0.01, 10°, slope 70°), and
    /// so is Halo 3's slope of 90°. The other games' are not known and take
    /// Halo CE's nudges and Halo 3's slope.
    pub fn for_game(game: Option<GameId>) -> GizmoOptions {
        GizmoOptions {
            game,
            translate_nudge: 0.01,
            angular_nudge_degrees: 10.0,
            max_slope_degrees: if game == Some(GameId::HaloCe) { 70.0 } else { 90.0 },
            local_axes: false,
            gravity: false,
            snap_to_markers: false,
            snap_to_object_markers: false,
            show_center: true,
            show_translation: true,
            show_rotation: true,
            only_active_axis: false,
            random_yaw: false,
            random_pitch: false,
            random_roll: false,
            lock_position: false,
            rotate_locally: false,
            grid_snap: false,
            grid_step: 0.25,
            angle_snap: false,
        }
    }

    /// Whether gravity applies: on, and the game binds it (CE, H2).
    pub fn gravity_active(&self, game: Option<GameId>) -> bool {
        self.gravity && has_gravity(game)
    }

    fn angular_nudge(&self) -> f32 {
        self.angular_nudge_degrees.to_radians()
    }
}

/// Whether `game`'s Sapien binds Gravity (CE and H2; H3 on leave the
/// control unbound).
pub fn has_gravity(game: Option<GameId>) -> bool {
    matches!(game, Some(GameId::HaloCe | GameId::Halo2))
}

/// Whether `game`'s placements hold a scale (every game but Halo CE).
pub fn has_scale(game: Option<GameId>) -> bool {
    game != Some(GameId::HaloCe)
}

/// The tab's options, with `game`'s defaults the first time (or when the
/// tab's game changed).
pub(in crate::app) fn options(state: &mut GizmoState, game: Option<GameId>) -> GizmoOptions {
    if state.options.game != game {
        state.options = GizmoOptions::for_game(game);
    }
    state.options.clone()
}

/// Replace the tab's options.
pub(in crate::app) fn set_options(state: &mut GizmoState, options: GizmoOptions) {
    state.options = options;
}

// ---------------------------------------------------------------------------
// Vector helpers

/// `v` turned `angle` radians about the unit `axis` (right-handed).
fn rotate_about(v: V3, axis: V3, angle: f32) -> V3 {
    let (s, c) = angle.sin_cos();
    real_math::rotate_about(v, axis, s, c)
}

const WORLD_AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn point(p: V3) -> RealPoint3d {
    RealPoint3d { x: p[0], y: p[1], z: p[2] }
}

fn vector(v: V3) -> RealVector3d {
    RealVector3d { i: v[0], j: v[1], k: v[2] }
}

fn position_text(p: V3) -> String {
    format!("({:.2}, {:.2}, {:.2})", p[0], p[1], p[2])
}

// ---------------------------------------------------------------------------
// Orientation

/// How `subject`'s yaw, pitch and roll are meant in `game`.
fn euler_rule(game: Option<GameId>, subject: &SubjectRef) -> EulerRule {
    let row = game.zip(subject.block_id()).and_then(|(game, block)| scenario_subjects::row(game, block));
    row.map_or(EulerRule::Placement, |row| row.euler_rule())
}

/// `rotation` turned `angle` about the world `axis`.
fn turned(rule: EulerRule, rotation: RealEulerAngles3d, axis: V3, angle: f32) -> RealEulerAngles3d {
    rule.angles(rule.axes(rotation).map(|row| rotate_about(row, axis, angle)))
}

/// The axes `subject` stands in: forward, left and up. The world's for one
/// without an orientation.
fn axes_of(game: Option<GameId>, subject: &SubjectRef, transform: &SubjectTransform) -> [V3; 3] {
    transform.rotation.map_or(WORLD_AXES, |rotation| euler_rule(game, subject).axes(rotation))
}

/// The point halfway between everything at `positions`: one subject's own
/// origin. `None`: there is nothing.
fn center_of(positions: impl Iterator<Item = V3>) -> Option<V3> {
    let (sum, count) = positions.fold(([0.0; 3], 0_u32), |(sum, count), position| (add(sum, position), count + 1));
    (count > 0).then(|| mul(sum, 1.0 / count as f32))
}

// ---------------------------------------------------------------------------
// Handles

/// The handles `mode` offers under `options`, as [`HandleFrame::shown`] has
/// them (none in Look, Place, Paint and Ruler). Select shows Move's.
fn offered(mode: ToolMode, options: &GizmoOptions, game: Option<GameId>) -> u16 {
    let bits = |handles: &[Handle]| handles.iter().fold(0, |bits, &handle| bits | HandleFrame::bit(handle));
    let center = if options.show_center { bits(&[Handle::Center]) } else { 0 };
    match mode {
        ToolMode::Select | ToolMode::Move if options.show_translation && !options.gravity_active(game) => {
            center
                | bits(&[Handle::Axis(0), Handle::Axis(1), Handle::Axis(2)])
                | bits(&[Handle::Plane(0), Handle::Plane(1), Handle::Plane(2)])
        }
        ToolMode::Select | ToolMode::Move => center,
        ToolMode::Rotate if options.show_rotation => center | bits(&[Handle::Ring(0), Handle::Ring(1), Handle::Ring(2)]),
        ToolMode::Rotate => center,
        ToolMode::Scale if has_scale(game) => bits(&[Handle::Scale]),
        ToolMode::Scale | ToolMode::Look | ToolMode::Place | ToolMode::Paint | ToolMode::Ruler => 0,
    }
}

// ---------------------------------------------------------------------------
// Drags

/// What is being moved, from the press to the release.
#[derive(Clone, Debug)]
pub(in crate::app) struct Drag {
    held: Held,
    /// The pane it goes on in, and the app frame in which it last did.
    pane: ViewId,
    seen: u64,
    /// The subjects and their transforms at the press, the anchor first.
    start: Vec<(SubjectRef, SubjectTransform)>,
    /// What they were last changed to. Empty until there was an answer.
    last: Vec<TransformEdit>,
}

/// What moves it.
#[derive(Clone, Debug)]
enum Held {
    Handle(HeldHandle),
    /// A nudge's key. It lasts as long as that is down, the modifiers are the
    /// same and `selection` stays selected.
    Key { key: egui::Key, modifiers: egui::Modifiers, selection: Selection },
}

/// A handle under the pointer's button.
#[derive(Clone, Debug)]
struct HeldHandle {
    handle: Handle,
    /// An X / Y / Z lock: the drag keeps to this handle instead.
    lock: Option<Handle>,
    press: egui::Pos2,
    pointer: egui::Pos2,
    /// The gizmo's origin at the press, and the anchor's local axes.
    origin: V3,
    local_axes: [V3; 3],
    /// A free move: the collision point under the press (`None`: it missed,
    /// and the move follows the view plane).
    free_start: Option<V3>,
    grip: Option<Grip>,
}

/// How the pointer holds a handle. Begun again, at the press, when a lock or
/// Tab changes what the drag keeps to.
#[derive(Clone, Debug)]
struct Grip {
    handle: Handle,
    local: bool,
    drag: HandleDrag,
}

impl HeldHandle {
    /// The handle the drag keeps to.
    fn used(&self) -> Handle {
        self.lock.unwrap_or(self.handle)
    }

    fn axes(&self, local: bool) -> [V3; 3] {
        if local { self.local_axes } else { WORLD_AXES }
    }

    /// Toggle the lock a press of axis key `axis` asks for (`plane`: Shift
    /// held): a move locks to the axis or the plane across it, a turn picks
    /// the ring; the same lock again lets go. Scale takes none. Whether it
    /// changed.
    fn press_axis_key(&mut self, axis: usize, plane: bool) -> bool {
        let next = match self.handle {
            Handle::Center | Handle::Axis(_) | Handle::Plane(_) if plane => Handle::Plane(axis),
            Handle::Center | Handle::Axis(_) | Handle::Plane(_) => Handle::Axis(axis),
            Handle::Ring(_) => Handle::Ring(axis),
            Handle::Scale => return false,
        };
        self.lock = if self.lock == Some(next) { None } else { Some(next) };
        true
    }

    /// The whole movement since the press. `None`: the handle cannot be held
    /// from here.
    fn moved(&mut self, eye: &Eye<'_>, local: bool) -> Option<HandleMove> {
        let handle = self.used();
        if !self.grip.as_ref().is_some_and(|grip| grip.handle == handle && grip.local == local) {
            let frame = HandleFrame { at: self.origin, axes: self.axes(local), shown: HandleFrame::bit(handle) };
            self.grip = HandleDrag::begin(eye, &frame, handle, self.press).map(|drag| Grip { handle, local, drag });
        }
        let pointer = self.pointer;
        self.grip.as_mut().map(|grip| grip.drag.to(eye, pointer))
    }
}

impl Drag {
    /// The handle that is dragged; `None` for a held key.
    fn by_handle(&self) -> Option<&HeldHandle> {
        match &self.held {
            Held::Handle(held) => Some(held),
            Held::Key { .. } => None,
        }
    }

    /// Whether `key` is the one that is held.
    fn by_key(&self, key: egui::Key) -> bool {
        matches!(&self.held, Held::Key { key: held, .. } if *held == key)
    }

    /// Its undo label.
    fn label(&self) -> &'static str {
        match &self.held {
            Held::Key { .. } => "Nudge",
            Held::Handle(held) => match held.used() {
                Handle::Center | Handle::Axis(_) | Handle::Plane(_) => "Move objects",
                Handle::Ring(_) => "Rotate objects",
                Handle::Scale => "Scale objects",
            },
        }
    }

    /// The subjects where they are now, the anchor first.
    fn now(&self) -> impl Iterator<Item = (SubjectRef, SubjectTransform)> {
        let at_press: &[(SubjectRef, SubjectTransform)] = if self.last.is_empty() { &self.start } else { &[] };
        self.last.iter().map(|edit| (edit.subject, edit.after)).chain(at_press.iter().copied())
    }

    /// The edits that change the subjects at the press to `after`.
    fn edits(&self, after: impl IntoIterator<Item = SubjectTransform>) -> Vec<TransformEdit> {
        self.start.iter().zip(after).map(|(&(subject, before), after)| TransformEdit { subject, before, after }).collect()
    }
}

fn quantize(value: f32, step: f32) -> f32 {
    if step > 0.0 { (value / step).round() * step } else { value }
}

/// `angle` snapped to a quarter turn when within [`DECAL_SNAP_WINDOW`] of
/// one, unless `alt` (Halo 3's decal rotation).
fn decal_snap(angle: f32, alt: bool) -> f32 {
    if alt {
        return angle;
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let nearest = (angle / quarter).round() * quarter;
    if (angle - nearest).abs() <= DECAL_SNAP_WINDOW { nearest } else { angle }
}

/// The surface's slope from level, in degrees.
fn slope_degrees(normal: V3) -> f32 {
    normal[2].clamp(-1.0, 1.0).acos().to_degrees()
}

/// What a drag's update needs beyond the drag.
struct DragInputs<'a, 'snap> {
    eye: Eye<'a>,
    game: Option<GameId>,
    family: GameFamily,
    options: &'a GizmoOptions,
    /// Local axes (the option, or Tab held).
    local: bool,
    /// Alt held: Halo 3's decal snap is off.
    alt: bool,
    collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
    snap: &'snap dyn Fn() -> &'snap SnapTargets,
}

/// Where a drag of `held` puts what stood at `start`. `None`: this pointer
/// gives no answer (the handle cannot be held from here, a free move off the
/// collision or onto too steep a slope), so everything stays where it is.
fn drag_transforms(held: &mut HeldHandle, start: &[(SubjectRef, SubjectTransform)], inputs: &DragInputs<'_, '_>) -> Option<Vec<SubjectTransform>> {
    let options = inputs.options;
    let used = held.used();
    let moved = match held.free_start {
        Some(from) if used == Handle::Center => {
            let (origin, direction) = inputs.eye.ray(held.pointer);
            let hit = (inputs.collision)(origin, mul(direction, FREE_REACH), Faces::Front)?;
            if slope_degrees(hit.normal) > options.max_slope_degrees {
                return None;
            }
            HandleMove::Translate(sub(hit.point, from))
        }
        _ => held.moved(&inputs.eye, inputs.local)?,
    };
    let after = |change: &dyn Fn(&SubjectRef, &SubjectTransform) -> SubjectTransform| -> Vec<SubjectTransform> {
        start.iter().map(|(subject, at)| change(subject, at)).collect()
    };
    Some(match moved {
        HandleMove::Translate(delta) => {
            let axes = held.axes(inputs.local);
            let delta = if options.grid_snap { on_grid(delta, used, &axes, options.grid_step) } else { delta };
            let line = match used {
                Handle::Axis(axis) => Some(axes[axis]),
                Handle::Center | Handle::Plane(_) | Handle::Ring(_) | Handle::Scale => None,
            };
            let delta = snap_delta(start, delta, line, inputs);
            after(&|_, at| SubjectTransform { position: add(at.position, delta), ..*at })
        }
        HandleMove::Rotate { axis, angle } => {
            let angle = if options.angle_snap { quantize(angle, options.angular_nudge()) } else { angle };
            let decals = inputs.family == GameFamily::Halo3 && start.iter().all(|(subject, _)| subject.block_id() == Some(SubjectBlockId::Decal));
            let angle = if decals { decal_snap(angle, inputs.alt) } else { angle };
            after(&|subject, at| {
                let pivot = if options.rotate_locally { at.position } else { held.origin };
                turned_about(inputs.game, subject, at, pivot, axis, angle)
            })
        }
        HandleMove::Scale(factor) => after(&|_, at| scaled(at, factor)),
    })
}

/// `delta`, which runs along `used`, in whole steps of the grid along its
/// axes. A free move keeps to no axis and so to no grid.
fn on_grid(delta: V3, used: Handle, axes: &[V3; 3], step: f32) -> V3 {
    let along = |axis: usize| mul(axes[axis % 3], quantize(dot(delta, axes[axis % 3]), step));
    match used {
        Handle::Axis(axis) => along(axis),
        Handle::Plane(axis) => add(along(axis + 1), along(axis + 2)),
        Handle::Center | Handle::Ring(_) | Handle::Scale => delta,
    }
}

/// `at` turned `angle` about the world `axis` through `pivot`.
fn turned_about(game: Option<GameId>, subject: &SubjectRef, at: &SubjectTransform, pivot: V3, axis: V3, angle: f32) -> SubjectTransform {
    SubjectTransform {
        position: add(pivot, rotate_about(sub(at.position, pivot), axis, angle)),
        rotation: at.rotation.map(|rotation| turned(euler_rule(game, subject), rotation, axis, angle)),
        scale: at.scale,
    }
}

/// `t` scaled by `factor` from the scale the engine draws: a stored 0 or
/// less is 1 (`Placement::scale_or_one`; H2 M `0x8E6D80`, H3 G
/// `0x18037867C`), so an object stored at 0 grows from 1, not from 0.
pub fn scaled(t: &SubjectTransform, factor: f32) -> SubjectTransform {
    SubjectTransform { scale: t.scale.map(|s| (if s > 0.0 { s } else { 1.0 }) * factor), ..*t }
}

/// `delta` snapped so the anchor lands on a marker within
/// [`SNAP_RADIUS_PT`] on screen, when the options ask (`line`: only along
/// it). The dragged subjects' own markers are skipped.
fn snap_delta(start: &[(SubjectRef, SubjectTransform)], delta: V3, line: Option<V3>, inputs: &DragInputs<'_, '_>) -> V3 {
    let options = inputs.options;
    if !options.snap_to_markers && !options.snap_to_object_markers {
        return delta;
    }
    let Some(&(_, anchor)) = start.first() else { return delta };
    let Some(at) = inputs.eye.project(add(anchor.position, delta)) else { return delta };
    let dragged = |subject: &SubjectRef| start.iter().any(|(own, _)| own == subject);
    let snap = (inputs.snap)();
    let markers = snap.markers.iter().filter(|_| options.snap_to_markers);
    let objects = snap.object_markers.iter().filter(|_| options.snap_to_object_markers);
    let best = markers
        .chain(objects)
        .filter_map(|&(subject, place)| Some((inputs.eye.project(place)?.distance(at), subject, place)))
        .filter(|(distance, subject, _)| *distance <= SNAP_RADIUS_PT && !dragged(subject))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((_, _, target)) => {
            let full = sub(target, anchor.position);
            line.map_or(full, |along| mul(along, dot(full, along)))
        }
        None => delta,
    }
}

// ---------------------------------------------------------------------------
// Tools

/// Cast down from just above `t` and put it on the collision surface below
/// (Drop to ground). Over a void it does not move: the reason comes back.
pub fn drop_to_ground(t: &SubjectTransform, collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>) -> Result<(SubjectTransform, SurfaceHit), String> {
    drop_from(t, DROP_LIFT, DROP_REACH, collision)
}

fn drop_from(t: &SubjectTransform, lift: f32, reach: f32, collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>) -> Result<(SubjectTransform, SurfaceHit), String> {
    let start = add(t.position, [0.0, 0.0, lift]);
    let hit = collision(start, [0.0, 0.0, -(reach + lift)], Faces::Front)
        .ok_or_else(|| format!("nothing below {} within {reach} world units", position_text(t.position)))?;
    Ok((SubjectTransform { position: hit.point, ..*t }, hit))
}

/// Reset object Z (H2+, its dialog and End): put `t` on the surface
/// within `max_distance` below it, above it (a cast up reports the
/// underside of the ground it is buried in, so both faces count), or the
/// nearer of the two.
pub fn reset_z(t: &SubjectTransform, params: ResetZParams, collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>) -> Result<SubjectTransform, String> {
    let reach = params.max_distance.max(0.0);
    let down = || drop_from(t, DROP_LIFT, reach, collision).ok().map(|(_, hit)| hit);
    let up = || collision(sub(t.position, [0.0, 0.0, DROP_LIFT]), [0.0, 0.0, reach + DROP_LIFT], Faces::Both);
    let hit = match params.direction {
        ResetZDirection::Down => down(),
        ResetZDirection::Up => up(),
        ResetZDirection::Both => match (down(), up()) {
            (Some(d), Some(u)) => Some(if (t.position[2] - d.point[2]).abs() <= (u.point[2] - t.position[2]).abs() { d } else { u }),
            (d, u) => d.or(u),
        },
    };
    let hit = hit.ok_or_else(|| format!("no surface {} {} within {reach} world units", params.direction.label(), position_text(t.position)))?;
    Ok(SubjectTransform { position: hit.point, ..*t })
}

/// Turn `t`, whose angles are meant by `rule`, so its up is the collision
/// surface's normal below it, its forward kept as near as it can be (Snap to
/// normal, N, button 1037).
pub fn snap_to_normal(rule: EulerRule, t: &SubjectTransform, collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>) -> Result<SubjectTransform, String> {
    let rotation = t.rotation.ok_or_else(|| "it has no orientation".to_owned())?;
    let (_, hit) = drop_to_ground(t, collision)?;
    let up = unit_by_reciprocal_above(hit.normal, 1e-8).ok_or_else(|| "the surface below has no normal".to_owned())?;
    let [forward, left, _] = rule.axes(rotation);
    let forward = unit_by_reciprocal_above(sub(forward, mul(up, dot(forward, up))), 1e-8)
        .or_else(|| unit_by_reciprocal_above(cross(left, up), 1e-8))
        .ok_or_else(|| "its forward is along the normal".to_owned())?;
    let left = cross(up, forward);
    Ok(SubjectTransform { rotation: Some(rule.angles([forward, left, up])), ..*t })
}

/// What a nudge key asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Nudge {
    /// Move by this (world units, already scaled by the step).
    Move(V3),
    /// Turn about gizmo axis 0 / 1 / 2 by this many radians.
    Turn(usize, f32),
}

/// The nudge a key press asks for (`None`: not a nudge key). Arrows move
/// along X (Left/Right) and Y (Up/Down), Shift+Up/Down and PageUp/PageDown
/// along Z, all in the gizmo's axes; Cmd/Ctrl+Left/Right turn about up
/// (yaw), Cmd/Ctrl+Up/Down about left (pitch: Up lifts the nose),
/// Cmd/Ctrl+Shift+Left/Right about forward (CE's third axis). Alt+arrows
/// are the selection history's.
fn nudge_for(key: egui::Key, modifiers: egui::Modifiers, options: &GizmoOptions, axes: [V3; 3]) -> Option<Nudge> {
    use egui::Key;
    if modifiers.alt {
        return None;
    }
    let (d, a) = (options.translate_nudge, options.angular_nudge());
    let along = |k: usize, sign: f32| Nudge::Move(mul(axes[k], sign * d));
    Some(match (key, modifiers.command, modifiers.shift) {
        (Key::PageUp, false, _) => along(2, 1.0),
        (Key::PageDown, false, _) => along(2, -1.0),
        (Key::ArrowUp, false, true) => along(2, 1.0),
        (Key::ArrowDown, false, true) => along(2, -1.0),
        (Key::ArrowLeft, false, false) => along(0, -1.0),
        (Key::ArrowRight, false, false) => along(0, 1.0),
        (Key::ArrowUp, false, false) => along(1, 1.0),
        (Key::ArrowDown, false, false) => along(1, -1.0),
        (Key::ArrowLeft, true, false) => Nudge::Turn(2, a),
        (Key::ArrowRight, true, false) => Nudge::Turn(2, -a),
        (Key::ArrowUp, true, false) => Nudge::Turn(1, -a),
        (Key::ArrowDown, true, false) => Nudge::Turn(1, a),
        (Key::ArrowLeft, true, true) => Nudge::Turn(0, a),
        (Key::ArrowRight, true, true) => Nudge::Turn(0, -a),
        _ => return None,
    })
}

/// `nudge`, in `axes`, applied to `now` (the anchor first). A sideways move
/// with gravity on drops each to the ground (a vertical one does not: Sapien
/// suspends gravity for it), refused when the ground there is steeper than
/// the slope limit or missing.
fn apply_nudge(
    nudge: Nudge,
    now: &[(SubjectRef, SubjectTransform)],
    axes: [V3; 3],
    game: Option<GameId>,
    options: &GizmoOptions,
    collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
) -> Result<Vec<SubjectTransform>, String> {
    let center = center_of(now.iter().map(|(_, at)| at.position)).unwrap_or_default();
    now.iter()
        .map(|(subject, before)| match nudge {
            Nudge::Move(delta) => {
                let moved = SubjectTransform { position: add(before.position, delta), ..*before };
                let sideways = delta[2].abs() < 1e-9;
                if !options.gravity_active(game) || !sideways {
                    return Ok(moved);
                }
                // The ground can rise by at most the slope limit over one
                // nudge: start the cast that far up.
                let rise = length(delta) * options.max_slope_degrees.min(89.0).to_radians().tan();
                let (dropped, hit) = drop_from(&moved, DROP_LIFT + rise.min(1.0), DROP_REACH, collision)?;
                let slope = slope_degrees(hit.normal);
                if slope > options.max_slope_degrees {
                    return Err(format!("the ground there slopes {slope:.0}°, past the {:.0}° limit", options.max_slope_degrees));
                }
                Ok(dropped)
            }
            Nudge::Turn(..) if before.rotation.is_none() && now.len() == 1 => Err("it has no orientation".to_owned()),
            Nudge::Turn(axis, angle) => {
                let pivot = if options.rotate_locally { before.position } else { center };
                Ok(turned_about(game, subject, before, pivot, axes[axis], angle))
            }
        })
        .collect()
}

/// A small random number source for Random yaw / pitch / roll
/// (xorshift64*; how Sapien draws them is not known).
fn next_random(seed: &mut u64) -> f32 {
    if *seed == 0 {
        *seed = 0x9E37_79B9_7F4A_7C15;
    }
    *seed ^= *seed >> 12;
    *seed ^= *seed << 25;
    *seed ^= *seed >> 27;
    let bits = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40;
    bits as f32 / (1u64 << 24) as f32
}

/// A new object's orientation: each of yaw, pitch and roll the Tool
/// options' Creation options ask for, uniform over a whole turn (Sapien's
/// own ranges are not known); zero otherwise.
pub fn creation_rotation(options: &GizmoOptions, seed: &mut u64) -> RealEulerAngles3d {
    let mut angle = |on: bool| if on { next_random(seed) * TAU } else { 0.0 };
    RealEulerAngles3d { yaw: angle(options.random_yaw), pitch: angle(options.random_pitch), roll: angle(options.random_roll) }
}

/// Space's meaning in `game`'s `mode`, if the tool claims it: Halo CE's
/// Place mode creates at the cursor.
pub fn space_claim(game: Option<GameId>, mode: ToolMode) -> Option<SpaceClaim> {
    (game == Some(GameId::HaloCe) && mode == ToolMode::Place).then_some(SpaceClaim::CePlace)
}

// ---------------------------------------------------------------------------
// What the page hands in

/// The level's collision as the gizmo casts it: the segment `p` to `p + v`
/// against the active BSPs and their instances (`collision_test_vector`),
/// front faces or both.
pub fn level_collision(level: &Level) -> impl Fn(V3, V3, Faces) -> Option<SurfaceHit> + '_ {
    move |p, v, faces| {
        let flags = match faces {
            Faces::Front => CollisionTestFlags::front_facing(),
            Faces::Both => CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::BACK_FACING),
        };
        let hit = level.collision.test_vector(level.active, point(p), vector(v), flags)?;
        let normal = unit_by_reciprocal_above([hit.normal.i, hit.normal.j, hit.normal.k], 1e-8).unwrap_or([0.0, 0.0, 1.0]);
        Some(SurfaceHit { point: [hit.point.x, hit.point.y, hit.point.z], normal })
    }
}

/// A placement's pose (the document's value as the live sync holds it) as
/// the gizmo edits it: Halo CE's placements hold no scale.
pub fn pose_transform(family: GameFamily, pose: PlacementPose) -> SubjectTransform {
    SubjectTransform { position: pose.position, rotation: Some(pose.rotation), scale: (family != GameFamily::Halo1).then_some(pose.scale) }
}

/// Where a preview shows a subject, whatever kind it is: a marker, a volume
/// or a placement without a model moves with the pointer too. `None`: at no
/// place at all.
pub fn pose(t: &SubjectTransform) -> Option<PlacementPose> {
    t.position.iter().all(|axis| axis.is_finite()).then(|| PlacementPose {
        position: t.position,
        rotation: t.rotation.unwrap_or_default(),
        scale: t.scale.unwrap_or(1.0),
    })
}

/// A subject's transform as the loaded level has it: a placement's
/// position, rotation and scale (none in Halo CE), a marker's origin. For
/// what `LiveSync::pose_of` has no place of.
pub fn level_transform(loaded: &LoadedLevel, index: &PlacementIndex, markers: &[AnalyticSubject], subject: &SubjectRef) -> Option<SubjectTransform> {
    if let Some(slot) = index.placement_of(subject) {
        let p = loaded.scenario.placements.get(slot as usize)?;
        let scale = (loaded.scenario.family != GameFamily::Halo1).then_some(p.scale);
        return Some(SubjectTransform { position: [p.position.x, p.position.y, p.position.z], rotation: Some(p.rotation), scale });
    }
    markers.iter().find(|m| m.subject == *subject).map(|m| SubjectTransform { position: m.origin, rotation: None, scale: None })
}

/// The overlays' markers and the placed objects' model markers in their
/// default pose, where the objects are drawn now and of the permutations
/// they show.
pub(in crate::app) fn snap_targets(shown: &ShownLevel, world: WorldRef<'_>, markers: &[AnalyticSubject]) -> SnapTargets {
    let mut out = SnapTargets { markers: markers.iter().map(|m| (m.subject, m.origin)).collect(), object_markers: Vec::new() };
    let placements = &shown.level.scenario.placements;
    let objects = world.objects.objects();
    for (index, object) in objects.iter() {
        let ObjectOrigin::Placed { placement, .. } = object.origin else { continue };
        let Some(placement) = placements.get(placement as usize).filter(|placement| !placement.gone) else { continue };
        let Some(model) = objects.model_of(index) else { continue };
        let row = world.objects.row(index);
        if row.shown {
            append_object_snap_markers(&mut out.object_markers, SubjectRef::of_placement(placement), &model.markers, &row.transform, &row.permutations);
        }
    }
    out
}

fn append_object_snap_markers(
    targets: &mut Vec<(SubjectRef, V3)>,
    subject: SubjectRef,
    markers: &[ModelMarker],
    transform: &[f32; 12],
    permutations: &[Option<u16>],
) {
    for marker in markers {
        let drawn = marker.region.is_none_or(|region| {
            let shown = permutations.get(usize::from(region)).copied().flatten();
            shown.is_some() && (marker.permutation.is_none() || shown == marker.permutation)
        });
        if drawn {
            let world = compose(transform, &marker.frame);
            targets.push((subject, [world[9], world[10], world[11]]));
        }
    }
}

// ---------------------------------------------------------------------------
// The tab's gizmo

/// What a tab keeps of its gizmo.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct GizmoState {
    /// What is being moved: with a handle, or with a nudge key that is held.
    pub(in crate::app) drag: Option<Drag>,
    /// The handle under the pointer, for its highlight.
    pub(in crate::app) hover: Option<Handle>,
    options: GizmoOptions,
    /// Where the handles are in this frame.
    stand: Option<HandleFrame>,
    /// Two UI passes for one app frame must not replay a held key.
    worked: (u64, Vec<ViewId>),
    /// The press whose drag was refused: the rest of it is nobody's.
    refused: Option<egui::Pos2>,
    /// An edit is in the queue or was until just now, and from this app frame
    /// on its change has reached the level.
    settling: Option<u64>,
    seed: u64,
}

impl GizmoState {
    /// The gizmo stops as it is: nothing is held, and nothing is waited for.
    /// Whoever calls this puts back what was held.
    pub(in crate::app) fn forget(&mut self) {
        self.drag = None;
        self.hover = None;
        self.refused = None;
        self.settling = None;
    }
}

/// What the gizmo works with in one pane (the page builds it).
pub(in crate::app) struct GizmoCx<'a> {
    pub(in crate::app) ctx: &'a egui::Context,
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) family: GameFamily,
    pub(in crate::app) eye: Eye<'a>,
    pub(in crate::app) mode: ToolMode,
    pub(in crate::app) editor: &'a mut EditorTabState,
    pub(in crate::app) edits: &'a mut EditRequests,
    pub(in crate::app) palettes: &'a PaletteState,
    pub(in crate::app) input: &'a mut ViewportState,
    pub(in crate::app) sidebar: &'a mut SidebarState,
    pub(in crate::app) log: &'a mut ScenarioLog,
    /// Where a subject stands now: dragged, or as the document has it,
    /// unsaved edits and all.
    pub(in crate::app) transform_of: &'a dyn Fn(&SubjectRef) -> Option<SubjectTransform>,
    /// Beside the subjects given, why no edit can move each; `None`: one can.
    pub(in crate::app) why_fixed: &'a dyn Fn(&[SubjectRef]) -> Vec<Option<String>>,
    /// The level's collision ([`level_collision`]).
    pub(in crate::app) collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
    /// What a pointer ray hits in the drawn view: the subject, if any, and
    /// the point.
    pub(in crate::app) pick: &'a mut dyn FnMut(V3, V3) -> Option<(Option<SubjectRef>, V3)>,
    /// Built only if a move actually asks for marker snapping.
    pub(in crate::app) snap: &'a dyn Fn() -> &'a SnapTargets,
    /// The view holds the keyboard (the pointer is over it or something is
    /// being moved in it, and no text field is focused).
    pub(in crate::app) keyboard: bool,
}

/// A key that went down (again) or up.
struct KeyChange {
    key: egui::Key,
    down: bool,
    repeat: bool,
    modifiers: egui::Modifiers,
}

impl<'a> GizmoCx<'a> {
    fn say(&mut self, level: LogLevel, text: String) {
        let time = self.ctx.input(|input| input.time);
        self.log.push(LogLine { time, level, text });
    }

    /// Where `subject` stands, as far as the gizmo changes it: turning and
    /// scaling is for placements, a marker's orientation is not always three
    /// angles.
    fn transform(&self, subject: &SubjectRef) -> Option<SubjectTransform> {
        let at = (self.transform_of)(subject)?;
        Some(match subject {
            SubjectRef::Placement { .. } => at,
            SubjectRef::Element { .. } | SubjectRef::Cluster { .. } => SubjectTransform { rotation: None, scale: None, ..at },
        })
    }

    /// What of `selection` stands somewhere, the anchor first.
    fn placed(&self, selection: &Selection) -> impl Iterator<Item = (SubjectRef, SubjectTransform)> {
        let anchor = selection.anchor().filter(|anchor| selection.contains(anchor));
        let others = selection.iter().copied().filter(move |subject| Some(*subject) != anchor);
        anchor.into_iter().chain(others).filter_map(move |subject| Some((subject, self.transform(&subject)?)))
    }

    /// Those of `placed` that an edit can move. The log says why each of the
    /// others stays; where that is all of them, the first one's reason comes
    /// back.
    fn movable(&mut self, placed: Vec<(SubjectRef, SubjectTransform)>) -> Result<Vec<(SubjectRef, SubjectTransform)>, String> {
        let subjects: Vec<_> = placed.iter().map(|(subject, _)| *subject).collect();
        let mut fixed = Vec::new();
        let mut movable = Vec::with_capacity(placed.len());
        for (thing, why) in placed.into_iter().zip((self.why_fixed)(&subjects)) {
            match why {
                Some(why) => fixed.push(why),
                None => movable.push(thing),
            }
        }
        if movable.is_empty() && !fixed.is_empty() {
            return Err(format!("Not moved: {}.", fixed.swap_remove(0)));
        }
        for why in fixed {
            self.say(LogLevel::Warning, format!("Not moved: {why}."));
        }
        Ok(movable)
    }

    /// Local axes: the option, or Tab held.
    fn local(&self, options: &GizmoOptions) -> bool {
        options.local_axes || (self.keyboard && self.ctx.input(|input| input.key_down(egui::Key::Tab)))
    }

    /// The handles for `placed` (the anchor first): in the middle, and in
    /// the anchor's axes when those are asked for.
    fn stand(&self, options: &GizmoOptions, placed: impl Iterator<Item = (SubjectRef, SubjectTransform)>) -> Option<HandleFrame> {
        let mut placed = placed.peekable();
        let axes = match placed.peek() {
            Some((anchor, at)) if self.local(options) => axes_of(self.game, anchor, at),
            _ => WORLD_AXES,
        };
        Some(HandleFrame { at: center_of(placed.map(|(_, at)| at.position))?, axes, shown: offered(self.mode, options, self.game) })
    }

    /// The selection's handle a press at `at` takes.
    fn handle_under(&self, options: &GizmoOptions, at: egui::Pos2) -> Option<Handle> {
        let stand = self.stand(options, self.placed(&self.editor.selection))?;
        handles::pick(&self.eye, &stand, &PLACEMENT, at)
    }

    fn inputs<'b>(&'b self, options: &'b GizmoOptions) -> DragInputs<'b, 'a> {
        DragInputs {
            eye: self.eye,
            game: self.game,
            family: self.family,
            options,
            local: self.local(options),
            alt: self.ctx.input(|input| input.modifiers.alt),
            collision: self.collision,
            snap: self.snap,
        }
    }

    /// The keys that changed in this frame, if the view holds the keyboard.
    /// A modifier's own key is none: it shows in the others' modifiers.
    fn keys(&self) -> Vec<KeyChange> {
        if !self.keyboard {
            return Vec::new();
        }
        self.ctx.input(|input| {
            let changes = input.events.iter().filter_map(|event| match event {
                egui::Event::Key { key, pressed, repeat, modifiers, .. } if !is_modifier_key(*key) => {
                    Some(KeyChange { key: *key, down: *pressed, repeat: *repeat, modifiers: *modifiers })
                }
                _ => None,
            });
            changes.collect()
        })
    }
}

/// Begin a drag of `handle` from `press` on the selection. Refused with the
/// reason under Lock position, with nothing that has a place, with nothing
/// that an edit can move, and for Scale where nothing has a scale.
fn begin_drag(cx: &mut GizmoCx<'_>, options: &GizmoOptions, handle: Handle, press: egui::Pos2) -> Result<Drag, String> {
    if options.lock_position {
        return Err(LOCKED.to_owned());
    }
    let start = cx.placed(&cx.editor.selection).collect();
    let start = cx.movable(start)?;
    let (Some((anchor, at)), Some(origin)) = (start.first(), center_of(start.iter().map(|(_, at)| at.position))) else {
        return Err("The selection has no position to move.".to_owned());
    };
    if handle == Handle::Scale && start.iter().all(|(_, at)| at.scale.is_none()) {
        return Err("Nothing selected has a scale.".to_owned());
    }
    let free_start = (handle == Handle::Center)
        .then(|| {
            let (from, direction) = cx.eye.ray(press);
            (cx.collision)(from, mul(direction, FREE_REACH), Faces::Front).map(|hit| hit.point)
        })
        .flatten();
    let local_axes = axes_of(cx.game, anchor, at);
    let held = HeldHandle { handle, lock: None, press, pointer: press, origin, local_axes, free_start, grip: None };
    Ok(new_drag(cx, Held::Handle(held), start))
}

const LOCKED: &str = "Lock position is on: nothing moves (Tool options).";

fn new_drag(cx: &GizmoCx<'_>, held: Held, start: Vec<(SubjectRef, SubjectTransform)>) -> Drag {
    Drag { held, pane: cx.eye.pane.id, seen: app_frame(cx.ctx), start, last: Vec::new() }
}

fn app_frame(ctx: &egui::Context) -> u64 {
    host(ctx).map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame())
}

/// Run `intent` through the gizmo: `None` when the gizmo took it, else the
/// intent the page handles itself (perhaps rewritten: a click off every
/// handle in Move / Rotate / Scale selects, as Select mode's does).
pub(in crate::app) fn route(cx: &mut GizmoCx<'_>, state: &mut GizmoState, intent: Intent, out: &mut Vec<GizmoOutput>) -> Option<Intent> {
    let options = options(state, cx.game);
    let dragging = state.drag.as_ref().is_some_and(|drag| drag.by_handle().is_some());
    match intent {
        Intent::ToolDrag { origin, pos, modifiers, finished, .. } => {
            if !dragging {
                if state.refused == Some(origin) {
                    return None;
                }
                if !matches!(cx.mode, ToolMode::Move | ToolMode::Rotate | ToolMode::Scale) {
                    return Some(intent);
                }
                let_go(cx, state, out);
                match start_tool_drag(cx, &options, origin, modifiers) {
                    Some(Ok(drag)) => state.drag = Some(drag),
                    refusal => {
                        if let Some(Err(why)) = refusal {
                            cx.say(LogLevel::Info, why);
                        }
                        state.refused = Some(origin);
                        return None;
                    }
                }
            }
            point_drag(state, Some(pos));
            if finished {
                follow(cx, state, &options, out);
                let_go(cx, state, out);
            }
            None
        }
        Intent::ToolCancelled { .. } if dragging => {
            go_back(cx, state, out);
            None
        }
        // Select mode: a band that starts on a Move handle moves instead.
        Intent::BoxSelect { finished: false, .. } if !dragging && cx.mode == ToolMode::Select => {
            let Some(press) = cx.input.gestures.press.filter(|press| press.kind == PressKind::Select) else { return Some(intent) };
            let Some(handle) = cx.handle_under(&options, press.origin) else { return Some(intent) };
            let_go(cx, state, out);
            // The press is the gizmo's from here: no band, and its release
            // comes back as a tool drag.
            if let Some(press) = &mut cx.input.gestures.press {
                press.kind = PressKind::Tool;
            }
            match begin_drag(cx, &options, handle, press.origin) {
                Ok(drag) => {
                    state.drag = Some(drag);
                    let pointer = cx.ctx.input(|input| input.pointer.latest_pos());
                    point_drag(state, pointer);
                }
                Err(why) => {
                    cx.say(LogLevel::Info, why);
                    state.refused = Some(press.origin);
                }
            }
            None
        }
        // Place mode's click, and the right-click create preference (CE, H3+
        // Sapien's create on right-click).
        Intent::ToolClick { mode: ToolMode::Place, pos, .. } | Intent::CreateAt { pos, .. } => {
            place_at(cx, state, &options, pos);
            None
        }
        Intent::ToolClick { mode: ToolMode::Move | ToolMode::Rotate | ToolMode::Scale, pos, ndc, modifiers } => {
            // A click on a handle is the gizmo's (it does nothing).
            if cx.handle_under(&options, pos).is_some() {
                return None;
            }
            Some(Intent::Select { pos, ndc, op: click_modifier(modifiers) })
        }
        Intent::ToolClick { .. }
        | Intent::ToolCancelled { .. }
        | Intent::BoxSelect { .. }
        | Intent::BoxCancelled
        | Intent::Select { .. }
        | Intent::History(_)
        | Intent::ClearSelection => Some(intent),
    }
}

/// The start of a drag from `press` in Move, Rotate or Scale: on a handle,
/// that handle; in Move off every handle but on an object, the object is
/// selected (unless Lock selection keeps it out) and moves freely along the
/// collision, as Sapien's left press on an object does. `None`: nothing to
/// drag.
fn start_tool_drag(cx: &mut GizmoCx<'_>, options: &GizmoOptions, press: egui::Pos2, modifiers: egui::Modifiers) -> Option<Result<Drag, String>> {
    if let Some(handle) = cx.handle_under(options, press) {
        return Some(begin_drag(cx, options, handle, press));
    }
    if cx.mode != ToolMode::Move {
        return None;
    }
    let (origin, direction) = cx.eye.ray(press);
    let hit = (cx.pick)(origin, direction)?.0?;
    if !cx.editor.selection.contains(&hit) {
        if cx.editor.lock_selection {
            return Some(Err("Lock selection is on: only the selection can be dragged.".to_owned()));
        }
        let next = match click_modifier(modifiers) {
            ClickModifier::Add => {
                let mut next = cx.editor.selection.clone();
                next.add(hit);
                next
            }
            ClickModifier::Replace | ClickModifier::Toggle | ClickModifier::Remove => Selection::single(hit),
        };
        cx.editor.select(next);
    }
    Some(begin_drag(cx, options, Handle::Center, press))
}

fn point_drag(state: &mut GizmoState, pointer: Option<egui::Pos2>) {
    if let (Some(Drag { held: Held::Handle(held), .. }), Some(pointer)) = (&mut state.drag, pointer) {
        held.pointer = pointer;
    }
}

/// Move what is dragged after the pointer and axis keys have been read.
fn follow(cx: &GizmoCx<'_>, state: &mut GizmoState, options: &GizmoOptions, out: &mut Vec<GizmoOutput>) {
    let Some(drag) = &mut state.drag else { return };
    let Held::Handle(held) = &mut drag.held else { return };
    let Some(after) = drag_transforms(held, &drag.start, &cx.inputs(options)) else { return };
    let edits = drag.edits(after);
    if edits != drag.last {
        drag.last.clone_from(&edits);
        out.push(GizmoOutput::Preview(edits));
    }
}

/// The session's edits for `edits`: each part that changed (a position, a
/// placement's euler rotation, a scale); unchanged subjects are left out.
pub fn session_edits(edits: &[TransformEdit]) -> Vec<scenario_edit::TransformEdit> {
    edits
        .iter()
        .filter(|e| e.before != e.after)
        .map(|e| scenario_edit::TransformEdit {
            subject: e.subject,
            position: (e.after.position != e.before.position).then(|| point(e.after.position)),
            orientation: e.after.rotation.filter(|_| e.after.rotation != e.before.rotation).map(SubjectOrientation::Euler),
            scale: e.after.scale.filter(|_| e.after.scale != e.before.scale),
        })
        .collect()
}

/// Ask for `edits` as one undo step labelled `label`. Whether anything was
/// asked for.
fn commit(cx: &mut GizmoCx<'_>, label: &'static str, edits: &[TransformEdit]) -> bool {
    let session = session_edits(edits);
    if session.is_empty() {
        return false;
    }
    cx.edits.request(EditAction::SetTransforms { label, edits: session });
    true
}

/// The end of what is being moved, if anything is: its whole change is one
/// undo step.
fn let_go(cx: &mut GizmoCx<'_>, state: &mut GizmoState, out: &mut Vec<GizmoOutput>) {
    let Some(drag) = &state.drag else { return };
    if commit(cx, drag.label(), &drag.last) {
        state.drag = None;
        state.settling = Some(app_frame(cx.ctx) + SETTLE_FRAMES);
        out.push(GizmoOutput::Settled);
    } else {
        go_back(cx, state, out);
    }
}

/// What is being moved goes back to where it was.
fn go_back(cx: &GizmoCx<'_>, state: &mut GizmoState, out: &mut Vec<GizmoOutput>) {
    let Some(drag) = state.drag.take() else { return };
    if state.settling.is_none() {
        out.push(GizmoOutput::Cancel);
        return;
    }
    // The edit of the move before this one is still on its way: what that
    // one moved stays.
    let start: Vec<_> = drag.start.iter().map(|(_, before)| *before).collect();
    out.push(GizmoOutput::Preview(drag.edits(start)));
    state.settling = Some(app_frame(cx.ctx) + SETTLE_FRAMES);
}

/// Place mode's click (and CE's Space): create the Palettes card's current
/// entry at the collision under the pointer, else at the drawn surface under
/// it, turned by the Random yaw / pitch / roll options.
fn place_at(cx: &mut GizmoCx<'_>, state: &mut GizmoState, options: &GizmoOptions, pointer: egui::Pos2) {
    let Some((kind, entry)) = cx.palettes.current_entry() else {
        cx.say(LogLevel::Info, "Place: pick the type to place in the Palettes card first.".to_owned());
        cx.sidebar.reveal = Some(PALETTES);
        return;
    };
    let Ok(palette_index) = u16::try_from(entry) else { return };
    let (origin, direction) = cx.eye.ray(pointer);
    let on_collision = (cx.collision)(origin, mul(direction, FREE_REACH), Faces::Front).map(|hit| hit.point);
    let Some(at) = on_collision.or_else(|| (cx.pick)(origin, direction).map(|(_, at)| at)) else {
        cx.say(LogLevel::Info, "Place: nothing under the pointer to place on.".to_owned());
        return;
    };
    let rotation = creation_rotation(options, &mut state.seed);
    cx.edits.request(EditAction::Create { kind, palette_index, position: point(at), rotation, origin_bsp: None });
}

/// The gizmo's work of a frame, after the intents: a drag follows its locks
/// and Tab; else the arrows nudge and the edit queue's tool requests (Drop
/// to ground / Reset object Z, Snap to normal) run.
pub(in crate::app) fn frame(cx: &mut GizmoCx<'_>, state: &mut GizmoState, out: &mut Vec<GizmoOutput>) {
    let options = options(state, cx.game);
    let now = app_frame(cx.ctx);
    // Panes of one level share what is being moved. The one it began in goes
    // on with it, unless that one is gone.
    let pane = cx.eye.pane.id;
    let mine = state.drag.as_ref().is_none_or(|drag| drag.pane == pane || drag.seen + 1 < now);
    if state.worked.0 != now {
        state.worked.0 = now;
        state.worked.1.clear();
    }
    if mine && !state.worked.1.contains(&pane) {
        state.worked.1.push(pane);
        if let Some(drag) = &mut state.drag {
            (drag.pane, drag.seen) = (pane, now);
        }
        if cx.input.gestures.press.is_none() {
            state.refused = None;
        }
        let keys = cx.keys();
        match &mut state.drag {
            Some(Drag { held: Held::Handle(held), .. }) => {
                for change in keys.iter().filter(|change| change.down && !change.repeat && !change.modifiers.command && !change.modifiers.alt) {
                    let axis = match change.key {
                        egui::Key::X => 0,
                        egui::Key::Y => 1,
                        egui::Key::Z => 2,
                        _ => continue,
                    };
                    held.press_axis_key(axis, change.modifiers.shift);
                }
                follow(cx, state, &options, out);
            }
            Some(Drag { held: Held::Key { .. }, .. }) | None => {
                run_keys(cx, state, &options, &keys, out);
                if state.drag.is_none() {
                    if let Some(request) = cx.edits.take_tool() {
                        run_tool_request(cx, &options, request);
                    }
                    settle(cx, state, now, out);
                }
            }
        }
    }

    state.stand = match &state.drag {
        Some(drag) => cx.stand(&options, drag.now()),
        None => cx.stand(&options, cx.placed(&cx.editor.selection)),
    };
    let pointer = cx.ctx.input(|input| input.pointer.hover_pos()).filter(|at| cx.eye.pane.rect.contains(*at));
    state.hover = match (&state.stand, pointer) {
        (Some(stand), Some(at)) if state.drag.is_none() => handles::pick(&cx.eye, stand, &PLACEMENT, at),
        _ => None,
    };
}

/// The keys of a frame in which no handle is held.
fn run_keys(cx: &mut GizmoCx<'_>, state: &mut GizmoState, options: &GizmoOptions, keys: &[KeyChange], out: &mut Vec<GizmoOutput>) {
    let editing = matches!(cx.mode, ToolMode::Select | ToolMode::Move | ToolMode::Rotate | ToolMode::Scale);
    for change in keys {
        let same = matches!(&state.drag, Some(Drag { held: Held::Key { key, modifiers, .. }, .. }) if *key == change.key && *modifiers == change.modifiers);
        if !change.down {
            if state.drag.as_ref().is_some_and(|drag| drag.by_key(change.key)) {
                let_go(cx, state, out);
            }
            continue;
        }
        if !same {
            let_go(cx, state, out);
        }
        if space_claim(cx.game, cx.mode).is_some() && change.key == egui::Key::Space && !change.repeat {
            if let Some(at) = cx.ctx.input(|input| input.pointer.latest_pos()).filter(|at| cx.eye.pane.rect.contains(*at)) {
                place_at(cx, state, options, at);
            }
        } else if editing {
            nudge(cx, state, options, change, out);
        }
    }
    // The key can go up unseen: over another window, or while a text field
    // has the keyboard.
    if let Some(Drag { held: Held::Key { key, modifiers, selection }, .. }) = &state.drag {
        let down = cx.keyboard && cx.ctx.input(|input| input.focused && input.key_down(*key) && input.modifiers == *modifiers);
        if !down || !editing || cx.editor.selection != *selection {
            let_go(cx, state, out);
        }
    }
}

/// The nudge `change` asks for, if any: the first of a key that is held
/// begins it, each repeat goes on from there.
fn nudge(cx: &mut GizmoCx<'_>, state: &mut GizmoState, options: &GizmoOptions, change: &KeyChange, out: &mut Vec<GizmoOutput>) {
    if nudge_for(change.key, change.modifiers, options, WORLD_AXES).is_none() {
        return;
    }
    let now: Vec<_> = match &state.drag {
        Some(drag) => drag.now().collect(),
        None => cx.placed(&cx.editor.selection).collect(),
    };
    if now.is_empty() {
        return;
    }
    if options.lock_position {
        if !change.repeat {
            cx.say(LogLevel::Info, LOCKED.to_owned());
        }
        return;
    }
    let now = if state.drag.is_some() {
        now
    } else {
        match cx.movable(now) {
            Ok(now) => now,
            Err(why) => {
                if !change.repeat {
                    cx.say(LogLevel::Info, why);
                }
                return;
            }
        }
    };
    let Some((anchor, at)) = now.first() else { return };
    let axes = if cx.local(options) { axes_of(cx.game, anchor, at) } else { WORLD_AXES };
    let Some(nudge) = nudge_for(change.key, change.modifiers, options, axes) else { return };
    match apply_nudge(nudge, &now, axes, cx.game, options, cx.collision) {
        Ok(after) => {
            let drag = state.drag.get_or_insert_with(|| {
                let held = Held::Key { key: change.key, modifiers: change.modifiers, selection: cx.editor.selection.clone() };
                new_drag(cx, held, now)
            });
            drag.last = drag.edits(after);
            out.push(GizmoOutput::Preview(drag.last.clone()));
        }
        Err(why) => {
            // Said once, however long the key stays down.
            if !change.repeat || state.drag.is_some() {
                cx.say(LogLevel::Info, format!("Nudge refused: {why}."));
            }
            let_go(cx, state, out);
        }
    }
}

/// Drop to ground / Reset object Z and Snap to normal, answered from the
/// level's collision. A subject over a void stays, and the Log says so.
fn run_tool_request(cx: &mut GizmoCx<'_>, options: &GizmoOptions, request: ToolRequest) {
    let start: Vec<_> = cx.placed(&cx.editor.selection).collect();
    let title = match request {
        ToolRequest::ResetZ(_) => "Reset object Z",
        ToolRequest::SnapToNormal => "Snap to normal",
    };
    if start.is_empty() {
        cx.say(LogLevel::Info, format!("{title}: nothing is selected."));
        return;
    }
    if options.lock_position {
        cx.say(LogLevel::Info, LOCKED.to_owned());
        return;
    }
    let mut edits = Vec::new();
    for (subject, before) in start {
        let result = match request {
            ToolRequest::ResetZ(params) => reset_z(&before, params, cx.collision),
            ToolRequest::SnapToNormal => snap_to_normal(euler_rule(cx.game, &subject), &before, cx.collision),
        };
        match result {
            Ok(after) => edits.push(TransformEdit { subject, before, after }),
            Err(why) => cx.say(LogLevel::Warning, format!("{title}: {}: {why}; it stays where it is.", subject.label())),
        }
    }
    commit(cx, title, &edits);
}

/// Once the last edit has left the queue and its change, if it was not
/// refused, has reached the level, nothing may stand where a drag left it.
fn settle(cx: &GizmoCx<'_>, state: &mut GizmoState, now: u64, out: &mut Vec<GizmoOutput>) {
    let Some(at) = state.settling else { return };
    if cx.edits.has_pending() {
        state.settling = Some(now + SETTLE_FRAMES);
    } else if now < at {
        cx.ctx.request_repaint();
    } else {
        state.settling = None;
        out.push(GizmoOutput::Cancel);
    }
}

// ---------------------------------------------------------------------------
// Drawing

/// The selection's handles over the picture, the one in use or under the
/// pointer lit (alone under Don't draw non-selected axes), and the line an
/// axis lock keeps to. After [`frame`], in the same pane.
pub(in crate::app) fn draw(ui: &egui::Ui, cx: &GizmoCx<'_>, state: &GizmoState) {
    let Some(mut stand) = state.stand else { return };
    let painter = ui.painter_at(cx.eye.pane.rect);
    let held = state.drag.as_ref().and_then(Drag::by_handle);
    let locked = held.and_then(|held| held.lock);
    if let Some(held) = held.filter(|_| state.options.only_active_axis) {
        stand.shown &= HandleFrame::bit(held.handle) | HandleFrame::bit(held.used());
    }
    handles::draw(&painter, &cx.eye, &stand, &PLACEMENT, held.map_or(state.hover, |held| Some(held.handle)), locked);
    if let Some(Handle::Axis(axis)) = locked {
        handles::draw_line(&painter, &cx.eye, &stand, &PLACEMENT, axis);
    }
}

#[cfg(test)]
mod tests {
    use blam_sim::camera::orbiting_camera::OrbitingCamera;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::render::render_view::View;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use blam_tags::math::RealRectangle2d;

    use super::super::view::Pane;
    use super::*;

    fn subject(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    fn element(block: SubjectBlockId) -> SubjectRef {
        SubjectRef::element(PlacementSource::Scenario, block, ElementIndex::new(&[0]))
    }

    /// A view 800 by 600 points of the origin, from above and to one side,
    /// off every diagonal. About eight world units from its middle to its
    /// upper edge.
    fn view() -> View {
        let camera = OrbitingCamera {
            viewport: RealRectangle2d { x0: 0.0, x1: 800.0, y0: 0.0, y1: 600.0 },
            center: [0.0; 3],
            radius: 8.0 / 1.1,
            depth_radius: 40.0,
            yaw: 0.4,
            pitch: 0.6,
            scale: 1.0,
            perspective: true,
        };
        View::of_orbit(&camera.projection(), [800, 600])
    }

    fn eye(view: &View) -> Eye<'_> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        Eye { view, pane: Pane { id: ViewId(1), rect, size: [800, 600], pixels_per_point: 1.0 } }
    }

    fn screen(eye: &Eye<'_>, p: V3) -> egui::Pos2 {
        eye.project(p).expect("in front of the eye")
    }

    fn no_collision(_: V3, _: V3, _: Faces) -> Option<SurfaceHit> {
        None
    }

    fn held(handle: Handle, press: egui::Pos2, origin: V3) -> HeldHandle {
        HeldHandle { handle, lock: None, press, pointer: press, origin, local_axes: WORLD_AXES, free_start: None, grip: None }
    }

    fn inputs_with<'a, 'snap>(
        eye: Eye<'a>,
        options: &'a GizmoOptions,
        collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
        snap: &'snap dyn Fn() -> &'snap SnapTargets,
    ) -> DragInputs<'a, 'snap> {
        DragInputs { eye, game: Some(GameId::Halo3), family: GameFamily::Halo3, options, local: false, alt: false, collision, snap }
    }

    /// Where `held` puts the one thing at `start` with the pointer at `to`.
    fn dragged(held: &mut HeldHandle, start: SubjectTransform, to: egui::Pos2, inputs: &DragInputs<'_, '_>) -> Option<SubjectTransform> {
        held.pointer = to;
        drag_transforms(held, &[(subject(0), start)], inputs).map(|after| after[0])
    }

    #[test]
    fn each_mode_offers_its_handles() {
        let options = GizmoOptions::default();
        let count = |mode, options: &GizmoOptions, game| offered(mode, options, Some(game)).count_ones();
        assert_eq!(count(ToolMode::Move, &options, GameId::Halo3), 7);
        assert_eq!(count(ToolMode::Select, &options, GameId::Halo3), 7, "Select shows Move's");
        assert_eq!(count(ToolMode::Rotate, &options, GameId::Halo3), 4);
        assert_eq!(count(ToolMode::Look, &options, GameId::Halo3), 0);
        assert_eq!(count(ToolMode::Scale, &options, GameId::HaloCe), 0, "Halo CE placements have no scale");
        assert_eq!(offered(ToolMode::Scale, &options, Some(GameId::Halo2)), HandleFrame::bit(Handle::Scale));
        // Gravity (CE) takes the translation handles; the center stays.
        let gravity = GizmoOptions { gravity: true, ..GizmoOptions::for_game(Some(GameId::HaloCe)) };
        assert_eq!(offered(ToolMode::Move, &gravity, Some(GameId::HaloCe)), HandleFrame::bit(Handle::Center));
        assert_eq!(count(ToolMode::Move, &gravity, GameId::Halo3), 7, "control: H3 leaves gravity unbound");
    }

    #[test]
    fn an_axis_drag_moves_only_along_its_axis() {
        let view = view();
        let start = SubjectTransform { position: [1.0, 2.0, 0.5], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
        let options = GizmoOptions::default();
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&view), &options, &no_collision, &targets);
        // The press on the gizmo's origin, the release over a point off
        // every axis: the pointer moves along X, Y and Z on screen at once.
        let press = screen(&inputs.eye, start.position);
        let release = screen(&inputs.eye, add(start.position, [0.7, 1.3, 0.4]));
        let mut axis = held(Handle::Axis(1), press, start.position);
        let after = dragged(&mut axis, start, release, &inputs).expect("an answer").position;
        assert!((after[0] - 1.0).abs() < 1e-5 && (after[2] - 0.5).abs() < 1e-5, "x and z unchanged: {after:?}");
        assert!((after[1] - 2.0).abs() > 1e-3, "y moved: {after:?}");
        // The plane across Z moves two coordinates and keeps z.
        let mut plane = held(Handle::Plane(2), press, start.position);
        let free = dragged(&mut plane, start, release, &inputs).unwrap().position;
        assert!((free[0] - 1.0).abs() > 1e-3 && (free[1] - 2.0).abs() > 1e-3, "control: the plane moves two coordinates: {free:?}");
        assert!((free[2] - 0.5).abs() < 1e-5, "and keeps its normal's: {free:?}");
        // X locks the plane drag to X: only x moves.
        assert!(plane.press_axis_key(0, false));
        let locked = dragged(&mut plane, start, release, &inputs).unwrap().position;
        assert!((locked[1] - 2.0).abs() < 1e-5 && (locked[2] - 0.5).abs() < 1e-5, "y and z unchanged: {locked:?}");
        assert!((locked[0] - 1.0).abs() > 1e-3, "x moved: {locked:?}");
        // Shift+Z locks to the plane across Z; the same again lets go.
        assert!(plane.press_axis_key(2, true));
        assert_eq!(plane.lock, Some(Handle::Plane(2)));
        assert!(plane.press_axis_key(2, true));
        assert_eq!(plane.used(), Handle::Plane(2), "the handle's own plane again");
        assert_eq!(plane.lock, None);
        // Scale takes no lock.
        assert!(!held(Handle::Scale, press, start.position).press_axis_key(0, false));
    }

    #[test]
    fn grid_snap_steps_an_axis_drag() {
        let view = view();
        let start = SubjectTransform::default();
        let snap = SnapTargets::default();
        let press = screen(&eye(&view), start.position);
        let release = screen(&eye(&view), [1.3, 0.4, 0.2]);
        let targets = || &snap;
        let x = |options: &GizmoOptions| {
            let inputs = inputs_with(eye(&view), options, &no_collision, &targets);
            dragged(&mut held(Handle::Axis(0), press, start.position), start, release, &inputs).unwrap().position[0]
        };
        let snapped = x(&GizmoOptions { grid_snap: true, grid_step: 0.5, ..GizmoOptions::default() });
        assert!(((snapped / 0.5).round() * 0.5 - snapped).abs() < 1e-5 && snapped != 0.0, "a multiple of the step: {snapped}");
        // Control: without the snap the same drag lands between steps.
        let free = x(&GizmoOptions::default());
        assert!(((free / 0.5).round() * 0.5 - free).abs() > 1e-3, "{free}");
    }

    #[test]
    fn a_free_move_follows_the_collision_and_respects_the_slope() {
        let view = view();
        // The ground is z = 0; past x = 5 it is a wall-steep slope.
        let ground = |p: V3, v: V3, _: Faces| -> Option<SurfaceHit> {
            if v[2] >= 0.0 {
                return None;
            }
            let t = -p[2] / v[2];
            (0.0..=1.0).contains(&t).then(|| {
                let point = add(p, mul(v, t));
                let normal = if point[0] > 5.0 { unit_by_reciprocal_above([1.0, 0.0, 0.2], 1e-8).unwrap() } else { [0.0, 0.0, 1.0] };
                SurfaceHit { point, normal }
            })
        };
        let start = SubjectTransform { position: [0.0; 3], rotation: Some(RealEulerAngles3d::default()), scale: None };
        let options = GizmoOptions::for_game(Some(GameId::HaloCe));
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&view), &options, &ground, &targets);
        let press = screen(&inputs.eye, [0.0; 3]);
        let (o, d) = inputs.eye.ray(press);
        let mut center = held(Handle::Center, press, start.position);
        center.free_start = ground(o, mul(d, FREE_REACH), Faces::Front).map(|h| h.point);
        assert!(center.free_start.is_some());
        let moved = dragged(&mut center, start, screen(&inputs.eye, [2.0, 1.0, 0.0]), &inputs).unwrap().position;
        assert!((moved[0] - 2.0).abs() < 1e-2 && (moved[1] - 1.0).abs() < 1e-2 && moved[2].abs() < 1e-4, "{moved:?}");
        // Control: onto the steep part (79°, past CE's 70° limit) there is no answer.
        assert_eq!(dragged(&mut center, start, screen(&inputs.eye, [7.0, 0.0, 0.0]), &inputs), None);
    }

    #[test]
    fn markers_snap_a_move_but_not_to_the_dragged_objects_own() {
        let view = view();
        // The dragged object's own point is nearer the release than the marker.
        let snap = SnapTargets {
            markers: vec![(element(SubjectBlockId::TriggerVolume), [0.0, 1.5, 0.0]), (subject(0), [0.0, 1.46, 0.0])],
            object_markers: Vec::new(),
        };
        let press = screen(&eye(&view), [0.0; 3]);
        let release = screen(&eye(&view), [0.0, 1.45, 0.0]);
        fn y<'snap>(view: &View, press: egui::Pos2, release: egui::Pos2, options: &GizmoOptions, targets: &'snap dyn Fn() -> &'snap SnapTargets) -> f32 {
            let inputs = inputs_with(eye(view), options, &no_collision, targets);
            dragged(&mut held(Handle::Axis(1), press, [0.0; 3]), SubjectTransform::default(), release, &inputs).unwrap().position[1]
        }
        let on = y(&view, press, release, &GizmoOptions { snap_to_markers: true, ..GizmoOptions::default() }, &|| &snap);
        assert!((on - 1.5).abs() < 1e-4, "snapped onto the marker: {on}");
        // With snapping off nobody asks for the targets.
        let off = y(&view, press, release, &GizmoOptions::default(), &|| panic!("an unsnapped drag must not request snap targets"));
        assert!((off - 1.45).abs() < 1e-3, "{off}");
    }

    #[test]
    fn object_snap_markers_follow_the_drawn_pose_and_variant_mask() {
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;

        let marker = |region, permutation, x| {
            let mut frame = IDENTITY_TRANSFORM;
            frame[9] = x;
            ModelMarker { group: "snap point".into(), region, permutation, node: 0, frame, local: frame }
        };
        let markers = [marker(Some(0), Some(0), 1.0), marker(Some(0), Some(1), 2.0), marker(None, None, 3.0)];
        let mut transform = IDENTITY_TRANSFORM;
        let mut targets = Vec::new();
        append_object_snap_markers(&mut targets, subject(0), &markers, &transform, &[Some(0)]);
        assert_eq!(targets, [(subject(0), [1.0, 0.0, 0.0]), (subject(0), [3.0, 0.0, 0.0])]);

        transform[10] = 5.0;
        targets.clear();
        append_object_snap_markers(&mut targets, subject(0), &markers, &transform, &[Some(1)]);
        assert_eq!(targets, [(subject(0), [2.0, 5.0, 0.0]), (subject(0), [3.0, 5.0, 0.0])]);

        targets.clear();
        append_object_snap_markers(&mut targets, subject(0), &markers, &transform, &[None]);
        assert_eq!(targets, [(subject(0), [3.0, 5.0, 0.0])]);
    }

    #[test]
    fn a_ring_drag_turns_about_its_axis() {
        let view = view();
        let start = SubjectTransform { rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0), ..SubjectTransform::default() };
        let options = GizmoOptions::default();
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&view), &options, &no_collision, &targets);
        let mut ring = held(Handle::Ring(2), screen(&inputs.eye, [2.0, 0.0, 0.0]), start.position);
        let after = dragged(&mut ring, start, screen(&inputs.eye, [0.0, 2.0, 0.0]), &inputs).unwrap();
        let rotation = after.rotation.unwrap();
        assert!((rotation.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "a quarter turn of yaw: {rotation:?}");
        assert!(rotation.pitch.abs() < 1e-4 && rotation.roll.abs() < 1e-4);
        assert_eq!(after.position, [0.0; 3], "one object turns in place");
    }

    /// Angles are read by the rule of their block, never by another one's.
    #[test]
    fn a_turn_keeps_to_the_rule_of_its_block() {
        assert_eq!(euler_rule(Some(GameId::Halo3), &subject(0)), EulerRule::Placement);
        assert_eq!(euler_rule(Some(GameId::Halo3), &element(SubjectBlockId::CutsceneFlag)), EulerRule::Facing);
        for rule in [EulerRule::Placement, EulerRule::Facing] {
            let t = turned(rule, RealEulerAngles3d { yaw: 0.2, pitch: 0.0, roll: 0.0 }, [0.0, 0.0, 1.0], 0.5);
            assert!((t.yaw - 0.7).abs() < 1e-5 && t.pitch.abs() < 1e-5 && t.roll.abs() < 1e-5, "{rule:?}: {t:?}");
        }
    }

    fn plane_at(z: f32) -> impl Fn(V3, V3, Faces) -> Option<SurfaceHit> {
        move |p: V3, v: V3, _: Faces| {
            if p[0].abs() > 100.0 || v[2] >= 0.0 {
                return None;
            }
            let t = (z - p[2]) / v[2];
            (0.0..=1.0).contains(&t).then(|| SurfaceHit { point: add(p, mul(v, t)), normal: unit_by_reciprocal_above([0.0, 0.3, 1.0], 1e-8).unwrap() })
        }
    }

    #[test]
    fn drop_to_ground_lands_on_the_surface_below_and_not_over_a_void() {
        let ground = plane_at(2.0);
        let up_high = SubjectTransform { position: [3.0, -4.0, 9.0], rotation: Some(RealEulerAngles3d { yaw: 0.4, pitch: 0.0, roll: 0.0 }), scale: Some(1.5) };
        let (landed, _) = drop_to_ground(&up_high, &ground).expect("ground below");
        assert_eq!(&landed.position[..2], &[3.0, -4.0], "straight down");
        assert!((landed.position[2] - 2.0).abs() < 1e-4, "onto z = 2: {:?}", landed.position);
        assert_eq!((landed.rotation, landed.scale), (up_high.rotation, up_high.scale), "only z changes");
        // Already on the ground: it stays.
        assert!((drop_to_ground(&landed, &ground).unwrap().0.position[2] - landed.position[2]).abs() < 1e-4);
        // Control: over a void nothing moves and the reason says why.
        let void = SubjectTransform { position: [500.0, 0.0, 9.0], ..up_high };
        let why = drop_to_ground(&void, &ground).unwrap_err();
        assert!(why.contains("nothing below"), "{why}");
    }

    #[test]
    fn reset_z_looks_down_up_or_both_within_its_distance() {
        // A floor at z = 0 seen from above (front) and from below (back), and a
        // ceiling at z = 6 seen from below only.
        let level = |p: V3, v: V3, faces: Faces| -> Option<SurfaceHit> {
            let mut best: Option<(f32, SurfaceHit)> = None;
            for (z, normal, from_below_is_front) in [(0.0f32, [0.0, 0.0, 1.0], false), (6.0, [0.0, 0.0, -1.0], true)] {
                if v[2].abs() < 1e-9 {
                    continue;
                }
                let t = (z - p[2]) / v[2];
                let front = (v[2] > 0.0) == from_below_is_front;
                if (0.0..=1.0).contains(&t) && (front || faces == Faces::Both) && best.is_none_or(|(b, _)| t < b) {
                    best = Some((t, SurfaceHit { point: add(p, mul(v, t)), normal }));
                }
            }
            best.map(|(_, hit)| hit)
        };
        let params = |max_distance: f32, direction: ResetZDirection| ResetZParams { max_distance, direction };
        let above = SubjectTransform { position: [1.0, 1.0, 2.0], rotation: None, scale: None };
        let buried = SubjectTransform { position: [1.0, 1.0, -1.5], rotation: None, scale: None };
        let z = |r: Result<SubjectTransform, String>| r.map(|t| (t.position[2] * 1000.0).round() / 1000.0);
        assert_eq!(z(reset_z(&above, params(10.0, ResetZDirection::Down), &level)), Ok(0.0));
        assert_eq!(z(reset_z(&buried, params(10.0, ResetZDirection::Up), &level)), Ok(0.0), "up out of the ground");
        assert_eq!(z(reset_z(&above, params(10.0, ResetZDirection::Both), &level)), Ok(0.0), "the floor is nearer than the ceiling");
        let high = SubjectTransform { position: [1.0, 1.0, 5.0], rotation: None, scale: None };
        assert_eq!(z(reset_z(&high, params(10.0, ResetZDirection::Both), &level)), Ok(6.0), "the ceiling is nearer");
        // Control: out of reach, nothing moves and the reason says which way.
        let why = reset_z(&above, params(1.0, ResetZDirection::Down), &level).unwrap_err();
        assert!(why.contains("down"), "{why}");
    }

    #[test]
    fn the_session_gets_only_what_changed() {
        let before = SubjectTransform { position: [1.0, 2.0, 3.0], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
        let moved = TransformEdit { subject: subject(0), before, after: SubjectTransform { position: [1.0, 2.0, 4.0], ..before } };
        let turned = TransformEdit {
            subject: subject(1),
            before,
            after: SubjectTransform { rotation: Some(RealEulerAngles3d { yaw: 0.5, pitch: 0.0, roll: 0.0 }), ..before },
        };
        let still = TransformEdit { subject: subject(2), before, after: before };
        let session = session_edits(&[moved, turned, still]);
        assert_eq!(session.len(), 2, "an unchanged subject is left out");
        assert_eq!(session[0].position, Some(RealPoint3d { x: 1.0, y: 2.0, z: 4.0 }));
        assert_eq!((session[0].orientation.is_none(), session[0].scale), (true, None), "only the position moved");
        assert_eq!(session[1].position, None);
        assert_eq!(session[1].orientation, Some(SubjectOrientation::Euler(RealEulerAngles3d { yaw: 0.5, pitch: 0.0, roll: 0.0 })));
        // Halo CE's placements take no scale back.
        let p = pose(&before).unwrap();
        assert_eq!(pose_transform(GameFamily::Halo1, p).scale, None);
        assert_eq!(pose_transform(GameFamily::Halo3, p).scale, Some(1.0));
        // A marker is shown where it is dragged too; nowhere is no place.
        assert_eq!(pose(&SubjectTransform { rotation: None, scale: None, ..before }).unwrap().position, before.position);
        assert_eq!(pose(&SubjectTransform { position: [f32::NAN, 0.0, 0.0], ..before }), None);
    }

    /// A page with two things in its level, both selected.
    struct Page {
        ctx: egui::Context,
        view: View,
        state: GizmoState,
        editor: EditorTabState,
        edits: EditRequests,
        input: ViewportState,
        log: ScenarioLog,
        mode: ToolMode,
        keyboard: bool,
        things: [(SubjectRef, SubjectTransform); 2],
        /// Those that no edit can move.
        fixed: Vec<SubjectRef>,
    }

    impl Page {
        fn new(others: SubjectRef) -> Self {
            let first = SubjectTransform { position: [1.0, 2.0, 0.0], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
            let mut editor = EditorTabState { selection: Selection::single(others), ..EditorTabState::default() };
            editor.selection.add(subject(0));
            Page {
                ctx: egui::Context::default(),
                view: view(),
                state: GizmoState::default(),
                editor,
                edits: EditRequests::default(),
                input: ViewportState::default(),
                log: ScenarioLog::default(),
                mode: ToolMode::Move,
                keyboard: true,
                things: [(subject(0), first), (others, SubjectTransform { position: [2.0, 2.0, 0.0], ..first })],
                fixed: Vec::new(),
            }
        }

        /// One app frame with `intents` and the keys `events`.
        fn frame(&mut self, intents: Vec<Intent>, events: Vec<egui::Event>) -> Vec<GizmoOutput> {
            let modifiers = events.iter().rev().find_map(|event| match event {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            });
            let raw = egui::RawInput {
                events: std::iter::once(egui::Event::ModifiersChanged(modifiers.unwrap_or_default())).chain(events).collect(),
                ..egui::RawInput::default()
            };
            let Page { ctx, view, state, editor, edits, input, log, mode, keyboard, things, fixed } = self;
            let transform_of = |s: &SubjectRef| things.iter().find(|(thing, _)| thing == s).map(|(_, at)| *at);
            let why_fixed = |subjects: &[SubjectRef]| -> Vec<Option<String>> {
                subjects.iter().map(|subject| fixed.contains(subject).then(|| format!("{} is fixed", subject.label()))).collect()
            };
            let snap = SnapTargets::default();
            let mut out = Vec::new();
            let mut intents = Some(intents);
            let _ = crate::app::run_ui_test(ctx, raw, |ui| {
                let Some(intents) = intents.take() else { return };
                let mut cx = GizmoCx {
                    ctx: ui.ctx(),
                    game: Some(GameId::Halo3),
                    family: GameFamily::Halo3,
                    eye: eye(view),
                    mode: *mode,
                    editor: &mut *editor,
                    edits: &mut *edits,
                    palettes: &PaletteState::default(),
                    input: &mut *input,
                    sidebar: &mut SidebarState::default(),
                    log: &mut *log,
                    transform_of: &transform_of,
                    why_fixed: &why_fixed,
                    collision: &no_collision,
                    pick: &mut |_, _| None,
                    snap: &|| &snap,
                    keyboard: *keyboard,
                };
                for intent in intents {
                    assert_eq!(route(&mut cx, state, intent, &mut out), None, "the gizmo takes its own drag");
                }
                super::frame(&mut cx, state, &mut out);
            });
            out
        }

        fn key(&mut self, key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> Vec<GizmoOutput> {
            self.frame(Vec::new(), vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }])
        }

        fn drag(&self, to: V3, finished: bool) -> Intent {
            let eye = eye(&self.view);
            // On the X axis's handle, outside the squares.
            let press = add([1.5, 2.0, 0.0], [0.8 * PLACEMENT.axis * eye.world_per_point([1.5, 2.0, 0.0]), 0.0, 0.0]);
            Intent::ToolDrag {
                mode: ToolMode::Move,
                origin: screen(&eye, press),
                pos: screen(&eye, add(press, to)),
                modifiers: egui::Modifiers::default(),
                finished,
            }
        }
    }

    /// The edits of `out`'s last preview.
    fn shown(out: &[GizmoOutput]) -> &[TransformEdit] {
        let preview = out.iter().rev().find_map(|output| match output {
            GizmoOutput::Preview(edits) => Some(edits.as_slice()),
            GizmoOutput::Cancel | GizmoOutput::Settled => None,
        });
        preview.unwrap_or_else(|| panic!("no preview in {out:?}"))
    }

    /// A release asks for one step that moves every selected object; Esc
    /// mid-drag drops the preview and asks for nothing.
    #[test]
    fn a_release_commits_every_selected_object_and_esc_commits_nothing() {
        let mut page = Page::new(subject(1));
        page.keyboard = false;
        let out = page.frame(vec![page.drag([1.5, 0.0, 0.0], false)], Vec::new());
        assert_eq!(out.len(), 1, "a preview and nothing else: {out:?}");
        assert!(page.state.drag.is_some() && !page.edits.has_pending());
        let released = page.frame(vec![page.drag([1.5, 0.0, 0.0], true)], Vec::new());
        assert_eq!(released, [GizmoOutput::Settled], "the preview stays until the document says the same");
        assert!(page.state.drag.is_none() && page.edits.has_pending(), "one step is asked for");
        let edits = session_edits(shown(&out));
        assert_eq!(edits.len(), 2, "every selected object moves");
        for edit in &edits {
            let start = page.things.iter().find(|(subject, _)| *subject == edit.subject).expect("one of them").1;
            let p = edit.position.expect("a new position");
            assert!((p.x - start.position[0] - 1.5).abs() < 1e-2, "moved along x with the pointer: {p:?}");
            assert!((p.y - start.position[1]).abs() < 1e-4 && (p.z - start.position[2]).abs() < 1e-4, "only along x: {p:?}");
            assert_eq!((edit.orientation.is_none(), edit.scale), (true, None), "a move writes only the position");
        }

        let mut page = Page::new(subject(1));
        page.frame(vec![page.drag([1.5, 0.0, 0.0], false)], Vec::new());
        let cancelled = page.frame(vec![Intent::ToolCancelled { mode: ToolMode::Move }], Vec::new());
        assert_eq!(cancelled, [GizmoOutput::Cancel], "the preview goes");
        assert!(!page.edits.has_pending(), "a cancelled drag asks for no edit");
    }

    /// What no edit can move is not dragged or nudged, and the log says why.
    /// What can be moved beside it still moves.
    #[test]
    fn what_cannot_be_moved_begins_no_drag_and_the_log_says_why() {
        use egui::{Key, Modifiers};
        let mut page = Page::new(subject(1));
        page.fixed = vec![subject(0), subject(1)];
        for finished in [false, false, true] {
            assert!(page.frame(vec![page.drag([1.5, 0.0, 0.0], finished)], Vec::new()).is_empty());
            assert!(page.state.drag.is_none() && !page.edits.has_pending());
        }
        assert!(page.log.lines.iter().all(|line| line.text.contains("is fixed")) && !page.log.lines.is_empty());
        let lines = page.log.lines.len();
        assert!(page.key(Key::ArrowRight, true, Modifiers::NONE).is_empty());
        assert!(page.state.drag.is_none());
        assert_eq!(page.log.lines.len(), lines + 1);

        // Control: the other one alone still moves.
        page.fixed = vec![subject(1)];
        let out = page.frame(vec![page.drag([1.5, 0.0, 0.0], false)], Vec::new());
        assert_eq!(shown(&out).iter().map(|edit| edit.subject).collect::<Vec<_>>(), [subject(0)]);
    }

    /// An edit that is refused leaves the queue and changes nothing: what the
    /// drag moved goes back.
    #[test]
    fn a_refused_edit_puts_the_dragged_things_back() {
        let mut page = Page::new(subject(1));
        page.frame(vec![page.drag([1.5, 0.0, 0.0], true)], Vec::new());
        for _ in 0..2 * SETTLE_FRAMES {
            assert!(page.frame(Vec::new(), Vec::new()).is_empty(), "it waits as long as the edit does");
        }
        assert!(page.edits.discard_stale());
        let mut out = Vec::new();
        for _ in 0..=SETTLE_FRAMES {
            out.extend(page.frame(Vec::new(), Vec::new()));
        }
        assert_eq!(out, [GizmoOutput::Cancel]);
    }

    /// However long an arrow key is held, it is one step: asked for when the
    /// key goes up, when another one goes down or when the view loses the
    /// keyboard.
    #[test]
    fn a_held_nudge_is_one_step() {
        use egui::{Key, Modifiers};
        let mut page = Page::new(subject(1));
        for steps in 1..=3 {
            let out = page.key(Key::ArrowRight, true, Modifiers::NONE);
            let x = shown(&out)[0].after.position[0];
            assert!((x - 1.0 - steps as f32 * 0.01).abs() < 1e-5, "repeat {steps}: {x}");
            assert!(!page.edits.has_pending(), "nothing is asked for while it is down");
        }
        assert!(page.frame(Vec::new(), Vec::new()).is_empty(), "it is still down");
        assert_eq!(page.key(Key::ArrowRight, false, Modifiers::NONE), [GizmoOutput::Settled]);
        assert!(page.edits.has_pending());

        let mut page = Page::new(subject(1));
        page.key(Key::ArrowRight, true, Modifiers::NONE);
        let other = page.key(Key::ArrowUp, true, Modifiers::NONE);
        assert_eq!(other.first(), Some(&GizmoOutput::Settled), "another key ends it");
        assert!(shown(&other)[0].after.position[1] > 2.0, "and begins its own");
        page.keyboard = false;
        assert_eq!(page.frame(Vec::new(), Vec::new()), [GizmoOutput::Settled], "without the keyboard no release is heard");
    }

    /// Markers move with the rest, but nothing turns or scales them.
    #[test]
    fn a_marker_moves_and_keeps_its_orientation() {
        use egui::{Key, Modifiers};
        let marker = element(SubjectBlockId::CutsceneFlag);
        let mut page = Page::new(marker);
        let moved = page.key(Key::ArrowRight, true, Modifiers::NONE);
        let edit = shown(&moved).iter().find(|edit| edit.subject == marker).expect("the marker moves");
        assert_eq!((edit.after.rotation, edit.after.scale), (None, None));
        assert!(pose(&edit.after).is_some(), "and is shown where it is");
        page.key(Key::ArrowRight, false, Modifiers::NONE);
        page.editor.select(Selection::single(marker));
        let command = Modifiers { command: true, ctrl: true, ..Modifiers::NONE };
        assert!(page.key(Key::ArrowLeft, true, command).is_empty(), "a marker alone is not turned");
        assert_eq!(page.log.lines.len(), 1, "and the log says why");
    }

    /// A scale drag starts from the scale the game draws: a stored 0 is
    /// drawn as 1, so half again makes it 1.5 (0 × 1.5 left it 0, the edit
    /// changed nothing). Control: a stored 2 becomes 3; Halo CE's none stays none.
    #[test]
    fn a_scale_starts_from_the_drawn_scale() {
        let t = |scale| SubjectTransform { position: [1.0, 2.0, 3.0], rotation: Some(RealEulerAngles3d::default()), scale };
        assert_eq!(scaled(&t(Some(0.0)), 1.5).scale, Some(1.5));
        assert_eq!(scaled(&t(Some(-1.0)), 1.5).scale, Some(1.5), "below 0 draws as 1 too");
        assert_eq!(scaled(&t(Some(2.0)), 1.5).scale, Some(3.0), "control: a stored scale is kept");
        assert_eq!(scaled(&t(None), 1.5).scale, None);
        let before = t(Some(0.0));
        let session = session_edits(&[TransformEdit { subject: subject(0), before, after: scaled(&before, 1.5) }]);
        assert_eq!(session.len(), 1, "the drag writes the new scale");
        assert_eq!(session[0].scale, Some(1.5));
        assert_eq!(scaled(&before, 1.5).position, before.position, "only the scale changes");
    }

    #[test]
    fn snap_to_normal_stands_the_object_on_the_surface() {
        let ground = plane_at(0.0);
        let t = SubjectTransform { position: [0.0, 0.0, 1.0], rotation: Some(RealEulerAngles3d { yaw: 0.3, pitch: 0.0, roll: 0.0 }), scale: None };
        for rule in [EulerRule::Placement, EulerRule::Facing] {
            let snapped = snap_to_normal(rule, &t, &ground).unwrap();
            let [forward, _, up] = rule.axes(snapped.rotation.unwrap());
            let n = unit_by_reciprocal_above([0.0, 0.3, 1.0], 1e-8).unwrap();
            assert!(dot(up, n) > 0.9999, "{rule:?}: up {up:?}");
            assert!(dot(forward, n).abs() < 1e-4, "forward lies in the surface");
            assert_eq!(snapped.position, t.position, "it does not move");
        }
        // Control: a marker with no orientation is refused.
        assert!(snap_to_normal(EulerRule::Placement, &SubjectTransform { rotation: None, ..t }, &ground).is_err());
    }

    #[test]
    fn nudges_follow_sapiens_keys() {
        use egui::{Key, Modifiers};
        let options = GizmoOptions::for_game(Some(GameId::HaloCe));
        let none = Modifiers::NONE;
        let shift = Modifiers { shift: true, ..none };
        let command = Modifiers { command: true, ctrl: true, ..none };
        let alt = Modifiers { alt: true, ..none };
        assert_eq!(nudge_for(Key::ArrowRight, none, &options, WORLD_AXES), Some(Nudge::Move([0.01, 0.0, 0.0])));
        assert_eq!(nudge_for(Key::ArrowUp, none, &options, WORLD_AXES), Some(Nudge::Move([0.0, 0.01, 0.0])));
        assert_eq!(nudge_for(Key::ArrowUp, shift, &options, WORLD_AXES), Some(Nudge::Move([0.0, 0.0, 0.01])));
        assert_eq!(nudge_for(Key::PageDown, none, &options, WORLD_AXES), Some(Nudge::Move([0.0, 0.0, -0.01])));
        assert_eq!(nudge_for(Key::ArrowLeft, command, &options, WORLD_AXES), Some(Nudge::Turn(2, 10f32.to_radians())));
        assert_eq!(nudge_for(Key::ArrowLeft, Modifiers { shift: true, ..command }, &options, WORLD_AXES), Some(Nudge::Turn(0, 10f32.to_radians())));
        // Control: Alt+Left is the history's, not a nudge.
        assert_eq!(nudge_for(Key::ArrowLeft, alt, &options, WORLD_AXES), None);
    }

    #[test]
    fn a_gravity_nudge_follows_the_ground_and_a_vertical_one_does_not() {
        let ground = plane_at(0.0);
        let start = [(subject(0), SubjectTransform { position: [0.0; 3], rotation: Some(RealEulerAngles3d::default()), scale: None })];
        let game = Some(GameId::HaloCe);
        let options = GizmoOptions { gravity: true, ..GizmoOptions::for_game(game) };
        let sideways = apply_nudge(Nudge::Move([0.5, 0.0, 0.0]), &start, WORLD_AXES, game, &options, &ground).unwrap();
        let p = sideways[0].position;
        assert!((p[0] - 0.5).abs() < 1e-6 && p[1] == 0.0 && p[2].abs() < 1e-4, "{p:?}");
        let up = apply_nudge(Nudge::Move([0.0, 0.0, 0.5]), &start, WORLD_AXES, game, &options, &ground).unwrap();
        assert_eq!(up[0].position, [0.0, 0.0, 0.5], "gravity is suspended for a vertical nudge");
        // Control: a slope past the limit refuses the nudge.
        let steep = |p: V3, v: V3, f: Faces| plane_at(0.0)(p, v, f).map(|h| SurfaceHit { normal: unit_by_reciprocal_above([1.0, 0.0, 0.1], 1e-8).unwrap(), ..h });
        assert!(apply_nudge(Nudge::Move([0.5, 0.0, 0.0]), &start, WORLD_AXES, game, &options, &steep).is_err());
    }

    #[test]
    fn decal_rotation_snaps_to_quarter_turns_unless_alt() {
        let q = std::f32::consts::FRAC_PI_2;
        assert_eq!(decal_snap(q + 0.05, false), q);
        assert_eq!(decal_snap(q + 0.05, true), q + 0.05, "Alt frees it");
        assert_eq!(decal_snap(q + 0.3, false), q + 0.3, "control: outside the window it stays");
    }

    #[test]
    fn creation_rotation_is_random_only_where_asked() {
        let mut seed = 7;
        let none = creation_rotation(&GizmoOptions::default(), &mut seed);
        assert_eq!(none, RealEulerAngles3d::default());
        let yaw_only = GizmoOptions { random_yaw: true, ..GizmoOptions::default() };
        let a = creation_rotation(&yaw_only, &mut seed);
        let b = creation_rotation(&yaw_only, &mut seed);
        assert!(a.yaw != b.yaw && (0.0..TAU).contains(&a.yaw));
        assert_eq!((a.pitch, a.roll), (0.0, 0.0));
    }

    #[test]
    fn the_options_take_each_games_defaults() {
        let (mut a, mut b) = (GizmoState::default(), GizmoState::default());
        assert_eq!(options(&mut a, Some(GameId::HaloCe)).max_slope_degrees, 70.0);
        assert_eq!(options(&mut b, Some(GameId::Halo3)).max_slope_degrees, 90.0);
        let mut changed = options(&mut a, Some(GameId::HaloCe));
        changed.translate_nudge = 0.5;
        set_options(&mut a, changed);
        assert_eq!(options(&mut a, Some(GameId::HaloCe)).translate_nudge, 0.5, "kept");
        assert_eq!(options(&mut b, Some(GameId::Halo3)).translate_nudge, 0.01, "control: another tab keeps its own");
        assert!(has_gravity(Some(GameId::Halo2)) && !has_gravity(Some(GameId::Halo3Odst)));
        assert_eq!(space_claim(Some(GameId::HaloCe), ToolMode::Place), Some(SpaceClaim::CePlace));
        assert_eq!(space_claim(Some(GameId::Halo3), ToolMode::Place), None);
    }
}
