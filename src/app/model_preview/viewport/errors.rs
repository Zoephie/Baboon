//! Import-tool diagnostics: posed shapes, and the report a hover names.

use std::sync::Arc;

use blam_render::render::render_debug::{OverlayLines, OverlayMesh, OverlaySource};
use blam_sim::animations::animation_pose::{WeightRule, skin_point};
use blam_sim::models::models::{ModelErrorPoint, ModelErrorPrimitive, ModelErrorShape};
use blam_tags::math::intersections::{point_in_polygon, point_segment_distance};
use blam_tags::math::matrix_math::{IDENTITY_TRANSFORM, transform_point};
use blam_tags::math::real_math::plus_scaled;
use eframe::egui::{Color32, Pos2};

use crate::app::model_preview::next::host::view::Eye;

use super::helpers::HelperText;

pub(super) struct ErrorShape {
    points: Arc<[[f32; 3]]>,
    face: bool,
    color: [u8; 4],
    label: Arc<str>,
}

impl ErrorShape {
    pub(super) fn posed(
        error: &ModelErrorPrimitive, rows: Option<&[[f32; 4]]>, transform: &[f32; 12], rule: WeightRule,
    ) -> Self {
        let posed = |point: &ModelErrorPoint, at| {
            let nodes = point.node_indices.map(|node| u16::try_from(node).unwrap_or(u16::MAX));
            let skinned = rows.map_or(at, |rows| skin_point(rows, nodes, point.node_weights, at, rule));
            transform_point(transform, skinned)
        };
        let points: Arc<[[f32; 3]]> = match &error.shape {
            ModelErrorShape::Point(point) => Arc::from([posed(point, point.position)]),
            ModelErrorShape::Vector { point, normal, length } => Arc::from([
                posed(point, point.position),
                posed(point, plus_scaled(point.position, *normal, *length)),
            ]),
            ModelErrorShape::Polyline(points) | ModelErrorShape::Face(points) => {
                points.iter().map(|point| posed(point, point.position)).collect()
            }
        };
        Self { points, face: matches!(&error.shape, ModelErrorShape::Face(_)), color: error.color, label: Arc::clone(&error.label) }
    }

    pub(super) fn draw(&self, lines: &mut OverlayLines, meshes: &mut Vec<OverlayMesh>, point_radius: f32) {
        match &*self.points {
            [at] => lines.cross(*at, point_radius, self.color),
            points => {
                for pair in points.windows(2) {
                    lines.line(pair[0], pair[1], self.color);
                }
                if self.face && points.len() >= 3 {
                    lines.line(points[points.len() - 1], points[0], self.color);
                    let indices = (1..points.len() as u32 - 1).flat_map(|at| [0, at, at + 1]).collect();
                    let [r, g, b, a] = self.color;
                    meshes.push(OverlayMesh {
                        what: OverlaySource::Triangles { vertices: Arc::clone(&self.points), indices, transform: IDENTITY_TRANSFORM },
                        fill: [r, g, b, (u16::from(a) * 72 / 255) as u8],
                        edge: None,
                        depth_test: false,
                    });
                }
            }
        }
    }

    fn distance(&self, eye: &Eye<'_>, pointer: Pos2) -> Option<(f32, [f32; 3])> {
        let projected = self.points.iter().copied().map(|point| eye.project(point)).collect::<Option<Vec<_>>>()?;
        let pointer_array = [pointer.x, pointer.y];
        let array = |point: Pos2| [point.x, point.y];
        if let &[point] = &projected[..] {
            let distance = pointer.distance(point);
            return (distance <= 8.0).then_some((distance, self.points[0]));
        }
        if self.face && point_in_polygon(pointer_array, projected.iter().copied().map(array)) {
            return Some((0.0, self.points[0]));
        }
        let edges = projected.windows(2).map(|pair| (pair[0], pair[1]));
        let close = self.face.then(|| Some((*projected.last()?, *projected.first()?))).flatten();
        edges.chain(close).enumerate().filter_map(|(index, (a, b))| {
            let distance = point_segment_distance(pointer_array, array(a), array(b));
            (distance <= 7.0).then(|| (distance, self.points[index]))
        }).min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

pub(super) fn hovered(shapes: &[ErrorShape], eye: &Eye<'_>, at: Pos2) -> Option<HelperText> {
    let (_, point, shape) = shapes.iter().filter_map(|shape| {
        let (distance, point) = shape.distance(eye, at)?;
        Some((distance, point, shape))
    }).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let [r, g, b, _] = shape.color;
    Some(HelperText { at: point, text: Arc::clone(&shape.label), color: Color32::from_rgb(r, g, b) })
}
