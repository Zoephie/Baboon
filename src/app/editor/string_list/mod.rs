//! The Strings tab of a string list tag (`multilingual_unicode_string_list`,
//! and Halo CE's `unicode_string_list`): every string in a table, each text
//! editable as the game's tool writes it, with `&name` glyphs shown by name,
//! and strings added, inserted, duplicated, removed, copied and pasted.
//!
//! Foundation's Strings section only lists the text, for one language, with
//! glyphs drawn as boxes. What is read and written, and how text is shown, is
//! the engine's (`blam_tags::string_list`); this module is the table.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use blam_tags::string_list::{
    self as strings, StringEntry, StringList, StringListEdit, Storage, TextSyntax, TokenKind,
};

use crate::core::document::ops::StringListOp;
use crate::app::export::string_lists::StringStoragePresentation;
use crate::app::search::{StringFindContext, FindOccurrence, FindMatchingCells, publish_string_find_context, string_find_context, string_find_jump_id, string_find_ranges};

use egui_extras::{Column, TableBuilder};
use crate::app::ui_kit::autoscroll::AutoscrollTable;

use super::*;
use crate::app::strings_syntax::text_syntax;
use layout::{self as display, Row as DisplayRow, Sort as StringSort};
use super::string_row_clipboard::{self as row_clipboard, RowAction, RowRequest, RowData, PasteMode, unused_copy_id};

mod layout;
mod table;
use table::*;
mod actions;
use actions::*;
mod cells;
use cells::*;
mod completion;
use completion::*;
mod highlight;
pub(in crate::app) use highlight::*;
pub(in crate::app::editor) use cells::shown_input;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

/// Formats implemented by this editor. CE HUD messages retain their own
/// storage-specific syntax, labels, and fixed-index structural protections.
pub(in crate::app) fn supports_group(group: u32) -> bool {
    matches!(group, strings::MULTILINGUAL_GROUP | strings::CLASSIC_GROUP | strings::HUD_GROUP)
}

/// Whether the tag pane shows the strings or the plain field tree.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(in crate::app) enum StringListTab {
    #[default]
    Strings,
    Fields,
}

/// How many choices the completion list shows before it scrolls and gains
/// a filter box.
const COMPLETION_ROWS: usize = 12;
const ROW_HEIGHT: f32 = 36.0;
const HEADER_HEIGHT: f32 = TABLE_HEADER_HEIGHT;
const GROUPED_ROWS_HELP: &str = "Choose Sheet in View to insert, cut, copy or paste whole strings. Text-field copy/paste remains available.";
/// The gap the text leaves before a colour for its swatch.
const SWATCH_SPACE: f32 = 16.0;
const SWATCH_SIZE: f32 = 10.0;

/// What the Strings tab remembers between frames, per pane and tag.
#[derive(Clone, Default)]
struct StringListView {
    tab: StringListTab,
    language: usize,
    /// Selected strings, by index into the list.
    selected: BTreeSet<usize>,
    /// Where a shift-click extends the selection from.
    anchor: Option<usize>,
    /// Scroll this string into view on the next frame.
    scroll_to: Option<usize>,
    /// Reveal a moved group header without changing its disclosure state.
    scroll_group: Option<String>,
    can_scroll_up: bool,
    can_scroll_down: bool,
    focus_new: Option<usize>,
    completion: CompletionView,
    wrapped_rows: Option<Arc<WrappedRows>>,
    /// The display rows Find's matches fall on, kept for the scroll bar's
    /// marks (see `table::string_find_marks`).
    find_rows: Option<table::StringFindRows>,
    document: Option<u64>,
    history_epoch: u64,
    grouped: Option<bool>,
    collect_ungrouped: bool,
    sort: StringSort,
    descending: bool,
    expanded: BTreeSet<String>,
    scroll_edge: Option<bool>,
    scroll_page: Option<i32>,
    scroll_offset: f32,
    page_height: f32,
    table_layout: Option<Arc<TableLayout>>,
    /// Generated group additions stay below sorted members until renamed.
    new_group_ids: Vec<String>,
    group_rename: Option<GroupRename>,
    id_column_width: f32,
}

#[derive(Clone)]
struct GroupRename {
    prefix: String,
    text: String,
    /// Only tag contents can invalidate the draft; index/render epochs cannot.
    content_stamp: crate::core::document::ContentStamp,
    focus: bool,
    error: Option<String>,
    pending_merge: Option<String>,
}

#[derive(Clone)]
struct GroupMenuTarget {
    prefix: String,
    indices: BTreeSet<usize>,
    below: usize,
    revision: DrawRevision,
}

struct TableLayout {
    revision: DrawRevision,
    visible: Arc<Vec<usize>>,
    grouped: bool,
    collect_ungrouped: bool,
    sort: StringSort,
    descending: bool,
    expanded: BTreeSet<String>,
    editable: bool,
    new_group_ids: Vec<String>,
    rows: Arc<display::Layout>,
}

fn table_layout(cache: &ListCache, view: &mut StringListView, editable: bool) -> Arc<display::Layout> {
    let grouped = view.grouped == Some(true);
    view.new_group_ids.retain(|id| cache.list.entries.iter().any(|entry| entry.id.as_ref() == Some(id)));
    if let Some(layout) = &view.table_layout
        && layout.revision == cache.revision && Arc::ptr_eq(&layout.visible, &cache.visible)
        && layout.grouped == grouped && layout.collect_ungrouped == view.collect_ungrouped && layout.sort == view.sort && layout.descending == view.descending
        && layout.expanded == view.expanded && layout.editable == editable
        && layout.new_group_ids == view.new_group_ids {
        return layout.rows.clone();
    }
    let options = display::LayoutOptions {
        grouped,
        sort: view.sort,
        descending: view.descending,
        expanded: &view.expanded,
        filtered: cache.filter_key.is_some(),
        editable,
    };
    let mut rows = display::layout_with_ungrouped(&cache.list, &cache.visible, options, view.collect_ungrouped);
    if view.sort == StringSort::StringId { rows.place_new_group_entries_last(&cache.list, &view.new_group_ids); }
    let rows = Arc::new(rows);
    view.table_layout = Some(Arc::new(TableLayout {
        revision: cache.revision,
        visible: cache.visible.clone(),
        grouped,
        collect_ungrouped: view.collect_ungrouped,
        sort: view.sort,
        descending: view.descending,
        expanded: view.expanded.clone(),
        editable,
        new_group_ids: view.new_group_ids.clone(),
        rows: rows.clone(),
    }));
    rows
}

#[derive(Clone, PartialEq)]
struct WrapLayout {
    revision: DrawRevision,
    language: usize,
    widths: Vec<f32>,
    font: egui::FontId,
    pixels_per_point: f32,
}

#[derive(Clone)]
struct WrappedRows {
    layout: WrapLayout,
    heights: Vec<f32>,
    /// Each entry's [`wrap_key`], in entry order: what its height was measured
    /// from.
    keys: Vec<u64>,
}

impl WrappedRows {
    /// Whether these heights were measured at the same widths, font and scale,
    /// so an entry whose text is unchanged keeps its height.
    fn same_geometry(&self, layout: &WrapLayout) -> bool {
        self.layout.widths == layout.widths
            && self.layout.font == layout.font
            && self.layout.pixels_per_point == layout.pixels_per_point
    }
}

/// What one entry's wrapped height depends on besides the geometry: its shown
/// text, and its id when the id column wraps too.
fn wrap_key(text: &str, id: Option<&str>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    id.hash(&mut hasher);
    hasher.finish()
}

/// The wrapped heights for `layout`. An edit or a language switch changes the
/// layout's revision, but at the same geometry only the entries whose text
/// changed need laying out again: the rest keep the height measured from the
/// same text, found by key so an insert or delete that shifts entries does
/// not invalidate them. A width, font or scale change measures everything.
fn wrapped_rows(
    previous: Option<&WrappedRows>,
    layout: WrapLayout,
    keys: Vec<u64>,
    mut measure: impl FnMut(usize) -> f32,
) -> WrappedRows {
    let known: std::collections::HashMap<u64, f32> = previous
        .filter(|rows| rows.same_geometry(&layout))
        .map(|rows| rows.keys.iter().copied().zip(rows.heights.iter().copied()).collect())
        .unwrap_or_default();
    let heights = keys
        .iter()
        .enumerate()
        .map(|(index, key)| known.get(key).copied().unwrap_or_else(|| measure(index)))
        .collect();
    WrappedRows { layout, heights, keys }
}

struct StringDrop {
    indices: BTreeSet<usize>,
    before: usize,
    whole_group: bool,
    copy: bool,
    target_group: Option<usize>,
}

#[derive(Clone)]
struct StringRowDrag {
    table: egui::Id,
    indices: BTreeSet<usize>,
    whole_group: bool,
}

#[derive(Clone)]
struct StringTableFocus {
    document: Option<row_clipboard::RowDocument>,
    pane: egui::Id,
}

/// One cell of a string row: its id, or its text in language `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum StringCell {
    Id,
    Text(usize),
}

/// The draft-buffer key of `row`'s `cell` in the string list `tag_key`.
pub(in crate::app) fn string_cell_key(tag_key: &str, row: usize, cell: StringCell) -> String {
    match cell {
        StringCell::Id => format!("{tag_key}|strings|{row}|id"),
        StringCell::Text(language) => format!("{tag_key}|strings|{row}|{language}"),
    }
}

/// The prefix every string-cell draft key of `tag_key` starts with.
pub(in crate::app) fn string_draft_prefix(tag_key: &str) -> String {
    format!("{tag_key}|strings|")
}

/// The id a string list's view state is kept under: the one
/// `FieldEditContext::widget_id("string list view")` gives in `scope`.
pub(in crate::app) fn string_list_view_id(scope: &str, key: &str) -> egui::Id {
    crate::app::editor::field_widget_id(scope, key, "string list view")
}

pub(in crate::app) fn select_pasted_rows(ctx: &egui::Context, scope: &str, key: &str, selected: BTreeSet<usize>) {
    let id = string_list_view_id(scope, key);
    let mut view = ctx.data(|data| data.get_temp::<StringListView>(id)).unwrap_or_default();
    view.selected = selected;
    view.anchor = view.selected.first().copied();
    view.scroll_to = view.anchor;
    view.completion.close();
    ctx.data_mut(|data| data.insert_temp(id, view));
}

/// Notify every pane showing this document that row indices were restored by
/// history. Presentation choices remain pane-local and survive the step.
pub(in crate::app) fn bump_history_epoch(ctx: &egui::Context, document: u64) {
    let id=egui::Id::unique(("string list history epoch",document));
    ctx.data_mut(|data| {
        let epoch=data.get_temp::<u64>(id).unwrap_or_default().wrapping_add(1);
        data.insert_temp(id,epoch);
    });
}

#[derive(Clone)]
struct StringTextMenu {
    id: egui::Id,
    text: String,
    selection: Option<egui::text::CCursorRange>,
}

#[derive(Clone)]
enum StringTextCommand {
    Cut(egui::text::CCursorRange),
    Paste(Option<egui::text::CCursorRange>),
    SelectAll(egui::text::CCursorRange),
}

/// The completion list of the cell being typed in.
#[derive(Clone, Default)]
struct CompletionView {
    /// The draft key of the cell it was last shown for.
    cell: String,
    /// What it completes, while it is open.
    open: Option<strings::Completion>,
    /// The highlighted row of the filtered list.
    highlighted: usize,
    /// Scroll the highlighted row into view on the next frame.
    scroll: bool,
    /// What the list's filter box holds.
    filter: String,
    /// The filter box had focus at the end of the last frame.
    filter_focused: bool,
    /// The pointer was over the list last frame: a click there takes focus
    /// from the cell, and must not commit what it holds.
    hovered: bool,
    /// The `&` or `#` whose list Escape closed; it stays closed until the
    /// cursor leaves that name.
    dismissed_at: Option<usize>,
}

impl CompletionView {
    fn close(&mut self) {
        self.open = None;
        self.filter.clear();
        self.filter_focused = false;
        self.hovered = false;
    }
}

/// The tag's strings, read once per change to the tag.
struct ListCache {
    revision: DrawRevision,
    list: Arc<StringList>,
    /// Find's matching cells while Filter Results is enabled.
    filter_key: Option<Arc<FindMatchingCells>>,
    visible: Arc<Vec<usize>>,
    /// How many strings carry each id, counted once per decoded list.
    id_counts: Arc<IdCounts>,
}

/// Draw the Strings / Tag Fields toggle for a string list tag, and the
/// Strings tab when it is the one shown. Returns whether it drew the tab,
/// leaving nothing for the field tree.
pub(super) fn draw_string_list_tag(
    ui: &mut Ui,
    tag: &TagFile,
    document_revision: DrawRevision,
    game: Option<GameId>,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
) -> bool {
    // What the list shows comes from the document's own contents: the kit's
    // generation (bumped by closing any tag, index installs, renames) and the
    // render-method epoch (any shader edit in the kit) do not change a string.
    // Keyed on the whole revision, every cache below re-decoded the list,
    // rebuilt its layout and re-wrapped every string on those events, and an
    // open group menu said the group had changed. HUD locking, the one kit
    // fact the table reads, is read live each frame.
    let document_revision = DrawRevision { kit_generation: 0, render_method_epoch: 0, ..document_revision };
    let view_id = edit.widget_id("string list view");
    // Taken out and put back at the end rather than copied out and in: the
    // view holds the selection and drafts, two whole copies a frame.
    let mut view: StringListView = ui.data_mut(|data| data.remove_temp(view_id)).unwrap_or_default();
    if view.document != Some(document_revision.document) {
        // Reload/discard replaces the document, not its still-open pane.
        // Keep presentation choices, but forget indices and drafts tied to
        // the old contents. Closing/reopening gets a new tile scope instead.
        view = StringListView {
            tab: view.tab, language: view.language, document: Some(document_revision.document),
            grouped: view.grouped, collect_ungrouped: view.collect_ungrouped,
            sort: view.sort, descending: view.descending,
            expanded: view.expanded, id_column_width: view.id_column_width,
            ..Default::default()
        };
    }
    let history_epoch=ui.data(|data|data.get_temp::<u64>(egui::Id::unique((
        "string list history epoch",document_revision.document)))).unwrap_or_default();
    if view.history_epoch != history_epoch {
        view.history_epoch=history_epoch;
        view.selected.clear();
        view.anchor=None;
        view.scroll_to=None;
        view.scroll_group=None;
        view.focus_new=None;
        view.completion.close();
    }
    let jump_id = string_find_jump_id(edit.view_scope, edit.tag_key);
    let jump = ui.data_mut(|data| {
        let jump = data.get_temp::<FindOccurrence>(jump_id);
        data.remove::<FindOccurrence>(jump_id);
        jump
    });
    if let Some(hit) = &jump {
        view.tab = StringListTab::Strings;
        view.scroll_to = hit.kind.string_row();
        if let FindTargetKind::StringText { language, .. } = hit.kind { view.language = language; }
        view.completion.close();
        // Only a string row's match selects text in a box; any other kind,
        // or a range that falls inside a character, leaves the cursor alone.
        let target = match hit.kind {
            FindTargetKind::StringId(row) => Some(("string id", string_cell_key(edit.tag_key, row, StringCell::Id))),
            FindTargetKind::StringText { index: row, language } => {
                Some(("string text", string_cell_key(edit.tag_key, row, StringCell::Text(language))))
            }
            _ => None,
        };
        if let Some((salt, key)) = target
            && let Some((start, end)) = match_char_range(&hit.text, &hit.range)
        {
            let id = edit.widget_id((salt, &key));
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(start), egui::text::CCursor::new(end))));
            state.store(ui.ctx(), id);
        }
    }
    draw_preview_panel_toggle(
        ui,
        &mut view.tab,
        StringListTab::Fields,
        StringListTab::Strings,
        "Strings Editor",
        ButtonIcon::UnicodeStringList,
    );
    ui.add_space(6.0);
    let drew = view.tab == StringListTab::Strings;
    if drew {
        match cached_list(ui, edit, tag, document_revision, &mut view) {
            Some(cache) => {
                if view.grouped.is_none() {
                    view.grouped = Some(cache.list.storage == Storage::Multilingual && fields::string_editors::is_hud_message_list(edit));
                }
                draw_strings(ui, &cache, game, expert_mode, edit, &mut view);
            },
            None => {
                ui.label(RichText::new("This tag's strings could not be read.").color(subtle_dark()));
            }
        }
    }
    ui.data_mut(|data| data.insert_temp(view_id, view));
    drew
}

/// Decode once per document change and rebuild visible rows when Find's
/// Filter Results match set changes.
fn cached_list(
    ui: &Ui,
    edit: &FieldEditContext<'_>,
    tag: &TagFile,
    revision: DrawRevision,
    view: &mut StringListView,
) -> Option<Arc<ListCache>> {
    let cache_id = edit.widget_id("string list cache");
    let cached: Option<Arc<ListCache>> = ui.data_mut(|data| data.get_temp(cache_id));
    let (list, id_counts) = match &cached {
        Some(cache) if cache.revision == revision => (cache.list.clone(), cache.id_counts.clone()),
        _ => {
            let list = strings::read_string_list(tag)?;
            let id_counts = Arc::new(IdCounts::of(&list));
            (Arc::new(list), id_counts)
        }
    };
    view.language = view.language.min(list.languages.len().saturating_sub(1));
    let filter_key = string_find_snapshot(ui, edit.view_scope, edit.tag_key)
        .filter(|snapshot| snapshot.filter_results && !snapshot.query.is_empty())
        .map(|snapshot| snapshot.matching_cells.clone());
    if let Some(cache) = &cached
        && cache.revision == revision
        && match (&cache.filter_key, &filter_key) {
            (None, None) => true,
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            _ => false,
        }
    {
        return Some(cache.clone());
    }
    let visible = if let Some(matches) = &filter_key {
        matches.iter().filter(|(key, _, _)| *key == edit.tag_key)
            .filter_map(|(_, _, kind)| kind.string_row()).filter(|&index| index < list.entries.len())
            .collect::<BTreeSet<_>>().into_iter().collect()
    } else { (0..list.entries.len()).collect() };
    let cache = Arc::new(ListCache { revision, list, filter_key, visible: Arc::new(visible), id_counts });
    ui.data_mut(|data| data.insert_temp(cache_id, cache.clone()));
    Some(cache)
}

pub(in crate::app) fn publish_find_context(ui: &Ui, kit: KitId, edit: &FieldEditContext<'_>) {
    let Some(cache) = ui.data(|data| data.get_temp::<Arc<ListCache>>(edit.widget_id("string list cache"))) else { return; };
    // Read in place: the pane drew (and stored) its view just before this,
    // and copying the whole view out each frame only to read three fields
    // cost a copy of the selection set besides the one the context keeps.
    let view_id = edit.widget_id("string list view");
    let Some((selected, language, editor_active)) = ui.data_mut(|data| {
        let view = data.get_temp_mut_or_default::<StringListView>(view_id);
        view.document.is_some().then(|| (view.selected.clone(), view.language, view.tab == StringListTab::Strings))
    }) else { return; };
    let context = StringFindContext { selected, kit, tag_key: edit.tag_key.to_owned(), scope: edit.view_scope.to_owned(), game: edit.game,
        definitions_root: edit.definitions_root.map(Path::to_path_buf), language,
        languages: cache.list.languages.iter().map(|language| language.name.clone()).collect(),
        has_ids: cache.list.storage.has_ids(), editor_active };
    let other_pane = string_find_context(ui.ctx(), kit, edit.tag_key).is_some_and(|previous| previous.scope != context.scope);
    // In split views retain the last interacted pane instead of whichever
    // duplicate happened to render last.
    if !other_pane || ui.rect_contains_pointer(ui.max_rect()) {
        publish_string_find_context(ui.ctx(), edit.tag_key, context);
    }
}

fn string_find_snapshot(ui: &Ui, scope: &str, key: &str) -> Option<Arc<FindRenderSnapshot>> {
    ui.data(|data| data.get_temp::<Arc<FindRenderSnapshot>>(find_render_snapshot_id()))
        .filter(|snapshot| snapshot.string_context.as_ref().is_some_and(|context| context.tag_key == key && context.scope == scope))
}

/// What the toolbar and keys asked for this frame, applied after the table
/// so a cell's commit, made against the indices the table drew, goes first.
#[derive(Default)]
struct ToolbarActions {
    add: bool,
    group_add: Option<(String, usize)>,
    group_duplicate: Option<(String, usize)>,
    group_rename: Option<(String, String)>,
    approve_group_merge: bool,
    cancel_group_rename: bool,
    insert: bool,
    insert_below: bool,
    duplicate: bool,
    remove: bool,
    copy: bool,
    cut: bool,
    paste: Option<(PasteMode, RowData)>,
}

fn draw_strings(
    ui: &mut Ui,
    cache: &ListCache,
    game: Option<GameId>,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
    view: &mut StringListView,
) {
    if cache.list.storage == Storage::HudMessages {
        egui::Frame::NONE
            .stroke(Stroke::new(1.0, foundation_block_edge()))
            .corner_radius(FOUNDATION_CONTAINER_RADIUS)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add(button_icon_image(ui, ButtonIcon::Warning, ui.visuals().warn_fg_color, 16.0));
                    ui.add(egui::Label::new(RichText::new(edit.hud_message_usage.warning()).color(text_dark())).wrap());
                });
            });
        ui.add_space(8.0);
    }
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, foundation_block_edge()))
        .corner_radius(FOUNDATION_CONTAINER_RADIUS)
        .show(ui, |ui| {
            // Table stripes extend into cell spacing; keep them inside the frame.
            ui.shrink_clip_rect(ui.max_rect());
            draw_strings_frame(ui, cache, game, expert_mode, edit, view);
        });
}

/// A match's byte range in its text as a character range, which is what a
/// text box's cursor counts; `None` when either end falls inside a character
/// or past the text.
fn match_char_range(text: &str, range: &std::ops::Range<usize>) -> Option<(usize, usize)> {
    let start = text.get(..range.start)?.chars().count();
    let end = text.get(..range.end)?.chars().count();
    Some((start, end))
}
