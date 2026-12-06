//! The simulation: runtime particles, emitters and fields, emitting and stepping a fixed step at a time.

use super::super::{SimClock, frame_steps, resume_point};
use super::emitter::{EmissionShape, Emitter, ParticleAxis, ParticleTrigger, emit_from_points};
use super::look::ParticleLook;
use super::movement::turbulence_push;
use super::property::{ParticleState, lod_amount};
use super::rules::{
    MOST_PARTICLES, PRE_ROLL, ParticleController, ParticleUpdate, SEEDS, SYSTEM_SEEDS,
    comes_to_rest, particle_game_time, starting_rotation,
};
use super::shader::{ParticleCorner, ParticleDraw};
use super::system::ParticleSystem;
use super::{
    EffectOnsets, FunctionValues, Gen3StripAt, ViewFrame, clamped_unit, cross, dot, minus,
};
use crate::app::model_preview::common::random::{Random, lcg_step};
use crate::app::model_preview::common::time::TICKS_PER_SECOND;
use crate::app::model_preview::functions::object_value;
use std::sync::Arc;

/// The generators `initialize_particle` draws from: the system's stream
/// (`c_particle_system::real_internal_random_range`, the system's `+44`) and
/// the local one (`get_local_random_seed_address`).
pub(super) enum ShapeDraws<'a> {
    /// One generator for both: Halo 2's and Halo 4's untraced systems, each
    /// emitter on a stream of the preview's own ([`SystemSeeding::Indexed`]).
    Shared(&'a mut Random),
    /// Halo 3's, ODST's and Reach's: every shape up to `custom points`
    /// (Ares `particle_system_definitions.cpp` 186-338; Reach 0x82EE3C98
    /// cases 0-11) and a particle model's axis draw from the system's stream,
    /// in between its particles' seeds; Reach's `cube`, `cylinder`, `plane` and
    /// the radius of an `unweighted line` draw from the local generator,
    /// which the emitter's own stream stands in for (MCC's is the same
    /// generator as [`Random`]).
    Split {
        system: &'a mut Random,
        local: &'a mut Random,
    },
}

impl<'a> ShapeDraws<'a> {
    /// A system's: split where its seeds are `streamed`, else the emitter's
    /// own `local` for both.
    pub(super) fn of(streamed: bool, system: &'a mut Random, local: &'a mut Random) -> Self {
        if streamed {
            Self::Split { system, local }
        } else {
            Self::Shared(local)
        }
    }
}

impl<'a> From<&'a mut Random> for ShapeDraws<'a> {
    fn from(random: &'a mut Random) -> Self {
        Self::Shared(random)
    }
}

impl ShapeDraws<'_> {
    /// `real_internal_random_range`'s generator.
    pub(super) fn system(&mut self) -> &mut Random {
        match self {
            Self::Shared(random) | Self::Split { system: random, .. } => random,
        }
    }

    /// `get_local_random_seed_address`'s.
    fn local(&mut self) -> &mut Random {
        match self {
            Self::Shared(random) | Self::Split { local: random, .. } => random,
        }
    }
}

/// `initialize_particle`: where a shape puts a particle and which way it goes,
/// each shape drawing what Ares' (and Reach's) draws, in its order. With
/// `volume_random` (`volume emitter particle velocities are random`) Reach's
/// volumes head any way, not outward. An attached effect has no impact, so
/// the impact shapes spread over nothing, but still make their draws.
pub(super) fn emit<'a>(
    shape: EmissionShape,
    radius: f32,
    angle_degrees: f32,
    volume_random: bool,
    draws: impl Into<ShapeDraws<'a>>,
) -> ([f32; 3], [f32; 3]) {
    let mut draws = draws.into();
    let angle = angle_degrees.to_radians();
    let spread = |turn: f32, cone: f32| {
        let (sin_turn, cos_turn) = turn.sin_cos();
        let (sin, cos) = cone.sin_cos();
        [cos, sin_turn * sin, cos_turn * sin]
    };
    let around = |turn: f32| {
        let (sin, cos) = turn.sin_cos();
        [0.0, sin, cos]
    };
    let turn = |draws: &mut ShapeDraws<'_>| draws.system().range(0.0, std::f32::consts::TAU);
    match shape {
        EmissionShape::Sprayer => {
            let turn = turn(&mut draws);
            ([0.0; 3], spread(turn, draws.system().range(0.0, angle)))
        }
        EmissionShape::Disc => {
            let out = around(turn(&mut draws));
            (out.map(|axis| axis * radius), out)
        }
        EmissionShape::Globe => {
            let out = draws.system().direction();
            (out.map(|axis| axis * radius), out)
        }
        EmissionShape::Implode => {
            let out = draws.system().direction();
            (out.map(|axis| axis * radius), out.map(|axis| -axis))
        }
        EmissionShape::Tube => {
            let turn = turn(&mut draws);
            (around(turn).map(|axis| axis * radius), spread(turn, angle))
        }
        EmissionShape::Halo => {
            let turn = turn(&mut draws);
            let velocity = spread(turn, draws.system().range(0.0, angle));
            (draws.system().direction().map(|axis| axis * radius), velocity)
        }
        EmissionShape::Debris => (
            around(turn(&mut draws)).map(|axis| axis * radius),
            [0.0, 0.0, 1.0],
        ),
        EmissionShape::Line | EmissionShape::UnweightedLine => {
            let turn = turn(&mut draws);
            let cone = draws.system().range(0.0, angle);
            let along = if shape == EmissionShape::Line {
                draws.system()
            } else {
                draws.local()
            };
            ([0.0, along.range(-radius, radius), 0.0], spread(turn, cone))
        }
        EmissionShape::Cube => {
            let local = draws.local();
            // Drawn z, y, x.
            let [z, y, x] = [(); 3].map(|_| local.range(-radius, radius));
            let place = [x, y, z];
            (place, volume_heading(volume_random, place, local))
        }
        EmissionShape::Cylinder => {
            let local = draws.local();
            // Two units long whatever the radius; `axis scale` stretches it.
            let along = local.range(-1.0, 1.0);
            let (sin, cos) = local.range(0.0, std::f32::consts::TAU).sin_cos();
            let out = local.range(0.0, 1.0) * radius;
            let place = [along, out * sin, out * cos];
            (place, volume_heading(volume_random, place, local))
        }
        EmissionShape::Plane => {
            let local = draws.local();
            ([(); 3].map(|_| local.range(-1.0, 1.0) * radius), [1.0, 0.0, 0.0])
        }
        EmissionShape::ImpactContour => {
            // `internal_random() & 1`: the low bit of the raw word picks the
            // side, then the sign; the impact's size spreads along the other.
            let system = draws.system();
            let vertical = system.bits() & 1 == 0;
            let sign = if system.bits() & 1 != 0 { -1.0 } else { 1.0 };
            // The spread along the impact, which has no size.
            system.next();
            let side = angle.sin() * sign;
            (
                [0.0; 3],
                if vertical {
                    [angle.cos(), side, 0.0]
                } else {
                    [angle.cos(), 0.0, side]
                },
            )
        }
        EmissionShape::ImpactArea => {
            let turn = turn(&mut draws);
            let system = draws.system();
            // The spread across the impact, which has no size.
            system.next();
            system.next();
            ([0.0; 3], spread(turn, angle))
        }
        EmissionShape::Breakable | EmissionShape::CustomPoints => ([0.0; 3], [0.0; 3]),
    }
}

/// A Reach volume's heading, normalized later: out from its centre, or with
/// `volume_random` any way at all.
fn volume_heading(volume_random: bool, place: [f32; 3], random: &mut Random) -> [f32; 3] {
    if volume_random {
        [(); 3].map(|_| random.range(-1.0, 1.0))
    } else {
        place
    }
}

/// Reach's emitter `axis scale`, which tool's postprocess makes ones when it
/// is all nothing.
pub(super) fn later_axis_scale(raw: [f32; 3]) -> [f32; 3] {
    if raw == [0.0; 3] { [1.0; 3] } else { raw }
}

/// Particles that ended: each one's id, position and velocity.
pub(super) type ParticleEnds = Vec<(u64, [f32; 3], [f32; 3])>;

/// The ground a step collides with: its plane (normal and offset), whether a particle
/// dies on it, and where the hits go.
pub(super) type Ground<'a> = (([f32; 3], f32), bool, &'a mut ParticleEnds);

/// Where a step's deaths go, and whether a particle that comes to rest dies
/// (`dies at rest`) as well as one that outlives its lifespan.
pub(super) struct ParticleDeaths<'a> {
    pub(super) ended: &'a mut ParticleEnds,
    pub(super) dies_at_rest: bool,
}

/// Where a pulse's births go, and the emitter's index among its system's,
/// which every id it makes carries.
pub(super) struct Births<'a> {
    pub(super) started: &'a mut Vec<ParticleEvent>,
    pub(super) at: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Particle {
    /// Unique among its emitter's, for what follows it.
    pub(super) id: u64,
    /// In contact, so that a collision's attachments play once.
    pub(super) colliding: bool,
    /// Touched a surface it could stand on this step.
    pub(super) landed: bool,
    /// Slow enough on one to have stopped for good.
    pub(super) resting: bool,
    /// Not yet through an update: the card's first after a spawn moves nothing.
    pub(super) spawned_this_frame: bool,
    /// Moved from the processor to the card when it came to rest.
    pub(super) on_card: bool,
    pub(super) axis: [f32; 3],
    pub(super) age: f32,
    pub(super) inverse_lifespan: f32,
    pub(super) position: [f32; 3],
    pub(super) velocity: [f32; 3],
    pub(super) rotation: f32,
    pub(super) rotation_rate: f32,
    pub(super) frame: f32,
    pub(super) frame_rate: f32,
    pub(super) seeds: [f32; SEEDS],
    pub(super) emission_time: f32,
    pub(super) flip: [bool; 3],
    /// Which of the look's `sequences` it draws.
    pub(super) sequence: usize,
    pub(super) system_seeds: [f32; SYSTEM_SEEDS],
}

#[derive(Debug, Clone)]
pub(super) struct RunningEmitter {
    pub(super) particles: Vec<Particle>,
    made: u64,
    accumulator: f32,
    started: bool,
    /// Where it was a step ago, for what it spawns on the way.
    previous: Option<[f32; 3]>,
    random: Random,
    /// `c_particle_system::get_random_seed`: picked once as the system is
    /// made and shared by all its emitters.
    pub(super) system_seeds: [f32; SYSTEM_SEEDS],
}

/// Everything in flight on a preview.
#[derive(Debug, Default)]
pub(crate) struct ParticleField {
    clock: SimClock,
    /// The systems it last ran, held so a list swapped for another of the
    /// same length still starts afresh rather than running the old emitters.
    systems: Vec<Arc<ParticleSystem>>,
    /// Per system, per emitter.
    pub(super) running: Vec<Vec<RunningEmitter>>,
    /// Per system, the system's own random stream its particles' seeds come
    /// from (see [`SystemSeeding`]); a later location's goes unused.
    streams: Vec<Random>,
    /// Per system, whose of `streams` it draws from ([`stream_owners`]).
    stream_of: Vec<usize>,
    /// Per system, what particles have started of it.
    pub(super) instances: Vec<Vec<ChildInstance>>,
    /// Per system, where the particles something follows are.
    tracks: Vec<Vec<ParticleTrack>>,
}

/// Where a live particle is, for what is attached to it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParticleTrack {
    pub(crate) id: u64,
    pub(crate) place: [f32; 3],
    velocity: [f32; 3],
}

/// `effect_new_attached_from_particle`: one run of a system, attached to a
/// particle while that lasts. A death's has no particle left to follow.
#[derive(Debug, Clone)]
pub(super) struct ChildInstance {
    follows: Option<u64>,
    parent: usize,
    pub(super) origin: [f32; 3],
    pub(super) axes: [[f32; 3]; 3],
    pub(super) start: f32,
    pub(super) running: Vec<RunningEmitter>,
    /// The effect A scale it was made with.
    effect_a: f32,
    /// Halo 2's carried systems: the lifespan of the particle that made it,
    /// over which its age runs to 1, and then it emits no more.
    lifetime: Option<f32>,
    /// The run's own system stream (see [`SystemSeeding`]).
    stream: Random,
    /// What its stream is set to each step, under `use synchronized random seed`.
    synchronized: Option<Synchronized>,
}

impl ChildInstance {
    /// What the run reads in place of its system's effect A and age.
    pub(super) fn terms(&self) -> RunTerms {
        RunTerms {
            effect_a: self.effect_a,
            lifetime: self.lifetime,
        }
    }
}

/// `particle_block.h`'s limit on systems.
const MOST_INSTANCES: usize = 320;

/// How a system's random seeds are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum SystemSeeding {
    /// Halo 2's and Halo 4's, untraced: the preview's own, each emitter on a
    /// stream of its own.
    Indexed,
    /// Halo 3's, ODST's and Reach's (`c_particle_system::create`, Ares
    /// `particle_system.cpp` 381-386; Reach 0x82ece4d0): one stream per
    /// system from `system_seed`, which `event_create_particle_systems` draws
    /// from the effect's own stream ([`system_seed_from`]). The system's four
    /// seeds are its first four draws, each location's seed the next draw
    /// (`add_particle_location`; this is its `location`th), and every
    /// particle's seeds come after, in emission order across all its
    /// emitters (`particle_emitter.cpp` 633-635). The system's `locations`
    /// share the one stream (`add_particle_location` draws each location's
    /// byte from it, and `c_particle_system::pulse` runs every location
    /// against it), so the particles' draws come after all their bytes.
    /// `synchronized` is Reach's `use synchronized random seed`, with its
    /// effect's synchronized value (see [`Synchronized`]).
    Stream {
        system_seed: u32,
        location: u32,
        locations: u32,
        synchronized: Option<Synchronized>,
    },
    /// A child system's [`Self::Stream`], seeded anew by each run that makes
    /// it from the run's own play; `synchronized` as for [`Self::Stream`],
    /// with the run's own value.
    StreamPerRun { synchronized: bool },
}

/// Reach's `use synchronized random seed` (system flag 13; `create` sets
/// the system's flag `0x200` from it): `synchronize_random_seed_if_required`
/// (the 360's 0x82ED0A98), at the top of every `c_particle_system::pulse` and
/// `effect_update_particle_system`, sets the system's stream to its effect's
/// synchronized value (`effect_get_synchronized_random_value`, the effect's
/// `+152`) plus `game_time_get()`, so every system of the effect draws the
/// same randoms on the same tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) struct Synchronized(pub(in crate::app::model_preview) u32);

impl Synchronized {
    /// A stand-in for the effect's synchronized value, which the game takes
    /// from what it keeps in step across the network: one of the preview's
    /// own per effect, from the effect's `seed`, apart from the effect's
    /// stream so the systems' seeds are as they were.
    pub(in crate::app::model_preview) fn of_effect(seed: u32) -> Self {
        Self(lcg_step(seed.rotate_left(16) ^ 0x5EED_5EED))
    }

    /// The system's stream as `synchronize_random_seed_if_required` sets it
    /// at `time`.
    pub(super) fn stream_at(self, time: f32) -> Random {
        Random(self.0.wrapping_add((time * TICKS_PER_SECOND).max(0.0) as u32))
    }
}

/// `(u32)(effect_real_random_range(effect seed, 0, 1) * 4294967295.0f)`:
/// a system's seed, drawn from its effect's stream.
pub(in crate::app::model_preview) fn system_seed_from(effect: &mut Random) -> u32 {
    (effect.range(0.0, 1.0) * 4_294_967_295.0) as u32
}

/// A system stream's four system seeds, the `location`th location's seed (a
/// byte, `(u8)(long)(draw * 65535)`, read over 255), and the stream after
/// them, from which the particles draw.
pub(in crate::app::model_preview) fn system_stream(
    system_seed: u32,
    location: u32,
) -> ([f32; SYSTEM_SEEDS], f32, Random) {
    let mut stream = Random(system_seed);
    let seeds = std::array::from_fn(|_| stream.next());
    let mut location_seed = 0.0;
    for _ in 0..=location {
        location_seed = f32::from((stream.next() * 65_535.0) as i64 as u8) / 255.0;
    }
    (seeds, location_seed, stream)
}

/// A location's emitters fresh, and the system stream they share. `seed`
/// is the preview's own play of it: a system's index, or a child run's.
fn fresh_emitters(system: &ParticleSystem, seed: u32) -> (Vec<RunningEmitter>, Random) {
    let (system_seeds, stream) = match system.seeding {
        SystemSeeding::Indexed => (
            std::array::from_fn(|at| Random(at as u32 + 1 + seed / 7).next()),
            Random(seed),
        ),
        // The stream goes on past every location's byte; only the first
        // location's is kept ([`stream_owners`]).
        SystemSeeding::Stream {
            system_seed,
            locations,
            ..
        } => {
            let (seeds, _, stream) = system_stream(system_seed, locations.max(1) - 1);
            (seeds, stream)
        }
        SystemSeeding::StreamPerRun { .. } => {
            let system_seed = system_seed_from(&mut Random(seed));
            let (seeds, _, stream) = system_stream(system_seed, 0);
            (seeds, stream)
        }
    };
    let emitters = system.emitters.iter().enumerate();
    let emitters = emitters
        .map(|(index, _)| RunningEmitter {
            particles: Vec::new(),
            made: 0,
            accumulator: 0.0,
            started: false,
            previous: None,
            // What `initialize_particle` draws from the local generator
            // (shapes, mirrors, axes) stays each emitter's.
            random: Random(seed.wrapping_mul(977) ^ (index as u32).wrapping_mul(131)),
            system_seeds,
        })
        .collect();
    (emitters, stream)
}

/// Per system, which system's stream it draws from: its own, or for a later
/// location of a streamed system, the first location's ([`SystemSeeding::Stream`]).
/// A system's locations are read one after another, sharing its look.
pub(super) fn stream_owners(systems: &[Arc<ParticleSystem>]) -> Vec<usize> {
    let first_location = |system: &ParticleSystem| match system.seeding {
        SystemSeeding::Stream {
            system_seed,
            location,
            ..
        } => Some((system_seed, location)),
        _ => None,
    };
    systems
        .iter()
        .enumerate()
        .map(|(at, system)| match first_location(system) {
            Some((system_seed, location)) if location > 0 => systems[..at]
                .iter()
                .rposition(|first| {
                    first_location(first) == Some((system_seed, 0))
                        && Arc::ptr_eq(&first.look, &system.look)
                })
                .unwrap_or(at),
            _ => at,
        })
        .collect()
}

/// A child run's synchronized value, where its system has one: a run is an
/// effect of its own, so its value is its own play's.
fn run_synchronized(system: &ParticleSystem, seed: u32) -> Option<Synchronized> {
    matches!(system.seeding, SystemSeeding::StreamPerRun { synchronized: true })
        .then(|| Synchronized::of_effect(seed))
}

/// A location's axes, looking along what a particle was doing.
pub(super) fn axes_along(forward: [f32; 3]) -> [[f32; 3]; 3] {
    let forward = if dot(forward, forward) > 0.0 {
        clamped_unit(forward)
    } else {
        [1.0, 0.0, 0.0]
    };
    let reference = if forward[2].abs() < 0.99 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let left = clamped_unit(cross(reference, forward));
    [forward, left, cross(forward, left)]
}

/// A particle's birth, death or hit: its id, place and velocity.
type ParticleEvent = (u64, [f32; 3], [f32; 3]);

/// One step of a location: how long it is (`dt`), and the height of the
/// ground its particles land on.
#[derive(Clone, Copy)]
struct LocationStep {
    dt: f32,
    ground: f32,
}

/// One step of one location, `step.dt` long, returning what its particles
/// started and ended.
fn step_location(
    system: &ParticleSystem,
    (emitters, stream): (&mut [RunningEmitter], &mut Random),
    (state, rest): (Option<ParticleState>, ParticleState),
    (origin, axes): ([f32; 3], [[f32; 3]; 3]),
    step: LocationStep,
    (births, deaths, hits): (
        &mut Vec<ParticleEvent>,
        &mut Vec<ParticleEvent>,
        &mut Vec<ParticleEvent>,
    ),
    tracks: &mut Vec<ParticleTrack>,
) {
    let LocationStep { dt, ground } = step;
    tracks.clear();
    for (at, (emitter, running)) in system.emitters.iter().zip(emitters).enumerate() {
        // The system's seeds are known before its frame is placed, so a
        // `relative direction` or `translational offset` that reads them
        // sees them, as the births and steps below do.
        let state = state.map(|state| ParticleState {
            system_seeds: running.system_seeds,
            ..state
        });
        // What was made outlives its event, and goes on falling and landing,
        // by the location's `rest` (`resting_state`), with the same seeds.
        let rest = ParticleState {
            system_seeds: running.system_seeds,
            ..rest
        };
        let frame = emitter_frame(emitter, origin, axes, state.as_ref().unwrap_or(&rest));
        let home = if system.world { origin } else { [0.0; 3] };
        // Deaths and hits are reported where the particle lived: for a local
        // system, in this emitter's frame. They leave here in world space,
        // as births already do, so a child effect starts where they were.
        let (deaths_from, hits_from) = (deaths.len(), hits.len());
        // The ground, in whichever frame the particles live.
        let plane = if system.world {
            ([0.0, 0.0, 1.0], -ground)
        } else {
            (
                std::array::from_fn(|row| frame.1[row][2]),
                frame.0[2] - ground,
            )
        };
        if let Some(state) = state {
            emitter.pulse(
                system,
                state,
                (running, &mut *stream),
                dt,
                frame,
                Births {
                    started: births,
                    at,
                },
            );
            let ground = Some((plane, system.look.dies_on_ground, &mut *hits));
            emitter.step(
                state,
                &mut running.particles,
                dt,
                home,
                ParticleDeaths {
                    ended: deaths,
                    dies_at_rest: system.look.dies_at_rest,
                },
                ground,
            );
        } else {
            // The next run of its event is a new location's, with its burst.
            running.started = false;
            running.previous = None;
            let ground = Some((plane, system.look.dies_on_ground, &mut *hits));
            emitter.step(
                rest,
                &mut running.particles,
                dt,
                home,
                ParticleDeaths {
                    ended: deaths,
                    dies_at_rest: system.look.dies_at_rest,
                },
                ground,
            );
        }
        if !system.world {
            let (offset, turned) = frame;
            let to_world = |vector: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|axis| (0..3).map(|row| turned[row][axis] * vector[row]).sum())
            };
            for (_, place, velocity) in deaths[deaths_from..].iter_mut().chain(&mut hits[hits_from..]) {
                let moved = to_world(*place);
                *place = std::array::from_fn(|axis| offset[axis] + moved[axis]);
                *velocity = to_world(*velocity);
            }
        }
        if !(system.attached.is_empty() && system.carried.is_empty()) {
            let (offset, turned) = frame;
            let to_world = |vector: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|axis| (0..3).map(|row| turned[row][axis] * vector[row]).sum())
            };
            tracks.extend(running.particles.iter().map(|particle| {
                let (place, velocity) = if system.world {
                    (particle.position, particle.velocity)
                } else {
                    let moved = to_world(particle.position);
                    (
                        std::array::from_fn(|axis| offset[axis] + moved[axis]),
                        to_world(particle.velocity),
                    )
                };
                ParticleTrack {
                    id: particle.id,
                    place,
                    velocity,
                }
            }));
        }
    }
}

/// The states of a system this step, or none while it should not emit.
pub(super) fn system_state(
    system: &ParticleSystem,
    values: Option<&FunctionValues>,
    time: f32,
    since: f32,
) -> Option<ParticleState> {
    // The object's own function lookup, so `one` reads full here as it does
    // for the cheap emitters and the evaluator.
    let effect_a = object_value(values, &system.scale_by);
    if effect_a <= 0.0 {
        return None;
    }
    Some(ParticleState {
        system_age: system.times.age(system.event, since)?,
        game_time: particle_game_time(system.look.later_look, time),
        effect_a,
        effect_b: object_value(values, &system.secondary_by),
        location_seed: system.location_seed,
        ..Default::default()
    })
}

/// What a child run reads in place of its system's own effect A and age: the
/// effect A it was made with (a death's or hit's `(speed - 0.5)` under
/// `death_scaled_by_speed`, or the parent's for a carried run), and for a
/// carried run the lifespan of the particle that made it, over which its age
/// runs to 1. Halo 2's one evaluator (`sub_5DE890`) reads these off the run's
/// own effect for the update and the draw alike.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RunTerms {
    pub(super) effect_a: f32,
    pub(super) lifetime: Option<f32>,
}

impl RunTerms {
    /// The run's age `since` it began: by its lifetime where it has one,
    /// held at 1 once that is over, or `otherwise` (its event's).
    fn system_age(self, since: f32, otherwise: f32) -> f32 {
        self.lifetime
            .map_or(otherwise, |lifetime| (since / lifetime).min(1.0))
    }
}

/// The state a location reads whether or not it emits, the one the update
/// steps live particles by once emission stops and the draw reads: Halo 2's
/// evaluator (`sub_5DE890`) reads `location random` and `system lod` off the
/// location and the effect scales off the owning effect whatever the
/// emission does, so nothing here drops to 0 when the event ends. `since` is
/// the time since the location's onset; `run` is a child run's own terms.
pub(super) fn resting_state(
    system: &ParticleSystem,
    values: Option<&FunctionValues>,
    run: Option<RunTerms>,
    (origin, eye): ([f32; 3], [f32; 3]),
    time: f32,
    since: f32,
) -> ParticleState {
    let event_age = system.times.age(system.event, since).unwrap_or(1.0);
    let away = minus(origin, eye);
    ParticleState {
        system_age: run.map_or(event_age, |run| run.system_age(since, event_age)),
        game_time: particle_game_time(system.look.later_look, time),
        effect_a: run.map_or_else(|| object_value(values, &system.scale_by), |run| run.effect_a),
        effect_b: object_value(values, &system.secondary_by),
        location_seed: system.location_seed,
        lod: lod_amount(system.lod, dot(away, away).sqrt()),
        ..Default::default()
    }
}

/// `calc_lod_amount` from the camera. Nothing pulses at none.
fn with_lod(
    system: &ParticleSystem,
    state: Option<ParticleState>,
    origin: [f32; 3],
    eye: [f32; 3],
) -> Option<ParticleState> {
    let away = minus(origin, eye);
    let lod = lod_amount(system.lod, dot(away, away).sqrt());
    state
        .filter(|_| lod > 0.0)
        .map(|state| ParticleState { lod, ..state })
}

/// `system_state` for a step `dt` long ending at `time`, and for an event that
/// came and went within it: a frame can hold more than one of the game's
/// ticks, and its one-tick events are many.
fn system_state_stepped(
    system: &ParticleSystem,
    values: Option<&FunctionValues>,
    time: f32,
    dt: f32,
    onset: f32,
) -> Option<ParticleState> {
    let since = time - onset;
    system_state(system, values, time, since).or_else(|| {
        let inside = system
            .times
            .begins_within(system.event, since - dt, since)?;
        system_state(system, values, time, inside)
    })
}

/// A particle's id within its system: how many its emitter has made, over
/// the emitter's place in the system. Sixteen bits keep the emitters of any
/// system the tags can hold apart, so followers and carried lifetimes find
/// their own particle.
pub(super) fn particle_id(made: u64, emitter: usize) -> u64 {
    debug_assert!(emitter <= 0xFFFF, "emitter {emitter} past the id's 16 bits");
    made << 16 | (emitter as u64 & 0xFFFF)
}

impl Emitter {
    /// `initialize_particle`'s shape, then each axis of the place by `axis
    /// scale` (Reach's, after every shape; ones elsewhere).
    pub(super) fn emitted<'a>(
        &self,
        radius: f32,
        angle: f32,
        draws: impl Into<ShapeDraws<'a>>,
    ) -> ([f32; 3], [f32; 3]) {
        let mut draws = draws.into();
        let (position, velocity) = if self.shape == EmissionShape::CustomPoints {
            emit_from_points(&self.points, radius, angle, draws.system())
        } else {
            emit(self.shape, radius, angle, self.volume_random, draws)
        };
        (
            std::array::from_fn(|axis| position[axis] * self.axis_scale[axis]),
            velocity,
        )
    }

    /// `c_particle_emitter::pulse` and `spawn_particle`.
    fn pulse(
        &self,
        system: &ParticleSystem,
        state: ParticleState,
        (running, stream): (&mut RunningEmitter, &mut Random),
        dt: f32,
        frame: ([f32; 3], [[f32; 3]; 3]),
        births: Births<'_>,
    ) {
        let (look, world): (&ParticleLook, bool) = (&system.look, system.world);
        let Births { started, at } = births;
        // `c_particle_emitter::pulse`: spread through the step, not bunched at its end.
        running.accumulator = running.accumulator.fract();
        if !running.started {
            running.started = true;
            running.accumulator += self.starting.scalar(&state);
        }
        if !self.one_at_a_time || running.particles.is_empty() {
            running.accumulator += self.rate.scalar(&state) * dt;
        }
        let most = self.most.scalar(&state);
        if most > 0.0 {
            running.accumulator = running
                .accumulator
                .min(most - running.particles.len() as f32);
        }
        let (offset, turned) = frame;
        let previous = running.previous.unwrap_or(offset);
        running.previous = Some(offset);
        let count = (running.accumulator + self.spawn_slack).max(0.0).floor();
        let between = if count >= 1.0 {
            running.accumulator.recip()
        } else {
            0.0
        };
        // Each one spent comes off what is owed, which can leave it a hair
        // under nothing for the next pulse.
        running.accumulator -= count;
        for birth in 0..count as usize {
            if running.particles.len() >= MOST_PARTICLES {
                break;
            }
            let along = if self.bunched {
                1.0
            } else {
                birth as f32 * between
            };
            let random = &mut running.random;
            let streamed = system.seeding != SystemSeeding::Indexed;
            // A particle's eight seeds: from the system's stream where the
            // game keeps one, else the emitter's own.
            let seeds: [f32; SEEDS] = if streamed {
                std::array::from_fn(|_| stream.next())
            } else {
                std::array::from_fn(|_| random.next())
            };

            let particle_state = ParticleState {
                seeds,
                emission_time: state.system_age,
                ..state
            };
            let (radius, angle) = (
                self.radius.scalar(&particle_state),
                self.angle.scalar(&particle_state),
            );
            let (position, mut velocity) = self.emitted(
                radius,
                angle,
                ShapeDraws::of(streamed, &mut *stream, &mut *random),
            );
            let length = (velocity[0].powi(2) + velocity[1].powi(2) + velocity[2].powi(2))
                .sqrt()
                .max(1e-6);
            let speed = self.speed.scalar(&particle_state);
            let speed = if speed == 0.0 && look.still_moves {
                0.001
            } else {
                speed
            };
            velocity = velocity.map(|axis| axis / length * speed);
            let to_world = |vector: [f32; 3]| -> [f32; 3] {
                std::array::from_fn(|axis| (0..3).map(|at| turned[at][axis] * vector[at]).sum())
            };
            let placed = {
                let moved = to_world(position);
                std::array::from_fn(|axis| {
                    previous[axis] + (offset[axis] - previous[axis]) * along + moved[axis]
                })
            };
            running.made += 1;
            let id = particle_id(running.made, at);
            started.push((id, placed, to_world(velocity)));
            let ahead = (1.0 - along) * dt;
            let (position, velocity) = if world {
                (placed, to_world(velocity))
            } else {
                (
                    std::array::from_fn(|axis| position[axis] + velocity[axis] * ahead),
                    velocity,
                )
            };
            let inverse_lifespan = 1.0 / self.lifespan.scalar(&particle_state).max(0.01);
            let mut flip = [
                random.next() >= 0.5,
                random.next() >= 0.5,
                random.next() >= 0.5,
            ];
            // One random word gives both: `& 1` mirrors v, `% count` the
            // sequence. The raw word (`_random`), never 65536.
            let sequence = if look.sequences.is_empty() {
                0
            } else {
                let word = random.bits() as usize;
                flip[1] = word & 1 != 0;
                word % look.sequences.len()
            };
            // Only a particle model turns about an axis of its own, and only
            // it draws one (`get_particle_is_particle_model`, which tool's
            // postprocess sets for a model with a mesh).
            let axis = if look.model.is_some() {
                self.axis.pick(
                    self.reference_axis,
                    self.axis_angle.scalar(&particle_state),
                    ShapeDraws::of(streamed, &mut *stream, &mut *random).system(),
                )
            } else {
                ParticleAxis::Constant.pick(self.reference_axis, 0.0, random)
            };
            running.particles.push(Particle {
                id,
                colliding: false,
                landed: false,
                resting: false,
                spawned_this_frame: true,
                on_card: false,
                axis,
                age: if self.bunched {
                    0.0
                } else {
                    along * dt * inverse_lifespan
                },
                inverse_lifespan,
                position,
                velocity,
                rotation: starting_rotation(
                    look.random_rotation,
                    look.vertical
                        && look
                            .material
                            .as_ref()
                            .is_some_and(|material| material.turns_vertical_a_quarter()),
                    || random.next(),
                ),
                rotation_rate: self.rotation_rate.scalar(&particle_state),
                frame: 0.0,
                frame_rate: look.rate.scalar(&particle_state),
                seeds,
                emission_time: state.system_age,
                flip,
                sequence,
                system_seeds: state.system_seeds,
            });
        }
    }

    /// `update_particle_state`, a step at a time.
    pub(super) fn step(
        &self,
        state: ParticleState,
        particles: &mut Vec<Particle>,
        dt: f32,
        home: [f32; 3],
        deaths: ParticleDeaths<'_>,
        ground: Option<Ground<'_>>,
    ) {
        let ParticleDeaths {
            ended,
            dies_at_rest,
        } = deaths;
        if self.update == ParticleUpdate::Gpu {
            return self.step_on_card(state, particles, dt, ended);
        }
        let mut ground = ground;
        for controller in &self.controllers {
            match controller {
                ParticleController::Flock => {
                    if let Some(flock) = &self.flock {
                        flock.update(particles, state, home, dt);
                    }
                }
                ParticleController::Collider => {
                    if let (Some(collider), Some((plane, dies, hits))) =
                        (&self.collider, ground.as_mut())
                    {
                        collider.update(particles, state, *plane, *dies, hits, dt);
                    }
                }
                ParticleController::Physics => {
                    if let Some(physics) = &self.physics {
                        physics.update(particles, state, dt);
                    }
                }
            }
        }
        // `c_particle_emitter::frame_advance`. The processor's turbulence
        // (`update_particles_turbulence`, the 360's 0x82EE0D80) does nothing;
        // what is on the card has the card's.
        let turbulence = self
            .turbulence
            .as_ref()
            .map(|turbulence| turbulence.xform(&state));
        particles.retain_mut(|particle| {
            if particle.on_card {
                // `set_shader_update_state` gives a processor emitter's no physics.
                return self.card_frame(particle, state, dt, [0.0; 3], turbulence, ended);
            }
            // A persistent emitter's ages wrap, so one at 1 or past before
            // this step was killed (the collider's `dies on structure
            // collision`) and is not brought back round.
            let killed = particle.age >= 1.0;
            particle.age += particle.inverse_lifespan * dt;
            if self.persistent && !killed {
                particle.age = particle.age.fract();
            }
            if let Some(terms) = &self.update_terms {
                particle.age = terms.age(particle.age);
            }
            if particle.age > 1.0 || (particle.resting && dies_at_rest) {
                ended.push((particle.id, particle.position, particle.velocity));
                return false;
            }
            // A particle at rest moves no more, and its velocity (which the
            // draw's facing and stretch still read) stays as it came to rest,
            // as the physics and collider leave it.
            if particle.resting {
                return true;
            }
            let state = particle.state(state);
            let acceleration = self.acceleration.around(&state);
            for axis in 0..3 {
                particle.velocity[axis] += acceleration[axis] * dt;
            }
            if comes_to_rest(particle.landed, particle.velocity) {
                particle.resting = true;
                if self.card_at_rest {
                    particle.move_to_card();
                }
                return true;
            }
            particle.landed = false;
            let travel = self
                .update_terms
                .as_ref()
                .map_or(dt, |terms| terms.travel(dt));
            for axis in 0..3 {
                particle.position[axis] += particle.velocity[axis] * travel;
            }
            particle.rotation = (particle.rotation + particle.rotation_rate * dt).rem_euclid(1.0);
            particle.frame = (particle.frame + particle.frame_rate * dt).rem_euclid(1.0);
            true
        });
    }
}

impl Emitter {
    /// `particle_update.hlsl`'s `update_particle_state`, for an emitter on the
    /// card: a particle's first update after its spawn moves nothing; then it
    /// ages, moves by the velocity it had, and only then is accelerated. Its
    /// physics is the emitter's, and none without the `physics` movement.
    fn step_on_card(
        &self,
        state: ParticleState,
        particles: &mut Vec<Particle>,
        dt: f32,
        ended: &mut Vec<ParticleEvent>,
    ) {
        let physical = self.controllers.contains(&ParticleController::Physics);
        let physics = self.physics.as_ref().filter(|_| physical);
        let constants = physics.map_or([0.0; 3], |physics| physics.on_card(&state));
        let turbulence = self
            .turbulence
            .as_ref()
            .map(|turbulence| turbulence.xform(&state));
        particles.retain_mut(|particle| {
            self.card_frame(particle, state, dt, constants, turbulence, ended)
        });
    }

    /// One frame of `update_particle_state` for one particle, with the
    /// emitter's gravity, air friction and rotational friction, and Reach's
    /// turbulence at this frame's `xform`; false once it dies.
    fn card_frame(
        &self,
        particle: &mut Particle,
        state: ParticleState,
        dt: f32,
        [gravity, air_friction, rotational_friction]: [f32; 3],
        turbulence: Option<[f32; 4]>,
        ended: &mut Vec<ParticleEvent>,
    ) -> bool {
        let dt = if std::mem::take(&mut particle.spawned_this_frame) {
            0.0
        } else {
            dt
        };
        particle.age += particle.inverse_lifespan * dt;
        if let Some(terms) = &self.update_terms {
            particle.age = terms.age(particle.age);
        }
        if particle.age >= 1.0 {
            ended.push((particle.id, particle.position, particle.velocity));
            return false;
        }
        let (position, velocity) = (particle.position, particle.velocity);
        let travel = self
            .update_terms
            .as_ref()
            .map_or(dt, |terms| terms.travel(dt));
        particle.position = std::array::from_fn(|axis| position[axis] + velocity[axis] * travel);
        let state = particle.state(state);
        if let (Some(turbulence), Some(xform)) = (&self.turbulence, turbulence) {
            let strength = turbulence.strength.scalar(&state);
            let push = turbulence_push(
                &turbulence.image,
                xform,
                [particle.emission_time, particle.seeds[4]],
                strength * dt,
            );
            particle.position = std::array::from_fn(|axis| particle.position[axis] + push[axis]);
        }
        let acceleration = if self.card_lerps {
            self.acceleration.vector(&state)
        } else {
            self.acceleration.around(&state)
        };
        particle.velocity = std::array::from_fn(|axis| velocity[axis] + acceleration[axis] * dt);
        particle.velocity[2] -= gravity * dt;
        let air = (air_friction * dt).clamp(0.0, 1.0);
        particle.velocity = particle.velocity.map(|axis| axis - air * axis);
        let spin = (rotational_friction * dt).clamp(0.0, 1.0);
        particle.rotation_rate -= spin * particle.rotation_rate;
        particle.rotation = (particle.rotation + particle.rotation_rate * dt).rem_euclid(1.0);
        particle.frame = (particle.frame + particle.frame_rate * dt).rem_euclid(1.0);
        true
    }
}

impl Particle {
    /// What its properties read of it, over its system's states. Its speed
    /// is Reach's `particle velocity`, which no Halo 3 input reads.
    pub(super) fn state(&self, base: ParticleState) -> ParticleState {
        ParticleState {
            age: self.age,
            seeds: self.seeds,
            system_seeds: self.system_seeds,
            emission_time: self.emission_time,
            rotation: self.rotation,
            velocity: 0.1 * dot(self.velocity, self.velocity).sqrt(),
            ..base
        }
    }

    /// `frame_advance`'s move to the card for a particle at rest: it keeps a
    /// thousandth of a unit a second along its way (or straight down), stops
    /// turning, and is queued afresh, so the card's next update moves nothing.
    fn move_to_card(&mut self) {
        let speed = dot(self.velocity, self.velocity).sqrt();
        let way = if speed > 0.0 {
            self.velocity.map(|axis| axis / speed)
        } else {
            [0.0, 0.0, -1.0]
        };
        self.velocity = way.map(|axis| axis * 0.001);
        self.rotation_rate = 0.0;
        self.on_card = true;
        self.spawned_this_frame = true;
    }
}

/// The frame a particle field, a strip field or a Halo 4 tracer's trail
/// advances to: its object's bones, the eye (which picks a system's level of
/// detail) and the time.
#[derive(Clone, Copy)]
pub(crate) struct SimFrame<'a> {
    pub(crate) bones: Option<&'a [[f32; 4]]>,
    pub(crate) eye: [f32; 3],
    pub(crate) time: f32,
    /// The load it runs for (`ModelPreviewData::geometry_id`): another
    /// starts every simulation again ([`SimClock`]).
    pub(crate) load: u64,
}

impl ParticleField {
    /// Run everything up to `to.time`, a frame at a time as `effects_frame_advance`
    /// runs the particle systems. A new field starts a pre-roll short, so a
    /// held pose has particles in flight from its first frame.
    pub(crate) fn advance<'v>(
        &mut self,
        systems: &[Arc<ParticleSystem>],
        values: impl Fn(u8) -> Option<&'v FunctionValues>,
        onsets: &mut EffectOnsets,
        to: SimFrame<'_>,
        ground: f32,
    ) {
        let SimFrame { bones, eye, time, load } = to;
        let reset = self.clock.needs_reset(time, load);
        let same_systems = self.systems.len() == systems.len()
            && self
                .systems
                .iter()
                .zip(systems)
                .all(|(held, system)| Arc::ptr_eq(held, system));
        if reset || !same_systems {
            self.systems = systems.to_vec();
            (self.running, self.streams) = systems
                .iter()
                .enumerate()
                .map(|(at, system)| fresh_emitters(system, at as u32))
                .unzip();
            self.stream_of = stream_owners(systems);
            self.instances = vec![Vec::new(); systems.len()];
            self.tracks = vec![Vec::new(); systems.len()];
            self.clock.start(time - PRE_ROLL);
        }
        let Some(now) = self.clock.last() else {
            return;
        };
        let mut now = resume_point(now, time, PRE_ROLL);
        // The frame's values, read once per system for the frame. The step loop below asked
        // again for every step -- a question with the same answer 360 times over on a reset,
        // since `function_values_of_object` scans the objects attached to the frame to find a
        // map at all.
        let scopes: Vec<Option<&FunctionValues>> =
            systems.iter().map(|system| values(system.object)).collect();
        // By the frame's clock, which the steps trail: a function that has
        // just come on must not read as having come on in their future.
        let onset_of: Vec<f32> = systems
            .iter()
            .zip(&scopes)
            .map(|(system, scope)| onsets.of(system.object, &system.scale_by, *scope, time))
            .collect();
        // Each step's scratch, emptied and filled again rather than made anew:
        // a reset replays some 240 steps of every system.
        let (mut spawned, mut no_tracks) = (Vec::new(), Vec::new());
        let (mut births, mut deaths, mut hits) = (Vec::new(), Vec::new(), Vec::new());
        for dt in frame_steps(now, time) {
            now += dt;
            spawned.clear();
            for (index, system) in systems.iter().enumerate() {
                births.clear();
                deaths.clear();
                hits.clear();
                if system.child {
                    let mut runs = std::mem::take(&mut self.instances[index]);
                    no_tracks.clear();
                    let tracks = &self.tracks;
                    runs.retain_mut(|run| {
                        let age = now - run.start;
                        if let Some(followed) = run.follows {
                            #[cfg(test)]
                            crate::app::model_preview::harness::counters::bump(&crate::app::model_preview::harness::counters::PARTICLE_CHILD_LOOKUPS);
                            let found = tracks[run.parent].iter().find(|track| {
                                #[cfg(test)]
                                crate::app::model_preview::harness::counters::bump(&crate::app::model_preview::harness::counters::PARTICLE_CHILD_SCANNED);
                                track.id == followed
                            });
                            match found {
                                Some(track) => {
                                    run.origin = track.place;
                                    run.axes = axes_along(track.velocity);
                                }
                                None => run.follows = None,
                            }
                        }
                        // Its first step runs whatever its length: an event of a
                        // tick can be over before a frame ends.
                        let first = age <= dt * 1.5;
                        let alive = first
                            || run
                                .lifetime
                                .map_or(age < system.times.once(), |lifetime| age < lifetime);
                        if system.die_with_effect && !alive {
                            run.running
                                .iter_mut()
                                .for_each(|running| running.particles.clear());
                        }
                        let state = alive
                            .then(|| system_state_stepped(system, None, now, dt, run.start))
                            .flatten();
                        let terms = run.terms();
                        let state = state.map(|state| ParticleState {
                            effect_a: terms.effect_a,
                            system_age: terms.system_age(age, state.system_age),
                            ..state
                        });
                        let state = with_lod(system, state, run.origin, eye);
                        let rest =
                            resting_state(system, None, Some(terms), (run.origin, eye), now, age);
                        if let Some(synchronized) = run.synchronized {
                            run.stream = synchronized.stream_at(now);
                        }
                        let (place, events) = (
                            (run.origin, run.axes),
                            (&mut births, &mut deaths, &mut hits),
                        );
                        step_location(
                            system,
                            (&mut run.running, &mut run.stream),
                            (state, rest),
                            place,
                            LocationStep { dt, ground },
                            events,
                            &mut no_tracks,
                        );
                        alive
                            || run
                                .running
                                .iter()
                                .any(|running| !running.particles.is_empty())
                    });
                    self.instances[index] = runs;
                    continue;
                }
                let scope = scopes[index];
                let onset = onset_of[index];
                let state = system_state_stepped(system, scope, now, dt, onset);
                let (origin, axes) = location(system, bones);
                let state = with_lod(system, state, origin, eye);
                let rest = resting_state(system, scope, None, (origin, eye), now, now - onset);
                let (running, tracks) = (&mut self.running[index], &mut self.tracks[index]);
                let owner = self.stream_of[index];
                // The first location sets the stream for the step, before any
                // location pulses against it.
                if let (true, SystemSeeding::Stream { synchronized: Some(synchronized), .. }) =
                    (owner == index, system.seeding)
                {
                    self.streams[index] = synchronized.stream_at(now);
                }
                let stream = &mut self.streams[owner];
                let events = (&mut births, &mut deaths, &mut hits);
                step_location(
                    system,
                    (running, stream),
                    (state, rest),
                    (origin, axes),
                    LocationStep { dt, ground },
                    events,
                    tracks,
                );
                let off = object_value(scope, &system.scale_by) <= 0.0;
                if system.die_with_effect && (off || system.times.is_over(now - onset)) {
                    self.running[index]
                        .iter_mut()
                        .for_each(|running| running.particles.clear());
                }
                let effect_a = state.map_or(1.0, |state| state.effect_a);
                for (trigger, offset) in &system.attached {
                    let events = match trigger {
                        ParticleTrigger::Birth | ParticleTrigger::Carried => &births,
                        ParticleTrigger::Death => &deaths,
                        ParticleTrigger::Collision => &hits,
                    };
                    let follow =
                        matches!(trigger, ParticleTrigger::Birth | ParticleTrigger::Carried);
                    spawned.extend(events.iter().map(|&(id, place, velocity)| {
                        let speed = dot(velocity, velocity).sqrt();
                        let (effect_a, lifetime) = match trigger {
                            // The game makes them under the same effect.
                            ParticleTrigger::Carried => (effect_a, self.lifespan_of(index, id)),
                            // A hit reports the velocity it bounced away with.
                            ParticleTrigger::Death | ParticleTrigger::Collision
                                if system.look.death_scaled_by_speed =>
                            {
                                ((speed - 0.5).clamp(0.0, 1.0), None)
                            }
                            _ => (1.0, None),
                        };
                        (
                            (index + offset, index),
                            follow.then_some(id),
                            (place, velocity),
                            effect_a,
                            lifetime,
                        )
                    }));
                }
            }
            // Every event is in world space by now (see `step_location`).
            for ((index, parent), follows, (place, velocity), effect_a, lifetime) in spawned.drain(..) {
                let Some(system) = systems.get(index) else {
                    continue;
                };
                let runs = &mut self.instances[index];
                if runs.len() >= MOST_INSTANCES {
                    continue;
                }
                let seed = (runs.len() as u32 + 1)
                    .wrapping_mul(index as u32 + 1)
                    .wrapping_add((now * 30.0) as u32);
                let (running, stream) = fresh_emitters(system, seed);
                let synchronized = run_synchronized(system, seed);
                runs.push(ChildInstance {
                    synchronized,
                    follows,
                    parent,
                    origin: place,
                    axes: axes_along(velocity),
                    start: now,
                    running,
                    effect_a,
                    lifetime,
                    stream,
                });
            }
        }
        self.clock.record(time);
    }

    /// The lifespan of a live particle of system `index`, by its id.
    fn lifespan_of(&self, index: usize, id: u64) -> Option<f32> {
        #[cfg(test)]
        crate::app::model_preview::harness::counters::bump(&crate::app::model_preview::harness::counters::PARTICLE_CHILD_LOOKUPS);
        let particles = self
            .running
            .get(index)?
            .iter()
            .flat_map(|running| &running.particles);
        particles
            .filter(|particle| {
                #[cfg(test)]
                crate::app::model_preview::harness::counters::bump(&crate::app::model_preview::harness::counters::PARTICLE_CHILD_SCANNED);
                particle.id == id
            })
            .map(|particle| particle.inverse_lifespan.recip())
            .next()
    }

    /// The quads of a system, in a world-space triangle list, at the area
    /// screen effects' exposure `stops`.
    pub(crate) fn vertices(
        &self,
        index: usize,
        system: &ParticleSystem,
        draw: ParticleDraw<'_>,
    ) -> Vec<ParticleCorner> {
        let mut vertices = Vec::new();
        if system.hidden {
            return vertices;
        }
        if system.child {
            for run in self.instances.get(index).into_iter().flatten() {
                let draw = ParticleDraw { onset: run.start, ..draw };
                system.vertices_at(
                    &run.running,
                    (run.origin, run.axes, Some(run.terms())),
                    draw,
                    &mut vertices,
                );
            }
            return vertices;
        }
        let Some(running) = self.running.get(index) else {
            return vertices;
        };
        let (origin, axes) = location(system, draw.bones);
        system.vertices_at(running, (origin, axes, None), draw, &mut vertices);
        vertices
    }

    /// Where the particles of `system` are, for a contrail that follows them.
    pub(crate) fn tracks_of<'a>(
        &'a self,
        systems: &[Arc<ParticleSystem>],
        strip: &Arc<Gen3StripAt>,
    ) -> Vec<&'a ParticleTrack> {
        let carriers = systems.iter().zip(&self.tracks);
        let carrying = carriers
            .filter(|(system, _)| system.carried.iter().any(|known| Arc::ptr_eq(known, strip)));
        carrying.flat_map(|(_, tracks)| tracks).collect()
    }

    /// Where a system's sort goes, for one whose place a particle chose.
    pub(crate) fn distance(
        &self,
        index: usize,
        system: &ParticleSystem,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
    ) -> f32 {
        let run = self.instances.get(index).and_then(|runs| runs.first());
        match run.filter(|_| system.child) {
            Some(run) => dot(view.forward, minus(run.origin, view.eye)) - system.sort_bias * 0.05,
            None => system.distance(bones, view),
        }
    }
}

/// Where a system stands: its marker, on its node's pose.
pub(super) fn location(
    system: &ParticleSystem,
    bones: Option<&[[f32; 4]]>,
) -> ([f32; 3], [[f32; 3]; 3]) {
    let Some(rows) = bones.and_then(|bones| bones.get(system.node * 3..system.node * 3 + 3)) else {
        return (system.position, system.axes);
    };
    let [x, y, z] = system.position;
    let place = |row: &[f32; 4]| row[0] * x + row[1] * y + row[2] * z + row[3];
    let turn = |[i, j, k]: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|row| rows[row][0] * i + rows[row][1] * j + rows[row][2] * k)
    };
    let axes = if system.world_oriented {
        system.axes
    } else {
        system.axes.map(turn)
    };
    ([place(&rows[0]), place(&rows[1]), place(&rows[2])], axes)
}

/// `c_particle_emitter::calc_matrix`: its direction turns the location, and its
/// offset moves along that.
pub(super) fn emitter_frame(
    emitter: &Emitter,
    origin: [f32; 3],
    axes: [[f32; 3]; 3],
    state: &ParticleState,
) -> ([f32; 3], [[f32; 3]; 3]) {
    let direction = clamped_unit(emitter.direction.around(state));
    let yaw = direction[1].atan2(direction[0]);
    let pitch = direction[2].asin();
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    let rotation = [
        [cos_pitch * cos_yaw, sin_yaw, sin_pitch * cos_yaw],
        [-cos_pitch * sin_yaw, cos_yaw, -sin_pitch * sin_yaw],
        [-sin_pitch, 0.0, cos_pitch],
    ];
    let turned: [[f32; 3]; 3] = rotation
        .map(|row| std::array::from_fn(|axis| (0..3).map(|at| axes[at][axis] * row[at]).sum()));
    let offset = emitter.offset.vector(state);
    let moved: [f32; 3] = std::array::from_fn(|axis| {
        origin[axis] + (0..3).map(|at| turned[at][axis] * offset[at]).sum::<f32>()
    });
    (moved, turned)
}
