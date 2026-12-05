//! Classic shader rows shared by the Halo 2 builder and the shader editor: field edits, int edits,
//! value kinds, nested labels and the empty row.

use super::*;

/// The group a Halo 2 shader's reference field may name, as its schema
/// (`definitions/halo2_mcc/shader.json`) declares it. A cleared reference
/// stores no group, so the cell's kind has to come from the field, not from
/// its value; otherwise clearing a bitmap or template would turn the cell into
/// a plain text box with no Browse, Open or drop target.
pub(super) fn h2_shader_reference_group(field_name: &str) -> Option<u32> {
    Some(u32::from_be_bytes(*match field_name {
        "template" => b"stem",
        "bitmap" | "diffuse map*" | "lightmap emissive map*" | "alphatest map*" | "translucent map*" => b"bitm",
        "light response" => b"slit",
        "shader pass" => b"spas",
        _ => return None,
    }))
}

pub(super) fn classic_shader_row_edit(
    path: &str,
    field_name: &str,
    value: &TagFieldData,
    formatted: &str,
) -> Option<ShaderRowEdit> {
    match value {
        TagFieldData::RealRgbColor(color) => Some(ShaderRowEdit {
            path: path.to_owned(),
            current: format!("{},{},{},1", color.red, color.green, color.blue),
            kind: ShaderRowEditKind::ColorField { argb: false },
        }),
        TagFieldData::RealArgbColor(color) => Some(ShaderRowEdit {
            path: path.to_owned(),
            current: format!(
                "{},{},{},{}",
                color.red, color.green, color.blue, color.alpha
            ),
            kind: ShaderRowEditKind::ColorField { argb: true },
        }),
        TagFieldData::RgbColor(color) => {
            let raw = color.0;
            Some(ShaderRowEdit {
                path: path.to_owned(),
                current: format!(
                    "{},{},{},1",
                    byte_to_float(((raw >> 16) & 0xFF) as u8),
                    byte_to_float(((raw >> 8) & 0xFF) as u8),
                    byte_to_float((raw & 0xFF) as u8)
                ),
                kind: ShaderRowEditKind::ColorField { argb: false },
            })
        }
        TagFieldData::ArgbColor(color) => {
            let raw = color.0;
            Some(ShaderRowEdit {
                path: path.to_owned(),
                current: format!(
                    "{},{},{},{}",
                    byte_to_float(((raw >> 16) & 0xFF) as u8),
                    byte_to_float(((raw >> 8) & 0xFF) as u8),
                    byte_to_float((raw & 0xFF) as u8),
                    byte_to_float(((raw >> 24) & 0xFF) as u8)
                ),
                kind: ShaderRowEditKind::ColorField { argb: true },
            })
        }
        TagFieldData::TagReference(reference) => {
            let stored = reference.group_tag_and_name.as_ref();
            // Group -1 is Guerilla's "type cleared to NONE"; it says nothing
            // about what the field holds.
            let Some(group_tag) = h2_shader_reference_group(field_name)
                .or_else(|| stored.map(|(group, _)| *group).filter(|group| *group != u32::MAX))
            else {
                return Some(ShaderRowEdit {
                    path: path.to_owned(),
                    current: "NONE".to_owned(),
                    kind: ShaderRowEditKind::StringId,
                });
            };
            let group_tag = &group_tag;
            let name = stored.map(|(_, name)| name.as_str()).unwrap_or("");
            if *group_tag != u32::from_be_bytes(*b"bitm") {
                if *group_tag == u32::from_be_bytes(*b"stem") {
                    let current = if name.is_empty() {
                        "NONE".to_owned()
                    } else {
                        format!("{}.shader_template", h2_normalize_shader_template_reference(name))
                    };
                    return Some(ShaderRowEdit {
                        path: path.to_owned(),
                        current,
                        kind: ShaderRowEditKind::ShaderTemplateRef,
                    });
                }
                return Some(ShaderRowEdit {
                    path: path.to_owned(),
                    current: formatted.to_owned(),
                    kind: ShaderRowEditKind::StringId,
                });
            }
            let current = if name.is_empty() {
                "NONE".to_owned()
            } else {
                format!("{name}.bitmap")
            };
            Some(ShaderRowEdit {
                path: path.to_owned(),
                current,
                kind: ShaderRowEditKind::BitmapRef {
                    group_tag: *group_tag,
                    create: None,
                },
            })
        }
        TagFieldData::StringId(value) | TagFieldData::OldStringId(value) => Some(ShaderRowEdit {
            path: path.to_owned(),
            current: value.string.clone(),
            kind: ShaderRowEditKind::StringId,
        }),
        TagFieldData::Real(value)
        | TagFieldData::RealSlider(value)
        | TagFieldData::RealFraction(value) => Some(ShaderRowEdit {
            path: path.to_owned(),
            current: value.to_string(),
            kind: ShaderRowEditKind::Scalar,
        }),
        // Degrees, like every other angle box in the editor. This grid commits
        // through the same parser, so showing the stored radians here would mean
        // typing back what was shown divided the value by 57.3.
        TagFieldData::Angle(value) => Some(ShaderRowEdit {
            path: path.to_owned(),
            current: crate::app::editor::fields::fmt_angle(*value),
            kind: ShaderRowEditKind::Scalar,
        }),
        TagFieldData::CharInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::ShortInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::LongInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::ByteInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::WordInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::DwordInteger(value) => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::CharEnum { value, .. } => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::ShortEnum { value, .. } => classic_int_edit(path, *value as i64, formatted),
        TagFieldData::LongEnum { value, .. } => classic_int_edit(path, *value as i64, formatted),
        _ => None,
    }
}

pub(super) fn classic_int_edit(path: &str, value: i64, formatted: &str) -> Option<ShaderRowEdit> {
    let normalized = formatted.trim().to_ascii_lowercase();
    let kind = if matches!(normalized.as_str(), "true" | "false") {
        ShaderRowEditKind::Bool { create: None }
    } else {
        ShaderRowEditKind::Int
    };
    Some(ShaderRowEdit {
        path: path.to_owned(),
        current: value.to_string(),
        kind,
    })
}

pub(super) fn classic_shader_value_kind(value: &TagFieldData) -> &'static str {
    match value {
        TagFieldData::TagReference(_) => "tag reference",
        TagFieldData::RealRgbColor(_)
        | TagFieldData::RealArgbColor(_)
        | TagFieldData::RgbColor(_)
        | TagFieldData::ArgbColor(_) => "color",
        TagFieldData::Real(_)
        | TagFieldData::RealSlider(_)
        | TagFieldData::RealFraction(_)
        | TagFieldData::Angle(_) => "real",
        TagFieldData::CharEnum { .. }
        | TagFieldData::ShortEnum { .. }
        | TagFieldData::LongEnum { .. } => "enum",
        TagFieldData::ByteFlags { .. }
        | TagFieldData::WordFlags { .. }
        | TagFieldData::LongFlags { .. }
        | TagFieldData::ByteBlockFlags(_)
        | TagFieldData::WordBlockFlags(_)
        | TagFieldData::LongBlockFlags(_) => "flags",
        _ => "value",
    }
}

pub(super) fn classic_nested_label(prefix: &str, name: &str) -> String {
    let name = clean_field_name(name);
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix} {name}")
    }
}

pub(super) fn empty_shader_grid_row() -> ShaderGridRow {
    ShaderGridRow {
        label: String::new(),
        default_cell: None,
        value_cell: ShaderGridCell {
            text: String::new(),
            color: None,
        },
        parameter_type: None,
        is_overridden: false,
        function: None,
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
    }
}
