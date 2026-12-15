//! Halo 2: an object's functions and what it holds, and the bloom, lights,
//! light volumes, contrails, liquid and PRT the preview draws for it. Its
//! shader passes, which Halo CE's share, are in `dx9`.

pub(in crate::app::model_preview) mod attached;
#[cfg(test)]
mod contrails;
pub(in crate::app::model_preview) mod frame;
#[cfg(test)]
mod light_volumes;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod overlays;
#[cfg(test)]
mod particles;
pub(in crate::app::model_preview) mod prt_stream;
pub(in crate::app::model_preview) mod gel_mask;
pub(in crate::app::model_preview) mod rules;
pub(in crate::app::model_preview) mod shader;

