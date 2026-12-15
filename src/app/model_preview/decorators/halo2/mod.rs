//! Halo 2's decorator sets, built as the cache builder builds them
//! ([`geometry`]). The set, its reading and its placements are the engine's
//! (`blam_sim::decorators::decorator_tag_definitions_halo2`,
//! `decorators_halo2::placement`).

mod geometry;

pub(in crate::app::model_preview) use geometry::{bake_halo_2, halo_2_type_name};
pub(in crate::app::model_preview) use geometry::{PREVIEW_MODEL_LIGHT, placement_color};

#[cfg(test)]
mod tests;
