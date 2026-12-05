//! Halo CE's widgets beyond antennas: light volumes (`light_volume`),
//! lightning (`lightning`) and glows (`glow`), each read from an object's
//! `widgets` block and drawn as screen-facing sprites.

use super::random::CeRandom;
use super::super::common::color::{rgb_colors_interpolate, rgb_interpolation_flags};
use super::super::common::fields::{
    elements, function_slot, function_slot_of, has_flag, object_block,
};
use super::super::common::image::Image;
use super::super::common::view::{ViewFrame, posed_on};
use super::super::materials::decode_image;
use crate::app::model_preview::ce::blend::FramebufferBlend;
use crate::app::model_preview::common::fields::argb;
use crate::app::model_preview::common::math::{cross, dot, nonzero_unit};
use crate::app::model_preview::common::sprites::AntennaQuad;
use crate::core::h2_pixel_shader::SamplerKind;

pub(in crate::app::model_preview) mod light_volume;
pub(in crate::app::model_preview) use light_volume::*;
mod lightning;
pub(in crate::app::model_preview) use lightning::*;
pub(in crate::app::model_preview) mod glow;
pub(in crate::app::model_preview) use glow::*;
