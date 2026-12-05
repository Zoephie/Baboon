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

/// [`posed_on`] for an effect part: its place follows the node's pose, and
/// so does its direction unless the effect is `use parent position but world
/// orientation`, whose `effect_get_node_matrix` (Reach 0x82eb7100, Ares
/// `effects.cpp` 6588-6612) takes the node's origin alone, never its turn.
pub(in crate::app::model_preview) fn posed_part(
    node: usize,
    position: [f32; 3],
    direction: [f32; 3],
    bones: Option<&[[f32; 4]]>,
    world_oriented: bool,
) -> ([f32; 3], [f32; 3]) {
    let (position, turned) = posed_on(node, position, direction, bones);
    (position, if world_oriented { direction } else { turned })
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
