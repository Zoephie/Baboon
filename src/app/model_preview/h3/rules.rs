//! Halo 3's and ODST's load rules.

use blam_sim::game::game_rules::SimRules;
use crate::app::model_preview::gen3::rules::Gen3Rules;
use blam_sim::render::parameter_animation_gen3::Gen3Clock;
use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::LoadRules;
use blam_sim::effects::particles::LodScaling;
use blam_sim::effects::particles::ParticleRules;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: LoadRules {
        unit_weapons: true,
        textures: true,
        ..LoadRules::DEFAULT
    },
    sim: SimRules {
        particles: ParticleRules {
            system_streams: true,
            orphan_flags: true,
            rolls_event_times: true,
            // `effect_real_random_range` (MCC halo3.dll 0x18014EAC0) multiplies
            // by the f32 1/65535; every effect seed `cvttss2si`'s into 64 bits
            // (0x180150118 …); ODST's alike (atlas_tag_test 0x140498030).
            effect_draws_by_product: true,
            // `effect_postprocess` → `effect_validate_events` (MCC tool.exe
            // 0x140A82D60): an acceleration or a `jpt!`/`obje`/`char` part sets
            // flag 0x800, the global seed for the effect's timing draws.
            deterministic_parts: true,
            // The same postprocess deletes `disabled for debugging` events,
            // parts and systems (`effect_validate_events` 0x140A82D60).
            scrubs_disabled: true,
            // `effect_postprocess` (MCC halo3_sapien 0x1405BFAF0; ODST's
            // 0x140645E30) works every emitter's bounding radius out again
            // (`calc_bounding_radius`, 0x1406CC880; ODST's 0x1407538A0).
            recomputes_emitter_radius: true,
            // `calc_lod_amount` keeps `LOD in` and divides only the band above
            // it by `x_distance_lod_scale` (halo3.dll 0x180225298, halo3_sapien
            // 0x1406CC9F0).
            lod_scaling: LodScaling::Band,
            ..ParticleRules::DEFAULT
        },
        root_flare_on_node_zero: true,
        // `effect_new_looping`'s `up`/`gravity` vectors, at the object's origin.
        effect_vectors: true,
        effect_vectors_at_origin: true,
        // `event_generate_part` makes no `effect` part.
        effect_parts_play_effects: false,
        ..SimRules::DEFAULT
    },
    ..GameRules::DEFAULT
};

/// ODST's: Halo 3's, but for its clocks, its screen effects' object falloff
/// and its still particles.
pub(in crate::app::model_preview) const ODST_RULES: GameRules = GameRules {
    gen3: Gen3Rules {
        clock: Gen3Clock::ScaledIndexShift,
        screen_clock: Gen3Clock::ScaledIndexScreen,
        ..RULES.gen3
    },
    sim: SimRules {
        particles: ParticleRules {
            only_facing_still_particles_move: true,
            // Not traced in ODST (its Sapien database is unreadable): kept on
            // the distance rule it had, not Halo 3's band.
            lod_scaling: LodScaling::Distance,
            ..RULES.sim.particles
        },
        screen_object_falloff: true,
        ..RULES.sim
    },
    ..RULES
};
