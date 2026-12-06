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

/// The fallback is the definitions' own `screen flash` explanation, word for
/// word, in every game that has one.
#[test]
fn screen_flash_explanation_fallback_matches_the_definitions() {
    let fallback = known_explanation_text("screen flash").unwrap();
    for game in ["haloce_mcc", "halo2_mcc", "halo3_mcc", "halo3odst_mcc"] {
        let path = locate_definitions_root().join(game).join("damage_effect.json");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut found = Vec::new();
        let mut stack = vec![&json];
        while let Some(value) = stack.pop() {
            match value {
                serde_json::Value::Object(map) => {
                    if map.get("type").and_then(|kind| kind.as_str()) == Some("explanation")
                        && map.get("name").and_then(|name| name.as_str()) == Some("screen flash")
                        && let Some(text) = map.get("definition").and_then(|text| text.as_str())
                    {
                        found.push(text.to_owned());
                    }
                    stack.extend(map.values());
                }
                serde_json::Value::Array(items) => stack.extend(items),
                _ => {}
            }
        }
        assert!(!found.is_empty(), "{game}: damage_effect has a screen flash explanation");
        for text in found {
            assert_eq!(text, fallback, "{game}: the fallback is the definition's text");
        }
    }
    assert!(known_explanation_text("screen flash type").is_none());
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
