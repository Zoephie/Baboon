//! Shader grid layout: row metrics, column widths, the header, cell scopes and the action buttons.

use super::*;

pub(in crate::app::editor::shader) const SHADER_ROW_RIGHT_PADDING: f32 = 5.0;
pub(super) const SHADER_ROW_VERTICAL_PADDING: f32 = 4.0;
// Match the section header's toggle inset.
pub(super) const SHADER_ROW_OPTIONS_LEFT_PADDING: f32 = 8.0;
pub(in crate::app::editor::shader) const SHADER_ROW_BORDER_WIDTH: f32 = 1.0;

/// Keep four clear points above and below the content, excluding the separator.
pub(in crate::app::editor::shader) fn shader_row_height(content_height: f32) -> f32 {
    content_height + 2.0 * SHADER_ROW_VERTICAL_PADDING + SHADER_ROW_BORDER_WIDTH
}

pub(in crate::app::editor::shader) fn shader_row_inner_height(height: f32) -> f32 {
    height - 2.0 * SHADER_ROW_VERTICAL_PADDING - SHADER_ROW_BORDER_WIDTH
}

pub(in crate::app::editor::shader) fn shader_label_top_padding(ui: &Ui) -> f32 {
    let font = FontId::proportional(12.5);
    let height = ui
        .painter()
        .layout_no_wrap("flags".to_owned(), font, material_text())
        .size()
        .y;
    (BUTTON_HEIGHT + 8.0 - height) / 2.0
}

pub(super) fn shader_label_width_id() -> egui::Id {
    egui::Id::unique("shader_grid_label_width")
}

pub(super) fn shader_grid_simplified_id() -> egui::Id {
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

pub(super) fn shader_grid_template_strip_id() -> egui::Id {
    egui::Id::unique("shader_grid_template_strip")
}

/// Set whether the shader drawn next has rows a template marks, so its
/// Simplified grid keeps a strip for the template's mark left of every value.
pub(in crate::app::editor::shader) fn set_shader_grid_template_strip(ctx: &egui::Context, strip: bool) {
    ctx.data_mut(|data| data.insert_temp(shader_grid_template_strip_id(), strip));
}

pub(super) fn shader_grid_template_strip(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp::<bool>(shader_grid_template_strip_id())).unwrap_or(false)
}

/// Preferred shader-column widths, compressed together in narrow panes.
pub(in crate::app) const SHADER_GRID_MIN_WIDTH: f32 = 420.0;
pub(super) const SHADER_FUNCTION_INPUT_MIN_WIDTH: f32 = 40.0;

pub(super) fn shader_column_widths(ui: &Ui) -> (f32, f32) {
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

pub(in crate::app::editor::shader) fn shader_label_width(ui: &Ui) -> f32 { shader_column_widths(ui).0 }
/// The Default column's width. The Simplified grid shows defaults in the
/// Value column, so its Default column is only the strip that holds a
/// template's mark, on a shader with any, and is otherwise empty.
pub(in crate::app::editor::shader) fn shader_default_width(ui: &Ui) -> f32 {
    if !shader_grid_simplified(ui) {
        shader_column_widths(ui).1
    } else if shader_grid_template_strip(ui) {
        SHADER_VALUE_MARK_WIDTH
    } else {
        0.0
    }
}

pub(in crate::app::editor::shader) fn shader_grid_width(ui: &Ui) -> f32 {
    ui.available_width().max(SHADER_GRID_MIN_WIDTH)
}

pub(in crate::app::editor::shader) fn draw_shader_columns_header(ui: &mut Ui) {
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

pub(in crate::app::editor::shader) fn shader_cell_scope<R>(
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

pub(in crate::app::editor::shader) fn shader_row_separator(ui: &Ui, rect: egui::Rect) {
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - SHADER_ROW_BORDER_WIDTH * 0.5,
        Stroke::new(SHADER_ROW_BORDER_WIDTH, foundation_block_edge()),
    );
}

pub(in crate::app::editor::shader) fn shader_reference_name(path: &str) -> &str {
    tag_path::name(path)
}

/// Native buttons in shader cells share the app's theme, hover, and focus styles.
pub(in crate::app::editor::shader) fn shader_action_button(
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

pub(super) fn shader_optional_arguments_menu(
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

pub(super) fn shader_optional_arguments_confirmation(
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
pub(super) fn select_all_on_double_click(ui: &Ui, response: &egui::Response, text: &str) {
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
