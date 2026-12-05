//! Foundation H3+ function controls and binary-backed fields.
//! It owns function decoding, visualization, and edit construction; applying edits to documents and unrelated shader layout belong elsewhere.

use super::*;

/// Fallback suggestions when the kit has no built-in function catalog.
pub(in crate::app) const COMMON_FUNCTION_INPUTS: [&str; 7] = [
    "",
    "time",
    "frame",
    "random",
    "shield vitality",
    "change color primary",
    "distance to camera",
];

pub(in crate::app) const OUTPUT_TYPE_OPTIONS: [(i32, &str); 9] = [
    (0, "value"),
    (1, "color"),
    (2, "scale uniform"),
    (3, "scale x"),
    (4, "scale y"),
    (5, "translation x"),
    (6, "translation y"),
    (7, "frame index"),
    (8, "alpha"),
];

pub(in crate::app) const COLOR_GRAPH_OPTIONS: [(ColorGraphType, &str); 5] = [
    (ColorGraphType::Scalar, "scalar"),
    (ColorGraphType::OneColor, "1-color"),
    (ColorGraphType::TwoColor, "2-color"),
    (ColorGraphType::ThreeColor, "3-color"),
    (ColorGraphType::FourColor, "4-color"),
];

fn function_name_input(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    editable: bool,
    inputs: Option<&blam_tags::string_editor::Menu>,
) -> bool {
    const MENU_WIDTH: f32 = 48.0;
    let width = (ui.available_width() - MENU_WIDTH - ui.spacing().item_spacing.x).max(40.0);
    let response = ui
        .add_enabled_ui(editable, |ui| {
            ui.add_sized(
                Vec2::new(width, 24.0),
                crate::app::ui_kit::singleline_text_edit(value)
                    .id_salt(id)
                    .desired_width(width)
                    .vertical_align(egui::Align::Center)
                    .hint_text("none"),
            )
        })
        .inner;
    response.changed() | function_name_suggestions(ui, id, value, editable, inputs)
}

/// The same searchable function catalog beside native string-id fields and
/// the dedicated editor. Picking a suggestion commits the exact function ID.
pub(in crate::app) fn function_name_suggestions(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    editable: bool,
    inputs: Option<&blam_tags::string_editor::Menu>,
) -> bool {
    const MENU_WIDTH: f32 = 48.0;
    use crate::app::editor::string_picker;
    use blam_tags::string_editor::MenuItem;
    let menu_id = ui.make_persistent_id((id, "function choices"));
    let filter_id = menu_id.with("filter");
    let was_open_id = menu_id.with("was open");
    let mut filter = ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default();
    let mut popup_drawn = false;
    let mut picked = None;
    ui.add_enabled_ui(editable, |ui| {
        ui.push_id((id, "suggestions"), |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(MENU_WIDTH, 24.0),
                egui::Layout::left_to_right(egui::Align::Center).with_main_justify(true),
                |ui| {
                    icon_text_dropdown_button(ui, ButtonIcon::Function, "", |ui| {
                        popup_drawn = true;
                        let just_opened = !ui.data(|data| data.get_temp::<bool>(was_open_id)).unwrap_or(false);
                        if just_opened { filter.clear(); }
                        let fallback;
                        let items = if let Some(menu) = inputs {
                            menu.items.as_slice()
                        } else {
                            fallback = COMMON_FUNCTION_INPUTS.iter().filter(|name| !name.is_empty())
                                .map(|name| MenuItem::item(*name)).collect::<Vec<_>>();
                            &fallback
                        };
                        let width = string_picker::menu_popup_width(ui, items, &filter);
                        string_picker::search(ui, &mut filter, filter_id, just_opened, width, "Search Functions");
                        ui.separator();
                        string_picker::scroll(ui, menu_id.with("choices")).show(ui, |ui| {
                            if !string_picker::menu_has_matches(items, &filter) {
                                ui.add_enabled(false, egui::Label::new("No matching functions."));
                            } else {
                                string_picker::menu_items_selected(ui, items, &filter, menu_id, Some(value), &mut picked);
                            }
                        });
                    });
                },
            );
        });
    });
    ui.data_mut(|data| {
        data.insert_temp(filter_id, filter);
        data.insert_temp(was_open_id, popup_drawn);
    });
    if let Some(picked) = picked {
        *value = picked;
        return true;
    }
    false
}

fn master_label(master: EngineMasterType) -> &'static str {
    match master {
        EngineMasterType::Basic => "basic",
        EngineMasterType::Curve => "curve",
        EngineMasterType::Periodic => "periodic",
        EngineMasterType::Exponent => "exponent",
        EngineMasterType::Transition => "transition",
    }
}

fn foundation_master_type_combo(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
) -> bool {
    let current = editor.master_type();
    if !editable {
        foundation_input_cell(ui, master_label(current), ui.available_width());
        return false;
    }
    let mut changed = false;
    crate::app::ui_kit::ValueComboBox::from_id_salt("foundation_fn_type")
        .selected_text(master_label(current))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for master in [
                EngineMasterType::Basic,
                EngineMasterType::Curve,
                EngineMasterType::Periodic,
                EngineMasterType::Exponent,
                EngineMasterType::Transition,
            ] {
                if ui
                    .selectable_label(master == current, master_label(master))
                    .clicked()
                    && master != current
                    && editor.set_master_type(master).is_ok()
                {
                    changed = true;
                }
            }
        });
    changed
}

/// Which color graph types a field offers. Guerilla restricts them per field:
/// shader scalar animations are scalar-only, shader color animations 2/3/4-
/// color only, everything else all five.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum ColorTypeChoices {
    #[default]
    All,
    ScalarOnly,
    MultiColorOnly,
    /// A colour property on a curve: 1 to 4 colours, never scalar.
    ColorsOnly,
    /// Fixed by the property: a scalar property, or a basic colour one (which
    /// shows at most two of its colours, in the Input and Range panels).
    Locked,
}

impl ColorTypeChoices {
    pub(in crate::app) fn allows(self, kind: ColorGraphType) -> bool {
        match self {
            Self::All => true,
            Self::ScalarOnly => kind == ColorGraphType::Scalar,
            Self::MultiColorOnly => is_multi_color(kind),
            Self::ColorsOnly => kind != ColorGraphType::Scalar,
            Self::Locked => false,
        }
    }
}

fn is_multi_color(kind: ColorGraphType) -> bool {
    matches!(
        kind,
        ColorGraphType::TwoColor | ColorGraphType::ThreeColor | ColorGraphType::FourColor
    )
}

fn color_type_label(editor: &TagFunctionEditor, kind: ColorGraphType) -> &'static str {
    match editor.function().encoding() {
        FunctionEncoding::H2 => blam_tags::tag_function::h2::color_graph_type_name(kind),
        FunctionEncoding::Blob => COLOR_GRAPH_OPTIONS
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or("scalar", |(_, name)| *name),
    }
}

/// The color graph type, offering what the field allows. Moving between
/// color counts resamples the existing colors.
fn color_type_combo(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    choices: ColorTypeChoices,
    editable: bool,
) -> bool {
    let current = editor.color_graph_type();
    if choices == ColorTypeChoices::Locked {
        let label = if current == ColorGraphType::Scalar { "scalar" } else { "color" };
        foundation_input_cell(ui, label, ui.available_width());
        return false;
    }
    if !editable {
        foundation_input_cell(ui, color_type_label(editor, current), ui.available_width());
        return false;
    }
    let mut changed = false;
    crate::app::ui_kit::ValueComboBox::from_id_salt("function_color_type")
        .selected_text(color_type_label(editor, current))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (kind, _) in COLOR_GRAPH_OPTIONS {
                if !choices.allows(kind) && kind != current {
                    continue;
                }
                if ui
                    .selectable_label(kind == current, color_type_label(editor, kind))
                    .clicked()
                    && kind != current
                {
                    let resample = is_multi_color(current) && is_multi_color(kind);
                    changed |= if resample {
                        remap_editor_color_count(editor, kind)
                    } else {
                        editor.set_color_graph_type(kind).is_ok()
                    };
                }
            }
        });
    changed
}

/// Halo 2's type picker: the raw type list, as Guerilla shows it.
fn h2_function_type_combo(ui: &mut Ui, editor: &mut TagFunctionEditor, editable: bool) -> bool {
    use blam_tags::tag_function::h2::{FUNCTION_TYPES, function_type_name};
    let current = editor.function_type();
    let label = function_type_name(current);
    if !editable {
        foundation_input_cell(ui, label, ui.available_width());
        return false;
    }
    let mut changed = false;
    crate::app::ui_kit::ValueComboBox::from_id_salt("h2_function_type")
        .selected_text(label)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for kind in FUNCTION_TYPES {
                if ui
                    .selectable_label(kind == current, function_type_name(kind))
                    .clicked()
                    && kind != current
                    && editor.set_function_type(kind).is_ok()
                {
                    changed = true;
                }
            }
        });
    changed
}

/// The full function editor shown in the f() window and shared inline previews.
pub(in crate::app) fn draw_function_editor(
    ui: &mut Ui,
    view: &mut FunctionView,
    editable: bool,
    selected_graph: &mut usize,
    selected_point: &mut usize,
    color_popup: &mut Option<MaterialColorPopup>,
) -> bool {
    draw_function_editor_contents(
        ui,
        view,
        editable,
        selected_graph,
        selected_point,
        color_popup,
        true,
    )
}

pub(in crate::app) fn draw_inline_mapping_function_editor(
    ui: &mut Ui,
    view: &mut FunctionView,
    editable: bool,
    selected_graph: &mut usize,
    selected_point: &mut usize,
    color_popup: &mut Option<MaterialColorPopup>,
) -> bool {
    draw_function_editor_contents(
        ui,
        view,
        editable,
        selected_graph,
        selected_point,
        color_popup,
        false,
    )
}

/// The function editor's selection and graph view, kept between frames: the
/// selected graph (of a two-graph function) and point, and the graph's zoom.
struct GraphSelection<'a> {
    graph: &'a mut usize,
    point: &'a mut usize,
    view: &'a mut FunctionGraphView,
}

fn draw_function_type_row(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    color_types: ColorTypeChoices,
    selection: GraphSelection<'_>,
    rail_width: f32,
) -> bool {
    let GraphSelection { graph: selected_graph, point: selected_point, view: graph_view } = selection;
    let mut changed = false;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.vertical(|ui| {
            ui.set_width(FUNCTION_GRAPH_SIZE.x);
            ui.label(RichText::new("Function Type").strong().color(text_dark()));
            ui.horizontal(|ui| {
                let has_options = editor.function().as_blob().is_some()
                    && editor.master_type() == EngineMasterType::Curve;
                // Basic has no zoom button, so its type picker takes the room.
                let zoom = editor.master_type() != EngineMasterType::Basic;
                let width = FUNCTION_GRAPH_SIZE.x
                    - if zoom { 32.0 } else { 0.0 }
                    - if has_options { 32.0 } else { 0.0 };
                let retyped = ui
                    .scope(|ui| {
                        ui.set_width(width);
                        match editor.function().encoding() {
                            FunctionEncoding::Blob => {
                                foundation_master_type_combo(ui, editor, editable)
                            }
                            FunctionEncoding::H2 => h2_function_type_combo(ui, editor, editable),
                        }
                    })
                    .inner;
                if retyped {
                    *selected_graph = 0;
                    *selected_point = 0;
                    changed = true;
                }
                // Basic/constant functions render their output controls without
                // a graph, so its view settings do not apply to this type.
                if editor.master_type() != EngineMasterType::Basic {
                    icon_menu_button(ui, ButtonIcon::Find, "Zoom and grid", |ui| {
                        plain_railed_slider(
                            ui,
                            egui::Slider::new(&mut graph_view.zoom_percent, 50.0..=100.0)
                                .text("Zoom")
                                .suffix("%")
                                .step_by(1.0),
                            true,
                            editor_bg(),
                        );
                        ui.separator();
                        ui.label(RichText::new("Grid").color(text_dark().gamma_multiply(0.5)));
                        for (grid, label) in [
                            (FunctionGrid::Off, "Off"),
                            (FunctionGrid::Ten, "10×10"),
                            (FunctionGrid::Twenty, "20×20"),
                        ] {
                            ui.scope(|ui| {
                                ui.spacing_mut().button_padding = Vec2::new(BUTTON_TEXT_PADDING_X, 2.0);
                                if ui
                                    .add(egui::Button::selectable(graph_view.grid == grid, label))
                                    .clicked()
                                {
                                    graph_view.grid = grid;
                                }
                            });
                        }
                    });
                }
                if has_options {
                    icon_menu_button(ui, ButtonIcon::Other, "Curve options", |ui| {
                        changed |=
                            draw_curve_panel(ui, editor, editable, selected_graph, selected_point);
                    });
                }
            });
        });
        ui.vertical(|ui| {
            ui.set_width(rail_width);
            ui.label(RichText::new("Output Type").strong().color(text_dark()));
            changed |= color_type_combo(ui, editor, color_types, editable);
        });
    });
    changed
}

fn draw_function_editor_contents(
    ui: &mut Ui,
    view: &mut FunctionView,
    editable: bool,
    selected_graph: &mut usize,
    selected_point: &mut usize,
    color_popup: &mut Option<MaterialColorPopup>,
    show_wrapper: bool,
) -> bool {
    let mut changed = false;
    let mut editor = TagFunctionEditor::from_function(view.function.clone());
    let graph_view_id = ui.scope_id().with("function_graph_view");
    let mut graph_view = ui
        .data(|data| data.get_temp::<FunctionGraphView>(graph_view_id))
        .unwrap_or_default();
    ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
    let input_editable = editable
        && view
            .edit
            .as_ref()
            .is_some_and(|paths| !paths.input_name.is_empty());
    let range_editable = editable
        && view
            .edit
            .as_ref()
            .is_some_and(|paths| !paths.range_name.is_empty());
    let time_editable = editable
        && view
            .edit
            .as_ref()
            .is_some_and(|paths| !paths.time_period.is_empty());
    // Most functions (particle properties, beams, lights, GUI animations...)
    // take their input and range from elsewhere and have no name or time
    // period fields of their own; only show the ones the tag has.
    let (has_input, has_range, has_time) = function_wrapper_fields(view);

    // The type decides what the panels and graph below show, so it leads.
    changed |= draw_function_type_row(
        ui,
        &mut editor,
        editable,
        view.color_types,
        GraphSelection { graph: &mut *selected_graph, point: &mut *selected_point, view: &mut graph_view },
        FUNCTION_RAIL_WIDTH,
    );
    if show_wrapper {
        ui.add_space(4.0);
        egui::Frame::new()
            .inner_margin(4.0)
            .corner_radius(4.0)
            .stroke(Stroke::new(1.0, foundation_input_edge()))
            .show(ui, |ui| {
                ui.columns(2, |columns| {
                    let mut input_height = 0.0;
                    for (slot, column) in columns.iter_mut().enumerate() {
                        let fill = if slot == 0 {
                            graph_curve_fill(0)
                        } else {
                            graph_curve_fill(1)
                        };
                        let panel = egui::Frame::new()
                            .fill(fill)
                            .corner_radius(4.0)
                            .inner_margin(8.0)
                            .show(column, |ui| {
                                // Fill the column even with no name box to widen it.
                                ui.set_min_width(ui.available_width());
                                if slot == 1 {
                                    ui.set_min_height(input_height);
                                }
                                if slot == 0 {
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(24.0);
                                        ui.label(
                                            RichText::new("Input").strong().color(text_dark()),
                                        );
                                    });
                                    if has_input {
                                        ui.horizontal(|ui| {
                                            changed |= function_name_input(
                                                ui,
                                                "foundation_fn_input",
                                                &mut view.input_name,
                                                input_editable,
                                                view.function_inputs.as_deref(),
                                            );
                                        });
                                    }
                                } else {
                                    let mut ranged = editor.is_ranged();
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(24.0);
                                        if ui
                                            .add_enabled(
                                                editable,
                                                ThemedCheckbox::without_text(&mut ranged),
                                            )
                                            .changed()
                                            && set_function_ranged(&mut editor, ranged)
                                        {
                                            *selected_graph = (*selected_graph)
                                                .min(editor.graph_count().saturating_sub(1));
                                            changed = true;
                                        }
                                        ui.label(
                                            RichText::new("Range").strong().color(text_dark()),
                                        );
                                    });
                                    if has_range {
                                        ui.horizontal(|ui| {
                                            changed |= function_name_input(
                                                ui,
                                                "foundation_fn_range",
                                                &mut view.range_name,
                                                ranged && range_editable,
                                                view.function_inputs.as_deref(),
                                            );
                                        });
                                    }
                                }
                                if slot < editor.graph_count() {
                                    changed |= draw_function_slot(ui, &mut editor, editable, slot);
                                }
                            });
                        if slot == 0 {
                            input_height = (panel.response.rect.height() - 16.0).max(0.0);
                        }
                    }
                });
            });
    } else if matches!(
        editor.master_type(),
        EngineMasterType::Periodic | EngineMasterType::Exponent | EngineMasterType::Transition
    ) {
        ui.add_space(4.0);
        ui.columns(editor.graph_count(), |columns| {
            for (slot, column) in columns.iter_mut().enumerate() {
                changed |= draw_function_slot(column, &mut editor, editable, slot);
            }
        });
    }
    ui.data_mut(|data| data.insert_temp(graph_view_id, graph_view));
    let master = editor.master_type();
    if master == EngineMasterType::Basic {
        // A constant's value is its output range (min, and max when ranged).
        // As wide as the rail beside a graph, not the whole editor.
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width(FUNCTION_RAIL_WIDTH);
            changed |= draw_foundation_right_rail(ui, &mut editor, editable, color_popup, None);
        });
        ui.add_space(6.0);
        if show_wrapper && has_time {
            changed |=
                draw_function_time_period(ui, &mut view.time_period_in_seconds, time_editable);
        }
        if changed {
            view.function = editor.into_function();
        }
        return changed;
    }

    let mut time = (show_wrapper && has_time)
        .then_some((&mut view.time_period_in_seconds, time_editable));
    changed |= draw_function_graph_section(
        ui,
        &mut editor,
        editable,
        GraphSelection { graph: &mut *selected_graph, point: &mut *selected_point, view: &mut graph_view },
        color_popup,
        &mut time,
        GraphSectionLayout { show_wrapper, rail_width: FUNCTION_RAIL_WIDTH },
    );
    ui.add_space(8.0);
    draw_function_shortcuts(ui, &editor, editable);

    ui.data_mut(|data| data.insert_temp(graph_view_id, graph_view));
    if changed {
        view.function = editor.into_function();
    }
    changed
}

/// How a function's graph section is laid out: whether it sits in the
/// editor's wrapper (an inline graph, outside one, gets the preview strip
/// under it), and the width of the rail beside the graph.
#[derive(Clone, Copy)]
struct GraphSectionLayout {
    show_wrapper: bool,
    rail_width: f32,
}

/// The graph, its Max/Min (or colour) rail and the selected-point box, with
/// the preview strip under an inline graph and the shortcut hints below.
fn draw_function_graph_section(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    selection: GraphSelection<'_>,
    color_popup: &mut Option<MaterialColorPopup>,
    time: &mut Option<(&mut f32, bool)>,
    layout: GraphSectionLayout,
) -> bool {
    let GraphSelection { graph: selected_graph, point: selected_point, view: graph_view } = selection;
    let GraphSectionLayout { show_wrapper, rail_width } = layout;
    let mut changed = false;
    let master = editor.master_type();
    ui.add_space(4.0);
    let mut preview_rect = None;
    let mut selection_rect = None;
    let row = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut left_bottom = 0.0;
        let viewport = egui::Rect::from_min_size(ui.cursor().min, FUNCTION_GRAPH_SIZE)
            .shrink2(FUNCTION_PLOT_INSET);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(FUNCTION_GRAPH_SIZE.x);
            changed |= draw_foundation_graph_with_preview(
                ui,
                editor,
                editable,
                selected_graph,
                selected_point,
                graph_view,
                show_wrapper,
            );
            if !show_wrapper {
                ui.add_space(8.0);
                preview_rect = Some(
                    ui.allocate_exact_size(Vec2::new(FUNCTION_GRAPH_SIZE.x, 52.0), Sense::hover())
                        .0,
                );
            }
            if let Some((value, time_editable)) = time.as_mut() {
                ui.add_space(8.0);
                changed |= draw_function_time_period(ui, value, *time_editable);
            }
            left_bottom = ui.min_rect().bottom();
        });
        let plot = egui::Rect::from_center_size(
            viewport.center(),
            viewport.size() * (graph_view.zoom_percent / 100.0),
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(rail_width);
            changed |= draw_foundation_right_rail(
                ui,
                editor,
                editable,
                color_popup,
                Some((plot.top(), plot.bottom())),
            );
            ui.add_space(8.0);
            let selection_top = ui.cursor().top();
            let selection_frame = egui::Frame::new()
                .inner_margin(6.0)
                .corner_radius(4.0)
                .stroke(Stroke::new(1.0, foundation_input_edge()))
                .show(ui, |ui| {
                    ui.set_width(rail_width - 14.0);
                    ui.set_min_height((left_bottom - selection_top - 14.0).max(0.0));
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.spacing_mut().interact_size.y = 20.0;
                    if master == EngineMasterType::Curve {
                        changed |= draw_curve_selection_with_view(
                            ui,
                            editor,
                            editable,
                            selected_graph,
                            selected_point,
                            *graph_view,
                        );
                    } else {
                        ui.label(RichText::new("Selected Point").color(text_dark()));
                        ui.add_space(6.0);
                        ui.label(RichText::new("No selectable points").color(subtle_dark()));
                    }
                });
            selection_rect = Some(selection_frame.response.rect);
        });
    });

    if let Some(mut rect) = preview_rect {
        if let Some(selection) = selection_rect {
            rect.min.y = selection.top();
        }
        rect.max.y = row.response.rect.bottom();
        let width =
            (FUNCTION_GRAPH_SIZE.x - FUNCTION_PLOT_INSET.x * 2.0) * graph_view.zoom_percent / 100.0;
        draw_function_preview_container(ui.painter(), rect, width, editor.function());
    }

    changed
}

fn draw_function_shortcuts(
    ui: &mut Ui,
    editor: &TagFunctionEditor,
    editable: bool,
) {
    let curve = editor.master_type() == EngineMasterType::Curve;
    let can_add = editable
        && curve
        && (editor.function().as_blob().is_some() || editor.curve_points_are_editable_structure());
    let can_remove = can_add;
    let paired_handles = editable && curve && editor.function().as_blob().is_some();
    let can_snap = editable && curve;
    egui::Frame::new()
        .inner_margin(8.0)
        .corner_radius(4.0)
        .fill(foundation_group_bg())
        .stroke(Stroke::new(1.0, foundation_input_edge()))
        .show(ui, |ui| {
            ui.set_width(FUNCTION_GRAPH_SIZE.x + 8.0 + 150.0 - 18.0);
            ui.spacing_mut().interact_size.y = 16.0;
            ui.spacing_mut().item_spacing = Vec2::new(16.0, 2.0);
            if can_snap || can_add || can_remove {
                ui.horizontal_wrapped(|ui| {
                    if can_snap {
                        function_shortcut_hint(ui, "Ctrl + Drag", "Snap to selected grid");
                    }
                    if can_add {
                        function_shortcut_hint(ui, "Shift + Click", "Add point");
                    }
                    if can_remove {
                        function_shortcut_hint(ui, "Alt + Click", "Remove point");
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                if paired_handles {
                    function_shortcut_hint(ui, "Shift + Drag", "Mirror angle & length");
                    function_shortcut_hint(ui, "Alt + Drag", "Decouple angle");
                }
                function_shortcut_hint(ui, "Scroll Wheel", "Zoom");
            });
        });
}

fn function_shortcut_hint(ui: &mut Ui, keys: &str, action: &str) {
    let mut text = egui::text::LayoutJob::default();
    let regular = egui::TextStyle::Small.resolve(ui.style());
    let bold = bold_font(regular.size);
    // Standalone UI contexts may not install the app's named font families.
    let key_font = if ui.fonts(|fonts| fonts.families().contains(&bold.family)) {
        bold
    } else {
        regular
    };
    RichText::new(format!("{keys}: "))
        .font(key_font)
        .color(text_dark())
        .append_to(
            &mut text,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    RichText::new(action).small().color(text_dark()).append_to(
        &mut text,
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
}
/// Whether the function has an input name, a range name and a time period of
/// its own to show. With write paths, a field shows when the tag has it; a
/// read-only view (no paths) shows whatever it carries a value for.
fn function_wrapper_fields(view: &FunctionView) -> (bool, bool, bool) {
    match &view.edit {
        Some(paths) => (
            !paths.input_name.is_empty(),
            !paths.range_name.is_empty(),
            !paths.time_period.is_empty(),
        ),
        None => (
            !view.input_name.is_empty(),
            !view.range_name.is_empty(),
            view.time_period_in_seconds != 0.0,
        ),
    }
}

fn draw_function_time_period(ui: &mut Ui, value: &mut f32, editable: bool) -> bool {
    // Include the frame's horizontal padding and 1pt border in the graph width.
    let content_width = FUNCTION_GRAPH_SIZE.x - 22.0;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(10, 4))
        .corner_radius(4.0)
        .stroke(Stroke::new(1.0, foundation_input_edge()))
        .show(ui, |ui| {
            ui.set_width(content_width);
            ui.allocate_ui_with_layout(
                Vec2::new(content_width, 24.0),
                egui::Layout::left_to_right(egui::Align::Center)
                    .with_main_align(egui::Align::Min),
                |ui| {
                ui.label(RichText::new("Time Period").color(text_dark()));
                let changed = ui
                    .add_enabled_ui(editable, |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new((ui.available_width() - 65.0).max(40.0), 24.0),
                            egui::Layout::left_to_right(egui::Align::Center)
                                .with_main_align(egui::Align::Min)
                                .with_main_justify(true),
                            |ui| {
                                ui.add(egui::DragValue::new(value).speed(0.1).range(0.0..=f32::MAX))
                            },
                        )
                        .inner
                        .changed()
                    })
                    .inner;
                ui.label(RichText::new("seconds").color(subtle_dark()));
                changed
            })
            .inner
        })
        .inner
}

fn draw_foundation_right_rail(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    color_popup: &mut Option<MaterialColorPopup>,
    plot_bounds: Option<(f32, f32)>,
) -> bool {
    let mut changed = false;
    let scalar = editor.clamp_range().is_some();
    let mut draw_rail = |ui: &mut Ui| {
        if let Some((mut min, mut max)) = editor.clamp_range() {
            align_function_rail_row(ui, plot_bounds, 0, 2, ui.spacing().interact_size.y);
            if labeled_function_bound(ui, "Max", &mut max, editable) {
                changed |= editor.set_clamp_range(min, max).is_ok();
            }
            align_function_rail_row(ui, plot_bounds, 1, 2, ui.spacing().interact_size.y);
            if labeled_function_bound(ui, "Min", &mut min, editable) {
                changed |= editor.set_clamp_range(min, max).is_ok();
            }
        } else {
            let count = editor.color_count();
            for (row, index) in (0..count).rev().enumerate() {
                let Some(argb) = editor.get_color(index) else {
                    continue;
                };
                let alpha = (argb >> 24) as u8;
                let color = color32_from_argb(argb);
                align_function_rail_row(ui, plot_bounds, row, count, 24.0);
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width().max(96.0), 24.0),
                    if editable {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                paint_color_preview(ui, rect, color);
                if response.clicked() {
                    *color_popup = Some(
                        MaterialColorPopup::new(
                            &format!("Function color {}", index + 1),
                            color.r() as f32 / 255.0,
                            color.g() as f32 / 255.0,
                            color.b() as f32 / 255.0,
                            1.0,
                        )
                        .with_function_draft_color(FunctionDraftColorTarget::Logical(index), alpha),
                    );
                }
            }
        }
    };
    ui.vertical(|ui| {
        if plot_bounds.is_some() {
            egui::Frame::new()
                .inner_margin(4.0)
                .corner_radius(4.0)
                .stroke(Stroke::new(1.0, foundation_input_edge()))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(if scalar { 110.0 } else { 24.0 }));
                    // Frame padding and stroke add 10pt to the content height.
                    ui.set_min_height(FUNCTION_GRAPH_SIZE.y - 10.0);
                    draw_rail(ui);
                });
        } else {
            draw_rail(ui);
        }
    });
    changed
}

fn align_function_rail_row(
    ui: &mut Ui,
    plot_bounds: Option<(f32, f32)>,
    row: usize,
    count: usize,
    height: f32,
) {
    if let Some((top, bottom)) = plot_bounds {
        // Keep the first/last fields inside the plot edges, with intermediate
        // fields centered at equally spaced positions along the gradient.
        let position = if count > 1 { row as f32 / (count - 1) as f32 } else { 0.0 };
        let y = egui::lerp(top..=(bottom - height), position);
        ui.add_space((y - ui.cursor().top()).max(0.0));
    }
}

/// Returns whether the color graph type changed (it does not when the
/// function is not editable).
fn remap_editor_color_count(editor: &mut TagFunctionEditor, target: ColorGraphType) -> bool {
    let old = (0..editor.color_count())
        .filter_map(|index| editor.get_color(index))
        .collect::<Vec<_>>();
    if editor.set_color_graph_type(target).is_err() {
        return false;
    }
    let count = editor.color_count();
    for index in 0..count {
        let t = if count <= 1 {
            0.0
        } else {
            index as f32 / (count - 1) as f32
        };
        let argb = sample_argb_stops(&old, t);
        let _ = editor.set_color(index, argb);
    }
    true
}

fn sample_argb_stops(stops: &[u32], t: f32) -> u32 {
    if stops.is_empty() {
        return 0;
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let position = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let index = position.floor() as usize;
    let next = (index + 1).min(stops.len() - 1);
    let local = position - index as f32;
    let lerp = |shift: u32| {
        let a = ((stops[index] >> shift) & 0xff) as f32;
        let b = ((stops[next] >> shift) & 0xff) as f32;
        (a + (b - a) * local).round() as u32
    };
    (lerp(24) << 24) | (lerp(16) << 16) | (lerp(8) << 8) | lerp(0)
}

pub(super) fn set_editor_flag(editor: &mut TagFunctionEditor, flag: u8, value: bool) {
    let mut function = editor.function().clone();
    if let Some(blob) = function.as_blob_mut() {
        blob.set_flag(flag, value);
        *editor = TagFunctionEditor::from_function(function);
    }
}

fn labeled_function_bound(ui: &mut Ui, label: &str, value: &mut f32, editable: bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{label}:"))
                .color(text_dark())
                .small(),
        );
        let id = ui.make_persistent_id(("function_output_bound", label));
        let draft_id = id.with("draft");
        // Escape clears egui's focus before widgets draw. Remember the prior
        // focus so that this focus loss discards the draft instead of committing.
        let cancelled = ui.memory(|memory| memory.has_focus(id) || memory.had_focus_last_frame(id))
            && ui.input(|input| input.key_pressed(egui::Key::Escape));
        let mut text = ui.data(|data| data.get_temp::<String>(draft_id))
            .unwrap_or_else(|| value.to_string());
        let invalid = text.trim().parse::<f32>().ok().filter(|v| v.is_finite()).is_none();
        ui.spacing_mut().item_spacing.x = 2.0;
        let field_width = (ui.available_width() - 20.0 - ui.spacing().item_spacing.x).max(24.0);
        let response = crate::app::editor::fields::foundation_value_cell_with_error_and_corners(
            ui, &mut text, field_width, id, editable, invalid,
            egui::CornerRadius { nw: 2, sw: 2, ne: 0, se: 0 },
        );
        if cancelled {
            response.surrender_focus();
        } else if editable && crate::app::editor::fields::lost_focus_once(&response)
            && let Ok(parsed) = text.trim().parse::<f32>()
            && parsed.is_finite() && parsed != *value
        {
            *value = parsed;
            changed = true;
        }
        let step = function_bound_stepper(ui, id, editable);
        if step != 0.0 {
            let base = text.trim().parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(*value);
            let next = base + step;
            if next.is_finite() && next != *value {
                *value = next;
                changed = true;
            }
            response.surrender_focus();
        }
        // Preserve partial numbers (e.g. a minus sign) until the edit ends.
        if editable && response.has_focus() && !cancelled && step == 0.0 {
            ui.data_mut(|data| data.insert_temp(draft_id, text));
        } else {
            ui.data_mut(|data| data.remove::<String>(draft_id));
        }
    });
    changed
}

fn function_bound_stepper(ui: &mut Ui, id: egui::Id, editable: bool) -> f32 {
    crate::app::editor::fields::value_stepper(ui, id, editable, "Increase by 1", "Decrease by 1")
}

fn draw_curve_selection_with_view(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    selected_graph: &mut usize,
    selected_point: &mut usize,
    graph_view: FunctionGraphView,
) -> bool {
    let mut changed = false;
    let selection_bottom = ui.min_rect().bottom();
    let graph = (*selected_graph).min(editor.graph_count().saturating_sub(1));
    let point_count = editor.curve_control_point_count(graph).unwrap_or(0);
    *selected_point = (*selected_point).min(point_count.saturating_sub(1));
    if let Some((mut x, mut y)) = editor.curve_control_point(graph, *selected_point) {
        ui.horizontal(|ui| {
            let (marker, marker_response) =
                ui.allocate_exact_size(Vec2::splat(12.0), Sense::click());
            draw_function_selection_marker(
                ui.painter(),
                marker.center(),
                editor,
                graph,
                *selected_point,
            );
            let point_kind = if function_point_is_on_curve(editor, graph, *selected_point) {
                "Point"
            } else {
                "Curve handle"
            };
            if marker_response
                .on_hover_text(format!(
                    "{point_kind} on the {} curve. Click to switch curves.",
                    if graph == 0 { "green" } else { "red" }
                ))
                .clicked()
            {
                *selected_graph = (graph + 1) % editor.graph_count().max(1);
            }
            ui.label(RichText::new("Selected Point").color(text_dark()));
        });
        let x_movable = editor.curve_point_x_movable(graph, *selected_point);
        if grouped_function_drag(ui, "X", &mut x, editable && x_movable) {
            changed |= move_function_point_in_view(
                editor,
                graph,
                *selected_point,
                (x, y),
                ui.input(|input| input.modifiers),
                graph_view,
            );
            if let Some(value) = editor.curve_control_point(graph, *selected_point) {
                (x, y) = value;
            }
        }
        if grouped_function_drag(ui, "Y", &mut y, editable) {
            changed |= move_function_point_in_view(
                editor,
                graph,
                *selected_point,
                (x, y),
                ui.input(|input| input.modifiers),
                graph_view,
            );
        }
        if let Some(segment) = function_join_segment(editor, graph, *selected_point) {
            let mode = function_join_mode(editor, graph, segment);
            let curved_join = [segment - 1, segment].into_iter().all(|index| {
                editor
                    .curve_segment_type(graph, index)
                    .is_some_and(|kind| kind != CurveSegmentType::Linear)
            });
            ui.add_space(
                (selection_bottom - ui.cursor().top() - ui.spacing().interact_size.y).max(4.0),
            );
            ui.horizontal(|ui| {
                for (target, label) in [
                    (CurvePointMode::Corner, "Corner"),
                    (CurvePointMode::Smooth, "Smooth"),
                ] {
                    if ui
                        .add_enabled(
                            editable && curved_join,
                            egui::Button::selectable(mode == target, label),
                        )
                        .clicked()
                        && mode != target
                        && set_function_join_mode(editor, graph, segment, target, graph_view)
                    {
                        changed = true;
                    }
                }
            });
        }
    }
    changed
}

fn draw_curve_panel(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    _selected_graph: &mut usize,
    _selected_point: &mut usize,
) -> bool {
    let mut changed = false;
    ui.vertical(|ui| {
        // H3+ header flags follow a separate, vertically stacked section.
        if editor.function().encoding() != FunctionEncoding::H2 {
            ui.label(RichText::new("Curve Options").color(text_dark().gamma_multiply(0.5)));
            let mut clamped = editor.is_clamped();
            if ui
                .add_enabled(editable, ThemedCheckbox::new(&mut clamped, "Clamped"))
                .changed()
            {
                set_editor_flag(editor, FunctionFlags::CLAMPED, clamped);
                changed = true;
            }
            let mut cyclic = editor.is_cyclic();
            if ui
                .add_enabled(editable, ThemedCheckbox::new(&mut cyclic, "Cyclic"))
                .changed()
            {
                set_function_cyclic(editor, cyclic);
                changed = true;
            }
            let mut exclusion = editor.is_exclusion();
            if ui
                .add_enabled(editable, ThemedCheckbox::new(&mut exclusion, "Exclusion"))
                .changed()
            {
                set_editor_flag(editor, FunctionFlags::EXCLUSION, exclusion);
                if exclusion
                    && editor.function().as_blob().is_some_and(|blob| {
                        blob.exclusion_min() == 0.0 && blob.exclusion_max() == 0.0
                    })
                {
                    set_function_exclusion_bounds(editor, 0.25, 0.75);
                }
                changed = true;
            }
            if exclusion {
                ui.label(
                    RichText::new(format!(
                        "range {:.3} – {:.3}",
                        editor
                            .function()
                            .as_blob()
                            .map_or(0.0, BlobFunction::exclusion_min),
                        editor
                            .function()
                            .as_blob()
                            .map_or(0.0, BlobFunction::exclusion_max)
                    ))
                    .color(subtle_dark())
                    .small(),
                );
            }
        }
    });
    changed
}

fn draw_function_slot(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    slot: usize,
) -> bool {
    let mut changed = false;
    ui.add_space(4.0);
    match editor.master_type() {
        EngineMasterType::Periodic => {
            let names = editor.periodic_functions();
            let Some(mut params) = editor.periodic_params(slot) else {
                return false;
            };
            ui.label(RichText::new("Function").color(text_dark()).strong());
            let mut slot_changed = periodic_function_combo(ui, slot, &mut params, names, editable);
            ui.columns(2, |columns| {
                slot_changed |= stacked_function_drag(
                    &mut columns[0],
                    "Frequency",
                    &mut params.frequency,
                    editable,
                );
                slot_changed |= stacked_function_drag(&mut columns[1], "Phase", &mut params.phase, editable);
            });
            slot_changed |= function_bounds_row(ui, &mut params.amplitude_min, &mut params.amplitude_max, editable);
            if slot_changed && editor.set_periodic_params(slot, params).is_ok() {
                changed = true;
            }
        }
        EngineMasterType::Exponent => changed |= draw_exponent_slot(ui, editor, editable, slot),
        EngineMasterType::Transition => changed |= draw_transition_slot(ui, editor, editable, slot),
        EngineMasterType::Basic | EngineMasterType::Curve => {}
    }
    changed
}

fn grouped_function_drag(ui: &mut Ui, label: &str, value: &mut f32, editable: bool) -> bool {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(24.0, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center)
                .with_main_align(egui::Align::Min)
                .with_main_justify(true),
            |ui| ui.label(RichText::new(label).color(text_dark())),
        );
        ui.add_enabled_ui(editable, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::left_to_right(egui::Align::Center)
                    .with_main_align(egui::Align::Min)
                    .with_main_justify(true),
                |ui| ui.add(egui::DragValue::new(value).speed(0.01).max_decimals(5)),
            )
            .inner
        })
        .inner
        .changed()
    })
    .inner
}

fn stacked_function_drag(ui: &mut Ui, label: &str, value: &mut f32, editable: bool) -> bool {
    ui.label(RichText::new(label).color(text_dark()));
    ui.add_enabled_ui(editable, |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 24.0),
            egui::Layout::left_to_right(egui::Align::Center)
                .with_main_align(egui::Align::Min)
                .with_main_justify(true),
            |ui| ui.add(egui::DragValue::new(value).speed(0.01).max_decimals(5)),
        )
        .inner
        .changed()
    })
    .inner
}

fn function_bounds_row(ui: &mut Ui, min: &mut f32, max: &mut f32, editable: bool) -> bool {
    let mut changed = false;
    ui.columns(2, |columns| {
        changed |= stacked_function_drag(&mut columns[0], "Min", min, editable);
        changed |= stacked_function_drag(&mut columns[1], "Max", max, editable);
    });
    changed
}

fn periodic_function_combo(
    ui: &mut Ui,
    slot: usize,
    params: &mut PeriodicParams,
    names: &[&str],
    editable: bool,
) -> bool {
    let current = params.function_index as usize;
    let label = names.get(current).copied().unwrap_or("unknown");
    let mut changed = false;
    crate::app::ui_kit::ValueComboBox::from_id_salt(("periodic_function", slot))
        .selected_text(label)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (index, label) in names.iter().enumerate() {
                if ui
                    .selectable_label_enabled(editable, index == current, *label)
                    .clicked()
                {
                    params.function_index = index as u8;
                    changed = true;
                }
            }
        });
    changed
}

fn draw_exponent_slot(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    slot: usize,
) -> bool {
    let mut changed = false;
    let Some(mut params) = editor.exponent_params(slot) else {
        return false;
    };
    let mut slot_changed = stacked_function_drag(ui, "Exponent", &mut params.exponent, editable);
    slot_changed |= function_bounds_row(ui, &mut params.amplitude_min, &mut params.amplitude_max, editable);
    if slot_changed && editor.set_exponent_params(slot, params).is_ok() {
        changed = true;
    }
    changed
}

fn draw_transition_slot(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    slot: usize,
) -> bool {
    let mut changed = false;
    let names = editor.transition_functions();
    let Some(mut params) = editor.transition_params(slot) else {
        return false;
    };
    ui.label(RichText::new("Function").color(text_dark()).strong());
    let mut slot_changed = transition_function_combo(ui, slot, &mut params, names, editable);
    slot_changed |= function_bounds_row(ui, &mut params.amplitude_min, &mut params.amplitude_max, editable);
    if slot_changed && editor.set_transition_params(slot, params).is_ok() {
        changed = true;
    }
    changed
}

fn transition_function_combo(
    ui: &mut Ui,
    slot: usize,
    params: &mut TransitionParams,
    names: &[&str],
    editable: bool,
) -> bool {
    let current = params.function_index as usize;
    let label = names.get(current).copied().unwrap_or("unknown");
    let mut changed = false;
    crate::app::ui_kit::ValueComboBox::from_id_salt(("transition_function", slot))
        .selected_text(label)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (index, label) in names.iter().enumerate() {
                if ui
                    .selectable_label_enabled(editable, index == current, *label)
                    .clicked()
                {
                    params.function_index = index as u8;
                    changed = true;
                }
            }
        });
    changed
}

/// One of a property's variable fields (Input, Range, Output Modifier and its input): the
/// option names its tag's definition gives, borrowed for the frame, the stored value, and
/// the field's write path.
#[derive(Clone, Debug)]
pub(in crate::app) struct FunctionVariable<'a> {
    pub(in crate::app) options: Vec<&'a str>,
    /// The stored value, `None` when it names no option.
    pub(in crate::app) current: Option<i64>,
    pub(in crate::app) path: String,
}

impl<'a> FunctionVariable<'a> {
    /// The chosen option's name as the editors show it and compare it, borrowed from the
    /// definition's text, so reading it every frame copies nothing.
    fn selected_name(&self) -> Option<std::borrow::Cow<'a, str>> {
        let index = usize::try_from(self.current?).ok()?;
        Some(blam_tags::option_display_name(self.options.get(index)?))
    }
}

/// The four variables stored beside a particle, beam, contrail, light volume
/// or tracer property's function. The function maps the Input variable; with
/// Range on, the Range variable picks a point between its two curves (or
/// values); the Output Modifier then adds or multiplies its own input.
#[derive(Clone, Debug)]
pub(in crate::app) struct FunctionVariables<'a> {
    pub(in crate::app) input: FunctionVariable<'a>,
    pub(in crate::app) range: FunctionVariable<'a>,
    pub(in crate::app) modifier: FunctionVariable<'a>,
    pub(in crate::app) modifier_input: FunctionVariable<'a>,
}

impl FunctionVariables<'_> {
    /// Whether the Output Modifier is Plus or Times, by option name (a blank one is none).
    pub(in crate::app) fn modifies_output(&self) -> bool {
        self.modifier
            .selected_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("plus") || name.eq_ignore_ascii_case("times"))
    }
}

/// The Max/Min rail beside a function graph, and the Output Type above it.
const FUNCTION_RAIL_WIDTH: f32 = 150.0;
/// A property box is three equal columns: Input, Range and Output, with the
/// graph and Function Type spanning the first two and the rail and Output
/// Type the third.
const VARIABLE_PANEL_WIDTH: f32 = (FUNCTION_GRAPH_SIZE.x - 8.0) / 2.0;
/// The whole width of a property box's function.
pub(in crate::app) const VARIABLE_FUNCTION_WIDTH: f32 = VARIABLE_PANEL_WIDTH * 3.0 + 16.0;
/// The widest a basic value or swatch grows inside its panel.
const VARIABLE_VALUE_WIDTH: f32 = 150.0;

/// A variable's dropdown, through the enum rows' own combo. A pick is stored in the
/// variable at once, so what it mutes follows this frame, and queued as the field's edit.
/// `muted` says why the variable does nothing right now.
fn variable_combo(
    ui: &mut Ui,
    variable: &mut FunctionVariable<'_>,
    muted: Option<&str>,
    edit: &mut FieldEditContext<'_>,
) {
    // What the closed dropdown reads: the option's label, "None" for a blank one, and
    // "NONE" for a value that names no option, as an enum row shows it.
    let name = variable.selected_name();
    let label: &str = match name.as_deref() {
        Some(label) if label.trim().is_empty() => "None",
        Some(label) => label,
        None => "NONE",
    };
    let color = if muted.is_some() { subtle_dark() } else { text_dark() };
    if !edit.editable {
        foundation_input_cell_colored(ui, label, ui.available_width(), color, muted);
        return;
    }
    let (picked, response) = crate::app::editor::fields::EnumCombo {
        options: &variable.options,
        current: variable.current,
        path: &variable.path,
        selected_label: label,
        blank_option: "None",
        color,
        width: ui.available_width(),
    }
    .show(ui, edit);
    if let Some(why) = muted {
        response.on_hover_text(why);
    }
    if let Some(picked) = picked {
        variable.current = Some(picked);
        edit.pending.push(PendingFieldEdit { path: variable.path.clone(), input: picked.to_string() });
    }
}

fn variable_panel(
    ui: &mut Ui,
    slot: usize,
    min_height: f32,
    contents: impl FnOnce(&mut Ui),
) -> f32 {
    egui::Frame::new()
        .fill(if slot == 2 { graph_output_fill() } else { graph_curve_fill(slot) })
        .corner_radius(4.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(VARIABLE_PANEL_WIDTH - 16.0);
            ui.set_min_height(min_height);
            // A frame inherits the row's layout; the panel stacks.
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                contents(ui);
            })
            .response
            .rect
            .height()
        })
        .inner
}

fn panel_heading(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.set_min_height(24.0);
        ui.label(RichText::new(text).strong().color(text_dark()));
    });
}

/// A basic function's value (`max` picks the second, ranged one): a number
/// box for a scalar property, a swatch for a colour one.
fn basic_value(
    ui: &mut Ui,
    editor: &mut TagFunctionEditor,
    editable: bool,
    max: bool,
    color_popup: &mut Option<MaterialColorPopup>,
) -> bool {
    let mut changed = false;
    // Input's and Range's Value boxes are the same widget twice over: each
    // needs ids of its own.
    ui.push_id(("basic value", max), |ui| {
        ui.set_max_width(VARIABLE_VALUE_WIDTH);
        if let Some((mut min, mut max_value)) = editor.clamp_range() {
            let value = if max { &mut max_value } else { &mut min };
            if labeled_function_bound(ui, "Value", value, editable) {
                changed |= editor.set_clamp_range(min, max_value).is_ok();
            }
            return;
        }
        let count = editor.color_count();
        let index = if max { count.saturating_sub(1) } else { 0 };
        let Some(argb) = editor.get_color(index) else {
            return;
        };
        let color = color32_from_argb(argb);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(VARIABLE_VALUE_WIDTH, 24.0),
            if editable { Sense::click() } else { Sense::hover() },
        );
        paint_color_preview(ui, rect, color);
        if response.clicked() {
            *color_popup = Some(
                MaterialColorPopup::new(
                    &format!("Function color {}", index + 1),
                    color.r() as f32 / 255.0,
                    color.g() as f32 / 255.0,
                    color.b() as f32 / 255.0,
                    1.0,
                )
                .with_function_draft_color(FunctionDraftColorTarget::Logical(index), (argb >> 24) as u8),
            );
        }
    });
    changed
}

/// Range on a basic colour needs two colours to pick between: a ranged
/// 1-colour constant always gives its first.
fn set_variable_function_ranged(editor: &mut TagFunctionEditor, ranged: bool) -> bool {
    if !set_function_ranged(editor, ranged) {
        return false;
    }
    if ranged
        && editor.master_type() == EngineMasterType::Basic
        && editor.color_graph_type() == ColorGraphType::OneColor
    {
        remap_editor_color_count(editor, ColorGraphType::TwoColor);
    }
    true
}

/// A property's function with the variables that feed it, laid out as one
/// group: the type row, then Input | Range | Output panels holding the
/// variables (and a basic function's values), then the graph for any other
/// type. `view.color_types` is what the property offers: [`ColorTypeChoices::ColorsOnly`]
/// for a colour property, [`ColorTypeChoices::Locked`] for a scalar one; a basic function
/// is locked either way. A variable picked is queued as its field's edit; returns whether
/// the function changed.
pub(in crate::app) fn draw_variable_function_editor(
    ui: &mut Ui,
    view: &mut FunctionView,
    variables: &mut FunctionVariables<'_>,
    selected_graph: &mut usize,
    selected_point: &mut usize,
    color_popup: &mut Option<MaterialColorPopup>,
    edit: &mut FieldEditContext<'_>,
) -> bool {
    let editable = edit.editable;
    let mut changed = false;
    let mut editor = TagFunctionEditor::from_function(view.function.clone());
    let graph_view_id = ui.scope_id().with("function_graph_view");
    let mut graph_view = ui
        .data(|data| data.get_temp::<FunctionGraphView>(graph_view_id))
        .unwrap_or_default();
    ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
    let basic = editor.master_type() == EngineMasterType::Basic;
    let color_types = if view.color_types == ColorTypeChoices::ColorsOnly && !basic {
        ColorTypeChoices::ColorsOnly
    } else {
        ColorTypeChoices::Locked
    };
    changed |= draw_function_type_row(
        ui,
        &mut editor,
        editable,
        color_types,
        GraphSelection { graph: &mut *selected_graph, point: &mut *selected_point, view: &mut graph_view },
        VARIABLE_PANEL_WIDTH,
    );
    let basic = editor.master_type() == EngineMasterType::Basic;
    ui.add_space(4.0);
    // The panels share the tallest one's height, measured last frame.
    let height_id = ui.scope_id().with("variable_panel_height");
    let min_height = ui.data(|data| data.get_temp::<f32>(height_id)).unwrap_or(0.0);
    let mut tallest = 0.0_f32;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let mut measure = |height: f32| tallest = tallest.max(height);
        measure(variable_panel(ui, 0, min_height, |ui| {
            panel_heading(ui, "Input");
            variable_combo(ui, &mut variables.input, None, edit);
            if basic {
                changed |= basic_value(ui, &mut editor, editable, false, color_popup);
            }
        }));
        measure(variable_panel(ui, 1, min_height, |ui| {
            let mut ranged = editor.is_ranged();
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                if ui
                    .add_enabled(editable, ThemedCheckbox::without_text(&mut ranged))
                    .changed()
                    && set_variable_function_ranged(&mut editor, ranged)
                {
                    *selected_graph =
                        (*selected_graph).min(editor.graph_count().saturating_sub(1));
                    changed = true;
                }
                ui.label(RichText::new("Range").strong().color(text_dark()));
            });
            let ranged = editor.is_ranged();
            variable_combo(ui, &mut variables.range, (!ranged).then_some("Only used with Range on"), edit);
            if basic && ranged {
                changed |= basic_value(ui, &mut editor, editable, true, color_popup);
            }
        }));
        measure(variable_panel(ui, 2, min_height, |ui| {
            panel_heading(ui, "Output");
            variable_combo(ui, &mut variables.modifier, None, edit);
            let modifies = variables.modifies_output();
            variable_combo(
                ui,
                &mut variables.modifier_input,
                (!modifies).then_some("Only used with Plus or Times"),
                edit,
            );
        }));
    });
    if (tallest - min_height).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(height_id, tallest));
        ui.ctx().request_repaint();
    }
    if !basic {
        if matches!(
            editor.master_type(),
            EngineMasterType::Periodic | EngineMasterType::Exponent | EngineMasterType::Transition
        ) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for slot in 0..editor.graph_count() {
                    ui.vertical(|ui| {
                        ui.set_width(VARIABLE_PANEL_WIDTH);
                        changed |= draw_function_slot(ui, &mut editor, editable, slot);
                    });
                }
            });
        }
        ui.add_space(4.0);
        changed |= draw_function_graph_section(
            ui,
            &mut editor,
            editable,
            GraphSelection { graph: &mut *selected_graph, point: &mut *selected_point, view: &mut graph_view },
            color_popup,
            &mut None,
            GraphSectionLayout { show_wrapper: false, rail_width: VARIABLE_PANEL_WIDTH },
        );
    }
    ui.data_mut(|data| data.insert_temp(graph_view_id, graph_view));
    if changed {
        view.function = editor.into_function();
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_curve_selection(
        ui: &mut Ui,
        editor: &mut TagFunctionEditor,
        editable: bool,
        selected_graph: &mut usize,
        selected_point: &mut usize,
    ) -> bool {
        draw_curve_selection_with_view(
            ui,
            editor,
            editable,
            selected_graph,
            selected_point,
            FunctionGraphView::default(),
        )
    }

    #[test]
    fn inline_graph_output_bounds_accept_typed_values() {
        check_graph_bounds(false);
    }

    #[test]
    fn inline_graph_output_bounds_escape_discards_typed_values() {
        check_graph_bounds(true);
    }

    fn check_graph_bounds(cancel: bool) {
        check_inline_graph_output_bounds(GameId::Halo2, *b"bipd", "functions[0]/default function/data", h2_editor(FunctionType::Spline), cancel);
        check_inline_graph_output_bounds(GameId::Halo2, *b"nhdt", "bitmap widgets[0]/effect[0]/function/data", h2_editor(FunctionType::Spline), cancel);
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        check_inline_graph_output_bounds(GameId::Halo3, *b"bipd", "functions[0]/default function/data", editor, cancel);
    }

    fn check_inline_graph_output_bounds(game: GameId, group: [u8; 4], path: &str, editor: TagFunctionEditor, cancel: bool) {
        let ctx = egui::Context::default();
        let view = std::cell::RefCell::new(FunctionView::from_function(editor.into_function()));
        let frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 900.0))),
            ..Default::default()
        }, |ui| {
            ui.set_width(623.0);
            crate::app::editor::fields::with_test_edit_context(|edit| {
                edit.game = Some(game);
                edit.group_tag = u32::from_be_bytes(group);
                crate::app::editor::fields::draw_foundation_inline_function_row(
                    ui, "Default Function", view.borrow().clone(), 0,
                    path, edit,
                );
                for op in edit.h2_shader_param_ops.iter() {
                    if let H2ShaderParamOp::EditFunctionData { data, .. } = op {
                        view.borrow_mut().function = h2_tag_function(data).unwrap();
                    }
                }
                for op in edit.pending.iter() {
                    let bytes = crate::core::document::value::decode_hex(&op.input).unwrap();
                    view.borrow_mut().function = TagFunction::parse(&bytes).unwrap();
                }
            });
        });
        for (label, value, expected) in [("Max:", "2.75", 2.75), ("Min:", "-1.25", -1.25), ("Min:", "invalid", -1.25)] {
            let before = view.borrow().function.to_bytes();
            frame(vec![]);
            let output = frame(vec![]);
            let label_rect = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label =>
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size())),
                _ => None,
            }).unwrap();
            let pos = egui::pos2(label_rect.right() + 45.0, label_rect.center().y);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
                if pressed {
                    assert!(ctx.text_edit_focused(), "{label} should take text focus immediately on click");
                }
            }
            frame(vec![]);
            frame(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers { ctrl: true, command: true, ..Default::default() } }]);
            frame(vec![egui::Event::Text(value[..1].into())]);
            frame(vec![]);
            frame(vec![egui::Event::Text(value[1..].into())]);
            assert_eq!(view.borrow().function.to_bytes(), before, "typing should remain a draft until committed");
            frame(vec![egui::Event::Key { key: if cancel { egui::Key::Escape } else { egui::Key::Enter }, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            if cancel {
                frame(vec![]);
                assert_eq!(view.borrow().function.to_bytes(), before, "Escape must discard {label} for {game:?}");
                continue;
            }
            let range = TagFunctionEditor::from_function(view.borrow().function.clone()).clamp_range().unwrap();
            frame(vec![]);
            assert_eq!(if label == "Max:" { range.1 } else { range.0 }, expected, "typing {value} into {label} for {game:?}");
            let mut stepped = expected;
            for (up, delta) in [(true, 1.0), (false, -1.0)] {
                let output = frame(vec![]);
                let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Path(path) if path.closed && path.points.len() == 3 => {
                        let rect = egui::Rect::from_points(&path.points);
                        (rect.center().x > label_rect.right()
                            && (rect.center().y - label_rect.center().y).abs() < 13.0
                            && (rect.center().y < label_rect.center().y) == up)
                            .then_some(rect.center())
                    }
                    _ => None,
                }).expect("a stacked arrow beside the bound");
                frame(vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
                }
                frame(vec![]);
                stepped += delta;
                let range = TagFunctionEditor::from_function(view.borrow().function.clone()).clamp_range().unwrap();
                assert_eq!(if label == "Max:" { range.1 } else { range.0 }, stepped, "each arrow click changes {label} by exactly one");
            }
        }
    }

    #[test]
    fn curve_menu_has_a_heading_and_flags_without_segment_controls() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor.insert_curve_point(0, 0.5).unwrap();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            ui.set_width(220.0);
            draw_curve_panel(ui, &mut editor, true, &mut 0, &mut 0);
        });
        let text_pos = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing selection label: {label}"))
        };
        let labels = ["Curve Options", "Clamped", "Cyclic", "Exclusion"].map(text_pos);
        assert!(labels.windows(2).all(|pair| pair[0].y < pair[1].y));
        assert!((labels[1].x - labels[2].x).abs() < 1.0 && (labels[2].x - labels[3].x).abs() < 1.0);
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if matches!(text.galley.text(), "Corner" | "Smooth") || text.galley.text().starts_with("Segment "))));
    }

    #[test]
    fn selection_join_controls_appear_below_coordinates_and_edit_the_selected_join() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor
            .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
            .unwrap();
        let mut selected = insert_function_point(&mut editor, 0, 0.5).unwrap();
        editor
            .set_curve_join_mode(0, 1, CurvePointMode::Corner)
            .unwrap();
        let mut frame = |events| {
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(136.0);
                    draw_curve_selection(ui, &mut editor, true, &mut 0, &mut selected);
                },
            )
        };
        frame(vec![]);
        let output = frame(vec![]);
        let text_rect = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let smooth = text_rect("Smooth");
        assert!(text_rect("Corner").top() > text_rect("Y").bottom());
        assert!(smooth.top() > text_rect("Y").bottom());
        let pos = smooth.center();
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert_eq!(editor.curve_join_mode(0, 1), Some(CurvePointMode::Smooth));
        assert_eq!(
            TagFunctionEditor::parse(&editor.to_bytes())
                .unwrap()
                .curve_join_mode(0, 1),
            Some(CurvePointMode::Smooth)
        );
    }

    fn constant_editor() -> TagFunctionEditor {
        let mut bytes = vec![0u8; 32];
        bytes[0] = FunctionType::Constant as u8;
        bytes[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        TagFunctionEditor::parse(&bytes).expect("constant function")
    }

    fn variable<'a>(options: &[&'a str], current: i64, path: &str) -> FunctionVariable<'a> {
        FunctionVariable { options: options.to_vec(), current: Some(current), path: path.to_owned() }
    }

    fn particle_variables() -> FunctionVariables<'static> {
        let states = ["particle age", "system age", "particle random"];
        FunctionVariables {
            input: variable(&states, 0, "input variable"),
            range: variable(&states, 2, "range variable"),
            modifier: variable(&[" ", "Plus", "Times"], 0, "output modifier"),
            modifier_input: variable(&states, 1, "output modifier input"),
        }
    }

    fn property_texts(view: &mut FunctionView, color: bool) -> Vec<String> {
        let ctx = egui::Context::default();
        let mut variables = particle_variables();
        let mut frame = || crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 1000.0))),
            ..Default::default()
        }, |ui| {
            view.color_types = if color { ColorTypeChoices::ColorsOnly } else { ColorTypeChoices::Locked };
            crate::app::editor::fields::with_test_edit_context(|edit| {
                draw_variable_function_editor(ui, view, &mut variables, &mut 0, &mut 0, &mut None, edit);
            });
        });
        frame();
        frame().shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_basic_property_is_its_panels_with_its_values_and_no_graph() {
        let mut view = FunctionView::from_function(constant_editor().into_function());
        let texts = property_texts(&mut view, false);
        let count = |label: &str| texts.iter().filter(|text| *text == label).count();
        for label in ["Function Type", "Output Type", "Input", "Range", "Output", "particle age", "None"] {
            assert!(count(label) > 0, "{label} missing: {texts:?}");
        }
        assert_eq!(count("Value:"), 1, "one value unranged: {texts:?}");
        assert_eq!(count("scalar"), 1, "the output type is fixed: {texts:?}");
        assert_eq!(count("Max:") + count("Selected Point"), 0, "no rail or graph: {texts:?}");

        let mut editor = constant_editor();
        editor.set_ranged(true).unwrap();
        let mut view = FunctionView::from_function(editor.into_function());
        let texts = property_texts(&mut view, false);
        assert_eq!(texts.iter().filter(|text| *text == "Value:").count(), 2, "{texts:?}");
    }

    #[test]
    fn a_curve_property_keeps_its_variables_above_the_graph() {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        let mut view = FunctionView::from_function(editor.into_function());
        let texts = property_texts(&mut view, false);
        let has = |label: &str| texts.iter().any(|text| text == label);
        assert!(has("Selected Point") && has("Max:"), "{texts:?}");
        assert!(!has("Value:"), "{texts:?}");
        assert!(has("Output") && has("None"), "{texts:?}");
    }

    /// The engine keeps Range on through Basic (blam-tags #21): a ranged constant is two
    /// values with the range variable picking between them, as shipped particle
    /// properties use it, and the master type combo now relies on that alone.
    #[test]
    fn switching_to_basic_and_back_keeps_range() {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor.set_ranged(true).unwrap();
        editor.set_master_type(EngineMasterType::Basic).unwrap();
        assert_eq!(editor.master_type(), EngineMasterType::Basic);
        assert!(editor.is_ranged());
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        assert!(editor.is_ranged());
        assert_eq!(editor.graph_count(), 2);
    }

    #[test]
    fn range_on_a_basic_colour_gives_it_two_colours() {
        let mut bytes = vec![0u8; 32];
        bytes[0] = FunctionType::Constant as u8;
        bytes[2] = ColorGraphType::OneColor as u8;
        let mut editor = TagFunctionEditor::parse(&bytes).unwrap();
        assert!(set_variable_function_ranged(&mut editor, true));
        assert!(editor.is_ranged());
        assert_eq!(editor.color_graph_type(), ColorGraphType::TwoColor);
    }

    #[test]
    fn modifier_variable_counts_only_for_plus_or_times() {
        let mut variables = particle_variables();
        assert!(!variables.modifies_output());
        variables.modifier.current = Some(2);
        assert!(variables.modifies_output());
        variables.modifier.current = Some(1);
        assert!(variables.modifies_output(), "Plus");
        variables.modifier.current = None;
        assert!(!variables.modifies_output(), "a value naming no option");
    }

    #[test]
    fn name_and_time_period_fields_show_only_when_the_tag_has_them() {
        let painted = |paths: FunctionEditPaths| {
            let mut view = FunctionView::from_function(constant_editor().into_function()).with_edit(paths);
            let ctx = egui::Context::default();
            let mut frame = || crate::app::run_ui_test(&ctx, egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 1000.0))),
                ..Default::default()
            }, |ui| {
                draw_function_editor(ui, &mut view, true, &mut 0, &mut 0, &mut None);
            });
            frame();
            frame().shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let has = |texts: &[String], label: &str| texts.iter().any(|text| text == label);

        // A particle property's mapping: its input and range come from the
        // property's own dropdowns, and it has no time period.
        let bare = painted(crate::app::editor::fields::foundation_function_edit_paths(
            "mapping", FunctionEncoding::Blob,
        ));
        assert!(!has(&bare, "none"), "no name boxes: {bare:?}");
        assert!(!has(&bare, "Time Period"), "no time period: {bare:?}");
        assert!(has(&bare, "Range"), "the ranged toggle stays: {bare:?}");

        // A shader's animated parameter has all three.
        let mut paths = crate::app::editor::fields::foundation_function_edit_paths(
            "function", FunctionEncoding::Blob,
        );
        paths.input_name = "input name".to_owned();
        paths.range_name = "range name".to_owned();
        paths.time_period = "time period".to_owned();
        let shader = painted(paths);
        assert_eq!(shader.iter().filter(|text| *text == "none").count(), 2, "{shader:?}");
        assert!(has(&shader, "Time Period"), "{shader:?}");
    }

    #[test]
    fn input_and_range_suggestions_fill_the_textbox() {
        for id in ["foundation_fn_input", "foundation_fn_range"] {
            let ctx = egui::Context::default();
            let origin = std::cell::Cell::new(egui::Pos2::ZERO);
            let mut value = "body vitality".to_owned();
            let mut changed = false;
            let mut frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                ui.set_width(280.0);
                ui.horizontal(|ui| {
                    origin.set(ui.cursor().min);
                    changed |= function_name_input(ui, id, &mut value, true, None);
                });
            });
            frame(Vec::new());
            frame(Vec::new());
            let button = origin.get() + Vec2::new(256.0, 12.0);
            frame(vec![egui::Event::PointerMoved(button)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos: button, button: egui::PointerButton::Primary, pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            let output = frame(Vec::new());
            let suggestion = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "time" => Some(text.pos + text.galley.size() * 0.5),
                _ => None,
            }).expect("suggestions menu opens");
            frame(vec![egui::Event::PointerMoved(suggestion)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos: suggestion, button: egui::PointerButton::Primary, pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            let output = frame(Vec::new());
            assert!(!output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.text() == "distance to camera"
            )), "the menu closes after selection");
            assert_eq!(value, "time");
            assert!(changed);
        }
    }

    #[test]
    fn engine_function_catalogs_include_all_object_types_without_custom_exports() {
        let defs = crate::core::bundled::locate_definitions_root();
        for game in [GameId::Halo2, GameId::Halo3, GameId::Halo3Odst,
            GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]
        {
            let editors = crate::app::editor::fields::string_editors::string_editors(Some(&defs), Some(game)).unwrap();
            let menu = editors.built_in_function_menu().unwrap();
            for name in ["engine_power", "heat", "body_vitality"] {
                assert!(menu.picks().contains(&name), "{game:?}: {name}");
            }
            assert!(menu.items.iter().any(|item| item.text == "vehicle"));
            assert!(menu.items.iter().any(|item| item.text == "weapon"));
            assert!(menu.picks().len() > 100, "{game:?}");
            let metadata: serde_json::Value = serde_json::from_slice(
                &std::fs::read(defs.join(game.as_str()).join("_meta.json")).unwrap()).unwrap();
            for (_, names) in metadata["string_editors"]["object_function"]["lists"].as_object().unwrap() {
                for name in names.as_array().unwrap() {
                    assert!(menu.picks().contains(&name.as_str().unwrap()), "{game:?}: {name}");
                }
            }
            assert!(menu.accepts("a_custom_function_not_in_the_catalog"));
            for name in ["hud_input1", "hud_input2", "hud_input3", "hud_input4"] {
                assert_eq!(menu.picks().contains(&name), game == GameId::Halo2, "{game:?}: {name}");
            }
        }
        for game in [GameId::HaloCe, GameId::CampaignEvolved] {
            let editors = crate::app::editor::fields::string_editors::string_editors(Some(&defs), Some(game)).unwrap();
            assert!(editors.built_in_function_menu().is_none());
        }
    }

    #[test]
    fn input_and_range_search_built_in_functions_and_write_exact_ids() {
        let defs = crate::core::bundled::locate_definitions_root();
        for (game, query, expected) in [
            (GameId::Halo4, "ENGINE_TURBO", "engine_turbo"),
            (GameId::Halo2, "ENGINE_POWER", "engine_power"),
            (GameId::Halo2, "HUD_INPUT4", "hud_input4"),
        ] {
            let menu = crate::app::editor::fields::string_editors::string_editors(Some(&defs), Some(game))
                .unwrap().built_in_function_menu().unwrap();
            for id in ["foundation_fn_input", "foundation_fn_range"] {
                let ctx = egui::Context::default();
                let origin = std::cell::Cell::new(egui::Pos2::ZERO);
                let mut value = "my_custom_export".to_owned();
                let mut changed = false;
                let mut frame = |events| crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.set_width(280.0);
                    ui.horizontal(|ui| {
                        origin.set(ui.cursor().min);
                        changed |= function_name_input(ui, id, &mut value, true, Some(&menu));
                    });
                });
                let click = |pos| vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
                ];
                frame(vec![]);frame(vec![]);
                frame(click(origin.get() + Vec2::new(256.0, 12.0)));
                let output = frame(vec![]);
                assert!(output.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Search Functions")));
                // Shader input and range pickers retain the full catalog,
                // including the HUD functions alongside vehicle functions.
                frame(vec![egui::Event::Text(query.into())]);
                let output = frame(vec![]);
                let target = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == expected => Some(text.pos + text.galley.size() * 0.5),
                    _ => None,
                }).unwrap_or_else(|| panic!("{game:?}: search should find {expected} in the built-in function groups"));
                frame(click(target));
                frame(vec![]);
                drop(frame);
                assert_eq!(value, expected, "write the exact ID rather than the search query or heading");
                assert!(changed);
            }
        }
    }

    #[test]
    fn shortcut_hints_follow_available_graph_actions() {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        let hints = |editor: &TagFunctionEditor, editable| {
            let ctx = egui::Context::default();
            ctx.set_fonts(foundation_fonts());
            let output =
                crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    draw_function_shortcuts(ui, editor, editable)
                });
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    let sections = &text.galley.job.sections;
                    assert_eq!(sections[0].format.font_id.family, bold_font(12.0).family);
                    assert_ne!(sections[0].format.font_id.family, sections[1].format.font_id.family);
                }
            }
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let linear = hints(&editor, true);
        assert!(linear.contains("Ctrl + Drag") && linear.contains("Shift + Click"));
        assert!(
            linear.contains("Alt + Click")
                && linear.contains("Shift + Drag")
                && linear.contains("Alt + Drag")
        );
        assert!(
            !linear.contains("Undo") && !linear.contains("Redo") && !linear.contains("Right Click")
        );
        editor
            .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
            .unwrap();
        insert_function_point(&mut editor, 0, 0.5).unwrap();
        let curved = hints(&editor, true);
        assert_eq!(linear, curved, "curve hints stay stable as points and handles change");
        assert!(
            curved.contains("Alt + Click")
                && curved.contains("Shift + Drag")
                && curved.contains("Alt + Drag")
        );
        // Read-only on a curve, which offers clicks and drags when editable:
        // a periodic graph hides them whatever `editable` says.
        let read_only = hints(&editor, false);
        assert!(read_only.contains("Scroll Wheel"));
        assert!(!read_only.contains("Click") && !read_only.contains("Drag"), "{read_only}");
        editor.set_master_type(EngineMasterType::Periodic).unwrap();
        let periodic = hints(&editor, true);
        assert!(periodic.contains("Scroll Wheel"));
        assert!(!periodic.contains("Click") && !periodic.contains("Drag"));
    }

    #[test]
    fn inline_preview_fills_the_height_of_the_selection_panel() {
        for color_type in [ColorGraphType::Scalar, ColorGraphType::TwoColor] {
            let mut editor = constant_editor();
            editor.set_master_type(EngineMasterType::Curve).unwrap();
            editor
                .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
                .unwrap();
            let point = insert_function_point(&mut editor, 0, 0.5).unwrap();
            editor.set_color_graph_type(color_type).unwrap();
            let mut view = FunctionView::from_function(editor.into_function());
            let ctx = egui::Context::default();
            let mut frame = || {
                crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                    draw_inline_mapping_function_editor(
                        ui,
                        &mut view,
                        true,
                        &mut 0,
                        &mut point.clone(),
                        &mut None,
                    );
                })
            };
            frame();
            let output = frame();
            let frames: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.stroke.color == foundation_input_edge() => {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            let graph = frames
                .iter()
                .find(|rect| (rect.width() - 465.0).abs() < 0.1 && (rect.height() - 225.0).abs() < 0.1)
                .unwrap();
            let preview = frames
                .iter()
                .find(|rect| (rect.width() - 465.0).abs() < 0.1 && rect.top() > graph.bottom())
                .unwrap();
            let selection = frames
                .iter()
                .find(|rect| (rect.width() - 150.0).abs() < 0.1 && rect.top() > graph.bottom())
                .unwrap();
            assert!(preview.height() > 52.0);
            assert!((preview.top() - selection.top()).abs() < 0.1, "preview {preview:?}, selection {selection:?}");
            assert!((preview.bottom() - selection.bottom()).abs() < 0.1, "preview {preview:?}, selection {selection:?}");
        }
    }

    #[test]
    fn periodic_layout_keeps_parameter_columns_and_selection_placeholder() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Periodic).unwrap();
        editor.set_ranged(true).unwrap();
        editor.set_color_graph_type(ColorGraphType::ThreeColor).unwrap();
        let mut view = FunctionView::from_function(editor.into_function());
        let output = crate::app::run_ui_test(&ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(900.0, 900.0))),
            ..Default::default()
        }, |ui| {
            ui.set_width(623.0);
            draw_function_editor(ui, &mut view, true, &mut 0, &mut 0, &mut None);
        });
        let label_pos = |label: &str| output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
            _ => None,
        }).unwrap_or_else(|| panic!("missing label: {label}"));
        let frequency = label_pos("Frequency");
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "Output:")));
        // The type leads: it decides what the panels and graph below show.
        assert!(label_pos("Function Type").y < label_pos("Input").y);
        let plot = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if (rect.rect.width() - FUNCTION_GRAPH_SIZE.x).abs() < 1.0 && (rect.rect.height() - FUNCTION_GRAPH_SIZE.y).abs() < 1.0 => Some(rect.rect.shrink2(FUNCTION_PLOT_INSET)), _ => None,
        }).unwrap();
        assert!(label_pos("Function Type").y < plot.top());
        assert!((label_pos("Output Type").x - (plot.left() - 10.0 + 473.0)).abs() < 1.0);
        let phase = label_pos("Phase");
        let max = label_pos("Max");
        let min = label_pos("Min");
        assert!(phase.x > frequency.x);
        assert!((phase.y - frequency.y).abs() < 1.0);
        assert!(min.y > frequency.y);
        assert!(max.x > min.x);
        assert!((min.y - max.y).abs() < 1.0);
        assert!(label_pos("No selectable points").y > min.y);
        assert!(output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Rect(rect)
                if rect.rect.width() > 100.0 && rect.rect.height() == 24.0
                    && rect.corner_radius == ctx.global_style().visuals.widgets.inactive.corner_radius
        )), "the color rail uses wide shader color preview buttons");
    }

    #[test]
    fn argb_remap_preserves_endpoints_and_interpolates_interior() {
        let stops = [0x0010_2030, 0x8040_6080];
        assert_eq!(sample_argb_stops(&stops, 0.0), stops[0]);
        assert_eq!(sample_argb_stops(&stops, 1.0), stops[1]);
        assert_eq!(sample_argb_stops(&stops, 0.5), 0x4028_4058);
    }

    #[test]
    fn new_editor_curve_and_ranged_compacts_roundtrip() {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor.set_ranged(true).unwrap();
        editor.insert_curve_point(0, 0.5).unwrap();
        editor
            .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
            .unwrap();

        let reparsed = TagFunctionEditor::parse(&editor.to_bytes()).unwrap();
        assert_eq!(reparsed.master_type(), EngineMasterType::Curve);
        assert_eq!(reparsed.graph_count(), 2);
        assert_eq!(reparsed.curve_segment_count(0), Some(2));
        assert_eq!(
            reparsed.curve_segment_type(0, 0),
            Some(CurveSegmentType::Spline)
        );
    }

    #[test]
    fn new_editor_periodic_slots_roundtrip_independently() {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Periodic).unwrap();
        editor.set_ranged(true).unwrap();
        let first = PeriodicParams {
            function_index: 2,
            frequency: 3.0,
            phase: 0.25,
            amplitude_min: -1.0,
            amplitude_max: 2.0,
        };
        let second = PeriodicParams {
            function_index: 11,
            frequency: 0.5,
            phase: 0.75,
            amplitude_min: 4.0,
            amplitude_max: 8.0,
        };
        editor.set_periodic_params(0, first).unwrap();
        editor.set_periodic_params(1, second).unwrap();

        let reparsed = TagFunctionEditor::parse(&editor.to_bytes()).unwrap();
        assert_eq!(reparsed.periodic_params(0), Some(first));
        assert_eq!(reparsed.periodic_params(1), Some(second));
    }

    /// One frame of the function editor's graph at the origin.
    fn graph_frame(
        ctx: &egui::Context,
        editor: &mut TagFunctionEditor,
        selected: &mut (usize, usize),
        events: Vec<egui::Event>,
    ) {
        graph_frame_with_modifiers(ctx, editor, selected, events, egui::Modifiers::NONE);
    }

    fn graph_frame_with_modifiers(
        ctx: &egui::Context,
        editor: &mut TagFunctionEditor,
        selected: &mut (usize, usize),
        mut events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let _ = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 600.0),
                )),
                ..Default::default()
            },
            |_| {
                egui::Area::new(egui::Id::unique("function_graph_test"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ctx, |ui| {
                        draw_foundation_graph(ui, editor, true, &mut selected.0, &mut selected.1);
                    });
            },
        );
    }

    fn graph_screen((x, y): (f32, f32)) -> egui::Pos2 {
        let plot = egui::Rect::from_min_size(egui::Pos2::ZERO, FUNCTION_GRAPH_SIZE)
            .shrink2(FUNCTION_PLOT_INSET);
        egui::pos2(
            egui::lerp(plot.left()..=plot.right(), x),
            egui::lerp(plot.bottom()..=plot.top(), y),
        )
    }

    #[test]
    fn repeated_clicks_cycle_overlapping_points_and_handles_without_retargeting_drags() {
        for halo2 in [false, true] {
            for point in [0, 1] {
                let ctx = egui::Context::default();
                let mut editor = if halo2 {
                    let mut editor = TagFunctionEditor::from_function(
                        h2_tag_function(&h2_constant_scalar_function_data(1.0, None)).unwrap(),
                    );
                    editor.set_function_type(FunctionType::Spline).unwrap();
                    editor
                } else {
                    let mut editor = constant_editor();
                    editor.set_master_type(EngineMasterType::Curve).unwrap();
                    editor
                        .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
                        .unwrap();
                    editor
                };
                set_function_ranged(&mut editor, true);
                if !halo2 {
                    editor
                        .set_curve_segment_type(1, 0, CurveSegmentType::Spline)
                        .unwrap();
                }
                let value = if point == 0 {
                    editor.curve_control_point(0, point).unwrap()
                } else {
                    (0.25, 0.5)
                };
                for graph in 0..2 {
                    editor.set_curve_control_point(graph, point, value).unwrap();
                }
                let original = editor.to_bytes();
                let mut selected = (0, point);
                graph_frame(&ctx, &mut editor, &mut selected, vec![]);
                graph_frame(&ctx, &mut editor, &mut selected, vec![]);
                let pos = graph_screen(value);
                for graph in [1, 0, 1] {
                    graph_frame(
                        &ctx,
                        &mut editor,
                        &mut selected,
                        vec![egui::Event::PointerMoved(pos)],
                    );
                    for pressed in [true, false] {
                        graph_frame(
                            &ctx,
                            &mut editor,
                            &mut selected,
                            vec![egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            }],
                        );
                    }
                    assert_eq!(selected, (graph, point));
                    assert_eq!(
                        editor.to_bytes(),
                        original,
                        "cycling only changes selection"
                    );
                }
                graph_frame(
                    &ctx,
                    &mut editor,
                    &mut selected,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                let end = pos + Vec2::new(0.0, if value.1 > 0.5 { 30.0 } else { -30.0 });
                graph_frame(
                    &ctx,
                    &mut editor,
                    &mut selected,
                    vec![egui::Event::PointerMoved(end)],
                );
                graph_frame(
                    &ctx,
                    &mut editor,
                    &mut selected,
                    vec![egui::Event::PointerButton {
                        pos: end,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                assert_eq!(
                    selected,
                    (1, point),
                    "dragging keeps the selected overlap target"
                );
                assert_eq!(editor.curve_control_point(0, point), Some(value));
                assert_ne!(editor.curve_control_point(1, point), Some(value));
            }
        }
    }

    #[test]
    fn alt_and_shift_drag_handles_without_adding_or_deleting_points() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor
            .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
            .unwrap();
        let anchor = insert_function_point(&mut editor, 0, 0.5).unwrap();
        let mut selected = (0, 0);
        graph_frame(&ctx, &mut editor, &mut selected, vec![]);
        for (modifiers, target, mode) in [
            (egui::Modifiers::ALT, (0.75, 0.65), CurvePointMode::Corner),
            (egui::Modifiers::SHIFT, (0.7, 0.6), CurvePointMode::Smooth),
        ] {
            let start = graph_screen(editor.curve_control_point(0, anchor + 1).unwrap());
            let end = graph_screen(target);
            graph_frame_with_modifiers(
                &ctx,
                &mut editor,
                &mut selected,
                vec![egui::Event::PointerMoved(start)],
                modifiers,
            );
            graph_frame_with_modifiers(
                &ctx,
                &mut editor,
                &mut selected,
                vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                }],
                modifiers,
            );
            for _ in 0..2 {
                graph_frame_with_modifiers(
                    &ctx,
                    &mut editor,
                    &mut selected,
                    vec![egui::Event::PointerMoved(end)],
                    modifiers,
                );
            }
            graph_frame_with_modifiers(
                &ctx,
                &mut editor,
                &mut selected,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                }],
                modifiers,
            );
            assert_eq!(selected, (0, anchor + 1));
            assert_eq!(editor.curve_segment_count(0), Some(2));
            assert_eq!(editor.curve_join_mode(0, 1), Some(mode));
        }
        let a = editor.curve_control_point(0, anchor - 1).unwrap();
        let b = editor.curve_control_point(0, anchor + 1).unwrap();
        assert!((a.0 + b.0 - 1.0).abs() < 0.001 && (a.1 + b.1 - 1.0).abs() < 0.001);
    }

    #[test]
    fn adding_and_removing_points_requires_shift_and_alt() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        let mut selected = (0, 0);
        graph_frame(&ctx, &mut editor, &mut selected, vec![]);
        let pos = graph_screen((0.5, 0.5));
        for modifiers in [
            egui::Modifiers::NONE,
            egui::Modifiers::SHIFT,
            egui::Modifiers::ALT,
        ] {
            graph_frame_with_modifiers(
                &ctx,
                &mut editor,
                &mut selected,
                vec![egui::Event::PointerMoved(pos)],
                modifiers,
            );
            for pressed in [true, false] {
                graph_frame_with_modifiers(
                    &ctx,
                    &mut editor,
                    &mut selected,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    }],
                    modifiers,
                );
            }
            let expected = if modifiers.shift { 2 } else { 1 };
            assert_eq!(editor.curve_segment_count(0), Some(expected));
        }
    }

    #[test]
    fn control_drag_snaps_to_grid_intersections() {
        let ctx = egui::Context::default();
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        editor
            .set_curve_segment_type(0, 0, CurveSegmentType::Spline)
            .unwrap();
        let mut selected = (0, 0);
        let start = graph_screen(editor.curve_control_point(0, 1).unwrap());
        let end = graph_screen((0.26, 0.44));
        graph_frame(&ctx, &mut editor, &mut selected, vec![]);
        graph_frame(
            &ctx,
            &mut editor,
            &mut selected,
            vec![egui::Event::PointerMoved(start)],
        );
        graph_frame_with_modifiers(
            &ctx,
            &mut editor,
            &mut selected,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::CTRL,
            }],
            egui::Modifiers::CTRL,
        );
        for _ in 0..2 {
            graph_frame_with_modifiers(
                &ctx,
                &mut editor,
                &mut selected,
                vec![egui::Event::PointerMoved(end)],
                egui::Modifiers::CTRL,
            );
        }
        let value = editor.curve_control_point(0, 1).unwrap();
        assert!(
            (value.0 - 0.3).abs() < 0.001 && (value.1 - 0.4).abs() < 0.001,
            "{value:?}"
        );
    }

    /// Press at `from`, move to `to` in steps, release: a user's drag.
    fn graph_drag(editor: &mut TagFunctionEditor, from: (f32, f32), to: (f32, f32)) -> (usize, usize) {
        let ctx = egui::Context::default();
        let mut selected = (0, 0);
        let (start, end) = (graph_screen(from), graph_screen(to));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        graph_frame(&ctx, editor, &mut selected, vec![]);
        graph_frame(
            &ctx,
            editor,
            &mut selected,
            vec![egui::Event::PointerMoved(start)],
        );
        graph_frame(&ctx, editor, &mut selected, vec![button(start, true)]);
        for step in 1..=10 {
            let pos = start + (end - start) * (step as f32 / 10.0);
            graph_frame(
                &ctx,
                editor,
                &mut selected,
                vec![egui::Event::PointerMoved(pos)],
            );
        }
        graph_frame(&ctx, editor, &mut selected, vec![button(end, false)]);
        graph_frame(&ctx, editor, &mut selected, vec![]);
        selected
    }

    fn h2_editor(kind: FunctionType) -> TagFunctionEditor {
        TagFunctionEditor::from_function(TagFunction::H2(H2Function::new(kind)))
    }

    /// The points after one Shift-press (which adds a point) on the curve
    /// near the plot's top, whose pointer ends at `to_y` before release.
    ///
    /// Adding needs the press inside the plot and on the curve, and the plot
    /// is inset further from the graph's edge than egui's default click
    /// distance, so the click distance is widened: a press on the curve can
    /// then slip off the widget and still be a click, which is the case the
    /// graph has to tell apart from a drag.
    fn shift_press_on_the_curve(to_y: f32) -> Vec<(f32, f32)> {
        let mut editor = constant_editor();
        editor.set_master_type(EngineMasterType::Curve).unwrap();
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.input_options.max_click_dist = 40.0);
        let mut selected = (0, 0);
        // The new curve rises from (0, 0) to (1, 1): near its top end, but
        // clear of the end point, so the press adds a point below the top.
        let x = 0.95;
        let start = graph_screen((x, editor.function().evaluate_shape(x, 0.0)));
        let end = egui::pos2(start.x, to_y);
        let shift = egui::Modifiers::SHIFT;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: shift,
        };
        let mut frame = |events| graph_frame_with_modifiers(&ctx, &mut editor, &mut selected, events, shift);
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(start)]);
        frame(vec![button(start, true)]);
        frame(vec![egui::Event::PointerMoved(end)]);
        frame(vec![]);
        frame(vec![button(end, false)]);
        frame(vec![]);
        let count = editor.curve_control_point_count(0).unwrap();
        (0..count).filter_map(|point| editor.curve_control_point(0, point)).collect()
    }

    /// A click that slips a few points off the graph adds its point where a
    /// steady click does. egui 0.36 starts a drag as soon as the pointer leaves
    /// the widget, even within click distance, and that drag pulled the new
    /// point to the top edge.
    #[test]
    fn a_click_that_slips_off_the_graph_is_still_a_click() {
        let steady = shift_press_on_the_curve(graph_screen((0.95, 0.95)).y + 1.0);
        assert_eq!(steady.len(), 3, "the steady click added no point, so this compares nothing");
        assert!(
            steady.iter().any(|&(x, y)| (x - 0.95).abs() < 0.01 && (y - 0.95).abs() < 0.01),
            "the click adds its point on the curve: {steady:?}"
        );
        let slipped = shift_press_on_the_curve(-5.2);
        assert_eq!(slipped, steady);
    }

    #[test]
    fn dragging_an_h2_linear_key_point_holds_it_between_its_neighbours() {
        let mut editor = h2_editor(FunctionType::LinearKey);
        let before = editor.curve_control_point(0, 1).unwrap();
        let selected = graph_drag(&mut editor, before, (0.95, 0.5));

        assert_eq!(
            selected,
            (0, 1),
            "the drag picked the point under the pointer"
        );
        let (x, y) = editor.curve_control_point(0, 1).unwrap();
        assert_eq!(
            x,
            editor.curve_control_point(0, 2).unwrap().0,
            "stopped at the next point"
        );
        assert!((y - 0.5).abs() < 0.01, "y follows the pointer ({y})");
    }

    #[test]
    fn dragging_an_h2_end_point_moves_it_only_vertically() {
        let mut editor = h2_editor(FunctionType::Spline);
        graph_drag(&mut editor, (0.0, 1.0), (0.5, 0.25));
        let (x, y) = editor.curve_control_point(0, 0).unwrap();
        assert_eq!(x, 0.0);
        assert!((y - 0.25).abs() < 0.01, "y follows the pointer ({y})");
    }

    #[test]
    fn a_drag_from_empty_space_moves_no_point() {
        // Before the fix a press away from every point still dragged whatever
        // point was selected (point 0 here).
        let mut editor = h2_editor(FunctionType::Spline);
        let before = editor.to_bytes();
        graph_drag(&mut editor, (0.5, 0.5), (0.9, 0.1));
        assert_eq!(editor.to_bytes(), before);
    }

    #[test]
    fn clicking_empty_graph_space_adds_no_h2_point() {
        let mut editor = h2_editor(FunctionType::LinearKey);
        let before = editor.to_bytes();
        graph_drag(&mut editor, (0.5, 0.1), (0.5, 0.1));
        assert_eq!(editor.curve_control_point_count(0), Some(4));
        assert_eq!(
            editor.to_bytes(),
            before,
            "a click away from every point changes nothing"
        );
    }
}
