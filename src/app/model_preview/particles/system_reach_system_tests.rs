//! Tests of `crate::app::model_preview::particles::system` that read through the preview (its kits and reader).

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
use crate::app::model_preview::data::RenderModelPreviewMarker;
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;
#[allow(unused_imports)]
use crate::app::model_preview::particles::emitter::{Emitter, ParticleTrigger, read_emitter};
#[allow(unused_imports)]
use crate::app::model_preview::particles::look::{ParticleLook, read_look};
#[allow(unused_imports)]
use crate::app::model_preview::particles::rules::{baked_lod, later_baked_lod, near_fade_range};
#[allow(unused_imports)]
use crate::app::model_preview::particles::sim::{Synchronized, SystemSeeding, location, system_seed_from, system_stream};
#[allow(unused_imports)]
use crate::app::model_preview::common::random::Random;
#[allow(unused_imports)]
use crate::app::model_preview::common::view::PartFollow;
#[allow(unused_imports)]
use blam_tags::{TagFile, TagStruct};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::app::model_preview::particles::system::*;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
use crate::core::game::GameId;

/// m70's first smelter: systems 0 and 1 `disabled for debugging`, 3 and
/// 4 `render in spawn order`, 2 and 5 neither.
const SMELTER: &str = "levels\\solo\\m70\\fx\\smelters\\smelter01_base_01";

/// Each system of `path`'s first event as `game` reads it: (its flags
/// `render in spawn order`, its parts if read).
fn first_event_systems(root: &std::path::Path, game: GameId, path: &str) -> Vec<(bool, Option<ParticleSystemParts>)> {
    let source = kit_source_at(root, game);
    let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
    let reader = TagReader::new(&source);
    let event = elements(effect.root(), "events")[0];
    elements(event, "particle systems")
        .into_iter()
        .map(|system| (has_flag(system, "flags", "render in spawn order"), read_system_parts(&reader, system, 1.0)))
        .collect()
}

/// With `BLAM_TEST_HREK` (REACH-FX-AUDIT): a Reach system draws its
/// particles newest first unless `render in spawn order`
/// (`c_particle_emitter_gpu::render`, the 360's 0x826C79C8). The smelter's
/// spawn-order smoke draws oldest first, its embers and its last smoke
/// newest first; the disabled systems read as none. Control: the same
/// systems under Halo 3's rules all draw in spawn order.
#[test]
fn kit_reach_systems_draw_newest_first_unless_in_spawn_order() {
    let Some(root) = kit_root(GameId::HaloReach) else { return };
    let reach = first_event_systems(&root, GameId::HaloReach, SMELTER);
    assert_eq!(reach.len(), 6);
    assert!(reach[0].1.is_none() && reach[1].1.is_none(), "the disabled systems are not made");
    let order: Vec<(bool, bool)> = reach[2..].iter().map(|(flag, parts)| (*flag, parts.as_ref().expect("the system reads").newest_first)).collect();
    assert_eq!(order, vec![(false, true), (true, false), (true, false), (false, true)]);
    let halo3 = first_event_systems(&root, GameId::Halo3, SMELTER);
    assert!(halo3[2..].iter().all(|(_, parts)| parts.as_ref().is_some_and(|parts| !parts.newest_first)), "the control: Halo 3's rules keep the spawn order");
}

/// With `BLAM_TEST_HREK`: Reach's `c_particle_system::create` (the 360's
/// 0x82ECE4D0) makes a `particles freeze when offscreen` system die when
/// orphaned. 30_settlement's waterfall grate: systems 0 and 2 freeze
/// alone and die when orphaned; system 1 is `disabled for debugging` and
/// not made. Control: the smelter's embers, flagged neither way, live on.
#[test]
fn kit_reach_freeze_when_offscreen_dies_when_orphaned() {
    let Some(root) = kit_root(GameId::HaloReach) else { return };
    let source = kit_source_at(&root, GameId::HaloReach);
    let reader = TagReader::new(&source);
    let read = |path: &str| -> Vec<Option<(bool, bool, bool)>> {
        let effect = load_referenced_tag_from_source(&source, path, "effect", *b"effe").expect(path);
        let event = elements(effect.root(), "events")[0];
        elements(event, "particle systems")
            .into_iter()
            .map(|system| {
                let parts = read_system_parts(&reader, system, 1.0)?;
                Some((has_flag(system, "flags", FREEZE_WHEN_OFFSCREEN), has_flag_labelled(system, "flags", &DIE_WITH_EFFECT), parts.die_with_effect))
            })
            .collect()
    };
    let grate = read("levels\\multi\\30_settlement\\fx\\waterfalls\\mul_30_waterfall_grate");
    assert_eq!(grate, vec![Some((true, false, true)), None, Some((true, false, true))]);
    let smelter = read(SMELTER);
    assert_eq!(smelter[2], Some((false, false, false)), "the control: the embers live on");
}
