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
use crate::core::folder_merge::Undoable;
use crate::core::tag_key::{file_entry_key, key_identity};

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
            return;
        }
        let Some(undo) = self.import.undo.take() else {
            self.model.status = "There is no import to undo".to_owned();
            return;
        };
        // An imported tag open with unsaved edits would have its file taken
        // away from under them.
        if let Some(index) = self.model.kit_index(undo.kit) {
            let imported: HashSet<String> = undo
                .journal
                .paths()
                .map(|path| key_identity(&file_entry_key(path)))
                .collect();
            let edited = self.model.kits[index]
                .parsed_tags
                .iter()
                .find(|(key, document)| document.dirty.is_set() && imported.contains(&key_identity(key)))
                .map(|(key, _)| {
                    let path = Path::new(key.strip_prefix("file:").unwrap_or(key));
                    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
                });
            if let Some(name) = edited {
                self.refuse_import_undo(format!(
                    "{name} has unsaved changes. Save or discard them, then try again."
                ));
                self.import.undo = Some(undo);
                return;
            }
        }
        self.import.undoing = true;
        self.model.status = "Undoing the import".to_owned();
        self.spawn_job(
            move || WorkerMessage::ImportUndone(undo_import_job(undo)),
            |error| WorkerMessage::ImportUndone(Err((format!("Undoing the import crashed: {error}"), None))),
        );
    }

    pub(in crate::app) fn handle_import_undone(
        &mut self,
        result: Result<KitId, (String, Option<Box<ImportUndo>>)>,
        ctx: &egui::Context,
    ) {
        self.import.undoing = false;
        match result {
            Ok(kit) => {
                self.model.status =
                    "Import undone: the tags it added were taken out and any it replaced put back"
                        .to_owned();
                if let Some(dialog) = self
                    .dialogs
                    .get_mut::<TagImportDialog>()
                    .filter(|dialog| dialog.kit == kit)
                {
                    dialog.copy.can_undo = false;
                    dialog.copy.summary =
                        Some(if dialog.port { "Port undone" } else { "Import undone" }.to_owned());
                    dialog.error = None;
                }
                if self.model.kit_index(kit).is_some() {
                    self.refresh_after_import(kit, ctx);
                }
            }
            Err((error, back)) => {
                let can_undo = back.is_some();
                self.import.undo = back.map(|back| *back);
                self.refuse_import_undo(error);
                if !can_undo && let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
                    dialog.copy.can_undo = false;
                }
            }
        }
    }

    /// Say why the import can't be undone, in the status bar and in Import
    /// Tags if it is open.
    fn refuse_import_undo(&mut self, why: String) {
        let message = format!("Can't undo the import: {why}");
        if let Some(dialog) = self.dialogs.get_mut::<TagImportDialog>() {
            dialog.error = Some(message.clone());
        }
        self.model.status = message;
    }
}

/// Undo `undo`'s import: the kit it was in, or why not, handing it back
/// when it can be tried again.
fn undo_import_job(undo: ImportUndo) -> Result<KitId, (String, Option<Box<ImportUndo>>)> {
    let ImportUndo {
        kit,
        journal,
        recovery_batch,
        summary,
    } = undo;
    match journal.undo() {
        Ok(()) => {
            if let Some(batch) = &recovery_batch {
                let _ = fs::remove_dir_all(batch);
            }
            Ok(kit)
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
