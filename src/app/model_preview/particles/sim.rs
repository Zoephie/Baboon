//! The simulation: runtime particles, emitters and fields, emitting and stepping a fixed step at a time.

use crate::app::model_preview::common::clock::{SimClock, frame_steps, resume_point};
use super::emitter::{EmissionShape, Emitter, ParticleAxis, ParticleTrigger, emit_from_points};
use super::look::ParticleLook;
use super::movement::{Contact, ParticleSurface, turbulence_push};
use super::property::{ParticleState, lod_amount};
use super::rules::{
    MOST_PARTICLES, PRE_ROLL, ParticleController, ParticleUpdate, SEEDS, SYSTEM_SEEDS,
    comes_to_rest, particle_game_time, starting_rotation,
};
use super::shader::{ParticleCorner, ParticleDraw};
use super::system::{Offscreen, ParticleSystem};
use super::{
    EffectOnsets, FunctionValues, Gen3StripAt, ViewFrame, clamped_unit, cross, dot, minus,
};
use crate::app::model_preview::common::random::{Random, lcg_step};
use crate::app::model_preview::common::time::TICKS_PER_SECOND;
use crate::app::model_preview::functions::object_value;
use crate::app::model_preview::common::view::posed_on;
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
        // Halo 4 `initialize_particle` (X 0x82BD7A28) case 18: a turn from
        // the local seed, the place `(0, r·sin, r·cos)`, the heading
        // `(0, cos, −sin)` along the circle.
        EmissionShape::PlanarOrbit => {
            let (sin, cos) = draws.local().range(0.0, std::f32::consts::TAU).sin_cos();
            ([0.0, radius * sin, radius * cos], [0.0, cos, -sin])
        }
        // Case 19 (the globe's draw): a direction `d`, the place `d·r`, then
        // further directions `e` until `|d × e| ≥ 1e-4`, the heading
        // `d × e` normalized.
        EmissionShape::SphereOrbit => {
            let out = draws.system().direction();
            let heading = loop {
                let other = draws.system().direction();
                let cross = [out[1] * other[2] - out[2] * other[1], out[2] * other[0] - out[0] * other[2], out[0] * other[1] - out[1] * other[0]];
                let length = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
                if length >= 1e-4 {
                    break cross.map(|axis| axis / length);
                }
            };
            (out.map(|axis| axis * radius), heading)
        }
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

/// The ground a step collides with: its plane (normal and offset) or a level's
/// surface ([`Contact`]), whether a particle dies on it, and where the hits go.
pub(super) type Ground<'a> = (Contact<'a>, (bool, bool), &'a mut ParticleEnds);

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
    /// Under the weather occlusion at its last update (`HIDE_OCCLUDED_PARTICLES`:
    /// `m_color.w = 0`, so `default_vs` drops it; it runs on).
    pub(super) sheltered: bool,
    /// Halo 2's collider: the updates left before it is tested again
    /// (`sub_53DF20`'s flag bits 13-15).
    pub(super) collision_countdown: u8,
    /// Reach's time to its next hit (`c_particle` +27, REACH-FX-AUDIT):
    /// above 0 a hit is due that long ahead, below 0 nothing was found
    /// ahead that long ago (`collide_particle`).
    pub(super) collision_wait: f32,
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

/// The world's directions in a field's own space: what a `world` coordinate
/// system's particles feel. The game keeps such particles in the world
/// (`spawn_particle` turns each into it by the emitter's matrix) and pulls
/// them down the world's z: `update_particles_physics` takes gravity off
/// `m_velocity.k`, `particle_update.hlsl` off `STATE.m_velocity.z`, and the
/// self-acceleration adds in the same space. A field run in an object's own
/// space (a level's placement, which turns it into the world afterwards)
/// must take those through the placement's inverse, or an upturned object's
/// sparks fall up. A `local` system's particles live in the location's frame
/// and take them there, as the game's do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldWorld {
    /// The world's x, y and z axes in the field's space (scaled by the
    /// inverse of the placement's scale, so a step in the field is the
    /// world's step once placed).
    axes: [[f32; 3]; 3],
}

impl Default for FieldWorld {
    fn default() -> Self {
        Self { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] }
    }
}

impl FieldWorld {
    /// The world's axes as the field's space has them: `axes[k]` is the
    /// world's axis `k` there.
    pub(crate) fn of_axes(axes: [[f32; 3]; 3]) -> Self {
        Self { axes }
    }

    /// A world vector in the field's space.
    pub(super) fn turn(self, vector: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|axis| (0..3).map(|k| self.axes[k][axis] * vector[k]).sum())
    }

    /// `global_down3d` in the field's space, at the world's length.
    pub(super) fn down(self) -> [f32; 3] {
        self.turn([0.0, 0.0, -1.0])
    }
}

/// Everything in flight on a preview.
#[derive(Debug, Default)]
pub(crate) struct ParticleField {
    /// Where a fresh run starts, before the asked time: [`PRE_ROLL`], or
    /// none at all where a driver steps it from its start itself (the
    /// level's lockstep, REACH-FX-AUDIT).
    pub(crate) no_pre_roll: bool,
    /// The world's directions in its space ([`FieldWorld`]).
    pub(crate) world: FieldWorld,
    /// A level's structure, which its world systems' colliders meet in place
    /// of the ground plane (`update_particles_collider`'s
    /// `collision_test_vector`); none in the object preview.
    pub(crate) surface: Option<Arc<dyn ParticleSurface>>,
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
    /// The view the last frame drew, in its space, as outward planes (a
    /// point is in view when every plane's `n·p − d` is at most 0): what
    /// `c_particle_emitter::submit` tested each emitter against, which the
    /// next pulse reads ([`Onscreen`]). None: nothing drawn (every location
    /// on the screen, as the game's flags read with no submit).
    pub(crate) seen: Option<Vec<[f32; 4]>>,
    /// The current performance throttle's terms ([`ParticleThrottle`]).
    pub(crate) throttle: ParticleThrottle,
    /// The observer's `field_of_view_scale` ([`FieldOfViewScale`]).
    pub(crate) field_of_view: FieldOfViewScale,
    /// Per system, its location's bounding sphere (centre, radius), which a
    /// moving world-coordinate location grows (`c_particle_location::pulse`).
    pub(super) bounds: Vec<Option<([f32; 3], f32)>>,
}

/// What the current performance throttle (`c_performance_throttles::
/// get_current_performance_throttles`: the scenario's `performance
/// throttles` entry for the player count, entry 0 for one view; MCC
/// tag_test `sub_1408883E0`) gives the particle systems.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ParticleThrottle {
    /// `c_particle_system::x_distance_lod_scale` = 1 / max(0.001, `effect
    /// lod distance scale`) (Ares `particle_system.cpp:578`; Halo 4 X
    /// `frame_advance_all` 0x82A95408): LOD distances are multiplied by it.
    pub(crate) lod_distance_scale: f32,
    /// Halo 4: the throttle's `disable particles continue offscreen` (flag
    /// 0x200), which `c_particle_location::pulse` (X 0x82A95EF0) lets a
    /// system's `continue when offscreen ignores .performance_throttles
    /// tag` overrule.
    pub(crate) continue_offscreen_disabled: bool,
}

impl ParticleThrottle {
    /// No throttling: the built-in table's entry 0 (MCC tag_test
    /// 0x142492EB0: flags 0, `effect lod distance scale` 1), so
    /// `x_distance_lod_scale` 1 and every `continue when offscreen` honoured.
    pub(crate) const NONE: Self = Self { lod_distance_scale: 1.0, continue_offscreen_disabled: false };

    /// The terms of a throttle entry with this `effect lod distance scale`
    /// and `disable particles continue offscreen`.
    pub(crate) fn of(effect_lod_distance_scale: f32, continue_offscreen_disabled: bool) -> Self {
        Self { lod_distance_scale: 1.0 / effect_lod_distance_scale.max(0.001), continue_offscreen_disabled }
    }
}

impl Default for ParticleThrottle {
    fn default() -> Self {
        Self::NONE
    }
}

/// The observer's `field_of_view_scale`, which `c_particle_location::
/// calc_lod_amount` multiplies the camera distance by before the system's
/// LOD reads it (Ares `particle_location.cpp:325`; Halo 4 X 0x82A910E8
/// reads the camera's +124): the view's horizontal field of view over the
/// game's reference, 70° in Halo 3 and ODST (`k_default_horizontal_
/// field_of_view`, Ares `observer.cpp:2380`; Halo 3 MCC `0x1801815F4`
/// divides the observer's +0x40 by the constant 70° at `0x180846F38`),
/// Reach's and Halo 4's `observer_suggested_field_of_view`, 78° by default
/// (Reach MCC `0x1800CAD04` writes camera +0x70 = observer +0x40 over
/// `sub_1800C8554`: the global `0x180B42C10`, 78 as shipped, MCC's field of
/// view setting, else 1.3613569; Reach X `c_particle_location::calc_lod_amount`
/// 0x82EDB368 multiplies the distance by camera +0x70. Halo 4 MCC tag_test
/// `sub_140167CB0` writes camera +0x7C = observer +0x40 over the global
/// `0x1422E6800`, 78 as shipped, kept in [1°, 150°] else 78°; Halo 4 X
/// `calc_lod_amount` 0x82A910E8 reads camera +124). 1 with no view (the
/// game's default view).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FieldOfViewScale(pub(crate) f32);

impl FieldOfViewScale {
    /// Halo 3's and ODST's reference: `k_default_horizontal_field_of_view`.
    pub(crate) const HALO3_REFERENCE: f32 = 70.0 * std::f32::consts::PI / 180.0;
    /// Halo 4's: `observer_suggested_field_of_view`, MCC's 78° (the
    /// global's shipped value and the fallback, MCC tag_test `sub_140167CB0`).
    pub(crate) const HALO4_REFERENCE: f32 = 78.0 * std::f32::consts::PI / 180.0;
    /// Reach's: the same 78° (Reach MCC `sub_1800C8554`).
    pub(crate) const REACH_REFERENCE: f32 = 78.0 * std::f32::consts::PI / 180.0;

    /// A view `vertical` radians tall at `aspect` (width over height) against
    /// `reference`: its horizontal field of view, `2·atan(tan(v/2)·aspect)`,
    /// over the reference.
    pub(crate) fn of_view(vertical: f32, aspect: f32, reference: f32) -> Self {
        Self(2.0 * ((vertical * 0.5).tan() * aspect).atan() / reference)
    }
}

impl Default for FieldOfViewScale {
    fn default() -> Self {
        Self(1.0)
    }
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

/// One step of a location: how long it is (`dt`), the height of the
/// ground its particles land on, the world's directions in the field, and
/// the level's surface a world system's colliders meet instead of the
/// ground, where there is one.
#[derive(Clone, Copy)]
struct LocationStep<'a> {
    dt: f32,
    ground: f32,
    world: FieldWorld,
    surface: Option<&'a dyn ParticleSurface>,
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
    let LocationStep { dt, ground, world, surface } = step;
    // A local system's particles are in the location's frame, where the
    // game pulls them down its own z (`update_particles_physics`).
    let world = if system.world { world } else { FieldWorld::default() };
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
        // H4-FX-2: the emitter's own forces, at its frame for a world system
        // (`GetWorldToParticleSpaceMatrix`), as they are for a local one.
        let forces = emitter.global_force.as_ref().map(|global| global.placed(system.world.then_some(frame))).unwrap_or_default();
        // Deaths and hits are reported where the particle lived: for a local
        // system, in this emitter's frame. They leave here in world space,
        // as births already do, so a child effect starts where they were.
        let (deaths_from, hits_from) = (deaths.len(), hits.len());
        // The ground, in whichever frame the particles live.
        let plane = if system.world {
            // Level with the world, through the ground's height in the field.
            let up = clamped_unit(world.turn([0.0, 0.0, 1.0]));
            (up, -up[2] * ground)
        } else {
            (
                std::array::from_fn(|row| frame.1[row][2]),
                frame.0[2] - ground,
            )
        };
        // A world system's particles live in the field, which a level's
        // surface answers in; a local system's (none of the kit's colliders)
        // keep the ground.
        let contact = match surface.filter(|_| system.world) {
            Some(surface) => Contact::Surface(surface),
            None => Contact::Plane(plane.0, plane.1),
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
            let ground = Some((contact, (system.look.dies_on_ground, system.look.dies_in_media), &mut *hits));
            emitter.step_in(
                state,
                &mut running.particles,
                (dt, world),
                home,
                ParticleDeaths {
                    ended: deaths,
                    dies_at_rest: system.look.dies_at_rest,
                },
                ground,
                &forces,
            );
        } else {
            // The next run of its event is a new location's, with its burst.
            running.started = false;
            running.previous = None;
            let ground = Some((contact, (system.look.dies_on_ground, system.look.dies_in_media), &mut *hits));
            emitter.step_in(
                rest,
                &mut running.particles,
                (dt, world),
                home,
                ParticleDeaths {
                    ended: deaths,
                    dies_at_rest: system.look.dies_at_rest,
                },
                ground,
                &forces,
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

/// The eye `calc_lod_amount` measures a location from: the distance scaled
/// by `x_distance_lod_scale` unless the system keeps its LOD the same in
/// splitscreen (Ares `particle_system_definitions.cpp:480`), and always by
/// the observer's [`FieldOfViewScale`].
fn lod_eye(system: &ParticleSystem, origin: [f32; 3], eye: [f32; 3], (throttle, field_of_view): (ParticleThrottle, FieldOfViewScale)) -> [f32; 3] {
    let distance = if system.offscreen.lod_unscaled { 1.0 } else { throttle.lod_distance_scale };
    let scale = field_of_view.0 * distance;
    if scale == 1.0 {
        return eye;
    }
    std::array::from_fn(|k| origin[k] + (eye[k] - origin[k]) * scale)
}

/// Whether a location was on the screen at the last frame drawn: its
/// emitters' `passed visibility` or not their `failed visibility`
/// (`c_particle_location::submit`), each emitter's sphere (at the location
/// [its translational offset not added], `bounding radius estimate` plus the
/// location's bounding sphere radius) against the view by
/// `visibility_volume_test_sphere` (Ares `particle_emitter.cpp:459`; Halo 4
/// X 0x82A66720). A camera-attached system is never culled; with no view
/// drawn, or none of its emitters submitted, it counts as on the screen.
fn onscreen(system: &ParticleSystem, seen: Option<&[[f32; 4]]>, origin: [f32; 3], location_radius: f32) -> bool {
    let Some(planes) = seen else { return true };
    if system.weather || system.emitters.is_empty() {
        return true;
    }
    system.emitters.iter().any(|emitter| {
        let radius = emitter.bounding_radius + location_radius;
        planes.iter().all(|plane| plane[0] * origin[0] + plane[1] * origin[1] + plane[2] * origin[2] - plane[3] <= radius)
    })
}

/// The location's bounding sphere after a pulse (`c_particle_location::
/// pulse`, Ares `particle_location.cpp:391`): set at the location the
/// first time, radius 0; then a world-coordinate system's sphere grows to
/// take in a location that has moved out of it (half the excess onto the
/// radius, the centre moved half the excess towards it).
fn grown_bounds(bounds: Option<([f32; 3], f32)>, at: [f32; 3], world: bool) -> ([f32; 3], f32) {
    let Some((centre, radius)) = bounds else { return (at, 0.0) };
    let away = minus(at, centre);
    let distance = length3(away);
    if !world || distance <= radius || distance == 0.0 {
        return (centre, radius);
    }
    let half_excess = 0.5 * (distance - radius);
    (std::array::from_fn(|k| centre[k] + away[k] / distance * half_excess), radius + half_excess)
}

fn length3(v: [f32; 3]) -> f32 {
    dot(v, v).sqrt()
}

/// The view a frame draws, in a field's space, and a location's bounding
/// sphere radius: what `c_particle_emitter::submit` tests each emitter
/// against. `None` draws everything.
pub(super) type DrawCull<'a> = Option<(&'a [[f32; 4]], f32)>;

/// Whether `c_particle_emitter::submit` draws an emitter at `at` (its place,
/// the field's space): `visibility_volume_test_sphere` of the view with
/// radius `bounding radius` + the location's bounding sphere radius (Ares
/// `particle_emitter.cpp:459`; Halo 4 MCC `sub_1407172F0`: on a miss it
/// flags the emitter failed and returns, drawing nothing). A camera-attached
/// system (weather) and Halo 2's own systems are not culled. So a frozen
/// off-screen location (`freeze when offscreen`) is not seen frozen: it is
/// not drawn until its sphere is back in view.
pub(super) fn emitter_drawn(system: &ParticleSystem, emitter: &super::emitter::Emitter, at: [f32; 3], cull: DrawCull<'_>) -> bool {
    let Some((planes, location_radius)) = cull else { return true };
    if system.weather || !system.offscreen.releases {
        return true;
    }
    let radius = emitter.bounding_radius + location_radius;
    planes.iter().all(|plane| plane[0] * at[0] + plane[1] * at[1] + plane[2] * at[2] - plane[3] <= radius)
}

/// What a location does this pulse: `c_particle_location::pulse` (Ares
/// `particle_location.cpp:373`; Halo 4 X 0x82A95EF0) and
/// `c_particle_emitter::frame_advance` (Ares `particle_emitter.cpp:313`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PulseRule {
    /// It emits: some LOD, and on the screen or continuing off it.
    pub(super) pulse: bool,
    /// It releases its particles (`release_particles`: CPU particles
    /// destroyed, the card's cleared): no LOD, or off the screen and not
    /// frozen. A particle that lives forever is otherwise never recycled
    /// (its row's life is not counted down, `c_particle_emitter_gpu::
    /// frame_advance` X 0x82A88130, and a looping event's restart clears
    /// nothing, `c_particle_system::restart` X 0x82A582F0).
    pub(super) release: bool,
    /// Its particles move: on the screen or not frozen.
    pub(super) advance: bool,
}

pub(super) fn pulse_rule(rules: Offscreen, lod: f32, onscreen: bool, throttle: ParticleThrottle) -> PulseRule {
    let continues = rules.continues && (rules.ignores_throttles || !throttle.continue_offscreen_disabled);
    let pulse = lod > 0.0 && (onscreen || continues);
    PulseRule {
        pulse,
        // `else if (should_release)`: only a location that does not pulse.
        release: !pulse && rules.releases && (lod == 0.0 || (!onscreen && !rules.freezes)),
        advance: onscreen || !rules.freezes,
    }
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
        // `MOST_PARTICLES` is `c_particle::k_max_particles`, the processor's
        // pool. A weather system's emitters on the card (`spawn_particle`'s
        // `is_gpu` arm takes no pool slot) are held by their `max count`
        // alone: snow_turf's flakes keep 1750.
        let most_alive = if system.weather && self.update == ParticleUpdate::Gpu {
            usize::MAX
        } else {
            MOST_PARTICLES
        };
        for birth in 0..count as usize {
            if running.particles.len() >= most_alive {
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
            // Halo 4's `spawn_particle` scales the place (not the velocity)
            // by the system's size scale ([`EmitterTerms::spawn_scale`]).
            let spawn_scale = self.update_terms.as_ref().map_or(1.0, |terms| terms.spawn_scale());
            let position = position.map(|axis| axis * spawn_scale);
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
            // Halo 3's and ODST's `particle_render.hlsl` mirrors u and v, and
            // runs a frame animation backwards, by bit 0 of `256 *
            // STATE.m_random.xyz`: the particle's first three random seeds
            // (`m_random_seed[0..3]`, which `spawn_particle` draws, halo3.dll
            // 0x1802696C0, and the card's `rnd_sample` unpacks), not draws of
            // their own. The draws above stay, so what follows them is
            // drawn as before.
            // GL-P2's toggle (tests only): `BABOON_P2_NO_SEED_FLIPS` draws
            // as before H3-FX round 4.
            if look.exposed && !look.later_look && !(cfg!(test) && std::env::var_os("BABOON_P2_NO_SEED_FLIPS").is_some()) {
                flip = seed_flips(&seeds);
            }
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
                sheltered: false,
                collision_countdown: 0,
                collision_wait: 0.0,
            });
        }
    }

    /// `update_particle_state`, a step at a time, in a field whose space is
    /// the world's ([`Self::step_in`]).
    #[cfg(test)]
    pub(super) fn step(
        &self,
        state: ParticleState,
        particles: &mut Vec<Particle>,
        dt: f32,
        home: [f32; 3],
        deaths: ParticleDeaths<'_>,
        ground: Option<Ground<'_>>,
    ) {
        self.step_in(state, particles, (dt, FieldWorld::default()), home, deaths, ground, &[]);
    }

    /// `update_particle_state`, a step at a time, with the world's
    /// directions in the particles' space ([`FieldWorld`]).
    pub(super) fn step_in(
        &self,
        state: ParticleState,
        particles: &mut Vec<Particle>,
        (dt, world): (f32, FieldWorld),
        home: [f32; 3],
        deaths: ParticleDeaths<'_>,
        ground: Option<Ground<'_>>,
        forces: &[super::global_force::PlacedForce],
    ) {
        let ParticleDeaths {
            ended,
            dies_at_rest,
        } = deaths;
        if self.update == ParticleUpdate::Gpu {
            return self.step_on_card(state, particles, (dt, world), ended, forces);
        }
        let mut ground = ground;
        for controller in &self.controllers {
            match controller {
                ParticleController::Flock => {
                    if let Some(flock) = &self.flock {
                        let world = match ground.as_ref() {
                            Some((Contact::Surface(surface), ..)) => Some(*surface),
                            _ => None,
                        };
                        flock.update(particles, state, home, dt, world);
                    }
                }
                ParticleController::Wind => {
                    if let (Some(wind), Some((Contact::Surface(surface), ..))) = (&self.wind, ground.as_ref()) {
                        wind.update(particles, state, dt, *surface);
                    }
                }
                ParticleController::Collider => {
                    if let (Some(collider), Some((contact, dies, hits))) =
                        (&self.collider, ground.as_mut())
                    {
                        // Reach's and Halo 4's collider tests what the level's
                        // heap picked (REACH-FX-AUDIT); without a heap (no
                        // level) it casts as Halo 3's.
                        let budget = match contact {
                            Contact::Surface(surface) if collider.budget().is_some() => surface.collision_budget().map(|budget| (*surface, budget)),
                            _ => None,
                        };
                        match budget {
                            Some((surface, budget)) => collider.update_budgeted(particles, state, surface, *dies, hits, dt, (budget.heap, &budget.camera, budget.field, world.down())),
                            None => collider.update(particles, state, *contact, *dies, hits, dt),
                        }
                    }
                }
                ParticleController::Physics => {
                    if let Some(physics) = &self.physics {
                        physics.update(particles, state, dt, world.down());
                    }
                }
            }
        }
        // H4-FX-2: Halo 4's global force, last of the controllers
        // (`compare_controllers`' table, X 0x86DD4170: type 5 last), on each
        // particle not at rest (`UpdateParticlesGlobalForce`, Sapien
        // 0x1406DBAE0: flags 9 clear, age to 1).
        if let Some(global) = self.global_force.as_ref().filter(|_| !forces.is_empty()) {
            for particle in particles.iter_mut().filter(|particle| !particle.resting && !particle.on_card && particle.age <= 1.0) {
                let parameter = global.parameter_at(&particle.state(state));
                let push = super::global_force::processor_push(forces, particle.position, parameter, dt);
                particle.velocity = std::array::from_fn(|axis| particle.velocity[axis] + push[axis]);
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
                return self.card_frame(particle, state, (dt, world), [0.0; 3], turbulence, ended, &[]);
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
            // `m_self_acceleration`, added to the velocity where it lives.
            let acceleration = world.turn(self.acceleration.around(&state));
            for axis in 0..3 {
                particle.velocity[axis] += acceleration[axis] * dt;
            }
            if comes_to_rest(particle.landed, particle.velocity) {
                particle.resting = true;
                if self.card_at_rest {
                    particle.move_to_card(world.down());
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
        (dt, world): (f32, FieldWorld),
        ended: &mut Vec<ParticleEvent>,
        forces: &[super::global_force::PlacedForce],
    ) {
        let physical = self.controllers.contains(&ParticleController::Physics);
        let physics = self.physics.as_ref().filter(|_| physical);
        let constants = physics.map_or([0.0; 3], |physics| physics.on_card(&state));
        let turbulence = self
            .turbulence
            .as_ref()
            .map(|turbulence| turbulence.xform(&state));
        particles.retain_mut(|particle| {
            self.card_frame(particle, state, (dt, world), constants, turbulence, ended, forces)
        });
    }

    /// One frame of `update_particle_state` for one particle, with the
    /// emitter's gravity, air friction and rotational friction, and Reach's
    /// turbulence at this frame's `xform`; false once it dies. Gravity pulls
    /// down the world's z and the self-acceleration adds in the world, each
    /// turned into the particles' space by `world`.
    fn card_frame(
        &self,
        particle: &mut Particle,
        state: ParticleState,
        (dt, world): (f32, FieldWorld),
        [gravity, air_friction, rotational_friction]: [f32; 3],
        turbulence: Option<[f32; 4]>,
        ended: &mut Vec<ParticleEvent>,
        forces: &[super::global_force::PlacedForce],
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
        // H4-FX-2: `ApplyGlobalForces`' parameter is the emitter's, read once
        // for the draw (Sapien 0x140C63090), not the particle's.
        let emitter_state = state;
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
        // H4-FX-2: `ApplyGlobalForces`, after the turbulence and before the
        // self-acceleration (`particle_update.fx`).
        let velocity = match self.global_force.as_ref().filter(|_| !forces.is_empty()) {
            Some(global) => {
                let push = super::global_force::card_push(forces, particle.position, global.parameter_at(&emitter_state), dt);
                std::array::from_fn(|axis| velocity[axis] + push[axis])
            }
            None => velocity,
        };
        let acceleration = world.turn(if self.card_lerps {
            self.acceleration.vector(&state)
        } else {
            self.acceleration.around(&state)
        });
        let down = world.down();
        particle.velocity = std::array::from_fn(|axis| {
            velocity[axis] + acceleration[axis] * dt + down[axis] * gravity * dt
        });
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
    fn move_to_card(&mut self, down: [f32; 3]) {
        let speed = dot(self.velocity, self.velocity).sqrt();
        let way = if speed > 0.0 {
            self.velocity.map(|axis| axis / speed)
        } else {
            clamped_unit(down)
        };
        self.velocity = way.map(|axis| axis * 0.001);
        self.rotation_rate = 0.0;
        self.on_card = true;
        self.spawned_this_frame = true;
    }
}

/// `TEST_BIT(256 * STATE.m_random.{x,y,z}, 0)`: u mirrored, v mirrored and
/// a frame animation run backwards, from a particle's first three seeds as
/// the card holds them (16-bit unsigned norms).
pub(super) fn seed_flips(seeds: &[f32; SEEDS]) -> [bool; 3] {
    std::array::from_fn(|k| {
        let stored = (seeds[k].clamp(0.0, 1.0) * 65535.0).round() / 65535.0;
        (256.0 * stored) as i32 & 1 != 0
    })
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
        let world = self.world;
        // The last frame's view and the throttle, for each location's pulse.
        let (seen, throttle) = (self.seen.clone(), (self.throttle, self.field_of_view));
        let surface = self.surface.clone();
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
            self.bounds = vec![None; systems.len()];
            self.clock.start(if self.no_pre_roll { time } else { time - PRE_ROLL });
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
        let steps = frame_steps(now, time).count();
        for (step, dt) in frame_steps(now, time).enumerate() {
            // The last step lands on `time` itself, which the clock records:
            // summed steps fall a hair short of it, and an onset exactly at
            // `time` (a looping pass at the still's moment) would then fall
            // between this run and the next, which starts from `time`.
            now = if step + 1 == steps { time } else { now + dt };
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
                        // A run's location stays where it started: its
                        // bounding sphere never grows.
                        let lod_from = lod_eye(system, run.origin, eye, throttle);
                        let lod = lod_amount(system.lod, length3(minus(run.origin, lod_from)));
                        let rule = pulse_rule(system.offscreen, lod, onscreen(system, seen.as_deref(), run.origin, 0.0), throttle.0);
                        if !rule.pulse && rule.release {
                            run.running.iter_mut().for_each(|running| running.particles.clear());
                        }
                        let state = if rule.pulse { with_lod(system, state, run.origin, lod_from) } else { None };
                        let rest =
                            resting_state(system, None, Some(terms), (run.origin, lod_from), now, age);
                        if let Some(synchronized) = run.synchronized {
                            run.stream = synchronized.stream_at(now);
                        }
                        let (place, events) = (
                            (run.origin, run.axes),
                            (&mut births, &mut deaths, &mut hits),
                        );
                        if rule.advance {
                            step_location(
                                system,
                                (&mut run.running, &mut run.stream),
                                (state, rest),
                                place,
                                LocationStep { dt, ground, world, surface: surface.as_deref() },
                                events,
                                &mut no_tracks,
                            );
                        }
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
                let lod_from = lod_eye(system, origin, eye, throttle);
                let lod = lod_amount(system.lod, length3(minus(origin, lod_from)));
                let location_radius = self.bounds.get(index).copied().flatten().map_or(0.0, |(_, radius)| radius);
                let rule = pulse_rule(system.offscreen, lod, onscreen(system, seen.as_deref(), origin, location_radius), throttle.0);
                let state = if rule.pulse { with_lod(system, state, origin, lod_from) } else { None };
                let rest = resting_state(system, scope, None, (origin, lod_from), now, now - onset);
                if rule.pulse
                    && let Some(bounds) = self.bounds.get_mut(index)
                {
                    *bounds = Some(grown_bounds(*bounds, origin, system.world));
                }
                let (running, tracks) = (&mut self.running[index], &mut self.tracks[index]);
                if !rule.pulse && rule.release {
                    running.iter_mut().for_each(|emitter| emitter.particles.clear());
                }
                // An event that starts again (a looping effect's next pass,
                // `effect_start_event` with `_event_running_already`) sends
                // the restart message: `process_restart_event` marks it
                // reanimated and `c_particle_system::restart` clears every
                // location's `ever_pulsed`, so the emitters take their
                // starting count again (`c_particle_emitter::pulse`, Ares
                // `particle_emitter.cpp:561`). A single looping event never
                // goes quiet between its passes, so nothing else would.
                // H3-GATES' toggle (tests only): `BABOON_H3G_NO_RESTART`
                // leaves out the restart, as before F15-LIFT.
                if state.is_some()
                    && !(cfg!(test) && std::env::var_os("BABOON_H3G_NO_RESTART").is_some())
                    && system
                        .times
                        .begins_within(system.event, now - onset - dt, now - onset)
                        .is_some()
                {
                    running.iter_mut().for_each(|emitter| emitter.started = false);
                }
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
                if rule.advance {
                    step_location(
                        system,
                        (running, stream),
                        (state, rest),
                        (origin, axes),
                        LocationStep { dt, ground, world, surface: surface.as_deref() },
                        events,
                        tracks,
                    );
                }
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

    /// Every live particle of system `index` (not a child's runs) put
    /// where `to` says, from where it is in the field's space: a weather
    /// set's world particles kept in the world as the set's space follows
    /// the camera, and wrapped into its tile.
    pub(crate) fn move_particles(&mut self, index: usize, to: impl Fn([f32; 3]) -> [f32; 3]) {
        for running in self.running.get_mut(index).into_iter().flatten() {
            for particle in &mut running.particles {
                particle.position = to(particle.position);
            }
        }
    }

    /// Every live particle of system `index` hidden where `sheltered` says
    /// of its place in the field's space, shown elsewhere.
    pub(crate) fn shelter_particles(&mut self, index: usize, mut sheltered: impl FnMut([f32; 3]) -> bool) {
        for running in self.running.get_mut(index).into_iter().flatten() {
            for particle in &mut running.particles {
                particle.sheltered = sheltered(particle.position);
            }
        }
    }

    /// The most corners one run of `system` can draw at once, from its
    /// emitters' definitions rather than any moment's particles: per
    /// emitter its `max count` where set, else its starting count and what
    /// its rate makes over a lifespan, at their largest, under
    /// [`MOST_PARTICLES`]; six corners a quad, or a particle model's mesh.
    /// A burst that is between passes at the moment a layer is built (the
    /// still, where s3d_turf's sparks have just been made, alpha 0) still
    /// gets room to draw.
    /// None for a child system, whose runs are counted by what is seen.
    /// How many emitters `system` has, and the most particles any one of
    /// them can hold at once, as [`Self::corner_bound`] counts each (none
    /// for a child, whose runs are not counted there): room for a Halo 4
    /// material's slots, one per live emitter, before the system has run.
    pub(crate) fn emitter_bound(system: &ParticleSystem) -> (usize, usize) {
        if system.child {
            return (0, 0);
        }
        let most = system
            .emitters
            .iter()
            .map(|emitter| {
                let most = emitter.most.most();
                let made = if most > 0.0 {
                    most
                } else {
                    emitter.starting.most().max(0.0) + emitter.rate.most().max(0.0) * emitter.lifespan.most().max(0.0)
                };
                (made.ceil().max(0.0) as usize + 1).min(MOST_PARTICLES)
            })
            .max()
            .unwrap_or(0);
        (system.emitters.len(), most)
    }

    pub(crate) fn corner_bound(system: &ParticleSystem) -> usize {
        if system.child {
            return 0;
        }
        let each = system
            .look
            .model
            .as_ref()
            .map_or(6, |meshes| meshes.iter().map(Vec::len).max().unwrap_or(0));
        let particles: usize = system
            .emitters
            .iter()
            .map(|emitter| {
                let most = emitter.most.most();
                let made = if most > 0.0 {
                    most
                } else {
                    emitter.starting.most().max(0.0) + emitter.rate.most().max(0.0) * emitter.lifespan.most().max(0.0)
                };
                (made.ceil().max(0.0) as usize + 1).min(MOST_PARTICLES)
            })
            .sum();
        particles * each
    }

    /// How many particles system `index`'s emitters hold.
    pub(crate) fn particle_count(&self, index: usize) -> usize {
        self.running.get(index).map_or(0, |running| running.iter().map(|r| r.particles.len()).sum())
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
                    (draw, self.world),
                    self.seen.as_deref().map(|planes| (planes, 0.0)),
                    &mut vertices,
                );
            }
            return vertices;
        }
        let Some(running) = self.running.get(index) else {
            return vertices;
        };
        let (origin, axes) = location(system, draw.bones);
        let cull = self.seen.as_deref().map(|planes| (planes, self.bounds.get(index).copied().flatten().map_or(0.0, |(_, radius)| radius)));
        system.vertices_at(running, (origin, axes, None), (draw, self.world), cull, &mut vertices);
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
    let axes = if system.follow.turns() {
        system.axes.map(|axis| posed_on(system.node, [0.0; 3], axis, bones).1)
    } else {
        system.axes
    };
    (system.follow.place(system.node, system.position, bones), axes)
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
