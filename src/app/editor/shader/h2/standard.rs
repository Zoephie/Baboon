//! Halo 2 standard parameter rows: the direct fields, their labels and the parameter sections.

use super::*;

pub(super) fn h2_push_section(sections: &mut Vec<ShaderEditorSection>, title: &str, rows: Vec<ShaderGridRow>) {
    if rows.is_empty() {
        return;
    }
    sections.push(ShaderEditorSection {
        title: title.to_owned(),
        option_name: String::new(),
        rows,
        expert_only: Vec::new(),
    });
}

pub(super) fn h2_standard_parameter_rows(
    root: TagStruct<'_>,
    template: Option<&H2ShaderTemplate>,
    names: &TagNameIndex,
    definitions: Option<&H2GridDefinitions>,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    let baseline = definitions.and_then(|definitions| definitions.baseline.as_ref());
    let baseline_value = |field_name: &str| baseline?.root().field(field_name)?.value();
    for field_name in [
        "material name",
        "flags",
        "Added depth bias offset",
        "Added depth bias slope scale",
        "specular type",
        "lightmap type",
        "lightmap specular brightness",
        "lightmap ambient bias",
        "shader LOD bias",
    ] {
        h2_push_direct_field_row(root, field_name, "", names, &mut rows);
        if let Some(row) = rows.last_mut().filter(|row| {
            row.edit
                .as_ref()
                .is_some_and(|edit| edit.path.as_deref() == Some(escape_field_path_segment(field_name).as_ref()))
        }) {
            let default = match template {
                Some(template) if field_name == "material name" => {
                    Some(TagFieldData::StringId(blam_tags::StringIdData { string: template.default_material_name.to_string() }))
                }
                Some(_) | None => baseline_value(field_name),
            };
            if let Some(value) = default {
                let current = trim_formatted_value(&format_value(names, &value, false));
                let text = match row.edit.as_ref().map(|edit| &edit.kind) {
                    Some(ShaderRowEditKind::Enum(options)) => baseline
                        .and_then(|tag| tag.root().read_int_any(field_name))
                        .and_then(|index| usize::try_from(index).ok())
                        .and_then(|index| options.get(index))
                        .cloned()
                        .unwrap_or(current),
                    Some(ShaderRowEditKind::Scalar | ShaderRowEditKind::Int) => {
                        format!("value: {current}")
                    }
                    _ => current,
                };
                row.default_cell = Some(ShaderGridCell {
                    text,
                    color: None,
                    value: None,
                });
            }
        }
    }
    if let Some(runtime) = root
        .field("runtime properties")
        .and_then(|field| field.as_block())
        && let Some(element) = runtime.element(0) {
            // The tool fills these in (every field is `*` in the definition),
            // so they show read-only, as the field panel shows them: a hand
            // edit would be overwritten by the next tool pass. A tag's layout
            // has lost the `*`, so it is read from the definition.
            let entries = definitions.map_or(&[][..], |definitions| definitions.docs.entries_for_struct(&element));
            let read_only: std::collections::HashSet<&str> = entries
                .iter()
                .filter_map(|entry| match entry {
                    crate::app::help::DefEntry::Field { clean_name, read_only: true, .. } => Some(clean_name.as_str()),
                    _ => None,
                })
                .collect();
            for field in element.fields() {
                let path = format!(
                    "runtime properties[0]/{}",
                    escape_field_path_segment(field.name())
                );
                if let Some(mut row) = h2_shader_row_from_field(element, field, &path, "", names) {
                    if definitions.is_none() || read_only.contains(field.name()) {
                        row.edit = None;
                    }
                    rows.push(row);
                }
            }
        }
    rows
}

pub(super) fn h2_push_direct_field_row(
    tag_struct: TagStruct<'_>,
    field_name: &str,
    path_prefix: &str,
    names: &TagNameIndex,
    rows: &mut Vec<ShaderGridRow>,
) {
    let Some(field) = tag_struct.field(field_name) else {
        return;
    };
    let path = if path_prefix.is_empty() {
        escape_field_path_segment(field_name)
    } else {
        append_field_path(path_prefix, &escape_field_path_segment(field_name))
    };
    if let Some(mut row) = h2_shader_row_from_field(tag_struct, field, &path, "", names) {
        if path_prefix.is_empty() {
            h2_standard_field_label(field_name).clone_into(&mut row.label);
            h2_apply_standard_field_widget(&field, &mut row);
        }
        rows.push(row);
    }
}

/// The standard fields' option lists, read from the field's schema. They were
/// written out here, and drifted: `specular type` lacked `shiny`, so a tag
/// holding it showed a bare `3` and `shiny` could not be picked.
pub(super) fn h2_apply_standard_field_widget(field: &TagField<'_>, row: &mut ShaderGridRow) {
    if !matches!(field.name(), "flags" | "specular type" | "lightmap type" | "shader LOD bias") {
        return;
    }
    let Some(edit) = row.edit.as_mut() else {
        return;
    };
    match field.options() {
        Some(blam_tags::TagOptions::Enum { names, current }) => {
            let options: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            row.value_cell.text = current
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| options.get(index).cloned())
                .unwrap_or_else(|| edit.current.clone());
            edit.kind = ShaderRowEditKind::Enum(options.into());
        }
        Some(blam_tags::TagOptions::Flags(options)) => {
            edit.kind = ShaderRowEditKind::Flags(schema_flag_labels(&options));
            row.value_cell.text = edit.current.clone();
            row.parameter_type = Some(RowType::plain("flags"));
        }
        None => {}
    }
}

/// A flags field's labels by bit: entry `n` names bit `n`, empty for a bit
/// the schema leaves unnamed.
pub(super) fn schema_flag_labels(options: &[blam_tags::TagFlagOption<'_>]) -> Vec<String> {
    let count = options.iter().map(|option| option.bit as usize + 1).max().unwrap_or(0);
    let mut labels = vec![String::new(); count];
    for option in options {
        option.name.clone_into(&mut labels[option.bit as usize]);
    }
    labels
}

pub(super) fn h2_standard_field_label(field_name: &str) -> &str {
    match field_name {
        "material name" => "material_name",
        "Added depth bias offset" => "depth_bias_offset",
        "Added depth bias slope scale" => "depth_bias_slope_scale",
        "specular type" => "dynamic_light_specular_type",
        "lightmap type" => "lightmap_type",
        "lightmap specular brightness" => "lightmap_specular_brightness",
        "lightmap ambient bias" => "lightmap_ambient_bias",
        "shader LOD bias" => "shader_lod_bias",
        other => other,
    }
}

pub(super) fn h2_fallback_parameter_section_title(fields: H2ShaderFields, root: TagStruct<'_>, names: &TagNameIndex) -> String {
    let Some(value) = root.field(fields.template).and_then(|field| field.value()) else {
        return "PARAMETERS".to_owned();
    };
    let formatted = trim_formatted_value(&format_value(names, &value, false));
    let normalized = formatted.to_ascii_lowercase();
    let Some(pos) = normalized.find(r"shader_templates\") else {
        return "PARAMETERS".to_owned();
    };
    let rest = &normalized[pos + r"shader_templates\".len()..];
    let Some((folder, _)) = rest.split_once(tag_path::SEPARATOR) else {
        return "PARAMETERS".to_owned();
    };
    if folder.is_empty() {
        "PARAMETERS".to_owned()
    } else {
        folder.replace('_', " ").to_ascii_uppercase()
    }
}

pub(super) fn h2_parameter_sections(
    fields: H2ShaderFields,
    root: TagStruct<'_>,
    template: Option<&H2ShaderTemplate>,
    names: &TagNameIndex,
) -> Vec<ShaderEditorSection> {
    if let Some(template) = template {
        return h2_template_parameter_sections(fields, root, template, names);
    }
    let mut sections = Vec::new();
    h2_push_section(
        &mut sections,
        &h2_fallback_parameter_section_title(fields, root, names),
        h2_compact_parameter_rows(fields, root, names),
    );
    sections
}

pub(super) fn h2_compact_parameter_rows(fields: H2ShaderFields, root: TagStruct<'_>, names: &TagNameIndex) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    let Some(block) = root.field(fields.parameters).and_then(|field| field.as_block()) else {
        return rows;
    };
    for (index, element) in block.iter().enumerate() {
        if let Some(row) = h2_compact_parameter_row(fields, element, index, names) {
            rows.push(row);
        }
        if let Some(animated) = element
            .field("animation properties")
            .and_then(|field| field.as_block())
        {
            for (anim_index, animation) in animated.iter().enumerate() {
                let path = format!("{}[{index}]/animation properties[{anim_index}]", fields.parameters);
                if let Some(row) = h2_animation_parameter_row(element, index, animation, &path) {
                    rows.push(row);
                }
            }
        }
    }
    rows
}
