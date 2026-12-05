//! Browser filter parsing, warnings, and match computation.
//! It owns tag-browser filtering and presentation; source discovery, document loading, and edit application belong elsewhere.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct BrowserSearchScope {
    pub tags: bool,
    pub folders: bool,
    pub keywords: bool,
}
impl Default for BrowserSearchScope {
    fn default() -> Self {
        Self {
            tags: true,
            folders: false,
            keywords: false,
        }
    }
}
impl BrowserSearchScope {
    pub(in crate::app) fn hint(self) -> String {
        let names: Vec<_> = [
            (self.tags, "tags"),
            (self.folders, "folders"),
            (self.keywords, "keywords"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        let targets = if names.len() == 3 {
            format!("{}, {} & {}", names[0], names[1], names[2])
        } else {
            names.join(" & ")
        };
        format!("search {targets}")
    }
}

pub(in crate::app) fn search_scope_controls(ui: &mut Ui, scope: &mut BrowserSearchScope) {
    ui.label(RichText::new("Search in").color(subtle_dark()));
    ui.baboon_checkbox(&mut scope.tags, "Tags");
    ui.baboon_checkbox(&mut scope.folders, "Folders");
    ui.baboon_checkbox(&mut scope.keywords, "Keywords");
    // A search always has at least one target.
    if !scope.tags && !scope.folders && !scope.keywords {
        scope.tags = true;
    }
}

/// Marks a search term as a keyword pill: it matches a tag or folder carrying
/// exactly that keyword, whatever the scope. Spaces inside the keyword are
/// [`KEYWORD_SPACE`] and bars [`KEYWORD_BAR`], so the term stays one word in
/// one `|` branch.
const KEYWORD_TERM: char = '\u{1}';
const KEYWORD_SPACE: char = '\u{2}';
const KEYWORD_BAR: char = '\u{3}';
/// Where any other whitespace in a pill's keyword is carried, offset by the
/// character's own code point so it comes back exactly. A no-break space
/// (Option+Space on macOS) or a pasted tab would otherwise split the pill
/// into two terms, as `split_whitespace` breaks on every Unicode space.
const KEYWORD_WHITESPACE_BASE: u32 = 0xF_0000;

/// `keyword` with the characters a query gives meaning to carried as ones
/// it does not, undone by [`keyword_term`].
fn escape_pill_keyword(keyword: &str) -> String {
    keyword
        .chars()
        .map(|character| match character {
            ' ' => KEYWORD_SPACE,
            '|' => KEYWORD_BAR,
            other if other.is_whitespace() => {
                char::from_u32(KEYWORD_WHITESPACE_BASE + other as u32).unwrap_or(KEYWORD_SPACE)
            }
            other => other,
        })
        .collect()
}

/// The search a box runs: its text, with each keyword pill required too.
/// The pills join every `|` branch, so `a | b` with a pill finds either with
/// that keyword.
pub(in crate::app) fn keyword_query(text: &str, pills: &[String]) -> String {
    let text = text.trim();
    if pills.is_empty() {
        return text.to_owned();
    }
    let terms: Vec<String> = pills
        .iter()
        .map(|pill| {
            let keyword = pill.trim().to_ascii_lowercase();
            format!("{KEYWORD_TERM}{}", escape_pill_keyword(&keyword))
        })
        .collect();
    let terms = terms.join(" ");
    // No text is the pills alone; without this the split below would drop
    // them as an empty side of `|`.
    if text.is_empty() {
        return terms;
    }
    // An empty side of `|` matches nothing, as it does without pills, rather
    // than becoming the pills alone and finding everything they tag.
    let branches: Vec<String> = text
        .split('|')
        .filter(|branch| !branch.trim().is_empty())
        .map(|branch| format!("{} {terms}", branch.trim()))
        .collect();
    // Text that is only bars is all empty sides, which match nothing. Kept
    // as the bars, so the search finds nothing as it does without pills;
    // an empty query would find every tag.
    if branches.is_empty() {
        return text.to_owned();
    }
    branches.join(" | ")
}

/// The keyword a pill's term asks for, or `None` for an ordinary term.
fn keyword_term(term: &str) -> Option<String> {
    term.strip_prefix(KEYWORD_TERM).map(|keyword| {
        keyword
            .chars()
            .map(|character| match character {
                KEYWORD_SPACE => ' ',
                KEYWORD_BAR => '|',
                other => (other as u32)
                    .checked_sub(KEYWORD_WHITESPACE_BASE)
                    .and_then(char::from_u32)
                    .filter(|original| original.is_whitespace())
                    .unwrap_or(other),
            })
            .collect()
    })
}

/// One term of a search: typed text, or a keyword pill's keyword. Told apart
/// once when the query is parsed; decoding a pill per entry tested was two
/// `String`s for every pill term on every entry.
enum Term {
    Text(String),
    Keyword(String),
}

/// Parsed once per search, then matched without per-entry lowercase strings.
pub(in crate::app) struct ScopedSearchQuery {
    branches: Vec<Vec<Term>>,
}
impl ScopedSearchQuery {
    pub(in crate::app) fn new(query: &str) -> Self {
        Self {
            branches: query
                .split('|')
                .map(|branch| {
                    branch
                        .split_whitespace()
                        .map(|term| {
                            let term = term.to_ascii_lowercase();
                            match keyword_term(&term) {
                                Some(keyword) => Term::Keyword(keyword),
                                None => Term::Text(term),
                            }
                        })
                        .collect()
                })
                .collect(),
        }
    }
    /// Whether the search holds a keyword pill, which finds folders by
    /// their own keywords whatever the scope.
    pub(in crate::app) fn has_keyword_pill(&self) -> bool {
        self.branches.iter().flatten().any(|term| matches!(term, Term::Keyword(_)))
    }
    fn matches(&self, matches_term: impl Fn(&Term) -> bool) -> bool {
        let mut had_term = false;
        for branch in &self.branches {
            had_term |= !branch.is_empty();
            if !branch.is_empty() && branch.iter().all(&matches_term) {
                return true;
            }
        }
        // No term at all matches everything, but only for a query with no
        // `|`: an empty side of one matches nothing, so a query of bars alone
        // finds nothing, as its warning says.
        !had_term && self.branches.len() <= 1
    }
    pub(in crate::app) fn entry(
        &self,
        entry: &TagEntry,
        scope: BrowserSearchScope,
        keywords: &[String],
    ) -> bool {
        self.entry_beneath(entry, scope, keywords, "")
    }
    /// [`Self::entry`] for a search of the folder `prefix` (its path and a
    /// separator, which `entry` lies beneath): folder terms match only the
    /// folders below it. Matched on the whole path, a folder tab's own name,
    /// or any folder above it, matched every tag in the tab.
    pub(in crate::app) fn entry_beneath(
        &self,
        entry: &TagEntry,
        scope: BrowserSearchScope,
        keywords: &[String],
        prefix: &str,
    ) -> bool {
        let split = entry.display_path.rfind(tag_path::SEPARATOR);
        let filename = split
            .map(|at| &entry.display_path[at + 1..])
            .unwrap_or(&entry.display_path);
        let parents = split.map(|at| &entry.display_path[..at]).unwrap_or("");
        let parents = below_prefix(parents, prefix).unwrap_or("");
        let group_bytes = entry.group_tag.to_be_bytes();
        let fourcc = std::str::from_utf8(&group_bytes).unwrap_or("");
        self.matches(|term| {
            let term = match term {
                Term::Keyword(keyword) => return keywords.contains(keyword),
                Term::Text(term) => term.as_str(),
            };
            (scope.tags
                && (search_term_matches(term, filename)
                    || (!term.starts_with('^')
                        && !term.ends_with('$')
                        && (search_term_matches(term, fourcc)
                            || search_term_matches(
                                term,
                                entry.group_name.as_deref().unwrap_or(""),
                            )))))
                || (scope.folders
                    && tag_path::segments(parents).any(|part| search_term_matches(term, part)))
                || (scope.keywords
                    && keywords
                        .iter()
                        .any(|keyword| search_term_matches(term, keyword)))
        })
    }
    /// Whether a tag's name, four-CC or group name matches: the tag
    /// browser's plain filter, with no folder or keyword scope.
    pub(in crate::app) fn tags_only(&self, entry: &TagEntry) -> bool {
        self.entry(entry, BrowserSearchScope::default(), &[])
    }
    /// Whether a folder matches the way [`Self::entry`] matches a tag: each
    /// term of a branch by the folder's name segments in `path` (Folders
    /// scope) or a substring of one of its own keywords (Keywords scope), and
    /// a keyword pill by an exact keyword whatever the scope. Name and
    /// keywords used to be two passes, each needing every term, and the
    /// keyword pass matched the typed text even with Keywords unchecked.
    pub(in crate::app) fn folder_entry(&self, path: &str, keywords: &[String], scope: BrowserSearchScope) -> bool {
        self.matches(|term| {
            let term = match term {
                Term::Keyword(wanted) => return keywords.contains(wanted),
                Term::Text(term) => term.as_str(),
            };
            (scope.folders && tag_path::segments(path).any(|part| search_term_matches(term, part)))
                || (scope.keywords && keywords.iter().any(|keyword| search_term_matches(term, keyword)))
        })
    }
    pub(in crate::app) fn folder(&self, path: &str) -> bool {
        self.matches(|term| match term {
            Term::Text(term) => tag_path::segments(path).any(|part| search_term_matches(term, part)),
            Term::Keyword(_) => false,
        })
    }
}
fn search_term_matches(term: &str, text: &str) -> bool {
    let start = term.starts_with('^');
    let end = term.ends_with('$') && term.len() > 1;
    let inner = term.trim_start_matches('^');
    let inner = if end {
        &inner[..inner.len().saturating_sub(1)]
    } else {
        inner
    };
    if inner.is_empty() {
        return true;
    }
    match (start, end) {
        (true, true) => text.eq_ignore_ascii_case(inner),
        (true, false) => tag_path::strip_prefix_ignore_ascii_case(text, inner).is_some(),
        (false, true) => text
            .get(text.len().saturating_sub(inner.len())..)
            .is_some_and(|text| text.eq_ignore_ascii_case(inner)),
        (false, false) => contains_ignore_ascii_case(text, inner),
    }
}
pub(in crate::app) fn scoped_entry_matches(
    entry: &TagEntry,
    filter: &str,
    scope: BrowserSearchScope,
    keywords: &[String],
) -> bool {
    ScopedSearchQuery::new(filter).entry(entry, scope, keywords)
}
pub(in crate::app) fn scoped_folder_matches(path: &str, filter: &str) -> bool {
    ScopedSearchQuery::new(filter).folder(path)
}

/// The part of `path` below the folder `prefix` (its path and a separator,
/// compared without ASCII case), `""` for the folder itself, or `None` when
/// `path` is not in it. An empty prefix is the root, above everything.
pub(in crate::app) fn below_prefix<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    if prefix.is_empty() {
        return Some(path);
    }
    if let Some(rest) = tag_path::strip_prefix_ignore_ascii_case(path, prefix) {
        return Some(rest);
    }
    // The folder itself: its path is the prefix without the separator.
    let folder = &prefix[..prefix.len() - tag_path::SEPARATOR.len_utf8()];
    path.eq_ignore_ascii_case(folder).then_some("")
}

/// The prefix is normalized once by the search job, not once per tag.
pub(in crate::app) fn search_entry_is_beneath(entry: &TagEntry, prefix: &str) -> bool {
    prefix.is_empty()
        || (entry.display_path.len() > prefix.len()
            && entry
                .display_path
                .as_bytes()
                .iter()
                .take(prefix.len())
                .zip(prefix.as_bytes())
                .all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// Whether `haystack` contains `needle`, ignoring ASCII case, without
/// lowercasing a copy of either. For filters that test every row, every frame.
pub(in crate::app) fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    needle.is_empty()
        || haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether one tag matches the tag browser's filter. The grammar (all
/// case-insensitive): whitespace is AND (`elite arm`), `|` is OR
/// (`elite | rifle`), `^foo` anchors to the start of the filename and `foo$`
/// to its end, so `^foo$` is an exact filename match. A plain term matches
/// the filename, the group four-CC or the group name; an anchored term
/// matches the filename only, never a parent folder.
///
/// This parses `filter` on every call: a caller testing many tags builds
/// one [`ScopedSearchQuery`] and calls [`ScopedSearchQuery::tags_only`],
/// which every production caller does.
#[cfg(test)]
pub(in crate::app) fn entry_matches(entry: &TagEntry, filter: &str) -> bool {
    filter.is_empty() || ScopedSearchQuery::new(filter).tags_only(entry)
}

/// A human-readable warning for a degenerate browser filter, or `None` when it's
/// well-formed. The boolean grammar (space = AND, `|` = OR, `^`/`$` anchors) has
/// no hard syntax errors, so we flag the cases that silently misbehave: an empty
/// operand around `|`, and a term that is only an anchor.
pub(in crate::app) fn browser_filter_warning(filter: &str) -> Option<String> {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return None;
    }
    let operands: Vec<&str> = trimmed.split('|').collect();
    if operands.len() > 1 && operands.iter().any(|operand| operand.trim().is_empty()) {
        return Some("empty term around '|' — that side matches nothing".to_owned());
    }
    for operand in &operands {
        for term in operand.split_whitespace() {
            // A lone `$` is literal text, as the matchers read it; only a
            // longer term ends in an anchor.
            let inner = term.trim_start_matches('^');
            let inner = if term.len() > 1 {
                inner.strip_suffix('$').unwrap_or(inner)
            } else {
                inner
            };
            if inner.is_empty() {
                return Some(format!("'{term}' is only an anchor — matches everything"));
            }
        }
    }
    None
}

/// What one browser search looks for and where: the query, whether the
/// tree groups by tag group, the folder searched (relative to the source),
/// the loose root folders are walked under (`None` = no folder walk), and
/// which kinds of match the scope pills allow.
#[derive(Clone, Copy)]
pub(in crate::app) struct ScopedSearch<'a> {
    pub(in crate::app) query: &'a str,
    pub(in crate::app) groups: bool,
    pub(in crate::app) folder: &'a Path,
    pub(in crate::app) root: Option<&'a Path>,
    pub(in crate::app) scope: BrowserSearchScope,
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
    folder_paths: Arc<[String]>,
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
    folders: Option<Arc<[String]>>,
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
        entries: &Arc<Vec<TagEntry>>,
        search: ScopedSearch<'_>,
        keywords: &Arc<std::collections::BTreeMap<String, Vec<String>>>,
        ctx: &egui::Context,
    ) {
        let ScopedSearch { query, groups, folder, root, scope } = search;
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
        // Share the source's list (not a copy) once per revision, and keep it
        // across keystrokes.
        if self.snapshot_for != Some(snapshot_for) {
            self.snapshot = Arc::clone(entries);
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
        entries: &[TagEntry],
        search: ScopedSearch<'_>,
        keywords: &std::collections::BTreeMap<String, Vec<String>>,
    ) {
        let ScopedSearch { query, groups, folder, root, scope } = search;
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
    known_folders: Option<Arc<[String]>>,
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
                    Arc::from(paths)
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
    use crate::core::source::{TagEntry, TagEntryLocation};
    use std::path::PathBuf;

    /// The indices of the tags the browser's filter keeps, in order.
    fn compute_filter_matches(entries: &[TagEntry], filter: &str) -> Vec<usize> {
        let query = ScopedSearchQuery::new(filter);
        entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| query.tags_only(entry))
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn the_tag_filter_and_the_scoped_search_are_one_grammar() {
        let mut rifle = entry("objects\\weapons\\rifle.render_model", *b"mode");
        rifle.group_name = Some("render_model".into());
        for (filter, expected) in [
            ("rifle mode", true),
            ("RENDER_model", true),
            ("^rifle", true),
            ("^rifle.render_model$", true),
            ("model$", true),
            // Anchored terms test the filename only, never the group.
            ("^mode", false),
            // Parent folders are not part of a tag's name.
            ("weapons", false),
            ("pistol | rifle", true),
            ("", true),
        ] {
            assert_eq!(entry_matches(&rifle, filter), expected, "{filter:?}");
            assert_eq!(
                ScopedSearchQuery::new(filter).tags_only(&rifle),
                expected,
                "{filter:?}"
            );
        }
    }

    fn entry(display_path: &str, group: [u8; 4]) -> TagEntry {
        TagEntry {
            key: display_path.to_owned(),
            display_path: display_path.to_owned(),
            group_tag: u32::from_be_bytes(group),
            group_name: None,
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    #[test]
    fn search_scopes_match_folders_keywords_and_combined_terms() {
        let e = entry("objects\\brute\\armor.bitmap", *b"bitm");
        let tags = BrowserSearchScope {
            tags: true,
            folders: false,
            keywords: false,
        };
        let folders = BrowserSearchScope {
            tags: false,
            folders: true,
            keywords: false,
        };
        let keywords = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        let words = vec!["needs work".into(), "paddy".into()];
        assert!(scoped_entry_matches(&e, "armor", tags, &words));
        assert!(!scoped_entry_matches(&e, "brute", tags, &words));
        assert!(scoped_entry_matches(&e, "^BRUTE$", folders, &words));
        assert!(!scoped_entry_matches(&e, "armor", folders, &words));
        assert!(scoped_entry_matches(&e, "needs work", keywords, &words));
        assert!(!scoped_entry_matches(&e, "armor", keywords, &words));
        assert!(scoped_entry_matches(
            &e,
            "brute armor paddy",
            BrowserSearchScope {
                tags: true,
                folders: true,
                keywords: true
            },
            &words
        ));
        assert!(scoped_entry_matches(&e, "wrong | paddy", keywords, &words));
        assert_eq!(folders.hint(), "search folders");
        assert_eq!(
            BrowserSearchScope {
                tags: true,
                folders: false,
                keywords: true
            }
            .hint(),
            "search tags & keywords"
        );
        assert_eq!(BrowserSearchScope::default().hint(), "search tags");
    }

    #[test]
    fn scoped_cache_tracks_keyword_edits_and_keeps_empty_folder_matches() {
        let guard = crate::core::test_kits::guarded_temp_dir("folder-search");
        let root = guard.path().to_path_buf();
        std::fs::create_dir_all(root.join("empty_brute/nested")).unwrap();
        let mut cache = FilterCache::default();
        let e = entry("objects\\armor.bitmap", *b"bitm");
        let mut keywords = std::collections::BTreeMap::new();
        cache.refresh_scoped(
            1,
            std::slice::from_ref(&e),
            ScopedSearch {
                query: "brute",
                groups: false,
                folder: Path::new(""),
                root: Some(&root),
                scope: BrowserSearchScope {
                tags: false,
                folders: true,
                keywords: false,
            },
            },
            &keywords,
        );
        assert!(cache.entries.is_empty());
        assert_eq!(cache.tree.children[0].label, "empty_brute");
        assert_eq!(cache.tree.children[0].children[0].label, "nested");
        let keyword_scope = BrowserSearchScope {
            tags: false,
            folders: false,
            keywords: true,
        };
        cache.refresh_scoped(
            1,
            std::slice::from_ref(&e),
            ScopedSearch {
                query: "wip",
                groups: false,
                folder: Path::new("objects"),
                root: None,
                scope: keyword_scope,
            },
            &keywords,
        );
        assert!(cache.entries.is_empty());
        keywords.insert(e.key.clone(), vec!["wip".into()]);
        cache.refresh_scoped(
            1,
            std::slice::from_ref(&e),
            ScopedSearch {
                query: "wip",
                groups: false,
                folder: Path::new("objects"),
                root: None,
                scope: keyword_scope,
            },
            &keywords,
        );
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.tree.entries, vec![0]);
    }

    /// A folder carrying a keyword is found by a keyword search, though no
    /// tag in it carries the keyword and its name does not match.
    #[test]
    fn keyword_search_finds_folders_by_their_own_keywords() {
        let guard = crate::core::test_kits::guarded_temp_dir("folder-keywords");
        let root = guard.path().to_path_buf();
        std::fs::create_dir_all(root.join("objects/jiralhanae")).unwrap();
        std::fs::create_dir_all(root.join("objects/elite")).unwrap();
        let mut keywords = std::collections::BTreeMap::new();
        keywords.insert(
            crate::core::tag_key::folder_entry_key(&root, "objects\\jiralhanae"),
            vec!["brute".to_owned()],
        );
        let mut cache = FilterCache::default();
        cache.refresh_scoped(
            1,
            &[entry("objects\\armor.bitmap", *b"bitm")],
            ScopedSearch {
                query: "brute",
                groups: false,
                folder: Path::new(""),
                root: Some(&root),
                scope: BrowserSearchScope {
                tags: false,
                folders: false,
                keywords: true,
            },
            },
            &keywords,
        );
        assert!(cache.entries.is_empty());
        let objects = &cache.tree.children[0];
        assert_eq!(objects.label, "objects");
        let labels: Vec<_> = objects.children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["jiralhanae"]);
    }

    /// In a folder tab, a Folders-scope term matches only the folders below
    /// the tab: its own name, or a folder above it, matched every tag in it.
    #[test]
    fn a_folder_tab_search_matches_only_folders_below_the_tab() {
        let rifle = entry(r"objects\weapons\rifle\assault.weapon", *b"weap");
        let scope = BrowserSearchScope { tags: false, folders: true, keywords: false };
        let tab = r"objects\weapons\";
        let query = |text: &str| ScopedSearchQuery::new(text);
        assert!(!query("weapons").entry_beneath(&rifle, scope, &[], tab), "the tab's own name");
        assert!(!query("objects").entry_beneath(&rifle, scope, &[], tab), "a folder above the tab");
        assert!(query("rifle").entry_beneath(&rifle, scope, &[], tab), "a folder below it");
        assert!(query("weapons").entry(&rifle, scope, &[]), "from the root, every folder counts");
        assert_eq!(below_prefix(r"objects\weapons\rifle", tab), Some("rifle"));
        assert_eq!(below_prefix(r"Objects\Weapons", tab), Some(""), "the tab folder itself");
        assert_eq!(below_prefix("objects", tab), None);
        assert_eq!(below_prefix(r"objects\weaponsmith", tab), None);
    }

    /// A folder matches as a tag does: text by its name only under Folders
    /// and by its keywords only under Keywords, and a pill by an exact
    /// keyword. With the default (Tags only) scope, text plus a pill found a
    /// folder whose keywords merely contained the text.
    #[test]
    fn a_folder_matches_text_and_pills_by_the_search_scope() {
        let keywords = ["wip".to_owned(), "rockface".to_owned()];
        let query = ScopedSearchQuery::new(&keyword_query("rock", &["wip".to_owned()]));
        let tags_only = BrowserSearchScope::default();
        assert!(!query.folder_entry("drafts", &keywords, tags_only));
        let keywords_scope = BrowserSearchScope { tags: false, folders: false, keywords: true };
        assert!(query.folder_entry("drafts", &keywords, keywords_scope));
        let folders_scope = BrowserSearchScope { tags: false, folders: true, keywords: false };
        assert!(!query.folder_entry("drafts", &keywords, folders_scope), "no name has rock");
        assert!(query.folder_entry("rocks", &keywords, folders_scope), "named and tagged");
        assert!(!query.folder_entry("rocks", &[], folders_scope), "the pill needs its keyword");
    }

    /// A pill whose keyword holds a no-break space or a tab still matches
    /// that keyword, rather than splitting into two terms.
    #[test]
    fn a_pill_with_other_whitespace_still_matches_its_keyword() {
        let tag = entry("objects\\crate.model", *b"mode");
        let scope = BrowserSearchScope::default();
        for keyword in ["needs\u{a0}work", "needs\twork"] {
            let pill = keyword_query("", &[keyword.to_owned()]);
            assert!(scoped_entry_matches(&tag, &pill, scope, &[keyword.to_owned()]), "{keyword:?}");
            assert!(!scoped_entry_matches(&tag, &pill, scope, &["needs".to_owned()]), "{keyword:?}");
        }
    }

    /// A keyword pill matches its keyword exactly, whatever the scope:
    /// "wip" doesn't find "wip-old", and typed text still has to match too.
    /// A folder carrying it is found by its own keywords.
    #[test]
    fn keyword_pills_match_exactly_and_combine_with_typed_text() {
        let wip = entry("objects\\wip.model", *b"mode");
        let old = entry("objects\\old.model", *b"mode");
        let scope = BrowserSearchScope::default();
        let wip_keywords = ["wip".to_owned(), "to be deleted".to_owned()];
        let old_keywords = ["wip-old".to_owned()];
        let pill = keyword_query("", &["WIP".to_owned()]);
        assert!(scoped_entry_matches(&wip, &pill, scope, &wip_keywords));
        assert!(!scoped_entry_matches(&old, &pill, scope, &old_keywords));
        let spaced = keyword_query("", &["To Be Deleted".to_owned()]);
        assert!(scoped_entry_matches(&wip, &spaced, scope, &wip_keywords));
        let barred = keyword_query("", &["wip|old".to_owned()]);
        assert!(!scoped_entry_matches(&old, &barred, scope, &old_keywords), "a bar is no `|`");
        assert!(scoped_entry_matches(&old, &barred, scope, &["wip|old".to_owned()]));
        let with_text = keyword_query("old", &["wip".to_owned()]);
        assert!(!scoped_entry_matches(&wip, &with_text, scope, &wip_keywords));
        let either = keyword_query("wip | old", &["wip".to_owned()]);
        assert!(scoped_entry_matches(&wip, &either, scope, &wip_keywords));
        // An empty side of `|` finds nothing, not everything with the pill.
        let open_bar = keyword_query("old |", &["wip".to_owned()]);
        assert!(!scoped_entry_matches(&wip, &open_bar, scope, &wip_keywords));
        assert!(!scoped_folder_matches("wip", &pill), "a pill never matches a folder's name");
        assert_eq!(keyword_query(" plain ", &[]), "plain");
        // Text that is only bars finds nothing, pills or not, rather than
        // dropping the pills and finding every tag.
        for bars in ["|", "| |", " | "] {
            let only_bars = keyword_query(bars, &["wip".to_owned()]);
            assert!(!scoped_entry_matches(&wip, &only_bars, scope, &wip_keywords), "{bars:?}");
            assert!(!scoped_entry_matches(&old, &only_bars, scope, &old_keywords), "{bars:?}");
        }

        let guard = crate::core::test_kits::guarded_temp_dir("keyword-pills");
        let root = guard.path().to_path_buf();
        std::fs::create_dir_all(root.join("objects/drafts")).unwrap();
        let mut keywords = std::collections::BTreeMap::new();
        keywords.insert(
            crate::core::tag_key::folder_entry_key(&root, "objects\\drafts"),
            vec!["wip".to_owned()],
        );
        keywords.insert(wip.key.clone(), vec!["wip".to_owned()]);
        let mut cache = FilterCache::default();
        cache.refresh_scoped(
            1,
            &[wip.clone(), old],
            ScopedSearch {
                query: &pill,
                groups: false,
                folder: Path::new(""),
                root: Some(&root),
                scope: BrowserSearchScope { tags: true, folders: false, keywords: true },
            },
            &keywords,
        );
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].key, wip.key);
        let objects = &cache.tree.children[0];
        let labels: Vec<_> = objects.children.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["drafts"]);
    }

    #[test]
    fn matches_filename_not_parent_folders() {
        let entries = vec![
            entry("floodcombat_elite\\garbage\\hg_arm\\hg_arm.model", *b"mode"),
            entry("characters\\elite\\elite.model", *b"mode"),
        ];
        // "elite" should match only the tag whose *filename* contains it.
        let matches = compute_filter_matches(&entries, "elite");
        assert_eq!(matches, vec![1]);
    }

    #[test]
    fn matches_group_tag_and_is_case_insensitive() {
        let entries = vec![
            entry("fx\\spark.effect", *b"effe"),
            entry("weapons\\rifle.weapon", *b"weap"),
        ];
        // Group four-CC match, regardless of query case.
        assert_eq!(compute_filter_matches(&entries, "WEAP"), vec![1]);
    }

    #[test]
    fn reference_input_uses_fourcc_and_backslash_path_without_extension() {
        let e = entry("objects\\weapons\\rifle\\rifle.weapon", *b"weap");
        // "weap" four-CC, backslash path, extension stripped.
        assert_eq!(
            entry_reference_input(&e),
            "weap:objects\\weapons\\rifle\\rifle"
        );
    }

    #[test]
    fn malformed_filter_warnings() {
        // Well-formed filters: no warning.
        assert!(browser_filter_warning("").is_none());
        assert!(browser_filter_warning("elite").is_none());
        assert!(browser_filter_warning("arm | rifle").is_none());
        assert!(browser_filter_warning("^elite.model$").is_none());
        assert!(browser_filter_warning("weapon$").is_none());
        // Empty OR operand.
        assert!(browser_filter_warning("foo |").is_some());
        assert!(browser_filter_warning("a || b").is_some());
        // Anchor-only term.
        assert!(browser_filter_warning("^").is_some());
        assert!(browser_filter_warning("foo ^").is_some());
        assert!(browser_filter_warning("^$").is_some());
        // A lone `$` is literal text to the matchers, so it is no anchor.
        assert!(browser_filter_warning("$").is_none());
        assert!(browser_filter_warning("foo $").is_none());
        // Bars alone are warned about, and find nothing, as the warning says.
        let rifle = entry("weapons\\rifle.weapon", *b"weap");
        for bars in ["|", "| |", " | "] {
            assert!(browser_filter_warning(bars).is_some(), "{bars:?}");
            assert!(compute_filter_matches(std::slice::from_ref(&rifle), bars).is_empty(), "{bars:?}");
            assert!(!scoped_folder_matches("weapons", bars), "{bars:?}");
        }
    }

    #[test]
    fn boolean_and_or_and_anchors() {
        let entries = vec![
            entry("characters\\elite\\elite_arm.model", *b"mode"),
            entry("characters\\elite\\elite.model", *b"mode"),
            entry("weapons\\rifle.weapon", *b"weap"),
        ];
        // AND: both terms must match the same entry.
        assert_eq!(compute_filter_matches(&entries, "elite arm"), vec![0]);
        // OR: either side matches.
        assert_eq!(compute_filter_matches(&entries, "arm | rifle"), vec![0, 2]);
        // Prefix anchor on filename.
        assert_eq!(compute_filter_matches(&entries, "^elite_"), vec![0]);
        // Suffix anchor on filename.
        assert_eq!(compute_filter_matches(&entries, "weapon$"), vec![2]);
        // Exact filename anchor.
        assert_eq!(compute_filter_matches(&entries, "^elite.model$"), vec![1]);
    }

    #[test]
    fn folder_hlsl_include_collector_finds_nested_include_entries() {
        let entries = vec![
            entry("rasterizer\\hlsl\\ssao.hlsl_include", *b"hlsl"),
            entry("rasterizer\\hlsl\\post\\tonemap.hlsl_include", *b"hlsl"),
            entry("rasterizer\\bitmaps\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let rasterizer = tree
            .children
            .iter()
            .find(|node| node.label == "rasterizer")
            .expect("rasterizer folder");

        assert_eq!(
            collect_hlsl_include_keys(rasterizer, &entries),
            vec![
                "rasterizer\\hlsl\\ssao.hlsl_include".to_owned(),
                "rasterizer\\hlsl\\post\\tonemap.hlsl_include".to_owned(),
            ]
        );
    }

    #[test]
    fn folder_material_shader_collector_finds_nested_material_shader_entries() {
        let entries = vec![
            entry(
                "shaders\\material_shaders\\decals\\base.material_shader",
                *b"mats",
            ),
            entry(
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader",
                *b"mats",
            ),
            entry("shaders\\material_shaders\\decals\\noise.bitmap", *b"bitm"),
        ];
        let tree = crate::core::source::build_tree(&entries);
        let shaders = tree
            .children
            .iter()
            .find(|node| node.label == "shaders")
            .expect("shaders folder");

        assert_eq!(
            collect_material_shader_keys(shaders, &entries),
            vec![
                "shaders\\material_shaders\\decals\\base.material_shader".to_owned(),
                "shaders\\material_shaders\\decals\\palette\\palette.material_shader".to_owned(),
            ]
        );
    }

    /// An entry of `group` in `game`, named as that game names it.
    fn game_entry(game: GameId, group: [u8; 4]) -> TagEntry {
        let group_tag = u32::from_be_bytes(group);
        let name = crate::app::help::bundled_group_hierarchy(Some(game))
            .name(group_tag)
            .map(str::to_owned);
        assert!(
            name.is_some(),
            "{game:?} has no {}",
            String::from_utf8_lossy(&group)
        );
        TagEntry {
            key: format!("file:a.{group_tag:08x}"),
            display_path: "a".to_owned(),
            group_tag,
            group_name: name,
            location: TagEntryLocation::LooseFile(PathBuf::from("a")),
        }
    }

    #[test]
    fn tag_extract_menu_covers_every_group_with_an_asset_extractor() {
        for (game, group) in [
            (GameId::HaloReach, b"hlmt"),
            (GameId::HaloReach, b"mode"),
            (GameId::HaloCe, b"mode"),
            (GameId::HaloCe, b"mod2"),
            (GameId::HaloReach, b"coll"),
            (GameId::HaloCe, b"coll"),
            (GameId::HaloReach, b"phmo"),
            (GameId::HaloReach, b"jmad"),
            (GameId::HaloCe, b"antr"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{game:?} {}",
                String::from_utf8_lossy(group)
            );
        }
        // Per-asset extraction moved into this menu, so the button has to enable
        // for these groups too — otherwise the items are unreachable.
        for (game, group) in [
            (GameId::HaloReach, b"bitm"),
            (GameId::Halo4, b"mats"),
            (GameId::HaloReach, b"hlsl"),
        ] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // Level geometry: a BSP exports one ASS, and a scenario exports one per
        // BSP it references. The scenario's *script* items still sit inline
        // rather than in this menu, but its geometry item lives here, so the
        // menu must enable for both groups.
        for group in [b"sbsp", b"scnr"] {
            assert!(
                supports_tag_extract_menu(&game_entry(GameId::HaloReach, *group), Some(GameId::HaloReach)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A particle_model exports its source JMI plus one JMS per object.
        // `pmdf` is Halo 3 / Reach / Halo 4; `PRTM` is Halo 2's unrelated
        // tag of the same name, which routes through the same menu item.
        for (game, group) in [(GameId::HaloReach, b"pmdf"), (GameId::Halo2, b"PRTM")] {
            assert!(
                supports_tag_extract_menu(&game_entry(game, *group), Some(game)),
                "{} should enable the Extract menu",
                String::from_utf8_lossy(group)
            );
        }
        // A tag no extractor reads must leave it disabled. (A weapon used to
        // stand in here, but Extract animations follows an object's model.)
        assert!(!supports_tag_extract_menu(
            &game_entry(GameId::HaloReach, *b"effe"),
            Some(GameId::HaloReach),
        ));
        // A model FOURCC its game doesn't name as one, or doesn't name at all,
        // is not a model: the FOURCC alone says nothing.
        let mut renamed = game_entry(GameId::HaloReach, *b"mode");
        renamed.group_name = Some("structure_meta".to_owned());
        assert!(!supports_tag_geometry_extraction(&renamed));
        renamed.group_name = None;
        assert!(!supports_tag_geometry_extraction(&renamed));
    }

    #[test]
    fn source_refresh_keeps_search_rows_until_replacement_but_query_changes_clear_them() {
        let entries = vec![TagEntry { key: "tag".to_owned(), display_path: "tag.bitmap".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"), group_name: None,
            location: crate::core::source::TagEntryLocation::LooseFile("tag.bitmap".into()) }];
        let entries = Arc::new(entries);
        let ctx = egui::Context::default();
        let keywords = Arc::new(std::collections::BTreeMap::new());
        let mut cache = FilterCache::default();
        cache.refresh_scoped_async(1, &entries, ScopedSearch { query: "tag", groups: false, folder: Path::new(""), root: None, scope: BrowserSearchScope::default() }, &keywords, &ctx);
        cache.entries = entries.to_vec();
        cache.tree = crate::core::source::build_tree(&cache.entries);
        cache.refresh_scoped_async(2, &entries, ScopedSearch { query: "tag", groups: false, folder: Path::new(""), root: None, scope: BrowserSearchScope::default() }, &keywords, &ctx);
        assert!(cache.is_searching());
        assert!(!cache.waiting_for_results());
        assert_eq!(cache.entries.len(), 1);
        cache.refresh_scoped_async(2, &entries, ScopedSearch { query: "different", groups: false, folder: Path::new(""), root: None, scope: BrowserSearchScope::default() }, &keywords, &ctx);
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
        let entries = Arc::new(entries);
        let keywords = Arc::new(std::collections::BTreeMap::new());
        let ctx = egui::Context::default();
        let mut cache = FilterCache::default();
        for query in ["t", "ta", "tag"] {
            cache.refresh_scoped_async(
                1,
                &entries,
                ScopedSearch {
                    query,
                    groups: false,
                    folder: Path::new(""),
                    root: None,
                    scope: BrowserSearchScope::default(),
                },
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
            &entries,
            ScopedSearch {
                query: "tag",
                groups: false,
                folder: Path::new(""),
                root: None,
                scope: BrowserSearchScope::default(),
            },
            &keywords,
            &ctx,
        );
        let snapshot = Arc::clone(&cache.snapshot);
        cache.refresh_scoped_async(
            1,
            &entries,
            ScopedSearch {
                query: "^tag9999.bitmap$",
                groups: false,
                folder: Path::new(""),
                root: None,
                scope: BrowserSearchScope::default(),
            },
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
                &entries,
                ScopedSearch {
                    query: "^tag9999.bitmap$",
                    groups: false,
                    folder: Path::new(""),
                    root: None,
                    scope: BrowserSearchScope::default(),
                },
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
                &entries,
                ScopedSearch {
                    query: "^tag9999.bitmap$",
                    groups: false,
                    folder: Path::new(""),
                    root: None,
                    scope: BrowserSearchScope::default(),
                },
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
