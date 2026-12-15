//! The gen3 games' render methods resolved to the materials and bitmaps the
//! gen3 pipeline draws.

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::render::parameter_animation_gen3::Gen3Animated;
use blam_sim::render::parameter_animation_gen3::Gen3Animation;
use blam_sim::render::render_blend::Gen3Blend;
use blam_sim::render::parameter_animation_gen3::Gen3Clock;
use crate::app::model_preview::gen3::shaders::Gen3Material;
use crate::app::model_preview::gen3::shaders::Gen3Pass;
use crate::app::model_preview::gen3::shaders::Gen3Shield;
use crate::app::model_preview::gen3::shaders::Gen3ShieldSettings;
use crate::app::model_preview::gen3::shaders::Gen3Sources;
use crate::app::model_preview::gen3::shaders::Gen3Texture;
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::gen3::shaders::RenderMethodDialect;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;
use crate::core::shader_translate::SamplerKind;
use crate::core::hlsl::parse::TextureKind;

mod bitmap;
pub(in crate::app::model_preview) use bitmap::*;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
mod resolve;
pub(in crate::app::model_preview) use resolve::*;
mod sprite;
pub(in crate::app::model_preview) use sprite::*;
mod parameters;
pub(in crate::app::model_preview) use parameters::*;
mod prepare;
pub(in crate::app::model_preview) use prepare::*;
mod shield;
pub(in crate::app::model_preview) use shield::*;
#[cfg(test)]
mod tests;
