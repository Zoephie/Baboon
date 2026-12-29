//! A page split into a main card and a sidebar along its right edge, the
//! sidebar as wide as its left edge was last dragged, as Blender docks its
//! editors. The model preview and the bitmap preview both lay out this way.

use eframe::egui;
use eframe::egui::{Rect, Sense, Ui};

use super::style::foundation_group_edge;

/// How wide a sidebar may be, and what it leaves the main card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct SidebarLimits {
    /// The narrowest the sidebar is dragged to.
    pub(in crate::app) min: f32,
    /// The widest it is dragged to.
    pub(in crate::app) max: f32,
    /// The narrowest the main card is squeezed to.
    pub(in crate::app) min_main: f32,
    /// The gap between the two, which is the handle that drags the width.
    pub(in crate::app) gap: f32,
}

/// Where the main card, the handle and the sidebar go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct SidebarSplit {
    pub(in crate::app) main: Rect,
    pub(in crate::app) handle: Rect,
    pub(in crate::app) sidebar: Rect,
}

/// The sidebar's width for a page `page_width` wide: as asked, but never
/// narrower than its least, nor so wide the main card goes below its own.
/// A page too narrow for both minimums gives the sidebar what is left after
/// the handle, and the main card collapses to nothing rather than starting
/// left of the page.
pub(in crate::app) fn clamp_sidebar_width(width: f32, page_width: f32, limits: SidebarLimits) -> f32 {
    let widest = (page_width - limits.min_main - limits.gap).min(limits.max);
    let width = if width.is_finite() { width } else { limits.min };
    let room = (page_width - limits.gap).max(0.0);
    width.min(widest).max(limits.min).min(room)
}

/// Splits `area` into the main card, the handle and a sidebar `width` wide.
pub(in crate::app) fn split_sidebar(area: Rect, width: f32, limits: SidebarLimits) -> SidebarSplit {
    let width = clamp_sidebar_width(width, area.width(), limits);
    let sidebar = Rect::from_min_max(egui::pos2(area.right() - width, area.top()), area.max);
    let handle = Rect::from_min_max(
        egui::pos2(sidebar.left() - limits.gap, area.top()),
        egui::pos2(sidebar.left(), area.bottom()),
    );
    let main = Rect::from_min_max(area.min, egui::pos2(handle.left().max(area.left()), area.bottom()));
    SidebarSplit {
        main,
        handle,
        sidebar,
    }
}

/// Splits `area` into a sidebar `width` wide along its left edge, the
/// handle, and the main card: [`split_sidebar`] mirrored, as a layers pane
/// sits left of the canvas.
pub(in crate::app) fn split_left_sidebar(area: Rect, width: f32, limits: SidebarLimits) -> SidebarSplit {
    let width = clamp_sidebar_width(width, area.width(), limits);
    let sidebar = Rect::from_min_max(area.min, egui::pos2(area.left() + width, area.bottom()));
    let handle = Rect::from_min_max(
        egui::pos2(sidebar.right(), area.top()),
        egui::pos2(sidebar.right() + limits.gap, area.bottom()),
    );
    let main = Rect::from_min_max(egui::pos2(handle.right().min(area.right()), area.top()), area.max);
    SidebarSplit {
        main,
        handle,
        sidebar,
    }
}

/// The sidebar's inner edge: dragging it widens or narrows the sidebar, and
/// the main card takes what is left.
pub(in crate::app) fn draw_sidebar_resize_handle(
    ui: &mut Ui,
    split: &SidebarSplit,
    page_width: f32,
    width: &mut f32,
    limits: SidebarLimits,
    id_salt: &str,
) {
    let response = ui.interact(split.handle, ui.scope_id().with(id_salt), Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        let x = split.handle.center().x;
        ui.painter().line_segment(
            [
                egui::pos2(x, split.handle.top() + 4.0),
                egui::pos2(x, split.handle.bottom() - 4.0),
            ],
            egui::Stroke::new(2.0, foundation_group_edge()),
        );
    }
    if response.dragged() {
        // From the width the sidebar is drawn at, so dragging back from a
        // clamp moves it at once.
        let shown = split.sidebar.width();
        // A sidebar on the left grows as its edge moves right.
        let toward = if split.sidebar.left() < split.main.left() { 1.0 } else { -1.0 };
        *width = clamp_sidebar_width(shown + toward * response.drag_delta().x, page_width, limits);
    }
}

/// Draws `contents` inside `rect`, which the page has already allocated.
pub(in crate::app) fn in_rect<R>(
    ui: &mut Ui,
    rect: Rect,
    salt: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    contents(&mut child)
}

/// The room a sidebar's cards leave at their right: the scroll bar at its
/// widest, and its margin from the cards.
pub(in crate::app) fn sidebar_scroll_gutter(ui: &Ui) -> f32 {
    let scroll = ui.spacing().scroll;
    (scroll.bar_width + scroll.bar_inner_margin).ceil()
}

/// The strip of tabs down a sidebar's left.
pub(in crate::app) const TAB_RAIL_WIDTH: f32 = 34.0;
/// A tab in the strip: as wide as the strip less its inset at the left,
/// and this tall.
const TAB_RAIL_TAB: f32 = 30.0;
/// The room left of each tab, and between tabs.
const TAB_RAIL_INSET: f32 = 4.0;
/// What the strip's fold button and the line below it take.
const FOLD_BUTTON_HEIGHT: f32 = TAB_RAIL_TAB + 2.0 * TAB_RAIL_INSET + 1.0;

/// What a tab's button shows.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum RailIcon {
    Button(super::ButtonIcon),
    /// A tag type's icon, by its group tag (as Reach names it).
    Tag([u8; 4]),
}

/// One of a sidebar's tabs: what it picks, its icon and its name.
pub(in crate::app) struct RailTab<T> {
    pub(in crate::app) tab: T,
    pub(in crate::app) icon: RailIcon,
    pub(in crate::app) name: &'static str,
}

/// Which edge of its pane a strip runs down: the one toward the picture,
/// so a left column's is on its right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum RailEdge {
    Left,
    Right,
}

/// The strip down `edge` of `pane`, inside its border.
fn rail_rect(pane: Rect, edge: RailEdge) -> Rect {
    let x = match edge {
        RailEdge::Left => pane.left(),
        RailEdge::Right => pane.right() - TAB_RAIL_WIDTH,
    };
    Rect::from_min_size(egui::pos2(x, pane.top()), egui::vec2(TAB_RAIL_WIDTH, pane.height())).shrink(0.5)
}

/// A tab's button `y` down `rail`: inset from the pane's border, and
/// reaching half a pixel past the strip's edge, to meet the content.
fn rail_slot(rail: Rect, edge: RailEdge, y: f32) -> Rect {
    let (left, right) = match edge {
        RailEdge::Left => (rail.left() + TAB_RAIL_INSET, rail.right() + 0.5),
        RailEdge::Right => (rail.left() - 0.5, rail.right() - TAB_RAIL_INSET),
    };
    Rect::from_min_max(egui::pos2(left, y), egui::pos2(right, y + TAB_RAIL_TAB))
}

/// Where [`draw_pane_rail`] draws the `index`th tab of a pane in `pane`:
/// under its fold button and the line below it, if it has them.
pub(in crate::app) fn pane_rail_tab_rect(pane: Rect, index: usize, fold_button: bool, edge: RailEdge) -> Rect {
    let rail = rail_rect(pane, edge);
    let first = rail.top() + TAB_RAIL_INSET + if fold_button { FOLD_BUTTON_HEIGHT } else { 0.0 };
    rail_slot(rail, edge, first + index as f32 * (TAB_RAIL_TAB + TAB_RAIL_INSET))
}

/// How tall a strip of `tabs` tabs is.
pub(in crate::app) fn pane_rail_tabs_height(tabs: usize, fold_button: bool) -> f32 {
    1.0 + TAB_RAIL_INSET + if fold_button { FOLD_BUTTON_HEIGHT } else { 0.0 } + tabs as f32 * (TAB_RAIL_TAB + TAB_RAIL_INSET)
}

/// What a tabbed sidebar in `sidebar` leaves its tab: inside the border,
/// beside its strip down `edge`.
pub(in crate::app) fn tab_content_rect_at(sidebar: Rect, edge: RailEdge) -> Rect {
    let inside = Rect::from_min_max(sidebar.min + egui::vec2(1.0, 1.0), sidebar.max - egui::vec2(1.0, 1.0));
    match edge {
        RailEdge::Left => inside.with_min_x(sidebar.left() + TAB_RAIL_WIDTH),
        RailEdge::Right => inside.with_max_x(sidebar.right() - TAB_RAIL_WIDTH),
    }
}

/// One pane's frame in `sidebar`, its tab strip down `edge` (a tab per
/// section, under the button that folds the pane's column to its strips
/// and opens it again, when it has `fold_icon`), and what is left for the
/// tab shown: none while folded. Folded, a tab's button slides that tab out
/// over the view instead, as `flyout` (a second click puts it away), and
/// the fold button puts it away too. The pane reads as one
/// bordered box: the strip is recessed in the navigation pane's colour,
/// and the picked tab takes the page's, open to the content beside it, as
/// a page's tab is to its page.
pub(in crate::app) fn draw_pane_rail<T: Copy + PartialEq>(
    ui: &mut Ui,
    sidebar: Rect,
    id_salt: &str,
    tabs: &[RailTab<T>],
    rail: RailState<'_, T>,
    fold_icon: Option<super::ButtonIcon>,
    edge: RailEdge,
) -> Option<Rect> {
    let RailState { current, folded, flyout } = rail;
    let open = !*folded;
    let radius = crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS;
    let edge_stroke = egui::Stroke::new(1.0, foundation_group_edge());
    let painter = ui.painter();
    let frame = if open { sidebar } else { rail_rect(sidebar, edge).expand(0.5) };
    let rail = rail_rect(frame, edge);
    let rail_corners = match (open, edge) {
        (false, _) => egui::CornerRadius::same(radius as u8),
        (true, RailEdge::Left) => egui::CornerRadius { nw: radius as u8, sw: radius as u8, ..Default::default() },
        (true, RailEdge::Right) => egui::CornerRadius { ne: radius as u8, se: radius as u8, ..Default::default() },
    };
    painter.rect_filled(rail, rail_corners, super::left_panel());
    let mut y = rail.top() + TAB_RAIL_INSET;
    if let Some(icon) = fold_icon {
        let tip = if *folded { "Show the sidebar" } else { "Hide the sidebar" };
        if rail_button(ui, rail_slot(rail, edge, y), (id_salt, "fold"), RailIcon::Button(icon), tip, Picked::No, edge).clicked() {
            *folded = !*folded;
            *flyout = None;
        }
        ui.painter().hline(rail.left() + 6.0..=rail.right() - 6.0, y + TAB_RAIL_TAB + TAB_RAIL_INSET, edge_stroke);
        y += FOLD_BUTTON_HEIGHT;
    }
    let mut joined = None;
    for tab in tabs {
        let picked = match open {
            true if *current == tab.tab => Picked::Joined,
            false if *flyout == Some(tab.tab) => Picked::Apart,
            _ => Picked::No,
        };
        let rect = rail_slot(rail, edge, y);
        if picked == Picked::Joined {
            joined = Some(rect.y_range());
        }
        if rail_button(ui, rect, (id_salt, tab.name), tab.icon, tab.name, picked, edge).clicked() {
            if *folded {
                *flyout = (*flyout != Some(tab.tab)).then_some(tab.tab);
                *current = tab.tab;
            } else {
                *current = tab.tab;
            }
        }
        y += TAB_RAIL_TAB + TAB_RAIL_INSET;
    }
    // The border round the whole sidebar, and the strip's own edge beside
    // the content, open where the picked tab meets it.
    let painter = ui.painter();
    painter.rect_stroke(frame.shrink(0.5), radius, edge_stroke, egui::StrokeKind::Middle);
    if open {
        let x = match edge {
            RailEdge::Left => rail.right(),
            RailEdge::Right => rail.left(),
        };
        match joined {
            Some(span) => {
                painter.vline(x, rail.top()..=span.min, edge_stroke);
                painter.vline(x, span.max..=rail.bottom(), edge_stroke);
            }
            None => {
                painter.vline(x, rail.y_range(), edge_stroke);
            }
        }
    }
    open.then(|| tab_content_rect_at(sidebar, edge))
}

/// What a pane's strip shows and changes: the tab picked, whether its
/// column is folded, and the tab slid out over the view while it is.
pub(in crate::app) struct RailState<'a, T> {
    pub(in crate::app) current: &'a mut T,
    pub(in crate::app) folded: &'a mut bool,
    pub(in crate::app) flyout: &'a mut Option<T>,
}

/// Where the strip's button called `tip` was last drawn, for a test to
/// press it.
#[cfg(test)]
pub(in crate::app) fn rail_button_id(tip: &str) -> egui::Id {
    egui::Id::unique(("rail_button", tip))
}

/// A tab's button: its icon, filled with the page's colour and outlined
/// on three sides while `picked`, lit while hovered. Its strip runs down
/// its pane's `edge`.
fn rail_button(
    ui: &mut Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: RailIcon,
    tip: &str,
    picked: Picked,
    edge: RailEdge,
) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click()).on_hover_text(tip);
    // Icons paint no text for a test to find them by.
    #[cfg(test)]
    ui.ctx().data_mut(|data| data.insert_temp(rail_button_id(tip), rect));
    let radius = crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS as u8;
    let painter = ui.painter();
    // Centred in the strip, on whole pixels, so its edges sit as far from
    // the strip's on both sides: the button reaches half a pixel past the
    // strip, to meet the content when joined.
    let ppp = ui.ctx().pixels_per_point();
    let (from, to) = match edge {
        RailEdge::Left => (rect.left(), rect.right() - 0.5 - TAB_RAIL_INSET),
        RailEdge::Right => (rect.left() + 0.5 + TAB_RAIL_INSET, rect.right()),
    };
    let square = Rect::from_x_y_ranges((from * ppp).ceil() / ppp..=(to * ppp).floor() / ppp, rect.y_range());
    if picked == Picked::Apart {
        // Picked on a folded strip: a square of its own, not joined to a page.
        painter.rect(square, f32::from(radius) - 1.0, super::tag_tab_active(), egui::Stroke::new(1.0, foundation_group_edge()), egui::StrokeKind::Inside);
    } else if picked == Picked::Joined {
        // Round at its two outer corners, open toward the content.
        let corners = match edge {
            RailEdge::Left => egui::CornerRadius { nw: radius, sw: radius, ..Default::default() },
            RailEdge::Right => egui::CornerRadius { ne: radius, se: radius, ..Default::default() },
        };
        painter.rect_filled(rect, corners, super::tag_tab_active());
        // Its top, outer and bottom edges, as a page's tab has: traced for
        // a strip down the left, and mirrored in the button for one down
        // the right.
        let stroke = egui::Stroke::new(1.0, foundation_group_edge());
        let shape = rect.shrink(0.5);
        // Each rounded corner a quarter circle traced in short steps.
        let r = f32::from(radius);
        let arc = |center: egui::Pos2, from: f32| {
            (0..=8).map(move |step| {
                let angle = (from + 90.0 * step as f32 / 8.0).to_radians();
                center + r * egui::vec2(angle.cos(), angle.sin())
            })
        };
        let mirror = |point: egui::Pos2| match edge {
            RailEdge::Left => point,
            RailEdge::Right => egui::pos2(rect.left() + rect.right() - point.x, point.y),
        };
        let points: Vec<egui::Pos2> = std::iter::once(egui::pos2(rect.right(), shape.top()))
            // Top to left, then left to bottom (angles clockwise on screen).
            .chain(arc(egui::pos2(shape.left() + r, shape.top() + r), 180.0).rev())
            .chain(arc(egui::pos2(shape.left() + r, shape.bottom() - r), 90.0).rev())
            .chain(std::iter::once(egui::pos2(rect.right(), shape.bottom())))
            .map(mirror)
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    } else if response.hovered() && ui.is_enabled() {
        painter.rect_filled(square, f32::from(radius) - 1.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    // Centred in the strip, picked or not, so the icon never shifts.
    let glyph = Rect::from_center_size(square.center(), egui::Vec2::splat(16.0));
    paint_rail_icon(ui, icon, glyph);
    response
}

/// How a strip's button shows it is picked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Picked {
    No,
    /// Joined to the page beside it, as a page's tab is.
    Joined,
    /// A square of its own: on a folded strip, its tab slid out apart.
    Apart,
}

/// A tab's icon, in `glyph`.
pub(in crate::app) fn paint_rail_icon(ui: &Ui, icon: RailIcon, glyph: Rect) {
    match icon {
        RailIcon::Button(icon) => super::paint_button_icon_at(ui, icon, glyph, super::text_dark()),
        RailIcon::Tag(group) => super::tag_icons::paint_tag_icon_at(
            ui,
            Some(u32::from_be_bytes(group)),
            Some(crate::core::game::GameId::HaloReach),
            glyph,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: SidebarLimits = SidebarLimits {
        min: 240.0,
        max: 1200.0,
        min_main: 320.0,
        gap: 8.0,
    };

    #[test]
    fn the_sidebar_keeps_its_width_between_its_limits() {
        assert_eq!(clamp_sidebar_width(400.0, 1600.0, LIMITS), 400.0);
        assert_eq!(clamp_sidebar_width(100.0, 1600.0, LIMITS), 240.0);
        assert_eq!(clamp_sidebar_width(f32::NAN, 1600.0, LIMITS), 240.0);
        // The main card keeps its 320 and the gap: 1000 - 328.
        assert_eq!(clamp_sidebar_width(900.0, 1000.0, LIMITS), 672.0);
        assert_eq!(clamp_sidebar_width(5000.0, 4000.0, LIMITS), 1200.0);
    }

    #[test]
    fn the_split_lays_main_handle_and_sidebar_side_by_side() {
        let area = Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(1010.0, 520.0));
        let split = split_sidebar(area, 300.0, LIMITS);
        assert_eq!(split.sidebar, Rect::from_min_max(egui::pos2(710.0, 20.0), egui::pos2(1010.0, 520.0)));
        assert_eq!(split.handle, Rect::from_min_max(egui::pos2(702.0, 20.0), egui::pos2(710.0, 520.0)));
        assert_eq!(split.main, Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(702.0, 520.0)));
    }

    #[test]
    fn a_page_too_narrow_for_both_minimums_collapses_the_main_card_inside_the_page() {
        assert_eq!(clamp_sidebar_width(400.0, 100.0, LIMITS), 92.0);
        let area = Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 520.0));
        let split = split_sidebar(area, 400.0, LIMITS);
        assert_eq!(split.sidebar, Rect::from_min_max(egui::pos2(18.0, 20.0), egui::pos2(110.0, 520.0)));
        assert_eq!(split.handle, Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(18.0, 520.0)));
        assert_eq!(split.main.width(), 0.0);
        assert!(split.main.left() >= area.left());
    }
}
