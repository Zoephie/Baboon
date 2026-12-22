//! An open tag as a document: the tag, whether and how often it changed
//! since its last save, and its undo history; the edits that change it and
//! how they apply; and how typed text becomes a field value.

pub(crate) mod apply;
pub(crate) mod journal;
pub(crate) mod ops;
pub(crate) mod value;

use std::sync::Arc;

use blam_tags::TagFile;

use blam_tags::tag_files::tag_files_sync::TagFileStamp;
use journal::{EditJournal, StepState};

/// Whether a document diverges from its last save, and how many times it has
/// been changed.
///
/// The count exists so anything that caches a document's serialized bytes can
/// tell "still the same tag" from "edited again" without serializing it. The
/// Campaign Evolved autosave used to re-serialize every dirty document twice a
/// second purely to discover nothing had changed — 100 ms a tick with a 105 MiB
/// animation graph open.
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

    pub(crate) fn touch(&mut self) {
        self.set = true;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(crate) fn clear(&mut self) {
        self.set = false;
    }
}

/// Which contents of which open document something was built from: see
/// [`TagDocument::content_stamp`]. Moves on any edit, undo or redo, and a
/// reload gives the document a new id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ContentStamp {
    pub(crate) document: u64,
    pub(crate) revision: u64,
}

/// Which block layout of which open document a field path was taken
/// against: see [`TagDocument::layout_stamp`]. Value edits leave it alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct LayoutStamp {
    pub(crate) document: u64,
    pub(crate) revision: u64,
}

/// Parsed tag plus its unsaved-state and its edit history of tag versions.
/// `dirty` reflects divergence from the last successful save, while journal
/// entries may still exist after saving to support later undo operations.
pub(crate) struct TagDocument {
    /// Process-unique identity. `dirty`'s revision restarts at zero when a tag
    /// is reloaded into a fresh document, so a cache keyed on the revision
    /// alone would take the reload for the tag it replaced.
    pub(crate) id: u64,
    /// The tag, shared with any reader that took it through [`Self::share`].
    /// Only [`Self::edit_parts`] writes through it (`Arc::make_mut`), so an
    /// edit while a reader still holds the previous version copies it once
    /// and leaves the reader's version alone. Identity is
    /// [`Self::content_stamp`], never the Arc's address: an edit of an
    /// unshared Arc happens in place.
    tag: Arc<TagFile>,
    pub(crate) dirty: Dirty,
    pub(crate) journal: EditJournal,
    /// Advances whenever blocks may have gained, lost or moved elements: a
    /// block or parameter op, an undo or redo, a reorganize. A popup holds a
    /// field path with element indices in it, which point somewhere else
    /// once this moves.
    layout_revision: u64,
    /// The journal's top step when the document last matched its file. An
    /// undo or redo landing back on it means the document is as saved again.
    saved_at: SavedAt,
    /// The loose file this document was read from or last saved to, as it
    /// was then. `None` when there is no such file, or it is not known (a
    /// container tag, a new tag, a reimported bitmap): those are not checked
    /// for changes on disk.
    pub(crate) disk: Option<TagFileStamp>,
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
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl TagDocument {
    pub(crate) fn clean(tag: TagFile) -> Self {
        Self {
            id: next_document_id(),
            tag: Arc::new(tag),
            dirty: Dirty::default(),
            journal: EditJournal::default(),
            layout_revision: 0,
            saved_at: SavedAt::EmptyStack,
            disk: None,
        }
    }

    /// A document that starts life already modified — used for tags that exist
    /// only in memory (a newly-created or imported container tag with no backing
    /// payload on disk or in a pak), so closing it prompts to save and it feeds
    /// Export Mod as a modified tag.
    pub(crate) fn modified(tag: TagFile) -> Self {
        let mut dirty = Dirty::default();
        dirty.touch();
        Self {
            id: next_document_id(),
            tag: Arc::new(tag),
            dirty,
            journal: EditJournal::default(),
            layout_revision: 0,
            saved_at: SavedAt::Unknown,
            disk: None,
        }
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

    /// The document's tag, given up with the document.
    pub(crate) fn into_shared(self) -> Arc<TagFile> {
        self.tag
    }

    /// The tag to edit in place. The caller records the change (`dirty`, the
    /// journal) as for any edit.
    pub(crate) fn tag_mut(&mut self) -> &mut TagFile {
        self.edit_parts().0
    }

    /// The tag to edit in place and the change count beside it, borrowed
    /// together for an edit that bumps the count as it lands. The one
    /// place a shared tag is copied for writing.
    pub(crate) fn edit_parts(&mut self) -> (&mut TagFile, &mut Dirty) {
        (Arc::make_mut(&mut self.tag), &mut self.dirty)
    }

    /// Put `tag` in place of the document's tag, whole: a candidate that
    /// was validated on a copy, an undo or redo step, a reload. The caller
    /// records the change as for any edit.
    pub(crate) fn replace(&mut self, tag: TagFile) {
        self.tag = Arc::new(tag);
    }

    /// [`Self::replace`] with a version already shared: an undo or redo
    /// step swapped back in, kept as the journal held it.
    pub(crate) fn replace_shared(&mut self, tag: Arc<TagFile>) {
        self.tag = tag;
    }

    /// Open (or join) an undo step for an edit about to land, from the tag
    /// as it stands (shared, not copied: the edit's own `make_mut` copies
    /// it); see [`EditJournal::begin_edit`]. Always records for a tag.
    pub(crate) fn journal_begin_edit(&mut self, label: &str) -> bool {
        self.journal.begin_edit(&self.tag, label)
    }

    /// Step the journal back, recording the tag as it stands for redo; see
    /// [`EditJournal::undo`]. The caller restores the returned state.
    pub(crate) fn journal_undo(&mut self) -> Option<(StepState, String)> {
        self.journal.undo(&self.tag)
    }

    /// Step the journal forward, recording the tag as it stands for undo;
    /// see [`EditJournal::redo`]. The caller restores the returned state.
    pub(crate) fn journal_redo(&mut self) -> Option<(StepState, String)> {
        self.journal.redo(&self.tag)
    }

    /// Record the tag as it stood before an edit already made in place, as
    /// an undo step of its own; see [`EditJournal::record_step`]. `before`
    /// is what [`Self::share`] gave before the edit.
    pub(crate) fn journal_record_step(&mut self, before: Arc<TagFile>, label: &str) {
        self.journal.record_step(StepState::Tag(before), label);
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

    /// Record that blocks may have changed shape.
    pub(crate) fn note_layout_change(&mut self) {
        self.layout_revision += 1;
    }

    /// Record that the document was just written to its file. The edit run
    /// ends here, so the next edit takes a step of its own rather than
    /// joining the saved one.
    pub(crate) fn mark_saved(&mut self) {
        self.dirty.clear();
        self.journal.end_edit_window();
        self.saved_at = SavedAt::top(self.journal.top_id());
    }

    /// Whether the document holds what its file does. Discarding clears
    /// `dirty` too, over contents the file never got.
    pub(crate) fn matches_file(&self) -> bool {
        !self.dirty.is_set() && self.saved_at == SavedAt::top(self.journal.top_id())
    }

    /// After an undo or redo restored the document: if it is back at the
    /// step it was saved at, it holds nothing unsaved. Undoing back to the
    /// saved state used to leave the tag marked modified.
    pub(crate) fn settle_after_step(&mut self) {
        if self.saved_at == SavedAt::top(self.journal.top_id()) {
            self.dirty.clear();
        }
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
}
