//! Halo 2's water grid (package LV-2): the geometry of `water definitions[0]`
//! and the matrix that places it each view, ported from the MCC tool's
//! `render_water.cpp` (`halo2_mcc_tool.exe`, read through the IDA bridge):
//!
//! - **The grid** (`sub_8E23E0`, run when the definition's `section` is
//!   built; the loose kit's sections are all empty, so the game and tool
//!   build them): rows of 29 vertices `(x, y, 0)` in the camera's frame at
//!   unit height. With `fov` (0 → 1), `aspect` (0 → 4/3), `farz` (0 → 256):
//!   step = fov / 25; t = tan(fov·0.5)·aspect; k = t² / ((1 + t²) − t²);
//!   for angles a from −12·step while a < π/2 − step/3, by step: a row at
//!   x = tan a, half-width r = √((x² + 1)·k), y = r − n·r/14 for n in 0..29;
//!   then, when `farz` exceeds the last x, one more row at x = farz. Indices:
//!   per pair of rows and n in 0..28, `(b+n, b+29+n, b+n+1)` and `(b+n+1,
//!   b+29+n, b+29+n+1)`, b the lower row's first vertex.
//! - **The matrix** (`render_water_update_mesh`, MCC `halo2_tag_test`
//!   `0x6B84F0`, tool `0x8E39C0`): d = max(1e-4, |camera z − height|); a
//!   basis from the camera's forward and world up (`sub_8E29E0`: up (0, 0,
//!   1), left = normalize(up × forward), forward = normalize(left × up));
//!   widen = tan(min(view fov·0.5, 0.78068578))·(width/height) against
//!   t' = tan(fov·0.5)·aspect: 1.13·that / t' when larger, else 1; then
//!   world = forward·(1.5·d·x) + left·(1.5·d·widen·y) + up·z + (camera x,
//!   camera y, height − d·`dynamic height bias`).
//!
//! `[inferred]`: the view's fov the matrix reads (`0x1B9C8C0`) is taken as
//! the vertical one, and `sub_91C330` (×1.5 on the screen ratio) as false.

use blam_sim::render::render_water_halo2::Halo2Water;

/// Vertices a grid row holds.
pub const ROW: usize = 29;

/// The grid (module doc): its vertices `(x, y, 0)` and triangle-list
/// indices.
pub fn water_grid(water: &Halo2Water) -> (Vec<[f32; 3]>, Vec<u32>) {
    let fov = if water.fov == 0.0 { 1.0 } else { water.fov };
    let aspect = if water.aspect == 0.0 { 4.0 / 3.0 } else { water.aspect };
    let farz = if water.farz == 0.0 { 256.0 } else { water.farz };
    let step = fov / 25.0;
    let slope = (fov * 0.5).tan() * aspect;
    let squared = slope * slope;
    let s = (squared + 1.0).sqrt();
    let k = squared / (s * s - squared);
    let mut vertices = Vec::new();
    let row = |vertices: &mut Vec<[f32; 3]>, x: f32| {
        let r = ((x * x + 1.0) * k).sqrt();
        for n in 0..ROW {
            vertices.push([x, -((n as f32) * (r / 14.0) - r), 0.0]);
        }
    };
    let end = std::f32::consts::FRAC_PI_2 - step / 3.0;
    let mut angle = -(step * 12.0);
    let mut last = 0.0f32;
    if end > angle {
        loop {
            last = angle.tan();
            row(&mut vertices, last);
            angle += step;
            if end <= angle {
                break;
            }
        }
    }
    if farz > last {
        row(&mut vertices, farz);
    }
    let rows = vertices.len() / ROW;
    let mut indices = Vec::with_capacity(rows.saturating_sub(1) * (ROW - 1) * 6);
    for r in 0..rows.saturating_sub(1) {
        let b = (r * ROW) as u32;
        for n in 0..(ROW - 1) as u32 {
            indices.extend_from_slice(&[b + n, b + 29 + n, b + n + 1, b + n + 1, b + 29 + n, b + 29 + n + 1]);
        }
    }
    (vertices, indices)
}

/// The view a water draw is placed for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterCamera {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    /// Vertical field of view, radians.
    pub fov_y: f32,
    /// Width over height.
    pub aspect: f32,
}

/// The grid's placement for `camera` (module doc), as a scene transform:
/// three scaled axes, then the translation.
pub fn water_transform(water: &Halo2Water, camera: &WaterCamera) -> [f32; 12] {
    let d = (camera.position[2] - water.height).abs().max(1e-4);
    let up = [0.0, 0.0, 1.0f32];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let normalize = |v: [f32; 3]| {
        let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if (length - 0.0).abs() >= 1e-4 { v.map(|c| c / length) } else { v }
    };
    let left = normalize(cross(up, camera.forward));
    let forward = normalize(cross(left, up));
    let fov = if water.fov == 0.0 { 1.0 } else { water.fov };
    let aspect = if water.aspect == 0.0 { 4.0 / 3.0 } else { water.aspect };
    let slope = (fov * 0.5).tan() * aspect;
    let view = (camera.fov_y * 0.5).min(0.780_685_8).tan() * camera.aspect;
    let widen = if view > slope { view * 1.13 / slope } else { 1.0 };
    let (sx, sy) = (1.5 * d, 1.5 * d * widen);
    [
        forward[0] * sx,
        forward[1] * sx,
        forward[2] * sx,
        left[0] * sy,
        left[1] * sy,
        left[2] * sy,
        up[0],
        up[1],
        up[2],
        camera.position[0],
        camera.position[1],
        water.height - d * water.dynamic_height_bias,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit_like() -> Halo2Water {
        Halo2Water { fov: 1.1, aspect: 1.3333, farz: 256.0, height: 2.0, ..Halo2Water::default() }
    }

    /// Rows of 29, the far row at `farz`, 168 indices a row pair (the
    /// engine's `168·rows − 168` bound), every index in range; the rows run
    /// from behind the camera out; each row's y spans ±r symmetrically. The
    /// control: a definition with a smaller fov has more rows (a finer step).
    #[test]
    fn the_grid_follows_the_tool() {
        let (vertices, indices) = water_grid(&kit_like());
        assert_eq!(vertices.len() % ROW, 0);
        let rows = vertices.len() / ROW;
        assert_eq!(indices.len(), 168 * rows - 168);
        assert!(indices.iter().all(|&i| (i as usize) < vertices.len()));
        assert!(vertices[0][0] < 0.0, "the first row starts behind the camera");
        assert_eq!(vertices[vertices.len() - 1][0], 256.0, "the last row at farz");
        let first = &vertices[..ROW];
        assert!((first[0][1] + first[ROW - 1][1]).abs() < 1e-4, "±r");
        assert!(first[0][1] > 0.0 && first[14][1].abs() < 1e-5);
        let (finer, _) = water_grid(&Halo2Water { fov: 0.5, ..kit_like() });
        assert!(finer.len() > vertices.len());
        // The tool's 10,000-index bound holds for the kit's definitions.
        assert!(indices.len() < 10_000);
    }

    /// The matrix: scaled by 1.5·d along forward (horizontal), the grid's
    /// origin under the camera at the water's height; widened only when the
    /// view is wider than the definition (the control: a narrow view keeps
    /// widen 1).
    #[test]
    fn the_matrix_follows_render_water_update_mesh() {
        let water = kit_like();
        let camera = WaterCamera { position: [10.0, 20.0, 7.0], forward: [0.6, 0.0, -0.8], fov_y: 1.0, aspect: 16.0 / 9.0 };
        let t = water_transform(&water, &camera);
        assert!((t[0] - 7.5).abs() < 1e-4 && t[2].abs() < 1e-6, "forward horizontal × 1.5·d (d = 5)");
        assert_eq!(&t[9..], &[10.0, 20.0, 2.0][..]);
        let narrow = water_transform(&water, &WaterCamera { fov_y: 0.3, aspect: 1.0, ..camera });
        assert!((narrow[4] - 7.5).abs() < 1e-4, "widen 1: left × 1.5·d");
        assert!(t[4] > narrow[4], "a wide view widens the grid");
        let biased = water_transform(&Halo2Water { dynamic_height_bias: 0.1, ..water.clone() }, &camera);
        assert!((biased[11] - 1.5).abs() < 1e-5);
    }
}
