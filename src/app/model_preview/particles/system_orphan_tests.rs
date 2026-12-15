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
use crate::core::game::GameId;

/// `(event, system)` of `path`'s events, read with `game`'s rules from the Halo 3 kit at `root`.
fn with_systems(root: &std::path::Path, game: GameId, path: &str, visit: impl Fn(&TagReader, TagStruct<'_>, TagStruct<'_>)) {
    let source = kit_source_at(root, game);
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let reader = TagReader::new(&source);
    for event in elements(effect.root(), "events") {
        for system in elements(event, "particle systems") {
            visit(&reader, event, system);
        }
    }
}

/// With `BLAM_TEST_H3EK`: Halo 3's `c_particle_system::create` (halo3.dll
/// 0x180222434, `& 0x1001`) makes a `particles freeze when offscreen`
/// system die when orphaned. salvation's holo trails' first system sets
/// that flag alone. Controls: the same system read under Halo 4's rules
/// (not traced there) stays as its own flags say, and riverworld's
/// waterfall spray (old layout: `cinematics`, `expensive visibility`)
/// does not die.
#[test]
fn kit_halo3_freeze_when_offscreen_dies_when_orphaned() {
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let read = |game: GameId, path: &str, index: usize| {
        let found = std::cell::Cell::new(None);
        let at = std::cell::Cell::new(0);
        with_systems(&root, game, path, |reader, _, system| {
            if at.get() == index {
                let flagged = has_flag(system, "flags", FREEZE_WHEN_OFFSCREEN);
                let own = has_flag_labelled(system, "flags", &DIE_WITH_EFFECT);
                found.set(read_system_parts(reader, system, 1.0).map(|parts| (flagged, own, parts.die_with_effect)));
            }
            at.set(at.get() + 1);
        });
        found.into_inner().expect("the system reads")
    };
    let trails = "levels\\multi\\salvation\\fx\\guardian_holo_trails\\guadian_holo_trails";
    assert_eq!(read(GameId::Halo3, trails, 0), (true, false, true), "freeze alone dies when orphaned");
    assert_eq!(read(GameId::HaloReach, trails, 0), (true, false, true), "Reach's create alike (REACH-FX-AUDIT)");
    let spray = "levels\\multi\\riverworld\\fx\\waterfall\\waterfall_base";
    assert_eq!(read(GameId::Halo3, spray, 1), (false, false, false), "control: an unflagged system");
}

/// With `BLAM_TEST_H3EK`: an event's own `particles die when effect ends`
/// makes each of its systems die when orphaned (`event_create_particle_systems`).
/// The bubble shield's events set it; control: those of their systems
/// whose own flags do not (the first event's first two) read as living
/// on until the event's flag is taken in.
#[test]
fn kit_halo3_event_flag_makes_its_systems_die_when_orphaned() {
    let Some(root) = kit_root(GameId::Halo3) else { return };
    let mut checked = 0;
    let count = std::cell::Cell::new(0);
    with_systems(&root, GameId::Halo3, "objects\\equipment\\bubbleshield\\fx\\active", |reader, event, system| {
        if !has_flag_labelled(event, "flags", &EVENT_DIE_WITH_EFFECT) || has_flag_labelled(system, "flags", &DIE_WITH_EFFECT) {
            return;
        }
        let Some(parts) = read_system_parts(reader, system, 1.0) else { return };
        assert!(!parts.die_with_effect, "control: the system's own flags leave it ({:?})", system.field("flags").and_then(|field| field.value()));
        assert!(parts.dying_with(reader, event).die_with_effect, "the event's flag makes it die when orphaned");
        count.set(count.get() + 1);
    });
    checked += count.get();
    assert!(checked > 0, "the bubble shield's flagged event has systems");
}
