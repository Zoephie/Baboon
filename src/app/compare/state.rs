//! Tag Compare's and Git Review's state: the diff, how it's viewed, and Git
//! history.

use super::*;

/// One differing leaf field between two compared tags (Tag Diff).
#[derive(Debug, Clone)]
pub(in crate::app) struct TagFieldDiff {
    /// Path in the edited tag. A removed element has no edited-side path, so
    /// its rows carry the edited-side ancestors with the shipped element's
    /// index; resolve `base_path` against the shipped tag for those.
    pub(in crate::app) path: String,
    /// Path in the tag as shipped, when it differs -- deleting an element
    /// shifts every index below it, so the same field lives at two paths and a
    /// side-by-side view needs both to find it.
    pub(in crate::app) base_path: Option<String>,
    pub(in crate::app) a: String,
    pub(in crate::app) b: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum TagCompareSource {
    OpenTag,
    File,
    EditingKit,
    GitHead,
    GitHistory,
}

pub(in crate::app) struct GitHistoryCommit {
    pub(in crate::app) hash: String,
    pub(in crate::app) short_hash: String,
    pub(in crate::app) date: String,
    pub(in crate::app) author: String,
    pub(in crate::app) subject: String,
}

#[derive(Default)]
pub(in crate::app) struct GitHistoryState {
    pub(in crate::app) commits: Vec<GitHistoryCommit>,
    pub(in crate::app) selected: Option<String>,
    pub(in crate::app) has_more: bool,
    pub(in crate::app) loaded: bool,
    pub(in crate::app) error: Option<String>,
    /// The history page this window is waiting on, if any. Kept apart from
    /// the comparison's read (`TagDiffState::git_pending`): one slot for both
    /// let a Compare drop a page still loading, and a page drop a compare.
    pub(in crate::app) pending: Option<u64>,
}

/// The launch tag stays fixed while the comparison source and tag are chosen.
pub(in crate::app) struct TagDiffState {
    /// Kit containing the current tag.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) a_key: String,
    pub(in crate::app) source: TagCompareSource,
    /// Loaded kit owning the selected open comparison tag.
    pub(in crate::app) b_kit: Option<KitId>,
    /// Open-tab key of the comparison tag.
    pub(in crate::app) b_key: Option<String>,
    /// File selected with Browse.
    pub(in crate::app) b_path: Option<PathBuf>,
    /// Tags root of the selected configured editing kit.
    pub(in crate::app) comparison_kit_root: Option<PathBuf>,
    pub(in crate::app) git_history: GitHistoryState,
    pub(in crate::app) error: Option<String>,
    /// Which side is on the left, and which entries are open.
    pub(in crate::app) view: DiffViewState,
    pub(in crate::app) results: Option<TagDiffResults>,
    /// The Git comparison (HEAD or a commit) this window is waiting on, if
    /// any. History pages wait in `git_history.pending`.
    pub(in crate::app) git_pending: Option<u64>,
    /// The other editing kits the tag can be compared against, with the
    /// key they were listed for: listing them validates paths, so it is done
    /// again only when the kits or their validation change, not every frame.
    pub(in crate::app) comparison_kits: Option<(u64, std::sync::Arc<[super::tag_compare::ComparisonKit]>)>,
    /// Whether the selected comparison file exists, for the path it was
    /// checked for: checked when the selection changes, not every frame.
    pub(in crate::app) selected_file: Option<(PathBuf, bool)>,
}

impl TagDiffState {
    /// A comparison of `a_key` in `kit` against `source`, nothing chosen yet.
    pub(in crate::app) fn new(kit: KitId, a_key: String, source: TagCompareSource) -> Self {
        Self {
            kit,
            a_key,
            source,
            b_kit: None,
            b_key: None,
            b_path: None,
            comparison_kit_root: None,
            git_history: GitHistoryState::default(),
            error: None,
            view: DiffViewState::default(),
            results: None,
            git_pending: None,
            comparison_kits: None,
            selected_file: None,
        }
    }

    /// Whether `path` is a file, checked once per selected path.
    pub(in crate::app) fn selected_file_exists(&mut self, path: &Path) -> bool {
        match &self.selected_file {
            Some((checked, exists)) if checked == path => *exists,
            _ => {
                let exists = path.is_file();
                self.selected_file = Some((path.to_path_buf(), exists));
                exists
            }
        }
    }
}

/// A comparison, ready to draw either way round: it is kept one way, and a
/// swapped view reads each side pair the other way as it draws
/// ([`DiffViewState::swapped`]). A mirrored copy of the tree for the swapped
/// view was a deep copy of every label and value, up to the whole tree again.
#[derive(Clone)]
pub(in crate::app) struct TagDiffResults {
    pub(in crate::app) tree: std::sync::Arc<DiffTree>,
}

impl TagDiffResults {
    pub(in crate::app) fn new(tree: DiffTree) -> Self {
        Self {
            tree: std::sync::Arc::new(tree),
        }
    }
}

/// How a comparison is being viewed: which way round, and which added or
/// removed entries are open.
#[derive(Default, Clone)]
pub(in crate::app) struct DiffViewState {
    pub(in crate::app) swapped: bool,
    pub(in crate::app) expanded: HashSet<u64>,
    /// Entries that open by themselves (`DiffTree::lone_entries`) and were
    /// closed.
    pub(in crate::app) closed: HashSet<u64>,
    /// The comparison `expanded` belongs to.
    pub(in crate::app) generation: u64,
    /// What is being compared (a tag, a revision), so a different one
    /// starts closed while a rebuilt one keeps its open entries.
    pub(in crate::app) subject: u64,
    /// Moves whenever `expanded` or `closed` changes through the methods
    /// below, so the drawn rows are laid out again then and only then.
    pub(in crate::app) revision: u64,
}

impl DiffViewState {
    /// Keep the entries still open in a rebuilt comparison (Git Review
    /// refreshing, say) and forget any that are gone.
    pub(in crate::app) fn follow(&mut self, tree: &DiffTree) {
        if self.generation != tree.generation {
            self.generation = tree.generation;
            let present: HashSet<u64> = tree.collapsible_entries().into_iter().collect();
            self.expanded.retain(|id| present.contains(id));
            self.closed.retain(|id| present.contains(id));
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Whether an entry is open; `lone` ones start open.
    pub(in crate::app) fn is_open(&self, id: u64, lone: bool) -> bool {
        if lone { !self.closed.contains(&id) } else { self.expanded.contains(&id) }
    }

    pub(in crate::app) fn toggle(&mut self, id: u64, lone: bool) {
        let set = if lone { &mut self.closed } else { &mut self.expanded };
        if !set.remove(&id) {
            set.insert(id);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Back to how a comparison starts: only lone entries open.
    pub(in crate::app) fn clear(&mut self) {
        self.expanded.clear();
        self.closed.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Open every one of `collapsible`.
    pub(in crate::app) fn expand_all(&mut self, collapsible: &[u64]) {
        self.closed.clear();
        self.expanded.extend(collapsible.iter().copied());
        self.revision = self.revision.wrapping_add(1);
    }

    /// Close everything, `lone` entries included.
    pub(in crate::app) fn collapse_all(&mut self, lone: &HashSet<u64>) {
        self.expanded.clear();
        self.closed.extend(lone.iter().copied());
        self.revision = self.revision.wrapping_add(1);
    }

    /// Close everything when the comparison is of something else: another
    /// tag, revision or comparison source.
    pub(in crate::app) fn compare(&mut self, subject: impl std::hash::Hash) {
        use std::hash::Hasher;
        let mut hasher = std::hash::DefaultHasher::new();
        subject.hash(&mut hasher);
        let subject = hasher.finish();
        if self.subject != subject {
            self.subject = subject;
            self.clear();
        }
    }
}
