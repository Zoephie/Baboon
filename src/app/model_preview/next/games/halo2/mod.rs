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
//! - [`decorators`]: the scenario's decorator placements through their
//!   sets' passes and translated classifications (H2-D);
//! - [`water`]: the water grid, its per-view matrix and constants, and its
//!   pass, from `render_water.cpp` (LV-2, H2-D);
//! - [`patchy_fog`]: patchy fog's layer and composite passes through the
//!   kit's fog blobs, fed by the engine's animation (W9);
//! - [`weather`]: the weather particles through the kit's weather blobs,
//!   fed by the engine's still field (W9b);
//! - [`weather_plates`]: the weather's background plates through the kit's
//!   `weather.rain_snow` blob, one full-screen pass a plate (G-H2);
//! - [`lens_flares`]: the sky's lens flares through the kit's flare blob,
//!   fed by the engine's sprites (W9c);
//! - [`dynamic_lights`]: the scenario's and objects' sphere lights on what
//!   they reach, `render_lights`' diffuse layer (W9d);
//! - [`shadows`]: objects' lightmap shadows, each caster's silhouette into
//!   target 10, the blur, and the apply on what lies under it (G-H2b);
//! - [`sun_glow`]: the sun's disk and halo after the bloom (`suns_draw`,
//!   H2-SUN);
//! - [`rest_pose`]: placed objects posed as they rest in a still level, the
//!   engine's rule sampled through the object preview's animation (G-H2c);
//! - [`objects`]: placed objects' markers in their rest pose and the lens
//!   flares they submit (G-H2d);
//! - [`level`]: a level's structure and sky as drawables (LV-2): their
//!   vertices, and one material per resolved level pass with its values
//!   from the level view (`next::level::halo2_compose` builds the scene).

pub mod decals;
pub mod effect_decals;
pub mod decorators;
pub mod dynamic_lights;
pub mod lens_flares;
pub mod level;
pub mod level_frame;
pub mod level_volumes;
pub mod materials;
pub mod object_decorators;
pub mod object_frame;
pub mod object_screen;
pub mod object_sprites;
pub mod objects;
pub mod patchy_fog;
pub mod rest_pose;
pub mod screen;
pub mod shaders;
pub mod shadows;
pub mod sun_glow;
pub mod water;
pub mod weather;
pub mod weather_plates;
