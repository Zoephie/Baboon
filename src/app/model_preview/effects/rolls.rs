//! An effect's events as the game rolls them (FX-AUDIT): every pass's delay
//! and duration drawn from the effect's own random seed, in the order the
//! game draws from it.
//!
//! Halo 3's `effect_start_event` (Ares `effects.cpp:5491`, halo3.dll
//! 0x1803063E0) draws an event's delay when its bounds differ, and its
//! duration when it enters it, each pass, from `effect->random_seed`
//! (`effect_real_random_range_forced`: `effect_seed` is the effect's own
//! unless it must be deterministic). Between them the same stream gives
//! `effect_should_skip_event`'s draw (an event with a skip fraction, each time
//! `effect_get_next_event_index` considers it), `event_create_particle_systems`'
//! seed for each system it asks for (each allowed one, on the first pass of an
//! event, or every pass under `do not re-use parts`, `running_already`), and
//! `event_generate_parts`' draws: an `offset origin away from geometry`
//! radius each pass, and for a beam, contrail or light volume, while the
//! event has not run already, its location's velocity (a speed, a cone
//! fraction and, where the cone is not 0, a direction: `effect_part_random_
//! translational_velocity`) then its seed (`event_request_*_system_location`,
//! Ares `effects.cpp:5017`; Reach's 0x82EB6A30 alike), each location. The
//! effect's seed is its `fixed random seed`, else `local_random` at its
//! making: the preview takes the path's seed for that ([`super::effect_seed`]).
//!
//! An effect that must be deterministic (Reach: one with a damage, object,
//! light or character part, `ParticleRules::deterministic_parts`) draws its
//! delays, durations, skips and offset radii from the game's global seed
//! instead (`effect_seed(true, …)`), which the preview stands in for with a
//! stream of its own ([`Rolls::with_global_timing`]).
//!
//! Sequential events run one after another (looping from `loop start event`,
//! 0 when none, as `effect_new_looping`'s effects all loop); parallel ones
//! all start together, each takes its duration when its delay ends, and all
//! restart once every one has finished (`effect_update_time`). The passes are
//! rolled as far as asked, from the effect's making at `origin`.

use super::times::ONE_TICK;
use crate::app::model_preview::common::random::{high16_times_inverse_65535, lcg_step, Random};
use std::sync::{Mutex, PoisonError};

/// What one event draws, from its tag.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct EventDraws {
    /// `delay bounds`.
    pub(in crate::app::model_preview) delay: [f32; 2],
    /// `duration bounds`, after the tool's bake (one that can be 0 is a tick,
    /// both bounds: no draw).
    pub(in crate::app::model_preview) duration: [f32; 2],
    /// `skip fraction`.
    pub(in crate::app::model_preview) skip: f32,
    /// The systems that draw a seed: allowed by environment, disposition
    /// and camera, in block order, by their index in the event's block.
    pub(in crate::app::model_preview) systems: Vec<usize>,
    /// What its parts draw, in block order ([`PartDraw`]).
    pub(in crate::app::model_preview) part_draws: Vec<PartDraw>,
}

/// One part's draws at one location, as `event_generate_parts` makes them
/// part by part (MCC haloreach.dll 0x18011FD48; the 360's 0x82EB4108): the
/// offset-origin radius first (0x18011FFE3), then `event_generate_part`'s
/// location request (0x180120238).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) enum PartDraw {
    /// `offset origin away from geometry`: a radius every pass, potentially
    /// deterministic.
    Radius,
    /// A beam's, contrail's or light volume's location
    /// (`event_request_*_system_location`, MCC 0x18011DD20, 0x18011CD14,
    /// 0x18011D5B0), from the effect's own seed and only while the event has
    /// not run already: `effect_part_random_translational_velocity`
    /// (0x18011AB6C → 0x18011A8D8) draws a speed and a cone fraction, and a
    /// direction only where fraction × cone is not 0; then the seed.
    /// `cone`: the part's `velocity cone angle` is not 0.
    Location { cone: bool },
}

/// How a game turns a state into an effect draw.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(in crate::app::model_preview) enum DrawMap {
    /// The high 16 bits over 65535, a seed saturating at `u32::MAX`.
    #[default]
    Quotient,
    /// Reach MCC's `effect_real_random_range` (haloreach.dll 0x18011A850,
    /// inlined alike in 0x18011C010 and the location requests): the high 16
    /// bits times the `f32` 1/65535 (0x37800080), times the span, plus the
    /// lower bound; a seed `cvttss2si`'s that × 2^32 into 64 bits and keeps
    /// the low 32 (1.0 makes 0).
    Product,
}

impl DrawMap {
    /// `[0, 1]`.
    fn fraction(self, random: &mut Random) -> f32 {
        match self {
            Self::Quotient => random.next(),
            Self::Product => {
                random.0 = lcg_step(random.0);
                high16_times_inverse_65535(random.0)
            }
        }
    }

    /// `_real_random_range`.
    fn range(self, random: &mut Random, lower: f32, upper: f32) -> f32 {
        match self {
            Self::Quotient => random.range(lower, upper),
            Self::Product => self.fraction(random) * (upper - lower) + lower,
        }
    }

    /// `event_create_particle_systems`' (and a location's) seed:
    /// `effect_real_random_range(0, 1) * UNSIGNED_LONG_MAX`.
    fn seed(self, random: &mut Random) -> u32 {
        let scaled = self.range(random, 0.0, 1.0) * 4_294_967_295.0;
        match self {
            Self::Quotient => scaled as u32,
            Self::Product => (scaled as i64) as u32,
        }
    }
}

/// One pass of one event: it starts its delay at `start`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct RolledPass {
    pub(in crate::app::model_preview) event: usize,
    pub(in crate::app::model_preview) start: f32,
    pub(in crate::app::model_preview) delay: f32,
    pub(in crate::app::model_preview) duration: f32,
}

impl RolledPass {
    pub(in crate::app::model_preview) fn begins(&self) -> f32 {
        self.start + self.delay
    }

    pub(in crate::app::model_preview) fn ends(&self) -> f32 {
        self.start + self.delay + self.duration
    }
}

impl RollState {
    /// Where the "potentially deterministic" draws come from.
    fn timing(&mut self) -> &mut Random {
        self.timing.as_mut().unwrap_or(&mut self.random)
    }
}

#[derive(Debug)]
struct RollState {
    random: Random,
    /// The global seed's stand-in, for an effect that must be
    /// deterministic: its timing draws ([`Rolls::with_global_timing`]).
    timing: Option<Random>,
    passes: Vec<RolledPass>,
    /// Per event, the seed each of its systems drew on its first pass.
    system_seeds: Vec<Vec<(usize, u32)>>,
    /// Sequential: the event last run, whether it ran already, when the
    /// next pass starts. Parallel: when the next restart is.
    last: Option<usize>,
    running_already: Vec<bool>,
    next_start: f32,
    done: bool,
}

/// An effect's rolled passes (module doc), made as far as asked.
#[derive(Debug)]
pub(in crate::app::model_preview) struct Rolls {
    seed: u32,
    events: Vec<EventDraws>,
    parallel: bool,
    loop_start: usize,
    looping: bool,
    reuse_parts: bool,
    /// When the effect was made.
    origin: f32,
    map: DrawMap,
    state: Mutex<RollState>,
}

impl PartialEq for Rolls {
    fn eq(&self, other: &Self) -> bool {
        (self.seed, &self.events, self.parallel, self.loop_start, self.looping, self.reuse_parts, self.origin, self.map)
            == (other.seed, &other.events, other.parallel, other.loop_start, other.looping, other.reuse_parts, other.origin, other.map)
    }
}

/// `_real_random_range` only where the bounds differ, as `effect_start_event` draws.
fn roll(map: DrawMap, random: &mut Random, [lower, upper]: [f32; 2]) -> f32 {
    if lower == upper { lower } else { map.range(random, lower, upper) }
}

impl Rolls {
    /// An effect of `events`, seeded `seed`, made at `origin`.
    pub(in crate::app::model_preview) fn new(seed: u32, events: Vec<EventDraws>, parallel: bool, loop_start: usize, looping: bool, reuse_parts: bool, origin: f32) -> Self {
        let count = events.len();
        Self {
            seed,
            events,
            parallel,
            loop_start,
            looping,
            reuse_parts,
            origin,
            map: DrawMap::Quotient,
            state: Mutex::new(RollState {
                random: Random(seed),
                timing: None,
                passes: Vec::new(),
                system_seeds: vec![Vec::new(); count],
                last: None,
                running_already: vec![false; count],
                next_start: origin,
                done: count == 0,
            }),
        }
    }

    /// The same, its timing draws (delays, durations, skips, offset radii)
    /// made from `global` rather than the effect's seed: an effect that must
    /// be deterministic (module doc). `global` stands in for the game's
    /// global seed, which a still cannot know.
    pub(in crate::app::model_preview) fn with_global_timing(self, global: u32) -> Self {
        self.lock().timing = Some(Random(global));
        self
    }

    /// The same, its draws made as `map` makes them.
    pub(in crate::app::model_preview) fn with_draw_map(mut self, map: DrawMap) -> Self {
        self.map = map;
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RollState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether any pass's times come from the seed: some event's delay or
    /// duration bounds differ, or it may be skipped. Otherwise the passes
    /// are the tag's, and only the system seeds are drawn here.
    pub(in crate::app::model_preview) fn varies(&self) -> bool {
        self.events.iter().any(|event| event.delay[0] != event.delay[1] || event.duration[0] != event.duration[1] || event.skip > 0.0)
    }

    /// One more pass (sequential) or cycle (parallel), unless the run ended.
    fn extend(&self, state: &mut RollState) {
        if state.done {
            return;
        }
        if self.parallel {
            self.restart_all(state);
        } else {
            self.next_pass(state);
        }
    }

    /// `read` of the passes, rolled until one starts after `time` or the
    /// run ends. A looping run never ends, so `time` bounds the rolling; and
    /// rolling stops where passes no longer move time on (every event of a
    /// cycle zero long, or a start so large that a cycle no longer adds to
    /// it), which would otherwise roll forever.
    pub(in crate::app::model_preview) fn with_passes_to<R>(&self, time: f32, read: impl FnOnce(&[RolledPass]) -> R) -> R {
        let mut state = self.lock();
        let still_limit = 4 * self.events.len().max(1) + 4;
        let mut still = 0;
        while !state.done && state.passes.last().is_none_or(|pass| pass.start <= time) {
            let before = state.next_start;
            self.extend(&mut state);
            still = if state.next_start > before { 0 } else { still + 1 };
            if still > still_limit {
                break;
            }
        }
        read(&state.passes)
    }

    /// The passes to `time` ([`Self::with_passes_to`]), copied.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn passes_to(&self, time: f32) -> Vec<RolledPass> {
        self.with_passes_to(time, <[RolledPass]>::to_vec)
    }

    /// When event `event`'s first pass begins (its delay over), rolling only
    /// as far as that pass: none where the run ends first or every pass for
    /// a long while skips it. A looping run asked for its passes to the end
    /// of time never stops rolling, so a first onset must not ask that.
    pub(in crate::app::model_preview) fn first_begin(&self, event: usize) -> Option<f32> {
        let mut state = self.lock();
        // Every event has run within a few cycles unless skips keep passing it.
        let limit = 64 * self.events.len().max(1);
        let mut rolled = 0;
        loop {
            if let Some(pass) = state.passes.iter().find(|pass| pass.event == event) {
                return Some(pass.begins());
            }
            if state.done || rolled >= limit {
                return None;
            }
            self.extend(&mut state);
            rolled += 1;
        }
    }

    /// When a run that does not loop ends, once it has been rolled whole.
    pub(in crate::app::model_preview) fn finished(&self) -> Option<f32> {
        let mut state = self.lock();
        while !state.done && !self.looping {
            self.extend(&mut state);
        }
        state.done.then(|| state.passes.iter().map(RolledPass::ends).fold(state.next_start, f32::max))
    }

    /// The seed system `system` of event `event` drew on its first pass, if
    /// it drew one: the passes are rolled until that event has run.
    pub(in crate::app::model_preview) fn system_seed(&self, event: usize, system: usize) -> Option<u32> {
        let mut state = self.lock();
        // Every event has run within a cycle of every event's first pass.
        for _ in 0..=4 * self.events.len().max(1) {
            if let Some(seeds) = state.system_seeds.get(event).filter(|seeds| !seeds.is_empty()) {
                return seeds.iter().find(|(at, _)| *at == system).map(|(_, seed)| *seed);
            }
            if state.done {
                return None;
            }
            self.extend(&mut state);
        }
        None
    }

    /// The draws one event makes as it enters its duration: its duration,
    /// its systems' seeds where it has not run already, its parts'.
    fn enter_duration(&self, state: &mut RollState, event: usize) -> f32 {
        let draws = &self.events[event];
        let map = self.map;
        let duration = roll(map, state.timing(), draws.duration);
        let first = !state.running_already[event];
        if first {
            let seeds: Vec<(usize, u32)> = draws.systems.iter().map(|&system| (system, map.seed(&mut state.random))).collect();
            if state.system_seeds[event].is_empty() {
                state.system_seeds[event] = seeds;
            }
        }
        // `event_generate_parts`, before the event is marked as run.
        for draw in &draws.part_draws {
            match *draw {
                PartDraw::Radius => {
                    map.fraction(state.timing());
                }
                PartDraw::Location { cone } if first => {
                    map.fraction(&mut state.random);
                    let fraction = map.fraction(&mut state.random);
                    if cone && fraction != 0.0 {
                        map.fraction(&mut state.random);
                    }
                    map.seed(&mut state.random);
                }
                PartDraw::Location { .. } => {}
            }
        }
        if self.reuse_parts {
            state.running_already[event] = true;
        }
        duration
    }

    /// `effect_get_next_event_index` then `effect_set_event`: one pass of
    /// the next event, sequentially.
    fn next_pass(&self, state: &mut RollState) {
        let count = self.events.len();
        let mut next = state.last;
        let mut considered = 0;
        let chosen = loop {
            considered += 1;
            if considered > 4 * count {
                // Every event skipped, over and over.
                break None;
            }
            let candidate = match next {
                Some(at) if self.looping && at + 1 >= count => self.loop_start.min(count - 1),
                Some(at) => at + 1,
                None => 0,
            };
            if candidate >= count {
                break None;
            }
            let skip = self.events[candidate].skip;
            if skip > 0.0 && self.map.range(state.timing(), 0.0, 1.0) < skip {
                next = Some(candidate);
                continue;
            }
            break Some(candidate);
        };
        let Some(event) = chosen else {
            state.done = true;
            return;
        };
        if state.last != Some(event) {
            // `effect_set_event`: a new block index has not run.
            state.running_already[event] = false;
        }
        state.last = Some(event);
        let delay = roll(self.map, state.timing(), self.events[event].delay);
        let duration = self.enter_duration(state, event);
        let start = state.next_start;
        state.passes.push(RolledPass { event, start, delay, duration });
        state.next_start = start + delay + duration;
        if !self.looping && event + 1 >= count {
            state.done = true;
        }
    }

    /// `effect_restart_all_events`, then each delayed event entering its
    /// duration in the order the game's ticks reach them.
    fn restart_all(&self, state: &mut RollState) {
        let start = state.next_start;
        let count = self.events.len();
        let mut delays = vec![0.0f32; count];
        let mut durations = vec![None; count];
        for event in 0..count {
            delays[event] = roll(self.map, state.timing(), self.events[event].delay);
            if delays[event] == 0.0 {
                durations[event] = Some(self.enter_duration(state, event));
            }
        }
        // The rest as their delays end: by tick, then in the events' order.
        let tick = |delay: f32| (delay / ONE_TICK).ceil() as i64;
        let mut waiting: Vec<usize> = (0..count).filter(|&event| durations[event].is_none()).collect();
        waiting.sort_by_key(|&event| (tick(delays[event]), event));
        for event in waiting {
            durations[event] = Some(self.enter_duration(state, event));
        }
        let mut cycle = 0.0f32;
        for event in 0..count {
            let duration = durations[event].unwrap_or(ONE_TICK);
            state.passes.push(RolledPass { event, start, delay: delays[event], duration });
            cycle = cycle.max(delays[event] + duration);
        }
        state.next_start = start + cycle.max(ONE_TICK);
        if !self.looping {
            state.done = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(delay: f32, duration: f32) -> EventDraws {
        EventDraws { delay: [delay; 2], duration: [duration; 2], skip: 0.0, systems: Vec::new(), part_draws: Vec::new() }
    }

    /// The seed the default map draws.
    fn system_seed(random: &mut Random) -> u32 {
        DrawMap::Quotient.seed(random)
    }

    /// Fixed bounds draw nothing: the passes are the tag's, one after
    /// another from the origin. Control: a random duration draws from the
    /// seed, and a second effect of the same seed draws the same.
    #[test]
    fn fixed_bounds_draw_nothing_and_random_ones_follow_the_seed() {
        let rolls = Rolls::new(7, vec![fixed(0.5, 1.0), fixed(0.0, 2.0)], false, 0, true, true, 0.0);
        let passes = rolls.passes_to(10.0);
        assert_eq!(passes[0], RolledPass { event: 0, start: 0.0, delay: 0.5, duration: 1.0 });
        assert_eq!(passes[1], RolledPass { event: 1, start: 1.5, delay: 0.0, duration: 2.0 });
        assert_eq!(passes[2].start, 3.5);
        let random = |seed| Rolls::new(seed, vec![EventDraws { duration: [0.2, 2.5], ..fixed(0.0, 0.0) }], false, 0, true, true, 0.0);
        let (a, b, c) = (random(7).passes_to(10.0), random(7).passes_to(10.0), random(8).passes_to(10.0));
        assert_eq!(a, b, "the same seed rolls the same");
        assert_ne!(a[0].duration, c[0].duration, "another seed rolls another");
        let mut expected = Random(7);
        assert_eq!(a[0].duration, expected.range(0.2, 2.5), "the first draw is the first pass's duration");
        assert_eq!(a[1].duration, expected.range(0.2, 2.5), "the event ran already: no system draws between");
        assert!(a.iter().all(|pass| (0.2..=2.5).contains(&pass.duration)));
    }

    /// REACH-FX-AUDIT: a beam's, contrail's or light volume's location draws
    /// (velocity, then seed) come only while its event has not run already
    /// (`event_request_*_system_location`), after the systems' seeds. A
    /// single looping event runs already after its first pass, so its second
    /// duration follows the first and the three location draws directly.
    /// Control: offset radii (`part_draws`) draw every pass, so the same
    /// three draws come before the second duration too.
    #[test]
    fn location_draws_come_only_on_an_events_first_pass() {
        let event = |part_draws| EventDraws { duration: [0.5, 2.0], part_draws, ..fixed(0.0, 0.0) };
        let location = || vec![PartDraw::Location { cone: false }];
        let first_only = Rolls::new(5, vec![event(location())], false, 0, true, true, 0.0).passes_to(10.0);
        let mut expected = Random(5);
        assert_eq!(first_only[0].duration, expected.range(0.5, 2.0));
        (0..3).for_each(|_| { expected.next(); });
        assert_eq!(first_only[1].duration, expected.range(0.5, 2.0), "after the first pass's location draws");
        assert_eq!(first_only[2].duration, expected.range(0.5, 2.0), "the event ran already: no location draws");
        let every = Rolls::new(5, vec![event(vec![PartDraw::Radius; 3])], false, 0, true, true, 0.0).passes_to(10.0);
        assert_eq!(every[1].duration, first_only[1].duration);
        assert_ne!(every[2].duration, first_only[2].duration, "the control: offset radii draw every pass");
        let unreused = Rolls::new(5, vec![event(location())], false, 0, true, false, 0.0).passes_to(10.0);
        assert_eq!(unreused[2].duration, every[2].duration, "`do not re-use parts`: every pass is a first pass");
    }

    /// REACH-FX-AUDIT: an effect that must be deterministic draws its times
    /// from the global seed's stand-in and leaves its own seed to its systems,
    /// so its first system's seed is the effect seed's first draw. Control:
    /// otherwise the duration draws first and the seed is the second draw.
    #[test]
    fn a_deterministic_effects_times_leave_its_own_seed_to_its_systems() {
        let event = EventDraws { duration: [0.5, 2.0], systems: vec![0], ..fixed(0.0, 0.0) };
        let global = Rolls::new(11, vec![event.clone()], false, 0, true, true, 0.0).with_global_timing(99);
        let passes = global.passes_to(5.0);
        assert_eq!(passes[0].duration, Random(99).range(0.5, 2.0), "the duration from the global stream");
        assert_eq!(global.system_seed(0, 0), Some(system_seed(&mut Random(11))), "the system's seed is the effect's first draw");
        let own = Rolls::new(11, vec![event], false, 0, true, true, 0.0);
        let mut expected = Random(11);
        assert_eq!(own.passes_to(5.0)[0].duration, expected.range(0.5, 2.0));
        assert_eq!(own.system_seed(0, 0), Some(system_seed(&mut expected)), "the control: the seed after the duration");
        assert_ne!(own.system_seed(0, 0), global.system_seed(0, 0));
    }

    /// On its first pass an event draws its systems' seeds after its delay
    /// and duration; a single looping event runs already after it, so later
    /// passes draw none (a restart). Control: a sequence of two events makes
    /// each new block index draw again.
    #[test]
    fn systems_draw_on_an_events_first_pass_after_its_times() {
        let event = EventDraws { delay: [0.0, 1.0], duration: [1.0, 2.0], skip: 0.0, systems: vec![0, 2], part_draws: Vec::new() };
        let rolls = Rolls::new(3, vec![event.clone()], false, 0, true, true, 0.0);
        let passes = rolls.passes_to(20.0);
        let mut expected = Random(3);
        assert_eq!(passes[0].delay, expected.range(0.0, 1.0));
        assert_eq!(passes[0].duration, expected.range(1.0, 2.0));
        assert_eq!(rolls.system_seed(0, 0), Some(system_seed(&mut expected)));
        assert_eq!(rolls.system_seed(0, 2), Some(system_seed(&mut expected)));
        assert_eq!(rolls.system_seed(0, 1), None, "an unallowed system draws nothing");
        assert_eq!(passes[1].delay, expected.range(0.0, 1.0), "the second pass draws no seeds");
        let two = Rolls::new(3, vec![event.clone(), event], false, 0, true, true, 0.0);
        let passes = two.passes_to(20.0);
        let mut expected = Random(3);
        let mut skip = |n: usize| (0..n).for_each(|_| { expected.next(); });
        skip(4);
        assert_eq!(passes[1].delay, expected.range(0.0, 1.0), "event 1 after event 0's four draws");
    }

    /// Parallel events start together, draw their delays in order, enter their
    /// durations as their delays end, and restart when all have finished.
    #[test]
    fn parallel_events_restart_together() {
        let rolls = Rolls::new(1, vec![fixed(0.5, 1.0), fixed(0.0, 0.25)], true, 0, true, true, 0.0);
        let passes = rolls.passes_to(2.0);
        assert_eq!(&passes[..2], &[
            RolledPass { event: 0, start: 0.0, delay: 0.5, duration: 1.0 },
            RolledPass { event: 1, start: 0.0, delay: 0.0, duration: 0.25 },
        ]);
        assert_eq!(passes[2].start, 1.5, "the next cycle after the longer");
    }

    /// A run that does not loop ends after its last event, and a skipped
    /// event takes a draw and no pass.
    #[test]
    fn a_run_ends_and_skips_take_a_draw() {
        let skipped = EventDraws { skip: 1.0, ..fixed(0.0, 1.0) };
        let rolls = Rolls::new(5, vec![fixed(0.0, 1.0), skipped, fixed(0.0, 0.5)], false, 0, false, true, 0.0);
        let passes = rolls.passes_to(100.0);
        assert_eq!(passes.iter().map(|pass| pass.event).collect::<Vec<_>>(), vec![0, 2]);
        assert_eq!(rolls.finished(), Some(1.5));
    }

    /// A seed whose `draw`th draw has high bits `high` (the generator run
    /// backwards from that state).
    fn seed_drawing(high: u32, draw: usize) -> u32 {
        const INVERSE: u32 = 4_276_115_653; // 1664525⁻¹ mod 2³²
        (0..draw).fold(high << 16, |state, _| state.wrapping_sub(1_013_904_223).wrapping_mul(INVERSE))
    }

    /// REACH-MCC: a light volume's location draws a direction only where
    /// its cone fraction × cone is not 0 (haloreach.dll 0x18011A8D8): a
    /// fraction of exactly 0 (high bits 0) draws speed, fraction and seed,
    /// so the second pass's duration is the fifth draw. Control: a fraction
    /// that is not 0 draws the direction too (the sixth), and a part with no
    /// cone never does.
    #[test]
    fn a_location_whose_cone_fraction_is_zero_draws_no_direction() {
        let event = |cone| EventDraws { duration: [0.5, 2.0], part_draws: vec![PartDraw::Location { cone }], ..fixed(0.0, 0.0) };
        let second = |seed, cone| Rolls::new(seed, vec![event(cone)], false, 0, true, true, 0.0).passes_to(10.0)[1].duration;
        let nth = |seed, draw: usize| {
            let mut random = Random(seed);
            (1..draw).for_each(|_| { random.next(); });
            random.range(0.5, 2.0)
        };
        // Draws: duration, speed, fraction (3rd), [direction], seed.
        let zero = seed_drawing(0, 3);
        assert_eq!(second(zero, true), nth(zero, 5), "fraction 0: no direction");
        assert_eq!(second(zero, false), nth(zero, 5));
        let some = seed_drawing(0x1234, 3);
        assert_eq!(second(some, true), nth(some, 6), "the control: a direction is drawn");
        assert_eq!(second(some, false), nth(some, 5), "the control: no cone, no direction");
    }

    /// REACH-MCC: Reach's draws multiply the high bits by the `f32` 1/65535
    /// (haloreach.dll 0x18011A850, constant 0x37800080), which differs from
    /// dividing by 65535 in the last bit for 512 of the 65536 states (high
    /// bits 257 is the first), and a seed of fraction 1.0 wraps to 0
    /// (`cvttss2si rax`). Control: the quotient map keeps the quotient and
    /// saturates.
    #[test]
    fn reach_draws_multiply_by_the_inverse_of_65535() {
        let event = EventDraws { duration: [0.0, 1.0], systems: vec![0], ..fixed(0.0, 0.0) };
        let rolls = |seed, map| Rolls::new(seed, vec![event.clone()], false, 0, true, true, 0.0).with_draw_map(map);
        let seed = seed_drawing(257, 1);
        let product = rolls(seed, DrawMap::Product).passes_to(1.0)[0].duration;
        let quotient = rolls(seed, DrawMap::Quotient).passes_to(1.0)[0].duration;
        assert_eq!(product, 257.0 * 1.525_902_2e-5);
        assert_eq!(quotient, 257.0 / 65_535.0);
        assert_ne!(product, quotient, "the control: the two maps differ here");
        let full = seed_drawing(0xFFFF, 2);
        assert_eq!(rolls(full, DrawMap::Product).system_seed(0, 0), Some(0), "1.0 × 2³² wraps to 0");
        assert_eq!(rolls(full, DrawMap::Quotient).system_seed(0, 0), Some(u32::MAX), "the control: saturates");
    }
}
