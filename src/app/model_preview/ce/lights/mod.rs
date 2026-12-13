//! Halo CE's lens flares: what `attachments_new` hangs on an object as a
//! `light`, and the sprites `rasterizer_lens_flares_draw` makes of one.
//!
//! Moved to `blam_sim::effects::halo1::lights`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::lights::*;
#[cfg(test)]
mod light_placement_tests;
#[cfg(test)]
pub(in crate::app::model_preview) mod tests;
