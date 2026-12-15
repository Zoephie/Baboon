//! Halo 4's lights on objects: the `light`s (`Midnight_Light_Parameters`) and
//! `cheap_light`s an object attaches, each drawn after the static lighting as
//! a screen-space light (`RenderSSLightInternal`, X360 0x83AE2910) through
//! `rasterizer_globals`' explicit shader 187 `gobo_specular` (artistic) or
//! 204 `pointphysicallycorrect`, added into the light.
//!
//! Moved to `blam_sim::objects::object_lights_halo4`.

#[allow(unused_imports)]
pub use blam_sim::objects::object_lights_halo4::*;
#[cfg(test)]
mod own_tests;
