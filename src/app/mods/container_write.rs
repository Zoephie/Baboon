//! The write lifecycle for Campaign Evolved IoStore containers: taking a
//! container out of service, unmapping it, swapping its files, and putting it
//! back. Reading and mounting containers belongs to `src/source/`; drawing the
//! outcome belongs to `src/app/ui/`.
//!
//! Windows is the reason this exists. A mounted container's `.ucas` is
//! memory-mapped and the Chimp workspace keeps a live handle on every `.pak`,
//! so a write that *truncates* those files fails at the OS with
//! `ERROR_USER_MAPPED_FILE` (1224) or `ERROR_SHARING_VIOLATION` (32) and
//! nothing connects the error to the mod being installed. Not every write
//! truncates, though: the in-place duplicate/delete writer only appends to the
//! `.ucas` and swaps the `.utoc` by rename, and it *reads through the very
//! mapping* an unmap would take away. So a lease says which kind of write it
//! is, and only the truncating kind unmaps.
//!
//! A workspace holds each mounted archive twice: in its source, and in the
//! reader made from it (`LoadedSourceData::tags`), which keeps the containers
//! as they were when it was made. So whoever takes an archive away or puts
//! another in its place makes the reader again ([`remake_reader`]), and then
//! says which tags have another version ([`Baboon::tags_remounted`]).

use super::*;
use std::path::{Path, PathBuf};
use crate::app::documents::{DiskReload, changes::ChangedTag};
use crate::core::source::store;
use crate::core::tag_key::path_within;
use blam_tags::{ChangeCause, ChangedParts, MountId, TagChange, TagVersion};

/// What the pending write does to the container's files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ContainerWriteMode {
    /// Export Mod and the Chimp exports: the `.utoc`/`.ucas`/`.pak` are
    /// created fresh, so every mapping and handle on them has to go first.
    Replace,
    /// Duplicate, delete, in-place save: the `.ucas` is appended to and the
    /// `.utoc` is swapped by rename, neither of which Windows blocks on a
    /// mapped file. Nothing is unmapped — the engine's in-place writer reads
    /// chunks through the mapping while it works, so taking it away would
    /// break the write rather than enable it.
    AppendInPlace,
}

/// Whether the leased files ended up different from how they started. Decides
/// whether Chimp has to be remounted: its `World` holds its own parsed copy of
/// every TOC, which a committed write makes stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ContainerWriteOutcome {
    Committed,
    Unchanged,
}

/// Where in the lifecycle something went wrong. Reported verbatim so a bug
/// report says which step failed rather than only that the mod did not install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum LeasePhase {
    /// Taking the container out of service.
    Acquire,
    /// Dropping the mappings and handles on it.
    Unmap,
    /// Building the replacement, before anything of the original is touched.
    Write,
    /// Moving the replacement over the original.
    Swap,
    /// Recording what the write means, after the files are in place.
    Commit,
    /// Putting the original back after a failure.
    Rollback,
    /// Reopening the container and the Chimp workspace over it.
    Remount,
}

impl LeasePhase {
    fn as_str(self) -> &'static str {
        match self {
            Self::Acquire => "taking the container out of service",
            Self::Unmap => "releasing the container",
            Self::Write => "building the replacement",
            Self::Swap => "replacing the files",
            Self::Commit => "committing",
            Self::Rollback => "rolling back",
            Self::Remount => "remounting",
        }
    }
}

/// Something Baboon can name that still holds a container open.
///
/// Every variant here is a fact, not a guess: each is established by looking at
/// state Baboon owns. What cannot be established is counted separately rather
/// than attributed to whichever job happens to be running.
#[derive(Clone, Debug)]
pub(in crate::app) enum ContainerHolder {
    /// The Unreal package workspace, which mounts every container under `Paks`
    /// a second time and keeps an open handle on every `.pak`.
    ChimpWorld { workspace: String, doing: String },
    /// A tracked background job that snapshots the whole source, and therefore
    /// every mounted archive with it.
    Job {
        workspace: String,
        job: &'static str,
    },
    /// Another container write already in flight against the same files.
    ConcurrentWrite,
}

impl std::fmt::Display for ContainerHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ChimpWorld { workspace, doing } => {
                write!(f, "the Unreal package workspace in {workspace} is {doing}")
            }
            Self::Job { workspace, job } => write!(f, "{job} is running in {workspace}"),
            Self::ConcurrentWrite => {
                write!(f, "another write to these files has not finished")
            }
        }
    }
}

/// Why a leased write could not proceed, in enough detail to act on.
#[derive(Clone, Debug)]
pub(in crate::app) struct ContainerWriteFailure {
    pub(in crate::app) phase: LeasePhase,
    /// The exact file, not the container's label — the label is what the pak
    /// is called, and the message has to name what is on disk.
    pub(in crate::app) file: PathBuf,
    pub(in crate::app) label: String,
    pub(in crate::app) holders: Vec<ContainerHolder>,
    /// Live references to the container this probe could not attribute to
    /// anything it tracks.
    pub(in crate::app) unattributed: usize,
    /// The OS error, when the phase was an actual file operation.
    pub(in crate::app) io: Option<String>,
}

impl ContainerWriteFailure {
    /// A failure at a file operation, where the OS error is the whole story
    /// and nothing is holding anything.
    pub(in crate::app) fn at(
        phase: LeasePhase,
        file: &Path,
        error: impl std::fmt::Display,
    ) -> Self {
        Self {
            phase,
            file: file.to_path_buf(),
            label: lease_label(file),
            holders: Vec::new(),
            unattributed: 0,
            io: Some(error.to_string()),
        }
    }
}

impl std::fmt::Display for ContainerWriteFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ({}, {})",
            self.file.display(),
            self.label,
            self.phase.as_str()
        )?;
        if let Some(io) = &self.io {
            write!(f, ": {io}")?;
        }
        if !self.holders.is_empty() {
            let named: Vec<String> = self.holders.iter().map(ToString::to_string).collect();
            write!(f, ": {}", named.join("; "))?;
        }
        match (self.holders.is_empty(), self.unattributed) {
            (_, 0) => {}
            // Nothing named at all. Saying "try again in a moment" here would
            // be inviting a retry loop against a hold that may never clear.
            (true, count) => write!(
                f,
                ": {count} background reader(s) still hold it, and Baboon cannot say which — \
                 every job it tracks has already finished. Export under a different name, or \
                 reload this workspace and try again."
            )?,
            (false, count) => write!(f, "; {count} further reader(s) it cannot name")?,
        }
        Ok(())
    }
}

/// What putting a container back accomplished. Never an error: by the time this
/// runs the files are already whatever they are going to be, and there is
/// nothing above it that could do better than say so.
#[derive(Default)]
pub(in crate::app) struct ContainerWriteReport {
    /// Containers that could not be reopened, by label and reason. A workspace
    /// carrying one of these must be reloaded before it is edited again.
    pub(in crate::app) reopen_failures: Vec<String>,
    pub(in crate::app) chimp_remounted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct ContainerLeaseId(u64);

/// A container reserved for writing.
///
/// Parked on [`Baboon`] rather than held by the caller whenever the write runs
/// on a worker, because the restore has to happen on the UI thread and the
/// terminal `WorkerMessage` is what brings control back there.
pub(in crate::app) struct ContainerWriteLease {
    id: ContainerLeaseId,
    mode: ContainerWriteMode,
    /// The `.utoc` being written, and by extension its siblings.
    target_utoc: PathBuf,
    /// Which kit and mounted-container slot this lease unmapped. Spans every
    /// open workspace, not just the one writing: two workspaces on the same
    /// install both map the same `.ucas`, and the other one's mapping blocks
    /// the write just as effectively.
    unmapped: Vec<(KitId, usize)>,
    /// Workspaces whose Chimp `World` this lease dropped and must remount.
    chimp_idled: Vec<KitId>,
    /// The tag an appending write gave other contents.
    rewritten: Option<RewrittenTag>,
    reopened: Option<blam_tags::iostore::IoStoreArchive>,
    /// Cleared by [`Baboon::release_container_write_lease`]. The `Drop` check
    /// below reads it.
    settled: bool,
}

/// The one tag whose contents an [`ContainerWriteMode::AppendInPlace`] write
/// replaced.
struct RewrittenTag {
    /// Its payload's path in the container.
    rel_path: String,
    /// The workspace whose document was written. It hears of the tag from
    /// [`Baboon::document_saved`].
    saved_from: Option<KitId>,
}

impl ContainerWriteLease {
    /// This write replaced the tag at `rel_path`, whose new contents came
    /// from the document of `saved_from` if that says so itself. Every other
    /// tag of the container holds what it held: an append adds chunks and
    /// takes entries out, and moves nothing.
    pub(super) fn note_rewritten_tag(&mut self, rel_path: &str, saved_from: Option<KitId>) {
        self.rewritten = Some(RewrittenTag { rel_path: rel_path.to_owned(), saved_from });
    }

    pub(super) fn use_reopened_archive(&mut self, archive: blam_tags::iostore::IoStoreArchive) {
        self.reopened = Some(archive);
    }

    /// The workspaces this lease took a mapping away from: those that had the
    /// file being written mounted. Each once, whatever slot held it.
    pub(in crate::app) fn unmapped_workspaces(&self) -> Vec<KitId> {
        let mut kits: Vec<KitId> = Vec::new();
        for (kit, _) in &self.unmapped {
            if !kits.contains(kit) {
                kits.push(*kit);
            }
        }
        kits
    }
}

impl Drop for ContainerWriteLease {
    fn drop(&mut self) {
        // Nothing can be restored from here — that needs `&mut Baboon`. Being
        // loud is the next best thing: a lease dropped without release means a
        // mapping never came back and a Chimp workspace is idle for good.
        debug_assert!(
            self.settled,
            "container write lease for {} dropped without release",
            self.target_utoc.display()
        );
        if !self.settled {
            eprintln!(
                "container write lease for {} dropped without release",
                self.target_utoc.display()
            );
        }
    }
}

/// The three files one container is made of. The `.baboon` sidecar is written
/// by the export separately and is never mapped, so it is not part of the swap.
pub(in crate::app) fn container_triplet(path: &Path) -> [PathBuf; 3] {
    [
        path.with_extension("utoc"),
        path.with_extension("ucas"),
        path.with_extension("pak"),
    ]
}

pub(in crate::app) fn remove_container_triplet(path: &Path) {
    for file in container_triplet(path) {
        let _ = fs::remove_file(file);
    }
}

/// Move a finished triplet over an existing one, keeping the original until
/// every file has landed.
///
/// Each existing file is renamed aside before anything is installed, so a
/// failure part-way through puts back exactly what was there rather than
/// leaving a container with two files from the new mod and one from the old —
/// which the game would mount and then fail to read.
pub(in crate::app) fn swap_container_triplet(
    temporary: &Path,
    output: &Path,
) -> Result<(), ContainerWriteFailure> {
    let incoming = container_triplet(temporary);
    let targets = container_triplet(output);
    let backups = [
        output.with_extension("utoc.previous"),
        output.with_extension("ucas.previous"),
        output.with_extension("pak.previous"),
    ];
    // Putting the originals back. A rollback that itself fails is the one
    // outcome the user has to hear about in its own words: the container is
    // left made of files from two different mods, which the game will mount and
    // then fail to read.
    let roll_back = |done: &[usize]| -> Option<ContainerWriteFailure> {
        let mut stuck = Vec::new();
        for &index in done.iter().rev() {
            if let Err(error) = fs::rename(&backups[index], &targets[index]) {
                stuck.push(format!("{}: {error}", targets[index].display()));
            }
        }
        (!stuck.is_empty())
            .then(|| ContainerWriteFailure::at(LeasePhase::Rollback, output, stuck.join("; ")))
    };

    let mut backed_up = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        if !target.exists() {
            continue;
        }
        let _ = fs::remove_file(&backups[index]);
        if let Err(error) = fs::rename(target, &backups[index]) {
            let failure = roll_back(&backed_up)
                .unwrap_or_else(|| ContainerWriteFailure::at(LeasePhase::Swap, target, error));
            remove_container_triplet(temporary);
            return Err(failure);
        }
        backed_up.push(index);
    }
    let mut installed = Vec::new();
    for index in 0..incoming.len() {
        if let Err(error) = fs::rename(&incoming[index], &targets[index]) {
            for &done in installed.iter().rev() {
                let _ = fs::remove_file(&targets[done]);
            }
            let failure = roll_back(&backed_up).unwrap_or_else(|| {
                ContainerWriteFailure::at(LeasePhase::Swap, &targets[index], error)
            });
            remove_container_triplet(temporary);
            return Err(failure);
        }
        installed.push(index);
    }
    for index in backed_up {
        let _ = fs::remove_file(&backups[index]);
    }
    Ok(())
}

/// Where a replacement container is built before it takes the place of the one
/// on disk.
///
/// A *subdirectory* of the output's own folder, not a differently-named file
/// beside it, for two reasons. The container id the writer stamps into the TOC
/// is CityHash64 of the file stem, so a staging name of `mymod_P.building`
/// would ship a container declaring itself under a name nothing else uses —
/// keeping the stem identical keeps the id right. And staying inside the same
/// folder keeps the final move a same-volume rename rather than a copy.
pub(in crate::app) fn staging_utoc_for(output: &Path) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let file_name = output.file_name().unwrap_or_else(|| "mod.utoc".as_ref());
    output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".baboon-export-{}-{nonce}", std::process::id()))
        .join(file_name)
}

/// How old another process's staging folder must be before it counts as
/// abandoned. A container write takes seconds; an hour leaves room for a slow
/// disk without leaving a crashed run's copy in `Paks` for long.
const STALE_STAGING_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Remove staging folders a crashed Baboon left in `folder`.
///
/// Staging sits beside the output, which by default is inside the game's
/// `Paks`, and holds a full `_P` triplet: left there by a crash, it is a
/// second copy of the mod the game mounts. A folder named for this process is
/// left alone, since it may be a write still in progress, and so is another
/// process's folder made within [`STALE_STAGING_AGE`]: a second Baboon may be
/// writing into the same folder right now. The age comes from the folder's
/// name, which [`staging_utoc_for`] stamps with its creation time.
pub(in crate::app) fn sweep_stale_staging(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let ours = format!(".baboon-export-{}-", std::process::id());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(rest) = name.strip_prefix(".baboon-export-") else {
            continue;
        };
        if name.starts_with(&ours) || !entry.path().is_dir() {
            continue;
        }
        // `<pid>-<nanos since the epoch>`; a name that doesn't parse is not
        // one this code made, so it is left alone.
        let Some(created) = rest.rsplit_once('-').and_then(|(_, nonce)| nonce.parse::<u128>().ok()) else {
            continue;
        };
        if now.saturating_sub(created) >= STALE_STAGING_AGE.as_nanos() {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Remove a staging container and the directory [`staging_utoc_for`] made for
/// it, leaving nothing behind whether the write succeeded or failed.
pub(in crate::app) fn discard_staging(staging_utoc: &Path) {
    remove_container_triplet(staging_utoc);
    if let Some(directory) = staging_utoc.parent() {
        let _ = fs::remove_dir(directory);
    }
}

impl Baboon {
    /// Reserve a container for writing.
    ///
    /// Refuses a second concurrent write to the same files, and for a
    /// truncating write drops every Chimp `World` whose install covers the
    /// target — that is what closes the `.pak` handles. Nothing is unmapped
    /// yet: the caller still has reads to do through the very archives a write
    /// is about to replace.
    pub(in crate::app) fn acquire_container_write_lease(
        &mut self,
        target_utoc: &Path,
        mode: ContainerWriteMode,
    ) -> Result<ContainerWriteLease, ContainerWriteFailure> {
        let target_utoc = target_utoc.to_path_buf();
        if self
            .mods.container_write_leases
            .values()
            .any(|lease| {
                blam_tags::tag_file_backends::tag_files_iostore::paths_are_same_file(&lease.target_utoc, &target_utoc)
            })
        {
            return Err(ContainerWriteFailure {
                phase: LeasePhase::Acquire,
                file: target_utoc.clone(),
                label: lease_label(&target_utoc),
                holders: vec![ContainerHolder::ConcurrentWrite],
                unattributed: 0,
                io: None,
            });
        }
        let id = ContainerLeaseId(self.mods.next_container_lease);
        self.mods.next_container_lease = self.mods.next_container_lease.wrapping_add(1);
        let mut lease = ContainerWriteLease {
            id,
            mode,
            target_utoc: target_utoc.clone(),
            unmapped: Vec::new(),
            chimp_idled: Vec::new(),
            rewritten: None,
            reopened: None,
            settled: false,
        };
        if mode == ContainerWriteMode::AppendInPlace {
            // The `.utoc` is still swapped by rename, so Chimp's parsed copy of
            // it goes stale — but nothing has to be released to let the write
            // happen, and idling the workspace for it would be gratuitous. It
            // is remounted on commit instead.
            return Ok(lease);
        }
        for kit_index in 0..self.model.kits.len() {
            if !self.model.chimp_covers(kit_index, &target_utoc) {
                continue;
            }
            let kit_id = self.model.kits[kit_index].id;
            match std::mem::replace(&mut self.model.kits[kit_index].chimp.mount, ChimpMount::Idle) {
                ChimpMount::Ready(world) => {
                    // Sole ownership is the whole point: a clone in a background
                    // job keeps the `.ucas` mapped and the `.pak` open whatever
                    // this does, so dropping ours would only hide the problem.
                    if std::sync::Arc::strong_count(&world) > 1 {
                        let doing = self.chimp_activity(kit_index);
                        self.model.kits[kit_index].chimp.mount = ChimpMount::Ready(world);
                        let failure = ContainerWriteFailure {
                            phase: LeasePhase::Acquire,
                            file: target_utoc.clone(),
                            label: lease_label(&target_utoc),
                            holders: vec![ContainerHolder::ChimpWorld {
                                workspace: self.model.workspace_label(kit_index),
                                doing,
                            }],
                            unattributed: 0,
                            io: None,
                        };
                        lease.settled = true;
                        let _ = self.release_container_write_lease_inner(
                            lease,
                            ContainerWriteOutcome::Unchanged,
                        );
                        return Err(failure);
                    }
                    drop(world);
                    lease.chimp_idled.push(kit_id);
                }
                ChimpMount::Loading => {
                    // A mount worker in flight will `World::open` mid-write and
                    // map every `.ucas` again. Put the state back and refuse.
                    self.model.kits[kit_index].chimp.mount = ChimpMount::Loading;
                    let failure = ContainerWriteFailure {
                        phase: LeasePhase::Acquire,
                        file: target_utoc.clone(),
                        label: lease_label(&target_utoc),
                        holders: vec![ContainerHolder::ChimpWorld {
                            workspace: self.model.workspace_label(kit_index),
                            doing: "still mounting".to_owned(),
                        }],
                        unattributed: 0,
                        io: None,
                    };
                    lease.settled = true;
                    let _ = self.release_container_write_lease_inner(
                        lease,
                        ContainerWriteOutcome::Unchanged,
                    );
                    return Err(failure);
                }
                // Idle or failed: nothing held, and nothing to put back.
                other => self.model.kits[kit_index].chimp.mount = other,
            }
        }
        Ok(lease)
    }

    /// Drop every `.ucas` mapping Baboon holds on the leased container, across
    /// every open workspace. A no-op for an appending write.
    ///
    /// Call only once every archive read the write needs has already happened:
    /// a released partition refuses every payload read until it is restored.
    pub(in crate::app) fn unmap_leased_containers(
        &mut self,
        lease: &mut ContainerWriteLease,
    ) -> Result<(), ContainerWriteFailure> {
        if lease.mode == ContainerWriteMode::AppendInPlace {
            return Ok(());
        }
        let target_utoc = lease.target_utoc.clone();
        for kit_index in 0..self.model.kits.len() {
            let Some(source) = self.model.kits[kit_index].source.as_ref() else {
                continue;
            };
            let targets = crate::core::source::mounted_containers_at(&source.source, &target_utoc);
            if targets.is_empty() {
                continue;
            }
            let kit_id = self.model.kits[kit_index].id;
            // The workspace's own reader holds a second reference to every
            // archive, so it is off them while they are asked for. Its next
            // one is made at once: a tag of any other container still reads
            // while this one is out of service.
            let mut refused = None;
            if let Some(source) = self.model.kits[kit_index].source.as_mut() {
                let_go_of_archives(source);
                if let TagSource::IoStoreContainerSet { containers, .. } = &mut source.source {
                    for index in targets {
                        let Some(mounted) = containers.get_mut(index) else {
                            continue;
                        };
                        match std::sync::Arc::get_mut(&mut mounted.archive) {
                            Some(archive) => {
                                archive.release_partition();
                                lease.unmapped.push((kit_id, index));
                            }
                            None => {
                                let extra = std::sync::Arc::strong_count(&mounted.archive) - 1;
                                refused = Some((mounted.chunk_label.clone(), extra));
                                break;
                            }
                        }
                    }
                }
                remake_reader(source);
            }
            if let Some((label, extra)) = refused {
                // Other workspaces mounting the same file are not named: this
                // lease releases their mappings itself, so one released before
                // this failure, or due next, is not what holds it.
                let (holders, unattributed) =
                    self.probe_container_holders(kit_index, &target_utoc, Vec::new(), extra);
                return Err(ContainerWriteFailure {
                    phase: LeasePhase::Unmap,
                    file: target_utoc.with_extension("ucas"),
                    label,
                    holders,
                    unattributed,
                    io: None,
                });
            }
        }
        Ok(())
    }

    /// Put everything the lease took back: reopen what was unmapped, remount
    /// the Chimp workspaces it idled, and settle the lease.
    pub(in crate::app) fn release_container_write_lease(
        &mut self,
        lease: ContainerWriteLease,
        outcome: ContainerWriteOutcome,
        ctx: &egui::Context,
    ) -> ContainerWriteReport {
        let mut report = self.release_container_write_lease_inner(lease, outcome);
        report.chimp_remounted = self.drain_pending_chimp_remounts(ctx);
        report
    }

    /// Restart every Unreal package workspace a finished write idled.
    ///
    /// Separate from the release because the acquire path can idle one
    /// workspace and then refuse on the next, and it has no `egui::Context` to
    /// remount with. A queue nothing drained would leave that workspace idle
    /// for the rest of the session.
    pub(in crate::app) fn drain_pending_chimp_remounts(&mut self, ctx: &egui::Context) -> usize {
        let mut restarted = 0;
        let mut seen = std::collections::HashSet::new();
        for kit in std::mem::take(&mut self.mods.pending_chimp_remounts) {
            let Some(kit_index) = self.model.kit_index(kit) else { continue };
            if !seen.insert(kit) || !matches!(self.model.kits[kit_index].chimp.mount, ChimpMount::Idle) {
                continue;
            }
            if self.mods.container_write_leases.values().any(|lease| {
                lease.mode == ContainerWriteMode::Replace && self.model.chimp_covers(kit_index, &lease.target_utoc)
            }) {
                self.mods.pending_chimp_remounts.push(kit);
            } else {
                self.begin_chimp_mount(kit_index, ctx);
                restarted += 1;
            }
        }
        restarted
    }

    /// Release an [`ContainerWriteMode::AppendInPlace`] lease without a context
    /// to restart anything with. It unmaps nothing, but a committed write still
    /// idles every Unreal package workspace that covers the target and queues
    /// it for a remount; those are restarted by the frame's lease sweep, not
    /// here, so the report's remount count is always zero.
    pub(in crate::app) fn release_in_place_lease(
        &mut self,
        lease: ContainerWriteLease,
        outcome: ContainerWriteOutcome,
    ) -> ContainerWriteReport {
        debug_assert!(
            lease.unmapped.is_empty(),
            "an in-place lease unmaps nothing"
        );
        self.release_container_write_lease_inner(lease, outcome)
    }

    /// Write a container triplet at `output` that may replace one already
    /// there, mounted or not: the one sequence every replacing write takes.
    ///
    /// `build` writes the new triplet at the staging path it is given, with
    /// every container still mapped, because a build reads its base container
    /// while it writes and that base may be the very container being replaced.
    /// Only then is the old one unmapped and the new one swapped over it.
    /// Writing straight to `output` instead truncates files that are mapped
    /// and held open: Windows refuses it, and elsewhere a read through the
    /// mount can then fault. A failure before the swap leaves `output` as it
    /// was, and the error says so.
    ///
    /// Unreal package workspaces idled for the write are queued for a remount,
    /// which the frame's lease sweep starts.
    pub(in crate::app) fn write_replacing_container(
        &mut self,
        output: &Path,
        build: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<ReplacedContainer, String> {
        let (lease, staging) = self.begin_replacing_container(output)?;
        let built = build(&staging);
        self.finish_replacing_container(lease, output, &staging, built)
    }

    /// The first half of [`Self::write_replacing_container`], for a build that
    /// runs on a worker: take the lease on `output` and make the staging
    /// folder. Returns the lease and the staging `.utoc` the build writes.
    pub(in crate::app) fn begin_replacing_container(
        &mut self,
        output: &Path,
    ) -> Result<(ContainerWriteLease, PathBuf), String> {
        let lease = self
            .acquire_container_write_lease(output, ContainerWriteMode::Replace)
            .map_err(|failure| failure.to_string())?;
        if let Some(folder) = output.parent() {
            sweep_stale_staging(folder);
        }
        let staging = staging_utoc_for(output);
        if let Some(directory) = staging.parent()
            && let Err(error) = std::fs::create_dir_all(directory)
        {
            let _ = self.release_container_write_lease_inner(lease, ContainerWriteOutcome::Unchanged);
            return Err(ContainerWriteFailure::at(LeasePhase::Write, directory, error).to_string());
        }
        Ok((lease, staging))
    }

    /// The second half of [`Self::write_replacing_container`]: given what the
    /// build at `staging` came to, unmap the old triplet, swap the new one over
    /// `output` and release the lease. A failed build leaves `output` as it
    /// was. Every borrow of a mounted archive the build held must be gone by
    /// now, or the unmap is refused.
    pub(in crate::app) fn finish_replacing_container(
        &mut self,
        mut lease: ContainerWriteLease,
        output: &Path,
        staging: &Path,
        built: Result<(), String>,
    ) -> Result<ReplacedContainer, String> {
        if let Err(error) = built {
            discard_staging(staging);
            let _ = self.release_container_write_lease_inner(lease, ContainerWriteOutcome::Unchanged);
            return Err(format!(
                "{}. Nothing was replaced",
                ContainerWriteFailure::at(LeasePhase::Write, staging, error)
            ));
        }
        if let Err(failure) = self.unmap_leased_containers(&mut lease) {
            discard_staging(staging);
            let _ = self.release_container_write_lease_inner(lease, ContainerWriteOutcome::Unchanged);
            return Err(failure.to_string());
        }
        // `swap_container_triplet` puts back whatever it moved aside, and says
        // so in the phase it reports.
        let written = swap_container_triplet(staging, output);
        discard_staging(staging);
        let replaced_mounts = lease.unmapped_workspaces();
        let report = self.release_container_write_lease_inner(
            lease,
            if written.is_ok() {
                ContainerWriteOutcome::Committed
            } else {
                ContainerWriteOutcome::Unchanged
            },
        );
        written.map_err(|failure| failure.to_string())?;
        Ok(ReplacedContainer {
            replaced_mounts,
            reopen_failures: report.reopen_failures,
        })
    }

    /// The part of the release that needs no `egui::Context`, so the acquire
    /// path can undo itself without threading one through. Chimp remounts are
    /// queued for the caller above rather than started here.
    fn release_container_write_lease_inner(
        &mut self,
        mut lease: ContainerWriteLease,
        outcome: ContainerWriteOutcome,
    ) -> ContainerWriteReport {
        let mut report = ContainerWriteReport::default();
        for (kit_id, index) in std::mem::take(&mut lease.unmapped) {
            let Some(kit_index) = self.model.kit_index(kit_id) else {
                continue;
            };
            if let Some(failure) = self.reopen_unmapped_container(kit_index, index, &mut lease) {
                report.reopen_failures.push(failure);
            }
        }
        // A write that changed nothing leaves Chimp's parsed TOCs valid, but it
        // was still idled to get the handles out of the way, so it goes back
        // either way. The outcome only decides whether a workspace that was
        // *not* idled needs remounting too.
        let mut remount = std::mem::take(&mut lease.chimp_idled);
        if outcome == ContainerWriteOutcome::Committed
            && lease.mode == ContainerWriteMode::AppendInPlace
        {
            let target = lease.target_utoc.clone();
            // An append renames a new `.utoc` over the old one, and every
            // workspace mounting it parsed the old TOC into memory: each would
            // go on serving the tag as it was before the write. So every mount
            // of the target is reopened, not just the writer's (which may
            // install its own reopen on top, with the same contents).
            for kit_index in 0..self.model.kits.len() {
                let mounted = self.model.kits[kit_index]
                    .source
                    .as_ref()
                    .map(|source| crate::core::source::mounted_containers_at(&source.source, &target))
                    .unwrap_or_default();
                for index in mounted {
                    if let Some(failure) = self.reopen_unmapped_container(kit_index, index, &mut lease) {
                        report.reopen_failures.push(failure);
                    }
                }
            }
            for kit_index in 0..self.model.kits.len() {
                let kit_id = self.model.kits[kit_index].id;
                if remount.contains(&kit_id) {
                    continue;
                }
                // A mount still loading may already have read the old TOCs,
                // and would finish as ready with them; queued, it is started
                // again, and the new mount's id drops the old one's answer.
                if self.model.chimp_covers(kit_index, &target)
                    && matches!(
                        self.model.kits[kit_index].chimp.mount,
                        ChimpMount::Ready(_) | ChimpMount::Loading
                    )
                {
                    self.model.kits[kit_index].chimp.mount = ChimpMount::Idle;
                    remount.push(kit_id);
                }
            }
        }
        self.mods.pending_chimp_remounts.extend(remount);
        self.mods.container_write_leases.remove(&lease.id);
        lease.settled = true;
        report
    }

    /// Park a lease whose write runs on a worker thread. The terminal
    /// `WorkerMessage` carries the id back so the completion handler can find
    /// it again on the UI thread.
    pub(in crate::app) fn park_container_write_lease(
        &mut self,
        lease: ContainerWriteLease,
    ) -> ContainerLeaseId {
        let id = lease.id;
        self.mods.container_write_leases.insert(id, lease);
        id
    }

    pub(in crate::app) fn take_container_write_lease(
        &mut self,
        id: ContainerLeaseId,
    ) -> Option<ContainerWriteLease> {
        self.mods.container_write_leases.remove(&id)
    }

    /// Release every parked lease belonging to a workspace that has gone away,
    /// so a lease can never outlive the kit it was taken for.
    pub(in crate::app) fn sweep_container_write_leases(&mut self, ctx: &egui::Context) {
        // First, anything an acquire idled before refusing: it never reached a
        // release, so this is the only thing that puts it back.
        self.drain_pending_chimp_remounts(ctx);
        let orphaned: Vec<ContainerLeaseId> = self
            .mods.container_write_leases
            .iter()
            .filter(|(_, lease)| {
                lease
                    .unmapped
                    .iter()
                    .map(|(kit, _)| *kit)
                    .chain(lease.chimp_idled.iter().copied())
                    .any(|kit| self.model.kit_index(kit).is_none())
            })
            .map(|(id, _)| *id)
            .collect();
        for id in orphaned {
            if let Some(lease) = self.mods.container_write_leases.remove(&id) {
                self.release_container_write_lease(lease, ContainerWriteOutcome::Unchanged, ctx);
            }
        }
    }

    /// Reopen one container that `lease` was for, returning a description of
    /// the failure when it could not be, and tell whoever reads a tag of it
    /// when its file is another one now.
    ///
    /// The container on disk is a different file now, so its index is reopened
    /// rather than the old one remapped: an override container ships no
    /// directory index, and `reopen_container_archive` is what rebuilds its
    /// file list. Remapping is the fallback, which at least leaves the mount
    /// readable.
    fn reopen_unmapped_container(
        &mut self,
        kit_index: usize,
        index: usize,
        lease: &mut ContainerWriteLease,
    ) -> Option<String> {
        // Reopened through a borrow, not a clone of the list: a cloned list
        // holds a second `Arc` of every archive, the released one included,
        // and while it lives `Arc::get_mut` below can never take the archive
        // back to remap it.
        let kit = self.model.kits.get(kit_index)?;
        let source = kit.source.as_ref()?;
        if !crate::core::source::mounted_containers_at(&source.source, &lease.target_utoc).contains(&index) {
            return None;
        }
        let reopened = {
            let TagSource::IoStoreContainerSet {
                root, containers, ..
            } = &source.source
            else {
                return None;
            };
            if lease.rewritten.as_ref().is_some_and(|tag| tag.saved_from == Some(kit.id))
                && let Some(reopened) = lease.reopened.take()
            {
                Ok(reopened)
            } else {
                crate::core::source::reopen_container_archive(root, containers, index)
            }
        };
        let source = self.model.kits.get_mut(kit_index)?.source.as_mut()?;
        let_go_of_archives(source);
        let mut versions = None;
        let mut failure = None;
        if let TagSource::IoStoreContainerSet { containers, .. } = &mut source.source
            && let Some(mounted) = containers.get_mut(index)
        {
            // A mounted container is the version of the file it was opened
            // from, whatever has become of the file since.
            let before = mounted.mount_id();
            failure = put_back(mounted, reopened);
            versions = Some((before, mounted.mount_id()));
        }
        remake_reader(source);
        if let Some((before, after)) = versions
            && before != after
        {
            self.tags_of_container_rewritten(kit_index, index, before, after, lease);
        }
        failure
    }

    /// The write of `lease` made the container that kit `kit_index` has
    /// mounted at `index` the file `after`: say so of every tag the kit reads
    /// from it. The entries stay as they are: a tag the write added or took
    /// away is told of by whoever did it.
    fn tags_of_container_rewritten(
        &mut self,
        kit_index: usize,
        index: usize,
        before: MountId,
        after: MountId,
        lease: &ContainerWriteLease,
    ) {
        let kit = self.model.kits[kit_index].id;
        self.tags_remounted(kit_index, |_, entry| {
            let TagEntryLocation::Container { container, rel_path } = &entry.location else {
                return None;
            };
            if *container != index {
                return None;
            }
            let rewritten = lease.rewritten.as_ref().filter(|tag| tag.rel_path == *rel_path);
            if rewritten.is_some_and(|tag| tag.saved_from == Some(kit)) {
                return None;
            }
            let same_contents = match lease.mode {
                ContainerWriteMode::Replace => false,
                // An append with no known write footprint (for example a
                // Chimp write) cannot prove that a tag kept its old bytes.
                ContainerWriteMode::AppendInPlace => lease.rewritten.is_some() && rewritten.is_none(),
            };
            Some(RemountedTag { from: TagVersion::Packed(before), to: TagVersion::Packed(after), same_contents })
        });
    }

    /// Containers of kit `kit_index` were mounted or written: every tag
    /// `remounted` answers for has the version it says. All of them go out as
    /// one batch, in the order of the kit's entries.
    ///
    /// An open document that held its package's tag is read again when that
    /// one's contents differ, and the read says what changed. One with edits
    /// of its own, unsaved or set aside for the mod they go into, keeps them.
    pub(super) fn tags_remounted(
        &mut self,
        kit_index: usize,
        remounted: impl Fn(&LoadedSourceData, &TagEntry) -> Option<RemountedTag>,
    ) {
        let kit = &mut self.model.kits[kit_index];
        let kit_id = kit.id;
        let Some(source) = kit.source.as_ref() else {
            return;
        };
        let mut changes = Vec::new();
        let mut read_again = Vec::new();
        for entry in source.full_entry_set() {
            let Some(RemountedTag { from, to, same_contents }) = remounted(source, entry) else {
                continue;
            };
            if from.same(&to) {
                continue;
            }
            let mut changed = ChangedTag {
                change: TagChange {
                    tag: store::tag_key(&source.tags, entry),
                    from: from.clone(),
                    to: to.clone(),
                    parts: if same_contents { ChangedParts::Nothing } else { ChangedParts::Whole },
                    cause: ChangeCause::Mount,
                    settled: true,
                },
                entry: Some(Arc::from(entry.key.as_str())),
            };
            if let Some(doc) = kit.parsed_tags.get_mut(&entry.key) {
                let document_has_same_bytes = same_contents && doc.stored().same(&from);
                if !document_has_same_bytes && doc.matches_file() && !doc.stored().same(&to) {
                    changed.change.from = doc.stored().clone();
                    changed.change.parts = ChangedParts::Whole;
                    read_again.push((entry.key.clone(), changed));
                    continue;
                }
                if document_has_same_bytes {
                    doc.restamp_stored(to);
                } else {
                    doc.note_stored(to);
                }
            }
            changes.push(changed);
        }
        if !read_again.is_empty() {
            // The status line says how the write went, not that its tags load.
            let status = self.model.status.clone();
            let ctx = self.egui_ctx.clone();
            for (key, changed) in read_again {
                if self.load_tag_in(kit_index, key.clone(), &ctx, true)
                    || self.model.kits[kit_index].loading_tags.contains(&key)
                {
                    let disk = &mut self.model.kits[kit_index].disk;
                    disk.reloads.insert(key.clone(), DiskReload::Mount);
                    disk.await_reload(key, changed);
                } else {
                    changes.push(changed);
                }
            }
            self.model.set_status(status);
        }
        if !changes.is_empty() {
            self.queue_changes(kit_id, changes);
        }
    }

    /// Name what still holds a mounted container, and count what cannot be
    /// named.
    ///
    /// The count is exact — it comes from the reference count. The names are
    /// not proof: a tracked job that snapshots the source is listed because it
    /// is the likely holder. Anything left over is reported as a number, since
    /// a wrong name here sends the user to close a window that was never the
    /// problem.
    fn probe_container_holders(
        &self,
        kit_index: usize,
        target_utoc: &Path,
        mut holders: Vec<ContainerHolder>,
        unattributed: usize,
    ) -> (Vec<ContainerHolder>, usize) {
        let workspace = self.model.workspace_label(kit_index);
        let kit_id = self.model.kits[kit_index].id;
        let mut remaining = unattributed;
        let tracked: [(&'static str, bool); 10] = [
            // These two record the workspace they run in; one running in
            // another workspace holds that workspace's archives, not these.
            (
                "a bulk tag extraction",
                self.export.container_dump_job.as_ref().is_some_and(|job| job.kit == kit_id),
            ),
            (
                "a tag duplicate",
                self.tag_ops.container_duplicate_running.contains(&kit_id),
            ),
            (
                "a tag delete",
                self.tag_ops.container_delete_running.contains(&kit_id),
            ),
            (
                "a tag rename",
                self.tag_ops.container_rename_running.contains(&kit_id),
            ),
            (
                "a level export",
                self.chimp.chimp_level_job.as_ref().is_some_and(|job| job.kit == kit_id),
            ),
            ("a Chimp save", self.chimp.chimp_writes.contains_key(&kit_id)),
            ("a runtime poke", self.poke.poke_direct_running),
            (
                "a read of field values",
                self.search.value_passes.iter().any(|pass| pass.kit == kit_id),
            ),
            ("a tag load", !self.model.kits[kit_index].loading_tags.is_empty()),
            (
                "a save into the game's pak",
                self.mods.in_place_saves_running.contains(&kit_id),
            ),
        ];
        for (job, running) in tracked {
            // One reference accounted for per running job, and no further: the
            // count is what is known, and naming more jobs than there are
            // references would be inventing holders.
            if running && remaining > 0 {
                holders.push(ContainerHolder::Job {
                    workspace: workspace.clone(),
                    job,
                });
                remaining -= 1;
            }
        }
        // Chimp holds its own separate mapping and `.pak` handle rather than a
        // clone of this archive, so it never accounts for one of the count.
        if self.model.chimp_covers(kit_index, target_utoc) {
            holders.push(ContainerHolder::ChimpWorld {
                workspace,
                doing: self.chimp_activity(kit_index),
            });
        }
        (holders, remaining)
    }

}

/// What [`Baboon::write_replacing_container`] did besides writing.
pub(in crate::app) struct ReplacedContainer {
    /// The workspaces that had the replaced triplet mounted, which now serve
    /// the new contents through the lease's reopen. Spans every open
    /// workspace, so "this workspace already had it" is a membership test.
    pub(in crate::app) replaced_mounts: Vec<KitId>,
    /// Mounted containers that could not be reopened afterwards.
    pub(in crate::app) reopen_failures: Vec<String>,
}

/// What a mount or a container write made of one tag: the version it had, the
/// one it has, and whether its contents are the same.
pub(super) struct RemountedTag {
    pub(super) from: TagVersion,
    pub(super) to: TagVersion,
    pub(super) same_contents: bool,
}

/// Make `source`'s reader again over the containers as they are mounted now.
pub(in crate::app) fn remake_reader(source: &mut LoadedSourceData) {
    source.tags = store::tag_kit(&source.source, source.tags.definitions_root());
}

/// Take `source`'s reader off its mounted archives, until [`remake_reader`].
/// It is the same store with nothing mounted.
pub(super) fn let_go_of_archives(source: &mut LoadedSourceData) {
    let TagSource::IoStoreContainerSet { root, .. } = &source.source else {
        return;
    };
    let nothing_mounted = TagSource::IoStoreContainerSet {
        root: root.clone(),
        containers: Vec::new(),
        index: Default::default(),
        packages: Default::default(),
        shipped: Default::default(),
    };
    source.tags = store::tag_kit(&nothing_mounted, source.tags.definitions_root());
}

/// Put what reopening `mounted`'s file came to in its place, returning a
/// description of the failure when it did not open. A partition that was
/// released is mapped again then.
fn put_back(
    mounted: &mut crate::core::source::MountedContainer,
    reopened: Result<blam_tags::iostore::IoStoreArchive, impl std::fmt::Display>,
) -> Option<String> {
    let error = match reopened {
        Ok(archive) => {
            mounted.archive = std::sync::Arc::new(archive);
            return None;
        }
        Err(error) => error,
    };
    let label = &mounted.chunk_label;
    if let Some(archive) = std::sync::Arc::get_mut(&mut mounted.archive)
        && archive.remap_partition().is_ok()
    {
        return Some(format!("{label}: {error} (reading the file already there)"));
    }
    Some(format!("{label}: {error} — this workspace cannot read that container until it is reloaded"))
}

fn lease_label(target_utoc: &Path) -> String {
    target_utoc
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("container")
        .to_owned()
}

impl Model {
    /// Whether this workspace's Chimp mount covers `target_utoc`.
    fn chimp_covers(&self, kit_index: usize, target_utoc: &Path) -> bool {
        if matches!(
            self.kits[kit_index].chimp.mount,
            ChimpMount::Idle | ChimpMount::Failed(_)
        ) {
            return false;
        }
        self.kits[kit_index]
            .source
            .as_ref()
            .is_some_and(|source| path_within(target_utoc, source.source.root_path()))
    }

    pub(in crate::app) fn workspace_label(&self, kit_index: usize) -> String {
        self.kits[kit_index]
            .source
            .as_ref()
            .map(|source| source.label.clone())
            .unwrap_or_else(|| "this workspace".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(holders: Vec<ContainerHolder>, unattributed: usize) -> ContainerWriteFailure {
        ContainerWriteFailure {
            phase: LeasePhase::Unmap,
            file: PathBuf::from("D:/Game/Paks/~mods/mymod_P.ucas"),
            label: "mymod_P".to_owned(),
            holders,
            unattributed,
            io: None,
        }
    }

    /// An in-place save holds every archive its workspace mounts until it
    /// finishes, so a refused unmap names it rather than calling the holder
    /// unknown.
    #[test]
    fn a_running_in_place_save_is_named_as_a_holder_and_other_workspaces_jobs_are_not() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        let target = PathBuf::from("D:/Game/Paks/~mods/mymod_P.utoc");
        let (holders, remaining) = app.probe_container_holders(0, &target, Vec::new(), 1);
        assert!(holders.is_empty() && remaining == 1, "{holders:?}");
        // A bulk extraction in another workspace holds that one's archives.
        app.export.container_dump_job = Some(crate::app::shell::ContainerDumpJob {
            kit: KitId(u64::MAX),
            output: target.clone(),
            done: 0,
            total: 1,
            started: std::time::Instant::now(),
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        let (holders, remaining) = app.probe_container_holders(0, &target, Vec::new(), 1);
        assert!(holders.is_empty() && remaining == 1, "named another workspace's job: {holders:?}");
        app.export.container_dump_job = None;
        app.mods.in_place_saves_running.push(kit);
        let (holders, remaining) = app.probe_container_holders(0, &target, Vec::new(), 1);
        assert_eq!(remaining, 0);
        assert!(
            holders.iter().any(|holder| matches!(
                holder,
                ContainerHolder::Job { job: "a save into the game's pak", .. }
            )),
            "{holders:?}"
        );
    }

    #[test]
    fn a_named_holder_is_named_and_nothing_is_invented() {
        let text = failure(
            vec![ContainerHolder::ChimpWorld {
                workspace: "Paks (12 packs)".to_owned(),
                doing: "indexing package types".to_owned(),
            }],
            0,
        )
        .to_string();
        assert!(text.contains("mymod_P.ucas"), "{text}");
        assert!(text.contains("releasing the container"), "{text}");
        assert!(text.contains("indexing package types"), "{text}");
        assert!(!text.contains("cannot say"), "{text}");
    }

    #[test]
    fn an_unattributed_hold_says_so_rather_than_guessing() {
        // The one thing this message must never do is send the user to close
        // something Baboon has no evidence about.
        let text = failure(Vec::new(), 2).to_string();
        assert!(text.contains("2 background reader(s)"), "{text}");
        assert!(text.contains("cannot say which"), "{text}");
        assert!(!text.contains("try again in a moment"), "{text}");
    }

    #[test]
    fn a_partial_attribution_reports_both_halves() {
        let text = failure(
            vec![ContainerHolder::Job {
                workspace: "Paks (12 packs)".to_owned(),
                job: "a bulk tag extraction",
            }],
            2,
        )
        .to_string();
        assert!(text.contains("a bulk tag extraction is running"), "{text}");
        assert!(text.contains("2 further reader(s)"), "{text}");
    }

    #[test]
    fn a_concurrent_write_is_refused_by_name() {
        let text = ContainerWriteFailure {
            phase: LeasePhase::Acquire,
            file: PathBuf::from("D:/Game/Paks/~mods/mymod_P.utoc"),
            label: "mymod_P".to_owned(),
            holders: vec![ContainerHolder::ConcurrentWrite],
            unattributed: 0,
            io: None,
        }
        .to_string();
        assert!(text.contains("another write to these files"), "{text}");
    }

    #[test]
    fn staging_keeps_the_stem_so_the_container_id_is_the_real_one() {
        // The writer hashes the file stem into the TOC's container id, so a
        // staging file named anything else ships a container declaring itself
        // under a name nothing will ever look for.
        let output = PathBuf::from("D:/Game/Paks/~mods/mymod_P.utoc");
        let staging = staging_utoc_for(&output);
        assert_eq!(staging.file_name(), output.file_name());
        // One level down, inside the output's own folder, so the swap is a
        // same-volume rename.
        assert_eq!(staging.parent().and_then(Path::parent), output.parent());
        let directory = staging
            .parent()
            .and_then(Path::file_name)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(directory.starts_with(".baboon-export-"), "{directory}");
    }

    #[test]
    fn old_staging_left_by_another_process_is_swept_and_a_recent_one_is_kept() {
        let folder = crate::core::test_kits::unique_temp_dir("staging-sweep");
        let stale = folder.join(".baboon-export-1-123");
        let ours = folder.join(format!(".baboon-export-{}-456", std::process::id()));
        // Another process's write that started a moment ago.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let running = folder.join(format!(".baboon-export-1-{now}"));
        let unrelated = folder.join("mymod");
        for directory in [&stale, &ours, &running, &unrelated] {
            fs::create_dir_all(directory).unwrap();
        }
        fs::write(stale.join("mymod_P.pak"), b"").unwrap();
        sweep_stale_staging(&folder);
        assert!(!stale.exists(), "a crashed run's triplet would be mounted by the game");
        assert!(running.exists(), "a second Baboon's write in progress is not ours to delete");
        assert!(ours.exists() && unrelated.exists());
        let _ = fs::remove_dir_all(&folder);
    }

    /// The invariant the whole lease exists for, stated against the OS.
    ///
    /// Needs no game files: `OverrideContainerWriter` produces a valid
    /// `.utoc`/`.ucas`/`.pak` triplet from nothing. Windows-only because it is
    /// a Windows rule — a file with a mapped section refuses to be truncated
    /// (`ERROR_USER_MAPPED_FILE`, os error 1224), which is exactly what an
    /// export over an installed mod does, and what every other platform
    /// permits. There is no portable way to observe it.
    #[cfg(windows)]
    #[test]
    fn a_mapped_partition_refuses_truncation_until_it_is_released() {
        let (scratch, utoc) = scratch_container("lease-mapping", "leased_P.utoc");

        let mut archive = blam_tags::iostore::IoStoreArchive::open(&utoc).expect("open");
        assert!(archive.is_partition_mapped());
        let ucas = utoc.with_extension("ucas");
        let truncate = || {
            std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&ucas)
        };
        assert!(
            truncate().is_err(),
            "a mapped .ucas cannot be replaced — this is os error 1224, the whole reason the \
             lease exists"
        );

        archive.release_partition();

        assert!(!archive.is_partition_mapped());
        assert!(
            truncate().is_ok(),
            "once the mapping is released the file can be replaced"
        );
        drop(archive);
        let _ = fs::remove_dir_all(&scratch);
    }

    /// The other half of the mapping story, and the one every in-place write
    /// actually depends on.
    ///
    /// `AppendInPlace` leaves every Chimp `World` mounted and its `.ucas`
    /// mapped, then appends to that file and renames a new `.utoc` over the old
    /// one. Truncation is refused under a mapping — the test above is that —
    /// but append and rename are different operations, and the whole lease
    /// design rests on them being permitted. Nothing pinned that.
    #[cfg(windows)]
    #[test]
    fn a_mapped_partition_still_allows_append_and_a_utoc_rename() {
        let (scratch, utoc) = scratch_container("lease-append", "leased_P.utoc");

        let archive = blam_tags::iostore::IoStoreArchive::open(&utoc).expect("open");
        assert!(archive.is_partition_mapped());
        let ucas = utoc.with_extension("ucas");
        let before = fs::metadata(&ucas).expect("ucas exists").len();

        // Appending while mapped: what `append_ucas_items` does.
        {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&ucas)
                .expect("a mapped .ucas opens for append");
            file.write_all(&[0xAB; 64])
                .expect("a mapped .ucas accepts appended bytes");
        }
        assert_eq!(
            fs::metadata(&ucas).expect("ucas exists").len(),
            before + 64,
            "the appended bytes landed"
        );

        // Renaming a fresh .utoc over the open one: what `atomic_replace_file`
        // does. The .utoc is read into an owned buffer at open and never held.
        let staged = scratch.join("staged.utoc");
        fs::copy(&utoc, &staged).expect("stage a replacement");
        fs::rename(&staged, &utoc).expect("a .utoc can be replaced while its .ucas is mapped");

        drop(archive);
        let _ = fs::remove_dir_all(&scratch);
    }

    /// A scratch folder holding one synthetic override container (one 2 KiB
    /// bulk chunk) written as `utoc_name`, and the container's `.utoc`.
    fn scratch_container(name: &str, utoc_name: &str) -> (PathBuf, PathBuf) {
        let scratch = crate::core::test_kits::unique_temp_path(name);
        fs::create_dir_all(&scratch).expect("scratch dir");
        let utoc = scratch.join(utoc_name);
        let mut writer = blam_tags::iostore::container::writer::OverrideContainerWriter::new();
        let mut id = [0u8; 12];
        id[..8].copy_from_slice(&0x0bad_f00d_dead_beefu64.to_le_bytes());
        id[11] = blam_tags::iostore::CHUNK_TYPE_BULK_DATA;
        writer.add_chunk(blam_tags::iostore::FIoChunkId(id), vec![7u8; 2048]);
        writer.write(&utoc).expect("write a scratch container");
        (scratch, utoc)
    }

    /// [`scratch_container`] as `held_P.utoc`, for mounting.
    fn synthetic_container(name: &str) -> (PathBuf, PathBuf) {
        scratch_container(name, "held_P.utoc")
    }

    /// Mount `utoc` into the active workspace the way the loader mounts it;
    /// the container carries no tags, so the set is assembled here rather
    /// than discovered.
    fn install_container(app: &mut Baboon, scratch: &Path, utoc: &Path) {
        let archive = blam_tags::iostore::IoStoreArchive::open(utoc).expect("open");
        app.install_loaded_source(crate::core::source::LoadedSourceData {
            label: "Paks".to_owned(),
            game: Some(GameId::CampaignEvolved),
            complete_scan: false,
            ..crate::core::source::LoadedSourceData::for_test(
                TagSource::IoStoreContainerSet {
                    root: scratch.to_path_buf(),
                    containers: vec![crate::core::source::MountedContainer {
                        utoc_path: utoc.to_path_buf(),
                        chunk_label: crate::core::source::container_chunk_label(utoc),
                        is_mod: true,
                        archive: std::sync::Arc::new(archive),
                    }],
                    index: Default::default(),
                    packages: Default::default(),
                    shipped: Default::default(),
                },
                Vec::new(),
            )
        });
    }

    /// Save's in-place overwrite serializes the document on its worker. A
    /// tag that cannot serialize is still refused before the lease and the
    /// "Saving into" status, as when it was serialized on the UI thread; one
    /// that can goes to the worker, which lets go of the lease whatever the
    /// write did (the synthetic container holds no such tag, so it fails and
    /// the tag stays modified).
    #[test]
    fn an_in_place_overwrite_serializes_on_its_worker() {
        use crate::app::loose_fixture::pump_until;
        let (scratch, utoc) = synthetic_container("baboon-in-place-worker");
        let mut app = Baboon::for_test();
        install_container(&mut app, &scratch, &utoc);
        let entry = TagEntry {
            key: "tag".to_owned(),
            display_path: "objects\\tag.camera_track".to_owned(),
            group_tag: 0,
            group_name: Some("camera_track".into()),
            location: TagEntryLocation::Container {
                container: 0,
                rel_path: "Tags/objects/tag-camera_track.ubulk".to_owned(),
            },
        };
        let source = app.model.kits[0].source.as_mut().unwrap();
        source.entries = vec![entry.clone()].into();
        source.all_entries = vec![entry].into();
        let tag = TagFile::new(crate::app::test_definition_path("halo4_mcc/camera_track.json")).unwrap();
        app.model.kits[0].parsed_tags.insert("tag".to_owned(), TagDocument::modified(tag));
        let ctx = egui::Context::default();

        let set_endian = |app: &mut Baboon, endian| {
            let _ = app.model.kits[0].parsed_tags.get_mut("tag").unwrap().test_edit(|tag| tag.endian = endian);
        };
        set_endian(&mut app, blam_tags::Endian::Be);
        app.begin_overwrite_current_tag_in_place("tag", &ctx);
        assert!(app.model.status.text().starts_with("Failed to serialize tag"), "{}", app.model.status);
        assert!(app.mods.in_place_saves_running.is_empty(), "nothing was started");

        set_endian(&mut app, blam_tags::Endian::Le);
        app.begin_overwrite_current_tag_in_place("tag", &ctx);
        assert!(app.model.status.text().starts_with("Saving into"), "{}", app.model.status);
        pump_until(&mut app, "the overwrite", |app| app.mods.in_place_saves_running.is_empty());
        assert!(app.model.status.text().starts_with("Overwrite failed"), "{}", app.model.status);
        assert!(app.model.kits[0].parsed_tags["tag"].dirty.is_set());
        let again = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("the worker let go of its lease");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
        let _ = fs::remove_dir_all(&scratch);
    }

    fn mounted_archive(app: &Baboon, kit: usize) -> std::sync::Arc<blam_tags::iostore::IoStoreArchive> {
        match &app.model.kits[kit].source.as_ref().unwrap().source {
            TagSource::IoStoreContainerSet { containers, .. } => std::sync::Arc::clone(&containers[0].archive),
            _ => panic!("not a container set"),
        }
    }

    /// A committed append replaced the `.utoc` every workspace on the install
    /// parsed, so each mount of it is reopened, not just the writer's.
    #[test]
    fn a_committed_append_reopens_the_container_in_every_workspace() {
        let (scratch, utoc) = synthetic_container("baboon-lease-append-reopen");
        let mut app = Baboon::for_test();
        install_container(&mut app, &scratch, &utoc);
        app.add_kit();
        install_container(&mut app, &scratch, &utoc);
        let before = [mounted_archive(&app, 0), mounted_archive(&app, 1)];
        let lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("lease");
        let report = app.release_in_place_lease(lease, ContainerWriteOutcome::Committed);
        assert!(report.reopen_failures.is_empty(), "{:?}", report.reopen_failures);
        for (kit, old) in before.iter().enumerate() {
            assert!(
                !std::sync::Arc::ptr_eq(old, &mounted_archive(&app, kit)),
                "workspace {kit} still serves the archive from before the write"
            );
        }
        drop(before);
        drop(app);
        let _ = fs::remove_dir_all(&scratch);
    }

    /// An append leaves every tag but the one it rewrote as it was. A document
    /// open on another stays, its history with it, and stands for the
    /// package's new version; the rewritten tag's is read again.
    #[test]
    fn an_append_reads_only_the_rewritten_tag_again() {
        let (scratch, utoc) = synthetic_container("baboon-lease-append-documents");
        let mut app = Baboon::for_test();
        install_container(&mut app, &scratch, &utoc);
        let rel_path = |name: &str| format!("Tags/objects/{name}-camera_track.ubulk");
        let entry = |name: &str| TagEntry {
            key: name.to_owned(),
            display_path: format!("objects\\{name}.camera_track"),
            group_tag: u32::from_be_bytes(*b"trak"),
            group_name: Some("camera_track".into()),
            location: TagEntryLocation::Container { container: 0, rel_path: rel_path(name) },
        };
        app.model.kits[0].source.as_mut().unwrap().entries = vec![entry("kept"), entry("rewritten")].into();
        let before = TagVersion::Packed(MountId::of(&utoc, mounted_archive(&app, 0).stamp()));
        for name in ["kept", "rewritten"] {
            let tag = TagFile::new(crate::app::test_definition_path("halo4_mcc/camera_track.json")).unwrap();
            let mut document = TagDocument::clean(tag);
            document.restamp_stored(before.clone());
            app.model.kits[0].parsed_tags.insert(name.to_owned(), document);
        }

        let mut lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("lease");
        // Stands for the write: the file is another one by its time.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options().write(true).open(&utoc).unwrap().set_modified(later).unwrap();
        lease.note_rewritten_tag(&rel_path("rewritten"), None);
        let report = app.release_in_place_lease(lease, ContainerWriteOutcome::Committed);
        assert!(report.reopen_failures.is_empty(), "{:?}", report.reopen_failures);

        let kit = &app.model.kits[0];
        assert!(matches!(kit.parsed_tags["kept"].stored(), TagVersion::Packed(_)));
        assert!(kit.parsed_tags["kept"].matches_file());
        assert_eq!(kit.loading_tags.iter().collect::<Vec<_>>(), ["rewritten"]);
        drop(app);
        let _ = fs::remove_dir_all(&scratch);
    }

    /// A Chimp mount still loading when an append commits may have read the
    /// old TOCs, so it is queued to start again, as a ready one is.
    #[test]
    fn a_chimp_mount_loading_through_an_append_is_queued_to_remount() {
        let (scratch, utoc) = synthetic_container("baboon-lease-append-chimp");
        let mut app = Baboon::for_test();
        install_container(&mut app, &scratch, &utoc);
        app.model.kits[0].chimp.mount = ChimpMount::Loading;
        let lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
            .expect("lease");
        let _ = app.release_in_place_lease(lease, ContainerWriteOutcome::Committed);
        assert_eq!(app.mods.pending_chimp_remounts, [app.model.kits[0].id]);
        drop(app);
        let _ = fs::remove_dir_all(&scratch);
    }

    /// Releasing a mounted container's mapping works only while the mount
    /// holds the only reference to its archive. A clone held anywhere else (a
    /// job that snapshots the source) keeps the `.ucas` mapped whatever the
    /// mount does, so the unmap refuses and says what holds it: a running
    /// job it can see by name, otherwise a count. Synthetic container; runs
    /// on every OS (only Windows refuses the write itself, see above).
    #[test]
    fn a_second_holder_of_a_mounted_archive_refuses_the_unmap() {
        let (scratch, utoc) = synthetic_container("baboon-lease-holder");
        let mut app = Baboon::for_test();
        install_container(&mut app, &scratch, &utoc);
        let archive = |app: &Baboon| match &app.model.kits[0].source.as_ref().unwrap().source {
            TagSource::IoStoreContainerSet { containers, .. } => {
                std::sync::Arc::clone(&containers[0].archive)
            }
            _ => panic!("not a container set"),
        };
        let unmap = |app: &mut Baboon| {
            let mut lease = app
                .acquire_container_write_lease(&utoc, ContainerWriteMode::Replace)
                .expect("lease");
            let result = app.unmap_leased_containers(&mut lease);
            let mapped_meanwhile = archive(app).is_partition_mapped();
            let _ = app.release_container_write_lease_inner(lease, ContainerWriteOutcome::Unchanged);
            (result, mapped_meanwhile)
        };

        // A clone held while a job that snapshots the source is running.
        let held = archive(&app);
        app.poke.poke_direct_running = true;
        let (result, mapped) = unmap(&mut app);
        let failure = result.expect_err("a held archive cannot be released");
        assert_eq!(failure.phase, LeasePhase::Unmap);
        assert!(
            matches!(
                failure.holders.as_slice(),
                [ContainerHolder::Job {
                    job: "a runtime poke",
                    ..
                }]
            ),
            "{failure}"
        );
        assert_eq!(failure.unattributed, 0);
        assert!(mapped, "nothing was released");

        // The same clone with no job to name: counted, not guessed at.
        app.poke.poke_direct_running = false;
        let (result, _) = unmap(&mut app);
        let failure = result.expect_err("still held");
        assert!(failure.holders.is_empty(), "{failure}");
        assert_eq!(failure.unattributed, 1);

        // The only holder is the mount: released, then reopened by the lease.
        drop(held);
        let (result, mapped) = unmap(&mut app);
        assert!(result.is_ok());
        assert!(!mapped, "released while the lease held it");
        assert!(archive(&app).is_partition_mapped(), "reopened on release");
        drop(app);
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_triplet_is_the_three_files_the_engine_loads() {
        let files = container_triplet(Path::new("D:/Game/Paks/~mods/mymod_P.utoc"));
        let names: Vec<String> = files
            .iter()
            .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["mymod_P.utoc", "mymod_P.ucas", "mymod_P.pak"]);
    }
}
