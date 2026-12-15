//! Reach's lights on objects: the `light`s and `cheap_light`s an object
//! attaches. A light's `light method` decides how it draws: screen space, a
//! pass of its own over the lit frame (`c_lights_view::render`), or inline, the
//! `simple_lights` the static pass reads. Cheap lights draw in screen space.
//!
//! Moved to `blam_sim::objects::object_lights_reach`.

#[allow(unused_imports)]
pub use blam_sim::objects::object_lights_reach::*;
#[cfg(test)]
mod own_tests;
