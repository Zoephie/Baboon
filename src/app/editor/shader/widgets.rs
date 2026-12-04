//! Shader grid, category, cell, and thumbnail rendering.
//! It owns shader-specific models, edits, and presentation helpers; generic field editing, and the commands that apply edits, belong elsewhere.

use super::*;

fn draw_shader_section(
    ui: &mut Ui,
    title: &str,
    key: impl std::hash::Hash + std::fmt::Debug,
    edit: &mut FieldEditContext<'_>,
    contents: impl FnOnce(&mut Ui, &mut FieldEditContext<'_>),
) {
    draw_foundation_clipped_shader_header(
        ui,
        title.to_owned(),
        ("shader_section", edit.view_scope, edit.tag_key, key),
        |ui| contents(ui, edit),
    );
}

/// Horizontal scrolling covers both the column header and vertically scrolling body.
pub(in crate::app) fn draw_shader_scroll_area(
    ui: &mut Ui,
    scope: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnOnce(&mut Ui),
) {
    let height = ui.available_height().max(0.0);
    ScrollArea::horizontal()
        .id_salt(("shader_horizontal", &scope))
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(SHADER_GRID_MIN_WIDTH);
            // The Simplified grid has no column header.
            let simplified = shader_grid_simplified(ui);
            let header_height = if simplified { 0.0 } else { TABLE_HEADER_HEIGHT };
            let header = ui.allocate_exact_size(Vec2::new(shader_grid_width(ui), header_height), Sense::hover()).0;
            let body = ScrollArea::vertical()
                .id_salt(("shader_vertical", &scope))
                .max_height(ui.available_height().max(0.0))
                .auto_shrink([false, false])
                .show(ui, contents);
            // Use the body's viewport after scrollbar space is accounted for,
            // so responsive header/body splitters stay in the same columns.
            let mut header_ui = ui.new_child(egui::UiBuilder::new()
                .id_salt(("shader_columns_header", &scope))
                .max_rect(egui::Rect::from_min_size(header.min,
                    Vec2::new(body.inner_rect.width().max(SHADER_GRID_MIN_WIDTH), header.height()))));
            if !simplified {
                draw_shader_columns_header(&mut header_ui);
            }
        });
}

/// A shader's grid at its full height under its column header, for a view
/// that scrolls it itself (the Material Editor's card), at that view's width.
pub(in crate::app) fn draw_shader_unscrolled(
    ui: &mut Ui,
    scope: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnOnce(&mut Ui),
) {
    let simplified = shader_grid_simplified(ui);
    let header_height = if simplified { 0.0 } else { TABLE_HEADER_HEIGHT };
    let header = ui.allocate_exact_size(Vec2::new(shader_grid_width(ui), header_height), Sense::hover()).0;
    let width = ui.available_width();
    ui.scope(contents);
    if simplified {
        return;
    }
    let mut header_ui = ui.new_child(egui::UiBuilder::new()
        .id_salt(("shader_columns_header", &scope))
        .max_rect(egui::Rect::from_min_size(header.min, Vec2::new(width, header.height()))));
    draw_shader_columns_header(&mut header_ui);
}

pub(in crate::app) fn draw_shader_editor_model(
    ui: &mut Ui,
    model: &ShaderEditorModel,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
    expert_mode: bool,
) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.set_width(shader_grid_width(ui));
    set_shader_grid_template_strip(ui.ctx(), model.has_template_marks());
    for row in &model.top_rows {
        draw_shader_grid_row(ui, row, 0, color_popup, function_popup, edit);
    }
    // MATERIAL section only for material-bearing shader types (Guerilla
    // vtable+0x70 gate). Effect-style shaders have no global material type.
    if model.has_material_row && !model.materials.is_empty() {
        draw_shader_section(ui, "MATERIAL", "material", edit, |ui, edit| {
            for material in &model.materials {
                let material_row = ShaderGridRow {
                    label: material.label.clone(),
                    default_cell: Some(ShaderGridCell {
                        text: material.inherited.clone().unwrap_or_else(|| "default_material".to_owned()),
                        value_kind: "default",
                        color: None,
                    }),
                    value_cell: ShaderGridCell {
                        text: material.value.clone(),
                        value_kind: "value",
                        color: None,
                    },
                    parameter_type: Some("string id".to_owned()),
                    is_overridden: true,
                    function: None,
                    edit: Some(ShaderRowEdit {
                        path: material.edit_path.clone(),
                        current: material.value.clone(),
                        kind: ShaderRowEditKind::StringId,
                    }),
                    context_menu: None,
                    create_anim_op: None,
                    constant_function_view: None,
                    template: material.inherited.is_some().then(|| RowTemplate { supplies: true, ..RowTemplate::default() }),
                };
                draw_shader_grid_row(ui, &material_row, 0, color_popup, function_popup, edit);
            }
        });
    }

    if !model.definition_path.is_empty() {
        let definition_row = ShaderGridRow {
            label: "definition".to_owned(),
            default_cell: None,
            value_cell: ShaderGridCell {
                text: format!("{}.render_method_definition", model.definition_path),
                value_kind: "value",
                color: None,
            },
            parameter_type: Some("tag reference".to_owned()),
            is_overridden: true,
            function: None,
            edit: structural_reference_edit(
                expert_mode,
                &model.definition_edit_path,
                &model.definition_path,
                *b"rmdf",
                "render_method_definition",
            ),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
        };
        draw_shader_grid_row(ui, &definition_row, 0, color_popup, function_popup, edit);
    }

    if let Some(template_path) = model.shader_template_path.as_deref() {
        let template_row = ShaderGridRow {
            label: "shader template".to_owned(),
            default_cell: None,
            value_cell: ShaderGridCell {
                text: format!("{template_path}.render_method_template"),
                value_kind: "value",
                color: None,
            },
            parameter_type: Some("tag reference".to_owned()),
            is_overridden: true,
            function: None,
            edit: structural_reference_edit(
                expert_mode,
                &model.shader_template_edit_path,
                template_path,
                *b"rmt2",
                "render_method_template",
            ),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
        };
        draw_shader_grid_row(ui, &template_row, 0, color_popup, function_popup, edit);
    }

    if !model.template_rows.is_empty() {
        draw_shader_section(ui, "TEMPLATE", "template", edit, |ui, edit| {
            for row in &model.template_rows {
                draw_shader_grid_row(ui, row, 0, color_popup, function_popup, edit);
            }
            if let Some(note) = model.template_note {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(note).color(unused_value_text()).size(11.5));
                });
                ui.add_space(4.0);
            }
        });
    }

    if !model.categories.is_empty() {
        draw_shader_section(ui, "CATEGORIES", "categories", edit, |ui, edit| {
            for category in &model.categories {
                draw_shader_category_row(ui, category, edit);
            }
        });
    }

    for (section_index, section) in model.sections.iter().enumerate() {
        draw_shader_section(
            ui,
            &section.title,
            ("parameters", section_index),
            edit,
            |ui, edit| {
                // Scoped per section: every row's widget ids key off its label, and
                // labels repeat across sections — every section has a
                // "selected option" row, and two rmops are free to declare the same
                // parameter name. Without this scope those rows share egui ids and
                // their hover/drag state cross-wires (the debug build paints the
                // "first use of widget ID" clash warning right on the grid).
                ui.push_id(("shader_section", section_index), |ui| {
                    if !section.option_name.is_empty() {
                        let option_row = ShaderGridRow {
                            label: "selected option".to_owned(),
                            default_cell: None,
                            value_cell: ShaderGridCell {
                                text: section.option_name.clone(),
                                value_kind: "value",
                                color: None,
                            },
                            parameter_type: Some("option".to_owned()),
                            is_overridden: true,
                            function: None,
                            edit: None,
                            context_menu: None,
                            create_anim_op: None,
                            constant_function_view: None,
                            template: None,
                        };
                        draw_shader_grid_row(ui, &option_row, 0, color_popup, function_popup, edit);
                    }
                    for row in &section.rows {
                        draw_shader_grid_row(ui, row, 0, color_popup, function_popup, edit);
                    }
                    for (parameter_index, parameter) in model
                        .unused_parameters
                        .iter()
                        .enumerate()
                        .filter(|(_, parameter)| {
                            parameter.category.as_ref() == Some(&section.title)
                        })
                    {
                        for (row_index, row) in parameter.rows.iter().enumerate() {
                            ui.push_id(("unused_parameter", parameter_index, row_index), |ui| {
                                draw_unused_shader_grid_row(
                                    ui,
                                    row,
                                    color_popup,
                                    function_popup,
                                    edit,
                                    &parameter.delete,
                                );
                            });
                        }
                    }
                });
            },
        );
    }

    if model
        .unused_parameters
        .iter()
        .any(|parameter| parameter.category.is_none())
    {
        draw_shader_section(
            ui,
            "UNUSED PARAMETERS",
            "unused_parameters",
            edit,
            |ui, edit| {
                for (parameter_index, parameter) in model
                    .unused_parameters
                    .iter()
                    .enumerate()
                    .filter(|(_, parameter)| parameter.category.is_none())
                {
                    for (row_index, row) in parameter.rows.iter().enumerate() {
                        ui.push_id(("unused_parameter", parameter_index, row_index), |ui| {
                            draw_unused_shader_grid_row(
                                ui,
                                row,
                                color_popup,
                                function_popup,
                                edit,
                                &parameter.delete,
                            );
                        });
                    }
                }
            },
        );
    }

    if !model.atmosphere_flags.options.is_empty()
        || !model.custom_fog_setting_index.label.is_empty()
    {
        draw_shader_section(
            ui,
            "ATMOSPHERE PROPERTIES",
            "atmosphere",
            edit,
            |ui, edit| {
                if !model.atmosphere_flags.options.is_empty() {
                    draw_shader_flags_row(ui, &model.atmosphere_flags, edit);
                }
                if !model.custom_fog_setting_index.label.is_empty() {
                    draw_shader_grid_row(
                        ui,
                        &model.custom_fog_setting_index,
                        0,
                        color_popup,
                        function_popup,
                        edit,
                    );
                }
            },
        );
    }

    if !model.sort_layer.label.is_empty() {
        draw_shader_section(ui, "SORTING PROPERTIES", "sorting", edit, |ui, edit| {
            draw_shader_grid_row(ui, &model.sort_layer, 0, color_popup, function_popup, edit);
        });
    }
}

pub(in crate::app) fn draw_shader_category_row(
    ui: &mut Ui,
    category: &ShaderEditorCategory,
    edit: &mut FieldEditContext<'_>,
) {
    let available = shader_grid_width(ui);
    let label_width = shader_label_width(ui);
    let default_width = shader_default_width(ui);
    let value_width = (available - label_width - default_width - 12.0 - SHADER_ROW_RIGHT_PADDING).max(40.0);
    let height = shader_row_height(BUTTON_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());
    let row_fill = Color32::TRANSPARENT;
    ui.painter().rect_filled(rect, 0.0, row_fill);
    shader_row_separator(ui, rect);
    let label_rect = egui::Rect::from_min_size(
        rect.left_top() + Vec2::new(4.0, 0.0),
        Vec2::new(label_width, height - SHADER_ROW_BORDER_WIDTH),
    );
    ui.painter().text(
        label_rect.right_center() - Vec2::new(6.0, 0.0),
        Align2::RIGHT_CENTER,
        truncate_for_cell(&category.name, label_width - 12.0),
        FontId::proportional(12.5),
        material_text(),
    );

    let default_rect = egui::Rect::from_min_size(
        label_rect.right_top() + Vec2::new(2.0, 4.0),
        Vec2::new(default_width, shader_row_inner_height(height)),
    );
    let default_text = category
        .options
        .get(category.default_option)
        .cloned()
        .unwrap_or_else(|| "NONE".to_owned());
    let default_cell = ShaderGridCell {
        text: default_text.clone(),
        value_kind: "default",
        color: None,
    };
    let simplified = shader_grid_simplified(ui);
    let unset = category.can_unset && category.selected == -1;
    if !simplified {
        let mut no_color_popup = None;
        draw_shader_grid_cell(
            ui,
            default_rect,
            Some(&default_cell),
            &format!("category_default:{}", category.name),
            &mut no_color_popup,
        );
    }
    // Classic marks the Default cell; Simplified the strip left of the
    // option, while the category takes the template's or it locks it.
    let mark = category.template.as_ref().filter(|mark| !simplified || mark.locked || unset);
    draw_template_mark(ui, default_rect, mark, ("category", category.index));
    draw_lock_toggle(ui, label_rect, category.template.as_ref(), edit, &category.name);

    let locked = category.template.as_ref().is_some_and(|template| template.locked);
    // Clear hands the category back to the template (or the first option).
    let clearable = category.can_unset && !unset && edit.editable && category.edit_path.is_some();
    let combo_width = if clearable { value_width - 28.0 } else { value_width };
    let combo_rect = egui::Rect::from_min_size(
        default_rect.right_top() + Vec2::new(6.0, 0.0),
        Vec2::new(combo_width, shader_row_inner_height(height)),
    );
    let selected_index = category.selected_option();
    let editable = edit.editable && category.edit_path.is_some() && !locked;
    if simplified && !unset {
        let hover = if category.template.as_ref().is_some_and(|mark| mark.supplies) {
            format!("Default (from template): {default_text}")
        } else {
            format!("Default: {default_text}")
        };
        ui.interact(combo_rect, ui.make_persistent_id(("shader_category_default_hover", category.index)), Sense::hover())
            .on_hover_text(hover);
    }
    // Classic asks for Override Default first; Simplified shows the option
    // it builds with, dimmed, ready to change.
    if unset && !simplified {
        shader_cell_scope(ui, combo_rect, |ui| {
            if editable {
                let response = ui
                    .add(egui::Button::new("Override Default").min_size(Vec2::new(0.0, BUTTON_HEIGHT)))
                    .on_hover_text("Choose an option for this shader, starting from the default");
                if response.clicked()
                    && let Some(path) = category.edit_path.as_ref()
                {
                    edit.pending.push(PendingFieldEdit {
                        path: path.clone(),
                        input: category.default_option.to_string(),
                    });
                }
            } else {
                ui.label(RichText::new(&default_text).color(material_muted_text()));
            }
        });
    } else {
        let selected_text = category
            .options
            .get(selected_index)
            .cloned()
            .unwrap_or_else(|| "NONE".to_owned());
        shader_cell_scope(ui, combo_rect, |ui| {
            if unset {
                ui.multiply_opacity(SHADER_DEFAULT_OPACITY);
            }
            ui.add_enabled_ui(editable, |ui| {
                let combo = crate::app::ui_kit::ValueComboBox::from_id_salt((
                    edit.view_scope,
                    edit.tag_key,
                    "shader_category",
                    category.index,
                ))
                .selected_text(selected_text)
                .width(combo_width);
                let options = |ui: &mut crate::app::ui_kit::ValueComboUi<'_>| {
                        for (index, option) in category.options.iter().enumerate() {
                            let selected = index == selected_index;
                            if ui.selectable_label(selected, option).clicked() {
                                if let Some(path) = category.edit_path.as_ref() {
                                    edit.pending.push(PendingFieldEdit {
                                        path: path.clone(),
                                        input: index.to_string(),
                                    });
                                }
                            }
                        }
                };
                // An unset category shows the option it builds with, dimmed:
                // picking from its list gives the shader its own, but a turn of
                // the wheel over it -- the page being scrolled past -- must not.
                let wheel_delta = if unset {
                    combo_box_sized(ui, combo, options);
                    None
                } else {
                    combo_box_with_scroll(ui, combo, options).1
                };
                if let Some(delta) = wheel_delta
                    && let Some(next) =
                        combo_scroll_next_index(selected_index, category.options.len(), delta)
                    && let Some(path) = category.edit_path.as_ref()
                {
                    edit.pending.push(PendingFieldEdit {
                        path: path.clone(),
                        input: next.to_string(),
                    });
                }
            });
        });
    }
    if clearable && let Some(path) = category.edit_path.as_ref() {
        let clear_rect = egui::Rect::from_min_size(
            egui::pos2(combo_rect.right() + 4.0, combo_rect.top()),
            Vec2::splat(24.0),
        );
        if shader_action_button(ui, clear_rect, ("shader_category_clear", category.index), ButtonIcon::Clear, "", true)
            .on_hover_text(if category.template.as_ref().is_some_and(|template| template.supplies || template.locked) {
                "Unset: take the template's option"
            } else {
                "Unset: build with the first option"
            })
            .clicked()
        {
            edit.pending.push(PendingFieldEdit { path: path.clone(), input: "-1".to_owned() });
        }
    }

    if category.edit_path.is_none() || !edit.editable {
        ui.painter().text(
            combo_rect.right_center() + Vec2::new(8.0, 0.0),
            Align2::LEFT_CENTER,
            if edit.editable {
                "missing option slot"
            } else {
                "read-only"
            },
            FontId::proportional(11.0),
            material_muted_text(),
        );
    }
}

pub(in crate::app) fn draw_material_template_summary(
    ui: &mut Ui,
    tag: &TagFile,
    names: &TagNameIndex,
    color_popup: &mut Option<MaterialColorPopup>,
) {
    let mut references = Vec::new();
    collect_shader_template_references(tag.root(), names, 0, &mut references);
    if references.is_empty() {
        return;
    }

    draw_shader_grid_section_header(ui, "SHADER TEMPLATE");
    let mut seen = HashSet::new();
    let mut no_function_popup = None;
    for (label, value) in references {
        if !seen.insert(format!("{label}:{value}")) {
            continue;
        }
        let cell = ShaderGridCell {
            text: value,
            value_kind: "value",
            color: None,
        };
        let row = ShaderGridRow {
            label,
            default_cell: None,
            value_cell: cell,
            parameter_type: Some("tag reference".to_owned()),
            is_overridden: true,
            function: None,
            edit: None,
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
        };
        draw_shader_grid_row_readonly(ui, &row, 0, color_popup, &mut no_function_popup);
    }
}

pub(in crate::app) fn collect_shader_template_references(
    tag_struct: TagStruct<'_>,
    names: &TagNameIndex,
    depth: usize,
    out: &mut Vec<(String, String)>,
) {
    for field in tag_struct.fields() {
        let key = clean_field_key(field.name());
        if is_shader_template_reference_key(&key) {
            if let Some(value) = field.value() {
                let formatted = trim_formatted_value(&format_value(names, &value, false));
                if !formatted.is_empty() && !is_none_like_value(&formatted) {
                    out.push((shader_template_label(&key), formatted));
                }
            }
            continue;
        }

        if depth >= 2 || is_material_parameters_field(field.name()) {
            continue;
        }
        if let Some(nested) = field.as_struct() {
            collect_shader_template_references(nested, names, depth + 1, out);
        } else if key.contains("postprocess") {
            if let Some(block) = field.as_block() {
                for element in block.iter().take(2) {
                    collect_shader_template_references(element, names, depth + 1, out);
                }
            }
        }
    }
}

/// The editor for a shader's `definition` / `shader template` reference, or
/// `None` when the field is not on this tag — in which case the row stays the
/// read-only text it has always been rather than offering an edit that could
/// not commit. Whether the user may actually type into it is the field
/// editor's own `editable` gate, which is what expert mode drives.
fn structural_reference_edit(
    expert_mode: bool,
    edit_path: &str,
    current_path: &str,
    group_tag: [u8; 4],
    extension: &'static str,
) -> Option<ShaderRowEdit> {
    // Re-pointing either reference changes which parameters the tag is
    // supposed to carry, and nothing reconciles the ones already on it —
    // Foundation gates the same edit behind expert mode and reconciles nothing
    // either. Outside expert mode the row stays the text it has always been.
    if !expert_mode || edit_path.is_empty() {
        return None;
    }
    let current = if current_path.is_empty() {
        "NONE".to_owned()
    } else {
        format!("{current_path}.{extension}")
    };
    Some(ShaderRowEdit {
        path: edit_path.to_owned(),
        current,
        kind: ShaderRowEditKind::StructuralRef {
            group_tag: u32::from_be_bytes(group_tag),
            extension,
        },
    })
}

pub(in crate::app) fn shader_template_label(key: &str) -> String {
    match key {
        "material shader" => "material shader".to_owned(),
        "shader template" => "shader template".to_owned(),
        "definition" => "shader definition".to_owned(),
        _ => key.to_owned(),
    }
}

pub(in crate::app) fn is_shader_template_reference_key(key: &str) -> bool {
    matches!(key, "material shader" | "shader template" | "definition")
}

pub(in crate::app) fn draw_material_parameters_block(
    ui: &mut Ui,
    block: TagBlock<'_>,
    names: &TagNameIndex,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
) {
    egui::CollapsingHeader::new(material_section_text(format!(
        "material parameters  [{} elements]",
        block.len()
    )))
    .default_open(true)
    .show(ui, |ui| {
        let mut rows: Vec<(&'static str, ShaderGridRow)> = Vec::new();
        for (index, element) in block.iter().enumerate() {
            let label = material_parameter_name(element, names)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("[{index}] {}", element.name()));
            let parameter_type = material_parameter_type(element, names);
            let mut values = material_parameter_values(element, names);
            values.sort_by_key(|value| value.priority);
            let function = find_first_function(element);
            let row = shader_grid_row_from_parameter(&label, parameter_type, values, function);
            rows.push((material_parameter_section(&label), row));
        }

        let mut last_section = "";
        for section in MATERIAL_PARAMETER_SECTIONS {
            for (_, row) in rows
                .iter()
                .filter(|(row_section, _)| row_section == section)
            {
                if last_section != *section {
                    draw_shader_grid_section_header(ui, section);
                    last_section = section;
                }
                draw_shader_grid_row_readonly(ui, row, depth + 1, color_popup, function_popup);
            }
        }
        for (section, row) in rows
            .iter()
            .filter(|(row_section, _)| !MATERIAL_PARAMETER_SECTIONS.contains(row_section))
        {
            if last_section != *section {
                draw_shader_grid_section_header(ui, section);
                last_section = section;
            }
            draw_shader_grid_row_readonly(ui, row, depth + 1, color_popup, function_popup);
        }
    });
}

pub(in crate::app) fn shader_grid_row_from_parameter(
    label: &str,
    parameter_type: Option<String>,
    values: Vec<MaterialParameterValue>,
    function: Option<FunctionView>,
) -> ShaderGridRow {
    let mut values = values.into_iter();
    let first = values.next();
    let second = values.next();

    let default_cell = first.as_ref().map(shader_cell_from_material_value);
    let mut value_cell = second
        .as_ref()
        .or(first.as_ref())
        .map(shader_cell_from_material_value)
        .unwrap_or_else(|| ShaderGridCell {
            text: "Override Default".to_owned(),
            value_kind: "default",
            color: None,
        });

    if function.is_some() {
        if let Some(function) = function.as_ref() {
            value_cell.text = shader_function_grid_text(&function.function);
        }
        value_cell.value_kind = "value";
    }

    ShaderGridRow {
        label: label.to_owned(),
        default_cell: default_cell.or_else(|| shader_default_cell(parameter_type.as_deref())),
        value_cell,
        parameter_type,
        is_overridden: true,
        function,
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
    }
}

/// Render a shader grid row with no edit capability (used by the read-only
/// `.material` / `.material_shader` views, which have no edit context).
pub(in crate::app) fn draw_shader_grid_row_readonly(
    ui: &mut Ui,
    row: &ShaderGridRow,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
) {
    let mut sinks = EditSinks::default();
    // The shader grid draws no collapsible containers of its own.
    let mut ctx = FieldEditContext::read_only(&mut sinks, "readonly", "");
    draw_shader_grid_row(ui, row, depth, color_popup, function_popup, &mut ctx);
}

pub(in crate::app) fn shader_cell_from_material_value(
    value: &MaterialParameterValue,
) -> ShaderGridCell {
    ShaderGridCell {
        text: shader_grid_value_text(value),
        value_kind: value.value_kind,
        color: value.color.clone(),
    }
}

pub(in crate::app) fn shader_grid_value_text(value: &MaterialParameterValue) -> String {
    let key = clean_field_key(&value.label);
    if value.color.is_some() {
        return "color: RGB".to_owned();
    }
    if key == "real" {
        return format!("value: {}", value.value);
    }
    if key == "vector" {
        return format!("vector: {}", value.value);
    }
    if key == "int/bool" {
        return format!("value: {}", value.value);
    }
    value.value.clone()
}

pub(in crate::app) fn shader_default_cell(parameter_type: Option<&str>) -> Option<ShaderGridCell> {
    let parameter_type = parameter_type?;
    Some(ShaderGridCell {
        text: parameter_type.to_owned(),
        value_kind: "default",
        color: None,
    })
}

pub(in crate::app) fn draw_shader_grid_section_header(ui: &mut Ui, title: &str) {
    draw_foundation_collapsing_header(
        ui,
        title.to_owned(),
        ("shader_static_section", title),
        0,
        false,
        None,
        foundation_block_bar(),
        FindTargetKind::Block,
        false,
        None,
        |_| {},
    );
}

pub(in crate::app) fn draw_shader_flags_row(
    ui: &mut Ui,
    row: &ShaderFlagsRow,
    edit: &mut FieldEditContext<'_>,
) {
    let available = shader_grid_width(ui);
    let label_width = shader_label_width(ui);
    let default_width = shader_default_width(ui);
    let height = shader_row_height(flag_panel_height(row.options.len(), false));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());
    let label_rect = egui::Rect::from_min_size(
        rect.left_top() + Vec2::new(4.0, 0.0),
        Vec2::new(label_width, height - SHADER_ROW_BORDER_WIDTH),
    );
    ui.painter().text(
        label_rect.right_top() + Vec2::new(-6.0, shader_label_top_padding(ui)),
        Align2::RIGHT_TOP,
        truncate_for_cell(&row.label, label_width - 12.0),
        FontId::proportional(12.5),
        material_text(),
    );
    let default_rect = egui::Rect::from_min_size(
        label_rect.right_top() + Vec2::new(2.0, 4.0),
        Vec2::new(default_width, shader_row_inner_height(height)),
    );
    if !shader_grid_simplified(ui) {
        draw_shader_grid_cell(ui, default_rect, None, "default:flags", &mut None);
    }
    let value_rect = egui::Rect::from_min_max(
        default_rect.right_top() + Vec2::new(6.0, 0.0),
        egui::pos2(
            rect.right() - SHADER_ROW_RIGHT_PADDING,
            default_rect.bottom(),
        ),
    );
    paint_flag_panel(ui, value_rect);
    let enabled = edit.editable && !row.path.is_empty();
    let mut next_mask = row.raw;
    for (index, option) in row.options.iter().enumerate() {
        let bit = 1u64.checked_shl(option.bit).unwrap_or(0);
        let id = ui.make_persistent_id((edit.view_scope, edit.tag_key, &row.path, option.bit));
        if draw_flag_option(ui, value_rect, index, id, option.label, None,
            row.raw & bit != 0, enabled).clicked()
        {
            next_mask ^= bit;
            edit.pending.push(PendingFieldEdit { path: row.path.clone(), input: next_mask.to_string() });
        }
    }
    shader_row_separator(ui, rect);
}

/// Accent painted on the left edge of a shader row whose value differs from the
/// rmop/template default (Phase 4.1 "differs-from-default" indicator).
pub(in crate::app) fn draw_shader_grid_cell(
    ui: &mut Ui,
    rect: egui::Rect,
    cell: Option<&ShaderGridCell>,
    id_source: &str,
    color_popup: &mut Option<MaterialColorPopup>,
) {
    draw_shader_grid_cell_with_icon(ui, rect, cell, id_source, color_popup, None, None);
}

pub(super) fn shader_tag_icon_rect(rect: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(
        egui::pos2(rect.left() + 11.0, rect.top() + BUTTON_HEIGHT / 2.0),
        Vec2::splat(16.0),
    )
}

pub(super) fn draw_shader_grid_cell_with_icon(
    ui: &mut Ui,
    rect: egui::Rect,
    cell: Option<&ShaderGridCell>,
    id_source: &str,
    color_popup: &mut Option<MaterialColorPopup>,
    icon_group: Option<u32>,
    game: Option<GameId>,
) {
    let mut cell_ui = ui.new_child(egui::UiBuilder::new().id_salt(id_source).max_rect(rect));
    // Painted cells are read-only even when they are not in the defaults column.
    cell_ui.set_opacity(cell_ui.opacity().min(0.5));
    let ui = &mut cell_ui;
    let fill = foundation_input();
    let text_color = material_text();
    // Color cells draw this background through their swatch renderer below.
    // Paint it once so translucent fills do not become darker by stacking.
    if cell.and_then(|cell| cell.color.as_ref()).is_none() {
        ui.painter().rect_filled(rect, INPUT_CORNER_RADIUS, fill);
        ui.painter().rect_stroke(
            rect,
            INPUT_CORNER_RADIUS,
            Stroke::new(1.0, foundation_input_edge()),
            egui::StrokeKind::Inside,
        );
    }

    if icon_group.is_some() {
        paint_tag_icon_at(ui, icon_group, game, shader_tag_icon_rect(rect));
    }

    let Some(cell) = cell else {
        return;
    };

    let mut text_left =
        rect.left_center() + Vec2::new(if icon_group.is_some() { 23.0 } else { 5.0 }, 0.0);
    if rect.height() > BUTTON_HEIGHT {
        text_left.y = rect.top() + BUTTON_HEIGHT / 2.0;
    }
    if let Some(color) = cell.color.as_ref() {
        let swatch_rect = shader_color_swatch_rect(rect);
        text_left.x = swatch_rect.right() + 5.0;
        draw_shader_color_swatch(ui, rect, color.color32());
        let swatch_response = ui
            .interact(
                swatch_rect,
                ui.make_persistent_id(format!("shader_color:{id_source}:{}", cell.text)),
                Sense::click(),
            )
            .on_hover_text("Click to show Foundation color values");
        if swatch_response.clicked() {
            *color_popup = Some(color.clone());
        }
    }

    let shown = truncate_for_cell(
        shader_reference_name(&cell.text),
        rect.right() - text_left.x - 5.0,
    );
    if shown != cell.text {
        ui.interact(
            rect,
            ui.make_persistent_id(("shader_cell_tooltip", id_source)),
            Sense::hover(),
        )
        .on_hover_text(&cell.text);
    }
    ui.painter().text(
        text_left,
        Align2::LEFT_CENTER,
        shown,
        egui::TextStyle::Body.resolve(ui.style()),
        text_color,
    );
}

pub(in crate::app) fn material_parameter_name(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    for field in element.fields() {
        if !clean_field_key(field.name()).starts_with("parameter name") {
            continue;
        }
        let value = field.value()?;
        return Some(trim_formatted_value(&format_value(names, &value, false)));
    }
    None
}

pub(in crate::app) fn material_parameter_type(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Option<String> {
    for field in element.fields() {
        if !clean_field_key(field.name()).starts_with("parameter type") {
            continue;
        }
        let value = field.value()?;
        let formatted = trim_formatted_value(&format_value(names, &value, false));
        return enum_display_name(&formatted).or(Some(formatted));
    }
    None
}

pub(in crate::app) fn material_parameter_section(label: &str) -> &'static str {
    let key = label.to_ascii_lowercase();
    if key.contains("base")
        || key.contains("albedo")
        || key.contains("change_color")
        || key.contains("change color")
        || key.contains("detail")
        || key.contains("color_map")
        || key.contains("color map")
    {
        "ALBEDO"
    } else if key.contains("bump") || key.contains("normal") {
        "BUMP_MAPPING"
    } else if key.contains("env") || key.contains("environment") {
        "ENVIRONMENT_MAPPING"
    } else if key.contains("self_illum") || key.contains("self illum") || key.contains("illum") {
        "SELF_ILLUMINATION"
    } else if key.contains("atmosphere")
        || key.contains("fog")
        || key.contains("soft")
        || key.contains("distortion")
        || key.contains("parallax")
        || key.contains("misc")
    {
        "ATMOSPHERE PROPERTIES"
    } else if key.contains("diffuse")
        || key.contains("specular")
        || key.contains("fresnel")
        || key.contains("roughness")
        || key.contains("coefficient")
        || key.contains("material")
        || key.contains("blend")
        || key.contains("analytic")
        || key.contains("area")
        || key.contains("dynamic")
        || key.contains("order3")
    {
        "MATERIAL_MODEL"
    } else {
        "MISC"
    }
}

pub(in crate::app) fn material_parameter_values(
    element: TagStruct<'_>,
    names: &TagNameIndex,
) -> Vec<MaterialParameterValue> {
    let parameter_type = material_parameter_type(element, names)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut values = Vec::new();

    for field in element.fields() {
        let key = clean_field_key(field.name());
        if is_material_parameter_metadata(&key) {
            continue;
        }
        let Some(value) = field.value() else {
            continue;
        };
        if !material_parameter_field_matches_type(&key, &parameter_type) {
            continue;
        }

        let raw_formatted = format_value(names, &value, false);
        let mut formatted = trim_formatted_value(&raw_formatted);
        if formatted.is_empty() || should_skip_material_parameter_value(&key, &formatted) {
            continue;
        }
        let color = color_popup_for_value(
            material_parameter_color_title(element, names, field.name()).as_str(),
            &value,
            &formatted,
        );
        if let Some(color) = color.as_ref() {
            formatted = color.sc_hex.clone();
        }

        values.push(MaterialParameterValue {
            label: field.name().to_owned(),
            value: formatted,
            value_kind: material_value_kind(&value),
            color,
            priority: material_parameter_value_priority(&key),
        });
    }

    values
}

pub(in crate::app) fn find_first_function(tag_struct: TagStruct<'_>) -> Option<FunctionView> {
    for field in tag_struct.fields() {
        if let Some(function) = field.as_function() {
            return Some(FunctionView::from_function(function));
        }
        if let Some(nested) = field.as_struct() {
            if let Some(function) = find_first_function(nested) {
                return Some(function);
            }
        }
        if let Some(block) = field.as_block() {
            for element in block.iter() {
                if let Some(function) = find_first_function(element) {
                    return Some(function);
                }
            }
        }
        if let Some(array) = field.as_array() {
            for element in array.iter() {
                if let Some(function) = find_first_function(element) {
                    return Some(function);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod shader_section_tests {
    use super::*;
    use crate::app::editor::fields::with_test_edit_context;

    #[test]
    fn shader_section_preserves_last_dropdown_corners() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        let button = std::cell::Cell::new(egui::Rect::NOTHING);
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            with_test_edit_context(|edit| {
                draw_shader_section(ui, "STANDARD PARAMETERS", "enum_corners", edit, |ui, _| {
                    let row = ui.allocate_exact_size(Vec2::new(ui.available_width(), shader_row_height(BUTTON_HEIGHT)), Sense::hover()).0;
                    let rect = egui::Rect::from_min_max(row.min + Vec2::splat(4.0), row.max - Vec2::new(4.0, 5.0));
                    shader_cell_scope(ui, rect, |ui| {
                        button.set(crate::app::ui_kit::ValueComboBox::from_id_salt("shader_lod_bias")
                            .selected_text("none").width(rect.width()).show_ui(ui, |_| {}).response.rect);
                    });
                });
            });
        });
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == button.get()
                && rect.fill != Color32::TRANSPARENT && rect.corner_radius.nw > 0)),
            "The last dropdown must retain its rounded fill when the section clips its bottom row");
    }

    #[test]
    fn shader_section_clips_the_last_row_accent_and_suppresses_duplicate_bottom_border() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        egui_extras::install_image_loaders(&ctx);
        let body = std::cell::Cell::new(egui::Rect::NOTHING);
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            with_test_edit_context(|edit| {
                draw_shader_section(ui, "TEXTURE", "clip_test", edit, |ui, _| {
                    let (rect, _) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
                    body.set(rect);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(rect.min, Vec2::new(3.0, 32.0)),
                        0.0,
                        Color32::from_rgb(224, 158, 62),
                    );
                    shader_row_separator(ui, rect);
                });
            });
        });
        let accent = output
            .shapes
            .iter()
            .find_map(|paint| match &paint.shape {
                egui::Shape::Path(path) if path.fill == Color32::from_rgb(224, 158, 62) => {
                    Some((paint, path))
                }
                _ => None,
            })
            .expect("the accent is clipped to a polygon at the rounded corner");
        let center = body.get().left_bottom() + Vec2::new(5.0, -5.0);
        for point in &accent.1.points {
            assert!(accent.0.clip_rect.contains(*point));
            if point.x < center.x && point.y > center.y {
                assert!(
                    point.distance_sq(center) <= 16.01,
                    "accent must stay inside the rounded corner"
                );
            }
        }
        assert!(!output.shapes.iter().any(|paint| matches!(&paint.shape,
            egui::Shape::LineSegment { points, .. } if points.iter().all(|point| (point.y - body.get().bottom() + 0.5).abs() < 0.1))),
            "the container footer replaces the last row separator");
    }

    #[test]
    fn shader_scroll_area_fits_split_view_widths() {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        for width in [440.0, 600.0, 900.0, 480.0] {
            for pass in 0..3 {
                let split = std::cell::Cell::new(0.0);
                let output = crate::app::run_ui_test(&ctx, egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 400.0))),
                    ..Default::default()
                }, |ui| {
                    let available = ui.available_width();
                    draw_shader_scroll_area(ui, "split_width_test", |ui| {
                        assert!(shader_grid_width(ui) <= available + 0.1,
                            "The real scroll area must fit {available}px without horizontal scrolling; got {}", shader_grid_width(ui));
                        split.set(ui.cursor().min.x + shader_label_width(ui) + 5.0);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(shader_grid_width(ui), 1000.0), Sense::hover());
                        ui.painter().rect_filled(rect, 0.0, foundation_input());
                    });
                });
                if pass == 2 {
                    let header_split = output.shapes.iter().filter_map(|shape| match &shape.shape {
                        egui::Shape::LineSegment { points, .. }
                            if points[0].x == points[1].x && (points[1].y - points[0].y).abs() == TABLE_HEADER_HEIGHT => Some(points[0].x),
                        _ => None,
                    }).min_by(f32::total_cmp).expect("header column splitter");
                    assert!((header_split - split.get()).abs() < 1.0,
                        "Header and body columns must align beside the vertical scrollbar");
                }
            }
        }
    }

    #[test]
    fn shader_column_header_stays_fixed_while_the_body_scrolls() {
        let ctx = egui::Context::default();
        let body_y = std::cell::Cell::new(0.0);
        let frame = |events: Vec<egui::Event>| {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1200.0, 260.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_shader_scroll_area(ui, "sticky_test", |ui| {
                            body_y.set(ui.cursor().min.y);
                            for index in 0..40 {
                                ui.label(format!("row {index}"));
                            }
                        });
                    });
                },
            );
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Field" => Some(text.pos.y),
                    _ => None,
                })
                .unwrap()
        };
        let header_y = frame(Vec::new());
        let initial_body_y = body_y.get();
        frame(vec![egui::Event::PointerMoved(egui::pos2(300.0, 120.0))]);
        frame(vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -160.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }]);
        for _ in 0..8 {
            assert_eq!(frame(Vec::new()), header_y);
        }
        assert!(
            body_y.get() < initial_body_y - 1.0,
            "only the body should move vertically"
        );
    }

    #[test]
    fn shader_section_toggle_keeps_other_tags_open() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        egui_extras::install_image_loaders(&ctx);
        let point = std::cell::Cell::new(egui::Pos2::ZERO);
        let visible = std::cell::Cell::new(false);
        let frame = |events: Vec<egui::Event>, tag: &'static str| {
            visible.set(false);
            let _ = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    point.set(ui.cursor().min + Vec2::new(20.0, 28.0));
                    with_test_edit_context(|edit| {
                        edit.tag_key = tag;
                        draw_shader_section(ui, "TEXTURE", "texture", edit, |ui, _| {
                            visible.set(true);
                            ui.label("base_map");
                        });
                    });
                },
            );
        };
        frame(Vec::new(), "shader-a");
        assert!(visible.get());
        let pos = point.get();
        frame(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            "shader-a",
        );
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            "shader-a",
        );
        frame(Vec::new(), "shader-a");
        assert!(!visible.get());
        frame(Vec::new(), "shader-b");
        assert!(visible.get());
        frame(Vec::new(), "shader-a");
        assert!(!visible.get());
    }

    /// An unset category in Simplified is a live dropdown, dimmed, showing the
    /// option it builds with. A turn of the wheel over it must not give the
    /// shader an option of its own -- scrolling the page past it after a pause
    /// did -- while a category the shader sets still cycles as every dropdown
    /// does.
    #[test]
    fn the_wheel_never_sets_an_unset_category() {
        let wheeled = |selected: i16| -> usize {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            crate::app::editor::set_combo_scroll_cycle_enabled(&ctx, true);
            set_shader_grid_simplified(&ctx, true);
            let category = ShaderEditorCategory {
                index: 0,
                name: "albedo".to_owned(),
                options: vec!["default".to_owned(), "detail".to_owned(), "constant".to_owned()],
                selected,
                default_option: 1,
                can_unset: true,
                edit_path: Some("options[0]/short".to_owned()),
                template: None,
            };
            let written = std::cell::Cell::new(0usize);
            let combo = std::cell::Cell::new(egui::Rect::NOTHING);
            let mut time = 0.0;
            let mut frame = |events: Vec<egui::Event>| {
                time += 0.5;
                let output = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 200.0))),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        crate::app::editor::begin_wheel_gesture(ui.ctx());
                        egui::CentralPanel::default().show(ui, |ui| {
                            with_test_edit_context(|edit| {
                                draw_shader_category_row(ui, &category, edit);
                                written.set(written.get() + edit.pending.len());
                            });
                        });
                        crate::app::editor::end_wheel_gesture(ui.ctx());
                    },
                );
                if let Some(rect) = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "detail" => Some(text.visual_bounding_rect()),
                    _ => None,
                }) {
                    combo.set(rect);
                }
            };
            frame(Vec::new());
            let at = combo.get();
            assert!(at.is_positive(), "the dropdown showing `detail` was not drawn");
            // Point first, then turn the wheel: the dropdown's own gesture.
            frame(vec![egui::Event::PointerMoved(at.center())]);
            frame(vec![
                egui::Event::PointerMoved(at.center()),
                egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Line,
                    delta: Vec2::new(0.0, -1.0),
                    modifiers: Default::default(),
                },
            ]);
            written.get()
        };
        assert_eq!(wheeled(-1), 0, "the wheel gave an unset category an option of its own");
        assert_eq!(wheeled(1), 1, "a set category no longer cycles, so the check above proves nothing");
    }
}
