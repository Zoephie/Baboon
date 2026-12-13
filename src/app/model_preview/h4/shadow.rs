//! Halo 4's object self shadow with no level (`render_third_person_shadows`,
//! X360 0x83A98D18, MCC 0x140896E40): who casts, the camera the shadow is
//! drawn from, and the constants of the variance map and its apply. See
//! `docs/h4-preview-research/shadow-camo-shields.md` §1.
//!
//! Moved to `blam_sim::render::object_shadow_halo4`.

#[allow(unused_imports)]
pub use blam_sim::render::object_shadow_halo4::*;
#[cfg(test)]
mod own_tests;
