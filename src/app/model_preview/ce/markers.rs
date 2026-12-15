//! An object's markers as Halo CE's `object_get_marker_by_name` finds them:
//! only those of the permutations its regions show, the lowest region, then
//! permutation, then node first, and its origin when a name finds none.
//!
//! Moved to `blam_sim::objects::object_markers_halo1`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::objects::object_markers_halo1::*;

mod own_tests;
