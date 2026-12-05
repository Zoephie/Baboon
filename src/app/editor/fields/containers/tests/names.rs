use super::*;

/// Documentation reflows when its pane changes width, preserving the text's
/// explicit line breaks and its upright monospace styling.
#[test]
fn explanations_wrap_to_the_pane_and_keep_explicit_line_breaks() {
    let docs = crate::app::help::build_def_docs(&locate_definitions_root(), GameId::Halo3, "bitmap");
    let body = docs
        .all_entries()
        .find_map(|entry| match entry {
            DefEntry::Explanation { title, body } if title == "IMPORT DATA" => Some(body.clone()),
            _ => None,
        })
        .expect("the bitmap's IMPORT DATA explanation");
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut row_counts = Vec::new();
    for width in [400.0, 1000.0, 400.0] {
        let mut galley = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0))),
                ..Default::default()
            };
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_foundation_explanation_row(ui, "IMPORT DATA", Some(&body), 0, "import data", None);
                });
            });
            galley = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().contains("Everything below") => Some(text.galley.clone()),
                _ => None,
            });
        }
        let galley = galley.expect("the explanation's text is painted");
        let format = &galley.job.sections[0].format;
        assert_eq!(format.font_id.family, egui::FontFamily::Monospace);
        assert!(!format.italics);
        let written = body.trim_end();
        assert!(written.starts_with("\n\n\n"), "the blank lines it was written with are kept");
        assert_eq!(galley.text(), written, "explicit line breaks and blank lines are retained");
        assert!(galley.size().x <= width - 48.0, "documentation stays within its padded pane");
        row_counts.push(galley.rows.len());
    }
    assert!(row_counts[0] > row_counts[1], "a narrower pane wraps into more rows");
    assert_eq!(row_counts[0], row_counts[2], "resizing back restores the same layout");
}

#[test]
fn screen_flash_explanation_fallback_present() {
    let text = known_explanation_text("screen flash").unwrap();
    assert!(text.contains("There are seven screen flash types"));
    assert!(text.contains("LIGHTEN"));

    assert!(text.contains("DST'"));
}

#[test]
fn internal_placeholder_titles_do_not_leak() {
    assert_eq!(
        inline_function_label("dirty whore", "rumble/low frequency rumble"),
        "function"
    );
    assert_eq!(
        visible_container_title("dirty whore", "rumble/low frequency rumble"),
        "low frequency rumble"
    );
    assert!(is_internal_schema_marker_name("HIDE_GROUP_ID"));
    assert!(is_internal_schema_marker_name("END_HIDE_GROUP_ID"));
    assert!(is_internal_schema_marker_name("whore function"));
}
