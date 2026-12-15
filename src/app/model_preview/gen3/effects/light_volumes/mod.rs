//! Halo 3's light volumes: a row of camera-facing profiles along a direction.
//! The game works these out on the card every frame, but nothing in one
//! depends on the last, so they are worked out here a frame at a time.
//! Halo 4 draws them through their material from each profile's packed
//! state (`h4_light_volume_pass`), which is worked out here the same way.

#[allow(unused_imports)]
use crate::app::model_preview::gen3::effects::light_volumes::property::VolumePropertyExt;
use blam_sim::tag_files::extension::Extension;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::render::render_view::PartFollow;
use blam_sim::render::render_view::ViewFrame;
use blam_sim::effects::effects::EffectTimes;
use blam_sim::effects::effects::for_each_attached_part;
use blam_sim::effects::effects::part_frame;
use blam_sim::effects::effects::read_part_placement;
use blam_sim::objects::object_functions::FunctionValues;
use crate::app::model_preview::gen3::materials::{read_gen3_bitmap, resolve_embedded_method};
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
use blam_sim::render::render_exposure::stops_alt_exposure;
use blam_sim::effects::particles::inline_real;
use blam_sim::effects::strips::EPSILON;
use blam_sim::render::render_exposure::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::gen3::shaders::read_h3_definition;
use blam_sim::objects::object_attachments::attached;
use blam_sim::bitmaps::bitmap_images::Sampler;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::math::real_math::clamped_unit;
use blam_sim::math::real_math::cross;
use blam_sim::math::real_math::length;
use blam_sim::math::random_math::high16_over_65535;
use blam_sim::math::random_math::lcg_step;
use blam_sim::render::render_quads::AntennaQuad;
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
