//! A scenario's level loaded on a worker and drawn: the tag provider over
//! Baboon's sources, the load job, the scene built from a
//! `blam_sim::scenario::scenario_zone_state::Level`, the editor's picking
//! and the level shots, and a Halo 3 level's composed layers (`halo3_compose`). Owned by
//! B-4 (stage 2), then B-6 and B-10.

pub mod ce_compose;
pub mod halo2_compose;
pub mod halo3_compose;
pub mod halo4_compose;
#[cfg(test)]
mod level_shots;
pub mod load;
pub mod picking;
pub mod reach_compose;
mod reach_falls;
mod riverworld_cannon;
mod riverworld_spawns;
