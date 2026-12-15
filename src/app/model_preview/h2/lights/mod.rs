//! Halo 2's lens flares on objects: `render_submit`'s attachments, then
//! `rasterizer_lens_flares.cpp`. The shape is Halo CE's, in
//! [`crate::app::model_preview::ce::lights`], but the sums are not: brightness, color and rotation
//! animate, occlusion comes in two sizes, and the pixel shader adds a highlight.
//!
//! Moved to `blam_sim::objects::lights_halo2`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::objects::lights_halo2::*;

mod tests;
