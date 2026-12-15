//! What Halo 3, ODST, Reach and Halo 4 share: render method shaders and their
//! passes, an object's attached effects and their parts, light volumes,
//! strips, screen effects and PRT.

pub(in crate::app::model_preview) mod attached;
pub(in crate::app::model_preview) mod frame_values;
pub(crate) mod effects;
pub(in crate::app::model_preview) mod materials;
pub(in crate::app::model_preview) mod probe;
pub(in crate::app::model_preview) mod prt_stream;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod screen_lights;
pub(crate) mod shaders;
pub(in crate::app::model_preview) mod shield_quantities;

#[cfg(test)]
mod shield_tests;
