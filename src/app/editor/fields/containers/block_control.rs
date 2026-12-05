//! The block control and its header menu, the paste gate, and the selected element kept per block path.

use super::*;
use crate::app::ui_kit::wheel::{combo_scroll_next_index, dropdown_wheel_step};

/// The paste gate for the block or array at `path_prefix`, whose elements are
/// `element_size` bytes (`None` for an array). Nothing pastes into a tag that
/// can't be edited, nor into one whose structure is locked: a paste replaces
/// whole entries, string ids and references included, which a locked writer
/// would refuse after the click.
pub(super) fn clipboard_paste_gate(
    edit: &FieldEditContext<'_>,
    path_prefix: &str,
    element_size: Option<usize>,
) -> PasteGate {
    match edit.block_clipboard {
        Some(clip) if edit.editable && !edit.structure_locked => {
            clip.paste_gate(edit.game, edit.group_tag, path_prefix, element_size)
        }
        _ => PasteGate::Empty,
    }
}

/// Whether the block clipboard can paste into the block/array whose header is
/// being drawn — decided up-front so the menu mirrors exactly what the engine
/// will accept (see `blam_tags::TagBlockMut::paste_element`).
#[derive(Clone, Copy)]
pub(in crate::app) enum PasteGate {
    /// No clipboard, or a clipboard from a different group / schema position —
    /// paste is simply unavailable and needs no explanation.
    Empty,
    /// A compatible clipboard holding `n` element(s) — paste / replace enabled.
    Ready { count: usize, whole_block: bool },
    /// A clipboard targets this same block but its elements are a different
    /// on-disk size, i.e. a different struct version. Disabled with a hover so
    /// the user learns why — guards against cross-version corruption until
    /// upgrade/downgrade lands.
    VersionMismatch,
    /// A clipboard for this same block, copied from another game's tag.
    OtherGame,
}

pub(super) const PASTE_OTHER_GAME: &str =
    "The copied entries come from another game's tag, whose fields can differ even where the block looks the same.";

/// What a block or array header shows and allows: the arguments
/// [`draw_foundation_block_control`] draws from, apart from its closures.
#[derive(Clone, Copy)]
pub(in crate::app) struct BlockControl<'a> {
    pub(in crate::app) name: &'a str,
    pub(in crate::app) selected_label: &'a str,
    pub(in crate::app) selected_index: usize,
    pub(in crate::app) count: usize,
    /// Schema element-count cap (`TagBlockDefinition::max_count()`); `0` or
    /// `None` means unbounded. Gates the grow buttons at capacity.
    pub(in crate::app) max_count: Option<u32>,
    pub(in crate::app) editable: bool,
    pub(in crate::app) allow_structural: bool,
    pub(in crate::app) view_scope: &'a str,
    pub(in crate::app) tag_key: &'a str,
    pub(in crate::app) path_salt: &'a str,
    pub(in crate::app) depth: usize,
    pub(in crate::app) default_open: bool,
    /// `Some(open)` forces the open-state this frame (Search-fields filter).
    pub(in crate::app) open_override: Option<bool>,
    /// A filtered result can be used as an anchor into the unfiltered editor.
    pub(in crate::app) show_search_jump: bool,
    /// Whether the clipboard can paste here — gates the paste / replace menu
    /// items and explains a blocked cross-version paste.
    pub(in crate::app) paste_gate: PasteGate,
    pub(in crate::app) block_size_label: Option<&'a str>,
}

pub(in crate::app) fn draw_foundation_block_control(
    ui: &mut Ui,
    control: BlockControl<'_>,
    element_label: impl Fn(usize) -> String,
    add_contents: impl FnOnce(&mut Ui),
) -> BlockHeaderActions {
    let BlockControl {
        name,
        selected_label,
        selected_index,
        count,
        max_count,
        editable,
        allow_structural,
        view_scope,
        tag_key,
        path_salt,
        depth,
        default_open,
        open_override,
        show_search_jump,
        paste_gate,
        block_size_label,
    } = control;
    let mut actions = BlockHeaderActions::default();
    // Key collapse state on the index-stripped path so a nested block/array
    // stays open/closed as the user pages through a parent element's indices
    // (matching resolve_open / search-highlight, which also ignore indices).
    // `path_salt` keeps its indexed form for the jump-to-block scroll below.
    let canonical_path = strip_node_indices(path_salt);

    let id = ui.make_persistent_id((
        "foundation_block_control",
        view_scope,
        tag_key,
        canonical_path.as_str(),
        depth,
        name,
    ));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open && count > 0,
    );
    // Search-fields filter: force this block open/closed for the apply frame.
    // An empty block can never be opened.
    if let Some(open) = open_override {
        state.set_open(open && count > 0);
    }
    // A block-index "Go to" can target a block hidden under one or more
    // collapsed containers. Force every ancestor and the target block itself
    // open until the target header consumes the one-shot jump below.
    let parent_jump_id = parent_block_jump_id(view_scope, tag_key);
    let (pending_jump_id, pending_jump) = ui.data(|data| {
        if let Some(path) = data.get_temp::<String>(parent_jump_id) {
            (parent_jump_id, Some(path))
        } else {
            (jump_target_id(tag_key), data.get_temp::<String>(jump_target_id(tag_key)))
        }
    });
    if pending_jump
        .as_deref()
        .is_some_and(|target| block_jump_opens_path(target, path_salt))
    {
        state.set_open(count > 0);
    }
    if count == 0 && state.is_open() {
        state.set_open(false);
    }

    add_foundation_header_spacing(ui);
    let row_width = ui.available_width();
    let narrow = row_width < 900.0;
    let toolbar_width = (row_width - 16.0).max(1.0);
    let inline_structural = allow_structural
        && (!narrow || toolbar_width >= 96.0 + 7.0 * (ICON_BUTTON_SIZE.x + 4.0) + 4.0);
    let size_label_width = if narrow {
        block_size_label.map(|label| ui.painter().layout_no_wrap(label.to_owned(),
            FontId::monospace(TextStyle::Small.resolve(ui.style()).size), subtle_dark()).size().x
            .min(toolbar_width * 0.35)).unwrap_or(0.0)
    } else { 0.0 };
    let row_height = 40.0;
    let (mut row_rect, _) = ui.allocate_exact_size(Vec2::new(row_width, row_height), Sense::hover());
    let header_fill = foundation_block_bar();
    let header_background = ui.painter().add(egui::Shape::Noop);

    let jump_highlight_id = ui.make_persistent_id((
        "foundation_block_jump_highlight",
        view_scope,
        tag_key,
        path_salt,
        depth,
        name,
    ));
    let now = ui.input(|input| input.time);

    // Bring a navigation target's header into view and clear the pending request.
    if pending_jump
        .as_deref()
        .is_some_and(|target| block_paths_match(target, path_salt))
    {
        ui.scroll_to_rect(block_jump_scroll_rect(row_rect), Some(egui::Align::Min));
        ui.data_mut(|d| {
            d.remove::<String>(pending_jump_id);
            d.insert_temp(jump_highlight_id, now + BLOCK_JUMP_HIGHLIGHT_SECONDS);
        });
        ui.ctx().request_repaint();
    }

    let highlight_until = ui.data(|data| data.get_temp::<f64>(jump_highlight_id));
    let highlight_was_set = highlight_until.is_some();
    let jump_highlight_strength = highlight_until
        .map(|until| ((until - now) / BLOCK_JUMP_HIGHLIGHT_SECONDS).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    if jump_highlight_strength > 0.0 {
        ui.ctx().request_repaint();
    } else if highlight_was_set {
        // Only a highlight that was there is taken away: a write to egui's
        // memory every frame for every block header otherwise.
        ui.data_mut(|data| data.remove::<f64>(jump_highlight_id));
    }

    // At-capacity / empty gating mirrors Guerilla's enable rules.
    let (can_edit, has_sel, at_capacity, capacity_hint) =
        prepare_block_control_availability(editable, allow_structural, count, max_count);
    let mut selector_active = false;

    // Paint controls inside the already-reserved row without changing the
    // parent's cursor; otherwise the 8pt bottom padding is lost.
    let parent_block = parent_block_path(path_salt);
    let jump_space = if parent_block.is_some() { ICON_BUTTON_SIZE.x + 4.0 } else { 0.0 };
    let mut controls_rect = row_rect.shrink(8.0);
    if !narrow { controls_rect.max.x -= jump_space; }
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(controls_rect));
    header_ui.spacing_mut().item_spacing = Vec2::new(4.0, if narrow { HEADER_ROW_GAP } else { 0.0 });
    header_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(narrow), |ui| {
        let mut title_row = |ui: &mut Ui| {
            // The containing block body already supplies the nesting indent.
            let toggle = foundation_header_toggle_cell(ui, state.is_open(), count > 0);
            if toggle.clicked() && count > 0 {
                state.toggle(ui);
            }
            ui.add_space(HEADER_TITLE_GAP - ui.spacing().item_spacing.x);
            let block_title = foundation_block_title(name);
            let name_width = if narrow {
                let gap = ui.spacing().item_spacing.x;
                let jump_room = if show_search_jump { ICON_BUTTON_SIZE.x + gap } else { 0.0 };
                let size_room = if size_label_width > 0.0 { size_label_width + gap } else { 0.0 };
                (ui.available_width() - jump_room - size_room).max(1.0)
            } else {
                190.0
            };
            let (name_rect, name_label) =
                ui.allocate_exact_size(Vec2::new(name_width, 24.0), Sense::click());
            let block_title_font = bold_font(12.5);
            if jump_highlight_strength > 0.0 {
                let galley = ui.painter().layout_no_wrap(
                    block_title.clone(),
                    block_title_font.clone(),
                    foundation_block_text(),
                );
                let highlight_rect = egui::Rect::from_center_size(
                    egui::pos2(
                        name_rect.left() + galley.size().x * 0.5,
                        name_rect.center().y,
                    ),
                    galley.size() + Vec2::new(7.0, 4.0),
                );
                ui.painter().rect_filled(
                    highlight_rect,
                    2.0,
                    Color32::from_rgba_unmultiplied(
                        255,
                        220,
                        70,
                        (180.0 * jump_highlight_strength) as u8,
                    ),
                );
            }
            paint_findable_text(
                ui,
                name_rect.left_center(),
                Align2::LEFT_CENTER,
                &truncate_for_cell(&block_title, name_rect.width()),
                block_title_font,
                foundation_block_text(),
                FindTargetKind::Block,
            );
            // Right-click the block name → copy / paste menu. Copy actions are
            // read-only and available for any element collection (including
            // fixed-size arrays); the size/content-changing paste & replace
            // actions are gated behind `allow_structural`.
            // The hover text is built only while it can show.
            let name_label = if name_label.hovered() {
                name_label.on_hover_text(format!("{block_title}\nRight-click for block options"))
            } else {
                name_label
            };
            context_menu(&name_label, |ui| {
                draw_block_header_menu(ui, count, max_count, allow_structural, editable, paste_gate, &mut actions);
            });
            if show_search_jump
                && icon_button(
                    ui,
                    ButtonIcon::JumpTo,
                    "Clear search and jump to this block",
                    true,
                    foundation_jump_cyan(),
                )
                .clicked()
            {
                ui.data_mut(|data| {
                    data.insert_temp(
                        find_filter_block_jump_id(view_scope, tag_key),
                        path_salt.to_owned(),
                    )
                });
            }
            if narrow && let Some(size_label) = block_size_label {
                let size = ui.add_sized(Vec2::new(size_label_width, 24.0),
                    egui::Label::new(RichText::new(size_label).color(subtle_dark()).monospace().small()).truncate());
                if size.hovered() {
                    size.on_hover_text(format!("Block memory usage: elements × element byte size\n{size_label}"));
                }
            }
        };
        if narrow {
            // Keep disclosure and title together in a non-wrapping
            // first row. The selector and edit controls share the row below it.
            ui.allocate_ui_with_layout(Vec2::new((toolbar_width - jump_space).max(1.0), 24.0),
                egui::Layout::left_to_right(egui::Align::Center), &mut title_row);
        } else {
            title_row(ui);
        }
        let mut toolbar_row = |ui: &mut Ui| {
            // Keep the previous arrow directly beside the selected
            // reference, with the next arrow following it.
            if foundation_header_stepper_clicked(ui, ButtonIcon::Left, "Previous element", has_sel && selected_index > 0) {
                actions.new_selection = Some(selected_index.saturating_sub(1));
            }

            // Instance selector dropdown — built lazily (only when open).
            let combo_width = if narrow {
                let button_count = 3 + if inline_structural { 4 } else { 0 };
                (toolbar_width - button_count as f32 * (ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x)
                    - ui.spacing().item_spacing.x).max(1.0)
            }
                else { foundation_selected_width(row_width) };
            {
                // Include the count so changed blocks retire the popup's old sizing.
                let popup_id = ui.make_persistent_id((
                    "block_instance",
                    view_scope,
                    tag_key,
                    path_salt,
                    depth,
                    count,
                ));
                let (response, selection, popup_open) = searchable_block_selector(
                    ui,
                    popup_id,
                    BlockSelection { label: selected_label, index: selected_index, count },
                    combo_width,
                    &element_label,
                );
                if let Some(index) = selection {
                    actions.new_selection = Some(index);
                }
                // Search owns keyboard input while the popup is open.
                selector_active |= !popup_open
                    && selector_takes_arrow_keys(
                        response.hovered(),
                        response.has_focus(),
                        ui.memory(|memory| memory.focused().is_some()),
                    );
                if let Some(next) = dropdown_wheel_step(ui, &response, popup_open, |delta| {
                    combo_scroll_next_index(selected_index, count, delta)
                }) {
                    actions.new_selection = Some(next);
                }
            }

            // Next stepper follows the selected reference string.
            if foundation_header_stepper_clicked(ui, ButtonIcon::Right, "Next element", has_sel && selected_index + 1 < count) {
                actions.new_selection = Some(selected_index + 1);
            }

            if !narrow && let Some(size_label) = block_size_label {
                ui.label(
                    RichText::new(size_label)
                        .color(subtle_dark())
                        .monospace()
                        .small(),
                )
                .on_hover_text("Block memory usage: elements × element byte size");
            }

            // Double the normal gap between entry navigation and block actions.
            ui.add_space(ui.spacing().item_spacing.x);

            // Structural edit buttons — only for variable-count blocks. Arrays
            // are fixed-size, so the count-changing actions don't apply and the
            // buttons are omitted entirely. The grow actions (Add / Insert /
            // Duplicate) are disabled once the block hits its schema cap.
            if inline_structural {
                let hint = capacity_hint.as_deref();
                if foundation_header_button_clicked_hint(ui, ButtonIcon::Add, "Add", can_edit && !at_capacity, hint) {
                    actions.add = true;
                }
                if foundation_header_button_clicked_hint(
                    ui,
                    ButtonIcon::InsertRow,
                    "Insert",
                    can_edit && has_sel && !at_capacity,
                    hint,
                ) {
                    actions.insert = true;
                }
                if foundation_header_button_clicked_hint(
                    ui,
                    ButtonIcon::Duplicate,
                    "Duplicate",
                    can_edit && has_sel && !at_capacity,
                    hint,
                ) {
                    actions.duplicate = true;
                }
                if foundation_header_button_clicked(ui, ButtonIcon::Remove, "Delete", can_edit && has_sel) {
                    actions.delete = true;
                }
            }
            icon_menu_button(ui, ButtonIcon::Other, "Other block options", |ui| {
                if allow_structural && !inline_structural {
                    draw_block_compact_actions(ui, can_edit, has_sel, at_capacity, capacity_hint.as_deref(), &mut actions);
                    ui.separator();
                }
                draw_block_header_menu(
                    ui, count, max_count, allow_structural, editable, paste_gate, &mut actions,
                );
            });
        };
        if narrow {
            ui.allocate_ui_with_layout(Vec2::new(toolbar_width, 24.0),
                egui::Layout::left_to_right(egui::Align::Center), &mut toolbar_row);
        } else {
            toolbar_row(ui);
        }
    });

    // Parent navigation stays anchored to the top-right in both layouts.
    if let Some(parent) = parent_block {
        let jump_rect = egui::Rect::from_min_size(
            egui::pos2(row_rect.right() - 8.0 - ICON_BUTTON_SIZE.x, row_rect.top() + 8.0), ICON_BUTTON_SIZE);
        let mut jump_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("parent_jump"))
            .max_rect(jump_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let jump = icon_button(
            &mut jump_ui, ButtonIcon::JumpUp, "Jump to parent block", true, foundation_block_text(),
        );
        let jump = if jump.hovered() {
            jump.on_hover_text(format!("Jump to parent block\n{}", breadcrumb_for_path(path_salt)))
        } else {
            jump
        };
        if jump.clicked() {
            ui.data_mut(|d| d.insert_temp(parent_jump_id, parent));
            ui.ctx().request_repaint();
        }
    }

    // Stacking adds a toolbar row. Extend the reserved header before
    // drawing its body so the background, jump targets and scroll extent agree.
    let bottom = header_ui.min_rect().bottom() + 8.0;
    if bottom > row_rect.bottom() {
        ui.add_space(bottom - row_rect.bottom());
        row_rect.max.y = bottom;
    }
    if has_sel && selector_active {
        let navigation_delta = ui.input(|input| {
            if input.key_pressed(egui::Key::ArrowUp) {
                -1
            } else if input.key_pressed(egui::Key::ArrowDown) {
                1
            } else {
                0
            }
        });
        if count > 1 {
            if navigation_delta < 0 && selected_index > 0 {
                actions.new_selection = Some(selected_index - 1);
            } else if navigation_delta > 0 && selected_index + 1 < count {
                actions.new_selection = Some(selected_index + 1);
            }
        }
    }

    // An empty block is drawn closed, but that is not the user's choice:
    // keep no state for it, so its default applies once it has entries
    // rather than a stored "closed" hiding the element just added.
    if count > 0 { state.store(ui.ctx()); } else { state.remove(ui.ctx()); }
    let body_response = if count > 0 && state.openness(ui.ctx()) > 0.0 {
        ui.add_space(-ui.spacing().item_spacing.y);
        state.show_body_unindented(ui, |ui| {
            Frame::NONE
                .fill(foundation_group_bg())
                .corner_radius(foundation_body_rounding())
                .inner_margin(foundation_body_margin())
                // Render the body inline — no nested ScrollArea. The single outer
                // ScrollArea in `draw_tag_fields_scroll` owns all scrolling, so a
                // block element expands to its full height instead of growing an
                // inner scrollbar (which also let cross-boundary scroll-to fail).
                .show(ui, add_contents);
        })
    } else {
        None
    };
    let joined_to_body = body_response.is_some();
    ui.painter().set(
        header_background,
        egui::Shape::rect_filled(
            row_rect,
            foundation_header_rounding(joined_to_body),
            header_fill,
        ),
    );
    paint_header_row_lines(ui, row_rect, joined_to_body);
    let container_rect = body_response.map_or(row_rect, |body| {
        egui::Rect::from_min_max(
            row_rect.min,
            egui::pos2(row_rect.max.x, body.response.rect.max.y),
        )
    });
    ui.painter().rect_stroke(
        container_rect,
        FOUNDATION_CONTAINER_RADIUS,
        Stroke::new(1.0_f32, foundation_block_edge()),
        egui::StrokeKind::Middle,
    );

    finish_foundation_container_spacing(ui, container_rect);
    actions
}

/// The gap between a stacked header's rows of buttons, so each row is a
/// header row high: 24 of button, 8 of padding either side.
pub(super) const HEADER_ROW_GAP: f32 = 16.0;

/// A line under each of a header's 40-high rows: between stacked rows, and
/// under the last when the body is open beneath it.
pub(super) fn paint_header_row_lines(ui: &Ui, header: egui::Rect, joined_to_body: bool) {
    let stroke = Stroke::new(1.0_f32, foundation_block_edge());
    let mut y = header.top() + 40.0;
    while y < header.bottom() - 1.0 {
        ui.painter().hline(header.x_range(), y, stroke);
        y += 40.0;
    }
    if joined_to_body {
        ui.painter().hline(header.x_range(), header.bottom(), stroke);
    }
}

pub(super) fn draw_block_compact_actions(
    ui: &mut Ui, can_edit: bool, has_selection: bool, at_capacity: bool,
    capacity_hint: Option<&str>, actions: &mut BlockHeaderActions,
) {
    // The grow actions (the first three) are the ones a capacity cap greys.
    for (icon, label, enabled, grows, target) in [
        (ButtonIcon::Add, "Add Entry", can_edit && !at_capacity, true, &mut actions.add),
        (ButtonIcon::InsertRow, "Insert Entry", can_edit && has_selection && !at_capacity, true, &mut actions.insert),
        (ButtonIcon::Duplicate, "Duplicate Entry", can_edit && has_selection && !at_capacity, true, &mut actions.duplicate),
        (ButtonIcon::Remove, "Delete Entry", can_edit && has_selection, false, &mut actions.delete),
    ] {
        let response = icon_text_button(ui, icon, label, enabled);
        if response.clicked() {
            *target = true;
            close_menu(ui);
        }
        if at_capacity && grows
            && let Some(hint) = capacity_hint
        {
            response.on_disabled_hover_text(hint);
        }
    }
}

/// Shared by the block title's context menu and its visible Other button.
pub(super) fn draw_block_header_menu(
    ui: &mut Ui,
    count: usize,
    max_count: Option<u32>,
    allow_structural: bool,
    editable: bool,
    paste_gate: PasteGate,
    actions: &mut BlockHeaderActions,
) {
    let capacity = crate::core::document::ops::block_capacity(max_count);
    let fits = |new_count: usize| crate::core::document::ops::block_count_fits(max_count, count, new_count);
    let copied_count = match paste_gate {
        PasteGate::Ready { count, .. } => Some(count),
        _ => None,
    };
    if allow_structural {
        if icon_text_button(ui, ButtonIcon::TableView, "Reorganize Entries", editable).clicked() {
            actions.reorganize = true;
            close_menu(ui);
        }
        ui.separator();
    }
    if icon_text_button(ui, ButtonIcon::Copy, "Copy Entry", count > 0).clicked() {
        actions.copy = true;
        close_menu(ui);
    }
    if icon_text_button(ui, ButtonIcon::Copy, "Copy Entire Block", count > 0).clicked() {
        actions.copy_block = true;
        close_menu(ui);
    }
    // In-place replacement also works for fixed-size arrays. Insertion and
    // replacement of the whole collection remain variable-count block actions.
    if allow_structural || matches!(paste_gate, PasteGate::Ready { .. }) {
        ui.separator();
        if allow_structural {
            let response = icon_text_button(ui, ButtonIcon::Paste, "Paste",
                editable && capacity != Some(1)
                    && copied_count.is_some_and(|n| fits(count.saturating_add(n))));
            if response.clicked() {
                actions.paste = true;
                close_menu(ui);
            }
            match paste_gate {
                PasteGate::Ready { count: n, .. } => {
                    let hint = if capacity == Some(1) {
                        "This block allows one entry. Use Paste to Replace instead.".to_owned()
                    } else if !fits(count.saturating_add(n)) {
                        format!("Pasting {n} entries would exceed this block's maximum of {}.", capacity.unwrap())
                    } else {
                        format!("Insert {n} clipboard entries")
                    };
                    response.on_hover_text(&hint).on_disabled_hover_text(&hint);
                }
                PasteGate::VersionMismatch => {
                    response.on_disabled_hover_text(
                        "Clipboard entry is a different struct version \
                         (different on-disk size) — pasting across versions \
                         would corrupt the tag. Upgrade/downgrade between \
                         versions isn't supported yet.",
                    );
                }
                PasteGate::OtherGame => {
                    response.on_disabled_hover_text(PASTE_OTHER_GAME);
                }
                PasteGate::Empty => {
                    response.on_disabled_hover_text("Copy a compatible entry or block first.");
                }
            }
        }
        let replacement = match paste_gate {
            PasteGate::Ready { count: n, whole_block: true } if allow_structural && fits(n) => Some(true),
            PasteGate::Ready { count: 1, whole_block: false }
                if (count > 0 && fits(count)) || (allow_structural && count == 0 && capacity == Some(1)) => Some(false),
            _ => None,
        };
        let hint = match paste_gate {
            PasteGate::Empty => "Copy a compatible entry or block first.",
            PasteGate::VersionMismatch => "Clipboard entries use a different struct version and cannot be pasted here.",
            PasteGate::OtherGame => PASTE_OTHER_GAME,
            PasteGate::Ready { count: n, .. } if !fits(n) =>
                "The copied entries exceed this block's maximum entry count",
            PasteGate::Ready { whole_block: false, .. } if count == 0 && capacity == Some(1) =>
                "Fill this single-entry block with the copied entry",
            PasteGate::Ready { whole_block: true, .. } if !allow_structural =>
                "A whole block cannot replace an entry in a fixed-size array",
            PasteGate::Ready { whole_block: true, .. } =>
                "Replace the entire block; known references to its old entries will be cleared",
            _ => "Replace the selected entry with the copied entry",
        };
        let label = match paste_gate {
            PasteGate::Ready { whole_block: true, .. } => "Paste to Replace Block",
            PasteGate::Ready { whole_block: false, .. } => "Paste to Replace Entry",
            _ => "Paste to Replace",
        };
        if icon_text_button(ui, ButtonIcon::Replace, label, editable && replacement.is_some())
            .on_hover_text(hint).on_disabled_hover_text(hint).clicked()
        {
            if replacement == Some(true) {
                actions.replace_block = true;
            } else if count == 0 {
                // A single-entry block can be filled through replacement when empty.
                actions.paste = true;
            } else {
                actions.replace_element = true;
            }
            close_menu(ui);
        }
    }
    ui.separator();
    if ui.add_enabled(count > 0, egui::Button::new("Copy Block as TSV"))
        .on_hover_text("Copy all entries as tab-separated rows (Excel)").clicked()
    {
        actions.copy_block_tsv = true;
        close_menu(ui);
    }
    if allow_structural {
        if ui.add_enabled(editable && count > 0, egui::Button::new("Update Entries from TSV…"))
            .on_hover_text("Change this block's entries from tab-separated rows, such as a copy edited in a spreadsheet. \
                Only the columns pasted change; nested blocks and other fields stay as they are.").clicked()
        {
            actions.paste_tsv = true;
            close_menu(ui);
        }
        ui.separator();
        if icon_text_button(ui, ButtonIcon::Garbage, "Delete All", editable && count > 0).clicked() {
            actions.delete_all = true;
            close_menu(ui);
        }
    }
}

pub(super) fn prepare_block_control_availability(
    editable: bool,
    allow_structural: bool,
    count: usize,
    max_count: Option<u32>,
) -> (bool, bool, bool, Option<String>) {
    let can_edit = editable && allow_structural;
    let has_sel = count > 0;
    // `max_count` of 0 in the schema means "unbounded".
    let capacity = crate::core::document::ops::block_capacity(max_count);
    let at_capacity = capacity.is_some_and(|m| count >= m);
    let capacity_hint = capacity
        .filter(|_| at_capacity)
        .map(|m| format!("Block is at its schema maximum of {m} element(s)"));
    (can_edit, has_sel, at_capacity, capacity_hint)
}

/// Whether a block's closed instance selector pages with Up and Down: when it
/// has keyboard focus, or the pointer rests on it while nothing else has. A
/// focused text box elsewhere reads the same arrow keys without consuming
/// them, so paging then would move its caret and switch the element at once.
pub(super) fn selector_takes_arrow_keys(hovered: bool, focused: bool, anything_focused: bool) -> bool {
    focused || (hovered && !anything_focused)
}

// ── Block element selection (persisted in egui memory, keyed by block path) ──

pub(in crate::app) fn block_selected_index(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    count: usize,
) -> usize {
    if count == 0 {
        return 0;
    }
    let id = edit.widget_id(("block_sel", path));
    // A field navigation selects the element holding its target, once per
    // pane: after that the user's own paging through the block wins, even
    // while the target is still glowing.
    if let Some((nav, index)) = edit.field_nav.and_then(|nav| {
        (nav.tag_key == edit.tag_key)
            .then(|| nav.block_indices.iter().find(|(block, _)| block == path))
            .flatten()
            .map(|(_, index)| (nav, *index))
    }) {
        let applied_id = edit.widget_id(("block_sel_nav", path));
        let applied = ui.data(|d| d.get_temp::<f64>(applied_id));
        if applied != Some(nav.glow_until) {
            ui.data_mut(|d| {
                d.insert_temp(id, index);
                d.insert_temp(applied_id, nav.glow_until);
            });
        }
    }
    let raw = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(0);
    raw.min(count - 1)
}

pub(in crate::app) fn set_block_selected_index(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    path: &str,
    idx: usize,
) {
    let id = edit.widget_id(("block_sel", path));
    ui.data_mut(|d| d.insert_temp(id, idx));
}
