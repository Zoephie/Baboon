//! Completion in a text cell: the `&name` and markup suggestions and inserting one.

use super::*;

/// The glyph or keyword being typed at byte `cursor`, unless Escape closed
/// its list or the caret follows a completed name.
pub(super) fn open_completion(
    syntax: &TextSyntax,
    shown: &str,
    cursor: usize,
    completion: &mut CompletionView,
    key: &str,
) -> Option<strings::Completion> {
    // The engine's ASCII completion scanner subtracts one byte before a
    // name. Mask multibyte text with equal-length spaces so its offsets stay
    // valid, including ordinary translated text that should remain literal.
    let ascii;
    let completion_text = if shown.is_ascii() {
        shown
    } else {
        ascii = shown.bytes().map(|byte| if byte.is_ascii() { byte as char } else { ' ' }).collect::<String>();
        ascii.as_str()
    };
    let found = strings::completion_at(completion_text, cursor, syntax);
    if completion.cell == key {
        match (&found, completion.dismissed_at) {
            (Some(found), Some(at)) if found.replace.start == at => return None,
            (_, Some(_)) => completion.dismissed_at = None,
            _ => {}
        }
    }
    let mut found = found?;
    // Numeric glyph references are editor notation for a character, not a
    // glyph name. Keep name suggestions closed even with the caret inside it.
    if found.kind == strings::CompletionKind::Glyph && shown[found.replace.start..].starts_with("&U+") {
        return None;
    }
    let choices = strings::choices(syntax, found.kind);
    // A click inside an existing name gives the scanner only its prefix as
    // `typed`. Match the complete token under the caret when it is known,
    // including underscores, so its own entry is highlighted. Incomplete
    // names still use prefix matching while the user types.
    if cursor < found.replace.end && matches!(found.kind, strings::CompletionKind::Hud | strings::CompletionKind::Glyph | strings::CompletionKind::Keyword) {
        let name = &shown[found.replace.start + 1..found.replace.end];
        if choices.iter().any(|choice| choice.name.eq_ignore_ascii_case(name)) {
            name.clone_into(&mut found.typed);
            return Some(found);
        }
    }
    let finished = choices.iter().any(|choice| choice.name.eq_ignore_ascii_case(&found.typed));
    (!finished).then_some(found)
}

/// The game's choices whose labels contain `filter`, ignoring case.
pub(super) fn filtered_choices(syntax: &TextSyntax, kind: strings::CompletionKind, filter: &str) -> Vec<strings::Choice> {
    let filter = filter.trim().to_lowercase();
    strings::choices(syntax, kind)
        .into_iter()
        .filter(|choice| filter.is_empty() || choice.label.to_lowercase().contains(&filter))
        .collect()
}

/// Draw the list under `cell`: every choice the game has, the best match
/// highlighted, and a filter box over them when they don't all fit. Returns
/// what to insert for the choice clicked.
pub(super) fn draw_completion_list(
    ui: &Ui,
    id: egui::Id,
    filter_id: egui::Id,
    cell: egui::Rect,
    syntax: &TextSyntax,
    open: &strings::Completion,
    completion: &mut CompletionView,
) -> Option<String> {
    let mut picked = None;
    let total = strings::choices(syntax, open.kind).len();
    let area = egui::Area::new(id.with("completion list"))
        .order(egui::Order::Foreground)
        .fixed_pos(cell.left_bottom() + Vec2::new(0.0, 2.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(cell.width().clamp(260.0, 420.0));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                let mut filter_changed = false;
                if total > COMPLETION_ROWS {
                    let search = ui.push_id(filter_id, |ui| {
                        let edit = crate::app::ui_kit::singleline_text_edit(&mut completion.filter)
                            .id(filter_id)
                            .hint_text(placeholder_text("Filter…"))
                            .desired_width(ui.available_width());
                        ui.add(edit)
                    });
                    filter_changed = search.inner.changed();
                    ui.separator();
                }
                let choices = filtered_choices(syntax, open.kind, &completion.filter);
                if filter_changed {
                    completion.highlighted =
                        strings::best_match(choices.iter().map(|choice| choice.name.as_str()), &open.typed).unwrap_or(0);
                    completion.scroll = true;
                }
                let scroll = std::mem::take(&mut completion.scroll);
                picker_results(ui, ROW_HEIGHT * COMPLETION_ROWS as f32, filter_changed, |ui| {
                    for (row, choice) in choices.iter().enumerate() {
                        let highlighted = row == completion.highlighted;
                        let button = egui::Button::selectable(highlighted, RichText::new(&choice.label).monospace())
                            .right_text(RichText::new(&choice.detail).color(subtle_dark()).small())
                            .min_size(Vec2::new(ui.available_width(), 0.0));
                        let response = ui.add(button);
                        if highlighted && scroll {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                        if response.clicked() {
                            picked = Some(choice.insert.clone());
                        }
                    }
                    if choices.is_empty() {
                        ui.label(RichText::new("Nothing matches.").color(subtle_dark()));
                    }
                });
            });
        });
    completion.hovered = area.response.contains_pointer();
    picked
}

/// Replace what is being typed with the chosen name, and put the cursor
/// after it.
pub(super) fn insert_completion(ui: &Ui, id: egui::Id, text: &mut String, completion: &strings::Completion, inserted: &str) {
    text.replace_range(completion.replace.clone(), inserted);
    let cursor = text[..completion.replace.start].chars().count() + inserted.chars().count();
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
    egui::TextEdit::store_state(ui.ctx(), id, state);
}

/// The byte the box's cursor is at, as it was left last frame.
pub(super) fn cursor_byte(ui: &Ui, id: egui::Id, text: &str) -> usize {
    egui::TextEdit::load_state(ui.ctx(), id)
        .and_then(|state| state.cursor.char_range())
        .map_or(text.len(), |range| byte_of_char(text, range.primary.index.0))
}

pub(super) fn byte_of_char(text: &str, char_index: usize) -> usize {
    text.char_indices().nth(char_index).map_or(text.len(), |(at, _)| at)
}
