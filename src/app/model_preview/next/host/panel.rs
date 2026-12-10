//! The preview panel under wgpu. Owned by B-4.
//!
//! The GL preview's panel dispatches here when the host is installed
//! (`model_preview/panel/layout.rs`), before it starts a GL load job or
//! queues a GL viewport, so no GL callback is ever painted under wgpu.
//! Until the level view (stage 2) a scenario tab shows the synthetic scene in
//! the route A viewport, and any other previewable tab a note that it is
//! not on the new renderer yet.

use eframe::egui;

use super::state::host;
use super::viewport::draw_viewport;

/// The least height the panel takes, as the GL preview's.
const MIN_PANEL_HEIGHT: f32 = 360.0;

/// What a tab not yet on the new renderer shows.
pub const NOT_YET_NOTE: &str = "This tag is not on the new renderer yet.";
/// The caption over the synthetic scene.
pub const SYNTHETIC_CAPTION: &str = "New renderer (wgpu): a synthetic scene. The level view comes next.";

/// Whether the group (its tag and its name in the tag's game) is a
/// scenario, which the new renderer draws.
pub fn is_scenario(group_tag: u32, group_name: Option<&str>) -> bool {
    group_tag == u32::from_be_bytes(*b"scnr") && group_name.is_none_or(|name| name == "scenario")
}

/// Draw the preview panel for the tag `tag_key` under wgpu. `group_tag` and
/// `group_name` are its group's, as its game names it.
pub fn draw_panel(ui: &mut egui::Ui, tag_key: &str, group_tag: u32, group_name: Option<&str>) {
    let size = egui::vec2(ui.available_width().max(1.0), ui.available_height().max(MIN_PANEL_HEIGHT));
    let (page, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let failure = host(ui.ctx()).and_then(|host| host.failure.clone());
    let note = |ui: &mut egui::Ui, text: &str, color: egui::Color32| {
        ui.painter().text(page.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), color);
    };
    if let Some(failure) = failure {
        note(ui, &format!("The new renderer could not start: {failure}"), ui.visuals().error_fg_color);
        return;
    }
    if !is_scenario(group_tag, group_name) {
        note(ui, NOT_YET_NOTE, ui.visuals().weak_text_color());
        return;
    }
    let caption_height = 20.0;
    let caption = egui::Rect::from_min_size(page.min, egui::vec2(page.width(), caption_height));
    ui.painter().text(
        caption.left_center() + egui::vec2(4.0, 0.0),
        egui::Align2::LEFT_CENTER,
        SYNTHETIC_CAPTION,
        egui::FontId::proportional(12.0),
        ui.visuals().weak_text_color(),
    );
    let view = egui::Rect::from_min_max(egui::pos2(page.min.x, caption.max.y), page.max);
    if view.width() >= 1.0 && view.height() >= 1.0 {
        draw_viewport(ui, view, tag_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_scenario_is_drawn() {
        let scnr = u32::from_be_bytes(*b"scnr");
        assert!(is_scenario(scnr, Some("scenario")));
        assert!(is_scenario(scnr, None));
        assert!(!is_scenario(u32::from_be_bytes(*b"sbsp"), Some("scenario_structure_bsp")));
        assert!(!is_scenario(u32::from_be_bytes(*b"hlmt"), Some("model")));
        assert!(!is_scenario(scnr, Some("something_else")));
    }
}
