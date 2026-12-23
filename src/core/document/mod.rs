//! An open tag as a document: the tag, whether and how often it changed
//! since its last save, and its undo history; the edits that change it and
//! how they apply; and how typed text becomes a field value.
//!
//! A document's content changes through three doors only: a batch of ops
//! ([`apply::apply_deferred_ops`]), a result computed elsewhere
//! ([`TagDocument::replace_with`]) and undo and redo
//! ([`TagDocument::step`]). Each takes its undo step, counts the change and
//! says what it did in a [`Committed`], which has to reach
//! `Baboon::commit_documents`: there everything that reads tags hears of it.

pub(crate) mod apply;
pub(crate) mod journal;
pub(crate) mod ops;
pub(crate) mod value;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use blam_tags::tag_files::tag_files_sync::TagFileStamp;
use blam_tags::{ChangeCause, ChangedParts, TagFieldPath, TagFile, TagHandle, TagVersion};
use journal::{EditJournal, JournalDocument, StepState};

/// How many changed fields a change names before it says only that the whole
/// tag may differ: past that nobody takes a change in field by field.
pub(crate) const PARTS_LIMIT: usize = 64;

/// Whether a document diverges from its last save, and how often it was
/// changed. Outside `core::document` it can only be asked.
///
/// The count exists so anything that caches a document's serialized bytes can
/// tell "still the same tag" from "edited again" without serializing it: for
/// the Campaign Evolved autosave that would take 100 ms, twice a second, with
/// a 105 MiB animation graph open.
#[derive(Default)]
pub(crate) struct Dirty {
    set: bool,
    revision: u64,
}

impl Dirty {
    pub(crate) fn is_set(&self) -> bool {
        self.set
    }

    /// Monotonic across saves: clearing the flag must not let a later edit
    /// reuse a revision some cache has already seen.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn touch(&mut self) {
        self.set = true;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn clear(&mut self) {
        self.set = false;
    }
}

/// Which contents of which open document something was built from: see
/// [`TagDocument::content_stamp`]. Only grows: an undo gives a new one, and a
/// reload gives the document a new id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ContentStamp {
    pub(crate) document: u64,
    pub(crate) revision: u64,
}

/// Which block layout of which open document a field path was taken
/// against: see [`TagDocument::layout_stamp`]. Value edits leave it alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LayoutStamp {
    pub(crate) document: u64,
    pub(crate) revision: u64,
}

/// What one change of a document did. Made only in `core::document`.
#[must_use = "hand it to Baboon::commit_documents, or nobody hears of the change"]
#[derive(Debug)]
pub(crate) struct Committed {
    /// The document's version before and after.
    pub(crate) from: TagVersion,
    pub(crate) to: TagVersion,
    pub(crate) parts: ChangedParts,
    /// `Edit`, `Undo` (undo and redo) or `Import` (a result computed
    /// elsewhere).
    pub(crate) cause: ChangeCause,
    /// Blocks may have gained, lost or moved elements: field paths with
    /// element indices in them (drafts, popups) may name something else.
    pub(crate) layout_changed: bool,
    /// The content before and after, for whoever keeps every version of the
    /// tag in order.
    pub(crate) before: ContentStamp,
    pub(crate) after: ContentStamp,
}

/// The document was edited, undone or reloaded after the content that a
/// result was computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DocumentMoved;

impl std::fmt::Display for DocumentMoved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the tag was edited in the meantime")
    }
}

/// Parsed tag plus its unsaved-state and its edit history of tag versions.
/// `dirty` reflects divergence from the last successful save, while journal
/// entries may still exist after saving to support later undo operations.
pub(crate) struct TagDocument {
    /// Process-unique identity, never used twice. `dirty`'s revision restarts
    /// at zero when a tag is reloaded into a fresh document, so a cache keyed
    /// on the revision alone would take the reload for the tag it replaced.
    pub(crate) id: u64,
    /// The tag, shared with any reader that took it through [`Self::share`]
    /// and with the store's table. An edit writes through `Arc::make_mut`: it
    /// copies the blocks on the edited path and leaves the version a reader
    /// holds alone. Identity is [`Self::content_stamp`], never the Arc's
    /// address.
    tag: Arc<TagFile>,
    /// The number of the content the document has now, from a process-wide
    /// count. Every change takes a new one; undo and redo bring the old one
    /// back with the tag, so whoever read that state knows it again. Not to
    /// be taken for [`Dirty::revision`], which never goes back.
    state: u64,
    pub(crate) dirty: Dirty,
    /// Outside `core::document` a tag's journal is asked, its edit window
    /// closed and reopened, and its history restored from a recovery file.
    /// Its steps are taken by the document itself.
    pub(crate) journal: EditJournal,
    /// Advances whenever blocks may have gained, lost or moved elements: a
    /// block or parameter op, an undo or redo, a reorganize. A popup holds a
    /// field path with element indices in it, which point somewhere else
    /// once this moves.
    layout_revision: u64,
    /// The journal's top step when the document last matched its file. An
    /// undo or redo landing back on it means the document is as saved again.
    saved_at: SavedAt,
    /// The file or package this document was read from or last saved to, as
    /// it was then; `Missing` when there is none, or it is not known.
    stored: TagVersion,
    /// A test changed the content without a [`Committed`].
    #[cfg(test)]
    changed_by_test: bool,
}

/// A document's content before a change, kept until the change is known to
/// have landed: what the undo step restores and what the change went from.
/// Taken before the journal moves, which decides whether the document still
/// matches its file.
struct Before {
    tag: Arc<TagFile>,
    state: u64,
    version: TagVersion,
    content: ContentStamp,
}

impl JournalDocument for Before {
    fn snapshot_state(&self) -> Option<StepState> {
        self.tag.snapshot_state()
    }

    fn state_number(&self) -> Option<u64> {
        Some(self.state)
    }
}

/// Where the journal stood when a document last matched its file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SavedAt {
    /// No state is known to match the file.
    Unknown,
    /// The journal's stacks were empty.
    EmptyStack,
    /// This step was on top of the undo stack.
    Step(u64),
}

impl SavedAt {
    /// The journal's top step, from [`EditJournal::top_id`].
    fn top(top: Option<u64>) -> Self {
        top.map_or(Self::EmptyStack, Self::Step)
    }
}

fn next_document_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn next_state() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What differs between two contents of one document. Blocks they share are
/// skipped unread, so this costs what the change touched, not the tag.
fn changed_parts(before: &Arc<TagFile>, after: &Arc<TagFile>) -> ChangedParts {
    if Arc::ptr_eq(before, after) {
        return ChangedParts::Nothing;
    }
    ChangedParts::between(before, after, PARTS_LIMIT)
}

/// Whether a field path with element indices in it may name another element
/// after the change `parts` that left `tag`. A path to a block says that its
/// elements came, went or moved. Two elements that only traded places are
/// told apart by nothing but their values, so two changed elements of one
/// block count as moved as well.
fn moves_elements(parts: &ChangedParts, tag: &TagFile) -> bool {
    let paths = match parts {
        ChangedParts::Nothing => return false,
        ChangedParts::Whole => return true,
        ChangedParts::Fields(paths) => paths,
    };
    names_a_block(paths, tag) || {
        let mut changed: HashMap<TagFieldPath, usize> = HashMap::new();
        paths.iter().any(|path| {
            path.segments.iter().enumerate().any(|(depth, segment)| {
                let Some(element) = segment.index else { return false };
                let mut block = TagFieldPath { segments: path.segments[..=depth].to_vec() };
                block.segments[depth].index = None;
                *changed.entry(block).or_insert(element) != element
            })
        })
    }
}

/// Whether one of `paths` names a block of `tag`, or nothing in it any more.
fn names_a_block(paths: &[TagFieldPath], tag: &TagFile) -> bool {
    let root = tag.root();
    paths
        .iter()
        .any(|path| root.field_path(&path.to_string()).is_none_or(|field| field.as_block().is_some()))
}

impl TagDocument {
    fn made(tag: Arc<TagFile>, stored: TagVersion) -> Self {
        Self {
            id: next_document_id(),
            tag,
            state: next_state(),
            dirty: Dirty::default(),
            journal: EditJournal::default(),
            layout_revision: 0,
            saved_at: SavedAt::EmptyStack,
            stored,
            #[cfg(test)]
            changed_by_test: false,
        }
    }

    /// The tag as the store has it, shared: opening one that a preview
    /// already reads parses nothing.
    pub(crate) fn opened(read: TagHandle) -> Self {
        Self::made(read.tag, read.version)
    }

    /// A document without a known file: a new tag whose file is noted once it
    /// is written ([`Self::note_stored`]), a Material Editor's copy, a test's.
    pub(crate) fn clean(tag: TagFile) -> Self {
        Self::made(Arc::new(tag), TagVersion::Missing)
    }

    /// A document that starts life already modified — used for tags that exist
    /// only in memory (a newly-created or imported container tag with no backing
    /// payload on disk or in a pak), so closing it prompts to save and it feeds
    /// Export Mod as a modified tag.
    pub(crate) fn modified(tag: TagFile) -> Self {
        let mut document = Self::clean(tag);
        document.dirty.touch();
        document.saved_at = SavedAt::Unknown;
        document
    }

    /// The tag as it stands.
    pub(crate) fn tag(&self) -> &TagFile {
        &self.tag
    }

    /// The tag as it stands, shared rather than copied, with the stamp of the
    /// contents it holds, for a reader that keeps it past this borrow (a
    /// worker, a preview load). The shared version never changes: an edit
    /// while it is held copies the tag first. Drop it once read, so the next
    /// edit does not pay for that copy and the old version is freed.
    pub(crate) fn share(&self) -> (Arc<TagFile>, ContentStamp) {
        (Arc::clone(&self.tag), self.content_stamp())
    }

    /// The content as it stands, taken before something changes it.
    fn now(&self) -> Before {
        Before {
            tag: Arc::clone(&self.tag),
            state: self.state,
            version: self.version(),
            content: self.content_stamp(),
        }
    }

    /// Settle a batch of ops that wrote into [`Self::tag`]: if the content
    /// differs from `before`, one undo step (or a part of the run that is
    /// open) and what changed; if it does not, the document is as it was
    /// before the batch, its redo history included. `moves`: the layout
    /// changed, as far as the kind of the ops tells; `None` leaves it to
    /// what changed.
    fn keep_edit(&mut self, before: Before, label: &str, moves: Option<bool>) -> Option<Committed> {
        let parts = changed_parts(&before.tag, &self.tag);
        if parts == ChangedParts::Nothing {
            self.tag = before.tag;
            return None;
        }
        let layout_changed = moves.unwrap_or_else(|| match &parts {
            ChangedParts::Nothing => false,
            ChangedParts::Whole => true,
            ChangedParts::Fields(paths) => names_a_block(paths, &self.tag),
        });
        self.journal.begin_tag_edit(&before, label, &self.tag);
        Some(self.commit(before, next_state(), parts, ChangeCause::Edit, layout_changed))
    }

    fn record_tag_step(&mut self, before: &Before, label: &str) {
        self.journal.end_edit_window();
        self.journal.begin_tag_edit(before, label, &self.tag);
        self.journal.end_edit_window();
    }

    /// Count the change that put the content of state number `state` in
    /// place of `before`. The journal has taken its step by now.
    fn commit(
        &mut self, before: Before, state: u64, parts: ChangedParts, cause: ChangeCause, layout_changed: bool,
    ) -> Committed {
        self.state = state;
        self.dirty.touch();
        if self.saved_at == SavedAt::top(self.journal.top_id()) {
            if cause == ChangeCause::Undo {
                // Back at the step it was saved at: nothing is unsaved.
                self.dirty.clear();
            } else {
                // The edit joined the step the document was saved at, so no
                // step stands for the saved content any more.
                self.saved_at = SavedAt::Unknown;
            }
        }
        Committed {
            from: before.version,
            to: self.version(),
            parts,
            cause,
            layout_changed,
            before: before.content,
            after: self.content_stamp(),
        }
    }

    /// Take `tag`, computed from the content at `made_from`, as one undo step
    /// of its own. Nothing is recorded if nothing differs (`parts` is
    /// `Nothing`).
    pub(crate) fn replace_with(
        &mut self, made_from: ContentStamp, tag: Arc<TagFile>, label: &str,
    ) -> Result<Committed, DocumentMoved> {
        if self.content_stamp() != made_from {
            return Err(DocumentMoved);
        }
        let before = self.now();
        let parts = changed_parts(&before.tag, &tag);
        if parts == ChangedParts::Nothing {
            return Ok(Committed {
                from: before.version.clone(),
                to: before.version,
                parts,
                cause: ChangeCause::Import,
                layout_changed: false,
                before: before.content,
                after: before.content,
            });
        }
        let layout_changed = moves_elements(&parts, &tag);
        self.tag = tag;
        self.layout_revision += u64::from(layout_changed);
        self.record_tag_step(&before, label);
        Ok(self.commit(before, next_state(), parts, ChangeCause::Import, layout_changed))
    }

    /// Undo (`redo` false) or redo one step, giving its label. `None`:
    /// nothing to undo. `Err`: the step's bytes would not parse with `parse`;
    /// nothing changed. A step that was saved at counts as unmodified again.
    #[cfg(test)]
    pub(crate) fn step(
        &mut self, redo: bool, parse: impl FnOnce(&[u8]) -> Result<TagFile, String>,
    ) -> Option<Result<(Committed, String), String>> {
        self.step_with(redo, |target| target.to_tag(parse))
    }

    /// Resolve the target before moving either stack. Linked undo supplies the
    /// tag it already resolved while checking all participants.
    pub(crate) fn step_with(
        &mut self, redo: bool, restore: impl FnOnce(&StepState) -> Result<Arc<TagFile>, String>,
    ) -> Option<Result<(Committed, String), String>> {
        let target = if redo { self.journal.peek_redo() } else { self.journal.peek_undo() }?;
        let tag = match restore(target) {
            Ok(tag) => tag,
            Err(error) => return Some(Err(error)),
        };
        let before = self.now();
        let step = self.journal.step(redo, &before, Some(&tag))?;
        let parts = changed_parts(&before.tag, &tag);
        let layout_changed = moves_elements(&parts, &tag);
        self.tag = tag;
        // Whatever the step undid: a popup confirmed after an undo would
        // write what it was opened on over the state the user went back to.
        self.layout_revision += 1;
        let state = step.document_state.unwrap_or_else(next_state);
        Some(Ok((self.commit(before, state, parts, ChangeCause::Undo, layout_changed), step.label)))
    }

    /// Changes whenever this document's contents may have: any edit, undo or
    /// redo, or the document being replaced by a reload.
    pub(crate) fn content_stamp(&self) -> ContentStamp {
        ContentStamp { document: self.id, revision: self.dirty.revision() }
    }

    /// Changes whenever a field path with element indices in it may stop
    /// pointing where it did; see [`Self::layout_revision`]. Value edits
    /// leave it alone.
    pub(crate) fn layout_stamp(&self) -> LayoutStamp {
        LayoutStamp { document: self.id, revision: self.layout_revision }
    }

    /// What a reader of this document's content has: [`Self::stored`] while
    /// the document matches it, so an unchanged document and its file are one
    /// version, else the document's own number for the content. A document
    /// that no file is known of has its own number always.
    pub(crate) fn version(&self) -> TagVersion {
        let own = TagVersion::Document { id: self.id, revision: self.state };
        if !self.matches_file() {
            return own;
        }
        match &self.stored {
            TagVersion::Missing => own,
            stored @ (TagVersion::File(_) | TagVersion::Packed(_) | TagVersion::Document { .. }) => stored.clone(),
        }
    }

    /// The file or package this was read from or last saved to.
    pub(crate) fn stored(&self) -> &TagVersion {
        &self.stored
    }

    /// [`Self::stored`] if it is a loose file: only those are checked for
    /// changes on disk.
    pub(crate) fn disk(&self) -> Option<&TagFileStamp> {
        match &self.stored {
            TagVersion::File(stamp) => Some(stamp),
            TagVersion::Packed(_) | TagVersion::Document { .. } | TagVersion::Missing => None,
        }
    }

    /// The file changed by content we know (touched, a banner answered with
    /// "keep mine"): compare with this from now on. Unsaved edits over a file
    /// that holds something else now cannot be undone back to that file.
    pub(crate) fn note_stored(&mut self, stored: TagVersion) {
        if self.dirty.is_set() && !stored.same(&self.stored) {
            self.saved_at = SavedAt::Unknown;
        }
        self.stored = stored;
    }

    /// The backing package has another version but this tag's bytes are
    /// unchanged. The undo step matching those bytes is still valid.
    pub(crate) fn restamp_stored(&mut self, stored: TagVersion) {
        self.stored = stored;
    }

    /// The document was written to `stored` as it stood at `written`. The
    /// edit run ends here, so the next edit takes a step of its own rather
    /// than joining the saved one. If the document moved since, only `stored`
    /// is taken and it stays modified: no step stands for what was written.
    /// Returns whether it is clean now.
    pub(crate) fn mark_saved(&mut self, written: ContentStamp, stored: TagVersion) -> bool {
        if self.id != written.document {
            return false;
        }
        self.stored = stored;
        if self.content_stamp() != written {
            self.saved_at = SavedAt::Unknown;
            // An undo back to what was on disk may have made the document
            // clean while the worker was writing a different state.
            self.dirty.set = true;
            return false;
        }
        self.dirty.clear();
        self.journal.end_edit_window();
        self.saved_at = SavedAt::top(self.journal.top_id());
        true
    }

    /// The unsaved edits went into a project file, or are given up on close:
    /// the document is no longer modified, though its content is not the
    /// file's. So it does not match its file, and its version stays its own.
    pub(crate) fn set_unsaved_aside(&mut self) {
        if self.dirty.is_set() {
            self.dirty.clear();
            self.saved_at = SavedAt::Unknown;
        }
    }

    /// Whether the document holds what its file does. Edits set aside
    /// ([`Self::set_unsaved_aside`]) leave it unmodified over contents the
    /// file never got.
    pub(crate) fn matches_file(&self) -> bool {
        !self.dirty.is_set() && self.saved_at == SavedAt::top(self.journal.top_id())
    }

    /// After the journal's history was replaced (a recovered session): a
    /// clean document matches its file where the history now stands.
    pub(crate) fn note_history_replaced(&mut self) {
        self.saved_at = if self.dirty.is_set() {
            SavedAt::Unknown
        } else {
            SavedAt::top(self.journal.top_id())
        };
    }
}

/// How a test changes a document without the ops of a pane.
#[cfg(test)]
impl TagDocument {
    /// Edit in place as one undo step of its own. Always a change: `edit` may
    /// touch what [`ChangedParts::between`] does not compare.
    pub(crate) fn test_edit(&mut self, edit: impl FnOnce(&mut TagFile)) -> Committed {
        let before = self.now();
        edit(Arc::make_mut(&mut self.tag));
        let parts = match changed_parts(&before.tag, &self.tag) {
            ChangedParts::Nothing => ChangedParts::Whole,
            parts => parts,
        };
        let layout_changed = moves_elements(&parts, &self.tag);
        self.layout_revision += u64::from(layout_changed);
        self.record_tag_step(&before, "Edit");
        self.changed_by_test = true;
        self.commit(before, next_state(), parts, ChangeCause::Edit, layout_changed)
    }

    /// Modified, same content.
    pub(crate) fn test_touch(&mut self) {
        self.state = next_state();
        self.dirty.touch();
        self.changed_by_test = true;
    }

    /// Clean, as if just saved.
    pub(crate) fn test_saved(&mut self) {
        let stored = self.stored.clone();
        self.mark_saved(self.content_stamp(), stored);
        self.changed_by_test = true;
    }

    /// Whether a test changed this document itself, which nobody commits.
    pub(crate) fn changed_by_test(&self) -> bool {
        self.changed_by_test
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The revision has to keep climbing across a save, or a cache that saw
    /// revision 1, watched the document be saved and then edited again, would
    /// see revision 1 once more and skip work it needed to do.
    #[test]
    fn a_dirty_revision_never_repeats() {
        let mut dirty = Dirty::default();
        assert!(!dirty.is_set());
        dirty.touch();
        let first = dirty.revision();
        dirty.clear();
        assert!(!dirty.is_set());
        dirty.touch();
        assert!(dirty.is_set());
        assert_ne!(dirty.revision(), first);
    }

    fn model() -> TagFile {
        TagFile::new(crate::core::test_kits::test_definition_path("halo2_mcc/model.json")).unwrap()
    }

    fn set_distance(tag: &mut TagFile, value: &str) {
        apply::apply_field_edit(tag, "disappear distance", value).expect("a model has a disappear distance");
    }

    fn unparsed(_: &[u8]) -> Result<TagFile, String> {
        Err("a step of this session holds its tag".to_owned())
    }

    /// Undo and redo bring a content's own number back, so a reader that has
    /// it reads nothing again; the content stamp only grows, so a result
    /// computed before the undo no longer fits.
    #[test]
    fn undo_gives_the_old_version_back_and_a_new_content_stamp() {
        let mut doc = TagDocument::clean(model());
        let (opened, first) = (doc.version(), doc.content_stamp());
        let edit = doc.test_edit(|tag| set_distance(tag, "1"));
        assert!(edit.from.same(&opened) && !edit.to.same(&opened));
        assert!(matches!(&edit.parts, ChangedParts::Fields(paths) if paths.len() == 1) && !edit.layout_changed);

        let (undone, _) = doc.step(false, unparsed).expect("a step").expect("restores");
        assert!(undone.to.same(&opened) && doc.version().same(&opened));
        assert_eq!(undone.cause, ChangeCause::Undo);
        assert!(!doc.dirty.is_set(), "back as opened");
        assert_ne!(doc.content_stamp(), first);
        assert_eq!(doc.replace_with(first, Arc::new(model()), "Late").err(), Some(DocumentMoved));

        let (redone, _) = doc.step(true, unparsed).expect("a step").expect("restores");
        assert!(redone.to.same(&edit.to));
    }

    /// A result computed elsewhere is one step of its own, and one that
    /// changes nothing leaves no trace.
    #[test]
    fn a_computed_result_is_one_step_and_an_equal_one_is_none() {
        let mut doc = TagDocument::clean(model());
        let same = doc.replace_with(doc.content_stamp(), Arc::new(doc.tag().clone()), "Import").expect("fits");
        assert_eq!(same.parts, ChangedParts::Nothing);
        assert_eq!(same.before, same.after);
        assert!(!doc.journal.can_undo() && !doc.dirty.is_set());

        let mut changed = doc.tag().clone();
        set_distance(&mut changed, "2");
        let landed = doc.replace_with(doc.content_stamp(), Arc::new(changed), "Import").expect("fits");
        assert_eq!(landed.cause, ChangeCause::Import);
        assert!(doc.dirty.is_set());
        assert_eq!(doc.journal.stacks().0.len(), 1);
        assert_eq!(doc.journal.stacks().0[0].label, "Import");
    }

    /// Edits set aside are not a save: the document is unmodified, but does
    /// not match its file, and neither does its version.
    #[test]
    fn unsaved_edits_set_aside_do_not_match_the_file() {
        let mut doc = TagDocument::clean(model());
        let edited = doc.test_edit(|tag| set_distance(tag, "1")).to;
        doc.set_unsaved_aside();
        assert!(!doc.dirty.is_set() && !doc.matches_file());
        assert!(doc.version().same(&edited));
    }

    /// A save whose document was edited while it was written leaves the
    /// document modified, also after the edit is undone: no step stands for
    /// the state that was written.
    #[test]
    fn a_save_that_an_edit_overtook_leaves_the_document_modified() {
        let mut doc = TagDocument::clean(model());
        let _ = doc.test_edit(|tag| set_distance(tag, "1"));
        let written = doc.content_stamp();
        let _ = doc.test_edit(|tag| set_distance(tag, "2"));
        assert!(!doc.mark_saved(written, TagVersion::Missing));
        assert!(doc.step(false, unparsed).is_some_and(|stepped| stepped.is_ok()));
        assert!(doc.dirty.is_set());
        assert!(doc.mark_saved(doc.content_stamp(), TagVersion::Missing));
        assert!(!doc.dirty.is_set() && doc.matches_file());
    }
}
