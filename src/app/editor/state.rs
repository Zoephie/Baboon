//! editing application state.
//! It owns state types only; drawing them and acting on them belong to the feature's other modules.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use blam_sim::tag_files::TagKit;
use blam_tags::TagKey;

use super::*;
use crate::app::browser::thumbnails::Thumbnails;
use crate::core::document::{ContentStamp, LayoutStamp};
use crate::core::source::ce_audio::CeSounds;

pub(in crate::app) enum DeferredFileAction {
    SaveCurrentTag,
    SaveCurrentTagAs,
    /// Write this workspace's Baboon project to the `.baboon` it is associated
    /// with, asking for one when it has none. Deferred like the other saves, so
    /// an edit still focused in the editor is committed before the capture.
    SaveProject,
    SaveProjectAs,
    ExportMod,
    /// Write every tag the mounted containers ship to a folder. Deferred like
    /// the other actions that open a native dialog straight from the menu.
    ExtractAllContainerTags,
    PokeCurrentTag,
    Close(PendingCloseAction),
    /// Close whatever the active workspace currently has selected — a tag tab,
    /// or a Chimp package when that surface is up. Which one it is cannot be
    /// decided at `Ctrl+W` time without duplicating the surface check that
    /// `SaveCurrentTag` already defers, so this resolves alongside it.
    CloseCurrentTab,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct EditDraft {
    pub(in crate::app) text: String,
    baseline: String,
    pub(in crate::app) changed: bool,
    /// The pass the draft's row was last drawn on.
    drawn_pass: u64,
    /// How to commit it without its row, set while it holds a change.
    commit: Option<DraftCommit>,
}

/// How a changed draft becomes edits when it has to be committed without its
/// row: a save, a close, or a pass that no longer draws it (a collapsed
/// section, another sub-tab, another block element).
///
/// A row commits through its text box losing focus, and that is only seen by
/// drawing the box. Saving and closing run before the next draw, and a box
/// that stops being drawn never sees its loss, so each lost the edit. The row
/// leaves this behind instead, built from the same code its own commit runs.
#[derive(Clone)]
pub(in crate::app) struct DraftCommit {
    tag_key: String,
    /// Every draft the commit reads, the row's own included; committing one
    /// commits them all.
    members: Rc<[String]>,
    build: Rc<DraftCommitBuild>,
}

/// Builds a [`DraftCommit`]'s edits from the drafts as they stand.
type DraftCommitBuild = dyn Fn(&EditDrafts) -> Result<DeferredOps, String>;

impl std::fmt::Debug for DraftCommit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DraftCommit")
            .field("tag_key", &self.tag_key)
            .field("members", &self.members)
            .finish_non_exhaustive()
    }
}

impl DraftCommit {
    /// A commit that reads the drafts `members`, in order.
    pub(in crate::app) fn new(
        tag_key: &str,
        members: Vec<String>,
        build: impl Fn(&[&str]) -> Result<DeferredOps, String> + 'static,
    ) -> Self {
        let members: Rc<[String]> = members.into();
        let read = members.clone();
        Self {
            tag_key: tag_key.to_owned(),
            members,
            build: Rc::new(move |drafts: &EditDrafts| {
                let texts = read
                    .iter()
                    .map(|key| drafts.entries.get(key).map_or("", |draft| draft.text.as_str()))
                    .collect::<Vec<_>>();
                build(&texts)
            }),
        }
    }
}

impl EditDraft {
    fn new(value: impl Into<String>) -> Self {
        let text = value.into();
        Self {
            baseline: text.clone(),
            text,
            changed: false,
            drawn_pass: 0,
            commit: None,
        }
    }

    /// Follow the tag's value: a draft holding no change shows it, and a
    /// change the tag now holds settles. `exact` compares the change as it
    /// is; otherwise surrounding whitespace doesn't count, as a number box
    /// reads none.
    fn synchronize(&mut self, value: &str, exact: bool) {
        if self.changed {
            let holds = if exact { self.text == value } else { self.text.trim() == value.trim() };
            if holds {
                value.clone_into(&mut self.text);
                value.clone_into(&mut self.baseline);
                self.changed = false;
                self.commit = None;
            }
        } else if self.baseline != value {
            value.clone_into(&mut self.text);
            value.clone_into(&mut self.baseline);
        }
    }

    pub(in crate::app) fn note_response(&mut self, response: &egui::Response) {
        self.changed |= response.changed();
    }

    /// Whether the draft's change commits now: its box lost focus, or Enter
    /// was pressed in it. A committed draft holds no change any more, so the
    /// box shows the tag's value from then on, as the tag displays it (`1.10`
    /// becomes `1.1`), and an undo shows through it.
    ///
    /// Escape gives up focus too, but throws the change away: the box goes
    /// back to the tag's value and nothing commits.
    pub(in crate::app) fn should_commit(&mut self, ui: &egui::Ui, response: &egui::Response) -> bool {
        if !self.changed {
            return false;
        }
        let lost_focus = lost_focus_once(response);
        if lost_focus && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.text = self.baseline.clone();
            self.mark_committed();
            return false;
        }
        let commit = lost_focus
            || (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
        if commit {
            self.mark_committed();
        }
        commit
    }

    /// Record that the draft's change has gone to the tag (or was thrown
    /// away), so nothing commits it again.
    pub(in crate::app) fn mark_committed(&mut self) {
        self.changed = false;
        self.commit = None;
    }

    /// Leave behind how to commit this draft's change without its row. Only
    /// a draft holding a change keeps one.
    pub(in crate::app) fn keep_commit(&mut self, commit: impl FnOnce() -> DraftCommit) {
        if self.changed {
            self.commit = Some(commit());
        }
    }

    /// Drop any commit left behind for this draft: its change is not to be
    /// written without its row.
    pub(in crate::app) fn forget_commit(&mut self) {
        self.commit = None;
    }

    /// Show the value the draft started from again, as after an Escape.
    pub(in crate::app) fn restore_baseline(&mut self) {
        self.text = self.baseline.clone();
    }

    pub(in crate::app) fn set_clean(&mut self, value: impl Into<String>) {
        let value = value.into();
        self.text = value.clone();
        self.baseline = value;
        self.mark_committed();
    }
}

/// Which changed drafts [`EditDrafts::take_uncommitted`] commits.
#[derive(Clone, Copy)]
pub(in crate::app) enum DraftFlush {
    /// Every one: a save or a close is about to read the tags.
    All,
    /// Those whose row was not drawn on this pass, so it will not see its
    /// box lose focus.
    NotDrawnOn(u64),
}

/// A number for one editing session whose state the previews draw before it
/// is in the document: the text being typed in a tag, or a color or function
/// window held open. Never given twice, so one session cannot take back
/// another's.
pub(in crate::app) fn next_draft_session() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What a tag's changed rows would write, as last built.
struct LiveTexts {
    /// Every text the rows' commits read, by draft key, in the order the
    /// commits run in.
    texts: Vec<(String, String)>,
    number: u64,
    /// `None`: one of the rows does not parse.
    ops: Option<Arc<DeferredOps>>,
}

/// What the previews were last told of a tag's changed rows.
struct SentTexts {
    session: u64,
    number: u64,
    /// The content of the tag the rows stood on.
    document: ContentStamp,
}

/// What a color or function window held open over a tag would write now.
struct WindowDraft {
    tag_key: String,
    /// The tag's layout when the window opened.
    opened_at: Option<LayoutStamp>,
    /// `None`: it shows what the tag holds, or it closed.
    ops: Option<Arc<DeferredOps>>,
    /// The content of the tag the previews last laid it over; `None` until
    /// they were told.
    told: Option<ContentStamp>,
}

/// One thing to tell the previews of a tag's unwritten edits: `ops` lie over
/// its document, or with `None` the session's are taken back.
pub(in crate::app) struct UnsentDraft {
    pub(in crate::app) tag_key: String,
    pub(in crate::app) session: u64,
    pub(in crate::app) opened_at: Option<LayoutStamp>,
    pub(in crate::app) ops: Option<Arc<DeferredOps>>,
}

#[derive(Default)]
pub(in crate::app) struct EditDrafts {
    entries: HashMap<String, EditDraft>,
    /// The pass rows are being drawn on, stamped on each draft they touch.
    pass: u64,
    /// The buffer [`Self::row_key`] writes a row's key into, given back by
    /// the last row that used it.
    row_key: String,
    /// By tag, only while it has changed rows (see [`Self::live`]).
    live: RefCell<HashMap<String, LiveTexts>>,
    /// By tag, only while the previews draw its changed rows (see
    /// [`Self::unsent`]).
    sent: HashMap<String, SentTexts>,
    /// The color and function windows over this kit's tags whose state the
    /// previews draw, by session.
    windows: BTreeMap<u64, WindowDraft>,
    /// The tag each session's draft lies over in the previews.
    told: BTreeMap<u64, TagKey>,
}

impl EditDrafts {
    /// Start stamping drafts with `pass`, egui's pass number. Called before
    /// any row draws.
    pub(in crate::app) fn begin_pass(&mut self, pass: u64) {
        self.pass = pass;
    }

    /// `tag_key|path`, the key a field row's draft is kept under, written into
    /// the buffer the last row gave back with [`Self::give_back_row_key`]: a
    /// row drawn every frame then builds its key without allocating. A row
    /// that never gives its key back costs only that allocation.
    pub(in crate::app) fn row_key(&mut self, tag_key: &str, path: &str) -> String {
        let mut key = std::mem::take(&mut self.row_key);
        key.clear();
        key.push_str(tag_key);
        key.push('|');
        key.push_str(path);
        key
    }

    /// Keeps `key`'s buffer for the next row's [`Self::row_key`].
    pub(in crate::app) fn give_back_row_key(&mut self, key: String) {
        self.row_key = key;
    }

    pub(in crate::app) fn draft_mut(&mut self, key: &str, value: &str) -> &mut EditDraft {
        self.draft_mut_matching(key, value, false)
    }

    /// [`Self::draft_mut`] for a value whose whitespace is part of it (string
    /// list text): a change settles only once the tag holds it exactly. With
    /// whitespace ignored, a trailing space typed at the end of the text read
    /// as the value the tag already held, and was taken away as it was typed.
    pub(in crate::app) fn draft_mut_exact(&mut self, key: &str, value: &str) -> &mut EditDraft {
        self.draft_mut_matching(key, value, true)
    }

    fn draft_mut_matching(&mut self, key: &str, value: &str, exact: bool) -> &mut EditDraft {
        let pass = self.pass;
        // Looked up before inserting, so a row drawn every frame doesn't
        // allocate its key every frame.
        if !self.entries.contains_key(key) {
            self.entries.insert(key.to_owned(), EditDraft::new(value));
        }
        let draft = self.entries.get_mut(key).expect("inserted above");
        draft.synchronize(value, exact);
        draft.drawn_pass = pass;
        draft
    }

    pub(in crate::app) fn take(&mut self, key: &str, value: &str) -> EditDraft {
        let mut draft = self
            .entries
            .remove(key)
            .unwrap_or_else(|| EditDraft::new(value));
        draft.synchronize(value, false);
        draft.drawn_pass = self.pass;
        draft
    }

    pub(in crate::app) fn put(&mut self, key: String, draft: EditDraft) {
        self.entries.insert(key, draft);
    }

    /// Take away the commit the draft at `key`'s row left behind, so nothing
    /// but the row itself commits its change: for a row whose own commit is
    /// more than the commit it leaves (the Materials card's shader box writes
    /// every slot naming the shader, its row only the first).
    pub(in crate::app) fn forget_commit(&mut self, key: &str) {
        if let Some(draft) = self.entries.get_mut(key) {
            draft.commit = None;
        }
    }

    pub(in crate::app) fn insert_clean(&mut self, key: String, value: String) {
        self.entries.insert(key, EditDraft::new(value));
    }

    /// The edits of every changed draft `which` names, by tag, as their rows
    /// would have committed them; each is then marked committed. A draft
    /// whose row left no way to commit it is left alone.
    pub(in crate::app) fn take_uncommitted(
        &mut self,
        which: DraftFlush,
    ) -> Vec<(String, Result<DeferredOps, String>)> {
        let mut commits: Vec<DraftCommit> = Vec::new();
        for draft in self.entries.values() {
            let Some(commit) = &draft.commit else {
                continue;
            };
            let due = draft.changed
                && match which {
                    DraftFlush::All => true,
                    DraftFlush::NotDrawnOn(pass) => draft.drawn_pass != pass,
                };
            if due && !commits.iter().any(|seen| Rc::ptr_eq(&seen.members, &commit.members)) {
                commits.push(commit.clone());
            }
        }
        let mut out = Vec::with_capacity(commits.len());
        for commit in commits {
            out.push((commit.tag_key.clone(), (commit.build)(self)));
            for key in commit.members.iter() {
                if let Some(draft) = self.entries.get_mut(key) {
                    draft.mark_committed();
                }
            }
        }
        out
    }

    /// What the changed rows of this tag would write now, without committing
    /// them. `None`: no changed row, or one of them does not parse. The number
    /// grows with each change of a text.
    pub(in crate::app) fn live(&self, tag_key: &str) -> Option<(u64, Arc<DeferredOps>)> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut changed: Vec<(&String, &DraftCommit)> = self
            .entries
            .iter()
            .filter(|(_, draft)| draft.changed)
            .filter_map(|(key, draft)| Some((key, draft.commit.as_ref()?)))
            .filter(|(_, commit)| commit.tag_key == tag_key)
            .collect();
        if changed.is_empty() {
            self.live.borrow_mut().remove(tag_key);
            return None;
        }
        // The table holds the rows in no order of its own.
        changed.sort_by(|a, b| a.0.cmp(b.0));
        let mut commits: Vec<&DraftCommit> = Vec::with_capacity(changed.len());
        for (_, commit) in changed {
            if !commits.iter().any(|seen| Rc::ptr_eq(&seen.members, &commit.members)) {
                commits.push(commit);
            }
        }
        let texts: Vec<(&str, &str)> = commits
            .iter()
            .flat_map(|commit| commit.members.iter())
            .map(|key| (key.as_str(), self.entries.get(key).map_or("", |draft| draft.text.as_str())))
            .collect();
        let mut live = self.live.borrow_mut();
        let same = live.get(tag_key).is_some_and(|built| {
            built.texts.iter().map(|(key, text)| (key.as_str(), text.as_str())).eq(texts.iter().copied())
        });
        if !same {
            let ops = commits
                .iter()
                .try_fold(DeferredOps::default(), |mut ops, commit| {
                    append_ops(&mut ops, (commit.build)(self)?);
                    Ok::<_, String>(ops)
                })
                .ok()
                .map(Arc::new);
            let built = LiveTexts {
                texts: texts.iter().map(|(key, text)| ((*key).to_owned(), (*text).to_owned())).collect(),
                number: NEXT.fetch_add(1, Ordering::Relaxed),
                ops,
            };
            live.insert(tag_key.to_owned(), built);
        }
        let built = live.get(tag_key)?;
        Some((built.number, built.ops.clone()?))
    }

    /// The tags [`Self::unsent`] may have something for: those with changed
    /// rows, and those whose rows the previews still draw. Empty at rest.
    pub(in crate::app) fn drafted_tags(&self) -> BTreeSet<String> {
        self.entries
            .values()
            .filter(|draft| draft.changed)
            .filter_map(|draft| Some(draft.commit.as_ref()?.tag_key.clone()))
            .chain(self.sent.keys().cloned())
            .collect()
    }

    /// What the previews still have to be told of `tag_key`'s changed rows:
    /// the session's number, and what the rows would write now or `None` to
    /// take it back. `None` while they were told exactly that last.
    ///
    /// `document` is the content the rows stand on, `None` once the tag is
    /// closed. The previews lay the rows over that content, so another edit
    /// of the tag has them told again although no text changed.
    pub(in crate::app) fn unsent(
        &mut self,
        tag_key: &str,
        document: Option<ContentStamp>,
    ) -> Option<(u64, Option<Arc<DeferredOps>>)> {
        let live = document.and_then(|document| Some((document, self.live(tag_key)?)));
        let Some((document, (number, ops))) = live else {
            return self.sent.remove(tag_key).map(|sent| (sent.session, None));
        };
        let session = match self.sent.get(tag_key) {
            Some(sent) if (sent.number, sent.document) == (number, document) => return None,
            Some(sent) => sent.session,
            None => next_draft_session(),
        };
        self.sent.insert(tag_key.to_owned(), SentTexts { session, number, document });
        Some((session, Some(ops)))
    }

    /// Keep what the window of `session` would write now over the tag at
    /// `tag_key`, for [`Self::unsent_windows`] to tell the previews of.
    pub(in crate::app) fn set_window(
        &mut self,
        session: u64,
        tag_key: String,
        opened_at: Option<LayoutStamp>,
        ops: Arc<DeferredOps>,
    ) {
        self.windows.insert(session, WindowDraft { tag_key, opened_at, ops: Some(ops), told: None });
    }

    /// The window of `session` would write nothing now: it shows what the tag
    /// holds, or it closed.
    pub(in crate::app) fn clear_window(&mut self, session: u64) {
        if let Some(window) = self.windows.get_mut(&session) {
            window.ops = None;
        }
    }

    /// The previews are being given `session`'s draft of `tag`, or with
    /// `None` it is taken back; the tag it lay over until now.
    pub(in crate::app) fn note_told(&mut self, session: u64, tag: Option<TagKey>) -> Option<TagKey> {
        match tag {
            Some(tag) => self.told.insert(session, tag),
            None => self.told.remove(&session),
        }
    }

    /// What the previews still have to be told of the windows: a changed
    /// draft, one whose tag was edited since, and the end of each window
    /// that shows nothing now or is not in `open` any more, however it closed.
    /// `document` gives an open tag's content by its key.
    pub(in crate::app) fn unsent_windows(
        &mut self,
        open: &[u64],
        document: impl Fn(&str) -> Option<ContentStamp>,
    ) -> Vec<UnsentDraft> {
        let mut unsent = Vec::new();
        self.windows.retain(|&session, window| {
            let now = document(&window.tag_key).filter(|_| window.ops.is_some() && open.contains(&session));
            if now.is_none() || window.told != now {
                unsent.push(UnsentDraft {
                    tag_key: window.tag_key.clone(),
                    session,
                    opened_at: window.opened_at,
                    ops: window.ops.clone().filter(|_| now.is_some()),
                });
            }
            window.told = now;
            now.is_some()
        });
        unsent
    }

    /// Drop every draft belonging to one tag. Drafts are keyed `tag|path`, so
    /// discarding a tag's edits has to take its half-typed values with it or
    /// they would be re-applied over the reloaded document.
    pub(in crate::app) fn forget_tag(&mut self, tag_key: &str) {
        let prefix = format!("{tag_key}|");
        self.entries.retain(|key, _| !key.starts_with(&prefix));
    }

    pub(in crate::app) fn has_changed_prefix(&self, prefix: &str) -> bool {
        self.has_changed_prefix_except(prefix, |_, _| false)
    }

    pub(in crate::app) fn has_changed_prefix_except(&self, prefix: &str, allowed: impl Fn(&str, &str) -> bool) -> bool {
        self.entries.iter().any(|(key, draft)| key.starts_with(prefix) && draft.changed && !allowed(key, &draft.text))
    }

    pub(in crate::app) fn accept_successful_edits(
        &mut self,
        tag_key: &str,
        outcomes: &[FieldEditOutcome],
    ) {
        for outcome in outcomes.iter().filter(|outcome| outcome.result.is_ok()) {
            let key = format!("{tag_key}|{}", outcome.path);
            let Some(draft) = self.entries.get_mut(&key) else {
                continue;
            };
            if draft.text.trim() == outcome.input.trim() {
                draft.set_clean(outcome.input.clone());
            }
        }
    }

    pub(in crate::app) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(in crate::app) fn retain(&mut self, mut keep: impl FnMut(&String, &mut EditDraft) -> bool) {
        self.entries.retain(|key, value| keep(key, value));
    }
}

/// A copied block element, held on the app so it can be pasted into a block of
/// the same shape in another open tag. `group_tag` + `block_path` gate which
/// blocks accept the paste (same group, same block); the library re-validates
/// element compatibility before inserting.
#[derive(Clone)]
pub(in crate::app) struct BlockClipboard {
    /// The game whose definitions laid the copied entries out. Two games can
    /// share a group, a block path and an element size while their fields (or
    /// their nested blocks' fields) differ, so a paste is refused across games.
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) block_path: String,
    /// Human label for the menu, e.g. "initial permutation".
    pub(in crate::app) label: String,
    /// On-disk byte size of one copied element — the engine's version-
    /// authoritative paste key (`raw_data / count`; e.g. H2 `bitmap_data`
    /// v1 = 116 vs latest = 140). `Some` for block copies; `None` for inline
    /// arrays, which aren't FieldSet-versioned and expose no size accessor.
    /// Gates paste so a different struct version can't be pasted (and corrupt
    /// the tag) until upgrade/downgrade exists.
    pub(in crate::app) element_size: Option<usize>,
    /// Preserve Copy Entire Block even when the collection contains one entry.
    pub(in crate::app) whole_block: bool,
    /// One entry (Copy Entry) or every entry (Copy Entire Block).
    /// Shared with every paste staged from it, which copies none of them.
    pub(in crate::app) elements: std::sync::Arc<[blam_tags::TagBlockElement]>,
    /// Which copy this is, from `BlockClipboard::next_id`: a later copy has
    /// a larger id, so a cut's marks know when it has been replaced.
    pub(in crate::app) id: u64,
}

impl BlockClipboard {
    /// Whether these entries can be pasted into the block (or array) at `path`
    /// in a tag of `group_tag` from `game`, whose elements are `element_size`
    /// bytes (`None` for an array, which has no struct version). The one rule
    /// the field tree's block and array headers and the Block Entry Table
    /// share: same group and block position, the same game, then the same
    /// struct version.
    pub(in crate::app) fn paste_gate(
        &self,
        game: Option<GameId>,
        group_tag: u32,
        path: &str,
        element_size: Option<usize>,
    ) -> crate::app::editor::fields::PasteGate {
        use crate::app::editor::fields::PasteGate;
        if self.group_tag != group_tag
            || !blam_tags::tag_files::tag_field_locator::strip_indices_eq(&self.block_path, path, true)
        {
            PasteGate::Empty
        } else if self.game != game {
            PasteGate::OtherGame
        } else if self.element_size != element_size {
            PasteGate::VersionMismatch
        } else {
            PasteGate::Ready { count: self.elements.len(), whole_block: self.whole_block }
        }
    }

    /// What a block copy puts on the system clipboard when its entries have
    /// no names to list: "3 'variants' entries". Some text has to be there,
    /// as in the Strings editor, or Ctrl+V never reaches the Block Entry
    /// Table.
    pub(in crate::app) fn summary_text(&self) -> String {
        let count = self.elements.len();
        format!("{count} '{}' {}", self.label, if count == 1 { "entry" } else { "entries" })
    }

    /// A fresh id for a new copy, larger than every earlier one.
    pub(in crate::app) fn next_id() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }
}

/// A pending destructive block op awaiting user confirmation. Lives on the
/// app (persists across frames) and is shown as a modal.
pub(in crate::app) struct BlockConfirm {
    /// Workspace whose pane raised this, stamped by that pane after the
    /// field render that created it — the field renderers are shared by
    /// every pane and have no kit of their own. `None` only inside that one
    /// render; the apply drops a confirm that somehow never got stamped.
    pub(in crate::app) kit: Option<KitId>,
    /// The tag's layout stamp when the confirm was raised, stamped with
    /// `kit`. The confirm isn't modal, and its element index names another
    /// element once the block changes shape, so the apply refuses it then.
    pub(in crate::app) opened_at: Option<crate::core::document::LayoutStamp>,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) path: String,
    pub(in crate::app) kind: BlockEdit,
    pub(in crate::app) message: String,
    /// Label for the confirm button (e.g. "Delete", "Replace").
    pub(in crate::app) confirm_label: String,
}

impl BlockConfirm {
    /// A confirm raised by a field render: not yet stamped with the pane's
    /// kit and layout, which the pane does once the render returns, as the
    /// field renderers are shared and have no kit of their own.
    pub(in crate::app) fn unstamped(
        tag_key: &str,
        path: &str,
        kind: BlockEdit,
        message: String,
        confirm_label: &str,
    ) -> Self {
        Self {
            kit: None,
            opened_at: None,
            tag_key: tag_key.to_owned(),
            path: path.to_owned(),
            kind,
            message,
            confirm_label: confirm_label.to_owned(),
        }
    }
}

/// A request to open a referenced tag in a new tab (from an "Open" button on
/// a tag-reference row). Resolved against the loose-folder tags root.
#[derive(Clone)]
pub(in crate::app) struct OpenTagRequest {
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) rel_path: String,
    /// When true, open the tag in a floating (torn-off) window instead of the
    /// docked tab rack. Set by Alt-clicking a reference's Open button.
    pub(in crate::app) float: bool,
}

/// Read-only tag catalog exposed to reference pickers for sources whose tags do
/// not exist as ordinary files. The group tree's indices address `entries`.
#[derive(Clone, Copy)]
pub(in crate::app) struct TagReferenceCatalog<'a> {
    pub(in crate::app) entries: &'a [TagEntry],
    /// The entries' revision (`RevisedEntries::revision`): what the picker's
    /// cached matches are keyed on.
    pub(in crate::app) revision: u64,
    pub(in crate::app) group_tree: &'a TagTree,
    pub(in crate::app) expert_mode: bool,
}

/// Cross-frame state for the Campaign Evolved tag-reference picker window.
pub(in crate::app) struct TagReferencePickerState {
    pub(in crate::app) tag_key: String,
    pub(in crate::app) field_path: String,
    pub(in crate::app) allowed_groups: Vec<u32>,
    pub(in crate::app) search: String,
    /// The tags `search` matched, kept until it or the catalog changes.
    pub(in crate::app) matches: TagReferencePickerMatches,
}

/// The picker's matching tags by group, and what they were found for: a
/// Campaign Evolved catalog holds tens of thousands of tags, too many to
/// check every frame.
#[derive(Default)]
pub(in crate::app) struct TagReferencePickerMatches {
    /// The query, groups, expert mode and catalog revision these are for.
    pub(in crate::app) key: Option<(String, Vec<u32>, bool, u64)>,
    /// Each group with matches: its label and its matching entries' indices.
    pub(in crate::app) groups: Vec<(String, Vec<usize>)>,
}

/// A request to (re)import a geometry tag via `tool` (from the Import button on
/// a render/collision/physics-model or animation-graph reference).
#[derive(Clone)]
pub(in crate::app) struct ToolImportRequest {
    /// `tool` verb: "render" / "collision" / "physics" /
    /// "model-animations-uncompressed".
    pub(in crate::app) verb: &'static str,
    /// Source directory argument, e.g. `objects\characters\masterchief`.
    pub(in crate::app) source_dir: String,
}

/// What the user clicked in a block header this frame.
#[derive(Default)]
pub(in crate::app) struct BlockHeaderActions {
    pub(in crate::app) add: bool,
    pub(in crate::app) insert: bool,
    pub(in crate::app) duplicate: bool,
    pub(in crate::app) delete: bool,
    pub(in crate::app) delete_all: bool,
    pub(in crate::app) new_selection: Option<usize>,
    pub(in crate::app) reorganize: bool,
    /// Right-click → "Copy element" on the selected element.
    pub(in crate::app) copy: bool,
    /// Right-click → "Copy entire block".
    pub(in crate::app) copy_block: bool,
    /// Right-click → "Copy block as TSV" (plaintext, Excel-friendly).
    pub(in crate::app) copy_block_tsv: bool,
    /// Right-click → "Paste TSV…" (open the import window for this block).
    pub(in crate::app) paste_tsv: bool,
    /// Right-click → "Paste" (insert clipboard element(s) after the selection).
    pub(in crate::app) paste: bool,
    /// Right-click → "Replace selected element" with the clipboard.
    pub(in crate::app) replace_element: bool,
    /// Right-click → "Replace entire block" with the clipboard.
    pub(in crate::app) replace_block: bool,
}

/// Emitted by a block header when the user picks "Paste TSV…" — the app hoists
/// it into `tsv_paste` and opens the import window.
pub(in crate::app) struct TsvPasteRequest {
    pub(in crate::app) block_path: String,
    pub(in crate::app) block_label: String,
    pub(in crate::app) element_count: usize,
}

pub(in crate::app) struct BlockTableRequest {
    pub(in crate::app) path: String,
    pub(in crate::app) label: String,
    pub(in crate::app) view_scope: String,
    pub(in crate::app) selected: usize,
}

#[derive(Clone)]
pub(in crate::app) struct BlockTableRow {
    pub(in crate::app) id: u64,
    pub(in crate::app) original_index: Option<usize>,
    pub(in crate::app) name_field: Option<String>,
    pub(in crate::app) name: String,
    pub(in crate::app) stored_name: String,
}

/// A private tag copy owns all staged data and reference changes. The live
/// document is untouched until the window's Confirm Changes action succeeds.
pub(in crate::app) struct BlockTableState {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) request: BlockTableRequest,
    pub(in crate::app) stamp: crate::core::document::ContentStamp,
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) definitions_root: Option<PathBuf>,
    pub(in crate::app) tag: TagFile,
    pub(in crate::app) baseline_bytes: Vec<u8>,
    pub(in crate::app) rows: Vec<BlockTableRow>,
    pub(in crate::app) next_id: u64,
    pub(in crate::app) status: Option<String>,
    pub(in crate::app) changed: bool,
    /// The selected rows, by row id, and the row a Shift-click ranges from.
    pub(in crate::app) selected: std::collections::BTreeSet<u64>,
    pub(in crate::app) anchor: Option<u64>,
    /// Rows just copied or cut, marked with dashed borders as in the Strings
    /// editor until the next change or Escape.
    pub(in crate::app) marked: Option<BlockTableMark>,
    /// The shortcuts act on the table: it, or its menu, was the last thing
    /// clicked.
    pub(in crate::app) keys_active: bool,
    /// Where the selection's right-click menu was last drawn, so a click in
    /// it counts as one in the table.
    pub(in crate::app) menu_rect: Option<egui::Rect>,
}

pub(in crate::app) struct BlockTableMark {
    /// Cut rows stay put until a paste in the table moves them.
    pub(in crate::app) cut: bool,
    pub(in crate::app) ids: std::collections::BTreeSet<u64>,
    /// The copy the marks belong to (`BlockClipboard::id`). A later copy
    /// replaces it, and the marks clear.
    pub(in crate::app) clip: u64,
}

/// The open TSV-import window: the user pastes tab-separated rows and applies
/// them to the target block's existing elements (per-cell, via `apply_field_edit`).
pub(in crate::app) struct TsvPasteState {
    /// Workspace this was raised from. The confirm applies against the active
    /// kit, and a modeless dialog outlives the frame that opened it, so the
    /// user can focus another game in between; resolving this first is what
    /// keeps the action on the workspace it was started in.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) tag_key: String,
    pub(in crate::app) block_path: String,
    pub(in crate::app) block_label: String,
    pub(in crate::app) element_count: usize,
    pub(in crate::app) text: String,
    pub(in crate::app) status: Option<String>,
    /// The tag's layout stamp when the dialog opened. `block_path` carries
    /// the parent elements' indices, which name other elements once the tag
    /// changes shape, so the paste is refused then. `None` checks nothing.
    pub(in crate::app) opened_at: Option<crate::core::document::LayoutStamp>,
}

/// The id of a field widget `salt` in the view `view_scope` of the tag
/// `tag_key`: what [`FieldEditContext::widget_id`] gives, for code that must
/// reach the same widget's state without a context (restoring a block's
/// selection after the Block Entry Table saves).
pub(in crate::app) fn field_widget_id(
    view_scope: &str,
    tag_key: &str,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Id {
    egui::Id::unique(("field_edit", view_scope, tag_key, salt))
}

/// What a pane's sound players read and ask of the audio layer: playback as
/// it stands (read once a pane), the language and Campaign Evolved media they
/// play from, and where their Play/Stop requests go. Only the players read it.
pub(in crate::app) struct SoundContext<'a> {
    /// Current playback volume (linear: 1.0 is as recorded, up to the audio
    /// layer's limit of 10), for the sound-player slider.
    pub(in crate::app) volume: f32,
    /// Playback speed (a multiple of the recorded rate), for its slider.
    pub(in crate::app) speed: f32,
    /// The sound this pane's tab has loaded (playing, paused or finished), for
    /// the transport; `None` while the loaded sound, if any, is another tab's.
    pub(in crate::app) playback: Option<super::audio::PlaybackView>,
    /// Whether sounds loop, for the transport's loop toggle.
    pub(in crate::app) looping: bool,
    /// This tab's preview of its selected clip, for the waveform before it
    /// plays.
    pub(in crate::app) preview: Option<super::audio::Preview>,
    /// Whether this pane is the focused tab, which is where the player's
    /// keyboard shortcuts act.
    pub(in crate::app) has_focus: bool,
    /// Set when the user clicks a Play/Stop control in the sound-player panel;
    /// the app drains it after rendering to drive FMOD bank playback.
    /// Each action is stamped with this pane's tab.
    pub(in crate::app) requests: super::audio::SoundRequests<'a>,
    /// Last sound-player status line (bank/resolve/playback result), for display.
    pub(in crate::app) status: Option<&'a Status>,
    /// Selected localized sound language (`None` = default), for the player's
    /// language selector + `data_<lang>\` extraction routing.
    pub(in crate::app) language: Option<&'a str>,
    /// Campaign Evolved only: the Wwise media this `sound` tag resolves to,
    /// already walked out through its package imports. `None` for every other
    /// game; `Some` but empty for a tag that binds to no event.
    pub(in crate::app) ce: Option<&'a crate::core::source::ce_audio::CeSoundBinding>,
    /// The Campaign Evolved source's containers and package index, by which a
    /// row finds and plays a sound it only refers to. `None` for every other
    /// game.
    pub(in crate::app) ce_sounds: Option<&'a CeSounds>,
    /// The Sound Player's About was pressed.
    pub(in crate::app) help_requested: bool,
}

impl<'a> SoundContext<'a> {
    /// Nothing loaded or playing, as recorded, at full speed, not looping,
    /// unfocused, in the default language, with no Campaign Evolved media;
    /// requests go to `requests`.
    pub(in crate::app) fn idle(requests: super::audio::SoundRequests<'a>) -> Self {
        Self {
            volume: 1.0,
            speed: 1.0,
            playback: None,
            looping: false,
            preview: None,
            has_focus: false,
            requests,
            status: None,
            language: None,
            ce: None,
            ce_sounds: None,
            help_requested: false,
        }
    }
}

/// Where a [`FieldEditContext`]'s rows put what they ask of the pane: popups
/// and windows to open, confirmations, imports and sound extractions. The
/// pane owns one per draw and acts on what it holds afterwards; a read-only
/// view's is dropped. A new request is a field here and nowhere else.
///
/// The deferred edit ops are not here: they go to the context's `ops`.
#[derive(Default)]
pub(in crate::app) struct EditOutputs {
    /// Set when a block action needs confirming first.
    pub(in crate::app) block_confirm: Option<BlockConfirm>,
    /// The movable Campaign Evolved reference-picker window, when a row opened
    /// it.
    pub(in crate::app) tag_reference_picker: Option<TagReferencePickerState>,
    /// Set when the user extracts sound audio to disk (per-perm or whole-tag);
    /// the app drains it to decode + write the files.
    pub(in crate::app) sound_extract_request: Option<crate::app::export::sound_extract::ExtractRequest>,
    /// Set when the user clicks "Import" on a geometry tag-reference row.
    pub(in crate::app) tool_import: Option<ToolImportRequest>,
    /// Set when the user clicks a color swatch on a value row; the caller hoists
    /// it into `self.color_popup` after rendering so the shared popup handler
    /// can show the picker and apply the edit.
    pub(in crate::app) color_request: Option<MaterialColorPopup>,
    /// Set when the user clicks a function row; the caller hoists it into
    /// `self.function_popup` after rendering so the shared popup handler can
    /// show the graph editor and apply function-data edits.
    pub(in crate::app) function_request: Option<FunctionPopup>,
    /// Set when the user picks "Update Entries from TSV…" on a block; the caller hoists it
    /// into `self.tsv_paste` to open the import window.
    pub(in crate::app) tsv_paste_request: Option<TsvPasteRequest>,
    /// Set when the user opens a block as a table.
    pub(in crate::app) block_table_request: Option<BlockTableRequest>,
    /// Set when the user clicks "Copy element"; the caller hoists it into
    /// `self.block_clipboard` after rendering.
    pub(in crate::app) block_clip_request: Option<BlockClipboard>,
    /// Set when the user clicks "Open" on a tag-reference row.
    pub(in crate::app) open_request: Option<OpenTagRequest>,
    /// The String Editor's About was pressed.
    pub(in crate::app) string_list_help_requested: bool,
    /// The AI Objectives page's About was pressed.
    pub(in crate::app) objectives_help_requested: bool,
    /// A string-list row copy or paste, which the pane turns into a command
    /// against its document after the draw.
    pub(in crate::app) string_row_request: Option<super::string_row_clipboard::RowRequest>,
    /// Edits the scenario tab built as whole actions, each applied after the
    /// pane's own ops (see [`LabelledStep`]).
    pub(in crate::app) labelled_steps: Vec<LabelledStep>,
    /// Tags the page needs open to write into (the scenario, and the resource
    /// tags holding its placements): read and held for it after the draw, as
    /// a Material Editor holds its shader.
    pub(in crate::app) hold_documents: Vec<TagKey>,
}

/// One undo step with one label over all its documents, applied after the
/// pane's own ops. A document is refused if its blocks changed shape since
/// its [`LayoutStamp`], and then none of them is changed.
pub(in crate::app) struct LabelledStep {
    pub(in crate::app) label: &'static str,
    pub(in crate::app) documents: Vec<(TagKey, LayoutStamp, DeferredOps)>,
    /// Ops for the pane's own document, made in the same step as the others
    /// (one Undo takes them all back) rather than with the pane's own ops.
    /// The pane adds them to `documents` with its tag's key and stamp.
    pub(in crate::app) own: DeferredOps,
}

/// What a [`FieldEditContext`]'s string-list editor reads and sets. The
/// pane fills it from preferences and reads the toggles back after the draw.
#[derive(Default)]
pub(in crate::app) struct StringListContext {
    /// Selection checkboxes shown (the editor's toggle, saved as a preference).
    pub(in crate::app) checkboxes: bool,
    /// Cells wrap their text (the editor's toggle, saved as a preference).
    pub(in crate::app) wrap_text: bool,
    /// Whether this pane is the focused tab, where the table's shortcuts act.
    pub(in crate::app) has_focus: bool,
    /// The document the table's rows are copied from and pasted into, to
    /// tell a cut in this tag from one in another. `None` outside a tag pane.
    pub(in crate::app) document: Option<super::string_row_clipboard::RowDocument>,
}

/// Which of a [`FieldEditContext`]'s rows show, which containers open, and
/// what the pane marks: Find's filter and scroll-bar marks, a reference
/// jump, a one-shot expand or collapse, the nesting preference, and the row
/// heights that let rows out of view be skipped.
pub(in crate::app) struct RowsView<'a> {
    /// Find's current visual filter action. While filtering, it keeps matching
    /// paths visible and their containers open; disabling the filter emits one
    /// restore-defaults pass.
    pub(in crate::app) filter: Option<&'a FieldFilterAction>,
    /// Active reference-jump navigation. When set for this tag, its target
    /// field's ancestor blocks are force-opened and the field is glowed.
    pub(in crate::app) nav: Option<&'a FieldNav>,
    /// One-shot "expand everything" / "collapse everything" for this tag,
    /// consumed by the pane that draws it. egui remembers each container's
    /// state, so a single frame of forcing is enough to make it stick.
    pub(in crate::app) expand_all: Option<bool>,
    /// How nested containers start out, from preferences.
    pub(in crate::app) nested_default: NestedDefault,
    /// The pane's row heights, for skipping rows out of view; `None` draws
    /// every row.
    pub(in crate::app) heights: Option<&'a mut RowHeights>,
    /// Find's matches, marked along the pane's scroll bar while its box
    /// holds text (not while it filters the fields).
    pub(in crate::app) find_marks: Option<FindScrollMarks<'a>>,
    /// Show and edit the task-area fields the definitions hide (Reach's
    /// `zone_set_block_struct` zone and area), as Sapien's objectives frame
    /// manages them. Set only by the objectives editor's task panel; Tag
    /// Fields follows the definitions (shown in expert mode).
    pub(in crate::app) reveal_task_areas: bool,
}

impl Default for RowsView<'_> {
    /// Every row shown and drawn, nothing forced open, nested containers as
    /// the schema has them, no marks.
    fn default() -> Self {
        Self {
            filter: None,
            nav: None,
            expand_all: None,
            nested_default: NestedDefault::default(),
            heights: None,
            find_marks: None,
            reveal_task_areas: false,
        }
    }
}

/// Per-frame capability bundle passed through schema-driven field rendering.
///
/// Renderers append deferred operations instead of mutating the borrowed tag.
/// Optional services deliberately make secondary/read-only views usable without
/// inventing source roots, definitions, or writable status.
pub(in crate::app) struct FieldEditContext<'a> {
    pub(in crate::app) view_scope: &'a str,
    /// The workspace whose tag this view edits, when it is one; a tag
    /// dragged from another workspace's browser is refused by references.
    pub(in crate::app) kit: Option<KitId>,
    pub(in crate::app) tag_key: &'a str,
    /// The open document's id and edit revision: a reload (a reimport, say)
    /// gives it a new id, an edit a new revision. Players keep what they
    /// built from the tag until this changes.
    pub(in crate::app) document_revision: (u64, u64),
    /// Group tag of the tag being rendered — gates block paste compatibility.
    pub(in crate::app) group_tag: u32,
    /// Root struct of the tag being rendered — used to resolve block-index
    /// fields whose target block is an ancestor (not a sibling). `None` in
    /// read-only/secondary contexts where ancestor resolution isn't needed.
    pub(in crate::app) root: Option<blam_tags::TagStruct<'a>>,
    pub(in crate::app) game: Option<GameId>,
    pub(in crate::app) definitions_root: Option<&'a Path>,
    pub(in crate::app) names: Option<&'a TagNameIndex>,
    pub(in crate::app) tags_root: Option<&'a Path>,
    /// The loaded kit's root, tags and data folders, for anything that writes
    /// into the kit's data folder (sound extraction). `None` outside a loose
    /// editing kit.
    pub(in crate::app) kit_layout: Option<&'a KitLayout>,
    /// Entries available to source-aware bitmap hover previews. Loose sources
    /// can also synthesize an entry from `tags_root` when their lazy browser
    /// tree has not visited the referenced folder yet.
    pub(in crate::app) bitmap_hover_entries: Option<&'a [TagEntry]>,
    /// Populated only for Campaign Evolved container sources. Loose editing
    /// kits continue to use `tags_root` and the native file picker.
    pub(in crate::app) tag_reference_catalog: Option<TagReferenceCatalog<'a>>,
    pub(in crate::app) status: Option<&'a mut Status>,
    pub(in crate::app) editable: bool,
    /// The kit's open tags, by reference: a row or a level that writes into
    /// another tag finds its open document here. `None` where there are none
    /// to look in.
    pub(in crate::app) open_tags: Option<&'a dyn OpenTagLookup>,
    /// The app's thumbnails: bitmap hovers, reference boxes and shader rows
    /// take their pictures here.
    pub(in crate::app) thumbnails: &'a Thumbnails,
    /// The page's reader, with the unsaved edits it shows. `None` for a view
    /// without a kit, which reads no other tag.
    pub(in crate::app) tags: Option<&'a TagKit>,
    /// The tag's writer can only patch values in place: its string_ids,
    /// references and block counts are fixed, even in expert mode.
    pub(in crate::app) structure_locked: bool,
    /// The definitions' block-index targets. `None` draws block-index fields
    /// as plain numbers: in a secondary view, or when they failed to load, in
    /// which case whoever built the context has also locked the structure.
    pub(in crate::app) index_targets: Option<Arc<blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTargets>>,
    /// Expert mode: fields the definitions mark read-only can be edited too.
    pub(in crate::app) expert_mode: bool,
    pub(in crate::app) show_block_sizes: bool,
    pub(in crate::app) hud_message_usage: super::hud_messages::HudMessageUsage,
    /// Shader pages draw the Classic grid, with Default and Override columns,
    /// rather than the Simplified one. The tabs over a shader page set it.
    pub(in crate::app) shader_grid_classic: bool,
    /// The AI Objectives task rows' density: the task table's View menu
    /// sets it, saved as a preference.
    pub(in crate::app) task_density: crate::app::prefs::TaskDensity,
    /// The task rows spaced apart rather than banded: the View menu's Rows.
    pub(in crate::app) task_rows_spaced: bool,
    /// Task rows show their priority numbers: the View menu's checkbox.
    pub(in crate::app) task_show_priority: bool,
    /// What a string-list editor reads and sets (see [`StringListContext`]).
    pub(in crate::app) string_list: StringListContext,
    pub(in crate::app) buffers: &'a mut EditDrafts,
    /// The edits the rows queue: field values, block and shader ops, model
    /// variants and string-list edits, applied once the pane has drawn.
    pub(in crate::app) ops: &'a mut DeferredOps,
    /// What the rows ask of the pane (see [`EditOutputs`]).
    pub(in crate::app) out: &'a mut EditOutputs,
    /// What the sound players read and ask of the audio layer.
    pub(in crate::app) sound: SoundContext<'a>,
    /// Documentation overlay (help/units + explanation blocks) for this tag's
    /// group, parsed from the JSON definition. Used to restore field tooltips
    /// and explanation rows that shipped tags strip from their layout.
    pub(in crate::app) docs: Option<&'a DefDocs>,
    /// The current block clipboard (read), for gating "Paste" in block menus.
    pub(in crate::app) block_clipboard: Option<&'a BlockClipboard>,
    /// Which rows show, open and are marked (see [`RowsView`]).
    pub(in crate::app) rows: RowsView<'a>,
    /// The tag being drawn, for string editors' menus: its entry, and the
    /// menus made for its fields. `None` outside a tag pane and in a view
    /// without a kit.
    pub(in crate::app) string_editor_tag: Option<super::fields::string_editors::EditedTag<'a>>,
    /// The definitions lookups the rows share, resolved once per context
    /// rather than once per row (see [`DefinitionLookups`]).
    pub(in crate::app) lookups: DefinitionLookups<'a>,
    /// What draws the shader a tag embeds (a particle's, a beam's) as a shader grid in
    /// place of its fields. `None` outside a tag pane, where those show as fields.
    pub(in crate::app) shaders: Option<EmbeddedShaders<'a>>,
}

/// What a tag pane's field rows measured when last drawn, so the rows outside
/// the view can be skipped: one of these per pane and tag.
///
/// The editor used to lay out every row of the tag on every frame, though
/// all but a screenful are off screen; a Reach scenario spent several
/// milliseconds a frame that way. A row whose last height puts it wholly
/// above or below the view now stands in as empty space of that height. A
/// block is one row of its parent, so a block wholly off screen is skipped
/// with everything in it, while one partly in view is drawn and skips its
/// own rows the same way.
#[derive(Default)]
pub(in crate::app) struct RowHeights {
    /// What the heights were measured under: the tag's layout, the pane's
    /// width, the UI scale, expert mode and whether Find was filtering. Any
    /// change can move rows, so it starts the measuring over.
    measured_under: Option<RowHeightsBasis>,
    rows: HashMap<String, RowSpot>,
    /// Whether rows may be skipped on this pass.
    cull: bool,
    /// Whether a row drawn on the pass before is drawn again whatever its
    /// place: set while one of the pane's widgets holds focus (see
    /// [`Self::keep_drawn_rows`]).
    keep_drawn: bool,
    /// Counts passes, to tell rows visited this pass from older ones.
    pass: u64,
    /// Where the pane's content starts on screen this pass, once its scroll
    /// area says (see [`Self::set_origin`]).
    origin: Option<f32>,
    /// The rows being drawn around the current one, outermost first: each
    /// one's path, top on screen, and whether it was drawn the pass before.
    enclosing: Vec<(String, f32, bool)>,
    /// Path buffers of rows already closed, reused by [`Self::enter`]: it runs
    /// for every drawn row every frame, and copying each path into a fresh
    /// `String` was one allocation per row.
    spare_paths: Vec<String>,
    /// Changes whenever a row moves, grows, shrinks, appears or goes, so
    /// what is worked out from the rows' places can be kept until it does.
    revision: u64,
    /// Find's scroll bar marks, and what they were worked out for.
    marks: Option<(FindMarksKey, Vec<(f32, f32)>)>,
}

/// A row as last visited: drawn, or stood in for while out of view.
struct RowSpot {
    height: f32,
    trailing_gap: f32,
    /// The row it was drawn inside, if any, and its top below that row's
    /// top (or below the content's top, outside any row). Rows keep their
    /// place within a row skipped whole, so the places add up.
    parent: Option<String>,
    top: f32,
    /// The pass it was last visited, and the last it was drawn (so the rows
    /// inside it were visited too).
    visited: u64,
    drawn: u64,
}

/// Where a row shows below the content's top, and how tall it is.
type RowPlace = Option<(f32, f32)>;

#[derive(Clone, Copy, PartialEq)]
struct FindMarksKey {
    revision: u64,
    /// The matches' generation: it changes whenever they may have, and a new
    /// list never takes an old one's.
    generation: u64,
    content_height: f32,
    track_height: f32,
}

/// What a tag pane marks along its scroll bar for Find: the matches, and
/// the one Find is on.
#[derive(Clone, Copy)]
pub(in crate::app) struct FindScrollMarks<'a> {
    pub(in crate::app) occurrences: &'a [crate::app::search::FindOccurrence],
    /// [`crate::app::search::FindHits::generation`] of `occurrences`: what the
    /// marks' cache is keyed on.
    pub(in crate::app) generation: u64,
    pub(in crate::app) active: Option<usize>,
}

/// See [`RowHeights::measured_under`].
#[derive(Clone, Copy, PartialEq)]
pub(in crate::app) struct RowHeightsBasis {
    pub(in crate::app) layout: crate::core::document::LayoutStamp,
    pub(in crate::app) width: f32,
    pub(in crate::app) pixels_per_point: f32,
    pub(in crate::app) expert_mode: bool,
    pub(in crate::app) filtering: bool,
    /// Which Find filter is applied (its address while it lives), 0 for
    /// none: a new query shows other rows, so the heights start over.
    pub(in crate::app) filter: usize,
}

#[cfg(test)]
thread_local! {
    /// Field rows actually built, for tests: egui already skips painting text
    /// that is off screen, so what is painted can't show what was laid out.
    pub(in crate::app) static FIELD_ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Draw every row, for tests comparing what culling shows against
    /// what drawing everything shows.
    pub(in crate::app) static ROW_CULLING_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The shortest a Find mark on the scroll bar is drawn, in points.
const FIND_MARK_MIN_HEIGHT: f32 = 2.0;

impl RowHeights {
    /// Start a pass: forget the heights if they were measured under anything
    /// else, and say whether rows may be skipped.
    pub(in crate::app) fn begin(&mut self, basis: RowHeightsBasis, cull: bool) {
        if self.measured_under != Some(basis) {
            self.rows.clear();
            self.measured_under = Some(basis);
            self.revision += 1;
        }
        self.cull = cull;
        self.keep_drawn = false;
        self.pass += 1;
        self.origin = None;
        self.spare_paths.extend(self.enclosing.drain(..).map(|(path, _, _)| path));
        #[cfg(test)]
        if ROW_CULLING_OFF.with(std::cell::Cell::get) {
            self.cull = false;
        }
    }

    /// For this pass, draw again every row drawn on the pass before, while
    /// still skipping the rows out of view that were skipped then.
    ///
    /// For a pane whose field or popup holds focus: the row holding it was
    /// drawn when the focus began and so stays drawn however far it is
    /// scrolled, and the edit survives, as when every row was drawn. Drawing
    /// every row for it drew a whole weapon tag under the HUD message picker
    /// (16,000 allocations a frame), though only a screenful shows.
    pub(in crate::app) fn keep_drawn_rows(&mut self) {
        self.keep_drawn = true;
    }

    /// Where the pane's scrolled content starts on screen this pass: row
    /// places are kept below it, so they hold however far it is scrolled.
    pub(in crate::app) fn set_origin(&mut self, top: f32) {
        self.origin = Some(top);
    }

    /// The height to stand in for the row at `path` when it is wholly outside
    /// what `ui` shows, or `None` to draw it. A row stood in for is visited
    /// all the same, keeping its place.
    pub(in crate::app) fn skip(&mut self, ui: &Ui, path: &str) -> Option<(f32, f32)> {
        if !self.cull {
            return None;
        }
        let spot = self.rows.get(path)?;
        if self.keep_drawn && spot.drawn + 1 >= self.pass {
            return None;
        }
        let (height, trailing_gap) = (spot.height, spot.trailing_gap);
        // A row that took no more than the spacing after it drew nothing
        // worth skipping, and can't be stood in for by an allocation.
        if height < ui.spacing().item_spacing.y {
            return None;
        }
        let top = ui.cursor().min.y;
        let view = ui.clip_rect();
        if top + height < view.top() || top > view.bottom() {
            self.visit(path, top, height, trailing_gap, false);
            return Some((height, trailing_gap));
        }
        None
    }

    /// The row at `path`, starting at `top` on screen, is about to be drawn:
    /// the rows drawn inside it, until [`Self::record`], are its own.
    pub(in crate::app) fn enter(&mut self, path: &str, top: f32) {
        let drawn_before = self.rows.get(path).is_some_and(|spot| spot.drawn + 1 == self.pass);
        let mut owned = self.spare_paths.pop().unwrap_or_default();
        owned.clear();
        owned.push_str(path);
        self.enclosing.push((owned, top, drawn_before));
    }

    /// Record the height the row at `path` took when drawn, closing what
    /// [`Self::enter`] opened.
    pub(in crate::app) fn record(&mut self, path: &str, height: f32, trailing_gap: f32) {
        let top = match self.enclosing.pop() {
            Some((entered, top, _)) if entered == path => {
                self.spare_paths.push(entered);
                Some(top)
            }
            Some(other) => {
                self.enclosing.push(other);
                None
            }
            None => None,
        };
        match top {
            Some(top) => self.visit(path, top, height, trailing_gap, true),
            // Drawn without `enter`: its height only.
            None => match self.rows.get_mut(path) {
                Some(spot) => {
                    spot.height = height;
                    spot.trailing_gap = trailing_gap;
                }
                None => {
                    self.rows.insert(path.to_owned(), RowSpot {
                        height,
                        trailing_gap,
                        parent: None,
                        top: 0.0,
                        visited: 0,
                        drawn: 0,
                    });
                }
            },
        }
    }

    fn visit(&mut self, path: &str, top: f32, height: f32, trailing_gap: f32, drawn: bool) {
        let (parent, parent_top, parent_drawn_before) = match self.enclosing.last() {
            Some((parent, parent_top, drawn_before)) => (Some(parent.as_str()), *parent_top, *drawn_before),
            None => (None, self.origin.unwrap_or(0.0), true),
        };
        let top = top - parent_top;
        let pass = self.pass;
        let moved = |spot: &RowSpot| {
            (spot.top - top).abs() > 0.25
                || (spot.height - height).abs() > 0.25
                || spot.parent.as_deref() != parent
                // Back after a pass away while the row around it was drawn:
                // a block element switched to, say.
                || (parent_drawn_before && spot.visited + 1 < pass)
        };
        match self.rows.get_mut(path) {
            Some(spot) => {
                if moved(spot) {
                    self.revision += 1;
                    if spot.parent.as_deref() != parent {
                        spot.parent = parent.map(str::to_owned);
                    }
                }
                spot.top = top;
                spot.height = height;
                spot.trailing_gap = trailing_gap;
                spot.visited = pass;
                if drawn {
                    spot.drawn = pass;
                }
            }
            None => {
                self.revision += 1;
                self.rows.insert(path.to_owned(), RowSpot {
                    height,
                    trailing_gap,
                    parent: parent.map(str::to_owned),
                    top,
                    visited: pass,
                    drawn: if drawn { pass } else { 0 },
                });
            }
        }
    }

    /// Where the field at `path` shows below the content's top, and how tall
    /// its row is: the nearest row holding it that is shown, such as the
    /// closed block it is in.
    pub(in crate::app) fn locate(&self, path: &str) -> Option<(f32, f32)> {
        self.locate_row(path).map(|(_, top, height)| (top, height))
    }

    /// [`Self::locate`], with how long the path of the row found is.
    fn locate_row(&self, path: &str) -> Option<(usize, f32, f32)> {
        let mut candidate = path;
        loop {
            if let Some(spot) = self.rows.get(candidate)
                && let Some(top) = self.shown_top(spot)
            {
                return Some((candidate.len(), top, spot.height));
            }
            candidate = &candidate[..candidate.rfind(['/', '['])?];
        }
    }

    /// `spot`'s top below the content's top, if it is shown: visited with
    /// the row around it last drawn, and that row shown too.
    fn shown_top<'s>(&'s self, mut spot: &'s RowSpot) -> Option<f32> {
        let mut top = spot.top;
        loop {
            let Some(parent) = &spot.parent else {
                return (spot.visited == self.pass && self.origin.is_some()).then_some(top);
            };
            let parent = self.rows.get(parent)?;
            if spot.visited < parent.drawn {
                return None;
            }
            top += parent.top;
            spot = parent;
        }
    }

    /// Find's marks along a scroll bar `track_height` tall over content
    /// `content_height` tall: where each of `tag_key`'s matches shows,
    /// as spans from the bar's top, each at least a couple of points tall,
    /// overlapping ones merged. Kept until the rows or the matches change.
    pub(in crate::app) fn find_marks(
        &mut self,
        occurrences: &[crate::app::search::FindOccurrence],
        generation: u64,
        tag_key: &str,
        content_height: f32,
        track_height: f32,
    ) -> &[(f32, f32)] {
        // Keyed on the matches' generation: hashing every match to build the
        // key cost a pass over all of them each frame, for every pane -- with
        // an uncapped list, millions -- only to learn nothing had changed.
        let key = FindMarksKey { revision: self.revision, generation, content_height, track_height };
        if self.marks.as_ref().is_none_or(|(known, _)| *known != key) {
            let mut spans = Vec::new();
            let mut last_path: Option<&str> = None;
            // Matches come in the tag's order, so neighbours mostly share a
            // container: where it shows, and whether its rows can show (it
            // is open, or it is a block's element and the block is), so a
            // match in a closed block needs no look of its own.
            let mut last_container: Option<(&str, RowPlace, bool)> = None;
            for hit in occurrences.iter().filter(|hit| hit.tag_key == tag_key) {
                let path = hit.field_path.as_str();
                // A field's matches are consecutive: one mark each.
                if last_path == Some(path) {
                    continue;
                }
                last_path = Some(path);
                let container = &path[..path.rfind(['/', '[']).unwrap_or(0)];
                let (container_found, rows_show) = match last_container {
                    Some((known, found, rows_show)) if known == container => (found, rows_show),
                    _ => {
                        let element_of = container.strip_suffix(']').and_then(|block| Some(&block[..block.rfind('[')?]));
                        let (found, rows_show) = match self.locate_row(container) {
                            Some((len, top, height)) => (
                                Some((top, height)),
                                len == container.len() || element_of.is_some_and(|block| len == block.len()),
                            ),
                            None => (None, true),
                        };
                        last_container = Some((container, found, rows_show));
                        (found, rows_show)
                    }
                };
                let own = rows_show
                    .then(|| self.rows.get(path).and_then(|spot| Some((self.shown_top(spot)?, spot.height))))
                    .flatten();
                let found = own.or(container_found);
                if let Some((top, height)) = found {
                    spans.push(find_mark_span(top, height, content_height, track_height));
                }
            }
            self.marks = Some((key, merge_find_marks(spans)));
        }
        self.marks.as_ref().map_or(&[], |(_, marks)| marks)
    }
}

/// Find's marks in order down the bar, overlapping ones merged.
pub(in crate::app) fn merge_find_marks(mut spans: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// A row `height` tall at `top` in content `content_height` tall, as a span
/// of a scroll bar `track_height` tall: its share of the bar, at least
/// [`FIND_MARK_MIN_HEIGHT`] and kept on the bar.
pub(in crate::app) fn find_mark_span(top: f32, height: f32, content_height: f32, track_height: f32) -> (f32, f32) {
    let scale = track_height / content_height.max(1.0);
    let (mut start, mut end) = (top * scale, (top + height) * scale);
    if end - start < FIND_MARK_MIN_HEIGHT {
        let middle = (start + end) * 0.5;
        start = middle - FIND_MARK_MIN_HEIGHT * 0.5;
        end = middle + FIND_MARK_MIN_HEIGHT * 0.5;
    }
    let shift = (-start).max(0.0) - (end - track_height).max(0.0);
    (start + shift, end + shift)
}

/// Owned storage for every request and op a [`FieldEditContext`] can raise,
/// for a context whose caller discards them: a read-only view that must
/// still hand the renderer somewhere to write.
#[derive(Default)]
pub(in crate::app) struct EditSinks {
    buffers: EditDrafts,
    ops: DeferredOps,
    out: EditOutputs,
    sound_play_request: std::collections::VecDeque<super::audio::SoundRequest>,
}

impl<'a> FieldEditContext<'a> {
    /// A context that edits nothing: `editable` off, every optional input
    /// absent, and every request written into `sinks`, which the caller drops.
    /// Callers set what their view does have (a root, names, a filter) on the
    /// result; one that sets `tags` sets the app's `thumbnails` with them.
    pub(in crate::app) fn read_only(
        sinks: &'a mut EditSinks,
        view_scope: &'a str,
        tag_key: &'a str,
    ) -> Self {
        // Without a kit's reader nothing can be asked of it.
        static NO_THUMBNAILS: std::sync::LazyLock<Thumbnails> =
            std::sync::LazyLock::new(|| Thumbnails::new(&egui::Context::default()));
        Self {
            view_scope,
            kit: None,
            tag_key,
            group_tag: 0,
            root: None,
            game: None,
            definitions_root: None,
            names: None,
            tags_root: None,
            kit_layout: None,
            bitmap_hover_entries: None,
            tag_reference_catalog: None,
            status: None,
            editable: false,
            open_tags: None,
            thumbnails: &NO_THUMBNAILS,
            tags: None,
            structure_locked: false,
            index_targets: Some(Arc::new(Default::default())),
            expert_mode: false,
            show_block_sizes: false,
            hud_message_usage: Default::default(),
            shader_grid_classic: false,
            task_density: Default::default(),
            task_rows_spaced: true,
            task_show_priority: true,
            string_list: StringListContext::default(),
            document_revision: (0, 0),
            buffers: &mut sinks.buffers,
            ops: &mut sinks.ops,
            out: &mut sinks.out,
            sound: SoundContext::idle(super::audio::SoundRequests::new(&mut sinks.sound_play_request, None)),
            docs: None,
            block_clipboard: None,
            rows: RowsView::default(),
            string_editor_tag: None,
            lookups: DefinitionLookups::default(),
            shaders: None,
        }
    }
}

/// The game's group hierarchy, block-element label rules and string editors, as a
/// [`FieldEditContext`]'s rows ask for them: resolved on first use for the
/// context's definitions folder and game, and reused by every later row while
/// those stay the same. Each lookup behind them takes a global lock and hashes
/// the folder's path; a tag page asked once per reference row and once per
/// block header, every frame (the audit's WP05a-04). String editors too, once
/// per string-id row.
#[derive(Default)]
pub(in crate::app) struct DefinitionLookups<'a> {
    hierarchy: std::cell::RefCell<Option<(DefinitionsKey<'a>, std::sync::Arc<TagGroupTable>)>>,
    element_labels: std::cell::RefCell<
        Option<(DefinitionsKey<'a>, Option<std::sync::Arc<blam_tags::element_label::ElementLabels>>)>,
    >,
    string_editors: std::cell::RefCell<
        Option<(DefinitionsKey<'a>, Option<std::sync::Arc<blam_tags::string_editor::StringEditors>>)>,
    >,
}

/// What a [`DefinitionLookups`] entry was resolved for.
type DefinitionsKey<'a> = (Option<&'a Path>, Option<GameId>);

impl<'a> FieldEditContext<'a> {
    /// The game's group hierarchy (see [`crate::core::group_hierarchy::group_hierarchy`]),
    /// resolved once for this context's definitions folder and game.
    pub(in crate::app) fn group_hierarchy(&self) -> std::sync::Arc<TagGroupTable> {
        let key = (self.definitions_root, self.game);
        let mut cached = self.lookups.hierarchy.borrow_mut();
        match &*cached {
            Some((at, hierarchy)) if *at == key => hierarchy.clone(),
            _ => {
                let hierarchy = crate::core::group_hierarchy::group_hierarchy(key.0, key.1);
                *cached = Some((key, hierarchy.clone()));
                hierarchy
            }
        }
    }

    /// The game's block-element label rules (see
    /// [`super::fields::element_labels`]), resolved once for this context's
    /// definitions folder and game.
    pub(in crate::app) fn element_labels(
        &self,
    ) -> Option<std::sync::Arc<blam_tags::element_label::ElementLabels>> {
        let key = (self.definitions_root, self.game);
        let mut cached = self.lookups.element_labels.borrow_mut();
        match &*cached {
            Some((at, labels)) if *at == key => labels.clone(),
            _ => {
                let labels = super::fields::element_labels(key.0, key.1);
                *cached = Some((key, labels.clone()));
                labels
            }
        }
    }

    /// The game's string editors (see
    /// [`super::fields::string_editors::string_editors`]), resolved once for
    /// this context's definitions folder and game.
    pub(in crate::app) fn string_editors(
        &self,
    ) -> Option<std::sync::Arc<blam_tags::string_editor::StringEditors>> {
        let key = (self.definitions_root, self.game);
        let mut cached = self.lookups.string_editors.borrow_mut();
        match &*cached {
            Some((at, editors)) if *at == key => editors.clone(),
            _ => {
                let editors = super::fields::string_editors::string_editors(key.0, key.1);
                *cached = Some((key, editors.clone()));
                editors
            }
        }
    }

    /// The kit's group names, or none (an empty index) for a context that was
    /// given none: the one source every field row reads them from.
    pub(in crate::app) fn names(&self) -> &'a TagNameIndex {
        static NO_NAMES: std::sync::LazyLock<TagNameIndex> = std::sync::LazyLock::new(TagNameIndex::default);
        self.names.unwrap_or(&NO_NAMES)
    }
}

/// Add `ops` to `into`, after what it holds. The block-index targets are not
/// taken: whoever applies the edits loads them.
fn append_ops(into: &mut DeferredOps, ops: DeferredOps) {
    let DeferredOps {
        pending,
        block_ops,
        shader_ops,
        shader_param_ops,
        h2_shader_param_ops,
        model_variant_ops,
        function_data_ops,
        string_list_ops,
        objective_ops,
        index_targets: _,
    } = ops;
    into.pending.extend(pending);
    into.block_ops.extend(block_ops);
    into.shader_ops.extend(shader_ops);
    into.shader_param_ops.extend(shader_param_ops);
    into.h2_shader_param_ops.extend(h2_shader_param_ops);
    into.model_variant_ops.extend(model_variant_ops);
    into.function_data_ops.extend(function_data_ops);
    into.string_list_ops.extend(string_list_ops);
    into.objective_ops.extend(objective_ops);
}

impl FieldEditContext<'_> {
    /// Whether `meta`'s field can be changed here: the tag must be editable,
    /// and a field the definitions mark read-only needs expert mode.
    pub(in crate::app) fn can_edit(&self, meta: &FieldDisplayMeta) -> bool {
        self.editable && (!meta.read_only || self.expert_mode)
    }

    /// Queue `ops`, as a row's own commit does: the same ops a
    /// [`DraftCommit`] builds when the row cannot commit itself.
    pub(in crate::app) fn push_ops(&mut self, ops: DeferredOps) {
        // Function-data writes come only from the function popup, never from
        // a text row.
        debug_assert!(ops.function_data_ops.is_empty());
        append_ops(self.ops, ops);
    }

    /// The key a field's text buffers and drafts are kept under: this tag's
    /// key and the field's path.
    pub(in crate::app) fn buffer_key(&self, path: &str) -> String {
        format!("{}|{path}", self.tag_key)
    }

    pub(in crate::app) fn widget_id(
        &self,
        salt: impl std::hash::Hash + std::fmt::Debug,
    ) -> egui::Id {
        field_widget_id(self.view_scope, self.tag_key, salt)
    }

    /// The starting open state for a container whose schema-derived default is
    /// `schema_default`, after the preference is applied.
    ///
    /// This adjusts the *default* rather than forcing the state each frame, so
    /// a container the user has since opened or closed by hand keeps whatever
    /// they chose — egui only consults a default when it has nothing stored.
    pub(in crate::app) fn default_open(&self, schema_default: bool) -> bool {
        self.rows.nested_default.applies_to(schema_default)
    }

    /// Decide the forced open-state for a collapsible node at `node_path`,
    /// whose normal default is `default_open`. `None` means "leave the node's
    /// stored state alone" (no filter applied this frame); `Some(open)` forces
    /// it this frame.
    pub(in crate::app) fn resolve_open(&self, node_path: &str, default_open: bool) -> Option<bool> {
        // An explicit expand/collapse-all wins over everything: it is a direct
        // instruction about this whole tag, issued this frame. Every container
        // type -- groups, structs, blocks, arrays -- resolves its open state
        // here, so this one line reaches all of them.
        if self.rows.expand_all.is_some() {
            return self.rows.expand_all;
        }
        // A reference-jump forces every ancestor of its target field open so the
        // field can be scrolled into view. Takes precedence over the search filter.
        if let Some(nav) = self.rows.nav
            && nav.tag_key == self.tag_key
                && path_is_ancestor(node_path, &nav.field_path)
            {
                return Some(true);
            }
        match self.rows.filter? {
            // Query cleared: snap every node back to its normal default.
            FieldFilterAction::RestoreDefaults => Some(default_open),
            FieldFilterAction::Apply(filter) => {
                let canon = strip_node_indices(node_path);
                // Every rendered container is on a match path (others are hidden
                // by `field_visible`), so expand it to reveal the match in
                // context. The implicit root group has no path — always open.
                if canon.is_empty() || filter.visible_paths.contains(&*canon) {
                    Some(true)
                } else {
                    Some(false)
                }
            }
        }
    }

    /// The open state to force on a section of fields this frame, the way
    /// [`Self::resolve_open`] does for containers. A section has no field
    /// path of its own, so it goes by the `field_paths` it holds: open while
    /// Find filters (its matches are inside), and when a jump lands in it.
    pub(in crate::app) fn section_open(&self, field_paths: &[String], default_open: bool) -> Option<bool> {
        if self.rows.expand_all.is_some() {
            return self.rows.expand_all;
        }
        if let Some(nav) = self.rows.nav
            && nav.tag_key == self.tag_key
            && field_paths.iter().any(|path| path_is_ancestor(path, &nav.field_path)) {
                return Some(true);
            }
        match self.rows.filter? {
            FieldFilterAction::RestoreDefaults => Some(default_open),
            FieldFilterAction::Apply(_) => Some(true),
        }
    }

    /// Whether a Find filter is applied this frame — i.e. the editor
    /// is hiding non-matches. Used to also suppress injected section/explanation
    /// rows so no orphan headers remain.
    pub(in crate::app) fn is_active_filter(&self) -> bool {
        matches!(self.rows.filter, Some(FieldFilterAction::Apply(_)))
    }

    /// Whether `path`'s field should render at all. While a query is active only
    /// matches, their ancestor containers, and name-matched containers' contents
    /// are shown; everything else is hidden. Always visible with no query.
    pub(in crate::app) fn field_visible(&self, path: &str) -> bool {
        match self.rows.filter {
            Some(FieldFilterAction::Apply(filter)) => {
                filter.visible_paths.contains(&*strip_node_indices(path))
            }
            _ => true,
        }
    }

    /// Whether the exact `indexed_path` field is the live reference-jump target
    /// and still within its glow window — used to pulse the landed-on field.
    pub(in crate::app) fn field_nav_glow(&self, indexed_path: &str, now: f64) -> bool {
        self.rows.nav.is_some_and(|nav| {
            nav.tag_key == self.tag_key && nav.field_path == indexed_path && now < nav.glow_until
        })
    }
}

/// A field path's segments with their `#N` ordinals and `[N]` subscripts cut
/// off, as [`strip_node_indices`] leaves them, without building the string.
fn canon_segments(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').map(|segment| segment.find(['#', '[']).map_or(segment, |end| &segment[..end]))
}

/// Whether `ancestor` is `target` itself or an ancestor of it once both are
/// index-stripped (see [`strip_node_indices`]), compared segment-wise so
/// `"custom references"` is an ancestor of `"custom references/sounds"` but
/// not of `"custom references extra"`. An ancestor that strips to nothing is
/// the root, which holds everything. Takes the paths as drawn: nothing is
/// allocated, since containers ask once each a frame while a jump is live.
fn path_is_ancestor(ancestor: &str, target: &str) -> bool {
    if !ancestor.contains('/') && canon_segments(ancestor).next() == Some("") {
        return true;
    }
    let mut target = canon_segments(target);
    canon_segments(ancestor).all(|segment| target.next() == Some(segment))
}

/// What Find filtering should do to the editor's collapse state this frame.
pub(in crate::app) enum FieldFilterAction {
    /// Hide everything except matches and their ancestor containers; expand the
    /// containers that remain.
    Apply(std::sync::Arc<FieldFilter>),
    /// Re-expand every node to its normal default (query was cleared).
    RestoreDefaults,
}

/// The Find filter a pane last applied, with the inputs it was built from.
/// Rebuilding it walks every element of the tag, so it is reused until the
/// query, its options or the document change.
pub(in crate::app) struct AppliedFindFilter {
    pub(in crate::app) signature: String,
    pub(in crate::app) filter: std::sync::Arc<FieldFilter>,
    pub(in crate::app) captured_cells: Option<std::sync::Arc<crate::app::search::FindMatchingCells>>,
    /// The scopes of the panes that drew the tag filtered and have not yet
    /// restored their defaults since. Each pane forces its containers under
    /// its own scope, so each restores once, on its own next unfiltered
    /// draw, whichever frame that is.
    pub(in crate::app) panes: std::collections::HashSet<String>,
}

/// An Expand All or Collapse All asked from a tag tab's menu, for the one
/// pane that tab shows: the same tag in another tile, or drawn inside a
/// model's Material Editor, keeps its own collapse state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct PendingExpand {
    /// `true` to expand everything, `false` to collapse it.
    pub(in crate::app) open: bool,
    /// The scope of the pane that asked (see `tag_pane_scope`).
    pub(in crate::app) pane: String,
}

/// Which collapsible nodes a Find query wants open. Paths are the
/// canonical field paths with element indices (`[3]`) stripped, so they're
/// independent of which block element happens to be selected.
#[derive(Clone, Default)]
pub(in crate::app) struct FieldFilter {
    /// Canonical paths of every field that should render while searching:
    /// matches, their ancestor containers, and the contents of name-matched
    /// containers. Fields absent from this set are hidden.
    pub(in crate::app) visible_paths: std::collections::HashSet<String>,
}

/// `Default` is a bare row: no label, unit, range, help or allowed groups, editable,
/// not advanced, no slider.
#[derive(Clone, Default)]
pub(in crate::app) struct FieldDisplayMeta {
    pub(in crate::app) label: std::sync::Arc<str>,
    /// Shared with the [`crate::app::help::DefEntry`] the row was filled from, not copied
    /// from it: every one of these four is a definition string that used to be cloned per
    /// visible row per frame -- four allocations that were thrown away again on the next
    /// frame, on a tag with a hundred fields, sixty times a second (the audit's WP05a-01).
    pub(in crate::app) unit: Option<std::sync::Arc<str>>,
    /// A `[min,max]` range/bounds hint (shown after the unit/type), e.g.
    /// `[0,+inf]`. Parsed out of the unit slot or the bare name.
    pub(in crate::app) range: Option<std::sync::Arc<str>>,
    pub(in crate::app) help: Option<std::sync::Arc<str>>,
    /// Tag groups declared by the JSON definition for tag_reference fields.
    /// The runtime blam-tags layout keeps only reference flags, so Baboon
    /// carries this through the docs overlay for display-only affordances.
    pub(in crate::app) tag_reference_allowed: std::sync::Arc<[u32]>,
    pub(in crate::app) read_only: bool,
    pub(in crate::app) advanced: bool,
    /// The range a slider edits the value over: a `sled` field's from its
    /// definition, a `real_slider`'s from the `[min...max]` in its name.
    pub(in crate::app) slider: Option<SliderRange>,
}

/// The range a slider row covers. Values outside it can still be typed;
/// the editors only recommend it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct SliderRange {
    pub(in crate::app) min: f32,
    pub(in crate::app) max: f32,
    /// What a drag snaps to; `None` when the definition gives none.
    pub(in crate::app) step: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A context's string editors are the game's, looked up again only when
    /// its game changes: none without a game.
    #[test]
    fn a_context_resolves_its_string_editors_for_its_game() {
        let mut sinks = EditSinks::default();
        let mut edit = FieldEditContext::read_only(&mut sinks, "scope", "tag");
        assert!(edit.string_editors().is_none(), "no game, no editors");
        edit.game = Some(GameId::CampaignEvolved);
        let global = super::super::fields::string_editors::string_editors(None, Some(GameId::CampaignEvolved))
            .expect("bundled Campaign Evolved string editors");
        let first = edit.string_editors().expect("the game's editors once it has one");
        assert!(Arc::ptr_eq(&first, &global));
        assert!(Arc::ptr_eq(&edit.string_editors().unwrap(), &first), "reused");
    }

    /// A read-only context starts its sound players idle and puts what its
    /// rows ask for in its sinks' one [`EditOutputs`], where it is dropped.
    #[test]
    fn a_read_only_context_starts_idle_and_asks_into_its_outputs() {
        let mut sinks = EditSinks::default();
        let edit = FieldEditContext::read_only(&mut sinks, "scope", "tag");
        assert_eq!((edit.sound.volume, edit.sound.speed), (1.0, 1.0));
        assert!(edit.sound.status.is_none() && edit.sound.language.is_none() && edit.sound.ce.is_none());
        assert!(!edit.sound.help_requested && !edit.sound.has_focus);
        assert!(!edit.string_list.checkboxes && !edit.string_list.wrap_text && !edit.string_list.has_focus);
        assert!(edit.string_list.document.is_none());
        assert!(edit.rows.filter.is_none() && edit.rows.nav.is_none() && edit.rows.expand_all.is_none());
        assert!(edit.rows.heights.is_none() && edit.rows.find_marks.is_none());
        assert!(!edit.is_active_filter() && edit.field_visible("anything"));
        edit.out.tsv_paste_request = Some(TsvPasteRequest {
            block_path: "blocks".to_owned(),
            block_label: "block".to_owned(),
            element_count: 2,
        });
        edit.out.string_list_help_requested = true;
        drop(edit);
        assert_eq!(sinks.out.tsv_paste_request.map(|request| request.element_count), Some(2));
        assert!(sinks.out.string_list_help_requested, "the String Editor's About asks into the outputs");
    }

    /// The drawn-path ancestor test agrees with stripping both paths and
    /// comparing the strings, and still refuses a sibling sharing a prefix.
    #[test]
    fn path_is_ancestor_matches_the_stripped_comparison() {
        fn stripped(ancestor: &str, target: &str) -> bool {
            let (ancestor, target) = (strip_node_indices(ancestor), strip_node_indices(target));
            ancestor.is_empty()
                || target == ancestor
                || (target.len() > ancestor.len()
                    && target.as_bytes()[ancestor.len()] == b'/'
                    && target.starts_with(&*ancestor))
        }
        let target = "custom references#4[3]/sounds#1[1]/melee sound#2";
        for (ancestor, expected) in [
            ("", true),
            ("#0", true),
            ("custom references#4", true),
            ("custom references#4[0]/sounds#1", true),
            ("custom references#4[3]/sounds#1[1]/melee sound#2", true),
            ("custom references extra#5", false),
            ("custom references#4/sound", false),
            ("custom references#4/sounds#1/melee sound#2/more", false),
            ("#1/#2", false),
        ] {
            assert_eq!(path_is_ancestor(ancestor, target), expected, "{ancestor:?}");
            assert_eq!(stripped(ancestor, target), expected, "{ancestor:?} (stripped)");
        }
    }

    /// A row's key reads `tag|path` as the `format!` it replaced did, and a
    /// key given back lends its buffer to the next row instead of a new one.
    #[test]
    fn a_row_key_given_back_is_reused_by_the_next_row() {
        let mut drafts = EditDrafts::default();
        let key = drafts.row_key("objects\\a.biped", "flags#3");
        assert_eq!(key, format!("{}|{}", "objects\\a.biped", "flags#3"));
        let buffer = key.as_ptr();
        drafts.give_back_row_key(key);
        let next = drafts.row_key("objects\\b", "x");
        assert_eq!(next, "objects\\b|x");
        assert_eq!(next.as_ptr(), buffer, "the given-back buffer is reused");
        // A key not given back costs the next row one allocation, nothing else.
        let after = drafts.row_key("t", "p");
        assert_eq!(after, "t|p");
    }

    /// A draft whose left-behind commit was taken away is not committed by a
    /// sweep: only its row commits it.
    #[test]
    fn a_draft_whose_commit_was_forgotten_is_not_swept() {
        let mut drafts = EditDrafts::default();
        let draft = drafts.draft_mut("tag|path", "old");
        draft.text = "new".to_owned();
        draft.changed = true;
        draft.keep_commit(|| DraftCommit::new("tag", vec!["tag|path".to_owned()], |_| Ok(DeferredOps::default())));
        drafts.forget_commit("tag|path");
        assert!(drafts.take_uncommitted(DraftFlush::All).is_empty());
        assert!(drafts.draft_mut("tag|path", "old").changed, "the change waits for its row");
    }

    /// The previews are told what a changed row would write once per text and
    /// per content of its tag, and once more when it is taken back; the row
    /// itself stays uncommitted throughout.
    #[test]
    fn changed_rows_are_told_once_and_taken_back() {
        let mut drafts = EditDrafts::default();
        let stamp = |revision| Some(ContentStamp { document: 1, revision });
        let type_text = |drafts: &mut EditDrafts, text: &str| {
            let draft = drafts.draft_mut("tag|path", "old");
            draft.text = text.to_owned();
            draft.changed = true;
            draft.keep_commit(|| {
                DraftCommit::new("tag", vec!["tag|path".to_owned()], |texts| {
                    if texts[0].is_empty() {
                        return Err("empty".to_owned());
                    }
                    let edit = PendingFieldEdit { path: "path".to_owned(), input: texts[0].to_owned() };
                    Ok(DeferredOps { pending: vec![edit], ..DeferredOps::default() })
                })
            });
        };
        assert!(drafts.live("tag").is_none() && drafts.unsent("tag", stamp(1)).is_none());

        type_text(&mut drafts, "1");
        let (first, ops) = drafts.live("tag").expect("a changed row");
        assert_eq!(ops.pending[0].input, "1");
        let (session, sent) = drafts.unsent("tag", stamp(1)).expect("not told yet");
        assert!(sent.is_some());
        assert!(drafts.unsent("tag", stamp(1)).is_none(), "told already");
        assert!(drafts.unsent("tag", stamp(2)).is_some_and(|(again, ops)| again == session && ops.is_some()));

        type_text(&mut drafts, "12");
        assert!(drafts.live("tag").is_some_and(|(number, _)| number > first));
        assert!(drafts.unsent("tag", stamp(2)).is_some_and(|(again, ops)| again == session && ops.is_some()));

        type_text(&mut drafts, "");
        assert!(drafts.live("tag").is_none(), "it does not parse");
        assert!(drafts.unsent("tag", stamp(2)).is_some_and(|(again, ops)| again == session && ops.is_none()));
        assert!(drafts.unsent("tag", stamp(2)).is_none());
        assert!(drafts.draft_mut("tag|path", "old").changed);
    }

    /// A window's draft is told once per content of its tag, and taken back
    /// once the window is gone, however it went.
    #[test]
    fn a_closed_windows_draft_is_taken_back() {
        let mut drafts = EditDrafts::default();
        let content = |revision| move |_: &str| Some(ContentStamp { document: 1, revision });
        drafts.set_window(7, "tag".to_owned(), None, Arc::new(DeferredOps::default()));
        let told = |unsent: Vec<UnsentDraft>| unsent.iter().map(|draft| (draft.session, draft.ops.is_some())).collect::<Vec<_>>();
        assert_eq!(told(drafts.unsent_windows(&[7], content(1))), [(7, true)]);
        assert!(drafts.unsent_windows(&[7], content(1)).is_empty());
        assert_eq!(told(drafts.unsent_windows(&[7], content(2))), [(7, true)], "the tag was edited");
        assert_eq!(told(drafts.unsent_windows(&[8], content(2))), [(7, false)], "another took its place");
        assert!(drafts.unsent_windows(&[8], content(2)).is_empty());

        // Back at the tag's own color while still open.
        drafts.set_window(8, "tag".to_owned(), None, Arc::new(DeferredOps::default()));
        assert_eq!(told(drafts.unsent_windows(&[8], content(2))), [(8, true)]);
        drafts.clear_window(8);
        assert_eq!(told(drafts.unsent_windows(&[8], content(2))), [(8, false)]);
        assert!(drafts.unsent_windows(&[8], content(2)).is_empty());
    }

    /// Rows keep their places below the content's top through scrolling and
    /// through blocks skipped whole; a field in a closed block is found at
    /// the block's row, and one in a block reopened at its own again.
    #[test]
    fn row_places_follow_blocks_opening_closing_and_skipped() {
        let basis = RowHeightsBasis {
            layout: crate::core::document::LayoutStamp { document: 1, revision: 1 },
            width: 500.0,
            pixels_per_point: 1.0,
            expert_mode: false,
            filtering: false,
            filter: 0,
        };
        let mut rows = RowHeights::default();
        // `a` open, holding `a/b`; `c` after it. The content starts at 100.
        let open_pass = |rows: &mut RowHeights, origin: f32| {
            rows.begin(basis, true);
            rows.set_origin(origin);
            rows.enter("a", origin);
            rows.enter("a/b", origin + 10.0);
            rows.record("a/b", 5.0, 0.0);
            rows.record("a", 50.0, 0.0);
            rows.enter("c", origin + 50.0);
            rows.record("c", 20.0, 0.0);
        };
        open_pass(&mut rows, 100.0);
        assert_eq!(rows.locate("a/b"), Some((10.0, 5.0)));
        assert_eq!(rows.locate("a/b[3]/value"), Some((10.0, 5.0)), "a field inside a row: the row");
        assert_eq!(rows.locate("c"), Some((50.0, 20.0)));
        assert_eq!(rows.locate("d"), None);

        // Closed: `a/b` isn't drawn, so its match marks `a`.
        rows.begin(basis, true);
        rows.set_origin(100.0);
        rows.enter("a", 100.0);
        rows.record("a", 8.0, 0.0);
        rows.enter("c", 108.0);
        rows.record("c", 20.0, 0.0);
        assert_eq!(rows.locate("a/b"), Some((0.0, 8.0)));
        assert_eq!(rows.locate("c"), Some((8.0, 20.0)));

        // Open again, then scrolled so `a` is skipped whole: `a/b` keeps
        // its place within it.
        open_pass(&mut rows, 100.0);
        let revision = rows.revision;
        rows.begin(basis, true);
        rows.set_origin(-400.0);
        rows.visit("a", -400.0, 50.0, 0.0, false);
        rows.enter("c", -350.0);
        rows.record("c", 20.0, 0.0);
        assert_eq!(rows.locate("a/b"), Some((10.0, 5.0)));
        assert_eq!(rows.revision, revision, "scrolling moves no row");
    }

    /// While the pane holds focus, a row drawn the pass before is drawn
    /// again once it is out of view (the edit in it survives), and one
    /// skipped the pass before stays skipped; without focus both are skipped.
    #[test]
    fn rows_drawn_before_stay_drawn_while_the_pane_holds_focus() {
        let basis = RowHeightsBasis {
            layout: crate::core::document::LayoutStamp { document: 1, revision: 1 },
            width: 500.0,
            pixels_per_point: 1.0,
            expert_mode: false,
            filtering: false,
            filter: 0,
        };
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
        // `near` in view at the top, `far` well below the 300-point view.
        let measure = |rows: &mut RowHeights| {
            rows.begin(basis, false);
            rows.set_origin(0.0);
            rows.enter("near", 0.0);
            rows.record("near", 40.0, 0.0);
            rows.enter("far", 2000.0);
            rows.record("far", 40.0, 0.0);
        };
        // Asks whether each row is skipped with the content scrolled up by
        // `scrolled`, so its rows start that far above the view's top.
        let skipped = |rows: &mut RowHeights, keep: bool, scrolled: f32| -> (bool, bool) {
            let mut answer = (false, false);
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                rows.begin(basis, true);
                if keep {
                    rows.keep_drawn_rows();
                }
                ui.add_space(-scrolled);
                answer.0 = rows.skip(ui, "near").is_some();
                if !answer.0 {
                    rows.enter("near", ui.cursor().min.y);
                    rows.record("near", 40.0, 0.0);
                }
                ui.add_space(2000.0 - 40.0);
                answer.1 = rows.skip(ui, "far").is_some();
            });
            answer
        };
        let mut rows = RowHeights::default();
        measure(&mut rows);
        // Every row was drawn by the measuring pass. Next, `near` in view is
        // drawn and `far` skipped, focus or not.
        assert_eq!(skipped(&mut rows, false, 0.0), (false, true));
        // `far` was skipped, so it stays skipped with focus too.
        assert_eq!(skipped(&mut rows, true, 0.0), (false, true));
        // Scrolled `near` out of view: kept with focus, as drawn before...
        assert!(!skipped(&mut rows, true, 500.0).0, "the focused row was culled");
        // ...and skipped without it: the disagreeing case.
        assert!(skipped(&mut rows, false, 500.0).0);
    }

    #[test]
    fn find_marks_take_their_rows_share_of_the_bar() {
        assert_eq!(find_mark_span(100.0, 50.0, 1000.0, 500.0), (50.0, 75.0));
        // A short row still shows, centred, and stays on the bar.
        assert_eq!(find_mark_span(499.5, 1.0, 100_000.0, 500.0), (1.5, 3.5));
        assert_eq!(find_mark_span(0.0, 1.0, 100_000.0, 500.0), (0.0, 2.0));
        assert_eq!(find_mark_span(99_999.0, 1.0, 100_000.0, 500.0), (498.0, 500.0));
    }

    #[test]
    fn changed_draft_is_not_replaced_by_stale_model_value() {
        let mut draft = EditDraft::new("10");
        draft.text = "25".to_owned();
        draft.changed = true;
        draft.synchronize("10", false);
        assert_eq!(draft.text, "25");
        assert!(draft.changed);
    }

    #[test]
    fn successful_commit_becomes_the_new_clean_baseline() {
        let mut draft = EditDraft::new("10");
        draft.text = "25".to_owned();
        draft.changed = true;
        draft.synchronize("25", false);
        assert_eq!(draft.text, "25");
        assert!(!draft.changed);
        draft.synchronize("30", false);
        assert_eq!(draft.text, "30");
    }

    /// A trailing space typed into text whose spaces count stays: compared
    /// exactly, it isn't the value the tag holds. Compared trimmed, as a
    /// number box is, it is.
    #[test]
    fn exact_drafts_keep_a_typed_trailing_space() {
        let mut draft = EditDraft::new("WEAPONS");
        draft.text = "WEAPONS ".to_owned();
        draft.changed = true;
        draft.synchronize("WEAPONS", true);
        assert_eq!((draft.text.as_str(), draft.changed), ("WEAPONS ", true));
        draft.synchronize("WEAPONS ", true);
        assert!(!draft.changed, "settles once the tag holds it");
        let mut trimmed = EditDraft::new("10");
        trimmed.text = "10 ".to_owned();
        trimmed.changed = true;
        trimmed.synchronize("10", false);
        assert_eq!((trimmed.text.as_str(), trimmed.changed), ("10", false));
    }

    // Foundation unit tests.

    /// Expand/collapse-all is a direct instruction about the whole tag, so it
    /// has to win over the rules that otherwise decide a container's open
    /// state — the search filter's, and a reference jump forcing its target's
    /// ancestors open. Every container type resolves through here, so this is
    /// the one place that ordering is decided.
    #[test]
    fn expand_all_overrides_the_other_open_rules() {
        with_test_edit_context(|edit| {
            // Nothing asked for: the caller's own default stands.
            assert_eq!(edit.resolve_open("some/block", true), None);

            edit.rows.expand_all = Some(true);
            assert_eq!(edit.resolve_open("some/block", false), Some(true));

            edit.rows.expand_all = Some(false);
            assert_eq!(edit.resolve_open("some/block", true), Some(false));
        });
    }

    /// The preference adjusts each container's *default* rather than forcing
    /// its state, so a group the user has since opened or closed keeps their
    /// choice — egui only consults a default when it has nothing stored.
    #[test]
    fn nested_default_overrides_only_the_schema_default() {
        with_test_edit_context(|edit| {
            edit.rows.nested_default = NestedDefault::Schema;
            assert!(edit.default_open(true));
            assert!(!edit.default_open(false));

            edit.rows.nested_default = NestedDefault::Collapsed;
            assert!(
                !edit.default_open(true),
                "collapsed must close a section the schema opens"
            );

            edit.rows.nested_default = NestedDefault::Expanded;
            assert!(
                edit.default_open(false),
                "expanded must open a section the schema closes"
            );

            // And it stays a default: nothing here forces an open state.
            assert_eq!(edit.resolve_open("some/block", true), None);
        });
    }
}
