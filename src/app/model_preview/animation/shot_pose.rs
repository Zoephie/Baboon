//! Holding a preview at one frame of a clip, for the headless shots.

use crate::app::{TagEntry, TagSource};
use crate::app::model_preview::{data::ModelPreviewData, state::ModelPreviewState};
use super::decode::decode_held_animation;
use super::graph::list_model_animations;
use super::skinning::held_layers;
use super::*;

/// Hold a preview at `H2_SHOT_FRAME` of the clip named `clip`, for the headless shot.
pub(in crate::app::model_preview) fn pose_for_shot(
    source: &TagSource,
    entry: &TagEntry,
    data: &mut ModelPreviewData,
    state: &mut ModelPreviewState,
    clip: &str,
) {
    let list = list_model_animations(source, entry).unwrap();
    let index = list
        .iter()
        .position(|animation| animation.name == clip)
        .unwrap_or_else(|| {
            let names: Vec<&str> = list
                .iter()
                .map(|animation| animation.name.as_str())
                .collect();
            panic!("H2_SHOT_CLIP: no clip {clip:?}; these are: {names:?}")
        });
    let layers = held_layers(&list, index, data, state);
    let decoded = decode_held_animation(source, entry, index, &layers).unwrap();
    let at = std::env::var("H2_SHOT_FRAME").map_or(0, |frame| frame.parse().unwrap());
    let frame = data
        .preview
        .nodes
        .iter()
        .map(|node| {
            let source = decoded
                .skeleton_names
                .iter()
                .position(|name| *name == node.name);
            source
                .and_then(|source| decoded.frames[at].get(source).copied())
                .unwrap_or(PreviewNodeTransform {
                    rotation: node.bind_rotation,
                    translation: node.bind_translation,
                    scale: 1.0,
                })
        })
        .collect();
    data.animations = Some(std::sync::Arc::new(list));
    state.animation.selected = Some(index);
    // The one frame held is the clip's `at`th; its IK reads that frame.
    let solvers = decoded
        .solvers
        .iter()
        .map(|solver| solver.held_at(at))
        .collect();
    state.animation.pose = Some(std::sync::Arc::new(PreviewAnimationPose {
        solvers,
        ..PreviewAnimationPose::new(index, vec![frame], &data.preview.nodes)
    }));
}
