//! The tag operations' dialog state: New Tag, New and Rename Folder, Rename, delete and duplicate.

use super::*;

/// Mandatory confirmation for an in-place Campaign Evolved package duplicate.
/// The destination is deliberately only a leaf: its parent, group, extension,
/// and providing container are all captured from the source entry.
pub(in crate::app) struct ContainerDuplicateConfirm {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    pub(in crate::app) destination_leaf: String,
}

/// Which kind of storage a pending delete will act on. The wording and the
/// warnings differ completely: one moves a file, the other rewrites a pak.
pub(in crate::app) enum DeleteKind {
    Loose,
    Container {
        /// The exact pack that will be rewritten, mod or shipped, with its path.
        target_label: String,
    },
}

/// Mandatory confirmation for deleting a tag.
pub(in crate::app) struct DeleteConfirm {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    pub(in crate::app) display_path: String,
    pub(in crate::app) kind: DeleteKind,
    /// Display paths of the tags that point at this one and will be left
    /// dangling.
    pub(in crate::app) referrers: Vec<String>,
    /// True when no reverse-dependency index was available, so the referrer list
    /// says nothing either way.
    pub(in crate::app) referrers_unavailable: bool,
    pub(in crate::app) has_unsaved_edits: bool,
    /// Scripts that name this item's tags, checked in the background once
    /// the window first draws.
    pub(in crate::app) scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
}

pub(in crate::app) use crate::core::created_tags::DuplicateBackupPaths;

#[derive(Clone, Debug)]
pub(in crate::app) struct NewTagGroup {
    pub(in crate::app) group_tag: u32,
    pub(in crate::app) name: String,
    pub(in crate::app) schema_path: PathBuf,
    pub(in crate::app) extension: String,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct NewTagDialog {
    /// Workspace the dialog was opened for.
    pub(in crate::app) kit: KitId,
    /// The game whose definitions the new tag is built from: one of
    /// [`available_definition_games`](crate::app::documents::saving::available_definition_games).
    pub(in crate::app) game: GameId,
    pub(in crate::app) rel_path: String,
    pub(in crate::app) output_path: Option<PathBuf>,
    pub(in crate::app) groups: Vec<NewTagGroup>,
    pub(in crate::app) selected_group: usize,
    pub(in crate::app) error: Option<String>,
    /// Whether the selected group can actually be created, and why not when it
    /// cannot. `None` for games other than Campaign Evolved, where the question
    /// does not arise: a loose tag is a file, not a package with a native class
    /// behind it.
    ///
    /// Cached rather than computed per frame because answering it parses the
    /// game's whole mapping table; it is refreshed when the group or the game
    /// changes, which is the only time it can move.
    pub(in crate::app) authorability: Option<Authorability>,
}

/// Whether New Tag's selected Campaign Evolved group can be created, and the
/// note shown under the picker either way.
#[derive(Clone, Debug)]
pub(in crate::app) struct Authorability {
    pub(in crate::app) authorable: bool,
    pub(in crate::app) summary: String,
}

/// New Folder for loose and container sources, or Rename Folder for a pending
/// container folder. Loose folders are created on disk; container folders live
/// in the workspace's pending set until a tag lands inside them.
pub(in crate::app) struct ContainerFolderDialog {
    /// Workspace this was raised from. Resolved on apply, because a modeless
    /// dialog outlives the frame that opened it and the user can focus another
    /// workspace in between.
    pub(in crate::app) kit: KitId,
    /// Parent folder, `None` for the container root.
    pub(in crate::app) parent_rel: Option<String>,
    /// Full path of the folder being renamed; `None` when creating one.
    pub(in crate::app) renaming: Option<String>,
    pub(in crate::app) name_input: String,
    pub(in crate::app) focus_input: bool,
    /// Validation failure from the last apply, shown beside the field.
    pub(in crate::app) error: Option<String>,
}

/// The Rename Folder dialog for a loose tags folder.
///
/// What it will change is counted when the dialog opens, so the user confirms
/// against numbers rather than a promise. The apply is the folder move job with
/// the folder's own parent as the destination and the new name as its leaf.
pub(in crate::app) struct LooseFolderRenameState {
    /// Workspace this was raised from; resolved again on apply.
    pub(in crate::app) kit: KitId,
    /// The folder, relative to the tags root.
    pub(in crate::app) rel_path: PathBuf,
    /// Its parent as a tag path (backslashes), empty for the root. Shown
    /// read-only.
    pub(in crate::app) parent_display: String,
    /// Its current name.
    pub(in crate::app) old_name: String,
    pub(in crate::app) name_input: String,
    pub(in crate::app) focus_input: bool,
    /// Validation failure from the last apply, shown beside the field.
    pub(in crate::app) error: Option<String>,
    /// Tags beneath the folder, nested folders included. Each one's path changes.
    pub(in crate::app) tag_count: usize,
    /// Tags outside the folder that reference one inside it, as display paths.
    /// `None` when no dependency index is loaded: the job still finds and
    /// rewrites them, it just cannot be counted up front.
    pub(in crate::app) outside_referrers: Option<Vec<String>>,
    /// Scripts that name this item's tags, checked in the background once
    /// the window first draws.
    pub(in crate::app) scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
}

/// The name dialog's product-level operation. Storage details such as whether
/// an entry comes from a container remain separate; workflow decisions must not
/// be inferred from a pair of booleans that happen to describe the storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum TagNameOperation {
    Rename,
    SaveAsOverlay,
    Duplicate,
}

/// The tag name dialog, with explicit Rename and Move modes. Shows referrers that
/// will be rewritten (preview) and an editable destination path; applying moves
/// the file on disk and rewrites every referencing tag.
pub(in crate::app) struct RenameTagState {
    /// Workspace this was raised from. The confirm applies against the active
    /// kit, and a modeless dialog outlives the frame that opened it, so the
    /// user can focus another game in between; resolving this first is what
    /// keeps the action on the workspace it was started in.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    /// Current display path (a backslash tag path, with extension) — shown
    /// read-only.
    pub(in crate::app) old_display: String,
    /// File extension (kept fixed; the group can't change on rename).
    pub(in crate::app) extension: String,
    /// The explicit operation being performed by this dialog.
    pub(in crate::app) operation: TagNameOperation,
    /// Editable name, or relative path for Move/Save As; no extension.
    pub(in crate::app) new_path_input: String,
    /// Fixed display parent for Duplicate; Rename and Save As retain their
    /// existing path presentation rules.
    pub(in crate::app) fixed_parent: String,
    /// The first draw of a Duplicate dialog focuses and selects this input.
    pub(in crate::app) focus_input: bool,
    /// Display paths of tags that reference this one and will be updated.
    pub(in crate::app) referrers: Vec<String>,
    /// True when no reverse-dependency index was available to list referrers.
    pub(in crate::app) referrers_unavailable: bool,
    /// Source is a Campaign Evolved container: apply writes an override
    /// container instead of moving a loose file + rewriting references.
    pub(in crate::app) is_container: bool,
    /// Source is a brand-new Campaign Evolved tag: apply updates the in-memory
    /// entry rather than writing a container. Move edits its destination path. Implies `is_container`.
    pub(in crate::app) is_new_container: bool,
    /// Whether the whole destination path is editable, or only the leaf name.
    ///
    /// Stored rather than derived from the two booleans above, because it is a
    /// question about the *workflow* and those two describe *storage* — which
    /// is the distinction this module's own note warns about keeping. It is
    /// true for a brand-new tag, whose rename and move are one in-memory edit,
    /// and for Move on a tag already in a pak, where the folder is precisely
    /// the thing being changed. Those two have nothing else in common.
    pub(in crate::app) whole_path_editable: bool,
    /// For a Rename of a tag already in a pak: the pack it would be moved
    /// inside, or `None` when applying writes an overlay container instead.
    ///
    /// Resolved once, when the dialog opens, and then used by *both* the
    /// consequence text and the apply. Deciding it twice is how a dialog comes
    /// to promise one thing and do another — which is exactly what it did while
    /// the text was hard-coded to describe the overlay route.
    pub(in crate::app) in_place_pak: Option<String>,
    /// Scripts that name this item's tags, checked in the background once
    /// the window first draws.
    pub(in crate::app) scripts: Option<crate::app::tag_ops::script_fixes::ScriptCheck>,
}
