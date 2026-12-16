//! Halo CE's kit tests that read through Baboon's preview (its harness, kits,
//! load and state). Halo CE's renderer is blam-render's (`_halo1` Ares
//! modules: `render::{render_structure_halo1, render_objects_halo1,
//! render_lights_halo1, render_lens_flares_halo1, render_sun_glow_halo1,
//! render_fog_halo1, render_lightmap_shadows_halo1, render_transparents_halo1,
//! views::{render_player_view_halo1, object_view_halo1}}`,
//! `effects::decals_halo1`, `structures::structure_detail_objects_halo1`,
//! `render_methods::render_method_submit_halo1`,
//! `rasterizer::rasterizer_shader_definitions_halo1`, and the dx9 family's
//! `render::render_sprite_dx9`); its engine halves are blam-sim's.

#[cfg(test)]
mod decals;
#[cfg(test)]
mod detail_objects;
#[cfg(test)]
mod dynamic_lights;
#[cfg(test)]
mod level_objects;
#[cfg(test)]
mod materials;
#[cfg(test)]
mod object_detail_objects;
#[cfg(test)]
mod object_frame;
#[cfg(test)]
mod object_sprites;
mod sky_animation;
#[cfg(test)]
mod specular_lights;
#[cfg(test)]
mod structure;
mod water_shot;
