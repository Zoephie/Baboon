//! Particles and effects on the wgpu renderer (package FX, stretch 4): the
//! GL preview's particle systems (`model_preview::particles`, read and run by
//! the same code) drawn as drawables and a stage any game frame can add.
//!
//! - [`shader`]: the particle program (`particles/shaders/particle.{vert,frag}`)
//!   in WGSL, its vertex layout and its uniform block.
//! - [`material`]: a particle look's material ([`material::ParticleMaterial`]):
//!   its pass state by blend mode, its maps and its block.
//! - [`systems`]: a placed set of systems ([`systems::ParticleSet`]): the GL
//!   preview's `ParticleField` stepped to one moment, and its quads in the
//!   world.
//! - [`layer`]: sets into a [`Scene`](super::scene::Scene): per system a
//!   placeholder mesh whose material feeds the draw its corners for the
//!   draw's view (the level's scene is immutable), and the stage that draws
//!   them ([`layer::particle_stage`]).
//! - [`scenery`]: effect scenery's attached effects, loaded as the object
//!   preview loads the object.
//! - [`weather`]: Halo 3 and ODST weather effects (started at the camera for
//!   the active clusters' atmosphere settings) and Halo CE's weather
//!   particles.
//! - [`distortion`]: the distortion target, the stage that adds distortion particles into it and the stages that bend the picture by it (W3).
//! - [`flocks`]: B-8's settled boids as creatures to place.
//!
//! A still view holds one moment: every set is stepped once, from a fresh
//! field, to the same time, and the systems' seeds are the effect's own
//! (`fixed random seed`, else the GL preview's play seed of its path), so the
//! same level shows the same particles every load.

pub mod cloth;
pub mod distortion;
pub mod flare_occlusion;
pub mod flare_resolve;
pub mod flocks;
pub mod halo4_material;
pub mod held_bloom;
pub mod layer;
pub mod rain_reach;
pub mod material;
pub mod object_collision;
pub mod scenery;
pub mod shader;
pub mod sorted;
pub mod systems;
pub mod unobstructed;
pub mod weather;

#[cfg(all(test, target_os = "macos"))]
mod gate;

#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
pub use layer::particle_stage;
pub use shader::PARTICLE_ENTRY;
