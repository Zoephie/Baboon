//! The strings table: its frame, toolbar row, columns, rows, drag and drop, and selection.

use super::*;

pub(super) fn draw_strings_frame(
    ui: &mut Ui,
    cache: &ListCache,
    game: Option<GameId>,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
    view: &mut StringListView,
) {
    let list = &cache.list;
    row_clipboard::mark_visible(ui.ctx());
    // Halo CE's syntax has no glyphs; its renderer still reads `|n`.
    let syntax = list.storage.text_syntax(text_syntax(edit.definitions_root, game));
    let editable = edit.editable;
    let structural = editable && !(list.storage == Storage::HudMessages && edit.hud_message_usage.locked(expert_mode));
    view.selected.retain(|&index| index < list.entries.len());
    let mut actions = ToolbarActions::default();
    if view.group_rename.as_ref().is_some_and(|rename|rename.content_stamp != crate::core::document::ContentStamp{document:cache.revision.document,revision:cache.revision.edit}) {
        view.group_rename = None;
        set_status(edit,Status::warning("The string list changed. Open Rename Group again to use its current strings."));
    }

    let header_background = ui.painter().add(egui::Shape::Noop);
    let header = egui::Frame::NONE
        .inner_margin(6).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if list.languages.len() > 1 {
                let current = list.languages[view.language].name.clone();
                ui.push_id(edit.widget_id("string list language"), |ui| {
                    fixed_width_icon_text_dropdown_button(ui, ButtonIcon::Localization, &current, 120.0, |ui| {
                        for (index, language) in list.languages.iter().enumerate() {
                            if ui.selectable_value(&mut view.language, index, &language.name).clicked() {
                                ui.close();
                            }
                        }
                    });
                }).response.on_hover_text("Language");
            }
            icon_text_dropdown_button(ui, ButtonIcon::View, "View", |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    if ui.add_enabled_ui(view.group_rename.is_none(), |ui|
                        selectable_icon_text_button(ui, ButtonIcon::TableView, "Sheet", view.grouped != Some(true)))
                        .inner.on_disabled_hover_text("Finish or cancel the group rename before switching views.").clicked() {
                        view.grouped = Some(false);
                    }
                    if ui.add_enabled_ui(list.storage == Storage::Multilingual, |ui|
                        selectable_icon_text_button(ui, ButtonIcon::Group, "Group", view.grouped == Some(true)))
                        .inner.on_disabled_hover_text("Group view requires a string list with String IDs.")
                        .on_hover_text("Group strings by their shared prefix before the first underscore.").clicked() {
                        view.grouped = Some(true);
                    }
                });
                ui.separator();
                ui.baboon_checkbox(&mut edit.string_list.checkboxes, "Show Selection Checkboxes");
                ui.baboon_checkbox(&mut edit.string_list.wrap_text, "Wrap Text");
                ui.add_enabled_ui(view.grouped == Some(true), |ui| {
                    ui.baboon_checkbox(&mut view.collect_ungrouped,"Group Ungrouped Strings")
                        .on_hover_text("Collect strings without a shared prefix in Ungrouped Strings. Their String IDs stay unchanged.");
                });

                if view.grouped == Some(true) {
                    ui.separator();
                    if ui.button("Expand All").clicked() {
                        if view.collect_ungrouped {view.expanded.insert(String::new());}
                        for group in super::string_groups::group_string_ids(list.entries.iter().map(|entry| entry.id.as_deref().unwrap_or_default())) {
                            if let super::string_groups::StringIdGroup::Prefix { prefix, .. } = group { view.expanded.insert(prefix); }
                        }
                    }
                    if ui.button("Collapse All").clicked() { view.expanded.clear(); }
                }
            });
            icon_text_dropdown_button(ui, ButtonIcon::Sort, "Sort", |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    ui.label("Sort by");
                    if selectable_text_button(ui, "Index", view.sort == StringSort::Index).clicked() { view.sort = StringSort::Index; }
                    if list.storage == Storage::Multilingual && selectable_text_button(ui, "String ID", view.sort == StringSort::StringId).clicked() {
                        view.sort = StringSort::StringId;
                    }
                    ui.separator();
                    if selectable_text_button(ui, "Ascending", !view.descending).clicked() { view.descending = false; }
                    if selectable_text_button(ui, "Descending", view.descending).clicked() { view.descending = true; }
                });
            });
            ui.add_space(12.0);
            let any = !view.selected.is_empty();
            ui.add_enabled_ui(structural && any && view.grouped != Some(true), |ui| {
                icon_text_dropdown_button(ui, ButtonIcon::InsertRow, "Insert", |ui| {
                    let clipboard = row_clipboard::clipboard(ui.ctx(), list, view.language, &syntax);
                    // The payload is shared, so this is a pointer, not a copy of the rows.
                    insert_menu(ui, view.selected.len(), editable, clipboard.as_deref(), &mut actions);
                });
            }).response.on_hover_text(if view.grouped == Some(true) { GROUPED_ROWS_HELP } else { "Insert strings" });
            actions.duplicate =
                icon_text_button(ui, ButtonIcon::Duplicate, "Duplicate", structural && any)
                    .on_disabled_hover_text("Select strings to duplicate.").clicked();
            actions.remove =
                icon_text_button(ui, ButtonIcon::Garbage, "Delete", structural && any).clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any = !cache.visible.is_empty();
                if icon_text_button(ui, ButtonIcon::JumpUp, "Scroll to Top", any && view.can_scroll_up).clicked() {
                    view.scroll_edge = Some(false);
                }
            });
        });
    });
    paint_frame_band(ui, header_background, header.response.rect,
        egui::CornerRadius::same(FOUNDATION_CONTAINER_RADIUS as u8),
        Stroke::new(1.0, foundation_block_edge()), foundation_block_bar(), true);
    if list.damaged_offsets > 0 {
        ui.label(
            RichText::new(format!(
                "{} text offset{} point past the end of this tag's text, and read as no text. Any edit writes \
                 them as no text.",
                list.damaged_offsets,
                if list.damaged_offsets == 1 { "" } else { "s" }
            ))
            .color(ui.visuals().warn_fg_color),
        );
    }
    ui.add_space(4.0);

    // Reserve the footer before sizing the scrolling body; short tables still
    // shrink to their rows, with the footer immediately underneath.
    let footer_height = BUTTON_HEIGHT + 12.0;
    let body_height = (ui.available_height() - footer_height - HEADER_HEIGHT - ui.spacing().item_spacing.y * 2.0).max(0.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
        ui.cursor().min, Vec2::new(ui.available_width(), body_height + HEADER_HEIGHT),
    )), |ui| draw_table(ui, cache, &syntax, editable, edit, view, &mut actions));

    let footer_background = ui.painter().add(egui::Shape::Noop);
    let footer = egui::Frame::NONE
        .inner_margin(6).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_height(BUTTON_HEIGHT);
                edit.out.string_list_help_requested |= icon_button(
                    ui, ButtonIcon::About, "Open Strings Editor documentation", true, text_dark(),
                ).clicked();
                let shown = cache.visible.len();
                let count = list.entries.len();
                let noun = if count == 1 { "string" } else { "strings" };
                let total = if shown == count { format!("{count} {noun}") } else { format!("{shown} of {count} {noun}") };
                let hidden = view.selected.iter().filter(|index| cache.visible.binary_search(index).is_err()).count();
                let hidden = if hidden > 0 { format!(" ({hidden} hidden)") } else { String::new() };
                let mut counts = egui::text::LayoutJob::default();
                RichText::new(format!("{total} · ")).color(subtle_dark())
                    .append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
                RichText::new(format!("{} selected{hidden}", view.selected.len())).color(text_dark())
                    .append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
                if let Some(active) = row_clipboard::active(ui.ctx()) {
                    RichText::new(" · ").color(subtle_dark())
                        .append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
                    let mode = if active.cutting { "Pending Cut" } else { "Copied" };
                    RichText::new(format!("{} {mode}", active.data.rows.len())).color(clipboard_mark_text(active.border_color()))
                        .append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
                }
                ui.label(counts);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if icon_text_button(ui, ButtonIcon::JumpDown, "Scroll to Bottom", shown > 0 && view.can_scroll_down).clicked() {
                        view.scroll_edge = Some(true);
                    }
                });
            });
        });

    paint_frame_band(ui, footer_background, footer.response.rect,
        egui::CornerRadius::same(FOUNDATION_CONTAINER_RADIUS as u8),
        Stroke::new(1.0, foundation_block_edge()), foundation_block_bar(), false);

    // Route row shortcuts to the active pane, regardless of pointer position.
    // A focused text field continues to own its standard text shortcuts.
    let focus_id = egui::Id::unique("active string table");
    let pane = edit.widget_id("string table focus");
    if edit.string_list.has_focus {
        let previous = ui.data(|data| data.get_temp::<StringTableFocus>(focus_id));
        if previous.as_ref().is_none_or(|focus| focus.document != edit.string_list.document)
            || (ui.rect_contains_pointer(ui.min_rect()) && ui.input(|input| input.pointer.any_pressed())) {
            ui.data_mut(|data| data.insert_temp(focus_id, StringTableFocus { document: edit.string_list.document.clone(), pane }));
        }
    }
    let active_table = edit.string_list.has_focus && ui.data(|data| data.get_temp::<StringTableFocus>(focus_id)).is_some_and(|focus| focus.pane == pane);
    if active_table && view.group_rename.is_none() && ui.memory(|memory| memory.focused().is_none()) {
        if let Some(key) = crate::app::ui_kit::scroll::scroll_key(ui) {
            match key {
                egui::Key::Home => view.scroll_edge = Some(false),
                egui::Key::End => view.scroll_edge = Some(true),
                egui::Key::PageUp => view.scroll_page = Some(-1),
                _ => view.scroll_page = Some(1),
            }
            ui.ctx().request_repaint();
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::A)) {
            view.selected.extend(cache.visible.iter().copied());
            view.anchor = cache.visible.first().copied();
        }
        if structural && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::D)) {
            actions.duplicate = !view.selected.is_empty();
        }
        // Clipboard reads update egui memory: release the input read lock
        // before handling them, rather than trying to upgrade it in Paste.
        let events = ui.input(|input| input.events.clone());
            for event in &events {
                match event {
                    egui::Event::Copy if view.grouped != Some(true) => actions.copy = !view.selected.is_empty(),
                    egui::Event::Cut if structural && view.grouped != Some(true) => actions.cut = !view.selected.is_empty(),
                    egui::Event::Paste(text) if editable && view.grouped != Some(true) => {
                        // The only deep copy left on this path: a paste is one user
                        // event, and applying it needs owned rows.
                        if let Some(data) = row_clipboard::paste_event_rows(ui.ctx(), text, list, view.language, &syntax) {
                            actions.paste = Some((PasteMode::Overwrite, data));
                        }
                    }
                    egui::Event::Key { key: egui::Key::Delete, pressed: true, .. } if structural => {
                        actions.remove = !view.selected.is_empty();
                    }
                    _ => {}
                }
            }
    }
    draw_group_merge(ui, edit, view, &mut actions);
    apply_actions(ui, list, expert_mode, edit, view, actions);
    // A new String ID moves its row only when rows are ordered or grouped by
    // ID; otherwise it stays where it is, and centring on it would jump the
    // table after every commit.
    let id_can_move_row = view.sort == StringSort::StringId || view.grouped == Some(true);
    if id_can_move_row && view.scroll_group.is_none() && let Some(index) = edit.ops.string_list_ops.iter().rev().find_map(|op| match op.edit {
        StringListEdit::SetId { index, .. } => Some(index), _ => None,
    }) { view.scroll_to = Some(index); }
}

/// Draw the table.
pub(super) fn draw_table(
    ui: &mut Ui,
    cache: &ListCache,
    syntax: &TextSyntax,
    editable: bool,
    edit: &mut FieldEditContext<'_>,
    view: &mut StringListView,
    actions: &mut ToolbarActions,
) {
    if view.grouped == Some(true) {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui|
            draw_table_contents(ui, cache, syntax, editable, edit, view, actions));
        return;
    }
    draw_table_contents(ui, cache, syntax, editable, edit, view, actions)
}

/// Rows' tops and heights for the scroll bar's Find marks: every match's,
/// then the active one's.
pub(super) type StringFindMarks = (Vec<(f32, f32)>, Option<(f32, f32)>);

/// The display rows Find's matches fall on in one layout (every match's, in
/// order, then the active one's), and what they were found from. Kept in the
/// view between frames: finding them sizes two lists by the entry count and
/// walks every match, while placing them each frame (rows' heights change as
/// rows wrap) costs a look-up per match.
#[derive(Clone)]
pub(super) struct StringFindRows {
    generation: u64,
    active: Option<usize>,
    language: usize,
    /// Held, not just compared by address, so a freed layout's address
    /// can't come back as a new one's.
    layout: Arc<display::Layout>,
    rows: Arc<[usize]>,
    active_row: Option<usize>,
}

#[cfg(test)]
impl StringFindRows {
    /// The rows found, by address: the same address is the same finding.
    pub(super) fn rows_found(&self) -> *const [usize] {
        Arc::as_ptr(&self.rows)
    }
}

/// Where Find's matches in this string list show in the table: each
/// matching row's top and height below the body's top (a string in a
/// closed group at the group's row), and the active match's. Text matches
/// count only in the language shown. The rows are found once per set of
/// matches, current match, language and layout (`memo`), and placed by
/// `row_offsets` and `row_heights` each call.
pub(super) fn string_find_marks(
    marks: FindScrollMarks<'_>,
    tag_key: &str,
    language: usize,
    layout: &Arc<display::Layout>,
    row_offsets: &[f32],
    row_heights: &[f32],
    memo: &mut Option<StringFindRows>,
) -> StringFindMarks {
    let fresh = memo.as_ref().is_some_and(|held| {
        held.generation == marks.generation
            && held.active == marks.active
            && held.language == language
            && Arc::ptr_eq(&held.layout, layout)
    });
    if !fresh {
        let (rows, active_row) = string_find_rows(marks, tag_key, language, layout);
        *memo = Some(StringFindRows {
            generation: marks.generation,
            active: marks.active,
            language,
            layout: layout.clone(),
            rows: rows.into(),
            active_row,
        });
    }
    let held = memo.as_ref().expect("found above");
    let place = |row: usize| Some((*row_offsets.get(row)?, *row_heights.get(row)?));
    (held.rows.iter().filter_map(|&row| place(row)).collect(), held.active_row.and_then(place))
}

/// The display rows of [`string_find_marks`]: every match's, then the
/// active one's.
fn string_find_rows(
    marks: FindScrollMarks<'_>,
    tag_key: &str,
    language: usize,
    layout: &display::Layout,
) -> (Vec<usize>, Option<usize>) {
    let mut entry_rows: Vec<Option<usize>> = Vec::new();
    let mut group_rows = vec![None; layout.groups.len()];
    for (display_index, row) in layout.rows.iter().enumerate() {
        match *row {
            DisplayRow::Entry { index, .. } => {
                if entry_rows.len() <= index { entry_rows.resize(index + 1, None); }
                entry_rows[index] = Some(display_index);
            }
            DisplayRow::Group(group) => group_rows[group] = Some(display_index),
            _ => {}
        }
    }
    let mut entry_groups: Vec<Option<usize>> = Vec::new();
    for (group_index, group) in layout.groups.iter().enumerate() {
        for &index in &group.indices {
            if entry_groups.len() <= index { entry_groups.resize(index + 1, None); }
            entry_groups[index] = Some(group_index);
        }
    }
    let place = |hit: &FindOccurrence| -> Option<usize> {
        if hit.tag_key != tag_key { return None; }
        let index = match hit.kind {
            FindTargetKind::StringId(index) => index,
            FindTargetKind::StringText { index, language: shown } if shown == language => index,
            _ => return None,
        };
        entry_rows.get(index).copied().flatten().or_else(|| {
            let group = entry_groups.get(index).copied().flatten()?;
            group_rows[group]
        })
    };
    let rows = marks.occurrences.iter().filter_map(&place).collect();
    let active = marks.active.and_then(|index| marks.occurrences.get(index)).and_then(&place);
    (rows, active)
}

pub(super) fn draw_table_contents(
    ui: &mut Ui, cache: &ListCache, syntax: &TextSyntax, editable: bool,
    edit: &mut FieldEditContext<'_>, view: &mut StringListView, actions: &mut ToolbarActions,
) {
    let list = &cache.list;
    let structural = editable && !(list.storage == Storage::HudMessages && edit.hud_message_usage.locked(edit.expert_mode));
    if let Some(index) = view.scroll_to {
        if let Some(prefix) = display::prefix_for(list, index) { view.expanded.insert(prefix); }
        else if view.collect_ungrouped { view.expanded.insert(String::new()); }
    }
    if let Some(rename) = &view.group_rename && rename.focus { view.scroll_group=Some(rename.prefix.clone()); }
    let layout = table_layout(cache, view, structural);
    let visible = &layout.entries;
    let multilingual = list.storage.has_ids();
    let language = view.language;
    let mut scroll_to = view.scroll_to.take().and_then(|index| layout.target_row(index));
    if let Some(prefix) = view.scroll_group.take() {
        scroll_to = layout.rows.iter().position(|row| match row {
            DisplayRow::Group(group) => layout.groups[*group].prefix == prefix,
            _ => false,
        });
    }
    if let Some(bottom) = view.scroll_edge.take() {
        scroll_to = if bottom { layout.rows.len().checked_sub(1) } else { Some(0) };
    }
    let height = (ui.available_height() - HEADER_HEIGHT).max(0.0);
    let top = ui.cursor().min;
    let table_id = edit.widget_id("string list table");
    let grouped = view.grouped == Some(true);
    let mut id_header_rect = None;
    let painter = ui.painter().clone();
    let header_background = painter.add(egui::Shape::Noop);
    let ctx = ui.ctx().clone();
    let separator_stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    let column_spacing = ui.spacing().item_spacing.x;
    let mut controls_edge = None;
    let mut checkbox_center_x = None;
    let mut header_bottom = top.y;
    let mut out = RowOutputs::default();
    let checkboxes = edit.string_list.checkboxes;
    let wrap = edit.string_list.wrap_text;
    let handles = view.sort == StringSort::Index;
    let reorder = structural && cache.filter_key.is_none() && handles && view.group_rename.is_none();
    let index_label_width = ui.painter().layout_no_wrap("Index".to_owned(), TextStyle::Body.resolve(ui.style()), text_dark()).size().x;
    let index_value_width = ui.painter().layout_no_wrap(list.entries.len().saturating_sub(1).to_string(), TextStyle::Monospace.resolve(ui.style()), text_dark()).size().x;
    let index_width = index_label_width.max(index_value_width).ceil() + 16.0;
    let site = ui.make_persistent_id(table_id);
    let autoscroll_offset = crate::app::ui_kit::autoscroll::offset(ui, site);
    // While Find's field holds text, its matches are marked along the
    // table's scroll bar: rows' places from the body, painted after it.
    let find_marks = edit.rows.find_marks;
    let find_tag = edit.tag_key;
    let previous_scroll = ui.spacing().scroll;
    if find_marks.is_some() { super::show_find_scroll_bar(ui); }
    let mut string_marks: Option<StringFindMarks> = None;
    let mut cell_margin = crate::app::ui_kit::table_cell_margin(ui);
    // Grouped rows meet edge to edge (the body's row spacing is zero, below).
    // Since egui 0.38 the spacing between rows is the cell margin's, for the
    // header and the body alike.
    if view.grouped == Some(true) { (cell_margin.top, cell_margin.bottom) = (0, 0); }
    let mut table = TableBuilder::new(ui)
        .id_salt(table_id)
        .cell_margin(cell_margin)
        .edge_margin(false)
        .striped(true)
        .resizable(false)
        .sense(Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .max_scroll_height(height)
        .min_scrolled_height(0.0);
    if handles { table = table.column(Column::exact(28.0).resizable(false)); }
    table = table.column(Column::exact(index_width).resizable(false));
    if checkboxes {
        table = table.column(Column::exact(38.0).resizable(false));
    }
    if multilingual {
        table = table.column(Column::exact(
            if view.id_column_width > 0.0 { view.id_column_width } else { 260.0 },
        ).clip(true));
    }
    table = table.column(Column::remainder().at_least(160.0).clip(true));
    if let Some(row) = scroll_to {
        table = table.scroll_to_row(row, Some(egui::Align::Center));
    }
    if let Some(page) = view.scroll_page.take() {
        table = table.vertical_scroll_offset((view.scroll_offset + page as f32 * view.page_height * 0.9).max(0.0));
    }
    let scroll = table
        .autoscroll(autoscroll_offset)
        .header(HEADER_HEIGHT, |mut header| {
            if handles { header.col(|_| {}); }
            header.col(|ui| {
                controls_edge = Some(ui.max_rect().right() + column_spacing * 0.5);
                padded_index_cell(ui, |ui| {
                table_header_label(ui, "Index");
                });
            });
            if checkboxes {
                header.col(|ui| {
                controls_edge = Some(ui.max_rect().right() + column_spacing * 0.5);
                padded_table_cell(ui, |ui| {
                let centre = ui.max_rect().center().x;
                checkbox_center_x = Some(centre);
                let any = cache.visible.iter().any(|index| view.selected.contains(index));
                let mut all = !cache.visible.is_empty() && cache.visible.iter().all(|index| view.selected.contains(index));
                let partial = any && !all;
                if ui.add_enabled(!cache.visible.is_empty(), ThemedCheckbox::without_text(&mut all).indeterminate(partial).icon_center_x(centre))
                    .on_hover_text("Select or deselect all visible strings").changed() {
                    if all { view.selected.extend(cache.visible.iter().copied()); }
                    else { view.selected.retain(|index| !cache.visible.contains(index)); }
                }
                });
                });
            }
            if multilingual {
                header.col(|ui| {
                    id_header_rect = Some(ui.max_rect());
                    padded_table_cell(ui, |ui| { table_header_label(ui, list.storage.identity_label()); });
                });
            }
            header.col(|ui| padded_table_cell(ui, |ui| {
                header_bottom = ui.max_rect().bottom();
                if list.storage == Storage::Multilingual {
                    table_header_label(ui, format!("{} Text", list.languages[language].name));
                } else {
                    table_header_label(ui, list.storage.text_label());
                }
            }));
        })
        .body(|mut body| {
            // Group contents meet edge-to-edge. Table row spacing otherwise
            // leaves a seam below the header and extends stripes beyond the
            // group's bottom outline by half the spacing.
            if view.grouped == Some(true) { body.ui_mut().spacing_mut().item_spacing.y = 0.0; }
            // Row overlays share the scrolling body's clip, so they cannot
            // cover the fixed header or footer as rows move past the edges.
            // Since egui 0.38 the body reaches past the cells by their outer
            // margins (`edge_margin(false)`, above); the table's edges are
            // where the cells' contents start and end, as before.
            let mut table_bounds = body.ui_mut().max_rect();
            table_bounds.min.x += f32::from(cell_margin.left);
            table_bounds.max.x -= f32::from(cell_margin.right);
            if view.grouped == Some(true) {
                // Table stripes and selection expand into cell spacing. The
                // grouped table's inset outline is their outer paint boundary.
                let mut clip = body.ui_mut().clip_rect();
                clip.min.x = clip.min.x.max(table_bounds.left());
                clip.max.x = clip.max.x.min(table_bounds.right());
                body.ui_mut().shrink_clip_rect(clip);
            }
            let mut body_clip = body.ui_mut().clip_rect();
            body_clip.min.y = body_clip.min.y.max(header_bottom + 1.0);
            let row_painter = body.ui_mut().painter().with_clip_rect(body_clip);
            let row_spacing = body.ui_mut().spacing().item_spacing.y;
            let table_background = body.ui_mut().visuals().panel_fill;
            let selection_fill = body.ui_mut().visuals().selection.bg_fill;
            // egui paints this over the stripe. Only the row overlay is dimmed;
            // string_table_column restores the full fill for editable controls.
            body.ui_mut().visuals_mut().selection.bg_fill = selection_fill.gamma_multiply(0.5);
            let heights = if wrap {
                let layout = WrapLayout {
                    revision: cache.revision, language, widths: body.widths().to_vec(),
                    font: TextStyle::Monospace.resolve(body.ui_mut().style()),
                    pixels_per_point: ctx.pixels_per_point(),
                };
                // During a width drag, visible cells already report their
                // current wrapped heights below. Avoid relaying out every
                // off-screen string on every pointer event; finish once on release.
                let defer_width_layout = ctx.input(|input|input.pointer.primary_down())
                    && view.wrapped_rows.as_ref().is_some_and(|rows|
                        rows.layout.revision == layout.revision && rows.layout.language == layout.language
                        && rows.layout.font == layout.font && rows.layout.pixels_per_point == layout.pixels_per_point);
                if view.wrapped_rows.as_ref().is_none_or(|rows| rows.layout != layout) && !defer_width_layout {
                    let first = 1 + usize::from(handles) + usize::from(checkboxes);
                    let text_width = layout.widths[first + usize::from(multilingual)];
                    let ui = body.ui_mut();
                    fn entry_text(entry: &StringEntry, language: usize) -> &str {
                        entry.texts.get(language).and_then(Option::as_deref).unwrap_or_default()
                    }
                    let keys = list.entries.iter().map(|entry| wrap_key(entry_text(entry, language),
                        multilingual.then(|| entry.id.as_deref().unwrap_or_default()))).collect();
                    let font = layout.font.clone();
                    let id_width = layout.widths[first];
                    let rows = wrapped_rows(view.wrapped_rows.as_deref(), layout, keys, |index| {
                        let entry = &list.entries[index];
                        let shown = strings::format_shown(entry_text(entry, language), syntax);
                        let mut job = highlighted_job(&shown, &strings::analyze(&shown, syntax), syntax, &font, &TokenColors::new());
                        job.wrap.max_width = (text_width - 24.0).max(1.0);
                        let mut height = ui.fonts_mut(|fonts| fonts.layout_job(job)).size().y + 16.0;
                        if multilingual {
                            let id = entry.id.as_deref().unwrap_or_default();
                            height = height.max(ui.painter().layout(id.to_owned(), font.clone(), text_dark(), (id_width - 24.0).max(1.0)).size().y + 16.0);
                        }
                        height.max(ROW_HEIGHT)
                    });
                    view.wrapped_rows = Some(Arc::new(rows));
                }
                Some(view.wrapped_rows.as_ref().unwrap().clone())
            } else { None };
            // Space top-level sections apart, while keeping runs of ungrouped
            // strings together and group contents flush with their header.
            let row_insets: Vec<_> = layout.rows.iter().enumerate().map(|(index,row)| match row {
                DisplayRow::Group(_) => 8.0,
                DisplayRow::Entry {group:None,..} if grouped && (index==0 ||
                    !matches!(layout.rows[index-1],DisplayRow::Entry {group:None,..})) => 8.0,
                _ => 0.0,
            }).collect();
            let row_heights: Vec<_> = layout.rows.iter().zip(&row_insets).map(|(row,inset)| inset + match row {
                DisplayRow::Group(_) => 40.0,
                DisplayRow::Entry { index, .. } => heights.as_ref().map_or(ROW_HEIGHT, |rows| rows.heights[*index]),
                _ => ROW_HEIGHT,
            }).collect();
            let mut row_offsets = vec![0.0];
            for height in &row_heights { row_offsets.push(row_offsets.last().unwrap() + height + row_spacing); }
            if let Some(marks) = find_marks {
                string_marks = Some(string_find_marks(marks, find_tag, language, &layout, &row_offsets, &row_heights, &mut view.find_rows));
            }
            let frame = RowContext {
                cache, list, layout: &layout, syntax, ctx: &ctx, row_painter: &row_painter, table_id,
                table_bounds, table_background, selection_fill, checkbox_center_x,
                heights: heights.as_deref(), row_insets: &row_insets,
                editable, structural, handles, checkboxes, reorder, multilingual, language,
            };
            let mut draw_row = |row: egui_extras::TableRow<'_, '_>| match layout.rows[row.index()] {
                DisplayRow::Group(_) => draw_group_header_row(row, &frame, view, edit, actions, &mut out),
                DisplayRow::Add | DisplayRow::AddGroup(_) => draw_add_row(row, &frame, view, actions, &mut out),
                DisplayRow::Entry { .. } => draw_entry_row(row, &frame, view, edit, actions, &mut out),
            };
            body.heterogeneous_rows(row_heights.iter().copied(), &mut draw_row);
            // Derive full group bounds from this pass's visible rows. This also
            // keeps the outline steady when either end is virtualized away.
            paint_group_outlines(&frame, &out.row_rects, &row_offsets, row_spacing);
            // A virtualized-away input has no response to report lost focus.
            if !out.rename_drawn && let Some(rename)=&mut view.group_rename
                && rename.pending_merge.is_none() && !rename.focus {
                match super::string_group_edit::normalize_prefix(&rename.text) {
                    Ok(target) => actions.group_rename=Some((rename.prefix.clone(),target)),
                    Err(error) => {rename.error=Some(error);rename.focus=true;ctx.request_repaint();}
                }
            }
            draw_drag_feedback(&frame, &out.row_rects, out.drop_indicator, row_spacing);
            if !out.height_changes.is_empty() {
                let rows = Arc::make_mut(view.wrapped_rows.as_mut().unwrap());
                for (index, height) in out.height_changes.drain(..) { rows.heights[index] = height; }
                ctx.request_repaint();
            }
        });
    ui.spacing_mut().scroll = previous_scroll;
    // With `edge_margin(false)` the scroll area reaches past the table by the
    // edge cells' outer margins; its scroll bar and everything placed beside
    // it are at the table's edges, as before egui 0.38.
    let mut scroll = scroll;
    scroll.inner_rect.min.x += f32::from(cell_margin.left);
    scroll.inner_rect.max.x -= f32::from(cell_margin.right);
    if let Some((rows, active)) = string_marks {
        let (content, track) = (scroll.content_size.y, scroll.inner_rect.height());
        let spans = merge_find_marks(rows.into_iter().map(|(top, height)| find_mark_span(top, height, content, track)).collect());
        let active = active.map(|(top, height)| find_mark_span(top, height, content, track));
        super::paint_find_marks_on_bar(ui, &scroll, &spans, active);
    }
    crate::app::ui_kit::autoscroll::register(ui, site, &scroll, egui::Vec2b::new(false, true));
    let header_rect = egui::Rect::from_min_max(top, egui::pos2(scroll.inner_rect.right(), header_bottom));
    painter.set(header_background, table_header_background(header_rect));
    if let Some(rect) = id_header_rect {
        let x = rect.right() + column_spacing * 0.5;
        let response = table_header_resize_divider(ui, header_rect, x,
            table_id.with("header column resize"));
        if response.dragged() && let Some(pointer) = ctx.pointer_latest_pos() {
            let maximum = (scroll.inner_rect.right() - rect.left() - 160.0 - column_spacing).max(100.0);
            view.id_column_width = (rect.width() + pointer.x - x).clamp(100.0, maximum);
            ctx.request_repaint();
        }
    }
    paint_table_header_rule(ui, header_rect);
    let max_offset = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
    view.scroll_offset = scroll.state.clamped_offset().y;
    view.page_height = scroll.inner_rect.height();
    let can_scroll_up = scroll.state.clamped_offset().y > 0.5;
    let can_scroll_down = scroll.state.clamped_offset().y < max_offset - 0.5;
    if (view.can_scroll_up, view.can_scroll_down) != (can_scroll_up, can_scroll_down) {
        view.can_scroll_up = can_scroll_up;
        view.can_scroll_down = can_scroll_down;
        ctx.request_repaint();
    }
    // The fixed row controls form one group; only its outer edge needs a
    // divider, without creating a resize handle for those columns.
    if let Some(x) = controls_edge.filter(|_| view.grouped != Some(true)) {
        painter.vline(x, top.y..=out.add_row_rect.map_or(ui.min_rect().bottom(), |rect| rect.top()), separator_stroke);
    }
    if let Some((index, modifiers)) = out.clicked {
        select(view, visible, &layout.display_order(), index, modifiers);
    }
    if let Some(drop) = out.drop_move.take() {
        apply_drop(drop, list, &layout, edit, view);
    }
}

/// What every row of one frame's strings table draws with.
#[derive(Clone, Copy)]
pub(super) struct RowContext<'a> {
    cache: &'a ListCache,
    list: &'a StringList,
    layout: &'a display::Layout,
    syntax: &'a TextSyntax,
    ctx: &'a egui::Context,
    row_painter: &'a egui::Painter,
    table_id: egui::Id,
    table_bounds: egui::Rect,
    table_background: Color32,
    selection_fill: Color32,
    checkbox_center_x: Option<f32>,
    /// The wrapped rows' heights, when text wraps.
    heights: Option<&'a WrappedRows>,
    row_insets: &'a [f32],
    editable: bool,
    structural: bool,
    handles: bool,
    checkboxes: bool,
    reorder: bool,
    multilingual: bool,
    language: usize,
}

/// What the rows of one frame report back once the table is drawn.
#[derive(Default)]
pub(super) struct RowOutputs {
    clicked: Option<(usize, egui::Modifiers)>,
    rename_drawn: bool,
    height_changes: Vec<(usize, f32)>,
    row_rects: BTreeMap<usize, egui::Rect>,
    drop_indicator: Option<(usize, bool)>,
    drop_move: Option<StringDrop>,
    add_row_rect: Option<egui::Rect>,
}

/// A prefix group's header row: its grip, selection box, open toggle, title or
/// rename box, count, menu and drop target.
pub(super) fn draw_group_header_row(
    mut row: egui_extras::TableRow<'_, '_>, f: &RowContext<'_>, view: &mut StringListView,
    edit: &mut FieldEditContext<'_>, actions: &mut ToolbarActions, out: &mut RowOutputs,
) {
    let RowContext {
        cache, list, layout, ctx, row_painter, table_id, table_bounds, table_background,
        selection_fill, checkbox_center_x, editable, handles, checkboxes, reorder, ..
    } = *f;
    let display_index = row.index();
    let shown = layout.rows[display_index];
    let DisplayRow::Group(group_index) = shown else { unreachable!() };
    let group = &layout.groups[group_index];
    let mut header_rect = egui::Rect::NOTHING;
    let selected = group.members.iter().all(|index| view.selected.contains(index));
    let header_fill = if selected { foundation_section_bar().blend(selection_fill.gamma_multiply(0.5)) } else { foundation_section_bar() };
    let header_text = foundation_block_text();
    let mut header_controls = Vec::new();
    let editing_group = view.group_rename.as_ref().is_some_and(|rename|rename.prefix == group.prefix);
    let mut title_clicked = false;
    let mut toggle_clicked = false;
    let mut selection_control_clicked = false;
    let header_paint = GroupHeaderPaint {
        painter: row_painter, fill: header_fill, open: group.open, table: table_bounds, background: table_background,
    };
    if handles {
        string_group_column(&mut row, header_paint, &mut header_rect, |ui| {
            if group.is_ungrouped() {return;}
            let handle = string_grabber(ui, reorder);
            header_controls.push(handle.clone());
            if reorder {
                if handle.drag_started() {
                    view.selected = layout.group_drag_indices(group_index,&view.selected);
                    view.anchor = group.members.first().copied();
                }
                handle.on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Drag to reorder selected whole groups in every language; hold Ctrl to duplicate them")
                    .dnd_set_drag_payload(StringRowDrag { table: table_id,
                        indices: view.selected.clone(), whole_group: true });
            }
        });
    }
    string_group_column(&mut row, header_paint, &mut header_rect, |_| {});
    if checkboxes { string_group_column(&mut row, header_paint, &mut header_rect, |ui| padded_table_cell(ui, |ui| {
        let any = group.members.iter().any(|index| view.selected.contains(index));
        let mut all = group.members.iter().all(|index| view.selected.contains(index));
        let partial = any && !all;
        let checkbox = ui.add(ThemedCheckbox::without_text(&mut all).indeterminate(partial)
            .icon_center_x(checkbox_center_x.expect("selection header defines the column centre")));
        header_controls.push(checkbox.clone());
        selection_control_clicked=checkbox.clicked();
        if checkbox.changed() {
            if all { view.selected.extend(group.members.iter().copied()); }
            else { view.selected.retain(|index| !group.members.contains(index)); }
            view.anchor = group.members.first().copied();
        }
    })); }
    string_group_column(&mut row, header_paint, &mut header_rect, |ui| padded_table_cell(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let toggle = foundation_header_toggle_cell(ui, group.open, cache.filter_key.is_none());
        header_controls.push(toggle.clone());
        toggle_clicked = toggle.clicked();
        if cache.filter_key.is_none() && toggle_clicked {
            if !view.expanded.remove(&group.prefix) { view.expanded.insert(group.prefix.clone()); }
            ctx.request_repaint();
        }
        if editing_group {
            out.rename_drawn = true;
            let response = draw_group_rename(ui, group.indices.len(), edit,
                view.group_rename.as_mut().unwrap(), actions);
            header_controls.push(response);
        } else {
            let count = if cache.filter_key.is_some() { format!("{} / {}", group.members.len(), group.indices.len()) }
                else { group.indices.len().to_string() };
            let font = bold_font(12.5);
            let count_width = ui.painter().layout_no_wrap(count.clone(),font.clone(),header_text).size().x;
            // Match the count's inset inside the rename input.
            let count_x = ui.max_rect().right()-8.0;
            let label_width = (count_x-count_width-12.0-ui.cursor().left()).max(0.0);
            let label = ui.scope(|ui| {
                ui.set_max_width(label_width);
                ui.add(egui::Label::new(RichText::new(group.title())
                    .font(font.clone()).color(header_text)).truncate().sense(Sense::click()))
            }).inner;
            ui.painter().text(egui::pos2(count_x,label.rect.center().y),egui::Align2::RIGHT_CENTER,
                count,font,header_text.gamma_multiply(0.5));
            title_clicked = label.clicked();
            header_controls.push(label);
        }
    }));
    string_group_column(&mut row, header_paint, &mut header_rect, |ui| {
        if editing_group { padded_table_cell(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(RichText::new("⚠").size(16.0).color(markup_warning_text()));
                ui.small("Changing String IDs does not update references in other tags.");
                if let Some(error) = view.group_rename.as_ref().and_then(|rename|rename.error.as_ref()) {
                    ui.colored_label(ui.visuals().error_fg_color,error);
                }
            });
        }); }
    });
    let mut response = row.response();
    for control in header_controls { response = response.union(control); }
    response.rect = header_rect;
    out.row_rects.insert(display_index, header_rect);
    let modifiers=ctx.input(|input|input.modifiers);
    if (!checkboxes || modifiers.ctrl || modifiers.command || modifiers.shift)
        && !toggle_clicked && !selection_control_clicked && (title_clicked || response.clicked()) {
        select_group(view,layout,group_index,modifiers);
        ctx.request_repaint();
    }
    if response.secondary_clicked() && !editing_group && !group.is_ungrouped() {
        view.selected = group.indices.iter().copied().collect();
        view.anchor = group.indices.iter().min().copied();
        // Resolve boundaries against all sections, even during Find filtering.
        let options = display::LayoutOptions {
            grouped: true,
            sort: view.sort,
            descending: view.descending,
            expanded: &view.expanded,
            filtered: false,
            editable,
        };
        let full = display::layout(list, &(0..list.entries.len()).collect::<Vec<_>>(), options);
        let owner = full.groups.iter().position(|g|g.prefix==group.prefix).unwrap();
        ctx.data_mut(|data|data.insert_temp(response.id.with("group menu target"),GroupMenuTarget {
            prefix:group.prefix.clone(),indices:view.selected.clone(),
            below:full.drop_before(DisplayRow::Group(owner),true,view.descending,true,list.entries.len()),
            revision:cache.revision,
        }));
    }
    if !editing_group && !group.is_ungrouped() { context_menu(&response, |ui| {
        if let Some(target) = ui.data(|data|data.get_temp::<GroupMenuTarget>(response.id.with("group menu target"))) {
            draw_group_menu(ui,cache,&target,editable,edit,view,actions);
        }
    }); }
    if reorder && let Some(drop) = string_drop_target(ctx, &response,
        RowDropSite { layout, row: shown, display_index, descending: view.descending, count: list.entries.len() },
        table_id, &mut out.drop_indicator) { out.drop_move = Some(drop); }

}

/// The Add String row, at the table's end or a group's.
pub(super) fn draw_add_row(
    mut row: egui_extras::TableRow<'_, '_>, f: &RowContext<'_>, view: &mut StringListView,
    actions: &mut ToolbarActions, out: &mut RowOutputs,
) {
    let RowContext {
        list, layout, syntax, ctx, table_id, selection_fill, editable, structural, handles,
        checkboxes, reorder, multilingual, language, ..
    } = *f;
    let display_index = row.index();
    let shown = layout.rows[display_index];
    row.set_hovered(false);
    let mut current_rect = egui::Rect::NOTHING;
    if handles { string_table_column(&mut row, &mut current_rect, selection_fill, |_| {}); }
    string_table_column(&mut row, &mut current_rect, selection_fill, |_| {});
    if checkboxes { string_table_column(&mut row, &mut current_rect, selection_fill, |_| {}); }
    let mut add = false;
    string_table_column(&mut row, &mut current_rect, selection_fill, |ui| padded_table_cell(ui, |ui| {
        let width = if multilingual { ui.available_width() } else { ui.available_width().min(244.0) };
        let image = button_icon_image(ui, ButtonIcon::Add, text_dark(), BUTTON_ICON_SIZE);
        add |= ui.add_sized(Vec2::new(width, BUTTON_HEIGHT), egui::Button::image_and_text(image, "Add String").right_text("")).clicked();
    }));
    if multilingual { string_table_column(&mut row, &mut current_rect, selection_fill, |_| {}); }
    let mut response = row.response();
    response.rect = current_rect;
    out.row_rects.insert(display_index, current_rect);
    if shown == DisplayRow::Add { out.add_row_rect = Some(response.rect); }
    if add {
        if let DisplayRow::AddGroup(group) = shown {
            let group = &layout.groups[group];
            actions.group_add = Some((group.prefix.clone(), display::insertion_index(group,
                view.sort, view.descending, list.entries.len())));
        } else { actions.add = true; }
    }
    if reorder && let Some(drop) = string_drop_target(ctx, &response,
        RowDropSite { layout, row: shown, display_index, descending: view.descending, count: list.entries.len() },
        table_id, &mut out.drop_indicator) { out.drop_move = Some(drop); }
    context_menu(&response, |ui| {
        let clipboard = row_clipboard::clipboard(ui.ctx(), list, language, syntax);
        row_actions_menu(
            ui,
            RowMenu {
                count: view.selected.len(),
                editable,
                structural,
                text_context: false,
                grouped: view.grouped == Some(true),
            },
            clipboard.as_deref(),
            actions,
        );
    });

}

/// One string's row: grip, index, selection box, ID and text cells, copy-mode
/// border, menu and drop target.
pub(super) fn draw_entry_row(
    mut row: egui_extras::TableRow<'_, '_>, f: &RowContext<'_>, view: &mut StringListView,
    edit: &mut FieldEditContext<'_>, actions: &mut ToolbarActions, out: &mut RowOutputs,
) {
    let RowContext {
        cache, list, layout, syntax, ctx, row_painter, table_id, table_background, selection_fill,
        checkbox_center_x, heights, row_insets, editable, structural, handles, checkboxes, reorder,
        multilingual, language, ..
    } = *f;
    let display_index = row.index();
    let shown = layout.rows[display_index];
    let mut current_rect = egui::Rect::NOTHING;
    let DisplayRow::Entry { index, group } = shown else { unreachable!() };
    let entry = &list.entries[index];
    let mut controls = Vec::new();
    let row_reorder = reorder && (!checkboxes || view.selected.contains(&index));
    row.set_selected(view.selected.contains(&index));
    if handles { string_entry_column(&mut row, &mut current_rect, selection_fill, row_insets[display_index], row_painter, table_background, |ui| {
        if list.storage == Storage::HudMessages && !structural {
            ui.allocate_exact_size(Vec2::new(18.0,30.0),Sense::hover()).1
                .on_hover_text(super::hud_messages::EXPERT_REQUIRED);
            return;
        }
        let handle = string_grabber(ui, row_reorder);
        controls.push(handle.clone());
        if !checkboxes && handle.clicked() { out.clicked = Some((index, ui.input(|input| input.modifiers))); }
        if row_reorder {
            let handle = handle.on_hover_text(if group.is_some() {
                "Drag to reorder or move into another prefix group; hold Ctrl to copy. Moving between groups changes String IDs."
            } else { "Drag to reorder string in every language; hold Ctrl to duplicate" }).on_hover_cursor(egui::CursorIcon::Grab);
            if handle.drag_started() {
                select_context_row(view, index);
                view.anchor = Some(index);
            }
            handle.dnd_set_drag_payload(StringRowDrag { table: table_id, indices: view.selected.clone(), whole_group: false });
            if handle.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        } else if list.storage == Storage::HudMessages && !structural {
            handle.on_hover_text(super::hud_messages::EXPERT_REQUIRED);
        } else if checkboxes && !view.selected.contains(&index) {
            handle.on_hover_text("Select this row's checkbox before dragging");
        } else if cache.filter_key.is_some() {
            handle.on_hover_text("Show the full list to reorder strings");
        }
    }); }
    string_entry_column(&mut row, &mut current_rect, selection_fill, row_insets[display_index], row_painter, table_background, |ui| padded_index_cell(ui, |ui| {
        let response = ui.add(egui::Label::new(RichText::new(index.to_string()).monospace()).sense(Sense::click()));
        controls.push(response.clone());
        if !checkboxes && response.clicked() {
            out.clicked = Some((index, ui.input(|input| input.modifiers)));
        }
    }));
    if checkboxes { string_entry_column(&mut row, &mut current_rect, selection_fill, row_insets[display_index], row_painter, table_background, |ui| padded_table_cell(ui, |ui| {
        let mut selected = view.selected.contains(&index);
        let response = ui.add(ThemedCheckbox::without_text(&mut selected)
            .icon_center_x(checkbox_center_x.expect("selection header defines the column centre")));
        controls.push(response.clone());
        if response.changed() {
            if selected { view.selected.insert(index); }
            else { view.selected.remove(&index); }
            view.anchor = Some(index);
        }
    })); }
    let mut text_cells = Vec::new();
    if multilingual {
        string_entry_column(&mut row, &mut current_rect, selection_fill, row_insets[display_index], row_painter, table_background, |ui| padded_table_cell(ui, |ui| {
            let selecting = text_row_selection_gesture(ui, checkboxes);
            let key = string_cell_key(edit.tag_key, index, StringCell::Id);
            let target = IdTarget { index, key: &key, list, ids: &cache.id_counts, syntax, editable, interactive: !selecting };
            let response = id_cell(ui, target, edit);
            let response = if selecting { response.interact(Sense::click()) } else { response };
            text_cells.push((response, "string id", key, entry.id.clone().unwrap_or_default()));
        }));
    }
    string_entry_column(&mut row, &mut current_rect, selection_fill, row_insets[display_index], row_painter, table_background, |ui| padded_table_cell(ui, |ui| {
        let text = entry.texts.get(language).and_then(Option::as_deref).unwrap_or_default();
        let shown = strings::format_shown(text, syntax);
        let selecting = text_row_selection_gesture(ui, checkboxes);
        let key = string_cell_key(edit.tag_key, index, StringCell::Text(language));
        let target = TextTarget {
            index, language, key: &key, max_units: list.max_text_units(), list, syntax, editable, interactive: !selecting,
        };
        let response = text_cell(ui, &shown, target, edit, &mut view.completion);
        let response = if selecting { response.interact(Sense::click()) } else { response };
        text_cells.push((response, "string text", key, shown));
    }));
    let mut row_response = row.response();
    row_response.rect = current_rect;
    out.row_rects.insert(display_index, current_rect);
    if !editable && group.is_some_and(|g| layout.groups[g].members.last() == Some(&index)) {
        row_painter.hline(current_rect.x_range(), current_rect.bottom(), Stroke::new(1.0, foundation_block_edge()));
    }
    if let Some(active) = row_clipboard::active(ctx).filter(|active| {
        edit.string_list.document.as_ref() == Some(&active.source)
            && active.revision == cache.revision.edit
            && active.indices.contains(&index)
    }) {
        // The sizing pass can offer effectively unbounded table
        // cells. Bound the path before generating individual dashes.
        let rect = row_response.rect.intersect(row_painter.clip_rect()).intersect(ctx.content_rect()).shrink(1.0);
        if rect.is_positive() && rect.is_finite() {
            let offset = ctx.input(|input| (input.time * 18.0).rem_euclid(12.0) as f32);
            let outline = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
            let stroke = egui::Stroke::new(1.6, active.border_color());
            row_painter.extend(egui::Shape::dashed_line_with_offset(&outline, stroke, &[6.0], &[6.0], offset));
            // The marching border animates only while the window
            // has focus; copy mode can stay on indefinitely, and
            // 30 repaints a second behind another window is waste.
            if ctx.input(|input| input.focused) {
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
        }
    }
    if let Some(heights) = &heights {
        let height = text_cells.iter().map(|(cell, ..)| cell.rect.height() + 12.0).fold(ROW_HEIGHT, f32::max);
        if (height - heights.heights[index]).abs() > 0.5 {
            out.height_changes.push((index, height));
        }
    }
    if !checkboxes && row_response.clicked() { out.clicked = Some((index, ctx.input(|input| input.modifiers))); }
    let mut response = row_response;
    for control in controls { response = response.union(control); }
    let mut text_target = None;
    for (cell, salt, key, original) in text_cells {
        let normal_press = ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary)
            && !input.modifiers.shift && !input.modifiers.ctrl && !input.modifiers.command);
        if !checkboxes && (cell.clicked() || normal_press && cell.contains_pointer()) {
            out.clicked = Some((index, ctx.input(|input| input.modifiers)));
        }
        if view.focus_new == Some(index) && text_target.is_none() {
            cell.request_focus();
            view.focus_new = None;
        }
        if cell.contains_pointer() {
            let id = edit.widget_id((salt, &key));
            let text = edit.buffers.draft_mut_exact(&key, &original).text.clone();
            let selection = ctx.data(|data| data.get_temp::<Option<egui::text::CCursorRange>>(id.with("context selection")))
                .unwrap_or_else(|| egui::TextEdit::load_state(ctx, id).and_then(|state| state.cursor.char_range()));
            text_target = Some(StringTextMenu { id, text, selection });
        }
        response = response.union(cell);
    }
    if !checkboxes && response.secondary_clicked() { select_context_row(view, index); }
    context_menu(&response, |ui| {
        // Keep the text target when the pointer moves into the popup.
        let target_id = table_id.with(("context text", index));
        if response.secondary_clicked() {
            ui.data_mut(|data| data.insert_temp(target_id, text_target.clone()));
        }
        let target = ui.data(|data| data.get_temp::<Option<StringTextMenu>>(target_id)).flatten();
        let text_context = target.is_some();
        if let Some(target) = target {
            text_clipboard_menu(ui, &target, editable);
            ui.separator();
        }
        let clipboard = row_clipboard::clipboard(ui.ctx(), list, language, syntax);
        row_actions_menu(
                ui,
                RowMenu {
                    count: view.selected.len(),
                    editable,
                    structural,
                    text_context,
                    grouped: view.grouped == Some(true),
                },
                clipboard.as_deref(),
                actions,
            );
    });
    if reorder && let Some(drop) = string_drop_target(ctx, &response,
        RowDropSite { layout, row: shown, display_index, descending: view.descending, count: list.entries.len() },
        table_id, &mut out.drop_indicator) { out.drop_move = Some(drop); }

}

/// Outlines every prefix group, from this frame's drawn rows: the full bounds
/// are derived even when either end of a group is virtualized away.
pub(super) fn paint_group_outlines(
    f: &RowContext<'_>, row_rects: &BTreeMap<usize, egui::Rect>, row_offsets: &[f32], row_spacing: f32,
) {
    let RowContext { layout, row_painter, table_bounds, table_background, row_insets, .. } = *f;
    if let Some((&anchor, rect)) = row_rects.first_key_value() {
        let anchor_inset = row_insets[anchor];
        let origin = rect.top() - row_offsets[anchor] - anchor_inset;
        for (start, shown) in layout.rows.iter().enumerate() {
            let DisplayRow::Group(group) = shown else { continue; };
            let end = if layout.groups[*group].open {
                (start + 1..layout.rows.len()).find(|&i| !matches!(layout.rows[i],
                    DisplayRow::Entry { group:Some(g), .. } | DisplayRow::AddGroup(g) if g == *group)).unwrap_or(layout.rows.len())
            } else { start + 1 };
            let bounds = egui::Rect::from_min_max(
                egui::pos2(table_bounds.left(), origin + row_offsets[start] + 8.0),
                egui::pos2(table_bounds.right(), origin + row_offsets[end] - row_spacing));
            // Table backgrounds have rectangular clips. Clear the
            // rounded perimeter before outlining so footer stripes and
            // hover/selection fills cannot leave square corner pixels.
            row_painter.rect_stroke(bounds, 4.0, Stroke::new(2.0, table_background), egui::StrokeKind::Outside);
            row_painter.rect_stroke(bounds, 4.0, Stroke::new(1.0, foundation_block_edge()), egui::StrokeKind::Inside);
        }
    }

}

/// While rows are dragged over this table: the tooltip saying what the drop
/// does, the cursor, and the line where they land.
pub(super) fn draw_drag_feedback(
    f: &RowContext<'_>, row_rects: &BTreeMap<usize, egui::Rect>, drop_indicator: Option<(usize, bool)>,
    row_spacing: f32,
) {
    let RowContext { layout, ctx, row_painter, table_id, .. } = *f;
    if let Some(source)=egui::DragAndDrop::payload::<StringRowDrag>(ctx).filter(|source|source.table==table_id) {
        if let Some((index,_))=drop_indicator {
            let target=layout.row_group(layout.rows[index]);
            let changing_prefix=!source.whole_group && target.is_some()
                && source.indices.iter().any(|index|layout.group_for(*index)!=target);
            egui::Tooltip::always_open(ctx.clone(),row_painter.layer_id(),table_id.with("drag feedback"),egui::PopupAnchor::Pointer)
                .gap(32.0).show(|ui| {
                    let copy=ui.input(|input|input.modifiers.ctrl);
                    let action=if copy {"Copy"}else{"Move"};
                    let count=if source.whole_group {layout.groups.iter().filter(|group| !group.is_ungrouped()
                        && group.indices.iter().all(|index|source.indices.contains(index))).count()}else{source.indices.len()};
                    let kind=if source.whole_group {"group"}else{"string"};
                    let mut lines=vec![format!("{action} {count} {kind}{}",if count==1 {""}else{"s"})];
                    if changing_prefix {
                        let prefix=&layout.groups[target.unwrap()].prefix;
                        lines.push(format!("Prefix will be changed to {prefix}_"));
                        if !copy {lines.push("References in other tags are not updated.".into());}
                    }
                    let font=TextStyle::Body.resolve(ui.style());
                    let width=lines.iter().map(|line|ui.painter().layout_no_wrap(line.clone(),font.clone(),text_dark()).size().x)
                        .fold(0.0,f32::max);
                    ui.set_width(width.min((ctx.content_rect().width()-32.0).max(1.0)));
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min),|ui| {
                        for line in lines {ui.add(egui::Label::new(line).wrap());}
                    });
                });
        }
        ctx.set_cursor_icon(if drop_indicator.is_some() {
            if ctx.input(|input|input.modifiers.ctrl) {
                paint_string_copy_badge(ctx,table_id);
                egui::CursorIcon::Copy
            } else {egui::CursorIcon::Grabbing}
        } else {egui::CursorIcon::NotAllowed});
    }
    // A gap has one identity regardless of which adjacent row was hovered.
    // Resolve it from this frame's two row bounds, then paint last so a
    // following row's gapless background cannot hide half of the stroke.
    if let Some((index, below)) = drop_indicator {
        let gap = index + usize::from(below);
        let above = gap.checked_sub(1).and_then(|index| row_rects.get(&index));
        let below = row_rects.get(&gap);
        let y = match (above, below) {
            (Some(a), Some(b)) => (a.bottom() + b.top()) * 0.5,
            (Some(a), None) => a.bottom() + row_spacing * 0.5,
            (None, Some(b)) => b.top() - row_spacing * 0.5,
            (None, None) => unreachable!("hovered row has recorded bounds"),
        };
        row_painter.hline(above.or(below).unwrap().x_range(), y,
            Stroke::new(2.0, ctx.global_style().visuals.selection.stroke.color));
    }

}

/// Carries out a drop of rows or groups: a move into another group (changing
/// their IDs), a copy, or a reorder.
pub(super) fn apply_drop(
    drop: StringDrop, list: &StringList, layout: &display::Layout, edit: &mut FieldEditContext<'_>,
    view: &mut StringListView,
) {
    let StringDrop { indices: from, before, whole_group, copy, target_group } = drop;
    if edit.buffers.has_changed_prefix(&string_draft_prefix(edit.tag_key)) {
        set_status(edit, Status::warning("Finish or cancel the current string edit before reordering."));
        return;
    }
    if !whole_group && let Some(target)=target_group
        && (copy || from.iter().any(|index|layout.group_for(*index) != Some(target))) {
        let prefix=&layout.groups[target].prefix;
        let mut ordered=layout.selected_in_display_order(&from);
        // Physical insertion is ascending; reverse for descending display.
        if view.descending {ordered.reverse();}
        match super::string_group_edit::transfer(list,&ordered,before,prefix,copy) {
            Ok(plan) => {
                edit.ops.string_list_ops.extend(plan.edits.into_iter().map(|edit_op|StringListOp {game:edit.game,edit:edit_op}));
                view.selected=(plan.at..plan.at+plan.count).collect();
                view.anchor=Some(plan.at);
                view.scroll_to=Some(plan.at);
                view.scroll_group=None;
                view.expanded.insert(prefix.clone());
                view.completion.close();
            }
            Err(error) => set_status(edit,Status::error(error)),
        }
        return;
    }
    if copy {
        if whole_group {
            let mut groups: Vec<_>=layout.groups.iter().filter(|group| !group.is_ungrouped()
                && group.indices.iter().all(|index|from.contains(index))).collect();
            if view.descending {groups.reverse();}
            let prefixes:Vec<_>=groups.iter().map(|group|group.prefix.as_str()).collect();
            match super::string_group_edit::duplicate_many(list,&prefixes) {
                Ok(copies) => {
                    let scroll=copies.get(if view.descending {copies.len().saturating_sub(1)}else{0}).map(|(prefix,_)|prefix.clone());
                    let mut entries=Vec::new();
                    for (source,(target,mut members)) in groups.iter().zip(copies) {
                        if source.open {view.expanded.insert(target);}
                        entries.append(&mut members);
                    }
                    insert_entries(edit,view,before,entries);
                    view.scroll_to=None;
                    view.scroll_group=scroll;
                }
                Err(error)=>set_status(edit,Status::error(error)),
            }
        } else {
            let mut taken = list.entries.iter().filter_map(|entry|entry.id.clone()).collect();
            let copies = from.iter().map(|&index| {
                let mut entry = list.entries[index].clone();
                entry.id = entry.id.map(|id|unused_copy_id(&id,&mut taken,list.storage));
                entry
            }).collect();
            insert_entries(edit,view,before,copies);
        }
        return;
    }
    let mut order = if whole_group {
        let mut ordered=layout.selected_in_display_order(&from);
        if view.descending {ordered.reverse();}
        move_ordered_string_rows(list.entries.len(),&ordered,before)
    } else {move_string_rows(list.entries.len(), &from, before)};
    if !whole_group && let Some(group) = from.first().and_then(|index| layout.group_for(*index)) {
        // Group members can be interleaved in storage. Reorder only their
        // existing slots so other groups retain every stored index.
        let members = &layout.groups[group].indices;
        let moved: Vec<_> = order.iter().copied().filter(|index| members.contains(index)).collect();
        order = (0..list.entries.len()).collect();
        for (&slot, index) in members.iter().zip(moved) { order[slot] = index; }
    }
    if order.iter().enumerate().any(|(new, &old)| new != old) {
        view.selected = order.iter().enumerate().filter_map(|(new, old)| view.selected.contains(old).then_some(new)).collect();
        view.anchor = view.anchor.and_then(|old| order.iter().position(|&index| index == old));
        if whole_group {
            view.scroll_to = None;
            view.scroll_group = layout.groups.iter().find(|group| !group.is_ungrouped()
                && group.indices.iter().all(|index|from.contains(index))).map(|group|group.prefix.clone());
        } else {
            view.scroll_group = None;
            view.scroll_to = order.iter().position(|index| from.contains(index));
        }
        view.completion.close();
        edit.ops.block_ops.push(crate::core::document::ops::BlockOp {
            path: list.storage.rows_block().to_owned(),
            kind: crate::core::document::ops::BlockEdit::Reorder { order },
        });
    }
}

/// Windows' windowing backend maps the native Copy cursor to an arrow.
/// Paint the missing plus badge without replacing the user's cursor theme.
pub(super) fn paint_string_copy_badge(ctx: &egui::Context, table: egui::Id) {
    let Some(pointer)=ctx.pointer_hover_pos() else {return;};
    let rect=egui::Rect::from_min_size(pointer+Vec2::new(14.0,16.0),Vec2::splat(14.0));
    let painter=ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip,table.with("copy badge")));
    painter.rect(rect,2.0,Color32::WHITE,Stroke::new(1.0,Color32::BLACK),egui::StrokeKind::Inside);
    painter.hline(rect.center().x-3.0..=rect.center().x+3.0,rect.center().y,Stroke::new(1.5,Color32::BLACK));
    painter.vline(rect.center().x,rect.center().y-3.0..=rect.center().y+3.0,Stroke::new(1.5,Color32::BLACK));
}

pub(super) fn string_table_column(
    row: &mut egui_extras::TableRow<'_, '_>, bounds: &mut egui::Rect,
    selection_fill: Color32, contents: impl FnOnce(&mut Ui),
) {
    row.col(|ui| {
        *bounds = bounds.union(ui.max_rect());
        ui.visuals_mut().selection.bg_fill = selection_fill;
        contents(ui);
    });
}

/// An ungrouped run has its own top gutter, independent of row striping.
pub(super) fn string_entry_column(
    row: &mut egui_extras::TableRow<'_, '_>, bounds: &mut egui::Rect,
    selection_fill: Color32, inset: f32, painter: &egui::Painter, background: Color32,
    contents: impl FnOnce(&mut Ui),
) {
    if inset == 0.0 {return string_table_column(row,bounds,selection_fill,contents);}
    row.col(|ui| {
        let cell=ui.max_rect();
        let content=egui::Rect::from_min_max(cell.min+Vec2::new(0.0,inset),cell.max);
        *bounds=bounds.union(content);
        let gutter=egui::Rect::from_min_max(cell.min,egui::pos2(cell.right(),content.top()))
            .expand2(Vec2::new(ui.spacing().item_spacing.x*0.5,0.0));
        painter.rect_filled(gutter,0.0,background);
        ui.visuals_mut().selection.bg_fill=selection_fill;
        ui.scope_builder(egui::UiBuilder::new().max_rect(content)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),contents);
    });
}

/// How a group's header row paints its cells: the row painter, the header's
/// fill, whether the group is open (square bottom corners), the table's
/// bounds the bar spans, and the table background under each cell.
#[derive(Clone, Copy)]
pub(super) struct GroupHeaderPaint<'a> {
    pub(super) painter: &'a egui::Painter,
    pub(super) fill: Color32,
    pub(super) open: bool,
    pub(super) table: egui::Rect,
    pub(super) background: Color32,
}

/// Use current cell bounds, not TableRow::response's previous-pass UI bounds.
/// Repaint after each cell's automatic stripe/hover but before its controls/text.
pub(super) fn string_group_column(
    row: &mut egui_extras::TableRow<'_, '_>, paint: GroupHeaderPaint<'_>,
    bounds: &mut egui::Rect, contents: impl FnOnce(&mut Ui),
) {
    let GroupHeaderPaint { painter, fill, open, table, background } = paint;
    row.col(|ui| {
        let cell = ui.max_rect();
        let padded = egui::Rect::from_min_max(cell.min + Vec2::new(0.0, 8.0), cell.max);
        *bounds = bounds.union(padded);
        let clip = cell.expand2(ui.spacing().item_spacing * 0.5).intersect(painter.clip_rect());
        let painter = painter.with_clip_rect(clip);
        painter.rect_filled(clip, 0.0, background);
        let header = egui::Rect::from_min_max(egui::pos2(table.left(), padded.top()), egui::pos2(table.right(), padded.bottom()));
        painter.rect_filled(header, if open { egui::CornerRadius { nw:4, ne:4, sw:0, se:0 } } else { egui::CornerRadius::same(4) }, fill);
        ui.scope_builder(egui::UiBuilder::new().max_rect(padded).layout(egui::Layout::left_to_right(egui::Align::Center)), contents);
    });
}

pub(super) fn string_grabber(ui: &mut Ui, draggable: bool) -> egui::Response {
    let mut bounds = ui.available_rect_before_wrap();
    bounds.min.x += 8.0;
    bounds.max.x -= 2.0;
    ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(18.0, 30.0),
            if draggable { Sense::click_and_drag() } else { Sense::click() });
        for x in [-2.5, 2.5] { for y in [-6.0, 0.0, 6.0] {
            ui.painter().circle_filled(rect.center() + Vec2::new(x,y), 1.2, subtle_dark());
        } }
        response
    }).inner
}

/// The row a drop lands on: the table's layout, the row and its display
/// index, the sort direction, and how many strings the list holds.
#[derive(Clone, Copy)]
pub(super) struct RowDropSite<'a> {
    pub(super) layout: &'a display::Layout,
    pub(super) row: DisplayRow,
    pub(super) display_index: usize,
    pub(super) descending: bool,
    pub(super) count: usize,
}

pub(super) fn string_drop_target(ctx: &egui::Context, response: &egui::Response, site: RowDropSite<'_>,
    table: egui::Id, indicator: &mut Option<(usize, bool)>,
) -> Option<StringDrop> {
    let RowDropSite { layout, row, display_index, descending, count } = site;
    let below = ctx.pointer_hover_pos().is_some_and(|pos| pos.y > response.rect.center().y);
    if response.dnd_hover_payload::<StringRowDrag>().is_some_and(|source| source.table == table
        && (if source.whole_group { layout.accepts_group_drop(row, below) }
            else { layout.accepts_row_drop(&source.indices, row) })) {
        *indicator = Some((display_index, below));
    }
    response.dnd_release_payload::<StringRowDrag>().filter(|source| source.table == table
        && (if source.whole_group { layout.accepts_group_drop(row, below) }
            else { layout.accepts_row_drop(&source.indices, row) }))
        .map(|source| {
            let before = if !source.whole_group && matches!(row,DisplayRow::Group(group) if !layout.groups[group].open) && below {
                display::insertion_index(&layout.groups[match row {DisplayRow::Group(group)=>group,_=>unreachable!()}],StringSort::Index,descending,count)
            } else { layout.drop_before(row,below,descending,source.whole_group,count) };
            StringDrop {indices:source.indices.clone(),before,whole_group:source.whole_group,
                copy:ctx.input(|input|input.modifiers.ctrl),target_group:layout.row_group(row)}
        })
}

/// Keep headers and row contents equally inset from the column dividers.
pub(super) fn padded_table_cell<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap().shrink2(Vec2::new(8.0, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), contents).inner
}

pub(super) fn padded_index_cell<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap().shrink2(Vec2::new(8.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)),
        contents,
    ).inner
}

/// Modified field clicks select rows rather than moving the text caret. The
/// field keeps its widget ID and appearance, but temporarily senses clicks.
pub(super) fn text_row_selection_gesture(ui: &Ui, checkboxes: bool) -> bool {
    let rect = ui.available_rect_before_wrap();
    let selecting = !checkboxes && ui.input(|input| {
        (input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift)
            && (input.pointer.primary_down() || input.pointer.button_released(egui::PointerButton::Primary))
            && input.pointer.interact_pos().is_some_and(|pos| rect.contains(pos))
    });
    if selecting && ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary)) {
        ui.memory_mut(|memory| {
            if let Some(focused) = memory.focused() { memory.surrender_focus(focused); }
        });
    }
    selecting
}
/// Change the selection for a click on string `index`'s number.
/// A row click. A Shift range runs over the rows shown, or, when the anchor
/// is in a closed group (a header click or Ctrl+A can put it there), over
/// `order`, every entry in display order with closed groups' members at
/// their headers: before, an anchor nothing showed made a Shift-click drop
/// the whole selection.
pub(super) fn select(view: &mut StringListView, visible: &[usize], order: &[usize], index: usize, modifiers: egui::Modifiers) {
    if modifiers.shift
        && let Some(anchor) = view.anchor
        && let Some((rows, from, to)) = [visible, order].into_iter().find_map(|rows| {
            Some((rows, rows.iter().position(|&i| i == anchor)?, rows.iter().position(|&i| i == index)?))
        })
    {
        let (from, to) = (from.min(to), from.max(to));
        if !modifiers.command && !modifiers.ctrl {
            view.selected.clear();
        }
        view.selected.extend(&rows[from..=to]);
        return;
    }
    if modifiers.command || modifiers.ctrl {
        if !view.selected.remove(&index) {
            view.selected.insert(index);
        }
    } else {
        view.selected = BTreeSet::from([index]);
    }
    view.anchor = Some(index);
}

/// Header range selection follows displayed groups, skipping standalone rows.
pub(super) fn select_group(view: &mut StringListView, layout: &display::Layout, group: usize, modifiers: egui::Modifiers) {
    if modifiers.shift && let Some(anchor)=view.anchor.and_then(|index|layout.group_for(index)) {
        if !modifiers.ctrl && !modifiers.command {view.selected.clear();}
        for group in &layout.groups[anchor.min(group)..=anchor.max(group)] {
            view.selected.extend(group.members.iter().copied());
        }
        return;
    }
    let members=&layout.groups[group].members;
    if modifiers.ctrl || modifiers.command {
        if members.iter().all(|index|view.selected.contains(index)) {
            view.selected.retain(|index| !members.contains(index));
        } else {view.selected.extend(members.iter().copied());}
    } else {view.selected=members.iter().copied().collect();}
    view.anchor=members.first().copied();
}

pub(super) fn select_context_row(view: &mut StringListView, index: usize) {
    if !view.selected.contains(&index) {
        view.selected = BTreeSet::from([index]);
        view.anchor = Some(index);
    }
}

/// Remove the selected entries, then insert them together at an original-list boundary.
pub(super) fn move_string_rows(count: usize, selected: &BTreeSet<usize>, before: usize) -> Vec<usize> {
    move_ordered_string_rows(count,&selected.iter().copied().collect::<Vec<_>>(),before)
}

pub(super) fn move_ordered_string_rows(count: usize, ordered: &[usize], before: usize) -> Vec<usize> {
    let selected:BTreeSet<_>=ordered.iter().copied().collect();
    let before=before.min(count);
    let at=(0..before).filter(|index| !selected.contains(index)).count();
    let mut order:Vec<_>=(0..count).filter(|index| !selected.contains(index)).collect();
    order.splice(at..at,ordered.iter().copied().filter(|&index|index<count));
    order
}
