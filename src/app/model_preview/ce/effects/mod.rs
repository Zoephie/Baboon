//! Halo CE's effects on an object: the `effect` tags `attachments_new` hangs
//! on a marker through `effect_new_looping`, and the `particle`s their events
//! let go (`effect_generate_particles`), stepped by `particles_update` and drawn
//! by `render_particles` through the `effect` shaders of the kit's `fx` folder.
//! Everything read from the Xbox 360 build's symbols (HCEX_Release); what the
//! tags on disk lack, tool's postprocess (`haloce_mcc_tool`) bakes as noted.
//!
//! One departure on purpose: the game makes no effect or particle system
//! particle outside a level, since `particle_new` (0x8373e808) and
//! `particle_system_new_particles` (0x83739cc0) need a leaf or cluster to put
//! it in. The preview has no level, and simulates as though the object stood
//! in one.
//!
//! Moved to `blam_sim::effects::halo1::effects`.
//!
//! Test host only: the code is in the engine; these tests move beside it.

#[allow(unused_imports)]
use blam_sim::effects::halo1::effects::*;

mod tests;
