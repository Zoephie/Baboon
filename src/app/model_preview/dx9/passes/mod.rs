//! The dx9 pass model Halo CE and Halo 2 draw through: the layers in the
//! game's order, the default and shadow lights, a pass's blend, depth,
//! textures and animated constants, the draw pass the renderer binds, and the
//! objects' change colors. Halo 2's templates are read into it in
//! `h2::shader`; Halo CE's shaders in `ce::shaders`.



#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use crate::app::model_preview::functions::FunctionValues;
use blam_sim::bitmaps::bitmap_images::Image;
use super::stage::{DX9_TEXTURE_ROWS, Dx9VertexStage};
use crate::core::shader_translate::SamplerKind;

pub(in crate::app::model_preview) use blam_sim::render::render_layers_dx9::*;
pub(in crate::app::model_preview) use blam_sim::render::render_lights_dx9::*;
mod shadow;
pub(in crate::app::model_preview) use shadow::*;
pub(in crate::app::model_preview) use blam_sim::render::render_blend_dx9::*;
mod pass;
pub(in crate::app::model_preview) use pass::*;
pub(in crate::app::model_preview) use blam_sim::render::pass_animation_dx9::*;
pub(in crate::app::model_preview) use blam_sim::render::render_globals_dx9::*;
#[cfg(test)]
mod tests;
