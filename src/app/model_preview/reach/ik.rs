//! Reach's IK chains (`apply_ik_chains`), which Halo 4 solves too: after a
//! data-driven graph's animation, each chain's hand or foot is solved to a
//! marker, mostly the held weapon's, at the offset and weight its animation
//! carries for it.
//!
//! Moved to `blam_sim::animations::ik_chains_reach`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::animations::ik_chains_reach::*;

mod own_tests;
