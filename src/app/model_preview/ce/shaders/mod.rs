//! Halo CE's model shaders as draw passes.
//!
//! `shader_model` and a `shader_environment` on a model both draw through
//! `ShaderModel()` in the kit's `fx/model_common.h`. What feeds it follows
//! `rasterizer_model_draw_model_shader_pp` and
//! `rasterizer_model_draw_environment_shader_pp`; the lighting is
//! `default_object_lighting`, what the game falls back on with no level.

#[allow(unused_imports)]
use blam_sim::math::random_math::high16_times_inverse_65535;
#[allow(unused_imports)]
use blam_sim::math::random_math::lcg_step;
use crate::app::model_preview::load::TagReader;

use blam_sim::tag_files::tag_fields::argb;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::tag_files::tag_fields::has_flag_in_any;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::dx9::passes::PassAnimation;
use crate::app::model_preview::dx9::passes::{
    Dx9Blend, Dx9BlendEquation, Dx9BlendFactor, Dx9Compare, Dx9Cull, Dx9Depth, Dx9DrawPass,
    Dx9DrawTexture, Dx9TextureSource, PASS_GLSL_VERSION,
};
use crate::app::model_preview::dx9::stage::{DX9_TEXTURE_ROWS, Dx9VertexStage};
use blam_sim::effects::halo1::blend::FramebufferBlend;
use crate::core::shader_translate::ce::{TranslatedFxShader, translate_fx};
use crate::core::shader_translate::SamplerKind;

mod base;
pub(in crate::app::model_preview) mod resolve;
pub(in crate::app::model_preview) use base::*;
pub(in crate::app::model_preview) use blam_sim::effects::halo1::periodic::*;
#[allow(unused_imports)]
pub(in crate::app::model_preview) use blam_sim::effects::halo1::shader_animation::*;
mod model;
pub(in crate::app::model_preview) use model::*;
mod transparent;
pub(in crate::app::model_preview) use transparent::*;
mod camo;
mod numeric;
pub(in crate::app::model_preview) use numeric::*;
mod glass;
mod special;
#[cfg(test)]
mod water;
pub(in crate::app::model_preview) use blam_sim::effects::halo1::shader_water::water_ripple_registers;
pub(in crate::app::model_preview) use camo::*;
#[cfg(test)]
mod tests;
