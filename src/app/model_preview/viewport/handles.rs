//! The handles that move, turn and scale things in a view: which one a press
//! takes, how they are drawn, and what a drag asks for.
//!
//! One set of rules for both tools, a level's placements ([`PLACEMENT`]) and
//! an object's joints ([`JOINT`]). Sizes and tolerances are data of the tool,
//! in points: a handle is as big on screen wherever it stands.
//!
//! - A handle that reaches behind the eye is neither drawn nor taken.
//! - A plane seen edge on is a sliver nobody can aim at: neither drawn nor
//!   taken.
//! - A drag never follows the pointer past the horizon of its plane or the
//!   vanishing point of its axis, where the line of sight meets them behind
//!   the camera: it stays where it last was.

use blam_tags::math::intersections::{point_in_quad, point_segment_distance};
use blam_tags::math::real_math::{cross, dot, minus, plus, plus_scaled, scaled, unit_by_reciprocal_above};
use eframe::egui::{self, Color32, Pos2, Shape, Stroke, StrokeKind, Vec2};
use std::f32::consts::TAU;

use crate::app::model_preview::next::host::view::Eye;

type V3 = [f32; 3];

/// One part of the gizmo. Axes and planes are numbered 0 to 2; a plane by the
/// axis square to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(in crate::app) enum Handle {
    /// Free move.
    Center,
    /// Move along an axis.
    Axis(usize),
    /// Move in the plane square to an axis.
    Plane(usize),
    /// Turn about an axis.
    Ring(usize),
    /// One scale for all three axes.
    Scale,
}

/// Sizes in points and what is offered: data of a tool ([`PLACEMENT`],
/// [`JOINT`]).
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct HandleStyle {
    /// An axis handle's length.
    pub(in crate::app) axis: f32,
    /// A plane square's near and far corners, as shares of `axis`.
    pub(in crate::app) plane: [f32; 2],
    /// A ring's radius.
    pub(in crate::app) ring: f32,
    /// The scale handle: a circle of this radius, flat to the screen. `None`:
    /// arms along the axes with a box at the end of each, held anywhere.
    pub(in crate::app) scale: Option<f32>,
    /// The center handle's disc. `None`: the tool has none.
    pub(in crate::app) center: Option<f32>,
    /// How near an axis or a plane's edge a press takes it.
    pub(in crate::app) axis_press: f32,
    /// How near a ring or the scale circle a press takes it.
    pub(in crate::app) ring_press: f32,
    /// How far beyond its disc the center takes a press. Without a disc: how
    /// far around the origin no axis and no plane takes one, because what
    /// stands there is taken itself.
    pub(in crate::app) center_press: f32,
    /// How much of its color the half of a ring behind the origin keeps.
    pub(in crate::app) far_half_dim: f32,
}

/// A level's placements. The press distances are a fingertip on a trackpad.
pub(in crate::app) const PLACEMENT: HandleStyle = HandleStyle {
    axis: 110.0,
    plane: [0.3, 0.52],
    ring: 99.0,
    scale: None,
    center: Some(12.0),
    axis_press: 14.0,
    ring_press: 14.0,
    center_press: 14.0,
    far_half_dim: 1.0,
};

/// An object's joints: smaller, because they stand close together. The scale
/// circle lies inside the rings.
pub(in crate::app) const JOINT: HandleStyle = HandleStyle {
    axis: 70.0,
    plane: [0.25, 0.45],
    ring: 60.0,
    scale: Some(45.0),
    center: None,
    axis_press: 6.0,
    ring_press: 6.0,
    center_press: 8.0,
    far_half_dim: 0.35,
};

/// Where the handles stand and which of them there are.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct HandleFrame {
    pub(in crate::app) at: [f32; 3],
    /// Three unit vectors, world space.
    pub(in crate::app) axes: [[f32; 3]; 3],
    /// Bit per handle, [`HandleFrame::bit`].
    pub(in crate::app) shown: u16,
}

/// Every handle in the order they are drawn, the later on top.
const DRAWN: [Handle; 11] = [
    Handle::Plane(0),
    Handle::Plane(1),
    Handle::Plane(2),
    Handle::Axis(0),
    Handle::Axis(1),
    Handle::Axis(2),
    Handle::Ring(0),
    Handle::Ring(1),
    Handle::Ring(2),
    Handle::Scale,
    Handle::Center,
];

impl HandleFrame {
    /// `handle`'s bit in [`Self::shown`].
    pub(in crate::app) fn bit(handle: Handle) -> u16 {
        1_u16 << match handle {
            Handle::Center => 0,
            Handle::Axis(axis) => 1 + axis % 3,
            Handle::Plane(axis) => 4 + axis % 3,
            Handle::Ring(axis) => 7 + axis % 3,
            Handle::Scale => 10,
        }
    }

    fn shows(&self, handle: Handle) -> bool {
        self.shown & Self::bit(handle) != 0
    }

    fn handles(&self) -> impl Iterator<Item = Handle> + '_ {
        DRAWN.into_iter().filter(|&handle| self.shows(handle))
    }
}

/// Where an axis handle begins, as a share of its length: the center is the
/// center handle's, or the joint's own.
const AXIS_START: f32 = 0.23;
/// Points round a ring, as it is drawn and taken.
const RING_POINTS: usize = 64;
/// A plane square's least area on screen, in square points, to be drawn and
/// taken (face on, a joint's has about 200). Below it the outline's sharp
/// corners are mitered far out along the sliver.
const PLANE_AREA: f32 = 40.0;
/// An arrowhead's length, and half its width as a share of that.
const HEAD: f32 = 0.125;
const HEAD_HALF: f32 = 0.45;
/// A scale arm's box, half its side in points.
const BOX_HALF: f32 = 5.0;

/// Each axis's color: x red, y green, z blue. A plane has that of the axis
/// square to it.
const AXIS_COLORS: [Color32; 3] = [
    Color32::from_rgb(225, 70, 70),
    Color32::from_rgb(90, 195, 90),
    Color32::from_rgb(80, 130, 235),
];
const CENTER_COLOR: Color32 = Color32::from_rgb(236, 236, 236);
/// Apart from the axes', as it scales along none of them.
const SCALE_COLOR: Color32 = Color32::from_rgb(225, 225, 225);
/// The handle under the pointer or in use.
const LIT: Color32 = Color32::from_rgb(255, 215, 80);
/// How much the others keep of their color while one is locked.
const LOCKED_OUT: f32 = 0.35;

/// The axes in the plane square to `axis`, in the order a turn about it runs.
fn across(axis: usize) -> (usize, usize) {
    ((axis + 1) % 3, (axis + 2) % 3)
}

/// A handle as it lies on screen.
enum Outline {
    /// The center's disc, or the origin of the scale circle.
    Disc(Pos2),
    /// From the start to the tip.
    Arrow([Pos2; 2]),
    Square([Pos2; 4]),
    /// The points in the order of a right-handed turn about the axis, each
    /// with whether it lies no farther from the eye than the origin.
    Ring(Vec<(Pos2, bool)>),
    Arms { center: Pos2, arms: [[Pos2; 2]; 3] },
}

/// `handle` on screen; `None` where any point of it is behind the eye, and
/// for a plane seen edge on.
fn outline(eye: &Eye<'_>, frame: &HandleFrame, style: &HandleStyle, handle: Handle) -> Option<Outline> {
    let unit = eye.world_per_point(frame.at);
    let center = eye.project(frame.at)?;
    let arrow = |axis: usize| {
        let along = |share: f32| eye.project(plus_scaled(frame.at, frame.axes[axis], style.axis * unit * share));
        Some([along(AXIS_START)?, along(1.0)?])
    };
    Some(match handle {
        Handle::Center => Outline::Disc(center),
        Handle::Axis(axis) => Outline::Arrow(arrow(axis % 3)?),
        Handle::Plane(axis) => {
            let (a, b) = across(axis % 3);
            let [near, far] = style.plane.map(|share| share * style.axis * unit);
            let corner = |along_a: f32, along_b: f32| {
                eye.project(plus_scaled(plus_scaled(frame.at, frame.axes[a], along_a), frame.axes[b], along_b))
            };
            let square = [corner(near, near)?, corner(far, near)?, corner(far, far)?, corner(near, far)?];
            if area(&square) < PLANE_AREA {
                return None;
            }
            Outline::Square(square)
        }
        Handle::Ring(axis) => {
            let (a, b) = across(axis % 3);
            let radius = style.ring * unit;
            let sight = eye.ray(center).1;
            let points: Option<Vec<_>> = (0..RING_POINTS)
                .map(|index| {
                    let (sine, cosine) = (index as f32 / RING_POINTS as f32 * TAU).sin_cos();
                    let from_center = plus(scaled(frame.axes[a], radius * cosine), scaled(frame.axes[b], radius * sine));
                    Some((eye.project(plus(frame.at, from_center))?, dot(from_center, sight) <= 0.0))
                })
                .collect();
            Outline::Ring(points?)
        }
        Handle::Scale if style.scale.is_some() => Outline::Disc(center),
        Handle::Scale => Outline::Arms { center, arms: [arrow(0)?, arrow(1)?, arrow(2)?] },
    })
}

/// A quad's area, in square points.
fn area(quad: &[Pos2; 4]) -> f32 {
    let twice: f32 = (1..3).map(|index| (quad[index] - quad[0]).rot90().dot(quad[index + 1] - quad[0])).sum();
    twice.abs() * 0.5
}

fn to_segment(at: Pos2, [a, b]: [Pos2; 2]) -> f32 {
    point_segment_distance(at.into(), a.into(), b.into())
}

/// How far `at` is from `handle`, 0 on it, if a press there takes it.
fn press_distance(outline: &Outline, handle: Handle, style: &HandleStyle, at: Pos2) -> Option<f32> {
    let disc = |center: Pos2| (at.distance(center) - style.center.unwrap_or(0.0)).max(0.0);
    let (distance, press) = match outline {
        Outline::Disc(center) => match (handle, style.scale) {
            (Handle::Scale, Some(radius)) => ((at.distance(*center) - radius).abs(), style.ring_press),
            _ => (disc(*center), style.center_press),
        },
        Outline::Arrow(arrow) => (to_segment(at, *arrow), style.axis_press),
        Outline::Square(square) => {
            let inside = point_in_quad(at.into(), &square.map(Into::into));
            let edges = (0..4).map(|index| to_segment(at, [square[index], square[(index + 1) % 4]]));
            (if inside { 0.0 } else { edges.fold(f32::INFINITY, f32::min) }, style.axis_press)
        }
        Outline::Ring(points) => {
            let sides = (0..points.len()).map(|index| to_segment(at, [points[index].0, points[(index + 1) % points.len()].0]));
            (sides.fold(f32::INFINITY, f32::min), style.ring_press)
        }
        Outline::Arms { center, arms } => {
            (arms.iter().map(|&arm| to_segment(at, arm)).fold(disc(*center), f32::min), style.axis_press)
        }
    };
    (distance <= press).then_some(distance)
}

/// Nearest handle under the pointer. A plane seen edge on (under 40 square
/// points) cannot be taken.
///
/// As near as each other: the center first, then the plane drawn on top.
pub(in crate::app) fn pick(eye: &Eye<'_>, frame: &HandleFrame, style: &HandleStyle, at: egui::Pos2) -> Option<Handle> {
    // An arrow that points nearly at the eye lies on its own origin: taking
    // it there would lock the drag to the line of sight.
    let own_dot = style.center.is_none() && eye.project(frame.at)?.distance(at) <= style.center_press;
    let mut best: Option<(f32, Handle)> = None;
    for handle in frame.handles() {
        if own_dot && matches!(handle, Handle::Axis(_) | Handle::Plane(_)) {
            continue;
        }
        let Some(distance) = outline(eye, frame, style, handle).and_then(|outline| press_distance(&outline, handle, style, at)) else {
            continue;
        };
        let nearer = match best {
            None => true,
            Some((least, taken)) => {
                distance < least
                    || (distance == least && (handle == Handle::Center || matches!((taken, handle), (Handle::Plane(_), Handle::Plane(_)))))
            }
        };
        if nearer {
            best = Some((distance, handle));
        }
    }
    best.map(|(_, handle)| handle)
}

/// Drawn with egui's painter over the picture. `hot`, the handle under the
/// pointer or in use, is lit; `locked` dims the others.
pub(in crate::app) fn draw(
    painter: &egui::Painter,
    eye: &Eye<'_>,
    frame: &HandleFrame,
    style: &HandleStyle,
    hot: Option<Handle>,
    locked: Option<Handle>,
) {
    for handle in frame.handles() {
        let Some(outline) = outline(eye, frame, style, handle) else {
            continue;
        };
        let color = if hot == Some(handle) || locked == Some(handle) {
            LIT
        } else {
            match handle {
                Handle::Center => CENTER_COLOR,
                Handle::Axis(axis) | Handle::Plane(axis) | Handle::Ring(axis) => AXIS_COLORS[axis % 3],
                Handle::Scale => SCALE_COLOR,
            }
        };
        let dim = if locked.is_some_and(|locked| locked != handle) { LOCKED_OUT } else { 1.0 };
        let color = color.gamma_multiply(dim);
        let shadow = Color32::from_black_alpha(160).gamma_multiply(dim);
        let stroke = Stroke::new(2.0_f32, color);
        match outline {
            Outline::Disc(center) => match (handle, style.scale) {
                (Handle::Scale, Some(radius)) => {
                    painter.circle_stroke(center, radius, stroke);
                }
                _ => draw_center(painter, center, style, stroke),
            },
            Outline::Arrow([start, tip]) => {
                let span = tip - start;
                if span.length() < 1.0 {
                    // Seen end on: a dot where it points at the eye.
                    painter.circle_filled(tip, 3.0, color);
                    continue;
                }
                painter.line_segment([start, tip], Stroke::new(3.0_f32, shadow));
                painter.line_segment([start, tip], stroke);
                let back = -span.normalized() * (style.axis * HEAD);
                let side = Vec2::new(-back.y, back.x) * HEAD_HALF;
                painter.add(Shape::convex_polygon(vec![tip, tip + back + side, tip + back - side], color, Stroke::new(1.0_f32, shadow)));
            }
            Outline::Square(square) => {
                painter.add(Shape::convex_polygon(square.to_vec(), color.gamma_multiply(0.35), Stroke::new(1.0_f32, color)));
            }
            Outline::Ring(points) => {
                // The far half first, so that the near one lies over it. A
                // side that runs from one to the other is the near half's.
                for near in [false, true] {
                    let stroke = if near { stroke } else { Stroke::new(2.0_f32, color.gamma_multiply(style.far_half_dim)) };
                    for index in 0..points.len() {
                        let (from, to) = (points[index], points[(index + 1) % points.len()]);
                        if (from.1 || to.1) == near {
                            painter.line_segment([from.0, to.0], stroke);
                        }
                    }
                }
            }
            Outline::Arms { center, arms } => {
                draw_center(painter, center, style, stroke);
                for [start, tip] in arms {
                    painter.line_segment([start, tip], Stroke::new(3.0_f32, shadow));
                    painter.line_segment([start, tip], stroke);
                    painter.rect_filled(egui::Rect::from_center_size(tip, Vec2::splat(2.0 * BOX_HALF)), 0.0, color);
                }
            }
        }
    }
}

/// The free handle: two squares, one in the other.
fn draw_center(painter: &egui::Painter, center: Pos2, style: &HandleStyle, stroke: Stroke) {
    let radius = style.center.unwrap_or(0.0);
    for share in [0.75, 0.3] {
        let square = egui::Rect::from_center_size(center, Vec2::splat(2.0 * radius * share));
        painter.rect_stroke(square, 0.0, stroke, StrokeKind::Middle);
    }
}

/// The line a drag locked to `axis` keeps to, four arrows long each way.
pub(in crate::app) fn draw_line(painter: &egui::Painter, eye: &Eye<'_>, frame: &HandleFrame, style: &HandleStyle, axis: usize) {
    let reach = LINE_REACH * style.axis * eye.world_per_point(frame.at);
    let along = |distance: f32| plus_scaled(frame.at, frame.axes[axis % 3], distance);
    // What of it lies behind the eye is left out. How deep a point lies grows
    // evenly along the line.
    let [back, front] = [-reach, reach].map(|distance| eye.view.clip(along(distance))[3]);
    if back.max(front) <= LINE_DEPTH {
        return;
    }
    let cut = |own: f32, own_depth: f32, other: f32, other_depth: f32| {
        if own_depth >= LINE_DEPTH { own } else { own + (other - own) * (LINE_DEPTH - own_depth) / (other_depth - own_depth) }
    };
    let ends = [cut(-reach, back, reach, front), cut(reach, front, -reach, back)].map(|distance| eye.project(along(distance)));
    if let [Some(from), Some(to)] = ends {
        painter.line_segment([from, to], Stroke::new(1.0_f32, LIT));
    }
}

/// Arrows to either side, and how near the eye it ends.
const LINE_REACH: f32 = 4.0;
const LINE_DEPTH: f32 = 0.01;

/// What a drag asks for, all told since its press. World space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum HandleMove {
    Translate([f32; 3]),
    /// Radians about the unit axis, right-handed.
    Rotate { axis: [f32; 3], angle: f32 },
    /// Times the scale at the press.
    Scale(f32),
}

/// A drag from its press. `to` gives the whole movement since the press; past
/// the horizon or behind the eye it keeps the last one.
#[derive(Clone, Debug)]
pub(in crate::app) struct HandleDrag {
    /// Where the handles stood at the press. They move with what is dragged;
    /// the line, plane or ring the drag keeps to does not.
    frame: HandleFrame,
    grab: Grab,
    /// The pointer at the press.
    press: Pos2,
    last: HandleMove,
}

/// What the press took hold of.
#[derive(Clone, Copy, Debug)]
enum Grab {
    /// An axis, and how far along it.
    Line { along: V3, from: f32 },
    /// A plane through the origin, and the point on it.
    Plane { normal: V3, from: V3 },
    /// A ring that shows its face, and the angle on it.
    Turn { axis: usize, from: f32 },
    /// A ring seen edge on, and which way its near side runs on screen.
    Rim { axis: usize, way: Vec2 },
    /// The origin on screen, and how far from it.
    Out { center: Pos2, from: f32 },
}

/// Below this the line of sight counts as running along a line or a plane.
const PARALLEL: f32 = 1e-4;
/// A ring whose plane the line of sight meets at less than this (the sine of
/// the angle) is turned by the way the pointer runs along it: the point of
/// the plane under the pointer races off there.
const EDGE_ON: f32 = 0.15;
/// How many points along it turn such a ring by a radian: 110 are half a
/// turn.
const RIM_RADIAN: f32 = 35.0;
/// A scale pressed nearer the origin than this many points grows by the way
/// the pointer goes to the right: a ratio of distances would jump.
const AT_ORIGIN: f32 = 4.0;
/// How many points to the right are a growth by e.
const GROWTH: f32 = 110.0;
/// The least and most one drag scales by.
const SCALE_REACH: [f32; 2] = [0.01, 100.0];

/// How far along the line through `at` the point nearest to the sight under
/// `pointer` lies. `None` where the sight runs along the line, and where that
/// point is behind the eye.
fn on_line(eye: &Eye<'_>, at: V3, along: V3, pointer: Pos2) -> Option<f32> {
    let (origin, sight) = eye.ray(pointer);
    let turn = dot(along, sight);
    let off = 1.0 - turn * turn;
    if off < PARALLEL {
        return None;
    }
    let from_origin = minus(at, origin);
    let distance = (turn * dot(sight, from_origin) - dot(along, from_origin)) / off;
    eye.project(plus_scaled(at, along, distance))?;
    Some(distance)
}

/// Where the sight under `pointer` meets the plane through `at`. `None` where
/// it runs along the plane, and past the horizon.
fn on_plane(eye: &Eye<'_>, at: V3, normal: V3, pointer: Pos2) -> Option<V3> {
    let (origin, sight) = eye.ray(pointer);
    let facing = dot(sight, normal);
    if facing.abs() < PARALLEL {
        return None;
    }
    let point = plus_scaled(origin, sight, dot(minus(at, origin), normal) / facing);
    eye.project(point)?;
    Some(point)
}

/// The angle of `point` on the ring about `axis`, from the first of the axes
/// it lies between.
fn ring_angle(frame: &HandleFrame, axis: usize, point: V3) -> f32 {
    let (a, b) = across(axis);
    let from_center = minus(point, frame.at);
    dot(from_center, frame.axes[b]).atan2(dot(from_center, frame.axes[a]))
}

impl HandleDrag {
    /// `None`: the handle cannot be held from here (behind the eye, or the
    /// line of sight runs along it).
    pub(in crate::app) fn begin(eye: &Eye<'_>, frame: &HandleFrame, handle: Handle, at: egui::Pos2) -> Option<Self> {
        let grab = match handle {
            Handle::Center => {
                let normal = eye.view.forward;
                Grab::Plane { normal, from: on_plane(eye, frame.at, normal, at)? }
            }
            Handle::Axis(axis) => {
                let along = frame.axes[axis % 3];
                Grab::Line { along, from: on_line(eye, frame.at, along, at)? }
            }
            Handle::Plane(axis) => {
                let normal = frame.axes[axis % 3];
                Grab::Plane { normal, from: on_plane(eye, frame.at, normal, at)? }
            }
            Handle::Ring(axis) => {
                let axis = axis % 3;
                let sight = eye.ray(at).1;
                let face = (dot(sight, frame.axes[axis]).abs() > EDGE_ON).then(|| on_plane(eye, frame.at, frame.axes[axis], at)).flatten();
                match face {
                    Some(point) => Grab::Turn { axis, from: ring_angle(frame, axis, point) },
                    None => rim(eye, frame, axis)?,
                }
            }
            Handle::Scale => {
                let center = eye.project(frame.at)?;
                Grab::Out { center, from: at.distance(center) }
            }
        };
        let last = match grab {
            Grab::Line { .. } | Grab::Plane { .. } => HandleMove::Translate([0.0; 3]),
            Grab::Turn { axis, .. } | Grab::Rim { axis, .. } => HandleMove::Rotate { axis: frame.axes[axis], angle: 0.0 },
            Grab::Out { .. } => HandleMove::Scale(1.0),
        };
        Some(Self { frame: *frame, grab, press: at, last })
    }

    pub(in crate::app) fn to(&mut self, eye: &Eye<'_>, at: egui::Pos2) -> HandleMove {
        if let Some(moved) = self.moved(eye, at) {
            self.last = moved;
        }
        self.last
    }

    fn moved(&self, eye: &Eye<'_>, at: Pos2) -> Option<HandleMove> {
        let frame = &self.frame;
        Some(match self.grab {
            Grab::Line { along, from } => HandleMove::Translate(scaled(along, on_line(eye, frame.at, along, at)? - from)),
            Grab::Plane { normal, from } => {
                let moved = minus(on_plane(eye, frame.at, normal, at)?, from);
                // In the plane to the last digit.
                HandleMove::Translate(plus_scaled(moved, normal, -dot(moved, normal)))
            }
            Grab::Turn { axis, from } => {
                let angle = ring_angle(frame, axis, on_plane(eye, frame.at, frame.axes[axis], at)?) - from;
                // The nearest whole turn to where it was: a drag that goes on
                // round keeps adding up, and nothing jumps at half a turn.
                let before = match self.last {
                    HandleMove::Rotate { angle, .. } => angle,
                    HandleMove::Translate(_) | HandleMove::Scale(_) => 0.0,
                };
                HandleMove::Rotate { axis: frame.axes[axis], angle: angle + ((before - angle) / TAU).round() * TAU }
            }
            Grab::Rim { axis, way } => HandleMove::Rotate { axis: frame.axes[axis], angle: (at - self.press).dot(way) / RIM_RADIAN },
            Grab::Out { center, from } => {
                let factor = if from > AT_ORIGIN { at.distance(center) / from } else { ((at.x - self.press.x) / GROWTH).exp() };
                HandleMove::Scale(factor.clamp(SCALE_REACH[0], SCALE_REACH[1]))
            }
        })
    }
}

/// How a ring seen edge on is held: by its near side, which runs across the
/// screen.
fn rim(eye: &Eye<'_>, frame: &HandleFrame, axis: usize) -> Option<Grab> {
    let center = eye.project(frame.at)?;
    // Where a right-handed turn about the axis takes the point of the ring
    // nearest to the eye.
    let toward_eye = scaled(eye.ray(center).1, -1.0);
    let way = unit_by_reciprocal_above(cross(frame.axes[axis], toward_eye), 1e-8)?;
    let way = eye.project(plus_scaled(frame.at, way, 10.0 * eye.world_per_point(frame.at)))? - center;
    (way.length() > 1e-3).then(|| Grab::Rim { axis, way: way.normalized() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::host::view::Pane;
    use blam_render::render::views::render_view_frame::ViewId;
    use blam_sim::camera::orbiting_camera::OrbitingCamera;
    use blam_sim::render::render_view::View;
    use blam_tags::math::RealRectangle2d;

    const AXES: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    const MIDDLE: Pos2 = Pos2::new(200.0, 200.0);

    /// A view 400 points square of the origin, two world units out from it to
    /// the edge.
    fn view(yaw: f32, pitch: f32, perspective: bool) -> View {
        let camera = OrbitingCamera {
            viewport: RealRectangle2d { x0: 0.0, x1: 400.0, y0: 0.0, y1: 400.0 },
            center: [0.0; 3],
            radius: 2.0 / 1.1,
            depth_radius: 4.0,
            yaw,
            pitch,
            scale: 1.0,
            perspective,
        };
        View::of_orbit(&camera.projection(), [400, 400])
    }

    fn eye(view: &View) -> Eye<'_> {
        let pane = Pane {
            id: ViewId(1),
            rect: egui::Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0)),
            size: [400, 400],
            pixels_per_point: 1.0,
        };
        Eye { view, pane }
    }

    fn frame(handles: &[Handle]) -> HandleFrame {
        HandleFrame { at: [0.0; 3], axes: AXES, shown: handles.iter().fold(0, |shown, &handle| shown | HandleFrame::bit(handle)) }
    }

    fn all() -> HandleFrame {
        frame(&DRAWN)
    }

    fn moves() -> HandleFrame {
        frame(&DRAWN[..6])
    }

    #[test]
    fn every_handle_has_a_bit_of_its_own() {
        let bits: std::collections::BTreeSet<u16> = DRAWN.iter().map(|&handle| HandleFrame::bit(handle)).collect();
        assert_eq!(bits.len(), DRAWN.len());
    }

    /// A press takes what it lands on: the arrow's outer end, the square
    /// between two arrows, the center's disc. Clear of all of them it takes
    /// nothing.
    #[test]
    fn a_press_takes_the_handle_under_it() {
        let view = view(0.5, 0.4, true);
        let eye = eye(&view);
        for style in [&PLACEMENT, &JOINT] {
            let unit = eye.world_per_point([0.0; 3]);
            let on = |along: V3| eye.project(scaled(along, style.axis * unit)).unwrap();
            for (axis, direction) in AXES.into_iter().enumerate() {
                assert_eq!(pick(&eye, &moves(), style, on(scaled(direction, 0.9))), Some(Handle::Axis(axis)));
                let (a, b) = across(axis);
                let middle = (style.plane[0] + style.plane[1]) * 0.5;
                let square = on(plus(scaled(AXES[a], middle), scaled(AXES[b], middle)));
                assert_eq!(pick(&eye, &moves(), style, square), Some(Handle::Plane(axis)));
            }
            assert_eq!(pick(&eye, &moves(), style, Pos2::new(10.0, 390.0)), None);
        }
        assert_eq!(pick(&eye, &all(), &PLACEMENT, MIDDLE), Some(Handle::Center));
    }

    /// An arrow that points almost at the eye lies on the joint's own dot. A
    /// press there is the joint's.
    #[test]
    fn a_foreshortened_arrow_does_not_take_the_joints_own_dot() {
        let view = view(0.05, 0.05, true);
        let eye = eye(&view);
        for off in [Vec2::ZERO, Vec2::new(3.0, 0.0), Vec2::new(0.0, -6.0)] {
            assert_eq!(pick(&eye, &moves(), &JOINT, MIDDLE + off), None, "{off:?}");
        }
    }

    /// Seen along x, the two planes that hold x are slivers: only the third
    /// can be taken.
    #[test]
    fn a_plane_seen_edge_on_is_not_taken() {
        // This camera looks along +y.
        let view = view(0.0, 0.0, false);
        let eye = eye(&view);
        for style in [&PLACEMENT, &JOINT] {
            let shown: Vec<_> =
                (0..3).filter(|&axis| outline(&eye, &moves(), style, Handle::Plane(axis)).is_some()).collect();
            assert_eq!(shown, [1]);
        }
    }

    /// The ring's sides are all drawn once, the near ones one run of half the
    /// ring.
    #[test]
    fn half_of_a_ring_is_near() {
        let view = view(0.5, 0.4, false);
        let eye = eye(&view);
        for axis in 0..3 {
            let Some(Outline::Ring(points)) = outline(&eye, &all(), &JOINT, Handle::Ring(axis)) else {
                panic!("ring {axis} is in view");
            };
            let near = points.iter().filter(|point| point.1).count();
            assert!((RING_POINTS / 2 - 1..=RING_POINTS / 2 + 1).contains(&near), "{axis}: {near}");
            let changes = (0..points.len()).filter(|&index| points[index].1 != points[(index + 1) % points.len()].1).count();
            assert_eq!(changes, 2, "{axis}");
        }
    }

    /// An axis drag goes along its axis alone, as far as the pointer went
    /// from where it took it, and the plane drag stays in its plane.
    #[test]
    fn a_drag_keeps_to_its_handle() {
        let view = view(0.5, 0.4, true);
        let eye = eye(&view);
        let press = eye.project([0.5, 0.0, 0.0]).unwrap();
        let mut drag = HandleDrag::begin(&eye, &moves(), Handle::Axis(0), press).unwrap();
        assert_eq!(drag.to(&eye, press), HandleMove::Translate([0.0; 3]));
        let HandleMove::Translate(by) = drag.to(&eye, eye.project([0.8, 0.0, 0.0]).unwrap()) else { panic!("a move") };
        assert!((by[0] - 0.3).abs() < 1e-3 && by[1] == 0.0 && by[2] == 0.0, "{by:?}");
        let mut drag = HandleDrag::begin(&eye, &moves(), Handle::Plane(2), eye.project([0.2, 0.2, 0.0]).unwrap()).unwrap();
        let HandleMove::Translate(by) = drag.to(&eye, eye.project([0.5, -0.1, 0.0]).unwrap()) else { panic!("a move") };
        assert!((by[0] - 0.3).abs() < 1e-3 && (by[1] + 0.3).abs() < 1e-3 && by[2] == 0.0, "{by:?}");
    }

    /// Past the horizon of its plane, and past the vanishing point of its
    /// axis, the line of sight meets them only behind the camera. The drag
    /// stays where it was; without perspective there is no horizon.
    #[test]
    fn a_drag_past_the_horizon_stays() {
        for (handle, from, before) in [
            (Handle::Plane(2), [0.1, 0.1, 0.0], [0.3, 0.3, 0.0]),
            (Handle::Axis(1), [0.0, 0.2, 0.0], [0.0, 0.4, 0.0]),
        ] {
            for perspective in [true, false] {
                let view = view(0.0, 0.1, perspective);
                let eye = eye(&view);
                let mut drag = HandleDrag::begin(&eye, &moves(), handle, eye.project(from).unwrap()).unwrap();
                let held = drag.to(&eye, eye.project(before).unwrap());
                // The camera is tilted a little, so one of the two is on the
                // other side of the horizon.
                let ends = [0.0, 400.0].map(|y| drag.clone().to(&eye, Pos2::new(200.0, y)));
                let stayed = ends.iter().filter(|&&end| end == held).count();
                assert_eq!(stayed, usize::from(perspective), "{handle:?}: {ends:?}");
            }
        }
    }

    /// Round the z ring seen from above: the turn is the pointer's own, and
    /// goes on past half a turn and a whole one.
    #[test]
    fn a_ring_turns_with_the_pointer_and_does_not_jump() {
        let view = view(0.0, 1.2, true);
        let eye = eye(&view);
        let on_ring = |angle: f32| eye.project([0.5 * angle.cos(), 0.5 * angle.sin(), 0.0]).unwrap();
        let mut drag = HandleDrag::begin(&eye, &all(), Handle::Ring(2), on_ring(0.3)).unwrap();
        for step in 1..=80 {
            let turned = step as f32 * 0.1;
            let HandleMove::Rotate { axis, angle } = drag.to(&eye, on_ring(0.3 + turned)) else { panic!("a turn") };
            assert_eq!(axis, AXES[2]);
            assert!((angle - turned).abs() < 1e-2, "{angle} for {turned}");
        }
    }

    /// Seen edge on, a ring turns with the way its near side is pushed.
    #[test]
    fn a_ring_seen_edge_on_turns_with_its_near_side() {
        // The camera looks along +y: z's ring lies flat, its near side toward
        // -y, which a turn about +z carries to +x, right on screen.
        let view = view(0.0, 0.0, true);
        let eye = eye(&view);
        let mut drag = HandleDrag::begin(&eye, &all(), Handle::Ring(2), MIDDLE).unwrap();
        let HandleMove::Rotate { angle, .. } = drag.to(&eye, MIDDLE + Vec2::new(30.0, 0.0)) else { panic!("a turn") };
        assert!(angle > 0.5, "{angle}");
        let HandleMove::Rotate { angle: back, .. } = drag.to(&eye, MIDDLE - Vec2::new(30.0, 0.0)) else { panic!("a turn") };
        assert!((back + angle).abs() < 1e-4, "{back} and {angle}");
    }

    /// Twice as far out is twice as big; pressed on the origin, the way to
    /// the right counts.
    #[test]
    fn a_scale_is_a_ratio_of_distances() {
        let view = view(0.2, 0.2, true);
        let eye = eye(&view);
        let scale = |from: Vec2, to: Vec2| {
            let mut drag = HandleDrag::begin(&eye, &all(), Handle::Scale, MIDDLE + from).unwrap();
            let HandleMove::Scale(factor) = drag.to(&eye, MIDDLE + to) else { panic!("a scale") };
            factor
        };
        assert!((scale(Vec2::new(45.0, 0.0), Vec2::new(0.0, 90.0)) - 2.0).abs() < 1e-3);
        assert!(scale(Vec2::ZERO, Vec2::new(40.0, 0.0)) > 1.2);
        assert!(scale(Vec2::ZERO, Vec2::new(-40.0, 0.0)) < 0.8);
        assert_eq!(scale(Vec2::new(45.0, 0.0), Vec2::ZERO), 0.01);
    }
}
