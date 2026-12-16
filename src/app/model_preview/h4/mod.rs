//! Halo 4: what stays in Baboon of its objects' features, materials and
//! frame (the code is blam-sim's and blam-render's): the load rules' shader
//! hooks, the light passes' reads, the tracers' read through Baboon's
//! `TagReader`, and the kit tests.

#[cfg(test)]
mod effects;
#[cfg(test)]
mod flares;
#[cfg(test)]
mod ik;
pub(in crate::app::model_preview) use blam_render::render::render_lights_halo4::light_programs;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod rules;
#[cfg(test)]
mod shadow;
pub(in crate::app::model_preview) mod tracers;

#[cfg(test)]
mod camo_tests;
#[cfg(test)]
mod shield_tests;
