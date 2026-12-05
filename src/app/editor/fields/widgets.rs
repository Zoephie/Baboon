//! Shared Foundation-styled controls, cells, and resource presentation.

use super::*;

/// The up and down arrows beside a value cell, as the function editor's Min
/// and Max have them: 1 for up, -1 for down, else 0. Drawn after a cell with
/// square right corners, it reads as part of it.
pub(in crate::app) fn value_stepper(
    ui: &mut Ui,
    id: egui::Id,
    enabled: bool,
    up_tooltip: &str,
    down_tooltip: &str,
) -> f32 {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(20.0, 24.0), Sense::hover());
        let mut step = 0.0;
        for (up, delta, tooltip) in [(true, 1.0, up_tooltip), (false, -1.0, down_tooltip)] {
            let button = egui::Rect::from_min_size(
                rect.min + Vec2::new(0.0, if up { 0.0 } else { 13.0 }), Vec2::new(20.0, 11.0),
            );
            // Not `id.with(up)`: egui names the cell's tooltip `id.with(0)`, which
            // `false` hashes the same as, and a widget may not be in two layers.
            let response = ui
                .interact(button, id.with(if up { "step_up" } else { "step_down" }), Sense::click())
                .on_hover_text(tooltip);
            let visuals = ui.style().interact(&response);
            let corners = egui::CornerRadius { nw: 0, sw: 0, ne: if up { 2 } else { 0 }, se: if up { 0 } else { 2 } };
            // Filled as a button is, so the arrows show on any background.
            ui.painter().rect(button, corners, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
            let center = button.center();
            let direction = if up { -1.0 } else { 1.0 };
            ui.painter().add(egui::Shape::convex_polygon(vec![
                center + Vec2::new(-3.5, -2.0 * direction),
                center + Vec2::new(3.5, -2.0 * direction),
                center + Vec2::new(0.0, 2.0 * direction),
            ], visuals.fg_stroke.color, egui::Stroke::NONE));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tooltip));
            if response.clicked() { step = delta; }
        }
        step
    }).inner
}

/// Whether `response`'s widget gave up keyboard focus, reported on one pass
/// only.
///
/// egui (0.36 and later) reports [`egui::Response::lost_focus`] for two passes after the
/// widget last had focus at the start of one, so that a focus taken after the
/// widget was drawn still reaches it on the next pass. Every caller here acts
/// on the loss — commits an edit, resolves a path — and must act once, so
/// this reports the first of them and drops its repeat on the pass after.
///
/// It used to keep only a loss seen while the widget still had focus at the
/// start of the pass. Clicking from one text box into another drawn after it
/// is not that: the second takes focus on the press, after the first was
/// drawn, so the first learns of it a pass later, and its edit was dropped.
pub(in crate::app) fn lost_focus_once(response: &egui::Response) -> bool {
    if !response.lost_focus() {
        return false;
    }
    let ctx = &response.ctx;
    let key = response.id.with("lost_focus_once");
    let pass = ctx.cumulative_pass_nr();
    // Focused when this pass began: lost during it, so new, even right after
    // an earlier loss (Find's query box takes focus back after each Enter).
    // Otherwise it was lost during the pass before; that pass reported it
    // only if the widget was drawn after the loss.
    let had_focus = ctx.memory(|memory| memory.had_focus_last_frame(response.id));
    let reported_last_pass = ctx.data(|data| data.get_temp::<u64>(key)) == Some(pass.wrapping_sub(1));
    if !had_focus && reported_last_pass {
        return false;
    }
    ctx.data_mut(|data| data.insert_temp(key, pass));
    true
}

/// Paint text through the original painter path unless this cell has a Find match.
pub(in crate::app) fn paint_findable_text(
    ui: &Ui,
    pos: egui::Pos2,
    anchor: Align2,
    text: &str,
    font_id: FontId,
    color: Color32,
    kind: FindTargetKind,
) {
    paint_findable_shown_text(ui, pos, anchor, ShownText { full: text, shown: text }, font_id, color, kind);
}

/// A cell's text: all of it, which Find matches, and the part the cell has
/// room to show.
#[derive(Clone, Copy)]
pub(in crate::app) struct ShownText<'a> {
    pub(in crate::app) full: &'a str,
    pub(in crate::app) shown: &'a str,
}

/// [`paint_findable_text`] for a cell that shows `shown`, a cut-down
/// [`truncate_for_cell`] of `full`. Find matched `full`, so its matches are
/// found there and clipped to what is shown: a match in the cut-off tail
/// paints nothing, and the current match still shows when it starts in view.
pub(in crate::app) fn paint_findable_shown_text(
    ui: &Ui,
    pos: egui::Pos2,
    anchor: Align2,
    text: ShownText<'_>,
    font_id: FontId,
    color: Color32,
    kind: FindTargetKind,
) {
    let ShownText { full, shown } = text;
    let Some(highlight) = findable_highlight_data(ui, full, shown, kind) else {
        ui.painter().text(pos, anchor, shown, font_id, color);
        return;
    };
    let job = findable_layout_job_from(shown, Some(highlight), font_id, color);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let rect = anchor.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, color);
}

pub(super) fn findable_galley(
    ui: &Ui,
    text: &str,
    font_id: FontId,
    color: Color32,
    kind: FindTargetKind,
) -> std::sync::Arc<egui::Galley> {
    let job = findable_layout_job(ui, text, font_id, color, kind);
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

pub(super) fn findable_wrapped_galley(
    ui: &Ui, text: &str, font_id: FontId, color: Color32, kind: FindTargetKind,
) -> std::sync::Arc<egui::Galley> {
    let mut job = findable_layout_job(ui, text, font_id, color, kind);
    job.wrap.max_width = ui.available_width().max(1.0);
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// Return whether the current Foundation cell has a rendered match of `kind`.
///
/// The same answer [`findable_highlight_data`] gives for an untruncated cell,
/// without collecting the match ranges.
pub(in crate::app) fn findable_text_has_match(ui: &Ui, text: &str, kind: FindTargetKind) -> bool {
    let Some(snapshot) = ui.data(|data| {
        data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())
    }) else {
        return false;
    };
    let in_matching_cell = ui
        .data(|data| data.get_temp::<FindRenderCell>(find_render_cell_id()))
        .is_some_and(|cell| snapshot.matching_cells.contains(&cell.tag_key, &cell.field_path, kind));
    in_matching_cell
        && crate::app::search::find::find_text_has_match(text, &snapshot.query, snapshot.match_case, snapshot.whole_word)
}

/// Build highlighted widget text only when the current cell contains a Find match.
pub(in crate::app) fn highlighted_widget_text(
    ui: &Ui,
    text: &str,
    text_style: &TextStyle,
    color: Color32,
    kind: FindTargetKind,
) -> Option<egui::WidgetText> {
    // One look-up of the matches, used for the answer and the layout both.
    let highlight = findable_highlight_data(ui, text, text, kind)?;
    let font_id = ui.style().text_styles[text_style].clone();
    Some(findable_layout_job_from(text, Some(highlight), font_id, color).into())
}

/// The ranges of `text` that match Find, and the one that is the current match.
type HighlightRanges = (Vec<std::ops::Range<usize>>, Option<std::ops::Range<usize>>);

/// The matches to paint in `shown`, which is `full` or a truncation of it:
/// its leading characters, then `…`.
fn findable_highlight_data(
    ui: &Ui,
    full: &str,
    shown: &str,
    kind: FindTargetKind,
) -> Option<HighlightRanges> {
    let snapshot = ui.data(|data| {
        data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())
    })?;
    let cell = ui.data(|data| data.get_temp::<FindRenderCell>(find_render_cell_id()))?;
    if !snapshot
        .matching_cells
        .contains(&cell.tag_key, &cell.field_path, kind)
    {
        return None;
    }
    let ranges = find_text_ranges(
        full,
        &snapshot.query,
        snapshot.match_case,
        snapshot.whole_word,
    );
    let active = snapshot.active.as_ref().and_then(|active| {
        (*active.tag_key == *cell.tag_key
            && *active.field_path == *cell.field_path
            && active.kind == kind)
            .then_some(active)
            .filter(|active| *active.text == *full)
            .map(|active| active.range.clone())
    });
    clip_highlight_to_shown(full, shown, (ranges, active))
}

/// Matches found in `full`, kept to the part of it `shown` displays. `shown`
/// is `full` itself or a prefix of it followed by `…`; anything else shows no
/// matches, as its byte offsets would not line up.
fn clip_highlight_to_shown(full: &str, shown: &str, (ranges, active): HighlightRanges) -> Option<HighlightRanges> {
    let visible = if shown == full {
        full.len()
    } else {
        match shown.strip_suffix('\u{2026}') {
            Some(prefix) if full.starts_with(prefix) => prefix.len(),
            _ => return None,
        }
    };
    let clip = |range: std::ops::Range<usize>| (range.start < visible).then(|| range.start..range.end.min(visible));
    let ranges: Vec<_> = ranges.into_iter().filter_map(clip).collect();
    if ranges.is_empty() {
        return None;
    }
    Some((ranges, active.and_then(clip)))
}

fn findable_layout_job(
    ui: &Ui,
    text: &str,
    font_id: FontId,
    color: Color32,
    kind: FindTargetKind,
) -> egui::text::LayoutJob {
    findable_layout_job_from(text, findable_highlight_data(ui, text, text, kind), font_id, color)
}

/// `text` laid out with `highlight`'s matches marked, ranges into `text`.
fn findable_layout_job_from(
    text: &str,
    highlight: Option<HighlightRanges>,
    font_id: FontId,
    color: Color32,
) -> egui::text::LayoutJob {
    let Some((ranges, active)) = highlight else {
        let mut job = egui::text::LayoutJob::default();
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id,
                color,
                ..Default::default()
            },
        );
        return job;
    };
    let mut job = egui::text::LayoutJob::default();
    let mut cursor = 0;
    for range in ranges {
        if cursor < range.start {
            job.append(
                &text[cursor..range.start],
                0.0,
                egui::TextFormat {
                    font_id: font_id.clone(),
                    color,
                    ..Default::default()
                },
            );
        }
        job.append(
            &text[range.clone()],
            0.0,
            egui::TextFormat {
                font_id: font_id.clone(),
                color: search_match_text(),
                background: if active.as_ref() == Some(&range) {
                    search_active_match_bg()
                } else {
                    search_match_bg()
                },
                ..Default::default()
            },
        );
        cursor = range.end;
    }
    if cursor < text.len() {
        job.append(
            &text[cursor..],
            0.0,
            egui::TextFormat {
                font_id,
                color,
                ..Default::default()
            },
        );
    }
    job
}

pub(in crate::app) fn foundation_label_cell(ui: &mut Ui, text: &str, help: Option<&str>) {
    foundation_label_cell_inner(ui, text, help, false, 0.0);
}

pub(super) fn foundation_stacked_label_cell(ui: &mut Ui, text: &str, help: Option<&str>) {
    foundation_label_cell_inner(ui, text, help, true, 0.0);
}

pub(super) fn foundation_label_cell_with_trailing_space(ui: &mut Ui, text: &str, help: Option<&str>, reserve: f32) {
    foundation_label_cell_inner(ui, text, help, false, reserve);
}

fn foundation_label_cell_inner(ui: &mut Ui, text: &str, help: Option<&str>, stacked: bool, reserve: f32) {
    let width = if stacked { ui.available_width().max(1.0) }
        else { FOUNDATION_LABEL_WIDTH.min(ui.available_width().max(1.0)) };
    let height = 24.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    // Reserve a gutter for the "?" documentation cue. Foundation always reserves
    // the space (the cue is Hidden, not Collapsed, when absent) so field names
    // stay aligned whether or not a field has a doc string.
    let gutter = FOUNDATION_LABEL_INSET;
    let shown = truncate_for_cell(text, width - gutter - 4.0 - reserve);
    let truncated = shown != text;
    if help.is_some() {
        // The cue: a bold blue "?" left of the name (Foundation uses #3DA1CC).
        ui.painter().text(
            rect.left_center() + Vec2::new(2.0, 0.0),
            Align2::LEFT_CENTER,
            "?",
            bold_font(12.5),
            help_cue(),
        );
    }
    paint_findable_shown_text(
        ui,
        rect.left_center() + Vec2::new(gutter, 0.0),
        Align2::LEFT_CENTER,
        ShownText { full: text, shown: &shown },
        FontId::proportional(12.5),
        field_label(),
        FindTargetKind::Label,
    );
    // Hovering the name (or the cue) shows the field documentation (prefixed with
    // the full name when the displayed label was truncated).
    // Built only while the pointer is over the cell, not for every documented row.
    if response.hovered() {
        match (help, truncated) {
            (Some(help), true) => {
                response.on_hover_text(format!("{text}\n\n{help}"));
            }
            (Some(help), false) => {
                response.on_hover_text(help);
            }
            (None, true) => {
                response.on_hover_text(text);
            }
            (None, false) => {}
        }
    }
}

pub(in crate::app) fn foundation_input_cell(ui: &mut Ui, text: &str, width: f32) {
    foundation_input_cell_colored(ui, text, width, text_dark(), None);
}

/// Like [`foundation_input_cell`] but with an explicit text color and an
/// optional hover tooltip override (the Halo 3 function editor's read-only
/// variable picker uses both to show a muted variable and why).
pub(in crate::app) fn foundation_input_cell_colored(
    ui: &mut Ui,
    mut text: &str,
    width: f32,
    color: Color32,
    hover: Option<&str>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let response =
        foundation_value_text(ui, rect, &mut text, None, color, VALUE_PADDING);
    if response.hovered() {
        response.on_hover_text(hover.unwrap_or(text));
    }
}

/// A value box, editable or not. Both draw the same box; a read-only one
/// still takes focus so its text can be selected and copied.
pub(in crate::app) fn foundation_value_cell(
    ui: &mut Ui,
    text: &mut String,
    width: f32,
    id: egui::Id,
    editable: bool,
) -> egui::Response {
    foundation_value_cell_with_error(ui, text, width, id, editable, false)
}

/// A value box using the shared amber state for an unapplied numeric draft.
pub(in crate::app) fn foundation_value_cell_with_warning(
    ui: &mut Ui, text: &mut String, width: f32, id: egui::Id,
    editable: bool, warning: Option<&str>,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let state = if warning.is_some() { InputState::Warning } else { InputState::Normal };
    let style = ValueBoxStyle { state, ..ValueBoxStyle::new(Some(id), text_dark(), VALUE_PADDING) };
    let response = if editable {
        foundation_value_text_box(ui, rect, text, style, None)
    } else {
        foundation_value_text_box(ui, rect, &mut text.as_str(), style, None)
    };
    if let Some(warning) = warning {
        response.on_hover_text(RichText::new(warning).color(unapplied_value_text()))
    } else { response }
}

/// A value box using the shared error fill, text and border when invalid.
pub(in crate::app) fn foundation_value_cell_with_error(
    ui: &mut Ui,
    text: &mut String,
    width: f32,
    id: egui::Id,
    editable: bool,
    invalid: bool,
) -> egui::Response {
    foundation_value_cell_with_error_and_corners(
        ui, text, width, id, editable, invalid, crate::app::ui_kit::INPUT_CORNER_RADIUS,
    )
}

pub(in crate::app) fn foundation_value_cell_with_error_and_corners(
    ui: &mut Ui,
    text: &mut String,
    width: f32,
    id: egui::Id,
    editable: bool,
    invalid: bool,
    corners: egui::CornerRadius,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let state = if invalid { InputState::Invalid } else { InputState::Normal };
    let color = if invalid { invalid_value_text() } else { text_dark() };
    let style = ValueBoxStyle { state, corners, ..ValueBoxStyle::new(Some(id), color, VALUE_PADDING) };
    if editable {
        foundation_value_text_box(ui, rect, text, style, None)
    } else {
        foundation_value_text_box(ui, rect, &mut text.as_str(), style, None)
    }
}

/// An unset String ID is an empty buffer with a visual NONE placeholder.
pub(in crate::app) fn foundation_string_id_value_cell(
    ui: &mut Ui, text: &mut String, width: f32, id: egui::Id, editable: bool, invalid: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, BUTTON_HEIGHT), Sense::hover());
    let invalid = invalid && !text.is_empty();
    let color = if invalid { invalid_value_text() } else { text_dark() };
    let state = if invalid { InputState::Invalid } else { InputState::Normal };
    let style =
        ValueBoxStyle { state, string_id_placeholder: true, ..ValueBoxStyle::new(Some(id), color, VALUE_PADDING) };
    if editable {
        foundation_value_text_box(ui, rect, text, style, None)
    } else {
        foundation_value_text_box(ui, rect, &mut text.as_str(), style, None)
    }
}

/// Space between a value box's left edge and its text.
const VALUE_PADDING: f32 = 4.0;

/// How a value box looks: its widget id, text colour and left padding, its
/// input state, the note at its right edge, the NONE an empty string id
/// shows, and its corners.
#[derive(Clone, Copy)]
struct ValueBoxStyle<'a> {
    id: Option<egui::Id>,
    color: Color32,
    left_padding: f32,
    state: InputState,
    /// Drawn small at the box's right edge, in the state's colour.
    status: Option<&'a str>,
    /// An empty box shows NONE, as an unset string id does.
    string_id_placeholder: bool,
    corners: egui::CornerRadius,
}

impl ValueBoxStyle<'_> {
    /// A plain box: normal state, no note, no placeholder, the shared corners.
    fn new(id: Option<egui::Id>, color: Color32, left_padding: f32) -> Self {
        Self {
            id,
            color,
            left_padding,
            state: InputState::Normal,
            status: None,
            string_id_placeholder: false,
            corners: crate::app::ui_kit::INPUT_CORNER_RADIUS,
        }
    }
}

/// The one value box every editable and read-only value cell draws: the same
/// border, font, padding and find highlighting either way. A read-only box is
/// given an immutable `&str`, which keeps selection, focus and copying but
/// drops typing, paste, cut and deletion, and is greyed.
fn foundation_value_text(
    ui: &mut Ui,
    rect: egui::Rect,
    text: &mut dyn egui::TextBuffer,
    id: Option<egui::Id>,
    color: Color32,
    left_padding: f32,
) -> egui::Response {
    foundation_value_text_box(ui, rect, text, ValueBoxStyle::new(id, color, left_padding), None)
}

fn foundation_value_text_box(
    ui: &mut Ui,
    rect: egui::Rect,
    text: &mut dyn egui::TextBuffer,
    style: ValueBoxStyle<'_>,
    show: Option<ShowTextEdit<'_>>,
) -> egui::Response {
    let ValueBoxStyle { id, color, left_padding, state, status, string_id_placeholder, corners } = style;
    crate::app::ui_kit::read_only_input_scope(ui, !text.is_mutable(), |ui| {
        // Fade the whole box, preserving validation hues and selectable text.
        // The state comes from the caller, not from its fill colour: a theme
        // may give a warning and an error the same background.
        let read_only = !text.is_mutable();
        let status_color = if state == InputState::Warning { unapplied_value_text() } else { invalid_value_text() };
        let appearance = input_appearance(ui, state, read_only, false);
        ui.painter().rect_filled(rect, corners, appearance.fill);
        let font_id = ui.style().text_styles[&TextStyle::Monospace].clone();
        let status = status.map(|status| ui.painter().layout_no_wrap(status.to_owned(), FontId::proportional(11.0), status_color));
        let right_padding = 4.0 + status.as_ref().map_or(0.0, |galley| galley.size().x + 8.0);
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap_width: f32| {
            findable_galley(ui, text.as_str(), font_id.clone(), color, FindTargetKind::Value)
        };
        // A frame of our own, so egui doesn't draw a different one for a buffer
        // it can't change; egui ignores `.margin()` once a frame is given.
        let mut edit = crate::app::ui_kit::singleline_text_edit(text)
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                left: left_padding as i8,
                right: right_padding.ceil() as i8,
                top: 2,
                bottom: 2,
            }))
            .font(font_id.clone())
            .text_color(color)
            .vertical_align(egui::Align::Center)
            .clip_text(true)
            .layouter(&mut layouter);
        if let Some(id) = id {
            edit = edit.id(id);
        }
        let response = match show {
            // Laid out as `put` lays out a widget.
            Some(show) => {
                let layout = egui::Layout::centered_and_justified(egui::Direction::TopDown);
                let builder = egui::UiBuilder::new().max_rect(rect).layout(layout);
                ui.scope_builder(builder, |ui| edit.show_through(ui, show).response.response).inner
            }
            None => ui.put(rect, edit),
        };
        // NONE is painted here rather than as egui's hint: egui draws a hint in
        // the UI's weak-text colour, and setting that for one box copied the
        // whole style, every frame, for every unset string id on screen.
        // Read again: a box typed into this frame is no longer empty.
        if string_id_placeholder && text.as_str().is_empty() {
            let hint = placeholder_text("NONE");
            ui.painter().with_clip_rect(rect.shrink(1.0)).text(
                egui::pos2(rect.left() + left_padding, rect.center().y),
                egui::Align2::LEFT_CENTER,
                hint.text(),
                font_id.clone(),
                text_dark().gamma_multiply(0.5),
            );
        }
        let appearance = input_appearance(ui, state, read_only, response.has_focus());
        ui.painter().rect_stroke(rect, corners, appearance.stroke, egui::StrokeKind::Inside);
        if let Some(status) = status {
            ui.painter().with_clip_rect(rect.shrink(1.0)).galley(
                egui::pos2(rect.right() - 4.0 - status.size().x, rect.center().y - status.size().y * 0.5),
                status, status_color);
        }
        response
    })
}

/// Room a tag reference row keeps beside its value for the action buttons.
const REFERENCE_ACTIONS_WIDTH: f32 = 260.0;

/// The width of a tag reference row's value box: what the row leaves after
/// its label and actions, kept between 300 and 520.
pub(in crate::app) fn shared_tag_reference_value_width(ui: &Ui) -> f32 {
    (ui.available_width() - FOUNDATION_LABEL_WIDTH - REFERENCE_ACTIONS_WIDTH).clamp(300.0, 520.0)
}

fn tag_reference_icon_footprint() -> f32 {
    3.0 + 16.0 + 3.0
}

fn paint_tag_reference_icon(ui: &Ui, rect: egui::Rect, icon: TagIcon) {
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 3.0 + 8.0, rect.center().y),
        Vec2::splat(16.0),
    );
    tag_icon_image(ui.ctx(), icon, icon_rect.width())
        .fit_to_exact_size(icon_rect.size())
        .paint_at(ui, icon_rect);
}

/// A tag reference's box: its width, its group's icon, and whether the tag
/// it names is missing on disk.
#[derive(Clone, Copy)]
pub(super) struct TagReferenceBox {
    pub(super) width: f32,
    pub(super) icon: TagIcon,
    pub(super) missing: bool,
}

pub(super) fn foundation_tag_reference_input_cell_colored(
    ui: &mut Ui,
    mut text: &str,
    reference: TagReferenceBox,
    color: Color32,
    hover: Option<&str>,
    show_hover_text: bool,
) -> egui::Response {
    let TagReferenceBox { width, icon, missing } = reference;
    crate::app::ui_kit::read_only_input_scope(ui, true, |ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
        let response = foundation_value_text_box(
            ui,
            rect,
            &mut text,
            ValueBoxStyle {
                state: if missing { InputState::Invalid } else { InputState::Normal },
                status: missing.then_some("missing"),
                ..ValueBoxStyle::new(
                    None,
                    if missing { invalid_value_text() } else { color },
                    tag_reference_icon_footprint(),
                )
            },
            None,
        );
        paint_tag_reference_icon(ui, rect, icon);
        if response.hovered() && show_hover_text {
            return response.on_hover_text(hover.unwrap_or(text));
        }
        response
    })
}

/// A tag reference's text box, with `completion`'s list under it when the
/// [`Offer`] holds. Returns the box's response and the row picked from the
/// list.
pub(super) fn foundation_tag_reference_text_edit_cell(
    ui: &mut Ui,
    text: &mut String,
    reference: TagReferenceBox,
    id: egui::Id,
    rejected: Option<(&str, &str)>,
    completion: Option<(&TagPathCompletion<'_>, &Offer)>,
) -> (egui::Response, Option<Picked>) {
    let TagReferenceBox { width, icon, missing } = reference;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let mut picked = None;
    let picked_slot = &mut picked;
    let mut show = completion.map(|(completion, offer)| {
        move |ui: &mut Ui, edit: egui::TextEdit<'_>| {
            let (output, row) = completion.show(ui, id, edit, offer);
            *picked_slot = row;
            output
        }
    });
    let response = foundation_value_text_box(
        ui,
        rect,
        text,
        ValueBoxStyle {
            state: if rejected.is_some() { InputState::Warning } else if missing { InputState::Invalid } else { InputState::Normal },
            status: if let Some((label, _)) = rejected { Some(label) } else { missing.then_some("missing") },
            ..ValueBoxStyle::new(
                Some(id),
                if missing && rejected.is_none() { invalid_value_text() } else { text_dark() },
                tag_reference_icon_footprint(),
            )
        },
        show.as_mut().map(|show| show as ShowTextEdit<'_>),
    );
    paint_tag_reference_icon(ui, rect, icon);
    let response = if let Some((_, reason)) = rejected {
        response.on_hover_text(format!("{reason}\nThis text was not applied. Saving keeps the last accepted reference.\nCorrect the value, or press Esc in this field to restore the accepted value."))
    } else if missing {
        response.on_hover_text("Referenced tag not found on disk")
    } else {
        response
    };
    (response, picked)
}

pub(in crate::app) fn foundation_value_width(ui: &Ui, value: &str, available: f32) -> f32 {
    // Match the input's font and padding. Character-count bands caused short
    // identifiers to jump to a wider box despite fitting the normal width.
    let font = ui.style().text_styles[&TextStyle::Monospace].clone();
    let text_width = ui.painter().layout_no_wrap(value.to_owned(), font, text_dark()).size().x;
    (text_width + 2.0 * VALUE_PADDING + 2.0).max(180.0).min(available.max(1.0))
}

/// A flags value's bits and its option names, borrowed from the value (block
/// flags carry no names of their own).
pub(in crate::app) fn flag_value_parts(value: &TagFieldData) -> Option<(u64, &[(u32, String)])> {
    match value {
        TagFieldData::ByteFlags { value, names } => Some((*value as u64, names)),
        TagFieldData::WordFlags { value, names } => Some((*value as u64, names)),
        TagFieldData::LongFlags { value, names } => Some((*value as u32 as u64, names)),
        TagFieldData::ByteBlockFlags(value) => Some((*value as u64, &[])),
        TagFieldData::WordBlockFlags(value) => Some((*value as u64, &[])),
        TagFieldData::LongBlockFlags(value) => Some((*value as u32 as u64, &[])),
        _ => None,
    }
}

pub(in crate::app) fn foundation_value_parts(
    value: &TagFieldData,
) -> Option<Vec<(String, String)>> {
    let pair = |a: &str, av: String, b: &str, bv: String| {
        Some(vec![(a.to_owned(), av), (b.to_owned(), bv)])
    };
    let triple = |a: &str, av: String, b: &str, bv: String, c: &str, cv: String| {
        Some(vec![
            (a.to_owned(), av),
            (b.to_owned(), bv),
            (c.to_owned(), cv),
        ])
    };
    match value {
        TagFieldData::Point2d(p) => pair("x", p.x.to_string(), "y", p.y.to_string()),
        TagFieldData::Rectangle2d(r) => Some(vec![
            ("top".to_owned(), r.top.to_string()),
            ("left".to_owned(), r.left.to_string()),
            ("bottom".to_owned(), r.bottom.to_string()),
            ("right".to_owned(), r.right.to_string()),
        ]),
        TagFieldData::RealPoint2d(p) => pair("x", fmt_real(p.x), "y", fmt_real(p.y)),
        TagFieldData::RealPoint3d(p) => {
            triple("x", fmt_real(p.x), "y", fmt_real(p.y), "z", fmt_real(p.z))
        }
        TagFieldData::RealVector2d(v) => pair("i", fmt_real(v.i), "j", fmt_real(v.j)),
        TagFieldData::RealVector3d(v) => {
            triple("i", fmt_real(v.i), "j", fmt_real(v.j), "k", fmt_real(v.k))
        }
        TagFieldData::RealQuaternion(q) => Some(vec![
            ("i".to_owned(), fmt_real(q.i)),
            ("j".to_owned(), fmt_real(q.j)),
            ("k".to_owned(), fmt_real(q.k)),
            ("w".to_owned(), fmt_real(q.w)),
        ]),
        // Angles, so `fmt_angle` like every other angle-typed value. This path
        // draws the read-only copy of a field the editable path renders with
        // `foundation_editable_component_parts`; the two used to disagree, so a
        // euler field in a read-only tag showed radians while the same field in
        // a loose one showed degrees.
        TagFieldData::RealEulerAngles2d(e) => {
            pair("yaw", fmt_angle(e.yaw), "pitch", fmt_angle(e.pitch))
        }
        TagFieldData::RealEulerAngles3d(e) => Some(vec![
            ("yaw".to_owned(), fmt_angle(e.yaw)),
            ("pitch".to_owned(), fmt_angle(e.pitch)),
            ("roll".to_owned(), fmt_angle(e.roll)),
        ]),
        TagFieldData::RealPlane2d(p) => {
            triple("i", fmt_real(p.i), "j", fmt_real(p.j), "d", fmt_real(p.d))
        }
        TagFieldData::RealPlane3d(p) => Some(vec![
            ("i".to_owned(), fmt_real(p.i)),
            ("j".to_owned(), fmt_real(p.j)),
            ("k".to_owned(), fmt_real(p.k)),
            ("d".to_owned(), fmt_real(p.d)),
        ]),
        TagFieldData::ShortIntegerBounds(b) => {
            pair("low", b.lower.to_string(), "high", b.upper.to_string())
        }
        TagFieldData::AngleBounds(b) => pair("low", fmt_angle(b.lower), "high", fmt_angle(b.upper)),
        TagFieldData::RealBounds(b) | TagFieldData::FractionBounds(b) => {
            pair("low", fmt_real(b.lower), "high", fmt_real(b.upper))
        }
        _ => None,
    }
}

pub(in crate::app) fn foundation_bounds_values(value: &TagFieldData) -> Option<(String, String)> {
    match value {
        TagFieldData::ShortIntegerBounds(b) => Some((b.lower.to_string(), b.upper.to_string())),
        TagFieldData::AngleBounds(b) => Some((fmt_angle(b.lower), fmt_angle(b.upper))),
        TagFieldData::RealBounds(b) | TagFieldData::FractionBounds(b) => {
            Some((fmt_real(b.lower), fmt_real(b.upper)))
        }
        _ => None,
    }
}

pub(in crate::app) fn foundation_editable_component_parts(
    value: &TagFieldData,
) -> Option<Vec<(String, String)>> {
    match value {
        TagFieldData::Point2d(p) => Some(vec![
            ("x".to_owned(), p.x.to_string()),
            ("y".to_owned(), p.y.to_string()),
        ]),
        TagFieldData::RealPoint2d(p) => Some(vec![
            ("x".to_owned(), fmt_real(p.x)),
            ("y".to_owned(), fmt_real(p.y)),
        ]),
        TagFieldData::RealPoint3d(p) => Some(vec![
            ("x".to_owned(), fmt_real(p.x)),
            ("y".to_owned(), fmt_real(p.y)),
            ("z".to_owned(), fmt_real(p.z)),
        ]),
        TagFieldData::RealVector2d(v) => Some(vec![
            ("i".to_owned(), fmt_real(v.i)),
            ("j".to_owned(), fmt_real(v.j)),
        ]),
        TagFieldData::RealVector3d(v) => Some(vec![
            ("i".to_owned(), fmt_real(v.i)),
            ("j".to_owned(), fmt_real(v.j)),
            ("k".to_owned(), fmt_real(v.k)),
        ]),
        TagFieldData::RealQuaternion(q) => Some(vec![
            ("i".to_owned(), fmt_real(q.i)),
            ("j".to_owned(), fmt_real(q.j)),
            ("k".to_owned(), fmt_real(q.k)),
            ("w".to_owned(), fmt_real(q.w)),
        ]),
        // Euler angles are radians on disk too, and are edited in degrees.
        TagFieldData::RealEulerAngles2d(e) => Some(vec![
            ("yaw".to_owned(), fmt_angle(e.yaw)),
            ("pitch".to_owned(), fmt_angle(e.pitch)),
        ]),
        TagFieldData::RealEulerAngles3d(e) => Some(vec![
            ("yaw".to_owned(), fmt_angle(e.yaw)),
            ("pitch".to_owned(), fmt_angle(e.pitch)),
            ("roll".to_owned(), fmt_angle(e.roll)),
        ]),
        _ => None,
    }
}

/// Export a block's elements as tab-separated rows (header = leaf scalar field
/// names; one row per element). Nested block/struct fields are omitted (flat
/// export). Tabs/newlines in values are flattened to spaces so columns align.
/// Cells hold [`editable_value_text`], so Paste TSV reads them back.
pub(in crate::app) fn block_to_tsv(block: &TagBlock<'_>, names: &TagNameIndex) -> String {
    elements_to_tsv(block.len(), names, |index| block.element(index))
}

/// TSV export for a fixed-size array (read-only — arrays have no clipboard
/// snapshot, but their values can still be copied out).
pub(in crate::app) fn array_to_tsv(
    array: &blam_tags::TagArray<'_>,
    names: &TagNameIndex,
) -> String {
    elements_to_tsv(array.len(), names, |index| array.element(index))
}

/// Shared TSV body: header row of leaf scalar field names, one row per element.
fn elements_to_tsv<'a>(
    count: usize,
    names: &TagNameIndex,
    get: impl Fn(usize) -> Option<TagStruct<'a>>,
) -> String {
    let Some(first) = get(0) else {
        return String::new();
    };
    let columns: Vec<String> = first
        .fields()
        .filter(is_tsv_leaf)
        .map(|field| clean_field_name(field.name()))
        .collect();
    if columns.is_empty() {
        return String::new();
    }
    let mut out = columns.join("\t");
    for index in 0..count {
        out.push('\n');
        if let Some(element) = get(index) {
            let cells: Vec<String> = element
                .fields()
                .filter(is_tsv_leaf)
                .filter_map(|field| {
                    field
                        .value()
                        .map(|value| tsv_cell(&editable_value_text(names, &field, &value)))
                })
                .collect();
            out.push_str(&cells.join("\t"));
        }
    }
    out
}

/// Whether a field is a column of Copy Block as TSV and of Paste TSV: a
/// scalar value the editor shows. Export and import share it so they can't
/// drift; a hidden value (a `custom` marker) would only export as text the
/// paste then refuses.
fn is_tsv_leaf(field: &TagField<'_>) -> bool {
    field.as_block().is_none()
        && field.as_struct().is_none()
        && field.value().is_some_and(|value| !is_hidden_value(&value))
}

/// One TSV cell: tabs and line breaks become spaces. A bare carriage return
/// counts as a line break too, since spreadsheets and the TSV paste both read
/// it as the end of a row.
fn tsv_cell(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

/// Leaf scalar columns of a block element as `(clean name, path segment)`
/// pairs — the inverse of [`block_to_tsv`]'s header, used by TSV import to map a
/// pasted column header back to the field path segment to write.
///
/// The segment is the resolvable `name#ordinal` the editor itself writes. The
/// stored name alone resolves to the first sibling of that name, and a name
/// whose markup reads as path grammar (`[range]`, `#help`) can fail to resolve.
pub(in crate::app) fn block_leaf_columns(block: &TagBlock<'_>) -> Vec<(String, String)> {
    let Some(first) = block.element(0) else {
        return Vec::new();
    };
    first
        .fields()
        .filter(is_tsv_leaf)
        .map(|field| {
            (
                clean_field_name(field.name()),
                crate::core::document::value::append_field_path_for("", &field),
            )
        })
        .collect()
}

/// A value as the text its row's edit box would hold, which is what the field's
/// parser reads back. Copy Block as TSV writes this so a copied block pastes
/// back into the same values: the read-only summary forms (`1 (name)`,
/// `0x0003 [a, b]`, `x=1, y=2`, `data [N bytes]`) are for reading, and the edit
/// parser refuses every one of them.
///
/// An enum is written by option name when that name reads back as the same
/// option (two options can share a name), else by its index. Types no row can
/// edit fall back to the summary text.
pub(in crate::app) fn editable_value_text(
    names: &TagNameIndex,
    field: &TagField<'_>,
    value: &TagFieldData,
) -> String {
    if let Some(parts) = foundation_editable_component_parts(value) {
        let texts = parts.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>();
        return components_input(&texts);
    }
    if let Some((lower, upper)) = foundation_bounds_values(value) {
        return bounds_input(&lower, &upper);
    }
    if let Some(parts) = color_channel_parts(value) {
        let texts = parts.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>();
        return components_input(&texts);
    }
    match value {
        TagFieldData::CharEnum { value: index, name } => enum_text(field, *index as i64, name.as_deref()),
        TagFieldData::ShortEnum { value: index, name } => enum_text(field, *index as i64, name.as_deref()),
        TagFieldData::LongEnum { value: index, name } => enum_text(field, *index as i64, name.as_deref()),
        TagFieldData::ByteFlags { value: mask, .. } => format!("0x{mask:02X}"),
        TagFieldData::WordFlags { value: mask, .. } => format!("0x{mask:04X}"),
        TagFieldData::LongFlags { value: mask, .. } => format!("0x{:08X}", *mask as u32),
        TagFieldData::ByteBlockFlags(mask) => format!("0x{mask:02X}"),
        TagFieldData::WordBlockFlags(mask) => format!("0x{mask:04X}"),
        TagFieldData::LongBlockFlags(mask) => format!("0x{:08X}", *mask as u32),
        TagFieldData::Data(bytes) => crate::core::document::value::encode_hex(bytes),
        // Strings as stored: the summary quotes them, and trimming quotes off
        // would also eat any the string itself starts or ends with.
        TagFieldData::String(text) | TagFieldData::LongString(text) => text.clone(),
        _ => format_foundation_scalar_value(names, value),
    }
}

/// An enum cell: the option's name when it parses back to `index`, else the
/// index itself.
fn enum_text(field: &TagField<'_>, index: i64, name: Option<&str>) -> String {
    name.filter(|name| {
        crate::core::document::value::parse_enum_value(field, name).ok() == Some(index as i32)
    })
    .map(str::to_owned)
    .unwrap_or_else(|| index.to_string())
}

pub(in crate::app) fn format_foundation_scalar_value(
    names: &TagNameIndex,
    value: &TagFieldData,
) -> String {
    match value {
        // Radians on disk, degrees in the editor — see `fmt_angle`.
        TagFieldData::Angle(v) => fmt_angle(*v),
        TagFieldData::Real(v) | TagFieldData::RealSlider(v) | TagFieldData::RealFraction(v) => {
            fmt_real(*v)
        }
        TagFieldData::RealRgbColor(c) => format!(
            "r {}  g {}  b {}",
            fmt_real(c.red),
            fmt_real(c.green),
            fmt_real(c.blue)
        ),
        TagFieldData::RealArgbColor(c) => format!(
            "a {}  r {}  g {}  b {}",
            fmt_real(c.alpha),
            fmt_real(c.red),
            fmt_real(c.green),
            fmt_real(c.blue)
        ),
        TagFieldData::RealHsvColor(c) => format!(
            "h {}  s {}  v {}",
            fmt_real(c.hue),
            fmt_real(c.saturation),
            fmt_real(c.value)
        ),
        TagFieldData::RealAhsvColor(c) => format!(
            "a {}  h {}  s {}  v {}",
            fmt_real(c.alpha),
            fmt_real(c.hue),
            fmt_real(c.saturation),
            fmt_real(c.value)
        ),
        // A string is its own text: the display form quotes it, and taking
        // those quotes off again would take the string's own leading and
        // trailing quotes with them, which an edit then wrote back.
        TagFieldData::String(text) | TagFieldData::LongString(text) => text.clone(),
        _ => trim_formatted_value(&format_value(names, value, false)),
    }
}

/// A real value as editable text.
///
/// The shortest decimal that reads back as the same `f32`, which is both tidy
/// (`0.3`, `70`, `50000`) and lossless, with one exception: `-0.0` is shown as
/// `0`, which reads back as `+0.0` when typed. A row with several boxes writes
/// an untouched box as the stored component, not its text
/// (`committed_component`), so an untouched `-0.0` beside an edited box stays
/// `-0.0`. It used to truncate to two decimals — and
/// because this same text seeds the edit box, committing a field wrote the
/// truncation back: anything under 0.01 displayed as `0` and became `0` the moment
/// it was touched.
pub(in crate::app) fn fmt_real(value: f32) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let text = format!("{value}");
    if text == "-0" { "0".to_owned() } else { text }
}

/// How many significant digits an angle is shown to.
///
/// Guerilla's six, so a value edited in one tool and read in the other agrees
/// digit for digit.
const ANGLE_SIGNIFICANT_DIGITS: i32 = 6;

/// An angle-typed value as editable text, in whichever unit is selected.
///
/// Angle fields — `angle`, `angle_bounds`, `real_euler_angles_2d/3d` — hold
/// radians on disk, and every Halo tool presents them in degrees; the field names
/// themselves say `:degrees`. Showing the stored radians instead made a
/// `0.01 degrees` field read as `0` (0.000175 rad, below the old two-decimal
/// display) and, worse, made a `0.15` typed into a box labelled degrees mean
/// 0.15 *radians* — 8.59°, fifty-seven times what was asked for. So degrees are
/// the default, and [`crate::core::format::set_angles_in_degrees`] turns them off for
/// anyone who wants to see what is actually stored.
///
/// Degrees are rounded to six significant digits rather than round-tripped
/// exactly, because the conversion itself is inexact: 20° stored is
/// `0.34906584`, which comes back as 19.999998. Six digits shows that as `20`,
/// and repeated edits are stable; an untouched box of a multi-box angle row is
/// written back as the stored radians, not this text, so editing one angle leaves
/// its siblings' bytes alone. **Radians get no such rounding** — nothing is
/// converted, so the shortest decimal that reads back as the same `f32` is both
/// exact and stable, and rounding 0.15 rad to six digits of *radians* would be
/// a precision loss with nothing to buy it.
pub(in crate::app) fn fmt_angle(radians: f32) -> String {
    if !crate::core::format::angles_in_degrees() {
        return fmt_real(radians);
    }
    let degrees = radians.to_degrees();
    if !degrees.is_finite() {
        return degrees.to_string();
    }
    if degrees == 0.0 {
        return "0".to_owned();
    }
    // Enough decimals to leave six significant digits, whatever the magnitude:
    // 1440.00 for a big one, 0.000123456 for a small one. Below 1e-4 degrees
    // that would take more than nine decimals, so the text turns scientific
    // (1.23456e-6), which still keeps six digits and parses back.
    let exponent = degrees.abs().log10().floor() as i32;
    if exponent < -4 {
        let precision = (ANGLE_SIGNIFICANT_DIGITS - 1) as usize;
        let text = format!("{degrees:.precision$e}");
        let Some((mantissa, power)) = text.split_once('e') else { return text; };
        let mantissa = if mantissa.contains('.') { mantissa.trim_end_matches('0').trim_end_matches('.') } else { mantissa };
        return format!("{mantissa}e{power}");
    }
    let decimals = (ANGLE_SIGNIFICANT_DIGITS - 1 - exponent).max(0) as usize;
    let mut text = format!("{degrees:.decimals$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" { "0".to_owned() } else { text }
}

/// Whether a field's value is never shown. Custom fields are markers for the
/// games' own editors (hide groups, filters, Sapien hooks) that nothing here
/// draws, so they would only ever show as an empty `custom [0 bytes]` box.
pub(in crate::app) fn is_hidden_value(value: &TagFieldData) -> bool {
    matches!(value, TagFieldData::Custom(_))
}

pub(in crate::app) fn draw_resource(
    ui: &mut Ui,
    name: &str,
    resource: TagResource<'_>,
    scope: FieldScope<'_>,
    edit: &mut FieldEditContext<'_>,
) {
    let FieldScope { depth, .. } = scope;
    let kind = match resource.kind() {
        TagResourceKind::Null => "null",
        TagResourceKind::Exploded => "exploded",
        TagResourceKind::Xsync => "xsync",
    };
    draw_foundation_bar(
        ui,
        &format!("{}    pageable resource ({kind})", clean_field_name(name)),
        depth,
        false,
        |ui| {
            draw_foundation_text_row(
                ui,
                "inline bytes",
                &crate::core::format::hex_bytes(resource.inline_bytes()),
                "bytes",
            );
            if let Some(payload) = resource.exploded_payload() {
                draw_foundation_text_row(
                    ui,
                    "exploded payload",
                    &format!("{} bytes", payload.len()),
                    "bytes",
                );
            }
            if let Some(payload) = resource.xsync_payload() {
                draw_foundation_text_row(
                    ui,
                    "xsync payload",
                    &format!("{} bytes", payload.len()),
                    "bytes",
                );
            }
            if resource.xsync_state().is_some() {
                draw_foundation_text_row(
                    ui,
                    "hydration",
                    "hydrated from XSync state",
                    "xsync",
                );
            }
            if let Some(nested) = resource.as_struct() {
                ui.separator();
                draw_struct_fields_inline(
                    ui,
                    nested,
                    FieldScope { depth: depth + 1, ..scope },
                    edit,
                );
            }
        },
    );
}

/// Keep the popup's outer frame exactly as wide as its selector button.
pub(in crate::app) fn picker_popup_width(ui: &mut Ui, response: &egui::Response) {
    let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
    ui.set_width((response.rect.width() - margin).max(1.0));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

/// Shared search field for entry pickers, with an inline clear control.
pub(in crate::app) fn picker_search_field(
    ui: &mut Ui,
    filter: &mut String,
    hint: &str,
    just_opened: bool,
) -> bool {
    let search = ui.add(
        crate::app::ui_kit::singleline_text_edit(filter)
            .hint_text(placeholder_text(hint))
            .desired_width(ui.available_width())
            .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
            .margin(egui::Margin {
                left: 4,
                right: 28,
                top: 2,
                bottom: 2,
            }),
    );
    let mut changed = search.changed();
    if just_opened {
        search.request_focus();
    }
    if !filter.is_empty() {
        // egui's (0.36 and later) response rect already includes the text edit's margin.
        let field_rect = search.rect;
        let clear = search_clear_control(ui, field_rect, search.id.with("clear_search"));
        if clear.clicked() {
            filter.clear();
            search.request_focus();
            changed = true;
        }
    }
    changed
}

/// Give results their own height budget instead of the popup's remembered
/// height. This lets a filtered popup grow again as the search is cleared.
pub(in crate::app) fn picker_results<R>(
    ui: &mut Ui,
    max_height: f32,
    filter_changed: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let height = max_height.min((ui.ctx().content_rect().height() - 80.0).max(32.0));
    let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        let mut scroll = ScrollArea::vertical()
            .id_salt("picker_results")
            .auto_shrink([false, true])
            .max_height(height);
        if filter_changed {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll.show(ui, |ui| {
            style_list_menu(ui);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), add_contents).inner
        }).inner
    })
    .inner
}

/// Shared picker button with a muted total beside the dropdown arrow: `(…)`
/// while `count` is not yet known.
///
/// The button's id comes from `popup_id`, not from the next auto id where
/// it is drawn: a press is matched to the last frame's widgets, and an auto
/// id moves when anything before the button comes or goes, which handed
/// the click to another picker, or to none.
pub(in crate::app) fn picker_button(
    ui: &mut Ui,
    popup_id: egui::Id,
    label: &str,
    count: Option<usize>,
    width: f32,
    foreground: Color32,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .scope_builder(egui::UiBuilder::new().scope_id(popup_id.with("picker_button")), |ui| {
            if !enabled {
                ui.disable();
            }
            crate::app::ui_kit::with_open_dropdown_visuals(ui, Some(popup_id), |ui| {
                ui.add_sized(Vec2::new(width, BUTTON_HEIGHT), egui::Button::new(""))
            })
        })
        .inner;
    let foreground = if !enabled || !ui.is_enabled() {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    } else {
        foreground
    };
    let count_label = count.map_or_else(|| "(…)".to_owned(), |count| format!("({count})"));
    let count_font = TextStyle::Small.resolve(ui.style());
    let count_width = ui
        .painter()
        .layout_no_wrap(count_label.clone(), count_font.clone(), foreground)
        .size()
        .x;
    ui.painter().text(
        response.rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        truncate_for_cell(label, response.rect.width() - 42.0 - count_width),
        TextStyle::Button.resolve(ui.style()),
        foreground,
    );
    let arrow_rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.right() - 12.0, response.rect.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, ButtonIcon::Down, arrow_rect, foreground);
    let count_pos = egui::pos2(arrow_rect.left() - 5.0, response.rect.center().y);
    ui.painter().text(
        count_pos,
        Align2::RIGHT_CENTER,
        count_label,
        count_font,
        foreground.gamma_multiply(0.5),
    );
    let count_hover = ui.interact(
        egui::Rect::from_center_size(
            count_pos - egui::vec2(count_width * 0.5, 0.0),
            Vec2::new(count_width, response.rect.height()),
        ),
        popup_id.with("entry_count"),
        Sense::hover(),
    );
    if count_hover.hovered() {
        count_hover.on_hover_text(count.map_or_else(
            || "Not listed yet".to_owned(),
            |count| format!("{count} entries"),
        ));
    }
    response
}

/// A searchable picker's button: what [`picker_button`] draws.
#[derive(Clone, Copy)]
pub(in crate::app) struct PickerButton<'a> {
    /// The popup's id, from a stable salt (never an auto id or the label);
    /// the button's id and the search text's key are derived from it.
    pub(in crate::app) popup_id: egui::Id,
    pub(in crate::app) label: &'a str,
    pub(in crate::app) count: Option<usize>,
    pub(in crate::app) width: f32,
    pub(in crate::app) foreground: Color32,
    pub(in crate::app) enabled: bool,
}

/// What a searchable picker's popup shows around its rows.
#[derive(Clone, Copy)]
pub(in crate::app) struct PickerSearch<'a> {
    /// The search text is kept in temp data under `popup_id.with(salt)`.
    pub(in crate::app) salt: &'static str,
    pub(in crate::app) hint: &'a str,
    /// The tallest the rows grow before they scroll.
    pub(in crate::app) max_height: f32,
    /// Shown when no row is shown.
    pub(in crate::app) empty: &'a str,
    /// Whether each opening starts unfiltered rather than with the search
    /// last typed.
    pub(in crate::app) clear_on_open: bool,
}

/// What a searchable picker's rows are drawn against: the search, and
/// whether the popup opened this frame.
pub(in crate::app) struct PickerRows {
    pub(in crate::app) popup_id: egui::Id,
    /// The search as typed.
    pub(in crate::app) filter: String,
    /// The search trimmed and lowercased, once for every row.
    pub(in crate::app) query: String,
    pub(in crate::app) just_opened: bool,
}

impl PickerRows {
    /// Whether `text` matches the search: everything matches an empty one.
    pub(in crate::app) fn matches(&self, text: &str) -> bool {
        self.query.is_empty() || text.to_lowercase().contains(&self.query)
    }

    /// [`Self::matches`] for text already lowercased.
    pub(in crate::app) fn matches_lower(&self, lower: &str) -> bool {
        self.query.is_empty() || lower.contains(&self.query)
    }

    /// Settle a drawn row: on the opening frame of an unfiltered list the
    /// selected row scrolls into view, and a click closes the popup. Returns
    /// whether it was picked.
    pub(in crate::app) fn pick(&self, ui: &Ui, row: &egui::Response, selected: bool) -> bool {
        if self.just_opened && self.query.is_empty() && selected {
            row.scroll_to_me(Some(egui::Align::Center));
        }
        if row.clicked() {
            egui::Popup::close_id(ui.ctx(), self.popup_id);
            return true;
        }
        false
    }
}

/// What a searchable picker did this frame.
pub(in crate::app) struct PickerOutput<T> {
    /// The button's response.
    pub(in crate::app) response: egui::Response,
    /// The row picked, if one was.
    pub(in crate::app) choice: Option<T>,
    /// Whether the popup was open as it drew (before a pick closed it), which
    /// [`dropdown_wheel_delta`] takes so an open list's wheel scrolls it.
    pub(in crate::app) popup_open: bool,
}

/// The popup under a picker's `response`, open while `popup_id` is open in
/// memory: the search field, then `rows` in a scroll area of their own, then
/// `search.empty` when `rows` reports showing none. `rows` returns the row
/// picked, if any, and how many rows it showed.
pub(in crate::app) fn picker_popup<T>(
    response: &egui::Response,
    popup_id: egui::Id,
    just_opened: bool,
    search: PickerSearch<'_>,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> Option<T> {
    let mut choice = None;
    // Open while its id is open in memory, as the button toggles it; left
    // alone, a popup built from a response is always open.
    egui::Popup::from_response(response)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            picker_popup_width(ui, response);
            let filter_id = popup_id.with(search.salt);
            let mut filter = if search.clear_on_open && just_opened {
                String::new()
            } else {
                ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default()
            };
            let changed = picker_search_field(ui, &mut filter, search.hint, just_opened);
            ui.data_mut(|data| data.insert_temp(filter_id, filter.clone()));
            ui.separator();
            let query = filter.trim().to_lowercase();
            let context = PickerRows { popup_id, filter, query, just_opened };
            picker_results(ui, search.max_height, changed, |ui| {
                let (picked, shown) = rows(ui, &context);
                if shown == 0 {
                    ui.label(RichText::new(search.empty).color(subtle_dark()));
                }
                choice = picked;
            });
        });
    choice
}

/// A picker: [`picker_button`], which toggles a [`picker_popup`] under it.
pub(in crate::app) fn searchable_picker<T>(
    ui: &mut Ui,
    button: PickerButton<'_>,
    search: PickerSearch<'_>,
    rows: impl FnOnce(&mut Ui, &PickerRows) -> (Option<T>, usize),
) -> PickerOutput<T> {
    let PickerButton { popup_id, label, count, width, foreground, enabled } = button;
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let response = picker_button(ui, popup_id, label, count, width, foreground, enabled);
    let just_opened = response.clicked() && !open;
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup_id);
    }
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let choice = picker_popup(&response, popup_id, just_opened, search, rows);
    PickerOutput { response, choice, popup_open }
}

/// The same edge-aligned, muted clear control for custom search pills and pickers.
pub(in crate::app) fn search_clear_control(
    ui: &mut Ui,
    field_rect: egui::Rect,
    id: egui::Id,
) -> egui::Response {
    let clear_rect = egui::Rect::from_center_size(
        egui::pos2(field_rect.right() - 10.0, field_rect.center().y),
        Vec2::splat(20.0),
    );
    search_clear_control_at(ui, clear_rect, id)
}

pub(in crate::app) fn search_clear_control_at(
    ui: &mut Ui,
    clear_rect: egui::Rect,
    id: egui::Id,
) -> egui::Response {
    // The tabs' close button, hover and all.
    let clear = ui
        .interact(clear_rect, id, Sense::click())
        .on_hover_text("Clear search");
    crate::app::ui_kit::paint_close_control(ui, &clear);
    clear
}

/// Shared flags-list geometry; the containing editor chooses the panel width.
pub(in crate::app) const FLAG_OPTION_HEIGHT: f32 = 21.0;

pub(in crate::app) fn flag_panel_height(options: usize, show_raw: bool) -> f32 {
    if options == 0 { 32.0 }
    else { 12.0 + FLAG_OPTION_HEIGHT * options as f32 + if show_raw { 24.0 } else { 0.0 } }
}

pub(in crate::app) fn paint_flag_panel(ui: &Ui, rect: egui::Rect) {
    ui.painter().rect_filled(rect, INPUT_CORNER_RADIUS, flag_panel());
    ui.painter().rect_stroke(rect, INPUT_CORNER_RADIUS,
        Stroke::new(1.0, flag_panel_edge()), egui::StrokeKind::Inside);
}

/// One option in a flags panel: its label, the help its tooltip adds,
/// whether its bit is set, and whether it can be toggled.
#[derive(Clone, Copy)]
pub(in crate::app) struct FlagOption<'a> {
    pub(in crate::app) label: &'a str,
    pub(in crate::app) help: Option<&'a str>,
    pub(in crate::app) checked: bool,
    pub(in crate::app) enabled: bool,
}

pub(in crate::app) fn draw_flag_option(
    ui: &mut Ui, panel: egui::Rect, index: usize, id: egui::Id, option: FlagOption<'_>,
) -> egui::Response {
    draw_findable_flag_option(ui, panel, index, id, option, FindTargetKind::Value)
}

/// [`draw_flag_option`], its label found as Find's `kind`: a tag field's
/// option is [`FindTargetKind::FlagOption`] with its bit, which Find records
/// for that option alone. The current match brings its option into view
/// once, when it becomes current.
pub(in crate::app) fn draw_findable_flag_option(
    ui: &mut Ui, panel: egui::Rect, index: usize, id: egui::Id, option: FlagOption<'_>, kind: FindTargetKind,
) -> egui::Response {
    let FlagOption { label, help, checked, enabled } = option;
    let row = egui::Rect::from_min_size(
        panel.left_top() + Vec2::new(8.0, 6.0 + index as f32 * FLAG_OPTION_HEIGHT),
        Vec2::new((panel.width() - 16.0).max(0.0), FLAG_OPTION_HEIGHT),
    );
    let enabled = enabled && ui.is_enabled();
    let response = ui.interact(row, id, if enabled { Sense::click() } else { Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, checked, label));
    if response.hovered() {
        ui.painter().rect_filled(row, 0.0, foundation_flag_hover());
        response.clone().on_hover_text(match help {
            Some(help) => format!("{label}\n\n{help}"),
            None => label.to_owned(),
        });
    }
    let checkbox = egui::Rect::from_min_size(row.left_top() + Vec2::new(0.0, 2.5), Vec2::splat(16.0));
    let mut checkbox_ui = ui.new_child(egui::UiBuilder::new().max_rect(checkbox));
    if !enabled { checkbox_ui.disable(); }
    paint_checkbox_at(&checkbox_ui, checkbox, checked, response.hovered() || response.has_focus());
    // Matches are found in the whole label, which Find matched, and clipped
    // to the part the row has room for.
    let shown = truncate_for_cell(label, row.width() - 24.0);
    paint_findable_shown_text(ui, row.left_center() + Vec2::new(20.0, 0.0), Align2::LEFT_CENTER,
        ShownText { full: label, shown: &shown }, FontId::proportional(12.5), flag_text(), kind);
    if matches!(kind, FindTargetKind::FlagOption(_)) {
        scroll_to_current_find_match(ui, row, label, kind);
    }
    response
}

/// Bring `rect` into view when the current Find match is `kind` in the cell
/// being drawn, with text `text`, and it has not been brought into view
/// since it became current. Find's jump scrolls to the top of the field;
/// a flag option further down its list would stay out of view.
fn scroll_to_current_find_match(ui: &Ui, rect: egui::Rect, text: &str, kind: FindTargetKind) {
    let Some(snapshot) = ui.data(|data| {
        data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())
    }) else {
        return;
    };
    let Some(active) = snapshot.active.as_ref() else { return };
    let Some(cell) = ui.data(|data| data.get_temp::<FindRenderCell>(find_render_cell_id())) else {
        return;
    };
    if active.kind != kind
        || *active.tag_key != *cell.tag_key
        || *active.field_path != *cell.field_path
        || *active.text != *text
    {
        return;
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&active.tag_key, &active.field_path, active.kind, &active.range).hash(&mut hasher);
    let current = hasher.finish();
    let seen_id = egui::Id::unique("find_flag_option_scrolled");
    if ui.data(|data| data.get_temp::<u64>(seen_id)) == Some(current) {
        return;
    }
    ui.data_mut(|data| data.insert_temp(seen_id, current));
    ui.scroll_to_rect(rect, Some(egui::Align::Center));
}

#[cfg(test)]
mod tests {
    /// The Sound Player's Speed draws a value cell and its stepper under one
    /// id. With the cell's tooltip up, egui names that tooltip `id.with(0)`,
    /// which the down arrow once shared, and the debug build stopped.
    ///
    /// The test fails only through that stop: egui checks a widget changing
    /// layers only with debug assertions, and a release build lets the last
    /// widget win. So it runs only where it can fail.
    #[cfg(debug_assertions)]
    #[test]
    fn a_value_cells_tooltip_does_not_clash_with_its_stepper() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        ctx.all_styles_mut(|style| style.interaction.tooltip_delay = 0.0);
        let id = egui::Id::unique("stepped_value");
        let mut cell = egui::Rect::NOTHING;
        for pass in 0..4 {
            let mut input = egui::RawInput::default();
            if pass > 0 {
                input.events.push(egui::Event::PointerMoved(cell.center()));
            }
            input.time = Some(pass as f64);
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 24.0), Sense::hover());
                    let response = ui.interact(rect, id, Sense::click());
                    cell = response.rect;
                    response.on_hover_text("value");
                    value_stepper(ui, id, true, "up", "down");
                });
            });
        }
    }

    /// Two pickers, a widget before the first coming and going: each
    /// keeps its button's id, so a press on the last frame's widgets is
    /// still its own when released. An auto id moved with the widget
    /// before it, and the second picker took the first's.
    #[test]
    fn a_picker_buttons_id_holds_when_a_widget_before_it_comes_or_goes() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut ids = Vec::new();
        for extra in [true, false] {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                if extra {
                    let _ = ui.button("extra");
                }
                let first = picker_button(ui, egui::Id::unique("first picker"), "a", Some(1), 120.0, text_dark(), true);
                let second = picker_button(ui, egui::Id::unique("second picker"), "b", Some(1), 120.0, text_dark(), true);
                ids.push((first.id, second.id));
            });
        }
        assert_eq!(ids[0], ids[1], "the buttons' ids moved");
        assert_ne!(ids[0].0, ids[0].1);
    }

    /// A searchable picker drawn in a nested row keeps its button's id when
    /// a widget before it comes or goes, and matches its rows on the
    /// trimmed, lowercased search.
    #[test]
    fn a_searchable_pickers_id_holds_in_a_nested_row() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let mut ids = Vec::new();
        for extra in [true, false] {
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                ui.horizontal(|ui| {
                    if extra {
                        let _ = ui.button("extra");
                    }
                    let picked = searchable_picker(
                        ui,
                        PickerButton {
                            popup_id: egui::Id::unique("nested picker"),
                            label: "a",
                            count: Some(1),
                            width: 120.0,
                            foreground: text_dark(),
                            enabled: true,
                        },
                        PickerSearch { salt: "search", hint: "search", max_height: 100.0, empty: "none", clear_on_open: false },
                        |_, _| (None::<usize>, 0),
                    );
                    ids.push(picked.response.id);
                });
            });
        }
        assert_eq!(ids[0], ids[1], "the picker's id moved");
        let rows = PickerRows {
            popup_id: egui::Id::unique("rows"),
            filter: " Mat ".to_owned(),
            query: "mat".to_owned(),
            just_opened: false,
        };
        assert!(rows.matches("Material") && !rows.matches("shader"));
        assert!(rows.matches_lower("material"));
    }

    #[test]
    fn searchable_picker_rows_fill_the_list_width() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            ui.set_width(320.0);
            picker_results(ui, 180.0, false, |ui| {
                let available = ui.available_width();
                for (selected, label) in [(false, "<None>"), (true, "0. minor"), (false, "1. another entry")] {
                    let row = ui.selectable_label(selected, label);
                    assert!((row.rect.width() - available).abs() < 1.0,
                        "{label}: row width {} must fill list width {available}", row.rect.width());
                    assert!(row.rect.height() >= 28.0, "pickers share the standard menu row height");
                }
                assert_eq!(ui.visuals().widgets.hovered.weak_bg_fill, context_menu_hover());
            });
        });
    }

    #[test]
    fn standard_inputs_and_tag_values_share_rounded_frames_and_validation_states() {
        for dark in [false, true] {
            for state in [InputState::Normal, InputState::Invalid, InputState::Warning] {
                for focused in [false, true] {
                    let ctx = egui::Context::default();
                    let mut style = foundation_style();
                    style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
                    ctx.set_global_style(style);
                    let id = egui::Id::unique("shared_input");
                    let mut standard_rect = egui::Rect::NOTHING;
                    let mut tag_rect = egui::Rect::NOTHING;
                    let mut expected_stroke = Stroke::NONE;
                    let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                        if focused { ui.memory_mut(|memory| memory.request_focus(id)); }
                        let mut value = "example".to_owned();
                        standard_rect = ui.add(singleline_text_edit(&mut value).id(id)
                            .desired_width(180.0).validation_state(state)).rect;
                        let (_, rect) = ui.allocate_space(standard_rect.size());
                        tag_rect = rect;
                        let tag_id = egui::Id::unique("shared_tag_input");
                        if focused { ui.memory_mut(|memory| memory.request_focus(tag_id)); }
                        foundation_value_text_box(ui, rect, &mut value,
                            ValueBoxStyle { state, ..ValueBoxStyle::new(Some(tag_id), text_dark(), 4.0) }, None);
                        expected_stroke = match state {
                            InputState::Invalid => invalid_value_stroke(),
                            InputState::Warning => Stroke::new(1.0, unapplied_value_text()),
                            InputState::Normal if focused => ui.visuals().selection.stroke,
                            InputState::Normal => Stroke::new(1.0, foundation_input_edge()),
                        };
                    });
                    let border = |rect| output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(shape) if shape.rect == rect && shape.stroke.width > 0.0 => Some(shape),
                        _ => None,
                    }).expect("input has a visible border");
                    for rect in [standard_rect, tag_rect] {
                        assert_eq!(border(rect).corner_radius, egui::CornerRadius::same(2));
                        assert_eq!(border(rect).stroke, expected_stroke, "validation border survives focus");
                        assert_eq!(border(rect).stroke_kind, egui::StrokeKind::Inside, "every input state keeps its border within the field");
                    }
                    let fill = |rect| output.shapes.iter().find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(shape) if shape.rect == rect && shape.fill != Color32::TRANSPARENT => Some(shape.fill),
                        _ => None,
                    }).unwrap();
                    assert_eq!(fill(standard_rect), fill(tag_rect));
                }
            }
        }
    }

    /// A read-only value is laid out like an editable one: its text starts
    /// as far into the box, in the same font.
    #[test]
    fn read_only_and_editable_values_draw_the_same_box() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            for (value, editable, opacity) in [("readonlyvalue", false, 1.0), ("editablevalue", true, 1.0), ("nestedreadonly", false, 0.5)] {
                ui.set_opacity(opacity);
                let mut text = value.to_owned();
                foundation_value_cell(ui, &mut text, 120.0, egui::Id::unique(value), editable);
            }
            ui.set_opacity(1.0);
            foundation_input_cell(ui, "displayedvalue", 120.0);
        });
        let mut texts = std::collections::HashMap::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                let font = text.galley.job.sections[0].format.font_id.clone();
                texts.insert(text.galley.text().to_owned(), (text.pos.x + text.galley.rect.left(), font));
                let expected = if text.galley.text() == "editablevalue" { text_dark() } else { text_dark().gamma_multiply(0.5) };
                assert!(text.galley.rows.iter().flat_map(|row| &row.visuals.mesh.vertices).any(|vertex| vertex.color == expected),
                    "{}: read-only inputs fade once, including inside an already faded parent", text.galley.text());
            }
        }
        let editable = &texts["editablevalue"];
        for read_only in ["readonlyvalue", "displayedvalue", "nestedreadonly"] {
            assert_eq!(&texts[read_only], editable, "{read_only} is laid out unlike an editable value");
        }
    }

    use super::*;

    #[test]
    fn a_truncated_label_keeps_the_matches_it_shows_and_drops_the_hidden_tail() {
        let full = "projectile damage scale";
        let shown = "projectile da\u{2026}";
        // A match wholly in view, one cut by the ellipsis, one past it.
        let found = (vec![0..10, 11..17, 18..23], Some(11..17));
        let (ranges, active) = clip_highlight_to_shown(full, shown, found).expect("visible matches remain");
        assert_eq!(ranges, vec![0..10, 11..13]);
        assert_eq!(active, Some(11..13), "the current match shows while it starts in view");
        assert!(clip_highlight_to_shown(full, shown, (std::iter::once(18..23).collect::<Vec<_>>(), None)).is_none(), "a match only in the tail paints nothing");
        assert_eq!(clip_highlight_to_shown(full, full, (std::iter::once(18..23).collect::<Vec<_>>(), None)), Some((std::iter::once(18..23).collect::<Vec<_>>(), None)));
    }

    #[test]
    fn editable_tag_reference_icons_stay_inside_the_input() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        egui_extras::install_image_loaders(&ctx);
        let icon = tag_icon(Some(u32::from_be_bytes(*b"mode")), Some(GameId::Halo3));
        let mut rect = egui::Rect::NOTHING;
        let mut output = None;
        for _ in 0..3 {
            output = Some(crate::app::run_ui_test(
                &ctx,
                egui::RawInput::default(),
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut value = "objects\\characters\\brute\\brute.render_model".to_owned();
                        rect = foundation_tag_reference_text_edit_cell(
                            ui,
                            &mut value,
                            TagReferenceBox { width: 320.0, icon, missing: false },
                            egui::Id::unique("reference"),
                            None,
                            None,
                        )
                        .0
                        .rect;
                    });
                },
            ));
        }
        let output = output.unwrap();
        let image = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.calc_bounds())
                }
                egui::Shape::Rect(image)
                    if image.fill_texture_id() != egui::TextureId::default() =>
                {
                    Some(image.rect)
                }
                _ => None,
            })
            .expect("tag icon is painted");
        assert!(
            rect.contains_rect(image),
            "icon {image:?} must be inside input {rect:?}"
        );
        assert_eq!(image.size(), Vec2::splat(16.0));
        assert!((image.left() - rect.left() - 3.0).abs() < 0.1);
        assert!((image.center().y - rect.center().y).abs() < 0.1);
    }

    #[test]
    fn read_only_inputs_allow_selection_and_copy_but_reject_mutations() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let value = "A long editing kit value that must be copied in full";
        let mut id = egui::Id::NULL;
        let mut frame = |events| {
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut text = value.to_owned();
                        let response = foundation_value_cell(
                            ui,
                            &mut text,
                            120.0,
                            egui::Id::unique("read-only value"),
                            false,
                        );
                        assert_eq!(text, value);
                        id = response.id;
                        response.request_focus();
                        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(value.chars().count()),
                            )));
                        state.store(&ctx, id);
                    });
                },
            )
        };
        let _ = frame(vec![]);
        let copy = frame(vec![egui::Event::Copy]);
        assert_eq!(crate::app::copied_text(&copy.platform_output), value);
        let _ = frame(vec![
            egui::Event::Text("modified".to_owned()),
            egui::Event::Paste("pasted".to_owned()),
            egui::Event::Cut,
            egui::Event::Key {
                key: egui::Key::Delete,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let copy = frame(vec![egui::Event::Copy]);
        assert_eq!(crate::app::copied_text(&copy.platform_output), value);
    }

    // Foundation unit tests.

    /// Named components, and each one shown in degrees: euler angles are stored
    /// in radians, and the editor edits degrees like every other Halo tool.
    #[test]
    fn euler_angles_use_editable_named_components() {
        let _units = crate::core::format::AngleUnitGuard::set(true);
        let parts = foundation_editable_component_parts(&TagFieldData::RealEulerAngles2d(
            blam_tags::math::RealEulerAngles2d {
                yaw: 45f32.to_radians(),
                pitch: (-90f32).to_radians(),
            },
        ))
        .unwrap();
        assert_eq!(
            parts,
            vec![
                ("yaw".to_owned(), "45".to_owned()),
                ("pitch".to_owned(), "-90".to_owned()),
            ]
        );

        let parts = foundation_editable_component_parts(&TagFieldData::RealEulerAngles3d(
            blam_tags::math::RealEulerAngles3d {
                yaw: (-0.65f32).to_radians(),
                pitch: 0.0,
                roll: 1.25f32.to_radians(),
            },
        ))
        .unwrap();
        assert_eq!(
            parts,
            vec![
                ("yaw".to_owned(), "-0.65".to_owned()),
                ("pitch".to_owned(), "0".to_owned()),
                ("roll".to_owned(), "1.25".to_owned()),
            ]
        );
    }

    // Editor unit and fixture tests.

    /// Angle-typed fields hold radians and are edited in degrees, as Guerilla
    /// presents them and as their own `:degrees` field names say.
    ///
    /// The numbers are the ones from the report that found this: an ODST weapon
    /// whose `minimum error` read `0.01` in Guerilla and `0` in Baboon, and which
    /// after typing `0.15` into Baboon read `8.59437` in Guerilla — a factor of
    /// 180/π, applied to every angle field in every game.
    #[test]
    fn angle_fields_are_edited_in_degrees_and_stored_in_radians() {
        use crate::app::editor::fields::{format_foundation_scalar_value, foundation_bounds_values};
        let _units = crate::core::format::AngleUnitGuard::set(true);
        let tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let root = tag.root();
        let names = TagNameIndex::default();

        // Typing 0.15 means 0.15 degrees, not 0.15 radians.
        let angle = root.field("angle").unwrap();
        let TagFieldData::Angle(stored) = parse_gui_field_value_in_game(&angle, "0.15", None).unwrap() else {
            panic!("expected an angle");
        };
        assert!(
            (stored - 0.15f32.to_radians()).abs() < 1e-7,
            "0.15 degrees stored as {stored} radians"
        );

        // And the reverse, against Guerilla's own reading of the same tag: the
        // 0.15 radians Baboon used to write shows as 8.59437 degrees.
        assert_eq!(
            format_foundation_scalar_value(&names, &TagFieldData::Angle(0.15)),
            "8.59437"
        );
        // The value the reporter saw as `0` — 0.01 degrees is 0.000175 radians,
        // which the old two-decimal display rounded away entirely.
        assert_eq!(
            format_foundation_scalar_value(&names, &TagFieldData::Angle(0.01f32.to_radians())),
            "0.01"
        );

        // Bounds are two angles, and get the same treatment.
        let bounds = root.field("angle bounds").unwrap();
        let TagFieldData::AngleBounds(stored) =
            parse_gui_field_value_in_game(&bounds, "0.05..0.5", None).unwrap()
        else {
            panic!("expected angle bounds");
        };
        assert!((stored.lower - 0.05f32.to_radians()).abs() < 1e-7);
        assert!((stored.upper - 0.5f32.to_radians()).abs() < 1e-7);
        assert_eq!(
            foundation_bounds_values(&TagFieldData::AngleBounds(blam_tags::math::AngleBounds {
                lower: 0.25,
                upper: 2.0,
            })),
            Some(("14.3239".to_owned(), "114.592".to_owned())),
            "the other two values Guerilla showed for the same tag"
        );
    }

    /// With degrees turned off, an angle is shown and typed as the radians it
    /// actually holds — no conversion in either direction.
    ///
    /// The failure this guards against is a half-flipped switch: a display that
    /// still converted while the parser did not would divide every angle the
    /// user retyped by 57.3, silently, which is the exact bug that made degrees
    /// unconditional in the first place.
    #[test]
    fn angles_are_shown_and_typed_as_radians_when_degrees_are_off() {
        use crate::app::editor::fields::{format_foundation_scalar_value, foundation_bounds_values};
        let _units = crate::core::format::AngleUnitGuard::set(false);
        let tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let root = tag.root();
        let names = TagNameIndex::default();

        // 0.15 typed now means 0.15 radians, stored verbatim.
        let angle = root.field("angle").unwrap();
        let TagFieldData::Angle(stored) = parse_gui_field_value_in_game(&angle, "0.15", None).unwrap() else {
            panic!("expected an angle");
        };
        assert_eq!(stored, 0.15, "radians mode must store what was typed");

        // The same value the degrees test reads as 8.59437.
        assert_eq!(
            format_foundation_scalar_value(&names, &TagFieldData::Angle(0.15)),
            "0.15"
        );

        let bounds = root.field("angle bounds").unwrap();
        let TagFieldData::AngleBounds(stored) = parse_gui_field_value_in_game(&bounds, "0.25..2", None).unwrap()
        else {
            panic!("expected angle bounds");
        };
        assert_eq!((stored.lower, stored.upper), (0.25, 2.0));
        assert_eq!(
            foundation_bounds_values(&TagFieldData::AngleBounds(blam_tags::math::AngleBounds {
                lower: 0.25,
                upper: 2.0,
            })),
            Some(("0.25".to_owned(), "2".to_owned())),
        );
    }

    /// Radians are not rounded to the six significant digits degrees get: there
    /// is no conversion to be inexact, so the shortest round-tripping decimal is
    /// both exact and already a fixed point. Rounding here would lose precision
    /// with nothing to buy it.
    #[test]
    fn radians_round_trip_exactly_rather_than_to_six_digits() {
        use crate::app::editor::fields::format_foundation_scalar_value;
        let _units = crate::core::format::AngleUnitGuard::set(false);
        let tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let angle = tag.root().field("angle").unwrap();
        let names = TagNameIndex::default();

        // A value with more than six significant digits, which degrees mode
        // would round: 0.34906584 is 20 degrees.
        let mut value = 0.34906584f32;
        for step in 0..8 {
            let shown = format_foundation_scalar_value(&names, &TagFieldData::Angle(value));
            let TagFieldData::Angle(reparsed) = parse_gui_field_value_in_game(&angle, &shown, None).unwrap()
            else {
                panic!("expected an angle");
            };
            assert_eq!(
                reparsed, value,
                "step {step} changed {value} to {reparsed} via {shown:?}"
            );
            value = reparsed;
        }
    }

    /// Euler angles are angles, so they follow the unit too — in both the
    /// editable and the read-only renderer, which used to disagree.
    #[test]
    fn euler_angles_follow_the_unit_in_both_renderers() {
        use crate::app::editor::fields::{foundation_editable_component_parts, foundation_value_parts};
        let euler = TagFieldData::RealEulerAngles3d(blam_tags::math::RealEulerAngles3d {
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: 0.0,
            roll: 0.0,
        });

        {
            let _units = crate::core::format::AngleUnitGuard::set(true);
            let editable = foundation_editable_component_parts(&euler).unwrap();
            let read_only = foundation_value_parts(&euler).unwrap();
            assert_eq!(editable[0].1, "90", "half pi is 90 degrees");
            assert_eq!(
                read_only, editable,
                "a read-only euler field used to show radians while an editable one showed degrees"
            );
        }

        let _units = crate::core::format::AngleUnitGuard::set(false);
        let editable = foundation_editable_component_parts(&euler).unwrap();
        let read_only = foundation_value_parts(&euler).unwrap();
        assert!(editable[0].1.starts_with("1.57"), "{editable:?}");
        assert_eq!(read_only, editable);
    }

    /// Editing an angle repeatedly must not walk it: degrees are shown to six
    /// significant digits, so the display has to be a fixed point of
    /// parse-then-format even though rad↔deg is not exact.
    #[test]
    fn angle_display_survives_repeated_edits() {
        use crate::app::editor::fields::format_foundation_scalar_value;
        let _units = crate::core::format::AngleUnitGuard::set(true);
        let tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let field = tag.root().field("angle").unwrap();
        let names = TagNameIndex::default();

        for typed in [
            "0.01", "0.15", "20", "45", "70", "360", "1440", "-90", "8.59437", "0.000123456", "1.23456e-6",
        ] {
            let TagFieldData::Angle(stored) = parse_gui_field_value_in_game(&field, typed, None).unwrap() else {
                panic!("expected an angle");
            };
            let shown = format_foundation_scalar_value(&names, &TagFieldData::Angle(stored));
            assert_eq!(shown, typed, "{typed} degrees came back as {shown}");

            // And again, from what was shown — the fixed point that matters when a
            // field is opened, committed, reopened and committed again.
            let TagFieldData::Angle(second) = parse_gui_field_value_in_game(&field, &shown, None).unwrap() else {
                panic!("expected an angle");
            };
            assert_eq!(
                format_foundation_scalar_value(&names, &TagFieldData::Angle(second)),
                typed,
                "{typed} drifted on the second edit"
            );
        }
    }

    /// Only angle-typed fields convert. A `real` labelled `:degrees` — the ODST
    /// weapon's `distribution angle` is one — is already in whatever unit its name
    /// claims, which is why it was the one field in that group both tools agreed
    /// on.
    #[test]
    fn plain_reals_are_left_alone() {
        use crate::app::editor::fields::{format_foundation_scalar_value, foundation_bounds_values};
        let tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let root = tag.root();
        let names = TagNameIndex::default();

        let real = root.field("real").unwrap();
        let TagFieldData::Real(stored) = parse_gui_field_value_in_game(&real, "0.15", None).unwrap() else {
            panic!("expected a real");
        };
        assert_eq!(stored, 0.15);
        assert_eq!(
            format_foundation_scalar_value(&names, &TagFieldData::Real(0.15)),
            "0.15"
        );

        let bounds = root.field("real bounds").unwrap();
        let TagFieldData::RealBounds(stored) = parse_gui_field_value_in_game(&bounds, "0.05..0.5", None).unwrap()
        else {
            panic!("expected real bounds");
        };
        assert_eq!((stored.lower, stored.upper), (0.05, 0.5));
        assert_eq!(
            foundation_bounds_values(&TagFieldData::RealBounds(blam_tags::math::RealBounds {
                lower: 0.25,
                upper: 2.0,
            })),
            Some(("0.25".to_owned(), "2".to_owned()))
        );
    }

    /// The editable text is what a commit writes back, so it cannot be a rounded
    /// version of the value. Two decimals meant every real under 0.01 displayed as
    /// `0` and became `0` the moment the field was touched.
    #[test]
    fn small_reals_are_not_displayed_as_zero() {
        use crate::app::editor::fields::fmt_real;
        for value in [0.001f32, 0.0001, 0.75, 1e-7, 0.123456, -0.005] {
            let shown = fmt_real(value);
            let parsed: f32 = shown.parse().expect("editable text parses back");
            assert_eq!(parsed, value, "{value} displayed as {shown}");
        }
        assert_eq!(fmt_real(0.0), "0");
        assert_eq!(fmt_real(-0.0), "0");
        assert_eq!(fmt_real(70.0), "70");
    }

    #[test]
    fn supported_scenario_schemas_define_object_rotation_as_euler_angles() {
        fn has_object_rotation(value: &serde_json::Value) -> bool {
            match value {
                serde_json::Value::Object(object) => {
                    (object.get("name").and_then(serde_json::Value::as_str) == Some("rotation")
                        && object.get("type").and_then(serde_json::Value::as_str)
                            == Some("real_euler_angles_3d"))
                        || object.values().any(has_object_rotation)
                }
                serde_json::Value::Array(values) => values.iter().any(has_object_rotation),
                _ => false,
            }
        }

        for game in [
            "haloce_mcc",
            "halo2_mcc",
            "halo2amp_mcc",
            "halo3_mcc",
            "halo3odst_mcc",
            "haloreach_mcc",
            "halo4_mcc",
            "haloce_evolved",
        ] {
            let path = test_definition_path(&format!("{game}/scenario.json"));
            let value: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert!(
                has_object_rotation(&value),
                "{} has no real_euler_angles_3d object rotation",
                path.display()
            );
        }
    }

    #[test]
    fn a_strings_own_quotes_survive_its_edit_text() {
        let names = TagNameIndex::default();
        let value = TagFieldData::String(r#"say "hi""#.to_owned());
        assert_eq!(super::format_foundation_scalar_value(&names, &value), r#"say "hi""#);
    }

    #[test]
    fn a_tsv_cell_holds_no_tab_or_line_break_of_any_kind() {
        assert_eq!(super::tsv_cell("a\tb\r\nc\rd\ne"), "a b  c d e");
    }

    #[test]
    fn block_to_tsv_exports_header_and_one_row_per_element() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/model.json")).unwrap();
        let mut dirty = Dirty::default();
        for name in ["alpha", "beta"] {
            apply_model_variant_ops(
                &mut tag,
                vec![ModelVariantOp::Create {
                    name: name.to_owned(),
                    regions: Vec::new(),
                }],
                &mut dirty,
            );
        }
        let variants = tag
            .root()
            .field("variants")
            .and_then(|field| field.as_block())
            .unwrap();
        let tsv = super::block_to_tsv(&variants, &TagNameIndex::default());

        let lines: Vec<&str> = tsv.lines().collect();
        assert_eq!(lines.len(), 3, "header + 2 element rows");
        assert!(
            lines[0].split('\t').any(|col| col == "name"),
            "header should include the `name` column"
        );
        assert!(tsv.contains("alpha") && tsv.contains("beta"));
    }

    /// Copy Block as TSV and Paste TSV are inverses: every cell an enum, flags,
    /// color, bounds, point or vector column copies parses back, through the
    /// paste's own parser, into the value it was copied from.
    #[test]
    fn a_copied_block_pastes_back_into_the_same_values() {
        use blam_tags::math::{RealBounds, RealPoint3d, RealRgbColor, RealVector3d};
        const BLOCKS: [&str; 2] = ["generic light definitions", "generic light instances"];
        let fresh = || {
            let mut tag =
                TagFile::new(test_definition_path("halo3_mcc/scenario_structure_lighting_info.json")).unwrap();
            for block in BLOCKS {
                tag.root_mut().field_path_mut(block).unwrap().as_block_mut().unwrap().add_element();
            }
            tag
        };
        let mut source = fresh();
        let set = |tag: &mut TagFile, path: &str, value: TagFieldData| {
            tag.root_mut()
                .field_path_mut(path)
                .unwrap_or_else(|| panic!("no {path}"))
                .set(value)
                .unwrap();
        };
        set(&mut source, "generic light definitions[0]/type", TagFieldData::ShortEnum { value: 1, name: None });
        set(&mut source, "generic light definitions[0]/flags", TagFieldData::WordFlags { value: 3, names: Vec::new() });
        set(&mut source, "generic light definitions[0]/color",
            TagFieldData::RealRgbColor(RealRgbColor { red: 0.5, green: 0.25, blue: 1.0 }));
        set(&mut source, "generic light definitions[0]/intensity", TagFieldData::Real(0.3));
        set(&mut source, "generic light definitions[0]/near attenuation bounds",
            TagFieldData::RealBounds(RealBounds { lower: 1.5, upper: 4.0 }));
        set(&mut source, "generic light instances[0]/origin",
            TagFieldData::RealPoint3d(RealPoint3d { x: 1.0, y: -2.5, z: 3.0 }));
        set(&mut source, "generic light instances[0]/forward",
            TagFieldData::RealVector3d(RealVector3d { i: 0.0, j: 1.0, k: 0.0 }));

        let names = TagNameIndex::default();
        for block_name in BLOCKS {
            let block = source.root().field_path(block_name).unwrap().as_block().unwrap();
            let tsv = super::block_to_tsv(&block, &names);
            let mut lines = tsv.lines();
            let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
            let row: Vec<&str> = lines.next().unwrap().split('\t').collect();
            let columns = super::block_leaf_columns(&block);
            assert_eq!(header.len(), columns.len());

            let mut target = fresh();
            for ((name, segment), cell) in columns.iter().zip(&row) {
                let path = format!("{block_name}[0]/{segment}");
                let parsed = {
                    let root = target.root();
                    let field = root.field_path(&path).unwrap_or_else(|| panic!("no {path}"));
                    crate::core::document::value::parse_gui_field_value_in_game(&field, cell, None)
                        .unwrap_or_else(|error| panic!("{name} = {cell:?} does not paste: {error}"))
                };
                set(&mut target, &path, parsed);
            }
            let pasted = target.root().field_path(block_name).unwrap().as_block().unwrap();
            assert_eq!(super::block_to_tsv(&pasted, &names), tsv, "{block_name} changed on the way back");
        }
        let definitions = source.root().field_path(BLOCKS[0]).unwrap().as_block().unwrap();
        let copied = super::block_to_tsv(&definitions, &names);
        assert!(copied.contains("\t0x0003\t"), "flags copy as their bare mask: {copied}");
        assert!(copied.contains("0.5, 0.25, 1"), "colors copy as their channels: {copied}");
    }

    /// Two text boxes drawn in `order`, driven through `steps` of input, one
    /// frame each; returns how many frames `lost_focus_once` reported for
    /// box "a", the one typed into.
    fn losses_of_a(order: [&str; 2], steps: &[Vec<egui::Event>]) -> usize {
        let ctx = egui::Context::default();
        let mut texts = std::collections::HashMap::from([("a", String::new()), ("b", String::new())]);
        let mut losses = 0;
        for (frame, events) in steps.iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                time: Some(frame as f64 / 60.0),
                events: events.clone(),
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    for name in order {
                        let text = texts.get_mut(name).unwrap();
                        let response = ui.add(
                            crate::app::ui_kit::singleline_text_edit(text)
                                .id(egui::Id::unique(name))
                                .desired_width(200.0),
                        );
                        if name == "a" && lost_focus_once(&response) {
                            losses += 1;
                        }
                    }
                });
            });
        }
        losses
    }

    /// Slide the pointer to `to` over a few frames, then press and release
    /// there, each its own frame, as a hand does.
    fn click_at(to: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let mut steps: Vec<Vec<egui::Event>> = (1..=3)
            .map(|step| {
                let pos = to - egui::vec2(0.0, 3.0 - step as f32);
                vec![egui::Event::PointerMoved(pos)]
            })
            .collect();
        for pressed in [true, false] {
            steps.push(vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        steps
    }

    /// Typing into one text box and then clicking straight into another
    /// reports the first box's loss exactly once, whichever is drawn first.
    /// egui (0.36 and later) gives focus to the clicked box on the press but takes it
    /// from the first only on the click, so a first box drawn earlier learns
    /// of the loss a frame late; requiring that it had focus at the start of
    /// that frame dropped the loss, and with it the edit.
    #[test]
    fn moving_from_one_text_box_to_another_loses_focus_once() {
        // The panel puts the first box at the top and the second below it.
        let first = egui::pos2(100.0, 18.0);
        let second = egui::pos2(100.0, 42.0);
        for (order, a, b) in [(["a", "b"], first, second), (["b", "a"], second, first)] {
            let mut steps = click_at(a);
            steps.push(vec![egui::Event::Text("5".to_owned())]);
            steps.extend(click_at(b));
            steps.extend([Vec::new(), Vec::new(), Vec::new()]);
            assert_eq!(losses_of_a(order, &steps), 1, "drawn in the order {order:?}");
        }
    }

    /// Enter in the box, and a click on nothing, each report it once too.
    #[test]
    fn leaving_a_text_box_by_enter_or_a_click_elsewhere_loses_focus_once() {
        let a = egui::pos2(100.0, 18.0);
        let mut enter = click_at(a);
        enter.push(vec![egui::Event::Text("5".to_owned())]);
        enter.push(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        enter.extend([Vec::new(), Vec::new(), Vec::new()]);
        assert_eq!(losses_of_a(["a", "b"], &enter), 1);

        let mut elsewhere = click_at(a);
        elsewhere.push(vec![egui::Event::Text("5".to_owned())]);
        elsewhere.extend(click_at(egui::pos2(350.0, 150.0)));
        elsewhere.extend([Vec::new(), Vec::new(), Vec::new()]);
        assert_eq!(losses_of_a(["a", "b"], &elsewhere), 1);
    }

    /// How far a scroll area scrolled under a mouse wheel turned while a drag
    /// from outside it is held over it.
    fn scroll_while_dragging(take_wheel: bool, payload: bool, edge: bool) -> f32 {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let mut time = 0.0;
        let mut offset = 0.0;
        let mut frame = |events: Vec<egui::Event>, offset: &mut f32| {
            time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    // The drag starts above the scroll area, as one from the
                    // browser starts outside the editor.
                    let (_, source) = ui.allocate_exact_size(egui::vec2(100.0, 60.0), egui::Sense::drag());
                    if payload { source.dnd_set_drag_payload(7_u32); }
                    let output = crate::app::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        if take_wheel {
                            scroll_during_drag(ui);
                        }
                        for row in 0..200 {
                            ui.label(format!("row {row}"));
                        }
                    });
                    *offset = output.state.clamped_offset().y;
                });
            });
        };
        let source = egui::pos2(50.0, 30.0);
        let over = egui::pos2(300.0, if edge { 350.0 } else { 200.0 });
        for _ in 0..3 {
            frame(vec![egui::Event::PointerMoved(source)], &mut offset);
        }
        frame(
            vec![egui::Event::PointerButton { pos: source, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
            &mut offset,
        );
        for step in 1..=6 {
            frame(vec![egui::Event::PointerMoved(source + (over - source) * step as f32 / 6.0)], &mut offset);
        }
        for _ in 0..10 {
            frame(
                if edge { Vec::new() } else { vec![egui::Event::MouseWheel { source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -40.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }] },
                &mut offset,
            );
        }
        offset
    }

    /// The wheel scrolls the tag editor while a tag is dragged over it. egui
    /// (0.36 and later) stops scroll areas taking the wheel during any drag, so a field
    /// below the fold couldn't be reached to drop on.
    #[test]
    fn the_wheel_scrolls_while_a_tag_is_dragged() {
        assert_eq!(scroll_while_dragging(false, true, false), 0.0, "control: egui ignores the wheel mid-drag");
        assert!(scroll_while_dragging(true, true, false) > 0.0, "the editor takes it");
    }

    #[test]
    fn edge_scrolling_requires_dragged_content_rather_than_a_window_or_control() {
        assert_eq!(scroll_while_dragging(true, false, true), 0.0,
            "moving a window or control near the edge must not scroll the pane");
        assert!(scroll_while_dragging(true, true, true) > 0.0,
            "dragging content to the edge still scrolls");
    }
}
