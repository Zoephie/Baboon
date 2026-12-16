//! The theme colour behind a preview. The ground grid and its line colours
//! are the renderer's (`blam_render::render::render_debug`).

use eframe::egui;

/// The clear color of the preview, shared with the scene target.
/// The theme's panel color, so a preview sits in the UI around it.
pub(in crate::app::model_preview) fn preview_background(visuals: &egui::Visuals) -> [f32; 3] {
    let [r, g, b, _] = visuals.panel_fill.to_array();
    [r, g, b].map(|channel| channel as f32 / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_debug::{background_is_dark, grid_line_color};

    #[test]
    fn the_background_is_the_theme_s_and_grid_lines_stay_visible_on_it() {
        for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
            let background = preview_background(&visuals);
            assert_eq!(background_is_dark(background), visuals.dark_mode);
            let line = grid_line_color(background);
            let (line, background) = (line[0], background[0]);
            assert!((line - background).abs() > 0.05);
            assert_eq!(line > background, visuals.dark_mode);
        }
    }
}
