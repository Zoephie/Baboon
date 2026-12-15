//! Halo 4's object self shadow with no level (`render_third_person_shadows`,
//! X360 0x83A98D18, MCC 0x140896E40): who casts, the camera the shadow is
//! drawn from, and the constants of the variance map and its apply. See
//! `docs/h4-preview-research/shadow-camo-shields.md` §1.
//!
//! Moved to `blam_sim::render::render_lightmap_shadows_halo4`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::render::render_lightmap_shadows_halo4::*;

mod own_tests;
