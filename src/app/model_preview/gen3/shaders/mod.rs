//! Halo 3's and Reach's shaders, as their tools compile them.
//!
//! A `render_method_definition` lists categories, each naming a function that
//! the chosen option's function stands in for, and one source file is
//! compiled per entry point with those as defines: `shaders\<name>.fx` in
//! Halo 3, the definition's own `location` in Reach. The sources live in
//! `.hlsl_include` tags, read from the user's kit.

use crate::app::model_preview::common::image::{ImageTexels, Sampler};

use crate::app::model_preview::common::fields::{elements, has_flag, has_flag_labelled};
use crate::app::model_preview::common::image::Image;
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
mod blend;
pub(in crate::app::model_preview) use blend::*;
mod pass;
pub(in crate::app::model_preview) use pass::*;
mod material;
pub(in crate::app::model_preview) use material::*;
mod animation;
pub(in crate::app::model_preview) use animation::*;
mod prewarm;
pub(in crate::app::model_preview) use prewarm::{PrewarmPass, prewarm_passes};
