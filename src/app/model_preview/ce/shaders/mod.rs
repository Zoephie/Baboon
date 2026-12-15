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
use blam_sim::render::pass_animation_dx9::PassAnimation;
use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_sim::render::render_blend_dx9::Dx9BlendEquation;
use blam_sim::render::render_blend_dx9::Dx9BlendFactor;
use crate::app::model_preview::dx9::passes::Dx9Compare;
use crate::app::model_preview::dx9::passes::Dx9Cull;
use crate::app::model_preview::dx9::passes::Dx9Depth;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use crate::app::model_preview::dx9::passes::Dx9DrawTexture;
use crate::app::model_preview::dx9::passes::Dx9TextureSource;
use crate::app::model_preview::dx9::passes::PASS_GLSL_VERSION;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS;
use blam_sim::render::render_blend_halo1::FramebufferBlend;
use crate::core::shader_translate::ce::{TranslatedFxShader, translate_fx};
use crate::core::shader_translate::SamplerKind;

mod base;
pub(in crate::app::model_preview) mod resolve;
pub(in crate::app::model_preview) use base::*;
#[allow(unused_imports)]
use blam_sim::math::periodic_functions_halo1::*;
#[allow(unused_imports)]
#[allow(unused_imports)]
use blam_sim::render::pass_animation_halo1::*;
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
#[allow(unused_imports)]
use blam_sim::render::render_water_halo1::water_ripple_registers;
pub(in crate::app::model_preview) use camo::*;
#[cfg(test)]
mod tests;
