use crate::core::format::TagNameIndexExt as _;
use super::*;
use crate::app::browser::{draw_entry_row, EntryRow};
use crate::app::editor::fields::with_test_edit_context;
use super::super::with_test_shader_grid;

/// A colour function's alpha is read by neither engine, so the picker
/// that creates one offers no alpha and shows the colour opaque.
#[test]
fn a_new_colour_function_offers_no_alpha() {
    let target = ShaderFunctionCreateTarget::ExistingParameter {
        animated_block_path: "parameters[0]/animated parameters".to_owned(),
        output: FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Color),
    };
    let popup = shader_color_create_popup("tag", "tint", 1.0, 0.5, 0.25, 0.25, &target);
    assert_eq!(popup.color32().a(), 255);
}

/// A row whose range would create its function adds an element, so a
/// structure-locked tag shows its Range box disabled; a function that
/// is already there stays editable in place.
#[test]
fn a_range_that_would_create_a_function_is_read_only_on_a_locked_tag() {
    let function = TagFunction::parse(&decode_hex(&constant_function_hex(1.0)).unwrap()).unwrap();
    let create = ShaderRangeControl {
        owner: ShaderRangeOwner::Create(ShaderFunctionCreateTarget::ExistingParameter {
            animated_block_path: "material parameters[0]/function parameters".to_owned(),
            output: FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Value),
        }),
        function: function.clone(),
    };
    let existing = ShaderRangeControl {
        owner: ShaderRangeOwner::Field("material parameters[0]/function parameters[0]/function/data".to_owned()),
        function,
    };
    assert!(!create.editable(true, true));
    assert!(create.editable(true, false));
    assert!(existing.editable(true, true));
    assert!(!existing.editable(false, false));
}

/// An override whose starting value doesn't read is refused with a word
/// on the status line, not created as black.
#[test]
fn an_override_from_an_unreadable_color_is_refused_rather_than_written_black() {
    let mut sinks = crate::app::editor::state::EditSinks::default();
    let mut status = Status::default();
    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
    edit.status = Some(&mut status);
    let row_edit = ShaderRowEdit {
        path: Some("parameters".to_owned()),
        current: "not a color".to_owned(),
        kind: ShaderRowEditKind::H2CreateTemplateColor {
            parameters_block_path: "parameters".to_owned(),
            parameter_name: "tint".to_owned(),
            parameter_type: Halo2ShaderParameterType::Bitmap,
            field: "color".to_owned(),
        },
    };
    assert!(!push_shader_override_create(&mut edit, &row_edit));
    assert!(edit.ops.h2_shader_param_ops.is_empty());
    drop(edit);
    assert!(status.text().contains("not a color"), "{status}");
}

/// A row's bitmap thumbnail is not decoded in the draw: the first frame
/// gets none, and a later one the texture a worker made. Needs a Halo 3
/// kit's `tags` folder in `BLAM_TEST_H3EK`.
#[test]
fn a_shader_rows_thumbnail_is_decoded_off_the_draw() {
    let tags: &'static std::path::Path = Box::leak(crate::core::test_kits::h3ek_tags().into_boxed_path());
    if !tags.join("shaders/default_bitmaps/bitmaps/alpha_grey50.bitmap").is_file() {
        eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags folder");
        return;
    }
    // Leaked, as `tags` is: the edit context borrows what it is given for as
    // long as itself.
    let source = crate::core::source::TagSource::LooseFolder {
        root: tags.to_path_buf(),
        game: Some(GameId::Halo3),
        definitions_root: locate_definitions_root(),
    };
    let kit: &'static _ = Box::leak(Box::new(crate::core::source::store::tag_kit(&source, &locate_definitions_root())));
    let ctx = egui::Context::default();
    let thumbnails: &'static _ = Box::leak(Box::new(crate::app::browser::Thumbnails::new(&ctx)));
    with_test_edit_context(|edit| {
        edit.tags_root = Some(tags);
        edit.tags = Some(kit);
        edit.thumbnails = thumbnails;
        let group = u32::from_be_bytes(*b"bitm");
        let reference = r"shaders\default_bitmaps\bitmaps\alpha_grey50";
        let mut found = Vec::new();
        let started = std::time::Instant::now();
        loop {
            let mut thumb = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                thumb = shader_bitmap_thumbnail(ui, edit, group, reference);
            });
            output.textures_delta.clear();
            found.push(thumb.is_some());
            if thumb.is_some() || started.elapsed() > std::time::Duration::from_secs(10) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(found.first(), Some(&false), "the first frame decoded in the draw");
        assert_eq!(found.last(), Some(&true), "the worker's thumbnail never arrived");
    });
}

#[test]
fn shader_function_groups_reclaim_missing_previews_and_fit_in_split_views() {
    for width in [440.0, 500.0, 700.0, 1100.0] {
      let mut range_lefts = Vec::new();
      for graph in [false, true] {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let mut row = empty_shader_grid_row();
        row.label = "split_function".to_owned();
        row.is_overridden = true;
        row.edit = Some(ShaderRowEdit {
            path: Some("parameters[0]/animated parameters[0]/function/data".to_owned()),
            current: "1.0".to_owned(),
            kind: ShaderRowEditKind::FunctionScalar {
                block_path: "parameters[0]/animated parameters".to_owned(), block_index: 0,
            },
        });
        let mut editor = TagFunctionEditor::from_function(
            h2_tag_function(&h2_constant_scalar_function_data(1.0, None)).unwrap());
        if graph { editor.set_function_type(FunctionType::Spline).unwrap(); }
        row.function = Some(FunctionView::from_function(editor.function().clone()));
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 400.0))),
            ..Default::default()
        }, |ui| with_test_shader_grid(true, |edit| {
            let input = if graph {
                edit.widget_id(("shader_input_name", &row.label))
            } else {
                let buffer_key = row.edit.as_ref().unwrap().draft_key(edit.tag_key, &row.label);
                edit.widget_id(("shader_fn_scalar", &buffer_key))
            };
            let range = edit.widget_id(("shader_range_name", &row.label));
            let value_left = ui.cursor().left() + shader_label_width(ui) + shader_default_width(ui, false) + 12.0;
            draw_shader_grid_row(ui, &row, 0, &mut None, &mut None, edit);
            let input = ctx.read_response(input).unwrap().rect;
            let range = ctx.read_response(range).unwrap().rect;
            if !graph {
                assert!((input.left() - value_left).abs() < 1.0,
                    "A function without a preview must use the group's left edge: {input:?}, expected {value_left}");
            }
            assert!(input.width() >= 39.0);
            assert!(range.width() >= 39.0);
            assert!(range.right() <= width - 4.0, "Function inputs must stay inside a split pane");
            range_lefts.push(range.left());
        }));
      }
      assert_eq!(range_lefts[0], range_lefts[1], "Range controls stay aligned with or without a preview");
    }
}

#[test]
fn shader_graph_and_color_previews_open_their_editors() {
    for graph in [true, false] {
        let ctx = egui::Context::default();
        let mut row = empty_shader_grid_row();
        row.label = "preview_test".to_owned();
        row.is_overridden = true;
        if graph {
            let mut editor = TagFunctionEditor::from_function(
                h2_tag_function(&h2_constant_scalar_function_data(1.0, None)).unwrap(),
            );
            editor.set_function_type(FunctionType::Spline).unwrap();
            row.function = Some(FunctionView::from_function(editor.function().clone()));
        } else {
            row.edit = Some(ShaderRowEdit {
                path: Some("parameters[0]/color".to_owned()),
                current: "1,0,0.5,1".to_owned(),
                kind: ShaderRowEditKind::ColorField { argb: true },
            });
        }
        let mut color_popup = None;
        let mut function_popup = None;
        let mut frame = |events| crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 600.0))),
                events,
                ..Default::default()
            },
            |ui| with_test_shader_grid(true, |edit| {
                draw_shader_grid_row(ui, &row, 0, &mut color_popup, &mut function_popup, edit);
            }),
        );
        frame(Vec::new());
        let output = frame(Vec::new());
        let center = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if (rect.rect.width() - 96.0).abs() < 0.1 => Some(rect.rect.center()),
            _ => None,
        }).expect("preview button is drawn");
        if graph {
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text)
                    if text.galley.text() == "Input" && text.pos.x > center.x + 48.0
            )), "the input field follows the preview in the override column");
        }
        frame(vec![egui::Event::PointerMoved(center)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        if graph {
            assert_eq!(function_popup.as_ref().unwrap().tag_key(), "test");
            assert!(color_popup.is_none());
        } else {
            assert!(color_popup.is_some());
            assert!(function_popup.is_none());
        }
    }
}

#[test]
fn cached_function_row_uses_the_current_theme_background() {
    let ctx = egui::Context::default();
    let mut row = empty_shader_grid_row();
    // The model holds function data, while the renderer resolves its
    // background from the current theme on every draw.
    let mut editor = TagFunctionEditor::from_function(
        h2_tag_function(&h2_constant_scalar_function_data(1.0, None)).unwrap(),
    );
    editor.set_function_type(FunctionType::Linear).unwrap();
    row.function = Some(FunctionView::from_function(editor.function().clone()));
    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        with_test_shader_grid(true, |edit| {
            draw_shader_grid_row(ui, &row, 0, &mut None, &mut None, edit);
        });
    });
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Rect(rect)
            if rect.fill == material_function_row() && rect.rect.width() > 300.0
    )));
}

/// Draws `row` in a Simplified grid frame by frame, as a user would see
/// it, collecting what it asks of the tag.
struct SimplifiedRow {
    /// A 900×300 focused screen at 60 frames a second.
    driver: crate::app::test_support::HeadlessDriver,
    sinks: EditSinks,
    /// The row's text box, from the last frame.
    text_box: egui::Rect,
    /// Field edits, values given to new parameters, and resets, asked
    /// for so far.
    pending: Vec<(String, String)>,
    created: Vec<String>,
    /// Every field of every parameter created so far, as (field, value).
    created_fields: Vec<(String, String)>,
    /// Classic Halo 2 shader parameter edits asked for so far.
    h2_ops: Vec<H2ShaderParamOp>,
    resets: usize,
    /// The texts painted in the last frame.
    texts: Vec<String>,
    /// Set by [`Self::flush`]: the next frame commits what a save would, as
    /// field edits in `pending`, without the box losing focus.
    flush: bool,
    /// Draws the Classic grid rather than the Simplified one.
    classic: bool,
    /// The game the row's tag is from.
    game: GameId,
}

impl SimplifiedRow {
    fn new() -> Self {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        Self {
            driver: crate::app::test_support::HeadlessDriver::new()
                .with_context(ctx)
                .with_screen(Vec2::new(900.0, 300.0))
                .with_time_step(1.0 / 60.0),
            classic: false,
            game: GameId::Halo3,
            sinks: EditSinks::default(),
            text_box: egui::Rect::NOTHING,
            pending: Vec::new(),
            created: Vec::new(),
            created_fields: Vec::new(),
            h2_ops: Vec::new(),
            resets: 0,
            texts: Vec::new(),
            flush: false,
        }
    }

    fn frame(&mut self, row: &ShaderGridRow, events: Vec<egui::Event>) {
        self.drive(row, |driver, draw| {
            driver.frame(events, draw);
        });
    }

    /// Run `drive` against the driver, each frame it draws drawing `row`
    /// and collecting what the row asked of the tag.
    fn drive(
        &mut self,
        row: &ShaderGridRow,
        drive: impl FnOnce(&mut crate::app::test_support::HeadlessDriver, &mut dyn FnMut(&mut egui::Ui)),
    ) {
        let Self { driver, sinks, text_box, pending, created, created_fields, h2_ops, resets, texts, flush, classic, game } = self;
        let (classic, game) = (*classic, *game);
        let mut flush = std::mem::take(flush);
        drive(driver, &mut |ui: &mut egui::Ui| {
            *text_box = egui::Rect::NOTHING;
            // Only the first frame commits what a save would.
            let flush = std::mem::take(&mut flush);
            egui::CentralPanel::default().show(ui, |ui| {
                let mut edit = FieldEditContext::read_only(sinks, "test", "test");
                edit.game = Some(game);
                edit.editable = true;
                edit.shader_grid_classic = classic;
                draw_shader_grid_row(ui, row, 0, &mut None, &mut None, &mut edit);
                let key = row.edit.as_ref().unwrap().draft_key("test", &row.label);
                for id in [
                    edit.widget_id(("shader_text", &key)),
                    edit.widget_id(("shader_create_scalar", &row.label)),
                    edit.widget_id(("structural_ref", "text", &key)),
                    edit.widget_id(("shader_bitmap", "text", &key)),
                ] {
                    if let Some(response) = ui.ctx().read_response(id) {
                        *text_box = response.rect;
                    }
                }
                if flush {
                    for (_, ops) in edit.buffers.take_uncommitted(DraftFlush::All) {
                        let ops = ops.expect("a flushed draft builds its edits");
                        pending.extend(ops.pending.into_iter().map(|edit| (edit.path, edit.input)));
                    }
                }
                pending.extend(edit.ops.pending.drain(..).map(|edit| (edit.path, edit.input)));
                for op in edit.ops.shader_param_ops.drain(..) {
                    for field in op.initial_fields {
                        if field.field == "real" {
                            created.push(field.input.clone());
                        }
                        created_fields.push((field.field, field.input));
                    }
                }
                h2_ops.append(&mut edit.ops.h2_shader_param_ops);
                *resets += edit.ops.block_ops.drain(..).count();
            });
        });
        *texts = driver.labels.iter().map(|(text, _)| text.clone()).collect();
    }

    /// One frame that commits every uncommitted draft, as a save does.
    fn flush(&mut self, row: &ShaderGridRow) {
        self.flush = true;
        self.frame(row, Vec::new());
    }

    fn click(&mut self, row: &ShaderGridRow, at: egui::Pos2) {
        self.drive(row, |driver, draw| driver.click_at(at, draw));
    }

    fn right_click(&mut self, row: &ShaderGridRow, at: egui::Pos2) {
        self.drive(row, |driver, draw| {
            driver.slide_to(at, draw);
            driver.press(egui::PointerButton::Secondary, draw);
        });
    }

    fn key(&mut self, row: &ShaderGridRow, key: egui::Key) {
        self.drive(row, |driver, draw| driver.key(key, egui::Modifiers::NONE, draw));
    }

    /// Where the first text painted exactly `text` landed on the last frame.
    fn find(&self, text: &str) -> egui::Rect {
        self.driver
            .labels
            .iter()
            .find(|(label, _)| label == text)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("no {text:?} in {:?}", self.texts))
    }
}

/// A number parameter: the shader's own (a field), or the default it
/// builds with until a value creates the parameter.
fn simplified_scalar_row(current: &str, overridden: bool) -> ShaderGridRow {
    let mut row = empty_shader_grid_row();
    row.label = "roughness".to_owned();
    row.default_cell = Some(shader_default_value_cell("0.5".to_owned()));
    row.value_cell = shader_value_cell(current.to_owned());
    row.is_overridden = overridden;
    row.edit = Some(ShaderRowEdit {
        path: overridden.then(|| "parameters[0]/real".to_owned()),
        current: current.to_owned(),
        kind: if overridden {
            ShaderRowEditKind::Scalar
        } else {
            ShaderRowEditKind::CreateScalarParam {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: "roughness".to_owned(),
                parameter_type: ShaderParameterKind::RenderMethod(RenderMethodParameterType::Real),
                field: "real",
                seed: Vec::new(),
            }
        },
    });
    row
}

/// A Simplified value at its default is an empty box with the default as
/// its hint: clicking in and out changes nothing, and typing gives the
/// row a value of its own.
#[test]
fn a_simplified_default_changes_only_once_typed_over() {
    let row = simplified_scalar_row("0.5", false);
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    assert!(view.texts.iter().any(|text| text == "0.5"), "the default shows as the hint: {:?}", view.texts);
    assert!(!view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
    assert!(view.text_box.is_positive(), "the value is a text box straight away");

    // In and out again: no value of its own, no undo step.
    let inside = view.text_box.center();
    view.click(&row, inside);
    view.click(&row, egui::pos2(880.0, 280.0));
    view.frame(&row, Vec::new());
    assert!(view.pending.is_empty() && view.created.is_empty(), "{:?} {:?}", view.pending, view.created);

    view.click(&row, inside);
    view.frame(&row, vec![egui::Event::Text("2".to_owned())]);
    view.key(&row, egui::Key::Enter);
    assert_eq!(view.created, ["2"], "typing replaces the hint; it isn't added to the default");
}

/// Emptying a Simplified box that holds the row's own value and leaving
/// it resets the row to its default rather than writing an empty value.
#[test]
fn emptying_a_simplified_value_resets_it_to_the_default() {
    let row = simplified_scalar_row("2", true);
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    view.click(&row, view.text_box.right_center() - Vec2::new(4.0, 0.0));
    view.key(&row, egui::Key::Backspace);
    view.key(&row, egui::Key::Enter);
    assert!(view.pending.is_empty(), "an empty value isn't written: {:?}", view.pending);
    assert_eq!(view.resets, 1, "the row goes back to its default");

    // A box at its default, emptied after typing, just shows the hint again.
    let row = simplified_scalar_row("0.5", false);
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    view.click(&row, view.text_box.center());
    view.frame(&row, vec![egui::Event::Text("7".to_owned())]);
    view.key(&row, egui::Key::Backspace);
    view.key(&row, egui::Key::Enter);
    assert!(view.created.is_empty() && view.resets == 0, "{:?} {}", view.created, view.resets);
}

/// A Simplified box emptied and then flushed by a save (or close, or
/// scrolling off) while still focused commits nothing, as Enter would not;
/// the kept commit used to write the empty text (PR142-C1-shader-09).
#[test]
fn an_emptied_simplified_value_flushed_by_a_save_writes_nothing() {
    let row = simplified_scalar_row("2", true);
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    view.click(&row, view.text_box.right_center() - Vec2::new(4.0, 0.0));
    view.frame(&row, vec![egui::Event::Text("3".to_owned())]);
    view.key(&row, egui::Key::Backspace);
    view.key(&row, egui::Key::Backspace);
    view.flush(&row);
    assert!(view.pending.is_empty(), "no empty value is written: {:?}", view.pending);
}

/// A row the shader always has -- here its definition reference -- has no
/// default to go back to, so emptying its box writes the empty value (none,
/// for a reference) as Classic does. Simplified used to treat every emptied
/// box as a reset, and on these rows Enter then did nothing at all.
#[test]
fn emptying_a_row_with_no_default_writes_none() {
    let mut row = empty_shader_grid_row();
    row.label = "definition".to_owned();
    row.value_cell = shader_value_cell("shaders\\shader".to_owned());
    row.edit = Some(ShaderRowEdit {
        path: Some("definition".to_owned()),
        current: "shaders\\shader".to_owned(),
        kind: ShaderRowEditKind::StructuralRef {
            group_tag: u32::from_be_bytes(*b"rmdf"),
            extension: "render_method_definition",
        },
    });
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    // The box's left end: a reference row's Browse and Open sit at its right.
    view.click(&row, view.text_box.left_center() + Vec2::new(8.0, 0.0));
    view.frame(&row, vec![egui::Event::Key {
        key: egui::Key::A, physical_key: None, pressed: true, repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]);
    view.key(&row, egui::Key::Backspace);
    view.key(&row, egui::Key::Enter);
    assert_eq!(view.resets, 0, "there is no default to reset to");
    assert!(view.text_box.is_positive(), "the reference box was not found, so nothing was typed in it");
    assert_eq!(view.pending, [("definition".to_owned(), String::new())], "the emptied reference was not written");
}

/// A field the shader always has (Halo 2's standard parameters) is its
/// own value even when it isn't marked overridden: it shows in full, and
/// typing at its end adds to it rather than replacing a hint.
#[test]
fn a_field_the_shader_always_has_shows_as_its_own_value() {
    let mut row = simplified_scalar_row("1", true);
    row.is_overridden = false;
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    view.click(&row, view.text_box.right_center() - Vec2::new(4.0, 0.0));
    view.frame(&row, vec![egui::Event::Text("2".to_owned())]);
    view.key(&row, egui::Key::Enter);
    assert_eq!(view.pending, [("parameters[0]/real".to_owned(), "12".to_owned())]);
}

/// A value of a row's own shows its default on hover, and the Classic
/// grid keeps its Default column and Override Default.
#[test]
fn simplified_and_classic_grids_differ_only_in_how_defaults_show() {
    let mut row = simplified_scalar_row("2", true);
    assert_eq!(shader_default_hover(&row).as_deref(), Some("Default: 0.5"));
    row.template = Some(RowTemplate { supplies: true, ..RowTemplate::default() });
    assert_eq!(shader_default_hover(&row).as_deref(), Some("Default (from template): 0.5"));

    let row = simplified_scalar_row("0.5", false);
    let mut view = SimplifiedRow::new();
    view.classic = true;
    view.frame(&row, Vec::new());
    assert!(view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
    view.classic = false;
    view.frame(&row, Vec::new());
    assert!(!view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
}

/// A string id the shader sets (its `material name`) is a text box in
/// Simplified, and typing over it writes the field.
#[test]
fn a_simplified_string_id_writes_what_is_typed() {
    let mut row = empty_shader_grid_row();
    row.label = "material_name".to_owned();
    row.default_cell = Some(shader_default_value_cell("default_material".to_owned()));
    row.value_cell = shader_value_cell("metal".to_owned());
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("material name".to_owned()),
        current: "metal".to_owned(),
        kind: ShaderRowEditKind::StringId,
    });
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    assert!(view.text_box.is_positive(), "the string id is a text box");
    view.click(&row, view.text_box.right_center() - Vec2::new(4.0, 0.0));
    view.drive(&row, |driver, draw| {
        driver.replace_text("stone", draw);
        driver.key(egui::Key::Enter, egui::Modifiers::NONE, draw);
    });
    assert_eq!(view.pending, [("material name".to_owned(), "stone".to_owned())]);
    assert_eq!(view.resets, 0);
}

/// A sampler the shader sets is a dropdown in Simplified, as in Classic:
/// picking another option writes its index.
#[test]
fn a_simplified_enum_row_writes_the_option_picked() {
    let mut row = empty_shader_grid_row();
    row.label = "base_map_wrap_mode".to_owned();
    row.default_cell = Some(shader_default_value_cell("wrap".to_owned()));
    row.value_cell = shader_value_cell("wrap".to_owned());
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("parameters[0]/bitmap address mode".to_owned()),
        current: "0".to_owned(),
        kind: ShaderRowEditKind::Enum(["wrap", "clamp", "mirror"].map(str::to_owned).into()),
    });
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    let combo = view.find("wrap");
    view.click(&row, combo.center());
    let mirror = view.find("mirror");
    view.click(&row, mirror.center());
    assert_eq!(view.pending, [("parameters[0]/bitmap address mode".to_owned(), "2".to_owned())]);
}

/// A bitmap the template sets and the shader doesn't: Simplified shows the
/// default's name as the empty box's hint, clicking in and out creates nothing, and
/// typing a path and pressing Enter gives the shader the parameter with that
/// bitmap (PR142-C1-shader-14).
#[test]
fn a_simplified_bitmap_reference_is_created_by_typing_it() {
    let mut row = empty_shader_grid_row();
    row.label = "base_map".to_owned();
    let default = r"shaders\gray.bitmap";
    row.default_cell = Some(shader_default_value_cell(default.to_owned()));
    row.value_cell = shader_value_cell(default.to_owned());
    row.is_overridden = false;
    row.edit = Some(ShaderRowEdit {
        path: None,
        current: default.to_owned(),
        kind: ShaderRowEditKind::BitmapRef {
            group_tag: u32::from_be_bytes(*b"bitm"),
            create: Some(ShaderParamCreateTarget {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: "base_map".to_owned(),
                parameter_type: ShaderParameterKind::RenderMethod(RenderMethodParameterType::Bitmap),
                field: "bitmap",
                seed: Vec::new(),
            }),
        },
    });
    let mut view = SimplifiedRow::new();
    view.frame(&row, Vec::new());
    // The hint is the default's name, as an unfocused reference box shows
    // its own path.
    assert!(view.texts.iter().any(|text| text == "gray.bitmap"), "the default shows as the hint: {:?}", view.texts);
    assert!(!view.texts.iter().any(|text| text == default), "the hint is the name, not the path: {:?}", view.texts);
    assert!(!view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
    assert!(view.text_box.is_positive(), "the reference is a text box straight away");

    // The box's left end: a reference row's Browse and Open sit at its right.
    let inside = view.text_box.left_center() + Vec2::new(8.0, 0.0);
    view.click(&row, inside);
    view.click(&row, egui::pos2(880.0, 280.0));
    view.frame(&row, Vec::new());
    assert!(view.created_fields.is_empty() && view.pending.is_empty(), "{:?} {:?}", view.created_fields, view.pending);

    let typed = r"objects\rifle.bitmap";
    view.click(&row, inside);
    view.frame(&row, vec![egui::Event::Text(typed.to_owned())]);
    view.key(&row, egui::Key::Enter);
    assert_eq!(
        view.created_fields,
        [("bitmap".to_owned(), typed.to_owned())],
        "typing replaces the hint and creates the parameter with that bitmap",
    );
    assert!(view.pending.is_empty(), "there is no field to write until the parameter exists: {:?}", view.pending);
}

/// Copy Function on a Halo 2 row that has one, and Paste Function on a
/// Halo 2 row that has none yet, through the Simplified grid's row menus:
/// the paste adds the animation property starting from the copied function
/// (PR142-C1-shader-14).
#[test]
fn a_function_is_pasted_into_a_halo_2_row_through_the_simplified_grid() {
    let copied = h2_tag_function(&h2_constant_scalar_function_data(2.0, None)).unwrap();
    let mut source = empty_shader_grid_row();
    source.label = "source_scale".to_owned();
    source.is_overridden = true;
    source.function = Some(FunctionView::from_function(copied.clone()));
    source.edit = Some(ShaderRowEdit {
        path: Some("parameters[0]/animation properties[0]/function/data".to_owned()),
        current: "2".to_owned(),
        kind: ShaderRowEditKind::H2FunctionScalar {
            block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
            legacy_data: Some(h2_constant_scalar_function_data(2.0, None)),
        },
    });
    let target = pending_h2_scalar_row();

    let mut view = SimplifiedRow::new();
    view.game = GameId::Halo2;
    view.frame(&source, Vec::new());
    view.frame(&source, Vec::new());
    view.right_click(&source, view.find("source_scale").center());
    view.click(&source, view.find("Copy Function").center());
    assert!(view.h2_ops.is_empty() && view.pending.is_empty(), "copying writes nothing");

    view.frame(&target, Vec::new());
    view.frame(&target, Vec::new());
    view.right_click(&target, view.find("scale").center());
    view.click(&target, view.find("Paste Function").center());
    match view.h2_ops.as_slice() {
        [H2ShaderParamOp::EnsureAnimationProperty { parameter_name, initial_function_data, .. }] => {
            assert_eq!(parameter_name, "bitmap");
            assert_eq!(initial_function_data.as_slice(), copied.to_bytes().as_slice(), "the new property starts from the copied function");
        }
        other => panic!("the paste adds one animation property, not {} ops", other.len()),
    }
}

fn pending_h2_scalar_row() -> ShaderGridRow {
    let mut row = empty_shader_grid_row();
    row.label = "scale".to_owned();
    row.edit = Some(ShaderRowEdit {
        path: None,
        current: "1".to_owned(),
        kind: ShaderRowEditKind::H2CreateFunctionScalar {
            create_op: H2ShaderParamOp::EnsureAnimationProperty {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: "bitmap".to_owned(),
                parameter_type: Halo2ShaderParameterType::Bitmap,
                animation_type: Halo2ShaderAnimationType::BitmapScaleUniform,
                initial_function_data: h2_constant_scalar_function_data(1.0, None),
                wrapper_fields: Vec::new(),
            },
        },
    });
    row
}

#[test]
fn h2_range_controls_support_missing_and_existing_scalar_functions() {
    let mut row = pending_h2_scalar_row();
    let control = shader_range_control(&row).expect("a pending scalar takes a range");
    assert!(shader_range_values_ops(&control, "0", "1").is_ok());
    row.edit.as_mut().unwrap().kind = ShaderRowEditKind::H2FunctionScalar {
        block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
        legacy_data: Some(h2_constant_scalar_function_data(1.0, None)),
    };
    let control = shader_range_control(&row).expect("an existing scalar takes a range");
    assert!(shader_range_values_ops(&control, "0", "1").is_ok());
    // Disagreeing case: a color function keeps its control (for paste and
    // the range flag) but offers no range values, and writing one is refused,
    // so color slot 1 (bytes 8-11) is never overwritten.
    row.edit.as_mut().unwrap().kind = ShaderRowEditKind::H2FunctionColor {
        block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
        legacy_data: Some(h2_constant_color_function_data(1.0, 0.0, 0.0, 1.0, None)),
    };
    let control = shader_range_control(&row).expect("a color function keeps its control");
    assert_ne!(control.function.color_graph_type(), ColorGraphType::Scalar);
    assert!(shader_range_values_ops(&control, "0", "1").is_err());
}

#[test]
fn shader_range_checkbox_preserves_authored_curves_and_periodic_parameters() {
    for periodic in [false, true] {
        let function =
            TagFunction::parse(&decode_hex(&constant_function_hex(1.0)).unwrap()).unwrap();
        let mut editor = TagFunctionEditor::from_function(function);
        if periodic {
            editor.set_master_type(EngineMasterType::Periodic).unwrap();
            let mut params = editor.periodic_params(0).unwrap();
            params.frequency = 3.5;
            params.phase = 0.4;
            params.amplitude_min = 0.2;
            params.amplitude_max = 0.8;
            editor.set_periodic_params(0, params).unwrap();
        } else {
            editor.set_master_type(EngineMasterType::Curve).unwrap();
            editor.insert_curve_point(0, 0.4).unwrap();
            editor
                .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
                .unwrap();
            editor
                .set_curve_segment_type(0, 1, CurveSegmentType::Spline2)
                .unwrap();
            editor.set_curve_control_point(0, 1, (0.1, 0.7)).unwrap();
            editor.set_curve_control_point(0, 5, (0.8, 0.3)).unwrap();
        }
        let original = editor.clone();
        let mut control = ShaderRangeControl {
            owner: ShaderRangeOwner::Field("function/data".to_owned()),
            function: editor.into_function(),
        };
        let ctx = egui::Context::default();
        let position = std::cell::Cell::new(egui::Pos2::ZERO);
        let mut writes = Vec::new();
        let mut frame = |events| {
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let rect =
                        egui::Rect::from_min_size(ui.cursor().min, Vec2::new(100.0, BUTTON_HEIGHT));
                    position.set(rect.center());
                    with_test_edit_context(|edit| {
                        draw_shader_range_checkbox(ui, rect, &control, edit);
                        for pending in edit.ops.pending.iter() {
                            assert_eq!(pending.path, "function/data");
                            let bytes = decode_hex(&pending.input).unwrap();
                            control.function = TagFunction::parse(&bytes).unwrap();
                            writes.push(bytes);
                        }
                    });
                },
            )
        };
        frame(Vec::new());
        frame(Vec::new());
        let pos = position.get();
        for _ in 0..2 {
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
        assert_eq!(writes.len(), 2, "both checkbox clicks write function data");
        let ranged = TagFunctionEditor::parse(&writes[0]).unwrap();
        assert!(ranged.is_ranged());
        if periodic {
            assert_eq!(ranged.periodic_params(0), original.periodic_params(0));
        } else {
            assert_eq!(
                ranged.curve_control_point_count(0),
                original.curve_control_point_count(0)
            );
            for point in 0..original.curve_control_point_count(0).unwrap() {
                assert_eq!(
                    ranged.curve_control_point(0, point),
                    original.curve_control_point(0, point)
                );
            }
            for segment in 0..2 {
                assert_eq!(
                    ranged.curve_segment_type(0, segment),
                    original.curve_segment_type(0, segment)
                );
            }
        }
        for step in 0..=100 {
            let x = step as f32 / 100.0;
            assert!(
                (ranged.function().evaluate_legacy(x, 0.0)
                    - original.function().evaluate_legacy(x, 0.0))
                .abs()
                    < 0.000001
            );
        }
        assert_eq!(
            writes[1],
            original.to_bytes(),
            "disabling Range restores the original data exactly"
        );
    }
}

#[test]
fn enabling_a_missing_h2_range_uses_h2_function_encoding() {
    let row = pending_h2_scalar_row();
    let control = shader_range_control(&row).unwrap();
    let mut editor = TagFunctionEditor::from_function(control.function.clone());
    editor.set_ranged(true).unwrap();
    editor.set_clamp_range(1.0, 3.5).unwrap();
    with_test_edit_context(|edit| {
        push_shader_range_edit(edit, &control, &editor);
        let H2ShaderParamOp::EnsureAnimationProperty {
            initial_function_data,
            ..
        } = &edit.ops.h2_shader_param_ops[0]
        else {
            panic!("an empty H2 range must create its animation property");
        };
        let function = h2_tag_function(initial_function_data).unwrap();
        let editor = TagFunctionEditor::from_function(function);
        assert!(editor.is_ranged());
        assert_eq!(editor.clamp_range(), Some((1.0, 3.5)));
        assert!(
            edit.ops.pending.is_empty(),
            "H2 must not receive H3 hex field edits"
        );
    });
}

#[test]
fn toggling_h2_color_range_preserves_color_payload() {
    let mut row = pending_h2_scalar_row();
    let original = h2_constant_color_function_data(0.25, 0.5, 0.75, 1.0, None);
    row.edit.as_mut().unwrap().kind = ShaderRowEditKind::H2FunctionColor {
        block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
        legacy_data: Some(original.clone()),
    };
    let control = shader_range_control(&row).unwrap();
    let mut editor = TagFunctionEditor::from_function(control.function.clone());
    for enabled in [true, false] {
        editor.set_ranged(enabled).unwrap();
        with_test_edit_context(|edit| {
            push_shader_range_edit(edit, &control, &editor.clone());
            let H2ShaderParamOp::EditFunctionData { data, .. } = &edit.ops.h2_shader_param_ops[0]
            else {
                panic!("expected H2 function data edit");
            };
            assert_eq!(&data[4..], &original[4..]);
            assert_eq!(h2_tag_function(data).unwrap().is_ranged(), enabled);
        });
    }
}

#[test]
fn shader_icon_buttons_are_exactly_24px_with_a_4px_gap() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        let first = egui::Rect::from_min_size(ui.cursor().min, ICON_BUTTON_SIZE);
        let second = first.translate(Vec2::new(28.0, 0.0));
        let function =
            shader_action_button(ui, first, "function", ButtonIcon::Function, "", true);
        let clear = shader_action_button(ui, second, "clear", ButtonIcon::Clear, "", true);
        assert_eq!(function.rect.size(), ICON_BUTTON_SIZE);
        assert_eq!(clear.rect.size(), ICON_BUTTON_SIZE);
        assert_eq!(clear.rect.left() - function.rect.right(), 4.0);
    });
}

#[test]
fn unused_shader_parameter_label_is_red() {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    let mut row = empty_shader_grid_row();
    row.label = "unused_value".to_owned();
    row.is_overridden = true;
    let delete = BlockOp {
        path: "parameters".to_owned(),
        kind: BlockEdit::Delete(0),
    };
    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        with_test_shader_grid(true, |edit| {
            draw_unused_shader_grid_row(ui, &row, &mut None, &mut None, edit, &delete);
        });
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "unused_value" && text.fallback_color == unused_value_text())));
}

#[test]
fn shader_row_border_is_painted_after_the_function_label_fill() {
    let ctx = egui::Context::default();
    let row = pending_h2_scalar_row();
    let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        with_test_shader_grid(true, |edit| {
            draw_shader_grid_row(ui, &row, 0, &mut None, &mut None, edit);
        });
    });
    let fill = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == material_function_row())
        })
        .unwrap();
    let border = output.shapes.iter().rposition(|shape| matches!(&shape.shape,
        egui::Shape::LineSegment { stroke, .. } if stroke.width == 1.0 && stroke.color == foundation_block_edge())).unwrap();
    assert!(
        border > fill,
        "the border must paint above the colored label"
    );
}

#[test]
fn shader_function_row_keeps_right_and_vertical_padding() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let mut row = pending_h2_scalar_row();
    row.is_overridden = true;
    let delete = BlockOp { path: "parameters".to_owned(), kind: BlockEdit::Delete(0) };
    let output = crate::app::run_ui_test(&ctx, egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 400.0))),
        ..Default::default()
    }, |ui| {
        with_test_shader_grid(true, |edit| {
            draw_unused_shader_grid_row(ui, &row, &mut None, &mut None, edit, &delete);
        });
    });
    let panels = output.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Rect(rect) => Some(rect.rect), _ => None,
    }).collect::<Vec<_>>();
    let row_rect = panels.iter().find(|rect| rect.width() == 1000.0).unwrap();
    let last_button = panels.iter().filter(|rect| rect.size() == ICON_BUTTON_SIZE)
        .max_by(|a, b| a.right().total_cmp(&b.right())).unwrap();
    let right = row_rect.right() - last_button.right();
    assert_eq!(right, 5.0);
    let top = last_button.top() - row_rect.top();
    assert_eq!(top, 4.0);
    let separator_top = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::LineSegment { points, stroke }
            if stroke.color == foundation_block_edge()
                && (points[0].y - (row_rect.bottom() - 0.5)).abs() < 0.01 =>
            Some(points[0].y - stroke.width * 0.5),
        _ => None,
    }).expect("the painted row separator");
    assert_eq!(top, separator_top - last_button.bottom(),
        "Padding must be measured to the visible border, not the row's outer edge");
}

#[test]
fn shader_override_column_fills_window_and_has_no_outer_resize_handle() {
    let ctx = egui::Context::default();
    ctx.set_global_style(foundation_style());
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("shader_grid_value_width"), 2000.0f32));
    for width in [900.0, 1250.0, 1000.0] {
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 500.0))),
            ..Default::default()
        }, |ui| {
            assert_eq!(shader_grid_width(ui), ui.available_width(), "The override column must follow the window, including shrinking");
            draw_shader_columns_header(ui);
            // The only dividers are the two inner ones, both short of the
            // window's right edge: nothing resizes the override column.
            for name in ["shader_grid_label_width", "shader_grid_default_width"] {
                let handle = ui.make_persistent_id(("shader_column_resize", name));
                let divider = ui.ctx().read_response(handle).unwrap_or_else(|| panic!("the {name} divider is drawn"));
                assert!(divider.rect.center().x < width - 50.0, "the {name} divider sits inside the grid, not at its outer edge");
            }
        });
    }
}

#[test]
fn shader_painted_inputs_keep_borders_for_default_and_override_values() {
    let ctx = egui::Context::default();
    ctx.set_global_style(foundation_style());
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(150.0, 24.0));
    for id in ["default:scalar", "category_default:method", "override:scalar"] {
        let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            draw_shader_grid_cell(ui, rect, Some(&ShaderGridCell {
                text: "0.5".to_owned(), color: None,
                value: None,
            }), id, &mut None);
        });
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(frame) if frame.rect == rect && frame.stroke.width > 0.0)),
            "{id} must retain a visible input border");
        // This renderer paints read-only cells, including values in the
        // override column; editable overrides use the input renderer.
        let expected_fill = foundation_input().gamma_multiply(0.5);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(frame) if frame.rect == rect && frame.fill == expected_fill)),
            "{id} must use the standard fill faded to 50% for read-only values");
    }
}

#[test]
fn shader_columns_do_not_resize_from_body_rows() {
    let ctx = egui::Context::default();
    Baboon::configure_context(&ctx);
    let row = pending_h2_scalar_row();
    let point = std::cell::Cell::new(egui::Pos2::ZERO);
    let frame = |events| {
        crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 600.0))),
            events, ..Default::default()
        }, |ui| {
            draw_shader_columns_header(ui);
            point.set(ui.cursor().min + Vec2::new(shader_label_width(ui) + 5.0, 16.0));
            with_test_shader_grid(true, |edit| {
                draw_shader_grid_row(ui, &row, 0, &mut None, &mut None, edit);
            });
        })
    };
    frame(Vec::new());
    let start = point.get();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    let hover = frame(vec![egui::Event::PointerMoved(start)]);
    assert_ne!(hover.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    frame(vec![button(start, true)]);
    let end = start + Vec2::new(40.0, 0.0);
    frame(vec![egui::Event::PointerMoved(end)]);
    frame(vec![button(end, false)]);
    assert!(ctx.data(|data| data.get_temp::<f32>(shader_label_width_id())).is_none(),
        "Dragging the shader body must not change the label-column width");
}

#[test]
fn shader_column_header_resizes_field_and_default_columns_by_dragging() {
    let ctx = egui::Context::default();
    let point = std::cell::Cell::new(egui::Pos2::ZERO);
    let frame = |events: Vec<egui::Event>, column: usize| {
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1200.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let label = shader_label_width(ui);
                let default = shader_default_width(ui, false);
                let x = [
                    label + 5.0,
                    label + default + 9.0,
                    shader_grid_width(ui) - 1.0,
                ][column];
                point.set(ui.cursor().min + Vec2::new(x, 14.0));
                draw_shader_columns_header(ui);
            },
        );
    };
    for (column, key, initial) in [
        (0, "shader_grid_label_width", 230.0),
        (1, "shader_grid_default_width", 150.0),
    ] {
        frame(Vec::new(), column);
        let start = point.get();
        frame(
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            column,
        );
        let end = start + Vec2::new(40.0, 0.0);
        frame(vec![egui::Event::PointerMoved(end)], column);
        frame(
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            column,
        );
        let width = ctx.data(|d| d.get_temp::<f32>(egui::Id::unique(key))).unwrap();
        assert!((width - initial - 40.0).abs() < 0.1, "{key}: {width}");
    }
}

#[test]
fn shader_flags_fill_the_column_and_keep_hidden_bits_when_clicked() {
    for width in [220.0, 640.0] {
        for editable in [false, true] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(width, 60.0));
            let row_edit = ShaderRowEdit {
                path: Some("flags".to_owned()), current: "128".to_owned(),
                kind: ShaderRowEditKind::Flags(vec!["First flag".to_owned(), "Second flag".to_owned()]),
            };
            let mut commits = Vec::new();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    with_test_edit_context(|edit| {
                        edit.editable = editable;
                        draw_shader_editable_value(ui, rect, "flags", &row_edit, edit, &mut None);
                        commits.extend(edit.ops.pending.iter().map(|edit| edit.input.clone()));
                    });
                });
            let output = frame(vec![]);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(panel) if panel.rect == rect && panel.fill == foundation_input())),
                "The flags panel must stretch across the supplied shader column");
            let y = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "First flag" =>
                    Some(text.pos.y + text.galley.rect.center().y),
                _ => None,
            }).unwrap();
            // Click beyond the label, as tag flags allow across their row.
            let pos = egui::pos2(rect.right() - 10.0, y);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]);
            }
            assert_eq!(commits, if editable { vec!["129".to_owned()] } else { vec![] });
        }
    }
}

#[test]
fn shader_flags_row_keeps_tag_spacing_at_larger_control_sizes() {
    let ctx = egui::Context::default();
    let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
        ui.spacing_mut().interact_size.y = 32.0;
        for count in [1, 3, 8] {
            let mut row = empty_shader_grid_row();
            row.label = "flags".to_owned();
            row.edit = Some(ShaderRowEdit {
                path: Some("flags".to_owned()),
                current: "0".to_owned(),
                kind: ShaderRowEditKind::Flags(
                    (0..count).map(|index| format!("flag {index}")).collect(),
                ),
            });
            let height = shader_grid_row_height(&row);
            assert_eq!(height, count as f32 * FLAG_OPTION_HEIGHT + 21.0);
            let rect = egui::Rect::from_min_size(
                ui.cursor().min + Vec2::new(0.0, 4.0),
                Vec2::new(300.0, shader_row_inner_height(height)),
            );
            let mut value_ui =
                ui.new_child(egui::UiBuilder::new().id_salt(count).max_rect(rect));
            with_test_edit_context(|edit| {
                draw_shader_editable_value(
                    &mut value_ui,
                    rect,
                    &row.label,
                    row.edit.as_ref().unwrap(),
                    edit,
                    &mut None,
                );
            });
            assert!(value_ui.min_rect().bottom() <= rect.bottom() + 0.1);
        }
    });
}

/// Drag `entry` from a real browser row onto a real shader reference cell
/// of `kind`, and return the field edits the cell committed.
fn drop_onto(kind: ShaderRowEditKind, entry: &TagEntry, editable: bool) -> Vec<String> {
    let row_edit = ShaderRowEdit {
        path: Some("field".to_owned()),
        current: String::new(),
        kind,
    };
    let ctx = egui::Context::default();
    let row_rect = std::cell::Cell::new(egui::Rect::NOTHING);
    let cell_rect = std::cell::Cell::new(egui::Rect::NOTHING);
    let mut committed = Vec::new();
    let mut frame = |events: Vec<egui::Event>| {
        let _ = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(600.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let top = ui.cursor().min;
                    draw_entry_row(ui, entry, EntryRow { reserve_disclosure: true, ..EntryRow::default() });
                    row_rect.set(egui::Rect::from_min_size(
                        top,
                        Vec2::new(240.0, ui.spacing().interact_size.y),
                    ));
                    ui.add_space(120.0);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(360.0, 22.0), Sense::hover());
                    // The cell's text box, left of Open and browse.
                    cell_rect.set(egui::Rect::from_min_size(rect.min, Vec2::new(200.0, 22.0)));
                    with_test_edit_context(|edit| {
                        edit.editable = editable;
                        draw_shader_editable_value(
                            ui,
                            rect,
                            "Reference",
                            &row_edit,
                            edit,
                            &mut None,
                        );
                        committed.extend(edit.ops.pending.iter().map(|edit| edit.input.clone()));
                    });
                });
            },
        );
    };
    frame(Vec::new());
    let (start, end) = (row_rect.get().center(), cell_rect.get().center());
    frame(vec![egui::Event::PointerMoved(start)]);
    frame(vec![egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    }]);
    frame(vec![egui::Event::PointerMoved(
        start + Vec2::new(0.0, 40.0),
    )]);
    frame(vec![egui::Event::PointerMoved(end)]);
    frame(vec![egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    committed
}

fn entry(path: &str, group: [u8; 4]) -> TagEntry {
    TagEntry {
        key: format!("file:{path}"),
        display_path: path.to_owned(),
        group_tag: u32::from_be_bytes(group),
        group_name: None,
        location: TagEntryLocation::LooseFile(std::path::PathBuf::from(path)),
    }
}

/// Every kind of reference cell takes a dropped tag of its own group, in
/// its own committed form, through the one shared cell.
#[test]
fn each_reference_cell_takes_a_dropped_tag() {
    let bitmap = entry("objects/rifle/rifle.bitmap", *b"bitm");
    assert_eq!(
        drop_onto(
            ShaderRowEditKind::BitmapRef {
                group_tag: u32::from_be_bytes(*b"bitm"),
                create: None,
            },
            &bitmap,
            true,
        ),
        ["objects/rifle/rifle.bitmap"],
    );
    let template = entry("shaders/opaque.shader_template", *b"stem");
    assert_eq!(
        drop_onto(ShaderRowEditKind::ShaderTemplateRef, &template, true),
        ["stem:shaders\\opaque"],
    );
    let definition = entry("shaders/shader.render_method_definition", *b"rmdf");
    let structural = || ShaderRowEditKind::StructuralRef {
        group_tag: u32::from_be_bytes(*b"rmdf"),
        extension: "render_method_definition",
    };
    let dropped = drop_onto(structural(), &definition, true);
    assert_eq!(dropped.len(), 1, "{dropped:?}");

    // A tag of another group is refused, and so is any drop on a
    // read-only tag — which only the bitmap cell used to refuse.
    assert!(drop_onto(structural(), &bitmap, true).is_empty());
    assert!(drop_onto(ShaderRowEditKind::ShaderTemplateRef, &template, false).is_empty());
}

/// Type `typed` into a real shader reference cell of `kind`, over a
/// loose tags folder holding a rifle's bitmap and weapon and two shader
/// tags, then press Enter. Returns what the list showed once typed and
/// the field edits the cell committed.
fn pick_in(kind: ShaderRowEditKind, game: GameId, typed: &str) -> (Vec<String>, Vec<String>) {
    // Removed on drop, so a failed unwrap below does not leave it behind.
    let guard = crate::core::test_kits::guarded_temp_dir("shader-completion");
    let root = guard.path();
    for (folder, file) in [
        ("objects/rifle", "rifle.bitmap"),
        ("objects/rifle", "rifle.weapon"),
        ("shaders", "opaque.shader_template"),
        ("shaders", "shader.render_method_definition"),
    ] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join(file), []).unwrap();
    }
    let definitions_root = locate_definitions_root();
    let names = crate::core::format::TagNameIndex::load_game(&definitions_root, game).unwrap();
    let row_edit = ShaderRowEdit { path: Some("field".to_owned()), current: String::new(), kind };
    let ctx = egui::Context::default();
    let mut sinks = EditSinks::default();
    let mut committed = Vec::new();
    let mut time = 0.0;
    let cell_rect = std::cell::Cell::new(egui::Rect::NOTHING);
    let mut frame = |events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(600.0, 400.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(360.0, 22.0), Sense::hover());
                    cell_rect.set(egui::Rect::from_min_size(rect.min, Vec2::new(200.0, 22.0)));
                    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                    edit.game = Some(game);
                    edit.definitions_root = Some(definitions_root.as_path());
                    edit.tags_root = Some(root);
                    edit.names = Some(&names);
                    edit.editable = true;
                    draw_shader_editable_value(ui, rect, "Reference", &row_edit, &mut edit, &mut None);
                    committed.extend(edit.ops.pending.iter().map(|edit| edit.input.clone()));
                });
            },
        )
    };
    frame(Vec::new());
    let click = cell_rect.get().center();
    for step in 1..=3 {
        frame(vec![egui::Event::PointerMoved(click - Vec2::new((3 - step) as f32 * 2.0, 0.0))]);
    }
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton {
            pos: click, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        }]);
    }
    frame(vec![egui::Event::Text(typed.to_owned())]);
    let output = frame(Vec::new());
    let listed = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text().contains('.') => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    frame(vec![egui::Event::Key {
        key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
    }]);
    std::fs::remove_dir_all(root).unwrap();
    (listed, committed)
}

/// Every kind of reference cell lists the tags of its own group for a
/// typed path, and commits a picked one in the form a dropped one takes.
#[test]
fn each_reference_cell_commits_a_picked_tag_in_its_own_form() {
    let bitmap = ShaderRowEditKind::BitmapRef { group_tag: u32::from_be_bytes(*b"bitm"), create: None };
    let (listed, committed) = pick_in(bitmap, GameId::Halo3, r"objects\rifle\rifle");
    assert!(listed.contains(&"rifle.bitmap".to_owned()), "{listed:?}");
    assert!(!listed.contains(&"rifle.weapon".to_owned()), "another group is listed: {listed:?}");
    assert_eq!(committed, [r"objects\rifle\rifle.bitmap"]);

    let (listed, committed) = pick_in(ShaderRowEditKind::ShaderTemplateRef, GameId::Halo2, r"shaders\opaque");
    assert!(listed.contains(&"opaque.shader_template".to_owned()), "{listed:?}");
    assert_eq!(committed, [r"stem:shaders\opaque"]);

    let structural = ShaderRowEditKind::StructuralRef {
        group_tag: u32::from_be_bytes(*b"rmdf"),
        extension: "render_method_definition",
    };
    let (listed, committed) = pick_in(structural, GameId::Halo3, r"shaders\shader");
    assert!(listed.contains(&"shader.render_method_definition".to_owned()), "{listed:?}");
    assert_eq!(committed, [r"rmdf:shaders\shader"]);
}

/// Switching templates must retain authored parameters for recovery and explicit cleanup.
#[test]
fn switching_a_template_preserves_saved_parameters() {
    let row_edit = ShaderRowEdit {
        path: Some("template".to_owned()),
        current: String::new(),
        kind: ShaderRowEditKind::ShaderTemplateRef,
    };
    with_test_edit_context(|edit| {
        push_h2_template_reference_edit(
            edit,
            &row_edit,
            "shaders/other.shader_template",
        );
        assert_eq!(edit.ops.pending.len(), 1);
        assert!(edit.ops.h2_shader_param_ops.is_empty());
        assert!(edit.ops.block_ops.is_empty());
    });
}


fn cell(text: &str) -> ShaderGridCell {
    ShaderGridCell {
        text: text.to_owned(),
        color: None,
        value: None,
    }
}

#[test]
fn differs_compares_value_vs_default() {
    let mut row = empty_shader_grid_row();
    row.default_cell = Some(cell("value: 1.0"));
    row.value_cell = cell("value: 1.0");
    row.is_overridden = true;
    assert!(!row_differs_from_default(&row), "equal values don't differ");
    row.value_cell = cell("value: 2.0");
    assert!(row_differs_from_default(&row), "changed value differs");
    // numeric tolerance: "1" vs "1.0" are equal
    row.value_cell = cell("value: 1");
    assert!(!row_differs_from_default(&row));
    // inherited rows never count as modified, regardless of displayed text
    row.is_overridden = false;
    row.value_cell = cell("Override Default");
    assert!(!row_differs_from_default(&row));
    // no default => never modified
    row.default_cell = None;
    row.value_cell = cell("value: 9");
    assert!(!row_differs_from_default(&row));
}

/// A MATERIAL row the shader sets clears by emptying its material name,
/// handing it back to the template; one it leaves unset has nothing to
/// clear.
#[test]
fn a_set_material_name_clears_to_empty() {
    let mut row = empty_shader_grid_row();
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("material name".to_owned()),
        current: "hard_metal_thin".to_owned(),
        kind: ShaderRowEditKind::StringId,
    });
    let Some(ShaderFunctionReset::Field(edit)) = shader_function_default_edit(&row) else {
        panic!("a set material resets its own field");
    };
    assert_eq!((edit.path.as_str(), edit.input.as_str()), ("material name", ""));
    row.is_overridden = false;
    assert!(shader_function_default_edit(&row).is_none());
}

/// Reset on a function row writes the default the shader stores, not the
/// four-decimal number its cell shows (WP06a-23).
#[test]
fn a_function_reset_writes_the_exact_stored_default() {
    let stored = 128.0 / 255.0;
    let mut row = empty_shader_grid_row();
    row.default_cell = Some(shader_default_number_cell(stored));
    assert_ne!(row.default_cell.as_ref().unwrap().text, format!("value: {stored}"), "the cell rounds");
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("parameters[0]/animated parameters[0]/function/data".to_owned()),
        current: "2".to_owned(),
        kind: ShaderRowEditKind::FunctionScalar {
            block_path: "parameters[0]/animated parameters".to_owned(),
            block_index: 0,
        },
    });
    let Some(ShaderFunctionReset::Field(edit)) = shader_function_default_edit(&row) else {
        panic!("a function row resets its data in place");
    };
    assert_eq!(edit.input, constant_function_hex(stored));
}

/// Resetting one sampler field writes that field's default; it does not
/// delete the bitmap parameter with its bitmap and transforms.
#[test]
fn resetting_a_sampler_field_writes_its_default_instead_of_deleting_the_parameter() {
    let mut row = empty_shader_grid_row();
    row.default_cell = Some(cell("bilinear"));
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("parameters[2]/bitmap filter mode".to_owned()),
        current: "0".to_owned(),
        kind: ShaderRowEditKind::Enum(vec!["trilinear".to_owned(), "point".to_owned(), "bilinear".to_owned()].into()),
    });
    assert!(reset_op_for_row(&row).is_none(), "no delete of parameters[2]");
    let Some(ShaderFunctionReset::Field(edit)) = shader_function_default_edit(&row) else {
        panic!("a sampler row resets its own field");
    };
    assert_eq!(edit.path, "parameters[2]/bitmap filter mode");
    assert_eq!(edit.input, "2");
}

#[test]
fn reset_op_deletes_sparse_parameter_for_scalar_override() {
    let mut row = empty_shader_grid_row();
    row.default_cell = Some(cell("value: 0.5"));
    row.is_overridden = true;
    row.edit = Some(ShaderRowEdit {
        path: Some("parameters[0]/value".to_owned()),
        current: "2.0".to_owned(),
        kind: ShaderRowEditKind::Scalar,
    });
    let reset = reset_op_for_row(&row).expect("scalar override is clearable");
    assert_eq!(reset.path, "parameters");
    assert!(matches!(reset.kind, BlockEdit::Delete(0)));
    // inherited rows do not produce a clear op.
    row.is_overridden = false;
    assert!(reset_op_for_row(&row).is_none());
    // rows without an edit path can't reset
    row.is_overridden = true;
    row.edit = None;
    assert!(reset_op_for_row(&row).is_none());
}

/// A row with no field yet keys its draft by its label, so two such rows
/// (which once both keyed `"{tag}|"`) never share a draft; a row with a
/// field keys it by the field.
#[test]
fn rows_without_a_field_never_share_a_draft() {
    let unbacked = ShaderRowEdit { path: None, current: String::new(), kind: ShaderRowEditKind::Scalar };
    assert_ne!(unbacked.draft_key("tag", "first"), unbacked.draft_key("tag", "second"));
    let backed = ShaderRowEdit { path: Some("parameters[0]/real".to_owned()), ..unbacked };
    assert_eq!(backed.draft_key("tag", "first"), "tag|parameters[0]/real");
    assert_eq!(backed.draft_key("tag", "first"), backed.draft_key("tag", "second"));
}

/// A field kind with no field to write commits nothing; a create kind's
/// value goes to the new parameter.
#[test]
fn a_value_edit_without_a_field_or_a_create_target_writes_nothing() {
    let ops = shader_value_edit_ops(None, None, "1".to_owned());
    assert!(ops.pending.is_empty() && ops.shader_param_ops.is_empty());
    let ops = shader_value_edit_ops(Some("parameters[0]/int\\bool"), None, "1".to_owned());
    assert_eq!(ops.pending.len(), 1);
}

/// The reference fill follows what a row holds, not its hover text: a
/// classic reference field and a material bitmap are references, a real
/// is not.
#[test]
fn the_reference_fill_follows_the_rows_type() {
    use blam_tags::TagFieldData;
    assert!(super::super::classic_rows::classic_shader_value_type(&TagFieldData::TagReference(blam_tags::tag_files::tag_fields::TagReferenceData { group_tag_and_name: None })).is_reference());
    assert!(!super::super::classic_rows::classic_shader_value_type(&TagFieldData::Real(1.0)).is_reference());
    assert!(RowType::reference("bitmap").is_reference());
    assert!(!RowType::plain("real").is_reference());
}
