//! Resolving a render_model's materials to the textures a shaded preview samples.
//! This is the shared part: the dispatcher, the texture slots, the caches and
//! the bitmap binding and decode every game uses. Each game's own shader
//! resolution is its folder's `materials.rs`. GL upload and drawing belong to
//! the renderer, and geometry to the preview conversion beside it.

use blam_sim::bitmaps::bitmap_images::Image;
#[cfg(test)]
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::render_layers_dx9::DX9_LAYER_COUNT;
use super::dx9::passes::Dx9DrawPass;
use super::gen3::shaders::{Gen3Material, Gen3Sources};
use blam_sim::render_methods::render_method_types::Gen3Shield;
use blam_tags::bitmap::SamplerKind;

use super::gen3::materials::{
    gen3_xform, prepare_gen3_material, reference_shader, shader_version_update,
};

mod slots;
pub(in crate::app) use slots::*;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_texels::*;
mod textures;
pub(in crate::app) use textures::*;
mod caches;
pub(in crate::app::model_preview) use caches::*;
mod resolve;
pub(in crate::app) use resolve::*;
#[allow(unused_imports)]
use blam_sim::render::rasterizer_glow::*;
mod levels;
pub(in crate::app::model_preview) use levels::*;
mod binding;
pub(in crate::app::model_preview) use binding::*;
#[cfg(test)]
mod tests;
