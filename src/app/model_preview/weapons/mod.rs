//! What a unit of Halo 2 or a later game can hold, and how it holds it. A
//! weapon names its own animation class and type, and `unit_can_use_weapon`
//! lets it in when the unit's graph has an idle for them. Dual wielding is a
//! class of its own, `dual`, once a second weapon is in the left hand. What
//! an attached object brings with it is in [`attached`], and a variant's
//! child objects in [`variants`].

use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::tag_files::tag_fields::holder_of;
use super::load::build_render_preview;
use blam_sim::animations::animation_ik::weapon::WeaponIk;
use blam_sim::animations::animation_ik::weapon::weapon_ik;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::objects::object_markers::attach_point;
use blam_sim::objects::object_markers::attach_vector;
use crate::app::model_preview::load::loose_weapon_paths;

pub(in crate::app::model_preview) mod attached;
pub(in crate::app::model_preview) mod variants;

use attached::{AttachedObject, AttachedTags, fold_attached};
use variants::object_variant;

mod graph;
pub(in crate::app::model_preview) use graph::*;
mod unit;
pub(in crate::app::model_preview) use unit::*;
mod attach;
pub(in crate::app::model_preview) use attach::*;
mod listed;
pub(crate) use listed::ListedWeapons;
pub(in crate::app::model_preview) use listed::list_weapons;
#[cfg(test)]
mod tests;
