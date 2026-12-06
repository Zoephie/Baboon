//! The table's cells: the id and text cells, their boxes and fills, and colour swatches.

use super::*;

/// `syntax` is the one the table was drawn with: this runs for every visible
/// row on every frame, and looking it up again per row cost a global lock, a
/// hash and a clone each time.
pub(super) fn id_cell(ui: &mut Ui, target: IdTarget<'_>, edit: &mut FieldEditContext<'_>) -> egui::Response {
    let IdTarget { index, key, list, ids, syntax, editable, interactive } = target;
    let current = list.entries[index].id.clone().unwrap_or_default();
    let id = edit.widget_id(("string id", key));
    apply_text_menu_event(ui, id);
    let tag_key = edit.tag_key.to_owned();
    let game = edit.game;
    let scope = edit.view_scope.to_owned();
    let storage = list.storage;
    let wrap = edit.string_list_wrap_text;
    let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
        let mut job = egui::text::LayoutJob::default();
        let color = if id_has_problem(list, ids, index, buffer.as_str()) { invalid_value_text() } else { text_dark() };
        job.append(buffer.as_str(), 0.0, egui::TextFormat::simple(ui.style().text_styles[&TextStyle::Monospace].clone(), color));
        let mut job = string_find_job(ui, buffer.as_str(), job, &scope, &tag_key, FindTargetKind::StringId(index), syntax);
        if wrap { job.wrap.max_width = width; }
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let draft = edit.buffers.draft_mut_exact(key, &current);
    let StringCellBox { rect, background, output } =
        string_cell_editor(ui, &mut draft.text, id, editable, interactive, &mut layouter, StringCellKind::Id);
    let response = output.response.response;
    let problem = id_problem(list, ids, index, &draft.text);
    paint_cell_fill(ui, background, rect, problem.is_some().then(invalid_value_fill), !editable || !interactive);
    let response = match &problem {
        Some(problem) => response.on_hover_text(problem.as_str()),
        None => response,
    };
    draft.note_response(&response);
    let mut status = None;
    if !valid_id(&draft.text) || (storage == Storage::HudMessages && strings::validate_hud_name(&draft.text).is_err()) {
        status = keep_refused_draft(ui, &response, draft, &current);
    } else if editable && draft.should_commit(ui, &response) {
        edit.ops.string_list_ops.push(StringListOp { game: edit.game, edit: StringListEdit::SetId { index, id: draft.text.clone() } });
    }
    draft.keep_commit(|| {
        DraftCommit::new(&tag_key, vec![key.to_owned()], move |texts| {
            let id = texts[0];
            if storage == Storage::HudMessages { strings::validate_hud_name(id)?; }
            if !valid_id(id) {
                return Err(format!("string {index}: an id can't be empty or start or end with a space"));
            }
            Ok(DeferredOps {
                string_list_ops: vec![StringListOp { game, edit: StringListEdit::SetId { index, id: id.to_owned() } }],
                ..DeferredOps::default()
            })
        })
    });
    if let Some(status) = status {
        set_status(edit, Status::warning(status));
    }
    response
}

/// Which of the two cells [`string_cell_editor`] draws: the id cell's box is
/// set in monospace, the text cell's shows a hint while empty.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StringCellKind {
    Id,
    Text,
}

/// What [`string_cell_editor`] drew: the cell's rect, the shape reserved
/// under its box for [`paint_cell_fill`], and the text box's output.
pub(super) struct StringCellBox {
    pub(super) rect: egui::Rect,
    pub(super) background: egui::layers::ShapeIdx,
    pub(super) output: egui::text_edit::TextEditOutput,
}

/// A string cell's text box in its cell box, over the rest of the row's
/// space, editing `text` when `editable` and showing it read-only otherwise,
/// laid out by `layouter`. The id and text cells share it.
pub(super) fn string_cell_editor(
    ui: &mut Ui,
    text: &mut String,
    id: egui::Id,
    editable: bool,
    interactive: bool,
    layouter: &mut dyn FnMut(&Ui, &dyn egui::TextBuffer, f32) -> Arc<egui::Galley>,
    kind: StringCellKind,
) -> StringCellBox {
    let rect = ui.available_rect_before_wrap();
    remember_text_menu_selection(ui, id, rect);
    let background = ui.painter().add(egui::Shape::Noop);
    let output = cell_box(ui, rect, !editable || !interactive, |ui| {
        let mut read_only;
        let buffer: &mut dyn egui::TextBuffer = if editable {
            text
        } else {
            read_only = text.as_str();
            &mut read_only
        };
        let field = crate::app::ui_kit::singleline_text_edit(buffer)
            .id(id)
            .interactive(interactive)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
            .layouter(layouter)
            .vertical_align(egui::Align::Center)
            .desired_width(f32::INFINITY);
        match kind {
            StringCellKind::Id => field.font(egui::TextStyle::Monospace),
            StringCellKind::Text => field.hint_text(RichText::new("no text").italics().color(subtle_dark())),
        }
        .show(ui)
    });
    StringCellBox { rect, background, output }
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id
}

/// How many strings of a list carry each id, counted once per decoded list
/// (its [`ListCache`]) so an id cell's duplicate check is a lookup rather than
/// a scan of every string, twice per visible cell per frame.
#[derive(Default)]
pub(super) struct IdCounts(std::collections::HashMap<String, usize>);

impl IdCounts {
    pub(super) fn of(list: &StringList) -> Self {
        let mut counts = std::collections::HashMap::new();
        for id in list.entries.iter().filter_map(|entry| entry.id.as_deref()) {
            *counts.entry(id.to_owned()).or_insert(0) += 1;
        }
        Self(counts)
    }

    /// How many strings other than string `index` carry `id`.
    pub(super) fn others(&self, list: &StringList, index: usize, id: &str) -> usize {
        let all = self.0.get(id).copied().unwrap_or(0);
        let own = list.entries.get(index).is_some_and(|entry| entry.id.as_deref() == Some(id));
        all - usize::from(own)
    }
}

/// Whether [`id_problem`] has something to say, without building the
/// message: the layouter asks it for each visible id cell every frame, only
/// to pick the text's colour.
pub(super) fn id_has_problem(list: &StringList, ids: &IdCounts, index: usize, id: &str) -> bool {
    (list.storage == Storage::HudMessages && strings::validate_hud_name(id).is_err())
        || !valid_id(id)
        || ids.others(list, index, id) > 0
}

/// What is wrong with `id` as string `index`'s id, if anything.
pub(super) fn id_problem(list: &StringList, ids: &IdCounts, index: usize, id: &str) -> Option<String> {
    if list.storage == Storage::HudMessages && let Err(error) = strings::validate_hud_name(id) { return Some(error); }
    if !valid_id(id) {
        return Some("An id can't be empty, or start or end with a space.".to_owned());
    }
    let others = ids.others(list, index, id);
    (others > 0).then(|| {
        format!(
            "{} other string{} this id. Importing text into the tag sets one string per id.",
            others,
            if others == 1 { " has" } else { "s have" }
        )
    })
}

/// Which id a cell edits: its string, the cell's draft key (built once by the
/// row), the list it is in with its id counts, the syntax the table was drawn
/// with, and whether the cell can be edited and interacted with.
#[derive(Clone, Copy)]
pub(super) struct IdTarget<'a> {
    pub(super) index: usize,
    pub(super) key: &'a str,
    pub(super) list: &'a StringList,
    pub(super) ids: &'a IdCounts,
    pub(super) syntax: &'a TextSyntax,
    pub(super) editable: bool,
    pub(super) interactive: bool,
}

/// Which text a cell edits, its draft key (built once by the row), the list
/// it is in, the syntax its text is written in, and whether the cell can be
/// edited and interacted with.
#[derive(Clone, Copy)]
pub(super) struct TextTarget<'a> {
    pub(super) index: usize,
    pub(super) language: usize,
    pub(super) key: &'a str,
    pub(super) max_units: usize,
    pub(super) list: &'a StringList,
    pub(super) syntax: &'a TextSyntax,
    pub(super) editable: bool,
    pub(super) interactive: bool,
}

pub(super) fn text_cell(
    ui: &mut Ui,
    shown: &str,
    target: TextTarget<'_>,
    edit: &mut FieldEditContext<'_>,
    completion: &mut CompletionView,
) -> egui::Response {
    let TextTarget { index, language, key, max_units, list, syntax, editable, interactive } = target;
    let id = edit.widget_id(("string text", key));
    apply_text_menu_event(ui, id);
    let filter_id = id.with("completion filter");
    let tag_key = edit.tag_key.to_owned();
    let scope = edit.view_scope.to_owned();
    let game = edit.game;
    let draft = edit.buffers.draft_mut_exact(key, shown);
    let ours = completion.cell == key;
    let focused = ui.memory(|memory| memory.has_focus(id));
    let filter_focused = ours && ui.memory(|memory| memory.has_focus(filter_id));
    let allow_completion = interactive && !egui::Popup::is_any_open(ui.ctx())
        && !ui.input(|input| input.pointer.button_down(egui::PointerButton::Secondary)
            || input.pointer.button_released(egui::PointerButton::Secondary));
    if !allow_completion && ours { completion.close(); }

    if editable && focused {
        ui.input_mut(|input| {
            for event in &mut input.events {
                if let egui::Event::Paste(text) | egui::Event::Text(text) = event {
                    *text = shown_input(text, syntax);
                }
            }
        });
    }

    // Escape in the list's filter box: egui has already taken focus from
    // it, so put it back in the cell, with the list closed.
    if ours && completion.filter_focused && !filter_focused && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        if let Some(open) = &completion.open {
            completion.dismissed_at = Some(open.replace.start);
        }
        completion.close();
        ui.memory_mut(|memory| memory.request_focus(id));
    }

    // The list takes the arrow keys, Enter, Tab and Escape before the cell or
    // its filter box sees them.
    if editable && allow_completion && (focused || filter_focused) {
        let open = if focused {
            let cursor = cursor_byte(ui, id, &draft.text);
            open_completion(syntax, &draft.text, cursor, completion, key)
        } else {
            completion.open.clone()
        };
        if let Some(open) = open {
            let choices = filtered_choices(syntax, open.kind, &completion.filter);
            let count = choices.len();
            let mut accepted = None;
            let mut dismissed = false;
            ui.input_mut(|input| {
                if count > 0 && input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    completion.highlighted = (completion.highlighted + 1) % count;
                    completion.scroll = true;
                }
                if count > 0 && input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    completion.highlighted = (completion.highlighted + count - 1) % count;
                    completion.scroll = true;
                }
                if count > 0
                    && (input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                        || input.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                {
                    accepted = Some(choices[completion.highlighted.min(count - 1)].insert.clone());
                }
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    dismissed = true;
                }
            });
            if let Some(insert) = accepted {
                insert_completion(ui, id, &mut draft.text, &open, &insert);
                draft.changed = true;
                completion.close();
                ui.memory_mut(|memory| memory.request_focus(id));
            } else if dismissed {
                completion.dismissed_at = Some(open.replace.start);
                completion.close();
                ui.memory_mut(|memory| memory.request_focus(id));
            }
        }
    }

    let font_id = ui.style().text_styles[&TextStyle::Monospace].clone();
    let colors = TokenColors::new();
    let wrap = edit.string_list_wrap_text;
    // The layouter's last analysis and the text it read, reused below when
    // the text is still that: analysing it twice a frame per cell was waste.
    let mut laid_out = None;
    let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let analysis = strings::analyze(buffer.as_str(), syntax);
        let mut job = highlighted_job(buffer.as_str(), &analysis, syntax, &font_id, &colors);
        if analysis.has_errors() || analysis.text.encode_utf16().count() > max_units {
            for section in &mut job.sections { section.format.color = invalid_value_text(); }
        }
        let mut job = string_find_job(ui, buffer.as_str(), job, &scope, &tag_key, FindTargetKind::StringText { index, language }, syntax);
        if wrap { job.wrap.max_width = wrap_width; }
        laid_out = Some((buffer.as_str().to_owned(), analysis));
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    };
    let StringCellBox { rect, background, output } =
        string_cell_editor(ui, &mut draft.text, id, editable, interactive, &mut layouter, StringCellKind::Text);
    // Judged on the text as this frame's typing left it.
    let mut analysis = match laid_out {
        Some((text, analysis)) if text == draft.text => analysis,
        _ => strings::analyze(&draft.text, syntax),
    };
    let errors = analysis.has_errors();
    // Taken, not copied: nothing below reads the analysis's own text.
    let text = std::mem::take(&mut analysis.text);
    let units = text.encode_utf16().count();
    let too_long = units > max_units;
    paint_cell_fill(ui, background, rect, (errors || too_long).then(invalid_value_fill), !editable || !interactive);
    let response = output.response.response.clone();
    let response = if errors {
        response.on_hover_text(if list.storage == Storage::HudMessages {
            "Unknown HUD token or invalid escape. Use % followed by a button, action or custom substitution; \
             %% represents a literal percent."
        } else {
            "The tool would refuse this text: a literal & is &&, and a glyph is &name or &U+XXXX."
        })
    } else if too_long {
        response.on_hover_text(format!("{units} characters: the tool keeps only the first {max_units}."))
    } else {
        match markup_hover(&draft.text, &analysis) {
            Some(hover) => response.on_hover_text(hover),
            None => response,
        }
    };
    draft.note_response(&response);

    // Focus that goes to the list, by a click on a choice or into its filter
    // box, must not commit what the cell holds.
    let filter_has_focus = ui.memory(|memory| memory.has_focus(filter_id));
    let to_list = ours && response.lost_focus() && (completion.hovered || filter_has_focus);
    let mut status = None;
    if to_list {
        if !filter_has_focus {
            response.request_focus();
        }
    } else if errors {
        status = keep_refused_draft(ui, &response, draft, shown);
    } else if editable && draft.should_commit(ui, &response) {
        edit.ops.string_list_ops.push(StringListOp { game, edit: StringListEdit::SetText { index, language, text: text.clone() } });
    }
    draft.keep_commit(|| {
        let syntax = syntax.clone();
        DraftCommit::new(&tag_key, vec![key.to_owned()], move |texts| {
            let text = strings::parse_shown(texts[0], &syntax)
                .map_err(|_| format!("string {index}: the tool would refuse its text"))?;
            Ok(DeferredOps {
                string_list_ops: vec![StringListOp { game, edit: StringListEdit::SetText { index, language, text } }],
                ..DeferredOps::default()
            })
        })
    });

    // A swatch in the gap the layout left before each colour; a click opens
    // the colour picker on it.
    let mut colour_request = None;
    // The colours' digits in the stored text, which the picker writes to;
    // scanned only when the cell has a colour to show.
    let mut colours_in_text = if analysis.markup.iter().any(|span| span.color.is_some()) {
        strings::scan_markup(&text, syntax.markup())
    } else {
        Vec::new()
    }
    .into_iter()
    .filter_map(|span| span.color);
    for (n, span) in analysis.markup.iter().filter(|span| span.color.is_some()).enumerate() {
        let colour = span.color.as_ref().expect("filtered");
        let at = draft.text[..span.range.start].chars().count();
        let glyph = output.galley.pos_from_cursor(egui::text::CCursor::new(at)).translate(output.galley_pos.to_vec2());
        let swatch = egui::Rect::from_center_size(
            egui::pos2(glyph.left() - SWATCH_SPACE / 2.0, glyph.center().y),
            Vec2::splat(SWATCH_SIZE),
        );
        paint_swatch(&ui.painter().with_clip_rect(output.text_clip_rect), swatch, colour.argb);
        let in_text = colours_in_text.next();
        if !editable || !output.text_clip_rect.intersects(swatch) {
            continue;
        }
        // While the draft has errors its text, which the picker would write
        // back, has the bad parts dropped; the cell refuses to commit it, so
        // the swatch does too until the red part is fixed.
        let clicked = ui
            .interact(swatch, id.with(("colour", n)), Sense::click())
            .on_hover_text(if errors { "Fix the part marked in red to pick this colour" } else { "Pick this colour" })
            .clicked();
        if clicked && !errors && let Some(in_text) = in_text {
            // What is typed goes to the tag first, so the picked colour lands
            // on it.
            if draft.changed && !errors {
                edit.ops.string_list_ops.push(StringListOp { game, edit: StringListEdit::SetText { index, language, text: text.clone() } });
                draft.mark_committed();
            }
            colour_request = Some(crate::app::editor::StringListColourWrite { game, index, language, text: text.clone(), colour: in_text });
        }
    }

    // The list itself, under the cell, while the cursor follows an `&` or a
    // `#`, or its filter box is being typed in.
    let mut list_open = false;
    let cell_focused = response.has_focus();
    if editable && allow_completion && (cell_focused || filter_has_focus) {
        let open = if cell_focused {
            let cursor = output
                .cursor_range
                .map(|range| byte_of_char(&draft.text, range.primary.index.0))
                .unwrap_or(draft.text.len());
            open_completion(syntax, &draft.text, cursor, completion, key)
        } else {
            completion.open.clone()
        };
        match open {
            Some(open) => {
                if completion.cell != key || completion.open.as_ref() != Some(&open) {
                    let reopened = completion.cell != key
                        || completion.open.as_ref().is_none_or(|last| last.replace.start != open.replace.start);
                    if reopened {
                        completion.filter.clear();
                    }
                    key.clone_into(&mut completion.cell);
                    let choices = filtered_choices(syntax, open.kind, &completion.filter);
                    completion.highlighted =
                        strings::best_match(choices.iter().map(|choice| choice.name.as_str()), &open.typed).unwrap_or(0);
                    completion.scroll = true;
                    completion.open = Some(open.clone());
                }
                list_open = true;
                if let Some(insert) = draw_completion_list(ui, id, filter_id, response.rect, syntax, &open, completion) {
                    insert_completion(ui, id, &mut draft.text, &open, &insert);
                    draft.changed = true;
                    completion.close();
                    ui.memory_mut(|memory| memory.request_focus(id));
                }
            }
            None => {
                if completion.cell == key {
                    completion.close();
                }
            }
        }
    } else if ours && !to_list {
        completion.close();
    }
    if completion.cell == key {
        completion.filter_focused = ui.memory(|memory| memory.has_focus(filter_id));
    }
    // egui takes focus away on Escape, and moves it on Tab, before any widget
    // sees the key, unless the focused widget claims it. The cell claims both
    // while its list is open.
    if response.has_focus() {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            tab: list_open,
            escape: list_open,
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
    }
    if let Some(status) = status {
        set_status(edit, Status::warning(status));
    }
    if let Some(write) = colour_request {
        edit.out.color_request = Some(MaterialColorPopup::for_string_list_colour(tag_key, write));
    }
    response
}

/// A colour's swatch: the colour over a checkerboard, so a translucent one
/// shows as such, with an edge.
pub(super) fn paint_swatch(painter: &egui::Painter, rect: egui::Rect, argb: u32) {
    let [a, r, g, b] = argb.to_be_bytes();
    let half = rect.width() / 2.0;
    for (x, y) in [(0.0, 0.0), (half, 0.0), (0.0, half), (half, half)] {
        let light = (x == 0.0) == (y == 0.0);
        let cell = egui::Rect::from_min_size(rect.min + Vec2::new(x, y), Vec2::splat(half));
        // fixed: a checker under a colour swatch, toned to the swatch
        painter.rect_filled(cell, 0.0, if light { Color32::from_gray(230) } else { Color32::from_gray(160) });
    }
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, text_dark()), egui::StrokeKind::Inside);
}

/// What to do with a box whose text can't be committed as it loses focus:
/// Escape puts back the tag's value, Enter keeps the box focused so the text
/// can be fixed. Returns a status line for Enter.
pub(super) fn keep_refused_draft(ui: &Ui, response: &egui::Response, draft: &mut EditDraft, value: &str) -> Option<String> {
    if !response.lost_focus() {
        return None;
    }
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        draft.set_clean(value);
        return None;
    }
    if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        response.request_focus();
        return Some("The tool would refuse this text, so it isn't saved: fix the part marked in red.".to_owned());
    }
    None
}

/// Convert literal game glyphs on input while leaving markup and ordinary
/// translated text intact. Numeric notation avoids ambiguous glyph names.
pub(in crate::app::editor) fn shown_input(text: &str, syntax: &TextSyntax) -> String {
    text.chars().map(|c| {
        let raw = c.to_string();
        if !c.is_ascii() && strings::format_shown(&raw, syntax).starts_with('&') {
            format!("&U+{:04X}", u32::from(c))
        } else {
            raw
        }
    }).collect()
}

/// A cell's box: its edge, and what `contents` draws in it. Its fill is
/// painted after, by [`paint_cell_fill`], once the cell knows whether what
/// was typed this frame is valid.
pub(super) fn cell_box(
    ui: &mut Ui, rect: egui::Rect, read_only: bool,
    contents: impl FnOnce(&mut Ui) -> egui::text_edit::TextEditOutput,
) -> egui::text_edit::TextEditOutput {
    crate::app::ui_kit::read_only_input_scope(ui, read_only, |ui| {
        let rect = cell_rect(rect);
        let output = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), contents).inner;
        let stroke = if output.response.response.has_focus() {
            ui.visuals().selection.stroke
        } else {
            Stroke::new(1.0, foundation_input_edge())
        };
        ui.painter().rect_stroke(rect, ui.visuals().widgets.inactive.corner_radius, stroke, egui::StrokeKind::Inside);
        output
    })
}

pub(super) fn cell_rect(rect: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(rect.center(), Vec2::new(rect.width(), (rect.height() - 12.0).max(24.0).min(rect.height())))
}

/// Fill the shape reserved under a cell's box.
pub(super) fn paint_cell_fill(ui: &mut Ui, background: egui::layers::ShapeIdx, rect: egui::Rect, fill: Option<Color32>, read_only: bool) {
    crate::app::ui_kit::read_only_input_scope(ui, read_only, |ui| {
        let shape = egui::Shape::rect_filled(cell_rect(rect), ui.visuals().widgets.inactive.corner_radius, fill.unwrap_or(ui.visuals().text_edit_bg_color()));
        ui.painter().set(background, shape);
        if fill == Some(invalid_value_fill()) {
            ui.painter().rect_stroke(cell_rect(rect), ui.visuals().widgets.inactive.corner_radius, invalid_value_stroke(), egui::StrokeKind::Inside);
        }
    });
}
