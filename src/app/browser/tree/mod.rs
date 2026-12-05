//! Browser tree, list, context-menu, and entry presentation.
//! It owns tag-browser filtering and presentation; source discovery, document loading, and edit application belong elsewhere.

use super::*;

mod collect;
mod folder_menu;
mod menu_widgets;
mod sections;
mod tag_menu;
#[cfg(test)]
mod tests;

pub(in crate::app) use self::{collect::*, folder_menu::*, menu_widgets::*, sections::*, tag_menu::*};

pub(in crate::app) fn browser_open_requested(
    response: &egui::Response,
    double_click_to_open: bool,
) -> bool {
    if !plain_click(response) { return false; }
    if double_click_to_open {
        response.double_clicked()
    } else {
        response.clicked()
    }
}

/// Whether a click on a browser row carries none of the modifiers that make
/// it a select-only click (Ctrl, Cmd, Shift). Folder and group headers open
/// and toggle only on a plain click, as tag rows open.
pub(in crate::app) fn plain_click(response: &egui::Response) -> bool {
    !response.ctx.input(|input| input.modifiers.ctrl || input.modifiers.command || input.modifiers.shift)
}

/// Shortcut rows launch tools rather than selecting tags, so Ctrl does not
/// reserve their click for browser selection.
pub(super) fn browser_shortcut_open_requested(response: &egui::Response, double_click_to_open: bool) -> bool {
    if double_click_to_open { response.double_clicked() } else { response.clicked() }
}

pub(in crate::app) const CONTEXT_MENU_WIDTH: f32 = 340.0;

/// A pending "reveal in tree" request threaded through the tree draw: it force-
/// opens the folder nodes along `remaining` (ancestor labels not yet descended)
/// and scrolls the matching leaf into view: the tag keyed `key`, or, for a
/// `folder` reveal, the folder labelled `key`, which is shown but not opened.
/// One-shot — cleared by the caller after the frame.
#[derive(Clone, Copy)]
pub(in crate::app) struct Reveal<'a> {
    pub(in crate::app) key: &'a str,
    pub(in crate::app) remaining: &'a [String],
    pub(in crate::app) folder: bool,
}

impl<'a> Reveal<'a> {
    /// True when this node's label is the next ancestor to descend into.
    /// Without case, as `is_current_folder` compares: a pane's or a
    /// favourite's path can be spelled differently from the tree.
    fn matches_node(self, label: &str) -> bool {
        self.remaining.first().is_some_and(|next| next.eq_ignore_ascii_case(label))
    }

    /// The reveal to forward to a matching node's children (one segment shorter).
    fn descend(self) -> Reveal<'a> {
        Reveal {
            key: self.key,
            remaining: self.remaining.get(1..).unwrap_or(&[]),
            folder: self.folder,
        }
    }

    /// The leaf key to scroll, but only once all ancestors have been descended
    /// (i.e. this node directly contains the target entry).
    fn leaf_key(self) -> Option<&'a str> {
        (self.remaining.is_empty() && !self.folder).then_some(self.key)
    }

    /// True when this node is the folder being revealed.
    fn is_target_folder(self, label: &str) -> bool {
        self.folder && self.remaining.is_empty() && self.key.eq_ignore_ascii_case(label)
    }
}

fn reveal_align_id() -> egui::Id {
    egui::Id::unique("browser_reveal_align")
}

/// How this frame's reveal scrolls its target into view: centred for an
/// explicit "Reveal in browser", or only as far as it takes for the reveal
/// that follows the current tab, so a click on a row already in view does
/// not move the tree.
pub(in crate::app) fn set_reveal_align(ctx: &egui::Context, align: Option<egui::Align>) {
    ctx.data_mut(|data| data.insert_temp(reveal_align_id(), align));
}

fn reveal_align(ui: &Ui) -> Option<egui::Align> {
    ui.data(|data| data.get_temp(reveal_align_id())).unwrap_or(Some(egui::Align::Center))
}

fn entry_filename_lower(entry: &TagEntry) -> String {
    tag_path::name(&entry.display_path).to_ascii_lowercase()
}

/// How long a column sort's order is reused. Its dates and sizes come from
/// a cache that refreshes on the same interval, so a newer order could not
/// differ sooner.
const TABLE_ORDER_REUSE: std::time::Duration = std::time::Duration::from_secs(2);

/// Reorder a node's entry indices for display. `Natural` borrows the input with
/// no allocation; `Name`/`Type` and column sorts are sorted once and kept
/// until the folder's rows, their names or the sort change.
fn ordered_indices<'a>(
    ui: &Ui,
    indices: &'a [usize],
    entries: &[TagEntry],
    sort: BrowserSort,
) -> std::borrow::Cow<'a, [usize]> {
    use std::borrow::Cow;
    use std::hash::{Hash, Hasher};
    let table = table_sort_signature(ui);
    if table.is_none() && sort == BrowserSort::Natural {
        return Cow::Borrowed(indices);
    }
    // Hashing the rows is far cheaper than sorting them, which allocated a
    // lowercased name per row for every expanded folder every frame. The
    // names are part of the key, so a rename in place sorts again.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (sort, table).hash(&mut hasher);
    for &index in indices {
        index.hash(&mut hasher);
        if let Some(entry) = entries.get(index) {
            entry.display_path.hash(&mut hasher);
            entry.group_tag.hash(&mut hasher);
        }
    }
    let signature = hasher.finish();
    // One shared map, keyed by the signature itself and emptied when it grows
    // past the folders one screen can show, so orders of trees long rebuilt
    // do not pile up in egui's memory.
    type Orders = std::sync::Arc<std::sync::Mutex<HashMap<u64, (std::time::Instant, Vec<usize>)>>>;
    let orders = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Orders>(egui::Id::unique("browser_ordered_indices")).clone()
    });
    let mut orders = orders.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((at, order)) = orders.get(&signature)
        && (table.is_none() || at.elapsed() < TABLE_ORDER_REUSE)
    {
        return Cow::Owned(order.clone());
    }
    let order = ordered_indices_uncached(ui, indices, entries, sort);
    if orders.len() >= ORDERED_INDICES_KEPT {
        orders.clear();
    }
    orders.insert(signature, (std::time::Instant::now(), order.clone()));
    Cow::Owned(order)
}

/// How many folder orders [`ordered_indices`] keeps before starting over.
const ORDERED_INDICES_KEPT: usize = 256;

/// [`ordered_indices`], worked out from scratch.
fn ordered_indices_uncached(
    ui: &Ui,
    indices: &[usize],
    entries: &[TagEntry],
    sort: BrowserSort,
) -> Vec<usize> {
    use std::borrow::Cow;
    if let Some(indices) = table_order_entries(ui, indices, entries) {
        return indices;
    }
    let order: Cow<'_, [usize]> = match sort {
        BrowserSort::Natural => Cow::Borrowed(indices),
        // `sort_by_cached_key`, not `sort_by`: the key is a freshly lowercased
        // String, and computing it inside the comparator meant two allocations
        // per comparison -- ~9,000 of them per frame for a 600-entry folder,
        // repeated for every expanded folder. Cached, it is one per entry.
        BrowserSort::Name => {
            let mut sorted = indices.to_vec();
            sorted.sort_by_cached_key(|&index| entry_filename_lower(&entries[index]));
            Cow::Owned(sorted)
        }
        BrowserSort::Type => {
            let mut sorted = indices.to_vec();
            sorted.sort_by_cached_key(|&index| type_sort_key(&entries[index]));
            Cow::Owned(sorted)
        }
    };
    order.into_owned()
}

/// The order a folder level's children draw in. Every open level asks each
/// frame, so the natural order is a range rather than a fresh `Vec`, and a
/// sorted one compares labels in place rather than lowercasing each.
fn ordered_child_indices(ui: &Ui, children: &[TagTreeNode], sort: BrowserSort) -> ChildOrder {
    if let Some(indices) = table_order_folders(ui, children) {
        return ChildOrder::Listed(indices.into_iter());
    }
    if matches!(sort, BrowserSort::Natural) {
        return ChildOrder::Natural(0..children.len());
    }
    let mut indices: Vec<usize> = (0..children.len()).collect();
    indices.sort_by(|&a, &b| {
        let lower = |index: usize| children[index].label.bytes().map(|byte| byte.to_ascii_lowercase());
        lower(a).cmp(lower(b))
    });
    ChildOrder::Listed(indices.into_iter())
}

/// [`ordered_child_indices`]' answer.
enum ChildOrder {
    Natural(std::ops::Range<usize>),
    Listed(std::vec::IntoIter<usize>),
}

impl Iterator for ChildOrder {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Self::Natural(range) => range.next(),
            Self::Listed(indices) => indices.next(),
        }
    }
}

type FolderChevronCutouts = std::sync::Arc<std::sync::Mutex<Vec<egui::Rect>>>;

fn folder_chevron_cutouts_id() -> egui::Id {
    egui::Id::unique("browser_folder_chevron_cutouts")
}

/// Start a fresh collection for this tree. Descendant chevrons register their
/// rectangles here so an ancestor guide can be drawn as real line segments
/// around them instead of covering the guide with a background-colored patch.
///
/// The sidebar also starts one each frame: its section headers push chevrons
/// too, and on a frame that draws no tree (indexing, searching, no results)
/// nothing else would clear them, so the list grew with every repaint.
pub(super) fn begin_folder_chevron_collection(ui: &Ui) {
    ui.data_mut(|data| {
        data.insert_temp(
            folder_chevron_cutouts_id(),
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<egui::Rect>::new())),
        )
    });
}

fn folder_chevron_cutouts(ui: &Ui) -> Option<FolderChevronCutouts> {
    ui.data(|data| data.get_temp::<FolderChevronCutouts>(folder_chevron_cutouts_id()))
}

fn guide_segments_around_cutouts(
    x: f32,
    top: f32,
    bottom: f32,
    cutouts: &[egui::Rect],
    stroke: Stroke,
) -> Vec<egui::Shape> {
    let mut gaps: Vec<(f32, f32)> = cutouts
        .iter()
        .filter(|rect| rect.left() <= x && x <= rect.right())
        .map(|rect| {
            (
                (rect.top() - 1.0).max(top),
                (rect.bottom() + 1.0).min(bottom),
            )
        })
        .filter(|(gap_top, gap_bottom)| gap_top < gap_bottom)
        .collect();
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut shapes = Vec::with_capacity(gaps.len() + 1);
    let mut cursor = top;
    for (gap_top, gap_bottom) in gaps {
        if cursor < gap_top {
            shapes.push(egui::Shape::line_segment(
                [egui::pos2(x, cursor), egui::pos2(x, gap_top)],
                stroke,
            ));
        }
        cursor = cursor.max(gap_bottom);
    }
    if cursor < bottom {
        shapes.push(egui::Shape::line_segment(
            [egui::pos2(x, cursor), egui::pos2(x, bottom)],
            stroke,
        ));
    }
    shapes
}

/// Folder-label ancestors of a tag's display path (filename removed).
pub(in crate::app) fn ancestor_labels(display_path: &str) -> Vec<String> {
    let mut segments: Vec<String> =
        tag_path::segments(display_path).map(str::to_owned).collect();
    segments.pop(); // drop the filename
    segments
}

/// How a tree's folders decide whether they are open.
#[derive(Clone, Copy)]
pub(in crate::app) enum FolderOpening<'a> {
    /// As the user left them. `Some(false)` closes every folder first: View
    /// → Collapse All. `Some(true)`, opening every folder, has no menu item
    /// any more; only tests ask for it.
    Remembered(Option<bool>),
    /// Every folder open: tests that measure a whole tree.
    #[cfg_attr(not(test), expect(dead_code, reason = "only tests draw a whole tree open"))]
    AllOpen,
    /// A search's results, open as their [`SearchFolders`] say. Kept apart
    /// from the remembered state, which clearing the search shows again.
    Search(&'a SearchFolders),
}

impl FolderOpening<'_> {
    /// Moves whenever folders may have opened or closed without being drawn.
    fn revision(self, ui: &Ui) -> u64 {
        match self {
            FolderOpening::Remembered(_) => open_requests(ui).iter().map(|request| request.serial).max().unwrap_or(0),
            FolderOpening::AllOpen => 1 << 63,
            FolderOpening::Search(folders) => (1 << 62) | folders.revision(),
        }
    }
}

/// Collapse All on a whole tree (`""`) or on one folder (`root`, from its
/// menu or an Alt-click on its arrow). Requests only ever close in the app:
/// `open` is true only in tests. Applied to each folder beneath the root the
/// first time it is drawn afterwards, so lazily loaded folders follow too.
///
/// A tree keeps every request not yet covered by a newer one. With one slot,
/// a second request replaced the first before the folders under a closed
/// folder had been drawn to take it, and they never collapsed.
#[derive(Clone)]
struct OpenRequest {
    root: String,
    open: bool,
    serial: u64,
}

fn open_request_scope_id() -> egui::Id {
    egui::Id::unique("browser_open_request_scope")
}

fn open_request_serial_id() -> egui::Id {
    egui::Id::unique("browser_open_request_serial")
}

/// Start drawing a tree: its open requests are kept under its own id.
fn begin_open_requests(ui: &Ui, open_all: Option<bool>) {
    let scope = ui.scope_id().with("browser_open_requests");
    ui.data_mut(|data| data.insert_temp(open_request_scope_id(), scope));
    if let Some(open) = open_all {
        push_open_request(ui, String::new(), open);
    }
}

/// How many uncovered requests a tree keeps; the oldest goes past this.
const MAX_OPEN_REQUESTS: usize = 32;

fn push_open_request(ui: &Ui, root: String, open: bool) {
    ui.data_mut(|data| {
        let Some(scope) = data.get_temp::<egui::Id>(open_request_scope_id()) else {
            return;
        };
        let serial = data.get_temp_mut_or_default::<u64>(open_request_serial_id());
        *serial += 1;
        let serial = *serial;
        let requests = data.get_temp_mut_or_default::<Vec<OpenRequest>>(scope);
        // One beneath the new root is decided by the new one wherever it
        // would have applied.
        requests.retain(|request| !key_is_beneath(&request.root, &root));
        requests.push(OpenRequest { root, open, serial });
        if requests.len() > MAX_OPEN_REQUESTS {
            requests.remove(0);
        }
    });
}

fn open_requests(ui: &Ui) -> Vec<OpenRequest> {
    ui.data(|data| {
        data.get_temp::<egui::Id>(open_request_scope_id())
            .and_then(|scope| data.get_temp::<Vec<OpenRequest>>(scope))
            .unwrap_or_default()
    })
}

/// The newest request whose root holds `path`: the one that decides it.
fn open_request_for(ui: &Ui, path: &Path) -> Option<OpenRequest> {
    let key = search_node_key(path);
    open_requests(ui)
        .into_iter()
        .filter(|request| key_is_beneath(&key, &request.root))
        .max_by_key(|request| request.serial)
}

/// Whether search key `key` is `root` or beneath it; `""` holds everything.
fn key_is_beneath(key: &str, root: &str) -> bool {
    crate::app::kits::loading::scope_contains(root, key)
}

/// What a folder header needs to know to open: from a search, or from the
/// remembered state with any pending open request.
#[derive(Clone, Copy)]
struct HeaderOpening<'a> {
    default_open: bool,
    force_open: bool,
    /// The node's path, which keys open requests and search state.
    path: &'a Path,
    search: Option<&'a SearchFolders>,
}

impl<'a> HeaderOpening<'a> {
    fn new(opening: FolderOpening<'a>, path: &'a Path, filter: &str, force_open: bool) -> Self {
        HeaderOpening {
            default_open: matches!(opening, FolderOpening::AllOpen) || !filter.is_empty(),
            force_open,
            path,
            search: match opening {
                FolderOpening::Search(folders) => Some(folders),
                _ => None,
            },
        }
    }

    fn state_id(self, ui: &Ui, id_source: &str) -> egui::Id {
        let id = ui.make_persistent_id(id_source);
        if self.search.is_some() { id.with("search_results") } else { id }
    }

    /// Load the header's open state and apply what this opening says.
    fn load(self, ui: &Ui, id: egui::Id) -> egui::collapsing_header::CollapsingState {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
            ui.ctx(),
            id,
            self.default_open,
        );
        if let Some(folders) = self.search {
            state.set_open(folders.is_open(self.path));
        } else if let Some(request) = open_request_for(ui, self.path) {
            let applied = id.with("open_request");
            if ui.data(|data| data.get_temp::<u64>(applied)) != Some(request.serial) {
                state.set_open(request.open);
                ui.data_mut(|data| data.insert_temp(applied, request.serial));
            }
        }
        if self.force_open {
            // A search's folders take their open state from `SearchFolders`
            // every frame, so a reveal opening one is recorded there too;
            // otherwise the next frame closes it under the row just revealed.
            if let Some(folders) = self.search
                && !folders.is_open(self.path)
            {
                folders.toggle(self.path, true, false);
            }
            state.set_open(true);
        }
        state
    }

    /// After drawing: a click that opened or closed the header, with Alt
    /// held, opens or closes everything inside it too.
    fn after_toggle(self, ui: &Ui, was_open: bool, now_open: bool) {
        if was_open == now_open {
            return;
        }
        // Alt-closing closes everything inside too. There is no opening
        // everything: in a big kit that loads and draws every folder at
        // once, and the app stops answering.
        let everything = !now_open && ui.input(|input| input.modifiers.alt);
        if let Some(folders) = self.search {
            folders.toggle(self.path, now_open, everything);
        } else if everything {
            push_open_request(ui, search_node_key(self.path), now_open);
        }
    }

    fn count(self) -> Option<usize> {
        self.search.and_then(|folders| folders.count(self.path))
    }
}

/// Collapse All for one folder and everything inside it.
fn subtree_open_menu_items(ui: &mut Ui, path: &Path, search: Option<&SearchFolders>) {
    if context_menu_button(ui, "Collapse All").clicked() {
        match search {
            Some(folders) => folders.toggle(path, false, true),
            None => push_open_request(ui, search_node_key(path), false),
        }
        close_menu(ui);
    }
}

/// `filter` narrows what is drawn; pass `""` for a tree that is already
/// filtered. A non-empty `filter` opens folders, as [`FolderOpening::AllOpen`]
/// does: a pre-filtered tree is drawn with its search's own opening instead.
pub(in crate::app) fn draw_tree(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    begin_folder_chevron_collection(ui);
    begin_open_requests(ui, match opening {
        FolderOpening::Remembered(open_all) => open_all,
        _ => None,
    });
    let mut clicked = None;
    if !folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    let child_sort = if groups_mode {
        BrowserSort::Natural
    } else {
        sort
    };
    for index in ordered_child_indices(ui, &tree.children, child_sort) {
        let node = &tree.children[index];
        let action = draw_tree_node(
            ui,
            node,
            entries,
            selected,
            filter,
            opening,
            show_prefixes,
            double_click_to_open,
            groups_mode,
            reveal,
            sort,
            folders_before_tags,
            favorite_keys,
            is_container,
            game,
        );
        clicked = clicked.or(action);
    }
    if folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    // Last, so it covers whatever the tree left over. Groups mode is excluded
    // for the same reason the folder menu is: a group node's path is a label,
    // not a folder, and there is no root to author into.
    if is_container && !groups_mode {
        let action = draw_container_root_target(ui);
        clicked = clicked.or(action);
    }
    clicked
}

/// Draw a loose folder tree whose folders load as they open. Drawing reads
/// the tree and changes nothing: an open folder not yet loaded shows as
/// loading and has its path pushed onto `load_requests`, for
/// [`load_lazy_folders`] to load once the frame's drawing is over.
pub(in crate::app) fn draw_tree_lazy(
    ui: &mut Ui,
    tree: &TagTree,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
    open_all: Option<bool>,
) -> Option<BrowserAction> {
    begin_folder_chevron_collection(ui);
    begin_open_requests(ui, open_all);
    let mut clicked = None;
    if !folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    for index in ordered_child_indices(ui, &tree.children, sort) {
        let node = &tree.children[index];
        let action = draw_tree_node_lazy(
            ui,
            node,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            load_requests,
            reveal,
            sort,
            folders_before_tags,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    if folders_before_tags {
        let action = draw_entry_list(
            ui,
            &tree.entries,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            reveal.and_then(Reveal::leaf_key),
            sort,
            favorite_keys,
            game,
        );
        clicked = clicked.or(action);
    }
    clicked
}

/// What a folder block's height depends on besides the open state of the
/// folders in it: the tree, the query and the view options. A height cached
/// under one key is never reused under another.
struct FolderLayoutKey<'a> {
    node: &'a TagTreeNode,
    entries: &'a [TagEntry],
    filter: &'a str,
    /// [`FolderOpening::revision`].
    opening: u64,
    folders_before_tags: bool,
    groups_mode: bool,
}

impl FolderLayoutKey<'_> {
    fn hash(&self, ui: &Ui) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::ptr::from_ref(self.node).hash(&mut hasher);
        self.node.entries.len().hash(&mut hasher);
        self.node.children.len().hash(&mut hasher);
        self.entries.as_ptr().hash(&mut hasher);
        self.entries.len().hash(&mut hasher);
        self.filter.hash(&mut hasher);
        self.opening.hash(&mut hasher);
        self.folders_before_tags.hash(&mut hasher);
        self.groups_mode.hash(&mut hasher);
        // The source generation the tree was built for. The addresses above
        // alone can be reused by a later rebuild with the same lengths (a move
        // that keeps every count), which would reuse a stale height.
        ui.data(|data| data.get_temp::<u64>(tree_generation_id())).hash(&mut hasher);
        let spacing = ui.spacing();
        spacing.interact_size.y.to_bits().hash(&mut hasher);
        spacing.item_spacing.y.to_bits().hash(&mut hasher);
        spacing.indent.to_bits().hash(&mut hasher);
        ui.ctx().pixels_per_point().to_bits().hash(&mut hasher);
        hasher.finish()
    }
}

fn tree_generation_id() -> egui::Id {
    egui::Id::unique("browser_tree_generation")
}

/// Note the source generation the tree about to be drawn was built for, so a
/// folder block's cached height is never reused across a rebuild.
pub(super) fn note_tree_generation(ui: &Ui, generation: u64) {
    ui.data_mut(|data| data.insert_temp(tree_generation_id(), generation));
}

fn folder_animation_counter_id() -> egui::Id {
    egui::Id::unique("browser_folder_animations")
}

/// Count a folder whose open/close animation is mid-way. A block whose
/// drawing saw one measured a height that is about to change, so it is not
/// cached.
fn note_folder_animation(ui: &Ui, state: &egui::collapsing_header::CollapsingState) {
    let openness = state.openness(ui.ctx());
    if openness > 0.0 && openness < 1.0 {
        ui.data_mut(|data| {
            *data.get_temp_mut_or_default::<u64>(folder_animation_counter_id()) += 1
        });
    }
}

fn folder_animations(ui: &Ui) -> u64 {
    ui.data(|data| {
        data.get_temp::<u64>(folder_animation_counter_id())
            .unwrap_or_default()
    })
}

/// Draw one folder (header and open body) through `draw`, unless the height
/// it had the last time it was drawn puts all of it outside the clip rect:
/// then reserve that height and draw nothing.
///
/// A folder's contents change while it is skipped only through the source
/// (New Folder inserts into the tree in place, a refresh rebuilds it), and
/// every such change moves the kit generation the key hashes; anything else
/// needs the folder on screen. Everything it depends on is in `key`, a
/// [`FolderLayoutKey`] hash.
/// A folder row's text: its name, after `[folder] ` when prefixes are shown.
/// Borrowed when there is no prefix, as each visible folder asks every frame.
fn prefixed_folder_label(label: &str, show_prefixes: bool) -> std::borrow::Cow<'_, str> {
    if show_prefixes {
        std::borrow::Cow::Owned(format!("[folder] {label}"))
    } else {
        std::borrow::Cow::Borrowed(label)
    }
}

fn with_folder_block_skipping(
    ui: &mut Ui,
    id_source: &str,
    key: u64,
    on_path: bool,
    draw: impl FnOnce(&mut Ui) -> Option<BrowserAction>,
) -> Option<BrowserAction> {
    let id = ui
        .make_persistent_id(id_source)
        .with("browser_folder_block");
    let spacing = ui.spacing().item_spacing.y;
    if !on_path
        && !browser_navigation_building(ui) && browser_navigation_target(ui).is_none()
        && tree_skips_rows()
        && let Some((cached_key, height)) = ui.data(|data| data.get_temp::<(u64, f32)>(id))
        && cached_key == key
        && height > spacing
    {
        let rect =
            egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), height));
        if !ui.is_rect_visible(rect) {
            ui.allocate_space(Vec2::new(0.0, height - spacing));
            return None;
        }
    }
    let top = ui.cursor().top();
    let animations = folder_animations(ui);
    let clicked = draw(ui);
    let height = ui.cursor().top() - top;
    if folder_animations(ui) == animations {
        ui.data_mut(|data| data.insert_temp(id, (key, height)));
    } else {
        ui.data_mut(|data| data.remove::<(u64, f32)>(id));
    }
    clicked
}

#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_tree_node_lazy(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    if !filter.is_empty() && !lazy_node_matches(node, entries, filter) {
        return None;
    }
    let on_path = reveal.is_some_and(|reveal| reveal.matches_node(&node.label));
    let is_target = reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label));
    let layout_key = FolderLayoutKey {
        node,
        entries,
        filter,
        opening: FolderOpening::Remembered(None).revision(ui),
        folders_before_tags,
        groups_mode: false,
    }
    .hash(ui);
    with_folder_block_skipping(ui, &node.label, layout_key, on_path || is_target, |ui| {
        draw_tree_node_lazy_block(
            ui,
            node,
            entries,
            selected,
            filter,
            show_prefixes,
            double_click_to_open,
            load_requests,
            reveal,
            on_path,
            sort,
            folders_before_tags,
            favorite_keys,
            game,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_tree_node_lazy_block(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    load_requests: &mut Vec<PathBuf>,
    reveal: Option<Reveal>,
    on_path: bool,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let inner_reveal = on_path.then(|| reveal.expect("on_path implies reveal").descend());
    let mut clicked = None;
    let folder_label = prefixed_folder_label(&node.label, show_prefixes);
    let response = show_folder_tree_header(
        ui,
        &node.label,
        &folder_label,
        folder_label_color(ui, node),
        HeaderOpening::new(FolderOpening::Remembered(None), &node.rel_path, filter, on_path),
        is_current_folder(selected, &node.rel_path),
        Some(&node.rel_path),
        |ui| {
            if !node.entries_loaded {
                load_requests.push(node.rel_path.clone());
                ui.label(RichText::new("Loading…").color(subtle_dark()).small());
            }
            let leaf_key = inner_reveal.and_then(Reveal::leaf_key);
            if !folders_before_tags {
                let action = draw_entry_list(
                    ui,
                    &node.entries,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    leaf_key,
                    sort,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
            for index in ordered_child_indices(ui, &node.children, sort) {
                let child = &node.children[index];
                let action = draw_tree_node_lazy(
                    ui,
                    child,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    load_requests,
                    inner_reveal,
                    sort,
                    folders_before_tags,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
            if folders_before_tags {
                let action = draw_entry_list(
                    ui,
                    &node.entries,
                    entries,
                    selected,
                    filter,
                    show_prefixes,
                    double_click_to_open,
                    leaf_key,
                    sort,
                    favorite_keys,
                    game,
                );
                if clicked.is_none() {
                    clicked = action;
                }
            }
        },
    );
    if reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label)) {
        response.scroll_to_me(reveal_align(ui));
    }
    paint_folder_columns(ui, response.rect, None, Some(&node.rel_path));
    hover_tooltip_beside_pointer(ui, &response, || tag_path::relative_tag_path(&node.rel_path));
    context_menu(&response, |ui| {
        style_tag_context_menu(ui);
        let favorited = browser_favorite_folders(ui).map(|folders| {
            folders
                .iter()
                .any(|path| paths_match_case_insensitive(path, &node.rel_path))
        });
        // A folder tab draws this tree too, and offers its subfolders in a new
        // tab as the indexed tree beside it does.
        if let Some(action) = loose_folder_primary_menu_items(
            ui,
            &node.rel_path,
            &node.label,
            favorited,
            browser_is_folder_pane(ui),
            |ui| folder_extract_menu_button(ui, node, entries, false, false),
        ) {
            clicked = Some(action);
        }
        if let Some(action) = loose_folder_location_menu_items(ui, &node.rel_path, None) {
            clicked = Some(action);
        }
        context_menu_separator(ui);
        if context_menu_button(ui, "Dump folder to JSON...").clicked() {
            clicked = Some(BrowserAction::DumpLooseFolderJson {
                rel_path: node.rel_path.clone(),
                label: node.label.clone(),
            });
            close_menu(ui);
        }
        context_menu_separator(ui);
        subtree_open_menu_items(ui, &node.rel_path, None);
    });
    if response.double_clicked() && plain_click(&response) {
        clicked = Some(BrowserAction::OpenFolderBrowser {
            rel_path: node.rel_path.clone(),
            label: node.label.clone(),
            open_in_new_tab: false,
        });
    }
    clicked
}

pub(in crate::app) fn draw_tree_node(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    if !filter.is_empty() && !node_matches(node, entries, filter) {
        return None;
    }
    let on_path = reveal.is_some_and(|reveal| reveal.matches_node(&node.label));
    let is_target = reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label));
    let layout_key = FolderLayoutKey {
        node,
        entries,
        filter,
        opening: opening.revision(ui),
        folders_before_tags,
        groups_mode,
    };
    let layout_key = layout_key.hash(ui);
    with_folder_block_skipping(ui, &node.label, layout_key, on_path || is_target, |ui| {
        draw_tree_node_block(
            ui,
            node,
            entries,
            selected,
            filter,
            opening,
            show_prefixes,
            double_click_to_open,
            groups_mode,
            reveal,
            on_path,
            sort,
            folders_before_tags,
            favorite_keys,
            is_container,
            game,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_tree_node_block(
    ui: &mut Ui,
    node: &TagTreeNode,
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    opening: FolderOpening,
    show_prefixes: bool,
    double_click_to_open: bool,
    groups_mode: bool,
    reveal: Option<Reveal>,
    on_path: bool,
    sort: BrowserSort,
    folders_before_tags: bool,
    favorite_keys: Option<&HashSet<String>>,
    is_container: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let inner_reveal = on_path.then(|| reveal.expect("on_path implies reveal").descend());
    let mut clicked = None;
    let body = |ui: &mut Ui| {
        let leaf_key = inner_reveal.and_then(Reveal::leaf_key);
        if !folders_before_tags {
            let action = draw_entry_list(
                ui,
                &node.entries,
                entries,
                selected,
                filter,
                show_prefixes,
                double_click_to_open,
                leaf_key,
                sort,
                favorite_keys,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
        for index in ordered_child_indices(ui, &node.children, sort) {
            let child = &node.children[index];
            let action = draw_tree_node(
                ui,
                child,
                entries,
                selected,
                filter,
                opening,
                show_prefixes,
                double_click_to_open,
                groups_mode,
                inner_reveal,
                sort,
                folders_before_tags,
                favorite_keys,
                is_container,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
        if folders_before_tags {
            let action = draw_entry_list(
                ui,
                &node.entries,
                entries,
                selected,
                filter,
                show_prefixes,
                double_click_to_open,
                leaf_key,
                sort,
                favorite_keys,
                game,
            );
            if clicked.is_none() {
                clicked = action;
            }
        }
    };
    let header_opening = HeaderOpening::new(opening, &node.rel_path, filter, on_path);
    let header_response = if groups_mode {
        show_group_tree_header(
            ui,
            &node.label,
            folder_label_color(ui, node),
            show_prefixes,
            header_opening,
            body,
        )
    } else {
        let folder_label = prefixed_folder_label(&node.label, show_prefixes);
        show_folder_tree_header(
            ui,
            &node.label,
            &folder_label,
            folder_label_color(ui, node),
            header_opening,
            is_current_folder(selected, &node.rel_path),
            Some(&node.rel_path),
            body,
        )
    };
    if reveal.is_some_and(|reveal| reveal.is_target_folder(&node.label)) {
        header_response.scroll_to_me(reveal_align(ui));
    }
    if !groups_mode {
        paint_folder_columns(ui, header_response.rect, None, Some(&node.rel_path));
        hover_tooltip_beside_pointer(ui, &header_response, || tag_path::relative_tag_path(&node.rel_path));
    }
    context_menu(&header_response, |ui| {
        if let Some(action) = draw_folder_context_menu_contents(ui, node, entries, groups_mode, is_container, favorite_keys) { clicked = Some(action); }
        context_menu_separator(ui);
        subtree_open_menu_items(ui, &node.rel_path, header_opening.search);
    });
    if !groups_mode && header_response.double_clicked() && plain_click(&header_response) {
        clicked = Some(BrowserAction::OpenFolderBrowser {
            rel_path: node.rel_path.clone(),
            label: node.label.clone(),
            open_in_new_tab: false,
        });
    }
    clicked
}


/// Whether this node exists only because the user asked for it and still holds
/// nothing — the one kind of folder the browser offers to rename or delete.
///
/// Emptiness is read from the tree rather than stored, so a folder that gains a
/// tag stops being editable this way on the very next rebuild without anything
/// having to remember to clear a flag.
pub(in crate::app) fn folder_is_pending_and_empty(node: &TagTreeNode) -> bool {
    node.pending && node.entries.is_empty() && node.children.is_empty()
}

fn group_tree_label_parts(label: &str) -> (&str, &str) {
    label
        .rsplit_once(' ')
        .map_or(("", label), |(name, fourcc)| (name, fourcc))
}

fn show_group_tree_header<R>(
    ui: &mut Ui,
    label: &str,
    label_color: Color32,
    show_prefixes: bool,
    opening: HeaderOpening,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let id = opening.state_id(ui, label);
    let mut state = opening.load(ui, id);
    let was_open = state.is_open();
    note_folder_animation(ui, &state);

    let (name, fourcc) = group_tree_label_parts(label);
    let (response, toggle_clicked) =
        show_full_width_browser_row(ui, id.with("header"), Sense::click(), false, |ui| {
            let toggle = state.show_toggle_button(ui, folder_chevron_icon);
            let toggle_clicked = toggle.clicked();
            let mut content = toggle;
            let display_name = if show_prefixes && !name.is_empty() {
                format!("[folder] {name}")
            } else if show_prefixes {
                "[folder]".to_owned()
            } else {
                name.to_owned()
            };
            if !display_name.is_empty() {
                content = content.union(ui.label(RichText::new(display_name).color(label_color)));
            }
            let badge = Frame::NONE
                .fill(group_badge_fill())
                .stroke(Stroke::new(1.0_f32, group_badge_edge()))
                .corner_radius(egui::CornerRadius::same(4))
                // A 6 by 1 inset: egui counts the stroke as padding.
                .inner_margin(egui::Margin::symmetric(5, 0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(fourcc)
                            .monospace()
                            .color(group_badge_text()),
                    )
                })
                .response;
            let mut content = content.union(badge);
            if let Some(count) = opening.count() {
                content = content.union(search_count_label(ui, count));
            }
            (content, toggle_clicked)
        });
    // The row's click covers its arrow, so the row opens and closes the
    // group, as a folder's does.
    if response.clicked() && !toggle_clicked && plain_click(&response) {
        state.toggle(ui);
    }
    opening.after_toggle(ui, was_open, state.is_open());
    state.show_body_indented(&response, ui, add_body);
    response
}

/// How many search matches a folder or group holds, muted after its name.
fn search_count_label(ui: &mut Ui, count: usize) -> egui::Response {
    ui.label(RichText::new(count.to_string()).color(subtle_dark()))
}

const BROWSER_TREE_ICON_SIZE: f32 = 16.0;
const BROWSER_GUIDE_ICON_OFFSET: f32 = -2.0;

/// The chevron lives in egui's disclosure column, while its parent guide lives
/// beneath the semantic icon that follows that column. Shift the chevron's
/// standardized icon slot so those two centers coincide at the next depth.
fn browser_chevron_center_offset(ui: &Ui) -> f32 {
    ui.spacing().item_spacing.x + BROWSER_TREE_ICON_SIZE * 0.5 + BROWSER_GUIDE_ICON_OFFSET
        - ui.spacing().indent * 0.5
}

fn browser_chevron_slot(ui: &Ui, response: &egui::Response) -> egui::Rect {
    egui::Rect::from_center_size(
        response.rect.center() + Vec2::new(browser_chevron_center_offset(ui), 0.0),
        Vec2::splat(BROWSER_TREE_ICON_SIZE),
    )
}

/// Draw an expanded header body with its guide beneath the header's semantic
/// icon rather than beneath the disclosure chevron. Descendant chevrons become
/// real gaps in the line, keeping this independent of the panel background.
fn show_relocated_browser_tree_body<R>(
    ui: &mut Ui,
    state: &mut egui::collapsing_header::CollapsingState,
    response: &egui::Response,
    icon_center_x: f32,
    add_body: impl FnOnce(&mut Ui) -> R,
) {
    let guide_x = icon_center_x + BROWSER_GUIDE_ICON_OFFSET;
    let guide_shape = ui.painter().add(egui::Shape::Noop);
    let draw_guide = ui.visuals().indent_has_left_vline;
    let cutouts = folder_chevron_cutouts(ui);
    let cutout_start = cutouts
        .as_ref()
        .and_then(|cutouts| cutouts.lock().ok().map(|cutouts| cutouts.len()))
        .unwrap_or(0);

    // Suppress only this indentation's stock guide. Restore the preference on
    // its child UI before drawing the body so deeper folders still draw theirs.
    ui.visuals_mut().indent_has_left_vline = false;
    let body = state.show_body_indented(response, ui, |ui| {
        ui.visuals_mut().indent_has_left_vline = draw_guide;
        add_body(ui)
    });
    ui.visuals_mut().indent_has_left_vline = draw_guide;
    if draw_guide && let Some(body) = body {
        let painter = ui.painter();
        use egui::emath::GuiRounding as _;
        let pixels_per_point = painter.pixels_per_point();
        let rounded_top = egui::pos2(guide_x, body.response.rect.top())
            .round_to_pixel_center(pixels_per_point);
        let rounded_bottom = egui::pos2(guide_x, body.response.rect.bottom() - 2.0)
            .round_to_pixel_center(pixels_per_point);
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        // Read under the lock rather than copied out: every open folder asks
        // for its descendants' chevrons each frame.
        let guide = |descendants: &[egui::Rect]| {
            guide_segments_around_cutouts(rounded_top.x, rounded_top.y, rounded_bottom.y, descendants, stroke)
        };
        let segments = match cutouts.as_ref().and_then(|cutouts| cutouts.lock().ok()) {
            Some(cutouts) => guide(cutouts.get(cutout_start..).unwrap_or_default()),
            None => guide(&[]),
        };
        painter.set(guide_shape, egui::Shape::Vec(segments));
    }
}

/// `id_source` is the folder's name, never its displayed label: the label
/// gains a `[folder]` prefix when prefixes are shown, and keying the open
/// state on it made toggling "Show prefixes" forget every expanded folder.
#[allow(clippy::too_many_arguments)]
fn show_folder_tree_header<R>(
    ui: &mut Ui,
    id_source: &str,
    label: &str,
    label_color: Color32,
    opening: HeaderOpening,
    current: bool,
    folder_path: Option<&Path>,
    add_body: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    #[cfg(test)]
    TREE_ROWS_LAID_OUT.with(|count| count.set(count.get() + 1));
    let id = opening.state_id(ui, id_source);
    let mut state = opening.load(ui, id);
    let was_open = state.is_open();
    note_folder_animation(ui, &state);

    let (response, (toggle_clicked, guide_x)) =
        show_full_width_browser_row(ui, id.with("header"), Sense::click(), current, |ui| {
            let toggle = state.show_toggle_button(ui, folder_chevron_icon);
            let toggle_clicked = toggle.clicked();
            let (icon_rect, icon_response) =
                ui.allocate_exact_size(Vec2::splat(BROWSER_TREE_ICON_SIZE), Sense::hover());
            let (icon, color) = if state.is_open() {
                (ButtonIcon::FolderOpen, open_folder_icon())
            } else {
                (ButtonIcon::FolderClosed, disclosure_triangle_blue())
            };
            paint_button_icon_at(ui, icon, icon_rect, color);
            let name = egui::Label::new(RichText::new(label).color(label_color));
            let name = if folder_table_active(ui) {
                name.truncate()
            } else {
                name
            };
            let mut content = icon_response.union(ui.add(name));
            if let Some(count) = opening.count() {
                content = content.union(search_count_label(ui, count));
            }
            (
                toggle.union(content),
                (toggle_clicked, icon_rect.center().x),
            )
        });
    #[cfg(test)]
    TREE_ROW_TOPS.with(|tops| {
        tops.borrow_mut()
            .push((id_source.to_owned(), response.rect.top()))
    });
    if let Some(path) = folder_path {
        register_browser_folder(ui, response.id, Some(id), path, id_source, state.is_open());
        // The bare folder name, not the displayed label: with prefixes shown
        // the label starts with the group prefix, and type-ahead matches the
        // start of the name.
        let pane_key = folder_pane_key(path);
        register_browser_name(ui, &pane_key, id_source);
        if select_browser_tag(ui, &response, &pane_key) {
            paint_browser_selection_border(ui, response.rect);
        }
        // In a folder tab's Tree view, a place to drop Flat view items.
        super::drag_move::tree_folder_target(ui, response.rect, path);
    }
    if response.clicked() && !toggle_clicked && plain_click(&response) {
        state.toggle(ui);
    }
    opening.after_toggle(ui, was_open, state.is_open());
    let navigation_open = state.is_open();
    show_relocated_browser_tree_body(ui, &mut state, &response, guide_x, |ui| {
        if folder_path.is_some() { push_browser_parent(ui, response.id, navigation_open); }
        let result = add_body(ui);
        if folder_path.is_some() { pop_browser_parent(ui); }
        result
    });
    response
}

/// Tags and folders share one borderless row highlight: transient while a
/// row is hovered or focused, and lasting on the `current` row, the tag or
/// folder whose tab the user is on, as an editor's explorer marks the active
/// file.
pub(super) fn browser_row_hover_shape(
    ui: &Ui,
    response: &egui::Response,
    row_rect: egui::Rect,
    current: bool,
) -> Option<egui::Shape> {
    let visuals = ui.style().interact_selectable(response, false);
    let fill = if current {
        ui.visuals().selection.bg_fill.gamma_multiply(0.5)
    } else if response.hovered() || response.highlighted() || response.has_focus() {
        context_menu_hover()
    } else {
        return None;
    };
    Some(egui::Shape::rect_filled(
        row_rect.expand(visuals.expansion),
        visuals.corner_radius,
        fill,
    ))
}

/// Whether `selected` names the folder at `rel_path`: the current tab is a
/// folder pane showing it.
fn is_current_folder(selected: Option<&str>, rel_path: &std::path::Path) -> bool {
    selected
        .and_then(|key| key.strip_prefix(FOLDER_PANE_PREFIX))
        .is_some_and(|path| path.eq_ignore_ascii_case(&tag_path::relative_tag_path(rel_path)))
}

/// Allocate one browser row whose interaction and hover fill span all
/// available horizontal space. `add_content` returns the response for the
/// visible controls plus any state the caller needs after drawing.
fn show_full_width_browser_row<R>(
    ui: &mut Ui,
    id: egui::Id,
    sense: Sense,
    current: bool,
    add_content: impl FnOnce(&mut Ui) -> (egui::Response, R),
) -> (egui::Response, R) {
    let available_row = ui.available_rect_before_wrap();
    let background = ui.painter().add(egui::Shape::Noop);
    let row = ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(ui.spacing().interact_size.y);
            let clip = folder_name_clip(ui);
            if clip != ui.clip_rect() {
                ui.set_max_width((clip.right() - ui.cursor().left()).max(0.0));
                ui.set_clip_rect(clip);
            }
            add_content(ui)
        },
    );
    let (content, inner) = row.inner;
    let row_rect = egui::Rect::from_min_max(
        egui::pos2(available_row.left(), row.response.rect.top()),
        egui::pos2(available_row.right(), row.response.rect.bottom()),
    );
    let response = ui.interact(row_rect, id, sense).union(content);
    if let Some(shape) = browser_row_hover_shape(ui, &response, row_rect, current) {
        ui.painter().set(background, shape);
    }
    (response, inner)
}

#[cfg(test)]
thread_local! {
    /// Browser rows (tags and folder headers) this thread laid out.
    pub(in crate::app) static TREE_ROWS_LAID_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Off lays out every row, as the tree did before it skipped any, for
    /// tests that compare the two.
    pub(super) static TREE_SKIPS_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Where each laid-out row landed: its folder label or tag key, and its top.
    pub(super) static TREE_ROW_TOPS: std::cell::RefCell<Vec<(String, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn tree_skips_rows() -> bool {
    TREE_SKIPS_ROWS.with(|skips| skips.get())
}

#[cfg(not(test))]
fn tree_skips_rows() -> bool {
    true
}

pub(in crate::app) fn draw_entry_list(
    ui: &mut Ui,
    entry_indices: &[usize],
    entries: &[TagEntry],
    selected: Option<&str>,
    filter: &str,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    sort: BrowserSort,
    favorite_keys: Option<&HashSet<String>>,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let ordered = ordered_indices(ui, entry_indices, entries, sort);
    let matching: std::borrow::Cow<'_, [usize]> = if filter.is_empty() {
        ordered
    } else {
        let query = ScopedSearchQuery::new(filter);
        std::borrow::Cow::Owned(
            ordered
                .iter()
                .copied()
                .filter(|&index| query.tags_only(&entries[index]))
                .collect(),
        )
    };
    // Every row is one fixed height, so the rows the clip rect can show
    // are arithmetic; the rest are reserved as one block of space each side
    // instead of being laid out one by one.
    let spacing = ui.spacing().item_spacing.y;
    let stride = ui.spacing().interact_size.y + spacing;
    let top = ui.cursor().top();
    let clip = ui.clip_rect();
    let count = matching.len();
    let (first, last) = if tree_skips_rows() && !browser_navigation_building(ui) {
        let first = (((clip.top() - top) / stride).floor().max(0.0) as usize).min(count);
        let last = (((clip.bottom() - top) / stride).ceil().max(0.0) as usize).clamp(first, count);
        (first, last)
    } else {
        (0, count)
    };
    // An arrow key's target scrolls only as far as it must, as a folder row
    // and the Flat view do; only a reveal centres. Treated as a reveal, each
    // press re-centred the tree, since the row then scrolled to itself with
    // the reveal's alignment too.
    let navigation_target = browser_navigation_target(ui);
    let (scroll_key, scroll_align) = match navigation_target.as_ref() {
        Some((key, _)) => (Some(key.as_str()), None),
        None => (reveal_key, reveal_align(ui)),
    };
    if let Some(scroll_key) = scroll_key
        && let Some(position) = matching
            .iter()
            .position(|&index| entries[index].key == scroll_key)
        && !(first..last).contains(&position)
    {
        let row_top = top + position as f32 * stride;
        ui.scroll_to_rect(
            egui::Rect::from_min_size(
                egui::pos2(ui.cursor().left(), row_top),
                Vec2::new(ui.available_width(), stride - spacing),
            ),
            scroll_align,
        );
    }
    if first > 0 {
        ui.allocate_space(Vec2::new(0.0, first as f32 * stride - spacing));
    }
    let mut clicked = None;
    for &entry_index in &matching[first..last] {
        let action = draw_entry(
            ui,
            &entries[entry_index],
            selected,
            show_prefixes,
            double_click_to_open,
            reveal_key,
            favorite_keys,
            true,
            game,
        );
        clicked = clicked.or(action);
    }
    if last < count {
        ui.allocate_space(Vec2::new(0.0, (count - last) as f32 * stride - spacing));
    }
    clicked
}

/// Horizontal space occupied by a folder row's disclosure control and the
/// following item gap. Leaf rows reserve this same column whenever they share
/// a hierarchy with expandable folders, keeping every icon aligned even when
/// that particular row has no chevron.
fn browser_disclosure_reservation(ui: &Ui) -> f32 {
    ui.spacing().indent + ui.spacing().item_spacing.x
}

pub(in crate::app) fn draw_entry(
    ui: &mut Ui,
    entry: &TagEntry,
    selected: Option<&str>,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    favorite_keys: Option<&HashSet<String>>,
    reserve_disclosure: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    draw_entry_in(
        ui,
        entry,
        None,
        selected,
        show_prefixes,
        double_click_to_open,
        reveal_key,
        favorite_keys,
        reserve_disclosure,
        game,
    )
}

/// A row's name, after its folder path in muted text when it has one. A
/// path too long for the row loses folders from its start, so the folder
/// nearest the name stays readable.
/// The path prefix shown before a name with `room` to spare: the whole path,
/// else the longest tail of it after `…\`, else a bare `…\`, each ending in
/// a separator; `None` when not even that fits.
///
/// Every visible search row asks this every frame, so the candidates are not
/// all built and laid out in turn. Each segment is measured once and the
/// first tail that fits is estimated from their widths; the estimate is
/// then checked against real layouts, stepping either way until the first
/// tail that truly fits is found, so the choice is the one laying out every
/// candidate would make.
fn shown_path_suffix(segments: &[&str], room: f32, measure: impl Fn(&str) -> f32) -> Option<String> {
    let candidate = |skip: usize| -> String {
        match skip {
            0 => format!("{}\\", segments.join("\\")),
            skip if skip < segments.len() => format!("…\\{}\\", segments[skip..].join("\\")),
            _ => "…\\".to_owned(),
        }
    };
    // Candidates run from the whole path (0) to the bare ellipsis (len).
    let last = segments.len();
    let separator = measure("\\");
    let ellipsis = measure("…\\");
    let widths: Vec<f32> = segments.iter().map(|segment| measure(segment)).collect();
    let estimate = |skip: usize| -> f32 {
        let tail: f32 = widths[skip.min(last)..].iter().map(|width| width + separator).sum();
        // `…\` already ends in the separator the bare ellipsis needs.
        if skip == 0 { tail } else { tail + ellipsis }
    };
    let fits = |skip: usize| measure(&candidate(skip)) <= room;
    let mut skip = (0..=last).find(|&skip| estimate(skip) <= room).unwrap_or(last);
    // Back while the one before fits as well, then on until one does.
    while skip > 0 && fits(skip - 1) {
        skip -= 1;
    }
    while skip <= last && !fits(skip) {
        skip += 1;
    }
    (skip <= last).then(|| candidate(skip))
}

pub(in crate::app) fn path_and_name_job(
    ui: &Ui,
    path: Option<&str>,
    name: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    if let Some(path) = path.filter(|path| !path.is_empty()) {
        let measure = |text: &str| {
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), color)
                .size()
                .x
        };
        let room = width - measure(name);
        let segments: Vec<&str> = path
            .trim_end_matches(tag_path::SEPARATOR)
            .split(tag_path::SEPARATOR)
            .collect();
        // With no suffix that fits, a bare `…\` is shown only if it fits too:
        // the name is the part that has to stay readable, and a prefix
        // squeezed in beside a name already too wide takes its room.
        let shown = shown_path_suffix(&segments, room, measure);
        if let Some(shown) = shown {
            job.append(
                &shown,
                0.0,
                egui::TextFormat::simple(font.clone(), subtle_dark()),
            );
        }
    }
    job.append(name, 0.0, egui::TextFormat::simple(font, color));
    job.wrap.max_width = width.max(0.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    job
}

/// [`draw_entry`] for a search result listed away from its folder: `path`
/// leads its name, and its menu can open that folder.
#[allow(clippy::too_many_arguments)]
pub(in crate::app) fn draw_entry_in(
    ui: &mut Ui,
    entry: &TagEntry,
    path: Option<&str>,
    selected: Option<&str>,
    show_prefixes: bool,
    double_click_to_open: bool,
    reveal_key: Option<&str>,
    favorite_keys: Option<&HashSet<String>>,
    reserve_disclosure: bool,
    game: Option<GameId>,
) -> Option<BrowserAction> {
    let leaf_label = tag_path::name(&entry.display_path);
    // Every visible row runs this each frame (the list draws only the rows on
    // screen), so what a row allocates waits until it is needed: the payload
    // until a drag starts, the path until the row is hovered, the label until
    // it is drawn.
    #[cfg(test)]
    TREE_ROWS_LAID_OUT.with(|count| count.set(count.get() + 1));
    let row_size = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
    let (row_rect, _) = ui.allocate_exact_size(row_size, Sense::hover());
    let response = ui.interact(row_rect, ui.make_persistent_id(("browser_tag", &entry.key)), Sense::click_and_drag());
    let browser_selected = select_browser_tag(ui, &response, &entry.key);
    register_browser_name(ui,&entry.key,tag_path::name(&entry.display_path));
    #[cfg(test)]
    TREE_ROW_TOPS.with(|tops| tops.borrow_mut().push((entry.key.clone(), row_rect.top())));
    if response.hovered() {
        // Not `on_hover_text`: an egui tooltip would block the very drag this
        // row exists to start. See `hover_tooltip_beside_pointer`.
        let hover_label = &entry.display_path;
        // Only a hovered row asks for its thumbnail. Every bitmap row laid
        // out used to, which read and decoded every bitmap in an expanded
        // folder.
        match is_bitmap_group(entry.group_tag)
            .then(|| bitmap_hover_texture(ui, entry))
            .flatten()
        {
            Some(Some(texture)) => {
                paint_bitmap_hover_preview(ui, &response, &texture, hover_label)
            }
            // Keep the path tooltip while the preview is loading, and for
            // empty/unsupported bitmaps whose failed decode is cached.
            _ => hover_tooltip_beside_pointer(ui, &response, || hover_label.clone()),
        }
    }
    // The row is a drag source: drag it onto a tag-reference cell to set the
    // reference. Payload is our `DraggedTagRef` (what the ref-cell + shader-row
    // drop targets expect); the row paints a tag icon + a cursor drag-preview.
    // egui takes the payload only on the frame the drag starts.
    // In Flat view the drag carries the selection, to move it onto a folder;
    // a single tag still sets references.
    if response.drag_started() {
        let tag = DraggedTagRef::from_entry(entry, super::selection::drag_kit(ui));
        if !super::drag_move::start(ui, &response, &entry.key, Some(tag.clone())) {
            response.dnd_set_drag_payload(tag);
        }
    }
    if reveal_key == Some(entry.key.as_str()) {
        response.scroll_to_me(reveal_align(ui));
    }
    if ui.is_rect_visible(row_rect) {
        if let Some(shape) = browser_row_hover_shape(ui, &response, row_rect, selected == Some(entry.key.as_str())) {
            ui.painter().add(shape);
        }
        let icon_size = 16.0;
        // Folder headers begin with egui's disclosure column followed by the
        // normal horizontal item gap. Reserve the same blank space for leaves
        // so folder and tag icons form one clean vertical column.
        let disclosure_offset = if reserve_disclosure {
            browser_disclosure_reservation(ui)
        } else {
            0.0
        } + flat_row_content_inset(ui);
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(
                row_rect.left() + disclosure_offset + icon_size * 0.5,
                row_rect.center().y,
            ),
            Vec2::splat(icon_size),
        );
        paint_tag_icon_at(ui, Some(entry.group_tag), game, icon_rect);
        let label = if show_prefixes {
            format!("[tag] {leaf_label}")
        } else {
            leaf_label.to_owned()
        };
        let label_left = row_rect.left() + disclosure_offset + icon_size + 5.0;
        let label_clip = folder_name_clip(ui).intersect(row_rect);
        let color = match browser_modified_tags(ui) {
            Some(modified) if modified.contains_key(&entry.key) => modified_text(),
            _ => text_dark(),
        };
        let job = path_and_name_job(
            ui,
            path,
            &label,
            FontId::proportional(12.5),
            color,
            (label_clip.right() - label_left - 4.0).max(0.0),
        );
        let galley = ui.painter().layout_job(job);
        let label_pos = egui::pos2(label_left, row_rect.center().y - galley.size().y * 0.5);
        ui.painter().with_clip_rect(label_clip).galley(label_pos, galley, color);
        paint_folder_columns(ui, row_rect, Some(entry), None);
        if browser_selected {
            paint_browser_selection_border(ui, row_rect);
        }
    }
    // A Flat view drag names what it carries in its own drag label.
    if response.dragged()
        && !egui::DragAndDrop::has_payload_of_type::<super::drag_move::DraggedItems>(ui.ctx())
        && let Some(pointer_pos) = ui.ctx().pointer_interact_pos()
    {
        egui::Area::new(ui.make_persistent_id(("tag_tree_drag_preview", &entry.key)))
            .order(egui::Order::Tooltip)
            // A fast drag can outrun the preview's stale position and put the
            // pointer inside it; interactable, it would then block the drop
            // target's hit-test at release.
            .interactable(false)
            .fixed_pos(pointer_pos + Vec2::new(12.0, 12.0))
            .show(ui.ctx(), |ui| {
                ui.label(RichText::new(leaf_label).color(text_dark()));
            });
    }
    let open_requested = browser_open_requested(&response, double_click_to_open);
    let mut action = open_requested.then(|| BrowserAction::Select(entry.key.clone()));
    context_menu(&response, |ui| {
        if let Some(menu_action) = draw_tag_context_menu_contents(ui, entry, favorite_keys, false, false) {
            action = Some(menu_action);
        }
        if path.is_some() {
            context_menu_separator(ui);
            if open_tag_folder_menu_item(ui) {
                action = Some(BrowserAction::OpenTagFolder(entry.key.clone()));
            }
        }
    });
    action
}

/// "Open Tag Folder", for a search result shown away from its folder.
pub(in crate::app) fn open_tag_folder_menu_item(ui: &mut Ui) -> bool {
    let clicked = context_menu_button(ui, "Open Tag Folder")
        .on_hover_text("Open the folder this tag is in, in a new folder tab, with the tag selected.")
        .clicked();
    if clicked {
        close_menu(ui);
    }
    clicked
}

/// Record which browser owns the selection a click just made: the folder
/// pane being drawn, or, from the sidebar, no pane (which also drops the
/// pane's remembered selection count).
fn claim_selection_owner(ui: &Ui) {
    let owner = browser_selection_owner_id();
    if browser_is_folder_pane(ui) {
        let drawing = ui.data(|data| data.get_temp::<(KitId, String)>(owner.with("drawing")));
        if let Some(drawing) = drawing {
            ui.data_mut(|data| data.insert_temp(owner.with("pane"), drawing));
        }
    } else {
        ui.data_mut(|data| {
            data.remove::<(KitId, String)>(owner.with("pane"));
            data.remove::<(KitId, usize, usize)>(egui::Id::unique("browser_selection_count"));
        });
    }
}

pub(in crate::app) fn select_browser_tag(ui: &Ui, response: &egui::Response, key: &str) -> bool {
    register_browser_navigation(ui, key, response.id);
    let navigated = browser_navigation_target(ui).is_some_and(|(_, id)| id == response.id);
    if response.clicked() || response.secondary_clicked() || navigated {
        claim_selection_owner(ui);
    }

    let multiple = multi_select(ui, response, key, navigated);
    if response.clicked() || response.secondary_clicked() || navigated {
        if !navigated { browser_navigation_select(ui, response.id); }
        set_browser_selected_tag(ui, Some(key.to_owned()));
        response.request_focus();
        ui.data_mut(|data| data.insert_temp(browser_selection_owner_id(), (response.id, ui.clip_rect())));
        ui.data_mut(|data| data.insert_temp(browser_selection_owner_id().with("popup"), egui::Popup::default_response_id(response)));
        ui.ctx().request_repaint();
        if navigated {
            response.scroll_to_me(None);
            browser_navigation_arrived(ui);
        }
    }
    if response.has_focus() {
        ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, egui::EventFilter {
            vertical_arrows: true, horizontal_arrows: true, escape: true, ..Default::default()
        }));
    }
    multiple.unwrap_or_else(|| browser_selected_tag_is(ui, key)) || response.context_menu_opened()
}

pub(in crate::app) fn paint_browser_selection_border(ui: &Ui, rect: egui::Rect) {
    let mut stroke = ui.visuals().selection.stroke;
    if !selection_is_active(ui) { stroke.color = stroke.color.gamma_multiply(0.4); }
    ui.painter().rect_stroke(
        rect,
        ui.visuals().widgets.hovered.corner_radius,
        stroke,
        egui::StrokeKind::Inside,
    );
}

pub(in crate::app) fn folder_chevron_icon(ui: &mut Ui, openness: f32, response: &egui::Response) {
    let slot = browser_chevron_slot(ui, response);
    let center = slot.center();
    if let Some(cutouts) = folder_chevron_cutouts(ui)
        && let Ok(mut cutouts) = cutouts.lock()
    {
        cutouts.push(slot);
    }
    crate::app::ui_kit::button_icons::paint_disclosure_chevron(ui, center, openness);
}

pub(in crate::app) fn disclosure_triangle_icon(
    ui: &mut Ui,
    open: bool,
    center: egui::Pos2,
    color: Color32,
) {
    let size = 7.0;
    let points = if open {
        vec![
            egui::pos2(center.x - size, center.y - size * 0.4),
            egui::pos2(center.x + size, center.y - size * 0.4),
            egui::pos2(center.x, center.y + size * 0.7),
        ]
    } else {
        vec![
            egui::pos2(center.x - size * 0.4, center.y - size),
            egui::pos2(center.x - size * 0.4, center.y + size),
            egui::pos2(center.x + size * 0.7, center.y),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Load the folders at `paths` in a lazy `tree`, adding their tags to
/// `entries`, and say what happened for the status line: every failure, ahead
/// of a later success that would otherwise hide it, or else what the last
/// load did. With
/// `group_tree`, the Groups view's tree is kept in step with them: only pass
/// it when it has nothing better, since one built from the full tag index
/// already holds every group, and rebuilding it from the handful of lazily
/// loaded entries would cut it down to the folders the user happened to
/// expand. A path no longer in the tree, or already loaded, is skipped.
pub(in crate::app) fn load_lazy_folders(
    tree: &mut TagTree,
    entries: &mut Vec<TagEntry>,
    mut group_tree: Option<&mut TagTree>,
    root: &Path,
    names: &TagNameIndex,
    paths: &[PathBuf],
) -> Option<String> {
    let mut loaded = None;
    let mut failures = Vec::new();
    for path in paths {
        let Some(node) = lazy_node_mut(&mut tree.children, path) else {
            continue;
        };
        if node.entries_loaded {
            continue;
        }
        match load_folder_node_entries(root, node, entries, names) {
            Ok(()) => {
                loaded = Some(format!("Loaded {} tag(s) from {}", node.entries.len(), node.label));
            }
            Err(error) => {
                // Marked loaded, and so left empty: an open folder that stays
                // unloaded is asked for again by every frame that draws it,
                // and each answer repaints, so a failure would retry forever.
                node.entries_loaded = true;
                failures.push(format!("{}: {error}", tag_path::relative_tag_path(&node.rel_path)));
            }
        }
    }
    // Once for the lot rather than per folder: it is built from every entry.
    if loaded.is_some()
        && let Some(group_tree) = group_tree.as_mut()
    {
        **group_tree = crate::core::source::build_group_tree(entries);
    }
    match failures.as_slice() {
        [] => loaded,
        [failure] => Some(format!("Failed to load folder {failure}")),
        _ => Some(format!("Failed to load {} folders: {}", failures.len(), failures.join("; "))),
    }
}

/// The node at `path` among `nodes` and their descendants.
fn lazy_node_mut<'a>(nodes: &'a mut [TagTreeNode], path: &Path) -> Option<&'a mut TagTreeNode> {
    for node in nodes {
        if node.rel_path == path {
            return Some(node);
        }
        if path.starts_with(&node.rel_path) {
            return lazy_node_mut(&mut node.children, path);
        }
    }
    None
}

#[cfg(test)]
mod script_tag_menu_tests {
    use super::*;

    /// The labels the tag menu paints for `entry`.
    fn menu_labels(entry: &TagEntry, in_tag_header: bool) -> Vec<String> {
        menu_labels_drawn(entry, None, in_tag_header, None)
    }

    /// [`menu_labels`] on a browser row, with Favorites offered.
    fn menu_labels_with(entry: &TagEntry, favorites: Option<&HashSet<String>>) -> Vec<String> {
        menu_labels_drawn(entry, favorites, false, None)
    }

    fn menu_labels_drawn(
        entry: &TagEntry,
        favorites: Option<&HashSet<String>>,
        in_tag_header: bool,
        game: Option<GameId>,
    ) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                set_browser_scenario_launch(
                    ui,
                    crate::app::kits::scenario_launch::ScenarioLaunchAvailability {
                        supported: true,
                        ..Default::default()
                    },
                );
                set_browser_game(ui, game);
                let _ = draw_tag_context_menu_contents(ui, entry, favorites, false, in_tag_header);
            });
        });
        tests::painted_texts(&output)
    }

    /// A script tag's menu offers its two tools on a browser row, but not
    /// behind the tag header's "…", where they're already buttons.
    #[test]
    fn a_script_tags_tools_are_on_its_row_menu_but_not_its_header_menu() {
        let script = unnamed_entry_of(*b"hsc*");
        let row = menu_labels_drawn(&script, None, false, Some(GameId::Halo3));
        assert!(row.iter().any(|label| label == "Open in VS Code"), "{row:?}");
        assert!(row.iter().any(|label| label == "Recompile"), "{row:?}");
        // Where the script tools do not work, the row offers neither.
        let halo4 = menu_labels_drawn(&script, None, false, Some(GameId::Halo4));
        assert!(!halo4.iter().any(|label| label == "Open in VS Code" || label == "Recompile"), "{halo4:?}");
        let header = menu_labels_drawn(&script, None, true, Some(GameId::Halo3));
        assert!(!header.iter().any(|label| label == "Open in VS Code" || label == "Recompile"), "{header:?}");
        // Other tags never have them.
        let other = menu_labels(&unnamed_entry_of(*b"bipd"), false);
        assert!(!other.iter().any(|label| label == "Open in VS Code"), "{other:?}");
    }

    /// One tag's top row matches a folder's and a selection's (Rename, Move,
    /// Copy To, Delete); Duplicate is a list item below Favorites.
    #[test]
    fn a_tags_top_row_has_copy_to_and_duplicate_sits_below() {
        let labels = menu_labels(&unnamed_entry_of(*b"bipd"), false);
        let at = |name: &str| labels.iter().position(|label| label == name)
            .unwrap_or_else(|| panic!("{name} missing from {labels:?}"));
        assert!(at("Rename") < at("Move") && at("Move") < at("Copy To") && at("Copy To") < at("Delete"), "{labels:?}");
        assert!(at("Delete") < at("Duplicate"), "{labels:?}");
        let favorites = std::collections::HashSet::new();
        let labels = menu_labels_with(&unnamed_entry_of(*b"bipd"), Some(&favorites));
        let at = |name: &str| labels.iter().position(|label| label == name)
            .unwrap_or_else(|| panic!("{name} missing from {labels:?}"));
        assert!(at("Delete") < at("Add to Favorites") && at("Add to Favorites") < at("Duplicate"), "{labels:?}");
    }

    /// Clicking a tag's Copy To asks for a copy of that one key, as a
    /// selection's does; a Campaign Evolved container tag cannot be copied
    /// to a folder, so its Copy To does nothing.
    #[test]
    fn a_tags_copy_to_dispatches_a_one_key_copy_and_is_off_for_a_container_tag() {
        // Where Copy To is, found on the loose tag's menu: a disabled button
        // need not paint the same, and nothing above the row differs.
        let copy_to_at = std::cell::Cell::new(None::<egui::Pos2>);
        let click_copy_to = |entry: &TagEntry| {
            let ctx = egui::Context::default();
            crate::app::Baboon::configure_context(&ctx);
            let frame = |events| {
                let mut action = None;
                let output = crate::app::run_ui_test(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.set_width(CONTEXT_MENU_WIDTH);
                        // The tag header: there only the entry kind decides.
                        action = draw_tag_context_menu_contents(ui, entry, None, false, true);
                    });
                });
                (output, action)
            };
            let (output, _) = frame(Vec::new());
            let pos = *copy_to_at.get().get_or_insert_with(|| {
                // The four primary buttons are the tall rects of the top row.
                let mut buttons: Vec<egui::Rect> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.rect.height() > 40.0 && rect.rect.height() < 70.0 => Some(rect.rect),
                        _ => None,
                    })
                    .collect();
                buttons.sort_by(|a, b| a.left().total_cmp(&b.left()));
                assert_eq!(buttons.len(), 4, "Rename, Move, Copy To, Delete");
                buttons[2].center()
            });
            copy_to_at.set(Some(pos));
            frame(vec![egui::Event::PointerMoved(pos)]);
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![press(true)]);
            frame(vec![press(false)]).1
        };

        let mut loose = unnamed_entry_of(*b"bipd");
        loose.key = "file:objects/brute/brute.biped".to_owned();
        assert!(
            matches!(
                click_copy_to(&loose),
                Some(BrowserAction::Bulk { ref keys, action: BulkAction::Copy, .. }) if *keys == [loose.key.clone()]
            ),
            "a loose tag's Copy To copies that one key"
        );

        let mut container = unnamed_entry_of(*b"bipd");
        container.key = "ublock:pak:objects/brute/brute.biped".to_owned();
        container.location = crate::core::source::TagEntryLocation::Container {
            container: 0,
            rel_path: "objects/brute/brute.biped".to_owned(),
        };
        assert!(
            !matches!(click_copy_to(&container), Some(BrowserAction::Bulk { .. })),
            "a container tag's Copy To is disabled"
        );
    }

    #[test]
    fn the_script_tools_have_icons() {
        assert!(context_menu_app_icon("Open in VS Code").is_some());
        assert_eq!(context_menu_icon("Recompile"), Some(ButtonIcon::Import));
    }
}
