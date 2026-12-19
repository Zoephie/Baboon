//! The HUD Preview's Edit mode: what dragging a widget, a widget group or
//! a widget's origin writes to its placement.
//!
//! A placement hangs a widget from a point (its anchor, or its group's
//! point when its anchor is `parent`) by its `origin offset`, scaled by
//! its group's `widget scale` when it hangs from its group, and squashed
//! toward the motion sensor on the tilted 3D motion sensor
//! (`layout::widget_transform`). A drag works backwards from where the
//! pointer is on the virtual screen to the offset (and origin, and anchor)
//! that puts it there.

use super::layout::{Affine, anchor_point, scale_of, tilt_of};
use blam_sim::interface::chud::chud_definitions::Placement;
use blam_sim::interface::chud::chud_globals_definitions::Curvature;
use blam_tags::math::RealPoint2d;

/// Something a dragged widget or group can line up with, on one axis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlignTarget {
    /// 0 lines up across (a vertical line), 1 down (a horizontal one).
    pub(crate) axis: usize,
    /// Where on that axis, in virtual pixels.
    pub(crate) at: f32,
    /// How far it reaches along the other axis, for its guide.
    pub(crate) span: [f32; 2],
    /// The widget it belongs to (its group and place there), if any.
    pub(crate) widget: Option<(usize, usize)>,
}

/// A line showing what a drag has lined up with what.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Guide {
    pub(crate) axis: usize,
    pub(crate) at: f32,
    /// From and to along the other axis, round both it and the dragged.
    pub(crate) span: [f32; 2],
    /// The widget it lined up with, outlined with it.
    pub(crate) widget: Option<(usize, usize)>,
}

/// What a drag moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragKind {
    /// A widget, by its offset.
    Widget,
    /// A widget group, by its own placement's offset.
    Group,
    /// A widget's origin: its pivot moves and the widget stays put.
    Origin,
}

/// The point a placement hangs from, before the motion sensor's tilt, and
/// what an offset of 1 moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hang {
    pub(crate) base: [f32; 2],
    pub(crate) reach: [f32; 2],
    /// The tilt its anchor lays it on (the 3D motion sensor's, ODST's
    /// directional damage), as `tilt_of` gives it.
    pub(crate) tilt: Option<[f32; 2]>,
}

impl Hang {
    /// Hung from the screen's anchor `name` itself.
    pub(crate) fn anchor(name: &str, curvature: &Curvature) -> Self {
        Self { base: anchor_point(name, curvature), reach: [1.0, 1.0], tilt: tilt_of(name, curvature) }
    }

    /// What a widget anchored to `parent` hangs from: its group's point,
    /// at its group's scale, or the screen's top left without one.
    pub(crate) fn group(group: Option<&Placement>, curvature: &Curvature) -> Self {
        match group {
            Some(group) => {
                let anchor = anchor_point(&group.anchor, curvature);
                Self {
                    base: [anchor[0] + group.offset[0], anchor[1] + group.offset[1]],
                    reach: scale_of(group),
                    tilt: tilt_of(&group.anchor, curvature),
                }
            }
            None => Self { base: [0.0, 0.0], reach: [1.0, 1.0], tilt: None },
        }
    }

    /// Where `offset` puts the point on the virtual screen.
    pub(crate) fn place(&self, offset: [f32; 2]) -> [f32; 2] {
        let point = [self.base[0] + offset[0] * self.reach[0], self.base[1] + offset[1] * self.reach[1]];
        squash(point, self.tilt)
    }

    /// The offset that puts the point at `point` on the virtual screen.
    pub(crate) fn offset_to(&self, point: [f32; 2]) -> [f32; 2] {
        let point = unsquash(point, self.tilt);
        std::array::from_fn(|axis| (point[axis] - self.base[axis]) / nonzero(self.reach[axis]))
    }
}

fn nonzero(value: f32) -> f32 {
    if value.abs() < 1e-6 { 1.0 } else { value }
}

fn squash(point: [f32; 2], tilt: Option<[f32; 2]>) -> [f32; 2] {
    match tilt {
        Some([origin, squash]) => [point[0], origin + (point[1] - origin) * squash],
        None => point,
    }
}

fn unsquash(point: [f32; 2], tilt: Option<[f32; 2]>) -> [f32; 2] {
    match tilt {
        Some([origin, squash]) => [point[0], origin + (point[1] - origin) / nonzero(squash)],
        None => point,
    }
}

/// A drag under way.
#[derive(Debug, Clone)]
pub(crate) struct Drag {
    pub(crate) kind: DragKind,
    pub(crate) collection: usize,
    /// The widget, for widget and origin drags.
    pub(crate) widget: Option<usize>,
    /// The placement as the drag found it.
    pub(crate) start: Placement,
    /// Where the pointer started, on the virtual screen.
    pub(crate) from: [f32; 2],
    /// Where its origin was, on the virtual screen.
    pub(crate) point: [f32; 2],
    /// What it hangs from now.
    pub(crate) hang: Hang,
    /// A widget's group point, which it can be dropped back onto.
    pub(crate) group: Option<Hang>,
    /// An origin drag's sprite as it lies, and how far its origin reaches
    /// across it (`LaidOut::share`).
    pub(crate) sprite: Option<(Affine, [f32; 2])>,
    /// It draws without the curvature.
    pub(crate) flat: bool,
    /// The anchor it would join if let go now: `parent` for its group.
    pub(crate) snap: Option<&'static str>,
    /// Ctrl is held: no anchor to join, and an origin goes exactly where
    /// it is put, caught nowhere.
    pub(crate) free: bool,
    /// Shift is held: only the axis it has moved further along changes, in
    /// the tag's own terms (the bent screen's level isn't the HUD's).
    pub(crate) lock: bool,
    /// The grid's spacing, in virtual pixels, while it shows and Ctrl is
    /// not held: a widget or group lands with its origin on its lines.
    pub(crate) grid: Option<f32>,
    /// Its box on the virtual screen where the drag began (its widgets'
    /// sprites, every mirrored copy), whose edges and centre line up.
    pub(crate) bounds: Option<[[f32; 2]; 2]>,
    /// What it can line up with.
    pub(crate) targets: Vec<AlignTarget>,
    /// The axes it lined up on last, which the grid leaves be.
    pub(crate) aligned: [bool; 2],
}

impl Drag {
    /// The placement the pointer at `pointer` on the virtual screen gives.
    /// An origin drag can be given the point of its sprite (0 to 1 across)
    /// under the pointer as `on_sprite`, found on the bent screen as drawn,
    /// so a level drag on screen stays level along the sprite.
    /// Lines the dragged widget or group up: where the pointer at `pointer`
    /// would take it, each axis on its own, its edges, centre or origin
    /// within `catch` virtual pixels of a target go onto it, the nearest
    /// first. Returns the pointer moved to suit, and a guide for each axis
    /// that lined up. `keep` is an axis Shift holds still, which lines up
    /// with nothing.
    pub(crate) fn align(&mut self, pointer: [f32; 2], catch: f32, keep: Option<usize>) -> ([f32; 2], Vec<Guide>) {
        self.aligned = [false, false];
        let Some(bounds) = self.bounds.filter(|_| self.kind != DragKind::Origin && !self.free) else {
            return (pointer, Vec::new());
        };
        let delta = [pointer[0] - self.from[0], pointer[1] - self.from[1]];
        let mut shift = [0.0_f32; 2];
        let mut caught: [Option<&AlignTarget>; 2] = [None, None];
        for axis in 0..2 {
            if keep == Some(axis) {
                continue;
            }
            let features = [bounds[0][axis], (bounds[0][axis] + bounds[1][axis]) * 0.5, bounds[1][axis], self.point[axis]];
            let mut best: Option<(f32, &AlignTarget)> = None;
            for target in self.targets.iter().filter(|target| target.axis == axis) {
                for at in features {
                    let miss = target.at - (at + delta[axis]);
                    // Targets at the same place go to the first: the screen's
                    // centre and the HUD area's edges come before widgets.
                    if miss.abs() <= catch && best.is_none_or(|(least, ..)| miss.abs() < least.abs() - 0.25) {
                        best = Some((miss, target));
                    }
                }
            }
            if let Some((miss, target)) = best {
                shift[axis] = miss;
                caught[axis] = Some(target);
            }
        }
        let mut guides = Vec::new();
        for axis in 0..2 {
            let Some(target) = caught[axis] else {
                continue;
            };
            self.aligned[axis] = true;
            let other = 1 - axis;
            let moved = [bounds[0][other] + delta[other] + shift[other], bounds[1][other] + delta[other] + shift[other]];
            guides.push(Guide {
                axis,
                at: target.at,
                span: [moved[0].min(target.span[0]), moved[1].max(target.span[1])],
                widget: target.widget,
            });
        }
        ([pointer[0] + shift[0], pointer[1] + shift[1]], guides)
    }

    pub(crate) fn placement(&self, pointer: [f32; 2], on_sprite: Option<[f32; 2]>, curvature: &Curvature) -> Placement {
        let delta = [pointer[0] - self.from[0], pointer[1] - self.from[1]];
        let moved = [self.point[0] + delta[0], self.point[1] + delta[1]];
        let mut placement = self.start.clone();
        match self.kind {
            DragKind::Widget | DragKind::Group => {
                // On the grid, its origin goes to the nearest line on each
                // axis, counted out from the screen's middle as the grid is.
                let moved: [f32; 2] = match self.grid {
                    Some(spacing) => std::array::from_fn(|axis| {
                        if self.aligned[axis] {
                            return moved[axis];
                        }
                        let middle = curvature.virtual_size[axis] * 0.5;
                        middle + ((moved[axis] - middle) / spacing).round() * spacing
                    }),
                    None => moved,
                };
                // Whatever its animation slides it by, it keeps.
                let slide = {
                    let rest = self.hang.place(self.start.offset.to_array());
                    [self.point[0] - rest[0], self.point[1] - rest[1]]
                };
                let at = [moved[0] - slide[0], moved[1] - slide[1]];
                let hang = match self.snap {
                    Some("parent") => self.group.unwrap_or(self.hang),
                    Some(name) => Hang::anchor(name, curvature),
                    None => self.hang,
                };
                if let Some(name) = self.snap {
                    name.clone_into(&mut placement.anchor);
                }
                placement.offset = round(hang.offset_to(at), 1.0).into();
            }
            DragKind::Origin => {
                let Some((sprite, share)) = self.sprite else {
                    return placement;
                };
                let Some(pivot) = on_sprite.or_else(|| sprite.invert(moved.into(), 1e-6).map(RealPoint2d::to_array)) else {
                    return placement;
                };
                // Within a few virtual pixels of where it was on an axis, it
                // stays there (a level drag along a thin, bent sprite leaves
                // its height alone); else near an edge, the middle or a
                // quarter, it catches there.
                let spans = [sprite.across.length(), sprite.down.length()];
                placement.origin = std::array::from_fn::<f32, 2, _>(|axis| {
                    let origin = (pivot[axis] - 0.5) / (0.5 * nonzero(share[axis]));
                    let near = |to: f32| {
                        let miss = (origin - to).abs();
                        miss < ORIGIN_CATCH || miss * 0.5 * share[axis] * spans[axis] < ORIGIN_CATCH_PIXELS
                    };
                    let caught = (origin * 2.0).round() / 2.0;
                    if self.free {
                        (origin * 100.0).round() / 100.0
                    } else if near(self.start.origin[axis]) {
                        self.start.origin[axis]
                    } else if near(caught) {
                        caught
                    } else {
                        (origin * 100.0).round() / 100.0
                    }
                })
                .into();
                // Where that origin is, so the sprite stays put: to a tenth
                // of a unit, where a move's offset is whole, or the sprite
                // would jump by up to half a unit as its origin moved.
                let local: [f32; 2] = std::array::from_fn(|axis| 0.5 + placement.origin[axis] * 0.5 * share[axis]);
                let moved = sprite.apply(local.into());
                let offset = self.hang.offset_to(moved.to_array());
                let rest = self.hang.offset_to(self.point);
                placement.offset =
                    round(std::array::from_fn(|axis| self.start.offset[axis] + offset[axis] - rest[axis]), 10.0).into();
            }
        }
        if self.lock {
            let keep = |now: [f32; 2], was: [f32; 2]| {
                if (now[0] - was[0]).abs() >= (now[1] - was[1]).abs() { [now[0], was[1]] } else { [was[0], now[1]] }
            };
            match self.kind {
                DragKind::Origin => {
                    // The origin keeps to its axis, and the offset follows
                    // it so the sprite stays put.
                    let origin = keep(placement.origin.to_array(), self.start.origin.to_array());
                    if origin != placement.origin.to_array()
                        && let Some((sprite, share)) = self.sprite
                    {
                        placement.origin = origin.into();
                        let local: [f32; 2] = std::array::from_fn(|axis| 0.5 + origin[axis] * 0.5 * share[axis]);
                        let at = sprite.apply(local.into());
                        let offset = self.hang.offset_to(at.to_array());
                        let rest = self.hang.offset_to(self.point);
                        placement.offset =
                            round(std::array::from_fn(|axis| self.start.offset[axis] + offset[axis] - rest[axis]), 10.0).into();
                    }
                }
                _ => placement.offset = keep(placement.offset.to_array(), self.start.offset.to_array()).into(),
            }
        }
        placement
    }
}

/// How near an origin has to come to an edge, the middle or a quarter of
/// its sprite (a multiple of 0.5) to catch there.
const ORIGIN_CATCH: f32 = 0.06;
const ORIGIN_CATCH_PIXELS: f32 = 4.0;

/// `point` to the nearest `1 / steps`.
fn round(point: [f32; 2], steps: f32) -> [f32; 2] {
    point.map(|value| (value * steps).round() / steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::interface::chud::chud_layout::{Extent, Pose, widget_transform};
    use blam_sim::interface::chud::chud_definitions::ScreenModes;

    fn curvature() -> Curvature {
        let mut curvature = Curvature::flat();
        curvature.virtual_size = [1280.0, 720.0].into();
        curvature.sensor_origin = [200.0, 600.0].into();
        curvature
    }

    fn placement(anchor: &str, origin: [f32; 2], offset: [f32; 2]) -> Placement {
        Placement {
            modes: ScreenModes::NONE,
            anchor: anchor.to_owned(),
            origin: origin.into(),
            offset: offset.into(),
            scale: [0.0, 0.0].into(),
            index: 0,
            templated: false,
            write: None,
        }
    }

    fn drag(kind: DragKind, start: Placement, hang: Hang, point: [f32; 2]) -> Drag {
        Drag {
            kind,
            collection: 0,
            widget: Some(0),
            start,
            from: [0.0, 0.0],
            point,
            hang,
            group: None,
            sprite: None,
            flat: true,
            snap: None,
            free: false,
            lock: false,
            grid: None,
            bounds: None,
            targets: Vec::new(),
            aligned: [false, false],
        }
    }

    #[test]
    fn a_widget_follows_the_pointer_through_its_groups_scale() {
        let curvature = curvature();
        let group = placement("top left", [0.0, 0.0], [100.0, 50.0]);
        let group = Placement { scale: [2.0, 0.5].into(), ..group };
        let hang = Hang::group(Some(&group), &curvature);
        let start = placement("parent", [0.0, 0.0], [10.0, 10.0]);
        let point = hang.place(start.offset.to_array());
        let moved = drag(DragKind::Widget, start, hang, point).placement([40.0, 20.0], None, &curvature);
        assert_eq!(moved.offset.to_array(), [30.0, 50.0]);
        assert_eq!(hang.place(moved.offset.to_array()), [point[0] + 40.0, point[1] + 20.0]);
    }

    #[test]
    fn the_motion_sensors_tilt_is_undone_for_its_offset() {
        let mut curvature = curvature();
        curvature.sensor_squash = 0.5;
        let hang = Hang::anchor("motion sensor", &curvature);
        let start = placement("motion sensor", [0.0, 0.0], [0.0, -100.0]);
        let point = hang.place(start.offset.to_array());
        assert_eq!(point, [200.0, 550.0]);
        let moved = drag(DragKind::Widget, start, hang, point).placement([0.0, -10.0], None, &curvature);
        assert_eq!(moved.offset.to_array(), [0.0, -120.0]);
    }

    #[test]
    fn dropped_on_another_anchor_it_stays_where_it_was_let_go() {
        let curvature = curvature();
        let hang = Hang::anchor("top left", &curvature);
        let start = placement("top left", [0.0, 0.0], [20.0, 20.0]);
        let mut moving = drag(DragKind::Widget, start, hang, [20.0, 20.0]);
        moving.snap = Some("center");
        let moved = moving.placement([600.0, 330.0], None, &curvature);
        assert_eq!(moved.anchor, "center");
        assert_eq!(moved.offset.to_array(), [-20.0, -10.0]);
    }

    #[test]
    fn on_the_grid_a_widget_lands_on_its_lines_unless_placed_freely() {
        let mut curvature = curvature();
        curvature.sensor_squash = 0.5;
        // A widget on the tilted motion sensor lands on a line as drawn,
        // whatever offset that takes.
        let hang = Hang::anchor("motion sensor", &curvature);
        let start = placement("motion sensor", [0.0, 0.0], [0.0, 0.0]);
        let point = hang.place(start.offset.to_array());
        let mut moving = drag(DragKind::Widget, start, hang, point);
        moving.grid = Some(20.0);
        let moved = moving.placement([33.0, -27.0], None, &curvature);
        let at = hang.place(moved.offset.to_array());
        let middle = curvature.virtual_size.to_array().map(|side| side * 0.5);
        for axis in 0..2 {
            assert_eq!((at[axis] - middle[axis]) % 20.0, 0.0, "axis {axis} at {at:?}");
        }
        // With Ctrl held there is no grid, and it goes where it is put.
        moving.grid = None;
        assert_eq!(moving.placement([33.0, -27.0], None, &curvature).offset.to_array(), [33.0, -54.0]);
    }

    #[test]
    fn a_dragged_widget_lines_up_by_its_edges_centre_or_origin() {
        let start = placement("top left", [0.0, 0.0], [100.0, 100.0]);
        let mut moving = drag(DragKind::Widget, start, Hang::anchor("top left", &curvature()), [100.0, 100.0]);
        // A 40 by 20 box hung by its top left corner.
        moving.bounds = Some([[100.0, 100.0], [140.0, 120.0]]);
        moving.targets = vec![
            AlignTarget { axis: 0, at: 640.0, span: [0.0, 720.0], widget: None },
            AlignTarget { axis: 1, at: 300.0, span: [500.0, 560.0], widget: Some((1, 2)) },
        ];
        // Its centre (x 120 + 518 = 638) is 2 from the screen's centre, and
        // its bottom edge (y 120 + 177 = 297) 3 from the meter's top.
        let (pointer, guides) = moving.align([518.0, 177.0], 4.0, None);
        assert_eq!(pointer, [520.0, 180.0]);
        assert_eq!(moving.aligned, [true, true]);
        assert_eq!((guides[0].at, guides[1].at), (640.0, 300.0));
        // The guide reaches round both the dragged box and the meter.
        assert_eq!(guides[1].span, [500.0, 660.0]);
        assert_eq!((guides[0].widget, guides[1].widget), (None, Some((1, 2))));
        // Too far, Shift holding an axis, or Ctrl: it lines up with nothing.
        assert!(moving.align([450.0, 150.0], 4.0, None).1.is_empty());
        assert_eq!(moving.align([518.0, 177.0], 4.0, Some(0)).1.len(), 1);
        moving.free = true;
        assert_eq!(moving.align([518.0, 177.0], 4.0, None), ([518.0, 177.0], Vec::new()));
    }

    #[test]
    fn moving_an_origin_leaves_the_widget_where_it_is() {
        let curvature = curvature();
        let start = placement("center", [0.0, 0.0], [0.0, 0.0]);
        let extent = Extent { size: [100.0, 50.0].into(), reach: [100.0, 50.0].into() };
        let laid = |placement: &Placement| {
            widget_transform(None, Some(placement), extent, [false, false], &curvature, &Pose::REST, false)
        };
        let sprite = laid(&start);
        let point = sprite.apply([0.5, 0.5].into()).to_array();
        let mut moving = drag(DragKind::Origin, start, Hang::anchor("center", &curvature), point);
        moving.sprite = Some((sprite, [1.0, 1.0]));
        // To the sprite's right edge, halfway down.
        let moved = moving.placement([50.0, 0.0], None, &curvature);
        assert_eq!(moved.origin.to_array(), [1.0, 0.0]);
        let after = laid(&moved);
        for (was, now) in sprite.corners().iter().zip(after.corners()) {
            assert!((was[0] - now[0]).abs() < 0.01 && (was[1] - now[1]).abs() < 0.01, "{was:?} {now:?}");
        }
    }
}
