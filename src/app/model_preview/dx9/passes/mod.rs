//! The dx9 pass model Halo CE and Halo 2 draw through: the layers in the
//! game's order, the default and shadow lights, a pass's blend, depth,
//! textures and animated constants, the draw pass the renderer binds, and the
//! objects' change colors. Halo 2's templates are read into it in
//! `h2::shader`; Halo CE's shaders in `ce::shaders`.



#[allow(unused_imports)]
use crate::app::model_preview::common::named_function::tag_function_at;
#[allow(unused_imports)]
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::common::image::Image;
use super::stage::{DX9_TEXTURE_ROWS, Dx9VertexStage};
use crate::core::shader_translate::SamplerKind;

mod layer;
pub(in crate::app::model_preview) use layer::*;
mod lights;
pub(in crate::app::model_preview) use lights::*;
mod shadow;
pub(in crate::app::model_preview) use shadow::*;
mod blend;
pub(in crate::app::model_preview) use blend::*;
mod pass;
pub(in crate::app::model_preview) use pass::*;
mod animation;
pub(in crate::app::model_preview) use animation::*;
mod globals;
pub(in crate::app::model_preview) use globals::*;
#[cfg(test)]
mod tests;
