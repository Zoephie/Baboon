//! Function view state shared by every function editor: the popup, its
//! snapshot of what was applied, and the edits a frame produces.

use super::*;

impl FunctionView {
    pub(in crate::app) fn from_function(function: TagFunction) -> Self {
        Self {
            function,
            input_name: String::new(),
            range_name: String::new(),
            output: None,
            time_period_in_seconds: 0.0,
            edit: None,
            function_inputs: None,
            color_types: ColorTypeChoices::All,
        }
    }

    pub(in crate::app) fn from_animated(
        animated: &RenderMethodAnimatedParameter,
        function: TagFunction,
    ) -> Self {
        Self {
            function,
            input_name: animated.input_name.clone(),
            range_name: animated.range_name.clone(),
            output: animated.parameter_type.map(|kind| FunctionOutput::RenderMethod(kind.get())),
            time_period_in_seconds: animated.time_period_in_seconds,
            edit: None,
            function_inputs: None,
            color_types: ColorTypeChoices::All,
        }
    }

    pub(in crate::app) fn with_edit(mut self, paths: FunctionEditPaths) -> Self {
        self.edit = Some(paths);
        self
    }

    pub(in crate::app) fn with_color_types(mut self, choices: ColorTypeChoices) -> Self {
        self.color_types = choices;
        self
    }

    pub(in crate::app) fn data_bytes(&self) -> Vec<u8> {
        self.function.to_bytes()
    }
}

#[derive(Clone)]
/// Cross-frame function editor state bound to one tag and one captured view.
/// The original write targets and last-applied snapshot prevent selection or
/// presentation-setting changes from redirecting an in-progress edit.
pub(in crate::app) struct FunctionPopup {
    pub(super) history: FunctionHistory,
    /// The tag the function belongs to — edits target this tag's doc.
    pub(super) tag_key: String,
    pub(super) title: String,
    pub(super) view: FunctionView,
    /// Whether the owning tag is writable (LE loose file). Read-only
    /// tags still open the dialog but disable the controls.
    pub(super) editable: bool,
    /// Snapshot of the values last pushed as edits; lets us emit a
    /// `PendingFieldEdit` only when something actually changed.
    pub(super) last_applied: FunctionSnapshot,
    /// Currently selected LinearKey control point (drag/x-y target).
    pub(super) selected_point: usize,
    /// Selected graph slot in the Foundation H3+ editor (green=0, red=1).
    pub(super) selected_graph: usize,
    /// A colour its own colour picker is showing, not yet picked: drawn by
    /// the Material Editor's live preview, never written.
    pub(super) tentative_color: Option<(FunctionDraftColorTarget, u32)>,
    /// The live colour picker showing [`Self::tentative_color`], by its
    /// `draft_id`: a picker another replaced never says it stopped, so the
    /// colour is dropped once no picker of that id is open.
    pub(in crate::app) tentative_from: Option<u64>,
    /// Moves on whenever what [`Self::batch`] builds may have changed (the
    /// view, its tentative colour), so a live preview rebuilds the batch only
    /// then rather than every frame. Unique across popups.
    pub(super) revision: u64,
}

impl FunctionPopup {
    /// Capture suggestions before editing starts, including the initial undo state.
    pub(in crate::app) fn with_function_inputs(mut self, menu: Option<blam_tags::string_editor::Menu>) -> Self {
        self.view.function_inputs = menu.map(std::sync::Arc::new);
        self.history = FunctionHistory::new(&self.view);
        self
    }

    /// See [`Self::revision`](#structfield.revision).
    pub(in crate::app) fn revision(&self) -> u64 {
        self.revision
    }

    /// Note that what [`Self::batch`] builds may have changed.
    pub(super) fn touch(&mut self) {
        self.revision = next_popup_revision();
    }

    pub(in crate::app) fn can_step_history(&self, redo: bool) -> bool {
        self.editable && self.history.can_step(redo)
    }

    pub(in crate::app) fn step_history(&mut self, redo: bool) {
        if self.editable && self.history.step(&mut self.view, redo) {
            self.selected_graph = 0;
            self.selected_point = 0;
            self.touch();
        }
    }

    /// The tag the editor's edits go to.
    pub(in crate::app) fn tag_key(&self) -> &str {
        &self.tag_key
    }

    pub(in crate::app) fn new(
        tag_key: String,
        title: String,
        view: FunctionView,
        editable: bool,
    ) -> Self {
        let last_applied = FunctionSnapshot::from_view(&view);
        Self {
            history: FunctionHistory::new(&view),
            tag_key,
            title,
            view,
            editable,
            last_applied,
            selected_point: 0,
            selected_graph: 0,
            tentative_color: None,
            tentative_from: None,
            revision: next_popup_revision(),
        }
    }

    /// What OK writes, as the editor stands; with `tentative`, its colour
    /// picker's colour not yet picked too. `None` when it changes nothing.
    /// OK and the Material Editor's live preview both build it here, so the
    /// preview can't show what OK wouldn't write.
    pub(in crate::app) fn batch(&self, tentative: bool) -> Option<FunctionEditBatch> {
        if !self.editable {
            return None;
        }
        let paths = self.view.edit.clone()?;
        let mut view = self.view.clone();
        if tentative && let Some((FunctionDraftColorTarget::Logical(index), argb)) = self.tentative_color {
            let mut editor = TagFunctionEditor::from_function(view.function.clone());
            if editor.set_color(index, argb).is_ok() {
                view.function = editor.into_function();
            }
        }
        let edits = push_function_edit(&paths, &self.last_applied, &view);
        (!edits.edits.is_empty() || !edits.data_ops.is_empty()).then(|| FunctionEditBatch {
            tag_key: self.tag_key.clone(),
            edits: edits.edits,
            data_ops: edits.data_ops,
        })
    }

    /// Show `color` for `target` in the live preview without picking it, or
    /// stop showing one.
    pub(in crate::app) fn set_tentative_color(&mut self, color: Option<(FunctionDraftColorTarget, u32)>) {
        self.tentative_color = color;
        self.tentative_from = None;
        self.touch();
    }

    /// As [`Self::set_tentative_color`], shown by the live picker `draft_id`.
    pub(in crate::app) fn set_tentative_color_from(&mut self, draft_id: u64, color: Option<(FunctionDraftColorTarget, u32)>) {
        self.tentative_from = color.is_some().then_some(draft_id);
        self.tentative_color = color;
        self.touch();
    }

    pub(in crate::app) fn apply_draft_color(
        &mut self,
        target: FunctionDraftColorTarget,
        argb: u32,
    ) {
        // The picker carries the swatch's original alpha, so `argb` is whole.
        let FunctionDraftColorTarget::Logical(index) = target;
        let mut editor = TagFunctionEditor::from_function(self.view.function.clone());
        if editor.set_color(index, argb).is_ok() {
            self.view.function = editor.into_function();
            self.history.observe(&self.view, false);
        }
        self.tentative_color = None;
        self.tentative_from = None;
        self.touch();
    }
}

/// A fresh [`FunctionPopup::revision`], never handed out before.
fn next_popup_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Values that map to writable tag fields. Compared frame-to-frame to
/// decide which `PendingFieldEdit`s to emit.
/// Raw function bytes are compared in full so changes never silently discard
/// unrecognized classic H2 data.
#[derive(Clone, PartialEq)]
pub(in crate::app) struct FunctionSnapshot {
    pub(super) data: Vec<u8>,
    pub(super) output: Option<FunctionOutput>,
    pub(super) input_name: String,
    pub(super) range_name: String,
    pub(super) time_period: f32,
}

impl FunctionSnapshot {
    pub(in crate::app) fn from_view(view: &FunctionView) -> Self {
        Self {
            data: view.data_bytes(),
            output: view.output,
            input_name: view.input_name.clone(),
            range_name: view.range_name.clone(),
            time_period: view.time_period_in_seconds,
        }
    }
}

/// Edits produced by the function dialog this frame, plus the tag they
/// belong to.
pub(in crate::app) struct FunctionEditBatch {
    pub(in crate::app) tag_key: String,
    pub(in crate::app) edits: Vec<PendingFieldEdit>,
    pub(in crate::app) data_ops: Vec<FunctionDataOp>,
}
