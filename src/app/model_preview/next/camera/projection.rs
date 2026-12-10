//! The view a frame is drawn from, and the reversed-depth infinite
//! projection that keeps OpenGL's clip orientation. Owned by B-2.

/// A camera's view of a frame. Fields: B-2.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct View {
    pub position: [f32; 3],
    pub view: [[f32; 4]; 4],
    pub projection: [[f32; 4]; 4],
    pub size: [u32; 2],
}

/// A reversed-depth projection with no far plane.
pub fn reversed_infinite_projection(fov_y: f32, aspect: f32, near: f32) -> [[f32; 4]; 4] {
    let _ = (fov_y, aspect, near);
    todo!("B-2")
}
