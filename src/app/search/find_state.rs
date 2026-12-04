//! Find-in-tag state shared by the dialog, matcher, and field renderer.

/// Set of documents searched by the Find dialog.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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
    Block,
    Documentation,
    StringId(usize),
    StringText { index: usize, language: usize },
}

impl FindTargetKind {
    pub(in crate::app) fn string_row(self) -> Option<usize> {
        match self {
            Self::StringId(index) | Self::StringText { index, .. } => Some(index),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) enum StringFindLanguage {
    #[default]
    Current,
    All,
    Language(usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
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
#[derive(Clone, Debug)]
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

    /// The matches, replaced wholesale: no copy of the old list is made.
    pub(in crate::app) fn set(&mut self, list: impl Into<std::sync::Arc<Vec<FindOccurrence>>>) {
        self.list = list.into();
        self.generation = next_find_generation();
    }

    /// No matches; the old list is dropped, not copied to be emptied.
    pub(in crate::app) fn clear(&mut self) {
        self.set(Vec::new());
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
    pub(in crate::app) query: String,
    pub(in crate::app) within: FindWithin,
    pub(in crate::app) look_in: FindLookIn,
    pub(in crate::app) strings: Option<StringFindOptions>,
    pub(in crate::app) string_context: Option<StringFindContext>,
    pub(in crate::app) match_case: bool,
    pub(in crate::app) whole_word: bool,
    pub(in crate::app) filter_results: bool,
    pub(in crate::app) filter_run: Option<FindFilterRun>,
    pub(in crate::app) occurrences: FindHits,
    pub(in crate::app) active: Option<usize>,
    /// History restoration has no egui context; reveal its active row on the
    /// next refresh, through the same navigation used by Find Next.
    pub(in crate::app) reveal_restored_active: bool,
    pub(in crate::app) all_request_id: u64,
    pub(in crate::app) all_signature: Option<String>,
    pub(in crate::app) all_closed_occurrences: Vec<FindOccurrence>,
    pub(in crate::app) all_order: Vec<String>,
    pub(in crate::app) searching: bool,
    pub(in crate::app) progress: Option<(usize, usize)>,
    pub(in crate::app) unreadable: usize,
    /// Inputs `occurrences` was last computed from. Find refreshes every frame,
    /// and walking a large scenario takes far longer than a frame, so the walk
    /// runs only when this changes.
    pub(in crate::app) results_key: Option<String>,
    /// Render lookup built from `occurrences`, shared by every field widget.
    pub(in crate::app) matching_cells: std::sync::Arc<FindMatchingCells>,
    /// A Current Tag or Open Tags search under way. `occurrences` keeps the
    /// last results until it finishes.
    pub(in crate::app) run: Option<FindRun>,
    /// The last such search took more than one slice: the next waits for a
    /// pause in typing before it starts.
    pub(in crate::app) slow_search: bool,
    /// Reveal the first match once the search under way finishes, as typing
    /// a query does when its results come at once.
    pub(in crate::app) jump_on_results: bool,
    /// How long a frame spends on such a search, when not the usual: tests
    /// set none at all, so a search stops at every chance on any machine.
    pub(in crate::app) slice: Option<std::time::Duration>,
    /// The latest Current Tag and Open Tags results, oldest first, so going
    /// back over typed letters, or typing more, needs no new walk.
    pub(in crate::app) recent: Vec<FindRecent>,
    /// `occurrences` stops at [`super::FIND_TYPING_LIMIT`] matches: the
    /// counter shows a `+`.
    pub(in crate::app) capped: bool,
    /// Search for every match even while typing: set by stepping through
    /// capped results, until the query changes.
    pub(in crate::app) full_results: bool,
    /// A step through capped results that would wrap past either end, waiting
    /// for every match: only then is the last match (or the one after the
    /// cap) known.
    pub(in crate::app) step_when_complete: Option<isize>,
    /// The typing limit, when not [`super::FIND_TYPING_LIMIT`] (tests).
    pub(in crate::app) typing_limit: Option<usize>,
}

/// One remembered set of Find results and the results key they are for.
pub(in crate::app) struct FindRecent {
    pub(in crate::app) key: String,
    /// Shared with the results shown, when they are these.
    pub(in crate::app) occurrences: std::sync::Arc<Vec<FindOccurrence>>,
    /// Every match, not just the first [`super::FIND_TYPING_LIMIT`].
    pub(in crate::app) complete: bool,
}

/// A Current Tag or Open Tags search, walked a slice each frame so that a
/// large tag never holds up a frame for the whole of it.
pub(in crate::app) struct FindRun {
    /// The results key it is for: a different one starts a new search.
    pub(in crate::app) key: String,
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
}

pub(in crate::app) type FindMatchingCells =
    std::collections::HashSet<(String, String, FindTargetKind)>;

pub(in crate::app) struct FindFilterRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) kit: crate::app::kits::KitId,
    pub(in crate::app) selected_tag: Option<String>,
    pub(in crate::app) cells: std::sync::Arc<FindMatchingCells>,
    pub(in crate::app) context: Option<StringFindContext>,
}

/// What Find searches for, as the Find window edits it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct FindQuery {
    pub(in crate::app) text: String,
    pub(in crate::app) within: FindWithin,
    pub(in crate::app) look_in: FindLookIn,
    pub(in crate::app) match_case: bool,
    pub(in crate::app) whole_word: bool,
    pub(in crate::app) strings: Option<StringFindOptions>,
}

pub(in crate::app) struct StringSelectionRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) context: StringFindContext,
    pub(in crate::app) document_stamp: String,
    pub(in crate::app) document_id: u64,
    pub(in crate::app) rows: Vec<blam_tags::string_list::StringEntry>,
    pub(in crate::app) changed: bool,
}

/// Membership stays fixed until the next explicit Find. Content stamps
/// distinguish our validated replacements from other edits needing a refresh.
pub(in crate::app) struct ReplaceRun {
    pub(in crate::app) query: FindQuery,
    pub(in crate::app) kit: crate::app::kits::KitId,
    pub(in crate::app) selected_tag: Option<String>,
    pub(in crate::app) documents: Vec<(String, u64, String, String)>,
    pub(in crate::app) matching_cells: std::sync::Arc<FindMatchingCells>,
    pub(in crate::app) changed: bool,
}

impl FindDialogState {
    /// Whether a search is still on its way to `occurrences`.
    pub(in crate::app) fn busy(&self) -> bool {
        self.searching || self.run.is_some()
    }

    pub(in crate::app) fn explicit_find(&self) -> bool {
        self.replace_mode || self.within == FindWithin::AllTags
            || self.strings.as_ref().is_some_and(|options| options.selected_rows)
    }

    pub(in crate::app) fn replace_needs_refresh(&self) -> bool {
        self.replace_run.as_ref().is_none_or(|run| run.changed || run.query != self.query())
            || self.strings.as_ref().is_some_and(|options| {
                self.selection_run.as_ref().is_none_or(|run| self.string_context.as_ref().is_none_or(|context|
                    context.kit != run.context.kit || context.tag_key != run.context.tag_key || context.scope != run.context.scope
                    || (options.selected_rows && context.selected != run.context.selected)
                    || (options.language == StringFindLanguage::Current && context.language != run.context.language)))
            })
    }
    pub(in crate::app) fn selection_needs_refresh(&self) -> bool {
        self.selection_run.as_ref().is_none_or(|run| {
            run.changed || run.query != self.query() || self.string_context.as_ref().is_none_or(|context|
                context.kit != run.context.kit || context.tag_key != run.context.tag_key
                || context.scope != run.context.scope || context.selected != run.context.selected
                || (run.query.strings.as_ref().is_some_and(|options| options.language == StringFindLanguage::Current)
                    && context.language != run.context.language))
        })
    }
    /// The query as it stands.
    pub(in crate::app) fn query(&self) -> FindQuery {
        FindQuery {
            text: self.query.clone(),
            within: self.within,
            look_in: self.look_in,
            match_case: self.match_case,
            whole_word: self.whole_word,
            strings: self.strings.clone(),
        }
    }

    pub(in crate::app) fn set_query(&mut self, query: FindQuery) {
        self.query = query.text;
        self.within = query.within;
        self.look_in = query.look_in;
        self.match_case = query.match_case;
        self.whole_word = query.whole_word;
        self.strings = query.strings;
    }

    /// Currently selected occurrence, if its stored index remains valid.
    pub(in crate::app) fn active_occurrence(&self) -> Option<&FindOccurrence> {
        self.active.and_then(|index| self.occurrences.get(index))
    }

    /// Close Find and discard transient results while preserving its options.
    pub(in crate::app) fn close(&mut self) {
        self.replace_run = None;
        self.all_requested = false;
        self.selection_run = None;
        self.open = false;
        self.active = None;
        self.reveal_restored_active = false;
        self.occurrences.clear();
        self.results_key = None;
        self.matching_cells = Default::default();
        self.searching = false;
        self.progress = None;
        self.filter_results = false;
        self.filter_run = None;
        self.run = None;
        self.recent.clear();
        self.capped = false;
        self.full_results = false;
        self.step_when_complete = None;
        self.jump_on_results = false;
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
    pub(in crate::app) string_context: Option<StringFindContext>,
    pub(in crate::app) filter_results: bool,
}

/// Identity of the Foundation field currently being painted.
#[derive(Clone)]
pub(in crate::app) struct FindRenderCell {
    pub(in crate::app) tag_key: String,
    pub(in crate::app) field_path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let _ = (hits.len(), hits.iter().count(), hits.first().is_some());
        assert_eq!(hits.generation(), before, "reading the matches moved the generation");
    }
}
