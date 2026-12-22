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
use blam_tags::objectives::{self as obj, TaskTree};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use std::collections::{HashMap, HashSet};

const SCENARIO_GROUP: u32 = u32::from_be_bytes(*b"scnr");
const OBJECTIVE_LIST_WIDTH: f32 = 220.0;
const ROW_HEIGHT: f32 = 26.0;
/// The space between a task row's box and the controls in it, above and
/// below.
const ROW_INSET: f32 = 3.0;
/// The height of a task row's controls: the row less its insets, so they sit
/// inside its box.
const CONTROL_HEIGHT: f32 = ROW_HEIGHT - 2.0 * ROW_INSET;
/// The space between a task row's last column and the right of its box.
const ROW_END_PAD: f32 = 6.0;
/// The space between two task rows.
const ROW_GAP: f32 = 8.0;
/// The selected task's fields, to the right of the task table.
const PROPERTIES_MIN_WIDTH: f32 = 320.0;
/// The task fields panel's width beside the table in the 3D view's window.
const COMPACT_FIELDS_WIDTH: f32 = 300.0;
/// The least width a narrowed dropdown's list opens at.
const COMPACT_POPUP_WIDTH: f32 = 150.0;
/// One priority-block column per depth: Sapien's coloured blocks left of the
/// task names, one column per level of nesting.
const BAR_STEP: f32 = 12.0;
const BAR_WIDTH: f32 = 8.0;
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
    /// What the pointer is over this frame that the hint line explains (a
    /// gap between two blocks), shown next frame.
    hint: Option<&'static str>,
    hint_next: Option<&'static str>,
    /// The bottom of the last task row drawn: a click in the table below it
    /// selects nothing.
    rows_bottom: f32,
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
    /// Drawn this frame in the 3D view's floating window rather than the
    /// page's tab: narrower columns, the fields panel beside the table or
    /// below it, and no objective list (the 3D view's Hierarchy picks it).
    compact: bool,
    /// Folders made here this session. A folder records no tree of its own,
    /// so the objectives tree shows the folders objectives are in, and these
    /// while they are still empty.
    new_folders: Vec<usize>,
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
    objective: usize,
    task: usize,
}

/// Where a dragged row would land on the row under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropSpot {
    Before,
    After,
    Onto,
}

/// The Tag Fields | Objectives tabs over a scenario.
pub(in crate::app) fn draw_objectives_tabs(ui: &mut Ui, state: &mut ObjectivesViewState) {
    draw_preview_panel_toggle(ui, &mut state.active, false, true, "AI Objectives", ButtonIcon::Group);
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

/// Short markers for the flags Sapien shows as overlays and outlines.
fn flag_markers(task: &blam_tags::TagStruct<'_>) -> (String, String) {
    let mut marks = Vec::new();
    let mut tips = Vec::new();
    for (name, mark, tip) in [
        ("latch ON", "L+", "Latch on: once active, stays active"),
        ("latch OFF", "L-", "Latch off: once inactive, stays inactive"),
        ("gate", "G", "Gate: holds no actors itself; its children do"),
        ("single use", "1", "Single use"),
        ("DISABLE", "X", "Disabled"),
    ] {
        if flag(task, "flags", name) {
            marks.push(mark);
            tips.push(tip);
        }
    }
    (marks.join(" "), tips.join("\n"))
}

/// Draw the Objectives page for `tag`.
pub(in crate::app) fn draw_objectives_page(
    ui: &mut Ui,
    tag: &TagFile,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let root = tag.root();
    let Some(objectives_field) = root.field(obj::OBJECTIVES_BLOCK) else {
        ui.label(RichText::new("This scenario has no AI objectives block.").color(subtle_dark()));
        return;
    };
    let objectives_path = append_field_path_for("", &objectives_field);
    let count = obj::objective_count(tag);
    state.objective = state.objective.min(count.saturating_sub(1));

    state.compact = false;
    let page = ui
        .horizontal_top(|ui| {
            if state.list_folded {
                if icon_button(ui, ButtonIcon::Right, "Show the objectives", true, text_dark()).clicked() {
                    state.list_folded = false;
                }
            } else {
                ui.vertical(|ui| {
                    ui.set_width(OBJECTIVE_LIST_WIDTH);
                    draw_objective_list(ui, tag, state, edit);
                });
            }
            ui.separator();
            ui.vertical(|ui| {
                if count == 0 {
                    ui.label(RichText::new("The scenario has no AI objectives. Make one with New objective.").color(subtle_dark()));
                } else {
                    draw_objective(ui, tag, &objectives_path, state, edit);
                }
            });
        })
        .response;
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
    let root = tag.root();
    let Some(objectives_field) = root.field(obj::OBJECTIVES_BLOCK) else {
        ui.label(RichText::new("This scenario has no AI objectives block.").color(subtle_dark()));
        return;
    };
    let objectives_path = append_field_path_for("", &objectives_field);
    let count = obj::objective_count(tag);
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
    ui.horizontal(|ui| {
        ui.label(RichText::new("Objectives").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, ButtonIcon::Left, "Fold the objectives away, giving the task fields their room", true, text_dark())
                .clicked()
            {
                state.list_folded = true;
            }
        });
    });
    if structural {
        ui.horizontal(|ui| {
            let max = obj::max_objectives(tag);
            if icon_text_button(ui, ButtonIcon::Add, "New objective", count < max)
                .on_hover_text("Make an objective: you pick its name, zone and folder.")
                .on_disabled_hover_text(format!("The scenario has the most objectives it can have ({max})."))
                .clicked()
            {
                state.dialog = Some(new_objective_dialog(tag, state, has_folders));
            }
            if has_folders
                && icon_text_button(ui, ButtonIcon::Add, "New folder", true)
                    .on_hover_text("Make a folder to sort objectives into.")
                    .clicked()
            {
                state.dialog = Some(ListDialog::NewFolder { name: String::new(), focused: false });
            }
        });
    }
    ScrollArea::vertical().id_salt("objective_list").auto_shrink([false, false]).show(ui, |ui| {
        if !has_folders {
            for o in 0..count {
                objective_entry(ui, tag, state, o, structural, &mut action);
            }
            list_background(ui, tag, structural, &mut action);
            return;
        }
        let folders = tree_folders(tag, state);
        for &f in &folders {
            let name = obj::editor_folder_name(tag, f).unwrap_or_default();
            let members: Vec<usize> = (0..count).filter(|&o| obj::objective_folder(tag, o) == Some(f)).collect();
            egui::CollapsingHeader::new(if name.is_empty() { format!("folder {f}") } else { name })
                .id_salt(("objective_folder", f))
                .default_open(true)
                .show(ui, |ui| {
                    for &o in &members {
                        objective_entry(ui, tag, state, o, structural, &mut action);
                    }
                    if members.is_empty() {
                        ui.label(RichText::new("empty").color(subtle_dark()))
                            .on_hover_text("Put an objective in it with the folder box above its tasks.");
                    }
                });
        }
        // Objectives in no folder (or in one this list doesn't show) sit
        // under Objectives itself, after the folders.
        for o in (0..count).filter(|&o| obj::objective_folder(tag, o).is_none_or(|f| !folders.contains(&f))) {
            objective_entry(ui, tag, state, o, structural, &mut action);
        }
        list_background(ui, tag, structural, &mut action);
    });
    if let Some((o, action)) = action {
        objective_action(ui.ctx(), tag, state, edit, o, action);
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
    use crate::app::browser::context_menu_icon_button;
    let full = obj::objective_count(tag) >= obj::max_objectives(tag);
    let held = objective_clipboard(ui.ctx());
    let paste_label = match &held {
        Some(held) => format!("Paste {}…", held.copy.0.name),
        None => "Paste…".to_owned(),
    };
    let mut item = |ui: &mut Ui, enabled: bool, icon: ButtonIcon, text: &str, what: ObjectiveAction| {
        if ui.add_enabled_ui(enabled, |ui| context_menu_icon_button(ui, icon, text)).inner.clicked() {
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
            item(ui, structural && !full, ButtonIcon::Add, "New objective…", ObjectiveAction::NewObjective);
            if obj::objectives_have_folders(tag) {
                item(ui, structural, ButtonIcon::Add, "New folder…", ObjectiveAction::NewFolder);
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
    o: usize,
    structural: bool,
    action: &mut Option<(usize, ObjectiveAction)>,
) {
    let Some(objective) = obj::objective(tag, o) else { return };
    let tasks = objective.field("tasks").and_then(|f| f.as_block()).map_or(0, |b| b.len());
    let name = string_id(&objective, "name");
    let label = format!("{} ({tasks})", if name.is_empty() { format!("objective {o}") } else { name });
    let entry = ui.selectable_label(state.objective == o, label);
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
    let Some((_, text, focused)) = state.renaming_objective.as_mut() else {
        let label = ui.add(egui::Label::new(RichText::new(name).strong()).sense(Sense::click()));
        if edit.editable && !edit.structure_locked {
            let label = label.on_hover_cursor(egui::CursorIcon::Text).on_hover_text("Click to rename the objective.");
            if label.clicked() {
                state.renaming_objective = Some((o, name.to_owned(), false));
            }
        }
        return;
    };
    let response = ui.add(egui::TextEdit::singleline(text).desired_width(220.0));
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
    let modal = egui::Modal::new(edit.widget_id("objective_list_dialog")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let problem = match &mut dialog {
            ListDialog::NewFolder { name, focused } => {
                ui.heading("New folder");
                ui.add_space(6.0);
                ui.label("Name");
                let field = ui.add(egui::TextEdit::singleline(name).hint_text("folder name").desired_width(f32::INFINITY));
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
                ui.heading("New objective");
                ui.add_space(6.0);
                ui.label("Name");
                let field = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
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
                egui::ComboBox::from_id_salt("new_objective_zone")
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
                    folder_combo(ui, tag, "new_objective_folder", &folders, folder);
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
                ui.heading("Delete objective");
                ui.add_space(6.0);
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
                ui.heading("Copy objective");
                ui.add_space(6.0);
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
                    if ui.small_button("All").clicked() {
                        *keep = obj::ObjectivePaste::ALL;
                    }
                    if ui.small_button("None").clicked() {
                        *keep = obj::ObjectivePaste::default();
                    }
                });
                None
            }
            ListDialog::PasteObjective { name, zone, folder, focused } => {
                let held = objective_clipboard(ui.ctx());
                ui.heading("Paste objective");
                ui.add_space(6.0);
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
                let field = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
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
                    egui::ComboBox::from_id_salt("paste_objective_zone")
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
                    folder_combo(ui, tag, "paste_objective_folder", &folders, folder);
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
        ui.add_space(4.0);
        if let Some(problem) = &problem {
            ui.label(RichText::new(problem).color(error_text()));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let verb = match &dialog {
                ListDialog::DeleteObjective { .. } => "Delete",
                ListDialog::CopyObjective { .. } => "Copy",
                ListDialog::PasteObjective { .. } => "Paste",
                _ => "Create",
            };
            create = ui.add_enabled(problem.is_none(), egui::Button::new(verb)).clicked() || (enter && problem.is_none());
            cancel = ui.button("Cancel").clicked();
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
                queue(edit, *objective, ObjectiveEdit::DeleteObjective);
                // The next objective takes its place; the page clamps past the end.
                state.objective = *objective;
                state.renaming_objective = None;
                state.clear_selection();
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
}

/// A box picking one of the objectives tree's `folders`, or none.
fn folder_combo(ui: &mut Ui, tag: &TagFile, salt: impl std::hash::Hash + std::fmt::Debug, folders: &[usize], folder: &mut Option<usize>) {
    let name = |f: Option<usize>| match f {
        Some(f) => obj::editor_folder_name(tag, f).unwrap_or_else(|| format!("folder {f}")),
        None => "none".to_owned(),
    };
    egui::ComboBox::from_id_salt(salt).selected_text(name(*folder)).width(ui.available_width().min(220.0)).show_ui(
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
    state.picked.retain(|&t| t < task_count);
    if state.selected.is_some_and(|t| t >= task_count) {
        state.selected = None;
    }
    if state.anchor.is_some_and(|t| t >= task_count) {
        state.anchor = state.selected;
    }

    // Header: the objective's name and default zone, as Sapien's window
    // opens with.
    let zone_name = usize::try_from(objective.read_block_index("zone index"))
        .ok()
        .and_then(|z| tag.root().field("zones")?.as_block()?.element(z))
        .map(|zone| string_id(&zone, "name"))
        .unwrap_or_else(|| "none".to_owned());
    ui.horizontal(|ui| {
        objective_name(ui, tag, o, &string_id(&objective, "name"), state, edit);
        ui.label(RichText::new("zone:").color(subtle_dark()));
        let current = usize::try_from(objective.read_block_index("zone index")).ok();
        if edit.editable {
            let zones = obj::zone_names(tag);
            let mut zone = current;
            let shown = |z: Option<usize>| match z {
                Some(z) => zones.get(z).cloned().unwrap_or_else(|| format!("zone {z}")),
                None => "none".to_owned(),
            };
            let areas = obj::task_area_count(tag, o);
            let combo = egui::ComboBox::from_id_salt(("objective_zone_of", o)).selected_text(shown(zone)).width(160.0).show_ui(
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
        if obj::objectives_have_folders(tag) {
            ui.label(RichText::new("folder:").color(subtle_dark()));
            let current = obj::objective_folder(tag, o);
            if edit.editable {
                let mut folder = current;
                let folders = tree_folders(tag, state);
                ui.scope(|ui| {
                    ui.set_max_width(180.0);
                    folder_combo(ui, tag, ("objective_folder_of", o), &folders, &mut folder);
                });
                if folder != current {
                    queue(edit, o, ObjectiveEdit::SetFolder { folder });
                }
            } else {
                let name = current.and_then(|f| obj::editor_folder_name(tag, f)).unwrap_or_else(|| "none".to_owned());
                ui.label(RichText::new(name).color(subtle_dark()));
            }
        }
    });

    #[cfg(test)]
    state.rows.clear();
    let tree = match obj::read_task_tree(objective) {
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
            return;
        }
    };

    let structural = edit.editable && !edit.structure_locked;
    state.hint = state.hint_next.take();
    // A click outside the popped-out script editor keeps what was typed.
    // Taken here, before the table, whose rows a click could select: the
    // draft must be saved to the task it was typed for.
    if let Some((_, _, cell, area)) = state.script_popout
        && ui.input(|i| pressed_at(i).is_some_and(|p| !cell.contains(p) && !area.contains(p)))
    {
        keep_script_draft(tag, state, edit);
        state.script_popout = None;
    }
    draw_toolbar(ui, tag, &tree, state, edit, structural);
    if state.keyboard && edit.editable && !state.typing && !ui.ctx().egui_wants_keyboard_input() {
        handle_keys(ui, tag, &tree, state, edit, structural);
    }
    ui.add_space(4.0);

    if state.renaming.as_ref().is_some_and(|(ro, rt, ..)| *ro != o || *rt >= task_count) {
        state.renaming = None;
    }

    let root = tag.root();
    let visible = visible_rows(&tree, &state.collapsed);
    let kungfu = has_kungfu(&objective);
    let bars = ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_outer_margin + 4.0;
    let table = TaskTable { objective: &objective, tree: &tree, visible: &visible, tasks_path: &tasks_path, structural };
    if !state.compact {
        // The task table on the left, as wide as its rows (narrower when the
        // window is), and the selected task's fields in the rest.
        let columns = ColumnLayout::full(kungfu);
        let fit = columns.row_width() + bars;
        let table_width = fit.min((ui.available_width() - PROPERTIES_MIN_WIDTH).max(ui.available_width() * 0.5));
        ui.horizontal_top(|ui| {
            let size = egui::vec2(table_width, ui.available_height());
            draw_task_table(ui, size, &root, &table, columns, state, edit);
            ui.separator();
            ui.vertical(|ui| draw_fields_panel(ui, &table, state, edit));
        });
        return;
    }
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
        let height = (ui.available_height() * 0.5).max(4.0 * (ROW_HEIGHT + ROW_GAP));
        draw_task_table(ui, egui::vec2(room, height), &root, &table, columns, state, edit);
        ui.separator();
        draw_fields_panel(ui, &table, state, edit);
    }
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
        ScrollArea::both()
            .id_salt(("objective_tasks", o, compact))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Nothing in the table is text to select: a drag across it
                // moves a task.
                ui.style_mut().interaction.selectable_labels = false;
                // A little air between rows, so one task's cells don't run
                // into the next's. The priority blocks bridge it.
                ui.spacing_mut().item_spacing.y = ROW_GAP;
                draw_header_row(ui, &columns);
                state.rows_bottom = f32::NEG_INFINITY;
                let tasks = table.objective.field("tasks").and_then(|f| f.as_block());
                for (index, &(task, depth)) in table.visible.rows.iter().enumerate() {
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
                    };
                    draw_task_row(ui, &element, row, state, edit);
                }
                if table.tree.is_empty() {
                    ui.label(RichText::new("No tasks. Add one with Add task.").color(subtle_dark()));
                }
            });
    });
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
        draw_selected_task(ui, &element, &format!("{}[{task}]", table.tasks_path), o, task, state, edit);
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

fn delete_picked(state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let tasks = state.picked_tasks();
    if !tasks.is_empty() {
        queue(edit, state.objective, ObjectiveEdit::DeleteTasks { tasks });
        state.clear_selection();
    }
}

fn copy_picked(tag: &TagFile, state: &mut ObjectivesViewState) {
    let tasks = state.picked_tasks();
    if tasks.is_empty() {
        return;
    }
    if let Ok(copies) = obj::copy_tasks(tag, state.objective, &tasks) {
        state.clipboard = Some(CopiedTasks(copies.into()));
    }
}

/// Paste the copied tasks below the selected one, or at the end of the top
/// level, and select them.
fn paste(tree: &TaskTree, state: &mut ObjectivesViewState, edit: &mut FieldEditContext<'_>) {
    let Some(copies) = state.clipboard.clone() else { return };
    let count = copies.0.len();
    let place = obj::PastePlace::After(state.selected);
    queue(edit, state.objective, ObjectiveEdit::PasteTasks { place, copies });
    state.select_all_of(tree.len()..tree.len() + count);
}

fn draw_toolbar(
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
    ui.horizontal(|ui| {
        let (add_label, add_tip) = match picked {
            0 => ("Add task".to_owned(), "A new task at the end of the top level, as Sapien's Add makes one".to_owned()),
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
        if icon_text_button(ui, ButtonIcon::Add, "Add child", structural && selected.is_some())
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
        if ui.add_enabled(structural && picked > 0, egui::Button::new("Delete")).on_hover_text(delete_tip).clicked() {
            delete_picked(state, edit);
        }
        ui.separator();
        if ui
            .add_enabled(picked > 0, egui::Button::new("Copy"))
            .on_hover_text("Ctrl+C: copy the selected tasks, to paste into any objective of this scenario")
            .clicked()
        {
            copy_picked(tag, state);
        }
        let paste_tip = match &state.clipboard {
            Some(copies) => format!(
                "Ctrl+V: paste the {} copied task(s) below the selected task, or at the end of the top level",
                copies.0.len()
            ),
            None => "Ctrl+V: paste copied tasks. Copy some first.".to_owned(),
        };
        if ui
            .add_enabled(structural && state.clipboard.is_some(), egui::Button::new("Paste"))
            .on_hover_text(paste_tip)
            .clicked()
        {
            paste(tree, state, edit);
        }
    });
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
    Paste,
    Delete,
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
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) {
            picked = picked.or(Some(Shortcut::Delete));
        }
        if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
            picked = picked.or(Some(Shortcut::Deselect));
        }
        i.events.retain(|event| {
            let action = match event {
                egui::Event::Copy => Some(Shortcut::Copy),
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
        Some(Shortcut::Copy) => copy_picked(tag, state),
        Some(Shortcut::Paste) if structural => paste(tree, state, edit),
        Some(Shortcut::Delete) if structural => delete_picked(state, edit),
        Some(Shortcut::Deselect) => state.clear_selection(),
        _ => {}
    }
}

/// The columns, in order: header, width, and what the header's tooltip says.
const COLUMNS: [(&str, f32, &str); COLUMN_COUNT] = [
    ("Task", 240.0, "Priority and name. Click the selected task's name (or double-click it) to rename it."),
    ("Flags", 52.0, "L+ latch on, L- latch off, G gate, 1 single use, X disabled"),
    ("Conditions", 300.0, "The activation script: blue when edited and not compiled yet, red when it failed to compile"),
    ("Excl", 34.0, "Exclusive: the filter takes only the actors it names"),
    ("Filter", 130.0, "Which actors the task takes"),
    ("Attitude", 110.0, "How the task's actors behave (Style in Halo 3 and ODST)"),
    ("Min", 44.0, "Capacity: the fewest actors the task wants"),
    ("Max", 44.0, "Capacity: the most actors the task takes"),
    ("Bodies", 48.0, "Max body count"),
    ("Life", 44.0, "Lifetime count"),
    ("Min Str", 52.0, "The task becomes inactive when its actors' strength falls below this"),
    ("Kungfu", 52.0, "Kungfu count"),
    ("#fps", 40.0, "Firing points in the task's areas"),
];
const COLUMN_COUNT: usize = 13;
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
/// How far either side of a gap between two blocks the pointer can be to
/// click it.
const TIE_HOTSPOT: f32 = 5.0;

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

impl ColumnLayout {
    /// Every column at its full width, as the page's tab shows them.
    fn full(kungfu: bool) -> Self {
        ColumnLayout { widths: COLUMNS.map(|(_, width, _)| width), kungfu }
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
        let mut left = row.left();
        let top = row.top() + ROW_INSET;
        let height = (row.height() - 2.0 * ROW_INSET).max(0.0);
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

fn draw_header_row(ui: &mut Ui, columns: &ColumnLayout) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(columns.row_width(), ROW_HEIGHT), Sense::hover());
    for (column, cell) in columns.rects(rect).into_iter().enumerate() {
        let Some(cell) = cell else { continue };
        // Left-aligned, as each cell's contents are; the task column's
        // header over the names, past the priority blocks.
        let (name, _, tip) = COLUMNS[column];
        let mut cell = cell_ui(ui, cell);
        if column == TASK_COLUMN {
            cell.add_space(BAR_STEP + 18.0);
        }
        cell.add(egui::Label::new(RichText::new(name).strong()).selectable(false).sense(Sense::hover()))
            .on_hover_text(tip);
    }
}

/// Each task row in a box of its own, as Sapien draws them, in Baboon's
/// look: a faint rounded panel with a thin border, from just right of the
/// task's own priority block (so a child's box sits indented under its
/// parent's) to the row's end. Its flags colour it: a gate's box is
/// darker, a disabled task's red, and a task that latches on has a green
/// border (a disabled latching task shows both). Selected and hovered rows
/// tint it over that colour, so the flags still show through.
fn paint_row_box(ui: &Ui, rect: egui::Rect, depth: usize, look: RowLook) {
    let left = rect.left() + depth as f32 * BAR_STEP + BAR_WIDTH + 1.0;
    let boxed = egui::Rect::from_min_max(egui::pos2(left, rect.top()), rect.max);
    let visuals = ui.visuals();
    let base = if look.disabled {
        crate::app::ui_kit::invalid_value_fill()
    } else if look.gate {
        crate::app::ui_kit::objective_gate_fill()
    } else {
        visuals.faint_bg_color
    };
    let tint = if look.selected {
        Some(visuals.selection.bg_fill.gamma_multiply(0.35))
    } else if look.hovered {
        Some(visuals.widgets.hovered.weak_bg_fill.gamma_multiply(0.6))
    } else {
        None
    };
    let stroke = if look.latch_on {
        egui::Stroke::new(LATCH_BORDER, crate::app::ui_kit::port_good_edge())
    } else if look.selected {
        egui::Stroke::new(1.0, visuals.selection.bg_fill.gamma_multiply(0.8))
    } else {
        visuals.widgets.noninteractive.bg_stroke
    };
    let painter = ui.painter();
    painter.rect_filled(boxed, 3.0, base);
    if let Some(tint) = tint {
        painter.rect_filled(boxed, 3.0, tint);
    }
    painter.rect_stroke(boxed, 3.0, stroke, egui::StrokeKind::Inside);
}

/// How a task's row box looks: its flags, and whether it is selected or
/// under the pointer.
#[derive(Clone, Copy, Debug, Default)]
struct RowLook {
    selected: bool,
    hovered: bool,
    gate: bool,
    latch_on: bool,
    disabled: bool,
}

/// A latching-on task's green border.
const LATCH_BORDER: f32 = 2.0;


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
    let (rect, row_response) = ui.allocate_exact_size(egui::vec2(columns.row_width(), ROW_HEIGHT), sense);
    let look = RowLook {
        selected,
        hovered: row_response.hovered() && !row_response.dragged(),
        gate: flag(task, "flags", "gate"),
        latch_on: flag(task, "flags", "latch ON"),
        disabled,
    };
    paint_row_box(ui, rect, depth, look);
    let cells = columns.rects(rect);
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
        if row_response.clicked() && modifiers.shift {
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
        } else if row_response.clicked() || row_response.drag_started() {
            state.select_only(t);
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
            row_response.dnd_set_drag_payload(TaskDrag { objective, task: t });
            if row_response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if row_response.hovered() && ui.ctx().pointer_hover_pos().is_some_and(|p| task_cell.contains(p)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }
    }
    let priority = tree.node(t).map_or(0, |n| n.priority);
    let (level, levels) = tree.priority_level(t).unwrap_or((0, 1));
    // No tooltip on the row itself: it would cover the rows below while the
    // pointer works on them. The hint line above the table says how.
    let priority_tip = format!("Priority {priority}: level {} of {levels} among its siblings", level + 1);

    // Task: priority blocks (painted below), disclosure, priority, name.
    {
        let mut cell = cell_ui(ui, task_cell);
        cell.add_space((depth + 1) as f32 * BAR_STEP);
        if has_children {
            let open = !state.collapsed.contains(&t);
            if cell.small_button(if open { "-" } else { "+" }).on_hover_text("Show or hide its children").clicked() {
                if open {
                    state.collapsed.insert(t);
                } else {
                    state.collapsed.remove(&t);
                }
            }
        } else {
            cell.add_space(18.0);
        }
        cell.add(
            egui::Label::new(RichText::new(priority.to_string()).color(subtle_dark()).small())
                .selectable(false)
                .sense(Sense::hover()),
        )
        .on_hover_text(priority_tip);
        if renaming {
            rename_box(&mut cell, task, &task_path, state, edit);
        } else {
            let failed = matches!(script, Some((_, ScriptState::Error)));
            let color = if disabled || failed { error_text() } else { text_dark() };
            let text = RichText::new(string_id(task, "name")).color(color);
            let text = if selected { text.strong() } else { text };
            cell.add(egui::Label::new(text).truncate().selectable(false).sense(Sense::hover()));
        }
    }

    // Flags.
    if let Some(r) = cells[FLAGS_COLUMN] {
        let (marks, tips) = flag_markers(task);
        let mut cell = cell_ui(ui, r);
        let flags = cell.add(egui::Label::new(RichText::new(marks).color(subtle_dark())).selectable(false).sense(Sense::hover()));
        if !tips.is_empty() {
            flags.on_hover_text(tips);
        }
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
        let mut cell = cell_ui(ui, r);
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
        cell_ui(ui, r)
            .add(egui::Label::new(state.firing_points.of_task(task).to_string()).selectable(false).sense(Sense::hover()))
            .on_hover_text("Firing points in the task's areas");
    }

    paint_priority_blocks(ui, rect, row, edit, &mut state.hint_next);
    if structural {
        handle_drop(ui, rect, tree, objective, t, depth, state, edit);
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
    edit: &mut FieldEditContext<'_>,
    hint: &mut Option<&'static str>,
) {
    let RowContext { tree, visible, index, objective, task, depth, .. } = row;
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

        // The gap below this task's subtree, where its next sibling's block
        // starts.
        if !last_row || !edit.editable {
            continue;
        }
        let Some((_, tied)) = tree.tie_below(owner) else { continue };
        let seam = rect.bottom() + gap / 2.0;
        let hotspot = egui::Rect::from_min_max(
            egui::pos2(left - 2.0, seam - TIE_HOTSPOT),
            egui::pos2(left + BAR_WIDTH + 2.0, seam + TIE_HOTSPOT),
        );
        let id = edit.widget_id(("objective_tie", objective, owner));
        // Not while a task is being dragged: the gap is then a drop target.
        if egui::DragAndDrop::has_any_payload(ui.ctx()) {
            continue;
        }
        // Explained on the hint line, not in a tooltip, which would sit
        // over the very gap it is about.
        let response = ui.interact(hotspot, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() {
            *hint = Some(if tied {
                "Click the gap to give these two tasks separate priorities (split their block)"
            } else {
                "Click the gap to give these two tasks the same priority (join their blocks)"
            });
            // What a click would do: a gap cut through a shared block, or
            // the two blocks bridged into one.
            let preview = egui::Rect::from_min_max(
                egui::pos2(left, seam - gap / 2.0 - 1.0),
                egui::pos2(left + BAR_WIDTH, seam + gap / 2.0 + 1.0),
            );
            if tied {
                ui.painter().rect_filled(preview.shrink2(egui::vec2(0.0, 1.0)), 0.0, ui.visuals().panel_fill);
            } else {
                ui.painter().rect_filled(preview, 0.0, color);
                ui.painter().rect_stroke(preview, 0.0, egui::Stroke::new(1.0, text_dark()), egui::StrokeKind::Outside);
            }
        }
        if response.clicked() {
            queue(edit, objective, ObjectiveEdit::ToggleTie { task: owner });
        }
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
    let response = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()));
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
    if drag.objective != objective || !reach.contains(pointer) {
        return;
    }
    // Not into itself or anything under it.
    if tree.is_within(target, drag.task) {
        return;
    }
    let fraction = (pointer.y - rect.top()) / rect.height().max(1.0);
    let spot = if fraction < 0.3 {
        DropSpot::Before
    } else if fraction > 0.7 {
        DropSpot::After
    } else {
        DropSpot::Onto
    };
    let open_children = !tree.children(Some(target)).is_empty() && !state.collapsed.contains(&target);
    let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
    // A line between rows starts at the depth the task would land at, with a
    // dot there, so the end of a child list and the next task further out
    // look different.
    let line = |y: f32, at_depth: usize| {
        let left = rect.left() + (at_depth + 1) as f32 * BAR_STEP;
        ui.painter().circle_filled(egui::pos2(left, y), 3.5, stroke.color);
        ui.painter().hline(left..=rect.right(), y, stroke);
    };
    match spot {
        DropSpot::Before => line(rect.top() - ui.spacing().item_spacing.y / 2.0, depth),
        DropSpot::After if open_children => line(rect.bottom() + ui.spacing().item_spacing.y / 2.0, depth + 1),
        DropSpot::After => line(rect.bottom() + ui.spacing().item_spacing.y / 2.0, depth),
        DropSpot::Onto => {
            ui.painter().rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
        }
    }
    if !ui.input(|i| i.pointer.any_released()) {
        return;
    }
    let Some(drag) = egui::DragAndDrop::take_payload::<TaskDrag>(ui.ctx()) else { return };
    let parent = tree.node(target).and_then(|n| n.parent);
    let index = tree.children(parent).iter().position(|&t| t == target).unwrap_or(0);
    let op = match spot {
        DropSpot::Before => ObjectiveEdit::DropBetween { task: drag.task, parent, at: index },
        // Below a parent whose children show, the gap is above its first child.
        DropSpot::After if open_children => ObjectiveEdit::DropBetween { task: drag.task, parent: Some(target), at: 0 },
        DropSpot::After => ObjectiveEdit::DropBetween { task: drag.task, parent, at: index + 1 },
        DropSpot::Onto => {
            state.collapsed.remove(&target);
            ObjectiveEdit::DropInto { task: drag.task, parent: target }
        }
    };
    queue(edit, objective, op);
    state.select_only(drag.task);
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
fn conditions_box(ui: &mut Ui, text: &str, editable: bool) -> (egui::Response, Option<usize>) {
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
    let visuals = ui.style().interact(&response);
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        visuals.corner_radius,
        ui.visuals().extreme_bg_color,
        if response.hovered() && editable { visuals.bg_stroke } else { ui.visuals().widgets.inactive.bg_stroke },
        egui::StrokeKind::Inside,
    );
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
/// window edits it, and every field of the task.
fn draw_selected_task(
    ui: &mut Ui,
    task: &blam_tags::TagStruct<'_>,
    task_path: &str,
    objective: usize,
    t: usize,
    state: &mut ObjectivesViewState,
    edit: &mut FieldEditContext<'_>,
) {
    let name = string_id(task, "name");
    ui.label(RichText::new(format!("Task: {name}")).strong());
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
    let (response, clicked_at) = conditions_box(ui, &draft, edit.editable);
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
    ui.add_space(6.0);
    ScrollArea::vertical().id_salt(("objective_task_fields", objective, t)).auto_shrink([false, false]).show(
        ui,
        |ui| {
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
        },
    );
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
        let mut ops = Vec::new();
        let mut pending = Vec::new();
        with_test_edit_context(|edit| {
            edit.group_tag = SCENARIO_GROUP;
            edit.game = Some(GameId::HaloReach);
            edit.structure_locked = false;
            for (frame, events) in frames.into_iter().enumerate() {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1800.0, 1100.0))),
                    time: Some(frame as f64 / 60.0),
                    events: std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect(),
                    ..Default::default()
                };
                let _ = crate::app::run_ui_test(ctx, input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_objectives_page(ui, tag, state, edit));
                });
            }
            ops = edit.ops.objective_ops.clone();
            pending = edit.ops.pending.iter().map(|p| (p.path.clone(), p.input.clone())).collect();
        });
        (ops, pending)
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
    /// here by its flags cell, well right of its name.
    #[test]
    fn a_task_can_be_dragged_by_any_bare_part_of_its_row() {
        let Some(tag) = m10() else { return };
        let mut state = page_on_airsupport_cov();
        run(&tag, &mut state, vec![Vec::new(); 2]);
        let (row, _) = rects(&state, 1);
        let flags = ColumnLayout::full(true).rects(row)[1].unwrap();
        let to = rects(&state, 0).0.center();
        let ops = run(&tag, &mut state, drag(flags.center(), to));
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
}
