use super::*;

/// A row's display meta shares the definition's text. Help, unit, range and the
/// allowed tag groups used to be copied out of the docs overlay for every visible row,
/// every frame, and thrown away again on the next one -- about four allocations a row
/// for text that never changes (the audit's WP05a-01).
#[test]
fn a_field_row_shares_its_definition_strings() {
    use std::sync::Arc;

    let help: Arc<str> = Arc::from("how far the flag flies");
    let unit: Arc<str> = Arc::from("world units");
    let range: Arc<str> = Arc::from("[0,+inf]");
    let allowed: Arc<[u32]> = Arc::from(vec![u32::from_be_bytes(*b"shdr")]);
    let entry = DefEntry::Field {
        clean_name: "cell width".to_owned(),
        help: Some(help.clone()),
        unit: Some(unit.clone()),
        range: Some(range.clone()),
        tag_reference_allowed: allowed.clone(),
        read_only: true,
        hidden: true,
        slider: None,
    };
    let meta = field_meta_for_entry("cell width", &entry).expect("a field entry");
    assert_eq!(
        meta.help.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&help)),
        "the row copied the definition's help text"
    );
    assert_eq!(
        meta.unit.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&unit)),
        "the row copied the definition's unit"
    );
    assert_eq!(
        meta.range.as_ref().map(Arc::as_ptr),
        Some(Arc::as_ptr(&range)),
        "the row copied the definition's range hint"
    );
    assert_eq!(
        Some(Arc::as_ptr(&meta.tag_reference_allowed)),
        Some(Arc::as_ptr(&allowed)),
        "the row copied the definition's allowed groups"
    );
    // The label is the field's own name -- the one string a row has to build, built
    // from the field rather than the schema, as the merge always did -- and the
    // definition's markers still apply.
    assert_eq!(&*meta.label, "cell width");
    assert!(meta.read_only && meta.advanced, "definition markers still apply");
    assert!(
        field_meta_for_entry("cell width", &DefEntry::Explanation { title: "t".into(), body: "b".into() }).is_none(),
        "an explanation entry is not a field"
    );
}

#[test]
fn a_large_binary_row_borrows_its_payload_and_shows_its_size() {
    let path = "processed pixel data";
    let mut tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/bitmap.json")).unwrap();
    tag.root_mut()
        .field_path_mut(path).unwrap()
        .set(TagFieldData::Data(vec![0xAB; 1 << 20])).unwrap();
    let root = tag.root();
    let field = root.field_path(path).unwrap();
    let Some(RowValue::Data(bytes)) = row_value(field, root.raw()) else {
        panic!("binary field must use the borrowed row");
    };
    assert!(std::ptr::eq(bytes, field.as_data().unwrap()));

    with_test_edit_context(|edit| {
        edit.group_tag = tag.group().tag;
        let ctx = egui::Context::default();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_field(ui, field, path, root.raw(), FieldScope { depth: 0, path_prefix: "" }, edit, RowHints {
                    meta_override: Some(field_display_meta(path)),
                    block_index: None,
                    reference_value_width: 300.0,
                });
            });
        });
        let texts = crate::app::painted_texts(&output);
        assert!(texts.iter().any(|(text, _)| text.contains("1048576 bytes")), "{texts:?}");
        assert!(texts.iter().all(|(text, _)| !text.contains("ABAB") && text.len() < 128));
        assert!(edit.ops.pending.is_empty());
    });
}

use crate::core::source::{load_iostore_container_set, read_entry};

use std::path::{Path, PathBuf};

/// What one frame of [`TextBoxRows`] showed.
struct TextBoxFrame {
    /// Texts in view, as `text@y`, sorted.
    shown: Vec<String>,
    /// How far the field list is scrolled.
    offset: f32,
    /// The text data field's box, and its resize grip.
    text_box: Option<egui::Rect>,
    grip: Option<egui::Rect>,
    /// Where the box's first line is painted.
    first_line: Option<f32>,
}

/// A tag of rows with a text data field `notes` holding `text` between
/// them, drawn in a scroll area as the tag pane draws them, step by step:
/// each step is the scroll offset to set (when it changes) and the events
/// of that frame.
struct TextBoxRows {
    root: std::path::PathBuf,
    tag: TagFile,
}

impl TextBoxRows {
    fn new(text: &str) -> Self {
        let root = crate::core::test_kits::unique_temp_path("data-rows");
        let game = root.join("haloreach_mcc");
        std::fs::create_dir_all(&game).unwrap();
        let mut fields: Vec<String> =
            (0..3).map(|n| format!(r#"{{"type":"long_integer","name":"before_{n}"}}"#)).collect();
        fields.push(r#"{"type":"data","name":"notes","definition":"notes_text"}"#.to_owned());
        fields.extend((0..40).map(|n| format!(r#"{{"type":"long_integer","name":"after_{n:02}"}}"#)));
        fields.push(r#"{"type":"terminator","name":null}"#.to_owned());
        std::fs::write(
            game.join("data_rows.json"),
            format!(
                r#"{{"name":"data_rows","tag":"drow","version":1,"flags":0,"block":"data_rows_block",
                        "blocks":{{"data_rows_block":{{"max_count":1,"struct":"data_rows_struct"}}}},
                        "structs":{{"data_rows_struct":{{"guid":"00112233445566778899aabbccddeeff","size":192,"fields":[{}]}}}},
                        "datas":{{"notes_text":{{"flags":2,"alignment_bits":0,"max_size":65536}}}}}}"#,
                fields.join(",")
            ),
        )
        .unwrap();
        let mut tag = TagFile::new(game.join("data_rows.json")).unwrap();
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        tag.root_mut().field_path_mut("notes").unwrap().set(TagFieldData::Data(bytes)).unwrap();
        Self { root, tag }
    }

    fn run(&self, culling: bool, steps: &[(f32, Vec<egui::Event>)]) -> Vec<TextBoxFrame> {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        // The edit context's lifetime is the helper's own; test code may leak.
        let heights: &'static mut RowHeights = Box::leak(Box::default());
        let root: &'static std::path::Path = Box::leak(self.root.clone().into_boxed_path());
        let mut frames = Vec::new();
        with_test_edit_context(|edit| {
            edit.definitions_root = Some(root);
            edit.game = Some(GameId::HaloReach);
            edit.group_tag = self.tag.group().tag;
            // Rows are keyed by positional field path: `notes` is field 3.
            let grip_id = edit
                .widget_id(("data_text", &format!("{}|notes#3", edit.tag_key)))
                .with("resize")
                .with("__resize_corner");
            edit.rows.heights = Some(heights);
            for (index, (offset, events)) in steps.iter().enumerate() {
                edit.rows.heights.as_deref_mut().unwrap().begin(
                    RowHeightsBasis { layout: crate::core::document::LayoutStamp { document: 0, revision: 0 }, width: 900.0, pixels_per_point: 1.0, expert_mode: false, filtering: false, filter: 0 },
                    culling,
                );
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 500.0))),
                    time: Some(index as f64 / 30.0),
                    events: events.clone(),
                    ..Default::default()
                };
                let (mut shown_offset, mut grip) = (0.0, None);
                let output = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        // As the tag pane's: full width, so its floating scroll
                        // bar runs down the right edge.
                        let mut area = crate::app::ScrollArea::vertical().auto_shrink([false, false]);
                        // Set only when a step moves it, as a user's scroll does.
                        if index == 0 || steps[index - 1].0 != *offset {
                            area = area.vertical_scroll_offset(*offset);
                        }
                        shown_offset = area
                            .show(ui, |ui| {
                                draw_fields_with_docs(ui, &self.tag.root(), FieldScope { depth: 0, path_prefix: "" }, edit, None);
                            })
                            .state
                            .clamped_offset()
                            .y;
                        // Read in the pass: egui forgets widgets once it ends.
                        grip = ui.ctx().read_response(grip_id).map(|response| response.rect);
                    });
                });
                let texts = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if clipped.clip_rect.contains(text.pos) => Some((text.galley.text().to_owned(), text.pos.y)),
                    _ => None,
                });
                // Every input shares this fill. The multiline box is
                // taller than this fixture's single-line fields.
                let box_fill = foundation_input();
                fn filled(shape: &egui::Shape, fill: egui::Color32) -> Option<egui::Rect> {
                    match shape {
                        egui::Shape::Rect(rect) if rect.fill == fill
                            && rect.rect.height() > BUTTON_HEIGHT => Some(rect.rect),
                        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| filled(shape, fill)),
                        _ => None,
                    }
                }
                let text_box = output.shapes.iter().find_map(|clipped| filled(&clipped.shape, box_fill));
                let mut shown = Vec::new();
                let mut first_line = None;
                for (text, y) in texts {
                    if text.starts_with("line 00") {
                        first_line = Some(y);
                    }
                    shown.push(format!("{text}@{y:.0}"));
                }
                shown.sort();
                frames.push(TextBoxFrame { shown, offset: shown_offset, text_box, grip, first_line });
            }
        });
        frames
    }

    /// Steps that settle, then drag the box's grip down by `by`.
    fn drag_grip(&self, by: f32) -> Vec<(f32, Vec<egui::Event>)> {
        let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
        let grip = self.run(false, &steps).last().unwrap().grip.expect("the text box has a resize grip").center();
        let press = |pos: egui::Pos2, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for step in 1..=3 {
            steps.push((0.0, vec![egui::Event::PointerMoved(grip - egui::vec2(30.0, 30.0) * (1.0 - step as f32 / 3.0))]));
        }
        steps.push((0.0, vec![press(grip, true)]));
        for step in 1..=6 {
            steps.push((0.0, vec![egui::Event::PointerMoved(grip + egui::vec2(0.0, by * step as f32 / 6.0))]));
        }
        steps.push((0.0, vec![press(grip + egui::vec2(0.0, by), false)]));
        steps.push((0.0, Vec::new()));
        steps
    }
}

impl Drop for TextBoxRows {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn numbered_lines(count: usize) -> String {
    (0..count).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\r\n")
}

fn top_of(frame: &TextBoxFrame, label: &str) -> f32 {
    frame
        .shown
        .iter()
        .find_map(|shown| shown.strip_prefix(&format!("{label}@")).map(|y| y.parse().unwrap()))
        .unwrap_or_else(|| panic!("{label} is not in view: {:?}", frame.shown))
}

/// A text data field's box resized by its grip changes its row's height,
/// and rows out of view are stood in for by the height they had when last
/// drawn. Resizing only happens with the row on screen, so the height kept
/// for it follows; scrolled away and back, every row shows where it would
/// with nothing skipped.
#[test]
fn a_resized_text_box_keeps_hidden_rows_in_place() {
    let rows = TextBoxRows::new(&numbered_lines(30));
    let mut steps = rows.drag_grip(150.0);
    let resized = steps.len() - 1;
    // Scrolled until the data row is above the view, then back.
    steps.extend([(900.0, Vec::new()), (900.0, Vec::new())]);
    let scrolled = steps.len() - 1;
    steps.extend([(0.0, Vec::new()), (0.0, Vec::new())]);
    let back = steps.len() - 1;

    let culled = rows.run(true, &steps);
    let all = rows.run(false, &steps);
    let grown = top_of(&culled[resized], "after_00") - top_of(&culled[2], "after_00");
    assert!(grown > 100.0, "the grip drag grew the box by {grown}");
    for (step, name) in [(resized, "resized"), (scrolled, "scrolled away"), (back, "scrolled back")] {
        assert_eq!(culled[step].shown, all[step].shown, "{name}: rows show where drawing every row puts them");
    }
}

/// The grip is the box's own corner, and the box grows no bigger than its
/// text: dragged far past it, it stops where the text ends.
#[test]
fn a_text_box_grows_no_bigger_than_its_text() {
    let rows = TextBoxRows::new(&numbered_lines(30));
    let frames = rows.run(false, &rows.drag_grip(2000.0));
    let settled = &frames[2];
    let (text_box, grip) = (settled.text_box.unwrap(), settled.grip.unwrap());
    assert!(
        (grip.max - text_box.max).length() < 1.0,
        "the grip {grip:?} is not at the box's corner {text_box:?}"
    );
    assert!(text_box.width() <= 900.0 - DATA_TEXT_EDGE_GAP, "{text_box:?}");
    let grown = frames.last().unwrap().text_box.unwrap();
    assert!(grown.height() > settled.text_box.unwrap().height() + 100.0, "the box didn't grow: {grown:?}");
    // As tall as its 30 lines and their padding, and no taller.
    let ctx = egui::Context::default();
    let mut row_height = 0.0;
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        row_height = ui.fonts_mut(|fonts| fonts.row_height(&FontId::monospace(12.0)));
    });
    let text_height = 30.0 * row_height + 2.0 * DATA_TEXT_PADDING.y;
    assert!(
        (grown.height() - text_height).abs() < 2.0,
        "dragged far past its text, the box is {} tall, its text {text_height}",
        grown.height()
    );
}

/// The wheel over a box whose text can still scroll moves only the box;
/// over a box that shows all its text, it moves the pane.
#[test]
fn the_wheel_scrolls_a_text_box_or_the_pane_never_both() {
    let wheel = |dy: f32| egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    };
    for (lines, box_scrolls) in [(60, true), (3, false)] {
        let rows = TextBoxRows::new(&numbered_lines(lines));
        let mut steps: Vec<(f32, Vec<egui::Event>)> = (0..3).map(|_| (0.0, Vec::new())).collect();
        let text_box = rows.run(false, &steps).last().unwrap().text_box.unwrap();
        let over = text_box.center();
        steps.push((0.0, vec![egui::Event::PointerMoved(over)]));
        // Well past the end of the box's 60 lines: what it can't use
        // used to scroll the pane on.
        for _ in 0..40 {
            steps.push((0.0, vec![egui::Event::PointerMoved(over), wheel(-40.0)]));
        }
        steps.extend((0..20).map(|_| (0.0, Vec::new())));
        let frames = rows.run(false, &steps);
        let (before, after) = (&frames[3], frames.last().unwrap());
        // How far the text sits into its box: the box's own scroll.
        let into_box = |frame: &TextBoxFrame| {
            frame.first_line.unwrap_or(f32::NEG_INFINITY) - frame.text_box.unwrap().top()
        };
        let box_moved = into_box(before) - into_box(after) > 1.0;
        if box_scrolls {
            assert!(box_moved, "{lines} lines: the box didn't scroll");
            assert_eq!(after.offset, 0.0, "{lines} lines: the pane scrolled along with the box");
        } else {
            assert!(after.offset > 1.0, "{lines} lines: the wheel didn't scroll the pane");
        }
    }
}

/// A data field gets the function editor when its definition says it
/// holds a function, not when its bytes happen to parse as one: a Halo 3
/// bitmap's processed pixels did, and showed a function editor.
#[test]
fn only_function_data_gets_the_function_editor() {
    let function = blam_tags::default_function_definition_bytes(blam_tags::io::Endian::Le);
    let painted = |group: &str, path: &str| {
        let mut tag = TagFile::new(crate::app::test_definition_path(&format!("halo3_mcc/{group}.json"))).unwrap();
        tag.root_mut().field_path_mut(path).unwrap().set(TagFieldData::Data(function.clone())).unwrap();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut texts = Vec::new();
        with_test_edit_context(|edit| {
            for _ in 0..2 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    // Keep the editor below the tag's preceding fields visible.
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 2000.0))),
                    ..Default::default()
                }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        crate::app::ScrollArea::vertical().show(ui, |ui| {
                            draw_fields_with_docs(ui, &tag.root(), FieldScope { depth: 0, path_prefix: "" }, edit, None);
                        });
                    });
                });
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
        });
        texts
    };
    let bitmap = painted("bitmap", "processed pixel data");
    assert!(!bitmap.iter().any(|text| text == "Function Type"), "a bitmap's pixels drew a function editor");
    assert!(bitmap.iter().any(|text| text.starts_with("Data size:")), "{bitmap:?}");
    let widget = painted("gui_widget_color_animation_definition", "default function/data");
    assert!(widget.iter().any(|text| text == "Function Type"), "a function field drew no function editor: {widget:?}");
}

/// Halo 3's `left/right bleed` shows its name as written (with `/`, as
/// Foundation does, not the `\` of its addressable name) and its range
/// closed, though the definition leaves the `[` open.
#[test]
fn a_field_name_shows_as_written_with_its_range_closed() {
    let tag = TagFile::new(crate::app::test_definition_path("halo3_mcc/sound_mix.json")).unwrap();
    let docs: &'static _ = Box::leak(Box::new(crate::app::help::build_def_docs(
        &locate_definitions_root(),
        GameId::Halo3,
        "sound_mix",
    )));
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let mut texts = Vec::new();
    with_test_edit_context(|edit| {
        edit.docs = Some(docs);
        edit.rows.expand_all = Some(true);
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 6000.0))),
                ..Default::default()
            };
            let output = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_fields_with_docs(ui, &tag.root(), FieldScope { depth: 0, path_prefix: "" }, edit, None);
                });
            });
            texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
    });
    assert!(texts.iter().any(|t| t == "left/right bleed"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("left\\right")), "{texts:?}");
    assert!(
        texts.iter().any(|t| t == "real [0 = no bleed, 1 = swap left/right, 0.5 = mono]"),
        "{texts:?}"
    );
}

/// A tag's field names have lost their trailing `*` and `!` (shipped
/// tags store them stripped, and so do layouts built from the
/// definitions), so read-only and hidden come from the definition. A `!`
/// field shows only in expert mode, and a `*` field is marked read-only.
#[test]
fn read_only_and_hidden_come_from_the_definition() {
    let root = crate::core::test_kits::unique_temp_path("marker-definitions");
    let game = root.join("haloreach_mcc");
    std::fs::create_dir_all(&game).unwrap();
    std::fs::write(
        game.join("marker_test.json"),
        r#"{"name":"marker_test","tag":"mrkt","version":1,"flags":0,"block":"marker_test_block",
                "blocks":{"marker_test_block":{"max_count":1,"struct":"marker_test_struct"}},
                "structs":{"marker_test_struct":{"guid":"0123456789abcdef0123456789abcdef","size":12,
                  "fields":[{"type":"long_integer","name":"visible"},{"type":"long_integer","name":"locked*"},
                            {"type":"long_integer","name":"secret!"},{"type":"custom","name":"editor hook"},
                            {"type":"terminator","name":null}]}}}"#,
    )
    .unwrap();
    let tag = TagFile::new(game.join("marker_test.json")).unwrap();
    assert!(
        tag.root().fields().all(|field| !field.name().contains(['*', '!'])),
        "the tag's own names should be stripped, as a shipped tag's are"
    );
    // The edit context's lifetime is the helper's own; test code may leak.
    let docs: &'static _ =
        Box::leak(Box::new(crate::app::help::build_def_docs(&root, GameId::HaloReach, "marker_test")));
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::app::foundation_fonts());
    let texts = |expert_mode: bool| -> Vec<String> {
        let mut texts = Vec::new();
        with_test_edit_context(|edit| {
            edit.docs = Some(docs);
            edit.expert_mode = expert_mode;
            for _ in 0..2 {
                let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_fields_with_docs(
                            ui,
                            &tag.root(),
                            FieldScope { depth: 0, path_prefix: "" },
                            edit,
                            None,
                        );
                    });
                });
                // Read-only values fade as a whole, including their text.
                texts = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if text.galley.text() == "0"
                            && text.galley.rows.iter().flat_map(|row| &row.visuals.mesh.vertices)
                                .any(|vertex| vertex.color == text_dark().gamma_multiply(0.5)) =>
                            Some("<dimmed value>".to_owned()),
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect();
            }
        });
        texts
    };
    let normal = texts(false);
    assert!(normal.iter().any(|t| t == "visible"), "{normal:?}");
    assert!(normal.iter().any(|t| t == "locked"), "{normal:?}");
    assert!(!normal.iter().any(|t| t == "secret"), "a `!` field shows outside expert mode: {normal:?}");
    // Only the read-only field has dimmed value text, with no extra note.
    assert_eq!(
        normal.iter().filter(|t| *t == "<dimmed value>").count(),
        1,
        "only the `*` field is dimmed: {normal:?}"
    );
    assert!(!normal.iter().any(|t| t == "read-only"), "a read-only note: {normal:?}");
    let expert = texts(true);
    assert!(expert.iter().any(|t| t == "secret"), "expert mode hides a `!` field: {expert:?}");
    for texts in [&normal, &expert] {
        assert!(
            !texts.iter().any(|t| t == "editor hook" || t.starts_with("custom [")),
            "a custom field, which nothing here draws, is shown: {texts:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A field link opens the definition section holding its target, and leaves every other
/// section (and every section while nothing links or filters) to its own state.
#[test]
fn a_field_link_opens_the_section_holding_its_target() {
    let link = |tag_key: &str| -> &'static FieldNav {
        Box::leak(Box::new(FieldNav {
            kit: KitId(0),
            tag_key: tag_key.to_owned(),
            field_path: "emitters#0[2]/particle lifespan#7".to_owned(),
            block_indices: Vec::new(),
            glow_until: 0.0,
        }))
    };
    let holding = ["emitters#0[0]/particle starting count#6", "emitters#0[0]/particle lifespan#7"]
        .map(str::to_owned);
    let elsewhere = ["emitters#0[0]/emitter name#0".to_owned()];
    with_test_edit_context(|edit| {
        assert_eq!(edit.section_open(&holding, false), None, "nothing links or filters");
        edit.rows.nav = Some(link("test"));
        assert_eq!(edit.section_open(&holding, false), Some(true), "its target is inside");
        assert_eq!(edit.section_open(&elsewhere, false), None, "its target is not");
        edit.rows.nav = Some(link("another tag"));
        assert_eq!(edit.section_open(&holding, false), None, "a link into another tag");
    });
}

static PAKS: std::sync::LazyLock<&'static str> =
    std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));

/// Mirrors how the editor builds paths: the inherited-parent chain
/// contributes a name-only prefix, leaves add `name#ordinal`.
fn collect(st: blam_tags::TagStruct<'_>, prefix: &str, out: &mut Vec<String>, depth: usize) {
    if depth > 6 {
        return;
    }
    for (chain_struct, chain_prefix) in crate::app::editor::fields::inherited_struct_chain(st) {
        let base = if chain_prefix.is_empty() {
            prefix.to_string()
        } else if prefix.is_empty() {
            chain_prefix
        } else {
            format!("{prefix}/{chain_prefix}")
        };
        for field in chain_struct.fields() {
            if crate::app::editor::fields::is_inherited_parent_name(field.name()) {
                continue;
            }
            let path = crate::app::editor::append_field_path_for(&base, &field);
            if let Some(block) = field.as_block() {
                if let Some(child) = block.element(0) {
                    collect(child, &format!("{path}[0]"), out, depth + 1);
                }
            } else if let Some(child) = field.as_struct() {
                collect(child, &path, out, depth + 1);
            } else if field.value().is_some() {
                out.push(path);
            }
        }
    }
}

#[test]
fn every_ui_field_path_resolves_on_campaign_evolved_vehicles() {
    if !Path::new(*PAKS).exists() {
        crate::core::test_kits::skip_missing("BLAM_TEST_CE", Path::new(*PAKS));
        return;
    }
    let defs = Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
    let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
    let loaded =
        load_iostore_container_set(PathBuf::from(*PAKS), &names, &defs).expect("mount");
    let vehicles: Vec<_> = loaded
        .entries
        .iter()
        .filter(|e| e.display_path.ends_with(".vehicle"))
        .cloned()
        .collect();
    eprintln!("{} vehicle tags", vehicles.len());

    let mut total = 0usize;
    let mut broken: Vec<(String, String)> = Vec::new();
    for entry in vehicles.iter().take(8) {
        let Ok(mut tag) = read_entry(&loaded.source, entry) else {
            continue;
        };
        let mut paths = Vec::new();
        collect(tag.root(), "", &mut paths, 0);
        total += paths.len();
        for path in &paths {
            let mut root = tag.root_mut();
            if root.field_path_mut(path).is_none() {
                broken.push((entry.display_path.clone(), path.clone()));
            }
        }
    }
    eprintln!("checked {total} paths; UNRESOLVABLE {}", broken.len());
    for (tagname, p) in broken.iter().take(30) {
        eprintln!("  {tagname}  ->  {p}");
    }
    assert!(broken.is_empty(), "{} unresolvable paths", broken.len());
}

/// A struct's planned rows in brief: `name` for a field, and
/// `[title: rows]` for a section, padding and markers left out.
fn planned(rows: &[PlannedRow<'_>], entries: &[DefEntry]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row {
            PlannedRow::Field(field, _) => shows_as_a_row(field).then(|| field.name().to_owned()),
            PlannedRow::Explanation(_) => None,
            PlannedRow::Section(index, rows) => {
                let DefEntry::SectionStart { title, tint } = &entries[*index] else {
                    panic!("a section starts at a section entry");
                };
                Some(format!("[{title} {tint:?}: {}]", planned(rows, entries).join(", ")))
            }
        })
        .collect()
}

#[test]
fn a_struct_that_only_wraps_a_function_is_one_function_group() {
    let defs = locate_definitions_root();
    let mut tag = TagFile::new(defs.join("halo3_mcc/area_screen_effect.json")).unwrap();
    tag.root_mut().field_path_mut("screen effects").unwrap().as_block_mut().unwrap().add_element();
    let effect = tag.root().field_path("screen effects").unwrap().as_block().unwrap().element(0).unwrap();
    // The falloff struct holds only its Mapping: its function is lifted out.
    let falloff = effect.field_path("distance falloff").unwrap().as_struct().unwrap();
    let (_, data_path) = lone_wrapped_function(falloff, "screen effects[0]/distance falloff").unwrap();
    assert!(
        data_path.starts_with("screen effects[0]/distance falloff/") && data_path.ends_with("/data"),
        "{data_path}"
    );
    // A struct with fields of its own beside a function is not.
    assert!(lone_wrapped_function(effect, "screen effects[0]").is_none());
}

#[test]
fn definition_sections_hold_their_fields_and_a_whole_struct_section_folds_away() {
    let defs = locate_definitions_root();
    // An emitter: its name, then the four green sections Guerilla shows.
    let mut tag = TagFile::new(defs.join("halo3_mcc/effect.json")).unwrap();
    for path in ["events", "events[0]/particle systems", "events[0]/particle systems[0]/emitters"] {
        tag.root_mut().field_path_mut(path).unwrap().as_block_mut().unwrap().add_element();
    }
    let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "effect");
    let emitters = tag.root().field_path("events[0]/particle systems[0]/emitters").unwrap();
    let emitter = emitters.as_block().unwrap().element(0).unwrap();
    let entries = docs.entries_for_struct(&emitter);
    let rows = planned(&plan_rows(&emitter, entries, None, None, false), entries);
    assert_eq!(rows[0], "emitter name", "{rows:#?}");
    let sections: Vec<&str> = rows[1..]
        .iter()
        .filter_map(|row| row.strip_prefix('[')?.split(':').next())
        .collect();
    assert_eq!(
        sections,
        ["EMITTER SETTINGS Green", "EMISSION SETTINGS Green", "PARTICLE MOTION Green", "PARTICLE APPEARANCE Green"],
        "{rows:#?}"
    );
    assert!(
        rows[2].contains("particle starting count") && rows[2].contains("particle lifespan"),
        "{rows:#?}"
    );
    // A custom presentation's fields take no sections.
    let ordinals: Vec<usize> = emitter.fields_all().map(|field| field.ordinal()).collect();
    let selected = plan_rows(&emitter, entries, None, Some(&ordinals), false);
    assert!(selected.iter().all(|row| matches!(row, PlannedRow::Field(..))));

    // A unit: `$$$ UNIT $$$` holds everything, so it folds away, and the
    // uncoloured sections inside it are blue.
    let tag = TagFile::new(defs.join("halo3_mcc/biped.json")).unwrap();
    let docs = crate::app::help::build_def_docs(&defs, GameId::Halo3, "biped");
    let (unit, _) = inherited_struct_chain(tag.root())
        .into_iter()
        .find(|(st, _)| st.definition().name() == "unit_struct_definition")
        .expect("a biped inherits a unit");
    let entries = docs.entries_for_struct(&unit);
    let parent = inherited_parent_field_name(unit);
    let rows = planned(&plan_rows(&unit, entries, parent, None, false), entries);
    assert!(rows.iter().all(|row| !row.contains("UNIT")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.starts_with("[pings Blue: ")), "{rows:#?}");
    assert!(rows.iter().any(|row| row.starts_with("[melee damage Blue: ")), "{rows:#?}");
    assert!(rows.iter().any(|row| !row.starts_with('[')), "fields outside sections stay plain: {rows:#?}");
}

/// Reach's task areas: the definitions mark `zone^*!` and `area^*!` hidden
/// and read-only. The objectives editor's task panel (`reveal_task_areas`)
/// shows and edits them, to pick by hand as H3, ODST and H4 do; Tag Fields
/// (the flag off) keeps the definitions' rule, so they stay hidden and
/// read-only unless expert mode, as in Foundation. `yaw` is untouched by
/// either.
#[test]
fn reach_task_areas_show_zone_and_area_only_in_the_objectives_editor() {
    let defs = locate_definitions_root();
    let mut tag = TagFile::new(defs.join("haloreach_mcc/scenario.json")).unwrap();
    for path in ["ai objectives", "ai objectives[0]/tasks", "ai objectives[0]/tasks[0]/areas"] {
        tag.root_mut().field_path_mut(path).unwrap().as_block_mut().unwrap().add_element();
    }
    let docs = crate::app::help::build_def_docs(&defs, GameId::HaloReach, "scenario");
    let areas = tag.root().field_path("ai objectives[0]/tasks[0]/areas").unwrap();
    let area = areas.as_block().unwrap().element(0).unwrap();
    assert_eq!(area.name(), "zone_set_block_struct");
    let entries = docs.entries_for_struct(&area);
    let meta_of = |rows: &[PlannedRow<'_>], name: &str| -> FieldDisplayMeta {
        rows.iter()
            .find_map(|row| match row {
                PlannedRow::Field(field, meta) if field.name() == name => Some(meta.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no planned row for `{name}`"))
            .unwrap_or_else(|| panic!("`{name}` took no definition meta"))
    };

    // Tag Fields: hidden (`advanced`, shown only in expert mode) and
    // read-only (editable only in expert mode), as the definitions say.
    let tag_fields = plan_rows(&area, entries, None, None, false);
    for name in ["zone", "area"] {
        let meta = meta_of(&tag_fields, name);
        assert!(meta.advanced && meta.read_only, "Tag Fields `{name}`: advanced {}, read-only {}", meta.advanced, meta.read_only);
    }
    // The objectives editor's task panel: shown and editable.
    let task_panel = plan_rows(&area, entries, None, None, true);
    for name in ["zone", "area"] {
        let meta = meta_of(&task_panel, name);
        assert!(!meta.advanced && !meta.read_only, "task panel `{name}`: advanced {}, read-only {}", meta.advanced, meta.read_only);
    }
    for rows in [&tag_fields, &task_panel] {
        let yaw = meta_of(rows, "yaw");
        assert!(!yaw.advanced && !yaw.read_only, "`yaw`: advanced {}, read-only {}", yaw.advanced, yaw.read_only);
    }
}
