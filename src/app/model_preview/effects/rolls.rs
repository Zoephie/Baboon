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
//! `event_generate_parts`' draws (a beam's, contrail's or light volume's
//! location seed and an `offset origin away from geometry` radius, each
//! location). The effect's seed is its `fixed random seed`, else
//! `local_random` at its making: the preview takes the path's seed for that
//! ([`super::effect_seed`]).
//!
//! Sequential events run one after another (looping from `loop start event`,
//! 0 when none, as `effect_new_looping`'s effects all loop); parallel ones
//! all start together, each takes its duration when its delay ends, and all
//! restart once every one has finished (`effect_update_time`). The passes are
//! rolled as far as asked, from the effect's making at `origin`.

use super::times::ONE_TICK;
use crate::app::model_preview::common::random::Random;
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
    /// Draws its parts make each pass.
    pub(in crate::app::model_preview) part_draws: usize,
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

#[derive(Debug)]
struct RollState {
    random: Random,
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
    state: Mutex<RollState>,
}

impl PartialEq for Rolls {
    fn eq(&self, other: &Self) -> bool {
        (self.seed, &self.events, self.parallel, self.loop_start, self.looping, self.reuse_parts, self.origin)
            == (other.seed, &other.events, other.parallel, other.loop_start, other.looping, other.reuse_parts, other.origin)
    }
}

/// `_real_random_range` only where the bounds differ, as `effect_start_event` draws.
fn roll(random: &mut Random, [lower, upper]: [f32; 2]) -> f32 {
    if lower == upper { lower } else { random.range(lower, upper) }
}

/// `event_create_particle_systems`' seed: `effect_real_random_range(0, 1) * UNSIGNED_LONG_MAX`.
fn system_seed(random: &mut Random) -> u32 {
    (random.range(0.0, 1.0) * 4_294_967_295.0) as u32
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
            state: Mutex::new(RollState {
                random: Random(seed),
                passes: Vec::new(),
                system_seeds: vec![Vec::new(); count],
                last: None,
                running_already: vec![false; count],
                next_start: origin,
                done: count == 0,
            }),
        }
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
        let duration = roll(&mut state.random, draws.duration);
        if !state.running_already[event] {
            let seeds: Vec<(usize, u32)> = draws.systems.iter().map(|&system| (system, system_seed(&mut state.random))).collect();
            if state.system_seeds[event].is_empty() {
                state.system_seeds[event] = seeds;
            }
        }
        for _ in 0..draws.part_draws {
            state.random.next();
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
            if skip > 0.0 && state.random.range(0.0, 1.0) < skip {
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
        let delay = roll(&mut state.random, self.events[event].delay);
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
            delays[event] = roll(&mut state.random, self.events[event].delay);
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
        EventDraws { delay: [delay; 2], duration: [duration; 2], skip: 0.0, systems: Vec::new(), part_draws: 0 }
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

    /// On its first pass an event draws its systems' seeds after its delay
    /// and duration; a single looping event runs already after it, so later
    /// passes draw none (a restart). Control: a sequence of two events makes
    /// each new block index draw again.
    #[test]
    fn systems_draw_on_an_events_first_pass_after_its_times() {
        let event = EventDraws { delay: [0.0, 1.0], duration: [1.0, 2.0], skip: 0.0, systems: vec![0, 2], part_draws: 0 };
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
}
