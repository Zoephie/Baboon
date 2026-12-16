//! Halo 3's effect water ripples in a level (H3-RIPPLE; FX-AUDIT G.5a).
//!
//! An effect's `render_water_ripple` (`rwrd`) part makes no drawable:
//! `event_generate_part` (halo3.dll 0x180154288, case `rwrd`; Ares
//! `effects.cpp:6428-6447`) moves the part's origin 0.025 down, tests a 0.01
//! sphere there against the water (`water_physics_test_sphere`,
//! [`WaterVolumes::test_sphere`]), takes the point straight up by the found
//! `surface_distance`, and when a player's camera is within 40 units of that
//! point (`active_user_close_to_point_not_deterministic`, 0x180181BA4, no
//! field-of-view scale) adds an interaction event of the part's ripple, no
//! object velocity and the instance's flow (`game_interation_event_add`,
//! 0x180281444). `main_render` then runs `ripple_check_new`, and while a
//! ripple was added within 300 ticks, `ripple_add` and `ripple_update` with
//! the frame's `game_dt` ([`RippleState`]); the water passes read the ring
//! (`water::ripple_passes`) and turn `k_is_water_interaction` on.
//!
//! In the kits only 010's and 020's `cascading_stream_splash` effect scenery
//! carry one (3 placements; one 0.35 s event, looping: a ripple of
//! `water_disturbance` each pass). The parts here are the started
//! attachments' (`EffectSceneryLoader::ripple_parts`), each tested against
//! the volumes once (the water and the parts hold still in a level at rest).
//! [`Halo3Ripples::advance_to`] steps the ring a tick at a time on the
//! level's clock, each part making its event where its effect's passes say
//! (`EffectTimes::begins_within`, from the rolled passes where the game
//! rolls them), seen from the view's camera; a still pre-rolls the ring
//! from up to 5 s (the 300-tick activity window) before its moment, so it
//! shows the ripples standing then.

use std::sync::Arc;

use blam_sim::effects::ripples::{Halo3Ripples, RippleRules};
use blam_sim::game::game_time::STILL_TIME;
use blam_sim::physics::water_physics::WaterVolumes;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::BackendTags;

use super::water::{WaterSetup, ripple_pattern};
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::stages::TargetRef;
use crate::core::source::TagSource;

/// The ripple parts of `level`'s started attachments (`loader`'s, at the
/// still's moment) that stand over `volumes`, run by `rules`'s code
/// (`effects::ripples::Halo3Ripples::load_with`).
pub fn load_ripples(loader: &mut EffectSceneryLoader, level: &Level, p: &BackendTags, volumes: &WaterVolumes, notes: &mut Vec<String>, rules: RippleRules) -> Option<Halo3Ripples> {
    Halo3Ripples::load_with(loader.ripple_parts(level, STILL_TIME), p, volumes, notes, rules)
}

/// Name the ring, its two surfaces and the pattern in `setup`, so the water
/// layer draws the ripple passes and reads them.
pub fn wire_ripples(ripples: &Halo3Ripples, setup: &mut WaterSetup, p: &BackendTags, source: &TagSource, height: TargetRef, slope: TargetRef) {
    setup.ripples = Some(Arc::clone(&ripples.state));
    setup.ripple_height = Some(height);
    setup.ripple_slope = Some(slope);
    setup.ripple_pattern = ripple_pattern(p).map(|(path, depth)| (source.clone(), path, depth));
}
