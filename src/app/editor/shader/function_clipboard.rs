//! Copy Function and Paste Function on shader rows: a whole function, the
//! input, range and time period beside it included, from one row to another.
//!
//! The function graph's own menu copies and pastes only the shape, keeping
//! the destination's colors or min and max. These carry everything, and
//! paste onto a row with no function yet by creating one. Rows that take
//! no function offer neither.

use super::*;

/// A shader row's function as Copy Function took it.
#[derive(Clone)]
pub(in crate::app) struct CopiedFunction {
    function: TagFunction,
    input_name: String,
    range_name: String,
    time_period: f32,
}

impl CopiedFunction {
    fn of(view: &FunctionView) -> Self {
        Self {
            function: view.function.clone(),
            input_name: view.input_name.clone(),
            range_name: view.range_name.clone(),
            time_period: view.time_period_in_seconds,
        }
    }

    /// The input, range and time period for a function this paste creates.
    /// Empty ones are left out: a new function starts with none.
    fn wrapper_fields(&self) -> Vec<ShaderParamInitialField> {
        let field = |field: &str, input: String| ShaderParamInitialField { field: field.to_owned(), input };
        let mut fields = Vec::new();
        if !self.input_name.is_empty() {
            fields.push(field("input name", self.input_name.clone()));
        }
        if !self.range_name.is_empty() {
            fields.push(field("range name", self.range_name.clone()));
        }
        if self.time_period != 0.0 {
            fields.push(field("time period", self.time_period.to_string()));
        }
        fields
    }
}

fn function_clipboard_id() -> egui::Id {
    egui::Id::unique("shader_function_clipboard")
}

/// What a paste leaves behind, where the copied function and the row take
/// different outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum PasteKeeps {
    /// Everything comes across.
    Nothing,
    /// A color row keeps its own colors (the copied function has a single
    /// value, or colors this row doesn't take).
    Colors,
    /// A single-value row keeps its own min and max (the copied function
    /// has colors).
    Bounds,
}

/// The copied function as the destination row takes it: whole where both
/// have the same kind of output, otherwise its shape onto the row's own
/// colors or min and max. An error says why it can't: across Halo 2 and
/// Halo 3+ formats, or a shape the row can't take.
pub(in crate::app) fn function_for_row(
    copied: &TagFunction,
    destination: &TagFunction,
    choices: ColorTypeChoices,
) -> Result<(TagFunction, PasteKeeps), &'static str> {
    if copied.encoding() != destination.encoding() {
        return Err("Halo 2 and Halo 3+ functions use different formats");
    }
    let source = TagFunctionEditor::from_function(copied.clone());
    let target = TagFunctionEditor::from_function(destination.clone());
    let scalar = |editor: &TagFunctionEditor| editor.clamp_range().is_some();
    if scalar(&source) == scalar(&target) && choices.allows(source.color_graph_type()) {
        return Ok((copied.clone(), PasteKeeps::Nothing));
    }
    let keeps = if scalar(&target) { PasteKeeps::Bounds } else { PasteKeeps::Colors };
    pasted_function_shape(copied, &target)
        .map(|editor| (editor.into_function(), keeps))
        .ok_or("The copied function's graph doesn't fit this row")
}

/// Paste onto a row that has a function: rewrite it, and its input, range
/// and time period, where they differ.
fn paste_onto_function(copied: &CopiedFunction, target: &FunctionView) -> Result<(DeferredOps, PasteKeeps), &'static str> {
    let paths = target.edit.as_ref().ok_or("This function is read-only")?;
    let (function, keeps) = function_for_row(&copied.function, &target.function, target.color_types)?;
    let mut view = target.clone();
    view.function = function;
    view.input_name.clone_from(&copied.input_name);
    view.range_name.clone_from(&copied.range_name);
    view.time_period_in_seconds = copied.time_period;
    let batch = push_function_edit(paths, &FunctionSnapshot::from_view(target), &view);
    let ops = DeferredOps {
        pending: batch.edits,
        // A classic Halo 2 function's bytes are a block, written the way the
        // function popup writes them.
        h2_shader_param_ops: batch
            .data_ops
            .into_iter()
            .map(|op| H2ShaderParamOp::EditFunctionData { block_path: op.block_path, data: op.data })
            .collect(),
        ..DeferredOps::default()
    };
    Ok((ops, keeps))
}

/// Paste onto a row with no function yet: the row's own "add function"
/// action, starting from the copied function instead of the default one.
fn paste_into_new_function(
    copied: &CopiedFunction,
    create: &ShaderContextAction,
) -> Result<(ShaderContextAction, PasteKeeps), &'static str> {
    const UNREADABLE: &str = "This row's starting function couldn't be read";
    // A row's starting function is read in its own game's format: Halo 2's
    // is the classic byte block, which the Halo 3+ parse refuses.
    let adapt_parsed = |default: Option<TagFunction>| {
        let default = default.ok_or(UNREADABLE)?;
        function_for_row(&copied.function, &default, ColorTypeChoices::All)
    };
    let adapt = |default: &[u8]| adapt_parsed(TagFunction::parse(default).ok());
    match create {
        ShaderContextAction::AnimatedParameter(op) => {
            let (function, keeps) = adapt(&op.initial_function)?;
            let mut op = op.clone();
            op.initial_function = function.to_bytes();
            op.wrapper_fields = copied.wrapper_fields();
            Ok((ShaderContextAction::AnimatedParameter(op), keeps))
        }
        ShaderContextAction::ParameterOp(op) if op.animated_parameters.len() == 1 => {
            let (function, keeps) = adapt(&op.animated_parameters[0].initial_function)?;
            let mut op = op.clone();
            op.animated_parameters[0].initial_function = function.to_bytes();
            op.animated_parameters[0].wrapper_fields = copied.wrapper_fields();
            Ok((ShaderContextAction::ParameterOp(op), keeps))
        }
        ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
            parameters_block_path,
            parameter_name,
            parameter_type,
            animation_type,
            initial_function_data,
            ..
        }) => {
            let (function, keeps) = adapt_parsed(crate::app::editor::h2_tag_function(initial_function_data))?;
            Ok((
                ShaderContextAction::H2ParameterOp(H2ShaderParamOp::EnsureAnimationProperty {
                    parameters_block_path: parameters_block_path.clone(),
                    parameter_name: parameter_name.clone(),
                    parameter_type: *parameter_type,
                    animation_type: *animation_type,
                    initial_function_data: function.to_bytes(),
                    wrapper_fields: copied.wrapper_fields(),
                }),
                keeps,
            ))
        }
        _ => Err("This row can't take a pasted function"),
    }
}

/// What a shader row offers to copy and paste: built once per row, shared
/// by its right-click menu and its function button's.
pub(in crate::app) struct RowFunctionClipboard<'a> {
    /// The row's function, to copy. Read-only rows copy too.
    source: Option<&'a FunctionView>,
    /// Where a paste writes: the row's function, or its "add function" action.
    target: PasteTarget<'a>,
}

enum PasteTarget<'a> {
    /// The row takes no function, or can't be changed: no Paste.
    None,
    Function(&'a FunctionView),
    /// The row's way of creating a function, built into an action only when
    /// a paste is asked for.
    Create(ShaderFunctionCreate<'a>),
}

impl<'a> RowFunctionClipboard<'a> {
    /// `create` is how the row gains a function, when it has none yet;
    /// `restructurable` whether adding one is allowed.
    pub(in crate::app::editor::shader) fn for_row(
        row: &'a ShaderGridRow,
        create: Option<ShaderFunctionCreate<'a>>,
        editable: bool,
        restructurable: bool,
    ) -> Self {
        let source = row.function.as_ref().or(row.constant_function_view.as_ref());
        let target = match (source, create) {
            (Some(view), _) if editable && view.edit.is_some() => PasteTarget::Function(view),
            (None, Some(create)) if restructurable => PasteTarget::Create(create),
            _ => PasteTarget::None,
        };
        Self { source, target }
    }

    /// Whether the row has anything to offer.
    pub(in crate::app) fn has_items(&self) -> bool {
        self.source.is_some() || !matches!(self.target, PasteTarget::None)
    }

    /// The paste, as it stands with `copied` on the clipboard: the ops to
    /// queue and what stays, or why it can't.
    fn paste(&self, copied: Option<&CopiedFunction>) -> Result<(DeferredOps, PasteKeeps), &'static str> {
        let copied = copied.ok_or("Copy a function first")?;
        
        match self.target {
            PasteTarget::None => Err("This function is read-only"),
            PasteTarget::Function(view) => paste_onto_function(copied, view),
            PasteTarget::Create(create) => paste_into_new_function(copied, &create.action())
                .map(|(action, keeps)| (shader_context_action_ops(&action), keeps)),
        }
    }

    /// Copy Function and Paste Function, for a context menu.
    pub(in crate::app) fn menu(&self, ui: &mut Ui, edit: &mut FieldEditContext<'_>) {
        if let Some(source) = self.source
            && icon_text_button(ui, ButtonIcon::Copy, "Copy Function", true)
                .on_hover_text("Copy this function whole: its graph, colors or min and max, input, range and time period")
                .clicked()
        {
            ui.data_mut(|data| {
                data.insert_temp(function_clipboard_id(), CopiedFunction::of(source));
                // The graph's Paste Shape takes it too.
                data.insert_temp(function_shape_clipboard_id(), source.function.clone());
            });
            close_menu(ui);
        }
        if matches!(self.target, PasteTarget::None) {
            return;
        }
        let copied = ui.data(|data| data.get_temp::<CopiedFunction>(function_clipboard_id()));
        let shape = ui.data(|data| data.get_temp::<TagFunction>(function_shape_clipboard_id()));
        let paste = if copied_function_is_current(copied.as_ref(), shape.as_ref()) {
            self.paste(copied.as_ref())
        } else {
            Err("The last copy was a graph's shape: use Paste Shape, or Copy Function again")
        };
        let hover = match &paste {
            Err(reason) => *reason,
            Ok((_, PasteKeeps::Nothing)) => "Replace this row's function with the copied one, input, range and time period included",
            Ok((_, PasteKeeps::Colors)) => {
                "Paste the copied graph, input, range and time period. This row keeps its own colors: the copied function's output doesn't fit it"
            }
            Ok((_, PasteKeeps::Bounds)) => {
                "Paste the copied graph, input, range and time period. This row takes a single value, so it keeps its own min and max rather than the copied colors"
            }
        };
        let response = icon_text_button(ui, ButtonIcon::Paste, "Paste Function", paste.is_ok());
        if response.on_hover_text(hover).on_disabled_hover_text(hover).clicked()
            && let Ok((ops, _)) = paste
        {
            edit.push_ops(ops);
            close_menu(ui);
        }
    }
}

/// Whether the whole-function copy is still the latest copy. Copy Function
/// fills both clipboards, but the graph's Copy Shape fills only the shape one;
/// after a later Copy Shape of something else, Paste Function would paste an
/// older function than Paste Shape, from two clipboards that had drifted
/// apart. The last copy wins: the function copy counts only while the shape
/// clipboard still holds its graph.
fn copied_function_is_current(copied: Option<&CopiedFunction>, shape: Option<&TagFunction>) -> bool {
    match (copied, shape) {
        (Some(copied), Some(shape)) => copied.function.to_bytes() == shape.to_bytes(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar(value: f32) -> TagFunction {
        TagFunction::parse(&constant_function_data(value)).unwrap()
    }

    /// A later Copy Shape of another graph makes the whole-function copy stale:
    /// Paste Function then refuses rather than pasting an older function than
    /// Paste Shape would.
    #[test]
    fn a_later_shape_copy_retires_the_function_copy() {
        let view_of = |function: TagFunction| CopiedFunction {
            function,
            input_name: String::new(),
            range_name: String::new(),
            time_period: 0.0,
        };
        let copied = view_of(scalar(1.0));
        assert!(copied_function_is_current(Some(&copied), Some(&scalar(1.0))), "Copy Function fills both");
        assert!(!copied_function_is_current(Some(&copied), Some(&scalar(2.0))), "a later Copy Shape left it current");
        assert!(copied_function_is_current(Some(&copied), None));
    }

    fn color(r: f32, g: f32, b: f32) -> TagFunction {
        TagFunction::parse(&constant_color_function_data(r, g, b, 1.0)).unwrap()
    }

    fn view(function: TagFunction, edit: Option<FunctionEditPaths>) -> FunctionView {
        let mut view = FunctionView::from_function(function);
        view.edit = edit;
        view
    }

    #[test]
    fn a_function_comes_across_whole_between_rows_of_the_same_kind() {
        let mut copied = TagFunctionEditor::from_function(scalar(0.25));
        copied.set_master_type(EngineMasterType::Periodic).unwrap();
        copied.set_clamp_range(2.0, 7.0).unwrap();
        let copied = copied.into_function();
        let (pasted, keeps) = function_for_row(&copied, &scalar(1.0), ColorTypeChoices::All).unwrap();
        assert_eq!(keeps, PasteKeeps::Nothing);
        assert_eq!(pasted.to_bytes(), copied.to_bytes(), "min and max come with it");

        let red = color(1.0, 0.0, 0.0);
        let (pasted, keeps) = function_for_row(&red, &color(0.0, 0.0, 1.0), ColorTypeChoices::All).unwrap();
        assert_eq!(keeps, PasteKeeps::Nothing);
        assert_eq!(pasted.to_bytes(), red.to_bytes(), "colors come with it");
    }

    #[test]
    fn a_function_of_another_kind_brings_only_its_shape() {
        let (pasted, keeps) = function_for_row(&color(1.0, 0.0, 0.0), &scalar(1.0), ColorTypeChoices::All).unwrap();
        assert_eq!(keeps, PasteKeeps::Bounds);
        assert!(TagFunctionEditor::from_function(pasted).clamp_range().is_some(), "still a single value");

        let blue = color(0.0, 0.0, 1.0);
        let (pasted, keeps) = function_for_row(&scalar(0.5), &blue, ColorTypeChoices::All).unwrap();
        assert_eq!(keeps, PasteKeeps::Colors);
        let pasted = TagFunctionEditor::from_function(pasted);
        assert_eq!(pasted.get_color(0), TagFunctionEditor::from_function(blue).get_color(0));
    }

    #[test]
    fn pasting_onto_a_function_rewrites_it_and_what_sits_beside_it() {
        let paths = animated_param_paths("render_method", 3, 0);
        let target = view(scalar(1.0), Some(paths.clone()));
        let mut copied_view = view(scalar(0.25), None);
        copied_view.input_name = "time".to_owned();
        copied_view.range_name = "flicker".to_owned();
        copied_view.time_period_in_seconds = 2.5;
        let copied = CopiedFunction::of(&copied_view);

        let (ops, keeps) = paste_onto_function(&copied, &target).unwrap();
        assert_eq!(keeps, PasteKeeps::Nothing);
        let written = |path: &str| ops.pending.iter().find(|edit| edit.path == path).map(|edit| edit.input.as_str());
        assert_eq!(written(paths.data.data_field_path().unwrap()), Some(encode_hex(&scalar(0.25).to_bytes()).as_str()));
        assert_eq!(written(&paths.input_name), Some("time"));
        assert_eq!(written(&paths.range_name), Some("flicker"));
        assert_eq!(written(&paths.time_period), Some("2.5"));
        assert!(
            !ops.pending.iter().any(|edit| edit.path.ends_with("/type")),
            "the row keeps its output"
        );

        assert_eq!(paste_onto_function(&copied, &view(scalar(1.0), None)).err(), Some("This function is read-only"), "no write paths");
    }

    #[test]
    fn pasting_onto_a_row_without_a_function_creates_it_from_the_copy() {
        let mut copied_view = view(scalar(0.25), None);
        copied_view.input_name = "time".to_owned();
        let copied = CopiedFunction::of(&copied_view);
        let create = ShaderContextAction::AnimatedParameter(ShaderOp {
            animated_block_path: "render_method/parameters[0]/animated parameters".to_owned(),
            output: FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Color),
            initial_function: constant_function_data(1.0),
            wrapper_fields: Vec::new(),
        });
        let (action, keeps) = paste_into_new_function(&copied, &create).unwrap();
        assert_eq!(keeps, PasteKeeps::Nothing);
        let ShaderContextAction::AnimatedParameter(op) = action else { panic!("an animated parameter") };
        assert_eq!(op.initial_function, scalar(0.25).to_bytes());
        assert_eq!(op.output, FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Color), "the row's own output");
        let fields: Vec<_> = op.wrapper_fields.iter().map(|field| (field.field.as_str(), field.input.as_str())).collect();
        assert_eq!(fields, [("input name", "time")], "empty range and period are left out");
    }

    /// A greyed-out Paste Function names the real reason, not always the
    /// Halo 2 / Halo 3+ format difference.
    #[test]
    fn a_refused_paste_says_why() {
        let copied = CopiedFunction::of(&view(scalar(0.25), None));
        let unsupported = ShaderContextAction::FieldEdits(Vec::new());
        assert_eq!(paste_into_new_function(&copied, &unsupported).err(), Some("This row can't take a pasted function"));
        let unreadable = ShaderContextAction::AnimatedParameter(ShaderOp {
            animated_block_path: "render_method/parameters[0]/animated parameters".to_owned(),
            output: FunctionOutput::RenderMethod(RenderMethodAnimatedParameterType::Color),
            // Not a function: two bytes no format reads.
            initial_function: vec![0xAB, 0xCD],
            wrapper_fields: Vec::new(),
        });
        assert_eq!(paste_into_new_function(&copied, &unreadable).err(), Some("This row's starting function couldn't be read"));
    }

    /// Rows that take no function (a bitmap, a bool) offer no paste, and a
    /// read-only row offers only copy.
    #[test]
    fn only_rows_that_take_a_function_offer_paste() {
        let row = |function: Option<FunctionView>| ShaderGridRow {
            label: "row".to_owned(),
            default_cell: None,
            value_cell: ShaderGridCell { text: String::new(), color: None, value: None },
            parameter_type: None,
            is_overridden: true,
            function,
            edit: None,
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        };
        let plain = row(None);
        let clipboard = RowFunctionClipboard::for_row(&plain, None, true, true);
        assert!(!clipboard.has_items());

        let with_function = row(Some(view(scalar(1.0), Some(animated_param_paths("render_method", 0, 0)))));
        let clipboard = RowFunctionClipboard::for_row(&with_function, None, false, false);
        assert!(clipboard.has_items(), "a read-only function can still be copied");
        assert!(matches!(clipboard.target, PasteTarget::None));
        assert!(RowFunctionClipboard::for_row(&with_function, None, true, true).paste(None).is_err());
    }
}
