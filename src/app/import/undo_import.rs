//! Undo Import: the last same-game import, taken back in one step. Baboon's
//! first file operation with an Undo.
//!
//! The import's rollback journal is kept after it succeeds (a
//! [`Undoable`]): it knows every file the import created and holds the
//! original of every file it replaced. Undoing puts those back and removes
//! the rest, from the summary in Import Tags or the Edit menu. It is offered
//! until Baboon closes or another file operation starts, and refuses, saying
//! why, once an imported file has changed or is open with unsaved edits.

use super::*;
use blam_sim::tag_files::TagKit;
use blam_tags::ChangeCause;
use crate::app::documents::changes::ChangedTag;
use crate::app::documents::commit::written_changes;
use crate::app::shell::FolderRefactorUiState;
use crate::core::folder_merge::Undoable;
use crate::core::tag_key::{file_entry_key, file_key_path, key_identity};

/// The last import, while it can still be undone.
pub(in crate::app) struct ImportUndo {
    /// The kit it went into.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) journal: Undoable,
    /// The recovery batch holding the files it replaced; undoing puts those
    /// back, so the batch goes too.
    pub(in crate::app) recovery_batch: Option<PathBuf>,
    /// What it did: "142 imported · 3 replaced (in recovery folder)".
    pub(in crate::app) summary: String,
}

/// An import that was taken back.
pub(in crate::app) struct UndoneImport {
    /// The kit it had gone into.
    pub(in crate::app) kit: KitId,
    /// What whoever shows one of its tags is told: which came out again, and
    /// which hold what they held before.
    pub(in crate::app) written: Vec<ChangedTag>,
}

impl Baboon {
    /// The last import can no longer be undone: another file operation is
    /// starting, and undoing afterwards could take part of that back too.
    pub(in crate::app) fn forget_import_undo(&mut self) {
        self.import.undo = None;
        self.import.undo_held = None;
        self.import.undo_lost = true;
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.copy.can_undo = false;
        }
    }

    /// Undo the last import, on a worker.
    pub(in crate::app) fn undo_import(&mut self) {
        if self.import.undoing {
            self.model.warning("The port is already being undone");
            return;
        }
        if let Some(lock) = self.tag_ops.folder_refactor.as_ref() {
            self.model.warning(format!("Wait for {} to finish, then undo the port", lock.label));
            return;
        }
        let Some(undo) = self.import.undo.take() else {
            self.model.warning("There is no port to undo");
            return;
        };
        // An imported tag open with unsaved edits would have its file taken
        // away from under them. Every open kit is checked, not only the one
        // ported into: its tab may have been closed and the folder opened
        // again since, and a tag's key is its file, whichever kit holds it.
        let imported: HashSet<String> = undo
            .journal
            .paths()
            .map(|path| key_identity(&file_entry_key(path)))
            .collect();
        let edited = self
            .model
            .kits
            .iter()
            .flat_map(|kit| kit.parsed_tags.iter())
            .find(|(key, document)| document.dirty.is_set() && imported.contains(&key_identity(key)))
            .map(|(key, _)| {
                let path = file_key_path(key).unwrap_or(Path::new(key.as_str()));
                path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
            });
        if let Some(name) = edited {
            self.refuse_import_undo(Some(undo.kit), &format!(
                "{name} has unsaved changes. Save or discard them, then try again."
            ));
            self.import.undo = Some(undo);
            return;
        }
        self.import.undoing = true;
        self.import.undoing_kit = Some(undo.kit);
        // Anything that starts meanwhile and sets this means a failed undo
        // can't be offered again.
        self.import.undo_lost = false;
        // Locked as the port was: a save, edit or rename meanwhile would race
        // the files going back.
        self.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::UndoPort,
            label: UNDO_PORT_LOCK_TITLE.to_owned(),
            phase: "Taking the ported tags back out".to_owned(),
            progress: None,
        });
        self.model.info("Undoing the port");
        let source = self.model.kit(undo.kit).and_then(|kit| kit.source.as_ref());
        let tags = source.map(|source| source.tags.clone());
        self.spawn_job(
            move || WorkerMessage::ImportUndone(undo_import_job(undo, tags.as_ref())),
            |error| WorkerMessage::ImportUndone(Err((format!("Undoing the port crashed: {error}"), None))),
        );
    }

    pub(in crate::app) fn handle_import_undone(
        &mut self,
        result: Result<UndoneImport, (String, Option<Box<ImportUndo>>)>,
        ctx: &egui::Context,
    ) {
        self.import.undoing = false;
        let undoing_kit = self.import.undoing_kit.take();
        // Unlocked first: the kit refreshes below, which a lock refuses.
        if self
            .tag_ops
            .folder_refactor
            .as_ref()
            .is_some_and(|lock| lock.label == UNDO_PORT_LOCK_TITLE)
        {
            self.tag_ops.folder_refactor = None;
        }
        match result {
            Ok(UndoneImport { kit, written }) => {
                self.model.info("Port undone: the tags it added were taken out and any it replaced put back");
                if let Some(dialog) = self
                    .dialogs
                    .get_mut::<TagImportDialog>()
                    .filter(|dialog| dialog.kit == kit)
                {
                    dialog.copy.can_undo = false;
                    dialog.copy.summary = Some(PORT_UNDONE.to_owned());
                    dialog.error = None;
                }
                self.import_landed(kit, written, ctx);
            }
            Err((error, back)) => {
                // Another file operation ran meanwhile, so undoing later
                // could take part of it back too.
                let back = back.filter(|_| !self.import.undo_lost);
                let can_undo = back.is_some();
                self.import.undo = back.map(|back| *back);
                self.refuse_import_undo(undoing_kit, &error);
                if !can_undo
                    && let Some(dialog) = self
                        .dialogs
                        .get_mut::<TagImportDialog>()
                        .filter(|dialog| undoing_kit.is_some_and(|kit| dialog.kit == kit))
                {
                    dialog.copy.can_undo = false;
                }
            }
        }
    }

    /// Say why the import can't be undone, in the status bar and in Import
    /// Tags if it is open for the kit the port went into: another kit's window
    /// is about another port.
    fn refuse_import_undo(&mut self, kit: Option<KitId>, why: &str) {
        let message = format!("Can't undo the port: {why}");
        if let Some(dialog) = self
            .dialogs
            .get_mut::<TagImportDialog>()
            .filter(|dialog| kit.is_some_and(|kit| dialog.kit == kit))
        {
            dialog.error = Some(message.clone());
        }
        self.model.warning(message);
    }
}

/// Undo `undo`'s import, or say why not, handing it back when it can be tried
/// again. `tags` is the reader of the kit it was in, if that is still open.
fn undo_import_job(
    undo: ImportUndo,
    tags: Option<&TagKit>,
) -> Result<UndoneImport, (String, Option<Box<ImportUndo>>)> {
    let ImportUndo {
        kit,
        journal,
        recovery_batch,
        summary,
    } = undo;
    let files: Vec<PathBuf> = journal.paths().map(Path::to_path_buf).collect();
    match journal.undo() {
        Ok(()) => {
            // The undo itself succeeded; a recovery folder left behind is
            // only clutter, so it is said rather than treated as a failure.
            if let Some(batch) = &recovery_batch
                && let Err(error) = fs::remove_dir_all(batch)
            {
                eprintln!("Port undone, but its recovery copies at {} could not be removed: {error}", batch.display());
            }
            let written = tags.map_or_else(Vec::new, |tags| written_changes(tags, &files, ChangeCause::Import));
            Ok(UndoneImport { kit, written })
        }
        Err((error, journal)) => Err((
            error,
            journal.map(|journal| {
                Box::new(ImportUndo {
                    kit,
                    journal: *journal,
                    recovery_batch,
                    summary,
                })
            }),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_undo_refused_by_another_file_operation_says_why() {
        let mut app = Baboon::for_test();
        app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
            kind: crate::app::shell::LockKind::Folder,
            label: "Rename Folder".to_owned(),
            phase: String::new(),
            progress: None,
        });
        app.undo_import();
        assert!(app.model.status.text().contains("Wait for Rename Folder"), "{}", app.model.status);
    }
}
