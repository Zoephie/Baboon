//! The scenario editor's model, apart from any widget: what can be
//! selected (`blam_sim::scenario::scenario_subjects::SubjectRef`), the selection with Sapien's click rules and the
//! tab's editor state ([`selection`]), the navigation history
//! ([`history`]), the map from what the scene drew to what the scenario
//! stores ([`placement_index`]), and the per-game hierarchy ([`catalog`],
//! P1-D). Owned by P1-C (`catalog` by P1-D).

pub mod catalog;
pub mod clipboard;
pub mod edit;
pub mod history;
pub mod placement_index;
pub mod pvs;
pub mod selection;
pub mod sync;

use crate::app::model_preview::next::level::picking::AnalyticSubject;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_debug::HOVER_COLOUR;
use blam_render::render::render_debug::OverlayInput;
use blam_render::render::render_debug::OverlayLines;
use blam_render::render::render_debug::PLACEMENT_COLOUR;
use blam_render::render::render_debug::SELECTION_COLOUR;
use placement_index::PlacementIndex;
use selection::Selection;
use blam_sim::scenario::scenario_subjects::SubjectRef;

/// How much the hover box is grown: Halo CE draws the handle under the
/// cursor enlarged ×1.2 (PLAN §1.5).
pub const HOVER_GROWTH: f32 = 1.2;

/// `subject`'s world box: a placement's drawn box (`index`), else a
/// marker's shape (`markers`).
pub fn subject_box(index: &PlacementIndex, scene: &Scene, markers: &[AnalyticSubject], subject: &SubjectRef) -> Option<Aabb> {
    index.world_box(scene, subject).or_else(|| markers.iter().find(|m| m.subject == *subject).map(AnalyticSubject::bounds))
}

/// Every candidate of a band: the created placements' boxes, then the
/// markers'.
pub fn band_candidates<'a>(index: &'a PlacementIndex, scene: &'a Scene, markers: &'a [AnalyticSubject]) -> impl Iterator<Item = (SubjectRef, Aabb)> + 'a {
    index.boxes(scene).chain(markers.iter().map(|m| (m.subject, m.bounds())))
}

/// `b` grown about its centre by `factor`.
fn grown(b: Aabb, factor: f32) -> Aabb {
    let c = b.center();
    Aabb { min: std::array::from_fn(|k| c[k] + (b.min[k] - c[k]) * factor), max: std::array::from_fn(|k| c[k] + (b.max[k] - c[k]) * factor) }
}

/// The overlay of the selection (boxes in [`SELECTION_COLOUR`]) and the
/// hover (its box grown ×[`HOVER_GROWTH`], in [`HOVER_COLOUR`]); with
/// `all_placements`, every created placement's box first, dim.
pub fn selection_overlay(
    index: &PlacementIndex,
    scene: &Scene,
    selection: &Selection,
    hover: Option<SubjectRef>,
    markers: &[AnalyticSubject],
    all_placements: bool,
) -> OverlayInput {
    let mut lines = OverlayLines::default();
    if all_placements {
        for (subject, b) in index.boxes(scene) {
            if !selection.contains(&subject) {
                lines.aabb(&b, PLACEMENT_COLOUR);
            }
        }
    }
    for subject in selection.iter() {
        if let Some(b) = subject_box(index, scene, markers, subject) {
            lines.aabb(&b, SELECTION_COLOUR);
        }
    }
    if let Some(b) = hover.and_then(|h| subject_box(index, scene, markers, &h)) {
        lines.aabb(&grown(b, HOVER_GROWTH), HOVER_COLOUR);
    }
    OverlayInput { lines, see_through: true, ..OverlayInput::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::level::picking::MarkerShape;
    use blam_sim::scenario::scenario_subjects::SubjectSource;
    use blam_sim::scenario::scenario_subjects::ElementIndex;
    use blam_sim::scenario::scenario_subjects::SubjectBlockId;

    /// The selection's marker gets a box, the hover a grown one; with
    /// nothing selected or hovered there are no lines (the control).
    #[test]
    fn the_overlay_boxes_the_selection_and_the_hover() {
        let index = PlacementIndex::default();
        let scene = Scene::default();
        let subject = SubjectRef::element(SubjectSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[0]));
        let markers = [AnalyticSubject { subject, origin: [1.0, 2.0, 3.0], shape: MarkerShape::Sphere { radius: 1.0 } }];
        let empty = selection_overlay(&index, &scene, &Selection::new(), None, &markers, true);
        assert!(empty.lines.is_empty());
        let selected = selection_overlay(&index, &scene, &Selection::single(subject), Some(subject), &markers, false);
        assert_eq!(selected.lines.len(), 24, "a box and the hover's");
        let hover_x: Vec<f32> = selected.lines.vertices.iter().filter(|v| v.colour == HOVER_COLOUR).map(|v| v.position[0]).collect();
        assert!(hover_x.iter().any(|&x| (x - (1.0 - 1.2)).abs() < 1e-5), "grown ×1.2 about the centre: {hover_x:?}");
        assert_eq!(band_candidates(&index, &scene, &markers).count(), 1);
    }
}
