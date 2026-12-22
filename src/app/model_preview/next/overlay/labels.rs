//! World labels: the overlays' names, indices and comment text, projected
//! from world space into the view and painted as egui text over it (plan
//! §1.5). Owned by P2-A.
//!
//! A label behind the eye, off the view, or farther than
//! [`MAX_LABEL_DISTANCE`] is not drawn; of the rest the nearest
//! [`MAX_LABELS`] are, nearest on top; with see-through overlays off, not
//! those the level hides (`occlusion`). Each sits on a dark plate so it
//! reads over the level in the dark and the light themes alike (the level
//! view's colours are the game's, not the theme's).

use eframe::egui;

use super::occlusion::LabelOcclusion;
use super::{FrameOverlay, LabelRole, WorldLabel};
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::editor::selection::{project_to_screen, project_with_matrix};

/// The most labels drawn in one view (the occlusion probe's capacity).
pub use blam_render::render::render_debug_label_occlusion::MAX_LABELS;
/// Labels farther from the eye than this (world units) are not drawn.
pub const MAX_LABEL_DISTANCE: f32 = 120.0;
/// A body label (a comment's text) wraps at this width (points).
pub const BODY_WRAP: f32 = 260.0;

/// A label placed in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedLabel<'a> {
    /// View pixels (top-left origin, y down), as `project_to_screen` gives.
    pub pixel: [f32; 2],
    pub distance: f32,
    pub label: &'a WorldLabel,
}

/// The labels `view` shows, nearest first: in front of the eye, inside the
/// view and within [`MAX_LABEL_DISTANCE`], at most [`MAX_LABELS`].
pub fn place_labels<'a>(view: &View, labels: &'a [WorldLabel]) -> Vec<PlacedLabel<'a>> {
    let cached = !blam_render::render::render::frame_caches_off("campaign_pick");
    place_labels_impl(view, labels, cached)
}

fn place_labels_impl<'a>(view: &View, labels: &'a [WorldLabel], cached: bool) -> Vec<PlacedLabel<'a>> {
    if !cached {
        let mut placed: Vec<_> = project_labels(view, labels, |at| project_to_screen(view, at)).collect();
        placed.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        placed.truncate(MAX_LABELS);
        return placed;
    }

    let matrix = view.view_projection();
    let mut placed: Vec<_> = project_labels(view, labels, |at| project_with_matrix(&matrix, view.size, at)).collect();
    // All labels borrow elements of the same slice, so address order is
    // input order. This matches the stable sort when the cap splits a tie
    // at equal rounded distances, without storing a separate index.
    let nearest_first = |a: &PlacedLabel<'_>, b: &PlacedLabel<'_>| {
        a.distance.total_cmp(&b.distance).then_with(|| std::ptr::from_ref(a.label).addr().cmp(&std::ptr::from_ref(b.label).addr()))
    };
    if placed.len() > MAX_LABELS {
        placed.select_nth_unstable_by(MAX_LABELS, nearest_first);
        placed.truncate(MAX_LABELS);
    }
    placed.sort_unstable_by(nearest_first);
    placed
}

fn project_labels<'a>(
    view: &View,
    labels: &'a [WorldLabel],
    project: impl Fn([f32; 3]) -> Option<[f32; 2]>,
) -> impl Iterator<Item = PlacedLabel<'a>> {
    let [w, h] = view.size.map(|side| side as f32);
    labels.iter().filter_map(move |label| {
        let d: [f32; 3] = std::array::from_fn(|k| label.at[k] - view.position[k]);
        let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if distance > MAX_LABEL_DISTANCE || d[0] * view.forward[0] + d[1] * view.forward[1] + d[2] * view.forward[2] <= 0.0 {
            return None;
        }
        let pixel = project(label.at)?;
        (pixel[0] >= 0.0 && pixel[1] >= 0.0 && pixel[0] <= w && pixel[1] <= h).then_some(PlacedLabel { pixel, distance, label })
    })
}

/// The labels `view` draws of `frame`'s, nearest first: those it places
/// ([`place_labels`]), less, with see-through overlays off, those whose
/// anchor the level covers or that has no answer yet (`occlusion`; Sapien, see-through,
/// draws its label text with no depth test).
pub fn shown_labels<'a>(view: &View, frame: &'a FrameOverlay, occlusion: &LabelOcclusion) -> Vec<PlacedLabel<'a>> {
    let mut placed = place_labels(view, &frame.out.labels);
    if !frame.see_through {
        placed.retain(|placed| !occlusion.hidden(placed.label.at));
    }
    placed
}

/// Paint `frame`'s labels over the view drawn in `rect` from `view` (its
/// pixels are `rect` × the pixels per point). Nothing when the tab turned
/// labels off. `occlusion`: the view's answers to its labels' depth test
/// ([`super::occlusion::request`]).
pub fn draw_labels(ui: &egui::Ui, rect: egui::Rect, view: &View, frame: &FrameOverlay, occlusion: &LabelOcclusion) {
    if !frame.labels || frame.out.labels.is_empty() {
        return;
    }
    let ppp = ui.ctx().pixels_per_point();
    let painter = ui.painter_at(rect);
    let placed = shown_labels(view, frame, occlusion);
    // Farthest first, so the nearest sit on top. A body label goes under
    // the name label at the same point.
    for placed in placed.iter().rev() {
        let label = placed.label;
        let anchor = rect.min + egui::vec2(placed.pixel[0], placed.pixel[1]) / ppp;
        let (font, wrap) = match label.role {
            LabelRole::Name => (egui::FontId::proportional(12.0), f32::INFINITY),
            LabelRole::Index => (egui::FontId::monospace(11.0), f32::INFINITY),
            LabelRole::Body => (egui::FontId::proportional(11.0), BODY_WRAP),
        };
        let [r, g, b, a] = label.colour;
        let colour = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        let galley = painter.layout(label.text.clone(), font, colour, wrap);
        let size = galley.size();
        // A name or index sits above its point; body text hangs below it.
        let top_left = match label.role {
            LabelRole::Body => anchor + egui::vec2(-size.x * 0.5, 3.0),
            LabelRole::Name | LabelRole::Index => anchor + egui::vec2(-size.x * 0.5, -size.y - 3.0),
        };
        let plate = egui::Rect::from_min_size(top_left, size).expand2(egui::vec2(3.0, 1.0));
        // fixed: a backing plate over the 3D view, which no theme colours
        painter.rect_filled(plate, 3.0, egui::Color32::from_black_alpha(150));
        painter.galley(top_left, galley, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_tags::math::RealPoint3d;

    fn label(at: [f32; 3], text: &str) -> WorldLabel {
        WorldLabel { at, text: text.to_owned(), colour: [255; 4], role: LabelRole::Name, subject: None }
    }

    fn view() -> View {
        // At the origin, looking along +x.
        FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 0.0, speed: 1.0 }.view([640, 360])
    }

    /// A label ahead is placed at its projection; one behind the eye is not
    /// (the plan's control), nor one beside the view or past the distance.
    #[test]
    fn labels_behind_the_eye_off_the_view_or_far_are_culled() {
        let view = view();
        let labels = [label([10.0, 0.0, 0.0], "ahead"), label([-10.0, 0.0, 0.0], "behind"), label([1.0, 50.0, 0.0], "beside"), label([MAX_LABEL_DISTANCE + 5.0, 0.0, 0.0], "far")];
        let placed = place_labels(&view, &labels);
        let names: Vec<&str> = placed.iter().map(|p| p.label.text.as_str()).collect();
        assert_eq!(names, ["ahead"], "only the label ahead");
        let p = placed[0].pixel;
        assert!((p[0] - 320.0).abs() < 1.0 && (p[1] - 180.0).abs() < 1.0, "straight ahead is the view's centre: {p:?}");
        assert!(place_labels(&view, &labels[1..2]).is_empty(), "control: a marker behind the eye draws no label");
    }

    #[test]
    fn the_nearest_labels_win_and_come_first() {
        let view = view();
        let labels: Vec<WorldLabel> = (0..MAX_LABELS + 20).rev().map(|i| label([2.0 + i as f32 * 0.1, 0.0, 0.0], &i.to_string())).collect();
        let placed = place_labels(&view, &labels);
        assert_eq!(placed.len(), MAX_LABELS);
        assert_eq!(placed[0].label.text, "0");
        assert!(placed.windows(2).all(|w| w[0].distance <= w[1].distance));
        assert!(!placed.iter().any(|p| p.label.text == (MAX_LABELS + 10).to_string()), "control: a far one past the cap is dropped");
    }

    #[test]
    fn cached_label_projection_keeps_pixel_bits_and_ties_at_the_cap() {
        let mut camera = FlyingCamera { position: RealPoint3d { x: 1.25, y: -2.5, z: 3.0 }, yaw: 0.17, pitch: -0.34, fov_y: 0.0, speed: 1.0 };
        let mut labels = vec![label([-10.0, 0.0, 0.0], "behind"), label([8.0, -2.5, 2.0], "near")];
        labels.extend((0..MAX_LABELS + 9).map(|i| label([10.0, -2.5, 2.0], &format!("tie {i}"))));
        labels.push(label([8.0, -2.5, 2.0], "equally near"));
        for size in [[641, 361], [1, 0], [800, 600]] {
            let view = camera.view(size);
            let expected = place_labels_impl(&view, &labels, false);
            let actual = place_labels_impl(&view, &labels, true);
            assert_eq!(actual, expected);
            for (a, b) in actual.iter().zip(&expected) {
                assert!(std::ptr::eq(a.label, b.label));
                assert_eq!(a.pixel.map(f32::to_bits), b.pixel.map(f32::to_bits));
                assert_eq!(a.distance.to_bits(), b.distance.to_bits());
            }
            if size == [641, 361] {
                assert_eq!(actual.len(), MAX_LABELS);
                assert_eq!(actual[1].label.text, "equally near");
                assert_eq!(actual.last().unwrap().label.text, format!("tie {}", MAX_LABELS - 3));
            }
            camera.yaw += 0.09;
        }
    }
}
