//! Shader editor models, engine-specific parameter mapping, and grid widgets.

use super::*;
use blam_tags::render_method::Halo2ShaderParameterType;

mod h2;
pub(in crate::app) use h2::*;
mod classic_rows;
use classic_rows::*;
mod render_method;
pub(in crate::app) use render_method::*;
mod rows;
pub(in crate::app) use rows::*;
mod editing;
pub(in crate::app) use editing::*;
mod material_tag;
pub(in crate::app) use material_tag::{build_embedded_material_editor_model, build_material_tag_editor_model};
mod widgets;
pub(in crate::app) use widgets::*;
mod function_clipboard;
pub(in crate::app) use function_clipboard::RowFunctionClipboard;
mod template;
pub(in crate::app) use template::*;
mod embedded;
mod find;
pub(in crate::app) use find::*;
pub(in crate::app) use embedded::*;

#[derive(Clone)]
/// Display-ready shader cell.
pub(in crate::app) struct ShaderGridCell {
    text: String,
    color: Option<MaterialColorPopup>,
    /// The exact stored number a scalar cell shows rounded in `text`; `None`
    /// where the builder had no single number to keep.
    value: Option<f32>,
}

impl ShaderGridCell {
    /// The number a scalar cell holds: the stored value its builder kept, else
    /// the number read back from its text (`"label: 0.5"` or `"0.5"`).
    fn number(&self) -> Option<f32> {
        self.value.or_else(|| self.text.rsplit(": ").next()?.trim().parse::<f32>().ok())
    }
}

/// What a row holds, as its hover names it, and whether that is a tag
/// reference (drawn on the reference fill).
#[derive(Clone)]
pub(in crate::app) struct RowType {
    name: std::borrow::Cow<'static, str>,
    reference: bool,
}

impl RowType {
    pub(in crate::app) fn new(name: impl Into<std::borrow::Cow<'static, str>>, reference: bool) -> Self {
        Self { name: name.into(), reference }
    }

    /// A row that holds no reference.
    pub(in crate::app) fn plain(name: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        Self::new(name, false)
    }

    /// A row that holds a tag reference.
    pub(in crate::app) fn reference(name: &'static str) -> Self {
        Self::new(name, true)
    }

    pub(in crate::app) fn name(&self) -> &str {
        &self.name
    }

    pub(in crate::app) fn is_reference(&self) -> bool {
        self.reference
    }
}

/// One logical shader parameter row with inherited/default and current values.
/// Creation and edit targets are mutually contextual: absent backing data uses a
/// create operation, while explicit backing data uses `edit` and can be reset.
pub(in crate::app) struct ShaderGridRow {
    label: String,
    default_cell: Option<ShaderGridCell>,
    value_cell: ShaderGridCell,
    parameter_type: Option<RowType>,
    /// True when this row is backed by an explicit shader parameter/template
    /// instance. False means the visible value is inherited from the
    /// render-method option or H2 shader-template default.
    is_overridden: bool,
    function: Option<FunctionView>,
    /// When present, the value cell is rendered as an editable widget that
    /// writes back to this tag field path (instead of a read-only label).
    edit: Option<ShaderRowEdit>,
    /// Actions shared by the row's options button and right-click menu for
    /// adding optional parameters. Only shown when the tag is editable.
    context_menu: Option<ShaderContextMenu>,
    /// When the row represents a function-backed channel but no animated
    /// parameter exists yet, show an "f()+" button that pushes this
    /// `ShaderOp` to create a constant animated parameter.
    create_anim_op: Option<ShaderContextAction>,
    /// When the row's animated parameter is a *constant* function (displayed
    /// as an editable scalar), this holds the full `FunctionView` (with edit
    /// paths) so the user can open the graph editor via an "f()" button and
    /// optionally switch to curve mode without losing the existing parameter.
    constant_function_view: Option<FunctionView>,
    /// The row's place in Reach's shader templates; `None` where none is
    /// involved.
    template: Option<RowTemplate>,
    /// For a row that edits one field of an element that holds more (a
    /// material bitmap override's transform), the edit its Clear writes in
    /// place: the shader's declared value, never a delete of the element.
    field_reset: Option<PendingFieldEdit>,
    /// The row's range control, worked out the first time the row is drawn
    /// and kept while the model is (a create row's starts by parsing its
    /// default function). Rows are not changed once drawn.
    range_control: std::sync::OnceLock<Option<ShaderRangeControl>>,
    /// The part of its parameter the row shows, as a template locks it, set
    /// by the builder that knows it; `None` for the parameter's own row and
    /// for rows no lock covers.
    part: Option<blam_tags::render_method::LockedPart>,
}

impl ShaderGridRow {
    /// The row's range control ([`shader_range_control`]), computed once.
    fn range_control(&self) -> Option<&ShaderRangeControl> {
        self.range_control.get_or_init(|| shader_range_control(self)).as_ref()
    }
}

/// What a shader's template does to one row, or a template's own lock on it.
#[derive(Clone, Default)]
pub(in crate::app) struct RowTemplate {
    /// The shader's template has a value here (Foundation's green "T").
    supplies: bool,
    /// The shader's template locks this row (Foundation's red "T"): it draws
    /// read-only.
    locked: bool,
    /// On a template: its lock on this row, and the edit that flips it.
    lock_toggle: Option<LockToggle>,
    /// Under a lock: the edit that removes the shader's own value, so the
    /// template's applies again.
    revert: Option<BlockOp>,
}

/// A template's lock on a row, as its author toggles it.
#[derive(Clone)]
pub(in crate::app) struct LockToggle {
    locked: bool,
    toggle: ShaderContextAction,
}

/// Items shown in the options and right-click menus on a shader grid row.
pub(in crate::app) struct ShaderContextMenu {
    items: Vec<ShaderContextItem>,
}

/// One action available in a `ShaderContextMenu`.
pub(in crate::app) struct ShaderContextItem {
    label: String,
    action: ShaderContextAction,
    /// Present when enabled; disabling either clears a flag or removes backing.
    disable: Option<ShaderContextAction>,
    confirm_disable: bool,
}

#[derive(Clone)]
/// Deferred action selected from a shader row context menu.
/// Actions are applied after drawing so no tag block is mutated while borrowed.
pub(in crate::app) enum ShaderContextAction {
    AnimatedParameter(ShaderOp),
    FieldEdits(Vec<PendingFieldEdit>),
    BlockOps(Vec<BlockOp>),
    ParameterOp(ShaderParamOp),
    H2ParameterOp(H2ShaderParamOp),
}

/// Editable backing for a shader grid row's value cell.
/// Paths identify either an existing field or the parent needed to materialize a
/// missing parameter, as described by the corresponding edit kind.
#[derive(Clone)]
pub(in crate::app) struct ShaderRowEdit {
    /// Full tag field path; a `/` inside a field name is spelled `\` (its
    /// clean name), as `shader_param_field_path` builds it. `None` for a row
    /// whose field doesn't exist yet: its kind carries what creates it.
    path: Option<String>,
    /// Clean current value used to seed/sync the in-place editor.
    current: String,
    kind: ShaderRowEditKind,
}

impl ShaderRowEdit {
    /// The key of the row's draft text: its field path, or, for a row with
    /// no field yet, its label (so two such rows never share a draft).
    pub(in crate::app) fn draft_key(&self, tag_key: &str, label: &str) -> String {
        match &self.path {
            Some(path) => format!("{tag_key}|{path}"),
            None => format!("{tag_key}|new:{label}"),
        }
    }
}

#[derive(Clone)]
/// Widget and commit semantics for a shader row.
/// Variants encode storage differences that look similar in the UI but require
/// distinct byte/block edits, especially classic H2 function-backed values.
pub(in crate::app) enum ShaderRowEditKind {
    /// Real number text box.
    Scalar,
    /// Integer text box (also used for bool as 0/1).
    Int,
    /// String-id text box (renders identically to Scalar; parsing is type-driven).
    StringId,
    /// Free text box for a field the field parser reads whole: a vector's
    /// components, a reference that isn't a bitmap, or `NONE`. Drawn as
    /// `StringId` is; only a string id gets the material-name reset.
    Text,
    /// Bitmap tag reference (text + browse + Clear).
    BitmapRef {
        group_tag: u32,
        create: Option<ShaderParamCreateTarget>,
    },
    ShaderTemplateRef,
    /// A structural tag reference — a shader's `definition`
    /// (render_method_definition) or `shader template`
    /// (render_method_template). Foundation exposes both for editing under
    /// expert mode and reconciles nothing afterwards, so this commits as a
    /// plain reference write and leaves the existing parameters alone.
    StructuralRef {
        group_tag: u32,
        extension: &'static str,
    },
    /// Boolean checkbox backed by an existing field or a new shader parameter.
    Bool {
        create: Option<ShaderParamCreateTarget>,
    },
    /// Index-valued dropdown over the given option labels.
    /// Shared, so the sampler rows of every bitmap hold one list.
    Enum(Arc<[String]>),
    /// Bitmask rendered as labelled checkboxes.
    Flags(Vec<String>),
    /// Animated parameter that is currently a constant function: shows as an
    /// editable float text box. The `ShaderRowEdit.path` is the `function/data`
    /// hex path; `current` is the scalar value as a string. On commit a new
    /// 32-byte Constant function blob is written. Clear restores its default
    /// in place, preserving the animated parameter element.
    FunctionScalar {
        block_path: String,
        block_index: usize,
    },
    /// Animated parameter that is a constant 1-color function: shown as a
    /// clickable color swatch that opens an editable color popup. The path is
    /// `function/data`; current is `"r,g,b,a"` floats. On OK a new 32-byte
    /// Constant 1-color blob is written.
    FunctionColor {
        block_path: String,
        block_index: usize,
    },
    /// Plain shader parameter color field (`parameters[n]/color`): shown as a
    /// swatch and written directly instead of creating an animated parameter.
    ColorField {
        argb: bool,
    },
    /// No Color animated parameter exists yet. The swatch opens the color
    /// popup and OK creates one initialized to the selected constant color.
    CreateFunctionColor {
        target: ShaderFunctionCreateTarget,
    },
    /// No animated scalar function exists yet. Editing the numeric value creates
    /// one initialized to the entered constant.
    CreateFunctionScalar {
        target: ShaderFunctionCreateTarget,
    },
    H2FunctionScalar {
        block_path: String,
        legacy_data: Option<Vec<u8>>,
    },
    H2CreateFunctionScalar {
        create_op: H2ShaderParamOp,
    },
    H2FunctionColor {
        block_path: String,
        legacy_data: Option<Vec<u8>>,
    },
    H2CreateFunctionColor {
        create_op: H2ShaderParamOp,
    },
    /// No parameter instance exists yet. On commit a new `parameters[]`
    /// element is created via `ShaderParamOp`.
    CreateScalarParam {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type: ShaderParameterKind,
        /// The value field the new element's number goes in: `real` for a
        /// render method's, `real` or `int/bool` for a Halo 4 material's.
        field: &'static str,
        /// Other fields the new element starts with, copied from the shader
        /// default so creating it changes nothing else the game reads (a
        /// material real's `vector`, which fills its later registers).
        seed: Vec<ShaderParamInitialField>,
    },
    /// No backing exists yet: Override Default makes it with this edit,
    /// which carries its initial value (a template's sampler field).
    CreateFromAction(ShaderContextAction),
    H2CreateTemplateValue {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type: Halo2ShaderParameterType,
        field: String,
    },
    H2CreateTemplateColor {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type: Halo2ShaderParameterType,
        field: String,
    },
}

#[derive(Clone)]
/// Location and schema defaults required to create a missing parameter element.
pub(in crate::app) struct ShaderParamCreateTarget {
    parameters_block_path: String,
    parameter_name: String,
    parameter_type: ShaderParameterKind,
    field: &'static str,
    /// Other fields the new element starts with, ahead of `field`.
    seed: Vec<ShaderParamInitialField>,
}

#[derive(Clone)]
/// Creation target for a constant function, distinguishing an existing parent
/// parameter from one that must be created with its animated child atomically.
pub(in crate::app) enum ShaderFunctionCreateTarget {
    ExistingParameter {
        animated_block_path: String,
        output: FunctionOutput,
    },
    NewParameter {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type: ShaderParameterKind,
        output: FunctionOutput,
        /// Other fields the new element starts with, copied from the shader
        /// default: a material colour's `color`, whose alpha the bake reads
        /// where the colour function carries none.
        seed: Vec<ShaderParamInitialField>,
    },
}

/// Complete immutable shader view model prepared before rendering.
/// Current values may be inherited; consumers must honor each row's
/// `is_overridden` flag rather than inferring ownership from displayed text.
pub(in crate::app) struct ShaderEditorModel {
    /// True only for the 7 material-bearing shader types (shader/terrain/
    /// custom/halogram/foliage/skin/cortana); gates the MATERIAL section.
    has_material_row: bool,
    /// The shader's global material types (the root's `material name`
    /// fields), one row each.
    materials: Vec<ShaderMaterialName>,
    definition_path: String,
    /// Absolute tag field paths for the two structural references. Foundation
    /// exposes both for editing under expert mode — its expert gate is a
    /// blanket field-panel switch, and it carries no shader-aware code that
    /// could reconcile parameters afterwards, so re-pointing one leaves the
    /// existing parameters describing the old definition. Empty when the field
    /// could not be located.
    definition_edit_path: String,
    shader_template_path: Option<String>,
    shader_template_edit_path: String,
    /// Reach's TEMPLATE rows (`is template`, `reference`); empty in games
    /// without them.
    template_rows: Vec<ShaderGridRow>,
    /// Why tool ignores the shader's `reference`, when it does.
    template_note: Option<&'static str>,
    categories: Vec<ShaderEditorCategory>,
    unused_parameters: Vec<UnusedShaderParameter>,
    top_rows: Vec<ShaderGridRow>,
    sections: Vec<ShaderEditorSection>,
    atmosphere_flags: ShaderFlagsRow,
    custom_fog_setting_index: ShaderGridRow,
    sort_layer: ShaderGridRow,
    /// Whether a template marks any of the shader's rows, so the Simplified
    /// grid keeps a strip for the mark. Worked out once when the model is
    /// built (the model is remembered per revision), not every frame.
    has_template_marks: bool,
    /// The fixed rows above and between the sections, built with the model.
    header: ShaderHeaderRows,
}

/// [`ShaderEditorModel`]'s fixed rows (see `shader_header_rows`).
#[derive(Default)]
pub(in crate::app) struct ShaderHeaderRows {
    materials: Vec<ShaderGridRow>,
    /// The `definition` row, without (index 0) and with (1) its expert-mode edit.
    definition: [Option<ShaderGridRow>; 2],
    /// The `shader template` row, likewise.
    template: [Option<ShaderGridRow>; 2],
    /// Each section's "selected option" row, by section index.
    option_rows: Vec<Option<ShaderGridRow>>,
}

/// The 7 shader types that carry a `global material type` row (the first 8
/// interface ctors in Guerilla, minus the base). The 6 effect-style shaders
/// (particle/contrail/light_volume/beam/decal/water) have no material row.
pub(in crate::app) fn shader_type_has_material_row(group_tag: u32) -> bool {
    matches!(
        &group_tag.to_be_bytes(),
        b"rmsh" | b"rmtr" | b"rmcs" | b"rmhg" | b"rmfl" | b"rmsk" | b"rmct"
    )
}

impl ShaderEditorModel {
    /// The finished model with [`Self::has_template_marks`] and its fixed
    /// header rows filled in.
    fn with_template_marks(mut self) -> Self {
        self.has_template_marks = self.any_template_marks();
        self.header = widgets::shader_header_rows(&self);
        self
    }

    /// Whether a template marks any of the shader's rows.
    fn any_template_marks(&self) -> bool {
        let marks = |template: Option<&RowTemplate>| {
            template.is_some_and(|mark| mark.lock_toggle.is_none() && (mark.supplies || mark.locked))
        };
        (self.has_material_row && self.materials.iter().any(|material| material.inherited.is_some()))
            || self.categories.iter().any(|category| marks(category.template.as_ref()))
            || self
                .top_rows
                .iter()
                .chain(&self.template_rows)
                .chain(self.sections.iter().flat_map(|section| &section.rows))
                .chain(self.unused_parameters.iter().flat_map(|unused| &unused.rows))
                .any(|row| marks(row.template.as_ref()))
    }
}

pub(in crate::app) struct ShaderEditorCategory {
    index: usize,
    name: String,
    options: Vec<String>,
    /// The shader's own option; -1 leaves it unset.
    selected: i16,
    /// The option an unset category builds with: its template's, or the
    /// first.
    default_option: usize,
    /// Whether the game reads -1 as unset (Reach, Halo 4 and H2A, which have
    /// shader templates), so the row offers Override Default and Clear.
    can_unset: bool,
    /// The shader's `options[index]/short`, when the block has that slot.
    edit_path: Option<String>,
    /// The `options` block, when it is shorter than this category's index
    /// and a pick should grow it. The tools resize `options` to the
    /// definition's category count, so a short block is legal: Halo 3's and
    /// ODST's zero-fill it and clamp any out-of-range option to 0
    /// (`c_render_method::postprocess`, 0x140C53290 / 0x140CCA8F0), and
    /// Reach's fills the new slots with -1, unset (ManagedBlam 0x1807F1480).
    grow_path: Option<String>,
    template: Option<RowTemplate>,
}

impl ShaderEditorCategory {
    /// Whether the shader can store an option for this category: it has
    /// the slot, or a pick grows `options` to it.
    fn has_slot(&self) -> bool {
        self.edit_path.is_some() || self.grow_path.is_some()
    }

    /// Queue setting this category's option to `input`: a field edit when
    /// the slot exists, otherwise one block op that appends slots up to this
    /// one and sets it, so the grow and the pick are a single undo step. The
    /// slots between are unset (-1) where the game reads -1 as unset, and
    /// option 0 elsewhere.
    fn queue_option(&self, edit: &mut FieldEditContext<'_>, input: String) {
        if let Some(path) = &self.edit_path {
            edit.ops.pending.push(PendingFieldEdit { path: path.clone(), input });
        } else if let Some(path) = &self.grow_path {
            edit.ops.block_ops.push(BlockOp {
                path: path.clone(),
                kind: BlockOpKind::GrowAndSet {
                    len: self.index + 1,
                    index: self.index,
                    field: "short".to_owned(),
                    input,
                    fill: self.can_unset.then(|| "-1".to_owned()),
                },
            });
        }
    }

    /// The option the category builds with.
    fn selected_option(&self) -> usize {
        match self.selected {
            -1 => self.default_option,
            selected => usize::try_from(selected).ok().filter(|&at| at < self.options.len()).unwrap_or(0),
        }
    }
}

pub(in crate::app) struct ShaderEditorSection {
    title: String,
    option_name: String,
    rows: Vec<ShaderGridRow>,
    /// The labels of rows shown only in expert mode: fields whose schema
    /// name is marked hidden (`!`), as the field panel hides them.
    expert_only: Vec<String>,
}

pub(in crate::app) struct UnusedShaderParameter {
    name: String,
    category: Option<String>,
    rows: Vec<ShaderGridRow>,
    delete: BlockOp,
}

fn mark_unused_shader_rows(rows: &mut [ShaderGridRow]) {
    for row in rows {
        row.default_cell = Some(ShaderGridCell { text: "Unused".to_owned(), color: None, value: None });
        row.is_overridden = true;
    }
}

pub(in crate::app) struct ShaderFlagsRow {
    label: String,
    path: String,
    /// The field's path as the field tree and Find address it (see
    /// [`render_method_find_path`]); empty for none.
    find_path: String,
    raw: u64,
    options: Vec<ShaderFlagOption>,
}

pub(in crate::app) struct ShaderFlagOption {
    bit: u32,
    label: String,
}

pub(in crate::app) fn build_shader_editor_model(
    tag: &TagFile,
    group_tag: u32,
    source: Option<&TagSource>,
    caches: &mut RenderMethodCaches,
    open_tags: Option<&dyn OpenTags>,
) -> Option<ShaderEditorModel> {
    let render_method = RenderMethod::from_tag(tag).ok()?;
    let edit_prefix = render_method_edit_prefix(tag);
    build_render_method_grid(tag, render_method, &edit_prefix, group_tag, false, source, caches, open_tags)
}

/// The shader grid of a render method a tag embeds at `struct_path` (a Halo 3 to Reach
/// particle's, beam's, contrail's, light volume's or decal system's `actual shader?`), as
/// a shader tag of `shader_group` (`rmp `, `rmb `...) would draw it. Its rows edit the
/// struct in place.
pub(in crate::app) fn build_embedded_shader_editor_model(
    tag: &TagFile,
    struct_path: &str,
    shader_group: u32,
    source: Option<&TagSource>,
    caches: &mut RenderMethodCaches,
    open_tags: Option<&dyn OpenTags>,
) -> Option<ShaderEditorModel> {
    let embedded = tag.root().field_path(struct_path)?.as_struct()?;
    let mut render_method = RenderMethod::from_struct(&embedded).ok()?;
    render_method.group_tag = shader_group;
    render_method.class =
        blam_tags::render_method::RenderMethodClass::from_group_tag_or_other(shader_group.to_be_bytes());
    build_render_method_grid(tag, render_method, struct_path, shader_group, true, source, caches, open_tags)
}

/// The grid of the render method at `edit_prefix` in `tag`: a shader tag's own, or one
/// the tag `embedded` (which has no material names of its own).
#[allow(clippy::too_many_arguments)]
fn build_render_method_grid(
    tag: &TagFile,
    render_method: RenderMethod,
    edit_prefix: &str,
    group_tag: u32,
    embedded: bool,
    source: Option<&TagSource>,
    caches: &mut RenderMethodCaches,
    open_tags: Option<&dyn OpenTags>,
) -> Option<ShaderEditorModel> {
    let RenderMethodCaches { rmdf: rmdf_cache, rmop: rmop_cache, templates, .. } = caches;
    let source = source?;
    // No `catch_unwind` here, and that is worth keeping straight: this used to be
    // guarded because a recompiled shader's animated-parameter type names made
    // blam-tags' enum resolver panic mid-frame. The resolver reports an unresolved
    // value now (`TagStruct::enum_value` gives `EnumRead::Unknown`), so a tag that names an
    // option this build does not map reads with that field defaulted instead of
    // taking the pane down. `ok()` is only for a genuine parse error.
    if render_method.definition_path.is_empty() {
        return None;
    }
    let definition =
        cached_render_method_definition(source, &render_method.definition_path, rmdf_cache)?;
    // Reach's template fields; Halo 3 and ODST have none.
    let has_template_fields =
        tag.root().field_path(&append_field_path(edit_prefix, "is template")).is_some();
    let link = if has_template_fields {
        template_link(&render_method, source, templates, open_tags)
    } else {
        TemplateLink::None
    };
    let template = link.template();
    let template_method = template.map(|template| template.method());
    let authoring_locks = has_template_fields
        && render_method.is_template
        && tag.root().field_path(&append_field_path(edit_prefix, "locked options")).is_some();

    let mut active_names = std::collections::HashSet::new();
    let mut options_loaded = true;
    if !definition.global_options_path.is_empty() {
        if let Some(option) = cached_render_method_option(source, &definition.global_options_path, rmop_cache) {
            active_names.extend(option.parameters.iter().map(|parameter| parameter.parameter_name.clone()));
        } else {
            options_loaded = false;
        }
    }
    let mut categories = Vec::new();
    let mut sections = Vec::new();
    for (index, category) in definition.categories.iter().enumerate() {
        let option_names = category
            .options
            .iter()
            .map(|option| option.option_name.clone())
            .collect::<Vec<_>>();
        let option_count = category.options.len();
        // Every generation's tool builds an unset (-1) or out-of-range option
        // as the first one unless a template supplies it: Halo 3's and ODST's
        // `c_render_method::postprocess` (0x140C53290, 0x140CCA8F0) reset it
        // to 0, and Reach's onward take the template's first. Only the games
        // with templates show -1 as unset, since only there it means more
        // than the first option.
        let selected = render_method.options.get(index).copied().unwrap_or(-1);
        let selected_index = render_method.resolved_option(index, option_count, template_method);
        let default_option = RenderMethod::inherited_option(index, option_count, template_method);
        let selected_option = category.options.get(selected_index);
        let category_template = if authoring_locks {
            category_lock_toggle(&render_method, index, edit_prefix)
                .map(|toggle| RowTemplate { lock_toggle: Some(toggle), ..RowTemplate::default() })
        } else {
            template_method.map(|template| RowTemplate {
                supplies: template.options.get(index).is_some_and(|option| *option != -1),
                locked: template.option_locked(index),
                ..RowTemplate::default()
            })
        };
        categories.push(ShaderEditorCategory {
            index,
            name: category.category_name.clone(),
            options: option_names,
            selected,
            default_option,
            can_unset: has_template_fields,
            edit_path: (index < render_method.options.len())
                .then(|| append_field_path(edit_prefix, &format!("options[{index}]/short"))),
            grow_path: (index >= render_method.options.len())
                .then(|| append_field_path(edit_prefix, "options"))
                .filter(|path| tag.root().field_path(path).is_some_and(|field| field.as_block().is_some())),
            template: category_template,
        });

        let Some(selected_option) = selected_option else {
            options_loaded = false;
            continue;
        };
        if selected_option.option_path.is_empty() {
            continue;
        }
        let Some(option) =
            cached_render_method_option(source, &selected_option.option_path, rmop_cache)
        else {
            options_loaded = false;
            continue;
        };
        active_names.extend(option.parameters.iter().map(|parameter| parameter.parameter_name.clone()));
        let row_template = match template {
            Some(template) => RowTemplateContext::Child { template, category: index },
            None if authoring_locks => RowTemplateContext::Template { category: index },
            None => RowTemplateContext::None,
        };
        let rows = shader_rows_from_option(tag, &render_method, &option, edit_prefix, row_template);
        if rows.is_empty() {
            continue;
        }
        sections.push(ShaderEditorSection {
            title: category.category_name.to_ascii_uppercase(),
            option_name: selected_option.option_name.clone(),
            rows,
            expert_only: Vec::new(),
        });
    }

    let mut materials = if embedded { Vec::new() } else { read_shader_material_names(tag) };
    // Reach's `shader` postprocess hands an unset `material name` the
    // template's (0x141186740; Halo 4's and H2A's do the same).
    if render_method.class == blam_tags::render_method::RenderMethodClass::Shader
        && let Some(template) = template
        && let Some(own) = materials.iter_mut().find(|material| material.label == "material name")
        && let Some(inherited) = read_shader_material_names(template.tag())
            .into_iter()
            .find(|material| material.label == "material name" && material.set)
    {
        own.inherited = Some(inherited.value);
    }
    // Empty when the field is not there, so the row stays read-only rather than
    // offering an edit that would fail to commit. `render_method_existing_field_path`
    // falls back to its first candidate whether or not it exists, which is the
    // wrong shape here.
    let resolve_edit_path = |candidates: &[String]| -> String {
        candidates
            .iter()
            .find(|path| tag.root().field_path(path).is_some())
            .cloned()
            .unwrap_or_default()
    };
    let definition_edit_path = resolve_edit_path(&[
        append_field_path(edit_prefix, "definition"),
        append_field_path(edit_prefix, "definition*"),
    ]);
    // The template reference hangs off the postprocess block, not the
    // render_method root — `RenderMethod` reads it from `postprocess[0]`.
    let shader_template_edit_path = resolve_edit_path(&[
        append_field_path(edit_prefix, "postprocess[0]/shader template"),
        append_field_path(edit_prefix, "shader template"),
    ]);
    let shader_flags_path =
        render_method_existing_field_path(tag, edit_prefix, &["shader flags", "shader flags*"]);
    let custom_fog_path =
        render_method_existing_field_path(tag, edit_prefix, &["Custom fog setting index"]);
    let sort_layer_path =
        render_method_existing_field_path(tag, edit_prefix, &["sort layer", "sort layer*"]);
    let (flags_raw, flags_options) = render_method_flags_schema(tag, &shader_flags_path)
        .unwrap_or_else(|| (render_method_flags_mask(&render_method), Vec::new()));
    let atmosphere_flags = ShaderFlagsRow {
        label: "Flags".to_owned(),
        find_path: render_method_find_path(tag, &shader_flags_path),
        path: shader_flags_path,
        raw: flags_raw,
        options: flags_options,
    };
    let custom_fog_setting_index = shader_int_value_row(
        "Custom Setting Index".to_owned(),
        "0".to_owned(),
        render_method.custom_fog_setting_index.to_string(),
        custom_fog_path,
    );
    // The sort layer's options are the field's own, so a game's list is the
    // one shown, and its stored value is shown as it is.
    let (sort_layer_index, sort_layer_options) = render_method_sort_layer_schema(tag, &sort_layer_path)
        .unwrap_or_else(|| {
            let options: Vec<String> =
                ["invalid", "pre-pass", "normal", "post-pass"].into_iter().map(str::to_owned).collect();
            (option_index_for_name(&options, render_method.sort_layer.name()), options)
        });
    let sort_layer = shader_enum_value_row(
        "Sort layer".to_owned(),
        "normal".to_owned(),
        sort_layer_index as i64,
        sort_layer_options.into(),
        sort_layer_path,
    );

    let mut template_rows = Vec::new();
    if has_template_fields {
        template_rows.push(ShaderGridRow {
            label: "is template".to_owned(),
            default_cell: None,
            value_cell: shader_value_cell(render_method.is_template.to_string()),
            parameter_type: Some(RowType::plain("long integer")),
            is_overridden: true,
            function: None,
            edit: Some(ShaderRowEdit {
                path: Some(append_field_path(edit_prefix, "is template")),
                current: i32::from(render_method.is_template).to_string(),
                kind: ShaderRowEditKind::Bool { create: None },
            }),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        });
        let reference_path = append_field_path(edit_prefix, "reference");
        if let Some(extension) = blam_tags::paths::group_tag_to_extension(group_tag)
            && tag.root().field_path(&reference_path).is_some()
        {
            let current = render_method
                .reference
                .as_ref()
                .filter(|(_, path)| !path.is_empty())
                .map(|(group, path)| {
                    format!("{path}.{}", blam_tags::paths::group_tag_to_extension(*group).unwrap_or(extension))
                })
                .unwrap_or_else(|| "NONE".to_owned());
            template_rows.push(ShaderGridRow {
                label: "reference".to_owned(),
                default_cell: None,
                value_cell: shader_value_cell(current.clone()),
                parameter_type: Some(RowType::reference("tag reference")),
                is_overridden: true,
                function: None,
                edit: Some(ShaderRowEdit {
                    path: Some(reference_path),
                    current,
                    kind: ShaderRowEditKind::StructuralRef { group_tag, extension },
                }),
                context_menu: None,
                create_anim_op: None,
                constant_function_view: None,
                template: None,
                field_reset: None,
                range_control: Default::default(),
                part: None,
            });
        }
    }
    let template_note = match &link {
        TemplateLink::Ignored(why) => Some(*why),
        _ => None,
    };

    let mode_names = rmop_cache.values().flatten()
        .find(|option| !option.filter_mode_names.is_empty() || !option.address_mode_names.is_empty())
        .cloned();
    let mut unused_parameters = if options_loaded {
        unused_render_method_parameters(tag, &render_method, edit_prefix, &active_names, mode_names.as_deref())
    } else {
        Vec::new()
    };
    place_unused_parameters_in_categories(source, &definition, rmop_cache, &mut unused_parameters);
    for (index, category) in definition.categories.iter().enumerate() {
        let title = category.category_name.to_ascii_uppercase();
        if unused_parameters.iter().any(|parameter| parameter.category.as_ref() == Some(&title)) && !sections.iter().any(|section| section.title == title) {
            let selected = categories[index].selected_option();
            let option_name = category
                .options
                .get(selected)
                .map(|option| option.option_name.clone())
                .unwrap_or_default();
            sections.push(ShaderEditorSection { title, option_name, rows: Vec::new(), expert_only: Vec::new() });
        }
    }
    // Sections follow the definition's category order; the titles are
    // upper-cased once here, not inside the comparator.
    let category_titles: Vec<String> = definition
        .categories
        .iter()
        .map(|category| category.category_name.to_ascii_uppercase())
        .collect();
    sections.sort_by_key(|section| {
        category_titles.iter().position(|title| *title == section.title).unwrap_or(usize::MAX)
    });
    Some(ShaderEditorModel {
        has_material_row: shader_type_has_material_row(group_tag),
        materials,
        definition_path: render_method.definition_path,
        definition_edit_path,
        shader_template_edit_path,
        template_rows,
        template_note,
        shader_template_path: render_method
            .postprocess_definition
            .as_ref()
            .map(|postprocess| postprocess.template_path.clone())
            .filter(|path| !path.is_empty()),
        categories,
        sections,
        unused_parameters,
        top_rows: Vec::new(),
        atmosphere_flags,
        custom_fog_setting_index,
        sort_layer,
        has_template_marks: false,
        header: ShaderHeaderRows::default(),
    }
    .with_template_marks())
}

fn place_unused_parameters_in_categories(
    source: &TagSource,
    definition: &RenderMethodDefinition,
    cache: &mut RenderMethodOptionCache,
    unused: &mut [UnusedShaderParameter],
) {
    if unused.is_empty() {
        return;
    }
    let mut owners: HashMap<String, std::collections::HashSet<usize>> = HashMap::new();
    let mut complete = true;
    for (index, category) in definition.categories.iter().enumerate() {
        for option in &category.options {
            if option.option_path.is_empty() {
                continue;
            }
            let Some(option) = cached_render_method_option(source, &option.option_path, cache)
            else {
                complete = false;
                continue;
            };
            for parameter in &option.parameters {
                if unused
                    .iter()
                    .any(|unused| unused.name == parameter.parameter_name)
                {
                    owners
                        .entry(parameter.parameter_name.clone())
                        .or_default()
                        .insert(index);
                }
            }
        }
    }
    if !complete {
        return;
    }
    for parameter in unused {
        if let Some(categories) = owners
            .get(&parameter.name)
            .filter(|owners| owners.len() == 1)
        {
            parameter.category = Some(
                definition.categories[*categories.iter().next().unwrap()]
                    .category_name
                    .to_ascii_uppercase(),
            );
        }
    }
}


/// Where a test build records a drawn control's rect, under its channel
/// (`shader_clear_test_rects`, …), for the grid harness to find it.
#[cfg(test)]
pub(in crate::app::editor::shader) fn record_test_rect(ui: &Ui, channel: &'static str, label: String, rect: egui::Rect) {
    ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Vec<(String, egui::Rect)>>(egui::Id::unique(channel))
            .push((label, rect));
    });
}

/// The test edit context with the grid it draws given: Classic (Default and
/// Override columns) when `classic`, else Simplified.
#[cfg(test)]
pub(in crate::app) fn with_test_shader_grid(classic: bool, assertion: impl FnOnce(&mut FieldEditContext<'_>)) {
    crate::app::editor::fields::with_test_edit_context(|edit| {
        edit.shader_grid_classic = classic;
        assertion(edit);
    });
}

/// The rects [`record_test_rect`] kept under `channel`, taken out.
#[cfg(test)]
fn take_test_rects(ctx: &egui::Context, channel: &'static str) -> Vec<(String, egui::Rect)> {
    ctx.data_mut(|data| data.remove_temp::<Vec<(String, egui::Rect)>>(egui::Id::unique(channel)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
