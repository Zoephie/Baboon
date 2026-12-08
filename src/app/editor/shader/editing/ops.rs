//! Shader edit operations: override creates, scalar and template ops, colour swatches and browse paths.

use super::*;

pub(super) fn shader_reference_group(row: &ShaderGridRow) -> Option<u32> {
    match row.edit.as_ref().map(|edit| &edit.kind) {
        Some(
            ShaderRowEditKind::BitmapRef { group_tag, .. }
            | ShaderRowEditKind::StructuralRef { group_tag, .. },
        ) => Some(*group_tag),
        Some(ShaderRowEditKind::ShaderTemplateRef) => Some(u32::from_be_bytes(*b"stem")),
        _ => match row.value_cell.text.rsplit('.').next()? {
            "bitmap" => Some(u32::from_be_bytes(*b"bitm")),
            "render_method_template" => Some(u32::from_be_bytes(*b"rmt2")),
            "render_method_definition" => Some(u32::from_be_bytes(*b"rmdf")),
            "shader_template" => Some(u32::from_be_bytes(*b"stem")),
            _ => None,
        },
    }
}

pub(in crate::app::editor::shader) fn shader_parameter_delete_op_from_field_path(path: &str) -> Option<BlockOp> {
    // A postprocess slot is not a parameter: Halo 2's slots carry no parameter
    // index, so they are matched to template parameters by position, and
    // deleting one would shift every later slot onto its neighbour.
    if path.starts_with("postprocess definition") {
        return None;
    }
    let slash = path.rfind('/')?;
    let parent = &path[..slash];
    let open = parent.rfind('[')?;
    let close = parent[open + 1..].find(']')? + open + 1;
    if close + 1 != parent.len() {
        return None;
    }
    let index = parent[open + 1..close].parse::<usize>().ok()?;
    Some(BlockOp {
        path: parent[..open].to_owned(),
        kind: BlockOpKind::Delete(index),
    })
}

/// The number an override starts from, or `None` with why on the status line.
/// Creating it from a value that didn't read would write 0 in its place.
pub(super) fn shader_create_number(edit: &mut FieldEditContext<'_>, text: &str) -> Option<f32> {
    match parse_shader_number(text) {
        Ok(value) => Some(value),
        Err(error) => {
            push_shader_commit(edit, Err(error));
            None
        }
    }
}

/// The color an override starts from, or `None` with why on the status line.
/// Creating it from a value that didn't read would write white or black in
/// its place.
pub(super) fn shader_create_rgba(edit: &mut FieldEditContext<'_>, text: &str) -> Option<[f32; 4]> {
    let rgba = parse_shader_rgba(text);
    if rgba.is_none() {
        push_shader_commit(edit, Err(format!("{:?} is not a color", text.trim())));
    }
    rgba
}

/// Queue the edit that gives the shader its own value for `row_edit`,
/// starting from the row's current one. False when there is no such edit, or
/// the current value didn't read (the status line says so).
pub(super) fn push_shader_override_create(edit: &mut FieldEditContext<'_>, row_edit: &ShaderRowEdit) -> bool {
    match &row_edit.kind {
        ShaderRowEditKind::BitmapRef { create, .. } => {
            push_shader_value_edit(edit, row_edit, create.as_ref(), row_edit.current.clone());
            create.is_some()
        }
        ShaderRowEditKind::Bool { create } => {
            push_shader_value_edit(edit, row_edit, create.as_ref(), row_edit.current.clone());
            create.is_some()
        }
        ShaderRowEditKind::CreateScalarParam {
            parameters_block_path,
            parameter_name,
            parameter_type,
            field,
            seed,
        } => {
            let mut initial_fields = vec![ShaderParamInitialField {
                field: (*field).to_owned(),
                input: row_edit.current.clone(),
            }];
            initial_fields.extend(seed.iter().cloned());
            edit.ops.shader_param_ops.push(ShaderParamOp {
                parameters_block_path: parameters_block_path.clone(),
                parameter_name: parameter_name.clone(),
                parameter_type: Some(*parameter_type),
                initial_fields,
                animated_parameters: Vec::new(),
            });
            true
        }
        ShaderRowEditKind::CreateFunctionColor { target } => {
            let Some(rgba) = shader_create_rgba(edit, &row_edit.current) else { return false };
            push_shader_context_action(
                edit,
                &shader_function_action(
                    target,
                    constant_color_function_data(rgba[0], rgba[1], rgba[2], rgba[3]),
                ),
            );
            true
        }
        ShaderRowEditKind::CreateFunctionScalar { target } => {
            let Some(value) = shader_create_number(edit, &row_edit.current) else { return false };
            push_shader_context_action(
                edit,
                &shader_function_action(target, constant_function_data(value)),
            );
            true
        }
        ShaderRowEditKind::H2CreateFunctionColor { create_op } => {
            edit.ops.h2_shader_param_ops.push(create_op.clone());
            true
        }
        ShaderRowEditKind::CreateFromAction(action) => {
            push_shader_context_action(edit, action);
            true
        }
        ShaderRowEditKind::H2CreateFunctionScalar { create_op } => {
            let Some(value) = shader_create_number(edit, &row_edit.current) else { return false };
            let mut op = create_op.clone();
            if let H2ShaderParamOp::EnsureAnimationProperty {
                initial_function_data,
                ..
            } = &mut op
            {
                *initial_function_data = h2_constant_scalar_function_data(value, None);
            }
            edit.ops.h2_shader_param_ops.push(op);
            true
        }
        ShaderRowEditKind::H2CreateTemplateValue {
            parameters_block_path,
            parameter_name,
            parameter_type,
            field,
        } => {
            edit.ops.h2_shader_param_ops
                .push(H2ShaderParamOp::EditTemplateBackedValue {
                    parameters_block_path: parameters_block_path.clone(),
                    parameter_name: parameter_name.clone(),
                    parameter_type: *parameter_type,
                    field: field.clone(),
                    input: h2_template_value_input(field, &row_edit.current),
                });
            true
        }
        ShaderRowEditKind::H2CreateTemplateColor {
            parameters_block_path,
            parameter_name,
            parameter_type,
            field,
        } => {
            let Some(rgba) = shader_create_rgba(edit, &row_edit.current) else { return false };
            edit.ops.h2_shader_param_ops
                .push(H2ShaderParamOp::EditTemplateBackedValue {
                    parameters_block_path: parameters_block_path.clone(),
                    parameter_name: parameter_name.clone(),
                    parameter_type: *parameter_type,
                    field: field.clone(),
                    input: format!("{}, {}, {}", rgba[0], rgba[1], rgba[2]),
                });
            true
        }
        _ => false,
    }
}

pub(in crate::app) fn parse_shader_rgba(input: &str) -> Option<[f32; 4]> {
    crate::core::color::parse_rgba_text(input).ok()
}

/// Compare two grid-cell value texts, tolerating numeric formatting differences
/// (e.g. `value: 1` vs `value: 1.0`) that arise on the classic (H2) path.
pub(super) fn shader_value_text_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    let na = a.rsplit(": ").next().unwrap_or(a);
    let nb = b.rsplit(": ").next().unwrap_or(b);
    match (na.parse::<f64>(), nb.parse::<f64>()) {
        (Ok(x), Ok(y)) => (x - y).abs() < 1e-5,
        _ => false,
    }
}

/// The edit a function-scalar box commits: a constant function of the
/// typed value.
pub(super) fn function_scalar_ops(path: &str, text: &str) -> Result<DeferredOps, String> {
    Ok(field_edit_ops(
        path,
        &constant_function_hex(parse_shader_number(text)?),
    ))
}

/// The edit a not-yet-created function-scalar box commits.
pub(super) fn create_function_scalar_ops(
    target: &ShaderFunctionCreateTarget,
    text: &str,
) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    Ok(shader_context_action_ops(&shader_function_action(
        target,
        constant_function_data(value),
    )))
}

/// The edit a Halo 2 function-scalar box commits.
pub(super) fn h2_function_scalar_ops(
    block_path: &str,
    legacy_data: Option<&[u8]>,
    text: &str,
) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    Ok(DeferredOps {
        h2_shader_param_ops: vec![H2ShaderParamOp::EditFunctionData {
            block_path: block_path.to_owned(),
            data: h2_constant_scalar_function_data(value, legacy_data),
        }],
        ..DeferredOps::default()
    })
}

/// The edit a not-yet-created Halo 2 function-scalar box commits.
pub(super) fn h2_create_function_scalar_ops(
    create_op: &H2ShaderParamOp,
    text: &str,
) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    let mut op = create_op.clone();
    if let H2ShaderParamOp::EnsureAnimationProperty {
        initial_function_data,
        ..
    } = &mut op
    {
        *initial_function_data = h2_constant_scalar_function_data(value, None);
    }
    Ok(DeferredOps {
        h2_shader_param_ops: vec![op],
        ..DeferredOps::default()
    })
}

/// The edit a not-yet-created scalar parameter box commits.
/// Where a typed value creates its parameter element: the parts of a
/// [`ShaderRowEditKind::CreateScalarParam`].
#[derive(Clone, Copy)]
pub(in crate::app::editor::shader) struct CreateScalarParamTarget<'a> {
    pub(in crate::app::editor::shader) parameters_block_path: &'a str,
    pub(in crate::app::editor::shader) parameter_name: &'a str,
    pub(in crate::app::editor::shader) parameter_type: ShaderParameterKind,
    pub(in crate::app::editor::shader) field: &'a str,
    pub(in crate::app::editor::shader) seed: &'a [ShaderParamInitialField],
}

pub(in crate::app::editor::shader) fn create_scalar_param_ops(target: CreateScalarParamTarget<'_>, text: &str) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    let mut initial_fields = vec![ShaderParamInitialField {
        field: target.field.to_owned(),
        input: value.to_string(),
    }];
    initial_fields.extend(target.seed.iter().cloned());
    Ok(DeferredOps {
        shader_param_ops: vec![ShaderParamOp {
            parameters_block_path: target.parameters_block_path.to_owned(),
            parameter_name: target.parameter_name.to_owned(),
            parameter_type: Some(target.parameter_type),
            initial_fields,
            animated_parameters: Vec::new(),
        }],
        ..DeferredOps::default()
    })
}

/// The edit a not-yet-created Halo 2 template value box commits.
pub(super) fn h2_create_template_value_ops(
    parameters_block_path: &str,
    parameter_name: &str,
    parameter_type: Halo2ShaderParameterType,
    field: &str,
    text: &str,
) -> Result<DeferredOps, String> {
    Ok(DeferredOps {
        h2_shader_param_ops: vec![H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path: parameters_block_path.to_owned(),
            parameter_name: parameter_name.to_owned(),
            parameter_type,
            field: field.to_owned(),
            input: h2_template_value_input(field, text.trim()),
        }],
        ..DeferredOps::default()
    })
}

pub(in crate::app::editor::shader) fn shader_color_swatch_rect(rect: egui::Rect) -> egui::Rect {
    let size = (rect.height() - 2.0).clamp(1.0, 22.0);
    egui::Rect::from_min_size(
        egui::pos2(rect.left() + 1.0, rect.center().y - size / 2.0),
        Vec2::splat(size),
    )
}

pub(super) fn draw_shader_color_value(
    ui: &mut Ui,
    rect: egui::Rect,
    color: Color32,
    preview: bool,
    label: bool,
) {
    if preview {
        paint_color_preview(ui, rect, color);
    } else {
        draw_shader_color_swatch(ui, rect, color);
        if label {
            let inner = shader_color_swatch_rect(rect);
            ui.painter().text(
                rect.left_center() + Vec2::new(inner.width() + 6.0, 0.0),
                Align2::LEFT_CENTER,
                "color: RGB",
                egui::TextStyle::Body.resolve(ui.style()),
                material_text(),
            );
        }
    }
}

pub(in crate::app) fn draw_shader_color_swatch(ui: &mut Ui, rect: egui::Rect, color: Color32) {
    let display_color = Color32::from_rgb(color.r(), color.g(), color.b());
    ui.painter().rect_filled(rect, 0.0, foundation_input());
    ui.painter().rect_stroke(
        rect,
        0.0,
        Stroke::new(1.0_f32, material_input_edge()),
        egui::StrokeKind::Inside,
    );
    let inner = shader_color_swatch_rect(rect);
    ui.painter().rect_filled(inner, 0.0, display_color);
    ui.painter().rect_stroke(
        inner,
        0.0,
        Stroke::new(1.25_f32, material_color_swatch_edge(display_color)),
        egui::StrokeKind::Middle,
    );
}

pub(in crate::app) fn push_shader_value_edit(
    edit: &mut FieldEditContext<'_>,
    row_edit: &ShaderRowEdit,
    create: Option<&ShaderParamCreateTarget>,
    input: String,
) {
    edit.push_ops(shader_value_edit_ops(row_edit.path.as_deref(), create, input));
}

/// The edit setting a shader value: the field at `path`, or a new parameter
/// holding it when `create` says it doesn't exist yet. Nothing when there is
/// neither.
pub(super) fn shader_value_edit_ops(
    path: Option<&str>,
    create: Option<&ShaderParamCreateTarget>,
    input: String,
) -> DeferredOps {
    let mut ops = DeferredOps::default();
    if let Some(create) = create {
        ops.shader_param_ops.push(ShaderParamOp {
            parameters_block_path: create.parameters_block_path.clone(),
            parameter_name: create.parameter_name.clone(),
            parameter_type: Some(create.parameter_type),
            initial_fields: create.seed.iter().cloned()
                .chain(std::iter::once(ShaderParamInitialField {
                    field: create.field.to_owned(),
                    input,
                }))
                .collect(),
            animated_parameters: Vec::new(),
        });
    } else if let Some(path) = path {
        ops.pending.push(PendingFieldEdit {
            path: path.to_owned(),
            input,
        });
    }
    ops
}

pub(super) fn push_h2_template_reference_edit(
    edit: &mut FieldEditContext<'_>,
    row_edit: &ShaderRowEdit,
    input: &str,
) {
    if let Some(path) = row_edit.path.as_deref() {
        edit.push_ops(h2_template_reference_ops(path, input));
    }
}

/// The edits switching a Halo 2 shader to the template `input` names: the
/// reference, retaining authored parameters for recovery and explicit cleanup.
pub(super) fn h2_template_reference_ops(path: &str, input: &str) -> DeferredOps {
    let normalized = h2_normalize_shader_template_reference(&sanitize_ref_path(input));
    let pending_input = if normalized.is_empty() || normalized.eq_ignore_ascii_case("none") {
        "none".to_owned()
    } else {
        format!("stem:{}", tag_path::from_input(&normalized))
    };
    DeferredOps {
        pending: vec![PendingFieldEdit {
            path: path.to_owned(),
            input: pending_input,
        }],
        ..DeferredOps::default()
    }
}

pub(in crate::app::editor::shader) fn h2_template_parameter_names(root: TagStruct<'_>) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(categories) = root.field("categories").and_then(|field| field.as_block()) {
        for category in categories.iter() {
            if let Some(parameters) = category
                .field("parameters")
                .and_then(|field| field.as_block())
            {
                for parameter in parameters.iter() {
                    let name = h2_template_parameter_name(parameter);
                    if !name.is_empty() {
                        names.push(name);
                    }
                }
            }
        }
    }
    names
}

pub(super) fn h2_template_value_input(field: &str, input: &str) -> String {
    if field == "bitmap"
        && !input.eq_ignore_ascii_case("none")
        && !input.trim().is_empty()
        && !input.contains(':')
        && !crate::core::tag_path::split_extension(input)
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("bitmap"))
    {
        format!("bitm:{input}")
    } else {
        input.to_owned()
    }
}

pub(in crate::app) fn shader_color_create_popup(
    tag_key: &str,
    label: &str,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    target: &ShaderFunctionCreateTarget,
) -> MaterialColorPopup {
    let popup = MaterialColorPopup::new(label, r, g, b, a);
    // The new colour function's alpha would be read by neither engine (see
    // the `FunctionColor` swatch), so the picker offers none.
    let popup = match shader_function_create_op(target, constant_color_function_data(r, g, b, a)) {
        ShaderFunctionCreateOp::Existing(op) => popup.with_shader_op(tag_key, op),
        ShaderFunctionCreateOp::New(op) => popup.with_shader_param_op(tag_key, op),
    };
    popup.with_alpha_available(false)
}

/// Convert an absolute `.bitmap` file path from the OS file-picker into the
/// tag-reference path format used inside shader tags: tags-root-relative with
/// the `.bitmap` extension preserved.
pub(in crate::app) fn normalize_bitmap_browse_path(
    path: &std::path::Path,
    tags_root: Option<&std::path::Path>,
) -> Result<String, String> {
    let Some(root) = tags_root else {
        return Err("Selected file must be inside the tags folder".to_owned());
    };
    tag_reference_relative_path_with_extension(path, root)
}

pub(in crate::app) fn normalize_shader_template_browse_path(
    path: &std::path::Path,
    tags_root: Option<&std::path::Path>,
) -> Result<String, String> {
    let normalized = normalize_bitmap_browse_path(path, tags_root)?;
    Ok(h2_normalize_shader_template_reference(&normalized))
}

/// The row's edit, when Replace can rewrite the value it shows: a text box or tag
/// reference holding a value of the shader's own, not one the template locks. Dropdowns,
/// flags, checkboxes, colours and function graphs are left alone, as is a value the
/// shader doesn't set (its default): changing that would add an override.
fn replaceable_row_edit(row: &ShaderGridRow) -> Option<&ShaderRowEdit> {
    let edit = row.edit.as_ref()?;
    let replaceable = row.is_overridden
        && !row.template.as_ref().is_some_and(|template| template.locked)
        && matches!(
            (&edit.kind, edit.path.as_deref()),
            (
                ShaderRowEditKind::Scalar
                    | ShaderRowEditKind::Int
                    | ShaderRowEditKind::StringId
                    | ShaderRowEditKind::Text
                    | ShaderRowEditKind::BitmapRef { create: None, .. }
                    | ShaderRowEditKind::ShaderTemplateRef
                    | ShaderRowEditKind::StructuralRef { .. }
                    | ShaderRowEditKind::FunctionScalar { .. },
                Some(_),
            ) | (ShaderRowEditKind::H2FunctionScalar { .. }, _)
        );
    replaceable.then_some(edit)
}

/// Whether Replace can rewrite the value `row` shows (see [`shader_row_replace_ops`]).
pub(in crate::app) fn shader_row_is_replaceable(row: &ShaderGridRow) -> bool {
    replaceable_row_edit(row).is_some()
}

/// The edit Replace makes to set `row` to `text`: the one its box commits when `text`
/// is typed in, built by the same functions. `None` for a row Replace leaves alone;
/// with `structure_locked` (a Halo 5 tag), also for a row whose edit rewrites more than
/// a value in place.
pub(in crate::app) fn shader_row_replace_ops(
    row: &ShaderGridRow,
    text: &str,
    structure_locked: bool,
) -> Option<Result<DeferredOps, String>> {
    let edit = replaceable_row_edit(row)?;
    if structure_locked && !edit.kind.edits_in_place() {
        return None;
    }
    Some(match (&edit.kind, edit.path.as_deref()) {
        (ShaderRowEditKind::BitmapRef { .. }, path) => Ok(shader_value_edit_ops(path, None, text.trim().to_owned())),
        (ShaderRowEditKind::ShaderTemplateRef, Some(path)) => Ok(h2_template_reference_ops(path, text)),
        (ShaderRowEditKind::FunctionScalar { .. }, Some(path)) => function_scalar_ops(path, text),
        (ShaderRowEditKind::H2FunctionScalar { block_path, legacy_data }, _) => {
            h2_function_scalar_ops(block_path, legacy_data.as_deref(), text)
        }
        (_, Some(path)) => Ok(field_edit_ops(path, text)),
        (_, None) => return None,
    })
}
