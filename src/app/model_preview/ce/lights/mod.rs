//! Halo CE's lens flares: what `attachments_new` hangs on an object as a
//! `light`, and the sprites `rasterizer_lens_flares_draw` makes of one.
//!
//! Moved to `blam_sim::effects::halo1::lights`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::lights::*;

mod light_placement_tests;
pub(in crate::app::model_preview) mod tests;
