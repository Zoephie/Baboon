//! Halo 2 raw parameter rows and the function views read from animation properties.

use super::*;

pub(super) fn h2_compact_parameter_row(
    fields: H2ShaderFields,
    element: TagStruct<'_>,
    index: usize,
    names: &TagNameIndex,
) -> Option<ShaderGridRow> {
    let label = h2_parameter_name(element, index);
    let parameter_type = h2_parameter_type(element);
    let (field_name, parameter_type_label) = match parameter_type {
        Halo2ShaderParameterType::Bitmap => ("bitmap", "bitmap"),
        Halo2ShaderParameterType::Color => ("const color", "color"),
        Halo2ShaderParameterType::Value | Halo2ShaderParameterType::Switch => ("const value", "value"),
    };
    let field = element.field(field_name)?;
    let path = format!("{}[{index}]/{}", fields.parameters,
        escape_field_path_segment(field_name)
    );
    let value = field.value()?;
    let formatted = format_value(names, &value, false);
    let color = color_popup_for_value(&label, &value, &formatted);
    let edit = classic_shader_row_edit(&path, field_name, &value, &formatted);
    Some(ShaderGridRow {
        label,
        default_cell: Some(ShaderGridCell {
            text: parameter_type.schema_name().to_owned(),
            color: None,
            value: None,
        }),
        value_cell: ShaderGridCell {
            text: if color.is_some() {
                "color: RGB".to_owned()
            } else {
                formatted
            },
            color,
            value: None,
        },
        parameter_type: Some(RowType::new(parameter_type_label, parameter_type == Halo2ShaderParameterType::Bitmap)),
        is_overridden: true,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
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
        value: None,
    });
    Some(row)
}

pub(super) fn h2_raw_parameter_rows(fields: H2ShaderFields, root: TagStruct<'_>) -> Vec<ShaderGridRow> {
    let count = root
        .field(fields.parameters)
        .and_then(|field| field.as_block())
        .map(|block| block.len())
        .unwrap_or_default();
    vec![ShaderGridRow {
        label: fields.parameters.to_owned(),
        default_cell: None,
        value_cell: ShaderGridCell {
            text: count.to_string(),
            color: None,
            value: None,
        },
        parameter_type: Some(RowType::plain("count")),
        is_overridden: false,
        function: None,
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }]
}

pub(super) fn h2_parameter_name(element: TagStruct<'_>, index: usize) -> String {
    element
        .read_string_id("name")
        .or_else(|| element.read_string_id("parameter name"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format!("parameter_{index}"))
}

/// A Halo 2 shader (or shader template) parameter's `type`, read by the name
/// it stores. A value past the tag's option list reads as `value`, which is
/// how the grid has always shown one.
pub(super) fn h2_parameter_type(element: TagStruct<'_>) -> Halo2ShaderParameterType {
    element
        .read_enum_name("type")
        .and_then(|name| Halo2ShaderParameterType::from_schema_name(&name))
        .unwrap_or(Halo2ShaderParameterType::Value)
}

/// What an animation property animates, as its row label says it: the
/// option's name without the `bitmap ` the transforms share, and `scale` for
/// the uniform one. A `type` that does not read is `function`.
pub(super) fn h2_animation_type_label(animation: TagStruct<'_>) -> &'static str {
    let Some(kind) = animation
        .read_enum_name("type")
        .and_then(|name| Halo2ShaderAnimationType::from_schema_name(&name))
    else {
        return "function";
    };
    match kind {
        Halo2ShaderAnimationType::BitmapScaleUniform => "scale",
        Halo2ShaderAnimationType::BitmapScaleX => "scale x",
        Halo2ShaderAnimationType::BitmapScaleY => "scale y",
        Halo2ShaderAnimationType::BitmapScaleZ => "scale z",
        Halo2ShaderAnimationType::BitmapTranslationX => "translation x",
        Halo2ShaderAnimationType::BitmapTranslationY => "translation y",
        Halo2ShaderAnimationType::BitmapTranslationZ => "translation z",
        Halo2ShaderAnimationType::BitmapRotationAngle => "rotation angle",
        Halo2ShaderAnimationType::BitmapRotationAxisX => "rotation axis x",
        Halo2ShaderAnimationType::BitmapRotationAxisY => "rotation axis y",
        Halo2ShaderAnimationType::BitmapRotationAxisZ => "rotation axis z",
        Halo2ShaderAnimationType::Value => "value",
        Halo2ShaderAnimationType::Color => "color",
        Halo2ShaderAnimationType::BitmapIndex => "bitmap index",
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
            path: Some(path.to_owned()),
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
            value: None,
        },
        parameter_type: Some(classic_shader_value_type(&value)),
        is_overridden: false,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    })
}

pub(super) fn h2_function_view_from_animation_property(
    animation_property: TagStruct<'_>,
    function_struct: TagStruct<'_>,
    function_path: &str,
) -> Option<FunctionView> {
    let (data_block_path, bytes) = match halo2_function_bytes_from_struct(function_struct) {
        Some(bytes) => (h2_function_data_path(function_struct, function_path)?, bytes),
        // At the older `mapping_function` version the struct's own fields are the bytes,
        // and an edit writes them back there.
        None => (
            function_path.to_owned(),
            blam_tags::tag_function::editing_halo2::halo2_legacy_function_bytes(function_struct)?,
        ),
    };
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
    view.output = animation_type.map(FunctionOutput::Halo2);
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

