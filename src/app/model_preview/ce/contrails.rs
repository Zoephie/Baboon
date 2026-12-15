//! Halo CE's `contrail`: what `attachments_new` hangs on a marker through
//! `contrail_new`, points let go by `contrail_add_points` that step through the
//! tag's `point states` (`contrail_update_points`), drawn as a ribbon by
//! `render_contrail` through the `effect` shader. Read from the Xbox 360
//! build's symbols. Halo 2's are its descendant, in `h2::contrails`.
//!
//! Moved to `blam_sim::effects::halo1::contrails`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::contrails::*;

mod own_tests;
