//! Tests of `crate::app::model_preview::particles::emitter` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use crate::app::model_preview::common::fields::{elements, has_flag, has_flag_labelled};
#[allow(unused_imports)]
use crate::app::model_preview::common::image::Image;
#[allow(unused_imports)]
use crate::app::model_preview::common::named_function::tag_function_at;
#[allow(unused_imports)]
use crate::app::model_preview::common::view::ViewFrame;
#[allow(unused_imports)]
use crate::app::model_preview::effects::EffectOnsets;
#[allow(unused_imports)]
use crate::app::model_preview::effects::{
    EffectTimes, OpenEffect, for_each_attached_effect, part_runs_by,
};
#[allow(unused_imports)]
use crate::app::model_preview::functions::FunctionValues;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::effects::strips::{Gen3StripAt, read_carried_strips};
#[allow(unused_imports)]
use crate::app::model_preview::gen3::materials::Gen3Bitmap;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::exposure::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::exposure::{probe_of_lighting, stops_alt_exposure, stops_exposure};
#[allow(unused_imports)]
use crate::app::model_preview::gen3::shaders::Gen3Blend;
#[allow(unused_imports)]
use crate::app::model_preview::materials::TextureImage;
#[allow(unused_imports)]
use crate::app::model_preview::common::attached::attached;
#[allow(unused_imports)]
use crate::app::model_preview::common::image::Sampler;
#[allow(unused_imports)]
use crate::app::model_preview::common::marker::MarkerFrame;
#[allow(unused_imports)]
use crate::app::model_preview::common::math::{clamped_unit, cross, dot, minus};
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;
#[allow(unused_imports)]
use crate::app::model_preview::particles::rules::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::property::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::seeds::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::shader::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::look::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::emitter::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::movement::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::system::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::sim::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::vertices::*;
#[allow(unused_imports)]
use crate::app::model_preview::particles::live::*;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use crate::app::model_preview::particles::look::{ParticleLook, unallocated_properties, used_states_of};
#[allow(unused_imports)]
use crate::app::model_preview::particles::movement::{
    ParticleCollider, ParticleFlock, ParticlePhysics, ParticleTurbulence, read_collider,
    read_flock, read_turbulence,
};
#[allow(unused_imports)]
use crate::app::model_preview::particles::property::{ParticleProperty, ParticleState};
#[allow(unused_imports)]
use crate::app::model_preview::particles::rules::{
    ParticleController, ParticleUpdate, flagged_controllers, movement_parameter,
    particle_update,
};
#[allow(unused_imports)]
use crate::app::model_preview::particles::seeds::{ALLOCATED_STATES, SeedAllocator};
#[allow(unused_imports)]
use crate::app::model_preview::particles::sim::later_axis_scale;
#[allow(unused_imports)]
use crate::app::model_preview::common::random::Random;
#[allow(unused_imports)]
use blam_tags::TagStruct;

#[allow(unused_imports)]
use crate::app::model_preview::particles::emitter::*;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
use crate::app::model_preview::particles::system::read_system_parts;
use crate::core::game::GameId;

/// H3-FXCULL, with `BLAM_TEST_H3EK`: riverworld's man cannon (the
/// user's light shafts over the drain) stores no bounding radius (an
/// older layout: `runtime m_bounding_radius` 0, no estimate or override
/// named), and MCC Sapien's `effect_postprocess` works each emitter's out
/// at load (`calc_bounding_radius`, halo3_sapien 0x1406CC880), from the
/// tag's functions: system 0 (`antigrav_light`) 0.4 + 0.5 · √2/2 · 1 +
/// 4 · 0.3; system 1 (`wispy_smoke`, its scale a one-segment type-8
/// curve that `tag_function_is_constant`, tool 0x1407F4EF0 / 0x1407F5670,
/// finds not flat, so its get_max is 2) 0.35 + 0.35 · √2/2 · 2 + 4 ·
/// 0.65; system 2 (`spark_ember`, a self-acceleration of 1) 0.4 +
/// 0.0075 · √2/2 + 0.5² · 1 + 5 · 0.5; system 3 0.35 + 0.3 · √2/2 + 4 ·
/// 0.5. Control: the stored estimate, which `c_particle_emitter::submit`
/// was given before, reads 0 for every emitter (the marker's point).
#[test]
fn kit_halo3_man_cannon_emitters_take_the_postprocess_bounding_radius() {
    let Some(h3) = kit_root(GameId::Halo3) else { return };
    let source = kit_source_at(&h3, GameId::Halo3);
    let path = "levels\\multi\\riverworld\\fx\\man_cannon\\man_cannon";
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let reader = TagReader::new(&source);
    let event = elements(effect.root(), "events").into_iter().next().expect("the man cannon's event");
    let systems = elements(event, "particle systems");
    assert_eq!(systems.len(), 4, "antigrav_light, wispy_smoke, spark_ember, distortion_shimmer");
    let quad = std::f32::consts::FRAC_1_SQRT_2;
    let expected = [0.4 + 0.5 * quad + 4.0 * 0.3, 0.35 + 0.35 * quad * 2.0 + 4.0 * 0.65, 0.4 + 0.0075 * quad + 0.25 + 5.0 * 0.5, 0.35 + 0.3 * quad + 4.0 * 0.5];
    for (index, (system, expected)) in systems.iter().zip(expected).enumerate() {
        let parts = read_system_parts(&reader, *system, 1.0).expect("the system reads");
        let radius = parts.emitters[0].bounding_radius;
        let stored = elements(*system, "emitters").first().map(|emitter| emitter_bounding_radius(*emitter));
        println!("system {index}: bounding radius {radius}, stored estimate {stored:?}");
        assert_eq!(stored, Some(0.0), "control: system {index}'s tag stores no radius");
        assert!((radius - expected).abs() < 1e-4, "system {index}: {radius} against {expected}");
    }
}

/// A particle model's radius is its `compression info[0]` position
/// bounds' largest magnitude, read from the tag's floats (0x1405C2760:
/// shield_sphere's bounds are ±0.77688..0.77714, the largest |z min|
/// 0.77713674); a quad's (the man cannon's `antigrav_light`, no model)
/// √2/2.
#[test]
fn kit_halo3_particle_model_radius_is_its_largest_position_bound() {
    let Some(h3) = kit_root(GameId::Halo3) else { return };
    let source = kit_source_at(&h3, GameId::Halo3);
    let reader = TagReader::new(&source);
    let model = h3_particle_radius(&reader, "fx\\particles\\models\\mesh_fx\\shield_sphere");
    assert!((model - 0.777_136_74).abs() < 1e-6, "shield_sphere: {model}");
    let quad = h3_particle_radius(&reader, "fx\\particles\\energy\\antigrav_light");
    assert_eq!(quad, std::f32::consts::FRAC_1_SQRT_2, "control: a quad");
}
