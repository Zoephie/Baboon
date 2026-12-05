//! Changing which tags exist and where: New Tag, renaming and moving tags and
//! folders with their references rewritten, duplicating, deleting, and folders
//! inside a Campaign Evolved container.

use super::*;
use crate::app::shell::{
    ContainerDeleteResult, ContainerDuplicateResult, ContainerRenameFailure, ContainerRenameOutcome, ContainerRenameResult,
    InPlaceWriteFailure, RetiredTag,
    FolderRefactorFinished,
    FolderRefactorProgress, FolderRefactorUiState, OperationNotice, WorkerMessage, spawn_worker,
};
use crate::app::kits::{Kit, KitId, KitMut, KitStamp, KitView};
use blam_tags::paths::is_windows_reserved_name;
use crate::app::mods::{ContainerWriteMode, ContainerWriteOutcome};
use blam_tags::convert::{CONVERSION_PROFILES, apply_editing_kit_mcc_header};
use crate::app::references::{
    collect_tag_dependency_refs, collect_tag_references,
    dependency_entry_reference_path, read_entry_dependencies, reference_path_from_abs_file,
};
use crate::app::editor::{H2TemplateCache, lost_focus_once};
use crate::app::ui_kit::wheel::{combo_box_with_scroll, combo_scroll_next_index};

pub(in crate::app) mod delete;
pub(in crate::app) mod folder_delete;
pub(in crate::app) mod duplicate;
pub(in crate::app) mod rename_in_place;
pub(in crate::app) mod folder_rename;
pub(in crate::app) mod container_folders;
pub(in crate::app) mod new_tag_window;
pub(in crate::app) mod rename_tag_window;
pub(in crate::app) mod delete_confirm;
pub(in crate::app) mod container_duplicate_confirm;
pub(in crate::app) mod container_folder_window;
pub(in crate::app) mod loose_folder_rename_window;
pub(in crate::app) mod single_rename;
pub(in crate::app) mod new_tag;
pub(in crate::app) use new_tag::*;
pub(in crate::app) mod folder_merge_review;
pub(in crate::app) mod folder_merge_ops;
pub(in crate::app) mod refactor;
pub(in crate::app) mod script_fixes;
pub(in crate::app) use refactor::*;
pub(in crate::app) mod group_report;
pub(in crate::app) mod state;
pub(in crate::app) use state::*;

/// Tag operations: New Tag, rename, folder rename and refactor, container
/// folders, delete and duplicate, the operations running per workspace, and the
/// ledger of tags Baboon created.
pub(in crate::app) struct TagOpsFeature {
    /// Kit ids with an in-place duplicate worker currently running.
    pub(in crate::app) container_duplicate_running: HashSet<KitId>,
    /// Kit ids with an in-place rename worker currently running. Mutually
    /// exclusive with the duplicate and delete sets for the same reason they are
    /// with each other: two writers on one `.utoc` race, and each invalidates
    /// the archive handle the other validates against.
    pub(in crate::app) container_rename_running: HashSet<KitId>,
    /// Kit ids with an in-place delete worker currently running.
    pub(in crate::app) container_delete_running: HashSet<KitId>,
    /// Every Campaign Evolved tag this installation created by duplicating
    /// another. Deletion is limited to what is recorded here, because a copy is
    /// otherwise indistinguishable from a tag the game shipped.
    pub(in crate::app) created_tags: CreatedTagLedger,
    pub(in crate::app) folder_refactor: Option<FolderRefactorUiState>,
    pub(in crate::app) folder_merge: Option<folder_merge_review::MergeUi>,
    /// The running tag or folder refactor's apply marker, which its worker
    /// sets just before it changes the first file. The last import stays
    /// undoable until then: a refactor refused by its checks has changed
    /// nothing, and taking the undo away for it lost the import's undo for
    /// no reason. Read, and cleared, when the job finishes.
    pub(in crate::app) refactor_apply: Option<std::sync::Arc<folder_merge_review::MergeControl>>,
}

impl TagOpsFeature {
    /// Whether any in-place container writer (duplicate, rename or delete) is
    /// running for `kit`. The three are mutually exclusive per workspace, and
    /// every one of them checks this one question, both when its window opens
    /// and when it is confirmed, so none can start beside another.
    pub(in crate::app) fn container_write_running(&self, kit: KitId) -> bool {
        self.container_duplicate_running.contains(&kit)
            || self.container_rename_running.contains(&kit)
            || self.container_delete_running.contains(&kit)
    }
}

/// What the tag operation windows commit to. Each acts on the state its
/// window holds, which stays put until the handler has used it.
pub(in crate::app) enum TagOpsCommand {
    /// Save the tags a folder operation asked to have saved first, then run it.
    SaveBeforeFolderOperation,
    CancelFolderOperationSave,
    /// Delete the tag the delete confirmation names.
    Delete,
    DeleteFolder,
    /// Make or rename the folder in the container folder dialog. The dialog
    /// closes only when the name is accepted; a rejection keeps it up with
    /// its reason attached.
    ApplyContainerFolder,
    /// Rename or move the loose folder in its dialog, which closes once the
    /// job has started and otherwise stays up with the reason.
    ApplyLooseFolderRename,
    /// Rename the tag in the rename dialog, which closes on success and
    /// otherwise stays up with a status message.
    Rename,
    /// Create the tag the New Tag window describes.
    CreateNewTag,
    /// Duplicate the container tag at `key` in `kit` as `destination_leaf`.
    DuplicateContainerTag {
        kit: KitId,
        key: String,
        destination_leaf: String,
    },
}

impl Baboon {
    pub(in crate::app) fn apply_tag_ops_command(&mut self, command: TagOpsCommand, ctx: &egui::Context) {
        match command {
            TagOpsCommand::SaveBeforeFolderOperation => self.save_before_folder_operation(),
            TagOpsCommand::CancelFolderOperationSave => { self.dialogs.close::<folder_merge_review::SaveBeforeFolderOperation>(); },
            TagOpsCommand::Delete => self.begin_delete_tag(&ctx.clone()),
            TagOpsCommand::DeleteFolder => self.begin_delete_folder(&ctx.clone()),
            TagOpsCommand::ApplyContainerFolder => {
                if self.apply_container_folder_dialog() {
                    self.dialogs.close::<ContainerFolderDialog>();
                }
            }
            TagOpsCommand::ApplyLooseFolderRename => {
                if self.apply_loose_folder_rename() {
                    self.dialogs.close::<LooseFolderRenameState>();
                }
            }
            TagOpsCommand::Rename => self.begin_rename_tag(ctx),
            TagOpsCommand::CreateNewTag => self.create_new_tag(),
            TagOpsCommand::DuplicateContainerTag {
                kit,
                key,
                destination_leaf,
            } => self.start_container_duplicate(kit, &key, &destination_leaf, &ctx.clone()),
        }
    }
}

/// Give kit `kit` an editing-kit profile rooted at `root`, so its Deleted Tags
/// recovery folder is `<root>/deleted-tags`, and return that folder.
///
/// For tests that delete through the real recovery path. Without a profile,
/// recovery resolves to the user's own application-support folder, and a test
/// would leave batches of deleted tags there.
#[cfg(test)]
pub(in crate::app) fn scope_recovery_to(app: &mut Baboon, kit: usize, root: &Path) -> PathBuf {
    use crate::app::prefs::{CustomEditingKitProfile, EditingKitProfileIdentity};
    let id = uuid::Uuid::new_v4().to_string();
    let game = app.model.kits[kit]
        .source
        .as_ref()
        .and_then(|source| source.game)
        .map_or("halo3_mcc", |game| game.as_str())
        .to_owned();
    app.model.prefs.custom_editing_kit_profiles.push(CustomEditingKitProfile {
        recovery: crate::core::recovery::RecoveryLocation {
            name: "test_kit".into(),
            folder: Some("deleted-tags".into()),
        },
        id: id.clone(),
        name: "Test Kit".into(),
        game,
        root: root.to_path_buf(),
        read_only: false,
        git_tracked: false,
        icon: None,
        tags_folder: None,
        data_folder: None,
    });
    app.model.kits[kit].profile = Some(EditingKitProfileIdentity {
        id,
        name: "Test Kit".into(),
    });
    root.join("deleted-tags")
}

/// A container source for a test: no containers mounted, `entries` listed
/// with their trees built, and no full scan. The shape the duplicate, delete
/// and save-as tests each spelled out field by field.
#[cfg(test)]
pub(in crate::app) fn container_test_source(root: &str, entries: Vec<TagEntry>) -> LoadedSourceData {
    let tree = crate::core::source::build_tree(&entries);
    let group_tree = crate::core::source::build_group_tree(&entries);
    LoadedSourceData {
        tree,
        group_tree,
        all_entries: Vec::new().into(),
        complete_scan: false,
        ..LoadedSourceData::for_test(
            TagSource::IoStoreContainerSet {
                root: PathBuf::from(root),
                containers: Vec::new(),
                index: Arc::new(crate::core::source::ContainerTagIndex::default()),
                packages: Arc::new(crate::core::source::ContainerPackageIndex::default()),
                shipped: Arc::new(crate::core::source::ShippedTagIndex::default()),
            },
            entries,
        )
    }
}
