//! Halo 3's light volumes: a row of camera-facing profiles along a direction.
//! The game works these out on the card every frame, but nothing in one
//! depends on the last, so they are worked out here a frame at a time.
//! Halo 4 draws them through their material from each profile's packed
//! state (`h4_light_volume_pass`), which is worked out here the same way.

#[allow(unused_imports)]
use crate::app::model_preview::gen3::effects::light_volumes::property::VolumePropertyExt;
use crate::app::model_preview::common::extension::Extension;
use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::view::{PartFollow, ViewFrame};
use crate::app::model_preview::effects::{
    EffectTimes, for_each_attached_part, part_frame, read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::materials::{Gen3Bitmap, read_gen3_bitmap, resolve_embedded_method};
use crate::app::model_preview::gen3::exposure::stops_alt_exposure;
use crate::app::model_preview::particles::inline_real;
use crate::app::model_preview::gen3::effects::strips::EPSILON;
use crate::app::model_preview::gen3::probe::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
use crate::app::model_preview::gen3::shaders::{Gen3Blend, read_h3_definition};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::image::Sampler;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{clamped_unit, cross, length};
use crate::app::model_preview::common::random::{high16_over_65535, lcg_step};
use crate::app::model_preview::common::quads::AntennaQuad;
use crate::core::shader_translate::SamplerKind;

pub(in crate::app::model_preview) mod property;
pub(in crate::app::model_preview) use property::*;
mod load;
mod lod;
pub(in crate::app::model_preview) use load::*;
mod eval;
pub(in crate::app::model_preview) use eval::*;
#[cfg(test)]
pub(in crate::app::model_preview) mod tests;
