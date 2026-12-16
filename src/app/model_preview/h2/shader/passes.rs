//! Reading a Halo 2 shader template's passes: their externs, parameter levels, blend, depth and alpha test.

use crate::app::model_preview::common::fields::{path_elements, rgb};
use crate::app::model_preview::dx9::passes::{
    Dx9Animation, Dx9AnimationKind, Dx9Blend, Dx9BlendEquation, Dx9BlendFactor, Dx9Compare,
    Dx9Cull, Dx9Depth, animation_function,
};
use super::constants::read_custom_channels;
use super::template::{
    ChannelMask, ComponentMask, Dx9ParameterValue, Dx9Pass, Dx9PassTexture, Dx9VertexConstant,
    ParameterKind, RegisterBank,
};
use super::{AlphaCompare, AlphaTest, has_flag, object_input};
use blam_tags::{TagFieldData, TagFile, TagStruct};
use std::collections::HashMap;
use std::sync::Arc;

/// The object function that shows a player's emblem.
pub(super) const EMBLEM_INPUT: &str = "emblem_active";

pub(super) const TEXACCUM_TARGET: &str = "GLOBAL target texaccum";

/// What the game copies the frame into, for what looks through a surface.
pub(super) const FRAME_COPY: &str = "GLOBAL active camo";

pub(super) const WATER_REFRACTION: &str = "GLOBAL water refraction";

/// Whether the extern `name` is drawn from the preview's copy of the frame.
/// One list, for what binds the copy and what lets a pass draw with it.
pub(super) fn reads_frame_copy(name: &str) -> bool {
    name == FRAME_COPY || name == WATER_REFRACTION
}

/// What a live camera feeds, which a preview has none of: a dark screen.
pub(super) const CAMERA_FEEDS: [&str; 2] = ["GLOBAL texture camera", "FIRST-PERSON scope"];

/// The bump of the shader the global one replaced: the shader's own bump map,
/// by another name. It reaches a pass as its `bump_map`, from
/// `prepare_h2_camo_passes`.
pub(super) const ACTIVE_CAMO_BUMP: &str = "SHADER active camo bump";

pub(super) const LIGHT_FALLOFF: &str = "LIGHT falloff";

pub(super) const LIGHT_GEL: &str = "LIGHT gel";

pub(super) const ACTIVE_CAMO_AMOUNT: &str = "OBJECT active camo amount";

/// The one frame texture a preview can supply itself.
pub(super) const VECTOR_NORMALIZATION: &str = "GLOBAL vector-normalization";

const NO_EXTERN: &str = "none";

/// The animations of a parameter. The game reads these and never the
/// parameter's constant, so an input a preview has no value for still counts.
fn read_animations(parameter: TagStruct<'_>) -> Vec<Dx9Animation> {
    path_elements(parameter, "animation properties")
        .filter_map(|property| {
            let held_input = property
                .read_string_id("input name")
                .filter(|name| !name.is_empty())
                .map(|name| {
                    let rest = object_input(&name);
                    (name, rest)
                });
            let range_input = property
                .read_string_id("range name")
                .filter(|name| !name.is_empty())
                .map(|name| {
                    let rest = object_input(&name);
                    (name, rest)
                });
            let kind = match property.read_enum_option("type")?.as_str() {
                "bitmap scale uniform" => Dx9AnimationKind::ScaleUniform,
                "bitmap scale x" => Dx9AnimationKind::ScaleX,
                "bitmap scale y" => Dx9AnimationKind::ScaleY,
                "bitmap scale z" => Dx9AnimationKind::ScaleZ,
                "bitmap translation x" => Dx9AnimationKind::TranslationX,
                "bitmap translation y" => Dx9AnimationKind::TranslationY,
                "bitmap translation z" => Dx9AnimationKind::TranslationZ,
                "bitmap rotation angle" => Dx9AnimationKind::Rotation,
                "value" => Dx9AnimationKind::Value,
                "color" => Dx9AnimationKind::Color,
                _ => return None,
            };
            Some(Dx9Animation {
                kind,
                period: property.read_real("time period").unwrap_or(0.0),
                held_input,
                range_input,
                function: Arc::new(animation_function(&property)?),
                moves: Default::default(),
            })
        })
        .collect()
}

/// One level's view of a parameter. The three levels name their fields
/// differently, so each is read into this first.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ParameterLevel {
    /// None for a `type` with no name.
    pub(super) kind: Option<ParameterKind>,
    pub(super) bitmap: String,
    pub(super) value: f32,
    pub(super) color: [f32; 3],
    /// A shader's own: `shader_setup_get_shader_parameters` is all the game reads.
    pub(super) animations: Vec<Dx9Animation>,
}

pub(super) type Parameters = HashMap<String, ParameterLevel>;

/// The game's lookup: the first level holding the name, except that a bitmap
/// with no tag falls through to the next level. A level only answers for its
/// own kind of parameter.
pub(super) fn resolve_parameter(
    levels: [&Parameters; 3],
    name: &str,
    kind: Option<ParameterKind>,
) -> Dx9ParameterValue {
    let Some(kind) = kind else {
        return Dx9ParameterValue::Missing;
    };
    for level in levels {
        let Some(found) = level.get(name).filter(|found| found.kind == Some(kind)) else {
            continue;
        };
        match kind {
            ParameterKind::Bitmap if found.bitmap.is_empty() => continue,
            ParameterKind::Bitmap => return Dx9ParameterValue::Bitmap(found.bitmap.clone()),
            ParameterKind::Value => return Dx9ParameterValue::Value(found.value),
            ParameterKind::Color => return Dx9ParameterValue::Color(found.color),
            ParameterKind::Switch => break,
        }
    }
    Dx9ParameterValue::Missing
}

fn insert_level(
    into: &mut Parameters,
    parameter: TagStruct<'_>,
    bitmap: &str,
    value: &str,
    color: &str,
) {
    let Some(name) = parameter.read_string_id("name") else {
        return;
    };
    into.entry(name).or_insert_with(|| ParameterLevel {
        animations: Vec::new(),
        kind: parameter
            .read_enum_option("type")
            .as_deref()
            .and_then(ParameterKind::named),
        bitmap: parameter.read_tag_ref_path(bitmap).unwrap_or_default(),
        value: parameter.read_real(value).unwrap_or(0.0),
        color: rgb(parameter, color),
    });
}

pub(super) fn shader_parameters(shader: TagStruct<'_>) -> Parameters {
    let mut parameters = Parameters::new();
    let mut hidden = false;
    for parameter in path_elements(shader, "parameters") {
        insert_level(
            &mut parameters,
            parameter,
            "bitmap",
            "const value",
            "const color",
        );
        // Only a player has an emblem, which a preview's object is not.
        if path_elements(parameter, "animation properties").any(|animation| {
            animation.read_string_id("input name").as_deref() == Some(EMBLEM_INPUT)
        }) && let Some(level) = parameter
            .read_string_id("name")
            .and_then(|name| parameters.get_mut(&name))
        {
            level.value = 0.0;
            hidden = true;
        }
        if let Some(level) = parameter
            .read_string_id("name")
            .and_then(|name| parameters.get_mut(&name))
            && level.animations.is_empty()
        {
            level.animations = read_animations(parameter);
        }
    }
    if hidden {
        parameters
            .values_mut()
            .for_each(|level| level.animations.clear());
    }
    parameters
}

fn template_parameters(template: TagStruct<'_>) -> Parameters {
    let mut parameters = Parameters::new();
    for category in path_elements(template, "categories") {
        for parameter in path_elements(category, "parameters") {
            insert_level(
                &mut parameters,
                parameter,
                "default bitmap",
                "default const value",
                "default const color",
            );
        }
    }
    parameters
}

/// The template's parameter `name` (any category's), the first so named.
pub(in crate::app::model_preview) fn template_parameter<'a>(template: TagStruct<'a>, name: &str) -> Option<TagStruct<'a>> {
    path_elements(template, "categories")
        .flat_map(|category| path_elements(category, "parameters"))
        .find(|parameter| parameter.read_string_id("name").as_deref() == Some(name))
}

/// The `bitmap animation flags` option a template's bitmap parameter must
/// set for the shader compiler to apply a shader's animation property of
/// type `property` (its `type` option): the compiler's table at
/// `0x102E4E0` (`halo2_mcc_tool.exe`), scale uniform 1, scale x/y/z 2,
/// translation 4, rotation angle 8, bitmap index 16, the rotation axes,
/// `value` and `color` 0 (never on a bitmap).
fn bitmap_animation_flag(property: &str) -> Option<&'static str> {
    Some(match property {
        "bitmap scale uniform" => "scale uniform",
        "bitmap scale x" | "bitmap scale y" | "bitmap scale z" => "scale",
        "bitmap translation x" | "bitmap translation y" | "bitmap translation z" => "translation",
        "bitmap rotation angle" => "rotation",
        "bitmap index" => "index",
        _ => return None,
    })
}

/// [`Dx9AnimationKind`]'s `type` option.
fn animation_kind_option(kind: Dx9AnimationKind) -> &'static str {
    match kind {
        Dx9AnimationKind::ScaleUniform => "bitmap scale uniform",
        Dx9AnimationKind::ScaleX => "bitmap scale x",
        Dx9AnimationKind::ScaleY => "bitmap scale y",
        Dx9AnimationKind::ScaleZ => "bitmap scale z",
        Dx9AnimationKind::TranslationX => "bitmap translation x",
        Dx9AnimationKind::TranslationY => "bitmap translation y",
        Dx9AnimationKind::TranslationZ => "bitmap translation z",
        Dx9AnimationKind::Rotation => "bitmap rotation angle",
        Dx9AnimationKind::Value => "value",
        Dx9AnimationKind::Color => "color",
    }
}

/// Whether the shader compiler applies a shader parameter's animation
/// property of type `property` (its `type` option) under the template's
/// parameter of the same name (`halo2_mcc_tool.exe` `sub_8C3220`,
/// `shader_compiler.cpp` 3331, called per property by `sub_8C4D40`): a
/// `bitmap` parameter takes it only where its `bitmap animation flags` set
/// the property's option, a `value` or `color` parameter always; with no
/// template parameter of that name `sub_8C4D40` applies none. A property
/// it refuses leaves the template's `bitmap scale` (0 read as 1) in its
/// place: `zanzibar_ground_beach`'s `base_map` carries `bitmap scale x/y`
/// 0.04 that `tex_bump_detail_blend` (no flags on `base_map`) never
/// applies, so the beach's macro map spans its UVs once (F16 H2-ZANZ).
pub(in crate::app::model_preview) fn template_takes_animation(template_parameter: Option<TagStruct<'_>>, property: &str) -> bool {
    let Some(parameter) = template_parameter else { return false };
    match parameter.read_enum_option("type").as_deref() {
        Some("bitmap") => bitmap_animation_flag(property).is_some_and(|option| {
            parameter.field("bitmap animation flags").and_then(|field| field.flag(option)).is_some_and(|flag| flag.is_set())
        }),
        Some("value" | "color") => true,
        _ => false,
    }
}

/// `levels` (a shader's) keeping only the animations `template` lets the
/// compiler apply ([`template_takes_animation`]).
fn template_applied(mut levels: Parameters, template: TagStruct<'_>) -> Parameters {
    for (name, level) in &mut levels {
        let parameter = template_parameter(template, name);
        level.animations.retain(|animation| template_takes_animation(parameter, animation_kind_option(animation.kind)));
    }
    levels
}

fn read_alpha_test(implementation: TagStruct<'_>) -> Option<AlphaTest> {
    let state = implementation.descend("alpha-test state[0]")?;
    let enabled = has_flag(state, "flags", "alpha-test enabled");
    if !enabled {
        return None;
    }
    let compare = match state.read_enum_option("alpha compare function")?.as_str() {
        "greater" | "greater or equal" => AlphaCompare::Greater,
        "less" | "less or equal" => AlphaCompare::Less,
        "not equal" => AlphaCompare::NotEqual,
        _ => return None,
    };
    let reference = state.read_int_any("alpha-test ref")? as f32 / 255.0;
    Some(AlphaTest { compare, reference })
}

pub(super) fn named_blend(mode: &str) -> Option<(Dx9BlendFactor, Dx9BlendFactor)> {
    use Dx9BlendFactor::*;
    Some(match mode {
        "add" => (One, One),
        "multiply" => (DstColor, Zero),
        "add src times dstalpha" => (DstAlpha, One),
        "add src times srcalpha" => (SrcAlpha, One),
        "add dst times srcalpha inverse" => (One, OneMinusSrcAlpha),
        "alpha blend" => (SrcAlpha, OneMinusSrcAlpha),
        _ => return None,
    })
}

fn blend_factor(name: &str) -> Option<Dx9BlendFactor> {
    use Dx9BlendFactor::*;
    Some(match name {
        "zero" => Zero,
        "one" => One,
        "srccolor" => SrcColor,
        "srccolor inverse" => OneMinusSrcColor,
        "srcalpha" => SrcAlpha,
        "srcalpha inverse" => OneMinusSrcAlpha,
        "dstcolor" => DstColor,
        "dstcolor inverse" => OneMinusDstColor,
        "dstalpha" => DstAlpha,
        "dstalpha inverse" => OneMinusDstAlpha,
        "srcalpha saturate" => SrcAlphaSaturate,
        "constant color" => ConstantColor,
        "constant color inverse" => OneMinusConstantColor,
        "constant alpha" => ConstantAlpha,
        "constant alpha inverse" => OneMinusConstantAlpha,
        _ => return None,
    })
}

/// The game draws a `logic-op` function, or `custom` with no state, unblended.
/// The signed functions are its add and subtract: MCC's shader compiler maps
/// them so (`sub_6DB880`, table 0xE9DB6C), where the Xbox had signed ops.
pub(super) fn blend_equation(name: &str) -> Option<Dx9BlendEquation> {
    use Dx9BlendEquation::*;
    Some(match name {
        "add" | "add signed" => Add,
        "subtract" | "reverse subtract signed" => Subtract,
        "reverse subtract" => ReverseSubtract,
        "min" => Min,
        "max" => Max,
        _ => return None,
    })
}

fn read_blend(implementation: TagStruct<'_>) -> Option<Dx9Blend> {
    let mode = implementation.read_enum_option("alpha-blend")?;
    if mode != "custom" {
        let (source, destination) = named_blend(&mode)?;
        return Some(Dx9Blend {
            equation: Dx9BlendEquation::Add,
            source,
            destination,
            constant: [0; 4],
        });
    }
    let state = implementation.descend("alpha-blend state[0]")?;
    let color = match state.field("blend color").and_then(|field| field.value()) {
        Some(TagFieldData::ArgbColor(color)) => color.0,
        _ => 0,
    };
    Some(Dx9Blend {
        equation: blend_equation(&state.read_enum_option("blend function")?)?,
        source: blend_factor(&state.read_enum_option("blend src factor")?)?,
        destination: blend_factor(&state.read_enum_option("blend dst factor")?)?,
        constant: color.to_be_bytes(),
    })
}

fn compare(name: &str) -> Option<Dx9Compare> {
    use Dx9Compare::*;
    Some(match name {
        "never" => Never,
        "less" => Less,
        "equal" => Equal,
        "less or equal" => LessOrEqual,
        "greater" => Greater,
        "not equal" => NotEqual,
        "greater or equal" => GreaterOrEqual,
        "always" => Always,
        _ => return None,
    })
}

fn read_depth(implementation: TagStruct<'_>) -> Dx9Depth {
    const OFF: Dx9Depth = Dx9Depth {
        compare: None,
        write: false,
    };
    let test = |compare, write| Dx9Depth {
        compare: Some(compare),
        write,
    };
    match implementation.read_enum_option("depth").as_deref() {
        Some("default opaque") => test(Dx9Compare::Equal, false),
        Some("default opaque write") => test(Dx9Compare::LessOrEqual, true),
        Some("default transparent") => test(Dx9Compare::LessOrEqual, false),
        Some("custom") => implementation
            .descend("depth state[0]")
            .and_then(|state| {
                let function = state.read_enum_option("depth compare function")?;
                let write = has_flag(state, "flags", "depth write");
                Some(test(compare(&function)?, write))
            })
            .unwrap_or(OFF),
        _ => OFF,
    }
}

/// A pass's `cull state` `mode` (`None` for an empty block) as the faces it
/// draws. MCC's shader compiler (`sub_6DB880`, `halo2_tag_test.exe`) sets
/// D3DRS_CULLMODE from table 0xE9DBC8 (`none` 1, `CW` 2, `CCW` 3) and, for an
/// empty block, 2; the value goes unchanged into the D3D11 rasterizer
/// desc's `CullMode` (`sub_91FF10`, front faces clockwise), and `front face`
/// is never read. The kit's ordinary passes (every lightmap pass, the
/// object passes) have an empty block, so CW is the game's culling of the
/// geometry's back faces: what the preview draws as `Frame`. `CCW` culls
/// the other side (`shadow_generate` implementation 2), and `none` neither
/// (decorators, water, the transparent and HUD passes).
pub(super) fn cull_from_mode(mode: Option<&str>) -> Dx9Cull {
    match mode {
        Some("none") => Dx9Cull::None,
        Some("CCW") => Dx9Cull::Front,
        // `CW`, an empty block, and a value outside the enum (the table's
        // fourth entry is not a cull mode) keep the ordinary culling.
        _ => Dx9Cull::Frame,
    }
}

fn read_cull(implementation: TagStruct<'_>) -> Dx9Cull {
    let mode = implementation
        .descend("cull state[0]")
        .and_then(|state| state.read_enum_option("mode"));
    cull_from_mode(mode.as_deref())
}

pub(super) fn read_pass(
    path: &str,
    pass: TagStruct<'_>,
    index: usize,
    shader: &Parameters,
    template: &Parameters,
) -> Result<Dx9Pass, String> {
    let implementation = pass
        .descend(&format!("implementations[{index}]"))
        .ok_or_else(|| format!("{path} has no implementation {index}"))?;

    let mut own = Parameters::new();
    let mut externs: HashMap<String, String> = HashMap::new();
    for parameter in path_elements(pass, "parameters") {
        insert_level(
            &mut own,
            parameter,
            "default bitmap",
            "default const value",
            "default const color",
        );
        if let (Some(name), Some(source)) = (
            parameter.read_string_id("name"),
            parameter.read_enum_option("source extern"),
        ) && source != NO_EXTERN
        {
            externs.insert(name, source);
        }
    }
    let levels = [shader, template, &own];

    let mut parameters: Vec<_> = own
        .iter()
        .map(|(name, level)| {
            let value = match externs.get(name) {
                Some(source) => Dx9ParameterValue::Extern(source.clone()),
                None => resolve_parameter(levels, name, level.kind),
            };
            (name.clone(), value)
        })
        .collect();
    parameters.sort_by(|a, b| a.0.cmp(&b.0));
    let animations = own
        .keys()
        .filter(|name| !externs.contains_key(*name))
        .filter_map(|name| {
            let level = shader
                .get(name)
                .filter(|level| !level.animations.is_empty())?;
            Some((name.clone(), level.animations.clone()))
        })
        .collect();

    let textures = path_elements(implementation, "textures")
        .map(|texture| {
            let parameter = texture
                .read_string_id("source parameter")
                .unwrap_or_default();
            let source = texture
                .read_enum_option("source extern")
                .unwrap_or_default();
            let value = if !source.is_empty() && source != NO_EXTERN {
                Dx9ParameterValue::Extern(source)
            } else {
                resolve_parameter(levels, &parameter, Some(ParameterKind::Bitmap))
            };
            let address = texture.descend("address state[0]").and_then(|state| {
                let mode = |name: &str| state.read_enum_option(name).as_deref().and_then(crate::app::model_preview::dx9::passes::Dx9Address::from_name);
                Some([mode("U address mode")?, mode("V address mode")?, mode("W address mode")?])
            });
            Dx9PassTexture {
                parameter,
                mode: texture.read_enum_option("mode").unwrap_or_default(),
                value,
                address,
            }
        })
        .collect();

    Ok(Dx9Pass {
        path: path.to_owned(),
        implementation: index,
        vertex_shader: implementation
            .read_tag_ref_path("vertex shader")
            .unwrap_or_default(),
        blend: read_blend(implementation),
        depth: read_depth(implementation),
        cull: read_cull(implementation),
        channels: ChannelMask::named(
            &implementation
                .read_enum_option("channels")
                .unwrap_or_default(),
        ),
        custom_channels: read_custom_channels(implementation),
        alpha_test: read_alpha_test(implementation),
        textures,
        parameters,
        animations,
        vertex_constants: path_elements(implementation, "vs constants")
            .map(|constant| Dx9VertexConstant {
                parameter: constant
                    .read_string_id("source parameter")
                    .unwrap_or_default(),
                bank: RegisterBank::named(
                    &constant
                        .read_enum_option("register bank")
                        .unwrap_or_default(),
                ),
                register: constant.read_int_any("register index").unwrap_or(0) as i32,
                components: ComponentMask::named(
                    &constant
                        .read_enum_option("component mask")
                        .unwrap_or_default(),
                ),
            })
            .collect(),
    })
}

/// Frame textures a pass needs that a preview has no way to produce. The
/// texaccum target counts unless this material's own texaccum pass fills it.
pub(in crate::app) fn h2_pass_needs_frame_texture(pass: &Dx9Pass, has_texaccum: bool) -> bool {
    pass.textures.iter().any(|texture| {
        matches!(
            &texture.value,
            Dx9ParameterValue::Extern(name)
                if name != VECTOR_NORMALIZATION
                    && name != LIGHT_FALLOFF
                    && name != LIGHT_GEL
                    && !reads_frame_copy(name)
                    && name != ACTIVE_CAMO_BUMP
                    && !CAMERA_FEEDS.contains(&name.as_str())
                    && !(has_texaccum && name == TEXACCUM_TARGET)
        )
    })
}

/// Whether a pass reads the scene already drawn behind it (the framebuffer,
/// a copy of the frame, depth, texaccum): a HUD widget that does distorts
/// the game world, which a HUD preview has none of.
pub(in crate::app) fn h2_pass_reads_scene(pass: &Dx9Pass) -> bool {
    pass.textures.iter().any(|texture| {
        matches!(
            &texture.value,
            Dx9ParameterValue::Extern(name)
                if name.starts_with("GLOBAL target") || reads_frame_copy(name)
        )
    })
}

/// Which channel a pass parameter's extern reads, if it is a change color.
pub(super) fn change_color_channel(source: &str) -> Option<usize> {
    match source {
        "OBJECT change color primary" => Some(0),
        "OBJECT change color secondary" => Some(1),
        "OBJECT change color tertiary" => Some(2),
        "OBJECT change color quaternary" => Some(3),
        _ => None,
    }
}

/// The passes of one layer of `shader`, in template order. `load` reads a tag
/// by path, extension and group; a shader with no template has no passes.
pub(in crate::app) fn resolve_h2_layer_passes<T: std::borrow::Borrow<TagFile>>(
    shader: &TagFile,
    mut load: impl FnMut(&str, &str, &[u8; 4]) -> Option<T>,
    layer: &str,
    implementation: usize,
) -> Result<Vec<Dx9Pass>, String> {
    let root = shader.root();
    let Some(template_path) = root
        .read_tag_ref_path("template")
        .filter(|path| !path.is_empty())
    else {
        return Ok(Vec::new());
    };
    let template = load(&template_path, "shader_template", b"stem")
        .ok_or_else(|| format!("Cannot read {template_path}"))?;
    let template_root = template.borrow().root();
    let shader_levels = template_applied(shader_parameters(root), template_root);
    let template_levels = template_parameters(template_root);

    let mut passes = Vec::new();
    for entry in path_elements(template_root, "LODs[0]/pass") {
        if entry.read_enum_option("layer").as_deref() != Some(layer) {
            continue;
        }
        let path = entry.read_tag_ref_path("pass").unwrap_or_default();
        let pass =
            load(&path, "shader_pass", b"spas").ok_or_else(|| format!("Cannot read {path}"))?;
        passes.push(read_pass(
            &path,
            pass.borrow().root(),
            implementation,
            &shader_levels,
            &template_levels,
        )?);
    }
    Ok(passes)
}

#[cfg(test)]
mod tests {
    use super::{cull_from_mode, read_cull};
    use crate::app::model_preview::dx9::passes::Dx9Cull;
    use crate::app::model_preview::harness::kit::kit_read;
    use crate::core::game::GameId;

    /// The old rule culled every pass as the frame does; `none` draws both
    /// sides and `CCW` the side `CW` culls (the control: the old rule is
    /// right for `CW` and an empty block, wrong for the other two).
    #[test]
    fn the_cull_state_picks_the_faces() {
        let old_rule = |_: Option<&str>| Dx9Cull::Frame;
        assert_eq!(cull_from_mode(Some("none")), Dx9Cull::None);
        assert_ne!(old_rule(Some("none")), cull_from_mode(Some("none")));
        assert_eq!(cull_from_mode(Some("CCW")), Dx9Cull::Front);
        assert_ne!(old_rule(Some("CCW")), cull_from_mode(Some("CCW")));
        assert_eq!(cull_from_mode(Some("CW")), Dx9Cull::Frame);
        assert_eq!(cull_from_mode(None), Dx9Cull::Frame, "an empty block is the compiler's CW");
    }

    /// With `BLAM_TEST_H2EK`: the kit's passes as the survey found them —
    /// a lightmap pass with an empty block culls as the frame, the
    /// decorator's lightmap and `water_static` draw both sides, and
    /// `shadow_generate`'s implementations 1, 2 and 3 are CW, CCW, CW.
    #[test]
    fn kit_passes_carry_their_cull_state() {
        let Some(read) = kit_read(GameId::Halo2) else {
            eprintln!("kit_passes_carry_their_cull_state: kit skipped");
            return;
        };
        let cull = |path: &str, implementation: usize| {
            let pass = read(path, "shader_pass", b"spas").unwrap_or_else(|| panic!("cannot read {path}"));
            let implementation = pass
                .root()
                .descend(&format!("implementations[{implementation}]"))
                .unwrap_or_else(|| panic!("{path} has no implementation {implementation}"));
            read_cull(implementation)
        };
        let found = [
            ("shaders\\shader_passes\\lightmap\\lightmap_tex_detail", 0, Dx9Cull::Frame),
            ("shaders\\shader_passes\\lightmap\\decorator", 0, Dx9Cull::None),
            ("shaders\\shader_passes\\water\\water_static", 0, Dx9Cull::None),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 1, Dx9Cull::Frame),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 2, Dx9Cull::Front),
            ("shaders\\shader_passes\\shadow\\shadow_generate", 3, Dx9Cull::Frame),
        ];
        for (path, implementation, expected) in found {
            let got = cull(path, implementation);
            eprintln!("NOTE {path} [{implementation}]: {got:?}");
            assert_eq!(got, expected, "{path} implementation {implementation}");
        }
    }

    /// F16 H2-ZANZ, with `BLAM_TEST_H2EK`: the compiler's rule
    /// (`halo2_mcc_tool.exe` `sub_8C3220`) on `tex_bump_detail_blend`.
    /// `base_map` (no `bitmap animation flags`) refuses every bitmap
    /// property; the controls: `detail_map` (flag `scale`) takes `bitmap
    /// scale x`/`y` but not `uniform` or a translation, a colour parameter
    /// takes its `color`, and a name the template lacks takes nothing.
    #[test]
    fn kit_template_flags_pick_the_animations_the_compiler_applies() {
        use super::{template_parameter, template_takes_animation};
        let Some(read) = kit_read(GameId::Halo2) else {
            eprintln!("kit_template_flags_pick_the_animations_the_compiler_applies: kit skipped");
            return;
        };
        let path = "shaders\\shader_templates\\opaque\\tex_bump_detail_blend";
        let template = read(path, "shader_template", b"stem").unwrap_or_else(|| panic!("cannot read {path}"));
        let root = template.root();
        let takes = |name: &str, property: &str| template_takes_animation(template_parameter(root, name), property);
        for property in ["bitmap scale uniform", "bitmap scale x", "bitmap scale y", "bitmap translation x", "bitmap rotation angle"] {
            assert!(!takes("base_map", property), "base_map takes no {property}");
        }
        assert!(takes("detail_map", "bitmap scale x") && takes("detail_map", "bitmap scale y"));
        assert!(!takes("detail_map", "bitmap scale uniform") && !takes("detail_map", "bitmap translation x"));
        assert!(takes("diffuse_color", "color"));
        assert!(template_parameter(root, "no_such_parameter").is_none() && !takes("no_such_parameter", "bitmap scale x"));
    }
}
