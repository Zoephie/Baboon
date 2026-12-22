//! The world grid at the cursor's height (P2-E; a Baboon extra, plan
//! §1.5). Owned by P2-E.
//!
//! A square of lines in the world's XY plane at the height of the level
//! under the pointer, centred under it and snapped to the spacing, fading
//! towards its edge. It follows the pointer's last hit (the viewport probes
//! once per pointer move, `ViewportState::pointer_world`), keeps its place
//! when the pointer leaves the level, and can hold its height while the
//! pointer moves on. An overlay kind on C18 (notes-p2-a.md §1), dynamic (it
//! reads the pointer): its toggle is on the Measure card and in the View
//! menu; the spacing and the held height are the card's. Its build keeps
//! the grid's last place in the tab's [`GridState`] (its own tab state).

use eframe::egui;

use super::{CARD_MEASURE, OverlayCx, OverlayKey, OverlayKind, OverlayOut};
use crate::app::model_preview::next::host::sidebar::GameSet;
use crate::app::model_preview::next::host::state::with_tab_state;
use blam_render::render::render_debug::OverlayLines;

pub const GRID: OverlayKey = OverlayKey("grid");

pub const KINDS: &[OverlayKind] = &[OverlayKind { key: GRID, label: "Grid at cursor height", card: CARD_MEASURE, games: GameSet::ALL, default_on: false, dynamic: true, build: build_grid }];

/// The spacings offered, world units.
pub const SPACINGS: [f32; 7] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0];
/// The default spacing.
pub const DEFAULT_SPACING: f32 = 1.0;
/// Cells from the centre to the edge.
pub const HALF_CELLS: i32 = 20;
/// The grid's colour (its alpha falls to 0 at the edge).
pub const GRID_COLOUR: [u8; 3] = [210, 210, 210];
/// The alpha at the centre.
pub const CENTRE_ALPHA: f32 = 150.0;
/// Every this many lines is drawn brighter.
pub const MAJOR_EVERY: i32 = 10;

/// The tab's grid (shown or not is its kind's toggle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridState {
    pub spacing: f32,
    /// Keep the height the grid has while the pointer moves on.
    pub hold_height: bool,
    /// The last point under the pointer the grid took: x and y place it,
    /// z is its height.
    pub at: Option<[f32; 3]>,
}

impl Default for GridState {
    fn default() -> Self {
        Self { spacing: DEFAULT_SPACING, hold_height: false, at: None }
    }
}

impl GridState {
    /// Follow the point under the pointer (`None`: the pointer is off the
    /// level, and the grid stays).
    pub fn follow(&mut self, pointer: Option<[f32; 3]>) {
        let Some(p) = pointer else { return };
        self.at = Some(match (self.hold_height, self.at) {
            (true, Some(held)) => [p[0], p[1], held[2]],
            _ => p,
        });
    }
}

/// The grid's lines about `at` (x, y the centre, z the height) with
/// `spacing`: [`HALF_CELLS`] cells each way from the snapped centre, each
/// line in cell-long pieces whose alpha falls with distance from the centre.
pub fn grid_lines(at: [f32; 3], spacing: f32) -> OverlayLines {
    let mut lines = OverlayLines::default();
    if spacing.is_nan() || spacing <= 0.0 || !at.iter().all(|v| v.is_finite()) {
        return lines;
    }
    let snap = |v: f32| (v / spacing).round();
    let (cx, cy, z) = (snap(at[0]) as i64, snap(at[1]) as i64, at[2]);
    let half = HALF_CELLS as f32;
    let alpha = |u: f32, v: f32, major: bool| {
        let fall = (1.0 - (u * u + v * v).sqrt() / half).clamp(0.0, 1.0);
        let base = if major { CENTRE_ALPHA * 1.6 } else { CENTRE_ALPHA };
        (base * fall).min(255.0) as u8
    };
    let colour = |a: u8| [GRID_COLOUR[0], GRID_COLOUR[1], GRID_COLOUR[2], a];
    for line in -HALF_CELLS..=HALF_CELLS {
        let major_x = (cx + i64::from(line)).rem_euclid(i64::from(MAJOR_EVERY)) == 0;
        let major_y = (cy + i64::from(line)).rem_euclid(i64::from(MAJOR_EVERY)) == 0;
        for step in -HALF_CELLS..HALF_CELLS {
            let (s0, s1) = (step as f32, (step + 1) as f32);
            let l = line as f32;
            // A line of constant x, from y = s0 to s1 (cells from the centre).
            let world = |u: f32, v: f32| [(cx as f32 + u) * spacing, (cy as f32 + v) * spacing, z];
            push(&mut lines, world(l, s0), world(l, s1), colour(alpha(l, s0, major_x)), colour(alpha(l, s1, major_x)));
            // And one of constant y.
            push(&mut lines, world(s0, l), world(s1, l), colour(alpha(s0, l, major_y)), colour(alpha(s1, l, major_y)));
        }
    }
    lines
}

/// One piece, unless it is invisible at both ends.
fn push(lines: &mut OverlayLines, a: [f32; 3], b: [f32; 3], ca: [u8; 4], cb: [u8; 4]) {
    use blam_render::render::render_debug::OverlayVertex;
    if ca[3] == 0 && cb[3] == 0 {
        return;
    }
    lines.vertices.push(OverlayVertex { position: a, colour: ca });
    lines.vertices.push(OverlayVertex { position: b, colour: cb });
}

/// The tab's grid.
pub fn grid(ctx: &egui::Context, tab_key: &str) -> GridState {
    with_tab_state::<GridState, _>(ctx, tab_key, |state| *state)
}

/// Change the tab's grid.
pub fn set_grid(ctx: &egui::Context, tab_key: &str, grid: GridState) {
    with_tab_state::<GridState, _>(ctx, tab_key, |state| *state = grid);
}

/// The grid this frame: it follows the pointer's last hit, nothing until
/// it has had one.
fn build_grid(cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let state = follow_pointer(cx);
    if let Some(at) = state.at {
        out.lines.extend(&grid_lines(at, state.spacing));
    }
}

pub(super) fn follow_pointer(cx: &OverlayCx<'_>) -> GridState {
    with_tab_state::<GridState, _>(cx.ctx, cx.tab_key, |state| {
        state.follow(cx.pointer);
        *state
    })
}

/// The spacing's name in the card.
pub fn spacing_label(spacing: f32) -> String {
    format!("{spacing} wu")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line lies at the cursor's height, spaced by the spacing from a
    /// snapped centre; the centre is opaque and the edge clear.
    #[test]
    fn the_grid_lies_at_the_cursor_height() {
        let lines = grid_lines([3.4, -7.6, 12.5], 0.5);
        assert!(!lines.is_empty());
        for v in &lines.vertices {
            assert_eq!(v.position[2], 12.5);
            for k in 0..2 {
                let cells = v.position[k] / 0.5;
                assert!((cells - cells.round()).abs() < 1e-3, "{:?} is off the 0.5 grid", v.position);
            }
        }
        let near = lines.vertices.iter().find(|v| (v.position[0] - 3.5).abs() < 1e-4 && (v.position[1] + 7.5).abs() < 1e-4).expect("a line through the snapped centre");
        assert!(near.colour[3] > 100);
        assert!(lines.vertices.iter().all(|v| (v.position[0] - 3.5).abs() <= 10.0 + 1e-3));
        // Control: another spacing spaces it otherwise (no line at x = 3.5
        // on a 2 wu grid).
        let coarse = grid_lines([3.4, -7.6, 12.5], 2.0);
        assert!(!coarse.is_empty());
        assert!(coarse.vertices.iter().all(|v| (v.position[0] - 3.5).abs() > 1e-3));
    }

    /// The grid follows the pointer's height; a miss keeps it; held, a new
    /// point moves it across but not up or down. Never pointed at the level,
    /// it has nowhere to be (the control).
    #[test]
    fn the_grid_follows_the_pointer_and_holds_its_height() {
        let mut state = GridState::default();
        state.follow(None);
        assert_eq!(state.at, None);
        state.follow(Some([1.0, 2.0, 3.0]));
        assert_eq!(state.at, Some([1.0, 2.0, 3.0]));
        state.follow(None);
        assert_eq!(state.at, Some([1.0, 2.0, 3.0]), "off the level the grid stays");
        state.hold_height = true;
        state.follow(Some([5.0, 6.0, 40.0]));
        assert_eq!(state.at, Some([5.0, 6.0, 3.0]));
        state.hold_height = false;
        state.follow(Some([5.0, 6.0, 40.0]));
        assert_eq!(state.at, Some([5.0, 6.0, 40.0]));
    }

    /// A bad spacing or point draws nothing.
    #[test]
    fn a_bad_spacing_draws_nothing() {
        assert!(grid_lines([0.0; 3], 0.0).is_empty());
        assert!(grid_lines([f32::NAN, 0.0, 0.0], 1.0).is_empty());
    }
}
