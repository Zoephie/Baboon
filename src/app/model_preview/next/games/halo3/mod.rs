//! Halo 3 on the wgpu renderer.

#[cfg(test)]
mod atmosphere;
pub mod camera_fx;
#[cfg(test)]
mod chocolate_mountain;
pub mod cubemaps;
pub mod decals;
pub mod decorators;
pub mod device_animation;
#[cfg(test)]
mod effects;
pub mod exposure;
pub mod flares;
pub mod level_frame;
#[cfg(test)]
mod level_screen;
pub mod level_volumes;
#[cfg(test)]
mod lightmaps;
pub mod lights;
pub mod materials;
pub mod object_decorators;
pub mod object_distortion;
pub mod object_features;
pub mod object_flares;
pub mod object_frame;
pub mod object_picture;
pub mod object_screen;
pub mod object_screen_shaders;
pub mod object_strips;
pub mod object_volumes;
pub mod objects;
pub mod ripples;
pub mod self_shadow;
pub mod shaders;
pub mod shadows;
pub mod sky;
pub mod transparents;
pub mod water;
