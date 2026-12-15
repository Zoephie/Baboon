//! Appending geometry to a preview: where an append's indices count from, and
//! what each append does once the vertices no longer fit a 32-bit index.

use crate::app::model_preview::data::{RenderModelPreview};
use blam_sim::models::models::RenderModelVertex;

/// What an append does when the preview's vertices, with its own, outgrow a
/// `u32` index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum Overflow {
    /// Nothing is appended once the vertex count, or the count with the
    /// append's own, no longer fits a `u32` index. Indices are plain sums from
    /// the base, which cannot pass it.
    RefusesAppend,
    /// As `RefusesAppend`, and each index is also summed checked, so a triangle
    /// with one that would pass `u32::MAX` is left out.
    DropsTriangle,
}

/// The first vertex an append's indices count from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) struct VertexBase {
    first: u32,
}

impl VertexBase {
    /// The base for appending `adding` vertices after `existing`, or `None`
    /// when `rule` refuses the append.
    pub(in crate::app::model_preview) fn of(
        existing: usize,
        adding: usize,
        rule: Overflow,
    ) -> Option<Self> {
        match rule {
            Overflow::RefusesAppend | Overflow::DropsTriangle => {
                let first = u32::try_from(existing).ok()?;
                if adding
                    .checked_add(existing)
                    .is_none_or(|count| count > u32::MAX as usize)
                {
                    return None;
                }
                Some(Self { first })
            }
        }
    }

    /// The append's `index`th vertex: a plain sum, for `RefusesAppend`, whose
    /// base and count fit.
    pub(in crate::app::model_preview) fn offset(self, index: u32) -> u32 {
        self.first + index
    }

    /// The append's `index`th vertex, or `None` past `u32::MAX`, for
    /// `DropsTriangle`.
    pub(in crate::app::model_preview) fn checked_offset(self, index: u32) -> Option<u32> {
        self.first.checked_add(index)
    }
}

/// Append `vertices` to `preview`, growing its bounds over each, and return
/// where their indices count from; `None`, and nothing appended, when `rule`
/// refuses them.
pub(in crate::app::model_preview) fn push_vertices(
    preview: &mut RenderModelPreview,
    vertices: impl ExactSizeIterator<Item = RenderModelVertex>,
    rule: Overflow,
) -> Option<VertexBase> {
    let base = VertexBase::of(preview.vertices.len(), vertices.len(), rule)?;
    preview.vertices.reserve(vertices.len());
    for vertex in vertices {
        expand_preview_bounds_local(&mut preview.bounds_min, &mut preview.bounds_max, vertex.position);
        preview.vertices.push(vertex);
    }
    Some(base)
}

/// A part's indices: `count` of them from `start`, cut at the end of
/// `indices`; none when it starts past the end.
pub(in crate::app::model_preview) fn part_indices(indices: &[u32], start: usize, count: usize) -> &[u32] {
    let end = start.saturating_add(count).min(indices.len());
    indices.get(start..end).unwrap_or_default()
}

/// The whole triangles of `indices` whose corners all name one of
/// `vertex_count` vertices: a triangle naming one the mesh lacks is left
/// out whole, so those after it keep their corners, and a trailing index or
/// two that make no triangle are left out.
pub(in crate::app::model_preview) fn valid_triangles(
    indices: &[u32],
    vertex_count: usize,
) -> impl Iterator<Item = [u32; 3]> + '_ {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(move |corners| corners.iter().all(|&index| (index as usize) < vertex_count))
        .copied()
}

/// A preview with nothing in it yet: bounds every append can only shrink
/// onto what it adds.
pub(in crate::app::model_preview) fn empty_preview() -> RenderModelPreview {
    RenderModelPreview {
        bounds_min: [f32::INFINITY; 3],
        bounds_max: [f32::NEG_INFINITY; 3],
        ..Default::default()
    }
}

/// Bounds no append reached, still infinite, made a point at the origin.
pub(in crate::app::model_preview) fn zero_unreached_bounds(preview: &mut RenderModelPreview) {
    if !preview.bounds_min.iter().all(|bound| bound.is_finite()) {
        preview.bounds_min = [0.0; 3];
        preview.bounds_max = [0.0; 3];
    }
}

pub(in crate::app::model_preview) fn expand_preview_bounds_local(
    min: &mut [f32; 3],
    max: &mut [f32; 3],
    point: [f32; 3],
) {
    for axis in 0..3 {
        min[axis] = min[axis].min(point[axis]);
        max[axis] = max[axis].max(point[axis]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: usize = u32::MAX as usize;

    #[test]
    fn an_append_that_fits_counts_from_the_vertices_before_it() {
        assert_eq!(
            VertexBase::of(5, 1, Overflow::RefusesAppend).map(|base| base.offset(4)),
            Some(9)
        );
    }

    #[test]
    fn a_refused_append_is_one_whose_vertices_no_longer_fit() {
        for rule in [Overflow::RefusesAppend, Overflow::DropsTriangle] {
            assert_eq!(
                VertexBase::of(MOST - 4, 4, rule).map(|base| base.offset(0)),
                Some(u32::MAX - 4),
                "{rule:?}: exactly fits"
            );
            assert_eq!(
                VertexBase::of(MOST - 4, 5, rule),
                None,
                "{rule:?}: one too many"
            );
            assert_eq!(
                VertexBase::of(MOST + 1, 0, rule),
                None,
                "{rule:?}: the base itself too far"
            );
            assert_eq!(
                VertexBase::of(1, usize::MAX, rule),
                None,
                "{rule:?}: the count overflows"
            );
        }
    }

    #[test]
    fn appended_vertices_grow_the_bounds_and_count_from_those_before() {
        let mut preview = empty_preview();
        let at = |position| RenderModelVertex { position, ..Default::default() };
        let first = push_vertices(&mut preview, [at([1.0, 2.0, 3.0])].into_iter(), Overflow::RefusesAppend);
        assert_eq!(first.map(|base| base.offset(0)), Some(0));
        let second = push_vertices(&mut preview, [at([-1.0, 5.0, 0.0])].into_iter(), Overflow::DropsTriangle);
        assert_eq!(second.map(|base| base.offset(0)), Some(1));
        assert_eq!(preview.vertices.len(), 2);
        assert_eq!((preview.bounds_min, preview.bounds_max), ([-1.0, 2.0, 0.0], [1.0, 5.0, 3.0]));
    }

    #[test]
    fn a_part_is_cut_at_the_end_and_keeps_only_whole_valid_triangles() {
        let indices = [0, 1, 2, 0, 9, 1, 2, 1, 0, 1];
        assert_eq!(part_indices(&indices, 3, 100), &indices[3..]);
        assert!(part_indices(&indices, 20, 3).is_empty(), "starts past the end");
        assert_eq!(part_indices(&indices, usize::MAX, 3), &[] as &[u32]);
        let kept: Vec<_> = valid_triangles(&indices, 3).collect();
        assert_eq!(kept, [[0, 1, 2], [2, 1, 0]], "the one naming 9 and the trailing index go");
    }

    #[test]
    fn a_checked_index_past_32_bits_is_none() {
        let base = VertexBase {
            first: u32::MAX - 1,
        };
        assert_eq!(base.checked_offset(1), Some(u32::MAX));
        assert_eq!(base.checked_offset(2), None);
        assert_eq!(base.offset(1), u32::MAX);
    }
}
