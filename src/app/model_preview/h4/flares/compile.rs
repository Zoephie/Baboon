//! The lens flare pass, compiled from the kit's shader.

use crate::app::model_preview::load::TagReader;

/// `rasterizer_globals`' explicit shader 46, `lens_flare`, whose one
/// technique's `screen` pass draws every reflection.
const LENS_FLARE: usize = 46;

pub(crate) fn h4_flare_pass(
    reader: &TagReader,
) -> Result<blam_shade::shader_compiler::shader_compiler_gen3::Gen3Pass, String> {
        use crate::app::model_preview::h4::materials::shaders::{h4_explicit_path, h4_program};
    use blam_shade::shader_compiler::material_shader_halo4::{ExplicitStage, translate_technique};
    use blam_shade::hlsl::emit::Stage;
    let vertex_path = h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Vertex)?;
    let vertex_program = h4_program(reader, &vertex_path)?;
    let vertex = translate_technique(&vertex_program, 0, "screen", Stage::Vertex)?;
    let pixel_path = h4_explicit_path(reader, LENS_FLARE, ExplicitStage::Pixel)?;
    // Both stages are usually the one effect, parsed once a load either way.
    let pixel_program = h4_program(reader, &pixel_path)?;
    let pixel = translate_technique(&pixel_program, 0, "screen", Stage::Pixel)?;
    Ok(blam_shade::shader_compiler::shader_compiler_gen3::pass_of(
        vertex,
        pixel,
        crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES,
    ))
}
