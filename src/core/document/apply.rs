//! Applying a batch of edits to a document: field values, block structure
//! (with block-index references remapped), function bytes, shader and Halo 2
//! shader parameters, and model variants. Each batch is one undo step.
//!
//! An op that fails before touching the tag leaves it as it was. One that fails
//! after it has started changing it -- a block op whose reference remap fails
//! after the insert, a function byte block cleared and then refused, a model
//! variant's regions cleared and not rebuilt -- still marks the tag dirty, so the
//! partial change can be seen, saved or undone rather than hidden.
//!
//! The edits themselves are the engine's (`blam_tags::tag_files::tag_group_editing`,
//! `render_method::editing(_halo2)`, `tag_function::editing_halo2`,
//! `models::model_variants`); this module batches them, keeps the undo step
//! and says what the batch changed, parses what the GUI typed, and turns
//! their errors into the status lines it shows.

use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::models::model_variants::{ModelVariantOp, apply_model_variant_op};
use blam_tags::render_method::editing::{apply_shader_op, apply_shader_param_op};
use blam_tags::render_method::editing_halo2::{apply_h2_shader_param_op, h2_shader_param_op_failure_may_change};
use blam_tags::string_list::{StringListEdit, apply_string_list_edits};
use blam_tags::tag_files::tag_group_editing::block_edits::{apply_block_deletes, apply_block_edit};
use blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTargets;
use blam_tags::tag_files::tag_group_editing::{
    catch_edit_unwind, caught_edit_panic, set_field_from_input, set_field_value,
};
use blam_tags::tag_function::editing_halo2;
use blam_tags::{H2Function, TagField, TagFieldData, TagFieldType, TagFile};

use crate::core::document::ops::{
    BlockOp, FunctionDataOp, H2ShaderParamOp, PendingFieldEdit, ShaderOp, ShaderParamOp, ObjectiveEdit, ObjectiveOp, StringListOp,
};
use crate::core::document::value::parse_gui_field_value_in_game;
use crate::core::document::{Committed, Dirty, TagDocument};

pub(crate) struct FieldEditOutcome {
    pub(crate) path: String,
    pub(crate) input: String,
    pub(crate) result: Result<(), String>,
}

pub(crate) struct AppliedFieldEdits {
    pub(crate) status: Option<String>,
    pub(crate) outcomes: Vec<FieldEditOutcome>,
}

/// Every kind of edit a tag pane collects while it draws. They are applied
/// together once the draw has finished, behind one undo snapshot.
#[derive(Default, Clone)]
pub(crate) struct DeferredOps {
    pub(crate) pending: Vec<PendingFieldEdit>,
    pub(crate) block_ops: Vec<BlockOp>,
    /// The same per-game catalog used by the picker. Errors refuse structural
    /// edits before any fields or block entries can be changed.
    pub(crate) index_targets: Option<Result<Arc<IndexTargets>, String>>,
    pub(crate) shader_ops: Vec<ShaderOp>,
    pub(crate) shader_param_ops: Vec<ShaderParamOp>,
    pub(crate) h2_shader_param_ops: Vec<H2ShaderParamOp>,
    pub(crate) model_variant_ops: Vec<ModelVariantOp>,
    /// Halo 2 function byte-block writes from the function editor.
    pub(crate) function_data_ops: Vec<FunctionDataOp>,
    /// Edits to a string list tag's strings, applied in order and written
    /// back in one rebuild.
    pub(crate) string_list_ops: Vec<StringListOp>,
    /// Edits to a scenario's AI objective task trees, applied in order.
    pub(crate) objective_ops: Vec<ObjectiveOp>,
}

impl DeferredOps {
    // Both destructure without `..`, so a new kind of op fails to compile
    // until each says whether it counts.
    pub(crate) fn is_empty(&self) -> bool {
        let Self {
            pending,
            block_ops,
            index_targets: _,
            shader_ops,
            shader_param_ops,
            h2_shader_param_ops,
            model_variant_ops,
            function_data_ops,
            string_list_ops,
            objective_ops,
        } = self;
        pending.is_empty()
            && block_ops.is_empty()
            && shader_ops.is_empty()
            && shader_param_ops.is_empty()
            && h2_shader_param_ops.is_empty()
            && model_variant_ops.is_empty()
            && function_data_ops.is_empty()
            && string_list_ops.is_empty()
            && objective_ops.is_empty()
    }

    /// Whether these ops can move fields, not just change their values. By
    /// kind alone, before any of them ran: a popup opened in the frame that
    /// applies them already says the layout it will find
    /// (`pane::colour_popup_layout_stamp`).
    fn change_layout(&self) -> bool {
        let Self {
            pending: _,
            block_ops,
            index_targets: _,
            shader_ops,
            shader_param_ops,
            h2_shader_param_ops,
            model_variant_ops,
            function_data_ops: _,
            string_list_ops,
            objective_ops,
        } = self;
        // An objective op can add or remove tasks.
        !(block_ops.is_empty()
            && shader_ops.is_empty()
            && shader_param_ops.is_empty()
            && h2_shader_param_ops.is_empty()
            && model_variant_ops.is_empty()
            && string_list_ops.is_empty()
            && objective_ops.is_empty())
    }

    /// Whether these ops made elements come, go or move, so that a half-typed
    /// field keyed by element indices may name another element now. A value
    /// typed, and a string's text set, moves nothing. `None` where the kind
    /// does not tell (a shader's option may add a parameter, a task op may
    /// only relink): then the paths that changed do.
    fn moves_elements(&self) -> Option<bool> {
        let Self {
            pending: _,
            block_ops,
            index_targets: _,
            shader_ops,
            shader_param_ops,
            h2_shader_param_ops,
            model_variant_ops,
            function_data_ops: _,
            string_list_ops,
            objective_ops,
        } = self;
        let moves_strings = string_list_ops.iter().any(|op| match &op.edit {
            StringListEdit::Insert { .. } | StringListEdit::Remove { .. } => true,
            StringListEdit::SetText { .. } | StringListEdit::SetId { .. } => false,
        });
        if !block_ops.is_empty() || moves_strings {
            return Some(true);
        }
        let told = shader_ops.is_empty()
            && shader_param_ops.is_empty()
            && h2_shader_param_ops.is_empty()
            && model_variant_ops.is_empty()
            && objective_ops.is_empty();
        told.then_some(false)
    }
}

/// Whether a batch of edits is its own undo step or joins the one open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UndoStep {
    /// A tag pane's per-frame edits: typing into a field keeps extending one
    /// step, and a frame with no edits closes it.
    Coalesce,
    /// A popup, picker or paste confirmed once: one step, closed at once.
    Own,
}

pub(crate) struct AppliedDeferredOps {
    /// The last batch's status line, if any batch set one.
    pub(crate) status: Option<String>,
    /// Per-draft outcomes of the plain field edits.
    pub(crate) outcomes: Vec<FieldEditOutcome>,
    /// The first op that failed (beyond the plain field edits, whose
    /// failures are in `outcomes`), however many ops ran after it.
    pub(crate) failure: Option<String>,
    /// What changed; `None` when every op was refused or set what was there
    /// already.
    pub(crate) committed: Option<Committed>,
}

/// What a run of one kind of op left: the last op's status line, and the
/// first failure, which a later op's success must not hide.
#[derive(Default)]
pub(crate) struct OpsStatus {
    pub(crate) status: Option<String>,
    pub(crate) failure: Option<String>,
}

impl OpsStatus {
    fn succeeded(&mut self, message: String) {
        self.status = Some(message);
    }

    fn failed(&mut self, message: String) {
        if self.failure.is_none() {
            self.failure = Some(message.clone());
        }
        self.status = Some(message);
    }
}

/// Apply one frame's deferred edits to `doc`, resolving typed tag references
/// against `game`: the one entry for ops. A batch that changes the tag,
/// whatever kinds of op it holds, takes (or extends) an undo step and says in
/// [`AppliedDeferredOps::committed`] what it changed; a frame with no ops
/// closes the window.
///
/// The batch runs on the document's tag with the version before it held
/// aside, and that version is put back unless the batch says it wrote and the
/// content differs. So a batch whose every op failed, or set what was there,
/// leaves no step that undoes nothing and keeps the redo history. That leans
/// on every op path touching `dirty` whenever it changed the tag, including a
/// failure part-way and a caught panic; each op loop below says how it does.
///
/// The game has to come from the caller because a `TagDocument` does not carry one:
/// the same bytes can be open in a Campaign Evolved kit and a Halo 3 kit through a
/// reimport, and more usefully, an extension is spelled the same in two games and
/// means different groups — `shader` is CE's `shdr`, Halo 2's `shad` and Halo 3's
/// `rmsh`. `None` is allowed and answers from the curated fallback table, which is
/// right for most of the corpus and wrong in exactly the cases above, so a caller
/// that knows the game should say so.
pub(crate) fn apply_deferred_ops(
    doc: &mut TagDocument,
    ops: DeferredOps,
    label: &str,
    game: Option<crate::core::game::GameId>,
) -> AppliedDeferredOps {
    let mut ops = ops;
    // An edit that sets a field to the value it already holds changes
    // nothing: taken as an edit, it marked the tag modified, took an undo step
    // and cleared the redo history. It still reports as applied, so the box
    // it came from settles. Judged against the tag before the batch, so only
    // for a path no other edit in the batch names: in `[P = 5, P = 3]` with P
    // at 3, the second edit undoes the first.
    let mut edits_per_path = std::collections::HashMap::new();
    if ops.pending.len() > 1 {
        for edit in &ops.pending {
            *edits_per_path.entry(edit.path.clone()).or_insert(0) += 1;
        }
    }
    // Keep parsed values and definitive input errors beside the remaining
    // edits so they report in order without parsing again.
    let mut parsed = Vec::with_capacity(ops.pending.len());
    let mut unchanged = Vec::new();
    for edit in std::mem::take(&mut ops.pending) {
        let current_and_parsed = if edits_per_path.is_empty() || edits_per_path.get(&edit.path) == Some(&1) {
            parse_against_current(doc.tag(), &edit, game)
        } else {
            Ok(None)
        };
        let value = match current_and_parsed {
            Ok(Some((true, _))) => {
                unchanged.push(FieldEditOutcome {
                    path: edit.path,
                    input: edit.input,
                    result: Ok(()),
                });
                continue;
            }
            Ok(Some((false, value))) => Ok(Some(value)),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        ops.pending.push(edit);
        parsed.push(value);
    }
    if ops.is_empty() && !unchanged.is_empty() {
        return AppliedDeferredOps { status: None, outcomes: unchanged, failure: None, committed: None };
    }
    if ops.is_empty() {
        doc.journal.end_edit_window();
        return AppliedDeferredOps { status: None, outcomes: Vec::new(), failure: None, committed: None };
    }
    if let Err(error) = block_edit_targets(&ops) {
        return refused_batch(ops, unchanged, &error);
    }
    if doc.tag().is_halo5() {
        return apply_halo5_ops(doc, ops, parsed, label, unchanged, game);
    }
    let before = doc.now();
    let moves = ops.moves_elements();
    doc.layout_revision += u64::from(ops.change_layout());
    let mut written = Dirty::default();
    let mut applied = apply_ops_to(Arc::make_mut(&mut doc.tag), &mut written, ops, parsed, game);
    if written.is_set() {
        applied.committed = doc.keep_edit(before, label, moves);
    } else {
        doc.tag = before.tag;
    }
    applied.outcomes.extend(unchanged);
    applied
}

/// Halo 5 tags are patched into their original bytes, so a string_id, reference
/// or block count that moves leaves the whole tag unwritable. The batch runs on
/// a copy and lands only if that copy can still be written (asked with
/// `check_writable`, without encoding it), leaving a refused batch no trace in
/// the tag or its history.
fn apply_halo5_ops(
    doc: &mut TagDocument,
    ops: DeferredOps,
    parsed: Vec<Result<Option<TagFieldData>, String>>,
    label: &str,
    unchanged: Vec<FieldEditOutcome>,
    game: Option<crate::core::game::GameId>,
) -> AppliedDeferredOps {
    let (change_layout, moves) = (ops.change_layout(), ops.moves_elements());
    let mut trial = doc.tag().clone();
    let mut written = Dirty::default();
    let mut applied = apply_ops_to(&mut trial, &mut written, ops, parsed, game);
    if let Err(error) = trial.check_writable() {
        let reason = error.to_string();
        for outcome in &mut applied.outcomes {
            outcome.result = Err(reason.clone());
        }
        applied.status = Some(format!("Edit refused: {reason}"));
    } else if written.is_set() {
        let before = doc.now();
        doc.layout_revision += u64::from(change_layout);
        doc.tag = Arc::new(trial);
        applied.committed = doc.keep_edit(before, label, moves);
    }
    applied.outcomes.extend(unchanged);
    applied
}

/// The result of a batch that never ran.
fn refused_batch(
    ops: DeferredOps,
    unchanged: Vec<FieldEditOutcome>,
    reason: &str,
) -> AppliedDeferredOps {
    let mut outcomes: Vec<_> = ops
        .pending
        .into_iter()
        .map(|edit| FieldEditOutcome {
            path: edit.path,
            input: edit.input,
            result: Err(reason.to_owned()),
        })
        .collect();
    outcomes.extend(unchanged);
    let status = format!("Edit refused: {reason}");
    AppliedDeferredOps {
        failure: Some(status.clone()),
        status: Some(status),
        outcomes,
        committed: None,
    }
}

/// An unsuccessful catalog load must never become an empty rule table.
fn block_edit_targets(ops: &DeferredOps) -> Result<Option<Arc<IndexTargets>>, String> {
    // Deleting a task repairs every index into its block, as a block delete
    // does.
    let deletes_tasks = ops.objective_ops.iter().any(|op| op.edit.needs_index_targets());
    if ops.block_ops.is_empty() && !deletes_tasks {
        return Ok(None);
    }
    match ops.index_targets.as_ref() {
        Some(Ok(targets)) => Ok(Some(targets.clone())),
        Some(Err(error)) => Err(error.clone()),
        None => Err("Block edit refused: index-target metadata was not supplied.".to_owned()),
    }
}

/// Apply `ops` to `tag` whole, for a caller that keeps or drops the tag itself (a
/// Replace's candidate copy): the first edit that fails is the error, and the tag may
/// then be part-changed.
pub(crate) fn apply_ops_to_tag(
    tag: &mut TagFile,
    ops: DeferredOps,
    game: Option<crate::core::game::GameId>,
) -> Result<(), String> {
    let parsed = ops.pending.iter().map(|_| Ok(None)).collect();
    let applied = apply_ops_to(tag, &mut Dirty::default(), ops, parsed, game);
    match applied.outcomes.into_iter().find_map(|outcome| outcome.result.err()) {
        Some(error) => Err(error),
        None => applied.failure.map_or(Ok(()), Err),
    }
}

/// Apply `ops` to `tag`. `parsed` runs beside `ops.pending`: a value or input
/// error already determined, or `Ok(None)` to parse at the time of the edit.
fn apply_ops_to(
    tag: &mut TagFile,
    dirty: &mut Dirty,
    ops: DeferredOps,
    parsed: Vec<Result<Option<TagFieldData>, String>>,
    game: Option<crate::core::game::GameId>,
) -> AppliedDeferredOps {
    let targets = match block_edit_targets(&ops) {
        Ok(targets) => targets,
        Err(error) => return refused_batch(ops, Vec::new(), &error),
    };
    let DeferredOps {
        pending,
        block_ops,
        index_targets: _,
        shader_ops,
        shader_param_ops,
        h2_shader_param_ops,
        model_variant_ops,
        function_data_ops,
        string_list_ops,
        objective_ops,
    } = ops;
    let applied = apply_parsed_pending_edits(tag, pending, parsed, dirty, game);
    let mut status = applied.status;
    let mut failure = None;
    let mut keep = |next: OpsStatus| {
        if next.status.is_some() {
            status = next.status;
        }
        if failure.is_none() {
            failure = next.failure;
        }
    };
    // A task's activation script edited as a plain field (in Tag Fields, or
    // the task's properties) is saved as Sapien saves one: uncompiled, its
    // compiled script's index cleared, for Sapien or Tool to compile.
    keep(mark_edited_activation_scripts(tag, &applied.outcomes, dirty));
    // Every op kind below carries element indices taken from the layout the
    // pane drew this frame (string cells, `parameters[N]/animated parameters`,
    // a variant index, a function's block path), so all of them apply before
    // the block ops: a Delete, Insert, Reorder or Paste in the same batch
    // would otherwise shift element N first and the op would land on another
    // element, or fail to resolve. String cells also go before a drag
    // reorders the complete entries (including all language offsets).
    keep(apply_string_list_ops(tag, string_list_ops, dirty));
    keep(apply_shader_ops(tag, shader_ops, dirty));
    keep(apply_shader_param_ops(tag, shader_param_ops, dirty));
    keep(apply_h2_shader_param_ops(tag, h2_shader_param_ops, dirty, game));
    keep(apply_model_variant_ops(tag, model_variant_ops, dirty));
    keep(apply_function_data_ops(tag, function_data_ops, dirty));
    keep(apply_objective_ops(tag, &objective_ops, dirty, targets.as_deref()));
    if let Some(targets) = targets {
        keep(apply_block_ops_with_targets(tag, block_ops, dirty, &targets));
    }
    AppliedDeferredOps {
        status,
        outcomes: applied.outcomes,
        failure,
        committed: None,
    }
}

/// Whether `edit` leaves the field unchanged, and the value it parses to.
/// A backed numeric scalar's parse error is definitive before a mutable
/// lookup would copy the shared blocks on its path. Leave other failures to
/// the setter, which may need to report a path or absent sub-chunk first.
fn parse_against_current(
    tag: &TagFile,
    edit: &PendingFieldEdit,
    game: Option<crate::core::game::GameId>,
) -> Result<Option<(bool, TagFieldData)>, String> {
    let root = tag.root();
    let Some(field) = root.field_path(&edit.path) else {
        return Ok(None);
    };
    let parsed = match parse_gui_field_value_in_game(&field, &edit.input, game) {
        Ok(value) => value,
        Err(error) if is_backed_numeric_scalar(&field) => return Err(error),
        Err(_) => return Ok(None),
    };
    let unchanged = match &parsed {
        TagFieldData::Data(bytes) => field.as_data().map(|current| current == bytes.as_slice()),
        _ => field.value().map(|current| same_stored_value(current, &parsed)),
    };
    Ok(unchanged.map(|unchanged| (unchanged, parsed)))
}

fn is_backed_numeric_scalar(field: &TagField<'_>) -> bool {
    use TagFieldType::*;
    matches!(
        field.field_type(),
        CharInteger | ShortInteger | LongInteger | Int64Integer
            | ByteInteger | WordInteger | DwordInteger | QwordInteger
            | Angle | Real | RealSlider | RealFraction
            | CharBlockIndex | ShortBlockIndex | LongBlockIndex
            | CustomCharBlockIndex | CustomShortBlockIndex | CustomLongBlockIndex
    ) && field.value().is_some()
}

/// Whether two values of a field store the same thing. The option names an
/// enum or flags value read from the tag carries are left out of `current`;
/// a parsed value has none. `==` settles every unequal pair, but it takes
/// `0.0` and `-0.0` as equal, and an edit that only flips a zero's sign still
/// changes the tag, so the floats an equal pair holds are compared by their
/// bits as well.
fn same_stored_value(current: TagFieldData, parsed: &TagFieldData) -> bool {
    let current = without_option_names(current);
    current == *parsed && float_bits(&current) == float_bits(parsed)
}

/// The bits of every float `value` holds, in order, zero-padded; all zeros
/// for a value with none. Only for telling apart values `==` calls equal,
/// which differ at most in a zero's sign.
fn float_bits(value: &TagFieldData) -> [u32; 4] {
    use blam_tags::TagFieldData as D;
    let floats = match value {
        D::Angle(v) | D::Real(v) | D::RealSlider(v) | D::RealFraction(v) => [*v, 0.0, 0.0, 0.0],
        D::RealPoint2d(p) => [p.x, p.y, 0.0, 0.0],
        D::RealPoint3d(p) => [p.x, p.y, p.z, 0.0],
        D::RealVector2d(v) => [v.i, v.j, 0.0, 0.0],
        D::RealVector3d(v) => [v.i, v.j, v.k, 0.0],
        D::RealQuaternion(q) => [q.i, q.j, q.k, q.w],
        D::RealEulerAngles2d(e) => [e.yaw, e.pitch, 0.0, 0.0],
        D::RealEulerAngles3d(e) => [e.yaw, e.pitch, e.roll, 0.0],
        D::RealPlane2d(p) => [p.i, p.j, p.d, 0.0],
        D::RealPlane3d(p) => [p.i, p.j, p.k, p.d],
        D::RealRgbColor(c) => [c.red, c.green, c.blue, 0.0],
        D::RealArgbColor(c) => [c.alpha, c.red, c.green, c.blue],
        D::RealHsvColor(c) => [c.hue, c.saturation, c.value, 0.0],
        D::RealAhsvColor(c) => [c.alpha, c.hue, c.saturation, c.value],
        D::AngleBounds(b) | D::RealBounds(b) | D::FractionBounds(b) => [b.lower, b.upper, 0.0, 0.0],
        _ => [0.0; 4],
    };
    floats.map(f32::to_bits)
}

/// `value` with the option names an enum or flags value resolves to dropped,
/// leaving only what is stored.
fn without_option_names(value: blam_tags::TagFieldData) -> blam_tags::TagFieldData {
    use blam_tags::TagFieldData as D;
    match value {
        D::CharEnum { value, .. } => D::CharEnum { value, name: None },
        D::ShortEnum { value, .. } => D::ShortEnum { value, name: None },
        D::LongEnum { value, .. } => D::LongEnum { value, name: None },
        D::ByteFlags { value, .. } => D::ByteFlags { value, names: Vec::new() },
        D::WordFlags { value, .. } => D::WordFlags { value, names: Vec::new() },
        D::LongFlags { value, .. } => D::LongFlags { value, names: Vec::new() },
        other => other,
    }
}

/// Apply a frame's string list edits as one rebuild of the tag's strings.
///
/// The rebuild can fail after it has started writing (a reference that will
/// not take its value, the substitution pairs after the strings), so a
/// failure marks the trial as possibly changed. The document already compares
/// the trial with its pre-edit tag, including offsets and substitution pairs.
fn apply_string_list_ops(tag: &mut TagFile, ops: Vec<StringListOp>, dirty: &mut Dirty) -> OpsStatus {
    let mut report = OpsStatus::default();
    let Some(game) = ops.first().map(|op| op.game) else {
        return report;
    };
    let edits: Vec<_> = ops.into_iter().map(|op| op.edit).collect();
    let result = caught_edit_panic(|| apply_string_list_edits(tag, game, &edits))
        .unwrap_or_else(|panic| Err(panic.to_string()));
    match result {
        Ok(summary) => {
            dirty.touch();
            report.succeeded(summary);
        }
        Err(error) => {
            dirty.touch();
            report.failed(format!("String list edit failed: {error}"));
        }
    }
    report
}

/// Apply a frame's objective edits in order. Each reads the tree as the one
/// before left it, so a refused edit stops the rest: their task indices were
/// taken from the page as drawn, and may no longer name the same tasks.
fn apply_objective_ops(
    tag: &mut TagFile,
    ops: &[ObjectiveOp],
    dirty: &mut Dirty,
    targets: Option<&IndexTargets>,
) -> OpsStatus {
    use blam_tags::objectives as obj;
    let mut report = OpsStatus::default();
    for op in ops {
        let o = op.objective;
        // An error is (message, started): `started` when the edit may have
        // written part of itself, a failed write or a panic part-way (as
        // `apply_h2_shader_param_ops` counts one). A refusal decided before
        // anything was written leaves the tag, and so `dirty`, untouched:
        // touching it kept an undo step that undid nothing.
        let unsupplied = || ("index-target metadata was not supplied".to_owned(), false);
        let result = caught_edit_panic(|| -> Result<bool, (String, bool)> {
            let changed = match &op.edit {
                ObjectiveEdit::MoveUp { task } => obj::edit_task_tree(tag, o, |t| t.move_up(*task)),
                ObjectiveEdit::MoveDown { task } => obj::edit_task_tree(tag, o, |t| t.move_down(*task)),
                ObjectiveEdit::Indent { task } => obj::edit_task_tree(tag, o, |t| t.indent(*task)),
                ObjectiveEdit::Outdent { task } => obj::edit_task_tree(tag, o, |t| t.outdent(*task)),
                ObjectiveEdit::DropInto { task, parent } => {
                    obj::edit_task_tree(tag, o, |t| t.drop_into(*task, *parent))
                }
                ObjectiveEdit::DropBetween { task, parent, at } => {
                    obj::edit_task_tree(tag, o, |t| t.drop_between(*task, *parent, *at))
                }
                ObjectiveEdit::ToggleTie { task } => obj::edit_task_tree(tag, o, |t| t.toggle_tie(*task)),
                ObjectiveEdit::AddTask { parent, at } => obj::add_task(tag, o, *parent, *at).map(|_| true),
                ObjectiveEdit::DeleteTasks { tasks } => {
                    let targets = targets.ok_or_else(unsupplied)?;
                    obj::delete_tasks(tag, o, tasks, targets).map(|_| true)
                }
                ObjectiveEdit::DuplicateTasks { tasks } => obj::duplicate_tasks(tag, o, tasks).map(|new| !new.is_empty()),
                ObjectiveEdit::PasteTasks { place, copies } => {
                    obj::paste_tasks(tag, o, &copies.0, *place).map(|new| !new.is_empty())
                }
                ObjectiveEdit::MoveTasksTo { tasks, to, place } => {
                    let targets = targets.ok_or_else(unsupplied)?;
                    move_tasks_to(tag, o, tasks, *to, *place, targets)
                }
                ObjectiveEdit::SetActivationScript { task, source } => {
                    obj::set_activation_script(tag, o, *task, source).map(|()| true)
                }
                ObjectiveEdit::RebuildTree => rebuild_task_tree(tag, o),
                ObjectiveEdit::AddObjective { name, zone, folder } => {
                    obj::add_objective(tag, name, *zone, *folder).map(|_| true)
                }
                ObjectiveEdit::AddFolder { name } => obj::add_editor_folder(tag, name).map(|_| true),
                ObjectiveEdit::SetFolder { folder } => obj::set_objective_folder(tag, o, *folder),
                ObjectiveEdit::Rename { name } => obj::rename_objective(tag, o, name),
                ObjectiveEdit::SetZone { zone } => obj::set_objective_zone(tag, o, *zone),
                ObjectiveEdit::ToggleArea { task, zone, area } => obj::toggle_task_area(tag, o, *task, *zone, *area).map(|_| true),
                ObjectiveEdit::DeleteObjective => {
                    let targets = targets.ok_or_else(unsupplied)?;
                    obj::delete_objective(tag, o, targets).map(|()| true)
                }
                ObjectiveEdit::DuplicateObjective => obj::duplicate_objective(tag, o).map(|_| true),
                ObjectiveEdit::PasteObjective { copy, name, how, zone, folder } => {
                    let targets = targets.ok_or_else(unsupplied)?;
                    obj::paste_objective(tag, &copy.0, name, *how, *zone, *folder, targets).map(|_| true)
                }
            };
            changed.map_err(|error| (error.to_string(), objective_failure_may_have_written(&error)))
        })
        .map_err(|panic| (panic.to_string(), true))
        .and_then(|result| result);
        match result {
            Ok(changed) => {
                if changed {
                    dirty.touch();
                }
            }
            Err((error, started)) => {
                if started {
                    dirty.touch();
                }
                report.failed(format!("Objective edit failed: {error}"));
                break;
            }
        }
    }
    report
}

/// Whether an objective edit that failed with `error` may have written part
/// of itself. blam-tags' objectives edits return `NoSuchObjective`, `Tree`
/// and `Edit` only from the checks they make before writing; `Write` comes
/// from a write (or from a check, counted as one to be safe).
fn objective_failure_may_have_written(error: &blam_tags::objectives::ObjectiveError) -> bool {
    matches!(error, blam_tags::objectives::ObjectiveError::Write(_))
}

/// Move `tasks` of objective `from` (whole subtrees: a task under a moved
/// one is in `tasks` too) to objective `to`, appended there and placed as
/// `place` says, then delete them from `from`. Every index into `from`'s
/// tasks that names a moved task (a squad's `initial task`, …) is pointed at
/// its copy in `to`, its objective with it, before the delete, so the
/// delete clears none of them; the rest follow the delete as usual.
fn move_tasks_to(
    tag: &mut TagFile,
    from: usize,
    tasks: &[usize],
    to: usize,
    place: blam_tags::objectives::PastePlace,
    targets: &IndexTargets,
) -> Result<bool, blam_tags::objectives::ObjectiveError> {
    use blam_tags::objectives as obj;
    if tasks.is_empty() {
        return Ok(false);
    }
    if from == to {
        return Err(obj::ObjectiveError::Write("a move within one objective is a drop, not a paste".into()));
    }
    let copies = obj::copy_tasks(tag, from, tasks)?;
    let moved: HashMap<usize, usize> =
        copies.iter().map(|copy| copy.source).zip(obj::paste_tasks(tag, to, &copies, place)?).collect();
    repoint_task_references(tag, from, to, &moved, targets).map_err(obj::ObjectiveError::Write)?;
    obj::delete_tasks(tag, from, tasks, targets)?;
    Ok(true)
}

/// Point every index into objective `from`'s tasks that names a key of
/// `moved` at its value in objective `to`, setting the objective beside it
/// (the index's selector, the one index into the objectives block in the
/// same struct naming `from`) to `to`. An index whose objective can't be
/// told apart is left for the delete to clear.
fn repoint_task_references(
    tag: &mut TagFile,
    from: usize,
    to: usize,
    moved: &HashMap<usize, usize>,
    targets: &IndexTargets,
) -> Result<(), String> {
    use blam_tags::tag_files::tag_group_editing::block_references::path_without_field_ordinals;
    use blam_tags::TagStruct;
    let Some(objectives) = tag
        .root()
        .field(blam_tags::objectives::OBJECTIVES_BLOCK)
        .and_then(|field| field.definition().as_block())
        .map(|block| block.name().to_owned())
    else {
        return Ok(());
    };
    let from_tasks = path_without_field_ordinals(&blam_tags::objectives::tasks_path(from));
    fn segment(path: &str, field: &TagField<'_>) -> String {
        let segment = format!("{}#{}", field.clean_name(), field.ordinal());
        if path.is_empty() { segment } else { format!("{path}/{segment}") }
    }
    let index = |field: &TagField<'_>| field.value().and_then(|value| value.int_any()).and_then(|value| usize::try_from(value).ok());
    fn walk<'a>(holder: TagStruct<'a>, path: &str, visit: &mut dyn FnMut(TagStruct<'a>, &str)) {
        visit(holder, path);
        for field in holder.fields_all() {
            let field_path = segment(path, &field);
            if let Some(block) = field.as_block() {
                for (i, element) in block.iter().enumerate() {
                    walk(element, &format!("{field_path}[{i}]"), visit);
                }
            } else if let Some(array) = field.as_array() {
                for (i, element) in array.iter().enumerate() {
                    walk(element, &format!("{field_path}[{i}]"), visit);
                }
            } else if let Some(inner) = field.as_struct() {
                walk(inner, &field_path, visit);
            }
        }
    }
    let root = tag.root();
    let mut edits: Vec<(String, TagFieldData)> = Vec::new();
    walk(root, "", &mut |holder, path| {
        let selectors: Vec<TagField<'_>> = holder
            .fields_all()
            .filter(|field| field.definition().block_index_target().is_some_and(|target| target.name() == objectives))
            .filter(|field| index(field) == Some(from))
            .collect();
        let [selector] = selectors.as_slice() else { return };
        for field in holder.fields_all() {
            if !targets.is_annotated(holder, field) {
                continue;
            }
            let Some(&new) = index(&field).and_then(|task| moved.get(&task)) else { continue };
            let points_here = targets
                .resolve_field(root, holder, path, field)
                .is_some_and(|target| path_without_field_ordinals(&target.path) == from_tasks);
            if !points_here {
                continue;
            }
            let (Some(task), Some(objective)) = (
                field.value().and_then(|value| value.with_int(new as i64)),
                selector.value().and_then(|value| value.with_int(to as i64)),
            ) else {
                continue;
            };
            edits.push((segment(path, &field), task));
            edits.push((segment(path, selector), objective));
        }
    });
    edits.dedup_by(|a, b| a.0 == b.0);
    let mut root = tag.root_mut();
    for (path, value) in edits {
        root.field_path_mut(&path)
            .ok_or_else(|| format!("{path} no longer resolves"))?
            .set(value)
            .map_err(|error| format!("could not rewrite {path}: {error:?}"))?;
    }
    Ok(())
}

/// Rebuild objective `o`'s tree from its tasks' parents and priorities.
fn rebuild_task_tree(tag: &mut TagFile, o: usize) -> Result<bool, blam_tags::objectives::ObjectiveError> {
    use blam_tags::objectives as obj;
    let objective = obj::objective(tag, o).ok_or(obj::ObjectiveError::NoSuchObjective(o))?;
    let (_, links) = obj::read_links(objective)?;
    let parents: Vec<i16> = links.iter().map(|l| l.parent).collect();
    let priorities: Vec<i16> = links.iter().map(|l| l.priority).collect();
    let tree = obj::TaskTree::from_parents(&parents, &priorities);
    Ok(obj::write_task_tree(tag, o, &tree)? > 0)
}

/// After a batch of field edits: any that set the `script source` of a
/// task's activation script mark that script edited and clear its compiled
/// script's index, as [`blam_tags::objectives::set_activation_script`] does.
/// A script it could not mark is reported, not dropped: the source the field
/// edit saved stays, but Sapien or Tool may not know to recompile it.
fn mark_edited_activation_scripts(tag: &mut TagFile, outcomes: &[FieldEditOutcome], dirty: &mut Dirty) -> OpsStatus {
    let mut report = OpsStatus::default();
    for outcome in outcomes.iter().filter(|outcome| outcome.result.is_ok()) {
        let Some((objective, task)) = activation_script_source_path(&outcome.path) else { continue };
        let Some((source, _)) = blam_tags::objectives::activation_script(tag, objective, task) else { continue };
        match blam_tags::objectives::set_activation_script(tag, objective, task, &source) {
            Ok(()) => dirty.touch(),
            Err(error) => {
                // It may have marked the script edited before it failed.
                dirty.touch();
                report.failed(format!(
                    "Task {task} of objective {objective}: its script was saved but not marked for recompiling: {error}"
                ));
            }
        }
    }
    report
}

/// The objective and task whose activation script's source `path` names:
/// `ai objectives[o]/tasks[t]/activation script[0]/script source`, each
/// segment perhaps with a `#ordinal` after its name.
fn activation_script_source_path(path: &str) -> Option<(usize, usize)> {
    let segments: Vec<&str> = path.split('/').collect();
    let [objectives, tasks, fragment, source] = segments.as_slice() else { return None };
    let named = |segment: &str, name: &str| -> Option<Option<usize>> {
        let (head, index) = match segment.split_once('[') {
            Some((head, rest)) => (head, Some(rest.strip_suffix(']')?.parse().ok()?)),
            None => (segment, None),
        };
        let head = head.split_once('#').map_or(head, |(head, _)| head);
        (head == name).then_some(index)
    };
    let objective = named(objectives, blam_tags::objectives::OBJECTIVES_BLOCK)??;
    let task = named(tasks, "tasks")??;
    named(fragment, "activation script")?;
    named(source, "script source")?;
    Some((objective, task))
}

/// Apply `edits` in order, parsing each. Production goes through
/// [`apply_deferred_ops`]; this is the field-edit path on its own, for tests.
#[cfg(test)]
pub(crate) fn apply_pending_edits(
    tag: &mut TagFile,
    edits: Vec<PendingFieldEdit>,
    dirty: &mut Dirty,
    game: Option<crate::core::game::GameId>,
) -> AppliedFieldEdits {
    let parsed = std::iter::repeat_with(|| Ok(None)).take(edits.len()).collect();
    apply_parsed_pending_edits(tag, edits, parsed, dirty, game)
}

/// [`apply_pending_edits`], reusing values and input errors already parsed
/// for paths no other edit in the batch names. Other edits parse in order
/// so they see any previous changes to their field.
fn apply_parsed_pending_edits(
    tag: &mut TagFile,
    edits: Vec<PendingFieldEdit>,
    parsed: Vec<Result<Option<TagFieldData>, String>>,
    dirty: &mut Dirty,
    game: Option<crate::core::game::GameId>,
) -> AppliedFieldEdits {
    let mut status = None;
    let mut outcomes = Vec::with_capacity(edits.len());
    let mut parsed = parsed.into_iter();
    for edit in edits {
        let value = parsed.next().unwrap_or(Ok(None));
        // A setter refuses before it writes; a panic part-way may have
        // changed the tag, so it counts as a change.
        let result = caught_edit_panic(|| match value {
            Ok(Some(value)) => set_field_value(tag, &edit.path, value).map_err(|error| error.to_string()),
            Ok(None) => apply_field_edit_in_game(tag, &edit.path, &edit.input, game),
            Err(error) => Err(error),
        })
        .unwrap_or_else(|panic| {
            dirty.touch();
            Err(panic.to_string())
        });
        match &result {
            Ok(()) => {
                dirty.touch();
                status = Some(format!("Edited {}", edit.path));
            }
            Err(error) => {
                status = Some(format!("Edit failed for {}: {error}", edit.path));
            }
        }
        outcomes.push(FieldEditOutcome {
            path: edit.path,
            input: edit.input,
            result,
        });
    }
    AppliedFieldEdits { status, outcomes }
}

fn apply_block_ops_with_targets(
    tag: &mut TagFile,
    ops: Vec<BlockOp>,
    dirty: &mut Dirty,
    targets: &IndexTargets,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    let parser = gui_field_parser(None);
    for op in ops {
        // A panic part-way may have changed the tag, so it counts as started.
        let result = catch_edit_unwind(|| apply_block_edit(tag, &op.path, &op.kind, targets, &parser));
        match result {
            Ok(applied) => {
                dirty.touch();
                // A new task area starts in its objective's zone, where its
                // area is picked from, rather than in none ("Invalid zone").
                if let Some(error) = default_new_task_area(tag, &op.path, &applied.outcome) {
                    report.failed(format!("Block edit failed for {}: {error}", op.path));
                    continue;
                }
                report.succeeded(applied.to_string());
            }
            Err(error) => {
                if error.may_have_changed_tag() {
                    dirty.touch();
                }
                report.failed(format!("Block edit failed for {}: {error}", op.path));
            }
        }
    }
    report
}

fn apply_function_data_ops(
    tag: &mut TagFile,
    ops: Vec<FunctionDataOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        // Past this check the replacement starts writing elements.
        let started = H2Function::parse(&op.data).is_ok();
        let result = catch_edit_unwind(|| {
            editing_halo2::replace_halo2_function_byte_block(tag, &op.block_path, &op.data, &gui_field_parser(None))
        });
        match result {
            Ok(()) => {
                dirty.touch();
                report.succeeded(format!("Edited {}", op.block_path));
            }
            Err(error) => {
                if started {
                    dirty.touch();
                }
                report.failed(format!(
                    "Function edit failed for {}: {error}",
                    op.block_path
                ));
            }
        }
    }
    report
}

/// The GUI's text parse ([`parse_gui_field_value_in_game`]) as the engine's
/// editing API takes it: what the user typed, read for the field and `game`.
fn gui_field_parser(
    game: Option<crate::core::game::GameId>,
) -> impl Fn(&TagField<'_>, &str) -> Result<TagFieldData, String> {
    move |field, input| parse_gui_field_value_in_game(field, input, game)
}

/// [`editing_halo2::replace_halo2_function_byte_block`], bytes written as the
/// GUI writes them.
#[cfg(test)]
pub(crate) fn replace_halo2_function_byte_block(tag: &mut TagFile, block_path: &str, data: &[u8]) -> Result<(), String> {
    editing_halo2::replace_halo2_function_byte_block(tag, block_path, data, &gui_field_parser(None))
        .map_err(|error| error.to_string())
}

/// [`apply_h2_shader_param_op`], resolving a typed tag reference against
/// `game`: a Halo 2 parameter whose template type is a shader holds a tag
/// reference, and `shader` is Halo 2's `shad`.
#[cfg(test)]
pub(crate) fn apply_one_h2_shader_param_op(
    tag: &mut TagFile,
    op: &H2ShaderParamOp,
    game: Option<crate::core::game::GameId>,
) -> Result<String, String> {
    apply_h2_shader_param_op(tag, op, &gui_field_parser(game)).map_err(|error| error.to_string())
}

/// After a block edit at `path`: a task area it added or inserted takes its
/// objective's zone. The error, if setting it failed.
fn default_new_task_area(
    tag: &mut TagFile,
    path: &str,
    applied: &blam_tags::tag_files::tag_group_editing::block_edits::BlockEditOutcome,
) -> Option<String> {
    use blam_tags::tag_files::tag_group_editing::block_edits::BlockEditOutcome;
    let (objective, task) = blam_tags::objectives::task_areas_block(path)?;
    let area = match applied {
        BlockEditOutcome::Added { index } => *index,
        BlockEditOutcome::Inserted { at } => *at,
        _ => return None,
    };
    blam_tags::objectives::default_new_task_area(tag, objective, task, area).err().map(|error| error.to_string())
}

/// [`apply_block_edit`] for one staged op, with its status line or error.
pub(crate) fn apply_one_block_op_with_targets(
    tag: &mut TagFile,
    op: &BlockOp,
    targets: &IndexTargets,
) -> Result<String, String> {
    apply_block_edit(tag, &op.path, &op.kind, targets, &gui_field_parser(None))
        .map(|applied| applied.to_string())
        .map_err(|error| error.to_string())
}

/// [`apply_block_deletes`], with its error as text.
pub(crate) fn apply_block_deletes_with_targets(
    tag: &mut TagFile,
    path: &str,
    deletes: &[usize],
    targets: &IndexTargets,
) -> Result<(), String> {
    apply_block_deletes(tag, path, deletes, targets).map_err(|error| error.to_string())
}

pub(crate) fn apply_field_edit(
    tag: &mut TagFile,
    path: &str,
    input: &str,
) -> Result<(), String> {
    apply_field_edit_in_game(tag, path, input, None)
}

/// [`apply_field_edit`] with the game the tag belongs to.
///
/// Only one thing about a field edit needs the game: resolving the extension of a
/// typed tag reference. Passing `None` is safe but coarser — the curated fallback
/// table answers for the majority of games rather than for this one.
pub(crate) fn apply_field_edit_in_game(
    tag: &mut TagFile,
    path: &str,
    input: &str,
    game: Option<crate::core::game::GameId>,
) -> Result<(), String> {
    set_field_from_input(tag, path, input, &gui_field_parser(game)).map_err(|error| error.to_string())
}

/// [`blam_tags::tag_files::tag_group_editing::add_block_element`], with its
/// error as text.
pub(crate) fn add_block_element(tag: &mut TagFile, path: &str) -> Result<usize, String> {
    blam_tags::tag_files::tag_group_editing::add_block_element(tag, path).map_err(|error| error.to_string())
}

/// [`apply_shader_param_op`], values parsed as the GUI parses them.
#[cfg(test)]
pub(crate) fn apply_one_shader_param_op(tag: &mut TagFile, op: &ShaderParamOp) -> Result<String, String> {
    apply_shader_param_op(tag, op, &gui_field_parser(None)).map_err(|error| error.to_string())
}

fn apply_h2_shader_param_ops(
    tag: &mut TagFile,
    ops: Vec<H2ShaderParamOp>,
    dirty: &mut Dirty,
    game: Option<crate::core::game::GameId>,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    let parser = gui_field_parser(game);
    for op in ops {
        let started = h2_shader_param_op_failure_may_change(tag, &op);
        // A panic part-way may have changed the tag, so it counts as started.
        let (result, started) = caught_edit_panic(|| apply_h2_shader_param_op(tag, &op, &parser))
            .map_or_else(|panic| (Err(panic), true), |result| (result, started));
        match result {
            Ok(msg) => {
                dirty.touch();
                report.succeeded(msg);
            }
            Err(error) => {
                if started {
                    dirty.touch();
                }
                report.failed(format!("H2 shader edit failed: {error}"));
            }
        }
    }
    report
}

fn apply_shader_ops(
    tag: &mut TagFile,
    ops: Vec<ShaderOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        match caught_edit_panic(|| apply_shader_op(tag, &op, &gui_field_parser(None))) {
            Ok(Ok(msg)) => {
                dirty.touch();
                report.succeeded(msg);
            }
            Ok(Err(error)) => {
                report.failed(format!("Shader op failed: {error}"));
            }
            // A panic part-way may have changed the tag.
            Err(panic) => {
                dirty.touch();
                report.failed(format!("Shader op failed: {panic}"));
            }
        }
    }
    report
}

fn apply_shader_param_ops(
    tag: &mut TagFile,
    ops: Vec<ShaderParamOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        match caught_edit_panic(|| apply_shader_param_op(tag, &op, &gui_field_parser(None))) {
            Ok(Ok(msg)) => {
                dirty.touch();
                report.succeeded(msg);
            }
            Ok(Err(error)) => {
                report.failed(format!("Shader param op failed: {error}"));
            }
            // A panic part-way may have changed the tag.
            Err(panic) => {
                dirty.touch();
                report.failed(format!("Shader param op failed: {panic}"));
            }
        }
    }
    report
}

pub(crate) fn apply_model_variant_ops(
    tag: &mut TagFile,
    ops: Vec<ModelVariantOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        // An update clears the variant's regions before rebuilding them; a
        // create removes its new element on failure (`with_new_element`).
        let rebuilds = matches!(op, ModelVariantOp::Update { variant_index, .. }
            if tag.root().field_path(&format!("variants[{variant_index}]")).is_some());
        match caught_edit_panic(|| apply_model_variant_op(tag, &op, &gui_field_parser(None))) {
            Ok(Ok(msg)) => {
                dirty.touch();
                report.succeeded(msg);
            }
            Ok(Err(error)) => {
                if rebuilds {
                    dirty.touch();
                }
                report.failed(format!("Model variant edit failed: {error}"));
            }
            // A panic part-way may have changed the tag.
            Err(panic) => {
                dirty.touch();
                report.failed(format!("Model variant edit failed: {panic}"));
            }
        }
    }
    report
}


// Ordinary-index fixtures deliberately have no game metadata. Production
// callers must use the variants that require an explicit catalog.
#[cfg(test)]
pub(crate) fn apply_one_block_op(tag: &mut TagFile, op: &BlockOp) -> Result<String, String> {
    apply_one_block_op_with_targets(tag, op, &Default::default())
}

#[cfg(test)]
pub(crate) fn apply_block_ops(tag: &mut TagFile, ops: Vec<BlockOp>, dirty: &mut Dirty) -> Option<String> {
    apply_block_ops_with_targets(tag, ops, dirty, &Default::default()).status
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::TagFile;
    use blam_tags::{Endian, TagStruct};
    use crate::core::bundled::locate_definitions_root;
    use crate::core::document::TagDocument;
    use crate::core::document::apply::apply_field_edit;
    use crate::core::document::ops::{BlockOp, BlockEdit};
    use crate::core::document::ops::{FunctionDataOp, H2ShaderParamOp};
    use crate::core::document::ops::{FunctionOutput, ModelVariantRegionChoice};
    use blam_tags::tag_files::tag_group_editing::block_index_value;
    use crate::core::document::value::{append_field_path, is_editable_tag, is_saveable_tag};
    use crate::core::format::TagNameIndex;
    use crate::core::game::GameId;
    use crate::core::test_kits::test_definition_path;

    /// Undo the last step and give its label. A step of this session holds
    /// its tag, so nothing is parsed.
    fn undo(doc: &mut TagDocument) -> String {
        let step = doc.step(false, |_| Err("a step of this session holds its tag".to_owned()));
        step.expect("an undo step").expect("the step restores").1
    }

    fn add_elements_at(tag: &mut TagFile, path: &str, count: usize) {
        for _ in 0..count {
            apply_one_block_op(
                tag,
                &BlockOp {
                    path: path.to_owned(),
                    kind: BlockEdit::Add,
                },
            )
            .unwrap();
        }
    }

    const PARAMETERS: &str = "render_method/parameters";

    fn parameter_count(tag: &TagFile) -> usize {
        tag.root()
            .field_path(PARAMETERS)
            .and_then(|field| field.as_block())
            .map(|block| block.len())
            .expect("a Halo 3 shader has a parameters block")
    }

    /// A shader op addresses the parameter the pane drew. A Delete of an
    /// earlier parameter in the same batch must not shift it out from under
    /// the op first.
    #[test]
    fn a_shader_op_lands_on_the_parameter_it_named_when_the_batch_also_deletes_one() {
        let schema = locate_definitions_root().join("halo3_mcc/shader.json");
        let mut tag = TagFile::new(schema).unwrap();
        add_elements_at(&mut tag, PARAMETERS, 2);
        apply_field_edit(&mut tag, &format!("{PARAMETERS}[0]/parameter name"), "first").unwrap();
        apply_field_edit(&mut tag, &format!("{PARAMETERS}[1]/parameter name"), "second").unwrap();
        let ops = DeferredOps {
            index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
            block_ops: vec![BlockOp { path: PARAMETERS.to_owned(), kind: BlockEdit::Delete(0) }],
            shader_ops: vec![ShaderOp {
                animated_block_path: format!("{PARAMETERS}[1]/animated parameters"),
                output: FunctionOutput::RenderMethod(
                    blam_tags::render_method::RenderMethodAnimatedParameterType::Value,
                ),
                initial_function: [vec![1], vec![0; 31]].concat(),
                wrapper_fields: Vec::new(),
            }],
            ..Default::default()
        };
        let mut dirty = Dirty::default();
        apply_ops_to(&mut tag, &mut dirty, ops, Vec::new(), Some(GameId::Halo3));

        assert_eq!(parameter_count(&tag), 1, "the delete still applied");
        let root = tag.root();
        let survivor = format!("{PARAMETERS}[0]");
        let name = format!("{:?}", root.field_path(&format!("{survivor}/parameter name")).unwrap().value().unwrap());
        assert!(name.contains("second"), "the surviving parameter is the one the op named: {name}");
        let functions = root
            .field_path(&format!("{survivor}/animated parameters"))
            .and_then(|field| field.as_block())
            .map(|block| block.len());
        assert_eq!(functions, Some(1), "the function was added to the parameter the pane drew");
    }

    /// An empty Halo 5 tag, built as the engine's own tests build one. The
    /// string list has both a fixed array of scalars and a block at its root.
    fn halo5_document() -> TagDocument {
        let path = crate::core::bundled::locate_definitions_root()
            .join("halo5_guardians/multilingual_unicode_string_list.json");
        let (layout, meta) = blam_tags::TagLayout::from_json_with_meta(&path).unwrap();
        let root = &layout.struct_layouts
            [layout.block_layouts[layout.header.tag_group_block_index as usize].struct_index as usize];
        let mut bytes = vec![0u8; 128 + root.size];
        bytes[..4].copy_from_slice(b"ucsh");
        for (offset, value) in [
            (4, 27u32),
            (32, 1),
            (36, 1),
            (60, 128),
            (64, root.size as u32),
            (80, root.size as u32),
            (120, u32::MAX),
        ] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[86] = 1;
        bytes[96..112].copy_from_slice(&root.guid);
        let tag = blam_tags::tag_files::single_tag_file_halo5::read_halo5_tag_file(&bytes, layout, meta.tag).unwrap();
        TagDocument::clean(tag)
    }

    fn halo5_scalar_path(doc: &TagDocument) -> String {
        let root = doc.tag().root();
        let array = root.fields().find(|f| f.as_array().is_some()).unwrap();
        let element = array.as_array().unwrap().iter().nth(1).unwrap();
        let scalar = element.fields().find(|f| f.type_name() == "short integer").unwrap();
        blam_tags::TagFieldPath::default()
            .with_field(&array)
            .with_index(1)
            .with_field(&scalar)
            .to_string()
    }

    fn halo5_block_path(doc: &TagDocument) -> String {
        let root = doc.tag().root();
        let block = root.fields().find(|f| f.as_block().is_some()).unwrap();
        blam_tags::TagFieldPath::default().with_field(&block).to_string()
    }

    fn field_edit(path: &str, input: &str) -> DeferredOps {
        DeferredOps {
            pending: vec![PendingFieldEdit { path: path.to_owned(), input: input.to_owned() }],
            ..Default::default()
        }
    }

    fn block_add(path: &str) -> DeferredOps {
        DeferredOps {
            index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
            block_ops: vec![BlockOp { path: path.to_owned(), kind: BlockEdit::Add }],
            ..Default::default()
        }
    }

    fn halo5_scalar(doc: &TagDocument, path: &str) -> String {
        format!("{:?}", doc.tag().root().field_path(path).unwrap().value().unwrap())
    }

    #[test]
    fn a_halo5_scalar_edit_lands_and_undoes() {
        let mut doc = halo5_document();
        let scalar = halo5_scalar_path(&doc);

        let applied = apply_deferred_ops(&mut doc, field_edit(&scalar, "7"), "edit", None);

        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_ok()));
        assert!(doc.tag().is_halo5());
        assert!(doc.dirty.is_set());
        assert!(halo5_scalar(&doc, &scalar).contains('7'));
        assert!(doc.tag().write_to_bytes().is_ok());
        assert!(doc.journal.can_undo());
    }

    /// A block add can't be written. Applied, it would leave every later edit
    /// without an undo step, so the scalar after it must still take one.
    #[test]
    fn a_halo5_edit_the_writer_refuses_leaves_no_trace() {
        let mut doc = halo5_document();
        let scalar = halo5_scalar_path(&doc);
        let block = halo5_block_path(&doc);
        apply_deferred_ops(&mut doc, field_edit(&scalar, "7"), "first", None);
        doc.journal.end_edit_window();
        let before = doc.tag().write_to_bytes().unwrap();
        let revision = doc.dirty.revision();
        let undo_steps = doc.journal.top_id();

        let applied = apply_deferred_ops(&mut doc, block_add(&block), "add", None);

        assert!(applied.status.unwrap().starts_with("Edit refused"));
        assert_eq!(doc.tag().write_to_bytes().unwrap(), before);
        assert_eq!(doc.dirty.revision(), revision);
        assert_eq!(doc.journal.top_id(), undo_steps);

        apply_deferred_ops(&mut doc, field_edit(&scalar, "9"), "second", None);
        assert_ne!(doc.journal.top_id(), undo_steps);
        assert!(halo5_scalar(&doc, &scalar).contains('9'));
    }

    #[test]
    fn a_refused_halo5_batch_fails_every_draft_in_it() {
        let mut doc = halo5_document();
        let scalar = halo5_scalar_path(&doc);
        let block = halo5_block_path(&doc);
        let mut ops = field_edit(&scalar, "7");
        ops.block_ops = block_add(&block).block_ops;

        let applied = apply_deferred_ops(&mut doc, ops, "both", None);

        assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_err()));
        assert!(!halo5_scalar(&doc, &scalar).contains('7'));
        assert!(!doc.dirty.is_set());
    }

    #[test]
    fn unavailable_index_metadata_refuses_fields_and_structure_before_mutation() {
        for metadata in [None, Some(Err("invalid index_target in custom definitions".to_owned()))] {
            let mut doc = document();
            let before = doc.tag().write_to_bytes().unwrap();
            let mut ops = field_edit("node list checksum", "42");
            ops.block_ops.push(BlockOp { path: "nodes".into(), kind: BlockEdit::Add });
            ops.index_targets = metadata;
            let applied = apply_deferred_ops(&mut doc, ops, "refused structural edit", None);
            assert!(applied.status.is_some());
            assert!(applied.outcomes.iter().all(|outcome| outcome.result.is_err()));
            assert_eq!(doc.tag().write_to_bytes().unwrap(), before);
            assert!(!doc.dirty.is_set());
            assert!(!doc.journal.can_undo());
        }
    }

    fn document() -> TagDocument {
        let schema = locate_definitions_root().join("halo3_mcc/render_model.json");
        TagDocument::clean(TagFile::new(schema).unwrap())
    }

    /// A tag that cannot be serialized (here big-endian MCC, as an Xbox 360
    /// tag reads) still gets an undo step for each edit, held in memory:
    /// the edit says nothing about undo, and Undo puts the version from
    /// before it back. Only saving stays refused.
    #[test]
    fn an_edit_of_a_tag_that_cannot_be_serialized_can_still_be_undone() {
        let mut tag = TagFile::new(locate_definitions_root().join("halo3_mcc/render_model.json")).unwrap();
        tag.endian = blam_tags::Endian::Be;
        assert!(tag.check_writable().is_err(), "the tag cannot be serialized");
        let mut doc = TagDocument::clean(tag);
        let mut ops = DeferredOps {
            index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
            ..DeferredOps::default()
        };
        ops.block_ops.push(BlockOp { path: "nodes".into(), kind: BlockEdit::Add });
        let applied = apply_deferred_ops(&mut doc, ops, "Add node", None);
        assert!(applied.status.as_deref().is_none_or(|status| !status.contains("undo")), "{:?}", applied.status);
        assert!(doc.dirty.is_set());
        assert!(doc.journal.can_undo(), "the edit has an undo step");
        doc.journal.end_edit_window();
        assert_eq!(undo(&mut doc), "Add node");
        assert_eq!(doc.tag().root().field("nodes").and_then(|field| field.as_block()).map(|block| block.len()), Some(0));
        assert!(!doc.journal.last_step_lost_its_opposite(), "the redo step is there too");
        assert!(doc.journal.can_redo());
    }

    #[test]
    fn an_enum_or_flags_value_named_as_it_stands_changes_nothing() {
        use blam_tags::TagFieldData as D;
        let named = D::ShortEnum { value: 2, name: Some("two".to_owned()) };
        let parsed = D::ShortEnum { value: 2, name: None };
        assert!(same_stored_value(named, &parsed));
        let named = D::WordFlags { value: 5, names: vec![(0, "a".to_owned()), (2, "c".to_owned())] };
        let parsed = D::WordFlags { value: 5, names: Vec::new() };
        assert!(same_stored_value(named, &parsed));
        let other = D::WordFlags { value: 4, names: Vec::new() };
        assert!(!same_stored_value(D::WordFlags { value: 5, names: Vec::new() }, &other));
    }

    #[test]
    fn a_zero_whose_sign_flips_is_a_change() {
        use blam_tags::TagFieldData as D;
        assert!(same_stored_value(D::Real(0.0), &D::Real(0.0)));
        assert!(!same_stored_value(D::Real(0.0), &D::Real(-0.0)));
        assert!(!same_stored_value(D::Real(1.0), &D::Real(2.0)));
        let point = |z: f32| D::RealPoint3d(blam_tags::math::RealPoint3d { x: 1.0, y: 2.0, z });
        assert!(same_stored_value(point(0.0), &point(0.0)));
        assert!(!same_stored_value(point(0.0), &point(-0.0)), "a composite's zero counts too");
        let bounds = |lower: f32| D::RealBounds(blam_tags::math::Bounds { lower, upper: 1.0 });
        assert!(!same_stored_value(bounds(-0.0), &bounds(0.0)));
    }

    #[test]
    fn a_later_edit_to_the_same_path_in_a_batch_still_applies() {
        let mut doc = document();
        let path = {
            let root = doc.tag().root();
            let field = root.fields().find(|f| f.type_name() == "long integer").expect("a long integer at the root");
            blam_tags::TagFieldPath::default().with_field(&field).to_string()
        };
        let before = format!("{:?}", doc.tag().root().field_path(&path).unwrap().value().unwrap());
        let ops = DeferredOps {
            pending: vec![
                PendingFieldEdit { path: path.clone(), input: "5".to_owned() },
                PendingFieldEdit { path: path.clone(), input: "0".to_owned() },
            ],
            ..Default::default()
        };
        apply_deferred_ops(&mut doc, ops, "Edit", None);
        let after = format!("{:?}", doc.tag().root().field_path(&path).unwrap().value().unwrap());
        assert_eq!(after, before, "the second edit puts the value back");
    }

    #[test]
    fn an_invalid_scalar_leaves_its_block_shared_when_another_edit_lands() {
        fn first_node_bytes(tag: &TagFile) -> &[u8] {
            tag.root().field_path("nodes").unwrap().as_block().unwrap().element(0).unwrap().raw()
        }

        let mut doc = document();
        apply_deferred_ops(&mut doc, block_add("nodes"), "Add node", None);
        let before = doc.share().0;
        let path = "nodes[0]/inverse scale";
        let mut ops = field_edit("node list checksum", "42");
        ops.pending.extend(field_edit(path, "bad number").pending);

        let applied = apply_deferred_ops(&mut doc, ops, "Edit fields", None);

        assert!(applied.committed.is_some());
        assert!(applied.failure.is_none());
        assert!(applied.outcomes[0].result.is_ok());
        assert_eq!(applied.outcomes[1].path, path);
        assert_eq!(applied.outcomes[1].result, Err("expected f32 value".to_owned()));
        assert_eq!(applied.status, Some(format!("Edit failed for {path}: expected f32 value")));
        assert!(std::ptr::eq(first_node_bytes(&before), first_node_bytes(doc.tag())));
    }

    #[test]
    fn an_equal_blob_edit_keeps_the_shared_tag_and_redo() {
        let schema = test_definition_path("halo3_mcc/bitmap.json");
        let mut tag = TagFile::new(schema).unwrap();
        let path = "processed pixel data";
        let payload = vec![0x5a; 64 * 1024];
        tag.root_mut().field_path_mut(path).unwrap().set(TagFieldData::Data(payload.clone())).unwrap();
        let mut doc = TagDocument::clean(tag);
        let before = doc.share().0;

        let changed = apply_deferred_ops(&mut doc, field_edit(path, "1234"), "Change data", None);
        assert!(changed.committed.is_some());
        undo(&mut doc);
        let input = crate::core::document::value::encode_hex(&payload);
        let unchanged = apply_deferred_ops(&mut doc, field_edit(path, &input), "Same data", None);

        assert!(unchanged.outcomes[0].result.is_ok());
        assert!(unchanged.committed.is_none());
        assert!(Arc::ptr_eq(&before, &doc.share().0));
        assert!(doc.journal.can_redo());
    }

    /// A batch takes an undo step when it changes the tag, whatever kinds of
    /// op it holds: the step is kept because the content differs, not because
    /// someone listed the op's kind. A batch whose every op fails before
    /// touching the tag takes none and leaves the redo history alone.
    #[test]
    fn a_batch_takes_an_undo_step_only_when_it_changes_the_tag() {
        // A document with a redo step to lose.
        let with_redo = || {
            let mut doc = document();
            let _ = doc.test_edit(|_| {});
            undo(&mut doc);
            assert!(doc.journal.can_redo());
            doc
        };
        let failing = [
            ("H2 shader parameter op", DeferredOps {
                h2_shader_param_ops: vec![H2ShaderParamOp::EditFunctionData {
                    block_path: "missing".to_owned(),
                    data: Vec::new(),
                }],
                ..DeferredOps::default()
            }),
            ("function data op", DeferredOps {
                function_data_ops: vec![FunctionDataOp {
                    block_path: "missing".to_owned(),
                    data: Vec::new(),
                }],
                ..DeferredOps::default()
            }),
            ("string list edit", DeferredOps {
                string_list_ops: vec![StringListOp { game: None, edit: StringListEdit::Remove { indices: vec![0] } }],
                ..DeferredOps::default()
            }),
            ("field edit", DeferredOps {
                pending: vec![PendingFieldEdit { path: "missing".to_owned(), input: "1".to_owned() }],
                ..DeferredOps::default()
            }),
        ];
        for (kind, ops) in failing {
            let mut doc = with_redo();
            let applied = apply_deferred_ops(&mut doc, ops, "Edit", None);
            assert!(applied.status.is_some(), "{kind}: the op ran and failed");
            assert!(applied.committed.is_none(), "{kind}: nobody is told of a change");
            assert!(!doc.journal.can_undo(), "{kind}: no step for a batch that changed nothing");
            assert!(doc.journal.can_redo(), "{kind}: the redo history survives");
            assert!(!doc.journal.is_coalescing(), "{kind}: the next edit starts a step of its own");
            assert!(!doc.dirty.is_set(), "{kind}");
        }

        let mut changed = with_redo();
        let path = {
            let root = changed.tag.root();
            let field = root.fields().find(|f| f.type_name() == "long integer").expect("a long integer at the root");
            blam_tags::TagFieldPath::default().with_field(&field).to_string()
        };
        let applied = apply_deferred_ops(
            &mut changed,
            DeferredOps {
                pending: vec![
                    PendingFieldEdit { path: "missing".to_owned(), input: "1".to_owned() },
                    PendingFieldEdit { path, input: "7".to_owned() },
                ],
                ..DeferredOps::default()
            },
            "Edit", None);
        let committed = applied.committed.expect("the landed edit is a change");
        assert!(!committed.layout_changed, "a typed value keeps the drafts beside it");
        assert!(matches!(&committed.parts, blam_tags::ChangedParts::Fields(paths) if paths.len() == 1), "{:?}", committed.parts);
        assert!(changed.journal.can_undo(), "a batch with one landed edit takes its step");
        assert!(!changed.journal.can_redo(), "and drops the redo branch");

        let mut untouched = document();
        apply_deferred_ops(&mut untouched, DeferredOps::default(), "Edit", None);
        assert!(!untouched.journal.can_undo(), "a frame with no ops");
    }

    /// A string list edit changes the tag, marks it modified, and undoes as
    /// one step back to the bytes it started from.
    #[test]
    fn string_reorder_preserves_all_languages_offsets_and_undo_in_every_engine() {
        use blam_tags::string_list::{StringEntry, read_string_list};
        for game in GameId::ALL {
            let group = if game == GameId::HaloCe { "unicode_string_list" } else { "multilingual_unicode_string_list" };
            let schema = locate_definitions_root().join(game.as_str()).join(format!("{group}.json"));
            let mut tag = TagFile::new(schema).unwrap();
            let list = read_string_list(&tag).unwrap();
            let entries: Vec<_> = (0..3).map(|index| StringEntry {
                id: (game != GameId::HaloCe).then(|| format!("s{index}")),
                texts: (0..list.languages.len()).map(|language| {
                    (language == 0 || (index + language) % 3 != 0).then(|| format!("{index}:{language} 日本語 \u{E156}"))
                }).collect(),
            }).collect();
            apply_string_list_edits(&mut tag, Some(game), &[StringListEdit::Insert { at: 0, entries: entries.clone() }]).unwrap();
            let mut doc = TagDocument::clean(tag);
            let before = doc.tag().write_to_bytes().unwrap();
            apply_deferred_ops(&mut doc, DeferredOps {
                string_list_ops: vec![StringListOp { game: Some(game), edit: StringListEdit::SetText { index: 2, language: 0, text: "Edited before dropping".to_owned() } }],
                index_targets: Some(Ok(std::sync::Arc::new(Default::default()))),
                block_ops: vec![BlockOp { path: "string references".to_owned(), kind: BlockEdit::Reorder { order: vec![2, 0, 1] } }],
                ..DeferredOps::default()
            }, "Reorder strings", None);
            let bytes = doc.tag().write_to_bytes().unwrap();
            let reopened = TagFile::read_from_bytes(&bytes).unwrap();
            let list = read_string_list(&reopened).unwrap();
            let mut expected = vec![entries[2].clone(), entries[0].clone(), entries[1].clone()];
            expected[0].texts[0] = Some("Edited before dropping".to_owned());
            assert_eq!(list.entries, expected, "{game:?}");
            assert_eq!(list.damaged_offsets, 0, "{game:?}");
            undo(&mut doc);
            assert_eq!(doc.tag().write_to_bytes().unwrap(), before, "{game:?}");
        }
    }

    #[test]
    fn hud_reorder_keeps_message_text_and_runtime_elements_together_and_undoes() {
        use blam_tags::string_list::{self as strings,StringEntry,StringListEdit};
        let mut tag=TagFile::new_classic(locate_definitions_root().join("haloce_mcc/hud_message_text.json"),blam_tags::tag_files::tag_files_dx9::ClassicEngine::HaloCe).unwrap();
        let entries=vec![StringEntry {id:Some("pickup".into()),texts:vec![Some("Hold %{18} %{32}".into())]},StringEntry {id:Some("exit".into()),texts:vec![Some("%{13}".into())]}];
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&[StringListEdit::Insert {at:0,entries:entries.clone()}]).unwrap();
        let mut doc=TagDocument::clean(tag); let before=doc.tag().write_to_bytes().unwrap();
        apply_deferred_ops(&mut doc,DeferredOps {index_targets: Some(Ok(std::sync::Arc::new(Default::default()))), block_ops:vec![BlockOp {path:"messages".into(),kind:BlockEdit::Reorder {order:vec![1,0]}}],..Default::default()},"Reorder HUD messages", None);
        assert_eq!(strings::read_string_list(doc.tag()).unwrap().entries,vec![entries[1].clone(),entries[0].clone()]);
        let _ = doc.test_edit(|tag| {
            strings::apply_string_list_edits(tag, Some(GameId::HaloCe), &[StringListEdit::SetText { index: 0, language: 0, text: "Changed %{26}".into() }]).unwrap();
        });
        let bytes=doc.tag().write_to_bytes().unwrap();
        let reopened=blam_tags::tag_files::tag_files_dx9::read_classic_tag_file(&bytes,blam_tags::tag_files::tag_group_layout::TagLayout::from_json(locate_definitions_root().join("haloce_mcc/hud_message_text.json")).unwrap()).unwrap();
        assert_eq!(strings::read_string_list(&reopened).unwrap().entries[1],entries[0]);
        undo(&mut doc);
        undo(&mut doc);
        assert_eq!(doc.tag().write_to_bytes().unwrap(), before);
    }

    #[test]
    fn string_list_ops_apply_and_undo() {
        let schema = locate_definitions_root().join("halo3_mcc/multilingual_unicode_string_list.json");
        let mut doc = TagDocument::clean(TagFile::new(schema).unwrap());
        let before = doc.tag().write_to_bytes().unwrap();
        let mut texts = vec![None; 12];
        texts[0] = Some("Press \u{E100}".to_owned());
        let entry = blam_tags::string_list::StringEntry { id: Some("press".to_owned()), texts };
        let applied = apply_deferred_ops(
            &mut doc,
            DeferredOps {
                string_list_ops: [
                    StringListEdit::Insert { at: 0, entries: vec![entry] },
                    StringListEdit::SetText { index: 0, language: 1, text: "押す".to_owned() },
                ]
                .into_iter()
                .map(|edit| StringListOp { game: Some(blam_tags::game::GameId::Halo3), edit })
                .collect(),
                ..DeferredOps::default()
            },
            "Edit", None);
        // A batch reports how many edits it made, not just its last one.
        assert_eq!(applied.status.as_deref(), Some("2 edits"));
        assert!(doc.dirty.revision() > 0, "marked modified");
        let list = blam_tags::string_list::read_string_list(doc.tag()).unwrap();
        assert_eq!(list.entries[0].texts[1].as_deref(), Some("押す"));
        undo(&mut doc);
        assert_eq!(doc.tag().write_to_bytes().unwrap(), before);
    }

    // Editor unit and fixture tests.

    /// Regression (skip-if-absent): clearing a classic Halo CE tag_reference to
    /// NONE — or saving a freshly-created reference — must reset the inline
    /// group + path-length words. When the reference's sub-chunk payload is
    /// emptied (`TagReferenceData::to_bytes(None)` yields no bytes), the classic
    /// encoder used to leave the stale on-disk path length in place while
    /// writing no trailing path, so re-decoding hit "unexpected EOF reading
    /// tag_reference path: need N bytes, have M" and `write_atomic` failed
    /// verification — corrupting Save As / new-tag saves. This drives the exact
    /// Baboon load→edit→save path (read_tag_at_path → apply_field_edit →
    /// write_atomic) that the field reported.
    #[test]
    #[ignore = "reads a real Halo CE kit tag (characters\\crewman\\shaders\\crewman_body.shader_model)"]
    fn ce_shader_model_clear_reference_saves() {
        let defs = crate::core::test_kits::definitions();
        let tag_path = std::path::Path::new(crate::core::test_kits::tag_path(
            "haloce_mcc",
            "characters/crewman/shaders/crewman_body.shader_model",
        ));
        if !tag_path.exists() || !defs.exists() {
            eprintln!("skip: no CE tag/defs");
            return;
        }
        let group = u32::from_be_bytes(*b"soso");
        let out = crate::core::test_kits::unique_temp_path("ce-clear-ref").with_extension("shader_model");
        let load = || {
            crate::core::source::read_tag_at_path(tag_path, Some(GameId::HaloCe), Some(defs), group)
                .expect("read CE shader_model tag")
        };

        // Save As of the unmodified tag round-trips.
        load()
            .write_atomic(&out)
            .expect("Save As of unmodified tag");

        // Setting a reference to a new path round-trips (the pre-existing path).
        let mut edited = load();

        apply_field_edit(
            &mut edited,
            "base map",
            "weapons\\smg\\bitmaps\\smg.bitmap",
        )
        .expect("set base map");
        edited.write_atomic(&out).expect("save after set");

        // Clearing a long-path reference to NONE round-trips (the regression).
        let mut cleared = load();
        apply_field_edit(&mut cleared, "base map", "none").expect("clear base map");
        cleared
            .write_atomic(&out)
            .expect("save after clear-to-none must verify");

        // The cleared reference reads back as a null reference — an empty path,
        // the same shape a genuine stock null (e.g. the detail map) decodes to,
        // which Baboon renders as NONE.
        let reread = crate::core::source::read_tag_at_path(&out, Some(GameId::HaloCe), Some(defs), group)
            .expect("reread cleared tag");
        let root = reread.root();
        let base = root
            .field_path("base map")
            .and_then(|f| f.value())
            .expect("base map field present");
        match base {
            TagFieldData::TagReference(r) => {
                let path = r.group_tag_and_name.as_ref().map(|(_, p)| p.as_str());
                assert!(
                    path.is_none_or(str::is_empty),
                    "cleared ref should have no path, got {path:?}"
                );
            }
            other => panic!("expected tag reference, got {other:?}"),
        }
    }

    #[test]
    fn euler_angle_edit_round_trips_through_tag_serialization() {
        let _units = crate::core::format::AngleUnitGuard::set(true);
        let mut tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        let mut dirty = Dirty::default();

        let status = apply_pending_edits(
            &mut tag,
            vec![PendingFieldEdit {
                path: "real euler angles 3d".to_owned(),
                input: "-0.65, 0, 1.25".to_owned(),
            }],
            &mut dirty,
            // A Campaign Evolved tag: `shader_model` is CE's `mod  `.
            Some(GameId::HaloCe),
        );

        assert_eq!(
            status.status.as_deref(),
            Some("Edited real euler angles 3d")
        );
        assert_eq!(status.outcomes.len(), 1);
        assert_eq!(status.outcomes[0].path, "real euler angles 3d");
        assert_eq!(status.outcomes[0].input, "-0.65, 0, 1.25");
        assert!(status.outcomes[0].result.is_ok());
        assert!(dirty.is_set());
        let bytes = tag.write_to_bytes().unwrap();
        let reopened = TagFile::read_from_bytes(&bytes).unwrap();
        let value = reopened
            .root()
            .field("real euler angles 3d")
            .unwrap()
            .value()
            .unwrap();
        let TagFieldData::RealEulerAngles3d(value) = value else {
            panic!("expected real euler angles 3d");
        };
        // The typed degrees survive as the radians they mean.
        assert!((value.yaw + 0.65f32.to_radians()).abs() < 0.0001);
        assert!(value.pitch.abs() < 0.0001);
        assert!((value.roll - 1.25f32.to_radians()).abs() < 0.0001);
    }

    /// An op that fails after it has started changing the tag still marks it
    /// dirty. A function byte block aimed at a block whose elements have no
    /// `Value` field clears that block, then fails writing the first byte: the
    /// tag is changed, and it used to be left clean -- no save prompt, no
    /// modified badge.
    #[test]
    fn an_op_that_fails_partway_still_marks_the_tag_dirty() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/model.json")).unwrap();
        let region = |name: &str| ModelVariantRegionChoice { region_name: name.to_owned(), permutation_name: "default".to_owned() };
        apply_model_variant_ops(
            &mut tag,
            vec![ModelVariantOp::Create { name: "test".to_owned(), regions: vec![region("body")] }],
            &mut Dirty::default(),
        );
        let variants = |tag: &TagFile| format!("{:?}", tag.root().field_path("variants[0]/name").and_then(|f| f.value()));
        let before = variants(&tag);
        let data = blam_tags::tag_function::H2Function::new(blam_tags::tag_function::FunctionType::Identity).to_bytes();
        let mut dirty = Dirty::default();
        let status = apply_function_data_ops(&mut tag, vec![FunctionDataOp { block_path: "variants".to_owned(), data }], &mut dirty);
        assert!(status.failure.as_deref().is_some_and(|status| status.contains("failed")), "{:?}", status.status);
        assert_ne!(variants(&tag), before, "the failed op did not change the tag, so this tests nothing");
        assert!(dirty.is_set(), "a tag the failed op had changed was left clean");
    }

    #[test]
    fn model_variant_ops_create_update_and_drop_regions() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/model.json")).unwrap();
        let mut dirty = Dirty::default();

        let status = apply_model_variant_ops(
            &mut tag,
            vec![ModelVariantOp::Create {
                name: "test".to_owned(),
                regions: vec![ModelVariantRegionChoice {
                    region_name: "body".to_owned(),
                    permutation_name: "default".to_owned(),
                }],
            }],
            &mut dirty,
        );
        assert_eq!(status.status.as_deref(), Some("Created model variant 'test'"));
        assert!(dirty.is_set());
        assert_variant(&tag, 0, "test", "body", "default");

        let status = apply_model_variant_ops(
            &mut tag,
            vec![ModelVariantOp::Update {
                variant_index: 0,
                regions: vec![ModelVariantRegionChoice {
                    region_name: "head".to_owned(),
                    permutation_name: "damaged".to_owned(),
                }],
            }],
            &mut dirty,
        );
        assert_eq!(status.status.as_deref(), Some("Updated model variant 0"));
        assert_variant(&tag, 0, "test", "head", "damaged");
    }

    /// A failed op stays the batch's error when a later op of the same kind
    /// succeeds, though the status line then reads as the success.
    #[test]
    fn a_whole_batch_fails_on_an_early_failure_followed_by_a_success() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/model.json")).unwrap();
        let ops = DeferredOps {
            model_variant_ops: vec![
                ModelVariantOp::Update { variant_index: 5, regions: Vec::new() },
                ModelVariantOp::Create { name: "after".to_owned(), regions: Vec::new() },
            ],
            ..DeferredOps::default()
        };
        let error = apply_ops_to_tag(&mut tag, ops, None).unwrap_err();
        assert!(error.contains("Model variant edit failed"), "{error}");
    }

    #[test]
    fn h2_render_model_marker_translation_and_rotation_are_editable() {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/render_model.json")).unwrap();
        tag.container = test_halo2_render_model_container();
        {
            let mut root = tag.root_mut();

            let mut field = root.field_path_mut("marker groups").unwrap();
            let mut marker_groups = field.as_block_mut().unwrap();
            marker_groups.add_element();
        }
        {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("marker groups[0]/markers").unwrap();
            let mut markers = field.as_block_mut().unwrap();
            markers.add_element();
        }

        let mut dirty = Dirty::default();
        let status = apply_pending_edits(
            &mut tag,
            vec![
                PendingFieldEdit {
                    path: "marker groups[0]/markers[0]/translation".to_owned(),
                    input: "-0.27, 0, 0.73".to_owned(),
                },
                PendingFieldEdit {
                    path: "marker groups[0]/markers[0]/rotation".to_owned(),
                    input: "-0.38, 0, -0.92, 0".to_owned(),
                },
            ],
            &mut dirty,
            None,
        );

        assert_eq!(
            status.status.as_deref(),
            Some("Edited marker groups[0]/markers[0]/rotation")
        );
        assert!(status.outcomes.iter().all(|outcome| outcome.result.is_ok()));
        assert!(dirty.is_set());
        let root = tag.root();
        let translation = root
            .field_path("marker groups[0]/markers[0]/translation")
            .unwrap()
            .value()
            .unwrap();
        let TagFieldData::RealPoint3d(translation) = translation else {
            panic!("translation should be a real point 3d");
        };
        assert!((translation.x + 0.27).abs() < 0.0001);
        assert!((translation.y - 0.0).abs() < 0.0001);
        assert!((translation.z - 0.73).abs() < 0.0001);

        let rotation = root
            .field_path("marker groups[0]/markers[0]/rotation")
            .unwrap()
            .value()
            .unwrap();
        let TagFieldData::RealQuaternion(rotation) = rotation else {
            panic!("rotation should be a real quaternion");
        };
        assert!((rotation.i + 0.38).abs() < 0.0001);
        assert!((rotation.j - 0.0).abs() < 0.0001);
        assert!((rotation.k + 0.92).abs() < 0.0001);
        assert!((rotation.w - 0.0).abs() < 0.0001);
        assert_h2_render_model_write_atomic_verifies(&tag);
    }

    fn test_halo2_render_model_container() -> blam_tags::tag_files::single_tag_file::TagContainer {
        let mut header = vec![0; 64];
        header[36..40].copy_from_slice(b"edom");
        header[56..58].copy_from_slice(&0u16.to_le_bytes());
        header[60..64].copy_from_slice(b"!MLB");
        blam_tags::tag_files::single_tag_file::TagContainer::Classic {
            engine: blam_tags::tag_files::tag_files_dx9::ClassicEngine::Halo2V4,
            header,
        }
    }

    fn assert_h2_render_model_write_atomic_verifies(tag: &TagFile) {
        let path = crate::core::test_kits::unique_temp_path("h2-render-model-marker").with_extension("render_model");
        tag.write_atomic(&path).unwrap_or_else(|error| {
            panic!(
                "write_atomic verification failed for {}: {error}",
                path.display()
            )
        });
        let _ = std::fs::remove_file(&path);
    }

    fn assert_variant(
        tag: &TagFile,
        variant_index: usize,
        variant_name: &str,
        region_name: &str,
        permutation_name: &str,
    ) {
        let variants = tag
            .root()
            .field("variants")
            .and_then(|field| field.as_block())
            .unwrap();
        let variant = variants.element(variant_index).unwrap();
        assert_eq!(
            variant.read_string_id("name").as_deref(),
            Some(variant_name)
        );
        let regions = variant
            .field("regions")
            .and_then(|field| field.as_block())
            .unwrap();
        assert_eq!(regions.len(), 1);
        let region = regions.element(0).unwrap();
        assert_eq!(
            region.read_string_id("region name").as_deref(),
            Some(region_name)
        );
        let permutations = region
            .field("permutations")
            .and_then(|field| field.as_block())
            .unwrap();
        assert_eq!(permutations.len(), 1);
        let permutation = permutations.element(0).unwrap();
        assert_eq!(
            permutation.read_string_id("permutation name").as_deref(),
            Some(permutation_name)
        );
    }

    /// A little-endian tag holds an edit little-endian — the anchor for the
    /// big-endian claim below, and the reason that claim needs real data:
    /// element bytes are stored in the source wire order, so an edit's byte
    /// order is a property of the tag it was read from, not of the editor.
    #[test]
    fn an_edit_is_stored_in_the_tags_own_byte_order() {
        let mut tag = TagFile::new(test_definition_path("halo4_mcc/camera_track.json")).unwrap();
        add_block_element(&mut tag, "control points").unwrap();
        apply_field_edit(&mut tag, "control points[0]/position", "1.5, 2.5, 3.5").unwrap();

        let bytes = tag.write_to_bytes().unwrap();
        let mut wanted = Vec::new();
        for value in [1.5f32, 2.5, 3.5] {
            wanted.extend_from_slice(&value.to_le_bytes());
        }
        assert!(
            bytes.windows(wanted.len()).any(|window| window == wanted),
            "a little-endian tag must hold the edit little-endian"
        );
    }

    /// Skip-if-absent, and the only place the big-endian edit path can actually
    /// be exercised: a tag's element bytes carry the byte order they were read
    /// in, and nothing here can manufacture those — flipping `TagFile::endian`
    /// on a tag built from a schema changes the file's wire marker and not one
    /// byte of its block data, so a synthetic "big-endian" tag would agree with
    /// a broken encoder.
    ///
    /// Sweeps the whole build (or `BABOON_MONOLITHIC_TAGS` tags of it) and
    /// reports a ledger: every tag counted before anything is filtered, and
    /// every skip named, so a run that reached almost nothing cannot read as a
    /// clean pass.
    ///
    /// Run against a real Halo 4 development build:
    ///   BABOON_MONOLITHIC="/path/to/tag_cache/blob_index.dat" \
    ///     cargo test a_monolithic_tag_edit -- --ignored --nocapture
    #[test]
    #[ignore = "requires a monolithic tag build; set BABOON_MONOLITHIC"]
    fn a_monolithic_tag_edit_is_stored_big_endian() {
        let Ok(blob_index) = std::env::var("BABOON_MONOLITHIC") else {
            eprintln!("skip: BABOON_MONOLITHIC not set");
            return;
        };
        let blob_index = std::path::PathBuf::from(blob_index);
        if !blob_index.exists() {
            eprintln!("skip: no monolithic build at {}", blob_index.display());
            return;
        }
        let limit = std::env::var("BABOON_MONOLITHIC_TAGS")
            .ok()
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(usize::MAX);
        let names = TagNameIndex::load_from_definitions(&locate_definitions_root());
        let loaded = crate::core::source::load_monolithic_blob_index(&blob_index, &names)
            .expect("open the monolithic build");

        let total = loaded.entries.len().min(limit);
        let (mut unreadable, mut no_real_field, mut edited) = (0usize, 0usize, 0usize);
        let mut read_panics = Vec::new();
        let mut failures = Vec::new();
        // Reading a tag can panic inside the engine's geometry decoder on this
        // build. That is not what this test is about, so it is caught, counted,
        // and named rather than allowed to end the sweep at the first one.
        // The panic hook is process-wide: while it is replaced, panics in any
        // test running beside this one print nothing. Run this sweep on its own
        // (`cargo test a_monolithic_tag_edit_is_stored_big_endian -- --ignored`).
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        // Distinctive enough that finding its 4 bytes in a tag is not a
        // coincidence, and asymmetric under byte-swap.
        let value = 1234.5677f32;
        let big = value.to_be_bytes();
        let little = value.to_le_bytes();

        for entry in loaded.entries.iter().take(limit) {
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::core::source::read_entry(&loaded.source, entry)
            }));
            let mut tag = match read {
                Ok(Ok(tag)) => tag,
                // Counted and named, not silently passed over: a build Baboon
                // cannot parse is a different result from one it edits cleanly.
                Ok(Err(_)) => {
                    unreadable += 1;
                    continue;
                }
                Err(_) => {
                    read_panics.push(entry.display_path.clone());
                    continue;
                }
            };
            assert_eq!(tag.endian, Endian::Be, "a monolithic build is big-endian");
            assert!(
                is_editable_tag(entry),
                "every tag in the build must be editable"
            );
            assert!(
                !is_saveable_tag(entry, &tag),
                "and none of them saveable: {}",
                entry.display_path
            );
            let Some(path) = first_real_field_path(tag.root(), 0, "") else {
                no_real_field += 1;
                continue;
            };

            if let Err(error) = apply_field_edit(&mut tag, &path, &value.to_string()) {
                failures.push(format!(
                    "{} / {path}: edit failed: {error}",
                    entry.display_path
                ));
                continue;
            }
            let read_back = tag.root().field_path(&path).and_then(|field| field.value());
            if !matches!(read_back, Some(TagFieldData::Real(back)) if (back - value).abs() < 0.001)
            {
                failures.push(format!(
                    "{} / {path}: read back as {read_back:?}, not the value typed",
                    entry.display_path
                ));
                continue;
            }

            let bytes = tag.write_to_bytes().unwrap();
            if !bytes.windows(4).any(|window| window == big) {
                failures.push(format!(
                    "{} / {path}: the edit did not land big-endian",
                    entry.display_path
                ));
                continue;
            }
            if bytes.windows(4).any(|window| window == little) {
                failures.push(format!(
                    "{} / {path}: the value also appears little-endian",
                    entry.display_path
                ));
                continue;
            }
            edited += 1;
        }

        std::panic::set_hook(previous_hook);
        eprintln!(
            "{total} tag(s) in the build: {edited} edited big-endian, {no_real_field} with no \
             real field to type into, {unreadable} unreadable, {} panicked on read, {} failed",
            read_panics.len(),
            failures.len()
        );
        // Caught so one bad tag cannot end the sweep, but still a failure: the
        // whole build read clean once `half_to_f32` stopped overflowing on
        // subnormal halves, and a tag that panics on read is a tag whose tab
        // sits on "Loading…" forever.
        assert!(
            read_panics.is_empty(),
            "{} tag(s) panicked while being read: {}",
            read_panics.len(),
            read_panics
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert!(
            failures.is_empty(),
            "{} failure(s):\n{}",
            failures.len(),
            failures
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(edited > 0, "no tag in the build had a real field to edit");
    }

    /// Path of the first plain `real` field in `tag_struct`, searching nested
    /// structs and the first element of each block.
    fn first_real_field_path(
        tag_struct: TagStruct<'_>,
        depth: usize,
        prefix: &str,
    ) -> Option<String> {
        if depth > 3 {
            return None;
        }
        for field in tag_struct.fields() {
            let path = append_field_path(prefix, field.name());
            if matches!(field.value(), Some(TagFieldData::Real(_))) {
                return Some(path);
            }
            if let Some(nested) = field.as_struct() {
                if let Some(found) = first_real_field_path(nested, depth + 1, &path) {
                    return Some(found);
                }
            } else if let Some(block) = field.as_block()
                && let Some(element) = block.element(0) {
                    let element_path = format!("{path}[0]");
                    if let Some(found) = first_real_field_path(element, depth + 1, &element_path) {
                        return Some(found);
                    }
                }
        }
        None
    }

    /// A freshly created tag's root element starts its block indices at NONE
    /// (-1), as an element added to a block does — the engine's invariant, and
    /// what Guerilla writes. The root used to be left at the zero-fill.
    #[test]
    fn a_fresh_root_has_block_indices_at_none_like_a_new_element() {
        let block_index = |tag: &TagFile, path: &str| block_index_value(&tag.root().field_path(path)?.value()?);
        let effect = TagFile::new(test_definition_path("haloreach_mcc/effect.json")).unwrap();
        assert_eq!(block_index(&effect, "loop start event"), Some(-1));

        let mut physics =
            TagFile::new(test_definition_path("haloreach_mcc/physics_model.json")).unwrap();
        physics
            .root_mut()
            .field_path_mut("materials")
            .unwrap()
            .as_block_mut()
            .unwrap()
            .add_element();
        assert_eq!(block_index(&physics, "materials[0]/phantom type"), Some(-1));
    }
}

#[cfg(test)]
mod objective_op_tests {
    use super::*;
    use crate::core::document::ops::BlockEdit;
    use crate::core::game::GameId;
    use crate::core::test_kits::{kit_tags, kit_var, skip_missing};
    use blam_tags::objectives as obj;

    #[test]
    fn activation_script_source_paths_are_recognised() {
        let path = "ai objectives#191[2]/tasks#7[0]/activation script#30[0]/script source#1";
        assert_eq!(activation_script_source_path(path), Some((2, 0)));
        assert_eq!(activation_script_source_path("ai objectives[3]/tasks[12]/activation script[0]/script source"), Some((3, 12)));
        assert_eq!(activation_script_source_path("ai objectives#191[2]/tasks#7[0]/name#20"), None);
        assert_eq!(activation_script_source_path("squads[0]/tasks[0]/activation script[0]/script source"), None);
        assert_eq!(activation_script_source_path("ai objectives/tasks[0]/activation script[0]/script source"), None);
    }

    fn m10() -> Option<TagDocument> {
        let path = kit_tags(GameId::HaloReach).join("levels/solo/m10/m10.scenario");
        if !path.is_file() {
            skip_missing(kit_var(GameId::HaloReach).unwrap(), &path);
            return None;
        }
        Some(TagDocument::clean(TagFile::read(&path).unwrap()))
    }

    fn apply(doc: &mut TagDocument, ops: Vec<ObjectiveOp>) -> AppliedDeferredOps {
        let targets = crate::core::index_targets::load(None, Some(GameId::HaloReach), false);
        let ops = DeferredOps { objective_ops: ops, index_targets: Some(targets), ..Default::default() };
        apply_deferred_ops(doc, ops, "objectives", Some(GameId::HaloReach))
    }

    fn op(edit: ObjectiveEdit) -> ObjectiveOp {
        ObjectiveOp { objective: 2, edit }
    }

    fn tree(doc: &TagDocument) -> obj::TaskTree {
        obj::read_task_tree(obj::objective(doc.tag(), 2).unwrap()).unwrap()
    }

    /// Each squad's `(initial objective, initial task)`, by squad.
    fn squad_starts(doc: &TagDocument) -> Vec<(i64, i64)> {
        let Some(squads) = doc.tag().root().field("squads").and_then(|field| field.as_block()) else { return Vec::new() };
        let int = |squad: &blam_tags::TagStruct<'_>, name| squad.field(name).and_then(|field| field.value()).and_then(|value| value.int_any()).map_or(-1, |v| v as i64);
        squads.iter().map(|squad| (int(&squad, "initial objective"), int(&squad, "initial task"))).collect()
    }

    /// A cut pasted into another objective moves its tasks there, and a
    /// squad starting in one of them starts in it still, in its new place;
    /// one starting in a task after them in the old objective follows the
    /// renumbering.
    #[test]
    fn tasks_moved_to_another_objective_keep_their_squads() {
        let Some(mut doc) = m10() else { return };
        let starts = squad_starts(&doc);
        let objectives = obj::objective_count(doc.tag());
        // A squad starting in a task of an objective, and another objective.
        let Some((squad, (from, task))) = starts.iter().enumerate().find(|(_, (o, t))| *o >= 0 && *t >= 0).map(|(i, &(o, t))| (i, (o as usize, t as usize))) else {
            panic!("m10 has a squad starting in a task");
        };
        let to = (0..objectives).find(|&o| o != from).expect("another objective");
        let source = obj::read_task_tree(obj::objective(doc.tag(), from).unwrap()).unwrap();
        let moved: Vec<usize> = (0..source.len()).filter(|&t| source.is_within(t, task)).collect();
        let dest_len = obj::read_task_tree(obj::objective(doc.tag(), to).unwrap()).unwrap().len();
        let applied = apply(
            &mut doc,
            vec![ObjectiveOp { objective: from, edit: ObjectiveEdit::MoveTasksTo { tasks: moved.clone(), to, place: obj::PastePlace::After(None) } }],
        );
        assert_eq!(applied.status, None);
        let after = squad_starts(&doc);
        let at = moved.iter().position(|&t| t == task).unwrap();
        assert_eq!(after[squad], (to as i64, (dest_len + at) as i64), "the squad follows its task");
        assert_eq!(obj::read_task_tree(obj::objective(doc.tag(), from).unwrap()).unwrap().len(), source.len() - moved.len());
        assert_eq!(obj::read_task_tree(obj::objective(doc.tag(), to).unwrap()).unwrap().len(), dest_len + moved.len());
        for (i, (&(o, t), &(o2, t2))) in starts.iter().zip(&after).enumerate() {
            if o == from as i64 && t >= 0 && !moved.contains(&(t as usize)) {
                let before = moved.iter().filter(|&&m| (m as i64) < t).count() as i64;
                assert_eq!((o2, t2), (o, t - before), "squad {i} follows the renumbering");
            } else if o != from as i64 {
                assert_eq!((o2, t2), (o, t), "squad {i} is untouched");
            }
        }
    }

    /// The moves land as Sapien's do, in one batch, and mark the document.
    #[test]
    fn moves_apply_in_order() {
        let Some(mut doc) = m10() else { return };
        let applied = apply(&mut doc, vec![op(ObjectiveEdit::MoveUp { task: 1 }), op(ObjectiveEdit::Indent { task: 1 })]);
        assert_eq!(applied.status, None);
        assert!(doc.dirty.is_set());
        // meadow_start rose to 99, then went under meadow_fallback.
        let tree = tree(&doc);
        assert_eq!(tree.roots(), &[2, 0]);
        assert_eq!(tree.children(Some(0)), &[1]);
    }

    #[test]
    fn a_refused_move_stops_the_batch() {
        let Some(mut doc) = m10() else { return };
        let before = tree(&doc);
        // gate_banshees into its own child, then a move that would be fine.
        let applied = apply(
            &mut doc,
            vec![op(ObjectiveEdit::DropInto { task: 2, parent: 4 }), op(ObjectiveEdit::MoveUp { task: 1 })],
        );
        assert!(applied.status.is_some_and(|status| status.starts_with("Objective edit failed")));
        assert_eq!(tree(&doc), before);
        // Refused before it wrote anything: the document is not modified and
        // takes no undo step that would undo nothing.
        assert!(!doc.dirty.is_set());
        assert!(!doc.journal.can_undo());
    }

    /// A refusal after an edit that applied stops the batch, but the applied
    /// edit stays, marked and undoable.
    #[test]
    fn a_refusal_after_an_applied_edit_keeps_the_applied_one_marked() {
        let Some(mut doc) = m10() else { return };
        let Some(mut expected) = m10() else { return };
        apply(&mut expected, vec![op(ObjectiveEdit::MoveUp { task: 1 })]);
        let applied = apply(
            &mut doc,
            vec![op(ObjectiveEdit::MoveUp { task: 1 }), op(ObjectiveEdit::DropInto { task: 2, parent: 4 })],
        );
        assert!(applied.status.is_some_and(|status| status.starts_with("Objective edit failed")));
        assert!(doc.dirty.is_set());
        assert!(doc.journal.can_undo());
        assert_eq!(tree(&doc), tree(&expected), "the move up was kept");
        assert_ne!(tree(&doc), tree(&m10().unwrap()), "the move up changed the tree");
    }

    /// Only a failed write may have changed the tag; the other errors are
    /// refusals made before writing.
    #[test]
    fn objective_failures_that_may_have_written() {
        use obj::{ObjectiveError as E, TaskEditError, TaskTreeError};
        assert!(objective_failure_may_have_written(&E::Write("script index: no such field".into())));
        assert!(!objective_failure_may_have_written(&E::NoSuchObjective(0)));
        assert!(!objective_failure_may_have_written(&E::Tree(TaskTreeError::ReachedTwice { task: 0 })));
        assert!(!objective_failure_may_have_written(&E::Edit(TaskEditError::WouldCycle { task: 2, parent: 4 })));
        assert!(!objective_failure_may_have_written(&E::Edit(TaskEditError::NoSuchTask(0))));
    }

    /// An activation script edited as a plain field that cannot then be
    /// marked for recompiling says so in the status bar. Campaign Evolved
    /// names the task's `script index` `activation script index`, so marking
    /// it fails there; that used to be dropped without a word.
    #[test]
    fn an_activation_script_that_cannot_be_marked_reports_it() {
        let mut tag = TagFile::new(crate::core::test_kits::test_definition_path("haloce_evolved/scenario.json")).unwrap();
        obj::add_objective(&mut tag, "obj_test", None, None).unwrap();
        obj::add_task(&mut tag, 0, None, 0).unwrap();
        tag.root_mut()
            .field_path_mut("ai objectives[0]/tasks[0]/activation script")
            .unwrap()
            .as_block_mut()
            .unwrap()
            .add_element();
        let mut doc = TagDocument::clean(tag);
        let path = "ai objectives[0]/tasks[0]/activation script[0]/script source";
        let ops = DeferredOps {
            pending: vec![crate::core::document::ops::PendingFieldEdit {
                path: path.to_owned(),
                input: "(ai_living_count gr_test)".to_owned(),
            }],
            ..Default::default()
        };
        let applied = apply_deferred_ops(&mut doc, ops, "edit", None);
        let outcome = applied.outcomes.iter().find(|outcome| outcome.path == path).expect("the field edit's outcome");
        assert_eq!(outcome.result, Ok(()));
        assert_eq!(
            obj::activation_script(doc.tag(), 0, 0).map(|(source, _)| source).as_deref(),
            Some("(ai_living_count gr_test)")
        );
        assert!(
            applied.failure.as_deref().is_some_and(|failure| failure.contains("not marked for recompiling")),
            "{:?}",
            applied.failure
        );
        assert!(doc.dirty.is_set());
    }

    #[test]
    fn adding_and_deleting_tasks() {
        let Some(mut doc) = m10() else { return };
        apply(&mut doc, vec![op(ObjectiveEdit::AddTask { parent: Some(0), at: usize::MAX })]);
        assert_eq!(tree(&doc).children(Some(0)), &[5]);
        // Deleting gate_banshees takes its two children with it.
        let applied = apply(&mut doc, vec![op(ObjectiveEdit::DeleteTasks { tasks: vec![2] })]);
        assert_eq!(applied.status, None);
        let tree = tree(&doc);
        assert_eq!(tree.len(), 3);
        assert_eq!(tree.roots(), &[0, 1]);
    }

    /// Duplicating and pasting in one batch: gate_banshees (2) with its child
    /// tasks_4 (4), then the same copy pasted below meadow_start (1).
    #[test]
    fn duplicating_and_pasting_tasks() {
        let Some(mut doc) = m10() else { return };
        let copies = obj::copy_tasks(doc.tag(), 2, &[2, 4]).unwrap();
        let applied = apply(
            &mut doc,
            vec![
                op(ObjectiveEdit::DuplicateTasks { tasks: vec![2, 4] }),
                op(ObjectiveEdit::PasteTasks {
                    place: obj::PastePlace::After(Some(1)),
                    copies: crate::core::document::ops::CopiedTasks(copies.into()),
                }),
            ],
        );
        assert_eq!(applied.status, None);
        assert!(doc.dirty.is_set());
        let tree = tree(&doc);
        assert_eq!(tree.len(), 9);
        assert_eq!(tree.roots(), &[2, 5, 0, 1, 7]);
        assert_eq!(tree.children(Some(5)), &[6]);
        assert_eq!(tree.children(Some(7)), &[8]);
    }

    /// A new folder, a new objective in it and an existing objective moved
    /// in, in one batch.
    #[test]
    fn adding_folders_and_objectives() {
        let Some(mut doc) = m10() else { return };
        let count = obj::objective_count(doc.tag());
        let folders = doc.tag().root().field("editor folders").unwrap().as_block().unwrap().len();
        let at = |objective, edit| ObjectiveOp { objective, edit };
        let applied = apply(
            &mut doc,
            vec![
                at(0, ObjectiveEdit::AddFolder { name: "obj_new".into() }),
                at(count, ObjectiveEdit::AddObjective { name: "ai_objectives_28".into(), zone: Some(3), folder: Some(folders) }),
                at(2, ObjectiveEdit::SetFolder { folder: Some(folders) }),
            ],
        );
        assert_eq!(applied.status, None);
        assert_eq!(obj::objective_count(doc.tag()), count + 1);
        assert_eq!(obj::objective_folder(doc.tag(), count), Some(folders));
        assert_eq!(obj::objective_folder(doc.tag(), 2), Some(folders));
        assert_eq!(obj::editor_folder_name(doc.tag(), folders).as_deref(), Some("obj_new"));
    }

    /// Delete, duplicate and paste objectives through the page's ops.
    #[test]
    fn deleting_duplicating_and_pasting_objectives() {
        let Some(mut doc) = m10() else { return };
        let count = obj::objective_count(doc.tag());
        let name_of = |doc: &TagDocument, o: usize| obj::objective(doc.tag(), o).map(|o| obj::text_of(&o, "name"));
        let copy = std::sync::Arc::new(obj::copy_objective(doc.tag(), 14).unwrap());
        let at = |objective, edit| ObjectiveOp { objective, edit };
        let applied = apply(
            &mut doc,
            vec![
                at(2, ObjectiveEdit::DuplicateObjective),
                at(
                    count + 1,
                    ObjectiveEdit::PasteObjective {
                        copy: crate::core::document::ops::CopiedObjective(copy),
                        name: "obj_pasted".into(),
                        how: obj::ObjectivePaste::default(),
                        zone: Some(0),
                        folder: None,
                    },
                ),
                at(0, ObjectiveEdit::DeleteObjective),
            ],
        );
        assert_eq!(applied.status, None);
        assert_eq!(obj::objective_count(doc.tag()), count + 1);
        assert_eq!(name_of(&doc, 0).as_deref(), Some("obj_airsupport_hum"), "the rest moved up");
        assert_eq!(name_of(&doc, count - 1).as_deref(), Some("obj_airsupport_cov_copy"));
        assert_eq!(name_of(&doc, count).as_deref(), Some("obj_pasted"));
    }

    /// A task area added or inserted in Tag Fields starts in its objective's
    /// zone (obj_3kiva01c_cov's is 6), not in none.
    #[test]
    fn a_new_task_area_takes_its_objectives_zone() {
        let Some(doc) = m10() else { return };
        let mut tag = doc.tag().clone();
        // As the page and Tag Fields write it: each segment with its ordinal.
        let path = &{
            let objectives = doc.tag().root().field("ai objectives").unwrap();
            let objective = objectives.as_block().unwrap().element(14).unwrap();
            let tasks = objective.field("tasks").unwrap();
            let task = tasks.as_block().unwrap().element(1).unwrap();
            let areas = task.field("areas").unwrap();
            let at = crate::core::document::value::append_field_path_for;
            at(&format!("{}[1]", at(&format!("{}[14]", at("", &objectives)), &tasks)), &areas)
        };
        let zone_of = |tag: &TagFile, a: usize| {
            tag.root().field_path(path).and_then(|f| f.as_block()).and_then(|b| b.element(a)).map(|area| area.read_block_index("zone"))
        };
        let len = doc.tag().root().field_path(path).unwrap().as_block().unwrap().len();
        let ops = vec![
            BlockOp { path: path.into(), kind: BlockEdit::Add },
            BlockOp { path: path.into(), kind: BlockEdit::Insert(0) },
        ];
        apply_block_ops(&mut tag, ops, &mut Dirty::default());
        assert_eq!(zone_of(&tag, 0).map(i64::from), Some(6), "inserted");
        assert_eq!(zone_of(&tag, len + 1).map(i64::from), Some(6), "added");
        // Anywhere else, a new element is left as it was.
        let squads = "squads[0]/spawn points";
        let before = doc.tag().root().field_path(squads).unwrap().as_block().unwrap().len();
        apply_block_ops(&mut tag, vec![BlockOp { path: squads.into(), kind: BlockEdit::Add }], &mut Dirty::default());
        assert_eq!(tag.root().field_path(squads).unwrap().as_block().unwrap().len(), before + 1);
    }

    /// A script set from the page, or typed into its field, is saved as
    /// Sapien saves an edit: uncompiled.
    #[test]
    fn activation_scripts_are_saved_uncompiled() {
        let Some(mut doc) = m10() else { return };
        apply(&mut doc, vec![op(ObjectiveEdit::SetActivationScript { task: 0, source: "(= 1 1)".into() })]);
        assert_eq!(obj::activation_script(doc.tag(), 2, 0), Some(("(= 1 1)".to_owned(), false)));

        let Some(mut doc) = m10() else { return };
        assert_eq!(obj::activation_script(doc.tag(), 2, 0).map(|(_, compiled)| compiled), Some(true));
        let ops = DeferredOps {
            pending: vec![PendingFieldEdit {
                path: "ai objectives[2]/tasks[0]/activation script[0]/script source".into(),
                input: "(= 2 2)".into(),
            }],
            ..Default::default()
        };
        apply_deferred_ops(&mut doc, ops, "field", Some(GameId::HaloReach));
        assert_eq!(obj::activation_script(doc.tag(), 2, 0), Some(("(= 2 2)".to_owned(), false)));
        let task = obj::objective(doc.tag(), 2).unwrap().field("tasks").unwrap().as_block().unwrap().element(0).unwrap();
        assert_eq!(task.read_block_index("script index"), -1);
    }

    #[test]
    fn a_broken_tree_is_rebuilt_from_its_parents() {
        let Some(mut doc) = m10() else { return };
        // Cut gate_banshees's chain off from the objective.
        let ops = DeferredOps {
            pending: vec![PendingFieldEdit { path: "ai objectives[2]/first task index".into(), input: "0".into() }],
            ..Default::default()
        };
        apply_deferred_ops(&mut doc, ops, "break", Some(GameId::HaloReach));
        assert!(obj::read_task_tree(obj::objective(doc.tag(), 2).unwrap()).is_err());
        let applied = apply(&mut doc, vec![op(ObjectiveEdit::RebuildTree)]);
        assert_eq!(applied.status, None);
        let tree = tree(&doc);
        assert_eq!(tree.roots(), &[2, 0, 1]);
        assert_eq!(tree.children(Some(2)), &[4, 3]);
    }
}
