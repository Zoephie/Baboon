//! Decoding an animation into poses: the engine's
//! (`animations::model_animations`), read through the kit's source; Halo
//! CE's own clips by its game's reader.

use crate::app::{TagEntry, TagSource};
use crate::app::model_preview::load::preview_model_tag;
use blam_sim::animations::animation_pose::DecodedAnimationPose;
use blam_sim::animations::model_animations;

pub(in crate::app::model_preview) use blam_sim::animations::model_animations::RestOverlay;
#[cfg(test)]
pub(super) use blam_sim::animations::model_animations::nodes_by_name;

/// [`decode_held_animation`] with no weapon held, for the tests.
#[cfg(test)]
pub(super) fn decode_model_animation(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
) -> Result<DecodedAnimationPose, String> {
    decode_held_animation(source, entry, animation_index, &[])
}

/// The `.model` `entry` names its graph from: itself, or the one its object
/// names.
fn entry_model(source: &TagSource, entry: &TagEntry) -> Result<blam_tags::TagFile, String> {
    let model = crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    Ok(preview_model_tag(source, &model)?.unwrap_or(model))
}

/// Worker half of the decode request: the extractor's exact composition
/// recipe (`write_group_jma`), minus the file write, with what a held weapon
/// lays over the clip (the engine's `model_animations::decode_held_animation`).
pub(in crate::app::model_preview) fn decode_held_animation(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
    layers: &[blam_sim::units::unit_animation::PoseLayer],
) -> Result<DecodedAnimationPose, String> {
    let model =
        crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    if let Some(decoded) = crate::app::model_preview::load::decode_own_animation(source, &model, animation_index)
    {
        return decoded;
    }
    let model = preview_model_tag(source, &model)?.unwrap_or(model);
    model_animations::decode_held_animation(&super::graph::read_of(source), &model, animation_index, layers)
}

/// The model of `entry` at rest with `overlays` laid over it (the engine's
/// `model_animations::decode_overlays_at_rest`).
pub(in crate::app::model_preview) fn decode_overlays_at_rest(
    source: &TagSource,
    entry: &TagEntry,
    overlays: &[RestOverlay],
) -> Result<DecodedAnimationPose, String> {
    model_animations::decode_overlays_at_rest(&super::graph::read_of(source), &entry_model(source, entry)?, overlays)
}

/// Frame `frame` of the overlay `animation_index` of `entry` laid over each
/// of `frames` (the engine's `model_animations::lay_overlay_frame`).
pub(in crate::app::model_preview) fn lay_overlay_frame(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
    frame: usize,
    skeleton_names: &[String],
    frames: &mut [Vec<blam_sim::animations::animation_pose::PreviewNodeTransform>],
) -> Result<(), String> {
    model_animations::lay_overlay_frame(
        &super::graph::read_of(source),
        &entry_model(source, entry)?,
        animation_index,
        frame,
        skeleton_names,
        frames,
    )
}
