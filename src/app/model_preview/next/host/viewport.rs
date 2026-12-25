//! Where the level view goes in its rect ([`view_rect`]), what is painted over
//! its picture that no overlay owns ([`draw_view_marks`]), and the camera
//! moves that the Camera card and the toolbar's menus offer. What the pointer
//! and the keys do to the camera is [`super::input`]'s.

use blam_sim::camera::flying_camera::{FlyingCamera, STAND_OFF_DISTANCE};
use blam_sim::game::game_rules::GameRules;
use blam_tags::game::GameId;
use eframe::egui;

use super::input::gestures::PressKind;
use super::input::{SpaceClaim, ViewportState};
use crate::app::model_preview::next::camera::{Focus, frame_flying};
use crate::app::model_preview::prefs::ViewportPrefs;

/// Lock aspect ratio's shape (H3+ Sapien locks the game view's aspect to the
/// game's own window, 16:9 in MCC).
pub const LOCKED_ASPECT: f32 = 16.0 / 9.0;

/// Why Go To and Orbit did nothing, for the Log card.
pub const NOTHING_SELECTED: &str = "Nothing is selected: select something first.";

/// The largest rect of `aspect` (width / height) centered in `rect`.
pub fn letterbox(rect: egui::Rect, aspect: f32) -> egui::Rect {
    let (width, height) = (rect.width().max(1.0), rect.height().max(1.0));
    let size = if width / height > aspect { egui::vec2(height * aspect, height) } else { egui::vec2(width, width / aspect) };
    egui::Rect::from_center_size(rect.center(), size)
}

/// Where the level view draws in `rect`: all of it, or 16:9 inside it
/// while Lock aspect ratio is on.
pub fn view_rect(prefs: &ViewportPrefs, rect: egui::Rect) -> egui::Rect {
    if prefs.lock_aspect { letterbox(rect, LOCKED_ASPECT) } else { rect }
}

/// Go To Selection (CE, live everywhere in Baboon): stand back from the
/// selection along the view, 2.5 wu as Sapien does, further when the
/// selection would not fit the view. Refused with nothing selected.
pub fn go_to_focus(camera: &mut FlyingCamera, focus: Option<Focus>, game: Option<GameId>) -> Result<(), &'static str> {
    frame_flying(camera, focus.ok_or(NOTHING_SELECTED)?, GameRules::of(game).camera);
    Ok(())
}

/// Start or stop orbiting the selection (CE "attach camera to unit", H2
/// "follow object"): while on, a look turns the camera about the selection.
/// Whether it is now on; refused, and off, with nothing selected.
pub fn toggle_orbit(
    state: &mut ViewportState,
    camera: &mut FlyingCamera,
    focus: Option<Focus>,
    game: Option<GameId>,
) -> Result<bool, &'static str> {
    if state.orbit.take().is_some() {
        return Ok(false);
    }
    let focus = focus.ok_or(NOTHING_SELECTED)?;
    camera.face(focus.center, GameRules::of(game).camera.pitch_limit);
    state.orbit = Some(focus.center);
    Ok(true)
}

/// Open Snap Camera (Halo 4's Sapien, dialog 295, Ctrl+G), its fields
/// prefilled with the selection's center, else the point 2.5 wu ahead (so Go
/// leaves the camera where it is).
pub fn open_snap(state: &mut ViewportState, camera: &FlyingCamera, focus: Option<Focus>) {
    let ahead = {
        let f = camera.forward();
        let p = camera.position;
        [p.x + f[0] * STAND_OFF_DISTANCE, p.y + f[1] * STAND_OFF_DISTANCE, p.z + f[2] * STAND_OFF_DISTANCE]
    };
    state.snap = Some(focus.map_or(ahead, |focus| focus.center));
}

/// What the level view paints over its picture: the rubber band of a box
/// select in flight and the tool's Space hint. Call it after the picture was
/// put into `ui`, or the picture covers them (it is painted in the order
/// shapes were added).
pub fn draw_view_marks(ui: &egui::Ui, rect: egui::Rect, state: &ViewportState, space_claim: Option<SpaceClaim>) {
    let pointer = ui.input(|input| input.pointer.latest_pos());
    draw_rubber_band(ui, rect, state, pointer);
    if let Some(claim) = space_claim {
        ui.painter_at(rect).text(
            rect.left_top() + egui::vec2(8.0, 6.0),
            egui::Align2::LEFT_TOP,
            claim.hint(),
            egui::FontId::proportional(12.0),
            ui.visuals().weak_text_color(),
        );
    }
}

/// The rubber band of a box select in flight.
fn draw_rubber_band(ui: &egui::Ui, rect: egui::Rect, state: &ViewportState, pointer: Option<egui::Pos2>) {
    let Some(press) = state.gestures.press else { return };
    let Some(pointer) = pointer else { return };
    if !press.dragging || press.kind != PressKind::Select {
        return;
    }
    let band = egui::Rect::from_two_pos(press.origin, pointer);
    let painter = ui.painter_at(rect);
    let stroke = ui.visuals().selection.stroke;
    painter.rect_filled(band, 0.0, ui.visuals().selection.bg_fill.gamma_multiply(0.25));
    painter.rect_stroke(band, 0.0, egui::Stroke::new(1.0, stroke.color), egui::StrokeKind::Middle);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_keeps_the_locked_aspect() {
        let wide = letterbox(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 400.0)), LOCKED_ASPECT);
        assert!((wide.width() / wide.height() - LOCKED_ASPECT).abs() < 1e-4 && wide.height() == 400.0);
        let tall = letterbox(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 1000.0)), LOCKED_ASPECT);
        assert!((tall.width() / tall.height() - LOCKED_ASPECT).abs() < 1e-4 && tall.width() == 400.0);
    }

    /// Orbit needs something to turn about, and the same button ends it
    /// without one.
    #[test]
    fn orbit_starts_on_a_selection_and_ends_without_one() {
        let mut state = ViewportState::default();
        let mut camera = FlyingCamera::default();
        assert_eq!(toggle_orbit(&mut state, &mut camera, None, Some(GameId::Halo3)), Err(NOTHING_SELECTED));
        let focus = Focus { center: [4.0, 0.0, 0.0], radius: 1.0 };
        assert_eq!(toggle_orbit(&mut state, &mut camera, Some(focus), Some(GameId::Halo3)), Ok(true));
        assert_eq!(state.orbit, Some(focus.center));
        assert_eq!(toggle_orbit(&mut state, &mut camera, None, Some(GameId::Halo3)), Ok(false));
        assert_eq!(state.orbit, None);
    }
}
