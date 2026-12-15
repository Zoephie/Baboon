//! Halo 3's and Reach's shaders, as their tools compile them.
//!
//! A `render_method_definition` lists categories, each naming a function that
//! the chosen option's function stands in for, and one source file is
//! compiled per entry point with those as defines: `shaders\<name>.fx` in
//! Halo 3, the definition's own `location` in Reach. The sources live in
//! `.hlsl_include` tags, read from the user's kit.

use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::tag_files::tag_fields::has_flag_labelled;
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use crate::app::model_preview::functions::FunctionValues;
use crate::core::hlsl::emit::{Stage, Translated};
use crate::core::hlsl::parse::{TextureKind, Type, parse};
use crate::core::hlsl::pre::Preprocessor;
use crate::core::source::TagSource;

mod definition;
pub(in crate::app::model_preview) use definition::*;
mod defines;
pub(in crate::app::model_preview) use defines::*;
mod dialect;
pub(in crate::app::model_preview) use dialect::*;
mod sources;
pub(in crate::app::model_preview) use sources::*;
pub(in crate::app::model_preview) use blam_sim::render::render_blend::*;
mod pass;
pub(in crate::app::model_preview) use pass::*;
mod material;
pub(in crate::app::model_preview) use material::*;
#[cfg(test)]
mod animation;
pub(in crate::app::model_preview) use blam_sim::render::parameter_animation_gen3::*;
mod prewarm;
pub(in crate::app::model_preview) use prewarm::{PrewarmPass, prewarm_passes};
