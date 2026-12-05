//! Shader editor models, engine-specific parameter mapping, and grid widgets.

use super::*;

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
pub(in crate::app) use material_tag::build_material_tag_editor_model;
mod widgets;
pub(in crate::app) use widgets::*;
mod function_clipboard;
pub(in crate::app) use function_clipboard::RowFunctionClipboard;
mod template;
pub(in crate::app) use template::*;

#[derive(Clone)]
/// Display-ready shader cell.
pub(in crate::app) struct ShaderGridCell {
    text: String,
    color: Option<MaterialColorPopup>,
}

impl ShaderGridCell {
    /// The number a scalar cell shows, read back from its text (`"label: 0.5"`
    /// or `"0.5"`), as written there.
    fn number(&self) -> Option<f32> {
        self.text.rsplit(": ").next()?.trim().parse::<f32>().ok()
    }
}

/// One logical shader parameter row with inherited/default and current values.
/// Creation and edit targets are mutually contextual: absent backing data uses a
/// create operation, while explicit backing data uses `edit` and can be reset.
pub(in crate::app) struct ShaderGridRow {
    label: String,
    default_cell: Option<ShaderGridCell>,
    value_cell: ShaderGridCell,
    parameter_type: Option<String>,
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
    /// clean name), as `shader_param_field_path` builds it.
    path: String,
    /// Clean current value used to seed/sync the in-place editor.
    current: String,
    kind: ShaderRowEditKind,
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
        parameter_type_index: i32,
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
        parameter_type_index: i32,
        field: String,
    },
    H2CreateTemplateColor {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type_index: i32,
        field: String,
    },
}

#[derive(Clone)]
/// Location and schema defaults required to create a missing parameter element.
pub(in crate::app) struct ShaderParamCreateTarget {
    parameters_block_path: String,
    parameter_name: String,
    parameter_type_index: i32,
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
        output_type_index: i32,
    },
    NewParameter {
        parameters_block_path: String,
        parameter_name: String,
        parameter_type_index: i32,
        output_type_index: i32,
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
    edit_path: Option<String>,
    template: Option<RowTemplate>,
}

impl ShaderEditorCategory {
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
        row.default_cell = Some(ShaderGridCell { text: "Unused".to_owned(), color: None });
        row.is_overridden = true;
    }
}

pub(in crate::app) struct ShaderFlagsRow {
    label: String,
    path: String,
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
    rmdf_cache: &mut RenderMethodDefinitionCache,
    rmop_cache: &mut RenderMethodOptionCache,
    templates: &mut ShaderTemplateCache,
    open_tags: Option<&dyn OpenTags>,
) -> Option<ShaderEditorModel> {
    let source = source?;
    // No `catch_unwind` here, and that is worth keeping straight: this used to be
    // guarded because a recompiled shader's animated-parameter type names made
    // blam-tags' enum resolver panic mid-frame. The resolver reports an unresolved
    // value now (`TagStruct::enum_value` gives `EnumRead::Unknown`), so a tag that names an
    // option this build does not map reads with that field defaulted instead of
    // taking the pane down. `ok()` is only for a genuine parse error.
    let render_method = RenderMethod::from_tag(tag).ok()?;
    if render_method.definition_path.is_empty() {
        return None;
    }
    let definition =
        cached_render_method_definition(source, &render_method.definition_path, rmdf_cache)?;
    let edit_prefix = render_method_edit_prefix(tag);
    // Reach's template fields; Halo 3 and ODST have none.
    let has_template_fields =
        tag.root().field_path(&append_field_path(&edit_prefix, "is template")).is_some();
    let link = if has_template_fields {
        template_link(&render_method, source, templates, open_tags)
    } else {
        TemplateLink::None
    };
    let template = link.template();
    let template_method = template.map(|template| template.method());
    let authoring_locks = has_template_fields
        && render_method.is_template
        && tag.root().field_path(&append_field_path(&edit_prefix, "locked options")).is_some();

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
            category_lock_toggle(&render_method, index, &edit_prefix)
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
                .then(|| append_field_path(&edit_prefix, &format!("options[{index}]/short"))),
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
        let rows = shader_rows_from_option(tag, &render_method, &option, &edit_prefix, row_template);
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

    let mut materials = read_shader_material_names(tag);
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
        append_field_path(&edit_prefix, "definition"),
        append_field_path(&edit_prefix, "definition*"),
    ]);
    // The template reference hangs off the postprocess block, not the
    // render_method root — `RenderMethod` reads it from `postprocess[0]`.
    let shader_template_edit_path = resolve_edit_path(&[
        append_field_path(&edit_prefix, "postprocess[0]/shader template"),
        append_field_path(&edit_prefix, "shader template"),
    ]);
    let shader_flags_path =
        render_method_existing_field_path(tag, &edit_prefix, &["shader flags", "shader flags*"]);
    let custom_fog_path =
        render_method_existing_field_path(tag, &edit_prefix, &["Custom fog setting index"]);
    let sort_layer_path =
        render_method_existing_field_path(tag, &edit_prefix, &["sort layer", "sort layer*"]);
    let (flags_raw, flags_options) = render_method_flags_schema(tag, &shader_flags_path)
        .unwrap_or_else(|| (render_method_flags_mask(&render_method), Vec::new()));
    let atmosphere_flags = ShaderFlagsRow {
        label: "Flags".to_owned(),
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
            parameter_type: Some("long integer".to_owned()),
            is_overridden: true,
            function: None,
            edit: Some(ShaderRowEdit {
                path: append_field_path(&edit_prefix, "is template"),
                current: i32::from(render_method.is_template).to_string(),
                kind: ShaderRowEditKind::Bool { create: None },
            }),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
        });
        let reference_path = append_field_path(&edit_prefix, "reference");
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
                parameter_type: Some("tag reference".to_owned()),
                is_overridden: true,
                function: None,
                edit: Some(ShaderRowEdit {
                    path: reference_path,
                    current,
                    kind: ShaderRowEditKind::StructuralRef { group_tag, extension },
                }),
                context_menu: None,
                create_anim_op: None,
                constant_function_view: None,
                template: None,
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
        unused_render_method_parameters(tag, &render_method, &edit_prefix, &active_names, mode_names.as_deref())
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

/// The rects [`record_test_rect`] kept under `channel`, taken out.
#[cfg(test)]
fn take_test_rects(ctx: &egui::Context, channel: &'static str) -> Vec<(String, egui::Rect)> {
    ctx.data_mut(|data| data.remove_temp::<Vec<(String, egui::Rect)>>(egui::Id::unique(channel)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::render_method::{
    BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode, RenderMethodDefinitionCategory,
    RenderMethodDefinitionCategoryOption, RenderMethodParameterType,
};
    use blam_tags::{Enum, TagFieldData, TagReferenceData};

    // The Halo 3 shader grid, drawn headless over a synthetic shader.
    //
    // Characterization: each test draws the grid the tag pane draws, interacts
    // with one row the way a user would, and checks the deferred op the row
    // raised and what applying it does to the tag. Nothing is read off disk:
    // the shader comes from the definitions, and its render method definition
    // and options are put straight into the caches the grid reads them from.

    const GAME: &str = "halo3_mcc";

    const TAG_KEY: &str = "file:shaders/grid.shader";

    /// The six parameter kinds an option can declare, in the order the fixture
    /// gives them to an option's parameters.
    const KINDS: [RenderMethodParameterType; 6] = [
        RenderMethodParameterType::Bitmap,
        RenderMethodParameterType::Color,
        RenderMethodParameterType::Real,
        RenderMethodParameterType::Int,
        RenderMethodParameterType::Bool,
        RenderMethodParameterType::ArgbColor,
    ];

    fn new_tag(group: &str) -> TagFile {
        TagFile::new(
            locate_definitions_root()
                .join(GAME)
                .join(format!("{group}.json")),
        )
        .unwrap_or_else(|error| panic!("{GAME}/{group}.json: {error:?}"))
    }

    /// A shader naming `shaders\grid` as its definition, with one options slot
    /// per category.
    fn synthetic_shader(categories: usize) -> TagFile {
        let mut tag = new_tag("shader");
        let mut root = tag.root_mut();
        root.field_path_mut("render_method/definition")
            .expect("shader has render_method/definition")
            .set(TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((u32::from_be_bytes(*b"rmdf"), "shaders\\grid".to_owned())),
            }))
            .expect("set the shader's definition");
        let mut field = root
            .field_path_mut("render_method/options")
            .expect("shader has render_method/options");
        let mut options = field.as_block_mut().expect("options is a block");
        for _ in 0..categories {
            options.add_element();
        }
        tag
    }

    /// The definition and option caches a shader grid reads, by tag path.
    type RenderMethodCaches = (
        RenderMethodDefinitionCache,
        RenderMethodOptionCache,
    );

    /// `categories` categories of two options each; every option declares one
    /// parameter of each kind in [`KINDS`], named `p{category}_{kind index}`.
    fn render_method_caches(categories: usize) -> RenderMethodCaches {
        let mut rmdf = HashMap::new();
        let mut rmop = HashMap::new();
        let mut definition_categories = Vec::new();
        for category in 0..categories {
            let mut options = Vec::new();
            for option in 0..2 {
                let option_path = format!("shaders\\grid_options\\cat{category}_opt{option}");
                options.push(RenderMethodDefinitionCategoryOption {
                    option_name: format!("option_{option}"),
                    option_path: option_path.clone(),
                    vertex_function: String::new(),
                    pixel_function: String::new(),
                });
                let parameters = KINDS
                    .iter()
                    .enumerate()
                    .map(|(index, kind)| RenderMethodOptionParameter {
                        parameter_name: format!("p{category}_{index}"),
                        parameter_type: Some(Enum::from_variant(*kind)),
                        source_extern: None,
                        default_bitmap_path: String::new(),
                        default_real_value: index as f32,
                        default_int_bool_value: 0,
                        flags: 0,
                        default_filter_mode: Enum::from_variant(BitmapFilterMode::Trilinear),
                        default_comparison_function: Enum::from_variant(
                            BitmapComparisonFunction::Never,
                        ),
                        default_address_mode: Enum::from_variant(BitmapAddressMode::Wrap),
                        default_filter_mode_index: 0,
                        default_address_mode_index: 0,
                        anisotropy_amount: 0,
                        default_color: blam_tags::math::ArgbColor(0xff80_4020),
                        default_bitmap_scale: 1.0,
                        help_text: String::new(),
                    })
                    .collect();
                rmop.insert(
                    format!("rmop:{option_path}"),
                    Some(Arc::new(RenderMethodOption {
                        parameters,
                        filter_mode_names: Vec::new(),
                        address_mode_names: Vec::new(),
                    })),
                );
            }
            definition_categories.push(RenderMethodDefinitionCategory {
                category_name: format!("grid_category_{category}"),
                vertex_function: String::new(),
                pixel_function: String::new(),
                options,
            });
        }
        rmdf.insert(
            "rmdf:shaders\\grid".to_owned(),
            Some(Arc::new(RenderMethodDefinition {
                global_options_path: String::new(),
                categories: definition_categories,
                shared_pixel_shaders_path: String::new(),
                shared_vertex_shaders_path: String::new(),
                flags: 0,
                version: 0,
            })),
        );
        (rmdf, rmop)
    }

    /// What one frame painted: each text with its screen rectangle.
    type Painted = Vec<(String, egui::Rect)>;

    /// The shader pane, without the rest of the app: the document, the caches,
    /// the popups the grid opens, and the ops it raised since the last apply.
    struct Grid {
        ctx: egui::Context,
        time: f64,
        doc: TagDocument,
        revision: u64,
        entry: TagEntry,
        names: TagNameIndex,
        source: TagSource,
        rmdf: RenderMethodDefinitionCache,
        rmop: RenderMethodOptionCache,
        templates: ShaderTemplateCache,
        h2_templates: H2TemplateCache,
        buffers: EditDrafts,
        ops: DeferredOps,
        color_popup: Option<MaterialColorPopup>,
        function_popup: Option<FunctionPopup>,
        painted: Painted,
        /// The game the grid's tag is from.
        game: &'static str,
        /// Drawn as a tag whose structure is locked (Halo 5's) is.
        locked: bool,
    }

    impl Grid {
        /// The grid of the kit tag at `relative` in `game`'s kit, or `None`
        /// (the test skips) when that kit isn't set.
        fn for_kit_tag(game: &'static str, game_id: GameId, relative: &str) -> Option<Self> {
            let root = PathBuf::from(crate::core::test_kits::tag_path(game, ""));
            let path = root.join(relative);
            if !path.exists() {
                eprintln!("skipping: no {game} kit tag at {}", path.display());
                return None;
            }
            let tag = TagFile::read(&path).expect("read the kit tag");
            let mut grid = Self::new(1);
            grid.entry = TagEntry {
                key: TAG_KEY.to_owned(),
                display_path: relative.to_owned(),
                group_tag: tag.header.group_tag,
                group_name: None,
                location: TagEntryLocation::LooseFile(path),
            };
            grid.doc = TagDocument::clean(tag);
            grid.source = TagSource::LooseFolder {
                root,
                game: Some(game_id),
                definitions_root: locate_definitions_root(),
            };
            grid.game = game;
            Some(grid)
        }

        fn new(categories: usize) -> Self {
            let (rmdf, rmop) = render_method_caches(categories);
            let shader = synthetic_shader(categories);
            let ctx = egui::Context::default();
            ctx.set_fonts(foundation_fonts());
            egui_extras::install_image_loaders(&ctx);
            Self {
                ctx,
                time: 0.0,
                entry: TagEntry {
                    key: TAG_KEY.to_owned(),
                    display_path: "shaders/grid.shader".to_owned(),
                    group_tag: shader.header.group_tag,
                    group_name: Some("shader".to_owned()),
                    location: TagEntryLocation::LooseFile("shaders/grid.shader".into()),
                },
                doc: TagDocument::clean(shader),
                revision: 1,
                names: TagNameIndex::load_from_definitions(&locate_definitions_root()),
                source: TagSource::SingleFile {
                    path: PathBuf::from("grid-synthetic"),
                },
                rmdf,
                rmop,
                templates: ShaderTemplateCache::default(),
                h2_templates: H2TemplateCache::default(),
                buffers: EditDrafts::default(),
                ops: DeferredOps::default(),
                color_popup: None,
                function_popup: None,
                painted: Vec::new(),
                game: GAME,
                locked: false,
            }
        }

        /// Draw one frame of the grid with `events`, collecting what it raised.
        fn frame(&mut self, events: Vec<egui::Event>) -> &Painted {
            for channel in ["shader_clear_test_rects", "shader_options_test_rects", "shader_lock_test_rects"] {
                take_test_rects(&self.ctx, channel);
            }
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                time: Some(self.time),
                focused: true,
                events,
                ..Default::default()
            };
            let definitions_root = locate_definitions_root();
            let Self {
                ctx,
                doc,
                revision,
                entry,
                names,
                source,
                rmdf,
                rmop,
                templates,
                h2_templates,
                buffers,
                ops,
                color_popup,
                function_popup,
                game,
                locked,
                ..
            } = self;
            let (game, locked) = (*game, *locked);
            let output = crate::app::run_ui_test(ctx, input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut sinks = EditSinks::default();
                    let mut edit = FieldEditContext::read_only(&mut sinks, "test", TAG_KEY);
                    edit.group_tag = doc.tag.header.group_tag;
                    edit.root = Some(doc.tag.root());
                    edit.game = GameId::from_id(game);
                    edit.structure_locked = locked;
                    edit.definitions_root = Some(definitions_root.as_path());
                    edit.names = Some(names);
                    edit.editable = true;
                    edit.buffers = buffers;
                    edit.pending = &mut ops.pending;
                    edit.block_ops = &mut ops.block_ops;
                    edit.shader_ops = &mut ops.shader_ops;
                    edit.shader_param_ops = &mut ops.shader_param_ops;
                    edit.h2_shader_param_ops = &mut ops.h2_shader_param_ops;
                    edit.model_variant_ops = &mut ops.model_variant_ops;
                    edit.string_list_ops = &mut ops.string_list_ops;
                    draw_material_tag(
                        ui,
                        DrawnTag {
                            tag: &doc.tag,
                            revision: DrawRevision { document: *revision, ..DrawRevision::default() },
                            entry,
                            names,
                            source: Some(source),
                            source_game: None,
                        },
                        &mut ShaderPageState {
                            rmdf_cache: rmdf,
                            rmop_cache: rmop,
                            shader_templates: templates,
                            h2_templates,
                            color_popup,
                            function_popup,
                        },
                        false,
                        &mut edit,
                    );
                });
            });
            self.painted = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .collect();
            let clear_rects = take_test_rects(&self.ctx, "shader_clear_test_rects");
            self.painted.extend(clear_rects.into_iter().map(|(_, rect)| ("×".to_owned(), rect)));
            let menu_rects = take_test_rects(&self.ctx, "shader_options_test_rects");
            self.painted.extend(menu_rects.into_iter().map(|(label, rect)| (format!("Options:{label}"), rect)));
            let lock_rects = take_test_rects(&self.ctx, "shader_lock_test_rects");
            self.painted.extend(lock_rects.into_iter().map(|(label, rect)| (format!("Lock:{label}"), rect)));
            &self.painted
        }

        fn idle(&mut self, frames: usize) {
            for _ in 0..frames {
                self.frame(Vec::new());
            }
        }

        fn texts(&self) -> Vec<&str> {
            self.painted.iter().map(|(text, _)| text.as_str()).collect()
        }

        fn count(&self, text: &str) -> usize {
            self.painted.iter().filter(|(shown, _)| shown == text).count()
        }

        /// The `nth` painted text equal to `text`, top to bottom.
        fn find(&self, text: &str, nth: usize) -> egui::Rect {
            let mut found: Vec<egui::Rect> = self
                .painted
                .iter()
                .filter(|(shown, _)| shown == text)
                .map(|(_, rect)| *rect)
                .collect();
            found.sort_by(|a, b| {
                a.top()
                    .total_cmp(&b.top())
                    .then(a.left().total_cmp(&b.left()))
            });
            *found
                .get(nth)
                .unwrap_or_else(|| panic!("no {nth}th {text:?} in {:?}", self.texts()))
        }

        /// Slide the pointer onto `pos` over a few frames, then click it.
        fn click_at(&mut self, pos: egui::Pos2) {
            for step in 1..=3 {
                let t = step as f32 / 3.0;
                let from = egui::pos2(pos.x - 40.0, pos.y - 40.0);
                self.frame(vec![egui::Event::PointerMoved(from + (pos - from) * t)]);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            // A popup the click opened lays itself out unseen on its first
            // frame; one more shows it.
            self.frame(Vec::new());
        }

        fn right_click_at(&mut self, pos: egui::Pos2) {
            for step in 1..=3 {
                let t = step as f32 / 3.0;
                let from = egui::pos2(pos.x - 40.0, pos.y - 40.0);
                self.frame(vec![egui::Event::PointerMoved(from + (pos - from) * t)]);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(Vec::new());
        }

        fn click(&mut self, text: &str, nth: usize) {
            let pos = self.find(text, nth).center();
            self.click_at(pos);
        }

        fn open_optional_arguments(&mut self, row: &str) {
            if self.count("Optional Arguments") == 0 {
                self.click(&format!("Options:{row}"), 0);
            }
        }

        fn type_text(&mut self, text: &str) {
            let select_all = egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            };
            self.frame(vec![select_all]);
            self.frame(vec![egui::Event::Text(text.to_owned())]);
            let enter = egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![enter]);
        }

        /// Apply what the grid raised, as the tag pane does after its draw, and
        /// move the document to a new revision so the grid rebuilds from it.
        fn apply(&mut self) -> AppliedDeferredOps {
            let mut ops = std::mem::take(&mut self.ops);
            ops.index_targets = Some(crate::core::index_targets::load(None, GameId::from_id(self.game), false));
            let applied =
                apply_deferred_ops(&mut self.doc, ops, "test", GameId::from_id(self.game));
            // The pane applies every frame; the next frame's empty batch is what
            // closes the undo step.
            apply_deferred_ops(
                &mut self.doc,
                DeferredOps::default(),
                "test",
                GameId::from_id(self.game),
            );
            self.revision += 1;
            self.idle(2);
            applied
        }

        fn parameters(&self) -> Vec<(String, TagStruct<'_>)> {
            let root = self.doc.tag.root();
            let Some(block) = root
                .field_path("render_method/parameters")
                .and_then(|field| field.as_block())
            else {
                return Vec::new();
            };
            (0..block.len())
                .map(|index| {
                    let element = block.element(index).unwrap();
                    let name = match element.field("parameter name").and_then(|f| f.value()) {
                        Some(TagFieldData::StringId(id)) => id.string,
                        other => panic!("parameter name is {other:?}"),
                    };
                    (name, element)
                })
                .collect()
        }
    }

    /// Every row kind an option can declare is drawn, inherited from the
    /// option's defaults until the shader overrides it.
    #[test]
    fn the_grid_draws_every_row_kind_from_the_options_defaults() {
        let mut grid = Grid::new(2);
        grid.idle(2);
        for header in ["CATEGORIES", "GRID_CATEGORY_0", "GRID_CATEGORY_1"] {
            assert_eq!(grid.count(header), 1, "{header}: {:?}", grid.texts());
        }
        for category in 0..2 {
            assert_eq!(grid.count(&format!("grid_category_{category}")), 1);
            for kind in 0..KINDS.len() {
                assert_eq!(
                    grid.count(&format!("p{category}_{kind}")),
                    1,
                    "p{category}_{kind}: {:?}",
                    grid.texts()
                );
            }
        }
        // The selected option is shown per section, and each category's combo
        // shows the shader's choice (slot 0 → option_0) beside its default.
        assert_eq!(grid.count("selected option"), 2);
        assert_eq!(grid.count("option_0"), 2 + 2 + 2);
        // Every inherited row offers "Override Default": bitmap, both colors
        // and their alpha rows, real, int and bool — eight a section. The
        // colors also offer "f()+" to create function data.
        assert_eq!(grid.count("Override Default"), 8 * 2, "{:?}", grid.texts());
        assert_eq!(grid.count("Add Function"), 0, "function actions use icons");
        assert_eq!(grid.count("value: 2.0"), 2, "the real default, per section");
        for alpha in ["p0_1_alpha", "p0_5_alpha", "p1_1_alpha", "p1_5_alpha"] {
            assert_eq!(grid.count(alpha), 1, "{alpha}");
        }
        // The bool reads "false"; the bitmap "NONE".
        assert_eq!(grid.count("false"), 2);
        assert_eq!(grid.count("NONE"), 2);
        // The grid's fixed sections follow the categories.
        for section in ["MATERIAL", "ATMOSPHERE PROPERTIES", "SORTING PROPERTIES"] {
            assert_eq!(grid.count(section), 1, "{section}");
        }
        assert_eq!(grid.count("grid.render_method_definition"), 1);
        // 24px controls + 4px clear padding on each side + a 1px separator.
        for (previous, next) in [("p0_2", "p0_3"), ("p0_3", "p0_4")] {
            assert!((grid.find(next, 0).center().y - grid.find(previous, 0).center().y - 33.0).abs() < 0.1,
                "field rows must retain their allocated height");
        }
        assert!(grid.ops.is_empty(), "drawing alone raised an edit");
    }

    /// Picking another option in a category's combo writes the option index into
    /// the shader's slot for that category.
    #[test]
    fn choosing_a_category_option_writes_its_index() {
        let mut grid = Grid::new(2);
        grid.idle(2);
        // Target the value column; text heights differ between the painted
        // default cell and native combo, so their vertical sort order can vary.
        let combo = rightmost_on_row(&grid, "grid_category_0", "option_0");
        grid.click_at(combo.center());
        grid.click("option_1", 0);
        assert_eq!(grid.ops.pending.len(), 1);
        assert_eq!(grid.ops.pending[0].path, "render_method/options[0]/short");
        assert_eq!(grid.ops.pending[0].input, "1");
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.options, vec![1, 0]);
        assert!(grid.doc.dirty.is_set());
        // The section now draws the newly selected option.
        assert_eq!(grid.count("option_1"), 1 + 1, "{:?}", grid.texts());
    }

    /// "Override Default" on an inherited real creates the parameter at its
    /// default; the row then edits that value in place, and its × resets it.
    #[test]
    fn a_real_parameter_is_overridden_edited_and_reset() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        // Rows are bitmap, color, color alpha, real…: the real's button is the
        // fourth "Override Default".
        grid.click("Override Default", 3);
        assert_eq!(grid.ops.shader_param_ops.len(), 1, "one create op");
        let op = &grid.ops.shader_param_ops[0];
        assert_eq!(op.parameters_block_path, "render_method/parameters");
        assert_eq!(op.parameter_name, "p0_2");
        let fields: Vec<(&str, &str)> = op
            .initial_fields
            .iter()
            .map(|field| (field.field.as_str(), field.input.as_str()))
            .collect();
        assert_eq!(fields, [("parameter type", "2"), ("real", "2.0")]);
        grid.apply();

        let parameters = grid.parameters();
        assert_eq!(parameters.len(), 1);
        assert_eq!(parameters[0].0, "p0_2");
        assert_eq!(parameters[0].1.read_real("real"), Some(2.0));
        assert_eq!(grid.count("Override Default"), 7, "the real is overridden");

        // The row is a text box over `parameters[0]/real` now.
        let value = grid.find("2.0", 0);
        grid.click_at(value.center());
        grid.type_text("5.5");
        assert_eq!(grid.ops.pending.len(), 1, "{:?}", grid.ops.pending.len());
        assert_eq!(grid.ops.pending[0].path, "render_method/parameters[0]/real");
        assert_eq!(grid.ops.pending[0].input, "5.5");
        grid.apply();
        assert_eq!(grid.parameters()[0].1.read_real("real"), Some(5.5));

        // The × beside it deletes the parameter again.
        grid.click("×", 0);
        assert_eq!(grid.ops.block_ops.len(), 1);
        assert_eq!(grid.ops.block_ops[0].path, "render_method/parameters");
        assert!(matches!(grid.ops.block_ops[0].kind, BlockOpKind::Delete(0)));
        grid.apply();
        assert!(grid.parameters().is_empty());
        assert_eq!(grid.count("Override Default"), 8);
    }

    /// A shader value typed and not yet committed leaves behind the edit its
    /// box would commit, for a save or a close to commit without the row.
    #[test]
    fn typed_shader_range_fields_flush_on_save_without_enter() {
        for numeric in [false, true] {
            let mut grid = Grid::new(1);
            grid.idle(2);
            grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
            grid.apply();
            grid.click_at(rightmost_on_row(&grid, "p0_2", "range:").center());
            grid.apply();
            if numeric {
                let end = grid.find("end:", 0);
                grid.click_at(egui::pos2(end.right() + 40.0, end.center().y));
            } else {
                grid.click_at(rightmost_on_row(&grid, "p0_2", "Range input").center());
            }
            grid.frame(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
            grid.frame(vec![egui::Event::Text(if numeric { "9.0" } else { "primary_charged" }.to_owned())]);
            assert!(grid.ops.is_empty());
            let mut commits = grid.buffers.take_uncommitted(DraftFlush::All);
            assert_eq!(commits.len(), 1, "save should commit a range row once");
            grid.ops = commits.remove(0).1.unwrap();
            grid.apply();
            let method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
            let animation = &method.parameters[0].animated_parameters[0];
            if numeric {
                assert_eq!(TagFunctionEditor::from_function(animation.function.clone().unwrap()).clamp_range(), Some((2.0, 9.0)));
            } else {
                assert_eq!(animation.range_name, "primary_charged");
            }
            assert!(grid.buffers.take_uncommitted(DraftFlush::All).is_empty());
        }
    }

    #[test]
    fn a_typed_shader_value_commits_without_its_row() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 3);
        grid.apply();
        let value = grid.find("2.0", 0);
        grid.click_at(value.center());
        let select_all = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        grid.frame(vec![select_all]);
        grid.frame(vec![egui::Event::Text("5.5".to_owned())]);
        assert!(grid.ops.pending.is_empty(), "nothing committed yet");

        let commits = grid.buffers.take_uncommitted(DraftFlush::All);
        let [(tag, Ok(ops))] = commits.as_slice() else {
            panic!("one commit, got {}", commits.len());
        };
        assert_eq!(tag, TAG_KEY);
        assert_eq!(ops.pending.len(), 1);
        assert_eq!(ops.pending[0].path, "render_method/parameters[0]/real");
        assert_eq!(ops.pending[0].input, "5.5");
        assert!(grid.buffers.take_uncommitted(DraftFlush::All).is_empty(), "and only once");
    }

    /// Frames of a free-standing popup (the colour picker, the function editor),
    /// drawn by `draw` against the popup state it owns.
    struct Popup {
        ctx: egui::Context,
        time: f64,
        painted: Painted,
    }

    impl Popup {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                time: 0.0,
                painted: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>, draw: &mut dyn FnMut(&mut egui::Ui)) {
            self.time += 1.0 / 60.0;
            let output = crate::app::run_ui_test(
                &self.ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 1000.0),
                    )),
                    time: Some(self.time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| draw(ui),
            );
            self.painted = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .collect();
        }

        fn find(&self, text: &str) -> egui::Rect {
            self.painted
                .iter()
                .find(|(shown, _)| shown == text)
                .map(|(_, rect)| *rect)
                .unwrap_or_else(|| {
                    let texts: Vec<_> = self.painted.iter().map(|(text, _)| text).collect();
                    panic!("no {text:?} in {texts:?}")
                })
        }

        fn click_at(&mut self, pos: egui::Pos2, draw: &mut dyn FnMut(&mut egui::Ui)) {
            for step in 1..=3 {
                let t = step as f32 / 3.0;
                let from = egui::pos2(pos.x - 40.0, pos.y - 40.0);
                self.frame(vec![egui::Event::PointerMoved(from + (pos - from) * t)], draw);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![button(true)], draw);
            self.frame(vec![button(false)], draw);
            self.frame(Vec::new(), draw);
        }

        fn click(&mut self, text: &str, draw: &mut dyn FnMut(&mut egui::Ui)) {
            let pos = self.find(text).center();
            self.click_at(pos, draw);
        }
    }

    /// The constant colour an animated parameter's function holds, if it is one.
    fn constant_color(tag: &TagFile, parameter: usize, animated: usize) -> Option<[f32; 4]> {
        let render_method = RenderMethod::from_tag(tag).ok()?;
        let function = render_method.parameters[parameter].animated_parameters[animated]
            .function
            .clone()?;
        extract_constant_color(&function)
    }

    /// The rightmost painted `text` on the row labelled `label`.
    fn rightmost_on_row(grid: &Grid, label: &str, text: &str) -> egui::Rect {
        let row_y = grid.find(label, 0).center().y;
        grid.painted
            .iter()
            .filter(|(shown, rect)| shown == text && (rect.center().y - row_y).abs() < 4.0)
            .map(|(_, rect)| *rect)
            .max_by(|a, b| a.left().total_cmp(&b.left()))
            .unwrap_or_else(|| panic!("no {text:?} on {label}'s row: {:?}", grid.texts()))
    }

    /// An inherited colour is overridden with a constant colour function at the
    /// option's default; its swatch then opens the picker, whose OK writes the
    /// picked colour back as that function's data.
    #[test]
    fn a_color_is_overridden_and_repicked_through_the_color_picker() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        // The colour's button is the second "Override Default" (after the
        // bitmap's).
        grid.click("Override Default", 1);
        assert_eq!(grid.ops.shader_param_ops.len(), 1);
        let op = &grid.ops.shader_param_ops[0];
        assert_eq!(op.parameter_name, "p0_1");
        assert_eq!(op.initial_fields.len(), 1, "only the parameter type");
        assert_eq!(op.initial_fields[0].field, "parameter type");
        assert_eq!(op.animated_parameters.len(), 1);
        assert_eq!(
            op.animated_parameters[0].output_type_index,
            RenderMethodAnimatedParameterType::Color as i32
        );
        grid.apply();
        let parameters = grid.parameters();
        assert_eq!(parameters.len(), 1);
        assert_eq!(parameters[0].0, "p0_1");
        // The default 0xff804020, as a constant RGB function at full alpha.
        let rgba = constant_color(&grid.doc.tag, 0, 0).expect("a constant colour");
        assert_eq!(
            rgba.map(float_channel_to_u8),
            [0x80, 0x40, 0x20, 0xff],
            "{rgba:?}"
        );

        // Its value cell is a swatch now; the "color: RGB" it paints sits just
        // right of it.
        // Both the colour and its alpha row are backed by the new parameter.
        assert_eq!(grid.count("Override Default"), 6);
        let label = rightmost_on_row(&grid, "p0_1", "color: RGB");
        grid.click_at(egui::pos2(label.left() - 20.0, label.center().y));
        let popup = grid.color_popup.take().expect("the swatch opened the picker");
        assert!(grid.ops.is_empty(), "opening the picker edits nothing");

        // Type a hex colour into the picker and press OK.
        let mut color_popup = Some(popup);
        let mut swatches = default_color_swatches();
        let mut last_dir = None;
        let mut result = None;
        let mut draw = |ui: &mut egui::Ui| {
            if let Some(done) =
                draw_color_popup(ui.ctx(), &mut color_popup, &mut swatches, &mut last_dir)
            {
                result = Some(done);
            }
        };
        let mut picker = Popup::new();
        // A window's first frame lays out and paints nothing.
        picker.frame(Vec::new(), &mut draw);
        picker.frame(Vec::new(), &mut draw);
        let hex = picker.find("Hex:");
        picker.click_at(egui::pos2(hex.right() + 60.0, hex.center().y), &mut draw);
        let select_all = egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        picker.frame(vec![select_all], &mut draw);
        picker.frame(vec![egui::Event::Text("#00FF00".to_owned())], &mut draw);
        picker.frame(Vec::new(), &mut draw);
        picker.click("OK", &mut draw);
        drop(draw);
        assert!(color_popup.is_none(), "OK closes the picker");
        let Some(ColorPopupResult::FieldEdit { tag_key, edit }) = result else {
            panic!("OK on a function colour writes its data");
        };
        assert_eq!(tag_key, TAG_KEY);
        assert_eq!(
            edit.path,
            "render_method/parameters[0]/animated parameters[0]/function/data"
        );
        assert_eq!(edit.input, constant_color_function_hex(0.0, 1.0, 0.0, 1.0));
        grid.ops.pending.push(edit);
        grid.apply();
        let rgba = constant_color(&grid.doc.tag, 0, 0).expect("still a constant colour");
        assert_eq!(rgba.map(float_channel_to_u8), [0, 0xff, 0, 0xff]);
    }

    /// Clear on a ranged constant colour resets it to the option default and
    /// keeps the animated parameter element and its `input name`.
    #[test]
    fn clearing_a_color_function_restores_default_without_deleting_backing() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 1);
        grid.apply();
        let path = "render_method/parameters[0]/animated parameters[0]";
        grid.click_at(rightmost_on_row(&grid, "p0_1", "Range input").center());
        grid.type_text("primary_charged");
        grid.apply();
        assert_eq!(grid.doc.tag.root().descend(path).unwrap().read_string_id("range name").as_deref(), Some("primary_charged"));
        let before = constant_color(&grid.doc.tag, 0, 0).unwrap();
        grid.click_at(rightmost_on_row(&grid, "p0_1", "range:").center());
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert!(render_method.parameters[0].animated_parameters[0].function.as_ref().unwrap().is_ranged());
        assert_eq!(constant_color(&grid.doc.tag, 0, 0).unwrap(), before);
        assert_eq!(render_method.parameters[0].animated_parameters[0].range_name, "primary_charged");
        assert_eq!(grid.count("start:"), 0);
        assert_eq!(grid.count("end:"), 0);
        grid.ops.pending.extend([
            PendingFieldEdit { path: format!("{path}/function/data"), input: constant_color_function_hex(0.0, 1.0, 0.0, 1.0) },
            PendingFieldEdit { path: format!("{path}/input name"), input: "time".to_owned() },
        ]);
        grid.apply();
        let row_y = grid.find("p0_1", 0).center().y;
        assert_eq!(grid.painted.iter().filter(|(label, rect)| label == "×" && (rect.center().y - row_y).abs() < 4.0).count(), 1);
        grid.click_at(rightmost_on_row(&grid, "p0_1", "×").center());
        assert!(grid.ops.block_ops.is_empty());
        assert_eq!(grid.ops.pending.len(), 1);
        grid.apply();
        assert_eq!(grid.parameters().len(), 1);
        assert_eq!(constant_color(&grid.doc.tag, 0, 0).unwrap().map(float_channel_to_u8), [0x80, 0x40, 0x20, 0xff]);
        assert_eq!(grid.doc.tag.root().descend(path).unwrap().read_string_id("input name").as_deref(), Some("time"));
        assert_eq!(grid.count("p0_1"), 1);
        assert!(rightmost_on_row(&grid, "p0_1", "Override Default").width() > 0.0,
            "restoring a main color parameter must offer Override Default again");
    }

    #[test]
    fn bitmap_optional_arguments_can_be_added_from_the_row_options_button() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 0);
        grid.apply();
        let options = grid.find("Options:p0_0", 0);
        assert!(options.right() < grid.find("p0_0", 0).left(), "the options button precedes the row label");
        grid.open_optional_arguments("p0_0");
        assert_eq!(grid.count("Optional Arguments"), 1);
        assert_eq!(grid.count("scale uniform"), 1);
        assert!(grid.ops.is_empty(), "opening the options menu edits nothing");
        grid.click("scale uniform", 0);
        grid.apply();
        assert_eq!(grid.count("Optional Arguments"), 1, "checkbox changes keep the menu open");
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].animated_parameters.len(), 1);
        assert_eq!(render_method.parameters[0].animated_parameters[0].function.as_ref().unwrap().as_constant(), Some(1.0));
        assert_eq!(grid.count("p0_0_scale_uniform"), 1);
        // An enabled argument remains checked in the same menu. At its
        // unmodified default it can be removed without a warning.
        grid.open_optional_arguments("p0_0");
        grid.click("scale uniform", 0);
        assert_eq!(grid.count("Disable Optional Argument?"), 0);
        grid.apply();
        assert!(RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters.is_empty());
        assert_eq!(grid.count("p0_0_scale_uniform"), 0);
        // Enable several arguments through a single opening of the menu.
        assert_eq!(grid.count("Optional Arguments"), 1);
        grid.click("scale uniform", 0);
        grid.apply();
        grid.click("translation x", 0);
        grid.apply();
        assert_eq!(grid.count("Optional Arguments"), 1);
        assert_eq!(grid.count("p0_0_scale_uniform"), 1);
        assert_eq!(grid.count("p0_0_translation_x"), 1);
    }

    #[test]
    fn removing_a_custom_bitmap_argument_can_be_cancelled_and_preserves_other_arguments() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 0);
        grid.apply();
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("scale uniform", 0);
        grid.apply();
        grid.ops.pending.push(PendingFieldEdit {
            path: "render_method/parameters[0]/animated parameters[0]/function/data".to_owned(),
            input: constant_function_hex(7.0),
        });
        grid.apply();
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("translation x", 0);
        grid.apply();

        grid.open_optional_arguments("p0_0");
        grid.click("scale uniform", 0);
        assert_eq!(grid.count("Disable Optional Argument?"), 1);
        assert!(grid.ops.is_empty(), "the warning must precede any deletion");
        grid.click("Cancel", 0);
        assert!(grid.ops.is_empty());
        assert_eq!(RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0].function.as_ref().unwrap().as_constant(), Some(7.0));

        // Confirm through the right-click menu too: both entry points toggle
        // the same backing, and deleting one channel keeps the others intact.
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("scale uniform", 0);
        grid.click("Disable Argument", 0);
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters.len(), 1);
        assert_eq!(render_method.parameters[0].animated_parameters.len(), 1);
        assert_eq!(grid.count("p0_0_scale_uniform"), 0);
        assert_eq!(grid.count("p0_0_translation_x"), 1);
    }

    #[test]
    fn removing_a_custom_sampler_warns_and_reenabling_starts_at_the_default() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 0);
        grid.apply();
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("filter mode", 0);
        grid.apply();
        grid.ops.pending.push(PendingFieldEdit {
            path: "render_method/parameters[0]/bitmap filter mode".to_owned(),
            input: "2".to_owned(),
        });
        grid.apply();
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("filter mode", 0);
        assert_eq!(grid.count("Disable Optional Argument?"), 1);
        assert!(grid.ops.is_empty());
        grid.click("Cancel", 0);
        assert_eq!(RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].bitmap_filter_mode as i16, 2);
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("filter mode", 0);
        grid.click("Disable Argument", 0);
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].bitmap_flags & 1, 0);
        assert_eq!(render_method.parameters[0].bitmap_filter_mode as i16, 0);
        assert_eq!(grid.count("p0_0_filter_mode"), 0);
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("filter mode", 0);
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].bitmap_flags & 1, 1);
        assert_eq!(render_method.parameters[0].bitmap_filter_mode as i16, 0);
        assert_eq!(grid.count("p0_0_filter_mode"), 1);
    }

    #[test]
    fn undoing_clear_restores_an_explicit_default_valued_override() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        assert_eq!(grid.parameters().len(), 1);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "×").center());
        grid.apply();
        assert!(grid.parameters().is_empty());
        let (snapshot, _) = grid.doc.journal.undo(&grid.doc.tag).unwrap();
        grid.doc.tag = TagFile::read_from_bytes(&snapshot).unwrap();
        grid.doc.note_layout_change();
        grid.revision += 1;
        grid.idle(2);
        assert_eq!(grid.parameters().len(), 1);
        let row_y = grid.find("p0_2", 0).center().y;
        assert!(!grid.painted.iter().any(|(text, rect)| text == "Override Default"
            && (rect.center().y - row_y).abs() < 10.0),
            "Undo restored explicit backing; it must display the editable value again");
    }

    #[test]
    fn clearing_an_optional_bitmap_transform_keeps_its_row() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 0);
        grid.apply();
        grid.right_click_at(grid.find("p0_0", 0).center());
        grid.click("scale uniform", 0);
        grid.apply();
        grid.ops.pending.push(PendingFieldEdit {
            path: "render_method/parameters[0]/animated parameters[0]/function/data".to_owned(),
            input: constant_function_hex(7.0),
        });
        grid.apply();
        grid.click_at(rightmost_on_row(&grid, "p0_0_scale_uniform", "×").center());
        assert!(grid.ops.block_ops.is_empty());
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].animated_parameters.len(), 1);
        assert_eq!(render_method.parameters[0].animated_parameters[0].function.as_ref().unwrap().as_constant(), Some(1.0));
        assert_eq!(grid.count("p0_0_scale_uniform"), 1);
        let bitmap_clear = rightmost_on_row(&grid, "p0_0", "×");
        assert!(rightmost_on_row(&grid, "p0_0_scale_uniform", "Override Default").width() > 0.0,
            "restoring an optional transform must offer Override Default again");
        grid.click_at(rightmost_on_row(&grid, "p0_0_scale_uniform", "Override Default").center());
        grid.apply();
        assert_eq!(RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters.len(), 1,
            "editing the restored default must not duplicate its backing");
        let transform_clear = rightmost_on_row(&grid, "p0_0_scale_uniform", "×");
        assert_eq!(bitmap_clear.right(), transform_clear.right(), "last buttons share right padding");
    }

    #[test]
    fn option_switch_keeps_unused_function_values_until_clear_removes_the_parameter() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        grid.click_at(rightmost_on_row(&grid, "p0_2", "range:").center());
        grid.apply();
        let saved = RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0].function.as_ref().unwrap().to_bytes();
        let option = grid.rmop.get_mut("rmop:shaders\\grid_options\\cat0_opt1").unwrap().as_mut().unwrap();
        Arc::make_mut(option).parameters.retain(|parameter| parameter.parameter_name != "p0_2");
        grid.ops.pending.push(PendingFieldEdit { path: "render_method/options[0]/short".to_owned(), input: "1".to_owned() });
        grid.apply();
        assert_eq!(grid.count("UNUSED PARAMETERS"), 0);
        assert_eq!(grid.count("GRID_CATEGORY_0"), 1);
        assert_eq!(grid.count("p0_2"), 1);
        assert_eq!(grid.count("Unused"), 1);
        assert_eq!(RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0].function.as_ref().unwrap().to_bytes(), saved);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "×").center());
        assert_eq!(grid.ops.block_ops.len(), 1);
        assert!(grid.ops.pending.is_empty(), "unused Clear deletes, rather than resetting function data");
        grid.apply();
        assert!(grid.parameters().is_empty());
        assert_eq!(grid.count("p0_2"), 0);
        assert_eq!(grid.count("UNUSED PARAMETERS"), 0);
    }

    /// A Reach shader that leaves `bump_mapping` to its template: the row
    /// shows the template's option as the default, Override Default writes
    /// that option, and Clear on a category it sets writes -1 back.
    #[test]
    fn an_unset_category_is_overridden_from_its_templates_option_and_cleared_back() {
        let Some(mut grid) = Grid::for_kit_tag(
            "haloreach_mcc",
            GameId::HaloReach,
            "objects/props/human/unsc/mobile_station_trailer/shaders/metal_tech_bits_dan_don_a.shader",
        ) else {
            return;
        };
        grid.idle(3);
        assert!(grid.count("TEMPLATE") >= 1, "{:?}", grid.texts());
        grid.click_at(rightmost_on_row(&grid, "bump_mapping", "Override Default").center());
        let written: Vec<_> = grid.ops.pending.iter().map(|edit| (edit.path.clone(), edit.input.clone())).collect();
        assert_eq!(written, [("render_method/options[1]/short".to_owned(), "2".to_owned())], "the template's detail option");
        grid.ops = DeferredOps::default();
        grid.click_at(rightmost_on_row(&grid, "specular_mask", "×").center());
        let written: Vec<_> = grid.ops.pending.iter().map(|edit| (edit.path.clone(), edit.input.clone())).collect();
        assert_eq!(written, [("render_method/options[3]/short".to_owned(), "-1".to_owned())]);
    }

    /// A sampler field only the template sets (here `base_map`'s filter mode,
    /// on a shader without a `base_map` of its own) is overridden by a new
    /// parameter claiming the field at the template's value, its bitmap left
    /// empty for the template's to fill.
    #[test]
    fn a_templates_sampler_field_is_overridden_at_its_value() {
        let Some(mut grid) = Grid::for_kit_tag(
            "haloreach_mcc",
            GameId::HaloReach,
            "levels/dlc/cex_damnation/scenery/cex_damnation_forge_bridges/ca_damnation_cov_metal_shell_blue.shader",
        ) else {
            return;
        };
        let template = RenderMethod::from_tag(
            &TagFile::read(PathBuf::from(crate::core::test_kits::tag_path(
                "haloreach_mcc",
                "levels/dlc/cex_damnation/shader_templates/ca_t_cov_corvette_shell_int.shader",
            )))
            .unwrap(),
        )
        .unwrap();
        let from = template.parameters.iter().find(|parameter| parameter.parameter_name == "base_map").unwrap();
        assert_eq!(from.bitmap_flags & 1, 1, "the template claims base_map's filter");
        let parsed = |grid: &Grid| RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters;
        assert!(parsed(&grid).iter().all(|parameter| parameter.parameter_name != "base_map"));
        grid.idle(3);
        grid.click_at(rightmost_on_row(&grid, "base_map_filter_mode", "Override Default").center());
        grid.apply();
        let parameters = parsed(&grid);
        let own = parameters.iter().find(|parameter| parameter.parameter_name == "base_map").expect("created");
        assert_eq!(own.bitmap_flags, 1);
        assert_eq!(own.bitmap_filter_mode, from.bitmap_filter_mode, "the template's mode");
        assert!(own.bitmap_path.is_empty(), "the template's bitmap still applies");
    }

    /// A template's locked category offers no Override Default on the shaders
    /// using it.
    #[test]
    fn a_locked_category_offers_no_override() {
        let Some(mut grid) = Grid::for_kit_tag(
            "haloreach_mcc",
            GameId::HaloReach,
            "levels/multi/dlc/dlc_invasion/shaders/metal/dlc_clean_metal_oni_int_panel_d.shader",
        ) else {
            return;
        };
        grid.idle(3);
        let on_row = |grid: &Grid, label: &str| {
            let y = grid.find(label, 0).center().y;
            grid.painted.iter().filter(|(text, rect)| text == "Override Default" && (rect.center().y - y).abs() < 4.0).count()
        };
        assert_eq!(on_row(&grid, "material_model"), 0, "locked");
        assert_eq!(on_row(&grid, "albedo"), 1, "a category the template leaves open");
    }

    /// The padlock beside a template's category flips its bit in `locked
    /// options`.
    #[test]
    fn a_templates_padlock_flips_its_category_lock() {
        let Some(mut grid) = Grid::for_kit_tag(
            "haloreach_mcc",
            GameId::HaloReach,
            "levels/multi/dlc/dlc_invasion/shaders/metal/templates/dlc_invasion_metal_template.shader",
        ) else {
            return;
        };
        grid.idle(3);
        grid.click("Lock:albedo", 0);
        let written: Vec<_> = grid.ops.pending.iter().map(|edit| (edit.path.clone(), edit.input.clone())).collect();
        assert_eq!(written, [("render_method/locked options".to_owned(), (0xA10 | 1).to_string())]);
        grid.ops = DeferredOps::default();
        grid.click("Lock:material_model", 0);
        let written: Vec<_> = grid.ops.pending.iter().map(|edit| (edit.path.clone(), edit.input.clone())).collect();
        assert_eq!(written, [("render_method/locked options".to_owned(), (0xA10 & !(1 << 4)).to_string())], "unlocks");
    }

    #[test]
    fn known_unused_fields_resolve_to_categories_in_h3_and_reach_kits() {
        for (root, game, relative, name, category) in [
            (crate::core::test_kits::h3ek_tags(), GameId::Halo3, "objects/characters/ambient_life/bird_quadwing/shaders/bird_quadwing.shader", "roughness", "MATERIAL_MODEL"),
            (crate::core::test_kits::hrek_tags(), GameId::HaloReach, "objects/bitmaps/decals/shaders/covenant_decals01.shader", "env_tint_color", "ENVIRONMENT_MAPPING"),
        ] {
            let path = root.join(relative);
            if !path.exists() { eprintln!("skipping: {} not found", path.display()); continue; }
            let tag = TagFile::read(&path).unwrap();
            let source = TagSource::LooseFolder { root, game: Some(game), definitions_root: locate_definitions_root() };
            let model = build_shader_editor_model(&tag, tag.header.group_tag, Some(&source), &mut HashMap::new(), &mut HashMap::new(), &mut ShaderTemplateCache::default(), None).unwrap();
            let unused = model.unused_parameters.iter().find(|parameter| parameter.name == name).unwrap();
            assert_eq!(unused.category.as_deref(), Some(category), "{relative}: {name}");
            assert!(model.sections.iter().any(|section| section.title == category));
        }
    }

    #[test]
    fn ambiguous_unused_parameter_keeps_the_fallback_section() {
        let mut grid = Grid::new(2);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        let copied = grid.rmop.get("rmop:shaders\\grid_options\\cat0_opt0").unwrap().as_ref().unwrap().parameters.iter().find(|parameter| parameter.parameter_name == "p0_2").unwrap().clone();
        let other_category = grid.rmop.get_mut("rmop:shaders\\grid_options\\cat1_opt1").unwrap().as_mut().unwrap();
        Arc::make_mut(other_category).parameters.push(copied);
        let selected = grid.rmop.get_mut("rmop:shaders\\grid_options\\cat0_opt1").unwrap().as_mut().unwrap();
        Arc::make_mut(selected).parameters.retain(|parameter| parameter.parameter_name != "p0_2");
        grid.ops.pending.push(PendingFieldEdit { path: "render_method/options[0]/short".to_owned(), input: "1".to_owned() });
        grid.apply();
        assert_eq!(grid.count("UNUSED PARAMETERS"), 1);
        assert_eq!(grid.count("p0_2"), 1);
        assert_eq!(grid.count("Unused"), 1);
    }

    #[test]
    fn missing_option_definitions_do_not_mark_parameters_unused() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        grid.rmop.insert("rmop:shaders\\grid_options\\cat0_opt0".to_owned(), None);
        grid.revision += 1;
        grid.idle(2);
        assert_eq!(grid.count("UNUSED PARAMETERS"), 0);
        assert_eq!(grid.parameters().len(), 1);
    }

    #[test]
    fn overridden_alpha_offers_function_and_clear_before_range_is_enabled() {
        for clear in [false, true] {
            let mut grid = Grid::new(1);
            grid.idle(2);
            let inherited_y = grid.find("p0_5_alpha", 0).center().y;
            assert!(!grid.painted.iter().any(|(text, rect)| text == "×" && (rect.center().y - inherited_y).abs() < 4.0));
            grid.click_at(rightmost_on_row(&grid, "p0_5", "Override Default").center());
            grid.apply();
            let before = constant_color(&grid.doc.tag, 0, 0).unwrap();
            let clear_button = rightmost_on_row(&grid, "p0_5_alpha", "×");
            grid.click_at(if clear { clear_button.center() } else { clear_button.center() - egui::vec2(30.0, 0.0) });
            assert!(grid.ops.block_ops.is_empty());
            grid.apply();
            let method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
            let alpha = method.parameters[0].animated_parameters.iter().find(|parameter| parameter.parameter_type.as_ref().is_some_and(|kind| kind.get() == RenderMethodAnimatedParameterType::Alpha)).unwrap();
            assert_eq!(alpha.function.as_ref().unwrap().as_constant(), Some(1.0));
            assert!(!alpha.function.as_ref().unwrap().is_ranged());
            assert_eq!(constant_color(&grid.doc.tag, 0, 0).unwrap(), before);
            assert_eq!(grid.count("p0_5_alpha"), 1);
        }
    }

    #[test]
    fn color_and_alpha_range_controls_align_before_and_after_alpha_function_creation() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_5", "Override Default").center());
        grid.apply();
        let color_range = rightmost_on_row(&grid, "p0_5", "range:");
        let alpha_range = rightmost_on_row(&grid, "p0_5_alpha", "range:");
        assert_eq!(color_range.left(), alpha_range.left());
        grid.click_at(egui::pos2(alpha_range.left() - 40.0, alpha_range.center().y));
        grid.type_text("0.5");
        grid.apply();
        assert_eq!(rightmost_on_row(&grid, "p0_5_alpha", "range:").left(), color_range.left());
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert!(render_method.parameters[0].animated_parameters.iter().any(|parameter| parameter.parameter_type.as_ref().is_some_and(|kind| kind.get() == RenderMethodAnimatedParameterType::Alpha)));
    }

    #[test]
    fn range_creates_a_function_and_expands_into_editable_start_and_end() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        let inherited_row = grid.find("p0_2", 0);
        assert!(!grid.painted.iter().any(|(text, rect)| text == "range:" && (rect.center().y - inherited_row.center().y).abs() < 12.0));
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        grid.click_at(rightmost_on_row(&grid, "p0_2", "range:").center());
        grid.apply();
        let function = RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0]
            .function.clone().unwrap();
        assert!(TagFunctionEditor::from_function(function).is_ranged());
        assert_eq!(grid.count("start:"), 1);
        assert_eq!(grid.count("end:"), 1);
        assert!((grid.find("p0_3", 0).center().y - grid.find("p0_2", 0).center().y - 65.0).abs() < 0.1);
        let end = grid.find("end:", 0);
        grid.click_at(egui::pos2(end.right() + 40.0, end.center().y));
        grid.type_text("8.0");
        assert_eq!(grid.ops.pending.len(), 1);
        grid.apply();
        let function = RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0]
            .function.clone().unwrap();
        assert_eq!(TagFunctionEditor::from_function(function).clamp_range(), Some((2.0, 8.0)));
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Range input").center());
        grid.type_text("random");
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].animated_parameters[0].range_name, "random");
        grid.click_at(rightmost_on_row(&grid, "p0_2", "range:").center());
        grid.apply();
        assert_eq!(grid.count("end:"), 0);
        assert!((grid.find("p0_3", 0).center().y - grid.find("p0_2", 0).center().y - 33.0).abs() < 0.1);
    }

    /// Copy Function on one row and Paste Function on another, which has no
    /// function yet, brings the whole function across: its min and max and
    /// range name too, which the graph's Paste Shape leaves behind. Rows that
    /// take no function offer no paste.
    #[test]
    fn a_whole_function_is_copied_from_one_row_and_pasted_onto_another() {
        let mut grid = Grid::new(2);
        grid.idle(2);
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Override Default").center());
        grid.apply();
        grid.click_at(rightmost_on_row(&grid, "p0_2", "range:").center());
        grid.apply();
        let end = grid.find("end:", 0);
        grid.click_at(egui::pos2(end.right() + 40.0, end.center().y));
        grid.type_text("8.0");
        grid.apply();
        grid.click_at(rightmost_on_row(&grid, "p0_2", "Range input").center());
        grid.type_text("random");
        grid.apply();
        let copied = RenderMethod::from_tag(&grid.doc.tag).unwrap().parameters[0].animated_parameters[0]
            .function.clone().unwrap();

        grid.right_click_at(grid.find("p0_2", 0).center());
        grid.click("Copy Function", 0);
        assert!(grid.ops.is_empty(), "copying writes nothing");

        // A bitmap (whose functions are its transform rows), an int, a bool.
        for no_function in ["p0_0", "p0_3", "p0_4"] {
            grid.right_click_at(grid.find(no_function, 0).center());
            assert_eq!(grid.count("Paste Function"), 0, "{no_function} takes no function");
            grid.frame(vec![egui::Event::Key {
                key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            grid.idle(2);
        }

        grid.right_click_at(grid.find("p1_2", 0).center());
        grid.click("Paste Function", 0);
        grid.apply();
        let method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        let pasted = method.parameters.iter().find(|parameter| parameter.parameter_name == "p1_2")
            .expect("the paste created the parameter");
        let animated = &pasted.animated_parameters[0];
        assert_eq!(animated.function.as_ref().unwrap().to_bytes(), copied.to_bytes());
        assert_eq!(
            TagFunctionEditor::from_function(animated.function.clone().unwrap()).clamp_range(),
            Some((2.0, 8.0))
        );
        assert_eq!(animated.range_name, "random");

        // The row's menu resets it too, as its Clear button does.
        grid.right_click_at(grid.find("p1_2", 0).center());
        grid.click("Reset to default", 0);
        grid.apply();
        let method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        let reset = method.parameters.iter().find(|parameter| parameter.parameter_name == "p1_2")
            .and_then(|parameter| parameter.animated_parameters.first())
            .and_then(|animated| animated.function.as_ref());
        assert!(
            reset.is_none_or(|function| function.to_bytes() != copied.to_bytes()),
            "Reset to default undoes the paste"
        );
    }

    /// A constant colour's "f()" opens the function editor on that animated
    /// parameter. Retyping the function there and pressing OK writes the new
    /// function data, and leaves the parameter's wrapper fields alone.
    #[test]
    fn the_function_editor_retypes_an_animated_parameter() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 1);
        grid.apply();

        // The row's controls, right to left: the Clear button that resets the animated
        // parameter, and "f()" just before it.
        let delete = rightmost_on_row(&grid, "p0_1", "×");
        grid.click_at(egui::pos2(delete.center().x - 24.0, delete.center().y));
        let popup = grid
            .function_popup
            .take()
            .expect("f() opened the function editor");
        assert!(grid.ops.is_empty());

        let mut function_popup = Some(popup);
        let mut color_popup = None;
        let mut batch = None;
        let mut draw = |ui: &mut egui::Ui| {
            if let Some(done) = draw_function_popup(ui.ctx(), &mut function_popup, &mut color_popup) {
                batch = Some(done);
            }
        };
        let mut editor = Popup::new();
        editor.frame(Vec::new(), &mut draw);
        editor.frame(Vec::new(), &mut draw);
        // A constant is a "basic" function: no graph, just its value rail.
        editor.click("basic", &mut draw);
        editor.click("periodic", &mut draw);
        // Retyping adds the graph and exponent controls. Let the window's
        // measured size and position settle before locating its footer.
        for _ in 0..3 {
            editor.frame(Vec::new(), &mut draw);
        }
        editor.click("OK", &mut draw);
        drop(draw);
        assert!(function_popup.is_none(), "OK closes the editor");
        let batch = batch.expect("a retyped function is an edit");
        assert_eq!(batch.tag_key, TAG_KEY);
        assert!(batch.data_ops.is_empty(), "H3 data is a field, not a byte block");
        let paths: Vec<&str> = batch.edits.iter().map(|edit| edit.path.as_str()).collect();
        assert_eq!(
            paths,
            ["render_method/parameters[0]/animated parameters[0]/function/data"]
        );
        grid.ops.pending.extend(batch.edits);
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        let function = render_method.parameters[0].animated_parameters[0]
            .function
            .clone()
            .expect("a function");
        assert_eq!(
            TagFunctionEditor::from_function(function).master_type(),
            EngineMasterType::Periodic
        );
        // The preview makes this row taller; its actions stay at the top,
        // rather than following the label's vertical center. This parameter
        // owns the first reset button (the second belongs to its alpha row).
        grid.click("×", 0);
        assert!(grid.ops.block_ops.is_empty());
        grid.apply();
        assert_eq!(constant_color(&grid.doc.tag, 0, 0).unwrap().map(float_channel_to_u8),
            [0x80, 0x40, 0x20, 0xff], "a curve clears to the actual option default");
        assert_eq!(grid.count("p0_1"), 1);
    }

    /// An inherited bool overrides to its default, then toggles through its
    /// checkbox.
    #[test]
    fn a_bool_parameter_is_overridden_then_toggled() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        // bitmap, color, color alpha, real, int, bool: the sixth button.
        grid.click("Override Default", 5);
        assert_eq!(grid.ops.shader_param_ops.len(), 1);
        let op = &grid.ops.shader_param_ops[0];
        assert_eq!(op.parameter_name, "p0_4");
        let fields: Vec<(&str, &str)> = op
            .initial_fields
            .iter()
            .map(|field| (field.field.as_str(), field.input.as_str()))
            .collect();
        assert_eq!(fields, [("parameter type", "4"), ("int/bool", "0")]);
        grid.apply();
        assert_eq!(grid.parameters()[0].0, "p0_4");

        // The value cell is a checkbox at the start of the value column, which
        // starts where the "selected option" row's value text does.
        let row_y = grid.find("p0_4", 0).center().y;
        let value_left = grid.find("option_0", 2).left();
        grid.click_at(egui::pos2(value_left + 6.0, row_y));
        assert_eq!(grid.ops.pending.len(), 1, "one toggle");
        assert_eq!(
            grid.ops.pending[0].path,
            "render_method/parameters[0]/int\\bool"
        );
        assert_eq!(grid.ops.pending[0].input, "1");
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].int_parameter, 1);
    }

    /// The rows that edit the render method itself rather than a parameter:
    /// the material type, the atmosphere flags, the custom fog index and the
    /// sort layer.
    #[test]
    fn the_render_method_rows_edit_its_own_fields() {
        let mut grid = Grid::new(1);
        grid.idle(2);

        // The material is the shader root's `material name`; typing one into the
        // row writes it there. (The row used to read and write
        // `render_method/global material type`, which no shader has, so it showed
        // `default_material` whatever the tag held and an edit failed to apply.)
        assert_eq!(grid.count("MATERIAL"), 1);
        let material = rightmost_on_row(&grid, "material name", "default_material");
        grid.click_at(material.center());
        grid.type_text("hard_metal_thin");
        assert_eq!(grid.ops.pending.len(), 1);
        grid.apply();
        let stored = match grid.doc.tag.root().field("material name").and_then(|field| field.value()) {
            Some(TagFieldData::StringId(id)) => id.string,
            other => panic!("material name is {other:?}"),
        };
        assert_eq!(stored, "hard_metal_thin");

        // A flag toggles its bit in the mask.
        grid.click("use custom setting", 0);
        assert_eq!(grid.ops.pending.len(), 1);
        assert_eq!(grid.ops.pending[0].input, "2");
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method_flags_mask(&render_method), 2);

        // The custom fog index is a number box (its right-hand "0").
        let fog = rightmost_on_row(&grid, "Custom Setting Index", "0");
        grid.click_at(fog.center());
        grid.type_text("7");
        assert_eq!(grid.ops.pending.len(), 1);
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.custom_fog_setting_index, 7);

        // The sort layer is a combo; a fresh tag holds "invalid".
        grid.click("invalid", 0);
        grid.click("post-pass", 0);
        assert_eq!(grid.ops.pending.len(), 1);
        assert_eq!(grid.ops.pending[0].input, "3");
        grid.apply();
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.sort_layer.name(), "post-pass");
        assert_eq!(grid.doc.journal.stacks().0.len(), 4, "undo steps");
    }

    /// "Override Default" on an inherited bitmap creates the parameter with no
    /// bitmap; the row then offers its sampler and transform rows.
    #[test]
    fn a_bitmap_parameter_is_overridden_and_expands() {
        let mut grid = Grid::new(1);
        grid.idle(2);
        grid.click("Override Default", 0);
        assert_eq!(grid.ops.shader_param_ops.len(), 1);
        let op = &grid.ops.shader_param_ops[0];
        assert_eq!(op.parameter_name, "p0_0");
        let fields: Vec<(&str, &str)> = op
            .initial_fields
            .iter()
            .map(|field| (field.field.as_str(), field.input.as_str()))
            .collect();
        assert_eq!(fields, [("parameter type", "0"), ("bitmap", "NONE")]);
        grid.apply();
        assert_eq!(grid.parameters()[0].0, "p0_0");
        assert_eq!(grid.count("Override Default"), 7);
        // The row is a reference cell now: the path box (still "NONE"), a
        // browse and clear. An empty reference isn't a missing target.
        for control in ["Browse", "\u{d7}"] {
            assert_eq!(grid.count(control), 1, "{control}: {:?}", grid.texts());
        }

        // Typing a path into the box points the parameter at that bitmap.
        let path = rightmost_on_row(&grid, "p0_0", "NONE");
        grid.click_at(path.center());
        grid.type_text("shaders\\textures\\rock.bitmap");
        assert_eq!(grid.ops.pending.len(), 1);
        assert_eq!(grid.ops.pending[0].path, "render_method/parameters[0]/bitmap");
        let input = grid.ops.pending[0].input.clone();
        let applied = grid.apply();
        assert_eq!(applied.outcomes[0].result, Ok(()), "{input}");
        let render_method = RenderMethod::from_tag(&grid.doc.tag).unwrap();
        assert_eq!(render_method.parameters[0].bitmap_path, "shaders\\textures\\rock");
// Committed references display their shortened names at rest.
        assert_eq!(grid.count("rock.bitmap"), 1, "{:?}", grid.texts());

        // Its context menu adds optional sampler and transform arguments;
        // "filter mode" sets the flag and the mode, which then gets a row.
        let label = grid.find("p0_0", 0).center();
        grid.right_click_at(label);
        grid.click("filter mode", 0);
        let edits: Vec<(&str, &str)> = grid
            .ops
            .pending
            .iter()
            .map(|edit| (edit.path.as_str(), edit.input.as_str()))
            .collect();
        assert_eq!(
            edits,
            [
                ("render_method/parameters[0]/bitmap flags", "1"),
                ("render_method/parameters[0]/bitmap filter mode", "0"),
            ]
        );
        // The mode field is a short: the default goes in as its index.
        let applied = grid.apply();
        for outcome in &applied.outcomes {
            assert_eq!(outcome.result, Ok(()));
        }
        assert_eq!(grid.count("p0_0_filter_mode"), 1, "{:?}", grid.texts());
    }

    // A Halo 4 `material`'s grid: its material shader's parameters, over a
    // real kit material, edited the way a user edits them.
    //
    // `objects/multi/darth_shader.material` names `srf_lambert`, which
    // declares color_map, normal_map, albedo_tint and diffuse_intensity. The
    // material overrides albedo_tint with a constant colour function, and
    // carries a `diffuse_alpha` the shader doesn't declare.

    const H4_MATERIAL: &str = "objects/multi/darth_shader.material";

    fn h4_material_grid() -> Option<Grid> {
        let mut grid = Grid::for_kit_tag("halo4_mcc", GameId::Halo4, H4_MATERIAL)?;
        grid.idle(3);
        Some(grid)
    }

    fn material_parameters(grid: &Grid) -> Vec<(String, TagStruct<'_>)> {
        let root = grid.doc.tag.root();
        let Some(block) = root.field("material parameters").and_then(|field| field.as_block()) else {
            return Vec::new();
        };
        block
            .iter()
            .map(|element| (element.read_string_id("parameter name").unwrap_or_default(), element))
            .collect()
    }

    /// The grid lists what the shader declares, the material's own value or
    /// the shader's default beside each, and the override the shader no
    /// longer declares under its own heading.
    #[test]
    fn a_halo_4_material_lists_its_shaders_parameters() {
        let Some(grid) = h4_material_grid() else { return };
        // Labelled with the shader's display names, grouped by its display
        // groups.
        for label in ["material shader", "Color Map", "Normal Map", "Color Tint", "Diffuse Intensity", "COLOR MAP", "NORMAL MAP"] {
            assert_eq!(grid.count(label), 1, "{label}: {:?}", grid.texts());
        }
        assert_eq!(grid.count("UNUSED PARAMETERS"), 1);
        assert_eq!(grid.count("diffuse_alpha"), 1);
        assert_eq!(grid.count("MATERIAL PROPERTIES"), 1);
        // The material's own fields, as its layout has them.
        for label in ["physics material name", "alpha blend mode", "sort layer", "flags"] {
            assert_eq!(grid.count(label), 1, "{label}: {:?}", grid.texts());
        }
        // The three the material doesn't override offer to.
        assert_eq!(grid.count("Override Default"), 3, "{:?}", grid.texts());
    }

    /// Override Default on an inherited real adds it to the material, named
    /// and typed as the shader declares it, at the shader's default.
    #[test]
    fn overriding_a_halo_4_default_adds_the_parameter() {
        let Some(mut grid) = h4_material_grid() else { return };
        let before = material_parameters(&grid).len();
        grid.click_at(rightmost_on_row(&grid, "Diffuse Intensity", "Override Default").center());
        grid.apply();
        let parameters = material_parameters(&grid);
        assert_eq!(parameters.len(), before + 1);
        let (_, added) = parameters.iter().find(|(name, _)| name == "diffuse_intensity").expect("added");
        // `material_shader_parameter_type_enum`: real is 1.
        assert_eq!(added.read_int_any("parameter type"), Some(1));
        assert_eq!(added.read_real("real"), Some(1.0));
        assert_eq!(grid.count("Override Default"), 2, "{:?}", grid.texts());
    }

    /// Clear on an override the shader doesn't declare deletes it, and no
    /// other.
    #[test]
    fn clearing_an_unused_halo_4_override_deletes_it() {
        let Some(mut grid) = h4_material_grid() else { return };
        grid.click_at(rightmost_on_row(&grid, "diffuse_alpha", "×").center());
        grid.apply();
        let names: Vec<String> = material_parameters(&grid).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, vec!["albedo_tint".to_owned()]);
        assert_eq!(grid.count("UNUSED PARAMETERS"), 0);
    }

    /// Typing into the override's box writes the material's real.
    #[test]
    fn typing_a_halo_4_override_writes_its_value() {
        let Some(mut grid) = h4_material_grid() else { return };
        grid.click_at(rightmost_on_row(&grid, "Diffuse Intensity", "Override Default").center());
        grid.apply();
        grid.click("1.0", 0);
        grid.type_text("0.25");
        grid.apply();
        let parameters = material_parameters(&grid);
        let (_, value) = parameters.iter().find(|(name, _)| name == "diffuse_intensity").expect("overridden");
        assert_eq!(value.read_real("real"), Some(0.25));
    }

    /// A tag whose structure is locked (Halo 5's) keeps its values editable
    /// but offers nothing that adds or deletes a parameter.
    #[test]
    fn a_locked_material_offers_no_override_or_clear() {
        let Some(mut grid) = h4_material_grid() else { return };
        assert!(grid.count("Override Default") > 0 && grid.count("×") > 0, "unlocked, both are offered");
        grid.locked = true;
        grid.idle(2);
        assert_eq!(grid.count("Override Default"), 0, "{:?}", grid.texts());
        assert_eq!(grid.count("×"), 0);
    }

    /// A new override made through a function gets its function in the
    /// material's `function parameters` block: the op names the block the
    /// render-method way, and the parameter's own schema says which it is.
    #[test]
    fn a_halo_4_override_made_with_a_function_lands_in_function_parameters() {
        let Some(mut grid) = h4_material_grid() else { return };
        let action = shader_function_action(
            &ShaderFunctionCreateTarget::NewParameter {
                parameters_block_path: "material parameters".to_owned(),
                parameter_name: "albedo_tint_two".to_owned(),
                parameter_type_index: 4,
                output_type_index: 1,
                seed: Vec::new(),
            },
            constant_color_function_hex(1.0, 0.5, 0.25, 1.0),
        );
        grid.ops = shader_context_action_ops(&action);
        grid.apply();
        let parameters = material_parameters(&grid);
        let (_, added) = parameters.iter().find(|(name, _)| name == "albedo_tint_two").expect("added");
        let functions = added.field("function parameters").and_then(|field| field.as_block()).expect("function block");
        assert_eq!(functions.len(), 1);
        assert_eq!(functions.iter().next().unwrap().read_int_any("type"), Some(1), "a colour function");
    }

    /// Every kit material builds its grid, and every edit a row offers names
    /// a field the material has. Ignored: it reads all 6977 of them.
    ///
    ///   BLAM_TEST_H4EK=~/Halo/halo4_mcc/tags cargo test --release \
    ///     every_halo_4_kit_material -- --ignored
    #[test]
    #[ignore = "sweeps every Halo 4 kit material; set BLAM_TEST_H4EK"]
    fn every_halo_4_kit_material_builds_a_grid_whose_edits_resolve() {
        let root = PathBuf::from(crate::core::test_kits::tag_path("halo4_mcc", ""));
        if !root.exists() {
            eprintln!("skipping: set BLAM_TEST_H4EK");
            return;
        }
        let source = TagSource::LooseFolder { root: root.clone(), game: Some(GameId::Halo4), definitions_root: locate_definitions_root() };
        let mut templates = H2TemplateCache::default();
        let (mut built, mut unread, mut paths) = (0, 0, 0);
        let mut failures = Vec::new();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "material") {
                    continue;
                }
                let Ok(tag) = TagFile::read(&path) else {
                    unread += 1;
                    continue;
                };
                let Some(model) = build_material_tag_editor_model(&tag, tag.header.group_tag, Some(&source), &mut templates, None) else {
                    failures.push(format!("{}: no grid", path.display()));
                    continue;
                };
                built += 1;
                let rows = model.top_rows.iter().chain(model.sections.iter().flat_map(|section| section.rows.iter()));
                for row in rows {
                    let Some(edit) = row.edit.as_ref() else { continue };
                    if edit.path.is_empty() || edit.path.starts_with("create:") {
                        continue;
                    }
                    paths += 1;
                    if tag.root().field_path(&edit.path).is_none() {
                        failures.push(format!("{}: {} → {}", path.display(), row.label, edit.path));
                    }
                }
            }
        }
        eprintln!("{built} grids, {paths} edit paths, {unread} unreadable");
        assert!(built > 6000, "{built} grids");
        assert!(failures.is_empty(), "{} failures, first: {:?}", failures.len(), &failures[..failures.len().min(10)]);
    }

    /// Halo 2 Anniversary's materials take the same grid as Halo 4's: its
    /// definitions lay a material's parameters out alike. No H2A kit is at
    /// hand, so its tags are built from its definitions: a material shader
    /// declaring a colour, and a material naming it. The grid lists the
    /// colour, and overriding it makes a parameter with a colour function,
    /// in the material's own block. (Halo 5 tags can't be built this way:
    /// they are edited only from extracted files.)
    #[test]
    fn halo_2_anniversary_materials_take_the_grid() {
        use crate::app::loose_fixture::{definition, group_tag, set_reference};
        {
            let (game, game_id) = ("halo2amp_mcc", Some(GameId::Halo2Amp));
            let root = crate::core::test_kits::unique_temp_dir(&format!("material-grid-{game}"));
            let write = |rel: &str, group: &str, edit: &dyn Fn(&mut TagFile)| {
                let mut tag = TagFile::new(definition(game, group)).unwrap_or_else(|error| panic!("{game} {group}: {error}"));
                edit(&mut tag);
                let path = root.join(format!("{rel}.{group}"));
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                tag.write(&path).unwrap();
                path
            };
            write("shaders/tint", "material_shader", &|tag| {
                apply_one_shader_param_op(
                    tag,
                    &ShaderParamOp {
                        parameters_block_path: "material parameters".to_owned(),
                        parameter_name: "tint".to_owned(),
                        // `material_shader_parameter_type_enum`: colour.
                        initial_fields: vec![shader_parameter_type_initial_field(4)],
                        animated_parameters: Vec::new(),
                    },
                )
                .unwrap();
            });
            let material = write("objects/thing", "material", &|tag| {
                set_reference(tag, "material shader", group_tag(game, "material_shader"), "shaders\\tint");
            });
            let source = TagSource::LooseFolder { root: root.clone(), game: game_id, definitions_root: locate_definitions_root() };
            let tag = TagFile::read(&material).unwrap();
            let model = build_material_tag_editor_model(&tag, u32::from_be_bytes(*b"mat "), Some(&source), &mut H2TemplateCache::default(), None)
                .unwrap_or_else(|| panic!("{game}: a grid"));
            let row = model
                .sections
                .iter()
                .flat_map(|section| section.rows.iter())
                .find(|row| row.label == "tint")
                .unwrap_or_else(|| panic!("{game}: the shader's colour is listed"));
            let Some(ShaderRowEdit { kind: ShaderRowEditKind::CreateFunctionColor { target }, .. }) = row.edit.as_ref() else {
                panic!("{game}: an inherited colour is overridden with a function");
            };
            let mut document = TagDocument::clean(tag);
            apply_deferred_ops(
                &mut document,
                shader_context_action_ops(&shader_function_action(target, constant_color_function_hex(1.0, 0.0, 0.0, 1.0))),
                "test",
                game_id,
            );
            let root_struct = document.tag.root();
            let parameters = root_struct.field("material parameters").and_then(|field| field.as_block()).unwrap();
            let added = parameters.iter().next().unwrap_or_else(|| panic!("{game}: the override"));
            assert_eq!(added.read_string_id("parameter name").as_deref(), Some("tint"), "{game}");
            assert_eq!(added.read_int_any("parameter type"), Some(4), "{game}");
            let functions = added.field("function parameters").and_then(|field| field.as_block()).unwrap();
            assert_eq!(functions.len(), 1, "{game}: its colour function");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// A Halo 5 material, in Halo 5's own native (`ucsh`) form, takes the
    /// grid too, its structure locked as the pane locks every Halo 5 tag:
    /// its fields edit in place, and the edit writes back out as Halo 5
    /// bytes. No Halo 5 tag is at hand, and new ones can't be made from the
    /// definitions, so this one is laid out by hand as blam-tags' own Halo 5
    /// tests lay theirs: a header and a zeroed root.
    #[test]
    fn a_halo_5_material_edits_in_place_in_the_grid() {
        let definition = locate_definitions_root().join("halo5_guardians").join("material.json");
        let layout = blam_tags::TagLayout::from_json(&definition).expect("Halo 5's material layout");
        let root = &layout.struct_layouts
            [layout.block_layouts[layout.header.tag_group_block_index as usize].struct_index as usize];
        let mut bytes = vec![0u8; 128 + root.size];
        bytes[..4].copy_from_slice(b"ucsh");
        for (offset, value) in [(4, 27u32), (32, 1), (36, 1), (60, 128), (64, root.size as u32), (80, root.size as u32), (120, u32::MAX)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[86] = 1;
        bytes[96..112].copy_from_slice(&root.guid);
        let group = u32::from_be_bytes(*b"mat ");
        let tag = crate::core::source::read_tag_from_bytes(&bytes, None, None, group).expect("read as Baboon reads Halo 5 tags");
        assert!(tag.is_halo5());

        let mut grid = Grid::new(1);
        grid.entry = TagEntry {
            key: TAG_KEY.to_owned(),
            display_path: "objects/h5.material".to_owned(),
            group_tag: group,
            group_name: Some("material".to_owned()),
            location: TagEntryLocation::LooseFile("objects/h5.material".into()),
        };
        grid.doc = TagDocument::clean(tag);
        grid.locked = true;
        grid.idle(3);
        for label in ["material shader", "MATERIAL PROPERTIES", "sort offset", "alpha blend mode"] {
            assert_eq!(grid.count(label), 1, "{label}: {:?}", grid.texts());
        }
        assert_eq!(grid.count("Override Default"), 0, "nothing to add on a locked tag");

        let row = grid.find("sort offset", 0).center().y;
        let value = grid
            .painted
            .iter()
            .filter(|(text, rect)| text == "0.0" && (rect.center().y - row).abs() < 6.0)
            .map(|(_, rect)| *rect)
            .max_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("its value box");
        grid.click_at(value.center());
        grid.type_text("0.75");
        grid.apply();
        assert_eq!(grid.doc.tag.root().read_real("sort offset"), Some(0.75), "edited in place");
        let written = grid.doc.tag.write_to_bytes().expect("written as Halo 5 bytes");
        assert!(blam_tags::halo5::looks_like_halo5(&written));
        let reread = crate::core::source::read_tag_from_bytes(&written, None, None, group).unwrap();
        assert_eq!(reread.root().read_real("sort offset"), Some(0.75), "and read back");
    }
}
