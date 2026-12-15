//! Applying a batch of edits to a document: field values, block structure
//! (with block-index references remapped), function bytes, shader and Halo 2
//! shader parameters, and model variants. Each batch is one undo step.
//!
//! An op that fails before touching the tag leaves it as it was. One that fails
//! after it has started changing it -- a block op whose reference remap fails
//! after the insert, a function byte block cleared and then refused, a model
//! variant's regions cleared and not rebuilt -- still marks the tag dirty, so the
//! partial change can be seen, saved or undone rather than hidden.

use std::sync::Arc;

use blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTargets;
use blam_tags::string_list::apply_string_list_edits;
#[cfg(test)]
use blam_tags::string_list::StringListEdit;
use blam_tags::{H2Function, TagFieldData, TagFieldType, TagFile};

use crate::core::document::ops::{
    BlockOp, BlockOpKind, FunctionDataOp, FunctionOutput, H2ShaderParamOp, ModelVariantOp,
    ModelVariantRegionChoice, PendingFieldEdit, ShaderOp, ShaderParamInitialField, ShaderParamOp,
    ShaderParameterKind, StringListOp,
};
use blam_tags::render_method::{Halo2ShaderAnimationType, Halo2ShaderParameterType};
use blam_tags::typed_enums::SchemaEnum;
use crate::core::document::value::{escape_field_path_segment, parse_gui_field_value_in_game};
use crate::core::document::{Dirty, TagDocument};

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
        } = self;
        pending.is_empty()
            && block_ops.is_empty()
            && shader_ops.is_empty()
            && shader_param_ops.is_empty()
            && h2_shader_param_ops.is_empty()
            && model_variant_ops.is_empty()
            && function_data_ops.is_empty()
            && string_list_ops.is_empty()
    }

    /// Whether these ops can move fields, not just change their values.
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
        } = self;
        !(block_ops.is_empty()
            && shader_ops.is_empty()
            && shader_param_ops.is_empty()
            && h2_shader_param_ops.is_empty()
            && model_variant_ops.is_empty()
            && string_list_ops.is_empty())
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
    /// A model-variant op ran, so a cached model preview is stale.
    pub(crate) model_variants_changed: bool,
    /// The first op that failed (beyond the plain field edits, whose
    /// failures are in `outcomes`), however many ops ran after it.
    pub(crate) failure: Option<String>,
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

/// Apply one frame's deferred edits to `doc`. Any edit at all takes (or
/// extends) an undo step first; a frame with none closes the window.
///
/// The undo decision used to list the op kinds by hand, and missed the H2
/// shader-parameter and function-data ops: the H2 shader grid's main edits
/// changed the tag with no snapshot to undo to.
///
/// The step is held aside while the batch runs and kept only if the batch
/// marked the tag dirty: a batch whose every op failed before touching the
/// tag used to push a step that undid nothing and clear the redo history.
/// That leans on every op path touching `dirty` whenever it changed the tag,
/// including a failure part-way and a caught panic; each op loop below says
/// how it does.
///
/// Apply one frame's edits to `doc`, resolving typed tag references against `game`.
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
    let mut edits_per_path: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for edit in &ops.pending {
        *edits_per_path.entry(edit.path.clone()).or_default() += 1;
    }
    // The value each edit left in `ops.pending` was parsed to here, if it
    // was, so applying it does not parse it again.
    let mut parsed = Vec::with_capacity(ops.pending.len());
    let mut unchanged = Vec::new();
    for edit in std::mem::take(&mut ops.pending) {
        let current_and_parsed = (edits_per_path.get(&edit.path) == Some(&1))
            .then(|| parse_against_current(doc.tag(), &edit, game))
            .flatten();
        let value = match current_and_parsed {
            Some((current, value)) => {
                if same_stored_value(current, &value) {
                    unchanged.push(FieldEditOutcome {
                        path: edit.path,
                        input: edit.input,
                        result: Ok(()),
                    });
                    continue;
                }
                Some(value)
            }
            None => None,
        };
        ops.pending.push(edit);
        parsed.push(value);
    }
    if ops.is_empty() && !unchanged.is_empty() {
        return AppliedDeferredOps {
            status: None,
            outcomes: unchanged,
            model_variants_changed: false,
            failure: None,
        };
    }
    if ops.is_empty() {
        doc.journal.end_edit_window();
        return AppliedDeferredOps {
            status: None,
            outcomes: Vec::new(),
            model_variants_changed: false,
            failure: None,
        };
    }
    if let Err(error) = block_edit_targets(&ops) {
        return refused_batch(ops, unchanged, &error);
    }
    if doc.tag().is_halo5() {
        return apply_halo5_ops(doc, ops, parsed, label, unchanged, game);
    }
    let revision = doc.dirty.revision();
    doc.journal.begin_pending_edit(&doc.tag, label);
    if ops.change_layout() {
        doc.note_layout_change();
    }
    let (tag, dirty) = doc.edit_parts();
    let mut applied = apply_ops_to(tag, dirty, ops, parsed, game);
    if doc.dirty.revision() == revision {
        doc.journal.discard_pending_edit();
    } else {
        doc.journal.commit_pending_edit();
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
    parsed: Vec<Option<TagFieldData>>,
    label: &str,
    unchanged: Vec<FieldEditOutcome>,
    game: Option<crate::core::game::GameId>,
) -> AppliedDeferredOps {
    let change_layout = ops.change_layout();
    let mut trial = doc.tag().clone();
    let mut trial_dirty = Dirty::default();
    let mut applied = apply_ops_to(&mut trial, &mut trial_dirty, ops, parsed, game);
    if let Err(error) = trial.check_writable() {
        let reason = error.to_string();
        for outcome in &mut applied.outcomes {
            outcome.result = Err(reason.clone());
        }
        applied.status = Some(format!("Edit refused: {reason}"));
        applied.model_variants_changed = false;
    } else if trial_dirty.is_set() {
        doc.journal_begin_edit(label);
        if change_layout {
            doc.note_layout_change();
        }
        doc.replace(trial);
        doc.dirty.touch();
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
        model_variants_changed: false,
    }
}

/// An unsuccessful catalog load must never become an empty rule table.
fn block_edit_targets(ops: &DeferredOps) -> Result<Option<Arc<IndexTargets>>, String> {
    if ops.block_ops.is_empty() {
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
    let parsed = ops.pending.iter().map(|_| None).collect();
    let applied = apply_ops_to(tag, &mut Dirty::default(), ops, parsed, game);
    match applied.outcomes.into_iter().find_map(|outcome| outcome.result.err()) {
        Some(error) => Err(error),
        None => applied.failure.map_or(Ok(()), Err),
    }
}

/// Apply `ops` to `tag`. `parsed` runs beside `ops.pending`: the value each
/// field edit was already parsed to, if it was.
fn apply_ops_to(
    tag: &mut TagFile,
    dirty: &mut Dirty,
    ops: DeferredOps,
    parsed: Vec<Option<TagFieldData>>,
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
    // Every op kind below carries element indices taken from the layout the
    // pane drew this frame (string cells, `parameters[N]/animated parameters`,
    // a variant index, a function's block path), so all of them apply before
    // the block ops: a Delete, Insert, Reorder or Paste in the same batch
    // would otherwise shift element N first and the op would land on another
    // element, or fail to resolve. String cells also go before a drag
    // reorders the complete entries (including all language offsets).
    keep(apply_string_list_ops(tag, &string_list_ops, dirty));
    keep(apply_shader_ops(tag, shader_ops, dirty));
    keep(apply_shader_param_ops(tag, shader_param_ops, dirty));
    keep(apply_h2_shader_param_ops(tag, h2_shader_param_ops, dirty, game));
    let variant_status = apply_model_variant_ops(tag, model_variant_ops, dirty);
    let model_variants_changed = variant_status.status.is_some();
    keep(variant_status);
    keep(apply_function_data_ops(tag, function_data_ops, dirty));
    if let Some(targets) = targets {
        keep(apply_block_ops_with_targets(tag, block_ops, dirty, &targets));
    }
    AppliedDeferredOps {
        status,
        outcomes: applied.outcomes,
        model_variants_changed,
        failure,
    }
}

/// The value `edit`'s field holds and the value the edit parses to, for
/// telling whether it changes anything ([`same_stored_value`]). `None` when
/// the path does not resolve, the field holds no value, or the input does not
/// parse; the edit then applies (and fails) as usual.
fn parse_against_current(
    tag: &TagFile,
    edit: &PendingFieldEdit,
    game: Option<crate::core::game::GameId>,
) -> Option<(TagFieldData, TagFieldData)> {
    let root = tag.root();
    let field = root.field_path(&edit.path)?;
    let current = field.value()?;
    let parsed = parse_gui_field_value_in_game(&field, &edit.input, game).ok()?;
    Some((current, parsed))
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
/// failure marks the tag dirty when the strings no longer read back as they
/// did.
fn apply_string_list_ops(tag: &mut TagFile, ops: &[StringListOp], dirty: &mut Dirty) -> OpsStatus {
    let mut report = OpsStatus::default();
    let Some(game) = ops.first().map(|op| op.game) else {
        return report;
    };
    let edits: Vec<_> = ops.iter().map(|op| op.edit.clone()).collect();
    let before = blam_tags::string_list::try_read_string_list(tag);
    match catch_edit_unwind(|| apply_string_list_edits(tag, game, &edits)) {
        Ok(summary) => {
            dirty.touch();
            report.succeeded(summary);
        }
        Err(error) => {
            if blam_tags::string_list::try_read_string_list(tag) != before {
                dirty.touch();
            }
            report.failed(format!("String list edit failed: {error}"));
        }
    }
    report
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
    let parsed = std::iter::repeat_with(|| None).take(edits.len()).collect();
    apply_parsed_pending_edits(tag, edits, parsed, dirty, game)
}

/// [`apply_pending_edits`], where `parsed[i]`, when set, is the value
/// `edits[i]` was already parsed to against this tag, set without parsing
/// the input again. The values come from the tag as it stood before the
/// batch, for paths no other edit in it names, so the edits before can only
/// have changed other fields' values.
fn apply_parsed_pending_edits(
    tag: &mut TagFile,
    edits: Vec<PendingFieldEdit>,
    parsed: Vec<Option<TagFieldData>>,
    dirty: &mut Dirty,
    game: Option<crate::core::game::GameId>,
) -> AppliedFieldEdits {
    let mut status = None;
    let mut outcomes = Vec::with_capacity(edits.len());
    let mut parsed = parsed.into_iter();
    for edit in edits {
        let value = parsed.next().flatten();
        // A setter refuses before it writes; a panic part-way may have
        // changed the tag, so it counts as a change.
        let result = caught_edit_panic(|| match value {
            Some(value) => set_field_value(tag, &edit.path, value),
            None => apply_field_edit_in_game(tag, &edit.path, &edit.input, game),
        })
        .unwrap_or_else(|panic| {
            dirty.touch();
            Err(panic)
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

pub(crate) fn apply_block_ops_with_targets(
    tag: &mut TagFile,
    ops: Vec<BlockOp>,
    dirty: &mut Dirty,
    targets: &IndexTargets,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        // A panic part-way may have changed the tag, so it counts as started.
        let (result, started) = caught_edit_panic(|| apply_block_op_reporting(tag, &op, targets))
            .unwrap_or_else(|panic| (Err(panic), true));
        match result {
            Ok(msg) => {
                dirty.touch();
                report.succeeded(msg);
            }
            Err(error) => {
                if started {
                    dirty.touch();
                }
                report.failed(format!("Block edit failed for {}: {error}", op.path));
            }
        }
    }
    report
}

pub(crate) fn apply_function_data_ops(
    tag: &mut TagFile,
    ops: Vec<FunctionDataOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        // Past this check the replacement starts writing elements.
        let started = H2Function::parse(&op.data).is_ok();
        let result =
            catch_edit_unwind(|| replace_halo2_function_byte_block(tag, &op.block_path, &op.data));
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

/// Run one edit, turning an engine panic into an error. Engine setters have
/// panicked on real tags before, and without this one would take down the UI
/// thread rather than fail the edit.
fn catch_edit_unwind<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    caught_edit_panic(f)?
}

/// Run `f`, returning its value, or the panic's message as an error. For a
/// caller that must tell a panic (which may have left the tag half-changed)
/// from an ordinary failure.
fn caught_edit_panic<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|panic| panic_message(&*panic))
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<String>() {
        format!("internal edit panic: {message}")
    } else if let Some(message) = panic.downcast_ref::<&'static str>() {
        format!("internal edit panic: {message}")
    } else {
        "internal edit panic".to_owned()
    }
}

pub(crate) fn replace_halo2_function_byte_block(
    tag: &mut TagFile,
    block_path: &str,
    data: &[u8],
) -> Result<(), String> {
    // A Halo 2 byte-block holds the H2 encoding and nothing else.
    if H2Function::parse(data).is_err() {
        return Err("invalid mapping_function data".to_owned());
    }
    let current_len = tag
        .root()
        .field_path(block_path)
        .and_then(|field| field.as_block())
        .map(|block| block.len());
    let Some(current_len) = current_len else {
        if let Some(result) = replace_halo2_legacy_function_fields(tag, block_path, data) {
            return result;
        }
        return replace_halo2_wrapped_function_byte_block(tag, block_path, data)
            .ok_or_else(|| format!("function byte block not found: {block_path}"))?;
    };
    if current_len == data.len() && current_len > 0 {
        for (index, byte) in data.iter().copied().enumerate() {
            let value = (byte as i8).to_string();
            apply_field_edit(tag, &format!("{block_path}[{index}]/Value"), &value)?;
        }
        return Ok(());
    }
    clear_block(tag, block_path)?;
    for (index, byte) in data.iter().copied().enumerate() {
        add_block_element(tag, block_path)?;
        let value = (byte as i8).to_string();
        apply_field_edit(tag, &format!("{block_path}[{index}]/Value"), &value)?;
    }
    Ok(())
}

/// The fields of a Halo 2 `mapping_function` stored at its older version,
/// in byte-block order: what [`halo2_legacy_function_bytes`] reads and
/// [`replace_halo2_legacy_function_fields`] writes.
const HALO2_LEGACY_COLOR_SLOTS: [&str; 4] = ["Color 0", "Color 1", "Color 2", "Color 3"];

/// A Halo 2 function stored at the older `mapping_function` version (many
/// shipped particles): its type, flags and the two function bytes as their
/// own fields, the header's union in the four colour slots, and the graph
/// data in a Values block. These are the byte block's bytes, laid out as
/// fields, so they read back as the same function. `None` for any other
/// struct.
pub(crate) fn halo2_legacy_function_bytes(tag_struct: blam_tags::TagStruct<'_>) -> Option<Vec<u8>> {
    // Drawn every frame: most structs fail on the first lookup, and a legacy one is
    // read in one pass over its fields rather than a lookup each.
    let function_type = tag_struct.read_int_any("Function Type")?;
    let (mut ints, mut colors, mut values) = ([None; 3], [None; 4], None);
    for field in tag_struct.fields_all() {
        match field.name() {
            "Flags" => ints[0] = legacy_function_byte(field.value()),
            "Function 1" => ints[1] = legacy_function_byte(field.value()),
            "Function 2" => ints[2] = legacy_function_byte(field.value()),
            "Values" => values = field.as_block(),
            name => {
                if let Some(slot) = HALO2_LEGACY_COLOR_SLOTS.iter().position(|slot| *slot == name)
                    && let Some(TagFieldData::RgbColor(color)) = field.value()
                {
                    colors[slot] = Some(color.0);
                }
            }
        }
    }
    let values = values?;
    let mut bytes = Vec::with_capacity(blam_tags::tag_function::h2::HEADER_SIZE + values.len() * 4);
    bytes.push(function_type as u8);
    for int in ints {
        bytes.push(int?);
    }
    for color in colors {
        bytes.extend(color?.to_le_bytes());
    }
    for element in values.iter() {
        let Some(TagFieldData::Real(value)) = element.field("Value")?.value() else {
            return None;
        };
        bytes.extend(value.to_le_bytes());
    }
    Some(bytes)
}

/// One byte of an older `mapping_function`'s header, from its `char_integer`
/// (function bytes) or `byte_flags` (flags) field.
fn legacy_function_byte(value: Option<TagFieldData>) -> Option<u8> {
    match value? {
        TagFieldData::CharInteger(value) => Some(value as u8),
        TagFieldData::ByteFlags { value, .. } => Some(value),
        _ => None,
    }
}

/// Write a Halo 2 function's bytes into the older `mapping_function` fields
/// at `struct_path`, as [`halo2_legacy_function_bytes`] reads them. `None`
/// when `struct_path` is not such a struct.
fn replace_halo2_legacy_function_fields(
    tag: &mut TagFile,
    struct_path: &str,
    data: &[u8],
) -> Option<Result<(), String>> {
    let is_legacy = tag
        .root()
        .field_path(struct_path)
        .and_then(|field| field.as_struct())
        .is_some_and(|mapping| mapping.field("Function Type").is_some() && mapping.field("Values").is_some());
    if !is_legacy {
        return None;
    }
    Some(write_halo2_legacy_function_fields(tag, struct_path, data))
}

fn write_halo2_legacy_function_fields(tag: &mut TagFile, struct_path: &str, data: &[u8]) -> Result<(), String> {
    let header = blam_tags::tag_function::h2::HEADER_SIZE;
    if data.len() < header || !(data.len() - header).is_multiple_of(4) {
        return Err("invalid mapping_function data".to_owned());
    }
    let set = |tag: &mut TagFile, name: &str, value: TagFieldData| -> Result<(), String> {
        let path = format!("{struct_path}/{name}");
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(&path).ok_or_else(|| format!("field not found: {path}"))?;
        field.set(value).map_err(|error| format!("{path}: {error:?}"))
    };
    set(tag, "Function Type", TagFieldData::CharInteger(data[0] as i8))?;
    let flags = tag.root().field_path(&format!("{struct_path}/Flags")).and_then(|field| field.value());
    let Some(TagFieldData::ByteFlags { names, .. }) = flags else {
        return Err(format!("field not found: {struct_path}/Flags"));
    };
    set(tag, "Flags", TagFieldData::ByteFlags { value: data[1], names })?;
    set(tag, "Function 1", TagFieldData::CharInteger(data[2] as i8))?;
    set(tag, "Function 2", TagFieldData::CharInteger(data[3] as i8))?;
    for (slot, bytes) in HALO2_LEGACY_COLOR_SLOTS.into_iter().zip(data[4..header].as_chunks::<4>().0) {
        let packed = u32::from_le_bytes(*bytes);
        set(tag, slot, TagFieldData::RgbColor(blam_tags::math::RgbColor(packed)))?;
    }
    let values_path = format!("{struct_path}/Values");
    let values = data[header..].as_chunks::<4>().0;
    let current = tag
        .root()
        .field_path(&values_path)
        .and_then(|field| field.as_block())
        .map_or(0, |block| block.len());
    if current != values.len() {
        clear_block(tag, &values_path)?;
        for _ in values {
            add_block_element(tag, &values_path)?;
        }
    }
    for (index, bytes) in values.iter().enumerate() {
        set(tag, &format!("Values[{index}]/Value"), TagFieldData::Real(f32::from_le_bytes(*bytes)))?;
    }
    Ok(())
}

fn replace_halo2_wrapped_function_byte_block(
    tag: &mut TagFile,
    block_path: &str,
    data: &[u8],
) -> Option<Result<(), String>> {
    let wrapper_path = block_path.strip_suffix("/function/data")?;
    let mut root = tag.root_mut();
    let mut wrapper_field = root.field_path_mut(wrapper_path)?;
    let mut wrapper = wrapper_field.as_struct_mut()?;
    let mut result = None;
    wrapper.for_each_field_mut(|mut field| {
        if result.is_some()
            || field.as_ref().name() != "function"
            || field.as_ref().field_type() != TagFieldType::Struct
        {
            return;
        }

        let Some(mut mapping) = field.as_struct_mut() else {
            return;
        };
        let Some(mut data_field) = mapping.field_mut("data") else {
            return;
        };
        let Some(mut block) = data_field.as_block_mut() else {
            return;
        };
        block.clear();
        for byte in data.iter().copied() {
            let index = block.add_element();
            let Some(mut element) = block.element_mut(index) else {
                result = Some(Err("failed to create function byte element".to_owned()));
                return;
            };
            let Some(mut value_field) = element.field_mut("Value") else {
                result = Some(Err("function byte element missing Value field".to_owned()));
                return;
            };
            if let Err(error) = value_field.set(TagFieldData::CharInteger(byte as i8)) {
                result = Some(Err(format!("{error:?}")));
                return;
            }
        }
        result = Some(Ok(()));
    });
    result
}

pub(crate) fn apply_h2_shader_param_ops(
    tag: &mut TagFile,
    ops: Vec<H2ShaderParamOp>,
    dirty: &mut Dirty,
    game: Option<crate::core::game::GameId>,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        let started = h2_shader_param_op_failure_may_change(tag, &op);
        // A panic part-way may have changed the tag, so it counts as started.
        let (result, started) = caught_edit_panic(|| apply_one_h2_shader_param_op(tag, &op, game))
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

/// Whether `op` failing could leave `tag` changed. An element the op creates
/// is deleted again when it fails, taking whatever was written into it; what
/// it writes into elements that were already there stays. That is a function
/// byte block replaced in place, which starts writing once the bytes parse
/// (as [`apply_function_data_ops`] judges it).
fn h2_shader_param_op_failure_may_change(tag: &TagFile, op: &H2ShaderParamOp) -> bool {
    match op {
        H2ShaderParamOp::EditFunctionData { data, .. } => H2Function::parse(data).is_ok(),
        H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path,
            parameter_name,
            animation_type,
            initial_function_data,
            ..
        } => {
            H2Function::parse(initial_function_data).is_ok()
                && h2_shader_parameter_index(tag, parameters_block_path, parameter_name).is_some_and(
                    |parameter| {
                        h2_animation_property_index(
                            tag,
                            &format!("{parameters_block_path}[{parameter}]/animation properties"),
                            *animation_type,
                        )
                        .is_some()
                    },
                )
        }
        H2ShaderParamOp::EditTemplateBackedValue { .. } => false,
    }
}

/// Apply one Halo 2 shader-parameter op, resolving a typed tag reference against
/// `game`.
///
/// The game is not decoration here: a Halo 2 parameter whose template type is a
/// shader holds a tag reference, and `shader` is Halo 2's `shad`. The no-game path
/// answers from the curated table, whose entry is the majority one — `rmsh`, Halo 3
/// and later — which in an H2 tag is a group the game has never heard of.
pub(crate) fn apply_one_h2_shader_param_op(
    tag: &mut TagFile,
    op: &H2ShaderParamOp,
    game: Option<crate::core::game::GameId>,
) -> Result<String, String> {
    match op {
        H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path,
            parameter_name,
            parameter_type,
            animation_type,
            initial_function_data,
            wrapper_fields,
        } => {
            let parameter = ensure_h2_shader_parameter(
                tag,
                parameters_block_path,
                parameter_name,
                *parameter_type,
            )?;
            let mut animation = None;
            let result = (|| {
                let property = ensure_h2_animation_property(
                    tag,
                    parameters_block_path,
                    parameter.index,
                    *animation_type,
                )?;
                animation = Some(property);
                let data_path = format!(
                    "{}[{}]/animation properties[{}]/function/data",
                    parameters_block_path, parameter.index, property.index
                );
                replace_halo2_function_byte_block(tag, &data_path, initial_function_data)?;
                write_function_wrapper_fields(
                    tag,
                    &format!(
                        "{}[{}]/animation properties[{}]",
                        parameters_block_path, parameter.index, property.index
                    ),
                    wrapper_fields,
                )
            })();
            if result.is_err() {
                // Remove whatever this op made, outermost first: deleting a
                // created parameter takes its animation properties with it.
                if parameter.created {
                    delete_block_element(tag, parameters_block_path, parameter.index);
                } else if let Some(property) = animation.filter(|property| property.created) {
                    delete_block_element(
                        tag,
                        &format!(
                            "{parameters_block_path}[{}]/animation properties",
                            parameter.index
                        ),
                        property.index,
                    );
                }
            }
            result?;
            Ok(format!(
                "Created H2 function row '{}' type {}",
                parameter_name,
                animation_type.schema_name()
            ))
        }
        H2ShaderParamOp::EditFunctionData { block_path, data } => {
            replace_halo2_function_byte_block(tag, block_path, data)?;
            Ok(format!("Edited H2 function data at {block_path}"))
        }
        H2ShaderParamOp::EditTemplateBackedValue {
            parameters_block_path,
            parameter_name,
            parameter_type,
            field,
            input,
        } => {
            let parameter = ensure_h2_shader_parameter(
                tag,
                parameters_block_path,
                parameter_name,
                *parameter_type,
            )?;
            let path = format!(
                "{}[{}]/{}",
                parameters_block_path,
                parameter.index,
                escape_field_path_segment(field)
            );
            // A value that does not parse must not leave behind the empty
            // parameter created to hold it.
            if let Err(error) = apply_field_edit_in_game(tag, &path, input, game) {
                if parameter.created {
                    delete_block_element(tag, parameters_block_path, parameter.index);
                }
                return Err(error);
            }
            Ok(format!(
                "Edited H2 parameter '{}' {}",
                parameter_name, field
            ))
        }

    }
}

fn ensure_h2_shader_parameter(
    tag: &mut TagFile,
    parameters_block_path: &str,
    parameter_name: &str,
    parameter_type: Halo2ShaderParameterType,
) -> Result<Ensured, String> {
    if let Some(index) = h2_shader_parameter_index(tag, parameters_block_path, parameter_name) {
        return Ok(Ensured {
            index,
            created: false,
        });
    }
    let index = with_new_element(tag, parameters_block_path, |tag, index| {
        apply_field_edit(
            tag,
            &format!("{parameters_block_path}[{index}]/name"),
            parameter_name,
        )?;
        apply_enum_field_edit(
            tag,
            &format!("{parameters_block_path}[{index}]/type"),
            parameter_type,
        )?;
        Ok(index)
    })?;
    Ok(Ensured {
        index,
        created: true,
    })
}

fn h2_shader_parameter_index(
    tag: &TagFile,
    parameters_block_path: &str,
    parameter_name: &str,
) -> Option<usize> {
    let block = tag
        .root()
        .field_path(parameters_block_path)
        .and_then(|field| field.as_block())?;
    block.iter().enumerate().find_map(|(index, element)| {
        (element.read_string_id("name").as_deref() == Some(parameter_name)).then_some(index)
    })
}

fn ensure_h2_animation_property(
    tag: &mut TagFile,
    parameters_block_path: &str,
    parameter_index: usize,
    animation_type: Halo2ShaderAnimationType,
) -> Result<Ensured, String> {
    let animation_block_path =
        format!("{parameters_block_path}[{parameter_index}]/animation properties");
    if let Some(index) =
        h2_animation_property_index(tag, &animation_block_path, animation_type)
    {
        return Ok(Ensured {
            index,
            created: false,
        });
    }
    let index = with_new_element(tag, &animation_block_path, |tag, index| {
        apply_enum_field_edit(
            tag,
            &format!("{animation_block_path}[{index}]/type"),
            animation_type,
        )?;
        Ok(index)
    })?;
    Ok(Ensured {
        index,
        created: true,
    })
}

/// The animation property of `animation_type`, found by the name its `type`
/// stores, as the grid finds it (`h2_find_animation_by_type`).
fn h2_animation_property_index(
    tag: &TagFile,
    animation_block_path: &str,
    animation_type: Halo2ShaderAnimationType,
) -> Option<usize> {
    let block = tag
        .root()
        .field_path(animation_block_path)
        .and_then(|field| field.as_block())?;
    block.iter().enumerate().find_map(|(index, element)| {
        (element
            .read_enum_name("type")
            .and_then(|name| Halo2ShaderAnimationType::from_schema_name(&name))
            == Some(animation_type))
        .then_some(index)
    })
}

pub(crate) fn apply_one_block_op_with_targets(
    tag: &mut TagFile,
    op: &BlockOp,
    targets: &IndexTargets,
) -> Result<String, String> {
    apply_block_op_reporting(tag, op, targets).0
}

/// A run of `Delete` ops on the block at `path`, applied as one change: the
/// elements go and every index into the block is remapped in one walk of the
/// tag, where deleting them one at a time walked it once per element, which
/// made a 500-row delete in a 1,000-entry scenario block take over a minute.
///
/// `deletes` are the ops' indices in order, each into the block as the ones
/// before it left it, exactly as the separate ops take them. The tag ends as
/// those ops would leave it. A run naming an index out of range is refused
/// with nothing changed, so a caller can replay it op by op for that op's own
/// error.
pub(crate) fn apply_block_deletes_with_targets(
    tag: &mut TagFile,
    path: &str,
    deletes: &[usize],
    targets: &IndexTargets,
) -> Result<(), String> {
    let len = tag
        .root()
        .field_path(path)
        .ok_or_else(|| "block path no longer resolves".to_owned())?
        .as_block()
        .ok_or_else(|| "field is not a block".to_owned())?
        .len();
    let removed = original_positions_of_deletes(len, deletes)
        .ok_or_else(|| format!("a delete in {path} is out of range"))?;
    {
        let mut root = tag.root_mut();
        let mut field = root
            .field_path_mut(path)
            .ok_or_else(|| "block path no longer resolves".to_owned())?;
        let mut block = field.as_block_mut().ok_or_else(|| "field is not a block".to_owned())?;
        let mut descending = removed.clone();
        descending.sort_unstable_by(|a, b| b.cmp(a));
        for index in descending {
            block.delete_element(index).map_err(|e| format!("{e:?}"))?;
        }
    }
    remap_block_index_references(tag, path, &BlockElementRemap::deleted_many(len, &removed), targets)?;
    Ok(())
}

/// The original positions, in a block of `len`, of the elements a run of
/// one-at-a-time deletes at `deletes` removes; `None` when one is out of
/// range for the block as the deletes before it left it.
pub(crate) fn original_positions_of_deletes(len: usize, deletes: &[usize]) -> Option<Vec<usize>> {
    // Deleting from the bottom up, as a selection is deleted, leaves every
    // earlier position where it was.
    if deletes.windows(2).all(|pair| pair[0] > pair[1]) {
        return deletes.iter().all(|&at| at < len).then(|| deletes.to_vec());
    }
    let mut remaining: Vec<usize> = (0..len).collect();
    deletes
        .iter()
        .map(|&at| (at < remaining.len()).then(|| remaining.remove(at)))
        .collect()
}

/// [`apply_one_block_op_with_targets`], and whether it got past validation --
/// after which a failure may have changed the tag (a structure op of several
/// steps, or a reference remap after the structure landed).
fn apply_block_op_reporting(
    tag: &mut TagFile,
    op: &BlockOp,
    targets: &IndexTargets,
) -> (Result<String, String>, bool) {
    let remap = match block_element_remap(tag, op) {
        Ok(remap) => remap,
        Err(error) => return (Err(error), false),
    };
    let grown_from = matches!(op.kind, BlockOpKind::GrowAndSet { .. })
        .then(|| {
            tag.root()
                .field_path(&op.path)?
                .as_block()
                .map(|block| block.len())
        })
        .flatten();
    let message = match apply_one_block_structure_op(tag, op) {
        Ok(message) => message,
        Err(error) => return (Err(error), true),
    };
    if let BlockOpKind::GrowAndSet {
        len,
        index,
        field,
        input,
        fill,
    } = &op.kind
    {
        if let Some(fill) = fill {
            for slot in grown_from.unwrap_or(*len)..*len {
                if slot == *index {
                    continue;
                }
                if let Err(error) =
                    apply_field_edit(tag, &format!("{}[{slot}]/{field}", op.path), fill)
                {
                    return (Err(error), true);
                }
            }
        }
        if let Err(error) = apply_field_edit(tag, &format!("{}[{index}]/{field}", op.path), input) {
            return (Err(error), true);
        }
    }

    // Repair index-based links only after the structural operation succeeds.
    // The walker sees references inside moved, duplicated, or pasted elements
    // at their new paths and adjusts those along with every outside reference.
    if let Some(remap) = remap
        && let Err(error) = remap_block_index_references(tag, &op.path, &remap, targets)
    {
        return (Err(error), true);
    }

    (Ok(message), true)
}

fn apply_one_block_structure_op(tag: &mut TagFile, op: &BlockOp) -> Result<String, String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(&op.path)
        .ok_or_else(|| "block path no longer resolves".to_owned())?;
    if let Some(mut block) = field.as_block_mut() {
        return match &op.kind {
            BlockOpKind::Add => {
                let idx = block.add_element();
                Ok(format!("Added element {idx} to {}", op.path))
            }
            BlockOpKind::Insert(i) => {
                block.insert_element(*i).map_err(|e| format!("{e:?}"))?;
                Ok(format!("Inserted element at {i} in {}", op.path))
            }
            BlockOpKind::Duplicate(i) => {
                let idx = block.duplicate_element(*i).map_err(|e| format!("{e:?}"))?;
                Ok(format!("Duplicated element {i} → {idx} in {}", op.path))
            }
            BlockOpKind::Delete(i) => {
                block.delete_element(*i).map_err(|e| format!("{e:?}"))?;
                Ok(format!("Deleted element {i} from {}", op.path))
            }
            BlockOpKind::DeleteAll => {
                block.clear();
                Ok(format!("Cleared {}", op.path))
            }
            BlockOpKind::Reorder { order } => {
                // Swap entries and raw regions together, retaining all child data.
                let mut at_position: Vec<usize> = (0..order.len()).collect();
                let mut position_of = at_position.clone();
                for (new, &old) in order.iter().enumerate() {
                    let from = position_of[old];
                    block.swap_elements(new, from).map_err(|e| format!("{e:?}"))?;
                    let displaced = at_position[new];
                    at_position.swap(new, from);
                    position_of[old] = new;
                    position_of[displaced] = from;
                }
                Ok(format!("Reorganized {}", op.path))
            }
            BlockOpKind::Paste { at, elements } => {
                paste_elements(&mut block, *at, elements)?;
                Ok(format!(
                    "Pasted {} element(s) into {}",
                    elements.len(),
                    op.path
                ))
            }
            BlockOpKind::Duplicates { at, elements } => {
                paste_elements(&mut block, *at, elements)?;
                Ok(format!(
                    "Duplicated {} element(s) into {}",
                    elements.len(),
                    op.path
                ))
            }
            BlockOpKind::ReplaceElement { at, elements } => {
                block.delete_element(*at).map_err(|e| format!("{e:?}"))?;
                paste_elements(&mut block, *at, elements)?;
                Ok(format!(
                    "Replaced element {at} with {} element(s) in {}",
                    elements.len(),
                    op.path
                ))
            }
            BlockOpKind::ReplaceBlock { elements } => {
                block.clear();
                paste_elements(&mut block, 0, elements)?;
                Ok(format!(
                    "Replaced {} with {} element(s)",
                    op.path,
                    elements.len()
                ))
            }
            BlockOpKind::GrowAndSet { len, index, .. } => {
                if index >= len {
                    return Err(format!("index {index} is past the grown length {len}"));
                }
                while block.len() < *len {
                    block.add_element();
                }
                Ok(format!("Set {}[{index}]", op.path))
            }
        };
    }
    // Arrays are fixed-count: insert/delete can't apply, but an element can be
    // replaced in place with a copied element of the same struct.
    if let Some(mut array) = field.as_array_mut() {
        return match &op.kind {
            BlockOpKind::ReplaceElement { at, elements } => {
                let element = elements
                    .first()
                    .ok_or_else(|| "clipboard has no element".to_owned())?;
                array
                    .replace_element(*at, element)
                    .map_err(|error| format!("{error:?}"))?;
                Ok(format!("Replaced element {at} in {}", op.path))
            }
            _ => Err(
                "arrays are fixed-size — only replacing an element in place is supported"
                    .to_owned(),
            ),
        };
    }
    Err("field is not a block or array".to_owned())
}

use blam_tags::tag_files::tag_group_editing::block_references::{BlockElementRemap, remap_block_index_references};

/// Validate a structural operation and describe how it moves the old entries.
/// Appending does not move any old index, so it needs no remap.
fn block_element_remap(tag: &TagFile, op: &BlockOp) -> Result<Option<BlockElementRemap>, String> {
    let field = tag
        .root()
        .field_path(&op.path)
        .ok_or_else(|| "block path no longer resolves".to_owned())?;
    // Arrays are fixed-count and their only supported operation replaces an
    // element in place, so no index can move.
    let Some(block) = field.as_block() else {
        return Ok(None);
    };
    let len = block.len();
    // Validate every op that grows the block before deleting/replacing
    // anything, so the limit holds here and not only where a caller gated
    // it. Preserve the ability to repair existing over-limit blocks without
    // growing them.
    let next_len = match &op.kind {
        BlockOpKind::Add | BlockOpKind::Insert(_) | BlockOpKind::Duplicate(_) => {
            Some(len.saturating_add(1))
        }
        BlockOpKind::Paste { elements, .. } | BlockOpKind::Duplicates { elements, .. } => {
            Some(len.saturating_add(elements.len()))
        }
        BlockOpKind::ReplaceElement { elements, .. } =>
            Some(len.saturating_sub(1).saturating_add(elements.len())),
        BlockOpKind::ReplaceBlock { elements } => Some(elements.len()),
        BlockOpKind::GrowAndSet { len: grown, .. } => Some(len.max(*grown)),
        _ => None,
    };
    let max_count = block.definition().max_count();
    if next_len.is_some_and(|new_len| !crate::core::document::ops::block_count_fits(Some(max_count), len, new_len)) {
        return Err(format!("Edit would exceed the maximum of {max_count} entries in {}", op.path));
    }

    let remap = match &op.kind {
        BlockOpKind::Add => None,
        BlockOpKind::Reorder { order } => {
            if order.len() != len {
                return Err("Reorder must include every block entry exactly once".to_owned());
            }
            Some(BlockElementRemap::reordered(order).ok_or_else(|| {
                "Reorder contains a duplicate or invalid entry index".to_owned()
            })?)
        }
        BlockOpKind::Insert(at) => {
            if *at > len {
                return Err(format!(
                    "index {at} is out of range for block of length {len}"
                ));
            }
            Some(BlockElementRemap::inserted(len, *at, 1).excluding_new_elements(*at..*at + 1))
        }
        BlockOpKind::Duplicate(at) | BlockOpKind::Delete(at) => {
            if *at >= len {
                return Err(format!(
                    "index {at} is out of range for block of length {len}"
                ));
            }
            if matches!(op.kind, BlockOpKind::Duplicate(_)) {
                Some(BlockElementRemap::inserted(len, at + 1, 1))
            } else {
                Some(BlockElementRemap::deleted(len, *at))
            }
        }
        BlockOpKind::DeleteAll => Some(BlockElementRemap::removed_all(len)),
        BlockOpKind::Paste { at, elements } => {
            if *at > len {
                return Err(format!(
                    "index {at} is out of range for block of length {len}"
                ));
            }
            (!elements.is_empty()).then(|| {
                BlockElementRemap::inserted(len, *at, elements.len())
                    .excluding_new_elements(*at..*at + elements.len())
            })
        }
        // Copies of this block's own entries: their indices mean what the
        // originals' do, so they go through the same map as every other
        // reference -- no exclusion, as a single `Duplicate` has none.
        BlockOpKind::Duplicates { at, elements } => {
            if *at > len {
                return Err(format!(
                    "index {at} is out of range for block of length {len}"
                ));
            }
            (!elements.is_empty()).then(|| BlockElementRemap::inserted(len, *at, elements.len()))
        }
        BlockOpKind::ReplaceElement { at, elements } => {
            if *at >= len {
                return Err(format!(
                    "index {at} is out of range for block of length {len}"
                ));
            }
            Some(
                BlockElementRemap::replaced(len, *at, elements.len())
                    .excluding_new_elements(*at..*at + elements.len()),
            )
        }
        // A wholesale replacement has no defensible identity correspondence.
        // References to old entries are therefore cleared instead of silently
        // retargeted to unrelated pasted entries.
        BlockOpKind::ReplaceBlock { elements } => {
            Some(BlockElementRemap::removed_all(len).excluding_new_elements(0..elements.len()))
        }
        BlockOpKind::GrowAndSet { .. } => None,
    };
    Ok(remap)
}

/// Normalize exact field paths for comparison while retaining concrete block
/// element subscripts. Rendered paths carry `#ordinal`; hand-authored block ops
/// often do not, but both resolve to the same field.
pub(crate) fn path_without_field_ordinals(path: &str) -> String {
    blam_tags::tag_files::tag_group_editing::block_references::path_without_field_ordinals(path)
}

/// Insert `elements` consecutively starting at `at`, preserving their order.
fn paste_elements(
    block: &mut blam_tags::TagBlockMut<'_>,
    at: usize,
    elements: &[blam_tags::TagBlockElement],
) -> Result<(), String> {
    for (offset, element) in elements.iter().enumerate() {
        block
            .paste_element(at + offset, element)
            .map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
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
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| "field path no longer resolves".to_owned())?;
    let field_ref = field.as_ref();
    if is_subchunk_backed_field(field_ref.field_type()) && field_ref.value().is_none() {
        return Err("field data is absent in this tag version".to_owned());
    }
    let value = parse_gui_field_value_in_game(&field_ref, input, game)?;
    field.set(value).map_err(|error| format!("{error:?}"))
}

/// Set the enum field at `path` to `variant`: the option of the tag's own
/// list whose name is `variant`'s, matched as [`SchemaEnum::from_schema_name`]
/// matches (markup and the enum's aliases, such as a render method's
/// `value` for `real`). Never by index: the same option sits at different
/// indices in different enums and schema revisions. An option the list
/// lacks is an error.
fn apply_enum_field_edit<T: SchemaEnum + PartialEq>(
    tag: &mut TagFile,
    path: &str,
    variant: T,
) -> Result<(), String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| "field path no longer resolves".to_owned())?;
    let field_ref = field.as_ref();
    let Some(blam_tags::TagOptions::Enum { names, .. }) = field_ref.options() else {
        return Err(format!("{path} is not an enum"));
    };
    let index = names
        .iter()
        .position(|name| T::from_schema_name(name) == Some(variant))
        .ok_or_else(|| format!("{path} has no option {:?}", variant.schema_name()))?;
    let value = parse_gui_field_value_in_game(&field_ref, &index.to_string(), None)?;
    field.set(value).map_err(|error| format!("{error:?}"))
}

/// Write a parameter's `parameter type` by name ([`apply_enum_field_edit`]).
fn write_parameter_kind(tag: &mut TagFile, path: &str, kind: ShaderParameterKind) -> Result<(), String> {
    match kind {
        ShaderParameterKind::RenderMethod(kind) => apply_enum_field_edit(tag, path, kind),
        ShaderParameterKind::Material(kind) => apply_enum_field_edit(tag, path, kind),
    }
}

/// Write a function's `type` by name ([`apply_enum_field_edit`]). A render
/// method's output in a material's block (or the other way round) finds no
/// option of its name past `value` and `color`, which mean the same in both,
/// and fails rather than landing on whatever shares its index.
fn write_function_output(tag: &mut TagFile, path: &str, output: FunctionOutput) -> Result<(), String> {
    match output {
        FunctionOutput::RenderMethod(kind) => apply_enum_field_edit(tag, path, kind),
        FunctionOutput::Material(kind) => apply_enum_field_edit(tag, path, kind),
        FunctionOutput::Halo2(kind) => apply_enum_field_edit(tag, path, kind),
    }
}

/// Set the `data` field at `path` to `bytes`: the edit typing their hex
/// would make, without the hex. A blob the tag version has no data for is
/// refused, as [`apply_field_edit_in_game`] refuses it.
fn apply_data_field_edit(tag: &mut TagFile, path: &str, bytes: &[u8]) -> Result<(), String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| "field path no longer resolves".to_owned())?;
    let field_ref = field.as_ref();
    if field_ref.field_type() != TagFieldType::Data {
        return Err(format!("{path} is a {} field, not data", field_ref.type_name()));
    }
    if field_ref.value().is_none() {
        return Err("field data is absent in this tag version".to_owned());
    }
    field
        .set(TagFieldData::Data(bytes.to_vec()))
        .map_err(|error| format!("{error:?}"))
}

/// Set the field at `path` to `value`, already parsed for it.
fn set_field_value(tag: &mut TagFile, path: &str, value: TagFieldData) -> Result<(), String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| "field path no longer resolves".to_owned())?;
    field.set(value).map_err(|error| format!("{error:?}"))
}

fn is_subchunk_backed_field(field_type: TagFieldType) -> bool {
    matches!(
        field_type,
        TagFieldType::StringId
            | TagFieldType::OldStringId
            | TagFieldType::TagReference
            | TagFieldType::Data
            | TagFieldType::ApiInterop
    )
}

pub(crate) fn apply_shader_ops(
    tag: &mut TagFile,
    ops: Vec<ShaderOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        match caught_edit_panic(|| apply_one_shader_op(tag, &op)) {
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

pub(crate) fn apply_shader_param_ops(
    tag: &mut TagFile,
    ops: Vec<ShaderParamOp>,
    dirty: &mut Dirty,
) -> OpsStatus {
    let mut report = OpsStatus::default();
    for op in ops {
        match caught_edit_panic(|| apply_one_shader_param_op(tag, &op)) {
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
        match caught_edit_panic(|| apply_one_model_variant_op(tag, &op)) {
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

fn apply_one_model_variant_op(tag: &mut TagFile, op: &ModelVariantOp) -> Result<String, String> {
    match op {
        ModelVariantOp::Create { name, regions } => {
            with_new_element(tag, "variants", |tag, index| {
                apply_field_edit(tag, &format!("variants[{index}]/name"), name)?;
                write_model_variant_regions(tag, index, regions)?;
                Ok(format!("Created model variant '{name}'"))
            })
        }
        ModelVariantOp::Update {
            variant_index,
            regions,
        } => {
            ensure_block_element_exists(tag, "variants", *variant_index)?;
            write_model_variant_regions(tag, *variant_index, regions)?;
            Ok(format!("Updated model variant {}", variant_index))
        }
    }
}

fn write_model_variant_regions(
    tag: &mut TagFile,
    variant_index: usize,
    regions: &[ModelVariantRegionChoice],
) -> Result<(), String> {
    let regions_path = format!("variants[{variant_index}]/regions");
    clear_block(tag, &regions_path)?;
    for region in regions {
        let region_index = add_block_element(tag, &regions_path)?;
        apply_field_edit(
            tag,
            &format!("{regions_path}[{region_index}]/region name"),
            &region.region_name,
        )?;
        let permutations_path = format!("{regions_path}[{region_index}]/permutations");
        let permutation_index = add_block_element(tag, &permutations_path)?;
        apply_field_edit(
            tag,
            &format!("{permutations_path}[{permutation_index}]/permutation name"),
            &region.permutation_name,
        )?;
    }
    Ok(())
}

fn ensure_block_element_exists(tag: &TagFile, path: &str, index: usize) -> Result<(), String> {
    let block = tag
        .root()
        .field_path(path)
        .and_then(|field| field.as_block())
        .ok_or_else(|| format!("{path} block not found"))?;
    if index < block.len() {
        Ok(())
    } else {
        Err(format!("{path}[{index}] is out of range"))
    }
}

pub(crate) fn add_block_element(tag: &mut TagFile, path: &str) -> Result<usize, String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| format!("{path} block not found"))?;
    let mut block = field
        .as_block_mut()
        .ok_or_else(|| format!("{path} is not a block"))?;
    Ok(block.add_element())
}

/// Add an element to the block at `path` and fill it with `fill`. If filling
/// fails, the element is deleted again, so a failed op leaves the tag as it
/// found it.
///
/// Ops that add an element and then write its fields used to stop at the
/// first failed write and leave the half-built element behind. Their callers
/// only mark the document dirty on success, so that element was an unsaved
/// change nothing knew about.
fn with_new_element<T>(
    tag: &mut TagFile,
    path: &str,
    fill: impl FnOnce(&mut TagFile, usize) -> Result<T, String>,
) -> Result<T, String> {
    let index = add_block_element(tag, path)?;
    fill(tag, index).inspect_err(|_| delete_block_element(tag, path, index))
}

/// Undo an element added by this module. Best effort: it runs on a path that
/// is already reporting an error.
fn delete_block_element(tag: &mut TagFile, path: &str, index: usize) {
    let mut root = tag.root_mut();
    if let Some(mut field) = root.field_path_mut(path)
        && let Some(mut block) = field.as_block_mut()
    {
        let _ = block.delete_element(index);
    }
}

/// An element found by name, or created because it was missing. A caller that
/// fails later removes it only if it made it.
#[derive(Clone, Copy)]
struct Ensured {
    index: usize,
    created: bool,
}

fn clear_block(tag: &mut TagFile, path: &str) -> Result<(), String> {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .ok_or_else(|| format!("{path} block not found"))?;
    let mut block = field
        .as_block_mut()
        .ok_or_else(|| format!("{path} is not a block"))?;
    block.clear();
    Ok(())
}

pub(crate) fn apply_one_shader_param_op(
    tag: &mut TagFile,
    op: &ShaderParamOp,
) -> Result<String, String> {
    let block_path = &op.parameters_block_path;
    with_new_element(tag, block_path, |tag, new_idx| {
        let name_path = format!("{block_path}[{new_idx}]/parameter name");
        apply_field_edit(tag, &name_path, &op.parameter_name)?;
        if let Some(kind) = op.parameter_type {
            write_parameter_kind(tag, &format!("{block_path}[{new_idx}]/parameter type"), kind)?;
        }
        for initial in &op.initial_fields {
            let field = escape_field_path_segment(&initial.field);
            apply_field_edit(
                tag,
                &format!("{block_path}[{new_idx}]/{field}"),
                &initial.input,
            )?;
        }
        for animated in &op.animated_parameters {
            apply_one_shader_op(
                tag,
                &ShaderOp {
                    animated_block_path: format!("{block_path}[{new_idx}]/animated parameters"),
                    output: animated.output,
                    initial_function: animated.initial_function.clone(),
                    wrapper_fields: animated.wrapper_fields.clone(),
                },
            )?;
        }
        Ok(format!(
            "Created parameter '{}' at {block_path}[{new_idx}]",
            op.parameter_name
        ))
    })
}

/// The blocks of functions a parameter carries, by game: a render method's
/// `parameters[]` call theirs `animated parameters`, a Halo 4 material's
/// `material parameters[]` (and H2A's and Halo 5's) `function parameters`.
/// The fields inside (`type`, `input name`, `range name`, `time period`,
/// `function/data`) are the same in both.
const PARAMETER_FUNCTION_BLOCKS: [&str; 2] = ["animated parameters", "function parameters"];

/// `path`, a parameter's function block named as a render method names it,
/// turned into the block this tag's parameter has. The shader grid's rows
/// are shared by render methods and materials, and name the block the
/// render-method way; the parameter's own schema says which it is.
fn parameter_function_block(tag: &TagFile, path: &str) -> String {
    let Some(parameter) = PARAMETER_FUNCTION_BLOCKS
        .iter()
        .find_map(|block| path.strip_suffix(block).and_then(|rest| rest.strip_suffix('/')))
    else {
        return path.to_owned();
    };
    PARAMETER_FUNCTION_BLOCKS
        .iter()
        .map(|block| format!("{parameter}/{block}"))
        .find(|candidate| tag.root().field_path(candidate).is_some())
        .unwrap_or_else(|| path.to_owned())
}

pub(crate) fn apply_one_shader_op(
    tag: &mut TagFile,
    op: &ShaderOp,
) -> Result<String, String> {
    let block_path = &parameter_function_block(tag, &op.animated_block_path);
    with_new_element(tag, block_path, |tag, new_idx| {
        let type_path = format!("{block_path}[{new_idx}]/type");
        write_function_output(tag, &type_path, op.output)?;
        // The initial `mapping_function` blob goes into `function/data`.
        let data_path = format!("{block_path}[{new_idx}]/function/data");
        apply_data_field_edit(tag, &data_path, &op.initial_function)?;
        write_function_wrapper_fields(tag, &format!("{block_path}[{new_idx}]"), &op.wrapper_fields)?;
        Ok(format!(
            "Added animated parameter (type {}) at {block_path}[{new_idx}]",
            op.output.name()
        ))
    })
}

/// Set a new function's own fields beside its data (`input name`, `range
/// name`, `time period`) on the element at `element_path`. Halo 2 calls the
/// time field `time period in seconds` in some layouts; a field the layout
/// lacks altogether is skipped, as the function editor never offers it.
fn write_function_wrapper_fields(
    tag: &mut TagFile,
    element_path: &str,
    fields: &[ShaderParamInitialField],
) -> Result<(), String> {
    for initial in fields {
        let field = initial.field.as_str();
        let names: &[&str] = if field == "time period" {
            &["time period", "time period in seconds"]
        } else {
            std::slice::from_ref(&field)
        };
        let path = names
            .iter()
            .map(|name| format!("{element_path}/{}", escape_field_path_segment(name)))
            .find(|path| tag.root().field_path(path).is_some());
        if let Some(path) = path {
            apply_field_edit(tag, &path, &initial.input)?;
        }
    }
    Ok(())
}

/// The signed index held by any block-index value variant.
pub(crate) fn block_index_value(value: &TagFieldData) -> Option<i64> {
    match value {
        TagFieldData::CharBlockIndex(v) | TagFieldData::CustomCharBlockIndex(v) => Some(*v as i64),
        TagFieldData::ShortBlockIndex(v) | TagFieldData::CustomShortBlockIndex(v) => {
            Some(*v as i64)
        }
        TagFieldData::LongBlockIndex(v) | TagFieldData::CustomLongBlockIndex(v) => Some(*v as i64),
        _ => None,
    }
}

/// Engine-resolved target used by both pickers and reference repair.
pub(crate) type BlockIndexTarget = blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTarget;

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
    use crate::core::document::ops::{BlockOp, BlockOpKind};
    use crate::core::document::ops::{FunctionDataOp, H2ShaderParamOp};
    use crate::core::document::ops::{ShaderParamInitialField, ShaderParamOp};
    use crate::core::document::value::{append_field_path, is_editable_tag, is_saveable_tag};
    use crate::core::format::TagNameIndex;
    use crate::core::game::GameId;
    use crate::core::test_kits::test_definition_path;

    // Halo 2's function byte blocks, written by `replace_halo2_function_byte_block`.

    use crate::core::document::h2_test_support::{
        assert_h2_write_atomic_verifies, h2_shader_with_animation, halo2_function_bytes,
        seed_halo2_function_byte_block, seed_halo2_raw_function_byte_block,
    };

    fn h2_constant(value: f32) -> Vec<u8> {
        blam_tags::H2Function::new_constant(value).to_bytes()
    }

    #[test]
    fn halo2_function_byte_block_rejects_invalid_mapping_function_before_clear() {
        let (mut tag, block_path) = h2_shader_with_animation(0);
        let original = h2_constant(0.25);
        seed_halo2_function_byte_block(&mut tag, &block_path, &original);

        assert!(replace_halo2_function_byte_block(&mut tag, &block_path, &[1, 2, 3]).is_err());

        assert_eq!(halo2_function_bytes(&tag, &block_path).unwrap(), original);
    }

    #[test]
    fn halo2_function_byte_block_same_length_edit_writes_in_place() {
        let (mut tag, block_path) = h2_shader_with_animation(6);
        seed_halo2_function_byte_block(&mut tag, &block_path, &h2_constant(0.25));
        let edited = h2_constant(0.75);

        replace_halo2_function_byte_block(&mut tag, &block_path, &edited).unwrap();

        assert_eq!(halo2_function_bytes(&tag, &block_path).unwrap(), edited);
        assert_h2_write_atomic_verifies(&tag, "h2_function_same_len");
    }

    #[test]
    fn damage_effect_vibration_byte_block_same_length_edit_preserves_36_bytes() {
        let (mut tag, block_path) = h2_shader_with_animation(0);
        let mut original = vec![0; 36];
        original[0] = 2;
        original[1] = 0;
        original[2] = 1;
        original[20..24].copy_from_slice(&0.8f32.to_le_bytes());
        original[24..28].copy_from_slice(&0.4f32.to_le_bytes());
        original[32..36].copy_from_slice(&1.0f32.to_le_bytes());
        seed_halo2_raw_function_byte_block(&mut tag, &block_path, &original);
        let mut edited = original.clone();
        edited[2] = 2;
        edited[20..24].copy_from_slice(&1.0f32.to_le_bytes());
        edited[24..28].copy_from_slice(&0.7f32.to_le_bytes());

        replace_halo2_function_byte_block(&mut tag, &block_path, &edited).unwrap();

        let written = halo2_function_bytes(&tag, &block_path).unwrap();
        assert_eq!(written.len(), 36);
        assert_eq!(written, edited);
        assert_eq!(&written[32..36], &original[32..36]);
    }

    #[test]
    fn halo2_function_byte_block_existing_length_change_rebuilds_block() {
        let (mut tag, block_path) = h2_shader_with_animation(0);
        seed_halo2_function_byte_block(&mut tag, &block_path, &h2_constant(0.25));
        let mut linear_key = vec![0u8; 32];
        linear_key[0] = 5;
        linear_key[4..8].copy_from_slice(&0.0f32.to_le_bytes());
        linear_key[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        for &(x, y) in &[(0.0_f32, 0.0_f32), (0.25, 1.0), (0.75, 1.0), (1.0, 0.0)] {
            linear_key.extend_from_slice(&x.to_le_bytes());
            linear_key.extend_from_slice(&y.to_le_bytes());
        }
        for _ in 0..12 {
            linear_key.extend_from_slice(&0.0_f32.to_le_bytes());
        }

        replace_halo2_function_byte_block(&mut tag, &block_path, &linear_key).unwrap();

        assert_eq!(halo2_function_bytes(&tag, &block_path).unwrap(), linear_key);
        assert_h2_write_atomic_verifies(&tag, "h2_function_resize");
    }

    #[test]
    fn halo2_function_byte_block_empty_creation_rebuilds_block() {
        let (mut tag, block_path) = h2_shader_with_animation(0);
        let bytes = h2_constant(0.25);

        replace_halo2_function_byte_block(&mut tag, &block_path, &bytes).unwrap();

        assert_eq!(halo2_function_bytes(&tag, &block_path).unwrap(), bytes);
        assert_h2_write_atomic_verifies(&tag, "h2_function_empty_create");
    }

    fn test_tag() -> TagFile {
        TagFile::new(crate::core::test_kits::definitions().join(
            "haloreach_mcc/test_tag.json",
        ))
        .expect("load test-tag definition")
    }

    fn add_basic_elements(tag: &mut TagFile, count: usize) {
        for _ in 0..count {
            apply_one_block_op(
                tag,
                &BlockOp {
                    path: "basic block".to_owned(),
                    kind: BlockOpKind::Add,
                },
            )
            .expect("add basic block element");
        }
    }

    fn set_test_indices(tag: &mut TagFile, char_index: i64, short_index: i64, long_index: i64) {
        apply_field_edit(tag, "char block index", &char_index.to_string()).unwrap();
        apply_field_edit(tag, "short block index", &short_index.to_string()).unwrap();
        apply_field_edit(tag, "long block index", &long_index.to_string()).unwrap();
    }

    fn test_indices(tag: &TagFile) -> [i128; 3] {
        let root = tag.root();
        [
            root.read_int_any("char block index").unwrap(),
            root.read_int_any("short block index").unwrap(),
            root.read_int_any("long block index").unwrap(),
        ]
    }

    /// A panic inside an edit becomes an error naming it, distinct from the
    /// edit's own result, so the op loops can fail the edit instead of the UI
    /// thread.
    #[test]
    fn a_panicking_edit_is_caught_as_an_internal_edit_panic() {
        let caught = caught_edit_panic(|| -> Result<(), String> { panic!("engine setter broke") });
        assert_eq!(caught, Err("internal edit panic: engine setter broke".to_owned()));
        assert_eq!(caught_edit_panic(|| Err::<(), _>("refused".to_owned())), Ok(Err("refused".to_owned())));
        assert_eq!(
            catch_edit_unwind(|| -> Result<(), String> { panic!("again") }),
            Err("internal edit panic: again".to_owned())
        );
    }

    #[test]
    fn halo2_hud_effect_paste_cannot_exceed_single_entry_limit() {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo2_mcc/new_hud_definition.json")).unwrap();
        let add = |tag: &mut TagFile, path: &str| apply_one_block_op(tag,
            &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }).unwrap();
        add(&mut tag, "bitmap widgets");
        let path = "bitmap widgets[0]/effect";
        add(&mut tag, path);
        let block = tag.root().field_path(path).unwrap().as_block().unwrap();
        assert_eq!(block.definition().max_count(), 1);
        let copied = block.element_snapshot(0).unwrap();
        for kind in [
            BlockOpKind::Paste { at: 1, elements: vec![copied.clone()].into() },
            BlockOpKind::ReplaceElement { at: 0, elements: vec![copied.clone(), copied.clone()].into() },
            BlockOpKind::ReplaceBlock { elements: vec![copied.clone(), copied.clone()].into() },
        ] {
            let result = apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(), kind });
            assert!(result.is_err(), "An oversized HUD effect paste must be refused: {result:?}");
            assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().len(), 1,
                "Refused replacements must leave the original block intact");
        }
        for kind in [
            BlockOpKind::ReplaceElement { at: 0, elements: vec![copied.clone()].into() },
            BlockOpKind::ReplaceBlock { elements: vec![copied.clone()].into() },
        ] {
            apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(), kind }).unwrap();
            assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().len(), 1);
        }
        apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(), kind: BlockOpKind::DeleteAll }).unwrap();
        apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(),
            kind: BlockOpKind::Paste { at: 0, elements: vec![copied].into() } }).unwrap();
        assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().len(), 1);
    }

    /// The shared entry point holds a block's limit for the ops that grow it
    /// by one as well as for clipboard ops: a full block refuses Add, Insert
    /// and Duplicate and is left as it was, whatever its caller gated.
    #[test]
    fn a_full_block_refuses_add_insert_and_duplicate() {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo2_mcc/new_hud_definition.json")).unwrap();
        let add = |tag: &mut TagFile, path: &str| apply_one_block_op(tag,
            &BlockOp { path: path.to_owned(), kind: BlockOpKind::Add });
        add(&mut tag, "bitmap widgets").unwrap();
        let path = "bitmap widgets[0]/effect";
        add(&mut tag, path).unwrap();
        assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().definition().max_count(), 1);
        for kind in [BlockOpKind::Add, BlockOpKind::Insert(0), BlockOpKind::Duplicate(0)] {
            let result = apply_one_block_op(&mut tag, &BlockOp { path: path.to_owned(), kind });
            assert!(result.as_ref().is_err_and(|error| error.contains("maximum of 1")), "{result:?}");
            assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().len(), 1);
        }
    }

    #[test]
    fn entry_replacement_preserves_links_and_whole_block_replacement_clears_them() {
        for whole_block in [false, true] {
            let mut tag = test_tag();
            add_basic_elements(&mut tag, 3);
            set_test_indices(&mut tag, 0, 1, 2);
            let copied = tag.root().field_path("basic block").unwrap().as_block().unwrap()
                .element_snapshot(0).unwrap();
            let kind = if whole_block {
                BlockOpKind::ReplaceBlock { elements: vec![copied].into() }
            } else {
                BlockOpKind::ReplaceElement { at: 1, elements: vec![copied].into() }
            };
            apply_one_block_op(&mut tag, &BlockOp { path: "basic block".to_owned(), kind }).unwrap();
            assert_eq!(test_indices(&tag), if whole_block { [-1, -1, -1] } else { [0, 1, 2] });
        }
    }

    #[test]
    fn over_limit_blocks_allow_same_size_replacement_and_shrinking() {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo2_mcc/new_hud_definition.json")).unwrap();
        add_block_element(&mut tag, "bitmap widgets").unwrap();
        let path = "bitmap widgets[0]/effect";
        // Simulate a pre-existing malformed tag, bypassing command validation.
        for _ in 0..3 { add_block_element(&mut tag, path).unwrap(); }
        let copied = tag.root().field_path(path).unwrap().as_block().unwrap().element_snapshot(0).unwrap();
        for kind in [
            BlockOpKind::ReplaceElement { at: 1, elements: vec![copied.clone()].into() },
            BlockOpKind::ReplaceBlock { elements: vec![copied.clone(), copied.clone()].into() },
        ] {
            apply_one_block_op(&mut tag, &BlockOp { path: path.into(), kind }).unwrap();
        }
        assert_eq!(tag.root().field_path(path).unwrap().as_block().unwrap().len(), 2);
        assert!(apply_one_block_op(&mut tag, &BlockOp { path: path.into(),
            kind: BlockOpKind::Paste { at: 0, elements: vec![copied].into() } }).is_err());
    }

    #[test]
    fn insert_and_delete_preserve_declared_block_index_targets() {
        let mut tag = test_tag();
        add_basic_elements(&mut tag, 3);
        set_test_indices(&mut tag, 0, 1, 2);

        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "basic block".to_owned(),
                kind: BlockOpKind::Insert(1),
            },
        )
        .unwrap();
        assert_eq!(test_indices(&tag), [0, 2, 3]);

        // Removing the newly inserted element restores every old position.
        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "basic block".to_owned(),
                kind: BlockOpKind::Delete(1),
            },
        )
        .unwrap();
        assert_eq!(test_indices(&tag), [0, 1, 2]);

        // A reference to the removed entry becomes <none>; later references
        // move down while earlier references remain unchanged.
        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "basic block".to_owned(),
                kind: BlockOpKind::Delete(1),
            },
        )
        .unwrap();
        assert_eq!(test_indices(&tag), [0, -1, 1]);
    }

    fn set_test_flags(tag: &mut TagFile, mask: u32) {
        for name in ["byte block flags", "word block flags", "dword block flags"] {
            apply_field_edit(tag, name, &mask.to_string()).unwrap();
        }
    }

    fn test_flags(tag: &TagFile) -> [i128; 3] {
        let root = tag.root();
        ["byte block flags", "word block flags", "dword block flags"]
            .map(|name| root.read_int_any(name).unwrap())
    }

    /// Bit `n` of a block-flags field is element `n`, so the bits follow the
    /// elements through every structural edit, as block indices do.
    #[test]
    fn block_flags_follow_their_elements() {
        let mut tag = test_tag();
        // Three, so the insert stays within the block's limit of 4.
        add_basic_elements(&mut tag, 3);
        let op = |tag: &mut TagFile, kind| {
            apply_one_block_op(tag, &BlockOp { path: "basic block".to_owned(), kind }).unwrap();
        };

        // Elements 0 and 2 set.
        set_test_flags(&mut tag, 0b0101);
        op(&mut tag, BlockOpKind::Insert(1));
        assert_eq!(test_flags(&tag), [0b1001; 3], "an insert shifts the later bits up");
        op(&mut tag, BlockOpKind::Delete(1));
        assert_eq!(test_flags(&tag), [0b0101; 3], "deleting the new element restores them");
        op(&mut tag, BlockOpKind::Delete(0));
        assert_eq!(test_flags(&tag), [0b0010; 3], "a deleted element's bit is cleared, later bits shift down");
        op(&mut tag, BlockOpKind::Duplicate(0));
        assert_eq!(test_flags(&tag), [0b0100; 3], "a duplicate is not flagged, later bits shift up");
        op(&mut tag, BlockOpKind::Reorder { order: vec![2, 0, 1] });
        assert_eq!(test_flags(&tag), [0b0001; 3], "a reorder carries each bit with its element");
        op(&mut tag, BlockOpKind::DeleteAll);
        assert_eq!(test_flags(&tag), [0; 3], "deleting every element clears every bit");
    }

    /// Bits past the block's end stand for no element: they stay put, and a
    /// bit pushed past the field's width is dropped rather than wrapped.
    ///
    /// `basic block` holds at most 4, and an op refuses to grow it past
    /// that, so the oversized block is built and the insert made through the
    /// engine, then remapped as an Insert op remaps.
    #[test]
    fn block_flags_past_the_block_or_the_width() {
        let mut tag = test_tag();
        let grow = |tag: &mut TagFile, insert_at: Option<usize>| {
            let mut root = tag.root_mut();
            let mut field = root.field_path_mut("basic block").unwrap();
            let mut block = field.as_block_mut().unwrap();
            match insert_at {
                Some(at) => block.insert_element(at).unwrap(),
                None => _ = block.add_element(),
            }
        };
        for _ in 0..8 {
            grow(&mut tag, None);
        }
        // Element 7 set, plus (where the field is wide enough) bit 9, which no
        // element has.
        apply_field_edit(&mut tag, "byte block flags", &(1 << 7).to_string()).unwrap();
        for name in ["word block flags", "dword block flags"] {
            apply_field_edit(&mut tag, name, &((1 << 7) | (1 << 9)).to_string()).unwrap();
        }
        grow(&mut tag, Some(0));
        remap_block_index_references(
            &mut tag,
            "basic block",
            &BlockElementRemap::inserted(8, 0, 1).excluding_new_elements(0..1),
            &Default::default(),
        )
        .unwrap();
        let [byte, word, dword] = test_flags(&tag);
        assert_eq!(byte, 0, "element 7 moved to bit 8, past an 8-bit field");
        assert_eq!(word, (1 << 8) | (1 << 9));
        assert_eq!(dword, (1 << 8) | (1 << 9));
    }

    #[test]
    fn duplicate_shifts_only_entries_after_the_copy_source() {
        let mut tag = test_tag();
        add_basic_elements(&mut tag, 3);
        set_test_indices(&mut tag, 0, 1, 2);

        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "basic block".to_owned(),
                kind: BlockOpKind::Duplicate(1),
            },
        )
        .unwrap();
        assert_eq!(test_indices(&tag), [0, 1, 3]);
    }

    #[test]
    fn reordering_repairs_external_indices_of_every_integer_width() {
        let mut tag = test_tag();
        add_basic_elements(&mut tag, 3);
        set_test_indices(&mut tag, 0, 1, 2);

        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "basic block".to_owned(),
                kind: BlockOpKind::Reorder { order: vec![1, 2, 0] },
            },
        ).unwrap();
        assert_eq!(test_indices(&tag), [2, 0, 1]);
    }

    #[test]
    fn nested_declared_reference_resolves_its_ancestor_target() {
        let mut tag =
            TagFile::new(crate::core::test_kits::definitions().join("halo2_mcc/model.json")).unwrap();
        add_elements_at(&mut tag, "variants", 3);
        add_elements_at(&mut tag, "variants[0]/regions", 1);
        apply_field_edit(&mut tag, "variants[0]/regions[0]/parent variant", "2").unwrap();

        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "variants".to_owned(),
                kind: BlockOpKind::Insert(1),
            },
        )
        .unwrap();
        assert_eq!(
            tag.root()
                .descend("variants[0]/regions[0]")
                .and_then(|region| region.read_int_any("parent variant")),
            Some(3)
        );
    }

    #[test]
    fn classic_parent_node_reference_is_remapped() {
        let mut tag =
            TagFile::new(crate::core::test_kits::definitions().join("haloce_mcc/model.json")).unwrap();
        add_elements_at(&mut tag, "nodes", 3);
        apply_field_edit(&mut tag, "nodes[0]/parent node index", "2").unwrap();

        apply_one_block_op(
            &mut tag,
            &BlockOp {
                path: "nodes".to_owned(),
                kind: BlockOpKind::Insert(1),
            },
        )
        .unwrap();
        assert_eq!(
            tag.root()
                .descend("nodes[0]")
                .and_then(|node| node.read_int_any("parent node index")),
            Some(3)
        );
    }

    fn add_elements_at(tag: &mut TagFile, path: &str, count: usize) {
        for _ in 0..count {
            apply_one_block_op(
                tag,
                &BlockOp {
                    path: path.to_owned(),
                    kind: BlockOpKind::Add,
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

    /// A value typed into a new scalar row that does not parse must fail the
    /// whole op. It used to fail only its last step, leaving the parameter it
    /// had just added — named, empty, and unknown to the dirty flag.
    #[test]
    fn a_failed_shader_parameter_op_leaves_no_parameter_behind() {
        let schema = locate_definitions_root().join("halo3_mcc/shader.json");
        let mut tag = TagFile::new(schema).unwrap();
        let before = parameter_count(&tag);

        let result = apply_one_shader_param_op(
            &mut tag,
            &ShaderParamOp {
                parameters_block_path: PARAMETERS.to_owned(),
                parameter_name: "specular_coefficient".to_owned(),
                parameter_type: None,
                initial_fields: vec![ShaderParamInitialField {
                    field: "real".to_owned(),
                    input: "not a number".to_owned(),
                }],
                animated_parameters: Vec::new(),
            },
        );

        assert!(result.is_err());
        assert_eq!(parameter_count(&tag), before);

        // And the same op with a value that parses still adds one.
        apply_one_shader_param_op(
            &mut tag,
            &ShaderParamOp {
                parameters_block_path: PARAMETERS.to_owned(),
                parameter_name: "specular_coefficient".to_owned(),
                parameter_type: None,
                initial_fields: vec![ShaderParamInitialField {
                    field: "real".to_owned(),
                    input: "0.5".to_owned(),
                }],
                animated_parameters: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(parameter_count(&tag), before + 1);
    }

    /// A new parameter's `parameter type` and its function's `type` are
    /// written by option name, and the function's bytes as they are: the tag
    /// reads back the options named, not whatever an index meant.
    #[test]
    fn a_shader_parameter_op_writes_its_kinds_by_name_and_its_function_bytes_as_given() {
        use blam_tags::render_method::{RenderMethodAnimatedParameterType, RenderMethodParameterType};
        let schema = locate_definitions_root().join("halo3_mcc/shader.json");
        let mut tag = TagFile::new(schema).unwrap();
        let bytes = blam_tags::tag_function::BlobFunction::new_constant(0.25).to_bytes();
        apply_one_shader_param_op(
            &mut tag,
            &ShaderParamOp {
                parameters_block_path: PARAMETERS.to_owned(),
                parameter_name: "tint".to_owned(),
                parameter_type: Some(ShaderParameterKind::RenderMethod(RenderMethodParameterType::ArgbColor)),
                initial_fields: Vec::new(),
                animated_parameters: vec![crate::core::document::ops::ShaderParamInitialAnimated {
                    output: FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Alpha),
                    initial_function: bytes.clone(),
                    wrapper_fields: Vec::new(),
                }],
            },
        )
        .unwrap();
        let root = tag.root();
        let parameter = root
            .descend(&format!("{PARAMETERS}[0]"))
            .unwrap();
        assert_eq!(parameter.read_enum_option("parameter type").as_deref(), Some("argb color"));
        let function = root
            .descend(&format!("{PARAMETERS}[0]/animated parameters[0]"))
            .unwrap();
        assert_eq!(function.read_enum_option("type").as_deref(), Some("alpha"));
        let data = root
            .field_path(&format!("{PARAMETERS}[0]/animated parameters[0]/function/data"))
            .and_then(|field| field.value());
        assert_eq!(data, Some(TagFieldData::Data(bytes)));
    }

    /// The disagreeing case: a material's output has no option of its name in
    /// a render method's `animated parameter type` (`scale u` is a render
    /// method's `scale x` by index), so the op fails, and takes the parameter
    /// it made with it, rather than writing the index.
    #[test]
    fn a_material_output_in_a_render_method_block_is_refused_not_written_by_index() {
        let schema = locate_definitions_root().join("halo3_mcc/shader.json");
        let mut tag = TagFile::new(schema).unwrap();
        let before = parameter_count(&tag);
        let result = apply_one_shader_param_op(
            &mut tag,
            &ShaderParamOp {
                parameters_block_path: PARAMETERS.to_owned(),
                parameter_name: "base_map".to_owned(),
                parameter_type: None,
                initial_fields: Vec::new(),
                animated_parameters: vec![crate::core::document::ops::ShaderParamInitialAnimated {
                    output: FunctionOutput::Material(blam_tags::material::MaterialFunctionType::ScaleU),
                    initial_function: blam_tags::tag_function::BlobFunction::new_constant(1.0).to_bytes(),
                    wrapper_fields: Vec::new(),
                }],
            },
        );
        assert!(result.is_err(), "{result:?}");
        assert_eq!(parameter_count(&tag), before);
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
            block_ops: vec![BlockOp { path: PARAMETERS.to_owned(), kind: BlockOpKind::Delete(0) }],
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
            block_ops: vec![BlockOp { path: path.to_owned(), kind: BlockOpKind::Add }],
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
            ops.block_ops.push(BlockOp { path: "nodes".into(), kind: BlockOpKind::Add });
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
        ops.block_ops.push(BlockOp { path: "nodes".into(), kind: BlockOpKind::Add });
        let applied = apply_deferred_ops(&mut doc, ops, "Add node", None);
        assert!(applied.status.as_deref().is_none_or(|status| !status.contains("undo")), "{:?}", applied.status);
        assert!(doc.dirty.is_set());
        assert!(doc.journal.can_undo(), "the edit has an undo step");
        doc.journal.end_edit_window();
        let (state, label) = doc.journal_undo().expect("one undo step");
        assert_eq!(label, "Add node");
        let crate::core::document::journal::StepState::Tag(before) = state else { panic!("held as a tag") };
        assert_eq!(before.root().field("nodes").and_then(|field| field.as_block()).map(|block| block.len()), Some(0));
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

    /// A batch takes an undo step when it changes the tag, whatever kinds of
    /// op it holds: the step is kept because the batch marked the tag dirty,
    /// not because someone listed the op's kind (the H2 shader grid's and the
    /// function editor's kinds were once left off such a list). A batch whose
    /// every op fails before touching the tag takes none and leaves the redo
    /// history alone; it used to push a step that undid nothing.
    #[test]
    fn a_batch_takes_an_undo_step_only_when_it_changes_the_tag() {
        // A document with a redo step to lose.
        let with_redo = || {
            let mut doc = document();
            doc.journal_begin_edit("earlier");
            doc.journal.end_edit_window();
            let (state, _) = doc.journal_undo().unwrap();
            doc.replace(state.test_tag());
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
        apply_deferred_ops(
            &mut changed,
            DeferredOps {
                pending: vec![
                    PendingFieldEdit { path: "missing".to_owned(), input: "1".to_owned() },
                    PendingFieldEdit { path, input: "7".to_owned() },
                ],
                ..DeferredOps::default()
            },
            "Edit", None);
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
                block_ops: vec![BlockOp { path: "string references".to_owned(), kind: BlockOpKind::Reorder { order: vec![2, 0, 1] } }],
                ..DeferredOps::default()
            }, "Reorder strings", None);
            let bytes = doc.tag().write_to_bytes().unwrap();
            let reopened = TagFile::read_from_bytes(&bytes).unwrap();
            let list = read_string_list(&reopened).unwrap();
            let mut expected = vec![entries[2].clone(), entries[0].clone(), entries[1].clone()];
            expected[0].texts[0] = Some("Edited before dropping".to_owned());
            assert_eq!(list.entries, expected, "{game:?}");
            assert_eq!(list.damaged_offsets, 0, "{game:?}");
            doc.journal.end_edit_window();
            let (snapshot, _) = doc.journal_undo().unwrap();
            assert_eq!(snapshot.test_bytes(), before, "{game:?}");
        }
    }

    #[test]
    fn hud_reorder_keeps_message_text_and_runtime_elements_together_and_undoes() {
        use blam_tags::string_list::{self as strings,StringEntry,StringListEdit};
        let mut tag=TagFile::new_classic(locate_definitions_root().join("haloce_mcc/hud_message_text.json"),blam_tags::tag_files::tag_files_dx9::ClassicEngine::HaloCe).unwrap();
        let entries=vec![StringEntry {id:Some("pickup".into()),texts:vec![Some("Hold %{18} %{32}".into())]},StringEntry {id:Some("exit".into()),texts:vec![Some("%{13}".into())]}];
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&[StringListEdit::Insert {at:0,entries:entries.clone()}]).unwrap();
        let mut doc=TagDocument::clean(tag); let before=doc.tag().write_to_bytes().unwrap();
        apply_deferred_ops(&mut doc,DeferredOps {index_targets: Some(Ok(std::sync::Arc::new(Default::default()))), block_ops:vec![BlockOp {path:"messages".into(),kind:BlockOpKind::Reorder {order:vec![1,0]}}],..Default::default()},"Reorder HUD messages", None);
        assert_eq!(strings::read_string_list(doc.tag()).unwrap().entries,vec![entries[1].clone(),entries[0].clone()]);
        strings::apply_string_list_edits(doc.tag_mut(),Some(GameId::HaloCe),&[StringListEdit::SetText {index:0,language:0,text:"Changed %{26}".into()}]).unwrap();
        let bytes=doc.tag().write_to_bytes().unwrap();
        let reopened=blam_tags::tag_files::tag_files_dx9::read_classic_tag_file(&bytes,blam_tags::tag_files::tag_group_layout::TagLayout::from_json(locate_definitions_root().join("haloce_mcc/hud_message_text.json")).unwrap()).unwrap();
        assert_eq!(strings::read_string_list(&reopened).unwrap().entries[1],entries[0]);
        doc.journal.end_edit_window(); let (snapshot,_)=doc.journal_undo().unwrap(); assert_eq!(snapshot.test_bytes(), before);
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
        doc.journal.end_edit_window();
        let (snapshot, _) = doc.journal_undo().expect("one undo step");
        assert_eq!(snapshot.test_bytes(), before);
    }

    // Foundation unit tests.

    #[test]
    fn block_index_value_reads_all_variants() {
        use blam_tags::TagFieldData::*;
        assert_eq!(block_index_value(&CharBlockIndex(-1)), Some(-1));
        assert_eq!(block_index_value(&ShortBlockIndex(5)), Some(5));
        assert_eq!(block_index_value(&LongBlockIndex(42)), Some(42));
        assert_eq!(block_index_value(&CustomShortBlockIndex(3)), Some(3));
        // Non-block-index values don't read as a block index.
        assert_eq!(block_index_value(&LongInteger(7)), None);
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
