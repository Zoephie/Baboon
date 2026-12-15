//! Halo 4's tracers (`tracer_system`), which replace Halo 3's and Reach's
//! beams and contrails. A point-to-point tracer runs between an effect part's
//! two locations and is worked out whole each frame, as
//! `tracer_stateless_setup.fx` does on the card; it is drawn through the
//! tracer's material from each profile's packed state
//! (`h4_tracer_pass`). A trailing tracer leaves profiles behind as its
//! location moves, so one on an object at rest draws nothing (the game's
//! `TracerGpu::Render` skips one profile or fewer); those are not built.

#[allow(unused_imports)]
use blam_sim::effects::tracer_properties_halo4::TracerPropertyExt;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::render::render_view::PartFollow;
use blam_sim::render::render_view::PlacementTurn;
use blam_sim::effects::effects::EffectOnsets;
use blam_sim::effects::effects::EffectTimes;
use blam_sim::effects::effects::for_each_attached_part;
use blam_sim::effects::effects::part_frame;
use blam_sim::effects::effects::read_part_placement;
use blam_sim::objects::object_functions::FunctionValues;
use crate::app::model_preview::h4::materials::{H4EffectMaterial, resolve_h4_effect_material};
use super::effects::particles::{pack_argb8, pack_half2, pack_ushort2n};
use blam_sim::objects::object_attachments::attached;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::math::real_math::length;
use blam_sim::math::random_math::high16_over_65535;
use blam_sim::math::random_math::lcg_step;

mod read;
pub(in crate::app::model_preview) use read::*;
mod definition;
#[cfg(test)]
pub(in crate::app::model_preview) use definition::*;
mod profile;
pub(in crate::app::model_preview) use profile::*;
mod draw;
mod trail;
pub(in crate::app::model_preview) use trail::*;
#[cfg(test)]
mod tests;
