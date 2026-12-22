//! Find-in-tag state shared by the dialog, matcher, and field renderer.

/// Set of documents searched by the Find dialog.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(in crate::app) enum FindWithin {
    #[default]
    CurrentTag,
    OpenTags,
    AllTags,
}

impl FindWithin {
    /// User-facing scope name shown in the Find dialog.
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::CurrentTag => "Current Tag",
            Self::OpenTags => "Open Tags",
            Self::AllTags => "All Tags",
        }
    }
}

/// Which parts of a schema-backed tag participate in Find.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::app) struct FindLookIn {
    pub(in crate::app) field_names: bool,
    pub(in crate::app) field_values: bool,
    pub(in crate::app) blocks: bool,
}

impl Default for FindLookIn {
    fn default() -> Self {
        Self {
            field_names: true,
            field_values: true,
            blocks: false,
        }
    }
}

impl FindLookIn {
    /// Compact summary shown on the multi-select menu button.
    pub(in crate::app) fn label(self) -> &'static str {
        match (self.field_names, self.field_values, self.blocks) {
            (true, true, false) => "Fields",
            (true, true, true) => "Fields + Blocks",
            (true, false, false) => "Field Names",
            (false, true, false) => "Field Values",
            (false, false, true) => "Blocks",
            (true, false, true) => "Names + Blocks",
            (false, true, true) => "Values + Blocks",
            (false, false, false) => "Nothing",
        }
    }

    /// Whether scalar field values participate in this target mode.
    pub(in crate::app) fn includes_values(self) -> bool {
        self.field_values
    }

    /// Whether non-block field labels participate in this target mode.
    pub(in crate::app) fn includes_field_names(self) -> bool {
        self.field_names
    }

    /// Whether block and fixed-array labels participate in this target mode.
    pub(in crate::app) fn includes_blocks(self) -> bool {
        self.blocks
    }

    pub(in crate::app) fn is_empty(self) -> bool {
        !self.field_names && !self.field_values && !self.blocks
    }
}

/// Render surface on which one textual match occurs.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::app) enum FindTargetKind {
    Label,
    Value,
    /// One option of a flags field, by its bit: the label the flags panel
    /// paints beside that option's checkbox.
    FlagOption(u32),
    Block,
    Documentation,
    StringId(usize),
    StringText { index: usize, language: usize },
    /// Not a match: where a walk met a shader grid (a shader page, or a shader the tag
    /// embeds), which is searched as the grid shows it once the walk is back on the UI
    /// thread, where grids are built. Its text says which grid
    /// ([`super::GridPlaceholder`]). Never shown or counted.
    GridPlaceholder,
    /// A value a shader grid shows that Replace leaves alone: a dropdown's or
    /// category's option, a colour, or a value the shader doesn't set itself (its
    /// default). Found with Field Values as [`Self::Value`] is; the grid's values
    /// Replace can rewrite are `Value`s.
    GridShownValue,
}

impl FindTargetKind {
    pub(in crate::app) fn string_row(self) -> Option<usize> {
        match self {
            Self::StringId(index) | Self::StringText { index, .. } => Some(index),
            _ => None,
        }
    }

    /// Whether Replace can rewrite a match of this kind: field values,
    /// string text and string IDs.
    pub(in crate::app) fn is_replaceable(self) -> bool {
        matches!(self, Self::Value | Self::StringId(_) | Self::StringText { .. })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(in crate::app) enum StringFindLanguage {
    #[default]
    Current,
    All,
    Language(usize),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::app) struct StringFindOptions {
    pub(in crate::app) selected_rows: bool,
    pub(in crate::app) ids: bool,
    pub(in crate::app) text: bool,
    pub(in crate::app) language: StringFindLanguage,
}

impl Default for StringFindOptions {
    fn default() -> Self {
        Self {
            selected_rows: false,
            ids: true,
            text: true,
            language: StringFindLanguage::Current,
        }
    }
}

/// The pane that opened string Find. The kit and pane scope prevent identical
/// tag paths in another workspace or split pane from receiving its navigation.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct StringFindContext {
    pub(in crate::app) selected: std::collections::BTreeSet<usize>,
    pub(in crate::app) kit: crate::app::kits::KitId,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) scope: String,
    pub(in crate::app) game: Option<crate::core::game::GameId>,
    pub(in crate::app) definitions_root: Option<std::path::PathBuf>,
    pub(in crate::app) language: usize,
    pub(in crate::app) languages: Vec<String>,
    pub(in crate::app) has_ids: bool,
    pub(in crate::app) editor_active: bool,
}

/// One exact substring occurrence in one indexed tag field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::app) struct FindOccurrence {
    pub(in crate::app) tag_key: String,
    pub(in crate::app) field_path: String,
    pub(in crate::app) kind: FindTargetKind,
    /// The matched text, shared by every match in it.
    pub(in crate::app) text: std::sync::Arc<str>,
    pub(in crate::app) range: std::ops::Range<usize>,
}

impl FindOccurrence {
    /// Whether Replace can rewrite this match: a field value or string, or a value a
    /// shader grid's text box or tag reference holds for the shader itself.
    pub(in crate::app) fn is_replaceable(&self) -> bool {
        self.kind.is_replaceable()
    }
}

/// Find's matches, with a generation that changes whenever they may have:
/// any mutable access bumps it. What is drawn from the matches each frame (the
/// scroll bar's marks) keys its cache on the generation, rather than hashing
/// every match every frame to learn that nothing changed. Bumping on access,
/// not on change, means no write can forget to.
#[derive(Default)]
pub(in crate::app) struct FindHits {
    /// Shared with the recent-results cache: a finished search and its recall
    /// hand the list over rather than copying it (up to 100,000 matches of two
    /// strings each). Written through [`Self::set`], or copied on a write while
    /// shared.
    list: std::sync::Arc<Vec<FindOccurrence>>,
    generation: u64,
    /// The kit the matches were searched in. Matches name tags by key alone,
    /// and two kits in a split view can show the same key, so whatever is
    /// drawn from them (the scroll bar's marks) checks the pane's kit first.
    kit: Option<crate::app::kits::KitId>,
}

fn next_find_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl FindHits {
    /// Changes whenever the matches may have; never repeats in a run, so a key
    /// holding one cannot match a later list by chance.
    pub(in crate::app) fn generation(&self) -> u64 {
        self.generation
    }

    /// The kit the matches were searched in, if any.
    pub(in crate::app) fn kit(&self) -> Option<crate::app::kits::KitId> {
        self.kit
    }

    /// Whether the matches are for `kit`'s tags.
    pub(in crate::app) fn are_for(&self, kit: crate::app::kits::KitId) -> bool {
        self.kit == Some(kit)
    }

    /// The matches searched in `kit`, replaced wholesale: no copy of the old
    /// list is made.
    pub(in crate::app) fn set(
        &mut self,
        kit: Option<crate::app::kits::KitId>,
        list: impl Into<std::sync::Arc<Vec<FindOccurrence>>>,
    ) {
        self.list = list.into();
        self.generation = next_find_generation();
        self.kit = kit;
    }

    /// The matches, shared rather than copied: a snapshot that holds them
    /// while they stay unchanged costs no copy, and a later write through
    /// [`std::ops::DerefMut`] copies them once, for the writer, if this is
    /// still held.
    pub(in crate::app) fn shared(&self) -> std::sync::Arc<Vec<FindOccurrence>> {
        self.list.clone()
    }

    /// No matches; the old list is dropped, not copied to be emptied.
    pub(in crate::app) fn clear(&mut self) {
        self.set(None, Vec::new());
    }
}

impl std::ops::Deref for FindHits {
    type Target = Vec<FindOccurrence>;
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl std::ops::DerefMut for FindHits {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.generation = next_find_generation();
        std::sync::Arc::make_mut(&mut self.list)
    }
}

/// An All Tags search's matches in the tags as saved, by tag: a tag that
/// changes takes only its own matches with it, and is searched again alone.
#[derive(Default)]
pub(in crate::app) struct ClosedHits {
    /// The kit searched. Keys mean nothing in another.
    pub(in crate::app) kit: Option<crate::app::kits::KitId>,
    /// The listing the search went through: the order of the results, and
    /// which tags have been searched.
    pub(in crate::app) listing: std::sync::Arc<Vec<crate::core::source::TagEntry>>,
    by_key: std::collections::HashMap<String, Vec<FindOccurrence>>,
    /// The tags searched again alone since the search of the whole kit
    /// started, each with the latest request for it: an older answer, the
    /// whole kit's included, read the tag before it changed.
    asked: std::collections::HashMap<String, u64>,
    /// Moves with every change of the matches, for the results merged from
    /// them.
    revision: u64,
    /// Stops the searches of single tags once nobody asks for them.
    stop: Option<StopOnDrop>,
}

/// Set in a request id of [`ClosedHits::ask_again`]: such an answer is of
/// some tags, not of the whole kit.
const SOME_TAGS: u64 = 1 << 63;

impl ClosedHits {
    /// Whether `request` is of a search of some tags rather than of the kit.
    pub(in crate::app) fn is_of_some_tags(request: u64) -> bool {
        request & SOME_TAGS != 0
    }

    /// No matches, of no kit; searches of single tags under way are stopped.
    pub(in crate::app) fn clear(&mut self) {
        let revision = self.revision;
        *self = Self { revision: revision.wrapping_add(1), ..Self::default() };
    }

    /// Start over for a search of every tag in `listing`.
    pub(in crate::app) fn start(
        &mut self,
        kit: crate::app::kits::KitId,
        listing: std::sync::Arc<Vec<crate::core::source::TagEntry>>,
    ) {
        self.clear();
        self.kit = Some(kit);
        self.listing = listing;
    }

    pub(in crate::app) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn expects(&self, request: u64) -> bool {
        self.asked.values().any(|&latest| latest == request)
    }

    /// Drops the matches of the tags at `keys`, and gives the request their
    /// next search answers to and the flag that stops it.
    pub(in crate::app) fn ask_again<'k>(
        &mut self,
        keys: impl IntoIterator<Item = &'k str>,
    ) -> (u64, std::sync::Arc<std::sync::atomic::AtomicBool>) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let request = SOME_TAGS | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for key in keys {
            if self.by_key.remove(key).is_some() {
                self.revision = self.revision.wrapping_add(1);
            }
            self.asked.insert(key.to_owned(), request);
        }
        let stop = self.stop.get_or_insert_with(|| StopOnDrop(Default::default())).0.clone();
        (request, stop)
    }

    /// Takes the matches of a search of the whole kit (`request` is `None`),
    /// or of the tags asked for with `request`, each in the order its page
    /// shows them. What an older answer says of a tag asked for since is left
    /// out.
    pub(in crate::app) fn take(&mut self, request: Option<u64>, occurrences: Vec<FindOccurrence>) {
        self.revision = self.revision.wrapping_add(1);
        for hit in occurrences {
            if self.asked.get(&hit.tag_key).copied() != request {
                continue;
            }
            match self.by_key.get_mut(&hit.tag_key) {
                Some(hits) => hits.push(hit),
                None => {
                    self.by_key.insert(hit.tag_key.clone(), vec![hit]);
                }
            }
        }
    }

    /// The matches of the tag at `key`.
    pub(in crate::app) fn of(&self, key: &str) -> &[FindOccurrence] {
        self.by_key.get(key).map(Vec::as_slice).unwrap_or_default()
    }

    /// Every match, in no particular order.
    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = &FindOccurrence> {
        self.by_key.values().flatten()
    }
}

/// Persistent state for the modeless Ctrl+F window.
#[derive(Default)]
pub(in crate::app) struct FindDialogState {
    pub(in crate::app) replace_mode: bool,
    pub(in crate::app) replace_run: Option<ReplaceRun>,
    pub(in crate::app) replacement: String,
    pub(in crate::app) replace_status: Option<String>,
    pub(in crate::app) find_look_in: Option<FindLookIn>,
    pub(in crate::app) all_requested: bool,
    pub(in crate::app) selection_run: Option<StringSelectionRun>,
    pub(in crate::app) open: bool,
    /// What Find searches for, as the window edits it: held whole, so a
    /// run, capture or filter compares against it in place.
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) string_context: Option<std::sync::Arc<StringFindContext>>,
    pub(in crate::app) filter_results: bool,
    pub(in crate::app) filter_run: Option<FindFilterRun>,
    pub(in crate::app) occurrences: FindHits,
    pub(in crate::app) active: Option<usize>,
    /// History restoration has no egui context; reveal its active row on the
    /// next refresh, through the same navigation used by Find Next.
    pub(in crate::app) reveal_restored_active: bool,
    pub(in crate::app) all_request_id: u64,
    pub(in crate::app) all_signature: Option<u64>,
    /// Every tag's matches as saved, by the last All Tags worker search and
    /// the searches of single tags since. Open tags are answered from their
    /// documents instead, so a tab opening or closing needs no new read of
    /// the kit.
    pub(in crate::app) all_closed: ClosedHits,
    /// The search under way and how it stands: reset together by
    /// [`FindProgress::stop`].
    pub(in crate::app) progress: FindProgress,
    /// Inputs `occurrences` was last computed from. Find refreshes every frame,
    /// and walking a large scenario takes far longer than a frame, so the walk
    /// runs only when this changes.
    pub(in crate::app) results_key: Option<FindResultsKey>,
    /// Render lookup built from `occurrences`, shared by every field widget.
    pub(in crate::app) matching_cells: std::sync::Arc<FindMatchingCells>,
    /// Find was pressed in Replace mode and `run` is walking the tags for
    /// it: the results are captured for replacing once it finishes. The key
    /// is the one it was pressed for; the search is dropped if that changes.
    pub(in crate::app) replace_pending: Option<FindResultsKey>,
    /// The slice and typing limit, shortened by tests; production always
    /// uses the defaults, so there are no knobs here outside tests.
    #[cfg(test)]
    pub(in crate::app) tuning: FindTuning,
}

/// Where Find's search stands: the walk under way (or the All Tags worker),
/// what it has counted, and what typing and stepping asked of it. Held
/// together so every place that drops a search (closing Find, a new query,
/// another mode, another string context) resets all of it with
/// [`Self::stop`], rather than each its own subset.
#[derive(Default)]
pub(in crate::app) struct FindProgress {
    /// The All Tags worker is reading tags.
    pub(in crate::app) searching: bool,
    /// The worker's tags read, of how many.
    pub(in crate::app) counts: Option<(usize, usize)>,
    /// Stops the All Tags worker once its search is dropped or another takes
    /// its place: a worker nobody waits for read the kit to its end beside
    /// the next one.
    pub(in crate::app) all_tags: Option<StopOnDrop>,
    /// A Current Tag or Open Tags search under way. After an edit to the
    /// searched tags, the matches shown stay the last results until it
    /// finishes; a change of query clears them first (`FindChanged`), so
    /// highlights stay blank while a slow run for the new query walks.
    pub(in crate::app) run: Option<FindRun>,
    /// The last such search took more than one slice: the next waits for a
    /// pause in typing before it starts.
    pub(in crate::app) slow_search: bool,
    /// Reveal the first match once the search under way finishes, as typing
    /// a query does when its results come at once.
    pub(in crate::app) jump_on_results: bool,
    /// The latest Current Tag and Open Tags results, oldest first, so going
    /// back over typed letters, or typing more, needs no new walk.
    pub(in crate::app) recent: Vec<FindRecent>,
    /// The matches stop at [`super::FIND_TYPING_LIMIT`]: the counter shows
    /// a `+`.
    pub(in crate::app) capped: bool,
    /// Search for every match even while typing: set by stepping through
    /// capped results, until the query changes.
    pub(in crate::app) full_results: bool,
    /// A step through capped results that would wrap past either end, waiting
    /// for every match: only then is the last match (or the one after the
    /// cap) known.
    pub(in crate::app) step_when_complete: Option<isize>,
}

impl FindProgress {
    /// Drop the search under way and what it counted, as a new query or
    /// scope needs. The remembered results (`recent`) and whether searches
    /// here are slow are kept: they still hold for the tags searched.
    pub(in crate::app) fn stop(&mut self) {
        self.searching = false;
        self.counts = None;
        self.all_tags = None;
        self.run = None;
        self.jump_on_results = false;
        self.capped = false;
        self.full_results = false;
        self.step_when_complete = None;
    }
}

/// Find's knobs that tests turn: how long a frame spends on a slow search
/// (none at all, so a search stops at every chance on any machine), and the
/// typing limit, when not [`super::FIND_TYPING_LIMIT`].
#[cfg(test)]
#[derive(Default)]
pub(in crate::app) struct FindTuning {
    pub(in crate::app) slice: Option<std::time::Duration>,
    pub(in crate::app) typing_limit: Option<usize>,
}

/// What a set of Find results was computed from: a hash of everything but
/// the query (kit, options, the searched documents and their revisions), and
/// the query itself, kept apart so that searches of the same tags with other
/// queries can be told apart from the rest. Find compares it every frame;
/// it used to be one formatted string of all of that, rebuilt each time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::app) struct FindResultsKey {
    pub(in crate::app) base: u64,
    pub(in crate::app) query: String,
}

/// One remembered set of Find results and the results key they are for.
pub(in crate::app) struct FindRecent {
    pub(in crate::app) key: FindResultsKey,
    /// Shared with the results shown, when they are these.
    pub(in crate::app) occurrences: std::sync::Arc<Vec<FindOccurrence>>,
    /// Every match, not just the first [`super::FIND_TYPING_LIMIT`].
    pub(in crate::app) complete: bool,
}

/// A search over open documents (Current Tag, Open Tags, the open half of
/// All Tags, or a Replace pass). Its first slice is walked in the frame that
/// starts it, so a small tag answers at once; a walk that outgrows it goes on
/// on a worker over the documents shared (see [`FindRunWorker`]), so a large
/// tag never holds up a frame.
pub(in crate::app) struct FindRun {
    /// The results key it is for: a different one starts a new search.
    pub(in crate::app) key: FindResultsKey,
    /// The most matches it keeps, if not all.
    pub(in crate::app) limit: Option<usize>,
    /// When it may start, in egui time.
    pub(in crate::app) start_at: f64,
    /// The tags to search, in order, and which of them is under way.
    pub(in crate::app) tags: Vec<String>,
    pub(in crate::app) tag: usize,
    pub(in crate::app) cursor: super::FindCursor,
    /// The struct plans the tag under way has needed so far, kept between
    /// slices so each definition is planned once a run, not once a slice.
    pub(in crate::app) plans: super::find::FindPlanCache,
    /// Frames it has walked in.
    pub(in crate::app) slices: usize,
    pub(in crate::app) occurrences: Vec<FindOccurrence>,
    /// Set once the walk outgrew its first frame's slice: the rest runs on
    /// a worker over the documents shared, and this waits for its answer.
    pub(in crate::app) worker: Option<FindRunWorker>,
}

/// The worker half of a [`FindRun`]: which hand-off it is (an answer from
/// an earlier run with the same key is not this one's), its answer once in,
/// and the flag that stops it when the run is dropped, so the worker lets go
/// of the documents it shares instead of walking on for nobody.
pub(in crate::app) struct FindRunWorker {
    pub(in crate::app) id: u64,
    pub(in crate::app) done: Option<(Vec<FindOccurrence>, bool)>,
    pub(in crate::app) _cancel: StopOnDrop,
}

/// A worker's stop flag, raised when whoever waits for the worker lets go of
/// it.
pub(in crate::app) struct StopOnDrop(pub(in crate::app) std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The fields Find has matches in: tag key, then field path, then the
/// surfaces matched there. Nested by key and path so every drawn field can ask
/// with the borrowed names it already has; a set of owned tuples needed two
/// fresh `String`s per probe, per field, per frame.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct FindMatchingCells {
    by_tag: std::collections::HashMap<String, std::collections::HashMap<String, Vec<FindTargetKind>>>,
    len: usize,
}

impl FindMatchingCells {
    pub(in crate::app) fn contains(&self, tag_key: &str, field_path: &str, kind: FindTargetKind) -> bool {
        self.by_tag
            .get(tag_key)
            .and_then(|paths| paths.get(field_path))
            .is_some_and(|kinds| kinds.contains(&kind))
    }

    /// Add one cell; `false` when it was already there.
    pub(in crate::app) fn insert(&mut self, tag_key: String, field_path: String, kind: FindTargetKind) -> bool {
        let kinds = self.by_tag.entry(tag_key).or_default().entry(field_path).or_default();
        if kinds.contains(&kind) {
            return false;
        }
        kinds.push(kind);
        self.len += 1;
        true
    }

    #[cfg(test)]
    pub(in crate::app) fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = (&str, &str, FindTargetKind)> + '_ {
        self.by_tag.iter().flat_map(|(tag_key, paths)| {
            paths.iter().flat_map(move |(field_path, kinds)| {
                kinds.iter().map(move |&kind| (tag_key.as_str(), field_path.as_str(), kind))
            })
        })
    }
}

impl<'a> IntoIterator for &'a FindMatchingCells {
    type Item = (&'a str, &'a str, FindTargetKind);
    type IntoIter = Box<dyn Iterator<Item = (&'a str, &'a str, FindTargetKind)> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

/// The same cells, in whatever order they were added.
impl PartialEq for FindMatchingCells {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self
                .iter()
                .all(|(tag_key, field_path, kind)| other.contains(tag_key, field_path, kind))
    }
}

impl Eq for FindMatchingCells {}

impl FromIterator<(String, String, FindTargetKind)> for FindMatchingCells {
    fn from_iter<I: IntoIterator<Item = (String, String, FindTargetKind)>>(iter: I) -> Self {
        let mut cells = Self::default();
        for (tag_key, field_path, kind) in iter {
            cells.insert(tag_key, field_path, kind);
        }
        cells
    }
}

pub(in crate::app) struct FindFilterRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) kit: crate::app::kits::KitId,
    pub(in crate::app) selected_tag: Option<String>,
    pub(in crate::app) cells: std::sync::Arc<FindMatchingCells>,
    pub(in crate::app) context: Option<std::sync::Arc<StringFindContext>>,
}

/// What Find searches for, as the Find window edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct FindQuery {
    pub(in crate::app) text: String,
    pub(in crate::app) within: FindWithin,
    pub(in crate::app) look_in: FindLookIn,
    pub(in crate::app) match_case: bool,
    pub(in crate::app) whole_word: bool,
    pub(in crate::app) strings: Option<StringFindOptions>,
}

impl FindQuery {
    /// Whether this query runs only when asked (the Find button or Enter)
    /// rather than as it is typed: in Replace, over all tags, or over the
    /// selected string rows.
    pub(in crate::app) fn is_explicit(&self, replace_mode: bool) -> bool {
        replace_mode
            || self.within == FindWithin::AllTags
            || self.strings.as_ref().is_some_and(|options| options.selected_rows)
    }
}

pub(in crate::app) struct StringSelectionRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) context: std::sync::Arc<StringFindContext>,
    /// The document's content stamp when the rows were read.
    pub(in crate::app) document_stamp: crate::core::document::ContentStamp,
    pub(in crate::app) document_id: u64,
    pub(in crate::app) rows: Vec<blam_tags::string_list::StringEntry>,
    pub(in crate::app) changed: bool,
}

/// One open document a Replace capture holds, with the stamps it had when
/// they were last taken: compared as numbers, not as their `Debug` text.
pub(in crate::app) struct CapturedDocument {
    pub(in crate::app) key: String,
    pub(in crate::app) id: u64,
    /// [`TagDocument::layout_stamp`](crate::core::document::TagDocument::layout_stamp).
    pub(in crate::app) layout: crate::core::document::LayoutStamp,
    /// [`TagDocument::content_stamp`](crate::core::document::TagDocument::content_stamp).
    pub(in crate::app) content: crate::core::document::ContentStamp,
}

/// Membership stays fixed until the next explicit Find. Content stamps
/// distinguish our validated replacements from other edits needing a refresh.
pub(in crate::app) struct ReplaceRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) kit: crate::app::kits::KitId,
    pub(in crate::app) selected_tag: Option<String>,
    pub(in crate::app) documents: Vec<CapturedDocument>,
    pub(in crate::app) matching_cells: std::sync::Arc<FindMatchingCells>,
    pub(in crate::app) changed: bool,
}

impl FindDialogState {
    /// How long a frame spends on a search that takes more than one.
    pub(in crate::app) fn slice(&self) -> std::time::Duration {
        // A test's search finishes in its first slice unless the test asks
        // for the worker (a zero slice): the 8 ms a frame gives sent small
        // tags to a worker whenever tests ran beside other work, and results
        // a test read straight after were not there yet.
        #[cfg(test)]
        return self.tuning.slice.unwrap_or(std::time::Duration::from_secs(60));
        #[cfg(not(test))]
        super::find::FIND_SLICE
    }

    /// How many matches a search while typing stops at.
    pub(in crate::app) fn typing_limit(&self) -> usize {
        #[cfg(test)]
        if let Some(limit) = self.tuning.typing_limit {
            return limit;
        }
        super::FIND_TYPING_LIMIT
    }

    /// Whether a search is still on its way to `occurrences`.
    pub(in crate::app) fn busy(&self) -> bool {
        self.progress.searching || self.progress.run.is_some()
    }

    pub(in crate::app) fn explicit_find(&self) -> bool {
        self.query.is_explicit(self.replace_mode)
    }

    pub(in crate::app) fn replace_needs_refresh(&self) -> bool {
        self.replace_run.as_ref().is_none_or(|run| run.changed || !self.query_is(&run.query))
            || self.query.strings.as_ref().is_some_and(|options| {
                self.selection_run.as_ref().is_none_or(|run| self.string_context.as_ref().is_none_or(|context|
                    context.kit != run.context.kit || context.tag_key != run.context.tag_key || context.scope != run.context.scope
                    || (options.selected_rows && context.selected != run.context.selected)
                    || (options.language == StringFindLanguage::Current && context.language != run.context.language)))
            })
    }
    pub(in crate::app) fn selection_needs_refresh(&self) -> bool {
        self.selection_run.as_ref().is_none_or(|run| {
            run.changed || !self.query_is(&run.query) || self.string_context.as_ref().is_none_or(|context|
                context.kit != run.context.kit || context.tag_key != run.context.tag_key
                || context.scope != run.context.scope || context.selected != run.context.selected
                || (run.query.strings.as_ref().is_some_and(|options| options.language == StringFindLanguage::Current)
                    && context.language != run.context.language))
        })
    }
    /// Whether `query` is the query as it stands, compared in place.
    pub(in crate::app) fn query_is(&self, query: &FindQuery) -> bool {
        *query == self.query
    }

    /// A copy of the query as it stands, for a run or capture to keep.
    pub(in crate::app) fn query(&self) -> FindQuery {
        self.query.clone()
    }

    pub(in crate::app) fn set_query(&mut self, query: FindQuery) {
        self.query = query;
    }

    /// Currently selected occurrence, if its stored index remains valid.
    pub(in crate::app) fn active_occurrence(&self) -> Option<&FindOccurrence> {
        self.active.and_then(|index| self.occurrences.get(index))
    }

    /// Close Find and discard transient results while preserving its options.
    pub(in crate::app) fn close(&mut self) {
        self.replace_run = None;
        self.replace_pending = None;
        self.all_requested = false;
        self.selection_run = None;
        self.open = false;
        self.active = None;
        self.reveal_restored_active = false;
        self.occurrences.clear();
        self.results_key = None;
        self.matching_cells = Default::default();
        self.filter_results = false;
        self.filter_run = None;
        self.all_signature = None;
        self.all_closed.clear();
        self.progress.stop();
        self.progress.recent.clear();
    }
}

/// Render-only Find data installed in egui temporary memory each frame, behind
/// an `Arc`: every field widget fetches it, and egui hands out clones.
pub(in crate::app) struct FindRenderSnapshot {
    pub(in crate::app) query: String,
    pub(in crate::app) match_case: bool,
    pub(in crate::app) whole_word: bool,
    pub(in crate::app) active: Option<FindOccurrence>,
    pub(in crate::app) matching_cells: std::sync::Arc<FindMatchingCells>,
    pub(in crate::app) string_context: Option<std::sync::Arc<StringFindContext>>,
    pub(in crate::app) filter_results: bool,
}

/// Identity of the Foundation field currently being painted. Shared
/// strings, because every findable text drawn in the field fetches a copy
/// from egui's temp data.
#[derive(Clone)]
pub(in crate::app) struct FindRenderCell {
    pub(in crate::app) tag_key: std::sync::Arc<str>,
    pub(in crate::app) field_path: std::sync::Arc<str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dropping a search drops all of how it stood (the walk, its counts,
    /// the cap, and what typing and stepping asked of it) and keeps only
    /// what still holds for the tags: the remembered results and whether
    /// searches of them are slow.
    #[test]
    fn stopping_a_search_resets_all_of_its_progress_but_what_still_holds() {
        let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut progress = FindProgress {
            searching: true,
            counts: Some((1, 2)),
            all_tags: Some(StopOnDrop(stopped.clone())),
            run: Some(FindRun {
                key: FindResultsKey { base: 1, query: "q".to_owned() },
                limit: None,
                start_at: 0.0,
                tags: Vec::new(),
                tag: 0,
                cursor: Default::default(),
                plans: Default::default(),
                slices: 0,
                occurrences: Vec::new(),
                worker: None,
            }),
            slow_search: true,
            jump_on_results: true,
            recent: vec![FindRecent {
                key: FindResultsKey { base: 1, query: "q".to_owned() },
                occurrences: Default::default(),
                complete: true,
            }],
            capped: true,
            full_results: true,
            step_when_complete: Some(1),
        };
        progress.stop();
        assert!(!progress.searching && progress.counts.is_none() && progress.run.is_none());
        assert!(!progress.jump_on_results && !progress.capped && !progress.full_results);
        assert!(progress.step_when_complete.is_none());
        assert!(progress.slow_search && progress.recent.len() == 1, "kept: they hold for the tags");
        assert!(progress.all_tags.is_none() && stopped.load(std::sync::atomic::Ordering::Relaxed), "the worker is told");
    }

    /// A tag that changed is asked for alone: its old matches go, and an
    /// answer that read it before it changed, the whole kit's or an earlier
    /// one of its own, brings them back no more. The other tags keep theirs.
    #[test]
    fn only_the_latest_search_of_a_changed_tag_says_what_it_holds() {
        let hit = |key: &str, text: &str| FindOccurrence {
            tag_key: key.into(),
            field_path: "field".into(),
            kind: FindTargetKind::Value,
            text: text.into(),
            range: 0..1,
        };
        let texts = |hits: &ClosedHits, key: &str| hits.of(key).iter().map(|hit| hit.text.to_string()).collect::<Vec<_>>();
        let mut hits = ClosedHits::default();
        hits.start(crate::app::kits::KitId(1), Default::default());
        hits.take(None, vec![hit("a", "old"), hit("b", "kept")]);

        let before = hits.revision();
        let (first, _) = hits.ask_again(["a"]);
        assert!(ClosedHits::is_of_some_tags(first) && !ClosedHits::is_of_some_tags(1));
        assert!(texts(&hits, "a").is_empty(), "its matches were of the tag before the change");
        assert_ne!(hits.revision(), before);
        let (second, stop) = hits.ask_again(["a"]);
        hits.take(Some(first), vec![hit("a", "between")]);
        assert!(texts(&hits, "a").is_empty(), "read before the second change");
        hits.take(None, vec![hit("a", "old"), hit("c", "late")]);
        assert_eq!((texts(&hits, "a").len(), texts(&hits, "c").len()), (0, 1), "the whole kit's search read it before both");
        hits.take(Some(second), vec![hit("a", "new"), hit("a", "new too")]);
        assert_eq!(texts(&hits, "a"), ["new", "new too"]);
        assert_eq!(texts(&hits, "b"), ["kept"]);

        assert!(!stop.load(std::sync::atomic::Ordering::Relaxed));
        hits.clear();
        assert!(stop.load(std::sync::atomic::Ordering::Relaxed), "nobody waits for them any more");
        assert!(hits.iter().next().is_none() && hits.kit.is_none());
    }

    /// What the scroll-bar marks are cached on: every way of changing the
    /// matches moves the generation, and reading them does not.
    #[test]
    fn find_hits_move_their_generation_on_every_write_and_no_read() {
        let hit = |text: &str| FindOccurrence {
            tag_key: "tag".into(),
            field_path: "field".into(),
            kind: FindTargetKind::Value,
            text: text.into(),
            range: 0..1,
        };
        let mut hits = FindHits::default();
        let mut seen = vec![hits.generation()];
        let mut moved = |hits: &FindHits, how: &str| {
            assert!(!seen.contains(&hits.generation()), "{how} left the generation where it was");
            seen.push(hits.generation());
        };
        *hits = vec![hit("a"), hit("b")];
        moved(&hits, "replacing the list");
        hits.push(hit("c"));
        moved(&hits, "adding a match");
        hits.iter_mut().for_each(|hit| hit.range = 0..0);
        moved(&hits, "editing matches in place");
        hits.retain(|hit| &*hit.text != "b");
        moved(&hits, "dropping a match");
        hits.clear();
        moved(&hits, "clearing");

        let before = hits.generation();
        let _ = (hits.len(), hits.iter().count(), !hits.is_empty());
        assert_eq!(hits.generation(), before, "reading the matches moved the generation");
    }

    /// Matches remember the kit they were searched in, through edits in
    /// place, and forget it when cleared.
    #[test]
    fn find_hits_belong_to_the_kit_they_were_searched_in() {
        use crate::app::kits::KitId;
        let hit = FindOccurrence {
            tag_key: "tag".into(),
            field_path: "field".into(),
            kind: FindTargetKind::Value,
            text: "a".into(),
            range: 0..1,
        };
        let mut hits = FindHits::default();
        assert!(!hits.are_for(KitId(1)), "no matches belong to no kit");
        hits.set(Some(KitId(1)), vec![hit.clone()]);
        assert!(hits.are_for(KitId(1)));
        assert!(!hits.are_for(KitId(2)), "another kit showing the same key has none");
        hits.push(hit);
        assert!(hits.are_for(KitId(1)), "an edit in place keeps the kit");
        hits.clear();
        assert_eq!(hits.kit(), None);
    }

    /// A field is looked up by borrowed names, each surface counts once, and
    /// two sets holding the same cells compare equal whatever order they
    /// were filled in.
    #[test]
    fn matching_cells_answer_borrowed_lookups_and_ignore_insertion_order() {
        let a = [
            ("tag".to_owned(), "field".to_owned(), FindTargetKind::Value),
            ("tag".to_owned(), "field".to_owned(), FindTargetKind::Label),
            ("other".to_owned(), String::new(), FindTargetKind::StringId(3)),
        ];
        let forward: FindMatchingCells = a.iter().cloned().collect();
        let backward: FindMatchingCells = a.iter().rev().cloned().chain(a.iter().cloned()).collect();

        assert_eq!(forward.len(), 3, "a repeated cell is held once");
        assert_eq!(forward, backward);
        assert!(forward.contains("tag", "field", FindTargetKind::Label));
        assert!(!forward.contains("tag", "field", FindTargetKind::Block));
        assert!(!forward.contains("tag", "missing", FindTargetKind::Value));
        assert!(forward.contains("other", "", FindTargetKind::StringId(3)));
        assert_eq!(forward.iter().count(), 3);
        assert_ne!(forward, FindMatchingCells::default());
    }
}
