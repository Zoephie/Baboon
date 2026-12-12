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
//! from up to 10 s (the 300-tick activity window) before its moment, so it
//! shows the ripples standing then.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;

use super::water::{
    InteractionEvent, MAXIMUM_RIPPLE_LIFE_TICKS, RippleDefinition, RippleRules, RippleState, WaterSetup, WaterVolumes, game_ticks, ripple_pattern,
};
use crate::app::model_preview::common::random::Random;
use crate::app::model_preview::effects::ONE_TICK;
use crate::app::model_preview::gen3::effects::ripples::Gen3RippleAt;
use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
use crate::app::model_preview::next::effects::systems::STILL_TIME;
use crate::app::model_preview::next::stages::TargetRef;
use crate::core::source::TagSource;

/// `k_water_surface_epsilon` (halo3.dll 0x180846A30): how far below the
/// part the sphere is tested.
pub const WATER_SURFACE_EPSILON: f32 = 0.025;
/// `k_water_physics_epsilon` (0x1808469DC): the tested sphere's radius.
pub const WATER_PHYSICS_EPSILON: f32 = 0.01;
/// `k_water_ripple_interaction_distance_maximum` (0x180847350); Reach's
/// default ([`RippleDefinition::interaction_max_distance`]).
pub const RIPPLE_INTERACTION_DISTANCE: f32 = 40.0;
/// How far before a moment the ring is run from when it starts over: the
/// activity window, past which nothing earlier shows.
const PRE_ROLL: f32 = MAXIMUM_RIPPLE_LIFE_TICKS as f32 / 30.0;
/// The ring's draws: `local_random`'s in the game, fixed so a preview repeats.
const RIPPLE_SEED: u32 = 0x5249_5050;

/// One ripple part on the water: where its events land and what it adds.
#[derive(Debug, Clone)]
pub struct RippleSource {
    /// `Level::objects` index of the object whose effect makes it.
    pub object: usize,
    pub part: Gen3RippleAt,
    /// The surface point above the part (`point_from_line3d(position, up,
    /// surface_distance)`).
    pub surface: [f32; 3],
    pub water_velocity: [f32; 3],
    pub definition: RippleDefinition,
}

impl RippleSource {
    /// The part at `origin` (world) over `volumes`: none when the sphere
    /// 0.025 below it is in no water.
    pub fn on_water(object: usize, part: Gen3RippleAt, origin: [f32; 3], definition: RippleDefinition, volumes: &WaterVolumes) -> Option<Self> {
        let position = [origin[0], origin[1], origin[2] - WATER_SURFACE_EPSILON];
        let hit = volumes.test_sphere(position, WATER_PHYSICS_EPSILON)?;
        let surface = [position[0], position[1], position[2] + hit.surface_distance];
        Some(Self { object, part, surface, water_velocity: hit.water_velocity, definition })
    }

    /// `active_user_close_to_point_not_deterministic(surface, distance)`
    /// for a camera at `eye`: 40 in Halo 3, the ripple's own in Reach
    /// ([`RippleDefinition::interaction_max_distance`]; Reach's test itself
    /// is not read and is taken as Halo 3's [inferred]).
    pub fn close_to(&self, eye: [f32; 3]) -> bool {
        let d2: f32 = (0..3).map(|k| (self.surface[k] - eye[k]).powi(2)).sum();
        let distance = self.definition.interaction_max_distance();
        d2 < distance * distance
    }

    fn event(&self, rules: RippleRules) -> (RippleDefinition, InteractionEvent) {
        (self.definition, rules.interaction_event(self.surface, [0.0; 3], self.water_velocity))
    }
}

#[derive(Debug)]
struct Clock {
    /// The level time the ring stands at.
    time: f32,
    random: Random,
}

/// A level's ripple parts and the ring they feed (module doc).
#[derive(Debug)]
pub struct Halo3Ripples {
    pub sources: Vec<RippleSource>,
    /// Shared with the water's [`WaterSetup::ripples`].
    pub state: Arc<Mutex<RippleState>>,
    clock: Mutex<Option<Clock>>,
    /// Halo 3's ripple code or Reach's (`next::games::reach::ripples`).
    rules: RippleRules,
}

impl Halo3Ripples {
    /// Over `sources`; none without any.
    pub fn new(sources: Vec<RippleSource>) -> Option<Self> {
        Self::with_rules(sources, RippleRules::Halo3)
    }

    /// Over `sources`, run by `rules`'s code; none without any.
    pub fn with_rules(sources: Vec<RippleSource>, rules: RippleRules) -> Option<Self> {
        (!sources.is_empty()).then(|| Self { sources, state: Arc::new(Mutex::new(RippleState::with_rules(rules))), clock: Mutex::new(None), rules })
    }

    /// The ripple parts of `level`'s started attachments (`loader`'s, at
    /// the still's moment) that stand over `volumes`, their definitions
    /// read through `p`. Parts over no water, or whose ripple does not
    /// read, are noted and left out.
    pub fn load(loader: &mut EffectSceneryLoader, level: &Level, p: &mut dyn TagProvider, volumes: &WaterVolumes, notes: &mut Vec<String>) -> Option<Self> {
        Self::load_with(loader, level, p, volumes, notes, RippleRules::Halo3)
    }

    /// [`Self::load`] for `rules`'s game.
    pub fn load_with(loader: &mut EffectSceneryLoader, level: &Level, p: &mut dyn TagProvider, volumes: &WaterVolumes, notes: &mut Vec<String>, rules: RippleRules) -> Option<Self> {
        let mut definitions: HashMap<String, Option<RippleDefinition>> = HashMap::new();
        let mut sources = Vec::new();
        for (object, part, origin) in loader.ripple_parts(level, STILL_TIME) {
            let definition = definitions
                .entry(part.path.clone())
                .or_insert_with(|| match RippleDefinition::load(p, &part.path) {
                    Ok(definition) => Some(definition),
                    Err(error) => {
                        notes.push(format!("ripples: {error}"));
                        None
                    }
                })
                .as_ref()
                .copied();
            let Some(definition) = definition else { continue };
            let path = part.path.clone();
            match RippleSource::on_water(object, part, origin, definition, volumes) {
                Some(source) => sources.push(source),
                None => notes.push(format!("ripples: {path} (object {object}) at {origin:?} is over no water")),
            }
        }
        Self::with_rules(sources, rules)
    }

    /// Name the ring, its two surfaces and the pattern in `setup`, so the
    /// water layer draws the ripple passes and reads them.
    pub fn wire(&self, setup: &mut WaterSetup, p: &mut dyn TagProvider, source: &TagSource, height: TargetRef, slope: TargetRef) {
        setup.ripples = Some(Arc::clone(&self.state));
        setup.ripple_height = Some(height);
        setup.ripple_slope = Some(slope);
        setup.ripple_pattern = ripple_pattern(p).map(|(path, depth)| (source.clone(), path, depth));
    }

    /// The events made in the step `(from, to]` of the level clock, seen
    /// from `eye`.
    pub fn events_within(&self, from: f32, to: f32, eye: [f32; 3]) -> Vec<(RippleDefinition, InteractionEvent)> {
        self.sources
            .iter()
            .filter(|source| source.part.made_within(STILL_TIME + from, STILL_TIME + to) && source.close_to(eye))
            .map(|source| source.event(self.rules))
            .collect()
    }

    /// Run the ring to level time `time` seen from `eye` (module doc): on
    /// from where it stands, or over from [`PRE_ROLL`] before `time` when
    /// asked for an earlier moment or one further on than that.
    pub fn advance_to(&self, time: f32, eye: [f32; 3]) {
        let mut clock = self.clock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let restart = clock.as_ref().is_none_or(|c| time < c.time || time - c.time > PRE_ROLL);
        if restart {
            *state = RippleState::with_rules(self.rules);
            *clock = Some(Clock { time: time - PRE_ROLL, random: Random(RIPPLE_SEED) });
        }
        let Some(clock) = clock.as_mut() else { return };
        while clock.time < time {
            let next = (clock.time + ONE_TICK).min(time);
            let dt = next - clock.time;
            let events = self.events_within(clock.time, next, eye);
            let tick = game_ticks(next);
            let random = &mut clock.random;
            // `ripple_check_new` stamps the add, then while a ripple is
            // active `ripple_add` and `ripple_update` run with the frame's dt.
            state.add(tick, dt, &events, &mut |low, high| random.range(low, high));
            if state.is_active(tick) {
                state.update(dt);
            }
            clock.time = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::view::PartFollow;
    use crate::app::model_preview::effects::EffectTimes;
    use crate::app::model_preview::next::games::halo3::water::WaterVolume;

    /// A box of water whose top is at `z = 0`, flowing along +x.
    fn pool() -> WaterVolumes {
        let volume = WaterVolume {
            planes: vec![
                [1.0, 0.0, 0.0, 10.0],
                [-1.0, 0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0, 10.0],
                [0.0, -1.0, 0.0, 10.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, -1.0, 5.0],
            ],
            velocity: [1.0, 0.0, 0.0],
            ..WaterVolume::default()
        };
        WaterVolumes { instances: vec![volume], ..WaterVolumes::default() }
    }

    fn part(times: EffectTimes) -> Gen3RippleAt {
        Gen3RippleAt {
            node: 0,
            position: [0.0; 3],
            follow: PartFollow::Turned,
            scale_by: String::new(),
            path: "fx\\water\\test".into(),
            every_tick: false,
            times: Arc::new(times),
            event: 0,
        }
    }

    fn definition() -> RippleDefinition {
        RippleDefinition { radius: 0.6, amplitude: 0.05, duration_min: 0.5, duration_max: 1.2, ..RippleDefinition::default() }
    }

    /// `event_generate_part`'s `rwrd` test: a part at the surface (as the
    /// splash's null marker sits) finds the water 0.025 below and lands on
    /// the surface, with the instance's flow; a part above the water by
    /// more than the sphere finds none (control), and one 1 unit under it
    /// still lands on the surface (the nearest upward plane within 2).
    #[test]
    fn a_ripple_part_lands_on_the_water_surface_as_the_game_tests_it() {
        let volumes = pool();
        let times = EffectTimes::lasting();
        let at = |z: f32| RippleSource::on_water(0, part(times.clone()), [1.0, 2.0, z], definition(), &volumes);
        let on = at(0.0).expect("a part on the surface tests in the water");
        assert!((on.surface[2] - -WATER_PHYSICS_EPSILON).abs() < 1e-5, "surface: {:?}", on.surface);
        assert_eq!(on.water_velocity, [1.0, 0.0, 0.0]);
        assert!(at(0.1).is_none(), "control: above the water by more than the sphere, no water");
        let under = at(-1.0).expect("under the surface");
        assert!((under.surface[2] - -WATER_PHYSICS_EPSILON).abs() < 1e-4, "surface from under: {:?}", under.surface);
    }

    /// The splash's looping 0.35 s event adds a ripple each pass while the
    /// camera is within 40 units, and turns the water's interaction on;
    /// past 40 units (control) none is added and interaction stays off.
    #[test]
    fn a_looping_ripple_part_feeds_the_ring_within_forty_units() {
        let volumes = pool();
        let times = EffectTimes::of_events(&[([0.0, 0.0], [0.35, 0.35])], false);
        let source = RippleSource::on_water(0, part(times), [0.0; 3], definition(), &volumes).unwrap();
        let ripples = Halo3Ripples::new(vec![source]).unwrap();
        ripples.advance_to(1.0, [0.0, 0.0, 10.0]);
        let live = |r: &Halo3Ripples| r.state.lock().unwrap().particles.iter().filter(|p| p.life > 0.0 || p.duration > 0.0).count();
        let added = live(&ripples);
        // 10 s of pre-roll and 1 s on: one a pass from the effect's onset
        // (level time -2: `STILL_TIME`) to 1.
        assert!((7..=10).contains(&added), "one ripple a 0.35 s pass: {added}");
        assert!(ripples.state.lock().unwrap().is_active(game_ticks(1.0)));
        let far = Halo3Ripples::new(ripples.sources.clone()).unwrap();
        far.advance_to(1.0, [0.0, 41.0, 0.0]);
        assert_eq!(live(&far), 0, "control: 41 units off, no ripple");
        assert!(!far.state.lock().unwrap().is_active(game_ticks(1.0)));
    }
}
