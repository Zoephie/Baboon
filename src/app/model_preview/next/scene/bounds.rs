//! Axis-aligned bounds. Owned by B-2.

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}
