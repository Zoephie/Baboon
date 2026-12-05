//! The Halo 2 and shader range controls: the range checkbox, names and values.

use super::*;

pub(super) const H2_RANGE_CONTROL_WIDTH: f32 = 76.0;

pub(super) fn shader_right_controls_width(row: &ShaderGridRow, has_h2_range: bool, has_clear: bool) -> f32 {
    let mut width = SHADER_ROW_RIGHT_PADDING;
    if has_h2_range {
        width += H2_RANGE_CONTROL_WIDTH + 4.0;
    }
    let function_width = if row.function.is_some()
        || row.constant_function_view.is_some()
        || row.create_anim_op.is_some()
    {
        BUTTON_HEIGHT
    } else {
        0.0
    };
    width += function_width;
    if has_clear {
        width += 24.0 + if function_width > 0.0 { 4.0 } else { 0.0 };
    }
    width
}

#[derive(Clone)]
pub(super) enum H2RangeControl {
    Existing { block_path: String, data: Vec<u8> },
    Create { op: H2ShaderParamOp, data: Vec<u8> },
}

pub(super) fn h2_range_control_candidate(row: &ShaderGridRow) -> Option<H2RangeControl> {
    if let Some(function) = row
        .function
        .as_ref()
        .filter(|function| is_h2_function_view(function))
    {
        return h2_range_control_from_function(function);
    }
    if let Some(function) = row
        .constant_function_view
        .as_ref()
        .filter(|function| is_h2_function_view(function))
    {
        return h2_range_control_from_function(function);
    }
    if let Some(edit) = row.edit.as_ref() {
        match &edit.kind {
            ShaderRowEditKind::H2FunctionScalar {
                block_path,
                legacy_data,
            }
            | ShaderRowEditKind::H2FunctionColor {
                block_path,
                legacy_data,
            } => {
                let data = legacy_data
                    .clone()
                    .or_else(|| {
                        row.constant_function_view
                            .as_ref()
                            .map(FunctionView::data_bytes)
                    })
                    .unwrap_or_default();
                if !data.is_empty() {
                    return Some(H2RangeControl::Existing {
                        block_path: block_path.clone(),
                        data,
                    });
                }
            }
            ShaderRowEditKind::H2CreateFunctionScalar { create_op }
            | ShaderRowEditKind::H2CreateFunctionColor { create_op } => {
                if let Some(data) = h2_initial_function_data_from_op(create_op) {
                    return Some(H2RangeControl::Create {
                        op: create_op.clone(),
                        data,
                    });
                }
            }
            _ => {}
        }
    }
    if let Some(ShaderContextAction::H2ParameterOp(op)) = row.create_anim_op.as_ref()
        && let Some(data) = h2_initial_function_data_from_op(op) {
            return Some(H2RangeControl::Create {
                op: op.clone(),
                data,
            });
        }
    None
}

pub(super) fn h2_range_control_from_function(function: &FunctionView) -> Option<H2RangeControl> {
    let edit = function.edit.as_ref()?;
    let FunctionDataStorage::Halo2ByteBlock(block_path) = &edit.data else {
        return None;
    };
    Some(H2RangeControl::Existing {
        block_path: block_path.clone(),
        data: function.data_bytes(),
    })
}

pub(super) fn h2_initial_function_data_from_op(op: &H2ShaderParamOp) -> Option<Vec<u8>> {
    match op {
        H2ShaderParamOp::EnsureAnimationProperty {
            initial_function_data,
            ..
        } => Some(initial_function_data.clone()),
        _ => None,
    }
}

pub(super) fn h2_range_data_ops(control: &H2RangeControl, data: Vec<u8>) -> DeferredOps {
    let mut ops = DeferredOps::default();
    match control {
        H2RangeControl::Existing { block_path, .. } => {
            ops.h2_shader_param_ops
                .push(H2ShaderParamOp::EditFunctionData {
                    block_path: block_path.clone(),
                    data,
                });
        }
        H2RangeControl::Create { op, .. } => {
            let mut op = op.clone();
            if let H2ShaderParamOp::EnsureAnimationProperty {
                initial_function_data,
                ..
            } = &mut op
            {
                *initial_function_data = data;
                ops.h2_shader_param_ops.push(op);
            }
        }
    }
    ops
}

#[derive(Clone)]
pub(super) enum ShaderRangeOwner {
    Halo2(H2RangeControl),
    Field(String),
    Create(ShaderFunctionCreateTarget),
}

#[derive(Clone)]
pub(in crate::app::editor::shader) struct ShaderRangeControl {
    pub(super) owner: ShaderRangeOwner,
    pub(super) function: TagFunction,
}

impl ShaderRangeControl {
    /// Whether its range can be changed here. A row with no function yet
    /// gains one by adding an element, which a structure-locked tag (Halo 5)
    /// refuses, so there it stays read-only, as the grid's other creates do.
    pub(super) fn editable(&self, editable: bool, structure_locked: bool) -> bool {
        editable && (!structure_locked || !matches!(self.owner, ShaderRangeOwner::Create(_)))
    }
}

/// How a row with no function yet gains one, starting from its default
/// value: the way its range checkbox creates one, or its "f()+" button.
/// Paste Function creates it so, from the copied function instead. Borrowed
/// from the row's controls; the action is built only when a paste needs it.
#[derive(Clone, Copy)]
pub(in crate::app::editor::shader) enum ShaderFunctionCreate<'a> {
    /// The range checkbox's create target, with the function it starts from.
    Range(&'a ShaderFunctionCreateTarget, &'a TagFunction),
    /// A Halo 2 row's range create, with the function bytes it starts from.
    Halo2(&'a H2ShaderParamOp, &'a [u8]),
    /// The row's "f()+" action.
    Action(&'a ShaderContextAction),
}

impl<'a> ShaderFunctionCreate<'a> {
    /// The create a row offers. `None` for a row that has a function, or
    /// takes none.
    pub(in crate::app::editor::shader) fn for_row(
        row: &ShaderGridRow,
        range_control: Option<&'a ShaderRangeControl>,
        create_function: Option<&'a ShaderContextAction>,
    ) -> Option<Self> {
        if row.function.is_some() || row.constant_function_view.is_some() {
            return None;
        }
        match range_control.map(|control| (&control.owner, &control.function)) {
            Some((ShaderRangeOwner::Create(target), function)) => Some(Self::Range(target, function)),
            Some((ShaderRangeOwner::Halo2(H2RangeControl::Create { op, data }), _)) => Some(Self::Halo2(op, data)),
            _ => create_function.map(Self::Action),
        }
    }

    /// The action that creates the function.
    pub(in crate::app::editor::shader) fn action(self) -> ShaderContextAction {
        match self {
            Self::Range(target, function) => shader_function_action(target, encode_hex(&function.to_bytes())),
            Self::Halo2(op, data) => {
                let mut op = op.clone();
                if let H2ShaderParamOp::EnsureAnimationProperty { initial_function_data, .. } = &mut op {
                    *initial_function_data = data.to_vec();
                }
                ShaderContextAction::H2ParameterOp(op)
            }
            Self::Action(action) => action.clone(),
        }
    }
}

pub(in crate::app::editor::shader) fn shader_range_control(row: &ShaderGridRow) -> Option<ShaderRangeControl> {
    if let Some(control) = h2_range_control_candidate(row) {
        let (H2RangeControl::Existing { data, .. } | H2RangeControl::Create { data, .. }) =
            &control;
        let function = h2_tag_function(data)?;
        return Some(ShaderRangeControl {
            owner: ShaderRangeOwner::Halo2(control),
            function,
        });
    }
    if let Some(view) = row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref())
    {
        return Some(ShaderRangeControl {
            owner: ShaderRangeOwner::Field(view.edit.as_ref()?.data.data_field_path()?.to_owned()),
            function: view.function.clone(),
        });
    }
    if let Some(ShaderContextAction::AnimatedParameter(op)) = row.create_anim_op.as_ref() {
        let function = TagFunction::parse(&decode_hex(&op.initial_function_hex).ok()?).ok()?;
        return Some(ShaderRangeControl {
            owner: ShaderRangeOwner::Create(ShaderFunctionCreateTarget::ExistingParameter {
                animated_block_path: op.animated_block_path.clone(),
                output_type_index: op.output_type_index,
            }),
            function,
        });
    }
    let row_edit = row.edit.as_ref()?;
    let target = match &row_edit.kind {
        ShaderRowEditKind::CreateFunctionScalar { target }
        | ShaderRowEditKind::CreateFunctionColor { target } => target.clone(),
        // Only a value (`real`) takes a function: an int or bool created
        // through `int/bool` has no animated parameter the game reads.
        ShaderRowEditKind::CreateScalarParam {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field: "real",
            ..
        } => ShaderFunctionCreateTarget::NewParameter {
            parameters_block_path: parameters_block_path.clone(),
            parameter_name: parameter_name.clone(),
            parameter_type_index: *parameter_type_index,
            output_type_index: RenderMethodAnimatedParameterType::Value as i32,
            seed: Vec::new(),
        },
        // A render method's `real` stands for its value. A material's does
        // only on a bitmap, where it is the transform's scale u; a material
        // value row carries its own target in `create_anim_op` above, so
        // inferring one here gave the transform a Range checkbox that added
        // a `value` function the row never showed.
        ShaderRowEditKind::Scalar
            if row_edit.path.ends_with("/real") && !super::material_tag::is_material_parameter_path(&row_edit.path) =>
        {
            ShaderFunctionCreateTarget::ExistingParameter {
                animated_block_path: format!(
                    "{}/animated parameters",
                    row_edit.path.strip_suffix("/real")?
                ),
                output_type_index: RenderMethodAnimatedParameterType::Value as i32,
            }
        }
        _ => return None,
    };
    let hex = if matches!(row_edit.kind, ShaderRowEditKind::CreateFunctionColor { .. }) {
        let [r, g, b, a] = crate::core::color::parse_rgba_text(&row_edit.current).ok()?;
        constant_color_function_hex(r, g, b, a)
    } else {
        constant_function_hex(row_edit.current.parse::<f32>().ok()?)
    };
    let function = TagFunction::parse(&decode_hex(&hex).ok()?).ok()?;
    Some(ShaderRangeControl {
        owner: ShaderRangeOwner::Create(target),
        function,
    })
}

pub(super) fn push_shader_range_edit(
    edit: &mut FieldEditContext<'_>,
    control: &ShaderRangeControl,
    editor: &TagFunctionEditor,
) {
    edit.push_ops(shader_range_ops(control, editor));
}

pub(super) fn shader_range_ops(control: &ShaderRangeControl, editor: &TagFunctionEditor) -> DeferredOps {
    let data = editor.to_bytes();
    match &control.owner {
        ShaderRangeOwner::Halo2(owner) => h2_range_data_ops(owner, data),
        ShaderRangeOwner::Field(path) => field_edit_ops(path, &encode_hex(&data)),
        ShaderRangeOwner::Create(target) => {
            shader_context_action_ops(&shader_function_action(target, encode_hex(&data)))
        }
    }
}

pub(super) fn shader_range_values_ops(
    control: &ShaderRangeControl,
    start: &str,
    end: &str,
) -> Result<DeferredOps, String> {
    let mut editor = TagFunctionEditor::from_function(control.function.clone());
    editor
        .set_clamp_range(parse_shader_number(start)?, parse_shader_number(end)?)
        .map_err(|error| error.to_string())?;
    Ok(shader_range_ops(control, &editor))
}

pub(super) fn draw_shader_range_checkbox(
    ui: &mut Ui,
    rect: egui::Rect,
    control: &ShaderRangeControl,
    edit: &mut FieldEditContext<'_>,
) {
    let mut editor = TagFunctionEditor::from_function(control.function.clone());
    let mut ranged = editor.is_ranged();
    let enabled = control.editable(edit.editable, edit.structure_locked);
    let response = shader_cell_scope(ui, rect, |ui| {
        ui.add_enabled(enabled, ThemedCheckbox::new(&mut ranged, "range:"))
    })
    .inner;
    if response.changed() && set_function_ranged(&mut editor, ranged) {
        push_shader_range_edit(edit, control, &editor);
    }
}

pub(super) fn draw_shader_range_name(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    edit: &mut FieldEditContext<'_>,
) {
    draw_shader_function_name(ui, rect, row, edit, true);
}

pub(super) fn draw_shader_function_name(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    edit: &mut FieldEditContext<'_>,
    range: bool,
) {
    let view = row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref());
    let path = view
        .and_then(|view| view.edit.as_ref())
        .map(|paths| if range { paths.range_name.as_str() } else { paths.input_name.as_str() })
        .filter(|path| !path.is_empty());
    let current = view.map(|view| if range { view.range_name.as_str() } else { view.input_name.as_str() }).unwrap_or("");
    let name = if range { "shader_range_name" } else { "shader_input_name" };
    let key = format!("{}|{name}:{}", edit.tag_key, row.label);
    let id = edit.widget_id((name, &row.label));
    let draft = edit.buffers.draft_mut(&key, current);
    shader_cell_scope(ui, rect, |ui| {
        ui.visuals_mut().disabled_alpha = 1.0;
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let response = ui.add_enabled(
            edit.editable && path.is_some(),
            crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                .id(id)
                .desired_width(rect.width())
                .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                .font(egui::TextStyle::Body)
                .vertical_align(egui::Align::Center)
                .hint_text(if range { "Range input" } else { "Input" }),
        );
        if path.is_none() {
            response
                .clone()
                .on_hover_text(if range {
                    "Enable range or add a function to edit its range input"
                } else {
                    "This function has no writable input field"
                });
        }
        draft.note_response(&response);
        if draft.should_commit(ui, &response)
            && let Some(path) = path
        {
            edit.pending.push(PendingFieldEdit {
                path: path.to_owned(),
                input: draft.text.trim().to_owned(),
            });
        }
        if let Some(path) = path {
            draft.keep_commit(|| single_field_commit(edit.tag_key, &key, path));
        }
    });
}

pub(super) fn draw_shader_range_values(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    control: &ShaderRangeControl,
    edit: &mut FieldEditContext<'_>,
) {
    let mut editor = TagFunctionEditor::from_function(control.function.clone());
    let Some((mut start, mut end)) = editor.clamp_range() else {
        return;
    };
    let mut changed = false;
    let enabled = control.editable(edit.editable, edit.structure_locked);
    let keys = [
        format!("{}|range:{}:0", edit.tag_key, row.label),
        format!("{}|range:{}:1", edit.tag_key, row.label),
    ];
    // Built only while a box differs, not every frame.
    let range_commit = || {
        let commit_control = control.clone();
        DraftCommit::new(edit.tag_key, keys.to_vec(), move |texts| {
            shader_range_values_ops(&commit_control, texts[0], texts[1])
        })
    };
    for (index, (label, value)) in [("start:", &mut start), ("end:", &mut end)]
        .into_iter()
        .enumerate()
    {
        let line = egui::Rect::from_min_size(
            rect.min + Vec2::new(0.0, index as f32 * 32.0),
            Vec2::new(rect.width(), BUTTON_HEIGHT),
        );
        ui.painter().text(
            line.left_center(),
            Align2::LEFT_CENTER,
            label,
            egui::TextStyle::Body.resolve(ui.style()),
            material_text(),
        );
        let input =
            egui::Rect::from_min_max(line.left_top() + Vec2::new(46.0, 0.0), line.right_bottom());
        let key = &keys[index];
        let id = edit.widget_id(("shader_range_value", key));
        let current = format_shader_float(*value);
        let draft = edit.buffers.draft_mut(key, &current);
        shader_cell_scope(ui, input, |ui| {
            ui.visuals_mut().extreme_bg_color = foundation_input();
            let response = ui.add_enabled(
                enabled,
                crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                    .id(id)
                    .desired_width(input.width())
                    .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                    .font(egui::TextStyle::Body)
                    .vertical_align(egui::Align::Center),
            );
            select_all_on_double_click(ui, &response, &draft.text);
            draft.note_response(&response);
            if draft.should_commit(ui, &response) {
                match parse_shader_number(&draft.text) {
                    Ok(next) => {
                        *value = next;
                        changed = true;
                    }
                    Err(error) => {
                        if let Some(status) = edit.status.as_deref_mut() {
                            *status = Status::error(error);
                        }
                    }
                }
            }
            draft.keep_commit(range_commit);
        });
    }
    if changed {
        // A range the function refuses (an end before its start, say) is
        // said on the status line, as the draft's own commit says it.
        match editor.set_clamp_range(start, end) {
            Ok(_) => push_shader_range_edit(edit, control, &editor),
            Err(error) => push_shader_commit(edit, Err(error.to_string())),
        }
    }
}

pub(super) fn draw_h2_value_prefixed_text_edit(
    ui: &mut Ui,
    id: egui::Id,
    buffer: &mut String,
    width: f32,
    hint: Option<&ShaderValueHint>,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(RichText::new("value:").color(material_text()).monospace());
        let hint = shader_value_hint_text(hint);
        ui.add(
            crate::app::ui_kit::singleline_text_edit(buffer)
                .id(id)
                .hint_text(hint)
                .desired_width((width - 42.0).max(40.0))
                .text_color(material_text())
                .font(egui::TextStyle::Body)
                .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                .vertical_align(egui::Align::Center),
        )
    })
    .inner
}
