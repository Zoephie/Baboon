//! A marker as a rigid frame, and how a point or direction of one object
//! lands on another's marker.

use super::super::{RenderModelPreview, RenderModelPreviewMarker};

/// A marker as a rigid transform: its three axes, then its position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct MarkerFrame {
    pub(in crate::app::model_preview) axes: [[f32; 3]; 3],
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) node: i16,
}

impl MarkerFrame {
    pub(in crate::app::model_preview) const ORIGIN: Self = Self {
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        position: [0.0; 3],
        node: 0,
    };

    /// A quarter turn about up, set off along x, on node 3: a frame the
    /// attaching tests can tell from the origin.
    #[cfg(test)]
    pub(in crate::app::model_preview) const TURNED_FOR_TEST: Self = Self {
        axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        position: [2.0, 0.0, 0.0],
        node: 3,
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
    };
    (place, marker.node_index.max(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::super::super::{RenderModelPreview, RenderModelPreviewMarker};
    use super::{MarkerFrame, attach_point, attach_vector};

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

}
