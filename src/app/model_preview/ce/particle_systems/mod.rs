//! Halo CE's `particle_system` (`pctl`) on an object's attachments: types of
//! particle, each stepping through states of its own while its particles
//! step through theirs, made by default, explosion or jet physics and moved
//! by point physics. Read from the Xbox 360 build's symbols:
//! `particle_system_new_attached`, `particle_system_initialize`,
//! `particle_system_update`, `particle_system_new_particles`, the
//! `particle_system_new_particle_*` and `particle_system_update_particle_default`
//! functions, `randomize_particle_variables`, `particle_system_render` and
//! `build_sprite_rotational`. What tool's postprocess (`sub_49BFC0`,
//! `sub_49BFE0`) fills in for the game is filled in here.
//!
//! Moved to `blam_sim::effects::halo1::particle_systems`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::particle_systems::*;

mod tests;
