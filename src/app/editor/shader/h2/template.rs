//! Halo 2 template rows: the template's parameters, their animations, functions and defaults.

use super::*;

/// One element of the shader's `parameters`, by its name.
pub(super) struct H2ParameterInstance<'a> {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) element: TagStruct<'a>,
}

pub(super) fn h2_unused_parameters(
    fields: H2ShaderFields,
    root: TagStruct<'_>,
    template: TagStruct<'_>,
    names: &TagNameIndex,
) -> Vec<UnusedShaderParameter> {
    if template
        .field("categories")
        .and_then(|field| field.as_block())
        .is_none()
    {
        return Vec::new();
    }
    let active = h2_template_parameter_names(template);
    let Some(parameters) = root.field(fields.parameters).and_then(|field| field.as_block()) else {
        return Vec::new();
    };
    // The template's rows read the first parameter of each name; a later one
    // of a name it uses is shown nowhere else, so it is listed here.
    let mut seen = std::collections::HashSet::new();
    parameters
        .iter()
        .enumerate()
        .filter_map(|(index, parameter)| {
            let name = h2_parameter_name(parameter, index);
            if active.contains(&name) && seen.insert(name.clone()) {
                return None;
            }
            let mut rows = Vec::new();
            if let Some(row) = h2_compact_parameter_row(fields, parameter, index, names) {
                rows.push(row);
            }
            if let Some(animations) = parameter
                .field("animation properties")
                .and_then(|field| field.as_block())
            {
                for (animation_index, animation) in animations.iter().enumerate() {
                    if let Some(row) = h2_animation_parameter_row(
                        parameter,
                        index,
                        animation,
                        &format!("{}[{index}]/animation properties[{animation_index}]", fields.parameters),
                    ) {
                        rows.push(row);
                    }
                }
            }
            mark_unused_shader_rows(&mut rows);
            Some(UnusedShaderParameter {
                name,
                category: None,
                rows,
                delete: BlockOp {
                    path: fields.parameters.to_owned(),
                    kind: BlockOpKind::Delete(index),
                },
            })
        })
        .collect()
}

pub(super) fn h2_template_parameter_sections(
    fields: H2ShaderFields,
    shader_root: TagStruct<'_>,
    template_root: TagStruct<'_>,
    names: &TagNameIndex,
) -> Vec<ShaderEditorSection> {
    let mut sections = Vec::new();
    let instances = h2_shader_parameter_instances(fields, shader_root);
    let Some(categories) = template_root
        .field("categories")
        .and_then(|field| field.as_block())
    else {
        return sections;
    };
    // Rows read and write the shader's `parameters` only. Its `postprocess
    // definition` is tool's output: Halo 2's shader postprocess
    // (shader_postprocess.cpp, MCC 0x8FA580 / 0x8D8080; 2003's
    // `shader_postprocess_build`) resizes it to 0 and rebuilds it, overlays
    // included, from `parameters` and the template every time, so nothing
    // shown or edited there would last.
    for category in categories.iter() {
        let Some(parameters) = category
            .field("parameters")
            .and_then(|field| field.as_block())
        else {
            continue;
        };
        let title = category
            .read_string_id("name")
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "PARAMETERS".to_owned())
            .replace('_', " ")
            .to_ascii_uppercase();
        let mut rows = Vec::new();
        for template_param in parameters.iter() {
            let name = h2_template_parameter_name(template_param);
            if name.is_empty() {
                continue;
            }
            let instance = instances.iter().find(|instance| instance.name == name);
            rows.extend(h2_template_parameter_display_rows(fields, 
                template_param,
                instance,
                names,
            ));
        }
        h2_push_section(&mut sections, &title, rows);
    }
    sections
}

pub(super) fn h2_shader_parameter_instances(fields: H2ShaderFields, root: TagStruct<'_>) -> Vec<H2ParameterInstance<'_>> {
    let Some(block) = root.field(fields.parameters).and_then(|field| field.as_block()) else {
        return Vec::new();
    };
    block
        .iter()
        .enumerate()
        .map(|(index, element)| H2ParameterInstance {
            index,
            name: h2_parameter_name(element, index),
            element,
        })
        .collect()
}

pub(super) fn h2_template_parameter_display_rows(
    fields: H2ShaderFields,
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    names: &TagNameIndex,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    if matches!(h2_parameter_type(template_param), Halo2ShaderParameterType::Value | Halo2ShaderParameterType::Switch)
        && h2_flag(template_param, "flags", "animated")
    {
        // Scalar animation data is the effective parameter value. Keep that
        // row's backing and value, presented under the template parameter name.
        let row = h2_template_value_animation_row(fields, template_param, instance);
        // As for a colour below: with no function to show, an instance's own
        // `const value` is what the shader holds, so show and clear that,
        // offering the animation as the row's f()+.
        if row.function.is_none() && row.constant_function_view.is_none()
            && let Some(mut base) = h2_template_base_parameter_row(fields, template_param, instance, names)
            && base.edit.as_ref().is_some_and(|edit| !matches!(edit.kind, ShaderRowEditKind::H2CreateTemplateValue { .. }))
        {
            let value = base.edit.as_ref().and_then(|edit| edit.current.trim().parse::<f32>().ok())
                .unwrap_or_else(|| h2_template_animation_default_value(template_param, Halo2ShaderAnimationType::Value));
            base.create_anim_op = Some(ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
                parameters_block_path: fields.parameters.to_owned(),
                parameter_name: h2_template_parameter_name(template_param),
                parameter_type: h2_parameter_type(template_param),
                animation_type: Halo2ShaderAnimationType::Value,
                initial_function_data: h2_constant_scalar_function_data(value, None),
                wrapper_fields: Vec::new(),
            }));
            return vec![base];
        }
        return vec![row];
    }
    if h2_parameter_type(template_param) == Halo2ShaderParameterType::Color
        && h2_flag(template_param, "flags", "animated")
    {
        // A color parameter's tint is its animated value, not an additional
        // parameter. Present one canonical row, keeping live function backing.
        let mut row = h2_template_value_animation_row(fields, template_param, instance);
        if row.function.is_none() && row.constant_function_view.is_none()
            && let Some(mut base) = h2_template_base_parameter_row(fields, template_param, instance, names)
                && base.edit.as_ref().is_some_and(|edit| matches!(edit.kind, ShaderRowEditKind::ColorField { .. }))
            {
                let rgba = base.edit.as_ref().and_then(|edit| parse_shader_rgba(&edit.current))
                    .or_else(|| h2_template_default_color(template_param)).unwrap_or([0.0, 0.0, 0.0, 1.0]);
                base.create_anim_op = Some(ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
                    parameters_block_path: fields.parameters.to_owned(),
                    parameter_name: h2_template_parameter_name(template_param),
                    parameter_type: Halo2ShaderParameterType::Color,
                    animation_type: Halo2ShaderAnimationType::Color,
                    initial_function_data: h2_constant_color_function_data(rgba[0], rgba[1], rgba[2], rgba[3], None),
                    wrapper_fields: Vec::new(),
                }));
                row = base;
            }
        return vec![row];
    }
    if let Some(row) =
        h2_template_base_parameter_row(fields, template_param, instance, names)
    {
        rows.push(row);
    }
    if h2_parameter_type(template_param) == Halo2ShaderParameterType::Bitmap {
        rows.extend(h2_template_bitmap_animation_rows(fields, 
            template_param,
            instance,
        ));
    } else if h2_flag(template_param, "flags", "animated") {
        rows.push(h2_template_value_animation_row(fields, 
            template_param,
            instance,
        ));
    }
    rows
}

pub(super) fn h2_template_base_parameter_row(
    fields: H2ShaderFields,
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    names: &TagNameIndex,
) -> Option<ShaderGridRow> {
    let label = h2_template_parameter_name(template_param);
    let parameter_type = h2_parameter_type(template_param);
    let (field_name, default_field, parameter_type_label) = match parameter_type {
        Halo2ShaderParameterType::Bitmap => ("bitmap", "default bitmap", "bitmap"),
        Halo2ShaderParameterType::Color => ("const color", "default const color", "color"),
        Halo2ShaderParameterType::Value | Halo2ShaderParameterType::Switch => ("const value", "default const value", "value"),
    };
    if parameter_type == Halo2ShaderParameterType::Bitmap && h2_flag(template_param, "flags", "hide bitmap reference") {
        return None;
    }
    let default_cell =
        h2_template_default_cell(template_param, default_field, names).or_else(|| {
            Some(ShaderGridCell {
                text: parameter_type.schema_name().to_owned(),
                color: None,
                value: None,
            })
        });
    if parameter_type == Halo2ShaderParameterType::Color
        && let Some(function) = instance.and_then(|instance| {
            h2_find_animation_by_type(instance.element, Halo2ShaderAnimationType::Color).and_then(|(anim_index, anim)| {
                let path = format!("{}[{}]/animation properties[{anim_index}]", fields.parameters,
                    instance.index
                );
                let function_struct = anim.field("function")?.as_struct()?;
                let function_path = append_field_path(&path, "function");
                h2_function_view_from_animation_property(anim, function_struct, &function_path)
            })
        }) {
            let mut row = h2_function_template_row(label, function, template_param, Halo2ShaderAnimationType::Color);
            row.default_cell = default_cell;
            row.parameter_type = Some(RowType::new(parameter_type_label, parameter_type == Halo2ShaderParameterType::Bitmap));
            return Some(row);
        }
    let parameter_value = instance.and_then(|instance| {
        instance
            .element
            .field(field_name)
            .and_then(|field| field.value())
            .map(|value| {
                (
                    format!("{}[{index}]/{}", fields.parameters,
                        escape_field_path_segment(field_name),
                        index = instance.index
                    ),
                    value,
                )
            })
    });
    // The shader's own value, else the template's default: what tool builds
    // the postprocess (and so the game) from.
    let live_value = parameter_value;
    let (value_text, color, edit) = if let Some((path, value)) = live_value {
        let formatted = format_value(names, &value, false);
        let color = color_popup_for_value(&label, &value, &formatted);
        (
            if color.is_some() {
                "color: RGB".to_owned()
            } else {
                formatted.clone()
            },
            color,
            classic_shader_row_edit(&path, field_name, &value, &formatted),
        )
    } else {
        let fallback = h2_template_default_text(template_param, default_field, names)
            .unwrap_or_default();
        // A colour row's `current` is not display text. Three things read it as
        // `r,g,b,a` floats -- the swatch this row draws, the popup it opens, and
        // the override `push_shader_override_create` builds from it -- and each of
        // them falls back to black when the parse fails. `h2_template_default_text`
        // is `format_value` of a `real_rgb_color`, which spells itself
        // "r=0.25, g=0.5, b=0.75", so every part failed to parse and "Override
        // Default" -- whose tooltip says it starts from the default -- wrote black
        // whatever the template said (the audit's WP06a-01). The animation rows
        // already build this from the parsed colour; now this one does too.
        let template_color = if parameter_type == Halo2ShaderParameterType::Color {
            h2_template_default_color(template_param).unwrap_or([0.0, 0.0, 0.0, 1.0])
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let current = if parameter_type == Halo2ShaderParameterType::Color {
            h2_color_edit_current(template_color)
        } else {
            fallback.clone()
        };
        let color = (parameter_type == Halo2ShaderParameterType::Color).then(|| {
            MaterialColorPopup::new(
                &label,
                template_color[0],
                template_color[1],
                template_color[2],
                template_color[3],
            )
            .with_alpha_available(false)
        });
        let kind = if parameter_type == Halo2ShaderParameterType::Color {
            ShaderRowEditKind::H2CreateTemplateColor {
                parameters_block_path: fields.parameters.to_owned(),
                parameter_name: label.clone(),
                parameter_type,
                field: field_name.to_owned(),
            }
        } else {
            ShaderRowEditKind::H2CreateTemplateValue {
                parameters_block_path: fields.parameters.to_owned(),
                parameter_name: label.clone(),
                parameter_type,
                field: field_name.to_owned(),
            }
        };
        (
            fallback,
            color,
            Some(ShaderRowEdit {
                path: Some(format!("{}/<{}>/{}", fields.parameters,
                    label,
                    escape_field_path_segment(field_name)
                )),
                current,
                kind,
            }),
        )
    };
    Some(ShaderGridRow {
        label,
        default_cell,
        value_cell: ShaderGridCell {
            text: value_text,
            color,
            value: None,
        },
        parameter_type: Some(RowType::new(parameter_type_label, parameter_type == Halo2ShaderParameterType::Bitmap)),
        is_overridden: instance.is_some(),
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        // The override this row stands for is the `parameters` element:
        // Clear removes it.
        template: instance.map(|instance| RowTemplate {
            revert: Some(BlockOp {
                path: fields.parameters.to_owned(),
                kind: BlockOpKind::Delete(instance.index),
            }),
            ..RowTemplate::default()
        }),
        field_reset: None,
        range_control: Default::default(),
        part: None,
    })
}

pub(super) fn h2_template_bitmap_animation_rows(
    fields: H2ShaderFields,
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
) -> Vec<ShaderGridRow> {
    let flag = |option| h2_flag(template_param, "bitmap animation flags", option);
    let is_3d = h2_template_bitmap_is_3d(template_param);
    let mut rows = Vec::new();
    if flag("scale uniform") {
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapScaleUniform,
            "scale",
        ));
    }
    if flag("scale") {
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapScaleX,
            "scale_x",
        ));
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapScaleY,
            "scale_y",
        ));
        if is_3d {
            rows.push(h2_template_animation_row(fields, 
                template_param,
                instance,
                Halo2ShaderAnimationType::BitmapScaleZ,
                "scale_z",
            ));
        }
    }
    if flag("translation") {
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapTranslationX,
            "translation_x",
        ));
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapTranslationY,
            "translation_y",
        ));
        if is_3d {
            rows.push(h2_template_animation_row(fields, 
                template_param,
                instance,
                Halo2ShaderAnimationType::BitmapTranslationZ,
                "translation_z",
            ));
        }
    }
    if flag("rotation") {
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapRotationAngle,
            "rotation",
        ));
    }
    if flag("index") {
        rows.push(h2_template_animation_row(fields, 
            template_param,
            instance,
            Halo2ShaderAnimationType::BitmapIndex,
            "index",
        ));
    }
    rows
}

pub(super) fn h2_template_value_animation_row(
    fields: H2ShaderFields,
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
) -> ShaderGridRow {
    let is_color = h2_parameter_type(template_param) == Halo2ShaderParameterType::Color;
    h2_template_animation_row(fields, 
        template_param,
        instance,
        if is_color {
            Halo2ShaderAnimationType::Color
        } else {
            Halo2ShaderAnimationType::Value
        },
        "",
    )
}

pub(super) fn h2_template_animation_row(
    fields: H2ShaderFields,
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    animation_type: Halo2ShaderAnimationType,
    suffix: &str,
) -> ShaderGridRow {
    let base = h2_template_parameter_name(template_param);
    let label = if suffix.is_empty() { base.clone() } else { format!("{base}_{suffix}") };
    // The shader's own animation property, never a postprocess overlay
    // (tool rebuilds those from it); a first edit creates the property.
    let function = instance.and_then(|instance| {
        h2_find_animation_by_type(instance.element, animation_type).and_then(|(anim_index, anim)| {
            let path = format!("{}[{}]/animation properties[{anim_index}]", fields.parameters, instance.index);
            let function_struct = anim.field("function")?.as_struct()?;
            let function_path = append_field_path(&path, "function");
            h2_function_view_from_animation_property(anim, function_struct, &function_path)
        })
    });
    let mut row = if let Some(function) = function {
        h2_function_template_row(label, function, template_param, animation_type)
    } else {
        let initial_function_data =
            h2_template_initial_function_data(template_param, animation_type);
        h2_missing_function_row(
            label,
            h2_template_animation_default_value(template_param, animation_type),
            h2_template_animation_default_color(template_param, animation_type),
            H2ShaderParamOp::EnsureAnimationProperty {
                parameters_block_path: fields.parameters.to_owned(),
                parameter_name: base,
                parameter_type: h2_parameter_type(template_param),
                animation_type,
                initial_function_data,
                wrapper_fields: Vec::new(),
            },
        )
    };
    let default_color = h2_template_animation_default_color(template_param, animation_type)
        .map(|rgba| MaterialColorPopup::new(&row.label, rgba[0], rgba[1], rgba[2], rgba[3]));
    row.default_cell = Some(match default_color {
        Some(color) => ShaderGridCell {
            text: "color: RGB".to_owned(),
            color: Some(color),
            value: None,
        },
        None => shader_default_number_cell(h2_template_animation_default_value(
            template_param,
            animation_type,
        )),
    });
    row
}

pub(super) fn h2_find_animation_by_type(
    instance: TagStruct<'_>,
    animation_type: Halo2ShaderAnimationType,
) -> Option<(usize, TagStruct<'_>)> {
    let block = instance
        .field("animation properties")
        .and_then(|field| field.as_block())?;
    block.iter().enumerate().find(|(_, animation)| {
        animation
            .read_enum_name("type")
            .and_then(|name| Halo2ShaderAnimationType::from_schema_name(&name))
            == Some(animation_type)
    })
}

pub(super) fn h2_function_template_row(
    label: String,
    function: FunctionView,
    template_param: TagStruct<'_>,
    animation_type: Halo2ShaderAnimationType,
) -> ShaderGridRow {
    if function.function.color_graph_type() != ColorGraphType::Scalar {
        if let Some(rgba) = extract_constant_color(&function.function) {
            let block_path = match function.edit.as_ref().map(|edit| &edit.data) {
                Some(FunctionDataStorage::Halo2ByteBlock(path)) => path.clone(),
                _ => String::new(),
            };
            let color = MaterialColorPopup::new(&label, rgba[0], rgba[1], rgba[2], rgba[3]);
            let mut row = ShaderGridRow {
                label,
                default_cell: Some(ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: h2_template_animation_default_color(template_param, animation_type).map(
                        |rgba| MaterialColorPopup::new("", rgba[0], rgba[1], rgba[2], rgba[3]),
                    ),
                    value: None,
                }),
                value_cell: ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(color),
                    value: None,
                },
                parameter_type: Some(RowType::plain("color")),
                is_overridden: true,
                function: None,
                edit: (!block_path.is_empty()).then(|| ShaderRowEdit {
                    path: Some(block_path.clone()),
                    current: h2_color_edit_current(rgba),
                    kind: ShaderRowEditKind::H2FunctionColor {
                        block_path,
                        legacy_data: Some(function.function.to_bytes()),
                    },
                }),
                context_menu: None,
                create_anim_op: None,
                constant_function_view: None,
                template: None,
                field_reset: None,
                range_control: Default::default(),
                part: None,
            };
            row.constant_function_view = Some(function);
            return row;
        }
        let mut row = shader_function_grid_row(label, function);
        row.default_cell =
            h2_template_animation_default_color(template_param, animation_type).map(|rgba| {
                ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(MaterialColorPopup::new(
                        "", rgba[0], rgba[1], rgba[2], rgba[3],
                    )),
                    value: None,
                }
            });
        return row;
    }

    // Only a Constant-type function becomes a numeric row: the edit writes a
    // constant, and a flat periodic (say) would lose its shape to it.
    if let Some(value) = function
        .function
        .as_constant()
        .filter(|_| function.function.function_type() == FunctionType::Constant)
    {
        let block_path = match function.edit.as_ref().map(|edit| &edit.data) {
            Some(FunctionDataStorage::Halo2ByteBlock(path)) => path.clone(),
            _ => String::new(),
        };
        let current = format_shader_float(value);
        let mut row = ShaderGridRow {
            label,
            default_cell: Some(ShaderGridCell {
                text: String::new(),
                color: None,
                value: None,
            }),
            value_cell: shader_value_cell(format!("value: {current}")),
            parameter_type: Some(RowType::plain("animated scalar")),
            is_overridden: true,
            function: None,
            edit: (!block_path.is_empty()).then(|| ShaderRowEdit {
                path: Some(block_path.clone()),
                current,
                kind: ShaderRowEditKind::H2FunctionScalar {
                    block_path,
                    legacy_data: Some(function.function.to_bytes()),
                },
            }),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        };
        row.constant_function_view = Some(function);
        return row;
    }
    // A Halo 2 function that is not a constant keeps the grid's placeholder
    // text and opens the function editor from it.
    let mut row = if function.function.as_h2().is_some() {
        ShaderGridRow {
            label,
            default_cell: None,
            value_cell: ShaderGridCell {
                text: "<function data goes here>".to_owned(),
                color: None,
                value: None,
            },
            parameter_type: Some(RowType::plain("function")),
            is_overridden: true,
            function: None,
            edit: None,
            context_menu: None,
            create_anim_op: None,
            constant_function_view: Some(function),
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        }
    } else {
        shader_function_grid_row(label, function)
    };
    row.default_cell = Some(shader_default_number_cell(h2_template_animation_default_value(
        template_param,
        animation_type,
    )));
    row
}

pub(super) fn h2_missing_function_row(
    label: String,
    default_value: f32,
    default_color: Option<[f32; 4]>,
    op: H2ShaderParamOp,
) -> ShaderGridRow {
    let edit_path = format!(
        "h2-create-function:{}:{}",
        label,
        format_shader_float(default_value)
    );
    if let Some(rgba) = default_color {
        return ShaderGridRow {
            label,
            default_cell: None,
            value_cell: ShaderGridCell {
                text: "color: RGB".to_owned(),
                color: Some(MaterialColorPopup::new(
                    "", rgba[0], rgba[1], rgba[2], rgba[3],
                )),
                value: None,
            },
            parameter_type: Some(RowType::plain("function")),
            is_overridden: false,
            function: None,
            edit: Some(ShaderRowEdit {
                path: Some(edit_path),
                current: h2_color_edit_current(rgba),
                kind: ShaderRowEditKind::H2CreateFunctionColor {
                    create_op: op.clone(),
                },
            }),
            context_menu: None,
            create_anim_op: Some(ShaderContextAction::H2ParameterOp(op)),
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        };
    }
    ShaderGridRow {
        label,
        default_cell: None,
        value_cell: ShaderGridCell {
            text: format!("value: {}", format_shader_float(default_value)),
            color: None,
            value: None,
        },
        parameter_type: Some(RowType::plain("function")),
        is_overridden: false,
        function: None,
        edit: Some(ShaderRowEdit {
            path: Some(edit_path),
            current: exact_shader_float(default_value),
            kind: ShaderRowEditKind::H2CreateFunctionScalar {
                create_op: op.clone(),
            },
        }),
        context_menu: None,
        create_anim_op: Some(ShaderContextAction::H2ParameterOp(op)),
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

pub(super) fn h2_template_animation_default_value(template_param: TagStruct<'_>, animation_type: Halo2ShaderAnimationType) -> f32 {
    match animation_type {
        Halo2ShaderAnimationType::BitmapScaleUniform | Halo2ShaderAnimationType::BitmapScaleX | Halo2ShaderAnimationType::BitmapScaleY | Halo2ShaderAnimationType::BitmapScaleZ => {
            template_param.read_real("bitmap scale").unwrap_or(1.0)
        }
        Halo2ShaderAnimationType::Value => template_param
            .read_real("default const value")
            .unwrap_or_default(),
        _ => 0.0,
    }
}

pub(super) fn h2_template_animation_default_color(
    template_param: TagStruct<'_>,
    animation_type: Halo2ShaderAnimationType,
) -> Option<[f32; 4]> {
    (animation_type == Halo2ShaderAnimationType::Color)
        .then(|| h2_template_default_color(template_param))
        .flatten()
}

pub(super) fn h2_template_initial_function_data(
    template_param: TagStruct<'_>,
    animation_type: Halo2ShaderAnimationType,
) -> Vec<u8> {
    if let Some([r, g, b, a]) = h2_template_animation_default_color(template_param, animation_type)
    {
        return h2_constant_color_function_data(r, g, b, a, None);
    }
    h2_constant_scalar_function_data(
        h2_template_animation_default_value(template_param, animation_type),
        None,
    )
}

pub(super) fn h2_template_default_color(template_param: TagStruct<'_>) -> Option<[f32; 4]> {
    let value = template_param.field("default const color")?.value()?;
    color_value_to_rgba(&value)
}

pub(in crate::app::editor::shader) fn color_value_to_rgba(value: &TagFieldData) -> Option<[f32; 4]> {
    match value {
        TagFieldData::RealRgbColor(color) => Some([color.red, color.green, color.blue, 1.0]),
        TagFieldData::RealArgbColor(color) => {
            Some([color.red, color.green, color.blue, color.alpha])
        }
        TagFieldData::RgbColor(color) => {
            let [r, g, b] = crate::core::color::unpack_rgb(color.0);
            Some([r, g, b, 1.0])
        }
        TagFieldData::ArgbColor(color) => Some(crate::core::color::unpack_argb(
            color.0,
            crate::core::color::AlphaRule::AsStored,
        )),
        _ => None,
    }
}

pub(in crate::app::editor::shader) fn h2_color_edit_current(rgba: [f32; 4]) -> String {
    crate::core::color::format_rgba_text(rgba)
}

pub(in crate::app::editor::shader) fn h2_template_parameter_name(template_param: TagStruct<'_>) -> String {
    template_param.read_string_id("name").unwrap_or_default()
}

/// Whether the flag named `option` of `element`'s flags field `field` is set,
/// found by name: false when the field or the option is missing.
pub(super) fn h2_flag(element: TagStruct<'_>, field: &str, option: &str) -> bool {
    element
        .field(field)
        .and_then(|field| field.flag(option))
        .is_some_and(|flag| flag.is_set())
}

/// Whether a template parameter's bitmap is anything but 2D (3D or a cube
/// map), which adds the z rows: `bitmap type` read by name.
pub(super) fn h2_template_bitmap_is_3d(template_param: TagStruct<'_>) -> bool {
    template_param
        .field("bitmap type")
        .is_some_and(|field| field.enum_option().is_some() && !field.enum_is("2D"))
}

pub(super) fn h2_template_default_cell(
    template_param: TagStruct<'_>,
    field_name: &str,
    names: &TagNameIndex,
) -> Option<ShaderGridCell> {
    let value = template_param.field(field_name)?.value()?;
    let formatted = trim_formatted_value(&format_value(names, &value, false));
    let color = color_popup_for_value(
        &h2_template_parameter_name(template_param),
        &value,
        &formatted,
    );
    Some(ShaderGridCell {
        text: if color.is_some() {
            "color: RGB".to_owned()
        } else if field_name == "default const value" {
            format!("value: {formatted}")
        } else {
            formatted
        },
        color,
        value: match value {
            TagFieldData::Real(number) => Some(number),
            _ => None,
        },
    })
}

pub(super) fn h2_template_default_text(
    template_param: TagStruct<'_>,
    field_name: &str,
    names: &TagNameIndex,
) -> Option<String> {
    let value = template_param.field(field_name)?.value()?;
    Some(trim_formatted_value(&format_value(names, &value, false)))
}
