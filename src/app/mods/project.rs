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
    pub(in crate::app) game: String,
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
        hasher.update(self.game.as_bytes());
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
    pub(in crate::app) captured_revisions: HashMap<String, (u64, u64)>,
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
            recovery_path,
            project_path: None,
            saved_digests: None,
            overlays: snapshot.overlays.clone(),
            captured_revisions: HashMap::new(),
            pending_digests: None,
            last_saved_fingerprint: Vec::new(),
            next_autosave_at: now + CAMPAIGN_PROJECT_AUTOSAVE_SECS,
            failed_writes: 0,
            revision: 0,
            save_in_flight: None,
            write_lock: Arc::new(Mutex::new(())),
            latest_write_revision: Arc::new(AtomicU64::new(0)),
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
            recovery_writable: true,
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
        Ok((recovery, _)) if source_root.is_none_or(|root| recovery.source_path == root) => {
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
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), format!(".{ext}")),
        _ => (name.to_owned(), String::new()),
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

pub(in crate::app) fn campaign_recovery_path(source_root: Option<&Path>) -> PathBuf {
    let Some(root) = source_root else {
        return crate::core::storage::data_path("campaign_evolved_recovery.baboon");
    };
    let mut hasher = Sha256::new();
    hasher.update(root.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let tag = digest[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    crate::core::storage::data_path(&format!("{CAMPAIGN_RECOVERY_STEM}-{tag}.baboon"))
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

/// Bring the history tables in line with `snapshot`, writing only what is
/// not already there. Anything but a session file carries no history.
fn write_history(
    transaction: &rusqlite::Transaction<'_>,
    snapshot: &CampaignProjectSnapshot,
    on_disk: Option<&SavedProjectState>,
    scope: ProjectScope,
) -> Result<(), String> {
    let failed = |error: rusqlite::Error| format!("Could not write project history: {error}");
    // Rows in the table older builds wrote: this file's history is there, in a
    // shape `on_disk` does not describe. Rewritten whole into `history_steps`,
    // and cleared, in this same transaction.
    let legacy = transaction
        .query_row("SELECT EXISTS (SELECT 1 FROM history)", [], |row| {
            row.get::<_, bool>(0)
        })
        .map_err(failed)?;
    let known = on_disk
        .filter(|_| !legacy && scope == ProjectScope::Session)
        .map(|on_disk| &on_disk.history_rows);
    if legacy {
        transaction
            .execute("DELETE FROM history", [])
            .map_err(failed)?;
    }
    let Some(known) = known else {
        transaction
            .execute("DELETE FROM history_steps", [])
            .map_err(failed)?;
        if scope == ProjectScope::Session {
            for ((identity, _), (is_redo, position), step) in history_rows(snapshot) {
                insert_history_step(transaction, identity, step, is_redo, position)?;
            }
        }
        return Ok(());
    };
    // Only the rows: the whole of `digests()` also rebuilds the overlay map
    // and hashes the history again, neither of which this needs.
    let wanted = history_row_map(snapshot);
    for (identity, steps) in known {
        for step in steps.keys() {
            let kept = wanted
                .get(identity.as_str())
                .is_some_and(|wanted| wanted.contains_key(step));
            if !kept {
                transaction
                    .execute(
                        "DELETE FROM history_steps WHERE identity = ?1 AND step = ?2",
                        params![identity, *step as i64],
                    )
                    .map_err(failed)?;
            }
        }
    }
    for ((identity, id), (is_redo, position), step) in history_rows(snapshot) {
        match known.get(identity.as_str()).and_then(|steps| steps.get(&id)) {
            None => insert_history_step(transaction, identity, step, is_redo, position)?,
            Some(&place) if place == (is_redo, position) => {}
            Some(_) => {
                transaction
                    .execute(
                        "UPDATE history_steps SET stack = ?3, position = ?4
                         WHERE identity = ?1 AND step = ?2",
                        params![
                            identity,
                            id as i64,
                            history_stack_name(is_redo),
                            position as i64
                        ],
                    )
                    .map_err(failed)?;
            }
        }
    }
    Ok(())
}

/// Every step in `snapshot`, as `((identity, id), (is redo, position), step)`.
fn history_rows(
    snapshot: &CampaignProjectSnapshot,
) -> impl Iterator<Item = ((&String, u64), (bool, usize), &HistoryStep)> {
    snapshot.history.iter().flat_map(|(identity, entry)| {
        [(false, &entry.undo), (true, &entry.redo)]
            .into_iter()
            .flat_map(move |(is_redo, steps)| {
                steps
                    .iter()
                    .enumerate()
                    .map(move |(position, step)| ((identity, step.id), (is_redo, position), step))
            })
    })
}

/// Where each step of `snapshot` sits, by `(identity, id)`: what
/// [`SavedProjectState::history_rows`] records once it is written.
fn history_row_map(snapshot: &CampaignProjectSnapshot) -> HistoryRows {
    let mut rows = HistoryRows::new();
    for ((identity, id), place, _) in history_rows(snapshot) {
        // The identity is copied once, for its first step.
        match rows.get_mut(identity.as_str()) {
            Some(steps) => {
                steps.insert(id, place);
            }
            None => {
                rows.insert(identity.clone(), HashMap::from([(id, place)]));
            }
        }
    }
    rows
}

fn history_stack_name(is_redo: bool) -> &'static str {
    if is_redo { "redo" } else { "undo" }
}

fn insert_history_step(
    transaction: &rusqlite::Transaction<'_>,
    identity: &str,
    step: &HistoryStep,
    is_redo: bool,
    position: usize,
) -> Result<(), String> {
    transaction
        .execute(
            "INSERT OR REPLACE INTO history_steps
             (identity, step, stack, position, label, bytes)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                identity,
                step.id as i64,
                history_stack_name(is_redo),
                position as i64,
                step.label,
                step.bytes.as_slice(),
            ],
        )
        .map_err(|error| format!("Could not write project history for {identity}: {error}"))?;
    Ok(())
}

/// Write the project to `path`.
///
/// `on_disk` is what the last successful save left in the overlays table, by
/// identity and digest; overlay rows whose bytes are unchanged are then left
/// alone. Rewriting every overlay meant editing a 4 MiB scenario also rewrote
/// the 105 MiB animation graph stashed beside it. Pass `None` when the file's
/// contents are unknown — every overlay is replaced, as before.
pub(in crate::app) fn save_campaign_project(
    path: &Path,
    snapshot: &CampaignProjectSnapshot,
    on_disk: Option<&SavedProjectState>,
    scope: ProjectScope,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create project folder: {error}"))?;
    }
    let mut connection = Connection::open(path)
        .map_err(|error| format!("Could not open project {}: {error}", path.display()))?;
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS project (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 version INTEGER NOT NULL,
                 game TEXT NOT NULL,
                 source_path TEXT NOT NULL,
                 selected_identity TEXT
             );
             CREATE TABLE IF NOT EXISTS tabs (
                 position INTEGER PRIMARY KEY,
                 identity TEXT NOT NULL UNIQUE,
                 label TEXT NOT NULL,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 floating INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS overlays (
                 identity TEXT PRIMARY KEY,
                 group_tag INTEGER NOT NULL,
                 logical_path TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 package TEXT,
                 bytes BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS history (
                 identity TEXT NOT NULL,
                 stack TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 label TEXT NOT NULL,
                 bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, stack, position)
             );
             -- Keyed by step rather than position, so a stack shifting by
             -- one updates positions instead of rewriting every step's bytes.
             -- Replaces `history`, which older builds wrote and which is still
             -- read, and cleared by the first save that finds rows in it.
             CREATE TABLE IF NOT EXISTS history_steps (
                 identity TEXT NOT NULL,
                 step INTEGER NOT NULL,
                 stack TEXT NOT NULL,
                 position INTEGER NOT NULL,
                 label TEXT NOT NULL,
                 bytes BLOB NOT NULL,
                 PRIMARY KEY (identity, step)
             );
             CREATE TABLE IF NOT EXISTS folders (
                 path TEXT PRIMARY KEY
             );
             -- What a Save As copy was copied from, by the copy's identity.
             -- A table of its own so older builds, which ignore it, still
             -- read the project.
             CREATE TABLE IF NOT EXISTS overlay_origins (
                 identity TEXT PRIMARY KEY,
                 copied_from TEXT NOT NULL
             );",
        )
        .map_err(|error| format!("Could not initialize project database: {error}"))?;
    let transaction = connection
        .transaction()
        .map_err(|error| format!("Could not start project transaction: {error}"))?;
    transaction
        .execute("DELETE FROM project", [])
        .and_then(|_| transaction.execute("DELETE FROM tabs", []))
        .map_err(|error| format!("Could not reset project database: {error}"))?;
    // Overlays are reconciled rather than replaced: drop the ones that are gone,
    // rewrite only the ones whose bytes differ.
    match on_disk {
        Some(on_disk) => {
            for identity in on_disk.overlays.keys() {
                if !snapshot.overlays.contains_key(identity) {
                    transaction
                        .execute(
                            "DELETE FROM overlays WHERE identity = ?1",
                            params![identity],
                        )
                        .map_err(|error| {
                            format!("Could not drop project tag {identity}: {error}")
                        })?;
                }
            }
        }
        None => {
            transaction
                .execute("DELETE FROM overlays", [])
                .map_err(|error| format!("Could not reset project overlays: {error}"))?;
        }
    }
    // A sidecar travels to whoever installs the mod. The author's install path
    // (which often names their account), open tabs and selection are their
    // session, not the mod's. Opening a project whose source path finds no
    // Paks folder falls back to the configured install, then a picker.
    let sidecar = scope == ProjectScope::ModSidecar;
    let source_path = if sidecar {
        String::new()
    } else {
        snapshot.source_path.to_string_lossy().into_owned()
    };
    let selected_identity = if sidecar { None } else { snapshot.selected_identity.as_deref() };
    let tabs: &[CampaignProjectTab] = if sidecar { &[] } else { &snapshot.tabs };
    transaction
        .execute(
            "INSERT INTO project (id, version, game, source_path, selected_identity)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                CAMPAIGN_PROJECT_VERSION,
                snapshot.game,
                source_path,
                selected_identity,
            ],
        )
        .map_err(|error| format!("Could not write project metadata: {error}"))?;
    for (position, tab) in tabs.iter().enumerate() {
        transaction
            .execute(
                "INSERT INTO tabs
                 (position, identity, label, group_tag, logical_path, kind, package, floating)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    position as i64,
                    tab.identity,
                    tab.label,
                    i64::from(tab.group_tag),
                    tab.logical_path,
                    tab.kind.as_str(),
                    tab.package,
                    tab.floating as i64,
                ],
            )
            .map_err(|error| format!("Could not write project tab {}: {error}", tab.label))?;
    }
    for overlay in snapshot.overlays.values() {
        if on_disk
            .is_some_and(|on_disk| on_disk.overlays.get(&overlay.identity) == Some(&overlay.digest))
        {
            continue;
        }
        transaction
            .execute(
                "INSERT OR REPLACE INTO overlays
                 (identity, group_tag, logical_path, kind, package, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    overlay.identity,
                    i64::from(overlay.group_tag),
                    overlay.logical_path,
                    overlay.kind.as_str(),
                    overlay.package,
                    overlay.bytes.as_slice(),
                ],
            )
            .map_err(|error| {
                format!(
                    "Could not write project tag {}: {error}",
                    overlay.logical_path
                )
            })?;
    }
    // History is reconciled by step id. A step's bytes never change once it
    // exists, so only steps new since the last save are written; the rest are
    // moved (an undo stack shifts by one on every edit) or dropped. Keyed by
    // position, every save used to rewrite every step, each a whole tag.
    // Skipped entirely when nothing has changed.
    let history_unchanged =
        on_disk.is_some_and(|on_disk| on_disk.history == snapshot.history_digest());
    if !history_unchanged {
        write_history(&transaction, snapshot, on_disk, scope)?;
    }
    // Replaced wholesale, like folders: a row per copy, and few of those.
    transaction
        .execute("DELETE FROM overlay_origins", [])
        .map_err(|error| format!("Could not reset project tag origins: {error}"))?;
    for overlay in snapshot.overlays.values() {
        if let Some(source) = &overlay.copied_from {
            transaction
                .execute(
                    "INSERT INTO overlay_origins (identity, copied_from) VALUES (?1, ?2)",
                    params![overlay.identity, source],
                )
                .map_err(|error| {
                    format!("Could not write project tag origin {}: {error}", overlay.logical_path)
                })?;
        }
    }
    // Folders are replaced wholesale: the set is a handful of short strings, so
    // reconciling it would cost more than rewriting it. Session scope only —
    // like history, a folder is the author's own organisation, and the sidecar
    // travels to whoever installs the mod.
    transaction
        .execute("DELETE FROM folders", [])
        .map_err(|error| format!("Could not reset project folders: {error}"))?;
    if scope == ProjectScope::Session {
        for folder in &snapshot.folders {
            transaction
                .execute("INSERT INTO folders (path) VALUES (?1)", params![folder])
                .map_err(|error| format!("Could not write project folder {folder}: {error}"))?;
        }
    }
    transaction
        .commit()
        .map_err(|error| format!("Could not commit project database: {error}"))
}

/// Each Save As copy's source identity, by the copy's identity; empty for a
/// project written before the table existed.
fn read_overlay_origins(connection: &Connection) -> Result<Vec<(String, String)>, String> {
    if !table_exists(connection, "overlay_origins")? {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare("SELECT identity, copied_from FROM overlay_origins")
        .map_err(|error| format!("Could not read project copy origins: {error}"))?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|error| format!("Could not query project copy origins: {error}"))?;
    rows.map(|row| row.map_err(|error| format!("Could not decode a project copy origin: {error}")))
        .collect()
}

/// Whether the project database has a table called `name`.
///
/// The optional tables are read only when present, and absence is the one
/// failure that means "an older project". Anything else -- a damaged or locked
/// table -- is an error: read as empty, a copy would lose its origin and the
/// next save would write the loss back.
fn table_exists(connection: &Connection, name: &str) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .map_err(|error| format!("Could not read the project's table list: {error}"))
}

/// Read the pending-folder set, tolerating a project written before the table
/// existed.
///
/// An added table needs no `CAMPAIGN_PROJECT_VERSION` bump: an older build
/// ignores tables it does not know, and the reader accepts every version it
/// lists, so the table being absent is all an older project looks like.
fn read_project_folders(connection: &Connection) -> Result<std::collections::BTreeSet<String>, String> {
    if !table_exists(connection, "folders")? {
        return Ok(Default::default());
    }
    let mut statement = connection
        .prepare("SELECT path FROM folders")
        .map_err(|error| format!("Could not read project folders: {error}"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| format!("Could not query project folders: {error}"))?;
    let mut folders = std::collections::BTreeSet::new();
    for row in rows {
        let path = row.map_err(|error| format!("Could not decode a project folder: {error}"))?;
        if !path.trim().is_empty() {
            folders.insert(path);
        }
    }
    Ok(folders)
}

/// A version 1 project's tag paths, rewritten from `/` to `\`: identities,
/// logical paths and folders. A package is an Unreal path, and keeps its `/`.
fn upgrade_v1_tag_paths(snapshot: &mut CampaignProjectSnapshot) {
    let upgrade = |path: &mut String| *path = path.replace('/', "\\");
    if let Some(selected) = snapshot.selected_identity.as_mut() {
        upgrade(selected);
    }
    for tab in &mut snapshot.tabs {
        upgrade(&mut tab.identity);
        upgrade(&mut tab.logical_path);
    }
    snapshot.overlays = std::mem::take(&mut snapshot.overlays)
        .into_values()
        .map(|mut overlay| {
            upgrade(&mut overlay.identity);
            upgrade(&mut overlay.logical_path);
            if let Some(source) = overlay.copied_from.as_mut() {
                upgrade(source);
            }
            (overlay.identity.clone(), overlay)
        })
        .collect();
    snapshot.history = std::mem::take(&mut snapshot.history)
        .into_iter()
        .map(|(identity, history)| (identity.replace('/', "\\"), history))
        .collect();
    snapshot.folders = std::mem::take(&mut snapshot.folders)
        .into_iter()
        .map(|folder| folder.replace('/', "\\"))
        .collect();
}

pub(in crate::app) fn load_campaign_project(path: &Path) -> Result<CampaignProjectSnapshot, String> {
    load_campaign_project_upgrading(path).map(|(snapshot, _)| snapshot)
}

/// [`load_campaign_project`], and whether the file was an older version upgraded
/// in memory. Opening a project never writes to it; an upgraded one still holds
/// the old spelling on disk, so nothing in it may be taken as already saved.
pub(in crate::app) fn load_campaign_project_upgrading(
    path: &Path,
) -> Result<(CampaignProjectSnapshot, bool), String> {
    let connection = Connection::open(path)
        .map_err(|error| format!("Could not open project {}: {error}", path.display()))?;
    let (version, game, source_path, selected_identity): (i64, String, String, Option<String>) =
        connection
            .query_row(
                "SELECT version, game, source_path, selected_identity FROM project WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .map_err(|error| format!("Could not read project metadata: {error}"))?;
    if version != 1 && version != CAMPAIGN_PROJECT_VERSION {
        return Err(format!(
            "Unsupported Baboon project version {version} (expected {CAMPAIGN_PROJECT_VERSION})"
        ));
    }
    if game != GameId::CampaignEvolved.as_str() {
        return Err(format!("Project is for unsupported game '{game}'"));
    }

    let mut tabs_statement = connection
        .prepare(
            "SELECT identity, label, group_tag, logical_path, kind, package, floating
             FROM tabs ORDER BY position",
        )
        .map_err(|error| format!("Could not read project tabs: {error}"))?;
    let tabs = tabs_statement
        .query_map([], |row| {
            let kind: String = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                kind,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)? != 0,
            ))
        })
        .map_err(|error| format!("Could not query project tabs: {error}"))?
        .map(|row| {
            let (identity, label, group_tag, logical_path, kind, package, floating) =
                row.map_err(|error| format!("Could not decode project tab: {error}"))?;
            let kind = CampaignProjectTagKind::from_str(&kind)
                .ok_or_else(|| format!("Unknown project tag kind '{kind}'"))?;
            Ok(CampaignProjectTab {
                group_tag: stored_group_tag(group_tag, &identity)?,
                identity,
                label,
                logical_path,
                kind,
                package,
                floating,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    drop(tabs_statement);

    let mut overlays_statement = connection
        .prepare("SELECT identity, group_tag, logical_path, kind, package, bytes FROM overlays")
        .map_err(|error| format!("Could not read project tags: {error}"))?;
    let overlays = overlays_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Vec<u8>>(5)?,
            ))
        })
        .map_err(|error| format!("Could not query project tags: {error}"))?
        .map(|row| {
            let (identity, group_tag, logical_path, kind, package, bytes) =
                row.map_err(|error| format!("Could not decode project tag: {error}"))?;
            let kind = CampaignProjectTagKind::from_str(&kind)
                .ok_or_else(|| format!("Unknown project tag kind '{kind}'"))?;
            let group_tag = stored_group_tag(group_tag, &identity)?;
            Ok((
                identity.clone(),
                CampaignProjectOverlay {
                    identity,
                    group_tag,
                    logical_path,
                    kind,
                    package,
                    digest: overlay_digest(&bytes),
                    bytes: Arc::new(bytes),
                    copied_from: None,
                },
            ))
        })
        .collect::<Result<HashMap<_, _>, String>>()?;
    let mut overlays = overlays;
    for (identity, source) in read_overlay_origins(&connection)? {
        if let Some(overlay) = overlays.get_mut(&identity) {
            overlay.copied_from = Some(source);
        }
    }

    // A project written before history existed simply has no table. That is a
    // session with nothing to undo, not a project that fails to open. One
    // written before steps had ids keeps them in `history`, by position; its
    // steps are given fresh ids, and its next save moves them across.
    let mut history = read_history(
        &connection,
        "history_steps",
        "SELECT identity, stack, label, bytes, step FROM history_steps
         ORDER BY identity, stack, position",
    )?;
    if history.is_empty() {
        history = read_history(
            &connection,
            "history",
            "SELECT identity, stack, label, bytes, NULL FROM history
             ORDER BY identity, stack, position",
        )?;
    }

    let folders = read_project_folders(&connection)?;
    let mut snapshot = CampaignProjectSnapshot {
        game,
        source_path: PathBuf::from(source_path),
        selected_identity,
        tabs,
        overlays,
        history,
        folders,
    };
    let upgraded = version == 1;
    if upgraded {
        upgrade_v1_tag_paths(&mut snapshot);
    }
    Ok((snapshot, upgraded))
}

/// A group tag as the project stores it. The writer only ever stores a `u32`
/// widened to `i64`, so anything else is a damaged or hand-edited file, refused
/// rather than wrapped into some other group.
fn stored_group_tag(value: i64, identity: &str) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| format!("Project tag {identity} has an invalid group tag {value}"))
}

/// Read history rows as `(identity, stack, label, bytes, step id or NULL)`.
/// A missing table reads as no history.
fn read_history(
    connection: &Connection,
    table: &str,
    query: &str,
) -> Result<BTreeMap<String, TagHistory>, String> {
    let mut history: BTreeMap<String, TagHistory> = BTreeMap::new();
    if !table_exists(connection, table)? {
        return Ok(history);
    }
    let mut statement = connection
        .prepare(query)
        .map_err(|error| format!("Could not read project history: {error}"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|error| format!("Could not query project history: {error}"))?;
    for row in rows {
        let (identity, stack, label, bytes, id) =
            row.map_err(|error| format!("Could not decode project history: {error}"))?;
        let bytes = Arc::new(bytes);
        let snapshot = match id {
            Some(id) => {
                let id = u64::try_from(id)
                    .map_err(|_| format!("Project history for {identity} has an invalid step id {id}"))?;
                crate::app::Snapshot::restored(id, bytes, label)
            }
            None => crate::app::Snapshot::restored(crate::app::next_snapshot_id(), bytes, label),
        };
        let step = HistoryStep {
            id: snapshot.id,
            label: snapshot.label,
            bytes: snapshot.bytes,
        };
        let entry = history.entry(identity).or_default();
        match stack.as_str() {
            "undo" => entry.undo.push(step),
            "redo" => entry.redo.push(step),
            // A stack name this build does not know is skipped rather than
            // guessed at: restoring a step onto the wrong stack would undo
            // in the wrong direction.
            _ => {}
        }
    }
    Ok(history)
}

/// Take the lock that keeps a project's writes in order.
///
/// It guards no data, only the order of writes, so a writer that panicked
/// while holding it left nothing half-updated behind it: each write is its
/// own transaction. Refusing a poisoned lock, as it used to be, turned one
/// panicking autosave into every later checkpoint failing for the session.
fn lock_campaign_project_writer(lock: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One autosave of a project's recovery file, for
/// [`write_campaign_project_in_background`].
struct CampaignProjectWrite {
    revision: u64,
    path: PathBuf,
    fingerprint: Vec<u8>,
    snapshot: CampaignProjectSnapshot,
    on_disk: Option<SavedProjectState>,
    write_lock: Arc<Mutex<()>>,
    latest_write_revision: Arc<AtomicU64>,
}

/// Write a project autosave off the UI thread and report it with
/// `CampaignProjectSaved`, which clears the save in flight.
///
/// It goes through `spawn_worker` so that a write that panics still reports:
/// on a bare thread it sent nothing, and the save in flight that refuses
/// every later autosave was never cleared.
fn write_campaign_project_in_background(
    tx: &std::sync::mpsc::Sender<WorkerMessage>,
    ctx: &egui::Context,
    write: CampaignProjectWrite,
) {
    let CampaignProjectWrite {
        revision,
        path,
        fingerprint,
        snapshot,
        on_disk,
        write_lock,
        latest_write_revision,
    } = write;
    let (panic_path, panic_fingerprint) = (path.clone(), fingerprint.clone());
    spawn_worker(
        tx,
        ctx,
        move || {
            let result = {
                let _guard = lock_campaign_project_writer(&write_lock);
                if latest_write_revision.load(Ordering::SeqCst) != revision {
                    Ok(())
                } else {
                    save_campaign_project(&path, &snapshot, on_disk.as_ref(), ProjectScope::Session)
                }
            };
            WorkerMessage::CampaignProjectSaved {
                revision,
                path,
                fingerprint,
                result,
            }
        },
        move |error| WorkerMessage::CampaignProjectSaved {
            revision,
            path: panic_path,
            fingerprint: panic_fingerprint,
            result: Err(format!("Saving the project failed: {error}")),
        },
    );
}

fn logical_path_from_display(display_path: &str) -> String {
    tag_path::without_extension(display_path)
        .trim_matches(tag_path::SEPARATOR)
        .to_ascii_lowercase()
}

/// The identity an older build gave a container tag whose name has a dot in
/// it, or `None` where it is the same as today's.
///
/// Container tags are named without an extension, and the display path used
/// to be made by cutting at the name's last dot: `levels/v1.2/bitmaps/rock`
/// displayed as `levels/v1.bitmap`, so its identity was `…:levels/v1`. Project
/// files written then still hold that identity (`…:levels\v1` once upgraded
/// to version 2).
fn legacy_campaign_identity(entry: &TagEntry) -> Option<String> {
    if !matches!(entry.location, TagEntryLocation::Container { .. }) {
        return None;
    }
    let (_, logical_path, _, _) = campaign_entry_project_parts(entry)?;
    let (stem, _) = logical_path.rsplit_once('.')?;
    let stem = stem.trim_matches(tag_path::SEPARATOR);
    (!stem.is_empty()).then(|| format!("{:08x}:{stem}", entry.group_tag))
}

pub(in crate::app) fn campaign_entry_project_parts(
    entry: &TagEntry,
) -> Option<(String, String, CampaignProjectTagKind, Option<String>)> {
    campaign_entry_project_parts_with(entry, None)
}

/// Identity, logical path, kind and package for one Campaign Evolved entry.
///
/// `authored_package` is the canonical `/Game/…` path of a copy **Baboon
/// itself** put into a container, taken from the duplicate ledger. Without it
/// a duplicate is indistinguishable from a tag the game shipped — it mounts as
/// an ordinary `TagEntryLocation::Container` and nothing in the container
/// records who wrote it — so it filed as `Existing` and an export built a
/// field override against a package that only exists inside the mod it was
/// copied into. With it, the copy is what it actually is: new content, with
/// its own package identity, that an export writes whole.
pub(in crate::app) fn campaign_entry_project_parts_with(
    entry: &TagEntry,
    authored_package: Option<String>,
) -> Option<(String, String, CampaignProjectTagKind, Option<String>)> {
    let logical_path = logical_path_from_display(&entry.display_path);
    let (kind, package) = match (&entry.location, authored_package) {
        (TagEntryLocation::Container { .. }, Some(package)) => {
            (CampaignProjectTagKind::New, Some(package))
        }
        (TagEntryLocation::Container { .. }, None) => (CampaignProjectTagKind::Existing, None),
        (TagEntryLocation::NewContainer { package, .. }, _) => {
            (CampaignProjectTagKind::New, Some(package.clone()))
        }
        _ => return None,
    };
    let identity = campaign_project_identity(entry.group_tag, &entry.display_path);
    Some((identity, logical_path, kind, package))
}

/// The identity a Campaign Evolved tag's overlay is filed under in its
/// project: its group and logical path. Built from these two alone so a tag
/// no longer in the source (deleted, or its container unmounted) can still
/// be found.
pub(in crate::app) fn campaign_project_identity(group_tag: u32, display_path: &str) -> String {
    format!("{group_tag:08x}:{}", logical_path_from_display(display_path))
}

impl Baboon {
    /// The canonical package path of a container entry Baboon authored, or
    /// `None` for one the game ships.
    ///
    /// Answered from the duplicate ledger, which is the only persistent record
    /// that a copy was made and is already what gates deletion. Resolved by the
    /// container's `.utoc` path and the payload's own path, so a copy stays
    /// recognisable across remounts that reorder the container list.
    pub(in crate::app) fn authored_package_for_entry(
        &self,
        kit: usize,
        entry: &TagEntry,
    ) -> Option<String> {
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return None;
        };
        let source = self.model.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        let utoc = &containers.get(*container)?.utoc_path;
        self.tag_ops.created_tags
            .find(utoc, rel_path)
            .map(|record| record.package_path.clone())
    }

    /// Give a freshly restored document the undo history the project kept for
    /// it, if any is still waiting.
    ///
    /// Called wherever a document appears during a restore — the synchronous
    /// path for a stashed edit, and the worker result for a tab that had to be
    /// read back off disk. Taking the history rather than copying it means a
    /// document reopened later in the same session does not get a second, stale
    /// copy of it.
    pub(in crate::app) fn apply_pending_history(&mut self, kit: usize, key: &str) {
        let Some(history) = self.model.kits[kit].restore.pending_history.remove(key) else {
            return;
        };
        // A live journal is what capture reads from now on, so the adopted copy is
        // retired. Keeping it would carry rows this session goes on to discard.
        if let Some(identity) = self.model.kits[kit].restore.pending_history_identity.remove(key)
            && let Some(project) = self.model.kits[kit].project.active.as_mut()
        {
            project.awaiting_restore_history.remove(&identity);
        }
        let Some(document) = self.model.kits[kit].parsed_tags.get_mut(key) else {
            return;
        };
        let steps = |steps: Vec<HistoryStep>| {
            steps
                .into_iter()
                .map(|step| crate::app::Snapshot::restored(step.id, step.bytes, step.label))
                .collect::<Vec<_>>()
        };
        document
            .journal
            .restore(steps(history.undo), steps(history.redo));
        document.note_history_replaced();
    }

    /// Stash a tag Baboon just wrote into a container as new content.
    ///
    /// A duplicate is registered as a *clean* document — the copy really is on
    /// disk, so flagging it dirty would claim an unsaved change that does not
    /// exist — and only dirty documents are captured. Without this the copy is
    /// invisible to Export Mod until it is edited, and a mod exported under a
    /// different name would silently leave it behind.
    pub(in crate::app) fn stash_authored_tag(
        &mut self,
        kit: usize,
        entry: &TagEntry,
        package: String,
        bytes: Vec<u8>,
        now: f64,
    ) {
        let Some((identity, logical_path, kind, package)) =
            campaign_entry_project_parts_with(entry, Some(package))
        else {
            return;
        };
        self.ensure_campaign_project(kit, now);
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return;
        };
        project.overlays.insert(
            identity.clone(),
            CampaignProjectOverlay {
                identity,
                group_tag: entry.group_tag,
                logical_path,
                kind,
                package,
                digest: overlay_digest(&bytes),
                bytes: Arc::new(bytes),
                copied_from: copied_from_of(entry),
            },
        );
    }

    fn ensure_campaign_project(&mut self, kit: usize, now: f64) {
        // A held project open is deciding what becomes of the recovery file;
        // adopting it now would settle the question behind the user's back.
        if !self.model.current_source_is_campaign_project_capable(kit)
            || self.model.kits[kit].project.active.is_some()
            || self.model.kits[kit].project.held_open.is_some()
        {
            return;
        }
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        let path = campaign_recovery_path(root.as_deref());
        // Adopt the recovery file already sitting at this path rather than
        // starting empty. It holds this very source's stashed edits, and it is
        // keyed by a hash of the source root, so a file being there at all
        // means it belongs to this install.
        //
        // Starting fresh made the file write-only: the first autosave, within
        // a second of the source mounting, overwrote everything stashed in
        // earlier sessions. Only a session restore or File > Open Baboon
        // Project ever read one back.
        let mut recovery_writable = true;
        let restored = match load_campaign_project_upgrading(&path) {
            // A snapshot recorded for a different source would mean a hash
            // collision; ignore it rather than serve one install's edits to
            // another.
            Ok((snapshot, upgraded))
                if root
                    .as_deref()
                    .is_none_or(|root| snapshot.source_path == root) =>
            {
                Some((snapshot, upgraded))
            }
            // Everything else is a file we could not adopt, and it holds this
            // source's stashed edits. Starting fresh used to be the same as
            // deleting them: the first autosave replaced the file wholesale.
            outcome => {
                let reason = match outcome {
                    Ok(_) => "it records a different source".to_owned(),
                    Err(error) => error,
                };
                match set_recovery_file_aside(&path, now) {
                    SetAside::Nothing => None,
                    SetAside::Moved(kept) => {
                        self.model.status = format!(
                            "Could not read this workspace's stashed edits ({reason}). They are kept at {}, and nothing will overwrite that file.",
                            kept.display()
                        );
                        None
                    }
                    SetAside::Blocked => {
                        recovery_writable = false;
                        self.model.status = format!(
                            "Could not read the stashed edits at {}, and could not move that file aside: autosave is off for this workspace until it is repaired or deleted.",
                            path.display()
                        );
                        None
                    }
                }
            }
        };
        self.model.kits[kit].project.active = Some(match &restored {
            // The file still holds an older version's rows: the first save
            // rewrites all of it rather than reconciling against it.
            Some((snapshot, true)) => ActiveCampaignProject {
                saved_digests: None,
                last_saved_fingerprint: Vec::new(),
                ..ActiveCampaignProject::adopted(path, snapshot, now)
            },
            Some((snapshot, false)) => ActiveCampaignProject::adopted(path, snapshot, now),
            None => ActiveCampaignProject::fresh(path, now),
        });
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.recovery_writable = recovery_writable;
        }
        self.rekey_legacy_overlays(kit);
        let restored = restored.map(|(snapshot, _)| snapshot);
        // Folders the user made last session. Nothing else brings them back:
        // they are not in any pak, so the mount cannot re-derive them.
        if let Some(folders) = restored.as_ref().map(|snapshot| snapshot.folders.clone()) {
            self.adopt_project_container_folders(kit, folders);
        }
        if let Some(count) = restored
            .as_ref()
            .map(|snapshot| snapshot.overlays.len())
            .filter(|count| *count > 0)
        {
            self.model.status = format!(
                "Restored {count} stashed modification(s) from this workspace's last session"
            );
        }
        // The undo trails the same file carried. `adopted()` recorded their rows
        // as on-disk, so anything capture cannot see would be deleted; staging is
        // what gets them back into the documents that do open.
        self.stage_awaiting_restore_history(kit);
    }

    /// File every overlay and adopted undo trail that an older build stored
    /// under a legacy identity (see `legacy_campaign_identity`) under its
    /// tag's current identity instead.
    ///
    /// Only the identity lookup knows the legacy form. Everything that goes by
    /// key (opening the tag, Delete Stashed Edits, the close prompt's count)
    /// builds the current identity and missed such an overlay, and the next
    /// capture then stashed a second one beside it that resolved to the same
    /// tag. Moved once, at adoption, those lookups can stay exact. The file
    /// still holds the old rows, so its next write replaces every row.
    fn rekey_legacy_overlays(&mut self, kit: usize) {
        let Some(project) = self.model.kits[kit].project.active.as_ref() else {
            return;
        };
        let identities: Vec<String> = project
            .overlays
            .keys()
            .chain(project.awaiting_restore_history.keys())
            .cloned()
            .collect();
        let mut moves = Vec::new();
        for identity in identities {
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, &entry);
            let Some((current, logical_path, ..)) = campaign_entry_project_parts_with(&entry, authored)
            else {
                continue;
            };
            if current != identity {
                moves.push((identity, current, logical_path));
            }
        }
        if moves.is_empty() {
            return;
        }
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return;
        };
        for (legacy, current, logical_path) in moves {
            // One already filed under the current identity was written by a
            // newer build, after the legacy one, so it is the one kept.
            if let Some(mut overlay) = project.overlays.remove(&legacy)
                && !project.overlays.contains_key(&current)
            {
                overlay.identity.clone_from(&current);
                overlay.logical_path = logical_path;
                project.overlays.insert(current.clone(), overlay);
            }
            if let Some(history) = project.awaiting_restore_history.remove(&legacy) {
                project.awaiting_restore_history.entry(current).or_insert(history);
            }
        }
        project.saved_digests = None;
    }

    /// Put adopted undo trails where `apply_pending_history` can reach them.
    ///
    /// A trail is keyed in the file by project identity and applied by document
    /// key, and that key only exists once the source has listed the entry -- while
    /// the recovery file is adopted the moment the source mounts. An identity that
    /// cannot be resolved yet stays in `awaiting_restore_history`, which is also
    /// what holds its rows through a capture; this is retried from the autosave
    /// tick, so it lands as soon as the index does.
    fn stage_awaiting_restore_history(&mut self, kit: usize) {
        let awaiting: Vec<(String, TagHistory)> = self
            .model
            .kits[kit]
            .project
            .active
            .as_ref()
            .map(|project| {
                project
                    .awaiting_restore_history
                    .iter()
                    .map(|(identity, history)| (identity.clone(), history.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if awaiting.is_empty() {
            return;
        }
        for (identity, history) in awaiting {
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) else {
                continue;
            };
            self.model.kits[kit]
                .restore
                .pending_history
                .insert(entry.key.clone(), history);
            self.model.kits[kit]
                .restore
                .pending_history_identity
                .insert(entry.key, identity);
        }
    }

    /// Put stashed new tags back into the browser.
    ///
    /// Runs until each queued overlay is either placed or already there. An
    /// overlay is left queued while the source is still loading -- the names and
    /// the template container are read from it -- and dropped once it resolves,
    /// so a tag adopted by `File > Open Baboon Project`, which registers them
    /// itself, is not registered twice.
    ///
    /// Scoped to the focused kit: registration writes through the active source.
    /// A background kit's queue waits until that kit is focused, which is before
    /// anything can be exported from it.
    fn adopt_pending_new_overlays(&mut self, kit: usize) {
        if kit != self.model.active
            || self.model.kits[kit]
                .project.active
                .as_ref()
                .is_none_or(|project| project.pending_new_overlays.is_empty())
        {
            return;
        }
        let queued = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.pending_new_overlays.clone())
            .unwrap_or_default();
        let mut adopted = 0usize;
        let mut still_pending = Vec::new();
        let mut failed = Vec::new();
        for overlay in queued {
            if self
                .model.campaign_entry_for_identity(kit, &overlay.identity)
                .is_some()
            {
                continue;
            }
            // Only "not yet" stays queued. A failure used to stay queued too,
            // and this runs every frame: one overlay that could never be placed
            // redid the entry scans and the tag parse every frame, for good.
            // Its bytes stay stashed in the project either way.
            let (entry, tag) = match self.model.new_overlay_entry(kit, &overlay) {
                OverlayAdoption::Ready(entry, tag) => (entry, tag),
                OverlayAdoption::NotYet => {
                    still_pending.push(overlay);
                    continue;
                }
                OverlayAdoption::Failed(reason) => {
                    failed.push(format!("{}: {reason}", overlay.logical_path));
                    continue;
                }
            };
            let key = entry.key.clone();
            self.stash_in_memory_tag(entry, *tag);
            // The document was parsed from the overlay's own bytes, so the
            // project already holds its serialization -- recording that spares
            // the next autosave from writing every adopted tag out again.
            if let Some(revision) = self.model.kits[kit]
                .parsed_tags
                .get(&key)
                .map(|document| document.content_stamp())
                && let Some(project) = self.model.kits[kit].project.active.as_mut() {
                    project.captured_revisions.insert(key, revision);
                }
            adopted += 1;
        }
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.pending_new_overlays = still_pending;
        }
        // One line for both, so a failure does not hide what was restored.
        let restored =
            format!("Restored {adopted} stashed new tag(s) from this workspace's last session");
        let lost = |could: &str| {
            format!(
                "{could} not restore {} stashed new tag(s) (still saved in the project): {}",
                failed.len(),
                failed.join("; ")
            )
        };
        match (adopted > 0, failed.is_empty()) {
            (true, true) => self.model.status = restored,
            (true, false) => self.model.status = format!("{restored}; {}", lost("could")),
            (false, false) => self.model.status = lost("Could"),
            (false, true) => {}
        }
    }

    /// This kit's project as it stands, or why one tag of it would not
    /// serialize. Saving, checkpoints and export take it whole or not at all;
    /// autosave goes on without the failing tag (see
    /// [`Self::capture_campaign_project_past_failures`]).
    pub(in crate::app) fn capture_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
    ) -> Result<Option<CampaignProjectSnapshot>, String> {
        let mut failures = Vec::new();
        let snapshot = self.capture_campaign_project_past_failures(kit, now, &mut failures)?;
        if !failures.is_empty() {
            return Err(failures.join("; "));
        }
        Ok(snapshot)
    }

    /// [`Self::capture_campaign_project`], going on past a document that
    /// will not serialize: its overlay keeps the bytes it last captured, and
    /// why it failed goes into `failures`. One bad tag used to stop every
    /// other tag's edits reaching the recovery file, and each retry
    /// serialized again every document it reached before the bad one.
    pub(in crate::app) fn capture_campaign_project_past_failures(
        &mut self,
        kit: usize,
        now: f64,
        failures: &mut Vec<String>,
    ) -> Result<Option<CampaignProjectSnapshot>, String> {
        // This kit's source, not the active one: autosave runs for every kit.
        let Some(source) = self.model.kits[kit].source.as_ref() else {
            return Ok(None);
        };
        let TagSource::IoStoreContainerSet { root, .. } = &source.source else {
            return Ok(None);
        };
        let source_path = root.clone();
        let game = source
            .game
            .unwrap_or(GameId::CampaignEvolved)
            .as_str()
            .to_owned();
        self.ensure_campaign_project(kit, now);
        // The source may have listed entries since the file was adopted, which is
        // what makes an adopted trail applyable to a document.
        self.stage_awaiting_restore_history(kit);
        let mut overlays = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.overlays.clone())
            .unwrap_or_default();

        // What each dirty document's bytes were captured from last time, so a
        // document nobody has touched since is carried over instead of being
        // serialized again. Autosave runs twice a second whether or not
        // anything was edited, and a stashed 105 MiB animation graph costs
        // ~100 ms to write out.
        let captured = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.captured_revisions.clone())
            .unwrap_or_default();
        let mut now_captured: HashMap<String, (u64, u64)> = HashMap::new();
        for (key, document) in &self.model.kits[kit].parsed_tags {
            if !document.dirty.is_set() {
                // Captured dirty last time and clean now: undone back to how it
                // was loaded, or saved into its container. The overlay holds
                // the edit that is gone, and left there it would mark the tag
                // modified, go into Export Mod and come back on the next
                // launch. A tag the game ships drops it; a copy Baboon wrote
                // keeps one, since that is what puts it in Export Mod, but with
                // the bytes the document now matches.
                if captured.contains_key(key)
                    && let Some(entry) = self.model.entry_for_key_in(kit, key)
                    && matches!(entry.location, TagEntryLocation::Container { .. })
                {
                    let authored = self.authored_package_for_entry(kit, entry);
                    if let Some((identity, logical_path, kind, package)) =
                        campaign_entry_project_parts_with(entry, authored)
                    {
                        match kind {
                            CampaignProjectTagKind::Existing => {
                                overlays.remove(&identity);
                            }
                            CampaignProjectTagKind::New => {
                                let bytes = match document.tag.write_to_bytes() {
                                    Ok(bytes) => bytes,
                                    Err(error) => {
                                        failures.push(format!(
                                            "Could not serialize {}: {error}",
                                            entry.display_path
                                        ));
                                        continue;
                                    }
                                };
                                overlays.insert(
                                    identity.clone(),
                                    CampaignProjectOverlay {
                                        identity,
                                        group_tag: entry.group_tag,
                                        logical_path,
                                        kind,
                                        package,
                                        digest: overlay_digest(&bytes),
                                        bytes: Arc::new(bytes),
                                        copied_from: copied_from_of(entry),
                                    },
                                );
                            }
                        }
                    }
                }
                continue;
            }
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, entry);
            let Some((identity, logical_path, kind, package)) =
                campaign_entry_project_parts_with(entry, authored)
            else {
                continue;
            };
            let revision = document.content_stamp();
            if captured.get(key) == Some(&revision) && overlays.contains_key(&identity) {
                now_captured.insert(key.clone(), revision);
                continue;
            }
            // Not recorded as captured until it is, so the next capture tries
            // it again rather than carrying its stale overlay as current.
            let bytes = match document.tag.write_to_bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    failures.push(format!("Could not serialize {}: {error}", entry.display_path));
                    continue;
                }
            };
            now_captured.insert(key.clone(), revision);
            overlays.insert(
                identity.clone(),
                CampaignProjectOverlay {
                    identity,
                    group_tag: entry.group_tag,
                    logical_path,
                    kind,
                    package,
                    digest: overlay_digest(&bytes),
                    bytes: Arc::new(bytes),
                    copied_from: copied_from_of(entry),
                },
            );
        }

        // Floating tabs are gone with the tab rack — the tiles tree is the
        // whole open set now, so nothing is recorded as floating.
        let mut tabs = Vec::new();
        for key in &self.model.kits[kit].open_tabs {
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let authored = self.authored_package_for_entry(kit, entry);
            let Some((identity, logical_path, kind, package)) =
                campaign_entry_project_parts_with(entry, authored)
            else {
                continue;
            };
            tabs.push(CampaignProjectTab {
                identity,
                label: entry.display_path.clone(),
                group_tag: entry.group_tag,
                logical_path,
                kind,
                package,
                floating: false,
            });
        }
        let selected_identity = self.model.kits[kit].selected_key.as_ref().and_then(|key| {
            self.model.entry_for_key_in(kit, key)
                .and_then(campaign_entry_project_parts)
                .map(|(identity, _, _, _)| identity)
        });
        // Every open document's undo trail, not just the edited ones: a tag
        // whose edits were undone back to the original is still a tag whose
        // history the user may want on the other side of a restart.
        let mut history: BTreeMap<String, TagHistory> = BTreeMap::new();
        for (key, document) in &self.model.kits[kit].parsed_tags {
            let (undo, redo) = document.journal.stacks();
            if undo.is_empty() && redo.is_empty() {
                continue;
            }
            let Some(entry) = self.model.entry_for_key_in(kit, key) else {
                continue;
            };
            let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
                continue;
            };
            let step = |snapshot: &crate::app::Snapshot| HistoryStep {
                id: snapshot.id,
                label: snapshot.label.clone(),
                // Shared with the journal rather than copied — this runs twice
                // a second.
                bytes: snapshot.bytes.clone(),
            };
            history.insert(
                identity,
                TagHistory {
                    undo: undo.iter().map(step).collect(),
                    redo: redo.iter().map(step).collect(),
                    revision: document.journal.revision(),
                },
            );
        }
        // Trails the file has and no open document does: a tag the user has not
        // clicked since the restart still has its history, and leaving it out of
        // the snapshot is what made the next autosave delete it.
        if let Some(project) = self.model.kits[kit].project.active.as_ref() {
            for (identity, entry) in &project.awaiting_restore_history {
                history
                    .entry(identity.clone())
                    .or_insert_with(|| entry.clone());
            }
        }
        trim_history_for_disk(&mut history, HISTORY_STEP_LIMIT, HISTORY_BYTE_BUDGET);
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.overlays.clone_from(&overlays);
            project.captured_revisions = now_captured;
        }
        Ok(Some(CampaignProjectSnapshot {
            game,
            source_path,
            selected_identity,
            tabs,
            overlays,
            history,
            folders: self.model.kits[kit].pending_container_folders.clone(),
        }))
    }

    /// Refresh this kit's set of modified tags if anything has changed since it
    /// was last built.
    ///
    /// The signature is the identity of everything that would land in the set:
    /// the dirty documents' keys and the stashed overlays' identities, and the
    /// kit's generation for the entries they resolve against. The first two are
    /// small — a handful of entries — so building and comparing it every frame
    /// is far cheaper than the entry lookups the rebuild performs.
    pub(in crate::app) fn refresh_modified_tags(&mut self, kit: usize) {
        // This runs every frame, so the signature is a hash over borrowed
        // keys rather than a sorted copy of every one of them.
        let signature = Some(modified_signature(
            self.model.kits[kit]
                .parsed_tags
                .iter()
                .filter(|(_, document)| document.dirty.is_set())
                .map(|(key, _)| key.as_str()),
            self.model.kits[kit]
                .project
                .active
                .as_ref()
                .into_iter()
                .flat_map(|project| project.overlays.keys().map(String::as_str)),
            // The set maps keys to entries, so a new entry set can resolve
            // keys the old one could not, with the keys themselves unchanged.
            // Every change to the entry set bumps the generation.
            self.model.kits[kit].generation,
        ));
        if signature == self.views[self.model.kits[kit].id].browser.modified_signature {
            return;
        }
        let mut modified = ModifiedTags::default();
        let dirty_keys: Vec<String> = self.model.kits[kit]
            .parsed_tags
            .iter()
            .filter(|(_, document)| document.dirty.is_set())
            .map(|(key, _)| key.clone())
            .collect();
        for key in dirty_keys {
            if let Some(entry) = self.model.entry_for_key_in(kit, &key) {
                modified.insert(entry);
            }
        }
        // Stashed tags need not be open, so they are resolved from the project
        // rather than from the open documents.
        let identities: Vec<String> = self.model.kits[kit]
            .project.active
            .as_ref()
            .map(|project| project.overlays.keys().cloned().collect())
            .unwrap_or_default();
        for identity in identities {
            if let Some(entry) = self.model.campaign_entry_for_identity(kit, &identity) {
                modified.insert(&entry);
            }
        }
        self.views[self.model.kits[kit].id].browser.modified_tags = std::sync::Arc::new(modified);
        self.views[self.model.kits[kit].id].browser.modified_signature = signature;
    }

    /// Forget one tag's stashed overlay, so the tag reads as its source has it
    /// again. Returns whether anything was stashed for it.
    ///
    /// Overlays are otherwise only ever inserted: without this, clearing a
    /// document's dirty flag left the edited bytes in the project and reopening
    /// the tag brought them straight back.
    pub(in crate::app) fn forget_campaign_overlay(&mut self, kit: usize, key: &str) -> bool {
        let Some(entry) = self.model.entry_for_key_in(kit, key).cloned() else {
            return false;
        };
        let Some((identity, ..)) = campaign_entry_project_parts(&entry) else {
            return false;
        };
        self.model.kits[kit]
            .project.active
            .as_mut()
            .is_some_and(|project| project.overlays.remove(&identity).is_some())
    }

    /// Throw away what this kit's project holds for one tag the user is
    /// discarding: its stashed overlay, and any undo trail adopted from the
    /// recovery file that has not reached a journal yet. Returns whether there
    /// was an overlay.
    ///
    /// The trail matters because the tag reloads as the game ships it: handed
    /// that document, `apply_pending_history` would put the discarded edits back
    /// one Undo away, and capture would carry them on into the file. A rename or
    /// a delete forgets only the overlay (`forget_campaign_overlay`); a rename
    /// moves the trail to the new key instead.
    pub(in crate::app) fn discard_campaign_stash_for(&mut self, kit: usize, key: &str) -> bool {
        let identity = self
            .model
            .entry_for_key_in(kit, key)
            .and_then(campaign_entry_project_parts)
            .map(|(identity, ..)| identity);
        let had_overlay = self.forget_campaign_overlay(kit, key);
        let restore = &mut self.model.kits[kit].restore;
        restore.pending_history.remove(key);
        let staged = restore.pending_history_identity.remove(key);
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            for identity in identity.iter().chain(staged.iter()) {
                project.awaiting_restore_history.remove(identity);
            }
        }
        had_overlay
    }

    /// Forget every stashed overlay in this kit's project, and every adopted undo
    /// trail not yet in a journal, returning how many tags were carrying an
    /// overlay. The trails go for the reason [`Self::discard_campaign_stash_for`]
    /// gives for one tag.
    pub(in crate::app) fn forget_all_campaign_overlays(&mut self, kit: usize) -> usize {
        let restore = &mut self.model.kits[kit].restore;
        restore.pending_history.clear();
        restore.pending_history_identity.clear();
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return 0;
        };
        project.awaiting_restore_history.clear();
        let count = project.overlays.len() + project.pending_new_overlays.len();
        project.overlays.clear();
        // New tags still waiting to be placed are stash too: left here, the
        // next tick placed them again into the workspace just cleared.
        project.pending_new_overlays.clear();
        count
    }

    /// Throw away everything this workspace has not written into the game:
    /// every stashed overlay and every unsaved document. The tags then reload
    /// exactly as the game ships them.
    pub(in crate::app) fn clear_campaign_stash(&mut self, kit: usize, ctx: &egui::Context) {
        self.focus_kit(kit);
        let stashed = self.forget_all_campaign_overlays(kit);
        // A new tag's document is its only copy, so dropping it below leaves
        // its browser row (and tab) pointing at nothing, which then fails to
        // load. Those rows go with their documents, before the tabs are
        // reopened.
        let new_tags: Vec<String> = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| {
                source
                    .entries
                    .iter()
                    .filter(|entry| matches!(entry.location, TagEntryLocation::NewContainer { .. }))
                    .map(|entry| entry.key.clone())
                    .collect()
            })
            .unwrap_or_default();
        for key in &new_tags {
            self.forget_new_container_entry(kit, key);
        }
        let open = self.model.kits[kit].open_tabs.clone();
        // Every parsed document goes, not just the dirty ones: a document
        // opened from the project reads clean while still holding the stashed
        // bytes, so keeping it would put the edits straight back.
        {
            let kit_state = &mut self.model.kits[kit];
            let view = &mut self.views[kit_state.id];
            kit_state.parsed_tags.clear();
            kit_state.loading_tags.clear();
            view.caches.bitmap_previews.clear();
            view.caches.model_previews.clear();
            view.find_filter_applied.clear();
            view.edit_buffers.clear();
        }
        let now = ctx.input(|input| input.time);
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.status = format!("Could not update the Campaign Evolved project: {error}");
            return;
        }
        for key in open {
            self.select_entry(key, &ctx.clone());
        }
        self.model.status = match stashed {
            0 => "Cleared this workspace's unsaved modifications".to_owned(),
            1 => "Cleared 1 stashed modification".to_owned(),
            n => format!("Cleared {n} stashed modifications"),
        };
    }

    /// Whether this kit's recovery file must not be written at all: it could be
    /// neither read nor moved aside when the project was adopted, so it holds
    /// stashed edits nobody has in memory and any write would delete them. Every
    /// path that writes the recovery file asks this -- the autosave tick and every
    /// checkpoint (tab close, kit switch, export, clear stash, project open) -- so
    /// none of them can be the one that forgets. Cleared only when the project is
    /// adopted again, on the next source load.
    fn recovery_write_blocked(&self, kit: usize) -> bool {
        self.model.kits[kit]
            .project
            .active
            .as_ref()
            .is_some_and(|project| !project.recovery_writable)
    }

    /// Record the session file after a project save, saying so when it
    /// fails: a session that silently stops being recorded reopens an older
    /// set of workspaces after the next crash.
    fn record_last_session(&mut self) {
        if let Some(session) = self.current_session_state()
            && let Err(error) = save_last_session(&session)
        {
            self.model.status = format!("The session could not be recorded: {error}");
        }
    }

    pub(in crate::app) fn checkpoint_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
    ) -> Result<bool, String> {
        if self.recovery_write_blocked(kit) {
            return Ok(false);
        }
        let Some(snapshot) = self.capture_campaign_project(kit, now)? else {
            return Ok(false);
        };
        let fingerprint = snapshot.fingerprint();
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return Ok(false);
        };
        if fingerprint == project.last_saved_fingerprint && project.recovery_path.is_file() {
            project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            return Ok(false);
        }
        project.revision = project.revision.wrapping_add(1);
        let revision = project.revision;
        project
            .latest_write_revision
            .store(revision, Ordering::SeqCst);
        // A background autosave may be mid-write. Taking the marker is what
        // discards its result: `handle_campaign_project_saved` matches on
        // `save_in_flight`, so its `CampaignProjectSaved` is dropped and
        // `saved_digests` is never told what those bytes were.
        let in_flight = project.save_in_flight.take();
        project.pending_digests = None;
        let write_lock = project.write_lock.clone();
        let _write_guard = lock_campaign_project_writer(&write_lock);
        // Which is why a checkpoint that waited for that write cannot reconcile
        // against `saved_digests`: it still describes the file as it was *before*
        // the write it just let finish. Two ways to be wrong, both silent -- a row
        // that write added and this snapshot drops is not in `on_disk`, so nothing
        // deletes it and it survives every later save; and an overlay whose bytes
        // this snapshot gives back the pre-write digest is skipped as unchanged,
        // leaving the file holding the other snapshot's bytes. Reconciling against
        // nothing costs one full rewrite of a few hundred kilobytes, on a path the
        // user takes when closing something.
        let on_disk = if in_flight.is_some() {
            None
        } else {
            project.saved_digests.clone()
        };
        save_campaign_project(
            &project.recovery_path,
            &snapshot,
            on_disk.as_ref(),
            ProjectScope::Session,
        )?;
        project.saved_digests = Some(snapshot.digests());
        project.last_saved_fingerprint = fingerprint;
        project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
        // The file is writable again, so the backoff a run of failed autosaves
        // built up no longer applies.
        project.failed_writes = 0;
        self.record_last_session();
        Ok(true)
    }

    /// Autosave every kit's project, not just the focused one — a project left
    /// in a background workspace must keep checkpointing or its edits are the
    /// ones lost to a crash.
    pub(in crate::app) fn maybe_autosave_campaign_projects(&mut self, ctx: &egui::Context) {
        for kit in 0..self.model.kits.len() {
            self.maybe_autosave_campaign_project(kit, ctx);
        }
    }

    fn maybe_autosave_campaign_project(&mut self, kit: usize, ctx: &egui::Context) {
        if !self.model.current_source_is_campaign_project_capable(kit) {
            return;
        }
        let now = ctx.input(|input| input.time);
        self.ensure_campaign_project(kit, now);
        self.adopt_pending_new_overlays(kit);
        let due = self.model.kits[kit]
            .project.active
            .as_ref()
            .is_some_and(|project| now >= project.next_autosave_at);
        // A save already running means this tick's work would be thrown away, so
        // do not do it. The check used to sit *after* the capture, which is the
        // expensive part.
        if due
            && self.model.kits[kit]
                .project.active
                .as_ref()
                .is_some_and(|project| project.save_in_flight.is_some())
        {
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(750));
            return;
        }
        // Not while a pointer is held: a slider drag edits every frame, and a
        // capture serializes and hashes each changed document on this thread,
        // which for a large tag is a stall per tick mid-drag. The capture runs
        // once the button is let go.
        if due && ctx.input(|input| input.pointer.any_down()) {
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(750));
            return;
        }
        // The wait is not re-armed short: the block only clears when the kit's
        // project is adopted again, which happens on the next source load.
        if due && self.recovery_write_blocked(kit) {
            return;
        }
        if due {
            let mut failures = Vec::new();
            let captured = self.capture_campaign_project_past_failures(kit, now, &mut failures);
            if !failures.is_empty() {
                // The rest of the project is still stashed; this says which
                // tag's latest edits are not.
                self.model.status = format!(
                    "Campaign project autosave left out a tag: {}",
                    failures.join("; ")
                );
            }
            let snapshot = match captured {
                Ok(Some(snapshot)) => snapshot,
                Ok(None) => return,
                Err(error) => {
                    self.model.status = format!("Campaign project autosave failed: {error}");
                    // Backed off like a failed write: left due, every frame
                    // captured again and re-serialized every document it
                    // reached before the one that fails.
                    if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                        project.failed_writes = project.failed_writes.saturating_add(1);
                        project.next_autosave_at = now + autosave_delay(project.failed_writes);
                    }
                    return;
                }
            };
            let fingerprint = snapshot.fingerprint();
            let Some(project) = self.model.kits[kit].project.active.as_mut() else {
                return;
            };
            if fingerprint == project.last_saved_fingerprint && project.recovery_path.is_file() {
                project.next_autosave_at = now + CAMPAIGN_PROJECT_AUTOSAVE_SECS;
                // Nothing changed, and nothing can change without a frame of
                // its own (input, or a worker's message), which checks again.
                // Asking for a wake-up here kept an idle app capturing the
                // project every 0.75 s for as long as it stayed open.
                return;
            } else {
                project.revision = project.revision.wrapping_add(1);
                let revision = project.revision;
                let path = project.recovery_path.clone();
                let write_lock = project.write_lock.clone();
                let latest_write_revision = project.latest_write_revision.clone();
                latest_write_revision.store(revision, Ordering::SeqCst);
                project.save_in_flight = Some(revision);
                project.next_autosave_at = now + autosave_delay(project.failed_writes);
                // What this write will leave on disk, held until it succeeds.
                let on_disk = project.saved_digests.clone();
                project.pending_digests = Some(snapshot.digests());
                write_campaign_project_in_background(
                    &self.tx,
                    ctx,
                    CampaignProjectWrite {
                        revision,
                        path,
                        fingerprint,
                        snapshot,
                        on_disk,
                        write_lock,
                        latest_write_revision,
                    },
                );
            }
        }
        // Wake when the next check is due: an edit made in this frame must be
        // saved even if nothing else happens after it.
        if let Some(project) = self.model.kits[kit].project.active.as_ref() {
            let wait = (project.next_autosave_at - now).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    pub(in crate::app) fn handle_campaign_project_saved(
        &mut self,
        revision: u64,
        path: &Path,
        fingerprint: Vec<u8>,
        result: Result<(), String>,
    ) -> bool {
        // Locate the kit whose project this save belongs to. Matching on the
        // path and the in-flight revision is enough, and it means a save that
        // outlives its kit is dropped instead of landing on another one.
        let Some(kit) = self.model.kits.iter().position(|kit| {
            kit.project.active.as_ref().is_some_and(|project| {
                project.recovery_path == path && project.save_in_flight == Some(revision)
            })
        }) else {
            return true;
        };
        let Some(project) = self.model.kits[kit].project.active.as_mut() else {
            return true;
        };
        project.save_in_flight = None;
        let pending = project.pending_digests.take();
        match result {
            Ok(()) => {
                // The write started with its due time pushed out by the
                // backoff; the file is writable again, so the next one is due
                // at the usual interval from when this one started.
                let started = project.next_autosave_at - autosave_delay(project.failed_writes);
                project.next_autosave_at = project
                    .next_autosave_at
                    .min(started + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
                project.failed_writes = 0;
                project.last_saved_fingerprint = fingerprint;
                // Only now is this what the file holds; a failed write leaves
                // the previous belief in place, so the next save reconciles
                // against what actually got there.
                if let Some(digests) = pending {
                    project.saved_digests = Some(digests);
                }
                self.record_last_session();
            }
            Err(error) => {
                project.failed_writes = project.failed_writes.saturating_add(1);
                self.model.status = format!("Campaign project autosave failed: {error}");
            }
        }
        false
    }

    pub(in crate::app) fn begin_open_campaign_project(&mut self, ctx: egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Open Baboon Project")
            .add_filter("Baboon project", &["baboon"])
            .pick_file()
        else {
            return;
        };
        self.begin_open_campaign_project_path(path, ctx);
    }

    /// Stage the `.baboon` a restored session had open as that workspace's save
    /// target, to be attached once the source finishes mounting.
    ///
    /// Deliberately *not* an import: the workspace autosaves to its recovery
    /// file, which is therefore at least as fresh as the project file and
    /// usually fresher. Reading the `.baboon` back in would replace this
    /// session's stashed edits with whatever state the file was last explicitly
    /// saved in.
    pub(in crate::app) fn queue_campaign_project_target(&mut self, kit: usize, path: PathBuf) {
        // Sessions written before the recovery file and the project file were
        // separate recorded the recovery path here. It is not a project the user
        // named, and offering it as a save target would be wrong.
        if is_campaign_recovery_file(&path) {
            return;
        }
        self.model.kits[kit].project.pending = Some(PendingCampaignProject {
            path,
            snapshot: None,
            source: None,
        });
    }

    /// Write this workspace's project to its associated `.baboon`, asking for a
    /// destination when it has none yet.
    pub(in crate::app) fn save_campaign_project_file(&mut self, kit: usize, now: f64) {
        let Some(path) = self.model.kits[kit]
            .project.active
            .as_ref()
            .and_then(|project| project.project_path.clone())
        else {
            self.save_campaign_project_file_as(kit, now);
            return;
        };
        self.write_campaign_project_file(kit, &path, now);
    }

    pub(in crate::app) fn save_campaign_project_file_as(&mut self, kit: usize, now: f64) {
        if !self.model.current_source_is_campaign_project_capable(kit) {
            self.model.status = "Baboon projects require a Campaign Evolved container source".to_owned();
            return;
        }
        let current = self.model.kits[kit]
            .project.active
            .as_ref()
            .and_then(|project| project.project_path.clone());
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save Baboon Project As")
            .add_filter("Baboon project", &["baboon"])
            .set_file_name(
                current
                    .as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "campaign-evolved.baboon".to_owned()),
            );
        // Next to the project it is replacing, else beside the game it edits.
        if let Some(folder) = current
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| {
                self.model.kits[kit]
                    .source
                    .as_ref()
                    .map(|source| source.source.root_path().to_path_buf())
            })
        {
            dialog = dialog.set_directory(folder);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        self.write_campaign_project_file(kit, &with_baboon_extension(path), now);
    }

    fn write_campaign_project_file(&mut self, kit: usize, path: &Path, now: f64) {
        let snapshot = match self.capture_campaign_project(kit, now) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => {
                self.model.status =
                    "Baboon projects require a Campaign Evolved container source".to_owned();
                return;
            }
            Err(error) => {
                self.model.status = format!("Could not save the Baboon project: {error}");
                return;
            }
        };
        // Nothing here knows what is in a file the user named, and it may be an
        // older project entirely, so it is replaced rather than merged into.
        if let Err(error) = save_campaign_project(path, &snapshot, None, project_scope_for(path)) {
            self.model.status = error;
            return;
        }
        let count = snapshot.overlays.len();
        if let Some(project) = self.model.kits[kit].project.active.as_mut() {
            project.project_path = Some(path.to_path_buf());
        }
        // The recovery file stays the live copy, so it is brought level with what
        // was just written out.
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.status = format!(
                "Saved {}, but the recovery file failed: {error}",
                path.display()
            );
            return;
        }
        self.model.status = format!("Saved {count} modified tag(s) to {}", path.display());
        // Recorded whatever the checkpoint did: one with nothing new to write
        // skips the session file, and a crash would then reopen the old
        // project, or none, in place of the one just named.
        self.record_last_session();
    }

    pub(in crate::app) fn begin_open_campaign_project_path(&mut self, path: PathBuf, ctx: egui::Context) {
        let snapshot = match load_campaign_project(&path) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.model.status = error;
                return;
            }
        };
        let source_path = if crate::core::source::find_paks_dir(&snapshot.source_path).is_some() {
            snapshot.source_path.clone()
        } else if let Some(found) = self
            .model
            .campaign_source_candidates()
            .into_iter()
            .find(|candidate| crate::core::source::find_paks_dir(candidate).is_some())
        {
            found
        } else {
            let Some(selected) = rfd::FileDialog::new()
                .set_title("Locate Campaign Evolved Install or Paks Folder")
                .pick_folder()
            else {
                self.model.status = "Campaign Evolved project source was not found".to_owned();
                return;
            };
            selected
        };
        // Already mounted: a load of the same folder only focuses the kit that
        // holds it and starts nothing, so the project staged for that load
        // would never be applied, and would wait on the kit for whatever it
        // loads next. Applied here instead, on the kit that has the source.
        if let Some(index) = self.model.kits.iter().position(|kit| {
            kit.source.as_ref().is_some_and(|source| {
                matches!(source.source, TagSource::IoStoreContainerSet { .. })
                    && campaign_source_is(source.source.root_path(), &source_path)
            })
        }) {
            self.focus_kit(index);
            self.model.kits[index].project.pending = Some(PendingCampaignProject {
                path,
                snapshot: Some(snapshot),
                source: Some(source_path),
            });
            let now = ctx.input(|input| input.time);
            self.apply_pending_campaign_project(index, now, &ctx);
            return;
        }
        self.begin_load_folder_path(source_path.clone(), ctx);
        // Staged after the load starts: the loader has routed to a kit and
        // left it active, so this lands on the kit the source will mount into.
        self.model.kits[self.model.active].project.pending = Some(PendingCampaignProject {
            path,
            snapshot: Some(snapshot),
            source: Some(source_path),
        });
    }

    pub(in crate::app) fn apply_pending_campaign_project(
        &mut self,
        kit: usize,
        now: f64,
        ctx: &egui::Context,
    ) {
        let Some(pending) = self.model.kits[kit].project.pending.take() else {
            self.ensure_campaign_project(kit, now);
            return;
        };
        if !self.model.current_source_is_campaign_project_capable(kit) {
            self.model.status = "Baboon projects require a Campaign Evolved container source".to_owned();
            return;
        }
        // A restored session stages its project file as a save target only; the
        // recovery file this workspace has been autosaving to is the live copy,
        // and `ensure_campaign_project` has just picked it back up.
        let Some(snapshot) = pending.snapshot else {
            self.ensure_campaign_project(kit, now);
            if let Some(project) = self.model.kits[kit].project.active.as_mut() {
                project.project_path = Some(pending.path);
            }
            return;
        };
        let project_path = pending.path;
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        // Staged for one folder and left waiting on this kit, which has since
        // mounted another: applying it there would load the project's edits
        // onto the wrong install and share its recovery file.
        if let (Some(source), Some(root)) = (pending.source.as_deref(), root.as_deref())
            && !campaign_source_is(root, source)
        {
            self.model.status = format!(
                "{} was opened for {}, not {}; open it again to use it here",
                project_path.display(),
                source.display(),
                root.display()
            );
            return;
        }
        let recovery_path = campaign_recovery_path(root.as_deref());
        match recovery_before_open(&recovery_path, root.as_deref(), &snapshot, now) {
            RecoveryBeforeOpen::Clear => {
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: true, note: None },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::SetAside(kept) => {
                let note = format!(
                    "The workspace's previous stash could not be read; it is kept at {}.",
                    kept.display()
                );
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: true, note: Some(note) },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::Blocked => {
                let note = format!(
                    "The workspace's previous stash at {} could not be read or moved, so it is not written: autosave is off until it is repaired or deleted.",
                    recovery_path.display()
                );
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path: project_path, snapshot, recovery_writable: false, note: Some(note) },
                    now,
                    ctx,
                );
            }
            RecoveryBeforeOpen::Ask(recovery) => {
                let lacking = stash_the_project_lacks(&recovery, &snapshot);
                let project = project_path.display().to_string();
                self.model.kits[kit].project.held_open =
                    Some(HeldProjectOpen { path: project_path, snapshot, recovery });
                self.dialogs.open(OpenProjectConfirm {
                    kit: self.model.kits[kit].id,
                    project,
                    lacking,
                });
            }
        }
    }

    /// Answer a held project open (`HeldProjectOpen`).
    pub(in crate::app) fn resolve_project_open(
        &mut self,
        kit: usize,
        choice: ProjectOpenChoice,
        now: f64,
        ctx: &egui::Context,
    ) {
        let Some(held) = self.model.kits[kit].project.held_open.take() else {
            return;
        };
        let HeldProjectOpen { path, mut snapshot, recovery } = held;
        match choice {
            ProjectOpenChoice::Merge => {
                let added = merge_stash_into_project(&mut snapshot, recovery);
                let note = format!("Added {added} stashed modification(s) from this workspace.");
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path, snapshot, recovery_writable: true, note: Some(note) },
                    now,
                    ctx,
                );
            }
            ProjectOpenChoice::SetAside => {
                let recovery_path = campaign_recovery_path(
                    self.model.kits[kit]
                        .source
                        .as_ref()
                        .map(|source| source.source.root_path()),
                );
                let (writable, note) = match move_recovery_file_aside(&recovery_path, now, "kept") {
                    SetAside::Nothing => (true, None),
                    SetAside::Moved(kept) => (
                        true,
                        Some(format!("This workspace's previous stash is kept at {}.", kept.display())),
                    ),
                    SetAside::Blocked => (
                        false,
                        Some(format!(
                            "This workspace's previous stash at {} could not be moved, so it is not written: autosave is off until it is moved or deleted.",
                            recovery_path.display()
                        )),
                    ),
                };
                self.open_campaign_project_snapshot(
                    kit,
                    OpenedProject { path, snapshot, recovery_writable: writable, note },
                    now,
                    ctx,
                );
            }
            ProjectOpenChoice::Cancel => {
                self.ensure_campaign_project(kit, now);
                self.model.status = format!(
                    "Did not open {}; this workspace's stashed modifications are kept",
                    path.display()
                );
            }
        }
    }

    /// Open a project as this kit's project: register its new tags, restore its
    /// tabs and undo trails, and make it the project the recovery file follows.
    fn open_campaign_project_snapshot(
        &mut self,
        kit: usize,
        opened: OpenedProject,
        now: f64,
        ctx: &egui::Context,
    ) {
        let OpenedProject { path: project_path, snapshot, recovery_writable, note } = opened;
        self.adopt_project_container_folders(kit, snapshot.folders.clone());

        let mut identity_to_key = HashMap::<String, String>::new();
        let mut restored_revisions = HashMap::<String, (u64, u64)>::new();
        let mut missing = 0usize;
        let mut registered_new = Vec::<String>::new();
        // New tags that cannot be placed at all, counted in `missing` here.
        let mut unplaceable = HashSet::<String>::new();

        // Recreate new project tags first, including ones that are currently
        // closed but must remain part of future exports.
        let new_overlays = snapshot
            .overlays
            .values()
            .filter(|overlay| overlay.kind == CampaignProjectTagKind::New)
            .cloned()
            .collect::<Vec<_>>();
        for overlay in new_overlays {
            // A copy Baboon wrote into a container is a real container entry
            // once that container is mounted, and its overlay is filed as new.
            // Registering it again would put a second, in-memory entry beside
            // it under the same identity, so it is mapped to the one that is
            // there, the same rule the relaunch path applies.
            if let Some(existing) = self.model.campaign_entry_for_identity(kit, &overlay.identity) {
                identity_to_key.insert(overlay.identity.clone(), existing.key);
                continue;
            }
            let (entry, tag) = match self.model.new_overlay_entry(kit, &overlay) {
                OverlayAdoption::Ready(entry, tag) => (entry, tag),
                OverlayAdoption::Failed(_) => {
                    missing += 1;
                    unplaceable.insert(overlay.identity.clone());
                    continue;
                }
                OverlayAdoption::NotYet => {
                    missing += 1;
                    continue;
                }
            };
            let key = entry.key.clone();
            self.register_in_memory_tag(entry, *tag);
            // Parsed from the overlay's own bytes, so the project already holds
            // its serialization: recorded, the checkpoint below does not write
            // every closed new tag out again to get the bytes it has.
            if let Some(document) = self.model.kits[kit].parsed_tags.get(&key) {
                restored_revisions.insert(key.clone(), document.content_stamp());
            }
            registered_new.push(key.clone());
            identity_to_key.insert(overlay.identity, key);
        }

        for tab in &snapshot.tabs {
            if identity_to_key.contains_key(&tab.identity) {
                continue;
            }
            // A new tag that could not be placed was counted above, and is
            // never in the source to be found here; counting it again
            // over-reported what was skipped.
            if snapshot
                .overlays
                .get(&tab.identity)
                .is_some_and(|overlay| overlay.kind == CampaignProjectTagKind::New)
            {
                continue;
            }
            let Some(entry) = self.model.campaign_entry_for_identity(kit, &tab.identity) else {
                missing += 1;
                continue;
            };
            identity_to_key.insert(tab.identity.clone(), entry.key);
        }

        // Staged by document key before any tag is opened, so it is already
        // waiting whichever way the document arrives — restored from a stashed
        // edit below, or read back off disk by a worker some frames later.
        self.model.kits[kit].restore.pending_history = snapshot
            .history
            .iter()
            .filter_map(|(identity, history)| {
                identity_to_key
                    .get(identity)
                    .map(|key| (key.clone(), history.clone()))
            })
            .collect();

        // Rebuild the kit's tag layout from the project, rather than the flat
        // tab list the rack used: the tiles tree owns which tags are open.
        let kit_id = self.model.kits[kit].id;
        self.views[self.model.kits[kit].id].tag_tree = egui_tiles::Tree::empty(tag_tree_id(kit_id));
        self.model.kits[kit].open_tabs.clear();
        self.model.kits[kit].selected_key = None;
        for tab in &snapshot.tabs {
            let Some(key) = identity_to_key.get(&tab.identity).cloned() else {
                continue;
            };
            if registered_new.contains(&key) {
                // A new tag registered above from these same bytes: parsing
                // them again only replaced that document with its twin. Its
                // trail is applied with the other registered tags below.
            } else if let Some(overlay) = snapshot.overlays.get(&tab.identity) {
                if let Ok(tag) = TagFile::read_from_bytes(&overlay.bytes) {
                    let payload = self.model.container_payload_for_key(kit, &key);
                    let document = stashed_document(tag, overlay, payload.as_deref());
                    // The document was parsed from the overlay's own bytes, so
                    // the project already holds its serialization. Recording
                    // that spares the first autosave after a restore from
                    // writing every stashed tag out again. Only a dirty one is
                    // captured at all; a clean one recorded here would read as
                    // undone back to clean on the next capture.
                    if document.dirty.is_set() {
                        restored_revisions.insert(key.clone(), document.content_stamp());
                    }
                    self.model.kits[kit].parsed_tags.insert(key.clone(), document);
                    self.apply_pending_history(kit, &key);
                } else {
                    missing += 1;
                    continue;
                }
            } else {
                self.ensure_tag_loading(key.clone(), &ctx.clone());
            }
            self.kit_and_view(kit).open_tag_pane(&key);
        }
        // A closed new tag's document was registered above and is never
        // reached by the tab loop, nor read off disk later (its document is
        // already there when it is opened), so its trail is applied here or
        // never: the next capture would write the file without it.
        for key in &registered_new {
            if self.model.kits[kit].restore.pending_history.contains_key(key) {
                self.apply_pending_history(kit, key);
            }
        }
        self.model.kits[kit].selected_key = snapshot
            .selected_identity
            .as_ref()
            .and_then(|identity| identity_to_key.get(identity))
            .cloned()
            .or_else(|| self.model.kits[kit].open_tabs.last().cloned());
        // Tiles reveal the active tab themselves, so there is no scroll target
        // to remember; `open_tag_pane` already made each restored tag active.
        if let Some(key) = self.model.kits[kit].selected_key.clone() {
            self.kit_and_view(kit).open_tag_pane(&key);
        }
        let root = self.model.kits[kit]
            .source
            .as_ref()
            .map(|source| source.source.root_path().to_path_buf());
        let recovery_path = campaign_recovery_path(root.as_deref());
        let mut project =
            ActiveCampaignProject::imported(recovery_path, project_path, &snapshot, now);
        project.captured_revisions = restored_revisions;
        project.recovery_writable = recovery_writable;
        // Already counted in this restore's line: queued again, the next
        // frame's retry fails the same way and replaces that line with its
        // own. Their bytes stay stashed in the project either way.
        project
            .pending_new_overlays
            .retain(|overlay| !unplaceable.contains(&overlay.identity));
        // Trails were staged and applied above, before this project existed, so
        // `apply_pending_history` could not retire the ones a restored document
        // took: the project would go on carrying them as awaiting, re-stage them,
        // and capture them back into the file. Retire those now, and give the
        // ones still staged their identities so their later application does.
        let restore = &mut self.model.kits[kit].restore;
        for (identity, key) in &identity_to_key {
            if !snapshot.history.contains_key(identity) {
                continue;
            }
            if restore.pending_history.contains_key(key) {
                restore.pending_history_identity.insert(key.clone(), identity.clone());
            } else {
                project.awaiting_restore_history.remove(identity);
            }
        }
        let tabs = snapshot.tabs.len();
        let stashed = snapshot.overlays.len();
        self.model.kits[kit].project.active = Some(project);
        self.rekey_legacy_overlays(kit);
        // These overlays have only ever existed in the file the user opened. The
        // recovery file is what every later autosave writes and what the next
        // session picks up, so it is brought level with them now rather than at
        // the mercy of whether anything is edited afterwards.
        if let Err(error) = self.checkpoint_campaign_project(kit, now) {
            self.model.status = format!("Opened the project, but its recovery file failed: {error}");
            return;
        }
        let restored = if missing == 0 {
            format!("Restored Campaign Evolved project ({tabs} tab(s), {stashed} modified tag(s))")
        } else {
            format!(
                "Restored Campaign Evolved project; skipped {missing} missing or incompatible item(s)"
            )
        };
        self.model.status = match note {
            Some(note) => format!("{restored}. {note}"),
            None => restored,
        };
    }

    pub(in crate::app) fn load_campaign_overlay_for_key(&mut self, kit: usize, key: &str) -> bool {
        if self.model.kits[kit].parsed_tags.contains_key(key) {
            return true;
        }
        let Some(entry) = self.model.entry_for_key_in(kit, key).cloned() else {
            return false;
        };
        let Some((identity, _, _, _)) = campaign_entry_project_parts(&entry) else {
            return false;
        };
        let Some(overlay) = self.model.kits[kit]
            .project.active
            .as_ref()
            .and_then(|project| project.overlays.get(&identity))
            .cloned()
        else {
            return false;
        };
        match TagFile::read_from_bytes(&overlay.bytes) {
            Ok(tag) => {
                // Same as a restore: the stashed bytes are this document's
                // serialization already, so autosave need not redo it.
                let payload = self.model.container_payload_for_key(kit, key);
                let document = stashed_document(tag, &overlay, payload.as_deref());
                let revision = document.dirty.is_set().then(|| document.content_stamp());
                self.model.kits[kit].parsed_tags.insert(key.to_owned(), document);
                // Only a dirty document is captured; a clean one recorded here
                // would read as undone back to clean on the next capture.
                if let Some(revision) = revision
                    && let Some(project) = self.model.kits[kit].project.active.as_mut()
                {
                    project.captured_revisions.insert(key.to_owned(), revision);
                }
                // This is the other way a stashed document appears -- Export Mod
                // and the review window open it without a tab -- and the trail
                // staged for the key has to land here as much as on the session
                // restore path.
                self.apply_pending_history(kit, key);
                true
            }
            Err(error) => {
                self.model.status = format!("Could not restore {}: {error}", entry.display_path);
                false
            }
        }
    }
}

/// The document a stashed overlay opens as.
///
/// Modified, as a stashed edit is, unless the overlay is a tag Baboon wrote
/// into a container and holds exactly what that container serves (`payload`).
/// Such a copy is stashed while clean only so Export Mod sees it, and its
/// bytes are on disk; opened as modified, it showed an unsaved change nobody
/// made, and Discard, the natural answer to that, deleted the stash that kept
/// it in the next export. An authored tag that was edited after it was
/// written differs from its payload and still opens as modified.
fn stashed_document(
    tag: TagFile,
    overlay: &CampaignProjectOverlay,
    payload: Option<&[u8]>,
) -> TagDocument {
    let written = overlay.kind == CampaignProjectTagKind::New
        && payload.is_some_and(|payload| payload == overlay.bytes.as_slice());
    if written {
        TagDocument::clean(tag)
    } else {
        TagDocument::modified(tag)
    }
}

impl Model {
    /// The payload the container entry at `key` is served from, or `None` for
    /// an entry that is not in a mounted container or cannot be read.
    fn container_payload_for_key(&self, kit: usize, key: &str) -> Option<Vec<u8>> {
        let entry = self.entry_for_key_in(kit, key)?;
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return None;
        };
        let source = self.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        containers.get(*container)?.archive.read(rel_path).ok()
    }
}

/// What adopting one stashed new tag came to.
enum OverlayAdoption {
    Ready(TagEntry, Box<TagFile>),
    /// The source it is read against has not loaded yet.
    NotYet,
    /// It cannot be placed, and trying again will not change that.
    Failed(String),
}

/// This kit's Campaign Evolved recovery/project database, and project contents
/// staged until its source finishes mounting.
#[derive(Default)]
pub(in crate::app) struct KitProject {
    /// This kit's Campaign Evolved recovery/project database, if its source
    /// has one. Per kit because a project belongs to a source — two Campaign
    /// Evolved kits are two projects, and one application-wide slot would let
    /// either checkpoint over the other's tags.
    pub(in crate::app) active: Option<ActiveCampaignProject>,
    /// Project contents staged until this kit's source finishes mounting.
    pub(in crate::app) pending: Option<PendingCampaignProject>,
    /// A project open waiting on the user, because the recovery file holds
    /// stashed edits the project lacks.
    pub(in crate::app) held_open: Option<HeldProjectOpen>,
}

impl Model {
    pub(in crate::app) fn current_source_is_campaign_project_capable(&self, kit: usize) -> bool {
        self.kits[kit]
            .source
            .as_ref()
            .is_some_and(|source| matches!(source.source, TagSource::IoStoreContainerSet { .. }))
    }

    /// Whether this kit's project has bytes stashed for `key` — that is, whether
    /// discarding the document would also delete something from disk.
    /// Where else a Campaign Evolved install might be, for a project whose
    /// recorded source is not on this machine: the configured kit and every
    /// Campaign Evolved profile (the configured paths alone are empty after a
    /// restart, since only profiles are saved), then the root of any Campaign
    /// Evolved workspace already open.
    pub(in crate::app) fn campaign_source_candidates(&self) -> Vec<PathBuf> {
        let game = GameId::CampaignEvolved.as_str();
        let mut candidates: Vec<PathBuf> = crate::app::kits::configured_kit_roots(&self.prefs)
            .into_iter()
            .filter(|(kit_game, _)| kit_game == game)
            .map(|(_, root)| root)
            .collect();
        candidates.extend(
            self.prefs
                .custom_editing_kit_profiles
                .iter()
                .filter(|profile| profile.game == game)
                .map(|profile| profile.root.clone()),
        );
        candidates.extend(self.kits.iter().filter_map(|kit| {
            let source = kit.source.as_ref()?;
            matches!(source.source, TagSource::IoStoreContainerSet { .. })
                .then(|| source.source.root_path().to_path_buf())
        }));
        candidates.dedup();
        candidates
    }

    pub(in crate::app) fn tag_has_stashed_overlay(&self, kit: usize, key: &str) -> bool {
        let Some(entry) = self.entry_for_key_in(kit, key) else {
            return false;
        };
        let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
            return false;
        };
        self.kits[kit]
            .project.active
            .as_ref()
            .is_some_and(|project| project.overlays.contains_key(&identity))
    }

    /// Whether this kit has stashed tags, and how many of its documents are
    /// unsaved: what decides whether "Clear All Unsaved Modifications" is
    /// offered. Allocates nothing, since the toolbar asks every frame; the
    /// sorted list itself ([`Self::stashed_campaign_tags`]) is built only when
    /// the button is clicked.
    pub(in crate::app) fn clearable_modifications(&self, kit: usize) -> (bool, usize) {
        let stashed = self.kits[kit]
            .project
            .active
            .as_ref()
            .is_some_and(|project| !project.overlays.is_empty());
        let unsaved = self.kits[kit]
            .parsed_tags
            .values()
            .filter(|document| document.dirty.is_set())
            .count();
        (stashed, unsaved)
    }

    /// The tags this kit currently has stashed, as logical paths (tag paths
    /// without an extension), sorted.
    pub(in crate::app) fn stashed_campaign_tags(&self, kit: usize) -> Vec<String> {
        let Some(project) = self.kits[kit].project.active.as_ref() else {
            return Vec::new();
        };
        let mut paths: Vec<String> = project
            .overlays
            .values()
            .map(|overlay| overlay.logical_path.clone())
            .collect();
        paths.sort();
        paths
    }

    pub(in crate::app) fn campaign_entry_for_identity(
        &self,
        kit: usize,
        identity: &str,
    ) -> Option<TagEntry> {
        let source = self.kits[kit].source.as_ref()?;
        // The identity is `<group as 8 hex digits>:<logical path>`. Parsed once,
        // so the scan skips every tag of another group before it builds a
        // string for it: this runs once per overlay, over the whole entry set.
        let (group, path) = identity.split_once(':')?;
        let group = u32::from_str_radix(group, 16).ok()?;
        let entries = || {
            source
                .entries
                .iter()
                .chain(source.all_entries.iter())
                .filter(move |entry| entry.group_tag == group)
        };
        if let Some(entry) = entries().find(|entry| {
            matches!(
                entry.location,
                TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. }
            ) && logical_path_from_display(&entry.display_path) == path
        }) {
            return Some(entry.clone());
        }
        // An identity recorded before dotted names were displayed whole. Taken
        // only when exactly one tag had it, since the old form could collide.
        let mut legacy = entries()
            .filter(|entry| legacy_campaign_identity(entry).as_deref() == Some(identity));
        let entry = legacy.next()?;
        legacy
            .all(|other| other.key == entry.key)
            .then(|| entry.clone())
    }

    /// Rebuild the browser entry for a stashed new tag, and parse its bytes.
    ///
    /// `NotYet` while the source it is read against has not loaded, so the tag
    /// stays queued and is tried again; `Failed` with the reason when the group
    /// name, the template container or the parse fails for good, which takes it
    /// out of the retry queue. Shared by both restore paths -- the
    /// recovery file adopted at mount and `File > Open Baboon Project` -- because
    /// the entry a new tag is registered under decides whether it resolves at
    /// export, and two copies of that derivation is how one path came to build it
    /// and the other not to.
    fn new_overlay_entry(&self, kit: usize, overlay: &CampaignProjectOverlay) -> OverlayAdoption {
        // The names and the template come off the source: before it has
        // loaded, this is a "not yet" rather than a "no".
        if self.kits[kit].source.is_none() {
            return OverlayAdoption::NotYet;
        }
        let Some(group_name) = self.kits[kit]
            .names
            .name_for(overlay.group_tag)
            .map(str::to_owned)
        else {
            return OverlayAdoption::Failed(format!(
                "its group {} is not one this game's definitions know",
                format_group_tag(overlay.group_tag)
            ));
        };
        // A stashed tag of a group the game ships none of has no donor to point
        // back at, and recovering it must not depend on finding one — otherwise
        // the tag survives the save and vanishes on reopen.
        let template = match &overlay.copied_from {
            // A copy is wrapped in its source's own `.uasset`, wherever this
            // mount put it. Without the source there is no wrapper that is
            // right for it, so it waits rather than take on a donor's bindings.
            Some(source) => match self
                .campaign_entry_for_identity(kit, source)
                .map(|entry| entry.location)
            {
                Some(TagEntryLocation::Container {
                    container,
                    rel_path,
                }) => match self.kits[kit].source.as_ref().and_then(|loaded| {
                    crate::app::tag_ops::new_tag::container_wrapper_path(
                        &loaded.source,
                        container,
                        &rel_path,
                    )
                }) {
                    Some((container, rel_path)) => NewContainerTemplate::Copy {
                        container,
                        rel_path,
                        source: source.clone(),
                    },
                    None => {
                        return OverlayAdoption::Failed(format!(
                            "{source}, the tag it was copied from, is not stored as a .ubulk"
                        ));
                    }
                },
                _ => {
                    return OverlayAdoption::Failed(format!(
                        "{source}, the tag it was copied from, is not in the mounted paks"
                    ));
                }
            },
            None => match crate::app::tag_ops::new_tag::new_container_template_for(
                self.find_container_template_in(kit, overlay.group_tag),
                &group_name,
            ) {
                Ok(template) => template,
                Err(error) => return OverlayAdoption::Failed(error),
            },
        };
        let tag = match TagFile::read_from_bytes(&overlay.bytes) {
            Ok(tag) => tag,
            Err(error) => {
                return OverlayAdoption::Failed(format!("its stashed bytes do not parse: {error}"));
            }
        };
        let extension = group_tag_to_extension(overlay.group_tag)
            .unwrap_or(group_name.as_str())
            .to_owned();
        let package = overlay
            .package
            .clone()
            .unwrap_or_else(|| crate::app::tag_ops::new_container_package(&overlay.logical_path, &group_name));
        OverlayAdoption::Ready(
            TagEntry {
                key: crate::core::tag_key::new_tag_entry_key(&package),
                display_path: format!("{}.{}", overlay.logical_path, extension),
                group_tag: overlay.group_tag,
                group_name: Some(group_name),
                location: TagEntryLocation::NewContainer {
                    template,
                    package,
                    group_tag: overlay.group_tag,
                },
            },
            Box::new(tag),
        )
    }
}

/// What [`Baboon::refresh_modified_tags`] compares between frames: the dirty
/// keys and stashed identities, in either order, and the generation.
fn modified_signature<'a>(
    dirty: impl Iterator<Item = &'a str>,
    stashed: impl Iterator<Item = &'a str>,
    generation: u64,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut keys: Vec<&str> = dirty.chain(stashed).collect();
    keys.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut hasher);
    generation.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;

    /// The identity built from a group and display path is the one an entry
    /// is filed under, so a deleted tag's overlay can be found without its
    /// entry.
    #[test]
    fn a_project_identity_from_group_and_path_matches_the_entrys() {
        let entry = TagEntry {
            key: "ublock:pakchunk240-Windows:Tags/objects/copy-biped.ubulk".to_owned(),
            display_path: r"objects\copy.biped".to_owned(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: Some("biped".to_owned()),
            location: TagEntryLocation::Container { container: 0, rel_path: "Tags/objects/copy-biped.ubulk".to_owned() },
        };
        let (identity, ..) = campaign_entry_project_parts(&entry).unwrap();
        assert_eq!(campaign_project_identity(entry.group_tag, &entry.display_path), identity);
    }

    #[test]
    fn forgetting_the_stash_forgets_new_tags_still_waiting_to_be_placed() {
        let mut app = Baboon::for_test();
        let mut project = ActiveCampaignProject::fresh(PathBuf::from("recovery.baboon"), 0.0);
        project.pending_new_overlays.push(CampaignProjectOverlay {
            identity: "tag:new".to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            logical_path: "objects/new".to_owned(),
            kind: CampaignProjectTagKind::New,
            package: None,
            bytes: Arc::new(Vec::new()),
            digest: [0; 32],
            copied_from: None,
        });
        app.model.kits[0].project.active = Some(project);
        assert_eq!(app.forget_all_campaign_overlays(0), 1);
        assert!(app.model.kits[0].project.active.as_ref().unwrap().pending_new_overlays.is_empty());
    }

    #[test]
    fn a_damaged_optional_table_is_an_error_not_an_empty_one() {
        let connection = Connection::open_in_memory().unwrap();
        assert!(read_project_folders(&connection).unwrap().is_empty(), "absent reads as none");
        assert!(read_overlay_origins(&connection).unwrap().is_empty());
        // Present but not what a project writes: a column missing.
        connection
            .execute_batch("CREATE TABLE overlay_origins (identity TEXT); CREATE TABLE folders (other TEXT);")
            .unwrap();
        assert!(read_overlay_origins(&connection).is_err());
        assert!(read_project_folders(&connection).is_err());
    }

    #[test]
    fn a_project_beside_a_mod_is_saved_as_its_sidecar() {
        let dir = std::env::temp_dir().join(format!("baboon-sidecar-scope-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let sidecar = dir.join("mod_P.baboon");
        assert_eq!(project_scope_for(&sidecar), ProjectScope::Session);
        fs::write(dir.join("mod_P.utoc"), b"").unwrap();
        assert_eq!(project_scope_for(&sidecar), ProjectScope::ModSidecar);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_name_with_a_dot_still_gets_its_extension() {
        assert_eq!(with_baboon_extension(PathBuf::from("/p/v1.2")), PathBuf::from("/p/v1.2.baboon"));
        assert_eq!(with_baboon_extension(PathBuf::from("/p/a")), PathBuf::from("/p/a.baboon"));
        assert_eq!(with_baboon_extension(PathBuf::from("/p/a.Baboon")), PathBuf::from("/p/a.Baboon"));
    }

    #[test]
    fn a_stored_group_tag_out_of_range_is_refused_rather_than_wrapped() {
        assert_eq!(stored_group_tag(0x6269_746D, "a"), Ok(0x6269_746D));
        assert!(stored_group_tag(-1, "a").is_err());
        assert!(stored_group_tag(i64::from(u32::MAX) + 1, "a").is_err());
    }
    use crate::app::documents::{PendingCloseAction, SaveChangesPrompt};
    use crate::app::loose_fixture::*;
    use crate::app::mods::{CampaignProjectSnapshot, CampaignProjectTagKind, campaign_entry_project_parts};
    use crate::core::test_kits::{compat_json, compat_samples, unique_temp_dir};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;
    use std::time::Duration;

    /// A container tag with a dot in its name has a new identity now that its
    /// display path keeps the dot; a project written before still names it
    /// by the old one, and that still finds it, unless it is ambiguous.
    #[test]
    fn a_dotted_container_tag_answers_to_its_old_identity_too() {
        let bitm = u32::from_be_bytes(*b"bitm");
        let entry = |logical: &str| TagEntry {
            key: format!("ublock:pakchunk0:Meteorite/Content/Tags/{logical}-bitmap.ubulk"),
            // What the container loader now displays it as.
            display_path: format!("{logical}.bitmap"),
            group_tag: bitm,
            group_name: None,
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Meteorite/Content/Tags/{logical}-bitmap.ubulk"),
            },
        };
        let mut app = Baboon::for_test();
        let source = |entries: Vec<TagEntry>| LoadedSourceData {
            label: "ce".to_owned(),
            source: TagSource::LooseFolder {
                root: PathBuf::from("/ce"),
                game: None,
                definitions_root: PathBuf::new(),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: entries.into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        };
        app.install_loaded_source(source(vec![entry("levels/v1.2/bitmaps/rock")]));
        let found = |app: &Baboon, identity: &str| {
            app.model.campaign_entry_for_identity(0, identity)
                .map(|entry| entry.display_path)
        };
        assert_eq!(
            found(&app, "6269746d:levels/v1.2/bitmaps/rock").as_deref(),
            Some("levels/v1.2/bitmaps/rock.bitmap")
        );
        assert_eq!(
            found(&app, "6269746d:levels/v1").as_deref(),
            Some("levels/v1.2/bitmaps/rock.bitmap"),
            "the identity an older build recorded"
        );

        // Two tags that both had that old identity: neither is guessed.
        app.install_loaded_source(source(vec![
            entry("levels/v1.2/bitmaps/rock"),
            entry("levels/v1.3/bitmaps/rock"),
        ]));
        assert_eq!(found(&app, "6269746d:levels/v1"), None);
    }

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

    fn overlay(identity: &str, bytes: &[u8]) -> CampaignProjectOverlay {
        CampaignProjectOverlay {
            identity: identity.to_owned(),
            group_tag: 0x1234_5678,
            logical_path: identity.to_owned(),
            kind: CampaignProjectTagKind::Existing,
            package: None,
            digest: overlay_digest(bytes),
            bytes: Arc::new(bytes.to_vec()),
            copied_from: None,
        }
    }

    /// A tag Baboon wrote, stashed with exactly what its container serves,
    /// opens clean; edited since, or with nothing to compare against, it opens
    /// as the stashed edit it is.
    #[test]
    fn an_authored_tag_stashed_as_written_opens_clean() {
        let definition = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("definitions")
            .join("haloce_evolved")
            .join("camera_track.json");
        let tag = || TagFile::new(&definition).expect("a CE tag");
        let bytes = tag().write_to_bytes().expect("it serializes");
        let mut authored = overlay("0:objects\\copy", &bytes);
        authored.kind = CampaignProjectTagKind::New;

        assert!(!stashed_document(tag(), &authored, Some(&bytes)).dirty.is_set());
        assert!(stashed_document(tag(), &authored, Some(b"other")).dirty.is_set());
        assert!(stashed_document(tag(), &authored, None).dirty.is_set());
        // A stashed edit of a shipped tag is an edit, whatever the container
        // holds.
        let existing = overlay("0:objects\\shipped", &bytes);
        assert!(stashed_document(tag(), &existing, Some(&bytes)).dirty.is_set());
    }

    fn history_of(sizes: &[usize]) -> TagHistory {
        TagHistory {
            undo: sizes
                .iter()
                .enumerate()
                .map(|(index, size)| HistoryStep {
                    id: index as u64 + 1,
                    label: format!("edit {index}"),
                    bytes: Arc::new(vec![0; *size]),
                })
                .collect(),
            redo: Vec::new(),
            revision: 1,
        }
    }

    #[test]
    fn history_is_trimmed_to_the_newest_steps() {
        let mut history = BTreeMap::from([("a".to_owned(), history_of(&[1; 20]))]);

        trim_history_for_disk(&mut history, 16, 1024);

        let kept: Vec<&str> = history["a"]
            .undo
            .iter()
            .map(|step| step.label.as_str())
            .collect();
        assert_eq!(kept.len(), 16);
        assert_eq!(
            kept.first().copied(),
            Some("edit 4"),
            "the oldest four steps are the ones dropped"
        );
        assert_eq!(kept.last().copied(), Some("edit 19"));
    }

    #[test]
    fn a_reloaded_journal_with_the_same_counts_still_changes_the_history_digest() {
        let mut before = snapshot_of(Vec::new());
        before.history.insert("a".to_owned(), history_of(&[1, 1]));
        let mut after = before.clone();
        if let Some(entry) = after.history.get_mut("a") {
            entry.undo[1].id = 99;
        }
        assert_ne!(before.history_digest(), after.history_digest());
    }

    #[test]
    fn a_recent_step_outlives_older_steps_of_another_tag() {
        let mut recent = history_of(&[400]);
        recent.undo[0].id = 100;
        let mut history = BTreeMap::from([
            ("a".to_owned(), history_of(&[400, 400, 400, 400])),
            ("b".to_owned(), recent),
        ]);

        trim_history_for_disk(&mut history, 16, 1200);

        assert_eq!(history["b"].undo.len(), 1, "the newest step of all is kept");
        assert_eq!(history["a"].undo.len(), 2);
        assert_eq!(history["a"].undo[0].label, "edit 2", "a lost its two oldest");
    }

    #[test]
    fn the_byte_budget_is_shared_across_every_open_tag() {
        // The budget bounds the recovery file, so it cannot be per tag — ten
        // tags each holding "only" their own allowance is ten times the file.
        let mut history = BTreeMap::from([
            ("a".to_owned(), history_of(&[400, 400, 400])),
            ("b".to_owned(), history_of(&[400, 400, 400])),
        ]);

        trim_history_for_disk(&mut history, 16, 1000);

        let total: usize = history
            .values()
            .flat_map(|entry| entry.undo.iter().chain(entry.redo.iter()))
            .map(|step| step.bytes.len())
            .sum();
        assert!(total <= 1000, "kept {total} bytes against a 1000 budget");
        // What survives is the newest of each tag, not one tag's whole stack.
        for identity in ["a", "b"] {
            assert_eq!(
                history[identity]
                    .undo
                    .last()
                    .map(|step| step.label.as_str()),
                Some("edit 2"),
                "{identity} kept its most recent step"
            );
        }
    }

    /// A save writes only the history steps it has not written before: an
    /// unchanged history not at all, and a stack that moved only its new step.
    /// Every step is a whole tag, and saves run twice a second while editing.
    #[test]
    fn a_save_writes_only_new_history_steps() {
        let path = temp_project("history-skip");
        let step = |id: u64, label: &str| HistoryStep {
            id,
            label: label.to_owned(),
            bytes: Arc::new(vec![id as u8; 3]),
        };
        let mut snapshot = snapshot_of(vec![overlay("a", b"one")]);
        snapshot.history = BTreeMap::from([(
            "a".to_owned(),
            TagHistory {
                undo: vec![step(1, "Edit color")],
                redo: Vec::new(),
                revision: 7,
            },
        )]);
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
        let saved = snapshot.digests();

        // Mark the row on disk, so a rewrite of it is detectable.
        let mark = || {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute("UPDATE history_steps SET label = 'sentinel'", [])
                .unwrap();
        };
        mark();

        // The tag was edited again, but the journal did not move.
        let mut later = snapshot_of(vec![overlay("a", b"two")]);
        later.history = snapshot.history;
        save_campaign_project(&path, &later, Some(&saved), ProjectScope::Session).unwrap();
        let loaded = load_campaign_project(&path).unwrap();
        assert_eq!(loaded.history["a"].undo[0].label, "sentinel", "rewritten");
        assert_eq!(*loaded.overlays["a"].bytes, b"two".to_vec());

        // A new edit: the old step moves below it and is not written again.
        let mut moved = later.clone();
        let entry = moved.history.get_mut("a").unwrap();
        entry.undo.push(step(2, "Edit name"));
        entry.undo.push(step(5, "Edit size"));
        entry.revision = 8;
        save_campaign_project(&path, &moved, Some(&later.digests()), ProjectScope::Session)
            .unwrap();
        let loaded = load_campaign_project(&path).unwrap();
        let labels: Vec<&str> = loaded.history["a"]
            .undo
            .iter()
            .map(|step| step.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["sentinel", "Edit name", "Edit size"],
            "only the new steps are written"
        );

        // A new edit pushes the two oldest past the budget and one is then
        // undone: step 5 moves from the top to the bottom, beneath a new
        // step, and the file must read back in the snapshot's order.
        let mut shifted = moved.clone();
        let entry = shifted.history.get_mut("a").unwrap();
        entry.undo = vec![step(5, "Edit size"), step(7, "Edit scale")];
        entry.redo = vec![step(8, "Edit scale")];
        entry.revision = 9;
        save_campaign_project(
            &path,
            &shifted,
            Some(&moved.digests()),
            ProjectScope::Session,
        )
        .unwrap();
        let loaded = load_campaign_project(&path).unwrap();
        let ids = |steps: &[HistoryStep]| steps.iter().map(|step| step.id).collect::<Vec<_>>();
        assert_eq!(ids(&loaded.history["a"].undo), [5, 7]);
        assert_eq!(ids(&loaded.history["a"].redo), [8]);

        let _ = fs::remove_file(&path);
    }

    /// A recovery file from before steps had ids keeps its history in the old
    /// table. It still opens with its history, and the next save moves it
    /// across rather than trusting a row map that does not describe it.
    #[test]
    fn history_in_the_old_table_is_read_and_moved_across() {
        let path = temp_project("history-legacy");
        let snapshot = snapshot_of(vec![overlay("a", b"one")]);
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS history (
                     identity TEXT NOT NULL, stack TEXT NOT NULL, position INTEGER NOT NULL,
                     label TEXT NOT NULL, bytes BLOB NOT NULL,
                     PRIMARY KEY (identity, stack, position));
                 INSERT INTO history VALUES ('a', 'undo', 0, 'Old edit', x'0102');",
            )
            .unwrap();
        drop(connection);

        let loaded = load_campaign_project(&path).unwrap();
        assert_eq!(loaded.history["a"].undo[0].label, "Old edit");
        // What the app believes is on disk after adopting the file.
        let adopted = loaded.digests();
        let mut next = loaded;
        next.history.get_mut("a").unwrap().revision += 1;
        save_campaign_project(&path, &next, Some(&adopted), ProjectScope::Session).unwrap();

        let connection = Connection::open(&path).unwrap();
        let legacy: i64 = connection
            .query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))
            .unwrap();
        assert_eq!(legacy, 0, "the old table is cleared");
        drop(connection);
        let reloaded = load_campaign_project(&path).unwrap();
        assert_eq!(
            reloaded.history["a"].undo[0].label, "Old edit",
            "and nothing lost"
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_tag_trimmed_to_nothing_leaves_no_row_behind() {
        let mut history = BTreeMap::from([("a".to_owned(), TagHistory::default())]);
        trim_history_for_disk(&mut history, 16, 1000);
        assert!(history.is_empty());
    }

    fn snapshot_of(overlays: Vec<CampaignProjectOverlay>) -> CampaignProjectSnapshot {
        CampaignProjectSnapshot {
            game: "haloce_evolved".to_owned(),
            source_path: PathBuf::from("Paks"),
            selected_identity: None,
            tabs: Vec::new(),
            overlays: overlays
                .into_iter()
                .map(|overlay| (overlay.identity.clone(), overlay))
                .collect(),
            history: BTreeMap::new(),
            folders: Default::default(),
        }
    }

    /// A save must rewrite only the overlays whose bytes changed. Stashing a
    /// 105 MiB animation graph alongside a 4 MiB scenario meant every edit to
    /// the scenario rewrote both.
    #[test]
    fn a_save_rewrites_only_the_overlays_whose_bytes_changed() {
        let path = std::env::temp_dir().join(format!(
            "baboon-project-diff-{}-{}.baboon",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = snapshot_of(vec![overlay("a", b"one"), overlay("b", b"two")]);
        save_campaign_project(&path, &first, None, ProjectScope::Session).unwrap();

        // "a" is unchanged, "b" is gone, "c" is new. The claim that "a" is
        // already on disk is honoured by digest, so passing different bytes
        // under its old digest proves the row really was skipped.
        let mut stale = overlay("a", b"REWRITTEN");
        stale.digest = overlay_digest(b"one");
        let second = snapshot_of(vec![stale, overlay("c", b"three")]);
        save_campaign_project(
            &path,
            &second,
            Some(&first.digests()),
            ProjectScope::Session,
        )
        .unwrap();

        let loaded = load_campaign_project(&path).unwrap();
        let mut identities: Vec<&String> = loaded.overlays.keys().collect();
        identities.sort();
        assert_eq!(identities, vec!["a", "c"], "b was dropped, c was added");
        assert_eq!(
            loaded.overlays["a"].bytes.as_slice(),
            b"one",
            "a's row was left alone"
        );
        assert_eq!(loaded.overlays["c"].bytes.as_slice(), b"three");
        let _ = std::fs::remove_file(&path);
    }

    /// The fingerprint is what autosave compares to decide whether to write, so
    /// it has to notice a changed overlay while never touching its bytes.
    #[test]
    fn the_fingerprint_follows_the_digest() {
        let before = snapshot_of(vec![overlay("a", b"one")]);
        let same = snapshot_of(vec![overlay("a", b"one")]);
        let changed = snapshot_of(vec![overlay("a", b"other")]);
        assert_eq!(before.fingerprint(), same.fingerprint());
        assert_ne!(before.fingerprint(), changed.fingerprint());
    }

    fn temp_project(name: &str) -> PathBuf {
        crate::core::test_kits::unique_temp_path(name).with_extension("baboon")
    }

    fn identities_in(path: &Path) -> Vec<String> {
        let mut identities: Vec<String> = load_campaign_project(path)
            .unwrap()
            .overlays
            .into_keys()
            .collect();
        identities.sort();
        identities
    }

    /// A `.baboon` the user opened is not what the workspace writes to. It was,
    /// and so an exported mod's sidecar became a live file the moment it was
    /// opened: autosave rewrote it, and declining to save at exit deleted the
    /// stashed rows straight out of it — which is how an exported mod's project
    /// came back empty two sessions later.
    #[test]
    fn an_opened_project_is_never_the_autosave_target() {
        let recovery = temp_project("recovery");
        let opened = temp_project("opened");
        let snapshot = snapshot_of(vec![overlay("a", b"one")]);
        let project =
            ActiveCampaignProject::imported(recovery.clone(), opened.clone(), &snapshot, 0.0);
        assert_eq!(project.recovery_path, recovery);
        assert_eq!(project.project_path, Some(opened.clone()));
        assert_eq!(
            project.label(),
            opened.file_name().unwrap().to_string_lossy(),
            "the workspace is labelled with the project the user opened"
        );
    }

    /// An imported project's overlays have never been in the recovery file, so
    /// neither the digests nor the fingerprint may claim they have. Either one
    /// would let the first autosave decide there was nothing to write — leaving
    /// the workspace's live copy as whatever the last session left there.
    #[test]
    fn an_imported_project_replaces_a_stale_recovery_file() {
        let recovery = temp_project("stale-recovery");
        // What an earlier session of this workspace left behind.
        save_campaign_project(
            &recovery,
            &snapshot_of(vec![overlay("old", b"x")]),
            None,
            ProjectScope::Session,
        )
        .unwrap();

        let imported = snapshot_of(vec![overlay("new", b"y")]);
        let project = ActiveCampaignProject::imported(
            recovery.clone(),
            temp_project("opened"),
            &imported,
            0.0,
        );
        assert!(
            project.saved_digests.is_none(),
            "nothing is known about the recovery file, so it must be replaced whole"
        );
        assert_ne!(
            project.last_saved_fingerprint,
            imported.fingerprint(),
            "the recovery file does not hold these bytes yet, so a write is due"
        );
        // Exactly what `checkpoint_campaign_project` then does with them.
        save_campaign_project(
            &recovery,
            &imported,
            project.saved_digests.as_ref(),
            ProjectScope::Session,
        )
        .unwrap();
        assert_eq!(
            identities_in(&recovery),
            vec!["new"],
            "the stale row was replaced, not merged into"
        );
        let _ = fs::remove_file(&recovery);
    }

    fn autosave_of(project: &ActiveCampaignProject, revision: u64) -> CampaignProjectWrite {
        let snapshot = snapshot_of(vec![overlay("a", b"one")]);
        CampaignProjectWrite {
            revision,
            path: project.recovery_path.clone(),
            fingerprint: snapshot.fingerprint(),
            snapshot,
            on_disk: None,
            write_lock: project.write_lock.clone(),
            latest_write_revision: project.latest_write_revision.clone(),
        }
    }

    /// An autosave that panicked sent nothing, so its save stayed in flight and
    /// every later autosave was skipped for the session.
    #[test]
    fn an_autosave_that_panics_is_no_longer_in_flight() {
        let mut app = Baboon::for_test();
        let recovery = temp_project("panicking-autosave");
        let mut project = ActiveCampaignProject::adopted(recovery.clone(), &snapshot_of(Vec::new()), 0.0);
        project.save_in_flight = Some(3);
        project.latest_write_revision.store(3, Ordering::SeqCst);
        let write = autosave_of(&project, 3);
        app.model.kits[0].project.active = Some(project);

        let ctx = egui::Context::default();
        crate::app::shell::with_panicking_workers(|| {
            write_campaign_project_in_background(&app.tx, &ctx, write)
        });
        assert!(
            crate::app::shell::apply_next_worker_message(&mut app),
            "the autosave answered"
        );
        let project = app.model.kits[0].project.active.as_ref().unwrap();
        assert_eq!(project.save_in_flight, None);
        assert!(app.model.status.contains("crashed"), "{}", app.model.status);
        let _ = fs::remove_file(&recovery);
    }

    /// The writer lock guards only the order of writes. A writer that panicked
    /// while holding it poisoned it, and every later checkpoint then failed.
    #[test]
    fn a_poisoned_writer_lock_does_not_stop_later_saves() {
        let recovery = temp_project("poisoned-lock");
        let project = ActiveCampaignProject::adopted(recovery.clone(), &snapshot_of(Vec::new()), 0.0);
        project.latest_write_revision.store(1, Ordering::SeqCst);
        let lock = project.write_lock.clone();
        let _ = std::thread::spawn(move || {
            let _guard = lock.lock().unwrap();
            panic!("a writer fell over while holding the lock");
        })
        .join();
        assert!(project.write_lock.is_poisoned());

        let (tx, rx) = std::sync::mpsc::channel();
        write_campaign_project_in_background(&tx, &egui::Context::default(), autosave_of(&project, 1));
        let Ok(WorkerMessage::CampaignProjectSaved { result, .. }) =
            rx.recv_timeout(std::time::Duration::from_secs(10))
        else {
            panic!("the autosave did not answer");
        };
        let identities = load_campaign_project(&recovery).map(|loaded| loaded.overlays.len());
        let _ = fs::remove_file(&recovery);
        assert_eq!(result, Ok(()));
        assert_eq!(identities.ok(), Some(1), "the write reached the file");
    }

    /// The recovery file the workspace autosaves to is picked back up as-is, so
    /// it needs neither a rewrite nor a full replace until something changes.
    #[test]
    fn an_adopted_recovery_file_is_believed() {
        let recovery = temp_project("adopted");
        let snapshot = snapshot_of(vec![overlay("a", b"one")]);
        let project = ActiveCampaignProject::adopted(recovery, &snapshot, 0.0);
        assert_eq!(project.saved_digests, Some(snapshot.digests()));
        assert_eq!(project.last_saved_fingerprint, snapshot.fingerprint());
        assert_eq!(project.project_path, None);
        assert_eq!(
            project.label(),
            "unsaved",
            "a recovery file is not a project the user named"
        );
    }

    /// Baboon's own recovery files are not save targets, and a session that
    /// recorded one — every session written while the two were the same file —
    /// must not come back reading as though the user had a project open.
    #[test]
    fn recovery_files_are_recognized_as_baboons_own() {
        assert!(is_campaign_recovery_file(&campaign_recovery_path(Some(
            Path::new("/games/evolved/Paks")
        ))));
        assert!(is_campaign_recovery_file(&campaign_recovery_path(None)));
        assert!(!is_campaign_recovery_file(Path::new(
            "/games/evolved/Paks/~mods/mymod_P.baboon"
        )));
        // A name the user chose that only starts like Baboon's is theirs.
        assert!(!is_campaign_recovery_file(Path::new(
            "/projects/campaign_evolved_recovery_backup.baboon"
        )));
    }

    /// Making a folder changes no overlay, no tab and no history, so if the
    /// autosave fingerprint ignored it the write would be skipped and the
    /// folder would be gone at the next launch — after looking, all session,
    /// exactly as though it had been saved.
    #[test]
    fn the_autosave_fingerprint_notices_a_folder_only_change() {
        let base = snapshot_of(Vec::new());
        let mut with_folder = base.clone();
        with_folder.folders = ["objects/vehicles".to_owned()].into_iter().collect();
        assert_ne!(base.fingerprint(), with_folder.fingerprint());

        // And a different folder is a different session.
        let mut other = base.clone();
        other.folders = ["objects/characters".to_owned()].into_iter().collect();
        assert_ne!(with_folder.fingerprint(), other.fingerprint());

        // Same set, same fingerprint — otherwise every tick would rewrite.
        let mut repeat = base;
        repeat.folders = ["objects/vehicles".to_owned()].into_iter().collect();
        assert_eq!(with_folder.fingerprint(), repeat.fingerprint());
    }

    /// A `.baboon` written before folders existed must still open.
    ///
    /// An added table needs no `CAMPAIGN_PROJECT_VERSION` bump: it is purely
    /// additive, so an older build ignores it and a newer one reads its
    /// absence as "no folders". (The file written here is version 1, so it
    /// also goes through the version 1 upgrade on the way in.)
    #[test]
    fn a_project_written_before_the_folders_table_still_opens() {
        let path = std::env::temp_dir().join(format!(
            "baboon-project-v1-{}-{}.baboon",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // The v1 schema, written literally — no `folders` table.
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE project (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     version INTEGER NOT NULL,
                     game TEXT NOT NULL,
                     source_path TEXT NOT NULL,
                     selected_identity TEXT
                 );
                 CREATE TABLE tabs (
                     position INTEGER PRIMARY KEY,
                     identity TEXT NOT NULL UNIQUE,
                     label TEXT NOT NULL,
                     group_tag INTEGER NOT NULL,
                     logical_path TEXT NOT NULL,
                     kind TEXT NOT NULL,
                     package TEXT,
                     floating INTEGER NOT NULL
                 );
                 CREATE TABLE overlays (
                     identity TEXT PRIMARY KEY,
                     group_tag INTEGER NOT NULL,
                     logical_path TEXT NOT NULL,
                     kind TEXT NOT NULL,
                     package TEXT,
                     bytes BLOB NOT NULL
                 );
                 CREATE TABLE history (
                     identity TEXT NOT NULL,
                     stack TEXT NOT NULL,
                     position INTEGER NOT NULL,
                     label TEXT NOT NULL,
                     bytes BLOB NOT NULL,
                     PRIMARY KEY (identity, stack, position)
                 );
                 INSERT INTO project (id, version, game, source_path, selected_identity)
                 VALUES (1, 1, 'haloce_evolved', 'Paks', NULL);",
            )
            .unwrap();
        drop(connection);

        let loaded = load_campaign_project(&path).expect("a v1 project still opens");
        assert!(loaded.folders.is_empty());

        // And saving it forward adds the table without disturbing anything.
        let mut forward = loaded;
        forward.folders = ["objects/vehicles".to_owned()].into_iter().collect();
        save_campaign_project(&path, &forward, None, ProjectScope::Session).unwrap();
        let reloaded = load_campaign_project(&path).unwrap();
        assert_eq!(reloaded.folders, forward.folders);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn campaign_project_round_trips_binary_overlays_and_tab_order() {
        let path = std::env::temp_dir().join(format!(
            "baboon-project-{}-{}.baboon",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let overlay = CampaignProjectOverlay {
            identity: "12345678:objects/test".to_owned(),
            group_tag: 0x1234_5678,
            logical_path: "objects/test".to_owned(),
            kind: CampaignProjectTagKind::Existing,
            package: None,
            digest: overlay_digest(&[0, 1, 2, 0xff]),
            bytes: Arc::new(vec![0, 1, 2, 0xff]),
            copied_from: None,
        };
        let snapshot = CampaignProjectSnapshot {
            game: "haloce_evolved".to_owned(),
            source_path: PathBuf::from("Paks"),
            selected_identity: Some(overlay.identity.clone()),
            tabs: vec![CampaignProjectTab {
                identity: overlay.identity.clone(),
                label: "objects/test.weapon".to_owned(),
                group_tag: overlay.group_tag,
                logical_path: overlay.logical_path.clone(),
                kind: overlay.kind,
                package: None,
                floating: false,
            }],
            overlays: HashMap::from([(overlay.identity.clone(), overlay.clone())]),
            history: BTreeMap::from([(
                overlay.identity.clone(),
                TagHistory {
                    undo: vec![HistoryStep {
                        id: 1,
                        label: "Edit color".to_owned(),
                        bytes: Arc::new(vec![7, 7, 7]),
                    }],
                    redo: vec![HistoryStep {
                        id: 2,
                        label: "Block edit".to_owned(),
                        bytes: Arc::new(vec![9]),
                    }],
                    revision: 3,
                },
            )]),
            folders: ["objects/vehicles".to_owned(), "sound/new".to_owned()]
                .into_iter()
                .collect(),
        };
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
        let loaded = load_campaign_project(&path).unwrap();
        assert_eq!(loaded.tabs.len(), 1);
        assert_eq!(loaded.tabs[0].identity, overlay.identity);
        assert_eq!(
            loaded.overlays[&loaded.tabs[0].identity].bytes,
            overlay.bytes
        );
        // The session, not just the files: which tags were open, what was
        // edited, and the steps that got there.
        let restored = &loaded.history[&overlay.identity];
        assert_eq!(restored.undo.len(), 1);
        assert_eq!(restored.undo[0].label, "Edit color");
        assert_eq!(*restored.undo[0].bytes, vec![7, 7, 7]);
        assert_eq!(restored.redo.len(), 1);
        assert_eq!(restored.redo[0].label, "Block edit");
        assert_eq!(*restored.redo[0].bytes, vec![9]);
        // A folder no tag has landed in exists nowhere but the workspace, so
        // without this it is gone on the next launch.
        assert_eq!(loaded.folders, snapshot.folders);

        // The same snapshot written as a mod's sidecar carries the tags and
        // nothing about how they were arrived at: that file is downloaded by
        // whoever installs the mod.
        let sidecar = path.with_extension("sidecar.baboon");
        save_campaign_project(&sidecar, &snapshot, None, ProjectScope::ModSidecar).unwrap();
        let published = load_campaign_project(&sidecar).unwrap();
        assert!(
            published.history.is_empty(),
            "an exported mod must not ship the author's undo history"
        );
        assert!(
            published.folders.is_empty(),
            "an exported mod must not ship the author's workspace folders"
        );
        assert_eq!(published.overlays.len(), snapshot.overlays.len());
        assert!(published.tabs.is_empty(), "an exported mod must not ship the author's open tabs");
        assert!(published.selected_identity.is_none());
        assert_eq!(
            published.source_path,
            PathBuf::new(),
            "an exported mod must not ship the author's install path"
        );
        let _ = fs::remove_file(&sidecar);

        let connection = Connection::open(&path).unwrap();
        connection
            .execute("UPDATE project SET version = 99 WHERE id = 1", [])
            .unwrap();
        drop(connection);
        assert!(
            load_campaign_project(&path)
                .unwrap_err()
                .contains("Unsupported Baboon project version")
        );
        let _ = fs::remove_file(path);
    }

    /// Export resolves each stashed overlay back to a tag by identity string,
    /// taking the first entry that produces a match. Two tags sharing an
    /// identity would therefore send one tag's edited bytes to the other's
    /// path in the container -- a mod that builds and does the wrong thing, or
    /// nothing.
    #[test]
    fn container_tag_identities_are_unique() {
        static PAKS: std::sync::LazyLock<&'static str> =
            std::sync::LazyLock::new(|| crate::core::test_kits::leak(&crate::core::test_kits::ce_paks()));
        if !std::path::Path::new(*PAKS).exists() {
            eprintln!("skipping: Campaign Evolved not present");
            return;
        }
        let defs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("definitions");
        let names = crate::core::format::TagNameIndex::load_from_definitions(&defs);
        let loaded = crate::core::source::load_iostore_container_set(
            std::path::PathBuf::from(*PAKS),
            &names,
            &defs,
        )
        .expect("mount container set");

        let mut seen: HashMap<String, String> = HashMap::new();
        let mut collisions = Vec::new();
        let mut identified = 0usize;
        for entry in loaded.entries.iter().chain(loaded.all_entries.iter()) {
            let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
                continue;
            };
            identified += 1;
            let location = match &entry.location {
                TagEntryLocation::Container {
                    container,
                    rel_path,
                } => format!("container {container}: {rel_path}"),
                TagEntryLocation::NewContainer { package, .. } => format!("new: {package}"),
                _ => "other".to_owned(),
            };
            match seen.get(&identity) {
                Some(existing) if *existing != location => {
                    collisions.push(format!("{identity}: {existing} vs {location}"));
                }
                Some(_) => {}
                None => {
                    seen.insert(identity, location);
                }
            }
        }
        eprintln!("{identified} identified tag(s), {} distinct", seen.len());
        assert!(
            collisions.is_empty(),
            "{} identity collision(s):\n{}",
            collisions.len(),
            collisions
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    // Every saved format Baboon reads, fed through the real readers from the
    // synthetic samples in `testdata/compat` (see its README; regenerate with
    // `gen_samples.py`). Old files must keep loading, files a newer build wrote
    // must not be destroyed by this one, and the cases a reader refuses are
    // pinned beside the ones it accepts, so a reader that accepted everything
    // would fail here too.

    #[test]
    fn compat_projects() {
        use crate::app::mods::project::{
            ProjectScope, is_campaign_recovery_file, load_campaign_project, save_campaign_project,
        };
        let project = compat_samples().join("project");
        let recovery = project.join("campaign_evolved_recovery-46ec1ffb674b.baboon");
        assert!(is_campaign_recovery_file(&recovery));
        assert!(!is_campaign_recovery_file(
            &project.join("user_project.history_table_only.baboon")
        ));
        // Opening a project never writes to it, upgraded or not.
        let before = std::fs::read(&recovery).unwrap();
        let (snap, upgraded) =
            crate::app::mods::project::load_campaign_project_upgrading(&recovery).expect("recovery");
        assert!(upgraded, "the sample is version 1");
        assert_eq!(std::fs::read(&recovery).unwrap(), before, "opening the project changed it");
        assert_eq!(snap.game, "haloce_evolved");
        assert_eq!(snap.tabs.len(), 4);
        assert_eq!(snap.overlays.len(), 2);
        assert_eq!(snap.folders.len(), 2);
        // Version 1 spelled tag paths with `/`; they are read as tag paths.
        let marine = r"62697064:objects\characters\marine\marine";
        assert_eq!(snap.selected_identity.as_deref(), Some(marine));
        assert!(snap.folders.contains(r"objects\my_new_folder"), "{:?}", snap.folders);
        assert_eq!(
            snap.overlays[r"7472616b:objects\foo\bar"].package.as_deref(),
            Some("/Game/Tags/objects/foo/bar-camera_track"),
            "a package is an Unreal path, and keeps its `/`"
        );
        // Version 2 holds the same project already spelled that way.
        let (current, upgraded) = crate::app::mods::project::load_campaign_project_upgrading(
            &project.join("user_project.version2.baboon"),
        )
        .expect("version 2");
        assert!(!upgraded);
        assert_eq!(
            current.tabs.iter().map(|tab| (&tab.identity, &tab.logical_path)).collect::<Vec<_>>(),
            snap.tabs.iter().map(|tab| (&tab.identity, &tab.logical_path)).collect::<Vec<_>>()
        );
        assert_eq!(current.folders, snap.folders);
        assert_eq!(
            current.history.keys().collect::<Vec<_>>(),
            snap.history.keys().collect::<Vec<_>>()
        );
        let history = &snap.history[marine];
        assert_eq!(
            (history.undo.len(), history.redo.len()),
            (2, 1),
            "a stack name this build does not know is skipped"
        );
        // The recovery file is named by sha256(source_path); the loader compares
        // source_path exactly, so renormalizing the root orphans the file.
        let expected = {
            use sha2::Digest;
            let digest = sha2::Sha256::digest(snap.source_path.to_string_lossy().as_bytes());
            digest[..6]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        assert_eq!(expected, "46ec1ffb674b");
        // And the name the app actually derives, so a change to the derivation
        // fails here rather than only a hand-computed copy of it.
        assert_eq!(
            crate::app::mods::project::campaign_recovery_path(Some(&snap.source_path))
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            Some("campaign_evolved_recovery-46ec1ffb674b.baboon".to_owned())
        );

        let scratch = unique_temp_dir("project");
        // An adopted version 1 recovery file is saved over itself, with nothing
        // taken as already on disk: every row comes back in the new spelling,
        // none in the old.
        let upgraded_copy = scratch.join("upgraded.baboon");
        std::fs::copy(&recovery, &upgraded_copy).unwrap();
        save_campaign_project(&upgraded_copy, &snap, None, ProjectScope::Session).unwrap();
        let (reopened, upgraded) =
            crate::app::mods::project::load_campaign_project_upgrading(&upgraded_copy).unwrap();
        assert!(!upgraded, "the save wrote version 2");
        let mut identities: Vec<&String> = reopened.tabs.iter().map(|tab| &tab.identity).collect();
        identities.extend(reopened.overlays.keys());
        identities.extend(reopened.history.keys());
        identities.extend(&reopened.folders);
        assert!(identities.iter().all(|identity| !identity.contains('/')), "{identities:?}");
        assert_eq!(reopened.overlays.len(), snap.overlays.len(), "no row was left behind");
        assert_eq!(reopened.history.len(), snap.history.len());

        let out = scratch.join("roundtrip.baboon");
        save_campaign_project(&out, &snap, None, ProjectScope::Session).unwrap();
        let back = load_campaign_project(&out).unwrap();
        let identities =
            |snap: &CampaignProjectSnapshot| snap.tabs.iter().map(|tab| tab.identity.clone()).collect::<Vec<_>>();
        assert_eq!(identities(&back), identities(&snap));
        assert_eq!(back.folders, snap.folders);
        let _ = std::fs::remove_dir_all(&scratch);

        let legacy = load_campaign_project(&project.join("user_project.history_table_only.baboon"))
            .expect("history table only");
        assert_eq!(legacy.history[marine].undo.len(), 1);
        let original = load_campaign_project(&project.join("user_project.original_v1_schema.baboon"))
            .expect("original schema");
        assert!(original.history.is_empty() && original.folders.is_empty());
        for rejected in [
            "rejected.version3.baboon",
            "rejected.game_halo3_mcc.baboon",
            "rejected.unknown_kind.baboon",
        ] {
            assert!(
                load_campaign_project(&project.join(rejected)).is_err(),
                "{rejected} must be refused"
            );
        }
    }

    /// A Campaign Evolved tag's project identity is `{group:08x}:{logical path}`,
    /// the display path lowered without its extension. Dotted names keep their
    /// dots (bb6315b); an identity written before that, cut at the last dot, still
    /// finds its tag when only one tag had it.
    #[test]
    fn compat_campaign_identities() {
        let container = |logical: &str, group: &[u8; 4], extension: &str| TagEntry {
            key: crate::core::source::container_entry_key(
                "pakchunk0-WinGDK",
                &format!("Meteorite/Content/Tags/{logical}-{extension}.ubulk"),
            ),
            display_path: format!("{}.{extension}", tag_path::from_unreal(logical)),
            group_tag: u32::from_be_bytes(*group),
            group_name: Some(extension.to_owned()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: format!("Meteorite/Content/Tags/{logical}-{extension}.ubulk"),
            },
        };
        let identity = |entry: &TagEntry| campaign_entry_project_parts(entry).unwrap().0;
        assert_eq!(
            identity(&container("objects/characters/marine/marine", b"bipd", "biped")),
            r"62697064:objects\characters\marine\marine"
        );
        assert_eq!(
            identity(&container("Levels/V1.2/Bitmaps/Rock", b"bitm", "bitmap")),
            r"6269746d:levels\v1.2\bitmaps\rock"
        );
        assert_eq!(
            identity(&container("sound/machines/piston_close2.l", b"snd!", "sound")),
            r"736e6421:sound\machines\piston_close2.l"
        );
        let package = "/Game/Tags/objects/foo/bar-camera_track";
        assert_eq!(
            crate::core::tag_key::new_tag_entry_key(package),
            compat_json("tag_keys.json")["newtag_ce"].as_str().unwrap()
        );
        let authored = TagEntry {
            key: crate::core::tag_key::new_tag_entry_key(package),
            display_path: r"objects\foo\bar.camera_track".to_owned(),
            group_tag: u32::from_be_bytes(*b"trak"),
            group_name: Some("camera_track".to_owned()),
            location: TagEntryLocation::NewContainer {
                template: crate::core::source::NewContainerTemplate::Derived {
                    group: "camera_track".to_owned(),
                },
                package: package.to_owned(),
                group_tag: u32::from_be_bytes(*b"trak"),
            },
        };
        let (new_identity, _, kind, new_package) = campaign_entry_project_parts(&authored).unwrap();
        assert_eq!(new_identity, r"7472616b:objects\foo\bar");
        assert_eq!(kind, CampaignProjectTagKind::New);
        assert_eq!(new_package.as_deref(), Some(package));

        // The project file holding both spellings, against a mounted source with
        // one dotted tag in it. It is a version 1 file, read upgraded.
        let snap = crate::app::mods::project::load_campaign_project(
            &compat_samples().join("project/user_project.dotted_identities.baboon"),
        )
        .expect("dotted identities");
        let tabs: Vec<&str> = snap.tabs.iter().map(|tab| tab.identity.as_str()).collect();
        assert_eq!(
            tabs,
            [
                r"6269746d:levels\v1.2\bitmaps\rock",
                r"6269746d:levels\v1",
                r"736e6421:sound\machines\piston_close2.l",
            ]
        );
        let mut app = Baboon::for_test();
        let mounted = |entries: Vec<TagEntry>| LoadedSourceData {
            label: "ce".to_owned(),
            source: TagSource::LooseFolder {
                root: PathBuf::from("/ce"),
                game: None,
                definitions_root: PathBuf::new(),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: entries.into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        };
        let rock = container("levels/v1.2/bitmaps/rock", b"bitm", "bitmap");
        app.install_loaded_source(mounted(vec![rock.clone()]));
        for tab in &tabs[..2] {
            assert_eq!(
                app.model.campaign_entry_for_identity(0, tab).map(|entry| entry.key),
                Some(rock.key.clone()),
                "{tab}"
            );
        }
        assert!(app.model.campaign_entry_for_identity(0, tabs[2]).is_none());
        // Two tags that had the same old identity: neither is guessed.
        app.install_loaded_source(mounted(vec![
            rock,
            container("levels/v1.3/bitmaps/rock", b"bitm", "bitmap"),
        ]));
        assert!(app.model.campaign_entry_for_identity(0, tabs[1]).is_none());
        assert!(app.model.campaign_entry_for_identity(0, tabs[0]).is_some());
    }

    /// A stashed new tag that can never be placed leaves the retry queue and
    /// says why. It used to stay queued, and adoption runs every frame, so it
    /// redid the entry scans and the parse every frame for the whole session.
    #[test]
    fn an_overlay_that_cannot_be_placed_is_not_retried_every_frame() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::SingleFile {
                path: PathBuf::from("a.model"),
            },
            names: TagNameIndex::default(),
            game: None,
            entries: Vec::new().into(),
            tree: TagTree::default(),
            group_tree: TagTree::default(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        let mut project = ActiveCampaignProject::fresh(PathBuf::from("recovery.baboon"), 0.0);
        project.pending_new_overlays.push(CampaignProjectOverlay {
            identity: "tag:unknown".to_owned(),
            group_tag: u32::from_be_bytes(*b"zzzz"),
            logical_path: "objects/unknown".to_owned(),
            kind: CampaignProjectTagKind::New,
            package: None,
            bytes: Arc::new(Vec::new()),
            digest: [0; 32],
            copied_from: None,
        });
        app.model.kits[0].project.active = Some(project);

        app.adopt_pending_new_overlays(0);

        let queue = &app.model.kits[0]
            .project.active
            .as_ref()
            .unwrap()
            .pending_new_overlays;
        assert!(queue.is_empty(), "dropped from the retry queue");
        assert!(app.model.status.contains("Could not restore 1"), "{}", app.model.status);
    }

    // Characterization of Campaign Evolved project persistence and mod-export
    // review, without an install.
    //
    // The source is a container set with no containers mounted: its browser
    // entries are container tags, and their documents are built from the
    // Campaign Evolved definitions. That reaches everything that works off the
    // entries and documents -- capture, the recovery file, autosave, the stash,
    // the close prompt's stash and discard, the export review -- and stops where
    // a real `.utoc` would be read or written: building a mod container, and
    // telling a stashed tag apart from the shipped one, need an install
    // (`mod_override_tests.rs` covers those against `BLAM_TEST_CE`).

    const GROUP: &str = "point_physics";
    const FRICTION: &str = "air friction";

    /// A stand-in `Paks` directory, and the recovery file Baboon keys off it.
    struct CeKit {
        root: PathBuf,
    }

    impl CeKit {
        fn new(name: &str) -> Self {
            let root = fs::canonicalize(crate::core::test_kits::unique_temp_dir(name)).unwrap();
            Self { root }
        }

        fn recovery(&self) -> PathBuf {
            campaign_recovery_path(Some(&self.root))
        }

        fn entry(&self, path: &str) -> TagEntry {
            TagEntry {
                key: format!("ublock:pakchunk0:{path}"),
                display_path: format!("{path}.{GROUP}"),
                group_tag: group_tag("haloce_evolved", GROUP),
                group_name: Some(GROUP.to_owned()),
                location: TagEntryLocation::Container {
                    container: 0,
                    rel_path: format!("Tags/{path}-{GROUP}.ubulk"),
                },
            }
        }

        /// A container tag's project identity: its group, then its path without
        /// the extension.
        fn identity(&self, path: &str) -> String {
            format!("{:08x}:{path}", group_tag("haloce_evolved", GROUP))
        }

        /// An app with this source installed and `paths` open, the first one
        /// selected.
        fn app(&self, paths: &[&str]) -> Baboon {
            let entries: Vec<TagEntry> = paths.iter().map(|path| self.entry(path)).collect();
            let mut app = Baboon::for_test();
            app.install_loaded_source(LoadedSourceData {
                label: "Campaign Evolved".to_owned(),
                source: TagSource::IoStoreContainerSet {
                    root: self.root.clone(),
                    containers: Vec::new(),
                    index: Default::default(),
                    packages: Default::default(),
                    shipped: Default::default(),
                },
                names: TagNameIndex::load_game(&locate_definitions_root(), GameId::CampaignEvolved)
                    .unwrap(),
                game: Some(GameId::CampaignEvolved),
                entries: entries.clone().into(),
                tree: TagTree::default(),
                group_tree: TagTree::default(),
                all_entries: entries.clone(),
                reverse_dependencies: None,
                initial_tag: None,
                key_hints: Default::default(),
                complete_scan: false,
                chosen_kit_layout: None,
            });
            for entry in entries.iter().rev() {
                let tag = TagFile::new(definition("haloce_evolved", GROUP)).unwrap();
                app.model.kits[0]
                    .parsed_tags
                    .insert(entry.key.clone(), TagDocument::clean(tag));
                app.kit_and_view(0).open_tag_pane(&entry.key);
            }
            app.model.kits[0].selected_key = Some(entries[0].key.clone());
            app
        }
    }

    impl Drop for CeKit {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.recovery());
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn key(path: &str) -> String {
        format!("ublock:pakchunk0:{path}")
    }

    fn friction_in(bytes: &[u8]) -> Option<f32> {
        real_of(&TagFile::read_from_bytes(bytes).ok()?, FRICTION)
    }

    /// One frame at `time` running the autosave.
    fn autosave_at(app: &mut Baboon, ctx: &egui::Context, time: f64) {
        let _ = crate::app::run_ui_test(ctx, screen(Vec::new(), time), |ui| {
            app.maybe_autosave_campaign_projects(ui.ctx())
        });
    }

    fn project(app: &Baboon) -> &ActiveCampaignProject {
        app.model.kits[0].project.active.as_ref().expect("a project")
    }

    fn step(id: u64, label: &str, bytes: &[u8]) -> HistoryStep {
        HistoryStep {
            id,
            label: label.to_owned(),
            bytes: Arc::new(bytes.to_vec()),
        }
    }

    fn kind_overlay(identity: &str, kind: CampaignProjectTagKind, bytes: &[u8]) -> CampaignProjectOverlay {
        let (_, logical_path) = identity.split_once(':').unwrap();
        CampaignProjectOverlay {
            identity: identity.to_owned(),
            group_tag: 0x7070_6879,
            logical_path: logical_path.to_owned(),
            kind,
            package: (kind == CampaignProjectTagKind::New)
                .then(|| format!("/Game/Tags/{logical_path}")),
            digest: overlay_digest(bytes),
            bytes: Arc::new(bytes.to_vec()),
            copied_from: None,
        }
    }

    /// `snapshot` as it reads back: history revisions are not stored.
    fn without_revisions(snapshot: &CampaignProjectSnapshot) -> CampaignProjectSnapshot {
        let mut snapshot = snapshot.clone();
        for history in snapshot.history.values_mut() {
            history.revision = 0;
        }
        snapshot
    }

    /// Everything a project holds, written and read back.
    #[test]
    fn a_saved_project_loads_back_field_for_field() {
        let kit = CeKit::new("project-round-trip");
        let existing = "70706879:objects/rock.point_physics";
        let new = "70706879:objects/mine/pebble.point_physics";
        let binary: Vec<u8> = (0..=255).chain([0, 0, 255]).collect();
        let snapshot = CampaignProjectSnapshot {
            game: "haloce_evolved".to_owned(),
            source_path: kit.root.clone(),
            selected_identity: Some(new.to_owned()),
            tabs: vec![
                CampaignProjectTab {
                    identity: new.to_owned(),
                    label: "objects/mine/pebble.point_physics".to_owned(),
                    group_tag: 0x7070_6879,
                    logical_path: "objects/mine/pebble.point_physics".to_owned(),
                    kind: CampaignProjectTagKind::New,
                    package: Some("/Game/Tags/objects/mine/pebble-point_physics".to_owned()),
                    floating: false,
                },
                CampaignProjectTab {
                    identity: existing.to_owned(),
                    label: "objects/rock.point_physics".to_owned(),
                    group_tag: 0x7070_6879,
                    logical_path: "objects/rock.point_physics".to_owned(),
                    kind: CampaignProjectTagKind::Existing,
                    package: None,
                    floating: false,
                },
            ],
            overlays: HashMap::from([
                (
                    existing.to_owned(),
                    kind_overlay(existing, CampaignProjectTagKind::Existing, &binary),
                ),
                (
                    new.to_owned(),
                    kind_overlay(new, CampaignProjectTagKind::New, b"new tag bytes"),
                ),
            ]),
            history: BTreeMap::from([(
                existing.to_owned(),
                TagHistory {
                    undo: vec![step(1, "Edit", b"first"), step(2, "Edit", b"second")],
                    redo: vec![step(3, "Block edit", b"undone")],
                    revision: 7,
                },
            )]),
            folders: BTreeSet::from(["objects/mine".to_owned(), "levels/new".to_owned()]),
        };
        let path = kit.root.join("project.baboon");

        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
        let loaded = load_campaign_project(&path).unwrap();

        assert_eq!(loaded.game, "haloce_evolved");
        assert_eq!(loaded.source_path, kit.root);
        assert_eq!(loaded.selected_identity.as_deref(), Some(new));
        let tabs = |snapshot: &CampaignProjectSnapshot| {
            snapshot
                .tabs
                .iter()
                .map(|tab| {
                    (
                        tab.identity.clone(),
                        tab.label.clone(),
                        tab.group_tag,
                        tab.logical_path.clone(),
                        tab.kind,
                        tab.package.clone(),
                        tab.floating,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(tabs(&loaded), tabs(&snapshot), "tabs, in order");
        assert_eq!(loaded.overlays.len(), 2);
        for (identity, expected) in &snapshot.overlays {
            let got = &loaded.overlays[identity];
            assert_eq!(*got.bytes, *expected.bytes, "{identity}");
            assert_eq!(got.digest, expected.digest);
            assert_eq!(got.kind, expected.kind);
            assert_eq!(got.package, expected.package);
            assert_eq!(got.logical_path, expected.logical_path);
            assert_eq!(got.group_tag, expected.group_tag);
        }
        let history = &loaded.history[existing];
        let steps = |steps: &[HistoryStep]| {
            steps
                .iter()
                .map(|step| (step.id, step.label.clone(), step.bytes.to_vec()))
                .collect::<Vec<_>>()
        };
        assert_eq!(steps(&history.undo), steps(&snapshot.history[existing].undo));
        assert_eq!(steps(&history.redo), steps(&snapshot.history[existing].redo));
        // QUIRK: the journal revision is not stored; it reads back as zero.
        assert_eq!(history.revision, 0);
        assert_eq!(loaded.folders, snapshot.folders);
        // The fingerprint covers the revision too, so it is the one difference.
        assert_eq!(loaded.fingerprint(), without_revisions(&snapshot).fingerprint());
        assert_ne!(loaded.fingerprint(), snapshot.fingerprint());

        // A mod's sidecar project carries no history.
        let sidecar = kit.root.join("sidecar.baboon");
        save_campaign_project(&sidecar, &snapshot, None, ProjectScope::ModSidecar).unwrap();
        let loaded = load_campaign_project(&sidecar).unwrap();
        assert!(loaded.history.is_empty());
        assert_eq!(loaded.overlays.len(), 2);
    }

    /// A copy Baboon wrote into a mounted container is filed as new, but it is
    /// already a container entry: opening the project maps its overlay to that
    /// entry instead of registering a second, in-memory one beside it.
    #[test]
    fn opening_a_project_does_not_register_a_mounted_copy_twice() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-open-authored-copy");
        let mut app = kit.app(&["objects/copy"]);
        let identity = kit.identity("objects/copy");
        let bytes = TagFile::new(definition("haloce_evolved", GROUP))
            .unwrap()
            .write_to_bytes()
            .unwrap();
        let mut snapshot = snapshot_of(vec![kind_overlay(&identity, CampaignProjectTagKind::New, &bytes)]);
        snapshot.source_path = kit.root.clone();

        app.open_campaign_project_snapshot(
            0,
            OpenedProject {
                path: kit.root.join("copy.baboon"),
                snapshot,
                recovery_writable: true,
                note: None,
            },
            1.0,
            &crate::app::loose_fixture::ctx(),
        );

        let source = app.model.kits[0].source.as_ref().unwrap();
        let named: Vec<&TagEntry> = source
            .entries
            .iter()
            .chain(source.all_entries.iter())
            .filter(|entry| entry.display_path.starts_with("objects/copy."))
            .collect();
        assert!(!named.is_empty());
        assert!(
            named
                .iter()
                .all(|entry| matches!(entry.location, TagEntryLocation::Container { .. })),
            "no in-memory entry was registered beside the mounted copy"
        );
    }

    /// A stashed new tag that is not an open tab still gets its undo trail
    /// back when the project opens, and its document is recorded as the
    /// overlay's bytes so the checkpoint does not serialize it again.
    #[test]
    fn opening_a_project_restores_a_closed_new_tags_history() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-open-closed-new");
        let mut app = kit.app(&["objects/rock"]);
        let identity = kit.identity("objects/fresh");
        let bytes = TagFile::new(definition("haloce_evolved", GROUP))
            .unwrap()
            .write_to_bytes()
            .unwrap();
        let mut snapshot = snapshot_of(vec![kind_overlay(&identity, CampaignProjectTagKind::New, &bytes)]);
        snapshot.source_path = kit.root.clone();
        snapshot.history.insert(
            identity.clone(),
            TagHistory { undo: vec![step(1, "Edit", &bytes)], redo: Vec::new(), revision: 0 },
        );

        app.open_campaign_project_snapshot(
            0,
            OpenedProject {
                path: kit.root.join("fresh.baboon"),
                snapshot,
                recovery_writable: true,
                note: None,
            },
            1.0,
            &crate::app::loose_fixture::ctx(),
        );

        let Some(key) = app.model.campaign_entry_for_identity(0, &identity).map(|entry| entry.key) else {
            eprintln!("skipping: the new tag could not be placed ({})", app.model.status);
            return;
        };
        assert!(!app.model.kits[0].open_tabs.contains(&key), "the new tag is not a tab");
        let document = &app.model.kits[0].parsed_tags[&key];
        assert!(document.journal.can_undo(), "the closed new tag lost its undo trail");
        assert!(!app.model.kits[0].restore.pending_history.contains_key(&key), "the trail was left staged");
        assert_eq!(project(&app).captured_revisions.get(&key), Some(&document.content_stamp()));
    }

    /// Opening a project whose source is already mounted applies it to the
    /// workspace that has it, instead of staging it for a load that never
    /// starts.
    #[test]
    fn opening_a_project_for_a_mounted_source_applies_it_there() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-open-mounted");
        // A container beside the root, so the root reads as a Paks folder.
        fs::write(kit.root.join("pakchunk0-Windows.utoc"), b"").unwrap();
        let mut app = kit.app(&["objects/rock"]);
        let snapshot = app.capture_campaign_project(0, 1.0).unwrap().expect("a snapshot");
        let path = kit.root.join("opened.baboon");
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

        app.begin_open_campaign_project_path(path.clone(), crate::app::loose_fixture::ctx());

        assert_eq!(app.model.kits.len(), 1, "no second workspace mounts the same paks");
        assert!(app.model.kits[0].project.pending.is_none(), "nothing left staged");
        assert_eq!(project(&app).project_path.as_deref(), Some(path.as_path()));
    }

    /// An overlay an older build filed under a dotted name's legacy identity is
    /// moved to the tag's current identity, so the lookups by key find it.
    #[test]
    fn a_legacy_identity_overlay_is_filed_under_the_current_identity() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-legacy-rekey");
        let path = "levels/v1.2/bitmaps/rock";
        let mut app = kit.app(&[path]);
        app.capture_campaign_project(0, 1.0).unwrap();
        let legacy = format!("{:08x}:levels/v1", group_tag("haloce_evolved", GROUP));
        app.model.kits[0]
            .project
            .active
            .as_mut()
            .unwrap()
            .overlays
            .insert(legacy.clone(), overlay(&legacy, b"stashed"));
        assert!(!app.model.tag_has_stashed_overlay(0, &key(path)), "missed by key");

        app.rekey_legacy_overlays(0);

        let project = app.model.kits[0].project.active.as_ref().unwrap();
        assert!(!project.overlays.contains_key(&legacy));
        assert_eq!(project.overlays[&kit.identity(path)].identity, kit.identity(path));
        assert!(project.saved_digests.is_none(), "the file is rewritten whole");
        assert!(app.model.tag_has_stashed_overlay(0, &key(path)));
    }

    /// A project from another machine looks for the install among the
    /// saved Campaign Evolved profiles and the open Campaign Evolved
    /// workspaces, not only the configured paths a restart leaves empty.
    #[test]
    fn a_projects_install_is_looked_for_in_profiles_and_open_workspaces() {
        let kit = CeKit::new("project-source-candidates");
        let mut app = kit.app(&["objects/rock"]);
        app.model.prefs.editing_kit_paths.clear();
        app.model.prefs.custom_editing_kit_profiles = vec![crate::app::prefs::CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked: false,
            id: "ce".to_owned(),
            name: "CE".to_owned(),
            game: GameId::CampaignEvolved.as_str().to_owned(),
            root: PathBuf::from("K/CE"),
            icon: None,
            tags_folder: None,
            data_folder: None,
        }];
        let candidates = app.model.campaign_source_candidates();
        assert!(candidates.contains(&PathBuf::from("K/CE")), "{candidates:?}");
        assert!(candidates.contains(&kit.root), "{candidates:?}");
    }

    /// The modified-tags signature names the same set whatever order the
    /// keys come in, and moves with the keys or the generation.
    #[test]
    fn the_modified_signature_follows_the_set_not_its_order() {
        let of = |dirty: &[&str], stashed: &[&str], generation| {
            modified_signature(dirty.iter().copied(), stashed.iter().copied(), generation)
        };
        assert_eq!(of(&["b", "a"], &["c"], 1), of(&["a"], &["c", "b"], 1));
        assert_ne!(of(&["a"], &[], 1), of(&["a", "b"], &[], 1));
        assert_ne!(of(&["a"], &[], 1), of(&["a"], &[], 2));
    }

    /// A tag whose edits live only in the stash still holds unsaved edits,
    /// so importing over it asks first, as it does for an open dirty tab.
    #[test]
    fn a_stashed_edit_with_no_open_document_counts_as_unsaved() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-stashed-unsaved");
        let mut app = kit.app(&["objects/rock"]);
        let rock = key("objects/rock");
        assert!(!app.model.holds_unsaved_edits(0, &rock));
        edit_field(&mut app, &rock, FRICTION, "0.25");
        app.capture_campaign_project(0, 1.0).unwrap();
        app.model.kits[0].parsed_tags.remove(&rock);
        assert!(app.model.holds_unsaved_edits(0, &rock), "the stashed edit was missed");
    }

    /// Undoing a tag back to how it was loaded takes its edit out of the stash,
    /// or the tag would still read as modified, export, and come back on the
    /// next launch.
    #[test]
    fn undoing_back_to_the_loaded_state_drops_the_stashed_edit() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-undo-to-saved");
        let mut app = kit.app(&["objects/rock"]);
        let rock = key("objects/rock");
        edit_field(&mut app, &rock, FRICTION, "0.25");
        app.capture_campaign_project(0, 1.0).unwrap();
        assert!(app.model.tag_has_stashed_overlay(0, &rock));

        let restored = app.model.kits[0]
            .parsed_tags
            .get_mut(&rock)
            .and_then(|document| document.journal.undo(&document.tag));
        app.restore_snapshot(&rock, restored, "Undo");
        assert!(!app.model.kits[0].parsed_tags[&rock].dirty.is_set(), "back as loaded");

        let snapshot = app.capture_campaign_project(0, 2.0).unwrap().expect("a snapshot");
        assert!(snapshot.overlays.is_empty(), "the undone edit is not stashed");
        assert!(!app.model.tag_has_stashed_overlay(0, &rock));
    }

    /// What the app captures: an overlay per dirty document, the open tabs, the
    /// selection, each document's undo trail and the folders made this session;
    /// a checkpoint writes exactly that to the recovery file.
    #[test]
    fn a_capture_holds_the_workspace_and_a_checkpoint_writes_it() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-capture");
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.25");
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.model.kits[0]
            .pending_container_folders
            .insert("objects/mine".to_owned());

        let snapshot = app.capture_campaign_project(0, 1.0).unwrap().expect("a snapshot");

        assert_eq!(snapshot.source_path, kit.root);
        assert_eq!(
            snapshot.overlays.keys().cloned().collect::<Vec<_>>(),
            vec![kit.identity("objects/rock")],
            "only the dirty document"
        );
        let rock = &snapshot.overlays[&kit.identity("objects/rock")];
        assert_eq!(rock.kind, CampaignProjectTagKind::Existing);
        assert_eq!(rock.package, None);
        assert_eq!(friction_in(&rock.bytes), Some(0.5));
        assert_eq!(
            *rock.bytes,
            app.model.kits[0].parsed_tags[&key("objects/rock")].tag.write_to_bytes().unwrap()
        );
        let open: Vec<String> = app.model.kits[0]
            .open_tabs
            .iter()
            .map(|key| kit.identity(&key["ublock:pakchunk0:".len()..]))
            .collect();
        assert_eq!(
            snapshot.tabs.iter().map(|tab| tab.identity.clone()).collect::<Vec<_>>(),
            open,
            "in open-tab order"
        );
        assert_eq!(
            snapshot.selected_identity.as_deref(),
            Some(kit.identity("objects/rock").as_str())
        );
        assert_eq!(snapshot.history.len(), 1, "only the edited document has history");
        let history = &snapshot.history[&kit.identity("objects/rock")];
        assert_eq!(history.undo.len(), 2);
        assert!(history.redo.is_empty());
        assert_eq!(friction_in(&history.undo[1].bytes), Some(0.25), "the state before the step");
        assert_eq!(snapshot.folders, BTreeSet::from(["objects/mine".to_owned()]));
        assert!(app.model.tag_has_stashed_overlay(0, &key("objects/rock")));
        assert!(!app.model.tag_has_stashed_overlay(0, &key("objects/stone")));
        assert_eq!(app.model.stashed_campaign_tags(0), vec!["objects/rock".to_owned()]);
        assert!(app.model.clearable_modifications(0).0, "the stash is offered for clearing");

        assert_eq!(app.checkpoint_campaign_project(0, 1.0), Ok(true));
        let written = load_campaign_project(&kit.recovery()).unwrap();
        assert_eq!(written.fingerprint(), without_revisions(&snapshot).fingerprint());
        assert_eq!(
            app.checkpoint_campaign_project(0, 2.0),
            Ok(false),
            "nothing changed, nothing written"
        );
        assert_eq!(project(&app).next_autosave_at, 2.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);

        // A loose kit has no project to capture.
        let loose = LooseKit::new("project-capture-loose", "halo3_mcc");
        let mut app = Baboon::for_test();
        loose.install(&mut app);
        assert!(matches!(app.capture_campaign_project(0, 1.0), Ok(None)));
        assert!(app.model.kits[0].project.active.is_none());
    }

    /// When the autosave writes: not before it is due, once something changed,
    /// never twice for the same state, and not while a write is in flight.
    #[test]
    fn autosave_writes_only_when_due_and_changed() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-autosave");
        let mut app = kit.app(&["objects/rock"]);
        let ctx = egui::Context::default();

        autosave_at(&mut app, &ctx, 10.0);
        assert_eq!(project(&app).next_autosave_at, 10.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
        assert_eq!(project(&app).revision, 0, "not due yet");
        assert!(project(&app).project_path.is_none(), "autosave never names a project");

        // Due, and never written: even an empty workspace is written once.
        autosave_at(&mut app, &ctx, 11.0);
        assert_eq!(project(&app).revision, 1);
        assert_eq!(project(&app).save_in_flight, Some(1));
        pump_until(&mut app, "the autosave", |app| {
            project(app).save_in_flight.is_none()
        });
        assert!(project(&app).saved_digests.is_some());
        assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());

        // Due again, nothing changed: no write.
        autosave_at(&mut app, &ctx, 12.0);
        assert_eq!(project(&app).revision, 1);
        assert_eq!(project(&app).save_in_flight, None);
        assert_eq!(project(&app).next_autosave_at, 12.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);

        // An edit is written at the next due tick, and not before.
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
        autosave_at(&mut app, &ctx, 12.5);
        assert_eq!(project(&app).revision, 1, "not due");
        autosave_at(&mut app, &ctx, 13.0);
        assert_eq!(project(&app).revision, 2);
        pump_until(&mut app, "the second autosave", |app| {
            project(app).save_in_flight.is_none()
        });
        let written = load_campaign_project(&kit.recovery()).unwrap();
        assert_eq!(
            friction_in(&written.overlays[&kit.identity("objects/rock")].bytes),
            Some(0.75)
        );

        // While a write is in flight a due tick only pushes the next one back.
        edit_field(&mut app, &key("objects/rock"), FRICTION, "1");
        app.model.kits[0].project.active.as_mut().unwrap().save_in_flight = Some(99);
        autosave_at(&mut app, &ctx, 14.0);
        assert_eq!(project(&app).revision, 2);
        assert_eq!(project(&app).next_autosave_at, 14.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS);
        assert_eq!(
            friction_in(&project(&app).overlays[&kit.identity("objects/rock")].bytes),
            Some(0.75),
            "not even captured"
        );
        assert!(app.rx.recv_timeout(Duration::from_millis(100)).is_err());

        // A loose kit never gets a project.
        let loose = LooseKit::new("project-autosave-loose", "halo3_mcc");
        let mut app = Baboon::for_test();
        loose.install(&mut app);
        autosave_at(&mut app, &ctx, 20.0);
        assert!(app.model.kits[0].project.active.is_none());
    }

    /// A recovery file that cannot be written is tried again less and less
    /// often, not captured and rewritten every 0.75 s; a write that succeeds
    /// brings back the usual interval.
    #[test]
    fn a_failing_autosave_backs_off() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-autosave-backoff");
        let mut app = kit.app(&["objects/rock"]);
        let ctx = egui::Context::default();
        autosave_at(&mut app, &ctx, 10.0);
        // A folder where the recovery file should be: every write fails.
        let blocked = kit.recovery().with_extension("blocked");
        std::fs::create_dir_all(blocked.join("inside")).unwrap();
        app.model.kits[0].project.active.as_mut().unwrap().recovery_path = blocked.clone();

        autosave_at(&mut app, &ctx, 11.0);
        pump_until(&mut app, "the first write", |app| project(app).save_in_flight.is_none());
        assert_eq!(project(&app).failed_writes, 1);
        autosave_at(&mut app, &ctx, 12.0);
        assert_eq!(project(&app).next_autosave_at, 12.0 + 2.0 * CAMPAIGN_PROJECT_AUTOSAVE_SECS);
        pump_until(&mut app, "the second write", |app| project(app).save_in_flight.is_none());
        assert_eq!(project(&app).failed_writes, 2);
        autosave_at(&mut app, &ctx, 13.0);
        assert_eq!(project(&app).revision, 2, "not due yet");
        autosave_at(&mut app, &ctx, 14.0);
        assert_eq!(project(&app).next_autosave_at, 14.0 + 4.0 * CAMPAIGN_PROJECT_AUTOSAVE_SECS);
        pump_until(&mut app, "the third write", |app| project(app).save_in_flight.is_none());

        let _ = std::fs::remove_dir_all(&blocked);
        app.model.kits[0].project.active.as_mut().unwrap().recovery_path = kit.recovery();
        autosave_at(&mut app, &ctx, 20.0);
        pump_until(&mut app, "a write that succeeds", |app| project(app).save_in_flight.is_none());
        assert_eq!(project(&app).failed_writes, 0);
        assert!(
            project(&app).next_autosave_at <= 20.0 + CAMPAIGN_PROJECT_AUTOSAVE_SECS,
            "the backoff ends with the write that succeeded, not after it"
        );
    }

    /// The recovery file's undo trails come back with the session, and the writes
    /// in between do not delete the ones that have not been applied yet.
    ///
    /// Two halves, both from the audit's WP10d-02. Adopting the file recorded its
    /// history rows as *on disk* and then captured history only from open
    /// journals, which after a restart hold nothing: the first write reconciled
    /// against rows it could no longer see and deleted them, so a session's undo
    /// history survived exactly as long as it took the autosave to come round --
    /// and only a `File > Open Baboon Project` ever moved it into
    /// `pending_history`, which is what `apply_pending_history` reads when a
    /// restored document appears. The relaunch path is not that one.
    #[test]
    fn a_restarted_workspace_restores_undo_history_and_keeps_it_until_applied() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-restore-history");
        let rock = kit.identity("objects/rock");
        let stone = kit.identity("objects/stone");
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
        edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
        app.checkpoint_campaign_project(0, 1.0).unwrap();
        let written = load_campaign_project(&kit.recovery()).unwrap().history;
        assert_eq!(
            written.keys().collect::<Vec<_>>(),
            vec![&rock, &stone],
            "both tags' trails are in the file"
        );
        let rock_steps = written[&rock].undo.len();
        assert!(rock_steps >= 2, "{rock_steps} undo steps for two edits");

        // A new session with the same source: the documents are not open yet, and
        // nothing has been clicked, so no journal holds anything.
        let mut next = kit.app(&["objects/rock", "objects/stone"]);
        next.model.kits[0].parsed_tags.clear();
        autosave_at(&mut next, &ctx(), 2.0);
        assert!(
            project(&next).saved_digests.is_some(),
            "the file was adopted, not started over"
        );

        // The carry. A write here is the one that used to reconcile against
        // `pending_history` never being filled and drop both trails.
        next.checkpoint_campaign_project(0, 3.0).unwrap();
        let carried = load_campaign_project(&kit.recovery()).unwrap().history;
        assert_eq!(
            carried.keys().collect::<Vec<_>>(),
            vec![&rock, &stone],
            "the first write after a restart deleted history the session had not \
             reopened yet: {:?}",
            carried.keys().collect::<Vec<_>>()
        );
        assert_eq!(
            carried[&rock].undo.len(),
            rock_steps,
            "and it truncated the trail it kept"
        );

        // The apply. Opening the stashed tag -- by `load_campaign_overlay_for_key`,
        // which is how Export Mod and the review window bring a document up -- has
        // to hand the trail to the journal with it.
        assert!(next.load_campaign_overlay_for_key(0, &key("objects/rock")));
        let (undo, redo) = next.model.kits[0].parsed_tags[&key("objects/rock")]
            .journal
            .stacks();
        assert_eq!(
            undo.len(),
            rock_steps,
            "the restored document came back with {} undo step(s) and {} redo",
            undo.len(),
            redo.len()
        );
        assert!(redo.is_empty());
        assert_eq!(
            project(&next).awaiting_restore_history.keys().collect::<Vec<_>>(),
            vec![&stone],
            "rock's trail is in a journal now, so the project should stop carrying it"
        );
        // And it undoes to what the last session started from.
        next.undo_current_tag();
        assert_eq!(
            real_of(&next.model.kits[0].parsed_tags[&key("objects/rock")].tag, FRICTION),
            Some(0.5),
            "one undo back from 0.75"
        );
    }

    /// Discarding throws away a restarted session's adopted undo trails along with
    /// the stashed bytes. Left staged, the tag reloaded as the game ships it would
    /// get the discarded edits back one Undo away, and every capture carried them on
    /// into the file. Clear Stash drops every trail; discarding one tag drops its own
    /// and leaves the others.
    #[test]
    fn discarding_a_restarted_session_s_stash_drops_its_undo_trails_too() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-discard-history");
        let stone = kit.identity("objects/stone");
        let restarted = || {
            let mut app = kit.app(&["objects/rock", "objects/stone"]);
            edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
            edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
            app.checkpoint_campaign_project(0, 1.0).unwrap();
            let mut next = kit.app(&["objects/rock", "objects/stone"]);
            next.model.kits[0].parsed_tags.clear();
            autosave_at(&mut next, &ctx(), 2.0);
            next.stage_awaiting_restore_history(0);
            assert!(
                next.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")),
                "the adopted trail is staged for the tag, so the discard below has one to drop"
            );
            next
        };
        let trails_in_file =
            || load_campaign_project(&kit.recovery()).unwrap().history.into_keys().collect::<Vec<_>>();

        let mut cleared = restarted();
        cleared.clear_campaign_stash(0, &ctx());
        assert_eq!(trails_in_file(), Vec::<String>::new(), "Clear Stash wrote the trails back");
        assert!(cleared.model.kits[0].restore.pending_history.is_empty(), "a reload would be handed a trail");
        assert!(project(&cleared).awaiting_restore_history.is_empty());

        let mut one = restarted();
        assert!(one.discard_campaign_stash_for(0, &key("objects/rock")), "rock had a stashed overlay");
        one.checkpoint_campaign_project(0, 3.0).unwrap();
        assert_eq!(trails_in_file(), vec![stone], "rock's trail outlived its discard, or stone's went with it");
        assert!(!one.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")));
        assert!(one.model.kits[0].restore.pending_history.contains_key(&key("objects/stone")));
    }

    /// Opening a project used to replace the recovery file unread. Now it looks
    /// first: nothing there, or nothing the project lacks, opens straight over it;
    /// a stashed tag the project lacks, or has in another version, asks; an
    /// unreadable file is kept aside as adoption keeps it.
    #[test]
    fn opening_a_project_looks_at_the_recovery_file_first() {
        let root = Path::new("/the/source");
        let path = recovery_path("before-open");
        let mut project = snapshot_of(vec![overlay("a", b"same")]);
        project.source_path = root.to_path_buf();
        let save = |overlays| {
            let mut recovery = snapshot_of(overlays);
            recovery.source_path = root.to_path_buf();
            save_campaign_project(&path, &recovery, None, ProjectScope::Session).unwrap();
        };
        let _ = fs::remove_file(&path);
        assert!(matches!(recovery_before_open(&path, Some(root), &project, 1.0), RecoveryBeforeOpen::Clear));

        save(vec![overlay("a", b"same")]);
        assert!(matches!(recovery_before_open(&path, Some(root), &project, 1.0), RecoveryBeforeOpen::Clear));

        save(vec![overlay("a", b"same"), overlay("b", b"only stashed")]);
        let RecoveryBeforeOpen::Ask(recovery) = recovery_before_open(&path, Some(root), &project, 1.0) else {
            panic!("a stashed tag the project lacks did not ask");
        };
        assert_eq!(stash_the_project_lacks(&recovery, &project), [("b".to_owned(), false)]);

        save(vec![overlay("a", b"a newer edit")]);
        let RecoveryBeforeOpen::Ask(recovery) = recovery_before_open(&path, Some(root), &project, 1.0) else {
            panic!("a stashed tag the project has in another version did not ask");
        };
        assert_eq!(stash_the_project_lacks(&recovery, &project), [("a".to_owned(), true)]);

        fs::write(&path, b"not a project").unwrap();
        let RecoveryBeforeOpen::SetAside(kept) = recovery_before_open(&path, Some(root), &project, 1.0) else {
            panic!("an unreadable recovery file was not kept aside");
        };
        assert_eq!(fs::read(&kept).unwrap(), b"not a project");
        assert!(!path.exists());
        let _ = fs::remove_file(&kept);
    }

    /// The question and each answer, end to end: a workspace whose recovery file
    /// stashes rock and stone opens a project that has only stone.
    #[test]
    fn opening_a_project_over_a_stash_it_lacks_asks_and_does_what_was_answered() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-open-over-stash");
        let rock = kit.identity("objects/rock");
        let stone = kit.identity("objects/stone");
        let user = kit.root.join("stone-only.baboon");
        {
            let mut app = kit.app(&["objects/rock", "objects/stone"]);
            edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
            save_user_project(&mut app, &user);
            edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
            app.checkpoint_campaign_project(0, 3.0).unwrap();
        }
        let stashed_bytes = fs::read(kit.recovery()).unwrap();
        let overlays_in = |path: &Path| {
            let mut ids: Vec<String> = load_campaign_project(path).unwrap().overlays.into_keys().collect();
            ids.sort();
            ids
        };
        assert_eq!(overlays_in(&kit.recovery()), [rock.clone(), stone.clone()]);
        assert_eq!(overlays_in(&user), std::slice::from_ref(&stone));

        let opening = || {
            let mut app = kit.app(&["objects/rock", "objects/stone"]);
            app.model.kits[0].parsed_tags.clear();
            app.model.kits[0].project.active = None;
            app.model.kits[0].project.pending = Some(PendingCampaignProject {
                path: user.clone(),
                snapshot: Some(load_campaign_project(&user).unwrap()),
                source: None,
            });
            app.apply_pending_campaign_project(0, 4.0, &ctx());
            let confirm = app.dialogs.get::<OpenProjectConfirm>().expect("the question");
            assert_eq!(confirm.lacking.len(), 1, "{:?}", confirm.lacking);
            assert!(confirm.lacking[0].0.contains("rock") && !confirm.lacking[0].1, "{:?}", confirm.lacking);
            // While it waits, nothing adopts or writes the recovery file.
            autosave_at(&mut app, &ctx(), 10.0);
            assert!(app.model.kits[0].project.active.is_none(), "the recovery file was adopted under the question");
            assert!(fs::read(kit.recovery()).unwrap() == stashed_bytes, "the recovery file changed under the question");
            app
        };
        let answer = |app: &mut Baboon, choice| {
            let kit = app.model.kits[0].id;
            app.apply_mods_command(ModsCommand::ResolveProjectOpen { kit, choice }, &ctx());
        };

        // Merge: the project gains rock, keeps its own stone, and the recovery
        // file follows it.
        let mut merged = opening();
        answer(&mut merged, ProjectOpenChoice::Merge);
        let mut ids: Vec<&String> = project(&merged).overlays.keys().collect();
        ids.sort();
        assert_eq!(ids, [&rock, &stone]);
        assert_eq!(project(&merged).project_path.as_deref(), Some(user.as_path()));
        assert_eq!(overlays_in(&kit.recovery()), [rock.clone(), stone.clone()]);

        // Keep Aside: the stash is kept whole under a dated name, and the project
        // opens as it is.
        fs::write(kit.recovery(), &stashed_bytes).unwrap();
        let mut kept = opening();
        answer(&mut kept, ProjectOpenChoice::SetAside);
        let kept_file = fs::read_dir(kit.recovery().parent().unwrap())
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .find(|path| {
                path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
                    name.starts_with(kit.recovery().file_stem().unwrap().to_str().unwrap())
                        && name.contains("-kept-")
                })
            })
            .expect("the stash kept aside");
        assert!(fs::read(&kept_file).unwrap() == stashed_bytes, "the kept stash is not the stash");
        assert_eq!(overlays_in(&kit.recovery()), std::slice::from_ref(&stone));
        let _ = fs::remove_file(&kept_file);

        // Don't Open: the workspace adopts its own stash, and the project is not
        // its save target.
        fs::write(kit.recovery(), &stashed_bytes).unwrap();
        let mut cancelled = opening();
        answer(&mut cancelled, ProjectOpenChoice::Cancel);
        let mut ids: Vec<&String> = project(&cancelled).overlays.keys().collect();
        ids.sort();
        assert_eq!(ids, [&rock, &stone]);
        assert!(project(&cancelled).project_path.is_none());
        assert!(fs::read(kit.recovery()).unwrap() == stashed_bytes);
    }

    /// A project staged for one install and left waiting on its kit is not
    /// applied when that kit mounts a different one.
    #[test]
    fn a_project_staged_for_another_source_is_not_applied() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-other-source");
        let user = kit.root.join("rock.baboon");
        {
            let mut app = kit.app(&["objects/rock"]);
            edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
            save_user_project(&mut app, &user);
        }
        let _ = fs::remove_file(kit.recovery());
        let elsewhere = kit.root.join("another-install");
        let mut app = kit.app(&["objects/rock"]);
        app.model.kits[0].parsed_tags.clear();
        app.model.kits[0].project.active = None;
        app.model.kits[0].project.pending = Some(PendingCampaignProject {
            path: user.clone(),
            snapshot: Some(load_campaign_project(&user).unwrap()),
            source: Some(elsewhere),
        });
        app.apply_pending_campaign_project(0, 2.0, &ctx());
        assert!(app.model.status.contains("was opened for"), "{}", app.model.status);
        assert!(app.model.kits[0].project.pending.is_none(), "taken, not left waiting");
        assert!(
            app.model.kits[0].project.active.as_ref().is_none_or(|project| project.project_path.is_none()),
            "the project did not become this kit's"
        );
        assert!(!app.model.kits[0].parsed_tags.contains_key(&key("objects/rock")), "no edits were loaded");
    }

    /// Opening a project hands each restored document its undo trail, and the
    /// project then stops carrying that trail. The trails were applied before the
    /// project was installed, so the installed project kept them as awaiting,
    /// re-staged them and wrote them back.
    #[test]
    fn an_opened_project_stops_carrying_the_trails_its_documents_took() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-open-trails");
        let rock = kit.identity("objects/rock");
        let user = kit.root.join("rock.baboon");
        {
            let mut app = kit.app(&["objects/rock"]);
            edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
            edit_field(&mut app, &key("objects/rock"), FRICTION, "0.75");
            save_user_project(&mut app, &user);
        }
        assert!(load_campaign_project(&user).unwrap().history.contains_key(&rock), "the project carries rock's trail");
        let _ = fs::remove_file(kit.recovery());

        let mut app = kit.app(&["objects/rock"]);
        app.model.kits[0].parsed_tags.clear();
        app.model.kits[0].project.active = None;
        app.model.kits[0].project.pending = Some(PendingCampaignProject {
            path: user.clone(),
            snapshot: Some(load_campaign_project(&user).unwrap()),
            source: None,
        });
        app.apply_pending_campaign_project(0, 2.0, &ctx());

        let (undo, _) = app.model.kits[0].parsed_tags[&key("objects/rock")].journal.stacks();
        assert!(!undo.is_empty(), "the restored document did not get its trail");
        assert!(
            !project(&app).awaiting_restore_history.contains_key(&rock),
            "the project still carries a trail its document took"
        );
        assert!(!app.model.kits[0].restore.pending_history.contains_key(&key("objects/rock")));
    }

    /// A checkpoint that overtakes a background write replaces the file instead
    /// of merging into it.
    ///
    /// The audit's WP10d-03. `checkpoint_campaign_project` cleared `save_in_flight`
    /// and then blocked on the writer lock, so the write it was waiting for
    /// finished, had its result thrown away for want of a matching revision, and
    /// left `saved_digests` describing the file as it was *before* it. Reconciling
    /// against that belief is what made the two wrong outcomes: the rows the lost
    /// write added were never deleted, and the bytes it changed were skipped as
    /// already matching.
    #[test]
    fn a_checkpoint_after_an_overtaken_write_replaces_what_the_file_holds() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-checkpoint-overtake");
        let rock = kit.identity("objects/rock");
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.checkpoint_campaign_project(0, 1.0).unwrap();
        let before = project(&app).saved_digests.clone().unwrap();

        // The write a background autosave is carrying out right now: both tags
        // stashed, rock at 0.7. Written to the file the way the worker writes it,
        // against the digests it read when it started.
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.7");
        edit_field(&mut app, &key("objects/stone"), FRICTION, "0.25");
        let overtaken = app.capture_campaign_project(0, 1.5).unwrap().unwrap();
        save_campaign_project(
            &project(&app).recovery_path,
            &overtaken,
            Some(&before),
            ProjectScope::Session,
        )
        .unwrap();
        assert_eq!(
            load_campaign_project(&kit.recovery())
                .unwrap()
                .overlays
                .len(),
            2,
            "the write that is in flight put both overlays on disk"
        );
        let revision = project(&app).revision + 1;
        let active = app.model.kits[0].project.active.as_mut().unwrap();
        active.revision = revision;
        active.save_in_flight = Some(revision);
        active.pending_digests = Some(overtaken.digests());

        // Then the user takes it all back, so this checkpoint's snapshot is the
        // file as it was before that write -- except for the undo history.
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        // Stone's edit is discarded rather than retyped: a dirty document is
        // captured again, and the point is a snapshot that no longer holds it.
        app.model.kits[0].parsed_tags.remove(&key("objects/stone"));
        app.model.kits[0]
            .open_tabs
            .retain(|open| open != &key("objects/stone"));
        app.model.kits[0]
            .project
            .active
            .as_mut()
            .unwrap()
            .overlays
            .remove(&kit.identity("objects/stone"));

        let wrote = app.checkpoint_campaign_project(0, 2.0).unwrap();
        assert!(wrote, "the snapshot differs from the file, so it is written");
        let saved = load_campaign_project(&kit.recovery()).unwrap();
        assert_eq!(
            saved.overlays.keys().collect::<Vec<_>>(),
            vec![&rock],
            "the lost write's extra overlay survived a checkpoint that reconciled \
             against digests it had never seen: {:?}",
            saved.overlays.keys().collect::<Vec<_>>()
        );
        assert_eq!(
            friction_in(&saved.overlays[&rock].bytes).map(|friction| (friction * 100.0).round() / 100.0),
            Some(0.5),
            "rock's digest matched the stale belief, so the file kept the other \
             snapshot's bytes"
        );
        // What the project believes is on disk, against the rows the file really
        // holds. `history` itself is left out: a revision counter is not stored, so
        // a read-back snapshot digests differently by design (see
        // `without_revisions`).
        let believed = app.model.kits[0]
            .project
            .active
            .as_ref()
            .unwrap()
            .saved_digests
            .clone()
            .unwrap();
        let written = without_revisions(&saved).digests();
        assert_eq!(
            believed.overlays, written.overlays,
            "the project's overlay digests do not describe the file"
        );
        assert_eq!(
            believed.history_rows, written.history_rows,
            "and neither do its history rows"
        );
    }

    /// A recovery file left by an earlier session is adopted, not overwritten:
    /// the next session starts with its stash.
    #[test]
    fn a_new_session_adopts_the_recovery_file() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-adopt");
        let mut app = kit.app(&["objects/rock"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.checkpoint_campaign_project(0, 1.0).unwrap();

        let mut next = kit.app(&["objects/rock"]);
        next.model.kits[0].parsed_tags.clear();
        autosave_at(&mut next, &egui::Context::default(), 1.0);

        assert!(next.model.tag_has_stashed_overlay(0, &key("objects/rock")));
        assert_eq!(
            next.model.status,
            "Restored 1 stashed modification(s) from this workspace's last session"
        );
        assert!(project(&next).saved_digests.is_some(), "believed, so not rewritten");
        // Opening the tag serves it from the stash.
        assert!(next.load_campaign_overlay_for_key(0, &key("objects/rock")));
        assert_eq!(
            real_of(&next.model.kits[0].parsed_tags[&key("objects/rock")].tag, FRICTION),
            Some(0.5)
        );
    }

    /// A recovery file that could be neither read nor moved aside holds stashed edits
    /// nobody has in memory. The autosave tick always refused to write it; every
    /// checkpoint -- tab close, kit switch, export, clear stash, project open -- wrote
    /// it anyway, a full rewrite. Each writer now asks the same question.
    ///
    /// The state is set as adoption leaves it on `SetAside::Blocked`; that a failed
    /// move gives `Blocked` is `a_recovery_file_that_cannot_be_moved_shuts_autosave_rather_than_writing`.
    #[test]
    fn a_blocked_recovery_file_is_written_by_no_checkpoint() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-blocked-checkpoint");
        let mut app = kit.app(&["objects/rock"]);
        // What was left at the recovery path: a real recovery database holding a
        // stashed edit, from a version this build cannot read -- one of the files
        // adoption could not take. A write would succeed, and replace its rows.
        let recovery = kit.recovery();
        save_campaign_project(
            &recovery,
            &snapshot_of(vec![overlay("tag:stashed", b"the only copy")]),
            None,
            ProjectScope::Session,
        )
        .unwrap();
        Connection::open(&recovery)
            .unwrap()
            .execute("UPDATE project SET version = 99 WHERE id = 1", [])
            .unwrap();
        let before = fs::read(&recovery).unwrap();
        app.model.kits[0].project.active =
            Some(ActiveCampaignProject::fresh(recovery.clone(), 0.0));
        app.model.kits[0].project.active.as_mut().unwrap().recovery_writable = false;
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        let untouched = |why: &str| {
            assert!(fs::read(&recovery).unwrap() == before, "{why} wrote over the unreadable recovery file");
        };

        assert_eq!(app.checkpoint_campaign_project(0, 2.0), Ok(false), "nothing was written");
        untouched("a checkpoint");
        autosave_at(&mut app, &egui::Context::default(), 10.0);
        untouched("the autosave tick");
        app.clear_campaign_stash(0, &ctx());
        untouched("clearing the stash");
        let _ = fs::remove_file(&recovery);
    }

    #[test]
    fn clearing_the_stash_forgets_every_overlay_and_document() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-clear-stash");
        let mut app = kit.app(&["objects/rock", "objects/stone"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.checkpoint_campaign_project(0, 1.0).unwrap();
        assert_eq!(load_campaign_project(&kit.recovery()).unwrap().overlays.len(), 1);

        app.clear_campaign_stash(0, &ctx());

        assert_eq!(app.model.status, "Cleared 1 stashed modification");
        assert!(project(&app).overlays.is_empty());
        assert!(app.model.kits[0].parsed_tags.is_empty(), "documents dropped, dirty or not");
        assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());
        // The open tabs are asked for again, from the (absent) containers.
        for path in ["objects/rock", "objects/stone"] {
            assert!(app.model.kits[0].loading_tags.contains(&key(path)), "{path}");
        }
        pump_until(&mut app, "the reopened tabs' reads to land", |app| app.model.kits[0].loading_tags.is_empty());

        app.clear_campaign_stash(0, &ctx());
        assert_eq!(app.model.status, "Cleared this workspace's unsaved modifications");
    }

    /// A new tag lives only in its document, so clearing the stash takes its
    /// browser row and tab with it rather than leaving a row that cannot load.
    #[test]
    fn clearing_the_stash_forgets_new_tags_rows() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-clear-stash-new");
        let mut app = kit.app(&["objects/rock"]);
        let package = "/Game/Tags/objects/fresh/fresh-point_physics";
        let entry = TagEntry {
            key: crate::core::tag_key::new_tag_entry_key(package),
            display_path: format!(r"objects\fresh\fresh.{GROUP}"),
            group_tag: group_tag("haloce_evolved", GROUP),
            group_name: Some(GROUP.to_owned()),
            location: TagEntryLocation::NewContainer {
                template: crate::core::source::NewContainerTemplate::Derived { group: GROUP.to_owned() },
                package: package.to_owned(),
                group_tag: group_tag("haloce_evolved", GROUP),
            },
        };
        let new_key = entry.key.clone();
        app.register_in_memory_tag(entry, TagFile::new(definition("haloce_evolved", GROUP)).unwrap());
        assert!(app.model.entry_for_key_in(0, &new_key).is_some());

        app.clear_campaign_stash(0, &ctx());

        assert!(app.model.entry_for_key_in(0, &new_key).is_none(), "the new tag's row survived");
        assert!(!app.model.kits[0].open_tabs.contains(&new_key), "its tab was reopened");
        pump_until(&mut app, "the reopened tabs' reads to land", |app| app.model.kits[0].loading_tags.is_empty());
    }

    /// Write the user's own project, named, through the app's Save Project.
    fn save_user_project(app: &mut Baboon, path: &Path) {
        // The project exists from the first autosave on.
        app.capture_campaign_project(0, 1.0).unwrap();
        app.model.kits[0].project.active.as_mut().unwrap().project_path = Some(path.to_path_buf());
        app.save_campaign_project_file(0, 2.0);
        assert_eq!(
            app.model.status,
            format!("Saved 1 modified tag(s) to {}", path.display())
        );
    }

    /// "Don't Save" on a stashing workspace deletes the stashed copy from the
    /// recovery file, and never touches the `.baboon` the user saved.
    #[test]
    fn discarding_never_writes_the_user_s_project() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-discard");
        let mut app = kit.app(&["objects/rock"]);
        let rock = key("objects/rock");
        edit_field(&mut app, &rock, FRICTION, "0.5");
        app.checkpoint_campaign_project(0, 1.0).unwrap();
        let user = kit.root.join("mine.baboon");
        save_user_project(&mut app, &user);
        let user_bytes = fs::read(&user).unwrap();

        app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());
        let prompt = app
            .dialogs
            .get::<SaveChangesPrompt>()
            .expect("the prompt is up");
        assert!(prompt.can_stash);
        assert_eq!(prompt.stashed, 1);
        assert_eq!(prompt.stash_file.as_deref(), Some(kit.recovery().as_path()));

        let mut driver = PromptDriver::new();
        driver.click(&mut app, "Discard...");
        assert!(
            app.dialogs
                .get::<SaveChangesPrompt>()
                .unwrap()
                .confirm_discard,
            "the first click arms"
        );
        assert!(app.dialogs.get::<SaveChangesPrompt>().is_some());
        assert!(app.model.kits[0].open_tabs.contains(&rock));
        driver.click(&mut app, "Delete Stashed Edits");

        assert!(app.dialogs.get::<SaveChangesPrompt>().is_none());
        assert!(!app.model.kits[0].open_tabs.contains(&rock));
        assert!(!app.model.tag_has_stashed_overlay(0, &rock));
        assert!(load_campaign_project(&kit.recovery()).unwrap().overlays.is_empty());
        assert_eq!(fs::read(&user).unwrap(), user_bytes, "the user's project is untouched");
        assert_eq!(load_campaign_project(&user).unwrap().overlays.len(), 1);
    }

    /// "Stash for Mod" keeps the edit in the recovery file and closes; the
    /// user's project keeps what was last saved into it.
    #[test]
    fn stashing_for_mod_keeps_the_edit_out_of_the_user_s_project() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-stash");
        let mut app = kit.app(&["objects/rock"]);
        let rock = key("objects/rock");
        edit_field(&mut app, &rock, FRICTION, "0.5");
        let user = kit.root.join("mine.baboon");
        save_user_project(&mut app, &user);
        let user_bytes = fs::read(&user).unwrap();
        edit_field(&mut app, &rock, FRICTION, "0.75");

        app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());
        PromptDriver::new().click(&mut app, "Stash for Mod");

        assert_eq!(
            app.model.status,
            format!(
                "Stashed for Export Mod. {} is unchanged until you save it",
                user.display()
            )
        );
        assert!(app.dialogs.get::<SaveChangesPrompt>().is_none());
        assert!(!app.model.kits[0].open_tabs.contains(&rock), "the close went ahead");
        let stashed = load_campaign_project(&kit.recovery()).unwrap();
        assert_eq!(
            friction_in(&stashed.overlays[&kit.identity("objects/rock")].bytes),
            Some(0.75)
        );
        assert_eq!(fs::read(&user).unwrap(), user_bytes);
        assert_eq!(
            friction_in(
                &load_campaign_project(&user).unwrap().overlays[&kit.identity("objects/rock")].bytes
            ),
            Some(0.5)
        );
    }

    /// The prompt's Save routes a container tag to the in-place overwrite rather
    /// than the loose-file writer. With its container not mounted the overwrite
    /// refuses before taking a lease, and the prompt stays up saying why.
    #[test]
    fn the_prompt_s_save_routes_a_container_tag_into_its_pak() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-prompt-save");
        let mut app = kit.app(&["objects/rock"]);
        let rock = key("objects/rock");
        edit_field(&mut app, &rock, FRICTION, "0.5");
        app.request_close_action(PendingCloseAction::Tab { kit: app.model.active_kit_id(), key: rock.clone() }, &ctx());

        PromptDriver::new().click(&mut app, "Save");

        let prompt = app
            .dialogs
            .get::<SaveChangesPrompt>()
            .expect("the prompt is up");

        assert_eq!(
            prompt.error.as_deref(),
            Some("Save failed: objects/rock.point_physics: Container provenance is stale")
        );
        assert!(app.mods.container_write_leases.is_empty(), "no lease was taken");
        assert!(app.model.kits[0].open_tabs.contains(&rock));
        assert!(app.model.kits[0].parsed_tags[&rock].dirty.is_set());
        assert!(fs::read_dir(&kit.root).unwrap().next().is_none(), "nothing written");
    }

    /// The export review lists every stashed tag, and what the writer does with
    /// a selection it cannot build.
    #[test]
    fn the_export_review_lists_the_stash_and_refuses_what_it_cannot_write() {
        let _session = session_file_lock();
        let kit = CeKit::new("project-export");
        let mut app = kit.app(&["objects/rock"]);
        edit_field(&mut app, &key("objects/rock"), FRICTION, "0.5");
        app.capture_campaign_project(0, 1.0).unwrap();
        let orphan = "70706879:objects/gone";
        app.model.kits[0]
            .project.active
            .as_mut()
            .unwrap()
            .overlays
            .insert(
                orphan.to_owned(),
                kind_overlay(orphan, CampaignProjectTagKind::Existing, b"orphaned"),
            );

        app.review_changes();
        let review = app.dialogs.get::<ModExportDialog>().expect("the review opened");
        assert!(review.review_only);
        assert!(!kit.root.join("~mods").exists(), "a review creates nothing");

        app.export_mod();
        let dialog = app.dialogs.get::<ModExportDialog>().expect("the export opened");
        assert!(!dialog.review_only);
        assert_eq!(dialog.name, "mymod");
        assert_eq!(dialog.folder, kit.root.join("~mods"));
        assert!(dialog.folder.is_dir(), "the default destination is made");
        let mut rows: Vec<_> = dialog.rows.iter().collect();
        rows.sort_by(|a, b| a.identity.cmp(&b.identity));
        let rock = rows
            .iter()
            .find(|row| row.identity == kit.identity("objects/rock"))
            .expect("the edited tag");
        assert!(matches!(rock.kind, ModExportChange::Modified));
        assert!(rock.include);
        assert_eq!(rock.reason, None);
        assert_eq!(rock.display_path, "objects/rock");
        let gone = rows.iter().find(|row| row.identity == orphan).expect("the orphan");
        assert!(matches!(gone.kind, ModExportChange::Unresolved));
        assert!(!gone.include, "an unresolved tag is not offered");
        assert_eq!(gone.reason.as_deref(), Some("not in this source"));
        assert_eq!(dialog.rows.len(), 2);

        let snapshot = app.dialogs.get::<ModExportDialog>().unwrap().snapshot.clone();
        let output = kit.root.join("~mods/mymod_P.utoc");
        let write = |app: &mut Baboon, included: &[&str], output: &Path| {
            let included = included.iter().map(|id| (*id).to_owned()).collect();
            app.write_reviewed_mod(&snapshot, &included, output, &ctx());
            app.model.status.clone()
        };
        assert_eq!(write(&mut app, &[], &output), "Nothing selected to export");
        // The tag left out is counted, not passed over in silence: a
        // selection none of which resolved says so rather than "nothing
        // selected".
        let status = write(&mut app, &[orphan], &output);
        assert!(status.starts_with("None of the 1 selected tag(s) could be resolved"), "{status}");
        // An existing tag whose container is not mounted is passed over the same
        // way (QUIRK: reported as unresolved rather than as unwritable).
        let rock_identity = kit.identity("objects/rock");
        let status = write(&mut app, &[rock_identity.as_str()], &output);
        assert!(
            status.starts_with("None of the 1 selected tag(s) could be resolved"),
            "an unmounted container's tag is passed over: {status}"
        );
        assert!(!output.exists());
        // A destination whose folder cannot be made is refused first.
        fs::write(kit.root.join("blocker"), b"").unwrap();
        let status = write(&mut app, &[rock_identity.as_str()], &kit.root.join("blocker/x.utoc"));
        assert!(status.starts_with("Could not create "), "{status}");

        // And a loose kit is not a Campaign Evolved source at all.
        let loose = LooseKit::new("project-export-loose", "halo3_mcc");
        let mut app = Baboon::for_test();
        loose.install(&mut app);
        assert_eq!(
            write(&mut app, &[rock_identity.as_str()], &loose.base.join("out/x.utoc")),
            "Export Mod is only for Campaign Evolved containers"
        );
        app.export_mod();
        assert!(app.dialogs.get::<ModExportDialog>().is_none());
        assert_eq!(app.model.status, "Export Mod is only for Campaign Evolved containers");
    }

    /// A Save As copy remembers which shipped tag it was copied from across
    /// the project file. A project an older build wrote has no table for it,
    /// and loads with no origins rather than failing.
    #[test]
    fn a_copy_s_origin_round_trips_through_the_project() {
        let path = unique_temp_dir("copy-origin").join("project.baboon");
        let copy = CampaignProjectOverlay {
            kind: CampaignProjectTagKind::New,
            copied_from: Some("6374726b:objects/props/crate".to_owned()),
            ..overlay("6374726b:objects/props/crate_copy", &[1, 2, 3])
        };
        let plain = overlay("6374726b:objects/props/barrel", &[4]);
        let snapshot = CampaignProjectSnapshot {
            game: "haloce_evolved".to_owned(),
            source_path: PathBuf::from("Paks"),
            selected_identity: None,
            tabs: Vec::new(),
            overlays: HashMap::from([
                (copy.identity.clone(), copy.clone()),
                (plain.identity.clone(), plain.clone()),
            ]),
            history: BTreeMap::new(),
            folders: BTreeSet::new(),
        };
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

        let loaded = load_campaign_project(&path).unwrap();
        assert_eq!(loaded.overlays[&copy.identity].copied_from, copy.copied_from);
        assert_eq!(loaded.overlays[&plain.identity].copied_from, None);

        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE overlay_origins")
            .unwrap();
        let older = load_campaign_project(&path).unwrap();
        assert_eq!(older.overlays[&copy.identity].copied_from, None);
        assert_eq!(older.overlays.len(), 2);
    }

    /// A stashed copy comes back wrapped in its source's `.uasset`, wherever
    /// this mount put the source. With the source gone it is not restored with
    /// some other tag's wrapper, which would bind it to that tag's assets.
    #[test]
    fn a_restored_copy_is_wrapped_in_its_source_or_not_at_all() {
        let definitions = crate::core::bundled::locate_definitions_root();
        let tag = TagFile::new(definitions.join("haloce_evolved/camera_track.json")).unwrap();
        let group_tag = tag.header.group_tag;
        let source = TagEntry {
            key: "ublock:pakchunk3:objects/props/crate".to_owned(),
            display_path: "objects/props/crate.camera_track".to_owned(),
            group_tag,
            group_name: Some("camera_track".to_owned()),
            location: TagEntryLocation::Container {
                container: 3,
                rel_path: "Tags/objects/props/crate-camera_track.ubulk".to_owned(),
            },
        };
        let (source_identity, ..) = campaign_entry_project_parts(&source).unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        let copy = CampaignProjectOverlay {
            identity: format!("{group_tag:08x}:objects/props/crate_copy"),
            group_tag,
            logical_path: "objects/props/crate_copy".to_owned(),
            kind: CampaignProjectTagKind::New,
            package: Some("/Game/Tags/objects/props/crate_copy-camera_track".to_owned()),
            digest: overlay_digest(&bytes),
            bytes: Arc::new(bytes),
            copied_from: Some(source_identity.clone()),
        };
        let mounted = |entries: Vec<TagEntry>| {
            let mut app = Baboon::for_test();
            app.install_loaded_source(LoadedSourceData {
                label: "copy origin".to_owned(),
                source: TagSource::IoStoreContainerSet {
                    root: PathBuf::from("C:/copy-origin/Paks"),
                    containers: Vec::new(),
                    index: Arc::new(crate::core::source::ContainerTagIndex::default()),
                    packages: Arc::new(crate::core::source::ContainerPackageIndex::default()),
                    shipped: Arc::new(crate::core::source::ShippedTagIndex::default()),
                },
                names: TagNameIndex::load_game(&definitions, GameId::CampaignEvolved).unwrap(),
                game: Some(GameId::CampaignEvolved),
                tree: crate::core::source::build_tree(&entries),
                group_tree: crate::core::source::build_group_tree(&entries),
                entries: entries.into(),
                all_entries: Vec::new(),
                reverse_dependencies: None,
                initial_tag: None,
                key_hints: Default::default(),
                complete_scan: false,
                chosen_kit_layout: None,
            });
            app
        };

        let app = mounted(vec![source]);
        match app.model.new_overlay_entry(0, &copy) {
            OverlayAdoption::Ready(entry, _) => match entry.location {
                TagEntryLocation::NewContainer {
                    template:
                        NewContainerTemplate::Copy {
                            container,
                            rel_path,
                            source,
                        },
                    ..
                } => {
                    assert_eq!(container, 3, "found where this mount put it");
                    assert_eq!(rel_path, "Tags/objects/props/crate-camera_track.uasset");
                    assert_eq!(source, source_identity);
                }
                _ => panic!("restored without its source's wrapper"),
            },
            OverlayAdoption::Failed(reason) => panic!("not restored: {reason}"),
            _ => panic!("not restored"),
        }

        let app = mounted(Vec::new());
        match app.model.new_overlay_entry(0, &copy) {
            OverlayAdoption::Failed(reason) => {
                assert!(reason.contains("not in the mounted paks"), "{reason}")
            }
            _ => panic!("a copy without its source must not be restored"),
        }
    }
    /// A unique path shaped like a recovery file, so concurrent tests cannot
    /// collide on it.
    fn recovery_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            // Named the way `campaign_recovery_path` names it, so the assertions
            // about what survives are about a real recovery file.
            "{CAMPAIGN_RECOVERY_STEM}-{label}-{}-{}.baboon",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ))
    }

    /// What the app used to do with a recovery file it could not read: treat it as
    /// absent, so the first autosave replaced the only copy of the user's stashed
    /// edits. Now the bytes are moved out of the autosave target's way first, and
    /// the path is left free for the new session.
    #[test]
    fn a_recovery_file_that_cannot_be_read_is_kept_rather_than_replaced() {
        let path = recovery_path("unreadable");
        let stashed = b"every stashed edit in this workspace";
        fs::write(&path, stashed).unwrap();

        // The loader really does fail on it, which is the branch that used to
        // collapse into "no recovery file".
        assert!(
            load_campaign_project_upgrading(&path).is_err(),
            "a file of junk loaded cleanly"
        );

        let kept = match set_recovery_file_aside(&path, 1_700_000_000.0) {
            SetAside::Moved(kept) => kept,
            other => panic!("a readable-path file was {other:?}"),
        };

        assert!(!path.exists(), "the autosave target still holds the old bytes");
        assert_eq!(fs::read(&kept).unwrap(), stashed, "the bytes were not kept");
        let _ = fs::remove_file(&kept);
    }

    /// Two failures in the same second must not stack onto one file: the second
    /// set-aside would delete the first one's preserved edits.
    #[test]
    fn a_second_unreadable_recovery_file_does_not_clobber_the_first() {
        let path = recovery_path("twice");
        fs::write(&path, b"second").unwrap();
        let first = match set_recovery_file_aside(&path, 1_700_000_000.0) {
            SetAside::Moved(kept) => kept,
            other => panic!("{other:?}"),
        };
        fs::write(&path, b"first").unwrap();
        let second = match set_recovery_file_aside(&path, 1_700_000_000.0) {
            SetAside::Moved(kept) => kept,
            other => panic!("{other:?}"),
        };

        assert_ne!(first, second, "both were set aside to the same name");
        assert_eq!(fs::read(&first).unwrap(), b"second");
        assert_eq!(fs::read(&second).unwrap(), b"first");
        let _ = fs::remove_file(&first);
        let _ = fs::remove_file(&second);
    }

    /// Nothing at the path is the ordinary case — a first session — and it is not
    /// a loss: autosave must stay on.
    #[test]
    fn an_absent_recovery_file_is_nothing_to_preserve() {
        assert!(matches!(
            set_recovery_file_aside(&recovery_path("absent"), 1.0),
            SetAside::Nothing
        ));
    }

    /// The finding's own scenario, end to end: a recovery file written by a newer
    /// Baboon loads as an error, and the workspace that cannot read it must still
    /// not lose it. The bytes go to a sibling with the same prefix, which
    /// `is_campaign_recovery_file` already recognises as Baboon's own, so it is
    /// never offered as a project file in the meantime.
    #[test]
    fn a_recovery_file_from_a_newer_version_is_preserved_not_replaced() {
        let path = recovery_path("newer");
        let snapshot = snapshot_of(vec![overlay("a", b"the only copy")]);
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute("UPDATE project SET version = 99 WHERE id = 1", [])
                .unwrap();
        }

        let error = load_campaign_project_upgrading(&path)
            .expect_err("a version this build does not know loads anyway");
        assert!(error.contains("version"), "{error}");

        let kept = match set_recovery_file_aside(&path, 2.0) {
            SetAside::Moved(kept) => kept,
            other => panic!("{other:?}"),
        };
        assert!(is_campaign_recovery_file(&kept), "{kept:?} lost its identity");
        let reopened = Connection::open(&kept).unwrap();
        let rows: i64 = reopened
            .query_row("SELECT COUNT(*) FROM overlays", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1, "the preserved file is missing its stashed overlay");

        let _ = fs::remove_file(&kept);
    }

    /// The one case where moving the file aside is impossible — the directory
    /// will not take a rename — and the answer is to stop writing, not to gamble:
    /// `Blocked` is what turns this workspace's autosave off.
    // The mode bits are a unix idea; on Windows the same experiment needs a
    // read-only file attribute, which is not what this path is about.
    #[cfg(unix)]
    #[test]
    fn a_recovery_file_that_cannot_be_moved_shuts_autosave_rather_than_writing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "baboon-recovery-locked-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("campaign_evolved_recovery-locked.baboon");
        fs::write(&path, b"stashed edits").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();

        let outcome = set_recovery_file_aside(&path, 1.0);
        let unwritable = std::fs::rename(&path, dir.join("moved-aside.baboon")).is_err();
        // Restore the mode before asserting, so a failure never leaves a
        // read-only directory in the temp folder for the next run to trip on.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        if !unwritable {
            // Running as root, or a file system that ignores the mode: there is
            // nothing here to check. The rename the protection relies on is
            // impossible to make fail.
            eprintln!("directory was writable despite mode 0500; skipping");
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        assert!(matches!(outcome, SetAside::Blocked), "{outcome:?}");
        assert_eq!(fs::read(&path).unwrap(), b"stashed edits", "the file was touched");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file that can be read *and* adopted is left exactly where it is: the
    /// protection must not become a habit of moving live files.
    #[test]
    fn an_adoptable_recovery_file_is_left_alone() {
        let path = recovery_path("readable");
        let snapshot = snapshot_of(vec![overlay("a", b"kept")]);
        save_campaign_project(&path, &snapshot, None, ProjectScope::Session).unwrap();

        let (loaded, _) = load_campaign_project_upgrading(&path).expect("a file this wrote loads");

        assert_eq!(loaded.overlays.len(), 1);
        assert!(path.is_file(), "an adopted file was moved");
        let _ = fs::remove_file(&path);
    }

}

