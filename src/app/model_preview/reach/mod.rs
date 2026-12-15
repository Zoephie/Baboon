//! Reach: its objects' features (lights, cheap lights, camo, shadow and
//! shield, several of which Halo 4 draws through too) and its place in the
//! gen3 pipeline (`render.rs`): its frame values and lighting, the inline
//! and screen lights, the self shadow, its bloom and composite.

pub(in crate::app::model_preview) mod antennas;
pub(in crate::app::model_preview) mod attached;
#[cfg(test)]
mod ik;
pub(in crate::app::model_preview) mod light_programs;
pub(in crate::app::model_preview) mod lighting;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod screen_noise;
#[cfg(test)]
mod shadow;

#[cfg(test)]
mod camo_tests;
