//! When an effect's events and parts run: their times and the onsets the preview keeps.

use super::rolls::{DrawMap, EventDraws, PartDraw, RolledPass, Rolls};
use super::{FunctionValues, elements, has_flag};
use blam_tags::TagStruct;
use std::sync::Arc;

/// `effect_build_locations`: a location of this name takes the attachment's marker.
pub(super) const REPLACE: &str = "replace";

pub(super) const ONLY_FIRST_PERSON: &str = "only in first person";

pub(super) const ONLY_NONVIOLENT: &str = "nonviolent mode only";

pub(super) const ANYWHERE: &str = "any environment";

pub(super) const AIR: &str = "air only";

/// `_effect_part_type_scale_bit`, by its option's name.
pub(super) const PART_SCALE: &str = "type-specific scale";

pub(super) const DISABLED: &str = "disabled for debugging";

/// `k_maximum_effect_location_markers`.
pub(in crate::app::model_preview) const MOST_MARKERS: usize = 16;

/// `effect_compute_event_runtime_data`'s shortest duration, a tick.
pub(in crate::app::model_preview) const ONE_TICK: f32 = 1.0 / 60.0;

const PARALLEL: &str = "run events in parallel";

/// When an event's delay and duration run, in seconds. A bound the game rolls
/// takes its middle, so that a preview holds still from one load to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct EventTime {
    delay: f32,
    pub(super) duration: f32,
}

impl EventTime {
    fn read(event: TagStruct<'_>, baked: bool) -> Self {
        let delay = event.read_real_bounds("delay bounds");
        let duration = event.read_real_bounds("duration bounds");
        let (delay, duration) = ([delay.lower, delay.upper], [duration.lower, duration.upper]);
        if baked {
            Self::of(delay, duration)
        } else {
            Self::unbaked(delay, duration)
        }
    }

    /// The bake: a duration that can be 0 is a tick, which also flattens a
    /// random one starting at 0.
    pub(super) fn of(delay: [f32; 2], duration: [f32; 2]) -> Self {
        let baked = duration[0] <= 0.0 && duration[1] >= 0.0;
        Self {
            delay: (delay[0] + delay[1]) * 0.5,
            duration: if baked {
                ONE_TICK
            } else {
                (duration[0] + duration[1]) * 0.5
            },
        }
    }

    /// Reach's `fix_events` (the 360's 0x830844c8) is an empty loop: a
    /// duration rolls as authored, and one of 0 ends in the update it began,
    /// the tick it stands for here.
    pub(super) fn unbaked(delay: [f32; 2], duration: [f32; 2]) -> Self {
        let duration = (duration[0] + duration[1]) * 0.5;
        Self {
            delay: (delay[0] + delay[1]) * 0.5,
            duration: if duration > 0.0 { duration } else { ONE_TICK },
        }
    }

    fn length(self) -> f32 {
        self.delay + self.duration
    }

    /// `effect_get_event_status`, `time` into this: the normalized age while
    /// in its duration.
    fn age(self, time: f32) -> Option<f32> {
        if time < self.delay {
            return None;
        }
        // A tick's worth of duration restarts on the tick, and is seen at 0.
        if self.duration <= ONE_TICK {
            return Some(0.0);
        }
        Some(((time - self.delay) / self.duration).min(1.0))
    }
}

/// An effect's events, as `effect_new_looping` runs them: always looping.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct EffectTimes {
    pub(super) events: Vec<EventTime>,
    pub(super) loop_start: usize,
    pub(super) parallel: bool,
    /// Over after one run, as an event's effect is.
    pub(super) once: bool,
    /// Seconds after its onset that it begins: a nested effect is made when
    /// the outer event that names it enters its duration
    /// (`effect_start_event`, Ares `effects.cpp` 5489-5541), and nothing of
    /// it runs before.
    pub(super) offset: f32,
    /// Its passes as the game rolls them from the effect's seed
    /// ([`super::rolls`]), where the game's rules roll them; none keeps
    /// each bound's middle.
    pub(super) rolls: Option<Arc<Rolls>>,
}

impl EffectTimes {
    /// `baked` is the game's `bakes_event_durations`: whether its effect
    /// postprocess turns a duration that can be 0 into a tick.
    pub(in crate::app::model_preview) fn read(effect: TagStruct<'_>, baked: bool) -> Self {
        Self::read_scrubbed(effect, baked, false)
    }

    /// [`Self::read`] of the events a game's scrubber keeps
    /// ([`effect_events`]): `scrubbed` is its `scrubs_disabled`.
    pub(in crate::app::model_preview) fn read_scrubbed(effect: TagStruct<'_>, baked: bool, scrubbed: bool) -> Self {
        Self {
            events: effect_events(effect, scrubbed)
                .iter()
                .map(|event| EventTime::read(*event, baked))
                .collect(),
            loop_start: usize::try_from(effect.read_block_index("loop start event")).unwrap_or(0),
            parallel: has_flag(effect, "flags", PARALLEL),
            once: false,
            offset: 0.0,
            rolls: None,
        }
    }

    /// The same, its passes rolled as the game rolls them (FX-AUDIT,
    /// [`super::rolls`]): from `seed` ([`effect_seed`]), the effect made at
    /// its onset, or for a run that loops a pre-roll before it
    /// (`PRE_ROLL`: the field steps from there), as `effect_new_looping`
    /// made it with its object.
    pub(in crate::app::model_preview) fn rolled(self, effect: TagStruct<'_>, seed: u32, baked: bool) -> Self {
        self.rolled_by(effect, seed, baked, Scrub::default())
    }

    /// [`Self::rolled`] under a game's postprocess rules ([`Scrub`]).
    pub(in crate::app::model_preview) fn rolled_by(mut self, effect: TagStruct<'_>, seed: u32, baked: bool, scrub: Scrub) -> Self {
        let events: Vec<EventDraws> = effect_events(effect, scrub.disabled).iter().map(|event| event_draws(*event, effect, baked, scrub)).collect();
        let loop_start = usize::try_from(effect.read_block_index("loop start event")).unwrap_or(0);
        let reuse_parts = !crate::app::model_preview::common::fields::has_flag_labelled(effect, "flags", &["do not re-use parts when looping"]);
        let origin = if self.once || self.offset > 0.0 { 0.0 } else { -crate::app::model_preview::particles::PRE_ROLL };
        let mut rolls = Rolls::new(seed, events, self.parallel, loop_start, !self.once, reuse_parts, origin).with_draw_map(scrub.draws);
        if scrub.deterministic_parts && must_be_deterministic(effect, scrub) {
            rolls = rolls.with_global_timing(global_seed_stand_in(seed));
        }
        self.rolls = Some(Arc::new(rolls));
        self
    }

    /// The seed the game's `event_create_particle_systems` drew for system
    /// `system` (its index in event `event`'s block) on the event's first
    /// pass, where the passes are rolled.
    pub(in crate::app::model_preview) fn system_seed(&self, event: usize, system: usize) -> Option<u32> {
        self.rolls.as_ref()?.system_seed(event, system)
    }

    /// The rolls, where they time the passes ([`Rolls::varies`]).
    fn timed(&self) -> Option<&Rolls> {
        self.rolls.as_deref().filter(|rolls| rolls.varies())
    }

    /// The rolled pass of `index` holding `time` (into the run), if any.
    fn rolled_pass(rolls: &Rolls, index: usize, time: f32) -> Option<RolledPass> {
        rolls.with_passes_to(time, |passes| passes.iter().rev().find(|pass| pass.event == index && pass.start <= time && time < pass.ends()).copied())
    }

    /// `time` after the onset as a time into this run, none before
    /// [`Self::offset`] brings it on. With no offset the time stands as it
    /// is, before the onset too: a looping run's pre-roll steps it from
    /// before 0, and its events run there as on any other cycle.
    fn since_offset(&self, time: f32) -> Option<f32> {
        if self.offset <= 0.0 {
            return Some(time);
        }
        let time = time - self.offset;
        (time >= 0.0).then_some(time)
    }

    /// Seconds into the run that event `index` begins, its delay over
    /// (`effect_start_event` then `event_generate_parts`): after every
    /// earlier event's delay and duration, or for parallel events its own
    /// delay alone.
    pub(super) fn begins_at(&self, index: usize) -> Option<f32> {
        let event = *self.events.get(index)?;
        Some(self.before(index) + event.delay)
    }

    /// `event_update_time`: event `index`'s age at `time`, or none while
    /// something else runs. Parallel events restart once all have finished.
    /// Otherwise one follows another, returning to the loop start.
    pub(in crate::app::model_preview) fn age(&self, index: usize, time: f32) -> Option<f32> {
        let time = self.since_offset(time)?;
        if let Some(rolls) = self.timed() {
            let pass = Self::rolled_pass(rolls, index, time)?;
            if time < pass.begins() {
                return None;
            }
            return Some(if pass.duration <= ONE_TICK { 0.0 } else { ((time - pass.begins()) / pass.duration).min(1.0) });
        }
        let event = *self.events.get(index)?;
        if self.once && !(0.0..self.once()).contains(&time) {
            return None;
        }
        if self.parallel {
            let cycle = self
                .events
                .iter()
                .map(|event| event.length())
                .fold(0.0, f32::max);
            let time = time.rem_euclid(cycle.max(ONE_TICK));
            return (time < event.length()).then(|| event.age(time)).flatten();
        }
        let first: f32 = self.events.iter().map(|event| event.length()).sum();
        let looped = self.events.get(self.loop_start..).unwrap_or(&self.events);
        let start = if time < first {
            0
        } else {
            self.events.len() - looped.len()
        };
        let cycle: f32 = looped.iter().map(|event| event.length()).sum();
        let mut left = if time < first {
            time
        } else {
            (time - first).rem_euclid(cycle.max(ONE_TICK))
        };
        for (at, candidate) in self.events.iter().enumerate().skip(start) {
            if left < candidate.length() {
                return (at == index).then(|| candidate.age(left)).flatten();
            }
            left -= candidate.length();
        }
        None
    }

    /// Event `index`'s duration in seconds, with the bake of one that can be 0
    /// (a tick) given back as the 0 it stands for.
    pub(in crate::app::model_preview) fn duration(&self, index: usize) -> Option<f32> {
        let event = self.events.get(index)?;
        Some(if event.duration <= ONE_TICK {
            0.0
        } else {
            event.duration
        })
    }

    /// Seconds since `index` began, ended or not, for what outlives its event.
    /// Measured within the pass `age` is in: the first pass of every event,
    /// then the loop from `loop_start`, so the two agree on every cycle;
    /// where the passes are rolled, within the rolled pass.
    pub(in crate::app::model_preview) fn since_begun(
        &self,
        index: usize,
        time: f32,
    ) -> Option<f32> {
        let time = self.since_offset(time)?;
        if let Some(rolls) = self.timed() {
            // The rolled pass of `index` under way (its delay begun), as `age` reads it.
            let begins = rolls.with_passes_to(time, |passes| passes.iter().rev().find(|pass| pass.event == index && pass.start <= time).map(RolledPass::begins))?;
            return (time >= begins).then_some(time - begins);
        }
        let event = *self.events.get(index)?;
        let age = self.pass_time(time) - self.before(index) - event.delay;
        (age >= 0.0).then_some(age)
    }

    /// Seconds into the run of events before `index` begins its slot: none
    /// when they run in parallel.
    fn before(&self, index: usize) -> f32 {
        if self.parallel {
            0.0
        } else {
            self.events
                .iter()
                .take(index)
                .map(|event| event.length())
                .sum()
        }
    }

    /// Where the loop begins, as `age` takes it: an index past the events
    /// loops them all.
    fn loop_from(&self) -> usize {
        if self.loop_start <= self.events.len() {
            self.loop_start
        } else {
            0
        }
    }

    /// The length of what repeats after the first pass: every event's for a
    /// parallel run, those from the loop start for a sequence.
    fn cycle(&self) -> f32 {
        if self.parallel {
            self.once()
        } else {
            self.events[self.loop_from()..]
                .iter()
                .map(|event| event.length())
                .sum()
        }
    }

    /// `time` as a time into the first pass, the walk `age` makes: the first
    /// pass runs every event once, and after it only the events from the
    /// loop start repeat, so a later time maps onto their part of the pass.
    fn pass_time(&self, time: f32) -> f32 {
        let first = self.once();
        if self.once || first <= 0.0 {
            return time;
        }
        if self.parallel {
            return time.rem_euclid(first.max(ONE_TICK));
        }
        if time < first {
            return time;
        }
        let looped_from = first - self.cycle();
        looped_from + (time - first).rem_euclid(self.cycle().max(ONE_TICK))
    }

    /// A run that never ends of itself, for what something else times.
    pub(in crate::app::model_preview) fn lasting() -> Self {
        Self {
            events: vec![EventTime {
                delay: 0.0,
                duration: f32::MAX,
            }],
            loop_start: 0,
            parallel: false,
            once: false,
            offset: 0.0,
            rolls: None,
        }
    }

    /// Events of these `(delay, duration)` bounds, one after another, as
    /// Reach's postprocess leaves them (`reach`) or Halo 3's.
    #[cfg(test)]
    pub(in crate::app::model_preview) fn of_events(
        events: &[([f32; 2], [f32; 2])],
        reach: bool,
    ) -> Self {
        let time = |&(delay, duration): &([f32; 2], [f32; 2])| {
            if reach {
                EventTime::unbaked(delay, duration)
            } else {
                EventTime::of(delay, duration)
            }
        };
        Self {
            events: events.iter().map(time).collect(),
            loop_start: 0,
            parallel: false,
            once: false,
            offset: 0.0,
            rolls: None,
        }
    }

    /// The same events rolled from `seed` as [`Self::rolled`] rolls a tag's
    /// (parallel where `parallel`, parts reused, no skips or systems).
    #[cfg(test)]
    pub(in crate::app::model_preview) fn rolled_events(mut self, events: &[([f32; 2], [f32; 2])], seed: u32, parallel: bool) -> Self {
        let draws = events.iter().map(|&(delay, duration)| EventDraws { delay, duration, skip: 0.0, systems: Vec::new(), part_draws: Vec::new() }).collect();
        self.parallel = parallel;
        let origin = if self.once || self.offset > 0.0 { 0.0 } else { -crate::app::model_preview::particles::PRE_ROLL };
        self.rolls = Some(Arc::new(Rolls::new(seed, draws, parallel, self.loop_start, !self.once, true, origin)));
        self
    }

    #[cfg(test)]
    pub(in crate::app::model_preview) fn read_nothing() -> Self {
        Self {
            events: vec![EventTime::of([0.0, 0.0], [100.0, 100.0])],
            loop_start: 0,
            parallel: false,
            once: false,
            offset: 0.0,
            rolls: None,
        }
    }

    /// Whether a run that does not loop has finished.
    pub(in crate::app::model_preview) fn is_over(&self, time: f32) -> bool {
        self.once && time - self.offset >= self.once()
    }

    /// How long a run that does not loop takes.
    pub(in crate::app::model_preview) fn once(&self) -> f32 {
        if let Some(end) = self.timed().filter(|_| self.once).and_then(Rolls::finished) {
            return end;
        }
        let lengths = self.events.iter().map(|event| event.length());
        if self.parallel {
            lengths.fold(0.0, f32::max)
        } else {
            lengths.sum()
        }
    }

    /// A time inside `index`, if it begins after `from` and by `to`: a step
    /// can be longer than a whole event, and must not pass over it. Half a
    /// tick in, as rounding can put its very start before it. A looping run
    /// begins the event again each cycle (only the events from the loop
    /// start, after the first pass), and any of those onsets counts.
    pub(in crate::app::model_preview) fn begins_within(
        &self,
        index: usize,
        from: f32,
        to: f32,
    ) -> Option<f32> {
        let (from, to) = (from - self.offset, to - self.offset);
        if let Some(rolls) = self.timed() {
            return rolls
                .with_passes_to(to, |passes| {
                    passes
                        .iter()
                        .filter(|pass| pass.event == index)
                        .map(RolledPass::begins)
                        .find(|&begin| from < begin && begin <= to)
                })
                .map(|begin| begin + ONE_TICK * 0.5 + self.offset);
        }
        let begin = self.begins_at(index)?;
        let inside = |begin: f32| {
            (from < begin && begin <= to).then_some(begin + ONE_TICK * 0.5 + self.offset)
        };
        if let Some(found) = inside(begin) {
            return Some(found);
        }
        if self.once {
            return None;
        }
        // An event before the loop start runs in the first pass alone.
        if !self.parallel && index < self.loop_from() {
            return None;
        }
        // Its first repeat is one cycle after its first onset: the rest of
        // the first pass, then the loop up to it again.
        let cycle = self.cycle().max(ONE_TICK);
        let again = begin + cycle;
        if to < again {
            return None;
        }
        // The first onset after `from`.
        let cycles = (((from - again) / cycle).floor() + 1.0).max(0.0);
        inside(again + cycles * cycle)
    }

    /// When `index` first begins, half a tick in as [`Self::begins_within`]
    /// gives it, rolling no further than that pass: a looping rolled run
    /// asked for every onset to the end of time never finishes rolling.
    /// Whether event `index` stays `_event_running_already` after its first
    /// pass where the effect reuses its parts: `effect_set_event` clears the
    /// bit only when the event datum moves to another block index (Ares
    /// `effects.cpp:4084`; Reach's 0x82EAD690), so a parallel effect, a loop
    /// of one event, or an event before the loop start (run once) keeps it.
    pub(in crate::app::model_preview) fn loops_back_to_itself(&self, index: usize) -> bool {
        let loop_from = self.loop_from();
        self.parallel || self.events.len().saturating_sub(loop_from) <= 1 || index < loop_from
    }

    pub(in crate::app::model_preview) fn first_begins(&self, index: usize) -> Option<f32> {
        let begin = match self.timed() {
            Some(rolls) => rolls.first_begin(index)?,
            None => self.begins_at(index)?,
        };
        Some(begin + ONE_TICK * 0.5 + self.offset)
    }

    /// Seconds since `index` began, for what outlasts its normalized age. An
    /// effect that only ticks over has been running all along.
    pub(in crate::app::model_preview) fn elapsed(&self, index: usize, time: f32) -> Option<f32> {
        self.age(index, time)?;
        let time = self.since_offset(time)?;
        if let Some(rolls) = self.timed() {
            return Self::rolled_pass(rolls, index, time).map(|pass| (time - pass.begins()).max(0.0));
        }
        if !self.moves() {
            return Some(time);
        }
        let event = *self.events.get(index)?;
        Some((self.pass_time(time) - self.before(index) - event.delay).max(0.0))
    }

    /// Whether the event's age or its being on changes as time passes.
    pub(in crate::app::model_preview) fn moves(&self) -> bool {
        self.timed().is_some()
            || self.once
            || self.offset > 0.0
            || self.events.len() > 1
            || self
                .events
                .iter()
                .any(|event| event.delay > 0.0 || event.duration > ONE_TICK)
    }
}

/// When each attachment's function last came on: `attachments_update` makes
/// the effect then, so its events run from there. What was on from the first
/// frame has run all along.
///
/// Kept by object, then by name, so the per-frame lookup borrows the name
/// rather than allocating a key every call. Ordered maps, so two fields that
/// hold the same onsets print alike: the gates compare simulations by their
/// printed state.
#[derive(Debug, Clone, Default)]
pub(crate) struct EffectOnsets(
    std::collections::BTreeMap<u8, std::collections::BTreeMap<String, (bool, f32)>>,
);

impl EffectOnsets {
    pub(crate) fn of(
        &mut self,
        object: u8,
        name: &str,
        values: Option<&FunctionValues>,
        time: f32,
    ) -> f32 {
        if name.is_empty() {
            return 0.0;
        }
        let on = values
            .and_then(|values| values.get(name))
            .is_some_and(|value| *value > 0.0);
        let names = self.0.entry(object).or_default();
        if !names.contains_key(name) {
            names.insert(name.to_owned(), (on, 0.0));
        }
        let Some(seen) = names.get_mut(name) else {
            return 0.0;
        };
        if on && !seen.0 {
            seen.1 = time;
        }
        seen.0 = on;
        if seen.1 > time {
            seen.1 = 0.0;
        }
        seen.1
    }
}

/// An effect's random seed as the game makes it: its `fixed random seed`
/// (`user_random`), else `local_random` at its making, which the preview
/// takes from its path (FNV-1a, letter case folded) so a preview repeats.
pub(in crate::app::model_preview) fn effect_seed(effect: TagStruct<'_>, path: &str) -> u32 {
    effect
        .read_int_any("fixed random seed")
        .and_then(|seed| u32::try_from(seed).ok())
        .filter(|seed| *seed != 0)
        .unwrap_or_else(|| play_seed(path))
}

/// A seed of the preview's own for an effect that fixes none: the game takes
/// a fresh one each play; this one is the path's (FNV-1a, letter case
/// folded), so a preview repeats.
pub(in crate::app::model_preview) fn play_seed(path: &str) -> u32 {
    path.bytes().fold(0x811C_9DC5_u32, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    })
}

/// An effect's events as its game's postprocess leaves them. Reach's
/// scrubber deletes an event marked `disabled for debugging`
/// (`s_effect_scrubber::scrub_events`, the 360's 0x830821C8,
/// `tag_block_delete_element`), so those after it move down one and its
/// `loop start event`, which nothing moves, then names the event that took
/// its place (`effect_get_next_event_index` reads it raw, 0x82EB15B0).
/// `scrubbed` is the game's `ParticleRules::scrubs_disabled`; every reader of
/// an effect's events by index takes this list, so the indices agree.
pub(in crate::app::model_preview) fn effect_events(effect: TagStruct<'_>, scrubbed: bool) -> Vec<TagStruct<'_>> {
    elements(effect, "events")
        .into_iter()
        .filter(|event| !(scrubbed && has_flag(*event, "flags", DISABLED)))
        .collect()
}

/// What a game's effect postprocess leaves for the rolls to read.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app::model_preview) struct Scrub {
    /// `ParticleRules::scrubs_disabled`: parts and systems marked `disabled
    /// for debugging` are gone.
    pub(in crate::app::model_preview) disabled: bool,
    /// `ParticleRules::deterministic_parts`.
    pub(in crate::app::model_preview) deterministic_parts: bool,
    /// `ParticleRules::deterministic_lights`.
    pub(in crate::app::model_preview) lights: bool,
    /// `ParticleRules::relocates_unplaced_parts`.
    pub(in crate::app::model_preview) relocates: bool,
    /// How its effect draws turn a state into a number
    /// (`ParticleRules::effect_draws_by_product`).
    pub(in crate::app::model_preview) draws: DrawMap,
}

impl Scrub {
    /// The game's, from its particle rules.
    pub(in crate::app::model_preview) fn of(rules: &crate::app::model_preview::particles::ParticleRules) -> Self {
        Self {
            disabled: rules.scrubs_disabled,
            deterministic_parts: rules.deterministic_parts,
            lights: rules.deterministic_lights,
            relocates: rules.relocates_unplaced_parts,
            draws: if rules.effect_draws_by_product { DrawMap::Product } else { DrawMap::Quotient },
        }
    }

    /// Whether `element` (a part or a system) is still in the effect.
    fn keeps(self, element: TagStruct<'_>) -> bool {
        !(self.disabled && super::parts::part_disabled(element))
    }
}

/// The groups whose parts make an effect deterministic, by their runtime base
/// group: damage, object, character, and in Reach light (`scrub_event_parts`,
/// MCC Reach tool.exe 0x140DD62C0; Halo 3's `effect_validate_event_parts`,
/// MCC tool.exe 0x140A82B20, has no light).
const DETERMINISTIC_GROUPS: [[u8; 4]; 3] = [*b"jpt!", *b"obje", *b"char"];

/// Whether the effect postprocess marks `effect` "must be deterministic"
/// (Reach's flag 0x200: MCC tool.exe `scrub_events` 0x140DD6520 and
/// `scrub_event_parts` 0x140DD62C0; Halo 3's 0x800: `effect_validate_events`
/// 0x140A82D60 and `effect_validate_event_parts` 0x140A82B20): any event with
/// an acceleration, or any part it keeps whose runtime base group (the
/// referenced group's root: a `bloc`, `proj` or `weap` is an `obje`) is one
/// of [`DETERMINISTIC_GROUPS`] (and `ligh` where [`Scrub::lights`]). Both
/// delete a part `disabled for debugging` or with no type first; Halo 3's
/// deletes one with a bad location too, where Reach's moves it. Every event
/// counts, a `disabled for debugging` one too: both mark before deleting it.
pub(super) fn must_be_deterministic(effect: TagStruct<'_>, scrub: Scrub) -> bool {
    let hierarchy = crate::core::group_hierarchy::bundled_group_hierarchy(Some(crate::core::game::GameId::HaloReach));
    let light = u32::from_be_bytes(*b"ligh");
    let deterministic = |group: u32| {
        (scrub.lights && group == light) || DETERMINISTIC_GROUPS.iter().any(|named| hierarchy.is_a(group, u32::from_be_bytes(*named)))
    };
    let locations = elements(effect, "locations").len();
    elements(effect, "events").into_iter().any(|event| {
        !elements(event, "accelerations").is_empty()
            || elements(event, "parts").into_iter().any(|part| {
                !super::parts::part_disabled(part)
                    && (scrub.relocates || usize::try_from(part.read_block_index("location")).is_ok_and(|at| at < locations))
                    && part
                        .read_tag_ref_with_group("type")
                        .is_some_and(|(group, path)| !path.is_empty() && deterministic(group))
            })
    })
}

/// Whether the scrubber keeps a particle system (`scrub_events`, MCC Reach
/// tool.exe 0x140DD6520): it deletes one `disabled for debugging` or invalid
/// (0x140AE4D40: no particle, no emitters; or no location).
fn keeps_system(system: TagStruct<'_>, scrub: Scrub) -> bool {
    scrub.keeps(system)
        && !(scrub.disabled
            && (system.read_tag_ref_with_group("particle").is_none_or(|(_, path)| path.is_empty())
                || elements(system, "emitters").is_empty()
                || system.read_block_index("location") < 0))
}

/// The preview's stand-in for the game's global seed, which a deterministic
/// effect's timing draws come from: one of its own, from the effect's seed.
fn global_seed_stand_in(seed: u32) -> u32 {
    seed.rotate_left(16) ^ 0x9E37_79B9
}

/// Whether `effect_random_translational_velocity` (Ares `effects.cpp:3812`;
/// Reach MCC 0x18011A8D8, the 360's 0x82EB6470) can draw a direction for
/// `part` (one `_random` into the direction table, where the cone fraction
/// drawn × the cone is not 0, [`PartDraw::Location`]). The cone is the
/// tag's: no Reach kit part scales it by `A`/`B scales values` (bit 2).
fn has_cone(part: TagStruct<'_>) -> bool {
    part.read_real("velocity cone angle").unwrap_or(0.0) != 0.0
}

/// What `event` of `effect` draws from the effect's seed ([`super::rolls`]).
pub(super) fn event_draws(event: TagStruct<'_>, effect: TagStruct<'_>, baked: bool, scrub: Scrub) -> EventDraws {
    let bounds = |field: &str| {
        let read = event.read_real_bounds(field);
        [read.lower, read.upper]
    };
    let mut duration = bounds("duration bounds");
    // The postprocess makes a duration that can be 0 a tick: no draw.
    if baked && duration[0] <= 0.0 && duration[1] >= 0.0 {
        duration = [ONE_TICK; 2];
    }
    // A scrubbed system is gone and draws nothing; the rest keep the index
    // the preview reads them by (their block's).
    let systems = elements(event, "particle systems")
        .into_iter()
        .enumerate()
        .filter(|(_, system)| keeps_system(*system, scrub) && super::parts::allowed_by(*system, "environment", "disposition"))
        .map(|(at, _)| at)
        .collect();
    let locations = elements(effect, "locations").len();
    // `event_generate_parts`' draws, at each location (one instance each):
    // an offset sphere's radius each pass; a beam's, contrail's or light
    // volume's velocity and seed on the event's first pass (module doc of
    // `rolls`).
    let drawing = [u32::from_be_bytes(*b"beam"), u32::from_be_bytes(*b"cntl"), u32::from_be_bytes(*b"ltvl")];
    let parts: Vec<(TagStruct<'_>, u32)> = elements(event, "parts")
        .into_iter()
        .filter(|part| scrub.keeps(*part))
        // Reach's scrubber moves a part with no location to one of its own
        // (`super::parts::part_location`); Halo 3's deletes it.
        .filter(|part| scrub.relocates || usize::try_from(part.read_block_index("location")).is_ok_and(|at| at < locations))
        .filter(|part| super::parts::allowed_by(*part, "create in", super::parts::part_violence(*part)))
        .filter_map(|part| part.read_tag_ref_with_group("type").filter(|(_, path)| !path.is_empty()).map(|(group, _)| (part, group)))
        .collect();
    let mut part_draws = Vec::new();
    for (part, group) in &parts {
        if has_flag(*part, "flags", "offset origin away from geometry (lights)") {
            part_draws.push(PartDraw::Radius);
        }
        if drawing.contains(group) {
            part_draws.push(PartDraw::Location { cone: has_cone(*part) });
        }
    }
    EventDraws {
        delay: bounds("delay bounds"),
        duration,
        skip: event.read_real("skip fraction").unwrap_or(0.0),
        systems,
        part_draws,
    }
}
