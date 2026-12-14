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
}
