//! Painting the tab strips: a tab joined to its page, the page outline, the
//! grips between split kits, and the wheel that scrolls a tab bar.

use super::*;

/// A tab connected to the surface below it: round above, open along the bottom.
pub(in crate::app) fn paint_connected_tab(ui: &Ui, rect: egui::Rect, fill: Color32, active: bool, focused: bool) {
    let corners = egui::CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 };
    // Cover the bar's baseline with an opaque area, rather than an
    // antialiased stroke laid over another stroke at a fractional pixel.
    let filled = if active { rect.with_max_y(rect.bottom() + 1.0) } else { rect };
    ui.painter().rect_filled(filled, corners, fill);
    if active {
        // An open outline has no bottom edge to bleed through the page join.
        let r = rect.shrink(0.5);
        let radius = 3.5;
        let mut points = vec![r.left_bottom(), egui::pos2(r.left(), r.top() + radius)];
        for (center, start) in [
            (egui::pos2(r.left() + radius, r.top() + radius), std::f32::consts::PI),
            (egui::pos2(r.right() - radius, r.top() + radius), 1.5 * std::f32::consts::PI),
        ] {
            for step in 0..=6 {
                let angle = start + step as f32 * std::f32::consts::FRAC_PI_2 / 6.0;
                points.push(center + egui::vec2(angle.cos(), angle.sin()) * radius);
            }
        }
        points.push(r.right_bottom());
        let border = if focused { focused_tab_border() } else { grid_line() };
        ui.painter().add(egui::Shape::line(points, Stroke::new(1.0, border)));
    }
}

/// Leave the active tab's opening out of the page outline entirely.
pub(in crate::app) fn paint_page_outline(
    ui: &Ui, rect: egui::Rect, corners: egui::CornerRadius, tab: Option<&egui::Rect>, focused: bool,
) {
    let stroke = Stroke::new(1.0, if focused { focused_tab_border() } else { grid_line() });
    let Some(tab) = tab else {
        ui.painter().rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside);
        return;
    };
    let opening = egui::Rect::from_min_max(
        egui::pos2((tab.left() + 1.0).max(rect.left()), rect.top() - 2.0),
        egui::pos2((tab.right() - 1.0).min(rect.right()), rect.top() + 2.0),
    );
    for clip in page_outline_clips(rect, opening) {
        ui.painter().with_clip_rect(ui.clip_rect().intersect(clip.expand(0.01)))
            .rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside);
    }
}

/// Where [`paint_page_outline`] strokes the page round a tab's `opening`:
/// everything below it, and the strips of the top band either side of it.
/// The three do not overlap, so no stretch of the outline is stroked twice;
/// with a translucent theme border a doubled stretch would blend darker.
pub(in crate::app) fn page_outline_clips(rect: egui::Rect, opening: egui::Rect) -> [egui::Rect; 3] {
    [
        rect.with_min_y(opening.bottom()),
        rect.with_max_x(opening.left()).with_max_y(opening.bottom()),
        rect.with_min_x(opening.right()).with_max_y(opening.bottom()),
    ]
}

/// The tile library owns resizing; this grip only advertises the same handle.
pub(in crate::app) fn paint_kit_split_grips(ui: &Ui, tree: &egui_tiles::Tree<KitId>) {
    let root_top = tree.root().and_then(|id| tree.tiles.rect(id)).map(|rect| rect.top());
    let toolbar_bottom = window_work_area(ui.ctx()).top();
    for (id, tile) in tree.tiles.iter() {
        let egui_tiles::Tile::Container(egui_tiles::Container::Linear(linear)) = tile else { continue };
        let Some(parent) = tree.tiles.rect(*id) else { continue };
        let rects = linear.children.iter().filter_map(|id| tree.tiles.rect(*id)).collect::<Vec<_>>();
        for pair in rects.windows(2) {
            let horizontal = linear.dir == egui_tiles::LinearDir::Horizontal;
            let center = if horizontal {
                egui::pos2((pair[0].right() + pair[1].left()) * 0.5, pair[0].center().y)
            } else {
                egui::pos2(pair[0].center().x, (pair[0].bottom() + pair[1].top()) * 0.5)
            };
            let size = if horizontal { egui::vec2(4.0, 96.0) } else { egui::vec2(96.0, 4.0) };
            // Match the tile library's full-length resize target, rather than
            // requiring the pointer to be directly over the visible grip.
            let hit_size = if horizontal {
                egui::vec2(2.0 * ui.style().interaction.resize_grab_radius_side, parent.height())
            } else {
                egui::vec2(parent.width(), 2.0 * ui.style().interaction.resize_grab_radius_side)
            };
            let hovered = ui.rect_contains_pointer(egui::Rect::from_center_size(center, hit_size));
            if horizontal && root_top.is_some_and(|top| (parent.top() - top).abs() < 0.5)
                && toolbar_bottom < parent.top()
            {
                // The workspace's top inset gives its tabs breathing room;
                // carry top-row split dividers through that inset to the toolbar.
                let mut painter = ui.painter().clone();
                painter.set_clip_rect(ui.clip_rect().with_min_y(toolbar_bottom)
                    .intersect(ui.ctx().content_rect()));
                let divider_color = if hovered && ui.input(|input| input.pointer.primary_down()) {
                    text_dark()
                } else if hovered { subtle_dark() } else { grid_line() };
                painter.vline(center.x, toolbar_bottom..=parent.top(), Stroke::new(2.0, divider_color));
            }
            let color = if hovered {
                text_strong()
            } else { subtle_dark() };
            ui.painter().rect_filled(egui::Rect::from_center_size(center, size), 2.0, color);
        }
    }
}

/// Mouse wheel over a tile tab bar scrolls it sideways.
///
/// `egui_tiles` keeps a per-bar scroll offset and shows arrow buttons when the
/// tabs overflow, but the bar itself ignores the wheel. Vertical wheel motion
/// maps onto the horizontal offset (up = left, down = right, matching how
/// browsers treat their tab strips), and sideways wheel/touchpad motion passes
/// through directly. Called from `top_bar_right_ui`, which runs before the bar
/// clamps the offset to the content, so no clamping is needed here.
pub(in crate::app) fn wheel_scroll_tab_bar(ui: &Ui, scroll_offset: &mut f32) {
    if !ui.rect_contains_pointer(ui.max_rect()) {
        return;
    }
    let delta = ui.input(|input| input.smooth_scroll_delta);
    *scroll_offset -= delta.x + delta.y;
}
