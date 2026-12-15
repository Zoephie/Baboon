//! The view a frame is drawn from, and the projections the cameras use.
//! Owned by B-2.
//!
//! Matrices are column major, `m[column][row]`, as WGSL and GLSL read a
//! `mat4x4`. Clip space keeps OpenGL's orientation (y up, and every shader
//! of the renderer appends `y = -y` with `FrontFace::Cw`, finding 7). Depth
//! is reversed (near 1, far 0, `GreaterEqual`). Two conventions reach it:
//!
//! - [`DepthConvention::Direct`]: the matrix writes wgpu's `0..w` depth
//!   itself. The level's free camera uses it: [`reversed_infinite_projection`]
//!   gives depth `near / distance` with no cancellation, so far geometry
//!   keeps its precision (the owner's round 2 decision; a GL-form matrix
//!   with the `z = (z + w) / 2` fix-up cancels in `z + w`, which
//!   `tests::the_direct_form_keeps_far_precision_the_gl_form_loses` shows).
//! - [`DepthConvention::GlFixup`]: the matrix writes OpenGL's `-w..w` and
//!   the shader applies the fix-up. The object (orbit) view uses it, built
//!   from the GL preview's own camera so the GL preview stays its pixel
//!   oracle (`View::from_model_camera`).

use crate::app::model_preview::common::camera::{
    ModelGpuCamera, eye_position, rotate_view_vector, unrotate_view_vector,
};
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::Plane;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::dot;
use blam_sim::math::bounds::length;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::sub;

/// A 4x4 matrix, column major: `m[column][row]`.
pub type Mat4 = [[f32; 4]; 4];

pub const MAT4_IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// `a · b`.
pub fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

/// `m · v`.
pub fn mat_vec(m: &Mat4, v: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|r| (0..4).map(|c| m[c][r] * v[c]).sum())
}

/// Row `r` of `m`.
pub fn mat_row(m: &Mat4, r: usize) -> [f32; 4] {
    [m[0][r], m[1][r], m[2][r], m[3][r]]
}

/// How a view's matrix writes depth.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DepthConvention {
    /// wgpu's `0..w`, reversed, written by the matrix.
    #[default]
    Direct,
    /// OpenGL's `-w..w` (reversed: near at `+w`), which the shader maps with
    /// `z = (z + w) / 2`.
    GlFixup,
}

/// A camera's view of a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct View {
    /// The eye, world space.
    pub position: [f32; 3],
    /// World to the camera's space.
    pub view: Mat4,
    /// The camera's space to clip space.
    pub projection: Mat4,
    /// Pixels.
    pub size: [u32; 2],
    /// The unit direction the camera looks, world space.
    pub forward: [f32; 3],
    pub depth: DepthConvention,
}

impl View {
    pub fn view_projection(&self) -> Mat4 {
        mat_mul(&self.projection, &self.view)
    }

    /// `p`'s clip position, before the shader's fix-ups.
    pub fn clip(&self, p: [f32; 3]) -> [f32; 4] {
        mat_vec(&self.view_projection(), [p[0], p[1], p[2], 1.0])
    }

    /// How far `p` lies in front of the eye, along the view direction.
    pub fn depth_of(&self, p: [f32; 3]) -> f32 {
        dot(self.forward, sub(p, self.position))
    }

    /// The view's culling volume: the side planes and the near plane (the
    /// far plane too where the projection has one), facing out, in the
    /// engine's plane form.
    pub fn frustum(&self) -> Vec<Plane> {
        let m = self.view_projection();
        let [r0, r1, r2, r3] = [0, 1, 2, 3].map(|r| mat_row(&m, r));
        let add = |a: [f32; 4], b: [f32; 4], s: f32| -> [f32; 4] { std::array::from_fn(|i| a[i] + s * b[i]) };
        let mut inside = vec![add(r3, r0, 1.0), add(r3, r0, -1.0), add(r3, r1, 1.0), add(r3, r1, -1.0)];
        match self.depth {
            DepthConvention::Direct => inside.extend([r2, add(r3, r2, -1.0)]),
            DepthConvention::GlFixup => inside.extend([add(r3, r2, 1.0), add(r3, r2, -1.0)]),
        }
        inside
            .into_iter()
            .filter_map(|v| {
                let n = length([v[0], v[1], v[2]]);
                (n > 1e-12).then(|| [-v[0] / n, -v[1] / n, -v[2] / n, v[3] / n])
            })
            .collect()
    }

    /// A sphere's projected diameter in pixels, as
    /// `render_projection_sphere_diameter_in_pixels` measures it (Ares
    /// `render/render_cameras.cpp:625`, MCC `0x1806B9ED0`):
    /// `2·r·world_to_screen_size_y / max(|view z|, 0.1)`, with
    /// `world_to_screen_size_y = height / (2·tan(fov_y / 2))`. Read off the
    /// matrix, that is half the height times the clip y row's length, over
    /// clip w (the view depth under a perspective projection).
    pub fn sphere_pixels(&self, sphere: &BoundingSphere) -> f32 {
        let m = self.view_projection();
        let row_y = mat_row(&m, 1);
        let row_w = mat_row(&m, 3);
        let scale = length([row_y[0], row_y[1], row_y[2]]) * self.size[1] as f32 * 0.5;
        let c = sphere.center;
        let w = (row_w[0] * c[0] + row_w[1] * c[1] + row_w[2] * c[2] + row_w[3]).abs().max(0.1);
        2.0 * sphere.radius * scale / w
    }

    /// A view of the GL preview's camera (`ModelGpuCamera`): the matrix the
    /// GL vertex shader's `clip_position` applies, with its depth negated
    /// so the shader's fix-up gives reversed depth. x, y and w are the GL
    /// preview's own, so coverage matches its pixels.
    pub(in crate::app::model_preview) fn from_model_camera(camera: &ModelGpuCamera, size: [u32; 2]) -> View {
        let s = camera.scale;
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .map(|e| rotate_view_vector(camera.yaw, camera.pitch, e).map(|x| x * s));
        let mut view = MAT4_IDENTITY;
        for (c, axis) in axes.iter().enumerate() {
            view[c] = [axis[0], axis[1], axis[2], 0.0];
        }
        let center = camera.center;
        let t: [f32; 3] = std::array::from_fn(|r| -(0..3).map(|c| axes[c][r] * center[c]).sum::<f32>());
        view[3] = [t[0], t[1], t[2], 1.0];
        let (cs, off, persp) = (camera.clip_scale, camera.clip_offset, camera.perspective);
        let (ds, dm) = (camera.depth_scale, camera.depth_map);
        let projection = [
            [cs[0], 0.0, 0.0, 0.0],
            [off[0] * persp, off[1] * persp, -ds * dm[0], persp],
            [0.0, cs[1], 0.0, 0.0],
            [off[0], off[1], -dm[1], 1.0],
        ];
        View {
            position: eye_position(camera),
            view,
            projection,
            size,
            forward: unrotate_view_vector(camera.yaw, camera.pitch, [0.0, 1.0, 0.0]),
            depth: DepthConvention::GlFixup,
        }
    }
}

/// World to OpenGL eye space (x right, y up, looking down -z) for an eye at
/// `position` looking along `forward` with `up` above it.
pub fn look_along(position: [f32; 3], forward: [f32; 3], up: [f32; 3]) -> Mat4 {
    let f = normalize(forward);
    let r = normalize(cross(f, up));
    let u = cross(r, f);
    let rows = [r, u, f.map(|x| -x)];
    let mut m = MAT4_IDENTITY;
    for (row, axis) in rows.iter().enumerate() {
        for c in 0..3 {
            m[c][row] = axis[c];
        }
        m[3][row] = -dot(*axis, position);
    }
    m
}

/// A reversed-depth projection with no far plane, writing wgpu's depth
/// directly ([`DepthConvention::Direct`]): depth is `near / distance`, 1 at
/// the near plane and 0 at infinity. x and y keep OpenGL's orientation.
pub fn reversed_infinite_projection(fov_y: f32, aspect: f32, near: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (fov_y * 0.5).tan();
    [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, 0.0, -1.0], [0.0, 0.0, near, 0.0]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::camera::clip_position;
    use blam_sim::math::bounds::plane_distance;

    fn looking_down_x() -> View {
        let position = [0.0, 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(std::f32::consts::FRAC_PI_2, 2.0, 0.01),
            size: [200, 100],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    #[test]
    fn direct_projection_writes_reversed_depth() {
        let view = looking_down_x();
        let near = view.clip([0.01, 0.0, 0.0]);
        assert!((near[2] / near[3] - 1.0).abs() < 1e-6, "the near plane is depth 1");
        let far = view.clip([1.0e6, 0.0, 0.0]);
        assert!(far[2] / far[3] < 1e-7 && far[2] / far[3] > 0.0, "far is near 0");
        let at10 = view.clip([10.0, 0.0, 0.0]);
        assert!((at10[2] / at10[3] - 0.001).abs() < 1e-9, "depth is near / distance");
        // Up stays up (OpenGL orientation) and Halo's left (+y) is clip -x.
        assert!(view.clip([10.0, 0.0, 1.0])[1] > 0.0);
        assert!(view.clip([10.0, 1.0, 0.0])[0] < 0.0);
        assert_eq!(view.depth_of([10.0, 3.0, 4.0]), 10.0);
    }

    #[test]
    fn the_direct_form_keeps_far_precision_the_gl_form_loses() {
        // Depth as the GPU computes it in f32: the world point times the
        // view-projection's z and w rows (each product and sum rounded),
        // then the GL fix-up `(z + w) / 2` or none, then `z / w`. Near 0.05.
        // The eye sits off the origin, as in a level, so the rows carry
        // large constants. Measured (sweep.py, round 2): with an eye at the
        // origin looking down an axis neither form misorders anything
        // resolvable; with this eye the GL form misorders about 9% of
        // surface pairs up to 1 unit apart at 1,000-1,200 units (none
        // 2 units apart, none at 5,000 or 20,000), and its depth is off by
        // up to 1.5e-3 relative against 2e-7 for the direct form.
        let near = 0.05f64;
        let pos = [1234.5f64, -2345.25, 57.0];
        let fwd = {
            let v = [0.6f64, 0.7, -0.2];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            v.map(|x| x / l)
        };
        let reach = fwd[0] * pos[0] + fwd[1] * pos[1] + fwd[2] * pos[2];
        let row_w = [fwd[0], fwd[1], fwd[2], -reach].map(|x| x as f32);
        let row_gl = [-fwd[0], -fwd[1], -fwd[2], reach + 2.0 * near].map(|x| x as f32);
        let row_direct = [0.0, 0.0, 0.0, near as f32];
        let dot = |row: &[f32; 4], p: [f32; 3]| row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
        let point = |d: f32| std::array::from_fn::<f32, 3, _>(|k| pos[k] as f32 + fwd[k] as f32 * d);
        let gl = |d: f32| {
            let p = point(d);
            let (z, w) = (dot(&row_gl, p), dot(&row_w, p));
            ((z + w) * 0.5) / w
        };
        let direct = |d: f32| {
            let p = point(d);
            dot(&row_direct, p) / dot(&row_w, p)
        };
        let misordered = |depth: &dyn Fn(f32) -> f32, from: f32, separation: f32| {
            (0..1000).filter(|&i| {
                let d = from + 0.2 * i as f32;
                depth(d) <= depth(d + separation)
            })
            .count()
        };
        let (gl_near, direct_near) = (misordered(&gl, 1000.0, 0.5), misordered(&direct, 1000.0, 0.5));
        let (gl_far, direct_far) = (misordered(&gl, 5000.0, 0.5), misordered(&direct, 5000.0, 0.5));
        println!("surfaces 0.5 apart, of 1,000: at 1,000-1,200 GL {gl_near}, direct {direct_near}; at 5,000-5,200 GL {gl_far}, direct {direct_far}");
        assert_eq!(direct_near + direct_far, 0, "the direct form orders surfaces 0.5 apart");
        assert!(gl_near > 20, "the GL form with the fix-up misorders some at 1,000 units ({gl_near} of 1,000)");
    }

    #[test]
    fn frustum_planes_face_out() {
        let view = looking_down_x();
        let planes = view.frustum();
        assert_eq!(planes.len(), 5, "four sides and the near plane; no far plane");
        let inside = |p| planes.iter().all(|plane| plane_distance(plane, p) <= 0.0);
        assert!(inside([10.0, 0.0, 0.0]));
        assert!(inside([1.0e5, 0.0, 0.0]), "nothing is too far");
        assert!(!inside([-10.0, 0.0, 0.0]), "behind");
        assert!(!inside([0.005, 0.0, 0.0]), "nearer than the near plane");
        // 90° vertical: z = 10 at 10 ahead is on the top plane; aspect 2
        // gives a horizontal half-angle of atan(2).
        assert!(inside([10.0, 0.0, 9.9]) && !inside([10.0, 0.0, 10.1]));
        assert!(inside([10.0, -19.9, 0.0]) && !inside([10.0, -20.1, 0.0]));
    }

    #[test]
    fn the_orbit_view_is_the_gl_preview_clip_position() {
        let camera = ModelGpuCamera {
            center: [1.0, -2.0, 0.5],
            scale: 1.7,
            yaw: 0.6,
            pitch: -0.3,
            clip_scale: [0.4, 0.7],
            clip_offset: [0.1, -0.05],
            depth_scale: 0.02,
            depth_map: [0.9, -0.1],
            perspective: 0.08,
        };
        let view = View::from_model_camera(&camera, [640, 480]);
        assert_eq!(view.depth, DepthConvention::GlFixup);
        for p in [[0.0, 0.0, 0.0], [3.0, 1.0, -2.0], [-5.0, 7.0, 4.0]] {
            let gl = clip_position(&camera, p);
            let ours = view.clip(p);
            for (i, (a, b)) in gl.iter().zip(ours).enumerate() {
                let want = if i == 2 { -a } else { *a };
                assert!((want - b).abs() < 1e-4, "component {i} of {p:?}: GL {want}, ours {b}");
            }
        }
        // A view that did not negate depth would disagree in z.
        let p = [3.0, 1.0, -2.0];
        assert!((clip_position(&camera, p)[2] - view.clip(p)[2]).abs() > 1e-3);
    }
}
