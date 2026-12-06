//! The Before | Diff | After comparison view shared by Git Review's Compare
//! pane and the Compare Tags window.
//!
//! It reads like the field editor: block headings and entry rows span the
//! width, and each changed field is its label over two value boxes, so both
//! sides of every change line up and the view fits a narrow pane. Added and
//! removed entries are one row each, opened to show what they hold.

use super::*;
use std::cmp::Ordering;

/// The Diff column's width: `−0.25` or `↑ 2` fits.
const DIFF_WIDTH: f32 = 64.0;
const SIDE_PAD: f32 = 10.0;
const HEADER_HEIGHT: f32 = 28.0;
const GROUP_HEIGHT: f32 = 28.0;
const ENTRY_HEIGHT: f32 = 26.0;
const FIELD_HEIGHT: f32 = 56.0;
const BOX_HEIGHT: f32 = 24.0;
const VALUE_FONT: f32 = 13.0;
const ENTRY_FONT: f32 = 12.0;

/// One drawn row.
enum Row<'a> {
    /// A heading, always across the width from the left. Inside an
    /// entry it is named after the headings above it too
    /// (`variants › permutations`).
    Group {
        group: &'a DiffGroup,
        label: &'a str,
    },
    Entry {
        entry: &'a DiffEntry,
        side: Option<DiffSide>,
        /// An added or removed entry that opens and closes, and whether it
        /// is open.
        toggle: Option<bool>,
        /// Opens by itself, being alone in its block.
        lone: bool,
    },
    Field {
        field: &'a DiffField,
    },
}

impl Row<'_> {
    fn height(&self) -> f32 {
        match self {
            Row::Group { .. } => GROUP_HEIGHT,
            Row::Entry { .. } => ENTRY_HEIGHT,
            Row::Field { field } => field_height(field),
        }
    }
}

/// A field's row: its label over a value box, or over one line per flag.
fn field_height(field: &DiffField) -> f32 {
    if field.flags.is_empty() {
        FIELD_HEIGHT
    } else {
        // The label, the editor's flag panel and a gap below it.
        30.0 + crate::app::editor::fields::flag_panel_height(field.flags.len(), false) + 6.0
    }
}

/// One shown row, as the layout keeps it: where its node sits in the tree (a
/// child index per level) and what the walk decided about it. A group's label
/// (`variants › permutations`) is built here, once, not on every frame.
#[derive(Clone)]
struct RowRef {
    path: Box<[u32]>,
    side: Option<DiffSide>,
    toggle: Option<bool>,
    lone: bool,
    label: Option<std::sync::Arc<str>>,
}

/// The node `path` leads to from `nodes`.
fn node_at<'a>(nodes: &'a [DiffNode], path: &[u32]) -> Option<&'a DiffNode> {
    let (&first, rest) = path.split_first()?;
    let node = nodes.get(first as usize)?;
    if rest.is_empty() {
        return Some(node);
    }
    match node {
        DiffNode::Group(group) => node_at(&group.children, rest),
        DiffNode::Entry(entry) => node_at(&entry.children, rest),
        DiffNode::Field(_) => None,
    }
}

impl RowRef {
    /// The row this names in `tree`.
    fn row<'a>(&'a self, tree: &'a DiffTree) -> Option<Row<'a>> {
        Some(match node_at(&tree.nodes, &self.path)? {
            DiffNode::Group(group) => Row::Group { group, label: self.label.as_deref().unwrap_or(&group.label) },
            DiffNode::Entry(entry) => Row::Entry { entry, side: self.side, toggle: self.toggle, lone: self.lone },
            DiffNode::Field(field) => Row::Field { field },
        })
    }
}

/// Every row shown, in order. `trail` is the heading the nodes sit under, for
/// naming the headings inside their entries; `path` is where `nodes` sit.
fn flatten(
    nodes: &[DiffNode],
    side: Option<DiffSide>,
    trail: &str,
    view: &DiffViewState,
    path: &mut Vec<u32>,
    rows: &mut Vec<(RowRef, f32)>,
) {
    let lone = super::is_lone(nodes);
    for (index, node) in nodes.iter().enumerate() {
        path.push(index as u32);
        let mut push = |row: Row<'_>, side, toggle, lone, label| {
            let height = row.height();
            rows.push((RowRef { path: path.as_slice().into(), side, toggle, lone, label }, height));
        };
        match node {
            DiffNode::Group(group) => {
                let label: std::sync::Arc<str> = if trail.is_empty() {
                    group.label.as_str().into()
                } else {
                    format!("{trail} › {}", group.label).into()
                };
                push(Row::Group { group, label: &label }, None, None, false, Some(label.clone()));
                flatten(&group.children, side, &label, view, path, rows);
            }
            // `side` is the column an opened entry is shown in, already
            // swapped when the view is.
            DiffNode::Entry(entry) => match (side, entry.only_side_shown(view.swapped)) {
                // An added or removed entry, or one in the blocks of an
                // opened one: a row that opens. Inside an opened entry, one
                // alone in its block starts open.
                (Some(_), _) | (None, Some(_)) => {
                    let only = side.or(entry.only_side_shown(view.swapped));
                    let lone = side.is_some() && lone;
                    let open = view.is_open(entry.id, lone);
                    push(Row::Entry { entry, side: only, toggle: Some(open), lone }, only, Some(open), lone, None);
                    if open {
                        flatten(&entry.children, only, trail, view, path, rows);
                    }
                }
                (None, None) => {
                    push(Row::Entry { entry, side: None, toggle: None, lone: false }, None, None, false, None);
                    flatten(&entry.children, None, trail, view, path, rows);
                }
            },
            DiffNode::Field(field) => push(Row::Field { field }, None, None, false, None),
        }
        path.pop();
    }
}

/// The shown rows and where each ends, from the top: worked out again only
/// when the comparison, its way round or its open entries change, not every
/// frame. The draw then indexes the rows in view and stops at the bottom,
/// rather than walking the tree from the top.
#[derive(Clone, Default)]
struct RowLayout {
    key: (u64, bool, u64),
    bottoms: std::sync::Arc<Vec<f32>>,
    rows: std::sync::Arc<Vec<RowRef>>,
}

/// What the rows' layout depends on: the comparison, which way round, and
/// which entries are open, by the view's revision. A sum over the open sets
/// walked both every frame, and two sets of one size and sum collided.
fn row_layout_key(tree: &DiffTree, view: &DiffViewState) -> (u64, bool, u64) {
    (tree.generation, view.swapped, view.revision)
}

fn row_layout(tree: &DiffTree, view: &DiffViewState, id: egui::Id, ctx: &egui::Context) -> RowLayout {
    let key = row_layout_key(tree, view);
    let cached = ctx.data(|data| data.get_temp::<RowLayout>(id));
    if let Some(layout) = cached.filter(|layout| layout.key == key) {
        return layout;
    }
    let mut found = Vec::new();
    flatten(&tree.nodes, None, "", view, &mut Vec::new(), &mut found);
    let mut total = 0.0;
    let mut bottoms = Vec::with_capacity(found.len());
    let mut rows = Vec::with_capacity(found.len());
    for (row, height) in found {
        total += height + 1.0;
        bottoms.push(total);
        rows.push(row);
    }
    let layout = RowLayout { key, bottoms: std::sync::Arc::new(bottoms), rows: std::sync::Arc::new(rows) };
    ctx.data_mut(|data| data.insert_temp(id, layout.clone()));
    layout
}

/// Where the three columns sit across a row.
#[derive(Clone, Copy)]
struct Columns {
    before: egui::Rect,
    diff: egui::Rect,
    after: egui::Rect,
}

impl Columns {
    fn of(row: egui::Rect) -> Self {
        let inner = row.shrink2(Vec2::new(SIDE_PAD, 0.0));
        let side = ((inner.width() - DIFF_WIDTH) / 2.0).max(0.0);
        let before = egui::Rect::from_min_size(inner.min, Vec2::new(side, row.height()));
        let diff = egui::Rect::from_min_size(
            egui::pos2(before.right(), row.top()),
            Vec2::new(DIFF_WIDTH, row.height()),
        );
        let after = egui::Rect::from_min_max(
            egui::pos2(diff.right(), row.top()),
            egui::pos2(inner.right(), row.bottom()),
        );
        Self {
            before,
            diff,
            after,
        }
    }

    fn side(&self, side: DiffSide) -> egui::Rect {
        match side {
            DiffSide::Before => self.before,
            DiffSide::After => self.after,
        }
    }

    /// A side's half of the row, out to the row's edge.
    fn band(&self, side: DiffSide, row: egui::Rect) -> egui::Rect {
        match side {
            DiffSide::After => egui::Rect::from_min_max(
                egui::pos2(self.diff.right(), row.top()),
                row.right_bottom(),
            ),
            DiffSide::Before => egui::Rect::from_min_max(
                row.left_top(),
                egui::pos2(self.diff.left(), row.bottom()),
            ),
        }
    }
}

fn other(side: DiffSide) -> DiffSide {
    match side {
        DiffSide::Before => DiffSide::After,
        DiffSide::After => DiffSide::Before,
    }
}

/// An added or removed row's band: its colour, faint, so it reads in light
/// themes as well as dark.
fn wash(side: DiffSide) -> Color32 {
    side_text(side).gamma_multiply(0.14)
}

fn side_text(side: DiffSide) -> Color32 {
    match side {
        DiffSide::After => added_text(),
        DiffSide::Before => removed_text(),
    }
}

/// A changed field's band: the modified colour, faint.
fn modified_band() -> Color32 {
    modified_text().gamma_multiply(0.14)
}

/// Diagonal lines across the side that has nothing: the gap an added or
/// removed entry leaves.
fn paint_hatch(painter: &egui::Painter, rect: egui::Rect) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let stroke = Stroke::new(1.0_f32, subtle_dark().gamma_multiply(0.25));
    let spacing = 8.0;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        painter.line_segment(
            [
                egui::pos2(x, rect.bottom()),
                egui::pos2(x + rect.height(), rect.top()),
            ],
            stroke,
        );
        x += spacing;
    }
}

fn measure(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    painter
        .layout_no_wrap(text.to_owned(), font.clone(), text_dark())
        .size()
        .x
}

/// Paint an entry's name, cut to fit, and say whether it was cut. A name
/// that is a tag path keeps its number and the path's end (`1. …rifle\
/// fp_assault_rifle`); any other keeps its start.
fn paint_entry_label(
    painter: &egui::Painter,
    rect: egui::Rect,
    label: &str,
    named_by_path: bool,
    font: FontId,
    color: Color32,
) -> bool {
    let split = named_by_path.then(|| label.find(". ").map(|at| at + 2)).flatten();
    let Some(split) = split else {
        return paint_fitted(painter, rect, label, font, color, false, Align2::LEFT_CENTER);
    };
    let (number, path) = label.split_at(split);
    let number_width = measure(painter, number, &font);
    if number_width >= rect.width() {
        return paint_fitted(painter, rect, label, font, color, false, Align2::LEFT_CENTER);
    }
    painter.text(rect.left_center(), Align2::LEFT_CENTER, number, font.clone(), color);
    let mut rest = rect;
    rest.min.x += number_width;
    paint_fitted(painter, rest, path, font, color, true, Align2::LEFT_CENTER)
}

/// Paint `text` in `rect`, cut to fit, and say whether it was cut. Paths keep
/// their end, the file name; everything else keeps its start.
fn paint_fitted(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    font: FontId,
    color: Color32,
    keep_end: bool,
    align: Align2,
) -> bool {
    let width = rect.width().max(0.0);
    // The galley measured to see whether the text fits is the one painted,
    // so text that fits (most of it) is laid out once, not twice.
    let whole = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    let (galley, cut) = if whole.size().x <= width {
        (whole, false)
    } else {
        let measure = |text: &str| measure(painter, text, &font);
        let shown = if keep_end {
            crate::app::ui_kit::text_fit::truncate_start(text, width, measure)
        } else {
            crate::app::ui_kit::text_fit::truncate_end(text, width, measure)
        };
        let cut = shown != text;
        (painter.layout_no_wrap(shown, font, color), cut)
    };
    let pos = match align {
        Align2::CENTER_CENTER => rect.center(),
        Align2::RIGHT_CENTER => rect.right_center(),
        _ => rect.left_center(),
    };
    // Placed as `Painter::text` places it.
    let at = align.anchor_size(pos, galley.size()).min;
    painter
        .with_clip_rect(rect.intersect(painter.clip_rect()))
        .galley(at, galley, color);
    cut
}

struct Painting<'a> {
    ui: &'a Ui,
    game: Option<GameId>,
    /// The comparison is read the other way round: its after side on the
    /// left.
    swapped: bool,
    /// The view's own id, so two views' rows never share one.
    id: egui::Id,
}

impl Painting<'_> {
    fn painter(&self) -> &egui::Painter {
        self.ui.painter()
    }

    /// A hover area over `rect` with `tip`, when `show` says the text was cut.
    fn tip(&self, rect: egui::Rect, salt: impl std::hash::Hash + std::fmt::Debug, show: bool, tip: &str) {
        if show && self.ui.rect_contains_pointer(rect) {
            self.ui
                .interact(rect, self.id.with(("diff_tip", salt)), Sense::hover())
                .on_hover_text(tip);
        }
    }

    /// A read-only value box, as the field editor draws one.
    fn value_box(&self, rect: egui::Rect, value: &DiffValue, salt: (usize, u8)) {
        let painter = self.painter();
        painter.rect(
            rect,
            2.0,
            foundation_input(),
            Stroke::new(1.0_f32, foundation_input_edge()),
            egui::StrokeKind::Inside,
        );
        let mut text_rect = rect.shrink2(Vec2::new(8.0, 0.0));
        let font = FontId::proportional(VALUE_FONT);
        match value {
            DiffValue::Reference { group, path } => {
                if !path.is_empty() {
                    let icon_rect = egui::Rect::from_center_size(
                        egui::pos2(text_rect.left() + 8.0, rect.center().y),
                        Vec2::splat(16.0),
                    );
                    tag_icon_image(self.ui.ctx(), tag_icon(*group, self.game), 16.0)
                        .paint_at(self.ui, icon_rect);
                    text_rect.min.x += 22.0;
                }
                let text = value.text();
                let cut = paint_fitted(
                    painter,
                    text_rect,
                    &native_display_path(&text),
                    font,
                    text_dark(),
                    true,
                    Align2::LEFT_CENTER,
                );
                self.tip(rect, salt, cut, &native_display_path(&text));
            }
            DiffValue::Text(text) => {
                let cut = paint_fitted(
                    painter,
                    text_rect,
                    text,
                    font,
                    text_dark(),
                    false,
                    Align2::LEFT_CENTER,
                );
                self.tip(rect, salt, cut, text);
            }
        }
    }

    fn header(&self, rect: egui::Rect, before_label: &str, after_label: &str) {
        let painter = self.painter();
        painter.rect_filled(rect, 0.0, editor_bg());
        let columns = Columns::of(rect);
        let font = bold_font(13.0);
        for (column, label, align) in [
            (columns.before, before_label, Align2::LEFT_CENTER),
            (columns.diff, "Diff", Align2::CENTER_CENTER),
            (columns.after, after_label, Align2::LEFT_CENTER),
        ] {
            let inner = if align == Align2::CENTER_CENTER {
                column
            } else {
                column.shrink2(Vec2::new(4.0, 0.0))
            };
            let cut = paint_fitted(painter, inner, label, font.clone(), text_dark(), false, align);
            self.tip(column, ("header", label), cut, label);
        }
        for x in [columns.diff.left(), columns.diff.right()] {
            painter.line_segment(
                [egui::pos2(x, rect.top() + 6.0), egui::pos2(x, rect.bottom() - 6.0)],
                Stroke::new(1.0_f32, grid_line()),
            );
        }
        painter.line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0_f32, foundation_group_edge()),
        );
    }

    fn group(&self, rect: egui::Rect, group: &DiffGroup, label: &str, index: usize) {
        let painter = self.painter();
        painter.rect_filled(rect, 0.0, foundation_block_bar());
        let counts = group.counts_shown(self.swapped).map(entry_counts_text);
        let counts_width = counts
            .as_ref()
            .map_or(0.0, |counts| measure(painter, counts, &FontId::proportional(12.0)) + 12.0);
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(rect.left() + SIDE_PAD, rect.top()),
            egui::pos2(rect.right() - SIDE_PAD - counts_width, rect.bottom()),
        );
        let cut = paint_fitted(
            painter,
            label_rect,
            label,
            bold_font(14.0),
            foundation_block_text(),
            false,
            Align2::LEFT_CENTER,
        );
        self.tip(label_rect, ("group", index), cut, label);
        if let Some(counts) = counts {
            painter.text(
                egui::pos2(rect.right() - SIDE_PAD, rect.center().y),
                Align2::RIGHT_CENTER,
                counts,
                FontId::proportional(12.0),
                foundation_block_text(),
            );
        }
    }

    /// An entry row. Returns whether it was clicked, for one that opens.
    fn entry(
        &self,
        rect: egui::Rect,
        entry: &DiffEntry,
        side: Option<DiffSide>,
        toggle: Option<bool>,
        index: usize,
    ) -> bool {
        let painter = self.painter();
        let columns = Columns::of(rect);
        let font = FontId::monospace(ENTRY_FONT);
        let mut clicked = false;
        match side {
            None => {
                painter.rect_filled(rect, 0.0, foundation_group_bg());
                let (Some(before), Some(after)) = entry.sides(self.swapped) else {
                    return false;
                };
                match entry.moved_by_shown(self.swapped) {
                    Some(by) => {
                        for (column, label) in [(columns.before, before), (columns.after, after)] {
                            let inner = column.shrink2(Vec2::new(4.0, 0.0));
                            let cut = paint_entry_label(
                                painter,
                                inner,
                                &label.label,
                                label.named_by_path,
                                font.clone(),
                                text_dark(),
                            );
                            self.tip(inner, ("entry", index, label.index), cut, &label.label);
                        }
                        painter.text(
                            columns.diff.center(),
                            Align2::CENTER_CENTER,
                            moved_text(by),
                            FontId::proportional(VALUE_FONT),
                            text_dark(),
                        );
                        self.tip(
                            columns.diff,
                            ("moved", index),
                            true,
                            &format!("Moved from {} to {}", before.index, after.index),
                        );
                    }
                    None => {
                        // The same entry: named once, across the row, as the
                        // element dropdown names it now.
                        let same = before.label == after.label;
                        let label = if same {
                            after.label.clone()
                        } else {
                            format!("{} → {}", before.label, after.label)
                        };
                        let inner = rect.shrink2(Vec2::new(SIDE_PAD + 4.0, 0.0));
                        let cut = paint_entry_label(
                            painter,
                            inner,
                            &label,
                            same && after.named_by_path,
                            font,
                            text_dark(),
                        );
                        self.tip(inner, ("entry", index), cut, &label);
                    }
                }
            }
            Some(side) => {
                let (left, right) = entry.sides(self.swapped);
                let label = match side {
                    DiffSide::Before => left,
                    DiffSide::After => right,
                };
                let Some(label) = label else {
                    return false;
                };
                painter.rect_filled(rect, 0.0, wash(side));
                let gap = columns.band(other(side), rect);
                paint_hatch(painter, gap);
                let mut column = columns.side(side).shrink2(Vec2::new(4.0, 0.0));
                if let Some(open) = toggle {
                    // The row that opens: the summary in the gap, the sign
                    // in the Diff column and a disclosure arrow.
                    let response = self
                        .ui
                        .interact(rect, self.id.with(("diff_entry", entry.id)), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    clicked = response.clicked();
                    let summary = one_sided_entry_text(entry, self.swapped);
                    let gap_column = columns.side(other(side)).shrink2(Vec2::new(4.0, 0.0));
                    paint_fitted(
                        painter,
                        gap_column,
                        &summary,
                        FontId::monospace(ENTRY_FONT),
                        side_text(side),
                        false,
                        Align2::LEFT_CENTER,
                    );
                    painter.text(
                        columns.diff.center(),
                        Align2::CENTER_CENTER,
                        if side == DiffSide::After { "+" } else { "−" },
                        FontId::proportional(16.0),
                        side_text(side),
                    );
                    let arrow = egui::Rect::from_center_size(
                        egui::pos2(column.left() + 6.0, rect.center().y),
                        Vec2::splat(BUTTON_ICON_SIZE),
                    );
                    paint_button_icon_at(
                        self.ui,
                        if open {
                            ButtonIcon::Opened
                        } else {
                            ButtonIcon::Closed
                        },
                        arrow,
                        text_dark(),
                    );
                    column.min.x += 18.0;
                    let tip = format!(
                        "{} ({}). Click to {}.",
                        label.label,
                        summary,
                        if open { "close" } else { "show its fields" }
                    );
                    response.on_hover_text(tip);
                }
                let cut = paint_entry_label(
                    painter,
                    column,
                    &label.label,
                    label.named_by_path,
                    FontId::monospace(ENTRY_FONT),
                    text_dark(),
                );
                if toggle.is_none() {
                    self.tip(column, ("entry", index), cut, &label.label);
                }
            }
        }
        clicked
    }

    /// A flags field's flags as the editor shows them: in its flag panel,
    /// on each side that has the field, a tick box and the flag's name.
    fn flags(&self, rect: egui::Rect, top: f32, field: &DiffField) {
        use crate::app::editor::fields::{FLAG_OPTION_HEIGHT, flag_panel_height, paint_flag_panel};
        let painter = self.painter();
        let columns = Columns::of(rect);
        let height = flag_panel_height(field.flags.len(), false);
        for side in [DiffSide::Before, DiffSide::After] {
            let state = |flag: &super::FlagChange| {
                let (left, right) = flag.sides(self.swapped);
                match side {
                    DiffSide::Before => left,
                    DiffSide::After => right,
                }
            };
            if !field.flags.iter().any(|flag| state(flag).is_some()) {
                continue;
            }
            let column = columns.side(side);
            let panel = egui::Rect::from_min_size(egui::pos2(column.left(), top), Vec2::new(column.width(), height));
            paint_flag_panel(self.ui, panel);
            for (line, flag) in field.flags.iter().enumerate() {
                let Some(set) = state(flag) else {
                    continue;
                };
                // Placed as the editor's flag rows are.
                let row = egui::Rect::from_min_size(
                    panel.left_top() + Vec2::new(8.0, 6.0 + line as f32 * FLAG_OPTION_HEIGHT),
                    Vec2::new((panel.width() - 16.0).max(0.0), FLAG_OPTION_HEIGHT),
                );
                let tick = egui::Rect::from_min_size(row.left_top() + Vec2::new(0.0, 2.5), Vec2::splat(16.0));
                paint_checkbox_at(self.ui, tick, set, false);
                let mut name = row;
                name.min.x += 20.0;
                paint_fitted(
                    painter,
                    name,
                    &flag.name,
                    FontId::proportional(12.5),
                    flag_text(),
                    false,
                    Align2::LEFT_CENTER,
                );
            }
        }
    }

    fn field(&self, rect: egui::Rect, field: &DiffField, index: usize) {
        let painter = self.painter();
        let columns = Columns::of(rect);
        let (left, right) = field.sides(self.swapped);
        let one_side = match (left, right) {
            (None, Some(_)) => Some(DiffSide::After),
            (Some(_), None) => Some(DiffSide::Before),
            _ => None,
        };
        painter.rect_filled(
            rect,
            0.0,
            match one_side {
                Some(side) => wash(side),
                None => modified_band(),
            },
        );
        if let Some(side) = one_side {
            paint_hatch(painter, columns.band(other(side), rect));
        }
        // The label sits above the boxes, across the width, or over its
        // own side's box when only one side has it.
        let label_left = match one_side {
            Some(side) => columns.side(side).left(),
            None => columns.before.left(),
        };
        let label_right = match one_side {
            Some(side) => columns.side(side).right(),
            None => rect.right() - SIDE_PAD,
        };
        let label_rect = egui::Rect::from_min_max(
            egui::pos2(label_left, rect.top() + 4.0),
            egui::pos2(label_right, rect.top() + 4.0 + 20.0),
        );
        let cut = paint_fitted(
            painter,
            label_rect,
            &field.label,
            // As the field editor writes a field's name; headings stay bold.
            FontId::proportional(12.5),
            field_label(),
            false,
            Align2::LEFT_CENTER,
        );
        self.tip(label_rect, ("label", index), cut, &field.label);
        if !field.flags.is_empty() {
            self.flags(rect, label_rect.bottom() + 2.0, field);
            return;
        }
        let box_top = label_rect.bottom() + 2.0;
        let box_for = |column: egui::Rect| {
            egui::Rect::from_min_size(
                egui::pos2(column.left(), box_top),
                Vec2::new(column.width(), BOX_HEIGHT),
            )
        };
        if let Some(before) = left {
            self.value_box(box_for(columns.before), before, (index, 0));
        }
        if let Some(after) = right {
            self.value_box(box_for(columns.after), after, (index, 1));
        }
        let diff_rect = box_for(columns.diff);
        if let (Some(before), Some(after)) = (left, right)
            && let Some((direction, change)) = numeric_change(&before.text(), &after.text())
        {
            let color = if direction == Ordering::Greater {
                good_news()
            } else {
                value_decreased()
            };
            let cut = paint_fitted(
                painter,
                diff_rect.shrink2(Vec2::new(2.0, 0.0)),
                &change,
                FontId::proportional(VALUE_FONT),
                color,
                false,
                Align2::CENTER_CENTER,
            );
            self.tip(diff_rect, ("change", index), cut, &change);
        }
    }
}

/// The comparison's size, for beside its title: `12 changes`.
pub(in crate::app) fn diff_summary(results: &TagDiffResults) -> String {
    let tree = &results.tree;
    let count = if tree.changes == 1 {
        "1 change".to_owned()
    } else {
        format!("{} changes", tree.changes)
    };
    if tree.capped {
        format!("{count} (capped)")
    } else {
        count
    }
}

/// The comparison's ⋯ menu: Expand All, Collapse All, Swap and Copy.
pub(in crate::app) fn diff_menu(
    ui: &mut Ui,
    results: &TagDiffResults,
    view: &mut DiffViewState,
    before_label: &str,
    after_label: &str,
) {
    let tree = &*results.tree;
    view.follow(tree);
    right_aligned_icon_menu_button(ui, ButtonIcon::Other, "Comparison options", 200.0, |ui| {
        style_list_menu(ui);
        let collapsible = tree.collapsible_entries();
        let lone: HashSet<u64> = tree.lone_entries().into_iter().collect();
        let open = |id: &u64| view.is_open(*id, lone.contains(id));
        let any_closed = collapsible.iter().any(|id| !open(id));
        let any_open = collapsible.iter().any(open);
        if icon_text_button(ui, ButtonIcon::Opened, "Expand All", any_closed)
            .on_hover_text("Show the fields of every added and removed entry")
            .clicked()
        {
            view.expand_all(&collapsible);
            close_menu(ui);
        }
        if icon_text_button(ui, ButtonIcon::Closed, "Collapse All", any_open).clicked() {
            view.collapse_all(&lone);
            close_menu(ui);
        }
        ui.separator();
        if icon_text_button(ui, ButtonIcon::Swap, "Swap Sides", true)
            .on_hover_text("Swap which version is on the left")
            .clicked()
        {
            view.swapped = !view.swapped;
            close_menu(ui);
        }
        if icon_text_button(ui, ButtonIcon::Copy, "Copy Comparison", !tree.is_empty())
            .on_hover_text("Copy the comparison as text, laid out as it is here")
            .clicked()
        {
            let (left, right) = sides(view.swapped, before_label, after_label);
            ui.copy_text(tree.copy_text_shown(view.swapped, left, right));
            close_menu(ui);
        }
    });
}

fn sides<'a>(swapped: bool, before: &'a str, after: &'a str) -> (&'a str, &'a str) {
    if swapped { (after, before) } else { (before, after) }
}

/// Draw the comparison, filling the space below it (or up to `max_height`).
/// What a diff calls its two sides, in its column headers.
#[derive(Clone, Copy)]
pub(in crate::app) struct DiffLabels<'a> {
    pub(in crate::app) before: &'a str,
    pub(in crate::app) after: &'a str,
}

pub(in crate::app) fn draw_diff(
    ui: &mut Ui,
    results: &TagDiffResults,
    view: &mut DiffViewState,
    labels: DiffLabels<'_>,
    game: Option<GameId>,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    max_height: Option<f32>,
) {
    let DiffLabels { before: before_label, after: after_label } = labels;
    let tree = &*results.tree;
    let swapped = view.swapped;
    view.follow(tree);
    if tree.is_empty() {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(SIDE_PAD);
            ui.label(
                RichText::new(match tree.whole_tag_shown(swapped) {
                    Some(DiffSide::After) => "A new tag, with nothing in it yet.",
                    Some(DiffSide::Before) => "A removed tag, which held nothing.",
                    None => "No differences.",
                })
                .color(subtle_dark()),
            );
        });
        return;
    }
    let (left, right) = sides(view.swapped, before_label, after_label);
    let width = ui.available_width();
    let id = ui.make_persistent_id(&id_salt);
    // Rows paint across the width they're given but claim none of it, so
    // the pane can be made narrower again: a claimed width becomes the
    // pane's smallest.
    let claim = |ui: &mut Ui, height: f32| {
        let (mut rect, response) = ui.allocate_exact_size(Vec2::new(0.0, height), Sense::hover());
        rect.max.x = rect.min.x + width;
        (rect, response)
    };
    let (header, _) = claim(ui, HEADER_HEIGHT);
    Painting { ui, game, swapped, id }.header(header, left, right);

    let layout = row_layout(tree, view, id.with("row_layout"), ui.ctx());
    let bottoms = &layout.bottoms;
    let total = bottoms.last().copied().unwrap_or(0.0);
    let notice = tree.whole_tag_shown(swapped).map(|side| match side {
        DiffSide::After => format!("A new tag, only in {right}: everything in it is listed."),
        DiffSide::Before => format!("Only in {left}: everything in it is listed."),
    });
    let capped = tree
        .capped
        .then(|| "The comparison was cut short at its size limit; more differences exist.".to_owned());
    let mut toggled = None;
    let mut scroll = crate::app::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, max_height.is_some()]);
    if let Some(height) = max_height {
        // A window grows to show the comparison, up to `max_height`, rather
        // than keeping whatever height it opened at.
        let notes = (notice.is_some() as u8 + capped.is_some() as u8) as f32 * 28.0;
        scroll = scroll
            .max_height(height)
            .min_scrolled_height(height.min(total + notes));
    }
    scroll.show(ui, |ui| {
        for note in notice.iter().chain(capped.iter()) {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(SIDE_PAD);
                ui.label(RichText::new(note).small().color(subtle_dark()));
            });
            ui.add_space(4.0);
        }
        let (area, _) = claim(ui, total);
        let visible = ui.clip_rect();
        let painting = Painting { ui, game, swapped, id };
        // The rows in view, the first reaching into it to the last
        // starting in it: rows' bottoms only grow. Only those are drawn,
        // and the walk stops after the last.
        let first = bottoms.partition_point(|bottom| area.top() + bottom - 1.0 < visible.top());
        for (at, cached) in layout.rows.iter().enumerate().skip(first) {
            let top = area.top() + if at == 0 { 0.0 } else { bottoms[at - 1] };
            if top > visible.bottom() {
                break;
            }
            let Some(row) = cached.row(tree) else {
                continue;
            };
            let rect = egui::Rect::from_min_size(
                egui::pos2(area.left(), top),
                Vec2::new(width, row.height()),
            );
            match row {
                Row::Group { group, label } => painting.group(rect, group, label, at),
                Row::Entry {
                    entry,
                    side,
                    toggle,
                    lone,
                } => {
                    if painting.entry(rect, entry, side, toggle, at) {
                        toggled = Some((entry.id, lone));
                    }
                }
                Row::Field { field } => painting.field(rect, field, at),
            }
        }
    });
    if let Some((id, lone)) = toggled {
        view.toggle(id, lone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(label: &str) -> DiffNode {
        DiffNode::Field(DiffField {
            label: label.to_owned(),
            before: Some(DiffValue::Text("1".to_owned())),
            after: Some(DiffValue::Text("2".to_owned())),
            flags: Vec::new(),
        })
    }

    fn group(label: &str, children: Vec<DiffNode>) -> DiffNode {
        DiffNode::Group(DiffGroup { label: label.to_owned(), counts: None, children })
    }

    /// Opening a different set of entries lays the rows out again, even
    /// when the new set has the old one's size and id sum (which a key made
    /// of a sum could not tell apart).
    #[test]
    fn opening_other_entries_changes_the_row_layout_key() {
        let tree = DiffTree::default();
        let mut view = DiffViewState::default();
        view.expand_all(&[1, 4]);
        let first = row_layout_key(&tree, &view);
        view.clear();
        view.expand_all(&[2, 3]);
        assert_ne!(row_layout_key(&tree, &view), first);
        let before = row_layout_key(&tree, &view);
        view.toggle(2, false);
        assert_ne!(row_layout_key(&tree, &view), before);
    }

    /// A swapped view reads the one tree the other way round: an added
    /// entry is laid out in the left column, with nothing copied.
    #[test]
    fn a_swapped_view_lays_an_added_entry_out_in_the_left_column() {
        let tree = DiffTree {
            nodes: vec![DiffNode::Entry(DiffEntry {
                id: 1,
                before: None,
                after: Some(EntrySide { index: 0, label: "0.".to_owned(), named_by_path: false }),
                moved: false,
                fields: 1,
                children: Vec::new(),
            })],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let side = |view: &DiffViewState| row_layout(&tree, view, egui::Id::unique("swap"), &ctx).rows[0].side;
        let mut view = DiffViewState::default();
        assert_eq!(side(&view), Some(DiffSide::After));
        view.swapped = true;
        assert_eq!(side(&view), Some(DiffSide::Before));
    }

    /// The layout keeps the rows themselves, not only their heights: each
    /// resolves to its node, a heading inside another is named after both,
    /// and the same comparison and view hand back the same rows, so a frame
    /// indexes them rather than walking the tree again.
    #[test]
    fn the_row_layout_keeps_each_row_and_reuses_them() {
        let tree = DiffTree {
            nodes: vec![
                group("variants", vec![field("name"), group("permutations", vec![field("scale")])]),
                field("flags"),
            ],
            ..Default::default()
        };
        let view = DiffViewState::default();
        let ctx = egui::Context::default();
        let id = egui::Id::unique("layout");
        let layout = row_layout(&tree, &view, id, &ctx);
        let shown: Vec<String> = layout
            .rows
            .iter()
            .map(|cached| match cached.row(&tree).expect("each row resolves") {
                Row::Group { label, .. } => format!("# {label}"),
                Row::Field { field } => field.label.clone(),
                Row::Entry { .. } => "entry".to_owned(),
            })
            .collect();
        assert_eq!(shown, ["# variants", "name", "# variants › permutations", "scale", "flags"]);
        assert_eq!(layout.bottoms.len(), layout.rows.len());
        let again = row_layout(&tree, &view, id, &ctx);
        assert!(std::sync::Arc::ptr_eq(&layout.rows, &again.rows), "the rows were walked again");
    }
}
