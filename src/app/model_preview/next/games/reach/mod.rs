//! Reach on the wgpu renderer (R-B, docs/scenario-preview-plan.md Phase 4):
//! its passes translated through the gen3 translator with the wgpu back end
//! ([`shaders`]), its object materials ([`materials`]) and object frame
//! matched against the GL preview ([`object_frame`]), and the level frame's
//! stage table and lightmap rules ([`level_frame`], [`lightmaps`]).

pub mod level_frame;
pub mod lightmaps;
pub mod materials;
pub mod object_frame;
pub mod shaders;
