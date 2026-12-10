//! The free camera. Owned by B-2.

use blam_tags::math::RealPoint3d;

/// A fly-through camera.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FreeCamera {
    pub position: RealPoint3d,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
    pub speed: f32,
}
