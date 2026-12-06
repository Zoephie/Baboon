//! The order blended batches draw in.

use std::sync::{Arc, Weak};

use crate::app::model_preview::{
    frame::ModelGpuFrame, data::{RenderModelPreview, RenderModelPreviewBatch},
};
use crate::app::model_preview::common::view::posed_on;
use crate::app::model_preview::gen3::render::Gen3BatchRef;
use super::camera_view_frame;

/// Each batch's middle in bind space and the node that carries most of it,
/// worked out the first time the batch sorts and kept while its preview
/// lives: averaging every vertex of a large glass or decal batch each frame
/// would cost what the pose then moves for free. By batch, once known.
type BatchMiddles = Vec<Option<BatchMiddle>>;

/// A batch's bind-space middle and its heaviest node.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BatchMiddle {
    middle: [f32; 3],
    node: usize,
}

#[derive(Default)]
pub(in crate::app::model_preview) struct BatchCentroids {
    /// By preview, each batch's middle once known. A preview's entry goes once
    /// nothing else holds the preview, so a new one at the same address never
    /// finds the old one's.
    held: Vec<(Weak<RenderModelPreview>, BatchMiddles)>,
}

impl BatchCentroids {
    /// `batch`'s middle where `bones` pose it: the bind-space middle, from the
    /// cache or worked out now, carried by its heaviest node, as the sprites it
    /// sorts among are measured where they are posed (WP16a-S2-04).
    pub(super) fn posed(
        &mut self,
        preview: &Arc<RenderModelPreview>,
        batch: &Gen3BatchRef,
        bones: Option<&[[f32; 4]]>,
    ) -> [f32; 3] {
        let BatchMiddle { middle, node } = self.centroid(preview, batch);
        posed_on(node, middle, [1.0, 0.0, 0.0], bones).0
    }

    /// Where `batch` sorts where `bones` pose it, and how much farther than
    /// that it is taken to lie: its game's own sort point where the batch
    /// carries one (Halo 3's and ODST's positioning point on its region's
    /// first node, a tenth farther per region; WP16a-S2-04), else its posed
    /// middle ([`Self::posed`]), the rule kept for Reach and Halo 4, whose
    /// own are not carried.
    pub(super) fn sort_point(
        &mut self,
        preview: &Arc<RenderModelPreview>,
        batch: &Gen3BatchRef,
        bones: Option<&[[f32; 4]]>,
    ) -> ([f32; 3], f32) {
        match batch.sort_position {
            Some(sort) => (posed_on(sort.node, sort.point, [1.0, 0.0, 0.0], bones).0, sort.farther),
            None => (self.posed(preview, batch, bones), 0.0),
        }
    }

    /// `batch`'s bind-space middle and heaviest node, from the cache or worked
    /// out now.
    fn centroid(&mut self, preview: &Arc<RenderModelPreview>, batch: &Gen3BatchRef) -> BatchMiddle {
        self.held.retain(|(held, _)| held.strong_count() > 0);
        let at = match self
            .held
            .iter()
            .position(|(held, _)| std::ptr::eq(held.as_ptr(), Arc::as_ptr(preview)))
        {
            Some(at) => at,
            None => {
                self.held
                    .push((Arc::downgrade(preview), vec![None; preview.batches.len()]));
                self.held.len() - 1
            }
        };
        match self.held[at].1.get_mut(batch.index()) {
            Some(Some(centroid)) => *centroid,
            Some(slot) => *slot.insert(batch_centroid(preview, batch)),
            None => batch_centroid(preview, batch),
        }
    }
}

/// The average of `batch`'s vertex positions, in bind space, and the node
/// that weighs most over them (the lowest of a tie).
fn batch_centroid(preview: &RenderModelPreview, batch: &RenderModelPreviewBatch) -> BatchMiddle {
    let start = batch.index_start as usize;
    let indices = preview
        .indices
        .get(start..start + batch.index_count as usize)
        .unwrap_or(&[]);
    let places = indices
        .iter()
        .filter_map(|index| preview.vertices.get(*index as usize));
    let (mut sum, mut count) = ([0.0; 3], 0.0);
    let mut weights: Vec<f32> = Vec::new();
    for vertex in places {
        sum = std::array::from_fn(|axis| sum[axis] + vertex.position[axis]);
        count += 1.0;
        for (node, weight) in vertex.node_indices.iter().zip(vertex.node_weights) {
            // A NaN node is no node, as a negative one is.
            if weight <= 0.0 || node.is_nan() || *node < 0.0 {
                continue;
            }
            let node = *node as usize;
            if weights.len() <= node {
                weights.resize(node + 1, 0.0);
            }
            weights[node] += weight;
        }
    }
    let node = weights
        .iter()
        .enumerate()
        .fold((0, 0.0), |(best, most), (node, &weight)| {
            if weight > most { (node, weight) } else { (best, most) }
        })
        .0;
    BatchMiddle {
        middle: sum.map(|axis| axis / f32::max(count, 1.0)),
        node,
    }
}

/// How far along the view a batch's sort point lies, as sprites measure
/// theirs, plus however much farther its game takes it to lie
/// ([`BatchCentroids::sort_point`]); Halo 3's `add_element` subtracts that
/// offset from its `z_sort` (Ares `render/render_transparents.cpp:260`).
pub(super) fn batch_distance(
    centroids: &mut BatchCentroids,
    frame: &ModelGpuFrame,
    batch: &Gen3BatchRef,
) -> f32 {
    let (point, farther) =
        centroids.sort_point(&frame.preview, batch, frame.bones.as_deref().map(Vec::as_slice));
    let view = camera_view_frame(&frame.camera);
    (0..3)
        .map(|axis| (point[axis] - view.eye[axis]) * view.forward[axis])
        .sum::<f32>()
        + farther
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::data::RenderModelPreviewVertex;

    fn preview(x: f32) -> Arc<RenderModelPreview> {
        let vertex = |position| RenderModelPreviewVertex {
            position,
            ..Default::default()
        };
        Arc::new(RenderModelPreview {
            vertices: vec![vertex([x, 0.0, 0.0]), vertex([x + 2.0, 4.0, 0.0])],
            indices: vec![0, 1],
            batches: vec![RenderModelPreviewBatch {
                index_count: 2,
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    #[test]
    fn a_batch_middle_is_kept_for_its_preview_and_worked_out_anew_for_another() {
        let mut centroids = BatchCentroids::default();
        let first = preview(0.0);
        let batch = Gen3BatchRef::new(&first, 0).expect("one batch");
        assert_eq!(centroids.posed(&first, &batch, None), [1.0, 2.0, 0.0]);
        assert_eq!(centroids.posed(&first, &batch, None), [1.0, 2.0, 0.0]);
        drop(batch);
        drop(first);
        // A new preview, perhaps at the old one's address, does not read the
        // old middle.
        let second = preview(10.0);
        let batch = Gen3BatchRef::new(&second, 0).expect("one batch");
        assert_eq!(centroids.posed(&second, &batch, None), [11.0, 2.0, 0.0]);
        assert_eq!(centroids.held.len(), 1, "the dropped preview's entry went");
    }

    /// WP16a-S2-04: a blended batch sorted where it stands at rest while the
    /// sprites it sorts among are measured posed. Its middle now rides its
    /// heaviest node: here node 1, which the pose moves 10 along x.
    #[test]
    fn a_batch_middle_sorts_where_its_heaviest_node_is_posed() {
        let vertex = |position, nodes: [f32; 4], weights: [f32; 4]| RenderModelPreviewVertex {
            position,
            node_indices: nodes,
            node_weights: weights,
            ..Default::default()
        };
        let preview = Arc::new(RenderModelPreview {
            vertices: vec![
                vertex([0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.75, 0.25, 0.0, 0.0]),
                vertex([2.0, 4.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.4, 0.6, 0.0, 0.0]),
            ],
            indices: vec![0, 1],
            batches: vec![RenderModelPreviewBatch {
                index_count: 2,
                ..Default::default()
            }],
            ..Default::default()
        });
        let batch = Gen3BatchRef::new(&preview, 0).expect("one batch");
        let mut centroids = BatchCentroids::default();
        assert_eq!(
            centroids.centroid(&preview, &batch),
            BatchMiddle { middle: [1.0, 2.0, 0.0], node: 1 },
            "node 1 weighs 1.35 against node 0's 0.65"
        );
        let rest = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let moved = [[1.0, 0.0, 0.0, 10.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let bones: Vec<[f32; 4]> = rest.into_iter().chain(moved).collect();
        assert_eq!(centroids.posed(&preview, &batch, Some(&bones)), [11.0, 2.0, 0.0]);
        assert_eq!(centroids.posed(&preview, &batch, None), [1.0, 2.0, 0.0], "unposed, it stands at rest");
        assert_eq!(
            centroids.sort_point(&preview, &batch, Some(&bones)),
            ([11.0, 2.0, 0.0], 0.0),
            "with no sort point of its own it sorts by its posed middle"
        );
    }

    /// WP16a-S2-04: a Halo 3 part carries its own sort point (its positioning
    /// point on its region's first node, a tenth farther per region), which
    /// sorts it in place of its middle, posed by that node.
    #[test]
    fn a_batch_with_a_sort_point_sorts_by_it_on_its_node() {
        let vertex = |position| RenderModelPreviewVertex {
            position,
            node_indices: [0.0; 4],
            node_weights: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let preview = Arc::new(RenderModelPreview {
            vertices: vec![vertex([0.0, 0.0, 0.0]), vertex([2.0, 4.0, 0.0])],
            indices: vec![0, 1],
            batches: vec![RenderModelPreviewBatch {
                index_count: 2,
                sort_position: Some(crate::app::model_preview::data::BatchSortPosition {
                    point: [5.0, 0.0, 1.0],
                    node: 1,
                    farther: 0.2,
                }),
                ..Default::default()
            }],
            ..Default::default()
        });
        let batch = Gen3BatchRef::new(&preview, 0).expect("one batch");
        let mut centroids = BatchCentroids::default();
        let rest = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let moved = [[1.0, 0.0, 0.0, 10.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let bones: Vec<[f32; 4]> = rest.into_iter().chain(moved).collect();
        assert_eq!(
            centroids.sort_point(&preview, &batch, Some(&bones)),
            ([15.0, 0.0, 1.0], 0.2),
            "node 1 carries the point, though node 0 carries every vertex"
        );
        assert_eq!(centroids.sort_point(&preview, &batch, None), ([5.0, 0.0, 1.0], 0.2));
    }
}
