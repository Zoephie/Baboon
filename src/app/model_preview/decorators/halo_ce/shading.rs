//! Halo CE's detail objects with Game Shaders: their colour as Sapien bakes
//! it, and their pass as the game draws it.
//!
//! The pass (`_rasterizer_detail_objects_begin`, 360 0x83712F18) translates
//! the kit's `shaders\vsh\detail_object_type0.vsh` (screen-facing) or
//! `type1.vsh` (viewer-facing) and `shaders\psh\modulate.psh`, blends by
//! alpha, tests depth without writing it, culls nothing, and writes colour
//! alone. The vertex shaders read their constants from tables
//! `detail_object_build_vertices` and the begin fill (`c13` to `c18`, every
//! type's from `c19` with no cap, then a sprite's from `c29`, over the types
//! past the tenth as in the game).

use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use crate::app::model_preview::dx9::passes::Dx9Compare;
use crate::app::model_preview::dx9::passes::Dx9Cull;
use crate::app::model_preview::dx9::passes::Dx9Depth;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use crate::app::model_preview::dx9::passes::Dx9DrawTexture;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_image;
use blam_tags::bitmap::SamplerKind;
use blam_shade::hlsl::emit::{Stage, TranslateOptions, translate};
use blam_shade::hlsl::parse::parse;
use blam_shade::hlsl::pre::{Lines, Preprocessor};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

/// Which way a collection's detail objects turn (`collection type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum DetailFacing {
    /// The eye's right and up (`detail_object_type0.vsh`).
    #[default]
    ScreenFacing,
    /// About the vertical, toward the eye (`detail_object_type1.vsh`).
    ViewerFacing,
}

impl DetailFacing {
    pub(crate) fn from_option_name(name: &str) -> Option<Self> {
        match name {
            "screen-facing" => Some(Self::ScreenFacing),
            "viewer-facing" => Some(Self::ViewerFacing),
            _ => None,
        }
    }

    fn vertex_shader(self) -> &'static str {
        match self {
            Self::ScreenFacing => "detail_object_type0.vsh",
            Self::ViewerFacing => "detail_object_type1.vsh",
        }
    }
}

/// Where a Halo CE editing kit keeps the shader source Game Shaders
/// translate, beside `shaders\fx`.
fn shader_folder(reader: &TagReader, folder: &str) -> Option<std::path::PathBuf> {
    Some(reader.kit_root()?.join("shaders").join(folder))
}

/// The pass a collection of `facing` draws its plate `plate` with.
pub(in crate::app::model_preview) fn detail_object_pass(
    reader: &TagReader,
    facing: DetailFacing,
    plate: &str,
) -> Result<Dx9DrawPass, String> {
    let vertex_folder =
        shader_folder(reader, "vsh").ok_or("no editing kit root for its shader source")?;
    let pixel_folder =
        shader_folder(reader, "psh").ok_or("no editing kit root for its shader source")?;
    let vertex = translate_file(&vertex_folder, facing.vertex_shader(), Stage::Vertex)?;
    let pixel = translate_file(&pixel_folder, "modulate.psh", Stage::Pixel)?;
    let (vertex, pixel) = (clamped_colors(&vertex), pixel_reading(&pixel, &vertex)?);
    let depth = Dx9Depth {
        compare: Some(Dx9Compare::LessOrEqual),
        write: false,
    };
    let mut pass = Dx9DrawPass::new(Dx9VertexStage::DetailObject(facing), pixel, depth);
    pass.vertex_source = Some(Arc::from(vertex));
    pass.blend = Some(Dx9Blend {
        equation: Dx9BlendEquation::Add,
        source: Dx9BlendFactor::SrcAlpha,
        destination: Dx9BlendFactor::OneMinusSrcAlpha,
        constant: [0; 4],
    });
    pass.cull = Dx9Cull::None;
    pass.channels = [true, true, true, false];
    pass.textures = vec![Dx9DrawTexture::image(
        0,
        SamplerKind::Texture2D,
        decode_image(reader, plate, SamplerKind::Texture2D, 0).map(Arc::new),
    )];
    Ok(pass)
}

/// The kit's `file` in `folder`, its includes beside it, translated.
fn translate_file(folder: &Path, file: &str, stage: Stage) -> Result<String, String> {
    let path = folder.join(file);
    let text =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut include = |name: &str, _: &str| {
        let text = std::fs::read_to_string(folder.join(name)).ok()?;
        Some((Arc::<str>::from(name), Arc::new(Lines::of(&text))))
    };
    let tokens = Preprocessor::new(&[], &mut include).run(&text)?;
    Ok(translate(&parse(&tokens)?, "main", stage, &TranslateOptions::default())?.source)
}

/// A translated vertex stage with its colours held to 0 to 1, as Direct3D
/// 9 holds a vertex shader's `oD0` and `oD1`: a detail object's fade runs
/// past either end of its range.
fn clamped_colors(vertex: &str) -> String {
    let Some(end) = vertex.rfind('}') else {
        return vertex.to_owned();
    };
    let mut clamps = String::new();
    for name in ["v_COLOR0", "v_COLOR1"] {
        if vertex.contains(&format!("out vec4 {name};")) {
            let _ = writeln!(clamps, "    {name} = clamp({name}, 0.0, 1.0);");
        }
    }
    format!("{}{clamps}{}", &vertex[..end], &vertex[end..])
}

/// A translated pixel stage reading what `vertex` writes: an input narrower
/// than the vertex stage's output (`modulate.psh` takes `TEXCOORD0` as two)
/// takes it whole and reads its first components; its sampler is the dx9
/// pass's first, `s0`.
fn pixel_reading(pixel: &str, vertex: &str) -> Result<String, String> {
    // The lines are read from the input as given while the copy is rewritten.
    let source = pixel;
    let mut pixel = source.to_owned();
    for line in source.lines() {
        let Some((width, name)) = line
            .strip_prefix("in vec")
            .and_then(|rest| rest.split_once(' '))
        else {
            continue;
        };
        let name = name.trim_end_matches(';');
        let (Ok(width), true) = (
            width.parse::<usize>(),
            vertex.contains(&format!("out vec4 {name};")),
        ) else {
            continue;
        };
        if width < 4 {
            let swizzle = &"xyzw"[..width];
            pixel = pixel.replace(line, &format!("in vec4 {name};"));
            pixel = pixel.replace(&format!(" = {name};"), &format!(" = {name}.{swizzle};"));
        }
    }
    if !pixel.contains("S0Tex") {
        return Err("modulate.psh samples no S0Tex".to_owned());
    }
    Ok(pixel.replace("S0Tex", "s0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A translated pixel stage takes what the vertex stage writes whole and
    /// reads its first components, and samples the pass's first unit.
    #[test]
    fn the_pixel_stage_reads_what_the_vertex_stage_writes() {
        let vertex = "out vec4 v_TEXCOORD0;\nvoid main() {\n    v_TEXCOORD0 = vec4(1.0);\n}\n";
        let pixel = "in vec2 v_TEXCOORD0;\nuniform sampler2D S0Tex;\nvoid main() {\n    vec2 hlsl_p0;\n    hlsl_p0 = v_TEXCOORD0;\n}\n";
        let read = pixel_reading(pixel, vertex).unwrap();
        assert!(
            read.contains("in vec4 v_TEXCOORD0;") && read.contains("hlsl_p0 = v_TEXCOORD0.xy;"),
            "{read}"
        );
        assert!(read.contains("uniform sampler2D s0;"), "{read}");
        let clamped =
            clamped_colors("out vec4 v_COLOR0;\nvoid main() {\n    v_COLOR0 = vec4(2.0);\n}\n");
        assert!(
            clamped.ends_with("    v_COLOR0 = clamp(v_COLOR0, 0.0, 1.0);\n}\n"),
            "{clamped}"
        );
    }
}
