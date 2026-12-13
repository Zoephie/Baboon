//! Axis-aligned bounds, bounding spheres, culling planes, and the 4x3
//! transforms instances and objects are placed by. Owned by B-2.
//!
//! A transform is 12 floats, column major: the x, y and z axes, then the
//! translation, three floats each. A point `p` lands at
//! `x·p.x + y·p.y + z·p.z + t`.
//!
//! Moved to `blam_sim::math::bounds`.

#[allow(unused_imports)]
pub use blam_sim::math::bounds::*;
