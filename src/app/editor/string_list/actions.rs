//! What the table's menus and toolbar do: the group and row menus, the text clipboard menu, and applying their actions.

use super::*;

pub(super) fn draw_group_menu(ui: &mut Ui, cache: &ListCache, target: &GroupMenuTarget,
    editable: bool, edit: &FieldEditContext<'_>, view: &mut StringListView, actions: &mut ToolbarActions,
) {
    if target.revision != cache.revision { ui.label("The group changed. Open its menu again."); return; }
    if view.group_rename.is_some() { ui.label("Finish or cancel the group rename first."); return; }
    let busy = edit.buffers.has_changed_prefix(&format!("{}|strings|",edit.tag_key)) || !edit.string_list_ops.is_empty();
    let change = editable && !busy;
    if icon_text_button(ui,ButtonIcon::Rename,"Rename Group",change)
        .on_disabled_hover_text("Finish or cancel the current string edit before renaming a group.").clicked() {
        view.group_rename=Some(GroupRename {prefix:target.prefix.clone(),text:target.prefix.clone(),
            content_stamp:crate::core::document::ContentStamp{document:cache.revision.document,revision:cache.revision.edit},focus:true,error:None,pending_merge:None});
        ui.ctx().request_repaint(); ui.close();
    }
    if icon_text_button(ui,ButtonIcon::Duplicate,"Duplicate Group",change).clicked() {
        actions.group_duplicate=Some((target.prefix.clone(),if view.sort==StringSort::Index {target.below}else{cache.list.entries.len()}));
        ui.close();
    }
    if icon_text_button(ui,ButtonIcon::Garbage,"Delete Group",change).clicked() {
        view.selected.clone_from(&target.indices);
        actions.remove = true;
        ui.close();
    }
}

pub(super) fn draw_group_rename(ui: &mut Ui, count: usize, edit: &FieldEditContext<'_>, rename: &mut GroupRename,
    actions: &mut ToolbarActions,
) -> egui::Response {
    let id=edit.widget_id(("group prefix",&rename.prefix));
    let was_focused=ui.memory(|memory|memory.has_focus(id));
    let focus=std::mem::take(&mut rename.focus);
    let count=count.to_string();
    let font=bold_font(12.5);
    let count_width=ui.painter().layout_no_wrap(count.clone(),font.clone(),text_dark()).size().x;
    let frame=egui::Frame::new().fill(foundation_input())
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .stroke(if rename.error.is_some() {invalid_value_stroke()}else{Stroke::new(1.0, foundation_input_edge())})
        .inner_margin(egui::Margin {left:4,right:(count_width+12.0).ceil() as i8,top:2,bottom:2});
    let response=ui.add_sized(Vec2::new(ui.available_width(),BUTTON_HEIGHT),
        crate::app::ui_kit::singleline_text_edit(&mut rename.text).id(id).font(TextStyle::Monospace)
            .vertical_align(egui::Align::Center).frame(frame).interactive(rename.pending_merge.is_none()));
    ui.painter().text(egui::pos2(response.rect.right()-8.0,response.rect.center().y),egui::Align2::RIGHT_CENTER,
        count,font,text_dark().gamma_multiply(0.5));
    if focus && rename.pending_merge.is_none() {
        response.request_focus();
        if let Some(mut state)=egui::TextEdit::load_state(ui.ctx(),id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0),
                egui::text::CCursor::new(rename.text.chars().count()))));
            state.store(ui.ctx(),id);
        }
    }
    if response.changed() {rename.error=super::string_group_edit::normalize_prefix(&rename.text).err();}
    let escaped=(was_focused || response.has_focus() || response.lost_focus()) && ui.input(|input|input.key_pressed(egui::Key::Escape));
    if escaped { actions.cancel_group_rename=true; response.surrender_focus(); }
    else if rename.pending_merge.is_none() && !focus && ((was_focused && ui.input(|input|input.key_pressed(egui::Key::Enter))) || response.lost_focus()) {
        match super::string_group_edit::normalize_prefix(&rename.text) {
            Ok(target) => {actions.group_rename=Some((rename.prefix.clone(),target));rename.error=None;}
            Err(error) => {rename.error=Some(error);rename.focus=true;ui.ctx().request_repaint();}
        }
    }
    response
}

pub(super) fn draw_group_merge(ui: &Ui, edit: &FieldEditContext<'_>, view: &mut StringListView, actions: &mut ToolbarActions) {
    let Some(rename)=view.group_rename.as_ref() else {return;};
    let Some(target)=rename.pending_merge.clone() else {return;};
    let prefix=rename.prefix.clone();
    let mut confirm=false;
    let mut cancel=false;
    let modal=egui::Modal::new(edit.widget_id("confirm string group merge")).show(ui.ctx(),|ui| {
        ui.set_width(340.0);
        ui.heading("Merge String Groups?");
        ui.label(format!("The group '{target}' already exists."));
        ui.horizontal(|ui| {
            confirm=icon_text_button(ui,ButtonIcon::Confirm,"Merge",true).clicked();
            cancel=icon_text_button(ui,ButtonIcon::Clear,"Cancel",true).clicked();
        });
    });
    if confirm {actions.group_rename=Some((prefix,target));actions.approve_group_merge=true;}
    else if cancel || modal.should_close() {
        let rename=view.group_rename.as_mut().unwrap();
        rename.pending_merge=None;rename.focus=true;ui.ctx().request_repaint();
    }
}

pub(super) fn insert_menu(ui: &mut Ui, count: usize, editable: bool, clipboard: Option<&RowData>, actions: &mut ToolbarActions) {
    let clipboard = clipboard.filter(|_| row_clipboard::insert_active(ui.ctx()));
    if let Some(data) = clipboard {
        let cutting = row_clipboard::cut(ui.ctx()).is_some_and(|active| active.token == data.token);
        let kind = if cutting { "Cut" } else { "Copied" };
        let rows = if data.rows.len() == 1 { format!("{kind} Row") } else { format!("{} {kind} Rows", data.rows.len()) };
        for (mode, position) in [(PasteMode::Above, "Above"), (PasteMode::Below, "Below")] {
            let icon = if mode == PasteMode::Below { ButtonIcon::InsertRowBelow } else { ButtonIcon::InsertRow };
            if icon_text_button(ui, icon, format!("Insert {rows} {position}"), editable).clicked() {
                actions.paste = Some((mode, data.clone()));
                ui.close();
            }
        }
        return;
    }
    let rows = if count == 1 { "Row".to_owned() } else { format!("{count} Rows") };
    if icon_text_button(ui, ButtonIcon::InsertRow, format!("Insert {rows} Above"), editable && count > 0).clicked() {
        actions.insert = true;
        ui.close();
    }
    if icon_text_button(ui, ButtonIcon::InsertRowBelow, format!("Insert {rows} Below"), editable && count > 0).clicked() {
        actions.insert_below = true;
        ui.close();
    }
}

/// Only inspect the OS clipboard while a row menu is open. Tests provide an
/// isolated clipboard so they never read or replace the user's real clipboard.
/// What a row menu offers: how many rows it acts on, whether the tag is
/// editable and its rows can be added or removed, whether it opened over a
/// cell's text (row commands then say "Rows"), and whether the table is
/// grouped (no paste, cut or copy there).
#[derive(Clone, Copy)]
pub(super) struct RowMenu {
    pub(super) count: usize,
    pub(super) editable: bool,
    pub(super) structural: bool,
    pub(super) text_context: bool,
    pub(super) grouped: bool,
}

pub(super) fn row_actions_menu(ui: &mut Ui, menu: RowMenu, clipboard: Option<&RowData>, actions: &mut ToolbarActions) {
    let RowMenu { count, editable, structural, text_context, grouped } = menu;
    if !grouped {
    insert_menu(ui, count, structural, clipboard, actions);
    let paste_label = if text_context { "Paste Rows" } else { "Paste" };
    let paste = if text_context {
        icon_text_button(ui, ButtonIcon::Paste, paste_label, editable && clipboard.is_some())
    } else {
        shortcut_menu_button(ui, paste_label, Some(ButtonIcon::Paste), egui::Modifiers::COMMAND, egui::Key::V, editable && clipboard.is_some())
    };
    if paste.on_disabled_hover_text(if editable { "Copy valid string rows to the clipboard first." } else { "This tag is read-only." }).clicked() {
        actions.paste = clipboard.cloned().map(|data| (PasteMode::Overwrite, data));
        ui.close();
    }
    ui.separator();
    let cut = if text_context {
        icon_text_button(ui, ButtonIcon::Cut, "Cut Rows", structural && count > 0)
    } else {
        shortcut_menu_button(ui, "Cut", Some(ButtonIcon::Cut), egui::Modifiers::COMMAND, egui::Key::X, structural && count > 0)
    };
    if cut.clicked() { actions.cut = true; ui.close(); }
    let copy = if text_context {
        icon_text_button(ui, ButtonIcon::Copy, "Copy Rows", count > 0)
    } else {
        shortcut_menu_button(ui, "Copy", Some(ButtonIcon::Copy), egui::Modifiers::COMMAND, egui::Key::C, count > 0)
    };
    if copy.clicked() {
        actions.copy = true;
        ui.close();
    }
    }
    if shortcut_menu_button(ui, "Duplicate", Some(ButtonIcon::Duplicate), egui::Modifiers::COMMAND, egui::Key::D, structural && count > 0).clicked() {
        actions.duplicate = true;
        ui.close();
    }
    let delete = if text_context {
        icon_text_button(ui, ButtonIcon::Garbage, "Delete Rows", structural && count > 0)
    } else {
        shortcut_menu_button(ui, "Delete", Some(ButtonIcon::Garbage), egui::Modifiers::NONE, egui::Key::Delete, structural && count > 0)
    };
    if delete.clicked() {
        actions.remove = true;
        ui.close();
    }
}

pub(super) fn apply_text_menu_event(ui: &Ui, id: egui::Id) {
    let event = ui.data_mut(|data| {
        let key = id.with("text menu event");
        let event = data.get_temp::<StringTextCommand>(key);
        data.remove::<StringTextCommand>(key);
        event
    });
    match event {
        Some(StringTextCommand::Cut(selection)) => {
            restore_text_menu_selection(ui, id, Some(selection));
            ui.input_mut(|input| input.events.insert(0, egui::Event::Cut));
        }
        Some(StringTextCommand::Paste(selection)) => {
            restore_text_menu_selection(ui, id, selection);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        Some(StringTextCommand::SelectAll(selection)) => restore_text_menu_selection(ui, id, Some(selection)),
        None => {}
    }
}

pub(super) fn restore_text_menu_selection(ui: &Ui, id: egui::Id, selection: Option<egui::text::CCursorRange>) {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state.cursor.set_char_range(selection);
    state.store(ui.ctx(), id);
    ui.memory_mut(|memory| memory.request_focus(id));
}

pub(super) fn remember_text_menu_selection(ui: &Ui, id: egui::Id, rect: egui::Rect) {
    if ui.rect_contains_pointer(rect) && ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Secondary)) {
        // TextEdit can lose focus and collapse its selection on the press,
        // before the context menu opens on release.
        let selection = egui::TextEdit::load_state(ui.ctx(), id).and_then(|state| state.cursor.char_range());
        ui.data_mut(|data| data.insert_temp(id.with("context selection"), selection));
    }
}

pub(super) fn text_clipboard_menu(ui: &mut Ui, target: &StringTextMenu, editable: bool) {
    let StringTextMenu { id, text, selection } = target;
    let id = *id;
    let selected = selection.is_some_and(|range| !range.is_empty());
    if shortcut_menu_button(ui, "Cut Text", Some(ButtonIcon::Cut), egui::Modifiers::COMMAND, egui::Key::X, editable && selected).clicked() {
        ui.data_mut(|data| data.insert_temp(id.with("text menu event"), StringTextCommand::Cut(selection.unwrap())));
        ui.ctx().request_repaint();
        ui.close();
    }
    if shortcut_menu_button(ui, "Copy Text", Some(ButtonIcon::Copy), egui::Modifiers::COMMAND, egui::Key::C, selected).clicked() {
        ui.ctx().copy_text(selection.unwrap().slice_str(text).to_owned());
        ui.close();
    }
    if shortcut_menu_button(ui, "Paste Text", Some(ButtonIcon::Paste), egui::Modifiers::COMMAND, egui::Key::V, editable).clicked() {
        ui.data_mut(|data| data.insert_temp(id.with("text menu event"), StringTextCommand::Paste(*selection)));
        ui.ctx().request_repaint();
        ui.close();
    }
    if shortcut_menu_button(ui, "Select All Text", Some(ButtonIcon::SelectAll), egui::Modifiers::COMMAND, egui::Key::A, true).clicked() {
        ui.data_mut(|data| data.insert_temp(id.with("text menu event"), StringTextCommand::SelectAll(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count())))));
        ui.ctx().request_repaint();
        ui.close();
    }
}

/// Apply what the toolbar and keys asked for.
pub(super) fn apply_actions(
    _ui: &Ui,
    list: &StringList,
    _syntax: &TextSyntax,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
    view: &mut StringListView,
    mut actions: ToolbarActions,
) {
    if list.storage == Storage::HudMessages && edit.hud_message_usage.locked(expert_mode)
        && (actions.add || actions.insert || actions.insert_below || actions.duplicate || actions.remove || actions.cut) {
        set_status(edit, Status::warning(super::hud_messages::EXPERT_REQUIRED));
        return;
    }
    if view.grouped == Some(true) {
        actions.copy = false;
        actions.cut = false;
        actions.paste = None;
        actions.insert = false;
        actions.insert_below = false;
    }
    // String drafts are keyed by row index, so an insert or a removal under a
    // draft still holding a change (a refused one stays after its cell loses
    // focus) would move it onto another string, and the next Enter would write
    // it there. Drag-drop, group rename and row paste refuse the same way.
    let structural = actions.add || actions.insert || actions.insert_below || actions.duplicate
        || actions.remove || actions.group_add.is_some() || actions.group_duplicate.is_some();
    if structural && edit.buffers.has_changed_prefix(&format!("{}|strings|", edit.tag_key)) {
        set_status(edit, Status::warning("Finish or cancel the current string edit before adding, inserting, duplicating or deleting strings."));
        actions.add = false;
        actions.insert = false;
        actions.insert_below = false;
        actions.duplicate = false;
        actions.remove = false;
        actions.group_add = None;
        actions.group_duplicate = None;
    }
    let count = list.entries.len();
    if row_clipboard::cut(_ui.ctx()).is_some_and(|active| edit.string_row_document.as_ref() == Some(&active.source))
        && edit.buffers.has_changed_prefix(&format!("{}|strings|", edit.tag_key)) {
        row_clipboard::cancel_cut(_ui.ctx());
        set_status(edit, Status::warning("Cut cancelled because the source changed. The clipboard can still be pasted as a copy."));
    }
    if actions.cancel_group_rename { view.group_rename = None; }
    if let Some((prefix,text)) = actions.group_rename {
        if edit.buffers.has_changed_prefix(&format!("{}|strings|", edit.tag_key)) || !edit.string_list_ops.is_empty() {
            set_status(edit,Status::warning("Finish or cancel the current string edit before renaming a group."));
            if let Some(rename) = &mut view.group_rename { rename.focus = true; }
        } else { match super::string_group_edit::rename(list,&prefix,&text) {
            Err(error) => if let Some(rename) = &mut view.group_rename { rename.error=Some(error); rename.focus=true; },
            Ok(plan) if plan.merge && !actions.approve_group_merge => {
                if let Some(rename) = &mut view.group_rename { rename.pending_merge=Some(plan.target); }
                _ui.ctx().request_repaint();
            }
            Ok(plan) => {
                edit.string_list_ops.extend(plan.edits.into_iter().map(|edit_op|StringListOp {game:edit.game,edit:edit_op}));
                view.selected=plan.indices.into_iter().collect();
                view.anchor=view.selected.first().copied();
                let was_open=view.expanded.remove(&prefix);
                if was_open && !plan.merge { view.expanded.insert(plan.target.clone()); }
                view.scroll_to=None;
                view.scroll_group=Some(plan.target);
                view.group_rename=None;
            }
        } }
    }
    if let Some((prefix,at)) = actions.group_duplicate {
        match super::string_group_edit::duplicate(list,&prefix) {
            Ok((target,entries)) => {
                let open=view.expanded.contains(&prefix);
                insert_entries(edit,view,at,entries);
                if open { view.expanded.insert(target.clone()); }
                view.scroll_to=None;
                view.scroll_group=Some(target);
            }
            Err(error) => set_status(edit,Status::error(error)),
        }
    }
    let last = view.selected.last().copied();
    if let Some((prefix, at)) = actions.group_add {
        let mut entry = list.new_entry();
        let stem = entry.id.as_deref().unwrap_or("new_string");
        let base = format!("{prefix}_{stem}");
        entry.id = Some(std::iter::once(base.clone()).chain((1..).map(|n| format!("{base}_{n}")))
            .find(|id| !list.entries.iter().any(|entry| entry.id.as_ref() == Some(id))).expect("unbounded"));
        if view.sort == StringSort::StringId {
            view.new_group_ids.push(entry.id.clone().expect("group additions have an ID"));
        }
        insert_entries(edit, view, at, vec![entry]);
        view.expanded.insert(prefix);
        view.focus_new = Some(at);
    }
    if actions.add {
        insert_entries(edit, view, count, vec![list.new_entry()]);
        view.focus_new = Some(count);
    }
    if actions.insert || actions.insert_below {
        let groups = insertion_groups(&view.selected, actions.insert_below);
        let mut taken: BTreeSet<String> = list.entries.iter().filter_map(|entry| entry.id.clone()).collect();
        // Descending original positions keep every insertion at the intended entry.
        for &(at, count) in groups.iter().rev() {
            edit.string_list_ops.push(StringListOp { game: edit.game,
                edit: StringListEdit::Insert { at, entries: blank_entries(list, count, &mut taken) } });
        }
        let mut added = 0;
        view.selected.clear();
        for (at, count) in groups {
            view.selected.extend(at + added..at + added + count);
            added += count;
        }
        view.anchor = view.selected.first().copied();
        view.scroll_to = view.anchor;
    }
    if actions.duplicate && let Some(last) = last {
        let mut taken: BTreeSet<String> = list.entries.iter().filter_map(|entry| entry.id.clone()).collect();
        let copies = view
            .selected
            .iter()
            .map(|&index| {
                let mut entry = list.entries[index].clone();
                entry.id = entry.id.map(|id| unused_copy_id(&id, &mut taken, list.storage));
                entry
            })
            .collect();
        insert_entries(edit, view, last + 1, copies);
    }
    if actions.remove && !view.selected.is_empty() {
        remove_selected(edit, view);
    }
    if actions.copy || actions.cut {
        edit.string_row_request = Some(RowRequest { action: RowAction::Copy { cut: actions.cut }, selected: view.selected.clone(), language: view.language, scope: edit.view_scope.to_owned() });
    }
    if let Some((mode, data)) = actions.paste {
        edit.string_row_request = Some(RowRequest { action: RowAction::Paste { mode, data }, selected: view.selected.clone(), language: view.language, scope: edit.view_scope.to_owned() });
    }

}

/// Each consecutive selected run gets its own equally sized insertion.
pub(super) fn insertion_groups(selected: &BTreeSet<usize>, below: bool) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut indices = selected.iter().copied().peekable();
    while let Some(start) = indices.next() {
        let mut end = start + 1;
        while indices.peek() == Some(&end) {
            indices.next();
            end += 1;
        }
        groups.push((if below { end } else { start }, end - start));
    }
    groups
}

pub(super) fn blank_entries(list: &StringList, count: usize, taken: &mut BTreeSet<String>) -> Vec<StringEntry> {
    (0..count).map(|_| {
        let mut entry = list.new_entry();
        if entry.id.is_some() {
            let id = std::iter::once("new_string".to_owned()).chain((1..).map(|n| format!("new_string_{n}")))
                .find(|id| !taken.contains(id)).expect("unbounded");
            taken.insert(id.clone());
            entry.id = Some(id);
        }
        entry
    }).collect()
}

/// `id` with `_copy` (or `_copy_2`, …) added, unused by any id in `taken`,
/// which it joins.
pub(super) fn unused_copy_id(id: &str, taken: &mut BTreeSet<String>, storage: Storage) -> String {
    for number in 1.. {
        let suffix = if number == 1 { "_copy".to_owned() } else { format!("_copy_{number}") };
        let candidate = if storage == Storage::HudMessages { row_clipboard::fit_hud_name(id, &suffix) } else { format!("{id}{suffix}") };
        if taken.insert(candidate.clone()) { return candidate; }
    }
    unreachable!()
}

pub(super) fn insert_entries(edit: &mut FieldEditContext<'_>, view: &mut StringListView, at: usize, entries: Vec<StringEntry>) {
    let count = entries.len();
    edit.string_list_ops.push(StringListOp { game: edit.game, edit: StringListEdit::Insert { at, entries } });
    view.selected = (at..at + count).collect();
    view.anchor = Some(at);
    view.scroll_to = Some(at);
}

pub(super) fn remove_selected(edit: &mut FieldEditContext<'_>, view: &mut StringListView) {
    let indices: Vec<usize> = view.selected.iter().copied().collect();
    let first = indices.first().copied();
    edit.string_list_ops.push(StringListOp { game: edit.game, edit: StringListEdit::Remove { indices } });
    view.selected.clear();
    view.anchor = None;
    // A deleted row's former index can now belong to a different, closed
    // group. Keep the current viewport instead of revealing that new occupant.
    view.scroll_to = if view.grouped == Some(true) {None} else {first};
    view.scroll_group = None;
}

pub(super) fn set_status(edit: &mut FieldEditContext<'_>, message: Status) {
    if let Some(status) = edit.status.as_deref_mut() {
        *status = message;
    }
}
