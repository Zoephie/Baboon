//! Shader grid row and cell model construction.

use super::*;

pub(super) fn unused_render_method_parameters(
    tag: &TagFile,
    render_method: &RenderMethod,
    edit_prefix: &str,
    active: &std::collections::HashSet<String>,
    mode_names: Option<&RenderMethodOption>,
) -> Vec<UnusedShaderParameter> {
    use blam_tags::render_method::{BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode};
    // The sampler mode names are the game's, carried by any of its options;
    // without them the rows would fall back to Halo 3's lists.
    let option = RenderMethodOption {
        parameters: Vec::new(),
        filter_mode_names: mode_names.map(|option| option.filter_mode_names.clone()).unwrap_or_default(),
        address_mode_names: mode_names.map(|option| option.address_mode_names.clone()).unwrap_or_default(),
    };
    render_method
        .parameters
        .iter()
        .enumerate()
        .filter_map(|(index, instance)| {
            if active.contains(&instance.parameter_name) {
                return None;
            }
            // No template default exists for an unused parameter. These neutral
            // values only satisfy the existing row builders; the default column
            // is replaced by an explicit unused warning below.
            let parameter = RenderMethodOptionParameter {
                parameter_name: instance.parameter_name.clone(),
                parameter_type: instance.parameter_type,
                source_extern: None,
                default_bitmap_path: String::new(),
                default_real_value: 0.0,
                default_int_bool_value: 0,
                flags: 0,
                default_filter_mode: blam_tags::Enum::from_variant(BitmapFilterMode::Trilinear),
                default_comparison_function: blam_tags::Enum::from_variant(
                    BitmapComparisonFunction::Never,
                ),
                default_address_mode: blam_tags::Enum::from_variant(BitmapAddressMode::Wrap),
                default_filter_mode_index: 0,
                default_address_mode_index: 0,
                anisotropy_amount: 0,
                default_color: blam_tags::math::ArgbColor(0),
                default_bitmap_scale: 1.0,
                help_text: String::new(),
            };
            let mut rows = shader_parameter_rows(
                &option,
                &parameter,
                Some(instance),
                edit_prefix,
                Some(index),
                tag,
                None,
            );
            mark_unused_shader_rows(&mut rows);
            Some(UnusedShaderParameter {
                name: instance.parameter_name.clone(),
                category: None,
                rows,
                delete: BlockOp {
                    path: append_field_path(edit_prefix, "parameters"),
                    kind: BlockOpKind::Delete(index),
                },
            })
        })
        .collect()
}

/// The rows for `option`'s parameters. `template` says how a Reach shader
/// template is involved: a shader that uses one shows the template's values
/// as its defaults and its locks, and a template shows the locks its author
/// can toggle.
pub(in crate::app) fn shader_rows_from_option(
    tag: &TagFile,
    render_method: &RenderMethod,
    option: &RenderMethodOption,
    edit_prefix: &str,
    template: RowTemplateContext<'_>,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    for parameter in &option.parameters {
        if parameter.parameter_name.is_empty() {
            continue;
        }
        let instance_index = render_method
            .parameters
            .iter()
            .position(|value| value.parameter_name == parameter.parameter_name);
        let instance = instance_index.map(|i| &render_method.parameters[i]);
        let template_element = match template {
            RowTemplateContext::Child { template, .. } => template.element(&parameter.parameter_name),
            _ => None,
        };
        let mut own = shader_parameter_rows(
            option,
            parameter,
            instance,
            edit_prefix,
            instance_index,
            tag,
            template_element,
        );
        match template {
            RowTemplateContext::None => {}
            RowTemplateContext::Child { template, category } => {
                let cx = ChildParameter {
                    template,
                    category,
                    parameter,
                    own: instance,
                    own_index: instance_index,
                    edit_prefix,
                };
                let template_rows = template_parameter_rows(option, &cx);
                own = merge_template_rows(own, template_rows, &cx);
            }
            RowTemplateContext::Template { category } => {
                add_lock_toggles(&mut own, render_method, category, parameter, edit_prefix);
            }
        }
        rows.extend(own);
    }
    rows
}

/// The rows for one of `option`'s parameters. `template` is the Reach shader
/// template's own element for it, which new sampler and extern overrides
/// start from (see [`TemplateElement`]).
pub(in crate::app) fn shader_parameter_rows(
    option: &RenderMethodOption,
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
    tag: &TagFile,
    template: Option<TemplateElement<'_>>,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    match parameter
        .parameter_type
        .map(|kind| kind.get())
        .unwrap_or(RenderMethodParameterType::Real)
    {
        RenderMethodParameterType::Bitmap => {
            rows.push(shader_bitmap_row(
                parameter,
                instance,
                edit_prefix,
                param_index,
                tag,
                template,
            ));
            rows.extend(shader_bitmap_expansion_rows(
                option,
                parameter,
                instance,
                edit_prefix,
                param_index,
                tag,
            ));
        }
        RenderMethodParameterType::Color | RenderMethodParameterType::ArgbColor => {
            rows.push(shader_color_row(
                parameter,
                instance,
                edit_prefix,
                param_index,
            ));
            rows.push(shader_alpha_row(
                parameter,
                instance,
                edit_prefix,
                param_index,
            ));
        }
        RenderMethodParameterType::Real => rows.push(shader_scalar_row(
            parameter,
            instance,
            edit_prefix,
            param_index,
        )),
        RenderMethodParameterType::Int => rows.push(shader_int_row(
            parameter,
            instance,
            edit_prefix,
            param_index,
        )),
        RenderMethodParameterType::Bool => rows.push(shader_bool_row(
            parameter,
            instance,
            edit_prefix,
            param_index,
        )),
    }
    rows
}

/// Build the tag field path to a leaf field of `parameters[param_index]`,
/// escaping any literal `/` in the field name (e.g. `int/bool`). Returns
/// `None` when there's no instance parameter to write to.
pub(in crate::app) fn shader_param_field_path(
    prefix: &str,
    param_index: Option<usize>,
    field: &str,
) -> Option<String> {
    let i = param_index?;
    // `int/bool` is a real field name; the resolver takes clean names, in which
    // that slash is a backslash. Anything else leaves the slash separating.
    let escaped = escape_field_path_segment(field);
    Some(append_field_path(
        prefix,
        &format!("parameters[{i}]/{escaped}"),
    ))
}

/// The `mapping_function` blob of a new `Constant(v)` (blam-tags
/// `BlobFunction::new_constant`).
pub(in crate::app) fn constant_function_data(v: f32) -> Vec<u8> {
    blam_tags::tag_function::BlobFunction::new_constant(v).to_bytes()
}

/// [`constant_function_data`] as hex, the text a field edit of a `data`
/// field takes.
pub(in crate::app) fn constant_function_hex(v: f32) -> String {
    crate::core::document::value::encode_hex(&constant_function_data(v))
}

/// Halo 2 constant-scalar bytes for `value`. An existing scalar constant is
/// patched in place through the engine's clamp range (the max follows the min
/// when the two were tied); anything else becomes a fresh engine-shaped
/// constant rather than an H3 blob, which the Halo 2 engine would misread.
pub(in crate::app) fn h2_constant_scalar_function_data(
    value: f32,
    existing: Option<&[u8]>,
) -> Vec<u8> {
    if let Some(mut f) = existing
        .and_then(|data| H2Function::parse(data).ok())
        .filter(|f| {
            f.function_type() == FunctionType::Constant
                && f.color_graph_type() == ColorGraphType::Scalar
        })
    {
        let (min, max) = (f.clamp_range_min(), f.clamp_range_max());
        let max = if max.to_bits() == min.to_bits() {
            value
        } else {
            max
        };
        if f.set_clamp_range(value, max).is_ok() {
            return f.to_bytes();
        }
    }
    H2Function::new_constant(value).to_bytes()
}

/// Halo 2 constant-color bytes. An existing color constant keeps everything
/// but its first color; anything else becomes a fresh engine-shaped constant.
pub(in crate::app) fn h2_constant_color_function_data(
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    existing: Option<&[u8]>,
) -> Vec<u8> {
    let argb = (float_channel_to_u8(a) as u32) << 24
        | (float_channel_to_u8(r) as u32) << 16
        | (float_channel_to_u8(g) as u32) << 8
        | float_channel_to_u8(b) as u32;
    if let Some(mut f) = existing
        .and_then(|data| H2Function::parse(data).ok())
        .filter(|f| {
            f.function_type() == FunctionType::Constant
                && f.color_graph_type() != ColorGraphType::Scalar
        })
        && f.set_color(0, argb).is_ok()
    {
        return f.to_bytes();
    }
    H2Function::new_constant_color(argb).to_bytes()
}

/// True when `f` is a Constant-type function with a color (not scalar) output.
/// Used to decide whether to show a constant color swatch vs a graph row.
/// Whether a colour function is one plain colour, which the grid edits as a
/// swatch: a constant whose colour the engine takes straight from its first
/// stop. A ranged constant with more than one stop walks its gradient by the
/// range input, so it is a function, and a swatch pick would flatten it.
pub(in crate::app) fn is_constant_color_fn(f: &TagFunction) -> bool {
    let graph = f.color_graph_type();
    graph != ColorGraphType::Scalar
        && f.function_type() == FunctionType::Constant
        && (!f.is_ranged() || graph == ColorGraphType::OneColor)
}

/// Extract the (r, g, b, a) components from a constant 1-color function.
/// Returns None for scalar functions or non-constant types.
pub(in crate::app) fn extract_constant_color(f: &TagFunction) -> Option<[f32; 4]> {
    if !is_constant_color_fn(f) {
        return None;
    }
    let argb = match f {
        TagFunction::Blob(blob) => blob.header().colors()[0],
        TagFunction::H2(h2) => h2.color(0)?,
    };
    Some(crate::core::color::unpack_argb(argb, crate::core::color::AlphaRule::ZeroIsOpaque))
}

/// [`constant_color_function_data`] as hex, the text a field edit of a
/// `data` field takes.
pub(in crate::app) fn constant_color_function_hex(r: f32, g: f32, b: f32, a: f32) -> String {
    crate::core::document::value::encode_hex(&constant_color_function_data(r, g, b, a))
}

/// The `mapping_function` blob of a new constant one-colour function
/// (blam-tags `BlobFunction::new_constant_color`).
pub(in crate::app) fn constant_color_function_data(r: f32, g: f32, b: f32, a: f32) -> Vec<u8> {
    let a8 = crate::app::editor::material::float_channel_to_u8(a);
    let r8 = crate::app::editor::material::float_channel_to_u8(r);
    let g8 = crate::app::editor::material::float_channel_to_u8(g);
    let b8 = crate::app::editor::material::float_channel_to_u8(b);
    let argb = ((a8 as u32) << 24) | ((r8 as u32) << 16) | ((g8 as u32) << 8) | (b8 as u32);
    blam_tags::tag_function::BlobFunction::new_constant_color(argb).to_bytes()
}

/// The optional bitmap-transform output types, in Guerilla `sub_140651C30`
/// order, with the constant a new one starts at.
pub(in crate::app) const BITMAP_TRANSFORM_TYPES: &[(
    RenderMethodAnimatedParameterType,
    &str,
    f32,
)] = &[
    (
        RenderMethodAnimatedParameterType::ScaleUniform,
        "scale_uniform",
        1.0,
    ),
    (
        RenderMethodAnimatedParameterType::ScaleX,
        "scale_x",
        1.0,
    ),
    (
        RenderMethodAnimatedParameterType::ScaleY,
        "scale_y",
        1.0,
    ),
    (
        RenderMethodAnimatedParameterType::TranslationX,
        "translation_x",
        0.0,
    ),
    (
        RenderMethodAnimatedParameterType::TranslationY,
        "translation_y",
        0.0,
    ),
    (
        RenderMethodAnimatedParameterType::FrameIndex,
        "frame_index",
        0.0,
    ),
];

const BITMAP_FLAG_FILTER: i16 = 0x01;
const BITMAP_FLAG_ADDRESS: i16 = 0x02;
const BITMAP_FLAG_ADDRESS_X: i16 = 0x04;
const BITMAP_FLAG_ADDRESS_Y: i16 = 0x08;
/// The bit of `bitmap flags` that lets the parameter's own extern mode
/// apply (blam-tags `render_method::bake`, bit 4). Without it the field is
/// written and ignored.
const BITMAP_FLAG_EXTERN: i16 = 0x10;
/// The bit of `bitmap flags` that lets the parameter's own `bitmap sharpen
/// mode` apply (blam-tags `render_method::reference`, `FLAG_SHARPEN`). The
/// field exists from ODST on, and has no enum: its value is shown as an index.
const BITMAP_FLAG_SHARPEN: i16 = 0x20;
/// The same bit in Halo 3, which has no sharpen mode: there it lets the
/// parameter's own `bitmap comparison function` apply (blam-tags
/// `render_method::bake`, `FLAG_COMPARISON`). Which one a tag has is told by
/// its layout.
const BITMAP_FLAG_COMPARISON: i16 = 0x20;

/// The comparison functions by stored index, named as the engine names them.
fn bitmap_comparison_option_labels() -> Arc<[String]> {
    use blam_tags::render_method::BitmapComparisonFunction;
    static LABELS: std::sync::LazyLock<Arc<[String]>> = std::sync::LazyLock::new(|| {
        (0..)
            .map_while(BitmapComparisonFunction::from_index)
            .map(|function| <&'static str>::from(function).to_owned())
            .collect()
    });
    LABELS.clone()
}

/// Whether the shader's `parameters` elements have a field named `field`.
/// Not every game's has every sampler field (Halo 3 has no sharpen mode), and
/// the block's definition says so even while it has no elements.
fn shader_parameters_have_field(tag: &TagFile, edit_prefix: &str, field: &str) -> bool {
    tag.root()
        .field_path(&append_field_path(edit_prefix, "parameters"))
        .and_then(|parameters| parameters.as_block())
        .is_some_and(|block| block.definition().struct_definition().fields().any(|def| def.name() == field))
}

/// The "extern mode" menu item of the bitmap parameter at `pidx`, whose
/// `bitmap flags` hold `current_flags`. Turning it on or off sets or clears
/// the flag together with the field, as the sampler overrides do.
/// The extern mode menu item on the shader's parameter `pidx`: on, it sets
/// the extern bit and writes `start` (see [`extern_mode_start`]); off, it
/// clears the bit and writes 0.
fn extern_mode_item(edit_prefix: &str, pidx: usize, current_flags: i16, enabled: bool, start: &str) -> ShaderContextItem {
    let flag_path = append_field_path(edit_prefix, &format!("parameters[{pidx}]/bitmap flags"));
    let field_path = append_field_path(edit_prefix, &format!("parameters[{pidx}]/bitmap extern RTT mode"));
    let edits = |flags: i16, mode: &str| {
        ShaderContextAction::FieldEdits(vec![
            PendingFieldEdit { path: flag_path.clone(), input: flags.to_string() },
            PendingFieldEdit { path: field_path.clone(), input: mode.to_owned() },
        ])
    };
    ShaderContextItem {
        label: "extern mode".to_owned(),
        disable: enabled.then(|| edits(current_flags & !BITMAP_FLAG_EXTERN, "0")),
        confirm_disable: true,
        action: edits(current_flags | BITMAP_FLAG_EXTERN, start),
    }
}

/// A Reach shader template's own `parameters[]` element for the parameter a
/// row shows: where its fields are read from, and its `bitmap flags`.
#[derive(Clone, Copy)]
pub(in crate::app) struct TemplateElement<'a> {
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) edit_prefix: &'a str,
    pub(in crate::app) index: usize,
    pub(in crate::app) flags: i16,
}

impl TemplateElement<'_> {
    /// The template's raw short for `field`, when its `bitmap flags` has
    /// `flag_bit`: a value the template claims.
    /// The template's raw short for `sampler`'s field, when it claims it.
    pub(in crate::app) fn claimed_sampler(&self, sampler: &BitmapSamplerOverride) -> Option<i16> {
        self.claimed(sampler.flag_bit, sampler.field)
    }

    fn claimed(&self, flag_bit: i16, field: &str) -> Option<i16> {
        if self.flags & flag_bit == 0 {
            return None;
        }
        shader_sampler_raw_index(self.tag, self.edit_prefix, Some(self.index), field)
    }
}

/// The value a new sampler override starts at, as Foundation's Override
/// Default writes it (`TagTemplateParameterPanel` through the native
/// `c_render_method_interface`): the template's own value when the
/// template's element has the field's flag bit, else the option's default,
/// and 10 for sharpen mode, which an option has no default for.
fn sampler_override_start(
    sampler: &BitmapSamplerOverride,
    parameter: &RenderMethodOptionParameter,
    template: Option<TemplateElement<'_>>,
) -> i16 {
    if let Some(value) = template.and_then(|template| template.claimed(sampler.flag_bit, sampler.field)) {
        return value;
    }
    match sampler.field {
        "bitmap filter mode" => parameter.default_filter_mode_index,
        "bitmap comparison function" => parameter.default_comparison_function.get() as i16,
        "bitmap sharpen mode" => BITMAP_SHARPEN_START,
        _ => parameter.default_address_mode_index,
    }
}

/// The sharpen mode Foundation gives a new override where the template does
/// not set one.
const BITMAP_SHARPEN_START: i16 = 10;

/// The extern mode a new extern override starts at, as Foundation writes it:
/// the template's when its element has the extern bit, else 0.
fn extern_mode_start(template: Option<TemplateElement<'_>>) -> i16 {
    template
        .and_then(|template| template.claimed(BITMAP_FLAG_EXTERN, "bitmap extern RTT mode"))
        .unwrap_or(0)
}

pub(in crate::app) struct BitmapSamplerOverride {
    menu_label: &'static str,
    field: &'static str,
    flag_bit: i16,
}

pub(in crate::app) const BITMAP_SAMPLER_OVERRIDES: &[BitmapSamplerOverride] = &[
    BitmapSamplerOverride {
        menu_label: "wrap mode",
        field: "bitmap address mode",
        flag_bit: BITMAP_FLAG_ADDRESS,
    },
    BitmapSamplerOverride {
        menu_label: "wrap mode x",
        field: "bitmap address mode x",
        flag_bit: BITMAP_FLAG_ADDRESS_X,
    },
    BitmapSamplerOverride {
        menu_label: "wrap mode y",
        field: "bitmap address mode y",
        flag_bit: BITMAP_FLAG_ADDRESS_Y,
    },
    BitmapSamplerOverride {
        menu_label: "filter mode",
        field: "bitmap filter mode",
        flag_bit: BITMAP_FLAG_FILTER,
    },
    BitmapSamplerOverride {
        menu_label: "sharpen mode",
        field: "bitmap sharpen mode",
        flag_bit: BITMAP_FLAG_SHARPEN,
    },
    BitmapSamplerOverride {
        menu_label: "comparison function",
        field: "bitmap comparison function",
        flag_bit: BITMAP_FLAG_COMPARISON,
    },
];

/// The edit that gives a bitmap parameter its own `sampler` field at `value`:
/// the field's bit set in `bitmap flags` (whose other bits are
/// `current_flags`) and the field written, on the shader's parameter
/// `param_index`, or on a new parameter holding `bitmap` (left empty without
/// one, which a template's bitmap then fills).
pub(in crate::app) fn sampler_override_action(
    sampler: &BitmapSamplerOverride,
    parameter: &RenderMethodOptionParameter,
    edit_prefix: &str,
    param_index: Option<usize>,
    current_flags: i16,
    value: i16,
    bitmap: Option<String>,
) -> ShaderContextAction {
    if let Some(pidx) = param_index {
        return ShaderContextAction::FieldEdits(vec![
            PendingFieldEdit {
                path: append_field_path(edit_prefix, &format!("parameters[{pidx}]/bitmap flags")),
                input: (current_flags | sampler.flag_bit).to_string(),
            },
            PendingFieldEdit {
                path: append_field_path(edit_prefix, &format!("parameters[{pidx}]/{}", sampler.field)),
                input: value.to_string(),
            },
        ]);
    }
    let mut initial_fields = Vec::new();
    if let Some(bitmap) = bitmap {
        initial_fields.push(ShaderParamInitialField { field: "bitmap".to_owned(), input: bitmap });
    }
    initial_fields.push(ShaderParamInitialField { field: "bitmap flags".to_owned(), input: sampler.flag_bit.to_string() });
    initial_fields.push(ShaderParamInitialField { field: sampler.field.to_owned(), input: value.to_string() });
    ShaderContextAction::ParameterOp(ShaderParamOp {
        parameters_block_path: append_field_path(edit_prefix, "parameters"),
        parameter_name: parameter.parameter_name.clone(),
        parameter_type: Some(shader_parameter_kind(parameter)),
        initial_fields,
        animated_parameters: Vec::new(),
    })
}

/// The part a template locks for a bitmap parameter's sampler `field`.
pub(in crate::app) fn sampler_field_part(field: &str) -> Option<blam_tags::render_method::LockedPart> {
    use blam_tags::render_method::LockedPart;
    Some(match field {
        "bitmap filter mode" => LockedPart::FilterMode,
        "bitmap address mode" => LockedPart::AddressMode,
        "bitmap address mode x" => LockedPart::AddressModeX,
        "bitmap address mode y" => LockedPart::AddressModeY,
        "bitmap sharpen mode" => LockedPart::SharpenMode,
        "bitmap extern RTT mode" => LockedPart::ExternMode,
        _ => return None,
    })
}

/// The sampler field a template locks as `part`, for the four a shader can
/// override through `bitmap flags`.
pub(in crate::app) fn bitmap_sampler_override(part: blam_tags::render_method::LockedPart) -> Option<&'static BitmapSamplerOverride> {
    use blam_tags::render_method::LockedPart;
    // By field: sharpen mode and Halo 3's comparison function share a bit.
    let field = match part {
        LockedPart::FilterMode => "bitmap filter mode",
        LockedPart::AddressMode => "bitmap address mode",
        LockedPart::AddressModeX => "bitmap address mode x",
        LockedPart::AddressModeY => "bitmap address mode y",
        LockedPart::SharpenMode => "bitmap sharpen mode",
        _ => return None,
    };
    BITMAP_SAMPLER_OVERRIDES.iter().find(|sampler| sampler.field == field)
}

pub(in crate::app) fn shader_bitmap_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
    tag: &TagFile,
    template: Option<TemplateElement<'_>>,
) -> ShaderGridRow {
    let value = instance
        .map(|param| param.bitmap_path.as_str())
        .filter(|path| !path.is_empty())
        .unwrap_or(parameter.default_bitmap_path.as_str());
    // The bitmap is shown WITH its .bitmap extension so the editor round-trips
    // the same string format as a normal tag-reference field.
    let display = bitmap_reference_text(value);
    let parameter_type = shader_parameter_kind(parameter);

    // Every optional argument stays in the menu so it can be toggled off again.
    // Without an element, the ones that create it leave its bitmap empty: an
    // empty bitmap is what lets the template's (or else the rmop default) fill
    // it, while writing the default path shown here would replace the
    // template's bitmap in the build.
    let context_menu = {
        let mut items = Vec::new();
        if let Some(pidx) = param_index {
            let animated_block_path = append_field_path(
                edit_prefix,
                &format!("parameters[{pidx}]/animated parameters"),
            );
            for &(kind, suffix, start) in BITMAP_TRANSFORM_TYPES {
                let existing: Vec<_> = instance.iter()
                    .flat_map(|inst| inst.animated_parameters.iter().enumerate())
                    .filter(|(_, animated)| animated.parameter_type.map(|ty| ty.get()) == Some(kind))
                    .collect();
                let default_bytes = blam_tags::tag_function::BlobFunction::new_constant(start).to_bytes();
                let confirm_disable = existing.iter().any(|(_, animated)| {
                    !animated.input_name.is_empty() || !animated.range_name.is_empty()
                        || animated.time_period_in_seconds != 0.0
                        || animated.function.as_ref().is_none_or(|function| function.to_bytes() != default_bytes)
                });
                items.push(ShaderContextItem {
                    label: suffix.replace('_', " "),
                    disable: (!existing.is_empty()).then(|| ShaderContextAction::BlockOps(
                        existing.iter().rev().map(|(index, _)| BlockOp {
                            path: animated_block_path.clone(),
                            kind: BlockOpKind::Delete(*index),
                        }).collect(),
                    )),
                    confirm_disable,
                    action: ShaderContextAction::AnimatedParameter(ShaderOp {
                        animated_block_path: animated_block_path.clone(),
                        output: FunctionOutput::RenderMethod(kind),
                        initial_function: constant_function_data(start),
                        wrapper_fields: Vec::new(),
                    }),
                });
            }
        } else {
            let parameters_block_path = append_field_path(edit_prefix, "parameters");
            for &(kind, suffix, start) in BITMAP_TRANSFORM_TYPES {
                items.push(ShaderContextItem {
                    label: suffix.replace('_', " "),
                    disable: None,
                    confirm_disable: false,
                    action: ShaderContextAction::ParameterOp(ShaderParamOp {
                        parameters_block_path: parameters_block_path.clone(),
                        parameter_name: parameter.parameter_name.clone(),
                        parameter_type: Some(parameter_type),
                        initial_fields: Vec::new(),
                        animated_parameters: vec![ShaderParamInitialAnimated {
                            output: FunctionOutput::RenderMethod(kind),
                            initial_function: constant_function_data(start),
                            wrapper_fields: Vec::new(),
                        }],
                    }),
                });
            }
        }
        let current_flags = instance.map(|inst| inst.bitmap_flags).unwrap_or(0);
        for sampler in BITMAP_SAMPLER_OVERRIDES {
            // Bit 0x20 is sharpen mode or comparison function by game:
            // offer the one this layout has.
            if sampler.flag_bit == BITMAP_FLAG_SHARPEN && !shader_parameters_have_field(tag, edit_prefix, sampler.field) {
                continue;
            }
            // The field is a plain short: it takes the mode's index. Its name
            // ("trilinear") does not parse as one.
            // An inactive short may be untouched zero backing, not an authored
            // mode. Turning an override off writes the option's own index back
            // (sharpen, which an option has no default for, 0); turning one on
            // starts where Foundation starts it (`sampler_override_start`).
            let initial_index = match sampler.field {
                "bitmap filter mode" => parameter.default_filter_mode_index,
                "bitmap comparison function" => parameter.default_comparison_function.get() as i16,
                "bitmap sharpen mode" => 0,
                _ => parameter.default_address_mode_index,
            };
            let initial_value = initial_index.to_string();
            let start_index = sampler_override_start(sampler, parameter, template);
            if let Some(pidx) = param_index {
                let flag_path =
                    append_field_path(edit_prefix, &format!("parameters[{pidx}]/bitmap flags"));
                let field_path = append_field_path(
                    edit_prefix,
                    &format!("parameters[{pidx}]/{}", sampler.field),
                );
                items.push(ShaderContextItem {
                    label: sampler.menu_label.to_owned(),
                    disable: (current_flags & sampler.flag_bit != 0).then(||
                        ShaderContextAction::FieldEdits(vec![
                            PendingFieldEdit {
                                path: flag_path.clone(),
                                input: (current_flags & !sampler.flag_bit).to_string(),
                            },
                            PendingFieldEdit { path: field_path.clone(), input: initial_value.clone() },
                        ])
                    ),
                    confirm_disable: shader_sampler_raw_index(tag, edit_prefix, param_index, sampler.field)
                        .is_some_and(|current| current != initial_index),
                    action: sampler_override_action(sampler, parameter, edit_prefix, param_index, current_flags, start_index, None),
                });
            } else {
                items.push(ShaderContextItem {
                    label: sampler.menu_label.to_owned(),
                    disable: None,
                    confirm_disable: false,
                    action: sampler_override_action(
                        sampler,
                        parameter,
                        edit_prefix,
                        None,
                        0,
                        start_index,
                        None,
                    ),
                });
            }
        }
        {
            let extern_start = extern_mode_start(template).to_string();
            if let Some(pidx) = param_index {
                let enabled = instance.is_some_and(|inst| inst.bitmap_extern_mode.is_some())
                    || current_flags & BITMAP_FLAG_EXTERN != 0;
                items.push(extern_mode_item(edit_prefix, pidx, current_flags, enabled, &extern_start));
            } else {
                items.push(ShaderContextItem {
                    label: "extern mode".to_owned(),
                    disable: None,
                    confirm_disable: false,
                    action: ShaderContextAction::ParameterOp(ShaderParamOp {
                        parameters_block_path: append_field_path(edit_prefix, "parameters"),
                        parameter_name: parameter.parameter_name.clone(),
                        parameter_type: Some(parameter_type),
                        initial_fields: vec![
                            ShaderParamInitialField {
                                field: "bitmap flags".to_owned(),
                                input: BITMAP_FLAG_EXTERN.to_string(),
                            },
                            ShaderParamInitialField {
                                field: "bitmap extern RTT mode".to_owned(),
                                input: extern_start,
                            },
                        ],
                        animated_parameters: Vec::new(),
                    }),
                });
            }
        }
        Some(ShaderContextMenu { items })
    };
    ShaderGridRow {
        label: parameter.parameter_name.clone(),
        default_cell: Some(ShaderGridCell {
            text: bitmap_reference_text(&parameter.default_bitmap_path),
            color: None,
            value: None,
        }),
        value_cell: ShaderGridCell {
            text: display.clone(),
            color: None,
            value: None,
        },
        parameter_type: Some(RowType::reference("bitmap")),
        is_overridden: instance.is_some(),
        function: None,
        edit: shader_param_field_path(edit_prefix, param_index, "bitmap")
            .map(|path| ShaderRowEdit {
                path: Some(path),
                current: display.clone(),
                kind: ShaderRowEditKind::BitmapRef {
                    group_tag: u32::from_be_bytes(*b"bitm"),
                    create: None,
                },
            })
            .or_else(|| {
                Some(ShaderRowEdit {
                    path: None,
                    current: display.clone(),
                    kind: ShaderRowEditKind::BitmapRef {
                        group_tag: u32::from_be_bytes(*b"bitm"),
                        create: Some(ShaderParamCreateTarget {
                            parameters_block_path: append_field_path(edit_prefix, "parameters"),
                            parameter_name: parameter.parameter_name.clone(),
                            parameter_type,
                            field: "bitmap",
                            seed: Vec::new(),
                        }),
                    },
                })
            }),
        context_menu,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

pub(in crate::app) fn shader_bitmap_expansion_rows(
    option: &RenderMethodOption,
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
    tag: &TagFile,
) -> Vec<ShaderGridRow> {
    let mut rows = Vec::new();
    let name = &parameter.parameter_name;
    // The option's own game's names: the lists differ by game, and a Reach
    // shader's filter 9 is a texture-array mode, not Halo 3's comparison one.
    let own_or = |names: &[String], fallback: fn() -> Arc<[String]>| -> Arc<[String]> {
        if names.is_empty() {
            fallback()
        } else {
            names.into()
        }
    };
    let filter_opts = own_or(&option.filter_mode_names, bitmap_filter_option_labels);
    let addr_opts = own_or(&option.address_mode_names, bitmap_address_option_labels);

    if let Some(instance) = instance {
        let flags = instance.bitmap_flags;
        if flags & BITMAP_FLAG_FILTER != 0 {
            rows.push(shader_sampler_enum_row(
                format!("{name}_filter_mode"),
                parameter.default_filter_mode_index,
                shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap filter mode")
                    .unwrap_or(instance.bitmap_filter_mode as i16),
                filter_opts,
                edit_prefix,
                param_index,
                "bitmap filter mode",
            ));
        }
        if flags & BITMAP_FLAG_ADDRESS != 0 {
            rows.push(shader_sampler_enum_row(
                format!("{name}_wrap_mode"),
                parameter.default_address_mode_index,
                shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap address mode")
                    .unwrap_or(instance.bitmap_address_mode as i16),
                addr_opts.clone(),
                edit_prefix,
                param_index,
                "bitmap address mode",
            ));
        }
        if flags & BITMAP_FLAG_ADDRESS_X != 0 {
            rows.push(shader_sampler_enum_row(
                format!("{name}_wrap_mode_x"),
                parameter.default_address_mode_index,
                shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap address mode x")
                    .unwrap_or(instance.bitmap_address_mode_x as i16),
                addr_opts.clone(),
                edit_prefix,
                param_index,
                "bitmap address mode x",
            ));
        }
        if flags & BITMAP_FLAG_ADDRESS_Y != 0 {
            rows.push(shader_sampler_enum_row(
                format!("{name}_wrap_mode_y"),
                parameter.default_address_mode_index,
                shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap address mode y")
                    .unwrap_or(instance.bitmap_address_mode_y as i16),
                addr_opts,
                edit_prefix,
                param_index,
                "bitmap address mode y",
            ));
        }
        // The element's `real` is the bitmap's image index (tool's bake takes
        // it as the bitmap index unless a frame index function replaces it).
        // Shown for every element, even at 0 (the first image), as Foundation
        // shows the element's `real`; a parameter with no element has none.
        let current = format_shader_float(instance.real_parameter);
        let mut row = shader_plain_value_row(format!("{name}_image_index"), "0".to_owned(), current.clone(), None);
        row.is_overridden = param_index.is_some();
        row.edit = shader_param_field_path(edit_prefix, param_index, "real").map(|path| ShaderRowEdit {
            path: Some(path),
            current,
            kind: ShaderRowEditKind::Int,
        });
        rows.push(row);
        if flags & BITMAP_FLAG_COMPARISON != 0 && shader_parameters_have_field(tag, edit_prefix, "bitmap comparison function") {
            rows.push(shader_sampler_enum_row(
                format!("{name}_comparison_function"),
                parameter.default_comparison_function.get() as i16,
                shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap comparison function")
                    .unwrap_or(instance.bitmap_comparison_function as i16),
                bitmap_comparison_option_labels(),
                edit_prefix,
                param_index,
                "bitmap comparison function",
            ));
        }
        if flags & BITMAP_FLAG_SHARPEN != 0 && shader_parameters_have_field(tag, edit_prefix, "bitmap sharpen mode") {
            let current = shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap sharpen mode")
                .unwrap_or(instance.bitmap_sharpen_mode);
            let mut row = shader_plain_value_row(format!("{name}_sharpen_mode"), "0".to_owned(), current.to_string(), None);
            row.part = sampler_field_part("bitmap sharpen mode");
            row.is_overridden = param_index.is_some();
            row.edit = shader_param_field_path(edit_prefix, param_index, "bitmap sharpen mode").map(|path| ShaderRowEdit {
                path: Some(path),
                current: current.to_string(),
                kind: ShaderRowEditKind::Int,
            });
            rows.push(row);
        }
        // The authored short, for two reasons. `RenderMethodBitmapExternMode` has
        // no discriminants, so `TextureCamera as i16` is 0 where the tag says 1: a
        // shader asking for the texture camera read back as the first label. And
        // the enum is `None` past `screen`, which hid the row entirely -- taking
        // with it the only place that value could be seen or corrected.
        let extern_mode =
            shader_sampler_raw_index(tag, edit_prefix, param_index, "bitmap extern RTT mode")
                // The strong enum as a fallback for a tag this walk cannot read
                // field by field, corrected to the value the tag holds.
                .or_else(|| instance.bitmap_extern_mode.map(|mode| mode as i16 + 1))
                .filter(|mode| *mode != 0);
        if let Some(mode) = extern_mode {
            rows.push(shader_sampler_enum_row(
                format!("{name}_extern_mode"),
                0,
                mode,
                bitmap_extern_mode_option_labels(),
                edit_prefix,
                param_index,
                "bitmap extern RTT mode",
            ));
        }
    }

    if let Some(instance) = instance {
        for (j, animated) in instance.animated_parameters.iter().enumerate() {
            let Some(function) = animated.function.clone() else {
                continue;
            };
            let kind = animated.parameter_type.map(|kind| kind.get());
            let suffix = match kind {
                Some(RenderMethodAnimatedParameterType::ScaleUniform) => "scale_uniform",
                Some(RenderMethodAnimatedParameterType::ScaleX) => "scale_x",
                Some(RenderMethodAnimatedParameterType::ScaleY) => "scale_y",
                Some(RenderMethodAnimatedParameterType::TranslationX) => "translation_x",
                Some(RenderMethodAnimatedParameterType::TranslationY) => "translation_y",
                Some(RenderMethodAnimatedParameterType::FrameIndex) => "frame_index",
                _ => continue,
            };
            let mut view = FunctionView::from_animated(animated, function.clone());
            if let Some(i) = param_index {
                view = view.with_edit(animated_param_paths(edit_prefix, i, j));
            }

            // Constant functions render as editable scalar rows (no graph
            // popup required by default). Non-constant curves stay orange.
            if let Some(const_val) = function.as_constant() {
                // The FunctionView is kept so the user can open the full
                // graph editor via the "f()" button in draw_shader_grid_row.
                let mut row = constant_function_scalar_row(
                    format!("{name}_{suffix}"),
                    bitmap_transform_default(kind, instance.real_parameter),
                    "animated scalar",
                    view,
                    const_val,
                );
                row.part = kind.map(blam_tags::render_method::LockedPart::Animated);
                rows.push(row);
            } else {
                let mut row = shader_function_grid_row(format!("{name}_{suffix}"), view);
                row.default_cell = Some(shader_default_number_cell(bitmap_transform_default(kind, instance.real_parameter)));
                row.part = kind.map(blam_tags::render_method::LockedPart::Animated);
                rows.push(row);
            }
        }
    }
    rows
}

/// The default a bitmap transform row shows: a scale is 1, a translation or
/// a frame index 0. Constant and curve rows share it, so both read alike.
/// What a bitmap transform draws with when the shader has no function for
/// it: 1 for a scale, the element's image index (`real`, which tool's bake
/// uses as the bitmap index) for the frame index, else 0.
fn bitmap_transform_default(kind: Option<RenderMethodAnimatedParameterType>, image_index: f32) -> f32 {
    match kind {
        Some(
            RenderMethodAnimatedParameterType::ScaleUniform
            | RenderMethodAnimatedParameterType::ScaleX
            | RenderMethodAnimatedParameterType::ScaleY,
        ) => 1.0,
        Some(RenderMethodAnimatedParameterType::FrameIndex) => image_index,
        _ => 0.0,
    }
}

pub(in crate::app) fn shader_scalar_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
) -> ShaderGridRow {
    // Look for an existing animated parameter (Value output).
    if let Some(inst) = instance {
        for (j, animated) in inst.animated_parameters.iter().enumerate() {
            if !matches!(
                animated.parameter_type.map(|kind| kind.get()),
                Some(RenderMethodAnimatedParameterType::Value)
            ) {
                continue;
            }
            let Some(function) = animated.function.clone() else {
                continue;
            };
            let mut view = FunctionView::from_animated(animated, function.clone());
            if let Some(i) = param_index {
                view = view.with_edit(animated_param_paths(edit_prefix, i, j));
            }
            // Constant animated scalar → editable FunctionScalar row.
            if let Some(const_val) = function.as_constant() {
                return constant_function_scalar_row(
                    parameter.parameter_name.clone(),
                    parameter.default_real_value,
                    "animated scalar",
                    view,
                    const_val,
                );
            } else {
                // Non-constant animated scalar → orange graph row.
                let mut row = shader_function_grid_row(parameter.parameter_name.clone(), view);
                row.default_cell = Some(shader_default_number_cell(parameter.default_real_value));
                return row;
            }
        }
    }

    let (slot, _) = compile_real_constant(parameter, instance);
    let current = format_shader_float(slot[0]);

    // Parameter has an instance entry — use the plain real field path.
    if let Some(path) = shader_param_field_path(edit_prefix, param_index, "real") {
        return ShaderGridRow {
            label: parameter.parameter_name.clone(),
            default_cell: Some(shader_default_number_cell(parameter.default_real_value)),
            value_cell: shader_value_cell(format!("value: {current}")),
            parameter_type: Some(RowType::plain("real")),
            is_overridden: true,
            function: None,
            edit: Some(ShaderRowEdit {
                path: Some(path),
                current,
                kind: ShaderRowEditKind::Scalar,
            }),
            context_menu: None,
            create_anim_op: None,
            constant_function_view: None,
            template: None,
            field_reset: None,
            range_control: Default::default(),
            part: None,
        };
    }

    // No instance entry yet — show a text box backed by a create-param op.
    let parameters_block_path = append_field_path(edit_prefix, "parameters");
    let edit = if !parameters_block_path.is_empty() {
        Some(ShaderRowEdit {
            path: None,
            current: exact_shader_float(parameter.default_real_value),
            kind: ShaderRowEditKind::CreateScalarParam {
                parameters_block_path,
                parameter_name: parameter.parameter_name.clone(),
                parameter_type: shader_parameter_kind(parameter),
                field: "real",
                seed: Vec::new(),
            },
        })
    } else {
        None
    };
    ShaderGridRow {
        label: parameter.parameter_name.clone(),
        default_cell: Some(shader_default_number_cell(parameter.default_real_value)),
        value_cell: shader_value_cell(format!("value: {current}")),
        parameter_type: Some(RowType::plain("real")),
        is_overridden: false,
        function: None,
        edit,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

pub(in crate::app) fn shader_int_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
) -> ShaderGridRow {
    let value = instance
        .map(|param| param.int_parameter)
        .unwrap_or(parameter.default_int_bool_value);
    let mut row = shader_plain_value_row(
        parameter.parameter_name.clone(),
        parameter.default_int_bool_value.to_string(),
        value.to_string(),
        Some(RowType::plain("integer")),
    );
    row.is_overridden = instance.is_some();
    // With no element yet, Override Default makes one, as the real and bool
    // rows do; without this the int was the one inherited row the grid, the
    // only place a shader's parameters are edited, could never override.
    row.edit = shader_param_field_path(edit_prefix, param_index, "int/bool")
        .map(|path| ShaderRowEdit {
            path: Some(path),
            current: value.to_string(),
            kind: ShaderRowEditKind::Int,
        })
        .or_else(|| {
            let parameters_block_path = append_field_path(edit_prefix, "parameters");
            (!parameters_block_path.is_empty()).then(|| ShaderRowEdit {
                path: None,
                current: value.to_string(),
                kind: ShaderRowEditKind::CreateScalarParam {
                    parameters_block_path,
                    parameter_name: parameter.parameter_name.clone(),
                    parameter_type: shader_parameter_kind(parameter),
                    field: "int/bool",
                    seed: Vec::new(),
                },
            })
        });
    row
}

pub(in crate::app) fn shader_bool_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
) -> ShaderGridRow {
    let raw = instance
        .map(|param| param.int_parameter)
        .unwrap_or(parameter.default_int_bool_value);
    let mut row = shader_plain_value_row(
        parameter.parameter_name.clone(),
        (parameter.default_int_bool_value != 0).to_string(),
        (raw != 0).to_string(),
        Some(RowType::plain("bool")),
    );
    row.is_overridden = instance.is_some();
    row.edit = shader_param_field_path(edit_prefix, param_index, "int/bool")
        .map(|path| ShaderRowEdit {
            path: Some(path),
            current: raw.to_string(),
            kind: ShaderRowEditKind::Bool { create: None },
        })
        .or_else(|| {
            Some(ShaderRowEdit {
                path: None,
                current: raw.to_string(),
                kind: ShaderRowEditKind::Bool {
                    create: Some(ShaderParamCreateTarget {
                        parameters_block_path: append_field_path(edit_prefix, "parameters"),
                        parameter_name: parameter.parameter_name.clone(),
                        parameter_type: shader_parameter_kind(parameter),
                        field: "int/bool",
                        seed: Vec::new(),
                    }),
                },
            })
        });
    row
}

pub(in crate::app) fn shader_color_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
) -> ShaderGridRow {
    let (slot, _) = compile_real_constant(parameter, instance);
    let is_argb_parameter = matches!(
        parameter.parameter_type.map(|kind| kind.get()),
        Some(RenderMethodParameterType::ArgbColor)
    );
    let default_color =
        material_color_from_argb(&parameter.parameter_name, parameter.default_color.0)
            .with_alpha_available(is_argb_parameter);
    // No game's render method parameter has a color field of its own, so
    // without a Color animation the shader's color is what the engine builds:
    // the rmop default, with a Color parameter's alpha forced to 1.
    let value_color = MaterialColorPopup::new(
        &parameter.parameter_name,
        slot[0],
        slot[1],
        slot[2],
        slot[3],
    )
    .with_alpha_available(is_argb_parameter);
    let default_function =
        default_shader_color_function_data(parameter.default_color.0, is_argb_parameter);
    let create_target = param_index
        .map(|pidx| {
            existing_shader_function_target(
                edit_prefix,
                pidx,
                RenderMethodAnimatedParameterType::Color,
            )
        })
        .unwrap_or_else(|| {
            new_shader_function_target(
                edit_prefix,
                &parameter.parameter_name,
                shader_parameter_kind(parameter),
                RenderMethodAnimatedParameterType::Color,
            )
        });
    let create_action = shader_function_action(&create_target, default_function);

    // If a Color animated parameter already exists, use that as the editable
    // backing. Editing the plain fallback color while function data is present
    // leaves Guerilla/the runtime reading the old animated value.
    if let Some(inst) = instance {
        for (j, animated) in inst.animated_parameters.iter().enumerate() {
            if !matches!(
                animated.parameter_type.map(|kind| kind.get()),
                Some(RenderMethodAnimatedParameterType::Color)
            ) {
                continue;
            }
            let Some(ref function) = animated.function else {
                continue;
            };
            let mut view = FunctionView::from_animated(animated, function.clone());
            if let Some(i) = param_index {
                view = view.with_edit(animated_param_paths(edit_prefix, i, j));
            }

            if let Some(mut rgba) = extract_constant_color(function) {
                // A `Color` function writes only red, green and blue; alpha
                // comes from the rmop default or an `Alpha` function, which
                // has its own `_alpha` row. So the swatch is opaque, whatever
                // the function's own alpha byte holds.
                rgba[3] = 1.0;
                // Constant 1-color: show as inline editable color swatch.
                let (data_path, block_path, block_index) = function_edit_target(&view);
                let color_val = MaterialColorPopup::new(
                    &parameter.parameter_name,
                    rgba[0],
                    rgba[1],
                    rgba[2],
                    rgba[3],
                )
                .with_alpha_available(false);
                let mut row = ShaderGridRow {
                    label: parameter.parameter_name.clone(),
                    default_cell: Some(ShaderGridCell {
                        text: "color: RGB".to_owned(),
                        color: Some(default_color),
                        value: None,
                    }),
                    value_cell: ShaderGridCell {
                        text: "color: RGB".to_owned(),
                        color: Some(color_val),
                        value: None,
                    },
                    parameter_type: Some(RowType::plain("color")),
                    is_overridden: true,
                    function: None,
                    edit: if data_path.is_empty() {
                        None
                    } else {
                        Some(ShaderRowEdit {
                            path: Some(data_path),
                            current: format!("{},{},{},{}", rgba[0], rgba[1], rgba[2], rgba[3]),
                            kind: ShaderRowEditKind::FunctionColor {
                                block_path,
                                block_index,
                            },
                        })
                    },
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
            } else {
                // Non-constant color animated param → orange graph row.
                let mut row = shader_function_grid_row(parameter.parameter_name.clone(), view);
                row.default_cell = Some(ShaderGridCell {
                    text: "color: RGB".to_owned(),
                    color: Some(default_color),
                    value: None,
                });
                return row;
            }
        }
    }

    // No Color animated parameter — show a solid color swatch. Clicking it
    // creates constant-color backing data; f()+ is available for users who
    // explicitly want to add/open function data.
    ShaderGridRow {
        label: parameter.parameter_name.clone(),
        default_cell: Some(ShaderGridCell {
            text: "color: RGB".to_owned(),
            color: Some(default_color),
            value: None,
        }),
        value_cell: ShaderGridCell {
            text: "color: RGB".to_owned(),
            color: Some(value_color),
            value: None,
        },
        parameter_type: Some(RowType::plain("color")),
        is_overridden: false,
        function: None,
        edit: Some(ShaderRowEdit {
            path: None,
            current: format!("{},{},{},{}", slot[0], slot[1], slot[2], slot[3]),
            kind: ShaderRowEditKind::CreateFunctionColor {
                target: create_target,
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

fn default_shader_color_function_data(argb: u32, is_argb_parameter: bool) -> Vec<u8> {
    let [r, g, b, a] = crate::core::color::unpack_argb(argb, crate::core::color::AlphaRule::AsStored);
    let function_alpha = if is_argb_parameter { a } else { 1.0 };
    constant_color_function_data(r, g, b, function_alpha)
}

pub(in crate::app) fn shader_alpha_row(
    parameter: &RenderMethodOptionParameter,
    instance: Option<&RenderMethodParameter>,
    edit_prefix: &str,
    param_index: Option<usize>,
) -> ShaderGridRow {
    let (slot, _) = compile_real_constant(parameter, instance);
    // The default as the engine builds it: a Color parameter's alpha is
    // forced to 1, whatever byte its default stores; an ARGB color's is that
    // byte.
    let default_alpha = compile_real_constant(parameter, None).0[3];
    let current_alpha = slot[3];
    if let Some(inst) = instance {
        for (j, animated) in inst.animated_parameters.iter().enumerate() {
            if !matches!(
                animated.parameter_type.map(|kind| kind.get()),
                Some(RenderMethodAnimatedParameterType::Alpha)
            ) {
                continue;
            }
            let Some(function) = animated.function.clone() else {
                continue;
            };
            let mut view = FunctionView::from_animated(animated, function.clone());
            if let Some(i) = param_index {
                view = view.with_edit(animated_param_paths(edit_prefix, i, j));
            }
            if let Some(const_val) = function.as_constant() {
                let mut row = constant_function_scalar_row(
                    format!("{}_alpha", parameter.parameter_name),
                    default_alpha,
                    "alpha",
                    view,
                    const_val,
                );
                row.part = Some(ALPHA_PART);
                return row;
            }
            let mut row =
                shader_function_grid_row(format!("{}_alpha", parameter.parameter_name), view);
            row.default_cell = Some(shader_default_number_cell(default_alpha));
            row.part = Some(ALPHA_PART);
            return row;
        }
    }
    let create_target = param_index
        .map(|pidx| {
            existing_shader_function_target(
                edit_prefix,
                pidx,
                RenderMethodAnimatedParameterType::Alpha,
            )
        })
        .unwrap_or_else(|| {
            new_shader_function_target(
                edit_prefix,
                &parameter.parameter_name,
                shader_parameter_kind(parameter),
                RenderMethodAnimatedParameterType::Alpha,
            )
        });
    ShaderGridRow {
        label: format!("{}_alpha", parameter.parameter_name),
        default_cell: Some(shader_default_number_cell(default_alpha)),
        value_cell: shader_value_cell(format!("value: {}", format_shader_float(current_alpha))),
        parameter_type: Some(RowType::plain("alpha")),
        is_overridden: instance.is_some(),
        function: None,
        edit: Some(ShaderRowEdit {
            path: None,
            current: exact_shader_float(current_alpha),
            kind: ShaderRowEditKind::CreateFunctionScalar {
                target: create_target,
            },
        }),
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: Some(ALPHA_PART),
    }
}

/// The part a template locks for a colour's alpha row.
const ALPHA_PART: blam_tags::render_method::LockedPart =
    blam_tags::render_method::LockedPart::Animated(RenderMethodAnimatedParameterType::Alpha);

pub(in crate::app) fn shader_option_value_row(
    label: String,
    default: String,
    value: String,
) -> ShaderGridRow {
    shader_plain_value_row(
        label,
        default,
        value,
        Some(RowType::plain("option")),
    )
}

pub(in crate::app) fn shader_int_value_row(
    label: String,
    default: String,
    value: String,
    path: String,
) -> ShaderGridRow {
    let mut row = shader_plain_value_row(
        label,
        default,
        value.clone(),
        Some(RowType::plain("integer")),
    );
    if !path.is_empty() {
        row.edit = Some(ShaderRowEdit {
            path: Some(path),
            current: value,
            kind: ShaderRowEditKind::Int,
        });
    }
    row
}

/// Resolve an enum value to its position in a display-option list by name,
/// so the UI selects/pre-fills by the schema name rather than the raw wire
/// integer. Falls back to 0 when the name isn't in the list.
pub(in crate::app) fn option_index_for_name(options: &[String], name: &str) -> usize {
    options
        .iter()
        .position(|opt| opt.eq_ignore_ascii_case(name))
        .unwrap_or(0)
}

/// An enum row. `current` is the stored value as it is: one that names no
/// option (past the list, or negative such as NONE) shows as its number
/// rather than as some option's name.
pub(in crate::app) fn shader_enum_value_row(
    label: String,
    default: String,
    current: i64,
    options: Arc<[String]>,
    path: String,
) -> ShaderGridRow {
    let shown = usize::try_from(current)
        .ok()
        .and_then(|index| options.get(index))
        .cloned()
        .unwrap_or_else(|| current.to_string());
    let mut row = shader_option_value_row(label, default, shown);
    if !path.is_empty() {
        row.edit = Some(ShaderRowEdit {
            path: Some(path),
            current: current.to_string(),
            kind: ShaderRowEditKind::Enum(options),
        });
    }
    row
}

/// Sampler-state filter modes (Guerilla `off_14143B738` order).
///
/// Built once and shared by every row that offers them.
pub(in crate::app) fn bitmap_filter_option_labels() -> Arc<[String]> {
    static LABELS: std::sync::LazyLock<Arc<[String]>> = std::sync::LazyLock::new(|| {
    [
        "trilinear",
        "point",
        "bilinear",
        "anisotropic (1)",
        "anisotropic (2) expensive",
        "anisotropic (3) expensive",
        "anisotropic (4) expensive",
        "lightprobe texture array",
        "comparison point",
        "comparison bilinear",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
    });
    LABELS.clone()
}

/// Sampler-state address/wrap modes (Guerilla `off_14143B858` order).
pub(in crate::app) fn bitmap_address_option_labels() -> Arc<[String]> {
    static LABELS: std::sync::LazyLock<Arc<[String]>> = std::sync::LazyLock::new(|| {
        ["wrap", "clamp", "mirror", "black border"].iter().map(|s| s.to_string()).collect()
    });
    LABELS.clone()
}

/// [`RenderMethodBitmapExternMode`] as the grid spells it.
///
/// A total match, so a mode added to the engine has to be named here before this
/// crate builds again.
fn bitmap_extern_mode_label(mode: blam_tags::render_method::RenderMethodBitmapExternMode) -> &'static str {
    match mode {
        blam_tags::render_method::RenderMethodBitmapExternMode::TextureCamera => "texture camera",
        blam_tags::render_method::RenderMethodBitmapExternMode::TextureCameraZ => "texture camera z",
        blam_tags::render_method::RenderMethodBitmapExternMode::Mirror => "mirror",
        blam_tags::render_method::RenderMethodBitmapExternMode::Refraction => "refraction",
        blam_tags::render_method::RenderMethodBitmapExternMode::Scope => "scope",
        blam_tags::render_method::RenderMethodBitmapExternMode::Screen => "screen",
    }
}

/// The `bitmap extern RTT mode` dropdown, indexed by the value written to the tag:
/// entry 0 is `nothing`, which is what the engine reports for 0 and for anything
/// out of range. Built from the engine's own `from_index`, so the labels cannot
/// drift from the numbering.
///
/// This is not the `RenderMethodExtern` list -- the *source* externs, of which the
/// engine notes these modes are a separate enumeration whose indices they are not.
/// The row used to offer those fifty names for a field that takes seven values, so
/// a shader asking for the texture camera (wire 1) read back as `none`, and picking
/// any name wrote a number with a different meaning (the audit's WP06b-01). The
/// source-extern list itself is gone with this: nothing else ever read it, and if a
/// row needs it, `RenderMethodExtern` carries a name for every variant.
pub(in crate::app) fn bitmap_extern_mode_option_labels() -> Arc<[String]> {
    static LABELS: std::sync::LazyLock<Arc<[String]>> = std::sync::LazyLock::new(|| {
        std::iter::once("nothing".to_owned())
            .chain(
                (1..=i128::from(i16::MAX))
                    .filter_map(blam_tags::render_method::RenderMethodBitmapExternMode::from_index)
                    .map(|mode| bitmap_extern_mode_label(mode).to_owned()),
            )
            .collect()
    });
    LABELS.clone()
}

fn shader_sampler_raw_index(tag: &TagFile, edit_prefix: &str, param_index: Option<usize>, field: &str) -> Option<i16> {
    let path = append_field_path(edit_prefix, &format!("parameters[{}]", param_index?));
    // RenderMethod's strong enums are renderer-facing and map unknown/later-
    // engine values to zero. Editors must retain the authored short instead.
    tag.root().descend(&path)?.read_int_any(field)?.try_into().ok()
}

/// A bitmap sampler sub-row backed by an enum dropdown (filter / wrap modes).
/// The underlying tag field is a plain short integer, so the dropdown writes
/// the selected option index.
pub(in crate::app) fn shader_sampler_enum_row(
    label: String,
    default_index: i16,
    current_index: i16,
    options: Arc<[String]>,
    edit_prefix: &str,
    param_index: Option<usize>,
    field: &str,
) -> ShaderGridRow {
    let default_label = options
        .get(usize::try_from(default_index).unwrap_or(usize::MAX))
        .cloned()
        .unwrap_or_else(|| default_index.to_string());
    let current_label = options
        .get(usize::try_from(current_index).unwrap_or(usize::MAX))
        .cloned()
        .unwrap_or_else(|| current_index.to_string());
    let mut row = shader_option_value_row(label, default_label, current_label);
    row.part = sampler_field_part(field);
    row.is_overridden = param_index.is_some();
    row.edit = shader_param_field_path(edit_prefix, param_index, field).map(|path| ShaderRowEdit {
        path: Some(path),
        current: current_index.to_string(),
        kind: ShaderRowEditKind::Enum(options),
    });
    row
}

pub(in crate::app) fn shader_plain_value_row(
    label: String,
    default: String,
    value: String,
    parameter_type: Option<RowType>,
) -> ShaderGridRow {
    ShaderGridRow {
        label,
        default_cell: Some(ShaderGridCell {
            text: default,
            color: None,
            value: None,
        }),
        value_cell: ShaderGridCell {
            text: value,
            color: None,
            value: None,
        },
        parameter_type,
        is_overridden: false,
        function: None,
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

pub(in crate::app) fn shader_function_grid_row(
    label: String,
    function: FunctionView,
) -> ShaderGridRow {
    ShaderGridRow {
        label,
        default_cell: Some(ShaderGridCell {
            text: "value: 1.00".to_owned(),
            color: None,
            value: None,
        }),
        value_cell: ShaderGridCell {
            text: shader_function_grid_text(&function.function),
            color: None,
            value: None,
        },
        parameter_type: Some(RowType::plain("function")),
        is_overridden: true,
        function: Some(function),
        edit: None,
        context_menu: None,
        create_anim_op: None,
        constant_function_view: None,
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

/// Where a function view's edits land: its `data` field path (empty when it
/// has none) and its function block path and index.
fn function_edit_target(view: &FunctionView) -> (String, String, usize) {
    let data_path = view
        .edit
        .as_ref()
        .and_then(|e| e.data.data_field_path().map(str::to_owned))
        .unwrap_or_default();
    let (block_path, block_index) = match view.edit.as_ref() {
        Some(e) => (e.block_path.clone(), e.block_index),
        None => (String::new(), 0),
    };
    (data_path, block_path, block_index)
}

/// A constant animated function drawn as an editable scalar row holding
/// `value`, with `view` kept for the full graph editor.
fn constant_function_scalar_row(
    label: String,
    default_value: f32,
    parameter_type: &'static str,
    view: FunctionView,
    value: f32,
) -> ShaderGridRow {
    let (data_path, block_path, block_index) = function_edit_target(&view);
    let current = format_shader_float(value);
    ShaderGridRow {
        label,
        default_cell: Some(shader_default_number_cell(default_value)),
        value_cell: shader_value_cell(format!("value: {current}")),
        parameter_type: Some(RowType::plain(parameter_type)),
        is_overridden: true,
        function: None,
        edit: if data_path.is_empty() {
            None
        } else {
            Some(ShaderRowEdit {
                path: Some(data_path),
                current,
                kind: ShaderRowEditKind::FunctionScalar {
                    block_path,
                    block_index,
                },
            })
        },
        context_menu: None,
        create_anim_op: None,
        constant_function_view: Some(view),
        template: None,
        field_reset: None,
        range_control: Default::default(),
        part: None,
    }
}

pub(in crate::app) fn shader_value_cell(text: String) -> ShaderGridCell {
    ShaderGridCell {
        text,
        color: None,
        value: None,
    }
}

pub(in crate::app) fn shader_default_value_cell(text: String) -> ShaderGridCell {
    ShaderGridCell {
        text,
        color: None,
        value: None,
    }
}

/// A default cell showing `value` as `value: <4 decimals>` and keeping the
/// exact number, which reset writes back unrounded.
pub(in crate::app) fn shader_default_number_cell(value: f32) -> ShaderGridCell {
    ShaderGridCell {
        text: format!("value: {}", format_shader_float(value)),
        color: None,
        value: Some(value),
    }
}

pub(in crate::app) fn material_color_from_argb(title: &str, argb: u32) -> MaterialColorPopup {
    let [r, g, b, a] = crate::core::color::unpack_argb(argb, crate::core::color::AlphaRule::ZeroIsOpaque);
    MaterialColorPopup::new(title, r, g, b, a)
}

/// A bitmap path as the shader grid writes it in every cell and edit box:
/// with its `.bitmap` extension, or `NONE`.
fn bitmap_reference_text(path: &str) -> String {
    if path.is_empty() { "NONE".to_owned() } else { format!("{path}.bitmap") }
}

pub(in crate::app) fn none_if_empty(value: &str) -> String {
    if value.is_empty() {
        "NONE".to_owned()
    } else {
        value.to_owned()
    }
}

/// `value` as the text an override is created from: every digit it needs to
/// read back as the same `f32`. [`format_shader_float`]'s four decimals are
/// for showing; written back, they turned a default of 0.00004 into 0 and an
/// alpha of 128/255 into 0.502. A whole number keeps its `.0`, as
/// [`format_shader_float`] shows it, so the box reads the same either way.
pub(in crate::app) fn exact_shader_float(value: f32) -> String {
    let mut text = format!("{value}");
    if value.is_finite() && !text.contains('.') {
        text.push_str(".0");
    }
    text
}

pub(in crate::app) fn format_shader_float(value: f32) -> String {
    let mut text = format!("{value:.4}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.push('0');
    }
    text
}

/// A periodic or transition function's name from its index, or the index
/// itself when it is past the names the table has.
fn function_name(names: &[&str], index: i64) -> String {
    usize::try_from(index)
        .ok()
        .and_then(|index| names.get(index))
        .map_or_else(|| index.to_string(), |name| (*name).to_owned())
}

pub(in crate::app) fn shader_function_grid_text(function: &TagFunction) -> String {
    if function.color_graph_type() != ColorGraphType::Scalar {
        let color = function.evaluate_color(0.0, 0.0);
        let prefix = if function.is_constant() {
            "color"
        } else {
            "function color"
        };
        return format!(
            "{prefix}: RGB sc#1, {}, {}, {}",
            format_pc_float(color.red),
            format_pc_float(color.green),
            format_pc_float(color.blue)
        );
    }

    if let Some(value) = function.as_constant() {
        return format!("value: {}", format_shader_float(value));
    }

    let Some(blob) = function.as_blob() else {
        return format!(
            "{:?}: {}",
            function.function_type(),
            function_sample_summary(function)
        );
    };
    let header = blob.header();
    match blob.curve() {
        FunctionCurve::Identity => format!("identity: {}", function_sample_summary(function)),
        FunctionCurve::Constant => {
            if header.flags.is_ranged() {
                format!(
                    "range value: {} to {}",
                    format_shader_float(header.clamp_range_min()),
                    format_shader_float(header.clamp_range_max())
                )
            } else {
                format!("value: {}", format_shader_float(header.clamp_range_min()))
            }
        }
        FunctionCurve::Transition(compact) => format!(
            "transition {}: {}",
            function_name(&blam_tags::tag_function::h2::TRANSITION_FUNCTION_NAMES, i64::from(compact.function_index)),
            function_sample_summary(function)
        ),
        FunctionCurve::Periodic(compact) => format!(
            "periodic {} freq {} phase {}: {}",
            function_name(&blam_tags::tag_function::editor::PERIODIC_FUNCTIONS, i64::from(compact.function_index)),
            format_shader_float(compact.frequency),
            format_shader_float(compact.phase),
            function_sample_summary(function)
        ),
        FunctionCurve::Linear(compact) => format!(
            "linear: {}*x + {} ({})",
            format_shader_float(compact.slope),
            format_shader_float(compact.offset),
            function_sample_summary(function)
        ),
        FunctionCurve::LinearKey(compact) => {
            format!("curve: {}", function_points_summary(&compact.graph_points))
        }
        FunctionCurve::Spline(compact) => format!(
            "spline: {}, {}, {}, {} ({})",
            format_shader_float(compact.i),
            format_shader_float(compact.j),
            format_shader_float(compact.k),
            format_shader_float(compact.l),
            function_sample_summary(function)
        ),
        FunctionCurve::Spline2(compact) => format!(
            "spline2: x {} width {} bias {} ({})",
            format_shader_float(compact.left_x),
            format_shader_float(compact.width),
            format_shader_float(compact.bias),
            function_sample_summary(function)
        ),
        FunctionCurve::MultiSpline(compact) => format!(
            "multi-part curve: {} segment{} ({})",
            compact.parts.len(),
            if compact.parts.len() == 1 { "" } else { "s" },
            function_sample_summary(function)
        ),
        FunctionCurve::Exponent(compact) => format!(
            "exponent: {} to {}, pow {} ({})",
            format_shader_float(compact.amplitude_min),
            format_shader_float(compact.amplitude_max),
            format_shader_float(compact.exponent),
            function_sample_summary(function)
        ),
        // `raw` is the unparsed compact alone, without the header.
        FunctionCurve::Unparsed(raw) => format!(
            "{:?}: {} bytes",
            blob.function_type(),
            raw.len()
        ),
    }
}

pub(in crate::app) fn function_sample_summary(function: &TagFunction) -> String {
    let low = function.evaluate(0.0, 0.0);
    let mid = function.evaluate(0.5, 0.5);
    let high = function.evaluate(1.0, 1.0);
    if (low - mid).abs() < 0.0001 && (mid - high).abs() < 0.0001 {
        format_shader_float(low)
    } else {
        format!(
            "{} -> {} -> {}",
            format_shader_float(low),
            format_shader_float(mid),
            format_shader_float(high)
        )
    }
}

pub(in crate::app) fn function_points_summary(points: &[(f32, f32); 4]) -> String {
    points
        .iter()
        .map(|(x, y)| format!("({}, {})", format_shader_float(*x), format_shader_float(*y)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bit 0x20 of `bitmap flags` is Halo 3's comparison function and later
    /// games' sharpen mode: a template's sharpen lock finds the sharpen
    /// field, and Halo 3's function is offered by the engine's names.
    #[test]
    fn the_shared_sampler_bit_is_told_apart_by_field() {
        use blam_tags::render_method::LockedPart;
        let sharpen = bitmap_sampler_override(LockedPart::SharpenMode).expect("sharpen mode is a sampler override");
        assert_eq!(sharpen.field, "bitmap sharpen mode");
        assert!(BITMAP_SAMPLER_OVERRIDES.iter().any(|sampler| sampler.field == "bitmap comparison function"));
        let labels = bitmap_comparison_option_labels();
        assert_eq!(labels.len(), 8);
        assert_eq!((labels[0].as_str(), labels[3].as_str(), labels[7].as_str()), ("never", "less equal", "always"));
    }

    /// An override created from a row's default starts from the default
    /// itself, not from its four-decimal display.
    #[test]
    fn an_override_starts_from_the_exact_default() {
        for value in [0.00004_f32, 1_234.567_9, 128.0 / 255.0] {
            assert_eq!(exact_shader_float(value).parse::<f32>().unwrap(), value);
        }
        assert_ne!(format_shader_float(128.0 / 255.0).parse::<f32>().unwrap(), 128.0 / 255.0);
        assert_eq!((exact_shader_float(1.0), exact_shader_float(-2.0)), ("1.0".to_owned(), "-2.0".to_owned()));
    }

    #[test]
    fn a_bitmap_rows_default_and_value_name_the_reference_alike() {
        assert_eq!(bitmap_reference_text(r"shaders\default_bitmaps\gray_50"), r"shaders\default_bitmaps\gray_50.bitmap");
        assert_eq!(bitmap_reference_text(""), "NONE");
    }

    /// A bitmap transform's default reads the same on a constant row and a
    /// curve row: 1 for every scale, 0 otherwise, in the grid's number format.
    #[test]
    fn an_enum_value_naming_no_option_shows_as_its_number() {
        let options = vec!["first".to_owned(), "second".to_owned()];
        let none = shader_enum_value_row("e".to_owned(), String::new(), -1, options.clone().into(), String::new());
        assert_eq!(none.value_cell.text, shader_option_value_row(String::new(), String::new(), "-1".to_owned()).value_cell.text);
        let second = shader_enum_value_row("e".to_owned(), String::new(), 1, options.into(), String::new());
        assert_eq!(second.value_cell.text, shader_option_value_row(String::new(), String::new(), "second".to_owned()).value_cell.text);
    }

    fn color_parameter(kind: blam_tags::render_method::RenderMethodParameterType) -> RenderMethodOptionParameter {
        use blam_tags::render_method::{BitmapAddressMode, BitmapComparisonFunction, BitmapFilterMode};
        RenderMethodOptionParameter {
            parameter_name: "tint".to_owned(),
            parameter_type: Some(blam_tags::Enum::from_variant(kind)),
            source_extern: None,
            default_bitmap_path: String::new(),
            default_real_value: 0.0,
            default_int_bool_value: 0,
            flags: 0,
            default_filter_mode: blam_tags::Enum::from_variant(BitmapFilterMode::Trilinear),
            default_comparison_function: blam_tags::Enum::from_variant(BitmapComparisonFunction::Never),
            default_address_mode: blam_tags::Enum::from_variant(BitmapAddressMode::Wrap),
            default_filter_mode_index: 0,
            default_address_mode_index: 0,
            anisotropy_amount: 0,
            // Red, with an alpha byte of 0.
            default_color: blam_tags::math::ArgbColor(0x00FF_0000),
            default_bitmap_scale: 1.0,
            help_text: String::new(),
        }
    }

    /// A Color parameter's alpha defaults to 1, as the engine forces it,
    /// even when its stored default color's alpha byte is 0.
    #[test]
    fn a_color_parameters_alpha_default_follows_the_engine() {
        use blam_tags::render_method::RenderMethodParameterType;
        let default_text = |kind| {
            shader_alpha_row(&color_parameter(kind), None, "", None).default_cell.map(|cell| cell.text)
        };
        assert_eq!(default_text(RenderMethodParameterType::Color), Some(format!("value: {}", format_shader_float(1.0))));
        assert_eq!(default_text(RenderMethodParameterType::ArgbColor), Some(format!("value: {}", format_shader_float(0.0))));
    }

    /// A shader with its own element for a color parameter, but no Color
    /// animation, shows the color the engine builds (the default), not the
    /// black of a color field no render method has.
    #[test]
    fn a_color_parameter_element_without_an_animation_shows_the_built_color() {
        use blam_tags::render_method::RenderMethodParameterType;
        let parameter = color_parameter(RenderMethodParameterType::Color);
        let own = RenderMethodParameter { parameter_name: "tint".to_owned(), ..Default::default() };
        let swatch = |row: ShaderGridRow| row.value_cell.color.map(|color| color.sc_hex);
        assert_eq!(
            swatch(shader_color_row(&parameter, Some(&own), "", Some(0))),
            swatch(shader_color_row(&parameter, None, "", None)),
        );
    }

    #[test]
    fn a_periodic_function_is_named_and_an_unknown_index_kept_as_a_number() {
        let names = blam_tags::tag_function::editor::PERIODIC_FUNCTIONS;
        assert_eq!(function_name(&names, 2), "cosine");
        assert_eq!(function_name(&names, 40), "40");
    }

    #[test]
    fn bitmap_transform_defaults_are_one_for_scales_and_zero_otherwise() {
        use RenderMethodAnimatedParameterType as Kind;
        for kind in [Kind::ScaleUniform, Kind::ScaleX, Kind::ScaleY] {
            assert_eq!(bitmap_transform_default(Some(kind), 3.0), 1.0);
        }
        for kind in [Kind::TranslationX, Kind::TranslationY, Kind::FrameIndex] {
            assert_eq!(bitmap_transform_default(Some(kind), 0.0), 0.0);
        }
        // Without its function the frame index is the element's image index.
        assert_eq!(bitmap_transform_default(Some(Kind::FrameIndex), 3.0), 3.0);
    }

    /// The extern mode only applies with its `bitmap flags` bit: turning it
    /// on sets the bit with the field, and turning it off clears both, other
    /// bits kept.
    #[test]
    fn extern_mode_sets_and_clears_its_flag_with_the_field() {
        let inputs = |action: &ShaderContextAction| match action {
            ShaderContextAction::FieldEdits(edits) => {
                edits.iter().map(|edit| (edit.path.clone(), edit.input.clone())).collect::<Vec<_>>()
            }
            _ => panic!("field edits"),
        };
        let off = extern_mode_item("", 2, 0x03, false, "0");
        assert!(off.disable.is_none());
        assert_eq!(inputs(&off.action), vec![
            ("parameters[2]/bitmap flags".to_owned(), "19".to_owned()),
            ("parameters[2]/bitmap extern RTT mode".to_owned(), "0".to_owned()),
        ]);
        let on = extern_mode_item("", 2, 0x13, true, "0");
        assert_eq!(inputs(on.disable.as_ref().unwrap()), vec![
            ("parameters[2]/bitmap flags".to_owned(), "3".to_owned()),
            ("parameters[2]/bitmap extern RTT mode".to_owned(), "0".to_owned()),
        ]);
    }
    use crate::app::editor::{
        constant_color_function_hex, extract_constant_color, shader_function_grid_text,
    };

    /// A new sampler or extern override starts where Foundation's Override
    /// Default starts it: at the template's own value when the template's
    /// element has that flag bit, else at the option's default, with sharpen
    /// 10 and extern 0. A template element without the bit is not consulted.
    #[test]
    fn new_sampler_overrides_start_at_the_templates_value_or_the_option_default() {
        let defs = crate::core::test_kits::definitions();
        let mut rmop = TagFile::new(defs.join("haloreach_mcc/render_method_option.json")).unwrap();
        add_block_element(&mut rmop, "parameters").unwrap();
        set(&mut rmop, "parameters[0]/parameter name", "base_map");
        set(&mut rmop, "parameters[0]/parameter type", "bitmap");
        set(&mut rmop, "parameters[0]/default address mode", "mirroronce");
        let option = RenderMethodOption::from_tag(&rmop).unwrap();
        let parameter = &option.parameters[0];
        let sampler = |field: &str| BITMAP_SAMPLER_OVERRIDES.iter().find(|sampler| sampler.field == field).unwrap();

        assert_eq!(sampler_override_start(sampler("bitmap sharpen mode"), parameter, None), 10);
        assert_eq!(sampler_override_start(sampler("bitmap address mode"), parameter, None), parameter.default_address_mode_index);
        assert_eq!(extern_mode_start(None), 0);

        let mut template = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        let prefix = render_method_edit_prefix(&template);
        let parameters = append_field_path(&prefix, "parameters");
        add_block_element(&mut template, &parameters).unwrap();
        for (field, value) in [
            ("parameter name", "base_map"),
            ("parameter type", "bitmap"),
            // Address mode and extern claimed; sharpen written but unclaimed.
            ("bitmap flags", &(BITMAP_FLAG_ADDRESS | BITMAP_FLAG_EXTERN).to_string()),
            ("bitmap address mode", "2"),
            ("bitmap extern RTT mode", "3"),
            ("bitmap sharpen mode", "4"),
        ] {
            set(&mut template, &format!("{parameters}[0]/{field}"), value);
        }
        let method = RenderMethod::from_tag(&template).unwrap();
        let element = TemplateElement { tag: &template, edit_prefix: &prefix, index: 0, flags: method.parameters[0].bitmap_flags };
        assert_eq!(sampler_override_start(sampler("bitmap address mode"), parameter, Some(element)), 2);
        assert_eq!(extern_mode_start(Some(element)), 3);
        // The disagreeing case: a value the template writes without its bit.
        assert_eq!(sampler_override_start(sampler("bitmap sharpen mode"), parameter, Some(element)), 10);

        // The menu on a bitmap the shader has no element for writes them.
        let shader = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        let row = shader_bitmap_row(parameter, None, &prefix, None, &shader, Some(element));
        let written = |label: &str, field: &str| {
            let item = row.context_menu.as_ref().unwrap().items.iter().find(|item| item.label == label).unwrap();
            let ShaderContextAction::ParameterOp(op) = &item.action else { panic!("{label} creates the element") };
            op.initial_fields.iter().find(|initial| initial.field == field).map(|initial| initial.input.clone())
        };
        assert_eq!(written("wrap mode", "bitmap address mode").as_deref(), Some("2"));
        assert_eq!(written("extern mode", "bitmap extern RTT mode").as_deref(), Some("3"));
    }

    /// Adding a transform, sampler mode or extern mode to a bitmap the shader
    /// has no element for creates the element with an empty bitmap, so the
    /// template's bitmap (or else the option's default) still applies.
    #[test]
    fn creating_a_bitmap_element_from_its_menu_leaves_the_bitmap_empty() {
        let defs = crate::core::test_kits::definitions();
        let mut rmop = TagFile::new(defs.join("haloreach_mcc/render_method_option.json")).unwrap();
        add_block_element(&mut rmop, "parameters").unwrap();
        set(&mut rmop, "parameters[0]/parameter name", "base_map");
        set(&mut rmop, "parameters[0]/parameter type", "bitmap");
        set(&mut rmop, "parameters[0]/default bitmap", "shaders\\default_bitmaps\\bitmaps\\gray_50_percent.bitmap");
        let option = RenderMethodOption::from_tag(&rmop).unwrap();
        assert!(!option.parameters[0].default_bitmap_path.is_empty(), "the option names a default");
        let shader = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        let prefix = render_method_edit_prefix(&shader);
        let row = shader_bitmap_row(&option.parameters[0], None, &prefix, None, &shader, None);
        let menu = row.context_menu.as_ref().unwrap();
        let mut creates = 0;
        for item in &menu.items {
            if let ShaderContextAction::ParameterOp(op) = &item.action {
                creates += 1;
                assert!(
                    !op.initial_fields.iter().any(|field| field.field == "bitmap"),
                    "{} writes a bitmap into the new element",
                    item.label
                );
            }
        }
        assert!(creates > 0);
    }
    use crate::core::document::apply::{add_block_element, apply_field_edit};
    use crate::core::document::value::decode_hex;

    fn set(tag: &mut TagFile, path: &str, value: &str) {
        apply_field_edit(tag, path, value).unwrap_or_else(|error| panic!("{path}: {error}"));
    }

    /// A Reach shader's sampler modes are named from Reach's own lists, which
    /// differ from Halo 3's: filter 9 is `texture array quadanisotropic (2)`
    /// (Halo 3's comparison bilinear) and address 4 is `mirroronce` (Halo 3
    /// has no fifth). An override starts at the option's default as the
    /// index the short field holds, where it used to be handed the default's
    /// name.
    #[test]
    fn reach_sampler_modes_are_named_from_reach_lists() {
        let defs = crate::core::test_kits::definitions();
        let mut rmop = TagFile::new(defs.join("haloreach_mcc/render_method_option.json")).unwrap();
        add_block_element(&mut rmop, "parameters").unwrap();
        set(&mut rmop, "parameters[0]/parameter name", "base_map");
        set(&mut rmop, "parameters[0]/parameter type", "bitmap");
        set(
            &mut rmop,
            "parameters[0]/default filter mode",
            "texture array quadlinear",
        );
        set(
            &mut rmop,
            "parameters[0]/default address mode",
            "mirroronce",
        );
        let option = RenderMethodOption::from_tag(&rmop).unwrap();

        let mut shader = TagFile::new(defs.join("haloreach_mcc/shader.json")).unwrap();
        let prefix = render_method_edit_prefix(&shader);
        let parameters = append_field_path(&prefix, "parameters");
        add_block_element(&mut shader, &parameters).unwrap();
        for (field, value) in [
            ("parameter name", "base_map"),
            ("parameter type", "bitmap"),
            ("bitmap flags", "3"),
            ("bitmap filter mode", "9"),
            ("bitmap address mode", "4"),
            ("bitmap address mode x", "0"),
        ] {
            set(&mut shader, &format!("{parameters}[0]/{field}"), value);
        }
        let render_method = RenderMethod::from_tag(&shader).unwrap();

        let rows = shader_rows_from_option(&shader, &render_method, &option, &prefix, RowTemplateContext::None);
        let row = |label: &str| {
            rows.iter()
                .find(|row| row.label == label)
                .unwrap_or_else(|| panic!("no {label} row"))
        };
        let filter = row("base_map_filter_mode");
        assert_eq!(filter.value_cell.text, "texture array quadanisotropic (2)");
        assert_eq!(
            filter.default_cell.as_ref().unwrap().text,
            "texture array quadlinear"
        );
        let wrap = row("base_map_wrap_mode");
        assert_eq!(wrap.value_cell.text, "mirroronce");

        for value in ["99", "-1"] {
            set(&mut shader, &format!("{parameters}[0]/bitmap filter mode"), value);
            let method = RenderMethod::from_tag(&shader).unwrap();
            let raw_rows = shader_rows_from_option(&shader, &method, &option, &prefix, RowTemplateContext::None);
            let row = raw_rows.iter().find(|row| row.label == "base_map_filter_mode").unwrap();
            assert_eq!(row.value_cell.text, value, "unknown modes must remain visible as their stored index");
            assert_eq!(row.edit.as_ref().unwrap().current, value);
        }

        let inputs: Vec<&str> = rows
            .iter()
            .filter_map(|row| row.context_menu.as_ref())
            .flat_map(|menu| &menu.items)
            .filter_map(|item| match &item.action {
                ShaderContextAction::FieldEdits(edits) => edits
                    .iter()
                    .find(|edit| edit.path.ends_with("bitmap address mode x"))
                    .map(|edit| edit.input.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            inputs,
            ["4"],
            "first enabling an inactive override starts at the template default"
        );
    }


    /// A shader bool or int parameter is stored in a field literally named
    /// `int/bool`, and the path grammar has no escapes: a segment is the field's
    /// *clean* name, in which that slash is a backslash. Inventing an escape left
    /// the slash separating, so the segment became `int\` + `bool` and every write
    /// failed with "field path no longer resolves" — which is what made
    /// `no_dynamic_lights`, `use_material_texture` and `order3_area_specular`
    /// impossible to enable.
    /// A bitmap's `bitmap extern RTT mode` is `e_render_method_extern_mode`: the row
    /// has to show the short the tag holds, name it from the RTT list, and write back
    /// the number it displayed (WP06b-01).
    #[test]
    fn a_bitmap_extern_mode_row_shows_and_writes_the_authored_short() {
        let defs = crate::core::test_kits::definitions();
        let mut rmop = TagFile::new(defs.join("halo3_mcc/render_method_option.json")).unwrap();
        add_block_element(&mut rmop, "parameters").unwrap();
        set(&mut rmop, "parameters[0]/parameter name", "camera_map");
        set(&mut rmop, "parameters[0]/parameter type", "bitmap");
        let option = RenderMethodOption::from_tag(&rmop).unwrap();

        let mut shader = TagFile::new(defs.join("halo3_mcc/shader.json")).unwrap();
        let prefix = render_method_edit_prefix(&shader);
        let parameters = append_field_path(&prefix, "parameters");
        add_block_element(&mut shader, &parameters).unwrap();
        for (field, value) in [
            ("parameter name", "camera_map"),
            ("parameter type", "bitmap"),
            ("bitmap extern RTT mode", "1"),
        ] {
            set(&mut shader, &format!("{parameters}[0]/{field}"), value);
        }

        let row_of = |shader: &TagFile| {
            let method = RenderMethod::from_tag(shader).unwrap();
            shader_rows_from_option(shader, &method, &option, &prefix, RowTemplateContext::None)
                .into_iter()
                .find(|row| row.label == "camera_map_extern_mode")
                .expect("a bitmap parameter with an extern mode has the row")
        };
        let row = row_of(&shader);
        assert_eq!(
            row.value_cell.text, "texture camera",
            "wire 1 is the texture camera; the row showed {:?}",
            row.value_cell.text
        );
        let edit = row.edit.as_ref().unwrap();
        assert_eq!(
            edit.current, "1",
            "the dropdown writes what it displayed, so the current value has to be the \
             tag's short, not `TextureCamera as i16`"
        );
        let options = match &edit.kind {
            ShaderRowEditKind::Enum(options) => options,
            _ => panic!("the extern mode row is an enum dropdown"),
        };
        assert_eq!(
            &options[..],
            &[
                "nothing",
                "texture camera",
                "texture camera z",
                "mirror",
                "refraction",
                "scope",
                "screen"
            ],
            "these are `e_render_method_extern_mode`; the row once offered the fifty \
             source externs instead, seven names of which were ever reachable"
        );

        // A mode the engine does not name stays visible as its number, exactly as an
        // unknown filter or address mode does, and is written back unchanged.
        set(&mut shader, &format!("{parameters}[0]/bitmap extern RTT mode"), "9");
        let row = row_of(&shader);
        assert_eq!(
            row.value_cell.text, "9",
            "an out-of-range mode used to hide the row, leaving the value nowhere to \
             be seen or corrected"
        );
        assert_eq!(row.edit.as_ref().unwrap().current, "9");

        // And 0 really is nothing: no row, because the parameter binds its bitmap.
        set(&mut shader, &format!("{parameters}[0]/bitmap extern RTT mode"), "0");
        let method = RenderMethod::from_tag(&shader).unwrap();
        let rows =
            shader_rows_from_option(&shader, &method, &option, &prefix, RowTemplateContext::None);
        assert!(
            !rows.iter().any(|row| row.label == "camera_map_extern_mode"),
            "no mode means no row"
        );
    }

    #[test]
    fn a_slash_in_a_field_name_becomes_a_backslash_not_an_escape() {
        assert_eq!(escape_field_path_segment("int/bool"), "int\\bool");
        assert_eq!(
            shader_param_field_path("render_method", Some(3), "int/bool").as_deref(),
            Some("render_method/parameters[3]/int\\bool")
        );
        // Ordinary names are untouched, and markup is cleaned exactly as the
        // engine's own addressing does.
        assert_eq!(
            escape_field_path_segment("parameter type"),
            "parameter type"
        );
        assert_eq!(
            escape_field_path_segment("parameter name^"),
            "parameter name"
        );
        // Whatever the engine says a clean name is, this has to agree with it.
        for raw in [
            "int/bool",
            "aiming/looking",
            "max nodes/vertex",
            "Densities (g/mL)",
        ] {
            assert_eq!(
                escape_field_path_segment(raw),
                blam_tags::tag_files::tag_field_names::clean_field_name(raw).into_owned(),
                "{raw} disagreed with the engine's clean name"
            );
        }
    }

    #[test]
    fn shader_function_summary_uses_curve_points_instead_of_placeholder() {
        let mut blob = vec![0u8; 32];
        blob[0] = 5; // LinearKey
        blob[4..8].copy_from_slice(&0.0f32.to_le_bytes());
        blob[8..12].copy_from_slice(&1.0f32.to_le_bytes());
        for &(x, y) in &[(0.0_f32, 0.0_f32), (0.25, 1.0), (0.75, 1.0), (1.0, 0.0)] {
            blob.extend_from_slice(&x.to_le_bytes());
            blob.extend_from_slice(&y.to_le_bytes());
        }
        for _ in 0..4 {
            blob.extend_from_slice(&0.0_f32.to_le_bytes());
        }
        for _ in 0..4 {
            blob.extend_from_slice(&0.0_f32.to_le_bytes());
        }
        for &v in &[1.0_f32, 0.0, -1.0, 0.0] {
            blob.extend_from_slice(&v.to_le_bytes());
        }

        let function = TagFunction::parse(&blob).unwrap();
        let summary = shader_function_grid_text(&function);

        assert!(summary.contains("curve:"));
        assert!(summary.contains("(0.25, 1.0)"));
        assert!(!summary.contains("function data goes here"));
    }

    #[test]
    fn shader_function_summary_reads_static_color_data() {
        let mut blob = [0u8; 32];
        blob[0] = 1; // Constant
        blob[2] = ColorGraphType::OneColor as u8;
        blob[4..8].copy_from_slice(&0xFF_33_66_99u32.to_le_bytes());

        let function = TagFunction::parse(&blob).unwrap();
        let summary = shader_function_grid_text(&function);

        assert!(summary.contains("RGB"));
        assert!(summary.contains("0.2, 0.4, 0.6"));
    }

    #[test]
    fn a_ranged_two_colour_constant_is_not_edited_as_one_colour() {
        let mut blob = [0u8; 32];
        blob[0] = 1; // Constant
        blob[1] = FunctionFlags::RANGE;
        blob[2] = ColorGraphType::TwoColor as u8;
        let function = TagFunction::parse(&blob).unwrap();
        assert!(function.is_ranged());
        assert!(extract_constant_color(&function).is_none());
    }

    #[test]
    fn shader_constant_color_with_unset_alpha_displays_opaque() {
        let mut blob = [0u8; 32];
        blob[0] = 1; // Constant
        blob[2] = ColorGraphType::TwoColor as u8;
        blob[4..8].copy_from_slice(&0x00_C0_C0_C0u32.to_le_bytes());
        blob[16..20].copy_from_slice(&0x00_00_00_00u32.to_le_bytes());

        let function = TagFunction::parse(&blob).unwrap();
        let [r, g, b, a] = extract_constant_color(&function).unwrap();

        assert_eq!(
            (r, g, b, a),
            (192.0 / 255.0, 192.0 / 255.0, 192.0 / 255.0, 1.0)
        );
    }

    #[test]
    fn generated_constant_color_functions_use_render_method_gpu_flag() {
        let bytes = decode_hex(&constant_color_function_hex(1.0, 0.0, 0.0, 1.0)).unwrap();
        let function = TagFunction::parse(&bytes).unwrap();

        assert_eq!(function.color_graph_type(), ColorGraphType::OneColor);
        let function = function.as_blob().unwrap();
        assert!(function.flags().is_gpu());
        assert_eq!(function.header().colors()[0], 0xFFFF0000);
    }
}
