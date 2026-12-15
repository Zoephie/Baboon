//! Halo 4's IK sets (`process_ik_set`, X360 0x84B19FD0, MCC 0x140F16D10): on a
//! data-driven graph, before foot locking and the IK chains, each point of the
//! clip's IK set moves the node a unit's source marker rides so that marker
//! lands on a destination marker, usually the held weapon's, at full weight.
//! This is how a Spartan's left hand holds a rifle. See
//! `docs/h4-preview-research/objects.md` §3.6.
//!
//! Moved to `blam_sim::animations::ik_sets_halo4`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::animations::ik_sets_halo4::*;

mod own_tests;
