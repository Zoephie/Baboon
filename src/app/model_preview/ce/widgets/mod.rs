//! Halo CE's widgets beyond antennas: light volumes (`light_volume`),
//! lightning (`lightning`) and glows (`glow`), each read from an object's
//! `widgets` block and drawn as screen-facing sprites.
//!
//! Moved to `blam_sim::objects::widgets_halo1`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::objects::widgets_halo1::*;

mod lightning_tests;
