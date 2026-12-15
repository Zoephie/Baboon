//! Tests of `crate::app::model_preview::particles::system` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::elements;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_fields::has_flag_labelled;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Image;
#[allow(unused_imports)]
use blam_sim::math::function_definitions::tag_function_at;
#[allow(unused_imports)]
use crate::app::model_preview::common::view::ViewFrame;
#[allow(unused_imports)]
use blam_sim::effects::effects::EffectOnsets;
#[allow(unused_imports)]
use blam_sim::effects::effects::EffectTimes;
#[allow(unused_imports)]
use blam_sim::effects::effects::OpenEffect;
#[allow(unused_imports)]
use blam_sim::effects::effects::for_each_attached_effect;
#[allow(unused_imports)]
use blam_sim::effects::effects::part_runs_by;
#[allow(unused_imports)]
use crate::app::model_preview::functions::FunctionValues;
#[allow(unused_imports)]
use blam_sim::effects::strips::Gen3StripAt;
#[allow(unused_imports)]
use blam_sim::effects::strips::read_carried_strips;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::materials::Gen3Bitmap;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::H3_RENDER_EXPOSURE as FIXED_EXPOSURE;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::probe_of_lighting;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::stops_alt_exposure;
#[allow(unused_imports)]
use blam_sim::render::render_exposure::stops_exposure;
#[allow(unused_imports)]
use crate::app::model_preview::gen3::shaders::Gen3Blend;
#[allow(unused_imports)]
use crate::app::model_preview::materials::TextureImage;
#[allow(unused_imports)]
use blam_sim::objects::object_attachments::attached;
#[allow(unused_imports)]
use blam_sim::bitmaps::bitmap_images::Sampler;
#[allow(unused_imports)]
use blam_sim::objects::object_markers::MarkerFrame;
#[allow(unused_imports)]
use blam_sim::math::real_math::clamped_unit;
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::dot;
#[allow(unused_imports)]
use blam_sim::math::real_math::minus;
#[allow(unused_imports)]
use crate::core::shader_translate::SamplerKind;
#[allow(unused_imports)]
use blam_sim::effects::particles::rules::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::property::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::seeds::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::shader::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::look::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::emitter::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::movement::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::system::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::vertices::*;
#[allow(unused_imports)]
use blam_sim::effects::particles::live::*;
#[allow(unused_imports)]
use crate::app::model_preview::data::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use blam_sim::effects::particles::emitter::Emitter;
#[allow(unused_imports)]
use blam_sim::effects::particles::emitter::ParticleTrigger;
#[allow(unused_imports)]
use blam_sim::effects::particles::emitter::read_emitter;
#[allow(unused_imports)]
use blam_sim::effects::particles::look::ParticleLook;
#[allow(unused_imports)]
use blam_sim::effects::particles::look::read_look;
#[allow(unused_imports)]
use blam_sim::effects::particles::rules::baked_lod;
#[allow(unused_imports)]
use blam_sim::effects::particles::rules::later_baked_lod;
#[allow(unused_imports)]
use blam_sim::effects::particles::rules::near_fade_range;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::Synchronized;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::SystemSeeding;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::location;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::system_seed_from;
#[allow(unused_imports)]
use blam_sim::effects::particles::sim::system_stream;
#[allow(unused_imports)]
use blam_sim::math::random_math::Random;
#[allow(unused_imports)]
use crate::app::model_preview::common::view::PartFollow;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagStruct};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use blam_sim::effects::particles::system::*;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
use blam_sim::effects::particles::ParticleState;
use crate::core::game::GameId;

/// `effect_postprocess` (an effect's `global size scale`) and the
/// system's postprocess (its `size scale`) take a value under 1e-4 as 1;
/// the rest stand.
#[test]
fn a_size_scale_under_the_epsilon_counts_as_one() {
    assert_eq!(postprocessed_size_scale(0.0), 1.0);
    assert_eq!(postprocessed_size_scale(0.000_05), 1.0);
    assert_eq!(postprocessed_size_scale(0.25), 0.25);
    assert_eq!(postprocessed_size_scale(3.0), 3.0);
}

/// With `BLAM_TEST_H4EK`: z11_valhalla's launch pad effect
/// (`valhalla_launchpad_energy_rt`, `global size scale` 0.25) hands its
/// first stream system `GetSizeScale` = 0.25 × 1: the update's size
/// factor is scale y 2.6 × 0.25, and a new particle's place is scaled
/// by 0.25 (`spawn_particle`). The control: the same system read with
/// no share of the effect's (as before H4-MANCANNON) sizes 2.6 and
/// spawns unscaled. With `BLAM_TEST_H3EK`, a Halo 3 effect (no such
/// field: riverworld's man cannon) has a share of 1.
#[test]
fn kit_halo4_systems_take_their_effects_global_size_scale() {
    let Some(root) = kit_root(GameId::Halo4) else { return };
    let source = kit_source_at(&root, GameId::Halo4);
    let path = "levels\\firefight\\ff92_valhalla\\fx\\energy\\valhalla_launchpad_energy_rt";
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let share = effect_size_scale(effect.root());
    assert_eq!(share, 0.25, "the launch pads' global size scale");
    let reader = TagReader::new(&source);
    let event = elements(effect.root(), "events").into_iter().next().expect("the light streams event");
    let system = elements(event, "particle systems").into_iter().next().expect("launchpad_tech_streams_01");
    let read = |share: f32| {
        let parts = read_system_parts(&reader, system, share).expect("the system reads");
        let terms = parts.emitters[0].update_terms.as_ref().expect("Halo 4's update terms");
        (terms.size_and_aspect(&ParticleState::default())[0], terms.spawn_scale())
    };
    let (size, spawn) = read(share);
    assert!((size - 2.6 * 0.25).abs() < 1e-5, "size factor {size}");
    assert_eq!(spawn, 0.25);
    let (size, spawn) = read(1.0);
    assert!((size - 2.6).abs() < 1e-5, "the control: no share, size factor {size}");
    assert_eq!(spawn, 1.0, "the control: no share, an unscaled spawn");
    // `calc_bounding_radius` (X 0x83823978): 0.25 × (√2/2·0.25 × 3 ×
    // 1 × 2.6 + 8 × 1e-4); the control: the tag's 0.1656 estimate.
    let parts = read_system_parts(&reader, system, share).expect("the system reads");
    let radius = parts.emitters[0].bounding_radius;
    assert!((radius - 0.25 * (std::f32::consts::FRAC_1_SQRT_2 * 0.25 * 3.0 * 2.6 + 8.0e-4)).abs() < 1e-3, "{radius}");
    assert!((radius - 0.1656).abs() > 0.1, "the control: not the stored estimate");
    if let Some(h3) = kit_root(GameId::Halo3) {
        let source = kit_source_at(&h3, GameId::Halo3);
        let path = "levels\\multi\\riverworld\\fx\\man_cannon\\man_cannon";
        let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
        assert_eq!(effect_size_scale(effect.root()), 1.0, "a layout without the field: a share of 1");
    }
}
