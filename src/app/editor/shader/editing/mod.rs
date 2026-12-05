//! Shader override, reset, range, and value-edit application helpers.

use super::*;
use crate::core::tag_path_completion::Wanted;
mod layout;
pub(in crate::app) use layout::*;
mod row;
pub(in crate::app) use row::*;
mod range;
pub(super) use range::*;
mod value;
pub(in crate::app) use value::*;
mod reference;
use reference::*;
mod ops;
pub(in crate::app) use ops::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
pub(super) use test_support::*;

/// Queue a shader row's commit, or put why it was refused on the status line.
/// A number box used to drop text that wasn't a number without a word.
fn push_shader_commit(edit: &mut FieldEditContext<'_>, commit: Result<DeferredOps, String>) {
    match commit {
        Ok(ops) => edit.push_ops(ops),
        Err(error) => {
            if let Some(status) = edit.status.as_deref_mut() {
                *status = Status::error(error);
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
