//! Halo CE on the wgpu renderer (CE-B, docs/scenario-preview-plan.md Phase
//! 7): its objects drawn through the GL preview's own resolved dx9 passes
//! and vertex stages, matched against the GL preview ([`materials`],
//! [`object_frame`]); its opaque structure's lightmap, diffuse-texture and
//! fog passes from the kit's own `vsh` and `fx` source, its transparent
//! structure through the object passes, and the level frame ([`structure`]);
//! a level's decals ([`decals`]), placed objects and skies
//! ([`level_objects`]) and per-view fog and sky ([`level_view`]), composed
//! by `level::ce_compose`. [`stages`] makes a pass's two stages agree on
//! one uniform block.

pub mod decals;
pub mod detail_objects;
pub mod level_objects;
pub mod level_view;
pub mod materials;
pub mod object_frame;
pub mod stages;
pub mod structure;
