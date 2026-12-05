//! browser application state.
//! It owns the browser's state types and the search a `FilterCache` runs on a
//! worker (`run_browser_search`); drawing them and acting on them belong to the
//! feature's other modules.

use super::*;

pub(in crate::app) enum BrowserAction {
    Bulk { pane: String, keys: Vec<String>, action: BulkAction },
    /// Flat view items from `pane` dropped onto `folder` (relative to the
    /// tags folder): Move them there, or Copy with Ctrl held. The usual review
    /// asks before anything changes.
    DropItems { pane: String, keys: Vec<String>, copy: bool, folder: PathBuf },
    /// Open a docked browser pane rooted at one real folder.
    OpenFolderBrowser {
        rel_path: PathBuf,
        label: String,
        /// Explicit new-tab requests never reuse an existing folder pane.
        open_in_new_tab: bool,
    },
    ToggleFolderFavorite(PathBuf),
    /// Open the folder a tag is in, in a new folder tab, with it selected.
    OpenTagFolder(String),
    Select(String),
    ToggleFavorite(String),
    CopyTagName(String),
    CopyFolderPath(PathBuf),
    DumpJson(String),
    OpenInExplorer(String),
    DumpLoadedFolderJson(Vec<String>),
    DumpLooseFolderJson {
        rel_path: PathBuf,
        label: String,
    },
    /// Rename this loose folder in place and rewrite every reference to the
    /// tags beneath it.
    RenameLooseFolder {
        rel_path: PathBuf,
        label: String,
    },
    MoveLooseFolder {
        rel_path: PathBuf,
        label: String,
    },
    CopyLooseFolder {
        rel_path: PathBuf,
        label: String,
    },
    /// Open Import Tags aimed at this loose folder, so a tag or a whole tree
    /// from another game's kit lands here. Carries no label: the destination is
    /// the folder's path, and the source's own name supplies the leaf.
    ImportTagsIntoLooseFolder {
        rel_path: PathBuf,
    },
    /// Port to Another Kit: this loose tag or folder, into another kit of
    /// the same game, through that kit's Port Tags. Relative to the tags
    /// folder, or a tag's own file on disk.
    CopyToAnotherKit {
        rel_path: PathBuf,
    },
    /// A tag or folder of kit `from`, at `source` on disk, dropped on
    /// `folder` (relative) of this kit: copied in through Import Tags.
    CopyFromKit {
        from: KitId,
        source: PathBuf,
        folder: PathBuf,
    },
    /// Show this loose folder in File Explorer. Loose only: a container folder
    /// is a path inside a pak, with no directory to open.
    OpenLooseFolderInExplorer {
        rel_path: PathBuf,
    },
    /// Convert this monolithic-cache folder into an open editing kit.
    ///
    /// Carries the folder's path as a tag-name prefix rather than a list of
    /// keys: the run follows references out of the folder, so the set it ends up
    /// converting is not knowable from the browser — and filtering by prefix is
    /// the worker's job either way.
    ImportCacheFolderIntoKit {
        prefix: String,
    },
    /// One cache tag, landing somewhere the user picks rather than at its
    /// own path.
    ImportCacheTagIntoKit {
        key: String,
    },
    ExtractRaw(String),
    ExtractBitmap(String),
    ExtractBitmapFolder(Vec<String>),
    /// Recover a bitmap tag's source image (its color plate).
    ExtractBitmapSource(String),
    /// Recover the source images of a folder's bitmap tags, keeping their
    /// tag folders.
    ExtractBitmapSourceFolder(Vec<String>),
    /// Extract the audio represented by one or more `.sound` tags without
    /// opening them. `all_languages = false` uses the shared audio language;
    /// true exports every language available to each tag/source.
    ExtractSound {
        keys: Vec<String>,
        all_languages: bool,
    },
    /// Recursively discover a loose folder's tags so its bulk-extraction
    /// counts and actions cover unopened subfolders as well.
    LoadFolderExtractables {
        rel_path: PathBuf,
        label: String,
    },
    ExtractGeometry(String),
    ExtractImportInfo(String),
    ExtractAnimation(String),
    ExtractMaterialShaderSources(String),
    ExtractMaterialShaderSourceFolder(Vec<String>),
    ExtractHlslIncludeSource(String),
    ExtractHlslIncludeFolder(Vec<String>),
    /// Rebuild a loose geometry/animation tag from its editing-kit data files
    /// using the same tool command offered beside compatible tag references.
    ReimportGeometry(String),
    /// Write every shipped tag beneath one container folder to a chosen folder,
    /// laid out like an editing kit. The narrow-scope twin of File → Extract All
    /// Tags to Folder, and it shares that action's worker, progress and cancel.
    /// `label` is the folder's display path, carried for the confirmation only.
    ExtractContainerFolderTags {
        label: String,
        keys: Vec<String>,
    },
    /// Write a scenario's `source files` block out as a folder of `.hsc` files.
    ExtractScenarioScripts(String),
    /// Replace a scenario's `source files` block from a folder of `.hsc` files.
    /// Leaves the document modified rather than saving it.
    ImportScenarioScripts(String),
    StringTransfer { key: String, import: bool },
    FindReferences(String),
    ExploreReferences(String),
    /// Write every tag this one pulls in, recursively, to a text file the user
    /// picks. Outbound only — the inbound half is [`BrowserAction::FindReferences`].
    DumpReferences(String),
    /// Open this scenario in the kit's own tools. Same two launches the tag
    /// pane's header offers, reachable without opening the tag first.
    LaunchScenarioInSapien(String),
    LaunchScenarioInTagTest(String),
    /// Open this script tag's `.hsc` in the data folder in VS Code.
    OpenScriptInVsCode(String),
    /// Recompile the scenario that lists this script tag.
    RecompileScript(String),
    RenameTag(String),
    DuplicateTag(String),
    DeleteTag(String),
    DeleteLooseFolder { rel_path: PathBuf },
    MoveTag(String),
    /// Import a tag file into a Campaign Evolved container, at `folder_rel`
    /// (`None` = root).
    ImportTagInFolder {
        folder_rel: Option<String>,
    },
    /// Create a tag at `folder_rel` (`None` = root), using the New Tag dialog.
    NewTagInFolder {
        folder_rel: Option<String>,
    },
    /// Make a folder inside `parent_rel` (`None` = root): on disk for a loose
    /// kit, or in the pending-folder set for a container source.
    NewContainerFolder {
        parent_rel: Option<String>,
    },
    /// Rename a pending folder — one no tag has landed in yet, so this moves
    /// nothing on disk.
    RenameContainerFolder {
        rel: String,
    },
    /// Retire a pending folder. Offered only for one drawn as empty.
    DeleteContainerFolder {
        rel: String,
    },
}

/// Per-tab state for a docked browser rooted at one folder.
pub(in crate::app) struct FolderBrowserState {
    pub(in crate::app) selection: BrowserSelection,
    pub(in crate::app) selected_tag: Option<String>,
    pub(in crate::app) rel_path: PathBuf,
    pub(in crate::app) label: String,
    pub(in crate::app) filter: String,
    /// Keyword pills in the search box: each must be on a match exactly.
    pub(in crate::app) keyword_terms: Vec<String>,
    pub(in crate::app) mode: BrowserMode,
    pub(in crate::app) sort: BrowserSort,
    pub(in crate::app) cached_generation: u64,
    pub(in crate::app) cached_source_len: usize,
    pub(in crate::app) tree: TagTree,
    pub(in crate::app) group_tree: TagTree,
    /// The generation and entry count `group_tree` was built from.
    pub(in crate::app) group_tree_for: Option<(u64, usize)>,
    pub(in crate::app) filter_cache: FilterCache,
    /// Which of the search's result folders are open.
    pub(in crate::app) search_folders: SearchFolders,
    /// View → Collapse All (`Some(false)`), for the next draw. The `true`
    /// arm (an Expand All) has no menu item any more.
    pub(in crate::app) open_all: Option<bool>,
    /// Rows to select once the listing has them, by their keys'
    /// [`key_identity`](crate::core::tag_key::key_identity): what an import
    /// just added, which the kit's index may not list until it refreshes.
    pub(in crate::app) select_when_listed: Option<HashSet<String>>,
    pub(in crate::app) date_cache: FolderDateCache,
    pub(in crate::app) table_layout: FolderTableLayout,
    pub(in crate::app) search_scope: BrowserSearchScope,
    pub(in crate::app) assets_view: bool,
    pub(in crate::app) asset_bitmaps: bool,
    pub(in crate::app) asset_models: bool,
    pub(in crate::app) asset_cell_size: f32,
}

impl FolderBrowserState {
    /// A new folder tab on `rel_path`, in Flat mode, sorted and scoped as the
    /// preferences say; its trees and caches fill on its first draw.
    pub(in crate::app) fn new(
        rel_path: PathBuf,
        label: String,
        sort: BrowserSort,
        search_scope: BrowserSearchScope,
    ) -> Self {
        Self {
            selection: BrowserSelection::default(),
            selected_tag: None,
            rel_path,
            label,
            filter: String::new(),
            mode: BrowserMode::Flat,
            sort,
            // Never a real generation or length, so the first draw builds.
            cached_generation: u64::MAX,
            cached_source_len: usize::MAX,
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            group_tree_for: None,
            filter_cache: FilterCache::default(),
            date_cache: FolderDateCache::default(),
            table_layout: FolderTableLayout::default(),
            search_scope,
            assets_view: false,
            asset_bitmaps: true,
            asset_models: true,
            asset_cell_size: DEFAULT_CELL,
            keyword_terms: Vec::new(),
            search_folders: SearchFolders::default(),
            open_all: None,
            select_when_listed: None,
        }
    }

    /// What the search box asks for: its text and its keyword pills.
    pub(in crate::app) fn search_query(&self) -> String {
        keyword_query(&self.filter, &self.keyword_terms)
    }
}

pub(in crate::app) const FOLDER_PANE_PREFIX: &str = "\u{1f}folder:";

pub(in crate::app) fn folder_pane_key(rel_path: &Path) -> String {
    format!("{FOLDER_PANE_PREFIX}{}", tag_path::relative_tag_path(rel_path))
}

pub(in crate::app) fn is_folder_pane_key(key: &str) -> bool {
    key.starts_with(FOLDER_PANE_PREFIX)
}

/// Drag-and-drop payload carried when dragging a tag from the browser onto a
/// tag-reference cell. `input` is the ready-to-apply reference string
/// (`"fourcc:back\\slash\\path"`); `group_tag` lets a drop target validate it.
#[derive(Clone)]
pub(in crate::app) struct DraggedTagRef {
    pub(in crate::app) group_tag: u32,
    /// Foundation reference-cell form: `"fourcc:back\\slash\\path"` (no ext).
    pub(in crate::app) input: String,
    /// Shader bitmap-row form: the backslash tag path, no extension
    /// (`objects\props\crate`), as `entry_rel_path` builds it.
    pub(in crate::app) rel_path: String,
    /// The tag's file on disk, when it has one. This is what leaves Baboon
    /// when the drag ends over Sapien's window; a cache or container tag has
    /// no file to hand over and stays `None`.
    pub(in crate::app) file_path: Option<PathBuf>,
    /// The workspace whose browser started the drag, when known. A tag path
    /// means something only in its own kit, so a reference in another kit's
    /// tag open beside it refuses the drop.
    pub(in crate::app) kit: Option<KitId>,
}

impl DraggedTagRef {
    /// What dragging `entry` from a browser row or a library cell carries,
    /// from the kit `kit` when the browser knows it. One constructor, so the
    /// row, the cell and the test of what a shader slot takes cannot drift.
    pub(in crate::app) fn from_entry(entry: &TagEntry, kit: Option<KitId>) -> Self {
        Self {
            group_tag: entry.group_tag,
            input: entry_reference_input(entry),
            rel_path: entry_rel_path(entry),
            file_path: entry_loose_file(entry),
            kit,
        }
    }

    /// Whether this drag may set a reference in a tag of `kit`: its own kit,
    /// or either side unknown.
    pub(in crate::app) fn fits_kit(&self, kit: Option<KitId>) -> bool {
        match (self.kit, kit) {
            (Some(from), Some(to)) => from == to,
            _ => true,
        }
    }
}

/// A one-shot "reveal in browser tree" request: force-open the folder nodes in
/// `ancestors` (root→parent labels) and scroll the entry `key` into view.
/// Consumed (taken) during the browser draw.
pub(in crate::app) struct RevealRequest {
    pub(in crate::app) key: String,
    pub(in crate::app) ancestors: Vec<String>,
    /// `key` is a folder's label, under `ancestors`, rather than a tag key.
    pub(in crate::app) folder: bool,
    /// How the target is scrolled into view; see [`set_reveal_align`].
    pub(in crate::app) align: Option<egui::Align>,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(in crate::app) enum BrowserMode {
    Flat,
    #[default]
    Folders,
    Groups,
}

/// Ordering of tags within a browser folder/group node.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(in crate::app) enum BrowserSort {
    /// Filesystem / natural order (as built).
    #[default]
    Natural,
    /// By filename, A→Z.
    Name,
    /// By group (type), then filename.
    Type,
}

/// The key `BrowserSort::Type` orders a tag by, the same in every view of a
/// pane: its group's four-character code, then its file name without case.
pub(in crate::app) fn type_sort_key(entry: &TagEntry) -> (String, String) {
    (
        format_group_tag(entry.group_tag),
        tag_path::name(&entry.display_path).to_ascii_lowercase(),
    )
}

impl BrowserSort {
    pub(in crate::app) const ALL: [BrowserSort; 3] =
        [BrowserSort::Natural, BrowserSort::Name, BrowserSort::Type];

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            BrowserSort::Natural => "Natural",
            BrowserSort::Name => "Name",
            BrowserSort::Type => "Type",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sorting by Type orders tags by their group's four-character code in
    /// every view, never by the group's name, so switching views keeps the
    /// order: `rmd ` (shader_decal) comes before `rmsh` (shader).
    #[test]
    fn type_sort_orders_by_four_character_code_not_group_name() {
        let entry = |path: &str, group: &[u8; 4], name: &str| TagEntry {
            key: path.to_owned(),
            display_path: path.to_owned(),
            group_tag: u32::from_be_bytes(*group),
            group_name: Some(name.to_owned()),
            location: crate::core::source::TagEntryLocation::LooseFile(path.into()),
        };
        let shader = entry("a.shader", b"rmsh", "shader");
        let decal = entry("b.shader_decal", b"rmd ", "shader_decal");
        assert!(type_sort_key(&decal) < type_sort_key(&shader));
    }
}
