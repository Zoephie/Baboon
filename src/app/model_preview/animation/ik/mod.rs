//! Inverse kinematics the preview poses with: a held weapon's hand reaching
//! its marker (every game's), and the solvers a clip carries, which each
//! game reads (Reach's IK chains, Halo 4's IK sets).
//!
//! Moved to `blam_sim::animations::animation_ik`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::animations::animation_ik::*;

mod weapon_tests;
