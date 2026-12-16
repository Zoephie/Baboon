//! A pose made world: muted nodes, world and bind matrices, skinning rows, weapon IK and the armature.

use blam_sim::models::render_models::SKINNING_NODE_LIMIT;
use crate::app::model_preview::data::ModelPreviewData;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use crate::app::model_preview::state::ModelPreviewState;
use blam_sim::animations::animation_playback::PreviewAnimationEntry;
use blam_sim::animations::animation_playback::sampled_frames;
use blam_sim::animations::animation_pose::blend_transforms;
use blam_tags::math::matrix_math::Matrix4;
use blam_tags::math::{RealPoint3d, RealQuaternion, RealVector3d};

/// Which nodes a variant's `muted nodes` hold: each named node and its whole
/// subtree (`model_postprocess_muted_nodes`, X360 0x82D96890, through
/// `model_set_muted_flag_subtree`). Nodes come parents first.
pub(in crate::app::model_preview) fn muted_nodes(
    nodes: &[RenderModelPreviewNode],
    names: &[String],
) -> Vec<bool> {
    let mut muted = vec![false; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        let parent_muted = usize::try_from(node.parent)
            .ok()
            .and_then(|parent| muted.get(parent))
            .copied()
            .unwrap_or(false);
        muted[index] = parent_muted || names.contains(&node.name);
    }
    muted
}

/// The selected variant's [`muted_nodes`]; none with no variant selected.
fn variant_muted_nodes(data: &ModelPreviewData, state: &ModelPreviewState) -> Vec<bool> {
    let nodes = &data.model.nodes;
    state
        .selected_variant
        .and_then(|index| data.variants.get(index))
        .map_or_else(
            || vec![false; nodes.len()],
            |variant| muted_nodes(nodes, &variant.muted_nodes),
        )
}

/// Each node's world rotation, translation and scale, from the local
/// transform `local` gives it: parents first, as the nodes come.
fn world_pose(
    nodes: &[RenderModelPreviewNode],
    mut local: impl FnMut(usize, &RenderModelPreviewNode) -> (RealQuaternion, RealVector3d, f32),
) -> Vec<(RealQuaternion, RealVector3d, f32)> {
    let mut world: Vec<(RealQuaternion, RealVector3d, f32)> = Vec::with_capacity(nodes.len());
    for (index, node) in nodes.iter().enumerate() {
        let local = local(index, node);
        let transform = if node.parent >= 0 {
            let (parent_rotation, parent_translation, parent_scale) = world
                .get(node.parent as usize)
                .copied()
                .unwrap_or((RealQuaternion::IDENTITY, RealVector3d::ZERO, 1.0));
            (
                (parent_rotation * local.0).normalized(),
                parent_translation + (parent_rotation * (local.1 * parent_scale)),
                parent_scale * local.2,
            )
        } else {
            local
        };
        world.push(transform);
    }
    world
}

/// A muted node's local transform (`object_handle_muted_nodes`, X360
/// 0x84A476D0): the render model node's default rotation and translation,
/// scale 1.
fn bind_transform(node: &RenderModelPreviewNode) -> (RealQuaternion, RealVector3d, f32) {
    // With no frame either side, the blend is the bind pose.
    blend_transforms(None, None, 0.0, node)
}

/// Sample the playback state into skinning-matrix rows for this draw frame —
/// three vec4 rows per preview node, `world × inverse_bind`, so an
/// unanimated node lands exactly on its bind pose. `None` draws the plain
/// bind pose.
pub(in crate::app::model_preview) fn animation_skinning_rows(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Option<Vec<[f32; 4]>> {
    let matrices = posed_node_matrices(data, state)?;
    let mut rows: Vec<[f32; 4]> = Vec::with_capacity(matrices.len() * 3);
    for (matrix, node) in matrices.iter().zip(&data.model.nodes) {
        let skin = *matrix * inverse_bind_matrix(node);
        rows.push(skin.m[0]);
        rows.push(skin.m[1]);
        rows.push(skin.m[2]);
    }
    Some(rows)
}

/// Each node's world transform as the preview poses it: [`pose_beneath`],
/// with the hand pose laid over it. `None` while nothing moves a node from
/// its bind pose.
pub(in crate::app::model_preview) fn posed_node_matrices(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Option<Vec<Matrix4>> {
    let nodes = &data.model.nodes;
    if nodes.is_empty() || nodes.len() > SKINNING_NODE_LIMIT {
        return None;
    }
    let posed = state.pose.is_posed() && state.pose.is_for(nodes);
    let animated = animated_node_matrices(data, state);
    if animated.is_none() && !posed {
        return None;
    }
    let mut matrices = animated.unwrap_or_else(|| bind_node_matrices(nodes));
    if posed {
        crate::app::model_preview::pose::apply(nodes, &mut matrices, &state.pose);
    }
    Some(matrices)
}

/// Each node's world transform beneath the hand pose: the animation's, or
/// the bind pose. Empty for a skeleton the preview draws no armature for.
pub(in crate::app::model_preview) fn pose_beneath(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Vec<Matrix4> {
    let nodes = &data.model.nodes;
    if nodes.is_empty() || nodes.len() > SKINNING_NODE_LIMIT {
        return Vec::new();
    }
    animated_node_matrices(data, state).unwrap_or_else(|| bind_node_matrices(nodes))
}

fn bind_node_matrices(nodes: &[RenderModelPreviewNode]) -> Vec<Matrix4> {
    world_pose(nodes, |_, node| bind_transform(node))
        .into_iter()
        .map(world_matrix)
        .collect()
}

/// Each node's world transform as the animation playing poses it, with the
/// game's IK (`biped_postprocess_node_matrices`, X360 0x84B1A738: the
/// weapon's, the IK set, then the chains). `None` with no animation playing.
fn animated_node_matrices(data: &ModelPreviewData, state: &ModelPreviewState) -> Option<Vec<Matrix4>> {
    let nodes = &data.model.nodes;
    let playback = &state.animation;
    let pose = (!playback.stopped)
        .then_some(playback.pose.as_ref())
        .flatten()
        .filter(|pose| !pose.frames.is_empty())?;
    let frames = sampled_frames(playback, pose.frames.len());
    let (frame_a, frame_b) = (&pose.frames[frames.0], &pose.frames[frames.1]);
    // A muted node holds its bind pose.
    let muted = variant_muted_nodes(data, state);
    let world = world_pose(nodes, |index, node| {
        if muted[index] {
            bind_transform(node)
        } else {
            blend_transforms(frame_a.get(index), frame_b.get(index), frames.2, node)
        }
    });
    let mut matrices: Vec<Matrix4> = world.into_iter().map(world_matrix).collect();
    let inverse_binds: Vec<Matrix4> = nodes.iter().map(inverse_bind_matrix).collect();
    apply_weapon_ik(data, state, &mut matrices, &inverse_binds);
    for solver in &pose.solvers {
        solver.solve(&data.model.gen3.ik_markers, nodes, &inverse_binds, &mut matrices, frames);
    }
    Some(matrices)
}

/// What a Halo 2 unit's weapons lay over the clip at `index` of `clips`.
pub(super) fn held_layers(
    clips: &[PreviewAnimationEntry],
    index: usize,
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Vec<blam_sim::units::unit_animation::PoseLayer> {
    let (Some(weapons), Some(clip)) = (data.weapons.as_ref(), clips.get(index)) else {
        return Vec::new();
    };
    let names: Vec<_> = clips.iter().map(|clip| clip.name.as_str()).collect();
    let (primary, secondary) = (state.weapon.as_deref(), state.secondary_weapon.as_deref());
    weapons.pose_layers(&names, &clip.name, primary, secondary)
}

fn world_matrix((rotation, translation, scale): (RealQuaternion, RealVector3d, f32)) -> Matrix4 {
    Matrix4::from_loc_rot_scale(
        RealPoint3d {
            x: translation.i,
            y: translation.j,
            z: translation.k,
        },
        rotation,
        scale,
    )
}

fn inverse_bind_matrix(node: &RenderModelPreviewNode) -> Matrix4 {
    Matrix4 {
        m: [
            node.inverse_bind[0],
            node.inverse_bind[1],
            node.inverse_bind[2],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

/// Hold a unit's hands to its weapon, for the clips the game does.
fn apply_weapon_ik(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    matrices: &mut [Matrix4],
    inverse_binds: &[Matrix4],
) {
    let clip = state
        .animation
        .selected
        .and_then(|index| data.animations.as_ref()?.get(index))
        .map(|entry| entry.name.as_str());
    let Some(clip) = clip else {
        return;
    };
    for point in &data.model.weapon_ik {
        let runs = match &data.weapons {
            Some(weapons) => weapons.ik_runs_through(clip, &point.scope),
            None => point.runs_through(clip),
        };
        if runs {
            point.apply(matrices, inverse_binds);
        }
    }
}

/// World-space joint positions for the armature overlay. This follows the
/// same sampled parent-local pose as GPU skinning, and falls back to the bind
/// pose when no animation is active.
pub(in crate::app::model_preview) fn armature_node_positions(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Vec<[f32; 3]> {
    armature_node_matrices(data, state)
        .iter()
        .map(Matrix4::translation)
        .collect()
}

/// Each node's world transform as the preview poses it, as the armature is
/// drawn: [`posed_node_matrices`], or the bind pose.
pub(in crate::app::model_preview) fn armature_node_matrices(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
) -> Vec<Matrix4> {
    let nodes = &data.model.nodes;
    if nodes.is_empty() || nodes.len() > SKINNING_NODE_LIMIT {
        return Vec::new();
    }
    posed_node_matrices(data, state).unwrap_or_else(|| bind_node_matrices(nodes))
}

/// Node `index`'s three rows in `rows` (an affine matrix per node, three
/// rows each, as `model.vert`'s `u_bones` holds them), or `None` past the
/// end.
pub(in crate::app::model_preview) fn node_rows(rows: &[[f32; 4]], index: usize) -> Option<&[[f32; 4]; 3]> {
    let start = index.checked_mul(3)?;
    rows.get(start..start.checked_add(3)?)?.try_into().ok()
}

/// A vertex where `model.vert`'s `skinned_pose` puts it: each influence with
/// a positive weight placed by its node's rows, the node index read as the
/// shader reads it (`int(index + 0.5)`, so a NONE `-1` reads node 0), and the
/// sum divided by the total weight, applied or not. Where nothing animates
/// (`rows` is `None`) or the weights sum to nothing, the tag's position.
///
/// An influence whose node is past the rows adds nothing; the shader reads
/// past `u_bones` there, which no tag the preview draws does.
pub(in crate::app::model_preview) fn skin_point(
    position: [f32; 3],
    indices: [f32; 4],
    weights: [f32; 4],
    rows: Option<&[[f32; 4]]>,
) -> [f32; 3] {
    let Some(rows) = rows else {
        return position;
    };
    let total: f32 = weights.iter().sum();
    if total <= 0.0001 {
        return position;
    }
    let mut result = [0.0; 3];
    for (&index, &weight) in indices.iter().zip(&weights) {
        if weight <= 0.0 {
            continue;
        }
        // `as usize` saturates below zero as GLSL's `int()` truncates
        // toward it: -1 + 0.5 reads node 0 in both.
        let Some(matrix) = node_rows(rows, (index + 0.5) as usize) else {
            continue;
        };
        let placed = blam_tags::math::matrix_math::rows_transform_point(matrix, position);
        for axis in 0..3 {
            result[axis] += weight * placed[axis];
        }
    }
    result.map(|axis| axis / total)
}

#[cfg(test)]
mod skin_point_tests {
    use super::{node_rows, skin_point};

    /// Node 0 stays put; node 1 moves everything one unit along x.
    const ROWS: [[f32; 4]; 6] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    #[test]
    fn skinning_follows_the_shader() {
        let half = skin_point([0.0; 3], [0.0, 1.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], Some(&ROWS));
        assert_eq!(half, [0.5, 0.0, 0.0]);
        let unweighted = skin_point([2.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0; 4], Some(&ROWS));
        assert_eq!(unweighted, [2.0, 0.0, 0.0]);
        assert_eq!(skin_point([3.0; 3], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], None), [3.0; 3]);
    }

    /// A NONE index with a weight reads node 0, as `int(-1.0 + 0.5)` does in
    /// the shader, and the sum is over every weight, so a dangling influence
    /// still counts in the divisor.
    #[test]
    fn a_dangling_influence_reads_node_zero_and_counts_in_the_divisor() {
        let point = skin_point([0.0; 3], [1.0, -1.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], Some(&ROWS));
        assert_eq!(point, [0.5, 0.0, 0.0]);
        // A node past the rows adds nothing but still divides.
        let past = skin_point([0.0; 3], [1.0, 9.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0], Some(&ROWS));
        assert_eq!(past, [0.5, 0.0, 0.0]);
    }

    #[test]
    fn node_rows_are_three_a_node() {
        assert_eq!(node_rows(&ROWS, 1).map(|rows| rows[0][3]), Some(1.0));
        assert_eq!(node_rows(&ROWS, 2), None);
        assert_eq!(node_rows(&ROWS, usize::MAX), None);
    }
}
