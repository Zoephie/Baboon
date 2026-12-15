//! What a unit of Halo 2 or a later game can hold is the engine's
//! (`blam_sim::units::{units, unit_animation}`, a variant's children
//! `blam_sim::models::models`, an attached object
//! `blam_sim::objects::objects`); listing the kit's weapons for the picker
//! stays here, with the kit tests.

#[cfg(test)]
mod variants;

mod unit;
pub(in crate::app::model_preview) use unit::list_unit_weapons;
mod listed;
pub(crate) use listed::ListedWeapons;
pub(in crate::app::model_preview) use listed::list_weapons;
#[cfg(test)]
#[allow(unused_imports)]
use blam_sim::{
    animations::animation_ik::solve::descendants,
    units::{unit_animation::*, units::*},
};
#[cfg(test)]
mod tests;
