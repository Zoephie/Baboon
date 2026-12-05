//! Shader override, reset, range, and value-edit application helpers.

use super::*;
use crate::core::tag_path_completion::Wanted;

/// Queue a shader row's commit, or put why it was refused on the status line.
/// A number box used to drop text that wasn't a number without a word.
fn push_shader_commit(edit: &mut FieldEditContext<'_>, commit: Result<DeferredOps, String>) {
    match commit {
        Ok(ops) => edit.push_ops(ops),
        Err(error) => {
            if let Some(status) = edit.status.as_deref_mut() {
                *status = error;
            }
        }
    }
}

/// The number typed into a shader box.
fn parse_shader_number(text: &str) -> Result<f32, String> {
    let text = text.trim();
    text.parse::<f32>()
        .map_err(|_| format!("{text:?} is not a number"))
}

/// How a shader row's one box commits without the row, from the same
/// function the row's own commit runs.
fn shader_draft_commit(
    tag_key: &str,
    buffer_key: &str,
    ops: impl Fn(&str) -> Result<DeferredOps, String> + 'static,
) -> DraftCommit {
    DraftCommit::new(tag_key, vec![buffer_key.to_owned()], move |texts| {
        ops(texts[0])
    })
}

/// Whether an explicitly overridden row's value differs from its default.
/// Colors render identical text (`"color: RGB"`) so are compared by hex;
/// inherited rows never count as modified.
pub(in crate::app) fn row_differs_from_default(row: &ShaderGridRow) -> bool {
    let Some(default) = row.default_cell.as_ref() else {
        return false;
    };
    if !row.is_overridden {
        return false;
    }
    if row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref())
        .is_some_and(|view| view.function.is_ranged())
    {
        return true;
    }
    match (row.value_cell.color.as_ref(), default.color.as_ref()) {
        (Some(value), Some(default)) => value.sc_hex != default.sc_hex,
        _ => !shader_value_text_eq(&row.value_cell.text, &default.text),
    }
}

/// A `BlockOp` that clears a shader override by deleting the owning
/// `parameters[n]` element. This is Foundation's ClearValue semantics: an
/// explicit value equal to the default is still an override, so reset must
/// remove the sparse parameter entry instead of writing the default value.
pub(super) fn reset_op_for_row(row: &ShaderGridRow) -> Option<BlockOp> {
    if !row.is_overridden {
        return None;
    }
    let row_edit = row.edit.as_ref()?;
    if matches!(
        row_edit.kind,
        ShaderRowEditKind::CreateScalarParam { .. }
            | ShaderRowEditKind::CreateFunctionColor { .. }
            | ShaderRowEditKind::CreateFunctionScalar { .. }
            | ShaderRowEditKind::H2CreateFunctionScalar { .. }
            | ShaderRowEditKind::H2CreateFunctionColor { .. }
            | ShaderRowEditKind::H2CreateTemplateValue { .. }
            | ShaderRowEditKind::H2CreateTemplateColor { .. }
            | ShaderRowEditKind::CreateFromAction(_)
    ) {
        return None;
    }
    // A sampler field is one setting of the bitmap parameter: deleting the
    // element would take its bitmap, its other sampler settings and every
    // transform with it. It resets in place (`sampler_field_reset`).
    if sampler_field_reset(row).is_some() {
        return None;
    }
    shader_parameter_delete_op_from_field_path(&row_edit.path)
}

/// The edit a row's Clear applies: deleting the override it derives from
/// its own path, or else the explicit revert the row carries.
pub(super) fn row_reset_op(row: &ShaderGridRow) -> Option<BlockOp> {
    reset_op_for_row(row).or_else(|| row.template.as_ref().and_then(|template| template.revert.clone()))
}

/// The sampler fields of a bitmap parameter element, which each row edits on
/// its own, and its image index (`real`, edited as an Int row only there).
const SAMPLER_FIELDS: [&str; 8] = [
    "bitmap filter mode",
    "bitmap address mode",
    "bitmap address mode x",
    "bitmap address mode y",
    "bitmap extern RTT mode",
    "bitmap sharpen mode",
    "bitmap comparison function",
    "real",
];

/// For a sampler row, writing its default option back into that one field.
fn sampler_field_reset(row: &ShaderGridRow) -> Option<PendingFieldEdit> {
    if !row.is_overridden {
        return None;
    }
    let edit = row.edit.as_ref()?;
    // The sharpen mode and the image index have no labels: their rows edit
    // the number itself.
    let options: &[String] = match &edit.kind {
        ShaderRowEditKind::Enum(options) => options,
        ShaderRowEditKind::Int => &[],
        _ => return None,
    };
    let leaf = edit.path.rsplit('/').next()?;
    let leaf = leaf.split_once('#').map_or(leaf, |(name, _)| name);
    if !SAMPLER_FIELDS.contains(&leaf) {
        return None;
    }
    let default = row.default_cell.as_ref()?.text.as_str();
    let index = options
        .iter()
        .position(|option| option == default)
        .or_else(|| default.parse::<usize>().ok())?;
    Some(PendingFieldEdit { path: edit.path.clone(), input: index.to_string() })
}

/// For a MATERIAL row the shader sets, emptying its `material name`: unset,
/// the shader takes its template's material, or else `default_material`.
/// The field is on the shader's root, not in a parameter element, so there
/// is nothing to delete; without this the only way back was typing nothing.
fn material_name_reset(row: &ShaderGridRow) -> Option<PendingFieldEdit> {
    if !row.is_overridden {
        return None;
    }
    let edit = row.edit.as_ref()?;
    if !matches!(edit.kind, ShaderRowEditKind::StringId) {
        return None;
    }
    let leaf = edit.path.rsplit('/').next()?;
    let leaf = leaf.split_once('#').map_or(leaf, |(name, _)| name);
    leaf.starts_with("material name")
        .then(|| PendingFieldEdit { path: edit.path.clone(), input: String::new() })
}

pub(in crate::app) enum ShaderFunctionReset {
    Field(PendingFieldEdit),
    Halo2(H2ShaderParamOp),
    Create(ShaderContextAction),
}

/// Restores a row's default, from its Clear button or its right-click menu.
fn apply_shader_clear(
    ui: &Ui,
    edit: &mut FieldEditContext<'_>,
    restored_default_id: egui::Id,
    function_reset: Option<&ShaderFunctionReset>,
    reset: Option<&BlockOp>,
) {
    // Only an in-place function reset needs a UI marker. Deleted backing
    // already renders inherited, and a marker would survive Undo and conceal
    // a restored default-valued override.
    ui.data_mut(|data| data.insert_temp(restored_default_id, function_reset.is_some()));
    if let Some(reset) = function_reset {
        match reset {
            ShaderFunctionReset::Field(value) => edit.pending.push(value.clone()),
            ShaderFunctionReset::Halo2(op) => edit.h2_shader_param_ops.push(op.clone()),
            ShaderFunctionReset::Create(action) => push_shader_context_action(edit, action),
        }
    } else if let Some(reset) = reset {
        edit.block_ops.push(reset.clone());
    }
}

/// Reset function backing in place with the encoding required by its engine.
pub(in crate::app) fn shader_function_default_edit(
    row: &ShaderGridRow,
) -> Option<ShaderFunctionReset> {
    if let Some(reset) = sampler_field_reset(row) {
        return Some(ShaderFunctionReset::Field(reset));
    }
    if let Some(reset) = material_name_reset(row) {
        return Some(ShaderFunctionReset::Field(reset));
    }
    if let Some(ShaderRowEdit {
        kind: ShaderRowEditKind::CreateFunctionScalar { target },
        ..
    }) = row.edit.as_ref()
    {
        let value = row
            .default_cell
            .as_ref()?
            .text
            .rsplit(": ")
            .next()?
            .trim()
            .parse::<f32>()
            .ok()?;
        return Some(ShaderFunctionReset::Create(shader_function_action(
            target,
            constant_function_hex(value),
        )));
    }
    let storage = match row.edit.as_ref().map(|edit| &edit.kind) {
        Some(
            ShaderRowEditKind::FunctionScalar {
                block_path,
                block_index,
            }
            | ShaderRowEditKind::FunctionColor {
                block_path,
                block_index,
            },
        ) => FunctionDataStorage::DataField(format!("{block_path}[{block_index}]/function/data")),
        Some(
            ShaderRowEditKind::H2FunctionScalar { block_path, .. }
            | ShaderRowEditKind::H2FunctionColor { block_path, .. },
        ) => FunctionDataStorage::Halo2ByteBlock(block_path.clone()),
        _ => row
            .function
            .as_ref()
            .or(row.constant_function_view.as_ref())?
            .edit
            .as_ref()?
            .data
            .clone(),
    };
    let default = row.default_cell.as_ref()?;
    let color = default.color.as_ref().map(|color| {
        let rgba = color.color32();
        [
            byte_to_float(rgba.r()),
            byte_to_float(rgba.g()),
            byte_to_float(rgba.b()),
            byte_to_float(rgba.a()),
        ]
    });
    let value = if color.is_none() {
        Some(
            default
                .text
                .rsplit(": ")
                .next()?
                .trim()
                .parse::<f32>()
                .ok()?,
        )
    } else {
        None
    };
    match storage {
        FunctionDataStorage::DataField(path) => {
            let input = if let Some([r, g, b, a]) = color {
                constant_color_function_hex(r, g, b, a)
            } else {
                constant_function_hex(value?)
            };
            Some(ShaderFunctionReset::Field(PendingFieldEdit { path, input }))
        }
        FunctionDataStorage::Halo2ByteBlock(block_path) => {
            let data = if let Some([r, g, b, a]) = color {
                h2_constant_color_function_data(r, g, b, a, None)
            } else {
                h2_constant_scalar_function_data(value?, None)
            };
            Some(ShaderFunctionReset::Halo2(
                H2ShaderParamOp::EditFunctionData { block_path, data },
            ))
        }
    }
}

pub(super) const SHADER_ROW_RIGHT_PADDING: f32 = 5.0;
const SHADER_ROW_VERTICAL_PADDING: f32 = 4.0;
// Match the section header's toggle inset.
const SHADER_ROW_OPTIONS_LEFT_PADDING: f32 = 8.0;
pub(super) const SHADER_ROW_BORDER_WIDTH: f32 = 1.0;

/// Keep four clear points above and below the content, excluding the separator.
pub(super) fn shader_row_height(content_height: f32) -> f32 {
    content_height + 2.0 * SHADER_ROW_VERTICAL_PADDING + SHADER_ROW_BORDER_WIDTH
}

pub(super) fn shader_row_inner_height(height: f32) -> f32 {
    height - 2.0 * SHADER_ROW_VERTICAL_PADDING - SHADER_ROW_BORDER_WIDTH
}

pub(super) fn shader_label_top_padding(ui: &Ui) -> f32 {
    let font = FontId::proportional(12.5);
    let height = ui
        .painter()
        .layout_no_wrap("flags".to_owned(), font, material_text())
        .size()
        .y;
    (BUTTON_HEIGHT + 8.0 - height) / 2.0
}

fn shader_reference_group(row: &ShaderGridRow) -> Option<u32> {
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

pub(super) fn shader_parameter_delete_op_from_field_path(path: &str) -> Option<BlockOp> {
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
fn shader_create_number(edit: &mut FieldEditContext<'_>, text: &str) -> Option<f32> {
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
fn shader_create_rgba(edit: &mut FieldEditContext<'_>, text: &str) -> Option<[f32; 4]> {
    let rgba = parse_shader_rgba(text);
    if rgba.is_none() {
        push_shader_commit(edit, Err(format!("{:?} is not a color", text.trim())));
    }
    rgba
}

/// Queue the edit that gives the shader its own value for `row_edit`,
/// starting from the row's current one. False when there is no such edit, or
/// the current value didn't read (the status line says so).
fn push_shader_override_create(edit: &mut FieldEditContext<'_>, row_edit: &ShaderRowEdit) -> bool {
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
            parameter_type_index,
            field,
            seed,
        } => {
            let mut initial_fields = vec![
                shader_parameter_type_initial_field(*parameter_type_index),
                ShaderParamInitialField {
                    field: (*field).to_owned(),
                    input: row_edit.current.clone(),
                },
            ];
            initial_fields.extend(seed.iter().cloned());
            edit.shader_param_ops.push(ShaderParamOp {
                parameters_block_path: parameters_block_path.clone(),
                parameter_name: parameter_name.clone(),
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
                    constant_color_function_hex(rgba[0], rgba[1], rgba[2], rgba[3]),
                ),
            );
            true
        }
        ShaderRowEditKind::CreateFunctionScalar { target } => {
            let Some(value) = shader_create_number(edit, &row_edit.current) else { return false };
            push_shader_context_action(
                edit,
                &shader_function_action(target, constant_function_hex(value)),
            );
            true
        }
        ShaderRowEditKind::H2CreateFunctionColor { create_op } => {
            edit.h2_shader_param_ops.push(create_op.clone());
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
            edit.h2_shader_param_ops.push(op);
            true
        }
        ShaderRowEditKind::H2CreateTemplateValue {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => {
            edit.h2_shader_param_ops
                .push(H2ShaderParamOp::EditTemplateBackedValue {
                    parameters_block_path: parameters_block_path.clone(),
                    parameter_name: parameter_name.clone(),
                    parameter_type_index: *parameter_type_index,
                    field: field.clone(),
                    input: h2_template_value_input(field, &row_edit.current),
                });
            true
        }
        ShaderRowEditKind::H2CreateTemplateColor {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => {
            let Some(rgba) = shader_create_rgba(edit, &row_edit.current) else { return false };
            edit.h2_shader_param_ops
                .push(H2ShaderParamOp::EditTemplateBackedValue {
                    parameters_block_path: parameters_block_path.clone(),
                    parameter_name: parameter_name.clone(),
                    parameter_type_index: *parameter_type_index,
                    field: field.clone(),
                    input: format!("{}, {}, {}", rgba[0], rgba[1], rgba[2]),
                });
            true
        }
        _ => false,
    }
}

pub(in crate::app) fn parse_shader_rgba(input: &str) -> Option<[f32; 4]> {
    let values = input
        .split(',')
        .map(str::trim)
        .map(str::parse::<f32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    match values.as_slice() {
        [r, g, b] => Some([*r, *g, *b, 1.0]),
        [r, g, b, a] => Some([*r, *g, *b, *a]),
        _ => None,
    }
}

/// Compare two grid-cell value texts, tolerating numeric formatting differences
/// (e.g. `value: 1` vs `value: 1.0`) that arise on the classic (H2) path.
fn shader_value_text_eq(a: &str, b: &str) -> bool {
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

fn shader_label_width_id() -> egui::Id {
    egui::Id::unique("shader_grid_label_width")
}

fn shader_grid_simplified_id() -> egui::Id {
    egui::Id::unique("shader_grid_simplified")
}

/// Set which grid the shader drawn next shows: Simplified (one Value
/// column) or Classic (Default and Override columns). A page sets it before
/// drawing its shader, so a tab and the Material Editor drawn in the same
/// frame each draw their own.
pub(in crate::app) fn set_shader_grid_simplified(ctx: &egui::Context, simplified: bool) {
    ctx.data_mut(|data| data.insert_temp(shader_grid_simplified_id(), simplified));
}

/// Whether the shader being drawn shows the Simplified grid. Classic until a
/// page says otherwise.
pub(in crate::app) fn shader_grid_simplified(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp::<bool>(shader_grid_simplified_id())).unwrap_or(false)
}

fn shader_grid_template_strip_id() -> egui::Id {
    egui::Id::unique("shader_grid_template_strip")
}

/// Set whether the shader drawn next has rows a template marks, so its
/// Simplified grid keeps a strip for the template's mark left of every value.
pub(super) fn set_shader_grid_template_strip(ctx: &egui::Context, strip: bool) {
    ctx.data_mut(|data| data.insert_temp(shader_grid_template_strip_id(), strip));
}

fn shader_grid_template_strip(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp::<bool>(shader_grid_template_strip_id())).unwrap_or(false)
}

/// Preferred shader-column widths, compressed together in narrow panes.
pub(in crate::app) const SHADER_GRID_MIN_WIDTH: f32 = 420.0;
const SHADER_FUNCTION_INPUT_MIN_WIDTH: f32 = 40.0;

fn shader_column_widths(ui: &Ui) -> (f32, f32) {
    let (label, default, manually_sized) = ui.data(|data| {
        let label = data.get_temp::<f32>(shader_label_width_id());
        let default = data.get_temp::<f32>(egui::Id::unique("shader_grid_default_width"));
        (label.unwrap_or(230.0).clamp(120.0, 600.0),
         default.unwrap_or(150.0).clamp(60.0, 600.0), label.is_some() || default.is_some())
    });
    let available = ui.available_width().max(SHADER_GRID_MIN_WIDTH);
    // Reserve room for two function inputs, their range toggle,
    // action buttons and gaps. Compress the leading columns in narrow panes.
    let budget = if manually_sized { available - 240.0 }
        else { (available - 240.0).min(available * 0.45) }.max(180.0);
    if label + default <= budget { return (label, default); }
    let extra = budget - 180.0;
    let preferred_extra = label + default - 180.0;
    if preferred_extra <= 0.0 { return (120.0, 60.0); }
    (120.0 + extra * (label - 120.0) / preferred_extra,
     60.0 + extra * (default - 60.0) / preferred_extra)
}

pub(super) fn shader_label_width(ui: &Ui) -> f32 { shader_column_widths(ui).0 }
/// The Default column's width. The Simplified grid shows defaults in the
/// Value column, so its Default column is only the strip that holds a
/// template's mark, on a shader with any, and is otherwise empty.
pub(super) fn shader_default_width(ui: &Ui) -> f32 {
    if !shader_grid_simplified(ui) {
        shader_column_widths(ui).1
    } else if shader_grid_template_strip(ui) {
        SHADER_VALUE_MARK_WIDTH
    } else {
        0.0
    }
}

pub(super) fn shader_grid_width(ui: &Ui) -> f32 {
    ui.available_width().max(SHADER_GRID_MIN_WIDTH)
}

pub(super) fn draw_shader_columns_header(ui: &mut Ui) {
    let label = shader_label_width(ui);
    let default = shader_default_width(ui);
    let width = shader_grid_width(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, TABLE_HEADER_HEIGHT), Sense::hover());
    ui.painter().add(table_header_background(rect));
    ui.painter().text(
        rect.left_center() + Vec2::new(label - 2.0, 0.0),
        Align2::RIGHT_CENTER,
        "Field",
        table_header_font(ui),
        ui.visuals().strong_text_color(),
    );
    for (x, text) in [(label + 12.0, "Default Value"), (label + default + 16.0, "Override Value")] {
        ui.painter().text(
            rect.left_center() + Vec2::new(x, 0.0),
            Align2::LEFT_CENTER,
            text,
            table_header_font(ui),
            ui.visuals().strong_text_color(),
        );
    }
    let dividers = [
        ("shader_grid_label_width", label + 5.0, label, 120.0, 600.0),
        (
            "shader_grid_default_width",
            label + default + 9.0,
            default,
            60.0,
            600.0,
        ),
    ];
    for (name, x, current, min, max) in dividers {
        let x = rect.left() + x;
        let response = table_header_resize_divider(ui, rect, x,
            ui.make_persistent_id(("shader_column_resize", name)));
        let start_id = egui::Id::unique(("shader_column_drag_start", name));
        if response.drag_started() {
            ui.data_mut(|d| {
                d.insert_temp(start_id, current);
                if name == "shader_grid_label_width" {
                    d.insert_temp(egui::Id::unique("shader_grid_default_width"), default);
                } else {
                    d.insert_temp(shader_label_width_id(), label);
                }
            });
        }
        if response.dragged() {
            let start = ui.data(|d| d.get_temp::<f32>(start_id)).unwrap_or(current);
            let next = (start + response.total_drag_delta().unwrap_or_default().x).clamp(min, max);
            ui.data_mut(|d| d.insert_temp(egui::Id::unique(name), next));
        }
        if response.double_clicked() {
            ui.data_mut(|d| d.remove::<f32>(egui::Id::unique(name)));
        }
    }
    paint_table_header_rule(ui, rect);
}

pub(super) fn shader_cell_scope<R>(
    ui: &mut Ui,
    rect: egui::Rect,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let inner = contents(&mut child);
    egui::InnerResponse {
        inner,
        response: child.response(),
    }
}

pub(super) fn shader_row_separator(ui: &Ui, rect: egui::Rect) {
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - SHADER_ROW_BORDER_WIDTH * 0.5,
        Stroke::new(SHADER_ROW_BORDER_WIDTH, foundation_block_edge()),
    );
}

pub(super) fn shader_reference_name(path: &str) -> &str {
    tag_path::name(path)
}

/// Native buttons in shader cells share the app's theme, hover, and focus styles.
pub(super) fn shader_action_button(
    ui: &mut Ui,
    rect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: ButtonIcon,
    label: &str,
    enabled: bool,
) -> egui::Response {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect));
    child.spacing_mut().interact_size.y = BUTTON_HEIGHT;
    let color = if icon == ButtonIcon::Clear {
        destructive_icon()
    } else {
        text_dark()
    };
    let response = child
        .add_enabled_ui(enabled, |ui| {
            let size = if label.is_empty() {
                ICON_BUTTON_SIZE
            } else {
                rect.size()
            };
            let response = ui.add(egui::Button::new("").min_size(size));
            let icon_center = if label.is_empty() {
                response.rect.center()
            } else {
                egui::pos2(
                    response.rect.left() + BUTTON_TEXT_PADDING_X + BUTTON_ICON_SIZE / 2.0,
                    response.rect.center().y,
                )
            };
            let icon_rect =
                egui::Rect::from_center_size(icon_center, Vec2::splat(BUTTON_ICON_SIZE));
            paint_button_icon_at(ui, icon, icon_rect, color);
            if !label.is_empty() {
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
                });
                ui.painter().text(
                    egui::pos2(
                        icon_rect.right() + BUTTON_ICON_TEXT_GAP,
                        response.rect.center().y,
                    ),
                    Align2::LEFT_CENTER,
                    label,
                    egui::TextStyle::Button.resolve(ui.style()),
                    color,
                );
            }
            response
        })
        .inner;
    #[cfg(test)]
    if icon == ButtonIcon::Clear {
        ui.data_mut(|d| {
            let rects = d.get_temp_mut_or_default::<Vec<egui::Rect>>(egui::Id::unique(
                "shader_clear_test_rects",
            ));
            rects.push(response.rect);
        });
    }
    response
}

fn shader_optional_arguments_menu(
    ui: &mut Ui,
    row_label: &str,
    items: &[ShaderContextItem],
    edit: &mut FieldEditContext<'_>,
) {
    ui.label(RichText::new("Optional Arguments").color(text_dark().gamma_multiply(0.5)));
    for item in items {
        let mut enabled = item.disable.is_some();
        let response = ui.baboon_checkbox(&mut enabled, &item.label);
        if response.changed() {
            if enabled {
                push_shader_context_action(edit, &item.action);
            } else if item.confirm_disable {
                close_menu(ui);
                ui.data_mut(|data| data.insert_temp(
                    edit.widget_id(("shader_optional_disable", row_label)), item.label.clone(),
                ));
            } else if let Some(action) = &item.disable {
                push_shader_context_action(edit, action);
            }
        }
        response.on_hover_text(if item.disable.is_none() {
            "Enable this optional argument"
        } else if item.confirm_disable {
            "Remove this argument; confirmation is required before clearing its saved value or animation"
        } else {
            "Disable this argument"
        });
    }
}

fn shader_optional_arguments_confirmation(
    ui: &Ui,
    row_label: &str,
    items: &[ShaderContextItem],
    edit: &mut FieldEditContext<'_>,
) {
    let id = edit.widget_id(("shader_optional_disable", row_label));
    let Some(label) = ui.data(|data| data.get_temp::<String>(id)) else { return; };
    // Resolve the current action, rather than retaining block indices from an
    // earlier frame if the document changes while the confirmation is open.
    let Some(action) = items.iter().find(|item| item.label == label)
        .and_then(|item| item.disable.as_ref()) else {
        ui.data_mut(|data| data.remove::<String>(id));
        return;
    };
    let mut confirm = false;
    let mut cancel = false;
    let modal = egui::Modal::new(id.with("modal"))
        .frame(egui::Frame::window(ui.style()))
        .show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            crate::app::search::draw_icon_window_header_without_close(
                ui, "Disable Optional Argument?", ButtonIcon::Other,
            );
            ui.add_space(12.0);
            ui.label(format!("Disabling '{label}' on '{row_label}' will remove its saved value and any animation. Enabling it again will start from the default."));
            ui.add_space(12.0);
            popup_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked();
                    confirm = icon_text_button(ui, ButtonIcon::Confirm, "Disable Argument", true).clicked();
                });
            });
        });
    if confirm {
        push_shader_context_action(edit, action);
    }
    if confirm || cancel || modal.should_close() {
        ui.data_mut(|data| data.remove::<String>(id));
    }
}

/// Select the whole value when a numeric text field is double-clicked.
///
/// egui's native double-click selects a "word", and a decimal point splits
/// `0.0` into two of them — so a double-click grabbed only the fraction and
/// replacing a value took several clicks. Whole-value selection is what
/// egui's own DragValue does on interaction, and what a small value cell
/// wants; the path and reference fields keep word selection, which is useful
/// for editing one segment.
fn select_all_on_double_click(ui: &Ui, response: &egui::Response, text: &str) {
    if !response.double_clicked() {
        return;
    }
    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            )));
        state.store(ui.ctx(), response.id);
    }
}

pub(in crate::app) fn draw_shader_grid_row(
    ui: &mut Ui,
    row: &ShaderGridRow,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
) {
    draw_shader_grid_row_inner(ui, row, depth, color_popup, function_popup, edit, None);
}

pub(super) fn draw_unused_shader_grid_row(
    ui: &mut Ui,
    row: &ShaderGridRow,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
    delete: &BlockOp,
) {
    draw_shader_grid_row_inner(ui, row, 0, color_popup, function_popup, edit, Some(delete));
}

/// Whether `kind` writes a value where it stands: a number, a flag, a
/// colour, an option. The rest add or remove elements, or rewrite a
/// reference, a string_id or a function's bytes, which a tag whose structure
/// is locked ([`FieldEditContext::structure_locked`], Halo 5's) can't take.
fn edits_in_place(kind: &ShaderRowEditKind) -> bool {
    matches!(
        kind,
        ShaderRowEditKind::Scalar
            | ShaderRowEditKind::Int
            | ShaderRowEditKind::Bool { create: None }
            | ShaderRowEditKind::ColorField { .. }
            | ShaderRowEditKind::Enum(_)
            | ShaderRowEditKind::Flags(_)
    )
}

fn draw_shader_grid_row_inner(
    ui: &mut Ui,
    row: &ShaderGridRow,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
    unused_delete: Option<&BlockOp>,
) {
    // A locked tag keeps only the edits that write a value in place; the
    // row draws read-only otherwise, and nothing below adds or deletes.
    let editable = edit.editable;
    if edit.structure_locked && !row.edit.as_ref().is_some_and(|row_edit| edits_in_place(&row_edit.kind)) {
        edit.editable = false;
    }
    draw_shader_grid_row_body(ui, row, depth, color_popup, function_popup, edit, unused_delete);
    edit.editable = editable;
}

fn draw_shader_grid_row_body(
    ui: &mut Ui,
    row: &ShaderGridRow,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
    unused_delete: Option<&BlockOp>,
) {
    let tag_key = edit.tag_key;
    let editable = edit.editable;
    // Adding or deleting elements: never on a tag whose structure is locked.
    let restructurable = editable && !edit.structure_locked;
    let available = shader_grid_width(ui);
    let base_label_width = shader_label_width(ui);
    let indent = (depth as f32 * 10.0).min((base_label_width - 110.0).max(0.0));
    let label_width = base_label_width - indent;
    let default_width = shader_default_width(ui);
    let simplified = shader_grid_simplified(ui);
    let restored_default_id = edit.widget_id(("shader_restored_default", &row.label));
    // Keep optional function rows available after restoring their value. The
    // tag retains their default backing; this tracks whether to show the
    // default affordance or actively edit an explicit default-valued override.
    let restored_default = ui.data(|data| data.get_temp::<bool>(restored_default_id).unwrap_or(false))
        && !row_differs_from_default(row);
    // The row shows its default: the shader has nothing of its own there
    // yet (its edit would create it), or its own was reset to the default
    // and is kept only as backing. A field the shader always has (Halo 2's
    // standard parameters, a flag) is its own value, default or not.
    let at_default = restored_default
        || (!row.is_overridden
            && match row.edit.as_ref() {
                Some(row_edit) => creates_its_value(&row_edit.kind),
                None => row.default_cell.is_some(),
            });
    // Classic asks for Override Default first; Simplified edits straight away.
    let show_override = !simplified && editable && (restored_default || (!row.is_overridden
        && row.edit.as_ref().is_some_and(|row_edit| creates_its_value(&row_edit.kind))));
    let range_control = shader_range_control(row);
    let create_function = row.create_anim_op.clone().or_else(|| {
        let row_edit = row.edit.as_ref()?;
        match &row_edit.kind {
            ShaderRowEditKind::CreateFunctionScalar { target } => Some(shader_function_action(
                target,
                constant_function_hex(row_edit.current.parse::<f32>().ok()?),
            )),
            ShaderRowEditKind::CreateFunctionColor { target } => {
                let [r, g, b, a] = parse_shader_rgba(&row_edit.current)?;
                Some(shader_function_action(
                    target,
                    constant_color_function_hex(r, g, b, a),
                ))
            }
            _ => None,
        }
    });
    let function_capable = row.function.is_some()
        || row.constant_function_view.is_some()
        || range_control.is_some()
        || row.create_anim_op.is_some()
        || row.edit.as_ref().is_some_and(|edit| {
            matches!(
                edit.kind,
                ShaderRowEditKind::CreateFunctionScalar { .. }
                    | ShaderRowEditKind::CreateFunctionColor { .. }
                    | ShaderRowEditKind::H2CreateFunctionScalar { .. }
                    | ShaderRowEditKind::H2CreateFunctionColor { .. }
            )
        });
    let paste_create = shader_function_create_action(row, range_control.as_ref(), create_function.as_ref());
    let function_clipboard =
        RowFunctionClipboard::for_row(row, paste_create.as_ref(), editable, restructurable);
    // Set when the row draws no function button: its own menu then resets it.
    let mut plain_row = false;
    let has_range_input = !show_override && function_capable;
    let ranged = !show_override
        && range_control.as_ref().is_some_and(|control| {
            control.function.color_graph_type() == ColorGraphType::Scalar
                && control.function.is_ranged()
        });
    let function_reset = (editable && unused_delete.is_none())
        .then(|| shader_function_default_edit(row))
        .flatten()
        .filter(|reset| restructurable || !matches!(reset, ShaderFunctionReset::Create(_)));
    let reset = (restructurable && function_reset.is_none())
        .then(|| {
            unused_delete
                .cloned()
                .or_else(|| row_reset_op(row))
        })
        .flatten();
    // Nothing to clear on a Simplified row at its default (an unused
    // parameter's Clear removes it, so that one stays).
    let has_clear = !show_override
        && !(simplified && at_default && unused_delete.is_none())
        && (function_reset.is_some() || reset.is_some());
    // The Optional Arguments add and remove elements, which a locked
    // structure (Halo 5's) refuses, so they are offered only where the Clear
    // button's own structural reset would be.
    let menu_items = row.context_menu.as_ref()
        .filter(|_| restructurable)
        .map(|menu| menu.items.as_slice())
        .filter(|items| !items.is_empty());
    let clear_label = if unused_delete.is_some() {
        "Remove unused parameter"
    } else {
        "Reset to default"
    };
    // A function's right-click menu: the Clear button's reset, then Copy and
    // Paste Function.
    let has_function_menu = has_clear || function_clipboard.has_items();
    let function_menu = |ui: &mut Ui, edit: &mut FieldEditContext<'_>| {
        if has_clear {
            if icon_text_button(ui, ButtonIcon::Clear, clear_label, true).clicked() {
                apply_shader_clear(
                    ui, edit, restored_default_id, function_reset.as_ref(), reset.as_ref(),
                );
                close_menu(ui);
            }
            if function_clipboard.has_items() {
                ui.separator();
            }
        }
        function_clipboard.menu(ui, edit);
    };
    let graph_preview = row.function.as_ref().or(row.constant_function_view.as_ref())
        .filter(|view| view.function.function_type() != FunctionType::Constant);
    let color_preview = !show_override && row.is_overridden && row.edit.as_ref().is_some_and(|edit| {
        matches!(edit.kind,
            ShaderRowEditKind::ColorField { .. }
            | ShaderRowEditKind::FunctionColor { .. }
            | ShaderRowEditKind::H2FunctionColor { .. }
            | ShaderRowEditKind::H2CreateTemplateColor { .. }
        ) && parse_shader_rgba(&edit.current).is_some()
    });
    let preview_candidate = !show_override && (graph_preview.is_some() || color_preview);
    let show_range_values = ranged && !preview_candidate;
    const PREVIEW_WIDTH: f32 = 96.0;
    let right_controls_width = if show_override {
        SHADER_ROW_RIGHT_PADDING
    } else if function_capable {
        // Keep value and range columns aligned even before function backing
        // exists, or when this row has no Clear action yet.
        SHADER_ROW_RIGHT_PADDING + BUTTON_HEIGHT * 2.0 + 4.0
    } else {
        // A Simplified row keeps Clear's place while at its default, so its
        // other buttons don't move when it gets a value of its own.
        shader_right_controls_width(row, false, has_clear || (simplified && editable))
    };
    let value_width =
        (available - label_width - indent - default_width - 16.0 - right_controls_width).max(40.0);
    // Split the complete override area, including the trailing action buttons,
    // into Input and Range groups. In narrow panes the Range group keeps room
    // for its checkbox, text field and buttons before Input takes the rest.
    let input_group_width = if has_range_input {
        let trailing_controls = right_controls_width - SHADER_ROW_RIGHT_PADDING;
        let half = (value_width + trailing_controls - 4.0) / 2.0;
        let maximum = value_width - 8.0 - H2_RANGE_CONTROL_WIDTH - 4.0
            - SHADER_FUNCTION_INPUT_MIN_WIDTH;
        half.clamp(SHADER_FUNCTION_INPUT_MIN_WIDTH, maximum.max(SHADER_FUNCTION_INPUT_MIN_WIDTH))
    } else { value_width };
    // A preview has a fixed width and only takes space when it is drawn.
    // Compact panes omit it before squeezing either text field below its minimum.
    let preview_width = if preview_candidate
        && input_group_width >= PREVIEW_WIDTH + 6.0 + SHADER_FUNCTION_INPUT_MIN_WIDTH {
        PREVIEW_WIDTH
    } else { 0.0 };
    let has_preview = preview_width > 0.0;
    let height = if show_range_values {
        shader_row_height(56.0)
    } else if graph_preview.is_some() && has_preview && !show_override {
        shader_grid_row_height(ui, row, value_width).max(shader_row_height(40.0))
    } else {
        shader_grid_row_height(ui, row, value_width)
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(available, height), Sense::click());
    let nonconstant_function = row
        .function
        .as_ref()
        .or(row.constant_function_view.as_ref())
        .is_some_and(|view| view.function.function_type() != FunctionType::Constant);
    let bitmap = matches!(
        row.parameter_type.as_deref(),
        Some("bitmap" | "tag reference")
    ) || row.edit.as_ref().is_some_and(|edit| {
        matches!(
            edit.kind,
            ShaderRowEditKind::BitmapRef { .. }
                | ShaderRowEditKind::ShaderTemplateRef
                | ShaderRowEditKind::StructuralRef { .. }
        )
    });
    let fill = if nonconstant_function {
        // Rows are cached across theme changes. Resolve semantic colors when
        // painting instead of keeping the color from model construction.
        material_function_row()
    } else if bitmap {
        material_ref_row()
    } else {
        Color32::TRANSPARENT
    };
    let row_text = material_text();
    ui.painter().rect_filled(rect, 0.0, fill);
    let modified = row_differs_from_default(row);
    if modified || unused_delete.is_some() {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.left_top(), Vec2::new(3.0, height)),
            0.0,
            if unused_delete.is_some() {
                unused_value_text()
            } else {
                shader_modified_accent()
            },
        );
    }

    let mut label_rect = egui::Rect::from_min_size(
        rect.left_top() + Vec2::new(4.0 + indent, 0.0),
        Vec2::new(label_width, height - SHADER_ROW_BORDER_WIDTH),
    );
    if menu_items.is_some() {
        label_rect.min.x = label_rect.left().max(
            rect.left() + SHADER_ROW_OPTIONS_LEFT_PADDING + BUTTON_HEIGHT + 4.0,
        );
    }
    if function_capable && !nonconstant_function {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                rect.left_top() + Vec2::new(3.0, 0.0),
                label_rect.right_bottom(),
            ),
            0.0,
            material_function_row(),
        );
    }
    let flags_row = row
        .edit
        .as_ref()
        .is_some_and(|edit| matches!(edit.kind, ShaderRowEditKind::Flags(_)));
    let (label_position, label_alignment) = if show_range_values {
        (
            label_rect.right_top() + Vec2::new(-6.0, 16.0),
            Align2::RIGHT_CENTER,
        )
    } else if flags_row {
        (
            label_rect.right_top() + Vec2::new(-6.0, shader_label_top_padding(ui)),
            Align2::RIGHT_TOP,
        )
    } else {
        (
            label_rect.right_center() - Vec2::new(6.0, 0.0),
            Align2::RIGHT_CENTER,
        )
    };
    // Truncated once to the space the label is painted in, which the
    // Optional Arguments button can narrow; the hover below compares the same
    // text, so a label cut short there still offers its full name.
    let painted_label = truncate_for_cell(&row.label, label_rect.width() - 12.0);
    let label_truncated = painted_label != row.label;
    ui.painter().text(
        label_position,
        label_alignment,
        painted_label,
        FontId::proportional(12.5),
        if unused_delete.is_some() {
            unused_value_text()
        } else {
            row_text
        },
    );
    // Per-parameter "help": hovering the label shows the full (untruncated) name
    // plus its parameter type — rmop parameters carry no description text.
    if unused_delete.is_some() || label_truncated {
        let hover = if unused_delete.is_some() {
            format!(
                "{}\nUnused in the current shader template. Clear removes this saved parameter and its functions.",
                row.label
            )
        } else {
            match row.parameter_type.as_deref() {
                Some(parameter_type) => format!("{}\n{}", row.label, parameter_type),
                None => row.label.clone(),
            }
        };
        ui.interact(
            label_rect,
            ui.make_persistent_id(("shader_label_hover", &row.label)),
            Sense::hover(),
        )
        .on_hover_text(hover);
    }
    let default_rect = egui::Rect::from_min_size(
        label_rect.right_top() + Vec2::new(2.0, 4.0),
        Vec2::new(default_width, shader_row_inner_height(height)),
    );
    if simplified {
        // No Default column: the value shows it.
    } else if let Some(ShaderRowEdit {
        kind: ShaderRowEditKind::Flags(options),
        ..
    }) = row.edit.as_ref()
    {
        let mask = row
            .default_cell
            .as_ref()
            .and_then(|cell| cell.text.parse::<u64>().ok())
            .unwrap_or(0);
        let mut defaults = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("shader_default_flags", &row.label))
                .max_rect(default_rect),
        );
        defaults.set_opacity(defaults.opacity().min(0.5));
        defaults.visuals_mut().disabled_alpha = 1.0;
        paint_flag_panel(&defaults, default_rect);
        for (bit, option) in options.iter().enumerate() {
            let id = defaults.make_persistent_id(("shader_default_flag", bit));
            draw_flag_option(&mut defaults, default_rect, bit, id, option, None,
                mask & 1u64.checked_shl(bit as u32).unwrap_or(0) != 0, false);
        }
    } else {
        draw_shader_grid_cell_with_icon(
            ui,
            default_rect,
            row.default_cell.as_ref(),
            &format!("default:{}", row.label),
            color_popup,
            shader_reference_group(row),
            edit.game,
        );
    }
    // Classic marks the Default cell. Simplified marks the strip left of the
    // value: green while the row shows the template's value, red while the
    // template locks it.
    let mark = row.template.as_ref().filter(|mark| !simplified || mark.locked || at_default);
    draw_template_mark(ui, default_rect, mark, row.is_overridden, &row.label);
    draw_lock_toggle(ui, label_rect, row.template.as_ref(), edit, &row.label);

    let value_left = default_rect.right() + 6.0;
    let controls_left = rect.right() - right_controls_width;
    let value_right = (controls_left
        - if right_controls_width > SHADER_ROW_RIGHT_PADDING {
            4.0
        } else {
            0.0
        })
    .max(value_left + 40.0);
    let full_value_rect = egui::Rect::from_min_max(
        egui::pos2(value_left, default_rect.top()),
        egui::pos2(value_right, default_rect.bottom()),
    );
    let mut content_value_rect = full_value_rect;
    if has_preview {
        content_value_rect.min.x += preview_width + 6.0;
    }
    let mut value_rect = content_value_rect;
    let range_input_rect = if has_range_input {
        // The first group's input fills all space its preview does not use.
        // The second group's position is independent of whether a preview exists.
        value_rect.max.x = full_value_rect.left() + input_group_width;
        Some(egui::Rect::from_min_max(
            egui::pos2(value_rect.right() + 8.0, full_value_rect.top()),
            full_value_rect.right_bottom(),
        ))
    } else {
        None
    };
    // Editable value cell when the row carries an edit path and the tag is
    // writable; otherwise the read-only painted cell.
    if !show_override && graph_preview.is_some() {
        draw_shader_function_name(ui, value_rect, row, edit, false);
    } else if color_preview && has_preview {
        ui.painter().text(
            value_rect.left_center() + Vec2::new(4.0, 0.0),
            Align2::LEFT_CENTER,
            truncate_for_cell(&row.value_cell.text, value_rect.width() - 8.0),
            egui::TextStyle::Body.resolve(ui.style()),
            material_text(),
        );
    } else if show_range_values && let Some(control) = range_control.as_ref() {
        draw_shader_range_values(ui, value_rect, row, control, edit);
    } else if show_override && let Some(row_edit) = row.edit.as_ref() {
        shader_cell_scope(ui, value_rect, |ui| {
            let response = ui
                .add(egui::Button::new("Override Default").min_size(Vec2::new(0.0, BUTTON_HEIGHT)));
            if response
                .on_hover_text("Create an explicit override initialized from the default")
                .clicked()
            {
                ui.data_mut(|data| data.insert_temp(restored_default_id, false));
                if !row.is_overridden {
                    push_shader_override_create(edit, row_edit);
                }
            }
        });
    } else if simplified && let Some(row_edit) = row.edit.as_ref() {
        let resets = function_reset.is_some() || reset.is_some();
        let cleared = draw_simplified_value(
            ui, value_rect, row, row_edit, at_default, resets, editable, edit, color_popup, color_preview,
        );
        if cleared {
            apply_shader_clear(ui, edit, restored_default_id, function_reset.as_ref(), reset.as_ref());
        }
    } else if let (true, Some(row_edit)) = (editable, row.edit.as_ref()) {
        if color_preview && !has_preview {
            draw_shader_editable_value_with_color_preview(ui, value_rect, &row.label, row_edit, edit, color_popup, true);
        } else {
            draw_shader_editable_value(ui, value_rect, &row.label, row_edit, edit, color_popup);
        }
    } else {
        // Read-only: in the Simplified grid, a value at its default is dimmed.
        let mut cell_ui = ui.new_child(egui::UiBuilder::new()
            .id_salt(("shader_value_cell", &row.label)).max_rect(ui.max_rect()));
        if simplified && at_default && row.default_cell.is_some() {
            cell_ui.multiply_opacity(SHADER_DEFAULT_OPACITY);
        }
        draw_shader_grid_cell_with_icon(
            &mut cell_ui,
            value_rect,
            Some(&row.value_cell),
            &format!("value:{}", row.label),
            color_popup,
            shader_reference_group(row),
            edit.game,
        );
    }
    // A value of the row's own shows its default on hover, as Classic's
    // Default column would.
    // The text is built only while hovered: this runs every frame for every
    // overridden row.
    if simplified && !at_default && row.default_cell.is_some() {
        let response =
            ui.interact(value_rect, edit.widget_id(("shader_default_hover", &row.label)), Sense::hover());
        if response.hovered()
            && let Some(text) = shader_default_hover(row)
        {
            response.on_hover_text(text);
        }
    }
    let next_function_x = controls_left.max(full_value_rect.right() + 4.0);
    if let Some(range_input_rect) = range_input_rect {
        let range_rect = egui::Rect::from_min_size(
            range_input_rect.min,
            Vec2::new(H2_RANGE_CONTROL_WIDTH, BUTTON_HEIGHT),
        );
        if let Some(control) = range_control.as_ref() {
            draw_shader_range_checkbox(ui, range_rect, control, edit);
        } else {
            ui.painter().text(
                range_rect.left_center(),
                Align2::LEFT_CENTER,
                "range:",
                egui::TextStyle::Body.resolve(ui.style()),
                material_text(),
            );
        }
        let input_rect = egui::Rect::from_min_max(
            range_rect.right_top() + Vec2::new(4.0, 0.0),
            egui::pos2(range_input_rect.right(), range_rect.bottom()),
        );
        draw_shader_range_name(ui, input_rect, row, edit);
    }

    if !show_override && has_preview && let Some(function) = graph_preview {
        let preview_rect = egui::Rect::from_min_size(
            egui::pos2(full_value_rect.left(), rect.top() + 4.0),
            Vec2::new(preview_width, shader_row_inner_height(rect.height())),
        );
        let preview_response = function_graph_preview_button(
            ui, preview_rect, &function.function,
            edit.widget_id(("shader_function_preview", &row.label)),
        );
        if has_function_menu {
            context_menu(&preview_response, |ui| function_menu(ui, edit));
        }
        let preview_response = preview_response.on_hover_text("Open function editor");
        if preview_response.clicked() {
            *function_popup = Some(FunctionPopup::new(
                tag_key.to_owned(), row.label.clone(), function.clone(),
                editable && function.edit.is_some(),
            ));
        }
    } else if has_preview && color_preview && let Some(row_edit) = row.edit.as_ref() {
        let preview_rect = egui::Rect::from_min_size(
            egui::pos2(full_value_rect.left(), value_rect.top()),
            Vec2::new(preview_width, BUTTON_HEIGHT),
        );
        // Reuse the color cell's popup/write targets, with a separate widget
        // scope so the value cell and preview remain independently clickable.
        if editable {
            ui.push_id(("shader_color_preview", &row.label), |ui| {
                draw_shader_editable_value_with_color_preview(
                    ui, preview_rect, &row.label, row_edit, edit, color_popup, true,
                );
            });
        } else if ui.interact(preview_rect, edit.widget_id(("shader_color_preview", &row.label)), Sense::click())
            .on_hover_text("View color").clicked()
        {
            color_popup.clone_from(&row.value_cell.color);
        }
        if !editable && let Some([r, g, b, _]) = parse_shader_rgba(&row_edit.current) {
            paint_color_preview(ui, preview_rect, Color32::from_rgb(
                float_channel_to_u8(r), float_channel_to_u8(g), float_channel_to_u8(b),
            ));
        }
    }

    if !show_override && let Some(function) = row.function.as_ref() {
        // Function viewer; the shared Clear control is placed last below.
        let button_rect = egui::Rect::from_min_size(
            egui::pos2(next_function_x, value_rect.top()),
            ICON_BUTTON_SIZE,
        );
        let click_response = shader_action_button(
            ui,
            button_rect,
            format!("shader_function:{}", row.label),
            ButtonIcon::Function,
            "",
            true,
        );
        if has_function_menu {
            context_menu(&click_response, |ui| function_menu(ui, edit));
        }
        let click_response = click_response.on_hover_text("Click to open function viewer");
        if click_response.clicked() {
            *function_popup = Some(FunctionPopup::new(
                tag_key.to_owned(),
                row.label.clone(),
                function.clone(),
                editable && function.edit.is_some(),
            ));
        }
    } else if !show_override && let Some(func_view) = row.constant_function_view.as_ref() {
        // Constant-function row: open the graph without intercepting its input.
        let f_rect = egui::Rect::from_min_size(
            egui::pos2(next_function_x, value_rect.top()),
            ICON_BUTTON_SIZE,
        );
        let open_response = shader_action_button(
            ui,
            f_rect,
            format!("shader_cfn_open:{}", row.label),
            ButtonIcon::Function,
            "",
            true,
        );
        if has_function_menu {
            context_menu(&open_response, |ui| function_menu(ui, edit));
        }
        if open_response.on_hover_text("Open function graph editor").clicked() {
            *function_popup = Some(FunctionPopup::new(
                tag_key.to_owned(),
                row.label.clone(),
                func_view.clone(),
                editable && func_view.edit.is_some(),
            ));
        }
    } else if let (true, Some(action)) = (restructurable && !show_override, create_function.as_ref()) {
        // No animated parameter yet — show an "f()+" button to create one.
        let button_rect = egui::Rect::from_min_size(
            egui::pos2(next_function_x, value_rect.top()),
            Vec2::new(24.0, BUTTON_HEIGHT),
        );
        let add_response = shader_action_button(
            ui,
            button_rect,
            format!("shader_create_anim:{}", row.label),
            ButtonIcon::Function,
            "",
            true,
        );
        if has_function_menu {
            context_menu(&add_response, |ui| function_menu(ui, edit));
        }
        let add_response = add_response.on_hover_text("Add function initialized to the default value");
        if add_response.clicked() {
            push_shader_context_action(edit, action);
        }
    } else {
        plain_row = true;
    }
    // A row's right-click menu, like a bitmap row's: Reset to default, then
    // Copy and Paste Function, then any optional arguments. A function row
    // shares its function button's menu.
    // Its reset is the Clear button's: the element delete derived from the
    // row, or else the revert a template lock carries, on the same terms.
    let row_reset = plain_row
        .then(|| (restructurable && row.is_overridden)
            .then(|| unused_delete.cloned().or_else(|| row_reset_op(row)))
            .flatten())
        .flatten();
    let row_menu_items = menu_items.filter(|_| plain_row);
    let row_has_menu = if plain_row {
        row_reset.is_some() || row_menu_items.is_some() || function_clipboard.has_items()
    } else {
        has_function_menu
    };
    if row_has_menu {
        // context_menu takes &self so call it first; on_hover_text takes self.
        context_menu(&response, |ui| {
            if !plain_row {
                function_menu(ui, edit);
                return;
            }
            if let Some(reset) = row_reset.clone()
                && icon_text_button(ui, ButtonIcon::Clear, clear_label, true).clicked()
            {
                edit.block_ops.push(reset);
                close_menu(ui);
            }
            let mut above = row_reset.is_some();
            if function_clipboard.has_items() {
                if above {
                    ui.separator();
                }
                function_clipboard.menu(ui, edit);
                above = true;
            }
            if let Some(items) = row_menu_items {
                if above {
                    ui.separator();
                }
                shader_optional_arguments_menu(ui, &row.label, items, edit);
            }
        });
    }
    if plain_row && let Some(parameter_type) = row.parameter_type.as_deref() {
        response.on_hover_text(parameter_type);
    }
    if let Some(items) = menu_items {
        const MENU_WIDTH: f32 = 200.0;
        let menu_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.left() + SHADER_ROW_OPTIONS_LEFT_PADDING,
                value_rect.top(),
            ),
            ICON_BUTTON_SIZE,
        );
        let mut child = ui.new_child(egui::UiBuilder::new()
            .id_salt(("shader_optional_arguments", &row.label)).max_rect(menu_rect));
        let menu_response = icon_menu_button(
            &mut child, ButtonIcon::Other, "Optional Arguments",
            |ui| {
                ui.set_width(MENU_WIDTH - egui::Frame::menu(ui.style()).total_margin().sum().x);
                shader_optional_arguments_menu(ui, &row.label, items, edit);
            },
        );
        #[cfg(test)]
        ui.data_mut(|data| data.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(
            egui::Id::unique("shader_options_test_rects"),
        ).push((row.label.clone(), menu_response.rect)));
        #[cfg(not(test))]
        let _ = menu_response;
    }
    if has_clear {
        let clear_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - SHADER_ROW_RIGHT_PADDING - 24.0,
                value_rect.top(),
            ),
            Vec2::splat(24.0),
        );
        if shader_action_button(
            ui,
            clear_rect,
            ("shader_clear_default", &row.label),
            ButtonIcon::Clear,
            "",
            true,
        )
        .on_hover_text(if unused_delete.is_some() {
            "Remove this unused parameter and its saved functions"
        } else {
            "Restore the default value"
        })
        .clicked()
        {
            apply_shader_clear(ui, edit, restored_default_id, function_reset.as_ref(), reset.as_ref());
        }
    }
    if let Some(items) = menu_items {
        shader_optional_arguments_confirmation(ui, &row.label, items, edit);
    }
    // Paint after fills and controls so the row border stays visible.
    shader_row_separator(ui, rect);
}

fn is_h2_function_view(function: &FunctionView) -> bool {
    function
        .edit
        .as_ref()
        .is_some_and(|edit| matches!(edit.data, FunctionDataStorage::Halo2ByteBlock(_)))
}

fn shader_grid_row_height(_ui: &mut Ui, row: &ShaderGridRow, _value_width: f32) -> f32 {
    if let Some(ShaderRowEdit {
        kind: ShaderRowEditKind::Flags(options),
        ..
    }) = row.edit.as_ref()
    {
        shader_row_height(flag_panel_height(options.len(), false))
    } else {
        shader_row_height(BUTTON_HEIGHT)
    }
}

const H2_RANGE_CONTROL_WIDTH: f32 = 76.0;

fn shader_right_controls_width(row: &ShaderGridRow, has_h2_range: bool, has_clear: bool) -> f32 {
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
enum H2RangeControl {
    Existing { block_path: String, data: Vec<u8> },
    Create { op: H2ShaderParamOp, data: Vec<u8> },
}

/// The range control a row offers, for a scalar function only: a color
/// function's bytes 4-19 hold its colors, not a range, so a range written there
/// overwrote color slot 1 (the engine's `set_clamp_range` refuses the same).
#[cfg(test)]
fn h2_range_control_for_row(row: &ShaderGridRow) -> Option<H2RangeControl> {
    h2_range_control_candidate(row).filter(|control| match control {
        H2RangeControl::Existing { data, .. } => !h2_is_color_function(data),
        H2RangeControl::Create { data, .. } => !h2_is_color_function(data),
    })
}

fn h2_range_control_candidate(row: &ShaderGridRow) -> Option<H2RangeControl> {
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

fn h2_range_control_from_function(function: &FunctionView) -> Option<H2RangeControl> {
    let edit = function.edit.as_ref()?;
    let FunctionDataStorage::Halo2ByteBlock(block_path) = &edit.data else {
        return None;
    };
    Some(H2RangeControl::Existing {
        block_path: block_path.clone(),
        data: function.data_bytes(),
    })
}

fn h2_initial_function_data_from_op(op: &H2ShaderParamOp) -> Option<Vec<u8>> {
    match op {
        H2ShaderParamOp::EnsureAnimationProperty {
            initial_function_data,
            ..
        } => Some(initial_function_data.clone()),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn h2_function_range_enabled(data: &[u8]) -> bool {
    data.get(1)
        .copied()
        .is_some_and(|flags| flags & h2_flags::RANGE != 0)
}

#[cfg(test)]
pub(super) fn h2_function_range_value(data: &[u8]) -> Option<f32> {
    Some(f32::from_le_bytes(data.get(8..12)?.try_into().ok()?))
}

#[cfg(test)]
use blam_tags::tag_function::h2::flags as h2_flags;

/// Whether H2 function bytes describe a color function: the flags' high nibble
/// is its color count, zero for a scalar.
#[cfg(test)]
fn h2_is_color_function(data: &[u8]) -> bool {
    data.get(1)
        .is_some_and(|flags| flags >> h2_flags::COLOR_GRAPH_TYPE_SHIFT != 0)
}

/// `data` with its range turned on or off and its range value set. A color
/// function is returned unchanged: it has no range.
#[cfg(test)]
pub(super) fn h2_function_data_with_range(
    data: &[u8],
    enabled: bool,
    value: Option<f32>,
) -> Vec<u8> {
    if h2_is_color_function(data) {
        return data.to_vec();
    }
    let mut next = data.to_vec();
    if next.len() < 12 {
        next.resize(12, 0);
    }
    if enabled {
        next[1] |= h2_flags::RANGE;
    } else {
        next[1] &= !h2_flags::RANGE;
    }
    if let Some(value) = value {
        next[8..12].copy_from_slice(&value.to_le_bytes());
    }
    next
}

fn h2_range_data_ops(control: &H2RangeControl, data: Vec<u8>) -> DeferredOps {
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
enum ShaderRangeOwner {
    Halo2(H2RangeControl),
    Field(String),
    Create(ShaderFunctionCreateTarget),
}

#[derive(Clone)]
pub(super) struct ShaderRangeControl {
    owner: ShaderRangeOwner,
    function: TagFunction,
}

impl ShaderRangeControl {
    /// Whether its range can be changed here. A row with no function yet
    /// gains one by adding an element, which a structure-locked tag (Halo 5)
    /// refuses, so there it stays read-only, as the grid's other creates do.
    fn editable(&self, editable: bool, structure_locked: bool) -> bool {
        editable && (!structure_locked || !matches!(self.owner, ShaderRangeOwner::Create(_)))
    }
}

/// How a row with no function yet gains one, starting from its default
/// value: the way its range checkbox creates one, or its "f()+" button.
/// Paste Function creates it so, from the copied function instead. `None`
/// for a row that has a function, or takes none.
fn shader_function_create_action(
    row: &ShaderGridRow,
    range_control: Option<&ShaderRangeControl>,
    create_function: Option<&ShaderContextAction>,
) -> Option<ShaderContextAction> {
    if row.function.is_some() || row.constant_function_view.is_some() {
        return None;
    }
    match range_control.map(|control| (&control.owner, &control.function)) {
        Some((ShaderRangeOwner::Create(target), function)) => {
            Some(shader_function_action(target, encode_hex(&function.to_bytes())))
        }
        Some((ShaderRangeOwner::Halo2(H2RangeControl::Create { op, data }), _)) => {
            let mut op = op.clone();
            if let H2ShaderParamOp::EnsureAnimationProperty { initial_function_data, .. } = &mut op {
                initial_function_data.clone_from(data);
            }
            Some(ShaderContextAction::H2ParameterOp(op))
        }
        _ => create_function.cloned(),
    }
}

pub(super) fn shader_range_control(row: &ShaderGridRow) -> Option<ShaderRangeControl> {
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
        let values: Vec<f32> = row_edit
            .current
            .split(',')
            .map(str::trim)
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        let [r, g, b, a] = values.as_slice() else {
            return None;
        };
        constant_color_function_hex(*r, *g, *b, *a)
    } else {
        constant_function_hex(row_edit.current.parse::<f32>().ok()?)
    };
    let function = TagFunction::parse(&decode_hex(&hex).ok()?).ok()?;
    Some(ShaderRangeControl {
        owner: ShaderRangeOwner::Create(target),
        function,
    })
}

fn push_shader_range_edit(
    edit: &mut FieldEditContext<'_>,
    control: &ShaderRangeControl,
    editor: &TagFunctionEditor,
) {
    edit.push_ops(shader_range_ops(control, editor));
}

fn shader_range_ops(control: &ShaderRangeControl, editor: &TagFunctionEditor) -> DeferredOps {
    let data = editor.to_bytes();
    match &control.owner {
        ShaderRangeOwner::Halo2(owner) => h2_range_data_ops(owner, data),
        ShaderRangeOwner::Field(path) => field_edit_ops(path, &encode_hex(&data)),
        ShaderRangeOwner::Create(target) => {
            shader_context_action_ops(&shader_function_action(target, encode_hex(&data)))
        }
    }
}

fn shader_range_values_ops(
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

fn draw_shader_range_checkbox(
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

fn draw_shader_range_name(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    edit: &mut FieldEditContext<'_>,
) {
    draw_shader_function_name(ui, rect, row, edit, true);
}

fn draw_shader_function_name(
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

fn draw_shader_range_values(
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
    let commit_control = control.clone();
    let range_commit = DraftCommit::new(edit.tag_key, keys.to_vec(), move |texts| {
        shader_range_values_ops(&commit_control, texts[0], texts[1])
    });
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
        let key = format!("{}|range:{}:{index}", edit.tag_key, row.label);
        let id = edit.widget_id(("shader_range_value", &key));
        let current = format_shader_float(*value);
        let draft = edit.buffers.draft_mut(&key, &current);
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
                            *status = error;
                        }
                    }
                }
            }
            draft.keep_commit(|| range_commit.clone());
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

fn draw_h2_value_prefixed_text_edit(
    ui: &mut Ui,
    id: egui::Id,
    buffer: &mut String,
    width: f32,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(RichText::new("value:").color(material_text()).monospace());
        let hint = shader_value_hint_text(ui);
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

/// Decode a referenced bitmap into a small thumbnail texture, cached in egui
/// memory keyed by ref path (Phase 4.2). `Some(None)` is cached for refs that
/// fail to load/decode so the decode isn't retried every frame.
/// A shader row's bitmap thumbnail: being decoded on a worker, or the texture
/// it became (`None` if it would not decode). Shared, so the worker's result
/// lands in the slot the frame holds.
#[derive(Clone)]
enum ShaderThumb {
    Decoding(std::sync::Arc<std::sync::Mutex<Option<Option<egui::ColorImage>>>>),
    Ready(Option<egui::TextureHandle>),
}

/// The thumbnail for `open_ref`, or `None` while it decodes. The decode (a tag
/// read, a bitmap decode and a downscale per bitmap row) runs on a worker: in
/// the draw it stalled the first frame of every shader shown, several rows
/// each in Simplified, where at-default rows show their defaults.
fn shader_bitmap_thumbnail(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    group_tag: u32,
    open_ref: &str,
) -> Option<egui::TextureHandle> {
    // Keyed by the source too: the decode resolves `open_ref` against this
    // kit's tags root, and a relative tag path means different bitmaps in
    // different games. Without the root, whichever workspace decoded first won
    // and the other showed its thumbnail.
    let cache_id = egui::Id::unique(("shader_bitmap_thumb", edit.tags_root, group_tag, open_ref));
    match ui.data(|d| d.get_temp::<ShaderThumb>(cache_id)) {
        Some(ShaderThumb::Ready(texture)) => return texture,
        Some(ShaderThumb::Decoding(slot)) => {
            let done = slot.lock().ok().and_then(|mut slot| slot.take());
            let image = done?;
            let texture = image.map(|image| {
                ui.ctx().load_texture(format!("shader_thumb:{group_tag}:{open_ref}"), image, egui::TextureOptions::LINEAR)
            });
            ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Ready(texture.clone())));
            return texture;
        }
        None => {}
    }
    let Some(job) = shader_bitmap_job(edit, group_tag, open_ref) else {
        ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Ready(None)));
        return None;
    };
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let (written, ctx) = (slot.clone(), ui.ctx().clone());
    crate::app::shell::worker::spawn_background("Decoding a shader bitmap thumbnail", move || {
        let image = job.decode();
        if let Ok(mut written) = written.lock() {
            *written = Some(image);
        }
        ctx.request_repaint();
    });
    ui.data_mut(|d| d.insert_temp(cache_id, ShaderThumb::Decoding(slot)));
    None
}

/// What a worker needs to decode a shader row's bitmap thumbnail.
struct ShaderBitmapJob {
    path: std::path::PathBuf,
    game: Option<crate::core::game::GameId>,
    definitions_root: Option<std::path::PathBuf>,
    group_tag: u32,
}

fn shader_bitmap_job(edit: &FieldEditContext<'_>, group_tag: u32, open_ref: &str) -> Option<ShaderBitmapJob> {
    let root = edit.tags_root?;
    let ext = blam_tags::paths::group_tag_to_extension(group_tag)?;
    Some(ShaderBitmapJob {
        path: blam_tags::paths::resolve_tag_path(root, open_ref, ext),
        game: edit.game,
        definitions_root: edit.definitions_root.map(std::path::Path::to_path_buf),
        group_tag,
    })
}

impl ShaderBitmapJob {
    fn decode(&self) -> Option<egui::ColorImage> {
        // Use the source-aware loader so classic (Halo CE / Halo 2) bitmaps decode
        // too — they need a JSON layout, not the plain `TagFile::read`.
        let tag = crate::core::source::read_tag_at_path(
            &self.path,
            self.game,
            self.definitions_root.as_deref(),
            self.group_tag,
        )
        .ok()?;
        let data = build_bitmap_preview(&tag, 0, 0).ok()?;
        // Cap at 256px: drawn small inline (GPU downscales) and at native size in the
        // hover preview popup, matching Foundation's 256px help-popup image.
        let (rgba, w, h) = downscale_rgba(&data.rgba, data.width, data.height, 256);
        if w == 0 || h == 0 {
            return None;
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
    }
}

/// Nearest-neighbour downscale of an RGBA8 image to fit within `max` px.
pub(in crate::app) fn downscale_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    max: u32,
) -> (Vec<u8>, usize, usize) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return (Vec::new(), 0, 0);
    }
    let scale = (max as f32 / w.max(h) as f32).min(1.0);
    let nw = ((w as f32 * scale).round() as usize).max(1);
    let nh = ((h as f32 * scale).round() as usize).max(1);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let sy = (y * h / nh).min(h - 1);
        for x in 0..nw {
            let sx = (x * w / nw).min(w - 1);
            let si = (sy * w + sx) * 4;
            let di = (y * nw + x) * 4;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (out, nw, nh)
}

/// How opaque a Simplified grid draws a control showing a default.
pub(super) const SHADER_DEFAULT_OPACITY: f32 = 0.5;

/// Room beside a Simplified value for the template's T.
pub(super) const SHADER_VALUE_MARK_WIDTH: f32 = 20.0;

/// Whether `kind` edits a value the shader doesn't have yet, creating it:
/// the rows Classic shows Override Default on, and Simplified dims.
fn creates_its_value(kind: &ShaderRowEditKind) -> bool {
    matches!(
        kind,
        ShaderRowEditKind::BitmapRef { create: Some(_), .. }
            | ShaderRowEditKind::Bool { create: Some(_) }
            | ShaderRowEditKind::CreateScalarParam { .. }
            | ShaderRowEditKind::CreateFunctionColor { .. }
            | ShaderRowEditKind::CreateFunctionScalar { .. }
            | ShaderRowEditKind::H2CreateFunctionScalar { .. }
            | ShaderRowEditKind::H2CreateFunctionColor { .. }
            | ShaderRowEditKind::H2CreateTemplateValue { .. }
            | ShaderRowEditKind::H2CreateTemplateColor { .. }
            | ShaderRowEditKind::CreateFromAction(_)
    )
}

/// What hovering a value of a row's own says: its default, and whether the
/// template sets it.
fn shader_default_hover(row: &ShaderGridRow) -> Option<String> {
    let default = row.default_cell.as_ref()?;
    let text = default.text.strip_prefix("value: ").unwrap_or(&default.text);
    if text.is_empty() || default.text == "Unused" {
        return None;
    }
    Some(if row.template.as_ref().is_some_and(|mark| mark.supplies) {
        format!("Default (from template): {text}")
    } else {
        format!("Default: {text}")
    })
}

/// Whether a row's control is a text box, which shows a default as hint
/// text, rather than a control drawn dimmed.
fn shader_edit_is_text(kind: &ShaderRowEditKind) -> bool {
    matches!(
        kind,
        ShaderRowEditKind::Scalar
            | ShaderRowEditKind::Int
            | ShaderRowEditKind::StringId
            | ShaderRowEditKind::FunctionScalar { .. }
            | ShaderRowEditKind::CreateFunctionScalar { .. }
            | ShaderRowEditKind::H2FunctionScalar { .. }
            | ShaderRowEditKind::H2CreateFunctionScalar { .. }
            | ShaderRowEditKind::CreateScalarParam { .. }
            | ShaderRowEditKind::H2CreateTemplateValue { .. }
            | ShaderRowEditKind::BitmapRef { .. }
            | ShaderRowEditKind::ShaderTemplateRef
            | ShaderRowEditKind::StructuralRef { .. }
    )
}

/// A Simplified grid's value cell: the row's own control, ready to change.
/// At its default a text box is empty with the default as hint text, and any
/// other control shows the default dimmed; changing it gives the row a value
/// of its own. Returns whether an emptied box asked for the row's reset.
#[allow(clippy::too_many_arguments)]
fn draw_simplified_value(
    ui: &mut Ui,
    rect: egui::Rect,
    row: &ShaderGridRow,
    row_edit: &ShaderRowEdit,
    at_default: bool,
    resets: bool,
    editable: bool,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    color_preview: bool,
) -> bool {
    let text = shader_edit_is_text(&row_edit.kind);
    let mut cell_ui = ui.new_child(egui::UiBuilder::new()
        .id_salt(("shader_value_cell", &row.label)).max_rect(ui.max_rect()));
    if at_default && !(text && editable) {
        cell_ui.multiply_opacity(SHADER_DEFAULT_OPACITY);
    }
    if !editable {
        draw_shader_grid_cell_with_icon(
            &mut cell_ui,
            rect,
            Some(&row.value_cell),
            &format!("value:{}", row.label),
            color_popup,
            shader_reference_group(row),
            edit.game,
        );
        return false;
    }
    // A value only the template sets, and nothing to edit it with: a click
    // gives the shader its own, starting from the template's.
    if at_default && matches!(row_edit.kind, ShaderRowEditKind::CreateFromAction(_)) {
        draw_shader_grid_cell(
            &mut cell_ui,
            rect,
            Some(&shader_value_cell(row_edit.current.clone())),
            &format!("value:{}", row.label),
            color_popup,
        );
        if ui
            .interact(rect, edit.widget_id(("shader_simplified_create", &row.label)), Sense::click())
            .on_hover_text("Click to give this shader its own value, starting from the template's")
            .clicked()
        {
            push_shader_override_create(edit, row_edit);
        }
        return false;
    }
    let hinted = at_default && text;
    let mut shown = if hinted {
        ShaderRowEdit { current: String::new(), ..row_edit.clone() }
    } else {
        row_edit.clone()
    };
    // A row with nothing to edit yet has no field path (it creates one), and
    // its box is keyed by the path: Classic only drew it after Override
    // Default. Here each needs one of its own, which its commit doesn't read.
    if shown.path.is_empty() {
        shown.path = format!("new:{}", row.label);
    }
    ui.data_mut(|data| {
        data.insert_temp(
            shader_value_hint_id(),
            ShaderValueHint { text: hinted.then(|| row_edit.current.clone()), resets, cleared: false },
        )
    });
    draw_shader_editable_value_with_color_preview(
        &mut cell_ui, rect, &row.label, &shown, edit, color_popup, color_preview,
    );
    let hint = ui.data_mut(|data| data.remove_temp::<ShaderValueHint>(shader_value_hint_id()));
    hint.is_some_and(|hint| hint.cleared)
}

/// A Simplified grid's value cell, while it draws: what its boxes show when
/// empty, and whether emptying one asked for the row's reset.
#[derive(Clone, Default)]
struct ShaderValueHint {
    /// The default, shown as hint text in a box at its default; `None` when
    /// the row holds a value of its own.
    text: Option<String>,
    /// The row has a default to go back to (a reset or a function reset).
    resets: bool,
    /// A box holding the row's own value was emptied and left: the row goes
    /// back to its default.
    cleared: bool,
}

fn shader_value_hint_id() -> egui::Id {
    egui::Id::unique("shader_value_hint")
}

fn shader_value_hint(ui: &Ui) -> Option<ShaderValueHint> {
    ui.data(|data| data.get_temp::<ShaderValueHint>(shader_value_hint_id()))
}

/// The hint text of a value box: the row's default in a Simplified grid's
/// box at its default, otherwise none.
fn shader_value_hint_text(ui: &Ui) -> RichText {
    let text = shader_value_hint(ui).and_then(|hint| hint.text).unwrap_or_default();
    placeholder_text(text)
}

/// [`EditDraft::should_commit`] for a shader value box. In a Simplified
/// grid an emptied box at its default commits nothing (it shows its default
/// again), and one holding the row's own value resets the row to its default --
/// when there is a default to go back to. A row the shader always has (its
/// definition, its template, Halo 2's standard parameters) has none, so its
/// emptied box commits as Classic's does: an empty reference is none.
fn shader_should_commit(ui: &Ui, draft: &mut EditDraft, response: &egui::Response) -> bool {
    let hint = shader_value_hint(ui);
    let emptied = hint
        .as_ref()
        .is_some_and(|hint| hint.text.is_some() || hint.resets)
        && draft.text.trim().is_empty();
    if !draft.should_commit(ui, response) {
        return false;
    }
    if !emptied {
        return true;
    }
    draft.restore_baseline();
    if let Some(hint) = hint
        && hint.text.is_none()
    {
        ui.data_mut(|data| data.insert_temp(shader_value_hint_id(), ShaderValueHint { cleared: true, ..hint }));
    }
    false
}

/// Render an editable widget inside a shader grid value cell and push a
/// `PendingFieldEdit` on commit. The leaf field type drives parsing in
/// `apply_field_edit`, so scalars/ints/refs all just emit the text.
pub(in crate::app) fn draw_shader_editable_value(
    ui: &mut Ui,
    rect: egui::Rect,
    label: &str,
    row_edit: &ShaderRowEdit,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
) {
    draw_shader_editable_value_with_color_preview(
        ui, rect, label, row_edit, edit, color_popup, false,
    );
}

fn draw_shader_editable_value_with_color_preview(
    ui: &mut Ui,
    rect: egui::Rect,
    label: &str,
    row_edit: &ShaderRowEdit,
    edit: &mut FieldEditContext<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    color_preview: bool,
) {
    let buffer_key = format!("{}|{}", edit.tag_key, row_edit.path);
    match &row_edit.kind {
        // Nothing to edit in place: Override Default creates the backing.
        ShaderRowEditKind::CreateFromAction(_) => {
            draw_shader_grid_cell(ui, rect, Some(&shader_value_cell(row_edit.current.clone())), &buffer_key, color_popup);
        }
        ShaderRowEditKind::Enum(options) => {
            let current = row_edit.current.trim().parse::<i64>().ok();
            let current_idx = current.and_then(|value| usize::try_from(value).ok()).unwrap_or(usize::MAX);
            let selected_text = options
                .get(current_idx)
                .cloned()
                .unwrap_or_else(|| row_edit.current.clone());
            let mut chosen = None;
            shader_cell_scope(ui, rect, |ui| {
                let (_, wheel_delta) = combo_box_with_scroll(
                    ui,
                    crate::app::ui_kit::ValueComboBox::from_id_salt((
                        edit.view_scope,
                        edit.tag_key,
                        &buffer_key,
                        "shader_enum",
                    ))
                    .selected_text(selected_text)
                    .width(rect.width()),
                    |ui| {
                        for (i, opt) in options.iter().enumerate() {
                            if ui.selectable_label(i == current_idx, opt).clicked() {
                                chosen = Some(i);
                            }
                        }
                    },
                );
                // From a value naming no option the wheel lands on the
                // nearest end of the list.
                if let Some(delta) = wheel_delta
                    && let Some(next) =
                        combo_scroll_next_i64(current.unwrap_or(-1), 0, options.len() as i64 - 1, delta)
                    && let Ok(next) = usize::try_from(next)
                {
                    chosen = Some(next);
                }
            });
            if let Some(i) = chosen {
                edit.pending.push(PendingFieldEdit {
                    path: row_edit.path.clone(),
                    input: i.to_string(),
                });
            }
        }

        ShaderRowEditKind::Flags(options) => {
            let current_mask = row_edit.current.trim().parse::<u64>().unwrap_or(0);
            paint_flag_panel(ui, rect);
            let mut next_mask = current_mask;
            for (bit, option) in options.iter().enumerate() {
                let bit_mask = 1u64.checked_shl(bit as u32).unwrap_or(0);
                let id = ui.make_persistent_id((edit.view_scope, edit.tag_key, &row_edit.path, "shader_flag", bit));
                if draw_flag_option(ui, rect, bit, id, option, None,
                    current_mask & bit_mask != 0, edit.editable).clicked()
                {
                    next_mask ^= bit_mask;
                    edit.pending.push(PendingFieldEdit { path: row_edit.path.clone(), input: next_mask.to_string() });
                }
            }
        }

        // Constant animated-parameter scalar input.
        // The f() button to open the graph editor is rendered in draw_shader_grid_row
        // via constant_function_view, not here.
        ShaderRowEditKind::FunctionScalar { .. } => {
            let current = row_edit.current.clone();
            let text_rect = rect;
            let id = edit.widget_id(("shader_fn_scalar", &buffer_key));
            let draft = edit.buffers.draft_mut(&buffer_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, text_rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = ui.add(
                    crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                        .id(id)
                        .hint_text(shader_value_hint_text(ui))
                        .desired_width(text_rect.width())
                        .text_color(material_text())
                        .font(egui::TextStyle::Body)
                        .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                        .vertical_align(egui::Align::Center),
                );
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(function_scalar_ops(&row_edit.path, &draft.text));
                }
                draft.keep_commit(|| {
                    let path = row_edit.path.clone();
                    shader_draft_commit(edit.tag_key, &buffer_key, move |text| {
                        function_scalar_ops(&path, text)
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        // Tag references: text box + Open + "..." browse, and a drop target.
        ShaderRowEditKind::BitmapRef { group_tag, create } => {
            let cell = ShaderReferenceCell {
                id: "shader_bitmap",
                group_tag: *group_tag,
                extension: "bitmap",
                browse_extensions: &["bitmap"],
                thumbnail: true,
                // The cell's canonical form carries the `.bitmap` suffix (see
                // the row builders); the payload's rel_path does not, and the
                // edit applier refuses an extension-less tag reference.
                drop_value: |payload| format!("{}.bitmap", payload.rel_path),
                normalize: normalize_bitmap_browse_path,
            };
            let commit_ops = |_: &FieldEditContext<'_>| -> ReferenceCommitOps {
                let (path, create) = (row_edit.path.clone(), create.clone());
                Box::new(move |text| {
                    Ok(shader_value_edit_ops(
                        &path,
                        create.as_ref(),
                        text.trim().to_owned(),
                    ))
                })
            };
            if let Some(input) = draw_shader_reference_cell(
                ui,
                edit,
                rect,
                &buffer_key,
                row_edit,
                &cell,
                &commit_ops,
            ) {
                push_shader_value_edit(edit, row_edit, create.as_ref(), input);
            }
        }

        ShaderRowEditKind::ShaderTemplateRef => {
            let cell = ShaderReferenceCell {
                id: "shader_template",
                group_tag: u32::from_be_bytes(*b"stem"),
                extension: "shader_template",
                browse_extensions: &["shader_template", "stem"],
                thumbnail: false,
                drop_value: |payload| payload.rel_path.clone(),
                normalize: normalize_shader_template_browse_path,
            };
            let commit_ops = |edit: &FieldEditContext<'_>| -> ReferenceCommitOps {
                let path = row_edit.path.clone();
                let tags_root = edit.tags_root.map(std::path::Path::to_path_buf);
                let definitions_root = edit.definitions_root.map(std::path::Path::to_path_buf);
                let game = edit.game;
                Box::new(move |text| {
                    Ok(h2_template_reference_ops(
                        &path,
                        text,
                        tags_root.as_deref(),
                        game,
                        definitions_root.as_deref(),
                    ))
                })
            };
            if let Some(input) = draw_shader_reference_cell(
                ui,
                edit,
                rect,
                &buffer_key,
                row_edit,
                &cell,
                &commit_ops,
            ) {
                push_h2_template_reference_edit(edit, row_edit, &input);
            }
        }

        // A shader's structural references: `definition` and `shader template`,
        // committed straight through the generic field-edit path. Nothing is
        // reconciled afterwards, which matches Foundation — it carries no
        // shader-aware code to reconcile with, and its expert mode is a
        // blanket field-panel switch.
        ShaderRowEditKind::StructuralRef {
            group_tag,
            extension,
        } => {
            let cell = ShaderReferenceCell {
                id: "structural_ref",
                group_tag: *group_tag,
                extension,
                browse_extensions: &[extension],
                thumbnail: false,
                // `input` is the `GROUP:path` form, which the edit applier
                // parses for any group; the bare rel_path would be refused as
                // an extension-less tag reference.
                drop_value: |payload| payload.input.clone(),
                normalize: normalize_bitmap_browse_path,
            };
            let commit_ops = |_: &FieldEditContext<'_>| -> ReferenceCommitOps {
                let path = row_edit.path.clone();
                Box::new(move |text| Ok(field_edit_ops(&path, text)))
            };
            if let Some(input) = draw_shader_reference_cell(
                ui,
                edit,
                rect,
                &buffer_key,
                row_edit,
                &cell,
                &commit_ops,
            ) {
                edit.push_ops(field_edit_ops(&row_edit.path, &input));
            }
        }

        ShaderRowEditKind::Bool { create } => {
            let current_raw = row_edit.current.trim().parse::<i32>().unwrap_or(0);
            let mut checked = current_raw != 0;
            let response = shader_cell_scope(ui, rect, |ui| {
                ui.add_enabled(edit.editable, ThemedCheckbox::new(&mut checked, ""))
            })
            .inner;
            if response.changed() {
                push_shader_value_edit(
                    edit,
                    row_edit,
                    create.as_ref(),
                    if checked { "1" } else { "0" }.to_owned(),
                );
            }
        }

        // Constant color animated parameter: clickable swatch and color popup.
        ShaderRowEditKind::FunctionColor { .. } => {
            let swatch_rect = rect;
            // Parse current "r,g,b,a" into a color.
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (1.0, 1.0, 1.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, swatch_rect, color32, color_preview, true);
            if ui
                .interact(
                    swatch_rect,
                    edit.widget_id(("shader_color_edit", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit color")
                .clicked()
            {
                // A colour function's alpha is read by neither engine: a
                // render method takes alpha from its rmop default or an
                // `Alpha` function, a material from the parameter's `color`
                // field. So the picker leaves alpha out.
                *color_popup = Some(
                    MaterialColorPopup::new(label, r, g, b, a)
                        .with_write(edit.tag_key, row_edit.path.clone())
                        .with_alpha_available(false),
                );
            }
        }

        ShaderRowEditKind::ColorField { argb } => {
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (1.0, 1.0, 1.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, rect, color32, color_preview, true);
            if ui
                .interact(
                    rect,
                    edit.widget_id(("shader_color_field", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit color")
                .clicked()
            {
                *color_popup = Some(MaterialColorPopup::new(label, r, g, b, a).with_color_field(
                    edit.tag_key,
                    row_edit.path.clone(),
                    *argb,
                ));
            }
        }

        ShaderRowEditKind::CreateFunctionColor { target } => {
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (1.0, 1.0, 1.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, rect, color32, color_preview, true);
            if ui
                .interact(
                    rect,
                    edit.widget_id(("shader_color_create", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit color")
                .clicked()
            {
                *color_popup = Some(shader_color_create_popup(
                    edit.tag_key,
                    label,
                    r,
                    g,
                    b,
                    a,
                    target,
                ));
            }
        }

        ShaderRowEditKind::CreateFunctionScalar { target } => {
            let current = row_edit.current.clone();
            let create_buf_key = format!("{}|create_fn_scalar:{label}", edit.tag_key);
            let id = edit.widget_id(("shader_create_fn_scalar", label));
            let draft = edit.buffers.draft_mut(&create_buf_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = ui.add(
                    crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                        .id(id)
                        .hint_text(shader_value_hint_text(ui))
                        .desired_width(rect.width())
                        .text_color(material_text())
                        .font(egui::TextStyle::Body)
                        .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                        .vertical_align(egui::Align::Center),
                );
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(create_function_scalar_ops(target, &draft.text));
                }
                draft.keep_commit(|| {
                    let target = target.clone();
                    shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                        create_function_scalar_ops(&target, text)
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        ShaderRowEditKind::H2FunctionColor {
            block_path,
            legacy_data,
        } => {
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (1.0, 1.0, 1.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, rect, color32, color_preview, true);
            if ui
                .interact(
                    rect,
                    edit.widget_id(("h2_shader_color_fn", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit H2 color function")
                .clicked()
            {
                *color_popup = Some(
                    MaterialColorPopup::new(label, r, g, b, a).with_h2_shader_param_op(
                        edit.tag_key,
                        H2ShaderParamOp::EditFunctionData {
                            block_path: block_path.clone(),
                            data: h2_constant_color_function_data(
                                r,
                                g,
                                b,
                                a,
                                legacy_data.as_deref(),
                            ),
                        },
                    ),
                );
            }
        }

        ShaderRowEditKind::H2CreateFunctionColor { create_op } => {
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (1.0, 1.0, 1.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, rect, color32, color_preview, true);
            if ui
                .interact(
                    rect,
                    edit.widget_id(("h2_shader_color_create_fn", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit H2 color function")
                .clicked()
            {
                *color_popup = Some(
                    MaterialColorPopup::new(label, r, g, b, a)
                        .with_h2_shader_param_op(edit.tag_key, create_op.clone()),
                );
            }
        }

        ShaderRowEditKind::H2FunctionScalar {
            block_path,
            legacy_data,
        } => {
            let current = row_edit.current.clone();
            let id = edit.widget_id(("h2_shader_fn_scalar", &buffer_key));
            let draft = edit.buffers.draft_mut(&buffer_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(h2_function_scalar_ops(
                        block_path,
                        legacy_data.as_deref(),
                        &draft.text,
                    ));
                }
                draft.keep_commit(|| {
                    let (block_path, legacy_data) = (block_path.clone(), legacy_data.clone());
                    shader_draft_commit(edit.tag_key, &buffer_key, move |text| {
                        h2_function_scalar_ops(&block_path, legacy_data.as_deref(), text)
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        ShaderRowEditKind::H2CreateFunctionScalar { create_op } => {
            let current = row_edit.current.clone();
            let create_buf_key = format!("{}|{}", edit.tag_key, row_edit.path);
            let id = edit.widget_id(("h2_shader_create_fn_scalar", label));
            let draft = edit.buffers.draft_mut(&create_buf_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(h2_create_function_scalar_ops(create_op, &draft.text));
                }
                draft.keep_commit(|| {
                    let create_op = create_op.clone();
                    shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                        h2_create_function_scalar_ops(&create_op, text)
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        // No instance yet: text box for default value; on commit create the parameter entry.
        ShaderRowEditKind::CreateScalarParam {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
            seed,
        } => {
            let field = *field;
            let current = row_edit.current.clone();
            let create_buf_key = format!("{}|create:{label}", edit.tag_key);
            let id = edit.widget_id(("shader_create_scalar", label));
            let draft = edit.buffers.draft_mut(&create_buf_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = ui.add(
                    crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                        .id(id)
                        .hint_text(shader_value_hint_text(ui))
                        .desired_width(rect.width())
                        .text_color(material_text())
                        .font(egui::TextStyle::Body)
                        .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                        .vertical_align(egui::Align::Center),
                );
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(create_scalar_param_ops(
                        CreateScalarParamTarget {
                            parameters_block_path,
                            parameter_name,
                            parameter_type_index: *parameter_type_index,
                            field,
                            seed,
                        },
                        &draft.text,
                    ));
                }
                draft.keep_commit(|| {
                    let (block, name, type_index, seed) = (
                        parameters_block_path.clone(),
                        parameter_name.clone(),
                        *parameter_type_index,
                        seed.clone(),
                    );
                    shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                        create_scalar_param_ops(
                            CreateScalarParamTarget {
                                parameters_block_path: &block,
                                parameter_name: &name,
                                parameter_type_index: type_index,
                                field,
                                seed: &seed,
                            },
                            text,
                        )
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        ShaderRowEditKind::H2CreateTemplateValue {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => {
            let current = row_edit.current.clone();
            let create_buf_key = format!("{}|h2_create:{label}", edit.tag_key);
            let id = edit.widget_id(("h2_shader_create_value", label));
            let draft = edit.buffers.draft_mut(&create_buf_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = draw_h2_value_prefixed_text_edit(ui, id, &mut draft.text, rect.width());
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(h2_create_template_value_ops(
                        parameters_block_path,
                        parameter_name,
                        *parameter_type_index,
                        field,
                        &draft.text,
                    ));
                }
                draft.keep_commit(|| {
                    let (block, name, type_index, field) = (
                        parameters_block_path.clone(),
                        parameter_name.clone(),
                        *parameter_type_index,
                        field.clone(),
                    );
                    shader_draft_commit(edit.tag_key, &create_buf_key, move |text| {
                        h2_create_template_value_ops(&block, &name, type_index, &field, text)
                    })
                });
            });
            if let Some(commit) = commit {
                push_shader_commit(edit, commit);
            }
        }

        ShaderRowEditKind::H2CreateTemplateColor {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            field,
        } => {
            let parts: Vec<f32> = row_edit
                .current
                .split(',')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            let (r, g, b, a) = if parts.len() == 4 {
                (parts[0], parts[1], parts[2], parts[3])
            } else {
                (0.0, 0.0, 0.0, 1.0)
            };
            let color32 = Color32::from_rgba_unmultiplied(
                float_channel_to_u8(r),
                float_channel_to_u8(g),
                float_channel_to_u8(b),
                float_channel_to_u8(a),
            );
            draw_shader_color_value(ui, rect, color32, color_preview, false);
            if ui
                .interact(
                    rect,
                    edit.widget_id(("h2_shader_color_create", label)),
                    Sense::click(),
                )
                .on_hover_text("Click to edit color")
                .clicked()
            {
                *color_popup = Some(
                    MaterialColorPopup::new(label, r, g, b, a).with_h2_shader_param_op(
                        edit.tag_key,
                        H2ShaderParamOp::EditTemplateBackedValue {
                            parameters_block_path: parameters_block_path.clone(),
                            parameter_name: parameter_name.clone(),
                            parameter_type_index: *parameter_type_index,
                            field: field.clone(),
                            input: format!("{r}, {g}, {b}"),
                        },
                    ),
                );
            }
        }

        // Scalar / Int / StringId → plain single-line text box.
        ShaderRowEditKind::Scalar | ShaderRowEditKind::Int | ShaderRowEditKind::StringId => {
            let current = row_edit.current.clone();
            let id = edit.widget_id(("shader_text", &buffer_key));
            let draft = edit.buffers.draft_mut(&buffer_key, &current);
            let mut commit = None;
            shader_cell_scope(ui, rect, |ui| {
                ui.visuals_mut().extreme_bg_color = foundation_input();
                let resp = ui.add(
                    crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                        .id(id)
                        .hint_text(shader_value_hint_text(ui))
                        .desired_width(rect.width())
                        .text_color(material_text())
                        .font(egui::TextStyle::Body)
                        .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                        .vertical_align(egui::Align::Center),
                );
                select_all_on_double_click(ui, &resp, &draft.text);
                draft.note_response(&resp);
                if shader_should_commit(ui, draft, &resp) {
                    commit = Some(field_edit_ops(&row_edit.path, &draft.text));
                }
                draft
                    .keep_commit(|| single_field_commit(edit.tag_key, &buffer_key, &row_edit.path));
            });
            if let Some(ops) = commit {
                edit.push_ops(ops);
            }
        }
    }
}

/// How one kind of tag-reference cell differs from the others.
struct ShaderReferenceCell<'a> {
    /// Prefix for the cell's widget ids.
    id: &'static str,
    /// What Open opens, and what a drop must be.
    group_tag: u32,
    /// The referenced tag's extension, as the cell may spell it.
    extension: &'a str,
    browse_extensions: &'a [&'a str],
    /// Show the referenced bitmap beside the path.
    thumbnail: bool,
    /// The cell text a dropped tag becomes.
    drop_value: fn(&DraggedTagRef) -> String,
    /// A browsed file's path, as the cell text.
    normalize: fn(&std::path::Path, Option<&std::path::Path>) -> Result<String, String>,
}

/// How a reference cell's text becomes edits, for committing it without the
/// cell; the same edits the cell's caller makes from the text it returns.
type ReferenceCommitOps = Box<dyn Fn(&str) -> Result<DeferredOps, String>>;

/// A tag-reference cell in the shader grid: an optional thumbnail, the path
/// in a text box, Open, "..." browse, and a drop target for a tag dragged
/// from the browser. Returns the text to commit; the caller decides how it
/// is applied.
///
/// Bitmap, shader-template and structural references were three copies of
/// this that had drifted: only the bitmap cell marked a missing target, hinted
/// an empty one, and ignored drops on a read-only tag, and only it and browse
/// updated the text box after a drop.
fn draw_shader_reference_cell(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    rect: egui::Rect,
    buffer_key: &str,
    row_edit: &ShaderRowEdit,
    cell: &ShaderReferenceCell<'_>,
    commit_ops: &dyn Fn(&FieldEditContext<'_>) -> ReferenceCommitOps,
) -> Option<String> {
    let current = row_edit.current.clone();
    let extension = cell.extension;
    // Browse fits its label and shared icon/text padding; every gap is 4px.
    let browse_width = ui
        .painter()
        .layout_no_wrap(
            "Browse".to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            text_dark(),
        )
        .size()
        .x
        .ceil()
        + BUTTON_ICON_SIZE
        + BUTTON_ICON_TEXT_GAP
        + BUTTON_TEXT_PADDING_X * 2.0;
    let open_rect = egui::Rect::from_min_size(
        rect.right_top() - Vec2::new(BUTTON_HEIGHT, 0.0),
        ICON_BUTTON_SIZE,
    );
    let browse_rect = egui::Rect::from_min_size(
        open_rect.left_top() - Vec2::new(browse_width + 4.0, 0.0),
        Vec2::new(browse_width, BUTTON_HEIGHT),
    );
    // The grid shows the path with its extension; strip it so it resolves
    // like a normal tag reference.
    // In the Simplified grid a reference at its default has an empty box,
    // the default's name as its hint; its thumbnail and Open show the default.
    let default_ref = (current.is_empty())
        .then(|| shader_value_hint(ui).and_then(|hint| hint.text))
        .flatten();
    let cleaned = sanitize_ref_path(default_ref.as_deref().unwrap_or(&current));
    let open_ref = cleaned
        .strip_suffix(&format!(".{extension}"))
        .unwrap_or(&cleaned)
        .to_owned();
    let open_enabled = !open_ref.is_empty() && open_ref != "NONE";
    let thumb = (cell.thumbnail && open_enabled)
        .then(|| shader_bitmap_thumbnail(ui, edit, cell.group_tag, &open_ref))
        .flatten();
    let text_rect = egui::Rect::from_min_size(
        rect.left_top(),
        Vec2::new(
            (browse_rect.left() - rect.left() - 4.0).max(40.0),
            rect.height(),
        ),
    );
    let icon_inset = if thumb.is_some() { 28 } else { 23 };

    if shader_action_button(
        ui,
        open_rect,
        (cell.id, "open", buffer_key),
        ButtonIcon::Open,
        "",
        open_enabled,
    )
    .on_hover_text(format!(
        "Open the referenced {extension} tag (Alt: floating window)"
    ))
    .clicked()
    {
        *edit.open_request = Some(OpenTagRequest {
            group_tag: cell.group_tag,
            rel_path: open_ref.clone(),
            float: ui.input(|i| i.modifiers.alt),
        });
    }

    let id = edit.widget_id((cell.id, "text", buffer_key));
    let mut draft = edit.buffers.take(buffer_key, &current);
    // Missing references use the same error style as the standard fields.
    let missing = open_enabled
        && reference_target_missing_cached(
            ui,
            edit.names,
            edit.tags_root,
            cell.group_tag,
            &open_ref,
        );
    let text_color = if missing {
        invalid_value_text()
    } else {
        material_text()
    };
    // The kit's folders and tags of the cell's group, offered under the box
    // once its text has been changed.
    let groups = [cell.group_tag];
    let completion = TagPathCompletion::for_kit(
        edit.tag_reference_catalog.map(|catalog| catalog.entries),
        edit.tags_root,
        edit.names,
        Wanted::Tags(Some(&groups)),
        edit.game,
    );
    let offer = Offer::new(draft.changed, &draft.text);
    let mut picked = None;
    let mut commit = None;
    shader_cell_scope(ui, text_rect, |ui| {
        ui.visuals_mut().extreme_bg_color = foundation_input();
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _width: f32| {
            let display = if ui.memory(|m| m.has_focus(id)) {
                text.as_str()
            } else {
                shader_reference_name(text.as_str())
            };
            ui.painter().layout_no_wrap(
                display.to_owned(),
                egui::TextStyle::Body.resolve(ui.style()),
                text_color,
            )
        };
        let text_edit = crate::app::ui_kit::singleline_text_edit(&mut draft.text)
                .id(id)
                .margin(egui::Margin {
                    left: icon_inset,
                    right: 4,
                    top: 2,
                    bottom: 2,
                })
                .desired_width(text_rect.width())
                .background_color(if missing { invalid_value_fill() } else { foundation_input() })
                .layouter(&mut layouter)
                .hint_text(match default_ref.as_deref() {
                    Some(default) => placeholder_text(shader_reference_name(default)),
                    None => placeholder_text("(no reference)"),
                })
                .text_color(text_color)
                .font(egui::TextStyle::Body)
                .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                .vertical_align(egui::Align::Center);
        let resp = match &completion {
            Some(completion) => {
                text_edit
                    .show_through(ui, &mut |ui, text_edit| {
                        let (output, row) = completion.show(ui, id, text_edit, &offer);
                        picked = row;
                        output
                    })
                    .response
                    .response
            }
            None => ui.add(text_edit),
        };
        let shown = shader_reference_name(&draft.text);
        if shown != draft.text
            || ui
                .painter()
                .layout_no_wrap(
                    shown.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    text_color,
                )
                .size()
                .x
                > text_rect.width() - icon_inset as f32 - 4.0
        {
            resp.clone().on_hover_text(draft.text.clone());
        }
        if missing {
            ui.painter().rect_stroke(
                resp.rect, ui.visuals().widgets.inactive.corner_radius,
                invalid_value_stroke(), egui::StrokeKind::Inside,
            );
            resp.clone()
                .on_hover_text(format!("Referenced {extension} not found on disk"));
        }
        // The box holds the picked row's text already. A tag becomes the
        // cell's own form of it, as a dropped one does.
        match picked.take() {
            Some(Picked::Folder) => draft.changed = true,
            Some(Picked::Tag { group_tag, path }) => {
                let value = (cell.drop_value)(&DraggedTagRef {
                    group_tag,
                    input: format_tag_reference_input(group_tag, &path),
                    rel_path: path,
                    file_path: None,
                    kit: None,
                });
                draft.set_clean(value.clone());
                commit = Some(value);
            }
            None => {}
        }
        draft.note_response(&resp);
        if shader_should_commit(ui, &mut draft, &resp) {
            commit = Some(draft.text.trim().to_owned());
        }
    });
    draft.keep_commit(|| {
        let ops = commit_ops(edit);
        DraftCommit::new(edit.tag_key, vec![buffer_key.to_owned()], move |texts| {
            ops(texts[0])
        })
    });

    if let Some(texture) = &thumb {
        let thumb_rect = egui::Rect::from_min_size(
            text_rect.left_top() + Vec2::new(1.0, 1.0),
            Vec2::splat(text_rect.height() - 2.0),
        );
        ui.painter().image(
            texture.id(),
            thumb_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        // Hover → enlarged preview popup (up to native, ≤256px) + path,
        // mirroring Foundation's help-popup image.
        ui.interact(
            thumb_rect,
            ui.make_persistent_id(("shader_thumb_hover", &open_ref)),
            Sense::hover(),
        )
        .on_hover_ui(|ui| {
            bitmap_hover_preview_ui(ui, texture, &open_ref, material_muted_text());
        });
    }
    if thumb.is_none() {
        paint_tag_icon_at(
            ui,
            Some(cell.group_tag),
            edit.game,
            shader_tag_icon_rect(text_rect),
        );
    }

    // Drop a tag of the right group from the browser onto the cell, received
    // by a hover interaction laid over the text box — the structure the
    // browser's drag test drives end to end.
    if edit.editable {
        let drop = ui.interact(
            text_rect,
            ui.make_persistent_id((cell.id, "drop", buffer_key)),
            Sense::hover(),
        );
        let own_kit = edit.kit;
        let accepts = |payload: &DraggedTagRef| {
            payload.group_tag == cell.group_tag && payload.fits_kit(own_kit)
        };
        if let Some(drag) = crate::app::browser::drag_move::hovered_tag(&drop) {
            let color = match drag {
                crate::app::browser::drag_move::TagDrag::Tag(payload) if accepts(&payload) => accept_text(),
                _ => reference_missing_text(),
            };
            ui.painter().rect_stroke(
                text_rect,
                2.0,
                Stroke::new(1.5_f32, color),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(payload) = crate::app::browser::drag_move::released_tag(&drop)
            && accepts(&payload)
        {
            let value = (cell.drop_value)(&payload);
            draft.set_clean(value.clone());
            commit = Some(value);
        }
    }

    if shader_action_button(
        ui,
        browse_rect,
        (cell.id, "browse", buffer_key),
        ButtonIcon::Browse,
        "Browse",
        edit.editable,
    )
    .on_hover_text(format!("Browse for a .{extension} tag file"))
    .clicked()
    {
        let mut dialog = rfd::FileDialog::new()
            .add_filter(format!("{extension} tag"), cell.browse_extensions)
            .set_title(format!("Select {extension} Tag"));
        if let Some(tags_root) = edit.tags_root {
            dialog = dialog.set_directory(tag_reference_start_dir(tags_root, &open_ref));
        }
        if let Some(path) = dialog.pick_file() {
            match (cell.normalize)(&path, edit.tags_root) {
                Ok(rel) => {
                    draft.set_clean(rel.clone());
                    commit = Some(rel);
                }
                Err(error) => {
                    if let Some(status) = edit.status.as_deref_mut() {
                        *status = error;
                    }
                }
            }
        }
    }
    edit.buffers.put(buffer_key.to_owned(), draft);
    commit
}

/// The edit a function-scalar box commits: a constant function of the
/// typed value.
fn function_scalar_ops(path: &str, text: &str) -> Result<DeferredOps, String> {
    Ok(field_edit_ops(
        path,
        &constant_function_hex(parse_shader_number(text)?),
    ))
}

/// The edit a not-yet-created function-scalar box commits.
fn create_function_scalar_ops(
    target: &ShaderFunctionCreateTarget,
    text: &str,
) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    Ok(shader_context_action_ops(&shader_function_action(
        target,
        constant_function_hex(value),
    )))
}

/// The edit a Halo 2 function-scalar box commits.
fn h2_function_scalar_ops(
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
fn h2_create_function_scalar_ops(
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
pub(super) struct CreateScalarParamTarget<'a> {
    pub(super) parameters_block_path: &'a str,
    pub(super) parameter_name: &'a str,
    pub(super) parameter_type_index: i32,
    pub(super) field: &'a str,
    pub(super) seed: &'a [ShaderParamInitialField],
}

pub(super) fn create_scalar_param_ops(target: CreateScalarParamTarget<'_>, text: &str) -> Result<DeferredOps, String> {
    let value = parse_shader_number(text)?;
    let mut initial_fields = vec![
        shader_parameter_type_initial_field(target.parameter_type_index),
        ShaderParamInitialField {
            field: target.field.to_owned(),
            input: value.to_string(),
        },
    ];
    initial_fields.extend(target.seed.iter().cloned());
    Ok(DeferredOps {
        shader_param_ops: vec![ShaderParamOp {
            parameters_block_path: target.parameters_block_path.to_owned(),
            parameter_name: target.parameter_name.to_owned(),
            initial_fields,
            animated_parameters: Vec::new(),
        }],
        ..DeferredOps::default()
    })
}

/// The edit a not-yet-created Halo 2 template value box commits.
fn h2_create_template_value_ops(
    parameters_block_path: &str,
    parameter_name: &str,
    parameter_type_index: i32,
    field: &str,
    text: &str,
) -> Result<DeferredOps, String> {
    Ok(DeferredOps {
        h2_shader_param_ops: vec![H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path: parameters_block_path.to_owned(),
            parameter_name: parameter_name.to_owned(),
            parameter_type_index,
            field: field.to_owned(),
            input: h2_template_value_input(field, text.trim()),
        }],
        ..DeferredOps::default()
    })
}

pub(super) fn shader_color_swatch_rect(rect: egui::Rect) -> egui::Rect {
    let size = (rect.height() - 2.0).clamp(1.0, 22.0);
    egui::Rect::from_min_size(
        egui::pos2(rect.left() + 1.0, rect.center().y - size / 2.0),
        Vec2::splat(size),
    )
}

fn draw_shader_color_value(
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
    edit.push_ops(shader_value_edit_ops(&row_edit.path, create, input));
}

/// The edit setting a shader value: the field at `path`, or a new parameter
/// holding it when `create` says it doesn't exist yet.
fn shader_value_edit_ops(
    path: &str,
    create: Option<&ShaderParamCreateTarget>,
    input: String,
) -> DeferredOps {
    let mut ops = DeferredOps::default();
    if let Some(create) = create {
        ops.shader_param_ops.push(ShaderParamOp {
            parameters_block_path: create.parameters_block_path.clone(),
            parameter_name: create.parameter_name.clone(),
            initial_fields: std::iter::once(shader_parameter_type_initial_field(create.parameter_type_index))
                .chain(create.seed.iter().cloned())
                .chain(std::iter::once(ShaderParamInitialField {
                    field: create.field.to_owned(),
                    input,
                }))
                .collect(),
            animated_parameters: Vec::new(),
        });
    } else {
        ops.pending.push(PendingFieldEdit {
            path: path.to_owned(),
            input,
        });
    }
    ops
}

fn push_h2_template_reference_edit(
    edit: &mut FieldEditContext<'_>,
    row_edit: &ShaderRowEdit,
    input: &str,
) {
    let ops = h2_template_reference_ops(
        &row_edit.path,
        input,
        edit.tags_root,
        edit.game,
        edit.definitions_root,
    );
    edit.push_ops(ops);
}

/// The edits switching a Halo 2 shader to the template `input` names: the
/// reference, retaining authored parameters for recovery and explicit cleanup.
fn h2_template_reference_ops(
    path: &str,
    input: &str,
    _tags_root: Option<&std::path::Path>,
    _game: Option<GameId>,
    _definitions_root: Option<&std::path::Path>,
) -> DeferredOps {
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

pub(super) fn h2_template_parameter_names(root: TagStruct<'_>) -> Vec<String> {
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

fn h2_template_value_input(field: &str, input: &str) -> String {
    if field == "bitmap"
        && !input.eq_ignore_ascii_case("none")
        && !input.trim().is_empty()
        && !input.contains(':')
        && !input
            .rsplit_once('.')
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
    let popup = match target {
        ShaderFunctionCreateTarget::ExistingParameter {
            animated_block_path,
            output_type_index,
        } => popup.with_shader_op(
            tag_key,
            ShaderOp {
                animated_block_path: animated_block_path.clone(),
                output_type_index: *output_type_index,
                initial_function_hex: constant_color_function_hex(r, g, b, a),
                wrapper_fields: Vec::new(),
            },
        ),
        ShaderFunctionCreateTarget::NewParameter {
            parameters_block_path,
            parameter_name,
            parameter_type_index,
            output_type_index,
            seed,
        } => popup.with_shader_param_op(
            tag_key,
            ShaderParamOp {
                parameters_block_path: parameters_block_path.clone(),
                parameter_name: parameter_name.clone(),
                initial_fields: std::iter::once(shader_parameter_type_initial_field(*parameter_type_index))
                    .chain(seed.iter().cloned())
                    .collect(),
                animated_parameters: vec![ShaderParamInitialAnimated {
                    output_type_index: *output_type_index,
                    initial_function_hex: constant_color_function_hex(r, g, b, a),
                    wrapper_fields: Vec::new(),
                }],
            },
        ),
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

#[cfg(test)]
mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;
    use crate::app::browser::draw_entry;
    use crate::app::editor::fields::with_test_edit_context;

    /// A colour function's alpha is read by neither engine, so the picker
    /// that creates one offers no alpha and shows the colour opaque.
    #[test]
    fn a_new_colour_function_offers_no_alpha() {
        let target = ShaderFunctionCreateTarget::ExistingParameter {
            animated_block_path: "parameters[0]/animated parameters".to_owned(),
            output_type_index: RenderMethodAnimatedParameterType::Color as i32,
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
                output_type_index: RenderMethodAnimatedParameterType::Value as i32,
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
        let mut status = String::new();
        let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
        edit.status = Some(&mut status);
        let row_edit = ShaderRowEdit {
            path: "parameters".to_owned(),
            current: "not a color".to_owned(),
            kind: ShaderRowEditKind::H2CreateTemplateColor {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: "tint".to_owned(),
                parameter_type_index: 0,
                field: "color".to_owned(),
            },
        };
        assert!(!push_shader_override_create(&mut edit, &row_edit));
        assert!(edit.h2_shader_param_ops.is_empty());
        drop(edit);
        assert!(status.contains("not a color"), "{status}");
    }

    /// A row's bitmap thumbnail is not decoded in the draw: the first frame
    /// gets none, and a later one the texture the worker made. Needs a Halo 3
    /// kit's `tags` folder in `BLAM_TEST_H3EK`.
    #[test]
    fn a_shader_rows_thumbnail_is_decoded_off_the_draw() {
        let tags: &'static std::path::Path = Box::leak(crate::core::test_kits::h3ek_tags().into_boxed_path());
        if !tags.join("shaders/default_bitmaps/bitmaps/alpha_grey50.bitmap").is_file() {
            eprintln!("skipping: set BLAM_TEST_H3EK to a Halo 3 kit's tags folder");
            return;
        }
        with_test_edit_context(|edit| {
            edit.tags_root = Some(tags);
            let ctx = egui::Context::default();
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
                path: "parameters[0]/animated parameters[0]/function/data".to_owned(),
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
            }, |ui| with_test_edit_context(|edit| {
                let input = if graph {
                    edit.widget_id(("shader_input_name", &row.label))
                } else {
                    let buffer_key = format!("{}|{}", edit.tag_key, row.edit.as_ref().unwrap().path);
                    edit.widget_id(("shader_fn_scalar", &buffer_key))
                };
                let range = edit.widget_id(("shader_range_name", &row.label));
                let value_left = ui.cursor().left() + shader_label_width(ui) + shader_default_width(ui) + 12.0;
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
                    path: "parameters[0]/color".to_owned(),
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
                |ui| with_test_edit_context(|edit| {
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
            with_test_edit_context(|edit| {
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
        ctx: egui::Context,
        sinks: EditSinks,
        time: f64,
        /// The row's text box, from the last frame.
        text_box: egui::Rect,
        /// Field edits, values given to new parameters, and resets, asked
        /// for so far.
        pending: Vec<(String, String)>,
        created: Vec<String>,
        resets: usize,
        /// The texts painted in the last frame.
        texts: Vec<String>,
    }

    impl SimplifiedRow {
        fn new() -> Self {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            set_shader_grid_simplified(&ctx, true);
            Self {
                ctx,
                sinks: EditSinks::default(),
                time: 0.0,
                text_box: egui::Rect::NOTHING,
                pending: Vec::new(),
                created: Vec::new(),
                resets: 0,
                texts: Vec::new(),
            }
        }

        fn frame(&mut self, row: &ShaderGridRow, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let text_box = std::cell::Cell::new(egui::Rect::NOTHING);
            let (mut pending, mut created, mut resets) = (Vec::new(), Vec::new(), 0);
            let sinks = &mut self.sinks;
            let output = crate::app::run_ui_test(
                &self.ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 300.0))),
                    time: Some(self.time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut edit = FieldEditContext::read_only(sinks, "test", "test");
                        edit.game = Some(GameId::Halo3);
                        edit.editable = true;
                        draw_shader_grid_row(ui, row, 0, &mut None, &mut None, &mut edit);
                        let path = &row.edit.as_ref().unwrap().path;
                        for id in [
                            edit.widget_id(("shader_text", &format!("test|{path}"))),
                            edit.widget_id(("shader_create_scalar", &row.label)),
                            edit.widget_id(("structural_ref", "text", &format!("test|{path}"))),
                        ] {
                            if let Some(response) = ui.ctx().read_response(id) {
                                text_box.set(response.rect);
                            }
                        }
                        pending.extend(edit.pending.drain(..).map(|edit| (edit.path, edit.input)));
                        created.extend(edit.shader_param_ops.drain(..).flat_map(|op| {
                            op.initial_fields.into_iter().filter(|field| field.field == "real").map(|field| field.input)
                        }));
                        resets += edit.block_ops.drain(..).count();
                    });
                },
            );
            self.text_box = text_box.get();
            self.pending.extend(pending);
            self.created.extend(created);
            self.resets += resets;
            self.texts = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        }

        fn click(&mut self, row: &ShaderGridRow, at: egui::Pos2) {
            self.frame(row, vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                self.frame(row, vec![egui::Event::PointerButton {
                    pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
                }]);
            }
        }

        fn key(&mut self, row: &ShaderGridRow, key: egui::Key) {
            self.frame(row, vec![egui::Event::Key {
                key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE,
            }]);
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
            path: if overridden { "parameters[0]/real".to_owned() } else { String::new() },
            current: current.to_owned(),
            kind: if overridden {
                ShaderRowEditKind::Scalar
            } else {
                ShaderRowEditKind::CreateScalarParam {
                    parameters_block_path: "parameters".to_owned(),
                    parameter_name: "roughness".to_owned(),
                    parameter_type_index: 1,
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
            path: "definition".to_owned(),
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
        set_shader_grid_simplified(&view.ctx, false);
        view.frame(&row, Vec::new());
        assert!(view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
        set_shader_grid_simplified(&view.ctx, true);
        view.frame(&row, Vec::new());
        assert!(!view.texts.iter().any(|text| text == "Override Default"), "{:?}", view.texts);
    }

    fn pending_h2_scalar_row() -> ShaderGridRow {
        let mut row = empty_shader_grid_row();
        row.label = "scale".to_owned();
        row.edit = Some(ShaderRowEdit {
            path: String::new(),
            current: "1".to_owned(),
            kind: ShaderRowEditKind::H2CreateFunctionScalar {
                create_op: H2ShaderParamOp::EnsureAnimationProperty {
                    parameters_block_path: "parameters".to_owned(),
                    parameter_name: "bitmap".to_owned(),
                    parameter_type_index: 0,
                    animation_type_index: 0,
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
        assert!(h2_range_control_for_row(&row).is_some());
        row.edit.as_mut().unwrap().kind = ShaderRowEditKind::H2FunctionScalar {
            block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
            legacy_data: Some(h2_constant_scalar_function_data(1.0, None)),
        };
        assert!(h2_range_control_for_row(&row).is_some());
        row.edit.as_mut().unwrap().kind = ShaderRowEditKind::H2FunctionColor {
            block_path: "parameters[0]/animation properties[0]/function/data".to_owned(),
            legacy_data: Some(h2_constant_color_function_data(1.0, 0.0, 0.0, 1.0, None)),
        };
        assert!(h2_range_control_for_row(&row).is_none());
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
                            for pending in edit.pending.iter() {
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
                    (ranged.function().evaluate_shape(x, 0.0)
                        - original.function().evaluate_shape(x, 0.0))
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
            } = &edit.h2_shader_param_ops[0]
            else {
                panic!("an empty H2 range must create its animation property");
            };
            let function = h2_tag_function(initial_function_data).unwrap();
            let editor = TagFunctionEditor::from_function(function);
            assert!(editor.is_ranged());
            assert_eq!(editor.clamp_range(), Some((1.0, 3.5)));
            assert!(
                edit.pending.is_empty(),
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
                let H2ShaderParamOp::EditFunctionData { data, .. } = &edit.h2_shader_param_ops[0]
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
            kind: BlockOpKind::Delete(0),
        };
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            with_test_edit_context(|edit| {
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
            with_test_edit_context(|edit| {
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
        let delete = BlockOp { path: "parameters".to_owned(), kind: BlockOpKind::Delete(0) };
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 400.0))),
            ..Default::default()
        }, |ui| {
            with_test_edit_context(|edit| {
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
                with_test_edit_context(|edit| {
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
                    let default = shader_default_width(ui);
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
                    path: "flags".to_owned(), current: "128".to_owned(),
                    kind: ShaderRowEditKind::Flags(vec!["First flag".to_owned(), "Second flag".to_owned()]),
                };
                let mut commits = Vec::new();
                let mut frame = |events| crate::app::run_ui_test(&ctx,
                    egui::RawInput { events, ..Default::default() }, |ui| {
                        with_test_edit_context(|edit| {
                            edit.editable = editable;
                            draw_shader_editable_value(ui, rect, "flags", &row_edit, edit, &mut None);
                            commits.extend(edit.pending.iter().map(|edit| edit.input.clone()));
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
                    path: "flags".to_owned(),
                    current: "0".to_owned(),
                    kind: ShaderRowEditKind::Flags(
                        (0..count).map(|index| format!("flag {index}")).collect(),
                    ),
                });
                let height = shader_grid_row_height(ui, &row, 300.0);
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
            path: "field".to_owned(),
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
                        draw_entry(ui, entry, None, false, false, None, None, true, None);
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
                            committed.extend(edit.pending.iter().map(|edit| edit.input.clone()));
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
        let root = std::env::temp_dir().join(format!(
            "baboon-shader-completion-{}-{}",
            std::process::id(),
            typed.replace('\\', "-")
        ));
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
        let row_edit = ShaderRowEdit { path: "field".to_owned(), current: String::new(), kind };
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
                        edit.tags_root = Some(&root);
                        edit.names = Some(&names);
                        edit.editable = true;
                        draw_shader_editable_value(ui, rect, "Reference", &row_edit, &mut edit, &mut None);
                        committed.extend(edit.pending.iter().map(|edit| edit.input.clone()));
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
        std::fs::remove_dir_all(&root).unwrap();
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
            path: "template".to_owned(),
            current: String::new(),
            kind: ShaderRowEditKind::ShaderTemplateRef,
        };
        with_test_edit_context(|edit| {
            push_h2_template_reference_edit(
                edit,
                &row_edit,
                "shaders/other.shader_template",
            );
            assert_eq!(edit.pending.len(), 1);
            assert!(edit.h2_shader_param_ops.is_empty());
            assert!(edit.block_ops.is_empty());
        });
    }


    fn cell(text: &str) -> ShaderGridCell {
        ShaderGridCell {
            text: text.to_owned(),
            color: None,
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

    #[test]
    fn downscale_rgba_caps_dimensions_and_preserves_corners() {
        // 4×2 image, two colors per row; downscale to fit within 2px.
        let red = [255u8, 0, 0, 255];
        let blue = [0u8, 0, 255, 255];
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 { &red } else { &blue });
            }
        }
        let (out, w, h) = downscale_rgba(&rgba, 4, 2, 2);
        assert_eq!((w, h), (2, 1), "scaled to fit within 2px, aspect kept");
        assert_eq!(out.len(), w * h * 4);
        // left sample is red, right sample is blue.
        assert_eq!(&out[0..4], &red);
        assert_eq!(&out[4..8], &blue);
        // malformed input yields an empty image.
        assert_eq!(downscale_rgba(&[], 4, 2, 2).1, 0);
    }

    /// A MATERIAL row the shader sets clears by emptying its material name,
    /// handing it back to the template; one it leaves unset has nothing to
    /// clear.
    #[test]
    fn a_set_material_name_clears_to_empty() {
        let mut row = empty_shader_grid_row();
        row.is_overridden = true;
        row.edit = Some(ShaderRowEdit {
            path: "material name".to_owned(),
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

    /// Resetting one sampler field writes that field's default; it does not
    /// delete the bitmap parameter with its bitmap and transforms.
    #[test]
    fn resetting_a_sampler_field_writes_its_default_instead_of_deleting_the_parameter() {
        let mut row = empty_shader_grid_row();
        row.default_cell = Some(cell("bilinear"));
        row.is_overridden = true;
        row.edit = Some(ShaderRowEdit {
            path: "parameters[2]/bitmap filter mode".to_owned(),
            current: "0".to_owned(),
            kind: ShaderRowEditKind::Enum(vec!["trilinear".to_owned(), "point".to_owned(), "bilinear".to_owned()]),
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
            path: "parameters[0]/value".to_owned(),
            current: "2.0".to_owned(),
            kind: ShaderRowEditKind::Scalar,
        });
        let reset = reset_op_for_row(&row).expect("scalar override is clearable");
        assert_eq!(reset.path, "parameters");
        assert!(matches!(reset.kind, BlockOpKind::Delete(0)));
        // inherited rows do not produce a clear op.
        row.is_overridden = false;
        assert!(reset_op_for_row(&row).is_none());
        // rows without an edit path can't reset
        row.is_overridden = true;
        row.edit = None;
        assert!(reset_op_for_row(&row).is_none());
    }
}
