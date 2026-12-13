//! What Halo CE's `contrail` and its Halo 2 descendant share: the root
//! `scale flags`, the bitmap's frames and how a contrail steps through its
//! sequences, the countdown to its next point, how a frame's new points
//! spread from the last one to the marker, how the done tail lets go, and
//! `contrail_fade`. Both games' tags name these fields and options alike.
//!
//! Moved to `blam_sim::effects::contrails_common`.

#[allow(unused_imports)]
pub use blam_sim::effects::contrails_common::*;
