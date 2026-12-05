//! When an effect's events and parts run: their times and the onsets the preview keeps.

use super::{FunctionValues, elements, has_flag};
use blam_tags::TagStruct;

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
pub(super) const ONE_TICK: f32 = 1.0 / 60.0;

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
}

impl EffectTimes {
    /// `baked` is the game's `bakes_event_durations`: whether its effect
    /// postprocess turns a duration that can be 0 into a tick.
    pub(in crate::app::model_preview) fn read(effect: TagStruct<'_>, baked: bool) -> Self {
        Self {
            events: elements(effect, "events")
                .iter()
                .map(|event| EventTime::read(*event, baked))
                .collect(),
            loop_start: usize::try_from(effect.read_block_index("loop start event")).unwrap_or(0),
            parallel: has_flag(effect, "flags", PARALLEL),
            once: false,
            offset: 0.0,
        }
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
    /// then the loop from `loop_start`, so the two agree on every cycle.
    pub(in crate::app::model_preview) fn since_begun(
        &self,
        index: usize,
        time: f32,
    ) -> Option<f32> {
        let time = self.since_offset(time)?;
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
        }
    }

    #[cfg(test)]
    pub(in crate::app::model_preview) fn read_nothing() -> Self {
        Self {
            events: vec![EventTime::of([0.0, 0.0], [100.0, 100.0])],
            loop_start: 0,
            parallel: false,
            once: false,
            offset: 0.0,
        }
    }

    /// Whether a run that does not loop has finished.
    pub(in crate::app::model_preview) fn is_over(&self, time: f32) -> bool {
        self.once && time - self.offset >= self.once()
    }

    /// How long a run that does not loop takes.
    pub(in crate::app::model_preview) fn once(&self) -> f32 {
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

    /// Seconds since `index` began, for what outlasts its normalized age. An
    /// effect that only ticks over has been running all along.
    pub(in crate::app::model_preview) fn elapsed(&self, index: usize, time: f32) -> Option<f32> {
        self.age(index, time)?;
        let time = self.since_offset(time)?;
        if !self.moves() {
            return Some(time);
        }
        let event = *self.events.get(index)?;
        Some((self.pass_time(time) - self.before(index) - event.delay).max(0.0))
    }

    /// Whether the event's age or its being on changes as time passes.
    pub(in crate::app::model_preview) fn moves(&self) -> bool {
        self.once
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
