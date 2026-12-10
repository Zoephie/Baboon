//! Decoding an animation into poses: held layers over a base, and Halo CE's own clips.

use crate::app::{TagEntry, TagSource};
use crate::app::{export::load_referenced_tag_from_source, model_preview::load::preview_model_tag};
use super::graph::{inherited_animation_order, load_graph_chain};
use super::pose::DecodedAnimationPose;
use blam_tags::paths::tag_ref_path;
use blam_tags::{Animation, AnimationGraph, JmaKind, Skeleton, TagFile};

/// [`decode_held_animation`] with no weapon held, for the tests.
#[cfg(test)]
pub(super) fn decode_model_animation(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
) -> Result<DecodedAnimationPose, String> {
    decode_held_animation(source, entry, animation_index, &[])
}

/// Where `clip` is found in the graph chain, nearest first: the graph that
/// holds it and its group. The layer was chosen from the whole inherited list,
/// so it is looked up the way that list resolves a name, a child's override
/// before its parent's clip.
fn find_in_chain<'a, 'b>(
    animations: &'b [Animation<'a>],
    clip: &str,
) -> Option<(usize, &'b blam_tags::AnimationGroup<'a>)> {
    animations
        .iter()
        .enumerate()
        .find_map(|(graph, animation)| animation.find(clip).map(|group| (graph, group)))
}

/// For each node of `layer`, the node of `base` of the same name, if any:
/// how a layer from another graph of the chain reaches the base clip's
/// skeleton.
pub(super) fn nodes_by_name(layer: &Skeleton, base: &Skeleton) -> Vec<Option<usize>> {
    layer
        .nodes
        .iter()
        .map(|node| base.nodes.iter().position(|other| other.name == node.name))
        .collect()
}

/// Lay `layer` over every frame of `pose`, leaving the arm it does not reach.
/// `pose` is in `skeleton`, the skeleton of graph `base_graph` of `chain`; the
/// layer's clip may come from another graph of the chain, and then decodes
/// against that graph's skeleton and reaches `pose` by node name.
fn lay_over(
    pose: &mut blam_tags::Pose,
    chain: &[TagFile],
    animations: &[Animation<'_>],
    base_graph: usize,
    skeleton: &Skeleton,
    left_arm: &[bool],
    layer: &crate::app::model_preview::weapons::PoseLayer,
) {
    use crate::app::model_preview::weapons::Arm;
    let Some((graph, group)) = find_in_chain(animations, &layer.clip) else {
        return;
    };
    let Ok(clip) = group.decode() else {
        return;
    };
    let own_skeleton;
    let (layer_skeleton, to_base) = if graph == base_graph {
        (skeleton, None)
    } else {
        let Some(tag) = chain.get(graph) else {
            return;
        };
        own_skeleton = Skeleton::from_tag(tag);
        let to_base = nodes_by_name(&own_skeleton, skeleton);
        (&own_skeleton, Some(to_base))
    };
    let kind = blam_tags::extract::animation::jma_kind_for(group);
    for row in &mut pose.frames {
        // The base row as the layer's skeleton lists its nodes; one the base
        // does not have rests where nothing moves it.
        let layer_row: std::borrow::Cow<'_, [blam_tags::NodeTransform]> = match &to_base {
            None => std::borrow::Cow::Borrowed(row.as_slice()),
            Some(to_base) => to_base
                .iter()
                .map(|at| at.and_then(|at| row.get(at).copied()).unwrap_or(blam_tags::NodeTransform::IDENTITY))
                .collect(),
        };
        let composed = match kind {
            JmaKind::Jmo => clip.runtime_overlay_pose(layer_skeleton, &layer_row),
            JmaKind::Jmr => {
                clip.retargeted_replacement_pose(layer_skeleton, &layer_row, &group.object_space_parents)
            }
            _ => clip.replacement_pose(layer_skeleton, &layer_row),
        };
        let Some(composed) = composed.frames.into_iter().next() else {
            continue;
        };
        for (layer_node, new) in composed.into_iter().enumerate() {
            let node = match &to_base {
                None => Some(layer_node),
                Some(to_base) => to_base.get(layer_node).copied().flatten(),
            };
            let Some(node) = node else {
                continue;
            };
            let on_left = left_arm.get(node).copied().unwrap_or(false);
            let reached = match layer.arm {
                None => true,
                Some(Arm::Left) => on_left,
                Some(Arm::NotLeft) => !on_left,
            };
            if let (true, Some(old)) = (reached, row.get_mut(node)) {
                *old = new;
            }
        }
    }
}

/// Worker half of the decode request: the extractor's exact composition
/// recipe (`write_group_jma`), minus the file write, with what a held weapon
/// lays over the clip.
pub(in crate::app::model_preview) fn decode_held_animation(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
    layers: &[crate::app::model_preview::weapons::PoseLayer],
) -> Result<DecodedAnimationPose, String> {
    let model =
        crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    if let Some(decoded) = crate::app::model_preview::load::decode_own_animation(source, &model, animation_index)
    {
        return decoded;
    }
    let model = preview_model_tag(source, &model)?.unwrap_or(model);
    let root = model.root();
    let jmad_ref =
        tag_ref_path(&root, "animation").ok_or("This model references no animation graph.")?;
    let chain = load_graph_chain(source, &jmad_ref)?;
    let animations = chain
        .iter()
        .map(|jmad| Animation::new(jmad).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let (graph, animation_index) = inherited_animation_order(&animations)
        .get(animation_index)
        .copied()
        .ok_or("The graph no longer lists this animation.")?;
    // An inherited clip decodes against the graph that holds it, and reaches
    // the model by node name.
    let (jmad, animation) = (&chain[graph], &animations[graph]);
    let skeleton = Skeleton::from_tag(jmad);
    let render_tag = tag_ref_path(&root, "render model").and_then(|reference| {
        load_referenced_tag_from_source(source, &reference, "render_model", *b"mode").ok()
    });
    let object_space =
        blam_tags::extract::animation::additional_node_data_is_object_space(animation);
    let defaults = blam_tags::extract::animation::build_defaults(
        &skeleton,
        jmad,
        render_tag.as_ref(),
        object_space,
    );
    let group = animation
        .get(animation_index)
        .ok_or("The graph no longer lists this animation.")?;
    if group.blob.is_empty() {
        return Err(
            "This animation has no payload — a composite/runtime blend, or data the build \
             never kept."
                .to_owned(),
        );
    }
    let clip = group.decode().map_err(|error| error.to_string())?;

    let kind = blam_tags::extract::animation::jma_kind_for(group);
    let base = match kind {
        JmaKind::Jmo | JmaKind::Jmr => {
            let graph = AnimationGraph::from_tag(jmad);
            animation
                .overlay_base_pose(&graph, group, &skeleton, &defaults)
                .unwrap_or_else(|| defaults.clone())
        }
        _ => defaults.clone(),
    };
    // Halo 2, Halo 3 and ODST compose as their solver does. Graphs with
    // Reach's data-driven blocks (Reach, Halo 4, H2A, Campaign Evolved) keep
    // the export composition until their solver's rules are checked.
    let solver_rules = jmad
        .root()
        .field_path("definitions/NEW blend screens")
        .is_none();
    let mut pose = match kind {
        JmaKind::Jmo if solver_rules => clip.runtime_overlay_pose(&skeleton, &base),
        JmaKind::Jmr if solver_rules => {
            clip.retargeted_replacement_pose(&skeleton, &base, &group.object_space_parents)
        }
        JmaKind::Jmo => {
            let (mut reference, mut body) = clip.overlay_pose(&skeleton, &base);
            body.apply_object_space_corrections(
                &mut reference,
                &skeleton,
                &base,
                &group.object_space_parents,
            );
            body
        }
        JmaKind::Jmr => {
            let mut body = clip.replacement_pose(&skeleton, &base);
            let mut reference = base.clone();
            body.apply_object_space_corrections(
                &mut reference,
                &skeleton,
                &base,
                &group.object_space_parents,
            );
            body
        }
        _ => clip.pose(&skeleton, Some(&defaults)),
    };
    // Reach's data-driven board lays the state's blend screens over an
    // action: at rest, aiming and looking ahead.
    if !matches!(kind, JmaKind::Jmo | JmaKind::Jmr) {
        crate::app::model_preview::animation::blend_screens::lay_blend_screens(
            jmad,
            animation,
            &skeleton,
            animation_index,
            &mut pose,
        );
    }
    if !layers.is_empty() {
        let left_arm = crate::app::model_preview::weapons::left_arm_nodes(jmad);
        for layer in layers {
            lay_over(&mut pose, &chain, &animations, graph, &skeleton, &left_arm, layer);
        }
    }

    let loop_frame = usize::try_from(group.loop_frame_index).unwrap_or(0);
    let graphs: Vec<&TagFile> = chain[graph..].iter().collect();
    Ok(DecodedAnimationPose {
        solvers: crate::app::model_preview::load::read_pose_solvers(&graphs, group),
        ..DecodedAnimationPose::new(&skeleton, &pose, loop_frame)
    })
}
