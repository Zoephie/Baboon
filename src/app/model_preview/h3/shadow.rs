//! Halo 3's and ODST's self shadow: drawn through the dx9 passes with its
//! own map size, bias and light, and applied after the opaque pass.

use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use crate::app::model_preview::dx9::passes::Dx9Compare;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use crate::app::model_preview::dx9::passes::PASS_GLSL_VERSION;
use crate::app::model_preview::dx9::passes::shadow_pass;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::probe::{dominant_light, frame_probe, gen3_shadow_alpha};

/// `c_rasterizer::render_globals.k_shadow_resolution`.
pub(in crate::app::model_preview) const H3_SHADOW_MAP_SIZE: i32 = 512;

/// `set_shadow_generate_mode`'s bias, the second in depth units.
pub(in crate::app::model_preview) const H3_SHADOW_SLOPE_BIAS: f32 = 1.414;

pub(in crate::app::model_preview) const H3_SHADOW_DEPTH_BIAS: f32 = 0.003;

/// Which way an object's shadow falls from and how dark it is: the dominant
/// light, whose shadow fades out as the probe grows even.
pub(in crate::app::model_preview) fn h3_shadow_light(frame: &ModelGpuFrame) -> ([f32; 3], f32) {
    let ([x, y, z, _], _, contrast) = dominant_light(&frame_probe(frame));
    ([x, y, z], gen3_shadow_alpha(contrast))
}

pub(in crate::app::model_preview) const H3_SHADOW_APPLY_BIAS: f32 = -0.00002;

/// `shadow_apply_bilinear`'s pixel shader in the preview's box: one object
/// filling the map. `FASTER_SHADOWS` at `DX_VERSION` 11 leaves no slope to bias
/// by, that being the shadow generate's own.
pub(in crate::app::model_preview) const H3_SHADOW_APPLY: &str =
    include_str!("shaders/shadow_apply.glsl");

/// The self shadow's apply after the opaque pass, through the dx9 shadow
/// passes' mask stage: the map's shadow multiplied over what drew.
pub(in crate::app::model_preview) fn shadow_apply_pass() -> (Dx9Layer, Dx9DrawPass) {
    (
        Dx9Layer::ShadowApply,
        Dx9DrawPass {
            depth_bias: H3_SHADOW_APPLY_BIAS,
            // The accumulation's alpha is what covers the background.
            channels: [true, true, true, false],
            blend: Some(Dx9Blend {
                equation: Dx9BlendEquation::Add,
                source: Dx9BlendFactor::Zero,
                destination: Dx9BlendFactor::SrcAlpha,
                constant: [0; 4],
            }),
            ..shadow_pass(
                Dx9VertexStage::ShadowMask,
                format!("{PASS_GLSL_VERSION}{H3_SHADOW_APPLY}"),
                // The lit pass's depth is another program's: near, not equal.
                Dx9Compare::LessOrEqual,
                false,
            )
        },
    )
}
