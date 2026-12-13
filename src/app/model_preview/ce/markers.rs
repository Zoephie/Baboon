//! An object's markers as Halo CE's `object_get_marker_by_name` finds them:
//! only those of the permutations its regions show, the lowest region, then
//! permutation, then node first, and its origin when a name finds none.
//!
//! Moved to `blam_sim::effects::halo1::markers`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::markers::*;
#[cfg(test)]
mod own_tests;
