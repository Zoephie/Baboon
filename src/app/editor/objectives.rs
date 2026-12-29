//! The Objectives page over a scenario: its AI objectives as Sapien's
//! objectives window shows them, one objective's tasks as an indented tree
//! with Sapien's columns, and the selected task's fields below.
//!
//! The tree moves the way Sapien's do (Ctrl+arrows on the selected task), and
//! rows can also be dragged: between two rows to go there, onto a row to
//! become its last child. Every change is queued as an [`ObjectiveOp`] or a
//! plain field edit and applied by the document after the frame, so it is one
//! undo step like any other edit. The tree itself, and what each move does to
//! priorities, is `blam_tags::objectives`'.

use super::*;
use crate::core::document::ops::{CopiedObjective, CopiedTasks, ObjectiveEdit, ObjectiveOp};
use crate::core::document::value::append_field_path_for;
use crate::core::game::{GameFacts, GameId};
use crate::app::editor::fields::{ScriptPopoutEnd, draw_script_popout, pressed_at};
use blam_tags::TagKey;
use blam_tags::objectives::{self as obj, TaskTree};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::editor::fields::{BoxPart, draw_foundation_card};
use std::collections::{HashMap, HashSet};
use crate::app::prefs::TaskDensity;

const SCENARIO_GROUP: u32 = u32::from_be_bytes(*b"scnr");
const OBJECTIVE_LIST_WIDTH: f32 = 244.0;
/// The objective list folded to its Show button.
const FOLDED_LIST_WIDTH: f32 = 24.0;
/// The room between the page's panes.
const PANE_GAP: f32 = 8.0;
/// A pane's inset, as the previews' panes have.
const PANE_PADDING: f32 = 8.0;
/// A card body's inset at either side.
const CARD_MARGIN: f32 = 16.0;
/// A card body's inset at its foot.
const CARD_BOTTOM_MARGIN: f32 = 8.0;
/// The objective list's rows from its card's sides.
const LIST_INSET: f32 = 8.0;
/// A card body's own left and right margin.
fn foundation_body_margin_x() -> f32 {
    CARD_MARGIN
}
/// The Tasks card's footer, as tall as the Strings Editor's.
const FOOTER_HEIGHT: f32 = BUTTON_HEIGHT + 4.0;
/// The objective's name box and its zone and folder dropdowns.
const NAME_FIELD_WIDTH: f32 = 220.0;
/// A task row's disclosure button or grip.
/// The column a parent's chevron sits in; childless rows keep it empty, so
/// names on one level line up.
const DISCLOSURE_WIDTH: f32 = 16.0;
/// A task row's height at the Default density: roomy, as the Strings
/// Editor's rows are. Also the objective list's least height.
const ROW_HEIGHT: f32 = 34.0;
/// The space between a header's box and the controls in it, above and
/// below: a task row's at the Default density.
const ROW_INSET: f32 = 5.0;
/// The height of a task row's controls: the row less its insets, so they sit
/// inside its box.
const CONTROL_HEIGHT: f32 = ROW_HEIGHT - 2.0 * ROW_INSET;
/// A task row's height at `density`: its controls, and the room it leaves
/// above and below them.
fn task_row_height(density: TaskDensity) -> f32 {
    CONTROL_HEIGHT + 2.0 * density.inset()
}

/// The space between a task row's last column and the right of its box.
const ROW_END_PAD: f32 = 6.0;
/// The space between two task rows: none, a line under each parting them,
/// as in the Strings Editor.
const ROW_GAP: f32 = 0.0;
/// The gap between rows in the View menu's Spaced rows.
const SPACED_ROW_GAP: f32 = 4.0;

/// The gap between task rows: none while banded, a little while spaced.
fn row_gap(spaced: bool) -> f32 {
    if spaced { SPACED_ROW_GAP } else { ROW_GAP }
}
/// The selected task's fields, to the right of the task table.
const PROPERTIES_MIN_WIDTH: f32 = 320.0;
/// The task fields panel's width beside the table in the 3D view's window.
const COMPACT_FIELDS_WIDTH: f32 = 300.0;
/// The least width a narrowed dropdown's list opens at.
const COMPACT_POPUP_WIDTH: f32 = 150.0;
/// One priority-block column per depth: Sapien's coloured blocks left of the
/// task names, one column per level of nesting.
const BAR_STEP: f32 = 10.0;
const BAR_WIDTH: f32 = 6.0;
/// The block colours, in the order Sapien hands them out: down each list's
/// priority levels, then on to the next depth.
const BAR_COLORS: [egui::Color32; 10] = [
    egui::Color32::from_rgb(0xE0, 0x1C, 0xE0), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0x1C, 0xD8, 0xF0), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0xF0, 0x1C, 0x7C), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0xF0, 0x80, 0x10), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0x1C, 0xE0, 0x80), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0x80, 0x1C, 0xF0), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0xE8, 0xD8, 0x1C), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0x30, 0x70, 0xF0), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0x90, 0xE0, 0x1C), // fixed: Sapien's block colours, so a task looks the same in both
    egui::Color32::from_rgb(0xF0, 0x48, 0x30), // fixed: Sapien's block colours, so a task looks the same in both
];

/// The colour of the block for a task at `depth` in priority level `level`.
fn bar_color(depth: usize, level: usize) -> egui::Color32 {
    BAR_COLORS[(depth * (depth + 1) / 2 + level) % BAR_COLORS.len()]
}

/// What the table draws: the visible rows in order, and for each task the
/// last visible row of its subtree, so its block can run down past its
/// children as Sapien's does.
struct VisibleRows {
    rows: Vec<(usize, usize)>,
    last_row: HashMap<usize, usize>,
}

fn visible_rows(tree: &TaskTree, collapsed: &HashSet<usize>) -> VisibleRows {
    let mut rows = Vec::new();
    let mut hidden_below: Option<usize> = None;
    for (task, depth) in tree.walk() {
        if let Some(limit) = hidden_below {
            if depth > limit {
                continue;
            }
            hidden_below = None;
        }
        rows.push((task, depth));
        if collapsed.contains(&task) {
            hidden_below = Some(depth);
        }
    }
    // A task's subtree ends at the row before the next one no deeper than it.
    let mut last_row = HashMap::new();
    for (i, &(task, depth)) in rows.iter().enumerate() {
        let end = rows[i + 1..].iter().position(|&(_, d)| d <= depth).map_or(rows.len() - 1, |n| i + n);
        last_row.insert(task, end);
    }
    VisibleRows { rows, last_row }
}

/// Whether `group_tag` in `game` gets the Objectives page: scenarios of the
/// games whose objectives keep their tasks as a tree.
pub(in crate::app) fn supports(group_tag: u32, game: Option<GameId>) -> bool {
    group_tag == SCENARIO_GROUP
        && matches!(game, Some(GameId::Halo3 | GameId::Halo3Odst | GameId::HaloReach | GameId::Halo4))
}

/// What one scenario's Objectives page keeps between frames.
#[derive(Default)]
pub(in crate::app) struct ObjectivesViewState {
    /// The Objectives page is showing, rather than Tag Fields.
    pub(in crate::app) active: bool,
    pub(in crate::app) objective: usize,
    /// The task the fields panel and Ctrl+arrows act on: the last one
    /// clicked.
    selected: Option<usize>,
    /// Every selected task, `selected` among them: Ctrl+click adds or
    /// removes one, Shift+click a run of rows. Add, Delete and Copy act on
    /// all of them.
    picked: HashSet<usize>,
    /// Where a Shift+click's run starts: the last task clicked without Shift.
    anchor: Option<usize>,
    /// Tasks copied with Ctrl+C, for Ctrl+V into any objective of this
    /// scenario.
    clipboard: Option<CopiedTasks>,
    /// The copied or cut tasks, marked with marching ants until they are
    /// pasted (a cut) or Escape ends it.
    marked: Option<ClipMark>,
    /// The document the page shows, as drawn last: a drag carries it, so
    /// one let go over another scenario's page beside it does nothing there.
    document: u64,
    /// The marked rows drawn this frame, outlined once every row is so the
    /// next row's fill never covers the outline.
    mark_rects: Vec<egui::Rect>,
    /// What the pointer is over this frame that the hint line explains (a
    /// gap between two blocks), shown next frame.
    hint: Option<&'static str>,
    hint_next: Option<&'static str>,
    /// The clickable gaps between priority blocks the rows found, handled
    /// once every row is drawn so the row below never covers one.
    seams: Vec<TieSeam>,
    /// Each task's own piece of its priority block, by task, as drawn this
    /// frame: what a hovered chain chip outlines.
    spans: HashMap<usize, egui::Rect>,
    /// The bottom of the last task row drawn: a click in the table below it
    /// selects nothing.
    rows_bottom: f32,
    /// Where a dragged task would land, drawn once every row is: drawn with
    /// its row, the next row's fill would cover the half of a line between
    /// them that runs over it.
    drop_marker: Vec<egui::Shape>,
    /// The lines between rows that insert a task there, found as the rows
    /// draw and handled once every row is, like `seams`.
    insert_spots: Vec<InsertSpot>,
    /// Tasks whose children are hidden, by block index; forgotten when the
    /// objective or its task count changes, since indices move.
    collapsed: HashSet<usize>,
    collapsed_for: (usize, usize),
    /// The selected task's activation script as it is being typed: the
    /// objective, the task, and the text.
    script_draft: Option<(usize, usize, String)>,
    /// The script editor popped out below the Conditions box: the
    /// objective, the task, the box and the pop-out, as drawn last frame.
    script_popout: Option<(usize, usize, egui::Rect, egui::Rect)>,
    /// Whether a text box had the keyboard at the end of last frame. egui
    /// drops the focus on Escape before the page sees the key, so without
    /// this the Escape that cancels an edit would clear the selection too.
    typing: bool,
    /// Ctrl+arrows act on the selection: set by a click on a row, cleared by
    /// a click elsewhere.
    keyboard: bool,
    /// A task's name being edited in its row: the objective, the task, the
    /// text, and whether the text box has been given focus yet.
    renaming: Option<(usize, usize, String, bool)>,
    /// Whether the task under the last press on a name was already selected
    /// then: a click on an already-selected name renames it.
    press_on_selected: bool,
    /// The objective's name being edited in the header: the objective, the
    /// text, and whether the box has been given focus yet.
    renaming_objective: Option<(usize, String, bool)>,
    /// The New objective or New folder dialog, while it is open.
    dialog: Option<ListDialog>,
    /// The page's Objectives list is folded away, so the task fields take its
    /// width.
    list_folded: bool,
    /// The Task and Conditions columns' widths on the page, once dragged.
    column_widths: [Option<f32>; 2],
    /// Conditions' width this frame when it hasn't been dragged: as much
    /// as lets the whole row show in the page's room, from
    /// `CONDITIONS_FIT_MIN` to its usual width.
    fitted_conditions: Option<f32>,
    /// A Scroll to Top (`false`) or Scroll to Bottom (`true`) to make.
    scroll_edge: Option<bool>,
    /// Whether the task table can scroll up, or down, from where it is.
    can_scroll: (bool, bool),
    /// How far the task table scrolls, top to bottom.
    scroll_room: f32,
    /// How far across the task table was scrolled last frame, which the
    /// header above it follows.
    scroll_across: f32,
    /// What a task's right-click menu picked, done once the rows are drawn.
    task_action: Option<TaskAction>,
    /// Drawn this frame in the 3D view's floating window rather than the
    /// page's tab: narrower columns, the fields panel beside the table or
    /// below it, and no objective list (the 3D view's Hierarchy picks it).
    compact: bool,
    /// Folders made here this session. A folder records no tree of its own,
    /// so the objectives tree shows the folders objectives are in, and these
    /// while they are still empty.
    new_folders: Vec<usize>,
    /// Where the objective showing lands when a drag in the list moves it:
    /// the move lands at the end of the frame, so the page goes on showing
    /// its old index until then and moves to this one next frame, if the
    /// objective there has its name (the move landed). By index and name:
    /// shipped scenarios have unnamed and same-named objectives.
    follow: Option<(usize, String)>,
    /// The #fps column's counts, taken once per edit of the scenario.
    firing_points: FiringPoints,
    /// Where each task's row and name were drawn last frame, for tests to
    /// point at.
    #[cfg(test)]
    rows: Vec<(usize, egui::Rect, egui::Rect)>,
    /// Where the Conditions box was drawn last frame.
    #[cfg(test)]
    conditions_box: Option<egui::Rect>,
}

impl ObjectivesViewState {
    /// What carries over when the tag is reloaded from disk, its edits
    /// discarded: the page showing, the objective picked (the page clamps
    /// one past the end), the list folded or not, the columns' widths, the
    /// folded parents and the copied tasks. Selections, renames and dialogs
    /// were about the discarded edits.
    pub(in crate::app) fn kept_through_reload(self) -> Self {
        Self {
            active: self.active,
            objective: self.objective,
            list_folded: self.list_folded,
            column_widths: self.column_widths,
            collapsed: self.collapsed,
            collapsed_for: self.collapsed_for,
            clipboard: self.clipboard,
            compact: self.compact,
            ..Default::default()
        }
    }

    /// Show `objective`, with `task` (if any) the only task selected: what a
    /// Hierarchy row or the AI Objectives card asks of the 3D view's window.
    pub(in crate::app) fn show_task(&mut self, objective: usize, task: Option<usize>) {
        if self.objective != objective {
            self.objective = objective;
            self.renaming = None;
            self.renaming_objective = None;
            self.script_popout = None;
        }
        match task {
            Some(task) => self.select_only(task),
            None => self.clear_selection(),
        }
    }

    /// The task the fields panel shows.
    pub(in crate::app) fn selected_task(&self) -> Option<usize> {
        self.selected
    }

    /// Select `task` alone.
    fn select_only(&mut self, task: usize) {
        if self.selected != Some(task) {
            self.script_draft = None;
        }
        self.selected = Some(task);
        self.anchor = Some(task);
        self.picked = HashSet::from([task]);
    }

    /// Select `tasks` (the first takes the fields panel), or nothing.
    fn select_all_of(&mut self, tasks: impl IntoIterator<Item = usize>) {
        self.picked = tasks.into_iter().collect();
        let first = self.picked.iter().min().copied();
        self.selected = first;
        self.anchor = first;
        self.script_draft = None;
    }

    /// The Task and Conditions widths the page draws: as dragged, and
    /// Conditions fitted to the room when it hasn't been.
    fn shown_widths(&self) -> [Option<f32>; 2] {
        let [task, conditions] = self.column_widths;
        [task, conditions.or(self.fitted_conditions)]
    }

    fn clear_selection(&mut self) {
        self.selected = None;
        self.anchor = None;
        self.picked.clear();
        self.script_draft = None;
    }

    fn is_picked(&self, task: usize) -> bool {
        self.picked.contains(&task) || self.selected == Some(task)
    }

    /// The selected tasks, in block order.
    fn picked_tasks(&self) -> Vec<usize> {
        let mut tasks: Vec<usize> = self.picked.iter().copied().chain(self.selected).collect();
        tasks.sort_unstable();
        tasks.dedup();
        tasks
    }
}

/// A dialog the objective list opened.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ListDialog {
    /// A new top-level folder, named `name`.
    NewFolder { name: String, focused: bool },
    /// A new objective: its name, zone and folder.
    NewObjective { name: String, zone: Option<usize>, folder: Option<usize>, focused: bool },
    /// Delete this objective, once the user says so.
    DeleteObjective { objective: usize },
    /// Copy this objective, with the scenario's things it names that `keep`
    /// keeps.
    CopyObjective { objective: usize, keep: obj::ObjectivePaste },
    /// Paste the copied objective as `name` in `folder`, and in `zone` when
    /// the copy did not keep its own.
    PasteObjective { name: String, zone: Option<usize>, folder: Option<usize>, focused: bool },
}

/// The kinds of scenario data a copy can carry, for the Copy dialog: each
/// with its checkbox's text and what it covers.
type KeepFlag = fn(&mut obj::ObjectivePaste) -> &mut bool;

const COPY_KEEPS: [(&str, &str, KeepFlag); 7] = [
    ("Zone and areas", "The objective's zone and each task's areas. Without them the paste asks for a zone.", |k| &mut k.zone_and_areas),
    ("Directions", "Each task's direction.", |k| &mut k.directions),
    ("Squad references", "Each task's follow squad.", |k| &mut k.squads),
    ("Squad group references", "Each task's squad group filter.", |k| &mut k.squad_groups),
    ("Scripts", "Each task's entry, command and exhaustion scripts.", |k| &mut k.scripts),
    ("Conditions", "Each task's condition script.", |k| &mut k.conditions),
    ("Opposing objectives", "The objectives this one opposes.", |k| &mut k.opposing_objectives),
];

/// What the last copy kept: the Copy dialog starts from it.
fn copy_keep_id() -> egui::Id {
    egui::Id::NULL.with("objectives page copy keep")
}

/// The names of what `keep` keeps, for the Paste dialog.
fn kept_names(mut keep: obj::ObjectivePaste) -> Vec<&'static str> {
    COPY_KEEPS.iter().filter(|(_, _, flag)| *flag(&mut keep)).map(|(name, _, _)| *name).collect()
}

/// An objective copied with Copy on the Objectives page. It is kept for the
/// whole app, not the page, so it can be pasted into another scenario's.
#[derive(Clone)]
struct ObjectiveClipboard {
    copy: CopiedObjective,
    /// What of its scenario's things it keeps when pasted.
    keep: obj::ObjectivePaste,
    /// The game of the scenario it came from: it pastes only into the same.
    game: Option<GameId>,
    /// That scenario, to say where it came from.
    from: String,
}

/// Tasks copied or cut on the page: their objective and tasks, whether a
/// paste moves them (a cut), and the document's revision when they were
/// marked. Any edit since moves task numbers about, so the mark (and a cut
/// with it) ends then; the copies stay to paste.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ClipMark {
    objective: usize,
    tasks: Vec<usize>,
    cut: bool,
    revision: (u64, u64),
}

impl ClipMark {
    fn color(&self) -> egui::Color32 {
        if self.cut { crate::app::ui_kit::clipboard_cut_mark() } else { crate::app::ui_kit::clipboard_copy_mark() }
    }
}

fn objective_clipboard_id() -> egui::Id {
    egui::Id::NULL.with("objectives page clipboard")
}

fn objective_clipboard(ctx: &egui::Context) -> Option<ObjectiveClipboard> {
    ctx.data(|data| data.get_temp::<ObjectiveClipboard>(objective_clipboard_id()))
}

/// What the objective list's buttons and right-click menu do to an
/// objective.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectiveAction {
    Duplicate,
    Copy,
    Paste,
    Delete,
    NewObjective,
    NewFolder,
}

/// What a dragged row carries.
#[derive(Clone, Copy, Debug)]
struct TaskDrag {
    /// The document it was dragged from ([`ObjectivesViewState::document`]).
    document: u64,
    objective: usize,
    task: usize,
}

/// A dragged row of the objective list, and the document it was dragged
/// from ([`ObjectivesViewState::document`]).
#[derive(Clone, Copy, Debug)]
struct ListDragged(u64, ListDrag);

/// What a dragged row of the objective list carries.
#[derive(Clone, Copy, Debug)]
enum ListDrag {
    Objective(usize),
    Folder(usize),
}

/// A row of the objective list as drawn this frame, for a drag to land on.
#[derive(Clone, Copy, Debug)]
struct ListRow {
    rect: egui::Rect,
    kind: ListRowKind,
}

#[derive(Clone, Copy, Debug)]
enum ListRowKind {
    /// An objective, in the folder it shows under (`None`: under none).
    Objective { o: usize, group: Option<usize> },
    /// Folder `f`'s header (`header`), or the "empty" line of an empty
    /// one; `last` is the last objective in it, drawn or folded away.
    Folder { f: usize, last: Option<usize>, header: bool },
}

impl ListRowKind {
    /// The folder the row belongs to.
    fn group(self) -> Option<usize> {
        match self {
            ListRowKind::Objective { group, .. } => group,
            ListRowKind::Folder { f, .. } => Some(f),
        }
    }
}

/// What a drop in the objective list does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListDrop {
    /// Objective `o` moved in front of the objective now at `before` (the
    /// block's length for the end), and into `folder` when it lands among
    /// another folder's objectives.
    Objective { o: usize, before: usize, folder: Option<Option<usize>> },
    /// Folder `f` moved in front of the folder now at `before` in the
    /// scenario's editor folders.
    Folder { f: usize, before: usize },
}

/// How a drop in the objective list shows where it lands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ListMark {
    /// A line between rows.
    Line { y: f32, left: f32, right: f32 },
    /// An outline round the folder it goes into.
    Onto(egui::Rect),
}

/// Where `drag` lands with the pointer at `pointer` over the list's `rows`
/// (`gap` apart), and how that shows; `None` where it would not move.
fn plan_list_drop(rows: &[ListRow], drag: ListDrag, pointer: egui::Pos2, gap: f32) -> Option<(ListDrop, ListMark)> {
    let row = *rows.iter().find(|row| row.rect.expand2(egui::vec2(0.0, gap / 2.0)).contains(pointer))?;
    let above = |rect: egui::Rect| ListMark::Line { y: rect.top() - gap / 2.0, left: rect.left(), right: rect.right() };
    let below = |rect: egui::Rect| ListMark::Line { y: rect.bottom() + gap / 2.0, left: rect.left(), right: rect.right() };
    match drag {
        ListDrag::Objective(o) => {
            let from = rows.iter().find_map(|row| match row.kind {
                ListRowKind::Objective { o: shown, group } if shown == o => Some(group),
                _ => None,
            })?;
            match row.kind {
                // Onto a folder: the end of its objectives.
                ListRowKind::Folder { f, last, .. } => {
                    if from == Some(f) {
                        return None;
                    }
                    let before = last.map_or(o, |last| last + 1);
                    Some((ListDrop::Objective { o, before, folder: Some(Some(f)) }, ListMark::Onto(row.rect)))
                }
                ListRowKind::Objective { o: target, group } => {
                    if target == o {
                        return None;
                    }
                    let upper = pointer.y < row.rect.center().y;
                    // Next to itself in its own folder: where it already is.
                    let at = |o: usize| rows.iter().position(|row| matches!(row.kind, ListRowKind::Objective { o: shown, .. } if shown == o));
                    let (dragged, over) = (at(o)?, at(target)?);
                    if group == from && ((upper && over == dragged + 1) || (!upper && over + 1 == dragged)) {
                        return None;
                    }
                    let before = if upper { target } else { target + 1 };
                    let folder = (group != from).then_some(group);
                    let mark = if upper { above(row.rect) } else { below(row.rect) };
                    Some((ListDrop::Objective { o, before, folder }, mark))
                }
            }
        }
        ListDrag::Folder(f) => {
            // Over any row of a folder: in front of it in its top half,
            // after it in its bottom half.
            let g = row.kind.group()?;
            if g == f {
                return None;
            }
            let rect = rows.iter().filter(|row| row.kind.group() == Some(g)).map(|row| row.rect).reduce(|a, b| a.union(b))?;
            let upper = pointer.y < rect.center().y;
            let shown: Vec<usize> = rows
                .iter()
                .filter_map(|row| match row.kind {
                    ListRowKind::Folder { f, header: true, .. } => Some(f),
                    _ => None,
                })
                .collect();
            let (at, from) = (shown.iter().position(|&x| x == g)?, shown.iter().position(|&x| x == f)?);
            if (upper && at == from + 1) || (!upper && at + 1 == from) {
                return None;
            }
            let before = if upper { g } else { g + 1 };
            Some((ListDrop::Folder { f, before }, if upper { above(rect) } else { below(rect) }))
        }
    }
}

/// Where a dragged row would land on the row under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropSpot {
    Before,
    After,
    Onto,
}

/// The tasks a drag of `dragged` moves: every selected task when it is one
/// of several selected, else it alone. Only the tops (a task under another
/// one moving goes with it), in the order the table shows them.
fn moving_tasks(tree: &TaskTree, picked: &[usize], dragged: usize) -> Vec<usize> {
    if picked.len() < 2 || !picked.contains(&dragged) {
        return vec![dragged];
    }
    let tops = |t: &usize| !picked.iter().any(|&other| other != *t && tree.is_within(*t, other));
    visible_rows(tree, &HashSet::new()).rows.into_iter().map(|(t, _)| t).filter(|t| picked.contains(t) && tops(t)).collect()
}

/// The moves that drop `tasks` (in order) at `spot` on `target`'s row: the
/// edits to queue, worked out on a copy of the tree so each one's place
/// counts the moves before it, as they will be made. Before a row, they
/// land above it; after it, below it (above its first child while its
/// children show); onto it, as its last children. `None` when the target is
/// one of them, or under one.
fn plan_drop(tree: &TaskTree, tasks: &[usize], target: usize, spot: DropSpot, open_children: bool) -> Option<Vec<ObjectiveEdit>> {
    if tasks.iter().any(|&t| tree.is_within(target, t)) {
        return None;
    }
    let mut sim = tree.clone();
    let place = |sim: &TaskTree, parent: Option<usize>, task: usize| sim.children(parent).iter().position(|&t| t == task).unwrap_or(0);
    let mut edits = Vec::with_capacity(tasks.len());
    let mut previous = None;
    for &task in tasks {
        let edit = match spot {
            DropSpot::Onto => {
                sim.move_into(task, target).ok()?;
                ObjectiveEdit::DropInto { task, parent: target }
            }
            _ => {
                let (parent, at) = match (spot, previous) {
                    (DropSpot::Before, _) => {
                        let parent = sim.node(target).and_then(|n| n.parent);
                        (parent, place(&sim, parent, target))
                    }
                    (_, Some(prev)) => {
                        let parent = sim.node(prev).and_then(|n| n.parent);
                        (parent, place(&sim, parent, prev) + 1)
                    }
                    (_, None) if open_children => (Some(target), 0),
                    (_, None) => {
                        let parent = sim.node(target).and_then(|n| n.parent);
                        (parent, place(&sim, parent, target) + 1)
                    }
                };
                sim.move_between(task, parent, at).ok()?;
                ObjectiveEdit::DropBetween { task, parent, at }
            }
        };
        previous = Some(task);
        edits.push(edit);
    }
    Some(edits)
}

/// How far left of a row's name, per level, the pointer goes to drop or
/// insert one level further out where groups end.
const LEVEL_PICK: f32 = 24.0;

/// The tasks a gap below `task` (whose children don't show) ends, innermost
/// first: `task` itself, then each parent `task`'s run of last children
/// ends. A drop or insert there can land after any of them, on its level.
fn group_ends(tree: &TaskTree, task: usize) -> Vec<usize> {
    let mut ends = vec![task];
    let mut current = task;
    while let Some(parent) = tree.node(current).and_then(|node| node.parent) {
        if tree.children(Some(parent)).last() != Some(&current) {
            break;
        }
        ends.push(parent);
        current = parent;
    }
    ends
}

/// Which of `levels` (innermost first) the pointer at `x` picks below a row
/// whose name starts at `name_left`: the innermost while it is over the
/// name or right of it, then one level out for each `LEVEL_PICK` further
/// left.
fn picked_level(levels: usize, x: f32, name_left: f32) -> usize {
    if levels <= 1 || x >= name_left {
        return 0;
    }
    (((name_left - x) / LEVEL_PICK).floor() as usize + 1).min(levels - 1)
}

/// Where a row at `depth` in `rect` starts its name, for [`picked_level`].
fn name_left(rect: egui::Rect, depth: usize) -> f32 {
    rect.left() + (depth + 1) as f32 * BAR_STEP + DISCLOSURE_WIDTH
}

/// The Tag Fields | Objectives tabs over a scenario.
pub(in crate::app) fn draw_objectives_tabs(ui: &mut Ui, state: &mut ObjectivesViewState) {
    draw_preview_panel_toggle(ui, &mut state.active, false, true, "AI Objectives", ButtonIcon::Objectives);
}

fn string_id(holder: &blam_tags::TagStruct<'_>, field: &str) -> String {
    match holder.field(field).and_then(|f| f.value()) {
        Some(TagFieldData::StringId(s) | TagFieldData::OldStringId(s)) => s.string,
        // Reach and later keep `script source` as a long string.
        Some(TagFieldData::String(s) | TagFieldData::LongString(s)) => s,
        _ => String::new(),
    }
}

fn int(holder: &blam_tags::TagStruct<'_>, field: &str) -> Option<i64> {
    holder.read_int_any(field).map(|v| v as i64)
}

/// The path of `holder`'s field `name` under `prefix`, as the field rows
/// write it.
fn child_path(holder: &blam_tags::TagStruct<'_>, prefix: &str, name: &str) -> Option<String> {
    holder.field(name).map(|field| append_field_path_for(prefix, &field))
}

/// A field's enum options, as shown.
fn enum_options(holder: &blam_tags::TagStruct<'_>, field: &str) -> Vec<String> {
    match holder.field(field).and_then(|f| f.options()) {
        Some(blam_tags::TagOptions::Enum { names, .. }) => {
            names.iter().map(|name| blam_tags::option_display_name(name).into_owned()).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether flag `name` of `holder`'s flags field `field` is set.
fn flag(holder: &blam_tags::TagStruct<'_>, field: &str, name: &str) -> bool {
    holder
        .field(field)
        .and_then(|f| f.flag(name))
        .is_some_and(|flag| flag.is_set())
}

/// How many firing positions each area of each zone has: one walk over the
/// scenario's zones, kept until the scenario is edited or loaded anew. A zone
/// can hold hundreds of positions and every task row shows a count, so the
/// rows look their areas up here.
#[derive(Default)]
struct FiringPoints {
    /// The document id and edit revision the counts were taken at (see
    /// [`FieldEditContext::document_revision`]).
    counted_at: Option<(u64, u64)>,
    /// By zone, then by what the position's `area` field holds.
    by_area: HashMap<(usize, i16), usize>,
}

impl FiringPoints {
    /// Count again unless the counts are `document_revision`'s. A context
    /// without a revision (all zeros) counts each time.
    fn update(&mut self, root: &blam_tags::TagStruct<'_>, document_revision: (u64, u64)) {
        if document_revision != (0, 0) && self.counted_at == Some(document_revision) {
            return;
        }
        self.counted_at = Some(document_revision);
        self.by_area.clear();
        let Some(zones) = root.field("zones").and_then(|f| f.as_block()) else { return };
        for (zone, element) in zones.iter().enumerate() {
            let Some(points) = element.field("firing positions").and_then(|f| f.as_block()) else { continue };
            for point in points.iter() {
                *self.by_area.entry((zone, point.read_block_index("area"))).or_default() += 1;
            }
        }
    }

    /// A task's firing points: those in its areas' zones that sit in its
    /// areas.
    fn of_task(&self, task: &blam_tags::TagStruct<'_>) -> usize {
        let Some(areas) = task.field("areas").and_then(|f| f.as_block()) else { return 0 };
        areas
            .iter()
            .filter_map(|area| {
                let zone = usize::try_from(area.read_block_index("zone")).ok()?;
                self.by_area.get(&(zone, area.read_block_index("area"))).copied()
            })
            .sum()
    }
}

/// The activation script's state as Sapien colours it: compiled, edited (not
/// compiled yet) or failed. `None` when the task has no script.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptState {
    Compiled,
    Edited,
    Error,
}

fn script_state(task: &blam_tags::TagStruct<'_>) -> Option<(String, ScriptState)> {
    let fragment = task.field("activation script")?.as_block()?.element(0)?;
    let source = string_id(&fragment, "script source");
    let state = match fragment.read_int_any("compile state") {
        Some(1) => ScriptState::Compiled,
        Some(2) => ScriptState::Error,
        _ => ScriptState::Edited,
    };
    Some((source, state))
}

/// The flags the task table shows as badges: each one's flag, its badge's
/// label and what its tooltip says.
const FLAG_BADGES: [(&str, &str, &str); 5] = [
    ("latch ON", "L+", "Latch on: once active, stays active"),
    ("latch OFF", "L-", "Latch off: once inactive, stays inactive"),
    ("gate", "G", "Gate: holds no actors itself; its children do"),
    ("single use", "1", "Single use"),
    ("DISABLE", "X", "Disabled"),
];

/// A flag badge's colours: its fill, edge and label.
fn flag_badge_colors(flag: &str) -> (egui::Color32, egui::Color32, egui::Color32) {
    use crate::app::ui_kit as kit;
    let tinted = |color: egui::Color32| (color.gamma_multiply(FLAG_BADGE_WASH), color, color);
    match flag {
        "latch ON" => tinted(kit::objective_flag_latch_on()),
        "latch OFF" => tinted(kit::objective_flag_latch_off()),
        "single use" => tinted(kit::objective_flag_single_use()),
        "DISABLE" => tinted(kit::objective_flag_disabled()),
        // A gate's is neutral, as a tag's group badge is: its darker row
        // already marks it.
        _ => (kit::group_badge_fill(), kit::group_badge_edge(), kit::group_badge_text()),
    }
}

/// The flags of `task` the table shows as badges, in their usual order.
fn flag_badges<'a>(task: &'a blam_tags::TagStruct<'_>) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> + 'a {
    FLAG_BADGES.into_iter().filter(move |(name, ..)| flag(task, "flags", name))
}

/// How strongly a flag badge's colour fills it.
const FLAG_BADGE_WASH: f32 = 0.22;
/// A flag badge's height, and its least width.
const FLAG_BADGE_SIZE: f32 = 18.0;

/// The space between two flag badges.
const FLAG_BADGE_GAP: f32 = 3.0;

/// A task's flags as small badges side by side in the middle of `rect`
/// (its Flags cell), each with its tooltip; several flags show together.
fn draw_flag_badges(ui: &mut Ui, rect: egui::Rect, task: &blam_tags::TagStruct<'_>, id: egui::Id) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let gap = FLAG_BADGE_GAP;
    let badges: Vec<_> = flag_badges(task)
        .map(|(name, label, tip)| {
            let (fill, edge, text) = flag_badge_colors(name);
            let galley = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), text);
            let width = (galley.size().x + 8.0).max(FLAG_BADGE_SIZE);
            (width, galley, fill, edge, tip)
        })
        .collect();
    let total: f32 = badges.iter().map(|b| b.0).sum::<f32>() + gap * badges.len().saturating_sub(1) as f32;
    let mut x = rect.center().x - total / 2.0;
    let corner = ui.visuals().widgets.inactive.corner_radius;
    for (index, (width, galley, fill, edge, tip)) in badges.into_iter().enumerate() {
        let badge = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - FLAG_BADGE_SIZE / 2.0), egui::vec2(width, FLAG_BADGE_SIZE));
        let badge = egui::emath::GuiRounding::round_to_pixels(badge, ui.pixels_per_point());
        let painter = ui.painter_at(rect);
        painter.rect(badge, corner, fill, egui::Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        painter.galley(badge.center() - galley.size() / 2.0, galley, egui::Color32::PLACEHOLDER);
        ui.interact(badge, id.with(index), Sense::hover()).on_hover_text(tip);
        x += width + gap;
    }
}

/// Draw the Objectives page for `tag`.
pub(in crate::app) fn draw_objectives_page(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    state.document = edit.document_revision.0;
    let root = tag.root();
    let Some(objectives_field) = root.field(obj::OBJECTIVES_BLOCK) else {
        ui.label(RichText::new("This scenario has no AI objectives block.").color(subtle_dark()));
        return;
    };
    let objectives_path = append_field_path_for("", &objectives_field);
    let count = obj::objective_count(tag);
    // Open, for a move or delete to renumber what they name.
    if edit.editable && !edit.structure_locked {
        edit.out.hold_documents.extend(objective_user_tags(tag, edit));
    }
    if let Some((o, name)) = state.follow.take()
        && o != state.objective
        && obj::objective(tag, o).is_some_and(|objective| string_id(&objective, "name") == name)
    {
        // Its tasks, their folds and the selection are the same ones.
        if state.collapsed_for.0 == state.objective {
            state.collapsed_for.0 = o;
        }
        state.objective = o;
    }
    state.objective = state.objective.min(count.saturating_sub(1));

    state.compact = false;
    // Bordered panes side by side, as the previews' are: the objective
    // list, then the objective's tasks, then the selected task's fields.
    let area = ui.available_rect_before_wrap();
    let page = ui.allocate_rect(area, Sense::hover());
    let list_width = if state.list_folded { FOLDED_LIST_WIDTH } else { OBJECTIVE_LIST_WIDTH };
    let list = egui::Rect::from_min_size(area.min, egui::vec2(list_width, area.height()));
    // A card alone needs no pane's border round it.
    draw_unframed_pane(ui, list, "objective_list_pane", |ui| {
        if state.list_folded {
            if icon_button(ui, ButtonIcon::Right, "Show the objectives", true, text_dark()).clicked() {
                state.list_folded = false;
            }
        } else {
            draw_objective_list(ui, tag, state, edit);
        }
    });
    let rest = area.with_min_x(list.right() + PANE_GAP);
    if count == 0 {
        draw_unframed_pane(ui, rest, "objective_pane", |ui| {
            ui.label(RichText::new("The scenario has no AI objectives. Make one with New objective.").color(subtle_dark()));
        });
    } else {
        let mut rest_ui = ui.new_child(
            egui::UiBuilder::new().id_salt("objective_panes").max_rect(rest).layout(egui::Layout::top_down(egui::Align::Min)),
        );
        draw_objective(&mut rest_ui, tag, &objectives_path, state, edit);
    }
    draw_list_dialog(ui, tag, state, edit);
    state.typing = ui.ctx().egui_wants_keyboard_input();
    // A click anywhere else hands the arrow keys back.
    if ui.input(|i| i.pointer.any_pressed()) && !page.contains_pointer() {
        state.keyboard = false;
    }
}

/// The objective `state` shows, edited in the 3D view's floating AI
/// Objectives window: the page without its objective list (the 3D view's
/// Hierarchy picks the objective), its table narrower, and the task fields
/// beside the table or, when the window is narrow, below it. It shares
/// `state` with the page's tab.
pub(in crate::app) fn draw_objectives_window(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    state.document = edit.document_revision.0;
    let root = tag.root();
    let Some(objectives_field) = root.field(obj::OBJECTIVES_BLOCK) else {
        ui.label(RichText::new("This scenario has no AI objectives block.").color(subtle_dark()));
        return;
    };
    let objectives_path = append_field_path_for("", &objectives_field);
    let count = obj::objective_count(tag);
    // Open, for a move or delete to renumber what they name.
    if edit.editable && !edit.structure_locked {
        edit.out.hold_documents.extend(objective_user_tags(tag, edit));
    }
    state.objective = state.objective.min(count.saturating_sub(1));
    state.compact = true;
    let page = ui
        .vertical(|ui| {
            if count == 0 {
                ui.label(
                    RichText::new("The scenario has no AI objectives. Make one on its AI Objectives tab.").color(subtle_dark()),
                );
            } else {
                draw_objective(ui, tag, &objectives_path, state, edit);
            }
        })
        .response;
    draw_list_dialog(ui, tag, state, edit);
    state.typing = ui.ctx().egui_wants_keyboard_input();
    if ui.input(|i| i.pointer.any_pressed()) && !page.contains_pointer() {
        state.keyboard = false;
    }
}

/// The objectives tree, as Sapien's scenario window shows it: folders
/// (one level, never inside one another), each with its objectives, then the
/// objectives in no folder. Halo 3's objectives have no folders: a flat list.
fn draw_objective_list(ui: &mut Ui, tag: &TagFile, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let count = obj::objective_count(tag);
    let has_folders = obj::objectives_have_folders(tag);
    let structural = edit.editable && !edit.structure_locked;
    let mut action: Option<(usize, ObjectiveAction)> = None;
    let mut dropped = None;
    draw_foundation_card(ui, "Objectives", "objective_list_card", |ui, part| match part {
        BoxPart::Trailing => {
            if icon_button(ui, ButtonIcon::Left, "Fold the objectives away, giving the task fields their room", true, foundation_block_text())
                .clicked()
            {
                state.list_folded = true;
            }
        }
        BoxPart::Controls => {
            if !structural {
                return;
            }
            let max = obj::max_objectives(tag);
            if icon_text_button(ui, ButtonIcon::Add, "New Objective", count < max)
                .on_hover_text("Make an objective: you pick its name, zone and folder.")
                .on_disabled_hover_text(format!("The scenario has the most objectives it can have ({max})."))
                .clicked()
            {
                state.dialog = Some(new_objective_dialog(tag, state, has_folders));
            }
            if has_folders
                && icon_text_button(ui, ButtonIcon::NewFolder, "New Folder", true)
                    .on_hover_text("Make a folder to sort objectives into.")
                    .clicked()
            {
                state.dialog = Some(ListDialog::NewFolder { name: String::new(), focused: false });
            }
        }
        BoxPart::Body => {
            // The rows 8 from the card's sides, as from its top, past the
            // card's usual 16.
            let inset = foundation_body_margin_x() - LIST_INSET;
            let room = ui.available_rect_before_wrap().expand2(egui::vec2(inset, 0.0));
            let mut list = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(*ui.layout()));
            dropped = draw_objective_entries(&mut list, tag, state, count, has_folders, structural, &mut action);
            let used = list.min_rect().shrink2(egui::vec2(inset, 0.0));
            ui.allocate_rect(used, Sense::hover());
        }
    });
    if let Some((o, action)) = action {
        objective_action(ui.ctx(), tag, state, edit, o, action);
    }
    if let Some(dropped) = dropped {
        apply_list_drop(tag, state, edit, dropped);
    }
}

/// The level's resource tags that number the scenario's objectives without
/// holding a copy of them: Reach's performances resource (its tasks name
/// theirs), held open while the page shows, so a move or delete can
/// renumber them too.
fn objective_user_tags(tag: &TagFile, edit: &FieldEditContext<'_>) -> Vec<TagKey> {
    let Some(kit) = edit.tags else { return Vec::new() };
    objective_user_refs(tag)
        .map(|(group, path)| TagKey { store: kit.store().id(), group, name: blam_tags::TagName::new(&path) })
        .into_iter()
        .collect()
}

/// The keys of the open documents of the level `tag`'s performances
/// resource with unsaved changes: AI Objectives edits renumber it in the
/// same step as the level, so saving or discarding the level should say so.
pub(in crate::app) fn unsaved_objective_users(tag: &TagFile, open: &dyn crate::app::editor::shader::OpenTagLookup, dirty: impl Fn(&str) -> bool) -> Vec<String> {
    objective_user_refs(tag)
        .and_then(|(group, path)| open.open_document(blam_tags::paths::group_tag_to_extension(group)?, &path))
        .map(|document| document.key)
        .filter(|key| dirty(key))
        .into_iter()
        .collect()
}

/// The `(group, path)` of the level's performances resource, which
/// [`objective_user_tags`] holds.
fn objective_user_refs(tag: &TagFile) -> Option<(u32, String)> {
    tag.root()
        .field("scenario resources")?
        .as_block()?
        .element(0)?
        .field("new split resources")?
        .as_block()?
        .element(0)?
        .read_tag_ref_with_group("performance reference resource")
        .filter(|(group, path)| *group != 0 && !path.is_empty())
}

/// The field edits that keep `resource`'s numbers for the scenario's
/// objectives (fields indexing a block of `objectives`' definition that
/// `resource` doesn't hold itself) on the objectives they named, once
/// objective `old` is at `new_index(old)` (`None`: deleted, so none).
fn renumbered_objectives(resource: &TagFile, objectives: &str, new_index: &dyn Fn(usize) -> Option<usize>) -> Vec<PendingFieldEdit> {
    fn walk(
        holder: blam_tags::TagStruct<'_>,
        prefix: &str,
        objectives: &str,
        new_index: &dyn Fn(usize) -> Option<usize>,
        edits: &mut Vec<PendingFieldEdit>,
    ) {
        for field in holder.fields_all() {
            let path = append_field_path_for(prefix, &field);
            if let Some(block) = field.as_block() {
                for (i, element) in block.iter().enumerate() {
                    walk(element, &format!("{path}[{i}]"), objectives, new_index, edits);
                }
            } else if let Some(array) = field.as_array() {
                for (i, element) in array.iter().enumerate() {
                    walk(element, &format!("{path}[{i}]"), objectives, new_index, edits);
                }
            } else if let Some(inner) = field.as_struct() {
                walk(inner, &path, objectives, new_index, edits);
            } else if field.definition().block_index_target().is_some_and(|target| target.name() == objectives)
                && let Some(old) = field.value().and_then(|value| value.int_any()).and_then(|value| usize::try_from(value).ok())
            {
                let new = new_index(old).map_or(-1, |new| new as i64);
                if new != old as i64 {
                    edits.push(PendingFieldEdit { path, input: new.to_string() });
                }
            }
        }
    }
    let mut edits = Vec::new();
    if resource.root().field(obj::OBJECTIVES_BLOCK).is_none() {
        walk(resource.root(), "", objectives, new_index, &mut edits);
    }
    edits
}

/// `own`'s objective and block ops, with the pane's own: a step of the
/// scenario alone.
fn join_pane_ops(edit: &mut FieldEditContext<'_>, own: DeferredOps) {
    edit.ops.objective_ops.extend(own.objective_ops);
    edit.ops.block_ops.extend(own.block_ops);
}

/// Make `own`, the scenario's edit that moves or deletes objectives, with
/// the objectives the level's resource tags name (see [`objective_user_tags`])
/// renumbered as `new_index` says: one `label` step over all of them, which
/// one Undo takes back and which changes all or none. With nothing to
/// renumber, `own` joins the pane's ops. An error, and nothing queued,
/// while one of them isn't open yet.
fn renumber_objective_users(
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
    label: &'static str,
    new_index: &dyn Fn(usize) -> Option<usize>,
    own: DeferredOps,
) -> Result<(), String> {
    renumber_resource_users(tag, edit, label, &|resource, objectives| renumbered_objectives(resource, objectives, new_index), own)
}

/// Make `own`, the scenario's edit, with `renumbered`'s edits to each of the
/// level's resource tags that number its objectives or their tasks (see
/// [`objective_user_tags`]): one `label` step over all of them, which one
/// Undo takes back and which changes all or none. With nothing to
/// renumber, `own` joins the pane's ops. An error, and nothing queued,
/// while one of them isn't open yet.
fn renumber_resource_users(
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
    label: &'static str,
    renumbered: &dyn Fn(&TagFile, &str) -> Vec<PendingFieldEdit>,
    own: DeferredOps,
) -> Result<(), String> {
    let Some(objectives) = tag.root().field(obj::OBJECTIVES_BLOCK).and_then(|field| field.definition().as_block()).map(|block| block.name()) else {
        join_pane_ops(edit, own);
        return Ok(());
    };
    let mut documents = Vec::new();
    for key in objective_user_tags(tag, edit) {
        let path = key.name.as_str();
        let document = blam_tags::paths::group_tag_to_extension(key.group).and_then(|group| edit.open_tags?.open_document(group, path));
        let Some(document) = document else {
            // One the kit doesn't have names nothing to renumber.
            if edit.tags.is_some_and(|kit| !kit.tags().exists(&key)) {
                continue;
            }
            return Err(format!("The level's {path} isn't open yet: it may still be opening, or it couldn't be read. Try again in a moment."));
        };
        let pending = renumbered(document.tag, objectives);
        if !pending.is_empty() {
            documents.push((key, document.layout, crate::core::document::apply::DeferredOps { pending, ..Default::default() }));
        }
    }
    if documents.is_empty() {
        join_pane_ops(edit, own);
    } else {
        edit.out.labelled_steps.push(crate::app::editor::LabelledStep { label, documents, own });
    }
    Ok(())
}

/// The field edits that keep `resource`'s tasks of the scenario's
/// objectives (a struct's index into a block of `objectives`' definition,
/// which `resource` doesn't hold itself, beside a custom index named for a
/// task: Reach's performances) on the tasks they named, once task `t` of
/// objective `o` is task `new_index(o, t).1` of objective `new_index(o, t).0`
/// (`None`: deleted, so none).
fn renumbered_tasks(resource: &TagFile, objectives: &str, new_index: &dyn Fn(usize, usize) -> (usize, Option<usize>)) -> Vec<PendingFieldEdit> {
    use blam_tags::TagFieldType;
    fn walk(holder: blam_tags::TagStruct<'_>, prefix: &str, visit: &mut dyn FnMut(blam_tags::TagStruct<'_>, &str)) {
        visit(holder, prefix);
        for field in holder.fields_all() {
            let path = append_field_path_for(prefix, &field);
            if let Some(block) = field.as_block() {
                for (i, element) in block.iter().enumerate() {
                    walk(element, &format!("{path}[{i}]"), visit);
                }
            } else if let Some(array) = field.as_array() {
                for (i, element) in array.iter().enumerate() {
                    walk(element, &format!("{path}[{i}]"), visit);
                }
            } else if let Some(inner) = field.as_struct() {
                walk(inner, &path, visit);
            }
        }
    }
    let index = |field: &blam_tags::TagField<'_>| field.value().and_then(|value| value.int_any()).and_then(|value| usize::try_from(value).ok());
    let mut edits = Vec::new();
    if resource.root().field(obj::OBJECTIVES_BLOCK).is_some() {
        return edits;
    }
    walk(resource.root(), "", &mut |holder, prefix| {
        let mut objective = holder.fields_all().filter(|field| field.definition().block_index_target().is_some_and(|target| target.name() == objectives));
        let (Some(objective), None) = (objective.next(), objective.next()) else { return };
        let mut task = holder.fields_all().filter(|field| {
            matches!(field.field_type(), TagFieldType::CustomCharBlockIndex | TagFieldType::CustomShortBlockIndex | TagFieldType::CustomLongBlockIndex)
                && field.clean_name().ends_with("task")
        });
        let (Some(task), None) = (task.next(), task.next()) else { return };
        let (Some(o), Some(t)) = (index(&objective), index(&task)) else { return };
        let (new_o, new_t) = new_index(o, t);
        if new_o != o {
            edits.push(PendingFieldEdit { path: append_field_path_for(prefix, &objective), input: new_o.to_string() });
        }
        let new_t = new_t.map_or(-1, |t| t as i64);
        if new_t != t as i64 {
            edits.push(PendingFieldEdit { path: append_field_path_for(prefix, &task), input: new_t.to_string() });
        }
    });
    edits
}

/// Say `why` an objective edit was refused on the status line.
fn refuse_objective_edit(edit: &mut FieldEditContext<'_>, why: String) {
    if let Some(status) = edit.status.as_deref_mut() {
        *status = crate::app::status::Status::error(why);
    }
}

/// Queue the edits `dropped` makes: the objectives or editor folders block
/// reordered (every index into it following) and, for an objective landing
/// among another folder's, its folder set. The page follows the objective
/// it shows.
fn apply_list_drop(tag: &TagFile, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>, dropped: ListDrop) {
    let block_len = |path: &str| tag.root().field(path).and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let (path, order) = match dropped {
        ListDrop::Objective { o, before, .. } => {
            (obj::OBJECTIVES_BLOCK, super::block_table_window::block_table_move_order(block_len(obj::OBJECTIVES_BLOCK), o, before))
        }
        ListDrop::Folder { f, before } => {
            (obj::EDITOR_FOLDERS_BLOCK, super::block_table_window::block_table_move_order(block_len(obj::EDITOR_FOLDERS_BLOCK), f, before))
        }
    };
    let moved = |old: usize| order.iter().position(|&x| x == old).unwrap_or(old);
    let reordered = !order.iter().enumerate().all(|(i, &x)| i == x);
    if let ListDrop::Objective { o, folder, .. } = dropped {
        // Folders: each resource tag numbers its own copy of them. The
        // objectives a resource tag numbers follow here first, or nothing
        // moves.
        let mut own = DeferredOps::default();
        if let Some(folder) = folder {
            own.objective_ops.push(ObjectiveOp { objective: o, edit: ObjectiveEdit::SetFolder { folder } });
        }
        if reordered {
            own.block_ops.push(BlockOp { path: path.to_owned(), kind: BlockEdit::Reorder { order: order.clone() } });
            if let Err(why) = renumber_objective_users(tag, edit, "Move Objective", &|old| Some(moved(old)), own) {
                refuse_objective_edit(edit, why);
                return;
            }
        } else {
            join_pane_ops(edit, own);
        }
    }
    if !reordered {
        return;
    }
    match dropped {
        ListDrop::Objective { .. } => {
            // Followed once the move lands (next frame); this frame still
            // draws the old order.
            if moved(state.objective) != state.objective {
                state.follow = obj::objective(tag, state.objective).map(|objective| (moved(state.objective), string_id(&objective, "name")));
            }
            state.renaming = None;
            state.renaming_objective = None;
            state.script_popout = None;
        }
        ListDrop::Folder { .. } => {
            for folder in &mut state.new_folders {
                *folder = moved(*folder);
            }
            edit.ops.block_ops.push(BlockOp { path: path.to_owned(), kind: BlockEdit::Reorder { order } });
        }
    }
}

/// The objective list's rows: folders first, then objectives in none.
fn draw_objective_entries(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    count: usize,
    has_folders: bool,
    structural: bool,
    action: &mut Option<(usize, ObjectiveAction)>,
) -> Option<ListDrop> {
    ScrollArea::vertical()
        .id_salt("objective_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut rows = Vec::new();
            let entry = (structural, &mut rows);
            if has_folders {
                draw_folders(ui, tag, state, count, entry, action);
            } else {
                let (structural, rows) = entry;
                for o in 0..count {
                    objective_entry(ui, tag, state, (o, None), (structural, rows), action);
                }
            }
            let dropped = list_drag(ui, &rows, state.document);
            list_background(ui, tag, structural, action);
            dropped
        })
        .inner
}

/// The folders with their objectives, then the objectives in none.
fn draw_folders(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    count: usize,
    (structural, rows): (bool, &mut Vec<ListRow>),
    action: &mut Option<(usize, ObjectiveAction)>,
) {
    let folders = tree_folders(tag, state);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for &f in &folders {
        let name = obj::editor_folder_name(tag, f).unwrap_or_default();
        let nth = seen.entry(name.clone()).or_default();
        let key = (name.clone(), *nth);
        *nth += 1;
        let members: Vec<usize> = (0..count).filter(|&o| obj::objective_folder(tag, o) == Some(f)).collect();
        let name = if name.is_empty() { format!("folder {f}") } else { name };
        let last = members.last().copied();
        folder_entry(ui, (state.document, f, last), (&name, &key), (structural, rows), |ui, rows| {
            for &o in &members {
                objective_entry(ui, tag, state, (o, Some(f)), (structural, rows), action);
            }
            if members.is_empty() {
                let empty = ui
                    .label(RichText::new("empty").color(subtle_dark()))
                    .on_hover_text("Drag an objective here, or pick this folder in the folder box above its tasks.");
                rows.push(ListRow { rect: empty.rect.with_min_x(ui.max_rect().left()).with_max_x(ui.max_rect().right()), kind: ListRowKind::Folder { f, last: None, header: false } });
            }
        });
    }
    // Objectives in no folder (or in one this list doesn't show) sit
    // under Objectives itself, after the folders.
    for o in (0..count).filter(|&o| obj::objective_folder(tag, o).is_none_or(|f| !folders.contains(&f))) {
        objective_entry(ui, tag, state, (o, None), (structural, rows), action);
    }
}

/// An objective or folder of `document` dragged over the list's `rows`:
/// mark where it would land and, once it is let go, say so.
fn list_drag(ui: &Ui, rows: &[ListRow], document: u64) -> Option<ListDrop> {
    let dragged = egui::DragAndDrop::payload::<ListDragged>(ui.ctx())?;
    let ListDragged(from, drag) = *dragged;
    if from != document {
        return None;
    }
    // Rows scrolled out of view are under the card's header and edges.
    let pointer = ui.ctx().pointer_interact_pos().filter(|&pointer| ui.clip_rect().contains(pointer))?;
    let (dropped, mark) = plan_list_drop(rows, drag, pointer, ui.spacing().item_spacing.y)?;
    let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
    match mark {
        ListMark::Line { y, left, right } => {
            ui.painter().circle_filled(egui::pos2(left + 3.5, y), 3.5, stroke.color);
            ui.painter().hline(left + 3.5..=right, y, stroke);
        }
        ListMark::Onto(rect) => {
            ui.painter().rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
    }
    if !ui.input(|i| i.pointer.any_released()) {
        return None;
    }
    egui::DragAndDrop::take_payload::<ListDragged>(ui.ctx())?;
    Some(dropped)
}

/// A folder in the objective list: a row as wide as the list with the left
/// pane's small chevron and the folder's name, which shows or hides the
/// objectives in it, drawn indented below.
fn folder_entry(
    ui: &mut Ui,
    (document, f, last): (u64, usize, Option<usize>),
    (name, key): (&str, &(String, usize)),
    (structural, rows): (bool, &mut Vec<ListRow>),
    contents: impl FnOnce(&mut Ui, &mut Vec<ListRow>),
) {
    // Open or shut by name (and which of that name it is), so a folder
    // keeps it when folders move.
    let id = ui.make_persistent_id(("objective_folder", key));
    let mut folder = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let sense = if structural { Sense::click_and_drag() } else { Sense::click() };
    let (rect, row) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y), sense);
    rows.push(ListRow { rect, kind: ListRowKind::Folder { f, last, header: true } });
    if row.clicked() {
        folder.toggle(ui);
    }
    if structural {
        row.dnd_set_drag_payload(ListDragged(document, ListDrag::Folder(f)));
        if row.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
    let pad = ui.spacing().button_padding.x;
    let chevron = rect.left_center() + egui::vec2(pad + 4.0, 0.0);
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&row, false);
        if row.hovered() {
            ui.painter().rect(rect, visuals.corner_radius, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
        }
        crate::app::ui_kit::button_icons::paint_disclosure_chevron(ui, chevron, folder.openness(ui.ctx()));
        ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).text(
            chevron + egui::vec2(4.0 + pad, 0.0),
            egui::Align2::LEFT_CENTER,
            name,
            egui::TextStyle::Body.resolve(ui.style()),
            visuals.text_color(),
        );
    }
    // egui's own guide sits half an indent left of the body, not under this
    // row's chevron: draw it under the chevron instead, as the left pane does.
    let draw_guide = ui.visuals().indent_has_left_vline;
    ui.visuals_mut().indent_has_left_vline = false;
    let body = folder.show_body_indented(&row, ui, |ui| contents(ui, rows));
    ui.visuals_mut().indent_has_left_vline = draw_guide;
    if draw_guide && let Some(body) = body {
        use egui::emath::GuiRounding as _;
        let ppp = ui.painter().pixels_per_point();
        let top = egui::pos2(chevron.x, body.response.rect.top()).round_to_pixel_center(ppp);
        let bottom = body.response.rect.bottom() - 2.0;
        ui.painter().vline(top.x, top.y..=bottom, ui.visuals().widgets.noninteractive.bg_stroke);
    }
}

/// The empty space below the objective list: right-click it to paste an
/// objective or make a new one.
fn list_background(ui: &mut Ui, tag: &TagFile, structural: bool, action: &mut Option<(usize, ObjectiveAction)>) {
    let size = egui::vec2(ui.available_width(), ui.available_height().max(ROW_HEIGHT));
    let (_, response) = ui.allocate_exact_size(size, Sense::click());
    response.context_menu(|ui| objective_menu(ui, tag, None, structural, action));
}

/// The objective list's right-click menu: for objective `o`, or, with none,
/// for the list itself (paste, new objective, new folder).
fn objective_menu(
    ui: &mut Ui,
    tag: &TagFile,
    o: Option<usize>,
    structural: bool,
    action: &mut Option<(usize, ObjectiveAction)>,
) {
    let full = obj::objective_count(tag) >= obj::max_objectives(tag);
    let held = objective_clipboard(ui.ctx());
    let paste_label = match &held {
        Some(held) => format!("Paste {}…", held.copy.0.name),
        None => "Paste…".to_owned(),
    };
    let mut item = |ui: &mut Ui, enabled: bool, icon: ButtonIcon, text: &str, what: ObjectiveAction| {
        // As the task menu's rows, so the menu is as wide as its longest.
        if icon_text_button(ui, icon, text, enabled).clicked() {
            *action = Some((o.unwrap_or(usize::MAX), what));
            ui.close();
        }
    };
    match o {
        Some(_) => {
            item(ui, structural && !full, ButtonIcon::Duplicate, "Duplicate", ObjectiveAction::Duplicate);
            item(ui, true, ButtonIcon::Copy, "Copy", ObjectiveAction::Copy);
            item(ui, structural && held.is_some() && !full, ButtonIcon::Paste, &paste_label, ObjectiveAction::Paste);
            ui.separator();
            item(ui, structural, ButtonIcon::Garbage, "Delete…", ObjectiveAction::Delete);
        }
        None => {
            item(ui, structural && held.is_some() && !full, ButtonIcon::Paste, &paste_label, ObjectiveAction::Paste);
            ui.separator();
            item(ui, structural && !full, ButtonIcon::Add, "New Objective…", ObjectiveAction::NewObjective);
            if obj::objectives_have_folders(tag) {
                item(ui, structural, ButtonIcon::NewFolder, "New Folder…", ObjectiveAction::NewFolder);
            }
        }
    }
}

/// Do `action` to objective `o`, or open the dialog it needs.
fn objective_action(
    ctx: &egui::Context,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
    o: usize,
    action: ObjectiveAction,
) {
    match action {
        ObjectiveAction::Duplicate => {
            queue(edit, o, ObjectiveEdit::DuplicateObjective);
            state.objective = obj::objective_count(tag);
            state.clear_selection();
        }
        ObjectiveAction::Copy => {
            let keep = ctx.data(|data| data.get_temp::<obj::ObjectivePaste>(copy_keep_id())).unwrap_or_default();
            state.dialog = Some(ListDialog::CopyObjective { objective: o, keep });
        }
        ObjectiveAction::Paste => {
            let Some(held) = objective_clipboard(ctx) else { return };
            let zones = obj::zone_names(tag).len();
            let folder = if obj::objectives_have_folders(tag) {
                (o < obj::objective_count(tag)).then(|| obj::objective_folder(tag, o)).flatten()
            } else {
                None
            };
            state.dialog = Some(ListDialog::PasteObjective {
                name: obj::free_objective_name(tag, &held.copy.0.name),
                zone: (zones > 0).then_some(0),
                folder,
                focused: false,
            });
        }
        ObjectiveAction::Delete => state.dialog = Some(ListDialog::DeleteObjective { objective: o }),
        ObjectiveAction::NewObjective => {
            state.dialog = Some(new_objective_dialog(tag, state, obj::objectives_have_folders(tag)));
        }
        ObjectiveAction::NewFolder => state.dialog = Some(ListDialog::NewFolder { name: String::new(), focused: false }),
    }
}

/// Copy objective `o` to the app's objective clipboard, to paste keeping
/// what `keep` says, and remember `keep` for the next copy.
fn copy_objective(ctx: &egui::Context, tag: &TagFile, edit: &mut FieldEditContext<'_>, o: usize, keep: obj::ObjectivePaste) {
    ctx.data_mut(|data| data.insert_temp(copy_keep_id(), keep));
    match obj::copy_objective(tag, o) {
        Ok(copy) => {
            let held = ObjectiveClipboard {
                copy: CopiedObjective(std::sync::Arc::new(copy)),
                keep,
                game: edit.game,
                from: edit.tag_key.rsplit(['/', '\\']).next().unwrap_or(edit.tag_key).to_owned(),
            };
            let said = match edit.game {
                Some(game) => format!("Copied {}: paste it here or into another {} scenario.", held.copy.0.name, game.display_name()),
                None => format!("Copied {}.", held.copy.0.name),
            };
            ctx.data_mut(|data| data.insert_temp(objective_clipboard_id(), held));
            if let Some(status) = edit.status.as_deref_mut() {
                *status = crate::app::status::Status::info(said);
            }
        }
        Err(error) => {
            if let Some(status) = edit.status.as_deref_mut() {
                *status = crate::app::status::Status::error(format!("Could not copy the objective: {error}"));
            }
        }
    }
}

/// The folders of the objectives tree: the ones objectives are in, and any
/// made here this session that are still empty, in block order.
fn tree_folders(tag: &TagFile, state: &ObjectivesViewState) -> Vec<usize> {
    let folder_count = tag.root().field(obj::EDITOR_FOLDERS_BLOCK).and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let mut folders = obj::objective_folders(tag);
    folders.extend(state.new_folders.iter().copied().filter(|&f| f < folder_count));
    folders.sort_unstable();
    folders.dedup();
    folders
}

/// One objective in the list: its name and task count. Right-click it to
/// duplicate, copy or delete it, or paste a copied one.
fn objective_entry(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    (o, group): (usize, Option<usize>),
    (structural, rows): (bool, &mut Vec<ListRow>),
    action: &mut Option<(usize, ObjectiveAction)>,
) {
    let Some(objective) = obj::objective(tag, o) else { return };
    let tasks = objective.field("tasks").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let name = string_id(&objective, "name");
    let name = if name.is_empty() { format!("objective {o}") } else { name };
    // As wide as the list, its name at the left and its task count in a
    // column at the right, muted.
    let selected = state.objective == o;
    let sense = if structural { Sense::click_and_drag() } else { Sense::click() };
    let (rect, entry) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.spacing().interact_size.y), sense);
    rows.push(ListRow { rect, kind: ListRowKind::Objective { o, group } });
    if structural {
        entry.dnd_set_drag_payload(ListDragged(state.document, ListDrag::Objective(o)));
        if entry.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&entry, false);
        // Picked as the left navigation pane picks a row: half the
        // selection colour, its full-strength border, and the name in the
        // strongest text, so it stands out in either theme.
        if selected {
            let selection = ui.visuals().selection;
            ui.painter().rect(rect, visuals.corner_radius, selection.bg_fill.gamma_multiply(0.5), selection.stroke, egui::StrokeKind::Inside);
        } else if entry.hovered() {
            ui.painter().rect(rect, visuals.corner_radius, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
        }
        let name_color = if selected { ui.visuals().strong_text_color() } else { visuals.text_color() };
        let pad = ui.spacing().button_padding.x;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let count = ui.painter().text(
            rect.right_center() - egui::vec2(pad, 0.0),
            egui::Align2::RIGHT_CENTER,
            tasks.to_string(),
            font.clone(),
            subtle_dark(),
        );
        // The name stops short of the count.
        let room = rect.with_max_x(count.left() - pad);
        ui.painter().with_clip_rect(room.intersect(ui.clip_rect())).text(
            rect.left_center() + egui::vec2(pad, 0.0),
            egui::Align2::LEFT_CENTER,
            name,
            font,
            name_color,
        );
    }
    if entry.clicked() && state.objective != o {
        state.objective = o;
        state.clear_selection();
    }
    entry.context_menu(|ui| objective_menu(ui, tag, Some(o), structural, action));
}

/// The objective's name in the header: click it to rename it in place.
/// Enter or clicking away keeps a valid name; Escape, or a name that can't
/// be used, keeps the old one.
fn objective_name(
    ui: &mut Ui,
    tag: &TagFile,
    o: usize,
    name: &str,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    if state.renaming_objective.as_ref().is_some_and(|(ro, ..)| *ro != o) {
        state.renaming_objective = None;
    }
    // One box, the same id whether typing in it or not, so a click in it
    // keeps the focus as it starts the rename.
    let id = ui.make_persistent_id(("objective_name", o));
    let Some((_, text, focused)) = state.renaming_objective.as_mut() else {
        if !edit.editable || edit.structure_locked {
            ui.label(RichText::new(name).strong());
            return;
        }
        let mut shown = name.to_owned();
        let response = ui.add(crate::app::ui_kit::singleline_text_edit(&mut shown).id(id).desired_width(NAME_FIELD_WIDTH).min_size(egui::vec2(0.0, CONTROL_HEIGHT)).vertical_align(egui::Align::Center));
        if response.has_focus() {
            state.renaming_objective = Some((o, name.to_owned(), true));
        }
        return;
    };
    let response = ui.add(crate::app::ui_kit::singleline_text_edit(text).id(id).desired_width(NAME_FIELD_WIDTH).min_size(egui::vec2(0.0, CONTROL_HEIGHT)).vertical_align(egui::Align::Center));
    if !*focused {
        response.request_focus();
        *focused = true;
    }
    let problem = obj::objective_name_problem(tag, text, Some(o));
    if let Some(problem) = &problem
        && text.trim() != name
    {
        ui.label(RichText::new(problem).color(error_text()));
    }
    if response.lost_focus() {
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let new_name = text.trim().to_owned();
        if !cancelled && problem.is_none() && new_name != name {
            queue(edit, o, ObjectiveEdit::Rename { name: new_name });
        }
        state.renaming_objective = None;
    }
}

/// The New objective dialog, filled in as Sapien would: `ai_objectives_<n>`,
/// and the zone and folder of the objective showing.
fn new_objective_dialog(tag: &TagFile, state: &ObjectivesViewState, has_folders: bool) -> ListDialog {
    let showing = (state.objective < obj::objective_count(tag)).then_some(state.objective);
    let zones = obj::zone_names(tag).len();
    let zone = showing
        .and_then(|o| obj::objective(tag, o))
        .and_then(|o| usize::try_from(o.read_block_index("zone index")).ok())
        .filter(|&z| z < zones)
        .or((zones > 0).then_some(0));
    let folder = if has_folders { showing.and_then(|o| obj::objective_folder(tag, o)) } else { None };
    ListDialog::NewObjective { name: obj::default_objective_name(tag), zone, folder, focused: false }
}

/// The open New objective or New folder dialog. Create queues the edit;
/// Cancel, Escape or a click outside closes it.
fn draw_list_dialog(ui: &Ui, tag: &TagFile, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let Some(mut dialog) = state.dialog.take() else { return };
    let folders = tree_folders(tag, state);
    let mut create = false;
    let mut cancel = false;
    // The title, its icon and the action button's, as the app's other
    // dialogs have them.
    let (title, icon, verb) = match &dialog {
        ListDialog::NewFolder { .. } => ("New Folder", ButtonIcon::NewFolder, "Create Folder"),
        ListDialog::NewObjective { .. } => ("New Objective", ButtonIcon::Add, "Create Objective"),
        ListDialog::DeleteObjective { .. } => ("Delete Objective?", ButtonIcon::Garbage, "Delete"),
        ListDialog::CopyObjective { .. } => ("Copy Objective", ButtonIcon::Copy, "Copy"),
        ListDialog::PasteObjective { .. } => ("Paste Objective", ButtonIcon::Paste, "Paste"),
    };
    let destructive = matches!(dialog, ListDialog::DeleteObjective { .. });
    // A name not given yet is no mistake until the action is tried: Enter,
    // or a click on its button while it is off.
    let modal_id = edit.widget_id("objective_list_dialog");
    let tried_id = modal_id.with("tried");
    let mut tried = ui.ctx().data(|data| data.get_temp::<bool>(tried_id)).unwrap_or(false);
    let modal = egui::Modal::new(modal_id)
        .frame(egui::Frame::window(&ui.ctx().global_style()))
        .show(ui.ctx(), |ui| {
            let mut open = true;
            WindowHeader::new(title).icon(icon).close(&mut open)
                .width(crate::app::ui_kit::style::window_width(ui.ctx(), 400.0)).gap(12.0).draw(ui);
            cancel |= !open;
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let problem = crate::app::ui_kit::review_rows::padded_body(ui, |ui| {
                let problem = match &mut dialog {
                    ListDialog::NewFolder { name, focused } => {
                        ui.label("Name");
                        let field = ui.add(dialog_name_field(name).hint_text("folder name"));
                        if !*focused {
                            field.request_focus();
                            *focused = true;
                        }
                        let trimmed = name.trim();
                        if trimmed.is_empty() {
                            Some("Give it a name.".to_owned())
                        } else if folders.iter().any(|&f| obj::editor_folder_name(tag, f).as_deref() == Some(trimmed)) {
                            Some(format!("There is already a folder named {trimmed}."))
                        } else {
                            None
                        }
                    }
                    ListDialog::NewObjective { name, zone, folder, focused } => {
                        ui.label("Name");
                        let field = ui.add(dialog_name_field(name));
                        if !*focused {
                            field.request_focus();
                            *focused = true;
                        }
                        ui.add_space(4.0);
                        ui.label("Zone").on_hover_text("The zone whose areas the objective's tasks use.");
                        let zones = obj::zone_names(tag);
                        let shown = |z: Option<usize>| match z {
                            Some(z) => zones.get(z).cloned().unwrap_or_else(|| format!("zone {z}")),
                            None => "none".to_owned(),
                        };
                        crate::app::ui_kit::ValueComboBox::from_id_salt("new_objective_zone")
                            .selected_text(shown(*zone))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for (z, zone_name) in zones.iter().enumerate() {
                                    ui.selectable_value(zone, Some(z), zone_name);
                                }
                            });
                        if obj::objectives_have_folders(tag) {
                            ui.add_space(4.0);
                            ui.label("Folder");
                            folder_combo(ui, tag, "new_objective_folder", ui.available_width(), &folders, folder);
                        }
                        if let Some(problem) = obj::objective_name_problem(tag, name, None) {
                            Some(problem)
                        } else if zones.is_empty() {
                            Some("The scenario has no zones yet. Add one first.".to_owned())
                        } else {
                            None
                        }
                    }
                    ListDialog::DeleteObjective { objective } => {
                        let objective = *objective;
                        let (name, tasks) = obj::objective(tag, objective).map_or((String::new(), 0), |o| {
                            (string_id(&o, "name"), o.field("tasks").and_then(|f| f.as_block()).map_or(0, |b| b.len()))
                        });
                        ui.label(format!("Delete {name} and its {tasks} task{}?", if tasks == 1 { "" } else { "s" }));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "Anything that starts in it or points at it (squads, squad groups, cues, performances, \
                                 other objectives' opposing objectives) will point at none, as in Sapien. Scripts that \
                                 name it are not changed. Undo brings it all back.",
                            )
                            .color(subtle_dark()),
                        );
                        None
                    }
                    ListDialog::CopyObjective { objective, keep } => {
                        let name = obj::objective(tag, *objective).map(|o| string_id(&o, "name")).unwrap_or_default();
                        ui.label(format!("Copy {name} to paste here or into another scenario of this game."));
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "The task tree and every setting that means the same in any scenario (names, flags, \
                                 filters, attitudes, counts) always come along. Tick what else to keep: it then names \
                                 whatever is at the same place in the scenario it is pasted into, and any that point past \
                                 the end of their list there become none. The rest is cleared.",
                            )
                            .color(subtle_dark()),
                        );
                        ui.add_space(6.0);
                        for (label, tip, flag) in COPY_KEEPS {
                            ui.baboon_checkbox(flag(keep), label).on_hover_text(tip);
                        }
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            if icon_text_button(ui, ButtonIcon::SelectAll, "Keep All", true).clicked() {
                                *keep = obj::ObjectivePaste::ALL;
                            }
                            if icon_text_button(ui, ButtonIcon::Clear, "Keep None", true).clicked() {
                                *keep = obj::ObjectivePaste::default();
                            }
                        });
                        None
                    }
                    ListDialog::PasteObjective { name, zone, folder, focused } => {
                        let held = objective_clipboard(ui.ctx());
                        if let Some(held) = &held {
                            ui.label(
                                RichText::new(format!(
                                    "{}, {} tasks, copied from {}.",
                                    held.copy.0.name, held.copy.0.task_count, held.from
                                ))
                                .color(subtle_dark()),
                            );
                            ui.add_space(4.0);
                        }
                        ui.label("Name");
                        let field = ui.add(dialog_name_field(name));
                        if !*focused {
                            field.request_focus();
                            *focused = true;
                        }
                        let keep = held.as_ref().map(|held| held.keep).unwrap_or_default();
                        if held.is_some() {
                            ui.add_space(4.0);
                            let kept = kept_names(keep);
                            let said = if kept.is_empty() {
                                "Keeps none of its scenario's things: they are cleared.".to_owned()
                            } else {
                                format!("Keeps: {}.", kept.join(", "))
                            };
                            ui.label(RichText::new(said).color(subtle_dark()));
                        }
                        let zones = obj::zone_names(tag);
                        if !keep.zone_and_areas {
                            ui.add_space(6.0);
                            ui.label("Zone").on_hover_text("The zone whose areas its tasks will use.");
                            let shown = |z: Option<usize>| match z {
                                Some(z) => zones.get(z).cloned().unwrap_or_else(|| format!("zone {z}")),
                                None => "none".to_owned(),
                            };
                            crate::app::ui_kit::ValueComboBox::from_id_salt("paste_objective_zone")
                                .selected_text(shown(*zone))
                                .width(ui.available_width())
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(zone, None, "none");
                                    for (z, zone_name) in zones.iter().enumerate() {
                                        ui.selectable_value(zone, Some(z), zone_name);
                                    }
                                });
                        }
                        if obj::objectives_have_folders(tag) {
                            ui.add_space(4.0);
                            ui.label("Folder");
                            folder_combo(ui, tag, "paste_objective_folder", ui.available_width(), &folders, folder);
                        }
                        match &held {
                            None => Some("Nothing is copied any more.".to_owned()),
                            Some(held) if held.game != edit.game => {
                                Some("It was copied from another game's scenario, which stores objectives differently.".to_owned())
                            }
                            _ => obj::objective_name_problem(tag, name, None),
                        }
                    }
                };
                let unnamed = match &dialog {
                    ListDialog::NewFolder { name, .. }
                    | ListDialog::NewObjective { name, .. }
                    | ListDialog::PasteObjective { name, .. } => name.trim().is_empty(),
                    _ => false,
                };
                if let Some(problem) = problem.as_ref().filter(|_| tried || !unnamed) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(problem).color(error_text()));
                }
                problem
            });
            ui.add_space(12.0);
            popup_footer(ui, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel |= icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked();
                    let action = if destructive {
                        accent_icon_text_button(ui, ButtonAccent::Destructive, icon, verb, problem.is_none())
                    } else {
                        icon_text_button(ui, icon, verb, problem.is_none())
                    };
                    let action = match &problem {
                        Some(problem) => action.on_disabled_hover_text(problem.as_str()),
                        None => action,
                    };
                    let clicked_off = problem.is_some()
                        && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|at| action.rect.contains(at)));
                    tried |= clicked_off || (enter && problem.is_some());
                    create = action.clicked() || (enter && problem.is_none());
                });
            });
        });
    if create {
        match &dialog {
            ListDialog::NewFolder { name, .. } => {
                let folder = tag.root().field(obj::EDITOR_FOLDERS_BLOCK).and_then(|f| f.as_block()).map_or(0, |b| b.len());
                queue(edit, state.objective, ObjectiveEdit::AddFolder { name: name.trim().to_owned() });
                state.new_folders.push(folder);
            }
            ListDialog::NewObjective { name, zone, folder, .. } => {
                let new = obj::objective_count(tag);
                queue(edit, new, ObjectiveEdit::AddObjective { name: name.trim().to_owned(), zone: *zone, folder: *folder });
                state.objective = new;
                state.clear_selection();
            }
            ListDialog::DeleteObjective { objective } => {
                let deleted = *objective;
                let new_index = |old: usize| match old.cmp(&deleted) {
                    std::cmp::Ordering::Less => Some(old),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(old - 1),
                };
                let own = DeferredOps {
                    objective_ops: vec![ObjectiveOp { objective: deleted, edit: ObjectiveEdit::DeleteObjective }],
                    ..DeferredOps::default()
                };
                match renumber_objective_users(tag, edit, "Delete Objective", &new_index, own) {
                    Ok(()) => {
                        // The next objective takes its place; the page clamps past the end.
                        state.objective = deleted;
                        state.renaming_objective = None;
                        state.clear_selection();
                    }
                    Err(why) => refuse_objective_edit(edit, why),
                }
            }
            ListDialog::CopyObjective { objective, keep } => copy_objective(ui.ctx(), tag, edit, *objective, *keep),
            ListDialog::PasteObjective { name, zone, folder, .. } => {
                if let Some(held) = objective_clipboard(ui.ctx()) {
                    let new = obj::objective_count(tag);
                    let how = held.keep;
                    let zone = if how.zone_and_areas { None } else { *zone };
                    queue(
                        edit,
                        new,
                        ObjectiveEdit::PasteObjective { copy: held.copy, name: name.trim().to_owned(), how, zone, folder: *folder },
                    );
                    state.objective = new;
                    state.clear_selection();
                }
            }
        }
    } else if !cancel && !modal.should_close() {
        state.dialog = Some(dialog);
    }
    // Remembered while the window stays open; the next one starts afresh.
    ui.ctx().data_mut(|data| {
        if state.dialog.is_some() {
            data.insert_temp(tried_id, tried);
        } else {
            data.remove::<bool>(tried_id);
        }
    });
}

/// A dialog's Name box, in the app's text box style: as tall as a button,
/// its text centred in it, across the dialog.
fn dialog_name_field(name: &mut String) -> crate::app::ui_kit::SinglelineTextEdit<'_> {
    crate::app::ui_kit::singleline_text_edit(name)
        .desired_width(f32::INFINITY)
        .min_size(egui::vec2(0.0, BUTTON_HEIGHT))
        .vertical_align(egui::Align::Center)
}

/// A box picking one of the objectives tree's `folders`, or none.
fn folder_combo(ui: &mut Ui, tag: &TagFile, salt: impl std::hash::Hash + std::fmt::Debug, width: f32, folders: &[usize], folder: &mut Option<usize>) {
    let name = |f: Option<usize>| match f {
        Some(f) => obj::editor_folder_name(tag, f).unwrap_or_else(|| format!("folder {f}")),
        None => "none".to_owned(),
    };
    crate::app::ui_kit::ValueComboBox::from_id_salt(salt).selected_text(name(*folder)).width(width).show_ui(
        ui,
        |ui| {
            ui.selectable_value(folder, None, "none");
            for &f in folders {
                ui.selectable_value(folder, Some(f), name(Some(f)));
            }
        },
    );
}

fn draw_objective(
    ui: &mut Ui,
    tag: &TagFile,
    objectives_path: &str,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let o = state.objective;
    let Some(objective) = obj::objective(tag, o) else { return };
    let objective_path = format!("{objectives_path}[{o}]");
    let Some(tasks_path) = child_path(&objective, &objective_path, "tasks") else { return };
    let task_count = objective.field("tasks").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    if state.collapsed_for != (o, task_count) {
        state.collapsed.clear();
        state.collapsed_for = (o, task_count);
    }
    // Forget tasks that are gone, unless this frame's own edits (a paste or
    // a duplicate, selecting its copies) have yet to land: egui may draw the
    // frame a second time before they do.
    if !edit.ops.objective_ops.iter().any(|op| op.objective == o) {
        state.picked.retain(|&t| t < task_count);
        if state.selected.is_some_and(|t| t >= task_count) {
            state.selected = None;
        }
        if state.anchor.is_some_and(|t| t >= task_count) {
            state.anchor = state.selected;
        }
    }

    if state.compact {
        objective_header(ui, tag, o, &objective, state, edit);
        draw_tasks(ui, tag, o, &objective, &tasks_path, task_count, state, edit);
        return;
    }
    // The page: the objective and its tasks in one pane, the selected
    // task's fields in another beside it.
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let kungfu = has_kungfu(&objective);
    let bars = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_outer_margin + 4.0;
    // As wide as the table's rows (narrower when the page is).
    let frame = 2.0 * CARD_MARGIN;
    let room = (area.width() - PANE_GAP - PROPERTIES_MIN_WIDTH).max(area.width() * 0.5);
    state.fitted_conditions = ColumnLayout::fitted_conditions(kungfu, state.column_widths, room - bars - frame);
    let fit = ColumnLayout::sized(kungfu, state.shown_widths()).row_width() + bars + frame;
    let tasks_width = fit.min(room);
    let tasks_rect = area.with_max_x(area.left() + tasks_width);
    let fields_rect = area.with_min_x(tasks_rect.right() + PANE_GAP);
    let mut fields: Option<FieldsPane> = None;
    draw_unframed_pane(ui, tasks_rect, ("objective_tasks_pane", o), |ui| {
        draw_foundation_card(ui, "Objective", "objective_card", |ui, part| {
            if part == BoxPart::Body {
                objective_header(ui, tag, o, &objective, state, edit);
            }
        });
        fields = draw_tasks(ui, tag, o, &objective, &tasks_path, task_count, state, edit);
    });
    let title = fields.as_ref().map_or_else(|| "Task".to_owned(), |pane| format!("Task: {}", pane.name));
    draw_unframed_pane(ui, fields_rect, ("objective_fields_pane", o), |ui| {
        draw_foundation_card(ui, &title, "objective_task_card", |ui, part| {
            if part != BoxPart::Body {
                return;
            }
            match &fields {
                Some(pane) => {
                    if let Some(element) = objective.field("tasks").and_then(|f| f.as_block()).and_then(|b| b.element(pane.task)) {
                        draw_selected_task(ui, &element, &format!("{tasks_path}[{}]", pane.task), (o, pane.task), state, edit, foundation_body_margin_x());
                    }
                }
                None => {
                    ui.label(RichText::new("Select a task to see all of its fields.").color(subtle_dark()));
                    // Down to the page's foot, as the cards beside it.
                    ui.allocate_space(egui::vec2(0.0, ui.available_height()));
                }
            }
        });
    });
}

/// `contents` in `rect`, cut to it: a pane holding one card, which is
/// border enough.
fn draw_unframed_pane(
    ui: &mut Ui,
    rect: egui::Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
    contents: impl FnOnce(&mut Ui),
) {
    // Inset top and bottom as a bordered pane's cards are, so the cards
    // across the page line up.
    let rect = rect.shrink2(egui::vec2(0.0, PANE_PADDING));
    let mut child = ui.new_child(
        egui::UiBuilder::new().id_salt(salt).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)),
    );
    // A little past its edges, so the cards' own borders on them show.
    child.set_clip_rect(child.clip_rect().intersect(rect.expand(2.0)));
    contents(&mut child);
}

/// The Tasks card's footer, as the Strings Editor's: About, then how many
/// tasks there are, are selected and are copied, and Scroll to Bottom at
/// the right. A band across the card's foot, its bottom corners rounded.
fn draw_tasks_footer(ui: &mut Ui, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), FOOTER_HEIGHT), Sense::hover());
    // Out over the card body's margins, to its edges and its foot.
    let band = egui::Rect::from_min_max(
        egui::pos2(row.left() - CARD_MARGIN, row.top()),
        egui::pos2(row.right() + CARD_MARGIN, row.bottom() + CARD_BOTTOM_MARGIN),
    );
    let background = ui.painter().add(egui::Shape::Noop);
    paint_frame_band(
        ui,
        background,
        band,
        egui::CornerRadius::same(crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS as u8),
        egui::Stroke::new(1.0, foundation_block_edge()),
        foundation_block_bar(),
        false,
    );
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(band.shrink2(egui::vec2(6.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    edit.out.objectives_help_requested |=
        icon_button(&mut footer, ButtonIcon::About, "Open the AI Objectives documentation", true, text_dark()).clicked();
    let count = tree.len();
    let noun = if count == 1 { "task" } else { "tasks" };
    let mut counts = egui::text::LayoutJob::default();
    let style = footer.style().clone();
    let mut add = |text: String, color: egui::Color32| {
        RichText::new(text).color(color).append_to(&mut counts, &style, egui::FontSelection::Default, egui::Align::Center);
    };
    add(format!("{count} {noun} · "), subtle_dark());
    add(format!("{} selected", state.picked_tasks().len()), text_dark());
    // As the Strings table says it, in the marks' colour.
    if let Some(copies) = &state.clipboard {
        add(" · ".to_owned(), subtle_dark());
        let (mode, color) = match &state.marked {
            Some(mark) if mark.cut => ("Pending Cut", crate::app::ui_kit::clipboard_mark_text(mark.color())),
            Some(mark) => ("Copied", crate::app::ui_kit::clipboard_mark_text(mark.color())),
            None => ("Copied", text_dark()),
        };
        add(format!("{} {mode}", copies.0.len()), color);
    }
    footer.label(counts);
    footer.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if icon_text_button(ui, ButtonIcon::JumpDown, "Scroll to Bottom", state.can_scroll.1).clicked() {
            state.scroll_edge = Some(true);
        }
        // What the pointer is over (a gap between priority blocks, say).
        if let Some(hint) = state.hint {
            ui.add(egui::Label::new(RichText::new(hint).color(subtle_dark())).truncate());
        }
    });
}

/// The selected task, for the page's fields pane.
struct FieldsPane {
    task: usize,
    name: String,
}

/// The objective's name, default zone and folder, as Sapien's window opens
/// with.
fn objective_header(
    ui: &mut Ui,
    tag: &TagFile,
    o: usize,
    objective: &blam_tags::TagStruct<'_>,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let zone_name = usize::try_from(objective.read_block_index("zone index"))
        .ok()
        .and_then(|z| tag.root().field("zones")?.as_block()?.element(z))
        .map(|zone| string_id(&zone, "name"))
        .unwrap_or_else(|| "none".to_owned());
    egui::Grid::new(("objective_fields", o)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label(RichText::new("Objective Name").color(subtle_dark()));
        ui.horizontal(|ui| objective_name(ui, tag, o, &string_id(objective, "name"), state, edit));
        ui.end_row();
        ui.label(RichText::new("Zone").color(subtle_dark()));
        let current = usize::try_from(objective.read_block_index("zone index")).ok();
        if edit.editable {
            let zones = obj::zone_names(tag);
            let mut zone = current;
            let shown = |z: Option<usize>| match z {
                Some(z) => zones.get(z).cloned().unwrap_or_else(|| format!("zone {z}")),
                None => "none".to_owned(),
            };
            let areas = obj::task_area_count(tag, o);
            let combo = crate::app::ui_kit::ValueComboBox::from_id_salt(("objective_zone_of", o)).selected_text(shown(zone)).width(NAME_FIELD_WIDTH).show_ui(
                ui,
                |ui| {
                    for (z, name) in zones.iter().enumerate() {
                        ui.selectable_value(&mut zone, Some(z), name);
                    }
                },
            );
            // Tasks' areas are picked from the objective's zone, so Sapien
            // empties them when it changes; so does this.
            if areas > 0 {
                combo.response.on_hover_text(format!(
                    "The zone its tasks' areas come from. Changing it empties all {areas} of their areas, as Sapien does (Undo brings them back)."
                ));
            }
            if zone != current {
                queue(edit, o, ObjectiveEdit::SetZone { zone });
            }
        } else {
            ui.label(RichText::new(zone_name.clone()).color(subtle_dark()));
        }
        ui.end_row();
        if obj::objectives_have_folders(tag) {
            ui.label(RichText::new("Folder").color(subtle_dark()));
            let current = obj::objective_folder(tag, o);
            if edit.editable {
                let mut folder = current;
                let folders = tree_folders(tag, state);
                ui.scope(|ui| {
                    ui.set_max_width(NAME_FIELD_WIDTH);
                    folder_combo(ui, tag, ("objective_folder_of", o), NAME_FIELD_WIDTH, &folders, &mut folder);
                });
                if folder != current {
                    queue(edit, o, ObjectiveEdit::SetFolder { folder });
                }
            } else {
                let name = current.and_then(|f| obj::editor_folder_name(tag, f)).unwrap_or_else(|| "none".to_owned());
                ui.label(RichText::new(name).color(subtle_dark()));
            }
            ui.end_row();
        }
    });
}

/// The objective's tasks: the toolbar and the table, with the selected
/// task's fields beside or below it in the floating window. On the page,
/// a Tasks card, and the selected task for the fields pane beside it.
#[allow(clippy::too_many_arguments)]
fn draw_tasks(
    ui: &mut Ui,
    tag: &TagFile,
    o: usize,
    objective: &blam_tags::TagStruct<'_>,
    tasks_path: &str,
    task_count: usize,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) -> Option<FieldsPane> {
    #[cfg(test)]
    state.rows.clear();
    let tree = match obj::read_task_tree(*objective) {
        Ok(tree) => tree,
        Err(error) => {
            ui.label(RichText::new(format!("This objective's task tree is broken: {error}.")).color(error_text()));
            if edit.editable
                && ui
                    .button("Rebuild the tree from each task's parent and priority")
                    .clicked()
            {
                edit.ops.objective_ops.push(ObjectiveOp { objective: o, edit: ObjectiveEdit::RebuildTree });
            }
            return None;
        }
    };

    let structural = edit.editable && !edit.structure_locked;
    state.hint = state.hint_next.take();
    // An edit since the copy or cut may have renumbered its tasks: the mark
    // (and a cut with it) ends, and the copies stay to paste.
    if state.marked.as_ref().is_some_and(|mark| mark.revision != edit.document_revision) {
        state.marked = None;
    }
    // A click outside the popped-out script editor keeps what was typed.
    // Taken here, before the table, whose rows a click could select: the
    // draft must be saved to the task it was typed for.
    if let Some((_, _, cell, area)) = state.script_popout
        && ui.input(|i| pressed_at(i).is_some_and(|p| !cell.contains(p) && !area.contains(p)))
    {
        keep_script_draft(tag, state, edit);
        state.script_popout = None;
    }
    if state.renaming.as_ref().is_some_and(|(ro, rt, ..)| *ro != o || *rt >= task_count) {
        state.renaming = None;
    }
    let root = tag.root();
    let visible = visible_rows(&tree, &state.collapsed);
    let kungfu = has_kungfu(objective);
    let bars = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_outer_margin + 4.0;
    let table = TaskTable { objective, tree: &tree, visible: &visible, tasks_path, structural };
    if !state.compact {
        draw_foundation_card(ui, "", "objective_tasks_card", |ui, part| match part {
            BoxPart::Controls => draw_toolbar_buttons(ui, tag, &tree, state, edit, structural),
            BoxPart::Trailing => {
                if icon_text_button(ui, ButtonIcon::JumpUp, "Scroll to Top", state.can_scroll.0).clicked() {
                    state.scroll_edge = Some(false);
                }
            }
            BoxPart::Body => {
                // Clicks on the card's empty parts (its padding, the column
                // header, the gaps between rows and the room below them, but
                // not the toolbar or footer) select nothing: registered
                // first, so every row and control over it takes its own.
                let card = ui.max_rect();
                let footer_top = card.bottom() - FOOTER_HEIGHT - ui.spacing().item_spacing.y;
                let margin = foundation_body_margin_x();
                let blank = egui::Rect::from_min_max(card.min - egui::vec2(margin, 8.0), egui::pos2(card.right() + margin, footer_top));
                let blank = ui.interact(blank, edit.widget_id(("objective_tasks_blank", state.objective)), Sense::click());
                if state.keyboard && edit.editable && !state.typing && !ui.ctx().egui_wants_keyboard_input() {
                    handle_keys(ui, tag, &tree, state, edit, structural);
                }
                escape_deselects(ui, state, blank.contains_pointer());
                ui.add_space(4.0);
                // Only the table scrolls: the footer stays at the page's end.
                // The card's own bottom margin is below the footer already.
                let height = (footer_top - ui.cursor().top()).max(0.0);
                // Into the card's right margin, so the table's scroll bar
                // runs down the card's edge; the card itself keeps its size.
                let body = ui.available_rect_before_wrap();
                let rect = egui::Rect::from_min_size(body.min, egui::vec2(body.width() + foundation_body_margin_x(), height));
                let mut wide = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
                let columns = ColumnLayout::sized(kungfu, state.shown_widths());
                draw_task_table(&mut wide, rect.size(), &root, &table, columns, state, edit);
                ui.advance_cursor_after_rect(rect.with_max_x(body.right()));
                if blank.clicked() && !egui::DragAndDrop::has_any_payload(ui.ctx()) {
                    state.clear_selection();
                    state.keyboard = true;
                }
                apply_task_action(tag, &tree, state, edit);
                draw_tasks_footer(ui, &tree, state, edit);
            }
        });
        let tasks = objective.field("tasks").and_then(|f| f.as_block());
        return state.selected.and_then(|task| {
            let element = tasks?.element(task)?;
            Some(FieldsPane { task, name: string_id(&element, "name") })
        });
    }
    ui.horizontal(|ui| draw_toolbar_buttons(ui, tag, &tree, state, edit, structural));
    draw_toolbar_hint(ui, state);
    if state.keyboard && edit.editable && !state.typing && !ui.ctx().egui_wants_keyboard_input() {
        handle_keys(ui, tag, &tree, state, edit, structural);
    }
    escape_deselects(ui, state, ui.ui_contains_pointer());
    ui.add_space(4.0);
    // The floating window: the fields beside the table while both fit,
    // else below it.
    let room = ui.available_width();
    let narrowest = ColumnLayout::compact(kungfu, 0.0).row_width() + bars;
    if room >= narrowest + COMPACT_FIELDS_WIDTH {
        let columns = ColumnLayout::compact(kungfu, room - COMPACT_FIELDS_WIDTH - bars);
        let table_width = columns.row_width() + bars;
        ui.horizontal_top(|ui| {
            draw_task_table(ui, egui::vec2(table_width, ui.available_height()), &root, &table, columns, state, edit);
            ui.separator();
            ui.vertical(|ui| draw_fields_panel(ui, &table, state, edit));
        });
    } else {
        let columns = ColumnLayout::compact(kungfu, room - bars);
        let height = (ui.available_height() * 0.5).max(4.0 * (task_row_height(edit.task_density) + row_gap(edit.task_rows_spaced)));
        draw_task_table(ui, egui::vec2(room, height), &root, &table, columns, state, edit);
        ui.separator();
        draw_fields_panel(ui, &table, state, edit);
    }
    apply_task_action(tag, &tree, state, edit);
    None
}

/// What the task table and the fields panel draw from.
struct TaskTable<'a, 'b> {
    objective: &'a blam_tags::TagStruct<'b>,
    tree: &'a TaskTree,
    visible: &'a VisibleRows,
    tasks_path: &'a str,
    structural: bool,
}

/// The task table, `size` big, its columns `columns`.
fn draw_task_table(
    ui: &mut Ui,
    size: egui::Vec2,
    root: &blam_tags::TagStruct<'_>,
    table: &TaskTable<'_, '_>,
    columns: ColumnLayout,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let o = state.objective;
    let compact = state.compact;
    state.firing_points.update(root, edit.document_revision);
    let drawn = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(size.x);
        // All of its room, however little the rows need, so the footer
        // below sits at the page's foot.
        ui.set_min_height(size.y);
        // The header stays above the rows as they scroll down, and moves
        // across with them, by where the rows were scrolled to last frame.
        let salt = ("objective_tasks", o, compact);
        let scrolled = state.scroll_across;
        let (band, _) = ui.allocate_exact_size(egui::vec2(size.x, TABLE_HEADER_HEIGHT), Sense::hover());
        let mut header = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(
                    band.min - egui::vec2(scrolled, 0.0),
                    egui::vec2(columns.row_width().max(size.x + scrolled), band.height()),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        header.set_clip_rect(band.intersect(ui.clip_rect()));
        header.style_mut().interaction.selectable_labels = false;
        let widths = (!compact).then_some(&mut state.column_widths);
        draw_header_row(&mut header, &columns, widths);
        let mut area = ScrollArea::both().id_salt(salt).auto_shrink([false, false]);
        if let Some(bottom) = state.scroll_edge.take() {
            // How far the table could scroll last frame is its end.
            area = area.vertical_scroll_offset(if bottom { state.scroll_room } else { 0.0 });
        }
        area.show(ui, |ui| {
                // Nothing in the table is text to select: a drag across it
                // moves a task.
                ui.style_mut().interaction.selectable_labels = false;
                // A little air between rows, so one task's cells don't run
                // into the next's. The priority blocks bridge it.
                ui.spacing_mut().item_spacing.y = row_gap(edit.task_rows_spaced);
                state.rows_bottom = f32::NEG_INFINITY;
                let tasks = table.objective.field("tasks").and_then(|f| f.as_block());
                for (index, &(task, depth)) in table.visible.rows.iter().enumerate() {
                    // Every other row as drawn, parents and gates alike.
                    let banded = index % 2 == 1;
                    let Some(element) = tasks.and_then(|b| b.element(task)) else { continue };
                    let row = RowContext {
                        tree: table.tree,
                        visible: table.visible,
                        index,
                        objective: o,
                        task,
                        depth,
                        tasks_path: table.tasks_path,
                        structural: table.structural,
                        columns,
                        compact,
                        banded,
                    };
                    draw_task_row(ui, &element, row, state, edit);
                }
                let marks = std::mem::take(&mut state.mark_rects);
                if let Some(mark) = &state.marked {
                    let painter = ui.painter();
                    for rect in marks {
                        crate::app::ui_kit::paint_clipboard_mark(ui.ctx(), painter, rect.intersect(painter.clip_rect()).shrink(1.0), mark.color());
                    }
                }
                draw_insert_spots(ui, o, table.tree, state, edit);
                // The chain chips centre on their block, so a top-level one
                // reaches past the table's left edge, into the gap beside it.
                let clip = ui.clip_rect();
                ui.set_clip_rect(clip.with_min_x(clip.min.x - PANE_GAP));
                draw_tie_seams(ui, o, clip.min.x, state, edit);
                ui.set_clip_rect(clip);
                ui.painter().extend(state.drop_marker.drain(..));
                if table.tree.is_empty() {
                    ui.label(RichText::new("No tasks. Add one with Add Task.").color(subtle_dark()));
                }
            })
    });
    let scrolled = &drawn.inner;
    let room = (scrolled.content_size.y - scrolled.inner_rect.height()).max(0.0);
    let offset = scrolled.state.clamped_offset().y;
    state.can_scroll = (offset > 0.5, offset < room - 0.5);
    state.scroll_room = room;
    state.scroll_across = scrolled.state.clamped_offset().x;
    // A click on the table below the rows selects nothing, so Add makes a
    // new task rather than copies.
    let rows_bottom = state.rows_bottom;
    if ui.input(|i| {
        i.pointer.primary_clicked()
            && i.pointer.interact_pos().is_some_and(|p| drawn.response.rect.contains(p) && p.y > rows_bottom)
    }) && !egui::DragAndDrop::has_any_payload(ui.ctx())
    {
        state.clear_selection();
    }
}

/// The selected task's fields, or a note to select one.
fn draw_fields_panel(
    ui: &mut Ui,
    table: &TaskTable<'_, '_>,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let o = state.objective;
    if let Some(task) = state.selected
        && let Some(element) = table.objective.field("tasks").and_then(|f| f.as_block()).and_then(|b| b.element(task))
    {
        // On the page, the card's header names it; here, a line.
        ui.label(RichText::new(format!("Task: {}", string_id(&element, "name"))).strong());
        draw_selected_task(ui, &element, &format!("{}[{task}]", table.tasks_path), (o, task), state, edit, 0.0);
    } else {
        ui.label(RichText::new("Select a task to see all of its fields.").color(subtle_dark()));
    }
}

fn queue(edit: &mut FieldEditContext<'_>, objective: usize, op: ObjectiveEdit) {
    edit.ops.objective_ops.push(ObjectiveOp { objective, edit: op });
}

/// Add: a new task at the end of the top level with nothing selected, as
/// Sapien's Add makes one; with tasks selected, a copy of each (Sapien
/// copies only the last one selected). The new tasks are selected.
fn add_or_duplicate(tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let tasks = state.picked_tasks();
    if tasks.is_empty() {
        queue(edit, state.objective, ObjectiveEdit::AddTask { parent: None, at: usize::MAX });
        state.select_only(tree.len());
    } else {
        let count = tasks.len();
        queue(edit, state.objective, ObjectiveEdit::DuplicateTasks { tasks });
        state.select_all_of(tree.len()..tree.len() + count);
    }
}

/// Delete the selected tasks and everything under them. The level's
/// resource tags that number this objective's tasks are renumbered in the
/// same step, as the scenario's own indices are.
fn delete_picked(tag: &TagFile, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let tasks = state.picked_tasks();
    if tasks.is_empty() {
        return;
    }
    let o = state.objective;
    let gone = subtrees(tree, &tasks);
    let new_index = |objective: usize, task: usize| -> (usize, Option<usize>) {
        if objective != o {
            return (objective, Some(task));
        }
        match gone.binary_search(&task) {
            Ok(_) => (objective, None),
            Err(before) => (objective, Some(task - before)),
        }
    };
    let own = DeferredOps { objective_ops: vec![ObjectiveOp { objective: o, edit: ObjectiveEdit::DeleteTasks { tasks } }], ..DeferredOps::default() };
    match renumber_resource_users(tag, edit, "Delete Tasks", &|resource, objectives| renumbered_tasks(resource, objectives, &new_index), own) {
        Ok(()) => state.clear_selection(),
        Err(why) => refuse_objective_edit(edit, why),
    }
}

/// `tasks` and every task under one of them, ascending.
fn subtrees(tree: &TaskTree, tasks: &[usize]) -> Vec<usize> {
    (0..tree.len()).filter(|&task| tasks.iter().any(|&top| tree.is_within(task, top))).collect()
}

/// Copy the selected tasks, marked with marching ants; `cut` makes the next
/// paste move them. A cut takes everything under a selected task too, since
/// the move takes it along: the copies are then whole subtrees.
fn copy_picked(tag: &TagFile, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &FieldEditContext<'_>, cut: bool) {
    let picked = state.picked_tasks();
    if picked.is_empty() {
        return;
    }
    let tasks = if cut { subtrees(tree, &picked) } else { picked };
    if let Ok(copies) = obj::copy_tasks(tag, state.objective, &tasks) {
        state.clipboard = Some(CopiedTasks(copies.into()));
        state.marked = Some(ClipMark { objective: state.objective, tasks, cut, revision: edit.document_revision });
    }
}

/// Paste the copied tasks below the selected one (`above`: above it), or at
/// the end of the top level (the start, above), and select them. A pending
/// cut moves its tasks instead, and is then over; it is never pasted into
/// itself. Within one objective the move is a drop of each cut task, which
/// numbers nothing afresh; into another, every index naming a moved task
/// follows it there.
fn paste(tag: &TagFile, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>, above: bool) {
    let Some(copies) = state.clipboard.clone() else { return };
    let target = state.selected;
    let cut = state.marked.take_if(|mark| mark.cut);
    if let Some(mark) = &cut
        && mark.objective == state.objective
    {
        if target.is_some_and(|task| mark.tasks.iter().any(|&cut| tree.is_within(task, cut))) {
            state.marked = cut;
            return;
        }
        drop_cut_here(tree, state, edit, &mark.tasks, above);
        return;
    }
    let count = copies.0.len();
    let len = tree.len();
    let sources: Vec<usize> = copies.0.iter().map(|copy| copy.source).collect();
    // Above a task is below the sibling before it; else the copies go below
    // it (or at the top level's end) and move up to the list's start, tops
    // first.
    let mut moves_to = None;
    let place = match target {
        Some(task) if above => {
            let parent = tree.node(task).and_then(|n| n.parent);
            let list = tree.children(parent);
            match list.iter().position(|&t| t == task).and_then(|at| at.checked_sub(1)) {
                Some(before) => obj::PastePlace::After(Some(list[before])),
                None => {
                    moves_to = Some(parent);
                    obj::PastePlace::After(Some(task))
                }
            }
        }
        None if above => {
            moves_to = Some(None);
            obj::PastePlace::After(None)
        }
        _ => obj::PastePlace::After(target),
    };
    let tops: Vec<usize> = copies.0.iter().enumerate().filter(|(_, copy)| copy.parent.is_none()).map(|(i, _)| len + i).collect();
    let mut own = DeferredOps::default();
    let here = state.objective;
    let mut step = |op: ObjectiveEdit, objective: usize| own.objective_ops.push(ObjectiveOp { objective, edit: op });
    match &cut {
        Some(mark) => step(ObjectiveEdit::MoveTasksTo { tasks: mark.tasks.clone(), to: here, place }, mark.objective),
        None => step(ObjectiveEdit::PasteTasks { place, copies }, here),
    }
    if let Some(parent) = moves_to {
        for (at, task) in tops.into_iter().enumerate() {
            step(ObjectiveEdit::DropBetween { task, parent, at }, here);
        }
    }
    let renumbered = match &cut {
        // The level's resource tags name the moved tasks by objective and
        // task too: they follow in the same step.
        Some(mark) => {
            let (from, moved) = (mark.objective, &mark.tasks);
            let new_index = |objective: usize, task: usize| -> (usize, Option<usize>) {
                if objective != from {
                    return (objective, Some(task));
                }
                match moved.binary_search(&task) {
                    Ok(_) => match sources.iter().position(|&source| source == task) {
                        Some(i) => (here, Some(len + i)),
                        None => (objective, None),
                    },
                    Err(before) => (objective, Some(task - before)),
                }
            };
            renumber_resource_users(tag, edit, "Move Tasks", &|resource, objectives| renumbered_tasks(resource, objectives, &new_index), own)
        }
        None => {
            join_pane_ops(edit, own);
            Ok(())
        }
    };
    if let Err(why) = renumbered {
        state.marked = cut;
        refuse_objective_edit(edit, why);
        return;
    }
    if cut.is_some() {
        state.clipboard = None;
    }
    state.select_all_of(len..len + count);
}

/// A cut pasted into its own objective: each cut task at the top of its
/// subtree dropped where the paste goes, in the order shown, as a drag drops
/// it. Nothing is renumbered, so every index naming a task still does. The
/// cut tasks stay selected.
fn drop_cut_here(tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>, cut: &[usize], above: bool) {
    let o = state.objective;
    let target = state.selected;
    let parent = target.and_then(|task| tree.node(task).and_then(|n| n.parent));
    let tops: Vec<usize> = tree
        .walk()
        .into_iter()
        .map(|(task, _)| task)
        .filter(|task| cut.binary_search(task).is_ok())
        .filter(|&task| tree.node(task).and_then(|n| n.parent).is_none_or(|p| cut.binary_search(&p).is_err()))
        .collect();
    let mut sim = tree.clone();
    let mut last: Option<usize> = None;
    for top in tops {
        let list = sim.children(parent);
        let position = |task: usize| list.iter().position(|&t| t == task);
        let at = match (last, target) {
            (Some(last), _) => position(last).map_or(list.len(), |at| at + 1),
            (None, Some(task)) if above => position(task).unwrap_or(0),
            (None, Some(task)) => position(task).map_or(list.len(), |at| at + 1),
            (None, None) if above => 0,
            (None, None) => list.len(),
        };
        if sim.drop_between(top, parent, at).is_err() {
            break;
        }
        queue(edit, o, ObjectiveEdit::DropBetween { task: top, parent, at });
        last = Some(top);
    }
    state.clipboard = None;
    state.select_all_of(cut.iter().copied());
}

/// The task toolbar's buttons, laid out in `ui`'s row.
fn draw_toolbar_buttons(
    ui: &mut Ui,
    tag: &TagFile,
    tree: &TaskTree,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
    structural: bool,
) {
    let o = state.objective;
    let selected = state.selected;
    let picked = state.picked_tasks().len();
    draw_view_menu(ui, edit);
    {
        let (add_label, add_tip) = match picked {
            0 => ("Add Task".to_owned(), "A new task at the end of the top level, as Sapien's Add makes one".to_owned()),
            1 => (
                "Duplicate".to_owned(),
                "Ctrl+D: a copy of the selected task just below it, at the same priority. \
                 Click an empty part of the table (or press Escape) to add a new task instead."
                    .to_owned(),
            ),
            n => (
                format!("Duplicate {n}"),
                format!(
                    "Ctrl+D: a copy of each of the {n} selected tasks just below it, at the same priority. \
                     A selected task under another selected one is copied under that one's copy."
                ),
            ),
        };
        let add_icon = if picked == 0 { ButtonIcon::Add } else { ButtonIcon::Duplicate };
        if icon_text_button(ui, add_icon, add_label, structural).on_hover_text(add_tip).clicked() {
            add_or_duplicate(tree, state, edit);
        }
        if icon_text_button(ui, ButtonIcon::Add, "Add Child", structural && selected.is_some())
            .on_hover_text("A new task at the end of the selected task's children")
            .clicked()
            && let Some(parent) = selected
        {
            queue(edit, o, ObjectiveEdit::AddTask { parent: Some(parent), at: usize::MAX });
            state.collapsed.remove(&parent);
            state.select_only(tree.len());
        }
        let delete_tip = if picked > 1 {
            format!("Delete: the {picked} selected tasks and every task under them. Squads starting in a deleted task start in none.")
        } else {
            "Delete: the selected task and every task under it. Squads starting in a deleted task start in none.".to_owned()
        };
        if icon_text_button(ui, ButtonIcon::Garbage, "Delete", structural && picked > 0).on_hover_text(delete_tip).clicked() {
            delete_picked(tag, tree, state, edit);
        }
        crate::app::ui_kit::toolbar_divider(ui);
        if icon_text_button(ui, ButtonIcon::Copy, "Copy", picked > 0)
            .on_hover_text("Ctrl+C: copy the selected tasks, to paste into any objective of this scenario")
            .clicked()
        {
            copy_picked(tag, tree, state, edit, false);
        }
        let paste_tip = match &state.clipboard {
            Some(copies) => format!(
                "Ctrl+V: paste the {} copied task(s) below the selected task, or at the end of the top level",
                copies.0.len()
            ),
            None => "Ctrl+V: paste copied tasks. Copy some first.".to_owned(),
        };
        if icon_text_button(ui, ButtonIcon::Paste, "Paste", structural && state.clipboard.is_some())
            .on_hover_text(paste_tip)
            .clicked()
        {
            paste(tag, tree, state, edit, false);
        }
    }
}

/// The task table's View menu: how roomy its rows are, kept as a
/// preference.
fn draw_view_menu(ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
    icon_text_dropdown_button(ui, ButtonIcon::View, "View", |ui| {
        ui.label(RichText::new("Density").color(subtle_dark()).small());
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for density in TaskDensity::ALL {
                if selectable_icon_text_button(ui, density_icon(density), density.label(), edit.task_density == density).clicked() {
                    edit.task_density = density;
                }
            }
        });
        ui.separator();
        ui.label(RichText::new("Rows").color(subtle_dark()).small());
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            if selectable_icon_text_button(ui, ButtonIcon::RowsBanded, "Banded", !edit.task_rows_spaced).clicked() {
                edit.task_rows_spaced = false;
            }
            if selectable_icon_text_button(ui, ButtonIcon::RowsSpaced, "Spaced", edit.task_rows_spaced).clicked() {
                edit.task_rows_spaced = true;
            }
        });
        ui.separator();
        ui.baboon_checkbox(&mut edit.task_show_priority, "Show Priority Numbers");
    });
}

fn density_icon(density: TaskDensity) -> ButtonIcon {
    match density {
        TaskDensity::Compact => ButtonIcon::DensityCompact,
        TaskDensity::Standard => ButtonIcon::DensityDefault,
        TaskDensity::Comfortable => ButtonIcon::DensityComfortable,
    }
}

/// What the pointer is over in the task table, or how to work it.
fn draw_toolbar_hint(ui: &mut Ui, state: &ObjectivesViewState) {
    // What the pointer is over, or how to work the table. On a line of its
    // own, where a tooltip would cover the rows it is about.
    let hint = state.hint.unwrap_or(
        "Click a task to select it, Ctrl+click or Shift+click to select more. Drag a task between rows \
         to move it there, or onto a row to make it that task's child. Ctrl+arrow keys move the selected task. \
         Click its name again to rename it.",
    );
    ui.label(RichText::new(hint).color(subtle_dark()));
}

fn move_op(kind: u8, task: usize) -> ObjectiveEdit {
    match kind {
        0 => ObjectiveEdit::MoveUp { task },
        1 => ObjectiveEdit::MoveDown { task },
        2 => ObjectiveEdit::Outdent { task },
        _ => ObjectiveEdit::Indent { task },
    }
}

/// A selection shortcut pressed this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Shortcut {
    Duplicate,
    Copy,
    Cut,
    Paste,
    Delete,
    Rename,
    Deselect,
}

/// The table's keys: Sapien's Ctrl+arrows on the selected task; Ctrl+D,
/// Ctrl+C, Ctrl+V and Delete on the selection; Escape to select nothing.
fn handle_keys(
    ui: &Ui,
    tag: &TagFile,
    tree: &TaskTree,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
    structural: bool,
) {
    let pressed = ui.input_mut(|i| {
        [egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::ArrowLeft, egui::Key::ArrowRight]
            .into_iter()
            .position(|key| i.consume_key(egui::Modifiers::COMMAND, key))
    });
    if let (Some(kind), Some(task)) = (pressed, state.selected)
        && state.picked_tasks().len() <= 1
    {
        queue(edit, state.objective, move_op(kind as u8, task));
    }
    // Copy and paste come as events of their own (the platform's shortcut);
    // Ctrl+V with no text on the system clipboard comes as the key alone.
    let shortcut = ui.input_mut(|i| {
        let mut picked = None;
        if i.consume_key(egui::Modifiers::COMMAND, egui::Key::D) {
            picked = Some(Shortcut::Duplicate);
        }
        if i.consume_key(egui::Modifiers::COMMAND, egui::Key::V) {
            picked = picked.or(Some(Shortcut::Paste));
        }
        if i.consume_key(egui::Modifiers::COMMAND, egui::Key::C) {
            picked = picked.or(Some(Shortcut::Copy));
        }
        if i.consume_key(egui::Modifiers::COMMAND, egui::Key::X) {
            picked = picked.or(Some(Shortcut::Cut));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) {
            picked = picked.or(Some(Shortcut::Delete));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::F2) {
            picked = picked.or(Some(Shortcut::Rename));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
            picked = picked.or(Some(Shortcut::Deselect));
        }
        i.events.retain(|event| {
            let action = match event {
                egui::Event::Copy => Some(Shortcut::Copy),
                egui::Event::Cut => Some(Shortcut::Cut),
                egui::Event::Paste(_) => Some(Shortcut::Paste),
                _ => None,
            };
            picked = picked.or(action);
            action.is_none()
        });
        picked
    });
    let any = !state.picked_tasks().is_empty();
    match shortcut {
        Some(Shortcut::Duplicate) if structural && any => add_or_duplicate(tree, state, edit),
        Some(Shortcut::Copy) => copy_picked(tag, tree, state, edit, false),
        Some(Shortcut::Cut) if structural => copy_picked(tag, tree, state, edit, true),
        Some(Shortcut::Paste) if structural => paste(tag, tree, state, edit, false),
        Some(Shortcut::Delete) if structural => delete_picked(tag, tree, state, edit),
        Some(Shortcut::Rename) if structural => rename_selected(tag, state),
        // Escape ends a copy or cut first, then clears the selection.
        Some(Shortcut::Deselect) if state.marked.is_some() => {
            state.marked = None;
            state.clipboard = None;
        }
        Some(Shortcut::Deselect) => state.clear_selection(),
        _ => {}
    }
}

/// Escape, with the pointer over the tasks (`over`) or after a click on
/// them, and nothing being typed: ends a copy or cut first, then selects
/// nothing. [`handle_keys`] takes it first when it runs.
fn escape_deselects(ui: &Ui, state: &mut ObjectivesViewState, over: bool) {
    if state.typing || ui.ctx().egui_wants_keyboard_input() || !(over || state.keyboard) {
        return;
    }
    if state.picked_tasks().is_empty() && state.marked.is_none() {
        return;
    }
    if !ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return;
    }
    if state.marked.is_some() {
        state.marked = None;
        state.clipboard = None;
    } else {
        state.clear_selection();
    }
}

/// Rename the one task selected, in place.
fn rename_selected(tag: &TagFile, state: &mut ObjectivesViewState) {
    let Some(task) = state.selected.filter(|_| state.picked_tasks().len() == 1) else { return };
    let name = obj::objective(tag, state.objective)
        .and_then(|objective| objective.field("tasks")?.as_block()?.element(task))
        .map(|element| string_id(&element, "name"))
        .unwrap_or_default();
    state.renaming = Some((state.objective, task, name, false));
}

/// What a task's right-click menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskAction {
    InsertAbove,
    InsertBelow,
    AddChild,
    Paste,
    PasteAbove,
    Cut,
    Copy,
    Duplicate,
    Delete,
    Rename,
    LinkAbove,
    OwnPriority,
    ExpandAll,
    CollapseAll,
}

/// Which way the menu's priority entries go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TiePick {
    /// Join each task's block to the one above it.
    LinkAbove,
    /// Split each task from both neighbours.
    Own,
}

/// The gaps between sibling blocks to toggle for the menu's priority
/// entries, by the task above each gap (what `ToggleTie` takes), in order and
/// each once. Each gap toggles alone, so they can be queued together.
fn tie_toggles(tree: &TaskTree, picked: &[usize], pick: TiePick) -> Vec<usize> {
    let mut seams = Vec::new();
    for &task in picked {
        let parent = tree.node(task).and_then(|n| n.parent);
        let list = tree.children(parent);
        let above = list.iter().position(|&t| t == task).and_then(|at| at.checked_sub(1)).map(|at| list[at]);
        let tied_above = above.and_then(|a| tree.tie_below(a)).is_some_and(|(_, tied)| tied);
        match pick {
            TiePick::LinkAbove => {
                if let Some(a) = above.filter(|_| !tied_above) {
                    seams.push(a);
                }
            }
            TiePick::Own => {
                if let Some(a) = above.filter(|_| tied_above) {
                    seams.push(a);
                }
                if tree.tie_below(task).is_some_and(|(_, tied)| tied) {
                    seams.push(task);
                }
            }
        }
    }
    seams.sort_unstable();
    seams.dedup();
    seams
}

/// A task's right-click menu, laid out as the Strings Editor's row menu:
/// inserting and pasting, then cut, copy, duplicate and delete, then the
/// task's own. It acts on the selection, which the right-click joined.
fn task_menu(ui: &mut Ui, state: &mut ObjectivesViewState, structural: bool, any_parents: bool, ties: [bool; 2]) {
    let count = state.picked_tasks().len();
    let one = count == 1;
    let mut pick = |action: TaskAction, ui: &mut Ui| {
        state.task_action = Some(action);
        ui.close();
    };
    // With tasks copied or cut (and still marked), the Insert entries put
    // those in, as the Strings table's row menu does.
    let held = if state.marked.is_some() { state.clipboard.as_ref().map_or(0, |copies| copies.0.len()) } else { 0 };
    if held > 0 {
        let kind = if state.marked.as_ref().is_some_and(|mark| mark.cut) { "Cut" } else { "Copied" };
        let tasks = if held == 1 { format!("{kind} Task") } else { format!("{held} {kind} Tasks") };
        if icon_text_button(ui, ButtonIcon::InsertRow, format!("Insert {tasks} Above"), structural).clicked() {
            pick(TaskAction::PasteAbove, ui);
        }
        if icon_text_button(ui, ButtonIcon::InsertRowBelow, format!("Insert {tasks} Below"), structural).clicked() {
            pick(TaskAction::Paste, ui);
        }
    } else {
        if icon_text_button(ui, ButtonIcon::InsertRow, "Insert Task Above", structural && one).clicked() {
            pick(TaskAction::InsertAbove, ui);
        }
        if icon_text_button(ui, ButtonIcon::InsertRowBelow, "Insert Task Below", structural && one).clicked() {
            pick(TaskAction::InsertBelow, ui);
        }
    }
    if icon_text_button(ui, ButtonIcon::Add, "Add Child Task", structural && one).clicked() {
        pick(TaskAction::AddChild, ui);
    }
    let copied = state.clipboard.as_ref().map_or(0, |copies| copies.0.len());
    let paste_label = match copied {
        0 | 1 => "Paste".to_owned(),
        n => format!("Paste {n} Tasks"),
    };
    if shortcut_menu_button(ui, &paste_label, Some(ButtonIcon::Paste), egui::Modifiers::COMMAND, egui::Key::V, structural && copied > 0)
        .on_disabled_hover_text(if structural { "Copy tasks first." } else { "This tag is read-only." })
        .on_hover_text("Below the selected task")
        .clicked()
    {
        pick(TaskAction::Paste, ui);
    }
    ui.separator();
    if shortcut_menu_button(ui, "Cut", Some(ButtonIcon::Cut), egui::Modifiers::COMMAND, egui::Key::X, structural && count > 0).clicked() {
        pick(TaskAction::Cut, ui);
    }
    if shortcut_menu_button(ui, "Copy", Some(ButtonIcon::Copy), egui::Modifiers::COMMAND, egui::Key::C, count > 0).clicked() {
        pick(TaskAction::Copy, ui);
    }
    if shortcut_menu_button(ui, "Duplicate", Some(ButtonIcon::Duplicate), egui::Modifiers::COMMAND, egui::Key::D, structural && count > 0)
        .clicked()
    {
        pick(TaskAction::Duplicate, ui);
    }
    if shortcut_menu_button(ui, "Delete", Some(ButtonIcon::Garbage), egui::Modifiers::NONE, egui::Key::Delete, structural && count > 0)
        .on_hover_text("And every task under it")
        .clicked()
    {
        pick(TaskAction::Delete, ui);
    }
    // The same chain icons as the gaps between the priority blocks; only
    // the entries that would change something. Both show for a task tied
    // to the one below it but not the one above.
    let [can_link, can_split] = ties;
    if can_link || can_split {
        ui.separator();
    }
    if can_link && icon_text_button(ui, ButtonIcon::Link, "Same Priority as Task Above", true).clicked() {
        pick(TaskAction::LinkAbove, ui);
    }
    if can_split && icon_text_button(ui, ButtonIcon::Unlink, "Own Priority", true).clicked() {
        pick(TaskAction::OwnPriority, ui);
    }
    ui.separator();
    if shortcut_menu_button(ui, "Rename", Some(ButtonIcon::Rename), egui::Modifiers::NONE, egui::Key::F2, structural && one).clicked() {
        pick(TaskAction::Rename, ui);
    }
    if any_parents {
        ui.separator();
        // Rows like the ones above, with Expand All's and Collapse All's
        // icons from elsewhere in the app.
        let row = |ui: &mut Ui, icon, label| ui.add(egui::Button::image_and_text(button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE), label));
        if row(ui, ButtonIcon::Opened, "Expand All").clicked() {
            pick(TaskAction::ExpandAll, ui);
        }
        if row(ui, ButtonIcon::Closed, "Collapse All").clicked() {
            pick(TaskAction::CollapseAll, ui);
        }
    }
}

/// Carry out what the task menu picked.
fn apply_task_action(tag: &TagFile, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let Some(action) = state.task_action.take() else { return };
    let o = state.objective;
    // Where the one selected task sits: its parent's list, and its place in it.
    let place = state.selected.map(|task| {
        let parent = tree.node(task).and_then(|node| node.parent);
        let at = tree.children(parent).iter().position(|&sibling| sibling == task).unwrap_or(0);
        (task, parent, at)
    });
    match action {
        TaskAction::InsertAbove | TaskAction::InsertBelow => {
            if let Some((_, parent, at)) = place {
                let at = if action == TaskAction::InsertBelow { at + 1 } else { at };
                queue(edit, o, ObjectiveEdit::AddTask { parent, at });
                state.select_only(tree.len());
            }
        }
        TaskAction::AddChild => {
            if let Some((task, ..)) = place {
                queue(edit, o, ObjectiveEdit::AddTask { parent: Some(task), at: usize::MAX });
                state.collapsed.remove(&task);
                state.select_only(tree.len());
            }
        }
        TaskAction::LinkAbove | TaskAction::OwnPriority => {
            let pick = if action == TaskAction::LinkAbove { TiePick::LinkAbove } else { TiePick::Own };
            for task in tie_toggles(tree, &state.picked_tasks(), pick) {
                queue(edit, o, ObjectiveEdit::ToggleTie { task });
            }
        }
        TaskAction::Paste => paste(tag, tree, state, edit, false),
        TaskAction::PasteAbove => paste(tag, tree, state, edit, true),
        TaskAction::Cut => copy_picked(tag, tree, state, edit, true),
        TaskAction::Copy => copy_picked(tag, tree, state, edit, false),
        TaskAction::Duplicate => add_or_duplicate(tree, state, edit),
        TaskAction::Delete => delete_picked(tag, tree, state, edit),
        TaskAction::Rename => rename_selected(tag, state),
        TaskAction::ExpandAll => state.collapsed.clear(),
        TaskAction::CollapseAll => {
            state.collapsed = (0..tree.len()).filter(|&task| !tree.children(Some(task)).is_empty()).collect();
        }
    }
}

/// The columns, in order: header, width, and what the header's tooltip says.
const COLUMNS: [(&str, f32, &str); COLUMN_COUNT] = [
    ("Task", 240.0, "Priority and name. Click the selected task's name (or double-click it) to rename it."),
    ("Flags", FLAGS_WIDTH, "L+ latch on, L- latch off, G gate, 1 single use, X disabled"),
    ("Conditions", 300.0, "The activation script: blue when edited and not compiled yet, red when it failed to compile"),
    ("Excl", 34.0, "Exclusive: the filter takes only the actors it names"),
    ("Filter", 130.0, "Which actors the task takes"),
    ("Attitude", 110.0, "How the task's actors behave (Style in Halo 3 and ODST)"),
    ("Min", NUMBER_WIDTH, "Capacity: the fewest actors the task wants"),
    ("Max", NUMBER_WIDTH, "Capacity: the most actors the task takes"),
    ("Bodies", NUMBER_WIDTH, "Max body count"),
    ("Life", NUMBER_WIDTH, "Lifetime count"),
    ("Min Str", NUMBER_WIDTH, "The task becomes inactive when its actors' strength falls below this"),
    ("Kungfu", NUMBER_WIDTH, "Kungfu count"),
    ("#fps", 52.0, "Firing points in the task's areas"),
];
const COLUMN_COUNT: usize = 13;
/// The Flags column's width: room for the most flags a task carries at
/// once (four, as latch on and latch off go one at a time), centred.
const FLAGS_WIDTH: f32 = 4.0 * FLAG_BADGE_SIZE + 3.0 * FLAG_BADGE_GAP + 16.0;
/// Every number column's width, Min through Kungfu: one size, so their
/// boxes match.
const NUMBER_WIDTH: f32 = 48.0;
const TASK_COLUMN: usize = 0;
const FLAGS_COLUMN: usize = 1;
const CONDITIONS_COLUMN: usize = 2;
const EXCLUSIVE_COLUMN: usize = 3;
const FILTER_COLUMN: usize = 4;
const ATTITUDE_COLUMN: usize = 5;
const MIN_COLUMN: usize = 6;
const MAX_COLUMN: usize = 7;
const BODIES_COLUMN: usize = 8;
const LIFE_COLUMN: usize = 9;
const STRENGTH_COLUMN: usize = 10;
const KUNGFU_COLUMN: usize = 11;
const FIRING_POINTS_COLUMN: usize = 12;
/// The space between two columns.
const COLUMN_GAP: f32 = 6.0;
/// The columns the page's header resizes, and how narrow and wide each goes.
const RESIZABLE_COLUMNS: [usize; 2] = [TASK_COLUMN, CONDITIONS_COLUMN];
const RESIZABLE_LIMITS: [(f32, f32); 2] = [(140.0, 600.0), (120.0, 900.0)];
/// How far in the task's fields draw their boxes from the Task card's body
/// (measured on the page), where the Conditions box above them starts too.
const FIELDS_INSET: f32 = 11.0;
/// The chain icon's box on a gap between two blocks, and the icon in it.
const TIE_CHIP: f32 = 20.0;
const TIE_GLYPH: f32 = 14.0;
/// How far either side of the line between two rows the pointer can be to
/// insert a task there, at most (the rows' inset, if less).
const INSERT_HOTSPOT: f32 = 3.0;
/// The insert line's circle, with its plus.
const INSERT_RADIUS: f32 = 6.0;

/// Whether the objective's tasks have a kungfu count (H3 has none).
fn has_kungfu(objective: &blam_tags::TagStruct<'_>) -> bool {
    objective
        .field("tasks")
        .and_then(|f| f.as_block())
        .and_then(|b| b.element(0))
        .is_none_or(|t| t.field("Kungfu count").is_some())
}

/// The task table's column widths for one frame: the full widths in the
/// page's own tab, narrower ones in the 3D view's floating window, where
/// Conditions gives up its width first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColumnLayout {
    widths: [f32; COLUMN_COUNT],
    /// Whether the kungfu column shows (H3 has none).
    kungfu: bool,
}

/// The floating window's narrower columns, by column: the task's name,
/// Filter and Attitude. Conditions runs between its least and its full
/// width, taking what the window leaves.
const COMPACT_WIDTHS: [(usize, f32); 3] = [(TASK_COLUMN, 190.0), (FILTER_COLUMN, 95.0), (ATTITUDE_COLUMN, 80.0)];
const COMPACT_CONDITIONS_MIN: f32 = 110.0;
/// The least the page narrows an undragged Conditions column to, fitting
/// the whole row in its room.
const CONDITIONS_FIT_MIN: f32 = 200.0;

impl ColumnLayout {
    /// Every column at its full width, as the page's tab shows them.
    fn full(kungfu: bool) -> Self {
        ColumnLayout { widths: COLUMNS.map(|(_, width, _)| width), kungfu }
    }

    /// The page's: full widths, the Task and Conditions columns as wide as
    /// they were dragged to.
    fn sized(kungfu: bool, widths: [Option<f32>; 2]) -> Self {
        let mut layout = Self::full(kungfu);
        for (column, width) in RESIZABLE_COLUMNS.into_iter().zip(widths) {
            if let Some(width) = width {
                layout.widths[column] = width;
            }
        }
        layout
    }

    /// Conditions' width when it hasn't been dragged: what lets the whole
    /// row fit `room`, from `CONDITIONS_FIT_MIN` up to its usual width.
    /// `None` once it has been dragged.
    fn fitted_conditions(kungfu: bool, widths: [Option<f32>; 2], room: f32) -> Option<f32> {
        if widths[1].is_some() {
            return None;
        }
        let layout = Self::sized(kungfu, widths);
        let usual = layout.widths[CONDITIONS_COLUMN];
        let others = layout.row_width() - usual;
        Some((room - others).clamp(CONDITIONS_FIT_MIN, usual))
    }

    /// The floating window's: narrower names and dropdowns, and Conditions
    /// as wide as `room` (the table's width) allows, between its least and
    /// its full width.
    fn compact(kungfu: bool, room: f32) -> Self {
        let mut layout = Self::full(kungfu);
        for (column, width) in COMPACT_WIDTHS {
            layout.widths[column] = width;
        }
        let full_conditions = layout.widths[CONDITIONS_COLUMN];
        layout.widths[CONDITIONS_COLUMN] = 0.0;
        let others = layout.row_width();
        layout.widths[CONDITIONS_COLUMN] = (room - others).clamp(COMPACT_CONDITIONS_MIN, full_conditions);
        layout
    }

    /// Each column's rectangle in a row whose left edge and height are
    /// `row`'s, inset top and bottom so the controls sit inside the row's
    /// box: the header and every task row are laid out from this alone, so
    /// their columns line up whatever a cell holds. `None` for the kungfu
    /// column when the game has none.
    fn rects(&self, row: egui::Rect) -> [Option<egui::Rect>; COLUMN_COUNT] {
        self.rects_inset(row, ROW_INSET)
    }

    /// As [`Self::rects`], `inset` from the row's top and bottom: a task
    /// row's density's.
    fn rects_inset(&self, row: egui::Rect, inset: f32) -> [Option<egui::Rect>; COLUMN_COUNT] {
        let mut left = row.left();
        let top = row.top() + inset;
        let height = (row.height() - 2.0 * inset).max(0.0);
        std::array::from_fn(|column| {
            if column == KUNGFU_COLUMN && !self.kungfu {
                return None;
            }
            let width = self.widths[column];
            let rect = egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(width, height));
            left += width + COLUMN_GAP;
            Some(rect)
        })
    }

    /// The width of a full row, its box's end padding included.
    fn row_width(&self) -> f32 {
        self.widths
            .iter()
            .enumerate()
            .filter(|(column, _)| self.kungfu || *column != KUNGFU_COLUMN)
            .map(|(_, width)| width + COLUMN_GAP)
            .sum::<f32>()
            - COLUMN_GAP
            + ROW_END_PAD
    }
}

/// A cell's own ui, laid out left to right and centred in its column, its
/// controls no taller than the cell (so they stay inside the row's box) and
/// clipped to it, so none spills into the next column.
fn cell_ui(ui: &mut Ui, rect: egui::Rect) -> Ui {
    let mut cell =
        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    cell.spacing_mut().interact_size.y = rect.height();
    cell.set_clip_rect(rect.intersect(ui.clip_rect()));
    cell
}

/// `cell` laid out from its middle: a lone count, centred under its header.
fn centered(mut cell: Ui) -> Ui {
    let rect = cell.max_rect();
    cell.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)))
}

/// The table's header, styled as the Strings Editor's: on its own band,
/// ruled underneath, with dividers to drag after the Task and Conditions
/// columns when `widths` is given (the page; the floating window fits its
/// columns to the room).
fn draw_header_row(ui: &mut Ui, columns: &ColumnLayout, widths: Option<&mut [Option<f32>; 2]>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(columns.row_width(), TABLE_HEADER_HEIGHT), Sense::hover());
    let band = rect.with_max_x(rect.right().max(ui.clip_rect().right()));
    ui.painter().add(table_header_background(band));
    let cells = columns.rects(rect);
    for (column, cell) in cells.into_iter().enumerate() {
        let Some(cell) = cell else { continue };
        // Aligned as each column's contents are (left, but the centred
        // Excl box and numbers); the task column's header over the names,
        // past the priority blocks.
        let (name, _, tip) = COLUMNS[column];
        let mut cell = cell_ui(ui, cell);
        if matches!(column, FLAGS_COLUMN | EXCLUSIVE_COLUMN | MIN_COLUMN..=FIRING_POINTS_COLUMN) {
            cell = centered(cell);
        }
        if column == TASK_COLUMN {
            cell.add_space(BAR_STEP + DISCLOSURE_WIDTH + cell.spacing().item_spacing.x);
        }
        cell.add(egui::Label::new(RichText::new(name).font(table_header_font(&cell)).strong()).selectable(false).sense(Sense::hover()))
            .on_hover_text(tip);
    }
    paint_table_header_rule(ui, band);
    let Some(widths) = widths else { return };
    for (slot, column) in RESIZABLE_COLUMNS.into_iter().enumerate() {
        let Some(cell) = cells[column] else { continue };
        let x = cell.right() + COLUMN_GAP * 0.5;
        let id = ui.make_persistent_id(("objective_column_resize", column));
        let response = table_header_resize_divider(ui, rect, x, id);
        if response.double_clicked() {
            widths[slot] = None;
        } else if response.dragged() {
            let (least, most) = RESIZABLE_LIMITS[slot];
            widths[slot] = Some((cell.width() + response.drag_delta().x).clamp(least, most));
        }
        response.on_hover_text("Drag to resize the column; double-click to undo the drag");
    }
}

/// Each task row in a box of its own, as Sapien draws them, in Baboon's
/// look: a panel (a gate's ruled underneath), from just right of the
/// task's own priority block (so a child's box sits indented under its
/// parent's) to the row's end. Every other row is banded, and its flags
/// shift its band's hue at the band's brightness: a disabled task's toward
/// red, and a task that latches on toward green (both, for a disabled one
/// that latches). Selected and hovered rows tint it over that colour, so
/// the flags still show through.
fn paint_row_box(ui: &Ui, rect: egui::Rect, depth: usize, look: RowLook) {
    let left = rect.left() + depth as f32 * BAR_STEP + BAR_WIDTH + 1.0;
    let boxed = egui::Rect::from_min_max(egui::pos2(left, rect.top()), rect.max);
    let visuals = ui.visuals();
    // The card's own colour on every other row, as a striped table's are;
    // spaced apart, on every row but a gate, which is darker.
    let band = if look.spaced && look.gate {
        crate::app::ui_kit::objective_gate_fill()
    } else if look.on_card_colour() {
        foundation_group_bg()
    } else {
        visuals.faint_bg_color
    };
    let corners = if look.spaced { SPACED_CORNERS } else { 0.0 };
    // Disabled moves the band's hue to red, never its brightness, so the
    // stripes read the same through it; the other flags show as badges.
    let base = if look.disabled {
        crate::app::ui_kit::tint_keeping_brightness(band, crate::app::ui_kit::invalid_value_fill(), DISABLED_TINT)
    } else {
        band
    };
    let over = if look.selected {
        Some(visuals.selection.bg_fill.gamma_multiply(0.35))
    } else if look.hovered {
        // Lighter over a spaced gate, which would otherwise rise to the
        // other rows' brightness and stop reading as a gate.
        let strength = if look.spaced && look.gate { GATE_HOVER } else { 0.6 };
        Some(visuals.widgets.hovered.weak_bg_fill.gamma_multiply(strength))
    } else {
        None
    };
    let painter = ui.painter();
    painter.rect_filled(boxed, corners, base);
    if let Some(over) = over {
        painter.rect_filled(boxed, corners, over);
    }
    // Rows meet edge to edge, told apart by their bands alone, as the
    // Strings Editor's are; a gate is ruled underneath, in the edge its
    // groups have, and a selected row is outlined all round.
    if look.gate && !look.spaced {
        painter.hline(boxed.x_range(), boxed.bottom() - 0.5, egui::Stroke::new(1.0, foundation_block_edge()));
    }
    if look.selected {
        painter.rect_stroke(boxed, corners, egui::Stroke::new(1.0, visuals.selection.bg_fill.gamma_multiply(0.8)), egui::StrokeKind::Inside);
    }
}

/// How a task's row box looks: its flags, and whether it is selected or
/// under the pointer.
#[derive(Clone, Copy, Debug, Default)]
struct RowLook {
    selected: bool,
    hovered: bool,
    disabled: bool,
    /// Every other row as drawn: the table's bands.
    banded: bool,
    /// A gate: ruled underneath, so the tasks it holds back read as its
    /// (darker instead, while spaced).
    gate: bool,
    /// The View menu's Spaced rows: each row apart, in the band's colour.
    spaced: bool,
}

impl RowLook {
    /// Whether the row is in the card's own colour, the table's background:
    /// every other row while banded, and none while spaced, where every row
    /// takes the other band's colour (a gate its darker one) so the gaps
    /// between them show.
    fn on_card_colour(self) -> bool {
        self.banded && !self.spaced
    }
}

/// How strongly the hover highlight lies over a spaced gate's darker row.
const GATE_HOVER: f32 = 0.25;
/// A spaced row's rounding.
const SPACED_CORNERS: f32 = 3.0;
/// How far a disabled task's row is taken toward red, at its band's
/// brightness.
const DISABLED_TINT: f32 = 0.5;


#[derive(Clone, Copy)]
struct RowContext<'a> {
    tree: &'a TaskTree,
    visible: &'a VisibleRows,
    /// This row's place in `visible.rows`.
    index: usize,
    objective: usize,
    task: usize,
    depth: usize,
    tasks_path: &'a str,
    structural: bool,
    columns: ColumnLayout,
    /// Drawn in the 3D view's floating window: narrower dropdowns.
    compact: bool,
    /// Drawn as the other band of its run of rows.
    banded: bool,
}

fn draw_task_row(
    ui: &mut Ui,
    task: &blam_tags::TagStruct<'_>,
    row: RowContext<'_>,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let RowContext { tree, objective, task: t, depth, tasks_path, structural, columns, compact, .. } = row;
    let task_path = format!("{tasks_path}[{t}]");
    let selected = state.is_picked(t);
    let has_children = !tree.children(Some(t)).is_empty();
    let script = script_state(task);
    let disabled = flag(task, "flags", "DISABLE");
    let renaming = state.renaming.as_ref().is_some_and(|(ro, rt, ..)| (*ro, *rt) == (objective, t));

    // The whole row is the handle: a press anywhere on it that isn't on one
    // of its controls selects the task, and a drag from there moves it. The
    // controls, added after, take their own clicks.
    let sense = if edit.editable { Sense::click_and_drag() } else { Sense::click() };
    let density = edit.task_density;
    let (rect, row_response) = ui.allocate_exact_size(egui::vec2(columns.row_width(), task_row_height(density)), sense);
    let look = RowLook {
        selected,
        hovered: row_response.hovered() && !row_response.dragged(),
        disabled,
        banded: row.banded,
        gate: flag(task, "flags", "gate"),
        spaced: edit.task_rows_spaced,
    };
    // Out to where the header's band ends, past the last column.
    let band = rect.with_max_x(rect.right().max(ui.clip_rect().right()));
    paint_row_box(ui, band, depth, look);
    let cells = columns.rects_inset(rect, density.inset());
    let task_cell = cells[TASK_COLUMN].expect("the task column always shows");
    state.rows_bottom = state.rows_bottom.max(rect.bottom());
    #[cfg(test)]
    state.rows.push((t, rect, task_cell));

    if !renaming {
        // Renaming is for the one task selected alone.
        let was_selected = state.selected == Some(t) && state.picked_tasks().len() <= 1;
        let pressed_here =
            ui.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| rect.contains(p)));
        if pressed_here {
            state.press_on_selected = was_selected;
        }
        // The modifiers held now, or with the button events this frame: a
        // quick Ctrl+click can press and let go of Ctrl within one frame.
        let modifiers = ui.input(|i| {
            i.events.iter().fold(i.modifiers, |held, event| match event {
                egui::Event::PointerButton { modifiers, .. } => held | *modifiers,
                _ => held,
            })
        });
        let extend = modifiers.command || modifiers.shift;
        // egui gives a row clicks a few points past its edges; one in the
        // gap between rows is a click on blank space, which selects nothing.
        let in_gap = row_response.clicked() && row_response.interact_pointer_pos().is_some_and(|p| !band.contains(p));
        if in_gap {
            state.clear_selection();
            state.keyboard = true;
        } else if row_response.clicked() && modifiers.shift {
            // A run of rows from the anchor to this one, as drawn; with
            // Ctrl too, added to what is selected.
            let anchor = state.anchor.unwrap_or(t);
            let rows = &row.visible.rows;
            let from = rows.iter().position(|&(task, _)| task == anchor).unwrap_or(row.index);
            let (low, high) = (from.min(row.index), from.max(row.index));
            if !modifiers.command {
                state.picked.clear();
            }
            state.picked.extend(rows[low..=high].iter().map(|&(task, _)| task));
            if state.selected != Some(t) {
                state.script_draft = None;
            }
            state.selected = Some(t);
            state.keyboard = true;
        } else if row_response.clicked() && modifiers.command {
            // Ctrl+click: in or out of the selection.
            if let Some(focus) = state.selected {
                state.picked.insert(focus);
            }
            if state.picked.remove(&t) {
                if state.selected == Some(t) {
                    state.selected = state.picked.iter().min().copied();
                    state.script_draft = None;
                }
            } else {
                state.picked.insert(t);
                state.selected = Some(t);
                state.script_draft = None;
            }
            state.anchor = Some(t);
            state.keyboard = true;
        } else if row_response.clicked() || (row_response.drag_started() && !state.is_picked(t)) {
            // A drag from a selected row keeps the selection: it moves it all.
            state.select_only(t);
            state.keyboard = true;
        } else if row_response.drag_started() {
            state.keyboard = true;
        }
        // Click the selected task's name (or double-click it) to rename it.
        let on_name = row_response.interact_pointer_pos().is_some_and(|p| task_cell.contains(p));
        if edit.editable
            && on_name
            && !extend
            && (row_response.double_clicked() || (row_response.clicked() && state.press_on_selected))
        {
            state.renaming = Some((objective, t, string_id(task, "name"), false));
        }
        if edit.editable {
            row_response.dnd_set_drag_payload(TaskDrag { document: state.document, objective, task: t });
            // Only once a drag has begun: hovering a row keeps the arrow.
            if row_response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        }
    }
    if row_response.secondary_clicked() && !state.is_picked(t) {
        state.select_only(t);
    }
    let any_parents = row.visible.rows.iter().any(|&(task, _)| !tree.children(Some(task)).is_empty());
    crate::app::ui_kit::context_menu(&row_response, |ui| {
        let picked = state.picked_tasks();
        let can = |pick| edit.editable && !tie_toggles(tree, &picked, pick).is_empty();
        let ties = [can(TiePick::LinkAbove), can(TiePick::Own)];
        task_menu(ui, state, structural, any_parents, ties);
    });
    let priority = tree.node(t).map_or(0, |n| n.priority);
    let (level, levels) = tree.priority_level(t).unwrap_or((0, 1));
    // No tooltip on the row itself: it would cover the rows below while the
    // pointer works on them. The hint line above the table says how.
    let priority_tip = format!("Priority {priority}: level {} of {levels} among its siblings", level + 1);

    // Task: priority blocks (painted below), disclosure, priority, name.
    {
        let mut cell = cell_ui(ui, task_cell);
        cell.add_space((depth + 1) as f32 * BAR_STEP);
        // The left pane's small chevron, in a column every row keeps.
        let (disclosure, toggle) = cell.allocate_exact_size(
            egui::vec2(DISCLOSURE_WIDTH, CONTROL_HEIGHT),
            if has_children { Sense::click() } else { Sense::hover() },
        );
        if has_children {
            let open = !state.collapsed.contains(&t);
            crate::app::ui_kit::button_icons::paint_disclosure_chevron(&cell, disclosure.center(), if open { 1.0 } else { 0.0 });
            if toggle.on_hover_text("Show or hide its children").clicked() {
                if open {
                    state.collapsed.insert(t);
                } else {
                    state.collapsed.remove(&t);
                }
            }
        }
        // The priority in a column as wide as three digits, right-aligned,
        // so 99 and 100 end in one place and the names after them line up.
        // Hidden from the View menu, the column goes and the name says it.
        let show_priority = edit.task_show_priority;
        if show_priority {
            let font = egui::TextStyle::Small.resolve(cell.style());
            let digits = cell.fonts_mut(|fonts| fonts.layout_no_wrap("000".to_owned(), font.clone(), subtle_dark()).size().x);
            let (number, number_hover) = cell.allocate_exact_size(egui::vec2(digits, CONTROL_HEIGHT), Sense::hover());
            cell.painter().text(number.right_center(), egui::Align2::RIGHT_CENTER, priority.to_string(), font, subtle_dark());
            number_hover.on_hover_text(&priority_tip);
            // Twice the usual gap before the name.
            cell.add_space(cell.spacing().item_spacing.x);
        }
        if renaming {
            rename_box(&mut cell, task, &task_path, state, edit);
        } else {
            let failed = matches!(script, Some((_, ScriptState::Error)));
            let color = if disabled || failed { error_text() } else { text_dark() };
            let text = RichText::new(string_id(task, "name")).color(color);
            let text = if selected { text.strong() } else { text };
            let name = cell.add(egui::Label::new(text).truncate().selectable(false).sense(Sense::hover()));
            if !show_priority {
                name.on_hover_text(priority_tip);
            }
        }
    }

    // Flags: a badge for each, centred.
    if let Some(r) = cells[FLAGS_COLUMN] {
        draw_flag_badges(ui, r, task, edit.widget_id(("objective_flag_badges", objective, t)));
    }

    // Conditions: the activation script, coloured as Sapien colours it.
    if let Some(r) = cells[CONDITIONS_COLUMN] {
        let (source, color, tip) = match &script {
            Some((source, ScriptState::Compiled)) => (source.as_str(), text_dark(), "Compiled"),
            Some((source, ScriptState::Edited)) => {
                (source.as_str(), foundation_blue(), "Edited: Sapien compiles it when saving as a new file, Tool when building the map")
            }
            Some((source, ScriptState::Error)) => (source.as_str(), error_text(), "Failed to compile"),
            None => ("", subtle_dark(), "No activation script"),
        };
        let mut cell = cell_ui(ui, r);
        cell.add(egui::Label::new(RichText::new(source).color(color)).truncate().selectable(false).sense(Sense::hover()))
            .on_hover_text(if source.is_empty() { tip.to_owned() } else { format!("{source}\n\n{tip}") });
    }

    // Exclusive (a filter flag), then the filter.
    if let Some(r) = cells[EXCLUSIVE_COLUMN] {
        // A cell the box's own width, in the column's middle.
        let boxed = egui::Rect::from_center_size(r.center(), egui::vec2(ui.spacing().icon_width, r.height()));
        let mut cell = cell_ui(ui, boxed);
        // Cut to the column, not the box: its edges and hover reach past it.
        cell.set_clip_rect(r.intersect(ui.clip_rect()));
        let exclusive = flag(task, "filter flags", "exclusive");
        let mut checked = exclusive;
        if cell
            .add_enabled(edit.editable, crate::app::ui_kit::ThemedCheckbox::without_text(&mut checked))
            .on_hover_text(COLUMNS[EXCLUSIVE_COLUMN].2)
            .changed()
            && let Some(path) = child_path(task, &task_path, "filter flags")
        {
            let value = int(task, "filter flags").unwrap_or(0);
            let value = if checked { value | 1 } else { value & !1 };
            edit.ops.pending.push(PendingFieldEdit { path, input: value.to_string() });
        }
    }
    if let Some(r) = cells[FILTER_COLUMN] {
        enum_cell(&mut cell_ui(ui, r), task, &task_path, "filter", r.width(), compact, edit, ("filter", t));
    }
    // Attitude (Reach, H4) or style (H3, ODST).
    if let Some(r) = cells[ATTITUDE_COLUMN] {
        let attitude = if task.field("attitude").is_some() { "attitude" } else { "style" };
        enum_cell(&mut cell_ui(ui, r), task, &task_path, attitude, r.width(), compact, edit, ("attitude", t));
    }

    // Capacity.
    if let (Some(min), Some(max)) = (cells[MIN_COLUMN], cells[MAX_COLUMN])
        && let Some(TagFieldData::ShortIntegerBounds(bounds)) = task.field("capacity").and_then(|f| f.value())
    {
        let (mut lower, mut upper) = (bounds.lower, bounds.upper);
        let changed_lower = number_cell(&mut cell_ui(ui, min), &mut lower, min.width(), edit.editable);
        let changed_upper = number_cell(&mut cell_ui(ui, max), &mut upper, max.width(), edit.editable);
        if (changed_lower || changed_upper)
            && let Some(path) = child_path(task, &task_path, "capacity")
        {
            edit.ops.pending.push(PendingFieldEdit { path, input: format!("{lower}..{upper}") });
        }
    }
    if let Some(r) = cells[BODIES_COLUMN] {
        short_cell(&mut cell_ui(ui, r), task, &task_path, "max body count", r.width(), edit);
    }
    if let Some(r) = cells[LIFE_COLUMN] {
        short_cell(&mut cell_ui(ui, r), task, &task_path, "lifetime count", r.width(), edit);
    }
    if let Some(r) = cells[STRENGTH_COLUMN]
        && let Some(mut strength) = task.read_real("min strength")
    {
        let mut cell = cell_ui(ui, r);
        let changed = cell
            .add_enabled_ui(edit.editable, |ui| {
                ui.add_sized(
                    [r.width(), CONTROL_HEIGHT],
                    egui::DragValue::new(&mut strength).range(0.0..=1.0).speed(0.01).fixed_decimals(2),
                )
            })
            .inner
            .on_hover_text("The task becomes inactive when its actors' strength falls below this")
            .changed();
        if changed && let Some(path) = child_path(task, &task_path, "min strength") {
            edit.ops.pending.push(PendingFieldEdit { path, input: strength.to_string() });
        }
    }
    if let Some(r) = cells[KUNGFU_COLUMN] {
        short_cell(&mut cell_ui(ui, r), task, &task_path, "Kungfu count", r.width(), edit);
    }
    if let Some(r) = cells[FIRING_POINTS_COLUMN] {
        centered(cell_ui(ui, r))
            .add(egui::Label::new(state.firing_points.of_task(task).to_string()).selectable(false).sense(Sense::hover()))
            .on_hover_text("Firing points in the task's areas");
    }

    paint_priority_blocks(ui, rect, row, edit, &mut state.seams, &mut state.spans);
    if state.marked.as_ref().is_some_and(|mark| mark.objective == objective && mark.tasks.contains(&t)) {
        state.mark_rects.push(rect);
    }
    if structural {
        handle_drop(ui, rect, tree, objective, t, depth, state, edit);
        if edit.editable {
            find_insert_spots(rect, ui.spacing().item_spacing.y, row, state);
        }
    }
}

/// A line between two rows that inserts a new task there. Each of
/// `levels` (innermost first; more than one where groups end) is a place
/// the task can go, `(left, parent, at)`: into `parent`'s list at `at`, the
/// line drawn from `left`. The pointer's left-right place picks one, by
/// where the row above starts its name (`name_left`).
#[derive(Clone, Debug)]
struct InsertSpot {
    y: f32,
    right: f32,
    name_left: f32,
    levels: Vec<(f32, Option<usize>, usize)>,
}

/// The insert lines around a row: below it, and above it when it is the
/// first. Below a parent whose children show, the line is the top of its
/// child list, as a drop there is.
fn find_insert_spots(rect: egui::Rect, gap: f32, row: RowContext<'_>, state: &mut ObjectivesViewState) {
    let RowContext { tree, index, task, depth, .. } = row;
    let parent = tree.node(task).and_then(|n| n.parent);
    let place = tree.children(parent).iter().position(|&t| t == task).unwrap_or(0);
    let left = |at_depth: usize| rect.left() + (at_depth + 1) as f32 * BAR_STEP;
    let spot = |y, levels| InsertSpot { y, right: rect.right(), name_left: name_left(rect, depth), levels };
    if index == 0 {
        state.insert_spots.push(spot(rect.top() - gap / 2.0, vec![(left(depth), parent, place)]));
    }
    let open_children = !tree.children(Some(task)).is_empty() && !state.collapsed.contains(&task);
    let levels = if open_children {
        vec![(left(depth + 1), Some(task), 0)]
    } else {
        // After the row, or after each group it ends.
        group_ends(tree, task)
            .into_iter()
            .enumerate()
            .map(|(out, end)| {
                let parent = tree.node(end).and_then(|n| n.parent);
                let place = tree.children(parent).iter().position(|&t| t == end).unwrap_or(0);
                (left(depth - out), parent, place + 1)
            })
            .collect()
    };
    state.insert_spots.push(spot(rect.bottom() + gap / 2.0, levels));
}

/// The insert lines between rows: hovered, a green line with a plus where
/// the task would land, in the drop line's place; clicked, a new task
/// there, selected.
fn draw_insert_spots(ui: &Ui, objective: usize, tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    // Within the rows' insets, clear of their controls, from the outermost
    // level's start.
    let half = edit.task_density.inset().clamp(2.0, INSERT_HOTSPOT);
    let hotspot = |spot: &InsertSpot| {
        // Where a gap takes more than one level, out to the outermost's
        // block, for the pointer to pick it there.
        let reach = if spot.levels.len() > 1 { BAR_STEP } else { INSERT_RADIUS };
        let left = spot.levels.last().map_or(spot.right, |level| level.0);
        egui::Rect::from_min_max(egui::pos2(left - reach, spot.y - half), egui::pos2(spot.right, spot.y + half))
    };
    // Only with Alt (Option on a Mac) held, so the gaps between rows are
    // otherwise just space to click away from the selection; and not while a
    // task is being dragged, when the drop line has the gap.
    if egui::DragAndDrop::has_any_payload(ui.ctx()) {
        state.insert_spots.clear();
        return;
    }
    if !ui.input(|i| i.modifiers.alt) {
        // Over a gap, the hint line says how.
        let pointer = ui.ctx().pointer_hover_pos().filter(|&p| ui.clip_rect().contains(p));
        if pointer.is_some_and(|p| state.insert_spots.iter().any(|spot| hotspot(spot).contains(p))) {
            state.hint_next = Some(if cfg!(target_os = "macos") {
                "Hold Option and click to insert a task here"
            } else {
                "Hold Alt and click to insert a task here"
            });
        }
        state.insert_spots.clear();
        return;
    }
    for (n, spot) in std::mem::take(&mut state.insert_spots).into_iter().enumerate() {
        let hotspot = hotspot(&spot);
        let id = edit.widget_id(("objective_insert", objective, n));
        let response = ui.interact(hotspot, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let x = response.hover_pos().or(response.interact_pointer_pos()).map_or(spot.right, |p| p.x);
        let Some(&(left, parent, at)) = spot.levels.get(picked_level(spot.levels.len(), x, spot.name_left)) else { continue };
        let (y, right) = (spot.y, spot.right);
        if response.hovered() {
            state.hint_next = Some(if spot.levels.len() > 1 {
                "Click to insert a new task here; move left or right to pick its level"
            } else {
                "Click to insert a new task here"
            });
            let color = crate::app::ui_kit::good_news();
            let painter = ui.painter();
            painter.hline(left..=right, y, egui::Stroke::new(2.0, color));
            let center = egui::pos2(left, y);
            painter.circle_filled(center, INSERT_RADIUS, color);
            let plus = egui::Stroke::new(1.5, ui.visuals().panel_fill);
            let arm = INSERT_RADIUS - 2.5;
            painter.hline(center.x - arm..=center.x + arm, center.y, plus);
            painter.vline(center.x, center.y - arm..=center.y + arm, plus);
        }
        if response.clicked() {
            queue(edit, objective, ObjectiveEdit::AddTask { parent, at });
            state.select_only(tree.len());
        }
    }
}


/// Sapien's priority blocks beside one row: a column per depth, each showing
/// the priority level of the row's ancestor at that depth (the row itself in
/// the last column). A level's block runs unbroken across every task in it,
/// and their children's rows; it breaks where the next level starts.
///
/// Where a task's block meets its next sibling's (below the task's last
/// row), the gap can be clicked: it splits a shared block in two there, or
/// joins two blocks into one. Hovering it shows what a click would do.
fn paint_priority_blocks(
    ui: &Ui,
    rect: egui::Rect,
    row: RowContext<'_>,
    edit: &FieldEditContext<'_>,
    seams: &mut Vec<TieSeam>,
    spans: &mut HashMap<usize, egui::Rect>,
) {
    let RowContext { tree, visible, index, task, depth, .. } = row;
    // The row's ancestors, top first, then the row itself.
    let mut chain = vec![task];
    let mut at = tree.node(task).and_then(|n| n.parent);
    while let Some(parent) = at {
        chain.push(parent);
        at = tree.node(parent).and_then(|n| n.parent);
    }
    chain.reverse();
    let gap = ui.spacing().item_spacing.y;
    for (column, &owner) in chain.iter().enumerate().take(depth + 1) {
        let Some((level, _)) = tree.priority_level(owner) else { continue };
        let siblings = tree.children(tree.node(owner).and_then(|n| n.parent));
        let place = siblings.iter().position(|&s| s == owner).unwrap_or(0);
        let same_level = |other: Option<&usize>| other.is_some_and(|&s| tree.priority_level(s).map(|l| l.0) == Some(level));
        // The block starts on its task's own row unless the sibling above is
        // in the same level, and ends on the last row of its subtree unless
        // the sibling below is.
        let starts = owner == task && !same_level(place.checked_sub(1).and_then(|i| siblings.get(i)));
        let last_row = visible.last_row.get(&owner) == Some(&index);
        let ends = last_row && !same_level(siblings.get(place + 1));
        let left = rect.left() + column as f32 * BAR_STEP + 1.0;
        let top = if starts { rect.top() + 1.0 } else { rect.top() - gap / 2.0 };
        let bottom = if ends { rect.bottom() - 1.0 } else { rect.bottom() + gap / 2.0 };
        let color = bar_color(column, level);
        let block = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(left + BAR_WIDTH, bottom));
        ui.painter().rect_filled(block, 0.0, color);
        // The task's own piece: its row down through its children's.
        let own_top = if owner == task { rect.top() } else { top };
        let own_bottom = if last_row { rect.bottom() } else { bottom };
        let piece = egui::Rect::from_x_y_ranges(block.x_range(), own_top.max(top)..=own_bottom.min(bottom));
        spans.entry(owner).and_modify(|span| *span = span.union(piece)).or_insert(piece);

        // The gap below this task's subtree, where its next sibling's block
        // starts.
        if !last_row || !edit.editable {
            continue;
        }
        let Some((below, tied)) = tree.tie_below(owner) else { continue };
        seams.push(TieSeam { owner, below, tied, left, seam: rect.bottom() + gap / 2.0 });
    }
}

/// A gap between two sibling tasks' priority blocks: a click splits their
/// shared block there, or joins their two blocks into one.
#[derive(Clone, Copy, Debug)]
struct TieSeam {
    owner: usize,
    /// The sibling below the gap.
    below: usize,
    tied: bool,
    left: f32,
    seam: f32,
}

/// The gaps between priority blocks, over the rows on either side of them:
/// a chain icon shows on a gap only while the pointer is on it, as what a
/// click would make the two tasks (joined, or broken apart), matching the
/// menu's entries.
fn draw_tie_seams(ui: &Ui, objective: usize, table_left: f32, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    // Not while a task is being dragged, nor with Alt held: the gap is then
    // a drop target, or an insert line whose level the pointer picks there.
    if egui::DragAndDrop::has_any_payload(ui.ctx()) || ui.input(|i| i.modifiers.alt) {
        state.seams.clear();
        state.spans.clear();
        return;
    }
    let spans = std::mem::take(&mut state.spans);
    for TieSeam { owner, below, tied, left, seam } in std::mem::take(&mut state.seams) {
        // Centred on its block. Scrolled sideways past the table's edge, the
        // block is out of sight, and so is its chip.
        let center = egui::pos2(left + BAR_WIDTH / 2.0, seam);
        if center.x < table_left {
            continue;
        }
        let chip = egui::Rect::from_center_size(center, egui::vec2(TIE_CHIP, TIE_CHIP));
        let id = edit.widget_id(("objective_tie", objective, owner));
        // Explained in the footer, not in a tooltip, which would sit over
        // the rows it is about.
        let response = ui.interact(chip, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            queue(edit, objective, ObjectiveEdit::ToggleTie { task: owner });
        }
        if !response.hovered() {
            continue;
        }
        state.hint_next = Some(if tied {
            "Click to give these two tasks separate priorities (Own Priority)"
        } else {
            "Click to give these two tasks the same priority (Same Priority as Task Above)"
        });
        let visuals = ui.visuals();
        let painter = ui.painter();
        // Styled as any button is when hovered, and the two tasks' stripes
        // it joins or splits outlined.
        let look = &visuals.widgets.hovered;
        for span in [owner, below].iter().filter_map(|task| spans.get(task)) {
            painter.rect_stroke(*span, 0.0, egui::Stroke::new(1.0, crate::app::ui_kit::priority_stripe_outline()), egui::StrokeKind::Inside);
        }
        // The hover colour can be see-through: lay it on the panel's own
        // colour so the bars under the chip never show through.
        painter.rect_filled(chip, look.corner_radius, visuals.panel_fill);
        painter.rect(chip, look.corner_radius, look.weak_bg_fill, look.bg_stroke, egui::StrokeKind::Inside);
        let icon = if tied { ButtonIcon::Unlink } else { ButtonIcon::Link };
        let glyph = egui::Rect::from_center_size(center, egui::vec2(TIE_GLYPH, TIE_GLYPH));
        crate::app::ui_kit::paint_button_icon_at(ui, icon, glyph, text_dark());
    }
}

/// The text box a task's name is edited in, in its row. Enter or clicking
/// away saves it; Escape cancels.
fn rename_box(
    ui: &mut Ui,
    task: &blam_tags::TagStruct<'_>,
    task_path: &str,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) -> egui::Response {
    let Some((_, _, text, focused)) = state.renaming.as_mut() else {
        return ui.label("");
    };
    let response = ui.add(crate::app::ui_kit::singleline_text_edit(text).desired_width(ui.available_width()).min_size(egui::vec2(0.0, CONTROL_HEIGHT)).vertical_align(egui::Align::Center));
    if !*focused {
        response.request_focus();
        *focused = true;
    }
    if response.lost_focus() {
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let new_name = text.trim().to_owned();
        if !cancelled
            && !new_name.is_empty()
            && new_name != string_id(task, "name")
            && let Some(path) = child_path(task, task_path, "name")
        {
            edit.ops.pending.push(PendingFieldEdit { path, input: new_name });
        }
        state.renaming = None;
    }
    response
}

/// A dragged task over this row: show where it would land, and queue the
/// move when it is let go. Dropped between two rows, it takes a priority
/// level of its own there; dropped onto a row, it becomes that task's last
/// child, also in a level of its own. Clicking the gap between two blocks
/// afterwards ties it with a neighbour.
#[allow(clippy::too_many_arguments)]
fn handle_drop(
    ui: &Ui,
    rect: egui::Rect,
    tree: &TaskTree,
    objective: usize,
    target: usize,
    depth: usize,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let Some(drag) = egui::DragAndDrop::payload::<TaskDrag>(ui.ctx()) else { return };
    let Some(pointer) = ui.ctx().pointer_interact_pos() else { return };
    // The gap between rows counts as the edge of the row above it.
    let reach = rect.with_max_y(rect.bottom() + ui.spacing().item_spacing.y);
    if drag.document != state.document || drag.objective != objective || !reach.contains(pointer) || !ui.clip_rect().contains(pointer) {
        return;
    }
    // Every selected task when the dragged one is among them; not into
    // any of them or anything under them.
    let moving = moving_tasks(tree, &state.picked_tasks(), drag.task);
    let fraction = (pointer.y - rect.top()) / rect.height().max(1.0);
    let spot = if fraction < 0.3 {
        DropSpot::Before
    } else if fraction > 0.7 {
        DropSpot::After
    } else {
        DropSpot::Onto
    };
    let open_children = !tree.children(Some(target)).is_empty() && !state.collapsed.contains(&target);
    // Below the last of a group's rows, the pointer's left-right place
    // picks the level: after the row itself, or after a group it ends.
    let (target, depth) = if spot == DropSpot::After && !open_children {
        let ends = group_ends(tree, target);
        let out = picked_level(ends.len(), pointer.x, name_left(rect, depth));
        if ends.len() > 1 {
            state.hint_next = Some("Move left or right to pick the level it lands on");
        }
        (ends[out], depth - out)
    } else {
        (target, depth)
    };
    if moving.iter().any(|&t| tree.is_within(target, t)) {
        return;
    }
    let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
    // A line between rows starts at the depth the task would land at, with a
    // dot there, so the end of a child list and the next task further out
    // look different.
    let marker = &mut state.drop_marker;
    let mut line = |y: f32, at_depth: usize| {
        let left = rect.left() + (at_depth + 1) as f32 * BAR_STEP;
        marker.push(egui::Shape::circle_filled(egui::pos2(left, y), 3.5, stroke.color));
        marker.push(egui::Shape::hline(left..=rect.right(), y, stroke));
    };
    match spot {
        DropSpot::Before => line(rect.top() - ui.spacing().item_spacing.y / 2.0, depth),
        DropSpot::After if open_children => line(rect.bottom() + ui.spacing().item_spacing.y / 2.0, depth + 1),
        DropSpot::After => line(rect.bottom() + ui.spacing().item_spacing.y / 2.0, depth),
        DropSpot::Onto => marker.push(egui::Shape::rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside)),
    }
    if !ui.input(|i| i.pointer.any_released()) {
        return;
    }
    if egui::DragAndDrop::take_payload::<TaskDrag>(ui.ctx()).is_none() {
        return;
    }
    let Some(edits) = plan_drop(tree, &moving, target, spot, open_children) else { return };
    if spot == DropSpot::Onto {
        state.collapsed.remove(&target);
    }
    for op in edits {
        queue(edit, objective, op);
    }
    // Moving numbers no task afresh: what moved stays selected.
    state.select_all_of(moving);
}

#[allow(clippy::too_many_arguments)]
fn enum_cell(
    ui: &mut Ui,
    holder: &blam_tags::TagStruct<'_>,
    prefix: &str,
    field: &str,
    width: f32,
    compact: bool,
    edit: &mut FieldEditContext<'_>,
    salt: (&str, usize),
) {
    let options = enum_options(holder, field);
    let Some(current) = int(holder, field) else {
        ui.add_space(width);
        return;
    };
    let shown = options.get(current as usize).cloned().unwrap_or_else(|| current.to_string());
    if !edit.editable {
        ui.add_sized([width, CONTROL_HEIGHT], egui::Label::new(shown).truncate());
        return;
    }
    let mut next = current;
    // The number boxes' translucent fill, so the row's band and tint show
    // through as they do beside it.
    let widgets = &mut ui.visuals_mut().widgets;
    for look in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        look.bg_fill = look.weak_bg_fill;
    }
    let combo = crate::app::ui_kit::ValueComboBox::from_id_salt((edit.tag_key, salt)).selected_text(shown).width(width);
    // A narrowed dropdown cuts its value short; its list keeps room for the
    // options' names.
    let combo = if compact { combo.truncate().min_popup_width(COMPACT_POPUP_WIDTH) } else { combo };
    combo
        .show_ui(ui, |ui| {
            for (index, name) in options.iter().enumerate() {
                ui.selectable_value(&mut next, index as i64, name.as_str());
            }
        });
    if next != current
        && let Some(path) = child_path(holder, prefix, field)
    {
        edit.ops.pending.push(PendingFieldEdit { path, input: next.to_string() });
    }
}

fn number_cell(ui: &mut Ui, value: &mut i16, width: f32, editable: bool) -> bool {
    ui.add_enabled_ui(editable, |ui| {
        ui.add_sized([width, CONTROL_HEIGHT], egui::DragValue::new(value).speed(0.1)).changed()
    })
    .inner
}

fn short_cell(
    ui: &mut Ui,
    holder: &blam_tags::TagStruct<'_>,
    prefix: &str,
    field: &str,
    width: f32,
    edit: &mut FieldEditContext<'_>,
) {
    let Some(current) = int(holder, field) else {
        ui.add_space(width);
        return;
    };
    let mut value = current as i16;
    if number_cell(ui, &mut value, width, edit.editable)
        && let Some(path) = child_path(holder, prefix, field)
    {
        edit.ops.pending.push(PendingFieldEdit { path, input: value.to_string() });
    }
}

/// The Conditions box: one row, however long the script, showing its first
/// line and an ellipsis when there is more. The popped-out editor is where
/// the whole script is read and edited. Returns the box and, when it was
/// clicked, the character of `text` the click was on, where the editor's
/// cursor starts: past the end of what is shown, or on the ellipsis, is the
/// end of the script.
fn conditions_box(ui: &mut Ui, text: &str, editable: bool, open: bool) -> (egui::Response, Option<usize>) {
    let height = ui.spacing().interact_size.y;
    let sense = if editable { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), sense);
    let response = response.on_hover_cursor(if editable { egui::CursorIcon::Text } else { egui::CursorIcon::Default });
    let margin = egui::vec2(4.0, (height - ui.text_style_height(&egui::TextStyle::Monospace)) * 0.5);
    let inner = rect.shrink2(margin);
    let first_line = text.lines().next().unwrap_or("");
    let more_lines = text.trim_end().contains('\n');
    let mut job = egui::text::LayoutJob::simple_singleline(
        first_line.to_owned(),
        egui::TextStyle::Monospace.resolve(ui.style()),
        ui.visuals().text_color(),
    );
    job.wrap = egui::text::TextWrapping { max_width: inner.width(), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let mut galley = ui.fonts_mut(|f| f.layout_job(job.clone()));
    let cut = galley.elided;
    if more_lines && !cut {
        // The whole first line fits: say there is more after it.
        job.text.push_str(" …");
        if let Some(section) = job.sections.last_mut() {
            section.byte_range.end = egui::text::ByteIndex(job.text.len());
        }
        galley = ui.fonts_mut(|f| f.layout_job(job));
    }
    // Drawn as any of Baboon's text boxes is, focused while its editor is out.
    let look = crate::app::ui_kit::input_appearance(ui, crate::app::ui_kit::InputState::Normal, !editable, open);
    let painter = ui.painter_at(rect);
    painter.rect(rect, look.corners, look.fill, look.stroke, egui::StrokeKind::Inside);
    painter.galley(inner.left_top(), galley.clone(), ui.visuals().text_color());
    let clicked_at = response.clicked().then(|| response.interact_pointer_pos()).flatten().map(|pos| {
        // The characters of the first line that are showing, the ellipsis
        // not among them.
        let shown = if cut { galley.text().chars().count().saturating_sub(1) } else { first_line.chars().count() };
        let at = galley.cursor_from_pos(pos - inner.left_top()).index.0;
        if at >= shown { text.chars().count() } else { at }
    });
    (response, clicked_at)
}

/// Save the Conditions draft to the task it was typed for, if it differs
/// from the task's script.
fn keep_script_draft(tag: &TagFile, state: &ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let Some((objective, task, draft)) = state.script_draft.as_ref() else { return };
    let stored = obj::activation_script(tag, *objective, *task).map(|(source, _)| source).unwrap_or_default();
    if *draft != stored {
        queue(edit, *objective, ObjectiveEdit::SetActivationScript { task: *task, source: draft.clone() });
    }
}

/// The selected task: its activation script, edited as Sapien's objective
/// window edits it, and every field of the task. `reach` is how far right
/// of the body its scroll bar may sit: a card's right margin on the page.
fn draw_selected_task(
    ui: &mut Ui,
    task: &blam_tags::TagStruct<'_>,
    task_path: &str,
    (objective, t): (usize, usize),
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
    reach: f32,
) {
    let stored = script_state(task);
    let stored_source = stored.as_ref().map_or(String::new(), |(source, _)| source.clone());
    // The draft lives only while the editor is out; otherwise the box
    // shows the task's script as stored, after an undo too.
    let editing = state.script_popout.is_some_and(|(o, task, ..)| (o, task) == (objective, t));
    if !editing || state.script_draft.as_ref().is_none_or(|(o, task, _)| (*o, *task) != (objective, t)) {
        state.script_draft = Some((objective, t, stored_source.clone()));
    }
    let Some((_, _, draft)) = state.script_draft.as_ref() else { return };
    let mut draft = draft.clone();
    // The script and the task's fields scroll together, as one card's body.
    // The scroll area reaches into the card's right margin, so its bar runs
    // down the card's edge rather than a margin in from it; the boxes keep
    // the margin, and stay clear of the bar.
    let clear = crate::app::ui_kit::dock::sidebar_scroll_gutter(ui).max(reach);
    let body = ui.available_rect_before_wrap();
    let mut wide = ui.new_child(egui::UiBuilder::new().max_rect(body.with_max_x(body.right() + reach)));
    let scrolled = ScrollArea::vertical().id_salt(("objective_task_fields", objective, t)).auto_shrink([false, false]).show(&mut wide, |ui| {
        ui.set_max_width(ui.available_width() - clear);
        // In line with the fields below, which inset themselves.
        let inset = egui::Margin { left: FIELDS_INSET as i8, ..Default::default() };
        egui::Frame::NONE.inner_margin(inset).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Conditions");
                match stored.as_ref().map(|(_, state)| *state) {
                    Some(ScriptState::Compiled) => ui.label(RichText::new("compiled").color(subtle_dark())),
                    Some(ScriptState::Edited) => ui
                        .label(RichText::new("edited, not compiled").color(foundation_blue()))
                        .on_hover_text("Sapien compiles it when you save the scenario as a new file, and Tool when it builds the map."),
                    Some(ScriptState::Error) => ui.label(RichText::new("failed to compile").color(error_text())),
                    None => ui.label(RichText::new("none").color(subtle_dark())),
                };
            });
            // The script's box; a click pops out a larger editor below it, as a
            // script source does in Tag Fields. Enter or a click outside keeps the
            // text (saved uncompiled, as Sapien saves an edit), Escape cancels.
            let box_id = edit.widget_id(("objective_conditions", objective, t));
            let was_open = state.script_popout.is_some_and(|(o, task, ..)| (o, task) == (objective, t));
            let (response, clicked_at) = conditions_box(ui, &draft, edit.editable, was_open);
            #[cfg(test)]
            {
                state.conditions_box = Some(response.rect);
            }
            let opening = !was_open && clicked_at.is_some();
            if was_open || opening {
                let popout = box_id.with("popout");
                let start_at = if opening { clicked_at } else { None };
                let (end, _, area) = draw_script_popout(ui, popout, popout.with("text"), response.rect, &mut draft, start_at);
                match end {
                    ScriptPopoutEnd::Open => state.script_popout = Some((objective, t, response.rect, area)),
                    ScriptPopoutEnd::Keep => {
                        if draft != stored_source {
                            queue(edit, objective, ObjectiveEdit::SetActivationScript { task: t, source: draft.clone() });
                        }
                        state.script_popout = None;
                    }
                    ScriptPopoutEnd::Cancel => {
                        draft.clone_from(&stored_source);
                        state.script_popout = None;
                    }
                }
            }
            state.script_draft = Some((objective, t, draft));
        });
        ui.add_space(6.0);
        // A task's blocks (areas, direction and its points) start
        // unfolded here: they are what this panel is for. A nested-block
        // preference the user chose (all collapsed, all expanded) still
        // wins over this.
        let nested_default = edit.rows.nested_default;
        if nested_default == crate::app::prefs::state::NestedDefault::Schema {
            edit.rows.nested_default = crate::app::prefs::state::NestedDefault::Expanded;
        }
        // Reach hides a task area's zone and area (`*!`); Sapien sets them
        // from its objectives frame, which this panel stands in for.
        let reveal_task_areas = std::mem::replace(&mut edit.rows.reveal_task_areas, true);
        draw_struct_fields_inline(ui, *task, FieldScope { depth: 1, path_prefix: task_path }, edit);
        edit.rows.reveal_task_areas = reveal_task_areas;
        edit.rows.nested_default = nested_default;
    });
    // The body's room, short of the margin the scroll area reached into.
    ui.advance_cursor_after_rect(scrolled.inner_rect.with_max_x(body.right()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's columns: Conditions takes what the room leaves, between
    /// its least and its full width, and the row then fits the room.
    #[test]
    fn compact_columns_fit_the_room() {
        let full = ColumnLayout::full(true);
        let narrowest = ColumnLayout::compact(true, 0.0);
        assert_eq!(narrowest.widths[CONDITIONS_COLUMN], COMPACT_CONDITIONS_MIN);
        assert!(narrowest.row_width() < full.row_width());
        let roomy = ColumnLayout::compact(true, 5000.0);
        assert_eq!(roomy.widths[CONDITIONS_COLUMN], full.widths[CONDITIONS_COLUMN]);
        let room = narrowest.row_width() + 50.0;
        let between = ColumnLayout::compact(true, room);
        assert!((between.row_width() - room).abs() < 0.5, "{} vs {room}", between.row_width());
        // Without kungfu the row is narrower by its column.
        assert!(ColumnLayout::compact(false, 0.0).row_width() < narrowest.row_width());
    }
    use crate::app::editor::fields::with_test_edit_context;
    use crate::core::test_kits::{kit_tags, kit_var, skip_missing};

    /// m10, whose `obj_airsupport_cov` (objective 2) is the one Sapien's
    /// moves were checked against.
    fn m10() -> Option<TagFile> {
        let path = kit_tags(GameId::HaloReach).join("levels/solo/m10/m10.scenario");
        if !path.is_file() {
            skip_missing(kit_var(GameId::HaloReach).unwrap(), &path);
            return None;
        }
        Some(TagFile::read(&path).unwrap())
    }

    /// Draw the page for `frames` frames of `events` each, objective 2
    /// showing.
    fn run(tag: &TagFile, state: &mut ObjectivesViewState, frames: Vec<Vec<egui::Event>>) -> Vec<ObjectiveOp> {
        run_all(tag, state, frames).0
    }

    /// As [`run`], also returning the plain field edits queued.
    fn run_all(
        tag: &TagFile,
        state: &mut ObjectivesViewState,
        frames: Vec<Vec<egui::Event>>,
    ) -> (Vec<ObjectiveOp>, Vec<(String, String)>) {
        run_held(tag, state, frames, egui::Modifiers::NONE)
    }

    /// As [`run_all`], with `modifiers` held throughout.
    fn run_held(
        tag: &TagFile,
        state: &mut ObjectivesViewState,
        frames: Vec<Vec<egui::Event>>,
        modifiers: egui::Modifiers,
    ) -> (Vec<ObjectiveOp>, Vec<(String, String)>) {
        run_in(&egui::Context::default(), tag, state, frames, modifiers)
    }

    /// As [`run_held`], in `ctx`: what it holds (the objective clipboard)
    /// carries from one run to the next.
    fn run_in(
        ctx: &egui::Context,
        tag: &TagFile,
        state: &mut ObjectivesViewState,
        frames: Vec<Vec<egui::Event>>,
        modifiers: egui::Modifiers,
    ) -> (Vec<ObjectiveOp>, Vec<(String, String)>) {
        run_painted(ctx, tag, state, frames, modifiers, (TaskDensity::Standard, false, true)).0
    }

    /// The objective edits and the plain field edits a run queued.
    type Queued = (Vec<ObjectiveOp>, Vec<(String, String)>);

    /// As [`run_in`], also returning what the last frame painted.
    fn run_painted(
        ctx: &egui::Context,
        tag: &TagFile,
        state: &mut ObjectivesViewState,
        frames: Vec<Vec<egui::Event>>,
        modifiers: egui::Modifiers,
        (density, spaced, numbers): (TaskDensity, bool, bool),
    ) -> (Queued, Vec<egui::epaint::ClippedShape>) {
        let mut ops = Vec::new();
        let mut pending = Vec::new();
        let mut painted = Vec::new();
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            edit.task_density = density;
            edit.task_rows_spaced = spaced;
            edit.task_show_priority = numbers;
            edit.open_tags = m10_open();
            for (frame, events) in frames.into_iter().enumerate() {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1800.0, 1100.0))),
                    time: Some(frame as f64 / 60.0),
                    events: std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect(),
                    ..Default::default()
                };
                painted = crate::app::run_ui_test(ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_objectives_page(ui, tag, state, edit));
                })
                .shapes;
            }
            ops = edit.ops.objective_ops.clone();
            pending = edit.ops.pending.iter().map(|p| (p.path.clone(), p.input.clone())).collect();
        });
        ((ops, pending), painted)
    }

    /// Scrolled across, the header moves with the rows, so each column's
    /// title stays over its column.
    #[test]
    fn the_header_scrolls_across_with_the_rows() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        let ctx = egui::Context::default();
        let wheel = |at: egui::Pos2| vec![egui::Event::PointerMoved(at), egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(-200.0, 0.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        }];
        let mut header_x = Vec::new();
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            let mut table = None;
            // Long enough for the wheel's smooth scroll to settle.
            for frame in 0..60 {
                let events = match table { Some(at) if frame == 3 => wheel(at), _ => Vec::new() };
                let input = egui::RawInput {
                    // Narrow, so the table is wider than its room.
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0))),
                    time: Some(frame as f64 / 60.0),
                    events,
                    ..Default::default()
                };
                let output = crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_objectives_page(ui, &tag, &mut state, edit));
                });
                let texts = crate::app::painted_texts(&output);
                // The Conditions title, in view at the table's left.
                let conditions = texts.iter().find(|(text, _)| text == "Conditions").map(|(_, rect)| *rect);
                header_x.push(conditions.map(|rect| rect.left()));
                // Wheel over the rows below it.
                table = conditions.map(|rect| rect.center() + egui::vec2(0.0, 60.0));
            }
        });
        assert!(state.scroll_across > 0.0, "the table never scrolled across");
        let (before, after) = (header_x[2].unwrap(), header_x[59].unwrap_or(f32::NEG_INFINITY));
        assert!((before - after - state.scroll_across).abs() < 1.0, "header {before} -> {after}, rows scrolled {}", state.scroll_across);
    }

    fn page_on_airsupport_cov() -> ObjectivesViewState {
        ObjectivesViewState { active: true, objective: 2, ..Default::default() }
    }

    /// A press and release within one frame at `at`, after a move there.
    fn quick_click(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![vec![egui::Event::PointerMoved(at)], vec![button(true), button(false)], Vec::new()]
    }

    /// m10 with task 0 of objective 2 given a script of three lines.
    fn m10_with_a_long_script() -> Option<TagFile> {
        let mut tag = m10()?;
        obj::set_activation_script(&mut tag, 2, 0, "(and\n  (= 1 1)\n  (= 2 2))").unwrap();
        Some(tag)
    }

    /// An undragged Conditions column narrows to fit the row in the page's
    /// room, never below its least; dragged, it keeps its width.
    #[test]
    fn conditions_fits_the_room_until_dragged() {
        let full = ColumnLayout::full(true);
        let usual = full.widths[CONDITIONS_COLUMN];
        let others = full.row_width() - usual;
        assert_eq!(ColumnLayout::fitted_conditions(true, [None, None], others + usual + 50.0), Some(usual));
        assert_eq!(ColumnLayout::fitted_conditions(true, [None, None], others + 250.0), Some(250.0));
        assert_eq!(ColumnLayout::fitted_conditions(true, [None, None], others + 10.0), Some(CONDITIONS_FIT_MIN));
        assert_eq!(ColumnLayout::fitted_conditions(true, [None, Some(500.0)], others), None);
        let state = ObjectivesViewState { fitted_conditions: Some(250.0), ..Default::default() };
        assert_eq!(state.shown_widths(), [None, Some(250.0)]);
        let state = ObjectivesViewState { column_widths: [None, Some(500.0)], fitted_conditions: Some(250.0), ..Default::default() };
        assert_eq!(state.shown_widths(), [None, Some(500.0)], "a dragged width wins");
    }

    /// The Conditions box is one row high however long the script.
    #[test]
    fn the_conditions_box_is_one_row() {
        let Some(tag) = m10_with_a_long_script() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let height = state.conditions_box.expect("drawn").height();
        assert!(height <= 24.0, "{height}");
    }

    /// One click opens the editor with the cursor where the click was: at
    /// the start for a click on the first character, at the very end for a
    /// click past the text shown.
    #[test]
    fn a_click_on_the_conditions_box_places_the_cursor() {
        let Some(tag) = m10_with_a_long_script() else { return };
        for (fraction, expect) in [(0.0, "Z(and\n  (= 1 1)\n  (= 2 2))"), (0.95, "(and\n  (= 1 1)\n  (= 2 2))Z")] {
            let mut state = page_on_airsupport_cov();
            state.selected = Some(0);
            run(&tag, &mut state, vec![Vec::new(); 2]);
            let rect = state.conditions_box.expect("drawn");
            let at = egui::pos2(rect.left() + 5.0 + fraction * (rect.width() - 10.0), rect.center().y);
            let mut frames = quick_click(at);
            frames.push(vec![egui::Event::Text("Z".into())]);
            frames.push(Vec::new());
            run(&tag, &mut state, frames);
            assert!(state.script_popout.is_some(), "one click opens it");
            assert_eq!(state.script_draft.map(|(.., d)| d).as_deref(), Some(expect), "click at {fraction}");
        }
    }

    /// After Escape closes the editor, a click opens it again.
    #[test]
    fn the_conditions_editor_opens_again_after_escape() {
        let Some(tag) = m10_with_a_long_script() else { return };
        let mut state = page_on_airsupport_cov();
        state.keyboard = true;
        state.selected = Some(0);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = state.conditions_box.expect("drawn").center();
        run(&tag, &mut state, quick_click(at));
        assert!(state.script_popout.is_some(), "open");
        run(&tag, &mut state, vec![vec![key(egui::Key::Escape, egui::Modifiers::NONE)], Vec::new()]);
        assert!(state.script_popout.is_none(), "closed");
        assert_eq!(state.selected, Some(0));
        run(&tag, &mut state, quick_click(at));
        assert!(state.script_popout.is_some(), "open again");
    }

    /// m10's objectives tree lists the folders objectives are in, in block
    /// order; a folder made here shows while it is still empty.
    #[test]
    fn the_objective_list_shows_the_objective_folders() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        assert_eq!(tree_folders(&tag, &state), vec![5, 6, 7, 8, 12, 13, 14, 15, 16, 20, 21, 28]);
        state.new_folders.push(100);
        assert!(tree_folders(&tag, &state).contains(&100));
    }

    /// New objective, filled in as Sapien would (`ai_objectives_28`, the
    /// zone and folder of the objective showing) and created with Enter.
    #[test]
    fn new_objective_creates_one_in_the_folder_showing() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.dialog = Some(new_objective_dialog(&tag, &state, true));
        // Ends on the Enter frame: the test applies no edits, so a later
        // frame would find 28 objectives and show the last.
        let frames = vec![Vec::new(), vec![key(egui::Key::Enter, egui::Modifiers::NONE)]];
        let ops = run(&tag, &mut state, frames);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].objective, 28);
        assert_eq!(
            ops[0].edit,
            ObjectiveEdit::AddObjective { name: "ai_objectives_28".into(), zone: Some(0), folder: Some(21) }
        );
        assert_eq!(state.objective, 28, "the new objective shows");
        assert!(state.dialog.is_none());
    }

    /// A name an objective already has is refused: Enter does nothing.
    #[test]
    fn new_objective_refuses_a_name_in_use() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.dialog =
            Some(ListDialog::NewObjective { name: "obj_barn_hum".into(), zone: Some(0), folder: None, focused: true });
        let frames = vec![Vec::new(), vec![key(egui::Key::Enter, egui::Modifiers::NONE)], Vec::new()];
        assert!(run(&tag, &mut state, frames).is_empty());
        assert!(state.dialog.is_some(), "still open");
    }

    /// Do `action` to objective `o` as the list's buttons do, in `ctx`.
    fn act(ctx: &egui::Context, tag: &TagFile, state: &mut ObjectivesViewState, o: usize, action: ObjectiveAction) -> Vec<ObjectiveOp> {
        let mut ops = Vec::new();
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            objective_action(ctx, tag, state, edit, o, action);
            ops = edit.ops.objective_ops.clone();
        });
        ops
    }

    fn enter_frames() -> Vec<Vec<egui::Event>> {
        vec![Vec::new(), vec![key(egui::Key::Enter, egui::Modifiers::NONE)], Vec::new()]
    }

    /// Duplicate: queued on the objective, which then shows its copy, the
    /// last in the block.
    #[test]
    fn duplicate_shows_the_copy() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        let ops = act(&egui::Context::default(), &tag, &mut state, 2, ObjectiveAction::Duplicate);
        assert_eq!(ops, vec![ObjectiveOp { objective: 2, edit: ObjectiveEdit::DuplicateObjective }]);
        assert_eq!(state.objective, 28);
    }

    /// Delete asks first; Enter deletes.
    #[test]
    fn delete_asks_then_deletes() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        assert!(act(&egui::Context::default(), &tag, &mut state, 2, ObjectiveAction::Delete).is_empty(), "asks first");
        assert_eq!(state.dialog, Some(ListDialog::DeleteObjective { objective: 2 }));
        let ops = run(&tag, &mut state, enter_frames());
        assert_eq!(edits(&ops), vec![ObjectiveEdit::DeleteObjective]);
        assert_eq!(ops[0].objective, 2);
        assert!(state.dialog.is_none());
    }

    /// Copy opens the Copy dialog, keeping nothing at first; Enter copies.
    fn copy_with(ctx: &egui::Context, tag: &TagFile, state: &mut ObjectivesViewState, keep: Option<obj::ObjectivePaste>) {
        assert!(act(ctx, tag, state, 2, ObjectiveAction::Copy).is_empty());
        let Some(ListDialog::CopyObjective { objective: 2, keep: shown }) = &mut state.dialog else { panic!("{:?}", state.dialog) };
        if let Some(keep) = keep {
            *shown = keep;
        }
        let (ops, _) = run_in(ctx, tag, state, enter_frames(), egui::Modifiers::NONE);
        assert!(ops.is_empty() && state.dialog.is_none(), "{:?}", state.dialog);
    }

    /// Copy, then Paste: keeping nothing by default, with a free name and
    /// the first zone; Enter pastes it as the last objective.
    #[test]
    fn copy_then_paste_cleanly() {
        let Some(tag) = m10() else { return };
        let ctx = egui::Context::default();
        let mut state = page_on_airsupport_cov();
        copy_with(&ctx, &tag, &mut state, None);
        let held = objective_clipboard(&ctx).expect("copied");
        assert_eq!(held.copy.0.name, "obj_airsupport_cov");
        assert_eq!(held.game, Some(GameId::HaloReach));
        assert_eq!(held.keep, obj::ObjectivePaste::default());
        act(&ctx, &tag, &mut state, 2, ObjectiveAction::Paste);
        let Some(ListDialog::PasteObjective { name, zone, .. }) = &state.dialog else { panic!("{:?}", state.dialog) };
        assert_eq!((name.as_str(), *zone), ("obj_airsupport_cov_copy", Some(0)));
        // Ending on the Enter frame: the harness applies no ops, so a later
        // frame would clamp the page back to the last objective there is.
        let frames = vec![Vec::new(), vec![key(egui::Key::Enter, egui::Modifiers::NONE)]];
        let (ops, _) = run_in(&ctx, &tag, &mut state, frames, egui::Modifiers::NONE);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].objective, 28);
        let ObjectiveEdit::PasteObjective { name, how, zone, copy, .. } = &ops[0].edit else { panic!("{ops:?}") };
        assert_eq!((name.as_str(), *how, *zone), ("obj_airsupport_cov_copy", obj::ObjectivePaste::default(), Some(0)));
        assert_eq!(copy.0.name, "obj_airsupport_cov");
        assert_eq!(state.objective, 28);
    }

    /// What the Copy dialog keeps goes with the copy and into the paste, and
    /// the next Copy starts from it. A copy keeping its zone pastes with no
    /// zone of its own.
    #[test]
    fn copy_keeps_what_is_ticked() {
        let Some(tag) = m10() else { return };
        let ctx = egui::Context::default();
        let mut state = page_on_airsupport_cov();
        let keep = obj::ObjectivePaste { zone_and_areas: true, squads: true, ..Default::default() };
        copy_with(&ctx, &tag, &mut state, Some(keep));
        assert_eq!(objective_clipboard(&ctx).unwrap().keep, keep);
        assert_eq!(kept_names(keep), ["Zone and areas", "Squad references"]);
        act(&ctx, &tag, &mut state, 2, ObjectiveAction::Paste);
        let frames = vec![Vec::new(), vec![key(egui::Key::Enter, egui::Modifiers::NONE)]];
        let (ops, _) = run_in(&ctx, &tag, &mut state, frames, egui::Modifiers::NONE);
        let ObjectiveEdit::PasteObjective { how, zone, .. } = &ops[0].edit else { panic!("{ops:?}") };
        assert_eq!((*how, *zone), (keep, None));
        act(&ctx, &tag, &mut state, 2, ObjectiveAction::Copy);
        assert_eq!(state.dialog, Some(ListDialog::CopyObjective { objective: 2, keep }));
    }

    /// A copy from another game's scenario is refused.
    #[test]
    fn paste_refuses_another_games_copy() {
        let Some(tag) = m10() else { return };
        let ctx = egui::Context::default();
        let mut state = page_on_airsupport_cov();
        copy_with(&ctx, &tag, &mut state, None);
        let mut held = objective_clipboard(&ctx).unwrap();
        held.game = Some(GameId::Halo4);
        ctx.data_mut(|data| data.insert_temp(objective_clipboard_id(), held));
        act(&ctx, &tag, &mut state, 2, ObjectiveAction::Paste);
        let (ops, _) = run_in(&ctx, &tag, &mut state, enter_frames(), egui::Modifiers::NONE);
        assert!(ops.is_empty());
        assert!(state.dialog.is_some(), "still open, saying why");
    }

    /// The header's name box: a valid new name is kept on Enter.
    #[test]
    fn renaming_the_objective_in_the_header() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        let o = state.objective;
        state.renaming_objective = Some((o, String::new(), false));
        let frames = vec![
            Vec::new(),
            vec![egui::Event::Text("obj_renamed".into())],
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            Vec::new(),
        ];
        let ops = run(&tag, &mut state, frames);
        assert_eq!(edits(&ops), vec![ObjectiveEdit::Rename { name: "obj_renamed".into() }]);
        assert!(state.renaming_objective.is_none());
    }

    /// Another objective's name, or Escape, keeps the old name.
    #[test]
    fn renaming_the_objective_refuses_a_name_in_use() {
        let Some(tag) = m10() else { return };
        for last in [key(egui::Key::Enter, egui::Modifiers::NONE), key(egui::Key::Escape, egui::Modifiers::NONE)] {
            let mut state = page_on_airsupport_cov();
            let o = state.objective;
            let text = if matches!(last, egui::Event::Key { key: egui::Key::Enter, .. }) { "obj_barn_hum" } else { "obj_fine" };
            state.renaming_objective = Some((o, text.into(), false));
            let ops = run(&tag, &mut state, vec![Vec::new(), vec![last], Vec::new()]);
            assert!(ops.is_empty(), "{text}");
            assert!(state.renaming_objective.is_none());
        }
    }

    /// New folder: typed, created with Enter, top level, shown while empty.
    /// Rows of a made-up list: folder 3 with objectives 0 and 2, folder 5
    /// empty, then objective 1 in none, each 20 high and 4 apart.
    fn list_rows() -> Vec<ListRow> {
        let kinds = [
            ListRowKind::Folder { f: 3, last: Some(2), header: true },
            ListRowKind::Objective { o: 0, group: Some(3) },
            ListRowKind::Objective { o: 2, group: Some(3) },
            ListRowKind::Folder { f: 5, last: None, header: true },
            ListRowKind::Folder { f: 5, last: None, header: false },
            ListRowKind::Objective { o: 1, group: None },
        ];
        kinds
            .into_iter()
            .enumerate()
            .map(|(i, kind)| ListRow { rect: egui::Rect::from_min_size(egui::pos2(0.0, i as f32 * 24.0), egui::vec2(200.0, 20.0)), kind })
            .collect()
    }

    fn list_drop_at(drag: ListDrag, row: usize, upper: bool) -> Option<ListDrop> {
        let y = row as f32 * 24.0 + if upper { 4.0 } else { 16.0 };
        plan_list_drop(&list_rows(), drag, egui::pos2(100.0, y), 4.0).map(|(dropped, _)| dropped)
    }

    #[test]
    fn an_objective_drops_between_objectives_and_into_folders() {
        // Above objective 0, in its own folder: in front of it.
        assert_eq!(list_drop_at(ListDrag::Objective(2), 1, true), Some(ListDrop::Objective { o: 2, before: 0, folder: None }));
        // Where it already is: nothing.
        assert_eq!(list_drop_at(ListDrag::Objective(2), 1, false), None);
        assert_eq!(list_drop_at(ListDrag::Objective(2), 2, true), None);
        // Among another folder's objectives: it joins that folder.
        assert_eq!(list_drop_at(ListDrag::Objective(1), 2, false), Some(ListDrop::Objective { o: 1, before: 3, folder: Some(Some(3)) }));
        // Below the objectives in none: out of its folder.
        assert_eq!(list_drop_at(ListDrag::Objective(0), 5, false), Some(ListDrop::Objective { o: 0, before: 2, folder: Some(None) }));
        // Onto a folder's header or its "empty" line: into it.
        assert_eq!(list_drop_at(ListDrag::Objective(1), 3, false), Some(ListDrop::Objective { o: 1, before: 1, folder: Some(Some(5)) }));
        assert_eq!(list_drop_at(ListDrag::Objective(1), 4, true), Some(ListDrop::Objective { o: 1, before: 1, folder: Some(Some(5)) }));
        assert_eq!(list_drop_at(ListDrag::Objective(1), 0, true), Some(ListDrop::Objective { o: 1, before: 3, folder: Some(Some(3)) }));
        // Onto its own folder: nothing.
        assert_eq!(list_drop_at(ListDrag::Objective(0), 0, false), None);
    }

    #[test]
    fn a_folder_drops_before_or_after_another() {
        // Folder 5 over folder 3's top half: in front of it.
        assert_eq!(list_drop_at(ListDrag::Folder(5), 0, true), Some(ListDrop::Folder { f: 5, before: 3 }));
        // Over folder 3's bottom half (its last objective): after it, where
        // it already is.
        assert_eq!(list_drop_at(ListDrag::Folder(5), 2, false), None);
        // Folder 3 below folder 5.
        assert_eq!(list_drop_at(ListDrag::Folder(3), 4, false), Some(ListDrop::Folder { f: 3, before: 6 }));
        // Not among the objectives in no folder.
        assert_eq!(list_drop_at(ListDrag::Folder(3), 5, false), None);
    }

    /// The first field called `name` in `holder` or the structs in it.
    fn nested_int(holder: blam_tags::TagStruct<'_>, name: &str) -> Option<i64> {
        holder.fields().find_map(|field| {
            if field.name() == name {
                return field.value()?.int_any().map(|v| v as i64);
            }
            field.as_struct().and_then(|inner| nested_int(inner, name))
        })
    }

    /// Apply what `dropped` queues to `tag`, as the page does.
    fn apply_drop(tag: &mut TagFile, state: &mut ObjectivesViewState, dropped: ListDrop) {
        let mut ops = None;
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            edit.open_tags = m10_open();
            apply_list_drop(tag, state, edit, dropped);
            ops = Some(std::mem::take(edit.ops));
        });
        let mut ops = ops.unwrap();
        ops.index_targets = Some(crate::core::index_targets::load(None, Some(GameId::HaloReach), false));
        crate::core::document::apply::apply_ops_to_tag(tag, ops, Some(GameId::HaloReach)).unwrap();
    }

    #[test]
    fn moving_an_objective_keeps_its_squads_and_the_page_on_it() {
        let Some(mut tag) = m10() else { return };
        let count = obj::objective_count(&tag);
        let names = |tag: &TagFile| (0..count).map(|o| string_id(&obj::objective(tag, o).unwrap(), "name")).collect::<Vec<_>>();
        let squads = |tag: &TagFile| {
            let root = tag.root();
            let block = root.field("squads").unwrap().as_block().unwrap();
            block.iter().map(|squad| nested_int(squad, "initial objective")).collect::<Vec<_>>()
        };
        let (old_names, old_squads) = (names(&tag), squads(&tag));
        let moved = 13;
        let folder = obj::objective_folder(&tag, 0);
        assert_ne!(folder, obj::objective_folder(&tag, moved), "a test of moving folders too");
        let mut state = ObjectivesViewState { active: true, objective: moved, ..Default::default() };
        apply_drop(&mut tag, &mut state, ListDrop::Objective { o: moved, before: 0, folder: Some(folder) });
        let new_names = names(&tag);
        assert_eq!(new_names[0], old_names[moved]);
        assert_eq!(state.follow, Some((0, old_names[moved].clone())));
        assert_eq!(state.objective, moved, "the old order draws until the move lands");
        run(&tag, &mut state, vec![Vec::new()]);
        assert_eq!(state.objective, 0, "then the page follows it");
        assert_eq!(obj::objective_folder(&tag, 0), folder);
        // Every squad still starts on the objective it named.
        let name_of = |names: &[String], o: Option<i64>| o.and_then(|o| usize::try_from(o).ok()).and_then(|o| names.get(o).cloned());
        for (old, new) in old_squads.iter().zip(squads(&tag)) {
            assert_eq!(name_of(&old_names, *old), name_of(&new_names, new));
        }
        assert!(old_squads.contains(&Some(moved as i64)), "a squad starts on it");
    }

    #[test]
    fn moving_a_folder_keeps_every_objective_in_its_folder() {
        let Some(mut tag) = m10() else { return };
        let count = obj::objective_count(&tag);
        let folder_names = |tag: &TagFile| {
            (0..count).map(|o| obj::objective_folder(tag, o).and_then(|f| obj::editor_folder_name(tag, f))).collect::<Vec<_>>()
        };
        let before = folder_names(&tag);
        let folders = obj::objective_folders(&tag);
        let (first, last) = (folders[0], *folders.last().unwrap());
        let first_name = obj::editor_folder_name(&tag, first);
        let mut state = ObjectivesViewState { active: true, ..Default::default() };
        apply_drop(&mut tag, &mut state, ListDrop::Folder { f: first, before: last + 1 });
        assert_eq!(folder_names(&tag), before);
        let after = obj::objective_folders(&tag);
        assert_eq!(obj::editor_folder_name(&tag, *after.last().unwrap()), first_name, "listed last now");
    }

    /// Dragging objectives in the list: the drawn page queues the reorder
    /// (and the folder, when it lands in another).
    #[test]
    fn dragging_an_objective_in_the_list_moves_it() {
        let Some(tag) = m10() else { return };
        let mut state = ObjectivesViewState { active: true, objective: 13, ..Default::default() };
        let ctx = egui::Context::default();
        let name_at = |painted: &[egui::epaint::ClippedShape], want: &str| {
            painted.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.job.text == want => Some(text.pos + text.galley.size() / 2.0),
                _ => None,
            })
        };
        let (_, painted) = run_painted(&ctx, &tag, &mut state, vec![Vec::new(); 2], egui::Modifiers::NONE, (TaskDensity::Standard, true, true));
        let from = name_at(&painted, "obj_3kiva_air_cov").expect("the dragged objective");
        // Into the top half of the first objective of the first folder.
        let to = name_at(&painted, "obj_1stbowl_hum").expect("the target") - egui::vec2(0.0, 5.0);
        let mut queued = None;
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            edit.open_tags = m10_open();
            for (frame, events) in drag(from, to).into_iter().enumerate() {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1800.0, 1100.0))),
                    time: Some(frame as f64 / 60.0),
                    events,
                    ..Default::default()
                };
                crate::app::run_ui_test(&ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_objectives_page(ui, &tag, &mut state, edit));
                });
            }
            // With the pane's own ops, or in one step with the performances
            // it renumbers.
            let mut ops = (edit.ops.objective_ops.clone(), edit.ops.block_ops.clone());
            for step in std::mem::take(&mut edit.out.labelled_steps) {
                ops.0.extend(step.own.objective_ops);
                ops.1.extend(step.own.block_ops);
            }
            queued = Some(ops);
        });
        let (objective_ops, block_ops) = queued.unwrap();
        let first = (0..obj::objective_count(&tag)).find(|&o| string_id(&obj::objective(&tag, o).unwrap(), "name") == "obj_1stbowl_hum").unwrap();
        assert_eq!(edits(&objective_ops), vec![ObjectiveEdit::SetFolder { folder: obj::objective_folder(&tag, first) }]);
        let [BlockOp { path, kind: BlockEdit::Reorder { order } }] = block_ops.as_slice() else { panic!("one reorder, got {}", block_ops.len()) };
        assert_eq!(path, obj::OBJECTIVES_BLOCK);
        let at = order.iter().position(|&o| o == 13).unwrap();
        assert_eq!(order[at + 1], first, "in front of it");
        assert_eq!(order[at], 13);
        // The test's tag never takes the move, so the page stays on it.
        assert_eq!(state.objective, 13);
    }

    /// m10's performances resource, as the scenario names it.
    fn m10_performances() -> Option<(String, String, TagFile)> {
        let tag = m10()?;
        let (group, path) = objective_user_refs(&tag)?;
        let group = blam_tags::paths::group_tag_to_extension(group)?.to_owned();
        let file = blam_tags::paths::resolve_tag_path(&kit_tags(GameId::HaloReach), &path, &group);
        Some((group, path, TagFile::read(file).unwrap()))
    }

    /// The objectives `tag`'s performances name, by name, in field order.
    fn performance_objectives(resource: &TagFile, names: &[String]) -> Vec<Option<String>> {
        let mut found = Vec::new();
        let edits = renumbered_objectives(resource, "objectives_block", &|_| None);
        for edit in &edits {
            let value = resource.root().field_path(&edit.path).and_then(|field| field.value()).and_then(|value| value.int_any());
            found.push(value.and_then(|v| usize::try_from(v).ok()).and_then(|v| names.get(v).cloned()));
        }
        found
    }

    /// Opened tags for a test: one resource document.
    struct OneOpen(String, String, TagFile);

    impl crate::app::editor::shader::OpenTagLookup for OneOpen {
        fn open_tag(&self, _group_tag: u32, _path: &str) -> Option<&TagFile> {
            None
        }

        fn open_document(&self, extension: &str, path: &str) -> Option<crate::app::editor::shader::OpenDocument<'_>> {
            (extension == self.0 && path.eq_ignore_ascii_case(&self.1)).then(|| crate::app::editor::shader::OpenDocument {
                key: "performances".to_owned(),
                tag: &self.2,
                revision: (0, 0),
                layout: crate::core::document::LayoutStamp { document: 0, revision: 0 },
            })
        }
    }

    /// m10's performances resource as an open document, for the page to
    /// renumber what it names: kept for the test run, as a test edit
    /// context's borrows must outlive it.
    fn m10_open() -> Option<&'static dyn crate::app::editor::shader::OpenTagLookup> {
        static OPEN: std::sync::OnceLock<Option<OneOpen>> = std::sync::OnceLock::new();
        OPEN.get_or_init(|| m10_performances().map(|(group, path, tag)| OneOpen(group, path, tag)))
            .as_ref()
            .map(|open| open as &dyn crate::app::editor::shader::OpenTagLookup)
    }

    /// Deleting tasks renumbers the performances' tasks of that objective
    /// too: one naming a deleted task names none, one after it moves up,
    /// and those of other objectives are left alone.
    #[test]
    fn a_performance_keeps_its_task_through_a_delete() {
        let Some((_, _, resource)) = m10_performances() else { return };
        let named = std::cell::RefCell::new(Vec::new());
        let unchanged = renumbered_tasks(&resource, "objectives_block", &|o, t| {
            named.borrow_mut().push((o, t));
            (o, Some(t))
        });
        assert!(unchanged.is_empty(), "nothing moves, nothing changes: {:?}", unchanged.iter().map(|edit| &edit.path).collect::<Vec<_>>());
        let named = named.into_inner();
        let &(o, t) = named.iter().find(|&&(_, t)| t >= 1).expect("a performance names a task past the first");
        let gone = t - 1;
        let edits = renumbered_tasks(&resource, "objectives_block", &|oo, tt| match (oo == o, tt.cmp(&gone)) {
            (false, _) | (true, std::cmp::Ordering::Less) => (oo, Some(tt)),
            (true, std::cmp::Ordering::Equal) => (oo, None),
            (true, std::cmp::Ordering::Greater) => (oo, Some(tt - 1)),
        });
        let expected = named.iter().filter(|&&(oo, tt)| oo == o && tt >= gone).count();
        assert_eq!(edits.len(), expected, "{:?}", edits.iter().map(|edit| (&edit.path, &edit.input)).collect::<Vec<_>>());
        assert!(edits.iter().any(|edit| edit.input == (t - 1).to_string()));
    }

    #[test]
    fn the_level_numbers_its_objectives_in_its_performances_resource() {
        let Some(tag) = m10() else { return };
        let users = objective_user_refs(&tag);
        let group = users.as_ref().and_then(|(group, _)| blam_tags::paths::group_tag_to_extension(*group));
        assert_eq!(group, Some("scenario_performances_resource"), "{users:?}");
    }

    /// Moving or deleting an objective renumbers the performances' tasks
    /// too, so each still names the objective it did.
    #[test]
    fn a_performance_keeps_its_objective_through_a_move_and_a_delete() {
        let Some(tag) = m10() else { return };
        let Some((group, path, resource)) = m10_performances() else { return };
        let count = obj::objective_count(&tag);
        let names: Vec<String> = (0..count).map(|o| string_id(&obj::objective(&tag, o).unwrap(), "name")).collect();
        let before = performance_objectives(&resource, &names);
        assert!(!before.is_empty() && before.iter().all(Option::is_some), "{before:?}");
        // Objective 22, which performances name, to the top.
        let order = super::super::block_table_window::block_table_move_order(count, 22, 0);
        let moved_names: Vec<String> = order.iter().map(|&o| names[o].clone()).collect();
        let edits = renumbered_objectives(&resource, "objectives_block", &|old| order.iter().position(|&x| x == old));
        assert!(!edits.is_empty());
        let mut after = resource.clone();
        let ops = crate::core::document::apply::DeferredOps { pending: edits, ..Default::default() };
        crate::core::document::apply::apply_ops_to_tag(&mut after, ops, Some(GameId::HaloReach)).unwrap();
        assert_eq!(performance_objectives(&after, &moved_names), before);
        // Deleting objective 22: its performances name none; the rest follow.
        let edits = renumbered_objectives(&resource, "objectives_block", &|old| match old.cmp(&22) {
            std::cmp::Ordering::Less => Some(old),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(old - 1),
        });
        assert!(edits.iter().any(|edit| edit.input == "-1"));
        // Through the page: one step in the resource's own history, or,
        // with it not open yet, nothing at all and the reason said.
        let open = OneOpen(group, path, resource);
        let source = blam_tags::tag_file_backends::TagSource::LooseFolder {
            root: kit_tags(GameId::HaloReach),
            game: Some(GameId::HaloReach),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        };
        let kit = crate::core::source::store::tag_kit(&source, &crate::core::bundled::locate_definitions_root());
        for opened in [true, false] {
            let mut status = crate::app::status::Status::info("");
            let mut sinks = crate::app::editor::state::EditSinks::default();
            let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
            edit.editable = true;
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            edit.status = Some(&mut status);
            edit.tags = Some(&kit);
            if opened {
                edit.open_tags = Some(&open);
            }
            let mut state = ObjectivesViewState { active: true, objective: 22, ..Default::default() };
            apply_list_drop(&tag, &mut state, &mut edit, ListDrop::Objective { o: 22, before: 0, folder: None });
            let own = edit.out.labelled_steps.first().map(|step| (step.own.block_ops.len(), step.documents.len()));
            let queued = Some((edit.out.labelled_steps.len(), edit.ops.block_ops.len()));
            drop(edit);
            if opened {
                assert_eq!(queued, Some((1, 0)), "the move and the renumbering are one step");
                assert_eq!(own, Some((1, 1)), "the scenario's reorder, beside the resource's edits");
            } else {
                assert_eq!(queued, Some((0, 0)), "refused");
                assert!(format!("{status:?}").contains("isn't open yet"), "{status:?}");
            }
        }
    }

    #[test]
    fn new_folder_is_created_and_shown() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.dialog = Some(ListDialog::NewFolder { name: String::new(), focused: false });
        let frames = vec![
            Vec::new(),
            vec![egui::Event::Text("obj_new".into())],
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            Vec::new(),
        ];
        let ops = run(&tag, &mut state, frames);
        assert_eq!(edits(&ops), vec![ObjectiveEdit::AddFolder { name: "obj_new".into() }]);
        assert_eq!(state.new_folders, vec![110]);
    }

    /// New Folder doesn't ask for a name until Create is tried without one:
    /// a click on the button while it is off, or Enter.
    #[test]
    fn a_missing_name_is_said_once_create_is_tried() {
        let Some(tag) = m10() else { return };
        for by_enter in [false, true] {
            let mut state = page_on_airsupport_cov();
            state.dialog = Some(ListDialog::NewFolder { name: String::new(), focused: false });
            let ctx = egui::Context::default();
            let mut said = Vec::new();
            let mut create = None;
            with_test_edit_context(|edit| {
                edit.group_tag = SCENARIO_GROUP;
                edit.game = Some(GameId::HaloReach);
                edit.structure_locked = false;
                for frame in 0..6 {
                    let events = match (frame, create) {
                        (3, _) if by_enter => vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
                        (2, Some(at)) => vec![egui::Event::PointerMoved(at)],
                        (3, Some(at)) => [true, false].map(|pressed| egui::Event::PointerButton {
                            pos: at,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        }).into(),
                        _ => Vec::new(),
                    };
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1800.0, 1100.0))),
                        time: Some(frame as f64 / 60.0),
                        events,
                        ..Default::default()
                    };
                    let output = crate::app::run_ui_test(&ctx, input, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| draw_objectives_page(ui, &tag, &mut state, edit));
                    });
                    let texts = crate::app::painted_texts(&output);
                    create = create.or(texts.iter().find(|(text, _)| text == "Create Folder").map(|(_, rect)| rect.center()));
                    said.push(texts.iter().any(|(text, _)| text == "Give it a name."));
                }
                assert!(edit.ops.objective_ops.is_empty(), "nothing is made without a name");
            });
            assert!(create.is_some(), "the window shows Create");
            assert!(!said[..3].iter().any(|&s| s), "said before it was tried (by Enter: {by_enter}): {said:?}");
            assert!(said[5], "never said once tried (by Enter: {by_enter}): {said:?}");
            assert!(state.dialog.is_some(), "the window stays open");
        }
    }

    #[test]
    fn shows_reach_activation_scripts() {
        // Reach keeps `script source` as a long string; the page once read
        // it as empty.
        let Some(tag) = m10() else { return };
        let mut seen = 0;
        for o in 0..obj::objective_count(&tag) {
            let tasks = obj::objective(&tag, o).unwrap().field("tasks").unwrap().as_block().unwrap();
            for (t, task) in tasks.iter().enumerate() {
                let Some((source, _)) = obj::activation_script(&tag, o, t) else { continue };
                assert_eq!(script_state(&task).map(|(shown, _)| shown), Some(source.clone()));
                seen += usize::from(!source.is_empty());
            }
        }
        assert!(seen > 0, "m10 has activation scripts");
    }

    /// The #fps column's counts are each task's areas counted over the zones'
    /// firing positions, taken again only when the document's revision moves.
    #[test]
    fn firing_points_are_counted_once_per_document_revision() {
        let Some(tag) = m10() else { return };
        let root = tag.root();
        let zones = root.field("zones").unwrap().as_block().unwrap();
        let mut points = FiringPoints::default();
        points.update(&root, (7, 1));
        let mut total = 0;
        for o in 0..obj::objective_count(&tag) {
            let objective = obj::objective(&tag, o).unwrap();
            for task in objective.field("tasks").unwrap().as_block().unwrap().iter() {
                let mut scanned = 0;
                for area in task.field("areas").unwrap().as_block().unwrap().iter() {
                    let Ok(zone) = usize::try_from(area.read_block_index("zone")) else { continue };
                    let Some(zone) = zones.element(zone) else { continue };
                    let positions = zone.field("firing positions").unwrap().as_block().unwrap();
                    let index = area.read_block_index("area");
                    scanned += positions.iter().filter(|point| point.read_block_index("area") == index).count();
                }
                assert_eq!(points.of_task(&task), scanned);
                total += scanned;
            }
        }
        assert!(total > 0, "m10's tasks have areas with firing positions");

        points.by_area.clear();
        points.update(&root, (7, 1));
        assert!(points.by_area.is_empty(), "the same revision is not counted again");
        points.update(&root, (7, 2));
        assert!(!points.by_area.is_empty(), "an edit is");
    }

    #[test]
    fn supports_scenarios_of_the_tree_games_only() {
        for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4] {
            assert!(supports(SCENARIO_GROUP, Some(game)));
        }
        assert!(!supports(SCENARIO_GROUP, Some(GameId::Halo2)));
        assert!(!supports(SCENARIO_GROUP, None));
        assert!(!supports(u32::from_be_bytes(*b"bipd"), Some(GameId::HaloReach)));
    }

    #[test]
    fn draws_every_task_in_tree_order() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let drawn: Vec<usize> = state.rows.iter().map(|row| row.0).collect();
        // gate_banshees, its tasks_4 and tasks_3, meadow_fallback, meadow_start.
        assert_eq!(drawn, vec![2, 4, 3, 0, 1]);
    }

    #[test]
    fn ctrl_arrows_move_the_selected_task() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(1);
        state.keyboard = true;
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        let ops = run(&tag, &mut state, vec![Vec::new(), vec![key(egui::Key::ArrowUp)], vec![key(egui::Key::ArrowRight)]]);
        let edits: Vec<_> = ops.iter().map(|op| (op.objective, op.edit.clone())).collect();
        assert_eq!(edits, vec![(2, ObjectiveEdit::MoveUp { task: 1 }), (2, ObjectiveEdit::Indent { task: 1 })]);
    }

    #[test]
    fn arrows_without_a_click_on_a_row_do_nothing() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(1);
        let up = egui::Event::Key {
            key: egui::Key::ArrowUp,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        assert!(run(&tag, &mut state, vec![Vec::new(), vec![up]]).is_empty());
    }

    /// Press on `from`'s name, move in steps to `to` and let go there.
    fn drag(from: egui::Pos2, to: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut frames = vec![vec![egui::Event::PointerMoved(from)], vec![button(from, true)]];
        for step in 1..=8 {
            frames.push(vec![egui::Event::PointerMoved(from + (to - from) * step as f32 / 8.0)]);
        }
        frames.push(vec![button(to, false)]);
        frames.push(Vec::new());
        frames
    }

    fn rects(state: &ObjectivesViewState, task: usize) -> (egui::Rect, egui::Rect) {
        let row = state.rows.iter().find(|row| row.0 == task).unwrap();
        (row.1, row.2)
    }

    #[test]
    fn dragging_a_task_onto_a_row_makes_it_a_child() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        // meadow_start onto the middle of meadow_fallback's row.
        let from = rects(&state, 1).1.center();
        let to = rects(&state, 0).0.center();
        let ops = run(&tag, &mut state, drag(from, to));
        assert_eq!(ops.last().map(|op| op.edit.clone()), Some(ObjectiveEdit::DropInto { task: 1, parent: 0 }));
    }

    #[test]
    fn dragging_a_task_to_the_top_edge_of_a_row_puts_it_before() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        // meadow_start to just inside the top of gate_banshees's row: first
        // at the top level.
        let from = rects(&state, 1).1.center();
        let row = rects(&state, 2).0;
        let to = egui::pos2(row.center().x, row.top() + 2.0);
        let ops = run(&tag, &mut state, drag(from, to));
        assert_eq!(
            ops.last().map(|op| op.edit.clone()),
            Some(ObjectiveEdit::DropBetween { task: 1, parent: None, at: 0 })
        );
    }

    #[test]
    fn the_pointer_picks_the_level_left_of_the_name() {
        assert_eq!(picked_level(1, 0.0, 100.0), 0, "one level only");
        assert_eq!(picked_level(3, 150.0, 100.0), 0, "over the name");
        assert_eq!(picked_level(3, 99.0, 100.0), 1);
        assert_eq!(picked_level(3, 100.0 - LEVEL_PICK - 1.0, 100.0), 2);
        assert_eq!(picked_level(3, 0.0, 100.0), 2, "no further out than there are levels");
    }

    /// Below a group's last child (tasks_3, under gate_banshees), a drop or
    /// an insert lands in the group with the pointer over the names, and
    /// after the group, on gate_banshees's level, with it left of them.
    #[test]
    fn the_end_of_a_group_takes_either_level() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        assert_eq!(tree.children(Some(2)).last(), Some(&3), "tasks_3 ends gate_banshees's group");
        // Between children (below tasks_4, with tasks_3 after it), only the
        // group's own level: a task there on gate_banshees's level would
        // look as if it took tasks_3 over.
        assert_eq!(group_ends(&tree, 4), vec![4]);
        assert_eq!(group_ends(&tree, 3), vec![3, 2]);
        let (row, name) = rects(&state, 3);
        let (below, _) = rects(&state, 0);
        let gap = (row.bottom() + below.top()) / 2.0;
        let inner = egui::pos2(name.center().x, row.bottom() - 2.0);
        let outer = egui::pos2(row.left() + 2.0, row.bottom() - 2.0);
        let from = rects(&state, 1).1.center();
        for (to, parent, at) in [(inner, Some(2), 2), (outer, None, 1)] {
            let mut state = page_on_airsupport_cov();
            run(&tag, &mut state, vec![Vec::new(); 2]);
            let ops = run(&tag, &mut state, drag(from, to));
            assert_eq!(ops.last().map(|op| op.edit.clone()), Some(ObjectiveEdit::DropBetween { task: 1, parent, at }), "drop at {to:?}");
        }
        for (x, parent, at) in [(inner.x, Some(2), 2), (outer.x, None, 1)] {
            let mut state = page_on_airsupport_cov();
            run(&tag, &mut state, vec![Vec::new(); 2]);
            let ops = run_held(&tag, &mut state, quick_click(egui::pos2(x, gap)), egui::Modifiers::ALT).0;
            assert_eq!(edits(&ops), vec![ObjectiveEdit::AddTask { parent, at }], "insert at {x}");
        }
    }

    /// The line showing where a dragged task would land between two rows
    /// is painted after both, so the lower row's fill never covers half of
    /// it, whichever row's edge the pointer is over.
    #[test]
    fn the_drop_line_between_rows_is_never_covered() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        // meadow_start, held over the bottom of gate_banshees's row (2) and
        // then the top of tasks_4's (4, banded, so filled): the same gap.
        let from = rects(&state, 1).1.center();
        let (upper, lower) = (rects(&state, 2).0, rects(&state, 4).0);
        assert_eq!(upper.bottom(), lower.top(), "rows touch");
        for (what, to) in [("the upper row's bottom", upper.bottom() - 2.0), ("the lower row's top", lower.top() + 2.0)] {
            let mut frames = drag(from, egui::pos2(upper.center().x, to));
            // Held there, not let go.
            frames.truncate(frames.len() - 2);
            frames.push(Vec::new());
            let (_, painted) = run_painted(&egui::Context::default(), &tag, &mut state, frames, egui::Modifiers::NONE, (TaskDensity::Standard, false, true));
            let is_line = |shape: &egui::Shape| match shape {
                egui::Shape::LineSegment { points, stroke } => (points[0].y - upper.bottom()).abs() < 1.0 && stroke.width == 2.0,
                _ => false,
            };
            let at = painted.iter().rposition(|clipped| is_line(&clipped.shape)).unwrap_or_else(|| panic!("{what}: no line"));
            let egui::Shape::LineSegment { points, .. } = painted[at].shape else { unreachable!() };
            // As much of it as shows: it runs on under the table's edge.
            let clip = painted[at].clip_rect;
            let across = points[0].x.min(points[1].x).max(clip.left())..=points[0].x.max(points[1].x).min(clip.right());
            let covering = painted[at + 1..].iter().find(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) => {
                    rect.fill.a() > 0
                        && rect.rect.top() <= upper.bottom()
                        && rect.rect.bottom() > upper.bottom() + 0.5
                        && rect.rect.left() < *across.end()
                        && rect.rect.right() > *across.start()
                }
                _ => false,
            });
            assert!(covering.is_none(), "{what}: painted over by {covering:?}");
        }
    }

    /// Each density gives every task row its height, the controls the same
    /// size in each, centred in the row.
    #[test]
    fn task_rows_take_the_density_picked() {
        let Some(tag) = m10() else { return };
        let mut heights = Vec::new();
        for density in TaskDensity::ALL {
            let mut state = page_on_airsupport_cov();
            let _ = run_painted(&egui::Context::default(), &tag, &mut state, vec![Vec::new(); 2], egui::Modifiers::NONE, (density, false, true));
            let rows: Vec<egui::Rect> = state.rows.iter().map(|row| row.1).collect();
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|row| row.height() == task_row_height(density)), "{density:?}: {rows:?}");
            // Rows stack edge to edge.
            assert!(rows.windows(2).all(|pair| pair[0].bottom() == pair[1].top()), "{density:?}");
            let cells = ColumnLayout::full(true).rects_inset(rows[0], density.inset());
            let cell = cells[CONDITIONS_COLUMN].unwrap();
            assert_eq!(cell.height(), CONTROL_HEIGHT, "{density:?}");
            assert_eq!(cell.center().y, rows[0].center().y, "{density:?}");
            heights.push(rows[0].height());
        }
        assert!(heights[0] < heights[1] && heights[1] < heights[2], "Compact, Default, Comfortable: {heights:?}");
        assert_eq!(heights[1], ROW_HEIGHT, "Default is the table as it was");
    }

    /// Spaced rows stand apart, a gap between each, none in the table's own
    /// colour, so the gaps show; banded rows alternate and touch.
    #[test]
    fn spaced_rows_stand_apart_with_gates_darker() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        let _ = run_painted(&egui::Context::default(), &tag, &mut state, vec![Vec::new(); 2], egui::Modifiers::NONE, (TaskDensity::Standard, true, true));
        let rows: Vec<egui::Rect> = state.rows.iter().map(|row| row.1).collect();
        assert!(rows.len() > 2);
        assert!(rows.windows(2).all(|pair| pair[1].top() - pair[0].bottom() == SPACED_ROW_GAP), "{rows:?}");
        let look = |banded, spaced| RowLook { banded, spaced, ..Default::default() };
        assert!(!look(false, true).on_card_colour() && !look(true, true).on_card_colour(), "spaced: none on the background's colour");
        assert!(look(true, false).on_card_colour() && !look(false, false).on_card_colour(), "banded alternate");
    }

    /// The View menu's Show Priority Numbers: off, the numbers go from the
    /// rows and the names move up into their column.
    #[test]
    fn priority_numbers_hide_from_the_view_menu() {
        let Some(tag) = m10() else { return };
        let numbers = |shown: bool| {
            let mut state = page_on_airsupport_cov();
            let (_, painted) = run_painted(&egui::Context::default(), &tag, &mut state, vec![Vec::new(); 2], egui::Modifiers::NONE, (TaskDensity::Standard, false, shown));
            let cells: Vec<egui::Rect> = state.rows.iter().map(|row| row.2).collect();
            painted
                .iter()
                .filter(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => text.galley.job.text.parse::<u32>().is_ok()
                        && cells.iter().any(|cell| cell.contains(text.pos) && text.pos.x < cell.left() + 120.0),
                    _ => false,
                })
                .count()
        };
        assert!(numbers(true) > 0, "shown by default");
        assert_eq!(numbers(false), 0, "hidden");
    }

    /// A task with several flags shows a badge for each, as Sapien's
    /// border and fill showed both: m10's tasks_4 latches on and is disabled.
    #[test]
    fn a_task_shows_every_flag_it_has_as_a_badge() {
        let Some(tag) = m10() else { return };
        let root = tag.root();
        let objective = root.field(obj::OBJECTIVES_BLOCK).unwrap().as_block().unwrap().element(13).unwrap();
        assert_eq!(string_id(&objective, "name"), "obj_3kiva_air_cov");
        let tasks = objective.field("tasks").unwrap().as_block().unwrap();
        let badges = |name: &str| {
            let task = (0..tasks.len()).map(|t| tasks.element(t).unwrap()).find(|task| string_id(task, "name") == name).unwrap();
            flag_badges(&task).map(|(_, label, _)| label).collect::<Vec<_>>()
        };
        assert_eq!(badges("tasks_4"), ["L+", "X"]);
        assert_eq!(badges("gate_banshees"), ["G"]);
        assert!(badges("tasks_3").is_empty());
    }

    /// A task's flag badges sit at its Task cell's right end, past its
    /// name, inside the cell: m10's tasks_4 shows L+ then X.
    #[test]
    fn flag_badges_sit_centred_in_the_flags_column() {
        let Some(tag) = m10() else { return };
        let mut state = ObjectivesViewState { active: true, objective: 13, ..Default::default() };
        let (_, painted) = run_painted(&egui::Context::default(), &tag, &mut state, vec![Vec::new(); 2], egui::Modifiers::NONE, (TaskDensity::Standard, true, true));
        let root = tag.root();
        let objective = root.field(obj::OBJECTIVES_BLOCK).unwrap().as_block().unwrap().element(13).unwrap();
        let tasks = objective.field("tasks").unwrap().as_block().unwrap();
        let t = (0..tasks.len()).find(|&t| string_id(&tasks.element(t).unwrap(), "name") == "tasks_4").unwrap();
        let row = state.rows.iter().find(|row| row.0 == t).unwrap().1;
        let cell = ColumnLayout::full(true).rects(row)[FLAGS_COLUMN].unwrap();
        let badges: Vec<egui::Rect> = painted
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if matches!(text.galley.job.text.as_str(), "L+" | "X") && cell.y_range().contains(text.pos.y) => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(badges.len(), 2, "L+ and X");
        let (left, right) = (badges[0].left().min(badges[1].left()), badges[0].right().max(badges[1].right()));
        assert!(cell.left() < left && right < cell.right(), "{left} {right} {cell:?}");
        assert!(((left + right) / 2.0 - cell.center().x).abs() < 4.0, "centred: {left} {right} {cell:?}");
        // Four badges, the most a task carries at once, fit the column.
        assert!(4.0 * FLAG_BADGE_SIZE + 3.0 * FLAG_BADGE_GAP < cell.width());
    }

    fn click(pos: egui::Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], Vec::new()]
    }

    #[test]
    fn clicking_the_selected_name_renames_it_in_place() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let name = rects(&state, 1).1.center();
        // The first click selects meadow_start, the second opens its name.
        run(&tag, &mut state, click(name));
        assert_eq!(state.selected, Some(1));
        assert!(state.renaming.is_none());
        run(&tag, &mut state, click(name));
        assert!(state.renaming.as_ref().is_some_and(|r| (r.0, r.1, r.2.as_str()) == (2, 1, "meadow_start")));
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = vec![
            Vec::new(),
            vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            vec![egui::Event::Text("meadow_hold".into())],
            vec![enter],
            Vec::new(),
        ];
        // Each run is a fresh egui context: ask for focus again in this one.
        if let Some(renaming) = state.renaming.as_mut() {
            renaming.3 = false;
        }
        let (_, pending) = run_all(&tag, &mut state, frames);
        assert!(state.renaming.is_none());
        let (path, input) = pending.last().expect("a name edit");
        assert!(path.contains("[2]/tasks") && path.contains("[1]/name"), "{path}");
        assert_eq!(input, "meadow_hold");
    }

    #[test]
    fn the_task_table_is_left_of_the_selected_task() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(1);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        // Rows stack down the table.
        let tops: Vec<f32> = state.rows.iter().map(|row| row.1.top()).collect();
        assert!(tops.windows(2).all(|w| w[1] > w[0]), "{tops:?}");
    }

    #[test]
    fn a_task_is_not_dropped_into_itself() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        // gate_banshees onto its own child tasks_4.
        let from = rects(&state, 2).1.center();
        let to = rects(&state, 4).0.center();
        assert!(run(&tag, &mut state, drag(from, to)).is_empty());
    }

    /// Every row's cells sit in the header's columns, however deep the row
    /// is or however long its name.
    #[test]
    fn rows_line_up_with_the_header() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let lefts: Vec<f32> = state.rows.iter().map(|row| row.1.left()).collect();
        let widths: Vec<f32> = state.rows.iter().map(|row| row.1.width()).collect();
        assert!(lefts.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.5), "{lefts:?}");
        assert!(widths.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.5), "{widths:?}");
        // The task column is the same width on every row, nested or not.
        assert!(state.rows.iter().all(|row| (row.2.width() - COLUMNS[0].1).abs() < 0.5));
    }

    /// A task can be picked up anywhere along its row that isn't a control:
    /// here by the end of its Task cell, well right of its name.
    #[test]
    fn a_task_can_be_dragged_by_any_bare_part_of_its_row() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let (row, _) = rects(&state, 1);
        let task_cell = ColumnLayout::full(true).rects(row)[TASK_COLUMN].unwrap();
        let to = rects(&state, 0).0.center();
        let ops = run(&tag, &mut state, drag(task_cell.right_center() - egui::vec2(12.0, 0.0), to));
        assert_eq!(ops.last().map(|op| op.edit.clone()), Some(ObjectiveEdit::DropInto { task: 1, parent: 0 }));
    }

    /// The gap between two sibling blocks toggles whether they share a
    /// priority: tasks_4 (100) over tasks_3 (99) under gate_banshees.
    #[test]
    fn clicking_the_gap_between_blocks_toggles_their_tie() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let (upper, _) = rects(&state, 4);
        let (lower, _) = rects(&state, 3);
        // tasks_4 is at depth 1: its block is the second column of blocks.
        let x = upper.left() + BAR_STEP + 1.0 + BAR_WIDTH / 2.0;
        let seam = egui::pos2(x, (upper.bottom() + lower.top()) / 2.0);
        let ops = run(&tag, &mut state, click(seam));
        let edits: Vec<_> = ops.iter().map(|op| op.edit.clone()).collect();
        assert_eq!(edits, vec![ObjectiveEdit::ToggleTie { task: 4 }]);
        assert_eq!(state.selected, None, "the gap is not part of either row");
    }

    /// With Alt held, the line between two rows, past the priority blocks,
    /// inserts a new task there: below tasks_4, in its parent's list, and
    /// selects it.
    #[test]
    fn clicking_between_rows_inserts_a_task_there() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let (upper, _) = rects(&state, 4);
        let (lower, _) = rects(&state, 3);
        let between = egui::pos2(upper.center().x, (upper.bottom() + lower.top()) / 2.0);
        let ops = run_held(&tag, &mut state, quick_click(between), egui::Modifiers::ALT).0;
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let parent = tree.node(4).and_then(|n| n.parent);
        let at = tree.children(parent).iter().position(|&t| t == 4).unwrap() + 1;
        assert_eq!(edits(&ops), vec![ObjectiveEdit::AddTask { parent, at }]);
        assert_eq!(state.selected, Some(tree.len()), "the new task is selected");
    }

    /// Without Alt the gap between rows inserts nothing: like the card's
    /// padding, a click there selects nothing.
    #[test]
    fn clicks_on_the_tables_empty_parts_select_nothing() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        // Spaced rows, so there is a gap between them.
        let spaced = |state: &mut ObjectivesViewState, frames| {
            run_painted(&egui::Context::default(), &tag, state, frames, egui::Modifiers::NONE, (TaskDensity::Standard, true, true)).0.0
        };
        spaced(&mut state, vec![Vec::new(); 2]);
        let (upper, _) = rects(&state, 4);
        let (lower, _) = rects(&state, 3);
        assert!(lower.top() - upper.bottom() > 2.0, "a gap");
        let between = egui::pos2(upper.center().x, (upper.bottom() + lower.top()) / 2.0);
        let padding = egui::pos2(upper.left() - 8.0, upper.center().y);
        for blank in [between, padding] {
            state.select_only(4);
            let ops = spaced(&mut state, quick_click(blank));
            assert!(ops.is_empty(), "nothing inserted at {blank:?}");
            assert_eq!(state.selected, None, "deselected at {blank:?}");
        }
    }

    /// Escape selects nothing with the pointer over the table, without a
    /// click on a row first.
    #[test]
    fn escape_over_the_table_selects_nothing() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let (row, _) = rects(&state, 4);
        state.select_only(4);
        state.keyboard = false;
        run(&tag, &mut state, vec![vec![egui::Event::PointerMoved(row.center())], vec![key(egui::Key::Escape, egui::Modifiers::NONE)], Vec::new()]);
        assert_eq!(state.selected, None);
    }

    /// Several moving tasks land together, in the table's order: above a
    /// row, below it, or as its last children; never into one of them.
    #[test]
    fn several_tasks_drop_together_in_order() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let tops = tree.children(None).to_vec();
        assert_eq!(tops.len(), 3, "{tops:?}");
        // Picked out of order, moved in the table's.
        let moving = moving_tasks(&tree, &[tops[2], tops[1]], tops[2]);
        assert_eq!(moving, vec![tops[1], tops[2]]);
        assert_eq!(moving_tasks(&tree, &[tops[2], tops[1]], tops[0]), vec![tops[0]], "an unselected row moves alone");
        let applied = |spot, target| {
            let mut sim = tree.clone();
            for edit in plan_drop(&tree, &moving, target, spot, false).unwrap() {
                match edit {
                    ObjectiveEdit::DropBetween { task, parent, at } => sim.move_between(task, parent, at).map(|_| ()).unwrap(),
                    ObjectiveEdit::DropInto { task, parent } => sim.move_into(task, parent).map(|_| ()).unwrap(),
                    other => panic!("{other:?}"),
                }
            }
            sim
        };
        let before = applied(DropSpot::Before, tops[0]);
        assert_eq!(before.children(None)[..3], [tops[1], tops[2], tops[0]]);
        // Below the first, from below it: where they were, in order.
        let after = applied(DropSpot::After, tops[0]);
        assert_eq!(after.children(None)[..3], [tops[0], tops[1], tops[2]]);
        let onto = applied(DropSpot::Onto, tops[0]);
        assert!(onto.children(Some(tops[0])).ends_with(&[tops[1], tops[2]]));
        assert!(plan_drop(&tree, &moving, tops[1], DropSpot::Before, false).is_none(), "not onto itself");
    }

    /// Dragging one of several selected rows moves them all, and they stay
    /// selected.
    #[test]
    fn dragging_a_selected_row_moves_the_whole_selection() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let tops = tree.children(None).to_vec();
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        state.select_all_of([tops[1], tops[2]]);
        state.keyboard = true;
        let from = rects(&state, tops[2]).1.center();
        let target = rects(&state, tops[0]).0;
        // Near the top of the row: before it.
        let to = egui::pos2(target.center().x, target.top() + 3.0);
        let ops = run(&tag, &mut state, drag(from, to));
        let expected = plan_drop(&tree, &[tops[1], tops[2]], tops[0], DropSpot::Before, false).unwrap();
        assert_eq!(edits(&ops), expected);
        assert_eq!(state.picked_tasks(), { let mut both = vec![tops[1], tops[2]]; both.sort_unstable(); both });
    }

    /// With tasks copied, the menu's Insert entries put them in: below the
    /// task as Paste does, or above it, below the sibling before it; above
    /// a list's first task they go below it and move up to the start.
    #[test]
    fn copied_tasks_insert_above_or_below() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let tops = tree.children(None).to_vec();
        let apply = |state: &mut ObjectivesViewState, action| {
            let mut ops = Vec::new();
            with_test_edit_context(|edit| {
                edit.structure_locked = false;
                state.task_action = Some(action);
                apply_task_action(&tag, &tree, state, edit);
                ops = edit.ops.objective_ops.clone();
            });
            edits(&ops)
        };
        let copied = || {
            let mut state = page_on_airsupport_cov();
            state.clipboard = Some(CopiedTasks(obj::copy_tasks(&tag, 2, &[tops[2]]).unwrap().into()));
            state
        };
        let mut state = copied();
        state.select_only(tops[2]);
        match apply(&mut state, TaskAction::PasteAbove).as_slice() {
            [ObjectiveEdit::PasteTasks { place, .. }] => assert_eq!(*place, obj::PastePlace::After(Some(tops[1]))),
            other => panic!("{other:?}"),
        }
        let mut state = copied();
        state.select_only(tops[2]);
        match apply(&mut state, TaskAction::Paste).as_slice() {
            [ObjectiveEdit::PasteTasks { place, .. }] => assert_eq!(*place, obj::PastePlace::After(Some(tops[2]))),
            other => panic!("{other:?}"),
        }
        let mut state = copied();
        state.select_only(tops[0]);
        match apply(&mut state, TaskAction::PasteAbove).as_slice() {
            [ObjectiveEdit::PasteTasks { place, .. }, ObjectiveEdit::DropBetween { task, parent, at }] => {
                assert_eq!(*place, obj::PastePlace::After(Some(tops[0])));
                assert_eq!((*task, *parent, *at), (tree.len(), None, 0));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(state.picked_tasks(), vec![tree.len()]);
    }

    /// The Conditions box's popped-out editor: Enter saves what was typed
    /// as the task's script.
    #[test]
    fn the_popped_out_script_editor_saves_on_enter() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        state.script_popout = Some((2, 0, egui::Rect::NOTHING, egui::Rect::NOTHING));
        let frames = vec![
            Vec::new(),
            vec![key(egui::Key::A, egui::Modifiers::COMMAND)],
            vec![egui::Event::Text("(= 1 1)".into())],
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        ];
        let ops = run(&tag, &mut state, frames);
        assert_eq!(edits(&ops), vec![ObjectiveEdit::SetActivationScript { task: 0, source: "(= 1 1)".into() }]);
        assert!(state.script_popout.is_none(), "Enter closes it");
    }

    /// Escape in the popped-out editor cancels the edit and nothing else:
    /// the task stays selected (Escape on the table clears the selection).
    #[test]
    fn escape_in_the_script_editor_keeps_the_selection() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.keyboard = true;
        state.selected = Some(0);
        state.script_popout = Some((2, 0, egui::Rect::NOTHING, egui::Rect::NOTHING));
        let frames = vec![
            Vec::new(),
            vec![egui::Event::Text(" x".into())],
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            Vec::new(),
        ];
        let ops = run(&tag, &mut state, frames);
        assert!(edits(&ops).is_empty(), "{ops:?}");
        assert!(state.script_popout.is_none(), "Escape closes it");
        assert_eq!(state.selected, Some(0), "the task stays selected");
    }

    /// As on screen: click the box, type at the end, then a quick click on
    /// another row. The text is saved to the first task.
    #[test]
    fn typing_then_clicking_another_row_saves_the_script() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.keyboard = true;
        state.selected = Some(0);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let quick = |at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![vec![egui::Event::PointerMoved(at)], vec![button(true), button(false)], Vec::new()]
        };
        let at = state.conditions_box.expect("drawn").center();
        run(&tag, &mut state, quick(at));
        assert!(state.script_popout.is_some(), "open");
        let frames = vec![
            vec![key(egui::Key::End, egui::Modifiers::NONE)],
            vec![egui::Event::Text(" x".into())],
            Vec::new(),
        ];
        run(&tag, &mut state, frames);
        let typed = state.script_draft.as_ref().map(|(.., d)| d.clone()).unwrap_or_default();
        assert!(typed.ends_with(" x"), "{typed:?}");
        let at = rects(&state, 1).1.center();
        let ops = run(&tag, &mut state, quick(at));
        assert_eq!(edits(&ops), vec![ObjectiveEdit::SetActivationScript { task: 0, source: typed }]);
        assert_eq!(state.selected, Some(1));
    }

    /// With the editor closed, the box shows the script as stored, not an
    /// old draft (after an undo, say).
    #[test]
    fn the_closed_conditions_box_shows_the_stored_script() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        state.script_draft = Some((2, 0, "stale".into()));
        run(&tag, &mut state, vec![Vec::new()]);
        let stored = obj::activation_script(&tag, 2, 0).map(|(source, _)| source).unwrap_or_default();
        assert_eq!(state.script_draft.map(|(.., draft)| draft), Some(stored));
    }

    /// A click on the Conditions box pops the editor out, and it stays out.
    #[test]
    fn clicking_the_conditions_box_pops_out_the_editor() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = state.conditions_box.expect("drawn").center();
        let mut frames = click(at);
        frames.extend([Vec::new(), Vec::new()]);
        run(&tag, &mut state, frames);
        assert!(state.script_popout.is_some_and(|(o, t, ..)| (o, t) == (2, 0)), "{:?}", state.script_popout);

        // A quick click, pressed and let go within one frame.
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = vec![vec![egui::Event::PointerMoved(at)], vec![button(true), button(false)], Vec::new(), Vec::new()];
        run(&tag, &mut state, frames);
        assert!(state.script_popout.is_some_and(|(o, t, ..)| (o, t) == (2, 0)), "quick: {:?}", state.script_popout);
    }

    /// A click on another task's row while the editor is out saves the text
    /// to the task it was typed for, then selects the other task.
    #[test]
    fn a_click_on_another_row_saves_the_script_to_its_own_task() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        state.selected = Some(0);
        state.script_popout = Some((2, 0, egui::Rect::NOTHING, egui::Rect::NOTHING));
        run(&tag, &mut state, vec![Vec::new(); 2]);
        assert!(state.script_popout.is_some_and(|(.., cell, area)| cell.is_positive() && area.is_positive()));
        if let Some(draft) = state.script_draft.as_mut() {
            draft.2 = "(= 2 2)".into();
        }
        let at = rects(&state, 1).1.center();
        let ops = run(&tag, &mut state, click(at));
        assert_eq!(edits(&ops), vec![ObjectiveEdit::SetActivationScript { task: 0, source: "(= 2 2)".into() }]);
        assert_eq!(state.selected, Some(1));
        assert!(state.script_popout.is_none());
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn edits(ops: &[ObjectiveOp]) -> Vec<ObjectiveEdit> {
        ops.iter().map(|op| op.edit.clone()).collect()
    }

    /// Rows of obj_airsupport_cov top down: gate_banshees 2, tasks_4 4,
    /// tasks_3 3, meadow_fallback 0, meadow_start 1. Ctrl+click adds rows;
    /// Shift+click takes the run from the last plain click; Ctrl+D
    /// duplicates them all and selects the copies.
    #[test]
    fn several_tasks_are_selected_and_duplicated() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let name = |state: &ObjectivesViewState, task| rects(state, task).1.center();
        let at = name(&state, 2);
        run(&tag, &mut state, click(at));
        let at = name(&state, 0);
        run_held(&tag, &mut state, click(at), egui::Modifiers::COMMAND);
        assert_eq!(state.picked_tasks(), vec![0, 2]);
        // Shift+click on tasks_4: the run from the last click without Shift
        // (meadow_fallback) to it, in place of what was selected.
        let at = name(&state, 4);
        run_held(&tag, &mut state, click(at), egui::Modifiers::SHIFT);
        assert_eq!(state.picked_tasks(), vec![0, 3, 4], "meadow_fallback up to tasks_4, as drawn");
        // Ctrl+click takes one back out.
        let at = name(&state, 3);
        run_held(&tag, &mut state, click(at), egui::Modifiers::COMMAND);
        assert_eq!(state.picked_tasks(), vec![0, 4]);

        let ops = run(&tag, &mut state, vec![vec![key(egui::Key::D, egui::Modifiers::COMMAND)]]);
        assert_eq!(edits(&ops), vec![ObjectiveEdit::DuplicateTasks { tasks: vec![0, 4] }]);
        assert_eq!(state.picked_tasks(), vec![5, 6], "the copies are selected");
    }

    /// With tasks selected, Add duplicates them, as Sapien's Add copies the
    /// selected task; with none, it adds a new task.
    #[test]
    fn add_duplicates_the_selection_or_adds_a_task() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, 1).1.center();
        run(&tag, &mut state, click(at));
        // Escape: nothing selected, so Add adds.
        run(&tag, &mut state, vec![vec![key(egui::Key::Escape, egui::Modifiers::NONE)], Vec::new()]);
        assert!(state.picked_tasks().is_empty());
        let ctx_ops = |state: &mut ObjectivesViewState| {
            let mut state_ops = Vec::new();
            with_test_edit_context(|edit| {
                edit.structure_locked = false;
                let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
                add_or_duplicate(&tree, state, edit);
                state_ops = edit.ops.objective_ops.clone();
            });
            state_ops
        };
        assert_eq!(edits(&ctx_ops(&mut state)), vec![ObjectiveEdit::AddTask { parent: None, at: usize::MAX }]);
        state.select_only(1);
        assert_eq!(edits(&ctx_ops(&mut state)), vec![ObjectiveEdit::DuplicateTasks { tasks: vec![1] }]);
    }

    /// A right-click outside the selection selects that task alone; inside
    /// it, the selection stays for the menu to act on.
    #[test]
    fn a_right_click_picks_what_the_task_menu_acts_on() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let right_click = |at| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            vec![vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], Vec::new()]
        };
        let at = rects(&state, 2).1.center();
        run(&tag, &mut state, click(at));
        let at = rects(&state, 3).1.center();
        run_held(&tag, &mut state, click(at), egui::Modifiers::COMMAND);
        let at = rects(&state, 2).1.center();
        run(&tag, &mut state, right_click(at));
        assert_eq!(state.picked_tasks(), vec![2, 3], "inside the selection");
        let at = rects(&state, 1).1.center();
        run(&tag, &mut state, right_click(at));
        assert_eq!(state.picked_tasks(), vec![1], "outside it");
    }

    /// The menu's priority entries: Same Priority as Task Above joins the
    /// task's block to the one above it, and Own Priority splits it from
    /// both neighbours, for every selected task at once.
    #[test]
    fn the_task_menu_links_and_unlinks_priorities() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let apply = |picked: &[usize], action| {
            let mut state = page_on_airsupport_cov();
            for &t in picked {
                state.picked.insert(t);
            }
            state.selected = picked.first().copied();
            let mut ops = Vec::new();
            with_test_edit_context(|edit| {
                state.task_action = Some(action);
                apply_task_action(&tag, &tree, &mut state, edit);
                ops = edit.ops.objective_ops.clone();
            });
            edits(&ops)
        };
        // tasks_3 sits below tasks_4 at its own priority (99 under 100).
        assert_eq!(tree.tie_below(4), Some((3, false)));
        assert_eq!(apply(&[3], TaskAction::LinkAbove), vec![ObjectiveEdit::ToggleTie { task: 4 }]);
        assert!(apply(&[3], TaskAction::OwnPriority).is_empty(), "already on its own");
        assert!(tie_toggles(&tree, &[3], TiePick::Own).is_empty());
        // Once tied, Own Priority splits them again, from either task.
        let mut tied = tree.clone();
        tied.toggle_tie(4).unwrap();
        assert_eq!(tie_toggles(&tied, &[3], TiePick::Own), vec![4]);
        assert_eq!(tie_toggles(&tied, &[4], TiePick::Own), vec![4]);
        assert!(tie_toggles(&tied, &[3], TiePick::LinkAbove).is_empty(), "already linked");
        // Both selected: the one seam between them, once.
        assert_eq!(tie_toggles(&tied, &[3, 4], TiePick::Own), vec![4]);
        // The first in a list has nothing above to link to.
        let first = tree.children(None)[0];
        assert!(tie_toggles(&tree, &[first], TiePick::LinkAbove).is_empty());
    }

    /// What the task menu's own entries do: insert beside the task, add a
    /// child under it, cut, and rename (F2 too).
    #[test]
    fn the_task_menu_inserts_adds_cuts_and_renames() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let task = 2;
        let parent = tree.node(task).unwrap().parent;
        let at = tree.children(parent).iter().position(|&sibling| sibling == task).unwrap();
        let apply = |state: &mut ObjectivesViewState, action| {
            let mut ops = Vec::new();
            with_test_edit_context(|edit| {
                edit.structure_locked = false;
                state.task_action = Some(action);
                apply_task_action(&tag, &tree, state, edit);
                ops = edit.ops.objective_ops.clone();
            });
            edits(&ops)
        };
        let mut state = page_on_airsupport_cov();
        state.select_only(task);
        assert_eq!(apply(&mut state, TaskAction::InsertAbove), vec![ObjectiveEdit::AddTask { parent, at }]);
        assert_eq!(state.picked_tasks(), vec![tree.len()], "the new task is selected");
        state.select_only(task);
        assert_eq!(apply(&mut state, TaskAction::InsertBelow), vec![ObjectiveEdit::AddTask { parent, at: at + 1 }]);
        state.select_only(task);
        assert_eq!(
            apply(&mut state, TaskAction::AddChild),
            vec![ObjectiveEdit::AddTask { parent: Some(task), at: usize::MAX }]
        );
        state.select_only(task);
        assert!(apply(&mut state, TaskAction::Cut).is_empty(), "a cut waits for its paste");
        // A cut takes the task's children along.
        let subtree = subtrees(&tree, &[task]);
        assert_eq!(state.clipboard.as_ref().unwrap().0.len(), subtree.len(), "cut copies first");
        assert!(state.marked.as_ref().is_some_and(|mark| mark.cut && mark.tasks == subtree));
        state.select_only(task);
        assert!(apply(&mut state, TaskAction::Rename).is_empty());
        assert!(matches!(state.renaming, Some((2, 2, _, false))), "{:?}", state.renaming);

        // F2 renames, and Ctrl+X cuts, from the keyboard.
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, task).1.center();
        run(&tag, &mut state, click(at));
        run(&tag, &mut state, vec![vec![key(egui::Key::F2, egui::Modifiers::NONE)]]);
        assert!(matches!(state.renaming, Some((2, 2, _, _))), "{:?}", state.renaming);
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, task).1.center();
        run(&tag, &mut state, click(at));
        let ops = run(&tag, &mut state, vec![vec![egui::Event::Cut]]);
        assert!(edits(&ops).is_empty(), "Ctrl+X waits for the paste too");
        assert!(state.marked.as_ref().is_some_and(|mark| mark.cut));
    }

    /// A cut task stays until it is pasted: within its objective the paste
    /// then drops it below the selected task, as a drag would, numbering
    /// nothing afresh (so whatever names it still does), and selects it.
    /// The cut is then over.
    #[test]
    fn a_cut_moves_its_tasks_when_pasted() {
        let Some(tag) = m10() else { return };
        let tree = obj::read_task_tree(obj::objective(&tag, 2).unwrap()).unwrap();
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, 1).1.center();
        run(&tag, &mut state, click(at));
        assert!(run(&tag, &mut state, vec![vec![egui::Event::Cut], Vec::new()]).is_empty());
        let at = rects(&state, 3).1.center();
        run(&tag, &mut state, click(at));
        let ops = run(&tag, &mut state, vec![vec![egui::Event::Paste(String::new())]]);
        let parent = tree.node(3).and_then(|n| n.parent);
        let below = tree.children(parent).iter().position(|&t| t == 3).unwrap() + 1;
        assert_eq!(edits(&ops), vec![ObjectiveEdit::DropBetween { task: 1, parent, at: below }]);
        let moved: Vec<usize> = (0..tree.len()).filter(|&t| tree.is_within(t, 1)).collect();
        assert_eq!(state.picked_tasks(), moved, "the moved tasks stay selected, numbered as before");
        assert!(state.marked.is_none() && state.clipboard.is_none(), "the move is done");
    }

    /// Cutting a task with tasks under it takes them along: the cut marks
    /// the whole subtree, and pasted in another objective the move takes
    /// every one of them, not only the task picked.
    #[test]
    fn a_cut_parent_takes_its_children_along() {
        let Some(tag) = m10() else { return };
        let (o, parent) = (0..obj::objective_count(&tag))
            .find_map(|o| {
                let tree = obj::read_task_tree(obj::objective(&tag, o)?).ok()?;
                Some((o, (0..tree.len()).find(|&t| !tree.children(Some(t)).is_empty())?))
            })
            .expect("an objective with a parent task");
        let tree = obj::read_task_tree(obj::objective(&tag, o).unwrap()).unwrap();
        let subtree: Vec<usize> = (0..tree.len()).filter(|&t| tree.is_within(t, parent)).collect();
        assert!(subtree.len() > 1, "control: the parent has children");
        let mut state = page_on_airsupport_cov();
        state.objective = o;
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, parent).1.center();
        run(&tag, &mut state, click(at));
        assert_eq!(state.picked_tasks(), vec![parent], "control: only the parent picked");
        run(&tag, &mut state, vec![vec![egui::Event::Cut], Vec::new()]);
        assert!(state.marked.as_ref().is_some_and(|mark| mark.cut && mark.tasks == subtree), "the cut marks the subtree");
        assert_eq!(state.clipboard.as_ref().map(|copies| copies.0.len()), Some(subtree.len()));
        // Into another objective, at the end of its top level.
        let to = (0..obj::objective_count(&tag)).find(|&other| other != o).unwrap();
        state.objective = to;
        state.clear_selection();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let ops = run(&tag, &mut state, vec![vec![egui::Event::Paste(String::new())]]);
        assert_eq!(
            ops.iter().map(|op| (op.objective, op.edit.clone())).collect::<Vec<_>>(),
            vec![(o, ObjectiveEdit::MoveTasksTo { tasks: subtree, to, place: obj::PastePlace::After(None) })]
        );
    }

    /// A cut can't be pasted onto itself, and Escape ends it, leaving the
    /// tasks where they were.
    #[test]
    fn a_cut_is_not_pasted_onto_itself_and_escape_ends_it() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, 1).1.center();
        run(&tag, &mut state, click(at));
        run(&tag, &mut state, vec![vec![egui::Event::Cut], Vec::new()]);
        assert!(run(&tag, &mut state, vec![vec![egui::Event::Paste(String::new())]]).is_empty());
        assert!(state.marked.is_some(), "still pending");
        run(&tag, &mut state, vec![vec![key(egui::Key::Escape, egui::Modifiers::NONE)], Vec::new()]);
        assert!(state.marked.is_none(), "Escape ends the cut");
        assert_eq!(state.picked_tasks(), vec![1], "and leaves the selection for a second Escape");
    }

    /// Ctrl+C copies the selection; Ctrl+V pastes it below the selected
    /// task. Delete deletes every selected task.
    #[test]
    fn copy_paste_and_delete_act_on_the_selection() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let at = rects(&state, 2).1.center();
        run(&tag, &mut state, click(at));
        let at = rects(&state, 3).1.center();
        run_held(&tag, &mut state, click(at), egui::Modifiers::COMMAND);
        assert!(run(&tag, &mut state, vec![vec![egui::Event::Copy], Vec::new()]).is_empty());
        let copied: Vec<usize> = state.clipboard.as_ref().unwrap().0.iter().map(|copy| copy.source).collect();
        assert_eq!(copied, vec![2, 3], "in display order");
        assert!(state.marked.as_ref().is_some_and(|mark| !mark.cut && mark.tasks == vec![2, 3]), "marked as copied");

        let at = rects(&state, 1).1.center();
        run(&tag, &mut state, click(at));
        let ops = run(&tag, &mut state, vec![vec![egui::Event::Paste(String::new())]]);
        match edits(&ops).as_slice() {
            [ObjectiveEdit::PasteTasks { place, copies }] => {
                assert_eq!(*place, obj::PastePlace::After(Some(1)));
                assert_eq!(copies.0.len(), 2);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(state.picked_tasks(), vec![5, 6]);

        state.select_all_of([0, 1]);
        let ops = run(&tag, &mut state, vec![vec![key(egui::Key::Delete, egui::Modifiers::NONE)], Vec::new()]);
        assert_eq!(edits(&ops), vec![ObjectiveEdit::DeleteTasks { tasks: vec![0, 1] }]);
        assert!(state.picked_tasks().is_empty());
    }

    /// Several tasks cut together land below the selected one, in order.
    #[test]
    fn several_cut_tasks_land_in_order() {
        let Some(tag) = m10() else { return };
        let mut tried = 0;
        for o in 0..obj::objective_count(&tag) {
            let Ok(tree) = obj::read_task_tree(obj::objective(&tag, o).unwrap()) else { continue };
            let top = tree.children(None).to_vec();
            if top.len() < 4 { continue }
            for (a, b, t) in [(0, 2, 3), (1, 3, 0), (0, 3, 1), (2, 3, 0)] {
                let (a, b, target) = (top[a], top[b], top[t]);
                let mut state = page_on_airsupport_cov();
                state.objective = o;
                run(&tag, &mut state, vec![Vec::new(); 2]);
                let at = rects(&state, a).1.center();
                run(&tag, &mut state, click(at));
                state.select_all_of([a, b]);
                run(&tag, &mut state, vec![vec![egui::Event::Cut], Vec::new()]);
                assert!(state.marked.is_some(), "control: cut pending");
                state.select_only(target);
                let ops = run(&tag, &mut state, vec![vec![egui::Event::Paste(String::new())]]);
                let mut sim = tree.clone();
                for edit in edits(&ops) {
                    let ObjectiveEdit::DropBetween { task, parent, at } = edit else { panic!("{edit:?}") };
                    sim.drop_between(task, parent, at).expect("a legal drop");
                }
                let mut want: Vec<usize> = top.iter().copied().filter(|t| *t != a && *t != b).collect();
                let at = want.iter().position(|t| *t == target).unwrap() + 1;
                want.splice(at..at, [a, b]);
                assert_eq!(sim.children(None).to_vec(), want, "objective {o}: {a},{b} below {target}");
                tried += 1;
            }
        }
        assert!(tried > 0);
    }
}
