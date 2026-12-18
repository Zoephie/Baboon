//! C12 AI Objectives (P2-B, view): Sapien's AI Objectives frame (dialog
//! 282, node `aiob`) read-only. The card picks the objective and holds the
//! window's render checks (Render Firing Points, Halo 3 on; Render Cues and
//! Render Performances, Reach and Halo 4: `overlay::ai`'s kinds, also in the
//! View menu); the task grid opens in a floating window (the panel draws it
//! every frame: a lead line).
//!
//! **The grid.** One row per task of the objective, in tree order: the
//! roots (`parent` NONE), each followed by its children, siblings by
//! `priority` then index (the census's Ctrl+Up/Down moves a task in
//! priority, `halo3odst.md` §7); a task the walk cannot reach (a parent
//! cycle) still gets a row, at the end. Columns per game, as each census
//! lists them:
//! - Halo 3: Conditions / Filter / Style / Bodies / Min Str (`halo3.md`);
//!   ODST's list is not in its report [U]: Halo 3's is used.
//! - Reach: Task / Conditions / Filter / Attitude / Bodies / Life / Min Str /
//!   Kungfu / #fps (`haloreach.md` §3.4).
//! - Halo 4 and H2AMP: Task / Conditions / Attitude / Bodies / Life / Min Str
//!   / Kungfu (`halo4.md` §3.5, `halo2amp.md` §3.5).
//!
//! The census names the columns, not their fields. **[U] mapping**:
//! Conditions = the first `activation script`'s `script source`; Filter =
//! `filter`; Style = `style`; Attitude = `attitude`; Bodies = `capacity`
//! (lower–upper); Life = `lifetime count`; Min Str = `min strength`; Kungfu
//! = `Kungfu count`; #fps = the firing positions in the task's areas.
//!
//! Selecting a row highlights that task's areas for Render Firing Points
//! (no row: every task's). Editing tasks, Assign Zone (288), the 285
//! accelerators that edit and the run-time context actions are P4 / out of
//! scope; the grid's arrows move the highlight.

use blam_tags::game::GameId;
use blam_tags::{TagFile, TagStruct};
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::host::state::with_tab_state;
use blam_sim::scenario::scenario_ai_shapes::field_text;
use crate::app::model_preview::next::overlay::ai::{CUES, OBJECTIVE_FIRING_POINTS, ObjectiveHighlight, PERFORMANCES};
use crate::app::model_preview::next::overlay::{self, CARD_AI_OBJECTIVES, OverlayKind, count_line, with_overlay_state};
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu};
use crate::app::ui_kit::style::subtle_dark;
use crate::app::editor::FieldEditContext;
use crate::app::editor::objectives::ObjectivesViewState;
use crate::app::ui_kit::{CheckboxUi as _, ValueComboBox};

pub const CARD: CardDef = CardDef {
    id: CARD_AI_OBJECTIVES,
    title: "AI Objectives",
    icon: ButtonIcon::TableView,
    games: GameSet::H3_ON,
    default_open: false,
    // The grid reads the document; the render checks need the level only to draw.
    needs_level: false,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

/// A grid column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Task,
    Conditions,
    Filter,
    Style,
    Attitude,
    Bodies,
    Life,
    MinStrength,
    Kungfu,
    FiringPositions,
}

impl Column {
    /// Its heading, as Sapien's grid prints it.
    pub fn title(self) -> &'static str {
        match self {
            Column::Task => "Task",
            Column::Conditions => "Conditions",
            Column::Filter => "Filter",
            Column::Style => "Style",
            Column::Attitude => "Attitude",
            Column::Bodies => "Bodies",
            Column::Life => "Life",
            Column::MinStrength => "Min Str",
            Column::Kungfu => "Kungfu",
            Column::FiringPositions => "#fps",
        }
    }
}

/// The grid's columns in `game` (module doc). Halo 3's grid has no Task
/// column of its own: the task's name heads its tree row, so it is kept.
pub fn columns(game: GameId) -> &'static [Column] {
    use Column as C;
    match game {
        GameId::Halo3 | GameId::Halo3Odst => &[C::Task, C::Conditions, C::Filter, C::Style, C::Bodies, C::MinStrength],
        GameId::HaloReach => &[C::Task, C::Conditions, C::Filter, C::Attitude, C::Bodies, C::Life, C::MinStrength, C::Kungfu, C::FiringPositions],
        GameId::Halo4 | GameId::Halo2Amp => &[C::Task, C::Conditions, C::Attitude, C::Bodies, C::Life, C::MinStrength, C::Kungfu],
        _ => &[],
    }
}

/// One objective, for the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectiveInfo {
    pub name: String,
    pub tasks: usize,
}

/// One grid row.
#[derive(Clone, Debug, PartialEq)]
pub struct GridRow {
    /// The task's index in the objective's `tasks`.
    pub task: usize,
    /// Its depth in the task tree (roots 0).
    pub depth: usize,
    /// One cell per column of [`columns`].
    pub cells: Vec<String>,
}

fn block<'a>(element: TagStruct<'a>, name: &str) -> Vec<TagStruct<'a>> {
    element.field(name).and_then(|f| f.as_block()).map(|b| b.iter().collect()).unwrap_or_default()
}

/// The scenario's objectives.
pub fn objectives(root: TagStruct<'_>) -> Vec<ObjectiveInfo> {
    block(root, "ai objectives")
        .into_iter()
        .enumerate()
        .map(|(i, o)| ObjectiveInfo { name: o.field("name").and_then(field_text).unwrap_or_else(|| format!("objective {i}")), tasks: block(o, "tasks").len() })
        .collect()
}

/// The tasks of objective `objective` in tree order, with their depth.
pub fn task_order(tasks: &[TagStruct<'_>]) -> Vec<(usize, usize)> {
    let n = tasks.len();
    let parent: Vec<Option<usize>> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| usize::try_from(t.read_block_index("parent")).ok().filter(|&p| p < n && p != i))
        .collect();
    let priority: Vec<i128> = tasks.iter().map(|t| t.read_int_any("priority").unwrap_or(0)).collect();
    let by_priority = |list: &mut Vec<usize>| list.sort_by_key(|&i| (priority[i], i));
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for (i, parent) in parent.iter().enumerate() {
        match *parent {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    by_priority(&mut roots);
    for list in &mut children {
        by_priority(list);
    }
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let mut stack: Vec<(usize, usize)> = roots.iter().rev().map(|&r| (r, 0)).collect();
    while let Some((task, depth)) = stack.pop() {
        if std::mem::replace(&mut seen[task], true) {
            continue;
        }
        order.push((task, depth));
        stack.extend(children[task].iter().rev().map(|&c| (c, depth + 1)));
    }
    // A parent cycle leaves tasks no root reaches: they still get a row.
    order.extend((0..n).filter(|&i| !seen[i]).map(|i| (i, 0)));
    order
}

/// The firing positions in each `(zone, area)` of the document.
fn firing_positions_in(root: TagStruct<'_>, zone: usize, area: i16) -> usize {
    let Some(zone) = block(root, "zones").into_iter().nth(zone) else { return 0 };
    block(zone, "firing positions").into_iter().filter(|fp| fp.read_block_index("area") == area).count()
}

/// A task's `(zone, area)` pairs.
pub fn areas_of(task: TagStruct<'_>) -> Vec<(u16, u16)> {
    block(task, "areas")
        .into_iter()
        .filter_map(|a| Some((u16::try_from(a.read_block_index("zone")).ok()?, u16::try_from(a.read_block_index("area")).ok()?)))
        .collect()
}

fn cell(root: TagStruct<'_>, task: TagStruct<'_>, index: usize, column: Column) -> String {
    let option = |name: &str| task.read_enum_option(name).unwrap_or_default();
    match column {
        Column::Task => task.field("name").and_then(field_text).unwrap_or_else(|| format!("task {index}")),
        Column::Conditions => block(task, "activation script")
            .first()
            .and_then(|script| script.field("script source").and_then(field_text))
            .map(|source| source.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "))
            .unwrap_or_default(),
        Column::Filter => option("filter"),
        Column::Style => option("style"),
        Column::Attitude => option("attitude"),
        Column::Bodies => {
            let capacity = task.read_short_bounds("capacity");
            format!("{}-{}", capacity.lower, capacity.upper)
        }
        Column::Life => task.read_int_any("lifetime count").map(|v| v.to_string()).unwrap_or_default(),
        Column::MinStrength => task.read_real("min strength").map(|v| format!("{v:.2}")).unwrap_or_default(),
        Column::Kungfu => task.read_int_any("Kungfu count").map(|v| v.to_string()).unwrap_or_default(),
        Column::FiringPositions => {
            areas_of(task).iter().map(|&(zone, area)| firing_positions_in(root, usize::from(zone), area as i16)).sum::<usize>().to_string()
        }
    }
}

/// The grid of objective `objective` in `game`: a row per task (none for an
/// objective that is not there).
pub fn grid_rows(root: TagStruct<'_>, game: GameId, objective: usize) -> Vec<GridRow> {
    let Some(objective) = block(root, "ai objectives").into_iter().nth(objective) else { return Vec::new() };
    let tasks = block(objective, "tasks");
    task_order(&tasks)
        .into_iter()
        .map(|(task, depth)| GridRow { task, depth, cells: columns(game).iter().map(|&c| cell(root, tasks[task], task, c)).collect() })
        .collect()
}

/// What Render Firing Points highlights: `task`'s areas, else every task's.
pub fn highlight_areas(root: TagStruct<'_>, objective: usize, task: Option<usize>) -> Vec<(u16, u16)> {
    let Some(objective) = block(root, "ai objectives").into_iter().nth(objective) else { return Vec::new() };
    let tasks = block(objective, "tasks");
    let mut areas: Vec<(u16, u16)> = match task {
        Some(t) => tasks.get(t).map(|t| areas_of(*t)).unwrap_or_default(),
        None => tasks.iter().flat_map(|t| areas_of(*t)).collect(),
    };
    areas.sort_unstable();
    areas.dedup();
    areas
}

/// The window's per-tab state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObjectivesWindow {
    pub open: bool,
    pub objective: usize,
    /// The highlighted task (its index in `tasks`).
    pub task: Option<usize>,
    /// The objective last handed to the editor: a different `objective`
    /// means the card's picker chose another.
    pub synced: Option<usize>,
    /// Asked from outside the window (a Hierarchy row): show this objective,
    /// and select this task in it.
    pub request: Option<(usize, Option<usize>)>,
}

/// Open the window for `tab_key` (the AI card's button, the hierarchy's
/// `aiob` node through the card's reveal).
pub fn open(ctx: &egui::Context, tab_key: &str) {
    with_tab_state::<ObjectivesWindow, _>(ctx, tab_key, |window| window.open = true);
    ctx.request_repaint();
}

/// The window's area picking, per tab: while it is armed (the window open
/// on a task, picking on, the tag editable), a click on an area in the view
/// is kept in `clicks` for the window to add to or take from the task,
/// rather than selecting what was clicked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaPicking {
    /// The window's Pick areas box is cleared.
    pub off: bool,
    pub armed: bool,
    /// The objective's zone: the only zone whose area volumes a click finds.
    pub zone: Option<u32>,
    /// `(zone, area)` of each area clicked since the window last drew.
    pub clicks: Vec<(u16, u16)>,
}

/// Open the window for `tab_key` on `objective`, selecting `task` in it (a
/// Hierarchy row of an objective or a task).
pub fn show(ctx: &egui::Context, tab_key: &str, objective: usize, task: Option<usize>) {
    with_tab_state::<ObjectivesWindow, _>(ctx, tab_key, |window| {
        window.open = true;
        window.request = Some((objective, task));
    });
    ctx.request_repaint();
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    if cx.revealed {
        open(&cx.ctx, cx.tab_key);
    }
    let root = cx.tag.root();
    let list = objectives(root);
    if list.is_empty() {
        ui.label(egui::RichText::new("The scenario has no AI objectives.").color(subtle_dark()));
    } else {
        let mut window = with_tab_state::<ObjectivesWindow, _>(&cx.ctx, cx.tab_key, |window| *window);
        if objective_picker(ui, cx.tab_key, &list, &mut window) {
            with_tab_state::<ObjectivesWindow, _>(&cx.ctx, cx.tab_key, |kept| *kept = window);
        }
        count_line(ui, "Tasks", list.get(window.objective).map_or(0, |o| o.tasks));
        if ui.button(if window.open { "Show the task grid" } else { "Open the task grid" }).clicked() {
            open(&cx.ctx, cx.tab_key);
        }
    }
    overlay::card_toggles(ui, cx, CARD_AI_OBJECTIVES);
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_AI_OBJECTIVES);
    if menu == ToolbarMenu::View && cx.game.is_some_and(|game| GameSet::H3_ON.contains(game)) {
        let mut open_now = with_tab_state::<ObjectivesWindow, _>(&cx.ctx, cx.tab_key, |window| window.open);
        if ui.baboon_checkbox(&mut open_now, "AI Objectives window").changed() {
            with_tab_state::<ObjectivesWindow, _>(&cx.ctx, cx.tab_key, |window| window.open = open_now);
            close_menu(ui);
        }
    }
}

/// The objective combo. Whether the choice changed (the task highlight resets).
fn objective_picker(ui: &mut egui::Ui, tab_key: &str, list: &[ObjectiveInfo], window: &mut ObjectivesWindow) -> bool {
    let before = window.objective;
    if window.objective >= list.len() {
        window.objective = 0;
    }
    let text = |i: usize| list.get(i).map_or_else(String::new, |o| format!("{i}: {} ({} tasks)", o.name, o.tasks));
    ui.horizontal(|ui| {
        ui.label("Objective");
        ValueComboBox::from_id_salt(("scenario-ai-objective", tab_key))
            .width((ui.available_width() - 4.0).max(120.0))
            .truncate()
            .selected_text(text(window.objective))
            .show_ui(ui, |ui| {
                for i in 0..list.len() {
                    ui.selectable_value(&mut window.objective, i, text(i));
                }
            });
    });
    let changed = window.objective != before;
    if changed {
        window.task = None;
    }
    changed
}

/// A render check of the window, bound to the overlay kind (the same toggle
/// as the card's and the View menu's).
fn render_check(ui: &mut egui::Ui, ctx: &egui::Context, tab_key: &str, game: GameId, kind: &OverlayKind) {
    if !kind.games.contains(game) {
        return;
    }
    let mut on = with_overlay_state(ctx, tab_key, |state| state.is_on(kind));
    if ui.baboon_checkbox(&mut on, kind.label).changed() {
        with_overlay_state(ctx, tab_key, |state| state.set_on(kind, on));
    }
}

/// The AI Objectives window for the tab, while it is open. The panel calls
/// it every frame (a lead line); it also keeps Render Firing Points'
/// highlight in step with the window's objective and task.
///
/// With the scenario's AI Objectives page state and the tab's edit context
/// (`page`, `edit`), the window is that page's editor, sharing its state
/// with the page's own tab; without them (a scenario outside its own pane),
/// the read-only task grid.
pub fn draw_window(
    ctx: &egui::Context,
    tab_key: &str,
    tag: &TagFile,
    game: Option<GameId>,
    edit: Option<&mut FieldEditContext<'_>>,
    page: Option<&mut ObjectivesViewState>,
) {
    let Some(game) = game.filter(|&game| GameSet::H3_ON.contains(game)) else { return };
    let mut window = with_tab_state::<ObjectivesWindow, _>(ctx, tab_key, |window| *window);
    let root = tag.root();
    let before = window;
    if let (Some(edit), Some(page)) = (edit, page) {
        follow_page(&mut window, page);
        let mut picking = with_tab_state::<AreaPicking, _>(ctx, tab_key, std::mem::take);
        take_area_clicks(root, page, edit, &picking.clicks);
        picking.clicks.clear();
        if window.open {
            let mut open = true;
            let name = blam_tags::objectives::objective(tag, page.objective)
                .map(|objective| blam_tags::objectives::text_of(&objective, "name"))
                .unwrap_or_default();
            // Opens at about two thirds of the window's width and over half
            // its height, so the task table and the task's fields fit side
            // by side; never smaller than 900 x 460.
            let screen = ctx.content_rect().size();
            let size = egui::vec2((screen.x * 0.65).max(900.0), (screen.y * 0.55).max(460.0)).min(screen * 0.95);
            egui::Window::new("AI Objectives")
                .id(egui::Id::unique(("scenario-ai-objectives-editor", tab_key)))
                .open(&mut open)
                .resizable(true)
                .default_size(size)
                .min_size(egui::vec2(420.0, 240.0))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(if name.is_empty() { "No objective" } else { name.as_str() }).strong())
                            .on_hover_text("Pick the objective in the Hierarchy (Objectives), or in the AI Objectives card");
                        ui.separator();
                        for kind in [&OBJECTIVE_FIRING_POINTS, &CUES, &PERFORMANCES] {
                            render_check(ui, ctx, tab_key, game, kind);
                        }
                        ui.separator();
                        let mut on = !picking.off;
                        ui.add_enabled(edit.editable, crate::app::ui_kit::ThemedCheckbox::new(&mut on, "Pick areas"))
                            .on_hover_text("With a task selected, a click on an area in the view adds it to the task's areas, or takes it out if the task has it. Reach and Halo 4: click in the area's volume; Halo 3 and ODST: click one of its firing positions.");
                        picking.off = !on;
                    });
                    ui.separator();
                    crate::app::editor::objectives::draw_objectives_window(ui, tag, page, edit);
                });
            window.open = open;
        }
        window.objective = page.objective;
        window.synced = Some(page.objective);
        window.task = page.selected_task();
        picking.armed = window.open && !picking.off && edit.editable && window.task.is_some();
        picking.zone = block(root, "ai objectives")
            .get(page.objective)
            .and_then(|objective| u32::try_from(objective.read_block_index("zone index")).ok());
        // While the window is open, the view draws only that zone's areas;
        // while a task is selected in it, it draws them even with the area
        // checkboxes off.
        let shown = crate::app::model_preview::next::overlay::ai::AreaZoneFilter {
            zone: picking.zone.filter(|_| window.open),
            editing: window.open && window.task.is_some(),
            firing_positions: crate::app::model_preview::next::overlay::ai::AreaZoneFilter::picks_by_firing_position(game),
        };
        with_tab_state::<crate::app::model_preview::next::overlay::ai::AreaZoneFilter, _>(ctx, tab_key, |filter| {
            if *filter != shown {
                *filter = shown;
            }
        });
        // The edited task's areas colour the view's areas, as in Sapien.
        let task_areas = crate::app::model_preview::next::overlay::ai::TaskAreaTypes {
            editing: shown.editing,
            areas: if shown.editing { task_area_types(root, page.objective, window.task) } else { Vec::new() },
        };
        with_tab_state::<crate::app::model_preview::next::overlay::ai::TaskAreaTypes, _>(ctx, tab_key, |kept| {
            if *kept != task_areas {
                *kept = task_areas;
            }
        });
        with_tab_state::<AreaPicking, _>(ctx, tab_key, |kept| {
            // Clicks made while this was out are kept for the next frame.
            picking.clicks.append(&mut kept.clicks);
            *kept = picking;
        });
    } else if window.open {
        let list = objectives(root);
        let mut open = true;
        egui::Window::new("AI Objectives")
            .id(egui::Id::unique(("scenario-ai-objectives", tab_key)))
            .open(&mut open)
            .resizable(true)
            .default_size(egui::vec2(640.0, 360.0))
            .show(ctx, |ui| {
                if list.is_empty() {
                    ui.label(egui::RichText::new("The scenario has no AI objectives.").color(subtle_dark()));
                    return;
                }
                objective_picker(ui, tab_key, &list, &mut window);
                ui.horizontal_wrapped(|ui| {
                    for kind in [&OBJECTIVE_FIRING_POINTS, &CUES, &PERFORMANCES] {
                        render_check(ui, ctx, tab_key, game, kind);
                    }
                });
                ui.separator();
                let rows = grid_rows(root, game, window.objective);
                draw_grid(ui, tab_key, game, &rows, &mut window.task);
            });
        window.open = open;
    }
    if window != before {
        with_tab_state::<ObjectivesWindow, _>(ctx, tab_key, |kept| *kept = window);
    }
    // Render Firing Points follows the window's choice (cheap: one objective's tasks).
    let on = with_overlay_state(ctx, tab_key, |state| state.is_on(&OBJECTIVE_FIRING_POINTS));
    let areas = if on { highlight_areas(root, window.objective, window.task) } else { Vec::new() };
    with_tab_state::<ObjectiveHighlight, _>(ctx, tab_key, |highlight| {
        if highlight.areas != areas {
            highlight.areas = areas;
        }
    });
}

/// Task `task` of objective `objective`: each of its areas as `(zone, area)`
/// with the area type it gives it.
fn task_area_types(root: TagStruct<'_>, objective: usize, task: Option<usize>) -> Vec<((u16, u16), i16)> {
    let Some(task) = task else { return Vec::new() };
    let Some(task) = block(root, "ai objectives").get(objective).and_then(|o| o.field("tasks")?.as_block()?.element(task)) else {
        return Vec::new();
    };
    let Some(areas) = task.field("areas").and_then(|f| f.as_block()) else { return Vec::new() };
    areas
        .iter()
        .filter_map(|area| {
            let zone = u16::try_from(area.read_block_index("zone")).ok()?;
            let index = u16::try_from(area.read_block_index("area")).ok()?;
            let kind = area.read_int_any("area type").and_then(|v| i16::try_from(v).ok()).unwrap_or(0);
            Some(((zone, index), kind))
        })
        .collect()
}

/// Each area clicked in the view, added to or taken from the page's selected
/// task. An area must be in its objective's zone, where Sapien's tasks take
/// their areas from: one from another zone is refused with a note.
fn take_area_clicks(root: TagStruct<'_>, page: &ObjectivesViewState, edit: &mut FieldEditContext<'_>, clicks: &[(u16, u16)]) {
    let Some(task) = page.selected_task() else { return };
    if clicks.is_empty() || !edit.editable {
        return;
    }
    let objective = page.objective;
    let own_zone = block(root, "ai objectives")
        .get(objective)
        .and_then(|objective| u16::try_from(objective.read_block_index("zone index")).ok());
    let zones = block(root, "zones");
    let zone_name = |zone: u16| zones.get(usize::from(zone)).and_then(|z| z.field("name").and_then(field_text)).unwrap_or_else(|| format!("zone {zone}"));
    for &(zone, area) in clicks {
        if own_zone != Some(zone) {
            let said = match own_zone {
                Some(own) => format!(
                    "That area is in {}, not {}, the objective's zone: its tasks take their areas from there.",
                    zone_name(zone),
                    zone_name(own)
                ),
                None => "Set the objective's zone first: its tasks take their areas from there.".to_owned(),
            };
            if let Some(status) = edit.status.as_deref_mut() {
                *status = crate::app::status::Status::error(said);
            }
            continue;
        }
        edit.ops.objective_ops.push(crate::core::document::ops::ObjectiveOp {
            objective,
            edit: crate::core::document::ops::ObjectiveEdit::ToggleArea { task, zone: usize::from(zone), area: usize::from(area) },
        });
    }
}

/// Bring the page to what was asked of the window since last frame: a
/// Hierarchy row's objective and task, or another objective picked in the
/// card.
fn follow_page(window: &mut ObjectivesWindow, page: &mut ObjectivesViewState) {
    if let Some((objective, task)) = window.request.take() {
        page.show_task(objective, task);
    } else if window.synced.is_some_and(|synced| synced != window.objective) {
        page.show_task(window.objective, None);
    }
}

/// The task grid: a header, then a row per task (indented by depth); a click
/// highlights a task (again: none), Up / Down move the highlight. Scrolls by
/// its bars both ways (no wheel needed).
pub fn draw_grid(ui: &mut egui::Ui, tab_key: &str, game: GameId, rows: &[GridRow], task: &mut Option<usize>) {
    if rows.is_empty() {
        ui.label(egui::RichText::new("The objective has no tasks.").color(subtle_dark()));
        return;
    }
    let at = task.and_then(|t| rows.iter().position(|row| row.task == t));
    let (up, down) = ui.input(|input| (input.key_pressed(egui::Key::ArrowUp), input.key_pressed(egui::Key::ArrowDown)));
    if ui.memory(|memory| memory.focused().is_none()) && (up || down) {
        let next = match (at, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        *task = Some(rows[next].task);
    }
    let columns = columns(game);
    crate::app::ScrollArea::both().id_salt(("scenario-ai-objectives-grid", tab_key)).auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new(("scenario-ai-objectives-grid-cells", tab_key)).striped(true).num_columns(columns.len()).show(ui, |ui| {
            for column in columns {
                ui.strong(column.title());
            }
            ui.end_row();
            for row in rows {
                let selected = *task == Some(row.task);
                for (k, text) in row.cells.iter().enumerate() {
                    let shown = if k == 0 { format!("{}{text}", "    ".repeat(row.depth)) } else { text.clone() };
                    let truncated: String = if shown.chars().count() > 48 { shown.chars().take(47).chain(std::iter::once('…')).collect() } else { shown };
                    let response = ui.selectable_label(selected, truncated);
                    let response = if k == 1 && !text.is_empty() { response.on_hover_text(text) } else { response };
                    if response.clicked() {
                        *task = if selected { None } else { Some(row.task) };
                    }
                }
                ui.end_row();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFieldData;
    use std::path::{Path, PathBuf};

    fn definitions_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions")
    }

    fn fresh(game: GameId) -> TagFile {
        TagFile::new(definitions_root().join(game.as_str()).join("scenario.json")).expect("a fresh scenario")
    }

    fn add(tag: &mut TagFile, path: &str, count: usize) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(path).unwrap_or_else(|| panic!("{path}"));
        let mut block = field.as_block_mut().expect("a block");
        for _ in 0..count {
            block.add_element();
        }
    }

    fn set(tag: &mut TagFile, path: &str, value: TagFieldData) {
        let mut root = tag.root_mut();
        root.field_path_mut(path).unwrap_or_else(|| panic!("{path}")).set(value).unwrap_or_else(|e| panic!("{path}: {e:?}"));
    }

    /// The plan's gate: the grid has a row per task. Two objectives (four
    /// tasks, none); a child follows its parent, siblings by priority; a
    /// parent cycle still yields every row. Control: an objective that is
    /// not there has no rows.
    #[test]
    fn grid_rows_equal_the_objectives_task_count() {
        let game = GameId::Halo3;
        let mut tag = fresh(game);
        add(&mut tag, "ai objectives", 2);
        add(&mut tag, "ai objectives[0]/tasks", 4);
        // 0: root (priority 1), 1: root (priority 0), 2: child of 0, 3: child of 1.
        for (task, parent, priority) in [(0, -1, 1), (1, -1, 0), (2, 0, 0), (3, 1, 0)] {
            set(&mut tag, &format!("ai objectives[0]/tasks[{task}]/parent"), TagFieldData::ShortBlockIndex(parent));
            set(&mut tag, &format!("ai objectives[0]/tasks[{task}]/priority"), TagFieldData::ShortInteger(priority));
        }
        let root = tag.root();
        let rows = grid_rows(root, game, 0);
        assert_eq!(rows.len(), 4);
        let order: Vec<(usize, usize)> = rows.iter().map(|r| (r.task, r.depth)).collect();
        assert_eq!(order, [(1, 0), (3, 1), (0, 0), (2, 1)]);
        assert!(rows.iter().all(|r| r.cells.len() == columns(game).len()));
        assert_eq!(grid_rows(root, game, 1).len(), 0);
        assert_eq!(grid_rows(root, game, 2).len(), 0, "the control: no third objective");
        assert_eq!(objectives(root).iter().map(|o| o.tasks).collect::<Vec<_>>(), [4, 0]);

        // A cycle: 0's parent is 1, 1's is 0. Both still listed, once each.
        let mut tag = fresh(game);
        add(&mut tag, "ai objectives", 1);
        add(&mut tag, "ai objectives[0]/tasks", 3);
        set(&mut tag, "ai objectives[0]/tasks[0]/parent", TagFieldData::ShortBlockIndex(1));
        set(&mut tag, "ai objectives[0]/tasks[1]/parent", TagFieldData::ShortBlockIndex(0));
        set(&mut tag, "ai objectives[0]/tasks[2]/parent", TagFieldData::ShortBlockIndex(-1));
        let rows = grid_rows(tag.root(), game, 0);
        let mut tasks: Vec<usize> = rows.iter().map(|r| r.task).collect();
        tasks.sort_unstable();
        assert_eq!(tasks, [0, 1, 2]);
    }

    /// Columns per game as the census lists them; Halo 3's grid has none of
    /// Reach's Attitude, Reach's has #fps, Halo 4's has no Filter or #fps.
    #[test]
    fn columns_follow_each_games_census() {
        let titles = |game| columns(game).iter().map(|c| c.title()).collect::<Vec<_>>();
        assert_eq!(titles(GameId::Halo3), ["Task", "Conditions", "Filter", "Style", "Bodies", "Min Str"]);
        assert_eq!(titles(GameId::HaloReach), ["Task", "Conditions", "Filter", "Attitude", "Bodies", "Life", "Min Str", "Kungfu", "#fps"]);
        assert_eq!(titles(GameId::Halo4), ["Task", "Conditions", "Attitude", "Bodies", "Life", "Min Str", "Kungfu"]);
        assert_eq!(titles(GameId::Halo2Amp), titles(GameId::Halo4));
        assert!(columns(GameId::Halo2).is_empty() && columns(GameId::HaloCe).is_empty());
    }

    /// Reach's #fps counts the firing positions in the task's areas, and the
    /// highlight is the task's areas (every task's with none picked).
    #[test]
    fn firing_position_counts_and_the_highlight_follow_the_tasks_areas() {
        let game = GameId::HaloReach;
        let mut tag = fresh(game);
        add(&mut tag, "zones", 1);
        add(&mut tag, "zones[0]/areas", 2);
        add(&mut tag, "zones[0]/firing positions", 3);
        for (i, area) in [0i16, 1, 1].iter().enumerate() {
            set(&mut tag, &format!("zones[0]/firing positions[{i}]/area"), TagFieldData::ShortBlockIndex(*area));
        }
        add(&mut tag, "ai objectives", 1);
        add(&mut tag, "ai objectives[0]/tasks", 2);
        add(&mut tag, "ai objectives[0]/tasks[0]/areas", 1);
        set(&mut tag, "ai objectives[0]/tasks[0]/areas[0]/zone", TagFieldData::ShortBlockIndex(0));
        set(&mut tag, "ai objectives[0]/tasks[0]/areas[0]/area", TagFieldData::CustomShortBlockIndex(1));
        let root = tag.root();
        let rows = grid_rows(root, game, 0);
        let fps = columns(game).iter().position(|&c| c == Column::FiringPositions).expect("Reach has #fps");
        let by_task = |t: usize| rows.iter().find(|r| r.task == t).map(|r| r.cells[fps].clone());
        assert_eq!(by_task(0).as_deref(), Some("2"));
        assert_eq!(by_task(1).as_deref(), Some("0"), "the control: a task with no areas has none");
        assert_eq!(highlight_areas(root, 0, Some(0)), vec![(0u16, 1u16)]);
        assert_eq!(highlight_areas(root, 0, Some(1)), Vec::<(u16, u16)>::new());
        assert_eq!(highlight_areas(root, 0, None), vec![(0u16, 1u16)]);
    }

    /// Kit levels: the grid's rows over every objective equal the tasks (counts printed).
    #[test]
    fn kit_grids_list_every_task() {
        for (game, path) in [
            (GameId::Halo3, "levels\\solo\\040_voi\\040_voi"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m60\\m60"),
            (GameId::Halo4, "environments\\solo\\m40_invasion\\m40_chopper_design"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            if !tags.is_dir() {
                println!("{game:?}: no kit, skipped");
                continue;
            }
            let provider = crate::core::source::store::loose_tags(&tags, game, &definitions_root());
            let tag = match provider.read_tag("scenario", path) {
                Ok(tag) => tag,
                Err(error) => {
                    println!("{game:?} {path}: skipped, {error:?}");
                    continue;
                }
            };
            let root = tag.root();
            let list = objectives(root);
            let tasks: usize = list.iter().map(|o| o.tasks).sum();
            let rows: usize = (0..list.len()).map(|o| grid_rows(root, game, o).len()).sum();
            println!("{game:?} {path}: {} objectives, {tasks} tasks, {rows} rows", list.len());
            assert_eq!(rows, tasks);
        }
    }

    /// Kit levels: tasks' areas read in every game with objectives (the
    /// colours by task come from them), and each points at an area the AI
    /// shapes draw. Prints each level's first task with areas, and where
    /// they are, for a look on screen.
    #[test]
    fn kit_task_areas_read_in_every_game() {
        use blam_sim::scenario::scenario_ai_shapes::read_ai_shapes;
        for (game, path) in [
            (GameId::Halo3, "levels\\solo\\030_outskirts\\030_outskirts"),
            (GameId::Halo3Odst, "levels\\atlas\\sc100\\sc100"),
            (GameId::HaloReach, "levels\\solo\\m10\\m10"),
            (GameId::Halo4, "environments\\solo\\m40_invasion\\m40_chopper_design"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            if !tags.is_dir() {
                println!("{game:?}: no kit, skipped");
                continue;
            }
            let provider = crate::core::source::store::loose_tags(&tags, game, &definitions_root());
            let Ok(tag) = provider.read_tag("scenario", path) else {
                println!("{game:?} {path}: skipped");
                continue;
            };
            let root = tag.root();
            let shapes = read_ai_shapes(root, game);
            let mut with_areas = 0;
            let mut printed = false;
            for (o, objective) in objectives(root).iter().enumerate() {
                for t in 0..objective.tasks {
                    let areas = task_area_types(root, o, Some(t));
                    if areas.is_empty() {
                        continue;
                    }
                    with_areas += 1;
                    for &((zone, area), _) in &areas {
                        let found = shapes.zones.iter().find(|z| z.index == u32::from(zone)).and_then(|z| z.areas.iter().find(|a| a.index == u32::from(area)));
                        assert!(found.is_some(), "{game:?} objective {o} task {t}: area ({zone}, {area}) not among the shapes");
                    }
                    if !printed {
                        printed = true;
                        let ((zone, area), _) = areas[0];
                        let fps: Vec<_> = shapes
                            .zones
                            .iter()
                            .filter(|z| z.index == u32::from(zone))
                            .flat_map(|z| z.firing_positions.iter())
                            .filter(|f| f.area == Some(area))
                            .map(|f| f.point.position)
                            .collect();
                        let n = fps.len().max(1) as f32;
                        let at = fps.iter().fold([0.0f32; 3], |s, p| [s[0] + p.x / n, s[1] + p.y / n, s[2] + p.z / n]);
                        println!("{game:?}: objective {o} ({}) task {t}: areas {areas:?}; first area's points average {at:?}", objective.name);
                    }
                }
            }
            println!("{game:?} {path}: {with_areas} tasks with areas");
            assert!(with_areas > 0, "{game:?}: no task's areas read");
        }
    }
}
