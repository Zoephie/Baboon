//! Draw ordering: sort layer, then distance. Owned by B-2.
//!
//! Transparents follow `c_transparency_renderer` (Ares
//! `render/render_transparents.cpp`): `add_element` (MCC `0x1806CCFD0`)
//! keys each element `z_sort = −dot(camera forward, centroid − camera) −
//! offset`, and `transparent_layer_and_z_sort_proc` (MCC `0x1806CE870`)
//! orders by sort layer ascending, then `z_sort` ascending: far first. The
//! engine's qsort is not stable; ties here keep submission order, as Halo 2's
//! comparator does (1-h2-level §2.5). The default method's plane split
//! within a layer (`sort_plane_and_point`, MCC `0x1806CE070`) is not ported.

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::scene::material::SortLayer;
use crate::app::model_preview::next::scene::bounds::{dot, sub};

/// One transparent element's sort key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SortKey {
    pub layer: SortLayer,
    /// `add_element`'s `z_sort`: smaller is farther.
    pub z_sort: f32,
}

impl SortKey {
    /// The key of an element at `centroid` with the render method's sort
    /// `offset`, seen from `view`.
    pub fn new(view: &View, layer: SortLayer, centroid: [f32; 3], offset: f32) -> SortKey {
        SortKey { layer, z_sort: -dot(view.forward, sub(centroid, view.position)) - offset }
    }
}

/// The order to draw `keys` in: layer ascending, then far to near, ties
/// in the order given.
pub fn back_to_front(keys: &[SortKey]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&a, &b| keys[a].layer.cmp(&keys[b].layer).then(keys[a].z_sort.total_cmp(&keys[b].z_sort)));
    order
}

/// The order to draw elements at `depths` (distance ahead of the eye) in:
/// near to far, ties in the order given.
pub fn front_to_back(depths: &[f32]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..depths.len()).collect();
    order.sort_by(|&a, &b| depths[a].total_cmp(&depths[b]));
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;

    #[test]
    fn transparents_sort_by_layer_then_far_to_near() {
        // Looking down +x from the origin.
        let view = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([100, 100]);
        let key = |layer, x: f32, offset| SortKey::new(&view, layer, [x, 3.0, -2.0], offset);
        let keys = [
            key(SortLayer::NORMAL, 10.0, 0.0), // 0
            key(SortLayer::NORMAL, 50.0, 0.0), // 1: farther, first in its layer
            key(SortLayer::PRE, 5.0, 0.0),     // 2: an earlier layer beats distance
            key(SortLayer::POST, 100.0, 0.0),  // 3: a later layer draws last however far
            key(SortLayer::NORMAL, 10.0, 0.0), // 4: ties keep submission order
            key(SortLayer::NORMAL, 10.0, 45.0), // 5: an offset of 45 makes it sort as at 55
        ];
        assert_eq!(keys[0].z_sort, -10.0);
        assert_eq!(back_to_front(&keys), vec![2, 5, 1, 0, 4, 3]);
        // Plain distance, ignoring layers, would have put 3 first: the
        // layer is the first key.
        assert_ne!(back_to_front(&keys)[0], 3);
    }

    #[test]
    fn front_to_back_is_near_first() {
        assert_eq!(front_to_back(&[5.0, 1.0, 3.0, 1.0]), vec![1, 3, 2, 0]);
    }
}
