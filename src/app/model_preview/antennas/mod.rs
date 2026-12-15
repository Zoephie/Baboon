//! Antennas: the lines of sprites a `widget` hangs from a marker, and the
//! sprite sizing and quads every game's share. Halo 2's and Halo 3's are read
//! here; Reach's (and so Halo 4's), whose far end its [`spring`] moves, in
//! `reach::antennas`; Halo CE's own in `ce::antennas`.
//!
//! Moved to `blam_sim::objects::antennas`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::objects::antennas::*;

mod own_tests;
