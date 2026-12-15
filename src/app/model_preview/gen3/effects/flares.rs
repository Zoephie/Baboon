//! Halo 3's, ODST's and Reach's lens flares: a `lens_flare` tag's first
//! reflection, read onto a marker, a light or an effect, and how
//! `lens_flare_render_internal` occludes and colors it. Halo 4 shares the
//! occlusion offset and rotation function readers.
//!
//! Moved to `blam_sim::effects::lens_flares_gen3`.

#[allow(unused_imports)]
pub use blam_sim::effects::lens_flares_gen3::*;
#[cfg(test)]
mod own_tests;
