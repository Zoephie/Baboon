//! Halo CE's lens flares: what `attachments_new` hangs on an object as a
//! `light`, and the sprites `rasterizer_lens_flares_draw` makes of one.

use crate::app::model_preview::common::color::{rgb_colors_interpolate, RgbInterpolation};
use crate::app::model_preview::common::fields::{
    elements, function_slot_of, has_flag, has_flag_in_any,
};
use crate::app::model_preview::common::flares::{FlareSprite, OcclusionOffset};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use super::shaders::periodic_evaluate;
use crate::app::model_preview::ce::transition::transition_evaluate;
use crate::app::model_preview::common::fields::argb;
use crate::app::model_preview::common::math::{UNSET, cross, dot, lerp};

mod light;
pub(in crate::app::model_preview) use light::*;
mod flare;
#[cfg(test)]
pub(in crate::app::model_preview) use flare::*;
mod point;
pub(in crate::app::model_preview) use point::*;
mod effect;
pub(in crate::app::model_preview) use effect::*;
#[cfg(test)]
pub(in crate::app::model_preview) mod tests;
