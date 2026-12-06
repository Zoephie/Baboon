//! The lens flare pass, compiled from the kit's shader.

use crate::app::model_preview::load::TagReader;

/// `rasterizer_globals`' explicit shader 46, `lens_flare`, whose one
/// technique's `screen` pass draws every reflection.
const LENS_FLARE: usize = 46;

pub(crate) fn h4_flare_pass(
    reader: &TagReader,
) -> Result<crate::app::model_preview::gen3::shaders::Gen3Pass, String> {
    use crate::app::model_preview::h4::materials::shaders::{
        ExplicitStage, h4_explicit_path, h4_program, translate_technique,
    };
    use crate::core::hlsl::emit::Stage;
    let vertex_path = h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Vertex)?;
    let vertex_program = h4_program(reader, &vertex_path)?;
    let vertex = translate_technique(&vertex_program, 0, "screen", Stage::Vertex)?;
    let pixel_path = h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Pixel)?;
    // Both stages are usually the one effect, parsed once a load either way.
    let pixel_program = h4_program(reader, &pixel_path)?;
    let pixel = translate_technique(&pixel_program, 0, "screen", Stage::Pixel)?;
    Ok(crate::app::model_preview::gen3::shaders::pass_of(vertex, pixel))
}
