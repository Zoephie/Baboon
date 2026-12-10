//! A scenario's level loaded on a worker and drawn: the tag provider over
//! Baboon's sources, the load job, the scene built from a
//! `blam_sim::scenario::scenario_zone_state::Level`, the debug frame and
//! picking. Owned by B-4 (stage 2).

pub mod debug_frame;
pub mod load;
pub mod picking;
pub mod provider;
pub mod scene_build;
