//! Halo 3 and ODST: their objects' features (lights, leaves, VISR and the
//! motion suck) and their place in the gen3 pipeline (`render.rs`): the self
//! shadow, the object lights, the picture effects, and their bloom and
//! composite. Reach's flares read through `lights.rs` too. What Halo 3
//! shares with Reach and Halo 4 is in `gen3`.

pub(in crate::app::model_preview) mod attached;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod shadow;

#[cfg(test)]
mod vision_tests;
