//! Halo CE's widgets beyond antennas: light volumes (`light_volume`),
//! lightning (`lightning`) and glows (`glow`), each read from an object's
//! `widgets` block and drawn as screen-facing sprites.

use super::random::CeRandom;
use crate::app::model_preview::common::color::{rgb_colors_interpolate, RgbInterpolation};
use crate::app::model_preview::common::fields::{
    elements, function_slot, function_slot_of, has_flag, object_block,
};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use crate::app::model_preview::materials::decode_image;
use crate::app::model_preview::ce::blend::FramebufferBlend;
use crate::app::model_preview::common::fields::argb;
use crate::app::model_preview::common::math::{cross, dot, nonzero_unit};
use crate::app::model_preview::common::sprites::AntennaQuad;
use crate::core::shader_translate::SamplerKind;

/// The paths of `object`'s widgets of `group`, in the order its `widgets`
/// block lists them, empty references left out.
fn ce_widget_paths(object: &blam_tags::TagFile, group: [u8; 4]) -> Vec<String> {
    let Some(block) = object_block(object, "widgets") else {
        return Vec::new();
    };
    let group = u32::from_be_bytes(group);
    elements(block, "widgets")
        .iter()
        .filter_map(|widget| widget.read_tag_ref_with_group("reference"))
        .filter(|(kind, path)| *kind == group && !path.is_empty())
        .map(|(_, path)| path)
        .collect()
}

pub(in crate::app::model_preview) mod light_volume;
pub(in crate::app::model_preview) use light_volume::*;
mod lightning;
pub(in crate::app::model_preview) use lightning::*;
pub(in crate::app::model_preview) mod glow;
pub(in crate::app::model_preview) use glow::*;
