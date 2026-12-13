//! Where a dx9 model's batches sort from: each part's point at rest and the
//! node that carries it, and that point posed.

use crate::app::model_preview::data::RenderModelPreview;

/// Where a batch sorts from, in the rest pose, and the node that carries it:
/// a rigid part (every vertex on one node, unblended) from its vertices'
/// centre, carried by that node as the model animates; a skinned part from
/// the whole model's centre, carried by none, so skinned parts all share one
/// point and keep their order among themselves (the sort is stable).
/// [`draw_order`] poses each by the frame's bones.
pub(in crate::app::model_preview) fn sort_points(
    preview: &RenderModelPreview,
) -> Vec<([f32; 3], Option<usize>)> {
    let center = preview.vertices.iter().fold([0.0f32; 3], |sum, vertex| {
        std::array::from_fn(|axis| sum[axis] + vertex.position[axis])
    });
    let count = preview.vertices.len().max(1) as f32;
    let center = center.map(|sum| sum / count);
    preview
        .batches
        .iter()
        .map(|batch| {
            let start = batch.index_start as usize;
            let end = start + batch.index_count as usize;
            let indices = preview.indices.get(start..end).unwrap_or(&[]);
            let vertex = |index: &u32| preview.vertices.get(*index as usize);
            let rigid = indices.first().and_then(vertex).is_some_and(|first| {
                indices.iter().filter_map(vertex).all(|other| {
                    other.node_indices[0] == first.node_indices[0]
                        && other.node_weights[1..].iter().all(|weight| *weight <= 0.0)
                })
            });
            if !rigid || indices.is_empty() {
                return (center, None);
            }
            let sum = indices
                .iter()
                .filter_map(vertex)
                .fold([0.0f32; 3], |sum, vertex| {
                    std::array::from_fn(|axis| sum[axis] + vertex.position[axis])
                });
            let node = indices
                .first()
                .and_then(vertex)
                .map(|first| first.node_indices[0].max(0.0) as usize);
            (sum.map(|sum| sum / indices.len() as f32), node)
        })
        .collect()
}

/// A [`sort_points`] point where `bones` pose it: a rigid part's moved with
/// its node, as the CE sort poses its own (`ce::draw::transparents`); a
/// skinned part's, or any without bones, as it rests.
pub(in crate::app::model_preview) fn posed_sort_point(
    (point, node): ([f32; 3], Option<usize>),
    bones: Option<&[[f32; 4]]>,
) -> [f32; 3] {
    match node {
        Some(node) => crate::app::model_preview::common::view::posed_on(node, point, [0.0; 3], bones).0,
        None => point,
    }
}
