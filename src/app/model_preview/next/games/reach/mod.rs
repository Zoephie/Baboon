//! Reach on the wgpu renderer (R-B, docs/scenario-preview-plan.md Phase 4):
//! its passes translated through the gen3 translator with the wgpu back end
//! ([`shaders`]), its object materials ([`materials`]) and object frame
//! matched against the GL preview ([`object_frame`]; its features in
//! [`object_features`], the shield impact in [`object_shield`], the area
//! screen effects' composite in [`object_screen`]), the level frame's
//! stage table ([`level_frame`]; its lightmap rules are the engine's
//! `blam_sim::render::lighting_interface_reach`), and a
//! level's structure ([`level`]) and placed objects ([`objects`]) for the
//! level view (LV-R, `next/level/reach_compose.rs`), with its object
//! shadows ([`shadows`]), `stli` screen-space lights ([`lights`]), the
//! objects' attached lights ([`attached_lights`]) and lens flares
//! ([`flares`]).

pub mod attached_lights;
pub mod decorators;
pub mod flares;
pub mod gel;
pub mod level;
pub mod level_cheap;
pub mod level_effects;
pub mod imposters;
pub mod instance_order;
pub mod level_frame;
pub mod level_screen;
pub mod level_shield;
pub mod lights;
pub mod materials;
pub mod object_frame;
pub mod object_post;
pub mod object_decorators;
pub mod object_features;
pub mod object_flares;
pub mod object_screen;
pub mod object_screen_shaders;
pub mod object_shield;
pub mod object_sprites;
pub mod objects;
pub mod patchy;
pub mod patchy_fog;
pub mod ripples;
pub mod screen_fog;
pub mod shaders;
pub mod shadows;
pub mod stipple;
pub mod water;
