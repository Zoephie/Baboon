//! A kit's tag tabs, laid out per window.
//!
//! A kit can show in several windows, each with its own arrangement of the
//! kit's tags; a tag is open in only one of them. Each window that has had
//! the kit's tabs keeps a tree here. The trees are authoritative, as the one
//! tree was: the kit's `open_tabs` is re-derived from all of them.

use std::collections::BTreeMap;

use crate::app::kits::KitId;
use crate::app::shell::WindowId;

/// One kit's tag layouts, by window, and the window its new tabs open in.
pub(in crate::app) struct TagTrees {
    kit: KitId,
    /// Where a tag opened without a window of its own goes (from the browser,
    /// a jump, a restore): the window the kit was last acted on in. Set by
    /// [`crate::app::Baboon::kit_and_view`] from the window list.
    home: WindowId,
    trees: BTreeMap<WindowId, egui_tiles::Tree<String>>,
    /// A window to bring to the front once the frame's commands are applied:
    /// one a tag was focused in that is not the home window (a jump to a tag
    /// open elsewhere).
    pub(in crate::app) raise: Option<WindowId>,
}

impl TagTrees {
    pub(in crate::app) fn new(kit: KitId) -> Self {
        Self { kit, home: WindowId(0), trees: BTreeMap::new(), raise: None }
    }

    /// Ask for `window` to come to the front.
    pub(in crate::app) fn request_raise(&mut self, window: WindowId) {
        self.raise = Some(window);
    }

    /// The window asked to come to the front, taken.
    pub(in crate::app) fn take_raise(&mut self) -> Option<WindowId> {
        self.raise.take()
    }

    /// The window new tabs open in.
    pub(in crate::app) fn home(&self) -> WindowId {
        self.home
    }

    pub(in crate::app) fn set_home(&mut self, window: WindowId) {
        self.home = window;
    }

    /// The layout in `window`, if the kit has had tabs there.
    pub(in crate::app) fn get(&self, window: WindowId) -> Option<&egui_tiles::Tree<String>> {
        self.trees.get(&window)
    }

    /// The layout in `window`, made empty if the kit has none there yet.
    pub(in crate::app) fn entry(&mut self, window: WindowId) -> &mut egui_tiles::Tree<String> {
        let kit = self.kit;
        self.trees.entry(window).or_insert_with(|| egui_tiles::Tree::empty(tag_tree_id(kit, window)))
    }

    /// The layout in the home window, if any.
    pub(in crate::app) fn home_tree(&self) -> Option<&egui_tiles::Tree<String>> {
        self.get(self.home)
    }

    /// The layout in the home window, made empty if there is none yet.
    pub(in crate::app) fn home_tree_mut(&mut self) -> &mut egui_tiles::Tree<String> {
        self.entry(self.home)
    }

    /// Put `tree` in as the layout in `window`, returning the one it replaces.
    pub(in crate::app) fn replace(&mut self, window: WindowId, tree: egui_tiles::Tree<String>) -> Option<egui_tiles::Tree<String>> {
        self.trees.insert(window, tree)
    }

    /// Forget the layout in `window` (the window closed, or the kit left it).
    pub(in crate::app) fn remove(&mut self, window: WindowId) -> Option<egui_tiles::Tree<String>> {
        self.trees.remove(&window)
    }

    /// Empty the layout in `window`, keeping its id.
    pub(in crate::app) fn clear(&mut self, window: WindowId) {
        if let Some(tree) = self.trees.get_mut(&window)
            && !tree.is_empty()
        {
            *tree = egui_tiles::Tree::empty(tag_tree_id(self.kit, window));
        }
    }

    /// Empty every window's layout.
    pub(in crate::app) fn clear_all(&mut self) {
        let windows: Vec<WindowId> = self.trees.keys().copied().collect();
        for window in windows {
            self.clear(window);
        }
    }

    /// Every layout, by window, in window order.
    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = (WindowId, &egui_tiles::Tree<String>)> {
        self.trees.iter().map(|(window, tree)| (*window, tree))
    }

    pub(in crate::app) fn iter_mut(&mut self) -> impl Iterator<Item = (WindowId, &mut egui_tiles::Tree<String>)> {
        self.trees.iter_mut().map(|(window, tree)| (*window, tree))
    }

    /// Whether no window has a tab of this kit laid out.
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.trees.values().all(egui_tiles::Tree::is_empty)
    }

    /// The window and tile of `key`'s pane, wherever it is open.
    pub(in crate::app) fn tile_for_key(&self, key: &str) -> Option<(WindowId, egui_tiles::TileId)> {
        self.trees.iter().find_map(|(window, tree)| {
            tree.tiles.iter().find_map(|(id, tile)| match tile {
                egui_tiles::Tile::Pane(pane) if pane == key => Some((*window, *id)),
                _ => None,
            })
        })
    }
}

/// The egui id of a kit's tag layout in one window: distinct per window, so
/// two windows' tab bars of the same kit keep apart state.
pub(in crate::app) fn tag_tree_id(kit: KitId, window: WindowId) -> egui::Id {
    egui::Id::unique(("kit_tag_tree", kit.0, window.0))
}
