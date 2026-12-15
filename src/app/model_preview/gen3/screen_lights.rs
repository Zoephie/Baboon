//! What Reach's and Halo 4's screen-space lights share around each light's
//! own constants: the scene's depth to read, the additive state they draw
//! under, and the scene textures each pass names.

use blam_sim::math::real_math::Rows;
use blam_sim::math::real_math::rows4_inverse;
use blam_sim::math::real_math::rows_product;

type Matrix = Rows<4>;

/// `screen_to_relative_world`: a pixel and its stored depth to the world, less
/// `origin`, as the game's pixel-to-world matrix times a translation. Built
/// from the same projection the albedo pass wrote depth with; rows of the
/// matrix that takes `(x, y, depth, 1)` to homogeneous world.
pub(in crate::app::model_preview) fn screen_to_relative_world(
    view_projection: &[f32; 16],
    viewport: [i32; 2],
    origin: [f32; 3],
) -> Option<Matrix> {
    let clip: Matrix =
        std::array::from_fn(|row| std::array::from_fn(|column| view_projection[column * 4 + row]));
    let [width, height] = viewport.map(|side| side.max(1) as f32);
    let pixel_to_ndc: Matrix = [
        [2.0 / width, 0.0, 0.0, -1.0],
        [0.0, 2.0 / height, 0.0, -1.0],
        [0.0, 0.0, 2.0, -1.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let [x, y, z] = origin;
    let translate: Matrix = [
        [1.0, 0.0, 0.0, -x],
        [0.0, 1.0, 0.0, -y],
        [0.0, 0.0, 1.0, -z],
        [0.0, 0.0, 0.0, 1.0],
    ];
    Some(rows_product(
        translate,
        rows_product(rows4_inverse(&clip)?, pixel_to_ndc),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matrix_times_its_inverse_is_the_identity() {
        let matrix: Matrix = [
            [2.0, 0.0, 1.0, 3.0],
            [0.0, 1.0, 0.0, -2.0],
            [1.0, 0.0, 3.0, 0.5],
            [0.0, 0.25, 0.0, 1.0],
        ];
        let product = rows_product(matrix, rows4_inverse(&matrix).unwrap());
        for (row, values) in product.iter().enumerate() {
            for (column, value) in values.iter().enumerate() {
                let identity = f32::from(u8::from(row == column));
                assert!((value - identity).abs() < 1e-5, "{product:?}");
            }
        }
        assert!(rows4_inverse(&[[0.0; 4]; 4]).is_none());
    }

    #[test]
    fn a_pixel_and_its_depth_land_back_where_the_projection_put_them() {
        // A projection that halves x, keeps y, and puts depth in z with w 1.
        let projection: [f32; 16] = [
            0.5, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let world = [0.8, -0.4, 2.0];
        let ndc = [world[0] * 0.5, world[1], world[2] * 0.1];
        let viewport = [200, 100];
        let pixel = [
            (ndc[0] + 1.0) * 0.5 * 200.0,
            (ndc[1] + 1.0) * 0.5 * 100.0,
            (ndc[2] + 1.0) * 0.5,
        ];
        let origin = [0.25, 0.5, 1.0];
        let rows = screen_to_relative_world(&projection, viewport, origin).unwrap();
        let point = [pixel[0], pixel[1], pixel[2], 1.0];
        let out: [f32; 4] =
            std::array::from_fn(|row| (0..4).map(|at| rows[row][at] * point[at]).sum());
        for axis in 0..3 {
            assert!(
                (out[axis] / out[3] - (world[axis] - origin[axis])).abs() < 1e-4,
                "{out:?}"
            );
        }
    }
}
