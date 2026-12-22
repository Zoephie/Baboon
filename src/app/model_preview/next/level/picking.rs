//! The editor's picking: an element that is not a mesh (a marker, volume or
//! AI point) by its analytic shape, and a click resolved to the subject it
//! names. The ray against the drawn triangles and the analytic shapes are
//! blam-render's (`render::render_picking`).

pub use blam_render::render::render_picking::{AnalyticSubject, pick_analytic};
#[cfg(test)]
pub use blam_render::render::render_picking::MarkerShape;
use blam_render::render::render_picking::{PickHit, pick};
use blam_render::render::render_visibility::VisibleLevel;
use blam_render::render::render_world::WorldRef;
use blam_render::render::views::render_view_frame::GameView;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_tags::game::GameId;
use blam_tags::math::{RealPoint3d, RealVector3d};

use crate::app::model_preview::next::editor::sync::ShownLevel;

/// How far past what stops the ray an item without a mesh still counts, as a
/// factor of the distance to it: Halo CE's picker (0x450280) lengthens its
/// ray by this, so that a marker lying on a wall is not lost in it.
const PAST_THE_WALL: f32 = 1.05;

/// What a click is on, as the editor sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum SubjectPick {
    /// A placed object (through its mesh) or an element (through its shape).
    Subject { subject: SubjectRef, point: [f32; 3], distance: f32 },
    /// Structure or anything else drawn that names no subject: the mesh hit.
    Structure(PickHit),
    Nothing,
}

impl SubjectPick {
    pub fn subject(&self) -> Option<SubjectRef> {
        match self {
            SubjectPick::Subject { subject, .. } => Some(*subject),
            SubjectPick::Structure(_) | SubjectPick::Nothing => None,
        }
    }

    /// The world point hit, if anything was.
    pub fn point(&self) -> Option<[f32; 3]> {
        match self {
            SubjectPick::Subject { point, .. } => Some(*point),
            SubjectPick::Structure(hit) => Some(hit.point),
            SubjectPick::Nothing => None,
        }
    }
}

/// What the unit ray meets among what is drawn (`visible`, posed as `view`
/// has it) and `markers`.
///
/// Of a marker and an object the nearer wins, the marker on a tie: it is
/// drawn over the geometry it sits on. Only the level's collision can hide a
/// marker, never a drawn wall (Halo CE's Sapien 0x450280, Halo 2's 0x42E986),
/// so the structure is the answer only when no marker counts.
pub(in crate::app) fn pick_subject(
    shown: &ShownLevel,
    world: WorldRef<'_>,
    visible: &VisibleLevel,
    view: &GameView,
    markers: &[AnalyticSubject],
    origin: [f32; 3],
    direction: [f32; 3],
) -> SubjectPick {
    let marker = pick_analytic(markers, origin, direction).filter(|&(_, distance)| !is_hidden(&shown.level, origin, direction, distance));
    let drawn = pick(world, visible, view, origin, direction);
    let object = drawn.as_ref().and_then(|hit| Some((shown.index.subject_of_instance(hit.instance)?, hit.point, hit.distance)));
    match nearer(marker, object, origin, direction) {
        Some((subject, point, distance)) => SubjectPick::Subject { subject, point, distance },
        None => drawn.map_or(SubjectPick::Nothing, SubjectPick::Structure),
    }
}

/// The nearer of a marker and an object with its point; the marker on a tie.
fn nearer(
    marker: Option<(SubjectRef, f32)>,
    object: Option<(SubjectRef, [f32; 3], f32)>,
    origin: [f32; 3],
    direction: [f32; 3],
) -> Option<(SubjectRef, [f32; 3], f32)> {
    let marker = marker.map(|(subject, distance)| (subject, along(origin, direction, distance), distance));
    match (marker, object) {
        (Some(marker), Some(object)) => Some(if marker.2 <= object.2 { marker } else { object }),
        (marker, object) => marker.or(object),
    }
}

/// Whether the level's collision stops the ray before an item at `distance`.
fn is_hidden(level: &Level, origin: [f32; 3], direction: [f32; 3], distance: f32) -> bool {
    let step = direction.map(|axis| axis * distance);
    let [x, y, z] = origin;
    let [i, j, k] = step;
    // Front faces alone, so that a wall seen from behind hides nothing, and
    // no surfaces marked invisible (0x42EA2F to 0x42EA38 in Halo 2's Sapien).
    let seen = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
    let wall = level.collision.test_vector(level.active, RealPoint3d { x, y, z }, RealVector3d { i, j, k }, seen).map(|hit| hit.t);
    // Water stops Halo CE's ray too: its mask 0x61 (0x543C90) is front faces,
    // structure and water.
    let water = (level.scenario.game == GameId::HaloCe)
        .then(|| level.media.first_hit(level.cluster_at(origin)?, origin, step))
        .flatten()
        .map(|(fraction, _)| fraction);
    [wall, water].into_iter().flatten().any(stops)
}

/// Whether a surface at `fraction` of the way to an item hides it.
fn stops(fraction: f32) -> bool {
    fraction * PAST_THE_WALL < 1.0
}

fn along(origin: [f32; 3], direction: [f32; 3], distance: f32) -> [f32; 3] {
    std::array::from_fn(|k| origin[k] + direction[k] * distance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId};

    fn volume(i: u32) -> SubjectRef {
        SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[i]))
    }

    fn marker(i: u32, origin: [f32; 3], shape: MarkerShape) -> AnalyticSubject {
        AnalyticSubject { subject: volume(i), origin, shape }
    }

    /// Each shape is hit by a ray through it at the right distance and
    /// missed by the same ray moved beside it (the control).
    #[test]
    fn analytic_shapes_are_hit_through_them_and_missed_beside_them() {
        let down = [0.0, 0.0, -1.0];
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let shapes = [
            (MarkerShape::Point { radius: 0.5 }, 9.5),
            (MarkerShape::Sphere { radius: 2.0 }, 8.0),
            (MarkerShape::Box { half: [1.0, 1.0, 1.0], axes }, 9.0),
            (MarkerShape::Cylinder { radius: 1.0, lower: -1.0, upper: 3.0 }, 7.0),
            (MarkerShape::Polygon { points: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]], height: 2.0 }, 8.0),
            (MarkerShape::Segment { to: [0.0, 0.0, -4.0], radius: 0.25 }, 10.0),
        ];
        for (k, (shape, expected)) in shapes.into_iter().enumerate() {
            let m = marker(k as u32, [0.0, 0.0, 0.0], shape);
            let t = m.ray([0.0, 0.0, 10.0], down).unwrap_or_else(|| panic!("{:?} is hit", m.shape));
            assert!((t - expected).abs() < 1e-4, "{:?}: {t} not {expected}", m.shape);
            assert!(m.ray([5.0, 5.0, 10.0], down).is_none(), "{:?} is missed beside it", m.shape);
            let b = m.bounds();
            assert!(b.min[0] <= 0.0 && b.max[0] >= 0.0 && !b.is_empty(), "{:?}: {b:?}", m.shape);
        }
        // A concave outline: its notch is missed though its box is hit.
        let notch = marker(9, [0.0; 3], MarkerShape::Polygon { points: vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0], [2.0, 1.0, 0.0], [0.0, 4.0, 0.0]], height: 1.0 });
        assert!(notch.ray([2.0, 3.0, 10.0], down).is_none());
        assert!(notch.ray([2.0, 0.5, 10.0], down).is_some());
    }

    #[test]
    fn the_nearer_of_marker_and_object_wins_and_the_marker_a_tie() {
        let (from, down) = ([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]);
        let object = |distance: f32| Some((volume(1), along(from, down, distance), distance));
        let winner = |marker: Option<(SubjectRef, f32)>, object| nearer(marker, object, from, down).map(|(subject, point, _)| (subject, point[2]));
        assert_eq!(winner(Some((volume(0), 4.0)), object(5.0)), Some((volume(0), 6.0)));
        assert_eq!(winner(Some((volume(0), 5.0)), object(5.0)), Some((volume(0), 5.0)));
        assert_eq!(winner(Some((volume(0), 6.0)), object(5.0)), Some((volume(1), 5.0)));
        assert_eq!(winner(None, object(5.0)), Some((volume(1), 5.0)));
        assert_eq!(winner(None, None), None);
    }

    /// 0x450280: the ray goes on to 1.05 times the first hit.
    #[test]
    fn a_marker_just_behind_a_wall_still_counts() {
        assert!(!stops(1.0 / 1.04), "4% behind the wall");
        assert!(stops(1.0 / 1.06), "6% behind it");
        assert!(!stops(1.0));
    }
}
