//! Halo CE: what an object brings with it, its functions, and the effects,
//! lights and shader passes the preview draws for it.

pub(in crate::app::model_preview) mod animation;
#[cfg(test)]
mod antennas;
#[cfg(test)]
mod contrails;
pub(in crate::app::model_preview) mod draw;
#[cfg(test)]
mod effects;
#[cfg(test)]
mod flags;
pub(super) mod flag_geometry;
pub(in crate::app::model_preview) mod frame;
#[cfg(test)]
mod functions;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod object;
pub(in crate::app::model_preview) mod overlays;
pub(super) mod panel;
pub(in crate::app::model_preview) mod render_model;
pub(in crate::app::model_preview) mod rules;
pub(super) mod shaders;
pub(super) mod weapons;
#[cfg(test)]
mod widgets;

