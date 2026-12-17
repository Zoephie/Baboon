//! The editor's picking: an element that is not a mesh (a marker, volume or
//! AI point) by its analytic shape, and a click resolved to the subject it
//! names. The ray against the scene's triangles and the analytic shapes
//! are blam-render's (`render::render_picking`).

pub use blam_render::render::render_picking::{AnalyticSubject, pick_analytic};
#[cfg(test)]
pub use blam_render::render::render_picking::MarkerShape;
use blam_render::render::render_picking::{PickHit, pick_in};
use blam_render::render::render_picking_placements::PlacementIndex;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_structure::LevelScene;
use blam_sim::scenario::scenario_subjects::SubjectRef;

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
            _ => None,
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

/// The nearest thing along the unit ray: the meshes of `visible` (through
/// `blam_render::render::render_picking::pick`, resolved by `index`) or `markers` (analytic). A marker wins a
/// tie, being drawn over the geometry it sits on.
#[cfg(test)]
pub fn pick_subject(
    scene: &LevelScene,
    visible: &[u32],
    index: &PlacementIndex,
    markers: &[AnalyticSubject],
    origin: [f32; 3],
    direction: [f32; 3],
) -> SubjectPick {
    pick_subject_in(scene, &scene.scene, visible, index, markers, origin, direction)
}

/// [`pick_subject`] over `instances`, the scene the view draws ([`pick_in`]).
pub fn pick_subject_in(
    scene: &LevelScene,
    instances: &Scene,
    visible: &[u32],
    index: &PlacementIndex,
    markers: &[AnalyticSubject],
    origin: [f32; 3],
    direction: [f32; 3],
) -> SubjectPick {
    let mesh = pick_in(scene, instances, visible, origin, direction);
    let marker = pick_analytic(markers, origin, direction);
    let at = |t: f32| std::array::from_fn(|k| origin[k] + direction[k] * t);
    match (mesh, marker) {
        (Some(hit), Some((subject, t))) if t <= hit.distance => SubjectPick::Subject { subject, point: at(t), distance: t },
        (None, Some((subject, t))) => SubjectPick::Subject { subject, point: at(t), distance: t },
        (Some(hit), _) => match instances.instances.get(hit.instance as usize).and_then(|i| index.subject_of_pick(i.pick)) {
            Some(subject) => SubjectPick::Subject { subject, point: hit.point, distance: hit.distance },
            None => SubjectPick::Structure(hit),
        },
        (None, None) => SubjectPick::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_picking::stacked_test_scene;

    fn marker(i: u32, origin: [f32; 3], shape: MarkerShape) -> AnalyticSubject {
        use blam_sim::scenario::scenario_subjects::ElementIndex;
        use blam_sim::scenario::scenario_subjects::SubjectBlockId;
        use blam_sim::scenario::scenario_subjects::SubjectSource;
        AnalyticSubject { subject: SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[i])), origin, shape }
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

    /// A marker nearer than the mesh wins; behind the mesh, the mesh (named
    /// as structure, as it names no placement) wins; with neither, nothing.
    #[test]
    fn pick_subject_takes_the_nearer_of_mesh_and_marker() {
        let scene = stacked_test_scene();
        let index = PlacementIndex::default();
        let down = [0.0, 0.0, -1.0];
        let above = [marker(0, [0.25, 0.25, 5.0], MarkerShape::Point { radius: 0.5 })];
        let picked = pick_subject(&scene, &[0, 1], &index, &above, [0.25, 0.25, 10.0], down);
        assert_eq!(picked.subject(), Some(above[0].subject));
        let below = [marker(0, [0.25, 0.25, -5.0], MarkerShape::Point { radius: 0.5 })];
        let picked = pick_subject(&scene, &[0, 1], &index, &below, [0.25, 0.25, 10.0], down);
        assert!(matches!(picked, SubjectPick::Structure(hit) if hit.instance == 1), "{picked:?}");
        assert_eq!(pick_subject(&scene, &[0, 1], &index, &[], [5.0, 5.0, 10.0], down), SubjectPick::Nothing);
    }
}
