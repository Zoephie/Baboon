//! The object's bounding sphere: its `bounding radius` about its `bounding
//! offset` from its root node, drawn as three outline circles.

use blam_render::render::render_debug::OverlayLines;
use blam_tags::math::matrix_math::transform_point;

const BOUNDS_COLOR: [u8; 4] = [255, 210, 60, 255];

/// A sphere `radius` world units about `center`, as an object's bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct BoundingSphere {
    pub(in crate::app) center: [f32; 3],
    pub(in crate::app) radius: f32,
}

impl BoundingSphere {
    /// The sphere where the game puts it: its `bounding offset` (`center`)
    /// is taken through the object's root node, as a biped's pelvis or a
    /// vehicle's frame, not from the object's origin at its feet. With no
    /// nodes, the origin.
    pub(in crate::app::model_preview) fn about_root(self, root: Option<&[f32; 12]>) -> Self {
        let Some(root) = root else {
            return self;
        };
        let center = transform_point(root, self.center);
        Self { center, ..self }
    }
}

pub(super) fn lines(sphere: BoundingSphere) -> OverlayLines {
    let mut lines = OverlayLines::default();
    lines.sphere(sphere.center, sphere.radius, BOUNDS_COLOR);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_taken_from_the_root_node() {
        let sphere = BoundingSphere { center: [0.1, 0.0, 0.0], radius: 0.4 };
        let root = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.35];
        assert_eq!(sphere.about_root(None), sphere);
        assert_eq!(sphere.about_root(Some(&root)), BoundingSphere { center: [0.0, 0.1, 0.35], ..sphere });
    }
}
