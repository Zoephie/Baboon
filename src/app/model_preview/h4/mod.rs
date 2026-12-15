//! Halo 4: its material shaders and what each draw submits, its objects'
//! features (lights, flares, camo, shield, shadow, particles, tracers and
//! holograms), and its place in the gen3 pipeline (`render.rs`): its frame
//! values and lighting, the passes of each, its bloom and composite.

pub(in crate::app::model_preview) mod attached;
// The GL preview's Halo 4 bloom settings: the wgpu bloom's tests check
// theirs against these (`next::games::halo4::object_bloom`, `object_holograms`).
#[cfg(test)]
pub(in crate::app::model_preview) mod bloom_settings;
pub(in crate::app::model_preview) mod effects;
pub(in crate::app::model_preview) mod grading;
pub(super) mod flares;
pub(in crate::app::model_preview) mod holograms;
#[cfg(test)]
mod ik;
pub(in crate::app::model_preview) mod light_programs;
pub(super) mod lighting;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod matrices;
pub(in crate::app::model_preview) mod materials;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod rules;
#[cfg(test)]
mod shadow;
pub(super) mod tracers;
pub(super) mod weapons;

#[cfg(test)]
mod camo_tests;
#[cfg(test)]
mod shield_tests;
