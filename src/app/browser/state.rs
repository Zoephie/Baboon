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

/// New Folder for loose and container sources, or Rename Folder for a pending
/// container folder. Loose folders are created on disk; container folders live
/// in the workspace's pending set until a tag lands inside them.
pub(in crate::app) struct ContainerFolderDialog {
    /// Workspace this was raised from. Resolved on apply, because a modeless
    /// dialog outlives the frame that opened it and the user can focus another
    /// workspace in between.
    pub(in crate::app) kit: KitId,
    /// Parent folder, `None` for the container root.
    pub(in crate::app) parent_rel: Option<String>,
    /// Full path of the folder being renamed; `None` when creating one.
    pub(in crate::app) renaming: Option<String>,
    pub(in crate::app) name_input: String,
    pub(in crate::app) focus_input: bool,
    /// Validation failure from the last apply, shown beside the field.
    pub(in crate::app) error: Option<String>,
}

/// The Rename Folder dialog for a loose tags folder.
///
/// What it will change is counted when the dialog opens, so the user confirms
/// against numbers rather than a promise. The apply is the folder move job with
/// the folder's own parent as the destination and the new name as its leaf.
pub(in crate::app) struct LooseFolderRenameState {
    /// Workspace this was raised from; resolved again on apply.
    pub(in crate::app) kit: KitId,
    /// The folder, relative to the tags root.
    pub(in crate::app) rel_path: PathBuf,
    /// Its parent as a tag path (backslashes), empty for the root. Shown
    /// read-only.
    pub(in crate::app) parent_display: String,
    /// Its current name.
    pub(in crate::app) old_name: String,
    pub(in crate::app) name_input: String,
    pub(in crate::app) focus_input: bool,
    /// Validation failure from the last apply, shown beside the field.
    pub(in crate::app) error: Option<String>,
    /// Tags beneath the folder, nested folders included. Each one's path changes.
    pub(in crate::app) tag_count: usize,
    /// Tags outside the folder that reference one inside it, as display paths.
    /// `None` when no dependency index is loaded: the job still finds and
    /// rewrites them, it just cannot be counted up front.
    pub(in crate::app) outside_referrers: Option<Vec<String>>,
    /// Scripts that name this item's tags, checked in the background once
    /// the window first draws.
    pub(in crate::app) scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
}

/// The name dialog's product-level operation. Storage details such as whether
/// an entry comes from a container remain separate; workflow decisions must not
/// be inferred from a pair of booleans that happen to describe the storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum TagNameOperation {
    Rename,
    SaveAsOverlay,
    Duplicate,
}

/// The tag name dialog, with explicit Rename and Move modes. Shows referrers that
/// will be rewritten (preview) and an editable destination path; applying moves
/// the file on disk and rewrites every referencing tag.
pub(in crate::app) struct RenameTagState {
    /// Workspace this was raised from. The confirm applies against the active
    /// kit, and a modeless dialog outlives the frame that opened it, so the
    /// user can focus another game in between; resolving this first is what
    /// keeps the action on the workspace it was started in.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    /// Current display path (a backslash tag path, with extension) — shown
    /// read-only.
    pub(in crate::app) old_display: String,
    /// File extension (kept fixed; the group can't change on rename).
    pub(in crate::app) extension: String,
    /// The explicit operation being performed by this dialog.
    pub(in crate::app) operation: TagNameOperation,
    /// Editable name, or relative path for Move/Save As; no extension.
    pub(in crate::app) new_path_input: String,
    /// Fixed display parent for Duplicate; Rename and Save As retain their
    /// existing path presentation rules.
    pub(in crate::app) fixed_parent: String,
    /// The first draw of a Duplicate dialog focuses and selects this input.
    pub(in crate::app) focus_input: bool,
    /// Display paths of tags that reference this one and will be updated.
    pub(in crate::app) referrers: Vec<String>,
    /// True when no reverse-dependency index was available to list referrers.
    pub(in crate::app) referrers_unavailable: bool,
    /// Source is a Campaign Evolved container: apply writes an override
    /// container instead of moving a loose file + rewriting references.
    pub(in crate::app) is_container: bool,
    /// Source is a brand-new Campaign Evolved tag: apply updates the in-memory
    /// entry rather than writing a container. Move edits its destination path. Implies `is_container`.
    pub(in crate::app) is_new_container: bool,
    /// Whether the whole destination path is editable, or only the leaf name.
    ///
    /// Stored rather than derived from the two booleans above, because it is a
    /// question about the *workflow* and those two describe *storage* — which
    /// is the distinction this module's own note warns about keeping. It is
    /// true for a brand-new tag, whose rename and move are one in-memory edit,
    /// and for Move on a tag already in a pak, where the folder is precisely
    /// the thing being changed. Those two have nothing else in common.
    pub(in crate::app) whole_path_editable: bool,
    /// For a Rename of a tag already in a pak: the pack it would be moved
    /// inside, or `None` when applying writes an overlay container instead.
    ///
    /// Resolved once, when the dialog opens, and then used by *both* the
    /// consequence text and the apply. Deciding it twice is how a dialog comes
    /// to promise one thing and do another — which is exactly what it did while
    /// the text was hard-coded to describe the overlay route.
    pub(in crate::app) in_place_pak: Option<String>,
    /// Scripts that name this item's tags, checked in the background once
    /// the window first draws.
    pub(in crate::app) scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
}

/// Results of a tag query (find-references / unreferenced), shown in a floating
/// results window. Each entry is clickable to open the tag.
pub(in crate::app) struct TagQueryResults {
    /// The kit the query ran against. Its rows name tags in that kit, so
    /// opening one has to go back to it rather than to whichever kit is
    /// active by the time the row is clicked.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) title: String,
    pub(in crate::app) entries: Vec<TagEntry>,
    /// Optional per-entry annotation (parallel to `entries`), e.g. the map id.
    /// Empty when there are no annotations.
    pub(in crate::app) annotations: Vec<String>,
    /// Optional explanatory note (e.g. when the reference index is unavailable).
    pub(in crate::app) note: Option<String>,
    /// For a "References to X" query: the referenced tag's `(group_tag, rel_path)`
    /// so a clicked row can jump to the exact referencing field. `None` for other
    /// query kinds (unreferenced, map-id, …), which only open the tag.
    pub(in crate::app) ref_target: Option<(u32, String)>,
}

/// One place a referrer tag points at the "References to X" target, shown in the
/// popup's per-referrer expander. `field_path` is the exact indexed path handed
/// to `navigate_to_field`; `label` is its human breadcrumb.
pub(in crate::app) struct RefOccurrence {
    pub(in crate::app) label: String,
    pub(in crate::app) field_path: String,
}

/// A reference-jump awaiting its referrer tag to finish loading. Once that tag
/// is the focused tab and parsed, the application walks it for the exact field
/// referencing `(group_tag, rel_path)` and hands off to a [`FieldNav`].
#[derive(Clone)]
pub(in crate::app) struct PendingRefJump {
    /// The kit the referring tag belongs to.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) rel_path: String,
}

/// Active "jump to a referencing field" navigation: force the target field's
/// ancestor blocks open and glow the field until `glow_until` (egui time,
/// seconds). The scroll target is set once via egui temp-data when the nav is
/// created; element selection is applied by each pane as it draws the block.
pub(in crate::app) struct FieldNav {
    /// The kit holding the tag being navigated.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    /// Exact indexed field path, e.g. `custom references[3]/sounds[1]/melee sound`.
    pub(in crate::app) field_path: String,
    /// The element to select in each ancestor block, keyed by the block's drawn
    /// path. Applied by the renderer rather than written into egui memory up
    /// front: selection is keyed by the pane's view scope, and a tag can be
    /// open in any number of tiles whose scopes only the renderer knows.
    pub(in crate::app) block_indices: Vec<(String, usize)>,
    pub(in crate::app) glow_until: f64,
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

/// Cross-frame state of a tag drag that may end on a kit tool's window
/// (Sapien, Guerilla) rather than inside Baboon. See
/// [`crate::app::kits::tool_drop`].
#[derive(Default)]
pub(in crate::app) struct KitToolDragState {
    /// The kit tool window the drag is over right now, if any. The hover
    /// feedback is redone when this changes and undone when it goes away.
    pub(in crate::app) hover: Option<KitToolDropTarget>,
    /// The status line as it was before the hover feedback replaced it, and
    /// when it was shown; put back when the drag leaves the tool's window
    /// without dropping, unless it had already run its course.
    pub(in crate::app) saved_status: Option<(String, f64)>,
    /// What the drag learned about each process it passed over, by process
    /// id, so a drag hovering a window costs one process query rather than
    /// one per frame. Emptied between drags: a process id can be reused.
    pub(in crate::app) executables: HashMap<u32, crate::app::kits::KitToolProcess>,
    /// Palette tables per game, read from the definitions on a worker.
    pub(in crate::app) palettes: HashMap<GameId, PaletteTable>,
}

/// A game's scenario palette table on its way from the definitions.
pub(in crate::app) enum PaletteTable {
    /// Requested from a worker; a drop meanwhile goes through ungated.
    Loading,
    /// The definition could not be read. Remembered so a hover does not ask
    /// again every frame.
    Unreadable,
    Ready(Vec<ScenarioPalette>),
}

/// What an extraction that asks for its target game will extract.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum ExtractKind {
    Geometry,
    Animation,
}

/// The window that asks which game's tools an extraction is for, before the
/// folder is picked: the JMS, ASS and JMA versions follow it.
pub(in crate::app) struct ExtractTargetPrompt {
    /// The workspace the tag is in; the extraction runs there, whichever is
    /// active when the window is confirmed.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    pub(in crate::app) display_path: String,
    pub(in crate::app) kind: ExtractKind,
    /// The generation the tag comes from: the default, and the option marked
    /// current.
    pub(in crate::app) source: blam_tags::game::Game,
    pub(in crate::app) target: blam_tags::game::Game,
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

/// Reference-graph navigator centered on one tag: who references it (parents)
/// and what it references (children). Navigating to a parent/child re-centers
/// and records back/forward history.
pub(in crate::app) struct ContentExplorer {
    /// The kit whose reference graph this is.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) focus: TagEntry,
    pub(in crate::app) parents: Vec<TagEntry>,
    pub(in crate::app) children: Vec<TagEntry>,
    /// Substring filter applied to both the parents and children lists.
    pub(in crate::app) filter: String,
    /// True when no reverse-dependency index was available to build the view.
    pub(in crate::app) index_unavailable: bool,
    pub(in crate::app) back: Vec<TagEntry>,
    pub(in crate::app) forward: Vec<TagEntry>,
    /// Changes whenever `parents` and `children` are rebuilt, so the rows
    /// drawn from them are cached by what they hold, not by their lengths:
    /// coming Back to a tag whose referrers changed but kept their count
    /// drew the old rows, and a click opened the new list's tag.
    pub(in crate::app) revision: u64,
    /// The references of `focus` that name no tag in the source, as paths:
    /// listed beside the References, where a user looks for broken links,
    /// rather than dropped from it.
    pub(in crate::app) missing_children: Vec<String>,
}

/// A revision no other Content Explorer list has had.
pub(in crate::app) fn next_explorer_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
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

#[derive(Default)]
pub(in crate::app) struct FilterCache {
    scoped_signature: Option<u64>,
    query_signature: Option<u64>,
    snapshot_for: Option<(u64, usize, usize)>,
    snapshot: Arc<Vec<TagEntry>>,
    /// The generation and folder (`root` joined with the one searched) that
    /// `folder_paths` was walked from.
    folder_paths_for: Option<(u64, PathBuf)>,
    folder_paths: Arc<Vec<String>>,
    pending_since: Option<std::time::Instant>,
    job_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    receiver: Option<std::sync::mpsc::Receiver<SearchResults>>,
    /// The keyword map `scoped_signature` hashed the address of, held so
    /// that address cannot be freed and reused by a map with other contents
    /// while the signature still names it.
    keywords_held: Option<Arc<std::collections::BTreeMap<String, Vec<String>>>>,
    pub(in crate::app) entries: Vec<TagEntry>,
    pub(in crate::app) tree: TagTree,
    /// Matches inside each folder of `tree`, by [`search_node_key`].
    pub(in crate::app) counts: Arc<std::collections::HashMap<String, usize>>,
    /// Moves whenever `tree` is replaced.
    pub(in crate::app) serial: u64,
    /// Folders the search matched themselves, by name or by their own
    /// keywords, beneath the folder searched: what Flat lists as folders.
    pub(in crate::app) found_folders: Arc<Vec<PathBuf>>,
}
struct SearchResults {
    signature: u64,
    entries: Vec<TagEntry>,
    tree: TagTree,
    counts: std::collections::HashMap<String, usize>,
    found_folders: Vec<PathBuf>,
    folders: Option<Arc<Vec<String>>>,
}
struct SearchRequest {
    signature: u64,
    query: String,
    groups: bool,
    folder: PathBuf,
    root: Option<PathBuf>,
    scope: BrowserSearchScope,
}
impl Drop for FilterCache {
    fn drop(&mut self) {
        if let Some(cancel) = &self.job_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
impl FilterCache {
    /// Names the result set `entries` holds once a search has answered: it
    /// changes with the scope, the query and the source. `None` while a
    /// search is running: the signature already names the coming results
    /// while `entries` still holds the previous ones, and anything cached
    /// under it then would be reused for results it was not worked out for.
    pub(in crate::app) fn signature(&self) -> Option<u64> {
        self.scoped_signature.filter(|_| !self.is_searching())
    }

    pub(in crate::app) fn is_searching(&self) -> bool {
        self.pending_since.is_some() || self.receiver.is_some()
    }

    pub(in crate::app) fn waiting_for_results(&self) -> bool {
        self.is_searching() && self.entries.is_empty() && self.tree.children.is_empty()
    }

    /// Unchanged frames only check the request and reply. One source snapshot
    /// is shared across queries; filtering, directory walking and tree building
    /// happen on a cancellable worker after typing pauses.
    pub(in crate::app) fn refresh_scoped_async(
        &mut self,
        generation: u64,
        query: &str,
        entries: &[TagEntry],
        groups: bool,
        folder: &Path,
        root: Option<&Path>,
        scope: BrowserSearchScope,
        keywords: &Arc<std::collections::BTreeMap<String, Vec<String>>>,
        ctx: &egui::Context,
    ) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let snapshot_for = (generation, entries.len(), entries.as_ptr() as usize);
        (
            snapshot_for,
            query,
            groups,
            folder,
            root,
            scope,
            Arc::as_ptr(keywords) as usize,
        )
            .hash(&mut hasher);
        let signature = hasher.finish();
        let mut query_hasher = std::collections::hash_map::DefaultHasher::new();
        (query, groups, folder, root, scope).hash(&mut query_hasher);
        let query_signature = query_hasher.finish();
        if self.scoped_signature != Some(signature) {
            if let Some(cancel) = self.job_cancel.take() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.receiver = None;
            self.scoped_signature = Some(signature);
            self.keywords_held = Some(Arc::clone(keywords));
            self.pending_since = Some(std::time::Instant::now());
            // A different query discards stale matches. A source refresh of
            // the same query keeps them visible until replacement results land.
            if self.query_signature != Some(query_signature) {
                self.entries.clear();
                self.tree = TagTree::default();
                self.counts = Arc::default();
                self.found_folders = Arc::default();
                self.serial += 1;
            }
            self.query_signature = Some(query_signature);
        }
        if let Some(receiver) = &self.receiver {
            match receiver.try_recv() {
                Ok(result) => {
                    if result.signature == signature {
                        self.publish(result, generation, folder, root);
                    }
                    self.receiver = None;
                    self.job_cancel = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.receiver = None;
                    self.job_cancel = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(since) = self.pending_since else {
            return;
        };
        let debounce = if query.is_empty() {
            std::time::Duration::ZERO
        } else {
            std::time::Duration::from_millis(120)
        };
        // One reading of the clock: two could straddle the deadline, and the
        // subtraction would then underflow and panic.
        let elapsed = since.elapsed();
        if elapsed < debounce {
            ctx.request_repaint_after(debounce.saturating_sub(elapsed));
            return;
        }
        self.pending_since = None;
        // Clone the source once per revision, then share it across keystrokes.
        if self.snapshot_for != Some(snapshot_for) {
            self.snapshot = Arc::new(entries.to_vec());
            self.snapshot_for = Some(snapshot_for);
        }
        let known_folders = root.and_then(|root| {
            (self.folder_paths_for.as_ref() == Some(&(generation, root.join(folder))))
                .then(|| Arc::clone(&self.folder_paths))
        });
        let request = SearchRequest {
            signature,
            query: query.to_owned(),
            groups,
            folder: folder.to_owned(),
            root: root.map(Path::to_owned),
            scope,
        };
        let snapshot = Arc::clone(&self.snapshot);
        let keywords = Arc::clone(keywords);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.job_cancel = Some(Arc::clone(&cancel));
        let (sender, receiver) = std::sync::mpsc::channel();
        self.receiver = Some(receiver);
        let ctx = ctx.clone();
        // A panic drops the sender, and the next refresh sees it disconnected.
        crate::app::shell::worker::spawn_background("browser search", move || {
            if let Some(result) =
                run_browser_search(&request, &snapshot, &keywords, known_folders, &cancel)
                && sender.send(result).is_ok() {
                    ctx.request_repaint();
                }
        });
    }

    #[cfg(test)]
    pub(in crate::app) fn refresh_scoped(
        &mut self,
        generation: u64,
        query: &str,
        entries: &[TagEntry],
        groups: bool,
        folder: &Path,
        root: Option<&Path>,
        scope: BrowserSearchScope,
        keywords: &std::collections::BTreeMap<String, Vec<String>>,
    ) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (
            generation,
            query,
            entries.len(),
            groups,
            folder,
            root,
            scope,
            keywords,
        )
            .hash(&mut hasher);
        let signature = hasher.finish();
        if self.scoped_signature == Some(signature) {
            return;
        }
        let request = SearchRequest {
            signature,
            query: query.to_owned(),
            groups,
            folder: folder.to_owned(),
            root: root.map(Path::to_owned),
            scope,
        };
        let known = root.and_then(|root| {
            (self.folder_paths_for.as_ref() == Some(&(generation, root.join(folder))))
                .then(|| Arc::clone(&self.folder_paths))
        });
        let result = run_browser_search(
            &request,
            entries,
            keywords,
            known,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        self.scoped_signature = Some(signature);
        self.publish(result, generation, folder, root);
    }

    /// Put a finished search's results on screen, and keep the folder walk it
    /// made for the next search of the same folder. The one way results are
    /// published, so the synchronous test form shows what users see.
    fn publish(&mut self, result: SearchResults, generation: u64, folder: &Path, root: Option<&Path>) {
        self.entries = result.entries;
        self.tree = result.tree;
        self.counts = Arc::new(result.counts);
        self.found_folders = Arc::new(result.found_folders);
        self.serial += 1;
        if let Some(folders) = result.folders {
            self.folder_paths = folders;
            self.folder_paths_for = root.map(|root| (generation, root.join(folder)));
        }
    }
}

fn run_browser_search(
    request: &SearchRequest,
    source: &[TagEntry],
    keywords: &std::collections::BTreeMap<String, Vec<String>>,
    known_folders: Option<Arc<Vec<String>>>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<SearchResults> {
    let cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
    let query = ScopedSearchQuery::new(&request.query);
    let folder = tag_path::relative_tag_path(&request.folder);
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}{}", tag_path::SEPARATOR)
    };
    let mut entries = Vec::new();
    for (index, entry) in source.iter().enumerate() {
        if index % 128 == 0 && cancelled() {
            return None;
        }
        if search_entry_is_beneath(entry, &prefix)
            && query.entry_beneath(
                entry,
                request.scope,
                crate::core::keywords::keywords_in(keywords, &entry.key),
                &prefix,
            )
        {
            entries.push(entry.clone());
        }
    }
    let mut folders = None;
    let mut extra = Vec::new();
    let folder_keywords_count = request.scope.keywords || query.has_keyword_pill();
    if (request.scope.folders || folder_keywords_count)
        && !request.groups
        && !request.query.trim().is_empty()
        && let Some(root) = &request.root {
            let paths = match known_folders {
                Some(paths) => paths,
                None => {
                    // Only the searched folder's tree: everything else is
                    // dropped from the results, and walking the whole kit (its
                    // files too) for a tab deep inside it was most of the cost.
                    let mut paths = Vec::new();
                    for item in walkdir::WalkDir::new(root.join(&request.folder))
                        .into_iter()
                        .filter_entry(|item| item.file_type().is_dir())
                        .filter_map(Result::ok)
                    {
                        if cancelled() {
                            return None;
                        }
                        if item.file_type().is_dir()
                            && let Ok(path) = item.path().strip_prefix(root) {
                                paths.push(tag_path::relative_tag_path(path));
                            }
                    }
                    Arc::new(paths)
                }
            };
            // Folders' own keywords, by the folder's path as tags compare.
            let folder_keywords: std::collections::HashMap<String, &Vec<String>> = if folder_keywords_count
            {
                keywords
                    .iter()
                    .filter(|(key, _)| key.starts_with(crate::core::tag_key::FOLDER_KEY_PREFIX))
                    .map(|(key, list)| (crate::core::tag_key::key_identity(key), list))
                    .collect()
            } else {
                Default::default()
            };
            for path in paths.iter() {
                if cancelled() {
                    return None;
                }
                // Only folders inside the searched one, matched by the names
                // below it: the walk covers the whole kit, and the folders
                // above the tab are dropped from the tree anyway.
                let Some(below) = below_prefix(path, &prefix) else {
                    continue;
                };
                let own_keywords = if folder_keywords.is_empty() {
                    &[][..]
                } else {
                    folder_keywords
                        .get(&crate::core::tag_key::key_identity(
                            &crate::core::tag_key::folder_entry_key(root, path),
                        ))
                        .map_or(&[][..], |list| list.as_slice())
                };
                if query.folder_entry(below, own_keywords, request.scope) {
                    extra.push(path.clone());
                }
            }
            folders = Some(paths);
        }
    if cancelled() {
        return None;
    }
    let tree = if request.groups {
        crate::core::source::build_group_tree(&entries)
    } else if extra.is_empty() {
        crate::core::source::build_tree_beneath(&entries, &request.folder)
    } else {
        let mut tree = crate::core::source::build_tree_with_folders(&entries, &extra);
        if !request.folder.as_os_str().is_empty() {
            fn take_beneath(nodes: &mut [TagTreeNode], folder: &Path) -> Option<TagTree> {
                for node in nodes {
                    if paths_match_case_insensitive(&node.rel_path, folder) {
                        return Some(TagTree {
                            children: std::mem::take(&mut node.children),
                            entries: std::mem::take(&mut node.entries),
                        });
                    }
                    if let Some(tree) = take_beneath(&mut node.children, folder) {
                        return Some(tree);
                    }
                }
                None
            }
            tree = take_beneath(&mut tree.children, &request.folder).unwrap_or_default();
        }
        tree
    };
    if cancelled() {
        return None;
    }
    // A folder found by its own name or keywords counts as a match in the
    // folders above it, as well as everything inside it.
    let found: HashSet<String> = extra.iter().map(|path| path.to_ascii_lowercase()).collect();
    let named = |node: &TagTreeNode| {
        !request.groups
            && (query.folder_entry(&node.label, &[], request.scope)
                || found.contains(&search_node_key(&node.rel_path)))
    };
    let counts = super::search_folders::match_counts(&tree, &named);
    let mut found_folders = Vec::new();
    fn collect(
        nodes: &[TagTreeNode],
        named: &dyn Fn(&TagTreeNode) -> bool,
        out: &mut Vec<PathBuf>,
    ) {
        for node in nodes {
            if named(node) {
                out.push(node.rel_path.clone());
            }
            collect(&node.children, named, out);
        }
    }
    collect(&tree.children, &named, &mut found_folders);
    Some(SearchResults {
        signature: request.signature,
        entries,
        tree,
        counts,
        found_folders,
        folders,
    })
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

    #[test]
    fn source_refresh_keeps_search_rows_until_replacement_but_query_changes_clear_them() {
        let entries = vec![TagEntry { key: "tag".to_owned(), display_path: "tag.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"), group_name: None,
            location: crate::core::source::TagEntryLocation::LooseFile("tag.bitmap".into()) }];
        let ctx = egui::Context::default();
        let keywords = Arc::new(std::collections::BTreeMap::new());
        let mut cache = FilterCache::default();
        cache.refresh_scoped_async(1, "tag", &entries, false, Path::new(""), None, BrowserSearchScope::default(), &keywords, &ctx);
        cache.entries = entries.clone();
        cache.tree = crate::core::source::build_tree(&cache.entries);
        cache.refresh_scoped_async(2, "tag", &entries, false, Path::new(""), None, BrowserSearchScope::default(), &keywords, &ctx);
        assert!(cache.is_searching());
        assert!(!cache.waiting_for_results());
        assert_eq!(cache.entries.len(), 1);
        cache.refresh_scoped_async(2, "different", &entries, false, Path::new(""), None, BrowserSearchScope::default(), &keywords, &ctx);
        assert!(cache.waiting_for_results());
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn typing_is_debounced_and_only_the_latest_query_is_published() {
        let entries: Vec<_> = (0..10_000)
            .map(|index| TagEntry {
                key: format!("tag{index}"),
                display_path: format!(r"objects\tag{index}.bitmap"),
                group_tag: u32::from_be_bytes(*b"bitm"),
                group_name: None,
                location: crate::core::source::TagEntryLocation::LooseFile(format!("tag{index}").into()),
            })
            .collect();
        let keywords = Arc::new(std::collections::BTreeMap::new());
        let ctx = egui::Context::default();
        let mut cache = FilterCache::default();
        for query in ["t", "ta", "tag"] {
            cache.refresh_scoped_async(
                1,
                query,
                &entries,
                false,
                Path::new(""),
                None,
                BrowserSearchScope::default(),
                &keywords,
                &ctx,
            );
            assert!(cache.is_searching());
            assert!(
                cache.receiver.is_none(),
                "Typing alone must not start a worker on every keystroke"
            );
        }
        cache.pending_since =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(200));
        cache.refresh_scoped_async(
            1,
            "tag",
            &entries,
            false,
            Path::new(""),
            None,
            BrowserSearchScope::default(),
            &keywords,
            &ctx,
        );
        let snapshot = Arc::clone(&cache.snapshot);
        cache.refresh_scoped_async(
            1,
            "^tag9999.bitmap$",
            &entries,
            false,
            Path::new(""),
            None,
            BrowserSearchScope::default(),
            &keywords,
            &ctx,
        );
        assert!(
            cache.entries.is_empty(),
            "A superseded query cannot publish its rows"
        );
        cache.pending_since =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(200));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            cache.refresh_scoped_async(
                1,
                "^tag9999.bitmap$",
                &entries,
                false,
                Path::new(""),
                None,
                BrowserSearchScope::default(),
                &keywords,
                &ctx,
            );
            if !cache.is_searching() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Search did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key, "tag9999");
        assert!(
            Arc::ptr_eq(&snapshot, &cache.snapshot),
            "Subsequent queries share the source snapshot"
        );
        let rows = cache.entries.as_ptr();
        for _ in 0..100 {
            cache.refresh_scoped_async(
                1,
                "^tag9999.bitmap$",
                &entries,
                false,
                Path::new(""),
                None,
                BrowserSearchScope::default(),
                &keywords,
                &ctx,
            );
        }
        assert_eq!(
            rows,
            cache.entries.as_ptr(),
            "Unchanged frames must not rebuild results"
        );
    }
}
