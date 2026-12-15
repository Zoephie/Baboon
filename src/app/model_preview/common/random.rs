//! The games' linear congruential generator, and the ways each turns a state
//! into a number. The maps are kept apart: they differ in which bits they take
//! and whether they divide or multiply, and so in the last bit of what comes
//! out.
//!
//! Moved to `blam_sim::math::random_math`.

#[allow(unused_imports)]
pub use blam_sim::math::random_math::*;
