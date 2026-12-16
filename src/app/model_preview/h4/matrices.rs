//! The matrices Halo 4's passes read by name, and its hologram light rig's.

use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::hlsl_constant_mapping_gen3::camera_to_world;

/// The matrix a Halo 4 hologram's light rig turns by: the skinning matrix of
/// the object's node 1 (`min(1, count - 1)`, `handle_object_part`), which is
/// `world × inverse_bind` and so none at all in the bind pose. With the light
/// following the camera the rig also turns about the vertical by the eye's
/// heading, so the key light keeps the side it was authored on toward the
/// viewer; this is the preview's own.
pub(in crate::app::model_preview) fn h4_hologram_node(frame: &ModelGpuFrame) -> [[f32; 4]; 3] {
    let node = 1.min(frame.preview.nodes.len().saturating_sub(1));
    let mut rows = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    if let Some(posed) = frame
        .bones
        .as_ref()
        .and_then(|bones| bones.get(node * 3..node * 3 + 3))
    {
        rows.copy_from_slice(posed);
    }
    if !frame.light_follows_camera {
        return rows;
    }
    let camera = camera_to_world(frame);
    let heading = camera[6].atan2(camera[2]);
    let (sin, cos) = heading.sin_cos();
    let turn = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
    std::array::from_fn(|row| {
        let mut turned: [f32; 4] =
            std::array::from_fn(|column| (0..3).map(|k| turn[row][k] * rows[k][column]).sum());
        turned[3] = rows[row][3];
        turned
    })
}
