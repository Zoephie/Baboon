//! Draw ordering: sort layer, then distance. Owned by B-2.
//!
//! Transparents follow `c_transparency_renderer` (Ares
//! `render/render_transparents.cpp`): `add_element` (MCC `0x1806CCFD0`)
//! keys each element `z_sort = −dot(camera forward, centroid − camera) −
//! offset`, and `transparent_layer_and_z_sort_proc` (MCC `0x1806CE870`)
//! orders by sort layer ascending, then `z_sort` ascending: far first. The
//! engine's qsort is not stable; ties here keep submission order, as Halo 2's
//! comparator does (1-h2-level §2.5).
//!
//! Then the default method (`_transparent_sort_method_bsp`) splits each
//! layer by the elements' planes ([`back_to_front_split`]): `sort`
//! (`0x1806CD620`) groups the layer's plane elements before its point
//! elements (`group_plane_and_point_of_sublist`, `0x1806CDEE0`) and
//! `sort_plane_and_point` (`0x1806CE070`) orders them about the most
//! important plane, recursively. Only Halo 3's and ODST's structure parts
//! carry planes here (patchy fog's sheet, which the engine also queues with
//! a plane, sorts as a point); a list with no planes keeps the point order.

use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::camera::projection::mat_row;
use crate::app::model_preview::next::scene::SortPlane;
use blam_sim::math::bounds::Plane;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::length;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::plane_distance;
use blam_sim::math::bounds::sub;
use crate::app::model_preview::next::scene::material::SortLayer;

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

/// `k_transparent_plane_anchor_coords`: where a plane element's nine
/// anchors sit, in radii along the plane's two axes.
const ANCHORS: [[f32; 2]; 9] = [[0.0, 0.0], [-0.5, 0.5], [0.5, 0.5], [-0.5, -0.5], [0.5, -0.5], [-1.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];

/// `k_real_epsilon`.
const REAL_EPSILON: f32 = 0.0001;

/// A plane element as `add_element` keeps it: its plane turned to face the
/// camera, its importance, and its nine anchor points.
#[derive(Debug, Clone, Copy)]
struct PlaneElement {
    plane: Plane,
    importance: f32,
    anchors: [[f32; 3]; 9],
}

impl PlaneElement {
    /// `add_element`'s plane half for an element at `centroid` with
    /// `sort` (world space) seen from `view`; `None` where `use_plane` is
    /// false (a radius of `k_real_epsilon` or less, or a normal shorter than
    /// a half).
    fn new(view: &View, centroid: [f32; 3], sort: &SortPlane) -> Option<PlaneElement> {
        let given = sort.plane;
        let n = [given[0], given[1], given[2]];
        if !(sort.radius > REAL_EPSILON && length(n) > 0.5) {
            return None;
        }
        let plane = if plane_distance(&given, view.position) < 0.0 { given.map(|x| -x) } else { given };
        let area = sort.radius * sort.radius;
        #[allow(clippy::manual_clamp, reason = "max then min sends NaN to the lower bound; clamp would keep it NaN")]
        let angle = (-dot(view.forward, [plane[0], plane[1], plane[2]])).max(0.0).min(1.0);
        let importance = angle * area / length(sub(centroid, view.position));
        // The camera's up and left (the view matrix's second row and its
        // first, right, turned); the anchors are symmetric, so an axis's
        // sign does not move them.
        let up = row3(&view.view, 1);
        let left = row3(&view.view, 0).map(|x| -x);
        let x_axis = if dot(up, n).abs() < 0.9 { cross(up, n) } else { cross(left, n) };
        let y_axis = normalize(cross(n, x_axis));
        let x_axis = normalize(x_axis);
        let anchors = ANCHORS.map(|[u, v]| std::array::from_fn(|k| centroid[k] + x_axis[k] * u * sort.radius + y_axis[k] * v * sort.radius));
        Some(PlaneElement { plane, importance, anchors })
    }
}

fn row3(m: &crate::app::model_preview::next::camera::projection::Mat4, r: usize) -> [f32; 3] {
    let row = mat_row(m, r);
    [row[0], row[1], row[2]]
}

/// `plane_location_testing`: +1 for each of `test`'s anchors on or in
/// front of `reference`'s plane, −1 for each behind.
fn plane_location(test: &PlaneElement, reference: &PlaneElement) -> i32 {
    test.anchors.iter().map(|anchor| if plane_distance(&reference.plane, *anchor) >= 0.0 { 1 } else { -1 }).sum()
}

/// `sort_plane_and_point`'s test of whether `current` lies ahead of (on the
/// camera's side of) `splitter`.
fn plane_ahead(current: &PlaneElement, splitter: &PlaneElement) -> bool {
    const ALL: i32 = ANCHORS.len() as i32;
    let current_to_splitter = plane_location(current, splitter);
    if current_to_splitter == ALL {
        return true;
    }
    if current_to_splitter == -ALL {
        return false;
    }
    let splitter_to_current = plane_location(splitter, current);
    if splitter_to_current == ALL {
        return false;
    }
    if splitter_to_current == -ALL {
        return true;
    }
    let sum = current_to_splitter - splitter_to_current;
    if sum != 0 { sum > 0 } else { current_to_splitter > 0 }
}

/// `sort_plane_and_point` over `order`, whose first `plane_count` entries
/// are plane elements and the rest points: the most important plane splits
/// the rest into what lies behind it (drawn first: planes, then points), it,
/// and what lies ahead (planes, then points), and each side is split again.
fn sort_plane_and_point(order: &mut [usize], plane_count: usize, planes: &[Option<PlaneElement>], centroids: &[[f32; 3]]) {
    if order.len() <= 1 || plane_count == 0 {
        return;
    }
    let element = |index: usize| planes[index].as_ref().expect("the list's first entries are plane elements");
    let mut best = -1000.0;
    let mut split = None;
    for (at, &index) in order[..plane_count].iter().enumerate() {
        if element(index).importance > best {
            best = element(index).importance;
            split = Some(at);
        }
    }
    // The engine asserts a splitter is found (importances are at least 0).
    let Some(split) = split else { return };
    let splitter = order[split];
    let (mut left_planes, mut left_points, mut right_planes, mut right_points) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (at, &index) in order[..plane_count].iter().enumerate() {
        if at == split {
            continue;
        }
        if plane_ahead(element(index), element(splitter)) {
            right_planes.push(index);
        } else {
            left_planes.push(index);
        }
    }
    for &index in &order[plane_count..] {
        if plane_distance(&element(splitter).plane, centroids[index]) >= 0.0 {
            right_points.push(index);
        } else {
            left_points.push(index);
        }
    }
    let (left_plane_count, left_len, right_plane_count) = (left_planes.len(), left_planes.len() + left_points.len(), right_planes.len());
    let written: Vec<usize> = left_planes.into_iter().chain(left_points).chain([splitter]).chain(right_planes).chain(right_points).collect();
    order.copy_from_slice(&written);
    let (left, right) = order.split_at_mut(left_len);
    sort_plane_and_point(left, left_plane_count, planes, centroids);
    sort_plane_and_point(&mut right[1..], right_plane_count, planes, centroids);
}

/// The order to draw `keys` in as the engine's default method does:
/// [`back_to_front`], then each sort layer of two or more elements split by
/// its elements' planes (`planes`: each element's world-space sorting
/// plane, `None` for a point; `centroids`: where each sorts from, which
/// `keys` were made at). With no plane element it is [`back_to_front`]'s
/// order.
pub fn back_to_front_split(view: &View, keys: &[SortKey], centroids: &[[f32; 3]], planes: &[Option<SortPlane>]) -> Vec<usize> {
    let mut order = back_to_front(keys);
    let elements: Vec<Option<PlaneElement>> = planes.iter().zip(centroids).map(|(plane, &centroid)| plane.as_ref().and_then(|plane| PlaneElement::new(view, centroid, plane))).collect();
    if elements.iter().all(Option::is_none) {
        return order;
    }
    let mut start = 0;
    while start < order.len() {
        let layer = keys[order[start]].layer;
        let end = start + order[start..].iter().take_while(|&&i| keys[i].layer == layer).count();
        if end - start >= 2 {
            // `group_plane_and_point_of_sublist`: planes first, then points,
            // each in the order they had.
            let list = &mut order[start..end];
            let grouped: Vec<usize> = list.iter().copied().filter(|&i| elements[i].is_some()).chain(list.iter().copied().filter(|&i| elements[i].is_none())).collect();
            let plane_count = grouped.iter().filter(|&&i| elements[i].is_some()).count();
            list.copy_from_slice(&grouped);
            sort_plane_and_point(list, plane_count, &elements, centroids);
        }
        start = end;
    }
    order
}

/// The order to draw elements at `depths` (distance ahead of the eye) in:
/// near to far, ties in the order given.
#[cfg(test)]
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

    /// `sort_plane_and_point` within a layer: a wall facing the eye at 10
    /// and a point behind it that a sort bias of −5 brings nearer (`z_sort`
    /// −7 against −10). The split draws the point first, as it lies behind
    /// the wall's plane; a later layer stays last. The control: the same
    /// wall with a radius of `k_real_epsilon` is a point (`use_plane`
    /// false), and the distance order stands.
    #[test]
    fn a_plane_orders_its_layer_by_side_not_distance() {
        let view = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([100, 100]);
        let wall = |radius| Some(SortPlane { plane: [-1.0, 0.0, 0.0, -10.0], radius });
        let centroids = [[10.0, 0.0, 0.0], [12.0, 0.0, 0.0], [11.0, 0.0, 0.0]];
        let keys = [
            SortKey::new(&view, SortLayer::NORMAL, centroids[0], 0.0),
            SortKey::new(&view, SortLayer::NORMAL, centroids[1], -5.0),
            SortKey::new(&view, SortLayer::POST, centroids[2], 0.0),
        ];
        assert_eq!(back_to_front(&keys), vec![0, 1, 2]);
        assert_eq!(back_to_front_split(&view, &keys, &centroids, &[wall(2.0), None, None]), vec![1, 0, 2], "the point behind the wall draws first");
        assert_eq!(back_to_front_split(&view, &keys, &centroids, &[wall(REAL_EPSILON), None, None]), vec![0, 1, 2], "the control: no radius, no plane");
        // A wall seen from its back faces the eye all the same: the plane
        // turns, and the point (now on the eye's side) draws after it.
        let behind = [[10.0, 0.0, 0.0], [8.0, 0.0, 0.0], [11.0, 0.0, 0.0]];
        let back = [SortKey::new(&view, SortLayer::NORMAL, behind[0], 0.0), SortKey::new(&view, SortLayer::NORMAL, behind[1], 5.0), keys[2]];
        assert_eq!(back_to_front(&back), vec![1, 0, 2], "by distance (a bias of 5 sorts it at 13) the point draws first");
        let facing_away = Some(SortPlane { plane: [1.0, 0.0, 0.0, 10.0], radius: 2.0 });
        assert_eq!(back_to_front_split(&view, &back, &behind, &[facing_away, None, None]), vec![0, 1, 2]);
    }

    /// Two planes: the more important one (facing the eye, so larger
    /// `angle`) splits; a plane wholly on the eye's side of it (all nine
    /// anchors in front) draws after it whatever their distances.
    #[test]
    fn the_most_important_plane_splits_the_other_planes() {
        let view = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([100, 100]);
        // 0: a wall facing the eye at 10. 1: a floor (z = -1) from 2 to 6
        // ahead, nearer by distance but sorted far by a bias of 20; wholly
        // on the eye's side of the wall.
        let centroids = [[10.0, 0.0, 0.0], [4.0, 0.0, -1.0]];
        let planes = [Some(SortPlane { plane: [-1.0, 0.0, 0.0, -10.0], radius: 2.0 }), Some(SortPlane { plane: [0.0, 0.0, 1.0, -1.0], radius: 2.0 })];
        let keys = [SortKey::new(&view, SortLayer::NORMAL, centroids[0], 0.0), SortKey::new(&view, SortLayer::NORMAL, centroids[1], 20.0)];
        assert_eq!(back_to_front(&keys), vec![1, 0], "the control: the bias puts the floor first");
        assert_eq!(back_to_front_split(&view, &keys, &centroids, &planes), vec![0, 1]);
    }

    #[test]
    fn front_to_back_is_near_first() {
        assert_eq!(front_to_back(&[5.0, 1.0, 3.0, 1.0]), vec![1, 3, 2, 0]);
    }
}
