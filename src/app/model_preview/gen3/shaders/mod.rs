//! Halo 3's and Reach's shaders, as their tools compile them.
//!
//! A `render_method_definition` lists categories, each naming a function that
//! the chosen option's function stands in for, and one source file is
//! compiled per entry point with those as defines: `shaders\<name>.fx` in
//! Halo 3, the definition's own `location` in Reach. The sources live in
//! `.hlsl_include` tags, read from the user's kit.

use blam_sim::bitmaps::bitmap_images::ImageTexels;
use blam_sim::bitmaps::bitmap_images::Sampler;

use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::objects::object_functions::FunctionValues;
use blam_shade::hlsl::emit::Translated;
use crate::core::source::TagSource;

mod sources;
pub(in crate::app::model_preview) use sources::*;
#[allow(unused_imports)]
use blam_sim::render::render_blend::*;
mod material;
pub(in crate::app::model_preview) use material::*;
#[cfg(test)]
mod animation;
#[allow(unused_imports)]
use blam_sim::render::parameter_animation_gen3::*;
