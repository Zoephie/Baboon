//! Per-document undo/redo journal, shared by tags and Chimp's packages.
//!
//! A step is the document's state as it stood before an edit
//! ([`StepState`]): for a tag, the version of the tag itself, which shares
//! every block the edit left alone with the versions around it, so a step
//! costs what the edit changed and an undo or redo is a swap; for a Chimp
//! package, or a step read back from a recovery file, the bytes that restore
//! it, decoded on use.
//! A step is captured immediately *before* a mutating edit batch is applied,
//! so undo restores the exact pre-edit state regardless of which op kinds
//! were in the batch.
//!
//! Continuous edits (e.g. dragging a slider that commits every frame) are
//! coalesced into a single undo entry via [`EditJournal::begin_edit`] /
//! [`EditJournal::end_edit_window`]: the first frame of a run captures one
//! step, later frames are skipped until a frame with no edits closes the
//! window.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use blam_tags::TagFile;

/// What a step restores: a version of the tag, or bytes that decode to the
/// document.
#[derive(Clone)]
pub(crate) enum StepState {
    /// A tag as it stood, shared: never edited, only swapped back in. A tag
    /// that cannot be serialized (big-endian MCC, a monolithic build, a Halo 5
    /// tag past its patch rules) still has its steps, held only in memory.
    Tag(Arc<TagFile>),
    /// The bytes that restore the document: a Chimp package as a save would
    /// write it, or a tag step read back from a recovery file, parsed when it
    /// is stepped to.
    Bytes(Arc<Vec<u8>>),
}

impl StepState {
    /// The tag this step restores: shared as it is for a [`Self::Tag`], parsed
    /// with `parse` from a [`Self::Bytes`].
    #[cfg(test)]
    pub(crate) fn to_tag<E>(&self, parse: impl FnOnce(&[u8]) -> Result<TagFile, E>) -> Result<Arc<TagFile>, E> {
        self.to_tag_shared(|bytes| parse(&bytes))
    }

    /// Let the parser share the snapshot's backing buffer without moving it
    /// out of the journal before the parse succeeds.
    pub(crate) fn to_tag_shared<E>(&self, parse: impl FnOnce(Arc<Vec<u8>>) -> Result<TagFile, E>) -> Result<Arc<TagFile>, E> {
        match self {
            Self::Tag(tag) => Ok(Arc::clone(tag)),
            Self::Bytes(bytes) => parse(Arc::clone(bytes)).map(Arc::new),
        }
    }

    /// The step's bytes for a test to compare: a tag step serialized.
    #[cfg(test)]
    pub(crate) fn test_bytes(&self) -> Vec<u8> {
        match self {
            Self::Tag(tag) => tag.write_to_bytes().expect("a test tag serializes"),
            Self::Bytes(bytes) => bytes.to_vec(),
        }
    }

    /// The tag a test step restores: shared, or parsed (modern tags only).
    #[cfg(test)]
    pub(crate) fn test_tag(&self) -> TagFile {
        match self {
            Self::Tag(tag) => TagFile::clone(tag),
            Self::Bytes(bytes) => TagFile::read_from_shared(Arc::clone(bytes)).expect("a test step parses"),
        }
    }
}

/// The most a tag step may retain in serialized form between captures.
/// Even a full 64-step stack can then retain only 4 MiB of these encodings.
const MAX_CACHED_ENCODING: usize = 64 * 1024;

/// The step serialized successfully, but does not fit the caller's budget.
#[derive(Debug)]
pub(crate) struct StepOverBudget;

fn fit_encoding(
    bytes: Option<Arc<Vec<u8>>>, byte_budget: usize,
) -> Result<Option<Arc<Vec<u8>>>, StepOverBudget> {
    if bytes.as_ref().is_some_and(|bytes| bytes.len() > byte_budget) {
        return Err(StepOverBudget);
    }
    Ok(bytes)
}

#[derive(Default)]
struct LargeEncoding {
    len: usize,
    bytes: Weak<Vec<u8>>,
}

/// Shared by the journal and its captures. Large encodings are owned only by
/// the captures using them; a small edit to a large shared tag must not pin
/// another copy of the entire tag for the lifetime of the step.
#[derive(Default)]
struct StepCache {
    /// A small encoding, or `None` inside when the tag cannot be serialized.
    encoded: OnceLock<Option<Arc<Vec<u8>>>>,
    /// Reuse a large encoding while another capture has it, and remember its
    /// length once the bytes are gone. The lock serializes attempts per step.
    recent: Mutex<LargeEncoding>,
}

impl StepCache {
    fn bytes(
        &self, byte_budget: usize, encode: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Result<Option<Arc<Vec<u8>>>, StepOverBudget> {
        if let Some(encoded) = self.encoded.get() {
            return fit_encoding(encoded.clone(), byte_budget);
        }
        let mut recent = self.recent.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(encoded) = self.encoded.get() {
            return fit_encoding(encoded.clone(), byte_budget);
        }
        // The tag is immutable, but the budget can change between captures.
        if recent.len > byte_budget {
            return Err(StepOverBudget);
        }
        if let Some(encoded) = recent.bytes.upgrade() {
            return Ok(Some(encoded));
        }
        let encoded = encode().map(Arc::new);
        match &encoded {
            Some(bytes) if bytes.capacity() > MAX_CACHED_ENCODING => {
                *recent = LargeEncoding { len: bytes.len(), bytes: Arc::downgrade(bytes) };
            }
            _ => {
                let _ = self.encoded.set(encoded.clone());
            }
        }
        fit_encoding(encoded, byte_budget)
    }
}

/// One document state plus a human-readable label for the action.
///
/// The state is shared rather than owned: the session's recovery project
/// captures the history on every autosave tick, and a stack holding a couple of
/// Campaign Evolved animation graphs would otherwise be copied wholesale twice
/// a second.
#[derive(Clone)]
pub(crate) struct Snapshot {
    /// Unique to this step for as long as it exists, in memory or in a
    /// recovery file. The recovery project keys its history rows by it, so an
    /// autosave writes only the steps it has not written before: an undo stack
    /// shifts by one on every edit, and when rows were keyed by position every
    /// save rewrote every step — each one a whole serialized tag.
    pub(crate) id: u64,
    pub(crate) state: StepState,
    pub(crate) label: String,
    cache: Arc<StepCache>,
    /// On a redo step: the id of the undo step whose undo made it. Redoing
    /// puts the document back in that step's state, so the undo step the redo
    /// pushes takes that id back. A save is remembered by the id of the step
    /// on top of the undo stack, and with a fresh id there, "edit, Save, undo,
    /// redo" left a tag that matches its file marked modified. The id is still
    /// unique: the step that held it left the stacks when it was undone.
    /// In memory only; a step read back from a recovery file has none.
    restores_as: Option<u64>,
    /// The number of the document state this step restores
    /// ([`JournalDocument::state_number`]): going back to the state gives the
    /// document its old number back, so whoever read that state knows it
    /// again. `None` for a Chimp package, and for a step read back from a
    /// recovery file, whose number meant something in another process only:
    /// the document takes a fresh one.
    pub(super) document_state: Option<u64>,
}

/// The next snapshot id. Never reused within a process, and raised past every
/// id read back from a recovery file, so a new step cannot take the id of one
/// already on disk.
static NEXT_SNAPSHOT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Snapshot {
    pub(crate) fn new(state: StepState, label: String) -> Self {
        Self::with_id(NEXT_SNAPSHOT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed), state, label)
    }

    fn with_id(id: u64, state: StepState, label: String) -> Self {
        Self { id, state, label, cache: Arc::default(), restores_as: None, document_state: None }
    }

    /// `document` as it stands, or `None` when it cannot be captured. `id`
    /// names the step; a fresh one without.
    fn of(document: &impl JournalDocument, id: Option<u64>, label: String) -> Option<Self> {
        let state = document.snapshot_state()?;
        let step = match id {
            Some(id) => Self::with_id(id, state, label),
            None => Self::new(state, label),
        };
        Some(Self { document_state: document.state_number(), ..step })
    }

    /// A step read back from a recovery file, keeping the id it was saved
    /// under. It stays bytes, parsed when it is stepped to.
    pub(crate) fn restored(id: u64, bytes: Arc<Vec<u8>>, label: String) -> Self {
        NEXT_SNAPSHOT_ID.fetch_max(id.saturating_add(1), std::sync::atomic::Ordering::Relaxed);
        Self::with_id(id, StepState::Bytes(bytes), label)
    }

    pub(crate) fn bytes(&self) -> Option<Arc<Vec<u8>>> {
        self.bytes_within(usize::MAX).ok().flatten()
    }

    /// The bytes this step restores, if they fit the remaining disk budget.
    /// Captures share encodings in use; only small encodings stay cached.
    /// `Ok(None)` is an unserializable step, which lives only in memory.
    pub(crate) fn bytes_within(
        &self, byte_budget: usize,
    ) -> Result<Option<Arc<Vec<u8>>>, StepOverBudget> {
        match &self.state {
            StepState::Bytes(bytes) => fit_encoding(Some(Arc::clone(bytes)), byte_budget),
            StepState::Tag(tag) => self.cache.bytes(byte_budget, || tag.write_to_bytes().ok()),
        }
    }

    /// Whether [`Self::bytes_within`] is guaranteed to answer without
    /// serializing, for any budget.
    pub(crate) fn has_bytes(&self) -> bool {
        match &self.state {
            StepState::Bytes(_) => true,
            StepState::Tag(_) => self.cache.encoded.get().is_some(),
        }
    }

    /// The bytes this step itself retains: never serializes.
    fn made_bytes(&self) -> Option<&Arc<Vec<u8>>> {
        match &self.state {
            StepState::Bytes(bytes) => Some(bytes),
            StepState::Tag(_) => self.cache.encoded.get().and_then(Option::as_ref),
        }
    }

    /// The capacity of the bytes this step holds, if any are made: a bytes
    /// step's own, or those made from a tag step.
    fn bytes_size(&self) -> usize {
        self.made_bytes().map_or(0, |bytes| bytes.capacity())
    }

    /// Drop the tag of a step whose bytes are already made, keeping the
    /// bytes: the cheaper form for an old step, parsed again if it is ever
    /// stepped to. False, changing nothing, for a step with no bytes made.
    fn compact(&mut self) -> bool {
        if !matches!(self.state, StepState::Tag(_)) {
            return false;
        }
        let Some(bytes) = self.made_bytes().cloned() else { return false };
        self.state = StepState::Bytes(bytes);
        self.cache = Arc::default();
        true
    }
}

/// A fresh id for a step read back from a file that stored none.
pub(crate) fn next_snapshot_id() -> u64 {
    NEXT_SNAPSHOT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct EditJournal {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    limit: usize,
    /// Ceiling on the memory one stack may hold, counted by
    /// [`budget_sizes`]: what each tag step holds that no newer step does,
    /// and the bytes retained by each step. A restored step can hold a whole
    /// serialized tag. Past the limit, old steps that retain both their tag
    /// and its encoding drop their tag; then, as for depth, whichever bound
    /// is still exceeded drops the oldest entry.
    byte_limit: usize,
    /// True while a run of consecutive edit frames is being coalesced into the
    /// single snapshot already pushed for this run.
    coalescing: bool,
    /// Bumped whenever either stack changes.
    ///
    /// Lets the session's recovery project skip its history entirely when
    /// nothing moved, without comparing the stacks step by step. Same trick as
    /// [`Dirty::revision`], and for the same reason: answering it by hashing
    /// the snapshots would only move the cost from the disk to the CPU.
    revision: u64,
    /// The id of the newest step evicted from the bottom of the undo stack:
    /// the state the document is in once everything left has been undone.
    /// Without it an emptied stack read as "no edits at all", so a document
    /// saved before the evicted step looked unmodified while it still held
    /// that edit, and closing it lost the edit without a prompt.
    base_id: Option<u64>,
    /// Whether the last [`EditJournal::undo`] or [`EditJournal::redo`] could
    /// not snapshot the state it left, so the step that would go back to it
    /// is missing. The step itself still happened; the caller tells the user.
    /// Only a Chimp package that will not rebuild gets here: a tag's state is
    /// always its shared version.
    opposite_lost: bool,
}

impl Default for EditJournal {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: 64,
            byte_limit: 256 * 1024 * 1024,
            coalescing: false,
            revision: 0,
            base_id: None,
            opposite_lost: false,
        }
    }
}

/// A document whose state an [`EditJournal`] can snapshot. A tag is its
/// shared version; a Chimp package is its rebuilt package's bytes.
pub(crate) trait JournalDocument {
    /// The document's state as it stands, or `None` when it cannot be
    /// captured, in which case no step is recorded.
    fn snapshot_state(&self) -> Option<StepState>;

    /// The number of that state, for a document that numbers its states; see
    /// [`Snapshot::document_state`].
    fn state_number(&self) -> Option<u64> {
        None
    }
}

impl JournalDocument for Arc<TagFile> {
    fn snapshot_state(&self) -> Option<StepState> {
        Some(StepState::Tag(Arc::clone(self)))
    }
}

impl EditJournal {
    /// Record `before`, the document as it stood before a change made whole,
    /// as a step of its own (not folded into a run of edits).
    pub(crate) fn record_step(&mut self, before: &impl JournalDocument, label: &str) {
        self.end_edit_window();
        self.begin_edit(before, label);
        self.end_edit_window();
    }

    /// Capture a pre-edit snapshot for a batch that changes the document.
    /// No-op while already coalescing a run, so a continuous drag yields a
    /// single undo entry. Clears the redo stack (a new edit invalidates any
    /// redo history).
    ///
    /// False when the document could not be snapshotted, so the edit about
    /// to apply can't be undone: the caller tells the user.
    pub(crate) fn begin_edit(&mut self, document: &impl JournalDocument, label: &str) -> bool {
        self.begin_edit_counting(document, label, None)
    }

    /// Record a tag edit, charging the journal only for data the resulting tag
    /// does not already hold.
    pub(super) fn begin_tag_edit(&mut self, before: &impl JournalDocument, label: &str, live: &TagFile) {
        self.begin_edit_counting(before, label, Some(live));
    }

    fn begin_edit_counting(
        &mut self, document: &impl JournalDocument, label: &str, live: Option<&TagFile>,
    ) -> bool {
        if self.coalescing {
            return true;
        }
        let snapshot = Snapshot::of(document, None, label.to_owned());
        let recorded = snapshot.is_some();
        self.coalescing = true;
        if let Some(snapshot) = snapshot {
            self.push_capped(snapshot, live);
        }
        // The edit applies whether or not its own step could be recorded, so
        // the redo branch it leaves behind is gone either way.
        if !self.redo.is_empty() {
            self.redo.clear();
            self.revision = self.revision.wrapping_add(1);
        }
        recorded
    }

    /// The stacks as they stand, for the session's recovery project. Oldest
    /// first, matching the in-memory order.
    pub(crate) fn stacks(&self) -> (&[Snapshot], &[Snapshot]) {
        (&self.undo, &self.redo)
    }

    /// How many times either stack has changed. See [`EditJournal::revision`].
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Seed a journal from a restored session.
    ///
    /// Replaces rather than merges: a freshly opened document has no history of
    /// its own, and restoring into one that somehow did would interleave two
    /// unrelated edit trails.
    pub(crate) fn restore(&mut self, undo: Vec<Snapshot>, redo: Vec<Snapshot>) {
        self.undo = undo;
        self.redo = redo;
        self.base_id = None;
        self.coalescing = false;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Close the current coalescing window (call on a frame with no edits), so
    /// the next edit starts a fresh undo entry.
    pub(crate) fn end_edit_window(&mut self) {
        self.coalescing = false;
    }

    /// Whether a run of edits is open: the next [`EditJournal::begin_edit`]
    /// would join the current step rather than start one.
    pub(crate) fn is_coalescing(&self) -> bool {
        self.coalescing
    }

    /// Reopen a window that [`EditJournal::end_edit_window`] closed, so the
    /// next edit joins the step it belonged to. For a caller that closed it
    /// too early: one tag drawn by two panes, where the idle pane's frame
    /// reached the journal before the busy pane's edits. The caller checks
    /// that [`EditJournal::revision`] has not moved since it closed, so no
    /// other step, undo or redo came between.
    pub(crate) fn resume_edit_window(&mut self) {
        self.coalescing = true;
    }

    /// The step on top of the undo stack: what an undo would go back to. It
    /// names the state the document is in, as far as the journal can tell.
    /// With the stack emptied after an eviction, that is the evicted step's
    /// state, not the untouched one.
    pub(crate) fn top_id(&self) -> Option<u64> {
        self.undo.last().map(|snapshot| snapshot.id).or(self.base_id)
    }

    /// When the step Undo would take was made, as an order across every
    /// document: step ids rise with each new step and a redone step keeps
    /// its id. `None` with nothing to undo.
    pub(crate) fn undo_order(&self) -> Option<u64> {
        self.undo.last().map(|snapshot| snapshot.id)
    }

    /// When the step Redo would take back was made (the id of the step its
    /// undo took), in [`Self::undo_order`]'s order.
    pub(crate) fn redo_order(&self) -> Option<u64> {
        self.redo.last().map(|snapshot| snapshot.restores_as.unwrap_or(snapshot.id))
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The state [`Self::undo`] would return, without taking the step: a
    /// caller that has to parse a bytes step first takes the step only once
    /// it parses, so a failure leaves the history as it was.
    pub(crate) fn peek_undo(&self) -> Option<&StepState> {
        self.undo.last().map(|snapshot| &snapshot.state)
    }

    /// The state [`Self::redo`] would return, without taking the step.
    pub(crate) fn peek_redo(&self) -> Option<&StepState> {
        self.redo.last().map(|snapshot| &snapshot.state)
    }

    /// An undo step holding `bytes` as they are, for tests of what happens
    /// when a step cannot be restored.
    #[cfg(test)]
    pub(crate) fn push_undo_bytes_for_test(&mut self, bytes: Vec<u8>, label: &str) {
        self.push_capped(Snapshot::new(StepState::Bytes(Arc::new(bytes)), label.to_owned()), None);
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Pop the most recent undo snapshot, recording `current` on the redo stack.
    /// Returns the state to restore and the action label.
    pub(crate) fn undo(&mut self, current: &impl JournalDocument) -> Option<(StepState, String)> {
        self.step(false, current, None).map(|snapshot| (snapshot.state, snapshot.label))
    }

    /// Pop the most recent redo snapshot, recording `current` on the undo stack.
    pub(crate) fn redo(&mut self, current: &impl JournalDocument) -> Option<(StepState, String)> {
        self.step(true, current, None).map(|snapshot| (snapshot.state, snapshot.label))
    }

    /// [`Self::undo`] (`redo` false) or [`Self::redo`], giving the whole step
    /// taken.
    pub(super) fn step(
        &mut self, redo: bool, current: &impl JournalDocument, restored: Option<&TagFile>,
    ) -> Option<Snapshot> {
        let snapshot = if redo { self.redo.pop() } else { self.undo.pop() }?;
        let opposite = Snapshot::of(current, if redo { snapshot.restores_as } else { None }, snapshot.label.clone());
        self.opposite_lost = opposite.is_none();
        match opposite {
            Some(undo) if redo => {
                if let Some(evicted) = push_capped_into(&mut self.undo, self.limit, self.byte_limit, undo, restored) {
                    self.base_id = Some(evicted);
                }
            }
            Some(mut undone) => {
                undone.restores_as = Some(snapshot.id);
                let _ = push_capped_into(&mut self.redo, self.limit, self.byte_limit, undone, restored);
            }
            None => {}
        }
        self.coalescing = false;
        self.revision = self.revision.wrapping_add(1);
        Some(snapshot)
    }

    /// Whether the last [`Self::undo`] or [`Self::redo`] could not snapshot
    /// the state it left, so there is no step back to it (no Redo after an
    /// undo, no Undo after a redo).
    pub(crate) fn last_step_lost_its_opposite(&self) -> bool {
        self.opposite_lost
    }

    fn push_capped(&mut self, snapshot: Snapshot, live: Option<&TagFile>) {
        if let Some(evicted) = push_capped_into(&mut self.undo, self.limit, self.byte_limit, snapshot, live) {
            self.base_id = Some(evicted);
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

/// What each step of `stack` costs the budget. Neighboring tag steps share
/// every block the edit between them left alone, so a block counts once, for
/// the newest step that holds it: what a step is charged is what dropping it
/// frees, once the older ones are gone. Seed the walk with the live tag so
/// blocks still held by the document do not count against its history.
fn budget_sizes(stack: &[Snapshot], live: Option<&TagFile>) -> Vec<usize> {
    let mut seen = Default::default();
    if let Some(live) = live {
        live.heap_size_unseen(&mut seen);
    }
    let mut sizes: Vec<usize> = stack
        .iter()
        .rev()
        .map(|step| {
            step.bytes_size()
                + match &step.state {
                    StepState::Tag(tag) => tag.heap_size_unseen(&mut seen).data,
                    StepState::Bytes(_) => 0,
                }
        })
        .collect();
    sizes.reverse();
    sizes
}

/// Push `snapshot`, then bring the stack within both bounds: past the size
/// budget, older tag steps whose bytes are cached keep only the bytes;
/// still past either bound, the oldest entries
/// go. Returns the id of the newest entry dropped, if any.
fn push_capped_into(
    stack: &mut Vec<Snapshot>,
    limit: usize,
    byte_limit: usize,
    snapshot: Snapshot,
    live: Option<&TagFile>,
) -> Option<u64> {
    stack.push(snapshot);
    // The newest step is always kept, so there is no need to walk its tag yet.
    if stack.len() == 1 {
        return None;
    }
    let mut sizes = budget_sizes(stack, live);
    let mut total: usize = sizes.iter().sum();
    if total > byte_limit {
        // Never the newest: it is the step an undo takes next, and its tag
        // may still be the document's own.
        let newest = stack.len() - 1;
        // An older step that keeps its tag may hold what a compacted one was
        // charged for: then the blocks are counted again.
        let mut older_tag = false;
        for index in 0..newest {
            if total <= byte_limit {
                break;
            }
            if stack[index].compact() {
                if older_tag {
                    sizes = budget_sizes(stack, live);
                } else {
                    sizes[index] = stack[index].bytes_size();
                }
                total = sizes.iter().sum();
            } else {
                older_tag |= matches!(stack[index].state, StepState::Tag(_));
            }
        }
    }
    // Always keep the newest entry, even on its own over budget: dropping it
    // would mean an edit that cannot be undone at all.
    let mut dropped = 0;
    while stack.len() - dropped > 1 && (stack.len() - dropped > limit || total > byte_limit) {
        total -= sizes[dropped];
        dropped += 1;
    }
    let evicted = dropped.checked_sub(1).map(|newest| stack[newest].id);
    stack.drain(..dropped);
    evicted
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use blam_tags::TagFile;

    use super::*;

    struct Bytes(Vec<u8>);

    impl JournalDocument for Bytes {
        fn snapshot_state(&self) -> Option<StepState> {
            Some(StepState::Bytes(Arc::new(self.0.clone())))
        }
    }

    struct Unserializable;

    impl JournalDocument for Unserializable {
        fn snapshot_state(&self) -> Option<StepState> {
            None
        }
    }

    fn bytes_step(bytes: Vec<u8>, label: &str) -> Snapshot {
        Snapshot::new(StepState::Bytes(Arc::new(bytes)), label.to_owned())
    }

    fn peeked(journal: &EditJournal) -> Option<Vec<u8>> {
        journal.peek_undo().map(StepState::test_bytes)
    }

    #[test]
    fn an_undo_that_cannot_snapshot_the_state_it_leaves_says_its_redo_is_lost() {
        let mut journal = EditJournal::default();
        assert!(journal.begin_edit(&Bytes(vec![1]), "edit"));
        journal.end_edit_window();
        assert!(journal.undo(&Unserializable).is_some());
        assert!(journal.last_step_lost_its_opposite());
        assert!(!journal.can_redo());
        assert!(journal.begin_edit(&Bytes(vec![1]), "edit"));
        journal.end_edit_window();
        assert!(journal.undo(&Bytes(vec![2])).is_some());
        assert!(!journal.last_step_lost_its_opposite());
        assert!(journal.redo(&Unserializable).is_some());
        assert!(journal.last_step_lost_its_opposite());
    }

    #[test]
    fn an_edit_whose_snapshot_fails_still_discards_the_redo_branch() {
        let mut journal = EditJournal::default();
        journal.begin_edit(&Bytes(vec![1]), "first");
        journal.end_edit_window();
        assert!(journal.undo(&Bytes(vec![2])).is_some());
        assert!(journal.can_redo());
        assert!(!journal.begin_edit(&Unserializable, "second"), "the edit is reported as not undoable");
        assert!(!journal.can_redo(), "a redo would restore another branch over this edit");
    }

    fn fresh_model() -> Arc<TagFile> {
        Arc::new(TagFile::new(crate::core::test_kits::test_definition_path("halo2_mcc/model.json")).unwrap())
    }

    /// One edit that changes the tag's bytes: a new variant element.
    fn add_variant(tag: &mut TagFile) {
        tag.root_mut()
            .field_mut("variants")
            .and_then(|mut field| field.as_block_mut().map(|mut block| block.add_element()))
            .expect("a model has a variants block");
    }

    /// A snapshot is a whole serialized tag, and Campaign Evolved ships a
    /// 105 MiB animation graph. Depth alone let the journal reach gigabytes, so
    /// the byte budget evicts first -- but never the newest entry, or the edit
    /// just made could not be undone.
    #[test]
    fn the_journal_evicts_on_bytes_before_depth() {
        let mut stack = Vec::new();
        let budget = 1000;
        for i in 0..5 {
            push_capped_into(&mut stack, 64, budget, bytes_step(vec![0; 400], &format!("edit {i}")), None);
        }
        assert_eq!(stack.len(), 2, "400 x 2 fits in 1000, 400 x 3 does not");
        assert_eq!(stack.last().unwrap().label, "edit 4", "the newest survives");

        // One entry over budget on its own is still kept: losing it would mean
        // an edit with no way back.
        let mut lone = Vec::new();
        push_capped_into(&mut lone, 64, budget, bytes_step(vec![0; budget * 4], "huge"), None);
        assert_eq!(lone.len(), 1);
    }

    fn tag_step(tag: &Arc<TagFile>, label: &str) -> Snapshot {
        Snapshot::new(StepState::Tag(Arc::clone(tag)), label.to_owned())
    }

    /// Past the budget an old tag step whose bytes the recovery file already
    /// made keeps only the bytes before anything is evicted; the newest step
    /// keeps its tag. The two tags are built apart, so they share nothing.
    #[test]
    fn past_the_budget_old_steps_with_bytes_made_give_up_their_tag() {
        let tag = fresh_model();
        let heap = tag.heap_size().data;
        let first = tag_step(&tag, "first");
        let encoded = first.bytes().expect("a model serializes");
        let mut stack = Vec::new();
        let budget = heap + encoded.capacity() + 1;
        push_capped_into(&mut stack, 64, budget, first, None);
        push_capped_into(&mut stack, 64, budget, tag_step(&fresh_model(), "second"), None);
        assert_eq!(stack.len(), 2, "compacting the first step made room for the second");
        assert!(matches!(stack[0].state, StepState::Bytes(_)), "the old step keeps only its bytes");
        assert_eq!(stack[0].bytes().as_deref(), Some(&*encoded), "the same bytes");
        assert!(matches!(stack[1].state, StepState::Tag(_)), "the newest keeps its tag");
    }

    /// Versions of one tag share the blocks the edits between them left
    /// alone, and the budget counts a shared block once: charged as whole
    /// tags, two steps of a 110 MB tag filled it.
    #[test]
    fn steps_that_share_their_blocks_are_charged_for_them_once() {
        let mut tag = fresh_model();
        for _ in 0..64 {
            add_variant(Arc::make_mut(&mut tag));
        }
        let versions: Vec<Arc<TagFile>> = (1..=4)
            .map(|value| {
                let mut version = TagFile::clone(&tag);
                crate::core::document::apply::apply_field_edit(&mut version, "disappear distance", &value.to_string())
                    .expect("a model has a disappear distance");
                Arc::new(version)
            })
            .collect();
        let steps: Vec<Snapshot> = versions.iter().map(|version| tag_step(version, "edit")).collect();
        let sizes = budget_sizes(&steps, None);
        assert_eq!(sizes[3], versions[3].heap_size().data, "the newest is charged for all it holds");
        assert!(sizes[..3].iter().all(|size| *size < sizes[3] / 2), "an older one for its own blocks: {sizes:?}");
    }

    #[test]
    fn a_large_live_block_does_not_price_scalar_edits_out_of_undo() {
        use crate::core::document::TagDocument;
        use crate::core::document::apply::{DeferredOps, apply_deferred_ops};
        use crate::core::document::ops::PendingFieldEdit;

        let mut tag = fresh_model();
        for _ in 0..512 {
            add_variant(Arc::make_mut(&mut tag));
        }
        let mut doc = TagDocument::clean(Arc::unwrap_or_clone(tag));
        let original = doc.share().0;
        doc.journal.byte_limit = original.heap_size().data / 2;

        for value in ["1", "2"] {
            let ops = DeferredOps {
                pending: vec![PendingFieldEdit {
                    path: "disappear distance".to_owned(),
                    input: value.to_owned(),
                }],
                ..Default::default()
            };
            assert!(apply_deferred_ops(&mut doc, ops, "Distance", None).committed.is_some());
            doc.journal.end_edit_window();
        }
        let latest = doc.share().0;
        let (undo, _) = doc.journal.stacks();
        assert_eq!(undo.len(), 2);
        assert!(budget_sizes(undo, None).into_iter().sum::<usize>() > doc.journal.byte_limit);
        assert!(budget_sizes(undo, Some(&latest)).into_iter().sum::<usize>() < doc.journal.byte_limit);

        for _ in 0..2 {
            let _ = doc.step(false, unparsed).unwrap().unwrap();
        }
        assert!(Arc::ptr_eq(&doc.share().0, &original));
        assert!(!doc.dirty.is_set());
        for _ in 0..2 {
            let _ = doc.step(true, unparsed).unwrap().unwrap();
        }
        assert!(Arc::ptr_eq(&doc.share().0, &latest));
    }

    #[test]
    fn an_oversized_encoding_keeps_only_its_length_and_retries_when_it_can_fit() {
        let cache = StepCache::default();
        let len = MAX_CACHED_ENCODING;
        let encode = || {
            let mut bytes = Vec::with_capacity(len * 2);
            bytes.resize(len, 1);
            Some(bytes)
        };

        assert!(matches!(cache.bytes(len - 1, encode), Err(StepOverBudget)));
        assert!(cache.recent.lock().unwrap().bytes.upgrade().is_none());
        assert!(matches!(
            cache.bytes(len - 1, || panic!("the length is already known")),
            Err(StepOverBudget),
        ));

        let bytes = cache.bytes(len, encode).unwrap().unwrap();
        assert_eq!(bytes.len(), len, "the disk budget is based on length, not capacity");
        let shared = cache.bytes(len, || panic!("the bytes are still live")).unwrap().unwrap();
        assert!(Arc::ptr_eq(&bytes, &shared));
    }

    #[test]
    fn repeated_recovery_encodings_do_not_keep_whole_large_tags_in_undo() {
        use crate::core::document::TagDocument;

        let mut tag = fresh_model();
        for _ in 0..4096 {
            add_variant(Arc::make_mut(&mut tag));
        }
        let mut doc = TagDocument::clean(Arc::unwrap_or_clone(tag));
        let original = doc.share().0;
        doc.journal.byte_limit = MAX_CACHED_ENCODING;

        for value in 1..=4 {
            let _ = doc.test_edit(|tag| {
                crate::core::document::apply::apply_field_edit(
                    tag, "disappear distance", &value.to_string(),
                )
                .expect("a model has a disappear distance");
            });
            let step = doc.journal.stacks().0.last().unwrap();
            let capture = step.clone();
            let bytes = capture.bytes().unwrap();
            assert!(bytes.len() > MAX_CACHED_ENCODING);
            assert!(Arc::ptr_eq(&step.bytes().unwrap(), &bytes));
            assert!(!step.has_bytes(), "the next capture may need to encode again");
            let weak = Arc::downgrade(&bytes);
            drop(bytes);
            drop(capture);
            assert!(weak.upgrade().is_none(), "the journal must not pin the capture's bytes");
        }

        assert_eq!(doc.journal.stacks().0.len(), 4);
        doc.test_saved();
        let saved = doc.share().0;
        for _ in 0..4 {
            let _ = doc.step(false, unparsed).unwrap().unwrap();
        }
        assert!(Arc::ptr_eq(&doc.share().0, &original));
        assert!(doc.dirty.is_set(), "undo went past the save");
        for _ in 0..4 {
            let _ = doc.step(true, unparsed).unwrap().unwrap();
        }
        assert!(Arc::ptr_eq(&doc.share().0, &saved));
        assert!(!doc.dirty.is_set(), "redo returned to the saved state");
    }

    #[test]
    fn a_deleted_block_still_counts_against_history() {
        let mut original = fresh_model();
        for _ in 0..64 {
            add_variant(Arc::make_mut(&mut original));
        }
        let mut live = TagFile::clone(&original);
        live.root_mut().field_mut("variants").unwrap().as_block_mut().unwrap().clear();
        let steps = [tag_step(&original, "Delete variants")];
        let removed = original.heap_size().data - live.heap_size().data;
        assert!(removed > 0);
        assert!(budget_sizes(&steps, Some(&live))[0] >= removed);
    }

    /// A tag that cannot be serialized still records its steps: undo and
    /// redo swap versions and never ask for bytes.
    #[test]
    fn a_tag_step_needs_no_bytes() {
        let mut tag = fresh_model();
        let mut journal = EditJournal::default();
        assert!(journal.begin_edit(&tag, "Add variant"));
        journal.end_edit_window();
        let before = Arc::clone(&tag);
        add_variant(Arc::make_mut(&mut tag));
        let (state, _) = journal.undo(&tag).unwrap();
        let StepState::Tag(restored) = state else { panic!("a tag step") };
        assert!(Arc::ptr_eq(&restored, &before), "undo hands back the version it took, not a copy");
        assert!(!journal.last_step_lost_its_opposite());
        assert!(journal.can_redo());
    }

    /// A clean document whose oldest step was evicted, undone as far as it
    /// goes, still holds the evicted edit, so it must stay modified. It read
    /// as saved, and closing it lost that edit without a prompt.
    #[test]
    fn undoing_past_an_evicted_step_leaves_the_document_modified() {
        let mut doc = crate::core::document::TagDocument::clean(TagFile::clone(&fresh_model()));
        doc.journal.limit = 2;
        for _ in 0..3 {
            let _ = doc.test_edit(add_variant);
        }
        while doc.step(false, unparsed).is_some() {}
        assert!(!doc.journal.can_undo());
        assert!(doc.dirty.is_set(), "the first edit is still in the document");
    }

    #[test]
    fn undo_then_redo_round_trips_exact_bytes() {
        let mut tag = fresh_model();
        let original = tag.write_to_bytes().unwrap();
        let mut journal = EditJournal::default();
        assert!(!journal.can_undo());

        journal.begin_edit(&tag, "Add variant");
        add_variant(Arc::make_mut(&mut tag));
        let edited = tag.write_to_bytes().unwrap();
        assert_ne!(original, edited);
        assert!(journal.can_undo());

        // Undo restores the pre-edit state and arms redo.
        let (state, label) = journal.undo(&tag).unwrap();
        assert_eq!(label, "Add variant");
        assert_eq!(state.test_bytes(), original);
        tag = Arc::new(state.test_tag());
        assert_eq!(tag.write_to_bytes().unwrap(), original);
        assert!(!journal.can_undo());
        assert!(journal.can_redo());

        // Redo restores the post-edit state.
        let (state, _) = journal.redo(&tag).unwrap();
        assert_eq!(state.test_bytes(), edited);
        assert!(journal.can_undo());
    }

    /// An edit made in place records the state taken before it as one step
    /// of its own, even inside an open run.
    #[test]
    fn a_recorded_step_stands_alone() {
        let mut journal = EditJournal::default();
        journal.begin_edit(&Bytes(vec![1]), "typing");
        journal.record_step(&Bytes(vec![2]), "Import");
        assert_eq!(peeked(&journal), Some(vec![2u8]));
        assert!(!journal.is_coalescing(), "the next edit starts a step of its own");
        assert_eq!(journal.stacks().0.len(), 2);
    }

    #[test]
    fn consecutive_edits_coalesce_into_one_entry() {
        let tag = fresh_model();
        let mut journal = EditJournal::default();
        journal.begin_edit(&tag, "first");
        journal.begin_edit(&tag, "second"); // same window → no new snapshot
        assert!(journal.undo(&tag).is_some());
        assert!(!journal.can_undo());
    }

    #[test]
    fn end_edit_window_starts_a_new_entry() {
        let tag = fresh_model();
        let mut journal = EditJournal::default();
        journal.begin_edit(&tag, "first");
        journal.end_edit_window();
        journal.begin_edit(&tag, "second");
        // Two distinct entries now exist.
        assert!(journal.undo(&tag).is_some());
        assert!(journal.can_undo());
    }

    /// A step keeps its id through a restart, a step made after a restore
    /// cannot take an id the restored file already holds, and the redo step an
    /// undo leaves is a step of its own.
    #[test]
    fn steps_keep_their_ids_and_new_ones_never_collide() {
        let restored = Snapshot::restored(1_000_000, Arc::new(vec![1]), "old".to_owned());
        assert_eq!(restored.id, 1_000_000);
        let fresh = bytes_step(vec![2], "new");
        assert!(fresh.id > restored.id);

        let mut tag = fresh_model();
        let mut journal = EditJournal::default();
        journal.begin_edit(&tag, "edit");
        let pushed = journal.stacks().0[0].id;
        add_variant(Arc::make_mut(&mut tag));
        journal.end_edit_window();
        journal.undo(&tag);
        assert_ne!(
            journal.stacks().1[0].id,
            pushed,
            "the redo step is a new step"
        );
    }

    /// Redo puts the document back in the state the undone step named, so
    /// the step on top of the undo stack is that step again, id included.
    #[test]
    fn redo_brings_back_the_id_of_the_step_it_undid() {
        let mut journal = EditJournal::default();
        journal.begin_edit(&Bytes(vec![1]), "edit");
        journal.end_edit_window();
        let before = journal.top_id();
        assert!(journal.undo(&Bytes(vec![2])).is_some());
        assert_ne!(journal.top_id(), before);
        assert!(journal.redo(&Bytes(vec![1])).is_some());
        assert_eq!(journal.top_id(), before);
    }

    /// Edit, Save, undo, redo puts the tag back exactly as saved, so it is not
    /// modified and closing it asks nothing.
    #[test]
    fn undo_then_redo_back_to_the_saved_state_leaves_the_tag_unmodified() {
        let mut doc = crate::core::document::TagDocument::clean(TagFile::clone(&fresh_model()));
        let _ = doc.test_edit(add_variant);
        doc.test_saved();
        assert!(!doc.dirty.is_set());

        assert!(doc.step(false, unparsed).is_some_and(|stepped| stepped.is_ok()), "an undo step");
        assert!(doc.dirty.is_set(), "undone past the save");

        assert!(doc.step(true, unparsed).is_some_and(|stepped| stepped.is_ok()), "a redo step");
        assert!(!doc.dirty.is_set(), "redone back to exactly what was saved");
    }

    /// For stepping a document whose steps all hold their tag.
    fn unparsed(_: &[u8]) -> Result<TagFile, String> {
        Err("a step of this session holds its tag".to_owned())
    }
}
