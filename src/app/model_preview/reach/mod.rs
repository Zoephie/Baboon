//! Reach: its objects' features (lights, cheap lights, camo, shadow and
//! shield, several of which Halo 4 draws through too) and its place in the
//! gen3 pipeline (`render.rs`): its frame values and lighting, the inline
//! and screen lights, the self shadow, its bloom and composite.

#[cfg(test)]
mod ik;
pub(in crate::app::model_preview) mod light_programs;
pub(in crate::app::model_preview) mod lighting;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod rules;
#[cfg(test)]
mod shadow;

#[cfg(test)]
mod camo_tests;
