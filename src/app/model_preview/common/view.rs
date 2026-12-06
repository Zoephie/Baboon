//! The view and the pose every game's sprites and attachments are placed by:
//! where the camera is, and where a posed node puts a point.

use super::camera::{ModelGpuCamera, eye_position, unrotate_view_vector};

/// Where the preview's camera sits and faces: what sprites, flares and
/// screen-facing quads are turned toward.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewFrame {
    pub(crate) eye: [f32; 3],
    pub(crate) forward: [f32; 3],
    pub(crate) right: [f32; 3],
    pub(crate) up: [f32; 3],
}

/// A point and direction on `node`, where the pose puts them.
pub(in crate::app::model_preview) fn posed_on(
    node: usize,
    position: [f32; 3],
    direction: [f32; 3],
    bones: Option<&[[f32; 4]]>,
) -> ([f32; 3], [f32; 3]) {
    let Some(rows) = bones.and_then(|bones| bones.get(node * 3..node * 3 + 3)) else {
        return (position, direction);
    };
    let [x, y, z] = position;
    let [i, j, k] = direction;
    let place = |row: &[f32; 4]| row[0] * x + row[1] * y + row[2] * z + row[3];
    let turn = |row: &[f32; 4]| row[0] * i + row[1] * j + row[2] * k;
    (
        [place(&rows[0]), place(&rows[1]), place(&rows[2])],
        [turn(&rows[0]), turn(&rows[1]), turn(&rows[2])],
    )
}

/// How an effect part on a node follows the node's pose.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(in crate::app::model_preview) enum PartFollow {
    /// Placed and turned by the node, as any part is.
    #[default]
    Turned,
    /// `use parent position but world orientation`: `effect_get_node_matrix`
    /// (Reach 0x82eb7100, Ares `effects.cpp` 6588-6612) takes the node's
    /// origin alone, never its turn, so the part's direction keeps still.
    /// With an `anchor` (the node's bind origin, a Reach object's own
    /// markers, [`super::marker::MarkerFrame::unturned`]) the part was laid
    /// out unturned about it, and only the anchor is posed: the rest keeps
    /// its offset. Without one (an attached object's markers, which the rigid
    /// attach maps onto the parent's node) the place is the posed marker's.
    World { anchor: Option<[f32; 3]> },
}

impl PartFollow {
    /// A part of an effect that is, or is not, world-oriented, with no anchor.
    pub(in crate::app::model_preview) fn of(world_oriented: bool) -> Self {
        if world_oriented {
            Self::World { anchor: None }
        } else {
            Self::Turned
        }
    }

    /// Whether the node turns its direction.
    pub(in crate::app::model_preview) fn turns(self) -> bool {
        self == Self::Turned
    }

    /// Where the pose puts `position`, on `node`.
    pub(in crate::app::model_preview) fn place(
        self,
        node: usize,
        position: [f32; 3],
        bones: Option<&[[f32; 4]]>,
    ) -> [f32; 3] {
        match self {
            Self::World {
                anchor: Some(anchor),
            } => {
                let (posed, _) = posed_on(node, anchor, [0.0; 3], bones);
                std::array::from_fn(|axis| posed[axis] + position[axis] - anchor[axis])
            }
            _ => posed_on(node, position, [0.0; 3], bones).0,
        }
    }

    /// Where the pose puts `position` and which way `direction` then faces.
    pub(in crate::app::model_preview) fn pose(
        self,
        node: usize,
        position: [f32; 3],
        direction: [f32; 3],
        bones: Option<&[[f32; 4]]>,
    ) -> ([f32; 3], [f32; 3]) {
        let direction = if self.turns() {
            posed_on(node, position, direction, bones).1
        } else {
            direction
        };
        (self.place(node, position, bones), direction)
    }
}

/// [`PartFollow::pose`] for a part that keeps only whether it is
/// world-oriented.
pub(in crate::app::model_preview) fn posed_part(
    node: usize,
    position: [f32; 3],
    direction: [f32; 3],
    bones: Option<&[[f32; 4]]>,
    world_oriented: bool,
) -> ([f32; 3], [f32; 3]) {
    PartFollow::of(world_oriented).pose(node, position, direction, bones)
}

pub(in crate::app::model_preview) fn camera_view_frame(camera: &ModelGpuCamera) -> ViewFrame {
    let along = |vector| unrotate_view_vector(camera.yaw, camera.pitch, vector);
    ViewFrame {
        eye: eye_position(camera),
        forward: along([0.0, 1.0, 0.0]),
        right: along([1.0, 0.0, 0.0]),
        up: along([0.0, 0.0, 1.0]),
    }
}

#[cfg(test)]
mod tests {
    use super::PartFollow;

    /// Node 0 turned a quarter about up and moved to x 5.
    const TURNED: [[f32; 4]; 3] = [[0.0, -1.0, 0.0, 5.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

    /// WP19-a-S4-03: an anchored world-oriented part moves with its node's
    /// origin and keeps its offset and direction; an unanchored one keeps the
    /// posed place; a turned one turns.
    #[test]
    fn an_anchored_part_keeps_its_offset_from_the_posed_origin() {
        let bones = Some(&TURNED[..]);
        let anchored = PartFollow::World {
            anchor: Some([1.0, 0.0, 0.0]),
        };
        let (place, direction) = anchored.pose(0, [1.0, 2.0, 0.0], [1.0, 0.0, 0.0], bones);
        // The origin goes to (5, 1, 0); the part stays two along y from it.
        assert_eq!(place, [5.0, 3.0, 0.0]);
        assert_eq!(direction, [1.0, 0.0, 0.0]);
        let (place, direction) =
            PartFollow::of(true).pose(0, [1.0, 2.0, 0.0], [1.0, 0.0, 0.0], bones);
        assert_eq!(place, [3.0, 1.0, 0.0]);
        assert_eq!(direction, [1.0, 0.0, 0.0]);
        let (place, direction) =
            PartFollow::of(false).pose(0, [1.0, 2.0, 0.0], [1.0, 0.0, 0.0], bones);
        assert_eq!(place, [3.0, 1.0, 0.0]);
        assert_eq!(direction, [0.0, 1.0, 0.0]);
        // At rest, an anchored part is where it was laid out.
        assert_eq!(anchored.place(0, [1.0, 2.0, 0.0], None), [1.0, 2.0, 0.0]);
    }
}
