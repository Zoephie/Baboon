//! An animation pose: node transforms, decoded and preview poses, and the blends between them.

#[cfg(test)]
use crate::app::{TagEntry, TagSource};
use crate::app::model_preview::data::RenderModelPreviewNode;
#[cfg(test)]
use crate::app::model_preview::{data::ModelPreviewData, state::ModelPreviewState};
#[cfg(test)]
use super::decode::decode_held_animation;
#[cfg(test)]
use super::graph::list_model_animations;
#[cfg(test)]
use super::skinning::held_layers;
use blam_tags::math::{RealQuaternion, RealVector3d};
use blam_tags::{NodeTransform, Skeleton};

/// One node's transform at one frame, parent-local.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewNodeTransform {
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub scale: f32,
}

impl PreviewNodeTransform {
    pub(super) fn from_node_transform(transform: &NodeTransform) -> Self {
        // The engine decodes rotations exactly as the game does, and the game
        // has no zero-to-identity rule: its normalize multiplies by
        // 1/sqrt(dot(q, q)) unguarded, so a corrupt key can come out NaN. The
        // preview must still draw, so a non-finite rotation stands as identity
        // here, where every decoded pose enters the preview.
        let rotation = transform.rotation.normalized().to_array();
        let rotation = if rotation.iter().all(|value| value.is_finite()) {
            rotation
        } else {
            RealQuaternion::IDENTITY.to_array()
        };
        Self {
            rotation,
            translation: [
                transform.translation.x,
                transform.translation.y,
                transform.translation.z,
            ],
            // A scale of 0 is real data: a clip hides a node (a magazine, a
            // grenade) by scaling it to nothing, and the world pose carries
            // that through its subtree. Only a non-finite scale is junk.
            scale: if transform.scale.is_finite() {
                transform.scale
            } else {
                1.0
            },
        }
    }
}

/// A decoded animation in SKELETON node order, straight off the worker. The
/// handler maps it onto the preview's node order by name.
#[derive(Debug, Clone)]
pub(crate) struct DecodedAnimationPose {
    pub skeleton_names: Vec<String>,
    pub frames: Vec<Vec<PreviewNodeTransform>>,
    /// The animation's `loop frame index`.
    pub loop_frame: usize,
    /// What the clip solves after its sampled pose, in order.
    pub solvers: Vec<std::sync::Arc<dyn crate::app::model_preview::animation::ik::solve::PoseSolver>>,
}

impl DecodedAnimationPose {
    pub(in crate::app::model_preview) fn new(
        skeleton: &Skeleton,
        pose: &blam_tags::Pose,
        loop_frame: usize,
    ) -> Self {
        Self {
            loop_frame,
            solvers: Vec::new(),
            skeleton_names: skeleton
                .nodes
                .iter()
                .map(|node| node.name.clone())
                .collect(),
            frames: pose
                .frames
                .iter()
                .map(|frame| {
                    frame
                        .iter()
                        .map(PreviewNodeTransform::from_node_transform)
                        .collect()
                })
                .collect(),
        }
    }
}

/// A decoded animation mapped onto `RenderModelPreview::nodes` order, ready
/// to sample every draw frame.
#[derive(Debug, Clone)]
pub(crate) struct PreviewAnimationPose {
    /// Which list entry this is, so a stale selection change re-decodes.
    pub animation_index: usize,
    /// `frames[frame][preview_node]`, parent-local.
    pub frames: Vec<Vec<PreviewNodeTransform>>,
    /// How far any frame can carry a node from the model origin; see
    /// [`PreviewAnimationPose::new`]. Worked out once here: the camera needs
    /// it every frame, and it walks every node of every frame.
    pub reach: f32,
    /// The frame looping playback continues from after the last; 0 restarts.
    pub loop_frame: usize,
    /// What the clip solves after each sampled pose, in order.
    pub solvers: Vec<std::sync::Arc<dyn crate::app::model_preview::animation::ik::solve::PoseSolver>>,
}

impl PreviewAnimationPose {
    /// `frames` in `nodes`' order, whose parents bound how far a frame
    /// carries a node ([`pose_reach_bound`]).
    pub fn new(
        animation_index: usize,
        frames: Vec<Vec<PreviewNodeTransform>>,
        nodes: &[RenderModelPreviewNode],
    ) -> Self {
        let reach = pose_reach_bound(&frames, nodes);
        Self {
            animation_index,
            frames,
            reach,
            loop_frame: 0,
            solvers: Vec::new(),
        }
    }
}

/// How far a decoded pose can carry any node from the model origin: down
/// each node's real parent chain, as the world pose compounds it
/// (`world_pose`: a child's translation scaled by its parent's world scale,
/// its scale times the parent's), each link's translation norm added to its
/// parent's reach. Rotations preserve norms, so a node can never be further
/// out than that; nested scales of 2 and 2 put a grandchild's link 4 times
/// out, and the bound says so. It sizes the camera's depth window.
fn pose_reach_bound(frames: &[Vec<PreviewNodeTransform>], nodes: &[RenderModelPreviewNode]) -> f32 {
    let mut reach = 0.0f32;
    // Each node's reach and world scale this frame, parents first.
    let mut chain: Vec<(f32, f32)> = Vec::with_capacity(nodes.len());
    for frame in frames {
        chain.clear();
        for (index, transform) in frame.iter().enumerate() {
            let [x, y, z] = transform.translation;
            let link = (x * x + y * y + z * z).sqrt();
            let parent = nodes
                .get(index)
                .and_then(|node| usize::try_from(node.parent).ok())
                .and_then(|parent| chain.get(parent).copied());
            let (out, scale) = match parent {
                Some((parent_reach, parent_scale)) => {
                    (parent_reach + parent_scale * link, parent_scale * transform.scale.abs())
                }
                None => (link, transform.scale.abs()),
            };
            reach = reach.max(out);
            chain.push((out, scale));
        }
    }
    if reach.is_finite() { reach } else { 0.0 }
}

/// Hold a preview at `H2_SHOT_FRAME` of the clip named `clip`, for the headless shot.
#[cfg(test)]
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

/// Blend one node between two frames — nlerp on the shorter arc for the
/// rotation, lerp for translation and scale — falling back to the node's own
/// bind pose when the animation carries no entry for it.
pub(super) fn blend_transforms(
    a: Option<&PreviewNodeTransform>,
    b: Option<&PreviewNodeTransform>,
    blend: f32,
    node: &RenderModelPreviewNode,
) -> (RealQuaternion, RealVector3d, f32) {
    let bind = PreviewNodeTransform {
        rotation: node.bind_rotation,
        translation: node.bind_translation,
        scale: 1.0,
    };
    let a = a.unwrap_or(&bind);
    let b = b.unwrap_or(&bind);
    let qa = quat(a.rotation);
    let mut qb = quat(b.rotation);
    if qa.dot(qb) < 0.0 {
        qb = -qb;
    }
    let rotation = qa.nlerp(qb, blend).normalized();
    let translation = RealVector3d {
        i: a.translation[0] + (b.translation[0] - a.translation[0]) * blend,
        j: a.translation[1] + (b.translation[1] - a.translation[1]) * blend,
        k: a.translation[2] + (b.translation[2] - a.translation[2]) * blend,
    };
    let scale = a.scale + (b.scale - a.scale) * blend;
    (rotation, translation, scale)
}

pub(super) fn quat(values: [f32; 4]) -> RealQuaternion {
    RealQuaternion {
        i: values[0],
        j: values[1],
        k: values[2],
        w: values[3],
    }
}

#[cfg(test)]
mod non_finite_rotation_tests {
    use super::PreviewNodeTransform;
    use blam_tags::NodeTransform;
    use blam_tags::math::RealQuaternion;

    /// A NaN rotation from the decoder draws as identity rather than
    /// poisoning the node's matrix; a finite one passes through normalized.
    #[test]
    fn a_nan_rotation_enters_the_preview_as_identity() {
        let mut transform = NodeTransform::IDENTITY;
        transform.rotation = RealQuaternion { i: f32::NAN, j: 0.0, k: 0.0, w: f32::NAN };
        let preview = PreviewNodeTransform::from_node_transform(&transform);
        assert_eq!(preview.rotation, RealQuaternion::IDENTITY.to_array());

        transform.rotation = RealQuaternion { i: 0.0, j: 0.0, k: 0.0, w: 2.0 };
        let preview = PreviewNodeTransform::from_node_transform(&transform);
        assert_eq!(preview.rotation, [0.0, 0.0, 0.0, 1.0], "a finite rotation is only normalized");
    }
}
