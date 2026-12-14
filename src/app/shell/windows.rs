//! Baboon's windows. Every window is a peer: a full workspace with its own
//! layout of kits, sharing the kits themselves (`Model::kits`) with the
//! others. A kit shows in any number of windows; a tag is open in one.
//!
//! See `todo/child-windows/PLAN.md` for the design.

use super::*;

/// A window, for as long as it is open. Never reused: a deferred action that
/// recorded a closed window's id finds nothing, where a positional index
/// would retarget whichever window slid into its slot (as [`KitId`]).
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(in crate::app) struct WindowId(pub(in crate::app) u64);

/// One window: where it draws and how its kits are laid out.
pub(in crate::app) struct AppWindow {
    pub(in crate::app) id: WindowId,
    /// The egui viewport the window draws into.
    pub(in crate::app) viewport: egui::ViewportId,
    /// Layout of the kits this window shows: which workspaces are visible and
    /// how they are split. References kits by [`KitId`]; `Model::kits` is the
    /// content store, so repairing the tree never creates or destroys a kit.
    pub(in crate::app) kit_tree: egui_tiles::Tree<KitId>,
}

impl AppWindow {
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
}

impl Windows {
    /// The first window, drawing in `viewport` with an empty layout. There is
    /// always at least one window while the app runs.
    pub(in crate::app) fn new(viewport: egui::ViewportId) -> Self {
        let mut windows = Self { list: Vec::new(), active: 0, next: 0 };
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
    /// The user asked to close a window other than the root's.
    ///
    /// Until the window's save prompt lands (PLAN 1g), a window holding a tag
    /// with unsaved edits stays open with a warning; any other closes: its
    /// tabs close, and each kit no other window shows closes with it.
    pub(in crate::app) fn request_window_close(&mut self, window: WindowId, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        let keys: Vec<(usize, String)> = self.window_tab_keys(window);
        if keys.iter().any(|(kit, key)| self.model.tag_has_discardable_changes(*kit, key)) {
            self.model.warning("Save or close this window's modified tags before closing it");
            return;
        }
        self.close_window_now(window);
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
