//! Halo 2's `contrail`: points let go at a marker, each stepping through the
//! tag's `point states`, drawn as a ribbon. Unlike Halo 3's they keep coming
//! from something standing still. Read from halo2symbols.xbe (`contrail_new`
//! 0x1C0020, `contrails_update` 0x1C03D0, the vertex builder 0x14A480,
//! `contrail_fade` 0x14B0F0); what it shares with Halo CE's is in
//! `common::contrail`.
//!
//! Moved to `blam_sim::effects::contrails_halo2`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::contrails_halo2::*;

mod own_tests;
