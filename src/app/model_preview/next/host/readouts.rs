//! The status strip under the scenario viewport: Sapien's status-bar
//! readouts (plan §1.7) with its own strings, the pick description, and an
//! on-screen speed slider (§2.2, so a trackpad never needs the wheel).
//! Owned by P1-B.
//!
//! Formats, from the census:
//! - `Pointer - X : %.2f  Y : %.2f  Z : %.4f`, the world point under the
//!   cursor, updated on pointer motion (H2–H4; CE writes Z with `%.2f`,
//!   `haloce.md` §5).
//! - `Camera - X : %.2f  Y : %.2f  Z : %.2f` (`halo2.md` §5, `halo4.md` §5).
//! - `%dx%d`, the view's size (H2+).
//! - `Camera Speed: %.1fx` up to 10×, then `%dx` (all).
//! - `Camera BSP - %s` / `Camera BSP - NONE` (H4; Baboon shows it for all).
//! - `Instances Selected: %d` (all).

use blam_tags::game::GameId;
use eframe::egui;

use super::input::{ViewportState, with_viewport_state};
use blam_sim::camera::flying_camera::FlyingCamera;
use crate::app::model_preview::next::host::input::bindings::{SPEED_MAX, SPEED_MIN};

/// The speed slider's width in the strip.
const SLIDER_WIDTH: f32 = 110.0;

/// Sapien's pointer readout. CE writes Z to two places, later games four.
pub fn pointer_text(game: Option<GameId>, point: [f32; 3]) -> String {
    let [x, y, z] = point;
    match game {
        Some(GameId::HaloCe) => format!("Pointer - X : {x:.2}  Y : {y:.2}  Z : {z:.2}"),
        _ => format!("Pointer - X : {x:.2}  Y : {y:.2}  Z : {z:.4}"),
    }
}

/// Sapien's camera readout.
pub fn camera_text(camera: &FlyingCamera) -> String {
    let p = camera.position;
    format!("Camera - X : {:.2}  Y : {:.2}  Z : {:.2}", p.x, p.y, p.z)
}

/// The view's size in pixels.
pub fn size_text(size: [u32; 2]) -> String {
    format!("{}x{}", size[0], size[1])
}

/// A speed multiplier as Sapien writes it: one place up to 10×, whole
/// numbers above.
pub fn speed_value(multiplier: f32) -> String {
    if multiplier <= 10.0 { format!("{multiplier:.1}x") } else { format!("{}x", multiplier.round() as i64) }
}

/// Sapien's speed readout.
pub fn speed_text(multiplier: f32) -> String {
    format!("Camera Speed: {}", speed_value(multiplier))
}

/// Sapien's camera-BSP readout: the BSP holding the camera, if any.
pub fn bsp_text(bsp: Option<&str>) -> String {
    match bsp {
        Some(name) => format!("Camera BSP - {name}"),
        None => "Camera BSP - NONE".to_owned(),
    }
}

/// Sapien's selection count.
pub fn selected_text(count: usize) -> String {
    format!("Instances Selected: {count}")
}

/// What the strip shows besides what the viewport state holds.
pub struct StripValues<'a> {
    pub game: Option<GameId>,
    pub camera: &'a FlyingCamera,
    /// The view's size in pixels.
    pub size: [u32; 2],
    /// The camera's BSP's name: `None` outside every BSP.
    pub camera_bsp: Option<&'a str>,
    /// How many instances are selected (P1-C), if a selection exists.
    pub selected: Option<usize>,
    /// The pick description (`panel::describe_pick`) or the hint.
    pub note: Option<&'a str>,
    /// What went wrong drawing the view, if anything: shown first, in the
    /// warning colour, as [`PROBLEM_TEXT`] with the reason on hover.
    pub problem: Option<&'a str>,
}

/// The strip's warning when the view is not fully drawn; its reason is the
/// hover text (and the tab's log).
pub const PROBLEM_TEXT: &str = "Not fully drawn — hover for why";

/// The strip's readouts in order, from the state and `values`.
pub fn strip_texts(state: &ViewportState, values: &StripValues<'_>) -> Vec<String> {
    let mut texts = Vec::with_capacity(7);
    if let Some(point) = state.pointer_world {
        texts.push(pointer_text(values.game, point));
    }
    texts.push(camera_text(values.camera));
    texts.push(size_text(values.size));
    texts.push(speed_text(state.speed.multiplier));
    texts.push(bsp_text(values.camera_bsp));
    if let Some(count) = values.selected {
        texts.push(selected_text(count));
    }
    if let Some(note) = values.note {
        texts.push(note.to_owned());
    }
    texts
}

/// Draw the strip into `rect` for the tab `tab_key`: the readouts left to
/// right, as many as fit, and the speed slider at the right edge. Hidden
/// (nothing drawn) when View > Status readouts is off.
pub fn draw_status_strip(ui: &mut egui::Ui, rect: egui::Rect, tab_key: &str, values: &StripValues<'_>) {
    let state = with_viewport_state(ui.ctx(), tab_key, |state| state.clone());
    if state.prefs.hide_readouts {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
    let slider_rect = egui::Rect::from_min_max(egui::pos2((rect.max.x - SLIDER_WIDTH - 6.0).max(rect.min.x), rect.min.y), rect.max);
    let mut multiplier = state.speed.multiplier;
    let response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(slider_rect.shrink2(egui::vec2(0.0, 2.0))), |ui| {
            ui.spacing_mut().slider_width = SLIDER_WIDTH - 10.0;
            ui.add(egui::Slider::new(&mut multiplier, SPEED_MIN..=SPEED_MAX).logarithmic(true).show_value(false))
                .on_hover_text("Camera speed: drag, or tap Shift / press [ and ]")
        })
        .inner;
    if response.changed() {
        with_viewport_state(ui.ctx(), tab_key, |state| state.speed.set_multiplier(multiplier));
    }
    let font = egui::FontId::proportional(12.0);
    let colour = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    let mut x = rect.min.x + 6.0;
    let limit = slider_rect.min.x - 6.0;
    if let Some(problem) = values.problem {
        let galley = painter.layout_no_wrap(PROBLEM_TEXT.to_owned(), font.clone(), ui.visuals().warn_fg_color);
        let at = egui::pos2(x, rect.center().y - galley.size().y * 0.5);
        let hover = egui::Rect::from_min_size(at, galley.size());
        let width = galley.size().x;
        painter.galley(at, galley, ui.visuals().warn_fg_color);
        ui.interact(hover, ui.scope_id().with((tab_key, "not fully drawn")), egui::Sense::hover()).on_hover_text(problem);
        x += width + 18.0;
    }
    let texts = strip_texts(&state, values);
    let last = texts.len().saturating_sub(1);
    for (i, text) in texts.into_iter().enumerate() {
        let is_note = values.note.is_some() && i == last;
        let galley = painter.layout_no_wrap(text, font.clone(), if is_note { weak } else { colour });
        if x + galley.size().x > limit {
            break;
        }
        let y = rect.center().y - galley.size().y * 0.5;
        let width = galley.size().x;
        painter.galley(egui::pos2(x, y), galley, colour);
        x += width + 18.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::math::RealPoint3d;

    #[test]
    fn readouts_use_sapiens_strings() {
        assert_eq!(pointer_text(Some(GameId::Halo3), [1.0, -2.5, 3.25]), "Pointer - X : 1.00  Y : -2.50  Z : 3.2500");
        // CE writes Z to two places.
        assert_eq!(pointer_text(Some(GameId::HaloCe), [1.0, -2.5, 3.25]), "Pointer - X : 1.00  Y : -2.50  Z : 3.25");
        let camera = FlyingCamera { position: RealPoint3d { x: 10.0, y: 20.5, z: -3.126 }, ..FlyingCamera::default() };
        assert_eq!(camera_text(&camera), "Camera - X : 10.00  Y : 20.50  Z : -3.13");
        assert_eq!(size_text([1280, 720]), "1280x720");
        assert_eq!(speed_text(0.2), "Camera Speed: 0.2x");
        assert_eq!(speed_text(5.0), "Camera Speed: 5.0x");
        assert_eq!(speed_text(10.0), "Camera Speed: 10.0x");
        // Above ten, whole numbers.
        assert_eq!(speed_text(14.0), "Camera Speed: 14x");
        assert_eq!(speed_text(200.0), "Camera Speed: 200x");
        assert_eq!(bsp_text(Some("guardian")), "Camera BSP - guardian");
        assert_eq!(bsp_text(None), "Camera BSP - NONE");
        assert_eq!(selected_text(3), "Instances Selected: 3");
    }

    #[test]
    fn the_pointer_readout_shows_only_after_a_hit() {
        let camera = FlyingCamera::default();
        let values = StripValues { game: Some(GameId::Halo3), camera: &camera, size: [800, 600], camera_bsp: None, selected: Some(0), note: None, problem: None };
        let mut state = ViewportState::default();
        let texts = strip_texts(&state, &values);
        assert!(!texts.iter().any(|t| t.starts_with("Pointer")));
        assert_eq!(texts.len(), 5);
        state.pointer_world = Some([1.0, 2.0, 3.0]);
        let texts = strip_texts(&state, &values);
        assert_eq!(texts[0], "Pointer - X : 1.00  Y : 2.00  Z : 3.0000");
    }
}
