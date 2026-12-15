//! The world ruler (P2-E): Sapien's `rul!` tool (`c_world_measure_game_view_
//! message_handler`, H3 `0x1400DE8D0`, `halo3.md` §4): two points on the
//! level, the line between them, end markers and the length label, `%.2f`
//! or `%.5f` under 0.25. Owned by P2-E.
//!
//! Laptop rule: it takes left clicks only. In the Ruler tool mode (key 8,
//! Tools menu, the Measure card) a click on the level sets the first point,
//! the next the second, the one after starts again; while only the first is
//! set the line follows the pointer. A click that hits nothing changes
//! nothing. The Measure card shows the points and clears them.
//!
//! The drawing is an overlay kind on C18 (notes-p2-a.md §1), on by default
//! so the points show as soon as they are set: the line, the end markers,
//! the line to the pointer while one point is set (dynamic: it reads the
//! pointer), and the length as a label at the middle.

use eframe::egui;

use super::{CARD_MEASURE, LabelRole, OverlayCx, OverlayKey, OverlayKind, OverlayOut};
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::model_preview::next::stages::overlay::OverlayLines;

pub const RULER: OverlayKey = OverlayKey("ruler");

/// The ruler's kind (Halo CE's Sapien has none; Baboon offers it in every
/// game, as the Measure card does).
pub const KINDS: &[OverlayKind] = &[OverlayKind { key: RULER, label: "World ruler", card: CARD_MEASURE, games: GameSet::ALL, default_on: true, dynamic: true, build: build_ruler }];

/// The ruler line and its end markers (Sapien's colour is not in the
/// census: [U]; a bright yellow-green that reads on every level).
pub const RULER_COLOUR: [u8; 4] = [200, 255, 64, 255];
/// The line to the pointer before the second point is set.
pub const RULER_PREVIEW_COLOUR: [u8; 4] = [200, 255, 64, 140];
/// Half the size of an end marker's cross.
pub const END_MARKER_HALF: f32 = 0.1;
/// Below this length the label shows five decimals (Sapien's rule).
pub const FINE_BELOW: f32 = 0.25;

/// The tab's ruler: its points, for the level they were taken on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RulerState {
    pub level: u64,
    pub a: Option<[f32; 3]>,
    pub b: Option<[f32; 3]>,
}

impl RulerState {
    /// A click on the level at `point` (`None`: the click hit nothing, and
    /// nothing changes). The first sets A, the second B, the third starts
    /// again at A. Whether it changed.
    pub fn click(&mut self, level: u64, point: Option<[f32; 3]>) -> bool {
        let Some(point) = point else { return false };
        if self.level != level {
            *self = RulerState { level, ..RulerState::default() };
        }
        match (self.a, self.b) {
            (Some(_), None) => self.b = Some(point),
            _ => {
                self.a = Some(point);
                self.b = None;
            }
        }
        true
    }

    /// The two points, when both are set (for `level`).
    pub fn segment(&self, level: u64) -> Option<([f32; 3], [f32; 3])> {
        if self.level != level {
            return None;
        }
        self.a.zip(self.b)
    }

    /// The measured length, when both points are set.
    pub fn length(&self, level: u64) -> Option<f32> {
        self.segment(level).map(|(a, b)| distance(a, b))
    }

    pub fn clear(&mut self) {
        self.a = None;
        self.b = None;
    }
}

pub fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f32>().sqrt()
}

/// Sapien's label: `%.2f`, or `%.5f` under 0.25.
pub fn length_text(length: f32) -> String {
    if length < FINE_BELOW { format!("{length:.5}") } else { format!("{length:.2}") }
}

/// The tab's ruler.
pub fn ruler(ctx: &egui::Context, tab_key: &str) -> RulerState {
    with_tab_state::<RulerState, _>(ctx, tab_key, |state| *state)
}

/// A Ruler-mode click: the panel casts the ray and passes the point it hit.
pub fn click(ctx: &egui::Context, tab_key: &str, level: u64, point: Option<[f32; 3]>) -> bool {
    with_tab_state::<RulerState, _>(ctx, tab_key, |state| state.click(level, point))
}

/// Clear the tab's ruler.
pub fn clear(ctx: &egui::Context, tab_key: &str) {
    with_tab_state::<RulerState, _>(ctx, tab_key, RulerState::clear);
}

/// The ruler's lines: the segment and its end markers, or the first point
/// and a faint line to `pointer` while the second is not set.
pub fn lines_of(state: &RulerState, level: u64, pointer: Option<[f32; 3]>) -> OverlayLines {
    let mut lines = OverlayLines::default();
    if state.level != level {
        return lines;
    }
    match (state.a, state.b) {
        (Some(a), Some(b)) => {
            lines.line(a, b, RULER_COLOUR);
            lines.cross(a, END_MARKER_HALF, RULER_COLOUR);
            lines.cross(b, END_MARKER_HALF, RULER_COLOUR);
        }
        (Some(a), None) => {
            lines.cross(a, END_MARKER_HALF, RULER_COLOUR);
            if let Some(p) = pointer {
                lines.line(a, p, RULER_PREVIEW_COLOUR);
            }
        }
        _ => {}
    }
    lines
}

/// The ruler's lines and its length label (at the segment's middle).
pub fn draw_ruler(out: &mut OverlayOut, state: &RulerState, level: u64, pointer: Option<[f32; 3]>) {
    out.lines.extend(&lines_of(state, level, pointer));
    if let Some((a, b)) = state.segment(level) {
        let middle = std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
        out.label(middle, length_text(distance(a, b)), RULER_COLOUR, LabelRole::Name, None);
    }
}

fn build_ruler(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let state = with_tab_state::<RulerState, _>(cx.ctx, cx.tab_key, |state| *state);
    draw_ruler(out, &state, cx.loaded.id, cx.pointer);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two clicks measure the distance between their points; a third starts
    /// again; a click that hits nothing changes nothing (the control), and
    /// another level's points do not show.
    #[test]
    fn the_ruler_length_is_the_point_distance() {
        let mut ruler = RulerState::default();
        assert!(ruler.click(7, Some([1.0, 2.0, 3.0])));
        assert_eq!(ruler.length(7), None, "one point measures nothing");
        assert!(!ruler.click(7, None), "a miss changes nothing");
        assert!(ruler.click(7, Some([4.0, 6.0, 3.0])));
        assert_eq!(ruler.length(7), Some(5.0));
        assert_eq!(ruler.length(8), None, "another level's points are not this one's");
        // Control: other points, another length.
        ruler.click(7, Some([0.0, 0.0, 0.0]));
        assert_eq!(ruler.b, None, "a third click starts again");
        ruler.click(7, Some([0.0, 0.0, 2.0]));
        assert_eq!(ruler.length(7), Some(2.0));
        // A click on a newly loaded level starts there.
        ruler.click(9, Some([1.0, 1.0, 1.0]));
        assert_eq!((ruler.level, ruler.a, ruler.b), (9, Some([1.0, 1.0, 1.0]), None));
    }

    /// Sapien's two formats, either side of 0.25.
    #[test]
    fn the_label_has_five_decimals_under_a_quarter() {
        assert_eq!(length_text(12.3456), "12.35");
        assert_eq!(length_text(0.25), "0.25");
        assert_eq!(length_text(0.123456), "0.12346");
    }

    /// Both points: the line and two end markers; one point: its marker and
    /// the line to the pointer; none: nothing (the control).
    #[test]
    fn the_ruler_draws_its_line_and_end_markers() {
        let mut ruler = RulerState::default();
        assert!(lines_of(&ruler, 1, Some([0.0; 3])).is_empty());
        ruler.click(1, Some([0.0; 3]));
        let preview = lines_of(&ruler, 1, Some([3.0, 0.0, 0.0]));
        assert_eq!(preview.len(), 4);
        assert_eq!(preview.vertices.last().map(|v| v.position), Some([3.0, 0.0, 0.0]));
        ruler.click(1, Some([0.0, 4.0, 0.0]));
        let both = lines_of(&ruler, 1, None);
        assert_eq!(both.len(), 7);
        assert_eq!((both.vertices[0].position, both.vertices[1].position), ([0.0; 3], [0.0, 4.0, 0.0]));
        // The length rides as a label at the middle.
        let mut out = OverlayOut::default();
        draw_ruler(&mut out, &ruler, 1, None);
        assert_eq!(out.lines.len(), 7);
        assert_eq!((out.labels[0].text.as_str(), out.labels[0].at), ("4.00", [0.0, 2.0, 0.0]));
        let mut none = OverlayOut::default();
        draw_ruler(&mut none, &RulerState::default(), 1, None);
        assert!(none.is_empty());
    }
}
