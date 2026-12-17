//! Pose mode's gizmo on the selected joint, in the model's axes (x forward
//! red, y left green, z up blue) or the joint's own. To move it: an arrow per axis to drag the
//! joint along that axis alone, and a square per plane between two of them
//! to drag it within that plane; the joint itself still drags across the
//! plane facing the camera. To rotate it: a ring per axis, round which a
//! drag turns the joint about that axis. To scale it: a circle flat to the
//! screen, which a drag outward grows and inward shrinks.

use crate::app::model_preview::viewport::camera::PreviewCamera;
use crate::app::model_preview::pose::{Axes, Lock};
use super::screen::{point_segment_distance, polygon_area_twice};
use eframe::egui::{self, Color32, Pos2, Shape, Stroke, Vec2};

/// Where the pointer at `pointer` picks under `lock` for a joint that began
/// at `anchor`: [`Lock::target`] along the camera's sight, or none where that
/// point lies at or behind the eye's near plane. In perspective, past a
/// plane's horizon or an axis's vanishing point the sight meets them only
/// behind the camera, and following that point would drag the joint the
/// wrong way; the joint waits instead, as it does edge on.
pub(super) fn locked_target(
    camera: &PreviewCamera,
    lock: Lock,
    anchor: [f32; 3],
    pointer: Pos2,
    axes: &Axes,
) -> Option<[f32; 3]> {
    let (origin, direction) = camera.ray(pointer);
    lock.target(anchor, origin, direction, axes)
        .filter(|point| camera.project(*point).in_front)
}

/// How long an arrow is on screen, in points, whatever the zoom.
const ARROW: f32 = 70.0;
/// Where along an arrow its hit area begins, as a share of its length: the
/// joint's own dot is nearer.
const ARROW_FROM: f32 = 0.22;
/// How near an arrow, in points, a press takes it.
const ARROW_PICK: f32 = 6.0;
/// A plane square's corners, as shares of an arrow's length along each of
/// its two axes.
const SQUARE: [f32; 2] = [0.25, 0.45];

/// Each axis's colour: x red, y green, z blue.
const AXIS_COLORS: [Color32; 3] = [
    Color32::from_rgb(225, 70, 70),
    Color32::from_rgb(90, 195, 90),
    Color32::from_rgb(80, 130, 235),
];
/// A handle under the pointer or in use.
const LIT: Color32 = Color32::from_rgb(255, 215, 80);

/// The gizmo as it lies on screen.
pub(super) struct PoseGizmo {
    center: Pos2,
    /// Each axis arrow's tip.
    tips: [Pos2; 3],
    /// Each plane square's corners, by the axis square to the plane.
    squares: [[Pos2; 4]; 3],
}

impl PoseGizmo {
    /// The gizmo at `joint` along `axes`, seen through `camera`; none where
    /// the joint is behind the eye.
    pub(super) fn at(camera: &PreviewCamera, joint: [f32; 3], axes: &Axes) -> Option<Self> {
        let projected = camera.project(joint);
        if !projected.in_front {
            return None;
        }
        let per_unit = camera.points_per_unit(joint);
        if per_unit <= 1e-6 {
            return None;
        }
        let length = ARROW / per_unit;
        // A handle point behind the eye projects far off screen, so its
        // lines would streak across the view and catch stray presses: the
        // gizmo is left out until the eye backs away, as error shapes are.
        let behind = std::cell::Cell::new(false);
        let along = |along_axes: &[(usize, f32)]| {
            let mut point = joint;
            for &(axis, share) in along_axes {
                for (coordinate, unit) in point.iter_mut().zip(axes[axis]) {
                    *coordinate += length * share * unit;
                }
            }
            let projected = camera.project(point);
            behind.set(behind.get() || !projected.in_front);
            projected.pos
        };
        let tips = [0, 1, 2].map(|axis| along(&[(axis, 1.0)]));
        let squares = [0, 1, 2].map(|normal| {
            let (a, b) = ((normal + 1) % 3, (normal + 2) % 3);
            let [near, far] = SQUARE;
            [
                along(&[(a, near), (b, near)]),
                along(&[(a, far), (b, near)]),
                along(&[(a, far), (b, far)]),
                along(&[(a, near), (b, far)]),
            ]
        });
        if behind.get() {
            return None;
        }
        Some(Self {
            center: projected.pos,
            tips,
            squares,
        })
    }

    /// The handle under `pointer`: a plane square first, as they lie
    /// between the arrows, then the nearest arrow.
    ///
    /// A press on the joint's own dot is none of them, whatever lies there:
    /// an arrow pointing near the eye is foreshortened until its hit area
    /// covers the dot, and taking it would lock the drag almost along the
    /// line of sight.
    pub(super) fn hit(&self, pointer: Pos2) -> Option<Lock> {
        if pointer.distance(self.center) <= super::POSE_PICK_DISTANCE {
            return None;
        }
        // Squares are painted in order, the later on top: the topmost one
        // under the pointer is the one a press takes.
        if let Some(normal) = (0..3)
            .rev()
            .find(|&normal| self.shown(normal) && inside(&self.squares[normal], pointer))
        {
            return Some(Lock::Plane(normal));
        }
        (0..3)
            .map(|axis| {
                let start = self.center + (self.tips[axis] - self.center) * ARROW_FROM;
                (axis, point_segment_distance(pointer, start, self.tips[axis]))
            })
            .filter(|&(_, distance)| distance <= ARROW_PICK)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(axis, _)| Lock::Axis(axis))
    }

    /// Paint it, `lit` the handle under the pointer or in use.
    pub(super) fn draw(&self, painter: &egui::Painter, lit: Option<Lock>) {
        for normal in (0..3).filter(|&normal| self.shown(normal)) {
            let color = if lit == Some(Lock::Plane(normal)) {
                LIT
            } else {
                // A plane takes the colour of the axis square to it.
                AXIS_COLORS[normal]
            };
            painter.add(Shape::convex_polygon(
                self.squares[normal].to_vec(),
                color.gamma_multiply(0.35),
                Stroke::new(1.0_f32, color),
            ));
        }
        for axis in 0..3 {
            let color = if lit == Some(Lock::Axis(axis)) {
                LIT
            } else {
                AXIS_COLORS[axis]
            };
            let tip = self.tips[axis];
            let span = tip - self.center;
            if span.length() < 1.0 {
                // Seen end on: a dot where the arrow points at the eye.
                painter.circle_filled(tip, 3.0, color);
                continue;
            }
            let start = self.center + span * ARROW_FROM;
            painter.line_segment(
                [start, tip],
                Stroke::new(3.0_f32, Color32::from_black_alpha(160)),
            );
            painter.line_segment([start, tip], Stroke::new(2.0_f32, color));
            let back = -span.normalized() * 9.0;
            let side = Vec2::new(-back.y, back.x) * 0.45;
            painter.add(Shape::convex_polygon(
                vec![tip, tip + back + side, tip + back - side],
                color,
                Stroke::new(1.0_f32, Color32::from_black_alpha(160)),
            ));
        }
    }
}

/// A plane square's least area on screen, in square points, to be drawn
/// and taken (face on it is about 200): seen nearer edge on it is a sliver,
/// whose outline's sharp corners egui mitres far out along the sliver, at
/// 3 square points clean across the picture.
const SQUARE_AREA: f32 = 40.0;

impl PoseGizmo {
    /// Whether the plane square to axis `normal` faces the eye enough to show.
    /// Its area on screen is the shoelace formula's, halved.
    fn shown(&self, normal: usize) -> bool {
        polygon_area_twice(&self.squares[normal]).abs() * 0.5 >= SQUARE_AREA
    }
}

/// A rotate ring's radius on screen, in points, whatever the zoom.
pub(super) const RING: f32 = 60.0;
/// Points round a ring, as it is drawn and taken.
const RING_POINTS: usize = 64;
/// How near a ring, in points, a press takes it.
const RING_PICK: f32 = 6.0;

/// The rotate gizmo as it lies on screen.
pub(super) struct PoseRings {
    /// Each axis's ring, its points in the order of a turn about the axis
    /// from the right hand (`cos t · u + sin t · v`, `u × v` the axis).
    rings: [Vec<Pos2>; 3],
    /// Whether each ring's point lies on the near half of its ring, which
    /// draws over the far half.
    near: [Vec<bool>; 3],
}

/// A ring taken by a press: its axis, and its way round on screen there.
pub(super) struct RingHit {
    pub(super) axis: usize,
    pub(super) tangent: Vec2,
}

impl PoseRings {
    /// The rings about `joint` along `axes`, seen through `camera`.
    pub(super) fn at(camera: &PreviewCamera, joint: [f32; 3], axes: &Axes) -> Option<Self> {
        if !camera.project(joint).in_front {
            return None;
        }
        let per_unit = camera.points_per_unit(joint);
        if per_unit <= 1e-6 {
            return None;
        }
        let radius = RING / per_unit;
        let eye = camera.ray(camera.project(joint).pos).1;
        // As the gizmo: a ring reaching behind the eye is left out.
        let behind = std::cell::Cell::new(false);
        let ring = |axis: usize| {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            (0..RING_POINTS)
                .map(|index| {
                    let t = std::f32::consts::TAU * index as f32 / RING_POINTS as f32;
                    let point: [f32; 3] = std::array::from_fn(|coordinate| {
                        joint[coordinate] + radius * (t.cos() * axes[u][coordinate] + t.sin() * axes[v][coordinate])
                    });
                    // Nearer the eye than the joint: on the near half.
                    let toward: f32 = (0..3)
                        .map(|axis| (point[axis] - joint[axis]) * eye[axis])
                        .sum();
                    let projected = camera.project(point);
                    behind.set(behind.get() || !projected.in_front);
                    (projected.pos, toward <= 0.0)
                })
                .unzip::<_, _, Vec<Pos2>, Vec<bool>>()
        };
        let [x, y, z] = [ring(0), ring(1), ring(2)];
        if behind.get() {
            return None;
        }
        Some(Self {
            rings: [x.0, y.0, z.0],
            near: [x.1, y.1, z.1],
        })
    }

    /// The ring under `pointer`, the nearest, and its way round there.
    pub(super) fn hit(&self, pointer: Pos2) -> Option<RingHit> {
        let mut best: Option<(f32, usize, Vec2)> = None;
        for (axis, ring) in self.rings.iter().enumerate() {
            for index in 0..ring.len() {
                let (a, b) = (ring[index], ring[(index + 1) % ring.len()]);
                let distance = point_segment_distance(pointer, a, b);
                if distance <= RING_PICK && best.is_none_or(|(closest, _, _)| distance < closest) {
                    let way = b - a;
                    if way.length() > 1e-3 {
                        best = Some((distance, axis, way.normalized()));
                    }
                }
            }
        }
        best.map(|(_, axis, tangent)| RingHit { axis, tangent })
    }

    /// Paint them, `lit` the ring under the pointer or in use: the far
    /// halves faint beneath, the near halves over them.
    pub(super) fn draw(&self, painter: &egui::Painter, lit: Option<usize>) {
        for near in [false, true] {
            for (axis, ring) in self.rings.iter().enumerate() {
                let color = if lit == Some(axis) {
                    LIT
                } else {
                    AXIS_COLORS[axis]
                };
                let color = if near {
                    color
                } else {
                    color.gamma_multiply(0.35)
                };
                for index in 0..ring.len() {
                    if segment_on_near_half(&self.near[axis], index) != near {
                        continue;
                    }
                    let next = (index + 1) % ring.len();
                    painter.line_segment([ring[index], ring[next]], Stroke::new(2.0_f32, color));
                }
            }
        }
    }
}

/// The scale circle's radius on screen, in points, whatever the zoom:
/// inside the rotate rings', so the two never sit on each other.
pub(super) const SCALE_CIRCLE: f32 = 45.0;
/// The scale circle's colour, apart from the axes', as it scales on none.
const SCALE_COLOR: Color32 = Color32::from_rgb(225, 225, 225);

/// The scale gizmo as it lies on screen: a circle round the joint, flat to
/// the screen, as the scale is the same along every axis.
pub(super) struct PoseScale {
    pub(super) centre: Pos2,
}

impl PoseScale {
    /// The circle about `joint`, seen through `camera`.
    pub(super) fn at(camera: &PreviewCamera, joint: [f32; 3]) -> Option<Self> {
        let projected = camera.project(joint);
        projected.in_front.then_some(Self { centre: projected.pos })
    }

    /// Whether `pointer` takes the circle.
    pub(super) fn hit(&self, pointer: Pos2) -> bool {
        ((pointer - self.centre).length() - SCALE_CIRCLE).abs() <= RING_PICK
    }

    /// Paint it, `lit` while under the pointer or in use, and beside it the
    /// joint's scale while it is scaled.
    pub(super) fn draw(&self, painter: &egui::Painter, lit: bool, scale: f32) {
        let color = if lit { LIT } else { SCALE_COLOR };
        painter.circle_stroke(self.centre, SCALE_CIRCLE, Stroke::new(2.0_f32, color));
        if lit || (scale - 1.0).abs() >= 1e-4 {
            painter.text(
                self.centre + Vec2::new(SCALE_CIRCLE * 0.75, -SCALE_CIRCLE * 0.75),
                egui::Align2::LEFT_BOTTOM,
                format!("×{scale:.2}"),
                egui::FontId::proportional(13.0),
                color,
            );
        }
    }
}

/// Whether `point` lies in the convex quad `corners`, either winding.
fn inside(corners: &[Pos2; 4], point: Pos2) -> bool {
    let side = |a: Pos2, b: Pos2| (b - a).x * (point - a).y - (b - a).y * (point - a).x;
    // Not `screen::point_in_polygon`: its even-odd rule differs on the
    // edges, where this takes the point.
    let sides: [f32; 4] = std::array::from_fn(|index| side(corners[index], corners[(index + 1) % 4]));
    sides.iter().all(|&value| value >= 0.0) || sides.iter().all(|&value| value <= 0.0)
}

/// Whether a ring's segment from point `index` to the next draws in the
/// near pass: where either end is near, so the two segments where the ring
/// crosses between its halves are drawn rather than left as gaps.
fn segment_on_near_half(near: &[bool], index: usize) -> bool {
    let next = (index + 1) % near.len().max(1);
    near.get(index).copied().unwrap_or(false) || near.get(next).copied().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In perspective, a pointer past the plane's horizon picks nothing
    /// rather than a point behind the eye; the other side of the horizon, and
    /// any pointer orthographically, picks a point.
    #[test]
    fn a_plane_lock_past_the_horizon_picks_nothing_behind_the_eye() {
        let camera = |perspective: bool| PreviewCamera(blam_sim::camera::orbiting_camera::OrbitingCamera {
            viewport: crate::app::model_preview::viewport::camera::viewport_of(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0))),
            center: [0.0; 3],
            radius: 3.0,
            depth_radius: 4.0,
            yaw: 0.0,
            pitch: 0.1,
            scale: 1.0,
            perspective,
        });
        let axes = crate::app::model_preview::pose::GLOBAL_AXES;
        let pick = |perspective: bool, y: f32| {
            locked_target(&camera(perspective), Lock::Plane(2), [0.0; 3], Pos2::new(100.0, y), &axes)
        };
        // A slight pitch puts the xy plane's horizon just off centre: one
        // edge of the view looks above it and the other below.
        let (top, bottom) = (pick(true, 0.0), pick(true, 200.0));
        assert!(top.is_some() != bottom.is_some(), "top {top:?}, bottom {bottom:?}");
        assert!(pick(false, 0.0).is_some() && pick(false, 200.0).is_some());
    }

    fn gizmo() -> PoseGizmo {
        // Seen straight on: x across to the right, z up, y away from the eye.
        let center = Pos2::new(100.0, 100.0);
        PoseGizmo {
            center,
            tips: [
                Pos2::new(170.0, 100.0),
                Pos2::new(130.0, 80.0),
                Pos2::new(100.0, 30.0),
            ],
            squares: [
                [
                    Pos2::new(107.0, 95.0),
                    Pos2::new(113.0, 91.0),
                    Pos2::new(113.0, 77.0),
                    Pos2::new(107.0, 81.0),
                ],
                [
                    Pos2::new(117.0, 82.0),
                    Pos2::new(117.0, 68.0),
                    Pos2::new(131.0, 68.0),
                    Pos2::new(131.0, 82.0),
                ],
                [
                    Pos2::new(117.0, 95.0),
                    Pos2::new(131.0, 95.0),
                    Pos2::new(137.0, 91.0),
                    Pos2::new(123.0, 91.0),
                ],
            ],
        }
    }

    /// `at` lays each plane square out from the tips of the two axes in its
    /// plane, at the squares' shares and in the corner order `inside` and
    /// `area` walk. Orthographic, so the projection keeps those shares.
    #[test]
    fn each_plane_square_lies_between_its_two_axes_tips_at_the_squares_shares() {
        let camera = PreviewCamera(blam_sim::camera::orbiting_camera::OrbitingCamera {
            viewport: crate::app::model_preview::viewport::camera::viewport_of(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0))),
            center: [0.0; 3],
            radius: 3.0,
            depth_radius: 4.0,
            yaw: 0.3,
            pitch: 0.2,
            scale: 1.0,
            perspective: false,
        });
        let gizmo = PoseGizmo::at(&camera, [0.0; 3], &crate::app::model_preview::pose::GLOBAL_AXES)
            .expect("the joint is in view");
        let [near, far] = SQUARE;
        for normal in 0..3 {
            let (a, b) = ((normal + 1) % 3, (normal + 2) % 3);
            let share = |along_a: f32, along_b: f32| {
                gizmo.center + (gizmo.tips[a] - gizmo.center) * along_a + (gizmo.tips[b] - gizmo.center) * along_b
            };
            let expected = [share(near, near), share(far, near), share(far, far), share(near, far)];
            for (corner, wanted) in gizmo.squares[normal].iter().zip(expected) {
                assert!(corner.distance(wanted) < 0.01, "square {normal}: {corner:?} for {wanted:?}");
            }
        }
    }

    /// `PoseRings::at` splits each ring into one near run and one far run,
    /// half each, and turns each ring right-handed about its axis: seen
    /// from the side an axis points to, its ring runs anticlockwise.
    #[test]
    fn each_ring_has_one_near_half_and_turns_right_handed_about_its_axis() {
        let camera = PreviewCamera(blam_sim::camera::orbiting_camera::OrbitingCamera {
            viewport: crate::app::model_preview::viewport::camera::viewport_of(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0))),
            center: [0.0; 3],
            radius: 3.0,
            depth_radius: 4.0,
            yaw: 0.5,
            pitch: 0.4,
            scale: 1.0,
            perspective: false,
        });
        let axes = crate::app::model_preview::pose::GLOBAL_AXES;
        let rings = PoseRings::at(&camera, [0.0; 3], &axes).expect("the joint is in view");
        let eye = camera.ray(camera.project([0.0; 3]).pos).1;
        for axis in 0..3 {
            let near = &rings.near[axis];
            let count = near.iter().filter(|&&on| on).count();
            assert!(
                (RING_POINTS / 2 - 1..=RING_POINTS / 2 + 1).contains(&count),
                "ring {axis}: {count} of {RING_POINTS} points near"
            );
            let changes = (0..near.len())
                .filter(|&index| near[index] != near[(index + 1) % near.len()])
                .count();
            assert_eq!(changes, 2, "ring {axis}: the near points are one run");

            // Signed area with y down the screen: negative for a ring that
            // runs anticlockwise as seen.
            let ring = &rings.rings[axis];
            let twice: f32 = (0..ring.len())
                .map(|index| {
                    let (a, b) = (ring[index], ring[(index + 1) % ring.len()]);
                    a.x * b.y - b.x * a.y
                })
                .sum();
            // The axis against the view direction points at the eye.
            let facing: f32 = (0..3).map(|coordinate| axes[axis][coordinate] * eye[coordinate]).sum();
            if facing.abs() > 0.2 {
                assert!(
                    twice * facing > 0.0,
                    "ring {axis} winds the wrong way: area {twice}, facing {facing}"
                );
            }
        }
    }

    #[test]
    fn every_segment_of_a_ring_draws_in_one_pass_or_the_other() {
        let near = [false, false, true, true, false];
        let passes: Vec<bool> = (0..near.len()).map(|index| segment_on_near_half(&near, index)).collect();
        // 1-2 and 3-4 cross between the halves and draw with the near half.
        assert_eq!(passes, [false, true, true, true, false]);
    }

    /// A press on an arrow takes its axis, on a square its plane, and near
    /// the joint's own dot neither.
    #[test]
    fn a_press_takes_the_handle_under_it() {
        let gizmo = gizmo();
        assert_eq!(gizmo.hit(Pos2::new(160.0, 102.0)), Some(Lock::Axis(0)));
        assert_eq!(gizmo.hit(Pos2::new(101.0, 50.0)), Some(Lock::Axis(2)));
        assert_eq!(gizmo.hit(Pos2::new(124.0, 75.0)), Some(Lock::Plane(1)));
        assert_eq!(
            gizmo.hit(Pos2::new(101.0, 99.0)),
            None,
            "the joint's own dot drags freely"
        );
        assert_eq!(gizmo.hit(Pos2::new(60.0, 160.0)), None);
    }

    /// An arrow pointing almost at the eye is a few points long, and its
    /// hit area reaches the joint's dot; a press there still drags freely.
    #[test]
    fn a_foreshortened_arrow_does_not_take_the_joints_own_dot() {
        let mut gizmo = gizmo();
        gizmo.tips[1] = gizmo.center + Vec2::new(9.0, 2.0);
        assert_eq!(gizmo.hit(gizmo.center + Vec2::new(1.0, 0.0)), None);
    }

    /// Where two squares overlap, a press takes the one painted on top.
    #[test]
    fn overlapping_squares_give_the_press_to_the_one_on_top() {
        let mut gizmo = gizmo();
        gizmo.squares[1] = gizmo.squares[2];
        let inside_both = Pos2::new(124.0, 93.0);
        assert_eq!(gizmo.hit(inside_both), Some(Lock::Plane(2)));
    }

    /// A plane seen edge on is neither drawn nor taken: its square has
    /// collapsed to a sliver.
    #[test]
    fn a_plane_seen_edge_on_is_left_out() {
        let mut gizmo = gizmo();
        assert!(gizmo.shown(1));
        // Clear of the arrows, so only the square could take a press there.
        gizmo.squares[1] = [
            Pos2::new(117.0, 60.0),
            Pos2::new(131.0, 60.2),
            Pos2::new(131.0, 60.4),
            Pos2::new(117.0, 60.2),
        ];
        assert!(!gizmo.shown(1));
        assert_eq!(gizmo.hit(Pos2::new(124.0, 60.2)), None);
    }

    /// A press on a ring takes its axis and the ring's way round there.
    #[test]
    fn a_press_takes_the_ring_under_it() {
        // Seen down z: the z ring a circle, x and y edge on.
        let circle: Vec<Pos2> = (0..RING_POINTS)
            .map(|index| {
                let t = std::f32::consts::TAU * index as f32 / RING_POINTS as f32;
                Pos2::new(100.0 + 60.0 * t.cos(), 100.0 - 60.0 * t.sin())
            })
            .collect();
        let line = |vertical: bool| -> Vec<Pos2> {
            (0..RING_POINTS)
                .map(|index| {
                    let t = std::f32::consts::TAU * index as f32 / RING_POINTS as f32;
                    if vertical {
                        Pos2::new(100.0, 100.0 - 60.0 * t.sin())
                    } else {
                        Pos2::new(100.0 + 60.0 * t.cos(), 100.0)
                    }
                })
                .collect()
        };
        let rings = PoseRings {
            rings: [line(true), line(false), circle],
            near: [
                vec![true; RING_POINTS],
                vec![true; RING_POINTS],
                vec![true; RING_POINTS],
            ],
        };
        // At 45° round, clear of the edge-on rings.
        let hit = rings.hit(Pos2::new(142.4, 57.6)).expect("on the z ring");
        assert_eq!(hit.axis, 2);
        assert!(
            hit.tangent.x < -0.6 && hit.tangent.y < -0.6,
            "anticlockwise on screen there: up and left {:?}",
            hit.tangent
        );
        assert!(
            rings.hit(Pos2::new(130.0, 130.0)).is_none(),
            "inside, clear of every ring"
        );
    }
}
