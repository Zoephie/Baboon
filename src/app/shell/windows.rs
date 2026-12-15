//! Baboon's windows. Every window is a peer: a full workspace with its own
//! layout of kits, sharing the kits themselves (`Model::kits`) with the
//! others. A kit shows in any number of windows; a tag is open in one.
//!
//! See `todo/child-windows/PLAN.md` for the design.

use super::*;

/// A window, for as long as it is open. Never reused: a deferred action that
/// recorded a closed window's id finds nothing, where a positional index
/// would retarget whichever window slid into its slot (as [`KitId`]).
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Default)]
pub(in crate::app) struct WindowId(pub(in crate::app) u64);

/// What is being dragged off a window.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum DraggedOut {
    /// A tag tab, with its kit.
    Tab { kit: KitId, key: String },
    /// A kit's workspace tab.
    Kit(KitId),
}

/// A tab or kit dragged off the window `from`, with the pointer at `at` on
/// screen (points).
#[derive(Clone, Debug)]
pub(in crate::app) struct CrossWindowDrag {
    pub(in crate::app) what: DraggedOut,
    pub(in crate::app) from: WindowId,
    pub(in crate::app) at: Option<egui::Pos2>,
}

/// While `dragged` (a tab or kit of `tree`, drawn in `window`) is held off
/// the window: record it for the window under the pointer to show where it
/// would land, and once released, send it there. The OS goes on reporting the
/// pointer to the window the press began in while the button is held, outside
/// it too, so its position there, added to where the window is on screen, is
/// the point on screen.
pub(in crate::app) fn note_dragged_off_window(
    ctx: &egui::Context,
    cx: &Ctx,
    cross_drag: &mut Option<CrossWindowDrag>,
    what: Option<DraggedOut>,
    window: WindowId,
) {
    let Some(what) = what else {
        return;
    };
    if !pointer_off_window(ctx) {
        return;
    }
    let (released, pointer, inner) = ctx.input(|input| {
        (input.pointer.any_released(), input.pointer.latest_pos(), input.viewport().inner_rect)
    });
    let at = pointer.zip(inner).map(|(pos, inner)| inner.min + pos.to_vec2());
    if released {
        cx.send(match what {
            DraggedOut::Tab { kit, key } => crate::app::shell::AppAction::DropTabOutside { kit, key, from: window, at },
            DraggedOut::Kit(kit) => crate::app::shell::AppAction::DropKitOutside { kit, from: window, at },
        });
    } else {
        *cross_drag = Some(CrossWindowDrag { what, from: window, at });
        // The window under the pointer shows it next frame.
        ctx.request_repaint();
    }
}

/// Whether the pointer is off this window's content: a tab or kit dragged
/// there leaves the window when released.
pub(in crate::app) fn pointer_off_window(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.pointer.latest_pos()).is_none_or(|pos| !ctx.content_rect().contains(pos))
}

/// One window: where it draws and how its kits are laid out.
pub(in crate::app) struct AppWindow {
    pub(in crate::app) id: WindowId,
    /// The egui viewport the window draws into.
    pub(in crate::app) viewport: egui::ViewportId,
    /// The title last given to the OS window, so it is sent only on change.
    pub(in crate::app) title: String,
    /// Where the window's content is on screen, in points, as of its last
    /// frame: what a tab dropped from another window is tested against.
    pub(in crate::app) screen_rect: Option<egui::Rect>,
    /// Where a new window opens: under the cursor a tab was dropped at, or
    /// where a restored window was.
    pub(in crate::app) open_at: Option<egui::Pos2>,
    /// The size a restored window opens at.
    pub(in crate::app) open_size: Option<egui::Vec2>,
    /// Layout of the kits this window shows: which workspaces are visible and
    /// how they are split. References kits by [`KitId`]; `Model::kits` is the
    /// content store, so repairing the tree never creates or destroys a kit.
    pub(in crate::app) kit_tree: egui_tiles::Tree<KitId>,
}

impl AppWindow {
    /// The kit in front: the one its tab bar shows, or the first of a split.
    pub(in crate::app) fn front_kit(&self) -> Option<KitId> {
        self.kit_tree.active_tiles().into_iter().find_map(|tile| match self.kit_tree.tiles.get(tile) {
            Some(egui_tiles::Tile::Pane(kit)) => Some(*kit),
            _ => None,
        })
    }

    /// The kits this window lays out, in tree order.
    pub(in crate::app) fn kits(&self) -> impl Iterator<Item = KitId> + '_ {
        self.kit_tree.tiles.iter().filter_map(|(_, tile)| match tile {
            egui_tiles::Tile::Pane(kit) => Some(*kit),
            egui_tiles::Tile::Container(_) => None,
        })
    }

    /// Whether this window shows `kit`.
    pub(in crate::app) fn shows(&self, kit: KitId) -> bool {
        self.kits().any(|shown| shown == kit)
    }
}

/// Every open window, and the one actions land on.
pub(in crate::app) struct Windows {
    list: Vec<AppWindow>,
    /// Index into `list` of the window the user last pressed in: where a new
    /// kit opens and where menu actions land, as `Model::active` is for kits.
    active: usize,
    next: u64,
    /// A session restore's windows, by their index in the session: each kit
    /// that loads goes to the windows it showed in, opened as the first kit
    /// naming them lands.
    pub(in crate::app) restored: std::collections::BTreeMap<usize, WindowId>,
    /// The kit that was in front in each restored window.
    pub(in crate::app) restored_front: std::collections::HashMap<WindowId, KitId>,
}

impl Windows {
    /// The first window, drawing in `viewport` with an empty layout. There is
    /// always at least one window while the app runs.
    pub(in crate::app) fn new(viewport: egui::ViewportId) -> Self {
        let mut windows = Self {
            list: Vec::new(),
            active: 0,
            next: 0,
            restored: std::collections::BTreeMap::new(),
            restored_front: std::collections::HashMap::new(),
        };
        windows.open(viewport);
        windows
    }

    /// Open a window drawing in `viewport`, with no kits laid out yet.
    pub(in crate::app) fn open(&mut self, viewport: egui::ViewportId) -> WindowId {
        let id = WindowId(self.next);
        self.next += 1;
        self.list.push(AppWindow {
            id,
            viewport,
            title: String::new(),
            screen_rect: None,
            open_at: None,
            open_size: None,
            kit_tree: egui_tiles::Tree::empty(egui::Id::unique(("kit_tree", id.0))),
        });
        id
    }

    pub(in crate::app) fn active(&self) -> &AppWindow {
        &self.list[self.active]
    }

    pub(in crate::app) fn active_mut(&mut self) -> &mut AppWindow {
        &mut self.list[self.active]
    }

    pub(in crate::app) fn active_id(&self) -> WindowId {
        self.list[self.active].id
    }

    pub(in crate::app) fn get(&self, id: WindowId) -> Option<&AppWindow> {
        self.list.iter().find(|window| window.id == id)
    }

    pub(in crate::app) fn get_mut(&mut self, id: WindowId) -> Option<&mut AppWindow> {
        self.list.iter_mut().find(|window| window.id == id)
    }

    /// Make `id` the window actions land on. A closed window changes nothing.
    pub(in crate::app) fn activate(&mut self, id: WindowId) {
        if let Some(index) = self.list.iter().position(|window| window.id == id) {
            self.active = index;
        }
    }

    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = &AppWindow> {
        self.list.iter()
    }

    pub(in crate::app) fn iter_mut(&mut self) -> impl Iterator<Item = &mut AppWindow> {
        self.list.iter_mut()
    }

    pub(in crate::app) fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether any window lays out `kit`.
    pub(in crate::app) fn any_shows(&self, kit: KitId) -> bool {
        self.list.iter().any(|window| window.shows(kit))
    }

    /// The window to act on `kit` in: the active one if it shows the kit,
    /// else the first that does.
    pub(in crate::app) fn showing(&self, kit: KitId) -> Option<WindowId> {
        if self.active().shows(kit) {
            return Some(self.active_id());
        }
        self.list.iter().find(|window| window.shows(kit)).map(|window| window.id)
    }

    /// The window whose content is under `point` on screen, if any but
    /// `except`'s.
    pub(in crate::app) fn at_screen_point(&self, point: egui::Pos2, except: WindowId) -> Option<WindowId> {
        self.list.iter()
            .filter(|window| window.id != except)
            .find(|window| window.screen_rect.is_some_and(|rect| rect.contains(point)))
            .map(|window| window.id)
    }

    /// Every open window's id, in opening order.
    pub(in crate::app) fn ids(&self) -> Vec<WindowId> {
        self.list.iter().map(|window| window.id).collect()
    }

    /// The window drawn in eframe's root viewport, while it is open. Closing
    /// it while others stay hides the root, which goes on hosting them.
    pub(in crate::app) fn root_window(&self) -> Option<WindowId> {
        self.list.iter().find(|window| window.viewport == egui::ViewportId::ROOT).map(|window| window.id)
    }

    /// Open a window of its own OS window: a child viewport of the root.
    pub(in crate::app) fn open_child(&mut self) -> WindowId {
        let viewport = egui::ViewportId::from_hash_of(("baboon_window", self.next));
        self.open(viewport)
    }

    /// Forget a closed window. The active window stays the same one if it is
    /// still open, else becomes the first. The last window is never removed:
    /// the app quits instead.
    pub(in crate::app) fn remove(&mut self, id: WindowId) -> Option<AppWindow> {
        if self.list.len() <= 1 {
            return None;
        }
        let index = self.list.iter().position(|window| window.id == id)?;
        let active = self.active_id();
        let removed = self.list.remove(index);
        self.active = self.list.iter().position(|window| window.id == active).unwrap_or(0);
        Some(removed)
    }
}

impl Baboon {
    /// The live window for a session's window `index`: the first window for
    /// 0, else the one the restore opened for it, opened now (where it was,
    /// at the size it was) if none has been.
    fn window_for_session_index(&mut self, index: usize, rect: Option<[f32; 4]>) -> WindowId {
        if index == 0 {
            return self.windows.ids()[0];
        }
        if let Some(window) = self.windows.restored.get(&index).filter(|window| self.windows.get(**window).is_some()) {
            return *window;
        }
        let window = self.windows.open_child();
        if let Some(open) = self.windows.get_mut(window) {
            open.open_at = rect.map(|[x, y, ..]| egui::pos2(x, y));
            open.open_size = rect.map(|[.., width, height]| egui::vec2(width, height));
        }
        self.windows.restored.insert(index, window);
        window
    }

    /// Put a kit a session restore is loading in the windows it showed in,
    /// and out of any it did not (a new kit is laid out in the active window).
    /// Each window's front kit is put back in front. No windows saved means
    /// one window, which the kit is already in.
    pub(in crate::app) fn place_restored_kit_in_windows(&mut self, kit: KitId, windows: &[crate::app::shell::session::SessionKitWindow]) {
        if windows.is_empty() {
            return;
        }
        let mut shown_in = Vec::new();
        for saved in windows {
            let window = self.window_for_session_index(saved.index, saved.rect);
            shown_in.push(window);
            if saved.front {
                self.windows.restored_front.insert(window, kit);
            }
            if let Some(open) = self.windows.get_mut(window) {
                crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, kit, None);
            }
        }
        for window in self.windows.ids() {
            if shown_in.contains(&window) {
                continue;
            }
            let Some(open) = self.windows.get_mut(window) else { continue };
            let tile = open.kit_tree.tiles.iter().find_map(|(tile, content)|
                matches!(content, egui_tiles::Tile::Pane(shown) if *shown == kit).then_some(*tile));
            if let Some(tile) = tile {
                crate::app::shell::tab_selection::with_tab_neighbour_selection(&mut open.kit_tree,
                    |tree| { tree.remove_recursively(tile); });
            }
        }
        for (window, front) in self.windows.restored_front.clone() {
            if let Some(open) = self.windows.get_mut(window) {
                open.kit_tree.make_active(|_, tile| matches!(tile, egui_tiles::Tile::Pane(shown) if *shown == front));
            }
        }
    }

    /// Once a restored kit's panes have opened (in one window), lay them out
    /// in the windows they were in, each as it was. Nothing changes unless
    /// the windows' layouts hold exactly the panes that opened.
    pub(in crate::app) fn lay_out_restored_windows(
        &mut self,
        kit_index: usize,
        windows: &[crate::app::shell::session::SessionKitWindow],
        opened_keys: &std::collections::HashMap<crate::app::shell::session_layout::SessionPaneRef, String>,
    ) {
        if windows.is_empty() {
            return;
        }
        let kit = self.model.kits[kit_index].id;
        let mut seen = std::collections::HashSet::new();
        let mut layouts = Vec::new();
        for saved in windows {
            let window = if saved.index == 0 {
                self.windows.ids()[0]
            } else {
                match self.windows.restored.get(&saved.index) {
                    Some(window) if self.windows.get(*window).is_some() => *window,
                    _ => continue,
                }
            };
            let Some(layout) = saved.layout.as_ref().and_then(|layout| layout.filter_map(&mut |pane| {
                opened_keys.get(pane).filter(|key| seen.insert((*key).clone())).cloned()
            })) else {
                continue;
            };
            layouts.push((window, layout));
        }
        if layouts.is_empty() {
            return;
        }
        let open: std::collections::HashSet<String> = self.views[kit].tabs_from_tree().into_iter().collect();
        if open != seen {
            return;
        }
        self.views[kit].tag_trees.clear_all();
        for (window, layout) in layouts {
            self.views[kit].tag_trees.replace(window, layout.to_tree(crate::app::kits::tag_tree_id(kit, window)));
        }
        self.kit_and_view(kit_index).sync_open_tabs();
    }

    /// Bring forward a window a tag was focused in this frame from elsewhere
    /// (a Find result, a reference, a reveal): it becomes the active window,
    /// with the tag's kit the active kit in it, and its OS window takes focus.
    pub(in crate::app) fn raise_requested_windows(&mut self) {
        let raised: Vec<(usize, WindowId)> = self.model.kits.iter().enumerate()
            .filter_map(|(index, kit)| self.views[kit.id].tag_trees.raise.map(|window| (index, window)))
            .collect();
        for (index, window) in raised {
            let kit = self.model.kits[index].id;
            self.views[kit].tag_trees.take_raise();
            if self.windows.get(window).is_none() {
                continue;
            }
            self.windows.activate(window);
            self.dialogs.opening_window = window;
            self.focus_kit(index);
            if let Some(viewport) = self.windows.get(window).map(|open| open.viewport) {
                self.egui_ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
            }
        }
    }

    /// What `window`'s title bar says: `Baboon — <kit> — <tab>`, for its
    /// front kit and that kit's current tab when it is in this window, else
    /// the tab in front here. Just `Baboon` over an empty workspace.
    pub(in crate::app) fn window_title(&self, window: WindowId) -> String {
        let Some(index) = self.windows.get(window).and_then(AppWindow::front_kit).and_then(|kit| self.model.kit_index(kit)) else {
            return "Baboon".to_owned();
        };
        let kit = &self.model.kits[index];
        if kit.is_empty_workspace() {
            return "Baboon".to_owned();
        }
        let view = &self.views[kit.id];
        let current = kit.current_pane.clone()
            .filter(|key| view.tag_trees.tile_for_key(key).is_some_and(|(at, _)| at == window));
        let tab = current.or_else(|| view.front_pane(window))
            .and_then(|key| crate::app::shell::tag_tiles::pane_label(kit, view, &key))
            .map(|(label, _)| label);
        let kit_label = crate::app::kits::kit_strip_label(kit);
        match tab {
            Some(tab) => format!("Baboon — {kit_label} — {tab}"),
            None => format!("Baboon — {kit_label}"),
        }
    }

    /// The user asked to close `window`, by its title bar or the root's.
    ///
    /// As closing the app does, for one window: once any edit still focused
    /// has committed, each of its tags with unsaved edits is asked about
    /// (Save, Don't Save or Cancel), then its tabs close, each kit no other
    /// window shows closes, and the window goes. Closing the last window is
    /// closing the app.
    pub(in crate::app) fn request_window_close(&mut self, window: WindowId, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(
            self.windows.get(window).map_or(egui::ViewportId::ROOT, |open| open.viewport),
            egui::ViewportCommand::CancelClose,
        );
        let action = if self.windows.len() <= 1 {
            PendingCloseAction::App
        } else {
            PendingCloseAction::Window { window, tabs: self.window_tabs(window) }
        };
        self.defer_file_action(crate::app::shell::DeferredFileAction::Close(action), ctx);
    }

    /// The tabs open in `window`, by kit.
    pub(in crate::app) fn window_tabs(&self, window: WindowId) -> Vec<(KitId, Vec<String>)> {
        self.model.kits.iter().filter_map(|kit| {
            let tree = self.views[kit.id].tag_trees.get(window)?;
            let keys: Vec<String> = tree.tiles.iter().filter_map(|(_, tile)| match tile {
                egui_tiles::Tile::Pane(key) => Some(key.clone()),
                egui_tiles::Tile::Container(_) => None,
            }).collect();
            (!keys.is_empty()).then_some((kit.id, keys))
        }).collect()
    }

    /// Every tab open in `window`, with its kit's index.
    pub(in crate::app) fn window_tab_keys(&self, window: WindowId) -> Vec<(usize, String)> {
        let mut keys = Vec::new();
        for (index, kit) in self.model.kits.iter().enumerate() {
            if let Some(tree) = self.views[kit.id].tag_trees.get(window) {
                for (_, tile) in tree.tiles.iter() {
                    if let egui_tiles::Tile::Pane(key) = tile {
                        keys.push((index, key.clone()));
                    }
                }
            }
        }
        keys
    }

    /// Take `kit` out of `window`: its workspace tab, its tag layout and its
    /// browser view there. It stays open in the other windows that show it.
    /// The window, if this was its last kit, closes on the next frame.
    pub(in crate::app) fn remove_kit_from_window(&mut self, kit: KitId, window: WindowId) {
        if let Some(open) = self.windows.get_mut(window) {
            let tile = open.kit_tree.tiles.iter().find_map(|(tile, content)|
                matches!(content, egui_tiles::Tile::Pane(shown) if *shown == kit).then_some(*tile));
            if let Some(tile) = tile {
                crate::app::shell::tab_selection::with_tab_neighbour_selection(&mut open.kit_tree,
                    |tree| { tree.remove_recursively(tile); });
            }
        }
        if let Some(home) = self.windows.showing(kit).filter(|shown| *shown != window) {
            self.views[kit].tag_trees.set_home(home);
            self.views[kit].browser.set_home(home);
        }
        self.views[kit].tag_trees.remove(window);
        self.views[kit].browser.forget_window(window);
        if let Some(index) = self.model.kit_index(kit) {
            self.kit_and_view(index).sync_open_tabs();
        }
    }

    /// Close every window left showing no kit (its last kit closed, or moved
    /// to another window). It holds no tabs, so there is nothing to ask. The
    /// only window stays, showing the welcome screen: a new empty workspace,
    /// as Baboon starts with.
    pub(in crate::app) fn close_empty_windows(&mut self) {
        for window in self.windows.ids() {
            if !self.windows.get(window).is_some_and(|open| open.kits().next().is_none()) {
                continue;
            }
            if self.windows.len() > 1 {
                self.close_window_now(window);
            } else {
                let kit = self.push_empty_kit();
                if let Some(open) = self.windows.get_mut(window) {
                    crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, kit, None);
                }
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                }
            }
        }
    }

    /// Close `window` with nothing left to ask: its tabs close, each kit no
    /// other window shows closes, and the window goes. The last window is
    /// never closed here: the app quits instead.
    pub(in crate::app) fn close_window_now(&mut self, window: WindowId) {
        if self.windows.len() <= 1 {
            return;
        }
        for (index, key) in self.window_tab_keys(window) {
            self.close_tab_in(index, &key);
        }
        let kits: Vec<KitId> = self.windows.get(window).map(|open| open.kits().collect()).unwrap_or_default();
        let was_root = self.windows.root_window() == Some(window);
        self.windows.remove(window);
        for kit in kits {
            self.views[kit].tag_trees.remove(window);
            self.views[kit].browser.forget_window(window);
            if !self.windows.any_shows(kit) {
                self.remove_kit(kit);
            }
        }
        if was_root {
            // The root goes on hosting the other windows, out of sight.
            self.egui_ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Visible(false));
        }
        let active = self.windows.active_id();
        self.activate_window(active);
    }
}

impl Baboon {
    /// Window › New Window: a window of its own, showing a new empty
    /// workspace (its welcome screen) to load a game into.
    pub(in crate::app) fn open_new_window(&mut self) -> WindowId {
        let window = self.windows.open_child();
        let kit = self.push_empty_kit();
        if let Some(open) = self.windows.get_mut(window) {
            crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, kit, None);
        }
        self.activate_window(window);
        window
    }

    /// A kit's workspace tab dragged out of `from` and released at `at` on
    /// screen: the kit moves to the window there, or to a new window opened
    /// at that point. See [`Self::move_kit_to_window`].
    pub(in crate::app) fn drop_kit_outside(&mut self, kit: KitId, from: WindowId, at: Option<egui::Pos2>) {
        let target = match at.and_then(|point| self.windows.at_screen_point(point, from)) {
            Some(target) => target,
            None => {
                let window = self.windows.open_child();
                if let Some(open) = self.windows.get_mut(window) {
                    open.open_at = at.map(|point| point - egui::vec2(60.0, 12.0));
                }
                window
            }
        };
        self.move_kit_to_window(kit, from, target);
    }

    /// Move `kit` from window `from` to `to`, with its tabs there. A window
    /// that did not show the kit takes its layout from `from` as it was; one
    /// that did takes the tabs into its own, beside the tab in front. The kit
    /// then leaves `from` (it stays open, in `to`), and a window left with no
    /// kit closes, as everything in it has moved.
    pub(in crate::app) fn move_kit_to_window(&mut self, kit: KitId, from: WindowId, to: WindowId) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        if from == to || self.windows.get(to).is_none() {
            return;
        }
        let had_tabs_there = self.views[kit].tag_trees.get(to).is_some_and(|tree| !tree.is_empty());
        if let Some(open) = self.windows.get_mut(to) {
            crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, kit, None);
        }
        if had_tabs_there {
            let keys: Vec<String> = self.window_tabs(from).into_iter()
                .find(|(tabs_kit, _)| *tabs_kit == kit)
                .map(|(_, keys)| keys)
                .unwrap_or_default();
            for key in keys {
                crate::app::kits::KitMut::new(&mut self.model.kits[index], &mut self.views[kit]).move_tag_pane(&key, to);
            }
        } else if let Some(tree) = self.views[kit].tag_trees.remove(from)
            && let Some(root) = tree.root
        {
            // The layout as it was, under the id this window gives it.
            let moved = egui_tiles::Tree::new(crate::app::kits::tag_tree_id(kit, to), root, tree.tiles);
            self.views[kit].tag_trees.replace(to, moved);
        }
        self.views[kit].tag_trees.set_home(to);
        self.views[kit].browser.set_home(to);
        self.remove_kit_from_window(kit, from);
        if self.windows.get(from).is_some_and(|open| open.kits().next().is_none()) {
            self.close_window_now(from);
        }
        self.windows.activate(to);
        self.dialogs.opening_window = to;
        self.focus_kit(index);
        if let Some(viewport) = self.windows.get(to).map(|open| open.viewport) {
            self.egui_ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
        }
    }

    /// Show, in `window`, where the tab or kit being dragged off another
    /// window would land if released here: the tab group a tag tab would join
    /// (the kit's group in front, or the kit tab bar when this window does not
    /// show the kit yet), or the kit tab bar for a kit.
    pub(in crate::app) fn paint_drop_target(&self, ctx: &egui::Context, window: WindowId) {
        let Some(target) = self.drop_target_rect(window) else {
            return;
        };
        let visuals = ctx.global_style().visuals.clone();
        let stroke = visuals.selection.stroke;
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("cross_window_drop_target")));
        painter.rect(target, 2.0, stroke.color.gamma_multiply(0.35), stroke, egui::StrokeKind::Inside);
    }

    /// Where, in `window`, [`Self::paint_drop_target`] shows the drag off
    /// another window would land, if the pointer is over `window`.
    pub(in crate::app) fn drop_target_rect(&self, window: WindowId) -> Option<egui::Rect> {
        let drag = self.shell.cross_drag_shown.as_ref()?;
        let open = self.windows.get(window)?;
        if drag.from == window || !drag.at.zip(open.screen_rect).is_some_and(|(at, rect)| rect.contains(at)) {
            return None;
        }
        // The kit tab bar: the top of the kit layout.
        const KIT_TAB_BAR: f32 = 26.0;
        const TAG_TAB_BAR: f32 = 24.0;
        let kit_bar = open.kit_tree.root().and_then(|root| open.kit_tree.tiles.rect(root))
            .map(|rect| egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), KIT_TAB_BAR)));
        match &drag.what {
            DraggedOut::Kit(_) => kit_bar,
            DraggedOut::Tab { kit, .. } if open.shows(*kit) => {
                let view = &self.views[*kit];
                let group = view.tag_trees.get(window).and_then(|tree| {
                    let front = view.front_pane(window)?;
                    let tile = tree.tiles.iter().find_map(|(id, tile)|
                        matches!(tile, egui_tiles::Tile::Pane(key) if *key == front).then_some(*id))?;
                    let group = tree.tiles.parent_of(tile).unwrap_or(tile);
                    tree.tiles.rect(group)
                });
                group.map(|rect| egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), TAG_TAB_BAR)))
                    .or_else(|| open.kit_tree.tiles.iter().find_map(|(id, tile)|
                        matches!(tile, egui_tiles::Tile::Pane(shown) if shown == kit).then_some(*id))
                        .and_then(|tile| open.kit_tree.tiles.rect(tile)))
            }
            DraggedOut::Tab { .. } => kit_bar,
        }
    }

    /// A tab dragged out of `from` and released at `at` on screen: it moves
    /// to the window there, or to a new window opened at that point.
    pub(in crate::app) fn drop_tab_outside(&mut self, kit: KitId, key: &str, from: WindowId, at: Option<egui::Pos2>) {
        let target = at.and_then(|point| self.windows.at_screen_point(point, from));
        if target.is_none() {
            let window = self.windows.open_child();
            if let Some(open) = self.windows.get_mut(window) {
                // Its title bar under the cursor rather than its content.
                open.open_at = at.map(|point| point - egui::vec2(60.0, 12.0));
            }
            self.move_tab_to_window(kit, key, Some(window));
            return;
        }
        self.move_tab_to_window(kit, key, target);
    }

    /// Move `key`'s tab of `kit` to `to`, or to a new window when `to` is
    /// `None`. The window gets the kit laid out if it did not show it, and
    /// comes to the front with the tab in front in it. The tag's document and
    /// any unsaved edits go with the tab.
    pub(in crate::app) fn move_tab_to_window(&mut self, kit: KitId, key: &str, to: Option<WindowId>) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let to = match to {
            Some(to) if self.windows.get(to).is_some() => to,
            Some(_) => return,
            None => self.windows.open_child(),
        };
        if let Some(open) = self.windows.get_mut(to) {
            crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, kit, None);
        }
        let from = self.views[kit].tag_trees.tile_for_key(key).map(|(window, _)| window);
        crate::app::kits::KitMut::new(&mut self.model.kits[index], &mut self.views[kit]).move_tag_pane(key, to);
        // Its kit's last tab in the window it left: the kit leaves that window
        // too (it shows in this one), and a window left with no kit closes.
        if let Some(from) = from.filter(|from| *from != to)
            && self.views[kit].tag_trees.get(from).is_none_or(|tree| {
                // Removing a tab can leave its empty group behind.
                !tree.tiles.tiles().any(|tile| matches!(tile, egui_tiles::Tile::Pane(_)))
            })
        {
            self.remove_kit_from_window(kit, from);
        }
        self.activate_window(to);
        if let Some(viewport) = self.windows.get(to).map(|open| open.viewport) {
            self.egui_ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    const MODEL: &str = "objects\\props\\crate.model";
    const OTHER: &str = "objects\\props\\barrel.model";

    fn kit(name: &str) -> LooseKit {
        let kit = LooseKit::new(name, "halo3_mcc");
        kit.write_mcc("objects\\props\\crate", "model", |_| {});
        kit.write_mcc("objects\\props\\barrel", "model", |_| {});
        kit
    }

    /// The window `key`'s tab is open in, if any.
    fn window_of(app: &Baboon, key: &str) -> Option<WindowId> {
        let kit = app.model.kits[app.model.active].id;
        app.views[kit].tag_trees.tile_for_key(key).map(|(window, _)| window)
    }

    /// A tab moved to a new window takes its document and edits with it; the
    /// kit shows in both windows and the tag stays open once, in the new one.
    #[test]
    fn a_tab_moved_to_a_new_window_keeps_its_edits_and_its_kit_shows_in_both() {
        let kit = kit("move-tab");
        let mut app = app();
        kit.install(&mut app);
        // What every frame does first: lay the installed kit out in the window.
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        edit_field(&mut app, &model, "disappear distance", "12.5");
        let first = app.windows.active_id();
        let kit_id = app.model.kits[app.model.active].id;

        app.move_tab_to_window(kit_id, &model, None);

        assert_eq!(app.windows.len(), 2);
        let second = app.windows.active_id();
        assert_ne!(second, first, "the new window is the active one");
        assert_eq!(window_of(&app, &model), Some(second));
        assert_eq!(window_of(&app, &other), Some(first));
        assert!(app.windows.get(first).unwrap().shows(kit_id) && app.windows.get(second).unwrap().shows(kit_id));
        let kit_state = &app.model.kits[app.model.active];
        assert_eq!(kit_state.open_tabs.iter().filter(|key| **key == model).count(), 1, "open once");
        assert!(kit_state.parsed_tags[&model].dirty.is_set(), "the edit moved with the tab");
        assert_eq!(kit_state.selected_key.as_deref(), Some(model.as_str()));
    }

    /// Opening a tag that is open in another window focuses it there rather
    /// than opening it again.
    #[test]
    fn opening_a_tag_open_in_another_window_focuses_it_there() {
        let kit = kit("open-elsewhere");
        let mut app = app();
        kit.install(&mut app);
        // What every frame does first: lay the installed kit out in the window.
        app.sync_kit_tree();
        // A tab stays behind, so the kit stays in the first window.
        kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();
        app.activate_window(app.windows.ids()[0]);

        app.kit_and_view(app.model.active).open_tag_pane(&model);
        app.raise_requested_windows();

        assert_eq!(window_of(&app, &model), Some(second));
        assert_eq!(app.model.kits[app.model.active].open_tabs.iter().filter(|key| **key == model).count(), 1);
        assert_eq!(app.windows.active_id(), second, "the window it is open in comes to the front");
        assert_eq!(app.model.kits[app.model.active].id, kit_id);
    }

    /// Closing a window closes its tabs; a kit another window still shows
    /// stays open there, and its other tabs with it.
    #[test]
    fn closing_a_window_closes_its_tabs_and_keeps_a_kit_another_window_shows() {
        let kit = kit("close-window");
        let mut app = app();
        kit.install(&mut app);
        // What every frame does first: lay the installed kit out in the window.
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();

        app.close_window_now(second);

        assert_eq!(app.windows.len(), 1);
        let index = app.model.kit_index(kit_id).expect("the kit stays open in the first window");
        let open = &app.model.kits[index].open_tabs;
        assert!(!open.contains(&model), "the closed window's tab closed");
        assert!(open.contains(&other), "the first window's tab stays");
        assert!(app.views[kit_id].tag_trees.get(second).is_none());
    }

    /// New Window shows a new empty workspace; closing the window closes it,
    /// as no other window shows it.
    #[test]
    fn a_new_windows_workspace_closes_with_it() {
        let mut app = app();
        let kits_before = app.model.kits.len();

        let window = app.open_new_window();

        assert_eq!(app.windows.len(), 2);
        assert_eq!(app.model.kits.len(), kits_before + 1);
        let new_kit = app.model.kits[app.model.active].id;
        assert!(app.windows.get(window).unwrap().shows(new_kit));

        app.close_window_now(window);

        assert_eq!(app.windows.len(), 1);
        assert!(app.model.kit_index(new_kit).is_none(), "its workspace closed with it");
    }

    /// The tags the open save prompt lists.
    fn prompted(app: &Baboon) -> Vec<String> {
        app.dialogs
            .get::<crate::app::documents::SaveChangesPrompt>()
            .map(|prompt| prompt.dirty_tags.iter().map(|entry| entry.tag_id.clone()).collect())
            .unwrap_or_default()
    }

    /// A window holding a tag with unsaved edits asks about it before
    /// closing: Cancel keeps the window, Don't Save closes it and drops the
    /// edit, and the kit stays in the window that still shows it.
    #[test]
    fn closing_a_window_with_unsaved_edits_asks_first() {
        use crate::app::documents::{PendingCloseAction, SaveChangesPromptAction};
        let kit = kit("close-prompt");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        edit_field(&mut app, &model, "disappear distance", "12.5");
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();
        let ctx = egui::Context::default();
        let close = |app: &Baboon| PendingCloseAction::Window { window: second, tabs: app.window_tabs(second) };

        app.request_close_action(close(&app), &ctx);
        assert_eq!(prompted(&app), vec![model.clone()], "the window's unsaved tag is asked about");
        app.apply_save_changes_prompt_action(SaveChangesPromptAction::Cancel, &ctx);
        assert_eq!(app.windows.len(), 2, "Cancel keeps the window");
        assert!(app.model.kits[app.model.kit_index(kit_id).unwrap()].parsed_tags[&model].dirty.is_set());

        app.request_close_action(close(&app), &ctx);
        app.apply_save_changes_prompt_action(SaveChangesPromptAction::DontSave, &ctx);
        assert_eq!(app.windows.len(), 1, "Don't Save closes the window");
        let index = app.model.kit_index(kit_id).expect("the kit stays in the first window");
        assert!(!app.model.kits[index].open_tabs.contains(&model));
        assert!(app.model.kits[index].open_tabs.contains(&other));
        assert!(!app.model.kits[index].parsed_tags.contains_key(&model), "the edit went with the tab");
    }

    /// A window whose tabs are all saved closes without asking.
    #[test]
    fn closing_a_window_with_nothing_unsaved_asks_nothing() {
        use crate::app::documents::PendingCloseAction;
        let kit = kit("close-clean");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();

        app.request_close_action(PendingCloseAction::Window { window: second, tabs: app.window_tabs(second) }, &egui::Context::default());

        assert!(prompted(&app).is_empty());
        assert_eq!(app.windows.len(), 1);
    }

    /// Close All Tabs closes the tabs of the window it was picked in, not
    /// the kit's tabs in another window.
    #[test]
    fn close_all_tabs_closes_only_the_active_windows_tabs() {
        use crate::app::documents::PendingCloseAction;
        let kit = kit("close-all-window");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &model, None);
        let first = app.windows.ids()[0];
        app.activate_window(first);

        let action = app.scope_close_to_active_window(PendingCloseAction::AllTabs { kit: kit_id });
        app.request_close_action(action, &egui::Context::default());

        let open = &app.model.kits[app.model.kit_index(kit_id).unwrap()].open_tabs;
        assert!(!open.contains(&other), "the first window's tab closed");
        assert!(open.contains(&model), "the other window's tab stays");
    }

    /// A window's title names its front kit and its tab in front there:
    /// the kit's current tab when it is in this window, else this window's.
    #[test]
    fn a_window_is_titled_by_its_kit_and_tab() {
        let mut app = app();
        assert_eq!(app.window_title(app.windows.active_id()), "Baboon", "an empty workspace");
        let kit = kit("titles");
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let first = app.windows.active_id();
        let kit_id = app.model.kits[app.model.active].id;
        let kit_label = crate::app::kits::kit_strip_label(&app.model.kits[app.model.active]);
        let label = |app: &Baboon, key: &str| {
            let index = app.model.kit_index(kit_id).unwrap();
            crate::app::shell::tag_tiles::pane_label(&app.model.kits[index], &app.views[kit_id], key).unwrap().0
        };
        assert_eq!(app.window_title(first), format!("Baboon — {kit_label} — {}", label(&app, &model)));

        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();

        assert_eq!(app.window_title(second), format!("Baboon — {kit_label} — {}", label(&app, &model)));
        assert_eq!(app.window_title(first), format!("Baboon — {kit_label} — {}", label(&app, &other)),
            "the kit's current tab is in the other window, so this one names its own");
    }

    /// A tab dragged out of its window and dropped on another moves there;
    /// dropped where no window is, it opens a new window at the cursor.
    #[test]
    fn a_tab_dropped_outside_its_window_goes_to_the_window_under_it_or_a_new_one() {
        let kit = kit("drop-outside");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        app.move_tab_to_window(kit_id, &other, None);
        let first = app.windows.ids()[0];
        let second = app.windows.ids()[1];
        app.windows.get_mut(first).unwrap().screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
        app.windows.get_mut(second).unwrap().screen_rect = Some(egui::Rect::from_min_size(egui::pos2(900.0, 0.0), egui::vec2(800.0, 600.0)));

        app.drop_tab_outside(kit_id, &model, first, Some(egui::pos2(1000.0, 300.0)));
        assert_eq!(window_of(&app, &model), Some(second), "dropped on the second window");

        app.drop_tab_outside(kit_id, &model, second, Some(egui::pos2(400.0, 900.0)));
        assert_eq!(app.windows.len(), 3, "dropped where no window is");
        let third = app.windows.active_id();
        assert_eq!(window_of(&app, &model), Some(third));
        assert!(app.windows.get(third).unwrap().open_at.is_some(), "the new window opens at the cursor");
    }

    /// A restored kit goes to the windows it showed in, opened where they
    /// were, and once its panes are open each window gets its own.
    #[test]
    fn a_restored_kits_panes_go_back_to_their_windows() {
        use crate::app::shell::session::SessionKitWindow;
        use crate::app::shell::session_layout::{SessionLayout, SessionPaneRef};
        let kit = kit("restore-windows");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        let saved = vec![
            SessionKitWindow { index: 0, rect: None, front: true, layout: SessionLayout::complete(None, &[SessionPaneRef::Tag(0)]) },
            SessionKitWindow { index: 1, rect: Some([900.0, 40.0, 700.0, 500.0]), front: true, layout: SessionLayout::complete(None, &[SessionPaneRef::Tag(1)]) },
        ];

        app.place_restored_kit_in_windows(kit_id, &saved);

        assert_eq!(app.windows.len(), 2);
        let second = app.windows.ids()[1];
        let opened = app.windows.get(second).unwrap();
        assert!(opened.shows(kit_id));
        assert_eq!(opened.open_at, Some(egui::pos2(900.0, 40.0)));
        assert_eq!(opened.open_size, Some(egui::vec2(700.0, 500.0)));

        let opened_keys = std::collections::HashMap::from([
            (SessionPaneRef::Tag(0), other.clone()),
            (SessionPaneRef::Tag(1), model.clone()),
        ]);
        let index = app.model.kit_index(kit_id).unwrap();
        app.lay_out_restored_windows(index, &saved, &opened_keys);

        assert_eq!(window_of(&app, &other), Some(app.windows.ids()[0]));
        assert_eq!(window_of(&app, &model), Some(second));
    }

    /// A kit moved to a window that did not show it takes its tab layout
    /// there whole; the window it left, with no kit left, closes.
    #[test]
    fn a_kit_moved_to_another_window_takes_its_tabs_and_empties_the_source() {
        let kit = kit("move-kit");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        let first = app.windows.active_id();
        let second = app.open_new_window();

        app.move_kit_to_window(kit_id, first, second);

        assert!(app.windows.get(first).is_none(), "the emptied window closed");
        assert!(app.windows.get(second).unwrap().shows(kit_id));
        assert_eq!(window_of(&app, &model), Some(second));
        assert_eq!(window_of(&app, &other), Some(second));
        assert_eq!(app.windows.active_id(), second);
        assert_eq!(app.model.kits[app.model.active].id, kit_id);
    }

    /// A kit moved to a window that already shows it joins its tabs there
    /// to the ones it has, and leaves the window it came from.
    #[test]
    fn a_kit_moved_to_a_window_showing_it_merges_its_tabs() {
        let kit = kit("merge-kit");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        let first = app.windows.active_id();
        app.move_tab_to_window(kit_id, &model, None);
        let second = app.windows.active_id();
        // Something else stays in the first window.
        let extra = app.add_kit();
        if let Some(open) = app.windows.get_mut(first) {
            crate::app::shell::kit_tiles::lay_out_kit(&mut open.kit_tree, extra, None);
        }

        app.move_kit_to_window(kit_id, first, second);

        assert!(!app.windows.get(first).unwrap().shows(kit_id), "the kit left the first window");
        assert_eq!(window_of(&app, &other), Some(second));
        assert_eq!(window_of(&app, &model), Some(second));
        let index = app.model.kit_index(kit_id).unwrap();
        assert_eq!(app.model.kits[index].open_tabs.len(), 2);
    }

    /// A window whose last kit closes goes with it; the only window stays.
    #[test]
    fn a_window_left_without_a_kit_closes() {
        let kit = kit("empty-window");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let kit_id = app.model.kits[app.model.active].id;
        let second = app.open_new_window();
        let empty = app.model.kits[app.model.active].id;
        assert_ne!(empty, kit_id);

        app.remove_kit(empty);
        app.sync_kit_tree();
        app.close_empty_windows();

        assert!(app.windows.get(second).is_none(), "the emptied window closed");
        assert_eq!(app.windows.len(), 1);
        // The only window, left with no kit, shows the welcome screen.
        let only = app.windows.active_id();
        let tile = app.windows.get(only).unwrap().kit_tree.tiles.iter().find_map(|(id, tile)|
            matches!(tile, egui_tiles::Tile::Pane(shown) if *shown == kit_id).then_some(*id)).unwrap();
        app.windows.get_mut(only).unwrap().kit_tree.remove_recursively(tile);
        app.close_empty_windows();
        assert_eq!(app.windows.len(), 1, "the only window stays");
        let shown: Vec<KitId> = app.windows.get(only).unwrap().kits().collect();
        assert_eq!(shown.len(), 1);
        let index = app.model.kit_index(shown[0]).unwrap();
        assert!(app.model.kits[index].is_empty_workspace(), "a new empty workspace: the welcome screen");
    }

    /// Moving a kit's last tab out of a window takes the kit out of it too;
    /// the window, left with no kit, then closes.
    #[test]
    fn moving_a_kits_last_tab_out_takes_the_kit_out_of_the_window() {
        let kit = kit("last-tab");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let model = kit.open(&mut app, MODEL);
        let kit_id = app.model.kits[app.model.active].id;
        let first = app.windows.active_id();
        let second = app.open_new_window();
        let empty = app.model.kits[app.model.active].id;

        app.move_tab_to_window(kit_id, &model, Some(second));

        assert!(!app.windows.get(first).unwrap().shows(kit_id), "no tab left there, so no kit");
        assert!(app.windows.get(second).unwrap().shows(kit_id) && app.windows.get(second).unwrap().shows(empty));
        app.close_empty_windows();
        assert!(app.windows.get(first).is_none(), "the emptied window closed");
    }

    /// Closing a kit's workspace tab in one window while another shows it
    /// closes it there only: its tabs there (asked about if unsaved), not the
    /// kit. In the last window showing it, the kit itself closes.
    #[test]
    fn closing_a_kit_in_one_window_keeps_it_in_another() {
        use crate::app::documents::SaveChangesPromptAction;
        let kit = kit("close-kit-in-window");
        let mut app = app();
        kit.install(&mut app);
        app.sync_kit_tree();
        let other = kit.open(&mut app, OTHER);
        let model = kit.open(&mut app, MODEL);
        edit_field(&mut app, &model, "disappear distance", "12.5");
        let kit_id = app.model.kits[app.model.active].id;
        let first = app.windows.active_id();
        app.move_tab_to_window(kit_id, &other, None);
        let second = app.windows.active_id();
        let ctx = egui::Context::default();

        app.apply_app_action(crate::app::shell::AppAction::CloseKitIn { kit: kit_id, window: first }, &ctx);
        assert_eq!(prompted(&app), vec![model.clone()], "its unsaved tab there is asked about");
        app.apply_save_changes_prompt_action(SaveChangesPromptAction::DontSave, &ctx);

        let index = app.model.kit_index(kit_id).expect("the kit stays open");
        assert!(!app.windows.get(first).unwrap().shows(kit_id));
        assert!(app.windows.get(second).unwrap().shows(kit_id));
        assert_eq!(app.model.kits[index].open_tabs, vec![other.clone()]);

        app.apply_app_action(crate::app::shell::AppAction::CloseKitIn { kit: kit_id, window: second }, &ctx);
        assert!(app.model.kit_index(kit_id).is_none(), "closed in the last window showing it, the kit closes");
    }

    /// The last window never closes this way: quitting is the app's.
    #[test]
    fn the_last_window_is_not_closed_as_a_window() {
        let mut app = app();
        let only = app.windows.active_id();
        app.close_window_now(only);
        assert_eq!(app.windows.len(), 1);
    }
}
