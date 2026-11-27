//! Port Tags' actions: what its window asks for, applied after it is drawn.
//! Measuring, converting and writing are [`ImportCommand`]s and the workers
//! they start; the window itself is `port_window`.

use super::*;
use crate::app::browser::{format_file_size, local_date};

/// What the Port Tags window asked for this frame.
///
/// Collected rather than applied inline: every one of these needs `&mut self`,
/// and the window is drawn while the dialog is already borrowed.
pub(super) enum ImportDialogAction {
    Resolve,
    BrowseFile,
    BrowseFolder,
    Import,
    /// Stop a port and put the kit back.
    CancelCopy,
    /// Port Tags: empty the Source box.
    ClearSource,
    /// Port Tags: pick where the tags go, in this kit or another.
    BrowseDestination,
    /// Port Tags' Destination set to another kit.
    PortInto(KitTarget),
    /// Port Tags: answer the conflicts as the dropdown says, or ask about
    /// each, then port.
    Port,
    /// Port Tags: close the window.
    Close,
}

/// Port Tags, the window for bringing tags in; see `port_window`.
impl Dialog for TagImportDialog {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        super::port_window::show_port(self, cx)
    }
}

/// Act on what Port Tags asked for this frame.
pub(super) fn dispatch_import_action(dialog: &mut TagImportDialog, action: ImportDialogAction, cx: &Ctx) {
    match action {
        ImportDialogAction::Resolve => cx.send(ImportCommand::ResolveSource),
        ImportDialogAction::BrowseFile => cx.send(ImportCommand::BrowseSourceFile),
        ImportDialogAction::BrowseFolder => cx.send(ImportCommand::BrowseSourceFolder),
        ImportDialogAction::Import => cx.send(ImportCommand::Import),
        ImportDialogAction::CancelCopy => cx.send(ImportCommand::CancelCopy),
        ImportDialogAction::ClearSource => {
            dialog.source_input.clear();
            dialog.source_rel.clear();
            dialog.resolved_input.clear();
            dialog.facts = None;
            dialog.copied_from = None;
            dialog.copy = CopyImport::default();
            dialog.source_game = dialog.target_game.clone();
            dialog.source_game_note.clear();
            dialog.error = None;
            if !dialog.destination_touched {
                dialog.destination_rel = dialog.destination_base.clone();
            }
        }
        ImportDialogAction::BrowseDestination => cx.send(ImportCommand::BrowsePortDestination),
        ImportDialogAction::PortInto(target) => {
            let source = dialog
                .facts
                .as_ref()
                .filter(|_| dialog.facts_are_current())
                .map(|facts| facts.path.clone());
            cx.send(ImportCommand::PortIntoKit {
                target,
                source,
                destination_base: Some(dialog.destination_base.clone()),
                carry: PortCarry {
                    port_from: dialog.port_from,
                    source_kit: dialog.source_kit.clone(),
                },
            });
        }
        ImportDialogAction::Port => {
            let policy = dialog.copy.conflicts;
            if let Some(review) = dialog.copy.review.as_mut() {
                review.apply_policy(policy);
                if review.unanswered() == 0 {
                    cx.send(ImportCommand::Import);
                } else {
                    dialog.copy.deciding = true;
                }
            }
        }
        ImportDialogAction::Close => {}
    }
}

/// A file's size and modified date: "12.0 KB, modified 3 Nov 2026".
pub(super) fn describe_file(info: &crate::core::folder_merge::Fingerprint) -> String {
    let size = format_file_size(info.size);
    match info.modified.and_then(local_date) {
        Some(date) => format!("{size}, modified {date}"),
        None => size,
    }
}
