//! The edits the UI collects while it draws and applies afterwards, once
//! nothing borrows the tag: field values, function bytes, block structure,
//! shader parameters, model variants and AI objective task trees.

// The edits themselves are the engine's: these names are where the panes
// find them.
pub(crate) use blam_tags::models::model_variants::{ModelVariantOp, ModelVariantRegionChoice};
pub(crate) use blam_tags::render_method::editing::{
    FunctionOutput, ShaderOp, ShaderParamInitialAnimated, ShaderParamInitialField, ShaderParamOp, ShaderParameterKind,
};
pub(crate) use blam_tags::render_method::editing_halo2::H2ShaderParamOp;
pub(crate) use blam_tags::tag_files::tag_group_editing::block_edits::{BlockEdit, block_capacity, block_count_fits};

#[derive(Clone)]
pub(crate) struct PendingFieldEdit {
    pub(crate) path: String,
    pub(crate) input: String,
}

#[derive(Clone)]
/// Replacement bytes for one function's backing storage.
/// The whole blob is retained so edits can preserve unrecognized layout bytes.
pub(crate) struct FunctionDataOp {
    pub(crate) block_path: String,
    pub(crate) data: Vec<u8>,
}

/// A deferred structural edit to the block at `path`, applied to the tag
/// after the immutable render borrow ends.
#[derive(Clone)]
pub(crate) struct BlockOp {
    pub(crate) path: String,
    pub(crate) kind: BlockEdit,
}

/// One edit to a string list tag's strings, with the game the edit was made
/// for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StringListOp {
    pub(crate) game: Option<blam_tags::game::GameId>,
    pub(crate) edit: blam_tags::string_list::StringListEdit,
}

/// One edit to a scenario's AI objectives, made in the Objectives page:
/// objective `objective`'s task tree, by the task indices the page drew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ObjectiveOp {
    pub(crate) objective: usize,
    pub(crate) edit: ObjectiveEdit,
}

/// Tasks copied with Ctrl+C on the Objectives page, shared as the clipboard
/// holds them. Two are equal when they are the same copy.
#[derive(Clone)]
pub(crate) struct CopiedTasks(pub(crate) std::sync::Arc<[blam_tags::objectives::TaskCopy]>);

impl PartialEq for CopiedTasks {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CopiedTasks {}

impl std::fmt::Debug for CopiedTasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sources: Vec<usize> = self.0.iter().map(|copy| copy.source).collect();
        write!(f, "CopiedTasks({sources:?})")
    }
}

/// An objective copied for [`ObjectiveEdit::PasteObjective`], shared so the
/// op stays cheap to clone; ops compare it by identity.
#[derive(Clone)]
pub(crate) struct CopiedObjective(pub(crate) std::sync::Arc<blam_tags::objectives::ObjectiveCopy>);

impl PartialEq for CopiedObjective {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CopiedObjective {}

impl std::fmt::Debug for CopiedObjective {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CopiedObjective({})", self.0.name)
    }
}

/// What an [`ObjectiveOp`] does, as `blam_tags::objectives` does it: the
/// moves are Sapien's, and a task's tree fields are rebuilt from them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ObjectiveEdit {
    /// Ctrl+Up: one priority step towards the task above, or swap on a tie.
    MoveUp { task: usize },
    /// Ctrl+Down: the task below steps up towards this one.
    MoveDown { task: usize },
    /// Ctrl+Right: the last child of the task above.
    Indent { task: usize },
    /// Ctrl+Left: out of its parent, just below it.
    Outdent { task: usize },
    /// Dropped onto `parent`'s row: its last child, in a priority level of
    /// its own.
    DropInto { task: usize, parent: usize },
    /// Dropped between two rows of `parent`'s list (the top level for
    /// `None`), before the task now at `at` in the list as drawn: a priority
    /// level of its own there.
    DropBetween { task: usize, parent: Option<usize>, at: usize },
    /// The gap below `task`: split the priority level it shares with the
    /// sibling below, or join their two levels.
    ToggleTie { task: usize },
    /// A new task in `parent`'s list at `at`, appended to the block.
    AddTask { parent: Option<usize>, at: usize },
    /// The tasks and everything under each, with every index into the tasks
    /// block repaired.
    DeleteTasks { tasks: Vec<usize> },
    /// A copy of each task, just below it and tied with it; a copied task
    /// under another copied one goes under that one's copy.
    DuplicateTasks { tasks: Vec<usize> },
    /// Copied tasks of this scenario, appended to the block and placed as
    /// `place` says.
    PasteTasks { place: blam_tags::objectives::PastePlace, copies: CopiedTasks },
    /// A cut pasted into another objective: `tasks` (whole subtrees) moved
    /// to objective `to`, appended there and placed as `place` says, then
    /// deleted here. Every index naming a moved task follows it to `to`, so
    /// a squad starting in one still starts in it.
    MoveTasksTo { tasks: Vec<usize>, to: usize, place: blam_tags::objectives::PastePlace },
    /// A new activation script, saved uncompiled as Sapien saves an edit.
    SetActivationScript { task: usize, source: String },
    /// Rebuild a broken tree's links from each task's `parent` and
    /// `priority`.
    RebuildTree,
    /// A new objective, appended to the block: `name`, for zone `zone`, in
    /// editor folder `folder`. The op's `objective` is the index it gets.
    AddObjective { name: String, zone: Option<usize>, folder: Option<usize> },
    /// A new top-level editor folder for the objectives tree. The op's
    /// `objective` is unused.
    AddFolder { name: String },
    /// Put the objective in editor folder `folder` (none for `None`).
    SetFolder { folder: Option<usize> },
    /// Rename the objective.
    Rename { name: String },
    /// Delete the objective and its tasks; what names objectives elsewhere
    /// is repaired as Sapien repairs it.
    DeleteObjective,
    /// Copy the objective, tasks and all, to the end of the block as
    /// `<name>_copy`.
    DuplicateObjective,
    /// Paste a copied objective (from this scenario or another of the same
    /// game) at the end of the block as `name`. The op's `objective` is the
    /// index it gets.
    PasteObjective {
        copy: CopiedObjective,
        name: String,
        how: blam_tags::objectives::ObjectivePaste,
        zone: Option<usize>,
        folder: Option<usize>,
    },
    /// Set the objective's zone (none for `None`).
    SetZone { zone: Option<usize> },
    /// Add area `area` of zone `zone` to task `task`'s areas, or take it out
    /// if the task has it (a click on the area in the 3D view).
    ToggleArea { task: usize, zone: usize, area: usize },
}

impl ObjectiveEdit {
    /// Whether applying it needs the game's index targets: deletes repair
    /// every index into their block, and a paste clears indices past the end.
    pub(crate) fn needs_index_targets(&self) -> bool {
        matches!(self, Self::DeleteTasks { .. } | Self::MoveTasksTo { .. } | Self::DeleteObjective | Self::PasteObjective { .. })
    }
}

