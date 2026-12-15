//! An object's water ripple parts: the `render_water_ripple` (`rwrd`) parts
//! of its attached effects, at their markers.
//!
//! Halo 3's `event_generate_part` (halo3.dll 0x180154288, case `rwrd`; Ares
//! `effects.cpp:6428-6447`) makes nothing to draw: it tests a 0.01 sphere
//! 0.025 below the part's origin against the water volumes
//! (`water_physics_test_sphere`), takes the point straight up by the found
//! surface distance, and when a player's camera is within 40 units of it
//! (`active_user_close_to_point_not_deterministic`) adds an interaction
//! event with the part's ripple (`game_interation_event_add`). The parts are
//! made as any part is: once as their event enters its duration, and every
//! tick of it under `make every tick` (`event_generate_parts`). The level
//! view turns them into ripples (`next::games::halo3::ripples`).
//!
//! Moved to `blam_sim::effects::ripples`.

#[allow(unused_imports)]
pub use blam_sim::effects::ripples::*;
