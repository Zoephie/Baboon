//! Screen-space helpers for the overlays: polygons, segment distance and the hover label.

use eframe::egui;
use eframe::egui::{Color32, FontId, Vec2};

pub(in crate::app::model_preview) fn polygon_edges(
    polygon: &[egui::Pos2],
) -> impl Iterator<Item = (&egui::Pos2, &egui::Pos2)> {
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
}

pub(in crate::app::model_preview) fn point_in_polygon(
    point: egui::Pos2,
    polygon: &[egui::Pos2],
) -> bool {
    // Fewer than three corners enclose nothing.
    let (3.., Some(&last)) = (polygon.len(), polygon.last()) else {
        return false;
    };
    let mut inside = false;
    let mut previous = last;
    for &current in polygon {
        if (current.y > point.y) != (previous.y > point.y)
            && point.x
                < (previous.x - current.x) * (point.y - current.y) / (previous.y - current.y)
                    + current.x
        {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

pub(in crate::app::model_preview) fn polygon_area_twice(polygon: &[egui::Pos2]) -> f32 {
    polygon
        .iter()
        .zip(polygon.iter().cycle().skip(1))
        .take(polygon.len())
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum()
}

pub(in crate::app::model_preview) fn draw_preview_hover_label(
    painter: &egui::Painter,
    text_pos: egui::Pos2,
    text: &str,
    color: Color32,
) {
    // Sized from the laid-out text, so wide glyphs and non-ASCII names fit.
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(10.0), color);
    let label_rect = egui::Rect::from_min_size(
        text_pos,
        Vec2::new(galley.size().x + 8.0, galley.size().y.max(14.0) + 2.0),
    );
    painter.rect_filled(
        label_rect,
        2.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 180),
    );
    painter.galley(text_pos + Vec2::new(4.0, 1.0), galley, color);
}

pub(in crate::app::model_preview) fn point_segment_distance(
    point: egui::Pos2,
    a: egui::Pos2,
    b: egui::Pos2,
) -> f32 {
    let ab = b - a;
    let ap = point - a;
    let denom = ab.dot(ab);
    if denom <= f32::EPSILON {
        return screen_edge_length(point, a);
    }
    let t = (ap.dot(ab) / denom).clamp(0.0, 1.0);
    screen_edge_length(point, a + ab * t)
}

pub(in crate::app::model_preview) fn screen_edge_length(a: egui::Pos2, b: egui::Pos2) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_of_fewer_than_three_corners_holds_no_point() {
        let point = egui::pos2(0.0, 0.0);
        assert!(!point_in_polygon(point, &[]));
        assert!(!point_in_polygon(point, &[egui::pos2(-1.0, -1.0), egui::pos2(1.0, 1.0)]));
        let square = [
            egui::pos2(-1.0, -1.0),
            egui::pos2(1.0, -1.0),
            egui::pos2(1.0, 1.0),
            egui::pos2(-1.0, 1.0),
        ];
        assert!(point_in_polygon(point, &square));
    }
}
