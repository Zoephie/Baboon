//! The model shaders' passes (`soso`, `senv`).

use blam_sim::render::pass_animation_halo1::CeModelAnimation;
use blam_sim::render::pass_animation_halo1::color_channel;
use blam_sim::render::pass_animation_halo1::read_model_animation;
use blam_sim::render_methods::render_method_options_halo1::CeDetailFunction;
use blam_sim::render_methods::render_method_options_halo1::CeDetailMask;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use super::base::{
    ALPHA_REFERENCE, AMBIENT, COMMON_FILE, FIRST_LIGHT_COLOR, FIRST_LIGHT_DIRECTION, GREY,
    REFLECTION_TINT, SECOND_LIGHT_COLOR, SECOND_LIGHT_DIRECTION, ShaderFlags, WHITE, flat,
    read_shader_source, shader_directory, source_error, texture,
};
use super::transparent::MODEL_DECAL_DEPTH_BIAS;
use super::{
    DX9_TEXTURE_ROWS, Dx9Blend, Dx9BlendEquation, Dx9BlendFactor, Dx9Compare, Dx9Cull, Dx9Depth,
    Dx9DrawPass, Dx9VertexStage, Image, PASS_GLSL_VERSION, PassAnimation, SamplerKind, TagReader,
    TranslatedFxShader, translate_fx,
};
use blam_sim::tag_files::tag_fields as fields;
use blam_tags::TagStruct;
use std::sync::Arc;

/// `model_common.h` translated.
pub(in crate::app::model_preview) type CeModelCommon = Arc<TranslatedFxShader>;

/// `model_common.h` from the kit's `shaders\fx` folder, under the kit root,
/// or why it can't be.
pub(super) fn read_common(reader: &TagReader) -> Result<CeModelCommon, String> {
    let directory = shader_directory(reader)
        .ok_or_else(|| "the shader source is read from an editing kit's folder".to_owned())?;
    let read = |name: &str| read_shader_source(&directory, name);
    translate_fx(COMMON_FILE, PASS_GLSL_VERSION, &[], read)
        .map(Arc::new)
        .map_err(|error| source_error(&directory, &error))
}

/// A `real_argb_color` of tag fields: brightness, then a color.
struct ReflectionColor {
    brightness: f32,
    color: [f32; 3],
}

/// What `ShaderModel` is called with and fed, whichever group asked.
struct ModelPass<'a> {
    environment: bool,
    detail_mask: CeDetailMask,
    detail_function: CeDetailFunction,
    detail_before_reflection: bool,
    alpha_test: bool,
    decal: bool,
    two_sided: bool,
    base: Option<Arc<Image>>,
    detail: Option<Arc<Image>>,
    multipurpose: Option<Arc<Image>>,
    reflection: Option<Arc<Image>>,
    base_scale: [f32; 2],
    detail_scale: [f32; 2],
    self_illumination: [f32; 4],
    change_color: Option<usize>,
    animation: Option<CeModelAnimation>,
    translucency: f32,
    reflection_distances: [f32; 2],
    perpendicular: ReflectionColor,
    parallel: ReflectionColor,
    common: &'a TranslatedFxShader,
}

fn tinted(color: &ReflectionColor) -> [f32; 4] {
    let [alpha, red, green, blue] = REFLECTION_TINT;
    [
        color.color[0] * red,
        color.color[1] * green,
        color.color[2] * blue,
        color.brightness * alpha,
    ]
}

fn build_passes(pass: ModelPass<'_>) -> Vec<Dx9DrawPass> {
    let common = pass.common;
    let fragment = common.entry(&format!(
        "ShaderModel(i, {}, {}, {}, {}, false)",
        i32::from(pass.environment),
        pass.detail_mask.number(),
        pass.detail_function.number(),
        pass.detail_before_reflection,
    ));
    let depth = Dx9Depth {
        compare: Some(Dx9Compare::LessOrEqual),
        write: !pass.decal,
    };
    let mut draw = Dx9DrawPass::new(Dx9VertexStage::CeModel, fragment, depth);
    draw.channels = [true, true, true, false];
    if pass.decal {
        draw.depth_bias = MODEL_DECAL_DEPTH_BIAS;
        draw.blend = Some(Dx9Blend {
            equation: Dx9BlendEquation::Add,
            source: Dx9BlendFactor::SrcAlpha,
            destination: Dx9BlendFactor::OneMinusSrcAlpha,
            constant: [0; 4],
        });
    }
    draw.textures = vec![
        texture(
            0,
            SamplerKind::Texture2D,
            pass.base.or_else(|| Some(flat(WHITE))),
        ),
        texture(
            1,
            SamplerKind::Texture2D,
            pass.detail.or_else(|| Some(flat(GREY))),
        ),
        texture(
            2,
            SamplerKind::Texture2D,
            pass.multipurpose.or_else(|| Some(flat(WHITE))),
        ),
        texture(3, SamplerKind::Cube, pass.reflection),
    ];
    let mut animation = pass.animation;
    if let (Some(animation), Some(register)) =
        (&mut animation, common.register("c_self_illumination_color"))
    {
        animation
            .colors
            .iter_mut()
            .for_each(|color| color.register = register);
    }
    if let (Some(channel), Some(register)) =
        (pass.change_color, common.register("c_primary_change_color"))
    {
        draw.change_colors = (0..3)
            .map(|component| (register, component, channel))
            .collect();
    }
    let mut constant = |name: &str, value: [f32; 4]| {
        if let Some(register) = common.register(name) {
            draw.constants.push((register, value));
        }
    };
    constant("c_primary_change_color", [1.0; 4]);
    // With no fog: the sky's share is none and the scene's all.
    constant("c_fog_color_correction_0", [0.0, 0.0, 0.0, 1.0]);
    constant("c_fog_color_correction_E", [0.0; 4]);
    constant("c_fog_color_correction_1", [0.0; 4]);
    constant("c_self_illumination_color", pass.self_illumination);
    constant(
        "c_alpha_ref",
        [if pass.alpha_test {
            ALPHA_REFERENCE
        } else {
            0.0
        }; 4],
    );
    constant("c_fog_color", [0.0; 4]);

    let vector = |[x, y, z]: [f32; 3]| [x, y, z, 0.0];
    let mut rows = [[0.0; 4]; DX9_TEXTURE_ROWS];
    rows[0] = [pass.base_scale[0], 0.0, 0.0, 0.0];
    rows[1] = [0.0, pass.base_scale[1], 0.0, 0.0];
    rows[2] = [pass.detail_scale[0], pass.detail_scale[1], 0.0, 0.0];
    rows[3] = [pass.translucency, 1.0, 0.0, 0.0];
    rows[4] = vector(AMBIENT);
    rows[5] = vector(FIRST_LIGHT_COLOR);
    rows[6] = vector(SECOND_LIGHT_DIRECTION);
    rows[7] = vector(SECOND_LIGHT_COLOR);
    let [falloff, cutoff] = pass.reflection_distances;
    rows[8] = [cutoff, falloff, 0.0, 0.0];
    draw.texture_rows = rows;
    draw.light_direct = FIRST_LIGHT_DIRECTION;
    draw.own_animation = animation.map(|animation| Arc::new(animation) as Arc<dyn PassAnimation>);

    let perpendicular = tinted(&pass.perpendicular);
    let parallel = tinted(&pass.parallel);
    draw.tint_facing = std::array::from_fn(|at| perpendicular[at] - parallel[at]);
    draw.tint_glancing = parallel;
    if !pass.two_sided {
        return vec![draw];
    }
    // The game draws the far side again, with its normals turned to face.
    let mut back = draw.clone();
    draw.cull = Dx9Cull::Back;
    back.cull = Dx9Cull::Front;
    back.texture_rows[3][1] = -1.0;
    vec![draw, back]
}

pub(super) const LAYER_GROUPS: [(&str, &[u8; 4]); 3] = [
    ("shader_transparent_generic", b"sotr"),
    ("shader_transparent_chicago", b"schi"),
    ("shader_transparent_chicago_extended", b"scex"),
];

/// The transparent shaders drawn alone, with no extra layers of their own.
pub(super) const SINGLE_GROUPS: [(&str, &[u8; 4]); 4] = [
    ("shader_transparent_glass", b"sgla"),
    ("shader_transparent_meter", b"smet"),
    ("shader_transparent_water", b"swat"),
    ("shader_transparent_plasma", b"spla"),
];

/// The extension of a transparent shader group an extra layer can name, or
/// none for a group the preview does not draw as a layer.
pub(super) fn layer_extension(group: [u8; 4]) -> Option<&'static str> {
    LAYER_GROUPS
        .iter()
        .chain(&SINGLE_GROUPS)
        .find(|(_, known)| **known == group)
        .map(|(extension, _)| *extension)
}

/// The passes of a `shader_model` or `shader_environment`, empty for any other
/// group and where the kit has no shaders, which keeps the slots drawing.
pub(in crate::app::model_preview) fn ce_model_passes(
    reader: &TagReader,
    root: TagStruct<'_>,
    group: [u8; 4],
    flags: &ShaderFlags<'_>,
    common: &mut Option<Result<CeModelCommon, String>>,
    bitmap: &mut impl FnMut(&str, SamplerKind) -> Option<Arc<Image>>,
) -> Result<Vec<Dx9DrawPass>, String> {
    if !matches!(&group, b"soso" | b"senv") {
        return Ok(Vec::new());
    }
    let common = common.get_or_insert_with(|| read_common(reader)).clone()?;
    let has = |flag: &str| flags.has(flag);
    let mut map = |name: &str, kind| fields::ref_path(root, name).and_then(|path| bitmap(&path, kind));
    let real = |name: &str| fields::real_or(root, name, 0.0);
    let rgb = |name: &str| fields::rgb(root, name);
    let pass = if &group == b"soso" {
        let detail_mask = CeDetailMask::read(root, "detail mask").unwrap_or_default();
        let decal = has("alpha-blended decal");
        let scales = blam_sim::render::render_method_resolve_halo1::ModelShaderScales::of(root);
        let base_scale = scales.map;
        let xbox_order = if has("multipurpose map uses OG Xbox channel order") {
            1.0
        } else {
            0.0
        };
        ModelPass {
            environment: false,
            detail_mask,
            detail_function: CeDetailFunction::read(root, "detail function").unwrap_or_default(),
            detail_before_reflection: !has("detail after reflection"),
            alpha_test: !decal && !has("not alpha-tested"),
            decal,
            two_sided: has("two-sided"),
            base: map("base map", SamplerKind::Texture2D),
            detail: map("detail map", SamplerKind::Texture2D),
            multipurpose: map("multipurpose map", SamplerKind::Texture2D),
            reflection: map("reflection cube map", SamplerKind::Cube),
            base_scale,
            detail_scale: [scales.detail, scales.detail * scales.detail_v],
            self_illumination: [0.0, 0.0, 0.0, xbox_order],
            change_color: color_channel(root, "change color source"),
            animation: Some(read_model_animation(root, base_scale, detail_mask)),
            translucency: real("translucency"),
            reflection_distances: reflection_distances(
                real("reflection falloff distance"),
                real("reflection cutoff distance"),
            ),
            perpendicular: ReflectionColor {
                brightness: real("perpendicular brightness"),
                color: rgb("perpendicular tint color"),
            },
            parallel: ReflectionColor {
                brightness: real("parallel brightness"),
                color: rgb("parallel tint color"),
            },
            common: &common,
        }
    } else {
        let alpha_tested = has("alpha-tested");
        let scale = fields::scale_or_one(root.read_real("primary detail map scale"));
        ModelPass {
            environment: true,
            detail_mask: CeDetailMask::None,
            detail_function: CeDetailFunction::read(root, "detail map function")
                .unwrap_or_default(),
            detail_before_reflection: true,
            alpha_test: alpha_tested,
            decal: false,
            two_sided: false,
            base: map("base map", SamplerKind::Texture2D),
            detail: map("primary detail map", SamplerKind::Texture2D),
            multipurpose: if alpha_tested {
                map("bump map", SamplerKind::Texture2D)
            } else {
                None
            },
            reflection: map("reflection cube map", SamplerKind::Cube),
            base_scale: [1.0; 2],
            detail_scale: [scale; 2],
            self_illumination: [0.0; 4],
            change_color: None,
            animation: None,
            translucency: 0.0,
            reflection_distances: [0.0; 2],
            // The reflection takes its colors from the specular section.
            perpendicular: ReflectionColor {
                brightness: real("perpendicular brightness"),
                color: rgb("perpendicular color"),
            },
            parallel: ReflectionColor {
                brightness: real("parallel brightness"),
                color: rgb("parallel color"),
            },
            common: &common,
        }
    };
    Ok(build_passes(pass))
}

/// A `shader_model`'s `reflection falloff distance` and `reflection cutoff
/// distance` as `shader_model_postprocess` (MCC 0x5A6250, sapien) leaves
/// them: both 0 (no distance fade) when the falloff is not below the cutoff
/// or the cutoff is not above 0.
pub(super) fn reflection_distances(falloff: f32, cutoff: f32) -> [f32; 2] {
    if falloff >= cutoff || cutoff <= 0.0 { [0.0, 0.0] } else { [falloff, cutoff] }
}

#[cfg(test)]
mod reflection_distance_tests {
    use super::reflection_distances;

    /// The postprocess's rule: a falloff at or past the cutoff, or a cutoff
    /// of 0 or less, turns the fade off. Control: a falloff below a positive
    /// cutoff is kept.
    #[test]
    fn a_reflection_fade_the_game_drops_is_dropped() {
        assert_eq!(reflection_distances(5.0, 3.0), [0.0, 0.0], "falloff past the cutoff");
        assert_eq!(reflection_distances(3.0, 3.0), [0.0, 0.0], "falloff at the cutoff");
        assert_eq!(reflection_distances(-2.0, -1.0), [0.0, 0.0], "a cutoff below 0");
        assert_eq!(reflection_distances(0.0, 0.0), [0.0, 0.0]);
        assert_eq!(reflection_distances(2.0, 6.0), [2.0, 6.0], "control: a falloff below a positive cutoff");
    }
}
