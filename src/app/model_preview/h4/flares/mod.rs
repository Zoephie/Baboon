//! Halo 4's lens flares on objects: the reads are the engine's
//! (`blam_sim::effects::lens_flares_halo4`, `blam_sim::render::render_lens_flares_halo4`)
//! and explicit shader 46's pass blam-shade's
//! (`blam_shade::shader_compiler::global_shaders_halo4::h4_flare_pass`). What
//! stays here are the kit tests, which read through Baboon's kit harness.

#[cfg(test)]
mod tests;
