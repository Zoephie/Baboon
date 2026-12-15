//! Halo CE's widgets beyond antennas: light volumes (`light_volume`),
//! lightning (`lightning`) and glows (`glow`), each read from an object's
//! `widgets` block and drawn as screen-facing sprites.
//!
//! Moved to `blam_sim::effects::halo1::widgets`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::widgets::*;
#[cfg(test)]
mod lightning_tests;
