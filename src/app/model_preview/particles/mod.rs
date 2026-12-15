//! The particle systems on an attached effect, for Halo 2, Halo 3, ODST, Reach
//! and Halo 4. The game updates most of these on the card, but nothing in the
//! update needs it, so they run here, a fixed step at a time, with their
//! movement controllers, and draw as sprites, particle models or distortion.
//!
//! Moved to `blam_sim::effects::particles`.

#[cfg(test)]
#[allow(unused_imports)]
use blam_sim::effects::particles::*;

pub(in crate::app::model_preview) mod cheap;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod system_size_scale_tests;
#[cfg(test)]
mod system_reach_system_tests;
#[cfg(test)]
mod system_orphan_tests;
#[cfg(test)]
mod emitter_h3_radius_tests;
