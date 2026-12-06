//! Halo 2's lens flares on objects: `render_submit`'s attachments, then
//! `rasterizer_lens_flares.cpp`. The shape is Halo CE's, in
//! [`crate::app::model_preview::ce::lights`], but the sums are not: brightness, color and rotation
//! animate, occlusion comes in two sizes, and the pixel shader adds a highlight.

use crate::app::model_preview::common::color::rgb_colors_interpolate;
use crate::app::model_preview::common::fields::{
    elements, has_flag, has_flag_in_any,
};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::named_function::tag_function_at;
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use crate::app::model_preview::dx9::passes::{Dx9Layer, Dx9Light};
use crate::app::model_preview::effects::{for_each_attached_part, part_markers};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::functions::object_input;
use crate::app::model_preview::materials::decode_image;
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::color::RgbInterpolation;
use crate::app::model_preview::common::flares::FlareSprite;
use crate::app::model_preview::common::flares::OcclusionOffset;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{UNSET, cross, dot, lerp};
use crate::app::model_preview::common::random::lcg_step;
use crate::app::model_preview::h2::effect_part::{H2EffectLight, H2EffectPart};
use crate::core::shader_translate::SamplerKind;

mod place;
pub(in crate::app::model_preview) use place::*;
mod flares;
pub(in crate::app::model_preview) use flares::*;
mod light;
pub(in crate::app::model_preview) use light::*;
#[cfg(test)]
mod tests;
