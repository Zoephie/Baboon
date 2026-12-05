//! Halo 2 postprocess bindings: the compiled elements a template parameter reads its live values from.

use super::*;

pub(super) struct H2ParameterInstance<'a> {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) element: TagStruct<'a>,
}

pub(super) struct H2LiveElement<'a> {
    index: usize,
    path: String,
    pub(super) element: TagStruct<'a>,
}

impl H2LiveElement<'_> {
    pub(super) fn path(&self, field: &str) -> String {
        append_field_path(&self.path, &escape_field_path_segment(field))
    }
}

pub(super) struct H2PostprocessBindings<'a> {
    values: Vec<H2LiveElement<'a>>,
    colors: Vec<H2LiveElement<'a>>,
    bitmap_transforms: Vec<H2LiveElement<'a>>,
    value_overlays: Vec<H2LiveElement<'a>>,
    color_overlays: Vec<H2LiveElement<'a>>,
    bitmap_transform_overlays: Vec<H2LiveElement<'a>>,
    overlays: Vec<H2LiveElement<'a>>,
    overlay_references: Vec<H2LiveElement<'a>>,
    animated_parameters: Vec<H2LiveElement<'a>>,
    animated_parameter_references: Vec<H2LiveElement<'a>>,
}

impl<'a> H2PostprocessBindings<'a> {
    pub(super) fn from_root(root: TagStruct<'a>) -> Self {
        let empty = Self {
            values: Vec::new(),
            colors: Vec::new(),
            bitmap_transforms: Vec::new(),
            value_overlays: Vec::new(),
            color_overlays: Vec::new(),
            bitmap_transform_overlays: Vec::new(),
            overlays: Vec::new(),
            overlay_references: Vec::new(),
            animated_parameters: Vec::new(),
            animated_parameter_references: Vec::new(),
        };
        let Some(postprocess) = root
            .field("postprocess definition")
            .and_then(|field| field.as_block())
            .and_then(|block| block.element(0))
        else {
            return empty;
        };
        let base = "postprocess definition[0]";
        // `value properties`, `color properties` and `bitmap properties` are
        // not per-parameter slots. They are the shader's fixed lightmap
        // properties, indexed by `e_shader_value_property` and its siblings:
        // the lightmapper reads value 0 as the emissive power, colour 0 as the
        // emissive colour and bitmap 0 as the diffuse map. No template
        // parameter binds to them.
        Self {
            values: h2_collect_postprocess_elements(postprocess, base, "values"),
            colors: h2_collect_postprocess_elements(postprocess, base, "colors"),
            bitmap_transforms: h2_collect_postprocess_elements(
                postprocess,
                base,
                "bitmap transforms",
            ),
            value_overlays: h2_collect_postprocess_elements(postprocess, base, "value overlays"),
            color_overlays: h2_collect_postprocess_elements(postprocess, base, "color overlays"),
            bitmap_transform_overlays: h2_collect_postprocess_elements(
                postprocess,
                base,
                "bitmap transform overlays",
            ),
            overlays: h2_collect_postprocess_elements(postprocess, base, "overlays"),
            overlay_references: h2_collect_postprocess_elements(
                postprocess,
                base,
                "overlay references",
            ),
            animated_parameters: h2_collect_postprocess_elements(
                postprocess,
                base,
                "animated parameters",
            ),
            animated_parameter_references: h2_collect_postprocess_elements(
                postprocess,
                base,
                "animated parameter references",
            ),
        }
    }

    pub(super) fn value(&self, parameter_index: usize) -> Option<&H2LiveElement<'a>> {
        h2_find_postprocess_by_parameter(&self.values, parameter_index)
    }

    pub(super) fn color(&self, parameter_index: usize) -> Option<&H2LiveElement<'a>> {
        h2_find_postprocess_by_parameter(&self.colors, parameter_index)
    }

    pub(super) fn bitmap_transform(
        &self,
        parameter_index: usize,
        animation_type: Halo2ShaderAnimationType,
    ) -> Option<&H2LiveElement<'a>> {
        h2_find_postprocess_transform(&self.bitmap_transforms, parameter_index, animation_type)
    }

    pub(super) fn function(
        &self,
        parameter_index: usize,
        animation_type: Halo2ShaderAnimationType,
    ) -> Option<FunctionView> {
        self.function_view(parameter_index, animation_type)
            .map(|view| view.with_color_types(h2_animation_color_types(Some(animation_type))))
    }

    fn function_view(
        &self,
        parameter_index: usize,
        animation_type: Halo2ShaderAnimationType,
    ) -> Option<FunctionView> {
        let legacy = match animation_type {
            Halo2ShaderAnimationType::Value => {
                h2_find_postprocess_by_parameter(&self.value_overlays, parameter_index)
            }
            Halo2ShaderAnimationType::Color => {
                h2_find_postprocess_by_parameter(&self.color_overlays, parameter_index)
            }
            _ => h2_find_postprocess_transform(
                &self.bitmap_transform_overlays,
                parameter_index,
                animation_type,
            ),
        };
        if let Some(live) = legacy {
            let function_struct = h2_named_struct_field(live.element, "function")?;
            let function_path = live.path("function");
            return classic_halo2_function_view_from_struct(
                live.element,
                function_struct,
                &function_path,
                "function",
            );
        }
        let live = self.new_layout_overlay(parameter_index, animation_type)?;
        let function_struct = h2_named_struct_field(live.element, "function")?;
        let function_path = live.path("function");
        classic_halo2_function_view_from_struct(
            live.element,
            function_struct,
            &function_path,
            "function",
        )
    }

    fn new_layout_overlay(
        &self,
        parameter_index: usize,
        animation_type: Halo2ShaderAnimationType,
    ) -> Option<&H2LiveElement<'a>> {
        let animated_index = self
            .animated_parameter_references
            .iter()
            .position(|reference| {
                h2_read_usize(reference.element, "parameter index") == Some(parameter_index)
            })?;
        let animated = self.animated_parameters.get(animated_index)?;
        // An animated parameter owns a run of overlay references, one per
        // transform it drives (Tool writes up to ten for a bitmap), so the
        // field is a packed range rather than a single index.
        let range = animated
            .element
            .field("overlay references")
            .and_then(|field| field.as_struct())
            .and_then(|overlay_refs| overlay_refs.read_int_any("block index data"))
            .map(h2_tag_block_index_range)?;
        let wanted_transform = h2_overlay_transform_index(animation_type);
        let overlay_reference = self.overlay_references.get(range)?.iter().find(|reference| {
            // A value or colour parameter gets a single reference, written
            // with transform -1 when animated and 0 when Tool fills in a
            // constant, so any reference in its run is the one.
            matches!(
                animation_type,
                Halo2ShaderAnimationType::Value | Halo2ShaderAnimationType::Color
            )
                || wanted_transform.is_some_and(|wanted| {
                    h2_read_i32(reference.element, "transform index") == Some(wanted)
                })
        })?;
        let overlay_index = h2_read_usize(overlay_reference.element, "overlay index")?;
        self.overlays.get(overlay_index)
    }
}

pub(super) fn h2_collect_postprocess_elements<'a>(
    postprocess: TagStruct<'a>,
    base_path: &str,
    block_name: &str,
) -> Vec<H2LiveElement<'a>> {
    let Some(block) = postprocess
        .field(block_name)
        .and_then(|field| field.as_block())
    else {
        return Vec::new();
    };
    let escaped = escape_field_path_segment(block_name);
    block
        .iter()
        .enumerate()
        .map(|(index, element)| H2LiveElement {
            index,
            path: format!("{base_path}/{escaped}[{index}]"),
            element,
        })
        .collect()
}

pub(super) fn h2_find_postprocess_by_parameter<'a, 'b>(
    elements: &'b [H2LiveElement<'a>],
    parameter_index: usize,
) -> Option<&'b H2LiveElement<'a>> {
    elements.iter().find(|element| {
        h2_read_usize(element.element, "parameter index")
            .map(|index| index == parameter_index)
            .unwrap_or(element.index == parameter_index)
    })
}

pub(super) fn h2_find_postprocess_transform<'a, 'b>(
    elements: &'b [H2LiveElement<'a>],
    parameter_index: usize,
    animation_type: Halo2ShaderAnimationType,
) -> Option<&'b H2LiveElement<'a>> {
    elements.iter().find(|element| {
        if h2_read_usize(element.element, "parameter index") != Some(parameter_index) {
            return false;
        }
        let transform_index = h2_read_i32(element.element, "bitmap transform index")
            .or_else(|| h2_read_i32(element.element, "transform index"));
        let overlay_type = h2_read_i32(element.element, "animation property type");
        // The compiled element stores the type as its plain index.
        overlay_type == Some(animation_type as i32)
            || transform_index.is_some_and(|index| {
                h2_bitmap_transform_index_aliases(animation_type).contains(&index)
            })
    })
}

/// Halo 2 packs a `tag_block_index` into 16 bits: a 9-bit first index and a
/// 7-bit count. Tool's shader compiler masks the start with `0x1FF` and shifts
/// the count down by 9 (`k_tag_block_index_start_bits` is 9). Gen3's
/// `s_tag_block_index` splits the bits 10/6, so the engine's `TagBlockIndex`
/// does not decode Halo 2 data.
pub(super) fn h2_tag_block_index_range(packed: i128) -> std::ops::Range<usize> {
    // The field is a signed short; keep its low 16 bits as Tool does.
    let bits = packed as u16;
    let start = usize::from(bits & 0x1FF);
    start..start + usize::from(bits >> 9)
}

/// The overlay-reference transform index Tool's shader postprocess writes for
/// each animation property type, from its own lookup table. A uniform scale
/// drives transform 1 (Tool adds 2 and 3 beside it), the rotation angle and
/// rotation axis x share 7, the bitmap index is 0, and value and colour
/// animations carry none.
pub(super) fn h2_overlay_transform_index(animation_type: Halo2ShaderAnimationType) -> Option<i32> {
    use Halo2ShaderAnimationType as T;
    match animation_type {
        T::BitmapScaleUniform | T::BitmapScaleX => Some(1),
        T::BitmapScaleY => Some(2),
        T::BitmapScaleZ => Some(3),
        T::BitmapTranslationX => Some(4),
        T::BitmapTranslationY => Some(5),
        T::BitmapTranslationZ => Some(6),
        T::BitmapRotationAngle | T::BitmapRotationAxisX => Some(7),
        T::BitmapRotationAxisY => Some(8),
        T::BitmapRotationAxisZ => Some(9),
        T::Value | T::Color => None,
        T::BitmapIndex => Some(0),
    }
}

pub(super) fn h2_bitmap_transform_index_aliases(
    animation_type: Halo2ShaderAnimationType,
) -> &'static [i32] {
    use Halo2ShaderAnimationType as T;
    match animation_type {
        T::BitmapScaleUniform => &[0],
        T::BitmapScaleX => &[0, 1],
        T::BitmapScaleY => &[1, 2],
        T::BitmapScaleZ => &[2, 3],
        T::BitmapTranslationX => &[1, 2, 4],
        T::BitmapTranslationY => &[2, 3, 5],
        T::BitmapTranslationZ => &[3, 6],
        T::BitmapRotationAngle => &[4, 7],
        T::BitmapIndex => &[5, 13],
        _ => &[],
    }
}

pub(super) fn h2_read_i32(element: TagStruct<'_>, field: &str) -> Option<i32> {
    element
        .read_int_any(field)
        .and_then(|value| i32::try_from(value).ok())
}

pub(super) fn h2_read_usize(element: TagStruct<'_>, field: &str) -> Option<usize> {
    element
        .read_int_any(field)
        .and_then(|value| usize::try_from(value).ok())
}

pub(super) fn h2_named_struct_field<'a>(element: TagStruct<'a>, name: &str) -> Option<TagStruct<'a>> {
    element
        .fields()
        .find(|field| field.name() == name && field.field_type() == TagFieldType::Struct)
        .and_then(|field| field.as_struct())
}
