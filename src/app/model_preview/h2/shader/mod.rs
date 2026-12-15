//! Halo 2's shader templates read into passes: a shader names a template,
//! whose LODs list passes by layer. Each pass reads its bitmaps, values and
//! colors by parameter name, and the game looks a name up in the shader, then
//! the template, then the pass. A parameter the pass gives a `source extern`
//! is filled at runtime instead. The passes become [`Dx9DrawPass`]es here too.
//!
//! Only LOD 0 is read. An object draws transparent passes with implementation
//! 0 and lightmap passes with `H2_OBJECT_LIGHTMAP_IMPLEMENTATION`, as the game
//! chooses them for something with no lightmap of its own.

use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use blam_sim::render::render_globals_dx9::DX9_TEXTURE_ROWS;
use blam_sim::objects::object_functions::object_input;
use blam_sim::bitmaps::bitmap_texels::TextureImage;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_shade::translate::translate_halo2::{ConstantBinding, PixelShaderOptions, translate};
use blam_shade::translate::SamplerBinding;
use blam_tags::render_method::{AlphaCompare, AlphaTest};
use blam_tags::bitmap::SamplerKind;

mod passes;
pub(in crate::app::model_preview) mod resolve;
mod stages;
mod template;
pub(in crate::app::model_preview) use passes::*;
mod constants;
pub(in crate::app::model_preview) mod decorator_stage;
pub(in crate::app::model_preview) use constants::*;
#[cfg(test)]
mod tests;
pub(in crate::app::model_preview) mod level_resolve;
