//! Halo 4's lens flares on objects: each `lens_flare` an object attaches,
//! tested against the depth by a world-space patch (`lens_flare_render_occlusion`)
//! and then drawn one screen-facing quad per reflection through
//! `rasterizer_globals`' explicit shader 46 `lens_flare` (`lens_flare_render_internal`,
//! X360 0x83AE8330, MCC 0x1408CF390). See `docs/h4-preview-research/lights.md` §4.

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::math::function_definitions::tag_function_at;
use blam_sim::render::render_view::posed_on;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::objects::object_functions::object_value;
use blam_sim::effects::lens_flares_gen3::rotation_function;
use blam_sim::effects::lens_flares::OcclusionOffset;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
use blam_sim::objects::object_attachments::attached;
use blam_sim::objects::object_attachments::ObjectAttachment;
use blam_sim::objects::object_attachments::object_attachments;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::math::real_math::dot;
use blam_sim::math::real_math::unit_unless_under_micro;
use crate::core::shader_translate::SamplerKind;

mod read;
pub(in crate::app::model_preview) use read::*;
mod compile;
mod parameters;
pub(in crate::app::model_preview) use compile::*;
#[cfg(test)]
mod tests;
