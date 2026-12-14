//! Halo CE on the wgpu renderer (CE-B, docs/scenario-preview-plan.md Phase
//! 7): its objects drawn through the GL preview's own resolved dx9 passes
//! and vertex stages, matched against the GL preview ([`materials`],
//! [`object_frame`]); its opaque structure's lightmap, diffuse-texture and
//! fog passes from the kit's own `vsh` and `fx` source, its transparent
//! structure through the object passes, and the level frame ([`structure`]);
//! a level's decals ([`decals`]), fog screen ([`fog_screen`]), lens flares
//! ([`flares`]) and their sun glow ([`sun_glow`]), placed objects and skies
//! ([`level_objects`], an animated sky's overlays [`sky_animation`]), object shadows ([`shadows`]) and dynamic lights
//! ([`dynamic_lights`], their specular pass [`specular_lights`]) on
//! structure triangles redrawn for them
//! ([`receivers`]), and per-view fog and sky ([`level_view`]), composed
//! by `level::ce_compose`. [`stages`] makes a pass's two stages agree on
//! one uniform block.

pub mod decals;
pub mod live_decals;
pub mod detail_objects;
pub mod dynamic_lights;
pub mod flares;
pub mod fog_screen;
pub mod level_objects;
pub mod level_view;
pub mod materials;
pub mod object_detail_objects;
pub mod object_flares;
pub mod object_frame;
pub mod object_sprites;
pub mod plain_fallback;
pub mod receivers;
pub mod shadows;
pub mod sky_animation;
pub mod specular_lights;
pub mod sprite_quads;
pub mod stages;
pub mod structure;
pub mod sun_glow;
mod water_shot;
