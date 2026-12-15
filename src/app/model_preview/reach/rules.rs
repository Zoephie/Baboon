//! Reach's load rules.

use blam_sim::game::game_rules::SimRules;
use crate::app::model_preview::gen3::rules::Gen3Rules;
use blam_sim::render::parameter_animation_gen3::Gen3Clock;
use blam_tags::render_method::dialect::RenderMethodDialect;
use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::LoadRules;
use blam_sim::effects::particles::ParticleRules;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: LoadRules {
        unit_weapons: true,
        none_instance_takes_all: true,
        ik_markers_on_weapons: true,
        textures: true,
        ..LoadRules::DEFAULT
    },
    sim: SimRules {
        particles: REACH_PARTICLES,
        effect_vectors: true,
        // `effect_new_looping` (X 0x82EA77B8) builds them at the object's origin.
        effect_vectors_at_origin: true,
        strip_terms: true,
        screen_effect_terms: true,
        render_method_dialect: RenderMethodDialect::Reach,
        reference_shaders: true,
        light_volume_terms: true,
        ..SimRules::DEFAULT
    },
    gen3: Gen3Rules {
        clock: Gen3Clock::PeriodicIndexShift,
        screen_clock: Gen3Clock::PeriodicIndexShift,
        single_pass_entries: true,
        shadow_generate: true,
        environment_maps: true,
    },
    ..GameRules::DEFAULT
};

/// Reach's particles, whose simulation Halo 4's takes on with terms of its
/// own.
pub(in crate::app::model_preview) const REACH_PARTICLES: ParticleRules = ParticleRules {
    later_render_method: true,
    only_facing_still_particles_move: true,
    system_streams: true,
    rolls_event_times: true,
    // `s_effect_scrubber::build_flags` (the 360's 0x83082A30, from
    // `effect_postprocess`) makes a duration that can be 0 a tick (1/30 s),
    // as Halo 3's postprocess does; `fix_events` (0x830844C8) is empty.
    bakes_event_durations: true,
    // `c_particle_system::create` (the 360's 0x82ECE4D0) sets the
    // die-when-orphaned bit for `particles die when effect ends` or
    // `particles freeze when offscreen`, as Halo 3's does, and
    // `event_create_particle_systems` (0x82EB1AF0) passes the event's flag.
    orphan_flags: true,
    scrubs_disabled: true,
    relocates_unplaced_parts: true,
    deterministic_parts: true,
    deterministic_lights: true,
    effect_draws_by_product: true,
    draws_newest_first: true,
    ..SIMULATION
};

/// What Reach's particles and Halo 4's share.
pub(in crate::app::model_preview) const SIMULATION: ParticleRules = ParticleRules {
    postprocess_seeds: true,
    cheap_shader: true,
    adds_at_illum: true,
    later_look: true,
    card_lerps: true,
    random_volume_velocities: true,
    scales_axes: true,
    // Reach's and Halo 4's collision heap and look-ahead collider (Halo 4's
    // X360 `s_particle_heap::insert` 0x831EBB50, `get_particle_priority`
    // 0x82B2B178, `collide_particle` 0x82B0D148, defaults 0x86DD4140: as
    // Reach's; H4-FX-AUDIT's read).
    collision_budget: true,
    bakes_event_durations: false,
    ..ParticleRules::DEFAULT
};
