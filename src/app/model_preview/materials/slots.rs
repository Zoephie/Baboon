//! The texture slots a material binds, and their parameters, are the
//! engine's (`render_methods::material_resolve::slots`).

#[cfg(test)]
pub(crate) use blam_sim::render_methods::material_resolve::slots::{SLOT_PARAMETERS, TextureSlot};

/// Longest edge a preview texture is decoded to: the engine's.
#[cfg(test)]
pub(crate) use blam_sim::render_methods::material_resolve::slots::MAX_TEXTURE_EDGE;
