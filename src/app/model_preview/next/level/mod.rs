//! A scenario's level loaded on a worker and drawn: the tag provider over
//! Baboon's sources, the load job, the scene built from a
//! `blam_sim::scenario::scenario_zone_state::Level`, the debug frame and
//! picking, and a Halo 3 level's composed layers (`halo3_compose`). Owned by
//! B-4 (stage 2), then B-6 and B-10.

pub mod ce_compose;
pub mod debug_frame;
mod frame_perf;
pub mod halo2_compose;
pub mod halo3_compose;
pub mod halo4_compose;
pub mod load;
pub mod object_location;
pub mod object_patch;
pub mod picking;
mod pop_in;
pub mod provider;
pub mod reach_compose;
mod reach_falls;
mod riverworld_cannon;
mod riverworld_spawns;
pub mod scene_build;
