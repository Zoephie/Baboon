//! Halo CE's `flag` widget: a sheet of points hung from the object's
//! markers, each moved by `point_physics_update` and pulled back to its
//! neighbours, drawn as a mesh of its own with the red or blue shader. Read
//! from the Xbox 360 build's symbols: `flag_new`, `flag_set_attachment_shape`,
//! `flag_set_trailing_shape`, `flag_tesselate_region`, `flag_update_attachment`,
//! `flag_update`, `flags_update`, `flag_render` and `flag_render_proper`.
//!
//! Moved to `blam_sim::effects::halo1::flags`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::flags::*;

mod own_tests;
