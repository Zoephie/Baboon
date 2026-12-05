//! The export windows' state: the container-dump confirmation and the extract target prompt.

use super::*;

/// Mandatory confirmation for extracting shipped tags out of a container set.
///
/// Not destructive, but expensive enough to be worth a deliberate answer: it is
/// thousands of decompressed reads and file writes, and the user has to know
/// that before it starts rather than three minutes into a frozen-looking
/// window. Carries its workspace like the other modeless confirms.
pub(in crate::app) struct ContainerDumpConfirm {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) output: PathBuf,
    pub(in crate::app) total: usize,
    pub(in crate::app) scope: ContainerDumpScope,
}

/// Which shipped tags an extraction covers.
///
/// A folder's keys are captured when the confirmation is raised rather than
/// re-derived when it is accepted. A modeless confirm outlives the frame that
/// opened it, and a folder's membership is a snapshot of the tree the user
/// right-clicked: re-walking the tree on accept would let an import or a move
/// in between change which folder's tags get written. What is captured is the
/// key set; `start_container_dump` still resolves those keys (or every shipped
/// tag) against the workspace's entries as they stand when the run starts, so
/// a tag gone since is left out rather than read from a stale entry.
#[derive(Clone)]
pub(in crate::app) enum ContainerDumpScope {
    /// Every `Container` entry in the workspace — the File menu action.
    AllShipped,
    /// Just the tags beneath one browser folder, captured at right-click.
    /// `label` is the folder's display path, for the confirmation wording.
    Folder { label: String, keys: Vec<String> },
}

/// What an extraction that asks for its target game will extract.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum ExtractKind {
    Geometry,
    Animation,
}

/// The window that asks which game's tools an extraction is for, before the
/// folder is picked: the JMS, ASS and JMA versions follow it.
pub(in crate::app) struct ExtractTargetPrompt {
    /// The workspace the tag is in; the extraction runs there, whichever is
    /// active when the window is confirmed.
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: String,
    pub(in crate::app) display_path: String,
    pub(in crate::app) kind: ExtractKind,
    /// The generation the tag comes from: the default, and the option marked
    /// current.
    pub(in crate::app) source: blam_tags::game::Game,
    pub(in crate::app) target: blam_tags::game::Game,
}
