//! Keyboard selection follows displayed folder/tag order, not source order.
use super::*;

#[derive(Clone)]
pub(super) struct NavigationFolder {
    pub path: PathBuf,
    pub label: String,
    toggle: Option<FolderToggle>,
    open: bool,
}

/// Who owns a folder header's open state, so the arrow keys open and close it
/// through that owner. A search result's header takes its state from the
/// search's [`SearchFolders`] every frame; writing egui's `CollapsingState`
/// for it was overwritten on the next frame, and Right or Left on a search
/// result folder never opened or closed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FolderToggle {
    /// egui's `CollapsingState` at this id.
    Collapsing(egui::Id),
    /// A search result header with this state id: the header hands the
    /// toggle to its `SearchFolders` when it is next drawn.
    Search(egui::Id),
}

enum NavigationAction {
    Select(String, egui::Id),
    Toggle(String, egui::Id, FolderToggle, bool),
}

#[derive(Clone, Default)]
struct Navigation {
    names: HashMap<String,String>,
    prefix: String,
    typed_at: f64,
    typed: Option<(String,bool)>,
    pending_key: Option<String>,
    extending: bool,
    scope: Option<egui::Id>,
    owner_scope: Option<egui::Id>,
    owner: Option<egui::Id>,
    rows: Vec<(String, egui::Id)>,
    ready: bool,
    collecting: bool,
    seen: HashSet<egui::Id>,
    step: Option<egui::Key>,
    columns: usize,
    page_rows: usize,
    target: Option<(String, egui::Id)>,
    parents: HashMap<egui::Id, Option<egui::Id>>,
    folders: HashMap<egui::Id, NavigationFolder>,
    parent_stack: Vec<(egui::Id, bool)>,
}

fn state_id() -> egui::Id { egui::Id::unique("browser_keyboard_navigation") }

fn state<R>(ctx: &egui::Context, run: impl FnOnce(&mut Navigation) -> R) -> R {
    ctx.data_mut(|data| run(data.get_temp_mut_or_default::<Navigation>(state_id())))
}

pub(super) fn begin_browser_navigation(ui: &Ui, scope: egui::Id) {
    state(ui.ctx(), |nav| {
        nav.scope = Some(scope);
        nav.parent_stack.clear();
        nav.collecting = nav.owner_scope == Some(scope) && (nav.step.is_some() || nav.typed.is_some() || nav.pending_key.is_some()) && !nav.ready;
        if nav.collecting { nav.rows.clear(); nav.names.clear(); nav.seen.clear(); nav.parents.clear(); nav.folders.clear(); nav.columns = 1; nav.page_rows = 0; }
    });
}

pub(super) fn clear_browser_navigation(ctx: &egui::Context) {
    state(ctx, |nav| *nav = Navigation::default());
}

pub(in crate::app) fn invalidate_browser_navigation(ctx: &egui::Context) {
    state(ctx, |nav| { nav.ready = false; nav.rows.clear(); nav.target = None; });
}

pub(super) fn browser_navigation_select(ui: &Ui, id: egui::Id) {
    state(ui.ctx(), |nav| {
        nav.owner_scope = nav.scope;
        nav.owner = Some(id);
        nav.ready = false;
        nav.rows.clear();
        nav.target = None;
        nav.step = None; nav.prefix.clear(); nav.typed=None; nav.pending_key=None;
    });
}

/// Resolve a programmatic selection against the destination pane's widget IDs
/// on its next draw, retaining keyboard focus and scrolling the row into view.
pub(super) fn request_browser_selection(ctx:&egui::Context,scope:egui::Id,key:String) {
    state(ctx,|nav|*nav=Navigation {owner_scope:Some(scope),pending_key:Some(key),..Default::default()});
    ctx.request_repaint();
}

pub(super) fn register_browser_navigation(ui: &Ui, key: &str, id: egui::Id) {
    state(ui.ctx(), |nav| {
        if nav.collecting && nav.parent_stack.iter().all(|(_, open)| *open) && nav.seen.insert(id) {
            if nav.page_rows == 0 {
                nav.page_rows = (ui.clip_rect().height() / (ui.spacing().interact_size.y + ui.spacing().item_spacing.y)).floor().max(1.0) as usize;
            }
            nav.rows.push((key.to_owned(), id));
            nav.parents.insert(id, nav.parent_stack.last().map(|(id, _)| *id));
        }
    });
}

/// Only while rows are being collected, or for the row that owns the
/// selection (which Enter and the arrows read): recorded for every folder
/// drawn, every frame, the map grew with each folder ever shown.
pub(super) fn register_browser_folder(ui: &Ui, id: egui::Id, toggle: Option<FolderToggle>, path: &Path, label: &str, open: bool) {
    state(ui.ctx(), |nav| {
        if !nav.collecting && nav.owner != Some(id) {
            return;
        }
        nav.folders.insert(id, NavigationFolder {
            path: path.to_owned(), label: label.to_owned(), toggle, open,
        });
    });
}

pub(super) fn selected_browser_folder(ctx: &egui::Context) -> Option<NavigationFolder> {
    state(ctx, |nav| nav.owner.and_then(|id| nav.folders.get(&id).cloned()))
}

pub(super) fn push_browser_parent(ui: &Ui, id: egui::Id, open: bool) {
    state(ui.ctx(), |nav| nav.parent_stack.push((id, open)));
}

pub(super) fn pop_browser_parent(ui: &Ui) {
    state(ui.ctx(), |nav| { nav.parent_stack.pop(); });
}

pub(super) fn browser_navigation_building(ui: &Ui) -> bool {
    state(ui.ctx(), |nav| nav.collecting)
}

pub(super) fn browser_navigation_target(ui: &Ui) -> Option<(String, egui::Id)> {
    state(ui.ctx(), |nav| (nav.scope == nav.owner_scope).then(|| nav.target.clone()).flatten())
}

pub(super) fn reset_browser_navigation_selection(ctx:&egui::Context) {
    state(ctx,|nav|*nav=Navigation{scope:nav.scope,owner_scope:nav.owner_scope,owner:nav.owner,..Default::default()});
}

pub(super) fn browser_navigation_arrived(ui: &Ui) {
    state(ui.ctx(), |nav| nav.target = None);
}

pub(super) fn browser_asset_navigation_id(ui: &Ui, key: &str) -> egui::Id {
    state(ui.ctx(), |nav| nav.scope.unwrap_or(ui.scope_id()).with(("asset", key)))
}

pub(super) fn browser_navigation_columns(ui: &Ui, columns: usize, row_height: f32) {
    state(ui.ctx(), |nav| { if nav.collecting {
        nav.columns = columns;
        nav.page_rows = (ui.clip_rect().height() / row_height).floor().max(1.0) as usize;
    } });
}

fn move_selection(nav: &mut Navigation, key: egui::Key) -> Option<NavigationAction> {
    let index = match nav.rows.iter().position(|(_, id)| Some(*id) == nav.owner) {
        Some(index)=>index,
        None => {
            let index = if key == egui::Key::End { nav.rows.len().saturating_sub(1) } else { 0 };
            let row = nav.rows.get(index)?.clone();
            nav.owner = Some(row.1);
            nav.target = Some(row.clone());
            return Some(NavigationAction::Select(row.0, row.1));
        }
    };
    let (current_key, current_id) = nav.rows[index].clone();
    let folder = nav.folders.get(&current_id);
    let next = match key {
        egui::Key::Home => 0,
        egui::Key::End => nav.rows.len().saturating_sub(1),
        egui::Key::PageUp | egui::Key::PageDown => {
            let page = nav.page_rows.max(1) * nav.columns.max(1);
            if key == egui::Key::PageUp { index.saturating_sub(page) }
            else { (index + page).min(nav.rows.len().saturating_sub(1)) }
        }
        // In a grid of cells (the folder pane's Asset Browser), Left and
        // Right step along the row; folders and parents only exist in a tree.
        egui::Key::ArrowRight if folder.is_none() && nav.columns > 1 => {
            let next = index + 1;
            if next >= nav.rows.len() { return None; }
            next
        }
        egui::Key::ArrowLeft if folder.is_none() && nav.columns > 1 => index.checked_sub(1)?,
        egui::Key::ArrowRight => {
            let folder = folder?;
            if !folder.open {
                return Some(NavigationAction::Toggle(current_key, current_id, folder.toggle?, true));
            }
            let next = index + 1;
            let (_, child_id) = nav.rows.get(next)?;
            if nav.parents.get(child_id).copied().flatten() != Some(current_id) { return None; }
            next
        }
        egui::Key::ArrowLeft => {
            if let Some(folder) = folder.filter(|folder| folder.open)
                && let Some(toggle) = folder.toggle
            {
                return Some(NavigationAction::Toggle(current_key, current_id, toggle, false));
            }
            let parent = nav.parents.get(&current_id).copied().flatten()?;
            nav.rows.iter().position(|(_, id)| *id == parent)?
        }
        // Up from a grid's first row stays put rather than jumping to its
        // first cell.
        egui::Key::ArrowUp if index < nav.columns.max(1) && nav.columns > 1 => return None,
        _ => {
            let step = if key == egui::Key::ArrowUp { -1 } else { 1 };
            index.saturating_add_signed(step * nav.columns.max(1) as isize).min(nav.rows.len().saturating_sub(1))
        }
    };
    let target = nav.rows.get(next)?.clone();
    nav.owner = Some(target.1);
    nav.target = Some(target.clone());
    Some(NavigationAction::Select(target.0, target.1))
}

fn apply_navigation(ctx: &egui::Context, action: NavigationAction) -> (String, egui::Id) {
    match action {
        NavigationAction::Select(key, id) => (key, id),
        NavigationAction::Toggle(key, id, toggle, open) => {
            match toggle {
                FolderToggle::Collapsing(collapse_id) => {
                    let mut collapse = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, collapse_id, !open);
                    collapse.set_open(open);
                    collapse.store(ctx);
                }
                FolderToggle::Search(header_id) => queue_keyboard_search_toggle(ctx, header_id, open),
            }
            state(ctx, |nav| {
                nav.ready = false;
                nav.target = Some((key.clone(), id));
                if let Some(folder) = nav.folders.get_mut(&id) { folder.open = open; }
            });
            (key, id)
        }
    }
}

fn keyboard_search_toggle_id(header_id: egui::Id) -> egui::Id {
    header_id.with("keyboard_search_toggle")
}

/// Ask the search result header with state id `header_id` to open (or
/// close) on its next draw, as a click on its arrow would.
pub(super) fn queue_keyboard_search_toggle(ctx: &egui::Context, header_id: egui::Id, open: bool) {
    ctx.data_mut(|data| data.insert_temp(keyboard_search_toggle_id(header_id), open));
}

/// The open state the arrow keys asked of this search result header, taken
/// so it applies once.
pub(super) fn take_keyboard_search_toggle(ctx: &egui::Context, header_id: egui::Id) -> Option<bool> {
    ctx.data_mut(|data| data.remove_temp::<bool>(keyboard_search_toggle_id(header_id)))
}

/// The first arrow press collects the expanded tree once. Subsequent presses
/// reuse that order until another interaction invalidates browser selection.
pub(super) fn move_browser_selection(ctx: &egui::Context, key: egui::Key) -> Option<(String, egui::Id)> {
    let target = state(ctx, |nav| {
        if nav.ready { move_selection(nav, key) }
        else { nav.step = Some(key); None }
    }).map(|action| apply_navigation(ctx, action));
    ctx.request_repaint();
    target
}

pub(super) fn finish_browser_navigation(ui: &Ui) {
    let target = state(ui.ctx(), |nav| {
        if !nav.collecting { return None; }
        nav.collecting = false;
        nav.ready = true;
        if let Some(key)=nav.pending_key.take() {
            let row=nav.rows.iter().find(|(candidate,_)|candidate==&key)?.clone();
            nav.owner=Some(row.1);nav.target=Some(row.clone());
            return Some(NavigationAction::Select(row.0,row.1));
        }
        if let Some((prefix,cycle))=nav.typed.take() { return type_selection(nav,&prefix,cycle); }
        let step = nav.step.take()?;
        move_selection(nav, step)
    });
    if let Some(action) = target {
        let (key, id) = apply_navigation(ui.ctx(), action);
        set_browser_selected_tag(ui, Some(key));
        ui.memory_mut(|memory| memory.request_focus(id));
        ui.data_mut(|data| data.insert_temp(browser_selection_owner_id(), (id, ui.clip_rect())));
        ui.ctx().request_repaint();
    }
}

fn type_selection(nav: &mut Navigation, prefix: &str, cycle: bool) -> Option<NavigationAction> {
    if nav.rows.is_empty() {
        return None;
    }
    let current = nav.rows.iter().position(|(_, id)| Some(*id) == nav.owner);
    let start = if cycle {
        current
            .map(|index| (index + 1) % nav.rows.len())
            .unwrap_or(0)
    } else {
        current.unwrap_or(0)
    };
    for offset in 0..nav.rows.len() {
        let row = &nav.rows[(start + offset) % nav.rows.len()];
        let name = nav
            .names
            .get(&row.0)
            .map(String::as_str)
            .unwrap_or_else(|| tag_path::name(&row.0));
        if name.to_lowercase().starts_with(prefix) {
            nav.owner = Some(row.1);
            nav.target = Some(row.clone());
            return Some(NavigationAction::Select(row.0.clone(), row.1));
        }
    }
    None
}
pub(super) fn register_browser_name(ui: &Ui, key: &str, name: &str) {
    state(ui.ctx(), |nav| {
        if nav.collecting {
            nav.names.insert(key.into(), name.into());
        }
    });
}
pub(super) fn browser_navigation_extend(ctx: &egui::Context, extend: bool) {
    state(ctx, |nav| {
        nav.extending = extend;
        nav.prefix.clear();
    });
}
pub(super) fn browser_navigation_extending(ctx:&egui::Context)->bool {state(ctx,|nav|nav.extending)}
pub(super) fn type_browser_selection(ctx:&egui::Context,text:&str)->Option<(String,egui::Id)> {
    let now=ctx.input(|input|input.time);
    let action=state(ctx,|nav|{
        let text=text.to_lowercase();
        let continuing=now-nav.typed_at<=1.0 && !nav.prefix.is_empty();
        let cycle=!continuing || nav.prefix==text;
        if !continuing || nav.prefix==text {nav.prefix=text;}else{nav.prefix.push_str(&text);}
        nav.typed_at=now;nav.extending=false;let prefix=nav.prefix.clone();
        if nav.ready {type_selection(nav,&prefix,cycle)}else{nav.typed=Some((prefix,cycle));None}
    }); ctx.request_repaint(); action.map(|action|apply_navigation(ctx,action))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A three-column grid of seven cells, with cell `owner` selected.
    fn grid(owner: usize) -> Navigation {
        let rows: Vec<(String, egui::Id)> = (0..7)
            .map(|index| (format!("cell{index}"), egui::Id::unique(("grid_cell", index))))
            .collect();
        Navigation { owner: Some(rows[owner].1), rows, columns: 3, ..Default::default() }
    }

    fn selected(action: Option<NavigationAction>) -> Option<String> {
        match action? {
            NavigationAction::Select(key, _) => Some(key),
            NavigationAction::Toggle(..) => panic!("a grid cell is not a folder"),
        }
    }

    /// Right on a closed search result folder, and Left on an open one, go to
    /// the header's search state, not to an egui `CollapsingState` the
    /// header overwrites from its `SearchFolders` every frame.
    #[test]
    fn arrows_toggle_a_search_result_folder_through_its_search_state() {
        let header_id = egui::Id::unique("search_header");
        let row_id = egui::Id::unique("search_row");
        for (open, key, wanted) in [(false, egui::Key::ArrowRight, true), (true, egui::Key::ArrowLeft, false)] {
            let ctx = egui::Context::default();
            let mut nav = Navigation {
                owner: Some(row_id),
                rows: vec![("objects".to_owned(), row_id)],
                ..Default::default()
            };
            nav.folders.insert(row_id, NavigationFolder {
                path: PathBuf::from("objects"),
                label: "objects".to_owned(),
                toggle: Some(FolderToggle::Search(header_id)),
                open,
            });
            let action = move_selection(&mut nav, key).expect("the arrow toggles the folder");
            assert!(matches!(action, NavigationAction::Toggle(_, _, FolderToggle::Search(id), now) if id == header_id && now == wanted));
            apply_navigation(&ctx, action);
            assert!(
                egui::collapsing_header::CollapsingState::load(&ctx, header_id).is_none(),
                "no CollapsingState written for a search header"
            );
            assert_eq!(take_keyboard_search_toggle(&ctx, header_id), Some(wanted));
            assert_eq!(take_keyboard_search_toggle(&ctx, header_id), None, "applied once");
        }
    }

    /// Left and Right step along a grid's row, Up from the first row stays
    /// put, and the ends of the grid go nowhere.
    #[test]
    fn left_and_right_step_through_a_grid_and_up_stays_on_the_first_row() {
        assert_eq!(selected(move_selection(&mut grid(1), egui::Key::ArrowRight)).as_deref(), Some("cell2"));
        assert_eq!(selected(move_selection(&mut grid(1), egui::Key::ArrowLeft)).as_deref(), Some("cell0"));
        assert_eq!(selected(move_selection(&mut grid(0), egui::Key::ArrowLeft)), None);
        assert_eq!(selected(move_selection(&mut grid(6), egui::Key::ArrowRight)), None);
        assert_eq!(selected(move_selection(&mut grid(2), egui::Key::ArrowUp)), None);
        assert_eq!(selected(move_selection(&mut grid(4), egui::Key::ArrowUp)).as_deref(), Some("cell1"));
        assert_eq!(selected(move_selection(&mut grid(4), egui::Key::ArrowDown)).as_deref(), Some("cell6"));
    }
}
