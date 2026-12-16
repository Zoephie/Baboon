//! Halo 4 on the wgpu renderer is blam-render's (`render::*_halo4`,
//! `render::views::{render_player_view_halo4, object_view_halo4}`) and its
//! engine halves blam-sim's. What stays here are the kit tests and gates,
//! which read through Baboon's kit harness and tag store.

#[cfg(test)]
pub(in crate::app::model_preview) mod attached_lights;
#[cfg(test)]
pub(in crate::app::model_preview) mod decals;
#[cfg(test)]
pub(in crate::app::model_preview) mod decorators;
#[cfg(test)]
pub(in crate::app::model_preview) mod imposters;
#[cfg(test)]
pub(in crate::app::model_preview) mod level_cheap;
#[cfg(test)]
pub(in crate::app::model_preview) mod level_screen;
#[cfg(test)]
pub(in crate::app::model_preview) mod level_shield;
#[cfg(test)]
pub(in crate::app::model_preview) mod lights;
#[cfg(test)]
pub(in crate::app::model_preview) mod object_decorators;
#[cfg(test)]
pub(in crate::app::model_preview) mod object_frame;
#[cfg(test)]
pub(in crate::app::model_preview) mod object_imposters;
#[cfg(test)]
pub(in crate::app::model_preview) mod objects;
#[cfg(test)]
pub(in crate::app::model_preview) mod shadows;
#[cfg(test)]
pub(in crate::app::model_preview) mod water;
