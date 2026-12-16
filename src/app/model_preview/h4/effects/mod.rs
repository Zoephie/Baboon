//! Halo 4 particles and light volumes against the kit (`BLAM_TEST_H4EK`):
//! they read through Baboon's kit harness and `TagReader`, so they stay here.
//! The code is the engine's: blam-sim `effects::particles::particle_definitions_halo4`,
//! `effects::light_volumes::light_volumes_halo4`; blam-render
//! `gpu_particle::{particle_block_halo4, light_volume_gpu_halo4}`.

#[cfg(test)]
mod tests;
