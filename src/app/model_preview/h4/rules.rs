//! Halo 4's load rules.

use blam_sim::game::game_rules::SimRules;
use blam_sim::bitmaps::bitmap_images::ImageTexels;
use crate::app::model_preview::gen3::rules::Gen3Rules;
use crate::app::model_preview::load::GameRules;
use blam_sim::game::game_rules::LoadRules;
use blam_sim::effects::particles::ParticleRules;
use crate::app::model_preview::reach::rules::SIMULATION;

pub(in crate::app::model_preview) const RULES: GameRules = GameRules {
    load: LoadRules {
        unit_weapons: true,
        legacy_weapon_ik: false,
        none_instance_takes_all: true,
        weapon_hand_marker: Some(super::weapons::weapon_specific_marker),
        ik_markers_on_weapons: true,
        textures: true,
        ..LoadRules::DEFAULT
    },
    sim: SimRules {
        // Halo 4's simulation is Reach's, with terms of its own.
        particles: ParticleRules {
            read_material: Some(super::effects::particles::read_h4_particle_material),
            read_emitter_terms: Some(blam_sim::effects::particles::emitter_terms_halo4::read_h4_emitter_terms),
            cheap_turbulence_types: true,
            cheap_type_offset: 128,
            cheap_needs_event_duration: false,
            swarm_avoidance_layer: Some(27),
            ..SIMULATION
        },
        // `effect_new_looping` (X 0x82F08FB0): `up`/`gravity` at the object's origin,
        // looked up before markers (`effect_build_locations` 0x82F0F9D0).
        effect_vectors: true,
        effect_vectors_at_origin: true,
        // Their up set in the world (`build_gravity_effect_vectors`, MCC
        // sapien 0x140645570; `effect_marker_list_get_marker` 0x14064E210).
        effect_vector_up_in_world: true,
        bitmap_texels: Some(ImageTexels::of_halo4),
        luminance_as_red: true,
        // Halo 4's tag_test lays a template under a shader as Reach's tool
        // does (`get_reference_shader`, 0x14087ABE0).
        reference_shaders: true,
        light_volume_reader: Some(super::effects::light_volumes::read_h4_definition),
        ..SimRules::DEFAULT
    },
    gen3: Gen3Rules {
        ..Gen3Rules::DEFAULT
    },
    ..GameRules::DEFAULT
};

/// Halo 2 Anniversary multiplayer's load rules: Halo 4's (its engine), but
/// its effect postprocess bakes an event's duration that can be 0 to a tick,
/// as Halo 3's does (halo2a_tag_test `sub_1403ABE40`, read for the
/// low-severity audit, 41ee870c), where Halo 4's `fix_events` is empty.
pub(in crate::app::model_preview) const H2AMP_RULES: GameRules = GameRules {
    sim: SimRules {
        particles: ParticleRules { bakes_event_durations: true, ..RULES.sim.particles },
        ..RULES.sim
    },
    ..RULES
};
