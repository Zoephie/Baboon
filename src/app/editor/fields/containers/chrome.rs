//! Foundation container chrome: groups, collapsing headers, boxes, their rounding and clipping, and the header buttons.

use super::*;

pub(in crate::app) fn draw_foundation_group(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    // The header draws the same at every depth; callers still pass theirs.
    _depth: usize,
    default_open: bool,
    // `Some(open)` forces the open-state this frame (Search-fields filter);
    // `None` leaves the node's stored / default state untouched.
    open_override: Option<bool>,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_group_with_bar(ui, title, id_salt, default_open, open_override,
        foundation_section_bar(), add_contents);
}

/// A [`draw_foundation_group`] whose header bar is `bar_fill`: a section of
/// fields the game's own editor colours.
pub(in crate::app) fn draw_foundation_group_with_bar(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    default_open: bool,
    open_override: Option<bool>,
    bar_fill: Color32,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_group_with_bar_and_icon(ui, title, id_salt, default_open, open_override,
        bar_fill, None, add_contents);
}

/// A [`draw_foundation_group_with_bar`] with `leading_icon` before its title.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_foundation_group_with_bar_and_icon(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    default_open: bool,
    open_override: Option<bool>,
    bar_fill: Color32,
    leading_icon: Option<HeaderIcon>,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_collapsing_header(
            ui,
            title,
            id_salt,
            HeaderStyle {
                default_open,
                open_override,
                bar_fill,
                find_kind: FindTargetKind::Label,
                collapsible: true,
                leading_icon,
            },
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, add_contents);
            },
        );
}

/// Space before a header: 8pt from whatever is above, counting a gap a
/// preceding container already left.
pub(super) fn add_foundation_header_spacing(ui: &mut Ui) {
    // A preceding container may already have left an 8pt gap. Count that
    // space as well as the normal row gap rather than adding them together.
    let existing_gap = (ui.cursor().top() - ui.min_rect().bottom())
        .max(ui.spacing().item_spacing.y);
    ui.add_space((8.0 - existing_gap).max(0.0));
}

pub(super) fn finish_foundation_container_spacing(ui: &mut Ui, rect: egui::Rect) {
    // Advance with an 8pt trailing gap without including it in the container's
    // measured bounds, so the next heading can reuse the same gap.
    let previous_gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.advance_cursor_after_rect(rect);
    ui.spacing_mut().item_spacing.y = previous_gap;
}

pub(in crate::app) const FOUNDATION_CONTAINER_RADIUS: f32 = 5.0;

/// The gap between a container header's chevron and its title: the same
/// as between the chevron and the header's left edge.
pub(in crate::app) const HEADER_TITLE_GAP: f32 = 8.0;

/// The middle of the chevron before a container title painted in `title`: where a test
/// clicks to open or close it, since the title itself is only a label.
#[cfg(test)]
pub(in crate::app) fn header_chevron_center(title: egui::Rect) -> egui::Pos2 {
    egui::pos2(title.left() - HEADER_TITLE_GAP - ICON_BUTTON_SIZE.x / 2.0, title.center().y)
}

pub(super) fn foundation_header_rounding(joined_to_body: bool) -> egui::CornerRadius {
    if joined_to_body {
        egui::CornerRadius {
            nw: (FOUNDATION_CONTAINER_RADIUS) as u8,
            ne: (FOUNDATION_CONTAINER_RADIUS) as u8,
            sw: 0,
            se: 0,
        }
    } else {
        egui::CornerRadius::same((FOUNDATION_CONTAINER_RADIUS) as u8)
    }
}

pub(super) fn foundation_body_rounding() -> egui::CornerRadius {
    egui::CornerRadius {
        nw: 0,
        ne: 0,
        sw: (FOUNDATION_CONTAINER_RADIUS) as u8,
        se: (FOUNDATION_CONTAINER_RADIUS) as u8,
    }
}

pub(super) fn foundation_body_margin() -> egui::Margin {
    egui::Margin { left: 16, right: 16, top: 8, bottom: 8 }
}

/// Draw a full-width modern collapsing header with the same rounded chevron
/// control used by block headers. Keeping this in one helper ensures groups,
/// explanations, and section bars share the same affordance.
/// How a collapsing header looks and starts: what
/// [`draw_foundation_collapsing_header`] takes besides its title, id and
/// contents.
#[derive(Clone, Copy)]
pub(in crate::app) struct HeaderStyle {
    pub(in crate::app) default_open: bool,
    /// `Some(open)` forces the open-state this frame.
    pub(in crate::app) open_override: Option<bool>,
    pub(in crate::app) bar_fill: Color32,
    pub(in crate::app) find_kind: FindTargetKind,
    pub(in crate::app) collapsible: bool,
    pub(in crate::app) leading_icon: Option<HeaderIcon>,
}

/// An icon before a header's title, drawn in the title's colour.
#[derive(Clone, Copy)]
pub(in crate::app) enum HeaderIcon {
    Button(ButtonIcon),
    /// A tag type's icon, its accent drawn in the title's colour too.
    Tag(TagIcon),
}

impl From<ButtonIcon> for HeaderIcon {
    fn from(icon: ButtonIcon) -> Self {
        Self::Button(icon)
    }
}

pub(in crate::app) fn draw_foundation_collapsing_header(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    style: HeaderStyle,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    add_foundation_header_spacing(ui);
    let header = ui.scope(|ui| {
        draw_foundation_collapsing_header_inner(ui, title, id_salt, style, false, None, add_contents)
    });
    if style.find_kind != FindTargetKind::Documentation {
        finish_foundation_container_spacing(ui, header.response.rect);
    }
    header.inner
}

pub(in crate::app) fn draw_foundation_clipped_shader_header(
    ui: &mut Ui, title: &str, id_salt: impl std::hash::Hash + std::fmt::Debug,
    open_override: Option<bool>,
    contents: impl FnOnce(&mut Ui),
) -> bool {
    add_foundation_header_spacing(ui);
    draw_foundation_collapsing_header_inner(ui, title, id_salt, HeaderStyle { default_open: true, open_override, bar_fill: foundation_block_bar(), find_kind: FindTargetKind::Block, collapsible: true, leading_icon: None }, true, None, contents)
}

/// Which part of a [`draw_foundation_box`] its contents draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum BoxPart {
    /// Header controls after the title, moving to a row of their own under
    /// it when the two no longer fit side by side.
    Controls,
    /// Header controls kept at the right end of the title row.
    Trailing,
    /// The box's body.
    Body,
}

/// A collapsible box styled like a tag block, open by default, with header
/// controls beside its title. Whether it is open.
pub(in crate::app) fn draw_foundation_box(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    draw_foundation_box_opened(ui, title, id_salt, None, contents)
}

/// A [`draw_foundation_box`] whose openness is `open` when given, rather
/// than what it was last left as: for a box that stands for state of its
/// own. Returns whether it is open after this pass's clicks.
pub(in crate::app) fn draw_foundation_box_opened(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    open: Option<bool>,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    draw_box(ui, title, id_salt, open, true, contents)
}

/// A [`draw_foundation_box`] that is always open, with no chevron: for a
/// pane's only card, which has nothing to fold away for.
pub(in crate::app) fn draw_foundation_card(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnMut(&mut Ui, BoxPart),
) {
    draw_box(ui, title, id_salt, Some(true), false, contents);
}

fn draw_box(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    open: Option<bool>,
    collapsible: bool,
    contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    let contents = std::cell::RefCell::new(contents);
    add_foundation_header_spacing(ui);
    let header = ui.scope(|ui| {
        draw_foundation_collapsing_header_inner(ui, title, id_salt, HeaderStyle { default_open: open.unwrap_or(true), open_override: open, bar_fill: foundation_block_bar(), find_kind: FindTargetKind::Label, collapsible, leading_icon: None }, false,
            Some(&mut |ui: &mut Ui, part: BoxPart| (contents.borrow_mut())(ui, part)),
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, |ui| {
                        // Across the whole card, however narrow its
                        // contents: the fill stopping where they do left a
                        // band of the card's own colour beside them.
                        ui.set_min_width(ui.available_width());
                        (contents.borrow_mut())(ui, BoxPart::Body)
                    });
            })
    });
    finish_foundation_container_spacing(ui, header.response.rect);
    header.inner
}

/// A [`draw_foundation_box`] titled `title` with a Reset at the right of its
/// header, enabled when `changed`; `contents` draws its other header controls
/// and its body. Whether Reset was pressed.
pub(in crate::app) fn draw_resettable_box(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    changed: bool,
    mut contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    let mut reset = false;
    let tooltip = format!("Reset {title}");
    draw_foundation_box(ui, title, id_salt, |ui, part| {
        if part == BoxPart::Trailing {
            reset = icon_button(ui, ButtonIcon::Reset, &tooltip, changed, foundation_block_text())
                .clicked();
        } else {
            contents(ui, part);
        }
    });
    reset
}

/// A [`draw_foundation_card`] (always open, no chevron) with a Reset at the
/// right of its header, enabled when `changed`. Whether Reset was pressed.
pub(in crate::app) fn draw_resettable_card(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    changed: bool,
    mut contents: impl FnMut(&mut Ui, BoxPart),
) -> bool {
    let mut reset = false;
    let tooltip = format!("Reset {title}");
    draw_foundation_card(ui, title, id_salt, |ui, part| {
        if part == BoxPart::Trailing {
            reset = icon_button(ui, ButtonIcon::Reset, &tooltip, changed, foundation_block_text())
                .clicked();
        } else {
            contents(ui, part);
        }
    });
    reset
}

/// Draws a header's own controls into the part of the header it is given.
pub(super) type HeaderControls<'a> = &'a mut dyn FnMut(&mut Ui, BoxPart);

pub(super) fn draw_foundation_collapsing_header_inner(
    ui: &mut Ui,
    title: &str,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    style: HeaderStyle,
    clip_body: bool,
    header_controls: Option<HeaderControls<'_>>,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    let HeaderStyle { default_open, open_override, bar_fill, find_kind, collapsible, leading_icon } = style;
    let documentation = find_kind == FindTargetKind::Documentation;
    let id = ui.make_persistent_id(("foundation_collapsing_header", id_salt));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    if let Some(open) = open_override {
        state.set_open(open);
    }

    let row_width = ui.available_width();
    let mut header_height = if documentation { 32.0 } else { 40.0 };
    let header_inset = Vec2::new(8.0, (header_height - ICON_BUTTON_SIZE.y) * 0.5);
    // Header controls follow the title, or take rows of their own under it,
    // wrapping between them, once the two no longer fit; trailing controls
    // keep the title row's right end. Their sizes are last frame's, as the
    // row is reserved before they are drawn: the controls' width laid out
    // in one line, and their height when wrapped.
    let sizes_id = id.with("header_control_sizes");
    let (trailing_width, controls_width, wrapped_height) =
        ui.data(|data| data.get_temp::<(f32, f32, f32)>(sizes_id)).unwrap_or_default();
    // A header with no title is a toolbar: its controls start at the left.
    let untitled = title.is_empty();
    let title_width = if untitled {
        0.0
    } else {
        ICON_BUTTON_SIZE.x + HEADER_TITLE_GAP
            + ui.painter().layout_no_wrap(title.to_owned(), bold_font(12.5), foundation_block_text()).size().x
    };
    let inner_width = row_width - 2.0 * header_inset.x;
    let wrapped = header_controls.is_some() && controls_width > 0.0
        && title_width + 16.0 + controls_width + 8.0 + trailing_width > inner_width;
    if wrapped {
        // Each wrapped row of controls a whole header row under the last.
        header_height += wrapped_height.max(ICON_BUTTON_SIZE.y) + HEADER_ROW_GAP;
    }
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_width, header_height), Sense::hover());
    let header_background = ui.painter().add(egui::Shape::Noop);
    // This child paints into the reserved row without advancing the parent
    // cursor. `allocate_new_ui` would advance it to the child's 24pt content
    // boundary, effectively discarding the row's bottom padding.
    let mut title_rect = egui::Rect::from_min_size(row_rect.min + header_inset,
        Vec2::new(inner_width, ICON_BUTTON_SIZE.y));
    if let Some(controls) = header_controls {
        let first_row = title_rect;
        let mut trailing_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("trailing"))
            .max_rect(first_row).layout(egui::Layout::right_to_left(egui::Align::Center)));
        trailing_ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
        controls(&mut trailing_ui, BoxPart::Trailing);
        let trailing = trailing_ui.min_rect().width();
        let trailing_left = first_row.right() - if trailing > 0.0 { trailing + 8.0 } else { 0.0 };
        let controls_rect = if wrapped {
            // One button high: a wrapping layout's first row takes its
            // rect's height and later rows copy it, so each row centres on
            // a button's height and grows the rect as it wraps.
            let top = first_row.bottom() + HEADER_ROW_GAP;
            egui::Rect::from_min_max(egui::pos2(first_row.left(), top),
                egui::pos2(first_row.right(), top + BUTTON_HEIGHT))
        } else if untitled {
            egui::Rect::from_min_max(first_row.min, egui::pos2(trailing_left, first_row.bottom()))
        } else {
            let left = (trailing_left - controls_width).max(first_row.left() + title_width + 16.0);
            egui::Rect::from_min_max(egui::pos2(left.min(trailing_left), first_row.top()),
                egui::pos2(trailing_left, first_row.bottom()))
        };
        let mut controls_ui = ui.new_child(egui::UiBuilder::new().id_salt(id.with("controls"))
            .max_rect(controls_rect)
            // Centred, so a button's label sits mid-button: egui lines a
            // button's label up as its row does.
            .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(wrapped)));
        controls_ui.spacing_mut().item_spacing = Vec2::new(4.0, HEADER_ROW_GAP);
        controls(&mut controls_ui, BoxPart::Controls);
        let drawn = controls_ui.min_rect();
        // A wrapped layout's width is not its one-line width: keep that.
        let measured = if wrapped {
            (trailing, controls_width, drawn.height())
        } else {
            (trailing, drawn.width(), wrapped_height)
        };
        let moved = |a: f32, b: f32| (a - b).abs() > 0.5;
        if moved(measured.0, trailing_width) || moved(measured.1, controls_width)
            || moved(measured.2, wrapped_height)
        {
            ui.data_mut(|data| data.insert_temp(sizes_id, measured));
            ui.ctx().request_repaint();
        }
        title_rect.max.x = if wrapped { trailing_left } else { controls_rect.left() - 8.0 }
            .max(title_rect.left());
    }
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(title_rect));
    header_ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
    header_ui.horizontal_centered(|ui| {
        if collapsible {
            let toggle = if documentation {
                ui.scope(|ui| {
                    ui.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
                    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
                    foundation_header_toggle_cell(ui, state.is_open(), true)
                }).inner
            } else {
                foundation_header_toggle_cell(ui, state.is_open(), true)
            };
            if toggle.clicked() {
                state.toggle(ui);
            }
            ui.add_space(HEADER_TITLE_GAP - ui.spacing().item_spacing.x);
        }
        if let Some(icon) = leading_icon {
            let (icon_rect, _) =
                ui.allocate_exact_size(Vec2::splat(BUTTON_ICON_SIZE), Sense::hover());
            match icon {
                HeaderIcon::Button(icon) => {
                    paint_button_icon_at(ui, icon, icon_rect, foundation_block_text());
                }
                HeaderIcon::Tag(icon) => {
                    tag_icon_image_in(ui.ctx(), icon, BUTTON_ICON_SIZE, foundation_block_text())
                        .paint_at(ui, icon_rect);
                }
            }
        }
        // The title is a label only: the chevron opens and closes the
        // container, and the text can't be selected.
        if findable_text_has_match(ui, title, find_kind) {
            let (label_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width().max(80.0), 20.0),
                Sense::hover(),
            );
            paint_findable_text(
                ui,
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                title,
                bold_font(12.5),
                foundation_block_text(),
                find_kind,
            );
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .color(foundation_block_text())
                        .font(bold_font(12.5)),
                )
                .selectable(false)
                .sense(Sense::hover()),
            );
        }
    });
    state.store(ui.ctx());
    // A header that cannot fold shows its body only when held open (a
    // pane's only card); a shader section header has none.
    let open = if collapsible { state.is_open() } else { open_override == Some(true) && state.is_open() };
    let layer = ui.layer_id();
    let body_start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let body_response = if open {
        // Join the body to the heading; text padding belongs inside the body.
        ui.add_space(-ui.spacing().item_spacing.y);
        state.show_body_unindented(ui, add_contents)
    } else {
        None
    };
    let joined_to_body = body_response.is_some();
    ui.painter().set(
        header_background,
        egui::Shape::rect_filled(
            row_rect,
            foundation_header_rounding(joined_to_body),
            if documentation { Color32::TRANSPARENT } else { bar_fill },
        ),
    );
    if !documentation {
        paint_header_row_lines(ui, row_rect, joined_to_body);
    }
    let container_rect = body_response.map_or(row_rect, |body| {
        egui::Rect::from_min_max(
            row_rect.min,
            egui::pos2(row_rect.max.x, body.response.rect.max.y),
        )
    });
    if clip_body && joined_to_body {
        let body = egui::Rect::from_min_max(
            egui::pos2(container_rect.left() + 1.0, row_rect.bottom()),
            container_rect.right_bottom() - Vec2::new(1.0, 1.0),
        );
        let outline = rounded_shader_body_outline(body, 4.0);
        ui.ctx().graphics_mut(|g| {
            let paints = g.entry(layer);
            let end = paints.next_idx();
            for index in body_start.0..end.0 {
                paints.mutate_shape(egui::layers::ShapeIdx(index), |paint| {
                    paint.clip_rect = paint.clip_rect.intersect(body);
                    match &paint.shape {
                        // Only trim square row backgrounds to the section outline.
                        // Rebuilding a rounded control as a polygon loses its corners.
                        egui::Shape::Rect(rect) if rect.stroke.width == 0.0
                            && rect.corner_radius == egui::CornerRadius::ZERO
                            && rect.rect.bottom() >= body.bottom() - 4.0
                            && (rect.rect.left() < body.left() + 4.0 || rect.rect.right() > body.right() - 4.0) => {
                                let polygon = clip_shader_polygon_to_outline(
                                    vec![rect.rect.left_top(), rect.rect.right_top(), rect.rect.right_bottom(), rect.rect.left_bottom()], &outline,
                                );
                                paint.shape = if polygon.len() >= 3 { egui::Shape::convex_polygon(polygon, rect.fill, Stroke::NONE) }
                                    else { egui::Shape::Noop };
                            }
                        egui::Shape::LineSegment { points, .. }
                            if points.iter().all(|p| p.y > body.bottom() - 0.1) => paint.shape = egui::Shape::Noop,
                        _ => {}
                    }
                });
            }
        });
    }
    if documentation {
        ui.painter().hline(row_rect.x_range(), row_rect.bottom(),
            Stroke::new(1.0, foundation_block_edge()));
    } else {
        ui.painter().rect_stroke(
            container_rect,
            FOUNDATION_CONTAINER_RADIUS,
            Stroke::new(1.0_f32, foundation_block_edge()),
            if clip_body { egui::StrokeKind::Inside } else { egui::StrokeKind::Middle },
        );
    }
    open
}

pub(super) fn rounded_shader_body_outline(rect: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    let radius = radius.min(rect.width() / 2.0).min(rect.height().max(0.0) / 2.0);
    let mut points = vec![rect.left_top(), rect.right_top()];
    for (center, start) in [
        (rect.right_bottom() - Vec2::splat(radius), 0.0),
        (rect.left_bottom() + Vec2::new(radius, -radius), std::f32::consts::FRAC_PI_2),
    ] {
        for step in 0..=8 {
            let angle = start + step as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
            points.push(center + Vec2::new(angle.cos(), angle.sin()) * radius);
        }
    }
    points
}

pub(super) fn clip_shader_polygon_to_outline(mut polygon: Vec<egui::Pos2>, outline: &[egui::Pos2]) -> Vec<egui::Pos2> {
    for index in 0..outline.len() {
        let a = outline[index];
        let edge = outline[(index + 1) % outline.len()] - a;
        let distance = |point: egui::Pos2| { let d = point - a; edge.x * d.y - edge.y * d.x };
        let input = std::mem::take(&mut polygon);
        if input.is_empty() { break; }
        let mut previous = *input.last().unwrap();
        let mut previous_distance = distance(previous);
        for point in input {
            let current_distance = distance(point);
            if (current_distance >= 0.0) != (previous_distance >= 0.0) {
                let t = previous_distance / (previous_distance - current_distance);
                polygon.push(previous + (point - previous) * t);
            }
            if current_distance >= 0.0 { polygon.push(point); }
            previous = point; previous_distance = current_distance;
        }
    }
    polygon
}

pub(in crate::app) fn foundation_header_toggle_cell(
    ui: &mut Ui,
    open: bool,
    enabled: bool,
) -> egui::Response {
    let icon = if open {
        ButtonIcon::Opened
    } else {
        ButtonIcon::Closed
    };
    icon_button(
        ui,
        icon,
        if open { "Collapse" } else { "Expand" },
        enabled,
        foundation_block_text(),
    )
}

pub(in crate::app) fn foundation_selected_width(row_width: f32) -> f32 {
    (row_width - 190.0 - 24.0 * 3.0 - 54.0 * 4.0 - 92.0 - 32.0).clamp(120.0, 420.0)
}

/// A header icon button showing `tooltip`; reports whether it was clicked.
pub(in crate::app) fn foundation_header_button_clicked(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    enabled: bool,
) -> bool {
    foundation_header_button_clicked_hint(ui, icon, tooltip, enabled, None)
}

/// A block header's previous (`ButtonIcon::Left`) or next (`ButtonIcon::Right`)
/// element stepper.
pub(in crate::app) fn foundation_header_stepper_clicked(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    enabled: bool,
) -> bool {
    icon_button(ui, icon, tooltip, enabled, text_dark()).clicked()
}

/// Like [`foundation_header_button_clicked`] but shows `disabled_hint` as a
/// hover tooltip while the button is disabled (e.g. block at capacity).
pub(in crate::app) fn foundation_header_button_clicked_hint(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    enabled: bool,
    disabled_hint: Option<&str>,
) -> bool {
    let response = icon_button(ui, icon, tooltip, enabled, text_dark());
    match disabled_hint {
        Some(hint) if !enabled => response.on_disabled_hover_text(hint).clicked(),
        _ => response.clicked(),
    }
}

pub(in crate::app) fn draw_foundation_bar(
    ui: &mut Ui,
    title: &str,
    depth: usize,
    default_open: bool,
    add_contents: impl FnOnce(&mut Ui),
) {
    draw_foundation_collapsing_header(
            ui,
            title,
            ("foundation_bar", &title, depth),
            HeaderStyle {
                default_open,
                open_override: None,
                bar_fill: foundation_section_bar(),
                find_kind: FindTargetKind::Label,
                collapsible: true,
                leading_icon: None,
            },
            |ui| {
                Frame::NONE
                    .fill(foundation_group_bg())
                    .corner_radius(foundation_body_rounding())
                    .inner_margin(foundation_body_margin())
                    .show(ui, add_contents);
            },
        );
}
