//! Merge orchestration: complete reference checks, review, revalidate, then one
//! journalled filesystem/reference operation. No writes happen during review.
use super::folder_merge_review::{self as review, MergeControl, MergeUi, ReviewKind};
use super::*;
use crate::app::shell::LockKind;
use crate::core::{
    folder_merge::{self as disk, Choice, Inventory, Transaction},
    group_folders::TagNaming,
    recovery::{self, RecoveryOrigin},
    source::read_entry_if_it_names,
};
use blam_tags::ChangeCause;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::Ordering;

pub(in crate::app) struct MergeContext {
    pub recovery: Result<(PathBuf, RecoveryOrigin), String>,
    pub control: Arc<MergeControl>,
    /// The kit's data folder, whose `.hsc` scripts a move checks and fixes.
    /// Taken from the kit's layout on the UI thread, since a profile may
    /// choose one other than `<tags parent>\data`; `None` means that one.
    pub data: Option<PathBuf>,
}

impl MergeContext {
    /// For an operation that was already reviewed, or needs none, and never
    /// replaces a file: no review to cancel and no recovery folder.
    pub(in crate::app) fn unreviewed() -> Self {
        Self {
            recovery: Err("This operation never replaces files".into()),
            control: Arc::new(MergeControl::default()),
            data: None,
        }
    }

    /// The same context, checking scripts in `data` (see [`Self::data`]).
    pub(in crate::app) fn with_data(mut self, data: Option<PathBuf>) -> Self {
        self.data = data;
        self
    }
}

impl Baboon {
    pub(in crate::app) fn save_before_folder_operation(&mut self) {
        let Some(request) = self
            .dialogs
            .get::<review::SaveBeforeFolderOperation>()
            .cloned()
        else {
            return;
        };
        // The kit, not its generation: an index refresh or a reveal while the
        // dialog is up bumps the generation of the same workspace, and the
        // operation starts afresh from the folder path below anyway.
        if self.model.resolve_kit(request.kit.kit) != Some(self.model.active) {
            self.dialogs.close::<review::SaveBeforeFolderOperation>();
            self.model.warning("The workspace changed; start the folder operation again");
            return;
        }
        let keys: Vec<_> = self.model.kits[self.model.active]
            .parsed_tags
            .iter()
            .filter(|(_, doc)| doc.dirty.is_set())
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Err(error) = self.save_tag_by_key(&key) {
                if let Some(dialog) = self.dialogs.get_mut::<review::SaveBeforeFolderOperation>() {
                    dialog.error = Some(error);
                }
                return;
            }
        }
        self.dialogs.close::<review::SaveBeforeFolderOperation>();
        self.begin_refactor_loose_folder(request.rel_path, request.label, request.moving);
    }
    /// The active kit's data folder, as its layout chooses it, for script
    /// checks and fixes that run on a worker.
    pub(in crate::app) fn active_kit_data_folder(&self) -> Option<PathBuf> {
        self.model
            .source()
            .and_then(|source| source.kit_layout())
            .map(|layout| layout.data)
    }

    pub(in crate::app) fn new_merge_context(&mut self) -> MergeContext {
        let control = Arc::new(MergeControl::default());
        self.tag_ops.folder_merge = Some(MergeUi {
            control: control.clone(),
            review: None,
            items_preview: None,
            covered: None,
        });
        MergeContext {
            recovery: self.loose_recovery_context(self.model.active),
            control,
            data: self.active_kit_data_folder(),
        }
    }
}

fn references(
    path: &Path,
    entries: &[TagEntry],
    index: &TagDependencies,
    names: &TagNameIndex,
) -> Option<usize> {
    let entry = entries
        .iter()
        .find(|entry| matches!(&entry.location, TagEntryLocation::LooseFile(p) if p == path))?;
    let reference = dependency_entry_reference_path(entry, names);
    Some(
        index
            .dependents_for(entry.group_tag, &reference)
            .iter()
            .filter(|key| *key != entry.key)
            .collect::<HashSet<_>>()
            .len(),
    )
}

/// Kept separate from the legacy rename path: renaming into an existing folder
/// still reports a name error, while Move and Copy explicitly merge.
pub(in crate::app) fn run(
    snapshot: RefactorSnapshot<'_>,
    source: PathBuf,
    destination: PathBuf,
    moving: bool,
    report: FolderJobProgress<'_>,
    context: &MergeContext,
) -> Result<FolderRefactorFinished, String> {
    // What `run_many_in` does for a batch that is not an item review.
    run_batch(snapshot, &[(source, destination)], moving, report, context, BatchMode::Summary)
}

/// Move or copy every `(source, destination)` in `roots` as one batch.
pub(in crate::app) fn run_many_in(
    snapshot: RefactorSnapshot<'_>,
    roots: &[(PathBuf, PathBuf)],
    moving: bool,
    report: FolderJobProgress<'_>,
    context: &MergeContext,
    // Items picked in the browser: a move is reviewed in the Move Selected
    // Items? window, with the references it fixes; a copy asks only about
    // clashes.
    items_review: bool,
) -> Result<FolderRefactorFinished, String> {
    let mode = match (items_review, moving) {
        (true, true) => BatchMode::ItemsReview,
        (true, false) => BatchMode::ItemsCopy,
        (false, _) => BatchMode::Summary,
    };
    run_batch(snapshot, roots, moving, report, context, mode)
}

/// How a batch is reviewed before it changes files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchMode {
    /// The From/To summary.
    Summary,
    /// The Move Selected Items? window.
    ItemsReview,
    /// A copy of items picked in the browser: the folder was the user's
    /// choice already, so only a clash is asked about.
    ItemsCopy,
    /// No review: a rename was already reviewed, and is collision-strict.
    /// `same_folder` for a rename proper (Bulk Rename); a single tag or
    /// folder Move or Rename may go anywhere in the kit.
    Renaming { same_folder: bool },
}

/// Rename is collision-strict: a reviewed name is never silently merged,
/// overwritten or suffixed by a conflict choice.
pub(in crate::app) fn run_renames_in(
    snapshot: RefactorSnapshot<'_>,
    roots: &[(PathBuf, PathBuf)],
    context: &MergeContext,
    tx: &Sender<WorkerMessage>,
) -> Result<FolderRefactorFinished, String> {
    run_batch(
        snapshot,
        roots,
        true,
        FolderJobProgress { tx, kind: LockKind::Folder, label: "Renaming Items" },
        context,
        BatchMode::Renaming { same_folder: true },
    )
}

/// A single tag or folder Move or Rename, already chosen by the user: no
/// review, collision-strict, and journalled like every bulk operation, so a
/// failed reference or script rewrite undoes the whole move.
pub(in crate::app) fn run_reviewed_move(
    snapshot: RefactorSnapshot<'_>,
    source: PathBuf,
    destination: PathBuf,
    report: FolderJobProgress<'_>,
    context: &MergeContext,
) -> Result<FolderRefactorFinished, String> {
    let same_folder = source.parent() == destination.parent();
    run_batch(
        snapshot,
        &[(source, destination)],
        true,
        report,
        context,
        BatchMode::Renaming { same_folder },
    )
}

fn validate_rename_roots(
    root: &Path,
    roots: &[(PathBuf, PathBuf)],
    same_folder: bool,
) -> Result<(), String> {
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    let mut destinations = HashSet::new();
    for (source, target) in roots {
        let resolved = source.canonicalize().map_err(|error| error.to_string())?;
        if resolved == canonical_root || !resolved.starts_with(&canonical_root) {
            return Err("Every selected item must be inside the tags folder".into());
        }
        if same_folder && source.parent() != target.parent() {
            return Err("Rename must keep every selected item in its current folder".into());
        }
        if !same_folder && (!target.starts_with(root) || target.starts_with(source)) {
            return Err(
                "Choose a destination inside the tags folder, and not inside the item itself"
                    .into(),
            );
        }
        if !destinations.insert(crate::core::tag_key::path_identity(target)) {
            return Err("Several items would have the same name; no files changed".into());
        }
        if disk::matching_path(target)?.is_some() {
            return Err(format!(
                "A destination already exists: {}. No files changed.",
                target.display()
            ));
        }
        if roots
            .iter()
            .any(|(other, _)| other != source && source.starts_with(other))
        {
            return Err("Select either a folder or its contents, not both".into());
        }
    }
    Ok(())
}

/// What a Move Selected Items? review is about: each `(source, destination)`
/// moved, the kit's entries before the move, and every tag whose references
/// the move fixes, as keys.
#[derive(Clone, Copy)]
struct MoveScope<'a> {
    roots: &'a [(PathBuf, PathBuf)],
    entries: &'a [TagEntry],
    referrers: &'a HashSet<String>,
}

/// The Move Selected Items? review: the moved items, the folder they move
/// to, and every tag whose references the move fixes.
fn move_review(
    root: &Path,
    data: Option<&Path>,
    game: Option<GameId>,
    scope: MoveScope<'_>,
    conflicts: usize,
    cancelled: &dyn Fn() -> bool,
) -> ReviewKind {
    let MoveScope { roots, entries, referrers } = scope;
    // Where each selected tag would go. A clash settled by Keep Both changes
    // that afterwards; applying checks the scripts again.
    let planned: Vec<(String, String)> = entries
        .iter()
        .filter_map(|entry| {
            let TagEntryLocation::LooseFile(path) = &entry.location else {
                return None;
            };
            let (source, target) = roots.iter().find(|(source, _)| path.starts_with(source))?;
            let new = target.join(path.strip_prefix(source).ok()?);
            Some((
                entry.display_path.clone(),
                tag_path::relative_tag_path(new.strip_prefix(root).ok()?),
            ))
        })
        .collect();
    let changes = crate::core::script_paths::ScriptChanges::renaming(
        planned
            .iter()
            .map(|(old, new)| (old.as_str(), Some(new.as_str()))),
    );
    let scripts = super::script_fixes::check_rows(root, data, game, entries, &changes, cancelled);
    let sources: Vec<_> = roots.iter().map(|(source, _)| source.clone()).collect();
    let folder = roots
        .first()
        .and_then(|(_, target)| target.parent())
        .unwrap_or(root);
    let mut rows: Vec<_> = entries
        .iter()
        .filter(|entry| referrers.contains(&entry.key))
        .map(|entry| (entry.display_path.clone(), entry.group_tag))
        .collect();
    rows.sort_by_cached_key(|(path, _)| crate::core::source::natural_key(path));
    ReviewKind::Move {
        selected: crate::app::browser::bulk::selection_rows(root, &sources, entries),
        referrers: rows,
        scripts,
        game,
        destination: crate::app::ui_kit::review_rows::folder_display(folder, root),
        conflicts,
    }
}

/// `path` relative to the tags folder. `run_batch` refuses any item or
/// destination outside it up front, and every path it derives stays beneath
/// one of those, so the fallback to the whole path is never taken.
fn inside_root<'a>(root: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

/// Refuse a move while a tag Baboon can't read could name one of the tags
/// moving.
///
/// A tag Baboon can't read (a damaged file, or a layout it doesn't know yet)
/// matters only if it could name a tag that moves: it would be left pointing at
/// the old place. Its file is searched for those paths. One that names
/// them, or can't even be opened, stops the move; the rest are skipped, so one
/// bad tag elsewhere in the kit doesn't block every move. A copy changes no
/// outside reference, so only a move calls this. `first_pass` says the skipped
/// tags are reported once, not again on every rebuilt review.
fn refuse_unread_referrers(
    source: &TagSource,
    all_before: &[TagEntry],
    index: &TagDependencies,
    moving: MovingItems<'_>,
    first_pass: bool,
    tx: &Sender<WorkerMessage>,
) -> Result<(), String> {
    let unread: Vec<_> = all_before
        .iter()
        .filter(|entry| !index.contains_tag(&entry.key))
        .collect();
    if unread.is_empty() {
        return Ok(());
    }
    let needles = moving_reference_needles(all_before, moving);
    let needles: Vec<&str> = needles.iter().map(String::as_str).collect();
    if let Some(entry) = unread.iter().find(|entry| {
        matches!(entry.location, TagEntryLocation::LooseFile(_))
            && !matches!(read_entry_if_it_names(source, entry, &needles), Ok(None))
    }) {
        return Err(format!(
            "Baboon can't read {}, and it may refer to the tags being moved, so no files changed. Fix or remove that tag, then try again.",
            entry.display_path
        ));
    }
    if first_pass {
        let _ = tx.send(WorkerMessage::TerminalLine(format!(
            "Skipped {} tag(s) Baboon can't read, such as {}; none of them name the tags being moved.",
            unread.len(),
            unread[0].display_path
        )));
    }
    Ok(())
}

/// The items a job moves, each with where it goes, and the names their tags
/// are referred to by.
#[derive(Clone, Copy)]
struct MovingItems<'a> {
    roots: &'a [(PathBuf, PathBuf)],
    names: &'a TagNameIndex,
}

impl MovingItems<'_> {
    /// Whether the tag at `entry` is one of them or lies in one.
    fn hold(&self, entry: &TagEntry) -> bool {
        matches!(&entry.location, TagEntryLocation::LooseFile(path)
            if self.roots.iter().any(|(source, _)| path.starts_with(source)))
    }
}

/// Every tag that refers to a tag that is `moving`, as keys.
fn moving_referrers(all_before: &[TagEntry], index: &TagDependencies, moving: MovingItems<'_>) -> HashSet<String> {
    let mut referrers = HashSet::new();
    for entry in all_before.iter().filter(|entry| moving.hold(entry)) {
        let path = dependency_entry_reference_path(entry, moving.names);
        referrers.extend(index.dependents_for(entry.group_tag, &path).iter().map(str::to_owned));
    }
    referrers
}

/// A fingerprint of every loose tag in the kit, taken before a review so that
/// applying it can tell what changed meanwhile: the content of each of the
/// `referrers`, and only the metadata of the rest. Each entry is
/// `(path, content hashed, fingerprint)`.
fn reference_fingerprints(
    all_before: &[TagEntry],
    referrers: &HashSet<String>,
    report: FolderJobProgress<'_>,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<(PathBuf, bool, disk::Fingerprint)>, String> {
    let FolderJobProgress { tx, kind, label } = report;
    all_before
        .iter()
        .enumerate()
        .filter_map(|(number, entry)| match &entry.location {
            TagEntryLocation::LooseFile(path) => Some(if cancelled() {
                Err("Folder operation cancelled; no files changed".into())
            } else {
                if number % 100 == 0 {
                    send_folder_refactor_progress(
                        tx,
                        kind,
                        label,
                        &format!(
                            "Checking files before review: {}/{}",
                            number,
                            all_before.len()
                        ),
                        Some(number as f32 / all_before.len().max(1) as f32),
                    );
                }
                let contents = referrers.contains(&entry.key);
                let result = if contents {
                    disk::fingerprint_cancellable(path, cancelled)
                } else {
                    disk::metadata_fingerprint(path)
                };
                result.map(|info| (path.clone(), contents, info))
            }),
            _ => None,
        })
        .collect()
}

fn run_batch(
    snapshot: RefactorSnapshot<'_>,
    roots: &[(PathBuf, PathBuf)],
    moving: bool,
    report: FolderJobProgress<'_>,
    context: &MergeContext,
    mode: BatchMode,
) -> Result<FolderRefactorFinished, String> {
    let FolderJobProgress { tx, kind, label } = report;
    let RefactorSnapshot {
        root,
        names,
        game,
        all_entries: mut previous_entries,
        reverse_dependencies: previous_index,
    } = snapshot;
    let renaming = matches!(mode, BatchMode::Renaming { .. });
    let same_folder = matches!(mode, BatchMode::Renaming { same_folder: true });
    if roots.is_empty() {
        return Err("No items selected".into());
    }
    // Every result below names its paths relative to the tags folder. A rename
    // is checked in full further down; a merge or copy must be just as
    // contained, since its destination comes from the caller.
    if roots
        .iter()
        .any(|(source, target)| !source.starts_with(root) || !target.starts_with(root))
    {
        return Err("Every selected item and its destination must be inside the tags folder".into());
    }
    let naming = TagNaming::of(game);
    naming.check_moves(root, roots.iter().map(|(source, target)| (source.as_path(), target.as_path())))?;
    let batch = Batch {
        root,
        names,
        game,
        roots,
        moving,
        renaming,
        same_folder,
        // Asked before anything moves: a moved folder is not there after.
        single_folder: roots.len() == 1 && roots[0].0.is_dir(),
        kind,
        label,
        context,
        tx,
        mode,
        source_kind: TagSource::LooseFolder {
            root: root.to_path_buf(),
            game,
            definitions_root: locate_definitions_root(),
        },
    };
    let cancelled = || context.control.cancelled();
    let mut previous_index = previous_index;
    // Reviews rebuilt in a row because files changed meanwhile, and why the
    // last one was.
    let mut rebuilds = 0;
    let mut rebuilt: Option<String> = None;
    loop {
        if cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        if renaming {
            validate_rename_roots(root, roots, same_folder)?;
        }
        send_folder_refactor_progress(tx, kind, label, "Scanning folders and checking references", None);
        let inventory = Inventory::scan_many(roots, naming, &cancelled)?;
        let (all_before, mut index, index_changes) =
            refactor::prepare_refactor_index(
                &batch.source_kind,
                names,
                &previous_entries,
                previous_index.take(),
                report,
                &cancelled,
            )?;
        let items = MovingItems { roots, names };
        if moving {
            refuse_unread_referrers(&batch.source_kind, &all_before, &index, items, rebuilds == 0, tx)?;
        }
        // Inventory already hashes the reviewed source/destination trees. Only
        // their possible referrers need content hashes, not every tag payload
        // in the kit (which can total many GB). Metadata still catches edits
        // elsewhere that could introduce a new reference while review is open.
        let referrers = if moving {
            moving_referrers(&all_before, &index, items)
        } else {
            HashSet::new()
        };
        // A rename has no review, so there is nothing to watch for changes
        // across: the only window is the time these checks themselves take.
        // `vacant_targets` and `unchanged` below still guard the items and
        // their destinations, and the whole-kit fingerprints and rescan would
        // only cost a stat or an open of every tag in the kit per rename.
        if !renaming {
            send_folder_refactor_progress(tx, kind, label, "Checking files before review", None);
        }
        let reference_files = if renaming {
            Vec::new()
        } else {
            reference_fingerprints(&all_before, &referrers, report, &cancelled)?
        };
        let plan = batch.review(&inventory, &all_before, &index, &referrers, rebuilt.take())?;
        // Keep Both picks names of its own, which have to fit too.
        naming.check_moves(root, plan.files.iter().map(|file| (file.source.as_path(), file.target.as_path())))?;
        let check = batch.revalidate(&inventory, &plan, &all_before, &reference_files)?;
        if let Some(reason) = check.reason {
            rebuilds += 1;
            if rebuilds >= 3 {
                return Err(format!(
                    "Files kept changing while the review was open ({reason}). No files changed; try again, or reload the kit if it repeats."
                ));
            }
            let _ = tx.send(WorkerMessage::TerminalLine(format!(
                "Rebuilding the review: {reason}"
            )));
            send_folder_refactor_progress(
                tx,
                kind,
                label,
                &format!("Files changed during review; rebuilding review: {reason}"),
                None,
            );
            for key in check.changed_reference_keys {
                index.clear_tag(&key);
            }
            rebuilt = Some(format!(
                "Files changed while this was open, so it was checked again: {reason}."
            ));
            previous_index = Some(index);
            // From what is on disk now: a remembered tag that is no longer
            // quite what the disk says (one move's stale entry, say) must
            // not make every rebuild disagree again.
            previous_entries = check.current_entries.into();
            continue;
        }
        if cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        let applied = batch.apply(&plan, &all_before, &index)?;
        return Ok(batch.finish(&plan, applied, all_before, index, index_changes));
    }
}

/// What every stage of one [`run_batch`] pass reads: the kit, the items and
/// where they go, and how the batch is reviewed.
struct Batch<'a> {
    root: &'a Path,
    names: &'a TagNameIndex,
    game: Option<GameId>,
    roots: &'a [(PathBuf, PathBuf)],
    moving: bool,
    renaming: bool,
    same_folder: bool,
    /// One item, a folder, as the job started.
    single_folder: bool,
    kind: LockKind,
    label: &'a str,
    context: &'a MergeContext,
    tx: &'a Sender<WorkerMessage>,
    mode: BatchMode,
    source_kind: TagSource,
}

/// What [`Batch::revalidate`] found changed while the review was open.
struct Revalidation {
    /// The kit's tags as they are on disk now.
    current_entries: Vec<TagEntry>,
    /// Referring tags whose bytes or metadata changed.
    changed_reference_keys: Vec<String>,
    /// Everything that changed, in words; `None` when nothing did and the
    /// reviewed plan still holds.
    reason: Option<String>,
}

/// What [`Batch::apply`] did, for [`Batch::finish`] to report.
struct Applied {
    old_entries: Vec<TagEntry>,
    new_entries: Vec<TagEntry>,
    rewritten: refactor::ReferenceRewriteResult,
    scripts: crate::core::script_paths::ScriptFixSummary,
    tree: TagTree,
    recovery_paths: Vec<PathBuf>,
}

impl Batch<'_> {
    /// The first item and where it goes, which the summary and the
    /// terminal name.
    fn first(&self) -> (&Path, &Path) {
        let (source, destination) = &self.roots[0];
        (source, destination)
    }

    /// Ask what the mode asks before anything is written (the summary, the
    /// items review, nothing for a rename), then each conflict, and plan
    /// the batch from the answers.
    fn review(
        &self,
        inventory: &Inventory,
        all_before: &[TagEntry],
        index: &TagDependencies,
        referrers: &HashSet<String>,
        rebuilt: Option<String>,
    ) -> Result<disk::Plan, String> {
        let Self { root, names, game, roots, renaming, context, tx, mode, .. } = *self;
        let cancelled = || context.control.cancelled();
        let (source, destination) = self.first();
        // Counting conflicts plans the whole inventory, so it is done once a
        // pass, and only when a review below shows or tests the count.
        let conflicts = if mode == BatchMode::ItemsReview || !renaming {
            inventory.conflicts(&cancelled)?
        } else {
            0
        };
        if mode == BatchMode::ItemsReview {
            review::ask_again(
                tx,
                &context.control,
                move_review(
                    root,
                    context.data.as_deref(),
                    game,
                    MoveScope { roots, entries: all_before, referrers },
                    conflicts,
                    &cancelled,
                ),
                rebuilt,
            )?;
        } else if !renaming
            && !(mode == BatchMode::ItemsCopy && conflicts == 0)
        {
            review::ask(
                tx,
                &context.control,
                if roots.len() > 1 {
                    ReviewKind::BatchSummary {
                        sources: roots.iter().map(|(source, _)| source.clone()).collect(),
                        destination: destination.parent().unwrap_or(destination).to_owned(),
                        files: inventory.files(),
                        conflicts,
                    }
                } else {
                    ReviewKind::Summary {
                        source: source.to_owned(),
                        destination: destination.to_owned(),
                        files: inventory.files(),
                        conflicts,
                    }
                },
            )?;
        }
        let mut remaining = None;
        inventory.plan(
            |conflict| {
                if renaming {
                    return Err("A destination changed after preview; no files changed".into());
                }
                if let Some(choice) = remaining
                    && (choice != Choice::Replace || conflict.replace_allowed())
                {
                    return Ok(choice);
                }
                let incoming_references =
                    references(&conflict.incoming, all_before, index, names);
                let existing_references =
                    references(&conflict.existing, all_before, index, names);
                let answer = review::ask(
                    tx,
                    &context.control,
                    ReviewKind::Conflict {
                        conflict,
                        incoming_references,
                        existing_references,
                    },
                )?;
                let choice = answer.choice.ok_or("No conflict choice selected")?;
                if answer.apply_remaining {
                    remaining = Some(choice);
                }
                Ok(choice)
            },
            &cancelled,
        )
    }

    /// Check, after the review, that nothing it was shown has changed: the
    /// kit's tags, the targets, the items and their referrers.
    fn revalidate(
        &self,
        inventory: &Inventory,
        plan: &disk::Plan,
        all_before: &[TagEntry],
        reference_files: &[(PathBuf, bool, disk::Fingerprint)],
    ) -> Result<Revalidation, String> {
        let Self { root, names, renaming, kind, label, context, tx, .. } = *self;
        let cancelled = || context.control.cancelled();
        send_folder_refactor_progress(tx, kind, label, "Verifying reviewed files", None);
        // Without a review there is no "meanwhile" to rescan for (see above).
        let current_entries = if renaming {
            all_before.to_vec()
        } else {
            scan_folder_subtree_entries(root, Path::new(""), names).map_err(|e| e.to_string())?
        };
        let mut changed_reference_keys = Vec::new();
        for (path, contents, info) in reference_files {
            if cancelled() {
                return Err("Folder operation cancelled; no files changed".into());
            }
            let current = if *contents {
                disk::fingerprint_cancellable(path, &cancelled)
            } else {
                disk::metadata_fingerprint(path)
            };
            if !current.is_ok_and(|current| &current == info) {
                changed_reference_keys.push(file_entry_key(path));
            }
        }
        // What changed while the review was open, if anything, in words.
        let shown = |key: &str| {
            let path = key.strip_prefix("file:").unwrap_or(key);
            Path::new(path)
                .strip_prefix(root)
                .map(tag_path::relative_tag_path)
                .unwrap_or_else(|_| path.to_owned())
        };
        let mut reasons = Vec::new();
        if let Some(reason) = tags_changed_reason(&current_entries, all_before) {
            reasons.push(reason);
        }
        if !plan.vacant_targets()? {
            reasons.push("something now exists where an item would go".to_owned());
        }
        if !inventory.unchanged(&cancelled)? {
            reasons.push("the selected items changed".to_owned());
        }
        if let Some(first) = changed_reference_keys.first() {
            reasons.push(format!(
                "{} referring tag(s) changed, such as {}",
                changed_reference_keys.len(),
                shown(first)
            ));
        }
        Ok(Revalidation {
            current_entries,
            changed_reference_keys,
            reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
        })
    }

    /// Carry out the reviewed plan in one journalled transaction: the files,
    /// the references to them, and for a move the scripts that name them. A
    /// failure rolls every part of it back.
    fn apply(
        &self,
        plan: &disk::Plan,
        all_before: &[TagEntry],
        index: &TagDependencies,
    ) -> Result<Applied, String> {
        let Self { root, names, game, roots, moving, renaming, same_folder, kind, label, context, tx, .. } = *self;
        let source_kind = &self.source_kind;
        let targets: HashMap<_, _> = plan
            .files
            .iter()
            .map(|file| (file.source.clone(), file.target.clone()))
            .collect();
        let old_entries: Vec<_> = all_before.iter().filter(|entry| matches!(&entry.location, TagEntryLocation::LooseFile(path) if targets.contains_key(path))).cloned().collect();
        let new_entries: Vec<_> = old_entries
            .iter()
            .map(|old| {
                let TagEntryLocation::LooseFile(path) = &old.location else {
                    unreachable!()
                };
                let target = &targets[path];
                TagEntry {
                    key: file_entry_key(target),
                    display_path: super::refactor::moved_display_path(
                        old,
                        &tag_path::relative_tag_path(inside_root(root, target)),
                    ),
                    location: TagEntryLocation::LooseFile(target.clone()),
                    ..old.clone()
                }
            })
            .collect();
        let mut rewrites = HashMap::new();
        for (old, new) in old_entries.iter().zip(&new_entries) {
            let (from, to) = (dependency_entry_reference_path(old, names), dependency_entry_reference_path(new, names));
            rewrites.insert((old.group_tag, from.to_ascii_lowercase()), to);
        }
        let rewrite_entries = if moving {
            affected_move_rewrite_entries(
                all_before,
                &old_entries,
                &new_entries,
                &rewrites,
                Some(index),
            )
        } else {
            new_entries.clone()
        };
        let schema = game
            .map(|g| crate::core::bundled::dependency_schema_path(&locate_definitions_root(), g.as_str()))
            .filter(|p| p.is_file());
        context.control.begin_apply()?;
        send_folder_refactor_progress(
            tx,
            kind,
            label,
            if same_folder {
                "Applying rename (Cancel unavailable)"
            } else if renaming {
                "Applying move (Cancel unavailable)"
            } else {
                "Applying folder merge (Cancel unavailable)"
            },
            None,
        );
        let mut transaction = Transaction::for_kit(root)?;
        let mut recovery_paths = Vec::new();
        let mut recovery_tree = None;
        let applied = (|| {
            // Protect every original referrer before any copied tag can replace it.
            for entry in &rewrite_entries {
                if let TagEntryLocation::LooseFile(path) = &entry.location {
                    transaction.remember(path)?;
                }
            }
            transaction.apply(plan, |path| {
                // Reserve lazily, once per operation. A batch for each target
                // scattered one merge's originals across timestamp suffixes.
                if recovery_tree.is_none() {
                    let (base, origin) = context.recovery.as_ref().map_err(Clone::clone)?;
                    recovery::prepare_custom_location(
                        &crate::core::storage::data_path("deleted-tags"),
                        base,
                    )?;
                    let relative = roots
                        .iter()
                        .map(|(_, destination)| {
                            destination.strip_prefix(root).map(Path::to_path_buf)
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| e.to_string())?;
                    recovery_tree = Some(recovery::prepare_batch_paths(
                        base,
                        origin,
                        &relative,
                        "replace during folder merge",
                        recovery::now_secs(),
                    )?);
                }
                let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
                let saved = recovery_tree.as_ref().unwrap().join(relative);
                fs::create_dir_all(saved.parent().ok_or("Invalid recovery path")?)
                    .map_err(|e| format!("Could not create recovery subfolder: {e}"))?;
                disk::copy_backup(path, &saved).map_err(|e| {
                    format!(
                        "Could not preserve overwritten file {}: {e}",
                        path.display()
                    )
                })?;
                recovery_paths.push(saved);
                Ok(())
            })?;
            for (old, new) in old_entries.iter().zip(&new_entries) {
                if let (TagEntryLocation::LooseFile(from), TagEntryLocation::LooseFile(to)) = (&old.location, &new.location) {
                    transaction.will_modify(to)?;
                    refactor::take_file_name(source_kind, new, from)?;
                }
            }
            let rewritten = rewrite_transactional(
                source_kind,
                &rewrite_entries,
                &rewrites,
                schema.as_deref(),
                FolderJobProgress { tx, kind, label },
                &mut transaction,
            )?;
            // Script paths, in the same transaction: a script that can't be
            // written undoes the whole batch. Scenarios that moved are
            // edited where the plan put them.
            let scripts = if moving {
                send_folder_refactor_progress(tx, kind, label, "Updating script paths", None);
                super::script_fixes::fix(
                    root,
                    context.data.as_deref(),
                    game,
                    all_before,
                    &super::script_fixes::renames(&old_entries, &new_entries),
                    &|path| {
                        targets
                            .get(path)
                            .cloned()
                            .unwrap_or_else(|| path.to_path_buf())
                    },
                    &mut transaction,
                )?
            } else {
                Default::default()
            };
            if moving {
                transaction.remove_sources(plan)?;
            }
            let tree = crate::core::source::build_folder_directory_tree(root)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>((rewritten, scripts, tree))
        })();
        let (rewritten, scripts, tree) = match applied {
            Ok(done) => done,
            Err(error) => {
                let error = transaction.rollback(&error);
                let _ = tx.send(WorkerMessage::TerminalLine(error.clone()));
                return Err(error);
            }
        };
        transaction.commit();
        Ok(Applied { old_entries, new_entries, rewritten, scripts, tree, recovery_paths })
    }

    /// The kit's entries and reverse-dependency index brought up to date
    /// and persisted, and the batch reported.
    fn finish(
        &self,
        plan: &disk::Plan,
        applied: Applied,
        all_before: Vec<TagEntry>,
        mut index: TagDependencies,
        mut index_changes: RefactorIndexChanges,
    ) -> FolderRefactorFinished {
        let Self { root, game, roots, moving, same_folder, single_folder, tx, .. } = *self;
        let source_kind = &self.source_kind;
        let Applied { old_entries, new_entries, rewritten, scripts, tree, recovery_paths } = applied;
        let (source, destination) = self.first();
        let mut all: HashMap<_, _> = all_before
            .into_iter()
            .map(|entry| (entry.key.clone(), entry))
            .collect();
        if moving {
            for entry in &old_entries {
                all.remove(&entry.key);
                index_changes.removed.push(entry.key.clone());
            }
        }
        for entry in &new_entries {
            all.insert(entry.key.clone(), entry.clone());
        }
        let mut all_entries: Vec<_> = all.into_values().collect();
        all_entries.sort_by_cached_key(|e| crate::core::source::natural_key(&e.display_path));
        refresh_reverse_dependency_index_after_refactor(
            &mut index,
            source_kind,
            moving,
            &old_entries,
            &new_entries,
            &rewritten.changed_keys,
            &all_entries,
        );
        index_changes
            .touched
            .extend(new_entries.iter().map(|e| e.key.clone()));
        index_changes
            .touched
            .extend(rewritten.changed_keys.iter().cloned());
        let repointed = rewritten.changed_keys.iter().filter_map(|key| file_key_path(key));
        let mut files: Vec<PathBuf> =
            plan.files.iter().map(|file| file.target.clone()).chain(repointed.map(Path::to_path_buf)).collect();
        if moving {
            files.extend(plan.files.iter().map(|file| file.source.clone()));
        }
        let cause = if moving { ChangeCause::Rename } else { ChangeCause::Import };
        let changes = refactor::changes_of_job(source_kind, files, cause);
        refactor::persist_refactor_indexes(
            root,
            game,
            &all_entries,
            Some(&index),
            &index_changes,
            tx,
        );
        let old_to_new_keys = if moving {
            old_entries
                .iter()
                .zip(&new_entries)
                .map(|(old, new)| (old.key.clone(), new.key.clone()))
                .collect()
        } else {
            HashMap::new()
        };
        let action = if same_folder {
            "Renamed"
        } else if moving {
            "Moved"
        } else {
            "Copied"
        };
        // One tag moved or renamed on its own reads as such.
        let what = if roots.len() == 1 && !single_folder && plan.files.len() == 1 {
            "tag".to_owned()
        } else {
            format!("{} file(s)", plan.files.len())
        };
        let mut status = format!(
            "{action} {what}, updated {} reference(s) in {} tag(s)",
            rewritten.references_changed, rewritten.tags_changed
        );
        let mut script_lines = Vec::new();
        super::script_fixes::report(&scripts, &mut status, &mut script_lines);
        let mut lines = vec![
            {
                let shown = |path: &Path| {
                    path.strip_prefix(root)
                        .map(tag_path::relative_tag_path)
                        .unwrap_or_else(|_| path.display().to_string())
                };
                let more = if roots.len() > 1 {
                    format!(" (and {} more)", roots.len() - 1)
                } else {
                    String::new()
                };
                format!(
                    "{action}: {} -> {}{more}",
                    shown(source),
                    shown(destination)
                )
            },
            status.clone(),
        ];
        lines.extend(script_lines);
        lines.extend(
            recovery_paths
                .iter()
                .map(|p| format!("Replaced file preserved at {}", p.display())),
        );
        FolderRefactorFinished {
            status,
            lines,
            tree,
            all_entries,
            reverse_dependencies: Some(index),
            old_to_new_keys,
            changes,
            moved: moving,
            // A folder left behind in part still moved those of its
            // folders that went whole, which carry their keywords along.
            moved_folders: if moving {
                roots
                    .iter()
                    .filter_map(|(source, _)| Some((source, plan.target_folder(source)?)))
                    .flat_map(|(source, target)| {
                        if source.exists() {
                            gone_subfolders(source, target)
                        } else {
                            vec![(source.to_path_buf(), target.to_path_buf())]
                        }
                    })
                    .map(|(source, target)| {
                        (
                            inside_root(root, &source).to_owned(),
                            inside_root(root, &target).to_owned(),
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            },
            moved_folder: (single_folder && moving && !source.exists()).then(|| {
                (
                    inside_root(root, source).to_owned(),
                    inside_root(root, plan.directories.first().map_or(destination, PathBuf::as_path)).to_owned(),
                )
            }),
        }
    }
}

/// The reference paths of every tag that is `moving`, lowercased: what the
/// file of a tag that names one of them would hold.
fn moving_reference_needles(entries: &[TagEntry], moving: MovingItems<'_>) -> Vec<String> {
    let mut seen = HashSet::new();
    entries
        .iter()
        .filter(|entry| moving.hold(entry))
        .map(|entry| dependency_entry_reference_path(entry, moving.names).to_ascii_lowercase())
        .filter(|needle| !needle.is_empty() && seen.insert(needle.clone()))
        .collect()
}

fn rewrite_transactional(
    source: &TagSource,
    entries: &[TagEntry],
    rewrites: &HashMap<(u32, String), String>,
    schema: Option<&Path>,
    report: FolderJobProgress<'_>,
    transaction: &mut Transaction,
) -> Result<refactor::ReferenceRewriteResult, String> {
    let FolderJobProgress { tx, kind, label } = report;
    let mut result = refactor::ReferenceRewriteResult::default();
    let needles = rewrite_reference_needles(rewrites);
    if needles.is_empty() {
        return Ok(result);
    }
    let needles: Vec<&str> = needles.iter().map(String::as_str).collect();
    for entry in entries {
        let TagEntryLocation::LooseFile(path) = &entry.location else {
            continue;
        };
        let Some(mut tag) = read_entry_if_it_names(source, entry, &needles)
            .map_err(|e| format!("Could not read {}: {e:#}", entry.display_path))?
        else {
            continue;
        };
        send_folder_refactor_progress(
            tx,
            kind,
            label,
            &format!("Rewriting {}", entry.display_path),
            None,
        );
        let (changed, rebuild_error) =
            refactor::rewrite_references_and_dependencies(&mut tag, rewrites, schema)
                .map_err(|e| format!("Could not rewrite {}: {e}", entry.display_path))?;
        if changed == 0 {
            continue;
        }
        if let Some(e) = rebuild_error {
            return Err(format!(
                "Could not rebuild dependencies for {}: {e}",
                entry.display_path
            ));
        }
        transaction.will_modify(path)?;
        crate::core::fs_atomic::save_tag(&tag, path)
            .map_err(|e| format!("Could not rewrite {}: {e}", entry.display_path))?;
        result.references_changed += changed;
        result.tags_changed += 1;
        result.changed_keys.push(entry.key.clone());
    }
    Ok(result)
}

/// The folders of `target` that came whole from `source`, which a move left
/// behind in part: those with no folder of their name left in `source`,
/// with where they were. A folder that came whole brings its own along.
fn gone_subfolders(
    source: &std::path::Path,
    target: &std::path::Path,
) -> Vec<(std::path::PathBuf, std::path::PathBuf)> {
    let Ok(children) = std::fs::read_dir(target) else {
        return Vec::new();
    };
    let mut gone = Vec::new();
    for child in children.flatten() {
        if !child.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let was = source.join(child.file_name());
        if was.exists() {
            gone.extend(gone_subfolders(&was, &child.path()));
        } else {
            gone.push((was, child.path()));
        }
    }
    gone.sort();
    gone
}

/// Why a review has to be rebuilt because the kit's tags changed, naming one
/// as its tag path; `None` when the same tags are there. Compared as files
/// (letter case and separators aside, as Windows tells them apart), but
/// reported from the entry itself: the compared identity is lowercased with
/// its separators turned, so stripping the kit root from it failed and the
/// message showed a whole lowercased absolute path.
fn tags_changed_reason(current: &[TagEntry], previous: &[TagEntry]) -> Option<String> {
    fn by_identity(entries: &[TagEntry]) -> HashMap<String, &TagEntry> {
        entries
            .iter()
            .map(|entry| (crate::core::tag_key::key_identity(&entry.key), entry))
            .collect()
    }
    let (current, previous) = (by_identity(current), by_identity(previous));
    let new: Vec<&TagEntry> = current
        .iter()
        .filter(|(identity, _)| !previous.contains_key(*identity))
        .map(|(_, entry)| *entry)
        .collect();
    let gone: Vec<&TagEntry> = previous
        .iter()
        .filter(|(identity, _)| !current.contains_key(*identity))
        .map(|(_, entry)| *entry)
        .collect();
    let example = new.first().or(gone.first())?;
    Some(format!(
        "the kit's tags changed ({} new, {} gone, such as {})",
        new.len(),
        gone.len(),
        example.display_path
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::*;

    /// A rebuilt review names a changed tag by its tag path, not by the
    /// lowercased absolute path it is compared under.
    #[test]
    fn a_rebuilt_review_names_the_changed_tag_by_its_tag_path() {
        let entry = |path: &str, display: &str| TagEntry {
            key: format!("file:{path}"),
            display_path: display.to_owned(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: Some("biped".into()),
            location: TagEntryLocation::LooseFile(PathBuf::from(path)),
        };
        let kept = entry("/Users/Me/Tags/objects/kept.biped", r"objects\kept.biped");
        let added = entry("/Users/Me/Tags/objects/Added.biped", r"objects\Added.biped");
        let reason = tags_changed_reason(&[kept.clone(), added], std::slice::from_ref(&kept)).unwrap();
        assert_eq!(reason, r"the kit's tags changed (1 new, 0 gone, such as objects\Added.biped)");
        // The same file in another letter case is no change.
        let recased = entry("/users/me/tags/objects/KEPT.biped", r"objects\KEPT.biped");
        assert_eq!(tags_changed_reason(&[recased], &[kept]), None);
    }

    /// A generation bump while Save-before is open (an index refresh, a
    /// reveal) is the same workspace, so Save goes ahead rather than being
    /// refused as a changed workspace.
    #[test]
    fn a_generation_bump_does_not_refuse_save_before_a_folder_operation() {
        let mut app = Baboon::for_test();
        app.dialogs.open(review::SaveBeforeFolderOperation {
            kit: app.model.kit_stamp(),
            rel_path: PathBuf::from("objects"),
            label: "objects".to_owned(),
            moving: true,
            error: None,
        });
        app.model.kits[app.model.active].entries_changed();
        app.save_before_folder_operation();
        assert_ne!(app.model.status, "The workspace changed; start the folder operation again");
        assert!(app.dialogs.get::<review::SaveBeforeFolderOperation>().is_none());
    }

    fn kit() -> LooseKit {
        let kit = LooseKit::new("folder-merge", "halo3_mcc");
        let group = group_tag(kit.game, "render_model");
        kit.write_mcc("objects\\props\\crate", "render_model", |_| {});
        kit.write_mcc("levels\\props\\crate", "render_model", |_| {});
        for path in ["objects\\props\\crate", "levels\\test\\user"] {
            kit.write_mcc(path, "model", |tag| {
                set_reference(tag, "render model", group, "objects\\props\\crate")
            });
        }
        kit.write_mcc("levels\\props\\observer", "model", |tag| {
            set_reference(tag, "render model", group, "levels\\props\\crate")
        });
        kit
    }
    /// A merge or copy whose destination lies outside the tags folder is
    /// refused before anything is scanned or written.
    #[test]
    fn a_merge_into_a_folder_outside_the_tags_folder_is_refused() {
        let kit = kit();
        let (tx, _rx) = mpsc::channel();
        let outside = kit.base.join("outside");
        let root = kit.root.clone();
        let names = kit.names();
        let error = run(
            RefactorSnapshot {
                root: &root,
                names: &names,
                game: Some(GameId::Halo3),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            kit.path("objects/props"),
            outside.clone(),
            false,
            FolderJobProgress { tx: &tx, kind: LockKind::Folder, label: "Copying props" },
            &MergeContext {
                recovery: Err("no recovery needed".into()),
                control: Arc::new(MergeControl::default()),
                data: None,
            },
        )
        .err()
        .expect("refused");
        assert!(error.contains("inside the tags folder"), "{error}");
        assert!(!outside.exists());
    }

    fn run_review(
        kit: &LooseKit,
        moving: bool,
        mut answer: impl FnMut(&ReviewKind) -> Option<review::MergeAnswer> + Send + 'static,
    ) -> Result<FolderRefactorFinished, String> {
        let (tx, rx) = mpsc::channel();
        let responder = std::thread::spawn(move || {
            while let Ok(message) = rx.recv() {
                if let WorkerMessage::FolderMergeReview(request) = message {
                    let _ = request.answer.send(answer(&request.kind));
                }
            }
        });
        let root = kit.root.clone();
        let names = kit.names();
        let result = run(
            RefactorSnapshot {
                root: &root,
                names: &names,
                game: Some(GameId::Halo3),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            kit.path("objects/props"),
            kit.path("levels/props"),
            moving,
            FolderJobProgress { tx: &tx, kind: LockKind::Folder, label: "Merging props" },
            &MergeContext {
                recovery: Ok((
                    kit.base.join("recovery"),
                    RecoveryOrigin {
                        source: recovery::RecoverySource::TagsFolder,
                        tags_root: kit.root.clone(),
                        game: Some(kit.game_id()),
                        kit_id: None,
                        kit_name: None,
                    },
                )),
                control: Arc::new(MergeControl::default()),
                data: None,
            },
        );
        drop(tx);
        responder.join().unwrap();
        result
    }
    fn choosing(choice: Choice) -> impl FnMut(&ReviewKind) -> Option<review::MergeAnswer> + Send {
        move |kind| {
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(choice),
                apply_remaining: false,
            })
        }
    }
    fn reference(kit: &LooseKit, path: &str) -> Option<String> {
        reference_of(&TagFile::read(kit.path(path)).unwrap(), "render model")
    }

    #[test]
    fn moving_keep_both_rewrites_incoming_references_and_preserves_destination_identity() {
        let kit = kit();
        let done = run_review(&kit, true, |kind| {
            if let ReviewKind::Conflict {
                incoming_references,
                existing_references,
                ..
            } = kind
            {
                assert_eq!(*incoming_references, Some(2));
                assert_eq!(*existing_references, Some(1));
            }
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(Choice::KeepBoth),
                apply_remaining: true,
            })
        })
        .unwrap();
        assert_eq!(
            reference(&kit, "levels/props/crate.model").as_deref(),
            Some("levels\\props\\crate (1)")
        );
        assert_eq!(
            reference(&kit, "levels/test/user.model").as_deref(),
            Some("levels\\props\\crate (1)")
        );
        assert_eq!(
            reference(&kit, "levels/props/observer.model").as_deref(),
            Some("levels\\props\\crate")
        );
        assert!(kit.path("levels/props/crate.render_model").exists());
        assert!(kit.path("levels/props/crate (1).render_model").exists());
        assert!(!kit.path("objects/props").exists());
        assert_eq!(done.old_to_new_keys.len(), 2);
    }
    #[test]
    fn move_skip_keeps_source_and_its_referrers_while_moving_other_files() {
        let kit = kit();
        let done = run_review(&kit, true, choosing(Choice::Skip)).unwrap();
        assert!(kit.path("objects/props/crate.render_model").exists());
        assert!(!kit.path("objects/props/crate.model").exists());
        assert_eq!(
            reference(&kit, "levels/test/user.model").as_deref(),
            Some("objects\\props\\crate")
        );
        assert_eq!(
            reference(&kit, "levels/props/crate.model").as_deref(),
            Some("objects\\props\\crate")
        );
        assert_eq!(done.old_to_new_keys.len(), 1);
        assert!(done.moved_folder.is_none());
    }
    #[test]
    fn copy_replace_preserves_recovery_and_only_rewrites_copied_tags() {
        let kit = kit();
        kit.write_mcc("objects/props/nested/shared", "model", |_| {});
        kit.write_mcc("levels/props/nested/shared", "model", |_| {});
        let old = fs::read(kit.path("levels/props/crate.render_model")).unwrap();
        let old_nested = fs::read(kit.path("levels/props/nested/shared.model")).unwrap();
        let done = run_review(&kit, false, |kind| {
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(Choice::Replace),
                apply_remaining: true,
            })
        })
        .unwrap();
        assert_eq!(
            reference(&kit, "objects/props/crate.model").as_deref(),
            Some("objects\\props\\crate")
        );
        assert_eq!(
            reference(&kit, "levels/test/user.model").as_deref(),
            Some("objects\\props\\crate")
        );
        assert_eq!(
            reference(&kit, "levels/props/crate.model").as_deref(),
            Some("levels\\props\\crate")
        );
        let backup = walkdir::WalkDir::new(kit.base.join("recovery"))
            .into_iter()
            .filter_map(Result::ok)
            .find(|e| e.file_name() == "crate.render_model")
            .unwrap();
        assert_eq!(fs::read(backup.path()).unwrap(), old);
        let batches: Vec<_> = fs::read_dir(kit.base.join("recovery"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(
            batches.len(),
            1,
            "one merge must preserve all replacements in one recovery batch"
        );
        assert_eq!(
            fs::read(batches[0].join("files/levels/props/crate.render_model")).unwrap(),
            old
        );
        assert_eq!(
            fs::read(batches[0].join("files/levels/props/nested/shared.model")).unwrap(),
            old_nested
        );
        assert!(done.old_to_new_keys.is_empty());
    }
    #[test]
    fn cancelling_review_leaves_files_and_recovery_untouched() {
        let kit = kit();
        let source = fs::read(kit.path("objects/props/crate.model")).unwrap();
        assert!(
            run_review(&kit, true, |_| None)
                .err()
                .unwrap()
                .contains("cancelled")
        );
        assert_eq!(
            fs::read(kit.path("objects/props/crate.model")).unwrap(),
            source
        );
        assert!(!kit.path("levels/props/crate.model").exists());
        assert!(!kit.base.join("recovery").exists());
    }
    /// A tag remembered under a path that differs from the disk's only in
    /// case (as an earlier move can leave) still "exists" on a case-
    /// insensitive file system, so it was kept, every check after the review
    /// disagreed with the disk, and the review came back forever.
    #[test]
    fn a_stale_remembered_tag_rebuilds_the_review_once_not_forever() {
        let kit = kit();
        let mut entries = kit.entries();
        let mut stale = entries
            .iter()
            .find(|entry| entry.display_path.replace('\\', "/") == "levels/test/user.model")
            .unwrap()
            .clone();
        let TagEntryLocation::LooseFile(path) = &stale.location else {
            unreachable!()
        };
        let shouted = PathBuf::from(path.to_string_lossy().replace("levels", "LEVELS"));
        stale.key = file_entry_key(&shouted);
        stale.location = TagEntryLocation::LooseFile(shouted);
        entries.push(stale);

        let reviews = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let counted = reviews.clone();
        let responder = std::thread::spawn(move || {
            while let Ok(message) = rx.recv() {
                if let WorkerMessage::FolderMergeReview(request) = message {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let _ = request.answer.send(Some(review::MergeAnswer {
                        choice: None,
                        apply_remaining: false,
                    }));
                }
            }
        });
        let result = run_many_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(kit.index()),
            },
            &[(kit.path("objects/props"), kit.path("moved/props"))],
            true,
            FolderJobProgress { tx: &tx, kind: LockKind::Folder, label: "Moving Items" },
            &MergeContext { recovery: Ok(( kit.base.join("recovery"), RecoveryOrigin { source: recovery::RecoverySource::TagsFolder, tags_root: kit.root.clone(), game: Some(kit.game_id()), kit_id: None, kit_name: None, }, )), control: Arc::new(MergeControl::default()), data: None, },
            true,
        );
        drop(tx);
        responder.join().unwrap();
        result.unwrap();
        assert!(
            reviews.load(Ordering::SeqCst) <= 2,
            "asked {} times",
            reviews.load(Ordering::SeqCst)
        );
        assert!(kit.path("moved/props/crate.model").exists());
    }
    #[test]
    fn failed_move_rolls_back_already_rewritten_referrers_and_copied_files() {
        let kit = kit();
        let source = kit.path("objects/props/crate.render_model");
        let original_permissions = fs::metadata(&source).unwrap().permissions();
        let mut readonly = original_permissions.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&source, readonly).unwrap();
        let result = run_review(&kit, true, choosing(Choice::KeepBoth));
        fs::set_permissions(&source, original_permissions).unwrap();
        let error = result.err().expect("read-only source cannot be removed");
        assert!(error.contains("rolled back"), "{error}");
        assert_eq!(
            reference(&kit, "levels/test/user.model").as_deref(),
            Some("objects\\props\\crate")
        );
        assert!(!kit.path("levels/props/crate.model").exists());
        assert!(!kit.path("levels/props/crate (1).render_model").exists());
        assert!(kit.path("objects/props/crate.model").exists());
    }

    #[test]
    fn changed_review_is_rebuilt_before_applying_anything() {
        let kit = kit();
        let source = kit.path("objects/props/new-note.txt");
        let summaries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = summaries.clone();
        run_review(&kit, false, move |kind| {
            if matches!(kind, ReviewKind::Summary { .. })
                && count.fetch_add(1, Ordering::SeqCst) == 0
            {
                fs::write(&source, b"added during review").unwrap();
            }
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(Choice::KeepBoth),
                apply_remaining: false,
            })
        })
        .unwrap();
        assert_eq!(summaries.load(Ordering::SeqCst), 2);
        assert_eq!(
            fs::read(kit.path("levels/props/new-note.txt")).unwrap(),
            b"added during review"
        );
    }

    #[test]
    fn a_new_reference_outside_the_merge_rebuilds_review_and_follows_the_move() {
        let kit = kit();
        let path = kit.write_mcc("elsewhere\\new_user", "model", |_| {});
        let summaries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = summaries.clone();
        let group = group_tag(kit.game, "render_model");
        run_review(&kit, true, move |kind| {
            if matches!(kind, ReviewKind::Summary { .. })
                && count.fetch_add(1, Ordering::SeqCst) == 0
            {
                let mut tag = TagFile::read(&path).unwrap();
                set_reference(&mut tag, "render model", group, "objects\\props\\crate");
                tag.write(&path).unwrap();
            }
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(Choice::KeepBoth),
                apply_remaining: false,
            })
        })
        .unwrap();
        assert_eq!(summaries.load(Ordering::SeqCst), 2);
        assert_eq!(
            reference(&kit, "elsewhere/new_user.model").as_deref(),
            Some("levels\\props\\crate (1)")
        );
    }

    #[test]
    fn a_referrer_content_edit_invalidates_review_even_with_unchanged_metadata() {
        let kit = kit();
        let path = kit.path("levels/test/user.model");
        let summaries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = summaries.clone();
        let group = group_tag(kit.game, "render_model");
        run_review(&kit, true, move |kind| {
            if matches!(kind, ReviewKind::Summary { .. })
                && count.fetch_add(1, Ordering::SeqCst) == 0
            {
                let metadata = fs::metadata(&path).unwrap();
                let mut tag = TagFile::read(&path).unwrap();
                set_reference(&mut tag, "render model", group, "levels_\\props\\crate");
                tag.write(&path).unwrap();
                assert_eq!(fs::metadata(&path).unwrap().len(), metadata.len());
                fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_times(fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
                    .unwrap();
            }
            Some(review::MergeAnswer {
                choice: matches!(kind, ReviewKind::Conflict { .. }).then_some(Choice::KeepBoth),
                apply_remaining: false,
            })
        })
        .unwrap();
        assert_eq!(summaries.load(Ordering::SeqCst), 2);
        assert_eq!(
            reference(&kit, "levels/test/user.model").as_deref(),
            Some("levels_\\props\\crate")
        );
    }
}

#[cfg(test)]
mod gone_subfolder_tests {
    /// A move that left `a` behind in part reports `a\whole`, which went
    /// whole, and not `a\part`, which stayed in part.
    #[test]
    fn a_partial_move_reports_the_folders_that_went_whole() {
        let root = crate::core::test_kits::unique_temp_path("gone-subfolders");
        let _ = std::fs::remove_dir_all(&root);
        let (source, target) = (root.join("a"), root.join("b").join("a"));
        for folder in [source.join("part"), target.join("part"), target.join("whole").join("deep")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        assert_eq!(
            super::gone_subfolders(&source, &target),
            [(source.join("whole"), target.join("whole"))]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
