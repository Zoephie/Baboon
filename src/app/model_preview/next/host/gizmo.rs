//! The scenario view's gizmo and placement tools (plan §1.4, §2.5; P3-D).
//!
//! - **Handles.** Move: a centre (free move along the level's collision,
//!   Sapien's `simple_free_move_task`), three axes and three planes. Rotate:
//!   three rings (and the centre). Scale: one uniform handle (placements hold
//!   one scale; Halo CE's hold none, so the Scale mode is not offered there).
//!   They are sized in screen points ([`AXIS_LENGTH_PT`]) and picked in
//!   screen space with a trackpad-sized tolerance ([`HIT_RADIUS_PT`]); the
//!   nearest handle under the pointer wins, and a click off every handle
//!   selects what is under it as Select mode would. Select mode shows the
//!   Move handles too: a drag that starts on one moves the selection (§2.5),
//!   any other drag still boxes.
//! - **Laptop first.** Every drag is the left button. While dragging, X, Y
//!   or Z locks the move to that axis and Shift+X/Y/Z to the plane across it
//!   (rotate: X/Y/Z picks the ring); the same key again lets go. Tab held
//!   uses the anchor's local axes, as every Sapien does
//!   (`GetAsyncKeyState(9)`, `haloce.md` §5), and so does the Tool options
//!   card's Local axes.
//! - **Keys** (the viewport holds the keyboard): arrows nudge X/Y, Shift+Up
//!   / Down and PageUp / PageDown nudge Z, Cmd/Ctrl+arrows rotate by the
//!   angular nudge, Cmd/Ctrl+Shift+Left/Right about the third axis (CE).
//!   Halo CE's Place mode takes Space to create at the cursor. End, N and
//!   Cmd/Ctrl+Alt+Z are P3-B's bindings (Drop to ground, Snap to normal,
//!   Reset object Z…): they arrive here as P3-B's tool requests, because the
//!   collision queries are here.
//! - **Writing.** Nothing here writes the document. A drag yields
//!   [`GizmoOutput::Preview`] each frame (P3-C's drag overrides) and, on
//!   release, one `EditAction::SetTransforms` through P3-B's session (one
//!   undo step); nudges, drops and snaps request theirs at once. Place mode
//!   requests P3-B's `EditAction::Create` with P3-E's current palette entry.
//! - **Engine queries.** Free move, drop to ground, snap to normal, gravity
//!   and the slope limit cast against the level's collision
//!   (`LevelCollision::test_vector` over the active BSPs, [`level_collision`]),
//!   not the drawn meshes, so a dragged object never lands on itself.
//!
//! The options (Sapien's dlg 228, "Tool window") are the tab's
//! [`GizmoOptions`], shown by the Tool options card (C6,
//! `sidebar/tool_options.rs`). Owned by P3-D.

use std::f32::consts::TAU;

use blam_sim::render::render_objects_static_lighting_halo2::rotate_euler;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_tags::math::matrix_math::euler_basis;
use blam_tags::game::GameFamily;
use blam_sim::scenario::scenario_subjects::SubjectOrientation;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::math::matrix_math::rotation_to_angles;
use blam_tags::game::GameId;
use blam_tags::math::real_math::{self, cross, dot, length, minus as sub, plus as add, scaled as mul, unit_by_reciprocal_above};
use blam_tags::math::{RealEulerAngles3d, RealPoint3d, RealVector3d};
use eframe::egui;

use super::input::gestures::PressKind;
use super::input::{Intent, SpaceClaim, click_modifier, with_viewport_state};
use super::sidebar::{self, LogLevel, palettes};
use super::state::with_tab_state;
use super::toolbar::{self, ToolMode};
use {blam_sim::camera::flying_camera::FlyingCamera, blam_sim::render::render_view::View};
use crate::app::model_preview::next::editor::edit::{self, EditAction, ResetZDirection, ResetZParams, ToolRequest};
use crate::app::model_preview::next::editor::sync::LivePatch;
use blam_render::render::render_picking_placements::PlacementIndex;
use crate::app::model_preview::next::editor::selection::{EditorTabState, Selection, project_to_screen};
use blam_sim::scenario::scenario_subjects::SubjectBlockId;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_render::render::render_visibility::{camera_ray, tan_half};
use blam_render::main::main_game::LoadedLevel;
use blam_render::render::render_scene_patch::PlacementPose;
use blam_render::render::render_picking::AnalyticSubject;
use blam_render::render::render_debug::OverlayLines;

type V3 = [f32; 3];

/// Screen points within which a handle is hit: a 28 pt wide target, about
/// a fingertip on a trackpad.
pub const HIT_RADIUS_PT: f32 = 14.0;
/// The centre handle's disc (points): inside it the distance is zero.
pub const CENTER_RADIUS_PT: f32 = 12.0;
/// An axis handle's length on screen (points), whatever the distance.
pub const AXIS_LENGTH_PT: f32 = 110.0;
/// Where an axis handle starts, as a fraction of its length (the centre
/// disc owns the inside).
const AXIS_START: f32 = 0.24;
/// A plane handle's square, between these fractions of the axis length.
const PLANE_NEAR: f32 = 0.3;
const PLANE_FAR: f32 = 0.52;
/// A rotation ring's radius, as a fraction of the axis length.
const RING_RADIUS: f32 = 0.9;
const RING_SEGMENTS: usize = 48;
/// A move snaps to a marker whose projection lies within this many points
/// of the anchor's.
pub const SNAP_RADIUS_PT: f32 = 12.0;
/// Drop to ground and snap to normal cast down from this far above the
/// origin (an object resting on the ground lands where it is).
pub const DROP_LIFT: f32 = 0.05;
/// How far down a drop looks (world units).
pub const DROP_REACH: f32 = 1024.0;
/// How far a free move's pointer ray looks (world units).
pub const FREE_REACH: f32 = 4096.0;
/// Halo 3 snaps a decal's rotation to a quarter turn within this many
/// radians, unless Alt is held (plan §1.4).
pub const DECAL_SNAP_WINDOW: f32 = 0.1;
/// Below this, a ray is taken as parallel to a plane or a line.
const PARALLEL: f32 = 1e-4;
/// Frames after a drag's commit before it settles ([`GizmoOutput::Settled`]):
/// the session runs the step on the next frame (unless it waits for a
/// resource tag to open: it settles once it ran), the app applies it as that
/// frame ends, and the sync, which runs before the view draws, follows it on
/// the one after; a refused step must not leave the preview.
const SETTLE_FRAMES: u64 = 3;

/// The gizmo's colours (sRGB): the axes, the centre, the handle being
/// dragged and the one under the pointer.
pub const AXIS_COLOURS: [[u8; 4]; 3] = [[232, 64, 64, 255], [84, 204, 84, 255], [72, 128, 255, 255]];
pub const CENTER_COLOUR: [u8; 4] = [236, 236, 236, 255];
pub const ACTIVE_COLOUR: [u8; 4] = [255, 220, 0, 255];
pub const HOVER_HANDLE_COLOUR: [u8; 4] = [255, 255, 255, 255];
const SCALE_COLOUR: [u8; 4] = [255, 160, 48, 255];

// ---------------------------------------------------------------------------
// What the gizmo works on and hands out

/// A subject's placement as the gizmo edits it: world position, yaw / pitch
/// / roll in radians (`None` for a subject with no orientation, such as a
/// point marker), and scale (`None` where the block has none: Halo CE).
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

/// What the gizmo asks of the scene (P3-C's drag overrides).
#[derive(Clone, Debug, PartialEq)]
pub enum GizmoOutput {
    /// A drag in flight: show these transforms (`LiveSync::set_override`
    /// per placement, [`pose`]).
    Preview(Vec<TransformEdit>),
    /// The drag was cancelled: drop the preview (`LiveSync::clear_overrides`).
    Cancel,
    /// The drag's commit settled (the session ran or refused it): drop the
    /// preview once the view draws the document (`LiveSync::settle_overrides`).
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

/// What a free or axis move can snap to: scenario markers (Snap to
/// markers) and object model markers (Snap to object markers, OD+).
#[derive(Clone, Debug, Default)]
pub struct SnapTargets {
    pub markers: Vec<(SubjectRef, V3)>,
    pub object_markers: Vec<(SubjectRef, V3)>,
}

/// A gizmo part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Handle {
    /// Free move along collision.
    Center,
    /// Move along axis 0 / 1 / 2.
    Axis(usize),
    /// Move in the plane across axis 0 / 1 / 2.
    Plane(usize),
    /// Rotate about axis 0 / 1 / 2.
    Ring(usize),
    /// Uniform scale.
    Scale,
}

/// What a drag follows: its handle's, or a key's lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Constraint {
    Free,
    Axis(usize),
    Plane(usize),
    Ring(usize),
    Scale,
}

impl Handle {
    pub fn constraint(self) -> Constraint {
        match self {
            Handle::Center => Constraint::Free,
            Handle::Axis(k) => Constraint::Axis(k),
            Handle::Plane(k) => Constraint::Plane(k),
            Handle::Ring(k) => Constraint::Ring(k),
            Handle::Scale => Constraint::Scale,
        }
    }

    fn translates(self) -> bool {
        matches!(self, Handle::Center | Handle::Axis(_) | Handle::Plane(_))
    }
}

// ---------------------------------------------------------------------------
// Options (C6)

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
    /// rather than the selection's centre.
    pub rotate_locally: bool,
    /// Grid snap (a Baboon extra): axis and plane moves step by this.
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
    /// `game`'s defaults. Halo CE's are read (`haloce.md` §3.5: nudge 0.01,
    /// 10°, slope 70°); Halo 3's slope is 90° (`halo3.md` §3.3). The other
    /// games' defaults are not in the census and take Halo CE's nudges and
    /// Halo 3's slope.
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
/// control unbound, `halo3.md` §3.3).
pub fn has_gravity(game: Option<GameId>) -> bool {
    matches!(game, Some(GameId::HaloCe | GameId::Halo2))
}

/// Whether `game`'s placements hold a scale (every game but Halo CE).
pub fn has_scale(game: Option<GameId>) -> bool {
    game != Some(GameId::HaloCe)
}

/// The tab's options, with `game`'s defaults the first time (or when the
/// tab's game changed).
pub fn options(ctx: &egui::Context, tab_key: &str, game: Option<GameId>) -> GizmoOptions {
    with_tab_state::<GizmoOptions, _>(ctx, tab_key, |options| {
        if options.game != game {
            *options = GizmoOptions::for_game(game);
        }
        options.clone()
    })
}

/// Replace the tab's options.
pub fn set_options(ctx: &egui::Context, tab_key: &str, options: GizmoOptions) {
    with_tab_state::<GizmoOptions, _>(ctx, tab_key, |kept| *kept = options);
}

// ---------------------------------------------------------------------------
// Vector helpers

/// `v` turned `angle` radians about the unit `axis` (right-handed).
pub fn rotate_about(v: V3, axis: V3, angle: f32) -> V3 {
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
// Orientation per family

/// A placement's forward, left and up (world) from its yaw, pitch and roll:
/// `euler_basis` (H3 G `0x1800A1540`) for every family. Halo 2's placement
/// matrix is the same (Sapien `0x5C3F60`, through `rotate_euler`, which
/// the level build places its objects with).
pub fn basis_of(family: GameFamily, rotation: RealEulerAngles3d) -> [V3; 3] {
    match family {
        GameFamily::Halo2 => WORLD_AXES.map(|axis| rotate_euler(rotation, axis)),
        _ => euler_basis(rotation),
    }
}

/// The yaw, pitch and roll whose [`basis_of`] is `basis` (forward, left,
/// up): `matrix4x3_rotation_to_angles` (M `0x1401EBC60`), every family.
pub fn angles_of(_family: GameFamily, basis: [V3; 3]) -> RealEulerAngles3d {
    rotation_to_angles(basis)
}

/// `rotation` turned `angle` about the world `axis`.
pub fn turned(family: GameFamily, rotation: RealEulerAngles3d, axis: V3, angle: f32) -> RealEulerAngles3d {
    angles_of(family, basis_of(family, rotation).map(|row| rotate_about(row, axis, angle)))
}

// ---------------------------------------------------------------------------
// Screen

/// The camera and frame the gizmo is seen through.
#[derive(Clone, Copy)]
pub struct Eye<'a> {
    pub camera: &'a FlyingCamera,
    /// The view's pixels.
    pub size: [u32; 2],
    pub pixels_per_point: f32,
}

impl Eye<'_> {
    pub fn view(&self) -> View {
        self.camera.view(self.size)
    }

    /// The pointer ray through pixel `px` (top-left origin, y down).
    pub fn ray(&self, px: [f32; 2]) -> (V3, V3) {
        let [w, h] = self.size.map(|side| side.max(1) as f32);
        camera_ray(self.camera, self.size, [px[0] / w * 2.0 - 1.0, 1.0 - px[1] / h * 2.0])
    }

    /// World units per pixel at `p`'s depth.
    pub fn world_per_pixel(&self, view: &View, p: V3) -> f32 {
        let depth = view.depth_of(p).max(0.05);
        2.0 * depth * tan_half(self.camera, self.size)[1] / self.size[1].max(1) as f32
    }

    fn points(&self, pt: f32) -> f32 {
        pt * self.pixels_per_point
    }
}

fn distance_2d(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn segment_distance_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 1e-9 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0) } else { 0.0 };
    distance_2d(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

fn inside_quad(p: [f32; 2], q: &[[f32; 2]; 4]) -> bool {
    let side = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let signs: Vec<f32> = (0..4).map(|i| side(q[i], q[(i + 1) % 4])).collect();
    signs.iter().all(|&s| s >= 0.0) || signs.iter().all(|&s| s <= 0.0)
}

// ---------------------------------------------------------------------------
// Handles

/// Where the gizmo sits: its origin, its axes (world or the anchor's local
/// ones) and its axis length in world units for this view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HandleFrame {
    pub origin: V3,
    pub axes: [V3; 3],
    pub length: f32,
}

impl HandleFrame {
    /// The frame at `origin` with `axes`, [`AXIS_LENGTH_PT`] long on screen.
    pub fn new(eye: &Eye<'_>, origin: V3, axes: [V3; 3]) -> HandleFrame {
        let view = eye.view();
        let length = eye.points(AXIS_LENGTH_PT) * eye.world_per_pixel(&view, origin);
        HandleFrame { origin, axes, length }
    }

    fn at(&self, k: usize, t: f32) -> V3 {
        add(self.origin, mul(self.axes[k], t * self.length))
    }

    /// The other two axes of `k`, in order.
    fn across(k: usize) -> (usize, usize) {
        ((k + 1) % 3, (k + 2) % 3)
    }
}

/// A handle's pickable and drawn shape.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// The centre disc (screen points radius [`CENTER_RADIUS_PT`]).
    Disc(V3),
    Segment(V3, V3),
    Quad([V3; 4]),
    Loop(Vec<V3>),
}

fn shapes(frame: &HandleFrame, handle: Handle) -> Vec<Shape> {
    match handle {
        Handle::Center => vec![Shape::Disc(frame.origin)],
        Handle::Axis(k) => vec![Shape::Segment(frame.at(k, AXIS_START), frame.at(k, 1.0))],
        Handle::Plane(k) => {
            let (a, b) = HandleFrame::across(k);
            let corner = |s: f32, t: f32| add(add(frame.origin, mul(frame.axes[a], s * frame.length)), mul(frame.axes[b], t * frame.length));
            vec![Shape::Quad([
                corner(PLANE_NEAR, PLANE_NEAR),
                corner(PLANE_FAR, PLANE_NEAR),
                corner(PLANE_FAR, PLANE_FAR),
                corner(PLANE_NEAR, PLANE_FAR),
            ])]
        }
        Handle::Ring(k) => {
            let (a, b) = HandleFrame::across(k);
            let r = RING_RADIUS * frame.length;
            let points = (0..=RING_SEGMENTS)
                .map(|i| {
                    let t = i as f32 / RING_SEGMENTS as f32 * TAU;
                    add(frame.origin, add(mul(frame.axes[a], r * t.cos()), mul(frame.axes[b], r * t.sin())))
                })
                .collect();
            vec![Shape::Loop(points)]
        }
        Handle::Scale => {
            let mut out = vec![Shape::Disc(frame.origin)];
            out.extend((0..3).map(|k| Shape::Segment(frame.at(k, AXIS_START), frame.at(k, 1.0))));
            out
        }
    }
}

/// `shape`'s distance from pixel `p` on screen (zero inside a disc or a
/// square); `None` when it is behind the eye.
fn screen_distance(eye: &Eye<'_>, view: &View, shape: &Shape, p: [f32; 2]) -> Option<f32> {
    let project = |q: V3| project_to_screen(view, q);
    match shape {
        Shape::Disc(c) => Some((distance_2d(project(*c)?, p) - eye.points(CENTER_RADIUS_PT)).max(0.0)),
        Shape::Segment(a, b) => Some(segment_distance_2d(p, project(*a)?, project(*b)?)),
        Shape::Quad(q) => {
            let s = [project(q[0])?, project(q[1])?, project(q[2])?, project(q[3])?];
            if inside_quad(p, &s) {
                return Some(0.0);
            }
            (0..4).map(|i| segment_distance_2d(p, s[i], s[(i + 1) % 4])).reduce(f32::min)
        }
        Shape::Loop(points) => {
            let s: Vec<Option<[f32; 2]>> = points.iter().map(|&q| project(q)).collect();
            s.windows(2).filter_map(|w| Some(segment_distance_2d(p, w[0]?, w[1]?))).reduce(f32::min)
        }
    }
}

/// The handles `mode` offers under `options` (none in Look, Place, Paint
/// and Ruler). Select shows Move's.
pub fn handles(mode: ToolMode, options: &GizmoOptions, game: Option<GameId>) -> Vec<Handle> {
    let mut out = Vec::new();
    let translation = options.show_translation && !options.gravity_active(game);
    match mode {
        ToolMode::Select | ToolMode::Move => {
            if options.show_center {
                out.push(Handle::Center);
            }
            if translation {
                out.extend([Handle::Plane(0), Handle::Plane(1), Handle::Plane(2)]);
                out.extend([Handle::Axis(0), Handle::Axis(1), Handle::Axis(2)]);
            }
        }
        ToolMode::Rotate => {
            if options.show_center {
                out.push(Handle::Center);
            }
            if options.show_rotation {
                out.extend([Handle::Ring(0), Handle::Ring(1), Handle::Ring(2)]);
            }
        }
        ToolMode::Scale if has_scale(game) => out.push(Handle::Scale),
        _ => {}
    }
    out
}

/// The handle nearest pixel `p` among `handles`, if one lies within
/// [`HIT_RADIUS_PT`]; on a tie the earlier in `handles` wins (the centre
/// first). `None`: the click is the object's, not the gizmo's.
pub fn pick_handle(eye: &Eye<'_>, frame: &HandleFrame, handles: &[Handle], p: [f32; 2]) -> Option<Handle> {
    let view = eye.view();
    let mut best: Option<(f32, Handle)> = None;
    for &handle in handles {
        for shape in shapes(frame, handle) {
            if let Some(d) = screen_distance(eye, &view, &shape, p)
                && best.is_none_or(|(b, _)| d < b)
            {
                best = Some((d, handle));
            }
        }
    }
    best.filter(|&(d, _)| d <= eye.points(HIT_RADIUS_PT)).map(|(_, handle)| handle)
}

// ---------------------------------------------------------------------------
// Drags

/// A drag in flight, kept in [`GizmoState`].
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    /// The level it began on: a reload cancels it.
    pub level: u64,
    pub handle: Handle,
    /// An X / Y / Z lock overriding the handle's own constraint.
    pub lock: Option<Constraint>,
    /// Where the press was and where the pointer is (view pixels).
    pub origin_px: [f32; 2],
    pub pointer_px: [f32; 2],
    /// The gizmo's origin at the press.
    pub origin: V3,
    /// World axes, and the anchor's local axes.
    pub world_axes: [V3; 3],
    pub local_axes: [V3; 3],
    /// The subjects and their transforms at the press, the anchor first.
    pub start: Vec<(SubjectRef, SubjectTransform)>,
    /// A free move: the collision point under the press (`None`: it missed,
    /// and the move follows the view plane).
    pub free_start: Option<V3>,
    /// The last edits shown.
    pub last: Vec<TransformEdit>,
}

impl Drag {
    pub fn constraint(&self) -> Constraint {
        self.lock.unwrap_or(self.handle.constraint())
    }

    fn axes(&self, local: bool) -> [V3; 3] {
        if local { self.local_axes } else { self.world_axes }
    }

    /// Toggle the lock a press of axis key `k` asks for (`plane`: Shift
    /// held): a translate drag locks to the axis or the plane across it, a
    /// rotate drag picks the ring; the same lock again lets go. Scale takes
    /// none. Whether it changed.
    pub fn press_axis_key(&mut self, k: usize, plane: bool) -> bool {
        let next = if self.handle.translates() {
            if plane { Constraint::Plane(k) } else { Constraint::Axis(k) }
        } else if matches!(self.handle, Handle::Ring(_)) {
            Constraint::Ring(k)
        } else {
            return false;
        };
        self.lock = if self.lock == Some(next) { None } else { Some(next) };
        true
    }
}

/// The closest point's parameter along the line `p + s·u` to the ray
/// `q + t·v`; `None` when they are parallel.
pub fn line_parameter(p: V3, u: V3, q: V3, v: V3) -> Option<f32> {
    let w0 = sub(p, q);
    let (a, b, c) = (dot(u, u), dot(u, v), dot(v, v));
    let (d, e) = (dot(u, w0), dot(v, w0));
    let denom = a * c - b * b;
    (denom.abs() > PARALLEL).then(|| (b * e - c * d) / denom)
}

/// Where the ray `o + t·d` crosses the plane through `p` across `n`, in
/// front of it; `None` when parallel or behind.
pub fn ray_plane(o: V3, d: V3, p: V3, n: V3) -> Option<V3> {
    let denom = dot(d, n);
    if denom.abs() < PARALLEL {
        return None;
    }
    let t = dot(sub(p, o), n) / denom;
    (t > 0.0).then(|| add(o, mul(d, t)))
}

fn quantize(value: f32, step: f32) -> f32 {
    if step > 0.0 { (value / step).round() * step } else { value }
}

/// `angle` snapped to a quarter turn when within [`DECAL_SNAP_WINDOW`] of
/// one, unless `alt` (Halo 3's decal rotation, plan §1.4).
pub fn decal_snap(angle: f32, alt: bool) -> f32 {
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
pub struct DragInputs<'a, 'snap> {
    pub eye: Eye<'a>,
    pub family: GameFamily,
    pub options: &'a GizmoOptions,
    /// Local axes (the option, or Tab held).
    pub local: bool,
    /// Alt held: Halo 3's decal snap is off.
    pub alt: bool,
    pub collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
    pub snap: &'snap dyn Fn() -> &'snap SnapTargets,
}

/// The edits a drag gives with the pointer at `now` (view pixels). `None`:
/// this pointer gives no answer (a ray parallel to the constraint, a free
/// move off the collision or onto too steep a slope), so the last edits
/// stay.
pub fn drag_edits(drag: &Drag, now: [f32; 2], inputs: &DragInputs<'_, '_>) -> Option<Vec<TransformEdit>> {
    let eye = &inputs.eye;
    let axes = drag.axes(inputs.local);
    let (o0, d0) = eye.ray(drag.origin_px);
    let (o1, d1) = eye.ray(now);
    let options = inputs.options;
    let after: Vec<SubjectTransform> = match drag.constraint() {
        Constraint::Free => {
            let delta = match drag.free_start {
                Some(c0) => {
                    let hit = (inputs.collision)(o1, mul(d1, FREE_REACH), Faces::Front)?;
                    if slope_degrees(hit.normal) > options.max_slope_degrees {
                        return None;
                    }
                    sub(hit.point, c0)
                }
                None => {
                    let n = eye.view().forward;
                    sub(ray_plane(o1, d1, drag.origin, n)?, ray_plane(o0, d0, drag.origin, n)?)
                }
            };
            translate_all(drag, snap_delta(drag, delta, None, inputs))
        }
        Constraint::Axis(k) => {
            let u = axes[k];
            let t = line_parameter(drag.origin, u, o1, d1)? - line_parameter(drag.origin, u, o0, d0)?;
            let t = if options.grid_snap { quantize(t, options.grid_step) } else { t };
            translate_all(drag, snap_delta(drag, mul(u, t), Some(u), inputs))
        }
        Constraint::Plane(k) => {
            let n = axes[k];
            let delta = sub(ray_plane(o1, d1, drag.origin, n)?, ray_plane(o0, d0, drag.origin, n)?);
            let (a, b) = HandleFrame::across(k);
            let delta = if options.grid_snap {
                add(mul(axes[a], quantize(dot(delta, axes[a]), options.grid_step)), mul(axes[b], quantize(dot(delta, axes[b]), options.grid_step)))
            } else {
                // Exactly in the plane: nothing along its normal.
                add(mul(axes[a], dot(delta, axes[a])), mul(axes[b], dot(delta, axes[b])))
            };
            translate_all(drag, snap_delta(drag, delta, None, inputs))
        }
        Constraint::Ring(k) => {
            let axis = axes[k];
            let angle = match (ray_plane(o0, d0, drag.origin, axis), ray_plane(o1, d1, drag.origin, axis)) {
                (Some(h0), Some(h1)) if dot(d1, axis).abs() > 0.15 => {
                    let (v0, v1) = (sub(h0, drag.origin), sub(h1, drag.origin));
                    dot(axis, cross(v0, v1)).atan2(dot(v0, v1))
                }
                // The ring is edge on: sideways pointer motion turns it.
                _ => (now[0] - drag.origin_px[0]) / eye.points(AXIS_LENGTH_PT) * std::f32::consts::PI,
            };
            let angle = if options.angle_snap { quantize(angle, options.angular_nudge()) } else { angle };
            let decals = matches!(inputs.family, GameFamily::Halo3)
                && drag.start.iter().all(|(s, _)| s.block_id() == Some(SubjectBlockId::Decal));
            let angle = if decals { decal_snap(angle, inputs.alt) } else { angle };
            drag.start
                .iter()
                .map(|(_, t)| {
                    let pivot = if options.rotate_locally { t.position } else { drag.origin };
                    SubjectTransform {
                        position: add(pivot, rotate_about(sub(t.position, pivot), axis, angle)),
                        rotation: t.rotation.map(|r| turned(inputs.family, r, axis, angle)),
                        scale: t.scale,
                    }
                })
                .collect()
        }
        Constraint::Scale => {
            let view = eye.view();
            let centre = project_to_screen(&view, drag.origin)?;
            let (r0, r1) = (distance_2d(drag.origin_px, centre), distance_2d(now, centre));
            let factor = if r0 > 4.0 { r1 / r0 } else { ((now[0] - drag.origin_px[0]) / eye.points(AXIS_LENGTH_PT)).exp() };
            let factor = factor.clamp(0.01, 100.0);
            drag.start
                .iter()
                .map(|(_, t)| scaled(t, factor))
                .collect()
        }
    };
    Some(drag.start.iter().zip(after).map(|(&(subject, before), after)| TransformEdit { subject, before, after }).collect())
}

/// `t` scaled by `factor` from the scale the engine draws: a stored 0 or
/// less is 1 (`Placement::scale_or_one`; H2 M `0x8E6D80`, H3 G
/// `0x18037867C`), so an object stored at 0 grows from 1, not from 0.
pub fn scaled(t: &SubjectTransform, factor: f32) -> SubjectTransform {
    SubjectTransform { scale: t.scale.map(|s| (if s > 0.0 { s } else { 1.0 }) * factor), ..*t }
}

fn translate_all(drag: &Drag, delta: V3) -> Vec<SubjectTransform> {
    drag.start.iter().map(|(_, t)| SubjectTransform { position: add(t.position, delta), ..*t }).collect()
}

/// `delta` snapped so the anchor lands on a marker within
/// [`SNAP_RADIUS_PT`] on screen, when the options ask (`axis`: only along
/// it). The dragged subjects' own markers are skipped.
fn snap_delta(drag: &Drag, delta: V3, axis: Option<V3>, inputs: &DragInputs<'_, '_>) -> V3 {
    let options = inputs.options;
    if !options.snap_to_markers && !options.snap_to_object_markers {
        return delta;
    }
    let Some(&(_, anchor)) = drag.start.first() else { return delta };
    let view = inputs.eye.view();
    let Some(at) = project_to_screen(&view, add(anchor.position, delta)) else { return delta };
    let dragged = |s: &SubjectRef| drag.start.iter().any(|(d, _)| d == s);
    let snap = (inputs.snap)();
    let markers = snap.markers.iter().filter(|_| options.snap_to_markers);
    let objects = snap.object_markers.iter().filter(|_| options.snap_to_object_markers);
    let best = markers
        .chain(objects)
        .filter(|(s, _)| !dragged(s))
        .filter_map(|&(_, p)| Some((distance_2d(project_to_screen(&view, p)?, at), p)))
        .filter(|&(d, _)| d <= inputs.eye.points(SNAP_RADIUS_PT))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((_, target)) => {
            let full = sub(target, anchor.position);
            match axis {
                Some(u) => mul(u, dot(full, u)),
                None => full,
            }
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

/// Reset object Z (H2+, P3-B's dialog and End): put `t` on the surface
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

/// Turn `t` so its up is the collision surface's normal below it, its
/// forward kept as near as it can be (Snap to normal, N, button 1037).
pub fn snap_to_normal(family: GameFamily, t: &SubjectTransform, collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>) -> Result<SubjectTransform, String> {
    let rotation = t.rotation.ok_or_else(|| "it has no orientation".to_owned())?;
    let (_, hit) = drop_to_ground(t, collision)?;
    let up = unit_by_reciprocal_above(hit.normal, 1e-8).ok_or_else(|| "the surface below has no normal".to_owned())?;
    let [forward, left, _] = basis_of(family, rotation);
    let forward = unit_by_reciprocal_above(sub(forward, mul(up, dot(forward, up))), 1e-8)
        .or_else(|| unit_by_reciprocal_above(cross(left, up), 1e-8))
        .ok_or_else(|| "its forward is along the normal".to_owned())?;
    let left = cross(up, forward);
    Ok(SubjectTransform { rotation: Some(angles_of(family, [forward, left, up])), ..*t })
}

/// A nudge (plan §2.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nudge {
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
pub fn nudge_for(key: egui::Key, modifiers: egui::Modifiers, options: &GizmoOptions, axes: [V3; 3]) -> Option<Nudge> {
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

/// `nudge` applied to `start` (the anchor first). A sideways move with
/// gravity on drops each to the ground (a vertical one does not: Sapien
/// suspends gravity for it), refused when the ground there is steeper than
/// the slope limit or missing.
pub fn apply_nudge(
    nudge: Nudge,
    start: &[(SubjectRef, SubjectTransform)],
    origin: V3,
    family: GameFamily,
    options: &GizmoOptions,
    gravity: bool,
    collision: &dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
) -> Result<Vec<TransformEdit>, String> {
    let mut out = Vec::with_capacity(start.len());
    for &(subject, before) in start {
        let after = match nudge {
            Nudge::Move(delta) => {
                let moved = SubjectTransform { position: add(before.position, delta), ..before };
                let sideways = delta[2].abs() < 1e-9;
                if gravity && sideways {
                    // The ground can rise by at most the slope limit over one
                    // nudge: start the cast that far up.
                    let rise = length(delta) * options.max_slope_degrees.min(89.0).to_radians().tan();
                    let (dropped, hit) = drop_from(&moved, DROP_LIFT + rise.min(1.0), DROP_REACH, collision)?;
                    let slope = slope_degrees(hit.normal);
                    if slope > options.max_slope_degrees {
                        return Err(format!("the ground there slopes {slope:.0}°, past the {:.0}° limit", options.max_slope_degrees));
                    }
                    dropped
                } else {
                    moved
                }
            }
            Nudge::Turn(_, _) if before.rotation.is_none() && start.len() == 1 => {
                return Err("it has no orientation".to_owned());
            }
            Nudge::Turn(k, angle) => {
                let axes = nudge_axes(start, family, options.local_axes);
                let axis = axes[k];
                let pivot = if options.rotate_locally || start.len() == 1 { before.position } else { origin };
                SubjectTransform {
                    position: add(pivot, rotate_about(sub(before.position, pivot), axis, angle)),
                    rotation: before.rotation.map(|r| turned(family, r, axis, angle)),
                    scale: before.scale,
                }
            }
        };
        out.push(TransformEdit { subject, before, after });
    }
    Ok(out)
}

fn nudge_axes(start: &[(SubjectRef, SubjectTransform)], family: GameFamily, local: bool) -> [V3; 3] {
    match start.first().and_then(|(_, t)| t.rotation) {
        Some(rotation) if local => basis_of(family, rotation),
        _ => WORLD_AXES,
    }
}

/// A small random number source for Random yaw / pitch / roll
/// (xorshift64*; the census does not say how Sapien draws them).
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
/// options' Creation options ask for, uniform over a whole turn **[U: the
/// census does not give Sapien's ranges]**; zero otherwise.
pub fn creation_rotation(options: &GizmoOptions, seed: &mut u64) -> RealEulerAngles3d {
    let mut angle = |on: bool| if on { next_random(seed) * TAU } else { 0.0 };
    RealEulerAngles3d { yaw: angle(options.random_yaw), pitch: angle(options.random_pitch), roll: angle(options.random_roll) }
}

/// Space's meaning in `game`'s `mode`, if the tool claims it: Halo CE's
/// Place mode creates at the cursor (`haloce.md` §5).
pub fn space_claim(game: Option<GameId>, mode: ToolMode) -> Option<SpaceClaim> {
    (game == Some(GameId::HaloCe) && mode == ToolMode::Place).then_some(SpaceClaim::CePlace)
}

// ---------------------------------------------------------------------------
// Sources the panel hands in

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

/// A placement's P3-C pose (the document's value as the live sync holds
/// it) as the gizmo edits it: Halo CE's placements hold no scale.
pub fn pose_transform(family: GameFamily, pose: PlacementPose) -> SubjectTransform {
    SubjectTransform { position: pose.position, rotation: Some(pose.rotation), scale: (family != GameFamily::Halo1).then_some(pose.scale) }
}

/// The P3-C drag override for a previewed transform; `None` for a subject
/// with no orientation (a marker: overrides move placements only).
pub fn pose(t: &SubjectTransform) -> Option<PlacementPose> {
    Some(PlacementPose { position: t.position, rotation: t.rotation?, scale: t.scale.unwrap_or(1.0) })
}

/// A subject's transform as the loaded level read it: a placement's
/// position, rotation and scale (none in Halo CE), a marker's origin. The
/// load's copy: the panel asks P3-C's `LiveSync::pose_of` first (the
/// document's value after edits, see notes-p3-d.md) and uses this for the
/// markers.
pub fn level_transform(loaded: &LoadedLevel, index: &PlacementIndex, markers: &[AnalyticSubject], subject: &SubjectRef) -> Option<SubjectTransform> {
    if let Some(i) = index.placement_of(subject) {
        let p = loaded.level.scenario.placements.get(i as usize)?;
        let scale = (loaded.level.scenario.family != GameFamily::Halo1).then_some(p.scale);
        return Some(SubjectTransform { position: [p.position.x, p.position.y, p.position.z], rotation: Some(p.rotation), scale });
    }
    markers.iter().find(|m| m.subject == *subject).map(|m| SubjectTransform { position: m.origin, rotation: None, scale: None })
}

/// The overlays' markers and Halo 3 / ODST's placed model markers in their
/// default pose, using the drawn objects' current transforms and region masks.
pub(super) fn snap_targets(
    loaded: &LoadedLevel,
    scene: &blam_render::render::render_scene::Scene,
    patch: Option<&LivePatch>,
    markers: &[AnalyticSubject],
) -> SnapTargets {
    let mut out = SnapTargets { markers: markers.iter().map(|m| (m.subject, m.origin)).collect(), object_markers: Vec::new() };
    let placements = &loaded.level.scenario.placements;
    let Some(part) = &loaded.scene.halo3 else { return out };
    let Some(rig) = &part.rig else { return out };
    let objects = &rig.objects;
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(base) = placements.get(object.placement as usize) else { continue };
        let placement = if let Some(patch) = patch {
            let Some(placement) = patch.placements.get(object.placement as usize) else { continue };
            // Retired objects can still have an old slot. A replacement
            // definition's marker table isn't in the loaded rig.
            if patch.deleted.contains(&object.placement) || base.definition != placement.definition {
                continue;
            }
            placement
        } else {
            base
        };
        let Some(model) = object.model.and_then(|m| objects.models.get(m as usize)) else { continue };
        let Some(slot) = objects.instance(index) else { continue };
        let Some(drawn) = scene.objects.get((part.placed.first_object + slot) as usize) else { continue };
        let subject = SubjectRef::of_placement(placement);
        append_object_snap_markers(&mut out.object_markers, subject, &model.markers, &drawn.transform, &drawn.regions.permutations);
    }
    out
}

fn append_object_snap_markers(
    targets: &mut Vec<(SubjectRef, V3)>,
    subject: SubjectRef,
    markers: &[blam_sim::objects::object_definitions::ModelMarker],
    transform: &[f32; 12],
    permutations: &[Option<u16>],
) {
    use blam_tags::math::matrix_math::compose;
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

/// The gizmo's per-tab state.
#[derive(Clone, Debug, Default)]
pub struct GizmoState {
    pub drag: Option<Drag>,
    /// The frame from which a committed drag's preview is dropped.
    pub settle: Option<u64>,
    /// The handle under the pointer, for its highlight.
    pub hover: Option<Handle>,
    seed: u64,
}

/// Whether a gizmo drag is in flight in the tab (the view then keeps the
/// keyboard, for the X / Y / Z locks and Tab).
pub fn dragging(ctx: &egui::Context, tab_key: &str) -> bool {
    with_tab_state::<GizmoState, _>(ctx, tab_key, |state| state.drag.is_some())
}

/// What the gizmo works with this frame (the panel builds it).
pub struct GizmoCx<'a> {
    pub ctx: &'a egui::Context,
    pub tab_key: &'a str,
    pub game: Option<GameId>,
    pub family: GameFamily,
    /// The loaded level's id.
    pub level: u64,
    pub camera: &'a FlyingCamera,
    /// The view's pixels and its rect (points).
    pub size: [u32; 2],
    pub rect: egui::Rect,
    pub selection: &'a Selection,
    /// P1-C's Lock selection: a drag starts only on the selection, and a
    /// click never changes it.
    pub lock_selection: bool,
    /// A subject's transform now (the document's, unsaved edits and all).
    pub transform_of: &'a dyn Fn(&SubjectRef) -> Option<SubjectTransform>,
    /// The level's collision ([`level_collision`]).
    pub collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>,
    /// What a pointer ray hits in the drawn view: the subject, if any, and
    /// the point.
    pub pick: &'a mut dyn FnMut(V3, V3) -> Option<(Option<SubjectRef>, V3)>,
    /// Built only if a translation actually asks for marker snapping.
    pub snap: &'a dyn Fn() -> &'a SnapTargets,
    /// The view holds the keyboard (the pointer is over it or a drag of its
    /// own is in flight, and no text field is focused).
    pub keyboard: bool,
}

impl GizmoCx<'_> {
    fn eye(&self) -> Eye<'_> {
        Eye { camera: self.camera, size: self.size, pixels_per_point: self.ctx.pixels_per_point() }
    }

    fn to_px(&self, pos: egui::Pos2) -> [f32; 2] {
        let ppp = self.ctx.pixels_per_point();
        [(pos.x - self.rect.min.x) * ppp, (pos.y - self.rect.min.y) * ppp]
    }

    fn log(&self, text: impl Into<String>) {
        sidebar::log::push(self.ctx, self.tab_key, LogLevel::Info, text);
    }

    fn warn(&self, text: impl Into<String>) {
        sidebar::log::push(self.ctx, self.tab_key, LogLevel::Warning, text);
    }

    /// The selection's subjects and transforms, the anchor first.
    fn subjects_now(&self, subjects: &[SubjectRef]) -> Vec<(SubjectRef, SubjectTransform)> {
        subjects.iter().filter_map(|s| Some((*s, (self.transform_of)(s)?))).collect()
    }

    fn ordered_selection(&self) -> Vec<SubjectRef> {
        let mut subjects: Vec<SubjectRef> = self.selection.iter().copied().collect();
        if let Some(anchor) = self.selection.anchor()
            && let Some(i) = subjects.iter().position(|s| *s == anchor)
        {
            subjects.swap(0, i);
        }
        subjects
    }

    fn state<R>(&self, f: impl FnOnce(&mut GizmoState) -> R) -> R {
        with_tab_state::<GizmoState, R>(self.ctx, self.tab_key, f)
    }

    fn local_held(&self, options: &GizmoOptions) -> bool {
        options.local_axes || (self.keyboard && self.ctx.input(|input| input.key_down(egui::Key::Tab)))
    }
}

/// The gizmo's frame for `start` (the anchor first): one subject's origin,
/// else their centre.
fn frame_origin(start: &[(SubjectRef, SubjectTransform)]) -> Option<V3> {
    match start {
        [] => None,
        [(_, t)] => Some(t.position),
        many => Some(mul(many.iter().fold([0.0; 3], |acc, (_, t)| add(acc, t.position)), 1.0 / many.len() as f32)),
    }
}

fn local_axes_of(family: GameFamily, start: &[(SubjectRef, SubjectTransform)]) -> [V3; 3] {
    nudge_axes(start, family, true)
}

/// Begin a drag of `handle` at `origin_px` on `subjects` (the anchor
/// first). Refused with the reason under Lock position, with nothing that
/// has a place, and for Scale where nothing has a scale.
fn begin_drag(cx: &GizmoCx<'_>, options: &GizmoOptions, handle: Handle, origin_px: [f32; 2], subjects: &[SubjectRef]) -> Result<Drag, String> {
    if options.lock_position {
        return Err("Lock position is on: nothing moves (Tool options).".to_owned());
    }
    let start = cx.subjects_now(subjects);
    let origin = frame_origin(&start).ok_or_else(|| "The selection has no position to move.".to_owned())?;
    if handle == Handle::Scale && start.iter().all(|(_, t)| t.scale.is_none()) {
        return Err("Nothing selected has a scale.".to_owned());
    }
    let free_start = (handle == Handle::Center)
        .then(|| {
            let (o, d) = cx.eye().ray(origin_px);
            (cx.collision)(o, mul(d, FREE_REACH), Faces::Front).map(|hit| hit.point)
        })
        .flatten();
    Ok(Drag {
        level: cx.level,
        handle,
        lock: None,
        origin_px,
        pointer_px: origin_px,
        origin,
        world_axes: WORLD_AXES,
        local_axes: local_axes_of(cx.family, &start),
        start,
        free_start,
        last: Vec::new(),
    })
}

/// The handle under `px` for the current selection in `mode`.
fn handle_under(cx: &GizmoCx<'_>, options: &GizmoOptions, mode: ToolMode, px: [f32; 2]) -> Option<Handle> {
    let frame = selection_frame(cx, options)?;
    pick_handle(&cx.eye(), &frame, &handles(mode, options, cx.game), px)
}

fn selection_frame(cx: &GizmoCx<'_>, options: &GizmoOptions) -> Option<HandleFrame> {
    let start = cx.subjects_now(&cx.ordered_selection());
    let origin = frame_origin(&start)?;
    let axes = if cx.local_held(options) { local_axes_of(cx.family, &start) } else { WORLD_AXES };
    Some(HandleFrame::new(&cx.eye(), origin, axes))
}

fn inputs<'b, 'snap>(cx: &'b GizmoCx<'snap>, options: &'b GizmoOptions) -> DragInputs<'b, 'snap> {
    DragInputs {
        eye: cx.eye(),
        family: cx.family,
        options,
        local: cx.local_held(options),
        alt: cx.ctx.input(|input| input.modifiers.alt),
        collision: cx.collision,
        snap: cx.snap,
    }
}

/// Run `intent` through the gizmo: `None` when the gizmo took it, else the
/// intent the panel handles itself (perhaps rewritten: a click off every
/// handle in Move / Rotate / Scale selects, as Select mode's does).
pub fn route(cx: &mut GizmoCx<'_>, intent: Intent, out: &mut Vec<GizmoOutput>) -> Option<Intent> {
    let mode = toolbar::tool_mode(cx.ctx, cx.tab_key);
    let options = options(cx.ctx, cx.tab_key, cx.game);
    let dragging = cx.state(|state| state.drag.clone());
    // A drag from another level (a reload) is gone.
    if let Some(drag) = &dragging
        && drag.level != cx.level
    {
        cx.state(|state| state.drag = None);
        out.push(GizmoOutput::Cancel);
        return Some(intent);
    }
    match intent {
        Intent::ToolDrag { pos, finished, origin, modifiers, .. } => {
            let now = cx.to_px(pos);
            let mut drag = match dragging {
                Some(drag) => drag,
                None => {
                    if !matches!(mode, ToolMode::Move | ToolMode::Rotate | ToolMode::Scale) {
                        return Some(intent);
                    }
                    let origin_px = cx.to_px(origin);
                    settle_now(cx, out);
                    match start_tool_drag(cx, &options, mode, origin_px, modifiers) {
                        Some(Ok(drag)) => drag,
                        Some(Err(why)) => {
                            cx.log(why);
                            return None;
                        }
                        None => return None,
                    }
                }
            };
            drag.pointer_px = now;
            if let Some(edits) = drag_edits(&drag, now, &inputs(cx, &options)) {
                drag.last = edits;
            }
            if finished {
                cx.state(|state| state.drag = None);
                finish(cx, &drag, out);
            } else {
                out.push(GizmoOutput::Preview(drag.last.clone()));
                cx.state(|state| state.drag = Some(drag));
            }
            None
        }
        Intent::ToolCancelled { .. } if dragging.is_some() => {
            cx.state(|state| state.drag = None);
            out.push(GizmoOutput::Cancel);
            None
        }
        // Select mode: a band that starts on a Move handle moves instead.
        Intent::BoxSelect { finished: false, .. } if dragging.is_none() && mode == ToolMode::Select => {
            let press = with_viewport_state(cx.ctx, cx.tab_key, |state| state.gestures.press);
            let Some(press) = press.filter(|press| press.kind == PressKind::Select) else { return Some(intent) };
            let origin_px = cx.to_px(press.origin);
            let Some(handle) = handle_under(cx, &options, ToolMode::Select, origin_px) else { return Some(intent) };
            settle_now(cx, out);
            match begin_drag(cx, &options, handle, origin_px, &cx.ordered_selection()) {
                Ok(mut drag) => {
                    // The press is the gizmo's from here: no band, and its
                    // release comes back as a tool drag.
                    with_viewport_state(cx.ctx, cx.tab_key, |state| {
                        if let Some(press) = state.gestures.press.as_mut() {
                            press.kind = PressKind::Tool;
                        }
                    });
                    let now = cx.ctx.input(|input| input.pointer.latest_pos()).map_or(origin_px, |pos| cx.to_px(pos));
                    drag.pointer_px = now;
                    if let Some(edits) = drag_edits(&drag, now, &inputs(cx, &options)) {
                        drag.last = edits;
                    }
                    out.push(GizmoOutput::Preview(drag.last.clone()));
                    cx.state(|state| state.drag = Some(drag));
                }
                Err(why) => cx.log(why),
            }
            None
        }
        // Place mode's click, and the right-click create preference (CE, H3+
        // Sapien's create on right-click).
        Intent::ToolClick { mode: ToolMode::Place, pos, .. } | Intent::CreateAt { pos, .. } => {
            let px = cx.to_px(pos);
            place_at(cx, &options, px);
            None
        }
        Intent::ToolClick { mode: ToolMode::Move | ToolMode::Rotate | ToolMode::Scale, pos, ndc, modifiers } => {
            let px = cx.to_px(pos);
            // A click on a handle is the gizmo's (it does nothing); off every
            // handle it selects what is under it.
            if handle_under(cx, &options, mode, px).is_some() {
                return None;
            }
            Some(Intent::Select { pos, ndc, op: click_modifier(modifiers) })
        }
        other => Some(other),
    }
}

/// A new drag drops the last commit's preview now rather than later.
fn settle_now(cx: &GizmoCx<'_>, out: &mut Vec<GizmoOutput>) {
    if cx.state(|state| state.settle.take()).is_some() {
        out.push(GizmoOutput::Cancel);
    }
}

/// A Move / Rotate / Scale drag's start at `origin_px`: on a handle, that
/// handle; in Move off every handle but on an object, the object is
/// selected (unless Lock selection keeps it out) and moves freely along the
/// collision, as Sapien's left press on an object does. `None`: nothing to
/// drag.
fn start_tool_drag(cx: &mut GizmoCx<'_>, options: &GizmoOptions, mode: ToolMode, origin_px: [f32; 2], modifiers: egui::Modifiers) -> Option<Result<Drag, String>> {
    if let Some(handle) = handle_under(cx, options, mode, origin_px) {
        return Some(begin_drag(cx, options, handle, origin_px, &cx.ordered_selection()));
    }
    if mode != ToolMode::Move {
        return None;
    }
    let (o, d) = cx.eye().ray(origin_px);
    let hit = (cx.pick)(o, d)?.0?;
    let subjects = if cx.selection.contains(&hit) {
        cx.ordered_selection()
    } else if cx.lock_selection {
        return Some(Err("Lock selection is on: only the selection can be dragged.".to_owned()));
    } else {
        let next = match click_modifier(modifiers) {
            crate::app::model_preview::next::editor::selection::ClickModifier::Add => {
                let mut next = cx.selection.clone();
                next.add(hit);
                next
            }
            _ => Selection::single(hit),
        };
        let mut subjects: Vec<SubjectRef> = next.iter().copied().collect();
        if let Some(i) = subjects.iter().position(|s| *s == hit) {
            subjects.swap(0, i);
        }
        with_tab_state::<EditorTabState, _>(cx.ctx, cx.tab_key, |editor| editor.select(next));
        subjects
    };
    Some(begin_drag(cx, options, Handle::Center, origin_px, &subjects))
}

/// The session's edits for `edits`: each part that changed (a position, a
/// placement's euler rotation, a scale); unchanged subjects are left out.
pub fn session_edits(edits: &[TransformEdit]) -> Vec<blam_sim::scenario::scenario_edit::TransformEdit> {
    edits
        .iter()
        .filter(|e| e.before != e.after)
        .map(|e| blam_sim::scenario::scenario_edit::TransformEdit {
            subject: e.subject,
            position: (e.after.position != e.before.position).then(|| point(e.after.position)),
            orientation: e.after.rotation.filter(|_| e.after.rotation != e.before.rotation).map(SubjectOrientation::Euler),
            scale: e.after.scale.filter(|_| e.after.scale != e.before.scale),
        })
        .collect()
}

/// Write `edits` as one undo step labelled `label` (P3-B's session; it
/// logs and drops a refused one). Whether anything was asked for.
fn commit(cx: &GizmoCx<'_>, label: &'static str, edits: &[TransformEdit]) -> bool {
    let session = session_edits(edits);
    if session.is_empty() {
        return false;
    }
    edit::request(cx.ctx, cx.tab_key, EditAction::SetTransforms { label, edits: session });
    true
}

/// A finished drag's commit; its preview stays until the commit settles
/// ([`SETTLE_FRAMES`]), or goes now when nothing moved.
pub fn finish(cx: &GizmoCx<'_>, drag: &Drag, out: &mut Vec<GizmoOutput>) {
    let label = match drag.constraint() {
        Constraint::Ring(_) => "Rotate objects",
        Constraint::Scale => "Scale objects",
        _ => "Move objects",
    };
    if commit(cx, label, &drag.last) {
        let at = cx.ctx.cumulative_frame_nr() + SETTLE_FRAMES;
        cx.state(|state| state.settle = Some(at));
        cx.ctx.request_repaint();
    } else {
        out.push(GizmoOutput::Cancel);
    }
}

/// Place mode's click (and CE's Space): create P3-E's current palette entry
/// at the collision under the pointer, else at the drawn surface under it,
/// turned by the Random yaw / pitch / roll options.
fn place_at(cx: &mut GizmoCx<'_>, options: &GizmoOptions, px: [f32; 2]) {
    let Some((kind, entry)) = palettes::current_entry(cx.ctx, cx.tab_key) else {
        cx.log("Place: pick the type to place in the Palettes card first.");
        sidebar::reveal(cx.ctx, cx.tab_key, palettes::PALETTES);
        return;
    };
    let Ok(palette_index) = u16::try_from(entry) else { return };
    let (o, d) = cx.eye().ray(px);
    let point_hit = (cx.collision)(o, mul(d, FREE_REACH), Faces::Front).map(|hit| hit.point).or_else(|| (cx.pick)(o, d).map(|(_, p)| p));
    let Some(at) = point_hit else {
        cx.log("Place: nothing under the pointer to place on.");
        return;
    };
    let rotation = cx.state(|state| creation_rotation(options, &mut state.seed));
    edit::request(cx.ctx, cx.tab_key, EditAction::Create { kind, palette_index, position: point(at), rotation, origin_bsp: None });
}

/// The gizmo's per-frame work after the intents: a drag in flight follows
/// its locks and Tab; else the arrows nudge, P3-B's tool requests (Drop to
/// ground / Reset object Z, Snap to normal) run, and a settled commit drops
/// its preview.
pub fn frame(cx: &mut GizmoCx<'_>, out: &mut Vec<GizmoOutput>) {
    let mode = toolbar::tool_mode(cx.ctx, cx.tab_key);
    let options = options(cx.ctx, cx.tab_key, cx.game);
    let events: Vec<egui::Event> = if cx.keyboard { cx.ctx.input(|input| input.events.clone()) } else { Vec::new() };
    let keys: Vec<(egui::Key, bool, egui::Modifiers)> = events
        .iter()
        .filter_map(|event| match event {
            egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => Some((*key, *repeat, *modifiers)),
            _ => None,
        })
        .collect();

    // A drag in flight: X / Y / Z locks, Tab, Alt.
    if let Some(mut drag) = cx.state(|state| state.drag.clone()) {
        for &(key, repeat, modifiers) in &keys {
            let k = match key {
                egui::Key::X => 0,
                egui::Key::Y => 1,
                egui::Key::Z => 2,
                _ => continue,
            };
            if !repeat && !modifiers.command && !modifiers.alt {
                drag.press_axis_key(k, modifiers.shift);
            }
        }
        if let Some(edits) = drag_edits(&drag, drag.pointer_px, &inputs(cx, &options))
            && edits != drag.last
        {
            drag.last = edits;
            out.push(GizmoOutput::Preview(drag.last.clone()));
        }
        cx.state(|state| state.drag = Some(drag));
        return;
    }

    // A committed drag's preview goes once the sync has followed (or the
    // session refused). It stays while the commit waits in the queue (for
    // the resource tag it writes into to be read): dropped then, the object
    // jumped back until the edit landed. Once the queue runs it, the sync
    // follows it on the next frame; the preview goes the frame after.
    let frame_nr = cx.ctx.cumulative_frame_nr();
    match cx.state(|state| state.settle) {
        Some(at) if frame_nr >= at && edit::has_pending(cx.ctx, cx.tab_key) => {
            cx.state(|state| state.settle = Some(frame_nr + 2));
            cx.ctx.request_repaint();
        }
        Some(at) if frame_nr >= at => {
            cx.state(|state| state.settle = None);
            out.push(GizmoOutput::Settled);
        }
        Some(_) => cx.ctx.request_repaint(),
        None => {}
    }

    let editing = matches!(mode, ToolMode::Select | ToolMode::Move | ToolMode::Rotate | ToolMode::Scale);
    for &(key, repeat, modifiers) in &keys {
        if space_claim(cx.game, mode).is_some() && key == egui::Key::Space && !repeat {
            if let Some(pos) = cx.ctx.input(|input| input.pointer.latest_pos()).filter(|pos| cx.rect.contains(*pos)) {
                let px = cx.to_px(pos);
                place_at(cx, &options, px);
            }
            continue;
        }
        if editing && let Some(n) = nudge_for(key, modifiers, &options, nudge_frame_axes(cx, &options)) {
            run_nudge(cx, &options, n);
        }
    }
    if let Some(request) = edit::take_tool_request(cx.ctx, cx.tab_key) {
        run_tool_request(cx, &options, request);
    }

    // The highlight of the handle under the pointer.
    let hover = cx
        .ctx
        .input(|input| input.pointer.hover_pos())
        .filter(|pos| cx.rect.contains(*pos))
        .and_then(|pos| handle_under(cx, &options, mode, cx.to_px(pos)));
    cx.state(|state| state.hover = hover);
}

fn nudge_frame_axes(cx: &GizmoCx<'_>, options: &GizmoOptions) -> [V3; 3] {
    if cx.local_held(options) { local_axes_of(cx.family, &cx.subjects_now(&cx.ordered_selection())) } else { WORLD_AXES }
}

fn run_nudge(cx: &GizmoCx<'_>, options: &GizmoOptions, nudge: Nudge) {
    if cx.selection.is_empty() {
        return;
    }
    if options.lock_position {
        cx.log("Lock position is on: nothing moves (Tool options).");
        return;
    }
    let start = cx.subjects_now(&cx.ordered_selection());
    let Some(origin) = frame_origin(&start) else { return };
    let mut local = options.clone();
    local.local_axes = cx.local_held(options);
    match apply_nudge(nudge, &start, origin, cx.family, &local, options.gravity_active(cx.game), cx.collision) {
        Ok(edits) => {
            commit(cx, "Nudge", &edits);
        }
        Err(why) => cx.log(format!("Nudge refused: {why}.")),
    }
}

/// P3-B's Drop to ground / Reset object Z and Snap to normal, answered from
/// the level's collision. A subject over a void stays, and the Log says so.
fn run_tool_request(cx: &GizmoCx<'_>, options: &GizmoOptions, request: ToolRequest) {
    let start = cx.subjects_now(&cx.ordered_selection());
    let title = match request {
        ToolRequest::ResetZ(_) => "Reset object Z",
        ToolRequest::SnapToNormal => "Snap to normal",
    };
    if start.is_empty() {
        cx.log(format!("{title}: nothing is selected."));
        return;
    }
    if options.lock_position {
        cx.log("Lock position is on: nothing moves (Tool options).");
        return;
    }
    let mut edits = Vec::new();
    for &(subject, before) in &start {
        let result = match request {
            ToolRequest::ResetZ(params) => reset_z(&before, params, cx.collision),
            ToolRequest::SnapToNormal => snap_to_normal(cx.family, &before, cx.collision),
        };
        match result {
            Ok(after) => edits.push(TransformEdit { subject, before, after }),
            Err(why) => cx.warn(format!("{title}: {}: {why}; it stays where it is.", subject.label())),
        }
    }
    commit(cx, title, &edits);
}

// ---------------------------------------------------------------------------
// Drawing (P1-C's overlay stage)

/// The gizmo's lines for the overlay stage: the selection's handles in the
/// tab's mode, the dragged one in [`ACTIVE_COLOUR`] (alone under Don't
/// draw non-selected axes), the one under the pointer in
/// [`HOVER_HANDLE_COLOUR`]. Empty with nothing selected or in a mode with
/// no handles.
pub fn overlay_lines(cx: &GizmoCx<'_>) -> OverlayLines {
    let mut lines = OverlayLines::default();
    let mode = toolbar::tool_mode(cx.ctx, cx.tab_key);
    let options = options(cx.ctx, cx.tab_key, cx.game);
    let (drag, hover) = cx.state(|state| (state.drag.clone(), state.hover));
    let local = cx.local_held(&options);
    let frame = match &drag {
        Some(drag) => {
            // Follow the preview: the anchor's (or the centre's) new place.
            let moved: Vec<(SubjectRef, SubjectTransform)> = drag.last.iter().map(|e| (e.subject, e.after)).collect();
            let origin = frame_origin(&moved).unwrap_or(drag.origin);
            let axes = if local { local_axes_of(cx.family, &moved) } else { drag.world_axes };
            HandleFrame::new(&cx.eye(), origin, axes)
        }
        None => match selection_frame(cx, &options) {
            Some(frame) => frame,
            None => return lines,
        },
    };
    let shown = handles(mode, &options, cx.game);
    let eye = cx.eye();
    let view = eye.view();
    let px = eye.world_per_pixel(&view, frame.origin) * eye.pixels_per_point;
    for handle in shown {
        let active = drag.as_ref().is_some_and(|d| d.handle == handle || lock_handle(d) == Some(handle));
        if options.only_active_axis && drag.is_some() && !active {
            continue;
        }
        let colour = if active {
            ACTIVE_COLOUR
        } else if hover == Some(handle) && drag.is_none() {
            HOVER_HANDLE_COLOUR
        } else {
            base_colour(handle)
        };
        draw_handle(&mut lines, &view, cx.camera, &frame, handle, colour, px);
    }
    // A lock's line through the gizmo, so the constraint shows.
    if let Some(Constraint::Axis(k)) = drag.as_ref().and_then(|d| d.lock) {
        lines.line(add(frame.origin, mul(frame.axes[k], -4.0 * frame.length)), add(frame.origin, mul(frame.axes[k], 4.0 * frame.length)), ACTIVE_COLOUR);
    }
    lines
}

fn lock_handle(drag: &Drag) -> Option<Handle> {
    match drag.lock? {
        Constraint::Axis(k) => Some(Handle::Axis(k)),
        Constraint::Plane(k) => Some(Handle::Plane(k)),
        Constraint::Ring(k) => Some(Handle::Ring(k)),
        _ => None,
    }
}

fn base_colour(handle: Handle) -> [u8; 4] {
    match handle {
        Handle::Center => CENTER_COLOUR,
        Handle::Axis(k) | Handle::Plane(k) | Handle::Ring(k) => AXIS_COLOURS[k],
        Handle::Scale => SCALE_COLOUR,
    }
}

/// A line drawn three pixels wide: itself and two neighbours a pixel to
/// either side across the view.
fn bold_line(lines: &mut OverlayLines, view: &View, a: V3, b: V3, colour: [u8; 4], px: f32) {
    lines.line(a, b, colour);
    if let Some(across) = unit_by_reciprocal_above(cross(sub(b, a), view.forward), 1e-8) {
        for side in [-1.0, 1.0] {
            let offset = mul(across, side * px);
            lines.line(add(a, offset), add(b, offset), colour);
        }
    }
}

fn draw_handle(lines: &mut OverlayLines, view: &View, camera: &FlyingCamera, frame: &HandleFrame, handle: Handle, colour: [u8; 4], px: f32) {
    let right = camera.right();
    let up = camera.up();
    let square = |lines: &mut OverlayLines, c: V3, half: f32| {
        let corner = |s: f32, t: f32| add(c, add(mul(right, s * half), mul(up, t * half)));
        let q = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)];
        for i in 0..4 {
            bold_line(lines, view, q[i], q[(i + 1) % 4], colour, px);
        }
    };
    for shape in shapes(frame, handle) {
        match shape {
            Shape::Disc(c) => {
                square(lines, c, CENTER_RADIUS_PT * px * 0.75);
                square(lines, c, CENTER_RADIUS_PT * px * 0.3);
            }
            Shape::Segment(a, b) => {
                bold_line(lines, view, a, b, colour, px);
                let along = unit_by_reciprocal_above(sub(b, a), 1e-8).unwrap_or([0.0, 0.0, 1.0]);
                let size = 0.12 * frame.length;
                if handle == Handle::Scale {
                    // A small box at the tip.
                    let half = size * 0.4;
                    let b_box = blam_tags::math::real_math::Aabb { min: b.map(|v| v - half), max: b.map(|v| v + half) };
                    lines.aabb(&b_box, colour);
                } else {
                    // An arrowhead: four lines from the tip back to a ring.
                    let side = unit_by_reciprocal_above(cross(along, if along[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }), 1e-8).unwrap_or([1.0, 0.0, 0.0]);
                    let side2 = cross(along, side);
                    let base = sub(b, mul(along, size));
                    for s in [side, mul(side, -1.0), side2, mul(side2, -1.0)] {
                        lines.line(b, add(base, mul(s, size * 0.4)), colour);
                    }
                }
            }
            Shape::Quad(q) => {
                for i in 0..4 {
                    bold_line(lines, view, q[i], q[(i + 1) % 4], colour, px);
                }
                lines.line(q[0], q[2], colour);
                lines.line(q[1], q[3], colour);
            }
            Shape::Loop(points) => {
                for w in points.windows(2) {
                    bold_line(lines, view, w[0], w[1], colour, px);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario_subjects::SubjectSource;

    fn subject(i: u32) -> SubjectRef {
        SubjectRef::Placement { source: SubjectSource::Scenario, kind: ObjectType::Scenery, block_index: i }
    }

    /// A camera at (-12, -5, 9) looking at the origin from above and to
    /// one side, off every diagonal, so no handle hides another on screen
    /// (the nearest other handle to each test point is 10 px away or more).
    fn camera() -> FlyingCamera {
        let position = RealPoint3d { x: -12.0, y: -5.0, z: 9.0 };
        let to = [12.0f32, 5.0, -9.0];
        let yaw = to[1].atan2(to[0]);
        let pitch = (to[2] / length(to)).asin();
        FlyingCamera { position, yaw, pitch, fov_y: 0.0, speed: 1.0 }
    }

    fn eye(camera: &FlyingCamera) -> Eye<'_> {
        Eye { camera, size: [800, 600], pixels_per_point: 1.0 }
    }

    fn screen(eye: &Eye<'_>, p: V3) -> [f32; 2] {
        project_to_screen(&eye.view(), p).expect("in front of the eye")
    }

    fn no_collision(_: V3, _: V3, _: Faces) -> Option<SurfaceHit> {
        None
    }

    fn drag_of(handle: Handle, origin_px: [f32; 2], start: SubjectTransform) -> Drag {
        Drag {
            level: 1,
            handle,
            lock: None,
            origin_px,
            pointer_px: origin_px,
            origin: start.position,
            world_axes: WORLD_AXES,
            local_axes: WORLD_AXES,
            start: vec![(subject(0), start)],
            free_start: None,
            last: Vec::new(),
        }
    }

    fn inputs_with<'a, 'snap>(eye: Eye<'a>, family: GameFamily, options: &'a GizmoOptions, collision: &'a dyn Fn(V3, V3, Faces) -> Option<SurfaceHit>, snap: &'snap dyn Fn() -> &'snap SnapTargets) -> DragInputs<'a, 'snap> {
        DragInputs { eye, family, options, local: false, alt: false, collision, snap }
    }

    #[test]
    fn the_nearest_handle_is_picked_and_off_every_handle_none_is() {
        let camera = camera();
        let eye = eye(&camera);
        let frame = HandleFrame::new(&eye, [0.0; 3], WORLD_AXES);
        let options = GizmoOptions::default();
        let move_handles = handles(ToolMode::Move, &options, Some(GameId::Halo3));
        assert_eq!(move_handles.len(), 7);
        // Each axis tip, each plane's middle and the centre pick themselves.
        for k in 0..3 {
            let tip = screen(&eye, frame.at(k, 0.95));
            assert_eq!(pick_handle(&eye, &frame, &move_handles, tip), Some(Handle::Axis(k)), "axis {k}");
            let (a, b) = HandleFrame::across(k);
            let mid = (PLANE_NEAR + PLANE_FAR) / 2.0 * frame.length;
            let centre = add(mul(frame.axes[a], mid), mul(frame.axes[b], mid));
            assert_eq!(pick_handle(&eye, &frame, &move_handles, screen(&eye, centre)), Some(Handle::Plane(k)), "plane {k}");
        }
        assert_eq!(pick_handle(&eye, &frame, &move_handles, screen(&eye, [0.0; 3])), Some(Handle::Center));
        // Eight pixels off the X tip it is still X: the tolerance is a fingertip.
        let tip = screen(&eye, frame.at(0, 0.95));
        assert_eq!(pick_handle(&eye, &frame, &move_handles, [tip[0] + 6.0, tip[1] + 6.0]), Some(Handle::Axis(0)));
        // Control: a corner of the view is off every handle; the click is the object's.
        assert_eq!(pick_handle(&eye, &frame, &move_handles, [5.0, 5.0]), None);
        assert!(handles(ToolMode::Look, &options, Some(GameId::Halo3)).is_empty());
        assert!(handles(ToolMode::Scale, &options, Some(GameId::HaloCe)).is_empty(), "Halo CE placements have no scale");
        assert_eq!(handles(ToolMode::Scale, &options, Some(GameId::Halo2)), [Handle::Scale]);
        // Gravity (CE) takes the translation handles; the centre stays.
        let gravity = GizmoOptions { gravity: true, ..GizmoOptions::for_game(Some(GameId::HaloCe)) };
        assert_eq!(handles(ToolMode::Move, &gravity, Some(GameId::HaloCe)), [Handle::Center]);
        assert_eq!(handles(ToolMode::Move, &gravity, Some(GameId::Halo3)).len(), 7, "control: H3 leaves gravity unbound");
    }

    #[test]
    fn a_ring_point_picks_its_ring() {
        let camera = camera();
        let eye = eye(&camera);
        let frame = HandleFrame::new(&eye, [0.0; 3], WORLD_AXES);
        let rotate = handles(ToolMode::Rotate, &GizmoOptions::default(), Some(GameId::Halo3));
        // A point of the Z ring (in the XY plane) that lies on no other ring.
        let r = RING_RADIUS * frame.length;
        let on_z = [r * (TAU * 0.375).cos(), r * (TAU * 0.375).sin(), 0.0];
        assert_eq!(pick_handle(&eye, &frame, &rotate, screen(&eye, on_z)), Some(Handle::Ring(2)));
        // Control: the X ring's point (in the YZ plane) picks X's ring.
        let on_x = [0.0, r * (TAU * 0.125).cos(), r * (TAU * 0.125).sin()];
        assert_eq!(pick_handle(&eye, &frame, &rotate, screen(&eye, on_x)), Some(Handle::Ring(0)));
    }

    #[test]
    fn an_axis_drag_moves_only_along_its_axis() {
        let camera = camera();
        let start = SubjectTransform { position: [1.0, 2.0, 3.0], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
        let options = GizmoOptions::default();
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&camera), GameFamily::Halo3, &options, &no_collision, &targets);
        // The press on the gizmo's origin, the release over a point off
        // every axis: the pointer moves along X, Y and Z on screen at once.
        let press = screen(&inputs.eye, start.position);
        let release = screen(&inputs.eye, add(start.position, [0.7, 1.3, 0.4]));
        let mut drag = drag_of(Handle::Axis(1), press, start);
        let after = drag_edits(&drag, release, &inputs).expect("an answer")[0].after.position;
        assert!((after[0] - 1.0).abs() < 1e-5 && (after[2] - 3.0).abs() < 1e-5, "x and z unchanged: {after:?}");
        assert!((after[1] - 2.0).abs() > 1e-3, "y moved: {after:?}");
        // The plane across Z moves two coordinates and keeps z.
        let mut plane = drag_of(Handle::Plane(2), press, start);
        let free = drag_edits(&plane, release, &inputs).unwrap()[0].after.position;
        assert!((free[0] - 1.0).abs() > 1e-3 && (free[1] - 2.0).abs() > 1e-3, "control: the plane moves two coordinates: {free:?}");
        assert!((free[2] - 3.0).abs() < 1e-5, "and keeps its normal's: {free:?}");
        // X locks the plane drag to X: only x moves.
        assert!(plane.press_axis_key(0, false));
        let locked = drag_edits(&plane, release, &inputs).unwrap()[0].after.position;
        assert!((locked[1] - 2.0).abs() < 1e-5 && (locked[2] - 3.0).abs() < 1e-5, "y and z unchanged: {locked:?}");
        assert!((locked[0] - 1.0).abs() > 1e-3, "x moved: {locked:?}");
        // Shift+Z locks to the plane across Z; the same again lets go.
        assert!(plane.press_axis_key(2, true));
        assert_eq!(plane.lock, Some(Constraint::Plane(2)));
        assert!(plane.press_axis_key(2, true));
        assert_eq!(plane.lock, None);
        assert_eq!(plane.constraint(), Constraint::Plane(2), "the handle's own plane again");
        // Scale takes no lock.
        drag.handle = Handle::Scale;
        assert!(!drag.press_axis_key(0, false));
    }

    #[test]
    fn grid_snap_steps_an_axis_drag() {
        let camera = camera();
        let start = SubjectTransform { position: [0.0; 3], rotation: None, scale: None };
        let snap = SnapTargets::default();
        let press = screen(&eye(&camera), start.position);
        let release = screen(&eye(&camera), [1.3, 0.4, 0.2]);
        let drag = drag_of(Handle::Axis(0), press, start);
        let snapped = GizmoOptions { grid_snap: true, grid_step: 0.5, ..GizmoOptions::default() };
        let x = drag_edits(&drag, release, &inputs_with(eye(&camera), GameFamily::Halo3, &snapped, &no_collision, &|| &snap)).unwrap()[0].after.position[0];
        assert!(((x / 0.5).round() * 0.5 - x).abs() < 1e-5 && x != 0.0, "a multiple of the step: {x}");
        // Control: without the snap the same drag lands between steps.
        let free = GizmoOptions::default();
        let x = drag_edits(&drag, release, &inputs_with(eye(&camera), GameFamily::Halo3, &free, &no_collision, &|| &snap)).unwrap()[0].after.position[0];
        assert!(((x / 0.5).round() * 0.5 - x).abs() > 1e-3, "{x}");
    }

    #[test]
    fn a_free_move_follows_the_collision_and_respects_the_slope() {
        let camera = camera();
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
        let start = SubjectTransform { position: [0.0, 0.0, 0.0], rotation: Some(RealEulerAngles3d::default()), scale: None };
        let options = GizmoOptions::for_game(Some(GameId::HaloCe));
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&camera), GameFamily::Halo1, &options, &ground, &targets);
        let press = screen(&inputs.eye, [0.0; 3]);
        let (o, d) = inputs.eye.ray(press);
        let mut drag = drag_of(Handle::Center, press, start);
        drag.free_start = ground(o, mul(d, FREE_REACH), Faces::Front).map(|h| h.point);
        assert!(drag.free_start.is_some());
        let moved = drag_edits(&drag, screen(&inputs.eye, [2.0, 1.0, 0.0]), &inputs).unwrap()[0].after.position;
        assert!((moved[0] - 2.0).abs() < 1e-2 && (moved[1] - 1.0).abs() < 1e-2 && moved[2].abs() < 1e-4, "{moved:?}");
        // Control: onto the steep part (79°, past CE's 70° limit) there is no answer.
        assert_eq!(drag_edits(&drag, screen(&inputs.eye, [7.0, 0.0, 0.0]), &inputs), None);
    }

    #[test]
    fn markers_snap_a_move_but_not_to_the_dragged_objects_own() {
        let camera = camera();
        let start = SubjectTransform { position: [0.0; 3], rotation: None, scale: None };
        let marker = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[0]));
        // The dragged object's own point is nearer the release than the marker.
        let snap = SnapTargets { markers: vec![(marker, [0.0, 1.5, 0.0]), (subject(0), [0.0, 1.46, 0.0])], object_markers: Vec::new() };
        let press = screen(&eye(&camera), start.position);
        let release = screen(&eye(&camera), [0.0, 1.45, 0.0]);
        let drag = drag_of(Handle::Axis(1), press, start);
        let on = GizmoOptions { snap_to_markers: true, ..GizmoOptions::default() };
        let y = drag_edits(&drag, release, &inputs_with(eye(&camera), GameFamily::Halo3, &on, &no_collision, &|| &snap)).unwrap()[0].after.position[1];
        assert!((y - 1.5).abs() < 1e-4, "snapped onto the marker: {y}");
        // With snapping off, the pointer's unsnapped position wins without reading targets.
        let off = GizmoOptions::default();
        let unused = || panic!("an unsnapped drag must not request snap targets");
        let y = drag_edits(&drag, release, &inputs_with(eye(&camera), GameFamily::Halo3, &off, &no_collision, &unused)).unwrap()[0].after.position[1];
        assert!((y - 1.45).abs() < 1e-3, "{y}");
    }

    #[test]
    fn object_snap_markers_follow_the_drawn_pose_and_variant_mask() {
        use blam_sim::objects::object_definitions::ModelMarker;
        use blam_tags::math::matrix_math::IDENTITY_TRANSFORM;

        let marker = |region, permutation, x| {
            let mut frame = IDENTITY_TRANSFORM;
            frame[9] = x;
            ModelMarker { group: "snap point".into(), region, permutation, frame }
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
        let camera = camera();
        let start = SubjectTransform { position: [0.0; 3], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
        let options = GizmoOptions::default();
        let snap = SnapTargets::default();
        let targets = || &snap;
        let inputs = inputs_with(eye(&camera), GameFamily::Halo3, &options, &no_collision, &targets);
        let r = 2.0;
        let press = screen(&inputs.eye, [r, 0.0, 0.0]);
        let drag = drag_of(Handle::Ring(2), press, start);
        let quarter = screen(&inputs.eye, [0.0, r, 0.0]);
        let after = drag_edits(&drag, quarter, &inputs).unwrap()[0].after;
        let rotation = after.rotation.unwrap();
        assert!((rotation.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "a quarter turn of yaw: {rotation:?}");
        assert!(rotation.pitch.abs() < 1e-4 && rotation.roll.abs() < 1e-4);
        assert_eq!(after.position, [0.0; 3], "one object turns in place");
    }

    #[test]
    fn orientation_round_trips_per_family() {
        let e = RealEulerAngles3d { yaw: 0.7, pitch: -0.3, roll: 1.1 };
        for family in [GameFamily::Halo1, GameFamily::Halo2, GameFamily::Halo3, GameFamily::Reach, GameFamily::Halo4] {
            let back = angles_of(family, basis_of(family, e));
            assert!((back.yaw - e.yaw).abs() < 1e-4 && (back.pitch - e.pitch).abs() < 1e-4 && (back.roll - e.roll).abs() < 1e-4, "{family:?}: {back:?}");
        }
        // Halo 2's placement matrix (Sapien `0x5C3F60`) is Halo 3's.
        let h2 = basis_of(GameFamily::Halo2, e);
        let h3 = basis_of(GameFamily::Halo3, e);
        for (a, b) in h2.iter().zip(&h3) {
            assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5), "{h2:?} vs {h3:?}");
        }
        // A yaw turn about up adds to yaw in both.
        for family in [GameFamily::Halo2, GameFamily::Halo3] {
            let t = turned(family, RealEulerAngles3d { yaw: 0.2, pitch: 0.0, roll: 0.0 }, [0.0, 0.0, 1.0], 0.5);
            assert!((t.yaw - 0.7).abs() < 1e-5, "{family:?}: {t:?}");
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
        // The P3-C pose: a marker has none; Halo CE's placements take no scale back.
        assert_eq!(pose(&SubjectTransform { rotation: None, ..before }), None);
        let p = pose(&before).unwrap();
        assert_eq!(pose_transform(GameFamily::Halo1, p).scale, None);
        assert_eq!(pose_transform(GameFamily::Halo3, p).scale, Some(1.0));
    }

    /// F15 (the user's report: a move reset on release). A release commits
    /// one "Move objects" step for every selected object, each moved by the
    /// drag; the control, Esc mid-drag, drops the preview and asks for
    /// nothing.
    #[test]
    fn a_release_commits_every_selected_object_and_esc_commits_nothing() {
        let ctx = egui::Context::default();
        let camera = camera();
        let first = SubjectTransform { position: [1.0, 2.0, 3.0], rotation: Some(RealEulerAngles3d::default()), scale: Some(1.0) };
        let second = SubjectTransform { position: [4.0, 2.0, 3.0], ..first };
        let transforms = [(subject(0), first), (subject(1), second)];
        let mut selection = Selection::single(subject(0));
        selection.add(subject(1));
        let transform_of = |s: &SubjectRef| transforms.iter().find(|(t, _)| t == s).map(|(_, t)| *t);
        let snap = SnapTargets::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let press = screen(&eye(&camera), first.position);
        let release = screen(&eye(&camera), add(first.position, [1.5, 0.0, 0.0]));
        let pos = |p: [f32; 2]| egui::pos2(p[0], p[1]);
        let route_on = |key: &str, intent: Intent| -> Vec<GizmoOutput> {
            let drag = Drag { start: transforms.to_vec(), ..drag_of(Handle::Axis(0), press, first) };
            with_tab_state::<GizmoState, _>(&ctx, key, |state| state.drag = Some(drag));
            let mut pick = |_: V3, _: V3| -> Option<(Option<SubjectRef>, V3)> { None };
            let mut cx = GizmoCx {
                ctx: &ctx,
                tab_key: key,
                game: Some(GameId::Halo3),
                family: GameFamily::Halo3,
                level: 1,
                camera: &camera,
                size: [800, 600],
                rect,
                selection: &selection,
                lock_selection: false,
                transform_of: &transform_of,
                collision: &no_collision,
                pick: &mut pick,
                snap: &|| &snap,
                keyboard: false,
            };
            let mut out = Vec::new();
            assert!(route(&mut cx, intent, &mut out).is_none(), "the gizmo takes its own drag");
            assert!(!dragging(&ctx, key), "the drag is over");
            out
        };

        let modifiers = egui::Modifiers::default();
        let released = route_on("commit", Intent::ToolDrag { mode: ToolMode::Move, origin: pos(press), pos: pos(release), modifiers, finished: true });
        assert!(released.is_empty(), "the preview stays until the commit settles: {released:?}");
        assert!(edit::has_pending(&ctx, "commit"), "the release asked for its commit");
        let queued = edit::take_queued_actions(&ctx, "commit");
        let [EditAction::SetTransforms { label, edits }] = queued.as_slice() else { panic!("one transform step, not {queued:?}") };
        assert_eq!(*label, "Move objects");
        assert_eq!(edits.len(), 2, "every selected object moves");
        for (edit, (subject, start)) in edits.iter().zip(&transforms) {
            assert_eq!(edit.subject, *subject);
            let p = edit.position.expect("a new position");
            assert!(p.x - start.position[0] > 1.0, "{subject:?} moved along x: {p:?}");
            assert!((p.y - start.position[1]).abs() < 1e-4 && (p.z - start.position[2]).abs() < 1e-4, "only along x: {p:?}");
            assert_eq!((edit.orientation.is_none(), edit.scale), (true, None), "a move writes only the position");
        }
        assert!((edits[0].position.unwrap().x - first.position[0] - (edits[1].position.unwrap().x - second.position[0])).abs() < 1e-4, "both by the same offset");

        // Control: Esc mid-drag.
        let cancelled = route_on("cancel", Intent::ToolCancelled { mode: ToolMode::Move });
        assert!(matches!(cancelled.as_slice(), [GizmoOutput::Cancel]), "the preview goes: {cancelled:?}");
        assert!(!edit::has_pending(&ctx, "cancel"), "a cancelled drag asks for no edit");
        assert!(edit::take_queued_actions(&ctx, "cancel").is_empty());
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
        for family in [GameFamily::Halo2, GameFamily::Halo3] {
            let snapped = snap_to_normal(family, &t, &ground).unwrap();
            let [forward, _, up] = basis_of(family, snapped.rotation.unwrap());
            let n = unit_by_reciprocal_above([0.0, 0.3, 1.0], 1e-8).unwrap();
            assert!(dot(up, n) > 0.9999, "{family:?}: up {up:?}");
            assert!(dot(forward, n).abs() < 1e-4, "forward lies in the surface");
            assert_eq!(snapped.position, t.position, "it does not move");
        }
        // Control: a marker with no orientation is refused.
        assert!(snap_to_normal(GameFamily::Halo3, &SubjectTransform { rotation: None, ..t }, &ground).is_err());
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
        let start = [(subject(0), SubjectTransform { position: [0.0, 0.0, 0.0], rotation: Some(RealEulerAngles3d::default()), scale: None })];
        let options = GizmoOptions { gravity: true, ..GizmoOptions::for_game(Some(GameId::HaloCe)) };
        let sideways = apply_nudge(Nudge::Move([0.5, 0.0, 0.0]), &start, [0.0; 3], GameFamily::Halo1, &options, true, &ground).unwrap();
        let p = sideways[0].after.position;
        assert!((p[0] - 0.5).abs() < 1e-6 && p[1] == 0.0 && p[2].abs() < 1e-4, "{p:?}");
        let up = apply_nudge(Nudge::Move([0.0, 0.0, 0.5]), &start, [0.0; 3], GameFamily::Halo1, &options, true, &ground).unwrap();
        assert_eq!(up[0].after.position, [0.0, 0.0, 0.5], "gravity is suspended for a vertical nudge");
        // Control: a slope past the limit refuses the nudge.
        let steep = |p: V3, v: V3, f: Faces| plane_at(0.0)(p, v, f).map(|h| SurfaceHit { normal: unit_by_reciprocal_above([1.0, 0.0, 0.1], 1e-8).unwrap(), ..h });
        assert!(apply_nudge(Nudge::Move([0.5, 0.0, 0.0]), &start, [0.0; 3], GameFamily::Halo1, &options, true, &steep).is_err());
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
        let ctx = egui::Context::default();
        assert_eq!(options(&ctx, "a", Some(GameId::HaloCe)).max_slope_degrees, 70.0);
        assert_eq!(options(&ctx, "b", Some(GameId::Halo3)).max_slope_degrees, 90.0);
        let mut changed = options(&ctx, "a", Some(GameId::HaloCe));
        changed.translate_nudge = 0.5;
        set_options(&ctx, "a", changed);
        assert_eq!(options(&ctx, "a", Some(GameId::HaloCe)).translate_nudge, 0.5, "kept");
        assert_eq!(options(&ctx, "b", Some(GameId::Halo3)).translate_nudge, 0.01, "control: another tab keeps its own");
        assert!(has_gravity(Some(GameId::Halo2)) && !has_gravity(Some(GameId::Halo3Odst)));
        assert_eq!(space_claim(Some(GameId::HaloCe), ToolMode::Place), Some(SpaceClaim::CePlace));
        assert_eq!(space_claim(Some(GameId::Halo3), ToolMode::Place), None);
    }

    /// Kit: a placement on guardian lifted 3 wu drops back onto the
    /// level's collision below it; over the void past the level nothing
    /// moves.
    mod kits {
        use super::*;
        use blam_render::main::main_game::{LevelRequest, load_level};

        #[test]
        fn guardian_drops_onto_its_collision() {
            let game = GameId::Halo3;
            let scenario = "levels\\multi\\guardian\\guardian";
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
                return;
            }
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags,
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let loaded = load_level(request).unwrap_or_else(|e| panic!("{scenario} loads: {e}"));
            let collision = level_collision(&loaded.level);
            let mut landed = 0;
            let mut tried = 0;
            for p in loaded.level.scenario.placements.iter().take(40) {
                let at = [p.position.x, p.position.y, p.position.z];
                let lifted = SubjectTransform { position: add(at, [0.0, 0.0, 3.0]), rotation: Some(p.rotation), scale: Some(p.scale) };
                tried += 1;
                if let Ok((dropped, hit)) = drop_to_ground(&lifted, &collision) {
                    landed += 1;
                    assert!(dropped.position[2] <= lifted.position[2] + DROP_LIFT, "it went down");
                    assert_eq!(&dropped.position[..2], &lifted.position[..2], "straight down");
                    // The landing point is on the collision: a short cast through it hits there.
                    let check = collision(add(dropped.position, [0.0, 0.0, 0.01]), [0.0, 0.0, -0.02], Faces::Front).expect("on the surface");
                    assert!((check.point[2] - dropped.position[2]).abs() < 1e-3);
                    assert!(hit.normal[2] > -1.0);
                }
            }
            println!("guardian: {landed} of {tried} lifted placements dropped onto collision");
            assert!(landed > 0, "some placement lies over the level's collision");
            // Control: far past the level there is nothing below.
            let void = SubjectTransform { position: [1.0e5, 1.0e5, 0.0], rotation: None, scale: None };
            assert!(drop_to_ground(&void, &collision).is_err());
        }
    }
}
