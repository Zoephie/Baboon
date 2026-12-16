//! A material's decoded textures and detail composition are the engine's
//! (`render_methods::material_resolve::textures`); the passes compiled beside
//! them are the renderer's ([`ResolvedMaterial`]).

#[cfg(test)]
pub(crate) use blam_sim::render_methods::material_resolve::textures::{DetailComposition, DetailFunction};
#[cfg(test)]
pub(crate) use blam_render::render_methods::render_method_submit::ResolvedMaterial;
