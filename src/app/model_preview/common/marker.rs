//! A marker as a rigid frame, and how a point or direction of one object
//! lands on another's marker.

use crate::app::model_preview::data::{
    RenderModelPreview, RenderModelPreviewMarker, RenderModelPreviewNode,
};

/// A marker as a rigid transform: its three axes, then its position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct MarkerFrame {
    pub(in crate::app::model_preview) axes: [[f32; 3]; 3],
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) node: i16,
    /// The marker as its node holds it, where that is known: a Reach object's
    /// own markers ([`own_marker_frame_on`]). None on an attached object,
    /// whose markers the rigid attach maps onto the parent's node.
    pub(in crate::app::model_preview) bind: Option<NodeBind>,
}

/// A marker as its node holds it, at the bind pose: the node's origin in the
/// object's space, and the marker's place and axes in the node's own frame.
/// What a `use parent position but world orientation` part is placed by:
/// Reach's `effect_get_node_matrix` (the 360's 0x82eb7100) takes the node's
/// world position alone, no turn and scale 1, and `effect_get_part_to_world`
/// (0x82ea9258) lays the location's node-local frame on that.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct NodeBind {
    pub(in crate::app::model_preview) origin: [f32; 3],
    pub(in crate::app::model_preview) local_position: [f32; 3],
    pub(in crate::app::model_preview) local_axes: [[f32; 3]; 3],
}

impl NodeBind {
    /// The marker at `position` with `axes` (object space) on a node whose
    /// bind pose `inverse_bind` takes object space into: the node's origin
    /// is what it takes to zero.
    fn of(inverse_bind: &[[f32; 4]; 3], position: [f32; 3], axes: [[f32; 3]; 3]) -> Self {
        let turn = |vector: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|row| (0..3).map(|at| inverse_bind[row][at] * vector[at]).sum())
        };
        let turned = turn(position);
        // The rows are a rotation's, so its inverse is its transpose.
        let origin = std::array::from_fn(|axis| {
            -(0..3).map(|row| inverse_bind[row][axis] * inverse_bind[row][3]).sum::<f32>()
        });
        Self {
            origin,
            local_position: std::array::from_fn(|row| turned[row] + inverse_bind[row][3]),
            local_axes: axes.map(turn),
        }
    }
}

impl MarkerFrame {
    pub(in crate::app::model_preview) const ORIGIN: Self = Self {
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        position: [0.0; 3],
        node: 0,
        bind: None,
    };

    /// The frame a `use parent position but world orientation` part is laid
    /// out in, and the point that follows the node: the marker's node-local
    /// place and axes set on the node's bind origin, unturned, with that
    /// origin. Posed, the anchor goes where the node does and the rest keeps
    /// its offset from it ([`super::view::PartFollow`]). None without a bind.
    pub(in crate::app::model_preview) fn unturned(&self) -> Option<(Self, [f32; 3])> {
        let bind = self.bind?;
        let frame = Self {
            axes: bind.local_axes,
            position: std::array::from_fn(|axis| bind.origin[axis] + bind.local_position[axis]),
            node: self.node,
            bind: None,
        };
        Some((frame, bind.origin))
    }

    /// A quarter turn about up, set off along x, on node 3: a frame the
    /// attaching tests can tell from the origin.
    #[cfg(test)]
    pub(in crate::app::model_preview) const TURNED_FOR_TEST: Self = Self {
        axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        position: [2.0, 0.0, 0.0],
        node: 3,
        bind: None,
    };

    /// `object_get_marker_by_name`: no name, or none found, is the origin.
    pub(in crate::app::model_preview) fn find(preview: &RenderModelPreview, name: &str) -> Self {
        preview
            .markers
            .iter()
            .find(|marker| !name.is_empty() && marker.name.eq_ignore_ascii_case(name))
            .map_or(Self::ORIGIN, |marker| Self {
                axes: marker.axes,
                position: marker.position,
                node: marker.node_index.max(0),
                bind: None,
            })
    }

    /// A direction in this frame's axes, in the space the frame sits in.
    fn rotate(&self, value: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|axis| {
            (0..3)
                .map(|index| self.axes[index][axis] * value[index])
                .sum()
        })
    }

    /// `rotate`'s inverse: axes are unit and square to each other.
    fn unrotate(&self, value: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|index| {
            (0..3)
                .map(|axis| self.axes[index][axis] * value[axis])
                .sum()
        })
    }
}

/// The markers of `markers` called `name`, letter case aside. An empty name
/// matches a marker of no name, as the attachment, antenna, cloth and strip
/// readers have always matched; [`MarkerFrame::find`] and the readers that
/// take no name as the origin skip an empty name themselves.
pub(in crate::app::model_preview) fn markers_named<'a>(
    markers: &'a [RenderModelPreviewMarker],
    name: &'a str,
) -> impl Iterator<Item = &'a RenderModelPreviewMarker> {
    markers
        .iter()
        .filter(move |marker| marker.name.eq_ignore_ascii_case(name))
}

/// Where a point of the child goes when its `child` marker meets `parent`.
pub(in crate::app::model_preview) fn attach_point(
    parent: &MarkerFrame,
    child: &MarkerFrame,
    point: [f32; 3],
) -> [f32; 3] {
    let local = child.unrotate(std::array::from_fn(|axis| {
        point[axis] - child.position[axis]
    }));
    let turned = parent.rotate(local);
    std::array::from_fn(|axis| turned[axis] + parent.position[axis])
}

pub(in crate::app::model_preview) fn attach_vector(
    parent: &MarkerFrame,
    child: &MarkerFrame,
    vector: [f32; 3],
) -> [f32; 3] {
    parent.rotate(child.unrotate(vector))
}

/// Where a marker of the opened object puts what is attached to it.
pub(in crate::app::model_preview) fn own_marker_frame(
    marker: &RenderModelPreviewMarker,
) -> (MarkerFrame, usize) {
    let place = MarkerFrame {
        axes: marker.axes,
        position: marker.position,
        node: marker.node_index,
        bind: None,
    };
    (place, marker.node_index.max(0) as usize)
}

/// [`own_marker_frame`], with the marker as its node of `nodes` holds it
/// ([`NodeBind`]): Reach's own markers, which a world-oriented effect part
/// is placed by. A marker on no node, or on one `nodes` lacks, has none.
pub(in crate::app::model_preview) fn own_marker_frame_on(
    marker: &RenderModelPreviewMarker,
    nodes: &[RenderModelPreviewNode],
) -> (MarkerFrame, usize) {
    let (mut place, node) = own_marker_frame(marker);
    place.bind = usize::try_from(marker.node_index)
        .ok()
        .and_then(|index| nodes.get(index))
        .map(|bound| NodeBind::of(&bound.inverse_bind, marker.position, marker.axes));
    (place, node)
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewMarker};
    use super::{MarkerFrame, attach_point, attach_vector, own_marker_frame_on};

    #[test]
    fn a_grip_lands_on_the_hand_with_its_axes() {
        let child = MarkerFrame {
            position: [0.0, 0.0, 1.0],
            ..MarkerFrame::ORIGIN
        };
        assert_eq!(
            attach_point(&MarkerFrame::TURNED_FOR_TEST, &child, [0.0, 0.0, 1.0]),
            [2.0, 0.0, 0.0]
        );
        assert_eq!(
            attach_point(&MarkerFrame::TURNED_FOR_TEST, &child, [1.0, 0.0, 1.0]),
            [2.0, 1.0, 0.0]
        );
        assert_eq!(
            attach_vector(&MarkerFrame::TURNED_FOR_TEST, &child, [1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0]
        );
    }

    #[test]
    fn no_marker_name_is_the_origin() {
        let mut preview = RenderModelPreview::default();
        preview.markers.push(RenderModelPreviewMarker {
            name: "Gun".to_owned(),
            node_index: 2,
            position: [1.0, 2.0, 3.0],
            scale: 1.0,
            axes: MarkerFrame::ORIGIN.axes,
            only_under: None,
        });
        assert_eq!(MarkerFrame::find(&preview, ""), MarkerFrame::ORIGIN);
        assert_eq!(MarkerFrame::find(&preview, "missing"), MarkerFrame::ORIGIN);
        assert_eq!(MarkerFrame::find(&preview, "gun").node, 2);
    }

    /// WP19-a-S4-03: a marker on a node turned a quarter about up, at x 1,
    /// two along the node's own y: unturned, it is two along the object's y
    /// from the node's origin, with the node-local axes, and the origin is
    /// what follows the node.
    #[test]
    fn an_own_marker_is_unturned_about_its_node_origin() {
        let node = crate::app::model_preview::data::RenderModelPreviewNode {
            inverse_bind: [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0]],
            ..Default::default()
        };
        let marker = RenderModelPreviewMarker {
            name: "fx".to_owned(),
            node_index: 0,
            position: [-1.0, 0.0, 0.0],
            scale: 1.0,
            axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            only_under: None,
        };
        let (place, _) = own_marker_frame_on(&marker, std::slice::from_ref(&node));
        let (unturned, anchor) = place.unturned().expect("a node holds it");
        assert_eq!(anchor, [1.0, 0.0, 0.0]);
        assert_eq!(unturned.position, [1.0, 2.0, 0.0]);
        assert_eq!(unturned.axes, MarkerFrame::ORIGIN.axes);
        // On no node, or past the nodes there are, none.
        let loose = RenderModelPreviewMarker { node_index: -1, ..marker.clone() };
        assert!(own_marker_frame_on(&loose, &[node]).0.unturned().is_none());
        assert!(own_marker_frame_on(&marker, &[]).0.unturned().is_none());
    }

}
