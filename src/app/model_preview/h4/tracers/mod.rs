//! Halo 4's tracers (`tracer_system`), which replace Halo 3's and Reach's
//! beams and contrails. A point-to-point tracer runs between an effect part's
//! two locations and is worked out whole each frame, as
//! `tracer_stateless_setup.fx` does on the card; it is drawn through the
//! tracer's material from each profile's packed state
//! (`h4_tracer_pass`). A trailing tracer leaves profiles behind as its
//! location moves, so one on an object at rest draws nothing (the game's
//! `TracerGpu::Render` skips one profile or fewer); those are not built.

#[allow(unused_imports)]
use crate::app::model_preview::h4::tracers::properties::TracerPropertyExt;
use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::view::{PartFollow, PlacementTurn};
use crate::app::model_preview::effects::{
    EffectOnsets, EffectTimes, for_each_attached_part, part_frame, read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::h4::materials::{H4EffectMaterial, resolve_h4_effect_material};
use super::effects::particles::{pack_argb8, pack_half2, pack_ushort2n};
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::math::length;
use crate::app::model_preview::common::random::{high16_over_65535, lcg_step};

mod read;
pub(in crate::app::model_preview) use read::*;
mod definition;
pub(in crate::app::model_preview) mod properties;
#[cfg(test)]
pub(in crate::app::model_preview) use definition::*;
mod profile;
pub(in crate::app::model_preview) use profile::*;
mod draw;
mod trail;
pub(in crate::app::model_preview) use trail::*;
#[cfg(test)]
mod tests;
