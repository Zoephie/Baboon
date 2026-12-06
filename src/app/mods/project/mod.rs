//! Campaign Evolved project/recovery persistence.
//!
//! A `.baboon` file is a small SQLite database. Clean tabs are represented by
//! canonical tag identities while modified/new tags also carry their serialized
//! tag bytes, allowing a project to be reopened without modifying the base paks.

use super::*;
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Version 2 holds tag paths, in identities, logical paths and folders, with
/// `\`; version 1 held them with `/`. A version 1 file still opens, upgraded in
/// memory, and is written as version 2 by its next save.
pub(in crate::app) const CAMPAIGN_PROJECT_VERSION: i64 = 2;
pub(in crate::app) const CAMPAIGN_PROJECT_AUTOSAVE_SECS: f64 = 0.75;

/// How long after starting a write the next autosave may start, given how
/// many writes have failed in a row: the usual interval, doubled for each
/// failure, up to a minute.
fn autosave_delay(failed_writes: u32) -> f64 {
    (CAMPAIGN_PROJECT_AUTOSAVE_SECS * f64::from(1_u32 << failed_writes.min(7))).min(60.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum CampaignProjectTagKind {
    Existing,
    New,
}

impl CampaignProjectTagKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Existing => "existing",
            Self::New => "new",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "existing" => Some(Self::Existing),
            "new" => Some(Self::New),
            _ => None,
        }
    }
}

/// An open tab as the project file records it.
///
/// Only `identity` is read back: the restore finds the tag by it. The other
/// columns are written because the file format has them (all but `package`
/// are NOT NULL in its `tabs` table); `floating` is always false now that the
/// tiles tree holds every open tab.
#[derive(Clone, Debug)]
pub(in crate::app) struct CampaignProjectTab {
    pub(in crate::app) identity: String,
    pub(in crate::app) label: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) logical_path: String,
    pub(in crate::app) kind: CampaignProjectTagKind,
    pub(in crate::app) package: Option<String>,
    pub(in crate::app) floating: bool,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct CampaignProjectOverlay {
    pub(in crate::app) identity: String,
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) logical_path: String,
    pub(in crate::app) kind: CampaignProjectTagKind,
    pub(in crate::app) package: Option<String>,
    /// Shared, not owned: the overlay map is cloned two or three times per
    /// autosave tick, and a workspace stashing a 105 MiB tag paid a full copy
    /// each time.
    pub(in crate::app) bytes: Arc<Vec<u8>>,
    /// Hashed once, where the bytes are produced. The project fingerprint is
    /// taken over these rather than over the bytes themselves: a workspace
    /// holding a 105 MiB animation graph cost 230 ms a tick to re-hash, twice a
    /// second, purely to learn nothing had changed.
    pub(in crate::app) digest: [u8; 32],
    /// For a copy Save As made of a shipped tag, that tag's identity: the copy
    /// is wrapped in its `.uasset`, and finds it again by this on restore.
    pub(in crate::app) copied_from: Option<String>,
}

/// The identity of the tag `entry` is a Save As copy of, if it is one.
pub(in crate::app) fn copied_from_of(entry: &TagEntry) -> Option<String> {
    match &entry.location {
        TagEntryLocation::NewContainer {
            template: NewContainerTemplate::Copy { source, .. },
            ..
        } => Some(source.clone()),
        _ => None,
    }
}

/// One tag's undo and redo stacks as the session holds them, oldest first.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct TagHistory {
    pub(in crate::app) undo: Vec<HistoryStep>,
    pub(in crate::app) redo: Vec<HistoryStep>,
    /// The owning journal's change counter when this was captured, so a save
    /// can tell "nothing has happened since" without looking at the snapshots.
    pub(in crate::app) revision: u64,
}

/// One undoable step: what it was called, and the tag bytes it restores.
#[derive(Clone, Debug)]
pub(in crate::app) struct HistoryStep {
    /// The journal snapshot's id; see [`crate::app::Snapshot::id`].
    pub(in crate::app) id: u64,
    pub(in crate::app) label: String,
    pub(in crate::app) bytes: Arc<Vec<u8>>,
}

/// How many steps of one stack a restored session gets back.
///
/// Far below the in-memory limit of 64 on purpose. A step is a whole serialized
/// tag, the recovery file is rewritten as you edit, and the value of persisted
/// history falls off a cliff after the last handful of actions — nobody
/// reopens a workspace to undo their sixtieth-from-last change.
pub(in crate::app) const HISTORY_STEP_LIMIT: usize = 16;

/// The total bytes of history one workspace may write to its recovery file.
///
/// Campaign Evolved ships a 105 MiB animation graph; two of those in a stack
/// would be a quarter-gigabyte written repeatedly while the user edits. The
/// newest steps are kept and the oldest dropped, so what survives is the part
/// anyone would actually reach for.
pub(in crate::app) const HISTORY_BYTE_BUDGET: usize = 64 * 1024 * 1024;

/// Trim captured history to what may be written, newest first.
///
/// Applied across the whole workspace rather than per tag: the budget exists to
/// bound the recovery file, and a per-tag budget multiplies by however many tags
/// happen to be open. Steps are dropped oldest-first, and a stack keeps its
/// order.
pub(in crate::app) fn trim_history_for_disk(
    history: &mut BTreeMap<String, TagHistory>,
    step_limit: usize,
    byte_budget: usize,
) {
    for entry in history.values_mut() {
        for stack in [&mut entry.undo, &mut entry.redo] {
            if stack.len() > step_limit {
                stack.drain(..stack.len() - step_limit);
            }
        }
    }
    // Oldest first across every stack, so what is dropped is the least likely
    // to be wanted. Age is the step's id, which every snapshot takes in order
    // as it is made: ranking by position in its own stack instead made a short
    // stack's newest step look as old as a long stack's oldest. `(identity,
    // stack)` keeps this deterministic when two ids are equal.
    let mut steps: Vec<(String, bool, u64, usize)> = Vec::new();
    for (identity, entry) in history.iter() {
        for step in &entry.undo {
            steps.push((identity.clone(), false, step.id, step.bytes.len()));
        }
        for step in &entry.redo {
            steps.push((identity.clone(), true, step.id, step.bytes.len()));
        }
    }
    steps.sort_by(|a, b| a.2.cmp(&b.2).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
    let mut total: usize = steps.iter().map(|(_, _, _, len)| *len).sum();
    let mut drop_counts: HashMap<(String, bool), usize> = HashMap::new();
    for (identity, is_redo, _, len) in steps {
        if total <= byte_budget {
            break;
        }
        total -= len;
        *drop_counts.entry((identity, is_redo)).or_default() += 1;
    }
    for ((identity, is_redo), count) in drop_counts {
        let Some(entry) = history.get_mut(&identity) else {
            continue;
        };
        let stack = if is_redo {
            &mut entry.redo
        } else {
            &mut entry.undo
        };
        let count = count.min(stack.len());
        stack.drain(..count);
    }
    history.retain(|_, entry| !entry.undo.is_empty() || !entry.redo.is_empty());
}

pub(in crate::app) fn overlay_digest(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

#[derive(Clone, Debug)]
pub(in crate::app) struct CampaignProjectSnapshot {
    /// Always Campaign Evolved: reading a project refuses any other game.
    pub(in crate::app) game: GameId,
    pub(in crate::app) source_path: PathBuf,
    pub(in crate::app) selected_identity: Option<String>,
    pub(in crate::app) tabs: Vec<CampaignProjectTab>,
    pub(in crate::app) overlays: HashMap<String, CampaignProjectOverlay>,
    /// Each open tag's undo/redo stacks, so reopening the workspace reopens the
    /// session rather than just the files. Written to this workspace's own
    /// recovery project and to a project the user names, never to the sidecar
    /// beside an exported mod — that one travels to whoever installs the mod,
    /// and an author's step-by-step editing trail is neither their business nor
    /// something they should have to download.
    pub(in crate::app) history: BTreeMap<String, TagHistory>,
    /// Folders the user made in the container that no tag has landed in yet.
    ///
    /// A pak's directory index cannot encode a directory with no file beneath
    /// it, so these exist only in the workspace and would otherwise be gone on
    /// the next launch. Like history, they are the author's own organisation
    /// rather than mod content, so they are not written to the sidecar beside an
    /// exported mod.
    pub(in crate::app) folders: std::collections::BTreeSet<String>,
}

impl CampaignProjectSnapshot {
    /// Each overlay's digest, by identity — what the overlays table holds once
    /// this snapshot has been written.
    pub(in crate::app) fn digests(&self) -> SavedProjectState {
        SavedProjectState {
            overlays: self
                .overlays
                .iter()
                .map(|(identity, overlay)| (identity.clone(), overlay.digest))
                .collect(),
            history: self.history_digest(),
            history_rows: history_row_map(self),
        }
    }

    /// One digest over the whole session history, so a save can skip the
    /// history altogether when no journal has moved. When one has, only its
    /// new steps are written; see `write_history`.
    pub(in crate::app) fn history_digest(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        for (identity, entry) in &self.history {
            hasher.update(identity.as_bytes());
            // The journal's own change counter, not a hash of the snapshots:
            // hashing them would only move the per-tick cost from the disk to
            // the CPU, which is not a saving.
            hasher.update(entry.revision.to_le_bytes());
            hasher.update((entry.undo.len() as u64).to_le_bytes());
            hasher.update((entry.redo.len() as u64).to_le_bytes());
            // A reloaded document starts a new journal at revision 0, so the
            // counter and lengths can repeat with different steps behind them.
            // The newest step's id cannot: every snapshot takes a fresh one.
            for stack in [&entry.undo, &entry.redo] {
                hasher.update(stack.last().map_or(0, |step| step.id).to_le_bytes());
            }
        }
        hasher.finalize().into()
    }

    pub(in crate::app) fn fingerprint(&self) -> Vec<u8> {
        let mut hasher = Sha256::new();
        hasher.update(self.game.as_str().as_bytes());
        hasher.update(self.source_path.to_string_lossy().as_bytes());
        if let Some(selected) = &self.selected_identity {
            hasher.update(selected.as_bytes());
        }
        for tab in &self.tabs {
            hasher.update(tab.identity.as_bytes());
            hasher.update([tab.floating as u8]);
        }
        let mut overlays = self.overlays.values().collect::<Vec<_>>();
        overlays.sort_by(|a, b| a.identity.cmp(&b.identity));
        for overlay in overlays {
            hasher.update(overlay.identity.as_bytes());
            hasher.update(overlay.digest);
        }
        // Undo history moves with the edits that produced it almost always, but
        // not quite: a redo stack cleared by a fresh edit, or an undo that lands
        // back on bytes already stashed, changes the session without changing
        // any overlay. Folding it in is what stops those going unwritten.
        hasher.update(self.history_digest());
        // Same reasoning as history, and more sharply: making a folder changes
        // no overlay and no tab at all, so without this the autosave would find
        // the fingerprint unchanged, skip the write, and the folder would be
        // gone at the next launch — having looked, all session, like it had
        // been saved. `folders` is a `BTreeSet`, so the order is stable.
        for folder in &self.folders {
            hasher.update(folder.as_bytes());
            hasher.update([0]);
        }
        hasher.finalize().to_vec()
    }
}

/// What a written project left on disk, so the next write can skip what has
/// not changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct SavedProjectState {
    /// Each overlay's digest, by identity — rows whose bytes match are left
    /// alone rather than rewritten.
    pub(in crate::app) overlays: HashMap<String, [u8; 32]>,
    /// One digest over the whole history, so a save can skip it when nothing
    /// moved.
    pub(in crate::app) history: [u8; 32],
    /// Every history row, `identity → step id → (is redo, position)`. A save
    /// writes the bytes of a step only when it is not already here, and moves
    /// the rest by updating two integers. Keyed by identity first, so a lookup
    /// borrows the identity rather than building a key per step.
    pub(in crate::app) history_rows: HistoryRows,
}

/// [`SavedProjectState::history_rows`]: `identity → step id → (is redo,
/// position)`.
pub(in crate::app) type HistoryRows = HashMap<String, HashMap<u64, (bool, usize)>>;

/// Which kind of `.baboon` is being written.
///
/// The two are the same format and deliberately not the same content: a session
/// project is this workspace's own state, while a sidecar is published beside a
/// mod for other people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ProjectScope {
    /// This workspace's recovery file, or a project the user saved.
    Session,
    /// The `.baboon` written next to an exported mod's containers.
    ModSidecar,
}

pub(in crate::app) struct ActiveCampaignProject {
    /// Where this workspace autosaves. Always derived from the mounted source
    /// — never a file the user picked.
    ///
    /// The two paths are kept apart because they were once one field, and
    /// opening a `.baboon` therefore made *that* file the autosave target: an
    /// exported mod's sidecar became a live, self-overwriting file the moment it
    /// was opened, and declining to save at exit deleted the stashed rows out of
    /// it. Autosave now only ever writes the recovery file.
    pub(in crate::app) recovery_path: PathBuf,
    /// The `.baboon` this workspace is associated with: what `File > Open
    /// Baboon Project` opened, or where `Save Baboon Project As...` last wrote.
    /// It is the target of `File > Save Baboon Project`, and nothing else
    /// writes to it.
    pub(in crate::app) project_path: Option<PathBuf>,
    pub(in crate::app) overlays: HashMap<String, CampaignProjectOverlay>,
    /// Document key -> the `Dirty` revision its overlay bytes were written
    /// from, so an untouched document is never serialized twice.
    /// Keyed by `content_stamp()`, not the bare revision: a reloaded
    /// document starts again from revision 0, and a revision alone could take
    /// it for the document it replaced and keep that one's stale bytes.
    pub(in crate::app) captured_revisions: HashMap<String, crate::core::document::ContentStamp>,
    /// What the recovery file holds, by identity, so a save writes only the rows
    /// whose bytes changed instead of replacing every overlay.
    ///
    /// `None` when that is unknown — a fresh workspace, or a project imported
    /// from a file the recovery has never seen — and the next write then
    /// replaces every row rather than merging into whatever was there.
    pub(in crate::app) saved_digests: Option<SavedProjectState>,
    /// What an in-flight write will leave on disk, promoted to `saved_digests`
    /// once it reports success.
    pub(in crate::app) pending_digests: Option<SavedProjectState>,
    pub(in crate::app) last_saved_fingerprint: Vec<u8>,
    pub(in crate::app) next_autosave_at: f64,
    /// Writes that have failed in a row. Each doubles the wait before the
    /// next attempt: a recovery file that cannot be written was captured and
    /// written again every 0.75 s for as long as it stayed that way.
    pub(in crate::app) failed_writes: u32,
    pub(in crate::app) revision: u64,
    pub(in crate::app) save_in_flight: Option<u64>,
    pub(in crate::app) write_lock: Arc<Mutex<()>>,
    pub(in crate::app) latest_write_revision: Arc<AtomicU64>,
    /// Stashed *new* tags adopted from the recovery file that still have no
    /// entry in the browser.
    ///
    /// A new tag exists only in memory, so a recovered overlay is all that is
    /// left of one -- and adopting the file's overlays without recreating those
    /// entries left the tag nowhere: absent from the tree, unresolvable, and
    /// listed in Export Mod as "not in this source" forever, because the
    /// overlays table is written back out every autosave. Held as a queue rather
    /// than adopted on the spot: the recovery file is picked up as soon as the
    /// source mounts, which can be before the names and container templates the
    /// entry needs are loaded.
    pub(in crate::app) pending_new_overlays: Vec<CampaignProjectOverlay>,
    /// Undo trails adopted from the recovery file that no live journal holds yet.
    ///
    /// History is captured from open documents, so after a restart the rows read
    /// out of the file exist nowhere else until each tag is opened again -- and a
    /// capture that cannot see them tells `write_history` they are gone, which
    /// deletes them from the file that still holds them. Carrying them here keeps
    /// the promise the snapshot's own doc makes: reopening the workspace reopens
    /// the session, not just the files. An entry leaves when its trail lands in a
    /// journal, which is what `apply_pending_history` reports through
    /// `RestorePlan::pending_history_identity`.
    pub(in crate::app) awaiting_restore_history: BTreeMap<String, TagHistory>,
    /// Whether this workspace may write its recovery file.
    ///
    /// `false` in exactly one case: a file was sitting at the autosave path,
    /// could not be read, and could not be moved aside either. Writing then would
    /// replace bytes nobody has in memory, so autosave stays off for this kit
    /// until the file is fixed or the user deletes it.
    pub(in crate::app) recovery_writable: bool,
}

impl ActiveCampaignProject {
    pub(in crate::app) fn fresh(recovery_path: PathBuf, now: f64) -> Self {
        Self {
            recovery_path,
            project_path: None,
            overlays: HashMap::new(),
            captured_revisions: HashMap::new(),
            // Nothing is known about whatever file may be sitting at the
            // recovery path, so the first write replaces it outright.
            saved_digests: None,
            pending_digests: None,
            last_saved_fingerprint: Vec::new(),
            next_autosave_at: now + CAMPAIGN_PROJECT_AUTOSAVE_SECS,
            failed_writes: 0,
            revision: 0,
            save_in_flight: None,
            write_lock: Arc::new(Mutex::new(())),
            latest_write_revision: Arc::new(AtomicU64::new(0)),
            pending_new_overlays: Vec::new(),
            awaiting_restore_history: BTreeMap::new(),
            recovery_writable: true,
        }
    }

    /// The recovery file's own contents, picked back up. Its digests are exactly
    /// what is stored there, and it needs no rewrite until something changes.
    pub(in crate::app) fn adopted(
        recovery_path: PathBuf,
        snapshot: &CampaignProjectSnapshot,
        now: f64,
    ) -> Self {
        Self {
            saved_digests: Some(snapshot.digests()),
            last_saved_fingerprint: snapshot.fingerprint(),
            ..Self::from_snapshot_parts(recovery_path, snapshot, now)
        }
    }

    /// A project read from a `.baboon` the user pointed at. The recovery file has
    /// never held these bytes, so neither the digests nor the fingerprint may
    /// claim otherwise: leaving either behind would let the first autosave
    /// conclude there was nothing to write and merge these overlays into
    /// whatever the last workspace left at that path.
    pub(in crate::app) fn imported(
        recovery_path: PathBuf,
        project_path: PathBuf,
        snapshot: &CampaignProjectSnapshot,
        now: f64,
    ) -> Self {
        Self {
            project_path: Some(project_path),
            saved_digests: None,
            last_saved_fingerprint: Vec::new(),
            ..Self::from_snapshot_parts(recovery_path, snapshot, now)
        }
    }

    fn from_snapshot_parts(
        recovery_path: PathBuf,
        snapshot: &CampaignProjectSnapshot,
        now: f64,
    ) -> Self {
        Self {
            overlays: snapshot.overlays.clone(),
            pending_new_overlays: snapshot
                .overlays
                .values()
                .filter(|overlay| overlay.kind == CampaignProjectTagKind::New)
                .cloned()
                .collect(),
            // Every trail in the file, until a journal takes it back. The tab
            // list is opened elsewhere and asynchronously, so none of these is
            // in a document yet.
            awaiting_restore_history: snapshot.history.clone(),
            ..Self::fresh(recovery_path, now)
        }
    }

    /// What to show as this workspace's project, and where its edits actually
    /// live. The recovery file is not something the user named, so it is
    /// described rather than presented as an open document.
    pub(in crate::app) fn label(&self) -> String {
        match self.project_path.as_deref() {
            Some(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            None => "unsaved".to_owned(),
        }
    }
}

pub(in crate::app) struct PendingCampaignProject {
    pub(in crate::app) path: PathBuf,
    /// The project to open once the source mounts. `None` stages the path as
    /// this workspace's save target *without* reading it back in, which is what
    /// a session restore wants: the workspace's recovery file is always the
    /// fresher copy of the same edits, so re-importing the `.baboon` the user
    /// happened to have open would overwrite newer work with older.
    pub(in crate::app) snapshot: Option<CampaignProjectSnapshot>,
    /// The folder the project was opened for (the one it names, or the one
    /// the user located). A pending project waits on its kit for the load,
    /// and must not be applied to a different source that kit mounts later.
    pub(in crate::app) source: Option<PathBuf>,
}

/// Whether a mounted container source rooted at `root` is the Campaign
/// Evolved install or `Paks` folder `source`.
fn campaign_source_is(root: &Path, source: &Path) -> bool {
    root == source || crate::core::source::find_paks_dir(source).as_deref() == Some(root)
}

/// A project open held for the user's answer, because this workspace's
/// recovery file holds stashed edits the project does not. Nothing adopts or
/// writes the recovery file while it waits (`ensure_campaign_project` stands
/// aside); [`ModsCommand::ResolveProjectOpen`] carries the answer.
pub(in crate::app) struct HeldProjectOpen {
    pub(in crate::app) path: PathBuf,
    pub(in crate::app) snapshot: CampaignProjectSnapshot,
    /// What the recovery file held when the open was held.
    pub(in crate::app) recovery: CampaignProjectSnapshot,
}

/// What the user chose for a recovery file whose stash an opened project lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ProjectOpenChoice {
    /// Add the stash's tags to the project; the project wins where both have one.
    Merge,
    /// Keep the recovery file under a dated name, and open the project as it is.
    SetAside,
    /// Do not open the project; the workspace adopts its recovery file as usual.
    Cancel,
}

/// A project about to be opened, with what was decided about the recovery file
/// it replaces.
struct OpenedProject {
    path: PathBuf,
    snapshot: CampaignProjectSnapshot,
    /// False when the recovery file must never be written: see
    /// `recovery_write_blocked`.
    recovery_writable: bool,
    /// Added to the status line, after what was restored.
    note: Option<String>,
}

/// What opening a project has to do about the recovery file it would replace.
#[derive(Debug)]
enum RecoveryBeforeOpen {
    /// Nothing there, or nothing there the project lacks: open over it.
    Clear,
    /// It could not be read, and is now kept at this path.
    SetAside(PathBuf),
    /// It could not be read and could not be moved: open, but never write it.
    Blocked,
    /// It holds stashed edits the project lacks: ask first.
    Ask(CampaignProjectSnapshot),
}

/// Look at the recovery file an opened project would replace. Opening used to
/// overwrite it unread: every stashed edit the project lacked was deleted, and
/// a file adoption would have set aside as unreadable was written over.
fn recovery_before_open(
    path: &Path,
    source_root: Option<&Path>,
    project: &CampaignProjectSnapshot,
    now: f64,
) -> RecoveryBeforeOpen {
    if !path.is_file() {
        return RecoveryBeforeOpen::Clear;
    }
    match load_campaign_project_upgrading(path) {
        Ok((recovery, _))
            if source_root.is_none_or(|root| recovery_source_matches(&recovery.source_path, root)) =>
        {
            if stash_the_project_lacks(&recovery, project).is_empty() {
                RecoveryBeforeOpen::Clear
            } else {
                RecoveryBeforeOpen::Ask(recovery)
            }
        }
        // Unreadable, or recorded for another source: what adoption does.
        _ => match set_recovery_file_aside(path, now) {
            SetAside::Nothing => RecoveryBeforeOpen::Clear,
            SetAside::Moved(kept) => RecoveryBeforeOpen::SetAside(kept),
            SetAside::Blocked => RecoveryBeforeOpen::Blocked,
        },
    }
}

/// The recovery file's stashed tags that the project does not have, or has
/// with different bytes, as `(logical path, differs)`, sorted.
pub(in crate::app) fn stash_the_project_lacks(
    recovery: &CampaignProjectSnapshot,
    project: &CampaignProjectSnapshot,
) -> Vec<(String, bool)> {
    let mut lacking: Vec<(String, bool)> = recovery
        .overlays
        .iter()
        .filter_map(|(identity, overlay)| match project.overlays.get(identity) {
            None => Some((overlay.logical_path.clone(), false)),
            Some(theirs) if theirs.digest != overlay.digest => {
                Some((overlay.logical_path.clone(), true))
            }
            Some(_) => None,
        })
        .collect();
    lacking.sort();
    lacking
}

/// Add the recovery file's stash to an opened project: every tag the project
/// lacks, with its undo trail, and the folders it made. Where both have a tag
/// the project's copy stays. Returns how many tags were added.
fn merge_stash_into_project(
    project: &mut CampaignProjectSnapshot,
    recovery: CampaignProjectSnapshot,
) -> usize {
    let CampaignProjectSnapshot { overlays, history, folders, .. } = recovery;
    let mut added = 0;
    for (identity, overlay) in overlays {
        if project.overlays.contains_key(&identity) {
            continue;
        }
        if let Some(trail) = history.get(&identity) {
            project.history.entry(identity.clone()).or_insert_with(|| trail.clone());
        }
        project.overlays.insert(identity, overlay);
        added += 1;
    }
    project.folders.extend(folders);
    added
}

/// Where a Campaign Evolved kit autosaves its recovery project.
///
/// Derived from the mounted source so two Campaign Evolved kits recover to
/// two files rather than overwriting each other, and so a kit finds its own
/// recovery again on the next launch. `None` keeps the original unqualified
/// name for a kit with no source path to key on.
/// What became of a recovery file that could not be adopted.
#[derive(Debug)]
enum SetAside {
    /// Nothing was at the path, so there is nothing to preserve.
    Nothing,
    /// The bytes are safe at this path, which is no longer the autosave target.
    Moved(PathBuf),
    /// The file could not be read *and* could not be moved, so the autosave path
    /// is now off limits: overwriting it is exactly the loss this exists to stop.
    Blocked,
}

/// Move a recovery file that this workspace could not adopt out of the autosave
/// target's way.
///
/// That file is the only copy of a stashed new tag and of every change the user
/// has not exported. When it could not be read — a newer version, a locked
/// database, one row from a schema this build does not know — the workspace used
/// to start empty, and the first autosave, about 0.75 s later, replaced every
/// stashed edit with nothing. Renaming it aside keeps the bytes, lets the session
/// go on saving normally, and tells the user where to find them; a rename that
/// fails means the directory will not accept our writes either, so `Blocked`
/// turns autosave off rather than gamble.
fn set_recovery_file_aside(path: &Path, now: f64) -> SetAside {
    move_recovery_file_aside(path, now, "unreadable")
}

/// [`set_recovery_file_aside`], naming the kept file for `why` it was moved:
/// `unreadable`, or `kept` when the user chose to keep a readable stash aside
/// rather than merge it into a project they opened.
fn move_recovery_file_aside(path: &Path, now: f64, why: &str) -> SetAside {
    if !path.is_file() {
        return SetAside::Nothing;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("campaign-recovery.baboon-project");
    let (stem, extension) = match crate::core::tag_path::split_extension(name) {
        Some((stem, ext)) => (stem.to_owned(), format!(".{ext}")),
        None => (name.to_owned(), String::new()),
    };
    let stamp = now.max(0.0) as i64;
    // A file set aside twice in the same second must not overwrite the first one.
    for attempt in 0..1000 {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let candidate =
            path.with_file_name(format!("{stem}-{why}-{stamp}{suffix}{extension}"));
        // A name already taken means another file was set aside in the same
        // second, and its bytes are nobody's to throw away. On Windows `rename`
        // refuses one; on unix it *replaces* the destination, so the name has to
        // be stepped around before asking. Anything else is the directory saying
        // no, and a different name will not go better.
        if candidate.try_exists().unwrap_or(true) {
            continue;
        }
        match std::fs::rename(path, &candidate) {
            Ok(()) => return SetAside::Moved(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return SetAside::Blocked,
        }
    }
    SetAside::Blocked
}

/// The recovery file a workspace on `source_root` stashes into.
///
/// Named by a hash of [`recovery_root_key`], not of the root as some caller
/// spelled it: a root reached in another letter case, through a symlink, with a
/// verbatim `\\?\` prefix or a trailing separator is the same install and
/// must find the same file. The key is part of the file name's format; files
/// written before it existed are adopted by [`adopt_legacy_recovery_file`].
pub(in crate::app) fn campaign_recovery_path(source_root: Option<&Path>) -> PathBuf {
    let Some(root) = source_root else {
        return crate::core::storage::data_path("campaign_evolved_recovery.baboon");
    };
    recovery_path_for_hashed(&recovery_root_key(root))
}

/// The name versions before [`recovery_root_key`] gave the recovery file: a
/// hash of the root exactly as given.
fn legacy_campaign_recovery_path(root: &Path) -> PathBuf {
    recovery_path_for_hashed(&root.to_string_lossy())
}

/// `{CAMPAIGN_RECOVERY_STEM}-{first 6 bytes of sha256(text), hex}.baboon` in
/// Baboon's data folder.
fn recovery_path_for_hashed(text: &str) -> PathBuf {
    let digest = Sha256::digest(text.as_bytes());
    let tag = digest[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    crate::core::storage::data_path(&format!("{CAMPAIGN_RECOVERY_STEM}-{tag}.baboon"))
}

/// `root` in the one spelling every route to the same folder agrees on: its
/// canonical form where it exists (symlinks resolved, `.`/`..` gone), without
/// a Windows verbatim prefix, with Windows separators made `\`, no trailing
/// separator, and folded to lower case where the filesystem ignores case
/// (Windows, and macOS, whose volumes are case-insensitive by default; two
/// roots on a case-sensitive Mac volume differing only in case would share a
/// file, and the source check at adoption would still tell them apart only by
/// this same key).
///
/// Also what adoption compares a recovery file's recorded `source_path` by,
/// so the file it finds under this name is taken as its own.
pub(in crate::app) fn recovery_root_key(root: &Path) -> String {
    let resolved = std::fs::canonicalize(root)
        .unwrap_or_else(|_| crate::app::documents::saving::lexical_normalize_path(root));
    let mut text = crate::app::prefs::clean_recent_path(&resolved)
        .to_string_lossy()
        .into_owned();
    if cfg!(windows) {
        text = text.replace('/', "\\");
    }
    let is_separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    // A bare root (`/`, `C:\`) keeps its separator: without it, it names
    // something else.
    while text.len() > 1 && text.ends_with(is_separator) && !text.trim_end_matches(is_separator).ends_with(':') {
        text.pop();
    }
    if cfg!(any(windows, target_os = "macos")) {
        text = text.to_lowercase();
    }
    text
}

/// Whether a recovery file recorded for `recorded` belongs to a workspace on
/// `root`: the same [`recovery_root_key`].
fn recovery_source_matches(recorded: &Path, root: &Path) -> bool {
    recorded == root || recovery_root_key(recorded) == recovery_root_key(root)
}

/// Give the recovery file an older version wrote for `root` (named by
/// [`legacy_campaign_recovery_path`]) the name [`campaign_recovery_path`] now
/// gives it, when nothing is at the new name yet. Called before a workspace
/// reads its recovery file, so the edits stashed before the rename are
/// adopted rather than orphaned. A rename that fails leaves the old file
/// where it was, and the next adoption tries again.
pub(in crate::app) fn adopt_legacy_recovery_file(root: Option<&Path>) {
    let Some(root) = root else {
        return;
    };
    let current = campaign_recovery_path(Some(root));
    let legacy = legacy_campaign_recovery_path(root);
    migrate_recovery_file(&legacy, &current);
}

/// Move `legacy` to `current` when `current` is not taken and `legacy` is a
/// file; anything else leaves both alone.
fn migrate_recovery_file(legacy: &Path, current: &Path) {
    if legacy == current || current.try_exists().unwrap_or(true) || !legacy.is_file() {
        return;
    }
    let _ = std::fs::rename(legacy, current);
}

pub(in crate::app) const CAMPAIGN_RECOVERY_STEM: &str = "campaign_evolved_recovery";

/// What a project the user saves to `path` may hold.
///
/// A `.baboon` beside a container triplet is the sidecar of an exported mod,
/// which travels to whoever installs it. Opening one makes it the project
/// file, and saving it as a session would put the author's undo history and
/// workspace state into the file the mod ships with.
fn project_scope_for(path: &Path) -> ProjectScope {
    if path.with_extension("utoc").is_file() {
        ProjectScope::ModSidecar
    } else {
        ProjectScope::Session
    }
}

/// `path` ending in `.baboon`, which is what `Open Baboon Project` lists.
///
/// Added rather than swapped in: in a picked `v1.2` or `campaign.final`, what
/// follows the dot is part of the name, and only an extensionless name used
/// to get one, so those were written where the open dialog cannot see them.
fn with_baboon_extension(path: PathBuf) -> PathBuf {
    let is_baboon = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("baboon"));
    if is_baboon {
        path
    } else {
        crate::app::import::append_extension(path, "baboon")
    }
}

/// Whether `path` is one of Baboon's own recovery files rather than a `.baboon`
/// the user named. Recovery files are an implementation detail of a workspace —
/// they are not offered as a save target, and a session that recorded one back
/// when the two were the same file must not be read as having a project open.
///
/// Baboon's names are the stem alone or the stem then `-` (a workspace's
/// hash, and a set-aside copy's reason and time after that); a name that only
/// starts with the stem, such as `campaign_evolved_recovery_backup.baboon`,
/// is the user's, and restoring a session must not drop it.
pub(in crate::app) fn is_campaign_recovery_file(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.strip_prefix(CAMPAIGN_RECOVERY_STEM))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

mod autosave;
mod background;
mod capture;
mod file;
mod identity;
mod model;
mod open_save;
mod overlays;

use background::*;
pub(in crate::app) use autosave::CapturedAutosave;
use capture::{EncodedOverlay, FinishedCapture, ProjectCapture};
pub(in crate::app) use file::*;
pub(in crate::app) use identity::*;
pub(in crate::app) use model::*;

#[cfg(test)]
mod tests;
