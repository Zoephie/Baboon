//! The shader grid row: its label, default and value cells and the right-hand controls.

use super::*;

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

pub(in crate::app::editor::shader) fn draw_unused_shader_grid_row(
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
pub(super) fn edits_in_place(kind: &ShaderRowEditKind) -> bool {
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

pub(super) fn draw_shader_grid_row_inner(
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

/// What a shader grid row draws and where, worked out before any of it is
/// painted: the row's state (override, default, range, preview) and the
/// widths its cells take.
struct ShaderRowPlan<'r> {
    editable: bool,
    /// Adding or deleting elements: never on a tag whose structure is locked.
    restructurable: bool,
    simplified: bool,
    available: f32,
    indent: f32,
    label_width: f32,
    default_width: f32,
    restored_default_id: egui::Id,
    at_default: bool,
    show_override: bool,
    range_control: Option<ShaderRangeControl>,
    create_function: Option<ShaderContextAction>,
    function_capable: bool,
    paste_create: Option<ShaderContextAction>,
    has_range_input: bool,
    function_reset: Option<ShaderFunctionReset>,
    reset: Option<BlockOp>,
    has_clear: bool,
    menu_items: Option<&'r [ShaderContextItem]>,
    clear_label: &'static str,
    graph_preview: Option<&'r FunctionView>,
    color_preview: bool,
    show_range_values: bool,
    right_controls_width: f32,
    input_group_width: f32,
    preview_width: f32,
    has_preview: bool,
    height: f32,
    unused_delete: Option<&'r BlockOp>,
}

impl<'r> ShaderRowPlan<'r> {
    fn new(
        ui: &mut Ui,
        row: &'r ShaderGridRow,
        depth: usize,
        edit: &FieldEditContext<'_>,
        unused_delete: Option<&'r BlockOp>,
    ) -> Self {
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
        Self {
            editable,
            restructurable,
            simplified,
            available,
            indent,
            label_width,
            default_width,
            restored_default_id,
            at_default,
            show_override,
            range_control,
            create_function,
            function_capable,
            paste_create,
            has_range_input,
            function_reset,
            reset,
            has_clear,
            menu_items,
            clear_label,
            graph_preview,
            color_preview,
            show_range_values,
            right_controls_width,
            input_group_width,
            preview_width,
            has_preview,
            height,
            unused_delete,
        }
    }

    /// The Clear button's action: the in-place function reset, or else the
    /// element delete or template revert.
    fn clear(&self, ui: &Ui, edit: &mut FieldEditContext<'_>) {
        apply_shader_clear(ui, edit, self.restored_default_id, self.function_reset.as_ref(), self.reset.as_ref());
    }
}

/// A function's right-click menu: the Clear button's reset, then Copy and
/// Paste Function.
fn draw_shader_row_function_menu(
    ui: &mut Ui,
    edit: &mut FieldEditContext<'_>,
    plan: &ShaderRowPlan<'_>,
    function_clipboard: &RowFunctionClipboard<'_>,
) {
    if plan.has_clear {
        if icon_text_button(ui, ButtonIcon::Clear, plan.clear_label, true).clicked() {
            plan.clear(ui, edit);
            close_menu(ui);
        }
        if function_clipboard.has_items() {
            ui.separator();
        }
    }
    function_clipboard.menu(ui, edit);
}

/// Where a row's cells sit once its label and default are placed.
struct ShaderRowCells {
    full_value_rect: egui::Rect,
    value_rect: egui::Rect,
    range_input_rect: Option<egui::Rect>,
    controls_left: f32,
}

impl ShaderRowCells {
    fn new(rect: egui::Rect, default_rect: egui::Rect, plan: &ShaderRowPlan<'_>) -> Self {
        let value_left = default_rect.right() + 6.0;
        let controls_left = rect.right() - plan.right_controls_width;
        let value_right = (controls_left
            - if plan.right_controls_width > SHADER_ROW_RIGHT_PADDING {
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
        if plan.has_preview {
            content_value_rect.min.x += plan.preview_width + 6.0;
        }
        let mut value_rect = content_value_rect;
        let range_input_rect = if plan.has_range_input {
            // The first group's input fills all space its preview does not use.
            // The second group's position is independent of whether a preview exists.
            value_rect.max.x = full_value_rect.left() + plan.input_group_width;
            Some(egui::Rect::from_min_max(
                egui::pos2(value_rect.right() + 8.0, full_value_rect.top()),
                full_value_rect.right_bottom(),
            ))
        } else {
            None
        };
        Self { full_value_rect, value_rect, range_input_rect, controls_left }
    }
}

pub(super) fn draw_shader_grid_row_body(
    ui: &mut Ui,
    row: &ShaderGridRow,
    depth: usize,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
    unused_delete: Option<&BlockOp>,
) {
    let plan = ShaderRowPlan::new(ui, row, depth, edit, unused_delete);
    let function_clipboard =
        RowFunctionClipboard::for_row(row, plan.paste_create.as_ref(), plan.editable, plan.restructurable);
    let has_function_menu = plan.has_clear || function_clipboard.has_items();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(plan.available, plan.height), Sense::click());
    let label_rect = draw_shader_row_label(ui, row, rect, &plan);
    let default_rect = draw_shader_row_default(ui, row, label_rect, &plan, color_popup, edit);
    let cells = ShaderRowCells::new(rect, default_rect, &plan);
    draw_shader_row_value(ui, row, cells.value_rect, &plan, color_popup, edit);
    draw_shader_row_default_hover(ui, row, cells.value_rect, &plan, edit);
    if let Some(range_input_rect) = cells.range_input_rect {
        draw_shader_row_range_group(ui, row, range_input_rect, &plan, edit);
    }
    let parts = ShaderRowParts { row, plan: &plan, cells: &cells, function_clipboard: &function_clipboard, has_function_menu };
    draw_shader_row_preview(ui, parts, rect, color_popup, function_popup, edit);
    // Set when the row draws no function button: its own menu then resets it.
    let plain_row = !draw_shader_row_function_button(ui, parts, function_popup, edit);
    draw_shader_row_menu(parts, &response, plain_row, edit);
    if plain_row && let Some(parameter_type) = row.parameter_type.as_deref() {
        response.on_hover_text(parameter_type);
    }
    if let Some(items) = plan.menu_items {
        draw_shader_row_optional_arguments(ui, row, rect, cells.value_rect, items, edit);
    }
    if plan.has_clear {
        draw_shader_row_clear_button(ui, row, rect, cells.value_rect, &plan, edit);
    }
    if let Some(items) = plan.menu_items {
        shader_optional_arguments_confirmation(ui, &row.label, items, edit);
    }
    // Paint after fills and controls so the row border stays visible.
    shader_row_separator(ui, rect);
}

/// The row's fill, its modified or unused accent and its label with the
/// label's hover; the label's rect.
fn draw_shader_row_label(
    ui: &mut Ui,
    row: &ShaderGridRow,
    rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
) -> egui::Rect {
    let height = plan.height;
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
    if modified || plan.unused_delete.is_some() {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.left_top(), Vec2::new(3.0, height)),
            0.0,
            if plan.unused_delete.is_some() {
                unused_value_text()
            } else {
                shader_modified_accent()
            },
        );
    }

    let mut label_rect = egui::Rect::from_min_size(
        rect.left_top() + Vec2::new(4.0 + plan.indent, 0.0),
        Vec2::new(plan.label_width, height - SHADER_ROW_BORDER_WIDTH),
    );
    if plan.menu_items.is_some() {
        label_rect.min.x = label_rect.left().max(
            rect.left() + SHADER_ROW_OPTIONS_LEFT_PADDING + BUTTON_HEIGHT + 4.0,
        );
    }
    if plan.function_capable && !nonconstant_function {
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
    let (label_position, label_alignment) = if plan.show_range_values {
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
        if plan.unused_delete.is_some() {
            unused_value_text()
        } else {
            row_text
        },
    );
    // Per-parameter "help": hovering the label shows the full (untruncated) name
    // plus its parameter type — rmop parameters carry no description text.
    if plan.unused_delete.is_some() || label_truncated {
        let hover = if plan.unused_delete.is_some() {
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
    label_rect
}

/// The Default column (none in the Simplified grid), the template mark and
/// the lock toggle; the default cell's rect, which the value cells follow.
fn draw_shader_row_default(
    ui: &mut Ui,
    row: &ShaderGridRow,
    label_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    edit: &mut FieldEditContext<'_>,
) -> egui::Rect {
    let default_rect = egui::Rect::from_min_size(
        label_rect.right_top() + Vec2::new(2.0, 4.0),
        Vec2::new(plan.default_width, shader_row_inner_height(plan.height)),
    );
    if plan.simplified {
        // No Default column: the value shows it.
    } else if let Some(ShaderRowEdit {
        kind: ShaderRowEditKind::Flags(options),
        ..
    }) = row.edit.as_ref()
    {
        draw_shader_default_flags(ui, row, default_rect, options);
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
    let mark = row.template.as_ref().filter(|mark| !plan.simplified || mark.locked || plan.at_default);
    draw_template_mark(ui, default_rect, mark, row.is_overridden, &row.label);
    draw_lock_toggle(ui, label_rect, row.template.as_ref(), edit, &row.label);
    default_rect
}

/// A flags row's Default column: its default bits, dimmed and read-only.
fn draw_shader_default_flags(ui: &mut Ui, row: &ShaderGridRow, default_rect: egui::Rect, options: &[String]) {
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
        draw_flag_option(&mut defaults, default_rect, bit, id, FlagOption { label: option, help: None, checked: mask & 1u64.checked_shl(bit as u32).unwrap_or(0) != 0, enabled: false });
    }
}

/// The value cell, by what the row is: a function's input name, a colour's
/// text beside its preview, a range's values, the Override Default button,
/// the Simplified value, an editable value, or the read-only painted cell.
fn draw_shader_row_value(
    ui: &mut Ui,
    row: &ShaderGridRow,
    value_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    edit: &mut FieldEditContext<'_>,
) {
    // Editable value cell when the row carries an edit path and the tag is
    // writable; otherwise the read-only painted cell.
    if !plan.show_override && plan.graph_preview.is_some() {
        draw_shader_function_name(ui, value_rect, row, edit, false);
    } else if plan.color_preview && plan.has_preview {
        paint_shader_row_value_text(ui, row, value_rect);
    } else if plan.show_range_values && let Some(control) = plan.range_control.as_ref() {
        draw_shader_range_values(ui, value_rect, row, control, edit);
    } else if plan.show_override && let Some(row_edit) = row.edit.as_ref() {
        draw_shader_override_button(ui, row, row_edit, value_rect, plan, edit);
    } else if plan.simplified && let Some(row_edit) = row.edit.as_ref() {
        let resets = plan.function_reset.is_some() || plan.reset.is_some();
        let state = SimplifiedValueState {
            at_default: plan.at_default,
            resets,
            editable: plan.editable,
            color_preview: plan.color_preview,
        };
        let cleared = draw_simplified_value(ui, value_rect, row, row_edit, state, edit, color_popup);
        if cleared {
            plan.clear(ui, edit);
        }
    } else if let (true, Some(row_edit)) = (plan.editable, row.edit.as_ref()) {
        if plan.color_preview && !plan.has_preview {
            draw_shader_editable_value_with_color_preview(ui, value_rect, &row.label, row_edit, edit, color_popup, true);
        } else {
            draw_shader_editable_value(ui, value_rect, &row.label, row_edit, edit, color_popup);
        }
    } else {
        draw_shader_read_only_value(ui, row, value_rect, plan, color_popup, edit);
    }
}

/// A colour row's value as text, beside the preview swatch that edits it.
fn paint_shader_row_value_text(ui: &Ui, row: &ShaderGridRow, value_rect: egui::Rect) {
    ui.painter().text(
        value_rect.left_center() + Vec2::new(4.0, 0.0),
        Align2::LEFT_CENTER,
        truncate_for_cell(&row.value_cell.text, value_rect.width() - 8.0),
        egui::TextStyle::Body.resolve(ui.style()),
        material_text(),
    );
}

/// Classic's Override Default button, for a row whose value is still the
/// template's.
fn draw_shader_override_button(
    ui: &mut Ui,
    row: &ShaderGridRow,
    row_edit: &ShaderRowEdit,
    value_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    shader_cell_scope(ui, value_rect, |ui| {
        let response = ui
            .add(egui::Button::new("Override Default").min_size(Vec2::new(0.0, BUTTON_HEIGHT)));
        if response
            .on_hover_text("Create an explicit override initialized from the default")
            .clicked()
        {
            ui.data_mut(|data| data.insert_temp(plan.restored_default_id, false));
            if !row.is_overridden {
                push_shader_override_create(edit, row_edit);
            }
        }
    });
}

/// The read-only painted value; in the Simplified grid, a value at its
/// default is dimmed.
fn draw_shader_read_only_value(
    ui: &mut Ui,
    row: &ShaderGridRow,
    value_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    edit: &mut FieldEditContext<'_>,
) {
    let mut cell_ui = ui.new_child(egui::UiBuilder::new()
        .id_salt(("shader_value_cell", &row.label)).max_rect(ui.max_rect()));
    if plan.simplified && plan.at_default && row.default_cell.is_some() {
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

/// A value of the row's own shows its default on hover, as Classic's
/// Default column would. The text is built only while hovered: this runs
/// every frame for every overridden row.
fn draw_shader_row_default_hover(
    ui: &mut Ui,
    row: &ShaderGridRow,
    value_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    if plan.simplified && !plan.at_default && row.default_cell.is_some() {
        let response =
            ui.interact(value_rect, edit.widget_id(("shader_default_hover", &row.label)), Sense::hover());
        if response.hovered()
            && let Some(text) = shader_default_hover(row)
        {
            response.on_hover_text(text);
        }
    }
}

/// The Range group: its checkbox (or a plain label before the row has a
/// function) and its range input's name.
fn draw_shader_row_range_group(
    ui: &mut Ui,
    row: &ShaderGridRow,
    range_input_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    let range_rect = egui::Rect::from_min_size(
        range_input_rect.min,
        Vec2::new(H2_RANGE_CONTROL_WIDTH, BUTTON_HEIGHT),
    );
    if let Some(control) = plan.range_control.as_ref() {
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

/// A shader grid row as planned and laid out, for the parts drawn after its
/// value: the row, its plan and cells, the function clipboard's commands
/// for it, and whether it has a function menu (a Clear, or clipboard
/// commands).
#[derive(Clone, Copy)]
struct ShaderRowParts<'a> {
    row: &'a ShaderGridRow,
    plan: &'a ShaderRowPlan<'a>,
    cells: &'a ShaderRowCells,
    function_clipboard: &'a RowFunctionClipboard<'a>,
    has_function_menu: bool,
}

/// The preview left of the value: a function's graph, which opens the
/// function editor, or a colour's swatch, which opens its picker.
fn draw_shader_row_preview(
    ui: &mut Ui,
    parts: ShaderRowParts<'_>,
    rect: egui::Rect,
    color_popup: &mut Option<MaterialColorPopup>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
) {
    let ShaderRowParts { row, plan, cells, function_clipboard, has_function_menu } = parts;
    if !plan.show_override && plan.has_preview && let Some(function) = plan.graph_preview {
        let preview_rect = egui::Rect::from_min_size(
            egui::pos2(cells.full_value_rect.left(), rect.top() + 4.0),
            Vec2::new(plan.preview_width, shader_row_inner_height(rect.height())),
        );
        let preview_response = function_graph_preview_button(
            ui, preview_rect, &function.function,
            edit.widget_id(("shader_function_preview", &row.label)),
        );
        if has_function_menu {
            context_menu(&preview_response, |ui| draw_shader_row_function_menu(ui, edit, plan, function_clipboard));
        }
        let preview_response = preview_response.on_hover_text("Open function editor");
        if preview_response.clicked() {
            *function_popup = Some(FunctionPopup::new(
                edit.tag_key.to_owned(), row.label.clone(), function.clone(),
                plan.editable && function.edit.is_some(),
            ));
        }
    } else if plan.has_preview && plan.color_preview && let Some(row_edit) = row.edit.as_ref() {
        let preview_rect = egui::Rect::from_min_size(
            egui::pos2(cells.full_value_rect.left(), cells.value_rect.top()),
            Vec2::new(plan.preview_width, BUTTON_HEIGHT),
        );
        // Reuse the color cell's popup/write targets, with a separate widget
        // scope so the value cell and preview remain independently clickable.
        if plan.editable {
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
        if !plan.editable && let Some([r, g, b, _]) = parse_shader_rgba(&row_edit.current) {
            paint_color_preview(ui, preview_rect, Color32::from_rgb(
                float_channel_to_u8(r), float_channel_to_u8(g), float_channel_to_u8(b),
            ));
        }
    }
}

/// The function button right of the value: the function viewer, the
/// constant function's graph editor, or "add function". False when the row
/// draws none, so its own right-click menu offers the reset.
fn draw_shader_row_function_button(
    ui: &mut Ui,
    parts: ShaderRowParts<'_>,
    function_popup: &mut Option<FunctionPopup>,
    edit: &mut FieldEditContext<'_>,
) -> bool {
    let ShaderRowParts { row, plan, cells, function_clipboard, has_function_menu } = parts;
    let next_function_x = cells.controls_left.max(cells.full_value_rect.right() + 4.0);
    let value_rect = cells.value_rect;
    if !plan.show_override && let Some(function) = row.function.as_ref() {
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
            context_menu(&click_response, |ui| draw_shader_row_function_menu(ui, edit, plan, function_clipboard));
        }
        let click_response = click_response.on_hover_text("Click to open function viewer");
        if click_response.clicked() {
            *function_popup = Some(FunctionPopup::new(
                edit.tag_key.to_owned(),
                row.label.clone(),
                function.clone(),
                plan.editable && function.edit.is_some(),
            ));
        }
    } else if !plan.show_override && let Some(func_view) = row.constant_function_view.as_ref() {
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
            context_menu(&open_response, |ui| draw_shader_row_function_menu(ui, edit, plan, function_clipboard));
        }
        if open_response.on_hover_text("Open function graph editor").clicked() {
            *function_popup = Some(FunctionPopup::new(
                edit.tag_key.to_owned(),
                row.label.clone(),
                func_view.clone(),
                plan.editable && func_view.edit.is_some(),
            ));
        }
    } else if let (true, Some(action)) = (plan.restructurable && !plan.show_override, plan.create_function.as_ref()) {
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
            context_menu(&add_response, |ui| draw_shader_row_function_menu(ui, edit, plan, function_clipboard));
        }
        let add_response = add_response.on_hover_text("Add function initialized to the default value");
        if add_response.clicked() {
            push_shader_context_action(edit, action);
        }
    } else {
        return false;
    }
    true
}

/// A row's right-click menu, like a bitmap row's: Reset to default, then
/// Copy and Paste Function, then any optional arguments. A function row
/// shares its function button's menu.
/// Its reset is the Clear button's: the element delete derived from the
/// row, or else the revert a template lock carries, on the same terms.
fn draw_shader_row_menu(
    parts: ShaderRowParts<'_>,
    response: &egui::Response,
    plain_row: bool,
    edit: &mut FieldEditContext<'_>,
) {
    let ShaderRowParts { row, plan, function_clipboard, has_function_menu, .. } = parts;
    let row_reset = plain_row
        .then(|| (plan.restructurable && row.is_overridden)
            .then(|| plan.unused_delete.cloned().or_else(|| row_reset_op(row)))
            .flatten())
        .flatten();
    let row_menu_items = plan.menu_items.filter(|_| plain_row);
    let row_has_menu = if plain_row {
        row_reset.is_some() || row_menu_items.is_some() || function_clipboard.has_items()
    } else {
        has_function_menu
    };
    if row_has_menu {
        // context_menu takes &self so call it first; on_hover_text takes self.
        context_menu(response, |ui| {
            if !plain_row {
                draw_shader_row_function_menu(ui, edit, plan, function_clipboard);
                return;
            }
            if let Some(reset) = row_reset.clone()
                && icon_text_button(ui, ButtonIcon::Clear, plan.clear_label, true).clicked()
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
}

/// The Optional Arguments button at the row's left.
fn draw_shader_row_optional_arguments(
    ui: &mut Ui,
    row: &ShaderGridRow,
    rect: egui::Rect,
    value_rect: egui::Rect,
    items: &[ShaderContextItem],
    edit: &mut FieldEditContext<'_>,
) {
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

/// The Clear button at the row's right: restore the default, or remove an
/// unused parameter.
fn draw_shader_row_clear_button(
    ui: &mut Ui,
    row: &ShaderGridRow,
    rect: egui::Rect,
    value_rect: egui::Rect,
    plan: &ShaderRowPlan<'_>,
    edit: &mut FieldEditContext<'_>,
) {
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
    .on_hover_text(if plan.unused_delete.is_some() {
        "Remove this unused parameter and its saved functions"
    } else {
        "Restore the default value"
    })
    .clicked()
    {
        plan.clear(ui, edit);
    }
}

pub(super) fn is_h2_function_view(function: &FunctionView) -> bool {
    function
        .edit
        .as_ref()
        .is_some_and(|edit| matches!(edit.data, FunctionDataStorage::Halo2ByteBlock(_)))
}

pub(super) fn shader_grid_row_height(_ui: &mut Ui, row: &ShaderGridRow, _value_width: f32) -> f32 {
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
