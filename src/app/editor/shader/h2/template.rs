//! Halo 2 template rows: the template's parameters, their animations, functions and defaults.

use super::*;

pub(super) fn h2_unused_parameters(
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
    let Some(parameters) = root.field("parameters").and_then(|field| field.as_block()) else {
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
            if let Some(row) = h2_compact_parameter_row(parameter, index, names) {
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
                        &format!("parameters[{index}]/animation properties[{animation_index}]"),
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
                    path: "parameters".to_owned(),
                    kind: BlockOpKind::Delete(index),
                },
            })
        })
        .collect()
}

pub(super) fn h2_template_parameter_sections(
    shader_root: TagStruct<'_>,
    template_root: TagStruct<'_>,
    names: &TagNameIndex,
) -> Vec<ShaderEditorSection> {
    let mut sections = Vec::new();
    let instances = h2_shader_parameter_instances(shader_root);
    let postprocess = H2PostprocessBindings::from_root(shader_root);
    let Some(categories) = template_root
        .field("categories")
        .and_then(|field| field.as_block())
    else {
        return sections;
    };
    // Postprocess slots use the flattened template order, even though the UI
    // now keeps each category separate. Never restart this index per section.
    let mut template_index = 0usize;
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
            rows.extend(h2_template_parameter_display_rows(
                template_param,
                instance,
                &postprocess,
                template_index,
                names,
            ));
            template_index += 1;
        }
        h2_push_section(&mut sections, &title, rows);
    }
    sections
}

pub(super) fn h2_shader_parameter_instances(root: TagStruct<'_>) -> Vec<H2ParameterInstance<'_>> {
    let Some(block) = root.field("parameters").and_then(|field| field.as_block()) else {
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
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
    names: &TagNameIndex,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    if matches!(h2_template_parameter_type_index(template_param), 1 | 3)
        && h2_template_flags(template_param) & 1 != 0
    {
        // Scalar animation data is the effective parameter value. Keep that
        // row's backing and value, presented under the template parameter name.
        let row = h2_template_value_animation_row(template_param, instance, postprocess, template_index);
        // As for a colour below: with no function to show, an instance's own
        // `const value` is what the shader holds, so show and clear that,
        // offering the animation as the row's f()+.
        if row.function.is_none() && row.constant_function_view.is_none()
            && let Some(mut base) = h2_template_base_parameter_row(template_param, instance, postprocess, template_index, names)
            && base.edit.as_ref().is_some_and(|edit| !matches!(edit.kind, ShaderRowEditKind::H2CreateTemplateValue { .. }))
        {
            let value = base.edit.as_ref().and_then(|edit| edit.current.trim().parse::<f32>().ok())
                .unwrap_or_else(|| h2_template_animation_default_value(template_param, 11));
            base.create_anim_op = Some(ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: h2_template_parameter_name(template_param),
                parameter_type_index: h2_template_parameter_type_index(template_param),
                animation_type_index: 11,
                initial_function_data: h2_constant_scalar_function_data(value, None),
                wrapper_fields: Vec::new(),
            }));
            return vec![base];
        }
        return vec![row];
    }
    if h2_template_parameter_type_index(template_param) == 2
        && h2_template_flags(template_param) & 1 != 0
    {
        // A color parameter's tint is its animated value, not an additional
        // parameter. Present one canonical row, keeping live function backing.
        let mut row = h2_template_value_animation_row(template_param, instance, postprocess, template_index);
        if row.function.is_none() && row.constant_function_view.is_none()
            && let Some(mut base) = h2_template_base_parameter_row(template_param, instance, postprocess, template_index, names)
                && base.edit.as_ref().is_some_and(|edit| matches!(edit.kind, ShaderRowEditKind::ColorField { .. }))
            {
                let rgba = base.edit.as_ref().and_then(|edit| parse_shader_rgba(&edit.current))
                    .or_else(|| h2_template_default_color(template_param)).unwrap_or([0.0, 0.0, 0.0, 1.0]);
                base.create_anim_op = Some(ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
                    parameters_block_path: "parameters".to_owned(),
                    parameter_name: h2_template_parameter_name(template_param),
                    parameter_type_index: 2,
                    animation_type_index: 12,
                    initial_function_data: h2_constant_color_function_data(rgba[0], rgba[1], rgba[2], rgba[3], None),
                    wrapper_fields: Vec::new(),
                }));
                row = base;
            }
        return vec![row];
    }
    if let Some(row) =
        h2_template_base_parameter_row(template_param, instance, postprocess, template_index, names)
    {
        rows.push(row);
    }
    if h2_template_parameter_type_index(template_param) == 0 {
        rows.extend(h2_template_bitmap_animation_rows(
            template_param,
            instance,
            postprocess,
            template_index,
        ));
    } else if h2_template_flags(template_param) & 1 != 0 {
        rows.push(h2_template_value_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
        ));
    }
    rows
}

pub(super) fn h2_template_base_parameter_row(
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
    names: &TagNameIndex,
) -> Option<ShaderGridRow> {
    let label = h2_template_parameter_name(template_param);
    let parameter_type = h2_template_parameter_type_index(template_param);
    let (field_name, default_field, parameter_type_label) = match parameter_type {
        0 => ("bitmap", "default bitmap", "bitmap"),
        2 => ("const color", "default const color", "color"),
        1 | 3 => ("const value", "default const value", "value"),
        _ => ("const value", "default const value", "value"),
    };
    if parameter_type == 0 && h2_template_flags(template_param) & 2 != 0 {
        return None;
    }
    let default_cell =
        h2_template_default_cell(template_param, default_field, names).or_else(|| {
            Some(ShaderGridCell {
                text: h2_parameter_type_label(parameter_type).to_owned(),
                color: None,
            })
        });
    if parameter_type == 2
        && let Some(function) = instance.and_then(|instance| {
            h2_find_animation_by_type(instance.element, Halo2ShaderAnimationType::Color).and_then(|(anim_index, anim)| {
                let path = format!(
                    "parameters[{}]/animation properties[{anim_index}]",
                    instance.index
                );
                let function_struct = anim.field("function")?.as_struct()?;
                let function_path = append_field_path(&path, "function");
                h2_function_view_from_animation_property(anim, function_struct, &function_path)
            })
        }) {
            let mut row = h2_function_template_row(label, function, template_param, 12);
            row.default_cell = default_cell;
            row.parameter_type = Some(parameter_type_label.to_owned());
            return Some(row);
        }
    let postprocess_value = match parameter_type {
        1 | 3 => postprocess.value(template_index).and_then(|live| {
            live.element
                .field("value")
                .and_then(|field| field.value())
                .map(|value| (live.path("value"), value))
        }),
        2 => postprocess.color(template_index).and_then(|live| {
            live.element
                .field("color")
                .and_then(|field| field.value())
                .map(|value| (live.path("color"), value))
        }),
        _ => None,
    };
    let parameter_value = instance.and_then(|instance| {
        instance
            .element
            .field(field_name)
            .and_then(|field| field.value())
            .map(|value| {
                (
                    format!(
                        "parameters[{index}]/{}",
                        escape_field_path_segment(field_name),
                        index = instance.index
                    ),
                    value,
                )
            })
    });
    let live_value = postprocess_value.or(parameter_value);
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
        let template_color = if parameter_type == 2 {
            h2_template_default_color(template_param).unwrap_or([0.0, 0.0, 0.0, 1.0])
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let current = if parameter_type == 2 {
            h2_color_edit_current(template_color)
        } else {
            fallback.clone()
        };
        let color = (parameter_type == 2).then(|| {
            MaterialColorPopup::new(
                &label,
                template_color[0],
                template_color[1],
                template_color[2],
                template_color[3],
            )
            .with_alpha_available(false)
        });
        let kind = if parameter_type == 2 {
            ShaderRowEditKind::H2CreateTemplateColor {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: label.clone(),
                parameter_type_index: parameter_type,
                field: field_name.to_owned(),
            }
        } else {
            ShaderRowEditKind::H2CreateTemplateValue {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: label.clone(),
                parameter_type_index: parameter_type,
                field: field_name.to_owned(),
            }
        };
        (
            fallback,
            color,
            Some(ShaderRowEdit {
                path: format!(
                    "parameters/<{}>/{}",
                    label,
                    escape_field_path_segment(field_name)
                ),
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
        },
        parameter_type: Some(parameter_type_label.to_owned()),
        is_overridden: instance.is_some(),
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        // The override this row stands for is the `parameters` element, even
        // when the value it shows and edits is a postprocess slot. Clear must
        // remove that element; deriving the delete from a postprocess path
        // would remove a slot instead, and every later slot would then be read
        // by its neighbour's parameter.
        template: instance.map(|instance| RowTemplate {
            revert: Some(BlockOp {
                path: "parameters".to_owned(),
                kind: BlockOpKind::Delete(instance.index),
            }),
            ..RowTemplate::default()
        }),
        inert: None,
    })
}

pub(super) fn h2_template_bitmap_animation_rows(
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
) -> Vec<ShaderGridRow> {
    let flags = h2_template_bitmap_animation_flags(template_param);
    let is_3d = h2_template_bitmap_type_index(template_param) != 0;
    let mut rows = Vec::new();
    if flags & (1 << 0) != 0 {
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapScaleUniform,
            "scale",
        ));
    }
    if flags & (1 << 1) != 0 {
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapScaleX,
            "scale_x",
        ));
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapScaleY,
            "scale_y",
        ));
        if is_3d {
            rows.push(h2_template_animation_row(
                template_param,
                instance,
                postprocess,
                template_index,
                Halo2ShaderAnimationType::BitmapScaleZ,
                "scale_z",
            ));
        }
    }
    if flags & (1 << 2) != 0 {
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapTranslationX,
            "translation_x",
        ));
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapTranslationY,
            "translation_y",
        ));
        if is_3d {
            rows.push(h2_template_animation_row(
                template_param,
                instance,
                postprocess,
                template_index,
                Halo2ShaderAnimationType::BitmapTranslationZ,
                "translation_z",
            ));
        }
    }
    if flags & (1 << 3) != 0 {
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapRotationAngle,
            "rotation",
        ));
    }
    if flags & (1 << 4) != 0 {
        rows.push(h2_template_animation_row(
            template_param,
            instance,
            postprocess,
            template_index,
            Halo2ShaderAnimationType::BitmapIndex,
            "index",
        ));
    }
    rows
}

pub(super) fn h2_template_value_animation_row(
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
) -> ShaderGridRow {
    let is_color = h2_template_parameter_type_index(template_param) == 2;
    h2_template_animation_row(
        template_param,
        instance,
        postprocess,
        template_index,
        if is_color {
            Halo2ShaderAnimationType::Color
        } else {
            Halo2ShaderAnimationType::Value
        },
        "",
    )
}

pub(super) fn h2_template_animation_row(
    template_param: TagStruct<'_>,
    instance: Option<&H2ParameterInstance<'_>>,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
    animation_type: Halo2ShaderAnimationType,
    suffix: &str,
) -> ShaderGridRow {
    // The row helpers below still take the stored index.
    let animation_type_index = animation_type as i32;
    let base = h2_template_parameter_name(template_param);
    let label = if suffix.is_empty() { base.clone() } else { format!("{base}_{suffix}") };
    let function = postprocess
        .function(template_index, animation_type)
        .or_else(|| {
            instance.and_then(|instance| {
                h2_find_animation_by_type(instance.element, animation_type).and_then(
                    |(anim_index, anim)| {
                        let path = format!(
                            "parameters[{}]/animation properties[{anim_index}]",
                            instance.index
                        );
                        let function_struct = anim.field("function")?.as_struct()?;
                        let function_path = append_field_path(&path, "function");
                        h2_function_view_from_animation_property(
                            anim,
                            function_struct,
                            &function_path,
                        )
                    },
                )
            })
        });
    let mut row = if let Some(function) = function {
        h2_function_template_row(label, function, template_param, animation_type_index)
    } else if let Some(row) =
        h2_postprocess_constant_animation_row(&label, postprocess, template_index, animation_type)
    {
        row
    } else {
        let initial_function_data =
            h2_template_initial_function_data(template_param, animation_type_index);
        h2_missing_function_row(
            label,
            h2_template_animation_default_value(template_param, animation_type_index),
            h2_template_animation_default_color(template_param, animation_type_index),
            H2ShaderParamOp::EnsureAnimationProperty {
                parameters_block_path: "parameters".to_owned(),
                parameter_name: base,
                parameter_type_index: h2_template_parameter_type_index(template_param),
                animation_type_index,
                initial_function_data,
                wrapper_fields: Vec::new(),
            },
        )
    };
    let default_color = h2_template_animation_default_color(template_param, animation_type_index)
        .map(|rgba| MaterialColorPopup::new(&row.label, rgba[0], rgba[1], rgba[2], rgba[3]));
    row.default_cell = Some(ShaderGridCell {
        text: if default_color.is_some() {
            "color: RGB".to_owned()
        } else {
            format!(
                "value: {}",
                format_shader_float(h2_template_animation_default_value(
                    template_param,
                    animation_type_index
                ))
            )
        },
        color: default_color,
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
    animation_type: i32,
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
                }),
                value_cell: ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(color),
                },
                parameter_type: Some("color".to_owned()),
                is_overridden: true,
                function: None,
                edit: (!block_path.is_empty()).then(|| ShaderRowEdit {
                    path: block_path.clone(),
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
                inert: None,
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
            }),
            value_cell: shader_value_cell(format!("value: {current}")),
            parameter_type: Some("animated scalar".to_owned()),
            is_overridden: true,
            function: None,
            edit: (!block_path.is_empty()).then(|| ShaderRowEdit {
                path: block_path.clone(),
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
            inert: None,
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
            },
            parameter_type: Some("function".to_owned()),
            is_overridden: true,
            function: None,
            edit: None,
            context_menu: None,
            create_anim_op: None,
            constant_function_view: Some(function),
            template: None,
            inert: None,
        }
    } else {
        shader_function_grid_row(label, function)
    };
    row.default_cell = Some(ShaderGridCell {
        text: format!(
            "value: {}",
            format_shader_float(h2_template_animation_default_value(
                template_param,
                animation_type
            ))
        ),
        color: None,
    });
    row
}

pub(super) fn h2_postprocess_constant_animation_row(
    label: &str,
    postprocess: &H2PostprocessBindings<'_>,
    template_index: usize,
    animation_type: Halo2ShaderAnimationType,
) -> Option<ShaderGridRow> {
    let (live, field_name, parameter_type) = match animation_type {
        Halo2ShaderAnimationType::Value => (postprocess.value(template_index)?, "value", "value"),
        Halo2ShaderAnimationType::Color => (postprocess.color(template_index)?, "color", "color"),
        _ => (
            postprocess
                .bitmap_transform(template_index, animation_type)
                .or_else(|| {
                    (animation_type == Halo2ShaderAnimationType::BitmapScaleUniform)
                        .then(|| postprocess.value(template_index))
                        .flatten()
                })?,
            "value",
            "value",
        ),
    };
    let field = live.element.field(field_name)?;
    let value = field.value()?;
    let formatted = format_value(&TagNameIndex::default(), &value, false);
    let color = color_popup_for_value(label, &value, &formatted);
    let path = live.path(field_name);
    let edit = classic_shader_row_edit(&path, field_name, &value, &formatted);
    Some(ShaderGridRow {
        label: label.to_owned(),
        default_cell: None,
        value_cell: ShaderGridCell {
            text: if color.is_some() {
                "color: RGB".to_owned()
            } else {
                format!("value: {}", trim_formatted_value(&formatted))
            },
            color,
        },
        parameter_type: Some(parameter_type.to_owned()),
        is_overridden: false,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        inert: None,
    })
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
            },
            parameter_type: Some("function".to_owned()),
            is_overridden: false,
            function: None,
            edit: Some(ShaderRowEdit {
                path: edit_path,
                current: h2_color_edit_current(rgba),
                kind: ShaderRowEditKind::H2CreateFunctionColor {
                    create_op: op.clone(),
                },
            }),
            context_menu: None,
            create_anim_op: Some(ShaderContextAction::H2ParameterOp(op)),
            constant_function_view: None,
            template: None,
            inert: None,
        };
    }
    ShaderGridRow {
        label,
        default_cell: None,
        value_cell: ShaderGridCell {
            text: format!("value: {}", format_shader_float(default_value)),
            color: None,
        },
        parameter_type: Some("function".to_owned()),
        is_overridden: false,
        function: None,
        edit: Some(ShaderRowEdit {
            path: edit_path,
            current: exact_shader_float(default_value),
            kind: ShaderRowEditKind::H2CreateFunctionScalar {
                create_op: op.clone(),
            },
        }),
        context_menu: None,
        create_anim_op: Some(ShaderContextAction::H2ParameterOp(op)),
        constant_function_view: None,
        template: None,
        inert: None,
    }
}

pub(super) fn h2_template_animation_default_value(template_param: TagStruct<'_>, animation_type: i32) -> f32 {
    match animation_type {
        0..=3 => template_param.read_real("bitmap scale").unwrap_or(1.0),
        11 => template_param
            .read_real("default const value")
            .unwrap_or_default(),
        _ => 0.0,
    }
}

pub(super) fn h2_template_animation_default_color(
    template_param: TagStruct<'_>,
    animation_type: i32,
) -> Option<[f32; 4]> {
    (animation_type == 12)
        .then(|| h2_template_default_color(template_param))
        .flatten()
}

pub(super) fn h2_template_initial_function_data(
    template_param: TagStruct<'_>,
    animation_type: i32,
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

pub(super) fn h2_template_parameter_type_index(template_param: TagStruct<'_>) -> i32 {
    template_param
        .read_int_any("type")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or_default()
}

pub(super) fn h2_template_flags(template_param: TagStruct<'_>) -> u32 {
    template_param
        .read_int_any("flags")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_default()
}

pub(super) fn h2_template_bitmap_animation_flags(template_param: TagStruct<'_>) -> u32 {
    template_param
        .read_int_any("bitmap animation flags")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_default()
}

pub(super) fn h2_template_bitmap_type_index(template_param: TagStruct<'_>) -> i32 {
    template_param
        .read_int_any("bitmap type")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or_default()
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
