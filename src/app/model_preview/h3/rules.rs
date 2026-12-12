//! Halo 3's and ODST's load rules.

use crate::app::model_preview::gen3::rules::Gen3Rules;
use crate::app::model_preview::gen3::shaders::Gen3Clock;
use crate::app::model_preview::load::GameRules;
use crate::app::model_preview::particles::ParticleRules;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    unit_weapons: true,
    textures: true,
    gen3: Gen3Rules {
        root_flare_on_node_zero: true,
        ..Gen3Rules::DEFAULT
    },
    particles: ParticleRules {
        system_streams: true,
        orphan_flags: true,
        rolls_event_times: true,
        ..ParticleRules::DEFAULT
    },
    // `effect_new_looping`'s `up`/`gravity` vectors, at the object's origin.
    effect_vectors: true,
    effect_vectors_at_origin: true,
    // `event_generate_part` makes no `effect` part.
    effect_parts_play_effects: false,
    ..GameRules::DEFAULT
};

/// ODST's: Halo 3's, but for its clocks, its screen effects' object falloff
/// and its still particles.
pub(in crate::app::model_preview) const ODST_RULES: GameRules = GameRules {
    gen3: Gen3Rules {
        clock: Gen3Clock::ScaledIndexShift,
        screen_clock: Gen3Clock::ScaledIndexScreen,
        screen_object_falloff: true,
        ..RULES.gen3
    },
    particles: ParticleRules {
        only_facing_still_particles_move: true,
        ..RULES.particles
    },
    ..RULES
};
