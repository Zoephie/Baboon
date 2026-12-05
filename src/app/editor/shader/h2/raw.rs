//! Halo 2 raw parameter rows and the function views read from animation properties.

use super::*;

pub(super) fn h2_compact_parameter_row(
    element: TagStruct<'_>,
    index: usize,
    names: &TagNameIndex,
) -> Option<ShaderGridRow> {
    let label = h2_parameter_name(element, index);
    let parameter_type = h2_parameter_type_index(element);
    let (field_name, parameter_type_label) = match parameter_type {
        0 => ("bitmap", "bitmap"),
        2 => ("const color", "color"),
        1 | 3 => ("const value", "value"),
        _ => ("const value", "value"),
    };
    let field = element.field(field_name)?;
    let path = format!(
        "parameters[{index}]/{}",
        escape_field_path_segment(field_name)
    );
    let value = field.value()?;
    let formatted = format_value(names, &value, false);
    let color = color_popup_for_value(&label, &value, &formatted);
    let edit = classic_shader_row_edit(&path, field_name, &value, &formatted);
    Some(ShaderGridRow {
        label,
        default_cell: Some(ShaderGridCell {
            text: h2_parameter_type_label(parameter_type).to_owned(),
            color: None,
        }),
        value_cell: ShaderGridCell {
            text: if color.is_some() {
                "color: RGB".to_owned()
            } else {
                formatted
            },
            color,
        },
        parameter_type: Some(parameter_type_label.to_owned()),
        is_overridden: true,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
    })
}

pub(super) fn h2_animation_parameter_row(
    parameter: TagStruct<'_>,
    parameter_index: usize,
    animation: TagStruct<'_>,
    animation_path: &str,
) -> Option<ShaderGridRow> {
    let function_struct = animation.field("function")?.as_struct()?;
    let function_path = append_field_path(animation_path, "function");
    let view =
        h2_function_view_from_animation_property(animation, function_struct, &function_path)?;
    let label = h2_animation_row_label(parameter, parameter_index, animation);
    let mut row = shader_function_grid_row(label, view);
    row.default_cell = Some(ShaderGridCell {
        text: h2_animation_type_label(animation).to_owned(),
        color: None,
    });
    Some(row)
}

pub(super) fn h2_raw_parameter_rows(root: TagStruct<'_>) -> Vec<ShaderGridRow> {
    let count = root
        .field("parameters")
        .and_then(|field| field.as_block())
        .map(|block| block.len())
        .unwrap_or_default();
    vec![ShaderGridRow {
        label: "parameters".to_owned(),
        default_cell: None,
        value_cell: ShaderGridCell {
            text: count.to_string(),
            color: None,
        },
        parameter_type: Some("count".to_owned()),
        is_overridden: false,
        function: None,
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
    }]
}

pub(super) fn h2_parameter_name(element: TagStruct<'_>, index: usize) -> String {
    element
        .read_string_id("name")
        .or_else(|| element.read_string_id("parameter name"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("parameter_{index}"))
}

pub(super) fn h2_parameter_type_index(element: TagStruct<'_>) -> i32 {
    element
        .read_int_any("type")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or_default()
}

pub(super) fn h2_parameter_type_label(index: i32) -> &'static str {
    match index {
        0 => "bitmap",
        1 => "value",
        2 => "color",
        3 => "switch",
        _ => "value",
    }
}

pub(super) fn h2_animation_type_label(animation: TagStruct<'_>) -> &'static str {
    match animation
        .read_int_any("type")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or_default()
    {
        0 => "scale",
        1 => "scale x",
        2 => "scale y",
        3 => "scale z",
        4 => "translation x",
        5 => "translation y",
        6 => "translation z",
        7 => "rotation angle",
        8 => "rotation axis x",
        9 => "rotation axis y",
        10 => "rotation axis z",
        11 => "value",
        12 => "color",
        13 => "bitmap index",
        _ => "function",
    }
}

/// An animation property's row label: its parameter's name, which an unnamed
/// parameter takes from its own index, then what the property animates.
pub(super) fn h2_animation_row_label(parameter: TagStruct<'_>, parameter_index: usize, animation: TagStruct<'_>) -> String {
    let base = h2_parameter_name(parameter, parameter_index);
    let suffix = h2_animation_type_label(animation).replace(' ', "_");
    if suffix == "value" || suffix == "color" {
        base
    } else {
        format!("{base}_{suffix}")
    }
}

pub(super) fn h2_shader_row_from_field(
    parent: TagStruct<'_>,
    field: TagField<'_>,
    path: &str,
    label_prefix: &str,
    names: &TagNameIndex,
) -> Option<ShaderGridRow> {
    if let Some(function) = field.as_function() {
        return Some(shader_function_grid_row(
            h2_nested_label(label_prefix, field.name()),
            FunctionView::from_function(function),
        ));
    }
    if field.name() == "function"
        && let Some(nested) = field.as_struct()
            && let Some(function) = h2_function_view_from_animation_property(parent, nested, path) {
                return Some(shader_function_grid_row(
                    h2_nested_label(label_prefix, "animation function"),
                    function,
                ));
            }

    let value = field.value()?;
    if matches!(
        value,
        TagFieldData::Data(_) | TagFieldData::ApiInterop(_) | TagFieldData::Custom(_)
    ) {
        return None;
    }
    let label = h2_nested_label(label_prefix, field.name());
    let formatted = format_value(names, &value, false);
    let color = color_popup_for_value(&label, &value, &formatted);
    let edit = classic_shader_row_edit(path, field.name(), &value, &formatted).or_else(|| {
        (field.name() == "flags").then(|| ShaderRowEdit {
            path: path.to_owned(),
            current: parent
                .read_int_any(field.name())
                .unwrap_or_default()
                .to_string(),
            kind: ShaderRowEditKind::Flags(match field.options() {
                Some(blam_tags::TagOptions::Flags(options)) => schema_flag_labels(&options),
                _ => Vec::new(),
            }),
        })
    });
    Some(ShaderGridRow {
        label,
        default_cell: None,
        value_cell: ShaderGridCell {
            text: if color.is_some() {
                "color: RGB".to_owned()
            } else {
                formatted
            },
            color,
        },
        parameter_type: Some(classic_shader_value_kind(&value).to_owned()),
        is_overridden: false,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
    })
}

pub(super) fn h2_function_view_from_animation_property(
    animation_property: TagStruct<'_>,
    function_struct: TagStruct<'_>,
    function_path: &str,
) -> Option<FunctionView> {
    let data_block_path = h2_function_data_path(function_struct, function_path)?;
    let bytes = halo2_function_bytes_from_struct(function_struct)?;
    let animation_type = animation_property
        .read_enum_name("type")
        .and_then(|name| Halo2ShaderAnimationType::from_schema_name(&name));
    let mut view = FunctionView::from_function(h2_tag_function(&bytes)?)
        .with_color_types(h2_animation_color_types(animation_type));
    view.input_name = animation_property
        .read_string_id("input name")
        .unwrap_or_default();
    view.range_name = animation_property
        .read_string_id("range name")
        .unwrap_or_default();
    view.output_index = animation_property
        .read_int_any("type")
        .and_then(|value| i32::try_from(value).ok());
    view.time_period_in_seconds = animation_property
        .read_real("time period")
        .or_else(|| animation_property.read_real("time period in seconds"))
        .unwrap_or_default();

    let animation_path = function_path
        .rsplit_once('/')
        .map(|(base, _)| base)
        .unwrap_or("");
    let sibling_path = |name: &str| {
        if animation_path.is_empty() {
            escape_field_path_segment(name)
        } else {
            append_field_path(animation_path, &escape_field_path_segment(name))
        }
    };
    let time_field = if animation_property.field("time period").is_some() {
        "time period"
    } else if animation_property.field("time period in seconds").is_some() {
        "time period in seconds"
    } else {
        ""
    };
    Some(
        view.with_edit(FunctionEditPaths {
            data: FunctionDataStorage::Halo2ByteBlock(data_block_path),
            parameter_type: if animation_property
                .field("type")
                .and_then(|field| field.value())
                .is_some() { sibling_path("type") } else { Default::default() },
            input_name: if animation_property
                .field("input name")
                .and_then(|field| field.value())
                .is_some() { sibling_path("input name") } else { Default::default() },
            range_name: if animation_property
                .field("range name")
                .and_then(|field| field.value())
                .is_some() { sibling_path("range name") } else { Default::default() },
            time_period: if !time_field.is_empty() && animation_property
                    .field(time_field)
                    .and_then(|field| field.value())
                    .is_some() { sibling_path(time_field) } else { Default::default() },
            block_path: animation_path.to_owned(),
            block_index: animation_path
                .rsplit_once('[')
                .and_then(|(_, rest)| rest.strip_suffix(']'))
                .and_then(|index| index.parse::<usize>().ok())
                .unwrap_or_default(),
        }),
    )
}

/// The color graph types Guerilla offers a shader animation: its color editor
/// (2/3/4-color) for color animations, its scalar editor otherwise. Shipped
/// shaders agree: all 7,000 non-color animation functions are scalar, and
/// 2,023 of 2,026 color ones are 2/3/4-color.
pub(super) fn h2_animation_color_types(animation_type: Option<Halo2ShaderAnimationType>) -> ColorTypeChoices {
    match animation_type {
        Some(Halo2ShaderAnimationType::Color) => ColorTypeChoices::MultiColorOnly,
        _ => ColorTypeChoices::ScalarOnly,
    }
}

pub(super) fn h2_function_data_path(function_struct: TagStruct<'_>, function_path: &str) -> Option<String> {
    function_struct.field("data")?.as_block()?;
    Some(append_field_path(function_path, "data"))
}

pub(super) fn h2_nested_label(prefix: &str, name: &str) -> String {
    classic_nested_label(prefix, name)
}

pub(super) fn classic_halo2_function_view_from_struct(
    parent: TagStruct<'_>,
    tag_struct: TagStruct<'_>,
    path: &str,
    _field_name: &str,
) -> Option<FunctionView> {
    let (data_block_path, bytes) = if let Some(bytes) = halo2_function_bytes_from_struct(tag_struct)
    {
        (append_field_path(path, "data"), bytes)
    } else {
        let inner = h2_named_struct_field(tag_struct, "function")?;
        (
            append_field_path(path, "function/data"),
            halo2_function_bytes_from_struct(inner)?,
        )
    };
    let mut view = FunctionView::from_function(h2_tag_function(&bytes)?);
    view.input_name = parent.read_string_id("input name").unwrap_or_default();
    view.range_name = parent.read_string_id("range name").unwrap_or_default();
    view.time_period_in_seconds = parent
        .read_real("time period")
        .or_else(|| parent.read_real("time period in seconds"))
        .unwrap_or_default();

    let parent_path = path.rsplit_once('/').map(|(base, _)| base).unwrap_or("");
    let sibling_path = |name: &str| {
        if parent_path.is_empty() {
            escape_field_path_segment(name)
        } else {
            append_field_path(parent_path, &escape_field_path_segment(name))
        }
    };
    let time_field = if parent.field("time period").is_some() {
        "time period"
    } else if parent.field("time period in seconds").is_some() {
        "time period in seconds"
    } else {
        ""
    };
    let input_editable = parent
        .field("input name")
        .and_then(|field| field.value())
        .is_some();
    let range_editable = parent
        .field("range name")
        .and_then(|field| field.value())
        .is_some();
    let time_editable = !time_field.is_empty()
        && parent
            .field(time_field)
            .and_then(|field| field.value())
            .is_some();

    Some(
        view.with_edit(FunctionEditPaths {
            data: FunctionDataStorage::Halo2ByteBlock(data_block_path),
            parameter_type: String::new(),
            input_name: if input_editable { sibling_path("input name") } else { Default::default() },
            range_name: if range_editable { sibling_path("range name") } else { Default::default() },
            time_period: if time_editable { sibling_path(time_field) } else { Default::default() },
            block_path: String::new(),
            block_index: 0,
        }),
    )
}

pub(in crate::app) fn halo2_function_bytes_from_struct(
    tag_struct: TagStruct<'_>,
) -> Option<Vec<u8>> {
    let block = tag_struct.field("data")?.as_block()?;
    let mut bytes = Vec::with_capacity(block.len());
    for element in block.iter() {
        let value = element.read_int_any("Value")?;
        bytes.push(value as i8 as u8);
    }
    Some(bytes)
}
