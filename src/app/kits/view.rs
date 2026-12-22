//! A kit's view state: what drawing the kit changes as it goes.
//!
//! The kit itself ([`Kit`], in the [`Model`]) is the content: its source, open
//! documents, selection and indices, which every draw reads. Its tab layout,
//! drafts, browser, preview caches, library tabs and panes are changed by the
//! draws that show them, so they live here, apart from the model, where a draw
//! can hold its kit's view mutably while it reads the model through a
//! [`Ctx`]. Commands and job handlers can change either.

use super::*;
use crate::app::kits::terminal::KitTerminal;
use crate::app::shell::WindowId;

/// One kit's view state. Made, replaced and dropped with its kit.
pub(in crate::app) struct KitView {
    /// Layout of this kit's open tags in each window that shows them: which
    /// panes exist, how they are split, and which is active in each tab group.
    /// The trees are authoritative — `open_tabs` is re-derived from them,
    /// never the other way round — so a split or a drag survives instead of
    /// being overwritten by a mirror. A tag is open in one window only.
    pub(in crate::app) tag_trees: TagTrees,
    /// Hide this workspace's navigation without discarding its browser state.
    pub(in crate::app) navigation_hidden: bool,
    /// In-progress text edits keyed by stable widget/edit identifiers. Drafts
    /// rather than bare strings so a value the user is still typing is not
    /// overwritten by the document underneath it.
    pub(in crate::app) edit_buffers: EditDrafts,
    /// Pending expand/collapse-all requests, keyed by tag. Raised from the tag
    /// tab's menu and consumed by the next draw of the pane that tab shows.
    pub(in crate::app) pending_expand: HashMap<String, PendingExpand>,
    /// Tracks, per tag, the panes that need their normal collapse defaults
    /// restored after Find's visual filter stops applying to them, and caches
    /// the filter the tag last applied.
    pub(in crate::app) find_filter_applied: HashMap<String, AppliedFindFilter>,
    /// How this kit's browser lists its tags: mode, order and filter, the
    /// docked folder browsers, and the modified, deletable and favourite sets
    /// it marks, each with what it was built from.
    pub(in crate::app) browser: KitBrowser,
    /// What the editor derives from this kit's documents and keeps between
    /// frames: bitmap and model previews, each shader grid with the tags it
    /// was built from, the string menus, and Campaign Evolved sound bindings.
    pub(in crate::app) caches: EditorCaches,
    /// The Bitmap Library tab's state: its search and its grid size. Its
    /// pictures are the app's (`Baboon::thumbnails`), not `bitmap_previews`,
    /// which holds full-resolution images.
    pub(in crate::app) bitmap_browser: ThumbnailLibrary<Bitmaps>,
    /// The Model Library tab's state, the same shape for the same reasons.
    pub(in crate::app) model_browser: ThumbnailLibrary<Models>,
    /// Read-only repository history and working-tree browser.
    pub(in crate::app) git_review: GitReviewState,
    /// Where this kit's terminal is: whether its panel is open and the
    /// directory its commands run in.
    pub(in crate::app) terminal: KitTerminal,
    /// CE-only nested surface. Chimp is not an editing kit and does not enter
    /// the top-level kit registry; it lives beside the Tags surface here.
    pub(in crate::app) surface: KitSurface,
    /// Halo 3 only: state of this kit's Blam! import pane ([`BLAM_KEY`] in
    /// `tag_trees`).
    pub(in crate::app) blam: BlamUiState,
    /// How the kit's Chimp surface is browsed and laid out.
    pub(in crate::app) chimp: ChimpView,
    /// Each tag pane's field row heights, by pane scope and tag key.
    pub(in crate::app) row_heights: HashMap<String, crate::app::editor::RowHeights>,
}

impl KitView {
    /// Forget the field row heights measured for `key`, in every pane scope.
    pub(in crate::app) fn forget_row_heights(&mut self, key: &str) {
        let suffix = format!("\u{1f}{key}");
        self.row_heights.retain(|pane, _| !pane.ends_with(&suffix));
    }

    /// The view a kit opens with: nothing laid out, drafted or cached, and
    /// its browser showing as `browser` says.
    pub(in crate::app) fn new(kit: KitId, browser: KitBrowser) -> Self {
        Self {
            tag_trees: TagTrees::new(kit),
            navigation_hidden: false,
            edit_buffers: EditDrafts::default(),
            pending_expand: HashMap::new(),
            find_filter_applied: HashMap::new(),
            browser,
            caches: EditorCaches::default(),
            bitmap_browser: ThumbnailLibrary::default(),
            model_browser: ThumbnailLibrary::default(),
            git_review: GitReviewState::default(),
            terminal: KitTerminal::default(),
            surface: KitSurface::Tags,
            blam: BlamUiState::default(),
            chimp: ChimpView::default(),
            row_heights: HashMap::new(),
        }
    }
}

/// Every open kit's view, keyed by its kit. Kept in step with the model's
/// kits by the places that add, replace and close one; indexing a kit with no
/// view is a bug there, and panics like indexing past the end of `kits`.
#[derive(Default)]
pub(in crate::app) struct KitViews {
    views: HashMap<KitId, KitView>,
}

impl KitViews {
    /// The views of a Baboon that has just started: its one empty kit's.
    pub(in crate::app) fn startup(view: KitView) -> Self {
        let mut views = Self::default();
        views.insert(KitId(0), view);
        views
    }

    /// Give `kit` this view, replacing any it had.
    pub(in crate::app) fn insert(&mut self, kit: KitId, view: KitView) {
        self.views.insert(kit, view);
    }

    pub(in crate::app) fn remove(&mut self, kit: KitId) -> Option<KitView> {
        self.views.remove(&kit)
    }

    /// Every kit's view, in no particular order.
    pub(in crate::app) fn all(&self) -> impl Iterator<Item = &KitView> {
        self.views.values()
    }

    /// Every kit's view, in no particular order.
    pub(in crate::app) fn all_mut(&mut self) -> impl Iterator<Item = &mut KitView> {
        self.views.values_mut()
    }
}

impl std::ops::Index<KitId> for KitViews {
    type Output = KitView;

    fn index(&self, kit: KitId) -> &KitView {
        self.views
            .get(&kit)
            .unwrap_or_else(|| panic!("{kit:?} has no view"))
    }
}

impl std::ops::IndexMut<KitId> for KitViews {
    fn index_mut(&mut self, kit: KitId) -> &mut KitView {
        self.views
            .get_mut(&kit)
            .unwrap_or_else(|| panic!("{kit:?} has no view"))
    }
}

impl KitView {
    /// A fresh view for a kit a test built by hand.
    #[cfg(test)]
    pub(in crate::app) fn for_test(kit: &Kit) -> Self {
        Self::new(kit.id, KitBrowser::default())
    }

    /// Tag keys currently laid out, in tab order. Derived from the tree, which
    /// owns the layout; the kit's `open_tabs` is this, re-derived.
    ///
    /// Walked from the root rather than read off the tile store, which is a
    /// hash map: its order is arbitrary, and the selection used to fall back
    /// to whichever tag came first in it.
    pub(in crate::app) fn tabs_from_tree(&self) -> Vec<String> {
        self.tab_keys().into_iter().cloned().collect()
    }

    /// Whether `open_tabs` is what [`Self::tabs_from_tree`] would give, asked
    /// without copying a key: the sync asks every frame for every kit whose
    /// tabs are drawn, and copied every open tab's key to find them unchanged.
    fn tabs_match(&self, open_tabs: &[String]) -> bool {
        let keys = self.tab_keys();
        keys.len() == open_tabs.len() && keys.iter().zip(open_tabs).all(|(key, open)| *key == open)
    }

    /// [`Self::tabs_from_tree`], borrowed from the tree.
    fn tab_keys(&self) -> Vec<&String> {
        let mut keys = Vec::new();
        // Window by window, in window order: a tag is open in one of them.
        for (_, tree) in self.tag_trees.iter() {
            let tiles = &tree.tiles;
            let first = keys.len();
            // Panes the walk reached, by tile: comparing tag keys, which share
            // long prefixes, was quadratic in the number of tabs, every frame.
            let mut reached = HashSet::new();
            let mut stack: Vec<egui_tiles::TileId> = tree.root().into_iter().collect();
            while let Some(id) = stack.pop() {
                match tiles.get(id) {
                    Some(egui_tiles::Tile::Pane(key)) => {
                        reached.insert(id);
                        keys.push(key);
                    }
                    Some(egui_tiles::Tile::Container(container)) => {
                        stack.extend(container.children_vec().into_iter().rev());
                    }
                    None => {}
                }
            }
            // A pane the root no longer reaches is still laid out until the tree
            // is simplified; keep it listed rather than dropping its document.
            for (id, tile) in tiles.iter() {
                if let egui_tiles::Tile::Pane(key) = tile
                    && !reached.contains(id)
                    && !keys[first..].contains(&key)
                {
                    keys.push(key);
                }
            }
        }
        keys
    }

    /// The panes on screen under `from` in `window`, in layout order: every
    /// pane of a split, and the tab in front of each tab group.
    fn shown_panes_under(&self, window: WindowId, from: egui_tiles::TileId) -> Vec<String> {
        let Some(tree) = self.tag_trees.get(window) else {
            return Vec::new();
        };
        let tiles = &tree.tiles;
        let mut keys = Vec::new();
        let mut stack = vec![from];
        while let Some(id) = stack.pop() {
            match tiles.get(id) {
                Some(egui_tiles::Tile::Pane(key)) => keys.push(key.clone()),
                Some(egui_tiles::Tile::Container(container)) => {
                    let children: Vec<_> = container.active_children(tiles).collect();
                    stack.extend(children.into_iter().rev());
                }
                None => {}
            }
        }
        keys
    }

    /// Whether `tile` in `window` is drawn: every container above it shows it.
    fn is_shown(&self, window: WindowId, tile: egui_tiles::TileId) -> bool {
        self.tag_trees.get(window).is_some_and(|tree| tree.active_tiles().contains(&tile))
    }

    /// The pane in front of `group` in `window`.
    fn front_of(&self, window: WindowId, group: egui_tiles::TileId) -> Option<String> {
        self.shown_panes_under(window, group).into_iter().next()
    }

    /// The current pane once `tile` is no longer in front: whatever is now
    /// shown in the nearest group above it that is on screen.
    /// `active` is the tree's `active_tiles()`, worked out once by the caller.
    fn pane_covering(&self, window: WindowId, tile: egui_tiles::TileId, active: &[egui_tiles::TileId]) -> Option<String> {
        let mut node = tile;
        while let Some(parent) = self.tag_trees.get(window).and_then(|tree| tree.tiles.parent_of(node)) {
            if active.contains(&parent) {
                return self.front_of(window, parent);
            }
            node = parent;
        }
        self.first_shown_pane(window)
    }

    /// The pane in front in `window`: the first tab on screen there.
    pub(in crate::app) fn front_pane(&self, window: WindowId) -> Option<String> {
        self.tag_trees.get(window).and_then(|tree| tree.root()).and_then(|root| self.front_of(window, root))
    }

    /// The current pane when there is no better place for it: the first tab
    /// on screen in `window`, or else in any window.
    fn first_shown_pane(&self, window: WindowId) -> Option<String> {
        let first_in = |window: WindowId| {
            self.tag_trees.get(window).and_then(|tree| tree.root()).and_then(|root| self.front_of(window, root))
        };
        first_in(window).or_else(|| self.tag_trees.iter().find_map(|(other, _)| first_in(other)))
    }

    /// Whether a tab for `key` is open and on screen: in a split, or the tab
    /// in front of its group.
    pub(in crate::app) fn shows_pane(&self, key: &str) -> bool {
        self.tile_for_key(key).is_some_and(|(window, tile)| self.is_shown(window, tile))
    }

    /// Whether a tab for `key` is open, shown or not.
    pub(in crate::app) fn has_pane(&self, key: &str) -> bool {
        self.tile_for_key(key).is_some()
    }

    /// The window and tile of `key`'s pane, wherever it is open.
    fn tile_for_key(&self, key: &str) -> Option<(WindowId, egui_tiles::TileId)> {
        self.tag_trees.tile_for_key(key)
    }
}

/// A kit and its view, borrowed together for what changes both: the tab
/// layout, which the view's tree owns and the kit's `open_tabs` and
/// `selected_key` follow, and forgetting a document along with everything
/// drawn or drafted for it.
pub(in crate::app) struct KitMut<'a> {
    pub(in crate::app) kit: &'a mut Kit,
    pub(in crate::app) view: &'a mut KitView,
}

impl Baboon {
    /// The kit at `index` with its view.
    pub(in crate::app) fn kit_and_view(&mut self, index: usize) -> KitMut<'_> {
        let kit = &mut self.model.kits[index];
        let view = &mut self.views[kit.id];
        // New tabs go to the active window when it shows the kit, else to the
        // first window that does.
        let home = if self.windows.active().shows(kit.id) {
            Some(self.windows.active_id())
        } else {
            self.windows.iter().find(|window| window.shows(kit.id)).map(|window| window.id)
        };
        if let Some(home) = home {
            view.tag_trees.set_home(home);
            view.browser.set_home(home);
        }
        KitMut::new(kit, view)
    }
}

impl<'a> KitMut<'a> {
    pub(in crate::app) fn new(kit: &'a mut Kit, view: &'a mut KitView) -> Self {
        Self { kit, view }
    }
    /// Forget everything this kit holds for one open document: the parsed tag,
    /// an in-flight load, its previews, Find filter, edit drafts and, for a
    /// folder pane, its browser state.
    ///
    /// This used to be written out in four places (closing a tab, closing all,
    /// closing all but one, deleting a tag), each clearing a different subset:
    /// only the delete path dropped the model preview, whose geometry and
    /// textures therefore outlived every closed tab.
    pub(in crate::app) fn drop_document(&mut self, key: &str) {
        // What `key` held goes with it, unless something else still holds it
        // or it has a tab of its own. Worked as a queue: a held document can
        // hold documents too.
        let mut dropping = vec![key.to_owned()];
        while let Some(key) = dropping.pop() {
            self.kit.held_documents.remove(&key);
            for holders in self.kit.held_documents.values_mut() {
                holders.remove(&key);
            }
            let released: Vec<String> = self
                .kit
                .held_documents
                .iter()
                .filter(|(_, holders)| holders.is_empty())
                .map(|(held, _)| held.clone())
                .collect();
            for held in released {
                self.kit.held_documents.remove(&held);
                if !self.kit.open_tabs.iter().any(|tab| tab == &held) {
                    dropping.push(held);
                }
            }
            self.forget_document(&key);
        }
    }

    /// Everything [`Self::drop_document`] forgets for one key, and what a
    /// discard of the key's edits forgets: the document, the read in flight,
    /// the banner about its file and everything drawn from it.
    pub(in crate::app) fn forget_document(&mut self, key: &str) {
        // A restored project's undo history, and an Expand/Collapse all,
        // queued for a tab whose read had not finished: closed first, they
        // would reach the same tag opened later from disk, whose bytes the
        // project's history need no longer match.
        self.kit.restore.pending_history.remove(key);
        self.kit.restore.pending_history_identity.remove(key);
        self.view.pending_expand.remove(key);
        if let Some(document) = self.kit.parsed_tags.remove(key) {
            // The tag and its undo steps can be hundreds of megabytes in small
            // pieces.
            let bytes = document.disk().map_or(0, |file| usize::try_from(file.size()).unwrap_or(usize::MAX));
            drop_off_thread(document, bytes);
        }
        self.kit.loading_tags.remove(key);
        self.kit.disk.forget(key);
        self.view.caches.bitmap_previews.remove(key);
        self.view.caches.model_previews.remove(key);
        self.view.caches.objectives.remove(key);
        self.view.caches.shader_models.remove(key);
        self.view.caches.grids.remove(key);
        self.view.find_filter_applied.remove(key);
        self.view.edit_buffers.forget_tag(key);
        self.view.forget_row_heights(key);
        self.view.browser.folder_browsers.remove(key);
    }

    /// [`Self::forget_document`] for every tag, and every draft. The tabs stay
    /// open, to load again, and folder panes are left as they are.
    pub(in crate::app) fn forget_all_documents(&mut self) {
        for key in self.keys_of_documents() {
            self.forget_document(&key);
        }
        self.view.edit_buffers.clear();
    }

    /// Every tag there is a document of, a read in flight or anything drawn.
    fn keys_of_documents(&self) -> HashSet<String> {
        let caches = &self.view.caches;
        self.kit
            .parsed_tags
            .keys()
            .chain(self.kit.loading_tags.iter())
            .chain(caches.bitmap_previews.keys())
            .chain(caches.model_previews.keys())
            .chain(caches.grids.keys())
            .chain(self.view.find_filter_applied.keys())
            .cloned()
            .collect()
    }

    /// Stop holding the documents `holder` holds that have no unsaved edits,
    /// dropping each that nothing else holds and no tab shows. Dirty ones
    /// stay held: they are the user's work, and asked about when `holder`
    /// closes. `keep` stays held whatever it holds.
    pub(in crate::app) fn release_clean_documents_held_by(&mut self, holder: &str, keep: &[&str]) {
        let released: Vec<String> = self
            .kit
            .held_documents
            .iter()
            .filter(|(key, holders)| holders.contains(holder) && !keep.contains(&key.as_str()))
            .filter(|(key, _)| !self.kit.parsed_tags.get(key.as_str()).is_some_and(|doc| doc.dirty.is_set()))
            .map(|(key, _)| key.clone())
            .collect();
        for key in released {
            let Some(holders) = self.kit.held_documents.get_mut(&key) else { continue };
            holders.remove(holder);
            if holders.is_empty() {
                self.kit.held_documents.remove(&key);
                if !self.kit.open_tabs.contains(&key) {
                    self.drop_document(&key);
                }
            }
        }
    }

    /// [`Self::drop_document`] for every document, and every draft.
    pub(in crate::app) fn drop_all_documents(&mut self) {
        let mut keys = self.keys_of_documents();
        keys.extend(self.view.browser.folder_browsers.keys().cloned());
        for key in &keys {
            self.drop_document(key);
        }
        // Drafts are keyed "<tag>|<field>", including ones for tags that were
        // never loaded, so they all go rather than only those of dropped keys.
        self.view.edit_buffers.clear();
    }

    /// Rewrite every open tag key through `map`, after a move or rename has
    /// changed the keys underneath them.
    ///
    /// The tree is where this has to land: `open_tabs` is re-derived from it
    /// every frame, so remapping only the list is overwritten immediately and
    /// the panes keep pointing at keys their source no longer has.
    pub(in crate::app) fn remap_tag_keys(&mut self, map: &HashMap<String, String>) {
        self.view.browser.remap_tag_selection(|key| map.get(key).cloned());
        for (_, tree) in self.view.tag_trees.iter_mut() {
            for (_, tile) in tree.tiles.iter_mut() {
                if let egui_tiles::Tile::Pane(key) = tile
                    && let Some(new_key) = map.get(key)
                {
                    *key = new_key.clone();
                }
            }
        }
        if let Some(selected) = self.kit.selected_key.as_ref()
            && let Some(new_key) = map.get(selected)
        {
            self.kit.selected_key = Some(new_key.clone());
        }
        self.sync_open_tabs();
    }

    /// Re-derive `open_tabs` from the tree. Called after anything that can
    /// change the layout: a frame of `tree.ui`, an open, or a close.
    /// Returns whether the open tabs or the selection changed.
    ///
    /// The selection is what Save, Undo, Ctrl+W and Find's "Current tag" act
    /// on, so it is kept on a tab the user can see. A selected tab that is
    /// covered — by a click on another tab, a drag, or a tab opened in front
    /// of it — hands the selection to whatever covers it.
    pub(in crate::app) fn sync_open_tabs(&mut self) -> bool {
        self.sync_open_tabs_after_close(None)
    }

    /// [`Self::sync_open_tabs`], after closing a pane that was in `closed_from`:
    /// a closed selection moves to the tab that group now shows, which is the
    /// one the user is looking at.
    ///
    /// The rule follows the current pane, folder panes included, so closing
    /// a folder pane hands on to the tab shown in its place as closing a tag
    /// does. A selection set directly (a rename, a new tag) becomes the
    /// current pane; one cleared directly clears it.
    fn sync_open_tabs_after_close(&mut self, closed_from: Option<(WindowId, egui_tiles::TileId)>) -> bool {
        let mut changed = !self.view.tabs_match(&self.kit.open_tabs);
        if changed {
            self.kit.open_tabs = self.view.tabs_from_tree();
        }
        if self.kit.open_tabs.is_empty() {
            if self.view.navigation_hidden {
                self.view.navigation_hidden = false;
                changed = true;
            }
            // Removing the last pane can leave an empty tab/split container.
            // Clear it now so menus and layout agree immediately that no tabs remain.
            if !self.view.tag_trees.is_empty() {
                self.view.tag_trees.clear_all();
                changed = true;
            }
        }
        match (&self.kit.selected_key, &self.kit.current_pane) {
            (Some(selected), current) if current.as_ref() != Some(selected) => {
                self.kit.current_pane = Some(selected.clone());
            }
            (None, Some(current)) if !is_folder_pane_key(current) => self.kit.current_pane = None,
            _ => {}
        }
        if let Some(current) = self.kit.current_pane.as_deref() {
            // The window the current pane is in, or the one it closed from.
            let home = self.view.tag_trees.home();
            let window = self.view.tile_for_key(current).map(|(window, _)| window)
                .or(closed_from.map(|(window, _)| window))
                .unwrap_or(home);
            // Built once here rather than once per question asked of it.
            let active = self.view.tag_trees.get(window).map(egui_tiles::Tree::active_tiles).unwrap_or_default();
            let next = match self.view.tile_for_key(current) {
                Some((_, tile)) if active.contains(&tile) => Some(current.to_owned()),
                Some((window, tile)) => self.view.pane_covering(window, tile, &active),
                None => match closed_from {
                    Some((window, group)) if active.contains(&group) => self.view.front_of(window, group),
                    _ => self.view.first_shown_pane(window),
                },
            };
            if next != self.kit.current_pane {
                self.kit.current_pane = next;
                changed = true;
            }
        }
        let selected = self.kit.current_pane.clone().filter(|key| !is_folder_pane_key(key));
        if selected != self.kit.selected_key {
            self.kit.selected_key = selected;
            changed = true;
        }
        changed
    }

    /// Make `key`'s pane the current one, as a tab click does.
    pub(in crate::app) fn focus_pane(&mut self, key: String) {
        self.kit.selected_key = (!is_folder_pane_key(&key)).then(|| key.clone());
        self.kit.current_pane = Some(key);
    }

    /// Open `key` in the current pane's tab group, or focus its existing tab,
    /// in whichever window it is open. A new tab goes to the home window: in
    /// the current pane's group when that is there and on screen, else beside
    /// the first tab shown there.
    pub(in crate::app) fn open_tag_pane(&mut self, key: &str) {
        if let Some((window, tile_id)) = self.view.tile_for_key(key) {
            self.view.tag_trees.entry(window).make_active(|id, _| id == tile_id);
            if window != self.view.tag_trees.home() {
                self.view.tag_trees.request_raise(window);
            }
        } else {
            let home = self.view.tag_trees.home();
            let target = self.kit.current_pane.as_deref()
                .and_then(|key| self.view.tile_for_key(key))
                .filter(|&(window, tile)| window == home && self.view.is_shown(window, tile))
                .map(|(_, tile)| tile)
                .or_else(|| {
                    let first = self.view.tag_trees.get(home).and_then(|tree| tree.root())
                        .and_then(|root| self.view.front_of(home, root))?;
                    self.view.tile_for_key(&first).map(|(_, tile)| tile)
                });
            let tree = self.view.tag_trees.entry(home);
            let tile_id = tree.tiles.insert_pane(key.to_owned());
            match target {
                Some(target) => {
                    let parent = tree.tiles.parent_of(target);
                    if let Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) =
                        parent.and_then(|parent| tree.tiles.get_mut(parent))
                    {
                        tabs.children.push(tile_id);
                    } else {
                        // A bare pane in a split needs a tab group in that same
                        // position; adding to the split would create another pane.
                        let tabs = tree.tiles.insert_tab_tile(vec![target, tile_id]);
                        if let Some(egui_tiles::Tile::Container(container)) =
                            parent.and_then(|parent| tree.tiles.get_mut(parent))
                        {
                            let _ = container.replace_child(target, tabs);
                        } else {
                            tree.root = Some(tabs);
                        }
                    }
                }
                None => tree.root = Some(tile_id),
            }
            tree.make_active(|id, _| id == tile_id);
        }
        // A folder pane in front selects no tag, the same as clicking it.
        self.focus_pane(key.to_owned());
        self.sync_open_tabs();
    }

    /// Open `key` as a pane split beside the existing layout, rather than as
    /// another tab in the same group. This is what alt-click does — the
    /// successor to tearing a tag out into its own window.
    pub(in crate::app) fn open_tag_pane_beside(&mut self, key: &str) {
        if self.view.tile_for_key(key).is_some() {
            self.open_tag_pane(key);
            return;
        }
        let tree = self.view.tag_trees.home_tree_mut();
        let tile_id = tree.tiles.insert_pane(key.to_owned());
        match tree.root() {
            Some(root) => {
                let split = tree.tiles.insert_horizontal_tile(vec![root, tile_id]);
                tree.root = Some(split);
            }
            None => tree.root = Some(tile_id),
        }
        self.focus_pane(key.to_owned());
        self.sync_open_tabs();
    }

    /// Move `key`'s pane to `window`'s layout of the kit, in front, keeping
    /// its document (and any unsaved edits): taken out of the window it is in,
    /// whose selection moves on as a close's does, and opened in `window` as
    /// [`Self::open_tag_pane`] opens a tag there. `window` becomes the kit's
    /// home.
    pub(in crate::app) fn move_tag_pane(&mut self, key: &str, window: WindowId) {
        if let Some((from, tile_id)) = self.view.tile_for_key(key)
            && from != window
        {
            let tree = self.view.tag_trees.entry(from);
            crate::app::shell::tab_selection::with_tab_neighbour_selection(tree,
                |tree| { tree.remove_recursively(tile_id); });
        }
        self.view.tag_trees.set_home(window);
        self.view.browser.set_home(window);
        self.open_tag_pane(key);
    }

    /// Remove `key`'s pane from the layout.
    pub(in crate::app) fn close_tag_pane(&mut self, key: &str) {
        let mut closed_from = None;
        if let Some((window, tile_id)) = self.view.tile_for_key(key) {
            let tree = self.view.tag_trees.entry(window);
            closed_from = tree.tiles.parent_of(tile_id).map(|group| (window, group));
            crate::app::shell::tab_selection::with_tab_neighbour_selection(tree,
                |tree| { tree.remove_recursively(tile_id); });
        }
        self.view.browser.folder_browsers.remove(key);
        self.sync_open_tabs_after_close(closed_from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::browser::{BrowserMode, BrowserSort, folder_pane_key};

    fn empty_source() -> LoadedSourceData {
        LoadedSourceData {
            label: "test".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::LooseFolder {
                root: PathBuf::from("/nonexistent-baboon-view-test"),
                game: None,
                definitions_root: PathBuf::new(),
            }, Vec::new())
        }
    }

    /// Every open kit has a view and every view belongs to an open kit.
    fn assert_in_step(app: &Baboon) {
        for kit in &app.model.kits {
            assert!(app.views.views.contains_key(&kit.id), "{:?} has no view", kit.id);
        }
        assert_eq!(app.views.views.len(), app.model.kits.len(), "a closed kit kept its view");
    }

    #[test]
    fn adding_and_closing_kits_keeps_their_views_in_step() {
        let mut app = Baboon::for_test();
        assert_in_step(&app);
        let first = app.model.kits[0].id;
        let second = app.add_kit();
        assert_in_step(&app);
        app.remove_kit(first);
        assert_in_step(&app);
        assert!(!app.views.views.contains_key(&first));
        // Closing the last kit leaves a fresh empty one, with its own view.
        app.remove_kit(second);
        assert_in_step(&app);
        assert_ne!(app.model.kits[0].id, second);
    }

    /// A new kit's browser opens in the view the prefs say, as before the split.
    #[test]
    fn a_new_kit_opens_its_browser_as_the_prefs_say() {
        let mut app = Baboon::for_test();
        app.model.prefs.browser_mode = BrowserMode::Groups;
        app.model.prefs.browser_sort = BrowserSort::Type;
        let id = app.add_kit();
        assert_eq!(app.views[id].browser.home_view().mode, BrowserMode::Groups);
        assert_eq!(app.views[id].browser.home_view().sort, BrowserSort::Type);
    }

    /// Closing the focused kit keeps the browser view it was left in: the
    /// workspace that replaces it, and the prefs written after, use that view
    /// rather than the one the app started with.
    #[test]
    fn closing_the_focused_kit_keeps_its_browser_view_for_the_next() {
        let mut app = Baboon::for_test();
        app.model.prefs.browser_mode = BrowserMode::Groups;
        app.model.prefs.browser_sort = BrowserSort::Natural;
        let first = app.model.kits[0].id;
        app.views[first].browser.home_view_mut().mode = BrowserMode::Folders;
        app.views[first].browser.home_view_mut().sort = BrowserSort::Type;
        app.remove_kit(first);
        let fresh = app.model.kits[0].id;
        assert_eq!(app.views[fresh].browser.home_view().mode, BrowserMode::Folders);
        assert_eq!(app.views[fresh].browser.home_view().sort, BrowserSort::Type);
        assert_eq!(app.current_prefs().browser_mode, BrowserMode::Folders);
        // A kit closed in the background leaves the focused one's choice.
        let second = app.add_kit();
        app.views[second].browser.home_view_mut().mode = BrowserMode::Groups;
        app.focus_kit(app.model.kit_index(fresh).unwrap());
        app.remove_kit(second);
        assert_eq!(app.model.prefs.browser_mode, BrowserMode::Folders);
    }

    /// Loading a source into a kit starts its view over but keeps how its browser
    /// lists tags, which belongs to the workspace rather than the source.
    #[test]
    fn a_reload_starts_the_view_over_but_keeps_the_browser_mode() {
        let mut app = Baboon::for_test();
        let id = app.model.kits[0].id;
        app.views[id].browser.home_view_mut().mode = BrowserMode::Groups;
        app.views[id].browser.home_view_mut().filter = "warthog".to_owned();
        app.views[id].pending_expand.insert("tag".to_owned(), PendingExpand { open: true, pane: "pane".to_owned() });
        app.install_loaded_source(empty_source());
        assert_in_step(&app);
        assert_eq!(app.views[id].browser.home_view().mode, BrowserMode::Groups);
        assert!(app.views[id].browser.home_view().filter.is_empty());
        assert!(app.views[id].pending_expand.is_empty());
    }

    /// Closing a tab before its read finished forgets the undo history a
    /// restored project staged for it, and any queued expand, so the same
    /// tag opened again later does not pick them up.
    #[test]
    fn closing_a_still_loading_tab_forgets_what_was_staged_for_it() {
        let mut app = Baboon::for_test();
        let id = app.model.kits[0].id;
        let (closed, kept) = ("file:/tags/a.weapon", "file:/tags/b.weapon");
        for key in [closed, kept] {
            app.model.kits[0]
                .restore
                .pending_history
                .insert(key.to_owned(), crate::app::mods::TagHistory::default());
            app.model.kits[0]
                .restore
                .pending_history_identity
                .insert(key.to_owned(), key.to_owned());
            app.views[id].pending_expand.insert(key.to_owned(), PendingExpand { open: true, pane: "pane".to_owned() });
        }
        app.kit_and_view(0).drop_document(closed);
        let kit = &app.model.kits[0];
        assert!(!kit.restore.pending_history.contains_key(closed));
        assert!(!kit.restore.pending_history_identity.contains_key(closed));
        assert!(!app.views[id].pending_expand.contains_key(closed));
        assert!(kit.restore.pending_history.contains_key(kept));
        assert!(app.views[id].pending_expand.contains_key(kept));
    }

    // The selection is what Save, Undo and Ctrl+W act on. It has to stay on a
    // tab the user can see, whatever changed the layout under it.

    fn tag(n: usize) -> String {
        format!("file:/tags/objects/t{n:02}.weapon")
    }

    /// The tags on screen, read off the tree the way it draws.
    fn shown(view: &KitView) -> Vec<String> {
        view.tag_trees.home_tree().and_then(|tree| tree.root()).map(|root| view.shown_panes_under(view.tag_trees.home(), root)).unwrap_or_default()
    }

    /// The per-frame sync finds the tabs unchanged without copying them,
    /// and still takes a new order or a new tab.
    #[test]
    fn the_tab_sync_compares_the_tree_with_the_open_tabs_in_place() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane_beside(&tag(1));
        assert!(both.view.tabs_match(&both.kit.open_tabs));
        assert_eq!(both.kit.open_tabs, both.view.tabs_from_tree());
        assert!(!both.sync_open_tabs(), "nothing changed");
        assert!(!both.view.tabs_match(&[tag(1), tag(0)]), "the order counts");
        assert!(!both.view.tabs_match(&[tag(0)]));
        both.kit.open_tabs.clear();
        assert!(both.sync_open_tabs());
        assert_eq!(both.kit.open_tabs, both.view.tabs_from_tree());
    }

    #[test]
    fn opening_tags_in_a_split_adds_tabs_to_the_last_focused_pane() {
        for focused in [0, 1] {
            let mut kit = Kit::empty(KitId(0), Default::default());
            let mut view = KitView::for_test(&kit);
            let mut both = KitMut::new(&mut kit, &mut view);
            both.open_tag_pane(&tag(0));
            both.open_tag_pane_beside(&tag(1));
            both.focus_pane(tag(focused));
            for next in [2, 3] {
                both.open_tag_pane(&tag(next));
                let expected = if focused == 0 { vec![tag(next), tag(1)] } else { vec![tag(0), tag(next)] };
                assert_eq!(shown(both.view), expected, "opening a tag must keep two visible panes");
                let opened = both.view.tile_for_key(&tag(next)).unwrap().1;
                let original = both.view.tile_for_key(&tag(focused)).unwrap().1;
                assert_eq!(both.view.tag_trees.home_tree().unwrap().tiles.parent_of(opened), both.view.tag_trees.home_tree().unwrap().tiles.parent_of(original));
                assert_eq!(both.kit.current_pane, Some(tag(next)));
            }
        }
    }

    #[test]
    fn opening_tags_preserves_nested_splits_and_existing_tab_groups() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&tag(1));
        both.open_tag_pane_beside(&tag(2));
        both.open_tag_pane_beside(&tag(3));
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&tag(4));
        assert_eq!(shown(both.view), vec![tag(4), tag(2), tag(3)]);
        let original = both.view.tile_for_key(&tag(0)).unwrap().1;
        let opened = both.view.tile_for_key(&tag(4)).unwrap().1;
        assert_eq!(both.view.tag_trees.home_tree().unwrap().tiles.parent_of(original), both.view.tag_trees.home_tree().unwrap().tiles.parent_of(opened));
        // Reopening an existing tag focuses its original pane without moving it.
        both.open_tag_pane(&tag(2));
        both.open_tag_pane(&tag(5));
        assert_eq!(shown(both.view), vec![tag(4), tag(5), tag(3)]);
        assert_eq!(both.kit.open_tabs.len(), 6);
    }

    #[test]
    fn opening_after_closing_the_current_split_uses_the_remaining_pane() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane_beside(&tag(1));
        both.close_tag_pane(&tag(1));
        both.open_tag_pane(&tag(2));
        assert_eq!(shown(both.view), vec![tag(2)]);
        assert_eq!(both.kit.open_tabs, vec![tag(0), tag(2)]);
    }

    #[test]
    fn open_tabs_follow_tab_order() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        for n in 0..12 {
            both.open_tag_pane(&tag(n));
        }
        assert_eq!(kit.open_tabs, (0..12).map(tag).collect::<Vec<_>>());
    }

    #[test]
    fn closing_the_selected_tab_selects_the_tab_shown_in_its_place() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        for n in 0..12 {
            both.open_tag_pane(&tag(n));
        }
        both.open_tag_pane(&tag(7));
        both.close_tag_pane(&tag(7));
        assert_eq!(shown(both.view), vec![tag(6)], "the group selects the tab immediately to the left");
        assert_eq!(both.kit.selected_key, Some(tag(6)), "and the selection with it");
    }

    #[test]
    fn closing_tabs_prefers_the_left_neighbour_and_preserves_inactive_selections() {
        for closing in [0usize, 1, 3, 4] {
            for active_close in [false, true] {
                let mut kit = Kit::empty(KitId(0), Default::default());
                let mut view = KitView::for_test(&kit);
                let mut both = KitMut::new(&mut kit, &mut view);
                for n in 0..5 { both.open_tag_pane(&tag(n)); }
                both.open_tag_pane_beside(&tag(5));
                let active = if active_close { closing } else { (closing + 2) % 5 };
                both.open_tag_pane(&tag(active));
                both.close_tag_pane(&tag(closing));
                let expected = if !active_close { active } else if closing == 0 { 1 } else { closing - 1 };
                assert_eq!(shown(both.view), vec![tag(expected), tag(5)]);
                assert_eq!(both.kit.current_pane, Some(tag(expected)));
                assert_eq!(both.kit.selected_key, Some(tag(expected)));
            }
        }
    }

    #[test]
    fn a_covered_tab_hands_the_selection_to_the_one_in_front() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&tag(1));
        // What a drag or a hover over the tab bar does: the tree brings another
        // tab forward with no click to focus it.
        let front = both.view.tile_for_key(&tag(0)).unwrap().1;
        both.view.tag_trees.home_tree_mut().make_active(|id, _| id == front);
        both.sync_open_tabs();
        assert_eq!(both.kit.selected_key, Some(tag(0)));
    }

    #[test]
    fn a_folder_pane_in_front_selects_no_tag() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&folder_pane_key(Path::new("objects")));
        assert_eq!(both.kit.selected_key, None, "not the tag behind it");
        both.open_tag_pane(&tag(0));
        assert_eq!(both.kit.selected_key, Some(tag(0)));
    }

    /// The current pane follows a folder pane as it does a tag: the browser
    /// highlights the folder in front, and closing it hands on to the tab
    /// shown in its place. It used to leave nothing selected, the folder
    /// pane having cleared the selection that the hand-on followed.
    #[test]
    fn closing_a_folder_pane_in_front_hands_on_to_the_tab_behind_it() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        let folder = folder_pane_key(Path::new("objects"));
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&folder);
        assert_eq!(both.kit.current_pane, Some(folder.clone()));
        both.close_tag_pane(&folder);
        assert_eq!(both.kit.current_pane, Some(tag(0)));
        assert_eq!(both.kit.selected_key, Some(tag(0)));
        both.close_tag_pane(&tag(0));
        assert_eq!((both.kit.current_pane.clone(), both.kit.selected_key.clone()), (None, None));
    }

    /// A selection set directly on a shown tab, as a rename or a new tag sets
    /// it, becomes the current pane rather than being overruled by the old one.
    #[test]
    fn a_selection_set_directly_becomes_the_current_pane() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane_beside(&tag(1));
        assert_eq!(both.kit.current_pane, Some(tag(1)));
        both.kit.selected_key = Some(tag(0));
        both.sync_open_tabs();
        assert_eq!(both.kit.current_pane, Some(tag(0)));
    }

    #[test]
    fn a_selection_in_one_half_of_a_split_survives_the_other_half_changing() {
        let mut kit = Kit::empty(KitId(0), Default::default());
        let mut view = KitView::for_test(&kit);
        let mut both = KitMut::new(&mut kit, &mut view);
        both.open_tag_pane(&tag(0));
        both.open_tag_pane(&tag(1));
        both.open_tag_pane_beside(&tag(2));
        both.open_tag_pane(&tag(1));
        assert_eq!(shown(both.view), vec![tag(1), tag(2)]);
        assert_eq!(both.kit.selected_key, Some(tag(1)));
        // The other half's tab group changes; the selected tag is still shown.
        let other = both.view.tile_for_key(&tag(2)).unwrap().1;
        both.view.tag_trees.home_tree_mut().make_active(|id, _| id == other);
        both.sync_open_tabs();
        assert_eq!(both.kit.selected_key, Some(tag(1)));
    }
}
