//! The block table window: a block's entries as rows to reorder, rename, add,
//! duplicate and delete. Changes stay staged until Confirm Changes succeeds.

use super::*;
use crate::app::ui_kit::autoscroll::AutoscrollTable;

#[derive(Clone)]
struct BlockTableDrag(u64);

pub(super) fn block_table_move_order(len: usize, from: usize, before: usize) -> Vec<usize> {
    let mut order: Vec<_> = (0..len).collect();
    let moved = order.remove(from);
    let destination = if before > from { before - 1 } else { before };
    order.insert(destination.min(order.len()), moved);
    order
}

enum BlockTableAction {
    None,
    Cancel,
    Save,
    /// The About button: open the help on blocks and this table.
    Help,
    Change(BlockEdit),
    /// From the selection's right-click menu.
    Selection(SelectionAction),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SelectionAction {
    InsertAbove,
    InsertBelow,
    Paste,
    Cut,
    Copy,
    Duplicate,
    Delete,
}

/// "Entry" or "N Entries", for the selection's menu.
fn entries_label(count: usize) -> String {
    if count == 1 { "Entry".to_owned() } else { format!("{count} Entries") }
}

/// The row shortcuts, as in the Strings editor: Ctrl+X, C, V and D, and
/// Delete. Only while the table was the last thing clicked and no name is
/// being edited, so a focused name keeps its own text shortcuts.
/// The selection shortcut pressed this frame. With nothing selected only
/// Paste applies, and pastes at the end of the block.
fn selection_shortcut(ctx: &egui::Context, nothing_selected: bool) -> Option<SelectionAction> {
    if ctx.memory(|memory| memory.focused().is_some()) {
        return None;
    }
    ctx.input_mut(|input| {
        if !nothing_selected && input.consume_key(egui::Modifiers::COMMAND, egui::Key::D) {
            return Some(SelectionAction::Duplicate);
        }
        let mut picked = None;
        input.events.retain(|event| {
            let action = match event {
                egui::Event::Paste(_) => Some(SelectionAction::Paste),
                _ if nothing_selected => None,
                egui::Event::Cut => Some(SelectionAction::Cut),
                egui::Event::Copy => Some(SelectionAction::Copy),
                egui::Event::Key { key: egui::Key::Delete, pressed: true, modifiers, .. }
                    if modifiers.is_none() => Some(SelectionAction::Delete),
                _ => None,
            };
            picked = picked.or(action);
            action.is_none()
        });
        picked
    })
}

/// The selection's right-click menu, laid out like the Strings editor's:
/// Insert above and below and Paste, then Cut, Copy, Duplicate and Delete
/// with their shortcuts. `paste` is how many entries the block clipboard
/// would paste.
fn draw_selection_menu(
    ui: &mut Ui,
    selected: usize,
    paste: &Result<usize, &'static str>,
    can_grow_by: &dyn Fn(usize) -> bool,
    picked: &mut Option<SelectionAction>,
) {
    let mut pick = |ui: &mut Ui, response: egui::Response, hint: Option<&str>, action| {
        let response = match hint {
            Some(hint) => response.on_hover_text(hint).on_disabled_hover_text(hint),
            None => response,
        };
        if response.clicked() {
            *picked = Some(action);
            ui.close();
        }
    };
    let any = selected > 0;
    let room = can_grow_by(selected);
    let full = (!room).then_some("The block would pass its maximum entry count");
    let above = icon_text_button(ui, ButtonIcon::InsertRow, format!("Insert {} Above", entries_label(selected)), any && room);
    pick(ui, above, full, SelectionAction::InsertAbove);
    let below = icon_text_button(ui, ButtonIcon::InsertRowBelow, format!("Insert {} Below", entries_label(selected)), any && room);
    pick(ui, below, full, SelectionAction::InsertBelow);
    let (paste_hint, paste_ok) = match paste {
        Ok(count) if !can_grow_by(*count) => ("Pasting these would pass the block's maximum entry count", false),
        Ok(_) => ("Insert the copied entries after the selection", true),
        Err(reason) => (*reason, false),
    };
    let response = shortcut_menu_button(ui, "Paste", Some(ButtonIcon::Paste), egui::Modifiers::COMMAND, egui::Key::V, paste_ok);
    pick(ui, response, Some(paste_hint), SelectionAction::Paste);
    ui.separator();
    let cut = shortcut_menu_button(ui, "Cut", Some(ButtonIcon::Cut), egui::Modifiers::COMMAND, egui::Key::X, any);
    pick(ui, cut, None, SelectionAction::Cut);
    let copy = shortcut_menu_button(ui, "Copy", Some(ButtonIcon::Copy), egui::Modifiers::COMMAND, egui::Key::C, any);
    pick(ui, copy, Some("Paste inserts the copied entries here, or in another tag with this block"), SelectionAction::Copy);
    let duplicate = shortcut_menu_button(ui, "Duplicate", Some(ButtonIcon::Duplicate), egui::Modifiers::COMMAND, egui::Key::D, any && room);
    pick(ui, duplicate, full, SelectionAction::Duplicate);
    let delete = shortcut_menu_button(ui, "Delete", Some(ButtonIcon::Garbage), egui::Modifiers::NONE, egui::Key::Delete, any);
    pick(ui, delete, None, SelectionAction::Delete);
}

/// Where the table paints the line a dragged entry would drop at: its
/// painter, the band across the table, and the line's stroke.
struct DropLine<'a> {
    painter: &'a egui::Painter,
    band: std::ops::RangeInclusive<f32>,
    stroke: Stroke,
}

/// Add Entry gets its own row under the last entry, as Add String does in
/// the Strings table. Dropping an entry on it moves the entry to the end.
fn draw_add_entry_row(
    cells: &mut egui_extras::TableRow<'_, '_>,
    inset: f32,
    can_grow: bool,
    drop_line: DropLine<'_>,
    operation: &mut Option<BlockEdit>,
    drop_move: &mut Option<(u64, usize)>,
    count: usize,
) {
    let DropLine { painter, band, stroke: drop_stroke } = drop_line;
    cells.set_hovered(false);
    cells.col(|_| {});
    cells.col(|_| {});
    cells.col(|_| {});
    cells.col(|ui| {
        let width = (ui.available_width() - inset).min(244.0);
        let image = button_icon_image(ui, ButtonIcon::Add, text_dark(), BUTTON_ICON_SIZE);
        let add = ui.add_enabled(can_grow, egui::Button::image_and_text(image, "Add Entry")
            .right_text("").min_size(Vec2::new(width, 24.0)))
            .on_disabled_hover_text("The block is at its maximum entry count");
        if add.clicked() {
            *operation = Some(BlockEdit::Add);
        }
    });
    let response = cells.response();
    if response.dnd_hover_payload::<BlockTableDrag>().is_some() {
        painter.hline(band, response.rect.top(), drop_stroke);
    }
    if let Some(source) = response.dnd_release_payload::<BlockTableDrag>() {
        *drop_move = Some((source.0, count));
    }
}

fn draw_block_table(
    ctx: &egui::Context,
    table: &mut BlockTableState,
    clip: Option<&BlockClipboard>,
    display_path: &str,
) -> BlockTableAction {
    let mut save = false;
    let mut cancel = false;
    let mut operation = None;
    let mut drop_move = None;
    let mut clicked_row: Option<(usize, egui::Modifiers)> = None;
    let mut picked: Option<SelectionAction> = None;
    let paste = table.paste_count(clip);
    let selected_count = table.selected.len();
    let cap = table
        .tag
        .root()
        .field_path(&table.request.path)
        .and_then(|field| field.as_block())
        .map(|block| block.definition().max_count() as usize)
        .unwrap_or(0);
    let can_grow = cap == 0 || table.rows.len() < cap;
    let row_count = table.rows.len();
    let can_grow_by = move |adds: usize| cap == 0 || row_count + adds <= cap;
    // egui draws a corner grip even for horizontal-only resizing. Hide its
    // paint locally while keeping the side resize interactions available.
    let original_style = ctx.global_style();
    let mut window_style = (*original_style).clone();
    window_style.visuals.resize_corner_size = 0.0;
    ctx.set_global_style(window_style);
    let title = format!("Block Entry Table - {}", table.request.label);
    let mut menu_rect = None;
    // The rows, the tag line and the footer reach the window's sides, as the
    // Strings table fills its pane; each pads its own contents instead.
    let window_frame = egui::Frame::window(&original_style);
    let side_margin = window_frame.inner_margin;
    let inset = 2.0 * window_frame.total_margin().left;
    let frame_margin = egui::Margin { left: 0, right: 0, top: side_margin.top, bottom: 0 };
    let shown = WindowHeader::new(&title).icon(ButtonIcon::TableView)
        .help("About Block Entries", egui::Id::unique("block_table_help"))
        .margin(frame_margin).no_gap().show(ctx, |window| window
        .id(egui::Id::unique("block_table"))
        .collapsible(false)
        .resizable([true, false])
        .frame(window_frame.inner_margin(frame_margin))
        .default_width(480.0)
        .min_width(420.0),
        |ui| {
            let count = table.rows.len();
            let painter = ui.painter().clone();
            let band_left = ui.max_rect().left();
            let band_right = ui.max_rect().right();
            let pad = inset.round() as i8;
            // The tag, on the band the Content Explorer and Compare Tags show
            // theirs on. The window has no side margin, so the band's text is
            // inset as the rows are, and its fill still reaches the sides.
            Frame::NONE.inner_margin(egui::Margin { left: pad, right: pad, top: 0, bottom: 0 }).show(ui, |ui| {
                ui.spacing_mut().window_margin = egui::Margin { left: pad, right: pad, top: 0, bottom: 0 };
                let path = crate::app::browser::native_display_path(display_path);
                crate::app::ui_kit::review_rows::draw_tag_band(ui, table.tag.group().tag, table.game, &path);
            });
            // A rule between the tag and the table's own header.
            painter.hline(band_left..=band_right, ui.cursor().top(), Stroke::new(1.0_f32, grid_line()));
            let full_selection = ui.visuals().selection.bg_fill;
            let modifiers = ctx.input(|input| input.modifiers);
            let selecting = modifiers.ctrl || modifiers.command || modifiers.shift;
            let drop_stroke = Stroke::new(2.0_f32, ui.visuals().selection.stroke.color);
            // Keep the list budget independent of the previous window height.
            // Short blocks hug their rows; long blocks scroll within this cap.
            let list_height = (ctx.content_rect().height() - 250.0).clamp(100.0, 560.0);
            let list_rect = egui::Rect::from_min_size(ui.cursor().min,
                Vec2::new(ui.available_width(), list_height + 26.0 + ui.spacing().item_spacing.y));
            ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
                let site = ui.make_persistent_id("block_entry_table");
                let offset = crate::app::ui_kit::autoscroll::offset(ui, site);
                let index_width = ui.painter().layout_no_wrap("Index".to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()), text_dark()).size().x.ceil() + 16.0;
                let cell_margin = crate::app::ui_kit::table_cell_margin(ui);
                let scroll = egui_extras::TableBuilder::new(ui)
                    .id_salt("block_entry_table")
                    .cell_margin(cell_margin)
                    .edge_margin(false)
                    .autoscroll(offset)
                    .striped(true)
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(egui_extras::Column::exact(inset + 18.0))
                    .column(egui_extras::Column::exact(index_width))
                    .column(egui_extras::Column::exact(4.0))
                    .column(egui_extras::Column::remainder().at_least(160.0).clip(true))
                    .sense(Sense::click())
                    .min_scrolled_height(32.0)
                    .max_scroll_height(list_height)
                    .auto_shrink([false, true])
                    .header(26.0, |mut header| {
                        header.col(|_| {});
                        header.col(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.strong("Index");
                            });
                        });
                        header.col(|_| {});
                        header.col(|ui| { ui.strong("Name"); });
                        painter.hline(band_left..=band_right,
                            header.response().rect.bottom(), Stroke::new(1.0_f32, grid_line()));
                    })
                    .body(|mut body| {
                        // As in the Strings table: egui paints the stripes, hover and
                        // selection edge to edge; the selection at half strength so
                        // stripes still show, and full strength again in the names.
                        body.ui_mut().visuals_mut().selection.bg_fill = full_selection.gamma_multiply(0.5);
                        let mark_painter = painter.with_clip_rect(body.ui_mut().clip_rect());
                        let mark_color = table.marked.as_ref().map(|mark| {
                            if mark.cut { crate::app::ui_kit::clipboard_cut_mark() } else { crate::app::ui_kit::clipboard_copy_mark() }
                        });
                        // Only the rows in view are laid out: a block can hold
                        // thousands of entries, and each row is a text box, a drag
                        // handle and a menu. The last row is Add Entry.
                        body.rows(36.0, count + 1, |mut cells| {
                            let index = cells.index();
                            if index == count {
                                draw_add_entry_row(&mut cells, inset, can_grow,
                                    DropLine { painter: &painter, band: band_left..=band_right, stroke: drop_stroke },
                                    &mut operation, &mut drop_move, count);
                                return;
                            }
                            let row = &mut table.rows[index];
                            let selected = table.selected.contains(&row.id);
                            {
                                cells.set_selected(selected);
                                cells.col(|ui| {
                                    ui.add_space(inset - ui.spacing().item_spacing.x);
                                    let (rect, handle) = ui.allocate_exact_size(Vec2::new(18.0, 30.0), Sense::drag());
                                    let handle = handle.on_hover_text("Drag to reorder entry").on_hover_cursor(egui::CursorIcon::Grab);
                                    handle.dnd_set_drag_payload(BlockTableDrag(row.id));
                                    if handle.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing); }
                                    for x in [-2.5, 2.5] {
                                        for y in [-6.0, 0.0, 6.0] {
                                            ui.painter().circle_filled(rect.center() + Vec2::new(x, y), 1.2, subtle_dark());
                                        }
                                    }
                                });
                                cells.col(|ui| {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        // Not selectable text: a click selects the row.
                                        ui.add(egui::Label::new(RichText::new(index.to_string()).monospace()).selectable(false));
                                    });
                                });
                                cells.col(|_| {});
                                cells.col(|ui| {
                                    ui.visuals_mut().selection.bg_fill = full_selection;
                                    // Draw at the current column width, but report
                                    // only the minimum width to the table. Otherwise
                                    // the filled width becomes next frame's minimum.
                                    let mut area = ui.available_rect_before_wrap();
                                    area.max.x -= inset;
                                    let mut editor = ui.new_child(egui::UiBuilder::new()
                                        .max_rect(area)
                                        .layout(*ui.layout()));
                                    if row.name_field.is_some() {
                                        let font = egui::TextStyle::Monospace.resolve(editor.style());
                                        let row_height = editor.fonts_mut(|fonts| fonts.row_height(&font));
                                        // A Ctrl- or Shift-click on the name selects
                                        // the row rather than placing the caret.
                                        // While the pointer is over an unfocused name,
                                        // so Shift still types capitals. egui picks a
                                        // click's widget from the last frame, so the
                                        // name steps aside on hover, before the press.
                                        let name_id = egui::Id::unique(("block_table_name", row.id));
                                        let select_click = selecting
                                            && !ctx.memory(|memory| memory.has_focus(name_id))
                                            && ctx.input(|input| {
                                                input.pointer.interact_pos().is_some_and(|pos| area.contains(pos))
                                            });
                                        let response = editor.add_sized(Vec2::new(editor.available_width(), 24.0),
                                            crate::app::ui_kit::singleline_text_edit(&mut row.name)
                                            .id(name_id)
                                            .interactive(!select_click)
                                            .margin(egui::Margin::symmetric(4, ((24.0 - row_height) * 0.5).max(0.0) as i8))
                                            .desired_width(editor.available_width()).font(egui::TextStyle::Monospace));
                                        if response.secondary_clicked() && !selected {
                                            clicked_row = Some((index, egui::Modifiers::NONE));
                                        }
                                        if let Some(menu) = response.context_menu(|ui| draw_selection_menu(
                                            ui, if selected { selected_count } else { 1 }, &paste, &can_grow_by, &mut picked))
                                        {
                                            menu_rect = Some(menu.response.rect);
                                        }
                                    } else {
                                        editor.add(egui::Label::new(&row.name).truncate().selectable(false))
                                            .on_hover_text("This entry has no editable name field");
                                    }
                                    ui.allocate_space(Vec2::new(160.0, editor.min_size().y));
                                });
                                let response = cells.response();
                                if response.clicked() {
                                    clicked_row = Some((index, modifiers));
                                }
                                if response.secondary_clicked() && !selected {
                                    clicked_row = Some((index, egui::Modifiers::NONE));
                                }
                                if let Some(menu) = response.context_menu(|ui| draw_selection_menu(
                                    ui, if selected { selected_count } else { 1 }, &paste, &can_grow_by, &mut picked))
                                {
                                    menu_rect = Some(menu.response.rect);
                                }
                                // Copied or cut rows: marching ants, as in the Strings table.
                                if let Some(color) = mark_color
                                    && table.marked.as_ref().is_some_and(|mark| mark.ids.contains(&row.id))
                                {
                                    let mut rect = response.rect;
                                    rect.min.x = band_left;
                                    rect.max.x = band_right;
                                    // Clear of the window's border at the sides.
                                    let rect = rect.intersect(mark_painter.clip_rect()).shrink2(Vec2::new(3.0, 1.0));
                                    if rect.is_positive() && rect.is_finite() {
                                        // Marching only while the app has focus, as the
                                        // Strings table's does: a copy mark can stay up
                                        // indefinitely, and 30 repaints a second behind
                                        // another window kept the app from idling.
                                        let animate = ctx.input(|input| input.focused);
                                        let offset = if animate {
                                            ctx.input(|input| (input.time * 18.0).rem_euclid(12.0) as f32)
                                        } else {
                                            0.0
                                        };
                                        mark_painter.extend(egui::Shape::dashed_line_with_offset(
                                            &[rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()],
                                            Stroke::new(1.6, color), &[6.0], &[6.0], offset));
                                        if animate {
                                            ctx.request_repaint_after(std::time::Duration::from_millis(33));
                                        }
                                    }
                                }
                                if response.dnd_hover_payload::<BlockTableDrag>().is_some() {
                                    let below = ctx.pointer_hover_pos().is_some_and(|pos| pos.y > response.rect.center().y);
                                    let y = if below { response.rect.bottom() } else { response.rect.top() };
                                    painter.hline(band_left..=band_right, y, drop_stroke);
                                }
                                if let Some(source) = response.dnd_release_payload::<BlockTableDrag>() {
                                    let below = ctx.pointer_hover_pos().is_some_and(|pos| pos.y > response.rect.center().y);
                                    drop_move = Some((source.0, index + usize::from(below)));
                                }
                            }
                        });
                    });
                crate::app::ui_kit::autoscroll::register(ui, site, &scroll, egui::Vec2b::new(false, true));
            });
            let notes = Frame::NONE.inner_margin(egui::Margin { left: pad, right: pad, top: 0, bottom: 0 });
            if let Some(status) = &table.status {
                notes.show(ui, |ui| ui.label(RichText::new(status).color(reference_missing_text())));
            }
            let footer_background = painter.add(egui::Shape::Noop);
            let footer = Frame::NONE.inner_margin(egui::Margin {
                left: pad, right: pad, top: 8, bottom: 8,
            }).show(ui, |ui| {
            ui.horizontal(|ui| {
                let entries = if count == 1 { "1 entry".to_owned() } else { format!("{count} entries") };
                let mut counts = egui::text::LayoutJob::default();
                let mut add = |text: String, color| RichText::new(text).color(color)
                    .append_to(&mut counts, ui.style(), egui::FontSelection::Default, egui::Align::Center);
                add(format!("{entries} · "), subtle_dark());
                add(format!("{selected_count} selected"), text_dark());
                if let Some(mark) = &table.marked {
                    add(" · ".to_owned(), subtle_dark());
                    let (mode, color) = if mark.cut {
                        ("Pending Cut", crate::app::ui_kit::clipboard_cut_mark())
                    } else {
                        ("Copied", crate::app::ui_kit::clipboard_copy_mark())
                    };
                    add(format!("{} {mode}", mark.ids.len()), crate::app::ui_kit::clipboard_mark_text(color));
                }
                ui.label(counts).on_hover_text("Right-click the selection for more actions");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked();
                    save = icon_text_button(ui, ButtonIcon::Confirm, "Confirm Changes", table.has_changes()).clicked();
                });
            });
            });
            let mut footer_rect = footer.response.rect;
            footer_rect.min.x = band_left;
            footer_rect.max.x = band_right;
            let mut rounding = ui.visuals().window_corner_radius;
            let border = ui.visuals().window_stroke.width.ceil() as u8;
            rounding.nw = 0;
            rounding.ne = 0;
            rounding.sw = rounding.sw.saturating_sub(border);
            rounding.se = rounding.se.saturating_sub(border);
            painter.set(footer_background, egui::epaint::RectShape::filled(
                footer_rect, rounding, foundation_block_bar()));
        });
    let (help, window) = (shown.help, shown.window);
    ctx.set_global_style(original_style);
    if let Some(window) = window
        && let Some(pos) = ctx.input(|input| input.pointer.press_origin().filter(|_| input.pointer.any_pressed()))
    {
        // The table's own menu counts as the table; any other window or
        // popup takes the shortcuts away.
        let in_menu = menu_rect.or(table.menu_rect).is_some_and(|rect| rect.contains(pos));
        let on_top = ctx.layer_id_at(pos).is_some_and(|layer| layer.order == egui::Order::Foreground);
        table.keys_active = in_menu || (window.response.rect.contains(pos) && !on_top);
    }
    table.menu_rect = menu_rect;
    let keys = table.keys_active;
    if keys && table.marked.is_some() && ctx.memory(|memory| memory.focused().is_none())
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        table.marked = None;
    }
    if keys && picked.is_none() && operation.is_none() {
        picked = selection_shortcut(ctx, table.selected.is_empty());
    }
    if let Some((index, modifiers)) = clicked_row {
        table.click_row(index, modifiers);
    }
    if let Some((id, before)) = drop_move
        && let Some(from) = table.rows.iter().position(|row| row.id == id)
    {
        operation = Some(BlockEdit::Reorder {
            order: block_table_move_order(table.rows.len(), from, before),
        });
    }
    if cancel {
        BlockTableAction::Cancel
    } else if save {
        BlockTableAction::Save
    } else if help {
        BlockTableAction::Help
    } else if let Some(operation) = operation {
        BlockTableAction::Change(operation)
    } else if let Some(picked) = picked {
        BlockTableAction::Selection(picked)
    } else {
        BlockTableAction::None
    }
}

/// What closes a block dialog whose workspace has gone.
pub(in crate::app) const WORKSPACE_CLOSED: &str = "The workspace this came from is closed.";

impl Dialog for BlockTableState {
    /// The table edits its own copy of the tag; Confirm Changes asks for it to
    /// be committed, and the window stays open until that succeeds.
    fn show(&mut self, cx: &Ctx, reads: &AppReads) -> bool {
        // The table edits a tag of one workspace. Once that workspace has
        // closed there is nothing its changes could be committed to, so the
        // window closes and says why, rather than taking clicks that do
        // nothing.
        if cx.model.kit(self.kit).is_none() {
            cx.set_status(Status::warning(WORKSPACE_CLOSED));
            return false;
        }
        let clip = reads.editor.block_clipboard.as_ref();
        self.clipboard_changed(clip);
        // The tag as the browser names it, from the kit's tags folder.
        let display_path = cx.model.kit(self.kit)
            .and_then(|kit| kit.entry_for_key(&self.tag_key))
            .map_or_else(|| self.tag_key.clone(), |entry| entry.display_path.clone());
        match draw_block_table(cx.egui, self, clip, &display_path) {
            BlockTableAction::Cancel => return false,
            BlockTableAction::Selection(action @ (SelectionAction::Copy | SelectionAction::Cut)) => {
                let cut = action == SelectionAction::Cut;
                match self.mark_selection(cut) {
                    Ok(clip) => {
                        // Text on the system clipboard too, the entries' names:
                        // Ctrl+V only reaches the table while it holds text.
                        cx.egui.copy_text(self.clipboard_text(&clip));
                        cx.send(EditorCommand::SetBlockClipboard { clip: Box::new(clip), cut });
                    }
                    Err(error) => self.status = Some(error),
                }
                cx.egui.request_repaint();
            }
            BlockTableAction::Selection(action) => {
                if let Some(kit) = cx.model.kit(self.kit) {
                    let result = match action {
                        SelectionAction::Paste => match clip {
                            Some(clip) => self.paste(clip, &kit.names),
                            None => Err("Copy entries from this block first".to_owned()),
                        },
                        SelectionAction::InsertAbove => self.insert_selection(false, &kit.names),
                        SelectionAction::InsertBelow => self.insert_selection(true, &kit.names),
                        SelectionAction::Duplicate => self.duplicate_selection(&kit.names),
                        SelectionAction::Delete => self.delete_selection(&kit.names),
                        SelectionAction::Copy | SelectionAction::Cut => Ok(()),
                    };
                    if let Err(error) = result {
                        self.status = Some(error);
                    }
                    cx.egui.request_repaint();
                }
            }
            BlockTableAction::Save => cx.send(EditorCommand::SaveBlockTable),
            BlockTableAction::Help => cx.send(crate::app::help::HelpCommand::ShowDocSection(
                crate::app::help::BLOCK_EDITING_HELP_SECTION)),
            BlockTableAction::None => {}
            BlockTableAction::Change(operation) => {
                if let Some(kit) = cx.model.kit(self.kit) {
                    if let Err(error) = self.stage(operation, &kit.names) {
                        self.status = Some(error);
                    }
                    cx.egui.request_repaint();
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_drag_emits_reorder_and_footer_cancel_discards_the_stage() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let mut tag = TagFile::new(crate::app::test_definition_path(
            "haloreach_mcc/test_tag.json",
        ))
        .unwrap();
        for index in 0..3 {
            apply_one_block_op(
                &mut tag,
                &BlockOp {
                    path: "basic block".to_owned(),
                    kind: BlockEdit::Add,
                },
            )
            .unwrap();
            // Named as their rows are, so a reorder changes the bytes: three
            // identical elements reordered stage no change at all.
            crate::core::document::apply::apply_field_edit(&mut tag, &format!("basic block[{index}]/name"), &format!("entry_{index}"))
                .unwrap();
        }
        let baseline_bytes = tag.write_to_bytes().unwrap();
        let mut table = BlockTableState {
            kit: KitId(1),
            tag_key: "test".to_owned(),
            request: BlockTableRequest {
                path: "basic block".to_owned(),
                label: "Basic Block".to_owned(),
                view_scope: "test".to_owned(),
                selected: 0,
            },
            stamp: crate::core::document::ContentStamp { document: 1, revision: 0 },
            game: None,
            definitions_root: None,
            tag,
            baseline_bytes,
            rows: (0..3)
                .map(|index| BlockTableRow {
                    id: index as u64,
                    original_index: Some(index),
                    name_field: Some("name".to_owned()),
                    name: format!("entry_{index}"),
                    stored_name: format!("entry_{index}"),
                })
                .collect(),
            next_id: 3,
            selected: Default::default(),
            anchor: None,
            marked: None,
            keys_active: false,
            menu_rect: None,
            status: None,
            changed: false,
        };
        let frame = |table: &mut BlockTableState, events| {
            let mut action = BlockTableAction::None;
            let output = crate::app::run_ui_test(&ctx, 
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(1100.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| {
                    action = draw_block_table(&ctx, table, None, "test.tag");
                },
            );
            (action, output)
        };
        for _ in 0..5 {
            frame(&mut table, Vec::new());
        }
        let window_rect = || ctx.memory(|memory| memory.area_rect(egui::Id::unique("block_table")).unwrap());
        let resize = |table: &mut BlockTableState, delta: f32| {
            let edge = window_rect().right_center() - Vec2::new(1.0, 0.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(table, vec![egui::Event::PointerMoved(edge)]);
            frame(table, vec![button(edge, true)]);
            frame(table, vec![egui::Event::PointerMoved(edge + Vec2::new(delta, 0.0))]);
            frame(table, vec![button(edge + Vec2::new(delta, 0.0), false)]);
            for _ in 0..5 { frame(table, Vec::new()); }
        };
        let initial_width = window_rect().width();
        resize(&mut table, 200.0);
        let expanded_width = window_rect().width();
        assert!(expanded_width > initial_width + 150.0);
        resize(&mut table, -200.0);
        assert!(window_rect().width() < expanded_width - 150.0, "window must shrink after expansion");
        let short_height = window_rect().height();
        for index in 3..30 {
            let mut row = table.rows[0].clone();
            row.id = index as u64;
            row.name = format!("entry_{index}");
            table.rows.push(row);
        }
        for _ in 0..5 { frame(&mut table, Vec::new()); }
        let capped_height = window_rect().height();
        assert!(capped_height > short_height + 200.0);
        assert!(capped_height < 800.0, "long blocks leave room for the footer");
        for index in 30..60 {
            let mut row = table.rows[0].clone();
            row.id = index as u64;
            table.rows.push(row);
        }
        for _ in 0..5 { frame(&mut table, Vec::new()); }
        assert!((window_rect().height() - capped_height).abs() < 1.0, "additional rows scroll instead of growing the window");
        table.rows.truncate(3);
        for _ in 0..5 { frame(&mut table, Vec::new()); }
        assert!((window_rect().height() - short_height).abs() < 1.0, "short blocks hug their rows again");
        let (_, output) = frame(&mut table, Vec::new());
        let full_width = window_rect().width() - 3.0;
        let full_width_fills = |fill| output.shapes.iter().filter(|clipped| {
            matches!(&clipped.shape, egui::Shape::Rect(rect)
                if rect.fill == fill && rect.rect.width() >= full_width)
        }).count();
        assert!(full_width_fills(foundation_block_bar()) >= 2, "header and footer fills reach the edges");
        // egui paints a row's stripe cell by cell, gapless: together they
        // reach the window's edges.
        let stripe = ctx.global_style().visuals.faint_bg_color;
        let mut rows: std::collections::BTreeMap<i32, (f32, f32)> = Default::default();
        for clipped in &output.shapes {
            if let egui::Shape::Rect(rect) = &clipped.shape && rect.fill == stripe {
                let span = rows.entry(rect.rect.top().round() as i32).or_insert((f32::MAX, f32::MIN));
                span.0 = span.0.min(clipped.clip_rect.intersect(rect.rect).left());
                span.1 = span.1.max(clipped.clip_rect.intersect(rect.rect).right());
            }
        }
        assert!(rows.values().any(|(left, right)| right - left >= full_width), "row stripes reach the edges");
        assert!(ctx.global_style().visuals.resize_corner_size > 0.0, "grip override stays local to this window");
        let handle = output
            .shapes
            .iter()
            .find_map(|clipped| match clipped.shape {
                egui::Shape::Circle(circle) if (circle.radius - 1.2).abs() < 0.01 => {
                    Some(circle.center + Vec2::new(2.5, 6.0))
                }
                _ => None,
            })
            .expect("drag handle");
        let text_pos = |output: &egui::FullOutput, text: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => {
                        Some(shape.pos + shape.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("table text")
        };
        let target = text_pos(&output, "entry_2") + Vec2::new(0.0, 10.0);
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut table,
            vec![egui::Event::PointerMoved(handle), pointer(handle, true)],
        );
        frame(
            &mut table,
            vec![egui::Event::PointerMoved(handle + Vec2::new(0.0, 12.0))],
        );
        frame(&mut table, vec![egui::Event::PointerMoved(target)]);
        let (action, _) = frame(&mut table, vec![pointer(target, false)]);
        match action {
            BlockTableAction::Change(BlockEdit::Reorder { order }) => {
                assert_eq!(order, vec![1, 2, 0]);
                // Staged as the dialog stages it, so there is a change for
                // Cancel to throw away.
                table.stage(BlockEdit::Reorder { order }, &TagNameIndex::default()).unwrap();
            }
            _ => panic!("dropping the handle must request a reordered block"),
        }
        assert!(table.changed, "the reorder is staged");
        let (_, output) = frame(&mut table, Vec::new());
        let cancel = text_pos(&output, "Cancel");
        frame(
            &mut table,
            vec![egui::Event::PointerMoved(cancel), pointer(cancel, true)],
        );
        // Cancel, with the change staged: the dialog closes on it, and the
        // staged copy goes with it.
        assert!(matches!(
            frame(&mut table, vec![pointer(cancel, false)]).0,
            BlockTableAction::Cancel
        ));
    }

    #[test]
    fn drag_before_or_after_rows_previews_the_final_indices() {
        assert_eq!(block_table_move_order(4, 0, 4), vec![1, 2, 3, 0]);
        assert_eq!(block_table_move_order(4, 3, 0), vec![3, 0, 1, 2]);
        assert_eq!(block_table_move_order(4, 1, 3), vec![0, 2, 1, 3]);
        assert_eq!(block_table_move_order(4, 1, 2), vec![0, 1, 2, 3]);
    }

    /// Click a row to select it, Ctrl-click another, then right-click: the
    /// menu copies both.
    #[test]
    fn rows_select_with_clicks_and_the_menu_copies_the_selection() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        ctx.set_global_style(foundation_style());
        let mut tag = TagFile::new(crate::app::test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        for _ in 0..3 {
            apply_one_block_op(&mut tag, &BlockOp { path: "basic block".to_owned(), kind: BlockEdit::Add }).unwrap();
        }
        let baseline_bytes = tag.write_to_bytes().unwrap();
        let mut table = BlockTableState {
            kit: KitId(1),
            tag_key: "test".to_owned(),
            request: BlockTableRequest {
                path: "basic block".to_owned(),
                label: "Basic Block".to_owned(),
                view_scope: "test".to_owned(),
                selected: 0,
            },
            stamp: crate::core::document::ContentStamp { document: 1, revision: 0 },
            game: None,
            definitions_root: None,
            tag,
            baseline_bytes,
            rows: (0..3)
                .map(|index| BlockTableRow {
                    id: index as u64,
                    original_index: Some(index),
                    name_field: Some("name".to_owned()),
                    name: format!("entry_{index}"),
                    stored_name: format!("entry_{index}"),
                })
                .collect(),
            next_id: 3,
            selected: Default::default(),
            anchor: None,
            marked: None,
            keys_active: false,
            menu_rect: None,
            status: None,
            changed: false,
        };
        let frame = |table: &mut BlockTableState, events: Vec<egui::Event>, modifiers: egui::Modifiers| {
            let mut action = BlockTableAction::None;
            let mut events = events;
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            let output = crate::app::run_ui_test(&ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |_| action = draw_block_table(&ctx, table, None, "test.tag"),
            );
            (action, output)
        };
        let text_pos = |output: &egui::FullOutput, text: &str| {
            output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape.pos + shape.galley.size() * 0.5),
                _ => None,
            })
        };
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let click = |table: &mut BlockTableState, text: &str, button, modifiers| {
            let (_, output) = frame(table, Vec::new(), modifiers);
            let pos = text_pos(&output, text).unwrap_or_else(|| panic!("{text} is not painted"));
            let event = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers };
            frame(table, vec![egui::Event::PointerMoved(pos)], modifiers);
            frame(table, vec![event(true)], modifiers);
            let (action, _) = frame(table, vec![event(false)], modifiers);
            action
        };
        for _ in 0..5 {
            frame(&mut table, Vec::new(), none);
        }
        click(&mut table, "0", egui::PointerButton::Primary, none);
        assert_eq!(table.selected_indices(), vec![0]);
        // Ctrl-click on the name: it selects, and leaves the name unedited.
        click(&mut table, "entry_2", egui::PointerButton::Primary, ctrl);
        assert_eq!(table.selected_indices(), vec![0, 2]);
        assert!(ctx.memory(|memory| memory.focused()).is_none(), "the name took no focus");

        click(&mut table, "2", egui::PointerButton::Secondary, none);
        assert_eq!(table.selected_indices(), vec![0, 2], "right-clicking the selection keeps it");
        let (_, output) = frame(&mut table, Vec::new(), none);
        assert!(text_pos(&output, "Insert 2 Entries Above").is_some());
        assert!(text_pos(&output, "Delete").is_some());
        let action = click(&mut table, "Copy", egui::PointerButton::Primary, none);
        assert!(matches!(action, BlockTableAction::Selection(SelectionAction::Copy)));

        // The shortcuts act on the selection while the table was last clicked.
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: none };
        let (action, _) = frame(&mut table, vec![key(egui::Key::Delete)], none);
        assert!(matches!(action, BlockTableAction::Selection(SelectionAction::Delete)));
        let (action, _) = frame(&mut table, vec![egui::Event::Cut], none);
        assert!(matches!(action, BlockTableAction::Selection(SelectionAction::Cut)));
        let duplicate = egui::Event::Key { key: egui::Key::D, physical_key: None, pressed: true, repeat: false, modifiers: ctrl };
        let (action, _) = frame(&mut table, vec![duplicate], ctrl);
        assert!(matches!(action, BlockTableAction::Selection(SelectionAction::Duplicate)));

        // A click anywhere else hands the shortcuts back.
        let outside = egui::pos2(1090.0, 790.0);
        frame(&mut table, vec![egui::Event::PointerMoved(outside)], none);
        frame(&mut table, vec![egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: true, modifiers: none }], none);
        frame(&mut table, vec![egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: false, modifiers: none }], none);
        assert!(!table.keys_active);
        let (action, _) = frame(&mut table, vec![key(egui::Key::Delete)], none);
        assert!(matches!(action, BlockTableAction::None), "Delete is left for whatever was clicked");

        let (_, output) = frame(&mut table, Vec::new(), none);
        assert!(text_pos(&output, "4 entries · 2 selected").is_none());
        assert!(text_pos(&output, "3 entries · 2 selected").is_some(), "the footer counts entries and the selection");
        let about = ctx.read_response(egui::Id::unique("block_table_help")).expect("About is drawn").rect.center();
        frame(&mut table, vec![egui::Event::PointerMoved(about)], none);
        frame(&mut table, vec![egui::Event::PointerButton { pos: about, button: egui::PointerButton::Primary, pressed: true, modifiers: none }], none);
        let (action, _) = frame(&mut table, vec![egui::Event::PointerButton { pos: about, button: egui::PointerButton::Primary, pressed: false, modifiers: none }], none);
        assert!(matches!(action, BlockTableAction::Help), "About opens the help");

        // Right-clicking an unselected row selects just that row.
        click(&mut table, "1", egui::PointerButton::Secondary, none);
        assert_eq!(table.selected_indices(), vec![1]);
    }
}
