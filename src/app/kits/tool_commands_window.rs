//! Tool-command catalog, argument editor, and launch controls.

use super::*;
use crate::app::editor::{TagPathCompletion, add_completing};
use crate::core::tag_path_completion::Wanted;

/// The Tool Commands window, while it is open. Its layout (list width,
/// position, size, collapsed categories) is kept in the preferences: the
/// window edits copies and sends any change with `edit_prefs`.
impl Dialog for ToolCommandsUiState {
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool {
        let ctx = cx.egui;
        let game = cx.model.source_game();
        if let Some(game) = game {
            self.ensure_loaded(game);
        }
        self.follow_kit(cx.model.active_kit_id());
        let prefs = &cx.model.prefs;
        let mut left_width = prefs.tool_commands_left_width;
        let collapsed = &prefs.tool_commands_collapsed_categories;
        // A category header clicked this frame; the saved set is copied only then.
        let mut toggled_category: Option<String> = None;
        let mut saved_pos = prefs.tool_commands_window_pos;
        let mut saved_size = prefs.tool_commands_window_size;

        let mut open = true;
        let window_size = saved_size.unwrap_or(DEFAULT_TOOL_COMMANDS_WINDOW_SIZE);
        let mut window_pos = saved_pos.unwrap_or_else(|| {
            let available = ctx.content_rect();
            egui::pos2(
                available.center().x - window_size.x * 0.5,
                available.center().y - window_size.y * 0.5,
            )
        });
        let mut dragged_window_pos = None;
        let mut close_requested = false;
        let mut ran = false;
        let window = egui::Window::new("Tool Commands")
            .id(egui::Id::unique("tool_commands"))
            .collapsible(false)
            .title_bar(false)
            .movable(false)
            .resizable(true)
            .drag_to_scroll(egui::containers::scroll_area::DragScroll::Never)
            .constrain(false)
            .open(&mut open)
            .current_pos(window_pos)
            .min_size(crate::app::window_size(
                ctx,
                MIN_TOOL_COMMANDS_WINDOW_SIZE,
                false,
            ))
            // The saved size is the window's outer size, which is what egui
            // now sizes a window by, so it comes back unchanged.
            .default_size(window_size);
        let response = window.show(ctx, |ui| {
            let title_height = 28.0;
            let (title_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), title_height),
                Sense::hover(),
            );
            let close_width = 28.0;
            let close_rect = egui::Rect::from_min_max(
                egui::pos2(title_rect.right() - close_width, title_rect.top()),
                title_rect.right_bottom(),
            );
            let drag_rect = egui::Rect::from_min_max(
                title_rect.min,
                egui::pos2(close_rect.left() - 4.0, title_rect.bottom()),
            );
            let title_response = ui.interact(drag_rect, ui.scope_id().with("title_bar"), Sense::drag());
            if title_response.dragged() {
                window_pos += ui.input(|input| input.pointer.delta());
                dragged_window_pos = Some(window_pos);
                ctx.request_repaint();
            }
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(title_rect.shrink2(Vec2::new(4.0, 2.0))),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Tool Commands").color(text_dark()).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("×").clicked() {
                                close_requested = true;
                            }
                        });
                    });
                },
            );
            ui.separator();

            if game.is_none() {
                ui.label(
                    RichText::new("Load an editing-kit folder first to view tool commands.")
                        .color(subtle_dark()),
                );
                return;
            }
            if let Some(error) = self.error.as_ref() {
                ui.label(RichText::new(error).color(error_text()));
                return;
            }
            if self.commands.is_empty() {
                ui.label(
                    RichText::new("No tool commands documented for this game").color(subtle_dark()),
                );
                return;
            }

            let available_width = ui.available_width();
            let available_height = ui
                .available_height()
                .max(MIN_TOOL_COMMANDS_WINDOW_SIZE.y - 80.0);
            let max_left_width = (available_width - 320.0).max(MIN_TOOL_COMMANDS_LEFT_WIDTH);
            left_width = left_width.clamp(MIN_TOOL_COMMANDS_LEFT_WIDTH, max_left_width);
            ui.horizontal(|ui| {
                ui.set_height(available_height);
                ui.allocate_ui_with_layout(
                    Vec2::new(left_width, available_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(left_width);
                        ui.label(RichText::new("Commands").color(text_dark()).strong());
                        ui.separator();
                        let list_height = ui.available_height().max(120.0);
                        crate::app::ScrollArea::vertical()
                            .id_salt("tool_command_list")
                            .max_height(list_height)
                            .show(ui, |ui| {
                                toggled_category = draw_tool_command_list(ui, self, collapsed);
                            });
                    },
                );
                let (handle_rect, handle_response) =
                    ui.allocate_exact_size(Vec2::new(7.0, available_height), Sense::drag());
                let handle_color = if handle_response.hovered() || handle_response.dragged() {
                    material_grid_light()
                } else {
                    material_input_edge()
                };
                ui.painter().line_segment(
                    [handle_rect.center_top(), handle_rect.center_bottom()],
                    Stroke::new(2.0_f32, handle_color),
                );
                if handle_response.dragged() {
                    left_width = (left_width + ui.input(|input| input.pointer.delta().x))
                        .clamp(MIN_TOOL_COMMANDS_LEFT_WIDTH, max_left_width);
                }
                let right_width = ui.available_width().max(300.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_width, available_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(300.0);
                        crate::app::ScrollArea::vertical()
                            .id_salt("tool_command_detail")
                            .max_height(available_height)
                            .show(ui, |ui| {
                                ran |= draw_selected_tool_command(
                                    cx,
                                    ui,
                                    &mut *self,
                                    app.kit_tools.terminal.running,
                                );
                            });
                    },
                );
            });
        });
        if let Some(response) = response {
            let rect = response.response.rect;
            saved_pos = dragged_window_pos.or(Some(rect.min));
            saved_size = Some(rect.size());
        }
        if left_width != prefs.tool_commands_left_width
            || toggled_category.is_some()
            || saved_pos != prefs.tool_commands_window_pos
            || saved_size != prefs.tool_commands_window_size
        {
            cx.edit_prefs(move |prefs| {
                prefs.tool_commands_left_width = left_width;
                if let Some(category) = toggled_category
                    && !prefs.tool_commands_collapsed_categories.remove(&category)
                {
                    prefs.tool_commands_collapsed_categories.insert(category);
                }
                prefs.tool_commands_window_pos = saved_pos;
                prefs.tool_commands_window_size = saved_size;
            });
        }
        open && !close_requested && !ran
    }
}

/// The command list, by category. Returns the category whose header was
/// clicked, to be collapsed or expanded.
fn draw_tool_command_list(
    ui: &mut Ui,
    state: &mut ToolCommandsUiState,
    collapsed_categories: &HashSet<String>,
) -> Option<String> {
    let mut toggled = None;
    let header_color = ui.visuals().hyperlink_color;
    for (index, (category, commands)) in state.categories.iter().enumerate() {
        if index > 0 {
            ui.add_space(6.0);
        }
        let collapsed = collapsed_categories.contains(category);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (icon_rect, icon_response) =
                ui.allocate_exact_size(Vec2::new(16.0, 16.0), Sense::click());
            disclosure_triangle_icon(
                ui,
                !collapsed,
                icon_rect.center(),
                if collapsed {
                    disclosure_triangle_blue()
                } else {
                    disclosure_triangle_green()
                },
            );
            let label_response = ui.add(
                egui::Label::new(
                    RichText::new(category)
                        .color(header_color)
                        .strong()
                        .size(13.0),
                )
                .sense(Sense::click()),
            );
            if icon_response.clicked() || label_response.clicked() {
                toggled = Some(category.clone());
            }
        });
        // The click shows next frame, once the preferences hold it.
        if collapsed {
            continue;
        }
        ui.indent(("tool_command_category", category), |ui| {
            for &command_index in commands {
                let command_name = &state.commands[command_index].name;
                let selected = state.selected.as_deref() == Some(command_name.as_str());
                if ui.selectable_label(selected, command_name).clicked() {
                    state.selected = Some(command_name.clone());
                    state.values.clear();
                }
            }
        });
    }
    toggled
}

/// The selected command's arguments, preview and Run. Returns whether it was
/// run, which closes the window.
fn draw_selected_tool_command(
    cx: &Ctx,
    ui: &mut Ui,
    state: &mut ToolCommandsUiState,
    terminal_running: bool,
) -> bool {
    let mut ran = false;
    let ToolCommandsUiState { commands, selected, values, .. } = state;
    let Some(command) = selected
        .as_deref()
        .and_then(|selected| commands.iter().find(|command| command.name == selected))
    else {
        ui.label(RichText::new("Select a command").color(subtle_dark()));
        return false;
    };
    ui.heading(RichText::new(&command.name).color(text_dark()));
    ui.label(RichText::new(&command.category).color(subtle_dark()));
    ui.add_space(4.0);
    if !command.description.is_empty() {
        ui.label(RichText::new(&command.description).color(text_dark()));
    }
    if !command.example.is_empty() {
        ui.label(
            RichText::new(format!("Example: {}", command.example))
                .color(subtle_dark())
                .monospace(),
        );
    }
    ui.add_space(10.0);

    let (required, optional): (Vec<_>, Vec<_>) =
        command.args.iter().partition(|arg| arg.required);
    if !required.is_empty() {
        ui.label(RichText::new("Arguments").color(text_dark()).strong());
        ui.add_space(3.0);
        for arg in required {
            draw_tool_command_arg(cx, ui, values, command, arg);
        }
    }
    if !optional.is_empty() {
        ui.add_space(4.0);
        // Salted with the command, so each command's optional arguments start
        // collapsed and keep their own open state: under the bare label every
        // command shared one, and the first one opened stayed open for all.
        egui::CollapsingHeader::new("Optional arguments")
            .id_salt(("tool_command_optional", &command.name))
            .default_open(false)
            .show(ui, |ui| {
                for arg in optional {
                    draw_tool_command_arg(cx, ui, values, command, arg);
                }
            });
    }

    ui.add_space(12.0);
    let preview = tool_command_preview(command, values);
    ui.label(RichText::new("Preview").color(text_dark()).strong());
    let mut preview_text = preview.clone();
    ui.add(
        crate::app::ui_kit::singleline_text_edit(&mut preview_text)
            .desired_width(ui.available_width())
            .font(egui::TextStyle::Monospace)
            .interactive(false),
    );
    ui.add_space(8.0);
    let missing = tool_command_missing_required(command, values);
    let gap = tool_command_gap(command, values);
    // Refused here on what the terminal would refuse it for, so Run never
    // closes the window, and the arguments typed into it, for nothing.
    let refusal = terminal_run_refusal(
        cx.model,
        terminal_running,
        cx.model.editing_kit_root().is_some(),
    );
    ui.horizontal(|ui| {
        let run = ui.add_enabled(
            missing.is_none() && gap.is_none() && refusal.is_none(),
            egui::Button::new("Run").min_size(Vec2::new(80.0, 24.0)),
        );
        let run = match refusal {
            Some(reason) => run.on_disabled_hover_text(reason),
            None => run,
        };
        if run.clicked() {
            cx.send(KitsCommand::RunToolCommand(preview.clone()));
            ran = true;
        }
        if let Some(missing) = missing {
            ui.label(
                RichText::new(format!("Required argument missing: {missing}"))
                    .color(error_text()),
            );
        } else if let Some((empty, later)) = gap {
            // The tool reads these by position: leaving one out would hand
            // every later value to the argument before it.
            ui.label(
                RichText::new(format!("Fill {empty} or clear {later}"))
                    .color(error_text()),
            );
        }
    });
    ran
}


/// The combo entry that leaves an optional enum off the command.
const NO_ENUM_VALUE: &str = "(none)";

fn draw_tool_command_arg(
    cx: &Ctx,
    ui: &mut Ui,
    values: &mut HashMap<String, String>,
    command: &ToolCommand,
    arg: &ToolCommandArg,
) {
    let key = tool_arg_key("", arg);
    let mut value = values
        .get(&key)
        .cloned()
        .unwrap_or_else(|| default_arg_value(arg));
    // Inline validation: a required parameter left empty is flagged before
    // Run (the Run button is also disabled). Enum args always have a value.
    let is_invalid =
        arg.required && arg.kind != ToolCommandArgKind::Enum && value.trim().is_empty();
    let mut browse_clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(24.0);
        let required = if arg.required { "" } else { " (optional)" };
        ui.label(
            RichText::new(format!("{}{required}", arg.name))
                .color(text_dark())
                .strong(),
        );
        ui.add_space(4.0);
        match arg.kind {
            ToolCommandArgKind::Enum => {
                let (_, wheel_delta) = combo_box_with_scroll(
                    ui,
                    crate::app::ui_kit::ValueComboBox::from_id_salt(("tool_arg_enum", &command.name, &arg.name))
                        .selected_text(if value.is_empty() {
                            if arg.required {
                                arg.values.first().map(String::as_str).unwrap_or("")
                            } else {
                                NO_ENUM_VALUE
                            }
                        } else {
                            value.as_str()
                        })
                        .width(180.0),
                    |ui| {
                        // An optional enum can be left off the command.
                        if !arg.required {
                            ui.selectable_value(&mut value, String::new(), NO_ENUM_VALUE);
                        }
                        for option in &arg.values {
                            ui.selectable_value(&mut value, option.clone(), option);
                        }
                    },
                );
                if let Some(delta) = wheel_delta {
                    let current = arg
                        .values
                        .iter()
                        .position(|option| option == &value)
                        .unwrap_or(0);
                    if let Some(next) =
                        combo_scroll_next_index(current, arg.values.len(), delta)
                    {
                        value.clone_from(&arg.values[next]);
                    }
                }
            }
            _ => {
                // A tag path lists the kit's folders and tags of every group
                // as it is typed. A picked tag goes in without its extension,
                // as Browse gives it and most of the tools' arguments take it.
                let completion = (arg.kind == ToolCommandArgKind::PathTag)
                    .then(|| {
                        TagPathCompletion::for_model_kit(cx.model, cx.model.active, Wanted::Tags(None))
                            .map(TagPathCompletion::without_extensions)
                    })
                    .flatten();
                let before = value.clone();
                let edit = singleline_text_edit_with_error(&mut value, is_invalid)
                    .desired_width(300.0)
                    .font(egui::TextStyle::Monospace);
                add_completing(
                    ui,
                    edit,
                    egui::Id::unique(("tool_command_arg", &command.name, &key)),
                    completion.as_ref(),
                    &before,
                );
                if matches!(
                    arg.kind,
                    ToolCommandArgKind::PathData
                        | ToolCommandArgKind::PathTag
                        | ToolCommandArgKind::PathFile
                ) && ui.small_button("...").clicked()
                {
                    browse_clicked = true;
                }
            }
        }
        if is_invalid {
            ui.label(
                RichText::new("required")
                    .small()
                    .color(invalid_value_text()),
            );
        }
    });
    if browse_clicked && let Some(path) = pick_tool_command_path(cx.model, arg) {
        value = path;
    }
    values.insert(key, value);
    if !arg.description.is_empty() {
        ui.label(RichText::new(&arg.description).color(subtle_dark()));
    }
    if matches!(
        arg.kind,
        ToolCommandArgKind::PathData
            | ToolCommandArgKind::PathTag
            | ToolCommandArgKind::PathFile
    ) {
        ui.label(
            RichText::new(
                "Use backslashes and paths relative to the EK data or tags folder. A value with spaces is quoted for you.",
            )
            .color(subtle_dark()),
        );
    }
    ui.add_space(4.0);
}

impl ToolCommandsUiState {
    /// Load `game`'s command catalog unless it is the one loaded.
    pub(in crate::app) fn ensure_loaded(&mut self, game: GameId) {
        if self.catalog_game == Some(game) {
            return;
        }
        self.catalog_game = Some(game);
        match load_tool_commands(game) {
            Ok(commands) => {
                self.error = None;
                self.commands = commands;
                self.categories = tool_command_categories(&self.commands);
                self.selected = self
                    .commands
                    .first()
                    .map(|command| command.name.clone());
                self.values.clear();
            }
            Err(error) => {
                self.commands.clear();
                self.categories.clear();
                self.selected = None;
                self.values.clear();
                self.error = Some(error);
            }
        }
    }

    /// Forget the entered values when the window starts showing another kit:
    /// they were picked under that kit's folders, and running them here would
    /// point the tool at the other kit's files.
    pub(in crate::app) fn follow_kit(&mut self, kit: KitId) {
        if self.values_kit != Some(kit) {
            self.values.clear();
            self.values_kit = Some(kit);
        }
    }

}

/// Ask for a path for the tool command argument `arg`, starting in the
/// active kit's tags or data folder.
fn pick_tool_command_path(model: &Model, arg: &ToolCommandArg) -> Option<String> {
    pick_tool_command_path_in(model, model.active, arg.kind, path_tag_names_a_folder(&arg.name))
}

/// Whether a `path_tag` argument names a folder of tags rather than one tag.
/// Nearly every `path_tag` argument in the catalogs is a tag file ("a scenario
/// tag without extension"); only the few root-folder arguments of the sound
/// and dialogue commands take a directory.
fn path_tag_names_a_folder(arg_name: &str) -> bool {
    let name = arg_name.to_ascii_lowercase();
    name.contains("root-path") || name.contains("root-directory")
}

/// [`pick_tool_command_path`] for a given kit. A pane drawn in one kit's tile
/// starts the dialog in that kit's folders and makes the path relative to
/// them, whichever kit is active.
pub(in crate::app) fn pick_tool_command_path_for(
    model: &Model,
    kit_index: usize,
    kind: ToolCommandArgKind,
) -> Option<String> {
    pick_tool_command_path_in(model, kit_index, kind, false)
}

/// [`pick_tool_command_path_for`], told whether a `path_tag` argument takes a
/// folder; otherwise it takes a tag file, picked with a file dialog.
fn pick_tool_command_path_in(
    model: &Model,
    kit_index: usize,
    kind: ToolCommandArgKind,
    tag_folder: bool,
) -> Option<String> {
    let layout = model.kit_layout_for(kit_index);
    let kit_root = layout.as_ref().map(|layout| layout.root.clone());
    let data_root = layout.as_ref().map(|layout| layout.data.clone());
    let tags_root = layout.as_ref().map(|layout| layout.tags.clone());
    let start_dir = match kind {
        ToolCommandArgKind::PathData => data_root.as_deref(),
        ToolCommandArgKind::PathTag => tags_root.as_deref(),
        ToolCommandArgKind::PathFile => data_root.as_deref().or(kit_root.as_deref()),
        _ => kit_root.as_deref(),
    };
    let mut dialog = rfd::FileDialog::new();
    if let Some(start_dir) = start_dir.filter(|path| path.is_dir()) {
        dialog = dialog.set_directory(start_dir);
    }
    match kind {
        ToolCommandArgKind::PathData => dialog
            .pick_folder()
            .map(|path| path_arg_from_picker(&path, data_root.as_deref(), false)),
        // A folder keeps its whole name: `with_extension("")` would cut a
        // folder name at its last dot.
        ToolCommandArgKind::PathTag if tag_folder => dialog
            .pick_folder()
            .map(|path| path_arg_from_picker(&path, tags_root.as_deref(), false)),
        ToolCommandArgKind::PathTag => dialog
            .pick_file()
            .map(|path| path_arg_from_picker(&path, tags_root.as_deref(), true)),
        ToolCommandArgKind::PathFile => dialog.pick_file().map(|path| {
            path_arg_from_picker(&path, data_root.as_deref().or(tags_root.as_deref()), false)
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Browse on a tag argument picks a tag file, so only the root-folder
    /// arguments still get a folder dialog.
    #[test]
    fn only_root_folder_tag_arguments_browse_for_a_folder() {
        assert!(path_tag_names_a_folder("root-path"));
        assert!(path_tag_names_a_folder("root-directory"));
        assert!(!path_tag_names_a_folder("scenario"));
        assert!(!path_tag_names_a_folder("bitmap"));
    }

    /// A picked tag file goes in as its tag path without the extension.
    #[test]
    fn a_picked_tag_file_becomes_its_tag_path_without_extension() {
        let tags = Path::new("/ek/tags");
        assert_eq!(
            path_arg_from_picker(&tags.join("levels/multi/chill/chill.scenario"), Some(tags), true),
            "levels\\multi\\chill\\chill"
        );
    }
}
