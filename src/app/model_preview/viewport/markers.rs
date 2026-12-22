//! Marker axes in the pose that the object viewport draws.

use std::sync::Arc;

use blam_render::main::preview_load::LoadedPreview;
use blam_render::render::render_debug::OverlayLines;
use blam_sim::objects::object_markers::{Follow, MarkerAt};
use blam_tags::math::intersections::point_segment_distance;
use blam_tags::math::matrix_math::{compose, rotate_by_rows, rows_transform_point, transform_point, transform_vector};
use blam_tags::math::real_math::{plus_scaled, unit_or_unchanged};
use eframe::egui::{Color32, Pos2};

use crate::app::browser::contains_ignore_ascii_case;
use crate::app::model_preview::next::host::view::Eye;
use crate::app::model_preview::state::ModelPreviewState;

use super::helpers::HelperText;
use super::pose_gizmo::ROOT;

const AXES: [[u8; 3]; 3] = [[220, 35, 28], [20, 180, 45], [40, 85, 235]];
const AXIS_POINTS: f32 = 15.0;

pub(super) struct MarkerAxes {
    at: [f32; 3],
    tips: [[f32; 3]; 3],
    text: Arc<str>,
    dimmed: bool,
}

impl MarkerAxes {
    fn new(name: &str, at: [f32; 3], axes: [[f32; 3]; 3], dimmed: bool, eye: &Eye<'_>) -> Option<Self> {
        let origin = eye.project(at)?;
        let step = eye.world_per_point(at) * AXIS_POINTS;
        let tips = axes.map(|axis| {
            let axis = unit_or_unchanged(axis);
            let tip = plus_scaled(at, axis, step);
            match eye.project(tip).map(|tip| tip.distance(origin)) {
                Some(points) if points > 0.5 => plus_scaled(at, axis, step * (AXIS_POINTS / points).min(4.0)),
                _ => tip,
            }
        });
        Some(Self { at, tips, text: name.into(), dimmed })
    }

    pub(super) fn draw(&self, lines: &mut OverlayLines) {
        for ([r, g, b], end) in AXES.into_iter().zip(self.tips) {
            lines.line(self.at, end, [r, g, b, if self.dimmed { 77 } else { 255 }]);
        }
    }

    fn hit(&self, eye: &Eye<'_>, pointer: Pos2) -> bool {
        let Some(start) = eye.project(self.at) else { return false };
        start.distance(pointer) <= 7.0 || self.tips.into_iter().any(|end| {
            eye.project(end).is_some_and(|end| point_segment_distance([pointer.x, pointer.y], [start.x, start.y], [end.x, end.y]) <= 5.0)
        })
    }
}

pub(super) fn collect(loaded: &LoadedPreview, state: &ModelPreviewState, eye: &Eye<'_>) -> Vec<MarkerAxes> {
    let objects = &loaded.world.objects;
    let Some(loaded) = &loaded.object else { return Vec::new() };
    if objects.len() == 0 || !state.show_markers {
        return Vec::new();
    }
    let root = objects.row(ROOT);
    let filter = state.marker_filter.trim();
    if let Some(model) = loaded.objects.model_of(ROOT).filter(|model| !model.markers.is_empty()) {
        return model.markers.iter().enumerate().filter_map(|(index, marker)| {
            if !contains_ignore_ascii_case(&marker.group, filter) {
                return None;
            }
            let frame = if marker.node == u16::MAX {
                compose(&root.transform, &marker.frame)
            } else {
                objects.marker(&MarkerAt { object: ROOT, marker: u16::try_from(index).ok(), node: marker.node, local: marker.local, follow: Follow::Node })
            };
            let at = [frame[9], frame[10], frame[11]];
            let axes = [[frame[0], frame[1], frame[2]], [frame[3], frame[4], frame[5]], [frame[6], frame[7], frame[8]]];
            let dimmed = marker.region.is_some_and(|region| {
                root.permutations.get(usize::from(region)).copied().flatten().is_none_or(|permutation| {
                    marker.permutation.is_some_and(|only| only != permutation)
                })
            });
            MarkerAxes::new(&marker.group, at, axes, dimmed, eye)
        }).collect();
    }
    loaded.mesh.iter().flat_map(|mesh| &mesh.markers).filter_map(|marker| {
        if !contains_ignore_ascii_case(&marker.name, filter) {
            return None;
        }
        let rows = usize::try_from(marker.node_index).ok().and_then(|node| {
            let first = node.checked_mul(3)?;
            root.pose.as_deref()?.get(first..first.checked_add(3)?)
        });
        let at = rows.map_or(marker.position, |rows| rows_transform_point(rows, marker.position));
        let axes = marker.axes.map(|axis| {
            let axis = rows.map_or(axis, |rows| rotate_by_rows(rows, axis));
            transform_vector(&root.transform, axis)
        });
        let dimmed = marker.only_under.as_ref().is_some_and(|only| {
            !blam_sim::models::render_model_markers::marker_active(only, &state.region_selections)
        });
        MarkerAxes::new(&marker.name, transform_point(&root.transform, at), axes, dimmed, eye)
    }).collect()
}

pub(super) fn hovered<'a>(markers: &'a [MarkerAxes], eye: &'a Eye<'_>, pointer: Pos2) -> impl Iterator<Item = HelperText> + 'a {
    markers.iter().filter(move |marker| marker.hit(eye, pointer)).map(|marker| HelperText {
        at: marker.at,
        text: Arc::clone(&marker.text),
        color: Color32::from_rgb(120, 235, 255),
    })
}
