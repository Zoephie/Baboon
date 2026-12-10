//! Halo CE on the wgpu renderer (CE-B, docs/scenario-preview-plan.md Phase
//! 7): its objects drawn through the GL preview's own resolved dx9 passes
//! and vertex stages, matched against the GL preview ([`materials`],
//! [`object_frame`]); its opaque structure's lightmap and diffuse-texture
//! passes from the kit's own `vsh` and `fx` source, its transparent
//! structure through the object passes, and the level frame ([`structure`]).
//! [`stages`] makes a pass's two stages agree on one uniform block.

pub mod materials;
pub mod object_frame;
pub mod stages;
pub mod structure;
