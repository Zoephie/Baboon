//! Halo 2's load rules.

use blam_sim::game::game_rules::SimRules;
use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::LoadRules;
use blam_sim::effects::particles::OwnParticleSystem;
use blam_sim::effects::particles::ParticleRules;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: LoadRules {
        unit_weapons: true,
        textures: true,
        ..LoadRules::DEFAULT
    },
    sim: SimRules {
        particles: ParticleRules {
            own_system: Some(OwnParticleSystem {
                read: blam_sim::effects::particles_halo2::read_h2_system_parts,
                baked_lod: blam_sim::effects::particles_halo2::h2_baked_lod_of,
            }),
            // H2-FX-AUDIT: an event's delay is rolled as it starts (`sub_7D1C00`,
            // MCC halo2_mcc_tool, when its bounds differ) and its duration as it
            // enters it (`sub_7D28C0`), and `skip fraction` passes an event over
            // while it exceeds a draw (`sub_7CF840`), each pass. Halo 2 draws
            // them from the game's shared random streams (`sub_7CFAE0`: the
            // global one under the effect's flag 4, else the local one), which a
            // still cannot know, so the effect's own stream stands in
            // (`effects::rolls`): the same draws in the same order, not the
            // game's values.
            rolls_event_times: true,
            ..ParticleRules::DEFAULT
        },
        ..SimRules::DEFAULT
    },
    ..GameRules::DEFAULT
};
