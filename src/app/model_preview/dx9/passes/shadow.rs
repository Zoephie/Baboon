//! The self-shadow passes, and the plain pass the games' own shadow passes
//! are made from.

use blam_render::rasterizer::rasterizer_shader_include::fill;
use super::Dx9VertexStage;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::render_lights_dx9::SHADOW_BIAS;
use super::pass::{Dx9Compare, Dx9Depth, Dx9DrawPass, PASS_GLSL_VERSION, identity_rows};

/// A pass of the self shadow's: no blend, bias or textures, culling by the
/// frame, testing depth by `compare` and writing it if `write`.
pub(in crate::app::model_preview) fn shadow_pass(
    stage: Dx9VertexStage,
    fragment: String,
    compare: Dx9Compare,
    write: bool,
) -> Dx9DrawPass {
    Dx9DrawPass {
        channels: [false; 4],
        texture_rows: identity_rows(),
        ..Dx9DrawPass::new(
            stage,
            fragment,
            Dx9Depth {
                compare: Some(compare),
                write,
            },
        )
    }
}

/// The passes behind the preview's own key light shadow. Under the default
/// lights the game draws no shadows at all: layers 10 and 11 only run for a
/// light object that casts them. The games add their own beside these (see
/// `load::games::shadow_passes`).
pub(crate) fn dx9_shadow_passes() -> [(Dx9Layer, Dx9DrawPass); 2] {
    let pass = shadow_pass;
    [
        (
            Dx9Layer::ShadowCaster,
            pass(
                Dx9VertexStage::ShadowCaster,
                format!("{PASS_GLSL_VERSION}void main() {{}}\n"),
                Dx9Compare::LessOrEqual,
                true,
            ),
        ),
        (
            Dx9Layer::ShadowMask,
            pass(
                Dx9VertexStage::ShadowMask,
                fill(
                    include_str!("shaders/shadow_mask.frag"),
                    &[
                        ("version", &PASS_GLSL_VERSION),
                        ("bias", &format!("{SHADOW_BIAS:.4}")),
                    ],
                ),
                Dx9Compare::Equal,
                false,
            ),
        ),
    ]
}
