//! Halo 2 on the wgpu renderer (H2-B, docs/scenario-preview-plan.md Phase 6):
//!
//! - [`shaders`]: a resolved dx9 pass's GL vertex stage and translated pixel
//!   stage rewritten for the binding convention and linked into one pass;
//! - [`materials`]: one material per pass, binding what the GL preview binds;
//! - [`object_frame`]: the GL preview's dx9 drawing of an object as a frame,
//!   the object built into a scene, and the gate against the GL preview;
//! - [`screen`]: the full-screen passes with no kit source (fog, bloom,
//!   gamma), from H2-X's DXBC translator, re-bound and given the engine's
//!   full-screen vertex side;
//! - [`level_frame`]: `render_scene`'s stage table for a level, the
//!   depth-as-colour target, and the fog, bloom and gamma constants;
//! - [`decals`]: runtime decals through the kit's decal blobs (LV-2);
//! - [`water`]: the water grid and its per-view matrix, from the tool's
//!   `render_water.cpp` (LV-2);
//! - [`level`]: a level's structure and sky as drawables (LV-2): their
//!   vertices, and one material per resolved level pass with its values
//!   from the level view (`next::level::halo2_compose` builds the scene).

pub mod decals;
pub mod level;
pub mod level_frame;
pub mod materials;
pub mod object_frame;
pub mod screen;
pub mod shaders;
pub mod water;
