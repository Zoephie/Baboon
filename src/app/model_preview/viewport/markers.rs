//! Marker axes, drawn where the animated pose puts them. The armature is
//! drawn beside them in the viewport's own module.

use crate::app::model_preview::viewport::camera::PreviewCamera;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use super::screen::{point_segment_distance, screen_edge_length};
use eframe::egui;
use eframe::egui::{Color32, Stroke, Vec2};

pub(in crate::app::model_preview) const ARMATURE_COLOR: Color32 = Color32::from_rgb(255, 204, 0);

pub(in crate::app::model_preview) const MARKER_TOOLTIP_COLOR: Color32 =
    Color32::from_rgb(120, 235, 255);

pub(in crate::app::model_preview) fn animated_marker_transform(
    marker: &RenderModelPreviewMarker,
    skinning_rows: Option<&[[f32; 4]]>,
) -> ([f32; 3], [[f32; 3]; 3]) {
    let Some(rows) = skinning_rows else {
        return (marker.position, marker.axes);
    };
    // A marker with no node (NONE) stays where the tag put it.
    let Some(matrix) = usize::try_from(marker.node_index)
        .ok()
        .and_then(|node| crate::app::model_preview::animation::node_rows(rows, node))
    else {
        return (marker.position, marker.axes);
    };
    let transform_axis = |axis: [f32; 3]| {
        let transformed = blam_tags::math::matrix_math::rotate_by_rows(matrix, axis);
        let length = transformed.iter().map(|v| v * v).sum::<f32>().sqrt();
        if length > 0.0001 {
            transformed.map(|v| v / length)
        } else {
            axis
        }
    };
    (
        blam_tags::math::matrix_math::rows_transform_point(matrix, marker.position),
        marker.axes.map(transform_axis),
    )
}

pub(in crate::app::model_preview) const MARKER_AXIS_SCREEN_LENGTH: f32 = 15.0;

/// How much of a marker's strokes show when it belongs to a region and
/// permutation the selection doesn't show: dimmed, not hidden, so a model's
/// per-permutation markers stay findable without stacking with the shown.
pub(in crate::app::model_preview) const DIMMED_MARKER_OPACITY: f32 = 0.3;

/// Whether `marker` belongs to what the selection shows: one with no
/// `only_under` belongs to every permutation, one with it only to that
/// region's permutation while the region is on
/// (`render_model_get_markers_by_group_index`, as the effect loaders test).
pub(in crate::app::model_preview) fn marker_shown(
    marker: &RenderModelPreviewMarker,
    selections: &std::collections::HashMap<String, blam_sim::models::render_model_markers::ModelRegionSelection>,
) -> bool {
    marker
        .only_under
        .as_ref()
        .is_none_or(|only| blam_sim::models::render_model_markers::marker_active(only, selections))
}

pub(in crate::app::model_preview) fn marker_axis_screen_deltas(
    camera: &PreviewCamera,
    axes: [[f32; 3]; 3],
) -> [Vec2; 3] {
    axes.map(|axis| {
        let view_axis = camera.rotate_vector(axis);
        let screen = Vec2::new(view_axis[0], -view_axis[2]);
        let len = screen.length();
        if len <= 0.001 {
            Vec2::new(0.0, -MARKER_AXIS_SCREEN_LENGTH * 0.45)
        } else {
            screen / len * MARKER_AXIS_SCREEN_LENGTH
        }
    })
}

/// A marker's forward, left and up as red, green and blue strokes, at
/// [`DIMMED_MARKER_OPACITY`] when `dimmed` ([`marker_shown`]).
pub(in crate::app::model_preview) fn draw_marker_axes(
    painter: &egui::Painter,
    origin: egui::Pos2,
    axis_deltas: [Vec2; 3],
    dimmed: bool,
) {
    let opacity = if dimmed { DIMMED_MARKER_OPACITY } else { 1.0 };
    let colors = [
        Color32::from_rgb(220, 35, 28),
        Color32::from_rgb(20, 180, 45),
        Color32::from_rgb(40, 85, 235),
    ];
    for (delta, color) in axis_deltas.into_iter().zip(colors) {
        let end = origin + delta;
        painter.line_segment(
            [origin, end],
            Stroke::new(2.5_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 150).gamma_multiply(opacity)),
        );
        painter.line_segment([origin, end], Stroke::new(1.35_f32, color.gamma_multiply(opacity)));
    }
}

pub(in crate::app::model_preview) fn marker_axes_hovered(
    pos: egui::Pos2,
    origin: egui::Pos2,
    axis_deltas: [Vec2; 3],
) -> bool {
    screen_edge_length(pos, origin) <= 7.0
        || axis_deltas
            .into_iter()
            .any(|delta| point_segment_distance(pos, origin, origin + delta) <= 5.0)
}

#[cfg(test)]
mod tests {

    /// A marker of no one permutation shows under every selection; one
    /// under a region and permutation shows only while that region is on and
    /// at that permutation, and is dimmed otherwise.
    #[test]
    fn a_marker_shows_only_under_its_permutation() {
        use blam_sim::models::render_model_markers::ModelRegionSelection;
        let marker = |only: Option<(&str, &str)>| RenderModelPreviewMarker {
            only_under: only.map(|(region, permutation)| (region.into(), permutation.into())),
            ..Default::default()
        };
        let select = |enabled: bool, permutation: &str| {
            std::collections::HashMap::from([(
                "body".to_owned(),
                ModelRegionSelection { enabled, permutation: permutation.into() },
            )])
        };
        assert!(marker_shown(&marker(None), &select(false, "base")));
        let damaged = marker(Some(("body", "damaged")));
        assert!(marker_shown(&damaged, &select(true, "damaged")));
        assert!(!marker_shown(&damaged, &select(true, "base")), "another permutation");
        assert!(!marker_shown(&damaged, &select(false, "damaged")), "the region off");
        assert!(!marker_shown(&marker(Some(("head", "base"))), &select(true, "base")), "no such region");
    }
    use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
    use super::*;

    #[test]
    fn marker_transform_uses_its_animated_bone() {
        let marker = RenderModelPreviewMarker {
            name: "weapon".to_owned(),
            node_index: 1,
            position: [1.0, 2.0, 3.0],
            scale: 1.0,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            only_under: None,
        };
        let rows = vec![
            [1.0, 0.0, 0.0, 99.0],
            [0.0, 1.0, 0.0, 99.0],
            [0.0, 0.0, 1.0, 99.0],
            [1.0, 0.0, 0.0, 0.5],
            [0.0, 1.0, 0.0, -0.25],
            [0.0, 0.0, 1.0, 1.0],
        ];
        let (position, axes) = animated_marker_transform(&marker, Some(&rows));
        assert_eq!(position, [1.5, 1.75, 4.0]);
        assert_eq!(axes, marker.axes);
    }
}
