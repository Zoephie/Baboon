//! The gen3 games' render methods resolved to the materials and bitmaps the
//! gen3 pipeline draws.

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::gen3::shaders::{
    Gen3Animated, Gen3Animation, Gen3Blend, Gen3Clock, Gen3Material, Gen3Pass, Gen3Shield,
    Gen3ShieldSettings, Gen3Sources, Gen3Texture, Gen3Value, RenderMethodDialect,
};
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;
use crate::core::shader_translate::SamplerKind;
use crate::core::hlsl::parse::TextureKind;

mod bitmap;
pub(in crate::app::model_preview) use bitmap::*;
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
