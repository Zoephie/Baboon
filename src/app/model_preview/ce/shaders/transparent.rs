//! The transparent generic and chicago shaders' passes, with their stages, fades and maps.

use blam_sim::render::pass_animation_dx9::PassVisibility;
use blam_sim::render::pass_animation_halo1::CeColorAnimation;
use blam_sim::render::pass_animation_halo1::CeMapAnimation;
use blam_sim::render::pass_animation_halo1::CeModelAnimation;
use blam_sim::render::pass_animation_halo1::color_channel;
use blam_sim::render::pass_animation_halo1::function_source;
use blam_sim::render::pass_animation_halo1::identity_map_rows;
use blam_sim::render::pass_animation_halo1::nonzero;
use blam_sim::render::pass_animation_halo1::read_map_animation;
use super::base::{
    ALPHA_REFERENCE, CHICAGO_FILE, CeShaderSource, CeTranslated, GENERIC_FILE, ShaderFlags,
    flat, shader_directory, source_error, texture,
};
use blam_sim::render_methods::render_method_options_halo1::ChicagoFunction;
use blam_sim::render_methods::render_method_options_halo1::FirstMapType;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::tag_files::tag_options_halo1::FadeMode;
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
use super::glass::{decal_bias, glass_passes};
use super::model::layer_extension;
use super::special::{meter_pass, plasma_pass, water_passes};
use super::{
    CeNumeric, Dx9Compare, Dx9Cull, Dx9Depth, Dx9DrawPass, Dx9DrawTexture, Dx9VertexStage,
    FramebufferBlend, Image, SamplerKind, TagReader, argb, has_flag,
};
use blam_sim::tag_files::tag_fields as fields;
use blam_tags::{TagBlock, TagFieldData, TagStruct};
use std::collections::HashSet;
use std::sync::Arc;

/// A table of `N` zeros with `pairs` (index, value) laid into it.
fn table<const N: usize>(pairs: &[(usize, f32)]) -> [f32; N] {
    let mut table = [0.0; N];
    for (index, value) in pairs {
        table[*index] = *value;
    }
    table
}

/// `sub_859960` in MCC's tag_test: a stage's color function as the kit's
/// chicago shader reads it.
pub(super) fn chicago_color_table(function: ChicagoFunction) -> [f32; 12] {
    use ChicagoFunction::*;
    table(match function {
        Current => &[(3, 1.0), (10, 1.0)],
        NextMap => &[(0, 1.0), (3, 1.0), (10, 1.0)],
        Multiply => &[(0, 1.0), (10, 1.0)],
        DoubleMultiply => &[(0, 1.0), (10, 2.0)],
        Add => &[(0, 1.0), (3, 1.0), (9, 1.0), (8, 1.0), (10, 1.0), (11, 1.0)],
        AddSignedCurrent => &[(0, 1.0), (3, 1.0), (5, 1.0), (8, 2.0), (11, -1.0), (10, 1.0)],
        AddSignedNextMap => &[(3, 1.0), (5, 1.0), (6, 1.0), (8, 2.0), (11, -1.0), (10, 1.0)],
        SubtractCurrent => &[(0, 1.0), (3, 1.0), (9, 1.0), (11, -1.0), (8, 1.0), (10, 1.0)],
        SubtractNextMap => &[(3, 1.0), (4, 1.0), (9, 1.0), (11, -1.0), (8, 1.0), (10, 1.0)],
        BlendCurrentAlpha => &[(0, 1.0), (7, 1.0), (2, 1.0), (11, 1.0), (8, 1.0), (10, 1.0)],
        BlendCurrentAlphaInverse => {
            &[(4, 1.0), (7, 1.0), (2, 1.0), (11, 1.0), (8, 1.0), (10, 1.0)]
        }
        BlendNextMapAlpha => &[
            (0, 1.0),
            (1, 1.0),
            (6, 1.0),
            (7, 1.0),
            (2, 1.0),
            (11, 1.0),
            (8, 1.0),
            (10, 1.0),
        ],
        BlendNextMapAlphaInverse => &[
            (1, 1.0),
            (6, 1.0),
            (4, 1.0),
            (7, 1.0),
            (2, 1.0),
            (11, 1.0),
            (8, 1.0),
            (10, 1.0),
        ],
    })
}

/// `sub_8597B0`: the same for a stage's alpha function.
pub(super) fn chicago_alpha_table(function: ChicagoFunction) -> [f32; 10] {
    use ChicagoFunction::*;
    table(match function {
        Current => &[(2, 1.0), (8, 1.0)],
        NextMap => &[(0, 1.0), (2, 1.0), (8, 1.0)],
        Multiply => &[(0, 1.0), (8, 1.0)],
        DoubleMultiply => &[(0, 1.0), (8, 2.0)],
        Add => &[(0, 1.0), (2, 1.0), (7, 1.0), (9, 1.0), (6, 1.0), (8, 1.0)],
        AddSignedCurrent => &[(0, 1.0), (2, 1.0), (4, 1.0), (6, 2.0), (9, -1.0), (8, 1.0)],
        AddSignedNextMap => &[(2, 1.0), (4, 1.0), (5, 1.0), (6, 2.0), (9, -1.0), (8, 1.0)],
        SubtractCurrent => &[(0, 1.0), (2, 1.0), (7, 1.0), (9, -1.0), (6, 1.0), (8, 1.0)],
        SubtractNextMap => &[(2, 1.0), (3, 1.0), (7, 1.0), (9, -1.0), (6, 1.0), (8, 1.0)],
        BlendCurrentAlpha => &[(0, 1.0), (9, 1.0), (6, 1.0), (8, 1.0)],
        BlendCurrentAlphaInverse => &[(3, 1.0), (9, 1.0), (6, 1.0), (8, 1.0)],
        BlendNextMapAlpha => &[(0, 1.0), (1, 1.0), (5, 1.0), (9, 1.0), (6, 1.0), (8, 1.0)],
        BlendNextMapAlphaInverse => &[(1, 1.0), (5, 1.0), (3, 1.0), (9, 1.0), (6, 1.0), (8, 1.0)],
    })
}

/// The stage arguments of `S#_CONFIGURATION`, which a stage's enums fill in
/// the tag's order, as `sub_71B7B0` copies them.
fn generic_stage_macro(
    index: usize,
    color_mux: bool,
    alpha_mux: bool,
    values: &[i32; 26],
    fog: bool,
) -> String {
    let list = |range: std::ops::Range<usize>| {
        values[range]
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "{index},{},{color_mux},{},{},{alpha_mux},{},{fog}",
        list(0..8),
        list(8..14),
        list(14..22),
        list(22..26),
    )
}

/// The stage `sub_71B7B0` adds for a blend function's fade. Vertex inputs by
/// fade mode: its color input, then its alpha one.
pub(super) fn generic_fade_stage(blend: FramebufferBlend, fade: FadeMode, index: usize) -> String {
    const SCRATCH: i32 = 11;
    let (color_input, alpha_input) = match fade {
        FadeMode::WhenPerpendicular => (20, 10),
        FadeMode::WhenParallel => (10, 20),
        FadeMode::None => (19, 9),
    };
    let mut values = [0; 26];
    let fade_alpha = |values: &mut [i32; 26]| {
        values[14] = SCRATCH;
        values[16] = alpha_input;
        values[24] = 1;
    };
    let fade_color = |values: &mut [i32; 26]| {
        values[0] = SCRATCH;
        values[2] = color_input;
        values[12] = 1;
    };
    match blend {
        FramebufferBlend::AlphaBlend => fade_alpha(&mut values),
        FramebufferBlend::Multiply
        | FramebufferBlend::DoubleMultiply
        | FramebufferBlend::ComponentMin => {
            fade_color(&mut values);
            values[4] = if blend == FramebufferBlend::DoubleMultiply { 2 } else { 1 };
            values[6] = color_input;
            values[7] = 1;
        }
        FramebufferBlend::AlphaMultiplyAdd => {
            fade_alpha(&mut values);
            fade_color(&mut values);
        }
        FramebufferBlend::Add | FramebufferBlend::Subtract | FramebufferBlend::ComponentMax => {
            fade_color(&mut values);
        }
    }
    generic_stage_macro(index, false, false, &values, true)
}

/// A shader's enum values in tag order, with a name to start after.
fn enum_values(stage: TagStruct<'_>, after: &str) -> Vec<i32> {
    let mut started = false;
    stage
        .fields()
        .filter_map(|field| {
            let value = match field.value()? {
                TagFieldData::CharEnum { value, .. } => value as i32,
                TagFieldData::ShortEnum { value, .. } => value as i32,
                TagFieldData::LongEnum { value, .. } => value,
                _ => return None,
            };
            let keep = started;
            started |= field.clean_name() == after;
            keep.then_some(value)
        })
        .collect()
}

/// Which vertex stage draws the first map.
fn transparent_stage(first_map: FirstMapType, screenspace: bool) -> Dx9VertexStage {
    match first_map {
        FirstMapType::ReflectionCube => Dx9VertexStage::CeTransparentReflection,
        FirstMapType::ObjectCenteredCube => Dx9VertexStage::CeTransparentObject,
        FirstMapType::ViewerCenteredCube => Dx9VertexStage::CeTransparentViewer,
        FirstMapType::Map2D if screenspace => Dx9VertexStage::CeTransparentScreen,
        FirstMapType::Map2D => Dx9VertexStage::CeTransparent,
    }
}

/// A map's `map u-scale` and `map v-scale` as the shader's postprocess
/// leaves them (MCC `shader_postprocess` 0x5A6780, sapien): a 0 takes the
/// other axis's scale, and both 0 are 1. So for a transparent shader's maps
/// (`shader_transparent_generic_postprocess` 0x5A63F0, chicago's inline case,
/// `shader_transparent_chicago_extended_postprocess` 0x5A6530) and for a
/// `shader_model`'s own pair (`shader_model_postprocess` 0x5A6250, +156 and
/// +160; its detail scales default to 1 each on their own). b30's `waves`
/// detail map stores `(0, 18)`, drawn `(18, 18)`; read as `(1, 18)` it
/// smeared the surf into streaks.
pub(in crate::app::model_preview) fn map_scale(u: f32, v: f32) -> [f32; 2] {
    let u = if u == 0.0 { v } else { u };
    let v = if v == 0.0 { u } else { v };
    if u == 0.0 && v == 0.0 { [1.0, 1.0] } else { [u, v] }
}

/// Read a transparent shader's maps into textures and animations.
fn read_transparent_maps(
    maps: Option<&TagBlock<'_>>,
    cube_first: bool,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> (Vec<Dx9DrawTexture>, Vec<CeMapAnimation>) {
    let mut textures = Vec::new();
    let mut animations = Vec::new();
    for slot in 0..4usize {
        let cube = slot == 0 && cube_first;
        let element = maps.and_then(|maps| maps.element(slot));
        let kind = if cube {
            SamplerKind::Cube
        } else {
            SamplerKind::Texture2D
        };
        let Some(element) = element else {
            textures.push(texture(slot as u32, kind, (!cube).then(|| flat(0))));
            continue;
        };
        let image = fields::ref_path(element, "map").and_then(|path| bitmap(&path, kind));
        let has = |flag: &str| has_flag(element, "flags", flag);
        let image = match image.as_deref() {
            Some(Image::Flat(flat)) if has("u-clamped") || has("v-clamped") => {
                let mut clamped = flat.clone();
                clamped.repeat_x = !has("u-clamped");
                clamped.repeat_y = !has("v-clamped");
                Some(Arc::new(Image::Flat(clamped)))
            }
            _ => image,
        };
        textures.push(texture(slot as u32, kind, image));
        if !cube {
            let scale = map_scale(
                element.read_real("map u-scale").unwrap_or(0.0),
                element.read_real("map v-scale").unwrap_or(0.0),
            );
            let offset = [
                element.read_real("map u-offset").unwrap_or(0.0),
                element.read_real("map v-offset").unwrap_or(0.0),
            ];
            let rotation = element.read_real("map rotation").unwrap_or(0.0);
            animations.push(read_map_animation(
                element,
                slot * 2,
                scale,
                offset,
                rotation,
            ));
        }
    }
    (textures, animations)
}

/// A `numeric` shader's digits, before they are split across passes.
fn first_map_digits(root: TagStruct<'_>) -> Option<CeNumeric> {
    let block = ["maps", "4 stage maps"]
        .into_iter()
        .find_map(|name| root.field(name).and_then(|field| field.as_block()))?;
    Some(CeNumeric {
        map: block
            .element(0)
            .and_then(|element| fields::ref_path(element, "map"))?,
        count: 0,
        limit: i32::try_from(root.read_int_any("numeric counter limit").unwrap_or(0)).unwrap_or(0),
        digit: 0,
        place: 0,
        timer: has_flag(root, "extra flags", "numeric countdown timer"),
    })
}

/// `cf_DecalZBiasValue`, as `rasterizer_model_draw_model_shader_pp` sets it.
pub(super) const MODEL_DECAL_DEPTH_BIAS: f32 = -5.5e-5;

/// `cf_TransparentDecalZBiasValue`, as `rasterizer_transparent_geometry_group_draw`
/// sets it. Neither has a slope term.
pub(super) const TRANSPARENT_DECAL_DEPTH_BIAS: f32 = -5e-6;

/// A transparent pass's state, whichever group fills its constants.
fn transparent_pass(
    root: TagStruct<'_>,
    first_map: FirstMapType,
    flags: &ShaderFlags<'_>,
    fragment: String,
    textures: Vec<Dx9DrawTexture>,
    constants: Vec<(u32, [f32; 4])>,
    animation: CeModelAnimation,
) -> Dx9DrawPass {
    let has = |flag: &str| flags.has(flag);
    let depth = Dx9Depth {
        compare: Some(Dx9Compare::LessOrEqual),
        write: false,
    };
    let stage = transparent_stage(first_map, has("first map is in screenspace"));
    let mut pass = Dx9DrawPass::new(stage, fragment, depth);
    pass.channels = [true, true, true, false];
    pass.blend = Some(FramebufferBlend::read(root).gl());
    pass.cull = if has("two-sided") {
        Dx9Cull::None
    } else {
        Dx9Cull::Back
    };
    pass.hidden_by_camo = !has("don't fade active-camouflage");
    pass.depth_bias = decal_bias(flags.has("decal"));
    pass.numeric = has("numeric")
        .then(|| first_map_digits(root))
        .flatten()
        .map(|numeric| Arc::new(numeric) as Arc<dyn PassVisibility>);
    pass.textures = textures;
    pass.constants = constants;
    pass.texture_rows = identity_map_rows();
    let fade_source = function_source(root, "framebuffer fade source");
    pass.own_animation = Some(Arc::new(CeModelAnimation {
        fade_source,
        ..animation
    }));
    pass
}

/// `shader_transparent_generic`'s stage limit.
const MAXIMUM_GENERIC_STAGES: usize = 7;

/// Why a pass was not made: the kit's shader source, which the footer words
/// as a source problem, or the tag itself, which no shaders folder fixes.
enum PassError {
    Source(String),
    Tag(String),
}

impl From<String> for PassError {
    fn from(error: String) -> Self {
        Self::Source(error)
    }
}

impl PassError {
    fn message(self, directory: &std::path::Path) -> String {
        match self {
            Self::Source(error) => source_error(directory, &error),
            Self::Tag(error) => error,
        }
    }
}

fn generic_pass(
    source: &mut CeShaderSource<'_>,
    root: TagStruct<'_>,
    flags: &ShaderFlags<'_>,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Dx9DrawPass, PassError> {
    let first_map = FirstMapType::read_any(root);
    let maps = root.field("maps").and_then(|field| field.as_block());
    let (textures, maps) = read_transparent_maps(maps.as_ref(), first_map.is_cube(), bitmap);

    let mut macros: Vec<(String, String)> = Vec::new();
    let mut constants: Vec<(u32, [f32; 4])> =
        (0..16).map(|register| (register, [0.0; 4])).collect();
    let mut colors = Vec::new();
    let stages = root.field("stages").and_then(|field| field.as_block());
    // Each stage's colors take a register in each half of the 16, so a tag
    // edited past the definition's 7 stages draws its first 7.
    let count = stages
        .as_ref()
        .map_or(0, |stages| stages.len())
        .min(MAXIMUM_GENERIC_STAGES);
    if count == 0 {
        let mut values = [0; 26];
        (values[0], values[2], values[8]) = (5, 1, 1);
        (values[14], values[16], values[22]) = (5, 1, 1);
        macros.push((
            "S0_CONFIGURATION".to_owned(),
            generic_stage_macro(0, false, false, &values, false),
        ));
    }
    for index in 0..count {
        let Some(stage) = stages.as_ref().and_then(|stages| stages.element(index)) else {
            continue;
        };
        let enums = enum_values(stage, "color0 animation function");
        let values: [i32; 26] = enums
            .try_into()
            .map_err(|_| PassError::Tag("A stage has the wrong number of options.".to_owned()))?;
        let has = |flag: &str| has_flag(stage, "flags", flag);
        macros.push((
            format!("S{index}_CONFIGURATION"),
            generic_stage_macro(index, has("color mux"), has("alpha mux"), &values, false),
        ));
        let lower = argb(stage, "color0 animation lower bound");
        let upper = argb(stage, "color0 animation upper bound");
        let period = nonzero(stage.read_real("color0 animation period"), 1.0);
        let function =
            PeriodicFunction::read(stage, "color0 animation function").unwrap_or_default();
        let channel = color_channel(stage, "color0 source");
        constants[index].1 = lower;
        constants[index + 8].1 = argb(stage, "color1");
        colors.push(CeColorAnimation {
            register: index as u32,
            function,
            period,
            lower,
            upper,
            animates_alpha: true,
            channel,
            follows_output: has("A-out controls color0 animation"),
        });
    }
    let blend = FramebufferBlend::read(root);
    let fade = FadeMode::read(root, "framebuffer fade mode").unwrap_or_default();
    let last = count.max(1);
    macros.push((
        format!("S{last}_CONFIGURATION"),
        generic_fade_stage(blend, fade, last),
    ));
    // Fog on and not planar: the last stage fades rather than fogs.
    constants.push((16, [1.0, 0.0, 0.0, 0.0]));

    let mut defines: Vec<(&str, &str)> = macros
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    if first_map.is_cube() {
        defines.push(("FIRST_MAP_IS_CUBE", "1"));
    }
    let shader = source.translate(GENERIC_FILE, &defines)?;
    let reference = flags.has("alpha-tested").then_some(ALPHA_REFERENCE);
    let fragment = shader.entry_tested("pixel_main(i)", reference);
    let animation = CeModelAnimation {
        maps,
        colors,
        ..Default::default()
    };
    Ok(transparent_pass(
        root, first_map, flags, fragment, textures, constants, animation,
    ))
}

fn chicago_pass(
    source: &mut CeShaderSource<'_>,
    root: TagStruct<'_>,
    flags: &ShaderFlags<'_>,
    field: &str,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Dx9DrawPass, String> {
    let first_map = FirstMapType::read_any(root);
    let maps = root.field(field).and_then(|field| field.as_block());
    let (textures, animations) = read_transparent_maps(maps.as_ref(), first_map.is_cube(), bitmap);

    let mut replicate = [0.0; 3];
    let mut functions = [(ChicagoFunction::Current, ChicagoFunction::Current); 3];
    let count = maps.as_ref().map_or(0, |maps| maps.len());
    for (index, slot) in functions
        .iter_mut()
        .enumerate()
        .take(count.saturating_sub(1))
    {
        let Some(map) = maps.as_ref().and_then(|maps| maps.element(index)) else {
            continue;
        };
        *slot = (
            ChicagoFunction::read(map, "color function").unwrap_or_default(),
            ChicagoFunction::read(map, "alpha function").unwrap_or_default(),
        );
        replicate[index] = f32::from(u8::from(has_flag(map, "flags", "alpha replicate")));
    }
    let blend = match FramebufferBlend::read(root) {
        FramebufferBlend::AlphaBlend => 0,
        FramebufferBlend::Multiply | FramebufferBlend::ComponentMin => 1,
        FramebufferBlend::DoubleMultiply => 2,
        FramebufferBlend::AlphaMultiplyAdd => 4,
        FramebufferBlend::Add | FramebufferBlend::Subtract | FramebufferBlend::ComponentMax => 3,
    };
    let fade = FadeMode::read(root, "framebuffer fade mode").unwrap_or_default();
    let custom = flags.has("custom edition blending");
    let truth = |on: bool| f32::from(u8::from(on));

    let mut constants = vec![(0, [0.0; 4])];
    for (stage, (color, alpha)) in functions.into_iter().enumerate() {
        let (color, alpha) = (chicago_color_table(color), chicago_alpha_table(alpha));
        let first = 1 + 6 * stage as u32;
        for row in 0..3 {
            let at = row as usize * 4;
            constants.push((first + row, std::array::from_fn(|index| color[at + index])));
            constants.push((
                first + 3 + row,
                std::array::from_fn(|index| alpha.get(at + index).copied().unwrap_or(0.0)),
            ));
        }
    }
    constants.push((
        19,
        [replicate[0], replicate[1], replicate[2], truth(custom)],
    ));
    constants.push((
        20,
        [
            truth(fade == FadeMode::None),
            truth(fade == FadeMode::WhenPerpendicular),
            truth(fade == FadeMode::WhenParallel),
            0.0,
        ],
    ));
    constants.push((
        21,
        [
            truth(blend == 0),
            truth(blend == 1),
            truth(blend == 2),
            truth(blend == 3),
        ],
    ));

    let cube = if first_map.is_cube() { "1" } else { "0" };
    let shader = source.translate(CHICAGO_FILE, &[("USE_CUBE", cube)])?;
    let reference = flags.has("alpha-tested").then_some(ALPHA_REFERENCE);
    let fragment = shader.entry_tested("pixel_main(i)", reference);
    let animation = CeModelAnimation {
        maps: animations,
        ..Default::default()
    };
    Ok(transparent_pass(
        root, first_map, flags, fragment, textures, constants, animation,
    ))
}

/// A transparent shader's passes: its extra layers, then itself. Empty for
/// any other group, or outside a loose kit; why, when its own shader could
/// not be translated. An extra layer that cannot be is left out, and why is
/// added to `layer_errors`, for the footer to say.
pub(in crate::app::model_preview) fn ce_transparent_passes(
    reader: &TagReader,
    root: TagStruct<'_>,
    group: [u8; 4],
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
    translated: &mut CeTranslated,
    layer_errors: &mut Vec<String>,
) -> Result<Vec<Dx9DrawPass>, String> {
    let Some(directory) = shader_directory(reader) else {
        return Ok(Vec::new());
    };
    let mut source = CeShaderSource {
        directory: &directory,
        translated,
    };
    let mut walk = LayerWalk::default();
    let passes = ce_transparent_passes_walking(reader, root, group, bitmap, &mut source, &mut walk);
    layer_errors.append(&mut walk.errors);
    passes
}

/// Which extra layers are already on the way here, and how deep that way is.
///
/// A layer is a tag reference, so a shader can name itself, or two can name each
/// other, and the recursion used to follow that until the stack gave out. A stack
/// overflow aborts the process: the `catch_unwind` the preview wraps a resolve in
/// does not see it, so this is the only place the cycle can be stopped.
///
/// Entries are released on the way back out, which is what makes this a cycle
/// guard rather than a visit-once rule: a layer shared by two branches of the same
/// shader (a diamond) is still drawn under each of them.
#[derive(Default)]
struct LayerWalk {
    seen: HashSet<(String, &'static str)>,
    depth: usize,
    /// Why each extra layer left out was.
    errors: Vec<String>,
}

impl LayerWalk {
    /// How deep a layer chain goes before it stops being a chain. Nothing shipped
    /// stacks more than a handful; the cap is here so that a long *acyclic* chain
    /// cannot run the stack out either.
    const LIMIT: usize = 32;

    /// Whether the layer `path` may be walked into from here.
    fn enter(&mut self, path: &str, extension: &'static str) -> bool {
        if self.depth + 1 > Self::LIMIT {
            return false;
        }
        if !self.seen.insert((path.to_owned(), extension)) {
            return false;
        }
        self.depth += 1;
        true
    }

    fn leave(&mut self, path: &str, extension: &'static str) {
        self.seen.remove(&(path.to_owned(), extension));
        self.depth -= 1;
    }
}

fn ce_transparent_passes_walking(
    reader: &TagReader,
    root: TagStruct<'_>,
    group: [u8; 4],
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
    source: &mut CeShaderSource<'_>,
    walk: &mut LayerWalk,
) -> Result<Vec<Dx9DrawPass>, String> {
    let directory = source.directory;
    let single = match &group {
        b"sgla" => Some(glass_passes(
            source,
            root,
            &ShaderFlags::of(root),
            bitmap,
        )),
        b"smet" => {
            let flags = ShaderFlags::of(root);
            Some(
                meter_pass(source, root, &flags, bitmap).map(|mut pass| {
                    pass.depth_bias = decal_bias(flags.has("decal"));
                    vec![pass]
                }),
            )
        }
        b"swat" => Some(water_passes(
            source,
            root,
            &ShaderFlags::of(root),
            bitmap,
        )),
        b"spla" => Some(plasma_pass(source, root, bitmap).map(|pass| vec![pass])),
        _ => None,
    };
    if let Some(passes) = single {
        return passes.map_err(|error| source_error(directory, &error));
    }
    if !matches!(&group, b"sotr" | b"schi" | b"scex") {
        return Ok(Vec::new());
    }
    let mut passes = Vec::new();
    let layers = root
        .field("extra layers")
        .and_then(|field| field.as_block());
    for index in 0..layers.as_ref().map_or(0, |layers| layers.len()) {
        let Some((kind, path)) = layers
            .as_ref()
            .and_then(|layers| layers.element(index))
            .and_then(|layer| layer.read_tag_ref_with_group("shader"))
            .filter(|(_, path)| !path.is_empty())
        else {
            continue;
        };
        // The game draws a layer by the tag its reference names, of any
        // shader type (`rasterizer_dx9_transparent_chicago_draw`, HCEX
        // 0x8382E838, through `rasterizer_transparent_geometry_group_draw`),
        // so the layer loads by its own group, never by trying others.
        let layer_group = kind.to_be_bytes();
        let Some(extension) = layer_extension(layer_group) else {
            walk.errors.push(format!(
                "{path}: a '{}' layer, which the preview does not draw",
                String::from_utf8_lossy(&layer_group),
            ));
            continue;
        };
        if !walk.enter(&path, extension) {
            walk.errors.push(format!(
                "{path}: extra layers deeper than {} or back to themselves",
                LayerWalk::LIMIT,
            ));
            continue;
        }
        match reader.load(&path, extension, layer_group) {
            Ok(tag) => {
                match ce_transparent_passes_walking(reader, tag.root(), layer_group, bitmap, source, walk) {
                    Ok(layer) => passes.extend(layer),
                    Err(error) => walk.errors.push(format!("{path}: {error}")),
                }
            }
            Err(_) => walk.errors.push(format!("{path}.{extension}: not found")),
        }
        walk.leave(&path, extension);
    }
    let flags = ShaderFlags::of(root);
    let pass = match &group {
        b"sotr" => generic_pass(source, root, &flags, bitmap),
        b"schi" => chicago_pass(source, root, &flags, "maps", bitmap).map_err(PassError::Source),
        _ => chicago_pass(source, root, &flags, "4 stage maps", bitmap)
            .map_err(PassError::Source),
    };
    passes.push(pass.map_err(|error| error.message(directory))?);
    Ok(passes)
}

#[cfg(test)]
mod tests {
    use super::LayerWalk;
    use super::layer_extension;
    use super::map_scale;

    /// The postprocess's map scales: a 0 takes the other axis's, both 0 are
    /// 1, and set scales are kept (the control).
    #[test]
    fn a_zero_map_scale_takes_the_other_axis() {
        assert_eq!(map_scale(0.0, 18.0), [18.0, 18.0], "b30's waves detail map");
        assert_eq!(map_scale(2.0, 0.0), [2.0, 2.0]);
        assert_eq!(map_scale(0.0, 0.0), [1.0, 1.0]);
        assert_eq!(map_scale(3.0, 4.0), [3.0, 4.0], "control: both set");
    }

    /// An extra layer loads by the group its reference names: every
    /// transparent kind, glass, meter, water and plasma among them.
    #[test]
    fn an_extra_layer_loads_by_the_group_it_names() {
        assert_eq!(layer_extension(*b"sgla"), Some("shader_transparent_glass"));
        assert_eq!(layer_extension(*b"spla"), Some("shader_transparent_plasma"));
        assert_eq!(layer_extension(*b"scex"), Some("shader_transparent_chicago_extended"));
        assert_eq!(layer_extension(*b"soso"), None, "a model shader is no layer it draws");
    }

    /// A shader's `extra layers` are tag references, so the set they form is not
    /// guaranteed to be a tree: a layer can name the shader above it, or two can
    /// name each other. The recursion into them used to follow that until the
    /// stack gave out, which aborts the process rather than failing the resolve.
    #[test]
    fn an_extra_layer_chain_that_cycles_is_walked_once_and_released() {
        let mut walk = LayerWalk::default();
        assert!(walk.enter(r"shaders\glass", "rmgl"), "the first layer refused");
        assert!(
            !walk.enter(r"shaders\glass", "rmgl"),
            "a shader naming itself was walked into twice",
        );
        assert!(walk.enter(r"shaders\water", "rmw "), "a second layer refused");
        assert!(
            !walk.enter(r"shaders\glass", "rmgl"),
            "a two-shader cycle was followed",
        );
        walk.leave(r"shaders\water", "rmw ");
        walk.leave(r"shaders\glass", "rmgl");

        // Releasing on the way back out is what makes this a cycle guard rather
        // than a visit-once rule: a layer shared by two branches is drawn under
        // each of them, exactly as it was before.
        assert!(walk.enter(r"shaders\shared", "rmsh"));
        walk.leave(r"shaders\shared", "rmsh");
        assert!(walk.enter(r"shaders\shared", "rmsh"), "a shared layer was lost");
        walk.leave(r"shaders\shared", "rmsh");
    }

    /// A chain with no cycle in it still stops at the cap, because the cap is what
    /// keeps the stack from running out on a long one.
    #[test]
    fn a_layer_chain_deeper_than_any_real_one_is_stopped() {
        let mut walk = LayerWalk::default();
        let mut entered = 0;
        for index in 0..LayerWalk::LIMIT * 2 {
            let name = format!("shaders\\layer{index}");
            if !walk.enter(&name, "rmsh") {
                break;
            }
            entered += 1;
        }
        assert_eq!(entered, LayerWalk::LIMIT, "the depth cap did not bite");
    }
}
