//! Deleting a tag: loose files to a recoverable trash folder, Campaign Evolved
//! copies out of the container that holds them.
//! It owns the delete workflow and its safety gates; container surgery belongs
//! to `blam-tags`, and browser presentation belongs to the browser modules.
//!
//! The two halves are deliberately asymmetric. A loose tag is a file, so
//! deleting it is a move — reversible by hand, and reversible on purpose. A
//! Campaign Evolved tag lives inside the game's own pak, so deleting it rewrites
//! a shipped file; that is restricted to copies Baboon itself made, and it is
//! Baboon's own records — the duplicate ledger and the backups it leaves beside
//! a container — that say which those are. The container cannot say: a copy in a
//! pak is indistinguishable from a tag the game shipped.

use std::fmt::Write as _;
use super::*;
use crate::app::mods::container_write::remake_reader;
use crate::core::created_tags::CreatedTagOrigin;
use crate::core::source::store;
use blam_tags::{ChangeCause, ChangedParts, TagChange, TagVersion};

use super::duplicate::backup_paths_text;
use crate::core::created_tags::create_duplicate_backup;

/// Drop every per-kit trace of a tag that no longer exists.
///
/// That entries went is said last, and is what makes the change visible: the
/// browser's memoised filter would keep listing a tag that is gone without it.
fn forget_tag_in_kit(mut both: KitMut, key: &str) {
    both.drop_document(key);
    let kit = both.kit;
    if kit.selected_key.as_deref() == Some(key) {
        kit.selected_key = None;
    }
    let folder_seeds = kit.folder_seeds();
    if let Some(source) = kit.source.as_mut() {
        source.remove_entry(key, &folder_seeds);
    }
    kit.forget_tag_row(key);
    // Keywords are a sidecar keyed by tag key, so they outlive the tag unless
    // they are dropped here.
    kit.keywords.forget_tag(key);
    kit.keywords.save_if_dirty();
    kit.entries_changed();
}

/// Move a deleted tag out of the way, without ever destroying what is already
/// at the destination.
fn move_to_trash(path: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        return Err(format!(
            "{} already exists; move it before deleting this tag again",
            destination.display()
        ));
    }
    // Rename first: on the same volume it is atomic and never touches the
    // bytes. A kit on a different drive from the storage root needs the copy,
    // and only once that has succeeded may the original go.
    let rename_error = match fs::rename(path, destination) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    fs::copy(path, destination).map_err(|error| {
        // A copy that failed partway leaves a partial file, which the next
        // attempt would refuse as "already exists".
        let _ = fs::remove_file(destination);
        format!(
            "Could not move {} to {}: {rename_error}; copying it failed too: {error}",
            path.display(),
            destination.display()
        )
    })?;
    fs::remove_file(path).map_err(|error| {
        let _ = fs::remove_file(destination);
        format!("Could not remove {}: {error}", path.display())
    })
}


/// What a container delete needs to know about one tag: where its chunks live,
/// and the evidence that Baboon is the one that put them there.
#[derive(Clone, Debug)]
pub(in crate::app) struct ContainerDeleteTarget {
    pub(in crate::app) package_path: String,
    pub(in crate::app) uasset_path: String,
    pub(in crate::app) ubulk_path: String,
    pub(in crate::app) minimum_appended_index: Option<u32>,
}

/// What Baboon's files beside one mounted container say about it, read once
/// per container because it reads the disk.
#[derive(Clone, Debug)]
pub(in crate::app) struct ContainerProvenance {
    /// The chunk index above which the container's contents were appended by
    /// Baboon, from its backups.
    pub(in crate::app) threshold: Option<u32>,
    /// Lowercased container paths of the shipped tags renamed in place inside
    /// it, or why that list could not be read.
    pub(in crate::app) renamed_shipped: Result<HashSet<String>, String>,
}

/// [`ContainerProvenance`] for each mounted container. The `Paks` folder they
/// share is listed once, not once per container.
pub(in crate::app) fn container_appended_thresholds(
    containers: &[crate::core::source::MountedContainer],
) -> Vec<ContainerProvenance> {
    let utocs: Vec<&Path> = containers
        .iter()
        .map(|container| container.utoc_path.as_path())
        .collect();
    crate::core::created_tags::container_original_entry_counts(&utocs)
        .into_iter()
        .zip(&utocs)
        .map(|(threshold, utoc)| ContainerProvenance {
            threshold,
            renamed_shipped: crate::core::created_tags::renamed_shipped_tags(utoc),
        })
        .collect()
}

/// The answer when the ledger has none: the renamed-shipped list beside the
/// container refuses first, and only then may the backup line authorise the
/// delete. `chunk_index` is asked only when the line is known.
fn provenance_delete_verdict(
    provenance: Option<&ContainerProvenance>,
    rel_path: &str,
    chunk_index: impl FnOnce() -> Result<u32, String>,
) -> Result<u32, String> {
    let provenance =
        provenance.ok_or("Baboon has no record of creating any tag in this container")?;
    // A shipped tag renamed in place sits past the line like a copy does; the
    // ledger row that tells them apart may be lost, but this list stays with
    // the container. An unreadable list could be hiding one, so it refuses.
    match &provenance.renamed_shipped {
        Ok(renamed) if renamed.contains(&rel_path.to_ascii_lowercase()) => {
            return Err(
                "This tag was renamed from one the game ships; deleting it would \
                 remove the game's own content"
                    .to_owned(),
            );
        }
        Ok(_) => {}
        Err(error) => {
            return Err(format!(
                "Baboon's list of renamed game tags for this container could not be read, \
                 so it cannot tell whether deleting this tag is safe: {error}"
            ));
        }
    }
    let threshold = provenance
        .threshold
        .ok_or("Baboon has no record of creating any tag in this container")?;
    let index = chunk_index()?;
    if index < threshold {
        return Err("Only tags duplicated by Baboon can be deleted".to_owned());
    }
    Ok(threshold)
}

/// What the ledger says about one container path: a target, a refusal, or
/// nothing recorded at all.
///
/// Split out of the mount because this is the decision that actually protects
/// the game's files, and it rests on nothing but Baboon's own record — which is
/// also what makes it answerable without a container mounted.
///
/// The refusal exists because provenance and authorship stopped being the same
/// question once a tag could be renamed in place. Both a copy Baboon made and a
/// shipped tag Baboon moved have chunks Baboon appended, so both sit past the
/// appended-chunk line; the line proves the *chunks* are Baboon's, and says
/// nothing about whether the *tag* is. Only this record can tell them apart, and
/// a renamed shipped tag has no other copy to lose.
fn ledger_delete_verdict(
    ledger: &CreatedTagLedger,
    utoc_path: &Path,
    rel_path: &str,
) -> Option<Result<ContainerDeleteTarget, String>> {
    let record = ledger.find(utoc_path, rel_path)?;
    match &record.origin {
        CreatedTagOrigin::Authored => {}
        CreatedTagOrigin::RenamedFromShipped => {
            return Some(Err(
                "This tag was renamed from one the game ships; deleting it would \
                             remove the game's own content"
                    .to_owned(),
            ));
        }
        // Only `Authored` is Baboon's to delete; an origin a newer build
        // wrote is refused rather than guessed at.
        CreatedTagOrigin::Unrecognized(origin) => {
            return Some(Err(format!(
                "A newer version of Baboon recorded this tag as \"{origin}\"; \
                 this version cannot tell whether deleting it is safe"
            )));
        }
    }
    Some(Ok(ContainerDeleteTarget {
        package_path: record.package_path.clone(),
        uasset_path: record.uasset_path.clone(),
        ubulk_path: record.ubulk_path.clone(),
        minimum_appended_index: Some(record.container_entry_count_before),
    }))
}

/// Resolve a container tag for deletion, or say why it cannot be.
///
/// Provenance comes from either of two independent records, both Baboon's own:
/// the duplicate ledger, or the immutable backup left beside the container
/// before it was first written to. The backup covers copies made before the
/// ledger existed and survives the ledger being lost or moved between machines;
/// the ledger covers containers whose backups have been cleaned up. Neither is
/// derived from the container itself, because a copy in a pak is
/// indistinguishable from a tag the game shipped.
pub(in crate::app) fn resolve_container_delete_target(
    containers: &[crate::core::source::MountedContainer],
    thresholds: &[ContainerProvenance],
    container: usize,
    rel_path: &str,
    ledger: &CreatedTagLedger,
) -> Result<ContainerDeleteTarget, String> {
    let target = containers
        .get(container)
        .ok_or("This tag's container is no longer mounted")?;
    // The ledger is consulted first, and is allowed to answer *both* ways,
    // precisely so the threshold below can never re-authorise what it refused.
    if let Some(verdict) = ledger_delete_verdict(ledger, &target.utoc_path, rel_path) {
        return verdict;
    }
    let threshold = provenance_delete_verdict(thresholds.get(container), rel_path, || {
        target
            .archive
            .chunk_index_for(rel_path)
            .map_err(|_| "This tag is no longer in its container".to_owned())
    })?;
    let uasset_path = rel_path
        .strip_suffix(".ubulk")
        .map(|stem| format!("{stem}.uasset"))
        .ok_or("This tag's container path is not a .ubulk")?;
    let package_path = super::container_rel_to_package_path(rel_path)
        .ok_or("This tag's container path has no package name")?;
    Ok(ContainerDeleteTarget {
        package_path,
        uasset_path,
        ubulk_path: rel_path.to_owned(),
        minimum_appended_index: Some(threshold),
    })
}

/// Whether an entry can be deleted at all, and why not when it cannot.
pub(in crate::app) fn delete_eligibility(
    entry: &TagEntry,
    containers: &[crate::core::source::MountedContainer],
    thresholds: &[ContainerProvenance],
    ledger: &CreatedTagLedger,
) -> Result<(), String> {
    match &entry.location {
        TagEntryLocation::LooseFile(path) => {
            if path.exists() {
                Ok(())
            } else {
                Err("This tag's file is no longer on disk".to_owned())
            }
        }
        TagEntryLocation::Container {
            container,
            rel_path,
        } => resolve_container_delete_target(containers, thresholds, *container, rel_path, ledger)
            .map(|_| ()),
        TagEntryLocation::NewContainer { .. } => {
            Err("Discard this unsaved tag instead of deleting it".to_owned())
        }
        TagEntryLocation::Monolithic { .. } => {
            Err("Monolithic cache tags are read-only".to_owned())
        }
    }
}

/// A file's size and modified time, `None` when nothing is there; `Err` when
/// that cannot be told (no modified time, or an error other than missing).
type FileStamp = Option<(u64, std::time::SystemTime)>;

/// Each container's `.utoc` and the [`FileStamp`]s of the three files its
/// provenance is read from, in [`container_provenance_stamp`]'s order.
type ProvenanceStamp = Vec<(PathBuf, [FileStamp; 3])>;

fn file_stamp(path: &Path) -> Result<FileStamp, ()> {
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.modified().map(|time| Some((metadata.len(), time))).map_err(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// What [`container_appended_thresholds`] reads, as it stands on disk, per
/// container: its `.utoc` (whose chunk ids a backup is checked against), the
/// folder its backups sit in (adding or removing one moves the folder's time;
/// a backup itself is never rewritten) and its renamed-shipped list. `None`
/// when any of it cannot be stamped, which reads everything afresh.
fn container_provenance_stamp<'a>(
    utocs: impl IntoIterator<Item = &'a Path>,
) -> Option<ProvenanceStamp> {
    utocs
        .into_iter()
        .map(|utoc| {
            let folder = match utoc.parent() {
                Some(folder) => file_stamp(folder).ok()?,
                None => None,
            };
            let renamed = match crate::core::created_tags::renamed_shipped_list_path(utoc) {
                Some(list) => file_stamp(&list).ok()?,
                None => None,
            };
            Some((utoc.to_path_buf(), [file_stamp(utoc).ok()?, folder, renamed]))
        })
        .collect()
}

/// A workspace's [`ContainerProvenance`], kept for the browser's deletable
/// set with the disk stamp it was read at. The set is resolved again on every
/// generation bump, and listing the `Paks` folder and reading each backup's
/// chunk ids each time was most of that; a stat per file now tells whether
/// anything they read has moved. Deleting reads the provenance afresh.
#[derive(Default)]
pub(in crate::app) struct ProvenanceCache {
    read: Option<(ProvenanceStamp, Vec<ContainerProvenance>)>,
}

impl ProvenanceCache {
    /// The provenance of `containers`, read again only when a file it comes
    /// from has moved since the last read.
    fn provenance(&mut self, containers: &[crate::core::source::MountedContainer]) -> Vec<ContainerProvenance> {
        // Stamped before reading: a change between the two leaves a stamp
        // older than what was read, so the next call reads again.
        let stamp = container_provenance_stamp(containers.iter().map(|container| container.utoc_path.as_path()));
        if let (Some(stamp), Some((cached, provenance))) = (&stamp, &self.read)
            && stamp == cached
        {
            return provenance.clone();
        }
        let provenance = container_appended_thresholds(containers);
        self.read = stamp.map(|stamp| (stamp, provenance.clone()));
        provenance
    }
}

/// Browser keys for every tag in `source` that may be deleted.
pub(in crate::app) fn deletable_container_keys(
    source: &LoadedSourceData,
    ledger: &CreatedTagLedger,
    cache: &mut ProvenanceCache,
) -> HashSet<String> {
    let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
        return HashSet::new();
    };
    let thresholds = cache.provenance(containers);
    // Nothing to authorise a delete: no ledger row and no backup line. (A
    // renamed-shipped list only ever refuses, so it cannot add a key.)
    if thresholds.iter().all(|provenance| provenance.threshold.is_none()) && ledger.is_empty() {
        return HashSet::new();
    }
    source
        .entries
        .iter()
        .filter(|entry| {
            matches!(&entry.location, TagEntryLocation::Container { container, rel_path }
                if resolve_container_delete_target(
                    containers,
                    &thresholds,
                    *container,
                    rel_path,
                    ledger,
                )
                .is_ok())
        })
        .map(|entry| entry.key.clone())
        .collect()
}

struct ContainerDeleteWorkerInput {
    root: PathBuf,
    containers: Vec<crate::core::source::MountedContainer>,
    target_container: usize,
    key: String,
    display_path: String,
    group_tag: u32,
    target: ContainerDeleteTarget,
    target_label: String,
    is_mod: bool,
}

impl Baboon {
    /// Bring a workspace's deletable set up to date, if anything has changed
    /// since it was last resolved.
    pub(in crate::app) fn refresh_deletable_keys(&mut self, kit_index: usize) {
        let generation = self.model.kits[kit_index].generation;
        if self.views[self.model.kits[kit_index].id].browser.deletable_keys_generation == Some(generation) {
            return;
        }
        let browser = &mut self.views[self.model.kits[kit_index].id].browser;
        let keys = self.model.kits[kit_index]
            .source
            .as_ref()
            .map(|source| {
                deletable_container_keys(source, &self.tag_ops.created_tags, &mut browser.deletable_provenance)
            })
            .unwrap_or_default();
        browser.deletable_keys = Arc::new(keys);
        browser.deletable_keys_generation = Some(generation);
    }

    /// Open the delete confirmation for `key`, resolving everything the dialog
    /// needs to describe exactly what will happen.
    pub(in crate::app) fn open_delete_tag(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return;
        };
        let kit = self.model.active_kit_id();
        if self.tag_ops.container_write_running(kit) {
            self.model.warning("A Campaign Evolved write is already running for this workspace");
            return;
        }
        let containers = self.model.mounted_containers().unwrap_or_default();
        let thresholds = container_appended_thresholds(&containers);
        if let Err(error) = delete_eligibility(&entry, &containers, &thresholds, &self.tag_ops.created_tags)
        {
            self.model.error(error);
            return;
        }
        let (referrers, referrers_unavailable) = match self.model.references_to_entry(&entry) {
            Some(list) => (
                list.into_iter().map(|entry| entry.display_path).collect(),
                false,
            ),
            None => (Vec::new(), true),
        };
        let has_unsaved_edits = self.model.kits[self.model.active]
            .parsed_tags
            .get(key)
            .is_some_and(|document| document.dirty.is_set());
        let kind = match &entry.location {
            TagEntryLocation::Container { container, .. } => {
                let target = containers.get(*container);
                DeleteKind::Container {
                    target_label: target
                        .map(|target| {
                            format!(
                                "{} {} ({})",
                                if target.is_mod {
                                    "mounted mod"
                                } else {
                                    "shipped pak"
                                },
                                target.chunk_label,
                                target.utoc_path.display()
                            )
                        })
                        .unwrap_or_else(|| "an unmounted container".to_owned()),
                }
            }
            _ => DeleteKind::Loose,
        };
        self.dialogs.open(DeleteConfirm {
            scripts: None,
            kit,
            key: key.to_owned(),
            display_path: entry.display_path,
            kind,
            referrers,
            referrers_unavailable,
            has_unsaved_edits,
        });
    }

    /// Apply the confirmed deletion. Loose tags are moved on the spot; container
    /// tags go to a worker, because rewriting a pak's TOC is not a UI-thread job.
    pub(in crate::app) fn begin_delete_tag(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.dialogs.close::<DeleteConfirm>() else {
            return;
        };
        if !self.focus_navigation_kit(confirm.kit) {
            self.model.warning("The workspace this delete came from is closed");
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        // Re-resolved after the dialog, not carried through it: a modeless
        // confirmation outlives the frame that opened it, and the source can
        // have moved on underneath.
        let Some(entry) = self.model.entry_for_key(&confirm.key).cloned() else {
            self.model.warning("Tag is no longer in the source");
            return;
        };
        let containers = self.model.mounted_containers().unwrap_or_default();
        let thresholds = container_appended_thresholds(&containers);
        if let Err(error) = delete_eligibility(&entry, &containers, &thresholds, &self.tag_ops.created_tags)
        {
            self.model.error(error);
            return;
        }
        match &entry.location {
            TagEntryLocation::LooseFile(path) => {
                let path = path.clone();
                match self.delete_loose_tag(&entry, &path) {
                    Ok(destination) => {
                        // A new file operation: the last import can no longer
                        // be undone. Only once the tag has moved; every refusal
                        // comes before any file does, and leaves the undo valid.
                        self.forget_import_undo();
                        self.model.info(format!(
                            "Deleted {} — moved to {}",
                            entry.display_path,
                            destination.display()
                        ));
                    }
                    Err(error) => self.model.error(error),
                }
            }
            TagEntryLocation::Container { .. }
                if self.tag_ops.container_write_running(self.model.active_kit_id()) =>
            {
                // Checked again here, not only when the window opened: the
                // confirmation is modeless, and another write can have started
                // in this workspace since.
                self.model.warning("A Campaign Evolved write is already running for this workspace");
            }
            TagEntryLocation::Container {
                container,
                rel_path,
            } => self.start_container_delete(&entry, *container, &rel_path.clone(), ctx),
            _ => self.model.error("This tag cannot be deleted"),
        }
    }

    fn delete_loose_tag(&mut self, entry: &TagEntry, path: &Path) -> Result<PathBuf, String> {
        let (base, origin) = self.prepare_loose_recovery_target(self.model.active)?;
        let physical_path = path.canonicalize().map_err(|e| e.to_string())?;
        let physical_root = origin.tags_root.canonicalize().map_err(|e| e.to_string())?;
        let relative = physical_path.strip_prefix(&physical_root)
            .map_err(|_| "This tag is outside its source folder")?.to_path_buf();
        let destination = crate::core::recovery::prepare_batch(&base, &origin, &relative, "delete tag", crate::core::recovery::now_secs())?;
        let moved = destination
            .parent()
            .map_or(Ok(()), |parent| {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("Could not create {}: {error}", parent.display()))
            })
            .and_then(|()| move_to_trash(path, &destination));
        if let Err(error) = moved {
            discard_unused_recovery_batch(&destination, &relative);
            return Err(error);
        }
        self.forget_deleted_tag(self.model.active, &entry.key);
        Ok(destination)
    }

    fn start_container_delete(
        &mut self,
        entry: &TagEntry,
        target_container: usize,
        rel_path: &str,
        ctx: &egui::Context,
    ) {
        let kit = self.model.active_kit_id();
        let (root, containers, target_label, is_mod) = {
            let Some(source) = self.model.source() else {
                self.model.warning("No source is loaded");
                return;
            };
            let TagSource::IoStoreContainerSet {
                root, containers, ..
            } = &source.source
            else {
                self.model.warning("Source is not a Campaign Evolved container source");
                return;
            };
            let Some(target) = containers.get(target_container) else {
                self.model.warning("Container provenance is stale");
                return;
            };
            (
                root.clone(),
                containers.clone(),
                target.chunk_label.clone(),
                target.is_mod,
            )
        };
        let thresholds = container_appended_thresholds(&containers);
        let target = match resolve_container_delete_target(
            &containers,
            &thresholds,
            target_container,
            rel_path,
            &self.tag_ops.created_tags,
        ) {
            Ok(target) => target,
            Err(error) => {
                self.model.error(error);
                return;
            }
        };
        // The lease Duplicate and Rename take, which Delete never did: it
        // refuses a second write to this container while this one runs, from
        // this workspace or another on the same install.
        let Some(target_utoc) = containers
            .get(target_container)
            .map(|container| container.utoc_path.clone())
        else {
            self.model.warning("Container provenance is stale");
            return;
        };
        let lease = match self
            .acquire_container_write_lease(&target_utoc, ContainerWriteMode::AppendInPlace)
        {
            Ok(lease) => lease,
            Err(failure) => {
                self.model.error(failure.to_string());
                return;
            }
        };
        let lease_id = self.park_container_write_lease(lease);
        self.tag_ops.container_delete_running.insert(kit);
        self.model.info(format!("Deleting {} from {target_label}…", entry.display_path));
        let input = ContainerDeleteWorkerInput {
            root,
            containers,
            target_container,
            key: entry.key.clone(),
            display_path: entry.display_path.clone(),
            group_tag: entry.group_tag,
            target,
            target_label,
            is_mod,
        };
        let stamp = KitStamp {
            kit,
            generation: self.model.kits[self.model.active].generation,
        };
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::ContainerDeleteFinished {
                stamp,
                lease: lease_id,
                result: run_container_delete(input),
            },
            // A crash cannot say how far it got: released as committed, see
            // the duplicate's.
            move |error| WorkerMessage::ContainerDeleteFinished {
                stamp,
                lease: lease_id,
                result: Err(InPlaceWriteFailure::after_write(error)),
            },
        );
    }

    pub(in crate::app) fn handle_container_delete_finished(
        &mut self,
        stamp: KitStamp,
        lease: ContainerLeaseId,
        result: Result<ContainerDeleteResult, InPlaceWriteFailure>,
        ctx: &egui::Context,
    ) {
        // A failure after the write landed is still a committed write: see
        // `InPlaceWriteFailure`.
        if let Some(lease) = self.take_container_write_lease(lease) {
            let outcome = InPlaceWriteFailure::outcome(result.as_ref().err());
            // Released with the context, as Duplicate and Rename are, so the
            // Unreal workspaces a committed write idled remount now rather
            // than on the next frame's lease sweep.
            self.release_container_write_lease(lease, outcome, ctx);
        }
        let kit_index = self.model.kit_index(stamp.kit);
        self.tag_ops.container_delete_running.remove(&stamp.kit);
        let result = match result {
            Ok(result) => result,
            Err(failure) => {
                // The tag is out of the container even though this workspace
                // could not reopen it: its ledger row and browser entry go,
                // or they would keep offering a tag that is not there.
                let mut ledger_error = None;
                if let Some(retired) = &failure.retired {
                    self.tag_ops.created_tags.forget(&retired.target_utoc, &retired.ubulk_path);
                    ledger_error = self.tag_ops.created_tags.save().err();
                    if let Some(kit_index) = kit_index {
                        self.forget_deleted_tag(kit_index, &retired.key);
                    }
                }
                let (title, message) = if failure.landed {
                    ("Deleted — reload the source", format!("{}\n\nReload the source.", failure.message))
                } else {
                    ("Delete failed", failure.message.clone())
                };
                self.dialogs.open(OperationNotice {
                    title: title.to_owned(),
                    message,
                    failure_note: (!failure.landed).then_some(OperationNotice::CONTAINER_UNCHANGED),
                });
                self.model.error(failure.message);
                self.note_ledger_error(ledger_error.as_deref());
                return;
            }
        };
        // Recorded even if the workspace is gone: the bytes are out of the
        // container either way, and a ledger row pointing at a tag that no
        // longer exists would keep offering to delete it.
        self.tag_ops.created_tags
            .forget(&result.target_utoc, &result.ubulk_path);
        let ledger_error = self.tag_ops.created_tags.save().err();
        let Some(kit_index) = kit_index else {
            // Not done: the closed workspace's project file may still stash
            // an overlay for the tag, which its next load would bring back.
            return;
        };
        // Its overlay goes by identity, now, beside the ledger row: every
        // copy is stashed when made, and a stashed overlay for a tag that no
        // longer exists would resurrect it on the next project load. The
        // returns below leave before `forget_deleted_tag`, which also forgets
        // it but needs the entry it can no longer find there.
        let identity = crate::app::mods::campaign_project_identity(result.group_tag, &result.display_path);
        let had_overlay = self.model.kits[kit_index]
            .project
            .active
            .as_mut()
            .is_some_and(|project| project.overlays.remove(&identity).is_some());
        if had_overlay {
            self.refresh_open_mod_review(kit_index);
        }
        let Some(target_container) = super::duplicate::container_index_for_utoc(
            self.model.kits[kit_index].source.as_ref(),
            result.target_container,
            &result.target_utoc,
        ) else {
            self.model.warning(format!(
                "Deleted {} from {}, but this workspace no longer has that container mounted — \
                 reload the source. Backup: {}",
                result.display_path,
                result.target_label,
                backup_paths_text(&result.backup)
            ));
            return;
        };
        let mut result = result;
        result.target_container = target_container;
        {
            let Some(source) = self.model.kits[kit_index].source.as_mut() else {
                self.model.warning("Delete completed after its source was unloaded");
                return;
            };
            let TagSource::IoStoreContainerSet {
                containers,
                index,
                packages,
                shipped,
                ..
            } = &mut source.source
            else {
                self.model.warning("Delete completed against a non-container source");
                return;
            };
            let Some(target) = containers.get_mut(result.target_container) else {
                self.model.warning("Delete completed with stale container provenance");
                return;
            };
            target.archive = result.archive;
            // Mirrors the duplicate side so an add and a remove address the
            // same row of the index.
            if let Some(key) = super::duplicate::container_duplicate_index_key(
                result.group_tag,
                &result.ubulk_path,
            ) {
                Arc::make_mut(index).remove(&key);
            }
            Arc::make_mut(packages).remove(&result.package, result.target_container);
            if !result.is_mod {
                Arc::make_mut(shipped).remove(&result.ubulk_path);
            }
            remake_reader(source);
        }
        self.forget_deleted_tag(kit_index, &result.key);
        let mut message = format!(
            "{}\n\nRemoved from {}.\nThe UTOC changed; the retired bytes stay in the UCAS as \
             dead space and the sibling PAK did not change.\nBackup: {}",
            result.display_path,
            result.target_label,
            backup_paths_text(&result.backup)
        );
        // Said in the notice as well as the status line, which the notice
        // would otherwise cover with plain success.
        if let Some(error) = &ledger_error {
            let _ = write!(
                message,
                "\n\nBaboon's record of its copies could not be updated ({error}); the file still \
                 lists this tag until it is saved again."
            );
        }
        self.dialogs.open(OperationNotice {
            title: "Tag deleted".to_owned(),
            message,
            failure_note: None,
        });
        self.model.set_status(match ledger_error {
            Some(error) => Status::error(format!(
                "Deleted {} from {} (UTOC changed; UCAS bytes retained), but the duplicate \
                 record could not be updated ({error}). Backup: {}",
                result.display_path,
                result.target_label,
                backup_paths_text(&result.backup)
            )),
            None => Status::info(format!(
                "Deleted {} from {} (UTOC changed; UCAS bytes retained). Backup: {}",
                result.display_path,
                result.target_label,
                backup_paths_text(&result.backup)
            )),
        });
    }

    /// Drop every trace of a tag that no longer exists, for either source kind,
    /// and say that it is gone: search hits, thumbnails and previews that
    /// showed it hear of it that way.
    ///
    /// Ordering matters: the pane closes first so the tab layout is repaired
    /// while the key is still meaningful, and the entry goes only after
    /// everything that is looked up through it.
    fn forget_deleted_tag(&mut self, kit_index: usize, key: &str) {
        let kit = &self.model.kits[kit_index];
        let gone = kit
            .source
            .as_ref()
            .zip(kit.entry_for_key(key))
            .map(|(source, entry)| (store::tag_key(&source.tags, entry), entry.location.clone()));
        // First, while the entry is still resolvable: a stashed overlay for a
        // tag that no longer exists would resurrect it on the next project load.
        // An open Export Mod review listed that overlay; it is rebuilt so what
        // is reviewed and what Export writes cannot disagree.
        if self.forget_campaign_overlay(kit_index, key) {
            self.refresh_open_mod_review(kit_index);
        }
        self.kit_and_view(kit_index).close_tag_pane(key);
        forget_tag_in_kit(self.kit_and_view(kit_index), key);
        // Favourites as well as recents: a favourited tag that was deleted
        // would stay listed, and open a file that is gone.
        self.refresh_favorite_entries_for(kit_index);
        // Navigation state names tags by key, and this key now names nothing.
        let browser = &mut self.views[self.model.kits[kit_index].id].browser;
        for view in browser.views_mut() {
            if view.reveal_target.as_ref().is_some_and(|reveal| reveal.key == key) {
                view.reveal_target = None;
            }
        }
        match gone {
            Some((_, TagEntryLocation::LooseFile(path))) => {
                self.files_written(kit_index, &[path], ChangeCause::Delete);
            }
            Some((
                tag,
                TagEntryLocation::Container { .. }
                | TagEntryLocation::NewContainer { .. }
                | TagEntryLocation::Monolithic { .. },
            )) => {
                let change = TagChange {
                    tag,
                    // Which version its readers have is theirs to know.
                    from: TagVersion::File(TagFileStamp::unknown()),
                    to: TagVersion::Missing,
                    parts: ChangedParts::Whole,
                    cause: ChangeCause::Delete,
                    settled: true,
                };
                self.queue_change(self.model.kits[kit_index].id, change, Some(Arc::from(key)));
            }
            None => {}
        }
    }
}

/// Remove the recovery batch `prepare_batch` reserved for `relative` (whose
/// files go to `destination`) when the move into it failed and left nothing
/// there. Otherwise its `recovery-info.json` would describe a deletion that
/// never happened. A batch holding any file is left alone: a partial copy
/// to another drive is the user's recovery copy.
pub(in crate::app) fn discard_unused_recovery_batch(destination: &Path, relative: &Path) {
    let mut batch = destination.to_path_buf();
    // `<batch>/files/<relative>`: back up past the relative path and `files`.
    for _ in 0..relative.components().count() + 1 {
        if !batch.pop() {
            return;
        }
    }
    let holds_files = walkdir::WalkDir::new(batch.join("files"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|item| !item.file_type().is_dir());
    if !holds_files {
        let _ = fs::remove_dir_all(&batch);
    }
}

fn run_container_delete(
    input: ContainerDeleteWorkerInput,
) -> Result<ContainerDeleteResult, InPlaceWriteFailure> {
    let target = input
        .containers
        .get(input.target_container)
        .ok_or_else(|| InPlaceWriteFailure::unwritten("Container provenance is stale"))?;
    let backup = create_duplicate_backup(&target.utoc_path).map_err(InPlaceWriteFailure::unwritten)?;
    let archive = target.archive.clone();
    let request = blam_tags::iostore::container::writer::InPlaceTagDeletion {
        package_path: &input.target.package_path,
        // The container records nothing about who wrote a chunk, so this is what
        // keeps the operation off the game's own tags: anything below the count
        // the container had before Baboon first appended to it is not ours.
        minimum_appended_index: input.target.minimum_appended_index,
        expected_uasset_path: Some(&input.target.uasset_path),
        expected_ubulk_path: Some(&input.target.ubulk_path),
    };
    if let Err(error) =
        blam_tags::iostore::container::writer::delete_tag_in_place_with(&archive, &target.utoc_path, &request)
    {
        return Err(InPlaceWriteFailure::unwritten(format!(
            "Delete from {} failed: {error}. The container was restored; backup kept at {}",
            input.target_label,
            backup_paths_text(&backup)
        )));
    }
    let reopened = crate::core::source::reopen_container_archive(
        &input.root,
        &input.containers,
        input.target_container,
    )
    .map_err(|error| InPlaceWriteFailure {
        retired: Some(RetiredTag {
            key: input.key.clone(),
            target_utoc: target.utoc_path.clone(),
            ubulk_path: input.target.ubulk_path.clone(),
        }),
        ..InPlaceWriteFailure::after_write(format!(
            "Delete rewrote {}, but reopening failed: {error}. Backup kept at {}",
            input.target_label,
            backup_paths_text(&backup)
        ))
    })?;
    Ok(ContainerDeleteResult {
        key: input.key,
        target_container: input.target_container,
        target_utoc: target.utoc_path.clone(),
        archive: Arc::new(reopened),
        display_path: input.display_path,
        group_tag: input.group_tag,
        package: input.target.package_path,
        ubulk_path: input.target.ubulk_path,
        target_label: input.target_label,
        is_mod: input.is_mod,
        backup,
    })
}

impl Model {
    pub(in crate::app) fn mounted_containers(&self) -> Option<Vec<crate::core::source::MountedContainer>> {
        match &self.source()?.source {
            TagSource::IoStoreContainerSet { containers, .. } => Some(containers.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::{KitMut, KitView};

    /// A batch whose move failed and left nothing is removed; one holding a
    /// file (a partial copy to another drive) is kept.
    #[test]
    fn an_unused_recovery_batch_is_removed_and_a_used_one_kept() {
        let base = crate::core::test_kits::unique_temp_dir("unused-recovery-batch");
        let relative = Path::new("objects").join("crate.model");
        let empty = base.join("100");
        fs::create_dir_all(empty.join("files").join("objects")).unwrap();
        fs::write(empty.join("recovery-info.json"), b"{}").unwrap();
        discard_unused_recovery_batch(&empty.join("files").join(&relative), &relative);
        assert!(!empty.exists(), "nothing was moved into it");

        let used = base.join("101");
        fs::create_dir_all(used.join("files").join("objects")).unwrap();
        fs::write(used.join("recovery-info.json"), b"{}").unwrap();
        fs::write(used.join("files").join(&relative), b"copied").unwrap();
        discard_unused_recovery_batch(&used.join("files").join(&relative), &relative);
        assert!(used.join("files").join(&relative).exists(), "a recovery copy is never removed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn single_file_recovery_preserves_the_physical_extension_and_original_parent() {
        let kit = crate::app::loose_fixture::LooseKit::new("single-file-recovery", "halo3_mcc");
        let original = kit.write_mcc("single", "model", |_| {});
        let raw = original.with_extension("hlmt");
        fs::rename(original, &raw).unwrap();
        let mut app = Baboon::for_test();
        let source = crate::core::source::load_single_file(raw.clone(), app.model.names()).unwrap();
        let entry = source.entries[0].clone();
        assert!(entry.display_path.ends_with(".model"));
        app.model.kits[0].source = Some(source);
        // Recovered inside the fixture rather than the user's own data folder.
        let recovery = crate::app::tag_ops::scope_recovery_to(&mut app, 0, &kit.base.clone());
        let destination = app.delete_loose_tag(&entry, &raw).unwrap();
        assert!(destination.starts_with(recovery.canonicalize().unwrap()));
        assert!(!raw.exists());
        assert_eq!(destination.file_name().unwrap(), "single.hlmt");
        let batch = destination.parent().unwrap().parent().unwrap();
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(batch.join("recovery-info.json")).unwrap()).unwrap();
        assert_eq!(info["origin"]["source"], "single_file");
        let _ = fs::remove_dir_all(&kit.base);
    }

    fn record_at(utoc: &str, ubulk: &str) -> CreatedTagRecord {
        CreatedTagRecord {
            utoc_path: PathBuf::from(utoc),
            chunk_label: "pakchunk240-WinGDK".to_owned(),
            package_path: "/Game/Tags/objects/copy-biped".to_owned(),
            package_id: 7,
            uasset_path: "Meteorite/Content/Tags/objects/copy-biped.uasset".to_owned(),
            ubulk_path: ubulk.to_owned(),
            display_path: "objects/copy.biped".to_owned(),
            group_tag: 0,
            source_display: "objects/original.biped".to_owned(),
            container_entry_count_before: 12,
            origin: CreatedTagOrigin::Authored,
            created_unix_secs: 1,
        }
    }

    fn ledger_with(utoc: &str, ubulk: &str) -> CreatedTagLedger {
        let mut ledger = CreatedTagLedger::default();
        ledger.record(record_at(utoc, ubulk));
        ledger
    }

    fn container_entry(container: usize, rel_path: &str) -> TagEntry {
        TagEntry {
            key: format!("ublock:pakchunk240-WinGDK:{rel_path}"),
            display_path: "objects/copy.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::Container {
                container,
                rel_path: rel_path.to_owned(),
            },
        }
    }

    /// The browser's provenance is read again when a backup appears beside a
    /// container, its renamed-shipped list is written, or the container
    /// itself changes, and not otherwise.
    #[test]
    fn the_provenance_stamp_moves_with_each_file_provenance_reads() {
        let dir = crate::core::test_kits::unique_temp_dir("provenance-stamp");
        let utoc = dir.join("pakchunk240-WinGDK.utoc");
        std::fs::write(&utoc, b"toc").unwrap();
        let stamp = || container_provenance_stamp([utoc.as_path()]).expect("stampable");
        let first = stamp();
        assert_eq!(stamp(), first, "nothing moved");

        // Directory times are coarse on some file systems: wait out a tick
        // so each change is one the stamp can see.
        let tick = || std::thread::sleep(std::time::Duration::from_millis(20));
        tick();
        std::fs::write(dir.join("pakchunk240-WinGDK.utoc.baboon-duplicate-backup-1"), b"backup").unwrap();
        let with_backup = stamp();
        assert_ne!(with_backup, first, "a backup was added to the folder");
        tick();
        let list = crate::core::created_tags::renamed_shipped_list_path(&utoc).unwrap();
        std::fs::write(&list, b"{}").unwrap();
        let with_list = stamp();
        assert_ne!(with_list, with_backup, "the renamed-shipped list was written");
        tick();
        std::fs::write(&utoc, b"toc grown").unwrap();
        assert_ne!(stamp(), with_list, "the container changed");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_recorded_container_copies_are_deletable() {
        let ubulk = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let ledger = ledger_with("C:/Game/Paks/pakchunk240-WinGDK.utoc", ubulk);
        let empty = CreatedTagLedger::default();

        // Without a live container list there is nothing to check a record
        // against, so nothing is deletable.
        assert!(delete_eligibility(&container_entry(0, ubulk), &[], &[], &ledger).is_err());
        assert!(delete_eligibility(&container_entry(0, ubulk), &[], &[], &empty).is_err());

        // Against the ledger itself: a recorded copy is Baboon's to delete,
        // and an unrecorded tag gets no answer to authorise anything.
        let utoc = Path::new("C:/Game/Paks/pakchunk240-WinGDK.utoc");
        let target = ledger_delete_verdict(&ledger, utoc, ubulk)
            .expect("the copy is recorded")
            .expect("and Baboon authored it");
        assert_eq!(target.ubulk_path, ubulk);
        assert!(ledger_delete_verdict(&empty, utoc, ubulk).is_none());
        assert!(
            ledger_delete_verdict(&ledger, utoc, "Meteorite/Content/Tags/objects/other.ubulk").is_none(),
            "another tag in the same container is not covered by this record"
        );
    }

    /// The hole this closes. A renamed tag's chunks are appended like any
    /// other, so the appended-chunk threshold reads them as Baboon's and would
    /// authorise the delete — of a tag the game shipped, which has no other
    /// copy. The ledger has to answer *no*, not merely fail to answer.
    #[test]
    fn a_renamed_shipped_tag_is_refused_even_though_its_chunks_were_appended() {
        let utoc = Path::new("C:/Game/Paks/pakchunk0-WinGDK.utoc");
        let ubulk = "Meteorite/Content/Tags/objects/renamed-biped.ubulk";
        let mut ledger = CreatedTagLedger::default();
        ledger.record_rename(
            "Meteorite/Content/Tags/objects/shipped-biped.ubulk",
            CreatedTagRecord {
                utoc_path: utoc.to_path_buf(),
                ubulk_path: ubulk.to_owned(),
                ..record_at(utoc.to_str().unwrap(), ubulk)
            },
        );

        let verdict = ledger_delete_verdict(&ledger, utoc, ubulk)
            .expect("the rename is recorded, so the ledger has an answer");
        let error = verdict.expect_err("and the answer is no");
        assert!(error.contains("the game ships"), "{error}");
    }

    fn provenance(threshold: u32, renamed: &[&str]) -> ContainerProvenance {
        ContainerProvenance {
            threshold: Some(threshold),
            renamed_shipped: Ok(renamed.iter().map(|path| path.to_ascii_lowercase()).collect()),
        }
    }

    /// The ledger row is gone (lost, or left on another machine), but the
    /// list beside the container still names the tag: past the line or not,
    /// it is the game's own and stays undeletable.
    #[test]
    fn a_renamed_shipped_tag_without_its_ledger_row_is_refused() {
        let ubulk = "Meteorite/Content/Tags/objects/renamed-biped.ubulk";
        let listed = provenance(12, &[ubulk]);
        let error = provenance_delete_verdict(Some(&listed), ubulk, || Ok(40))
            .expect_err("listed as renamed from the game");
        assert!(error.contains("the game ships"), "{error}");
        // Matched whatever the container's casing.
        assert!(provenance_delete_verdict(Some(&listed), &ubulk.to_ascii_uppercase(), || Ok(40)).is_err());
        // A list that cannot be read could be hiding it.
        let unreadable = ContainerProvenance {
            threshold: Some(12),
            renamed_shipped: Err("damaged".to_owned()),
        };
        assert!(provenance_delete_verdict(Some(&unreadable), ubulk, || Ok(40)).is_err());
    }

    /// The backup line still authorises a copy Baboon made with no row, when
    /// the list does not name it.
    #[test]
    fn a_copy_past_the_line_with_no_row_is_still_deletable() {
        let copy = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let other = provenance(12, &["Meteorite/Content/Tags/objects/renamed-biped.ubulk"]);
        assert_eq!(provenance_delete_verdict(Some(&other), copy, || Ok(40)), Ok(12));
        assert!(
            provenance_delete_verdict(Some(&other), copy, || Ok(3)).is_err(),
            "below the line is the game's"
        );
        assert!(provenance_delete_verdict(None, copy, || Ok(40)).is_err());
    }

    /// An origin a newer build wrote is not `Authored`, so it is not deletable.
    #[test]
    fn an_unrecognized_origin_is_refused() {
        let utoc = Path::new("C:/Game/Paks/pakchunk240-WinGDK.utoc");
        let ubulk = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let mut ledger = CreatedTagLedger::default();
        ledger.record(CreatedTagRecord {
            origin: CreatedTagOrigin::Unrecognized("ImportedFromMod".to_owned()),
            ..record_at(utoc.to_str().unwrap(), ubulk)
        });
        let verdict = ledger_delete_verdict(&ledger, utoc, ubulk).expect("recorded");
        let error = verdict.expect_err("not Baboon's to delete");
        assert!(error.contains("ImportedFromMod"), "{error}");
        // And the converse, so the check can disagree.
        let authored = ledger_with(utoc.to_str().unwrap(), ubulk);
        assert!(matches!(ledger_delete_verdict(&authored, utoc, ubulk), Some(Ok(_))));
    }

    /// The other half of the same call: a copy Baboon made stays deletable
    /// after being renamed, because the origin follows the tag rather than
    /// being re-derived from where its chunks now sit.
    #[test]
    fn a_renamed_copy_is_still_deletable() {
        let utoc = Path::new("C:/Game/Paks/pakchunk240-WinGDK.utoc");
        let old = "Meteorite/Content/Tags/objects/copy-biped.ubulk";
        let new = "Meteorite/Content/Tags/objects/moved-biped.ubulk";
        let mut ledger = ledger_with(utoc.to_str().unwrap(), old);
        ledger.record_rename(
            old,
            CreatedTagRecord {
                ubulk_path: new.to_owned(),
                ..record_at(utoc.to_str().unwrap(), new)
            },
        );

        assert!(
            ledger_delete_verdict(&ledger, utoc, old).is_none(),
            "nothing is at the old path any more"
        );
        let target = ledger_delete_verdict(&ledger, utoc, new)
            .expect("the copy is recorded at its new path")
            .expect("and it is still Baboon's to delete");
        assert_eq!(target.ubulk_path, new);
        assert_eq!(
            target.minimum_appended_index,
            Some(12),
            "the original provenance line is carried, not re-guessed"
        );
    }

    #[test]
    fn unsaved_and_read_only_entries_are_never_deletable() {
        let ledger = CreatedTagLedger::default();
        let new_container = TagEntry {
            key: "new:1".to_owned(),
            display_path: "objects/fresh.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::NewContainer {
                template: NewContainerTemplate::Donor {
                    container: 0,
                    rel_path: "Tags/template-biped.uasset".to_owned(),
                },
                package: "/Game/Tags/objects/fresh-biped".to_owned(),
                group_tag: 0,
            },
        };
        let monolithic = TagEntry {
            key: "cache:bipd:objects/cached".to_owned(),
            display_path: "objects/cached.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::Monolithic {
                name: "objects/cached".to_owned(),
                group_tag: 0,
            },
        };
        assert!(delete_eligibility(&new_container, &[], &[], &ledger).is_err());
        assert!(delete_eligibility(&monolithic, &[], &[], &ledger).is_err());
    }

    #[test]
    fn a_missing_loose_file_is_not_deletable() {
        let ledger = CreatedTagLedger::default();
        let entry = TagEntry {
            key: "file:missing".to_owned(),
            display_path: "objects/missing.biped".to_owned(),
            group_tag: 0,
            group_name: None,
            location: TagEntryLocation::LooseFile(PathBuf::from(
                "C:/definitely/not/here/missing.biped",
            )),
        };
        assert!(delete_eligibility(&entry, &[], &[], &ledger).is_err());
    }

    #[test]
    fn forgetting_a_tag_clears_its_kit_state_and_bumps_the_generation() {
        let mut kit = Kit::empty(KitId(7), TagNameIndex::default());
        let entry = container_entry(0, "Meteorite/Content/Tags/objects/copy-biped.ubulk");
        let key = entry.key.clone();
        let other = TagEntry {
            key: "keep".to_owned(),
            display_path: "objects/keep.biped".to_owned(),
            ..container_entry(0, "Meteorite/Content/Tags/objects/keep-biped.ubulk")
        };
        let entries = vec![entry, other.clone()];
        kit.source = Some(crate::app::tag_ops::container_test_source("C:/Game/Paks", entries));
        kit.selected_key = Some(key.clone());
        let generation_before = kit.generation;

        let mut view = KitView::for_test(&kit);
        forget_tag_in_kit(KitMut::new(&mut kit, &mut view), &key);

        let source = kit.source.as_ref().unwrap();
        assert_eq!(source.entries.len(), 1);
        assert_eq!(source.entries[0].key, other.key);
        assert!(!kit.parsed_tags.contains_key(&key));
        assert_eq!(kit.selected_key, None);
        assert_ne!(
            kit.generation, generation_before,
            "the browser filter only rebuilds on a new generation"
        );
        assert!(
            !source
                .tree
                .children
                .iter()
                .flat_map(|node| node.entries.iter())
                .any(|&index| source.entries.get(index).is_none()),
            "the rebuilt tree must not address entries that no longer exist"
        );
    }

    /// A move that can neither rename nor copy says why both failed and
    /// leaves nothing behind at the destination.
    #[test]
    fn a_failed_move_to_trash_reports_the_rename_error_and_leaves_no_file() {
        let root = crate::core::test_kits::unique_temp_dir("delete-trash-failure");
        let source = root.join("missing.biped");
        let destination = root.join("moved.biped");
        let error = move_to_trash(&source, &destination).unwrap_err();
        assert!(error.contains("copying it failed too"), "{error}");
        assert!(!destination.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn moving_a_deleted_tag_never_overwrites_what_is_already_there() {
        let root = crate::core::test_kits::unique_temp_dir("delete-trash");
        fs::create_dir_all(&root).unwrap();
        let source = root.join("tag.biped");
        let destination = root.join("moved.biped");
        fs::write(&source, b"tag bytes").unwrap();

        move_to_trash(&source, &destination).unwrap();
        assert!(!source.exists(), "the original is gone once it has moved");
        assert_eq!(fs::read(&destination).unwrap(), b"tag bytes");

        fs::write(&source, b"second tag").unwrap();
        assert!(move_to_trash(&source, &destination).is_err());
        assert_eq!(
            fs::read(&destination).unwrap(),
            b"tag bytes",
            "an occupied destination keeps its own bytes"
        );
        assert!(source.exists(), "a refused move leaves the tag in place");

        let _ = fs::remove_file(&source);
        let _ = fs::remove_file(&destination);
        let _ = fs::remove_dir(&root);
    }

    /// A container delete holds the write lease while it runs and gives it back
    /// when it finishes, failed or not, so the container can be written again.
    #[test]
    fn a_finished_container_delete_gives_its_lease_back() {
        let mut app = Baboon::for_test();
        let utoc = PathBuf::from("/game/Paks/pakchunk0-WinGDK.utoc");
        let lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace).expect("a free container leases");
        let lease_id = app.park_container_write_lease(lease);
        assert!(
            app.acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace)
                .is_err(),
            "leased while the delete runs"
        );

        let stamp = app.model.kit_stamp();
        app.handle_container_delete_finished(
            stamp,
            lease_id,
            Err(InPlaceWriteFailure::unwritten("disk full")),
            &egui::Context::default(),
        );

        let again = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace).expect("free again once it finished");
        app.release_in_place_lease(again, ContainerWriteOutcome::Unchanged);
    }

    /// A write that landed before a later step failed is released as
    /// committed, so the Unreal workspace remounts the rewritten TOC; only a
    /// failure before the write leaves the container unchanged.
    #[test]
    fn a_failure_after_the_write_landed_releases_the_lease_as_committed() {
        assert_eq!(InPlaceWriteFailure::outcome(None), ContainerWriteOutcome::Committed);
        let before = InPlaceWriteFailure::unwritten("no backup");
        assert_eq!(InPlaceWriteFailure::outcome(Some(&before)), ContainerWriteOutcome::Unchanged);
        let after = InPlaceWriteFailure::after_write("reopening failed");
        assert_eq!(InPlaceWriteFailure::outcome(Some(&after)), ContainerWriteOutcome::Committed);
    }

    /// A delete that landed and then failed to reopen says the tag was
    /// deleted and asks for a reload, not that the container is unchanged.
    #[test]
    fn a_delete_that_landed_then_failed_does_not_say_the_container_is_unchanged() {
        let mut app = Baboon::for_test();
        let utoc = PathBuf::from("/game/Paks/pakchunk0-WinGDK.utoc");
        let lease = app
            .acquire_container_write_lease(&utoc, ContainerWriteMode::AppendInPlace).expect("a free container leases");
        let lease_id = app.park_container_write_lease(lease);
        let stamp = app.model.kit_stamp();
        app.handle_container_delete_finished(
            stamp,
            lease_id,
            Err(InPlaceWriteFailure::after_write("Delete rewrote pakchunk0, but reopening failed: gone.")),
            &egui::Context::default(),
        );
        assert!(app.mods.container_write_leases.is_empty(), "the lease was given back");
        let notice = app.dialogs.get::<OperationNotice>().expect("a notice");
        assert_eq!(notice.title, "Deleted — reload the source");
        assert_eq!(notice.failure_note, None);
    }
}
