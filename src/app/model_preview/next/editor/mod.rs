//! The scenario editor's model, apart from any widget: what can be
//! selected (`blam_sim::scenario::scenario_subjects::SubjectRef`), the
//! selection with Sapien's click rules and the tab's editor state
//! ([`selection`]), the navigation history ([`history`]), the shown level
//! that follows the open documents ([`sync`]), what the cards say of a
//! selected element ([`facts`]) and list ([`lists`]), and the per-game
//! hierarchy ([`catalog`]).

pub mod catalog;
pub mod clipboard;
pub mod edit;
pub mod facts;
pub mod history;
pub mod lists;
pub mod pvs;
pub mod selection;
pub mod sync;

use std::sync::Arc;

use blam_render::render::render_debug::{HOVER_COLOR, OverlayInput, OverlayLines, OverlayPiece, SELECTION_COLOR};
use blam_render::render::render_picking::AnalyticSubject;
use blam_render::render::render_world::WorldRef;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_tags::math::real_math::Aabb;
use selection::Selection;
use sync::ShownLevel;

/// How much the hover box is grown: Halo CE draws the handle under the
/// cursor enlarged ×1.2.
const HOVER_GROWTH: f32 = 1.2;

/// `subject`'s world box: a placement's drawn box, else a marker's shape
/// (`markers`).
pub(in crate::app) fn subject_box(shown: &ShownLevel, world: WorldRef<'_>, markers: &[AnalyticSubject], subject: &SubjectRef) -> Option<Aabb> {
    shown.index.world_box(world, subject).or_else(|| marker_box(markers, subject))
}

/// Every candidate of a band: the boxes of the placements that are drawn,
/// then the markers'.
pub(in crate::app) fn band_candidates<'a>(
    shown: &'a ShownLevel,
    world: WorldRef<'a>,
    markers: &'a [AnalyticSubject],
) -> impl Iterator<Item = (SubjectRef, Aabb)> + 'a {
    let scenario = &shown.level.scenario;
    let placed = scenario.placements.living().filter_map(move |(slot, _)| {
        let subject = scenario.subject_of(slot);
        Some((subject, shown.index.world_box(world, &subject)?))
    });
    placed.chain(markers.iter().map(|marker| (marker.subject, marker.bounds())))
}

/// The overlay of the selection (boxes in [`SELECTION_COLOR`]) and the
/// hover (its box grown ×[`HOVER_GROWTH`], in [`HOVER_COLOR`]), seen through
/// what stands before it. No piece with nothing to box.
pub(in crate::app) fn selection_overlay(
    shown: &ShownLevel,
    world: WorldRef<'_>,
    selection: &Selection,
    hover: Option<SubjectRef>,
    markers: &[AnalyticSubject],
) -> OverlayInput {
    let lines = selection_lines(selection, hover, |subject| subject_box(shown, world, markers, subject));
    let pieces = if lines.is_empty() { Vec::new() } else { vec![OverlayPiece { lines: Arc::new(lines), see_through: true }] };
    OverlayInput { pieces, ..OverlayInput::default() }
}

fn selection_lines(selection: &Selection, hover: Option<SubjectRef>, box_of: impl Fn(&SubjectRef) -> Option<Aabb>) -> OverlayLines {
    let mut lines = OverlayLines::default();
    for subject in selection.iter() {
        if let Some(b) = box_of(subject) {
            lines.aabb(&b, SELECTION_COLOR);
        }
    }
    if let Some(b) = hover.and_then(|subject| box_of(&subject)) {
        lines.aabb(&grown(b, HOVER_GROWTH), HOVER_COLOR);
    }
    lines
}

fn marker_box(markers: &[AnalyticSubject], subject: &SubjectRef) -> Option<Aabb> {
    markers.iter().find(|marker| marker.subject == *subject).map(AnalyticSubject::bounds)
}

/// `b` grown about its center by `factor`.
fn grown(b: Aabb, factor: f32) -> Aabb {
    let c = b.center();
    Aabb { min: std::array::from_fn(|k| c[k] + (b.min[k] - c[k]) * factor), max: std::array::from_fn(|k| c[k] + (b.max[k] - c[k]) * factor) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_picking::MarkerShape;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectBlockId};

    /// The selection's marker gets a box, the hover a grown one; with
    /// nothing selected or hovered there are no lines (the control).
    #[test]
    fn the_overlay_boxes_the_selection_and_the_hover() {
        let subject = SubjectRef::element(PlacementSource::Scenario, SubjectBlockId::TriggerVolume, ElementIndex::new(&[0]));
        let markers = [AnalyticSubject { subject, origin: [1.0, 2.0, 3.0], shape: MarkerShape::Sphere { radius: 1.0 } }];
        let box_of = |subject: &SubjectRef| marker_box(&markers, subject);
        assert!(selection_lines(&Selection::new(), None, box_of).is_empty());
        let selected = selection_lines(&Selection::single(subject), Some(subject), box_of);
        assert_eq!(selected.len(), 24, "a box and the hover's");
        let hover_x: Vec<f32> = selected.vertices.iter().filter(|v| v.color == HOVER_COLOR).map(|v| v.position[0]).collect();
        assert!(hover_x.iter().any(|&x| (x - (1.0 - 1.2)).abs() < 1e-5), "grown ×1.2 about the center: {hover_x:?}");
    }
}
