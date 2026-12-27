//! Renaming, moving and duplicating tags and loose folders, as jobs that
//! rewrite every reference to what moved.

use super::*;
use crate::app::shell::LockKind;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::commit::written_changes;
use crate::app::documents::saving::lexical_normalize_path;
use crate::core::group_folders::TagNaming;
use crate::core::source::{read_entry_if_it_names, store};
use blam_tags::{ChangeCause, TagVersion};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use crate::app::browser::{FilterCache, FolderDateCache};

impl Baboon {
    /// Starts a filesystem refactoring transaction from a captured source snapshot.
    /// Progress and the final replacement tree are applied only through worker messages.
    pub(in crate::app) fn begin_refactor_loose_folder(
        &mut self,
        rel_path: PathBuf,
        label: String,
        move_folder: bool,
    ) {
        // Both write into the kit: a move takes the folder away, a copy adds one.
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        if self.tag_ops.folder_refactor.is_some() {
            self.model.warning("A folder move/copy is already running");
            return;
        }
        if self.model.kits[self.model.active]
            .parsed_tags
            .values()
            .any(|doc| doc.dirty.is_set())
        {
            self.model.warning("Save or close dirty tags before moving/copying folders");
            self.dialogs.open(super::folder_merge_review::SaveBeforeFolderOperation {
                kit: self.model.kit_stamp(), rel_path, label, moving: move_folder, error: None,
            });
            return;
        }
        let Some(root) = self.model.loaded_tags_root() else {
            self.model.warning("Folder move/copy requires a loaded tags folder");
            return;
        };
        let title = if move_folder {
            format!("Move {label} To")
        } else {
            format!("Copy {label} To")
        };
        let source = root.join(&rel_path);
        let Some(destination_parent) = rfd::FileDialog::new()
            .set_title(title)
            .set_directory(source.parent().unwrap_or(&root))
            .pick_folder()
        else {
            return;
        };
        // In any letter case: a folder picker can spell the kit's folder
        // differently from the root it stored (`C:\Halo\tags` against `c:\halo\tags`).
        if !crate::core::tag_key::path_within(
            &lexical_normalize_path(&destination_parent),
            &lexical_normalize_path(&root),
        ) {
            self.picked_outside_kit(&destination_parent, &[source], !move_folder);
            return;
        }
        // Porting a folder's tags to another kit, above, is fine.
        if self.refuse_folder_change(self.model.active) {
            return;
        }
        let job_label = if move_folder {
            format!("Moving {label}")
        } else {
            format!("Copying {label}")
        };
        self.spawn_folder_refactor(
            root,
            rel_path,
            destination_parent,
            None,
            move_folder,
            job_label,
        );
    }

    /// Run the folder move/copy job on a worker, with the progress state that
    /// locks the app set before it starts.
    ///
    /// `new_name` replaces the folder's leaf at the destination; `None` keeps it.
    /// A rename is a move into the folder's own parent with a new leaf.
    pub(in crate::app) fn spawn_folder_refactor(
        &mut self,
        root: PathBuf,
        rel_path: PathBuf,
        destination_parent: PathBuf,
        new_name: Option<String>,
        move_folder: bool,
        job_label: String,
    ) {
        let merge_context = match new_name {
            None => self.new_merge_context(),
            // A rename is never a merge, so it has no review; it still fixes
            // the kit's own scripts.
            Some(_) => super::folder_merge_ops::MergeContext::unreviewed()
                .with_data(self.active_kit_data_folder()),
        };
        // The last import is forgotten once this job begins changing files,
        // not now: most of its refusals come before it touches any.
        self.tag_ops.refactor_apply = Some(merge_context.control.clone());
        let merge_context = Some(merge_context);
        let names = self.model.names().clone();
        let existing_all_entries = self
            .model.source()
            .map(|source| source.all_entries.shared())
            .unwrap_or_default();
        let existing_reverse_dependencies = self
            .model.source()
            .and_then(|source| source.reverse_dependencies.clone());
        let game = self.model.source().and_then(|source| source.game);
        // Routed back to the kit the refactor was started in, not
        // whichever one is focused when it lands.
        let stamp = self.model.kit_stamp();
        let tx = self.tx.clone();
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: LockKind::Folder,
            label: job_label.clone(),
            phase: "Preparing".to_owned(),
            progress: None,
        });
        self.model.info(format!("{job_label}: Preparing"));
        self.spawn_job(
            move || WorkerMessage::FolderRefactorFinished {
                stamp,
                result: run_folder_refactor_job_inner(
                    RefactorSnapshot {
                        root: &root,
                        names: &names,
                        game,
                        all_entries: existing_all_entries,
                        // Copied on the worker, not on the UI thread.
                        reverse_dependencies: existing_reverse_dependencies.map(Arc::unwrap_or_clone),
                    },
                    FolderMove {
                        rel_path: &rel_path,
                        destination_parent: &destination_parent,
                        new_name: new_name.as_deref(),
                        move_folder,
                    },
                    &job_label,
                    merge_context,
                    &tx,
                ),
            },
            move |_| WorkerMessage::FolderRefactorFinished {
                stamp,
                result: Err("Folder move/copy worker crashed".to_owned()),
            },
        );
    }

    /// Open the rename/move dialog for a tag, pre-listing the tags that
    /// reference it (which will be rewritten on apply).
    pub(in crate::app) fn open_rename_tag(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        self.open_name_operation(key, TagNameOperation::Rename);
    }

    pub(in crate::app) fn open_container_duplicate(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        self.open_name_operation(key, TagNameOperation::SaveAsOverlay);
    }

    pub(in crate::app) fn open_duplicate_tag(&mut self, key: &str) {
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        self.open_name_operation(key, TagNameOperation::Duplicate);
    }

    pub(in crate::app) fn open_name_operation(&mut self, key: &str, operation: TagNameOperation) {
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            return;
        };
        let is_new_container = matches!(entry.location, TagEntryLocation::NewContainer { .. });
        let is_container =
            is_new_container || matches!(entry.location, TagEntryLocation::Container { .. });
        let supported = match operation {
            TagNameOperation::Duplicate => {
                // Two writers on one container's UTOC would race, and each
                // validates against a handle the other is invalidating.
                !self.tag_ops.container_write_running(self.model.active_kit_id())
                    && matches!(
                        entry.location,
                        TagEntryLocation::LooseFile(_) | TagEntryLocation::Container { .. }
                    )
            }
            TagNameOperation::Rename => {
                is_container || matches!(entry.location, TagEntryLocation::LooseFile(_))
            }
            // Container tags only: a loose entry would fall through to the
            // loose rename route, so a "Save As" would move the file and
            // rewrite every referrer instead of copying it.
            TagNameOperation::SaveAsOverlay => is_container,
        };
        if !supported {
            self.model.warning(match operation {
                TagNameOperation::Duplicate => {
                    "Only loose-file and Campaign Evolved container tags can be duplicated"
                        .to_owned()
                }
                TagNameOperation::Rename => {
                    "Only loose-folder or container tags can be renamed".to_owned()
                }
                TagNameOperation::SaveAsOverlay => {
                    "Save As is only available for writable tag sources".to_owned()
                }
            });
            return;
        }
        let display = entry.display_path.clone();
        let naming = TagNaming::of(self.model.source_game());
        let (stem, extension) = naming.split(&display);
        let (stem, extension) = (stem.to_owned(), extension.unwrap_or_default().to_owned());
        let leaf = tag_path::name(&stem).to_owned();
        let fixed_parent = tag_path::parent(&stem).unwrap_or_default().to_owned();
        let duplicate_parts = duplicate::duplicate_dialog_parts(&display, naming);
        // Rename keeps the parent fixed. Container Move explicitly opts into
        // editing a whole path; Save As still chooses a copy's destination.
        let whole_path_editable = is_container && operation == TagNameOperation::SaveAsOverlay;
        // Resolved here rather than at apply time, so the text the user reads
        // and the branch that runs come from one answer. It depends on Baboon's
        // ledger, which cannot change while the dialog is open.
        let in_place_pak = if operation == TagNameOperation::Rename {
            let containers = self.model.mounted_containers().unwrap_or_default();
            rename_in_place::container_rename_eligibility(&entry, &containers, &self.tag_ops.created_tags)
                .ok()
                .and_then(|_| match &entry.location {
                    TagEntryLocation::Container { container, .. } => containers
                        .get(*container)
                        .map(|target| target.chunk_label.clone()),
                    _ => None,
                })
        } else {
            None
        };
        let name = match operation {
            TagNameOperation::Duplicate => duplicate_parts.prefill.clone(),
            TagNameOperation::Rename | TagNameOperation::SaveAsOverlay => {
                if whole_path_editable {
                    stem
                } else {
                    leaf
                }
            }
        };
        let (referrers, referrers_unavailable) = match self.model.references_to_entry(&entry) {
            Some(list) => (
                list.iter().map(|e| e.display_path.clone()).collect(),
                false,
            ),
            None => (Vec::new(), true),
        };
        self.dialogs.open(RenameTagState {
            scripts: None,
            kit: self.model.active_kit_id(),
            key: entry.key,
            old_display: display,
            extension: if operation == TagNameOperation::Duplicate {
                duplicate_parts.extension
            } else {
                extension
            },
            operation,
            new_path_input: name,
            fixed_parent: if operation == TagNameOperation::Duplicate {
                duplicate_parts.fixed_parent
            } else {
                fixed_parent
            },
            // Duplicate and Rename start with the name selected, so typing replaces it.
            focus_input: matches!(operation, TagNameOperation::Duplicate)
                || (operation == TagNameOperation::Rename && !whole_path_editable),
            referrers,
            referrers_unavailable,
            is_container,
            is_new_container,
            whole_path_editable,
            in_place_pak,
        });
    }

    /// Apply the active name operation. Duplicate is routed to its own
    /// non-destructive copy/confirmation workflow; Rename and SaveAsOverlay
    /// retain their established paths below.
    /// `ctx` is only needed by the in-place container route, which starts a
    /// worker and has to ask for a repaint when it finishes.
    pub(in crate::app) fn begin_rename_tag(&mut self, ctx: &egui::Context) {
        // Everything below resolves against the active kit's tags root or
        // container set, so return to the workspace the dialog was opened for.
        // A closed workspace drops the rename rather than moving a file in
        // whichever game is focused now.
        let Some(kit) = self.dialogs.get::<RenameTagState>().map(|state| state.kit) else {
            return;
        };
        if !self.focus_navigation_kit(kit) {
            self.dialogs.close::<RenameTagState>();
            self.model.warning("The workspace this rename came from is closed");
            return;
        }
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        let Some((
            key,
            old_display,
            new_name_raw,
            operation,
            is_container,
            is_new_container,
            whole_path_editable,
            in_place_pak,
        )) = self.dialogs.get::<RenameTagState>().map(|s| {
            (
                s.key.clone(),
                s.old_display.clone(),
                s.new_path_input.clone(),
                s.operation,
                s.is_container,
                s.is_new_container,
                s.whole_path_editable,
                s.in_place_pak.clone(),
            )
        })
        else {
            return;
        };
        if matches!(operation, TagNameOperation::Duplicate) {
            self.begin_duplicate_tag();
            return;
        }
        let new_name = new_name_raw.trim().to_owned();
        if new_name.is_empty() {
            self.model.warning("Enter a new tag name");
            return;
        }
        // Only Move and destination-copy dialogs accept a relative path.
        if !whole_path_editable && tag_path::from_input(&new_name).contains(tag_path::SEPARATOR) {
            self.model.warning("Enter a name only; use Move to choose a folder");
            return;
        }
        if self.model.keeps_group_folders(self.model.active) {
            if let Err(error) = crate::core::group_folders::check_name(&new_name) {
                self.model.warning(error);
                return;
            }
        } else if new_name.contains('.') {
            self.model.warning("Enter a name without an extension");
            return;
        }
        let new_rel = if whole_path_editable {
            normalize_container_tag_rel(&new_name)
        } else if is_new_container {
            // Lowercased as New Tag, Move and Save As give it, and as a mount
            // shows container paths; a change of case alone then lands on
            // the same tag rather than re-registering it under a new key.
            normalize_container_tag_rel(&tag_path::join(tag_path::parent(&old_display).unwrap_or(""), &new_name))
        } else {
            tag_path::join(tag_path::parent(&old_display).unwrap_or(""), &new_name)
        };

        // A brand-new tag has no container to override — it exists only as the
        // open document, so both rename and duplicate are in-memory edits.
        if is_new_container {
            self.dialogs.close::<RenameTagState>();
            match self.apply_new_container_rename(
                &key,
                &new_rel,
                matches!(operation, TagNameOperation::SaveAsOverlay),
            ) {
                Ok(message) => self.model.info(message),
                Err(error) => self.model.error(error),
            }
            return;
        }

        // A tag Baboon put in a pak is moved inside that pak, which is what
        // "rename" ought to have meant all along. Only Baboon's own: moving one
        // the game shipped would take it out from under everything referencing
        // it, and the pak format cannot forward those references — see
        // `container_rename_eligibility`. Everything else keeps the overlay
        // route, which copies rather than moves and so breaks nothing.
        // The dialog stays open through the checks; the in-place route closes
        // it once every refusal has passed, so a refused path is not lost.
        if in_place_pak.is_some() {
            self.begin_container_rename_in_place(&key, &new_rel, &ctx.clone());
            return;
        }

        // Container tags: write an override container (rename adds a redirect,
        // duplicate does not) instead of moving a loose file.
        if is_container {
            self.dialogs.close::<RenameTagState>();
            if matches!(operation, TagNameOperation::SaveAsOverlay) {
                match self.save_container_tag_as_copy(&key, &new_rel) {
                    Ok(message) => self.model.info(message),
                    Err(message) => self.model.error(message),
                }
                return;
            }
            // A rename: the new tag plus a redirect from the old package.
            self.begin_export_container_override(&key, &new_rel, true);
            return;
        }

        // Loose folder: move the file on disk + rewrite references.
        if self.tag_ops.folder_refactor.is_some() {
            self.model.warning("A move/rename is already running");
            return;
        }
        if self.model.kits[self.model.active]
            .parsed_tags
            .values()
            .any(|doc| doc.dirty.is_set())
        {
            self.model.warning("Save or close dirty tags before renaming");
            return;
        }
        let Some(root) = self.model.loaded_tags_root() else {
            self.model.warning("Rename requires a loaded tags folder");
            return;
        };
        let Some(entry) = self.model.entry_for_key(&key).cloned() else {
            self.model.warning("Tag no longer exists");
            return;
        };
        self.dialogs.close::<RenameTagState>();
        self.start_tag_rename_job(root, entry, new_rel, LockKind::Rename, "Renaming tag");
    }

    /// Moves the tag at `key` to another folder. A tag inside a pak opens the
    /// rename dialog with its whole path editable (a move there is a rename to
    /// a different parent); a loose tag asks for a destination folder in this
    /// kit and starts a rename job that rewrites every reference to it.
    pub(in crate::app) fn begin_move_tag(&mut self, key: &str) {
        // Every branch writes into the kit; the container one is refused again
        // by the rename it opens.
        if self.refuse_read_only_edit(self.model.active) {
            return;
        }
        // Nothing inside a pak has a folder to browse to, so the folder picker
        // below has nothing to show either way. Both container cases edit the
        // whole path in the rename dialog instead: for a brand-new tag that is
        // an in-memory edit, and for one already written it is a move inside
        // the pak that holds it — the same primitive as a rename, since a move
        // *is* a rename to a different parent.
        if matches!(
            self.model.entry_for_key(key).map(|entry| &entry.location),
            Some(TagEntryLocation::NewContainer { .. } | TagEntryLocation::Container { .. })
        ) {
            self.open_rename_tag(key);
            if let Some(state) = self.dialogs.get_mut::<RenameTagState>()
                && state.key == key && state.is_container
            {
                state.whole_path_editable = true;
                state.new_path_input = tag_path::without_extension(&state.old_display).to_owned();
            }
            return;
        }
        if self.tag_ops.folder_refactor.is_some() {
            self.model.warning("A move/rename is already running");
            return;
        }
        if self.model.kits[self.model.active]
            .parsed_tags
            .values()
            .any(|doc| doc.dirty.is_set())
        {
            self.model.warning("Save or close dirty tags before moving");
            return;
        }
        let Some(root) = self.model.loaded_tags_root() else {
            self.model.warning("Move requires a loaded tags folder");
            return;
        };
        let Some(entry) = self.model.entry_for_key(key).cloned() else {
            self.model.warning("Tag no longer exists");
            return;
        };
        let TagEntryLocation::LooseFile(path) = &entry.location else {
            self.model.warning("Only loose-folder tags can be moved");
            return;
        };
        let Some(destination_parent) = rfd::FileDialog::new()
            .set_title("Move Tag To")
            .set_directory(path.parent().unwrap_or(&root))
            .pick_folder()
        else {
            return;
        };
        let destination_parent = lexical_normalize_path(&destination_parent);
        // In any letter case, as the folder Move/Copy checks. The root is
        // normalized for the comparison only: the job keeps it as the kit
        // gave it, which is how every key of the kit is spelled.
        let Some(folder_rel) =
            crate::core::tag_key::path_relative_to(&destination_parent, &lexical_normalize_path(&root))
        else {
            self.picked_outside_kit(&destination_parent, std::slice::from_ref(path), false);
            return;
        };
        let folder_rel = tag_path::relative_tag_path(&folder_rel);
        let naming = TagNaming::of(self.model.source_game());
        let stem = naming.split(tag_path::name(&entry.display_path)).0;
        let new_rel = tag_path::join(&folder_rel, stem);
        if let Err(error) = naming.check_file(&new_rel, entry.group_tag) {
            self.model.warning(error);
            return;
        }
        self.start_tag_rename_job(root, entry, new_rel, LockKind::Move, "Moving tag");
    }

    pub(in crate::app) fn start_tag_rename_job(
        &mut self,
        root: PathBuf,
        entry: TagEntry,
        new_rel: String,
        kind: LockKind,
        job_label: &str,
    ) {
        let names = self.model.names().clone();
        let game = self.model.source().and_then(|source| source.game);
        let all_entries = self
            .model.source()
            .map(|source| source.all_entries.shared())
            .unwrap_or_default();
        let reverse_dependencies = self
            .model.source()
            .and_then(|source| source.reverse_dependencies.clone());
        // Routed back to the kit the refactor was started in, not
        // whichever one is focused when it lands.
        let stamp = self.model.kit_stamp();
        let tx = self.tx.clone();
        let job_label = job_label.to_owned();
        let context = super::folder_merge_ops::MergeContext::unreviewed()
            .with_data(self.active_kit_data_folder());
        // A new file operation: the last import can no longer be undone once
        // it begins changing files, which is after its checks (see
        // `refactor_apply`).
        self.tag_ops.refactor_apply = Some(context.control.clone());
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind,
            label: job_label.clone(),
            phase: "Preparing".to_owned(),
            progress: None,
        });
        self.model.info(format!("{job_label}: Preparing"));
        self.spawn_job(
            move || WorkerMessage::FolderRefactorFinished {
                stamp,
                result: run_tag_rename_job_with(
                    RefactorSnapshot {
                        root: &root,
                        names: &names,
                        game,
                        all_entries,
                        // Copied on the worker, not on the UI thread.
                        reverse_dependencies: reverse_dependencies.map(Arc::unwrap_or_clone),
                    },
                    &context,
                    &entry,
                    &new_rel,
                    kind,
                    job_label,
                    &tx,
                ),
            },
            move |_| WorkerMessage::FolderRefactorFinished {
                stamp,
                result: Err("Tag move worker crashed".to_owned()),
            },
        );
    }
}

#[derive(Default)]
pub(in crate::app) struct ReferenceRewriteResult {
    pub(super) references_changed: usize,
    pub(super) tags_changed: usize,
    pub(super) changed_keys: Vec<String>,
    /// Tags that hold a reference to rewrite but could not be read, parsed or
    /// written, with why: `(display path, reason)`. They still point at the
    /// old path.
    failed: Vec<(String, String)>,
}

/// Terminal lines naming each tag a reference rewrite could not update.
pub(in crate::app) fn rewrite_failure_lines(failed: &[(String, String)]) -> Vec<String> {
    if failed.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "Warning: {} tag(s) could not be updated and may still reference the old path:",
        failed.len()
    )];
    lines.extend(
        failed
            .iter()
            .map(|(path, reason)| format!("Warning: not updated: {path} ({reason})")),
    );
    lines
}

/// The kit as a refactor job starts from: its tags folder, names and game,
/// every entry and the reverse-dependency index, captured on the UI thread
/// and handed to the worker. The entries and index are taken, since the job
/// returns them updated.
pub(in crate::app) struct RefactorSnapshot<'a> {
    pub(in crate::app) root: &'a Path,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) game: Option<GameId>,
    /// Shared with the source it was taken from, not copied; a worker that
    /// changes it takes its own copy then (see [`merge_refactored_entries`]).
    pub(in crate::app) all_entries: Arc<Vec<TagEntry>>,
    pub(in crate::app) reverse_dependencies: Option<TagDependencies>,
}

/// Which folder a folder refactor moves or copies, and where to.
#[derive(Clone, Copy)]
pub(in crate::app) struct FolderMove<'a> {
    /// The folder, relative to the tags folder.
    pub(in crate::app) rel_path: &'a Path,
    /// The folder it goes into.
    pub(in crate::app) destination_parent: &'a Path,
    /// Its new name, if it is renamed on the way.
    pub(in crate::app) new_name: Option<&'a str>,
    /// Moved rather than copied.
    pub(in crate::app) move_folder: bool,
}

/// Rename/move a SINGLE tag and rewrite every reference to it, mirroring
/// [`run_folder_refactor_job_inner`] for one file with an explicit new relative
/// path (no extension). Reuses the same reference-rewrite + key-remap machinery
/// and returns a [`FolderRefactorFinished`] so the existing finish handler
/// applies the in-memory update.
///
/// `data` is the kit's data folder (for its scripts), as its layout chooses;
/// `None` is the one beside the tags folder.
#[cfg(test)]
pub(in crate::app) fn run_tag_rename_job_in(
    snapshot: RefactorSnapshot<'_>,
    data: Option<PathBuf>,
    entry: &TagEntry,
    new_rel: &str,
    kind: LockKind,
    job_label: String,
    tx: &Sender<WorkerMessage>,
) -> Result<FolderRefactorFinished, String> {
    let context = super::folder_merge_ops::MergeContext::unreviewed().with_data(data);
    run_tag_rename_job_with(snapshot, &context, entry, new_rel, kind, job_label, tx)
}

/// [`run_tag_rename_job_in`] under `context`, whose control the job marks as
/// applying just before it changes the first file, so the caller can tell a
/// refusal that changed nothing from a move that began.
pub(in crate::app) fn run_tag_rename_job_with(
    snapshot: RefactorSnapshot<'_>,
    context: &super::folder_merge_ops::MergeContext,
    entry: &TagEntry,
    new_rel: &str,
    kind: LockKind,
    job_label: String,
    tx: &Sender<WorkerMessage>,
) -> Result<FolderRefactorFinished, String> {
    let RefactorSnapshot {
        root,
        names,
        game,
        all_entries: all_entries_before,
        reverse_dependencies: existing_reverse_dependencies,
    } = snapshot;
    let label = job_label;
    send_folder_refactor_progress(tx, kind, &label, "Preparing", None);
    // The root and the tag's path as the kit spells them, never normalized:
    // the new key is built from them, and has to be the key the next scan
    // makes (see `core::tag_key`). Path comparisons go by component, which
    // passes over `.` and separator spelling anyway.
    let root = root.to_path_buf();

    let TagEntryLocation::LooseFile(old_path) = &entry.location else {
        return Err("Only loose-folder tags can be renamed".to_owned());
    };
    let old_path = old_path.clone();
    if !old_path.is_file() {
        return Err(format!("Source tag not found: {}", old_path.display()));
    }
    let naming = TagNaming::of(game);
    let extension = match naming {
        TagNaming::GroupFolder => "",
        TagNaming::Extension => old_path
            .extension()
            .and_then(|ext| ext.to_str())
            .ok_or_else(|| "Tag file has no extension".to_owned())?,
    };

    // Compute the destination absolute path from the (extension-less) new rel.
    if new_rel
        .split(tag_path::SEPARATOR)
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("Destination path is not a valid relative path".to_owned());
    }
    naming.check_file(new_rel, entry.group_tag)?;
    // No `.` or `..` segment (refused above), so nothing to normalize.
    let new_path = tag_path::resolve_tag_path(&root, new_rel, extension);
    if !new_path.starts_with(&root) {
        return Err("Destination escapes the tags folder".to_owned());
    }
    if new_path == old_path {
        return Err("New path is the same as the current one".to_owned());
    }
    // Tag paths ignore case, so a change of case alone renames nothing: no
    // reference would change. Refused by name, as a folder rename is, rather
    // than left to the file system — a case-insensitive one refuses it only
    // because the destination "exists" (it is the tag itself), and a
    // case-sensitive one would go ahead and rewrite every referrer.
    if new_path
        .to_string_lossy()
        .eq_ignore_ascii_case(&old_path.to_string_lossy())
    {
        return Err(
            "Tag paths ignore case, so changing only the case would not change any reference"
                .to_owned(),
        );
    }
    if new_path.exists() {
        return Err(format!(
            "A tag already exists at the destination: {}",
            new_path.display()
        ));
    }
    if !all_entries_before.is_empty()
        && !all_entries_before.iter().any(|current| current.key == entry.key && current.group_tag == entry.group_tag)
    {
        return Err("The source tag changed or disappeared; refresh the browser and try again".into());
    }
    // Journalled like every bulk operation: a referrer or script that can't
    // be rewritten undoes the move.
    super::folder_merge_ops::run_reviewed_move(
        RefactorSnapshot {
            root: &root,
            names,
            game,
            all_entries: all_entries_before,
            reverse_dependencies: existing_reverse_dependencies,
        },
        old_path,
        new_path,
        FolderJobProgress { tx, kind, label: &label },
        context,
    )
}

#[derive(Default)]
pub(in crate::app) struct RefactorIndexChanges {
    pub(in crate::app) removed: Vec<String>,
    pub(in crate::app) touched: HashSet<String>,
}

/// The loose folder `source`'s entries and reverse-dependency index brought
/// up to date with its files before a refactor: `existing` (or the saved
/// index) refreshed, and every tag that changed since `previous_entries`
/// reread. Refused for any other kind of source.
pub(in crate::app) fn prepare_refactor_index(
    source: &TagSource,
    names: &TagNameIndex,
    previous_entries: &[TagEntry],
    existing: Option<TagDependencies>,
    report: FolderJobProgress<'_>,
    cancelled: &(impl Fn() -> bool + Sync),
) -> Result<(Vec<TagEntry>, TagDependencies, RefactorIndexChanges), String> {
    let FolderJobProgress { tx, kind, label } = report;
    let (Some(root), game) = (source.loose_root(), source.game()) else {
        return Err("Moving, copying and deleting tags needs a loose tags folder".into());
    };
    if cancelled() {
        return Err("Folder operation cancelled; no files changed".into());
    }
    send_folder_refactor_progress(tx, kind, label, "Checking tag index for changes", None);
    let mut index = existing
        .or_else(|| {
            game.and_then(|game| {
                crate::core::source::load_reverse_dependency_index(game.as_str(), root)
            })
        })
        .unwrap_or_default();
    let mut changes = RefactorIndexChanges::default();
    let mut entries = if let Some(game) = game {
        let refresh = crate::core::source::refresh_entry_index_with_progress(
            game.as_str(),
            root,
            names,
            &|progress| {
                if cancelled() {
                    return Err(anyhow::anyhow!(
                        "Folder operation cancelled; no files changed"
                    ));
                }
                if progress.processed % 100 == 0 || progress.processed == progress.total {
                    let phase = if progress.total == 0 {
                        format!("Finding tag files: {} found", progress.processed)
                    } else {
                        format!(
                            "Checking tag index: {}/{} files",
                            progress.processed, progress.total
                        )
                    };
                    send_folder_refactor_progress(
                        tx,
                        kind,
                        label,
                        &phase,
                        (progress.total > 0)
                            .then_some(progress.processed as f32 / progress.total as f32),
                    );
                }
                Ok(())
            },
        )
        .map_err(|error| format!("Could not verify the tag index: {error}"))?;
        changes
            .touched
            .extend(refresh.touched_entries().map(|entry| entry.key.clone()));
        changes.removed = refresh.removed_keys;
        refresh.entries
    } else {
        let entries = scan_folder_subtree_entries(root, Path::new(""), names)
            .map_err(|error| error.to_string())?;
        changes
            .touched
            .extend(entries.iter().map(|entry| entry.key.clone()));
        entries
    };
    // Refresh skips locked files. A previously known tag that still exists
    // must remain a rewrite candidate, rather than looking safely deleted.
    // Compared ignoring case: a remembered tag spelled differently from the
    // refreshed one is the same file, not one the refresh missed.
    let current_keys: HashSet<_> = entries
        .iter()
        .map(|entry| crate::core::tag_key::key_identity(&entry.key))
        .collect();
    for entry in previous_entries
        .iter()
        .filter(|entry| !current_keys.contains(&crate::core::tag_key::key_identity(&entry.key)))
    {
        if let TagEntryLocation::LooseFile(path) = &entry.location
            && path.try_exists().unwrap_or(true)
        {
            entries.push(entry.clone());
            changes.touched.insert(entry.key.clone());
        }
    }
    entries.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
    let keys: HashSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
    changes.removed.retain(|key| !keys.contains(key.as_str()));
    changes.removed.extend(
        previous_entries
            .iter()
            .filter(|entry| !keys.contains(entry.key.as_str()))
            .map(|entry| entry.key.clone()),
    );
    changes.removed.extend(
        index
            .tag_keys()
            .filter(|key| !keys.contains(key))
            .map(str::to_owned),
    );
    changes.removed.sort();
    changes.removed.dedup();
    for key in &changes.removed {
        index.clear_tag(key);
    }
    for entry in &entries {
        if !index.contains_tag(&entry.key) {
            changes.touched.insert(entry.key.clone());
        }
    }
    let touched: Vec<_> = entries
        .iter()
        .filter(|entry| changes.touched.contains(&entry.key))
        .collect();
    let mut read = Vec::with_capacity(touched.len());
    for (number, entry) in touched.iter().enumerate() {
        if cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        if number % 50 == 0 {
            send_folder_refactor_progress(
                tx,
                kind,
                label,
                &format!(
                    "Refreshing dependency records {}/{}",
                    number + 1,
                    touched.len()
                ),
                None,
            );
        }
        match read_entry_dependencies(source, entry) {
            Ok(deps) => read.push((entry.key.clone(), deps)),
            Err(error) => {
                index.clear_tag(&entry.key);
                let _ = tx.send(WorkerMessage::TerminalLine(format!(
                    "Warning: could not refresh references for {}: {error}; checking this tag during the rewrite", entry.display_path,
                )));
            }
        }
    }
    if cancelled() {
        return Err("Folder operation cancelled; no files changed".into());
    }
    index.set_many(read);
    Ok((entries, index, changes))
}

/// Persistence belongs to the refactor worker. Existing caches receive one
/// atomic batch of changed rows; only a missing cache needs a full snapshot.
pub(in crate::app) fn persist_refactor_indexes(
    root: &Path,
    game: Option<GameId>,
    entries: &[TagEntry],
    index: Option<&TagDependencies>,
    changes: &RefactorIndexChanges,
    tx: &Sender<WorkerMessage>,
) {
    let Some(game) = game else { return; };
    let changed: Vec<_> = entries.iter().filter(|entry| changes.touched.contains(&entry.key)).cloned().collect();
    let result = (|| -> anyhow::Result<()> {
        if let Some(index) = index
            && crate::core::source::patch_refactor_indexes(game.as_str(), root, &changes.removed, &changed, index)?
        { return Ok(()); }
        // No entry list means a kit whose tags were never all listed, not a
        // kit with no tags. Saved, an empty list would load back as a
        // complete index of nothing.
        if entries.is_empty() {
            return Ok(());
        }
        crate::core::source::save_entry_index(game.as_str(), root, entries)?;
        if let Some(index) = index {
            crate::core::source::save_reverse_dependency_index(game.as_str(), root, index)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = tx.send(WorkerMessage::TerminalLine(format!("Warning: could not save refactor indexes: {error:#}")));
    }
}

pub(in crate::app) fn run_folder_refactor_job_inner(
    snapshot: RefactorSnapshot<'_>,
    folder: FolderMove<'_>,
    label: &str,
    merge_context: Option<super::folder_merge_ops::MergeContext>,
    tx: &Sender<WorkerMessage>,
) -> Result<FolderRefactorFinished, String> {
    // A folder job, whichever way it was asked for.
    let kind = LockKind::Folder;
    let RefactorSnapshot {
        root,
        names,
        game,
        all_entries: existing_all_entries,
        reverse_dependencies: existing_reverse_dependencies,
    } = snapshot;
    let FolderMove { rel_path, destination_parent, new_name, move_folder } = folder;
    send_folder_refactor_progress(tx, kind, label, "Preparing", None);
    if TagNaming::of(game) == TagNaming::GroupFolder {
        return Err(crate::core::group_folders::GROUP_FOLDER_MESSAGE.to_owned());
    }
    // The root as the kit spells it, never normalized: every key this job
    // hands back is built from it, and has to be the key the next scan makes
    // (see `core::tag_key`). Only the relative parts are normalized.
    let root = root.to_path_buf();
    let source_rel = lexical_normalize_path(&validate_relative_folder_path(rel_path)?);
    let source = root.join(&source_rel);
    if !source.is_dir() {
        return Err(format!("Folder not found: {}", source.display()));
    }
    // Rebased onto the root as stored, so a picker that spelled the kit's
    // folder in another letter case still compares equal to `source` below.
    let destination_parent = crate::core::tag_key::path_relative_to(
        &lexical_normalize_path(destination_parent),
        &lexical_normalize_path(&root),
    )
        .map(|relative| root.join(relative))
        .ok_or_else(|| "Choose a destination inside the loaded tags folder".to_owned())?;
    let folder_name = source
        .file_name()
        .ok_or_else(|| "Cannot move/copy the tags root itself".to_owned())?;
    let folder_name = match new_name {
        Some(name) => std::ffi::OsStr::new(name),
        None => folder_name,
    };
    let destination = destination_parent.join(folder_name);
    if destination == source {
        return Err("Source and destination are the same folder".to_owned());
    }
    if destination.starts_with(&source) {
        return Err("Cannot move/copy a folder into itself".to_owned());
    }
    let resolved_root = crate::core::recovery::resolved_path(&root)?;
    let resolved_source = crate::core::recovery::resolved_path(&source)?;
    let resolved_destination = crate::core::recovery::resolved_path(&destination)?;
    if !resolved_source.starts_with(&resolved_root)
        || !resolved_destination.starts_with(&resolved_root)
    {
        return Err("Choose folders inside the loaded tags folder; links cannot escape it".into());
    }
    if resolved_destination == resolved_source || resolved_destination.starts_with(&resolved_source)
    {
        return Err("Cannot move/copy a folder into itself".into());
    }
    if new_name.is_none() {
        let actual_destination =
            crate::core::folder_merge::matching_path(&destination)?.unwrap_or(destination.clone());
        if actual_destination.exists() {
            let resolved_destination = crate::core::recovery::resolved_path(&actual_destination)?;
            if !resolved_destination.starts_with(&resolved_root) {
                return Err(
                    "Choose folders inside the loaded tags folder; links cannot escape it".into(),
                );
            }
            if resolved_source.starts_with(&resolved_destination) {
                return Err("Cannot merge folders that contain one another".into());
            }
            let context = merge_context.ok_or("Folder merging requires an interactive review")?;
            return super::folder_merge_ops::run(
                RefactorSnapshot {
                    root: &root,
                    names,
                    game,
                    all_entries: existing_all_entries,
                    reverse_dependencies: existing_reverse_dependencies,
                },
                source,
                actual_destination,
                move_folder,
                FolderJobProgress { tx, kind, label },
                &context,
            );
        }
    }
    if move_folder {
        // Tag paths ignore case, so a sibling differing only in case is a
        // conflict too: both folders would claim the same references.
        if crate::core::folder_merge::matching_path(&destination)?.is_some() {
            return Err(format!(
                "Destination already exists: {}",
                destination.display()
            ));
        }
        if new_name.is_some()
            && scan_folder_subtree_entries(&root, &source_rel, names)
                .map_err(|e| e.to_string())?
                .is_empty()
        {
            return Err("No tags found in that folder".into());
        }
        // Journalled like every bulk operation: a referrer or script that
        // can't be rewritten undoes the whole move.
        let context =
            merge_context.unwrap_or_else(super::folder_merge_ops::MergeContext::unreviewed);
        return super::folder_merge_ops::run_reviewed_move(
            RefactorSnapshot {
                root: &root,
                names,
                game,
                all_entries: existing_all_entries,
                reverse_dependencies: existing_reverse_dependencies,
            },
            source,
            destination,
            FolderJobProgress { tx, kind, label },
            &context,
        );
    }
    if crate::core::folder_merge::matching_path(&destination)?.is_some() {
        return Err(format!(
            "Destination already exists: {}",
            destination.display()
        ));
    }
    // The established no-conflict copy has no review. Applying begins now,
    // after the last refusal, so a refused copy reads as having changed
    // nothing.
    if let Some(context) = &merge_context {
        if context.control.cancelled() {
            return Err("Folder operation cancelled; no files changed".into());
        }
        context.control.begin_apply()?;
    }

    // A copy leaves the originals alone: a reference left unrewritten in a
    // copied tag still names the original, which still exists.
    send_folder_refactor_progress(tx, kind, label, "Scanning selected folder", None);
    let old_entries =
        scan_folder_subtree_entries(&root, &source_rel, names).map_err(|e| e.to_string())?;
    let rewrites =
        build_folder_reference_rewrites(&root, &source, &destination, &old_entries, names);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let new_entries = transform_folder_entries(&root, &source, &old_entries, &destination);
    copy_new_folder_progress(&source, &destination, label, tx)?;
    // The destination did not exist before the copy, so removing it takes
    // back everything after this point too.
    let made = [destination.clone()];
    let lines = vec![format!(
        "Copied folder: {} -> {}",
        tag_path::relative_tag_path(source.strip_prefix(&root).unwrap_or(&source)),
        tag_path::relative_tag_path(destination.strip_prefix(&root).unwrap_or(&destination)),
    )];
    finish_copy(
        CopyFinish {
            root: &root,
            game,
            label,
            rewrites: &rewrites,
            old_entries,
            new_entries,
            existing_entries: existing_all_entries,
            existing_index: existing_reverse_dependencies,
            lines,
        },
        &made,
        tx,
    )
}

/// Give the tag at `entry`, just copied from the file `from`, the name of its
/// new file. Only a 1999 tag holds its name, in its header; the engine writes
/// it there as it saves, and refuses one that doesn't fit.
pub(in crate::app) fn take_file_name(source: &TagSource, entry: &TagEntry, from: &Path) -> Result<(), String> {
    let TagEntryLocation::LooseFile(path) = &entry.location else {
        return Ok(());
    };
    if TagNaming::of(source.game()) == TagNaming::Extension || path.file_name() == from.file_name() {
        return Ok(());
    }
    let failed = |error: &dyn std::fmt::Display| format!("Could not name {}: {error}", path.display());
    let tag = crate::core::source::read_entry(source, entry).map_err(|error| failed(&error))?;
    crate::core::fs_atomic::save_tag(&tag, path).map_err(|error| failed(&error))
}

/// What a copy hands [`finish_copy`] once its files are in place.
struct CopyFinish<'a> {
    root: &'a Path,
    game: Option<GameId>,
    label: &'a str,
    /// Each copied tag's old reference path to its copy's.
    rewrites: &'a HashMap<(u32, String), String>,
    /// The copied tags, and their copies, in the same order.
    old_entries: Vec<TagEntry>,
    new_entries: Vec<TagEntry>,
    /// The kit's entries and reverse-dependency index as the job started.
    existing_entries: Arc<Vec<TagEntry>>,
    existing_index: Option<TagDependencies>,
    /// What was copied where, ahead of the counts in the terminal.
    lines: Vec<String>,
}

/// The second half of every loose copy, once its files are in place: point
/// the copies at each other, rebuild the tree, add the copies to the entry
/// list and the reverse-dependency index, persist both, and report.
///
/// A failure removes `made` (what the copy created) and says whether
/// anything was left: only the copies were written, so taking them away
/// undoes it all. With no index in memory the one on disk is loaded, as the
/// kit load does; an empty entry list stays empty rather than becoming a
/// list of the copies alone.
fn finish_copy(
    copy: CopyFinish<'_>,
    made: &[PathBuf],
    tx: &Sender<WorkerMessage>,
) -> Result<FolderRefactorFinished, String> {
    let CopyFinish {
        root,
        game,
        label,
        rewrites,
        old_entries,
        new_entries,
        existing_entries,
        existing_index,
        mut lines,
    } = copy;
    let undo = |error: String| take_back_copy(&error, made);
    send_folder_refactor_progress(tx, LockKind::Folder, label, "Rewriting copied references", None);
    let definitions_root = locate_definitions_root();
    let dependency_schema_path = game
        .map(|game| crate::core::bundled::dependency_schema_path(&definitions_root, game.as_str()))
        .filter(|path| path.is_file());
    let rewrite_source = TagSource::LooseFolder {
        root: root.to_owned(),
        game,
        definitions_root,
    };
    for (old, new) in old_entries.iter().zip(&new_entries) {
        if let TagEntryLocation::LooseFile(from) = &old.location {
            take_file_name(&rewrite_source, new, from).map_err(undo)?;
        }
    }
    let rewrite_result = rewrite_references_in_entries(
        &rewrite_source,
        &new_entries,
        rewrites,
        LockKind::Folder,
        label,
        tx,
        dependency_schema_path.as_deref(),
    )
    .map_err(undo)?;

    send_folder_refactor_progress(tx, LockKind::Folder, label, "Refreshing browser", None);
    let tree = crate::core::source::build_folder_directory_tree(root).map_err(|e| undo(e.to_string()))?;
    let all_entries = if existing_entries.is_empty() {
        Vec::new()
    } else {
        merge_refactored_entries(existing_entries, &old_entries, &new_entries, false)
    };
    let mut reverse_dependencies = existing_index.or_else(|| {
        game.and_then(|game| crate::core::source::load_reverse_dependency_index(game.as_str(), root))
    });
    if let Some(index) = reverse_dependencies.as_mut() {
        refresh_reverse_dependency_index_after_refactor(
            index,
            &rewrite_source,
            false,
            &old_entries,
            &new_entries,
            &rewrite_result.changed_keys,
            &all_entries,
        );
    }
    let mut index_changes = RefactorIndexChanges::default();
    index_changes.touched.extend(new_entries.iter().map(|entry| entry.key.clone()));
    index_changes.touched.extend(rewrite_result.changed_keys.iter().cloned());
    // Only the copies were rewritten, so they are all that changed.
    let copies = new_entries.iter().filter_map(|entry| file_key_path(&entry.key)).map(Path::to_path_buf);
    let changes = changes_of_job(&rewrite_source, copies, ChangeCause::Import);
    persist_refactor_indexes(root, game, &all_entries, reverse_dependencies.as_ref(), &index_changes, tx);

    let ReferenceRewriteResult { references_changed, tags_changed, failed, .. } = rewrite_result;
    let mut status = format!(
        "Copied {} tag(s), updated {references_changed} reference(s) in {tags_changed} tag(s)",
        new_entries.len(),
    );
    if !failed.is_empty() {
        let _ = write!(status, "; {} tag(s) could NOT be updated and may still reference the old path (see terminal)",
            failed.len());
    }
    lines.push(format!("Updated {references_changed} reference(s) in {tags_changed} tag(s)"));
    lines.extend(rewrite_failure_lines(&failed));
    Ok(FolderRefactorFinished {
        status,
        lines,
        tree,
        all_entries,
        reverse_dependencies,
        old_to_new_keys: HashMap::new(),
        changes,
        moved: false,
        moved_folders: Vec::new(),
        moved_folder: None,
    })
}

/// What the app is told of the `files` a job wrote or took away, each at the
/// version it has now. One look at the disk per file, so the job's worker
/// asks for it.
pub(super) fn changes_of_job(
    source: &TagSource,
    files: impl IntoIterator<Item = PathBuf>,
    cause: ChangeCause,
) -> Vec<ChangedTag> {
    let files: Vec<PathBuf> = files.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
    written_changes(&store::tag_kit(source, &locate_definitions_root()), &files, cause)
}

/// Copy items picked in the browser, each `(source, target)` a file or
/// folder, when nothing is in the way of any target. A copy changes no
/// reference outside what it copies, so only the copied tags are read: the
/// rest of the kit is neither scanned nor checked. Copies that name each
/// other are repointed at each other; a reference to anything else still
/// names the original, which stays. `None` when a target is taken (or a
/// tag isn't known), for the reviewed copy to handle.
///
/// The snapshot's entries and index are taken only once the quick copy goes
/// ahead, so a `None` leaves them in `snapshot` for the reviewed copy.
pub(in crate::app) fn copy_items_to_free_targets_in(
    snapshot: &mut RefactorSnapshot<'_>,
    roots: &[(PathBuf, PathBuf)],
    context: &super::folder_merge_ops::MergeContext,
    label: &str,
    tx: &Sender<WorkerMessage>,
) -> Result<Option<FolderRefactorFinished>, String> {
    let (root, names, game) = (snapshot.root, snapshot.names, snapshot.game);
    let existing_all_entries = &mut snapshot.all_entries;
    let existing_reverse_dependencies = &mut snapshot.reverse_dependencies;
    if existing_all_entries.is_empty() {
        return Ok(None);
    }
    TagNaming::of(game).check_moves(root, roots.iter().map(|(source, target)| (source.as_path(), target.as_path())))?;
    // One listing per destination folder, however many items go into it.
    let mut listings = crate::core::folder_merge::FolderListings::default();
    for (_, target) in roots {
        if listings.matching_path(target)?.is_some() {
            return Ok(None);
        }
    }
    send_folder_refactor_progress(tx, LockKind::Folder, label, "Reading the selected items", None);
    // Only the selected files are looked up. An identity keeps its key's
    // length, so entries of any other length are passed over without
    // spelling out an identity for every tag in the kit.
    let wanted: HashSet<String> = roots
        .iter()
        .filter(|(source, _)| !source.is_dir())
        .map(|(source, _)| crate::core::tag_key::key_identity(&file_entry_key(source)))
        .collect();
    let wanted_lengths: HashSet<usize> = wanted.iter().map(String::len).collect();
    let known: HashMap<String, &TagEntry> = existing_all_entries
        .iter()
        .filter(|entry| wanted_lengths.contains(&entry.key.len()))
        .filter_map(|entry| {
            let identity = crate::core::tag_key::key_identity(&entry.key);
            wanted.contains(&identity).then_some((identity, entry))
        })
        .collect();
    // Each copied tag and where its copy goes.
    let mut copied: Vec<(TagEntry, PathBuf)> = Vec::new();
    for (source, target) in roots {
        if source.is_dir() {
            let rel = source.strip_prefix(root).map_err(|_| "Selected items must be inside the tags folder")?;
            for entry in scan_folder_subtree_entries(root, rel, names).map_err(|e| e.to_string())? {
                if let TagEntryLocation::LooseFile(path) = &entry.location
                    && let Ok(inner) = path.strip_prefix(source)
                {
                    let new_path = target.join(inner);
                    copied.push((entry, new_path));
                }
            }
        } else {
            let Some(entry) = known.get(&crate::core::tag_key::key_identity(&file_entry_key(source))) else {
                return Ok(None);
            };
            copied.push(((*entry).clone(), target.clone()));
        }
    }
    let mut rewrites = HashMap::new();
    for (entry, new_path) in &copied {
        let TagEntryLocation::LooseFile(old_path) = &entry.location else { continue };
        if let (Some(from), Some(to)) = (
            reference_path_from_abs_file(root, old_path, entry.group_tag, names),
            reference_path_from_abs_file(root, new_path, entry.group_tag, names),
        ) {
            rewrites.insert((entry.group_tag, from.to_ascii_lowercase()), to);
        }
    }
    drop(known);
    let existing_all_entries = std::mem::take(existing_all_entries);
    let existing_reverse_dependencies = existing_reverse_dependencies.take();
    let new_entries: Vec<_> = copied
        .iter()
        .map(|(entry, new_path)| TagEntry {
            key: file_entry_key(new_path),
            display_path: tag_path::relative_tag_path(new_path.strip_prefix(root).unwrap_or(new_path)),
            group_tag: entry.group_tag,
            group_name: entry.group_name.clone(),
            location: TagEntryLocation::LooseFile(new_path.clone()),
        })
        .collect();
    // The copied entries themselves, moved out rather than copied again.
    let old_entries: Vec<TagEntry> = copied.into_iter().map(|(entry, _)| entry).collect();

    if context.control.cancelled() {
        return Err("Folder operation cancelled; no files changed".into());
    }
    context.control.begin_apply()?;
    send_folder_refactor_progress(tx, LockKind::Folder, label, "Copying items", None);
    // What this copy made, folders it had to create included, removed
    // again if anything after fails.
    let mut made: Vec<PathBuf> = Vec::new();
    let copy_all = (|| -> Result<(), String> {
        for (source, target) in roots {
            if source.is_dir() {
                made.push(target.clone());
                copy_folder_recursive_progress(source, target, label, tx)?;
            } else {
                if let Some(parent) = target.parent() {
                    // The outermost folder that is not there yet: removing
                    // it takes every one made under it.
                    if let Some(new) = parent.ancestors().take_while(|folder| !folder.exists()).last() {
                        made.push(new.to_path_buf());
                    }
                    fs::create_dir_all(parent)
                        .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
                }
                made.push(target.clone());
                fs::copy(source, target)
                    .map_err(|error| format!("Could not copy {}: {error}", source.display()))?;
            }
        }
        Ok(())
    })();
    if let Err(error) = copy_all {
        return Err(take_back_copy(&error, &made));
    }
    let lines = roots
        .iter()
        .map(|(source, target)| {
            format!(
                "Copied: {} -> {}",
                tag_path::relative_tag_path(source.strip_prefix(root).unwrap_or(source)),
                tag_path::relative_tag_path(target.strip_prefix(root).unwrap_or(target)),
            )
        })
        .collect();
    finish_copy(
        CopyFinish {
            root,
            game,
            label,
            rewrites: &rewrites,
            old_entries,
            new_entries,
            existing_entries: existing_all_entries,
            existing_index: existing_reverse_dependencies,
            lines,
        },
        &made,
        tx,
    )
    .map(Some)
}

/// Where a folder job reports its progress: the worker channel, the kind of
/// lock the job holds, and the label its overlay shows.
#[derive(Clone, Copy)]
pub(in crate::app) struct FolderJobProgress<'a> {
    pub(in crate::app) tx: &'a Sender<WorkerMessage>,
    pub(in crate::app) kind: LockKind,
    pub(in crate::app) label: &'a str,
}

pub(in crate::app) fn send_folder_refactor_progress(
    tx: &Sender<WorkerMessage>,
    kind: LockKind,
    label: &str,
    phase: &str,
    progress: Option<f32>,
) {
    let _ = tx.send(WorkerMessage::FolderRefactorProgress(
        FolderRefactorProgress {
            kind,
            label: label.to_owned(),
            phase: phase.to_owned(),
            progress,
        },
    ));
}

pub(in crate::app) fn validate_relative_folder_path(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err("Choose a folder inside the loaded tags folder".to_owned());
    }
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::Prefix(_)
        )
    }) {
        return Err("Folder path cannot contain .. or a drive prefix".to_owned());
    }
    Ok(path.to_path_buf())
}

/// Copy `source` to `destination`, which must not exist yet, and remove what
/// was copied if the copy fails part-way.
///
/// Left behind, a partial tree made a retry fail with "Destination already
/// exists", with nothing saying why. Removing it is safe because the
/// destination did not exist before this started. The error says whether
/// anything was left.
pub(in crate::app) fn copy_new_folder_progress(
    source: &Path,
    destination: &Path,
    label: &str,
    tx: &Sender<WorkerMessage>,
) -> Result<(), String> {
    let Err(error) = copy_folder_recursive_progress(source, destination, label, tx) else {
        return Ok(());
    };
    match fs::remove_dir_all(destination) {
        Ok(()) => Err(format!("{error}. Nothing was left at {}", destination.display())),
        Err(_) if !destination.exists() => {
            Err(format!("{error}. Nothing was left at {}", destination.display()))
        }
        Err(cleanup) => Err(format!(
            "{error}. The partial copy at {} could not be removed: {cleanup}",
            destination.display()
        )),
    }
}

pub(in crate::app) fn copy_folder_recursive_progress(
    source: &Path,
    destination: &Path,
    label: &str,
    tx: &Sender<WorkerMessage>,
) -> Result<(), String> {
    let items = walkdir::WalkDir::new(source)
        .follow_links(false)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let file_total = items
        .iter()
        .filter(|item| item.file_type().is_file())
        .count();
    let mut copied = 0usize;
    for item in items {
        let rel = item
            .path()
            .strip_prefix(source)
            .map_err(|error| error.to_string())?;
        let target = destination.join(rel);
        if item.file_type().is_dir() {
            fs::create_dir_all(&target)
                .map_err(|error| format!("Could not create {}: {error}", target.display()))?;
        } else if item.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
            }
            fs::copy(item.path(), &target).map_err(|error| {
                format!(
                    "Could not copy {} to {}: {error}",
                    item.path().display(),
                    target.display()
                )
            })?;
            copied += 1;
            if copied == 1 || copied.is_multiple_of(25) || copied == file_total {
                let progress = if file_total == 0 {
                    None
                } else {
                    Some(copied as f32 / file_total as f32)
                };
                send_folder_refactor_progress(
                    tx,
                    LockKind::Folder,
                    label,
                    &format!("Copying files {copied}/{file_total}"),
                    progress,
                );
            }
        }
    }
    Ok(())
}

pub(in crate::app) fn build_folder_reference_rewrites(
    tags_root: &Path,
    source: &Path,
    destination: &Path,
    old_entries: &[TagEntry],
    names: &TagNameIndex,
) -> HashMap<(u32, String), String> {
    let mut rewrites = HashMap::new();
    for entry in old_entries {
        let TagEntryLocation::LooseFile(old_path) = &entry.location else {
            continue;
        };
        let Some(old_ref) =
            reference_path_from_abs_file(tags_root, old_path, entry.group_tag, names)
        else {
            continue;
        };
        let Ok(inner_rel) = old_path.strip_prefix(source) else {
            continue;
        };
        let new_path = destination.join(inner_rel);
        let Some(new_ref) =
            reference_path_from_abs_file(tags_root, &new_path, entry.group_tag, names)
        else {
            continue;
        };
        rewrites.insert((entry.group_tag, old_ref.to_ascii_lowercase()), new_ref);
    }
    rewrites
}

/// The display path of a loose tag moved or copied to `physical` (its new
/// file path under the tags folder, as a tag path), given the display path it
/// was listed with. The scan names a loose tag by its group, not by the
/// file's own extension (`Crate.MODEL` reads `crate.model`), so the new path
/// keeps the extension its original was listed with, if it had one.
pub(in crate::app) fn moved_display_path(old: &TagEntry, physical: &str) -> String {
    match TagNaming::of_listed(&old.display_path, old.group_name.as_deref()).split(&old.display_path).1 {
        Some(friendly) => format!("{}.{friendly}", tag_path::without_extension(physical)),
        None => physical.to_owned(),
    }
}

pub(in crate::app) fn transform_folder_entries(
    tags_root: &Path,
    source: &Path,
    old_entries: &[TagEntry],
    destination: &Path,
) -> Vec<TagEntry> {
    old_entries
        .iter()
        .filter_map(|entry| {
            let TagEntryLocation::LooseFile(old_path) = &entry.location else {
                return None;
            };
            let inner_rel = old_path.strip_prefix(source).ok()?;
            let new_path = destination.join(inner_rel);
            let display_path = moved_display_path(
                entry,
                &tag_path::relative_tag_path(new_path.strip_prefix(tags_root).unwrap_or(&new_path)),
            );
            Some(TagEntry {
                key: file_entry_key(&new_path),
                display_path,
                group_tag: entry.group_tag,
                group_name: entry.group_name.clone(),
                location: TagEntryLocation::LooseFile(new_path),
            })
        })
        .collect()
}

pub(in crate::app) fn merge_refactored_entries(
    all_entries: Arc<Vec<TagEntry>>,
    old_entries: &[TagEntry],
    new_entries: &[TagEntry],
    moved: bool,
) -> Vec<TagEntry> {
    // The source's own list while the source still holds it: copied here, on
    // the worker, rather than on the UI thread when the job started.
    let mut all_entries = Arc::unwrap_or_clone(all_entries);
    // Borrowed keys: the sets only answer membership, and cloning every key
    // in the kit into them cost two copies per entry.
    if moved {
        let old_keys = old_entries.iter().map(|entry| entry.key.as_str()).collect::<HashSet<_>>();
        all_entries.retain(|entry| !old_keys.contains(entry.key.as_str()));
    }
    let added: Vec<TagEntry> = {
        let existing = all_entries.iter().map(|entry| entry.key.as_str()).collect::<HashSet<_>>();
        new_entries
            .iter()
            .filter(|entry| !existing.contains(entry.key.as_str()))
            .cloned()
            .collect()
    };
    all_entries.extend(added);
    // Every source keeps its entries in `natural_key` order, which later
    // sorted inserts and the browser's natural sort rely on.
    all_entries.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
    all_entries
}

pub(in crate::app) fn affected_move_rewrite_entries(
    all_entries: &[TagEntry],
    old_entries: &[TagEntry],
    new_entries: &[TagEntry],
    rewrites: &HashMap<(u32, String), String>,
    reverse_dependencies: Option<&TagDependencies>,
) -> Vec<TagEntry> {
    let old_keys = old_entries
        .iter()
        .map(|entry| entry.key.as_str())
        .collect::<HashSet<_>>();
    let mut entries_by_key = all_entries
        .iter()
        .map(|entry| (entry.key.as_str(), entry))
        .collect::<HashMap<_, _>>();
    for entry in new_entries {
        entries_by_key.insert(entry.key.as_str(), entry);
    }

    let mut affected = new_entries
        .iter()
        .map(|entry| entry.key.as_str())
        .collect::<HashSet<_>>();
    if let Some(index) = reverse_dependencies {
        // A dependency reader can fail for one tag. Keep checking that tag
        // during the rewrite without rereading every healthy indexed tag.
        affected.extend(all_entries.iter().filter(|entry|
            !old_keys.contains(entry.key.as_str()) && !index.contains_tag(&entry.key)
        ).map(|entry| entry.key.as_str()));
        for (group_tag, old_ref) in rewrites.keys() {
            for dependent_key in index.dependents_for(*group_tag, old_ref) {
                if !old_keys.contains(dependent_key) {
                    affected.insert(dependent_key);
                }
            }
        }
    } else {
        affected.extend(all_entries.iter().map(|entry| entry.key.as_str()));
    }

    let mut entries = affected
        .into_iter()
        .filter_map(|key| entries_by_key.get(key).copied().cloned())
        .collect::<Vec<_>>();
    entries.sort_by_cached_key(|entry| crate::core::source::natural_key(&entry.display_path));
    entries
}

pub(in crate::app) fn rewrite_references_in_entries(
    source: &TagSource,
    entries: &[TagEntry],
    rewrites: &HashMap<(u32, String), String>,
    kind: LockKind,
    label: &str,
    tx: &Sender<WorkerMessage>,
    dependency_schema_path: Option<&Path>,
) -> Result<ReferenceRewriteResult, String> {
    let mut result = ReferenceRewriteResult::default();
    let needles = rewrite_reference_needles(rewrites);
    if needles.is_empty() {
        return Ok(result);
    }
    let needles: Vec<&str> = needles.iter().map(String::as_str).collect();
    let total = entries.len();
    for (index, entry) in entries.iter().enumerate() {
        let TagEntryLocation::LooseFile(path) = &entry.location else {
            continue;
        };
        if index == 0 || (index + 1) % 25 == 0 || index + 1 == total {
            let progress = if total == 0 {
                None
            } else {
                Some((index + 1) as f32 / total as f32)
            };
            send_folder_refactor_progress(
                tx,
                kind,
                label,
                &format!("Rewriting affected references {}/{}", index + 1, total),
                progress,
            );
        }
        // A tag that cannot be read, parsed or written is recorded and the
        // rest are still rewritten. The files have already moved by now, so
        // stopping here would leave every later referrer broken too, and the
        // error would name only the first.
        let mut tag = match read_entry_if_it_names(source, entry, &needles) {
            Ok(Some(tag)) => tag,
            Ok(None) => continue,
            Err(error) => {
                result.failed.push((
                    entry.display_path.clone(),
                    format!("could not read: {error:#}"),
                ));
                continue;
            }
        };
        send_folder_refactor_progress(
            tx,
            kind,
            label,
            &format!(
                "Rewriting {}",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("tag")
            ),
            None,
        );
        let (changed, rebuild_error) =
            match rewrite_references_and_dependencies(&mut tag, rewrites, dependency_schema_path) {
                Ok(outcome) => outcome,
                Err(error) => {
                    result.failed.push((entry.display_path.clone(), error));
                    continue;
                }
            };
        if changed == 0 {
            continue;
        }
        if let Some(error) = rebuild_error {
            let _ = tx.send(WorkerMessage::TerminalLine(format!(
                "Warning: could not rebuild dependency list for {}: {error}",
                entry.display_path
            )));
        }
        if let Err(error) = crate::core::fs_atomic::save_tag(&tag, path) {
            result.failed.push((
                entry.display_path.clone(),
                format!("could not write: {error}"),
            ));
            continue;
        }
        result.references_changed += changed;
        result.tags_changed += 1;
        result.changed_keys.push(entry.key.clone());
    }
    Ok(result)
}

pub(in crate::app) fn refresh_reverse_dependency_index_after_refactor(
    index: &mut TagDependencies,
    source: &TagSource,
    moved: bool,
    old_entries: &[TagEntry],
    new_entries: &[TagEntry],
    changed_keys: &[String],
    all_entries: &[TagEntry],
) {
    if moved {
        for entry in old_entries {
            index.clear_tag(&entry.key);
        }
    }
    let entries_by_key = all_entries
        .iter()
        .map(|entry| (entry.key.as_str(), entry))
        .collect::<HashMap<_, _>>();
    let mut refresh_keys = new_entries
        .iter()
        .map(|entry| entry.key.clone())
        .collect::<HashSet<_>>();
    refresh_keys.extend(changed_keys.iter().cloned());
    let mut read = Vec::with_capacity(refresh_keys.len());
    for key in refresh_keys {
        let Some(entry) = entries_by_key.get(key.as_str()) else {
            continue;
        };
        match read_entry_dependencies(source, entry) {
            Ok(deps) => read.push((key, deps)),
            // A failed reread must remain unknown. Keeping the old references
            // here would let persistence mark stale data with a fresh fingerprint.
            Err(_) => index.clear_tag(&key),
        }
    }
    index.set_many(read);
}

/// The paths `rewrites` moves references away from, lowercased and each once:
/// what the file of a tag with such a reference holds, whatever its letter
/// case ([`read_entry_if_it_names`]).
pub(in crate::app) fn rewrite_reference_needles(rewrites: &HashMap<(u32, String), String>) -> Vec<String> {
    rewrites
        .keys()
        .map(|(_, old_ref)| old_ref.to_ascii_lowercase())
        .filter(|needle| !needle.is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Point every reference in `tag` named by `rewrites` at its new path, and
/// count those changed. A reference that cannot be reached or set is an
/// error rather than a skip: writing the tag with the others rewritten would
/// report a rewrite as done while one reference still names the old path.
pub(in crate::app) fn rewrite_references_in_tag(
    tag: &mut TagFile,
    rewrites: &HashMap<(u32, String), String>,
) -> Result<usize, String> {
    let mut refs = Vec::new();
    collect_tag_references(tag.root(), "", &mut refs);
    let mut changed = 0usize;
    let mut refused = Vec::new();
    for reference in refs {
        let key = (reference.group_tag, reference.rel_path.to_ascii_lowercase());
        let Some(new_path) = rewrites.get(&key) else {
            continue;
        };
        if new_path.eq_ignore_ascii_case(&reference.rel_path) {
            continue;
        }
        let mut root = tag.root_mut();
        let Some(mut field) = root.field_path_mut(&reference.field_path) else {
            refused.push(format!("{} (field not found)", reference.field_path));
            continue;
        };
        match field.set(TagFieldData::TagReference(TagReferenceData {
            group_tag_and_name: Some((reference.group_tag, new_path.clone())),
        })) {
            Ok(_) => changed += 1,
            Err(error) => refused.push(format!("{} ({error})", reference.field_path)),
        }
    }
    if refused.is_empty() {
        Ok(changed)
    } else {
        Err(format!("could not rewrite the reference at {}", refused.join(", ")))
    }
}

/// [`rewrite_references_in_tag`], then — when anything changed and `tag` is not
/// a classic tag — rebuild its dependency list against `schema`.
///
/// Returns how many references changed and the rebuild's error, if it failed.
/// The rebuild error is handed back rather than returned as `Err` because the
/// callers disagree on it: a refactor warns and still writes the tag, a merge
/// or import fails. A rewrite error is always `Err`.
pub(in crate::app) fn rewrite_references_and_dependencies(
    tag: &mut TagFile,
    rewrites: &HashMap<(u32, String), String>,
    schema: Option<&Path>,
) -> Result<(usize, Option<String>), String> {
    let changed = rewrite_references_in_tag(tag, rewrites)?;
    if changed == 0 || tag.classic_engine().is_some() {
        return Ok((changed, None));
    }
    let rebuild_error = schema
        .and_then(|schema| tag.rebuild_dependency_list(schema).err())
        .map(|error| error.to_string());
    Ok((changed, rebuild_error))
}

/// Remove what a failed copy made and say so after `error`: "no files
/// changed", or the paths that could not be removed.
fn take_back_copy(error: &str, made: &[PathBuf]) -> String {
    let left = remove_made_paths(made);
    if left.is_empty() {
        format!("{error}; no files changed")
    } else {
        format!("{error}; could not remove: {}", left.join(", "))
    }
}

/// Remove what a failed copy made, newest first, and name what could not be
/// removed (a file locked by a virus scan, say): "no files changed" would
/// otherwise be said over files left behind. A path already gone with the
/// folder it was in is not a failure.
fn remove_made_paths(made: &[PathBuf]) -> Vec<String> {
    let mut left = Vec::new();
    for path in made.iter().rev() {
        let removed = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
        // A path that is not there is not left behind, whatever the error
        // says: a folder whose making failed under a file in the way answers
        // "not a directory", not "not found".
        if let Err(error) = removed
            && error.kind() != std::io::ErrorKind::NotFound
            && path.symlink_metadata().is_ok()
        {
            left.push(path.display().to_string());
        }
    }
    left
}

/// A reference build under way read the tags a job changed before the job
/// got to them: tell it, through the kit, what the job's own index says they
/// refer to now, or that there is nothing known of them.
fn tell_reference_build(kit: &mut Kit, changes: &[ChangedTag]) {
    if !kit.index_jobs.building_references {
        return;
    }
    let Some(index) = kit.source.as_ref().and_then(|source| source.reverse_dependencies.as_ref()) else {
        return;
    };
    let rows: Vec<(String, Option<Vec<TagDependency>>)> = changes
        .iter()
        .filter_map(|changed| changed.entry.as_deref())
        .map(|key| (key.to_owned(), index.contains_tag(key).then(|| index.dependencies_of(key).to_vec())))
        .collect();
    for (key, references) in rows {
        kit.set_tag_references(&key, references);
    }
}

impl Baboon {
    /// Applies `WorkerMessage::FolderRefactorProgress` to the visible refactor state.
    pub(in crate::app) fn handle_folder_refactor_progress(
        &mut self,
        progress: FolderRefactorProgress,
    ) {
        self.model.info(format!("{}: {}", progress.label, progress.phase));
        self.tag_ops.folder_refactor = Some(progress);
    }

    /// Applies `WorkerMessage::FolderRefactorFinished` and remaps open state after moves.
    ///
    /// Everything here lands on the kit the refactor was started in. It used to
    /// land on the active kit, so a move that finished after the user switched
    /// workspaces rebuilt the *other* game's browser from these results and
    /// dropped its open documents and unsaved edit buffers along the way.
    pub(in crate::app) fn handle_folder_refactor_finished(
        &mut self,
        stamp: KitStamp,
        result: Result<FolderRefactorFinished, String>,
        ctx: &egui::Context,
    ) {
        self.tag_ops.folder_refactor = None;
        self.tag_ops.folder_merge = None;
        // Whatever the outcome, a job that began changing files may have
        // changed some, and undoing the import afterwards could take part of
        // that back too. One refused before that changed nothing.
        if self.tag_ops.refactor_apply.take().is_some_and(|control| control.is_applying()) {
            self.forget_import_undo();
        }
        let done = match result {
            Ok(done) => done,
            Err(error) => {
                // A failure straight out of a review window is easy to miss in
                // the status line, so it gets a window of its own. Cancelling
                // is the user's own doing and needs no notice.
                if !error.contains("cancelled") {
                    self.dialogs.open(crate::app::shell::OperationNotice {
                        title: "File Operation Stopped".to_owned(),
                        message: error.clone(),
                        // A loose-folder refactor that stops may have moved
                        // files, or failed to put them back; the message says
                        // which, and a fixed "nothing changed" would contradict it.
                        failure_note: None,
                    });
                }
                self.model.error(error);
                return;
            }
        };
        // The kit was closed or reloaded while the job ran: the work on disk is
        // done, but there is no longer anything here to apply it to. One that
        // was reloaded may have read the files before the job changed them.
        let Some(kit_index) = self.model.resolve_stamp(stamp) else {
            if let Some(index) = self.model.kit_index(stamp.kit)
                && let Some(source) = self.model.kits[index].source.as_ref()
            {
                let store = source.tags.store().id();
                let changes: Vec<_> = done.changes.into_iter()
                    .filter(|changed| changed.change.tag.store == store)
                    .collect();
                if !changes.is_empty() {
                    self.queue_changes(stamp.kit, changes);
                    self.refresh_entry_index_soon(index, ctx);
                }
            }
            self.model.info(done.status);
            return;
        };
        if let Some(source) = self.model.kits[kit_index].source.as_mut() {
            source.entries.clear();
            source.all_entries = done.all_entries.into();
            source.tree = done.tree;
            source.group_tree = crate::core::source::build_group_tree(&source.all_entries);
            // Rekey before installing the worker's links. The old row or an
            // in-flight build may still describe references before the rewrite.
            source.reverse_dependencies = None;
            // The worker already persisted changed rows. Saving full indexes
            // here would repeat O(all tags) work while blocking the UI.
        }
        let generation = self.model.kits[kit_index].generation;
        if done.moved {
            let moved_folders: Vec<_> = if done.moved_folders.is_empty() {
                done.moved_folder.iter().collect()
            } else {
                done.moved_folders.iter().collect()
            };
            self.remap_favorites_for_folders(
                kit_index,
                &done.old_to_new_keys,
                &moved_folders
                    .iter()
                    .map(|(from, to)| (from.as_path(), to.as_path()))
                    .collect::<Vec<_>>(),
            );
            let kit_id = self.model.kits[kit_index].id;
            for (from, to) in &moved_folders {
                self.views[kit_id].browser.remap_folder_browser_paths(from, to);
            }
            self.kit_and_view(kit_index).remap_tag_keys(&done.old_to_new_keys);
            // A folder's keywords move with the folder, a tag's with the rest
            // of what is filed under its key.
            if let Some(root) = self.model.loaded_tags_root_for(kit_index) {
                let keywords = &mut self.model.kits[kit_index].keywords;
                for (from, to) in &moved_folders {
                    keywords.rekey_folder(
                        &crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(from)),
                        &crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(to)),
                    );
                }
            }
            let mut moves: Vec<(&str, &str)> =
                done.old_to_new_keys.iter().map(|(old, new)| (old.as_str(), new.as_str())).collect();
            // One order every time, which the map does not have.
            moves.sort_unstable();
            let KitMut { kit, view } = self.kit_and_view(kit_index);
            // A read under way for an old key is asked for again with the
            // open tags below.
            let _ = rename_in_place::rekey_tags_in_kit(kit, view, &moves);
            kit.keywords.save_if_dirty();
        }
        // Keep the last rendered documents until replacement reads finish.
        // Clearing them first collapses every pane to a one-line placeholder,
        // clamps its scroll offset, and never starts a new load. Pictures and
        // previews stay as well: each follows the changes of the tags it read.
        let mut both = self.kit_and_view(kit_index);
        let unwanted: Vec<String> =
            both.kit.parsed_tags.keys().filter(|key| !both.kit.document_is_wanted(key)).cloned().collect();
        for key in unwanted {
            both.drop_document(&key);
        }
        let KitMut { kit, view } = both;
        if let Some(source) = kit.source.as_mut() {
            source.reverse_dependencies = done.reverse_dependencies.map(Arc::new);
        }
        tell_reference_build(kit, &done.changes);
        kit.loading_tags.clear();
        kit.tag_load_epoch = kit.tag_load_epoch.wrapping_add(1);
        view.edit_buffers.clear();
        view.find_filter_applied.clear();
        if kit.generation == generation {
            kit.entries_changed();
        }
        // Every tree and search result names paths that just moved.
        for browser_view in view.browser.views_mut() {
            browser_view.filter_cache = FilterCache::default();
        }
        for pane in view.browser.folder_browsers.values_mut() {
            pane.cached_generation = u64::MAX;
            pane.cached_source_len = usize::MAX;
            pane.tree = TagTree::default();
            pane.group_tree = TagTree::default();
            pane.group_tree_for = None;
            pane.filter_cache = FilterCache::default();
            pane.date_cache = FolderDateCache::default();
        }
        let mut held: Vec<&String> =
            kit.held_documents.keys().filter(|key| !kit.open_tabs.contains(key)).collect();
        held.sort();
        let changed_files: HashSet<&str> = done.changes.iter()
            .filter(|changed| matches!(changed.change.to, TagVersion::File(_)))
            .filter_map(|changed| changed.entry.as_deref())
            .collect();
        let open_tags: Vec<_> = kit
            .open_tabs
            .iter()
            .chain(held)
            .filter(|key| {
                kit.source
                    .as_ref()
                    .is_some_and(|source| source.entry_for_key(key).is_some())
            })
            .filter_map(|key| {
                let reload = changed_files.contains(key.as_str());
                (reload || !kit.parsed_tags.contains_key(key)).then(|| (key.clone(), reload))
            })
            .collect();
        // The file batch is authoritative even if a document is closed or a
        // reload cannot parse the replacement. Invalidate the store before
        // asking the loader for the new versions.
        self.queue_changes(stamp.kit, done.changes);
        for (key, reload) in open_tags {
            self.load_tag_in(kit_index, key, ctx, reload);
        }
        let kit = self.model.kits[kit_index].id;
        self.push_terminal_lines_in(kit, done.lines);
        self.model.info(done.status);
    }
}

#[cfg(test)]
mod tests {

    //! Characterization of the loose-kit refactors -- tag rename and move,
    //! folder rename, move and copy, duplicate, delete -- run to completion on a
    //! temporary tree whose tags reference each other.
    //!
    //! Each job runs as it does in the app: the dialog state is set the way the
    //! dialog leaves it, the apply entry point starts the worker, and the worker's
    //! messages are applied until it settles. The assertions read the results
    //! back off disk (files moved, references rewritten in the referrers' bytes)
    //! and out of the app (tabs, favorites and keys remapped, failures reported).

    use crate::app::loose_fixture::*;
    use super::*;
    use crate::app::browser::{BrowserAction, BrowserSearchScope, folder_pane_key};
    use crate::app::references::dependencies::tests::entry;

    /// A quick copy that fails part way takes back what it made: the first
    /// item's copy and the folder made for it go, and the error says nothing
    /// changed.
    #[test]
    fn a_quick_copy_that_fails_part_way_removes_what_it_made() {
        let kit = LooseKit::new("quick-copy-rollback", "halo3_mcc");
        let first = kit.write_mcc("objects\\a", "model", |_| {});
        let second = kit.write_mcc("objects\\b", "model", |_| {});
        // A file where the second copy needs a folder.
        let blocker = kit.root.join("blocker");
        fs::write(&blocker, b"not a folder").unwrap();
        let made = kit.root.join("copies");
        let roots = vec![
            (first.clone(), made.join("a.model")),
            (second.clone(), blocker.join("inner").join("b.model")),
        ];
        let names = kit.names();
        let mut snapshot = RefactorSnapshot {
            root: &kit.root,
            names: &names,
            game: Some(GameId::Halo3),
            all_entries: kit.entries().into(),
            reverse_dependencies: None,
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let result = copy_items_to_free_targets_in(
            &mut snapshot,
            &roots,
            &super::super::folder_merge_ops::MergeContext::unreviewed(),
            "Copying",
            &tx,
        );
        let Err(error) = result else {
            panic!("the second copy cannot make its folder");
        };
        assert!(error.ends_with("no files changed"), "{error}");
        assert!(!made.exists(), "the first copy and the folder made for it are gone");
        assert!(blocker.is_file() && first.is_file() && second.is_file(), "nothing else is touched");
    }

    /// A quick copy finishes as a folder copy does (both go through
    /// `finish_copy`): its terminal lines count the references it updated.
    #[test]
    fn a_quick_copy_reports_its_references_like_a_folder_copy() {
        let kit = LooseKit::new("quick-copy-finish", "halo3_mcc");
        let first = kit.write_mcc("objects\\a", "model", |_| {});
        let roots = vec![(first.clone(), kit.root.join("copies").join("a.model"))];
        let names = kit.names();
        let mut snapshot = RefactorSnapshot {
            root: &kit.root,
            names: &names,
            game: Some(GameId::Halo3),
            all_entries: kit.entries().into(),
            reverse_dependencies: None,
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let finished = copy_items_to_free_targets_in(
            &mut snapshot,
            &roots,
            &super::super::folder_merge_ops::MergeContext::unreviewed(),
            "Copying",
            &tx,
        )
        .expect("the copy succeeds")
        .expect("nothing is in the way, so the quick copy runs");
        assert!(
            finished.lines.iter().any(|line| line.starts_with("Updated ") && line.contains("reference(s)")),
            "{:?}",
            finished.lines
        );
        assert!(roots[0].1.is_file() && first.is_file());
    }

    /// A copy's rollback names what it could not remove, and treats a path
    /// that went with its folder as removed.
    #[cfg(unix)]
    #[test]
    fn a_rollback_names_what_it_could_not_remove() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::core::test_kits::unique_temp_dir("copy-rollback");
        let locked = dir.join("locked");
        fs::create_dir_all(&locked).unwrap();
        let stuck = locked.join("a.model");
        fs::write(&stuck, b"tag").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let left = remove_made_paths(&[stuck.clone(), dir.join("never-made")]);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&dir);
        if left.is_empty() {
            eprintln!("skipping: this user can remove files from a read-only folder");
            return;
        }
        assert_eq!(left, vec![stuck.display().to_string()]);
    }

    /// Merged entries come back in the order every source keeps them in:
    /// without case, and with a folder's tags ahead of a sibling sharing its
    /// name's start.
    #[test]
    fn merged_refactor_entries_keep_the_natural_tag_order() {
        let entry = |path: &str| TagEntry {
            key: path.to_owned(),
            display_path: path.to_owned(),
            group_tag: 0,
            group_name: None,
            location: crate::core::source::TagEntryLocation::LooseFile(PathBuf::from(path)),
        };
        let merged = merge_refactored_entries(
            vec![entry("objects\\Zeta"), entry("objects\\alpha")].into(),
            &[],
            &[entry("objects\\a\\crate"), entry("objects\\a_b")],
            false,
        );
        let paths: Vec<&str> = merged.iter().map(|entry| entry.display_path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["objects\\a\\crate", "objects\\a_b", "objects\\alpha", "objects\\Zeta"]
        );
    }

    const RENDER: &str = "objects\\props\\crate.render_model";
    const MODEL: &str = "objects\\props\\crate.model";
    /// Outside the folder, referencing the render model inside it.
    const USER: &str = "levels\\test\\crate_user.model";
    const BARREL: &str = "objects\\props\\barrel.model";

    /// `objects/props` holds a render model, a model referencing it and an
    /// unrelated model; `levels/test` holds a second model referencing it from
    /// outside the folder.
    fn kit(name: &str) -> LooseKit {
        let kit = LooseKit::new(name, "halo3_mcc");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("objects\\props\\crate", "render_model", |_| {});
        for rel in ["objects\\props\\crate", "levels\\test\\crate_user"] {
            kit.write_mcc(rel, "model", |tag| {
                set_reference(tag, "render model", mode, "objects\\props\\crate");
            });
        }
        kit.write_mcc("objects\\props\\barrel", "model", |_| {});
        kit
    }

    /// A read-only kit refuses a folder move or copy, and a tag move, before
    /// anything else is asked: not even "save first", since nothing may be
    /// written. Rename, Duplicate and folder Rename refused; these went on.
    #[test]
    fn a_read_only_kit_refuses_moves_and_folder_copies() {
        let kit = kit("read-only-moves");
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, BARREL);
        edit_field(&mut app, &key, "disappear distance", "4");
        let profile = crate::app::prefs::state::CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: true,
            git_tracked: false,
            id: "protected".to_owned(),
            name: "Protected".to_owned(),
            game: GameId::Halo3,
            root: kit.root.clone(),
            icon: None,
            tags_folder: None,
            data_folder: None,
        };
        app.model.kits[0].profile = Some(crate::app::prefs::state::EditingKitProfileIdentity {
            id: profile.id.clone(),
            name: profile.name.clone(),
        });
        app.model.prefs.custom_editing_kit_profiles = vec![profile];
        let before = tree(&kit);
        app.begin_refactor_loose_folder("objects/props".into(), "props".to_owned(), true);
        assert!(app.model.status.text().contains("read-only"), "folder move: {}", app.model.status);
        app.model.clear_status();
        app.begin_refactor_loose_folder("objects/props".into(), "props".to_owned(), false);
        assert!(app.model.status.text().contains("read-only"), "folder copy: {}", app.model.status);
        app.model.clear_status();
        app.begin_move_tag(&key);
        assert!(app.model.status.text().contains("read-only"), "tag move: {}", app.model.status);
        assert!(app.dialogs.get_mut::<super::super::folder_merge_review::SaveBeforeFolderOperation>().is_none());
        assert!(app.tag_ops.folder_refactor.is_none());
        assert_eq!(tree(&kit), before);
    }

    fn render_reference(kit: &LooseKit, rel: &str) -> Option<String> {
        let tag = TagFile::read(kit.path(rel)).expect("the referrer reads");
        reference_of(&tag, "render model")
    }

    /// The terminal's text, one line each.
    fn terminal(app: &Baboon) -> Vec<String> {
        app.terminal().lines.iter().map(|line| line.text.clone()).collect()
    }

    fn settle(app: &mut Baboon, what: &str) {
        pump_until(app, what, |app| app.tag_ops.folder_refactor.is_none());
    }

    /// The tag path of every tag file in the kit.
    fn tree(kit: &LooseKit) -> Vec<String> {
        let mut paths: Vec<String> = walkdir::WalkDir::new(&kit.root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|item| item.file_type().is_file())
            .map(|item| tag_path::relative_tag_path(item.path().strip_prefix(&kit.root).unwrap()))
            .collect();
        paths.sort();
        paths
    }

    #[test]
    fn container_rename_keeps_the_parent_and_move_explicitly_edits_the_path() {
        let kit = kit("container-rename-vs-move");
        let mut source = kit.source();
        let key = kit.key(RENDER);
        for entry in source
            .entries
            .iter_mut()
            .chain(source.all_entries.iter_mut())
        {
            if entry.key == key {
                entry.location = TagEntryLocation::NewContainer {
                    template: crate::core::source::NewContainerTemplate::Derived {
                        group: "render_model".into(),
                    },
                    package: "/Game/Tags/objects/props/crate-render_model".into(),
                    group_tag: entry.group_tag,
                };
            }
        }
        source.source = TagSource::IoStoreContainerSet {
            root: kit.base.clone(),
            containers: Vec::new(),
            index: Default::default(),
            packages: Default::default(),
            shipped: Default::default(),
        };
        let mut app = app();
        app.install_loaded_source(source);
        app.open_rename_tag(&key);
        let state = app.dialogs.get::<RenameTagState>().unwrap();
        assert!(!state.whole_path_editable);
        assert_eq!(state.new_path_input, "crate");
        assert!(state.focus_input, "Rename opens with the current name selected");
        app.dialogs
            .get_mut::<RenameTagState>()
            .unwrap()
            .new_path_input = r"elsewhere\crate".into();
        app.begin_rename_tag(&ctx());
        assert_eq!(
            app.model.status,
            "Enter a name only; use Move to choose a folder"
        );
        app.begin_move_tag(&key);
        let state = app.dialogs.get::<RenameTagState>().unwrap();
        assert!(state.whole_path_editable);
        assert_eq!(state.new_path_input, r"objects\props\crate");
    }

    #[test]
    fn cancelling_a_merge_interrupts_the_metadata_index_scan() {
        let kit = LooseKit::new("merge-cancel-metadata", "halo2_mcc");
        let first = kit.write_mcc("ui/hud_test/hud/example", "new_hud_definition", |_| {});
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let total = (workers * 4).max(128);
        for n in 1..total {
            fs::copy(
                &first,
                kit.path(&format!("ui/hud_test/hud/example_{n}.new_hud_definition")),
            )
            .unwrap();
        }
        let entries = kit.entries();
        let mut index = TagDependencies::default();
        for entry in &entries {
            index.set_tag_dependencies(entry.key.clone(), Vec::new());
        }
        crate::core::source::save_entry_index(kit.game, &kit.root, &entries).unwrap();
        let checks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        crate::core::source::ENTRY_REFRESH_FILE_CHECKS
            .with(|hook| *hook.borrow_mut() = Some(checks.clone()));
        let (tx, _rx) = mpsc::channel();
        let result = prepare_refactor_index(
            &kit.source().source,
            &kit.names(),
            &entries,
            Some(index),
            FolderJobProgress { tx: &tx, kind: LockKind::Folder, label: "Merging hud" },
            &|| checks.load(std::sync::atomic::Ordering::Relaxed) > 0,
        );
        crate::core::source::ENTRY_REFRESH_FILE_CHECKS.with(|hook| *hook.borrow_mut() = None);
        let checked = checks.load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            result
                .err()
                .is_some_and(|error| error.contains("cancelled")),
            "Cancel was ignored during the checking-tag-index phase; checked {checked}/{total} files"
        );
        assert!(
            checked <= workers * 2,
            "cancellation still scanned {checked}/{total} files"
        );
    }

    /// Save As is refused for a loose tag, whose only route is the loose
    /// rename that moves the file.
    #[test]
    fn save_as_is_refused_for_a_loose_tag() {
        let kit = LooseKit::new("save-as-loose", "halo2_mcc");
        kit.write_mcc("hud/example", "new_hud_definition", |_| {});
        let mut app = app();
        kit.install(&mut app);
        let key = kit.key("hud\\example.new_hud_definition");
        app.open_name_operation(&key, TagNameOperation::SaveAsOverlay);
        assert!(app.dialogs.get::<RenameTagState>().is_none());
        assert_eq!(app.model.status, "Save As is only available for writable tag sources");
    }

    /// A copied folder's tags keep the display extension their originals were
    /// listed with (the group's name), not the file's own spelling of it.
    #[test]
    fn a_copied_tag_keeps_its_friendly_display_extension() {
        let root = PathBuf::from("tags");
        let source = root.join("props");
        let old = TagEntry {
            key: "file:tags/props/Crate.MODEL".to_owned(),
            display_path: "props\\Crate.model".to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            group_name: Some("model".into()),
            location: TagEntryLocation::LooseFile(source.join("Crate.MODEL")),
        };
        let copied = transform_folder_entries(&root, &source, &[old], &root.join("copy"));
        assert_eq!(copied[0].display_path, "copy\\Crate.model");
    }

    #[test]
    fn catalog_refresh_waits_for_the_open_tag_move_to_finish() {
        let kit = LooseKit::new("move-hud-refresh-gate", "halo2_mcc");
        kit.write_mcc("hud/example", "new_hud_definition", |_| {});
        let mut app = app();
        kit.install_indexed(&mut app);
        app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Move,
            label: "Moving tag".into(),
            phase: "Moving files".into(),
            progress: None,
        });
        app.model.kits[0].index_jobs.next_refresh_at = 0.0;
        app.maybe_refresh_entry_index(&ctx());
        assert!(
            !app.model.kits[0].index_jobs.refreshing,
            "periodic refresh must wait for the move"
        );
        app.begin_refresh_entry_index(&ctx());
        assert!(
            !app.model.kits[0].index_jobs.refreshing,
            "a queued manual refresh must wait too"
        );
    }

    #[test]
    fn an_index_refresh_during_a_move_cannot_orphan_the_open_hud_tag() {
        let kit = LooseKit::new("move-open-hud-refresh", "halo2_mcc");
        kit.write_mcc("hud/example", "new_hud_definition", |_| {});
        let mut app = app();
        kit.install_indexed(&mut app);
        let old_key = kit.open(&mut app, "hud/example.new_hud_definition");
        let kit_id = app.model.active_kit_id();
        let stamp = app.model.kit_stamp();
        let pane = app.views[kit_id]
            .tag_trees
            .home_tree()
            .unwrap()
            .tiles
            .iter()
            .find_map(|(id, tile)| {
                matches!(tile, egui_tiles::Tile::Pane(key) if key == &old_key).then_some(*id)
            })
            .unwrap();
        let entry = app.model.entry_for_key(&old_key).unwrap().clone();
        app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Move,
            label: "Moving tag".into(),
            phase: "Moving files".into(),
            progress: None,
        });
        let (tx, _rx) = mpsc::channel();
        let done = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo2),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            None,
            &entry,
            "testing\\example",
            LockKind::Move,
            "Moving tag".into(),
            &tx,
        )
        .unwrap();
        let new_key = kit.key("testing/example.new_hud_definition");
        // A background scan sees the changed filesystem before the move's
        // completion message reaches the UI. Use the real message handlers.
        let refresh = EntryIndexRefresh {
            added: 1,
            removed: 1,
            removed_keys: vec![old_key.clone()],
            ..EntryIndexRefresh::all_touched(done.all_entries.clone())
        };
        let source_session = app.model.kits[0].source_session;
        app.apply_worker_message(
            WorkerMessage::EntryIndexRefreshed {
                stamp,
                source_session,
                result: Ok(Box::new(crate::app::kits::loading::PreparedEntryIndexRefresh::new(refresh))),
            },
            &ctx(),
        );
        assert_eq!(
            app.model.kit_stamp(),
            stamp,
            "background catalog changes must not invalidate an active move"
        );
        assert!(
            app.model.kits[0].index_jobs.refresh_browser,
            "the deferred refresh must be retried even if the scan already saved its index"
        );
        app.apply_worker_message(
            WorkerMessage::FolderRefactorFinished {
                stamp,
                result: Ok(done),
            },
            &ctx(),
        );
        assert!(
            matches!(app.views[kit_id].tag_trees.home_tree().unwrap().tiles.get(pane), Some(egui_tiles::Tile::Pane(key)) if key == &new_key),
            "the open HUD pane must follow the move even when the index refresh finishes first"
        );
        assert!(app.model.entry_for_key(&new_key).is_some());
        assert!(app.model.entry_for_key(&old_key).is_none());
        assert_eq!(
            app.model.kits[0].selected_key.as_deref(),
            Some(new_key.as_str())
        );
    }

    #[test]
    fn moving_an_open_tag_refreshes_its_source_lookup_and_live_pane() {
        for (game, source_ref, group, destination_ref) in [
            (
                "halo2_mcc",
                "hud/example",
                "new_hud_definition",
                "testing/example",
            ),
            (
                "halo3_mcc",
                "objects/props/crate",
                "render_model",
                "levels/crate",
            ),
        ] {
            let kit = LooseKit::new("move-open-tag-pane", game);
            kit.write_mcc(source_ref, group, |_| {});
            kit.write_mcc("other/untouched", group, |_| {});
            let source_rel = format!("{source_ref}.{group}");
            let destination_rel = format!("{destination_ref}.{group}");
            let mut app = app();
            kit.install_indexed(&mut app);
            // An indexed workspace can resolve tags entirely from all_entries;
            // unlike this fixture's default, its lazy browser entries are empty.
            app.model.kits[0].source.as_mut().unwrap().entries.clear();
            let other_key = kit.open(&mut app, &format!("other/untouched.{group}"));
            let old_key = kit.open(&mut app, &source_rel);
            let kit_id = app.model.active_kit_id();
            let pane = app.views[kit_id]
                .tag_trees
                .home_tree()
                .unwrap()
                .tiles
                .iter()
                .find_map(|(id, tile)| {
                    matches!(tile, egui_tiles::Tile::Pane(key) if key == &old_key).then_some(*id)
                })
                .unwrap();
            let context = ctx();
            context.set_global_style(foundation_style());
            let mut time = 1.0;
            let mut frame = |app: &mut Baboon| {
                time += 0.1;
                crate::app::run_ui_test(&context, screen(Vec::new(), time), |ui| app.run_frame(ui));
            };
            for _ in 0..6 {
                frame(&mut app);
            }
            let entry = app.model.entry_for_key(&old_key).unwrap().clone();
            app.start_tag_rename_job(
                kit.root.clone(),
                entry,
                tag_path::from_input(destination_ref),
                LockKind::Move,
                "Moving tag",
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.tag_ops.folder_refactor.is_some() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "move did not finish: {}",
                    app.model.status
                );
                frame(&mut app);
                std::thread::yield_now();
            }
            while !app.model.kits[0].loading_tags.is_empty() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "open documents did not reload"
                );
                frame(&mut app);
                std::thread::yield_now();
            }
            for _ in 0..3 {
                frame(&mut app);
            }
            let new_key = kit.key(&destination_rel);
            assert!(
                app.model.entry_for_key(&old_key).is_none(),
                "the browser must stop resolving the old path immediately"
            );
            let new_entry = app
                .model
                .entry_for_key(&new_key)
                .expect("the browser must resolve the new path immediately after the move");
            assert!(
                matches!(&new_entry.location, TagEntryLocation::LooseFile(path) if path == &kit.path(&destination_rel))
            );
            assert!(
                matches!(app.views[kit_id].tag_trees.home_tree().unwrap().tiles.get(pane), Some(egui_tiles::Tile::Pane(key)) if key == &new_key),
                "the existing open pane must follow the moved file"
            );
            assert_eq!(
                app.model.kits[0].selected_key.as_deref(),
                Some(new_key.as_str())
            );
            assert!(!app.model.kits[0].open_tabs.contains(&old_key));
            assert!(
                app.model.kits[0].parsed_tags.contains_key(&new_key),
                "the moved open tag must reload without being selected again"
            );
            assert!(
                app.model.kits[0].parsed_tags.contains_key(&other_key),
                "other open tabs must stay loaded too"
            );
        }
    }

    #[test]
    fn renaming_a_tag_moves_it_and_rewrites_every_referrer() {
        let kit = kit("refactor-rename-tag");
        let mut app = app();
        kit.install_indexed(&mut app);
        let old_key = kit.key(RENDER);
        let model_key = kit.key(MODEL);
        kit.open(&mut app, RENDER);
        kit.open(&mut app, MODEL);
        app.handle_browser_action(BrowserAction::ToggleFavorite(old_key.clone()), ctx());
        let generation = app.model.kits[0].generation;

        app.handle_browser_action(BrowserAction::RenameTag(old_key.clone()), ctx());
        {
            let state = app
                .dialogs
                .get_mut::<RenameTagState>()
                .expect("the dialog opened");
            assert_eq!(state.referrers, vec![USER.to_owned(), MODEL.to_owned()]);
            state.new_path_input = "crate_renamed".to_owned();
        }
        app.begin_rename_tag(&ctx());
        assert!(
            app.dialogs.get::<RenameTagState>().is_none(),
            "the dialog closed"
        );
        assert!(
            app.tag_ops.folder_refactor.is_some(),
            "the app is locked while it runs"
        );
        settle(&mut app, "the rename");

        let new_rel = "objects\\props\\crate_renamed.render_model";
        let new_key = kit.key(new_rel);
        assert_eq!(
            app.model.status,
            "Renamed tag, updated 2 reference(s) in 2 tag(s)"
        );
        assert!(!kit.path(RENDER).exists());
        assert!(kit.path(new_rel).is_file());
        for referrer in [MODEL, USER] {
            assert_eq!(
                render_reference(&kit, referrer).as_deref(),
                Some("objects\\props\\crate_renamed"),
                "{referrer}"
            );
        }
        // Open state follows the tag to its new key.
        let tabs = &app.model.kits[0].open_tabs;
        assert!(tabs.contains(&new_key) && !tabs.contains(&old_key), "{tabs:?}");
        assert!(tabs.contains(&model_key));
        assert_eq!(app.model.kits[0].selected_key.as_deref(), Some(model_key.as_str()));
        // Keep rendering the last document until its automatic reload arrives.
        assert!(app.model.kits[0].parsed_tags.contains_key(&new_key));
        assert!(app.model.kits[0].parsed_tags.contains_key(&model_key));
        pump_until(&mut app, "open referrers to reload", |app| app.model.kits[0].loading_tags.is_empty());
        assert_eq!(reference_of(app.model.kits[0].parsed_tags[&model_key].tag(), "render model").as_deref(), Some("objects\\props\\crate_renamed"));
        assert_ne!(app.model.kits[0].generation, generation);
        // Favorites follow it too.
        assert_eq!(
            app.model.prefs.editing_kit_favorites[0].tags,
            vec![tag_path::to_relative(new_rel)]
        );
        // The browser and the reference index know the tag by its new path.
        let source = app.model.kits[0].source.as_ref().unwrap();
        assert!(source.all_entries.iter().any(|entry| entry.key == new_key));
        assert!(!source.all_entries.iter().any(|entry| entry.key == old_key));
        let index = source.reverse_dependencies.as_ref().expect("the index survives");
        let mut dependents = index
            .dependents_for(group_tag("halo3_mcc", "render_model"), "objects\\props\\crate_renamed").to_vec();
        dependents.sort();
        let mut expected = vec![kit.key(MODEL), kit.key(USER)];
        expected.sort();
        assert_eq!(dependents, expected);
        assert!(terminal(&app).contains(&format!("Renamed: {RENDER} -> {new_rel}")));
        assert!(terminal(&app).contains(&"Renamed tag, updated 2 reference(s) in 2 tag(s)".to_owned()));
    }

    #[test]
    fn single_tag_rename_repairs_only_missing_dependency_records() {
        let kit = kit("refactor-incremental-index");
        for i in 0..40 { kit.write_mcc(&format!("unrelated/tag_{i:03}"), "model", |_| {}); }
        let entries = kit.entries();
        let mut index = kit.index();
        crate::core::source::save_entry_index(kit.game, &kit.root, &entries).unwrap();
        let mut saved_index = index.clone();
        saved_index.set_tag_dependencies("cache-only-obsolete".into(), Vec::new());
        crate::core::source::save_reverse_dependency_index(kit.game, &kit.root, &saved_index).unwrap();
        index.clear_tag(&kit.key(BARREL));
        let entry = entries.iter().find(|entry| entry.key == kit.key(RENDER)).unwrap().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        crate::app::references::DEPENDENCY_READS.with(|reads| *reads.borrow_mut() = Some(Vec::new()));
        crate::core::source::ENTRY_INDEX_WRITES.with(|writes| *writes.borrow_mut() = Some(Vec::new()));
        let start = std::time::Instant::now();
        let result = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.source().names,
                game: Some(kit.game_id()),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "objects\\props\\renamed",
            LockKind::Rename,
            "Renaming tag".into(),
            &tx,
        );
        let done = result.unwrap();
        assert_eq!(done.status, "Renamed tag, updated 2 reference(s) in 2 tag(s)");
        let mut app = app();
        kit.install(&mut app);
        let stamp = app.model.kit_stamp();
        let old_key = &entry.key;
        let new_key = kit.key(r"objects\props\renamed.render_model");
        let expected_links = done.reverse_dependencies.as_ref().unwrap().dependencies_of(&new_key).to_vec();
        let stale = TagDependency { group_tag: entry.group_tag, rel_path: "objects\\stale".to_owned() };
        app.model.kits[0].index_jobs.building_references = true;
        app.model.kits[0].set_tag_references(old_key, Some(vec![stale]));
        assert_eq!(done.old_to_new_keys.get(old_key), Some(&new_key));
        app.handle_folder_refactor_finished(stamp, Ok(done), &ctx());
        let installed = app.model.kits[0].source.as_ref().unwrap().reverse_dependencies.as_ref().unwrap();
        assert!(!installed.contains_tag(old_key));
        assert_eq!(installed.dependencies_of(&new_key).to_vec(), expected_links);
        assert_eq!(
            app.model.kits[0].index_jobs.references_changed_during_build.get(&new_key),
            Some(&Some(expected_links)),
        );
        let reads = crate::app::references::DEPENDENCY_READS.with(|reads| reads.borrow_mut().take().unwrap());
        let writes = crate::core::source::ENTRY_INDEX_WRITES.with(|writes| writes.borrow_mut().take().unwrap());
        let messages: Vec<_> = rx.try_iter().collect();
        let save_errors: Vec<_> = messages.iter().filter_map(|message| match message {
            WorkerMessage::TerminalLine(line) if line.starts_with("Warning: could not save refactor indexes") => Some(line),
            _ => None,
        }).collect();
        assert!(save_errors.is_empty(), "cache persistence failed: {save_errors:?}");
        let saved = crate::core::source::load_reverse_dependency_index(kit.game, &kit.root).unwrap();
        assert!(!saved.contains_tag("cache-only-obsolete"));
        crate::core::source::remove_test_index_source(kit.game, &kit.root);
        eprintln!("rename: {} dependency reads, {} entry writes in {:?}", reads.len(), writes.len(), start.elapsed());
        assert!(reads.len() <= 4, "only the missing record, moved tag, and two rewritten referrers should be read: {} reads", reads.len());
        assert!(writes.len() <= 4, "only affected entry rows should be saved: {} writes", writes.len());
        assert!(!messages.into_iter().any(|message| matches!(message, WorkerMessage::TerminalLine(line) if line.starts_with("Built dependency index"))));
        for referrer in [MODEL, USER] { assert_eq!(render_reference(&kit, referrer).as_deref(), Some("objects\\props\\renamed")); }
    }

    #[test]
    fn indexed_single_tag_refactors_touch_only_affected_rows_and_survive_reopening() {
        for moving in [false, true] {
            for referrers in 0..=2 {
                let kit = kit(&format!("incremental-refactor-{moving}-{referrers}"));
                if referrers < 2 { fs::remove_file(kit.path(USER)).unwrap(); }
                if referrers < 1 {
                    fs::remove_file(kit.path(MODEL)).unwrap();
                    fs::remove_file(kit.path(BARREL)).unwrap();
                }
                let mut entries = kit.entries();
                let mut index = kit.index();
                crate::core::source::save_entry_index(kit.game, &kit.root, &entries).unwrap();
                crate::core::source::save_reverse_dependency_index(kit.game, &kit.root, &index).unwrap();
                let mut old_key = kit.key(RENDER);
                // Repeat using only the indexes loaded back from disk.
                for step in 0..2 {
                    let new_rel = if moving { format!("moved_{step}\\crate") } else { format!("objects\\props\\renamed_{step}") };
                    let entry = entries.iter().find(|entry| entry.key == old_key).unwrap().clone();
                    let (tx, _rx) = std::sync::mpsc::channel();
                    crate::app::references::DEPENDENCY_READS.with(|reads| *reads.borrow_mut() = Some(Vec::new()));
                    crate::core::source::ENTRY_INDEX_WRITES.with(|writes| *writes.borrow_mut() = Some(Vec::new()));
                    let done = run_tag_rename_job_in(
                        RefactorSnapshot {
                            root: &kit.root.clone(),
                            names: &kit.names(),
                            game: Some(GameId::Halo3),
                            all_entries: entries.into(),
                            reverse_dependencies: Some(index),
                        },
                        None,
                        &entry,
                        &new_rel,
                        if moving { LockKind::Move } else { LockKind::Rename },
                        if moving { "Moving tag" } else { "Renaming tag" }.into(),
                        &tx,
                    ).unwrap();
                    let reads = crate::app::references::DEPENDENCY_READS.with(|reads| reads.borrow_mut().take().unwrap());
                    let writes = crate::core::source::ENTRY_INDEX_WRITES.with(|writes| writes.borrow_mut().take().unwrap());
                    assert_eq!(reads.len(), referrers + 1, "only moved and rewritten tags are reread");
                    assert_eq!(writes.len(), referrers + 1, "only affected rows are written");
                    assert!(done.status.contains(&format!("updated {referrers} reference(s) in {referrers} tag(s)")), "{}", done.status);
                    entries = crate::core::source::load_entry_index(kit.game, &kit.root).unwrap();
                    index = crate::core::source::load_reverse_dependency_index(kit.game, &kit.root).unwrap();
                    let new_key = kit.key(&format!("{new_rel}.render_model"));
                    assert!(!entries.iter().any(|entry| entry.key == old_key));
                    assert!(!index.contains_tag(&old_key));
                    assert!(entries.iter().any(|entry| entry.key == new_key));
                    assert!(index.contains_tag(&new_key));
                    assert_eq!(index.len(), entries.len());
                    assert_eq!(index.dependents_for(group_tag("halo3_mcc", "render_model"), &new_rel).len(), referrers);
                    if referrers >= 1 { assert_eq!(render_reference(&kit, MODEL).as_deref(), Some(new_rel.as_str())); }
                    if referrers >= 2 { assert_eq!(render_reference(&kit, USER).as_deref(), Some(new_rel.as_str())); }
                    old_key = new_key;
                }
                crate::core::source::remove_test_index_source(kit.game, &kit.root);
            }
        }
    }

    #[test]
    fn single_tag_refactor_refreshes_external_changes_and_same_count_index_gaps() {
        let kit = kit("incremental-refactor-external");
        let entries = kit.entries();
        let removed_key = kit.key(USER);
        let mut index = kit.index();
        crate::core::source::save_entry_index(kit.game, &kit.root, &entries).unwrap();
        crate::core::source::save_reverse_dependency_index(kit.game, &kit.root, &index).unwrap();
        // Equal counts do not prove coverage: one real record is missing and
        // one obsolete record is present.
        index.clear_tag(&kit.key(MODEL));
        index.set_tag_dependencies("obsolete-key".into(), Vec::new());
        let mode = group_tag("halo3_mcc", "render_model");
        for rel in ["objects\\props\\barrel", "external\\new_parent"] {
            kit.write_mcc(rel, "model", |tag| set_reference(tag, "render model", mode, "objects\\props\\crate"));
        }
        fs::remove_file(kit.path(USER)).unwrap();
        let entry = entries.iter().find(|entry| entry.key == kit.key(RENDER)).unwrap().clone();
        let (tx, _rx) = std::sync::mpsc::channel();
        let done = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "moved\\crate",
            LockKind::Move,
            "Moving tag".into(),
            &tx,
        ).unwrap();
        assert_eq!(done.status, "Moved tag, updated 3 reference(s) in 3 tag(s)");
        // Told of: the tag at both of its paths, and those that name it.
        let told = |rel: &str| {
            let key = file_entry_key(&kit.path(rel));
            let changed = done.changes.iter().find(|changed| changed.entry.as_deref() == Some(key.as_str()));
            changed.map(|changed| changed.change.to.clone())
        };
        assert_eq!(done.changes.len(), 5);
        assert!(matches!(told(RENDER), Some(TagVersion::Missing)));
        assert!(matches!(told("moved\\crate.render_model"), Some(TagVersion::File(_))));
        for rel in [MODEL, BARREL, "external\\new_parent.model"] {
            assert_eq!(render_reference(&kit, rel).as_deref(), Some("moved\\crate"));
            assert!(matches!(told(rel), Some(TagVersion::File(_))), "{rel}");
        }
        let saved = crate::core::source::load_reverse_dependency_index(kit.game, &kit.root).unwrap();
        assert!(!saved.contains_tag("obsolete-key"));
        assert!(!saved.contains_tag(&removed_key));
        assert_eq!(saved.dependents_for(mode, "moved\\crate").len(), 3);
        crate::core::source::remove_test_index_source(kit.game, &kit.root);
    }

    /// With no entry list to save, nothing is saved: an empty list would load
    /// back as a complete index of a kit with no tags.
    #[test]
    fn a_refactor_with_no_entry_list_leaves_no_empty_entry_cache() {
        let root = crate::core::test_kits::unique_temp_dir("refactor-no-entry-list");
        fs::create_dir_all(&root).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        persist_refactor_indexes(
            &root,
            Some(GameId::Halo3),
            &[],
            None,
            &RefactorIndexChanges::default(),
            &tx,
        );
        assert!(crate::core::source::load_entry_index(GameId::Halo3.as_str(), &root).is_none());
        crate::core::source::remove_test_index_source(GameId::Halo3.as_str(), &root);
        let _ = fs::remove_dir_all(&root);
    }

    /// A copy that fails part-way takes back what it copied, so a retry does not
    /// meet a destination that already exists.
    #[cfg(unix)]
    #[test]
    fn a_folder_copy_that_fails_part_way_leaves_nothing_behind() {
        use std::os::unix::fs::PermissionsExt;
        let base = crate::core::test_kits::unique_temp_dir("refactor-copy-cleanup");
        let source = base.join("source");
        fs::create_dir_all(source.join("inner")).unwrap();
        fs::write(source.join("a.model"), b"a").unwrap();
        let locked = source.join("inner").join("b.model");
        fs::write(&locked, b"b").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&locked).is_ok() {
            eprintln!("skipping: this user can read a file with no permissions");
            let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o644));
            let _ = fs::remove_dir_all(&base);
            return;
        }
        let destination = base.join("copy");
        let (tx, _rx) = std::sync::mpsc::channel();

        let error = copy_new_folder_progress(&source, &destination, "Copying", &tx).unwrap_err();

        assert!(!destination.exists(), "the partial copy was removed");
        assert!(error.contains("Nothing was left"), "{error}");
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o644));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_post_refactor_dependency_read_does_not_keep_stale_references() {
        let kit = kit("refactor-index-read-failure");
        let entries = kit.entries();
        let mut index = kit.index();
        let key = kit.key(MODEL);
        fs::remove_file(kit.path(MODEL)).unwrap();
        refresh_reverse_dependency_index_after_refactor(&mut index, &kit.source().source,
            false, &[], &[], std::slice::from_ref(&key), &entries);
        assert!(!index.contains_tag(&key), "failed reads must be retried rather than recorded as current");
    }

    #[test]
    fn a_rename_waits_for_unsaved_edits_and_for_a_running_refactor() {
        let kit = kit("refactor-rename-refused");
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, MODEL);
        edit_field(&mut app, &key, "disappear distance", "4");

        app.handle_browser_action(BrowserAction::RenameTag(kit.key(BARREL)), ctx());
        app.dialogs
            .get_mut::<RenameTagState>()
            .unwrap()
            .new_path_input = "keg".to_owned();
        app.begin_rename_tag(&ctx());
        assert_eq!(app.model.status, "Save or close dirty tags before renaming");
        assert!(
            app.dialogs.get::<RenameTagState>().is_some(),
            "the dialog stays open"
        );
        assert!(kit.path(BARREL).is_file());

        app.model.kits[0].parsed_tags.get_mut(&key).unwrap().test_saved();
        app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: "Moving".to_owned(),
            phase: "Preparing".to_owned(),
            progress: None,
        });
        app.begin_rename_tag(&ctx());
        assert_eq!(app.model.status, "A move/rename is already running");

        // The name itself is checked before either: with the move still
        // running, each name is refused for itself, not for the move.
        for (input, refusal) in [
            ("", "Enter a new tag name"),
            ("sub/keg", "Enter a name only; use Move to choose a folder"),
            (r"sub\keg", "Enter a name only; use Move to choose a folder"),
            ("keg.model", "Enter a name without an extension"),
        ] {
            app.dialogs
                .get_mut::<RenameTagState>()
                .unwrap()
                .new_path_input = input.to_owned();
            app.begin_rename_tag(&ctx());
            assert_eq!(app.model.status, refusal, "{input:?}");
        }
    }

    /// A refactor keys what it moved the way the next scan will: from the
    /// kit's root as given, never its lexical normalization. A root holding a
    /// `.` (or, on Windows, typed with `/`) used to come back as keys no scan
    /// produces, and the moved tag read as "no longer in the source".
    #[test]
    fn a_moved_tag_keeps_the_roots_spelling_in_its_key() {
        let kit = kit("refactor-root-as-given");
        let root = kit.root.join(".").join("objects").join("..");
        let names = kit.names();
        let scan = |rel: &str| {
            crate::core::source::scan_folder_subtree_entries(&root, Path::new(rel), &names).unwrap()
        };
        let entry = scan("objects")
            .into_iter()
            .find(|entry| entry.display_path == RENDER)
            .expect("the crate is scanned under the dotted root");
        assert!(entry.key.contains(".."), "the premise: the scan keeps the root's spelling: {}", entry.key);
        let (tx, _rx) = std::sync::mpsc::channel();
        let done = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &root,
                names: &names,
                game: Some(GameId::Halo3),
                all_entries: Vec::new().into(),
                reverse_dependencies: None,
            },
            None,
            &entry,
            "objects\\moved\\crate",
            LockKind::Move,
            "Moving tag".to_owned(),
            &tx,
        )
        .expect("the move runs");
        let rescanned = scan("objects")
            .into_iter()
            .find(|entry| entry.display_path == "objects\\moved\\crate.render_model")
            .expect("the moved crate is scanned");
        assert_eq!(done.old_to_new_keys.get(&entry.key), Some(&rescanned.key));
    }

    /// A tag move refused by its checks changed nothing, so the last import
    /// stays undoable; one that goes ahead takes the undo away, since
    /// undoing the import afterwards could take part of the move back.
    #[test]
    fn a_refused_tag_move_keeps_the_last_imports_undo() {
        let kit = kit("refactor-keeps-import-undo");
        let mut app = app();
        kit.install(&mut app);
        let entry = kit.entries().into_iter().find(|entry| entry.display_path == RENDER).unwrap();
        app.import.undo_lost = false;

        // The destination is taken by another tag: refused before any write.
        let destination = kit.path("objects\\props\\taken.render_model");
        fs::copy(kit.path(RENDER), &destination).unwrap();
        app.start_tag_rename_job(kit.root.clone(), entry.clone(), "objects\\props\\taken".to_owned(), LockKind::Move, "Moving tag");
        settle(&mut app, "the refused move");
        assert!(!app.import.undo_lost, "a refused move keeps the import's undo");
        fs::remove_file(&destination).unwrap();

        app.start_tag_rename_job(kit.root.clone(), entry, "objects\\moved\\crate".to_owned(), LockKind::Move, "Moving tag");
        settle(&mut app, "the move");
        assert!(kit.path("objects\\moved\\crate.render_model").is_file());
        assert!(app.import.undo_lost, "a move that went ahead takes the undo away");
    }

    /// Moving a tag is the rename job with a new folder: the file lands there and
    /// the referrers follow.
    #[test]
    fn moving_a_tag_into_another_folder_rewrites_its_referrers() {
        let kit = kit("refactor-move-tag");
        let entries = kit.entries();
        let entry = entries
            .iter()
            .find(|entry| entry.display_path == RENDER)
            .unwrap()
            .clone();
        let (tx, _rx) = std::sync::mpsc::channel();

        let done = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.clone().into(),
                reverse_dependencies: Some(kit.index()),
            },
            None,
            &entry,
            "objects\\moved\\crate",
            LockKind::Move,
            "Moving tag".to_owned(),
            &tx,
        )
        .expect("the move runs");

        assert_eq!(done.status, "Moved tag, updated 2 reference(s) in 2 tag(s)");
        assert!(done.moved);
        assert!(kit.path("objects\\moved\\crate.render_model").is_file());
        assert!(!kit.path(RENDER).exists());
        assert_eq!(
            render_reference(&kit, USER).as_deref(),
            Some("objects\\moved\\crate")
        );
        assert_eq!(done.old_to_new_keys.len(), 1);
        assert_eq!(done.all_entries.len(), entries.len());
        assert!(
            done.tree
                .children
                .iter()
                .any(|node| node.label == "objects"),
            "the browser tree is rebuilt from disk"
        );
    }

    /// Tag paths ignore case, so a rename that only changes case is no rename at
    /// all: it is refused by name on every file system. It used to be refused only
    /// where the file system ignores case (the destination "existed": it was the
    /// tag itself), and on a case-sensitive one the job went ahead and rewrote
    /// every reference to the new spelling.
    #[test]
    fn a_case_only_tag_rename_is_refused_on_every_file_system() {
        let kit = kit("refactor-case-only");
        let entries = kit.entries();
        let entry = entries
            .iter()
            .find(|entry| entry.display_path == RENDER)
            .unwrap()
            .clone();
        let (tx, _rx) = std::sync::mpsc::channel();

        let result = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(kit.index()),
            },
            None,
            &entry,
            "objects\\props\\Crate",
            LockKind::Rename,
            "Renaming tag".to_owned(),
            &tx,
        );

        let error = result.err().expect("refused");
        assert!(
            error.starts_with("Tag paths ignore case"),
            "refused by name, not by the file system: {error}"
        );
        assert_eq!(
            render_reference(&kit, USER).as_deref(),
            Some("objects\\props\\crate"),
            "nothing rewritten"
        );
        assert!(kit.path(RENDER).is_file(), "the tag was not moved");

        // Renaming a folder to a case variant is refused by name, everywhere.
        assert_eq!(
            validate_loose_folder_rename_for_test("Props", "props"),
            Err("Tag paths ignore case, so changing only the case would not change any reference"
                .to_owned())
        );
    }

    fn validate_loose_folder_rename_for_test(raw: &str, old: &str) -> Result<String, String> {
        super::folder_rename::validate_loose_folder_rename(raw, old, &[old.to_owned()])
    }

    /// A single rename is journalled like a bulk one: a referrer that can't
    /// be written (read-only here, locked in practice) undoes the whole
    /// rename, so the tag and every referrer are as they were.
    #[test]
    fn a_referrer_that_cannot_be_written_rolls_the_whole_rename_back() {
        let kit = kit("refactor-rollback");
        let entries = kit.entries();
        let index = kit.index();
        let user = kit.path(USER);
        let mut permissions = fs::metadata(&user).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&user, permissions.clone()).unwrap();
        let entry = entries.iter().find(|entry| entry.display_path == RENDER).unwrap().clone();
        let (tx, _rx) = std::sync::mpsc::channel();

        let result = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "objects\\props\\crate2",
            LockKind::Rename,
            "Renaming tag".to_owned(),
            &tx,
        );
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&user, permissions).unwrap();

        assert!(result.is_err(), "the rename is refused");
        assert!(kit.path(RENDER).is_file(), "the tag is back where it was");
        assert!(!kit.path("objects\\props\\crate2.render_model").exists());
        for referrer in [MODEL, USER] {
            assert_eq!(render_reference(&kit, referrer).as_deref(), Some("objects\\props\\crate"), "{referrer}");
        }
    }

    /// A referrer that cannot be read stops the rename before anything
    /// changes: it might reference the tag, and a move that left it behind
    /// would break it. Every move is all or nothing.
    #[test]
    fn a_referrer_that_cannot_be_read_stops_the_rename_before_anything_changes() {
        let kit = kit("refactor-failure");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("levels\\test\\broken", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\props\\crate");
        });
        let entries = kit.entries();
        // Indexed while it still read, then corrupted: trailing bytes fail the
        // read, and the reference it holds is still there to be found.
        let index = kit.index();
        let broken = kit.path("levels\\test\\broken.model");
        let mut bytes = fs::read(&broken).unwrap();
        bytes.extend_from_slice(b"not part of the tag");
        fs::write(&broken, &bytes).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.display_path == RENDER)
            .unwrap()
            .clone();
        let (tx, _rx) = std::sync::mpsc::channel();

        let error = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "objects\\props\\crate2",
            LockKind::Rename,
            "Renaming tag".to_owned(),
            &tx,
        )
        .err()
        .expect("refused");

        assert!(error.contains(r"levels\test\broken.model") && error.contains("no files changed"), "{error}");
        assert!(kit.path(RENDER).is_file(), "the tag stays put");
        assert!(!kit.path("objects\\props\\crate2.render_model").exists());
        assert_eq!(render_reference(&kit, USER).as_deref(), Some("objects\\props\\crate"), "no referrer rewritten");
        assert_eq!(fs::read(&broken).unwrap(), bytes, "the broken tag is untouched");
    }

    /// A tag Baboon can't read at all (the index never had it) whose raw
    /// bytes name the moving tag stops the rename: a move would leave it
    /// pointing at the old place.
    #[test]
    fn an_unreadable_tag_that_names_the_moving_tag_stops_the_rename() {
        let kit = kit("refactor-unreadable-names-it");
        let mode = group_tag("halo3_mcc", "render_model");
        kit.write_mcc("levels\\test\\broken", "model", |tag| {
            set_reference(tag, "render model", mode, "objects\\props\\crate");
        });
        let entries = kit.entries();
        let mut index = kit.index();
        let broken = kit.path("levels\\test\\broken.model");
        let mut bytes = fs::read(&broken).unwrap();
        bytes.extend_from_slice(b"not part of the tag");
        fs::write(&broken, &bytes).unwrap();
        index.clear_tag(&kit.key("levels\\test\\broken.model"));
        let entry = entries
            .iter()
            .find(|entry| entry.display_path == RENDER)
            .unwrap()
            .clone();
        let (tx, _rx) = std::sync::mpsc::channel();

        let error = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "objects\\props\\crate2",
            LockKind::Rename,
            "Renaming tag".to_owned(),
            &tx,
        )
        .err()
        .expect("refused");

        assert!(
            error.contains("can't read") && error.contains(r"levels\test\broken.model"),
            "{error}"
        );
        assert!(kit.path(RENDER).is_file(), "the tag stays put");
        assert!(!kit.path("objects\\props\\crate2.render_model").exists());
        assert_eq!(fs::read(&broken).unwrap(), bytes, "the broken tag is untouched");
    }

    /// A tag Baboon can't read that doesn't name the moving tag is skipped:
    /// one bad tag elsewhere in the kit doesn't block every move.
    #[test]
    fn an_unreadable_tag_that_names_nothing_moved_does_not_stop_the_rename() {
        let kit = kit("refactor-unrelated-unreadable");
        kit.write_mcc("levels\\test\\unrelated", "model", |_| {});
        let entries = kit.entries();
        let index = kit.index();
        // Corrupted after indexing, as above, and forgotten by the index, as
        // a tag that never read would be.
        let broken = kit.path("levels\\test\\unrelated.model");
        let mut bytes = fs::read(&broken).unwrap();
        bytes.extend_from_slice(b"not part of the tag");
        fs::write(&broken, &bytes).unwrap();
        let mut index = index;
        index.clear_tag(&kit.key("levels\\test\\unrelated.model"));
        let entry = entries
            .iter()
            .find(|entry| entry.display_path == RENDER)
            .unwrap()
            .clone();
        assert!(
            entries.iter().any(|entry| entry.display_path == r"levels\test\unrelated.model"),
            "the broken tag is listed"
        );
        let (tx, rx) = std::sync::mpsc::channel();

        let result = run_tag_rename_job_in(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            None,
            &entry,
            "objects\\props\\crate2",
            LockKind::Rename,
            "Renaming tag".to_owned(),
            &tx,
        );

        assert!(result.is_ok(), "{:?}", result.err());
        assert!(kit.path("objects\\props\\crate2.render_model").is_file());
        assert_eq!(render_reference(&kit, USER).as_deref(), Some("objects\\props\\crate2"));
        assert_eq!(fs::read(&broken).unwrap(), bytes, "the broken tag is untouched");
        let lines: Vec<_> = rx
            .try_iter()
            .filter_map(|message| match message {
                WorkerMessage::TerminalLine(line) => Some(line),
                _ => None,
            })
            .collect();
        assert!(
            lines.iter().any(|line| line.contains("Skipped 1 tag(s)") && line.contains("unrelated.model")),
            "{lines:?}"
        );
    }

    #[test]
    fn renaming_a_folder_moves_its_tags_and_rewrites_referrers_outside_it() {
        let kit = kit("refactor-rename-folder");
        let mut app = app();
        kit.install_indexed(&mut app);
        let old_key = kit.key(RENDER);
        kit.open(&mut app, RENDER);
        app.handle_browser_action(BrowserAction::ToggleFavorite(old_key.clone()), ctx());
        app.handle_browser_action(
            BrowserAction::ToggleFolderFavorite(PathBuf::from("objects/props")),
            ctx(),
        );

        app.handle_browser_action(
            BrowserAction::RenameLooseFolder {
                rel_path: PathBuf::from("objects/props"),
                label: "props".to_owned(),
            },
            ctx(),
        );
        {
            let state = app
                .dialogs
                .get_mut::<LooseFolderRenameState>()
                .expect("the dialog opened");
            assert_eq!(state.tag_count, 3);
            assert_eq!(state.outside_referrers.as_deref(), Some(&[USER.to_owned()][..]));
            state.name_input = "Props".to_owned();
        }
        assert!(!app.apply_loose_folder_rename(), "a case-only rename keeps the dialog open");
        assert_eq!(
            app.dialogs
                .get::<LooseFolderRenameState>()
                .unwrap()
                .error
                .as_deref(),
            Some("Tag paths ignore case, so changing only the case would not change any reference")
        );
        app.dialogs
            .get_mut::<LooseFolderRenameState>()
            .unwrap()
            .name_input = "crates".to_owned();
        assert!(app.apply_loose_folder_rename(), "accepted");
        assert!(app.tag_ops.folder_refactor.is_some());
        settle(&mut app, "the folder rename");

        assert!(app.model.status.text().starts_with("Renamed"), "{}", app.model.status);
        assert!(!app.model.status.text().contains("NOT"), "{}", app.model.status);
        assert_eq!(
            tree(&kit),
            vec![
                "levels\\test\\crate_user.model",
                "objects\\crates\\barrel.model",
                "objects\\crates\\crate.model",
                "objects\\crates\\crate.render_model",
            ]
        );
        for referrer in [USER, "objects\\crates\\crate.model"] {
            assert_eq!(
                render_reference(&kit, referrer).as_deref(),
                Some("objects\\crates\\crate"),
                "{referrer}"
            );
        }
        let new_key = kit.key("objects\\crates\\crate.render_model");
        assert!(app.model.kits[0].open_tabs.contains(&new_key));
        assert!(!app.model.kits[0].open_tabs.contains(&old_key));
        assert_eq!(
            app.model.prefs.editing_kit_favorites[0].tags,
            vec![PathBuf::from("objects/crates/crate.render_model")]
        );
        // A favorited folder follows the rename, as its tags do. It used to be
        // left at the old path and then pruned as missing, losing the favorite.
        assert_eq!(
            app.model.prefs.editing_kit_favorites[0].folders,
            vec![PathBuf::from("objects/crates")]
        );
        assert_eq!(app.model.kits[0].active_favorite_folders.len(), 1);
    }

    #[test]
    fn moving_a_folder_carries_its_tags_and_their_references() {
        let kit = kit("refactor-move-folder");
        let (tx, _rx) = std::sync::mpsc::channel();

        let done = run_folder_refactor_job_inner(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            FolderMove { rel_path: &PathBuf::from("objects/props"), destination_parent: &kit.path("levels"), new_name: None, move_folder: true },
            "Moving props",
            None,
            &tx,
        )
        .expect("the move runs");

        assert!(done.moved);
        assert!(!done.status.contains("NOT"), "{}", done.status);
        assert_eq!(
            tree(&kit),
            vec![
                "levels\\props\\barrel.model",
                "levels\\props\\crate.model",
                "levels\\props\\crate.render_model",
                "levels\\test\\crate_user.model",
            ]
        );
        assert_eq!(
            render_reference(&kit, USER).as_deref(),
            Some("levels\\props\\crate")
        );
        assert_eq!(
            render_reference(&kit, "levels\\props\\crate.model").as_deref(),
            Some("levels\\props\\crate")
        );
        assert_eq!(done.old_to_new_keys.len(), 3);
        assert_eq!(
            done.old_to_new_keys.get(&kit.key(USER)),
            None,
            "a referrer outside the folder keeps its key"
        );
    }

    /// A destination whose kit folder is spelled in another letter case (as a
    /// folder picker may return it on Windows) is still inside the kit.
    #[test]
    fn a_destination_spelling_the_kit_root_in_another_case_is_inside_the_kit() {
        let kit = kit("refactor-move-folder-case");
        let (tx, _rx) = std::sync::mpsc::channel();
        let root_name = kit.root.file_name().unwrap().to_string_lossy().to_ascii_uppercase();
        let picked = kit.root.parent().unwrap().join(root_name).join("levels");
        let done = run_folder_refactor_job_inner(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            FolderMove { rel_path: &PathBuf::from("objects/props"), destination_parent: &picked, new_name: None, move_folder: true },
            "Moving props",
            None,
            &tx,
        )
        .expect("the differently spelled destination is inside the kit");
        assert!(done.moved);
        assert!(kit.path(r"levels\props").is_dir());
    }

    #[test]
    fn folder_move_refreshes_only_missing_dependency_records() {
        let kit = kit("folder-refactor-index-gap");
        let entries = kit.entries();
        let mut index = kit.index();
        // A failed earlier dependency read leaves a gap, not a stale index.
        index.clear_tag(&kit.key(USER));
        crate::core::source::save_entry_index(kit.game, &kit.root, &entries).unwrap();
        crate::core::source::save_reverse_dependency_index(kit.game, &kit.root, &index).unwrap();
        crate::app::references::DEPENDENCY_READS.with(|reads| *reads.borrow_mut() = Some(Vec::new()));
        let (tx, _rx) = mpsc::channel();
        let done = run_folder_refactor_job_inner(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: entries.into(),
                reverse_dependencies: Some(index),
            },
            FolderMove { rel_path: &PathBuf::from("objects/props"), destination_parent: &kit.path("levels"), new_name: None, move_folder: true },
            "Moving props",
            None,
            &tx,
        ).unwrap();
        let reads = crate::app::references::DEPENDENCY_READS.with(|reads| reads.borrow_mut().take().unwrap());
        assert_eq!(reads.len(), 5, "one missing dependency read plus four moved/rewritten tags: {reads:?}");
        assert!(!done.status.contains("NOT"), "{}", done.status);
        assert_eq!(render_reference(&kit, USER).as_deref(), Some("levels\\props\\crate"));
        crate::core::source::remove_test_index_source(kit.game, &kit.root);
    }

    /// A copy leaves the original and its referrers alone; the copied tags
    /// reference the copies, not the originals.
    #[test]
    fn copying_a_folder_leaves_the_original_and_points_the_copy_at_itself() {
        let kit = kit("refactor-copy-folder");
        let (tx, _rx) = std::sync::mpsc::channel();

        let done = run_folder_refactor_job_inner(
            RefactorSnapshot {
                root: &kit.root.clone(),
                names: &kit.names(),
                game: Some(GameId::Halo3),
                all_entries: kit.entries().into(),
                reverse_dependencies: Some(kit.index()),
            },
            FolderMove { rel_path: &PathBuf::from("objects/props"), destination_parent: &kit.path("levels"), new_name: None, move_folder: false },
            "Copying props",
            None,
            &tx,
        )
        .expect("the copy runs");

        assert!(!done.moved);
        assert!(done.old_to_new_keys.is_empty());
        assert_eq!(
            tree(&kit),
            vec![
                "levels\\props\\barrel.model",
                "levels\\props\\crate.model",
                "levels\\props\\crate.render_model",
                "levels\\test\\crate_user.model",
                "objects\\props\\barrel.model",
                "objects\\props\\crate.model",
                "objects\\props\\crate.render_model",
            ]
        );
        assert_eq!(
            render_reference(&kit, USER).as_deref(),
            Some("objects\\props\\crate"),
            "the outside referrer keeps the original"
        );
        assert_eq!(
            render_reference(&kit, MODEL).as_deref(),
            Some("objects\\props\\crate")
        );
        assert_eq!(
            render_reference(&kit, "levels\\props\\crate.model").as_deref(),
            Some("levels\\props\\crate")
        );
        assert_eq!(done.all_entries.len(), 7);
    }

    /// A duplicate does not start while an in-place rename is running in the
    /// same workspace: the three container writers exclude one another in
    /// every direction, not only from the rename's side.
    #[test]
    fn a_duplicate_waits_for_a_running_in_place_rename() {
        let kit = kit("refactor-duplicate-during-rename");
        let mut app = app();
        kit.install(&mut app);
        let id = app.model.active_kit_id();
        app.tag_ops.container_rename_running.insert(id);
        app.handle_browser_action(BrowserAction::DuplicateTag(kit.key(MODEL)), ctx());
        assert!(app.dialogs.get::<RenameTagState>().is_none());
        app.tag_ops.container_rename_running.remove(&id);
        app.handle_browser_action(BrowserAction::DuplicateTag(kit.key(MODEL)), ctx());
        assert!(app.dialogs.get::<RenameTagState>().is_some(), "and opens once it is done");
    }

    #[test]
    fn duplicating_a_tag_copies_its_bytes_beside_it() {
        let kit = kit("refactor-duplicate");
        let mut app = app();
        kit.install(&mut app);
        let key = kit.key(MODEL);

        app.handle_browser_action(BrowserAction::DuplicateTag(key.clone()), ctx());
        app.dialogs
            .get_mut::<RenameTagState>()
            .unwrap()
            .new_path_input = "crate_copy".to_owned();
        app.begin_rename_tag(&ctx());

        // The fixture probes the file header to build a key, so wait for
        // the worker's registration message before looking up the copy.
        pump_until(&mut app, "the loose duplicate", |app| {
            app.model.status.text().starts_with("Duplicated ")
        });
        let copy_key = kit.key("objects\\props\\crate_copy.model");
        let copy = kit.path("objects\\props\\crate_copy.model");
        assert_eq!(fs::read(&copy).unwrap(), fs::read(kit.path(MODEL)).unwrap());
        assert_eq!(
            app.model.status,
            format!("Duplicated {MODEL} → {}", copy.display())
        );
        assert!(app.model.entry_for_key(&copy_key).is_some(), "registered in the browser");
        assert!(app.model.kits[0].parsed_tags.contains_key(&copy_key), "and opened clean");
        assert!(!app.model.kits[0].parsed_tags[&copy_key].dirty.is_set());
        assert!(app.dialogs.get::<RenameTagState>().is_none());

        // A name already taken is refused, and nothing is written.
        let barrel = fs::read(kit.path(BARREL)).unwrap();
        app.handle_browser_action(BrowserAction::DuplicateTag(key), ctx());
        app.dialogs
            .get_mut::<RenameTagState>()
            .unwrap()
            .new_path_input = "barrel".to_owned();
        app.begin_rename_tag(&ctx());
        assert!(
            app.dialogs.get::<RenameTagState>().is_some(),
            "the dialog stays open"
        );
        assert_eq!(fs::read(kit.path(BARREL)).unwrap(), barrel);
        assert_eq!(app.model.status, "A tag with that name already exists in this source");
    }

    /// A dirty tag is duplicated with its edit; the original file is not saved.
    #[test]
    fn duplicating_an_edited_tag_copies_the_edit_not_the_file() {
        let kit = kit("refactor-duplicate-dirty");
        let mut app = app();
        kit.install(&mut app);
        let key = kit.open(&mut app, MODEL);
        edit_field(&mut app, &key, "disappear distance", "9");
        let original = fs::read(kit.path(MODEL)).unwrap();

        app.handle_browser_action(BrowserAction::DuplicateTag(key.clone()), ctx());
        app.dialogs
            .get_mut::<RenameTagState>()
            .unwrap()
            .new_path_input = "crate_edited".to_owned();
        app.begin_rename_tag(&ctx());

        pump_until(&mut app, "the edited loose duplicate", |app| {
            app.model.status.text().starts_with("Duplicated ")
        });
        let copy_key = kit.key("objects\\props\\crate_edited.model");
        assert!(app.model.entry_for_key(&copy_key).is_some());
        let copy = TagFile::read(kit.path("objects\\props\\crate_edited.model")).unwrap();
        assert_eq!(real_of(&copy, "disappear distance"), Some(9.0));
        assert_eq!(fs::read(kit.path(MODEL)).unwrap(), original);
        assert!(app.model.kits[0].parsed_tags[&key].dirty.is_set(), "the original stays dirty");
    }

    #[test]
    fn deleting_a_tag_moves_it_to_the_trash_and_forgets_it() {
        let kit = kit("refactor-delete");
        let doomed = "objects\\props\\doomed_by_delete_test.model";
        kit.write_mcc("objects\\props\\doomed_by_delete_test", "model", |_| {});
        let bytes = fs::read(kit.path(doomed)).unwrap();
        let mut app = app();
        kit.install(&mut app);
        // Recovered inside the fixture, which goes with it, rather than into
        // the developer's own application-support folder.
        let recovery = crate::app::tag_ops::scope_recovery_to(&mut app, 0, &kit.base);
        let key = kit.open(&mut app, doomed);
        let generation = app.model.kits[0].generation;
        app.toggle_favorite(&key);
        let favourite = |app: &Baboon| {
            app.model.kits[0]
                .active_favorite_entries
                .iter()
                .any(|entry| entry.display_path.eq_ignore_ascii_case(doomed))
        };
        assert!(favourite(&app), "listed as a favourite before the delete");

        app.handle_browser_action(BrowserAction::DeleteTag(key.clone()), ctx());
        assert!(app.dialogs.get::<DeleteConfirm>().is_some());
        app.begin_delete_tag(&ctx());

        assert!(!kit.path(doomed).exists());
        let destination = app
            .model.status
            .text()
            .strip_prefix(&format!("Deleted {doomed} — moved to "))
            .map(PathBuf::from)
            .unwrap_or_else(|| panic!("{}", app.model.status));
        assert_eq!(fs::read(&destination).unwrap(), bytes, "moved, not destroyed");
        assert!(destination.ends_with(tag_path::to_relative(doomed)));
        assert!(
            destination.starts_with(recovery.canonicalize().unwrap()),
            "not in the kit's recovery folder: {}",
            destination.display()
        );
        assert!(app.model.entry_for_key(&key).is_none());
        assert!(!app.model.kits[0].parsed_tags.contains_key(&key));
        assert_eq!(app.model.kits[0].selected_key, None);
        assert_ne!(app.model.kits[0].generation, generation);
        assert!(app.dialogs.get::<DeleteConfirm>().is_none());
        assert!(!favourite(&app), "a deleted favourite is no longer listed");
    }

    /// A folder renamed while docked browsers show it, or folders inside
    /// it: the panes follow with their view choices, the tags' keywords move
    /// with them, and another workspace's keywords are left alone.
    #[test]
    fn folder_rename_preserves_views_and_keywords_in_the_originating_workspace() {
        let mut app = Baboon::for_test();
        let root = PathBuf::from("C:/test-tags");
        app.install_loaded_source(LoadedSourceData {
            label: "test".into(),
            ..LoadedSourceData::for_test(
                TagSource::LooseFolder {
                    root: root.clone(),
                    game: None,
                    definitions_root: locate_definitions_root(),
                },
                Vec::new(),
            )
        });
        for path in [
            "objects/brute",
            "objects/brute/bitmaps",
            "objects/brute_other",
        ] {
            app.handle_browser_action(
                BrowserAction::OpenFolderBrowser {
                    rel_path: path.into(),
                    label: path.rsplit('/').next().unwrap().into(),
                    open_in_new_tab: true,
                },
                egui::Context::default(),
            );
        }
        let pane_key = folder_pane_key(Path::new("objects/brute"));
        let kit0 = app.model.kits[0].id;
        let pane = app.views[kit0].browser.folder_browsers.get_mut(&pane_key).unwrap();
        pane.assets_view = true;
        pane.asset_bitmaps = false;
        pane.filter = "armor".into();
        pane.search_scope = BrowserSearchScope {
            tags: true,
            folders: false,
            keywords: true,
        };
        let old_key = format!("file:{}", root.join("objects/brute/armor.bitmap").display());
        let new_key = format!("file:{}", root.join("objects/elite/armor.bitmap").display());
        app.model.kits[0].keywords.add(&old_key, "wip");
        let folder_key = |path: &str| {
            crate::core::tag_key::folder_entry_key(&root, &tag_path::relative_tag_path(Path::new(path)))
        };
        app.model.kits[0].keywords.add(&folder_key("objects/brute"), "covenant");
        app.model.kits[0].keywords.add(&folder_key("objects/brute/bitmaps"), "textures");
        app.model.kits[0].keywords.add(&folder_key("objects/brute_other"), "other");
        app.kit_and_view(0).open_tag_pane(&old_key);
        let stamp = app.model.kit_stamp();
        app.add_kit();
        app.model.kits[1].keywords.add(&old_key, "other kit");
        app.handle_folder_refactor_finished(
            stamp,
            Ok(FolderRefactorFinished {
                status: "Renamed".into(),
                lines: Vec::new(),
                tree: TagTree::default(),
                all_entries: Vec::new(),
                reverse_dependencies: None,
                old_to_new_keys: HashMap::from([(old_key.clone(), new_key.clone())]),
                changes: Vec::new(),
                moved: true,
                moved_folder: Some(("objects/brute".into(), "objects/elite".into())),
                moved_folders: Vec::new(),
            }),
            &egui::Context::default(),
        );
        assert_eq!(app.model.active, 1);
        let kit = &app.model.kits[0];
        let view = &app.views[kit0];
        let pane = &view.browser.folder_browsers[&pane_key];
        assert_eq!(pane.rel_path, Path::new("objects/elite"));
        assert_eq!(pane.label, "elite");
        assert!(pane.assets_view && !pane.asset_bitmaps);
        assert_eq!(pane.filter, "armor");
        assert!(pane.search_scope.keywords);
        assert_eq!(pane.cached_generation, u64::MAX);
        assert!(kit.open_tabs.contains(&pane_key));
        assert!(kit.open_tabs.contains(&new_key));
        assert_eq!(kit.keywords.keywords(&new_key), &["wip"]);
        assert!(kit.keywords.keywords(&old_key).is_empty());
        // The folder's keywords, and its folders', follow it; a sibling
        // whose name only starts the same keeps its own.
        assert_eq!(kit.keywords.keywords(&folder_key("objects/elite")), &["covenant"]);
        assert_eq!(kit.keywords.keywords(&folder_key("objects/elite/bitmaps")), &["textures"]);
        assert!(kit.keywords.keywords(&folder_key("objects/brute")).is_empty());
        assert_eq!(kit.keywords.keywords(&folder_key("objects/brute_other")), &["other"]);
        assert_eq!(
            view.browser.folder_browsers[&folder_pane_key(Path::new("objects/brute/bitmaps"))].rel_path,
            Path::new("objects/elite/bitmaps")
        );
        assert_eq!(
            view.browser.folder_browsers[&folder_pane_key(Path::new("objects/brute_other"))].rel_path,
            Path::new("objects/brute_other")
        );
        assert_eq!(app.model.kits[1].keywords.keywords(&old_key), &["other kit"]);
    }

    fn abs_entry(root: &Path, display_path: &str, group_tag: u32) -> TagEntry {
        TagEntry {
            key: file_entry_key(&root.join(tag_path::to_relative(display_path))),
            display_path: display_path.to_owned(),
            group_tag,
            group_name: None,
            location: TagEntryLocation::LooseFile(root.join(tag_path::to_relative(display_path))),
        }
    }

    #[test]
    fn folder_reference_rewrites_point_moved_tags_at_new_folder() {
        let names = TagNameIndex::default();
        let bitmap = parse_group_tag("bitm").unwrap();
        let root = Path::new("C:/kit/tags");
        let source = root.join("objects/old");
        let destination = root.join("objects/new/old");
        let entries = vec![abs_entry(
            root,
            "objects\\old\\decal_road_1.bitmap.bitmap",
            bitmap,
        )];

        let rewrites =
            build_folder_reference_rewrites(root, &source, &destination, &entries, &names);

        assert_eq!(
            rewrites
                .get(&(bitmap, "objects\\old\\decal_road_1.bitmap".to_owned()))
                .cloned(),
            Some("objects\\new\\old\\decal_road_1.bitmap".to_owned())
        );
    }

    #[test]
    fn rewrites_look_for_each_old_path_once_and_for_no_empty_one() {
        let shader = parse_group_tag("rmsh").unwrap();
        let bitmap = parse_group_tag("bitm").unwrap();
        let old = |group, path: &str| ((group, path.to_owned()), "zoeph_test\\bugger".to_owned());
        let rewrites = HashMap::from([
            old(shader, "objects\\characters\\bugger\\bugger"),
            old(bitmap, "Objects\\Characters\\Bugger\\Bugger"),
            old(bitmap, "objects\\characters\\bugger\\arm"),
            old(bitmap, ""),
        ]);
        assert_eq!(
            rewrite_reference_needles(&rewrites),
            ["objects\\characters\\bugger\\arm", "objects\\characters\\bugger\\bugger"]
        );
    }

    #[test]
    fn affected_move_entries_include_moved_tags_and_external_dependents() {
        let shader = parse_group_tag("rmsh").unwrap();
        let model = parse_group_tag("hlmt").unwrap();
        let old_shader = entry("objects\\characters\\jackal\\jackal.shader", shader);
        let new_shader = entry("zoeph_test\\jackal\\jackal.shader", shader);
        let outside_model = entry("objects\\characters\\shared\\shared.model", model);
        let unrelated = entry("objects\\characters\\brute\\brute.model", model);
        let all_entries = vec![old_shader.clone(), outside_model.clone(), unrelated.clone()];
        let old_entries = vec![old_shader.clone()];
        let new_entries = vec![new_shader.clone()];
        let mut rewrites = HashMap::new();
        rewrites.insert(
            (shader, "objects\\characters\\jackal\\jackal".to_owned()),
            "zoeph_test\\jackal\\jackal".to_owned(),
        );
        let mut reverse = TagDependencies::default();
        reverse.set_tag_dependencies(
            outside_model.key.clone(),
            vec![TagDependency {
                group_tag: shader,
                rel_path: "objects\\characters\\jackal\\jackal".to_owned(),
            }],
        );
        reverse.set_tag_dependencies(
            old_shader.key,
            vec![TagDependency {
                group_tag: shader,
                rel_path: "objects\\characters\\jackal\\jackal".to_owned(),
            }],
        );
        reverse.set_tag_dependencies(unrelated.key.clone(), Vec::new());

        let affected = affected_move_rewrite_entries(
            &all_entries,
            &old_entries,
            &new_entries,
            &rewrites,
            Some(&reverse),
        );
        let affected_keys = affected
            .into_iter()
            .map(|entry| entry.key)
            .collect::<HashSet<_>>();

        assert_eq!(affected_keys.len(), 2);
        assert!(affected_keys.contains(&new_shader.key));
        assert!(affected_keys.contains(&outside_model.key));
        reverse.clear_tag(&unrelated.key);
        let uncertain = affected_move_rewrite_entries(&all_entries, &old_entries, &new_entries, &rewrites, Some(&reverse));
        assert_eq!(uncertain.len(), 3, "a tag with unknown dependencies must still be checked");
        assert!(uncertain.iter().any(|entry| entry.key == unrelated.key));

        let unindexed = affected_move_rewrite_entries(&all_entries, &old_entries, &new_entries, &rewrites, None);
        assert_eq!(unindexed.len(), 4, "without an index, check the whole kit and the moved entries");
        assert!(unindexed.iter().any(|entry| entry.key == new_shader.key));
    }
}
