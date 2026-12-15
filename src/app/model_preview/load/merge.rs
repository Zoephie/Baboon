//! Merging one loaded model into another is the engine's
//! (`models::render_models_merge`).

pub(in crate::app::model_preview) use blam_sim::models::render_models_merge::{
    AttachedVariant, merge_attached, merge_model_append as merge_preview_append,
};
