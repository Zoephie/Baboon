//! The order blended batches draw in.

use std::sync::{Arc, Weak};

use super::super::super::{ModelGpuFrame, RenderModelPreview, RenderModelPreviewBatch};
use super::super::render::Gen3BatchRef;
use super::camera_view_frame;

/// Each batch's middle in bind space, worked out the first time the batch
/// sorts and kept while its preview lives: the middle never moves, and
/// averaging every vertex of a large glass or decal batch each frame would.
/// Each batch's middle, by batch, once known.
type BatchMiddles = Vec<Option<[f32; 3]>>;

#[derive(Default)]
pub(in crate::app::model_preview) struct BatchCentroids {
    /// By preview, each batch's middle once known. A preview's entry goes once
    /// nothing else holds the preview, so a new one at the same address never
    /// finds the old one's.
    held: Vec<(Weak<RenderModelPreview>, BatchMiddles)>,
}

impl BatchCentroids {
    /// `batch`'s middle, from the cache or worked out now.
    pub(super) fn centroid(&mut self, preview: &Arc<RenderModelPreview>, batch: &Gen3BatchRef) -> [f32; 3] {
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

/// The average of `batch`'s vertex positions, in bind space.
fn batch_centroid(preview: &RenderModelPreview, batch: &RenderModelPreviewBatch) -> [f32; 3] {
    let start = batch.index_start as usize;
    let indices = preview
        .indices
        .get(start..start + batch.index_count as usize)
        .unwrap_or(&[]);
    let places = indices
        .iter()
        .filter_map(|index| preview.vertices.get(*index as usize));
    let (mut sum, mut count) = ([0.0; 3], 0.0);
    for vertex in places {
        sum = std::array::from_fn(|axis| sum[axis] + vertex.position[axis]);
        count += 1.0;
    }
    sum.map(|axis| axis / f32::max(count, 1.0))
}

/// How far along the view a batch's middle lies, as sprites measure theirs.
pub(super) fn batch_distance(
    centroids: &mut BatchCentroids,
    frame: &ModelGpuFrame,
    batch: &Gen3BatchRef,
) -> f32 {
    let middle = centroids.centroid(&frame.preview, batch);
    let view = camera_view_frame(&frame.camera);
    (0..3)
        .map(|axis| (middle[axis] - view.eye[axis]) * view.forward[axis])
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::RenderModelPreviewVertex;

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
        assert_eq!(centroids.centroid(&first, &batch), [1.0, 2.0, 0.0]);
        assert_eq!(centroids.centroid(&first, &batch), [1.0, 2.0, 0.0]);
        drop(batch);
        drop(first);
        // A new preview, perhaps at the old one's address, does not read the
        // old middle.
        let second = preview(10.0);
        let batch = Gen3BatchRef::new(&second, 0).expect("one batch");
        assert_eq!(centroids.centroid(&second, &batch), [11.0, 2.0, 0.0]);
        assert_eq!(centroids.held.len(), 1, "the dropped preview's entry went");
    }
}
