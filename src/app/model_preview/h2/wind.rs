//! Halo 2's wind (H2-FX-AUDIT), as `wind.cpp` and the particles' `wind`
//! movement read it (MCC `halo2_tag_test.exe`, names as that database gives
//! them):
//!
//! - **The state** (`sub_4BBAB0`, once a tick for each weather palette entry
//!   with a `wind`): three phases each step ±0.01 by a coin (magnitude in
//!   `[0, 1]`, then pitch, then yaw in `[−1, 1]`); the speed is the wind's
//!   `velocity` bounds at the magnitude phase; the direction is the entry's
//!   `wind direction` as yaw and pitch, each moved by half its `variation
//!   area` times its phase; the velocity is that direction times the entry's
//!   `wind magnitude` times the speed. A tick counter runs beside them.
//! - **The variance table** (`wind_build_variance_table`): three groups of
//!   64 vectors, every eighth a direction drawn from the engine's 1026-entry
//!   direction table (`sub_467630`) and the seven between each pair a
//!   cubic through the four keys about them (`sub_4BB900`, Newton's form,
//!   step 1), wrapping.
//! - **A point's wind** (`wind_get_velocity` 0x4BB5C0): each of three axes
//!   looks up `round(|8 · (p_k + c_k · rate · ticks)|) mod 64` in its group
//!   (`c = (0.1, 0.2, 0.07)`, `rate` the wind's `local variation rate`), the
//!   three summed; the wind is `velocity · (1 − weight) + sum · speed ·
//!   weight / 3` (`weight` the `local variation weight`); with flag 2 times
//!   `1 − damping`.
//! - **The particles' movement** (`sub_53FF00`, the fourth case of
//!   `sub_53DE50`): `k = (noise(game time + rate · dt) − 0.5) · dt`, with
//!   `noise` the periodic function of type 10 (`sub_4CD550`); the particle's
//!   velocity gains `wind · k · strength` and its spin `k · spin`
//!   (parameters 0, 2 and rate 1).
//!
//! The key directions are the engine's own table's (copied below), picked as
//! `sub_467630` picks them. Stand-in (said so): the game draws the coins and
//! the table picks from its shared random stream, which a still cannot know;
//! a stream of the level's own stands in, as for the effects' event timing.
//!
//! Moved to `blam_sim::effects::wind_halo2`.

#[allow(unused_imports)]
pub use blam_sim::effects::wind_halo2::*;
