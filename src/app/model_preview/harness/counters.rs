//! Per-thread counts of the preview's per-frame work, for the frame-cost
//! harness ([`super::frame_cost`]): how often a frame asks a function's value,
//! works out what each feature shows, looks up a child system's parent track
//! or a particle's lifespan, finds an IK effector, or lays a pose edit over
//! the skeleton. Test builds only; each site adds one with [`bump`]. Per
//! thread, so tests on other threads do not disturb a count.
//!
//! Moved to `blam_sim::game::game_counters`.

#[allow(unused_imports)]
pub use blam_sim::game::game_counters::*;
