//! What changed since the last publish, by workspace and tag: the queue that
//! [`Baboon::commit_documents`] and the disk watchers fill and that
//! [`Baboon::publish_changes`](Baboon) empties once per frame.
//!
//! A tag is in the queue once, however often it changed: from the first
//! version to the last, with everything that differs. While a value is
//! dragged, each frame's change goes out unsettled, and the whole drag once
//! more as one settled change when it ends, so who waits for the end sees one
//! ordinary change.
//!
//! The queue also knows the open documents as the process's registry
//! ([`open_tags`]) has them, and sets right what nobody committed: a document
//! opened, closed, moved, saved or read again.

use super::*;
use std::collections::BTreeMap;

use blam_tags::{ChangeCause, ChangedParts, OpenTag, TagChange, TagKey, TagReadList, TagVersion};

use crate::app::kits::Kit;
use crate::app::model_preview::load::job::drop_off_thread;
use crate::core::document::{ContentStamp, PARTS_LIMIT};
use crate::core::source::store::{open_tags, tag_key};

/// Everything that changed in one kit since the last publish. One element per
/// tag or kit file ([`TagKey::KIT_FILE`]), sorted by key.
#[derive(Clone, Debug)]
pub(in crate::app) struct ChangeBatch {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) changes: Vec<TagChange>,
    /// Beside `changes`, same length: the key the browser, tabs and documents
    /// use. `None`: a kit file, or a tag the kit's index does not list yet.
    pub(in crate::app) entries: Vec<Option<Arc<str>>>,
}

impl ChangeBatch {
    /// Whether what was made from the tags of `read` has to be made again.
    /// A version-only change is free only for a reader of its source
    /// version. A saved-only reader may still have the previous file.
    pub(in crate::app) fn concerns(&self, read: &TagReadList) -> bool {
        self.changes.iter().any(|change| {
            change.settled && read.affected_by(change)
                && (change.parts != ChangedParts::Nothing
                    || read.get(&change.tag).is_some_and(|version| !version.same(&change.from)))
        })
    }

    /// The change of the tag the browser calls `key`.
    pub(in crate::app) fn entry(&self, key: &str) -> Option<&TagChange> {
        let place = self.entries.iter().position(|entry| entry.as_deref() == Some(key))?;
        self.changes.get(place)
    }
}

/// One change on its way to the queue.
#[derive(Clone, Debug)]
pub(in crate::app) struct ChangedTag {
    pub(in crate::app) change: TagChange,
    pub(in crate::app) entry: Option<Arc<str>>,
}

/// One kit's batch, with what only the raw tags' table is told.
pub(super) struct DueBatch {
    pub(super) batch: ChangeBatch,
    /// The places in the batch of the tags whose files changed, which the
    /// batch's own causes need not say: an edit of the same tag may have been
    /// the later one.
    pub(super) on_disk: Vec<usize>,
}

/// In `DocumentsFeature::changes`.
#[derive(Default)]
pub(in crate::app) struct ChangeQueue {
    kits: HashMap<KitId, KitChanges>,
    /// The writer outlives a workspace being closed or replaced. Keep its
    /// reservation until the worker answers, even if the document is gone.
    pub(super) loose_writes: HashMap<(KitId, String), (u64, PathBuf)>,
    /// The listeners are being called: none of them may commit or queue.
    publishing: bool,
}

#[derive(Default)]
struct KitChanges {
    /// The kit's open documents as the registry has them.
    documents: BTreeMap<TagKey, KnownDocument>,
    /// Which tag each open document is, by the browser's key: worked out
    /// again only when the kit's entries came or went.
    names: HashMap<String, TagKey>,
    /// The source and the state of its entries that `names` was made from.
    names_at: Option<(u64, u64)>,
    pending: BTreeMap<TagKey, Pending>,
    /// Drags that did not end yet: all of each, from before its first change.
    runs: BTreeMap<TagKey, Pending>,
}

/// An open document as the registry was last told of it.
struct KnownDocument {
    entry: Arc<str>,
    id: u64,
    content: ContentStamp,
    version: TagVersion,
    stored: TagVersion,
}

/// A change, or several of one tag as one.
#[derive(Clone)]
struct Pending {
    changed: ChangedTag,
    /// Its file changed outside its document.
    on_disk: bool,
    /// Listeners were told a part of it, unsettled: it is published even if
    /// it ends where it began.
    told: bool,
}

impl KnownDocument {
    fn of(entry: Arc<str>, doc: &TagDocument) -> Self {
        Self {
            entry,
            id: doc.id,
            content: doc.content_stamp(),
            version: doc.version(),
            stored: doc.stored().clone(),
        }
    }

    fn is(&self, doc: &TagDocument) -> bool {
        self.id == doc.id
            && self.content == doc.content_stamp()
            && is_version(&self.version, &doc.version())
            && is_version(&self.stored, doc.stored())
    }

    /// Whether `version` is one of this document's own.
    fn owns(&self, version: &TagVersion) -> bool {
        matches!(version, TagVersion::Document { id, .. } if *id == self.id)
    }
}

/// Whether both are one version. [`TagVersion::same`] asks for the same
/// content, which a file that could not be asked about does not even have
/// with itself.
fn is_version(a: &TagVersion, b: &TagVersion) -> bool {
    a.same(b) || matches!((a, b), (TagVersion::File(a), TagVersion::File(b)) if a == b)
}

/// Whether a change of this cause happened to the tag's file or package, not
/// in its document. A save has told the table itself.
fn is_on_disk(cause: ChangeCause) -> bool {
    match cause {
        ChangeCause::Disk | ChangeCause::Import | ChangeCause::Rename | ChangeCause::Delete | ChangeCause::Mount => true,
        ChangeCause::Edit | ChangeCause::Undo | ChangeCause::Save | ChangeCause::Close => false,
    }
}

/// What two changes, one after the other, changed.
fn united(earlier: ChangedParts, later: ChangedParts) -> ChangedParts {
    match (earlier, later) {
        (ChangedParts::Nothing, parts) | (parts, ChangedParts::Nothing) => parts,
        (ChangedParts::Whole, _) | (_, ChangedParts::Whole) => ChangedParts::Whole,
        (ChangedParts::Fields(mut paths), ChangedParts::Fields(more)) => {
            for path in more {
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            if paths.len() > PARTS_LIMIT { ChangedParts::Whole } else { ChangedParts::Fields(paths) }
        }
    }
}

impl Pending {
    fn new(changed: ChangedTag) -> Self {
        // An import lands in the document or in the file; only the file is
        // the table's concern.
        let on_disk = is_on_disk(changed.change.cause) && !matches!(changed.change.to, TagVersion::Document { .. });
        Self { changed, on_disk, told: false }
    }

    /// Whether this is news of the tag's file alone, which leaves a document
    /// with unsaved edits as it is. One that was read again says so itself,
    /// from the document's own version.
    fn is_beside_document(&self) -> bool {
        let change = &self.changed.change;
        matches!(change.cause, ChangeCause::Disk | ChangeCause::Mount)
            && !matches!(change.from, TagVersion::Document { .. })
    }

    /// This change and `later` as one.
    fn followed_by(self, later: Pending) -> Self {
        if matches!(self.changed.change.to, TagVersion::Document { .. }) && later.is_beside_document() {
            // A look at the folder that began before the edit answers after
            // it: who shows the tag still has to hear of the edit.
            let mut edit = self;
            edit.on_disk |= later.on_disk;
            edit.changed.change.settled = later.changed.change.settled;
            return edit;
        }
        let (before, after) = (self.changed.change, later.changed.change);
        // A save after an edit says that nothing differs, of what it saved.
        let cause = if after.parts != ChangedParts::Nothing || before.parts == ChangedParts::Nothing {
            after.cause
        } else {
            before.cause
        };
        Self {
            changed: ChangedTag {
                change: TagChange {
                    tag: after.tag,
                    from: before.from,
                    to: after.to,
                    parts: united(before.parts, after.parts),
                    cause,
                    settled: after.settled,
                },
                entry: later.changed.entry.or(self.changed.entry),
            },
            on_disk: self.on_disk || later.on_disk,
            told: self.told || later.told,
        }
    }

    /// It ended where it began, and nobody was told of the way.
    fn is_void(&self) -> bool {
        !self.told && self.changed.change.from.same(&self.changed.change.to)
    }
}

impl KitChanges {
    fn push(&mut self, changed: ChangedTag) {
        let tag = changed.change.tag.clone();
        let settled = changed.change.settled;
        let next = Pending::new(changed);
        // An open run holds all that waits here as well: what waited when it
        // began went into it.
        let run = self.runs.remove(&tag);
        let waiting = self.pending.remove(&tag);
        if settled {
            let whole = match run.or(waiting) {
                Some(earlier) => earlier.followed_by(next),
                None => next,
            };
            self.pending.insert(tag, whole);
            return;
        }
        let run = match run.or_else(|| waiting.clone()) {
            Some(earlier) => earlier.followed_by(next.clone()),
            None => next.clone(),
        };
        let waiting = match waiting {
            Some(earlier) => earlier.followed_by(next),
            None => next,
        };
        self.runs.insert(tag.clone(), run);
        self.pending.insert(tag, waiting);
    }

    /// End the drags that are over: the button is up, or the document closed
    /// its edit window (the next edit is another undo step).
    fn settle_runs(&mut self, kit: Option<&Kit>, released: bool) {
        let is_open = |run: &Pending| {
            let key = run.changed.entry.as_deref();
            key.and_then(|key| kit?.parsed_tags.get(key)).is_some_and(|doc| doc.journal.is_coalescing())
        };
        let over: Vec<TagKey> = self
            .runs
            .iter()
            .filter(|(_, run)| released || !is_open(run))
            .map(|(tag, _)| tag.clone())
            .collect();
        for tag in over {
            if let Some(mut run) = self.runs.remove(&tag) {
                run.changed.change.settled = true;
                self.pending.insert(tag, run);
            }
        }
    }

    /// Take what waits, for the listeners. `None`: nothing.
    fn take_waiting(&mut self, kit: KitId) -> Option<DueBatch> {
        let mut batch = ChangeBatch { kit, changes: Vec::new(), entries: Vec::new() };
        let mut on_disk = Vec::new();
        for (tag, pending) in std::mem::take(&mut self.pending) {
            if pending.is_void() {
                continue;
            }
            if !pending.changed.change.settled && let Some(run) = self.runs.get_mut(&tag) {
                run.told = true;
            }
            if pending.on_disk {
                on_disk.push(batch.changes.len());
            }
            batch.changes.push(pending.changed.change);
            batch.entries.push(pending.changed.entry);
        }
        (!batch.changes.is_empty()).then_some(DueBatch { batch, on_disk })
    }

    /// Which tag the document open at `key` is. A document whose entry the
    /// kit does not list any more keeps the name it had.
    fn tag_of(&mut self, kit: &Kit, key: &str) -> Option<TagKey> {
        let find = |key: &str| {
            let source = kit.source.as_ref()?;
            Some(tag_key(&source.tags, kit.entry_for_key(key)?))
        };
        let at = (kit.source_session, kit.generation);
        if self.names_at != Some(at) {
            if self.names_at.is_none_or(|(session, _)| session != kit.source_session) {
                self.names.clear();
            }
            self.names.retain(|key, _| kit.parsed_tags.contains_key(key));
            for (key, tag) in &mut self.names {
                if let Some(now) = find(key) {
                    *tag = now;
                }
            }
            self.names_at = Some(at);
        }
        if let Some(tag) = self.names.get(key) {
            return Some(tag.clone());
        }
        let tag = find(key)?;
        self.names.insert(key.to_owned(), tag.clone());
        Some(tag)
    }

    /// Whether the registry was told all there is to tell of `kit`'s
    /// documents: one comparison per open document, every frame.
    fn is_up_to_date(&self, kit: &Kit) -> bool {
        self.names_at == Some((kit.source_session, kit.generation))
            && self.documents.len() == kit.parsed_tags.len()
            && kit.parsed_tags.iter().all(|(key, doc)| {
                self.names.get(key).and_then(|tag| self.documents.get(tag)).is_some_and(|known| known.is(doc))
            })
    }

    /// Compare the kit's documents with what the registry was told, and put
    /// right what nobody committed. The tags that left the registry go into
    /// `left`.
    fn reconcile(&mut self, kit: &Kit, left: &mut Vec<TagKey>) {
        if self.is_up_to_date(kit) {
            return;
        }
        let mut keys: Vec<&String> = kit.parsed_tags.keys().collect();
        keys.sort();
        let mut now: BTreeMap<TagKey, (KnownDocument, &TagDocument)> = BTreeMap::new();
        for key in keys {
            let doc = &kit.parsed_tags[key];
            if let Some(tag) = self.tag_of(kit, key) {
                now.insert(tag, (KnownDocument::of(Arc::from(key.as_str()), doc), doc));
            }
        }
        let before = std::mem::take(&mut self.documents);
        let were_open: HashSet<u64> = before.values().map(|known| known.id).collect();
        let are_open: HashSet<u64> = now.values().map(|(known, _)| known.id).collect();

        for (tag, known) in &before {
            if !now.contains_key(tag) {
                let cause = if are_open.contains(&known.id) { ChangeCause::Rename } else { ChangeCause::Close };
                self.take_out(tag, known, cause);
                left.push(tag.clone());
            }
        }
        for (tag, (known, doc)) in now {
            match before.get(&tag) {
                Some(last) if last.is(doc) => {}
                Some(last) if last.id == known.id => {
                    register(&tag, doc);
                    if !is_version(&last.version, &known.version) {
                        let same_content = last.content == known.content;
                        debug_assert!(
                            same_content || is_changed_by_test(doc),
                            "{} was edited, and what it changed never reached commit_documents",
                            known.entry
                        );
                        let (parts, cause) = if same_content {
                            (ChangedParts::Nothing, ChangeCause::Save)
                        } else {
                            (ChangedParts::Whole, ChangeCause::Edit)
                        };
                        self.tell(&tag, &known, last.version.clone(), parts, cause);
                    }
                }
                Some(last) => {
                    // Read again, or another document took the name over.
                    register(&tag, doc);
                    if !last.version.same(&known.version) {
                        let is_own = |version: &TagVersion| matches!(version, TagVersion::Document { .. });
                        let cause = if are_open.contains(&last.id) || were_open.contains(&known.id) {
                            ChangeCause::Rename
                        } else if is_own(&known.version) {
                            ChangeCause::Import
                        } else if is_own(&last.version) {
                            ChangeCause::Close
                        } else {
                            ChangeCause::Disk
                        };
                        self.tell(&tag, &known, last.version.clone(), ChangedParts::Whole, cause);
                    }
                }
                None => {
                    register(&tag, doc);
                    if known.owns(&known.version) {
                        let cause =
                            if were_open.contains(&known.id) { ChangeCause::Rename } else { ChangeCause::Import };
                        self.tell(&tag, &known, known.stored.clone(), ChangedParts::Whole, cause);
                    }
                }
            }
            self.documents.insert(tag, known);
        }
    }

    /// Queue that `tag` is at its document's version now, unless a change
    /// that is queued already says so.
    fn tell(&mut self, tag: &TagKey, known: &KnownDocument, from: TagVersion, parts: ChangedParts, cause: ChangeCause) {
        let is_told =
            self.pending.get(tag).is_some_and(|pending| is_version(&pending.changed.change.to, &known.version));
        if !is_told {
            let change = TagChange { tag: tag.clone(), from, to: known.version.clone(), parts, cause, settled: true };
            self.push(ChangedTag { change, entry: Some(Arc::clone(&known.entry)) });
        }
    }

    /// Take a document that is gone out of the registry. Who read its unsaved
    /// edits reads the file again, unless a queued change already leads there
    /// (it was saved and closed in one frame).
    fn take_out(&mut self, tag: &TagKey, known: &KnownDocument, cause: ChangeCause) {
        // The registry may hold the last count of a big tag.
        let held = open_tags().get(tag);
        open_tags().remove(tag);
        if held.is_some() {
            let bytes = match &known.stored {
                TagVersion::File(stamp) => usize::try_from(stamp.size()).unwrap_or(usize::MAX),
                TagVersion::Packed(_) | TagVersion::Document { .. } | TagVersion::Missing => 0,
            };
            drop_off_thread(held, bytes);
        }
        let leads_away =
            self.pending.get(tag).is_some_and(|pending| !known.owns(&pending.changed.change.to));
        if known.owns(&known.version) && !leads_away {
            let change = TagChange {
                tag: tag.clone(),
                from: known.version.clone(),
                to: known.stored.clone(),
                parts: ChangedParts::Whole,
                cause,
                settled: true,
            };
            self.push(ChangedTag { change, entry: Some(Arc::clone(&known.entry)) });
        }
    }
}

/// Give every reader `doc` as it stands.
fn register(tag: &TagKey, doc: &TagDocument) {
    open_tags().set(tag.clone(), OpenTag { tag: doc.share().0, version: doc.version() });
}

/// Whether a test edited the document itself, with nobody to commit it.
fn is_changed_by_test(doc: &TagDocument) -> bool {
    #[cfg(test)]
    {
        doc.changed_by_test()
    }
    #[cfg(not(test))]
    {
        let _ = doc;
        false
    }
}

impl ChangeQueue {
    pub(super) fn push(&mut self, kit: KitId, changed: ChangedTag) {
        self.assert_not_publishing();
        self.kits.entry(kit).or_default().push(changed);
    }

    /// Give every reader the document open at `key` as it stands now, before
    /// anything reads the edit. `None`: it is not open, or nothing says which
    /// tag it is (a kit without a source).
    pub(super) fn register(&mut self, kit: &Kit, key: &str) -> Option<TagKey> {
        self.assert_not_publishing();
        let doc = kit.parsed_tags.get(key)?;
        let changes = self.kits.entry(kit.id).or_default();
        let tag = changes.tag_of(kit, key)?;
        register(&tag, doc);
        changes.documents.insert(tag.clone(), KnownDocument::of(Arc::from(key), doc));
        Some(tag)
    }

    /// What the browser calls the open document that is `tag`.
    pub(super) fn open_key(&mut self, kit: &Kit, tag: &TagKey) -> Option<String> {
        let changes = self.kits.entry(kit.id).or_default();
        let mut keys: Vec<&String> = kit.parsed_tags.keys().collect();
        keys.sort();
        keys.into_iter().find(|key| changes.tag_of(kit, key).as_ref() == Some(tag)).cloned()
    }

    /// A listener that changed something would be told of it in the middle of
    /// a batch that others have not seen yet.
    pub(super) fn assert_not_publishing(&self) {
        debug_assert!(!self.publishing, "a listener of a change batch must not commit or queue a change");
    }

    pub(super) fn set_publishing(&mut self, publishing: bool) {
        self.publishing = publishing;
    }

    /// Bring the registry in line with the documents that are open, and queue
    /// what that changed for who read them. Of a workspace that closed, every
    /// document is gone.
    pub(super) fn reconcile(&mut self, model: &Model) {
        let mut left = Vec::new();
        for kit in &model.kits {
            // Nothing of a kit that has no documents and never had any.
            if !kit.parsed_tags.is_empty() || self.kits.contains_key(&kit.id) {
                self.kits.entry(kit.id).or_default().reconcile(kit, &mut left);
            }
        }
        for id in self.closed_kits(model) {
            if let Some(changes) = self.kits.get_mut(&id) {
                for (tag, known) in std::mem::take(&mut changes.documents) {
                    changes.take_out(&tag, &known, ChangeCause::Close);
                    left.push(tag);
                }
            }
        }
        // Two workspaces on one folder call its tags the same.
        for tag in left {
            let still_open = model.kits.iter().find_map(|kit| {
                let known = self.kits.get(&kit.id)?.documents.get(&tag)?;
                kit.parsed_tags.get(&*known.entry)
            });
            if let Some(doc) = still_open {
                register(&tag, doc);
            }
        }
    }

    /// What is due in every workspace, in their order, then in those that
    /// closed. `released`: no mouse button is held.
    pub(super) fn take_due(&mut self, model: &Model, released: bool) -> Vec<DueBatch> {
        let mut due = Vec::new();
        for kit in &model.kits {
            if let Some(changes) = self.kits.get_mut(&kit.id) {
                changes.settle_runs(Some(kit), released);
                due.extend(changes.take_waiting(kit.id));
            }
        }
        for id in self.closed_kits(model) {
            if let Some(mut changes) = self.kits.remove(&id) {
                changes.settle_runs(None, true);
                due.extend(changes.take_waiting(id));
            }
        }
        due
    }

    fn closed_kits(&self, model: &Model) -> Vec<KitId> {
        let mut closed: Vec<KitId> = self.kits.keys().copied().filter(|id| model.kit_index(*id).is_none()).collect();
        closed.sort_by_key(|id| id.0);
        closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::{StoreId, TagFieldPath, TagName};

    fn tag() -> TagKey {
        TagKey {
            store: StoreId::of(Path::new("a changed tag's kit"), None, None),
            group: u32::from_be_bytes(*b"mode"),
            name: TagName::new("crate"),
        }
    }

    fn state(revision: u64) -> TagVersion {
        TagVersion::Document { id: u64::MAX, revision }
    }

    fn fields(paths: &[&str]) -> ChangedParts {
        ChangedParts::Fields(paths.iter().map(|path| path.parse::<TagFieldPath>().expect("a path")).collect())
    }

    fn change(from: TagVersion, to: TagVersion, parts: ChangedParts, cause: ChangeCause, settled: bool) -> ChangedTag {
        ChangedTag { change: TagChange { tag: tag(), from, to, parts, cause, settled }, entry: None }
    }

    /// The one change that waits, if any.
    fn told(changes: &mut KitChanges) -> Option<TagChange> {
        let batch = changes.take_waiting(KitId(7))?.batch;
        assert_eq!((batch.changes.len(), batch.entries.len()), (1, 1));
        batch.changes.into_iter().next()
    }

    /// Everything that happened to a tag between two publishes is one change:
    /// first version to last, all parts, and the cause of what changed it
    /// last. A save changes nothing, so it does not hide the edit before it.
    #[test]
    fn several_changes_of_a_tag_are_told_as_one() {
        let mut changes = KitChanges::default();
        changes.push(change(state(1), state(2), fields(&["a", "b"]), ChangeCause::Edit, true));
        changes.push(change(state(2), state(3), fields(&["b", "c"]), ChangeCause::Undo, true));
        changes.push(change(state(3), TagVersion::Missing, ChangedParts::Nothing, ChangeCause::Save, true));
        let one = told(&mut changes).expect("a change");
        assert!(one.from.same(&state(1)) && one.to.same(&TagVersion::Missing));
        assert_eq!(one.parts, fields(&["a", "b", "c"]));
        assert_eq!(one.cause, ChangeCause::Undo);
        assert!(told(&mut changes).is_none(), "told once");
    }

    /// An edit undone before anybody was told of it is no change.
    #[test]
    fn a_change_that_ends_where_it_began_is_left_out() {
        let mut changes = KitChanges::default();
        changes.push(change(state(1), state(2), fields(&["a"]), ChangeCause::Edit, true));
        changes.push(change(state(2), state(1), fields(&["a"]), ChangeCause::Undo, true));
        assert!(told(&mut changes).is_none());
    }

    /// A look at the folder that lands behind an edit, in the same frame,
    /// takes nothing from it, whether the file is another one or not. A
    /// document read again from its file does.
    #[test]
    fn news_of_the_file_does_not_hide_an_edit() {
        let on_disk = std::fs::metadata(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).expect("a file");
        let file = |bytes: &[u8]| TagVersion::File(blam_tags::tag_files::tag_files_sync::TagFileStamp::of(&on_disk, bytes));
        let (read, other) = (file(b"as read"), file(b"another"));
        for found in [read.clone(), other.clone(), TagVersion::Missing] {
            let mut changes = KitChanges::default();
            changes.push(change(read.clone(), state(1), fields(&["a"]), ChangeCause::Edit, true));
            changes.push(change(read.clone(), found, ChangedParts::Whole, ChangeCause::Disk, true));
            let due = changes.take_waiting(KitId(7)).expect("the edit is told");
            let one = &due.batch.changes[0];
            assert!(one.from.same(&read) && one.to.same(&state(1)), "{one:?}");
            assert_eq!((&one.parts, one.cause), (&fields(&["a"]), ChangeCause::Edit));
            assert_eq!(due.on_disk, [0], "the raw tags' table asks the file again");
        }
        let mut changes = KitChanges::default();
        changes.push(change(read, state(1), fields(&["a"]), ChangeCause::Edit, true));
        changes.push(change(state(1), other.clone(), ChangedParts::Whole, ChangeCause::Disk, true));
        assert!(told(&mut changes).expect("read again").to.same(&other));
    }

    #[test]
    fn a_save_changes_the_picture_of_a_saved_only_reader() {
        let change = change(state(2), TagVersion::Missing, ChangedParts::Nothing, ChangeCause::Save, true).change;
        let batch = ChangeBatch { kit: KitId(7), changes: vec![change], entries: vec![None] };
        let mut read = TagReadList::default();
        read.set(&tag(), state(2));
        assert!(!batch.concerns(&read));
        read.set(&tag(), state(1));
        assert!(batch.concerns(&read));
    }

    /// Too many parts are the whole tag.
    #[test]
    fn many_parts_become_the_whole_tag() {
        let names: Vec<String> = (0..=PARTS_LIMIT).map(|index| format!("f{index}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (first, last) = names.split_at(PARTS_LIMIT);
        assert_eq!(united(fields(first), fields(&first[..3])), fields(first), "the same parts again are no more");
        assert_eq!(united(fields(first), fields(last)), ChangedParts::Whole);
        assert_eq!(united(ChangedParts::Whole, ChangedParts::Nothing), ChangedParts::Whole);
    }

    /// Who waits for the end of a drag sees one ordinary change over all of
    /// it, also if the value came back to where it was: others were shown the
    /// values between.
    #[test]
    fn a_drag_is_told_as_it_goes_and_once_as_a_whole() {
        let mut changes = KitChanges::default();
        changes.push(change(state(1), state(2), fields(&["a"]), ChangeCause::Edit, false));
        assert!(!told(&mut changes).expect("told as it goes").settled);
        changes.push(change(state(2), state(1), fields(&["b"]), ChangeCause::Edit, false));
        changes.settle_runs(None, true);
        let whole = told(&mut changes).expect("the end is told");
        assert!(whole.settled && whole.from.same(&state(1)) && whole.to.same(&state(1)));
        assert_eq!(whole.parts, fields(&["a", "b"]));
        assert!(changes.runs.is_empty() && told(&mut changes).is_none());
    }
}
