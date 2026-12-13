//! Inverse kinematics the preview poses with: a held weapon's hand reaching
//! its marker (every game's), and the solvers a clip carries, which each
//! game reads (Reach's IK chains, Halo 4's IK sets).
//!
//! Moved to `blam_sim::animations::animation_ik`.

#[allow(unused_imports)]
pub use blam_sim::animations::animation_ik::*;
#[cfg(test)]
mod weapon_tests;
