//! Halo 2 on the wgpu renderer: the passes, materials, frames and level
//! drawing are blam-render's (`render::*_halo2`, `render::views::*_halo2`,
//! `render_methods::render_method_submit_halo2`, `decorators::decorators_halo2`,
//! `effects::{decals_halo2, light_volumes_halo2}`), the rules blam-sim's.
//! What stays here: placed objects posed at rest through the object preview's
//! animation sampling ([`rest_pose`]), and the kit and GPU tests that read
//! through Baboon's harness.

pub mod rest_pose;

// Kit and GPU tests through Baboon's harness; the code is blam-sim's and
// blam-render's.
#[cfg(test)]
mod effect_decals;
#[cfg(test)]
mod lens_flares;
#[cfg(test)]
mod level_frame;
#[cfg(test)]
mod level_volumes;
#[cfg(test)]
mod materials;
#[cfg(test)]
mod object_decorators;
#[cfg(test)]
mod objects;
#[cfg(test)]
mod patchy_fog;
#[cfg(test)]
mod water;
#[cfg(test)]
mod weather;
#[cfg(test)]
mod weather_plates;
