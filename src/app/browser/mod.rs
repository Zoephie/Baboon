//! The tag browser: the folder and group trees with their filter and menus,
//! the browser panel, what its rows and menus do (opening, copying,
//! favourites, revealing), and the bitmap and model browsers with their
//! thumbnails.

use super::*;
use crate::app::shell::WindowId;
use crate::app::kits::{KitId, KitStamp, KitView};
use crate::app::compare::CompareCommand;
use crate::app::editor::{
    format_tag_reference_input, geometry_import_verb_for_group_name,
    truncate_for_cell,
};
use crate::app::export::is_scenario_group;

mod filter;
mod folder_table;
mod entry_kinds;
mod tree;
mod search_folders;
pub(in crate::app) use search_folders::{search_node_key, SearchFolders};
mod navigation;
pub(in crate::app) mod selection;
mod flat;
pub(in crate::app) mod bulk;
pub(in crate::app) mod bulk_rename;
pub(in crate::app) mod drag_move;
use selection::*;
mod recents;
use recents::draw_recents;
pub(in crate::app) use recents::recent_relative_path;
use navigation::*;
pub(in crate::app) use navigation::invalidate_browser_navigation;

pub(super) use filter::*;
pub(in crate::app) use filter::FilterCache;
pub(super) use folder_table::*;
pub(super) use entry_kinds::*;
pub(super) use tree::*;

/// Which tags in a workspace carry edits that are not written into the game.
///
/// Resolved once per change rather than per frame: mapping a tag key to its
/// entry is a linear scan of the source, so doing it for every modified tag
/// every frame would cost far more than the handful of lookups it represents.
#[derive(Default)]
pub(in crate::app) struct ModifiedTags {
    keys: HashSet<String>,
    /// Every folder above a modified tag, as a lowercased tag path.
    folders: HashSet<String>,
    /// The Groups-view node of every modified tag.
    groups: HashSet<String>,
}

/// A tree node's or display path's folder in the form `folders` keys use.
fn folder_key(path: &str) -> String {
    path.trim_matches(tag_path::SEPARATOR).to_ascii_lowercase()
}

impl ModifiedTags {
    pub(in crate::app) fn contains_key(&self, key: &str) -> bool {
        self.keys.contains(key)
    }

    pub(in crate::app) fn insert(&mut self, entry: &TagEntry) {
        self.keys.insert(entry.key.clone());
        let path = folder_key(&entry.display_path);
        let mut folder = path.as_str();
        while let Some(parent) = tag_path::parent(folder) {
            self.folders.insert(parent.to_owned());
            folder = parent;
        }
        self.groups.insert(crate::core::source::group_tree_label(entry));
    }

    /// Whether anything under this folder (or Groups-view node) is modified.
    ///
    /// Answered from the ancestors recorded when the set was built, which
    /// happens only when it changes. It used to walk the node's subtree, every
    /// frame for every folder header drawn: the top-level folders together
    /// cover the whole source, so any unsaved edit cost a walk of every entry
    /// per frame. It also missed a modified tag inside a folder whose contents
    /// had not been loaded yet.
    pub(in crate::app) fn subtree_has_modified(&self, node: &TagTreeNode) -> bool {
        if self.keys.is_empty() {
            return false;
        }
        self.folders
            .contains(&folder_key(&tag_path::relative_tag_path(&node.rel_path)))
            || self.groups.contains(&node.label)
    }
}

/// egui-memory slot holding the browser's modified set for the kit currently
/// being drawn. Kept here rather than threaded through the tree's dozen
/// drawing functions: the browsers draw one after another, so the value in
/// memory while a kit's tree is drawn is that kit's own — the same mechanism
/// the Find highlighter uses to reach individual field cells.
pub(in crate::app) fn modified_tags_id() -> egui::Id {
    egui::Id::unique("browser_modified_tags")
}

pub(in crate::app) fn set_browser_modified_tags(ui: &Ui, modified: std::sync::Arc<ModifiedTags>) {
    ui.data_mut(|data| data.insert_temp(modified_tags_id(), modified));
}

pub(in crate::app) fn browser_modified_tags(ui: &Ui) -> Option<std::sync::Arc<ModifiedTags>> {
    ui.data(|data| data.get_temp::<std::sync::Arc<ModifiedTags>>(modified_tags_id()))
}

// Each browser publishes its own selection while it draws, then saves it back
// to its view state. This is independent of the active editor document.
pub(in crate::app) fn set_browser_selected_tag(ui: &Ui, key: Option<String>) {
    ui.data_mut(|data| data.insert_temp(egui::Id::unique("browser_selected_tag"), key));
}

pub(in crate::app) fn browser_selected_tag(ui: &Ui) -> Option<String> {
    ui.data(|data| data.get_temp::<Option<String>>(egui::Id::unique("browser_selected_tag"))).flatten()
}

/// Whether `key` is the selected tag, compared where it is stored: every
/// visible row asks each frame, and reading it out cloned the key per row.
pub(in crate::app) fn browser_selected_tag_is(ui: &Ui, key: &str) -> bool {
    ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Option<String>>(egui::Id::unique("browser_selected_tag"))
            .as_deref()
            == Some(key)
    })
}

fn browser_selection_owner_id() -> egui::Id {
    egui::Id::unique("browser_selection_owner")
}

fn favorite_folders_id() -> egui::Id {
    egui::Id::unique("browser_favorite_folders")
}

pub(in crate::app) fn set_browser_favorite_folders(
    ui: &Ui,
    folders: Option<std::sync::Arc<Vec<PathBuf>>>,
) {
    ui.data_mut(|data| data.insert_temp(favorite_folders_id(), folders));
}

pub(in crate::app) fn browser_favorite_folders(ui: &Ui) -> Option<std::sync::Arc<Vec<PathBuf>>> {
    ui.data(|data| data.get_temp::<Option<std::sync::Arc<Vec<PathBuf>>>>(favorite_folders_id()))
        .flatten()
}

fn folder_pane_browser_id() -> egui::Id {
    egui::Id::unique("browser_is_folder_pane")
}

pub(in crate::app) fn set_browser_is_folder_pane(ui: &Ui, is_folder_pane: bool) {
    ui.data_mut(|data| data.insert_temp(folder_pane_browser_id(), is_folder_pane));
}

pub(in crate::app) fn browser_is_folder_pane(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp(folder_pane_browser_id()).unwrap_or(false))
}

/// Browser keys of the container tags this installation created by duplicating,
/// published the same way and for the same reason as the modified set.
///
/// Only these may be deleted: once a copy is in the pak it is indistinguishable
/// from a tag the game shipped, so the enablement has to come from Baboon's own
/// ledger rather than from anything in the container.
fn deletable_keys_id() -> egui::Id {
    egui::Id::unique("browser_deletable_keys")
}

pub(in crate::app) fn set_browser_deletable_keys(ui: &Ui, keys: std::sync::Arc<HashSet<String>>) {
    ui.data_mut(|data| data.insert_temp(deletable_keys_id(), keys));
}

pub(in crate::app) fn browser_deletable_keys(ui: &Ui) -> Option<std::sync::Arc<HashSet<String>>> {
    ui.data(|data| data.get_temp::<std::sync::Arc<HashSet<String>>>(deletable_keys_id()))
}

/// Game id of the kit currently being drawn, published the same way and for the
/// same reason as the modified set: menu items that only apply to one game need
/// it, and the tree's drawing functions have no other route to it.
fn browser_game_id() -> egui::Id {
    egui::Id::unique("browser_game_id")
}

pub(in crate::app) fn set_browser_game(ui: &Ui, game: Option<GameId>) {
    ui.data_mut(|data| data.insert_temp(browser_game_id(), game));
}

fn browser_game(ui: &Ui) -> Option<GameId> {
    ui.data(|data| data.get_temp::<Option<GameId>>(browser_game_id()))
        .flatten()
}

pub(in crate::app) fn browser_game_is_campaign_evolved(ui: &Ui) -> bool {
    browser_game(ui).is_some_and(GameId::is_campaign_evolved)
}

/// Whether the loaded game's bitmap tags keep the source image they were
/// imported from. Halo CE and Halo 2 keep it as a compressed color plate (1817 of
/// the 1818 stock CE bitmaps, 4067 of the 4184 H2 ones). Halo 3 onward has a
/// `source data` field instead, empty in all 11161 stock Halo 3 bitmaps, so
/// there is nothing to recover there.
pub(in crate::app) fn bitmaps_keep_source_images(game: GameId) -> bool {
    matches!(game, GameId::HaloCe | GameId::Halo2)
}

/// [`bitmaps_keep_source_images`] for the game the browser is drawing.
pub(in crate::app) fn browser_game_keeps_bitmap_sources(ui: &Ui) -> bool {
    browser_game(ui).is_some_and(bitmaps_keep_source_images)
}

fn browser_sound_language_id() -> egui::Id {
    egui::Id::unique("browser_sound_language")
}

/// Publish the shared sound player's last-selected language for browser menus.
/// `None` is the game's preferred English bank; name it rather than exposing
/// the implementation term "Default" in an extraction command.
pub(in crate::app) fn set_browser_sound_language(
    ui: &Ui,
    game: Option<GameId>,
    language: Option<&str>,
) {
    let label = sound_language_label(game, language);
    ui.data_mut(|data| data.insert_temp(browser_sound_language_id(), label));
}

fn sound_language_label(game: Option<GameId>, language: Option<&str>) -> String {
    match language {
        Some(language) => crate::app::editor::language_label(language),
        None if matches!(game, Some(GameId::Halo4) | Some(GameId::Halo2Amp)) => {
            "English (US)".to_owned()
        }
        None => "English".to_owned(),
    }
}

pub(in crate::app) fn browser_sound_language(ui: &Ui) -> String {
    ui.data(|data| data.get_temp::<String>(browser_sound_language_id()))
        .unwrap_or_else(|| "English".to_owned())
}

fn browser_sound_language_source_id() -> egui::Id {
    egui::Id::unique("browser_sound_language_source")
}

/// Publish what the extract menus need to ask about localized banks: the game and
/// its tags root. Not the answer.
///
/// This used to scan and publish the count, on every frame of every browser pane --
/// a `read_dir` per pane per frame for Halo 3, and for Halo 4 and Halo 2 Anniversary a
/// `read_dir` plus one per subfolder (the audit's WP04b-01). The answer is now asked
/// where it is used, through the same once-a-second cache the sound players use and
/// keyed by `(game, tags_root)`, so a pane's count comes from that kit's own
/// directory -- the two kits cannot serve each other's scan -- and nothing walks the
/// bank folder more than once a second. Which kit a pane is drawing is still the
/// published pair, which is what this row asked for; making that per-pane is a
/// different question with the same shape as the rest of the browser's published
/// state.
pub(in crate::app) fn set_browser_sound_language_source(
    ui: &Ui,
    game: Option<GameId>,
    tags_root: Option<&Path>,
) {
    let source = game.zip(tags_root).map(|(game, root)| (game, root.to_path_buf()));
    ui.data_mut(|data| data.insert_temp(browser_sound_language_source_id(), source));
}

/// How many localized bank sets this browser's kit has installed. The count
/// is unknown until the first scan answers, or if the game has no bank languages.
pub(in crate::app) fn browser_sound_available_languages(ui: &Ui) -> Option<usize> {
    let (game, tags_root) = ui
        .data(|data| data.get_temp::<Option<(GameId, PathBuf)>>(browser_sound_language_source_id()))
        .flatten()?;
    if !crate::app::editor::sound_languages_are_bank_installed(Some(game)) {
        return None;
    }
    crate::app::editor::scanned_sound_languages(ui.ctx(), Some(game), &tags_root)
        .map(|languages| languages.len())
}

fn browser_entries_scanning_id() -> egui::Id {
    egui::Id::unique("browser_entries_scanning")
}

pub(in crate::app) fn set_browser_entries_scanning(ui: &Ui, scanning: bool) {
    ui.data_mut(|data| data.insert_temp(browser_entries_scanning_id(), scanning));
}

pub(in crate::app) fn browser_entries_scanning(ui: &Ui) -> bool {
    ui.data(|data| {
        data.get_temp(browser_entries_scanning_id())
            .unwrap_or(false)
    })
}

fn browser_loose_source_id() -> egui::Id {
    egui::Id::unique("browser_loose_source")
}

pub(in crate::app) fn set_browser_loose_source(ui: &Ui, loose: bool) {
    ui.data_mut(|data| data.insert_temp(browser_loose_source_id(), loose));
}

pub(in crate::app) fn browser_loose_source(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp(browser_loose_source_id()).unwrap_or(false))
}

/// The data folder of the kit being drawn, from its chosen layout, published
/// beside its tags folder for the row menu's Open in VS Code.
fn browser_data_root_id() -> egui::Id {
    egui::Id::unique("browser_data_root")
}

pub(in crate::app) fn set_browser_data_root(ui: &Ui, data_root: Option<PathBuf>) {
    ui.data_mut(|data| data.insert_temp(browser_data_root_id(), data_root));
}

pub(in crate::app) fn browser_data_root(ui: &Ui) -> Option<PathBuf> {
    ui.data(|data| data.get_temp(browser_data_root_id())).flatten()
}

/// What the kit currently being drawn can launch a scenario in, published the
/// same way and for the same reason as the modified set: the row menu offers
/// Sapien and tag_test, and the tree's drawing functions have no other route to
/// the executables on disk.
fn scenario_launch_id() -> egui::Id {
    egui::Id::unique("browser_scenario_launch")
}

pub(in crate::app) fn set_browser_scenario_launch(
    ui: &Ui,
    availability: crate::app::kits::scenario_launch::ScenarioLaunchAvailability,
) {
    ui.data_mut(|data| data.insert_temp(scenario_launch_id(), availability));
}

pub(in crate::app) fn browser_scenario_launch(
    ui: &Ui,
) -> crate::app::kits::scenario_launch::ScenarioLaunchAvailability {
    ui.data(|data| {
        data.get_temp::<crate::app::kits::scenario_launch::ScenarioLaunchAvailability>(scenario_launch_id())
    })
    .unwrap_or_default()
}

/// The kit facts a tag's menu reads: which game, what it can launch a
/// scenario in, which container tags may be deleted, the sound language and
/// where its banks are, the data folder, whether it is a loose folder and
/// whether it is scanning. Built for one kit and published before that kit's
/// tag menus draw.
///
/// The tag header's "Other tag actions" menu is built by the same function
/// as the browser's row menu, which reads these from egui memory. Only the
/// browsers published them, so a header menu showed whatever the last browser
/// drawn (any kit, any tile) had published: another kit's Sapien and Tag Test,
/// deletable keys and languages. The header now publishes its own kit's.
pub(in crate::app) struct TagMenuContext {
    game: Option<GameId>,
    scenario_launch: crate::app::kits::scenario_launch::ScenarioLaunchAvailability,
    deletable: std::sync::Arc<HashSet<String>>,
    sound_language: Option<String>,
    tags_root: Option<PathBuf>,
    data_root: Option<PathBuf>,
    loose: bool,
    scanning: bool,
}

impl TagMenuContext {
    /// Kit `kit_index`'s facts, with its view's deletable keys and the sound
    /// player's language. The executables are probed through the cached file
    /// check: this runs every frame.
    pub(in crate::app) fn for_kit(
        ctx: &egui::Context,
        model: &crate::app::Model,
        kit_index: usize,
        deletable: std::sync::Arc<HashSet<String>>,
        sound_language: Option<&str>,
    ) -> Self {
        let kit = &model.kits[kit_index];
        let source = kit.source.as_ref();
        Self {
            game: source.and_then(|source| source.game),
            scenario_launch: source
                .map(|source| {
                    crate::app::kits::scenario_launch::scenario_launch_availability_with(source, |path| {
                        crate::app::ui_kit::file_cache::is_file_cached(ctx, path)
                    })
                })
                .unwrap_or_default(),
            deletable,
            sound_language: sound_language.map(str::to_owned),
            tags_root: source.and_then(|source| source.source.loose_root().map(Path::to_path_buf)),
            data_root: model.kit_layout_for(kit_index).map(|layout| layout.data),
            loose: source.is_some_and(|source| source.source.is_loose_folder()),
            scanning: kit.scanning_entries,
        }
    }

    /// Publish these for the menus drawn next.
    pub(in crate::app) fn publish(&self, ui: &Ui) {
        set_browser_game(ui, self.game);
        set_browser_scenario_launch(ui, self.scenario_launch);
        set_browser_deletable_keys(ui, std::sync::Arc::clone(&self.deletable));
        set_browser_sound_language(ui, self.game, self.sound_language.as_deref());
        set_browser_sound_language_source(ui, self.game, self.tags_root.as_deref());
        set_browser_data_root(ui, self.data_root.clone());
        set_browser_loose_source(ui, self.loose);
        set_browser_entries_scanning(ui, self.scanning);
    }
}

pub(in crate::app) use crate::app::ui_kit::style::{
    added_text, added_wash, modified_text, removed_text, removed_wash,
};

pub(in crate::app) mod panel;
pub(in crate::app) use panel::{draw_folder_browser_pane, draw_kit_browser};
pub(in crate::app) mod actions;
pub(in crate::app) mod bitmap_browser;
pub(in crate::app) use bitmap_browser::*;
pub(in crate::app) mod model_browser;
pub(in crate::app) use model_browser::*;
pub(in crate::app) mod thumbnail_library;
pub(in crate::app) use thumbnail_library::*;
pub(in crate::app) mod thumbnails;
pub(in crate::app) use thumbnails::*;
pub(in crate::app) mod state;
pub(in crate::app) use state::*;
pub(in crate::app) mod keyword_manager;
pub(in crate::app) use keyword_manager::KeywordManager;
pub(in crate::app) mod keyword_bar;

/// One window's view of a kit's browser: how it lists the kit's tags (mode,
/// order, filter, search), what it has selected, and what it is revealing.
/// Each window that shows the kit has its own, so browsing in one leaves the
/// others alone.
#[derive(Default)]
pub(in crate::app) struct BrowserView {
    /// Tag key or `folder_pane_key` selected independently of the editor tabs.
    pub(in crate::app) selected_tag: Option<String>,
    /// How this browser lists tags, and in what order. Per kit (and window)
    /// because the useful view differs by game — a folder-organized editing
    /// kit reads best as Folders while a container source reads best as
    /// Groups — and two browsers are on screen at once in a split. New kits
    /// start from the saved [`Baboon::default_browser_mode`], so a single
    /// workspace behaves exactly as it did when this was one application-wide
    /// setting.
    pub(in crate::app) mode: BrowserMode,
    pub(in crate::app) sort: BrowserSort,
    pub(in crate::app) filter: String,
    /// Keyword pills in the search box: each must be on a match exactly.
    pub(in crate::app) keyword_terms: Vec<String>,
    pub(in crate::app) filter_cache: FilterCache,
    /// Which of the search's result folders are open.
    pub(in crate::app) search_folders: SearchFolders,
    /// View → Collapse All, for the next draw.
    pub(in crate::app) collapse_all: bool,
    /// What the search box matches: tag names, folder names, keywords.
    pub(in crate::app) search_scope: BrowserSearchScope,
    /// The current tag or folder the tree last followed, as
    /// [`current_browser_item`] names it, when automatic reveal is enabled.
    pub(in crate::app) followed_item: Option<String>,
    /// A tag or folder waiting to be revealed in this tree. Per kit and
    /// window: one kit's reveal, waiting on folder loads, must not stop
    /// another from following its active tab, and it goes when the kit closes.
    pub(in crate::app) reveal_target: Option<RevealRequest>,
}

impl BrowserView {
    /// The view a window's browser of the kit starts with: as `self` lists
    /// and selects, with nothing cached, folded open or waiting to reveal.
    fn copy_for_new_window(&self) -> Self {
        Self {
            selected_tag: self.selected_tag.clone(),
            mode: self.mode,
            sort: self.sort,
            filter: self.filter.clone(),
            keyword_terms: self.keyword_terms.clone(),
            search_scope: self.search_scope,
            ..Self::default()
        }
    }
}

/// A kit's browser: each window's view of it, and what every view marks and
/// docks — the modified, deletable and favourite sets, each with what it was
/// built from, and the docked folder browsers (each a pane, in one window).
pub(in crate::app) struct KitBrowser {
    pub(in crate::app) recent_entries: Vec<TagEntry>,
    /// Each window's view. Always holds `home`'s: reach it through
    /// [`Self::view`] and [`Self::home_view`] rather than directly.
    pub(in crate::app) views: std::collections::BTreeMap<WindowId, BrowserView>,
    /// The window whose view an action without a window of its own reads and
    /// changes (a jump, a reveal, a menu pick): the one the kit was last acted
    /// on in, set with the tag layouts' home.
    pub(in crate::app) home: WindowId,
    /// Docked folder browsers, keyed by their synthetic tag-tree pane key.
    pub(in crate::app) folder_browsers: HashMap<String, FolderBrowserState>,
    /// Which tags the browser should mark as modified, and the signature the
    /// set was built from. Rebuilt only when that signature changes: resolving
    /// a tag key to its entry is a linear scan of the source, so doing it for
    /// every dirty tag every frame would cost far more than the handful of
    /// lookups it represents.
    pub(in crate::app) modified_tags: std::sync::Arc<ModifiedTags>,
    /// A hash of the dirty keys, stashed identities and generation the set was
    /// built from; `None` until the first build, or to force the next one.
    pub(in crate::app) modified_signature: Option<u64>,
    /// Browser keys this workspace may delete, and the generation they were
    /// resolved at. Recomputed only when the generation moves: answering it
    /// walks every entry and stats each container's backups, which is far too
    /// much to repeat for every frame the browser draws.
    pub(in crate::app) deletable_keys: std::sync::Arc<HashSet<String>>,
    pub(in crate::app) deletable_keys_generation: Option<u64>,
    /// The container provenance `deletable_keys` was last resolved from,
    /// read again only when a file it comes from moves.
    pub(in crate::app) deletable_provenance: crate::app::tag_ops::delete::ProvenanceCache,
}

impl Default for KitBrowser {
    /// A browser with the first window's view, in the default listing.
    fn default() -> Self {
        let home = WindowId(0);
        Self {
            recent_entries: Vec::new(),
            views: std::collections::BTreeMap::from([(home, BrowserView::default())]),
            home,
            folder_browsers: HashMap::new(),
            modified_tags: Default::default(),
            modified_signature: None,
            deletable_keys: Default::default(),
            deletable_keys_generation: None,
            deletable_provenance: Default::default(),
        }
    }
}


impl KitBrowser {
    pub(in crate::app) fn remap_tag_selection(&mut self, mut map: impl FnMut(&str) -> Option<String>) {
        for selected in self.views.values_mut().map(|view| &mut view.selected_tag)
            .chain(self.folder_browsers.values_mut().map(|pane| &mut pane.selected_tag))
        {
            if let Some(key) = selected.as_deref()
                && let Some(new_key) = map(key)
            {
                *selected = Some(new_key);
            }
        }
    }

    /// A browser opening in this view, with nothing filtered or cached yet.
    pub(in crate::app) fn new(
        mode: BrowserMode,
        sort: BrowserSort,
        search_scope: BrowserSearchScope,
    ) -> Self {
        let mut browser = Self::default();
        let view = browser.home_view_mut();
        view.mode = mode;
        view.sort = sort;
        view.search_scope = search_scope;
        browser
    }

    /// Make `window` the home, giving it a view (a copy of the current home's)
    /// if it has none.
    pub(in crate::app) fn set_home(&mut self, window: WindowId) {
        self.view_mut(window);
        self.home = window;
    }

    /// The home window's view.
    pub(in crate::app) fn home_view(&self) -> &BrowserView {
        &self.views[&self.home]
    }

    pub(in crate::app) fn home_view_mut(&mut self) -> &mut BrowserView {
        self.views.get_mut(&self.home).expect("a kit's browser holds its home window's view")
    }

    /// `window`'s view; the home's, until it has one of its own.
    pub(in crate::app) fn view(&self, window: WindowId) -> &BrowserView {
        self.views.get(&window).unwrap_or_else(|| self.home_view())
    }

    /// `window`'s view, made as a copy of the home's if it has none yet.
    pub(in crate::app) fn view_mut(&mut self, window: WindowId) -> &mut BrowserView {
        if !self.views.contains_key(&window) {
            let copy = self.home_view().copy_for_new_window();
            self.views.insert(window, copy);
        }
        self.views.get_mut(&window).expect("just inserted")
    }

    /// Every window's view.
    pub(in crate::app) fn views(&self) -> impl Iterator<Item = &BrowserView> {
        self.views.values()
    }

    /// Every window's view.
    pub(in crate::app) fn views_mut(&mut self) -> impl Iterator<Item = &mut BrowserView> {
        self.views.values_mut()
    }

    /// Forget `window`'s view (the window closed, or the kit left it). The
    /// home's stays.
    pub(in crate::app) fn forget_window(&mut self, window: WindowId) {
        if window != self.home {
            self.views.remove(&window);
        }
    }

    /// Keep docked folder browsers' pane keys, layout and view preferences
    /// while the folders they show are renamed or moved from `old` to `new`.
    pub(in crate::app) fn remap_folder_browser_paths(&mut self, old: &Path, new: &Path) {
        for pane in self.folder_browsers.values_mut() {
            if let Ok(suffix) = pane.rel_path.strip_prefix(old) {
                pane.rel_path = new.join(suffix);
                pane.label = pane
                    .rel_path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
            }
        }
    }
}

/// What the browser can be asked to do.
pub(in crate::app) enum BrowserCommand {
    BulkConfirmed(bulk::BulkRequest),
    ApplyBulkRename {save:bool},
    /// A browser action raised in `kit`'s workspace, which becomes active
    /// first: the action addresses the active kit.
    Action { kit: KitId, action: BrowserAction },
    /// Give the tag at `key` in `kit` a keyword.
    AddKeyword {
        kit: KitId,
        key: String,
        keyword: String,
    },
    /// Take a keyword off the tag at `key` in `kit`.
    RemoveKeyword {
        kit: KitId,
        key: String,
        keyword: String,
    },
    /// Show the active kit's tags and folders carrying a keyword.
    SearchKeyword(String),
    /// Manage Keywords: move the keyword at `from` to `to` in the order.
    MoveKeyword { from: usize, to: usize },
    /// Manage Keywords: a keyword's colour; `None` is the neutral pill.
    SetKeywordColour {
        keyword: String,
        colour: Option<crate::core::keyword_catalog::KeywordColour>,
    },
    /// Manage Keywords' Add New Keyword.
    NewKeyword(String),
    /// Manage Keywords' Rename; asks first when it merges two keywords.
    RenameKeyword { old: String, new: String },
    /// Manage Keywords' Delete; asks first when anything carries it.
    DeleteKeyword(String),
    /// A confirmed merge (`new`) or delete (`None`), in every game.
    ChangeKeywordEverywhere { old: String, new: Option<String> },
    /// Load the folders at `paths` in one of `kit`'s lazy loose-folder trees,
    /// which a browser drew open before they had loaded.
    LoadFolders {
        kit: KitId,
        tree: LazyTree,
        paths: Vec<PathBuf>,
    },
    /// Index every tag in `kit`'s loose folder, for a view that needs them all.
    ScanAllEntries { kit: KitId },
    /// What a cell of one of `kit`'s thumbnail libraries asked for.
    LibraryCell {
        kit: KitId,
        library: Library,
        action: CellAction,
    },
}

impl Baboon {
    pub(in crate::app) fn apply_browser_command(&mut self, command: BrowserCommand, ctx: &egui::Context) {
        match command {
            BrowserCommand::ApplyBulkRename {save} => self.apply_bulk_rename(save,ctx),
            BrowserCommand::BulkConfirmed(request) => self.run_browser_bulk(request,true,ctx),
            BrowserCommand::Action { kit, action } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.focus_kit(index);
                    self.handle_browser_action(action, ctx.clone());
                }
            }
            BrowserCommand::AddKeyword { kit, key, keyword } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.model.kits[index].keywords.add(&key, &keyword);
                    // Spelled as typed in the shared list, if it's new.
                    self.model.keyword_catalog_mut().ensure(&keyword);
                }
            }
            BrowserCommand::SearchKeyword(keyword) => self.search_keyword(&keyword, ctx),
            BrowserCommand::MoveKeyword { from, to } => self.model.keyword_catalog_mut().move_to(from, to),
            BrowserCommand::SetKeywordColour { keyword, colour } => {
                self.model.keyword_catalog_mut().set_colour(&keyword, colour);
            }
            BrowserCommand::NewKeyword(name) => {
                if !self.model.keyword_catalog_mut().ensure(&name) {
                    self.model.warning(format!(
                        "\u{201c}{}\u{201d} is already a keyword",
                        self.model.keyword_catalog.display(&name)
                    ));
                }
            }
            BrowserCommand::RenameKeyword { old, new } => self.rename_keyword(&old, &new),
            BrowserCommand::DeleteKeyword(keyword) => self.delete_keyword(&keyword),
            BrowserCommand::ChangeKeywordEverywhere { old, new } => {
                self.change_keyword_everywhere(&old, new.as_deref());
            }
            BrowserCommand::LoadFolders { kit, tree, paths } => self.load_browser_folders(kit, tree, &paths),
            BrowserCommand::ScanAllEntries { kit } => {
                // Scanned in place: a pane asking for its kit's index must
                // not take the focus from the kit the user is working in.
                // Not again at the generation a scan already failed at: these
                // requests come every frame from whatever pane needs the index.
                if let Some(index) = self.model.kit_index(kit)
                    && self.model.kits[index].index_jobs
                        .scan_failure_at(self.model.kits[index].generation)
                        .is_none()
                {
                    self.begin_scan_all_entries_in(index, &ctx.clone(), "Indexing tags...");
                }
            }
            BrowserCommand::LibraryCell { kit, library, action } => {
                let Some(index) = self.model.kit_index(kit) else {
                    return;
                };
                // Each acts on the active kit, so this one first.
                self.focus_kit(index);
                match (library, action) {
                    (_, CellAction::BrowserAction(action)) => self.handle_browser_action(action, ctx.clone()),
                    (Library::Bitmaps, CellAction::Open(key)) => self.select_entry(key, &ctx.clone()),
                    // Opens a native folder picker, which blocks until it is
                    // answered: not something to do part-way through a draw.
                    (Library::Bitmaps, CellAction::MenuAction(key)) => {
                        self.begin_extract_bitmap(&key, &ctx.clone())
                    }
                    // A model opens the `.model` that owns it, or the render
                    // model itself when the kit has none; the right-click item
                    // opens the clicked tag with no resolution.
                    (Library::Models, CellAction::Open(key)) => {
                        let open = self.model.resolve_model_browser_open(index, &key);
                        self.select_entry(open, &ctx.clone());
                    }
                    (Library::Models, CellAction::MenuAction(key)) => self.select_entry(key, &ctx.clone()),
                }
            }
            BrowserCommand::RemoveKeyword { kit, key, keyword } => {
                if let Some(index) = self.model.kit_index(kit) {
                    self.model.kits[index].keywords.remove(&key, &keyword);
                }
            }
        }
    }
}

/// The Groups tree a lazy folder load keeps in step, only while there is no
/// full index: once one exists the Groups tree is built from it, and folding
/// lazily loaded entries in as well emptied its groups.
fn lazy_group_tree<'a>(all_entries: &[TagEntry], group_tree: &'a mut TagTree) -> Option<&'a mut TagTree> {
    all_entries.is_empty().then_some(group_tree)
}

/// Which of a kit's lazy loose-folder trees a folder belongs to.
pub(in crate::app) enum LazyTree {
    /// The sidebar's, the source's own tree.
    Source,
    /// A docked folder pane's, by its pane key.
    Pane(String),
}

impl Baboon {
    /// Load folders a browser drew open before they had loaded.
    fn load_browser_folders(&mut self, kit: KitId, tree: LazyTree, paths: &[PathBuf]) {
        let Some(index) = self.model.kit_index(kit) else {
            return;
        };
        let kit = &mut self.model.kits[index];
        let view = &mut self.views[kit.id];
        let Some(source) = kit.source.as_mut() else {
            return;
        };
        let Some(root) = source.source.loose_root() else {
            return;
        };
        let root = root.to_path_buf();
        // Borrowed beside the fields it is passed with, not cloned: two maps
        // of group names copied on every folder expand.
        let LoadedSourceData { tree: source_tree, entries, group_tree, names, all_entries, .. } = source;
        let status = match tree {
            LazyTree::Source => {
                // The Groups view's tree is kept in step only while nothing
                // better exists: see `load_lazy_folders`.
                load_lazy_folders(source_tree, entries, lazy_group_tree(all_entries, group_tree), &root, names, paths)
            }
            // A pane's Groups view is rebuilt from the full index; nothing to
            // keep in step.
            LazyTree::Pane(key) => match view.browser.folder_browsers.get_mut(&key) {
                Some(pane) => load_lazy_folders(&mut pane.tree, entries, None, &root, names, paths),
                None => None,
            },
        };
        if let Some(status) = status {
            self.model.info(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pane's request for the full index is not honoured again at the
    /// generation a scan already failed at, so a failing scan does not
    /// restart every frame and bury its error.
    #[test]
    fn a_failed_scan_is_not_restarted_at_the_same_generation() {
        let kit = crate::app::loose_fixture::LooseKit::new("scan-failed", "halo3_mcc");
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let id = app.model.kits[0].id;
        let generation = app.model.kits[0].generation;
        app.model.kits[0].index_jobs.scan_failed = Some((generation, "unreadable".to_owned()));
        app.apply_browser_command(BrowserCommand::ScanAllEntries { kit: id }, &egui::Context::default());
        assert!(!app.model.kits[0].scanning_entries);
        assert_eq!(app.model.kits[0].generation, generation);
        // And a pane waiting on the index shows the error, not "Indexing…".
        let failure = app.model.kits[0].index_jobs.scan_failure_at(generation);
        assert_eq!(
            panel::index_wait_label(failure, "Indexing tags…"),
            "Indexing failed: unreadable. Refresh (F5) to try again."
        );
        assert_eq!(panel::index_wait_label(None, "Indexing tags…"), "Indexing tags…");
    }

    /// A lazy folder load hands it the Groups tree only while the kit has no
    /// full index, whose own Groups tree it would otherwise disturb.
    #[test]
    fn a_lazy_load_keeps_the_group_tree_only_without_a_full_index() {
        let mut group_tree = TagTree::default();
        assert!(lazy_group_tree(&[], &mut group_tree).is_some());
        let indexed = [TagEntry {
            key: "file:a.bitmap".to_owned(),
            display_path: "a.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: crate::core::source::TagEntryLocation::LooseFile(std::path::PathBuf::from("a.bitmap")),
        }];
        assert!(lazy_group_tree(&indexed, &mut group_tree).is_none());
    }

    /// The browser's language count is the players' cached scan rather than a
    /// per-frame directory walk, and a game that keeps its languages in the tag
    /// reports no count at all, so its menus are not gated on a zero (WP04b-01).
    #[test]
    fn the_browser_counts_languages_without_scanning_every_frame() {
        let base = crate::core::test_kits::unique_temp_dir("browser-language-count");
        let kit = base.join("H3EK");
        let root = kit.join("tags");
        let banks = kit.join("fmod").join("pc");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&banks).unwrap();
        std::fs::write(banks.join("english.fsb"), []).unwrap();
        std::fs::write(banks.join("french.fsb"), []).unwrap();

        let ctx = crate::app::loose_fixture::ctx();
        let pane = |time: f64, game: GameId, shown_root: &std::path::Path| -> Option<usize> {
            let root = shown_root.to_path_buf();
            let cell = std::sync::Arc::new(std::sync::Mutex::new(None));
            let out = cell.clone();
            crate::app::run_ui_test(
                &ctx,
                crate::app::loose_fixture::screen(Vec::new(), time),
                move |ui| {
                    set_browser_sound_language_source(ui, Some(game), Some(&root));
                    // The menu starts the scan. Wait only for work it asked for,
                    // so an unexpected second scan cannot hide behind a cached count.
                    let before = browser_sound_available_languages(ui);
                    if crate::app::editor::sound_languages_are_bank_installed(Some(game)) {
                        let _ = crate::app::editor::wait_for_sound_language_scan(ui.ctx(), Some(game), &root);
                    }
                    let count = browser_sound_available_languages(ui);
                    if time == 0.0 {
                        assert!(before.is_none() || before == count, "the menu guessed a count before the scan");
                    }
                    *out.lock().unwrap() = Some(count);
                },
            );
            (*cell.lock().unwrap()).flatten()
        };

        assert_eq!(pane(0.0, GameId::Halo3, &root), Some(2));
        std::fs::write(banks.join("japanese.fsb"), []).unwrap();
        assert_eq!(
            pane(0.2, GameId::Halo3, &root),
            Some(2),
            "the pane went back to the disk on its second frame"
        );
        assert_eq!(pane(2.0, GameId::Halo3, &root), Some(3));
        // Campaign Evolved names its languages in the tag; a bank scan would read
        // zero there, and the extract menus would disable themselves.
        assert_eq!(pane(3.0, GameId::CampaignEvolved, &root), None);
        assert_eq!(pane(3.0, GameId::HaloCe, &root), None);
        let _ = std::fs::remove_dir_all(&base);
    }


    fn node(rel_path: &str, label: &str) -> TagTreeNode {
        TagTreeNode {
            label: label.to_owned(),
            rel_path: PathBuf::from(rel_path),
            children: Vec::new(),
            children_loaded: false,
            entries: Vec::new(),
            entries_loaded: false,
            pending: false,
        }
    }

    /// A header is marked modified from the set's own record of ancestors,
    /// without walking its subtree (which also found nothing in a folder whose
    /// contents had not been loaded).
    #[test]
    fn folder_and_group_headers_know_they_hold_an_edit() {
        let mut modified = ModifiedTags::default();
        modified.insert(&TagEntry {
            key: "file:rifle".to_owned(),
            display_path: "objects\\Weapons\\rifle.weapon".to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
            group_name: Some("weapon".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from("rifle.weapon")),
        });

        assert!(modified.subtree_has_modified(&node("objects", "objects")));
        assert!(
            modified.subtree_has_modified(&node("objects\\weapons", "weapons")),
            "unloaded, any case"
        );
        assert!(
            modified.subtree_has_modified(&node("weapon weap", "weapon weap")),
            "its Groups node"
        );
        assert!(!modified.subtree_has_modified(&node("levels", "levels")));
        assert!(
            !modified.subtree_has_modified(&node("weapons", "weapons")),
            "not a same-named folder elsewhere"
        );
        assert!(!ModifiedTags::default().subtree_has_modified(&node("objects", "objects")));
    }

    #[test]
    fn extraction_names_the_games_default_language() {
        assert_eq!(sound_language_label(Some(GameId::Halo3), None), "English");
        assert_eq!(
            sound_language_label(Some(GameId::Halo4), None),
            "English (US)"
        );
        assert_eq!(
            sound_language_label(Some(GameId::Halo3), Some("portuguese")),
            "Portuguese"
        );
    }

    /// The menu items read the game the browser panel publishes, and are offered
    /// only where bitmaps keep their source.
    #[test]
    fn only_ce_and_halo_2_offer_bitmap_source_extraction() {
        let ctx = egui::Context::default();
        let mut offered = Vec::new();
        let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                for game in [
                    "haloce_mcc",
                    "halo2_mcc",
                    "halo3_mcc",
                    "haloreach_mcc",
                    "haloce_evolved",
                ] {
                    crate::app::browser::set_browser_game(ui, GameId::from_id(game));
                    if crate::app::browser::browser_game_keeps_bitmap_sources(ui) {
                        offered.push(game);
                    }
                }
                crate::app::browser::set_browser_game(ui, None);
                assert!(!crate::app::browser::browser_game_keeps_bitmap_sources(ui));
            });
        });
        assert_eq!(offered, ["haloce_mcc", "halo2_mcc"]);
    }
}
