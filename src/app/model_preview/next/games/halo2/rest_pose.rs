//! Halo 2 objects posed as they rest in a still level (G-H2c): the engine's
//! rule (`object_rest_pose_halo2`: a unit's `combat:<class>:<type>:idle`,
//! or its `landing_dead` 4 frames from the end when placed dead; scenery's
//! `idle`; a device's `device:position` at its position) resolved against
//! the object's graph, decoded and sampled by the object preview's own
//! animation path (`list_model_animations`, `decode_held_animation`, then
//! `animation_skinning_rows` at the rule's frame), and the model's vertices
//! skinned on the CPU, as `model.vert`'s `skinned_pose` places them
//! (`skin_point`), into the level's rigid vertex records.
//!
//! A unit's clip is found by the graph's `mode:class:type` search
//! (`UnitWeapons::find_clip`: the type, the class, then the mode falling
//! back to `any`); a clip the search reaches in a parent graph ends it with
//! nothing, as the object preview's search does. No clip found keeps the
//! default pose. What the rest pose does not move: markers (the dynamic
//! lights' attachments stay at the default pose), a unit's weapon objects
//! (not composed), a vehicle's suspension overlays, a device's power
//! overlay.

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::objects::object_rest_pose_halo2::{Halo2RestClip, Halo2RestPose};
use blam_tags::TagFile;

use crate::app::model_preview::animation::{
    PreviewAnimationEntry, PreviewAnimationPose, PreviewNodeTransform, animation_skinning_rows, decode_held_animation, list_model_animations, skin_point,
};
use crate::app::model_preview::common::math::rotate_by_rows;
use crate::app::model_preview::common::time::TICKS_PER_SECOND;
use crate::app::model_preview::data::{ModelPreviewData, RenderModelPreviewVertex};
use crate::app::model_preview::state::ModelPreviewState;
use crate::core::source::{TagEntry, TagSource};

/// The clip of `clips` the rest pose names: a named clip by its name (what
/// follows a `%` aside), a unit's action by the graph's search over `graph`
/// (the unit's `UnitWeapons`). Only a playable clip.
pub(in crate::app::model_preview) fn rest_clip_index(clips: &[PreviewAnimationEntry], graph: Option<&crate::app::model_preview::weapons::UnitWeapons>, rest: &Halo2RestPose) -> Option<usize> {
    let base = |entry: &PreviewAnimationEntry| entry.name.split('%').next().unwrap_or_default().to_owned();
    let name = match &rest.clip {
        Halo2RestClip::Named(name) => (*name).to_owned(),
        Halo2RestClip::UnitAction { mode, class, kind, action } => {
            let names: Vec<&str> = clips.iter().map(|entry| entry.name.as_str()).collect();
            let found = graph?.find_clip(&names, mode, class, kind, action)?;
            found.split('%').next().unwrap_or_default().to_owned()
        }
    };
    clips.iter().position(|entry| entry.playable && base(entry) == name)
}

/// What [`rest_skinning`] found: the skinning rows and the clip it sampled.
pub(in crate::app::model_preview) struct RestSkinning {
    /// Three rows per preview node (`world × inverse bind`).
    pub(in crate::app::model_preview) rows: Vec<[f32; 4]>,
    pub(in crate::app::model_preview) clip: String,
    pub(in crate::app::model_preview) frame: f32,
}

/// The skinning rows of `data` (loaded from `tag` at `entry`) in `rest`:
/// the clip chosen, decoded, mapped onto the preview's nodes by name (as the
/// object preview's decode handler maps it) and sampled at the rule's frame
/// through `state`'s player. `Err` says why it stays in the default pose.
pub(in crate::app::model_preview) fn rest_skinning(source: &TagSource, entry: &TagEntry, tag: &TagFile, data: &ModelPreviewData, state: &mut ModelPreviewState, rest: &Halo2RestPose) -> Result<RestSkinning, String> {
    let clips = list_model_animations(source, entry)?;
    let graph = match &rest.clip {
        Halo2RestClip::UnitAction { .. } => {
            let reader = crate::app::model_preview::load::TagReader::new(source);
            Some(crate::app::model_preview::weapons::unit_weapons(&reader, tag, None))
        }
        Halo2RestClip::Named(_) => None,
    };
    let index = rest_clip_index(&clips, graph.as_ref(), rest).ok_or_else(|| format!("no clip for {}", rest.key()))?;
    let decoded = decode_held_animation(source, entry, index, &[])?;
    let nodes = &data.preview.nodes;
    let by_name: HashMap<&str, usize> = decoded.skeleton_names.iter().enumerate().map(|(i, name)| (name.as_str(), i)).collect();
    let sources: Vec<Option<usize>> = nodes.iter().map(|node| by_name.get(node.name.as_str()).copied()).collect();
    let frames: Vec<Vec<PreviewNodeTransform>> = decoded
        .frames
        .iter()
        .map(|frame| {
            nodes
                .iter()
                .zip(&sources)
                .map(|(node, at)| {
                    at.and_then(|at| frame.get(at).copied())
                        .unwrap_or(PreviewNodeTransform { rotation: node.bind_rotation, translation: node.bind_translation, scale: 1.0 })
                })
                .collect()
        })
        .collect();
    if frames.is_empty() {
        return Err(format!("{}: no frames", clips[index].name));
    }
    let frame = rest.frame.frame(frames.len());
    let pose = PreviewAnimationPose { loop_frame: decoded.loop_frame, solvers: decoded.solvers, ..PreviewAnimationPose::new(index, frames, nodes) };
    let playback = &mut state.animation;
    playback.pose = Some(Arc::new(pose));
    playback.stopped = false;
    playback.playing = false;
    playback.looped = false;
    playback.interpolate = true;
    playback.time = frame / TICKS_PER_SECOND;
    let rows = animation_skinning_rows(data, state).ok_or("the skeleton is not drawn posed")?;
    Ok(RestSkinning { rows, clip: clips[index].name.clone(), frame })
}

/// `direction` turned by its influences' rows, weighted as [`skin_point`]
/// weighs the position, then made unit; unchanged where the weights sum to
/// nothing.
fn skin_direction(direction: [f32; 3], indices: [f32; 4], weights: [f32; 4], rows: &[[f32; 4]]) -> [f32; 3] {
    let total: f32 = weights.iter().sum();
    if total <= 0.0001 {
        return direction;
    }
    let mut out = [0.0; 3];
    for (&index, &weight) in indices.iter().zip(&weights) {
        if weight <= 0.0 {
            continue;
        }
        let Some(node) = crate::app::model_preview::animation::node_rows(rows, (index + 0.5) as usize) else { continue };
        let turned = rotate_by_rows(node, direction);
        for axis in 0..3 {
            out[axis] += weight * turned[axis];
        }
    }
    let length = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
    if length > 1e-6 { out.map(|axis| axis / length) } else { direction }
}

/// `vertices` placed by `rows` (positions by [`skin_point`], the normal and
/// tangent frame turned with them), and their bounds.
pub(in crate::app::model_preview) fn skin_vertices(vertices: &[RenderModelPreviewVertex], rows: &[[f32; 4]]) -> (Vec<RenderModelPreviewVertex>, [f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    let out: Vec<RenderModelPreviewVertex> = vertices
        .iter()
        .map(|v| {
            let position = skin_point(v.position, v.node_indices, v.node_weights, Some(rows));
            for axis in 0..3 {
                min[axis] = min[axis].min(position[axis]);
                max[axis] = max[axis].max(position[axis]);
            }
            RenderModelPreviewVertex {
                position,
                normal: skin_direction(v.normal, v.node_indices, v.node_weights, rows),
                tangent: skin_direction(v.tangent, v.node_indices, v.node_weights, rows),
                binormal: skin_direction(v.binormal, v.node_indices, v.node_weights, rows),
                ..*v
            }
        })
        .collect();
    if out.is_empty() {
        return (out, [0.0; 3], [0.0; 3]);
    }
    (out, min, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::objects::object_rest_pose_halo2::Halo2RestFrame;

    fn entry(name: &str, playable: bool) -> PreviewAnimationEntry {
        PreviewAnimationEntry { name: name.to_owned(), frame_count: 10, kind: "JMM", playable }
    }

    #[test]
    fn named_clips_match_their_whole_name_and_must_play() {
        let clips = [entry("device:position_old", true), entry("device:position", false), entry("device:position%1", true)];
        let rest = Halo2RestPose { clip: Halo2RestClip::Named("device:position"), frame: Halo2RestFrame::Ratio(1.0) };
        assert_eq!(rest_clip_index(&clips, None, &rest), Some(2), "the playable one, `%` aside");
        let idle = Halo2RestPose { clip: Halo2RestClip::Named("idle"), frame: Halo2RestFrame::First };
        assert_eq!(rest_clip_index(&clips, None, &idle), None, "no idle: the default pose");
        // A unit's action with no graph finds nothing.
        let unit = Halo2RestPose {
            clip: Halo2RestClip::UnitAction { mode: "combat".into(), class: "unarmed".into(), kind: "any".into(), action: "idle" },
            frame: Halo2RestFrame::First,
        };
        assert_eq!(rest_clip_index(&[entry("combat:unarmed:idle", true)], None, &unit), None);
    }

    fn vertex(position: [f32; 3], node: f32) -> RenderModelPreviewVertex {
        RenderModelPreviewVertex {
            position,
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.0; 2],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: [node, 0.0, 0.0, 0.0],
            node_weights: [1.0, 0.0, 0.0, 0.0],
        }
    }

    #[test]
    fn skinning_moves_and_turns_what_a_node_holds() {
        // Node 0 stays; node 1 turns a quarter about z and moves 1 along x.
        let rows = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let (out, min, max) = skin_vertices(&[vertex([1.0, 0.0, 0.0], 0.0), vertex([1.0, 0.0, 0.0], 1.0)], &rows);
        assert_eq!(out[0].position, [1.0, 0.0, 0.0], "node 0 holds it in place");
        assert_eq!(out[1].position, [1.0, 1.0, 0.0]);
        assert_eq!(out[1].tangent, [0.0, 1.0, 0.0], "the frame turns with it");
        assert_eq!(out[1].normal, [0.0, 0.0, 1.0]);
        assert_eq!((min, max), ([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]));
        // The control: weightless vertices stay where they were.
        let mut loose = vertex([2.0, 3.0, 4.0], 1.0);
        loose.node_weights = [0.0; 4];
        assert_eq!(skin_vertices(&[loose], &rows).0[0].position, [2.0, 3.0, 4.0]);
    }
}
