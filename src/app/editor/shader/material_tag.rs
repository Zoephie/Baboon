//! The editable grid for a `material` (`mat `): Halo 4's, Halo 2
//! Anniversary's and Halo 5's.
//!
//! A material names its `material_shader` and overrides some of that
//! shader's parameters by name, as a render method overrides its options'.
//! So it gets the render method's grid: one row per parameter the shader
//! declares, its default beside the material's value, and an override made
//! by writing to it and cleared by deleting it. The rows and their edits
//! are the render method's own: the parameter blocks differ only in name
//! (`material parameters`, and `function parameters` for the functions,
//! which `blam_tags::render_method::editing::apply_shader_op` resolves by the parameter's schema).
//!
//! What the material holds is what the game reads: neither tag ships a baked
//! postprocess (6977 of 6977 Halo 4 kit materials have an empty one), and
//! the game builds it from these parameters at load (blam-tags
//! `material::bake`, after `c_material::postprocess`). The bake takes the
//! material's value, then lets its functions replace it, so a row with a
//! function edits the function, as the render method grid's do.

use super::*;
use blam_tags::material::{MaterialFunctionType, MaterialParameterType};

/// `material parameters`, the block a material's overrides live in.
const PARAMETERS: &str = "material parameters";

/// One parameter of a material or its shader, read with its element index.
struct Parameter {
    /// blam-tags' reading of the element, its block index included.
    parsed: blam_tags::material::MaterialParameter,
    /// The shader's labels for it; empty for a material's own copy.
    labels: MaterialParameterLabels,
}

/// What a material shader calls a parameter: its `display name` and `display
/// group`. (Its `display help text` and display range are not read.)
#[derive(Clone, Default, PartialEq)]
pub(super) struct MaterialParameterLabels {
    name: String,
    group: String,
}

fn display_text(element: &TagStruct<'_>, field: &str) -> String {
    element
        .field(field)
        .and_then(|field| field.as_data())
        .map(|bytes| String::from_utf8_lossy(bytes).trim_matches(char::from(0)).trim().to_owned())
        .unwrap_or_default()
}

/// The labels of a material shader's parameters, by element.
pub(super) fn material_parameter_labels(shader: &TagFile) -> Vec<MaterialParameterLabels> {
    let root = shader.root();
    let Some(block) = root.field(PARAMETERS).and_then(|field| field.as_block()) else {
        return Vec::new();
    };
    block
        .iter()
        .map(|element| MaterialParameterLabels {
            name: display_text(&element, "display name"),
            group: display_text(&element, "display group"),
        })
        .collect()
}

/// The `material shader` a material names.
pub(super) enum NamedMaterialShader {
    None,
    Named(String),
    /// A Halo 5 tag names what it references by tag id, which the engine
    /// reads as a placeholder when no path can be found for it here: a tag
    /// this source can't open.
    Unresolved(String),
}

/// The shader the material struct `root` names.
pub(super) fn named_material_shader(root: &TagStruct<'_>) -> NamedMaterialShader {
    let path = root.read_tag_ref_path("material shader").unwrap_or_default();
    match blam_tags::tag_files::single_tag_file_halo5::unresolved_reference_id(&path) {
        // Id 0 is no reference.
        Some(0) => NamedMaterialShader::None,
        Some(_) => NamedMaterialShader::Unresolved(path),
        None if path.is_empty() => NamedMaterialShader::None,
        None => NamedMaterialShader::Named(path),
    }
}

/// Whether the override at `position` is one the grid's rows do not show:
/// its name is not declared, or an earlier override already has it (the
/// declared row reads the first).
fn is_unused_override(declared: &[Parameter], overrides: &[Parameter], position: usize) -> bool {
    let name = &overrides[position].parsed.name;
    !declared.iter().any(|parameter| &parameter.parsed.name == name)
        || overrides[..position].iter().any(|earlier| &earlier.parsed.name == name)
}

/// A material's grid, or `None` when `tag` isn't a material.
pub(in crate::app) fn build_material_editor_model(
    tag: &TagFile,
    group_tag: u32,
    forms: &GridForms,
) -> Option<ShaderEditorModel> {
    if group_tag != u32::from_be_bytes(*b"mat ") {
        return None;
    }
    build_material_grid(tag.root(), "", forms)
}

/// The grid of the material a Halo 4 or Halo 2 Anniversary particle, light volume or
/// decal system embeds at `struct_path` (`actual material?`). Its rows edit the struct in
/// place.
pub(in crate::app) fn build_embedded_material_editor_model(
    tag: &TagFile,
    struct_path: &str,
    forms: &GridForms,
) -> Option<ShaderEditorModel> {
    build_material_grid(tag.root().field_path(struct_path)?.as_struct()?, struct_path, forms)
}

/// The grid of the material struct `root`, whose fields' paths start with `prefix`.
fn build_material_grid(root: TagStruct<'_>, prefix: &str, forms: &GridForms) -> Option<ShaderEditorModel> {
    let block = &append_field_path(prefix, PARAMETERS);
    // What the shader declares, the path its row shows, and why its
    // parameters can't be listed.
    let (declared, shader_path, missing) = match named_material_shader(&root) {
        NamedMaterialShader::None => (Vec::new(), String::new(), None),
        NamedMaterialShader::Unresolved(path) => (Vec::new(), path, Some("named by a tag id this source can't open".to_owned())),
        NamedMaterialShader::Named(path) => match forms.material_shader(&path) {
            Some(Ok(shader)) => (declared_parameters(shader, forms.parameter_labels(&path)), path, None),
            Some(Err(why)) => (Vec::new(), path, Some(why.to_string())),
            None => (Vec::new(), path, Some("not read yet".to_owned())),
        },
    };
    let overrides: Vec<Parameter> = blam_tags::material::Material::from_struct(&root)
        .parameters
        .into_iter()
        .map(|parsed| Parameter { parsed, labels: MaterialParameterLabels::default() })
        .collect();

    let mut top_rows = vec![material_shader_row(prefix, &shader_path)];
    if let Some(why) = &missing {
        let why = format!("{why}: its parameters can't be listed");
        top_rows.push(shader_plain_value_row("material shader".to_owned(), String::new(), why, Some(RowType::plain("note"))));
    }

    // Sections in the shader's order, named for their display groups.
    let mut sections: Vec<ShaderEditorSection> = Vec::new();
    for parameter in &declared {
        let title = if parameter.labels.group.is_empty() {
            "PARAMETERS".to_owned()
        } else {
            parameter.labels.group.to_uppercase()
        };
        let own = overrides.iter().find(|own| own.parsed.name == parameter.parsed.name);
        let rows = parameter_rows(block, parameter, own);
        match sections.iter_mut().find(|section| section.title == title) {
            Some(section) => section.rows.extend(rows),
            None => sections.push(ShaderEditorSection { title, option_name: String::new(), rows, expert_only: Vec::new() }),
        }
    }

    // Overrides of parameters the shader doesn't declare: the game ignores
    // them, and Clear removes them. That can only be said of a shader that
    // was read: one that did not load declares nothing here, and calling
    // every override unused (with a Clear that deletes it) would be wrong.
    // Its overrides are listed as they are instead.
    let shader_known = missing.is_none();
    if !shader_known && !overrides.is_empty() {
        let rows = overrides
            .iter()
            .map(|own| {
                shader_plain_value_row(
                    own.parsed.name.clone(),
                    String::new(),
                    describe_value(&own.parsed),
                    Some(row_type(own.parsed.kind)),
                )
            })
            .collect();
        sections.push(ShaderEditorSection { title: "SAVED PARAMETERS".to_owned(), option_name: String::new(), rows, expert_only: Vec::new() });
    }
    // A second override of a declared name is never the one its row shows
    // (the first is), so it is listed with the unused ones, where it can be
    // seen and cleared.
    let unused_parameters = overrides
        .iter()
        .enumerate()
        .filter(|_| shader_known)
        .filter(|(position, _)| is_unused_override(&declared, &overrides, *position))
        .map(|(_, own)| {
            let mut rows = vec![shader_plain_value_row(
                own.parsed.name.clone(),
                String::new(),
                describe_value(&own.parsed),
                Some(row_type(own.parsed.kind)),
            )];
            mark_unused_shader_rows(&mut rows);
            UnusedShaderParameter {
                name: own.parsed.name.clone(),
                category: None,
                rows,
                delete: BlockOp {
                    path: block.to_owned(),
                    kind: BlockEdit::Delete(own.parsed.index),
                },
            }
        })
        .collect();

    let (rows, expert_only) = property_rows(prefix, &root, forms.docs());
    sections.push(ShaderEditorSection {
        title: "MATERIAL PROPERTIES".to_owned(),
        option_name: String::new(),
        rows,
        expert_only,
    });

    Some(ShaderEditorModel {
        has_material_row: false,
        materials: Vec::new(),
        definition_path: String::new(),
        definition_edit_path: String::new(),
        shader_template_path: None,
        shader_template_edit_path: String::new(),
        template_rows: Vec::new(),
        template_note: None,
        categories: Vec::new(),
        unused_parameters,
        top_rows,
        sections,
        atmosphere_flags: ShaderFlagsRow {
            label: String::new(),
            path: String::new(),
            find_path: String::new(),
            raw: 0,
            options: Vec::new(),
        },
        custom_fog_setting_index: empty_shader_grid_row(),
        sort_layer: empty_shader_grid_row(),
        has_template_marks: false,
        header: ShaderHeaderRows::default(),
    }
    .with_template_marks())
}

/// The parameters `shader` declares, under its `labels`.
fn declared_parameters(shader: &blam_tags::material::MaterialShader, labels: &[MaterialParameterLabels]) -> Vec<Parameter> {
    shader
        .parameters
        .iter()
        .map(|parsed| Parameter {
            labels: labels.get(parsed.index).cloned().unwrap_or_default(),
            parsed: parsed.clone(),
        })
        .collect()
}

/// The `material shader` reference: what the material is, so it is edited
/// as the material's first row, with no expert-mode gate. Re-pointing it
/// leaves the overrides as they are, as Foundation does a render method's
/// definition; those the new shader doesn't declare show as unused.
fn material_shader_row(prefix: &str, shader_path: &str) -> ShaderGridRow {
    let shown = if shader_path.is_empty() {
        "NONE".to_owned()
    } else {
        format!("{shader_path}.material_shader")
    };
    ShaderGridRow {
        label: "material shader".to_owned(),
        default_cell: None,
        value_cell: shader_value_cell(shown.clone()),
        parameter_type: Some(RowType::reference("tag reference")),
        is_overridden: true,
        function: None,
        edit: Some(ShaderRowEdit {
            path: Some(append_field_path(prefix, "material shader")),
            // As shown: a reference is committed as `path.extension` (or
            // `NONE`), and a bare path is refused by the reference parser.
            current: shown,
            kind: ShaderRowEditKind::StructuralRef {
                group_tag: u32::from_be_bytes(*b"mats"),
                extension: "material_shader",
            },
        }),
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

/// The reference a bitmap row's edit box holds: an override's own, even
/// when that is none (it may set only a path, or name a tag by id), and the
/// shader's default only where there is no override. Falling back to the
/// default for an empty override would show, preview and open a bitmap the
/// override does not hold.
fn edited_reference<'a>(own: Option<Option<&'a str>>, default: Option<&'a str>) -> Option<&'a str> {
    own.unwrap_or(default)
}

/// A reference as the grid commits it: `path.extension`, or `NONE` for none.
fn reference_input(path: Option<&str>, extension: &str) -> String {
    match path.filter(|path| !path.is_empty()) {
        Some(path) => format!("{path}.{extension}"),
        None => "NONE".to_owned(),
    }
}

/// The row type of a parameter of `kind`; a bitmap is a reference.
fn row_type(kind: MaterialParameterType) -> RowType {
    RowType::new(type_label(kind), kind == MaterialParameterType::Bitmap)
}

fn type_label(kind: MaterialParameterType) -> &'static str {
    match kind {
        MaterialParameterType::Bitmap => "bitmap",
        MaterialParameterType::Real => "real",
        MaterialParameterType::Int => "int",
        MaterialParameterType::Bool => "bool",
        MaterialParameterType::Color => "color",
    }
}

fn describe_value(parameter: &blam_tags::material::MaterialParameter) -> String {
    match parameter.kind {
        MaterialParameterType::Bitmap => parameter
            .bitmap
            .clone()
            .unwrap_or_else(|| none_if_empty(&parameter.bitmap_path)),
        MaterialParameterType::Real => format!("value: {}", format_shader_float(parameter.real)),
        MaterialParameterType::Int => parameter.int_bool.to_string(),
        MaterialParameterType::Bool => (parameter.int_bool != 0).to_string(),
        MaterialParameterType::Color => "color: RGB".to_owned(),
    }
}

/// The path of `field` of override `index`.
/// Whether `path` is a field of a material's parameters block.
pub(super) fn is_material_parameter_path(path: &str) -> bool {
    // A material tag's own block, or one a particle's embedded material holds.
    path.match_indices(PARAMETERS)
        .any(|(at, _)| (at == 0 || path[..at].ends_with('/')) && path[at + PARAMETERS.len()..].starts_with('['))
}

fn field_path(block: &str, index: usize, field: &str) -> String {
    format!("{block}[{index}]/{}", escape_field_path_segment(field))
}

/// The function editor's write targets for function `function` of override
/// `index`.
fn function_paths(block: &str, index: usize, function: usize) -> FunctionEditPaths {
    let block_path = format!("{block}[{index}]/function parameters");
    let base = format!("{block_path}[{function}]");
    FunctionEditPaths {
        data: FunctionDataStorage::DataField(format!("{base}/function/data")),
        input_name: format!("{base}/input name"),
        range_name: format!("{base}/range name"),
        time_period: format!("{base}/time period"),
        block_path,
        block_index: function,
    }
}

fn function_view(
    function: &blam_tags::material::MaterialFunctionParameter,
    curve: TagFunction,
    paths: FunctionEditPaths,
) -> FunctionView {
    let mut view = FunctionView::from_function(curve);
    view.input_name.clone_from(&function.input_name);
    view.range_name.clone_from(&function.range_name);
    view.output = Some(FunctionOutput::Material(function.kind));
    view.time_period_in_seconds = function.time_period;
    view.with_edit(paths)
}

/// What creates a function of `kind` on the parameter: on its override when
/// it has one, else on a new override.
fn function_target(block: &str, 
    parameter: &Parameter,
    own: Option<&Parameter>,
    kind: MaterialFunctionType,
) -> ShaderFunctionCreateTarget {
    match own {
        Some(own) => ShaderFunctionCreateTarget::ExistingParameter {
            animated_block_path: format!("{block}[{}]/function parameters", own.parsed.index),
            output: FunctionOutput::Material(kind),
        },
        None => ShaderFunctionCreateTarget::NewParameter {
            parameters_block_path: block.to_owned(),
            parameter_name: parameter.parsed.name.clone(),
            parameter_type: ShaderParameterKind::Material(parameter.parsed.kind),
            output: FunctionOutput::Material(kind),
            // The bake takes a colour's alpha from `color` alone (a colour
            // function fills red, green and blue), and a real's later
            // registers from `vector` (a value function fills only the
            // first): a new override keeps the shader's rather than baking 0.
            seed: match parameter.parsed.kind {
                MaterialParameterType::Color => {
                    let [alpha, red, green, blue] = parameter.parsed.color.map(exact_shader_float);
                    vec![ShaderParamInitialField { field: "color".to_owned(), input: format!("{alpha}, {red}, {green}, {blue}") }]
                }
                MaterialParameterType::Real => vec![ShaderParamInitialField {
                    field: "vector".to_owned(),
                    input: parameter.parsed.vector.map(exact_shader_float).join(", "),
                }],
                _ => Vec::new(),
            },
        },
    }
}

/// A new override of `parameter` with `field` set, made on commit.
fn create_target(block: &str, parameter: &Parameter, field: &'static str) -> ShaderParamCreateTarget {
    ShaderParamCreateTarget {
        parameters_block_path: block.to_owned(),
        parameter_name: parameter.parsed.name.clone(),
        parameter_type: ShaderParameterKind::Material(parameter.parsed.kind),
        field,
        seed: Vec::new(),
    }
}

/// The rows of one declared parameter: its value, then any function of its
/// override the value row doesn't stand for (a bitmap's scale or offset, an
/// alpha), each as a function row.
fn parameter_rows(block: &str, parameter: &Parameter, own: Option<&Parameter>) -> Vec<ShaderGridRow> {
    let label = if parameter.labels.name.is_empty() {
        parameter.parsed.name.clone()
    } else {
        parameter.labels.name.clone()
    };
    let value_function = match parameter.parsed.kind {
        MaterialParameterType::Real => Some(MaterialFunctionType::Value),
        MaterialParameterType::Color => Some(MaterialFunctionType::Color),
        _ => None,
    };
    let mut rows = vec![value_row(block, &label, parameter, own, value_function)];
    if parameter.parsed.kind == MaterialParameterType::Bitmap
        && let Some(own) = own
    {
        rows.extend(transform_rows(block, &label, parameter, own));
    }
    if let Some(own) = own {
        let shown_by_value = own
            .parsed
            .functions
            .iter()
            .position(|function| Some(function.kind) == value_function);
        for (index, function) in own.parsed.functions.iter().enumerate() {
            if Some(index) == shown_by_value {
                continue;
            }
            let Some(curve) = function.function.clone() else {
                continue;
            };
            let view = function_view(function, curve, function_paths(block, own.parsed.index, index));
            rows.push(shader_function_grid_row(
                format!("{label} {}", function_kind_label(function.kind)),
                view,
            ));
        }
    }
    rows
}

fn function_kind_label(kind: MaterialFunctionType) -> &'static str {
    match kind {
        MaterialFunctionType::Value => "value",
        MaterialFunctionType::Color => "color",
        MaterialFunctionType::ScaleUniform => "scale uniform",
        MaterialFunctionType::ScaleU => "scale u",
        MaterialFunctionType::ScaleV => "scale v",
        MaterialFunctionType::OffsetU => "offset u",
        MaterialFunctionType::OffsetV => "offset v",
        MaterialFunctionType::FrameIndex => "frame index",
        MaterialFunctionType::Alpha => "alpha",
    }
}

/// Whether the bake uses an override's own `real`/`vector` as its texture
/// transform: only with no functions and both scales non-zero; otherwise it
/// takes the shader's (blam-tags `material::bake`).
fn override_transform_holds(own: &Parameter) -> bool {
    const NEAR_ZERO: f32 = 0.0001;
    own.parsed.functions.is_empty() && own.parsed.real.abs() >= NEAR_ZERO && own.parsed.vector[0].abs() >= NEAR_ZERO
}

fn transform_vector_text([i, j, k]: [f32; 3]) -> String {
    format!("{}, {}, {}", format_shader_float(i), format_shader_float(j), format_shader_float(k))
}

/// The shader's transform, as fields a new override starts with.
fn transform_seed(parameter: &Parameter) -> Vec<ShaderParamInitialField> {
    vec![
        ShaderParamInitialField { field: "real".to_owned(), input: exact_shader_float(parameter.parsed.real) },
        ShaderParamInitialField {
            field: "vector".to_owned(),
            input: parameter.parsed.vector.map(exact_shader_float).join(", "),
        },
    ]
}

/// A bitmap override's transform, as the bake reads it: `real` and `vector`
/// are scale u, then scale v, offset u and offset v. The value shown is the
/// one the game uses (the override's own only where the bake keeps it, else
/// the shader's), with the shader's as the default. An override with
/// functions always draws with the shader's, so its rows are read-only.
fn transform_rows(block: &str, label: &str, parameter: &Parameter, own: &Parameter) -> [ShaderGridRow; 2] {
    let holds = override_transform_holds(own);
    let editable = own.parsed.functions.is_empty();
    let effective = if holds { &own.parsed } else { &parameter.parsed };
    let suffix = if editable { "" } else { " (functions use the shader's)" };
    let mut scale_u = shader_plain_value_row(
        format!("{label} scale u{suffix}"),
        format_shader_float(parameter.parsed.real),
        format_shader_float(effective.real),
        Some(RowType::plain("real")),
    );
    scale_u.is_overridden = holds;
    scale_u.edit = editable.then(|| ShaderRowEdit {
        path: Some(field_path(block, own.parsed.index, "real")),
        current: format_shader_float(own.parsed.real),
        kind: ShaderRowEditKind::Scalar,
    });
    // Clear writes the shader's transform back into the override's field; it
    // never deletes the override with its bitmap and functions (Foundation
    // has no per-field clear that removes an element).
    scale_u.field_reset = editable.then(|| PendingFieldEdit {
        path: field_path(block, own.parsed.index, "real"),
        input: exact_shader_float(parameter.parsed.real),
    });
    let mut rest = shader_plain_value_row(
        format!("{label} scale v, offset u, offset v{suffix}"),
        transform_vector_text(parameter.parsed.vector),
        transform_vector_text(effective.vector),
        Some(RowType::plain("vector")),
    );
    rest.is_overridden = holds;
    // A text box: the field parser reads the three components.
    rest.edit = editable.then(|| ShaderRowEdit {
        path: Some(field_path(block, own.parsed.index, "vector")),
        current: transform_vector_text(own.parsed.vector),
        kind: ShaderRowEditKind::Text,
    });
    rest.field_reset = editable.then(|| PendingFieldEdit {
        path: field_path(block, own.parsed.index, "vector"),
        input: parameter.parsed.vector.map(exact_shader_float).join(", "),
    });
    [scale_u, rest]
}

/// The row that shows and edits a parameter's value.
fn value_row(block: &str, 
    label: &str,
    parameter: &Parameter,
    own: Option<&Parameter>,
    value_function: Option<MaterialFunctionType>,
) -> ShaderGridRow {
    let default = &parameter.parsed;
    // A function standing for the value replaces it in the bake, so it is
    // what the row edits.
    if let (Some(own), Some(kind)) = (own, value_function)
        && let Some((index, function)) =
            own.parsed.functions.iter().enumerate().find(|(_, function)| function.kind == kind)
        && let Some(curve) = function.function.clone()
    {
        return function_value_row(block, label, default, own.parsed.index, index, function, &curve);
    }
    match default.kind {
        MaterialParameterType::Real => {
            let current = own.map_or(default.real, |own| own.parsed.real);
            let mut row = shader_plain_value_row(
                label.to_owned(),
                format!("value: {}", format_shader_float(default.real)),
                format!("value: {}", format_shader_float(current)),
                Some(RowType::plain("real")),
            );
            row.default_cell = Some(shader_default_number_cell(default.real));
            row.is_overridden = own.is_some();
            row.edit = Some(match own {
                Some(own) => ShaderRowEdit {
                    path: Some(field_path(block, own.parsed.index, "real")),
                    current: format_shader_float(current),
                    kind: ShaderRowEditKind::Scalar,
                },
                None => ShaderRowEdit {
                    path: None,
                    current: exact_shader_float(default.real),
                    kind: ShaderRowEditKind::CreateScalarParam {
                        parameters_block_path: block.to_owned(),
                        parameter_name: default.name.clone(),
                        parameter_type: ShaderParameterKind::Material(default.kind),
                        field: "real",
                        // The bake fills a real's later registers from
                        // `vector`: a new override keeps the shader's.
                        seed: vec![ShaderParamInitialField {
                            field: "vector".to_owned(),
                            input: default.vector.map(exact_shader_float).join(", "),
                        }],
                    },
                },
            });
            row.create_anim_op = Some(shader_function_action(
                &function_target(block, parameter, own, MaterialFunctionType::Value),
                constant_function_data(current),
            ));
            row
        }
        MaterialParameterType::Int => {
            let current = own.map_or(default.int_bool, |own| own.parsed.int_bool);
            let mut row = shader_plain_value_row(
                label.to_owned(),
                default.int_bool.to_string(),
                current.to_string(),
                Some(RowType::plain("int")),
            );
            row.is_overridden = own.is_some();
            row.edit = Some(match own {
                Some(own) => ShaderRowEdit {
                    path: Some(field_path(block, own.parsed.index, "int/bool")),
                    current: current.to_string(),
                    kind: ShaderRowEditKind::Int,
                },
                None => ShaderRowEdit {
                    path: None,
                    current: default.int_bool.to_string(),
                    kind: ShaderRowEditKind::CreateScalarParam {
                        parameters_block_path: block.to_owned(),
                        parameter_name: default.name.clone(),
                        parameter_type: ShaderParameterKind::Material(default.kind),
                        field: "int/bool",
                        seed: Vec::new(),
                    },
                },
            });
            row
        }
        MaterialParameterType::Bool => {
            let current = own.map_or(default.int_bool, |own| own.parsed.int_bool);
            let mut row = shader_plain_value_row(
                label.to_owned(),
                (default.int_bool != 0).to_string(),
                (current != 0).to_string(),
                Some(RowType::plain("bool")),
            );
            row.is_overridden = own.is_some();
            row.edit = Some(ShaderRowEdit {
                path: own.map(|own| field_path(block, own.parsed.index, "int/bool")),
                current: current.to_string(),
                kind: ShaderRowEditKind::Bool {
                    create: own.is_none().then(|| create_target(block, parameter, "int/bool")),
                },
            });
            row
        }
        MaterialParameterType::Bitmap => {
            let shown = |parameter: &blam_tags::material::MaterialParameter| {
                parameter
                    .bitmap
                    .clone()
                    .unwrap_or_else(|| none_if_empty(&parameter.bitmap_path))
            };
            let current = own.map_or_else(|| shown(default), |own| shown(&own.parsed));
            let mut row = shader_plain_value_row(
                label.to_owned(),
                shown(default),
                current,
                Some(RowType::reference("bitmap")),
            );
            row.is_overridden = own.is_some();
            row.edit = Some(ShaderRowEdit {
                path: own.map(|own| field_path(block, own.parsed.index, "bitmap")),
                // With its extension, as the render method grid's bitmap rows
                // write it: a bare path is not a reference the applier takes.
                current: reference_input(
                    edited_reference(own.map(|own| own.parsed.bitmap.as_deref()), default.bitmap.as_deref()),
                    "bitmap",
                ),
                kind: ShaderRowEditKind::BitmapRef {
                    group_tag: u32::from_be_bytes(*b"bitm"),
                    // The bake keeps an override's own scale and offset only
                    // when both scales are non-zero, so a new override starts
                    // from the shader's transform: what the game drew before,
                    // and a scale edit then takes effect.
                    create: own.is_none().then(|| ShaderParamCreateTarget {
                        seed: transform_seed(parameter),
                        ..create_target(block, parameter, "bitmap")
                    }),
                },
            });
            row
        }
        MaterialParameterType::Color => {
            // Stored alpha, red, green, blue.
            let rgba = |color: [f32; 4]| [color[1], color[2], color[3], color[0]];
            let default_rgba = rgba(default.color);
            let current = own.map_or(default_rgba, |own| rgba(own.parsed.color));
            let swatch = |rgba: [f32; 4]| {
                MaterialColorPopup::new(&default.name, rgba[0], rgba[1], rgba[2], rgba[3])
                    .with_alpha_available(true)
            };
            let current_text = h2_color_edit_current(current);
            let create_action = shader_function_action(
                &function_target(block, parameter, own, MaterialFunctionType::Color),
                constant_color_function_data(current[0], current[1], current[2], current[3]),
            );
            ShaderGridRow {
                label: label.to_owned(),
                default_cell: Some(ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(swatch(default_rgba)),
                    value: None,
                }),
                value_cell: ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(swatch(current)),
                    value: None,
                },
                parameter_type: Some(RowType::plain("color")),
                is_overridden: own.is_some(),
                function: None,
                edit: Some(match own {
                    Some(own) => ShaderRowEdit {
                        path: Some(field_path(block, own.parsed.index, "color")),
                        current: current_text,
                        kind: ShaderRowEditKind::ColorField { argb: true },
                    },
                    // A new override is made with a constant colour function,
                    // as the kit's own materials carry their colours.
                    None => ShaderRowEdit {
                        path: None,
                        current: current_text,
                        kind: ShaderRowEditKind::CreateFunctionColor {
                            target: function_target(block, parameter, own, MaterialFunctionType::Color),
                        },
                    },
                }),
                context_menu: None,
                create_anim_op: Some(create_action),
                constant_function_view: None,
                template: None,
                field_reset: None,
                range_control: Default::default(),
                part: None,
            }
        }
    }
}

/// A value row backed by function `function` of override `index`: a
/// constant one edits in place, any other is a function row.
fn function_value_row(block: &str, 
    label: &str,
    default: &blam_tags::material::MaterialParameter,
    index: usize,
    function_index: usize,
    function: &blam_tags::material::MaterialFunctionParameter,
    curve: &TagFunction,
) -> ShaderGridRow {
    let paths = function_paths(block, index, function_index);
    let data_path = format!("{}[{function_index}]/function/data", paths.block_path);
    let block_path = paths.block_path.clone();
    let view = function_view(function, curve.clone(), paths);
    let is_color = function.kind == MaterialFunctionType::Color;
    if is_color && let Some(rgba) = extract_constant_color(curve) {
        let swatch = |rgba: [f32; 4]| {
            MaterialColorPopup::new(&default.name, rgba[0], rgba[1], rgba[2], rgba[3]).with_alpha_available(true)
        };
        let default_rgba = [default.color[1], default.color[2], default.color[3], default.color[0]];
        let mut row = ShaderGridRow {
            label: label.to_owned(),
            default_cell: Some(ShaderGridCell {
                text: "color: RGB".to_owned(),
                color: Some(swatch(default_rgba)),
                value: None,
            }),
            value_cell: ShaderGridCell {
                text: "color: RGB".to_owned(),
                color: Some(swatch(rgba)),
                value: None,
            },
            parameter_type: Some(RowType::plain("color")),
            is_overridden: true,
            function: None,
            edit: Some(ShaderRowEdit {
                path: Some(data_path),
                current: h2_color_edit_current(rgba),
                kind: ShaderRowEditKind::FunctionColor { block_path, block_index: function_index },
            }),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        };
        row.constant_function_view = Some(view);
        return row;
    }
    if !is_color && let Some(value) = curve.as_constant() {
        let current = format_shader_float(value);
        let mut row = shader_plain_value_row(
            label.to_owned(),
            format!("value: {}", format_shader_float(default.real)),
            format!("value: {current}"),
            Some(RowType::plain("animated scalar")),
        );
        row.default_cell = Some(shader_default_number_cell(default.real));
        row.is_overridden = true;
        row.edit = Some(ShaderRowEdit {
            path: Some(data_path),
            current,
            kind: ShaderRowEditKind::FunctionScalar { block_path, block_index: function_index },
        });
        row.constant_function_view = Some(view);
        return row;
    }
    let mut row = shader_function_grid_row(label.to_owned(), view);
    row.default_cell = Some(match default.kind {
        MaterialParameterType::Real => shader_default_number_cell(default.real),
        _ => shader_default_value_cell(describe_value(default)),
    });
    row
}

/// A flags field's whole stored mask, or `None` for a value that isn't flags.
fn flags_mask(value: Option<TagFieldData>) -> Option<u64> {
    Some(match value? {
        TagFieldData::ByteFlags { value, .. } => u64::from(value),
        TagFieldData::WordFlags { value, .. } => u64::from(value),
        TagFieldData::LongFlags { value, .. } => u64::from(value),
        _ => return None,
    })
}

/// A material property row has no shader default to compare with: an
/// empty default cell read as a value it differed from, so every property
/// showed as modified.
fn without_default(mut row: ShaderGridRow) -> ShaderGridRow {
    row.default_cell = None;
    row
}

/// The material's own top-level settings, under its parameters, one row
/// each, with the labels of those shown only in expert mode. The schema's
/// markup holds as in the field panel: a hidden (`!`) field is expert-only,
/// a read-only (`*`) one is drawn without an edit. A tag's layout stores bare
/// names, so the markup comes from `docs`, matched by clean name in field
/// order as the field panel matches them; the name's own markup still counts.
fn property_rows(prefix: &str, root: &TagStruct<'_>, docs: Option<&crate::app::help::DefDocs>) -> (Vec<ShaderGridRow>, Vec<String>) {
    use crate::app::help::DefEntry;
    let entries = docs.map(|docs| docs.entries_for_struct(root)).unwrap_or(&[]);
    let mut cursor = 0;
    let mut rows: Vec<ShaderGridRow> = Vec::new();
    let mut expert_only = Vec::new();
    for field in root.fields() {
        let name = field.name();
        let parsed = blam_tags::parse_field_name(name);
        let (mut read_only, mut hidden) = (parsed.read_only, parsed.hidden);
        let clean = parsed.clean_name;
        if let Some(index) = (cursor..entries.len()).find(|&index| {
            matches!(&entries[index], DefEntry::Field { clean_name, .. } if *clean_name == clean)
        }) {
            if let DefEntry::Field { read_only: entry_read_only, hidden: entry_hidden, .. } = &entries[index] {
                read_only |= *entry_read_only;
                hidden |= *entry_hidden;
            }
            cursor = index + 1;
        }
        let before = rows.len();
        let path = append_field_path_for(prefix, &field);
        match field.options() {
            Some(blam_tags::TagOptions::Enum { names, current }) => {
                let options: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
                // A value that didn't read names no option; -1 shows that
                // rather than option 0's name.
                let current = current.unwrap_or(-1);
                rows.push(without_default(shader_enum_value_row(clean_field_name(name), String::new(), current, options.into(), path)));
            }
            Some(blam_tags::TagOptions::Flags(options)) => {
                // The stored mask, unnamed bits included: a click writes
                // `current ^ bit`, so a mask rebuilt from the named options
                // alone would clear every set bit the schema has no name for.
                let raw = flags_mask(field.value()).unwrap_or_else(|| {
                    options
                        .iter()
                        .filter(|option| option.is_set)
                        .fold(0u64, |mask, option| mask | 1u64.checked_shl(option.bit).unwrap_or(0))
                });
                let labels: Vec<String> = options.iter().map(|option| option.name.to_owned()).collect();
                let mut row = shader_plain_value_row(
                    clean_field_name(name),
                    String::new(),
                    raw.to_string(),
                    Some(RowType::plain("flags")),
                );
                row.is_overridden = true;
                row.edit = Some(ShaderRowEdit { path: Some(path), current: raw.to_string(), kind: ShaderRowEditKind::Flags(labels) });
                rows.push(without_default(row));
            }
            None => match field.value() {
                Some(TagFieldData::Real(value)) => {
                    let current = format_shader_float(value);
                    let mut row = shader_plain_value_row(
                        clean_field_name(name),
                        String::new(),
                        current.clone(),
                        Some(RowType::plain("real")),
                    );
                    row.is_overridden = true;
                    row.edit = Some(ShaderRowEdit { path: Some(path), current, kind: ShaderRowEditKind::Scalar });
                    rows.push(without_default(row));
                }
                Some(TagFieldData::StringId(_)) => {
                    let current = root.read_string_id(name).unwrap_or_default();
                    let mut row = shader_plain_value_row(
                        clean_field_name(name),
                        String::new(),
                        none_if_empty(&current),
                        Some(RowType::plain("string id")),
                    );
                    row.is_overridden = true;
                    row.edit = Some(ShaderRowEdit { path: Some(path), current, kind: ShaderRowEditKind::StringId });
                    rows.push(without_default(row));
                }
                _ => {}
            },
        }
        if let Some(row) = rows.get_mut(before) {
            if read_only {
                row.edit = None;
            }
            if hidden {
                expert_only.push(row.label.clone());
            }
        }
    }
    (rows, expert_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap_parameter(index: usize, real: f32, vector: [f32; 3]) -> Parameter {
        Parameter {
            parsed: blam_tags::material::MaterialParameter {
                index,
                name: "base_map".to_owned(),
                kind: MaterialParameterType::Bitmap,
                bitmap: None,
                bitmap_path: String::new(),
                color: [0.0; 4],
                real,
                vector,
                int_bool: 0,
                bitmap_flags: 0,
                bitmap_filter_mode: 0,
                bitmap_address_mode: 0,
                bitmap_address_mode_x: 0,
                bitmap_address_mode_y: 0,
                bitmap_sharpen_mode: 0,
                bitmap_extern_mode: 0,
                bitmap_min_mipmap: 0,
                bitmap_max_mipmap: 0,
                render_phases_used: 0,
                functions: Vec::new(),
                display_minimum: 0.0,
                display_maximum: 0.0,
                register_index: 0,
                register_offset: 0,
                register_count: 0,
                register_set: blam_tags::material::RegisterSet::Bool,
            },
            labels: MaterialParameterLabels::default(),
        }
    }

    /// A bitmap's scale u has no function of its own to range: the Range
    /// checkbox would add a `value` function the bake reads as something
    /// else, and the row would show it unticked again.
    #[test]
    fn a_bitmap_transform_row_offers_no_range() {
        let shader = bitmap_parameter(0, 1.0, [1.0, 0.25, 0.5]);
        let own = bitmap_parameter(3, 2.0, [3.0, 0.0, 0.0]);
        let [scale, _] = transform_rows(PARAMETERS, "base", &shader, &own);
        assert!(scale.edit.is_some(), "the scale is still editable");
        assert!(super::super::editing::shader_range_control(&scale).is_none());
    }

    /// Clear on a transform row writes the shader's transform into that one
    /// field; it does not delete the override with its bitmap and functions
    /// (WP06a-S2-02).
    #[test]
    fn clearing_a_bitmap_transform_row_resets_its_field_in_place() {
        use super::super::editing::{reset_op_for_row, shader_function_default_edit, ShaderFunctionReset};
        let shader = bitmap_parameter(0, 1.0, [1.0, 0.25, 0.5]);
        let own = bitmap_parameter(3, 2.0, [3.0, 0.0, 0.0]);
        let [scale, rest] = transform_rows(PARAMETERS, "base", &shader, &own);
        for (row, path, input) in [
            (&scale, field_path(PARAMETERS, 3, "real"), "1.0".to_owned()),
            (&rest, field_path(PARAMETERS, 3, "vector"), "1.0, 0.25, 0.5".to_owned()),
        ] {
            assert!(row.is_overridden);
            assert!(reset_op_for_row(row).is_none(), "no delete of the override");
            let Some(ShaderFunctionReset::Field(edit)) = shader_function_default_edit(row) else {
                panic!("a transform row resets its own field");
            };
            assert_eq!((edit.path, edit.input), (path, input));
        }
    }

    /// An override with a zero scale draws with the shader's transform, so
    /// that is what its rows show; with functions, the rows are read-only.
    #[test]
    fn a_bitmap_overrides_transform_rows_show_what_the_bake_uses() {
        let shader = bitmap_parameter(0, 1.0, [1.0, 0.25, 0.5]);
        let zeroed = bitmap_parameter(3, 0.0, [0.0, 0.0, 0.0]);
        let [scale, rest] = transform_rows(PARAMETERS, "base", &shader, &zeroed);
        assert_eq!(scale.value_cell.text, format_shader_float(1.0));
        assert_eq!(rest.value_cell.text, transform_vector_text([1.0, 0.25, 0.5]));
        assert!(!scale.is_overridden);
        assert!(scale.edit.is_some());

        let own = bitmap_parameter(3, 2.0, [3.0, 0.0, 0.0]);
        let [scale, _] = transform_rows(PARAMETERS, "base", &shader, &own);
        assert_eq!(scale.value_cell.text, format_shader_float(2.0));
        assert_eq!(scale.default_cell.as_ref().unwrap().text, format_shader_float(1.0));

        let mut animated = bitmap_parameter(3, 2.0, [3.0, 0.0, 0.0]);
        animated.parsed.functions.push(blam_tags::material::MaterialFunctionParameter {
            kind: MaterialFunctionType::OffsetU,
            input_name: String::new(),
            range_name: String::new(),
            output_modifier: blam_tags::material::MaterialOutputModifier::None,
            output_modifier_input: String::new(),
            time_period: 0.0,
            function: None,
        });
        let [scale, rest] = transform_rows(PARAMETERS, "base", &shader, &animated);
        assert_eq!(scale.value_cell.text, format_shader_float(1.0));
        assert!(scale.edit.is_none() && rest.edit.is_none());
    }

    /// A colour override created with a colour function keeps the shader's
    /// `color`, whose alpha the bake reads (the function carries none); it
    /// was left 0,0,0,0, so a four-register colour baked alpha 0.
    #[test]
    fn a_new_colour_override_keeps_the_shaders_alpha() {
        let mut tint = bitmap_parameter(0, 0.0, [0.0; 3]);
        tint.parsed.kind = MaterialParameterType::Color;
        tint.parsed.color = [0.75, 1.0, 0.5, 0.25];
        let ShaderFunctionCreateTarget::NewParameter { seed, .. } = function_target(PARAMETERS, &tint, None, MaterialFunctionType::Color) else {
            panic!("no override yet: a new parameter");
        };
        let seeded: Vec<(&str, &str)> = seed.iter().map(|f| (f.field.as_str(), f.input.as_str())).collect();
        assert_eq!(seeded, vec![("color", "0.75, 1.0, 0.5, 0.25")]);
    }

    /// A real override created with a value function (f()+) keeps the
    /// shader's `vector` too: the function fills only the first register
    /// (WP06-a-S9-01).
    #[test]
    fn a_new_real_function_override_keeps_the_shaders_later_registers() {
        let mut tint = bitmap_parameter(0, 0.5, [0.25, 0.75, 1.0]);
        tint.parsed.kind = MaterialParameterType::Real;
        let ShaderFunctionCreateTarget::NewParameter { seed, .. } = function_target(PARAMETERS, &tint, None, MaterialFunctionType::Value) else {
            panic!("no override yet: a new parameter");
        };
        let seeded: Vec<(&str, &str)> = seed.iter().map(|f| (f.field.as_str(), f.input.as_str())).collect();
        assert_eq!(seeded, vec![("vector", "0.25, 0.75, 1.0")]);
    }

    /// A real override created from the grid keeps the shader's `vector`,
    /// which the bake reads into the real's later registers; created with
    /// only `real`, those lanes went to 0.
    #[test]
    fn a_new_real_override_keeps_the_shaders_later_registers() {
        let mut tint = bitmap_parameter(0, 0.5, [0.25, 0.75, 1.0]);
        tint.parsed.kind = MaterialParameterType::Real;
        let row = value_row(PARAMETERS, "tint", &tint, None, None);
        let Some(ShaderRowEdit { kind: ShaderRowEditKind::CreateScalarParam { field, seed, .. }, .. }) = row.edit else {
            panic!("an inherited real creates its override");
        };
        assert_eq!(field, "real");
        let seeded: Vec<(&str, &str)> = seed.iter().map(|f| (f.field.as_str(), f.input.as_str())).collect();
        assert_eq!(seeded, vec![("vector", "0.25, 0.75, 1.0")]);
    }

    /// A bitmap override made from the grid starts with the shader's
    /// transform, so the game draws what it did before.
    #[test]
    fn a_new_bitmap_override_starts_from_the_shaders_transform() {
        let seed = transform_seed(&bitmap_parameter(0, 1.5, [1.0, 0.25, 0.5]));
        let inputs: Vec<(&str, &str)> = seed.iter().map(|field| (field.field.as_str(), field.input.as_str())).collect();
        // Every digit of the shader's, not the four decimals it is shown with.
        assert_eq!(inputs, vec![("real", "1.5"), ("vector", "1.0, 0.25, 0.5")]);
    }

    /// The grid's reference edits carry the extension the reference parser
    /// needs, as the render method grid's do.
    #[test]
    fn an_override_with_no_bitmap_of_its_own_does_not_show_the_defaults() {
        assert_eq!(edited_reference(Some(None), Some("textures\\default")), None);
        assert_eq!(edited_reference(Some(Some("textures\\own")), Some("textures\\default")), Some("textures\\own"));
        assert_eq!(edited_reference(None, Some("textures\\default")), Some("textures\\default"));
    }

    #[test]
    fn material_reference_edits_carry_their_extension() {
        let row = material_shader_row("", "shaders\\lit");
        assert_eq!(row.edit.unwrap().current, "shaders\\lit.material_shader");
        assert_eq!(material_shader_row("", "").edit.unwrap().current, "NONE");
        assert_eq!(reference_input(Some("textures\\a"), "bitmap"), "textures\\a.bitmap");
        assert_eq!(reference_input(Some(""), "bitmap"), "NONE");
        assert_eq!(reference_input(None, "bitmap"), "NONE");
        assert!(crate::core::document::value::parse_tag_reference_in_game(
            "shaders\\lit.material_shader",
            Some(crate::core::game::GameId::Halo4),
        )
        .is_ok());
    }

    /// A material whose shader cannot be read lists its overrides as they
    /// are, not as unused parameters with a Clear that deletes them.
    #[test]
    fn overrides_of_a_shader_that_did_not_load_are_not_called_unused() {
        let mut tag = blam_tags::TagFile::new(crate::app::loose_fixture::definition("halo4_mcc", "material")).unwrap();
        crate::core::document::apply::apply_field_edit_in_game(
            &mut tag,
            "material shader",
            "shaders\\missing.material_shader",
            Some(crate::core::game::GameId::Halo4),
        )
        .unwrap();
        crate::core::document::apply::add_block_element(&mut tag, PARAMETERS).unwrap();
        let model = build_material_editor_model(&tag, u32::from_be_bytes(*b"mat "), &GridForms::default()).unwrap();
        assert!(model.unused_parameters.is_empty());
        assert!(model.sections.iter().any(|section| section.title == "SAVED PARAMETERS"));
    }

    /// Two overrides of one declared parameter: the grid's row shows the
    /// first, and the second is listed as unused, with a Clear that deletes
    /// it, rather than hidden from both lists.
    #[test]
    fn a_second_override_of_a_declared_parameter_is_listed_as_unused() {
        let first = bitmap_parameter(0, 1.0, [1.0, 0.0, 0.0]);
        let second = bitmap_parameter(1, 2.0, [1.0, 0.0, 0.0]);
        let declared = [bitmap_parameter(0, 1.0, [1.0, 0.0, 0.0])];
        let overrides = [first, second];
        assert!(!is_unused_override(&declared, &overrides, 0));
        assert!(is_unused_override(&declared, &overrides, 1));
        let mut other = bitmap_parameter(2, 1.0, [1.0, 0.0, 0.0]);
        other.parsed.name = "detail_map".to_owned();
        assert!(is_unused_override(&declared, &[other], 0), "an undeclared name is unused");
    }

    /// The material's settings keep their schema markup: `sort layer*` is
    /// read-only, `flags!` and `render flags!` are for expert mode. The tag's
    /// layout has bare names, so without the definition's docs none of it
    /// is known.
    #[test]
    fn material_properties_keep_their_markup() {
        let tag = blam_tags::TagFile::new(crate::app::loose_fixture::definition("halo4_mcc", "material")).unwrap();
        let (bare, nothing_hidden) = property_rows("", &tag.root(), None);
        assert!(bare.iter().any(|row| row.label == "sort layer" && row.edit.is_some()));
        assert!(nothing_hidden.is_empty());
        let docs = crate::app::help::build_def_docs(&locate_definitions_root(), GameId::Halo4, "material");
        let (rows, expert_only) = property_rows("", &tag.root(), Some(&docs));
        let row = |label: &str| rows.iter().find(|row| row.label == label).unwrap_or_else(|| panic!("no {label} row"));
        assert!(row("sort layer").edit.is_none(), "read-only");
        assert!(row("flags").edit.is_some());
        assert!(expert_only.iter().any(|label| label == "flags"), "{expert_only:?}");
        assert!(expert_only.iter().any(|label| label == "render flags"), "{expert_only:?}");
        assert!(!expert_only.iter().any(|label| label == "sort layer"));
    }

    /// A material flags row carries the stored mask, unnamed bits included,
    /// so clicking a named flag keeps them.
    #[test]
    fn a_material_flags_row_keeps_bits_the_schema_does_not_name() {
        let mut tag = blam_tags::TagFile::new(crate::app::loose_fixture::definition("halo4_mcc", "material")).unwrap();
        crate::core::document::apply::apply_field_edit(&mut tag, "flags", "129").unwrap();
        let (rows, _) = property_rows("", &tag.root(), None);
        let edit = rows
            .iter()
            .filter_map(|row| row.edit.as_ref())
            .find(|edit| matches!(edit.kind, ShaderRowEditKind::Flags(_)) && edit.path.as_deref().is_some_and(|path| path.starts_with("flags#")))
            .expect("the material has a flags row");
        assert_eq!(edit.current, "129", "bit 7 has no name but is set");
    }
}
