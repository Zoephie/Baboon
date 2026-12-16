//! Kit tests of the gen3 games' engine and renderer halves that read through Baboon's preview (its harness and
//! reader). The code is blam-sim's (`render_methods`, `effects`, `objects::damage_reach`, `game::game_rules_gen3`)
//! and blam-render's (`render_methods::render_method_submit`, `rasterizer::*_gen3`, `render::lighting_interface`).

pub(crate) mod effects;
#[cfg(test)]
mod materials;
#[cfg(test)]
mod shaders;
#[cfg(test)]
mod shield_tests;
