//! Halo 4's lens flares on objects: each `lens_flare` an object attaches,
//! tested against the depth by a world-space patch (`lens_flare_render_occlusion`)
//! and then drawn one screen-facing quad per reflection through
//! `rasterizer_globals`' explicit shader 46 `lens_flare` (`lens_flare_render_internal`,
//! X360 0x83AE8330, MCC 0x1408CF390). See `docs/h4-preview-research/lights.md` §4.

use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::named_function::tag_function_at;
use crate::app::model_preview::common::view::posed_on;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::functions::object_value;
use crate::app::model_preview::gen3::effects::flares::rotation_function;
use crate::app::model_preview::common::flares::OcclusionOffset;
use crate::app::model_preview::gen3::materials::{Gen3Bitmap, read_gen3_bitmap};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::attached::{ObjectAttachment, object_attachments};
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::{dot, unit_unless_under_micro};
use crate::core::shader_translate::SamplerKind;

mod read;
pub(in crate::app::model_preview) use read::*;
mod compile;
mod parameters;
pub(in crate::app::model_preview) use compile::*;
pub(in crate::app::model_preview) mod pass;
#[cfg(test)]
mod tests;
