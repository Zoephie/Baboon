//! Preview geometry derived from non-render tags is the engine's
//! (`geometry::derived_geometry`: collision models, physics models,
//! structure BSPs and ASS scenes), and so is loading a collision or physics
//! tag on its own (`collision_or_physics_object`); their kit tests stay here.

pub(in crate::app) use blam_sim::geometry::derived_geometry::*;
#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::geometry::derived_geometry::{
    collision_model_geometry as build_collision_preview,
};

#[cfg(test)]
mod tests;
