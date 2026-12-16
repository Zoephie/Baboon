//! Halo 4's load rules: the engine's (`game_rules::{HALO4_LOAD_RULES,
//! HALO4_SIM_RULES, HALO2AMP_SIM_RULES}`) with the preview's material hooks
//! (a particle's material and a light volume's definition resolve through
//! its effect material caches).

use blam_sim::effects::particles::ParticleRules;
use blam_sim::game::game_rules::{HALO2AMP_SIM_RULES, HALO4_LOAD_RULES, HALO4_SIM_RULES, SimRules};
use crate::app::model_preview::gen3::rules::Gen3Rules;
use crate::app::model_preview::load::GameRules;

/// `sim` with the preview's material hooks.
const fn with_material_hooks(sim: SimRules) -> SimRules {
    SimRules {
        particles: ParticleRules {
            read_material: Some(blam_render::gpu_particle::particle_block_halo4::read_h4_particle_material),
            ..sim.particles
        },
        light_volume_reader: Some(blam_render::gpu_particle::light_volume_gpu_halo4::read_h4_definition),
        ..sim
    }
}

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: HALO4_LOAD_RULES,
    sim: with_material_hooks(HALO4_SIM_RULES),
    gen3: Gen3Rules {
        ..Gen3Rules::DEFAULT
    },
    ..GameRules::DEFAULT
};

/// Halo 2 Anniversary multiplayer's load rules: Halo 4's (its engine), with
/// its own simulation (`HALO2AMP_SIM_RULES`).
pub(in crate::app::model_preview) const H2AMP_RULES: GameRules = GameRules {
    sim: with_material_hooks(HALO2AMP_SIM_RULES),
    ..RULES
};
