//! Decoding an animation into poses: held layers over a base, and Halo CE's own clips.

use crate::app::{TagEntry, TagSource};
use crate::app::{export::load_referenced_tag_from_source, model_preview::load::preview_model_tag};
use super::graph::{inherited_animation_order, load_graph_chain};
use blam_sim::animations::animation_pose::DecodedAnimationPose;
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
        blam_sim::animations::blend_screens_reach::lay_blend_screens(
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

/// One overlay [`decode_overlays_at_rest`] lays: an animation (its index in
/// the inherited list, `list_model_animations`' order) at a ratio of its
/// length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct RestOverlay {
    pub(in crate::app::model_preview) animation_index: usize,
    pub(in crate::app::model_preview) ratio: f32,
}

/// The frame an overlay at `ratio` plays, as Halo 2 places it
/// (`animation_frame_from_ratio` MCC Sapien S `0x68A9A0`): `ratio` of
/// `frame count − 1` (plus 0.0001), kept in `[0, frame count − 1 + 0.0001]`;
/// its whole frame and the fraction toward the next
/// (`animation_compute_orientations` S `0x7CABC0` truncates the frame and
/// keeps the remainder as the blend).
fn overlay_frame_at(frame_count: usize, ratio: f32) -> (usize, f32) {
    let last = frame_count.max(1) as f32 - 1.0 + 0.0001;
    let at = last * ratio;
    let at = if at >= 0.0 { at.min(last) } else { 0.0 };
    let whole = at.trunc();
    (whole as usize, at - whole)
}

/// `a` toward `b` by `blend`: rotation nlerp on the shorter arc,
/// translation and scale linear (the overlay's own deltas blend so; the
/// base is shared, so blending the composed rows is the same).
fn blend_rows(a: &[blam_tags::NodeTransform], b: &[blam_tags::NodeTransform], blend: f32) -> Vec<blam_tags::NodeTransform> {
    a.iter()
        .zip(b)
        .map(|(a, b)| blam_tags::NodeTransform {
            rotation: a.rotation.nlerp(b.rotation, blend),
            translation: blam_tags::math::RealPoint3d {
                x: a.translation.x + (b.translation.x - a.translation.x) * blend,
                y: a.translation.y + (b.translation.y - a.translation.y) * blend,
                z: a.translation.z + (b.translation.z - a.translation.z) * blend,
            },
            scale: a.scale + (b.scale - a.scale) * blend,
        })
        .collect()
}

/// The model of `entry` with no base animation (its default pose,
/// `build_defaults` over the model's own graph's skeleton) and `overlays`
/// laid over it in order, each at full weight and its ratio, as Halo 2's
/// animation manager plays overlays over an empty base channel
/// (`runtime_overlay_frame`, the game's `k_overlay_blend`; G-H2f: a
/// vehicle at rest, `vehicles.cpp` S `0xA3AB30`). An overlay from a parent
/// graph decodes against that graph's skeleton and reaches the model's by
/// node name. One frame. `Err` for an overlay that is not one (not a JMO),
/// has no payload, or is not listed.
pub(in crate::app::model_preview) fn decode_overlays_at_rest(
    source: &TagSource,
    entry: &TagEntry,
    overlays: &[RestOverlay],
) -> Result<DecodedAnimationPose, String> {
    let model =
        crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    let model = preview_model_tag(source, &model)?.unwrap_or(model);
    let root = model.root();
    let jmad_ref =
        tag_ref_path(&root, "animation").ok_or("This model references no animation graph.")?;
    let chain = load_graph_chain(source, &jmad_ref)?;
    let animations = chain
        .iter()
        .map(|jmad| Animation::new(jmad).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let order = inherited_animation_order(&animations);
    let jmad = &chain[0];
    let skeleton = Skeleton::from_tag(jmad);
    let render_tag = tag_ref_path(&root, "render model").and_then(|reference| {
        load_referenced_tag_from_source(source, &reference, "render_model", *b"mode").ok()
    });
    let object_space =
        blam_tags::extract::animation::additional_node_data_is_object_space(&animations[0]);
    let mut row = blam_tags::extract::animation::build_defaults(
        &skeleton,
        jmad,
        render_tag.as_ref(),
        object_space,
    );
    for overlay in overlays {
        let (graph, index) = order
            .get(overlay.animation_index)
            .copied()
            .ok_or("The graph no longer lists this animation.")?;
        let group = animations[graph]
            .get(index)
            .ok_or("The graph no longer lists this animation.")?;
        let name = group.name.clone().unwrap_or_else(|| format!("animation {index}"));
        if group.blob.is_empty() {
            return Err(format!("{name}: no payload"));
        }
        if blam_tags::extract::animation::jma_kind_for(group) != JmaKind::Jmo {
            return Err(format!("{name}: not an overlay"));
        }
        let clip = group.decode().map_err(|error| format!("{name}: {error}"))?;
        let own_skeleton;
        let (layer_skeleton, to_base) = if graph == 0 {
            (&skeleton, None)
        } else {
            own_skeleton = Skeleton::from_tag(&chain[graph]);
            let to_base = nodes_by_name(&own_skeleton, &skeleton);
            (&own_skeleton, Some(to_base))
        };
        // The base row as the layer's skeleton lists its nodes; one the
        // base does not have rests where nothing moves it.
        let layer_row: Vec<blam_tags::NodeTransform> = match &to_base {
            None => row.clone(),
            Some(to_base) => to_base
                .iter()
                .map(|at| at.and_then(|at| row.get(at).copied()).unwrap_or(blam_tags::NodeTransform::IDENTITY))
                .collect(),
        };
        let (frame, blend) = overlay_frame_at(usize::from(clip.frame_count), overlay.ratio);
        let last = usize::from(clip.frame_count.max(1)) - 1;
        let at = clip.runtime_overlay_frame(layer_skeleton, &layer_row, frame.min(last));
        let composed = if blend > 0.0 && frame < last {
            let next = clip.runtime_overlay_frame(layer_skeleton, &layer_row, frame + 1);
            blend_rows(&at, &next, blend)
        } else {
            at
        };
        for (layer_node, new) in composed.into_iter().enumerate() {
            let node = match &to_base {
                None => Some(layer_node),
                Some(to_base) => to_base.get(layer_node).copied().flatten(),
            };
            if let Some(old) = node.and_then(|node| row.get_mut(node)) {
                *old = new;
            }
        }
    }
    let pose = blam_tags::Pose { frames: vec![row] };
    Ok(DecodedAnimationPose::new(&skeleton, &pose, 0))
}

/// Frame `frame` of the overlay `animation_index` of `entry` (its index in
/// the inherited list, `list_model_animations`' order) laid over each of
/// `frames` (rows in `skeleton_names`' order, reached by node name), as Halo
/// 3's runtime plays an overlay channel over the channels before it
/// (`runtime_overlay_frame`: on its animated tracks rotation `base × delta`,
/// translation `base + delta`, scale `base × delta`). A node the rows do not
/// name is left alone. `Err` for an animation that is not an overlay (not a
/// JMO), has no payload, or is not listed.
pub(in crate::app::model_preview) fn lay_overlay_frame(
    source: &TagSource,
    entry: &TagEntry,
    animation_index: usize,
    frame: usize,
    skeleton_names: &[String],
    frames: &mut [Vec<blam_sim::animations::animation_pose::PreviewNodeTransform>],
) -> Result<(), String> {
    use blam_sim::animations::animation_pose::PreviewNodeTransform;
    use blam_tags::math::{RealPoint3d, RealQuaternion};
    let model =
        crate::core::source::read_entry(source, entry).map_err(|error| error.to_string())?;
    let model = preview_model_tag(source, &model)?.unwrap_or(model);
    let jmad_ref =
        tag_ref_path(&model.root(), "animation").ok_or("This model references no animation graph.")?;
    let chain = load_graph_chain(source, &jmad_ref)?;
    let animations = chain
        .iter()
        .map(|jmad| Animation::new(jmad).map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let (graph, index) = inherited_animation_order(&animations)
        .get(animation_index)
        .copied()
        .ok_or("The graph no longer lists this animation.")?;
    let group = animations[graph].get(index).ok_or("The graph no longer lists this animation.")?;
    let name = group.name.clone().unwrap_or_else(|| format!("animation {index}"));
    if group.blob.is_empty() {
        return Err(format!("{name}: no payload"));
    }
    if blam_tags::extract::animation::jma_kind_for(group) != JmaKind::Jmo {
        return Err(format!("{name}: not an overlay"));
    }
    let clip = group.decode().map_err(|error| format!("{name}: {error}"))?;
    let skeleton = Skeleton::from_tag(&chain[graph]);
    let to_rows: Vec<Option<usize>> =
        skeleton.nodes.iter().map(|node| skeleton_names.iter().position(|other| *other == node.name)).collect();
    let frame = frame.min(usize::from(clip.frame_count.max(1)) - 1);
    for row in frames.iter_mut() {
        let base: Vec<blam_tags::NodeTransform> = to_rows
            .iter()
            .map(|at| match at.and_then(|at| row.get(at)) {
                Some(t) => blam_tags::NodeTransform {
                    rotation: RealQuaternion { i: t.rotation[0], j: t.rotation[1], k: t.rotation[2], w: t.rotation[3] },
                    translation: RealPoint3d { x: t.translation[0], y: t.translation[1], z: t.translation[2] },
                    scale: t.scale,
                },
                None => blam_tags::NodeTransform::IDENTITY,
            })
            .collect();
        let composed = clip.runtime_overlay_frame(&skeleton, &base, frame);
        for (new, at) in composed.iter().zip(&to_rows) {
            if let Some(old) = at.and_then(|at| row.get_mut(at)) {
                *old = PreviewNodeTransform::from_node_transform(new);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod rest_overlay_tests {
    use super::overlay_frame_at;

    /// Halo 2's ratio-to-frame rule (S `0x68A9A0`): ratio 0 is the first
    /// frame, 1 the last, 0.5 of 21 frames frame 10 (the 0.0001 past it
    /// rounds nothing up), 0.5 of 2 frames halfway between them; out of
    /// range clamps. The control (must disagree): 0.5 of 21 frames is not
    /// frame 0.
    #[test]
    fn overlay_ratios_place_frames_as_the_game() {
        assert_eq!(overlay_frame_at(21, 0.0), (0, 0.0));
        let (frame, blend) = overlay_frame_at(21, 1.0);
        assert_eq!(frame, 20);
        assert!(blend < 0.001);
        let (frame, blend) = overlay_frame_at(21, 0.5);
        assert_eq!(frame, 10);
        assert!(blend < 0.001);
        let (frame, blend) = overlay_frame_at(2, 0.5);
        assert_eq!(frame, 0);
        assert!((blend - 0.50005).abs() < 1e-4);
        assert_eq!(overlay_frame_at(21, -1.0), (0, 0.0));
        assert_eq!(overlay_frame_at(21, 3.0).0, 20);
        let (frame, blend) = overlay_frame_at(1, 0.5);
        assert_eq!(frame, 0, "one frame: always it");
        assert!(blend < 0.001);
        assert_ne!(overlay_frame_at(21, 0.5).0, 0);
    }
}
