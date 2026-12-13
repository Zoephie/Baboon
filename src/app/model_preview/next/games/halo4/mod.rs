//! Halo 4 on the wgpu renderer (H4-B, docs/scenario-preview-plan.md Phase 5):
//! its material shaders' techniques translated with the wgpu back end
//! ([`shaders`]), its materials ([`materials`]) and object frame matched
//! against the GL preview ([`object_frame`]), and the level frame's stage
//! table and what a level draw reads ([`level_frame`]), and a level's
//! placed objects and sky ([`objects`]), its decorators and the single-pass
//! composite ([`decorators`]), its light cones ([`light_cones`]) and the
//! objects' attached lights ([`attached_lights`]).

pub mod attached_lights;
pub mod bloom;
pub mod decals;
pub mod decorators;
pub mod effects;
pub mod exposure;
pub mod flares;
pub mod fog;
pub mod forward_lights;
pub mod h2a_water;
pub mod imposters;
pub mod level_cheap;
pub mod level_frame;
pub mod level_screen;
pub mod level_shield;
pub mod level_strips;
pub mod light_cones;
pub mod light_shadows;
pub mod light_shafts;
pub mod lights;
pub mod materials;
pub mod object_bloom;
pub mod object_camo;
pub mod object_decorators;
pub mod object_effects;
pub mod object_flares;
pub mod object_frame;
pub mod object_holograms;
pub mod object_imposters;
pub mod object_lights;
pub mod object_shadow;
pub mod object_shield;
pub mod object_strips;
pub mod object_tracers;
pub mod objects;
pub mod patchy_fog;
pub mod shaders;
pub mod shadows;
pub mod volume_fog;
pub mod water;

/// Which Halo 4-engine game a kit is, for the readers that need its own
/// definitions: Halo 2 Anniversary multiplayer (`halo2a_tag_test`, a direct
/// descendant of Halo 4's engine, `docs/scenario-preview-research/
/// 3-h2a-delta.md`) or Halo 4 itself. Every Halo 4 path is reached only for
/// these two, so any other kit is Halo 4's.
pub fn engine_game(kit: Option<crate::core::game::GameId>) -> crate::core::game::GameId {
    use crate::core::game::GameId;
    match kit {
        Some(GameId::Halo2Amp) => GameId::Halo2Amp,
        _ => GameId::Halo4,
    }
}

/// Whether `game` draws through the Halo 4 paths: Halo 4 and Halo 2
/// Anniversary multiplayer.
pub fn is_halo4_engine(game: crate::core::game::GameId) -> bool {
    use crate::core::game::GameId;
    matches!(game, GameId::Halo4 | GameId::Halo2Amp)
}
