//! The panic guards around each feature reader are the engine's
//! (`tag_files::object_load::load_guard`).

#[cfg(test)]
pub(in crate::app::model_preview) use blam_sim::tag_files::object_load::load_guard::{feature, feature_into};
