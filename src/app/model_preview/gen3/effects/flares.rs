//! Halo 3's, ODST's and Reach's lens flares: a `lens_flare` tag's first
//! reflection, read onto a marker, a light or an effect, and how
//! `lens_flare_render_internal` occludes and colors it. Halo 4 shares the
//! occlusion offset and rotation function readers.
//!
//! Moved to `blam_sim::effects::lens_flares_gen3`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::lens_flares_gen3::*;

mod own_tests;
