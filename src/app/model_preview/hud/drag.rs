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

use super::layout::{Affine, anchor_point, scale_of};
use super::read::{Curvature, Placement};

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
    /// It hangs from the motion sensor, so the 3D motion sensor squashes it.
    pub(crate) sensor: bool,
}

impl Hang {
    /// Hung from the screen's anchor `name` itself.
    pub(crate) fn anchor(name: &str, curvature: &Curvature) -> Self {
        Self { base: anchor_point(name, curvature), reach: [1.0, 1.0], sensor: name == "motion sensor" }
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
                    sensor: group.anchor == "motion sensor",
                }
            }
            None => Self { base: [0.0, 0.0], reach: [1.0, 1.0], sensor: false },
        }
    }

    /// Where `offset` puts the point on the virtual screen.
    pub(crate) fn place(&self, offset: [f32; 2], curvature: &Curvature) -> [f32; 2] {
        let point = [self.base[0] + offset[0] * self.reach[0], self.base[1] + offset[1] * self.reach[1]];
        squash(point, self.sensor, curvature)
    }

    /// The offset that puts the point at `point` on the virtual screen.
    pub(crate) fn offset_to(&self, point: [f32; 2], curvature: &Curvature) -> [f32; 2] {
        let point = unsquash(point, self.sensor, curvature);
        std::array::from_fn(|axis| (point[axis] - self.base[axis]) / nonzero(self.reach[axis]))
    }
}

fn nonzero(value: f32) -> f32 {
    if value.abs() < 1e-6 { 1.0 } else { value }
}

fn squash(point: [f32; 2], sensor: bool, curvature: &Curvature) -> [f32; 2] {
    if !sensor {
        return point;
    }
    let origin = curvature.sensor_origin[1];
    [point[0], origin + (point[1] - origin) * curvature.sensor_squash]
}

fn unsquash(point: [f32; 2], sensor: bool, curvature: &Curvature) -> [f32; 2] {
    if !sensor {
        return point;
    }
    let origin = curvature.sensor_origin[1];
    [point[0], origin + (point[1] - origin) / nonzero(curvature.sensor_squash)]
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
}

impl Drag {
    /// The placement the pointer at `pointer` on the virtual screen gives.
    /// An origin drag can be given the point of its sprite (0 to 1 across)
    /// under the pointer as `on_sprite`, found on the bent screen as drawn,
    /// so a level drag on screen stays level along the sprite.
    pub(crate) fn placement(&self, pointer: [f32; 2], on_sprite: Option<[f32; 2]>, curvature: &Curvature) -> Placement {
        let delta = [pointer[0] - self.from[0], pointer[1] - self.from[1]];
        let moved = [self.point[0] + delta[0], self.point[1] + delta[1]];
        let mut placement = self.start.clone();
        match self.kind {
            DragKind::Widget | DragKind::Group => {
                // Whatever its animation slides it by, it keeps.
                let slide = {
                    let rest = self.hang.place(self.start.offset, curvature);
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
                placement.offset = round(hang.offset_to(at, curvature), 1.0);
            }
            DragKind::Origin => {
                let Some((sprite, share)) = self.sprite else {
                    return placement;
                };
                let Some(pivot) = on_sprite.or_else(|| sprite.invert(moved)) else {
                    return placement;
                };
                // Within a few virtual pixels of where it was on an axis, it
                // stays there (a level drag along a thin, bent sprite leaves
                // its height alone); else near an edge, the middle or a
                // quarter, it catches there.
                let spans = [sprite.x[0].hypot(sprite.y[0]), sprite.x[1].hypot(sprite.y[1])];
                placement.origin = std::array::from_fn(|axis| {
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
                });
                // Where that origin is, so the sprite stays put.
                let moved = sprite.apply(std::array::from_fn(|axis| 0.5 + placement.origin[axis] * 0.5 * share[axis]));
                let offset = self.hang.offset_to(moved, curvature);
                let rest = self.hang.offset_to(self.point, curvature);
                placement.offset =
                    round(std::array::from_fn(|axis| self.start.offset[axis] + offset[axis] - rest[axis]), 10.0);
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
                    let origin = keep(placement.origin, self.start.origin);
                    if origin != placement.origin
                        && let Some((sprite, share)) = self.sprite
                    {
                        placement.origin = origin;
                        let at = sprite.apply(std::array::from_fn(|axis| 0.5 + origin[axis] * 0.5 * share[axis]));
                        let offset = self.hang.offset_to(at, curvature);
                        let rest = self.hang.offset_to(self.point, curvature);
                        placement.offset =
                            round(std::array::from_fn(|axis| self.start.offset[axis] + offset[axis] - rest[axis]), 10.0);
                    }
                }
                _ => placement.offset = keep(placement.offset, self.start.offset),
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
    use crate::app::model_preview::hud::layout::{Extent, Pose, widget_transform};

    fn curvature() -> Curvature {
        let mut curvature = Curvature::flat();
        curvature.virtual_size = [1280.0, 720.0];
        curvature.sensor_origin = [200.0, 600.0];
        curvature
    }

    fn placement(anchor: &str, origin: [f32; 2], offset: [f32; 2]) -> Placement {
        Placement {
            modes: 0,
            anchor: anchor.to_owned(),
            origin,
            offset,
            scale: [0.0, 0.0],
            index: 0,
            templated: false,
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
        }
    }

    #[test]
    fn a_widget_follows_the_pointer_through_its_groups_scale() {
        let curvature = curvature();
        let group = placement("top left", [0.0, 0.0], [100.0, 50.0]);
        let group = Placement { scale: [2.0, 0.5], ..group };
        let hang = Hang::group(Some(&group), &curvature);
        let start = placement("parent", [0.0, 0.0], [10.0, 10.0]);
        let point = hang.place(start.offset, &curvature);
        let moved = drag(DragKind::Widget, start, hang, point).placement([40.0, 20.0], None, &curvature);
        assert_eq!(moved.offset, [30.0, 50.0]);
        assert_eq!(hang.place(moved.offset, &curvature), [point[0] + 40.0, point[1] + 20.0]);
    }

    #[test]
    fn the_motion_sensors_tilt_is_undone_for_its_offset() {
        let mut curvature = curvature();
        curvature.sensor_squash = 0.5;
        let hang = Hang::anchor("motion sensor", &curvature);
        let start = placement("motion sensor", [0.0, 0.0], [0.0, -100.0]);
        let point = hang.place(start.offset, &curvature);
        assert_eq!(point, [200.0, 550.0]);
        let moved = drag(DragKind::Widget, start, hang, point).placement([0.0, -10.0], None, &curvature);
        assert_eq!(moved.offset, [0.0, -120.0]);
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
        assert_eq!(moved.offset, [-20.0, -10.0]);
    }

    #[test]
    fn moving_an_origin_leaves_the_widget_where_it_is() {
        let curvature = curvature();
        let start = placement("center", [0.0, 0.0], [0.0, 0.0]);
        let extent = Extent { size: [100.0, 50.0], reach: [100.0, 50.0] };
        let laid = |placement: &Placement| {
            widget_transform(None, Some(placement), extent, [false, false], &curvature, &Pose::REST, false)
        };
        let sprite = laid(&start);
        let point = sprite.apply([0.5, 0.5]);
        let mut moving = drag(DragKind::Origin, start, Hang::anchor("center", &curvature), point);
        moving.sprite = Some((sprite, [1.0, 1.0]));
        // To the sprite's right edge, halfway down.
        let moved = moving.placement([50.0, 0.0], None, &curvature);
        assert_eq!(moved.origin, [1.0, 0.0]);
        let after = laid(&moved);
        for (was, now) in sprite.corners().iter().zip(after.corners()) {
            assert!((was[0] - now[0]).abs() < 0.01 && (was[1] - now[1]).abs() < 0.01, "{was:?} {now:?}");
        }
    }
}
