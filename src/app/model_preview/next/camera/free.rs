//! The free camera: a fly-through for levels, in Halo's axes (z up; yaw 0
//! looks down +x and turns towards +y; pitch up is positive), with a
//! reversed infinite projection, so a level of any size fits its depth
//! range. Owned by B-2.

use blam_tags::math::RealPoint3d;

use super::projection::{DepthConvention, View, look_along, reversed_infinite_projection};
use crate::app::model_preview::next::scene::bounds::{Aabb, cross, normalize};

/// The free camera's near plane, world units (about 3 cm). Depth is
/// `near / distance` in the direct form, which loses nothing far away, so
/// the near plane can be this close.
pub const FREE_CAMERA_NEAR: f32 = 0.01;

/// The free camera's default vertical field of view: 70°, Halo's default.
pub const FREE_CAMERA_FOV_Y: f32 = 70.0 * std::f32::consts::PI / 180.0;

/// Pitch stops short of straight up or down, where yaw would be undefined.
const PITCH_LIMIT: f32 = std::f32::consts::FRAC_PI_2 - 0.001;

/// A fly-through camera.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FreeCamera {
    pub position: RealPoint3d,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    /// World units a second.
    pub speed: f32,
}

/// One frame's movement input, each axis -1 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FlyInput {
    pub forward: f32,
    pub right: f32,
    /// Up along the world's z, not the camera's.
    pub up: f32,
    /// Four times the speed.
    pub fast: bool,
}

impl FreeCamera {
    fn position_array(&self) -> [f32; 3] {
        [self.position.x, self.position.y, self.position.z]
    }

    pub fn forward(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [cy * cp, sy * cp, sp]
    }

    pub fn right(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        [sy, -cy, 0.0]
    }

    pub fn up(&self) -> [f32; 3] {
        cross(self.right(), self.forward())
    }

    /// The camera's view of a `size` pixel frame.
    pub fn view(&self, size: [u32; 2]) -> View {
        let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
        let fov = if self.fov_y > 0.0 { self.fov_y } else { FREE_CAMERA_FOV_Y };
        let position = self.position_array();
        let forward = self.forward();
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(fov, aspect, FREE_CAMERA_NEAR),
            size,
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// Turn by `yaw` and `pitch` radians (left and up positive), pitch held
    /// short of the poles.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Move for `dt` seconds of `input`.
    pub fn fly(&mut self, input: FlyInput, dt: f32) {
        let step = self.speed * dt * if input.fast { 4.0 } else { 1.0 };
        let (f, r) = (self.forward(), self.right());
        let delta: [f32; 3] =
            std::array::from_fn(|i| (f[i] * input.forward + r[i] * input.right) * step + if i == 2 { input.up * step } else { 0.0 });
        self.position.x += delta[0];
        self.position.y += delta[1];
        self.position.z += delta[2];
    }

    /// A camera standing off `bounds` looking at its centre, a little from
    /// above, with a speed that crosses the level in about eight seconds.
    pub fn framing(bounds: &Aabb) -> FreeCamera {
        let center = bounds.center();
        let radius = bounds.radius().max(1.0);
        let yaw = std::f32::consts::FRAC_PI_4;
        let pitch = -0.35f32;
        let mut camera = FreeCamera { position: RealPoint3d::default(), yaw, pitch, fov_y: FREE_CAMERA_FOV_Y, speed: radius / 4.0 };
        let back = normalize(camera.forward()).map(|x| -x * radius * 1.2);
        camera.position = RealPoint3d { x: center[0] + back[0], y: center[1] + back[1], z: center[2] + back[2] };
        camera
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::scene::bounds::plane_distance;

    #[test]
    fn axes_follow_halo() {
        let mut camera = FreeCamera { fov_y: FREE_CAMERA_FOV_Y, speed: 2.0, ..FreeCamera::default() };
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(camera.forward(), [1.0, 0.0, 0.0]));
        assert!(near(camera.right(), [0.0, -1.0, 0.0]), "right of +x is -y in Halo's right-handed axes");
        assert!(near(camera.up(), [0.0, 0.0, 1.0]));
        camera.look(std::f32::consts::FRAC_PI_2, 0.0);
        assert!(near(camera.forward(), [0.0, 1.0, 0.0]), "yaw turns left, towards +y");
        camera.look(0.0, 10.0);
        assert!(camera.pitch < std::f32::consts::FRAC_PI_2, "pitch stops short of the pole");
        camera.look(0.0, -camera.pitch);
        camera.fly(FlyInput { forward: 1.0, up: 1.0, ..FlyInput::default() }, 0.5);
        assert!(near([camera.position.x, camera.position.y, camera.position.z], [0.0, 1.0, 1.0]));
        camera.fly(FlyInput { right: 1.0, fast: true, ..FlyInput::default() }, 0.25);
        assert!(near([camera.position.x, camera.position.y, camera.position.z], [2.0, 1.0, 1.0]));
    }

    #[test]
    fn framing_sees_the_whole_level() {
        let bounds = Aabb { min: [-500.0, -300.0, -50.0], max: [700.0, 400.0, 150.0] };
        let camera = FreeCamera::framing(&bounds);
        let view = camera.view([1280, 720]);
        let planes = view.frustum();
        let center = bounds.center();
        assert!(planes.iter().all(|p| plane_distance(p, center) < 0.0), "the centre is in view");
        // Far corners are kilometres away and still inside depth: there is
        // no far plane, and depth stays above 0.
        let corner = bounds.max;
        let clip = view.clip(corner);
        assert!(clip[3] > 0.0 && clip[2] / clip[3] > 0.0 && clip[2] / clip[3] < 1.0);
    }
}
