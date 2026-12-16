//! Halo 2's gel mask pass: a frustum light's gel alpha laid into the target
//! before the light's pass.

use blam_render::rasterizer::rasterizer_shader_include::fill;
use crate::app::model_preview::dx9::passes::Dx9Compare;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use crate::app::model_preview::dx9::passes::PASS_GLSL_VERSION;
use crate::app::model_preview::dx9::passes::shadow_pass;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;

/// The gel mask a frustum light with a gel draws first: the gel's alpha into
/// the target's, where the lit pass is.
pub(in crate::app::model_preview) fn gel_mask_pass() -> (Dx9Layer, Dx9DrawPass) {
    (
        Dx9Layer::GelMask,
        Dx9DrawPass {
            channels: [false, false, false, true],
            ..shadow_pass(
                Dx9VertexStage::LightGel,
                fill(
                    include_str!("shaders/gel_mask.frag"),
                    &[("version", &PASS_GLSL_VERSION)],
                ),
                Dx9Compare::Equal,
                false,
            )
        },
    )
}
