//! Halo 3's beams and contrails: ribbons, crosses and tubes of profiles. A beam
//! is worked out whole each frame; a contrail leaves profiles behind as its
//! location moves, so one on a still object draws nothing, as in the game.
//!
//! Moved to `blam_sim::effects::strips`.

#[allow(unused_imports)]
pub use blam_sim::effects::strips::*;
#[cfg(test)]
mod tests;
